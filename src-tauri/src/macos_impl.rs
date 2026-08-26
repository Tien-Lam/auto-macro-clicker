use std::{marker::PhantomData, sync::Arc};

use parking_lot::Mutex;

use crate::{
    lifecycle::CallbackIngress,
    model::{InputStep, TargetSpec, TargetWindow},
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

#[cfg(target_os = "macos")]
mod native_scaffolding {
    use std::{
        sync::{mpsc, Arc},
        thread::{self, JoinHandle},
        time::Duration,
    };

    use objc2::MainThreadMarker;
    use objc2_app_kit::NSApplication;
    use objc2_core_foundation::{kCFRunLoopDefaultMode, CFRunLoop};
    use parking_lot::Mutex;

    use crate::lifecycle::{
        run_on_main_thread_bounded, CancellationProbe, MainThreadBridgeOutcome,
    };

    const START_TIMEOUT: Duration = Duration::from_secs(2);
    const STOP_TIMEOUT: Duration = Duration::from_secs(2);
    const CONTROL_POLL_INTERVAL: Duration = Duration::from_millis(10);
    const RUN_LOOP_SLICE_SECONDS: f64 = 0.01;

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
        use super::NativeRunLoopThread;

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
    }
}
