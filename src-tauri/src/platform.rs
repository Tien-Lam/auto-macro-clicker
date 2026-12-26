use std::sync::Arc;

#[cfg(not(target_os = "macos"))]
use std::sync::atomic::AtomicU64;

use crate::lifecycle::CallbackIngress;
use crate::model::{
    CapabilityRequestKind, InputStep, PermissionCapability, PermissionCapabilityState,
    SecureInputCapability, TargetSpec, TargetWindow, UserSessionCapability,
};
use crate::schema_v2::SchemaV2PlatformPayload;
#[cfg(target_os = "macos")]
use crate::schema_v2::SchemaV2WindowTarget;
use tauri::AppHandle;

#[cfg(not(target_os = "macos"))]
use crate::model::{SecureInputState, UserSessionState};

pub(crate) type UnsafeTransitionHandler = Arc<dyn Fn(String) + Send + Sync>;
pub(crate) type PermissionLossHandler = Arc<dyn Fn(String) + Send + Sync>;
pub(crate) type CapabilityChangedHandler = Arc<dyn Fn() + Send + Sync>;

pub(crate) struct EnvironmentCapabilitySnapshot {
    pub(crate) revision: u64,
    pub(crate) recording: PermissionCapability,
    pub(crate) input_posting: PermissionCapability,
    pub(crate) target_control: PermissionCapability,
    pub(crate) secure_input: SecureInputCapability,
    pub(crate) user_session: UserSessionCapability,
}

/// Permission mechanics deliberately keep their backend-native request and
/// status payloads. Capability policy maps them into the shared IPC model.
#[allow(dead_code)] // Consumed when the capability IPC maps native permission state.
pub(crate) trait PermissionBackend {
    type Permission;
    type Status;

    fn permission_status(&self, permission: &Self::Permission) -> Result<Self::Status, String>;
    fn request_permission(&self, permission: &Self::Permission) -> Result<Self::Status, String>;
}

/// Recorder mechanics only. Native callbacks receive only a non-blocking,
/// capacity-bounded preview ingress; AppHandle access, session ownership,
/// record/play exclusion, stale command rejection, persistence, renderer
/// emission, and finalization policy stay in shared Rust.
pub(crate) trait RecorderBackend {
    type Step;

    fn start(
        &self,
        macro_id: String,
        preview: CallbackIngress<Self::Step>,
        interruption: CallbackIngress<String>,
    ) -> Result<String, String>;
    /// Stops native capture and retains the captured draft until shared policy
    /// explicitly completes finalization or discards it.
    fn capture_for_finalization(
        &self,
        expected_macro_id: &str,
        expected_session_id: &str,
    ) -> Result<Vec<Self::Step>, String>;
    fn complete_finalization(&self);
    fn discard_active(&self) -> Result<bool, String>;
    fn shutdown(&self) -> Result<(), String>;
    fn is_active(&self) -> bool;
    /// Confirms native capture teardown completed and the backend owns a draft
    /// awaiting explicit shared-policy commit or discard.
    fn has_retained_draft(&self) -> bool;
    fn active_session_id(&self) -> Option<String>;
    /// Why capture ended before the user finished it, when the backend stopped
    /// it on its own and kept the draft.
    fn interrupted_reason(&self) -> Option<String> {
        None
    }
    fn preview_steps_for(&self, expected_macro_id: &str) -> Result<Vec<Self::Step>, String>;
}

/// Target mechanics retain the concrete target type at the boundary. Backends
/// must reject target payloads that they do not own.
pub(crate) trait TargetBackend {
    type Target;
    type ListedTarget;
    type Step;

    fn list_targets(&self) -> Result<Vec<Self::ListedTarget>, String>;
    fn focus_and_verify(&self, target: &Self::Target) -> Result<(), String>;
    fn verify_before_step(&self, target: &Self::Target, step: &Self::Step) -> Result<(), String>;
}

/// Dispatch and unconditional release are separate so shared cancellation and
/// held-input policy can always attempt cleanup after a backend failure.
pub(crate) trait InputBackend {
    type Target;
    type Step;

    fn dispatch(
        &self,
        target: &Self::Target,
        step: &Self::Step,
        is_cancelled: &dyn Fn() -> bool,
    ) -> Result<bool, DispatchError>;
    fn release_held(&self, step: &Self::Step) -> Result<(), String>;
}

