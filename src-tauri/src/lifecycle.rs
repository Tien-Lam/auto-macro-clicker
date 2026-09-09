use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, SyncSender, TrySendError},
        Arc,
    },
    time::{Duration, Instant},
};

use parking_lot::Mutex;
use tauri::{AppHandle, Emitter};

use crate::model::{InputStep, RecordingEvent};

const CANCELLATION_POLL_INTERVAL: Duration = Duration::from_millis(5);
const MAX_MAIN_THREAD_OPERATION_TIMEOUT: Duration = Duration::from_secs(2);
const MAX_NATIVE_CALLBACK_QUEUE_CAPACITY: usize = 4_096;
const RECORDING_PREVIEW_QUEUE_CAPACITY: usize = 1_024;
const RECORDING_PREVIEW_STOP_TIMEOUT: Duration = Duration::from_secs(2);
const RECORDING_INTERRUPTION_QUEUE_CAPACITY: usize = 4;

pub(crate) type CancellationProbe = Arc<dyn Fn() -> bool + Send + Sync>;

pub(crate) trait MainThreadScheduler {
    fn schedule(&self, task: Box<dyn FnOnce() + Send>) -> Result<(), String>;
}

#[derive(Clone)]
#[allow(dead_code)] // Used as AppKit operations are added to the macOS backend.
pub(crate) struct MainThreadCommitGate {
    state: Arc<Mutex<MainThreadOperationState>>,
    cancelled: CancellationProbe,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MainThreadOperationState {
    Pending,
    Abandoned,
    Committing,
    Committed,
}

#[allow(dead_code)] // Used as AppKit operations are added to the macOS backend.
impl MainThreadCommitGate {
    pub(crate) fn is_cancelled(&self) -> bool {
        (self.cancelled)()
    }

    /// Performs the native state change atomically with the bridge's final
    /// abandonment decision. Preparatory work belongs outside this closure.
    pub(crate) fn commit<T>(
        &self,
        mutation: impl FnOnce() -> Result<T, String>,
    ) -> Result<T, String> {
        {
            let mut state = self.state.lock();
            if *state == MainThreadOperationState::Abandoned || (self.cancelled)() {
                *state = MainThreadOperationState::Abandoned;
                return Err("main-thread operation was cancelled before it committed".into());
            }
            if *state != MainThreadOperationState::Pending {
                return Err("main-thread operation attempted to commit more than once".into());
            }
            *state = MainThreadOperationState::Committing;
        }

        let result = mutation();
        *self.state.lock() = MainThreadOperationState::Committed;
        result
    }
}

#[derive(Debug)]
#[allow(dead_code)] // Pending is consumed as AppKit operations are enabled.
pub(crate) enum MainThreadBridgeOutcome<T> {
    Completed(T),
    /// The commit crossed its gate before cancellation/deadline. The caller
    /// must retain this handle and reconcile its eventual native result.
    Pending(PendingMainThreadOperation<T>),
}

#[derive(Debug)]
pub(crate) struct PendingMainThreadOperation<T> {
    result_rx: Receiver<Result<T, String>>,
}

#[allow(dead_code)] // Used as AppKit operations are added to the macOS backend.
impl<T> PendingMainThreadOperation<T> {
    pub(crate) fn try_result(&self) -> Result<Option<T>, String> {
        match self.result_rx.try_recv() {
            Ok(result) => result.map(Some),
            Err(mpsc::TryRecvError::Empty) => Ok(None),
            Err(mpsc::TryRecvError::Disconnected) => {
                Err("pending main-thread operation ended without a result".into())
            }
        }
    }

