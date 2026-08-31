use std::{collections::HashMap, marker::PhantomData, path::Path, sync::Arc};

#[cfg(target_os = "macos")]
use std::{ffi::c_void, sync::OnceLock};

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

impl DiscoveredMacTarget {
    fn into_renderer_target(self) -> TargetWindow {
        TargetWindow::Macos {
            platform: MacosTargetPlatform::Macos,
            target_id: self.target_id,
            label: self.label,
        }
    }
}

fn build_macos_targets(
    observations: Vec<MacWindowObservation>,
    current_process_id: u32,
    opaque_salt: &[u8],
    mut process_identity: impl FnMut(u32) -> Option<MacProcessIdentity>,
) -> Vec<DiscoveredMacTarget> {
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
        targets.push(DiscoveredMacTarget { target_id, label });
    }

    targets.sort_by(|left, right| {
        left.label
            .to_lowercase()
            .cmp(&right.label.to_lowercase())
            .then_with(|| left.target_id.cmp(&right.target_id))
    });
    targets
}

fn valid_window_bounds(bounds: MacWindowBounds) -> bool {
    [bounds.x, bounds.y, bounds.width, bounds.height]
        .into_iter()
        .all(f64::is_finite)
        && bounds.width > 0.0
        && bounds.height > 0.0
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

fn absolute_path(value: &str) -> bool {
    !value.is_empty() && Path::new(value).is_absolute()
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
    let application_name = if identity.application_name.trim().is_empty() {
        identity.bundle_id.trim()
    } else {
        identity.application_name.trim()
    };
    let suffix = format!(
        "Window {ordinal} · {:.0}×{:.0} at {:.0},{:.0}",
        observation.bounds.width,
        observation.bounds.height,
        observation.bounds.x,
        observation.bounds.y,
    );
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
    let observations = query_window_observations()?;
    Ok(build_macos_targets(
        observations,
        std::process::id(),
        process_target_salt(),
        query_process_identity,
    )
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
    let pid = i32::try_from(process_id).ok()?;
    let application = NSRunningApplication::runningApplicationWithProcessIdentifier(pid)?;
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
        require_native_permission(NativePermission::EventPosting)
            .and_then(|()| require_native_permission(NativePermission::Accessibility))
            .map_err(DispatchError::definitely_not_dispatched)?;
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
        require_native_permission(NativePermission::EventPosting)
            .and_then(|()| require_native_permission(NativePermission::Accessibility))
            .map_err(DispatchError::definitely_not_dispatched)?;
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

    fn start(&self, _macro_id: String, _preview: CallbackIngress<S>) -> Result<String, String> {
        Err(format!("{UNAVAILABLE}; recording is disabled"))
    }

    fn capture_for_finalization(&self, _expected_macro_id: &str) -> Result<Vec<S>, String> {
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

    fn active_session_id(&self) -> Option<String> {
        None
    }

    fn preview_steps_for(&self, _expected_macro_id: &str) -> Result<Vec<S>, String> {
        Err(format!("{UNAVAILABLE}; recording preview is disabled"))
    }
}

#[cfg(test)]
mod discovery_tests {
    use std::{cell::Cell, collections::HashMap};

    use super::{build_macos_targets, MacProcessIdentity, MacWindowBounds, MacWindowObservation};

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
}

#[cfg(target_os = "macos")]
mod native_scaffolding {
    use std::{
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
        NSApplication, NSWorkspace, NSWorkspaceDidWakeNotification,
        NSWorkspaceScreensDidSleepNotification, NSWorkspaceScreensDidWakeNotification,
        NSWorkspaceSessionDidBecomeActiveNotification,
        NSWorkspaceSessionDidResignActiveNotification, NSWorkspaceWillPowerOffNotification,
        NSWorkspaceWillSleepNotification,
    };
    use objc2_core_foundation::{
        kCFRunLoopDefaultMode, CFBoolean, CFDictionary, CFRetained, CFRunLoop, CFString, CFType,
    };
    use objc2_core_graphics::CGSessionCopyCurrentDictionary;
    use objc2_foundation::{NSNotification, NSNotificationCenter, NSString, NSURL};
    use parking_lot::{Mutex, RwLock};
    use tauri::AppHandle;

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

    use super::{query_native_permission, NativePermission, NativePermissionStatus};

    const START_TIMEOUT: Duration = Duration::from_secs(2);
    const STOP_TIMEOUT: Duration = Duration::from_secs(2);
    const SECURE_INPUT_POLL_INTERVAL: Duration = Duration::from_millis(100);
    const PERMISSION_POLL_INTERVAL: Duration = Duration::from_millis(500);
    const CONTROL_POLL_INTERVAL: Duration = Duration::from_millis(10);
    const RUN_LOOP_SLICE_SECONDS: f64 = 0.01;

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

        pub(crate) fn shutdown(&self) -> Result<(), String> {
            let mut errors = Vec::new();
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
            classify_session_facts, permission_settings_url, query_secure_input,
            EnvironmentCapabilityState, EnvironmentEvent, EnvironmentEventCommand,
            EnvironmentEventRuntime, EnvironmentState, NativeRunLoopThread,
            PermissionCapabilitySet, SecureInputMonitor,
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
                unsafe_transition: Arc::new(move |reason| captured.lock().push(reason)),
                permission_loss: Arc::new(|_| {}),
                capability_changed: Arc::new(|| {}),
            });
            let runtime = EnvironmentEventRuntime::default();

            runtime.start(state.clone()).unwrap();
            let observation_epoch = state.signal_event(EnvironmentEvent::WillSleep);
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

#[cfg(target_os = "macos")]
pub(crate) use native_scaffolding::open_permission_settings;
#[cfg(target_os = "macos")]
pub(crate) use native_scaffolding::Environment;