/// Classifies whether a failed native dispatch could have inserted an input.
/// Shared held-input cleanup must only synthesize a matching release when the
/// backend cannot prove that the corresponding down was never inserted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum DispatchError {
    DefinitelyNotDispatched(String),
    MayHaveDispatched(String),
}

impl DispatchError {
    pub(crate) fn definitely_not_dispatched(message: impl Into<String>) -> Self {
        Self::DefinitelyNotDispatched(message.into())
    }

    #[allow(dead_code)] // Required by future multi-event native backends.
    pub(crate) fn may_have_dispatched(message: impl Into<String>) -> Self {
        Self::MayHaveDispatched(message.into())
    }

    pub(crate) fn may_require_release(&self) -> bool {
        matches!(self, Self::MayHaveDispatched(_))
    }

    pub(crate) fn into_message(self) -> String {
        match self {
            Self::DefinitelyNotDispatched(message) | Self::MayHaveDispatched(message) => message,
        }
    }
}

/// Schema-v2 native payload validation happens before any backend-specific
/// interpretation. Unsupported hosts reject both known platform variants.
pub(crate) trait PlatformPayloadBackend {
    fn validate_platform_payload(&self, payload: &SchemaV2PlatformPayload) -> Result<(), String>;
}

/// Hotkey mechanics are implemented by the cfg-selected runtime in
/// `triggers.rs`; revision, activation, and stale-event policy remain shared.
pub(crate) trait HotkeyBackend {
    type Binding;
    type RefreshOutcome;
    type Health;

    fn refresh(&self, bindings: Vec<Self::Binding>) -> Result<Self::RefreshOutcome, String>;
    fn health(&self) -> Self::Health;
    fn shutdown(&self) -> Result<(), String>;
}

#[cfg(windows)]
#[path = "windows_impl.rs"]
mod selected;

#[cfg(target_os = "macos")]
#[path = "macos_impl.rs"]
mod selected;

#[cfg(not(any(windows, target_os = "macos")))]
#[path = "unsupported_impl.rs"]
mod selected;

#[cfg(all(test, not(target_os = "macos")))]
#[allow(dead_code)]
#[path = "macos_impl.rs"]
mod macos_contract_for_test;

#[cfg(all(test, target_os = "macos"))]
use selected as macos_contract_for_test;

#[cfg(all(test, any(windows, target_os = "macos")))]
#[allow(dead_code)]
#[path = "unsupported_impl.rs"]
mod unsupported_contract_for_test;

#[cfg(all(test, not(any(windows, target_os = "macos"))))]
use selected as unsupported_contract_for_test;

pub use selected::Recorder;
pub(crate) use selected::{NativePermission, NativePermissionStatus};

#[cfg(target_os = "macos")]
pub(crate) use selected::Environment;

#[cfg(not(target_os = "macos"))]
pub(crate) struct Environment;

#[cfg(not(target_os = "macos"))]
impl Environment {
    pub(crate) fn new(
        _app: AppHandle,
        _revision: Arc<AtomicU64>,
        _unsafe_transition: UnsafeTransitionHandler,
        _permission_loss: PermissionLossHandler,
        _capability_changed: CapabilityChangedHandler,
    ) -> Self {
        Self
    }

    pub(crate) fn shutdown(&self) -> Result<(), String> {
        Ok(())
    }
}

fn backend() -> selected::Backend {
    selected::Backend
}

#[cfg(windows)]
fn legacy_backend() -> selected::Backend {
    selected::Backend
}

#[cfg(not(windows))]
fn legacy_backend() -> selected::LegacyBackend {
    selected::LegacyBackend
}

fn permission_status_with<B: PermissionBackend>(
    backend: &B,
    permission: &B::Permission,
) -> Result<B::Status, String> {
    backend.permission_status(permission)
}

fn request_permission_with<B: PermissionBackend>(
    backend: &B,
    permission: &B::Permission,
) -> Result<B::Status, String> {
    backend.request_permission(permission)
}

fn list_targets_with<B: TargetBackend>(backend: &B) -> Result<Vec<B::ListedTarget>, String> {
    backend.list_targets()
}

fn focus_target_with<B: TargetBackend>(backend: &B, target: &B::Target) -> Result<(), String> {
    backend.focus_and_verify(target)
}

fn before_play_step_with<B: TargetBackend>(
    backend: &B,
    target: &B::Target,
    step: &B::Step,
) -> Result<(), String> {
    backend.verify_before_step(target, step)
}