    pub(crate) fn wait(&self, timeout: Duration) -> Result<T, String> {
        if timeout.is_zero() || timeout > MAX_MAIN_THREAD_OPERATION_TIMEOUT {
            return Err("pending main-thread wait must be between zero and two seconds".into());
        }
        self.result_rx
            .recv_timeout(timeout)
            .map_err(|error| match error {
                mpsc::RecvTimeoutError::Timeout => {
                    "pending main-thread operation has not completed".to_string()
                }
                mpsc::RecvTimeoutError::Disconnected => {
                    "pending main-thread operation ended without a result".to_string()
                }
            })?
    }
}

impl MainThreadScheduler for AppHandle {
    fn schedule(&self, task: Box<dyn FnOnce() + Send>) -> Result<(), String> {
        self.run_on_main_thread(task)
            .map_err(|error| error.to_string())
    }
}

/// Runs one AppKit-bound operation through a bounded, cancellation-aware bridge.
///
/// The operation must remain short and must poll the supplied cancellation probe
/// before committing native state through `MainThreadCommitGate::commit`.
/// Timing, retries, and lifecycle policy stay in shared Rust rather than moving
/// into the main-thread callback.
#[allow(dead_code)] // Used as AppKit operations are added to the macOS backend.
pub(crate) fn run_on_main_thread_bounded<S, T, F>(
    scheduler: &S,
    timeout: Duration,
    cancelled: CancellationProbe,
    operation: F,
) -> Result<MainThreadBridgeOutcome<T>, String>
where
    S: MainThreadScheduler,
    T: Send + 'static,
    F: FnOnce(MainThreadCommitGate) -> Result<T, String> + Send + 'static,
{
    if timeout.is_zero() {
        return Err("main-thread operation timeout must be greater than zero".into());
    }
    if timeout > MAX_MAIN_THREAD_OPERATION_TIMEOUT {
        return Err("main-thread operation timeout must not exceed two seconds".into());
    }
    if cancelled() {
        return Err("main-thread operation was cancelled before it was scheduled".into());
    }

    let abandoned = Arc::new(AtomicBool::new(false));
    let operation_cancelled: CancellationProbe = {
        let cancelled = cancelled.clone();
        let abandoned = abandoned.clone();
        Arc::new(move || abandoned.load(Ordering::SeqCst) || cancelled())
    };
    let operation_state = Arc::new(Mutex::new(MainThreadOperationState::Pending));
    let (result_tx, result_rx) = mpsc::sync_channel(1);
    let task_cancelled = operation_cancelled.clone();
    let task_state = operation_state.clone();
    scheduler.schedule(Box::new(move || {
        let result = if task_cancelled() {
            Err("main-thread operation was cancelled before it started".into())
        } else {
            operation(MainThreadCommitGate {
                state: task_state.clone(),
                cancelled: task_cancelled.clone(),
            })
        };
        let result = {
            let mut state = task_state.lock();
            match *state {
                MainThreadOperationState::Committed => result,
                MainThreadOperationState::Abandoned => {
                    Err("main-thread operation was abandoned before commit".into())
                }
                MainThreadOperationState::Pending => {
                    *state = MainThreadOperationState::Committed;
                    Err(result.err().unwrap_or_else(|| {
                        "main-thread operation returned without committing".into()
                    }))
                }
                MainThreadOperationState::Committing => {
                    Err("main-thread operation ended with an incomplete commit".into())
                }
            }
        };
        // The callback must never block if the requester timed out or cancelled.
        let _ = result_tx.try_send(result);
    }))?;

    let deadline = Instant::now() + timeout;
    loop {
        // A completed native commit wins over a racing cancellation. Reading
        // the result first prevents reporting failure after state changed.
        match result_rx.try_recv() {
            Ok(result) => return result.map(MainThreadBridgeOutcome::Completed),
            Err(mpsc::TryRecvError::Disconnected) => {
                abandoned.store(true, Ordering::SeqCst);
                return Err("main-thread operation ended without a result".into());
            }
            Err(mpsc::TryRecvError::Empty) => {}
        }
        let now = Instant::now();
        let cancellation_error = if operation_cancelled() {
            Some("main-thread operation was cancelled while waiting")
        } else if now >= deadline {
            Some("main-thread operation timed out")
        } else {
            None
        };
        if let Some(error) = cancellation_error {
            let mut state = operation_state.lock();
            match *state {
                MainThreadOperationState::Pending => {
                    *state = MainThreadOperationState::Abandoned;
                    abandoned.store(true, Ordering::SeqCst);
                    return Err(error.into());
                }
                MainThreadOperationState::Committing | MainThreadOperationState::Committed => {
                    drop(state);
                    return Ok(MainThreadBridgeOutcome::Pending(
                        PendingMainThreadOperation { result_rx },
                    ));
                }
                MainThreadOperationState::Abandoned => return Err(error.into()),
            }
        }
        let wait = deadline
            .saturating_duration_since(now)
            .min(CANCELLATION_POLL_INTERVAL);
        match result_rx.recv_timeout(wait) {
            Ok(result) => return result.map(MainThreadBridgeOutcome::Completed),
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                abandoned.store(true, Ordering::SeqCst);
                return Err("main-thread operation ended without a result".into());
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) enum CallbackEnqueueError {
    Full,
    Closed,
}

/// The only callback-side capability exposed to future event-tap code.
/// `try_enqueue` is non-blocking and the queue is capacity-bounded.
#[derive(Clone)]
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) struct CallbackIngress<T> {
    sender: SyncSender<T>,
}

#[cfg_attr(not(windows), allow(dead_code))]
impl<T> CallbackIngress<T> {
    pub(crate) fn try_enqueue(&self, event: T) -> Result<(), CallbackEnqueueError> {
        self.sender.try_send(event).map_err(|error| match error {
            TrySendError::Full(_) => CallbackEnqueueError::Full,
            TrySendError::Disconnected(_) => CallbackEnqueueError::Closed,
        })
    }
}

pub(crate) fn bounded_callback_channel<T>(
    capacity: usize,
) -> Result<(CallbackIngress<T>, Receiver<T>), String> {
    if capacity == 0 {
        return Err("native callback queue capacity must be greater than zero".into());
    }
    if capacity > MAX_NATIVE_CALLBACK_QUEUE_CAPACITY {
        return Err(format!(
            "native callback queue capacity must not exceed {MAX_NATIVE_CALLBACK_QUEUE_CAPACITY}"
        ));
    }
    let (sender, receiver) = mpsc::sync_channel(capacity);
    Ok((CallbackIngress { sender }, receiver))
}

#[derive(Clone, Default)]
pub(crate) struct RecordingPreviewRuntime {
    worker: Arc<Mutex<Option<RecordingPreviewWorker>>>,
}

struct RecordingPreviewWorker {
    join: Option<std::thread::JoinHandle<()>>,
    done_rx: Receiver<Result<(), String>>,
}

impl RecordingPreviewRuntime {
    pub(crate) fn channel() -> (CallbackIngress<InputStep>, Receiver<InputStep>) {
        bounded_callback_channel(RECORDING_PREVIEW_QUEUE_CAPACITY)
            .expect("recording preview queue capacity is nonzero")
    }

    pub(crate) fn start(
        &self,
        app: AppHandle,
        session_id: String,
        receiver: Receiver<InputStep>,
    ) -> Result<(), String> {
        self.start_with_delivery(receiver, move |step| {
            app.emit(
                "recording:event",
                RecordingEvent {
                    session_id: session_id.clone(),
                    step,
                },
            )
            .map_err(|error| error.to_string())
        })
    }

    fn start_with_delivery<F>(
        &self,
        receiver: Receiver<InputStep>,
        deliver: F,
    ) -> Result<(), String>
    where
        F: Fn(InputStep) -> Result<(), String> + Send + 'static,
    {
        let mut worker = self.worker.lock();
        if worker.is_some() {
            return Err("recording preview delivery is already active".into());
        }

        let (done_tx, done_rx) = mpsc::sync_channel(1);
        let join = std::thread::Builder::new()
            .name("recording-preview-delivery".into())
            .spawn(move || {
                let mut delivery_error = None;
                while let Ok(step) = receiver.recv() {
                    if delivery_error.is_none() {
                        if let Err(error) = deliver(step) {
                            delivery_error =
                                Some(format!("recording preview delivery failed: {error}"));
                        }
                    }
                }
                let _ = done_tx.try_send(delivery_error.map_or(Ok(()), Err));
            })
            .map_err(|error| format!("failed to start recording preview delivery: {error}"))?;
        *worker = Some(RecordingPreviewWorker {
            join: Some(join),
            done_rx,
        });
        Ok(())
    }

    pub(crate) fn stop_and_wait(&self) -> Result<(), String> {
        self.stop_and_wait_with_timeout(RECORDING_PREVIEW_STOP_TIMEOUT)
    }

    fn stop_and_wait_with_timeout(&self, timeout: Duration) -> Result<(), String> {
        let mut active = self.worker.lock();
        let Some(worker) = active.as_mut() else {
            return Ok(());
        };

        let delivery_result = match worker.done_rx.recv_timeout(timeout) {
            Ok(result) => result,
            Err(mpsc::RecvTimeoutError::Timeout) => {
                return Err("timed out while stopping recording preview delivery".into())
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                Err("recording preview delivery ended without cleanup status".into())
            }
        };
        let join_result = worker
            .join
            .take()
            .expect("recording preview completion was observed")
            .join()
            .map_err(|_| "recording preview delivery thread panicked".to_string());
        active.take();

        match (delivery_result, join_result) {
            (Ok(()), Ok(())) => Ok(()),
            (Err(error), Ok(())) | (Ok(()), Err(error)) => Err(error),
            (Err(delivery_error), Err(join_error)) => {
                Err(format!("{delivery_error}; {join_error}"))
            }
        }
    }
}

#[derive(Clone, Default)]
pub(crate) struct RecordingInterruptionRuntime {
    worker: Arc<Mutex<Option<RecordingInterruptionWorker>>>,
}

struct RecordingInterruptionWorker {
    stop: SyncSender<()>,
    done_rx: Receiver<Result<(), String>>,
    join: Option<std::thread::JoinHandle<()>>,
}

impl RecordingInterruptionRuntime {
    pub(crate) fn channel() -> (CallbackIngress<String>, Receiver<String>) {
        bounded_callback_channel(RECORDING_INTERRUPTION_QUEUE_CAPACITY)
            .expect("recording interruption queue capacity is nonzero")
    }

    pub(crate) fn start<F>(&self, receiver: Receiver<String>, signal: F) -> Result<(), String>
    where
        F: Fn(String) -> Result<(), String> + Send + 'static,
    {
        let mut worker = self.worker.lock();
        if worker.is_some() {
            return Err("recording interruption delivery is already active".into());
        }

        let (stop_tx, stop_rx) = mpsc::sync_channel(1);
        let (done_tx, done_rx) = mpsc::sync_channel(1);
        let join = std::thread::Builder::new()
            .name("recording-interruption-delivery".into())
            .spawn(move || {
                let result = loop {
                    if stop_rx.try_recv().is_ok() {
                        break Ok(());
                    }
                    match receiver.recv_timeout(CANCELLATION_POLL_INTERVAL) {
                        Ok(reason) => {
                            if let Err(error) = signal(reason) {
                                break Err(format!(
                                    "recording interruption delivery failed: {error}"
                                ));
                            }
                        }
                        Err(mpsc::RecvTimeoutError::Timeout) => {}
                        Err(mpsc::RecvTimeoutError::Disconnected) => break Ok(()),
                    }
                };
                let _ = done_tx.try_send(result);
            })
            .map_err(|error| format!("failed to start recording interruption delivery: {error}"))?;
        *worker = Some(RecordingInterruptionWorker {
            stop: stop_tx,
            done_rx,
            join: Some(join),
        });
        Ok(())
    }

    pub(crate) fn stop_and_wait(&self) -> Result<(), String> {
        let mut active = self.worker.lock();
        let Some(worker) = active.as_mut() else {
            return Ok(());
        };
        let _ = worker.stop.try_send(());
        let delivery_result = worker
            .done_rx
            .recv_timeout(RECORDING_PREVIEW_STOP_TIMEOUT)
            .map_err(|error| {
                format!("timed out while stopping recording interruption delivery: {error}")
            })?;
        let join_result = worker
            .join
            .take()
            .expect("recording interruption completion was observed")
            .join()
            .map_err(|_| "recording interruption delivery worker panicked".to_string());
        active.take();
        delivery_result.and(join_result)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{
        atomic::{AtomicBool, Ordering},
        Barrier, Mutex,
    };

    use super::*;

    struct ImmediateScheduler;

    impl MainThreadScheduler for ImmediateScheduler {
        fn schedule(&self, task: Box<dyn FnOnce() + Send>) -> Result<(), String> {
            task();
            Ok(())
        }
    }

    #[derive(Default)]
    struct DeferredScheduler {
        task: Mutex<Option<Box<dyn FnOnce() + Send>>>,
    }

    impl MainThreadScheduler for DeferredScheduler {
        fn schedule(&self, task: Box<dyn FnOnce() + Send>) -> Result<(), String> {
            *self.task.lock().expect("deferred task lock") = Some(task);
            Ok(())
        }
    }

    fn cancellation_probe(cancelled: Arc<AtomicBool>) -> CancellationProbe {
        Arc::new(move || cancelled.load(Ordering::SeqCst))
    }

    fn completed<T>(outcome: MainThreadBridgeOutcome<T>) -> T {
        match outcome {
            MainThreadBridgeOutcome::Completed(value) => value,
            MainThreadBridgeOutcome::Pending(_) => {
                panic!("operation unexpectedly remained pending")
            }
        }
    }

    #[test]
    fn main_thread_bridge_propagates_success_and_backend_errors() {
        let active = cancellation_probe(Arc::new(AtomicBool::new(false)));
        assert_eq!(
            run_on_main_thread_bounded(
                &ImmediateScheduler,
                Duration::from_millis(50),
                active.clone(),
                |gate| gate.commit(|| Ok(42)),
            )
            .map(completed)
            .unwrap(),
            42
        );

        let error = run_on_main_thread_bounded(
            &ImmediateScheduler,
            Duration::from_millis(50),
            active,
            |gate| gate.commit(|| Err::<(), _>("AppKit focus failed".into())),
        )
        .unwrap_err();
        assert_eq!(error, "AppKit focus failed");
    }

    #[test]
    fn committed_main_thread_result_wins_over_racing_cancellation() {
        struct CancelAfterSchedule(Arc<AtomicBool>);
        impl MainThreadScheduler for CancelAfterSchedule {
            fn schedule(&self, task: Box<dyn FnOnce() + Send>) -> Result<(), String> {
                task();
                self.0.store(true, Ordering::SeqCst);
                Ok(())
            }
        }

        let cancelled = Arc::new(AtomicBool::new(false));
        let result = run_on_main_thread_bounded(
            &CancelAfterSchedule(cancelled.clone()),
            Duration::from_millis(50),
            cancellation_probe(cancelled),
            |gate| gate.commit(|| Ok(42)),
        );
        assert_eq!(result.map(completed), Ok(42));
    }

    #[test]
    fn deadline_during_commit_returns_a_reconcilable_pending_handle() {
        struct ThreadedScheduler(Arc<AtomicBool>);
        impl MainThreadScheduler for ThreadedScheduler {
            fn schedule(&self, task: Box<dyn FnOnce() + Send>) -> Result<(), String> {
                std::thread::spawn(task);
                while !self.0.load(Ordering::SeqCst) {
                    std::thread::yield_now();
                }
                Ok(())
            }
        }

        let commit_started = Arc::new(AtomicBool::new(false));
        let finish_commit = Arc::new(Barrier::new(2));
        let started = commit_started.clone();
        let finish = finish_commit.clone();
        let before = Instant::now();
        let outcome = run_on_main_thread_bounded(
            &ThreadedScheduler(commit_started),
            Duration::from_millis(10),
            cancellation_probe(Arc::new(AtomicBool::new(false))),
            move |gate| {
                gate.commit(|| {
                    started.store(true, Ordering::SeqCst);
                    finish.wait();
                    Ok(42)
                })
            },
        )
        .unwrap();
        assert!(before.elapsed() < Duration::from_millis(250));
        let MainThreadBridgeOutcome::Pending(pending) = outcome else {
            panic!("blocking commit should be reported as pending");
        };
        assert!(pending
            .wait(Duration::from_millis(5))
            .unwrap_err()
            .contains("has not completed"));
        assert_eq!(pending.try_result().unwrap(), None);
        finish_commit.wait();
        assert_eq!(pending.wait(Duration::from_secs(1)).unwrap(), 42);
    }

    #[test]
    fn main_thread_bridge_is_bounded_and_observes_cancellation() {
        let scheduler = DeferredScheduler::default();
        let cancelled = Arc::new(AtomicBool::new(false));
        let cancel = cancelled.clone();
        let worker = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(15));
            cancel.store(true, Ordering::SeqCst);
        });

        let started = Instant::now();
        let error = run_on_main_thread_bounded(
            &scheduler,
            Duration::from_secs(1),
            cancellation_probe(cancelled),
            |gate| gate.commit(|| Ok(())),
        )
        .unwrap_err();

        worker.join().expect("cancellation worker");
        assert!(error.contains("cancelled"));
        assert!(started.elapsed() < Duration::from_millis(250));
        scheduler
            .task
            .lock()
            .expect("deferred task lock")
            .take()
            .expect("scheduled task")();
    }

