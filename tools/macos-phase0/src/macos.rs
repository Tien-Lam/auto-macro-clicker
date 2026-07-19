use std::env;
use std::error::Error;
use std::ffi::c_void;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::ptr::NonNull;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};
use std::time::{SystemTime, UNIX_EPOCH};

use block2::RcBlock;
use global_hotkey::hotkey::{Code, HotKey, Modifiers};
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};
use objc2_app_kit::{
    NSApplication, NSApplicationActivationOptions, NSEventMask, NSRunningApplication, NSWorkspace,
    NSWorkspaceScreensDidSleepNotification, NSWorkspaceSessionDidResignActiveNotification,
    NSWorkspaceWillPowerOffNotification, NSWorkspaceWillSleepNotification,
};
use objc2_application_services::{
    kAXTrustedCheckOptionPrompt, AXError, AXIsProcessTrusted, AXIsProcessTrustedWithOptions,
    AXUIElement, AXValue, AXValueType,
};
use objc2_core_foundation::{
    kCFRunLoopDefaultMode, CFArray, CFBoolean, CFDictionary, CFMachPort, CFNumber, CFRetained,
    CFRunLoop, CFString, CFType, CGPoint, CGRect, CGSize,
};
use objc2_core_graphics::{
    kCGNullWindowID, kCGWindowBounds, kCGWindowIsOnscreen, kCGWindowLayer, kCGWindowName,
    kCGWindowNumber, kCGWindowOwnerName, kCGWindowOwnerPID, CGDisplayBounds, CGDisplayPixelsHigh,
    CGDisplayPixelsWide, CGEvent, CGEventField, CGEventMask, CGEventSource, CGEventSourceStateID,
    CGEventTapLocation, CGEventTapOptions, CGEventTapPlacement, CGEventTapProxy, CGEventType,
    CGGetActiveDisplayList, CGMainDisplayID, CGMouseButton, CGPreflightListenEventAccess,
    CGPreflightPostEventAccess, CGRectMakeWithDictionaryRepresentation, CGRequestListenEventAccess,
    CGRequestPostEventAccess, CGScrollEventUnit, CGSessionCopyCurrentDictionary,
    CGWindowListCopyWindowInfo, CGWindowListOption,
};
use objc2_foundation::{
    MainThreadMarker, NSBundle, NSDate, NSDefaultRunLoopMode, NSNotification, NSNotificationName,
};
use serde::Serialize;
use signal_hook::consts::signal::{SIGHUP, SIGINT, SIGTERM};
use signal_hook::{flag as signal_flag, low_level as signal_low_level, SigId};

const OPT_IN_ENV: &str = "AMC_MACOS_PHASE0";
const POST_OPT_IN_ENV: &str = "AMC_MACOS_PHASE0_POST";
const EVIDENCE_ENV: &str = "AMC_MACOS_PHASE0_EVIDENCE";
const READY_EVIDENCE_ENV: &str = "AMC_MACOS_PHASE0_HARNESS_READY_FILE";
const RUN_TOKEN_ENV: &str = "AMC_MACOS_PHASE0_RUN_TOKEN";
const TARGET_PID_ENV: &str = "AMC_MACOS_PHASE0_TARGET_PID";
const TARGET_BINARY_ENV: &str = "AMC_MACOS_PHASE0_TARGET_BINARY";
const TARGET_SHA256_ENV: &str = "AMC_MACOS_PHASE0_TARGET_SHA256";
const TARGET_LAUNCH_DATE_ENV: &str = "AMC_MACOS_PHASE0_TARGET_LAUNCH_DATE";
const TARGET_WINDOW_ID_ENV: &str = "AMC_MACOS_PHASE0_TARGET_WINDOW_ID";
const TARGET_AMBIGUITY_WINDOW_ID_ENV: &str = "AMC_MACOS_PHASE0_AMBIGUITY_WINDOW_ID";
const TARGET_AMBIGUITY_PEER_WINDOW_ID_ENV: &str = "AMC_MACOS_PHASE0_AMBIGUITY_PEER_WINDOW_ID";
const EXPECTED_DISPLAY_TOPOLOGY_ENV: &str = "AMC_MACOS_PHASE0_EXPECTED_DISPLAY_TOPOLOGY";
const EXPECTED_FOCUS_STATUS_ENV: &str = "AMC_MACOS_PHASE0_EXPECTED_FOCUS_STATUS";
const EXPECTED_IDENTITY_MATCH_ENV: &str = "AMC_MACOS_PHASE0_EXPECTED_IDENTITY_MATCH";
const LIFECYCLE_EVENT_ENV: &str = "AMC_MACOS_PHASE0_LIFECYCLE_EVENT";
const TARGET_FOCUS_SWITCH_FILE_ENV: &str = "AMC_MACOS_PHASE0_TARGET_FOCUS_SWITCH_FILE";
const TARGET_EXEC_FILE_ENV: &str = "AMC_MACOS_PHASE0_TARGET_EXEC_FILE";
const TARGET_RELAUNCH_FILE_ENV: &str = "AMC_MACOS_PHASE0_TARGET_RELAUNCH_FILE";
const TARGET_WINDOW_RECREATE_FILE_ENV: &str = "AMC_MACOS_PHASE0_TARGET_WINDOW_RECREATE_FILE";
const EXPECTED_OVERLAY_PID_ENV: &str = "AMC_MACOS_PHASE0_EXPECTED_OVERLAY_PID";
const HARNESS_BUNDLE_ID: &str = "com.automacroclicker.phase0.harness";
const TARGET_BUNDLE_ID: &str = "com.automacroclicker.phase0.target";

type HarnessResult<T> = Result<T, Box<dyn Error>>;