fn play_step_with<B: InputBackend>(
    backend: &B,
    target: &B::Target,
    step: &B::Step,
    is_cancelled: &dyn Fn() -> bool,
) -> Result<bool, DispatchError> {
    backend.dispatch(target, step, is_cancelled)
}

fn release_step_with<B: InputBackend>(backend: &B, step: &B::Step) -> Result<(), String> {
    backend.release_held(step)
}

fn validate_platform_payload_with<B: PlatformPayloadBackend>(
    backend: &B,
    payload: &SchemaV2PlatformPayload,
) -> Result<(), String> {
    backend.validate_platform_payload(payload)
}

pub(crate) fn shutdown_recorder<R: RecorderBackend>(recorder: &R) -> Result<(), String> {
    recorder.shutdown()
}

pub(crate) fn start_recorder<R: RecorderBackend>(
    recorder: &R,
    macro_id: String,
    preview: CallbackIngress<R::Step>,
    interruption: CallbackIngress<String>,
) -> Result<String, String> {
    recorder.start(macro_id, preview, interruption)
}

pub(crate) fn capture_recording<R: RecorderBackend>(
    recorder: &R,
    expected_macro_id: &str,
    expected_session_id: &str,
) -> Result<Vec<R::Step>, String> {
    recorder.capture_for_finalization(expected_macro_id, expected_session_id)
}

pub(crate) fn complete_recording<R: RecorderBackend>(recorder: &R) {
    recorder.complete_finalization();
}

pub(crate) fn discard_recording<R: RecorderBackend>(recorder: &R) -> Result<bool, String> {
    recorder.discard_active()
}

pub(crate) fn recorder_is_active<R: RecorderBackend>(recorder: &R) -> bool {
    recorder.is_active()
}

pub(crate) fn recorder_has_retained_draft<R: RecorderBackend>(recorder: &R) -> bool {
    recorder.has_retained_draft()
}

pub(crate) fn recorder_session_id<R: RecorderBackend>(recorder: &R) -> Option<String> {
    recorder.active_session_id()
}

pub(crate) fn recorder_interrupted_reason<R: RecorderBackend>(recorder: &R) -> Option<String> {
    recorder.interrupted_reason()
}

/// The window that a captured recording was made in, if it was only one.
#[cfg(windows)]
pub(crate) fn recorded_window(recorder: &Recorder) -> Option<TargetSpec> {
    recorder.recorded_window()
}

#[cfg(not(windows))]
pub(crate) fn recorded_window(_recorder: &Recorder) -> Option<TargetSpec> {
    None
}

pub(crate) fn preview_recording<R: RecorderBackend>(
    recorder: &R,
    expected_macro_id: &str,
) -> Result<Vec<R::Step>, String> {
    recorder.preview_steps_for(expected_macro_id)
}

pub(crate) fn refresh_hotkeys<H: HotkeyBackend>(
    hotkeys: &H,
    bindings: Vec<H::Binding>,
) -> Result<H::RefreshOutcome, String> {
    hotkeys.refresh(bindings)
}

pub(crate) fn hotkey_health<H: HotkeyBackend>(hotkeys: &H) -> H::Health {
    hotkeys.health()
}

pub(crate) fn shutdown_hotkeys<H: HotkeyBackend>(hotkeys: &H) -> Result<(), String> {
    hotkeys.shutdown()
}

pub(crate) fn permission_status(
    permission: &NativePermission,
) -> Result<NativePermissionStatus, String> {
    permission_status_with(&backend(), permission)
}

pub(crate) fn request_permission(
    permission: &NativePermission,
) -> Result<NativePermissionStatus, String> {
    request_permission_with(&backend(), permission)
}

#[cfg(windows)]
fn native_permission(capability: CapabilityRequestKind) -> NativePermission {
    match capability {
        CapabilityRequestKind::Recording => NativePermission::Recorder,
        CapabilityRequestKind::InputPosting => NativePermission::InputPosting,
        CapabilityRequestKind::TargetControl => NativePermission::TargetControl,
    }
}

#[cfg(target_os = "macos")]
fn native_permission(capability: CapabilityRequestKind) -> NativePermission {
    match capability {
        CapabilityRequestKind::Recording => NativePermission::InputMonitoring,
        CapabilityRequestKind::InputPosting => NativePermission::EventPosting,
        CapabilityRequestKind::TargetControl => NativePermission::Accessibility,
    }
}