    #[test]
    fn main_thread_bridge_rejects_zero_timeout_and_scheduler_failure() {
        struct RejectedScheduler;
        impl MainThreadScheduler for RejectedScheduler {
            fn schedule(&self, _task: Box<dyn FnOnce() + Send>) -> Result<(), String> {
                Err("main loop unavailable".into())
            }
        }

        let active = cancellation_probe(Arc::new(AtomicBool::new(false)));
        assert!(run_on_main_thread_bounded(
            &ImmediateScheduler,
            Duration::ZERO,
            active.clone(),
            |gate| gate.commit(|| Ok(()))
        )
        .unwrap_err()
        .contains("greater than zero"));
        assert!(run_on_main_thread_bounded(
            &ImmediateScheduler,
            Duration::from_secs(3),
            active.clone(),
            |gate| gate.commit(|| Ok(()))
        )
        .unwrap_err()
        .contains("must not exceed"));
        assert_eq!(
            run_on_main_thread_bounded(
                &RejectedScheduler,
                Duration::from_millis(50),
                active,
                |gate| gate.commit(|| Ok(())),
            )
            .unwrap_err(),
            "main loop unavailable"
        );
    }

    #[test]
    fn timed_out_main_thread_work_is_abandoned_before_late_execution() {
        let scheduler = DeferredScheduler::default();
        let ran = Arc::new(AtomicBool::new(false));
        let operation_ran = ran.clone();
        let error = run_on_main_thread_bounded(
            &scheduler,
            Duration::from_millis(10),
            cancellation_probe(Arc::new(AtomicBool::new(false))),
            move |gate| {
                gate.commit(|| {
                    operation_ran.store(true, Ordering::SeqCst);
                    Ok(())
                })
            },
        )
        .unwrap_err();

        assert!(error.contains("timed out"));
        scheduler
            .task
            .lock()
            .expect("deferred task lock")
            .take()
            .expect("scheduled task")();
        assert!(!ran.load(Ordering::SeqCst));
    }

