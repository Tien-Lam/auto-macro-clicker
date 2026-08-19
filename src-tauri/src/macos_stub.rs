use std::{marker::PhantomData, sync::Arc};

use parking_lot::Mutex;
use tauri::AppHandle;

use crate::{
    model::{InputStep, TargetSpec, TargetWindow},
    platform::{
        InputBackend, PermissionBackend, PlatformPayloadBackend, RecorderBackend, TargetBackend,
    },
    schema_v2::{
        validate_backend_platform_payload, MacroPlatform, SchemaV2InputStep,
        SchemaV2PlatformPayload, SchemaV2TargetSpec, SchemaV2WindowTarget,
    },
};

const UNAVAILABLE: &str =
    "macOS native input is unavailable until the macOS backend is implemented";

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
    Unavailable { reason: String },
}

impl PermissionBackend for Backend {
    type Permission = NativePermission;
    type Status = NativePermissionStatus;

    fn permission_status(&self, _permission: &NativePermission) -> Result<Self::Status, String> {
        Ok(NativePermissionStatus::Unavailable {
            reason: UNAVAILABLE.into(),
        })
    }

    fn request_permission(&self, _permission: &NativePermission) -> Result<Self::Status, String> {
        Err(format!(
            "{UNAVAILABLE}; permission requests are not enabled"
        ))
    }
}

impl TargetBackend for Backend {
    type Target = SchemaV2TargetSpec;
    type ListedTarget = SchemaV2WindowTarget;
    type Step = SchemaV2InputStep;

    fn list_targets(&self) -> Result<Vec<Self::ListedTarget>, String> {
        Err(format!("{UNAVAILABLE}; target listing is disabled"))
    }

    fn focus_and_verify(&self, _target: &Self::Target) -> Result<(), String> {
        Err(format!("{UNAVAILABLE}; target focus is disabled"))
    }

    fn verify_before_step(&self, _target: &Self::Target, _step: &Self::Step) -> Result<(), String> {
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
    ) -> Result<bool, String> {
        Err(format!("{UNAVAILABLE}; dispatch is disabled"))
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
        Err(format!("{UNAVAILABLE}; target listing is disabled"))
    }

    fn focus_and_verify(&self, _target: &Self::Target) -> Result<(), String> {
        Err(format!("{UNAVAILABLE}; target focus is disabled"))
    }

    fn verify_before_step(&self, _target: &Self::Target, _step: &Self::Step) -> Result<(), String> {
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
    ) -> Result<bool, String> {
        Err(format!("{UNAVAILABLE}; dispatch is disabled"))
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

    pub fn start(&self, app: AppHandle, macro_id: String) -> Result<String, String> {
        RecorderBackend::start(self, app, macro_id)
    }

    pub fn capture_for_finalization(&self, expected_macro_id: &str) -> Result<Vec<S>, String> {
        RecorderBackend::capture_for_finalization(self, expected_macro_id)
    }

    pub fn complete_finalization(&self) {
        RecorderBackend::complete_finalization(self);
    }

    pub fn discard(&self) -> Result<(), String> {
        self.discard_active().map(|_| ())
    }

    pub fn discard_active(&self) -> Result<bool, String> {
        RecorderBackend::discard_active(self)
    }

    pub fn is_active(&self) -> bool {
        RecorderBackend::is_active(self)
    }

    pub fn active_session_id(&self) -> Option<String> {
        RecorderBackend::active_session_id(self)
    }

    pub fn preview_steps_for(&self, expected_macro_id: &str) -> Result<Vec<S>, String> {
        RecorderBackend::preview_steps_for(self, expected_macro_id)
    }
}

impl<S> RecorderBackend for UnavailableRecorder<S> {
    type Step = S;

    fn start(&self, _app: AppHandle, _macro_id: String) -> Result<String, String> {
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
