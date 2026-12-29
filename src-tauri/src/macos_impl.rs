use std::{
    collections::HashMap,
    marker::PhantomData,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc,
    },
};

#[cfg(target_os = "macos")]
use std::{
    ffi::c_void,
    sync::OnceLock,
    time::{Duration, Instant},
};

use parking_lot::Mutex;
use sha2::{Digest, Sha256};
#[cfg(target_os = "macos")]
use uuid::Uuid;

#[cfg(target_os = "macos")]
use objc2_app_kit::{NSApplicationActivationPolicy, NSRunningApplication};
#[cfg(target_os = "macos")]
use objc2_application_services::{kAXTrustedCheckOptionPrompt, AXIsProcessTrustedWithOptions};
#[cfg(target_os = "macos")]
use objc2_core_foundation::{
    CFBoolean, CFDictionary, CFNumber, CFNumberType, CFString, CFType, CGRect,
};
#[cfg(target_os = "macos")]
use objc2_core_graphics::{
    kCGNullWindowID, kCGWindowBounds, kCGWindowLayer, kCGWindowName, kCGWindowNumber,
    kCGWindowOwnerPID, CGPreflightListenEventAccess, CGPreflightPostEventAccess,
    CGRectMakeWithDictionaryRepresentation, CGRequestListenEventAccess, CGRequestPostEventAccess,
    CGWindowListCopyWindowInfo, CGWindowListOption,
};
#[cfg(target_os = "macos")]
use objc2_foundation::NSURL;

use crate::{
    lifecycle::CallbackIngress,
    model::{InputStep, MacosTargetPlatform, TargetSpec, TargetWindow},
    platform::{
        DispatchError, InputBackend, PermissionBackend, PlatformPayloadBackend, RecorderBackend,
        TargetBackend,
    },
    schema_v2::{
        validate_backend_platform_payload, MacroPlatform, SchemaV2InputStep,
        SchemaV2PlatformPayload, SchemaV2TargetSpec, SchemaV2WindowTarget,
    },
};

const UNAVAILABLE: &str = "macOS native input is not enabled in this compatibility phase";
const AX_FRAME_TOLERANCE_POINTS: f64 = 1.5;
#[cfg(target_os = "macos")]
const WINDOW_NAMES_TIMEOUT: Duration = Duration::from_millis(500);