    #[test]
    fn callback_ingress_never_blocks_and_rejects_overflow_or_closed_queues() {
        let (ingress, receiver) = bounded_callback_channel(1).unwrap();
        ingress.try_enqueue("first").unwrap();
        assert_eq!(
            ingress.try_enqueue("overflow"),
            Err(CallbackEnqueueError::Full)
        );
        assert_eq!(receiver.try_recv().unwrap(), "first");
        drop(receiver);
        assert_eq!(
            ingress.try_enqueue("closed"),
            Err(CallbackEnqueueError::Closed)
        );
        assert!(bounded_callback_channel::<()>(0).is_err());
        assert!(bounded_callback_channel::<()>(MAX_NATIVE_CALLBACK_QUEUE_CAPACITY + 1).is_err());
    }

    fn preview_step(id: &str) -> InputStep {
        InputStep::Wait {
            id: id.into(),
            enabled: true,
            delay_ms: 0,
            duration_ms: 1,
        }
    }

    #[test]
    fn recording_preview_delivery_drains_before_stop_completes() {
        let runtime = RecordingPreviewRuntime::default();
        let (ingress, receiver) = RecordingPreviewRuntime::channel();
        let delivered = Arc::new(Mutex::new(Vec::new()));
        let observed = delivered.clone();
        runtime
            .start_with_delivery(receiver, move |step| {
                observed.lock().expect("delivered preview lock").push(step);
                Ok(())
            })
            .unwrap();

        ingress.try_enqueue(preview_step("one")).unwrap();
        ingress.try_enqueue(preview_step("two")).unwrap();
        drop(ingress);
        runtime.stop_and_wait().unwrap();

        let delivered = delivered.lock().expect("delivered preview lock");
        assert_eq!(delivered.len(), 2);
        assert!(matches!(&delivered[0], InputStep::Wait { id, .. } if id == "one"));
        assert!(matches!(&delivered[1], InputStep::Wait { id, .. } if id == "two"));
    }

