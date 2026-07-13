#[cfg(windows)]
#[path = "windows_impl.rs"]
mod windows_impl;

#[cfg(windows)]
pub use windows_impl::*;

#[cfg(not(windows))]
mod fallback {
    use std::sync::Arc;

    use parking_lot::Mutex;
    use tauri::AppHandle;

    use crate::model::{InputStep, TargetSpec, TargetWindow};

    #[derive(Clone, Default)]
    pub struct Recorder {
        active: Arc<Mutex<bool>>,
    }

    impl Recorder {
        pub fn new() -> Self {
            Self::default()
        }

        pub fn start(&self, _app: AppHandle, _macro_id: String) -> Result<String, String> {
            Err("recording is only implemented on Windows in v1".into())
        }

        pub fn capture_for_finalization(
            &self,
            _expected_macro_id: &str,
        ) -> Result<Vec<InputStep>, String> {
            *self.active.lock() = false;
            Err("recording is only implemented on Windows in v1".into())
        }

        pub fn complete_finalization(&self) {}

        pub fn discard(&self) -> Result<(), String> {
            self.discard_active().map(|_| ())
        }

        pub fn discard_active(&self) -> Result<bool, String> {
            let mut active = self.active.lock();
            let was_active = *active;
            *active = false;
            Ok(was_active)
        }

        pub fn is_active(&self) -> bool {
            *self.active.lock()
        }

        pub fn active_session_id(&self) -> Option<String> {
            None
        }

        pub fn preview_steps_for(
            &self,
            _expected_macro_id: &str,
        ) -> Result<Vec<InputStep>, String> {
            Ok(Vec::new())
        }
    }

    pub fn list_targets() -> Result<Vec<TargetWindow>, String> {
        Ok(Vec::new())
    }

    pub fn focus_target(_target: &TargetSpec) -> Result<(), String> {
        Ok(())
    }

    pub fn before_play_step(_target: &TargetSpec, _step: &InputStep) -> Result<(), String> {
        Ok(())
    }

    pub fn play_step(
        _target: &TargetSpec,
        _step: &InputStep,
        _is_cancelled: impl Fn() -> bool,
    ) -> Result<bool, String> {
        Err("input replay is only implemented on Windows in v1".into())
    }

    pub fn release_step(_step: &InputStep) -> Result<(), String> {
        Err("input replay is only implemented on Windows in v1".into())
    }
}

#[cfg(not(windows))]
pub use fallback::*;