#[cfg(not(any(windows, target_os = "macos")))]
fn native_permission(_capability: CapabilityRequestKind) -> NativePermission {
    NativePermission::NativeInput
}

#[cfg(windows)]
fn map_native_permission_status(_status: NativePermissionStatus) -> PermissionCapability {
    PermissionCapability::new(PermissionCapabilityState::Available, None)
}

#[cfg(target_os = "macos")]
fn map_native_permission_status(status: NativePermissionStatus) -> PermissionCapability {
    match status {
        NativePermissionStatus::Available => {
            PermissionCapability::new(PermissionCapabilityState::Available, None)
        }
        NativePermissionStatus::NotGranted { reason } => {
            PermissionCapability::new(PermissionCapabilityState::NotGranted, Some(reason))
        }
    }
}

#[cfg(not(any(windows, target_os = "macos")))]
fn map_native_permission_status(status: NativePermissionStatus) -> PermissionCapability {
    match status {
        NativePermissionStatus::Unsupported { reason } => {
            PermissionCapability::new(PermissionCapabilityState::Error, Some(reason))
        }
    }
}

fn permission_error(error: String) -> PermissionCapability {
    PermissionCapability::new(PermissionCapabilityState::Error, Some(error))
}

pub(crate) fn capability_status(capability: CapabilityRequestKind) -> PermissionCapability {
    permission_status(&native_permission(capability))
        .map(map_native_permission_status)
        .unwrap_or_else(permission_error)
}

pub(crate) fn request_capability(capability: CapabilityRequestKind) -> PermissionCapability {
    request_permission(&native_permission(capability))
        .map(map_native_permission_status)
        .unwrap_or_else(permission_error)
}

#[cfg(target_os = "macos")]
pub(crate) fn open_capability_settings(
    app: &AppHandle,
    capability: CapabilityRequestKind,
) -> Result<(), String> {
    selected::open_permission_settings(app, native_permission(capability))
}

#[cfg(not(target_os = "macos"))]
pub(crate) fn open_capability_settings(
    _app: &AppHandle,
    _capability: CapabilityRequestKind,
) -> Result<(), String> {
    Err("native permission settings are only available on macOS".into())
}

#[cfg(target_os = "macos")]
pub(crate) fn environment_capabilities(
    environment: &Environment,
    _fallback_revision: u64,
) -> EnvironmentCapabilitySnapshot {
    environment.capability_snapshot()
}

#[cfg(target_os = "macos")]
pub(crate) fn refresh_environment_permissions(environment: &Environment) {
    environment.refresh_permissions();
}

#[cfg(not(target_os = "macos"))]
pub(crate) fn refresh_environment_permissions(_environment: &Environment) {}

#[cfg(windows)]
pub(crate) fn environment_capabilities(
    _environment: &Environment,
    fallback_revision: u64,
) -> EnvironmentCapabilitySnapshot {
    EnvironmentCapabilitySnapshot {
        revision: fallback_revision,
        recording: capability_status(CapabilityRequestKind::Recording),
        input_posting: capability_status(CapabilityRequestKind::InputPosting),
        target_control: capability_status(CapabilityRequestKind::TargetControl),
        secure_input: SecureInputCapability::new(SecureInputState::Clear, None),
        user_session: UserSessionCapability::new(UserSessionState::Active, None),
    }
}

#[cfg(not(any(windows, target_os = "macos")))]
pub(crate) fn environment_capabilities(
    _environment: &Environment,
    fallback_revision: u64,
) -> EnvironmentCapabilitySnapshot {
    EnvironmentCapabilitySnapshot {
        revision: fallback_revision,
        recording: capability_status(CapabilityRequestKind::Recording),
        input_posting: capability_status(CapabilityRequestKind::InputPosting),
        target_control: capability_status(CapabilityRequestKind::TargetControl),
        secure_input: SecureInputCapability::new(
            SecureInputState::Error,
            Some("Secure Input state is unsupported on this operating system".into()),
        ),
        user_session: UserSessionCapability::new(
            UserSessionState::Error,
            Some("user session state is unsupported on this operating system".into()),
        ),
    }
}

pub fn list_targets() -> Result<Vec<TargetWindow>, String> {
    list_targets_with(&legacy_backend())
}