    #[test]
    fn recording_preview_timeout_retains_worker_for_cleanup_retry() {
        let runtime = RecordingPreviewRuntime::default();
        let (ingress, receiver) = RecordingPreviewRuntime::channel();
        runtime.start_with_delivery(receiver, |_| Ok(())).unwrap();

        let error = runtime
            .stop_and_wait_with_timeout(Duration::from_millis(10))
            .unwrap_err();
        assert!(error.contains("timed out"));
        let (_other_ingress, other_receiver) = RecordingPreviewRuntime::channel();
        assert!(runtime
            .start_with_delivery(other_receiver, |_| Ok(()))
            .unwrap_err()
            .contains("already active"));

        drop(ingress);
        runtime.stop_and_wait().unwrap();
    }

    #[test]
    fn recording_preview_delivery_error_is_reported_after_queue_cleanup() {
        let runtime = RecordingPreviewRuntime::default();
        let (ingress, receiver) = RecordingPreviewRuntime::channel();
        runtime
            .start_with_delivery(receiver, |_| Err("renderer unavailable".into()))
            .unwrap();
        ingress.try_enqueue(preview_step("one")).unwrap();
        ingress.try_enqueue(preview_step("two")).unwrap();
        drop(ingress);

        let error = runtime.stop_and_wait().unwrap_err();
        assert!(error.contains("recording preview delivery failed"));
        assert!(error.contains("renderer unavailable"));
    }