#[derive(Debug, Clone, PartialEq)]
struct MacWindowObservation {
    window_id: u32,
    owner_pid: u32,
    layer: i64,
    bounds: MacWindowBounds,
    title: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct MacWindowBounds {
    x: f64,
    y: f64,
    width: f64,
    height: f64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct MacProcessIdentity {
    process_id: u32,
    bundle_id: String,
    bundle_path: String,
    executable_path: String,
    process_started_at: String,
    application_name: String,
    regular_application: bool,
    terminated: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct DiscoveredMacTarget {
    target_id: String,
    label: String,
}

#[derive(Debug, Clone, PartialEq)]
struct MacTargetCandidate {
    observation: MacWindowObservation,
    identity: MacProcessIdentity,
    target_id: String,
    label: String,
    ordinal: usize,
}

/// A window as Accessibility reports it: with its title, and with its real frame also
/// while Stage Manager shows only a small picture of it.
#[derive(Debug, Clone, PartialEq)]
struct MacNamedWindow {
    bounds: MacWindowBounds,
    title: Option<String>,
}

impl DiscoveredMacTarget {
    fn into_renderer_target(self) -> TargetWindow {
        TargetWindow::Macos {
            platform: MacosTargetPlatform::Macos,
            target_id: self.target_id,
            label: self.label,
        }
    }
}

#[cfg(test)]
fn build_macos_targets(
    observations: Vec<MacWindowObservation>,
    current_process_id: u32,
    opaque_salt: &[u8],
    process_identity: impl FnMut(u32) -> Option<MacProcessIdentity>,
) -> Vec<DiscoveredMacTarget> {
    discovered_targets(build_macos_candidates(
        observations,
        current_process_id,
        opaque_salt,
        process_identity,
    ))
}

fn discovered_targets(candidates: Vec<MacTargetCandidate>) -> Vec<DiscoveredMacTarget> {
    candidates
        .into_iter()
        .map(|candidate| DiscoveredMacTarget {
            target_id: candidate.target_id,
            label: candidate.label,
        })
        .collect()
}

fn build_macos_candidates(
    observations: Vec<MacWindowObservation>,
    current_process_id: u32,
    opaque_salt: &[u8],
    mut process_identity: impl FnMut(u32) -> Option<MacProcessIdentity>,
) -> Vec<MacTargetCandidate> {
    let mut ordinals = HashMap::<(u32, String), usize>::new();
    let mut identities = HashMap::<u32, Option<MacProcessIdentity>>::new();
    let mut targets = Vec::new();

    for observation in observations {
        if observation.layer != 0
            || observation.window_id == 0
            || observation.owner_pid == 0
            || observation.owner_pid == current_process_id
            || !valid_window_bounds(observation.bounds)
        {
            continue;
        }
        let Some(identity) = identities
            .entry(observation.owner_pid)
            .or_insert_with(|| process_identity(observation.owner_pid))
            .clone()
        else {
            continue;
        };
        if !complete_process_identity(&identity, observation.owner_pid) {
            continue;
        }

        let ordinal = ordinals
            .entry((identity.process_id, identity.process_started_at.clone()))
            .and_modify(|value| *value += 1)
            .or_insert(1);
        let target_id = opaque_target_id(opaque_salt, observation.window_id, &identity);
        let label = macos_target_label(&observation, &identity, *ordinal);
        targets.push(MacTargetCandidate {
            observation,
            identity,
            target_id,
            label,
            ordinal: *ordinal,
        });
    }

    sort_by_label(&mut targets);
    targets
}

fn sort_by_label(targets: &mut [MacTargetCandidate]) {
    targets.sort_by(|left, right| {
        left.label
            .to_lowercase()
            .cmp(&right.label.to_lowercase())
            .then_with(|| left.target_id.cmp(&right.target_id))
    });
}

/// Gives the listed windows the titles and real sizes that Accessibility knows. The
/// title from Core Graphics is there only with the Screen Recording permission, which
/// choosing a window does not need. This changes only what the list says: selecting a
/// window repeats every exact check.
fn name_candidates(
    candidates: &mut [MacTargetCandidate],
    mut named_windows: impl FnMut(u32) -> Option<Vec<MacNamedWindow>>,
) {
    let mut by_process = HashMap::<u32, Vec<usize>>::new();
    for (index, candidate) in candidates.iter().enumerate() {
        by_process
            .entry(candidate.identity.process_id)
            .or_default()
            .push(index);
    }
    for (process_id, indexes) in by_process {
        let Some(windows) = named_windows(process_id) else {
            continue;
        };
        let observed = indexes
            .iter()
            .map(|index| candidates[*index].observation.clone())
            .collect::<Vec<_>>();
        for (index, place) in indexes.into_iter().zip(match_windows(&observed, &windows)) {
            let candidate = &mut candidates[index];
            let mut shown = candidate.observation.clone();
            match place {
                WindowPlace::Known(window) => {
                    shown.bounds = windows[window].bounds;
                    if windows[window].title.is_some() {
                        shown.title.clone_from(&windows[window].title);
                    }
                    candidate.label =
                        macos_target_label(&shown, &candidate.identity, candidate.ordinal);
                }
                WindowPlace::SetAside => {
                    candidate.label =
                        set_aside_label(&shown, &candidate.identity, candidate.ordinal);
                }
                WindowPlace::Unknown => {}
            }
        }
    }
    sort_by_label(candidates);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WindowPlace {
    Known(usize),
    /// Only its small picture is shown, and which window it is stays open.
    SetAside,
    Unknown,
}

/// Finds the window behind each listed one, and never guesses between two: a wrong
/// title would make the user choose the wrong window.
fn match_windows(
    observed: &[MacWindowObservation],
    windows: &[MacNamedWindow],
) -> Vec<WindowPlace> {
    let same = |observation: &MacWindowObservation, window: &MacNamedWindow| {
        window_bounds_match(observation.bounds, window.bounds)
    };
    let mut places = observed
        .iter()
        .map(|observation| {
            let mut matching = (0..windows.len()).filter(|at| same(observation, &windows[*at]));
            let window = matching.next()?;
            let peers = observed.iter().filter(|peer| same(peer, &windows[window]));
            (matching.next().is_none() && peers.count() == 1).then_some(window)
        })
        .map(|window| window.map_or(WindowPlace::Unknown, WindowPlace::Known))
        .collect::<Vec<_>>();
    // Neither side of a pair with the same frame may take part in what follows.
    let left_observed = (0..observed.len())
        .filter(|at| !windows.iter().any(|window| same(&observed[*at], window)))
        .collect::<Vec<_>>();
    let left_windows = (0..windows.len())
        .filter(|at| !observed.iter().any(|peer| same(peer, &windows[*at])))
        .collect::<Vec<_>>();
    for at in &left_observed {
        let set_aside = left_windows
            .iter()
            .copied()
            .filter(|window| looks_set_aside(windows[*window].bounds, observed[*at].bounds))
            .collect::<Vec<_>>();
        if set_aside.is_empty() {
            continue;
        }
        let only = left_observed.len() == 1 && left_windows.len() == 1;
        places[*at] = if only {
            WindowPlace::Known(set_aside[0])
        } else {
            WindowPlace::SetAside
        };
    }
    places
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct TargetSessionProvenance {
    process_instance_nonce: String,
    lifecycle_epoch: u64,
    user_session_id: String,
}

impl TargetSessionProvenance {
    fn persisted_target_id(&self, selection_nonce: &str) -> String {
        format!(
            "macos-session:{}:{}:{}:selection:{}",
            self.process_instance_nonce,
            self.lifecycle_epoch,
            self.user_session_id,
            selection_nonce
        )
    }
}

struct SessionBoundTargetEntry<T> {
    provenance: TargetSessionProvenance,
    value: Arc<T>,
}

struct SessionBoundTargetRegistry<T> {
    process_instance_nonce: String,
    lifecycle_epoch: Arc<AtomicU64>,
    entries: Mutex<HashMap<String, SessionBoundTargetEntry<T>>>,
}

impl<T> SessionBoundTargetRegistry<T> {
    fn new(process_instance_nonce: String, lifecycle_epoch: Arc<AtomicU64>) -> Self {
        Self {
            process_instance_nonce,
            lifecycle_epoch,
            entries: Mutex::new(HashMap::new()),
        }
    }

    fn capture_provenance(&self, user_session_id: String) -> TargetSessionProvenance {
        TargetSessionProvenance {
            process_instance_nonce: self.process_instance_nonce.clone(),
            lifecycle_epoch: self.lifecycle_epoch.load(Ordering::SeqCst),
            user_session_id,
        }
    }

    fn insert_if_current(
        &self,
        selection_nonce: String,
        provenance: TargetSessionProvenance,
        value: T,
    ) -> Result<Arc<T>, String> {
        self.require_current(&provenance)?;
        let mut entries = self.entries.lock();
        self.require_current(&provenance)?;
        if entries.contains_key(&selection_nonce) {
            return Err("macOS target selection nonce was already registered".into());
        }
        let value = Arc::new(value);
        entries.insert(
            selection_nonce,
            SessionBoundTargetEntry {
                provenance,
                value: value.clone(),
            },
        );
        Ok(value)
    }

    fn resolve(&self, expected_persisted_target_id: &str) -> Result<Arc<T>, String> {
        let entries = self.entries.lock();
        let mut matching = entries.iter().filter(|(selection_nonce, entry)| {
            entry.provenance.persisted_target_id(selection_nonce) == expected_persisted_target_id
        });
        let (_, entry) = matching.next().ok_or_else(|| {
            "saved macOS target is stale; select the exact window again in this app session"
                .to_string()
        })?;
        if matching.next().is_some() {
            return Err("saved macOS target matched more than one retained selection".into());
        }
        self.require_current(&entry.provenance)?;
        Ok(entry.value.clone())
    }

    fn invalidate_session(&self) {
        self.lifecycle_epoch.fetch_add(1, Ordering::SeqCst);
    }

    fn clear(&self) {
        self.invalidate_session();
        self.entries.lock().clear();
    }

    fn require_current_provenance(
        &self,
        provenance: &TargetSessionProvenance,
    ) -> Result<(), String> {
        self.require_current(provenance)
    }

    fn require_current(&self, provenance: &TargetSessionProvenance) -> Result<(), String> {
        if provenance.process_instance_nonce != self.process_instance_nonce
            || provenance.lifecycle_epoch != self.lifecycle_epoch.load(Ordering::SeqCst)
        {
            Err(
                "macOS target selection is stale after an app or login-session transition; select it again"
                    .into(),
            )
        } else {
            Ok(())
        }
    }
}

fn valid_window_bounds(bounds: MacWindowBounds) -> bool {
    [bounds.x, bounds.y, bounds.width, bounds.height]
        .into_iter()
        .all(f64::is_finite)
        && bounds.width > 0.0
        && bounds.height > 0.0
}

/// Stage Manager reports the frame of a smaller picture for a window that it has set
/// aside, while Accessibility keeps reporting the window's real frame.
fn looks_set_aside(real: MacWindowBounds, observed: MacWindowBounds) -> bool {
    observed.width < real.width - AX_FRAME_TOLERANCE_POINTS
        && observed.height < real.height - AX_FRAME_TOLERANCE_POINTS
}

/// Picks the window to raise by its title only when that leaves no doubt. The title
/// never identifies the target: the exact window is checked after it is raised.
fn window_to_raise(titles: &[Option<String>], observed_title: Option<&str>) -> Option<usize> {
    if titles.len() == 1 {
        return Some(0);
    }
    let observed = observed_title.filter(|title| !title.is_empty())?;
    let mut matching = titles
        .iter()
        .enumerate()
        .filter(|(_, title)| title.as_deref() == Some(observed));
    let (index, _) = matching.next()?;
    matching.next().is_none().then_some(index)
}

fn window_bounds_match(left: MacWindowBounds, right: MacWindowBounds) -> bool {
    (left.x - right.x).abs() <= AX_FRAME_TOLERANCE_POINTS
        && (left.y - right.y).abs() <= AX_FRAME_TOLERANCE_POINTS
        && (left.width - right.width).abs() <= AX_FRAME_TOLERANCE_POINTS
        && (left.height - right.height).abs() <= AX_FRAME_TOLERANCE_POINTS
}

fn unique_cg_window(
    observations: &[MacWindowObservation],
    selected_window_id: u32,
    owner_pid: u32,
) -> Result<MacWindowObservation, String> {
    let mut selected = observations.iter().filter(|observation| {
        observation.window_id == selected_window_id
            && observation.owner_pid == owner_pid
            && observation.layer == 0
            && valid_window_bounds(observation.bounds)
    });
    let selected_observation = selected
        .next()
        .cloned()
        .ok_or_else(|| "selected Core Graphics window is no longer available".to_string())?;
    if selected.next().is_some() {
        return Err("selected Core Graphics window identity is ambiguous".into());
    }
    Ok(selected_observation)
}

fn unique_cg_window_for_correlation(
    observations: Vec<MacWindowObservation>,
    selected_window_id: u32,
    owner_pid: u32,
) -> Result<MacWindowObservation, String> {
    let selected_observation = unique_cg_window(&observations, selected_window_id, owner_pid)?;
    let same_frame_count = observations
        .iter()
        .filter(|observation| {
            observation.owner_pid == owner_pid
                && observation.layer == 0
                && valid_window_bounds(observation.bounds)
                && window_bounds_match(observation.bounds, selected_observation.bounds)
        })
        .count();
    if same_frame_count != 1 {
        return Err(
            "Core Graphics window correlation is ambiguous for identical same-process bounds"
                .into(),
        );
    }
    Ok(selected_observation)
}

fn complete_process_identity(identity: &MacProcessIdentity, owner_pid: u32) -> bool {
    identity.process_id == owner_pid
        && !identity.terminated
        && identity.regular_application
        && !identity.bundle_id.trim().is_empty()
        && !identity.process_started_at.trim().is_empty()
        && absolute_path(&identity.bundle_path)
        && absolute_path(&identity.executable_path)
}

fn durable_process_identity_matches(left: &MacProcessIdentity, right: &MacProcessIdentity) -> bool {
    complete_process_identity(left, left.process_id)
        && complete_process_identity(right, right.process_id)
        && left.process_id == right.process_id
        && left.bundle_id == right.bundle_id
        && left.bundle_path == right.bundle_path
        && left.executable_path == right.executable_path
        && left.process_started_at == right.process_started_at
}

fn absolute_path(value: &str) -> bool {
    value.starts_with('/')
}

fn opaque_target_id(salt: &[u8], window_id: u32, identity: &MacProcessIdentity) -> String {
    let mut hash = Sha256::new();
    hash_field(&mut hash, salt);
    hash_field(&mut hash, &window_id.to_be_bytes());
    hash_field(&mut hash, &identity.process_id.to_be_bytes());
    hash_field(&mut hash, identity.bundle_id.as_bytes());
    hash_field(&mut hash, identity.bundle_path.as_bytes());
    hash_field(&mut hash, identity.executable_path.as_bytes());
    hash_field(&mut hash, identity.process_started_at.as_bytes());
    format!("macos-target:{:x}", hash.finalize())
}

fn hash_field(hash: &mut Sha256, value: &[u8]) {
    hash.update((value.len() as u64).to_be_bytes());
    hash.update(value);
}

fn macos_target_label(
    observation: &MacWindowObservation,
    identity: &MacProcessIdentity,
    ordinal: usize,
) -> String {
    let suffix = format!(
        "Window {ordinal} · {:.0}×{:.0} at {:.0},{:.0}",
        observation.bounds.width,
        observation.bounds.height,
        observation.bounds.x,
        observation.bounds.y,
    );
    label_with(observation, identity, &suffix)
}

/// The size of the small picture would only mislead.
fn set_aside_label(
    observation: &MacWindowObservation,
    identity: &MacProcessIdentity,
    ordinal: usize,
) -> String {
    let suffix = format!("Window {ordinal} · set aside by Stage Manager");
    label_with(observation, identity, &suffix)
}

fn label_with(
    observation: &MacWindowObservation,
    identity: &MacProcessIdentity,
    suffix: &str,
) -> String {
    let application_name = if identity.application_name.trim().is_empty() {
        identity.bundle_id.trim()
    } else {
        identity.application_name.trim()
    };
    match observation
        .title
        .as_deref()
        .map(str::trim)
        .filter(|title| !title.is_empty())
    {
        Some(title) => format!("{application_name} · {title} · {suffix}"),
        None => format!("{application_name} · {suffix}"),
    }
}

/// The macOS contract uses schema-v2 native target and step payloads directly;
/// it never coerces them into the Windows-v1 runtime model.
pub struct Backend;

/// Temporary fail-closed adapter for the active Windows-v1 application model.
/// It is separate from `Backend` so native macOS semantics stay visible.
pub struct LegacyBackend;

#[allow(dead_code)] // Capability IPC maps these native permissions into shared state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NativePermission {
    InputMonitoring,
    EventPosting,
    Accessibility,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NativePermissionStatus {
    Available,
    NotGranted { reason: String },
}

impl PermissionBackend for Backend {
    type Permission = NativePermission;
    type Status = NativePermissionStatus;

    fn permission_status(&self, permission: &NativePermission) -> Result<Self::Status, String> {
        query_native_permission(permission)
    }

    fn request_permission(&self, permission: &NativePermission) -> Result<Self::Status, String> {
        request_native_permission(permission)?;
        query_native_permission(permission)
    }
}

#[cfg(target_os = "macos")]
fn query_native_permission(
    permission: &NativePermission,
) -> Result<NativePermissionStatus, String> {
    let (available, label) = match permission {
        NativePermission::InputMonitoring => (CGPreflightListenEventAccess(), "Input Monitoring"),
        NativePermission::EventPosting => (CGPreflightPostEventAccess(), "event posting"),
        NativePermission::Accessibility => (
            unsafe { AXIsProcessTrustedWithOptions(None) },
            "Accessibility",
        ),
    };
    if available {
        Ok(NativePermissionStatus::Available)
    } else {
        Ok(NativePermissionStatus::NotGranted {
            reason: format!("{label} permission is not granted"),
        })
    }
}

#[cfg(not(target_os = "macos"))]
fn query_native_permission(
    _permission: &NativePermission,
) -> Result<NativePermissionStatus, String> {
    Err(UNAVAILABLE.into())
}

#[cfg(target_os = "macos")]
fn request_native_permission(permission: &NativePermission) -> Result<(), String> {
    match permission {
        NativePermission::InputMonitoring => {
            let _ = CGRequestListenEventAccess();
        }
        NativePermission::EventPosting => {
            let _ = CGRequestPostEventAccess();
        }
        NativePermission::Accessibility => {
            let key = unsafe { kAXTrustedCheckOptionPrompt };
            let prompt = CFBoolean::new(true);
            let options = CFDictionary::from_slices(&[key], &[prompt]);
            let _ = unsafe { AXIsProcessTrustedWithOptions(Some(options.as_opaque())) };
        }
    }
    Ok(())
}

#[cfg(not(target_os = "macos"))]
fn request_native_permission(_permission: &NativePermission) -> Result<(), String> {
    Err(format!(
        "{UNAVAILABLE}; permission requests are unavailable on this host"
    ))
}

fn require_native_permission(permission: NativePermission) -> Result<(), String> {
    match query_native_permission(&permission)? {
        NativePermissionStatus::Available => Ok(()),
        NativePermissionStatus::NotGranted { reason } => Err(reason),
    }
}

#[cfg(target_os = "macos")]
fn list_macos_targets() -> Result<Vec<TargetWindow>, String> {
    let mut candidates = query_macos_candidates()?;
    if require_native_permission(NativePermission::Accessibility).is_ok() {
        // An app that does not answer keeps the list waiting only for so long.
        let deadline = Instant::now() + WINDOW_NAMES_TIMEOUT;
        name_candidates(&mut candidates, |process_id| {
            (Instant::now() < deadline)
                .then(|| native_scaffolding::named_windows(process_id).ok())
                .flatten()
        });
    }
    Ok(discovered_targets(candidates)
        .into_iter()
        .map(DiscoveredMacTarget::into_renderer_target)
        .collect())
}

#[cfg(not(target_os = "macos"))]
fn list_macos_targets() -> Result<Vec<TargetWindow>, String> {
    Err(format!("{UNAVAILABLE}; target listing requires macOS"))
}

#[cfg(target_os = "macos")]
fn process_target_salt() -> &'static [u8; 16] {
    static TARGET_SALT: OnceLock<[u8; 16]> = OnceLock::new();
    TARGET_SALT.get_or_init(|| *Uuid::new_v4().as_bytes())
}

#[cfg(target_os = "macos")]
fn query_macos_candidates() -> Result<Vec<MacTargetCandidate>, String> {
    Ok(build_macos_candidates(
        query_window_observations()?,
        std::process::id(),
        process_target_salt(),
        query_process_identity,
    ))
}

#[cfg(target_os = "macos")]
fn query_window_observations() -> Result<Vec<MacWindowObservation>, String> {
    let options =
        CGWindowListOption::OptionOnScreenOnly | CGWindowListOption::ExcludeDesktopElements;
    let list = CGWindowListCopyWindowInfo(options, kCGNullWindowID)
        .ok_or_else(|| "Core Graphics returned no on-screen window list".to_string())?;
    let mut observations = Vec::new();
    for index in 0..list.count() {
        let raw = unsafe { list.value_at_index(index) };
        if raw.is_null() {
            continue;
        }
        let value = unsafe { &*(raw.cast::<CFType>()) };
        let Some(untyped_dictionary) = value.downcast_ref::<CFDictionary>() else {
            continue;
        };
        // CGWindowListCopyWindowInfo documents every array entry as a
        // CFDictionary with CFString keys and CFType values.
        let dictionary: &CFDictionary<CFString, CFType> = unsafe {
            &*(std::ptr::from_ref::<CFDictionary>(untyped_dictionary)
                .cast::<CFDictionary<CFString, CFType>>())
        };
        let Some(window_id) = dictionary_i64(dictionary, unsafe { kCGWindowNumber })
            .and_then(|value| u32::try_from(value).ok())
        else {
            continue;
        };
        let Some(owner_pid) = dictionary_i64(dictionary, unsafe { kCGWindowOwnerPID })
            .and_then(|value| u32::try_from(value).ok())
        else {
            continue;
        };
        let Some(layer) = dictionary_i64(dictionary, unsafe { kCGWindowLayer }) else {
            continue;
        };
        let Some(bounds) = dictionary_bounds(dictionary, unsafe { kCGWindowBounds }) else {
            continue;
        };
        let title = dictionary_string(dictionary, unsafe { kCGWindowName });
        observations.push(MacWindowObservation {
            window_id,
            owner_pid,
            layer,
            bounds,
            title,
        });
    }
    Ok(observations)
}

#[cfg(target_os = "macos")]
fn dictionary_i64(dictionary: &CFDictionary<CFString, CFType>, key: &CFString) -> Option<i64> {
    let value = dictionary.get(key)?;
    let number = value.downcast_ref::<CFNumber>()?;
    let mut value = 0i64;
    unsafe {
        number
            .value(
                CFNumberType::SInt64Type,
                std::ptr::from_mut(&mut value).cast::<c_void>(),
            )
            .then_some(value)
    }
}

#[cfg(target_os = "macos")]
fn dictionary_string(
    dictionary: &CFDictionary<CFString, CFType>,
    key: &CFString,
) -> Option<String> {
    dictionary
        .get(key)?
        .downcast_ref::<CFString>()
        .map(ToString::to_string)
}

#[cfg(target_os = "macos")]
fn dictionary_bounds(
    dictionary: &CFDictionary<CFString, CFType>,
    key: &CFString,
) -> Option<MacWindowBounds> {
    let value = dictionary.get(key)?;
    let bounds_dictionary = value.downcast_ref::<CFDictionary>()?;
    let mut bounds = CGRect::ZERO;
    if !unsafe { CGRectMakeWithDictionaryRepresentation(Some(bounds_dictionary), &mut bounds) } {
        return None;
    }
    Some(MacWindowBounds {
        x: bounds.origin.x,
        y: bounds.origin.y,
        width: bounds.size.width,
        height: bounds.size.height,
    })
}

#[cfg(target_os = "macos")]
fn query_process_identity(process_id: u32) -> Option<MacProcessIdentity> {
    query_retained_process_identity(process_id).map(|(_, identity)| identity)
}

#[cfg(target_os = "macos")]
fn query_retained_process_identity(
    process_id: u32,
) -> Option<(
    objc2::rc::Retained<NSRunningApplication>,
    MacProcessIdentity,
)> {
    let pid = i32::try_from(process_id).ok()?;
    let application = NSRunningApplication::runningApplicationWithProcessIdentifier(pid)?;
    let identity = process_identity_from_application(process_id, &application)?;
    Some((application, identity))
}

#[cfg(target_os = "macos")]
fn process_identity_from_application(
    process_id: u32,
    application: &NSRunningApplication,
) -> Option<MacProcessIdentity> {
    if u32::try_from(application.processIdentifier()).ok()? != process_id {
        return None;
    }
    let bundle_id = application.bundleIdentifier()?.to_string();
    let bundle_path = canonical_url_path(application.bundleURL()?.as_ref())?;
    let executable_path = canonical_url_path(application.executableURL()?.as_ref())?;
    let launch_seconds = application.launchDate()?.timeIntervalSince1970();
    if !launch_seconds.is_finite() || launch_seconds <= 0.0 {
        return None;
    }
    Some(MacProcessIdentity {
        process_id,
        bundle_id,
        bundle_path,
        executable_path,
        process_started_at: format!("launch-date:{:016x}", launch_seconds.to_bits()),
        application_name: application
            .localizedName()
            .map(|name| name.to_string())
            .unwrap_or_default(),
        regular_application: application.activationPolicy()
            == NSApplicationActivationPolicy::Regular,
        terminated: application.isTerminated(),
    })
}

#[cfg(target_os = "macos")]
fn canonical_url_path(url: &NSURL) -> Option<String> {
    let path = url.path()?.to_string();
    std::fs::canonicalize(path)
        .ok()?
        .into_os_string()
        .into_string()
        .ok()
}

impl TargetBackend for Backend {
    type Target = SchemaV2TargetSpec;
    type ListedTarget = SchemaV2WindowTarget;
    type Step = SchemaV2InputStep;

    fn list_targets(&self) -> Result<Vec<Self::ListedTarget>, String> {
        Err(format!(
            "{UNAVAILABLE}; native schema-v2 target selection is disabled"
        ))
    }

    fn focus_and_verify(&self, _target: &Self::Target) -> Result<(), String> {
        require_native_permission(NativePermission::Accessibility)?;
        Err(format!("{UNAVAILABLE}; target focus is disabled"))
    }

    fn verify_before_step(&self, _target: &Self::Target, _step: &Self::Step) -> Result<(), String> {
        require_native_permission(NativePermission::EventPosting)?;
        require_native_permission(NativePermission::Accessibility)?;
        Err(format!("{UNAVAILABLE}; target verification is disabled"))
    }
}

impl InputBackend for Backend {
    type Target = SchemaV2TargetSpec;
    type Step = SchemaV2InputStep;

    fn dispatch(
        &self,
        _target: &Self::Target,
        _step: &Self::Step,
        _is_cancelled: &dyn Fn() -> bool,
    ) -> Result<bool, DispatchError> {
        Err(DispatchError::definitely_not_dispatched(format!(
            "{UNAVAILABLE}; dispatch is disabled"
        )))
    }

    fn release_held(&self, _step: &Self::Step) -> Result<(), String> {
        Err(format!("{UNAVAILABLE}; release is disabled"))
    }
}

impl PlatformPayloadBackend for Backend {
    fn validate_platform_payload(&self, payload: &SchemaV2PlatformPayload) -> Result<(), String> {
        validate_backend_platform_payload(MacroPlatform::Macos, payload)
            .map_err(|error| error.to_string())
    }
}

impl TargetBackend for LegacyBackend {
    type Target = TargetSpec;
    type ListedTarget = TargetWindow;
    type Step = InputStep;

    fn list_targets(&self) -> Result<Vec<Self::ListedTarget>, String> {
        list_macos_targets()
    }

    fn focus_and_verify(&self, _target: &Self::Target) -> Result<(), String> {
        require_native_permission(NativePermission::Accessibility)?;
        Err(format!("{UNAVAILABLE}; target focus is disabled"))
    }

    fn verify_before_step(&self, _target: &Self::Target, _step: &Self::Step) -> Result<(), String> {
        require_native_permission(NativePermission::EventPosting)?;
        require_native_permission(NativePermission::Accessibility)?;
        Err(format!("{UNAVAILABLE}; target verification is disabled"))
    }
}

impl InputBackend for LegacyBackend {
    type Target = TargetSpec;
    type Step = InputStep;

    fn dispatch(
        &self,
        _target: &Self::Target,
        _step: &Self::Step,
        _is_cancelled: &dyn Fn() -> bool,
    ) -> Result<bool, DispatchError> {
        Err(DispatchError::definitely_not_dispatched(format!(
            "{UNAVAILABLE}; dispatch is disabled"
        )))
    }

    fn release_held(&self, _step: &Self::Step) -> Result<(), String> {
        Err(format!("{UNAVAILABLE}; release is disabled"))
    }
}

#[derive(Clone)]
pub struct UnavailableRecorder<S> {
    active: Arc<Mutex<bool>>,
    step: PhantomData<fn() -> S>,
}

impl<S> Default for UnavailableRecorder<S> {
    fn default() -> Self {
        Self {
            active: Arc::new(Mutex::new(false)),
            step: PhantomData,
        }
    }
}

pub type Recorder = UnavailableRecorder<InputStep>;
#[allow(dead_code)]
pub type NativeRecorder = UnavailableRecorder<SchemaV2InputStep>;

impl<S> UnavailableRecorder<S> {
    pub fn new() -> Self {
        Self::default()
    }
}

impl<S> RecorderBackend for UnavailableRecorder<S> {
    type Step = S;

    fn start(
        &self,
        _macro_id: String,
        _preview: CallbackIngress<S>,
        _interruption: CallbackIngress<String>,
    ) -> Result<String, String> {
        Err(format!("{UNAVAILABLE}; recording is disabled"))
    }

    fn capture_for_finalization(
        &self,
        _expected_macro_id: &str,
        _expected_session_id: &str,
    ) -> Result<Vec<S>, String> {
        *self.active.lock() = false;
        Err(format!("{UNAVAILABLE}; recording is disabled"))
    }

    fn complete_finalization(&self) {}

    fn discard_active(&self) -> Result<bool, String> {
        let mut active = self.active.lock();
        let was_active = *active;
        *active = false;
        Ok(was_active)
    }

    fn shutdown(&self) -> Result<(), String> {
        self.discard_active().map(|_| ())
    }

    fn is_active(&self) -> bool {
        *self.active.lock()
    }

    fn has_retained_draft(&self) -> bool {
        false
    }

    fn active_session_id(&self) -> Option<String> {
        None
    }

    fn preview_steps_for(&self, _expected_macro_id: &str) -> Result<Vec<S>, String> {
        Err(format!("{UNAVAILABLE}; recording preview is disabled"))
    }
}

#[cfg(test)]
mod discovery_tests {
    use std::{
        cell::Cell,
        collections::HashMap,
        sync::{atomic::AtomicU64, Arc},
    };

    use super::{
        build_macos_candidates, build_macos_targets, durable_process_identity_matches,
        looks_set_aside, name_candidates, unique_cg_window_for_correlation, window_to_raise,
        MacNamedWindow, MacProcessIdentity, MacWindowBounds, MacWindowObservation,
        SessionBoundTargetRegistry,
    };

    fn observation(window_id: u32, owner_pid: u32) -> MacWindowObservation {
        MacWindowObservation {
            window_id,
            owner_pid,
            layer: 0,
            bounds: MacWindowBounds {
                x: -1440.0,
                y: 24.0,
                width: 1280.0,
                height: 720.0,
            },
            title: Some("Release notes".into()),
        }
    }

    fn identity(process_id: u32) -> MacProcessIdentity {
        MacProcessIdentity {
            process_id,
            bundle_id: "com.example.Editor".into(),
            bundle_path: "/Applications/Editor.app".into(),
            executable_path: "/Applications/Editor.app/Contents/MacOS/Editor".into(),
            process_started_at: "launch-date:41d954fc40000000".into(),
            application_name: "Editor".into(),
            regular_application: true,
            terminated: false,
        }
    }

    fn discover(
        observations: Vec<MacWindowObservation>,
        identities: Vec<MacProcessIdentity>,
        salt: &[u8],
    ) -> Vec<super::DiscoveredMacTarget> {
        let identities = identities
            .into_iter()
            .map(|identity| (identity.process_id, identity))
            .collect::<HashMap<_, _>>();
        build_macos_targets(observations, 99, salt, |pid| identities.get(&pid).cloned())
    }

    #[test]
    fn a_window_set_aside_is_smaller_than_its_real_frame_in_both_directions() {
        let frame = |width, height| MacWindowBounds {
            x: 0.0,
            y: 0.0,
            width,
            height,
        };
        let real = frame(800.0, 600.0);
        assert!(looks_set_aside(real, frame(160.0, 120.0)));
        assert!(!looks_set_aside(real, frame(800.0, 600.0)));
        assert!(!looks_set_aside(real, frame(799.0, 599.0)));
        assert!(!looks_set_aside(real, frame(160.0, 600.0)));
        assert!(!looks_set_aside(real, frame(1600.0, 1200.0)));
    }

    #[test]
    fn only_an_unambiguous_window_is_raised() {
        let titles = |names: &[&str]| {
            names
                .iter()
                .map(|name| Some(name.to_string()))
                .collect::<Vec<_>>()
        };
        assert_eq!(window_to_raise(&[None], None), Some(0));
        assert_eq!(window_to_raise(&titles(&["a", "b"]), Some("b")), Some(1));
        assert_eq!(window_to_raise(&titles(&["a", "a"]), Some("a")), None);
        assert_eq!(window_to_raise(&titles(&["a", "b"]), Some("c")), None);
        assert_eq!(window_to_raise(&titles(&["a", "b"]), None), None);
        assert_eq!(window_to_raise(&titles(&["", ""]), Some("")), None);
        assert_eq!(window_to_raise(&[], Some("a")), None);
    }

    #[test]
    fn discovery_emits_stable_opaque_ids_and_safe_labels() {
        let first = discover(
            vec![observation(7_777, 41)],
            vec![identity(41)],
            b"fixed salt",
        );
        let second = discover(
            vec![observation(7_777, 41)],
            vec![identity(41)],
            b"fixed salt",
        );

        assert_eq!(first, second);
        assert_eq!(first.len(), 1);
        assert!(first[0].target_id.starts_with("macos-target:"));
        assert_eq!(first[0].target_id.len(), "macos-target:".len() + 64);
        for native_identity in [
            "7777",
            "41",
            "com.example.Editor",
            "/Applications/Editor.app",
            "launch-date",
        ] {
            assert!(!first[0].target_id.contains(native_identity));
        }
        assert_eq!(
            first[0].label,
            "Editor · Release notes · Window 1 · 1280×720 at -1440,24"
        );
    }

    fn frame(x: f64, width: f64, height: f64) -> MacWindowBounds {
        MacWindowBounds {
            x,
            y: 24.0,
            width,
            height,
        }
    }

    /// The labels of the windows of one app, listed without a title and with these
    /// frames, once Accessibility reports `windows`.
    fn labels(listed: &[MacWindowBounds], windows: &[(MacWindowBounds, &str)]) -> Vec<String> {
        let observations = (1..)
            .zip(listed)
            .map(|(id, bounds)| MacWindowObservation {
                bounds: *bounds,
                title: None,
                ..observation(id, 41)
            })
            .collect();
        let mut candidates =
            build_macos_candidates(observations, 99, b"fixed salt", |_| Some(identity(41)));
        let ids = |candidates: &[super::MacTargetCandidate]| {
            let mut ids = candidates
                .iter()
                .map(|candidate| (candidate.target_id.clone(), candidate.observation.clone()))
                .collect::<Vec<_>>();
            ids.sort_by(|left, right| left.0.cmp(&right.0));
            ids
        };
        let before = ids(&candidates);
        name_candidates(&mut candidates, |_| {
            Some(
                windows
                    .iter()
                    .map(|(bounds, title)| MacNamedWindow {
                        bounds: *bounds,
                        title: Some(title.to_string()),
                    })
                    .collect(),
            )
        });
        assert_eq!(ids(&candidates), before, "naming changes only the labels");
        candidates
            .into_iter()
            .map(|candidate| candidate.label)
            .collect()
    }

    #[test]
    fn windows_are_listed_with_the_titles_that_accessibility_knows() {
        let (one, two) = (frame(0.0, 800.0, 600.0), frame(50.0, 800.0, 600.0));
        assert_eq!(
            labels(&[one, two], &[(two, "Letter"), (one, "Budget")]),
            [
                "Editor · Budget · Window 1 · 800×600 at 0,24",
                "Editor · Letter · Window 2 · 800×600 at 50,24",
            ]
        );
    }

    #[test]
    fn windows_with_the_same_frame_get_no_title() {
        let one = frame(0.0, 800.0, 600.0);
        for listed in [&[one, one][..], &[one][..]] {
            for label in labels(listed, &[(one, "Letter"), (one, "Budget")]) {
                assert!(!label.contains("Letter") && !label.contains("Budget"));
            }
        }
    }

    #[test]
    fn a_window_set_aside_is_listed_with_its_real_size() {
        let (shown, real) = (frame(0.0, 800.0, 600.0), frame(300.0, 1000.0, 700.0));
        let picture = frame(5.0, 160.0, 112.0);
        assert_eq!(
            labels(&[shown, picture], &[(shown, "Letter"), (real, "Budget")]),
            [
                "Editor · Budget · Window 2 · 1000×700 at 300,24",
                "Editor · Letter · Window 1 · 800×600 at 0,24",
            ]
        );
    }

    #[test]
    fn several_windows_set_aside_are_not_told_apart_by_a_guess() {
        let pictures = [frame(5.0, 160.0, 112.0), frame(9.0, 160.0, 120.0)];
        let real = [
            (frame(300.0, 1000.0, 700.0), "Budget"),
            (frame(400.0, 1000.0, 750.0), "Letter"),
        ];
        let expected = [
            "Editor · Window 1 · set aside by Stage Manager",
            "Editor · Window 2 · set aside by Stage Manager",
        ];
        assert_eq!(labels(&pictures, &real), expected);
        // The other window can be on another desktop, so one picture is no proof either.
        assert_eq!(labels(&pictures[..1], &real), expected[..1]);
    }

    #[test]
    fn an_app_that_does_not_answer_keeps_its_labels() {
        let mut candidates =
            build_macos_candidates(vec![observation(1, 41)], 99, b"fixed salt", |_| {
                Some(identity(41))
            });
        let before = candidates.clone();
        name_candidates(&mut candidates, |_| None);
        assert_eq!(candidates, before);
    }

    #[test]
    fn discovery_title_change_preserves_opaque_identity() {
        let original = observation(7_777, 41);
        let mut renamed = original.clone();
        renamed.title = Some("A different document title".into());
        let original = discover(vec![original], vec![identity(41)], b"fixed salt");
        let renamed = discover(vec![renamed], vec![identity(41)], b"fixed salt");

        assert_eq!(original[0].target_id, renamed[0].target_id);
        assert_ne!(original[0].label, renamed[0].label);
    }

    #[test]
    fn redacted_titles_use_application_ordinal_and_bounds() {
        let mut first = observation(10, 41);
        first.title = None;
        let mut second = observation(11, 41);
        second.title = Some("   ".into());
        second.bounds.x = 0.0;

        let targets = discover(vec![first, second], vec![identity(41)], b"fixed salt");
        let labels = targets
            .into_iter()
            .map(|target| target.label)
            .collect::<Vec<_>>();

        assert!(labels.contains(&"Editor · Window 1 · 1280×720 at -1440,24".to_string()));
        assert!(labels.contains(&"Editor · Window 2 · 1280×720 at 0,24".to_string()));
    }

    #[test]
    fn discovery_excludes_non_windows_self_and_incomplete_process_identity() {
        let mut observations = vec![observation(1, 41)];
        let mut layered = observation(2, 42);
        layered.layer = 1;
        observations.push(layered);
        observations.push(observation(0, 43));
        observations.push(observation(4, 0));
        observations.push(observation(5, 99));
        let mut invalid_bounds = observation(6, 44);
        invalid_bounds.bounds.width = 0.0;
        observations.push(invalid_bounds);
        let mut infinite_bounds = observation(7, 45);
        infinite_bounds.bounds.x = f64::INFINITY;
        observations.push(infinite_bounds);
        for pid in 46..=52 {
            observations.push(observation(pid + 100, pid));
        }

        let mut identities = vec![identity(41), identity(42), identity(44), identity(45)];
        let mut nonregular = identity(46);
        nonregular.regular_application = false;
        identities.push(nonregular);
        let mut terminated = identity(47);
        terminated.terminated = true;
        identities.push(terminated);
        let mut missing_bundle_id = identity(48);
        missing_bundle_id.bundle_id = " ".into();
        identities.push(missing_bundle_id);
        let mut relative_bundle_path = identity(49);
        relative_bundle_path.bundle_path = "Editor.app".into();
        identities.push(relative_bundle_path);
        let mut relative_executable_path = identity(50);
        relative_executable_path.executable_path = "Editor".into();
        identities.push(relative_executable_path);
        let mut missing_launch_identity = identity(51);
        missing_launch_identity.process_started_at.clear();
        identities.push(missing_launch_identity);
        let mut mismatched_pid = identity(52);
        mismatched_pid.process_id = 53;
        identities.push(mismatched_pid);

        let targets = discover(observations, identities, b"fixed salt");
        assert_eq!(targets.len(), 1);
        assert!(targets[0].label.starts_with("Editor · Release notes"));
    }

    #[test]
    fn opaque_identity_changes_with_salt_window_or_launch_identity() {
        let baseline = discover(vec![observation(7, 41)], vec![identity(41)], b"salt one");
        let new_salt = discover(vec![observation(7, 41)], vec![identity(41)], b"salt two");
        let new_window = discover(vec![observation(8, 41)], vec![identity(41)], b"salt one");
        let mut relaunched = identity(41);
        relaunched.process_started_at = "launch-date:41d954fc50000000".into();
        let new_launch = discover(vec![observation(7, 41)], vec![relaunched], b"salt one");

        assert_ne!(baseline[0].target_id, new_salt[0].target_id);
        assert_ne!(baseline[0].target_id, new_window[0].target_id);
        assert_ne!(baseline[0].target_id, new_launch[0].target_id);
    }

    #[test]
    fn process_join_requires_the_owner_pid_and_is_coherent_per_enumeration() {
        let query_count = Cell::new(0);
        let mismatched = build_macos_targets(vec![observation(1, 41)], 99, b"fixed salt", |_| {
            Some(identity(42))
        });
        assert!(mismatched.is_empty());

        let targets = build_macos_targets(
            vec![observation(1, 41), observation(2, 41)],
            99,
            b"fixed salt",
            |pid| {
                query_count.set(query_count.get() + 1);
                Some(identity(pid))
            },
        );
        assert_eq!(targets.len(), 2);
        assert_eq!(query_count.get(), 1);
    }

    #[test]
    fn discovery_candidates_retain_complete_selection_inputs() {
        let expected_observation = observation(7, 41);
        let expected_identity = identity(41);
        let candidates = build_macos_candidates(
            vec![expected_observation.clone()],
            99,
            b"fixed salt",
            |_| Some(expected_identity.clone()),
        );

        assert_eq!(candidates.len(), 1);
        assert_eq!(candidates[0].observation, expected_observation);
        assert_eq!(candidates[0].identity, expected_identity);
        assert!(candidates[0].target_id.starts_with("macos-target:"));
    }

    #[test]
    fn retained_selection_requires_the_same_process_and_session_epoch() {
        let epoch = Arc::new(AtomicU64::new(0));
        let registry = SessionBoundTargetRegistry::new("process-a".into(), epoch);
        let provenance = registry.capture_provenance("uid-501".into());
        let persisted_id = provenance.persisted_target_id("selection-a");
        registry
            .insert_if_current("selection-a".into(), provenance, "retained")
            .unwrap();

        assert_eq!(
            registry.resolve(&persisted_id).unwrap().as_ref(),
            &"retained"
        );
        registry.invalidate_session();
        assert!(registry
            .resolve(&persisted_id)
            .unwrap_err()
            .contains("stale"));
    }

    #[test]
    fn persisted_fields_cannot_recreate_a_missing_or_restarted_selection() {
        let first_epoch = Arc::new(AtomicU64::new(0));
        let first = SessionBoundTargetRegistry::new("process-a".into(), first_epoch);
        let provenance = first.capture_provenance("uid-501".into());
        let persisted_id = provenance.persisted_target_id("selection-a");
        first
            .insert_if_current("selection-a".into(), provenance, "retained")
            .unwrap();

        let restarted = SessionBoundTargetRegistry::<&str>::new(
            "process-b".into(),
            Arc::new(AtomicU64::new(0)),
        );
        let error = restarted.resolve(&persisted_id).unwrap_err();
        assert!(error.contains("select the exact window again"));
    }

    #[test]
    fn transition_during_selection_prevents_registry_commit() {
        let registry =
            SessionBoundTargetRegistry::new("process-a".into(), Arc::new(AtomicU64::new(0)));
        let provenance = registry.capture_provenance("uid-501".into());
        registry.invalidate_session();

        assert!(registry
            .insert_if_current("selection-a".into(), provenance, "retained")
            .unwrap_err()
            .contains("stale"));
    }

    #[test]
    fn durable_process_identity_ignores_only_display_metadata() {
        let baseline = identity(41);
        let mut renamed = baseline.clone();
        renamed.application_name = "Localized editor name".into();
        assert!(durable_process_identity_matches(&baseline, &renamed));

        let mut relaunched = baseline.clone();
        relaunched.process_started_at = "launch-date:41d954fc50000000".into();
        assert!(!durable_process_identity_matches(&baseline, &relaunched));
    }

    #[test]
    fn cg_correlation_rejects_identical_same_process_window_bounds() {
        let selected = observation(7, 41);
        let same_process_peer = observation(8, 41);
        let error =
            unique_cg_window_for_correlation(vec![selected, same_process_peer], 7, 41).unwrap_err();
        assert!(error.contains("ambiguous"));
    }

    #[test]
    fn cg_correlation_ignores_foreign_process_bounds_but_requires_the_selected_id() {
        let selected = observation(7, 41);
        let foreign_peer = observation(8, 42);
        assert_eq!(
            unique_cg_window_for_correlation(vec![selected.clone(), foreign_peer], 7, 41,).unwrap(),
            selected
        );
        assert!(
            unique_cg_window_for_correlation(vec![observation(8, 41)], 7, 41)
                .unwrap_err()
                .contains("no longer available")
        );
    }
}

#[cfg(target_os = "macos")]
mod native_scaffolding {
    use std::{
        cell::Cell,
        ptr::NonNull,
        sync::{
            atomic::{AtomicBool, AtomicU64, Ordering},
            mpsc, Arc,
        },
        thread::{self, JoinHandle},
        time::{Duration, Instant},
    };

    use block2::RcBlock;
    use dispatch2::MainThreadBound;
    use objc2::{rc::Retained, runtime::AnyObject, MainThreadMarker};
    use objc2_app_kit::{
        NSApplication, NSApplicationActivationOptions, NSRunningApplication, NSWorkspace,
        NSWorkspaceDidWakeNotification, NSWorkspaceScreensDidSleepNotification,
        NSWorkspaceScreensDidWakeNotification, NSWorkspaceSessionDidBecomeActiveNotification,
        NSWorkspaceSessionDidResignActiveNotification, NSWorkspaceWillPowerOffNotification,
        NSWorkspaceWillSleepNotification,
    };
    use objc2_application_services::{AXError, AXUIElement, AXValue, AXValueType};
    use objc2_core_foundation::{
        kCFRunLoopDefaultMode, CFArray, CFBoolean, CFDictionary, CFRetained, CFRunLoop, CFString,
        CFType, CGPoint, CGSize,
    };
    use objc2_core_graphics::{
        CGDisplayBounds, CGDisplayPixelsHigh, CGDisplayPixelsWide, CGEvent, CGGetActiveDisplayList,
        CGMainDisplayID, CGSessionCopyCurrentDictionary,
    };
    use objc2_foundation::{NSNotification, NSNotificationCenter, NSString, NSURL};
    use parking_lot::{Mutex, RwLock};
    use tauri::{AppHandle, Manager};
    use uuid::Uuid;

    use crate::lifecycle::{
        run_on_main_thread_bounded, CancellationProbe, MainThreadBridgeOutcome,
        PendingMainThreadOperation,
    };
    use crate::model::{
        PermissionCapability, PermissionCapabilityState, SecureInputCapability, SecureInputState,
        UserSessionCapability, UserSessionState,
    };
    use crate::platform::{
        CapabilityChangedHandler, EnvironmentCapabilitySnapshot, PermissionLossHandler,
        UnsafeTransitionHandler,
    };
    use crate::schema_v2::{
        classify_macos_pointer_mapping, SchemaV2DisplayBounds, SchemaV2DisplaySnapshot,
        SchemaV2DisplayTopology, SchemaV2PointerMappingStatus, SchemaV2PointerPosition,
    };

    use super::{
        dictionary_i64, looks_set_aside, process_identity_from_application, query_macos_candidates,
        query_native_permission, query_retained_process_identity, query_window_observations,
        unique_cg_window, unique_cg_window_for_correlation, valid_window_bounds,
        window_bounds_match, MacNamedWindow, MacProcessIdentity, MacTargetCandidate,
        MacWindowBounds, MacWindowObservation, NativePermission, NativePermissionStatus,
        SchemaV2WindowTarget, SessionBoundTargetRegistry, TargetSessionProvenance,
    };

    const START_TIMEOUT: Duration = Duration::from_secs(2);
    const STOP_TIMEOUT: Duration = Duration::from_secs(2);
    const SECURE_INPUT_POLL_INTERVAL: Duration = Duration::from_millis(100);
    const PERMISSION_POLL_INTERVAL: Duration = Duration::from_millis(500);
    const CONTROL_POLL_INTERVAL: Duration = Duration::from_millis(10);
    const RUN_LOOP_SLICE_SECONDS: f64 = 0.01;
    const FOCUS_VERIFICATION_ATTEMPTS: usize = 100;
    const FOCUS_RUN_LOOP_SLICE_SECONDS: f64 = 0.01;
    const SET_ASIDE_SELECTION_TIMEOUT: Duration = Duration::from_millis(1_200);
    const FOCUS_OPERATION_TIMEOUT: Duration = Duration::from_millis(1_500);
    const POINTER_OPERATION_TIMEOUT: Duration = Duration::from_millis(1_500);
    const AX_MESSAGING_TIMEOUT_SECONDS: f32 = 0.1;
    /// For finding a window and bringing it to the front, when no input is held.
    const PATIENT_AX_MESSAGING_TIMEOUT_SECONDS: f32 = 0.5;
    const POINTER_READBACK_TOLERANCE_POINTS: f64 = 0.5;

    type PointerDispatch = Box<dyn FnOnce() -> Result<(), String> + Send>;
    type PlaybackDispatch = Box<dyn FnOnce() -> Result<(), String> + Send>;

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub(crate) struct MacTargetSelection {
        pub(crate) label: String,
        pub(crate) target: SchemaV2WindowTarget,
    }

    struct MacSelectionSnapshot {
        selection_nonce: String,
        provenance: TargetSessionProvenance,
        observation: MacWindowObservation,
        identity: MacProcessIdentity,
        label: String,
        target: SchemaV2WindowTarget,
    }

    struct RetainedMacSelection {
        snapshot: MacSelectionSnapshot,
        application: Retained<NSRunningApplication>,
        ax_window: CFRetained<AXUIElement>,
    }

    struct PreparedMacSelection {
        selection_nonce: String,
        provenance: TargetSessionProvenance,
        retained: RetainedMacSelection,
        selection: MacTargetSelection,
    }

    struct TargetSelectionRegistry {
        retained: SessionBoundTargetRegistry<RetainedMacSelection>,
    }

    impl TargetSelectionRegistry {
        fn new(lifecycle_epoch: Arc<AtomicU64>) -> Self {
            Self {
                retained: SessionBoundTargetRegistry::new(
                    Uuid::new_v4().simple().to_string(),
                    lifecycle_epoch,
                ),
            }
        }

        fn select(&self, discovery_target_id: &str) -> Result<MacTargetSelection, String> {
            let prepared = self.prepare_selection(discovery_target_id)?;
            self.commit_selection(prepared)
        }

        fn prepare_selection(
            &self,
            discovery_target_id: &str,
        ) -> Result<PreparedMacSelection, String> {
            super::require_native_permission(NativePermission::Accessibility)?;
            let user_session_id = query_active_session_user_id()?;
            let provenance = self.retained.capture_provenance(user_session_id);
            let mut candidate = unique_discovery_candidate(discovery_target_id)?;
            let (application, retained_identity) = query_retained_process_identity(
                candidate.identity.process_id,
            )
            .ok_or_else(|| {
                "macOS target process identity became incomplete during selection".to_string()
            })?;
            if !super::durable_process_identity_matches(&retained_identity, &candidate.identity) {
                return Err("macOS target process identity changed during selection".into());
            }
            candidate.observation = unique_cg_window_for_correlation(
                query_window_observations()?,
                candidate.observation.window_id,
                candidate.identity.process_id,
            )?;
            let ax_window = unique_ax_window(&candidate)?;
            // Only what the user reads: no later check compares a title.
            if let Ok(Some(title)) = ax_string_attribute(&ax_window, "AXTitle") {
                candidate.observation.title = Some(title);
            }
            candidate.label = super::macos_target_label(
                &candidate.observation,
                &candidate.identity,
                candidate.ordinal,
            );
            let selection_nonce = Uuid::new_v4().simple().to_string();
            let persisted_target_id = provenance.persisted_target_id(&selection_nonce);
            let title = candidate.observation.title.clone().unwrap_or_default();
            let target = SchemaV2WindowTarget::Macos {
                window_id: candidate.observation.window_id,
                process_id: candidate.identity.process_id,
                bundle_id: candidate.identity.bundle_id.clone(),
                executable_path: candidate.identity.executable_path.clone(),
                process_started_at: candidate.identity.process_started_at.clone(),
                user_session_id: persisted_target_id,
                title,
            };
            let retained = RetainedMacSelection {
                snapshot: MacSelectionSnapshot {
                    selection_nonce: selection_nonce.clone(),
                    provenance: provenance.clone(),
                    observation: candidate.observation,
                    identity: candidate.identity,
                    label: candidate.label,
                    target: target.clone(),
                },
                application,
                ax_window,
            };
            revalidate_retained_selection(&retained)?;
            let selection = MacTargetSelection {
                label: retained.snapshot.label.clone(),
                target,
            };
            Ok(PreparedMacSelection {
                selection_nonce,
                provenance,
                retained,
                selection,
            })
        }

        fn commit_selection(
            &self,
            prepared: PreparedMacSelection,
        ) -> Result<MacTargetSelection, String> {
            self.retained.insert_if_current(
                prepared.selection_nonce,
                prepared.provenance,
                prepared.retained,
            )?;
            Ok(prepared.selection)
        }

        /// The exact frame is proved after the window is brought forward.
        fn resolve_and_require_present(
            &self,
            target: &SchemaV2WindowTarget,
        ) -> Result<Arc<RetainedMacSelection>, String> {
            let retained = self.resolve(target)?;
            require_retained_window_present(&retained, &|| Ok(()))?;
            self.retained
                .require_current_provenance(&retained.snapshot.provenance)?;
            Ok(retained)
        }

        fn resolve(
            &self,
            target: &SchemaV2WindowTarget,
        ) -> Result<Arc<RetainedMacSelection>, String> {
            let SchemaV2WindowTarget::Macos {
                user_session_id, ..
            } = target
            else {
                return Err("macOS target registry rejected a foreign platform target".into());
            };
            let retained = self.retained.resolve(user_session_id)?;
            if retained
                .snapshot
                .provenance
                .persisted_target_id(&retained.snapshot.selection_nonce)
                != *user_session_id
            {
                return Err("saved macOS target selection nonce is inconsistent".into());
            }
            if retained.snapshot.target != *target {
                return Err("saved macOS target fields do not match the retained selection".into());
            }
            let current_user_session_id = query_active_session_user_id()?;
            if current_user_session_id != retained.snapshot.provenance.user_session_id {
                return Err("saved macOS target belongs to a different login session".into());
            }
            self.retained
                .require_current_provenance(&retained.snapshot.provenance)?;
            Ok(retained)
        }

        fn clear(&self) {
            self.retained.clear();
        }
    }

    /// Brings the window forward and proves that exactly it has the focus. Until it
    /// is forward, only its presence can be checked: Stage Manager reports a small
    /// picture's frame for a window that is set aside. No input is sent here, and a
    /// result without the exact proof is an error.
    #[allow(clippy::too_many_arguments)] // One closure for each native step, so that tests can replace it.
    fn run_focus_sequence(
        attempts: usize,
        mut still_present: impl FnMut() -> Result<(), String>,
        mut exact_revalidate: impl FnMut() -> Result<(), String>,
        mut guard: impl FnMut() -> Result<(), String>,
        mut activate: impl FnMut() -> Result<bool, String>,
        mut raise: impl FnMut() -> Result<(), String>,
        mut focused: impl FnMut() -> Result<bool, String>,
        mut wait: impl FnMut(),
    ) -> Result<(), String> {
        if attempts == 0 {
            return Err("macOS focus verification requires at least one attempt".into());
        }
        guard()?;
        still_present()?;
        guard()?;
        if !activate()? {
            return Err("macOS refused the target application activation request".into());
        }
        guard()?;
        still_present()?;
        guard()?;
        raise()?;
        guard()?;
        still_present()?;
        guard()?;
        if !activate()? {
            return Err("macOS refused target activation after AXRaise".into());
        }
        guard()?;

        let mut last_focus_error = None;
        for attempt in 0..attempts {
            guard()?;
            match focused() {
                Ok(true) => {
                    guard()?;
                    // The window can still be on its way to its full size.
                    match exact_revalidate().and_then(|()| {
                        guard()?;
                        focused()
                    }) {
                        Ok(true) => {
                            guard()?;
                            return Ok(());
                        }
                        Ok(false) => {}
                        Err(error) => last_focus_error = Some(error),
                    }
                }
                Ok(false) => {}
                Err(error) => last_focus_error = Some(error),
            }
            if attempt + 1 < attempts {
                wait();
            }
        }
        Err(last_focus_error.map_or_else(
            || {
                "macOS did not make the exact selected window frontmost and focused within the bounded verification period".into()
            },
            |error| format!("macOS exact-window focus verification failed: {error}"),
        ))
    }

    fn require_retained_focus_guard(
        retained: &RetainedMacSelection,
        lifecycle_epoch: &AtomicU64,
    ) -> Result<(), String> {
        super::require_native_permission(NativePermission::Accessibility)?;
        super::require_native_permission(NativePermission::EventPosting)?;
        let current_user_session_id = query_active_session_user_id()?;
        if current_user_session_id != retained.snapshot.provenance.user_session_id {
            return Err("saved macOS target belongs to a different login session".into());
        }
        if lifecycle_epoch.load(Ordering::SeqCst) != retained.snapshot.provenance.lifecycle_epoch {
            return Err(
                "macOS target selection is stale after an app or login-session transition; select it again"
                    .into(),
            );
        }
        let current_identity = process_identity_from_application(
            retained.snapshot.identity.process_id,
            &retained.application,
        )
        .ok_or_else(|| "retained macOS target process identity is incomplete".to_string())?;
        if !super::durable_process_identity_matches(&current_identity, &retained.snapshot.identity)
        {
            return Err("retained macOS target process identity changed".into());
        }
        if lifecycle_epoch.load(Ordering::SeqCst) != retained.snapshot.provenance.lifecycle_epoch {
            return Err(
                "macOS target selection changed during focus verification; select it again".into(),
            );
        }
        Ok(())
    }

    fn require_retained_focus_preconditions(
        retained: &RetainedMacSelection,
        lifecycle_epoch: &AtomicU64,
        continue_focus: &dyn Fn() -> Result<(), String>,
    ) -> Result<(), String> {
        continue_focus()?;
        require_retained_focus_guard(retained, lifecycle_epoch)?;
        revalidate_retained_selection_with_probe(retained, continue_focus)?;
        continue_focus()?;
        require_retained_focus_guard(retained, lifecycle_epoch)
    }

    fn require_retained_active_focus(retained: &RetainedMacSelection) -> Result<(), String> {
        if !retained.application.isActive() {
            return require_active_focus_policy(false, false, false);
        }
        let pid = i32::try_from(retained.snapshot.identity.process_id)
            .map_err(|_| "macOS target process ID did not fit the Accessibility API".to_string())?;
        let application = unsafe { AXUIElement::new_application(pid) };
        set_ax_messaging_timeout(&application)?;
        let focused = ax_copy_attribute(&application, "AXFocusedWindow")?
            .downcast::<AXUIElement>()
            .map_err(|_| "AXFocusedWindow was not an AXUIElement".to_string())?;
        require_active_focus_policy(
            true,
            ax_elements_equal(&focused, &retained.ax_window),
            retained.application.isActive(),
        )
    }

    fn require_active_focus_policy(
        application_was_active: bool,
        focused_window_matches: bool,
        application_is_still_active: bool,
    ) -> Result<(), String> {
        if !application_was_active {
            return Err("selected macOS target application is no longer active".into());
        }
        if !focused_window_matches || !application_is_still_active {
            return Err("selected macOS target window is no longer exactly focused".into());
        }
        Ok(())
    }

    fn focus_and_verify_retained_selection(
        retained: &RetainedMacSelection,
        lifecycle_epoch: &AtomicU64,
        cancelled: &dyn Fn() -> bool,
        deadline: Instant,
    ) -> Result<(), String> {
        with_patient_ax(Some(retained), || {
            focus_retained_selection(retained, lifecycle_epoch, cancelled, deadline)
        })
    }

    fn focus_retained_selection(
        retained: &RetainedMacSelection,
        lifecycle_epoch: &AtomicU64,
        cancelled: &dyn Fn() -> bool,
        deadline: Instant,
    ) -> Result<(), String> {
        let pid = i32::try_from(retained.snapshot.identity.process_id)
            .map_err(|_| "macOS target process ID did not fit the Accessibility API".to_string())?;
        let ax_application = unsafe { AXUIElement::new_application(pid) };
        set_ax_messaging_timeout(&ax_application)?;
        let continue_focus = || {
            if cancelled() {
                Err("macOS target operation was cancelled or emergency-stopped".into())
            } else if Instant::now() >= deadline {
                Err("macOS exact-window focus operation exceeded its bounded deadline".into())
            } else {
                Ok(())
            }
        };
        run_focus_sequence(
            FOCUS_VERIFICATION_ATTEMPTS,
            || {
                continue_focus()?;
                require_retained_window_present(retained, &continue_focus).map(|_| ())
            },
            || require_retained_focus_preconditions(retained, lifecycle_epoch, &continue_focus),
            || {
                continue_focus()?;
                require_retained_focus_guard(retained, lifecycle_epoch)
            },
            || {
                Ok(retained
                    .application
                    .activateWithOptions(NSApplicationActivationOptions::empty()))
            },
            || ax_raise(&retained.ax_window),
            || {
                if !retained.application.isActive() {
                    return Ok(false);
                }
                let focused = ax_copy_attribute(&ax_application, "AXFocusedWindow")?
                    .downcast::<AXUIElement>()
                    .map_err(|_| "AXFocusedWindow was not an AXUIElement".to_string())?;
                Ok(ax_elements_equal(&focused, &retained.ax_window)
                    && retained.application.isActive())
            },
            run_focus_run_loop_slice,
        )
    }

    fn run_focus_run_loop_slice() {
        CFRunLoop::run_in_mode(
            unsafe { kCFRunLoopDefaultMode },
            FOCUS_RUN_LOOP_SLICE_SECONDS,
            false,
        );
    }

    fn ax_raise(window: &AXUIElement) -> Result<(), String> {
        let raise = CFString::from_static_str("AXRaise");
        let error = unsafe { window.perform_action(&raise) };
        if error == AXError::Success {
            Ok(())
        } else {
            Err(format!("AXRaise was refused with AX error {}", error.0))
        }
    }

    #[allow(dead_code)] // Composed with the real pointer move by TIE-171.
    fn run_pointer_move_sequence(
        cancelled: &dyn Fn() -> bool,
        mut validate_before_move: impl FnMut() -> Result<(), String>,
        mut move_pointer: impl FnMut() -> Result<(), String>,
        mut read_pointer: impl FnMut() -> Result<(f64, f64), String>,
        mut validate_after_move: impl FnMut((f64, f64)) -> Result<(), String>,
        dispatch_action: impl FnOnce() -> Result<(), String>,
    ) -> Result<(), String> {
        require_pointer_not_cancelled(cancelled)?;
        validate_before_move()?;
        require_pointer_not_cancelled(cancelled)?;
        move_pointer()?;
        require_pointer_not_cancelled(cancelled)?;
        let observed = read_pointer()?;
        require_pointer_not_cancelled(cancelled)?;
        validate_after_move(observed)?;
        require_pointer_not_cancelled(cancelled)?;
        dispatch_action()
    }

    fn require_pointer_not_cancelled(cancelled: &dyn Fn() -> bool) -> Result<(), String> {
        if cancelled() {
            Err("macOS pointer action was cancelled or emergency-stopped".into())
        } else {
            Ok(())
        }
    }

    fn require_pointer_operation_continues(
        cancelled: &dyn Fn() -> bool,
        deadline: Instant,
    ) -> Result<(), String> {
        require_pointer_not_cancelled(cancelled)?;
        if Instant::now() >= deadline {
            Err("macOS pointer validation exceeded its bounded deadline".into())
        } else {
            Ok(())
        }
    }

    fn current_display_topology() -> Result<SchemaV2DisplayTopology, String> {
        let mut last_error = None;
        for _ in 0..3 {
            let first = match read_display_topology_snapshot() {
                Ok(snapshot) => snapshot,
                Err(error) => {
                    last_error = Some(error);
                    continue;
                }
            };
            let second = match read_display_topology_snapshot() {
                Ok(snapshot) => snapshot,
                Err(error) => {
                    last_error = Some(error);
                    continue;
                }
            };
            if first.fingerprint() == second.fingerprint() {
                return Ok(second);
            }
            last_error = Some("active display topology changed while it was inspected".into());
        }
        Err(last_error
            .unwrap_or_else(|| "active display topology could not be captured coherently".into()))
    }

    #[cfg(any(feature = "native-test-harness", feature = "macos-final-candidate"))]
    pub(crate) fn current_display_topology_for_native_test(
    ) -> Result<SchemaV2DisplayTopology, String> {
        current_display_topology()
    }

    #[cfg(feature = "macos-final-candidate")]
    pub(crate) fn current_own_window_ids_for_final_candidate(
    ) -> Result<std::collections::HashSet<u32>, String> {
        Ok(query_window_observations()?
            .into_iter()
            .filter(|observation| {
                observation.owner_pid == std::process::id() && observation.layer == 0
            })
            .map(|observation| observation.window_id)
            .collect())
    }

    #[cfg(feature = "macos-final-candidate")]
    /// False too when one of the windows is not found.
    pub(crate) fn windows_belong_to_different_apps(one: u32, other: u32) -> bool {
        let Ok(windows) = query_window_observations() else {
            return false;
        };
        let owner = |id: u32| {
            windows
                .iter()
                .find(|window| window.window_id == id)
                .map(|window| window.owner_pid)
        };
        owner(one)
            .zip(owner(other))
            .is_some_and(|(one, other)| one != other)
    }

    #[cfg(feature = "macos-final-candidate")]
    pub(crate) fn current_app_active_for_final_candidate() -> bool {
        NSRunningApplication::currentApplication().isActive()
    }

    fn read_display_topology_snapshot() -> Result<SchemaV2DisplayTopology, String> {
        let mut count = 0;
        let count_error = unsafe { CGGetActiveDisplayList(0, std::ptr::null_mut(), &mut count) };
        if count_error.0 != 0 || count == 0 {
            return Err(format!(
                "active display topology could not be enumerated (CG error {})",
                count_error.0
            ));
        }
        let mut display_ids = vec![0; count as usize];
        let list_error =
            unsafe { CGGetActiveDisplayList(count, display_ids.as_mut_ptr(), &mut count) };
        if list_error.0 != 0 || count == 0 {
            return Err(format!(
                "active display topology could not be read (CG error {})",
                list_error.0
            ));
        }
        display_ids.truncate(count as usize);
        let main_display = CGMainDisplayID();
        let displays = display_ids
            .into_iter()
            .map(|display_id| {
                let bounds = CGDisplayBounds(display_id);
                let pixels_wide = u32::try_from(CGDisplayPixelsWide(display_id)).map_err(|_| {
                    "active display pixel width exceeded the schema-v2 range".to_string()
                })?;
                let pixels_high = u32::try_from(CGDisplayPixelsHigh(display_id)).map_err(|_| {
                    "active display pixel height exceeded the schema-v2 range".to_string()
                })?;
                let width = bounds.size.width;
                let height = bounds.size.height;
                SchemaV2DisplaySnapshot::new(
                    display_id,
                    display_id == main_display,
                    SchemaV2DisplayBounds::new(bounds.origin.x, bounds.origin.y, width, height)?,
                    pixels_wide,
                    pixels_high,
                    f64::from(pixels_wide) / width,
                    f64::from(pixels_high) / height,
                )
            })
            .collect::<Result<Vec<_>, String>>()?;
        let topology = SchemaV2DisplayTopology::new(displays)?;
        let mut final_count = 0;
        let final_count_error =
            unsafe { CGGetActiveDisplayList(0, std::ptr::null_mut(), &mut final_count) };
        if final_count_error.0 != 0 || final_count != count {
            return Err("active display topology changed while it was inspected".into());
        }
        Ok(topology)
    }

    fn require_pointer_mapping(position: &SchemaV2PointerPosition) -> Result<(), String> {
        let current = current_display_topology()?;
        match classify_macos_pointer_mapping(position, &current) {
            SchemaV2PointerMappingStatus::Exact => Ok(()),
            SchemaV2PointerMappingStatus::TopologyChanged => {
                Err("macOS pointer topology changed; re-record the pointer action".into())
            }
            SchemaV2PointerMappingStatus::OutOfBounds => {
                Err("macOS pointer action point is outside every active display".into())
            }
            SchemaV2PointerMappingStatus::Ambiguous => {
                Err("macOS pointer action point maps to more than one active display".into())
            }
        }
    }

    fn require_secure_input_clear() -> Result<(), String> {
        let secure_input = query_secure_input();
        if secure_input.state == SecureInputState::Clear {
            Ok(())
        } else {
            Err("Secure Event Input is active; macOS pointer dispatch is refused".into())
        }
    }

    fn pointer_points_match(left: (f64, f64), right: (f64, f64)) -> bool {
        (left.0 - right.0).abs() <= POINTER_READBACK_TOLERANCE_POINTS
            && (left.1 - right.1).abs() <= POINTER_READBACK_TOLERANCE_POINTS
    }

    fn require_pointer_readback(
        position: &SchemaV2PointerPosition,
        observed: (f64, f64),
    ) -> Result<(), String> {
        if !observed.0.is_finite() || !observed.1.is_finite() {
            return Err("macOS cursor readback returned a non-finite point".into());
        }
        let expected = (position.x.get(), position.y.get());
        if pointer_points_match(observed, expected) {
            Ok(())
        } else {
            Err("macOS cursor was displaced before the targeted action could post".into())
        }
    }

    fn current_cursor_point() -> Result<(f64, f64), String> {
        let event = CGEvent::new(None)
            .ok_or_else(|| "macOS cursor location could not be read".to_string())?;
        let point = CGEvent::location(Some(&event));
        if point.x.is_finite() && point.y.is_finite() {
            Ok((point.x, point.y))
        } else {
            Err("macOS cursor location was not finite".into())
        }
    }

    fn bounds_contains_point(bounds: MacWindowBounds, point: (f64, f64)) -> bool {
        point.0 >= bounds.x
            && point.0 < bounds.x + bounds.width
            && point.1 >= bounds.y
            && point.1 < bounds.y + bounds.height
    }

    fn require_cg_pointer_owner(
        retained: &RetainedMacSelection,
        point: (f64, f64),
    ) -> Result<(), String> {
        require_cg_pointer_owner_from(
            query_window_observations()?,
            retained.snapshot.observation.window_id,
            retained.snapshot.identity.process_id,
            point,
        )
    }

    /// `kCGCursorWindowLevel`. For a moment after typing, macOS lists the pointer
    /// itself as the topmost window. It covers nothing.
    const CURSOR_WINDOW_LAYER: i64 = 2_147_483_630;

    fn require_cg_pointer_owner_from(
        observations: Vec<MacWindowObservation>,
        selected_window_id: u32,
        selected_process_id: u32,
        point: (f64, f64),
    ) -> Result<(), String> {
        let owner = observations
            .into_iter()
            .find(|window| {
                window.layer != CURSOR_WINDOW_LAYER
                    && valid_window_bounds(window.bounds)
                    && bounds_contains_point(window.bounds, point)
            })
            .ok_or_else(|| {
                "macOS pointer destination has no inspectable on-screen owner".to_string()
            })?;
        if owner.window_id != selected_window_id
            || owner.owner_pid != selected_process_id
            || owner.layer != 0
        {
            return Err(
                "macOS pointer destination is covered by a different on-screen surface".into(),
            );
        }
        Ok(())
    }

    fn ax_role_is_protected(role: &str, subrole: Option<&str>) -> bool {
        fn is_forbidden(value: &str) -> bool {
            let value = value.to_ascii_lowercase();
            value.contains("secure")
                || matches!(
                    value.as_str(),
                    "axsheet"
                        | "axpopover"
                        | "axmenu"
                        | "axmenubar"
                        | "axdrawer"
                        | "axsystemdialog"
                )
        }
        is_forbidden(role) || subrole.is_some_and(is_forbidden)
    }

    fn require_ax_pointer_anchor_policy(
        hit_process_id: i32,
        expected_process_id: i32,
        forbidden_destination: bool,
        hit_is_selected: bool,
        top_level_is_selected: bool,
        window_is_selected: bool,
    ) -> Result<(), String> {
        if hit_process_id != expected_process_id {
            return Err("macOS pointer destination belongs to a different application".into());
        }
        if forbidden_destination {
            return Err(
                "macOS pointer destination is protected or is a transient overlay and cannot be targeted"
                    .into(),
            );
        }
        if hit_is_selected {
            return Ok(());
        }
        if !top_level_is_selected {
            return Err(
                "macOS pointer destination belongs to a different same-application surface".into(),
            );
        }
        if !window_is_selected {
            return Err(
                "macOS pointer destination belongs to a different same-application window".into(),
            );
        }
        Ok(())
    }

    fn require_ax_pointer_owner(
        retained: &RetainedMacSelection,
        point: (f64, f64),
    ) -> Result<(), String> {
        let system = unsafe { AXUIElement::new_system_wide() };
        set_ax_messaging_timeout(&system)?;
        let mut raw: *const AXUIElement = std::ptr::null();
        let error = unsafe {
            system.copy_element_at_position(point.0 as f32, point.1 as f32, NonNull::from(&mut raw))
        };
        if error != AXError::Success {
            return Err(format!(
                "macOS pointer destination could not be inspected (AX error {})",
                error.0
            ));
        }
        let raw = NonNull::new(raw.cast_mut()).ok_or_else(|| {
            "macOS pointer destination inspection returned no element".to_string()
        })?;
        let hit = unsafe { CFRetained::from_raw(raw) };
        set_ax_messaging_timeout(&hit)?;
        let hit_pid = ax_element_pid(&hit)?;
        let expected_pid = i32::try_from(retained.snapshot.identity.process_id)
            .map_err(|_| "macOS target process ID did not fit the Accessibility API".to_string())?;
        let role = ax_string_attribute(&hit, "AXRole")?
            .ok_or_else(|| "macOS pointer destination role was unavailable".to_string())?;
        let subrole = ax_optional_string_attribute(&hit, "AXSubrole")?;
        let forbidden_destination = ax_role_is_protected(&role, subrole.as_deref());
        let hit_is_selected = ax_elements_equal(&hit, &retained.ax_window);
        let (top_level_is_selected, window_is_selected) = if hit_is_selected {
            (true, true)
        } else {
            let top_level = ax_copy_attribute(&hit, "AXTopLevelUIElement")?
                .downcast::<AXUIElement>()
                .map_err(|_| "AXTopLevelUIElement was not an AXUIElement".to_string())?;
            let window = ax_copy_attribute(&hit, "AXWindow")?
                .downcast::<AXUIElement>()
                .map_err(|_| "AXWindow was not an AXUIElement".to_string())?;
            (
                ax_elements_equal(&top_level, &retained.ax_window),
                ax_elements_equal(&window, &retained.ax_window),
            )
        };
        require_ax_pointer_anchor_policy(
            hit_pid,
            expected_pid,
            forbidden_destination,
            hit_is_selected,
            top_level_is_selected,
            window_is_selected,
        )
    }

    fn require_pointer_destination(
        retained: &RetainedMacSelection,
        lifecycle_epoch: &AtomicU64,
        position: &SchemaV2PointerPosition,
        cancelled: &dyn Fn() -> bool,
        deadline: Instant,
    ) -> Result<(), String> {
        require_pointer_operation_continues(cancelled, deadline)?;
        require_retained_focus_guard(retained, lifecycle_epoch)?;
        require_pointer_operation_continues(cancelled, deadline)?;
        require_secure_input_clear()?;
        require_pointer_mapping(position)?;
        let point = (position.x.get(), position.y.get());
        require_cg_pointer_owner(retained, point)?;
        require_ax_pointer_owner(retained, point)?;
        require_pointer_operation_continues(cancelled, deadline)?;
        require_retained_focus_preconditions(retained, lifecycle_epoch, &|| {
            require_pointer_operation_continues(cancelled, deadline)
        })?;
        require_secure_input_clear()?;
        require_pointer_mapping(position)?;
        require_retained_active_focus(retained)?;
        require_cg_pointer_owner(retained, point)?;
        require_ax_pointer_owner(retained, point)?;
        require_pointer_operation_continues(cancelled, deadline)?;
        require_retained_active_focus(retained)
    }

    fn unique_discovery_candidate(target_id: &str) -> Result<MacTargetCandidate, String> {
        let mut matches = query_macos_candidates()?
            .into_iter()
            .filter(|candidate| candidate.target_id == target_id);
        let candidate = matches.next().ok_or_else(|| {
            "macOS discovery target is stale; refresh and select the exact window again".to_string()
        })?;
        if matches.next().is_some() {
            return Err("macOS discovery target identity was ambiguous".into());
        }
        Ok(candidate)
    }

    /// Brings a window forward that Stage Manager has set aside, because only then can
    /// it be identified exactly. Returns whether it changed which app is in front. The
    /// caller still selects, or refuses, with the usual exact checks. The run loop runs
    /// here, so the caller must not hold the target registry.
    fn bring_set_aside_target_forward(
        discovery_target_id: &str,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<bool, String> {
        super::require_native_permission(NativePermission::Accessibility)?;
        let candidate = unique_discovery_candidate(discovery_target_id)?;
        let pid = i32::try_from(candidate.identity.process_id)
            .map_err(|_| "macOS target process ID did not fit the Accessibility API".to_string())?;
        let mut windows = Vec::new();
        for element in ax_target_elements(pid)? {
            if !ax_is_standard_window(&element, pid)? {
                continue;
            }
            let frame = ax_frame(&element)?;
            if window_bounds_match(frame, candidate.observation.bounds) {
                return Ok(false);
            }
            if looks_set_aside(frame, candidate.observation.bounds) {
                windows.push(element);
            }
        }
        if windows.is_empty() {
            return Ok(false);
        }
        let titles = windows
            .iter()
            .map(|window| ax_string_attribute(window, "AXTitle").ok().flatten())
            .collect::<Vec<_>>();
        let (application, identity) =
            query_retained_process_identity(candidate.identity.process_id).ok_or_else(|| {
                "macOS target process identity became incomplete during selection".to_string()
            })?;
        if !super::durable_process_identity_matches(&identity, &candidate.identity) {
            return Err("macOS target process identity changed during selection".into());
        }
        if cancelled() {
            return Err("macOS target selection was cancelled".into());
        }

        let deadline = Instant::now() + SET_ASIDE_SELECTION_TIMEOUT;
        application.activateWithOptions(NSApplicationActivationOptions::empty());
        if let Some(index) = super::window_to_raise(&titles, candidate.observation.title.as_deref())
        {
            // A refusal shows as a missing exact match below.
            let _ = ax_raise(&windows[index]);
        }
        while !cancelled() && Instant::now() < deadline {
            run_focus_run_loop_slice();
            let exact = unique_discovery_candidate(discovery_target_id)
                .is_ok_and(|current| unique_ax_window(&current).is_ok());
            if exact {
                break;
            }
        }
        Ok(true)
    }

    fn unique_ax_window(candidate: &MacTargetCandidate) -> Result<CFRetained<AXUIElement>, String> {
        let pid = i32::try_from(candidate.identity.process_id)
            .map_err(|_| "macOS target process ID did not fit the Accessibility API".to_string())?;
        let mut matches = Vec::new();
        for element in ax_target_elements(pid)? {
            if ax_window_correlates(&element, pid, candidate.observation.bounds)? {
                matches.push(element);
            }
        }
        if matches.len() > 1 {
            return Err("macOS target Accessibility window correlation is ambiguous".into());
        }
        matches.pop().ok_or_else(|| {
            "macOS target has no complete public-API Accessibility window correlation. If Stage Manager has set the window aside, Shift-click its small picture to show it next to this app, then select it again.".to_string()
        })
    }

    fn revalidate_retained_selection(retained: &RetainedMacSelection) -> Result<(), String> {
        revalidate_retained_selection_with_probe(retained, &|| Ok(()))
    }

    /// Checks everything about the retained window except its frame, and returns the
    /// current windows of the application.
    fn require_retained_window_present(
        retained: &RetainedMacSelection,
        continue_operation: &dyn Fn() -> Result<(), String>,
    ) -> Result<Vec<CFRetained<AXUIElement>>, String> {
        continue_operation()?;
        let snapshot = &retained.snapshot;
        let current_identity =
            process_identity_from_application(snapshot.identity.process_id, &retained.application)
                .ok_or_else(|| {
                    "retained macOS target process identity is incomplete".to_string()
                })?;
        if !super::durable_process_identity_matches(&current_identity, &snapshot.identity) {
            return Err("retained macOS target process identity changed".into());
        }

        continue_operation()?;
        unique_cg_window(
            &query_window_observations()?,
            snapshot.observation.window_id,
            snapshot.observation.owner_pid,
        )?;
        continue_operation()?;
        let queried_identity = super::query_process_identity(snapshot.identity.process_id)
            .ok_or_else(|| "current macOS target process identity is incomplete".to_string())?;
        if !super::durable_process_identity_matches(&queried_identity, &snapshot.identity) {
            return Err(
                "current macOS target process identity does not match the retained app".into(),
            );
        }

        let pid = i32::try_from(snapshot.identity.process_id)
            .map_err(|_| "macOS target process ID did not fit the Accessibility API".to_string())?;
        continue_operation()?;
        let elements = ax_target_elements(pid)?;
        continue_operation()?;
        let retained_is_current = elements
            .iter()
            .any(|element| ax_elements_equal(element, &retained.ax_window));
        if !retained_is_current {
            return Err(
                "retained Accessibility window is absent from the current AXWindows list".into(),
            );
        }
        Ok(elements)
    }

    fn revalidate_retained_selection_with_probe(
        retained: &RetainedMacSelection,
        continue_operation: &dyn Fn() -> Result<(), String>,
    ) -> Result<(), String> {
        let elements = require_retained_window_present(retained, continue_operation)?;
        let snapshot = &retained.snapshot;
        let pid = i32::try_from(snapshot.identity.process_id)
            .map_err(|_| "macOS target process ID did not fit the Accessibility API".to_string())?;
        continue_operation()?;
        let observation = unique_cg_window_for_correlation(
            query_window_observations()?,
            snapshot.observation.window_id,
            snapshot.observation.owner_pid,
        )?;
        let mut matching = 0;
        for element in &elements {
            continue_operation()?;
            if ax_window_correlates(element, pid, observation.bounds)? {
                matching += 1;
            }
        }
        continue_operation()?;
        if matching != 1 || !ax_window_correlates(&retained.ax_window, pid, observation.bounds)? {
            return Err(if matching > 1 {
                "retained macOS target Accessibility correlation became ambiguous".into()
            } else {
                "retained macOS target Accessibility correlation is no longer exact".into()
            });
        }
        Ok(())
    }

    fn ax_target_elements(target_pid: i32) -> Result<Vec<CFRetained<AXUIElement>>, String> {
        let application = unsafe { AXUIElement::new_application(target_pid) };
        set_ax_messaging_timeout(&application)?;
        let windows = ax_copy_attribute(&application, "AXWindows")?
            .downcast::<CFArray>()
            .map_err(|_| "AXWindows was not a CFArray".to_string())?;
        let windows = unsafe { windows.cast_unchecked::<AXUIElement>() };
        windows
            .iter()
            .map(|window| {
                set_ax_messaging_timeout(&window)?;
                Ok(window)
            })
            .collect()
    }

    /// The windows of an app without the minimized ones, which are not listed. Without
    /// one of them, another could be taken for it, so any failure gives up on the app.
    pub(super) fn named_windows(process_id: u32) -> Result<Vec<MacNamedWindow>, String> {
        let pid = i32::try_from(process_id)
            .map_err(|_| "macOS target process ID did not fit the Accessibility API".to_string())?;
        let mut windows = Vec::new();
        for element in ax_target_elements(pid)? {
            if ax_is_minimized(&element)? {
                continue;
            }
            windows.push(MacNamedWindow {
                bounds: ax_frame(&element)?,
                title: ax_optional_string_attribute(&element, "AXTitle")?
                    .filter(|title| !title.trim().is_empty()),
            });
        }
        Ok(windows)
    }

    fn ax_is_minimized(element: &AXUIElement) -> Result<bool, String> {
        let attribute = CFString::from_static_str("AXMinimized");
        let mut raw: *const CFType = std::ptr::null();
        let error = unsafe { element.copy_attribute_value(&attribute, NonNull::from(&mut raw)) };
        if error == AXError::NoValue || error == AXError::AttributeUnsupported {
            return Ok(false);
        }
        if error != AXError::Success {
            return Err(format!("{attribute} failed with AX error {}", error.0));
        }
        let raw = NonNull::new(raw.cast_mut())
            .ok_or_else(|| format!("{attribute} returned success with a null value"))?;
        let value = unsafe { CFRetained::from_raw(raw) };
        Ok(value
            .downcast_ref::<CFBoolean>()
            .is_some_and(CFBoolean::as_bool))
    }

    thread_local! {
        static AX_MESSAGING_TIMEOUT: Cell<f32> = const { Cell::new(AX_MESSAGING_TIMEOUT_SECONDS) };
    }

    /// Gives a busy app more time to answer the questions of this operation. The
    /// checks right before input keep the short time, so that they stay fresh.
    fn with_patient_ax<T>(
        retained: Option<&RetainedMacSelection>,
        operation: impl FnOnce() -> Result<T, String>,
    ) -> Result<T, String> {
        struct Restore<'a>(Option<&'a RetainedMacSelection>);
        impl Drop for Restore<'_> {
            fn drop(&mut self) {
                AX_MESSAGING_TIMEOUT.set(AX_MESSAGING_TIMEOUT_SECONDS);
                if let Some(retained) = self.0 {
                    let _ = set_ax_messaging_timeout(&retained.ax_window);
                }
            }
        }
        let _restore = Restore(retained);
        AX_MESSAGING_TIMEOUT.set(PATIENT_AX_MESSAGING_TIMEOUT_SECONDS);
        // The chosen window is kept between operations, with a time of its own.
        if let Some(retained) = retained {
            set_ax_messaging_timeout(&retained.ax_window)?;
        }
        operation()
    }

    fn set_ax_messaging_timeout(element: &AXUIElement) -> Result<(), String> {
        let error = unsafe { element.set_messaging_timeout(AX_MESSAGING_TIMEOUT.get()) };
        if error == AXError::Success {
            Ok(())
        } else {
            Err(format!(
                "failed to bound the Accessibility messaging timeout with AX error {}",
                error.0
            ))
        }
    }

    fn ax_window_correlates(
        element: &AXUIElement,
        target_pid: i32,
        bounds: MacWindowBounds,
    ) -> Result<bool, String> {
        Ok(ax_is_standard_window(element, target_pid)?
            && window_bounds_match(ax_frame(element)?, bounds))
    }

    fn ax_is_standard_window(element: &AXUIElement, target_pid: i32) -> Result<bool, String> {
        if ax_element_pid(element)? != target_pid {
            return Err("AXWindows contained an element owned by a different process".into());
        }
        let role = ax_string_attribute(element, "AXRole")?
            .ok_or_else(|| "AX window role was missing or not a string".to_string())?;
        let subrole = ax_string_attribute(element, "AXSubrole")?
            .ok_or_else(|| "AX window subrole was missing or not a string".to_string())?;
        Ok(role == "AXWindow" && subrole == "AXStandardWindow")
    }

    fn ax_copy_attribute(
        element: &AXUIElement,
        attribute: &str,
    ) -> Result<CFRetained<CFType>, String> {
        let attribute = CFString::from_str(attribute);
        let mut raw: *const CFType = std::ptr::null();
        let error = unsafe { element.copy_attribute_value(&attribute, NonNull::from(&mut raw)) };
        if error != AXError::Success {
            return Err(format!("{attribute} failed with AX error {}", error.0));
        }
        let raw = NonNull::new(raw.cast_mut())
            .ok_or_else(|| format!("{attribute} returned success with a null value"))?;
        Ok(unsafe { CFRetained::from_raw(raw) })
    }

    fn ax_element_pid(element: &AXUIElement) -> Result<i32, String> {
        let mut pid = 0;
        let error = unsafe { element.pid(NonNull::from(&mut pid)) };
        if error == AXError::Success && pid > 0 {
            Ok(pid)
        } else {
            Err(format!(
                "AXUIElementGetPid failed with AX error {}",
                error.0
            ))
        }
    }

    fn ax_string_attribute(
        element: &AXUIElement,
        attribute: &str,
    ) -> Result<Option<String>, String> {
        let value = ax_copy_attribute(element, attribute)?;
        Ok(value
            .downcast::<CFString>()
            .ok()
            .map(|value| value.to_string()))
    }

    fn ax_optional_string_attribute(
        element: &AXUIElement,
        attribute: &str,
    ) -> Result<Option<String>, String> {
        let attribute = CFString::from_str(attribute);
        let mut raw: *const CFType = std::ptr::null();
        let error = unsafe { element.copy_attribute_value(&attribute, NonNull::from(&mut raw)) };
        if error == AXError::NoValue || error == AXError::AttributeUnsupported {
            return Ok(None);
        }
        if error != AXError::Success {
            return Err(format!("{attribute} failed with AX error {}", error.0));
        }
        let raw = NonNull::new(raw.cast_mut())
            .ok_or_else(|| format!("{attribute} returned success with a null value"))?;
        let value = unsafe { CFRetained::from_raw(raw) };
        value
            .downcast::<CFString>()
            .map(|value| Some(value.to_string()))
            .map_err(|_| format!("{attribute} was not a string"))
    }

    fn ax_frame(element: &AXUIElement) -> Result<MacWindowBounds, String> {
        let position = ax_copy_attribute(element, "AXPosition")?
            .downcast::<AXValue>()
            .map_err(|_| "AXPosition was not AXValue".to_string())?;
        let size = ax_copy_attribute(element, "AXSize")?
            .downcast::<AXValue>()
            .map_err(|_| "AXSize was not AXValue".to_string())?;
        let mut point = CGPoint::ZERO;
        let mut dimensions = CGSize::ZERO;
        let point_ok =
            unsafe { position.value(AXValueType::CGPoint, NonNull::from(&mut point).cast()) };
        let size_ok =
            unsafe { size.value(AXValueType::CGSize, NonNull::from(&mut dimensions).cast()) };
        if !point_ok || !size_ok {
            return Err("AX position or size could not be decoded".into());
        }
        Ok(MacWindowBounds {
            x: point.x,
            y: point.y,
            width: dimensions.width,
            height: dimensions.height,
        })
    }

    fn ax_elements_equal(left: &AXUIElement, right: &AXUIElement) -> bool {
        let left: &CFType = left;
        let right: &CFType = right;
        left == right
    }

    pub(crate) fn open_permission_settings(
        app: &AppHandle,
        permission: NativePermission,
    ) -> Result<(), String> {
        let url = permission_settings_url(permission);
        let open = move || open_permission_settings_now(url);
        if MainThreadMarker::new().is_some() {
            return open();
        }
        match run_on_main_thread_bounded(app, START_TIMEOUT, Arc::new(|| false), move |gate| {
            gate.commit(open)
        })? {
            MainThreadBridgeOutcome::Completed(()) => Ok(()),
            MainThreadBridgeOutcome::Pending(pending) => pending.wait(START_TIMEOUT),
        }
    }

    fn permission_settings_url(permission: NativePermission) -> &'static str {
        match permission {
            NativePermission::InputMonitoring => {
                "x-apple.systempreferences:com.apple.preference.security?Privacy_ListenEvent"
            }
            NativePermission::EventPosting | NativePermission::Accessibility => {
                "x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility"
            }
        }
    }

    fn open_permission_settings_now(url: &'static str) -> Result<(), String> {
        let url_string = NSString::from_str(url);
        let url = NSURL::URLWithString(&url_string)
            .ok_or_else(|| "the macOS Privacy & Security settings URL was invalid".to_string())?;
        if NSWorkspace::sharedWorkspace().openURL(&url) {
            Ok(())
        } else {
            Err("macOS refused to open Privacy & Security settings".into())
        }
    }

    #[link(name = "Carbon", kind = "framework")]
    extern "C" {
        fn IsSecureEventInputEnabled() -> u8;
    }

    static SECURE_INPUT_QUERY_GATE: Mutex<()> = Mutex::new(());

    type ObserverToken = Retained<AnyObject>;

    struct ObserverRegistration {
        center: Retained<NSNotificationCenter>,
        tokens: Vec<ObserverToken>,
    }

    struct EnvironmentState {
        capabilities: RwLock<EnvironmentCapabilityState>,
        initialization_error: RwLock<Option<String>>,
        revision: Arc<AtomicU64>,
        lifecycle_unsafe: AtomicBool,
        lifecycle_observation_epoch: AtomicU64,
        lifecycle_classified_epoch: AtomicU64,
        target_session_epoch: Arc<AtomicU64>,
        unsafe_transition: UnsafeTransitionHandler,
        permission_loss: PermissionLossHandler,
        capability_changed: CapabilityChangedHandler,
    }

    struct EnvironmentCapabilityState {
        permissions: PermissionCapabilitySet,
        secure_input: Option<SecureInputCapability>,
        user_session: UserSessionCapability,
    }

    #[derive(Clone, PartialEq, Eq)]
    struct PermissionCapabilitySet {
        recording: PermissionCapability,
        input_posting: PermissionCapability,
        target_control: PermissionCapability,
    }

    impl EnvironmentState {
        fn set_initialization_error(&self, error: String) {
            let changed = {
                let mut current = self.initialization_error.write();
                if current.as_ref() == Some(&error) {
                    false
                } else {
                    *current = Some(error);
                    true
                }
            };
            if changed {
                self.revision.fetch_add(1, Ordering::SeqCst);
                (self.capability_changed)();
            }
        }

        fn update_session(&self, next: UserSessionCapability) {
            {
                let mut capabilities = self.capabilities.write();
                if capabilities.user_session == next {
                    return;
                }
                capabilities.user_session = next;
                self.revision.fetch_add(1, Ordering::SeqCst);
            }
        }

        fn observe_secure_input(&self, next: SecureInputCapability) {
            let previous = {
                let mut capabilities = self.capabilities.write();
                if capabilities.secure_input.as_ref() == Some(&next) {
                    return;
                }
                let previous = capabilities.secure_input.clone();
                capabilities.secure_input = Some(next.clone());
                self.revision.fetch_add(1, Ordering::SeqCst);
                previous
            };
            if previous.is_some() && next.state != SecureInputState::Clear {
                let reason = next
                    .detail
                    .clone()
                    .unwrap_or_else(|| "Secure Event Input state is not clear".into());
                (self.unsafe_transition)(reason);
            }
            (self.capability_changed)();
        }

        fn observe_permissions(&self, next: PermissionCapabilitySet) {
            let losses = {
                let mut capabilities = self.capabilities.write();
                if capabilities.permissions == next {
                    return;
                }
                let previous = capabilities.permissions.clone();
                let losses = permission_losses(&previous, &next);
                capabilities.permissions = next;
                self.revision.fetch_add(1, Ordering::SeqCst);
                losses
            };
            if !losses.is_empty() {
                (self.permission_loss)(format!(
                    "macOS permission became unavailable: {}",
                    losses.join("; ")
                ));
            }
            (self.capability_changed)();
        }

        fn handle_event(&self, event: EnvironmentEvent, observation_epoch: u64) {
            if observation_epoch <= self.lifecycle_classified_epoch.load(Ordering::SeqCst) {
                return;
            }
            match event {
                EnvironmentEvent::SessionResigned => {
                    self.update_session(UserSessionCapability::new(
                        UserSessionState::Inactive,
                        Some("the active GUI session resigned".into()),
                    ))
                }
                EnvironmentEvent::WillSleep => self.update_session(UserSessionCapability::new(
                    UserSessionState::Inactive,
                    Some("the system is preparing to sleep".into()),
                )),
                EnvironmentEvent::WillPowerOff => self.update_session(UserSessionCapability::new(
                    UserSessionState::Inactive,
                    Some("the user session is preparing to log out or power off".into()),
                )),
                EnvironmentEvent::ScreensSlept => self.update_session(UserSessionCapability::new(
                    UserSessionState::Inactive,
                    Some("the session screens went to sleep".into()),
                )),
                EnvironmentEvent::SessionBecameActive
                | EnvironmentEvent::Woke
                | EnvironmentEvent::ScreensWoke => self.revalidate_after_return(),
            }
            self.lifecycle_classified_epoch
                .fetch_max(observation_epoch, Ordering::SeqCst);
            (self.capability_changed)();
        }

        fn signal_event(&self, event: EnvironmentEvent) -> u64 {
            // Retained target capabilities become unusable synchronously with
            // the AppKit notification, before deferred lifecycle work runs.
            self.target_session_epoch.fetch_add(1, Ordering::SeqCst);
            let observation_epoch = self
                .lifecycle_observation_epoch
                .fetch_add(1, Ordering::SeqCst)
                + 1;
            let (reason, always_signal) = match event {
                EnvironmentEvent::SessionResigned => ("the active GUI session resigned", false),
                EnvironmentEvent::WillSleep => ("the system is preparing to sleep", false),
                EnvironmentEvent::WillPowerOff => {
                    ("the user session is preparing to log out or power off", false)
                }
                EnvironmentEvent::ScreensSlept => ("the session screens went to sleep", false),
                EnvironmentEvent::SessionBecameActive => (
                    "the active GUI session returned and native work requires a fresh explicit start",
                    true,
                ),
                EnvironmentEvent::Woke | EnvironmentEvent::ScreensWoke => (
                    "the system or session display woke and native work requires a fresh explicit start",
                    true,
                ),
            };
            let should_signal = if always_signal {
                self.lifecycle_unsafe.store(true, Ordering::SeqCst);
                true
            } else {
                !self.lifecycle_unsafe.swap(true, Ordering::SeqCst)
            };
            if should_signal {
                // Production wiring only advances an atomic epoch and enqueues cleanup.
                // It must remain safe to call inline from an AppKit notification block.
                (self.unsafe_transition)(reason.into());
            }
            observation_epoch
        }

        fn revalidate_after_return(&self) {
            let next = query_user_session();
            self.lifecycle_unsafe
                .store(next.state != UserSessionState::Active, Ordering::SeqCst);
            self.update_session(next);
        }

        fn user_session_snapshot(&self) -> UserSessionCapability {
            if self.lifecycle_classified_epoch.load(Ordering::SeqCst)
                < self.lifecycle_observation_epoch.load(Ordering::SeqCst)
            {
                return UserSessionCapability::new(
                    UserSessionState::Unknown,
                    Some("a macOS session lifecycle transition is awaiting revalidation".into()),
                );
            }
            self.capabilities.read().user_session.clone()
        }
    }

    #[derive(Clone, Copy)]
    enum EnvironmentEvent {
        SessionResigned,
        SessionBecameActive,
        WillSleep,
        Woke,
        WillPowerOff,
        ScreensSlept,
        ScreensWoke,
    }

    enum EnvironmentEventCommand {
        Observe {
            event: EnvironmentEvent,
            observation_epoch: u64,
        },
        Stop(mpsc::SyncSender<()>),
    }

    struct EnvironmentEventWorker {
        commands: mpsc::Sender<EnvironmentEventCommand>,
        join: JoinHandle<Result<(), String>>,
        stop_requested: bool,
    }

    #[derive(Default)]
    struct EnvironmentEventRuntime {
        worker: Mutex<Option<EnvironmentEventWorker>>,
    }

    impl EnvironmentEventRuntime {
        fn start(&self, state: Arc<EnvironmentState>) -> Result<(), String> {
            let mut worker = self.worker.lock();
            if worker.is_some() {
                return Err("macOS lifecycle event worker is already active".into());
            }
            let (command_tx, command_rx) = mpsc::channel();
            let join = thread::Builder::new()
                .name("amc-macos-lifecycle-events".into())
                .spawn(move || environment_event_worker(state, command_rx))
                .map_err(|error| {
                    format!("failed to start macOS lifecycle event worker: {error}")
                })?;
            *worker = Some(EnvironmentEventWorker {
                commands: command_tx,
                join,
                stop_requested: false,
            });
            Ok(())
        }

        fn sender(&self) -> Option<mpsc::Sender<EnvironmentEventCommand>> {
            self.worker
                .lock()
                .as_ref()
                .map(|worker| worker.commands.clone())
        }

        fn shutdown(&self) -> Result<(), String> {
            let mut worker = self.worker.lock();
            let Some(active) = worker.as_ref() else {
                return Ok(());
            };
            if active.join.is_finished() {
                return join_environment_event_worker(&mut worker);
            }
            if !active.stop_requested {
                let (stopped_tx, stopped_rx) = mpsc::sync_channel(1);
                match active
                    .commands
                    .send(EnvironmentEventCommand::Stop(stopped_tx))
                {
                    Ok(()) => {
                        worker.as_mut().expect("worker was present").stop_requested = true;
                        match stopped_rx.recv_timeout(STOP_TIMEOUT) {
                            Ok(()) | Err(mpsc::RecvTimeoutError::Disconnected) => {}
                            Err(mpsc::RecvTimeoutError::Timeout) => {
                                return Err(
                                    "macOS lifecycle event shutdown timed out; retry is required"
                                        .into(),
                                )
                            }
                        }
                    }
                    Err(_) => return join_environment_event_worker(&mut worker),
                }
            }
            wait_for_environment_event_worker_exit(&mut worker, STOP_TIMEOUT)
        }
    }

    fn environment_event_worker(
        state: Arc<EnvironmentState>,
        commands: mpsc::Receiver<EnvironmentEventCommand>,
    ) -> Result<(), String> {
        loop {
            match commands.recv() {
                Ok(EnvironmentEventCommand::Observe {
                    event,
                    observation_epoch,
                }) => state.handle_event(event, observation_epoch),
                Ok(EnvironmentEventCommand::Stop(stopped)) => {
                    let _ = stopped.try_send(());
                    return Ok(());
                }
                Err(_) => {
                    return Err("macOS lifecycle event owner disconnected without shutdown".into())
                }
            }
        }
    }

    fn wait_for_environment_event_worker_exit(
        worker: &mut Option<EnvironmentEventWorker>,
        timeout: Duration,
    ) -> Result<(), String> {
        let deadline = std::time::Instant::now() + timeout;
        while !worker
            .as_ref()
            .expect("worker was present")
            .join
            .is_finished()
        {
            if std::time::Instant::now() >= deadline {
                return Err("macOS lifecycle event shutdown timed out; retry is required".into());
            }
            thread::sleep(Duration::from_millis(5));
        }
        join_environment_event_worker(worker)
    }

    fn join_environment_event_worker(
        worker: &mut Option<EnvironmentEventWorker>,
    ) -> Result<(), String> {
        worker
            .take()
            .expect("worker was present")
            .join
            .join()
            .map_err(|_| "macOS lifecycle event worker panicked during shutdown".to_string())?
    }

    enum SecureInputMonitorCommand {
        Stop(mpsc::SyncSender<()>),
    }

    struct SecureInputMonitorWorker {
        commands: mpsc::SyncSender<SecureInputMonitorCommand>,
        join: JoinHandle<Result<(), String>>,
        stop_requested: bool,
    }

    #[derive(Default)]
    struct SecureInputMonitor {
        worker: Mutex<Option<SecureInputMonitorWorker>>,
    }

    impl SecureInputMonitor {
        fn start(&self, state: Arc<EnvironmentState>) -> Result<(), String> {
            let mut worker = self.worker.lock();
            if worker.is_some() {
                return Err("Secure Input observation is already active".into());
            }
            let (command_tx, command_rx) = mpsc::sync_channel(1);
            let join = thread::Builder::new()
                .name("amc-macos-secure-input".into())
                .spawn(move || secure_input_monitor_worker(state, command_rx))
                .map_err(|error| format!("failed to start Secure Input observation: {error}"))?;
            *worker = Some(SecureInputMonitorWorker {
                commands: command_tx,
                join,
                stop_requested: false,
            });
            Ok(())
        }

        fn shutdown(&self) -> Result<(), String> {
            let mut worker = self.worker.lock();
            let Some(active) = worker.as_ref() else {
                return Ok(());
            };
            if !active.stop_requested {
                let (stopped_tx, stopped_rx) = mpsc::sync_channel(1);
                if active
                    .commands
                    .try_send(SecureInputMonitorCommand::Stop(stopped_tx))
                    .is_ok()
                {
                    worker.as_mut().expect("worker was present").stop_requested = true;
                    match stopped_rx.recv_timeout(STOP_TIMEOUT) {
                        Ok(()) | Err(mpsc::RecvTimeoutError::Disconnected) => {}
                        Err(mpsc::RecvTimeoutError::Timeout) => {
                            return Err(
                                "Secure Input observation shutdown timed out; retry is required"
                                    .into(),
                            )
                        }
                    }
                }
            }
            wait_for_secure_input_monitor_exit(&mut worker, STOP_TIMEOUT)
        }
    }

    fn secure_input_monitor_worker(
        state: Arc<EnvironmentState>,
        commands: mpsc::Receiver<SecureInputMonitorCommand>,
    ) -> Result<(), String> {
        let mut last_permission_check = Instant::now();
        loop {
            match commands.recv_timeout(SECURE_INPUT_POLL_INTERVAL) {
                Ok(SecureInputMonitorCommand::Stop(stopped)) => {
                    let _ = stopped.try_send(());
                    return Ok(());
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    state.observe_secure_input(query_secure_input());
                    if last_permission_check.elapsed() >= PERMISSION_POLL_INTERVAL {
                        state.observe_permissions(query_permissions());
                        last_permission_check = Instant::now();
                    }
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    return Err(
                        "Secure Input observation owner disconnected without shutdown".into(),
                    )
                }
            }
        }
    }

    fn wait_for_secure_input_monitor_exit(
        worker: &mut Option<SecureInputMonitorWorker>,
        timeout: Duration,
    ) -> Result<(), String> {
        let deadline = std::time::Instant::now() + timeout;
        while !worker
            .as_ref()
            .expect("worker was present")
            .join
            .is_finished()
        {
            if std::time::Instant::now() >= deadline {
                return Err(
                    "Secure Input observation shutdown timed out; retry is required".into(),
                );
            }
            thread::sleep(Duration::from_millis(5));
        }
        worker
            .take()
            .expect("worker was present")
            .join
            .join()
            .map_err(|_| "Secure Input observation panicked during shutdown".to_string())?
    }

    pub(crate) struct Environment {
        app: AppHandle,
        state: Arc<EnvironmentState>,
        observers: Arc<Mutex<Option<MainThreadBound<ObserverRegistration>>>>,
        environment_events: EnvironmentEventRuntime,
        secure_input_monitor: SecureInputMonitor,
        pending_initialization: Mutex<Option<PendingMainThreadOperation<()>>>,
        target_registry: Arc<Mutex<Option<MainThreadBound<TargetSelectionRegistry>>>>,
    }

    impl Environment {
        pub(crate) fn new(
            app: AppHandle,
            revision: Arc<AtomicU64>,
            unsafe_transition: UnsafeTransitionHandler,
            permission_loss: PermissionLossHandler,
            capability_changed: CapabilityChangedHandler,
        ) -> Self {
            let initial_secure_input = query_secure_input();
            let initial_permissions = query_permissions();
            let target_session_epoch = Arc::new(AtomicU64::new(0));
            let state = Arc::new(EnvironmentState {
                capabilities: RwLock::new(EnvironmentCapabilityState {
                    permissions: initial_permissions,
                    secure_input: Some(initial_secure_input),
                    user_session: query_user_session(),
                }),
                initialization_error: RwLock::new(None),
                revision,
                lifecycle_unsafe: AtomicBool::new(false),
                lifecycle_observation_epoch: AtomicU64::new(0),
                lifecycle_classified_epoch: AtomicU64::new(0),
                target_session_epoch: target_session_epoch.clone(),
                unsafe_transition,
                permission_loss,
                capability_changed,
            });
            let observers = Arc::new(Mutex::new(None));
            let environment_events = EnvironmentEventRuntime::default();
            if let Err(error) = environment_events.start(state.clone()) {
                state.set_initialization_error(error);
            }
            let secure_input_monitor = SecureInputMonitor::default();
            if let Err(error) = secure_input_monitor.start(state.clone()) {
                state.set_initialization_error(error);
            }
            let environment = Self {
                app: app.clone(),
                state: state.clone(),
                observers: observers.clone(),
                environment_events,
                secure_input_monitor,
                pending_initialization: Mutex::new(None),
                target_registry: Arc::new(Mutex::new(None)),
            };
            let Some(event_sender) = environment.environment_events.sender() else {
                return environment;
            };
            match register_environment_observers(&app, state.clone(), event_sender, observers) {
                Ok(MainThreadBridgeOutcome::Completed(())) => {}
                Ok(MainThreadBridgeOutcome::Pending(pending)) => {
                    *environment.pending_initialization.lock() = Some(pending);
                }
                Err(error) => state.set_initialization_error(format!(
                    "failed to initialize macOS lifecycle observation: {error}"
                )),
            }
            environment
        }

        pub(crate) fn capability_snapshot(&self) -> EnvironmentCapabilitySnapshot {
            if let Some(error) = self.initialization_failure() {
                let revision = self.state.revision.load(Ordering::SeqCst);
                return EnvironmentCapabilitySnapshot {
                    revision,
                    recording: PermissionCapability::new(
                        PermissionCapabilityState::Error,
                        Some(error.clone()),
                    ),
                    input_posting: PermissionCapability::new(
                        PermissionCapabilityState::Error,
                        Some(error.clone()),
                    ),
                    target_control: PermissionCapability::new(
                        PermissionCapabilityState::Error,
                        Some(error.clone()),
                    ),
                    secure_input: SecureInputCapability::new(
                        SecureInputState::Error,
                        Some(error.clone()),
                    ),
                    user_session: UserSessionCapability::new(UserSessionState::Error, Some(error)),
                };
            }
            let capability = query_secure_input();
            self.state.observe_secure_input(capability);
            self.state.observe_permissions(query_permissions());
            loop {
                let revision = self.state.revision.load(Ordering::SeqCst);
                let user_session = self.state.user_session_snapshot();
                let (permissions, secure_input) = {
                    let capabilities = self.state.capabilities.read();
                    (
                        capabilities.permissions.clone(),
                        capabilities.secure_input.clone().unwrap_or_else(|| {
                            SecureInputCapability::new(
                                SecureInputState::Unknown,
                                Some("Secure Input has not been observed".into()),
                            )
                        }),
                    )
                };
                if revision == self.state.revision.load(Ordering::SeqCst) {
                    return EnvironmentCapabilitySnapshot {
                        revision,
                        recording: permissions.recording,
                        input_posting: permissions.input_posting,
                        target_control: permissions.target_control,
                        secure_input,
                        user_session,
                    };
                }
            }
        }

        pub(crate) fn refresh_permissions(&self) {
            self.state.observe_permissions(query_permissions());
        }

        pub(crate) fn select_target(
            &self,
            discovery_target_id: String,
        ) -> Result<MacTargetSelection, String> {
            self.require_target_lifecycle_observation()?;
            let registry = self.target_registry.clone();
            let epoch = self.state.target_session_epoch.clone();
            if let Some(marker) = MainThreadMarker::new() {
                let brought_forward =
                    bring_set_aside_target_forward(&discovery_target_id, &|| false)?;
                let selected = with_target_registry(marker, registry, epoch, |registry| {
                    registry.select(&discovery_target_id)
                });
                if brought_forward {
                    return_to_main_window(&self.app);
                }
                return selected;
            }
            let app = self.app.clone();
            match run_on_main_thread_bounded(
                &self.app,
                START_TIMEOUT,
                Arc::new(|| false),
                move |gate| {
                    let marker = MainThreadMarker::new().ok_or_else(|| {
                        "macOS target selection did not run on the main thread".to_string()
                    })?;
                    let brought_forward =
                        bring_set_aside_target_forward(&discovery_target_id, &|| {
                            gate.is_cancelled()
                        })?;
                    let selected = with_target_registry(marker, registry, epoch, |registry| {
                        let prepared = registry.prepare_selection(&discovery_target_id)?;
                        gate.commit(|| registry.commit_selection(prepared))
                    });
                    if brought_forward {
                        return_to_main_window(&app);
                    }
                    selected
                },
            )? {
                MainThreadBridgeOutcome::Completed(selection) => Ok(selection),
                MainThreadBridgeOutcome::Pending(pending) => pending.wait(START_TIMEOUT),
            }
        }

        #[allow(dead_code)] // Consumed by bounded focus/revalidation in TIE-158.
        pub(crate) fn revalidate_target(&self, target: SchemaV2WindowTarget) -> Result<(), String> {
            self.revalidate(target, false)
        }

        /// The same check with more time to answer, for the start of a run.
        pub(crate) fn revalidate_target_patiently(
            &self,
            target: SchemaV2WindowTarget,
        ) -> Result<(), String> {
            self.revalidate(target, true)
        }

        fn revalidate(&self, target: SchemaV2WindowTarget, patient: bool) -> Result<(), String> {
            self.require_target_lifecycle_observation()?;
            let registry = self.target_registry.clone();
            let epoch = self.state.target_session_epoch.clone();
            if let Some(marker) = MainThreadMarker::new() {
                return with_target_registry(marker, registry, epoch, |registry| {
                    require_present_target(registry, &target, patient)
                });
            }
            match run_on_main_thread_bounded(
                &self.app,
                START_TIMEOUT,
                Arc::new(|| false),
                move |gate| {
                    let marker = MainThreadMarker::new().ok_or_else(|| {
                        "macOS target revalidation did not run on the main thread".to_string()
                    })?;
                    with_target_registry(marker, registry, epoch, |registry| {
                        require_present_target(registry, &target, patient)?;
                        gate.commit(|| Ok(()))
                    })
                },
            )? {
                MainThreadBridgeOutcome::Completed(()) => Ok(()),
                MainThreadBridgeOutcome::Pending(pending) => pending.wait(START_TIMEOUT),
            }
        }

        #[allow(dead_code)] // Connected to schema-v2 playback after target UI migration.
        pub(crate) fn focus_and_verify_target(
            &self,
            target: SchemaV2WindowTarget,
            cancelled: CancellationProbe,
        ) -> Result<(), String> {
            self.require_target_lifecycle_observation()?;
            let registry = self.target_registry.clone();
            let epoch = self.state.target_session_epoch.clone();
            let deadline = Instant::now() + FOCUS_OPERATION_TIMEOUT;
            if let Some(marker) = MainThreadMarker::new() {
                let retained = resolve_registered_target(marker, registry, &target)?;
                return focus_and_verify_retained_selection(
                    &retained,
                    &epoch,
                    cancelled.as_ref(),
                    deadline,
                );
            }
            let bridge_cancelled = cancelled.clone();
            match run_on_main_thread_bounded(
                &self.app,
                START_TIMEOUT,
                bridge_cancelled,
                move |gate| {
                    let marker = MainThreadMarker::new().ok_or_else(|| {
                        "macOS exact-window focus did not run on the main thread".to_string()
                    })?;
                    if Instant::now() >= deadline {
                        return Err(
                            "macOS exact-window focus expired before reaching the main thread"
                                .to_string(),
                        );
                    }
                    let retained = resolve_registered_target(marker, registry, &target)?;
                    let focus_gate = gate.clone();
                    gate.commit(|| {
                        focus_and_verify_retained_selection(
                            &retained,
                            &epoch,
                            &|| focus_gate.is_cancelled(),
                            deadline,
                        )
                    })
                },
            )? {
                MainThreadBridgeOutcome::Completed(()) => Ok(()),
                MainThreadBridgeOutcome::Pending(pending) => pending.wait(START_TIMEOUT),
            }
        }

        pub(crate) fn dispatch_validated_nonpointer_action(
            &self,
            target: SchemaV2WindowTarget,
            cancelled: CancellationProbe,
            dispatch: PlaybackDispatch,
        ) -> Result<(), String> {
            self.require_target_lifecycle_observation()?;
            let registry = self.target_registry.clone();
            let epoch = self.state.target_session_epoch.clone();
            let deadline = Instant::now() + POINTER_OPERATION_TIMEOUT;
            if let Some(marker) = MainThreadMarker::new() {
                let retained = resolve_registered_target(marker, registry, &target)?;
                return dispatch_nonpointer_target_now(
                    &retained,
                    &epoch,
                    cancelled.as_ref(),
                    dispatch,
                    deadline,
                );
            }
            let bridge_cancelled = cancelled.clone();
            match run_on_main_thread_bounded(
                &self.app,
                START_TIMEOUT,
                bridge_cancelled,
                move |gate| {
                    let marker = MainThreadMarker::new().ok_or_else(|| {
                        "macOS playback validation did not run on the main thread".to_string()
                    })?;
                    let retained = resolve_registered_target(marker, registry, &target)?;
                    let playback_gate = gate.clone();
                    gate.commit(|| {
                        dispatch_nonpointer_target_now(
                            &retained,
                            &epoch,
                            &|| playback_gate.is_cancelled(),
                            dispatch,
                            deadline,
                        )
                    })
                },
            )? {
                MainThreadBridgeOutcome::Completed(()) => Ok(()),
                MainThreadBridgeOutcome::Pending(pending) => pending.wait(START_TIMEOUT),
            }
        }

        pub(crate) fn observe_exact_playback_focus(
            &self,
            target: SchemaV2WindowTarget,
            cancelled: CancellationProbe,
        ) -> Result<(), String> {
            self.require_target_lifecycle_observation()?;
            let registry = self.target_registry.clone();
            let epoch = self.state.target_session_epoch.clone();
            let deadline = Instant::now() + POINTER_OPERATION_TIMEOUT;
            if let Some(marker) = MainThreadMarker::new() {
                let retained = resolve_registered_target(marker, registry, &target)?;
                return observe_exact_playback_focus_now(
                    &retained,
                    &epoch,
                    cancelled.as_ref(),
                    deadline,
                );
            }
            let bridge_cancelled = cancelled.clone();
            match run_on_main_thread_bounded(
                &self.app,
                START_TIMEOUT,
                bridge_cancelled,
                move |gate| {
                    let marker = MainThreadMarker::new().ok_or_else(|| {
                        "macOS playback observation did not run on the main thread".to_string()
                    })?;
                    let retained = resolve_registered_target(marker, registry, &target)?;
                    let observation_gate = gate.clone();
                    gate.commit(|| {
                        observe_exact_playback_focus_now(
                            &retained,
                            &epoch,
                            &|| observation_gate.is_cancelled(),
                            deadline,
                        )
                    })
                },
            )? {
                MainThreadBridgeOutcome::Completed(()) => Ok(()),
                MainThreadBridgeOutcome::Pending(pending) => pending.wait(START_TIMEOUT),
            }
        }

        pub(crate) fn dispatch_unconditional_playback_cleanup(
            &self,
            dispatch: PlaybackDispatch,
        ) -> Result<(), String> {
            if MainThreadMarker::new().is_some() {
                return dispatch();
            }
            match run_on_main_thread_bounded(
                &self.app,
                STOP_TIMEOUT,
                Arc::new(|| false),
                move |gate| gate.commit(dispatch),
            )? {
                MainThreadBridgeOutcome::Completed(()) => Ok(()),
                MainThreadBridgeOutcome::Pending(pending) => pending.wait(STOP_TIMEOUT),
            }
        }

        pub(crate) fn current_playback_topology(&self) -> Result<SchemaV2DisplayTopology, String> {
            current_display_topology()
        }

        pub(crate) fn this_app_is_active(&self) -> bool {
            NSRunningApplication::currentApplication().isActive()
        }

        pub(crate) fn current_playback_cursor(&self) -> Result<(f64, f64), String> {
            current_cursor_point()
        }

        #[allow(dead_code)] // Connected to schema-v2 pointer playback in TIE-171.
        pub(crate) fn validate_pointer_before_move(
            &self,
            target: SchemaV2WindowTarget,
            position: SchemaV2PointerPosition,
            cancelled: CancellationProbe,
        ) -> Result<(), String> {
            self.validate_pointer_target(target, position, cancelled, false, None)
        }

        pub(crate) fn dispatch_validated_pointer_move(
            &self,
            target: SchemaV2WindowTarget,
            position: SchemaV2PointerPosition,
            cancelled: CancellationProbe,
            dispatch: PointerDispatch,
        ) -> Result<(), String> {
            self.validate_pointer_target(target, position, cancelled, false, Some(dispatch))
        }

        #[allow(dead_code)] // The injected dispatch remains unwired until TIE-171.
        pub(crate) fn dispatch_validated_pointer_action(
            &self,
            target: SchemaV2WindowTarget,
            position: SchemaV2PointerPosition,
            cancelled: CancellationProbe,
            dispatch: PointerDispatch,
        ) -> Result<(), String> {
            self.validate_pointer_target(target, position, cancelled, true, Some(dispatch))
        }

        fn validate_pointer_target(
            &self,
            target: SchemaV2WindowTarget,
            position: SchemaV2PointerPosition,
            cancelled: CancellationProbe,
            require_readback: bool,
            dispatch: Option<PointerDispatch>,
        ) -> Result<(), String> {
            self.require_target_lifecycle_observation()?;
            let registry = self.target_registry.clone();
            let epoch = self.state.target_session_epoch.clone();
            let deadline = Instant::now() + POINTER_OPERATION_TIMEOUT;
            if let Some(marker) = MainThreadMarker::new() {
                let retained = resolve_registered_target(marker, registry, &target)?;
                return validate_pointer_target_now(
                    &retained,
                    &epoch,
                    &position,
                    cancelled.as_ref(),
                    require_readback,
                    dispatch,
                    deadline,
                );
            }
            let bridge_cancelled = cancelled.clone();
            match run_on_main_thread_bounded(
                &self.app,
                START_TIMEOUT,
                bridge_cancelled,
                move |gate| {
                    let marker = MainThreadMarker::new().ok_or_else(|| {
                        "macOS pointer validation did not run on the main thread".to_string()
                    })?;
                    let retained = resolve_registered_target(marker, registry, &target)?;
                    let pointer_gate = gate.clone();
                    gate.commit(|| {
                        validate_pointer_target_now(
                            &retained,
                            &epoch,
                            &position,
                            &|| pointer_gate.is_cancelled(),
                            require_readback,
                            dispatch,
                            deadline,
                        )
                    })
                },
            )? {
                MainThreadBridgeOutcome::Completed(()) => Ok(()),
                MainThreadBridgeOutcome::Pending(pending) => pending.wait(START_TIMEOUT),
            }
        }

        pub(crate) fn shutdown(&self) -> Result<(), String> {
            let mut errors = Vec::new();
            self.state
                .target_session_epoch
                .fetch_add(1, Ordering::SeqCst);
            if let Err(error) = clear_target_registry(&self.app, self.target_registry.clone()) {
                errors.push(error);
            }
            {
                let mut pending = self.pending_initialization.lock();
                if let Some(operation) = pending.as_ref() {
                    let result = operation.wait(STOP_TIMEOUT);
                    let finished = result.is_ok() || !matches!(operation.try_result(), Ok(None));
                    if finished {
                        pending.take();
                    }
                    if let Err(error) = result {
                        errors.push(error);
                    }
                }
            }
            match unregister_environment_observers(&self.app, self.observers.clone()) {
                Ok(MainThreadBridgeOutcome::Completed(())) => {}
                Ok(MainThreadBridgeOutcome::Pending(pending)) => {
                    if let Err(error) = pending.wait(STOP_TIMEOUT) {
                        errors.push(error);
                    }
                }
                Err(error) => errors.push(error),
            }
            if let Err(error) = self.environment_events.shutdown() {
                errors.push(error);
            }
            if let Err(error) = self.secure_input_monitor.shutdown() {
                errors.push(error);
            }
            if errors.is_empty() {
                Ok(())
            } else {
                Err(errors.join("; "))
            }
        }

        fn initialization_failure(&self) -> Option<String> {
            let pending_error = {
                let mut pending = self.pending_initialization.lock();
                match pending.as_ref().map(PendingMainThreadOperation::try_result) {
                    Some(Ok(Some(()))) => {
                        pending.take();
                        None
                    }
                    Some(Ok(None)) => {
                        return Some("macOS lifecycle observation is still initializing".into())
                    }
                    Some(Err(error)) => {
                        pending.take();
                        Some(error)
                    }
                    None => None,
                }
            };
            if let Some(error) = pending_error {
                self.state.set_initialization_error(format!(
                    "failed to initialize macOS lifecycle observation: {error}"
                ));
            }
            self.state.initialization_error.read().clone()
        }

        fn require_target_lifecycle_observation(&self) -> Result<(), String> {
            match self.initialization_failure() {
                Some(error) => Err(format!(
                    "macOS target selection is unavailable until lifecycle observation is ready: {error}"
                )),
                None => Ok(()),
            }
        }
    }

    fn return_to_main_window(app: &AppHandle) {
        if let Some(window) = app.get_webview_window("main") {
            let _ = window.set_focus();
        }
    }

    fn with_target_registry<T>(
        marker: MainThreadMarker,
        registry: Arc<Mutex<Option<MainThreadBound<TargetSelectionRegistry>>>>,
        lifecycle_epoch: Arc<AtomicU64>,
        operation: impl FnOnce(&TargetSelectionRegistry) -> Result<T, String>,
    ) -> Result<T, String> {
        let mut registry = registry.lock();
        if registry.is_none() {
            *registry = Some(MainThreadBound::new(
                TargetSelectionRegistry::new(lifecycle_epoch),
                marker,
            ));
        }
        operation(
            registry
                .as_ref()
                .expect("target registry was initialized")
                .get(marker),
        )
    }

    fn require_present_target(
        registry: &TargetSelectionRegistry,
        target: &SchemaV2WindowTarget,
        patient: bool,
    ) -> Result<(), String> {
        let check = || registry.resolve_and_require_present(target).map(|_| ());
        if patient {
            with_patient_ax(None, check)
        } else {
            check()
        }
    }

    fn resolve_registered_target(
        marker: MainThreadMarker,
        registry: Arc<Mutex<Option<MainThreadBound<TargetSelectionRegistry>>>>,
        target: &SchemaV2WindowTarget,
    ) -> Result<Arc<RetainedMacSelection>, String> {
        let registry = registry.lock();
        let registry = registry.as_ref().ok_or_else(|| {
            "saved macOS target is stale; select the exact window again in this app session"
                .to_string()
        })?;
        registry.get(marker).resolve(target)
    }

    fn validate_pointer_target_now(
        retained: &RetainedMacSelection,
        lifecycle_epoch: &AtomicU64,
        position: &SchemaV2PointerPosition,
        cancelled: &dyn Fn() -> bool,
        require_readback: bool,
        dispatch: Option<PointerDispatch>,
        deadline: Instant,
    ) -> Result<(), String> {
        require_pointer_operation_continues(cancelled, deadline)?;
        if require_readback {
            require_pointer_readback(position, current_cursor_point()?)?;
        }
        require_pointer_operation_continues(cancelled, deadline)?;
        require_pointer_destination(retained, lifecycle_epoch, position, cancelled, deadline)?;
        if require_readback {
            require_pointer_readback(position, current_cursor_point()?)?;
        }
        require_pointer_operation_continues(cancelled, deadline)?;
        if let Some(dispatch) = dispatch {
            dispatch()?;
        }
        Ok(())
    }

    fn dispatch_nonpointer_target_now(
        retained: &RetainedMacSelection,
        lifecycle_epoch: &AtomicU64,
        cancelled: &dyn Fn() -> bool,
        dispatch: PlaybackDispatch,
        deadline: Instant,
    ) -> Result<(), String> {
        require_pointer_operation_continues(cancelled, deadline)?;
        require_retained_focus_preconditions(retained, lifecycle_epoch, &|| {
            require_pointer_operation_continues(cancelled, deadline)
        })?;
        require_secure_input_clear()?;
        require_pointer_operation_continues(cancelled, deadline)?;
        require_retained_active_focus(retained)?;
        require_pointer_operation_continues(cancelled, deadline)?;
        dispatch()
    }

    fn observe_exact_playback_focus_now(
        retained: &RetainedMacSelection,
        lifecycle_epoch: &AtomicU64,
        cancelled: &dyn Fn() -> bool,
        deadline: Instant,
    ) -> Result<(), String> {
        require_pointer_operation_continues(cancelled, deadline)?;
        require_retained_focus_preconditions(retained, lifecycle_epoch, &|| {
            require_pointer_operation_continues(cancelled, deadline)
        })?;
        require_secure_input_clear()?;
        require_pointer_operation_continues(cancelled, deadline)?;
        require_retained_active_focus(retained)
    }

    fn clear_target_registry(
        app: &AppHandle,
        registry: Arc<Mutex<Option<MainThreadBound<TargetSelectionRegistry>>>>,
    ) -> Result<(), String> {
        if let Some(marker) = MainThreadMarker::new() {
            return clear_target_registry_on_main(marker, registry);
        }
        match run_on_main_thread_bounded(app, STOP_TIMEOUT, Arc::new(|| false), move |gate| {
            gate.commit(|| {
                let marker = MainThreadMarker::new().ok_or_else(|| {
                    "macOS target registry cleanup did not run on the main thread".to_string()
                })?;
                clear_target_registry_on_main(marker, registry)
            })
        })? {
            MainThreadBridgeOutcome::Completed(()) => Ok(()),
            MainThreadBridgeOutcome::Pending(pending) => pending.wait(STOP_TIMEOUT),
        }
    }

    fn clear_target_registry_on_main(
        marker: MainThreadMarker,
        registry: Arc<Mutex<Option<MainThreadBound<TargetSelectionRegistry>>>>,
    ) -> Result<(), String> {
        if let Some(registry) = registry.lock().as_ref() {
            registry.get(marker).clear();
        }
        Ok(())
    }

    fn query_secure_input() -> SecureInputCapability {
        let _query = SECURE_INPUT_QUERY_GATE.lock();
        let enabled = unsafe { IsSecureEventInputEnabled() } != 0;
        if enabled {
            SecureInputCapability::new(
                SecureInputState::Active,
                Some("Secure Event Input is active; protected input must not be observed".into()),
            )
        } else {
            SecureInputCapability::new(SecureInputState::Clear, None)
        }
    }

    fn query_permissions() -> PermissionCapabilitySet {
        PermissionCapabilitySet {
            recording: query_permission(NativePermission::InputMonitoring),
            input_posting: query_permission(NativePermission::EventPosting),
            target_control: query_permission(NativePermission::Accessibility),
        }
    }

    fn query_permission(permission: NativePermission) -> PermissionCapability {
        match query_native_permission(&permission) {
            Ok(NativePermissionStatus::Available) => {
                PermissionCapability::new(PermissionCapabilityState::Available, None)
            }
            Ok(NativePermissionStatus::NotGranted { reason }) => {
                PermissionCapability::new(PermissionCapabilityState::NotGranted, Some(reason))
            }
            Err(reason) => {
                PermissionCapability::new(PermissionCapabilityState::Error, Some(reason))
            }
        }
    }

    fn permission_losses(
        previous: &PermissionCapabilitySet,
        next: &PermissionCapabilitySet,
    ) -> Vec<String> {
        [
            ("Input Monitoring", &previous.recording, &next.recording),
            (
                "event posting",
                &previous.input_posting,
                &next.input_posting,
            ),
            (
                "Accessibility",
                &previous.target_control,
                &next.target_control,
            ),
        ]
        .into_iter()
        .filter(|(_, previous, next)| {
            previous.state == PermissionCapabilityState::Available
                && next.state != PermissionCapabilityState::Available
        })
        .map(|(label, _, next)| {
            next.detail
                .clone()
                .unwrap_or_else(|| format!("{label} is unavailable"))
        })
        .collect()
    }

    fn query_user_session() -> UserSessionCapability {
        let Some(dictionary) = CGSessionCopyCurrentDictionary() else {
            return UserSessionCapability::new(
                UserSessionState::Inactive,
                Some("no active Quartz GUI session is available".into()),
            );
        };
        let dictionary: CFRetained<CFDictionary<CFString, CFType>> =
            unsafe { CFRetained::cast_unchecked(dictionary) };
        let on_console = session_boolean(&dictionary, "kCGSSessionOnConsoleKey");
        let login_done = session_boolean(&dictionary, "kCGSessionLoginDoneKey");
        classify_session_facts(on_console, login_done)
    }

    fn query_active_session_user_id() -> Result<String, String> {
        let dictionary = CGSessionCopyCurrentDictionary()
            .ok_or_else(|| "no active Quartz GUI session is available".to_string())?;
        let dictionary: CFRetained<CFDictionary<CFString, CFType>> =
            unsafe { CFRetained::cast_unchecked(dictionary) };
        if session_boolean(&dictionary, "kCGSSessionOnConsoleKey")? != Some(true)
            || session_boolean(&dictionary, "kCGSessionLoginDoneKey")? != Some(true)
        {
            return Err("active console login session could not be proven".into());
        }
        // CGSession.h publicly maps kCGSessionUserIDKey to this CFString.
        let key = CFString::from_static_str("kCGSSessionUserIDKey");
        let user_id = dictionary_i64(&dictionary, &key)
            .filter(|value| *value >= 0)
            .ok_or_else(|| "Quartz did not provide a valid login-session user ID".to_string())?;
        Ok(format!("uid-{user_id}"))
    }

    fn session_boolean(
        dictionary: &CFDictionary<CFString, CFType>,
        key: &'static str,
    ) -> Result<Option<bool>, String> {
        let key = CFString::from_static_str(key);
        let Some(value) = dictionary.get(&key) else {
            return Ok(None);
        };
        value
            .downcast_ref::<CFBoolean>()
            .map(|value| Some(value.value()))
            .ok_or_else(|| format!("Quartz session field {key:?} is not a Boolean"))
    }

    fn classify_session_facts(
        on_console: Result<Option<bool>, String>,
        login_done: Result<Option<bool>, String>,
    ) -> UserSessionCapability {
        let (on_console, login_done) = match (on_console, login_done) {
            (Ok(on_console), Ok(login_done)) => (on_console, login_done),
            (Err(error), _) | (_, Err(error)) => {
                return UserSessionCapability::new(UserSessionState::Error, Some(error))
            }
        };
        match (on_console, login_done) {
            (Some(true), Some(true)) => UserSessionCapability::new(UserSessionState::Active, None),
            (Some(false), _) | (_, Some(false)) => UserSessionCapability::new(
                UserSessionState::Inactive,
                Some("the Quartz GUI session is not active on the console".into()),
            ),
            _ => UserSessionCapability::new(
                UserSessionState::Unknown,
                Some("Quartz did not provide complete active-session facts".into()),
            ),
        }
    }

    fn register_environment_observers(
        app: &AppHandle,
        state: Arc<EnvironmentState>,
        event_sender: mpsc::Sender<EnvironmentEventCommand>,
        observers: Arc<Mutex<Option<MainThreadBound<ObserverRegistration>>>>,
    ) -> Result<MainThreadBridgeOutcome<()>, String> {
        if let Some(marker) = MainThreadMarker::new() {
            install_environment_observers(marker, state, event_sender, observers)?;
            return Ok(MainThreadBridgeOutcome::Completed(()));
        }
        run_on_main_thread_bounded(app, START_TIMEOUT, Arc::new(|| false), move |gate| {
            gate.commit(|| {
                let marker = MainThreadMarker::new().ok_or_else(|| {
                    "workspace observers were not registered on the main thread".to_string()
                })?;
                install_environment_observers(marker, state, event_sender, observers)
            })
        })
    }

    fn install_environment_observers(
        marker: MainThreadMarker,
        state: Arc<EnvironmentState>,
        event_sender: mpsc::Sender<EnvironmentEventCommand>,
        observers: Arc<Mutex<Option<MainThreadBound<ObserverRegistration>>>>,
    ) -> Result<(), String> {
        let center = NSWorkspace::sharedWorkspace().notificationCenter();
        let registrations = [
            (
                unsafe { NSWorkspaceSessionDidResignActiveNotification },
                EnvironmentEvent::SessionResigned,
            ),
            (
                unsafe { NSWorkspaceSessionDidBecomeActiveNotification },
                EnvironmentEvent::SessionBecameActive,
            ),
            (
                unsafe { NSWorkspaceWillSleepNotification },
                EnvironmentEvent::WillSleep,
            ),
            (
                unsafe { NSWorkspaceDidWakeNotification },
                EnvironmentEvent::Woke,
            ),
            (
                unsafe { NSWorkspaceWillPowerOffNotification },
                EnvironmentEvent::WillPowerOff,
            ),
            (
                unsafe { NSWorkspaceScreensDidSleepNotification },
                EnvironmentEvent::ScreensSlept,
            ),
            (
                unsafe { NSWorkspaceScreensDidWakeNotification },
                EnvironmentEvent::ScreensWoke,
            ),
        ];
        let tokens = registrations
            .into_iter()
            .map(|(name, event)| {
                let event_sender = event_sender.clone();
                let state = state.clone();
                let block = RcBlock::new(move |_: NonNull<NSNotification>| {
                    let observation_epoch = state.signal_event(event);
                    let _ = event_sender.send(EnvironmentEventCommand::Observe {
                        event,
                        observation_epoch,
                    });
                });
                let token = unsafe {
                    center.addObserverForName_object_queue_usingBlock(
                        Some(name),
                        None,
                        None,
                        &block,
                    )
                };
                token.into()
            })
            .collect();
        let mut registered = observers.lock();
        if registered.is_some() {
            return Err("macOS lifecycle observation is already registered".into());
        }
        *registered = Some(MainThreadBound::new(
            ObserverRegistration { center, tokens },
            marker,
        ));
        Ok(())
    }

    fn unregister_environment_observers(
        app: &AppHandle,
        observers: Arc<Mutex<Option<MainThreadBound<ObserverRegistration>>>>,
    ) -> Result<MainThreadBridgeOutcome<()>, String> {
        if let Some(marker) = MainThreadMarker::new() {
            remove_environment_observers(marker, observers)?;
            return Ok(MainThreadBridgeOutcome::Completed(()));
        }
        run_on_main_thread_bounded(app, STOP_TIMEOUT, Arc::new(|| false), move |gate| {
            gate.commit(|| {
                let marker = MainThreadMarker::new().ok_or_else(|| {
                    "workspace observers were not removed on the main thread".to_string()
                })?;
                remove_environment_observers(marker, observers)
            })
        })
    }

    fn remove_environment_observers(
        marker: MainThreadMarker,
        observers: Arc<Mutex<Option<MainThreadBound<ObserverRegistration>>>>,
    ) -> Result<(), String> {
        let Some(registration) = observers.lock().take() else {
            return Ok(());
        };
        let registration = registration.into_inner(marker);
        for token in &registration.tokens {
            unsafe { registration.center.removeObserver(token) };
        }
        Ok(())
    }

    /// Creates the process AppKit singleton only inside Tauri's main-thread
    /// scheduler and behind the shared cancellation/commit gate.
    #[allow(dead_code)] // Wired when target discovery first needs AppKit.
    pub(crate) fn initialize_appkit_on_main_thread(
        app: &tauri::AppHandle,
        cancelled: CancellationProbe,
    ) -> Result<MainThreadBridgeOutcome<()>, String> {
        run_on_main_thread_bounded(app, START_TIMEOUT, cancelled, |gate| {
            gate.commit(|| {
                let marker = MainThreadMarker::new().ok_or_else(|| {
                    "AppKit operation did not execute on the main thread".to_string()
                })?;
                let _application = NSApplication::sharedApplication(marker);
                Ok(())
            })
        })
    }

    enum RunLoopCommand {
        Stop(mpsc::SyncSender<()>),
    }

    struct RunLoopWorker {
        commands: mpsc::SyncSender<RunLoopCommand>,
        join: JoinHandle<Result<(), String>>,
        stop_requested: bool,
    }

    /// Owns the dedicated thread on which the listen-only event tap will be
    /// installed. This phase starts no tap and exposes no recording capability;
    /// it establishes only bounded startup and deterministic shutdown ownership.
    #[derive(Clone, Default)]
    #[allow(dead_code)] // Consumed when the listen-only recorder is enabled.
    pub(crate) struct NativeRunLoopThread {
        worker: Arc<Mutex<Option<RunLoopWorker>>>,
    }

    #[allow(dead_code)] // Consumed when the listen-only recorder is enabled.
    impl NativeRunLoopThread {
        pub(crate) fn start(&self) -> Result<(), String> {
            let mut worker = self.worker.lock();
            if worker.is_some() {
                return Err("macOS native run-loop thread is already active".into());
            }

            let (ready_tx, ready_rx) = mpsc::sync_channel(1);
            let (command_tx, command_rx) = mpsc::sync_channel(1);
            let join = thread::Builder::new()
                .name("amc-macos-native-run-loop".into())
                .spawn(move || run_loop_worker(ready_tx, command_rx))
                .map_err(|error| {
                    format!("failed to start macOS native run-loop thread: {error}")
                })?;
            *worker = Some(RunLoopWorker {
                commands: command_tx,
                join,
                stop_requested: false,
            });

            match ready_rx.recv_timeout(START_TIMEOUT) {
                Ok(Ok(())) => Ok(()),
                Ok(Err(error)) => {
                    let join_error = join_worker(worker.take().expect("worker was present").join)
                        .expect_err("worker reported a startup error");
                    Err(format!("{error}; worker exit: {join_error}"))
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    Err("macOS native run-loop startup timed out; shutdown is required".into())
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    let join_result = join_worker(worker.take().expect("worker was present").join);
                    Err(match join_result {
                        Ok(()) => "macOS native run-loop thread ended before startup completed"
                            .to_string(),
                        Err(error) => format!(
                            "macOS native run-loop thread ended before startup completed: {error}"
                        ),
                    })
                }
            }
        }

        pub(crate) fn shutdown(&self) -> Result<(), String> {
            let mut worker = self.worker.lock();
            let Some(active) = worker.as_ref() else {
                return Ok(());
            };
            if active.stop_requested {
                return wait_for_worker_exit(&mut worker, STOP_TIMEOUT);
            }
            let (stopped_tx, stopped_rx) = mpsc::sync_channel(1);
            if active
                .commands
                .try_send(RunLoopCommand::Stop(stopped_tx))
                .is_err()
            {
                return wait_for_worker_exit(&mut worker, STOP_TIMEOUT);
            }
            worker.as_mut().expect("worker was present").stop_requested = true;

            match stopped_rx.recv_timeout(STOP_TIMEOUT) {
                Ok(()) => join_worker(worker.take().expect("worker was present").join),
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    Err("macOS native run-loop shutdown timed out; retry is required".into())
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    join_worker(worker.take().expect("worker was present").join)
                }
            }
        }

        pub(crate) fn is_active(&self) -> bool {
            self.worker.lock().is_some()
        }
    }

    fn run_loop_worker(
        ready: mpsc::SyncSender<Result<(), String>>,
        commands: mpsc::Receiver<RunLoopCommand>,
    ) -> Result<(), String> {
        let Some(_run_loop) = CFRunLoop::current() else {
            let error = "Core Foundation did not provide a run loop for the native worker";
            let _ = ready.try_send(Err(error.into()));
            return Err(error.into());
        };
        ready
            .send(Ok(()))
            .map_err(|_| "native run-loop owner ended during startup".to_string())?;

        loop {
            if stop_requested(&commands)? {
                return Ok(());
            }
            CFRunLoop::run_in_mode(
                unsafe { kCFRunLoopDefaultMode },
                RUN_LOOP_SLICE_SECONDS,
                true,
            );
            match commands.recv_timeout(CONTROL_POLL_INTERVAL) {
                Ok(RunLoopCommand::Stop(stopped)) => {
                    let _ = stopped.try_send(());
                    return Ok(());
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    return Err("macOS native run-loop owner disconnected without shutdown".into())
                }
            }
        }
    }

    fn stop_requested(commands: &mpsc::Receiver<RunLoopCommand>) -> Result<bool, String> {
        match commands.try_recv() {
            Ok(RunLoopCommand::Stop(stopped)) => {
                let _ = stopped.try_send(());
                Ok(true)
            }
            Err(mpsc::TryRecvError::Empty) => Ok(false),
            Err(mpsc::TryRecvError::Disconnected) => {
                Err("macOS native run-loop owner disconnected without shutdown".into())
            }
        }
    }

    fn wait_for_worker_exit(
        worker: &mut Option<RunLoopWorker>,
        timeout: Duration,
    ) -> Result<(), String> {
        let deadline = std::time::Instant::now() + timeout;
        while !worker
            .as_ref()
            .expect("worker was present")
            .join
            .is_finished()
        {
            if std::time::Instant::now() >= deadline {
                return Err("macOS native run-loop shutdown timed out; retry is required".into());
            }
            thread::sleep(Duration::from_millis(5));
        }
        join_worker(worker.take().expect("worker was present").join)
    }

    fn join_worker(join: JoinHandle<Result<(), String>>) -> Result<(), String> {
        join.join()
            .map_err(|_| "macOS native run-loop thread panicked during shutdown".to_string())?
    }

    #[cfg(test)]
    mod tests {
        use std::sync::{
            atomic::{AtomicBool, AtomicU64, Ordering},
            Arc,
        };

        use parking_lot::{Mutex, RwLock};

        use super::super::NativePermission;
        use super::{
            ax_role_is_protected, classify_session_facts, permission_settings_url,
            pointer_points_match, query_secure_input, require_active_focus_policy,
            require_ax_pointer_anchor_policy, require_cg_pointer_owner_from,
            require_pointer_operation_continues, run_focus_sequence, run_pointer_move_sequence,
            EnvironmentCapabilityState, EnvironmentEvent, EnvironmentEventCommand,
            EnvironmentEventRuntime, EnvironmentState, MacWindowBounds, MacWindowObservation,
            NativeRunLoopThread, PermissionCapabilitySet, SecureInputMonitor,
        };
        use crate::model::{
            PermissionCapability, PermissionCapabilityState, SecureInputCapability,
            SecureInputState, UserSessionCapability, UserSessionState,
        };

        fn available_permissions() -> PermissionCapabilitySet {
            let available = PermissionCapability::new(PermissionCapabilityState::Available, None);
            PermissionCapabilitySet {
                recording: available.clone(),
                input_posting: available.clone(),
                target_control: available,
            }
        }

        fn denied_recording_permissions() -> PermissionCapabilitySet {
            PermissionCapabilitySet {
                recording: PermissionCapability::new(
                    PermissionCapabilityState::NotGranted,
                    Some("Input Monitoring permission is not granted".into()),
                ),
                ..available_permissions()
            }
        }

        #[test]
        fn inert_native_run_loop_has_bounded_startup_and_deterministic_shutdown() {
            let run_loop = NativeRunLoopThread::default();
            assert!(!run_loop.is_active());
            run_loop.start().unwrap();
            assert!(run_loop.is_active());
            assert!(run_loop.start().unwrap_err().contains("already active"));
            run_loop.shutdown().unwrap();
            assert!(!run_loop.is_active());
            run_loop.shutdown().unwrap();
        }

        #[test]
        fn permission_remediation_routes_to_the_matching_privacy_pane() {
            assert!(permission_settings_url(NativePermission::InputMonitoring)
                .ends_with("Privacy_ListenEvent"));
            assert!(permission_settings_url(NativePermission::EventPosting)
                .ends_with("Privacy_Accessibility"));
            assert_eq!(
                permission_settings_url(NativePermission::EventPosting),
                permission_settings_url(NativePermission::Accessibility),
            );
        }

        #[test]
        fn focus_sequence_revalidates_around_mutations_and_final_proof() {
            let events = std::cell::RefCell::new(Vec::new());
            let focus_attempt = std::cell::Cell::new(0);
            run_focus_sequence(
                3,
                || {
                    events.borrow_mut().push("present");
                    Ok(())
                },
                || {
                    events.borrow_mut().push("revalidate");
                    Ok(())
                },
                || Ok(()),
                || {
                    events.borrow_mut().push("activate");
                    Ok(true)
                },
                || {
                    events.borrow_mut().push("raise");
                    Ok(())
                },
                || {
                    events.borrow_mut().push("focused");
                    let next = focus_attempt.get() + 1;
                    focus_attempt.set(next);
                    Ok(next >= 2)
                },
                || events.borrow_mut().push("wait"),
            )
            .unwrap();

            assert_eq!(
                events.into_inner(),
                [
                    "present",
                    "activate",
                    "present",
                    "raise",
                    "present",
                    "activate",
                    "focused",
                    "wait",
                    "focused",
                    "revalidate",
                    "focused",
                ]
            );
        }

        #[test]
        fn focus_sequence_cancellation_prevents_native_mutation() {
            let activations = std::cell::Cell::new(0);
            let raises = std::cell::Cell::new(0);
            let error = run_focus_sequence(
                1,
                || Ok(()),
                || Ok(()),
                || Err("macOS target operation was cancelled or emergency-stopped".into()),
                || {
                    activations.set(activations.get() + 1);
                    Ok(true)
                },
                || {
                    raises.set(raises.get() + 1);
                    Ok(())
                },
                || Ok(true),
                || {},
            )
            .unwrap_err();

            assert!(error.contains("cancelled or emergency-stopped"));
            assert_eq!(activations.get(), 0);
            assert_eq!(raises.get(), 0);
        }

        #[test]
        fn focus_sequence_cancellation_after_activation_prevents_ax_raise() {
            let cancelled = std::cell::Cell::new(false);
            let raises = std::cell::Cell::new(0);
            let error = run_focus_sequence(
                1,
                || Ok(()),
                || Ok(()),
                || {
                    if cancelled.get() {
                        Err("macOS target operation was cancelled or emergency-stopped".into())
                    } else {
                        Ok(())
                    }
                },
                || {
                    cancelled.set(true);
                    Ok(true)
                },
                || {
                    raises.set(raises.get() + 1);
                    Ok(())
                },
                || Ok(true),
                || {},
            )
            .unwrap_err();

            assert!(error.contains("cancelled or emergency-stopped"));
            assert_eq!(raises.get(), 0);
        }

        #[test]
        fn focus_sequence_bounds_focus_refusal_without_fallback() {
            let focus_attempts = std::cell::Cell::new(0);
            let waits = std::cell::Cell::new(0);
            let error = run_focus_sequence(
                3,
                || Ok(()),
                || Ok(()),
                || Ok(()),
                || Ok(true),
                || Ok(()),
                || {
                    focus_attempts.set(focus_attempts.get() + 1);
                    Ok(false)
                },
                || waits.set(waits.get() + 1),
            )
            .unwrap_err();

            assert!(error.contains("bounded verification period"));
            assert_eq!(focus_attempts.get(), 3);
            assert_eq!(waits.get(), 2);
        }

        #[test]
        fn focus_sequence_reproves_focus_after_final_exact_revalidation() {
            let focus_checks = std::cell::Cell::new(0);
            let exact_checks = std::cell::Cell::new(0);
            run_focus_sequence(
                3,
                || Ok(()),
                || {
                    exact_checks.set(exact_checks.get() + 1);
                    Ok(())
                },
                || Ok(()),
                || Ok(true),
                || Ok(()),
                || {
                    let next = focus_checks.get() + 1;
                    focus_checks.set(next);
                    Ok(next != 2)
                },
                || {},
            )
            .unwrap();

            assert_eq!(focus_checks.get(), 4);
            assert_eq!(exact_checks.get(), 2);
        }

        #[test]
        fn focus_sequence_stops_when_deadline_expires_during_polling() {
            let expired = std::cell::Cell::new(false);
            let focus_checks = std::cell::Cell::new(0);
            let error = run_focus_sequence(
                50,
                || Ok(()),
                || Ok(()),
                || {
                    if expired.get() {
                        Err(
                            "macOS exact-window focus operation exceeded its bounded deadline"
                                .into(),
                        )
                    } else {
                        Ok(())
                    }
                },
                || Ok(true),
                || Ok(()),
                || {
                    focus_checks.set(focus_checks.get() + 1);
                    expired.set(true);
                    Ok(false)
                },
                || {},
            )
            .unwrap_err();

            assert!(error.contains("bounded deadline"));
            assert_eq!(focus_checks.get(), 1);
        }

        #[test]
        fn focus_sequence_waits_for_the_full_size_and_never_passes_without_it() {
            let run = |full_size_after: usize| {
                let exact_checks = std::cell::Cell::new(0);
                run_focus_sequence(
                    5,
                    || Ok(()),
                    || {
                        exact_checks.set(exact_checks.get() + 1);
                        if exact_checks.get() > full_size_after {
                            Ok(())
                        } else {
                            Err("correlation is no longer exact".into())
                        }
                    },
                    || Ok(()),
                    || Ok(true),
                    || Ok(()),
                    || Ok(true),
                    || {},
                )
            };
            run(3).unwrap();
            assert!(run(5).unwrap_err().contains("no longer exact"));
        }

        fn pointer_window(
            window_id: u32,
            owner_pid: u32,
            layer: i64,
            bounds: MacWindowBounds,
        ) -> MacWindowObservation {
            MacWindowObservation {
                window_id,
                owner_pid,
                layer,
                bounds,
                title: Some("sensitive title must not enter errors".into()),
            }
        }

        #[test]
        fn cg_pointer_owner_rejects_covering_and_same_app_surfaces() {
            let bounds = MacWindowBounds {
                x: 0.0,
                y: 0.0,
                width: 200.0,
                height: 100.0,
            };
            let selected = pointer_window(7, 41, 0, bounds);
            assert!(
                require_cg_pointer_owner_from(vec![selected.clone()], 7, 41, (50.0, 50.0),).is_ok()
            );
            let pointer = pointer_window(3, 88, 2_147_483_630, bounds);
            assert!(require_cg_pointer_owner_from(
                vec![pointer, selected.clone()],
                7,
                41,
                (50.0, 50.0),
            )
            .is_ok());

            for cover in [
                pointer_window(8, 99, 0, bounds),
                pointer_window(8, 41, 0, bounds),
                pointer_window(8, 41, 3, bounds),
            ] {
                let error = require_cg_pointer_owner_from(
                    vec![cover, selected.clone()],
                    7,
                    41,
                    (50.0, 50.0),
                )
                .unwrap_err();
                assert!(error.contains("covered by a different on-screen surface"));
                assert!(!error.contains("sensitive title"));
            }
        }

        #[test]
        fn cg_pointer_owner_uses_half_open_window_bounds() {
            let selected = pointer_window(
                7,
                41,
                0,
                MacWindowBounds {
                    x: -100.0,
                    y: 20.0,
                    width: 200.0,
                    height: 80.0,
                },
            );
            assert!(
                require_cg_pointer_owner_from(vec![selected.clone()], 7, 41, (-100.0, 20.0),)
                    .is_ok()
            );
            assert!(
                require_cg_pointer_owner_from(vec![selected], 7, 41, (100.0, 50.0))
                    .unwrap_err()
                    .contains("no inspectable")
            );
        }

        #[test]
        fn ax_pointer_anchor_policy_rejects_foreign_protected_and_overlay_hits() {
            assert!(require_ax_pointer_anchor_policy(41, 41, false, false, true, true).is_ok());
            assert!(
                require_ax_pointer_anchor_policy(99, 41, false, false, true, true)
                    .unwrap_err()
                    .contains("different application")
            );
            assert!(
                require_ax_pointer_anchor_policy(41, 41, true, false, true, true)
                    .unwrap_err()
                    .contains("protected")
            );
            assert!(
                require_ax_pointer_anchor_policy(41, 41, false, false, false, true)
                    .unwrap_err()
                    .contains("same-application surface")
            );
            assert!(
                require_ax_pointer_anchor_policy(41, 41, false, false, true, false)
                    .unwrap_err()
                    .contains("same-application window")
            );
            assert!(ax_role_is_protected("AXSecureTextField", None));
            assert!(ax_role_is_protected("AXGroup", Some("AXPopover")));
            assert!(ax_role_is_protected("AXMenu", None));
        }

        #[test]
        fn pointer_move_sequence_reads_back_and_revalidates_after_move() {
            let events = std::cell::RefCell::new(Vec::new());
            run_pointer_move_sequence(
                &|| false,
                || {
                    events.borrow_mut().push("before");
                    Ok(())
                },
                || {
                    events.borrow_mut().push("move");
                    Ok(())
                },
                || {
                    events.borrow_mut().push("read");
                    Ok((20.0, 30.0))
                },
                |point| {
                    events.borrow_mut().push("after");
                    assert_eq!(point, (20.0, 30.0));
                    Ok(())
                },
                || {
                    events.borrow_mut().push("dispatch");
                    Ok(())
                },
            )
            .unwrap();
            assert_eq!(
                events.into_inner(),
                ["before", "move", "read", "after", "dispatch"]
            );
        }

        #[test]
        fn pointer_move_sequence_cancellation_after_move_prevents_readback_and_post_gate() {
            let cancelled = std::cell::Cell::new(false);
            let read = std::cell::Cell::new(false);
            let after = std::cell::Cell::new(false);
            let dispatched = std::cell::Cell::new(false);
            let error = run_pointer_move_sequence(
                &|| cancelled.get(),
                || Ok(()),
                || {
                    cancelled.set(true);
                    Ok(())
                },
                || {
                    read.set(true);
                    Ok((0.0, 0.0))
                },
                |_| {
                    after.set(true);
                    Ok(())
                },
                || {
                    dispatched.set(true);
                    Ok(())
                },
            )
            .unwrap_err();
            assert!(error.contains("cancelled or emergency-stopped"));
            assert!(!read.get());
            assert!(!after.get());
            assert!(!dispatched.get());
        }

        #[test]
        fn pointer_move_sequence_cancellation_after_final_validation_prevents_dispatch() {
            let cancelled = std::cell::Cell::new(false);
            let dispatched = std::cell::Cell::new(false);
            let error = run_pointer_move_sequence(
                &|| cancelled.get(),
                || Ok(()),
                || Ok(()),
                || Ok((0.0, 0.0)),
                |_| {
                    cancelled.set(true);
                    Ok(())
                },
                || {
                    dispatched.set(true);
                    Ok(())
                },
            )
            .unwrap_err();
            assert!(error.contains("cancelled or emergency-stopped"));
            assert!(!dispatched.get());
        }

        #[test]
        fn exact_focus_policy_rejects_inactive_or_different_windows() {
            assert!(require_active_focus_policy(true, true, true).is_ok());
            assert!(require_active_focus_policy(false, true, true)
                .unwrap_err()
                .contains("application is no longer active"));
            assert!(require_active_focus_policy(true, false, true)
                .unwrap_err()
                .contains("window is no longer exactly focused"));
            assert!(require_active_focus_policy(true, true, false)
                .unwrap_err()
                .contains("window is no longer exactly focused"));
        }

        #[test]
        fn pointer_deadline_prevents_late_dispatch_after_a_slow_gate() {
            assert!(require_pointer_operation_continues(
                &|| false,
                std::time::Instant::now() + std::time::Duration::from_secs(1),
            )
            .is_ok());
            assert!(require_pointer_operation_continues(
                &|| false,
                std::time::Instant::now() - std::time::Duration::from_millis(1),
            )
            .unwrap_err()
            .contains("bounded deadline"));
        }

        #[test]
        fn cursor_readback_tolerance_refuses_user_displacement() {
            assert!(pointer_points_match((10.0, 20.0), (10.5, 19.5)));
            assert!(!pointer_points_match((10.0, 20.0), (10.501, 20.0)));
        }

        #[test]
        fn secure_input_monitor_has_single_owner_and_deterministic_shutdown() {
            let state = Arc::new(EnvironmentState {
                capabilities: RwLock::new(EnvironmentCapabilityState {
                    permissions: available_permissions(),
                    secure_input: Some(query_secure_input()),
                    user_session: UserSessionCapability::new(UserSessionState::Active, None),
                }),
                initialization_error: RwLock::new(None),
                revision: Arc::new(AtomicU64::new(0)),
                lifecycle_unsafe: AtomicBool::new(false),
                lifecycle_observation_epoch: AtomicU64::new(0),
                lifecycle_classified_epoch: AtomicU64::new(0),
                target_session_epoch: Arc::new(AtomicU64::new(0)),
                unsafe_transition: Arc::new(|_| {}),
                permission_loss: Arc::new(|_| {}),
                capability_changed: Arc::new(|| {}),
            });
            let monitor = SecureInputMonitor::default();

            monitor.start(state.clone()).unwrap();
            assert!(monitor.start(state).unwrap_err().contains("already active"));
            monitor.shutdown().unwrap();
            monitor.shutdown().unwrap();
        }

        #[test]
        fn quartz_session_facts_are_classified_conservatively() {
            assert_eq!(
                classify_session_facts(Ok(Some(true)), Ok(Some(true))).state,
                UserSessionState::Active
            );
            assert_eq!(
                classify_session_facts(Ok(Some(false)), Ok(Some(true))).state,
                UserSessionState::Inactive
            );
            assert_eq!(
                classify_session_facts(Ok(Some(true)), Ok(None)).state,
                UserSessionState::Unknown
            );
            assert_eq!(
                classify_session_facts(Err("invalid field".into()), Ok(Some(true))).state,
                UserSessionState::Error
            );
        }

        #[test]
        fn lifecycle_transitions_dedupe_unsafe_state_and_stop_again_on_return() {
            let stops = Arc::new(Mutex::new(Vec::new()));
            let captured = stops.clone();
            let revision = Arc::new(AtomicU64::new(0));
            let state = EnvironmentState {
                capabilities: RwLock::new(EnvironmentCapabilityState {
                    permissions: available_permissions(),
                    secure_input: None,
                    user_session: UserSessionCapability::new(UserSessionState::Active, None),
                }),
                initialization_error: RwLock::new(None),
                revision: revision.clone(),
                lifecycle_unsafe: AtomicBool::new(false),
                lifecycle_observation_epoch: AtomicU64::new(0),
                lifecycle_classified_epoch: AtomicU64::new(0),
                target_session_epoch: Arc::new(AtomicU64::new(0)),
                unsafe_transition: Arc::new(move |reason| captured.lock().push(reason)),
                permission_loss: Arc::new(|_| {}),
                capability_changed: Arc::new(|| {}),
            };

            let observation = state.signal_event(EnvironmentEvent::WillSleep);
            state.handle_event(EnvironmentEvent::WillSleep, observation);
            let observation = state.signal_event(EnvironmentEvent::WillSleep);
            state.handle_event(EnvironmentEvent::WillSleep, observation);
            assert_eq!(
                state.capabilities.read().user_session.state,
                UserSessionState::Inactive
            );
            assert_eq!(stops.lock().len(), 1);
            assert_eq!(revision.load(Ordering::SeqCst), 1);

            let observation = state.signal_event(EnvironmentEvent::Woke);
            state.handle_event(EnvironmentEvent::Woke, observation);
            assert_eq!(stops.lock().len(), 2);
            assert_eq!(revision.load(Ordering::SeqCst), 2);
        }

        #[test]
        fn newer_lifecycle_observation_stays_pending_after_earlier_classification() {
            let state = EnvironmentState {
                capabilities: RwLock::new(EnvironmentCapabilityState {
                    permissions: available_permissions(),
                    secure_input: None,
                    user_session: UserSessionCapability::new(UserSessionState::Active, None),
                }),
                initialization_error: RwLock::new(None),
                revision: Arc::new(AtomicU64::new(0)),
                lifecycle_unsafe: AtomicBool::new(false),
                lifecycle_observation_epoch: AtomicU64::new(0),
                lifecycle_classified_epoch: AtomicU64::new(0),
                target_session_epoch: Arc::new(AtomicU64::new(0)),
                unsafe_transition: Arc::new(|_| {}),
                permission_loss: Arc::new(|_| {}),
                capability_changed: Arc::new(|| {}),
            };

            let sleep_observation = state.signal_event(EnvironmentEvent::WillSleep);
            let wake_observation = state.signal_event(EnvironmentEvent::Woke);
            state.handle_event(EnvironmentEvent::WillSleep, sleep_observation);

            assert_eq!(
                state.user_session_snapshot().state,
                UserSessionState::Unknown
            );
            assert_eq!(
                state.lifecycle_classified_epoch.load(Ordering::SeqCst),
                sleep_observation
            );
            assert_eq!(
                state.lifecycle_observation_epoch.load(Ordering::SeqCst),
                wake_observation
            );

            state.handle_event(EnvironmentEvent::Woke, wake_observation);
            assert_eq!(
                state.lifecycle_classified_epoch.load(Ordering::SeqCst),
                wake_observation
            );
        }

        #[test]
        fn older_out_of_order_lifecycle_delivery_cannot_overwrite_newer_state() {
            let state = EnvironmentState {
                capabilities: RwLock::new(EnvironmentCapabilityState {
                    permissions: available_permissions(),
                    secure_input: None,
                    user_session: UserSessionCapability::new(UserSessionState::Active, None),
                }),
                initialization_error: RwLock::new(None),
                revision: Arc::new(AtomicU64::new(0)),
                lifecycle_unsafe: AtomicBool::new(false),
                lifecycle_observation_epoch: AtomicU64::new(0),
                lifecycle_classified_epoch: AtomicU64::new(0),
                target_session_epoch: Arc::new(AtomicU64::new(0)),
                unsafe_transition: Arc::new(|_| {}),
                permission_loss: Arc::new(|_| {}),
                capability_changed: Arc::new(|| {}),
            };

            let sleep_observation = state.signal_event(EnvironmentEvent::WillSleep);
            let power_off_observation = state.signal_event(EnvironmentEvent::WillPowerOff);
            state.handle_event(EnvironmentEvent::WillPowerOff, power_off_observation);
            state.handle_event(EnvironmentEvent::WillSleep, sleep_observation);

            assert_eq!(
                state.capabilities.read().user_session.detail.as_deref(),
                Some("the user session is preparing to log out or power off")
            );
            assert_eq!(
                state.lifecycle_classified_epoch.load(Ordering::SeqCst),
                power_off_observation
            );
        }

        #[test]
        fn lifecycle_signal_precedes_owned_delivery_and_shutdown() {
            let stops = Arc::new(Mutex::new(Vec::new()));
            let captured = stops.clone();
            let target_session_epoch = Arc::new(AtomicU64::new(0));
            let state = Arc::new(EnvironmentState {
                capabilities: RwLock::new(EnvironmentCapabilityState {
                    permissions: available_permissions(),
                    secure_input: None,
                    user_session: UserSessionCapability::new(UserSessionState::Active, None),
                }),
                initialization_error: RwLock::new(None),
                revision: Arc::new(AtomicU64::new(0)),
                lifecycle_unsafe: AtomicBool::new(false),
                lifecycle_observation_epoch: AtomicU64::new(0),
                lifecycle_classified_epoch: AtomicU64::new(0),
                target_session_epoch: target_session_epoch.clone(),
                unsafe_transition: Arc::new(move |reason| captured.lock().push(reason)),
                permission_loss: Arc::new(|_| {}),
                capability_changed: Arc::new(|| {}),
            });
            let runtime = EnvironmentEventRuntime::default();

            runtime.start(state.clone()).unwrap();
            let observation_epoch = state.signal_event(EnvironmentEvent::WillSleep);
            assert_eq!(target_session_epoch.load(Ordering::SeqCst), 1);
            assert_eq!(
                stops.lock().as_slice(),
                ["the system is preparing to sleep"]
            );
            assert_eq!(
                state.user_session_snapshot().state,
                UserSessionState::Unknown
            );
            runtime
                .sender()
                .unwrap()
                .send(EnvironmentEventCommand::Observe {
                    event: EnvironmentEvent::WillSleep,
                    observation_epoch,
                })
                .unwrap();
            runtime.shutdown().unwrap();
            runtime.shutdown().unwrap();

            assert_eq!(
                stops.lock().as_slice(),
                ["the system is preparing to sleep"]
            );
            assert_eq!(
                state.user_session_snapshot().state,
                UserSessionState::Inactive
            );
        }

        #[test]
        fn secure_input_transition_requests_a_safety_stop() {
            let stops = Arc::new(Mutex::new(Vec::new()));
            let captured = stops.clone();
            let revision = Arc::new(AtomicU64::new(0));
            let state = EnvironmentState {
                capabilities: RwLock::new(EnvironmentCapabilityState {
                    permissions: available_permissions(),
                    secure_input: None,
                    user_session: UserSessionCapability::new(UserSessionState::Active, None),
                }),
                initialization_error: RwLock::new(None),
                revision: revision.clone(),
                lifecycle_unsafe: AtomicBool::new(false),
                lifecycle_observation_epoch: AtomicU64::new(0),
                lifecycle_classified_epoch: AtomicU64::new(0),
                target_session_epoch: Arc::new(AtomicU64::new(0)),
                unsafe_transition: Arc::new(move |reason| captured.lock().push(reason)),
                permission_loss: Arc::new(|_| {}),
                capability_changed: Arc::new(|| {}),
            };

            state.observe_secure_input(SecureInputCapability::new(SecureInputState::Clear, None));
            state.observe_secure_input(SecureInputCapability::new(
                SecureInputState::Active,
                Some("protected input is active".into()),
            ));

            assert_eq!(stops.lock().as_slice(), ["protected input is active"]);
            assert_eq!(revision.load(Ordering::SeqCst), 2);
            assert!(matches!(
                query_secure_input().state,
                SecureInputState::Clear | SecureInputState::Active
            ));
        }

        #[test]
        fn permission_loss_requests_one_safety_stop_and_grants_only_refresh_state() {
            let stops = Arc::new(Mutex::new(Vec::new()));
            let captured_stops = stops.clone();
            let changes = Arc::new(AtomicU64::new(0));
            let captured_changes = changes.clone();
            let revision = Arc::new(AtomicU64::new(0));
            let state = EnvironmentState {
                capabilities: RwLock::new(EnvironmentCapabilityState {
                    permissions: available_permissions(),
                    secure_input: None,
                    user_session: UserSessionCapability::new(UserSessionState::Active, None),
                }),
                initialization_error: RwLock::new(None),
                revision: revision.clone(),
                lifecycle_unsafe: AtomicBool::new(false),
                lifecycle_observation_epoch: AtomicU64::new(0),
                lifecycle_classified_epoch: AtomicU64::new(0),
                target_session_epoch: Arc::new(AtomicU64::new(0)),
                unsafe_transition: Arc::new(|_| {}),
                permission_loss: Arc::new(move |reason| captured_stops.lock().push(reason)),
                capability_changed: Arc::new(move || {
                    captured_changes.fetch_add(1, Ordering::SeqCst);
                }),
            };

            state.observe_permissions(denied_recording_permissions());
            state.observe_permissions(denied_recording_permissions());
            assert_eq!(stops.lock().len(), 1);
            assert!(stops.lock()[0].contains("Input Monitoring"));
            assert_eq!(revision.load(Ordering::SeqCst), 1);
            assert_eq!(changes.load(Ordering::SeqCst), 1);

            state.observe_permissions(available_permissions());
            assert_eq!(stops.lock().len(), 1);
            assert_eq!(revision.load(Ordering::SeqCst), 2);
            assert_eq!(changes.load(Ordering::SeqCst), 2);
        }
    }
}

#[cfg(all(
    target_os = "macos",
    any(feature = "native-test-harness", feature = "macos-final-candidate")
))]
pub(crate) use native_scaffolding::current_display_topology_for_native_test;
#[cfg(target_os = "macos")]
pub(crate) use native_scaffolding::open_permission_settings;
#[cfg(target_os = "macos")]
pub(crate) use native_scaffolding::Environment;
#[cfg(all(target_os = "macos", feature = "macos-final-candidate"))]
pub(crate) use native_scaffolding::{
    current_app_active_for_final_candidate, current_own_window_ids_for_final_candidate,
    windows_belong_to_different_apps,
};