#[cfg(target_os = "macos")]
pub(crate) fn select_macos_target(
    environment: &Environment,
    discovery_target_id: String,
) -> Result<(String, SchemaV2WindowTarget), String> {
    let selection = environment.select_target(discovery_target_id)?;
    Ok((selection.label, selection.target))
}

pub fn focus_target(target: &TargetSpec) -> Result<(), String> {
    focus_target_with(&legacy_backend(), target)
}

/// Which window has the keyboard, as seen from a run into `target`.
#[cfg(windows)]
pub(crate) fn front_window(target: &TargetSpec) -> crate::run_watch::Front {
    selected::front_window(target)
}

#[cfg(not(windows))]
pub(crate) fn front_window(_target: &TargetSpec) -> crate::run_watch::Front {
    crate::run_watch::Front::Target
}

#[cfg(windows)]
pub(crate) fn verify_target_in_front(target: &TargetSpec) -> Result<(), String> {
    selected::verify_target_in_front(target)
}

#[cfg(windows)]
pub(crate) fn wait_for_restored_target(cancelled: &dyn Fn() -> bool) -> Result<(), String> {
    selected::wait_for_restored_target(cancelled)
}

pub fn before_play_step(target: &TargetSpec, step: &InputStep) -> Result<(), String> {
    before_play_step_with(&legacy_backend(), target, step)
}

pub fn play_step(
    target: &TargetSpec,
    step: &InputStep,
    is_cancelled: impl Fn() -> bool,
) -> Result<bool, DispatchError> {
    play_step_with(&legacy_backend(), target, step, &is_cancelled)
}

/// Where the pointer is now, in the coordinates that pointer steps use.
#[cfg(windows)]
pub(crate) fn pointer_position() -> Result<(i32, i32), String> {
    selected::cursor_position()
}

#[cfg(not(windows))]
pub(crate) fn pointer_position() -> Result<(i32, i32), String> {
    Err("clicking at the current pointer position is not available on this platform".into())
}

/// Whether the pointer is not yet in the chosen window. Without one: whether it is
/// on this app, the taskbar or another way to switch apps.
#[cfg(windows)]
pub(crate) fn pointer_on_the_way(target: &TargetSpec) -> bool {
    selected::pointer_on_the_way(target)
}

#[cfg(not(windows))]
pub(crate) fn pointer_on_the_way(_target: &TargetSpec) -> bool {
    false
}

/// Where the pointer stops when it is sent to `point`: on the nearest screen.
#[cfg(windows)]
pub(crate) fn nearest_screen_point(point: (i32, i32)) -> (i32, i32) {
    selected::nearest_screen_point(point)
}

#[cfg(not(windows))]
pub(crate) fn nearest_screen_point(point: (i32, i32)) -> (i32, i32) {
    point
}

/// Like `play_step`, for a pointer action whose position came from the pointer
/// itself. The user may be moving it, so that is not a reason to refuse.
/// `pointer` gets the position that it had at dispatch.
#[cfg(windows)]
pub(crate) fn play_step_at_pointer(
    target: &TargetSpec,
    step: &InputStep,
    pointer: &mut crate::run_settings::AtPointer,
    is_cancelled: &dyn Fn() -> bool,
) -> Result<bool, DispatchError> {
    selected::play_step_at_pointer(target, step, pointer, is_cancelled)
        .map_err(DispatchError::definitely_not_dispatched)
}

#[cfg(not(windows))]
pub(crate) fn play_step_at_pointer(
    target: &TargetSpec,
    step: &InputStep,
    _pointer: &mut crate::run_settings::AtPointer,
    is_cancelled: &dyn Fn() -> bool,
) -> Result<bool, DispatchError> {
    play_step(target, step, is_cancelled)
}

pub fn release_step(step: &InputStep) -> Result<(), String> {
    release_step_with(&legacy_backend(), step)
}

#[allow(dead_code)] // Used when current schema-v2 profiles become dispatchable.
pub(crate) fn validate_platform_payload(payload: &SchemaV2PlatformPayload) -> Result<(), String> {
    validate_platform_payload_with(&backend(), payload)
}

#[cfg(all(
    target_os = "macos",
    any(feature = "native-test-harness", feature = "macos-final-candidate")
))]
pub(crate) use selected::current_display_topology_for_native_test;
#[cfg(all(windows, feature = "native-test-harness"))]
pub(crate) use selected::process_identity_for_native_test;
#[cfg(all(test, windows))]
pub(crate) use selected::with_background_target;
#[cfg(all(target_os = "macos", feature = "macos-final-candidate"))]
pub(crate) use selected::{
    current_app_active_for_final_candidate, current_own_window_ids_for_final_candidate,
    window_owner_for_final_candidate,
};