    #[test]
    fn recording_interruption_delivery_is_bounded_and_drives_safety_signal() {
        let runtime = RecordingInterruptionRuntime::default();
        let (ingress, receiver) = RecordingInterruptionRuntime::channel();
        let (observed_tx, observed_rx) = mpsc::channel();
        for reason in ["one", "two", "three", "four"] {
            ingress.try_enqueue(reason.into()).unwrap();
        }
        assert_eq!(
            ingress.try_enqueue("overflow".into()),
            Err(CallbackEnqueueError::Full)
        );
        runtime
            .start(receiver, move |reason| {
                observed_tx.send(reason).map_err(|error| error.to_string())
            })
            .unwrap();

        for expected in ["one", "two", "three", "four"] {
            assert_eq!(
                observed_rx.recv_timeout(Duration::from_secs(1)).unwrap(),
                expected
            );
        }
        runtime.stop_and_wait().unwrap();
        runtime.stop_and_wait().unwrap();
    }

    #[test]
    fn recording_interruption_signal_failure_is_reported_and_runtime_can_restart() {
        let runtime = RecordingInterruptionRuntime::default();
        let (ingress, receiver) = RecordingInterruptionRuntime::channel();
        let (attempted_tx, attempted_rx) = mpsc::channel();
        runtime
            .start(receiver, move |_| {
                attempted_tx.send(()).unwrap();
                Err("safety queue closed".into())
            })
            .unwrap();
        ingress
            .try_enqueue("capture queue overflowed".into())
            .unwrap();
        attempted_rx.recv_timeout(Duration::from_secs(1)).unwrap();

        let error = runtime.stop_and_wait().unwrap_err();
        assert!(error.contains("recording interruption delivery failed"));
        assert!(error.contains("safety queue closed"));

        let (_ingress, receiver) = RecordingInterruptionRuntime::channel();
        runtime.start(receiver, |_| Ok(())).unwrap();
        runtime.stop_and_wait().unwrap();
    }
}
