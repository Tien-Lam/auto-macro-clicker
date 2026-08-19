use std::{convert::Infallible, marker::PhantomData, sync::Arc};

use parking_lot::Mutex;
use tauri::AppHandle;

use crate::{
    model::{InputStep, TargetSpec, TargetWindow},
    platform::{
        InputBackend, PermissionBackend, PlatformPayloadBackend, RecorderBackend, TargetBackend,
    },
    schema_v2::SchemaV2PlatformPayload,
};

const UNAVAILABLE: &str = "native input is unsupported on this operating system";

pub struct Backend;
pub struct LegacyBackend;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NativePermission {
    NativeInput,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NativePermissionStatus {
    Unsupported { reason: String },
}

impl PermissionBackend for Backend {
    type Permission = NativePermission;
    type Status = NativePermissionStatus;

    fn permission_status(&self, _permission: &NativePermission) -> Result<Self::Status, String> {
        Ok(NativePermissionStatus::Unsupported {
            reason: UNAVAILABLE.into(),
        })
    }

    fn request_permission(&self, _permission: &NativePermission) -> Result<Self::Status, String> {
        Err(UNAVAILABLE.into())
    }
}

impl TargetBackend for Backend {
    type Target = Infallible;
    type ListedTarget = Infallible;
    type Step = Infallible;

    fn list_targets(&self) -> Result<Vec<Self::ListedTarget>, String> {
        Err(UNAVAILABLE.into())
    }

    fn focus_and_verify(&self, _target: &Self::Target) -> Result<(), String> {
        Err(UNAVAILABLE.into())
    }

    fn verify_before_step(&self, _target: &Self::Target, _step: &Self::Step) -> Result<(), String> {
        Err(UNAVAILABLE.into())
    }
}

impl InputBackend for Backend {
    type Target = Infallible;
    type Step = Infallible;

    fn dispatch(
        &self,
        _target: &Self::Target,
        _step: &Self::Step,
        _is_cancelled: &dyn Fn() -> bool,
    ) -> Result<bool, String> {
        Err(UNAVAILABLE.into())
    }

    fn release_held(&self, _step: &Self::Step) -> Result<(), String> {
        Err(UNAVAILABLE.into())
    }
}

impl PlatformPayloadBackend for Backend {
    fn validate_platform_payload(&self, _payload: &SchemaV2PlatformPayload) -> Result<(), String> {
        Err(UNAVAILABLE.into())
    }
}

impl TargetBackend for LegacyBackend {
    type Target = TargetSpec;
    type ListedTarget = TargetWindow;
    type Step = InputStep;

    fn list_targets(&self) -> Result<Vec<Self::ListedTarget>, String> {
        Err(UNAVAILABLE.into())
    }

    fn focus_and_verify(&self, _target: &Self::Target) -> Result<(), String> {
        Err(UNAVAILABLE.into())
    }

    fn verify_before_step(&self, _target: &Self::Target, _step: &Self::Step) -> Result<(), String> {
        Err(UNAVAILABLE.into())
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
        Err(UNAVAILABLE.into())
    }

    fn release_held(&self, _step: &Self::Step) -> Result<(), String> {
        Err(UNAVAILABLE.into())
    }
}

#[derive(Clone)]
pub struct UnsupportedRecorder<S> {
    active: Arc<Mutex<bool>>,
    step: PhantomData<fn() -> S>,
}

impl<S> Default for UnsupportedRecorder<S> {
    fn default() -> Self {
        Self {
            active: Arc::new(Mutex::new(false)),
            step: PhantomData,
        }
    }
}

pub type Recorder = UnsupportedRecorder<InputStep>;

impl<S> UnsupportedRecorder<S> {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn start(&self, app: AppHandle, macro_id: String) -> Result<String, String> {
        RecorderBackend::start(self, app, macro_id)
    }
    pub fn capture_for_finalization(&self, id: &str) -> Result<Vec<S>, String> {
        RecorderBackend::capture_for_finalization(self, id)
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
    pub fn preview_steps_for(&self, id: &str) -> Result<Vec<S>, String> {
        RecorderBackend::preview_steps_for(self, id)
    }
}

impl<S> RecorderBackend for UnsupportedRecorder<S> {
    type Step = S;

    fn start(&self, _app: AppHandle, _macro_id: String) -> Result<String, String> {
        Err(UNAVAILABLE.into())
    }
    fn capture_for_finalization(&self, _id: &str) -> Result<Vec<S>, String> {
        *self.active.lock() = false;
        Err(UNAVAILABLE.into())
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
    fn preview_steps_for(&self, _id: &str) -> Result<Vec<S>, String> {
        Err(UNAVAILABLE.into())
    }
}