#[cfg(test)]
mod tests {
    use std::{
        sync::{Arc, Mutex},
        time::Duration,
    };

    use super::*;

    fn test_step() -> InputStep {
        InputStep::Wait {
            id: "step".into(),
            enabled: true,
            delay_ms: 0,
            duration_ms: 1,
        }
    }

    #[derive(Clone, Default)]
    struct InjectedBackend {
        delay: Option<Duration>,
        permission_error: Option<String>,
        identity_error: Option<String>,
        dispatch_error: Option<String>,
        cleanup_error: Option<String>,
        calls: Arc<Mutex<Vec<&'static str>>>,
    }

    impl PermissionBackend for InjectedBackend {
        type Permission = ();
        type Status = ();

        fn permission_status(&self, _permission: &()) -> Result<(), String> {
            self.calls.lock().unwrap().push("permission");
            self.permission_error.clone().map_or(Ok(()), Err)
        }

        fn request_permission(&self, _permission: &()) -> Result<(), String> {
            self.calls.lock().unwrap().push("request");
            self.permission_error.clone().map_or(Ok(()), Err)
        }
    }

    impl TargetBackend for InjectedBackend {
        type Target = ();
        type ListedTarget = ();
        type Step = InputStep;

        fn list_targets(&self) -> Result<Vec<()>, String> {
            Ok(Vec::new())
        }

        fn focus_and_verify(&self, _target: &()) -> Result<(), String> {
            self.calls.lock().unwrap().push("identity");
            self.identity_error.clone().map_or(Ok(()), Err)
        }

        fn verify_before_step(&self, target: &(), _step: &InputStep) -> Result<(), String> {
            self.focus_and_verify(target)
        }
    }

    impl InputBackend for InjectedBackend {
        type Target = ();
        type Step = InputStep;

        fn dispatch(
            &self,
            _target: &(),
            _step: &InputStep,
            is_cancelled: &dyn Fn() -> bool,
        ) -> Result<bool, DispatchError> {
            self.calls.lock().unwrap().push("dispatch");
            if let Some(delay) = self.delay {
                std::thread::sleep(delay);
            }
            if is_cancelled() {
                return Ok(false);
            }
            self.dispatch_error.clone().map_or(Ok(true), |error| {
                Err(DispatchError::may_have_dispatched(error))
            })
        }

        fn release_held(&self, _step: &InputStep) -> Result<(), String> {
            self.calls.lock().unwrap().push("cleanup");
            self.cleanup_error.clone().map_or(Ok(()), Err)
        }
    }

    impl PlatformPayloadBackend for InjectedBackend {
        fn validate_platform_payload(
            &self,
            _payload: &SchemaV2PlatformPayload,
        ) -> Result<(), String> {
            Ok(())
        }
    }

    #[derive(Default)]
    struct InjectedRecorder {
        capture_error: Option<String>,
        cleanup_error: Option<String>,
        draft_retained: bool,
    }

    impl RecorderBackend for InjectedRecorder {
        type Step = InputStep;

        fn start(
            &self,
            _macro_id: String,
            _preview: CallbackIngress<InputStep>,
            _interruption: CallbackIngress<String>,
        ) -> Result<String, String> {
            Ok("session".into())
        }

        fn capture_for_finalization(
            &self,
            _macro_id: &str,
            session_id: &str,
        ) -> Result<Vec<InputStep>, String> {
            if session_id != "session" {
                return Err("recording session changed".into());
            }
            self.capture_error.clone().map_or(Ok(Vec::new()), Err)
        }

        fn complete_finalization(&self) {}

        fn discard_active(&self) -> Result<bool, String> {
            self.cleanup_error.clone().map_or(Ok(true), Err)
        }

        fn shutdown(&self) -> Result<(), String> {
            self.cleanup_error.clone().map_or(Ok(()), Err)
        }

        fn is_active(&self) -> bool {
            true
        }

        fn has_retained_draft(&self) -> bool {
            self.draft_retained
        }

        fn active_session_id(&self) -> Option<String> {
            Some("session".into())
        }