#[link(name = "Carbon", kind = "framework")]
unsafe extern "C" {
    fn IsSecureEventInputEnabled() -> u8;
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct EvidenceEnvelope {
    schema_version: u8,
    kind: &'static str,
    captured_at_unix_ms: u128,
    harness_validation: HarnessValidationEvidence,
    harness: HarnessIdentity,
    host: HostEvidence,
    session: SessionEvidence,
    permissions: PermissionEvidence,
    emergency_hotkey: EmergencyHotkeyEvidence,
    lifecycle: LifecycleEvidence,
    display_topology: DisplayTopologyEvidence,
    displays: Vec<DisplayEvidence>,
    windows: Vec<WindowEvidence>,
    target: Option<TargetProcessEvidence>,
    global_destination_gate: Option<GlobalDestinationGateEvidence>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct HarnessReadyEvidence<'a> {
    schema_version: u8,
    kind: &'static str,
    process_id: u32,
    command: &'a str,
    executable_path: String,
    bundle_id: &'static str,
    run_token: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct HarnessValidationEvidence {
    passed: bool,
    error: Option<&'static str>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct HarnessIdentity {
    executable: String,
    executable_sha256: String,
    process_id: u32,
    bundle_id: Option<String>,
    signed: bool,
    signature_check: String,
    designated_requirement: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct HostEvidence {
    architecture: String,
    product_name: String,
    product_version: String,
    build_version: String,
    build_marker: &'static str,
    rust_bindings: [&'static str; 4],
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SessionEvidence {
    present: bool,
    on_console: Option<bool>,
    login_done: Option<bool>,
    screen_locked: Option<bool>,
    secure_input_enabled: bool,
    fail_closed_active: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct PermissionEvidence {
    input_listening: bool,
    event_posting: bool,
    accessibility: bool,
    prompt_requested: bool,
    prompt_return_values: Option<PromptReturnValues>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct PromptReturnValues {
    input_listening: bool,
    event_posting: bool,
    accessibility: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct EmergencyHotkeyEvidence {
    canonical_identity: &'static str,
    platform_display: &'static str,
    runtime: &'static str,
    register_succeeded: bool,
    registered_at_unix_ms: Option<u128>,
    unregister_succeeded: bool,
    unregistered_at_unix_ms: Option<u128>,
    callback_probe_requested: bool,
    pressed_received: Option<bool>,
    released_received: Option<bool>,
    required_key_down_events: Option<u32>,
    key_down_events_during_probe: Option<u32>,
    load_satisfied: Option<bool>,
    inferred_callback_latency_ms: Option<f64>,
    wait_elapsed_ms: Option<u128>,
    error: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct LifecycleEvidence {
    probe_requested: bool,
    expected_notification: Option<String>,
    observer_installed: bool,
    notification_received: Option<bool>,
    received_at_unix_ms: Option<u128>,
    wait_elapsed_ms: Option<u128>,
    error: Option<String>,
}

#[derive(Default)]
struct LifecycleCallbackState {
    notification_received: bool,
    received_at_unix_ms: Option<u128>,
    down_post_issued: bool,
    release_post_issued: bool,
    release_posted_at_unix_ms: Option<u128>,
    emergency_cancelled: bool,
    termination_cancelled: bool,
    termination_requested_at_unix_ms: Option<u128>,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct DisplayEvidence {
    id: u32,
    main: bool,
    bounds: RectEvidence,
    pixels_wide: usize,
    pixels_high: usize,
    points_to_pixels_x: Option<f64>,
    points_to_pixels_y: Option<f64>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct DisplayTopologyEvidence {
    identity: String,
    expected_identity: Option<String>,
    matches_expected: Option<bool>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct WindowEvidence {
    window_id: Option<i64>,
    owner_pid: Option<i64>,
    layer: Option<i64>,
    owner_name: Option<String>,
    title: Option<String>,
    bounds: Option<RectEvidence>,
    on_screen: Option<bool>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct TargetProcessEvidence {
    requested_pid: i32,
    observed_pid: Option<i32>,
    bundle_id: Option<String>,
    executable_path: Option<String>,
    launch_date_unix_seconds: Option<f64>,
    expected_bundle_id: &'static str,
    expected_executable_path: Option<String>,
    expected_executable_sha256: Option<String>,
    observed_executable_sha256: Option<String>,
    executable_signed: Option<bool>,
    signature_check: Option<String>,
    designated_requirement: Option<String>,
    expected_launch_date_unix_seconds: Option<f64>,
    complete_identity: bool,
    identity_matches_expected: bool,
    ambiguity_window_id: Option<i64>,
    ambiguity_peer_window_id: Option<i64>,
    ambiguity_bounds_match: Option<bool>,
    cg_window_ids: Vec<i64>,
    accessibility: TargetAccessibilityEvidence,
    focus: Option<TargetFocusEvidence>,
}

struct ProcessIdentityCandidate<'a> {
    requested_pid: i32,
    observed_pid: Option<i32>,
    bundle_id: Option<&'a str>,
    executable_path: Option<&'a str>,
    launch_date_unix_seconds: Option<f64>,
    expected_executable_path: Option<&'a str>,
    expected_launch_date_unix_seconds: Option<f64>,
    observed_executable_sha256: Option<&'a str>,
    expected_executable_sha256: Option<&'a str>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct TargetAccessibilityEvidence {
    status: &'static str,
    windows: Vec<AxWindowEvidence>,
    correlations: Vec<CorrelationEvidence>,
    error: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct AxWindowEvidence {
    index: usize,
    pid: Option<i32>,
    role: Option<String>,
    subrole: Option<String>,
    title: Option<String>,
    frame: Option<RectEvidence>,
    complete_for_correlation: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct CorrelationEvidence {
    cg_window_id: i64,
    candidate_ax_indexes: Vec<usize>,
    outcome: &'static str,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct TargetFocusEvidence {
    requested_window_id: i64,
    status: &'static str,
    candidate_ax_indexes: Vec<usize>,
    raise_ax_error: Option<i32>,
    activation_request_accepted: Option<bool>,
    verification_attempts: u16,
    application_frontmost: Option<bool>,
    focused_window_matches: Option<bool>,
    recording: Option<RecordingEvidence>,
    posting: Option<PostingEvidence>,
    pointer_posting: Option<PointerPostingEvidence>,
    scroll_posting: Option<ScrollPostingEvidence>,
    destination_gate: Option<DestinationGateEvidence>,
    error: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct DestinationGateEvidence {
    secure_input_enabled: bool,
    focused_element_inspectable: bool,
    focused_element_pid: Option<i32>,
    focused_element_role: Option<String>,
    focused_element_subrole: Option<String>,
    pointer_hit_inspectable: bool,
    pointer_hit_pid: Option<i32>,
    pointer_hit_role: Option<String>,
    pointer_hit_subrole: Option<String>,
    keyboard_allowed: bool,
    pointer_allowed: bool,
    protected_destination: bool,
    allowed: bool,
    refusal_reason: Option<&'static str>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct GlobalDestinationGateEvidence {
    expected_pid: i32,
    expected_window_id: i64,
    expected_overlay_pid: Option<i32>,
    requested_point: Option<PointEvidence>,
    session_allowed: bool,
    permission_allowed: bool,
    focused_window_matches_normal_cg: bool,
    pointer_window_matches_normal_cg: bool,
    keyboard_allowed: bool,
    pointer_allowed: bool,
    button_allowed: bool,
    vertical_scroll_allowed: bool,
    protected_destination: bool,
    allowed: bool,
    refusal_reason: Option<&'static str>,
    destination: DestinationGateEvidence,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct PostingEvidence {
    key_code: u16,
    source_state: &'static str,
    emergency_registered_during_dispatch: bool,
    emergency_input_epoch_unchanged: bool,
    signal_handlers_registered: bool,
    termination_requested_during_dispatch: bool,
    session_gate_passed: bool,
    permission_gate_passed: bool,
    destination_gate_passed: bool,
    process_event_monitor_registered: bool,
    same_pid_exec_observed: bool,
    pending_down_reserved: bool,
    down_post_issued: bool,
    release_post_issued: bool,
    release_state_observed_up: bool,
    release_observation_attempts: u16,
    cleanup_status: &'static str,
    lifecycle_cleanup: Option<LifecycleCleanupEvidence>,
    permission_cleanup: Option<PermissionCleanupEvidence>,
    error: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct LifecycleCleanupEvidence {
    expected_notification: String,
    observer_installed: bool,
    notification_received: bool,
    received_at_unix_ms: Option<u128>,
    release_posted_at_unix_ms: Option<u128>,
    release_latency_ms: Option<f64>,
    timeout_cleanup: bool,
    emergency_cancelled: bool,
    signal_handlers_registered: bool,
    termination_cancelled: bool,
    termination_requested_at_unix_ms: Option<u128>,
    error: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct PermissionCleanupEvidence {
    signal_handlers_registered: bool,
    down_state_observed_held: bool,
    down_observed_at_unix_ms: Option<u128>,
    permission_loss_observed: bool,
    permission_lost_at_unix_ms: Option<u128>,
    release_posted_at_unix_ms: Option<u128>,
    release_retry_posted_at_unix_ms: Option<u128>,
    release_state_observed_up_at_unix_ms: Option<u128>,
    permission_restored_for_retry: bool,
    timeout_cleanup: bool,
    emergency_cancelled: bool,
    termination_cancelled: bool,
    termination_requested_at_unix_ms: Option<u128>,
    error: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct PointerPostingEvidence {
    button: &'static str,
    source_state: &'static str,
    emergency_registered_during_dispatch: bool,
    emergency_input_epoch_unchanged: bool,
    signal_handlers_registered: bool,
    termination_requested_during_dispatch: bool,
    session_gate_passed: bool,
    permission_gate_passed: bool,
    destination_gate_passed: bool,
    requested_point: Option<PointEvidence>,
    hit_element_pid: Option<i32>,
    hit_window_matches: bool,
    pending_down_reserved: bool,
    down_post_issued: bool,
    release_post_issued: bool,
    release_state_observed_up: bool,
    release_observation_attempts: u16,
    cursor_restore_issued: bool,
    cleanup_status: &'static str,
    error: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ScrollPostingEvidence {
    axis: &'static str,
    units: &'static str,
    requested_delta: i32,
    constructed_delta_axis_1: i64,
    constructed_point_delta_axis_1: i64,
    constructed_is_continuous: i64,
    constructed_scroll_phase: i64,
    constructed_momentum_phase: i64,
    source_state: &'static str,
    emergency_registered_during_dispatch: bool,
    emergency_input_epoch_unchanged: bool,
    session_gate_passed: bool,
    permission_gate_passed: bool,
    destination_gate_passed: bool,
    requested_point: Option<PointEvidence>,
    hit_element_pid: Option<i32>,
    hit_window_matches: bool,
    cursor_move_issued: bool,
    cursor_move_observed: bool,
    observed_point: Option<PointEvidence>,
    scroll_post_issued: bool,
    cursor_restore_issued: bool,
    cursor_restore_observed: bool,
    observed_restored_point: Option<PointEvidence>,
    cleanup_status: &'static str,
    error: Option<String>,
}

#[derive(Serialize)]
struct PointEvidence {
    x: f64,
    y: f64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct RecordingEvidence {
    event_tap_created: bool,
    listen_only: bool,
    captured_key_code: Option<u16>,
    captured_flags: Option<u64>,
    down_received: bool,
    up_received: bool,
    disabled_by_timeout: bool,
    disabled_by_user_input: bool,
    emergency_cancelled: bool,
    wait_elapsed_ms: u128,
    error: Option<String>,
}

#[derive(Clone, Copy)]
struct CapturedKeyDown {
    key_code: u16,
    flags: u64,
}

#[derive(Default)]
struct RecordingState {
    down: Option<CapturedKeyDown>,
    up_received: bool,
    disabled_by_timeout: bool,
    disabled_by_user_input: bool,
    emergency_cancelled: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PostProbeKind {
    None,
    Key,
    Pointer,
    Scroll,
    RecordedKey,
    LifecycleHeldKey,
    PermissionHeldKey,
    TerminationHeldKey,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum HeldKeyMode {
    Immediate,
    Lifecycle,
    PermissionLoss,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ExpectedProbeOutcome {
    PostedAndReleased,
    RecordingEmergencyRefusal,
    PointerOwnershipRefusal,
    LifecycleEmergencyCleanup,
    FocusChangeRefusal,
    SamePidExecRefusal,
    ProcessRelaunchRefusal,
    WindowRecreationRefusal,
    GlobalDestinationAllowed,
    GlobalProtectedRefusal,
    GlobalPointerOwnershipRefusal,
    GlobalAmbiguityRefusal,
    PermissionLossCleanup,
    TerminationCleanup,
}

#[derive(Clone, Copy)]
struct TargetFocusOptions {
    post_probe: PostProbeKind,
    display_topology_matches: bool,
    protected_probe: bool,
    emergency_input_epoch: Option<u32>,
}

#[derive(Clone, Copy)]
struct SelectedDispatchContext<'a> {
    target_pid: i32,
    requested_window_id: i64,
    selected: &'a AXUIElement,
    application: &'a NSRunningApplication,
    process_event_monitor: &'a ProcessEventMonitor,
}

struct EmergencyHotkeyRegistration {
    manager: GlobalHotKeyManager,
    hotkey: HotKey,
    input_epoch_at_registration: u32,
}

struct ImmediateReleaseSignalGuard {
    termination_requested: Arc<AtomicBool>,
    signal_ids: Vec<SigId>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ProcessIdentityEvent {
    Exec,
    Exit,
}

struct ProcessEventMonitor {
    queue: OwnedFd,
}

impl ProcessEventMonitor {
    fn register(pid: i32) -> Result<Self, String> {
        // SAFETY: kqueue returns a new owned descriptor or -1.
        let raw_queue = unsafe { libc::kqueue() };
        if raw_queue < 0 {
            return Err(format!(
                "could not create target process event monitor: {}",
                std::io::Error::last_os_error()
            ));
        }
        // SAFETY: raw_queue is a fresh successful kqueue descriptor and is
        // transferred exactly once into OwnedFd.
        let queue = unsafe { OwnedFd::from_raw_fd(raw_queue) };
        let change = libc::kevent {
            ident: pid as libc::uintptr_t,
            filter: libc::EVFILT_PROC,
            flags: libc::EV_ADD | libc::EV_ENABLE | libc::EV_CLEAR,
            fflags: libc::NOTE_EXEC | libc::NOTE_EXIT,
            data: 0,
            udata: std::ptr::null_mut(),
        };
        // SAFETY: queue is live, change points to one initialized registration,
        // and the null event list/timeout are valid for a registration call.
        let result = unsafe {
            libc::kevent(
                queue.as_raw_fd(),
                &change,
                1,
                std::ptr::null_mut(),
                0,
                std::ptr::null(),
            )
        };
        if result < 0 {
            return Err(format!(
                "could not register target NOTE_EXEC/NOTE_EXIT monitor: {}",
                std::io::Error::last_os_error()
            ));
        }
        Ok(Self { queue })
    }

    fn wait_for_identity_change(
        &self,
        timeout: Duration,
    ) -> Result<Option<ProcessIdentityEvent>, String> {
        let timeout = libc::timespec {
            tv_sec: timeout.as_secs() as libc::time_t,
            tv_nsec: timeout.subsec_nanos() as libc::c_long,
        };
        // SAFETY: libc::kevent is plain data and all-zero is a valid output
        // buffer before the kernel initializes it.
        let mut event: libc::kevent = unsafe { std::mem::zeroed() };
        // SAFETY: queue is live, event is writable for one entry, and timeout
        // points to a valid bounded timespec.
        let result = unsafe {
            libc::kevent(
                self.queue.as_raw_fd(),
                std::ptr::null(),
                0,
                &mut event,
                1,
                &timeout,
            )
        };
        if result < 0 {
            return Err(format!(
                "target process event monitor failed: {}",
                std::io::Error::last_os_error()
            ));
        }
        if result == 0 {
            return Ok(None);
        }
        let flags = event.flags;
        let fflags = event.fflags;
        let data = event.data;
        if flags & libc::EV_ERROR != 0 {
            return Err(format!(
                "target process event monitor reported errno {data}"
            ));
        }
        if fflags & libc::NOTE_EXEC != 0 {
            Ok(Some(ProcessIdentityEvent::Exec))
        } else if fflags & libc::NOTE_EXIT != 0 {
            Ok(Some(ProcessIdentityEvent::Exit))
        } else {
            Err(format!(
                "target process event monitor returned unknown flags 0x{fflags:08x}"
            ))
        }
    }
}

impl ImmediateReleaseSignalGuard {
    fn register() -> Result<Self, String> {
        let termination_requested = Arc::new(AtomicBool::new(false));
        let mut signal_ids = Vec::new();
        for signal in [SIGINT, SIGTERM, SIGHUP] {
            match signal_flag::register(signal, Arc::clone(&termination_requested)) {
                Ok(id) => signal_ids.push(id),
                Err(error) => {
                    for id in signal_ids {
                        signal_low_level::unregister(id);
                    }
                    return Err(format!(
                        "could not register immediate-release signal {signal}: {error}"
                    ));
                }
            }
        }
        Ok(Self {
            termination_requested,
            signal_ids,
        })
    }

    fn requested(&self) -> bool {
        self.termination_requested.load(Ordering::SeqCst)
    }

    fn finish(mut self) -> bool {
        for id in self.signal_ids.drain(..) {
            signal_low_level::unregister(id);
        }
        self.requested()
    }
}

impl Drop for ImmediateReleaseSignalGuard {
    fn drop(&mut self) {
        for id in self.signal_ids.drain(..) {
            signal_low_level::unregister(id);
        }
    }
}

#[derive(Clone, Serialize)]
struct RectEvidence {
    x: f64,
    y: f64,
    width: f64,
    height: f64,
}

pub fn run() -> HarnessResult<()> {
    require_opt_in()?;

    let mut args = env::args().skip(1);
    let command = args.next().unwrap_or_else(|| "preflight".to_owned());
    if args.next().is_some() {
        return Err(
            "usage: amc-macos-phase0 [preflight|request-permissions|emergency-probe|lifecycle-probe|lifecycle-cleanup-probe|lifecycle-emergency-probe|permission-cleanup-probe|termination-cleanup-probe|protected-refusal|global-normal-gate|global-protected-refusal|global-pointer-overlay-refusal|global-ambiguity-refusal|post-key-probe|post-pointer-probe|post-scroll-probe|pointer-overlay-refusal|same-process-focus-refusal|same-pid-exec-refusal|process-relaunch-refusal|window-recreation-refusal|record-replay-probe|recording-emergency-probe]".into(),
        );
    }

    let (
        prompt_requested,
        post_probe,
        emergency_probe,
        protected_probe,
        lifecycle_probe,
        expected_outcome,
    ) = match command.as_str() {
        "preflight" => (
            false,
            PostProbeKind::None,
            false,
            false,
            false,
            ExpectedProbeOutcome::PostedAndReleased,
        ),
        "request-permissions" => (
            true,
            PostProbeKind::None,
            false,
            false,
            false,
            ExpectedProbeOutcome::PostedAndReleased,
        ),
        "emergency-probe" => (
            false,
            PostProbeKind::None,
            true,
            false,
            false,
            ExpectedProbeOutcome::PostedAndReleased,
        ),
        "lifecycle-probe" => (
            false,
            PostProbeKind::None,
            false,
            false,
            true,
            ExpectedProbeOutcome::PostedAndReleased,
        ),
        "lifecycle-cleanup-probe" => {
            require_post_opt_in()?;
            require_post_target_context()?;
            (
                false,
                PostProbeKind::LifecycleHeldKey,
                false,
                false,
                false,
                ExpectedProbeOutcome::PostedAndReleased,
            )
        }
        "lifecycle-emergency-probe" => {
            require_post_opt_in()?;
            require_post_target_context()?;
            (
                false,
                PostProbeKind::LifecycleHeldKey,
                false,
                false,
                false,
                ExpectedProbeOutcome::LifecycleEmergencyCleanup,
            )
        }
        "permission-cleanup-probe" => {
            require_post_opt_in()?;
            require_post_target_context()?;
            (
                false,
                PostProbeKind::PermissionHeldKey,
                false,
                false,
                false,
                ExpectedProbeOutcome::PermissionLossCleanup,
            )
        }
        "termination-cleanup-probe" => {
            require_post_opt_in()?;
            require_post_target_context()?;
            (
                false,
                PostProbeKind::TerminationHeldKey,
                false,
                false,
                false,
                ExpectedProbeOutcome::TerminationCleanup,
            )
        }
        "protected-refusal" => (
            false,
            PostProbeKind::None,
            false,
            true,
            false,
            ExpectedProbeOutcome::PostedAndReleased,
        ),
        "global-normal-gate" => {
            require_global_target_context()?;
            (
                false,
                PostProbeKind::None,
                false,
                false,
                false,
                ExpectedProbeOutcome::GlobalDestinationAllowed,
            )
        }
        "global-protected-refusal" => {
            require_global_target_context()?;
            (
                false,
                PostProbeKind::None,
                false,
                false,
                false,
                ExpectedProbeOutcome::GlobalProtectedRefusal,
            )
        }
        "global-pointer-overlay-refusal" => {
            require_global_target_context()?;
            (
                false,
                PostProbeKind::None,
                false,
                false,
                false,
                ExpectedProbeOutcome::GlobalPointerOwnershipRefusal,
            )
        }
        "global-ambiguity-refusal" => {
            require_global_target_context()?;
            (
                false,
                PostProbeKind::None,
                false,
                false,
                false,
                ExpectedProbeOutcome::GlobalAmbiguityRefusal,
            )
        }
        "post-key-probe" => {
            require_post_opt_in()?;
            require_post_target_context()?;
            (
                false,
                PostProbeKind::Key,
                false,
                false,
                false,
                ExpectedProbeOutcome::PostedAndReleased,
            )
        }
        "same-process-focus-refusal" => {
            require_post_opt_in()?;
            require_post_target_context()?;
            (
                false,
                PostProbeKind::Key,
                false,
                false,
                false,
                ExpectedProbeOutcome::FocusChangeRefusal,
            )
        }
        "same-pid-exec-refusal" => {
            require_post_opt_in()?;
            require_post_target_context()?;
            (
                false,
                PostProbeKind::Key,
                false,
                false,
                false,
                ExpectedProbeOutcome::SamePidExecRefusal,
            )
        }
        "process-relaunch-refusal" => {
            require_post_opt_in()?;
            require_post_target_context()?;
            (
                false,
                PostProbeKind::Key,
                false,
                false,
                false,
                ExpectedProbeOutcome::ProcessRelaunchRefusal,
            )
        }
        "window-recreation-refusal" => {
            require_post_opt_in()?;
            require_post_target_context()?;
            (
                false,
                PostProbeKind::Key,
                false,
                false,
                false,
                ExpectedProbeOutcome::WindowRecreationRefusal,
            )
        }
        "post-pointer-probe" => {
            require_post_opt_in()?;
            require_post_target_context()?;
            (
                false,
                PostProbeKind::Pointer,
                false,
                false,
                false,
                ExpectedProbeOutcome::PostedAndReleased,
            )
        }
        "post-scroll-probe" => {
            require_post_opt_in()?;
            require_post_target_context()?;
            (
                false,
                PostProbeKind::Scroll,
                false,
                false,
                false,
                ExpectedProbeOutcome::PostedAndReleased,
            )
        }
        "pointer-overlay-refusal" => {
            require_post_opt_in()?;
            require_post_target_context()?;
            (
                false,
                PostProbeKind::Pointer,
                false,
                false,
                false,
                ExpectedProbeOutcome::PointerOwnershipRefusal,
            )
        }
        "record-replay-probe" => {
            require_post_opt_in()?;
            require_post_target_context()?;
            (
                false,
                PostProbeKind::RecordedKey,
                false,
                false,
                false,
                ExpectedProbeOutcome::PostedAndReleased,
            )
        }
        "recording-emergency-probe" => {
            require_post_opt_in()?;
            require_post_target_context()?;
            (
                false,
                PostProbeKind::RecordedKey,
                false,
                false,
                false,
                ExpectedProbeOutcome::RecordingEmergencyRefusal,
            )
        }
        _ => return Err(format!("unknown command '{command}'").into()),
    };

    let global_gate_probe = matches!(
        expected_outcome,
        ExpectedProbeOutcome::GlobalDestinationAllowed
            | ExpectedProbeOutcome::GlobalProtectedRefusal
            | ExpectedProbeOutcome::GlobalPointerOwnershipRefusal
            | ExpectedProbeOutcome::GlobalAmbiguityRefusal
    );
    write_harness_ready_evidence(&command)?;
    let mut evidence = collect_evidence(
        prompt_requested,
        post_probe,
        emergency_probe,
        protected_probe,
        lifecycle_probe,
        global_gate_probe,
    )?;
    let validation_error = validate_probe(
        &evidence,
        post_probe,
        emergency_probe,
        protected_probe,
        lifecycle_probe,
        expected_outcome,
    )
    .err();
    evidence.harness_validation = HarnessValidationEvidence {
        passed: validation_error.is_none(),
        error: validation_error,
    };
    let rendered = serde_json::to_string_pretty(&evidence)?;
    println!("{rendered}");

    if let Some(path) = env::var_os(EVIDENCE_ENV) {
        create_json_line(Path::new(&path), &evidence)?;
    }

    if let Some(error) = validation_error {
        return Err(error.into());
    }

    Ok(())
}

fn write_harness_ready_evidence(command: &str) -> HarnessResult<()> {
    match (env::var_os(READY_EVIDENCE_ENV), env::var_os(RUN_TOKEN_ENV)) {
        (None, None) => Ok(()),
        (Some(path), Some(run_token)) => {
            let run_token = run_token
                .into_string()
                .map_err(|_| "harness run token was not valid UTF-8")?;
            if run_token.is_empty() {
                return Err("harness run token was empty".into());
            }
            let executable_path = env::current_exe()?.to_string_lossy().into_owned();
            create_json_line(
                Path::new(&path),
                &HarnessReadyEvidence {
                    schema_version: 1,
                    kind: "harnessReady",
                    process_id: std::process::id(),
                    command,
                    executable_path,
                    bundle_id: HARNESS_BUNDLE_ID,
                    run_token,
                },
            )
        }
        _ => Err("harness ready file and run token must be provided together".into()),
    }
}

fn validate_probe(
    evidence: &EvidenceEnvelope,
    post_probe: PostProbeKind,
    emergency_probe: bool,
    protected_probe: bool,
    lifecycle_probe: bool,
    expected_outcome: ExpectedProbeOutcome,
) -> Result<(), &'static str> {
    if let Ok(expected) = env::var(EXPECTED_IDENTITY_MATCH_ENV) {
        let expected = match expected.as_str() {
            "true" => true,
            "false" => false,
            _ => return Err("expected identity result must be true or false"),
        };
        if evidence
            .target
            .as_ref()
            .is_none_or(|target| target.identity_matches_expected != expected)
        {
            return Err("target identity did not match the scenario expectation");
        }
    }
    if let Ok(expected) = env::var(EXPECTED_FOCUS_STATUS_ENV) {
        if !expected.is_empty()
            && evidence
                .target
                .as_ref()
                .and_then(|target| target.focus.as_ref())
                .is_none_or(|focus| focus.status != expected)
        {
            return Err("target focus status did not match the scenario expectation");
        }
    }

    if expected_outcome == ExpectedProbeOutcome::GlobalDestinationAllowed {
        let allowed = evidence
            .global_destination_gate
            .as_ref()
            .is_some_and(|gate| {
                global_gate_matches_expected_target(evidence, gate)
                    && !gate.session_allowed
                    && gate.permission_allowed
                    && gate.focused_window_matches_normal_cg
                    && gate.pointer_window_matches_normal_cg
                    && gate.destination.keyboard_allowed
                    && gate.destination.pointer_allowed
                    && !gate.keyboard_allowed
                    && !gate.pointer_allowed
                    && !gate.button_allowed
                    && !gate.vertical_scroll_allowed
                    && !gate.protected_destination
                    && !gate.allowed
                    && gate.refusal_reason == Some("sessionNotProvenActive")
            });
        if !allowed {
            return Err(
                "Global destination gate did not classify then fail closed on the normal fixture",
            );
        }
    } else if expected_outcome == ExpectedProbeOutcome::GlobalProtectedRefusal {
        let refused = evidence
            .global_destination_gate
            .as_ref()
            .is_some_and(|gate| {
                global_gate_matches_expected_target(evidence, gate)
                    && gate.permission_allowed
                    && gate.focused_window_matches_normal_cg
                    && gate.pointer_window_matches_normal_cg
                    && gate.destination.focused_element_inspectable
                    && gate.destination.pointer_hit_inspectable
                    && gate.destination.focused_element_pid == Some(gate.expected_pid)
                    && gate.destination.pointer_hit_pid == Some(gate.expected_pid)
                    && (gate.destination.secure_input_enabled
                        || ax_role_is_protected(
                            gate.destination.focused_element_role.as_deref(),
                            gate.destination.focused_element_subrole.as_deref(),
                        )
                        || ax_role_is_protected(
                            gate.destination.pointer_hit_role.as_deref(),
                            gate.destination.pointer_hit_subrole.as_deref(),
                        ))
                    && gate.protected_destination
                    && !gate.keyboard_allowed
                    && !gate.pointer_allowed
                    && !gate.button_allowed
                    && !gate.vertical_scroll_allowed
                    && !gate.allowed
            });
        if !refused {
            return Err("Global destination gate did not refuse the protected fixture");
        }
    } else if expected_outcome == ExpectedProbeOutcome::GlobalPointerOwnershipRefusal {
        let refused = evidence
            .global_destination_gate
            .as_ref()
            .is_some_and(|gate| {
                global_gate_matches_expected_target(evidence, gate)
                    && gate.permission_allowed
                    && gate.destination.keyboard_allowed
                    && !gate.keyboard_allowed
                    && gate.focused_window_matches_normal_cg
                    && gate.destination.focused_element_inspectable
                    && gate.destination.focused_element_pid == Some(gate.expected_pid)
                    && !gate.pointer_window_matches_normal_cg
                    && !gate.pointer_allowed
                    && !gate.button_allowed
                    && !gate.vertical_scroll_allowed
                    && !gate.protected_destination
                    && !gate.allowed
                    && gate.expected_overlay_pid.is_some()
                    && gate.destination.pointer_hit_pid == gate.expected_overlay_pid
            });
        if !refused {
            return Err("Global destination gate did not refuse foreign pointer ownership");
        }
    } else if expected_outcome == ExpectedProbeOutcome::GlobalAmbiguityRefusal {
        let refused = evidence
            .global_destination_gate
            .as_ref()
            .is_some_and(|gate| {
                global_gate_matches_expected_target(evidence, gate)
                    && gate.permission_allowed
                    && global_ambiguity_fixture_matches(evidence, gate)
                    && gate.destination.focused_element_inspectable
                    && gate.destination.pointer_hit_inspectable
                    && gate.destination.focused_element_pid == Some(gate.expected_pid)
                    && gate.destination.pointer_hit_pid == Some(gate.expected_pid)
                    && gate.destination.keyboard_allowed
                    && gate.destination.pointer_allowed
                    && !gate.focused_window_matches_normal_cg
                    && !gate.pointer_window_matches_normal_cg
                    && !gate.keyboard_allowed
                    && !gate.pointer_allowed
                    && !gate.button_allowed
                    && !gate.vertical_scroll_allowed
                    && !gate.protected_destination
                    && !gate.allowed
            });
        if !refused {
            return Err("Global destination gate did not refuse ambiguous window correlation");
        }
    } else if expected_outcome == ExpectedProbeOutcome::PermissionLossCleanup {
        let cleaned = evidence
            .target
            .as_ref()
            .and_then(|target| target.focus.as_ref())
            .and_then(|focus| focus.posting.as_ref())
            .is_some_and(|posting| {
                posting.down_post_issued
                    && posting.release_post_issued
                    && posting.release_state_observed_up
                    && posting.permission_cleanup.as_ref().is_some_and(|cleanup| {
                        let ordered = cleanup
                            .down_observed_at_unix_ms
                            .zip(cleanup.permission_lost_at_unix_ms)
                            .zip(cleanup.release_posted_at_unix_ms)
                            .zip(cleanup.release_state_observed_up_at_unix_ms)
                            .is_some_and(|(((down, lost), released), up)| {
                                down < lost && lost <= released && released <= up
                            });
                        cleanup.signal_handlers_registered
                            && cleanup.down_state_observed_held
                            && cleanup.permission_loss_observed
                            && !cleanup.timeout_cleanup
                            && !cleanup.emergency_cancelled
                            && !cleanup.termination_cancelled
                            && cleanup.error.is_none()
                            && ordered
                    })
            });
        if !cleaned {
            return Err("permission loss did not trigger verified held-key cleanup");
        }
    } else if expected_outcome == ExpectedProbeOutcome::TerminationCleanup {
        let cleaned = evidence
            .target
            .as_ref()
            .and_then(|target| target.focus.as_ref())
            .and_then(|focus| focus.posting.as_ref())
            .is_some_and(|posting| {
                posting.down_post_issued
                    && posting.release_post_issued
                    && posting.release_state_observed_up
                    && posting.permission_cleanup.as_ref().is_some_and(|cleanup| {
                        let ordered = cleanup
                            .down_observed_at_unix_ms
                            .zip(cleanup.termination_requested_at_unix_ms)
                            .zip(cleanup.release_posted_at_unix_ms)
                            .zip(cleanup.release_state_observed_up_at_unix_ms)
                            .is_some_and(|(((down, terminated), released), up)| {
                                down < terminated && terminated <= released && released <= up
                            });
                        cleanup.signal_handlers_registered
                            && cleanup.down_state_observed_held
                            && cleanup.termination_cancelled
                            && !cleanup.emergency_cancelled
                            && !cleanup.permission_loss_observed
                            && !cleanup.permission_restored_for_retry
                            && ordered
                    })
            });
        if !cleaned {
            return Err("catchable termination signal did not trigger verified held-key cleanup");
        }
    } else if expected_outcome == ExpectedProbeOutcome::RecordingEmergencyRefusal {
        let expected_refusal = evidence
            .target
            .as_ref()
            .and_then(|target| target.focus.as_ref())
            .is_some_and(|focus| {
                focus.status == "recordingRefused"
                    && focus
                        .recording
                        .as_ref()
                        .is_some_and(|recording| recording.emergency_cancelled)
                    && focus.posting.is_none()
                    && focus.pointer_posting.is_none()
            });
        if !expected_refusal {
            return Err("recording emergency probe did not cancel before replay");
        }
    } else if expected_outcome == ExpectedProbeOutcome::PointerOwnershipRefusal {
        let expected_refusal = evidence
            .target
            .as_ref()
            .and_then(|target| target.focus.as_ref())
            .and_then(|focus| focus.pointer_posting.as_ref())
            .is_some_and(|posting| {
                posting.cleanup_status == "pointerOwnershipRefused"
                    && !posting.hit_window_matches
                    && !posting.down_post_issued
                    && !posting.cursor_restore_issued
            });
        if !expected_refusal {
            return Err("foreign pointer overlay was not refused before dispatch");
        }
    } else if expected_outcome == ExpectedProbeOutcome::LifecycleEmergencyCleanup {
        let expected_cleanup = evidence
            .target
            .as_ref()
            .and_then(|target| target.focus.as_ref())
            .and_then(|focus| focus.posting.as_ref())
            .is_some_and(|posting| {
                posting.emergency_input_epoch_unchanged
                    && posting.signal_handlers_registered
                    && !posting.termination_requested_during_dispatch
                    && posting.release_post_issued
                    && posting.release_state_observed_up
                    && posting.lifecycle_cleanup.as_ref().is_some_and(|lifecycle| {
                        lifecycle.emergency_cancelled
                            && lifecycle.signal_handlers_registered
                            && !lifecycle.termination_cancelled
                            && !lifecycle.notification_received
                            && !lifecycle.timeout_cleanup
                    })
            });
        if !expected_cleanup {
            return Err("emergency stop did not release the lifecycle-held key");
        }
    } else if expected_outcome == ExpectedProbeOutcome::FocusChangeRefusal {
        let expected_refusal = evidence
            .target
            .as_ref()
            .and_then(|target| target.focus.as_ref())
            .and_then(|focus| focus.posting.as_ref())
            .is_some_and(|posting| {
                posting.cleanup_status == "finalDispatchRefused" && !posting.down_post_issued
            });
        if !expected_refusal {
            return Err("same-process focused-window change was not refused before dispatch");
        }
    } else if expected_outcome == ExpectedProbeOutcome::SamePidExecRefusal {
        let expected_refusal = evidence
            .target
            .as_ref()
            .and_then(|target| target.focus.as_ref())
            .and_then(|focus| focus.posting.as_ref())
            .is_some_and(|posting| {
                posting.cleanup_status == "samePidExecRefused"
                    && posting.process_event_monitor_registered
                    && posting.same_pid_exec_observed
                    && !posting.pending_down_reserved
                    && !posting.down_post_issued
                    && !posting.release_post_issued
            });
        if !expected_refusal {
            return Err("same-PID same-binary exec was not observed and refused before dispatch");
        }
    } else if expected_outcome == ExpectedProbeOutcome::ProcessRelaunchRefusal {
        let expected_refusal = evidence
            .target
            .as_ref()
            .and_then(|target| target.focus.as_ref())
            .and_then(|focus| focus.posting.as_ref())
            .is_some_and(|posting| {
                posting.cleanup_status == "targetExitRefused"
                    && posting.process_event_monitor_registered
                    && !posting.same_pid_exec_observed
                    && !posting.pending_down_reserved
                    && !posting.down_post_issued
                    && !posting.release_post_issued
            });
        if !expected_refusal {
            return Err("target exit was not observed and refused before signed relaunch");
        }
    } else if expected_outcome == ExpectedProbeOutcome::WindowRecreationRefusal {
        let expected_refusal = evidence
            .target
            .as_ref()
            .and_then(|target| target.focus.as_ref())
            .and_then(|focus| focus.posting.as_ref())
            .is_some_and(|posting| {
                posting.cleanup_status == "finalDispatchRefused"
                    && !posting.pending_down_reserved
                    && !posting.down_post_issued
                    && !posting.release_post_issued
            });
        if !expected_refusal {
            return Err("same-title/same-frame window recreation was not refused before dispatch");
        }
    } else if post_probe != PostProbeKind::None && !posting_probe_succeeded(evidence, post_probe) {
        return Err("live posting probe did not complete with observable down/up state");
    }
    if emergency_probe
        && !(evidence.emergency_hotkey.pressed_received == Some(true)
            && evidence.emergency_hotkey.released_received == Some(true)
            && evidence.emergency_hotkey.load_satisfied == Some(true))
    {
        return Err("emergency hotkey callback probe did not observe press and release");
    }
    if protected_probe
        && !evidence
            .target
            .as_ref()
            .and_then(|target| target.focus.as_ref())
            .is_some_and(|focus| {
                focus.status == "protectedDestinationRefused"
                    && focus
                        .destination_gate
                        .as_ref()
                        .is_some_and(|gate| gate.protected_destination && !gate.allowed)
            })
    {
        return Err("protected destination was not explicitly refused");
    }
    if lifecycle_probe && evidence.lifecycle.notification_received != Some(true) {
        return Err("expected workspace lifecycle notification was not observed");
    }

    Ok(())
}

fn global_gate_matches_expected_target(
    evidence: &EvidenceEnvelope,
    gate: &GlobalDestinationGateEvidence,
) -> bool {
    let expected_window_id = env::var(TARGET_WINDOW_ID_ENV)
        .ok()
        .and_then(|value| value.parse::<i64>().ok());
    evidence.target.as_ref().is_some_and(|target| {
        target.complete_identity
            && target.identity_matches_expected
            && target.requested_pid == gate.expected_pid
            && expected_window_id == Some(gate.expected_window_id)
    })
}

fn global_ambiguity_fixture_matches(
    evidence: &EvidenceEnvelope,
    gate: &GlobalDestinationGateEvidence,
) -> bool {
    evidence.target.as_ref().is_some_and(|target| {
        target.ambiguity_bounds_match == Some(true)
            && target.accessibility.correlations.iter().any(|correlation| {
                correlation.cg_window_id == gate.expected_window_id
                    && correlation.outcome == "ambiguous"
                    && correlation.candidate_ax_indexes.len() > 1
            })
    })
}

fn require_opt_in() -> HarnessResult<()> {
    if env::var(OPT_IN_ENV).as_deref() != Ok("1") {
        return Err(format!(
            "set {OPT_IN_ENV}=1 to acknowledge that this is an opt-in live-desktop harness"
        )
        .into());
    }
    Ok(())
}

fn require_post_opt_in() -> HarnessResult<()> {
    if env::var(POST_OPT_IN_ENV).as_deref() != Ok("1") {
        return Err(format!("set {POST_OPT_IN_ENV}=1 to opt in to the live posting probe").into());
    }
    if env::var_os("CI").is_some() || env::var_os("GITHUB_ACTIONS").is_some() {
        return Err("the live posting probe refuses to run in hosted or declared CI".into());
    }
    Ok(())
}

fn require_post_target_context() -> HarnessResult<()> {
    for name in [
        TARGET_PID_ENV,
        TARGET_BINARY_ENV,
        TARGET_SHA256_ENV,
        TARGET_LAUNCH_DATE_ENV,
        TARGET_WINDOW_ID_ENV,
        EXPECTED_DISPLAY_TOPOLOGY_ENV,
    ] {
        if env::var_os(name).is_none() {
            return Err(format!("live posting probe requires {name}").into());
        }
    }
    Ok(())
}

fn require_global_target_context() -> HarnessResult<()> {
    for name in [
        TARGET_PID_ENV,
        TARGET_BINARY_ENV,
        TARGET_SHA256_ENV,
        TARGET_LAUNCH_DATE_ENV,
        TARGET_WINDOW_ID_ENV,
    ] {
        if env::var_os(name).is_none() {
            return Err(format!("Global destination probe requires {name}").into());
        }
    }
    Ok(())
}

fn posting_probe_succeeded(evidence: &EvidenceEnvelope, probe: PostProbeKind) -> bool {
    let Some(focus) = evidence
        .target
        .as_ref()
        .and_then(|target| target.focus.as_ref())
    else {
        return false;
    };
    focus.status == "postedAndReleased"
        && match probe {
            PostProbeKind::None => false,
            PostProbeKind::Key => focus.posting.as_ref().is_some_and(|posting| {
                posting.emergency_input_epoch_unchanged
                    && posting.signal_handlers_registered
                    && !posting.termination_requested_during_dispatch
            }),
            PostProbeKind::Pointer => focus.pointer_posting.as_ref().is_some_and(|posting| {
                posting.emergency_input_epoch_unchanged
                    && posting.signal_handlers_registered
                    && !posting.termination_requested_during_dispatch
            }),
            PostProbeKind::Scroll => focus.scroll_posting.as_ref().is_some_and(|posting| {
                posting.emergency_input_epoch_unchanged
                    && posting.hit_window_matches
                    && posting.cursor_move_observed
                    && posting.scroll_post_issued
                    && posting.cursor_restore_observed
            }),
            PostProbeKind::RecordedKey => {
                focus
                    .recording
                    .as_ref()
                    .is_some_and(|recording| recording.up_received)
                    && focus.posting.as_ref().is_some_and(|posting| {
                        posting.emergency_input_epoch_unchanged
                            && posting.signal_handlers_registered
                            && !posting.termination_requested_during_dispatch
                    })
            }
            PostProbeKind::LifecycleHeldKey => focus.posting.as_ref().is_some_and(|posting| {
                posting.emergency_input_epoch_unchanged
                    && posting.signal_handlers_registered
                    && !posting.termination_requested_during_dispatch
                    && posting.release_post_issued
                    && posting.release_state_observed_up
                    && posting.lifecycle_cleanup.as_ref().is_some_and(|lifecycle| {
                        lifecycle.signal_handlers_registered
                            && !lifecycle.termination_cancelled
                            && lifecycle.notification_received
                            && !lifecycle.timeout_cleanup
                    })
            }),
            PostProbeKind::PermissionHeldKey => focus.posting.as_ref().is_some_and(|posting| {
                posting.release_post_issued
                    && posting.release_state_observed_up
                    && posting.permission_cleanup.as_ref().is_some_and(|cleanup| {
                        cleanup.signal_handlers_registered
                            && cleanup.down_state_observed_held
                            && cleanup.permission_loss_observed
                            && !cleanup.timeout_cleanup
                            && !cleanup.emergency_cancelled
                            && !cleanup.termination_cancelled
                    })
            }),
            PostProbeKind::TerminationHeldKey => focus.posting.as_ref().is_some_and(|posting| {
                posting.release_post_issued
                    && posting.release_state_observed_up
                    && posting.permission_cleanup.as_ref().is_some_and(|cleanup| {
                        cleanup.signal_handlers_registered
                            && cleanup.down_state_observed_held
                            && cleanup.termination_cancelled
                            && !cleanup.emergency_cancelled
                            && !cleanup.permission_loss_observed
                            && !cleanup.permission_restored_for_retry
                    })
            }),
        }
}

fn collect_evidence(
    prompt_requested: bool,
    post_probe: PostProbeKind,
    emergency_probe: bool,
    protected_probe: bool,
    lifecycle_probe: bool,
    global_gate_probe: bool,
) -> HarnessResult<EvidenceEnvelope> {
    // Own this monitor at the evidence-envelope level so registration precedes
    // window enumeration, which itself performs live target identity checks.
    let process_event_monitor = if post_probe == PostProbeKind::None {
        None
    } else {
        let requested_pid = env::var(TARGET_PID_ENV)?.parse::<i32>()?;
        if requested_pid <= 0 {
            return Err("target PID must be positive".into());
        }
        Some(ProcessEventMonitor::register(requested_pid)?)
    };
    let prompt_return_values = prompt_requested.then(request_permissions);
    let executable = env::current_exe()?;
    let (signed, signature_check) = codesign_verify(&executable);
    let designated_requirement = codesign_requirement(&executable)?;
    let executable_sha256 = sha256_file(&executable)?;

    let current_app = NSRunningApplication::currentApplication();
    let bundle_id = current_app
        .bundleIdentifier()
        .or_else(|| NSBundle::mainBundle().bundleIdentifier())
        .map(|value| value.to_string());

    let displays = display_evidence()?;
    let display_topology = display_topology_evidence(&displays)?;
    let windows = window_evidence();
    let session = session_evidence();
    let permissions = PermissionEvidence {
        input_listening: CGPreflightListenEventAccess(),
        event_posting: CGPreflightPostEventAccess(),
        accessibility: unsafe { AXIsProcessTrusted() },
        prompt_requested,
        prompt_return_values,
    };
    let (emergency_registration, mut emergency_hotkey) = begin_emergency_hotkey(emergency_probe);
    let emergency_input_epoch = emergency_registration
        .as_ref()
        .map(|registration| registration.input_epoch_at_registration);
    let lifecycle = lifecycle_evidence(lifecycle_probe);
    let target_result = target_process_evidence(
        &windows,
        post_probe,
        display_topology.matches_expected == Some(true),
        protected_probe,
        emergency_input_epoch,
        global_gate_probe,
        process_event_monitor.as_ref(),
    );
    finish_emergency_hotkey(
        emergency_registration,
        emergency_probe,
        &mut emergency_hotkey,
    );
    let target = target_result?;
    let global_destination_gate = if global_gate_probe {
        let target = target
            .as_ref()
            .ok_or("Global destination probe requires target evidence")?;
        let window_id = env::var(TARGET_WINDOW_ID_ENV)?.parse::<i64>()?;
        Some(global_destination_gate(target.requested_pid, window_id))
    } else {
        None
    };

    Ok(EvidenceEnvelope {
        schema_version: 1,
        kind: if prompt_requested {
            "permissionRequestReturned"
        } else if post_probe == PostProbeKind::Key {
            "postKeyProbe"
        } else if post_probe == PostProbeKind::Pointer {
            "postPointerProbe"
        } else if post_probe == PostProbeKind::Scroll {
            "postScrollProbe"
        } else if post_probe == PostProbeKind::RecordedKey {
            "recordReplayProbe"
        } else if post_probe == PostProbeKind::LifecycleHeldKey {
            "lifecycleCleanupProbe"
        } else if post_probe == PostProbeKind::PermissionHeldKey {
            "permissionCleanupProbe"
        } else if post_probe == PostProbeKind::TerminationHeldKey {
            "terminationCleanupProbe"
        } else if emergency_probe {
            "emergencyCallbackProbe"
        } else if protected_probe {
            "protectedDestinationRefusal"
        } else if lifecycle_probe {
            "lifecycleNotificationProbe"
        } else if global_gate_probe {
            "globalDestinationGateProbe"
        } else {
            "preflight"
        },
        captured_at_unix_ms: SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis(),
        harness_validation: HarnessValidationEvidence {
            passed: false,
            error: Some("harness validation was not evaluated"),
        },
        harness: HarnessIdentity {
            executable: executable.display().to_string(),
            executable_sha256,
            process_id: std::process::id(),
            bundle_id,
            signed,
            signature_check,
            designated_requirement,
        },
        host: host_evidence(),
        session,
        permissions,
        emergency_hotkey,
        lifecycle,
        display_topology,
        displays,
        windows,
        target,
        global_destination_gate,
    })
}

fn begin_emergency_hotkey(
    callback_probe_requested: bool,
) -> (Option<EmergencyHotkeyRegistration>, EmergencyHotkeyEvidence) {
    let mut evidence = EmergencyHotkeyEvidence {
        canonical_identity: "Ctrl+Alt+Esc",
        platform_display: "Control+Option+Escape",
        runtime: "global-hotkey 0.8.0 (Carbon RegisterEventHotKey)",
        register_succeeded: false,
        registered_at_unix_ms: None,
        unregister_succeeded: false,
        unregistered_at_unix_ms: None,
        callback_probe_requested,
        pressed_received: callback_probe_requested.then_some(false),
        released_received: callback_probe_requested.then_some(false),
        required_key_down_events: None,
        key_down_events_during_probe: None,
        load_satisfied: None,
        inferred_callback_latency_ms: None,
        wait_elapsed_ms: None,
        error: None,
    };
    if let Some(mtm) = MainThreadMarker::new() {
        let application = NSApplication::sharedApplication(mtm);
        if callback_probe_requested {
            application.finishLaunching();
        }
    }
    let input_epoch_at_registration = combined_session_key_down_epoch();
    let manager = match GlobalHotKeyManager::new() {
        Ok(manager) => manager,
        Err(error) => {
            evidence.error = Some(format!("runtime initialization failed: {error}"));
            return (None, evidence);
        }
    };
    let hotkey = HotKey::new(Some(Modifiers::CONTROL | Modifiers::ALT), Code::Escape);
    if let Err(error) = manager.register(hotkey) {
        evidence.error = Some(format!("emergency registration failed: {error}"));
        return (None, evidence);
    }
    evidence.register_succeeded = true;
    evidence.registered_at_unix_ms = Some(unix_time_ms_now());
    while GlobalHotKeyEvent::receiver().try_recv().is_ok() {}
    (
        Some(EmergencyHotkeyRegistration {
            manager,
            hotkey,
            input_epoch_at_registration,
        }),
        evidence,
    )
}

fn finish_emergency_hotkey(
    registration: Option<EmergencyHotkeyRegistration>,
    callback_probe_requested: bool,
    evidence: &mut EmergencyHotkeyEvidence,
) {
    let Some(registration) = registration else {
        return;
    };
    if callback_probe_requested {
        run_emergency_callback_probe(registration.hotkey, evidence);
    }
    match registration.manager.unregister(registration.hotkey) {
        Ok(()) => {
            evidence.unregister_succeeded = true;
            evidence.unregistered_at_unix_ms = Some(unix_time_ms_now());
        }
        Err(error) => evidence.error = Some(format!("emergency unregister failed: {error}")),
    }
}

fn run_emergency_callback_probe(hotkey: HotKey, evidence: &mut EmergencyHotkeyEvidence) {
    while GlobalHotKeyEvent::receiver().try_recv().is_ok() {}
    let timeout_seconds = env::var("AMC_MACOS_PHASE0_EMERGENCY_TIMEOUT_SECONDS")
        .ok()
        .and_then(|value| value.parse::<u64>().ok())
        .filter(|value| (1..=60).contains(value))
        .unwrap_or(15);
    let required_key_down_events = env::var("AMC_MACOS_PHASE0_EMERGENCY_MIN_KEY_DOWNS")
        .ok()
        .and_then(|value| value.parse::<u32>().ok())
        .filter(|value| (1..=10_000).contains(value))
        .unwrap_or(1);
    evidence.required_key_down_events = Some(required_key_down_events);
    let started = Instant::now();
    let deadline = started + Duration::from_secs(timeout_seconds);
    let counter_before = CGEventSource::counter_for_event_type(
        CGEventSourceStateID::CombinedSessionState,
        CGEventType::KeyDown,
    );
    while Instant::now() < deadline {
        pump_application_event_queue();
        CFRunLoop::run_in_mode(unsafe { kCFRunLoopDefaultMode }, 0.005, true);
        while let Ok(event) = GlobalHotKeyEvent::receiver().try_recv() {
            if event.id != hotkey.id() {
                continue;
            }
            match event.state {
                HotKeyState::Pressed => {
                    evidence.pressed_received = Some(true);
                    evidence.inferred_callback_latency_ms = Some(
                        CGEventSource::seconds_since_last_event_type(
                            CGEventSourceStateID::CombinedSessionState,
                            CGEventType::KeyDown,
                        ) * 1000.0,
                    );
                }
                HotKeyState::Released => evidence.released_received = Some(true),
            }
        }
        if evidence.pressed_received == Some(true) && evidence.released_received == Some(true) {
            break;
        }
    }
    let counter_after = CGEventSource::counter_for_event_type(
        CGEventSourceStateID::CombinedSessionState,
        CGEventType::KeyDown,
    );
    let key_down_events = counter_after.wrapping_sub(counter_before);
    evidence.key_down_events_during_probe = Some(key_down_events);
    evidence.load_satisfied = Some(key_down_events >= required_key_down_events);
    evidence.wait_elapsed_ms = Some(started.elapsed().as_millis());
    if evidence.pressed_received != Some(true) || evidence.released_received != Some(true) {
        evidence.error = Some(format!(
            "emergency callback was not fully observed within {timeout_seconds} seconds"
        ));
    } else if evidence.load_satisfied != Some(true) {
        evidence.error = Some(format!(
            "emergency callback arrived, but only {key_down_events} of {required_key_down_events} required key-down events were observed"
        ));
    }
}

fn pump_application_event_queue() {
    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    let application = NSApplication::sharedApplication(mtm);
    let expiration = NSDate::dateWithTimeIntervalSinceNow(0.005);
    if let Some(event) = application.nextEventMatchingMask_untilDate_inMode_dequeue(
        NSEventMask::Any,
        Some(&expiration),
        unsafe { NSDefaultRunLoopMode },
        true,
    ) {
        application.sendEvent(&event);
    }
}

fn take_emergency_stop_request() -> bool {
    pump_application_event_queue();
    let mut pressed = false;
    while let Ok(event) = GlobalHotKeyEvent::receiver().try_recv() {
        if event.state == HotKeyState::Pressed {
            pressed = true;
        }
    }
    pressed
}

fn take_queued_emergency_stop_request() -> bool {
    let mut pressed = false;
    while let Ok(event) = GlobalHotKeyEvent::receiver().try_recv() {
        if event.state == HotKeyState::Pressed {
            pressed = true;
        }
    }
    pressed
}

fn combined_session_key_down_epoch() -> u32 {
    CGEventSource::counter_for_event_type(
        CGEventSourceStateID::CombinedSessionState,
        CGEventType::KeyDown,
    )
}

fn lifecycle_evidence(probe_requested: bool) -> LifecycleEvidence {
    let mut evidence = LifecycleEvidence {
        probe_requested,
        expected_notification: None,
        observer_installed: false,
        notification_received: probe_requested.then_some(false),
        received_at_unix_ms: None,
        wait_elapsed_ms: None,
        error: None,
    };
    if !probe_requested {
        return evidence;
    }

    let expected = env::var(LIFECYCLE_EVENT_ENV).unwrap_or_else(|_| "screens-sleep".to_owned());
    let notification = match lifecycle_notification(&expected) {
        Ok(notification) => notification,
        Err(error) => {
            evidence.error = Some(format!("{LIFECYCLE_EVENT_ENV} {error}"));
            return evidence;
        }
    };
    evidence.expected_notification = Some(expected);

    let state = Arc::new(Mutex::new(LifecycleCallbackState::default()));
    let callback_state = state.clone();
    let block = RcBlock::new(move |_notification: NonNull<NSNotification>| {
        let mut state = callback_state
            .lock()
            .expect("lifecycle callback state mutex was poisoned");
        state.notification_received = true;
        state.received_at_unix_ms = Some(unix_time_ms_now());
    });
    let workspace = NSWorkspace::sharedWorkspace();
    let center = workspace.notificationCenter();
    // SAFETY: The name is an AppKit workspace notification, no object filter or
    // operation queue is supplied, and the block remains alive until the
    // observer is removed below.
    let observer = unsafe {
        center.addObserverForName_object_queue_usingBlock(Some(notification), None, None, &block)
    };
    evidence.observer_installed = true;

    let timeout_seconds = env::var("AMC_MACOS_PHASE0_LIFECYCLE_TIMEOUT_SECONDS")
        .ok()
        .and_then(|value| value.parse::<u64>().ok())
        .filter(|value| (1..=300).contains(value))
        .unwrap_or(30);
    let started = Instant::now();
    let deadline = started + Duration::from_secs(timeout_seconds);
    while Instant::now() < deadline {
        pump_application_event_queue();
        CFRunLoop::run_in_mode(unsafe { kCFRunLoopDefaultMode }, 0.01, true);
        if state
            .lock()
            .expect("lifecycle callback state mutex was poisoned")
            .notification_received
        {
            break;
        }
    }
    // SAFETY: ProtocolObject is repr(C) over AnyObject. This is the exact token
    // returned by this notification center and it is removed once.
    let observer_object = unsafe {
        NonNull::from(&*observer)
            .cast::<objc2::runtime::AnyObject>()
            .as_ref()
    };
    // SAFETY: `observer_object` is the live observer token returned above.
    unsafe { center.removeObserver(observer_object) };

    let state = state
        .lock()
        .expect("lifecycle callback state mutex was poisoned");
    evidence.notification_received = Some(state.notification_received);
    evidence.received_at_unix_ms = state.received_at_unix_ms;
    evidence.wait_elapsed_ms = Some(started.elapsed().as_millis());
    if !state.notification_received {
        evidence.error = Some(format!(
            "expected workspace notification was not observed within {timeout_seconds} seconds"
        ));
    }
    evidence
}

fn lifecycle_notification(expected: &str) -> Result<&'static NSNotificationName, &'static str> {
    match expected {
        // SAFETY: These are immutable AppKit notification-name constants.
        "session-resign" => Ok(unsafe { NSWorkspaceSessionDidResignActiveNotification }),
        // SAFETY: These are immutable AppKit notification-name constants.
        "will-sleep" => Ok(unsafe { NSWorkspaceWillSleepNotification }),
        // SAFETY: These are immutable AppKit notification-name constants.
        "screens-sleep" => Ok(unsafe { NSWorkspaceScreensDidSleepNotification }),
        // SAFETY: These are immutable AppKit notification-name constants.
        "will-power-off" => Ok(unsafe { NSWorkspaceWillPowerOffNotification }),
        _ => Err("must be session-resign, will-sleep, screens-sleep, or will-power-off"),
    }
}

fn target_process_evidence(
    windows: &[WindowEvidence],
    post_probe: PostProbeKind,
    display_topology_matches: bool,
    protected_probe: bool,
    emergency_input_epoch: Option<u32>,
    global_gate_probe: bool,
    process_event_monitor: Option<&ProcessEventMonitor>,
) -> HarnessResult<Option<TargetProcessEvidence>> {
    let Some(raw_pid) = env::var_os(TARGET_PID_ENV) else {
        return Ok(None);
    };
    let requested_pid: i32 = raw_pid
        .to_str()
        .ok_or("target PID is not valid UTF-8")?
        .parse()?;
    if requested_pid <= 0 {
        return Err("target PID must be positive".into());
    }
    let expected_executable_path = env::var_os(TARGET_BINARY_ENV)
        .map(PathBuf::from)
        .map(fs::canonicalize)
        .transpose()?
        .map(|path| path.display().to_string());
    let expected_launch_date_unix_seconds = env::var_os(TARGET_LAUNCH_DATE_ENV)
        .and_then(|value| value.to_str().map(str::to_owned))
        .map(|value| value.parse::<f64>())
        .transpose()?;
    let expected_executable_sha256 = env::var(TARGET_SHA256_ENV).ok();
    let (executable_signed, signature_check, designated_requirement) =
        if let Some(path) = expected_executable_path.as_deref().map(Path::new) {
            let (signed, check) = codesign_verify(path);
            (Some(signed), Some(check), Some(codesign_requirement(path)?))
        } else {
            (None, None, None)
        };
    let application = NSRunningApplication::runningApplicationWithProcessIdentifier(requested_pid);
    let observed_pid = application.as_ref().map(|app| app.processIdentifier());
    let bundle_id = application
        .as_ref()
        .and_then(|app| app.bundleIdentifier())
        .map(|value| value.to_string());
    let executable_path = application
        .as_ref()
        .and_then(|app| app.executableURL())
        .and_then(|url| url.path())
        .map(|value| PathBuf::from(value.to_string()))
        .and_then(|path| fs::canonicalize(path).ok())
        .map(|path| path.display().to_string());
    let observed_executable_sha256 = executable_path
        .as_deref()
        .map(Path::new)
        .map(sha256_file)
        .transpose()?;
    let launch_date_unix_seconds = application
        .as_ref()
        .and_then(|app| app.launchDate())
        .map(|date| date.timeIntervalSince1970());
    let complete_identity = observed_pid == Some(requested_pid)
        && bundle_id.is_some()
        && executable_path.is_some()
        && observed_executable_sha256.is_some()
        && launch_date_unix_seconds.is_some();
    let identity_matches_expected = process_identity_matches(&ProcessIdentityCandidate {
        requested_pid,
        observed_pid,
        bundle_id: bundle_id.as_deref(),
        executable_path: executable_path.as_deref(),
        launch_date_unix_seconds,
        expected_executable_path: expected_executable_path.as_deref(),
        expected_launch_date_unix_seconds,
        observed_executable_sha256: observed_executable_sha256.as_deref(),
        expected_executable_sha256: expected_executable_sha256.as_deref(),
    });
    let mut cg_window_ids = windows
        .iter()
        .filter(|window| window.owner_pid == Some(i64::from(requested_pid)))
        .filter_map(|window| window.window_id)
        .collect::<Vec<_>>();
    cg_window_ids.sort_unstable();
    let ambiguity_window_id = optional_positive_i64_env(TARGET_AMBIGUITY_WINDOW_ID_ENV)?;
    let ambiguity_peer_window_id = optional_positive_i64_env(TARGET_AMBIGUITY_PEER_WINDOW_ID_ENV)?;
    let ambiguity_bounds_match = ambiguity_window_id
        .zip(ambiguity_peer_window_id)
        .map(|(window_id, peer_id)| window_bounds_match(windows, window_id, peer_id));

    let accessibility =
        target_accessibility_evidence(requested_pid, identity_matches_expected, windows);
    let focus = if global_gate_probe {
        None
    } else {
        target_focus_evidence(
            requested_pid,
            application.as_deref(),
            identity_matches_expected,
            windows,
            TargetFocusOptions {
                post_probe,
                display_topology_matches,
                protected_probe,
                emergency_input_epoch,
            },
            process_event_monitor,
        )?
    };

    Ok(Some(TargetProcessEvidence {
        requested_pid,
        observed_pid,
        bundle_id,
        executable_path,
        launch_date_unix_seconds,
        expected_bundle_id: TARGET_BUNDLE_ID,
        expected_executable_path,
        expected_executable_sha256,
        observed_executable_sha256,
        executable_signed,
        signature_check,
        designated_requirement,
        expected_launch_date_unix_seconds,
        complete_identity,
        identity_matches_expected,
        ambiguity_window_id,
        ambiguity_peer_window_id,
        ambiguity_bounds_match,
        cg_window_ids,
        accessibility,
        focus,
    }))
}

fn process_identity_matches(identity: &ProcessIdentityCandidate<'_>) -> bool {
    const LAUNCH_DATE_TOLERANCE_SECONDS: f64 = 0.000_001;
    let launch_date_matches = identity
        .launch_date_unix_seconds
        .zip(identity.expected_launch_date_unix_seconds)
        .is_some_and(|(actual, expected)| {
            actual.is_finite()
                && expected.is_finite()
                && (actual - expected).abs() <= LAUNCH_DATE_TOLERANCE_SECONDS
        });
    identity.observed_pid == Some(identity.requested_pid)
        && identity.bundle_id == Some(TARGET_BUNDLE_ID)
        && identity.executable_path.is_some()
        && identity.executable_path == identity.expected_executable_path
        && identity.observed_executable_sha256.is_some()
        && identity.observed_executable_sha256 == identity.expected_executable_sha256
        && launch_date_matches
}

fn target_focus_evidence(
    target_pid: i32,
    application: Option<&NSRunningApplication>,
    identity_matches_expected: bool,
    _cg_windows: &[WindowEvidence],
    options: TargetFocusOptions,
    process_event_monitor: Option<&ProcessEventMonitor>,
) -> HarnessResult<Option<TargetFocusEvidence>> {
    let TargetFocusOptions {
        post_probe,
        display_topology_matches,
        protected_probe,
        emergency_input_epoch,
    } = options;
    let Some(raw_window_id) = env::var_os(TARGET_WINDOW_ID_ENV) else {
        return Ok(None);
    };
    let requested_window_id = raw_window_id
        .to_str()
        .ok_or("target window ID is not valid UTF-8")?
        .parse::<i64>()?;
    let mut evidence = TargetFocusEvidence {
        requested_window_id,
        status: "refused",
        candidate_ax_indexes: Vec::new(),
        raise_ax_error: None,
        activation_request_accepted: None,
        verification_attempts: 0,
        application_frontmost: None,
        focused_window_matches: None,
        recording: None,
        posting: None,
        pointer_posting: None,
        scroll_posting: None,
        destination_gate: None,
        error: None,
    };
    if requested_window_id <= 0 {
        evidence.error = Some("target window ID must be positive".to_owned());
        return Ok(Some(evidence));
    }
    if !identity_matches_expected {
        evidence.status = "identityRefused";
        evidence.error = Some("target process identity was incomplete or changed".to_owned());
        return Ok(Some(evidence));
    }
    if post_probe != PostProbeKind::None && emergency_input_epoch.is_none() {
        evidence.status = "emergencyUnavailable";
        evidence.error = Some("emergency hotkey was not registered before native work".to_owned());
        return Ok(Some(evidence));
    }
    let Some(application) = application else {
        evidence.status = "identityRefused";
        evidence.error = Some("target application disappeared before focus".to_owned());
        return Ok(Some(evidence));
    };
    if !unsafe { AXIsProcessTrusted() } {
        evidence.status = "notGranted";
        return Ok(Some(evidence));
    }
    evidence.activation_request_accepted =
        Some(application.activateWithOptions(NSApplicationActivationOptions::empty()));
    let mut correlated_elements = None;
    for attempt in 1..=50 {
        evidence.verification_attempts = attempt;
        if take_emergency_stop_request() {
            evidence.status = "emergencyCancelled";
            evidence.error = Some("emergency stop arrived during target activation".to_owned());
            return Ok(Some(evidence));
        }
        if application.processIdentifier() != target_pid || application.isTerminated() {
            evidence.status = "identityRefused";
            evidence.error = Some("target application disappeared during activation".to_owned());
            return Ok(Some(evidence));
        }
        let current_windows = window_evidence();
        let cg_bounds = current_windows
            .iter()
            .find(|window| {
                window.window_id == Some(requested_window_id)
                    && window.owner_pid == Some(i64::from(target_pid))
                    && window.layer == Some(0)
                    && window.on_screen == Some(true)
            })
            .and_then(|window| window.bounds.as_ref());
        if let Some(cg_bounds) = cg_bounds {
            match ax_target_elements(target_pid) {
                Ok(elements) => {
                    let ax_windows = elements
                        .iter()
                        .enumerate()
                        .map(|(index, element)| ax_window_evidence(index, element, target_pid))
                        .collect::<Vec<_>>();
                    let candidates = ax_windows
                        .iter()
                        .filter(|candidate| is_eligible_ax_window(candidate, target_pid))
                        .filter(|candidate| {
                            candidate
                                .frame
                                .as_ref()
                                .is_some_and(|frame| rects_match(frame, cg_bounds))
                        })
                        .map(|candidate| candidate.index)
                        .collect::<Vec<_>>();
                    if !candidates.is_empty() {
                        evidence.candidate_ax_indexes = candidates;
                        correlated_elements = Some(elements);
                        break;
                    }
                }
                Err(error) => {
                    evidence.status = "axError";
                    evidence.error = Some(error);
                    return Ok(Some(evidence));
                }
            }
        }
        thread::sleep(Duration::from_millis(10));
    }
    let Some(elements) = correlated_elements else {
        evidence.status = "correlationNone";
        return Ok(Some(evidence));
    };
    if evidence.candidate_ax_indexes.len() != 1 {
        evidence.status = "correlationAmbiguous";
        return Ok(Some(evidence));
    }

    let selected = &elements[evidence.candidate_ax_indexes[0]];
    if let Err(error) = revalidate_focus_target(
        target_pid,
        requested_window_id,
        selected,
        application,
        process_event_monitor,
    ) {
        evidence.status = "revalidationRefused";
        evidence.error = Some(error);
        return Ok(Some(evidence));
    }
    let raise = CFString::from_str("AXRaise");
    let raise_error = unsafe { selected.perform_action(&raise) };
    evidence.raise_ax_error = Some(raise_error.0);
    if raise_error != AXError::Success {
        evidence.status = "raiseRefused";
        return Ok(Some(evidence));
    }
    evidence.activation_request_accepted = Some(
        evidence.activation_request_accepted == Some(true)
            && application.activateWithOptions(NSApplicationActivationOptions::empty()),
    );

    let ax_application = unsafe { AXUIElement::new_application(target_pid) };
    for attempt in 1..=50 {
        evidence.verification_attempts = attempt;
        if take_emergency_stop_request() {
            evidence.status = "emergencyCancelled";
            evidence.error = Some("emergency stop arrived during focus verification".to_owned());
            return Ok(Some(evidence));
        }
        if let Err(error) = revalidate_focus_target(
            target_pid,
            requested_window_id,
            selected,
            application,
            process_event_monitor,
        ) {
            evidence.status = "revalidationRefused";
            evidence.error = Some(error);
            return Ok(Some(evidence));
        }
        let frontmost = application.isActive();
        let focused_matches = ax_copy_attribute(&ax_application, "AXFocusedWindow")
            .ok()
            .and_then(|value| value.downcast::<AXUIElement>().ok())
            .is_some_and(|focused| {
                let focused_type: &CFType = &focused;
                let selected_type: &CFType = selected;
                focused_type == selected_type
            });
        evidence.application_frontmost = Some(frontmost);
        evidence.focused_window_matches = Some(focused_matches);
        if frontmost && focused_matches {
            if let Err(error) = revalidate_focus_target(
                target_pid,
                requested_window_id,
                selected,
                application,
                process_event_monitor,
            ) {
                evidence.status = "revalidationRefused";
                evidence.error = Some(error);
                return Ok(Some(evidence));
            }
            if protected_probe {
                let destination_gate = protected_destination_gate(target_pid, None);
                let refused = destination_gate.protected_destination && !destination_gate.allowed;
                evidence.destination_gate = Some(destination_gate);
                evidence.status = if refused {
                    "protectedDestinationRefused"
                } else {
                    "protectedDestinationAccepted"
                };
                return Ok(Some(evidence));
            }
            if post_probe != PostProbeKind::None {
                if take_emergency_stop_request() {
                    evidence.status = "emergencyCancelled";
                    evidence.error =
                        Some("emergency stop arrived before native dispatch".to_owned());
                    return Ok(Some(evidence));
                }
                if !display_topology_matches {
                    evidence.status = "topologyRefused";
                    evidence.error = Some(
                        "posting requires a current topology matching an explicit saved identity"
                            .to_owned(),
                    );
                    return Ok(Some(evidence));
                }
                let dispatch_context = SelectedDispatchContext {
                    target_pid,
                    requested_window_id,
                    selected,
                    application,
                    process_event_monitor: process_event_monitor
                        .expect("posting monitor registered before identity observation"),
                };
                let cleanup_verified = match post_probe {
                    PostProbeKind::None => unreachable!(),
                    PostProbeKind::Key => {
                        let posting = post_key_down_up_probe(
                            dispatch_context,
                            105,
                            emergency_input_epoch.expect("emergency registration checked above"),
                            HeldKeyMode::Immediate,
                        );
                        let verified = posting.down_post_issued
                            && posting.release_post_issued
                            && posting.release_state_observed_up;
                        evidence.posting = Some(posting);
                        verified
                    }
                    PostProbeKind::Pointer => {
                        let posting = post_pointer_down_up_probe(
                            dispatch_context,
                            emergency_input_epoch.expect("emergency registration checked above"),
                        );
                        let verified = posting.hit_window_matches
                            && posting.down_post_issued
                            && posting.release_post_issued
                            && posting.release_state_observed_up;
                        evidence.pointer_posting = Some(posting);
                        verified
                    }
                    PostProbeKind::Scroll => {
                        let posting = post_vertical_scroll_probe(
                            dispatch_context,
                            emergency_input_epoch.expect("emergency registration checked above"),
                        );
                        let verified = posting.hit_window_matches
                            && posting.cursor_move_observed
                            && posting.scroll_post_issued
                            && posting.cursor_restore_observed;
                        evidence.scroll_posting = Some(posting);
                        verified
                    }
                    PostProbeKind::RecordedKey => {
                        let recording = record_key_pair_probe();
                        let captured_key_code = (recording.up_received
                            && !recording.emergency_cancelled)
                            .then_some(recording.captured_key_code)
                            .flatten();
                        evidence.recording = Some(recording);
                        let Some(key_code) = captured_key_code else {
                            evidence.status = "recordingRefused";
                            return Ok(Some(evidence));
                        };
                        // Recording necessarily changes the key-down counter.
                        // Start the dispatch epoch before the posting helper's
                        // final event pump so queued input during that boundary
                        // is still detected.
                        let recorded_dispatch_epoch = combined_session_key_down_epoch();
                        let posting = post_key_down_up_probe(
                            dispatch_context,
                            key_code,
                            recorded_dispatch_epoch,
                            HeldKeyMode::Immediate,
                        );
                        let verified = posting.down_post_issued
                            && posting.release_post_issued
                            && posting.release_state_observed_up;
                        evidence.posting = Some(posting);
                        verified
                    }
                    PostProbeKind::LifecycleHeldKey => {
                        let posting = post_key_down_up_probe(
                            dispatch_context,
                            105,
                            emergency_input_epoch.expect("emergency registration checked above"),
                            HeldKeyMode::Lifecycle,
                        );
                        let verified = posting.down_post_issued
                            && posting.release_post_issued
                            && posting.release_state_observed_up;
                        evidence.posting = Some(posting);
                        verified
                    }
                    PostProbeKind::PermissionHeldKey => {
                        let posting = post_key_down_up_probe(
                            dispatch_context,
                            105,
                            emergency_input_epoch.expect("emergency registration checked above"),
                            HeldKeyMode::PermissionLoss,
                        );
                        let verified = posting.down_post_issued
                            && posting.release_post_issued
                            && posting.release_state_observed_up;
                        evidence.posting = Some(posting);
                        verified
                    }
                    PostProbeKind::TerminationHeldKey => {
                        let posting = post_key_down_up_probe(
                            dispatch_context,
                            105,
                            emergency_input_epoch.expect("emergency registration checked above"),
                            HeldKeyMode::PermissionLoss,
                        );
                        let verified = posting.down_post_issued
                            && posting.release_post_issued
                            && posting.release_state_observed_up;
                        evidence.posting = Some(posting);
                        verified
                    }
                };
                let down_may_have_been_issued = evidence
                    .posting
                    .as_ref()
                    .is_some_and(|posting| posting.down_post_issued)
                    || evidence
                        .pointer_posting
                        .as_ref()
                        .is_some_and(|posting| posting.down_post_issued);
                evidence.status = if cleanup_verified {
                    "postedAndReleased"
                } else if down_may_have_been_issued {
                    "releaseUnverified"
                } else {
                    "dispatchRefused"
                };
                return Ok(Some(evidence));
            }
            evidence.status = "verified";
            return Ok(Some(evidence));
        }
        thread::sleep(Duration::from_millis(10));
    }
    evidence.status = "focusRefused";
    Ok(Some(evidence))
}

fn post_key_down_up_probe(
    context: SelectedDispatchContext<'_>,
    probe_key_code: u16,
    emergency_input_epoch: u32,
    held_key_mode: HeldKeyMode,
) -> PostingEvidence {
    const PROBE_MARKER: i64 = 0x414D_4350_4830;
    let SelectedDispatchContext {
        target_pid,
        requested_window_id,
        selected,
        application,
        process_event_monitor,
    } = context;
    let mut evidence = PostingEvidence {
        key_code: probe_key_code,
        source_state: "privateEventSource; combinedSessionReleaseObservation",
        emergency_registered_during_dispatch: true,
        emergency_input_epoch_unchanged: false,
        signal_handlers_registered: false,
        termination_requested_during_dispatch: false,
        session_gate_passed: false,
        permission_gate_passed: false,
        destination_gate_passed: false,
        process_event_monitor_registered: false,
        same_pid_exec_observed: false,
        pending_down_reserved: false,
        down_post_issued: false,
        release_post_issued: false,
        release_state_observed_up: false,
        release_observation_attempts: 0,
        cleanup_status: "notStarted",
        lifecycle_cleanup: None,
        permission_cleanup: None,
        error: None,
    };
    if !CGPreflightPostEventAccess() {
        evidence.cleanup_status = "postingPermissionNotGranted";
        return evidence;
    }
    evidence.process_event_monitor_registered = true;
    if let Err(error) = revalidate_focus_target(
        target_pid,
        requested_window_id,
        selected,
        application,
        Some(process_event_monitor),
    ) {
        evidence.cleanup_status = "preDispatchRefused";
        evidence.error = Some(error);
        return evidence;
    }
    if let Err(error) = revalidate_display_topology() {
        evidence.cleanup_status = "topologyChanged";
        evidence.error = Some(error);
        return evidence;
    }
    let Some(source) = CGEventSource::new(CGEventSourceStateID::Private) else {
        evidence.cleanup_status = "sourceCreationFailed";
        return evidence;
    };
    let Some(down) = CGEvent::new_keyboard_event(Some(&source), probe_key_code, true) else {
        evidence.cleanup_status = "downCreationFailed";
        return evidence;
    };
    let Some(release) = CGEvent::new_keyboard_event(Some(&source), probe_key_code, false) else {
        evidence.cleanup_status = "releaseCreationFailed";
        return evidence;
    };
    CGEvent::set_integer_value_field(Some(&down), CGEventField::EventSourceUserData, PROBE_MARKER);
    CGEvent::set_integer_value_field(
        Some(&release),
        CGEventField::EventSourceUserData,
        PROBE_MARKER,
    );

    if let Err(error) = revalidate_selected_dispatch_session() {
        evidence.cleanup_status = "sessionRefused";
        evidence.error = Some(error);
        return evidence;
    }
    evidence.session_gate_passed = true;
    if let Err(error) = revalidate_focus_target(
        target_pid,
        requested_window_id,
        selected,
        application,
        Some(process_event_monitor),
    )
    .and_then(|()| revalidate_display_topology())
    .and_then(|()| revalidate_keyboard_destination(target_pid))
    {
        evidence.cleanup_status = "destinationRefused";
        evidence.error = Some(error);
        return evidence;
    }
    if let Err(error) = trigger_focus_switch_fixture() {
        evidence.cleanup_status = "focusSwitchFixtureFailed";
        evidence.error = Some(error);
        return evidence;
    }
    if let Err(error) = trigger_window_recreation_fixture() {
        evidence.cleanup_status = "windowRecreationFixtureFailed";
        evidence.error = Some(error);
        return evidence;
    }
    match trigger_process_relaunch_fixture(process_event_monitor) {
        Ok(Some(ProcessIdentityEvent::Exit)) => {
            evidence.cleanup_status = "targetExitRefused";
            evidence.error = Some("target exited before signed relaunch dispatch".to_owned());
            return evidence;
        }
        Ok(Some(ProcessIdentityEvent::Exec)) => {
            evidence.same_pid_exec_observed = true;
            evidence.cleanup_status = "unexpectedExecDuringRelaunch";
            evidence.error = Some("target executed a new image instead of exiting".to_owned());
            return evidence;
        }
        Ok(None) => {}
        Err(error) => {
            evidence.cleanup_status = "processRelaunchFixtureFailed";
            evidence.error = Some(error);
            return evidence;
        }
    }
    match trigger_same_pid_exec_fixture(process_event_monitor) {
        Ok(Some(ProcessIdentityEvent::Exec)) => {
            evidence.same_pid_exec_observed = true;
            evidence.cleanup_status = "samePidExecRefused";
            return evidence;
        }
        Ok(Some(ProcessIdentityEvent::Exit)) => {
            evidence.cleanup_status = "targetExitRefused";
            evidence.error = Some("target exited before final dispatch".to_owned());
            return evidence;
        }
        Ok(None) => {}
        Err(error) => {
            evidence.cleanup_status = "processEventMonitorFailed";
            evidence.error = Some(error);
            return evidence;
        }
    }
    if take_emergency_stop_request() {
        evidence.cleanup_status = "emergencyCancelledBeforeDown";
        return evidence;
    }
    if let Err(error) = revalidate_selected_dispatch_session()
        .and_then(|()| {
            revalidate_focus_target(
                target_pid,
                requested_window_id,
                selected,
                application,
                Some(process_event_monitor),
            )
        })
        .and_then(|()| revalidate_display_topology())
        .and_then(|()| revalidate_keyboard_destination(target_pid))
        .and_then(|()| revalidate_dispatch_permissions())
    {
        evidence.cleanup_status = "finalDispatchRefused";
        evidence.error = Some(error);
        return evidence;
    }
    evidence.destination_gate_passed = true;
    evidence.permission_gate_passed = true;

    if held_key_mode == HeldKeyMode::Lifecycle {
        return post_key_held_until_lifecycle(
            evidence,
            &down,
            &release,
            emergency_input_epoch,
            process_event_monitor,
        );
    }
    if held_key_mode == HeldKeyMode::PermissionLoss {
        return post_key_held_until_permission_loss(
            evidence,
            &down,
            &release,
            emergency_input_epoch,
            process_event_monitor,
        );
    }

    // Install ordinary-termination cleanup before the final emergency drain.
    // Registration can fail, so it cannot occur after the last dispatch gate.
    let termination_guard = match ImmediateReleaseSignalGuard::register() {
        Ok(guard) => guard,
        Err(error) => {
            evidence.cleanup_status = "signalRegistrationFailed";
            evidence.error = Some(error);
            return evidence;
        }
    };
    evidence.signal_handlers_registered = true;
    match process_event_monitor.wait_for_identity_change(Duration::ZERO) {
        Ok(Some(ProcessIdentityEvent::Exec)) => {
            evidence.same_pid_exec_observed = true;
            evidence.cleanup_status = "samePidExecRefusedAtDispatchBoundary";
            return evidence;
        }
        Ok(Some(ProcessIdentityEvent::Exit)) => {
            evidence.cleanup_status = "targetExitRefusedAtDispatchBoundary";
            return evidence;
        }
        Ok(None) => {}
        Err(error) => {
            evidence.cleanup_status = "processEventMonitorFailedAtDispatchBoundary";
            evidence.error = Some(error);
            return evidence;
        }
    }
    // Nothing fallible or event-pumping may run between this final channel-only
    // boundary and reserving/posting the down.
    if combined_session_key_down_epoch() != emergency_input_epoch
        || take_queued_emergency_stop_request()
    {
        evidence.cleanup_status = "emergencyCancelledAtDispatchBoundary";
        return evidence;
    }
    evidence.emergency_input_epoch_unchanged = true;
    if termination_guard.requested() {
        evidence.termination_requested_during_dispatch = true;
        evidence.cleanup_status = "terminationCancelledAtDispatchBoundary";
        return evidence;
    }
    evidence.pending_down_reserved = true;
    CGEvent::post(CGEventTapLocation::SessionEventTap, Some(&down));
    evidence.down_post_issued = true;

    // Cleanup deliberately has no target, focus, topology, or permission gate.
    // Once a down may have been issued, the matching release is immediate and
    // unconditional. No state query or other fallible operation may intervene.
    CGEvent::post(CGEventTapLocation::SessionEventTap, Some(&release));
    evidence.release_post_issued = true;
    for attempt in 1..=50 {
        evidence.release_observation_attempts = attempt;
        if !CGEventSource::key_state(CGEventSourceStateID::CombinedSessionState, probe_key_code) {
            evidence.release_state_observed_up = true;
            break;
        }
        thread::sleep(Duration::from_millis(10));
    }
    // CGEvent::post has no delivery result. If observation still reports the
    // key down, make another unconditional release attempt and verify again.
    if !evidence.release_state_observed_up {
        CGEvent::post(CGEventTapLocation::SessionEventTap, Some(&release));
        for attempt in 51..=100 {
            evidence.release_observation_attempts = attempt;
            if !CGEventSource::key_state(CGEventSourceStateID::CombinedSessionState, probe_key_code)
            {
                evidence.release_state_observed_up = true;
                break;
            }
            thread::sleep(Duration::from_millis(10));
        }
    }
    if !evidence.release_state_observed_up {
        eprintln!(
            "CRITICAL: key release is unverified; retaining the live cleanup owner and retrying until combined-session key-up is observed"
        );
        loop {
            CGEvent::post(CGEventTapLocation::SessionEventTap, Some(&release));
            evidence.release_observation_attempts =
                evidence.release_observation_attempts.saturating_add(1);
            if !CGEventSource::key_state(CGEventSourceStateID::CombinedSessionState, probe_key_code)
            {
                evidence.release_state_observed_up = true;
                break;
            }
            thread::sleep(Duration::from_millis(100));
        }
    }
    evidence.termination_requested_during_dispatch = termination_guard.finish();
    evidence.cleanup_status = match (
        evidence.release_state_observed_up,
        evidence.termination_requested_during_dispatch,
        evidence.release_observation_attempts > 50,
    ) {
        (true, true, true) => "terminationReleaseObservedUpAfterRetry",
        (true, true, false) => "terminationReleaseObservedUp",
        (true, false, true) => "releaseObservedUpAfterRetry",
        (true, false, false) => "releaseObservedUp",
        (false, _, _) => "releaseStateUnverified",
    };
    evidence
}

fn post_key_held_until_lifecycle(
    mut evidence: PostingEvidence,
    down: &CFRetained<CGEvent>,
    release: &CFRetained<CGEvent>,
    emergency_input_epoch: u32,
    process_event_monitor: &ProcessEventMonitor,
) -> PostingEvidence {
    let expected = env::var(LIFECYCLE_EVENT_ENV).unwrap_or_else(|_| "screens-sleep".to_owned());
    let notification = match lifecycle_notification(&expected) {
        Ok(notification) => notification,
        Err(error) => {
            evidence.cleanup_status = "lifecycleConfigurationRefused";
            evidence.error = Some(format!("{LIFECYCLE_EVENT_ENV} {error}"));
            return evidence;
        }
    };
    let state = Arc::new(Mutex::new(LifecycleCallbackState::default()));
    let callback_state = state.clone();
    let callback_release = release.clone();
    let block = RcBlock::new(move |_notification: NonNull<NSNotification>| {
        let received_at = unix_time_ms_now();
        let mut state = callback_state
            .lock()
            .expect("lifecycle callback state mutex was poisoned");
        state.notification_received = true;
        state.received_at_unix_ms = Some(received_at);
        issue_lifecycle_release(&mut state, &callback_release);
    });
    let workspace = NSWorkspace::sharedWorkspace();
    let center = workspace.notificationCenter();
    let observer = unsafe {
        center.addObserverForName_object_queue_usingBlock(Some(notification), None, None, &block)
    };

    let termination_guard = match ImmediateReleaseSignalGuard::register() {
        Ok(guard) => guard,
        Err(error) => {
            let observer_object = unsafe {
                NonNull::from(&*observer)
                    .cast::<objc2::runtime::AnyObject>()
                    .as_ref()
            };
            unsafe { center.removeObserver(observer_object) };
            evidence.cleanup_status = "signalRegistrationFailed";
            evidence.error = Some(error);
            return evidence;
        }
    };
    evidence.signal_handlers_registered = true;

    if let Err(error) = revalidate_process_event_monitor(process_event_monitor) {
        evidence.cleanup_status = "processIdentityRefusedAtLifecycleDispatchBoundary";
        evidence.error = Some(error);
        let observer_object = unsafe {
            NonNull::from(&*observer)
                .cast::<objc2::runtime::AnyObject>()
                .as_ref()
        };
        unsafe { center.removeObserver(observer_object) };
        return evidence;
    }

    // Lifecycle setup is intentionally complete before this last boundary.
    // Refuse and remove the live observer if any key-down or queued emergency
    // arrived since registration; nothing fallible or event-pumping follows.
    if combined_session_key_down_epoch() != emergency_input_epoch
        || take_queued_emergency_stop_request()
    {
        evidence.emergency_input_epoch_unchanged = false;
        evidence.cleanup_status = "emergencyCancelledAtLifecycleDispatchBoundary";
        let observer_object = unsafe {
            NonNull::from(&*observer)
                .cast::<objc2::runtime::AnyObject>()
                .as_ref()
        };
        unsafe { center.removeObserver(observer_object) };
        return evidence;
    }
    evidence.emergency_input_epoch_unchanged = true;
    if termination_guard.requested() {
        evidence.termination_requested_during_dispatch = termination_guard.finish();
        evidence.cleanup_status = "terminationCancelledAtLifecycleDispatchBoundary";
        let observer_object = unsafe {
            NonNull::from(&*observer)
                .cast::<objc2::runtime::AnyObject>()
                .as_ref()
        };
        unsafe { center.removeObserver(observer_object) };
        return evidence;
    }

    evidence.pending_down_reserved = true;
    CGEvent::post(CGEventTapLocation::SessionEventTap, Some(down));
    evidence.down_post_issued = true;
    {
        let mut state = state
            .lock()
            .expect("lifecycle callback state mutex was poisoned");
        state.down_post_issued = true;
        // A notification may have arrived after observer installation but before
        // down dispatch. In that case release now, never before the down.
        if state.notification_received {
            issue_lifecycle_release(&mut state, release);
        }
    }

    let timeout_seconds = env::var("AMC_MACOS_PHASE0_LIFECYCLE_TIMEOUT_SECONDS")
        .ok()
        .and_then(|value| value.parse::<u64>().ok())
        .filter(|value| (1..=300).contains(value))
        .unwrap_or(60);
    let deadline = Instant::now() + Duration::from_secs(timeout_seconds);
    while Instant::now() < deadline {
        if termination_guard.requested() {
            let mut state = state
                .lock()
                .expect("lifecycle callback state mutex was poisoned");
            state.termination_cancelled = true;
            state.termination_requested_at_unix_ms = Some(unix_time_ms_now());
            issue_lifecycle_release(&mut state, release);
            break;
        }
        if take_emergency_stop_request() {
            let mut state = state
                .lock()
                .expect("lifecycle callback state mutex was poisoned");
            state.emergency_cancelled = true;
            issue_lifecycle_release(&mut state, release);
            break;
        }
        CFRunLoop::run_in_mode(unsafe { kCFRunLoopDefaultMode }, 0.01, true);
        if state
            .lock()
            .expect("lifecycle callback state mutex was poisoned")
            .release_post_issued
        {
            break;
        }
    }

    let mut timeout_cleanup = false;
    {
        let mut state = state
            .lock()
            .expect("lifecycle callback state mutex was poisoned");
        if termination_guard.requested() && !state.termination_cancelled {
            state.termination_cancelled = true;
            state.termination_requested_at_unix_ms = Some(unix_time_ms_now());
        }
        if !state.release_post_issued {
            issue_lifecycle_release(&mut state, release);
            timeout_cleanup = !state.termination_cancelled && !state.emergency_cancelled;
        }
    }
    // SAFETY: ProtocolObject is repr(C) over AnyObject. This is the exact token
    // returned by this notification center and it is removed once.
    let observer_object = unsafe {
        NonNull::from(&*observer)
            .cast::<objc2::runtime::AnyObject>()
            .as_ref()
    };
    unsafe { center.removeObserver(observer_object) };

    let (
        notification_received,
        received_at_unix_ms,
        release_post_issued,
        release_posted_at_unix_ms,
        emergency_cancelled,
        mut termination_cancelled,
        mut termination_requested_at_unix_ms,
    ) = {
        let state = state
            .lock()
            .expect("lifecycle callback state mutex was poisoned");
        (
            state.notification_received,
            state.received_at_unix_ms,
            state.release_post_issued,
            state.release_posted_at_unix_ms,
            state.emergency_cancelled,
            state.termination_cancelled,
            state.termination_requested_at_unix_ms,
        )
    };
    evidence.release_post_issued = release_post_issued;
    let release_latency_ms = received_at_unix_ms
        .zip(release_posted_at_unix_ms)
        .map(|(received, posted)| (posted.saturating_sub(received)) as f64);

    for attempt in 1..=50 {
        evidence.release_observation_attempts = attempt;
        if !CGEventSource::key_state(
            CGEventSourceStateID::CombinedSessionState,
            evidence.key_code,
        ) {
            evidence.release_state_observed_up = true;
            break;
        }
        thread::sleep(Duration::from_millis(10));
    }
    // A failed observation gets one more unconditional release attempt. Cleanup
    // never depends on the target, focus, topology, or current permission state.
    if !evidence.release_state_observed_up {
        CGEvent::post(CGEventTapLocation::SessionEventTap, Some(release));
        for attempt in 51..=100 {
            evidence.release_observation_attempts = attempt;
            if !CGEventSource::key_state(
                CGEventSourceStateID::CombinedSessionState,
                evidence.key_code,
            ) {
                evidence.release_state_observed_up = true;
                break;
            }
            thread::sleep(Duration::from_millis(10));
        }
    }

    if termination_guard.finish() && !termination_cancelled {
        termination_cancelled = true;
        termination_requested_at_unix_ms = Some(unix_time_ms_now());
    }
    evidence.termination_requested_during_dispatch = termination_cancelled;
    evidence.cleanup_status = match (
        evidence.release_state_observed_up,
        termination_cancelled,
        emergency_cancelled,
        timeout_cleanup,
        evidence.release_observation_attempts > 50,
    ) {
        (false, _, _, _, _) => "lifecycleReleaseStateUnverified",
        (true, true, _, _, true) => "lifecycleTerminationReleaseRetryObservedUp",
        (true, true, _, _, false) => "lifecycleTerminationReleaseObservedUp",
        (true, false, true, _, true) => "lifecycleEmergencyReleaseRetryObservedUp",
        (true, false, true, _, false) => "lifecycleEmergencyReleaseObservedUp",
        (true, false, false, true, _) => "lifecycleTimeoutReleaseObservedUp",
        (true, false, false, false, true) => "lifecycleReleaseRetryObservedUp",
        (true, false, false, false, false) => "lifecycleReleaseObservedUp",
    };
    evidence.lifecycle_cleanup = Some(LifecycleCleanupEvidence {
        expected_notification: expected,
        observer_installed: true,
        notification_received,
        received_at_unix_ms,
        release_posted_at_unix_ms,
        release_latency_ms,
        timeout_cleanup,
        emergency_cancelled,
        signal_handlers_registered: true,
        termination_cancelled,
        termination_requested_at_unix_ms,
        error: if termination_cancelled {
            Some("lifecycle hold was cancelled by an INT, TERM, or HUP signal".to_owned())
        } else if emergency_cancelled {
            Some("lifecycle hold was cancelled by emergency stop".to_owned())
        } else if timeout_cleanup {
            Some(format!(
                "expected workspace notification was not observed within {timeout_seconds} seconds"
            ))
        } else if !evidence.release_state_observed_up {
            Some("release state remained down after lifecycle cleanup retries".to_owned())
        } else {
            None
        },
    });
    evidence
}

fn issue_lifecycle_release(state: &mut LifecycleCallbackState, release: &CFRetained<CGEvent>) {
    if state.down_post_issued && !state.release_post_issued {
        // Cleanup deliberately ignores target, focus, topology, and current
        // permission state once a synthetic down may have been dispatched.
        CGEvent::post(CGEventTapLocation::SessionEventTap, Some(release));
        state.release_post_issued = true;
        state.release_posted_at_unix_ms = Some(unix_time_ms_now());
    }
}

struct PermissionReleaseRuntime {
    permission_loss_observed: bool,
    permission_lost_at_unix_ms: Option<u128>,
    release_posted_at_unix_ms: Option<u128>,
    release_retry_posted_at_unix_ms: Option<u128>,
    release_state_observed_up_at_unix_ms: Option<u128>,
    permission_restored_for_retry: bool,
    emergency_cancelled: bool,
    termination_cancelled: bool,
    termination_requested_at_unix_ms: Option<u128>,
}

fn recover_permission_release(
    evidence: &mut PostingEvidence,
    release: &CFRetained<CGEvent>,
    termination_requested: &Arc<AtomicBool>,
    runtime: &mut PermissionReleaseRuntime,
) {
    let restore_timeout_seconds = env::var("AMC_MACOS_PHASE0_PERMISSION_RESTORE_TIMEOUT_SECONDS")
        .ok()
        .and_then(|value| value.parse::<u64>().ok())
        .filter(|value| (1..=300).contains(value))
        .unwrap_or(120);
    let restore_deadline = Instant::now() + Duration::from_secs(restore_timeout_seconds);
    let mut waiting_for_restore = false;
    let mut last_retry = Instant::now();
    let mut attempt = 0_u16;

    // Recovery is driven by unresolved held state, not by which cancellation
    // or permission sample won a race. Keep handlers installed and watch for a
    // re-grant whenever a posted down has not yet been proven released.
    while Instant::now() < restore_deadline {
        attempt = attempt.saturating_add(1);
        evidence.release_observation_attempts = attempt;

        if termination_requested.load(Ordering::SeqCst) && !runtime.termination_cancelled {
            runtime.termination_cancelled = true;
            runtime.termination_requested_at_unix_ms = Some(unix_time_ms_now());
            CGEvent::post(CGEventTapLocation::SessionEventTap, Some(release));
            runtime.release_retry_posted_at_unix_ms = Some(unix_time_ms_now());
            last_retry = Instant::now();
        }
        if take_emergency_stop_request() {
            runtime.emergency_cancelled = true;
            CGEvent::post(CGEventTapLocation::SessionEventTap, Some(release));
            runtime.release_retry_posted_at_unix_ms = Some(unix_time_ms_now());
            last_retry = Instant::now();
        }

        if !CGEventSource::key_state(
            CGEventSourceStateID::CombinedSessionState,
            evidence.key_code,
        ) {
            evidence.release_state_observed_up = true;
            runtime.release_state_observed_up_at_unix_ms = Some(unix_time_ms_now());
            return;
        }

        let post_access = CGPreflightPostEventAccess();
        if !post_access {
            waiting_for_restore = true;
            if !runtime.permission_loss_observed {
                runtime.permission_loss_observed = true;
                runtime.permission_lost_at_unix_ms = Some(unix_time_ms_now());
            }
        } else if waiting_for_restore || last_retry.elapsed() >= Duration::from_millis(500) {
            if waiting_for_restore {
                runtime.permission_restored_for_retry = true;
                waiting_for_restore = false;
            }
            CGEvent::post(CGEventTapLocation::SessionEventTap, Some(release));
            runtime.release_retry_posted_at_unix_ms = Some(unix_time_ms_now());
            last_retry = Instant::now();
        }

        let interval = if attempt <= 50 { 0.01 } else { 0.05 };
        CFRunLoop::run_in_mode(unsafe { kCFRunLoopDefaultMode }, interval, true);
    }

    // Preserve one final unconditional attempt before returning unverified.
    CGEvent::post(CGEventTapLocation::SessionEventTap, Some(release));
    runtime.release_retry_posted_at_unix_ms = Some(unix_time_ms_now());
    if !CGEventSource::key_state(
        CGEventSourceStateID::CombinedSessionState,
        evidence.key_code,
    ) {
        evidence.release_state_observed_up = true;
        runtime.release_state_observed_up_at_unix_ms = Some(unix_time_ms_now());
    }
}

fn post_key_held_until_permission_loss(
    mut evidence: PostingEvidence,
    down: &CFRetained<CGEvent>,
    release: &CFRetained<CGEvent>,
    emergency_input_epoch: u32,
    process_event_monitor: &ProcessEventMonitor,
) -> PostingEvidence {
    let termination_requested = Arc::new(AtomicBool::new(false));
    let mut signal_ids = Vec::new();
    for signal in [SIGINT, SIGTERM, SIGHUP] {
        match signal_flag::register(signal, Arc::clone(&termination_requested)) {
            Ok(id) => signal_ids.push(id),
            Err(error) => {
                for id in signal_ids {
                    signal_low_level::unregister(id);
                }
                evidence.cleanup_status = "signalRegistrationFailed";
                evidence.permission_cleanup = Some(PermissionCleanupEvidence {
                    signal_handlers_registered: false,
                    down_state_observed_held: false,
                    down_observed_at_unix_ms: None,
                    permission_loss_observed: false,
                    permission_lost_at_unix_ms: None,
                    release_posted_at_unix_ms: None,
                    release_retry_posted_at_unix_ms: None,
                    release_state_observed_up_at_unix_ms: None,
                    permission_restored_for_retry: false,
                    timeout_cleanup: false,
                    emergency_cancelled: false,
                    termination_cancelled: false,
                    termination_requested_at_unix_ms: None,
                    error: Some(format!(
                        "could not register held-key cleanup signal {signal}: {error}"
                    )),
                });
                return evidence;
            }
        }
    }
    evidence.signal_handlers_registered = true;

    if let Err(error) = revalidate_process_event_monitor(process_event_monitor) {
        evidence.cleanup_status = "processIdentityRefusedAtPermissionDispatchBoundary";
        evidence.error = Some(error.clone());
        evidence.permission_cleanup = Some(PermissionCleanupEvidence {
            signal_handlers_registered: true,
            down_state_observed_held: false,
            down_observed_at_unix_ms: None,
            permission_loss_observed: false,
            permission_lost_at_unix_ms: None,
            release_posted_at_unix_ms: None,
            release_retry_posted_at_unix_ms: None,
            release_state_observed_up_at_unix_ms: None,
            permission_restored_for_retry: false,
            timeout_cleanup: false,
            emergency_cancelled: false,
            termination_cancelled: false,
            termination_requested_at_unix_ms: None,
            error: Some(error),
        });
        for id in signal_ids {
            signal_low_level::unregister(id);
        }
        return evidence;
    }

    if combined_session_key_down_epoch() != emergency_input_epoch
        || take_queued_emergency_stop_request()
    {
        evidence.emergency_input_epoch_unchanged = false;
        evidence.cleanup_status = "emergencyCancelledAtPermissionDispatchBoundary";
        evidence.permission_cleanup = Some(PermissionCleanupEvidence {
            signal_handlers_registered: true,
            down_state_observed_held: false,
            down_observed_at_unix_ms: None,
            permission_loss_observed: false,
            permission_lost_at_unix_ms: None,
            release_posted_at_unix_ms: None,
            release_retry_posted_at_unix_ms: None,
            release_state_observed_up_at_unix_ms: None,
            permission_restored_for_retry: false,
            timeout_cleanup: false,
            emergency_cancelled: true,
            termination_cancelled: false,
            termination_requested_at_unix_ms: None,
            error: Some("held-key permission probe was cancelled before F13-down".to_owned()),
        });
        for id in signal_ids {
            signal_low_level::unregister(id);
        }
        return evidence;
    }
    evidence.emergency_input_epoch_unchanged = true;

    if termination_requested.load(Ordering::SeqCst) {
        let termination_cancelled = termination_requested.load(Ordering::SeqCst);
        evidence.termination_requested_during_dispatch = termination_cancelled;
        evidence.cleanup_status = "terminationCancelledBeforePermissionDown";
        evidence.permission_cleanup = Some(PermissionCleanupEvidence {
            signal_handlers_registered: true,
            down_state_observed_held: false,
            down_observed_at_unix_ms: None,
            permission_loss_observed: false,
            permission_lost_at_unix_ms: None,
            release_posted_at_unix_ms: None,
            release_retry_posted_at_unix_ms: None,
            release_state_observed_up_at_unix_ms: None,
            permission_restored_for_retry: false,
            timeout_cleanup: false,
            emergency_cancelled: false,
            termination_cancelled,
            termination_requested_at_unix_ms: termination_cancelled.then(unix_time_ms_now),
            error: Some("held-key permission probe was cancelled before F13-down".to_owned()),
        });
        for id in signal_ids {
            signal_low_level::unregister(id);
        }
        return evidence;
    }

    evidence.pending_down_reserved = true;
    CGEvent::post(CGEventTapLocation::SessionEventTap, Some(down));
    evidence.down_post_issued = true;

    let mut down_state_observed_held = false;
    let mut down_observed_at_unix_ms = None;
    let mut emergency_cancelled = false;
    let mut termination_cancelled = false;
    let mut termination_requested_at_unix_ms = None;
    for _ in 1..=50 {
        // Reconcile current held state before honoring a pending signal. The
        // disposable target may record asynchronous down delivery immediately
        // before the shell sends a catchable termination signal; that must not erase genuine held-state
        // evidence or bypass the ordinary signal-aware release path.
        if CGEventSource::key_state(
            CGEventSourceStateID::CombinedSessionState,
            evidence.key_code,
        ) {
            down_state_observed_held = true;
            down_observed_at_unix_ms = Some(unix_time_ms_now());
            break;
        }
        if termination_requested.load(Ordering::SeqCst) {
            termination_cancelled = true;
            termination_requested_at_unix_ms = Some(unix_time_ms_now());
            break;
        }
        if take_emergency_stop_request() {
            emergency_cancelled = true;
            break;
        }
        CFRunLoop::run_in_mode(unsafe { kCFRunLoopDefaultMode }, 0.01, true);
    }

    if !down_state_observed_held {
        // A down was posted but could not be proven held. Release immediately;
        // do not wait for a permission transition unless state remains down.
        CGEvent::post(CGEventTapLocation::SessionEventTap, Some(release));
        evidence.release_post_issued = true;
        let mut runtime = PermissionReleaseRuntime {
            permission_loss_observed: false,
            permission_lost_at_unix_ms: None,
            release_posted_at_unix_ms: Some(unix_time_ms_now()),
            release_retry_posted_at_unix_ms: None,
            release_state_observed_up_at_unix_ms: None,
            permission_restored_for_retry: false,
            emergency_cancelled,
            termination_cancelled,
            termination_requested_at_unix_ms,
        };
        recover_permission_release(&mut evidence, release, &termination_requested, &mut runtime);
        evidence.cleanup_status = if evidence.release_state_observed_up {
            "permissionDownUnverifiedReleaseObservedUp"
        } else {
            "permissionDownUnverifiedReleaseStateUnverified"
        };
        evidence.permission_cleanup = Some(PermissionCleanupEvidence {
            signal_handlers_registered: true,
            down_state_observed_held,
            down_observed_at_unix_ms,
            permission_loss_observed: runtime.permission_loss_observed,
            permission_lost_at_unix_ms: runtime.permission_lost_at_unix_ms,
            release_posted_at_unix_ms: runtime.release_posted_at_unix_ms,
            release_retry_posted_at_unix_ms: runtime.release_retry_posted_at_unix_ms,
            release_state_observed_up_at_unix_ms: runtime.release_state_observed_up_at_unix_ms,
            permission_restored_for_retry: runtime.permission_restored_for_retry,
            timeout_cleanup: false,
            emergency_cancelled: runtime.emergency_cancelled,
            termination_cancelled: runtime.termination_cancelled,
            termination_requested_at_unix_ms: runtime.termination_requested_at_unix_ms,
            error: Some("combined-session state never proved F13 held after down post".to_owned()),
        });
        for id in signal_ids {
            signal_low_level::unregister(id);
        }
        return evidence;
    }

    let timeout_seconds = env::var("AMC_MACOS_PHASE0_PERMISSION_LOSS_TIMEOUT_SECONDS")
        .ok()
        .and_then(|value| value.parse::<u64>().ok())
        .filter(|value| (1..=300).contains(value))
        .unwrap_or(60);
    let deadline = Instant::now() + Duration::from_secs(timeout_seconds);
    let mut permission_loss_observed = false;
    let mut permission_lost_at_unix_ms = None;
    while Instant::now() < deadline {
        if termination_requested.load(Ordering::SeqCst) {
            termination_cancelled = true;
            termination_requested_at_unix_ms = Some(unix_time_ms_now());
            break;
        }
        if take_emergency_stop_request() {
            emergency_cancelled = true;
            break;
        }
        if !CGPreflightPostEventAccess() {
            permission_loss_observed = true;
            permission_lost_at_unix_ms = Some(unix_time_ms_now());
            break;
        }
        CFRunLoop::run_in_mode(unsafe { kCFRunLoopDefaultMode }, 0.01, true);
    }

    // Cleanup is unconditional once down may have issued, including after the
    // ordinary posting capability reports revoked.
    CGEvent::post(CGEventTapLocation::SessionEventTap, Some(release));
    evidence.release_post_issued = true;
    let timeout_cleanup =
        !permission_loss_observed && !emergency_cancelled && !termination_cancelled;
    let mut runtime = PermissionReleaseRuntime {
        permission_loss_observed,
        permission_lost_at_unix_ms,
        release_posted_at_unix_ms: Some(unix_time_ms_now()),
        release_retry_posted_at_unix_ms: None,
        release_state_observed_up_at_unix_ms: None,
        permission_restored_for_retry: false,
        emergency_cancelled,
        termination_cancelled,
        termination_requested_at_unix_ms,
    };
    recover_permission_release(&mut evidence, release, &termination_requested, &mut runtime);

    evidence.cleanup_status = if evidence.release_state_observed_up && runtime.termination_cancelled
    {
        "permissionHoldTerminationReleaseObservedUp"
    } else if evidence.release_state_observed_up && runtime.emergency_cancelled {
        "permissionHoldEmergencyReleaseObservedUp"
    } else if evidence.release_state_observed_up && runtime.permission_loss_observed {
        "permissionLossReleaseObservedUp"
    } else if evidence.release_state_observed_up {
        "permissionHoldTimeoutReleaseObservedUp"
    } else {
        "permissionLossReleaseStateUnverified"
    };
    evidence.permission_cleanup = Some(PermissionCleanupEvidence {
        signal_handlers_registered: true,
        down_state_observed_held,
        down_observed_at_unix_ms,
        permission_loss_observed: runtime.permission_loss_observed,
        permission_lost_at_unix_ms: runtime.permission_lost_at_unix_ms,
        release_posted_at_unix_ms: runtime.release_posted_at_unix_ms,
        release_retry_posted_at_unix_ms: runtime.release_retry_posted_at_unix_ms,
        release_state_observed_up_at_unix_ms: runtime.release_state_observed_up_at_unix_ms,
        permission_restored_for_retry: runtime.permission_restored_for_retry,
        timeout_cleanup,
        emergency_cancelled: runtime.emergency_cancelled,
        termination_cancelled: runtime.termination_cancelled,
        termination_requested_at_unix_ms: runtime.termination_requested_at_unix_ms,
        error: if runtime.termination_cancelled {
            Some("permission hold was cancelled by an INT, TERM, or HUP signal".to_owned())
        } else if runtime.emergency_cancelled {
            Some("permission hold was cancelled by emergency stop".to_owned())
        } else if timeout_cleanup {
            Some(format!(
                "Post Event permission loss was not observed within {timeout_seconds} seconds"
            ))
        } else if !evidence.release_state_observed_up {
            Some("release state remained down after permission-loss cleanup retries".to_owned())
        } else {
            None
        },
    });
    for id in signal_ids {
        signal_low_level::unregister(id);
    }
    evidence
}

fn record_key_pair_probe() -> RecordingEvidence {
    let started = Instant::now();
    let mut evidence = RecordingEvidence {
        event_tap_created: false,
        listen_only: true,
        captured_key_code: None,
        captured_flags: None,
        down_received: false,
        up_received: false,
        disabled_by_timeout: false,
        disabled_by_user_input: false,
        emergency_cancelled: false,
        wait_elapsed_ms: 0,
        error: None,
    };
    if !CGPreflightListenEventAccess() {
        evidence.error = Some("Input Monitoring permission is not granted".to_owned());
        return evidence;
    }

    let mut state = Box::new(Mutex::new(RecordingState::default()));
    let user_info = (&mut *state as *mut Mutex<RecordingState>).cast::<c_void>();
    let mask: CGEventMask = (1_u64 << CGEventType::KeyDown.0) | (1_u64 << CGEventType::KeyUp.0);
    let Some(tap) = (unsafe {
        CGEvent::tap_create(
            CGEventTapLocation::SessionEventTap,
            CGEventTapPlacement::HeadInsertEventTap,
            CGEventTapOptions::ListenOnly,
            mask,
            Some(recording_event_tap_callback),
            user_info,
        )
    }) else {
        evidence.error = Some("listen-only session event tap could not be created".to_owned());
        return evidence;
    };
    evidence.event_tap_created = true;
    let Some(source) = CFMachPort::new_run_loop_source(None, Some(&tap), 0) else {
        evidence.error = Some("event tap run-loop source could not be created".to_owned());
        tap.invalidate();
        return evidence;
    };
    let Some(run_loop) = CFRunLoop::current() else {
        evidence.error = Some("current Core Foundation run loop was unavailable".to_owned());
        tap.invalidate();
        return evidence;
    };
    run_loop.add_source(Some(&source), unsafe { kCFRunLoopDefaultMode });
    CGEvent::tap_enable(&tap, true);

    let timeout_seconds = env::var("AMC_MACOS_PHASE0_RECORD_TIMEOUT_SECONDS")
        .ok()
        .and_then(|value| value.parse::<u64>().ok())
        .filter(|value| (1..=60).contains(value))
        .unwrap_or(15);
    let deadline = started + Duration::from_secs(timeout_seconds);
    while Instant::now() < deadline {
        pump_application_event_queue();
        CFRunLoop::run_in_mode(unsafe { kCFRunLoopDefaultMode }, 0.005, true);
        while let Ok(event) = GlobalHotKeyEvent::receiver().try_recv() {
            if event.state == HotKeyState::Pressed {
                if let Ok(mut state) = state.lock() {
                    state.emergency_cancelled = true;
                }
            }
        }
        let complete = state
            .lock()
            .map(|state| state.emergency_cancelled || (state.down.is_some() && state.up_received))
            .unwrap_or(false);
        if complete {
            break;
        }
    }
    run_loop.remove_source(Some(&source), unsafe { kCFRunLoopDefaultMode });
    source.invalidate();
    tap.invalidate();

    match state.lock() {
        Ok(state) => {
            evidence.captured_key_code = state.down.map(|down| down.key_code);
            evidence.captured_flags = state.down.map(|down| down.flags);
            evidence.down_received = state.down.is_some();
            evidence.up_received = state.up_received;
            evidence.disabled_by_timeout = state.disabled_by_timeout;
            evidence.disabled_by_user_input = state.disabled_by_user_input;
            evidence.emergency_cancelled = state.emergency_cancelled;
        }
        Err(error) => evidence.error = Some(format!("recording state was poisoned: {error}")),
    }
    evidence.wait_elapsed_ms = started.elapsed().as_millis();
    if evidence.emergency_cancelled {
        evidence.error = Some("recording was cancelled by emergency stop".to_owned());
    } else if evidence.error.is_none() && !evidence.up_received {
        evidence.error = Some(format!(
            "no complete physical key pair was captured within {timeout_seconds} seconds"
        ));
    }
    evidence
}

unsafe extern "C-unwind" fn recording_event_tap_callback(
    _proxy: CGEventTapProxy,
    event_type: CGEventType,
    event: NonNull<CGEvent>,
    user_info: *mut c_void,
) -> *mut CGEvent {
    let event_ptr = event.as_ptr();
    if user_info.is_null() {
        return event_ptr;
    }
    // SAFETY: record_key_pair_probe keeps the boxed mutex alive until after the
    // tap is removed and invalidated.
    let state = unsafe { &*(user_info.cast::<Mutex<RecordingState>>()) };
    let Ok(mut state) = state.lock() else {
        return event_ptr;
    };
    match event_type {
        CGEventType::TapDisabledByTimeout => state.disabled_by_timeout = true,
        CGEventType::TapDisabledByUserInput => state.disabled_by_user_input = true,
        CGEventType::KeyDown => {
            let marker = CGEvent::integer_value_field(
                Some(unsafe { event.as_ref() }),
                CGEventField::EventSourceUserData,
            );
            let is_repeat = CGEvent::integer_value_field(
                Some(unsafe { event.as_ref() }),
                CGEventField::KeyboardEventAutorepeat,
            ) != 0;
            let key_code = CGEvent::integer_value_field(
                Some(unsafe { event.as_ref() }),
                CGEventField::KeyboardEventKeycode,
            );
            if state.down.is_none()
                && marker != 0x414D_4350_4830
                && !is_repeat
                && (0..=u16::MAX.into()).contains(&key_code)
            {
                state.down = Some(CapturedKeyDown {
                    key_code: key_code as u16,
                    flags: CGEvent::flags(Some(unsafe { event.as_ref() })).bits(),
                });
            }
        }
        CGEventType::KeyUp => {
            let key_code = CGEvent::integer_value_field(
                Some(unsafe { event.as_ref() }),
                CGEventField::KeyboardEventKeycode,
            );
            if state
                .down
                .is_some_and(|down| i64::from(down.key_code) == key_code)
            {
                state.up_received = true;
            }
        }
        _ => {}
    }
    event_ptr
}

fn post_pointer_down_up_probe(
    context: SelectedDispatchContext<'_>,
    emergency_input_epoch: u32,
) -> PointerPostingEvidence {
    const PROBE_MARKER: i64 = 0x414D_4350_4830;
    let SelectedDispatchContext {
        target_pid,
        requested_window_id,
        selected,
        application,
        process_event_monitor,
    } = context;
    let mut evidence = PointerPostingEvidence {
        button: "left",
        source_state: "privateEventSource; combinedSessionReleaseObservation",
        emergency_registered_during_dispatch: true,
        emergency_input_epoch_unchanged: false,
        signal_handlers_registered: false,
        termination_requested_during_dispatch: false,
        session_gate_passed: false,
        permission_gate_passed: false,
        destination_gate_passed: false,
        requested_point: None,
        hit_element_pid: None,
        hit_window_matches: false,
        pending_down_reserved: false,
        down_post_issued: false,
        release_post_issued: false,
        release_state_observed_up: false,
        release_observation_attempts: 0,
        cursor_restore_issued: false,
        cleanup_status: "notStarted",
        error: None,
    };
    let point = match selected_cg_window_center(target_pid, requested_window_id) {
        Ok(point) => point,
        Err(error) => {
            evidence.cleanup_status = "pointCalculationFailed";
            evidence.error = Some(error);
            return evidence;
        }
    };
    evidence.requested_point = Some(PointEvidence {
        x: point.x,
        y: point.y,
    });
    if !CGPreflightPostEventAccess() {
        evidence.cleanup_status = "postingPermissionNotGranted";
        return evidence;
    }
    if let Err(error) = revalidate_focus_target(
        target_pid,
        requested_window_id,
        selected,
        application,
        Some(process_event_monitor),
    )
    .and_then(|()| revalidate_display_topology())
    .and_then(|()| revalidate_action_point(point))
    {
        evidence.cleanup_status = "preDispatchRefused";
        evidence.error = Some(error);
        return evidence;
    }
    let Some(source) = CGEventSource::new(CGEventSourceStateID::Private) else {
        evidence.cleanup_status = "sourceCreationFailed";
        return evidence;
    };
    let Some(current) = CGEvent::new(None) else {
        evidence.cleanup_status = "cursorReadFailed";
        return evidence;
    };
    let original_point = CGEvent::location(Some(&current));
    let Some(down) = CGEvent::new_mouse_event(
        Some(&source),
        CGEventType::LeftMouseDown,
        point,
        CGMouseButton::Left,
    ) else {
        evidence.cleanup_status = "downCreationFailed";
        return evidence;
    };
    let Some(release) = CGEvent::new_mouse_event(
        Some(&source),
        CGEventType::LeftMouseUp,
        point,
        CGMouseButton::Left,
    ) else {
        evidence.cleanup_status = "releaseCreationFailed";
        return evidence;
    };
    let Some(restore) = CGEvent::new_mouse_event(
        Some(&source),
        CGEventType::MouseMoved,
        original_point,
        CGMouseButton::Left,
    ) else {
        evidence.cleanup_status = "restoreCreationFailed";
        return evidence;
    };
    for event in [&down, &release] {
        CGEvent::set_integer_value_field(
            Some(event),
            CGEventField::EventSourceUserData,
            PROBE_MARKER,
        );
    }

    if let Err(error) = revalidate_selected_dispatch_session() {
        evidence.cleanup_status = "sessionRefused";
        evidence.error = Some(error);
        return evidence;
    }
    evidence.session_gate_passed = true;
    if let Err(error) = revalidate_focus_target(
        target_pid,
        requested_window_id,
        selected,
        application,
        Some(process_event_monitor),
    )
    .and_then(|()| revalidate_display_topology())
    .and_then(|()| revalidate_action_point(point))
    {
        evidence.cleanup_status = "preButtonRefused";
        evidence.error = Some(error);
        return evidence;
    }
    match hit_test_selected_window(target_pid, point, selected) {
        Ok((pid, matches)) => {
            evidence.hit_element_pid = Some(pid);
            evidence.hit_window_matches = matches;
        }
        Err(error) => {
            evidence.cleanup_status = "hitTestRefused";
            evidence.error = Some(error);
            return evidence;
        }
    }
    if !evidence.hit_window_matches {
        evidence.cleanup_status = "pointerOwnershipRefused";
        return evidence;
    }
    if take_emergency_stop_request() {
        evidence.cleanup_status = "emergencyCancelledBeforeDown";
        return evidence;
    }
    if let Err(error) = revalidate_selected_dispatch_session()
        .and_then(|()| {
            revalidate_focus_target(
                target_pid,
                requested_window_id,
                selected,
                application,
                Some(process_event_monitor),
            )
        })
        .and_then(|()| revalidate_display_topology())
        .and_then(|()| revalidate_action_point(point))
    {
        evidence.cleanup_status = "finalDispatchRefused";
        evidence.error = Some(error);
        return evidence;
    }
    match hit_test_selected_window(target_pid, point, selected) {
        Ok((pid, true)) => {
            evidence.hit_element_pid = Some(pid);
            evidence.hit_window_matches = true;
        }
        Ok((pid, false)) => {
            evidence.hit_element_pid = Some(pid);
            evidence.hit_window_matches = false;
            evidence.cleanup_status = "pointerOwnershipRefused";
            return evidence;
        }
        Err(error) => {
            evidence.cleanup_status = "hitTestRefused";
            evidence.error = Some(error);
            return evidence;
        }
    }
    if let Err(error) = revalidate_dispatch_permissions() {
        evidence.cleanup_status = "permissionRefused";
        evidence.error = Some(error);
        return evidence;
    }
    evidence.destination_gate_passed = true;
    evidence.permission_gate_passed = true;

    let termination_guard = match ImmediateReleaseSignalGuard::register() {
        Ok(guard) => guard,
        Err(error) => {
            evidence.cleanup_status = "signalRegistrationFailed";
            evidence.error = Some(error);
            return evidence;
        }
    };
    evidence.signal_handlers_registered = true;

    match process_event_monitor.wait_for_identity_change(Duration::ZERO) {
        Ok(Some(ProcessIdentityEvent::Exec)) => {
            evidence.cleanup_status = "samePidExecRefusedAtPointerBoundary";
            return evidence;
        }
        Ok(Some(ProcessIdentityEvent::Exit)) => {
            evidence.cleanup_status = "targetExitRefusedAtPointerBoundary";
            return evidence;
        }
        Ok(None) => {}
        Err(error) => {
            evidence.cleanup_status = "processEventMonitorFailedAtPointerBoundary";
            evidence.error = Some(error);
            return evidence;
        }
    }

    // As with keyboard dispatch, this channel-only drain is the last action
    // before reserving/posting the down and cannot itself move focus or cursor.
    if combined_session_key_down_epoch() != emergency_input_epoch
        || take_queued_emergency_stop_request()
    {
        evidence.cleanup_status = "emergencyCancelledAtDispatchBoundary";
        return evidence;
    }
    evidence.emergency_input_epoch_unchanged = true;
    if termination_guard.requested() {
        evidence.termination_requested_during_dispatch = termination_guard.finish();
        evidence.cleanup_status = "terminationCancelledAtDispatchBoundary";
        return evidence;
    }
    evidence.pending_down_reserved = true;
    CGEvent::post(CGEventTapLocation::SessionEventTap, Some(&down));
    evidence.down_post_issued = true;

    // Cleanup remains immediate and unconditional after a possible down. No
    // observation or other fallible operation may intervene.
    CGEvent::post(CGEventTapLocation::SessionEventTap, Some(&release));
    evidence.release_post_issued = true;
    for attempt in 1..=50 {
        evidence.release_observation_attempts = attempt;
        if !CGEventSource::button_state(
            CGEventSourceStateID::CombinedSessionState,
            CGMouseButton::Left,
        ) {
            evidence.release_state_observed_up = true;
            break;
        }
        thread::sleep(Duration::from_millis(10));
    }
    if !evidence.release_state_observed_up {
        CGEvent::post(CGEventTapLocation::SessionEventTap, Some(&release));
        for attempt in 51..=100 {
            evidence.release_observation_attempts = attempt;
            if !CGEventSource::button_state(
                CGEventSourceStateID::CombinedSessionState,
                CGMouseButton::Left,
            ) {
                evidence.release_state_observed_up = true;
                break;
            }
            thread::sleep(Duration::from_millis(10));
        }
    }
    if !evidence.release_state_observed_up {
        eprintln!(
            "CRITICAL: left-button release is unverified; retaining the live cleanup owner and retrying until combined-session button-up is observed"
        );
        loop {
            CGEvent::post(CGEventTapLocation::SessionEventTap, Some(&release));
            evidence.release_observation_attempts =
                evidence.release_observation_attempts.saturating_add(1);
            if !CGEventSource::button_state(
                CGEventSourceStateID::CombinedSessionState,
                CGMouseButton::Left,
            ) {
                evidence.release_state_observed_up = true;
                break;
            }
            thread::sleep(Duration::from_millis(100));
        }
    }
    evidence.termination_requested_during_dispatch = termination_guard.finish();
    if evidence.release_state_observed_up {
        CGEvent::post(CGEventTapLocation::SessionEventTap, Some(&restore));
        evidence.cursor_restore_issued = true;
        evidence.cleanup_status = if evidence.termination_requested_during_dispatch {
            "terminationReleaseObservedUp"
        } else {
            "releaseObservedUp"
        };
    } else {
        // Moving while the button may still be held could turn cleanup into a
        // drag. Leave the cursor in place and report the critical failure.
        evidence.cleanup_status = "releaseStateUnverified";
    }
    evidence
}

fn post_vertical_scroll_probe(
    context: SelectedDispatchContext<'_>,
    emergency_input_epoch: u32,
) -> ScrollPostingEvidence {
    const PROBE_MARKER: i64 = 0x414D_4350_4830;
    const SCROLL_DELTA: i32 = -3;
    let SelectedDispatchContext {
        target_pid,
        requested_window_id,
        selected,
        application,
        process_event_monitor,
    } = context;
    let mut evidence = ScrollPostingEvidence {
        axis: "vertical",
        units: "line",
        requested_delta: SCROLL_DELTA,
        constructed_delta_axis_1: 0,
        constructed_point_delta_axis_1: 0,
        constructed_is_continuous: 0,
        constructed_scroll_phase: 0,
        constructed_momentum_phase: 0,
        source_state: "privateEventSource; lineScroll; immediateCursorRestore",
        emergency_registered_during_dispatch: true,
        emergency_input_epoch_unchanged: false,
        session_gate_passed: false,
        permission_gate_passed: false,
        destination_gate_passed: false,
        requested_point: None,
        hit_element_pid: None,
        hit_window_matches: false,
        cursor_move_issued: false,
        cursor_move_observed: false,
        observed_point: None,
        scroll_post_issued: false,
        cursor_restore_issued: false,
        cursor_restore_observed: false,
        observed_restored_point: None,
        cleanup_status: "notStarted",
        error: None,
    };
    let point = match selected_cg_window_center(target_pid, requested_window_id) {
        Ok(point) => point,
        Err(error) => {
            evidence.cleanup_status = "pointCalculationFailed";
            evidence.error = Some(error);
            return evidence;
        }
    };
    evidence.requested_point = Some(PointEvidence {
        x: point.x,
        y: point.y,
    });
    if !CGPreflightPostEventAccess() {
        evidence.cleanup_status = "postingPermissionNotGranted";
        return evidence;
    }
    if let Err(error) = revalidate_focus_target(
        target_pid,
        requested_window_id,
        selected,
        application,
        Some(process_event_monitor),
    )
    .and_then(|()| revalidate_display_topology())
    .and_then(|()| revalidate_action_point(point))
    {
        evidence.cleanup_status = "preDispatchRefused";
        evidence.error = Some(error);
        return evidence;
    }
    let Some(source) = CGEventSource::new(CGEventSourceStateID::Private) else {
        evidence.cleanup_status = "sourceCreationFailed";
        return evidence;
    };
    let Some(move_to_point) = CGEvent::new_mouse_event(
        Some(&source),
        CGEventType::MouseMoved,
        point,
        CGMouseButton::Left,
    ) else {
        evidence.cleanup_status = "moveCreationFailed";
        return evidence;
    };
    let Some(scroll) = CGEvent::new_scroll_wheel_event2(
        Some(&source),
        CGScrollEventUnit::Line,
        1,
        SCROLL_DELTA,
        0,
        0,
    ) else {
        evidence.cleanup_status = "scrollCreationFailed";
        return evidence;
    };
    CGEvent::set_location(Some(&scroll), point);
    // Line semantics must remain discrete. Explicitly clear the public
    // continuous and phase fields so the feasibility run can detect whether the
    // window server still transforms the event into smooth/momentum delivery.
    for field in [
        CGEventField::ScrollWheelEventIsContinuous,
        CGEventField::ScrollWheelEventScrollPhase,
        CGEventField::ScrollWheelEventMomentumPhase,
    ] {
        CGEvent::set_integer_value_field(Some(&scroll), field, 0);
    }
    CGEvent::set_integer_value_field(
        Some(&scroll),
        CGEventField::EventSourceUserData,
        PROBE_MARKER,
    );
    evidence.constructed_delta_axis_1 =
        CGEvent::integer_value_field(Some(&scroll), CGEventField::ScrollWheelEventDeltaAxis1);
    evidence.constructed_point_delta_axis_1 =
        CGEvent::integer_value_field(Some(&scroll), CGEventField::ScrollWheelEventPointDeltaAxis1);
    evidence.constructed_is_continuous =
        CGEvent::integer_value_field(Some(&scroll), CGEventField::ScrollWheelEventIsContinuous);
    evidence.constructed_scroll_phase =
        CGEvent::integer_value_field(Some(&scroll), CGEventField::ScrollWheelEventScrollPhase);
    evidence.constructed_momentum_phase =
        CGEvent::integer_value_field(Some(&scroll), CGEventField::ScrollWheelEventMomentumPhase);
    let Some(restore) = CGEvent::new_mouse_event(
        Some(&source),
        CGEventType::MouseMoved,
        CGPoint::new(0.0, 0.0),
        CGMouseButton::Left,
    ) else {
        evidence.cleanup_status = "restoreCreationFailed";
        return evidence;
    };

    if let Err(error) = revalidate_selected_dispatch_session() {
        evidence.cleanup_status = "sessionRefused";
        evidence.error = Some(error);
        return evidence;
    }
    evidence.session_gate_passed = true;
    if let Err(error) = revalidate_focus_target(
        target_pid,
        requested_window_id,
        selected,
        application,
        Some(process_event_monitor),
    )
    .and_then(|()| revalidate_display_topology())
    .and_then(|()| revalidate_action_point(point))
    {
        evidence.cleanup_status = "preScrollRefused";
        evidence.error = Some(error);
        return evidence;
    }
    match hit_test_selected_window(target_pid, point, selected) {
        Ok((pid, matches)) => {
            evidence.hit_element_pid = Some(pid);
            evidence.hit_window_matches = matches;
        }
        Err(error) => {
            evidence.cleanup_status = "hitTestRefused";
            evidence.error = Some(error);
            return evidence;
        }
    }
    if !evidence.hit_window_matches {
        evidence.cleanup_status = "pointerOwnershipRefused";
        return evidence;
    }
    if take_emergency_stop_request() {
        evidence.cleanup_status = "emergencyCancelledBeforeScroll";
        return evidence;
    }
    if let Err(error) = revalidate_selected_dispatch_session()
        .and_then(|()| {
            revalidate_focus_target(
                target_pid,
                requested_window_id,
                selected,
                application,
                Some(process_event_monitor),
            )
        })
        .and_then(|()| revalidate_display_topology())
        .and_then(|()| revalidate_action_point(point))
    {
        evidence.cleanup_status = "finalDispatchRefused";
        evidence.error = Some(error);
        return evidence;
    }
    match hit_test_selected_window(target_pid, point, selected) {
        Ok((pid, true)) => {
            evidence.hit_element_pid = Some(pid);
            evidence.hit_window_matches = true;
        }
        Ok((pid, false)) => {
            evidence.hit_element_pid = Some(pid);
            evidence.hit_window_matches = false;
            evidence.cleanup_status = "pointerOwnershipRefused";
            return evidence;
        }
        Err(error) => {
            evidence.cleanup_status = "hitTestRefused";
            evidence.error = Some(error);
            return evidence;
        }
    }
    if let Err(error) = revalidate_dispatch_permissions() {
        evidence.cleanup_status = "permissionRefused";
        evidence.error = Some(error);
        return evidence;
    }
    let Some(current) = CGEvent::new(None) else {
        evidence.cleanup_status = "cursorReadFailed";
        return evidence;
    };
    let original_point = CGEvent::location(Some(&current));
    CGEvent::set_location(Some(&restore), original_point);
    if combined_session_key_down_epoch() != emergency_input_epoch
        || take_queued_emergency_stop_request()
    {
        evidence.cleanup_status = "emergencyCancelledBeforeCursorMove";
        return evidence;
    }

    CGEvent::post(CGEventTapLocation::SessionEventTap, Some(&move_to_point));
    evidence.cursor_move_issued = true;
    match observe_cursor_point(point) {
        Ok(observed) => {
            evidence.observed_point = Some(PointEvidence {
                x: observed.x,
                y: observed.y,
            });
            evidence.cursor_move_observed = cursor_points_match(observed, point);
        }
        Err(error) => evidence.error = Some(error),
    }
    if !evidence.cursor_move_observed {
        evidence.cleanup_status = "cursorMoveUnverified";
        restore_scroll_cursor(&mut evidence, &restore, point, original_point);
        return evidence;
    }

    if take_emergency_stop_request() {
        evidence.cleanup_status = "emergencyCancelledAfterCursorMove";
        restore_scroll_cursor(&mut evidence, &restore, point, original_point);
        return evidence;
    }
    if let Err(error) = revalidate_selected_dispatch_session()
        .and_then(|()| {
            revalidate_focus_target(
                target_pid,
                requested_window_id,
                selected,
                application,
                Some(process_event_monitor),
            )
        })
        .and_then(|()| revalidate_display_topology())
        .and_then(|()| revalidate_action_point(point))
    {
        evidence.cleanup_status = "postMoveDispatchRefused";
        evidence.error = Some(error);
        restore_scroll_cursor(&mut evidence, &restore, point, original_point);
        return evidence;
    }
    match hit_test_selected_window(target_pid, point, selected) {
        Ok((pid, true)) => {
            evidence.hit_element_pid = Some(pid);
            evidence.hit_window_matches = true;
        }
        Ok((pid, false)) => {
            evidence.hit_element_pid = Some(pid);
            evidence.hit_window_matches = false;
            evidence.cleanup_status = "postMovePointerOwnershipRefused";
            restore_scroll_cursor(&mut evidence, &restore, point, original_point);
            return evidence;
        }
        Err(error) => {
            evidence.cleanup_status = "postMoveHitTestRefused";
            evidence.error = Some(error);
            restore_scroll_cursor(&mut evidence, &restore, point, original_point);
            return evidence;
        }
    }
    if let Err(error) = revalidate_dispatch_permissions() {
        evidence.cleanup_status = "postMovePermissionRefused";
        evidence.error = Some(error);
        restore_scroll_cursor(&mut evidence, &restore, point, original_point);
        return evidence;
    }
    evidence.destination_gate_passed = true;
    evidence.permission_gate_passed = true;

    // Detect physical displacement during the post-move revalidation sequence.
    // If the user moved the pointer, refuse without overwriting their new point.
    let final_point = match current_cursor_point() {
        Ok(point) => point,
        Err(error) => {
            evidence.cleanup_status = "finalCursorReadFailed";
            evidence.error = Some(error);
            restore_scroll_cursor(&mut evidence, &restore, point, original_point);
            return evidence;
        }
    };
    evidence.observed_point = Some(PointEvidence {
        x: final_point.x,
        y: final_point.y,
    });
    if !cursor_points_match(final_point, point) {
        evidence.cursor_move_observed = false;
        evidence.cleanup_status = "cursorDisplacedBeforeScroll";
        return evidence;
    }

    match process_event_monitor.wait_for_identity_change(Duration::ZERO) {
        Ok(Some(ProcessIdentityEvent::Exec)) => {
            evidence.cleanup_status = "samePidExecRefusedAtScrollBoundary";
            restore_scroll_cursor(&mut evidence, &restore, point, original_point);
            return evidence;
        }
        Ok(Some(ProcessIdentityEvent::Exit)) => {
            evidence.cleanup_status = "targetExitRefusedAtScrollBoundary";
            restore_scroll_cursor(&mut evidence, &restore, point, original_point);
            return evidence;
        }
        Ok(None) => {}
        Err(error) => {
            evidence.cleanup_status = "processEventMonitorFailedAtScrollBoundary";
            evidence.error = Some(error);
            restore_scroll_cursor(&mut evidence, &restore, point, original_point);
            return evidence;
        }
    }

    // This channel-only drain is the final operation before the scroll. All
    // focus, topology, permission, point-owner, and pointer-readback checks above
    // occurred after moving to the requested point.
    if combined_session_key_down_epoch() != emergency_input_epoch
        || take_queued_emergency_stop_request()
    {
        evidence.cleanup_status = "emergencyCancelledAtScrollBoundary";
        restore_scroll_cursor(&mut evidence, &restore, point, original_point);
        return evidence;
    }
    evidence.emergency_input_epoch_unchanged = true;

    CGEvent::post(CGEventTapLocation::SessionEventTap, Some(&scroll));
    evidence.scroll_post_issued = true;
    restore_scroll_cursor(&mut evidence, &restore, point, original_point);
    evidence.cleanup_status = if evidence.cursor_restore_observed {
        "scrollPostedAndCursorRestoreObserved"
    } else {
        "scrollPostedCursorRestoreUnverified"
    };
    evidence
}

fn cursor_points_match(left: CGPoint, right: CGPoint) -> bool {
    const CURSOR_TOLERANCE_POINTS: f64 = 0.5;
    (left.x - right.x).abs() <= CURSOR_TOLERANCE_POINTS
        && (left.y - right.y).abs() <= CURSOR_TOLERANCE_POINTS
}

fn current_cursor_point() -> Result<CGPoint, String> {
    CGEvent::new(None)
        .map(|event| CGEvent::location(Some(&event)))
        .ok_or_else(|| "current cursor location could not be read".to_owned())
}

fn observe_cursor_point(expected: CGPoint) -> Result<CGPoint, String> {
    let mut latest = current_cursor_point()?;
    for _ in 1..=50 {
        if cursor_points_match(latest, expected) {
            return Ok(latest);
        }
        thread::sleep(Duration::from_millis(2));
        latest = current_cursor_point()?;
    }
    Ok(latest)
}

fn restore_scroll_cursor(
    evidence: &mut ScrollPostingEvidence,
    restore: &CFRetained<CGEvent>,
    dispatched_point: CGPoint,
    original_point: CGPoint,
) {
    let Ok(current) = current_cursor_point() else {
        return;
    };
    if !cursor_points_match(current, dispatched_point) {
        // Preserve a newer physical pointer position rather than restoring a
        // stale snapshot over user input.
        return;
    }
    CGEvent::post(CGEventTapLocation::SessionEventTap, Some(restore));
    evidence.cursor_restore_issued = true;
    if let Ok(observed) = observe_cursor_point(original_point) {
        evidence.observed_restored_point = Some(PointEvidence {
            x: observed.x,
            y: observed.y,
        });
        evidence.cursor_restore_observed = cursor_points_match(observed, original_point);
    }
}

fn selected_cg_window_center(target_pid: i32, requested_window_id: i64) -> Result<CGPoint, String> {
    let windows = window_evidence();
    let bounds = windows
        .iter()
        .find(|window| {
            window.window_id == Some(requested_window_id)
                && window.owner_pid == Some(i64::from(target_pid))
                && window.layer == Some(0)
                && window.on_screen == Some(true)
        })
        .and_then(|window| window.bounds.as_ref())
        .ok_or_else(|| "selected CG window had no current pointer bounds".to_owned())?;
    Ok(CGPoint::new(
        bounds.x + bounds.width / 2.0,
        bounds.y + bounds.height / 2.0,
    ))
}

fn hit_test_selected_window(
    target_pid: i32,
    point: CGPoint,
    selected: &AXUIElement,
) -> Result<(i32, bool), String> {
    let application = unsafe { AXUIElement::new_system_wide() };
    let mut raw: *const AXUIElement = std::ptr::null();
    let error = unsafe {
        application.copy_element_at_position(
            point.x as f32,
            point.y as f32,
            NonNull::from(&mut raw),
        )
    };
    if error != AXError::Success {
        return Err(format!("AX hit testing failed with AX error {}", error.0));
    }
    let raw = NonNull::new(raw.cast_mut())
        .ok_or_else(|| "AX hit testing returned success with a null element".to_owned())?;
    let hit = unsafe { CFRetained::from_raw(raw) };
    let pid = ax_element_pid(&hit)?;
    if pid != target_pid {
        return Ok((pid, false));
    }
    let role = ax_string_attribute(&hit, "AXRole")?
        .ok_or_else(|| "AX pointer hit had no role".to_owned())?;
    let subrole = ax_string_attribute(&hit, "AXSubrole").ok().flatten();
    if ax_role_is_protected(Some(&role), subrole.as_deref()) {
        return Err("AX pointer hit resolved to a protected destination".to_owned());
    }
    let selected_type: &CFType = selected;
    let hit_type: &CFType = &hit;
    if hit_type == selected_type {
        return Ok((pid, true));
    }
    for attribute in ["AXWindow", "AXTopLevelUIElement"] {
        if let Ok(window) = ax_copy_attribute(&hit, attribute).and_then(|value| {
            value
                .downcast::<AXUIElement>()
                .map_err(|_| format!("{attribute} was not AXUIElement"))
        }) {
            let window_type: &CFType = &window;
            return Ok((pid, window_type == selected_type));
        }
    }
    Ok((pid, false))
}

fn protected_destination_gate(
    expected_pid: i32,
    pointer_point: Option<CGPoint>,
) -> DestinationGateEvidence {
    let secure_input_enabled = secure_event_input_enabled();
    let mut evidence = DestinationGateEvidence {
        secure_input_enabled,
        focused_element_inspectable: false,
        focused_element_pid: None,
        focused_element_role: None,
        focused_element_subrole: None,
        pointer_hit_inspectable: false,
        pointer_hit_pid: None,
        pointer_hit_role: None,
        pointer_hit_subrole: None,
        keyboard_allowed: false,
        pointer_allowed: false,
        protected_destination: secure_input_enabled,
        allowed: false,
        refusal_reason: secure_input_enabled.then_some("secureInputEnabled"),
    };
    if !unsafe { AXIsProcessTrusted() } {
        evidence.refusal_reason = Some("accessibilityNotGranted");
        return evidence;
    }

    let system = unsafe { AXUIElement::new_system_wide() };
    let focused = match ax_copy_attribute(&system, "AXFocusedUIElement").and_then(|value| {
        value
            .downcast::<AXUIElement>()
            .map_err(|_| "AXFocusedUIElement was not AXUIElement".to_owned())
    }) {
        Ok(focused) => focused,
        Err(_) => {
            evidence.refusal_reason = Some("focusedElementUninspectable");
            return evidence;
        }
    };
    let pid = ax_element_pid(&focused).ok();
    let role = ax_string_attribute(&focused, "AXRole").ok().flatten();
    let subrole = ax_string_attribute(&focused, "AXSubrole").ok().flatten();
    let role_is_secure = ax_role_is_protected(role.as_deref(), subrole.as_deref());
    evidence.focused_element_inspectable = pid.is_some() && role.is_some();
    evidence.focused_element_pid = pid;
    evidence.focused_element_role = role;
    evidence.focused_element_subrole = subrole;
    evidence.keyboard_allowed = evidence.focused_element_inspectable
        && pid == Some(expected_pid)
        && !secure_input_enabled
        && !role_is_secure;

    let mut pointer_role_is_secure = false;
    if let Some(point) = pointer_point.or_else(|| {
        ax_frame(&focused)
            .ok()
            .map(|frame| CGPoint::new(frame.x + frame.width / 2.0, frame.y + frame.height / 2.0))
    }) {
        let application = unsafe { AXUIElement::new_system_wide() };
        let mut raw: *const AXUIElement = std::ptr::null();
        let error = unsafe {
            application.copy_element_at_position(
                point.x as f32,
                point.y as f32,
                NonNull::from(&mut raw),
            )
        };
        if error == AXError::Success {
            if let Some(raw) = NonNull::new(raw.cast_mut()) {
                let hit = unsafe { CFRetained::from_raw(raw) };
                let hit_pid = ax_element_pid(&hit).ok();
                let hit_role = ax_string_attribute(&hit, "AXRole").ok().flatten();
                let hit_subrole = ax_string_attribute(&hit, "AXSubrole").ok().flatten();
                pointer_role_is_secure =
                    ax_role_is_protected(hit_role.as_deref(), hit_subrole.as_deref());
                evidence.pointer_hit_inspectable = hit_pid.is_some() && hit_role.is_some();
                evidence.pointer_hit_pid = hit_pid;
                evidence.pointer_hit_role = hit_role;
                evidence.pointer_hit_subrole = hit_subrole;
            }
        }
    }
    evidence.pointer_allowed = evidence.pointer_hit_inspectable
        && evidence.pointer_hit_pid == Some(expected_pid)
        && !secure_input_enabled
        && !pointer_role_is_secure;
    evidence.protected_destination =
        secure_input_enabled || role_is_secure || pointer_role_is_secure;
    evidence.allowed = evidence.keyboard_allowed && evidence.pointer_allowed;
    evidence.refusal_reason = if secure_input_enabled {
        Some("secureInputEnabled")
    } else if role_is_secure {
        Some("secureAccessibilityRole")
    } else if pointer_role_is_secure {
        Some("securePointerHitRole")
    } else if !evidence.focused_element_inspectable {
        Some("focusedElementUninspectable")
    } else if !evidence.pointer_hit_inspectable {
        Some("pointerHitUninspectable")
    } else if pid != Some(expected_pid) {
        Some("focusedProcessChanged")
    } else {
        None
    };
    evidence
}

fn global_destination_gate(
    expected_pid: i32,
    expected_window_id: i64,
) -> GlobalDestinationGateEvidence {
    let probe_point = global_probe_point(expected_pid, expected_window_id);
    let destination = protected_destination_gate(expected_pid, probe_point);
    let session = session_evidence();
    // Global mode has no selected foreground target whose retained identity can
    // compensate for the public session dictionary's missing lock state. Stay
    // fail-closed unless the session API can explicitly prove unlocked.
    let session_allowed = session.fail_closed_active;
    let permission_allowed = CGPreflightPostEventAccess() && unsafe { AXIsProcessTrusted() };
    let process_identity_current =
        validated_target_pid_for_window_capture() == Some(i64::from(expected_pid));
    let expected_bounds = window_evidence()
        .into_iter()
        .find(|window| {
            window.window_id == Some(expected_window_id)
                && window.owner_pid == Some(i64::from(expected_pid))
                && window.layer == Some(0)
                && window.on_screen == Some(true)
        })
        .and_then(|window| window.bounds);
    let unique_ax_window = expected_bounds
        .as_ref()
        .and_then(|bounds| unique_standard_ax_window(expected_pid, bounds));

    let application = NSRunningApplication::runningApplicationWithProcessIdentifier(expected_pid);
    let focused_window_matches_normal_cg = application.as_ref().is_some_and(|application| {
        if application.isTerminated() || !application.isActive() || !process_identity_current {
            return false;
        }
        let ax_application = unsafe { AXUIElement::new_application(expected_pid) };
        ax_copy_attribute(&ax_application, "AXFocusedWindow")
            .ok()
            .and_then(|value| value.downcast::<AXUIElement>().ok())
            .zip(unique_ax_window.as_ref())
            .is_some_and(|(window, unique)| {
                let window_type: &CFType = &window;
                let unique_type: &CFType = unique;
                window_type == unique_type
            })
    });

    let pointer_window_matches_normal_cg = expected_bounds.as_ref().is_some_and(|bounds| {
        let point = probe_point.unwrap_or_else(|| {
            CGPoint::new(
                bounds.x + bounds.width / 2.0,
                bounds.y + bounds.height / 2.0,
            )
        });
        let system = unsafe { AXUIElement::new_system_wide() };
        let mut raw: *const AXUIElement = std::ptr::null();
        let error = unsafe {
            system.copy_element_at_position(point.x as f32, point.y as f32, NonNull::from(&mut raw))
        };
        if error != AXError::Success {
            return false;
        }
        NonNull::new(raw.cast_mut()).is_some_and(|raw| {
            let hit = unsafe { CFRetained::from_raw(raw) };
            ax_element_pid(&hit) == Ok(expected_pid)
                && resolve_standard_ax_window(&hit)
                    .zip(unique_ax_window.as_ref())
                    .is_some_and(|(window, unique)| {
                        let window_type: &CFType = &window;
                        let unique_type: &CFType = unique;
                        window_type == unique_type
                    })
        })
    });

    let keyboard_allowed = session_allowed
        && permission_allowed
        && process_identity_current
        && focused_window_matches_normal_cg
        && destination.keyboard_allowed;
    let pointer_allowed = session_allowed
        && permission_allowed
        && process_identity_current
        && pointer_window_matches_normal_cg
        && destination.pointer_allowed;
    let protected_destination = destination.protected_destination;
    let allowed = keyboard_allowed && pointer_allowed && !protected_destination;
    let refusal_reason = if protected_destination {
        destination.refusal_reason.or(Some("protectedDestination"))
    } else if !permission_allowed {
        Some("permissionNotGranted")
    } else if !process_identity_current {
        Some("processIdentityChanged")
    } else if !focused_window_matches_normal_cg {
        Some("focusedWindowNotNormal")
    } else if !pointer_window_matches_normal_cg {
        Some("pointerWindowNotNormal")
    } else if !session_allowed {
        Some("sessionNotProvenActive")
    } else {
        destination.refusal_reason
    };

    GlobalDestinationGateEvidence {
        expected_pid,
        expected_window_id,
        expected_overlay_pid: env::var(EXPECTED_OVERLAY_PID_ENV)
            .ok()
            .and_then(|value| value.parse::<i32>().ok())
            .filter(|pid| *pid > 0),
        requested_point: probe_point.map(|point| PointEvidence {
            x: point.x,
            y: point.y,
        }),
        session_allowed,
        permission_allowed,
        focused_window_matches_normal_cg,
        pointer_window_matches_normal_cg,
        keyboard_allowed,
        pointer_allowed,
        button_allowed: pointer_allowed,
        vertical_scroll_allowed: pointer_allowed,
        protected_destination,
        allowed,
        refusal_reason,
        destination,
    }
}

fn global_probe_point(expected_pid: i32, expected_window_id: i64) -> Option<CGPoint> {
    let system = unsafe { AXUIElement::new_system_wide() };
    let focused = ax_copy_attribute(&system, "AXFocusedUIElement")
        .ok()?
        .downcast::<AXUIElement>()
        .ok()?;
    let role = ax_string_attribute(&focused, "AXRole").ok().flatten();
    let subrole = ax_string_attribute(&focused, "AXSubrole").ok().flatten();
    if ax_role_is_protected(role.as_deref(), subrole.as_deref()) {
        let frame = ax_frame(&focused).ok()?;
        return Some(CGPoint::new(
            frame.x + frame.width / 2.0,
            frame.y + frame.height / 2.0,
        ));
    }
    selected_cg_window_center(expected_pid, expected_window_id).ok()
}

fn unique_standard_ax_window(
    expected_pid: i32,
    expected: &RectEvidence,
) -> Option<CFRetained<AXUIElement>> {
    let mut matches = ax_target_elements(expected_pid)
        .ok()?
        .into_iter()
        .filter(|element| {
            let role = ax_string_attribute(element, "AXRole").ok().flatten();
            let subrole = ax_string_attribute(element, "AXSubrole").ok().flatten();
            is_standard_window_role(role.as_deref(), subrole.as_deref())
                && ax_element_pid(element) == Ok(expected_pid)
                && ax_frame(element)
                    .ok()
                    .is_some_and(|frame| rects_match(&frame, expected))
        });
    let only = matches.next()?;
    matches.next().is_none().then_some(only)
}

fn resolve_standard_ax_window(
    element: &CFRetained<AXUIElement>,
) -> Option<CFRetained<AXUIElement>> {
    let role = ax_string_attribute(element, "AXRole").ok().flatten();
    let subrole = ax_string_attribute(element, "AXSubrole").ok().flatten();
    if is_standard_window_role(role.as_deref(), subrole.as_deref()) {
        return Some(element.clone());
    }
    ["AXWindow", "AXTopLevelUIElement"]
        .into_iter()
        .find_map(|attribute| {
            let window = ax_copy_attribute(element, attribute)
                .ok()?
                .downcast::<AXUIElement>()
                .ok()?;
            let role = ax_string_attribute(&window, "AXRole").ok().flatten();
            let subrole = ax_string_attribute(&window, "AXSubrole").ok().flatten();
            is_standard_window_role(role.as_deref(), subrole.as_deref()).then_some(window)
        })
}

fn is_standard_window_role(role: Option<&str>, subrole: Option<&str>) -> bool {
    role == Some("AXWindow") && subrole == Some("AXStandardWindow")
}

fn ax_role_is_protected(role: Option<&str>, subrole: Option<&str>) -> bool {
    role.into_iter()
        .chain(subrole)
        .any(|value| value.to_ascii_lowercase().contains("secure"))
}

fn revalidate_display_topology() -> Result<(), String> {
    let displays = display_evidence().map_err(|error| error.to_string())?;
    let topology = display_topology_evidence(&displays).map_err(|error| error.to_string())?;
    if topology.matches_expected == Some(true) {
        Ok(())
    } else {
        Err("display topology changed before dispatch".to_owned())
    }
}

fn revalidate_selected_dispatch_session() -> Result<(), String> {
    let session = session_evidence();
    if !session.present || session.on_console != Some(true) || session.login_done != Some(true) {
        return Err("active console login session could not be proven".to_owned());
    }
    if session.secure_input_enabled {
        return Err("Secure Event Input became active before dispatch".to_owned());
    }
    // The public session dictionary does not expose lock state. Selected-window
    // dispatch therefore also requires the exact target application and retained
    // AX window to be frontmost immediately after this check; a lock screen cannot
    // satisfy that proof. Global dispatch remains unsupported without an
    // equivalent foreground destination proof.
    Ok(())
}

fn revalidate_dispatch_permissions() -> Result<(), String> {
    if !CGPreflightPostEventAccess() {
        return Err("Post Event permission became unavailable before dispatch".to_owned());
    }
    if !unsafe { AXIsProcessTrusted() } {
        return Err("Accessibility permission became unavailable before dispatch".to_owned());
    }
    Ok(())
}

fn revalidate_process_event_monitor(monitor: &ProcessEventMonitor) -> Result<(), String> {
    match monitor.wait_for_identity_change(Duration::ZERO)? {
        Some(ProcessIdentityEvent::Exec) => {
            Err("saved target process executed a new image before dispatch".to_owned())
        }
        Some(ProcessIdentityEvent::Exit) => {
            Err("saved target process exited before dispatch".to_owned())
        }
        None => Ok(()),
    }
}

fn trigger_focus_switch_fixture() -> Result<(), String> {
    let Some(path) = env::var_os(TARGET_FOCUS_SWITCH_FILE_ENV) else {
        return Ok(());
    };
    let path = PathBuf::from(path);
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)
        .map_err(|error| format!("could not create focus-switch fixture file: {error}"))?;
    file.write_all(b"switch\n")
        .map_err(|error| format!("could not write focus-switch fixture file: {error}"))?;
    file.sync_all()
        .map_err(|error| format!("could not sync focus-switch fixture file: {error}"))?;
    thread::sleep(Duration::from_millis(250));
    Ok(())
}

fn trigger_same_pid_exec_fixture(
    monitor: &ProcessEventMonitor,
) -> Result<Option<ProcessIdentityEvent>, String> {
    let Some(path) = env::var_os(TARGET_EXEC_FILE_ENV) else {
        return monitor.wait_for_identity_change(Duration::ZERO);
    };
    let path = PathBuf::from(path);
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)
        .map_err(|error| format!("could not create same-PID exec fixture file: {error}"))?;
    file.write_all(b"exec\n")
        .map_err(|error| format!("could not write same-PID exec fixture file: {error}"))?;
    file.sync_all()
        .map_err(|error| format!("could not sync same-PID exec fixture file: {error}"))?;
    monitor
        .wait_for_identity_change(Duration::from_secs(2))?
        .ok_or_else(|| "target did not emit NOTE_EXEC within the fixture deadline".to_owned())
        .map(Some)
}

fn trigger_process_relaunch_fixture(
    monitor: &ProcessEventMonitor,
) -> Result<Option<ProcessIdentityEvent>, String> {
    let Some(path) = env::var_os(TARGET_RELAUNCH_FILE_ENV) else {
        return Ok(None);
    };
    let path = PathBuf::from(path);
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)
        .map_err(|error| format!("could not create process-relaunch fixture file: {error}"))?;
    file.write_all(b"relaunch\n")
        .map_err(|error| format!("could not write process-relaunch fixture file: {error}"))?;
    file.sync_all()
        .map_err(|error| format!("could not sync process-relaunch fixture file: {error}"))?;
    monitor
        .wait_for_identity_change(Duration::from_secs(5))?
        .ok_or_else(|| "target did not emit NOTE_EXIT within the relaunch deadline".to_owned())
        .map(Some)
}

fn trigger_window_recreation_fixture() -> Result<(), String> {
    let Some(path) = env::var_os(TARGET_WINDOW_RECREATE_FILE_ENV) else {
        return Ok(());
    };
    let path = PathBuf::from(path);
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)
        .map_err(|error| format!("could not create window-recreation fixture file: {error}"))?;
    file.write_all(b"recreate\n")
        .map_err(|error| format!("could not write window-recreation fixture file: {error}"))?;
    file.sync_all()
        .map_err(|error| format!("could not sync window-recreation fixture file: {error}"))?;
    for _ in 0..400 {
        if !path.exists() {
            return Ok(());
        }
        thread::sleep(Duration::from_millis(5));
    }
    Err("target did not acknowledge window recreation within the fixture deadline".to_owned())
}

fn revalidate_keyboard_destination(target_pid: i32) -> Result<(), String> {
    if !unsafe { AXIsProcessTrusted() } {
        return Err("Accessibility permission became unavailable before dispatch".to_owned());
    }
    let system = unsafe { AXUIElement::new_system_wide() };
    let focused = ax_copy_attribute(&system, "AXFocusedUIElement")?
        .downcast::<AXUIElement>()
        .map_err(|_| "AXFocusedUIElement was not AXUIElement".to_owned())?;
    if ax_element_pid(&focused)? != target_pid {
        return Err("focused keyboard destination changed process".to_owned());
    }
    let role = ax_string_attribute(&focused, "AXRole")?
        .ok_or_else(|| "focused keyboard destination had no AX role".to_owned())?;
    let subrole = ax_string_attribute(&focused, "AXSubrole").ok().flatten();
    if ax_role_is_protected(Some(&role), subrole.as_deref()) {
        return Err("focused keyboard destination is protected".to_owned());
    }
    Ok(())
}

fn revalidate_focus_target(
    target_pid: i32,
    requested_window_id: i64,
    selected: &AXUIElement,
    application: &NSRunningApplication,
    process_event_monitor: Option<&ProcessEventMonitor>,
) -> Result<(), String> {
    if let Some(event) = process_event_monitor
        .map(|monitor| monitor.wait_for_identity_change(Duration::ZERO))
        .transpose()?
        .flatten()
    {
        return Err(match event {
            ProcessIdentityEvent::Exec => {
                "saved target process executed a new image during focus".to_owned()
            }
            ProcessIdentityEvent::Exit => "saved target process exited during focus".to_owned(),
        });
    }
    if validated_target_pid_for_window_capture() != Some(i64::from(target_pid)) {
        return Err("saved target process identity changed during focus".to_owned());
    }
    if !unsafe { AXIsProcessTrusted() } {
        return Err("Accessibility permission became unavailable during focus".to_owned());
    }

    let windows = window_evidence();
    let window = windows
        .iter()
        .find(|window| {
            window.window_id == Some(requested_window_id)
                && window.owner_pid == Some(i64::from(target_pid))
                && window.layer == Some(0)
                && window.on_screen == Some(true)
        })
        .ok_or_else(|| "selected CG window changed or became ineligible during focus".to_owned())?;
    let bounds = window
        .bounds
        .as_ref()
        .ok_or_else(|| "selected CG window lost its public bounds during focus".to_owned())?;
    let elements = ax_target_elements(target_pid)?;
    let candidates = elements
        .iter()
        .enumerate()
        .filter_map(|(index, element)| {
            let candidate = ax_window_evidence(index, element, target_pid);
            (is_eligible_ax_window(&candidate, target_pid)
                && candidate
                    .frame
                    .as_ref()
                    .is_some_and(|frame| rects_match(frame, bounds)))
            .then_some(element)
        })
        .collect::<Vec<_>>();
    if candidates.len() != 1 {
        return Err(format!(
            "selected window correlation changed during focus: {} eligible candidates",
            candidates.len()
        ));
    }
    let current_type: &CFType = candidates[0];
    let selected_type: &CFType = selected;
    if current_type != selected_type {
        return Err("selected AX window identity changed during focus".to_owned());
    }
    if application.processIdentifier() != target_pid || application.isTerminated() {
        return Err("saved target application disappeared during focus".to_owned());
    }
    if !application.isActive() {
        return Err("saved target application is not frontmost during focus".to_owned());
    }
    let ax_application = unsafe { AXUIElement::new_application(target_pid) };
    let focused_window = ax_copy_attribute(&ax_application, "AXFocusedWindow")?
        .downcast::<AXUIElement>()
        .map_err(|_| "AXFocusedWindow was not AXUIElement".to_owned())?;
    let focused_type: &CFType = &focused_window;
    if focused_type != selected_type {
        return Err("focused AX window changed from selected window".to_owned());
    }
    Ok(())
}

fn optional_positive_i64_env(name: &str) -> HarnessResult<Option<i64>> {
    let Some(raw) = env::var_os(name) else {
        return Ok(None);
    };
    let value = raw
        .to_str()
        .ok_or_else(|| format!("{name} is not valid UTF-8"))?
        .parse::<i64>()?;
    if value <= 0 {
        return Err(format!("{name} must be positive").into());
    }
    Ok(Some(value))
}

fn window_bounds_match(windows: &[WindowEvidence], left_id: i64, right_id: i64) -> bool {
    let bounds = |window_id| {
        windows
            .iter()
            .find(|window| window.window_id == Some(window_id))
            .and_then(|window| window.bounds.as_ref())
    };
    bounds(left_id)
        .zip(bounds(right_id))
        .is_some_and(|(left, right)| rects_match(left, right))
}

fn target_accessibility_evidence(
    target_pid: i32,
    identity_matches_expected: bool,
    cg_windows: &[WindowEvidence],
) -> TargetAccessibilityEvidence {
    if !identity_matches_expected {
        return TargetAccessibilityEvidence {
            status: "identityRefused",
            windows: Vec::new(),
            correlations: Vec::new(),
            error: Some("target process identity was incomplete or changed".to_owned()),
        };
    }
    if !unsafe { AXIsProcessTrusted() } {
        return TargetAccessibilityEvidence {
            status: "notGranted",
            windows: Vec::new(),
            correlations: Vec::new(),
            error: None,
        };
    }

    match collect_ax_target_evidence(target_pid, cg_windows) {
        Ok((windows, correlations)) => TargetAccessibilityEvidence {
            status: "available",
            windows,
            correlations,
            error: None,
        },
        Err(error) => TargetAccessibilityEvidence {
            status: "error",
            windows: Vec::new(),
            correlations: Vec::new(),
            error: Some(error),
        },
    }
}

fn collect_ax_target_evidence(
    target_pid: i32,
    cg_windows: &[WindowEvidence],
) -> Result<(Vec<AxWindowEvidence>, Vec<CorrelationEvidence>), String> {
    let elements = ax_target_elements(target_pid)?;
    let windows = elements
        .iter()
        .enumerate()
        .map(|(index, element)| ax_window_evidence(index, element, target_pid))
        .collect::<Vec<_>>();

    let correlations = cg_windows
        .iter()
        .filter(|window| window.owner_pid == Some(i64::from(target_pid)))
        .filter_map(|window| {
            let cg_window_id = window.window_id?;
            let cg_bounds = window.bounds.as_ref()?;
            let candidate_ax_indexes = windows
                .iter()
                .filter(|candidate| is_eligible_ax_window(candidate, target_pid))
                .filter(|candidate| {
                    candidate
                        .frame
                        .as_ref()
                        .is_some_and(|frame| rects_match(frame, cg_bounds))
                })
                .map(|candidate| candidate.index)
                .collect::<Vec<_>>();
            let outcome = match candidate_ax_indexes.len() {
                0 => "none",
                1 => "unique",
                _ => "ambiguous",
            };
            Some(CorrelationEvidence {
                cg_window_id,
                candidate_ax_indexes,
                outcome,
            })
        })
        .collect();

    Ok((windows, correlations))
}

fn is_eligible_ax_window(candidate: &AxWindowEvidence, target_pid: i32) -> bool {
    candidate.complete_for_correlation
        && candidate.pid == Some(target_pid)
        && candidate.role.as_deref() == Some("AXWindow")
        && candidate.subrole.as_deref() == Some("AXStandardWindow")
}

fn ax_target_elements(target_pid: i32) -> Result<Vec<CFRetained<AXUIElement>>, String> {
    let application = unsafe { AXUIElement::new_application(target_pid) };
    let raw_windows = ax_copy_attribute(&application, "AXWindows")?;
    let raw_windows = raw_windows
        .downcast::<CFArray>()
        .map_err(|_| "AXWindows was not a CFArray".to_owned())?;
    let raw_windows = unsafe { raw_windows.cast_unchecked::<AXUIElement>() };
    Ok(raw_windows.iter().collect())
}

fn ax_window_evidence(index: usize, element: &AXUIElement, target_pid: i32) -> AxWindowEvidence {
    let pid = ax_element_pid(element).ok();
    let role = ax_string_attribute(element, "AXRole").ok().flatten();
    let subrole = ax_string_attribute(element, "AXSubrole").ok().flatten();
    let title = ax_string_attribute(element, "AXTitle").ok().flatten();
    let frame = ax_frame(element).ok();
    let complete_for_correlation =
        pid == Some(target_pid) && role.is_some() && subrole.is_some() && frame.is_some();
    AxWindowEvidence {
        index,
        pid,
        role,
        subrole,
        title,
        frame,
        complete_for_correlation,
    }
}

fn ax_copy_attribute(element: &AXUIElement, attribute: &str) -> Result<CFRetained<CFType>, String> {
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

fn ax_string_attribute(element: &AXUIElement, attribute: &str) -> Result<Option<String>, String> {
    let value = ax_copy_attribute(element, attribute)?;
    Ok(value
        .downcast::<CFString>()
        .ok()
        .map(|value| value.to_string()))
}

fn ax_frame(element: &AXUIElement) -> Result<RectEvidence, String> {
    let position = ax_copy_attribute(element, "AXPosition")?
        .downcast::<AXValue>()
        .map_err(|_| "AXPosition was not AXValue".to_owned())?;
    let size = ax_copy_attribute(element, "AXSize")?
        .downcast::<AXValue>()
        .map_err(|_| "AXSize was not AXValue".to_owned())?;
    let mut point = CGPoint::ZERO;
    let mut dimensions = CGSize::ZERO;
    let point_ok =
        unsafe { position.value(AXValueType::CGPoint, NonNull::from(&mut point).cast()) };
    let size_ok = unsafe { size.value(AXValueType::CGSize, NonNull::from(&mut dimensions).cast()) };
    if !point_ok || !size_ok {
        return Err("AX position or size could not be decoded".to_owned());
    }
    Ok(RectEvidence {
        x: point.x,
        y: point.y,
        width: dimensions.width,
        height: dimensions.height,
    })
}

fn rects_match(left: &RectEvidence, right: &RectEvidence) -> bool {
    const TOLERANCE_POINTS: f64 = 1.5;
    (left.x - right.x).abs() <= TOLERANCE_POINTS
        && (left.y - right.y).abs() <= TOLERANCE_POINTS
        && (left.width - right.width).abs() <= TOLERANCE_POINTS
        && (left.height - right.height).abs() <= TOLERANCE_POINTS
}

fn request_permissions() -> PromptReturnValues {
    let input_listening = CGRequestListenEventAccess();
    let event_posting = CGRequestPostEventAccess();
    let key = unsafe { kAXTrustedCheckOptionPrompt };
    let prompt = CFBoolean::new(true);
    let options = CFDictionary::from_slices(&[key], &[prompt]);
    let accessibility = unsafe { AXIsProcessTrustedWithOptions(Some(options.as_opaque())) };

    PromptReturnValues {
        input_listening,
        event_posting,
        accessibility,
    }
}

fn host_evidence() -> HostEvidence {
    HostEvidence {
        architecture: command_output("/usr/bin/uname", &["-m"]),
        product_name: command_output("/usr/bin/sw_vers", &["-productName"]),
        product_version: command_output("/usr/bin/sw_vers", &["-productVersion"]),
        build_version: command_output("/usr/bin/sw_vers", &["-buildVersion"]),
        build_marker: option_env!("AMC_MACOS_PHASE0_BUILD_MARKER").unwrap_or("baseline"),
        rust_bindings: [
            "objc2-app-kit=0.3.2",
            "objc2-application-services=0.3.2",
            "objc2-core-foundation=0.3.2",
            "objc2-core-graphics=0.3.2",
        ],
    }
}

fn session_evidence() -> SessionEvidence {
    let secure_input_enabled = secure_event_input_enabled();
    let Some(dictionary) = CGSessionCopyCurrentDictionary() else {
        return SessionEvidence {
            present: false,
            on_console: None,
            login_done: None,
            screen_locked: None,
            secure_input_enabled,
            fail_closed_active: false,
        };
    };

    let dictionary = unsafe { dictionary.cast_unchecked::<CFString, CFType>() };
    // CGSession.h maps the public kCGSessionOnConsoleKey macro to this value.
    let on_console = dictionary_bool(dictionary, "kCGSSessionOnConsoleKey");
    let login_done = dictionary_bool(dictionary, "kCGSessionLoginDoneKey");
    // CGSession.h exposes no public current lock-state key. Private dictionary
    // entries are not acceptable as a safety signal.
    let screen_locked = None;
    let fail_closed_active =
        session_allows_dispatch(on_console, login_done, screen_locked, secure_input_enabled);

    SessionEvidence {
        present: true,
        on_console,
        login_done,
        screen_locked,
        secure_input_enabled,
        fail_closed_active,
    }
}

fn session_allows_dispatch(
    on_console: Option<bool>,
    login_done: Option<bool>,
    screen_locked: Option<bool>,
    secure_input_enabled: bool,
) -> bool {
    on_console == Some(true)
        && login_done == Some(true)
        && screen_locked == Some(false)
        && !secure_input_enabled
}

fn secure_event_input_enabled() -> bool {
    // SAFETY: This public Carbon query takes no pointers and returns the
    // process-independent secure event input state. The harness invokes it on
    // its main thread because the SDK declares it not thread safe.
    unsafe { IsSecureEventInputEnabled() != 0 }
}

fn dictionary_bool(dictionary: &CFDictionary<CFString, CFType>, key: &str) -> Option<bool> {
    let key = CFString::from_str(key);
    dictionary
        .get(&key)
        .and_then(|value| value.downcast::<CFBoolean>().ok())
        .map(|value| value.as_bool())
}

fn display_evidence() -> HarnessResult<Vec<DisplayEvidence>> {
    let mut count = 0;
    let first_error = unsafe { CGGetActiveDisplayList(0, std::ptr::null_mut(), &mut count) };
    if first_error.0 != 0 {
        return Err(format!("CGGetActiveDisplayList count failed: {first_error:?}").into());
    }

    let mut displays = vec![0; count as usize];
    let second_error = unsafe { CGGetActiveDisplayList(count, displays.as_mut_ptr(), &mut count) };
    if second_error.0 != 0 {
        return Err(format!("CGGetActiveDisplayList values failed: {second_error:?}").into());
    }
    displays.truncate(count as usize);
    displays.sort_unstable();
    let main = CGMainDisplayID();

    Ok(displays
        .into_iter()
        .map(|id| {
            let bounds = CGDisplayBounds(id);
            let pixels_wide = CGDisplayPixelsWide(id);
            let pixels_high = CGDisplayPixelsHigh(id);
            DisplayEvidence {
                id,
                main: id == main,
                points_to_pixels_x: nonzero_ratio(pixels_wide, bounds.size.width),
                points_to_pixels_y: nonzero_ratio(pixels_high, bounds.size.height),
                bounds: rect_evidence(bounds),
                pixels_wide,
                pixels_high,
            }
        })
        .collect())
}

fn display_topology_evidence(
    displays: &[DisplayEvidence],
) -> HarnessResult<DisplayTopologyEvidence> {
    let identity = canonical_display_topology_identity(displays)?;
    let expected_identity = env::var_os(EXPECTED_DISPLAY_TOPOLOGY_ENV)
        .map(|value| {
            value
                .into_string()
                .map_err(|_| format!("{EXPECTED_DISPLAY_TOPOLOGY_ENV} is not valid UTF-8"))
        })
        .transpose()?;
    let matches_expected = expected_identity.as_ref().map(|expected| {
        display_topology_matches(displays.len(), expected.as_str(), identity.as_str())
    });
    Ok(DisplayTopologyEvidence {
        identity,
        expected_identity,
        matches_expected,
    })
}

fn canonical_display_topology_identity(displays: &[DisplayEvidence]) -> HarnessResult<String> {
    let mut canonical = displays.to_vec();
    canonical.sort_unstable_by_key(|display| display.id);
    if canonical.windows(2).any(|pair| pair[0].id == pair[1].id) {
        return Err("active display topology contains a duplicate display ID".into());
    }
    Ok(serde_json::to_string(&canonical)?)
}

fn display_topology_matches(display_count: usize, expected: &str, observed: &str) -> bool {
    display_count > 0 && expected == observed
}

fn display_count_containing_point(displays: &[DisplayEvidence], point: CGPoint) -> usize {
    if !point.x.is_finite() || !point.y.is_finite() {
        return 0;
    }
    displays
        .iter()
        .filter(|display| {
            let bounds = &display.bounds;
            bounds.x.is_finite()
                && bounds.y.is_finite()
                && bounds.width.is_finite()
                && bounds.height.is_finite()
                && bounds.width > 0.0
                && bounds.height > 0.0
                && point.x >= bounds.x
                && point.x < bounds.x + bounds.width
                && point.y >= bounds.y
                && point.y < bounds.y + bounds.height
        })
        .count()
}

fn revalidate_action_point(point: CGPoint) -> Result<(), String> {
    let displays = display_evidence().map_err(|error| error.to_string())?;
    match display_count_containing_point(&displays, point) {
        1 => Ok(()),
        0 => Err("pointer action point is outside every active display".to_owned()),
        count => Err(format!(
            "pointer action point maps ambiguously to {count} active displays"
        )),
    }
}

fn window_evidence() -> Vec<WindowEvidence> {
    let Some(target_pid) = validated_target_pid_for_window_capture() else {
        return Vec::new();
    };
    let options =
        CGWindowListOption::OptionOnScreenOnly | CGWindowListOption::ExcludeDesktopElements;
    let Some(array) = CGWindowListCopyWindowInfo(options, kCGNullWindowID) else {
        return Vec::new();
    };
    let array = unsafe { array.cast_unchecked::<CFDictionary<CFString, CFType>>() };

    array
        .iter()
        .filter_map(|dictionary| {
            let layer = dictionary_i64(&dictionary, unsafe { kCGWindowLayer });
            let owner_pid = dictionary_i64(&dictionary, unsafe { kCGWindowOwnerPID });
            if layer != Some(0) || owner_pid != Some(target_pid) {
                return None;
            }
            Some(WindowEvidence {
                window_id: dictionary_i64(&dictionary, unsafe { kCGWindowNumber }),
                owner_pid,
                layer,
                owner_name: dictionary_string(&dictionary, unsafe { kCGWindowOwnerName }),
                title: dictionary_string(&dictionary, unsafe { kCGWindowName }),
                bounds: dictionary_rect(&dictionary, unsafe { kCGWindowBounds }),
                on_screen: dictionary_bool_key(&dictionary, unsafe { kCGWindowIsOnscreen }),
            })
        })
        .collect()
}

fn validated_target_pid_for_window_capture() -> Option<i64> {
    let requested_pid = env::var(TARGET_PID_ENV).ok()?.parse::<i32>().ok()?;
    if requested_pid <= 0 {
        return None;
    }
    let expected_executable_path = env::var_os(TARGET_BINARY_ENV)
        .map(PathBuf::from)
        .and_then(|path| fs::canonicalize(path).ok())
        .map(|path| path.display().to_string());
    let expected_launch_date = env::var(TARGET_LAUNCH_DATE_ENV)
        .ok()
        .and_then(|value| value.parse::<f64>().ok());
    let expected_executable_sha256 = env::var(TARGET_SHA256_ENV).ok();
    let application = NSRunningApplication::runningApplicationWithProcessIdentifier(requested_pid)?;
    let observed_pid = Some(application.processIdentifier());
    let bundle_id = application
        .bundleIdentifier()
        .map(|value| value.to_string());
    let executable_path = application
        .executableURL()
        .and_then(|url| url.path())
        .map(|value| PathBuf::from(value.to_string()))
        .and_then(|path| fs::canonicalize(path).ok())
        .map(|path| path.display().to_string());
    let observed_executable_sha256 = executable_path
        .as_deref()
        .and_then(|path| sha256_file(Path::new(path)).ok());
    let launch_date = application
        .launchDate()
        .map(|date| date.timeIntervalSince1970());
    process_identity_matches(&ProcessIdentityCandidate {
        requested_pid,
        observed_pid,
        bundle_id: bundle_id.as_deref(),
        executable_path: executable_path.as_deref(),
        launch_date_unix_seconds: launch_date,
        expected_executable_path: expected_executable_path.as_deref(),
        expected_launch_date_unix_seconds: expected_launch_date,
        observed_executable_sha256: observed_executable_sha256.as_deref(),
        expected_executable_sha256: expected_executable_sha256.as_deref(),
    })
    .then_some(i64::from(requested_pid))
}

fn dictionary_i64(dictionary: &CFDictionary<CFString, CFType>, key: &CFString) -> Option<i64> {
    dictionary
        .get(key)
        .and_then(|value| value.downcast::<CFNumber>().ok())
        .and_then(|value| value.as_i64())
}

fn dictionary_string(
    dictionary: &CFDictionary<CFString, CFType>,
    key: &CFString,
) -> Option<String> {
    dictionary
        .get(key)
        .and_then(|value| value.downcast::<CFString>().ok())
        .map(|value| value.to_string())
        .filter(|value| !value.is_empty())
}

fn dictionary_bool_key(
    dictionary: &CFDictionary<CFString, CFType>,
    key: &CFString,
) -> Option<bool> {
    dictionary
        .get(key)
        .and_then(|value| value.downcast::<CFBoolean>().ok())
        .map(|value| value.as_bool())
}

fn dictionary_rect(
    dictionary: &CFDictionary<CFString, CFType>,
    key: &CFString,
) -> Option<RectEvidence> {
    let value = dictionary.get(key)?;
    let value = value.downcast::<CFDictionary>().ok()?;
    let mut rect = CGRect::ZERO;
    let succeeded = unsafe { CGRectMakeWithDictionaryRepresentation(Some(&value), &mut rect) };
    succeeded.then(|| rect_evidence(rect))
}

fn rect_evidence(rect: CGRect) -> RectEvidence {
    RectEvidence {
        x: rect.origin.x,
        y: rect.origin.y,
        width: rect.size.width,
        height: rect.size.height,
    }
}

fn nonzero_ratio(pixels: usize, points: f64) -> Option<f64> {
    (points > 0.0).then_some(pixels as f64 / points)
}

fn create_json_line(path: &Path, value: &impl Serialize) -> HarnessResult<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut file = OpenOptions::new().write(true).create_new(true).open(path)?;
    serde_json::to_writer(&mut file, value)?;
    file.write_all(b"\n")?;
    file.sync_all()?;
    Ok(())
}

fn codesign_verify(path: &Path) -> (bool, String) {
    let mut command = Command::new("/usr/bin/codesign");
    command.args(["--verify", "--deep", "--strict"]);
    command.arg(path);
    match command.output() {
        Ok(output) => {
            let mut rendered = String::from_utf8_lossy(&output.stdout).into_owned();
            rendered.push_str(&String::from_utf8_lossy(&output.stderr));
            (output.status.success(), rendered.trim().to_owned())
        }
        Err(error) => (false, error.to_string()),
    }
}

fn codesign_requirement(path: &Path) -> HarnessResult<String> {
    checked_command_output(
        "/usr/bin/codesign",
        &["--display", "--requirements", "-", path_str(path)?],
    )
}

fn sha256_file(path: &Path) -> HarnessResult<String> {
    let output = checked_command_output("/usr/bin/shasum", &["-a", "256", path_str(path)?])?;
    output
        .split_whitespace()
        .next()
        .filter(|digest| digest.len() == 64 && digest.bytes().all(|byte| byte.is_ascii_hexdigit()))
        .map(str::to_owned)
        .ok_or_else(|| format!("shasum returned an invalid SHA-256 for {}", path.display()).into())
}

fn checked_command_output(program: &str, args: &[&str]) -> HarnessResult<String> {
    let output = Command::new(program).args(args).output()?;
    let mut rendered = String::from_utf8_lossy(&output.stdout).into_owned();
    rendered.push_str(&String::from_utf8_lossy(&output.stderr));
    let rendered = rendered.trim().to_owned();
    if !output.status.success() {
        return Err(format!("{program} failed: {rendered}").into());
    }
    Ok(rendered)
}

fn command_output(program: &str, args: &[&str]) -> String {
    match Command::new(program).args(args).output() {
        Ok(output) => {
            let bytes = if output.stdout.is_empty() {
                output.stderr
            } else {
                output.stdout
            };
            String::from_utf8_lossy(&bytes).trim().to_owned()
        }
        Err(error) => format!("unavailable: {error}"),
    }
}

fn unix_time_ms_now() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis())
        .unwrap_or_default()
}

fn path_str(path: &Path) -> HarnessResult<&str> {
    path.to_str()
        .ok_or_else(|| "harness executable path is not valid UTF-8".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn display_fixture(id: u32, main: bool, x: f64, y: f64) -> DisplayEvidence {
        DisplayEvidence {
            id,
            main,
            bounds: RectEvidence {
                x,
                y,
                width: 1920.0,
                height: 1080.0,
            },
            pixels_wide: 3840,
            pixels_high: 2160,
            points_to_pixels_x: Some(2.0),
            points_to_pixels_y: Some(2.0),
        }
    }

    #[test]
    fn rectangle_correlation_uses_a_bounded_tolerance() {
        let expected = RectEvidence {
            x: 100.0,
            y: 200.0,
            width: 300.0,
            height: 400.0,
        };
        let within_tolerance = RectEvidence {
            x: 101.5,
            y: 198.5,
            width: 301.5,
            height: 398.5,
        };
        let outside_tolerance = RectEvidence {
            x: 101.51,
            y: 200.0,
            width: 300.0,
            height: 400.0,
        };

        assert!(rects_match(&expected, &within_tolerance));
        assert!(!rects_match(&expected, &outside_tolerance));
    }

    #[test]
    fn process_identity_requires_the_saved_launch_instance() {
        let path = "/Applications/AMC Phase 0 Target.app/Contents/MacOS/target";
        let candidate =
            |observed_pid,
             launch_date_unix_seconds,
             expected_launch_date_unix_seconds,
             observed_executable_sha256| ProcessIdentityCandidate {
                requested_pid: 42,
                observed_pid,
                bundle_id: Some(TARGET_BUNDLE_ID),
                executable_path: Some(path),
                launch_date_unix_seconds,
                expected_executable_path: Some(path),
                expected_launch_date_unix_seconds,
                observed_executable_sha256,
                expected_executable_sha256: Some("abc123"),
            };

        assert!(process_identity_matches(&candidate(
            Some(42),
            Some(1000.25),
            Some(1000.25),
            Some("abc123"),
        )));
        assert!(!process_identity_matches(&candidate(
            Some(42),
            Some(1001.25),
            Some(1000.25),
            Some("abc123"),
        )));
        assert!(!process_identity_matches(&candidate(
            Some(42),
            Some(1000.25),
            None,
            Some("abc123"),
        )));
        assert!(!process_identity_matches(&candidate(
            Some(42),
            Some(1000.25),
            Some(1000.25),
            Some("changed"),
        )));
        assert!(!process_identity_matches(&candidate(
            Some(43),
            Some(1000.25),
            Some(1000.25),
            Some("abc123"),
        )));
    }

    #[test]
    fn correlation_rejects_nonstandard_window_subroles() {
        let standard = AxWindowEvidence {
            index: 0,
            pid: Some(42),
            role: Some("AXWindow".to_owned()),
            subrole: Some("AXStandardWindow".to_owned()),
            title: None,
            frame: Some(RectEvidence {
                x: 0.0,
                y: 0.0,
                width: 10.0,
                height: 10.0,
            }),
            complete_for_correlation: true,
        };
        let mut sheet = AxWindowEvidence {
            subrole: Some("AXSheet".to_owned()),
            ..standard
        };
        assert!(!is_eligible_ax_window(&sheet, 42));
        sheet.subrole = Some("AXStandardWindow".to_owned());
        assert!(is_eligible_ax_window(&sheet, 42));
    }

    #[test]
    fn live_ambiguity_requires_both_current_window_bounds() {
        let windows = vec![
            WindowEvidence {
                window_id: Some(10),
                owner_pid: Some(42),
                layer: Some(0),
                owner_name: None,
                title: None,
                bounds: Some(RectEvidence {
                    x: 1.0,
                    y: 2.0,
                    width: 300.0,
                    height: 200.0,
                }),
                on_screen: Some(true),
            },
            WindowEvidence {
                window_id: Some(11),
                owner_pid: Some(42),
                layer: Some(0),
                owner_name: None,
                title: None,
                bounds: Some(RectEvidence {
                    x: 1.0,
                    y: 2.0,
                    width: 300.0,
                    height: 200.0,
                }),
                on_screen: Some(true),
            },
        ];

        assert!(window_bounds_match(&windows, 10, 11));
        assert!(!window_bounds_match(&windows, 10, 12));
    }

    #[test]
    fn secure_accessibility_roles_are_always_protected() {
        assert!(ax_role_is_protected(
            Some("AXTextField"),
            Some("AXSecureTextField")
        ));
        assert!(ax_role_is_protected(Some("AXSecureInput"), None));
        assert!(!ax_role_is_protected(Some("AXTextField"), None));
        assert!(!ax_role_is_protected(None, None));
    }

    #[test]
    fn an_empty_display_topology_never_authorizes_dispatch() {
        assert!(!display_topology_matches(0, "[]", "[]"));
        assert!(display_topology_matches(1, "saved", "saved"));
        assert!(!display_topology_matches(1, "saved", "changed"));
    }

    #[test]
    fn global_session_gate_requires_every_explicit_safe_fact() {
        assert!(session_allows_dispatch(
            Some(true),
            Some(true),
            Some(false),
            false
        ));

        for refused in [
            (None, Some(true), Some(false), false),
            (Some(false), Some(true), Some(false), false),
            (Some(true), None, Some(false), false),
            (Some(true), Some(false), Some(false), false),
            (Some(true), Some(true), None, false),
            (Some(true), Some(true), Some(true), false),
            (Some(true), Some(true), Some(false), true),
        ] {
            assert!(!session_allows_dispatch(
                refused.0, refused.1, refused.2, refused.3
            ));
        }
    }

    #[test]
    fn topology_identity_is_canonical_and_change_sensitive() {
        let main = display_fixture(10, true, 0.0, 0.0);
        let secondary = display_fixture(20, false, -1920.0, -200.0);
        let ordered = vec![main.clone(), secondary.clone()];
        let reversed = vec![secondary, main];
        let identity =
            canonical_display_topology_identity(&ordered).expect("valid topology should serialize");

        assert_eq!(
            identity,
            canonical_display_topology_identity(&reversed)
                .expect("enumeration order should not affect identity")
        );
        assert!(identity.find("\"id\":10").unwrap() < identity.find("\"id\":20").unwrap());
        assert!(identity.contains("\"x\":-1920.0"));

        let mut changed_bounds = ordered.clone();
        changed_bounds[1].bounds.x = -1280.0;
        assert_ne!(
            identity,
            canonical_display_topology_identity(&changed_bounds).unwrap()
        );

        let mut changed_scale = ordered.clone();
        changed_scale[1].pixels_wide = 1920;
        changed_scale[1].points_to_pixels_x = Some(1.0);
        assert_ne!(
            identity,
            canonical_display_topology_identity(&changed_scale).unwrap()
        );

        let mut changed_main = ordered.clone();
        changed_main[0].main = false;
        changed_main[1].main = true;
        assert_ne!(
            identity,
            canonical_display_topology_identity(&changed_main).unwrap()
        );

        assert!(canonical_display_topology_identity(&[
            display_fixture(10, true, 0.0, 0.0),
            display_fixture(10, false, 1920.0, 0.0),
        ])
        .is_err());
    }

    #[test]
    fn pointer_points_require_exactly_one_active_display() {
        let display = |id, x, y, width, height| DisplayEvidence {
            id,
            main: id == 1,
            bounds: RectEvidence {
                x,
                y,
                width,
                height,
            },
            pixels_wide: width.max(0.0) as usize,
            pixels_high: height.max(0.0) as usize,
            points_to_pixels_x: Some(1.0),
            points_to_pixels_y: Some(1.0),
        };
        let displays = vec![
            display(1, 0.0, 0.0, 1920.0, 1080.0),
            display(2, -1280.0, -200.0, 1280.0, 1024.0),
        ];

        assert_eq!(
            display_count_containing_point(&displays, CGPoint::new(100.0, 100.0)),
            1
        );
        assert_eq!(
            display_count_containing_point(&displays, CGPoint::new(-640.0, -100.0)),
            1
        );
        assert_eq!(
            display_count_containing_point(&displays, CGPoint::new(2500.0, 100.0)),
            0
        );

        let mirrored = vec![
            display(1, 0.0, 0.0, 1920.0, 1080.0),
            display(2, 0.0, 0.0, 1920.0, 1080.0),
        ];
        assert_eq!(
            display_count_containing_point(&mirrored, CGPoint::new(100.0, 100.0)),
            2
        );
    }

    #[test]
    fn retained_process_monitor_observes_same_pid_same_binary_exec() {
        let fixture = format!(
            "amc-phase0-note-exec-{}-{}",
            std::process::id(),
            unix_time_ms_now()
        );
        let ready = env::temp_dir().join(format!("{fixture}-ready"));
        let trigger = env::temp_dir().join(format!("{fixture}-trigger"));
        let mut child = Command::new("/bin/sh")
            .args([
                "-c",
                ": > \"$1\"; i=0; while [ ! -e \"$2\" ] && [ \"$i\" -lt 400 ]; do sleep 0.01; i=$((i + 1)); done; [ -e \"$2\" ] || exit 2; exec /bin/sh -c 'exit 0'",
                "amc-phase0-note-exec",
            ])
            .arg(&ready)
            .arg(&trigger)
            .spawn()
            .expect("same-binary exec fixture should start");
        // The child creates this marker from inside its shell image. Register
        // only afterwards so startup exec cannot masquerade as the deliberate
        // same-binary transition below.
        for _ in 0..400 {
            if ready.exists() {
                break;
            }
            thread::sleep(Duration::from_millis(5));
        }
        if !ready.exists() {
            let _ = child.kill();
            let _ = child.wait();
            panic!("same-binary exec fixture did not become ready");
        }
        let monitor = ProcessEventMonitor::register(child.id() as i32)
            .expect("retained process monitor should register");
        OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&trigger)
            .expect("exec fixture trigger should be unique");

        let observed = monitor
            .wait_for_identity_change(Duration::from_secs(2))
            .expect("process monitor should remain readable");
        let status = child.wait().expect("same-binary exec fixture should exit");
        let _ = fs::remove_file(&ready);
        let _ = fs::remove_file(&trigger);

        assert_eq!(observed, Some(ProcessIdentityEvent::Exec));
        assert!(status.success());
    }

    #[test]
    fn retained_process_monitor_refuses_exit_before_relaunch() {
        let fixture = format!(
            "amc-phase0-note-exit-{}-{}",
            std::process::id(),
            unix_time_ms_now()
        );
        let ready = env::temp_dir().join(format!("{fixture}-ready"));
        let trigger = env::temp_dir().join(format!("{fixture}-trigger"));
        let mut original = Command::new("/bin/sh")
            .args([
                "-c",
                ": > \"$1\"; i=0; while [ ! -e \"$2\" ] && [ \"$i\" -lt 400 ]; do sleep 0.01; i=$((i + 1)); done; [ -e \"$2\" ] || exit 2; exit 0",
                "amc-phase0-note-exit",
            ])
            .arg(&ready)
            .arg(&trigger)
            .spawn()
            .expect("original process fixture should start");
        // As above, exclude the spawn-time exec from the retained monitor's
        // event history before testing the deliberate process exit.
        for _ in 0..400 {
            if ready.exists() {
                break;
            }
            thread::sleep(Duration::from_millis(5));
        }
        if !ready.exists() {
            let _ = original.kill();
            let _ = original.wait();
            panic!("original process fixture did not become ready");
        }
        let original_pid = original.id() as i32;
        let monitor = ProcessEventMonitor::register(original_pid)
            .expect("retained process monitor should register");
        OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&trigger)
            .expect("exit fixture trigger should be unique");

        let deadline = Instant::now() + Duration::from_secs(2);
        let refusal = loop {
            match revalidate_process_event_monitor(&monitor) {
                Ok(()) if Instant::now() < deadline => thread::sleep(Duration::from_millis(5)),
                Ok(()) => panic!("process exit was not observed before the deadline"),
                Err(error) => break error,
            }
        };
        // Launch while the original remains unreaped so the kernel cannot
        // recycle its PID for this replacement fixture.
        let mut replacement = Command::new("/bin/sh")
            .args(["-c", "exit 0"])
            .spawn()
            .expect("replacement process fixture should start");
        let replacement_pid = replacement.id() as i32;
        let original_status = original.wait().expect("original fixture should exit");
        let replacement_status = replacement.wait().expect("replacement fixture should exit");
        let _ = fs::remove_file(&ready);
        let _ = fs::remove_file(&trigger);

        assert_eq!(refusal, "saved target process exited before dispatch");
        assert!(original_status.success());
        assert!(replacement_status.success());
        assert_ne!(replacement_pid, original_pid);
    }
}