        fn preview_steps_for(&self, macro_id: &str) -> Result<Vec<InputStep>, String> {
            self.capture_for_finalization(macro_id, "session")
        }
    }

    #[derive(Default)]
    struct InjectedHotkeys {
        refresh_error: Option<String>,
        shutdown_error: Option<String>,
    }

    impl HotkeyBackend for InjectedHotkeys {
        type Binding = String;
        type RefreshOutcome = ();
        type Health = &'static str;

        fn refresh(&self, _bindings: Vec<String>) -> Result<(), String> {
            self.refresh_error.clone().map_or(Ok(()), Err)
        }

        fn health(&self) -> &'static str {
            "healthy"
        }

        fn shutdown(&self) -> Result<(), String> {
            self.shutdown_error.clone().map_or(Ok(()), Err)
        }
    }

    #[test]
    fn contracts_expose_injected_permission_identity_dispatch_and_cleanup_failures() {
        let backend = InjectedBackend {
            permission_error: Some("permission revoked".into()),
            identity_error: Some("target identity changed".into()),
            dispatch_error: Some("dispatch refused".into()),
            cleanup_error: Some("release failed".into()),
            ..Default::default()
        };
        let step = test_step();

        assert_eq!(
            permission_status_with(&backend, &()),
            Err("permission revoked".into())
        );
        assert_eq!(
            request_permission_with(&backend, &()),
            Err("permission revoked".into())
        );
        assert_eq!(
            focus_target_with(&backend, &()),
            Err("target identity changed".into())
        );
        assert_eq!(
            play_step_with(&backend, &(), &step, &|| false),
            Err(DispatchError::MayHaveDispatched("dispatch refused".into()))
        );
        assert_eq!(
            release_step_with(&backend, &step),
            Err("release failed".into())
        );
        assert_eq!(
            *backend.calls.lock().unwrap(),
            vec!["permission", "request", "identity", "dispatch", "cleanup"],
        );
    }

    #[test]
    fn dispatch_contract_observes_injected_timing_and_cancellation() {
        let backend = InjectedBackend {
            delay: Some(Duration::from_millis(1)),
            ..Default::default()
        };
        let step = test_step();

        assert!(!play_step_with(&backend, &(), &step, &|| true).unwrap());
        assert_eq!(*backend.calls.lock().unwrap(), vec!["dispatch"]);
    }

    #[test]
    fn recorder_and_hotkey_contracts_expose_capture_refresh_and_shutdown_failures() {
        let recorder = InjectedRecorder {
            capture_error: Some("capture failed".into()),
            cleanup_error: Some("recorder cleanup failed".into()),
            draft_retained: false,
        };
        let hotkeys = InjectedHotkeys {
            refresh_error: Some("hotkey refresh failed".into()),
            shutdown_error: Some("hotkey cleanup failed".into()),
        };

        assert_eq!(
            recorder
                .capture_for_finalization("macro", "session")
                .unwrap_err(),
            "capture failed"
        );
        assert_eq!(
            shutdown_recorder(&recorder),
            Err("recorder cleanup failed".into())
        );
        assert_eq!(
            refresh_hotkeys(&hotkeys, vec!["Ctrl+Alt+K".into()]),
            Err("hotkey refresh failed".into())
        );
        assert_eq!(hotkey_health(&hotkeys), "healthy");
        assert_eq!(
            shutdown_hotkeys(&hotkeys),
            Err("hotkey cleanup failed".into())
        );
    }

    #[test]
    fn recorder_boundary_requires_session_identity_for_finalization() {
        let recorder = InjectedRecorder::default();

        assert!(capture_recording(&recorder, "macro", "session").is_ok());
        assert_eq!(
            capture_recording(&recorder, "macro", "stale-session").unwrap_err(),
            "recording session changed"
        );
    }

    #[test]
    fn macos_native_contract_keeps_schema_v2_target_and_step_semantics() {
        let backend = macos_contract_for_test::Backend;
        let target = crate::schema_v2::SchemaV2TargetSpec::Window {
            target: crate::schema_v2::SchemaV2WindowTarget::Macos {
                window_id: 1,
                process_id: 2,
                bundle_id: "com.example.Target".into(),
                executable_path: "/Applications/Target.app/Contents/MacOS/Target".into(),
                process_started_at: "2026-01-01T00:00:00Z".into(),
                user_session_id: "501".into(),
                title: "Target".into(),
            },
        };
        let step = crate::schema_v2::SchemaV2InputStep::Wait {
            id: "wait".into(),
            enabled: true,
            delay_ms: crate::schema_v2::JsonSafeU64::new(0).unwrap(),
            duration_ms: crate::schema_v2::JsonSafeU64::new(1).unwrap(),
        };

        // Permission refusal can precede the disabled-backend refusal.
        assert!(before_play_step_with(&backend, &target, &step).is_err());
        assert!(play_step_with(&backend, &target, &step, &|| false)
            .unwrap_err()
            .into_message()
            .contains("macOS"));
    }

    #[test]
    fn unsupported_contract_compiles_and_fails_closed_independently_of_host_cfg() {
        let legacy = unsupported_contract_for_test::LegacyBackend;
        let target = TargetSpec::Global;
        let step = test_step();

        assert!(list_targets_with(&legacy)
            .unwrap_err()
            .contains("unsupported"));
        assert!(focus_target_with(&legacy, &target)
            .unwrap_err()
            .contains("unsupported"));
        assert!(play_step_with(&legacy, &target, &step, &|| false)
            .unwrap_err()
            .into_message()
            .contains("unsupported"));
        assert!(release_step_with(&legacy, &step)
            .unwrap_err()
            .contains("unsupported"));
    }

    #[cfg(windows)]
    #[test]
    fn windows_maps_existing_native_behavior_to_available_capabilities() {
        let environment = Environment;
        assert_eq!(
            capability_status(CapabilityRequestKind::Recording).state,
            PermissionCapabilityState::Available
        );
        assert_eq!(
            environment_capabilities(&environment, 7).secure_input.state,
            SecureInputState::Clear
        );
        assert_eq!(
            environment_capabilities(&environment, 7).user_session.state,
            UserSessionState::Active
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn macos_native_permission_preflight_is_authoritative_and_nonprompting() {
        assert!(matches!(
            capability_status(CapabilityRequestKind::Recording).state,
            PermissionCapabilityState::Available | PermissionCapabilityState::NotGranted
        ));
        assert!(matches!(
            capability_status(CapabilityRequestKind::InputPosting).state,
            PermissionCapabilityState::Available | PermissionCapabilityState::NotGranted
        ));
        assert!(matches!(
            capability_status(CapabilityRequestKind::TargetControl).state,
            PermissionCapabilityState::Available | PermissionCapabilityState::NotGranted
        ));
    }

    #[cfg(not(any(windows, target_os = "macos")))]
    #[test]
    fn unsupported_host_capabilities_are_explicit_errors() {
        let environment = Environment;
        assert_eq!(
            capability_status(CapabilityRequestKind::Recording).state,
            PermissionCapabilityState::Error
        );
        assert_eq!(
            environment_capabilities(&environment, 7).secure_input.state,
            SecureInputState::Error
        );
        assert_eq!(
            environment_capabilities(&environment, 7).user_session.state,
            UserSessionState::Error
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn macos_uses_explicit_fail_closed_backend_instead_of_fallback() {
        let target = TargetSpec::Global;
        let step = test_step();

        let native_targets: Result<Vec<crate::schema_v2::SchemaV2WindowTarget>, String> =
            list_targets_with(&backend());
        assert!(native_targets
            .unwrap_err()
            .contains("native schema-v2 target selection is disabled"));
        assert!(focus_target(&target).is_err());
        assert!(before_play_step(&target, &step).is_err());
        assert!(play_step(&target, &step, || false)
            .unwrap_err()
            .into_message()
            .contains("dispatch is disabled"));
        assert!(release_step(&step).unwrap_err().contains("macOS"));

        let recorder = Recorder::new();
        let (preview, _receiver) = crate::lifecycle::bounded_callback_channel(1).unwrap();
        let (interruption, _interruption_receiver) =
            crate::lifecycle::bounded_callback_channel(1).unwrap();
        assert!(
            start_recorder(&recorder, "macro".into(), preview, interruption)
                .unwrap_err()
                .contains("recording is disabled")
        );

        let foreign_profile: crate::schema_v2::SchemaV2MacroProfile = serde_json::from_str(
            include_str!("../tests/fixtures/schema-v2-windows-profile.json"),
        )
        .unwrap();
        let foreign_payload = foreign_profile.platform_payload().unwrap();
        assert!(validate_platform_payload(&foreign_payload)
            .unwrap_err()
            .contains("refuses windows macro payload"));
    }
}
