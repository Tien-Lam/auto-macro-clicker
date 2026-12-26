//! Phase 4 macOS recording implementation kept behind the production capability gate.
//!
//! The shipping `Recorder` remains fail-closed until Final Phase evidence is complete.
//! This module owns the deterministic recorder state machine and the injectable native
//! boundary used by contract tests and the opt-in signed harness.

// Phase 4 deliberately compiles this complete implementation before the production
// recorder is wired to it. Final Phase evidence controls that later capability gate.
#![allow(dead_code)]

use std::{
    collections::HashSet,
    sync::{
        atomic::{AtomicBool, AtomicU64, AtomicU8, Ordering},
        mpsc::{self, Receiver},
        Arc,
    },
    thread::{self, JoinHandle},
    time::Duration,
};

use parking_lot::Mutex;
use uuid::Uuid;

use crate::{
    lifecycle::{bounded_callback_channel, CallbackEnqueueError, CallbackIngress},
    schema_v2::{
        FiniteF64, JsonSafeU64, SchemaV2DisplayTopology, SchemaV2InputStep, SchemaV2MomentumPhase,
        SchemaV2MouseButton, SchemaV2NativeKey, SchemaV2PointerPosition, SchemaV2ScrollAxis,
        SchemaV2ScrollDelta, SchemaV2ScrollPhase, SchemaV2ScrollSupport, SchemaV2ScrollUnit,
    },
};

const CALLBACK_QUEUE_CAPACITY: usize = 512;
const WORKER_STOP_TIMEOUT: Duration = Duration::from_secs(2);
const MAX_CAPTURE_DURATION_NS: u64 = 24 * 60 * 60 * 1_000_000_000;
const MAX_KEY_LABEL_BYTES: usize = 64;
const MAX_LAYOUT_ID_BYTES: usize = 128;
const POINTER_COALESCE_NS: u64 = 8_000_000;

pub(crate) const SYNTHETIC_EVENT_MARKER: u64 = 0x414d_4302_0000_0001;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CaptureDiscontinuity {
    TapDisabledByTimeout = 1,
    TapDisabledByUserInput = 2,
    PermissionLost = 3,
    QueueOverflow = 4,
    RunLoopFailure = 5,
    SecureInputActive = 6,
    SecureInputUnknown = 7,
    SessionInactive = 8,
    LifecycleLoss = 9,
    EmergencyStop = 10,
    Shutdown = 11,
    UnsupportedInput = 12,
}

impl CaptureDiscontinuity {
    fn from_code(code: u8) -> Option<Self> {
        Some(match code {
            1 => Self::TapDisabledByTimeout,
            2 => Self::TapDisabledByUserInput,
            3 => Self::PermissionLost,
            4 => Self::QueueOverflow,
            5 => Self::RunLoopFailure,
            6 => Self::SecureInputActive,
            7 => Self::SecureInputUnknown,
            8 => Self::SessionInactive,
            9 => Self::LifecycleLoss,
            10 => Self::EmergencyStop,
            11 => Self::Shutdown,
            12 => Self::UnsupportedInput,
            _ => return None,
        })
    }

    pub(crate) fn message(self) -> &'static str {
        match self {
            Self::TapDisabledByTimeout => {
                "the macOS event tap was disabled after a callback timeout"
            }
            Self::TapDisabledByUserInput => "the macOS event tap was disabled by user input",
            Self::PermissionLost => "Input Monitoring permission was lost during recording",
            Self::QueueOverflow => "the bounded native recording queue overflowed",
            Self::RunLoopFailure => "the macOS recording run loop failed",
            Self::SecureInputActive => "Secure Input became active during recording",
            Self::SecureInputUnknown => "Secure Input state became unknown during recording",
            Self::SessionInactive => "the active GUI session became unavailable during recording",
            Self::LifecycleLoss => "a macOS lifecycle transition interrupted recording",
            Self::EmergencyStop => "recording was interrupted by emergency stop",
            Self::Shutdown => "recording was interrupted by application shutdown",
            Self::UnsupportedInput => {
                "macOS recording encountered unsupported scroll input; precise, horizontal, phased, and momentum scroll are not recorded"
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RawMouseButton {
    Left,
    Right,
    Middle,
    Auxiliary(u8),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RawModifier {
    LeftCommand,
    RightCommand,
    LeftShift,
    RightShift,
    CapsLock,
    LeftOption,
    RightOption,
    LeftControl,
    RightControl,
    Function,
}

impl RawModifier {
    pub(crate) fn from_key_code(key_code: u16) -> Option<Self> {
        Some(match key_code {
            0x37 => Self::LeftCommand,
            0x36 => Self::RightCommand,
            0x38 => Self::LeftShift,
            0x3c => Self::RightShift,
            0x39 => Self::CapsLock,
            0x3a => Self::LeftOption,
            0x3d => Self::RightOption,
            0x3b => Self::LeftControl,
            0x3e => Self::RightControl,
            0x3f => Self::Function,
            _ => return None,
        })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum RawCaptureKind {
    KeyDown {
        key_code: u16,
        label: String,
        autorepeat: bool,
    },
    KeyUp {
        key_code: u16,
        label: String,
    },
    FlagsChanged {
        key_code: u16,
        pressed: bool,
    },
    PointerMove,
    ButtonDown(RawMouseButton),
    ButtonUp(RawMouseButton),
    Scroll {
        vertical_line_delta: f64,
        horizontal_line_delta: f64,
        precise: bool,
        direction_inverted_from_device: bool,
        phase: SchemaV2ScrollPhase,
        momentum_phase: SchemaV2MomentumPhase,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct RawCaptureEvent {
    pub(crate) session_id: String,
    pub(crate) timestamp_ns: u64,
    pub(crate) source_pid: u32,
    pub(crate) source_user_data: u64,
    pub(crate) over_app_window: bool,
    /// The window under the pointer, when it is known not to be the chosen one.
    pub(crate) other_window: Option<u32>,
    /// A click on a window that is known to belong to another app than the chosen one.
    pub(crate) click_on_other_app: bool,
    pub(crate) x: f64,
    pub(crate) y: f64,
    pub(crate) topology: SchemaV2DisplayTopology,
    pub(crate) kind: RawCaptureKind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CapturePreflight {
    pub(crate) emergency_registered: bool,
    pub(crate) input_monitoring_granted: bool,
    pub(crate) secure_input_clear: bool,
    pub(crate) gui_session_active: bool,
    pub(crate) playback_active: bool,
    pub(crate) emergency_epoch: u64,
}

impl CapturePreflight {
    fn validate(&self) -> Result<(), String> {
        if !self.emergency_registered {
            return Err(
                "recording is disabled because the emergency shortcut is unavailable".into(),
            );
        }
        if !self.input_monitoring_granted {
            return Err("recording is disabled because Input Monitoring is not granted".into());
        }
        if !self.secure_input_clear {
            return Err("recording is disabled because Secure Input is active or unknown".into());
        }
        if !self.gui_session_active {
            return Err(
                "recording is disabled because the active GUI session is unavailable".into(),
            );
        }
        if self.playback_active {
            return Err("stop playback before recording".into());
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct NativeCaptureOwnership {
    pub(crate) context: bool,
    pub(crate) tap: bool,
    pub(crate) run_loop_source: bool,
    pub(crate) worker: bool,
}

impl NativeCaptureOwnership {
    fn is_fully_active(self) -> bool {
        self.context && self.tap && self.run_loop_source && self.worker
    }

    fn is_clear(self) -> bool {
        !self.context && !self.tap && !self.run_loop_source && !self.worker
    }
}

pub(crate) trait MacosCaptureAdapter: Clone + Send + Sync + 'static {
    fn start(&self, callback: CaptureCallback) -> Result<(), String>;
    fn remove_run_loop_source(&self) -> Result<(), String>;
    fn disable_and_invalidate_tap(&self) -> Result<(), String>;
    fn stop_and_join_worker(&self) -> Result<(), String>;
    fn clear_context(&self) -> Result<(), String>;
    fn ownership(&self) -> NativeCaptureOwnership;
}

#[cfg(target_os = "macos")]
mod native_event_tap {
    use std::{
        collections::HashSet,
        ffi::c_void,
        ptr::NonNull,
        sync::{
            atomic::{AtomicBool, AtomicU64, Ordering},
            mpsc, Arc,
        },
        thread::{self, JoinHandle},
        time::Duration,
    };

    use objc2_core_foundation::{
        kCFRunLoopDefaultMode, CFMachPort, CFRunLoop, CFRunLoopRunResult, CFRunLoopSource,
    };
    use objc2_core_graphics::{
        CGEvent, CGEventField, CGEventMask, CGEventTapLocation, CGEventTapOptions,
        CGEventTapPlacement, CGEventTapProxy, CGEventType,
    };
    use parking_lot::Mutex;

    use super::{
        CaptureCallback, CaptureDiscontinuity, MacosCaptureAdapter, NativeCaptureOwnership,
        RawCaptureEvent, RawCaptureKind, RawModifier, RawMouseButton,
    };
    use crate::schema_v2::{SchemaV2DisplayTopology, SchemaV2MomentumPhase, SchemaV2ScrollPhase};

    const CONTROL_POLL: Duration = Duration::from_millis(5);
    const RUN_LOOP_SLICE_SECONDS: f64 = 0.005;
    const COMMAND_TIMEOUT: Duration = Duration::from_secs(2);

    const DEVICE_LEFT_CONTROL: u64 = 0x0001;
    const DEVICE_LEFT_SHIFT: u64 = 0x0002;
    const DEVICE_RIGHT_SHIFT: u64 = 0x0004;
    const DEVICE_LEFT_COMMAND: u64 = 0x0008;
    const DEVICE_RIGHT_COMMAND: u64 = 0x0010;
    const DEVICE_LEFT_OPTION: u64 = 0x0020;
    const DEVICE_RIGHT_OPTION: u64 = 0x0040;
    const DEVICE_RIGHT_CONTROL: u64 = 0x2000;
    const ALPHA_SHIFT: u64 = 0x0001_0000;

    const SCROLL_PHASE_BEGAN: i64 = 1;
    const SCROLL_PHASE_CHANGED: i64 = 2;
    const SCROLL_PHASE_ENDED: i64 = 4;
    const SCROLL_PHASE_CANCELLED: i64 = 8;
    const SCROLL_PHASE_MAY_BEGIN: i64 = 128;

    #[derive(Default)]
    struct Ownership {
        context: AtomicBool,
        tap: AtomicBool,
        source: AtomicBool,
        worker: AtomicBool,
    }

    impl Ownership {
        fn snapshot(&self) -> NativeCaptureOwnership {
            NativeCaptureOwnership {
                context: self.context.load(Ordering::SeqCst),
                tap: self.tap.load(Ordering::SeqCst),
                run_loop_source: self.source.load(Ordering::SeqCst),
                worker: self.worker.load(Ordering::SeqCst),
            }
        }
    }

    struct NativeTapContext {
        callback: CaptureCallback,
        topology: SchemaV2DisplayTopology,
        own_pid: u32,
        own_window_ids: Arc<HashSet<u32>>,
        target_window_id: Option<u32>,
        app_frontmost: Arc<AtomicBool>,
        pressed_modifiers: AtomicU64,
        origin_timestamp_ns: AtomicU64,
    }

    enum NativeCommand {
        RemoveSource(mpsc::SyncSender<Result<(), String>>),
        DisableTap(mpsc::SyncSender<Result<(), String>>),
        Stop(mpsc::SyncSender<()>),
    }

    struct NativeWorker {
        commands: mpsc::SyncSender<NativeCommand>,
        join: JoinHandle<Box<NativeTapContext>>,
    }

    #[derive(Default)]
    struct NativeState {
        worker: Option<NativeWorker>,
        context: Option<Box<NativeTapContext>>,
    }

    /// Real Core Graphics adapter for the signed opt-in harness and later
    /// production wiring. Construction is inert; `start` is the only operation
    /// that creates a session event tap.
    #[derive(Clone)]
    pub(crate) struct NativeSessionEventTapAdapter {
        state: Arc<Mutex<NativeState>>,
        ownership: Arc<Ownership>,
        topology: SchemaV2DisplayTopology,
        own_pid: u32,
        own_window_ids: Arc<HashSet<u32>>,
        target_window_id: Option<u32>,
        app_frontmost: Arc<AtomicBool>,
    }

    impl NativeSessionEventTapAdapter {
        pub(crate) fn new(
            topology: SchemaV2DisplayTopology,
            own_pid: u32,
            own_window_ids: Arc<HashSet<u32>>,
            app_frontmost: Arc<AtomicBool>,
        ) -> Self {
            Self {
                state: Arc::new(Mutex::new(NativeState::default())),
                ownership: Arc::new(Ownership::default()),
                topology,
                own_pid,
                own_window_ids,
                target_window_id: None,
                app_frontmost,
            }
        }

        /// The chosen window. A run can move the pointer only over this one.
        #[cfg_attr(not(feature = "macos-final-candidate"), allow(dead_code))]
        pub(crate) fn with_target_window(mut self, window_id: Option<u32>) -> Self {
            self.target_window_id = window_id;
            self
        }

        fn command(
            &self,
            build: impl FnOnce(mpsc::SyncSender<Result<(), String>>) -> NativeCommand,
        ) -> Result<(), String> {
            let state = self.state.lock();
            let Some(worker) = state.worker.as_ref() else {
                return Ok(());
            };
            let (reply_tx, reply_rx) = mpsc::sync_channel(1);
            worker
                .commands
                .try_send(build(reply_tx))
                .map_err(|error| format!("failed to command macOS recording worker: {error}"))?;
            reply_rx
                .recv_timeout(COMMAND_TIMEOUT)
                .map_err(|error| format!("macOS recording worker command timed out: {error}"))?
        }
    }

    impl MacosCaptureAdapter for NativeSessionEventTapAdapter {
        fn start(&self, callback: CaptureCallback) -> Result<(), String> {
            let mut state = self.state.lock();
            if state.worker.is_some() || state.context.is_some() {
                return Err("macOS session event tap is already owned".into());
            }
            let context = Box::new(NativeTapContext {
                callback,
                topology: self.topology.clone(),
                own_pid: self.own_pid,
                own_window_ids: self.own_window_ids.clone(),
                target_window_id: self.target_window_id,
                app_frontmost: self.app_frontmost.clone(),
                pressed_modifiers: AtomicU64::new(0),
                origin_timestamp_ns: AtomicU64::new(0),
            });
            let ownership = self.ownership.clone();
            let (ready_tx, ready_rx) = mpsc::sync_channel(1);
            let (command_tx, command_rx) = mpsc::sync_channel(4);
            let join = thread::Builder::new()
                .name("amc-macos-session-event-tap".into())
                .spawn(move || event_tap_worker(context, ownership, ready_tx, command_rx))
                .map_err(|error| format!("failed to start macOS event-tap worker: {error}"))?;
            state.worker = Some(NativeWorker {
                commands: command_tx,
                join,
            });
            drop(state);

            match ready_rx.recv_timeout(COMMAND_TIMEOUT) {
                Ok(Ok(())) => Ok(()),
                Ok(Err(error)) => {
                    let mut state = self.state.lock();
                    let worker = state.worker.take().expect("startup worker was installed");
                    state.context = worker.join.join().ok();
                    Err(error)
                }
                Err(error) => Err(format!(
                    "macOS event-tap startup handshake did not complete: {error}"
                )),
            }
        }

        fn remove_run_loop_source(&self) -> Result<(), String> {
            if !self.ownership.source.load(Ordering::SeqCst) {
                return Ok(());
            }
            self.command(NativeCommand::RemoveSource)
        }

        fn disable_and_invalidate_tap(&self) -> Result<(), String> {
            if !self.ownership.tap.load(Ordering::SeqCst) {
                return Ok(());
            }
            self.command(NativeCommand::DisableTap)
        }

        fn stop_and_join_worker(&self) -> Result<(), String> {
            let mut state = self.state.lock();
            let Some(worker) = state.worker.as_ref() else {
                return Ok(());
            };
            if worker.join.is_finished() {
                let worker = state.worker.take().expect("finished worker was installed");
                let context = worker
                    .join
                    .join()
                    .map_err(|_| "macOS event-tap worker panicked".to_string())?;
                state.context = Some(context);
                return Ok(());
            }
            let (stopped_tx, stopped_rx) = mpsc::sync_channel(1);
            worker
                .commands
                .try_send(NativeCommand::Stop(stopped_tx))
                .map_err(|error| format!("failed to stop macOS event-tap worker: {error}"))?;
            stopped_rx
                .recv_timeout(COMMAND_TIMEOUT)
                .map_err(|error| format!("macOS event-tap worker did not stop: {error}"))?;
            let worker = state.worker.take().expect("worker acknowledged shutdown");
            let context = worker
                .join
                .join()
                .map_err(|_| "macOS event-tap worker panicked".to_string())?;
            state.context = Some(context);
            Ok(())
        }

        fn clear_context(&self) -> Result<(), String> {
            let mut state = self.state.lock();
            if state.worker.is_some()
                || self.ownership.tap.load(Ordering::SeqCst)
                || self.ownership.source.load(Ordering::SeqCst)
            {
                return Err("cannot clear macOS event-tap context before native teardown".into());
            }
            state.context = None;
            self.ownership.context.store(false, Ordering::SeqCst);
            Ok(())
        }

        fn ownership(&self) -> NativeCaptureOwnership {
            self.ownership.snapshot()
        }
    }

    fn event_tap_worker(
        mut context: Box<NativeTapContext>,
        ownership: Arc<Ownership>,
        ready: mpsc::SyncSender<Result<(), String>>,
        commands: mpsc::Receiver<NativeCommand>,
    ) -> Box<NativeTapContext> {
        ownership.context.store(true, Ordering::SeqCst);
        ownership.worker.store(true, Ordering::SeqCst);
        let Some(run_loop) = CFRunLoop::current() else {
            ownership.worker.store(false, Ordering::SeqCst);
            let error = "Core Foundation did not provide a run loop for the event-tap worker";
            let _ = ready.try_send(Err(error.into()));
            return context;
        };

        let context_ptr = (&mut *context as *mut NativeTapContext).cast::<c_void>();
        let Some(tap) = (unsafe {
            CGEvent::tap_create(
                // Only here do events already name the window under the pointer.
                CGEventTapLocation::AnnotatedSessionEventTap,
                CGEventTapPlacement::TailAppendEventTap,
                CGEventTapOptions::ListenOnly,
                capture_event_mask(),
                Some(capture_callback),
                context_ptr,
            )
        }) else {
            ownership.worker.store(false, Ordering::SeqCst);
            let error = "macOS refused the listen-only session event tap";
            let _ = ready.try_send(Err(error.into()));
            return context;
        };
        ownership.tap.store(true, Ordering::SeqCst);

        let Some(source) = CFMachPort::new_run_loop_source(None, Some(&tap), 0) else {
            tap.invalidate();
            ownership.tap.store(false, Ordering::SeqCst);
            ownership.worker.store(false, Ordering::SeqCst);
            let error = "macOS could not create the event-tap run-loop source";
            let _ = ready.try_send(Err(error.into()));
            return context;
        };
        run_loop.add_source(Some(&source), unsafe { kCFRunLoopDefaultMode });
        ownership.source.store(true, Ordering::SeqCst);
        CGEvent::tap_enable(&tap, true);
        if !CGEvent::tap_is_enabled(&tap) {
            remove_source(&run_loop, &source, &ownership);
            tap.invalidate();
            ownership.tap.store(false, Ordering::SeqCst);
            ownership.worker.store(false, Ordering::SeqCst);
            let error = "macOS event tap did not become enabled";
            let _ = ready.try_send(Err(error.into()));
            return context;
        }
        if ready.send(Ok(())).is_err() {
            remove_source(&run_loop, &source, &ownership);
            CGEvent::tap_enable(&tap, false);
            tap.invalidate();
            ownership.tap.store(false, Ordering::SeqCst);
            ownership.worker.store(false, Ordering::SeqCst);
            return context;
        }

        let mut source = Some(source);
        let mut tap = Some(tap);
        loop {
            while let Ok(command) = commands.try_recv() {
                match command {
                    NativeCommand::RemoveSource(reply) => {
                        if let Some(active) = source.take() {
                            remove_source(&run_loop, &active, &ownership);
                        }
                        let _ = reply.try_send(Ok(()));
                    }
                    NativeCommand::DisableTap(reply) => {
                        if let Some(active) = tap.take() {
                            CGEvent::tap_enable(&active, false);
                            active.invalidate();
                            ownership.tap.store(false, Ordering::SeqCst);
                        }
                        let _ = reply.try_send(Ok(()));
                    }
                    NativeCommand::Stop(stopped) => {
                        if let Some(active) = source.take() {
                            remove_source(&run_loop, &active, &ownership);
                        }
                        if let Some(active) = tap.take() {
                            CGEvent::tap_enable(&active, false);
                            active.invalidate();
                            ownership.tap.store(false, Ordering::SeqCst);
                        }
                        ownership.worker.store(false, Ordering::SeqCst);
                        let _ = stopped.try_send(());
                        return context;
                    }
                }
            }
            let run_result = CFRunLoop::run_in_mode(
                unsafe { kCFRunLoopDefaultMode },
                RUN_LOOP_SLICE_SECONDS,
                true,
            );
            if source.is_some()
                && matches!(
                    run_result,
                    CFRunLoopRunResult::Finished | CFRunLoopRunResult::Stopped
                )
            {
                context
                    .callback
                    .mark_discontinuity(CaptureDiscontinuity::RunLoopFailure);
                if let Some(active) = source.take() {
                    remove_source(&run_loop, &active, &ownership);
                }
                if let Some(active) = tap.take() {
                    CGEvent::tap_enable(&active, false);
                    active.invalidate();
                    ownership.tap.store(false, Ordering::SeqCst);
                }
                ownership.worker.store(false, Ordering::SeqCst);
                return context;
            }
            match commands.recv_timeout(CONTROL_POLL) {
                Ok(command) => match command {
                    NativeCommand::RemoveSource(reply) => {
                        if let Some(active) = source.take() {
                            remove_source(&run_loop, &active, &ownership);
                        }
                        let _ = reply.try_send(Ok(()));
                    }
                    NativeCommand::DisableTap(reply) => {
                        if let Some(active) = tap.take() {
                            CGEvent::tap_enable(&active, false);
                            active.invalidate();
                            ownership.tap.store(false, Ordering::SeqCst);
                        }
                        let _ = reply.try_send(Ok(()));
                    }
                    NativeCommand::Stop(stopped) => {
                        if let Some(active) = source.take() {
                            remove_source(&run_loop, &active, &ownership);
                        }
                        if let Some(active) = tap.take() {
                            CGEvent::tap_enable(&active, false);
                            active.invalidate();
                            ownership.tap.store(false, Ordering::SeqCst);
                        }
                        ownership.worker.store(false, Ordering::SeqCst);
                        let _ = stopped.try_send(());
                        return context;
                    }
                },
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    context
                        .callback
                        .mark_discontinuity(CaptureDiscontinuity::RunLoopFailure);
                    if let Some(active) = source.take() {
                        remove_source(&run_loop, &active, &ownership);
                    }
                    if let Some(active) = tap.take() {
                        CGEvent::tap_enable(&active, false);
                        active.invalidate();
                        ownership.tap.store(false, Ordering::SeqCst);
                    }
                    ownership.worker.store(false, Ordering::SeqCst);
                    return context;
                }
            }
        }
    }

    fn remove_source(run_loop: &CFRunLoop, source: &CFRunLoopSource, ownership: &Ownership) {
        run_loop.remove_source(Some(source), unsafe { kCFRunLoopDefaultMode });
        ownership.source.store(false, Ordering::SeqCst);
    }

    fn capture_event_mask() -> CGEventMask {
        [
            CGEventType::LeftMouseDown,
            CGEventType::LeftMouseUp,
            CGEventType::RightMouseDown,
            CGEventType::RightMouseUp,
            CGEventType::MouseMoved,
            CGEventType::LeftMouseDragged,
            CGEventType::RightMouseDragged,
            CGEventType::KeyDown,
            CGEventType::KeyUp,
            CGEventType::FlagsChanged,
            CGEventType::ScrollWheel,
            CGEventType::OtherMouseDown,
            CGEventType::OtherMouseUp,
            CGEventType::OtherMouseDragged,
        ]
        .into_iter()
        .fold(0, |mask, event_type| mask | (1_u64 << event_type.0))
    }

    unsafe extern "C-unwind" fn capture_callback(
        _proxy: CGEventTapProxy,
        event_type: CGEventType,
        event: NonNull<CGEvent>,
        user_info: *mut c_void,
    ) -> *mut CGEvent {
        let event_ptr = event.as_ptr();
        if user_info.is_null() {
            return event_ptr;
        }
        // SAFETY: the boxed context is created before tap installation and is
        // retained until after source removal, tap invalidation, and worker join.
        let context = unsafe { &*(user_info.cast::<NativeTapContext>()) };
        if event_type == CGEventType::TapDisabledByTimeout {
            context
                .callback
                .mark_discontinuity(CaptureDiscontinuity::TapDisabledByTimeout);
            return event_ptr;
        }
        if event_type == CGEventType::TapDisabledByUserInput {
            context
                .callback
                .mark_discontinuity(CaptureDiscontinuity::TapDisabledByUserInput);
            return event_ptr;
        }

        // SAFETY: Core Graphics supplies a valid event for the callback duration.
        let event = unsafe { event.as_ref() };
        if let Some(raw) = raw_event(context, event_type, event) {
            let _ = context.callback.enqueue(raw);
        }
        event_ptr
    }

    fn raw_event(
        context: &NativeTapContext,
        event_type: CGEventType,
        event: &CGEvent,
    ) -> Option<RawCaptureEvent> {
        let key_code = || {
            u16::try_from(CGEvent::integer_value_field(
                Some(event),
                CGEventField::KeyboardEventKeycode,
            ))
            .ok()
        };
        let kind = if event_type == CGEventType::KeyDown {
            let key_code = key_code()?;
            RawCaptureKind::KeyDown {
                key_code,
                label: key_label(key_code, event),
                autorepeat: CGEvent::integer_value_field(
                    Some(event),
                    CGEventField::KeyboardEventAutorepeat,
                ) != 0,
            }
        } else if event_type == CGEventType::KeyUp {
            let key_code = key_code()?;
            RawCaptureKind::KeyUp {
                key_code,
                label: key_label(key_code, event),
            }
        } else if event_type == CGEventType::FlagsChanged {
            let key_code = key_code()?;
            RawModifier::from_key_code(key_code)?;
            RawCaptureKind::FlagsChanged {
                key_code,
                pressed: modifier_pressed(
                    key_code,
                    CGEvent::flags(Some(event)).bits(),
                    &context.pressed_modifiers,
                ),
            }
        } else if matches!(
            event_type,
            CGEventType::MouseMoved
                | CGEventType::LeftMouseDragged
                | CGEventType::RightMouseDragged
                | CGEventType::OtherMouseDragged
        ) {
            RawCaptureKind::PointerMove
        } else if matches!(
            event_type,
            CGEventType::LeftMouseDown | CGEventType::RightMouseDown | CGEventType::OtherMouseDown
        ) {
            RawCaptureKind::ButtonDown(mouse_button(event_type, event))
        } else if matches!(
            event_type,
            CGEventType::LeftMouseUp | CGEventType::RightMouseUp | CGEventType::OtherMouseUp
        ) {
            RawCaptureKind::ButtonUp(mouse_button(event_type, event))
        } else if event_type == CGEventType::ScrollWheel {
            RawCaptureKind::Scroll {
                vertical_line_delta: CGEvent::integer_value_field(
                    Some(event),
                    CGEventField::ScrollWheelEventDeltaAxis1,
                ) as f64,
                horizontal_line_delta: CGEvent::integer_value_field(
                    Some(event),
                    CGEventField::ScrollWheelEventDeltaAxis2,
                ) as f64,
                precise: CGEvent::integer_value_field(
                    Some(event),
                    CGEventField::ScrollWheelEventIsContinuous,
                ) != 0,
                // CGEvent exposes already-directed deltas but not a stable public
                // per-event natural-scrolling provenance bit for this contract.
                direction_inverted_from_device: false,
                phase: scroll_phase(CGEvent::integer_value_field(
                    Some(event),
                    CGEventField::ScrollWheelEventScrollPhase,
                )),
                momentum_phase: momentum_phase(CGEvent::integer_value_field(
                    Some(event),
                    CGEventField::ScrollWheelEventMomentumPhase,
                )),
            }
        } else {
            return None;
        };

        let location = CGEvent::location(Some(event));
        let window_id = u32::try_from(CGEvent::integer_value_field(
            Some(event),
            CGEventField::MouseEventWindowUnderMousePointer,
        ))
        .ok()
        .filter(|id| *id != 0);
        let pointer_event = matches!(
            kind,
            RawCaptureKind::PointerMove
                | RawCaptureKind::ButtonDown(_)
                | RawCaptureKind::ButtonUp(_)
                | RawCaptureKind::Scroll { .. }
        );
        let over_app_window = if pointer_event {
            window_id.is_some_and(|id| context.own_window_ids.contains(&id))
        } else {
            context.app_frontmost.load(Ordering::Acquire)
        };
        let other_window = window_id.filter(|id| {
            pointer_event && context.target_window_id.is_some_and(|target| target != *id)
        });
        // Looked up now, because the Dock may hide itself again after the click.
        let click_on_other_app = matches!(kind, RawCaptureKind::ButtonDown(_))
            && context
                .target_window_id
                .zip(other_window)
                .is_some_and(|(target, clicked)| belong_to_different_apps(target, clicked));
        let absolute_timestamp = CGEvent::timestamp(Some(event));
        let origin = context.origin_timestamp_ns.load(Ordering::Acquire);
        let origin = if origin == 0 {
            match context.origin_timestamp_ns.compare_exchange(
                0,
                absolute_timestamp,
                Ordering::SeqCst,
                Ordering::Acquire,
            ) {
                Ok(_) => absolute_timestamp,
                Err(existing) => existing,
            }
        } else {
            origin
        };
        Some(RawCaptureEvent {
            session_id: context.callback.session_id().to_string(),
            timestamp_ns: absolute_timestamp.saturating_sub(origin),
            source_pid: u32::try_from(CGEvent::integer_value_field(
                Some(event),
                CGEventField::EventSourceUnixProcessID,
            ))
            .unwrap_or(0),
            source_user_data: u64::try_from(CGEvent::integer_value_field(
                Some(event),
                CGEventField::EventSourceUserData,
            ))
            .unwrap_or(0),
            over_app_window,
            other_window,
            click_on_other_app,
            x: location.x,
            y: location.y,
            topology: context.topology.clone(),
            kind,
        })
    }

    #[cfg(feature = "macos-final-candidate")]
    fn belong_to_different_apps(one: u32, other: u32) -> bool {
        crate::platform::windows_belong_to_different_apps(one, other)
    }

    #[cfg(not(feature = "macos-final-candidate"))]
    fn belong_to_different_apps(_one: u32, _other: u32) -> bool {
        false
    }

    /// What the key types in the current layout. The screen names the other keys.
    fn key_label(key_code: u16, event: &CGEvent) -> String {
        const CHANGES_THE_CHARACTER: u64 = 0x0002_0000 | 0x0004_0000 | 0x0008_0000;
        let mut units = [0_u16; 4];
        let mut length = 0;
        // SAFETY: the event is valid here, and the buffer holds the stated length.
        unsafe {
            CGEvent::keyboard_get_unicode_string(
                Some(event),
                units.len() as _,
                &mut length,
                units.as_mut_ptr(),
            );
        }
        let typed = String::from_utf16_lossy(
            &units[..usize::try_from(length).unwrap_or(0).min(units.len())],
        );
        let plain = CGEvent::flags(Some(event)).bits() & CHANGES_THE_CHARACTER == 0;
        readable_key(&typed, plain).unwrap_or_else(|| format!("macOS key code {key_code}"))
    }

    /// The name of a key that types one visible character.
    fn readable_key(typed: &str, plain: bool) -> Option<String> {
        let mut characters = typed.chars();
        let character = characters.next()?;
        // macOS reports arrows and function keys as private characters.
        let visible = !character.is_control()
            && !character.is_whitespace()
            && !('\u{e000}'..='\u{f8ff}').contains(&character);
        (plain && visible && characters.next().is_none())
            .then(|| character.to_uppercase().collect())
    }

    fn mouse_button(event_type: CGEventType, event: &CGEvent) -> RawMouseButton {
        if matches!(
            event_type,
            CGEventType::LeftMouseDown | CGEventType::LeftMouseUp
        ) {
            return RawMouseButton::Left;
        }
        if matches!(
            event_type,
            CGEventType::RightMouseDown | CGEventType::RightMouseUp
        ) {
            return RawMouseButton::Right;
        }
        match CGEvent::integer_value_field(Some(event), CGEventField::MouseEventButtonNumber) {
            2 => RawMouseButton::Middle,
            value => RawMouseButton::Auxiliary(u8::try_from(value).unwrap_or(u8::MAX)),
        }
    }

    fn modifier_pressed(key_code: u16, flags: u64, pressed: &AtomicU64) -> bool {
        let index = u32::from(key_code);
        let bit = 1_u64.checked_shl(index).unwrap_or(0);
        let device_mask = match key_code {
            0x37 => DEVICE_LEFT_COMMAND,
            0x36 => DEVICE_RIGHT_COMMAND,
            0x38 => DEVICE_LEFT_SHIFT,
            0x3c => DEVICE_RIGHT_SHIFT,
            0x39 => ALPHA_SHIFT,
            0x3a => DEVICE_LEFT_OPTION,
            0x3d => DEVICE_RIGHT_OPTION,
            0x3b => DEVICE_LEFT_CONTROL,
            0x3e => DEVICE_RIGHT_CONTROL,
            _ => 0,
        };
        let is_pressed = device_mask != 0 && flags & device_mask != 0;
        if bit != 0 {
            if is_pressed {
                pressed.fetch_or(bit, Ordering::SeqCst);
            } else {
                pressed.fetch_and(!bit, Ordering::SeqCst);
            }
        }
        is_pressed
    }

    fn scroll_phase(value: i64) -> SchemaV2ScrollPhase {
        match value {
            SCROLL_PHASE_BEGAN => SchemaV2ScrollPhase::Began,
            SCROLL_PHASE_CHANGED => SchemaV2ScrollPhase::Changed,
            SCROLL_PHASE_ENDED => SchemaV2ScrollPhase::Ended,
            SCROLL_PHASE_CANCELLED => SchemaV2ScrollPhase::Cancelled,
            SCROLL_PHASE_MAY_BEGIN => SchemaV2ScrollPhase::MayBegin,
            _ => SchemaV2ScrollPhase::None,
        }
    }

    fn momentum_phase(value: i64) -> SchemaV2MomentumPhase {
        match value {
            SCROLL_PHASE_BEGAN => SchemaV2MomentumPhase::Began,
            SCROLL_PHASE_CHANGED => SchemaV2MomentumPhase::Changed,
            SCROLL_PHASE_ENDED => SchemaV2MomentumPhase::Ended,
            SCROLL_PHASE_CANCELLED => SchemaV2MomentumPhase::Cancelled,
            SCROLL_PHASE_MAY_BEGIN => SchemaV2MomentumPhase::MayBegin,
            _ => SchemaV2MomentumPhase::None,
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn modifier_state_preserves_left_and_right_identity() {
            let pressed = AtomicU64::new(0);
            assert!(modifier_pressed(0x38, DEVICE_LEFT_SHIFT, &pressed));
            assert!(modifier_pressed(
                0x3c,
                DEVICE_LEFT_SHIFT | DEVICE_RIGHT_SHIFT,
                &pressed
            ));
            assert!(!modifier_pressed(0x38, DEVICE_RIGHT_SHIFT, &pressed));
            assert!(!modifier_pressed(0x3c, 0, &pressed));
        }

        #[test]
        fn only_a_plain_visible_character_names_a_key() {
            assert_eq!(readable_key("x", true).as_deref(), Some("X"));
            assert_eq!(readable_key("7", true).as_deref(), Some("7"));
            assert_eq!(readable_key("!", false), None);
            for typed in ["", " ", "\r", "\u{1b}", "\u{f700}", "ab"] {
                assert_eq!(readable_key(typed, true), None);
            }
        }

        #[test]
        fn event_mask_contains_every_supported_capture_category() {
            let mask = capture_event_mask();
            for event_type in [
                CGEventType::KeyDown,
                CGEventType::KeyUp,
                CGEventType::FlagsChanged,
                CGEventType::MouseMoved,
                CGEventType::LeftMouseDown,
                CGEventType::LeftMouseUp,
                CGEventType::RightMouseDown,
                CGEventType::RightMouseUp,
                CGEventType::OtherMouseDown,
                CGEventType::OtherMouseUp,
                CGEventType::ScrollWheel,
            ] {
                assert_ne!(mask & (1_u64 << event_type.0), 0);
            }
            // NSEventTypeSystemDefined (14), which carries media-key semantics,
            // is deliberately outside the Phase 4 capture contract.
            assert_eq!(mask & (1_u64 << 14), 0);
        }
    }
}

#[cfg(target_os = "macos")]
#[allow(unused_imports)] // Exported for the opt-in native harness; production stays disabled.
pub(crate) use native_event_tap::NativeSessionEventTapAdapter;

#[derive(Clone)]
pub(crate) struct CaptureCallback {
    session_id: String,
    accepting: Arc<AtomicBool>,
    discontinuity: Arc<AtomicU8>,
    ingress: CallbackIngress<RawCaptureEvent>,
    interruption: CallbackIngress<String>,
}

impl CaptureCallback {
    pub(crate) fn session_id(&self) -> &str {
        &self.session_id
    }

    pub(crate) fn enqueue(&self, event: RawCaptureEvent) -> Result<(), CallbackEnqueueError> {
        if !self.accepting.load(Ordering::Acquire) || event.session_id != self.session_id {
            return Ok(());
        }
        match self.ingress.try_enqueue(event) {
            Ok(()) => Ok(()),
            Err(error) => {
                self.mark_discontinuity(match error {
                    CallbackEnqueueError::Full => CaptureDiscontinuity::QueueOverflow,
                    CallbackEnqueueError::Closed => CaptureDiscontinuity::RunLoopFailure,
                });
                Err(error)
            }
        }
    }

    pub(crate) fn mark_discontinuity(&self, reason: CaptureDiscontinuity) {
        publish_discontinuity(
            &self.accepting,
            &self.discontinuity,
            &self.interruption,
            reason,
        );
    }
}

fn publish_discontinuity(
    accepting: &AtomicBool,
    discontinuity: &AtomicU8,
    interruption: &CallbackIngress<String>,
    reason: CaptureDiscontinuity,
) {
    accepting.store(false, Ordering::Release);
    if discontinuity
        .compare_exchange(0, reason as u8, Ordering::SeqCst, Ordering::SeqCst)
        .is_ok()
    {
        let _ = interruption.try_enqueue(reason.message().into());
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum RecorderPhase {
    Idle,
    Starting,
    Active,
    DraftRetained,
    TeardownFailed,
}

struct CaptureState {
    phase: RecorderPhase,
    macro_id: Option<String>,
    session_id: Option<String>,
    accepting: Arc<AtomicBool>,
    discontinuity: Arc<AtomicU8>,
    interruption: Option<CallbackIngress<String>>,
    steps: Vec<SchemaV2InputStep>,
    held_keys: HashSet<u16>,
    held_buttons: HashSet<SchemaV2MouseButton>,
    last_timestamp_ns: Option<u64>,
    pointer_window: Option<PointerCoalescingWindow>,
    /// The first of the clicks on another app with nothing after them, such as the
    /// click on the Dock that brings this app back.
    trailing_click: Option<usize>,
    keyboard_layout: Option<String>,
}

#[derive(Clone, Copy)]
struct PointerCoalescingWindow {
    anchor_timestamp_ns: u64,
    previous_step_timestamp_ns: Option<u64>,
}

impl Default for CaptureState {
    fn default() -> Self {
        Self {
            phase: RecorderPhase::Idle,
            macro_id: None,
            session_id: None,
            accepting: Arc::new(AtomicBool::new(false)),
            discontinuity: Arc::new(AtomicU8::new(0)),
            interruption: None,
            steps: Vec::new(),
            held_keys: HashSet::new(),
            held_buttons: HashSet::new(),
            last_timestamp_ns: None,
            pointer_window: None,
            trailing_click: None,
            keyboard_layout: None,
        }
    }
}

struct CaptureWorker {
    stop: mpsc::SyncSender<()>,
    stopped: Receiver<()>,
    join: JoinHandle<()>,
}

#[derive(Clone)]
pub(crate) struct MacosRecorderCore<A: MacosCaptureAdapter> {
    adapter: A,
    state: Arc<Mutex<CaptureState>>,
    worker: Arc<Mutex<Option<CaptureWorker>>>,
    emergency_epoch: Arc<AtomicU64>,
    own_pid: u32,
    synthetic_marker: u64,
}

impl<A: MacosCaptureAdapter> MacosRecorderCore<A> {
    pub(crate) fn new(adapter: A, emergency_epoch: Arc<AtomicU64>, own_pid: u32) -> Self {
        Self {
            adapter,
            state: Arc::new(Mutex::new(CaptureState::default())),
            worker: Arc::new(Mutex::new(None)),
            emergency_epoch,
            own_pid,
            synthetic_marker: SYNTHETIC_EVENT_MARKER,
        }
    }

    pub(crate) fn start(
        &self,
        macro_id: String,
        keyboard_layout: Option<String>,
        preflight: CapturePreflight,
        interruption: CallbackIngress<String>,
    ) -> Result<String, String> {
        preflight.validate()?;
        if self.emergency_epoch.load(Ordering::SeqCst) != preflight.emergency_epoch {
            return Err("recording start was cancelled by emergency stop".into());
        }
        if keyboard_layout
            .as_ref()
            .is_some_and(|layout| layout.len() > MAX_LAYOUT_ID_BYTES)
        {
            return Err("keyboard layout diagnostic identifier is too long".into());
        }

        let session_id = format!("macos-recording:{}", Uuid::new_v4());
        let (accepting, discontinuity) = {
            let mut state = self.state.lock();
            if state.phase != RecorderPhase::Idle {
                return Err("recording is already active or awaiting discard".into());
            }
            state.phase = RecorderPhase::Starting;
            state.macro_id = Some(macro_id);
            state.session_id = Some(session_id.clone());
            state.accepting = Arc::new(AtomicBool::new(true));
            state.discontinuity = Arc::new(AtomicU8::new(0));
            state.interruption = Some(interruption.clone());
            state.steps.clear();
            state.held_keys.clear();
            state.held_buttons.clear();
            state.last_timestamp_ns = None;
            state.pointer_window = None;
            state.trailing_click = None;
            state.keyboard_layout = keyboard_layout;
            (state.accepting.clone(), state.discontinuity.clone())
        };
        let (ingress, receiver) = bounded_callback_channel(CALLBACK_QUEUE_CAPACITY)?;
        let callback = CaptureCallback {
            session_id: session_id.clone(),
            accepting,
            discontinuity,
            ingress,
            interruption,
        };
        if let Err(error) = self.spawn_translation_worker(receiver) {
            self.state.lock().accepting.store(false, Ordering::Release);
            self.reset_after_clean_teardown();
            return Err(error);
        }

        if let Err(error) = self.adapter.start(callback) {
            self.state.lock().accepting.store(false, Ordering::Release);
            let cleanup = self.teardown_native_and_worker().err();
            self.reset_after_clean_teardown();
            return Err(cleanup.map_or(error.clone(), |cleanup| format!("{error}; {cleanup}")));
        }
        if !self.adapter.ownership().is_fully_active() {
            self.state
                .lock()
                .discontinuity
                .store(CaptureDiscontinuity::RunLoopFailure as u8, Ordering::SeqCst);
            self.state.lock().accepting.store(false, Ordering::Release);
            let cleanup = self.teardown_native_and_worker().err();
            self.reset_after_clean_teardown();
            return Err(cleanup.map_or_else(
                || "macOS recorder startup handshake did not acquire every native resource".into(),
                |cleanup| format!("macOS recorder startup handshake failed; {cleanup}"),
            ));
        }
        if self.emergency_epoch.load(Ordering::SeqCst) != preflight.emergency_epoch {
            self.signal_discontinuity(CaptureDiscontinuity::EmergencyStop);
            let cleanup = self.teardown_native_and_worker().err();
            self.reset_after_clean_teardown();
            return Err(cleanup.map_or_else(
                || "recording start was cancelled by emergency stop".into(),
                |cleanup| format!("recording start was cancelled by emergency stop; {cleanup}"),
            ));
        }
        self.state.lock().phase = RecorderPhase::Active;
        Ok(session_id)
    }

    fn spawn_translation_worker(&self, receiver: Receiver<RawCaptureEvent>) -> Result<(), String> {
        let mut worker = self.worker.lock();
        if worker.is_some() {
            return Err("macOS recording translation worker is already active".into());
        }
        let (stop_tx, stop_rx) = mpsc::sync_channel(1);
        let (stopped_tx, stopped_rx) = mpsc::sync_channel(1);
        let state = self.state.clone();
        let own_pid = self.own_pid;
        let synthetic_marker = self.synthetic_marker;
        let join = thread::Builder::new()
            .name("amc-macos-recording-translation".into())
            .spawn(move || {
                loop {
                    if stop_rx.try_recv().is_ok() {
                        break;
                    }
                    match receiver.recv_timeout(Duration::from_millis(5)) {
                        Ok(event) => process_event(&state, event, own_pid, synthetic_marker),
                        Err(mpsc::RecvTimeoutError::Timeout) => {}
                        Err(mpsc::RecvTimeoutError::Disconnected) => break,
                    }
                }
                while let Ok(event) = receiver.try_recv() {
                    process_event(&state, event, own_pid, synthetic_marker);
                }
                let _ = stopped_tx.try_send(());
            })
            .map_err(|error| format!("failed to start macOS recording translation: {error}"))?;
        *worker = Some(CaptureWorker {
            stop: stop_tx,
            stopped: stopped_rx,
            join,
        });
        Ok(())
    }

    pub(crate) fn signal_discontinuity(&self, reason: CaptureDiscontinuity) {
        let state = self.state.lock();
        if let Some(interruption) = &state.interruption {
            publish_discontinuity(&state.accepting, &state.discontinuity, interruption, reason);
        } else {
            state.accepting.store(false, Ordering::Release);
            state
                .discontinuity
                .compare_exchange(0, reason as u8, Ordering::SeqCst, Ordering::SeqCst)
                .ok();
        }
    }

    pub(crate) fn capture_for_finalization(
        &self,
        expected_macro_id: &str,
        expected_session_id: &str,
    ) -> Result<Vec<SchemaV2InputStep>, String> {
        {
            let state = self.state.lock();
            if state.macro_id.as_deref() != Some(expected_macro_id)
                || state.session_id.as_deref() != Some(expected_session_id)
            {
                return Err("recording command belongs to a stale capture session".into());
            }
            if !matches!(
                state.phase,
                RecorderPhase::Active | RecorderPhase::DraftRetained
            ) {
                return Err("recording is not active".into());
            }
            state.accepting.store(false, Ordering::Release);
        }
        self.teardown_native_and_worker()?;
        let mut state = self.state.lock();
        state.phase = RecorderPhase::DraftRetained;
        if let Some(reason) =
            CaptureDiscontinuity::from_code(state.discontinuity.load(Ordering::SeqCst))
        {
            return Err(format!(
                "{}; the incomplete draft is retained for retry or discard",
                reason.message()
            ));
        }
        Ok(state.steps.clone())
    }

    pub(crate) fn trailing_click(&self) -> Option<usize> {
        self.state.lock().trailing_click
    }

    pub(crate) fn complete_finalization(&self) -> Result<(), String> {
        let state = self.state.lock();
        if state.phase != RecorderPhase::DraftRetained {
            return Err("recording is not awaiting finalization".into());
        }
        drop(state);
        self.reset_after_clean_teardown();
        Ok(())
    }

    pub(crate) fn discard(&self) -> Result<bool, String> {
        let was_owned = self.state.lock().phase != RecorderPhase::Idle;
        self.state.lock().accepting.store(false, Ordering::Release);
        self.teardown_native_and_worker()?;
        self.reset_after_clean_teardown();
        Ok(was_owned)
    }

    pub(crate) fn shutdown(&self) -> Result<(), String> {
        if self.state.lock().phase != RecorderPhase::Idle {
            self.signal_discontinuity(CaptureDiscontinuity::Shutdown);
        }
        self.discard().map(|_| ())
    }

    fn teardown_native_and_worker(&self) -> Result<(), String> {
        let mut errors = Vec::new();
        for result in [
            self.adapter.remove_run_loop_source(),
            self.adapter.disable_and_invalidate_tap(),
            self.stop_translation_worker(),
            self.adapter.stop_and_join_worker(),
            self.adapter.clear_context(),
        ] {
            if let Err(error) = result {
                errors.push(error);
            }
        }
        if !self.adapter.ownership().is_clear() || self.worker.lock().is_some() {
            errors
                .push("macOS recorder teardown left native or translation ownership active".into());
        }
        if errors.is_empty() {
            Ok(())
        } else {
            self.state.lock().phase = RecorderPhase::TeardownFailed;
            Err(errors.join("; "))
        }
    }

    fn stop_translation_worker(&self) -> Result<(), String> {
        let mut worker = self.worker.lock();
        let Some(active) = worker.as_ref() else {
            return Ok(());
        };
        let _ = active.stop.try_send(());
        if active.stopped.recv_timeout(WORKER_STOP_TIMEOUT).is_err() {
            return Err("timed out while stopping macOS recording translation".into());
        }
        worker
            .take()
            .expect("translation worker was present")
            .join
            .join()
            .map_err(|_| "macOS recording translation worker panicked".to_string())
    }

    fn reset_after_clean_teardown(&self) {
        if !self.adapter.ownership().is_clear() || self.worker.lock().is_some() {
            self.state.lock().phase = RecorderPhase::TeardownFailed;
            return;
        }
        *self.state.lock() = CaptureState::default();
    }

    pub(crate) fn is_active(&self) -> bool {
        self.state.lock().phase != RecorderPhase::Idle
    }

    pub(crate) fn has_retained_draft(&self) -> bool {
        self.state.lock().phase == RecorderPhase::DraftRetained
    }

    pub(crate) fn active_session_id(&self) -> Option<String> {
        let state = self.state.lock();
        (state.phase != RecorderPhase::Idle)
            .then(|| state.session_id.clone())
            .flatten()
    }

    pub(crate) fn preview_steps(
        &self,
        expected_session_id: &str,
    ) -> Result<Vec<SchemaV2InputStep>, String> {
        let state = self.state.lock();
        if state.session_id.as_deref() != Some(expected_session_id) {
            return Err("recording preview belongs to a stale capture session".into());
        }
        Ok(state.steps.clone())
    }

    pub(crate) fn diagnostic_keyboard_layout(&self) -> Option<String> {
        self.state.lock().keyboard_layout.clone()
    }
}

fn process_event(
    state: &Mutex<CaptureState>,
    event: RawCaptureEvent,
    own_pid: u32,
    synthetic_marker: u64,
) {
    let mut state = state.lock();
    // Callback admission is closed before teardown, but events already accepted
    // into the bounded queue must still drain into the same session. Otherwise a
    // final key/button release can be silently omitted from a "clean" draft.
    if state.session_id.as_deref() != Some(&event.session_id) {
        return;
    }
    if event.source_pid == own_pid && event.source_user_data == synthetic_marker {
        return;
    }
    if let Err(reason) = translate_event(&mut state, event) {
        if let Some(interruption) = &state.interruption {
            publish_discontinuity(&state.accepting, &state.discontinuity, interruption, reason);
        }
    }
}

fn translate_event(
    state: &mut CaptureState,
    event: RawCaptureEvent,
) -> Result<(), CaptureDiscontinuity> {
    if event.timestamp_ns > MAX_CAPTURE_DURATION_NS
        || state
            .last_timestamp_ns
            .is_some_and(|previous| event.timestamp_ns < previous)
    {
        return Err(CaptureDiscontinuity::RunLoopFailure);
    }

    let app_control = event.over_app_window;
    let position = || {
        SchemaV2PointerPosition::macos_quartz_global(event.x, event.y, event.topology.clone())
            .map_err(|_| CaptureDiscontinuity::RunLoopFailure)
    };
    let delay = || capture_delay_ms(state.last_timestamp_ns, event.timestamp_ns);
    let captured;

    match event.kind {
        RawCaptureKind::KeyDown {
            key_code,
            label,
            autorepeat,
        } => {
            if autorepeat || app_control || label.len() > MAX_KEY_LABEL_BYTES {
                return Ok(());
            }
            if RawModifier::from_key_code(key_code) == Some(RawModifier::Function) {
                return Ok(());
            }
            state.held_keys.insert(key_code);
            captured = Some(SchemaV2InputStep::KeyDown {
                id: Uuid::new_v4().to_string(),
                enabled: true,
                delay_ms: delay()?,
                key: macos_key(key_code, label),
            });
        }
        RawCaptureKind::KeyUp { key_code, label } => {
            if label.len() > MAX_KEY_LABEL_BYTES {
                return Ok(());
            }
            let closes_external_pair = state.held_keys.remove(&key_code);
            if app_control && !closes_external_pair {
                return Ok(());
            }
            if RawModifier::from_key_code(key_code) == Some(RawModifier::Function) {
                return Ok(());
            }
            captured = Some(SchemaV2InputStep::KeyUp {
                id: Uuid::new_v4().to_string(),
                enabled: true,
                delay_ms: delay()?,
                key: macos_key(key_code, label),
            });
        }
        RawCaptureKind::FlagsChanged { key_code, pressed } => {
            let Some(modifier) = RawModifier::from_key_code(key_code) else {
                return Ok(());
            };
            if modifier == RawModifier::Function {
                return Ok(());
            }
            let label = modifier_label(modifier).to_string();
            if pressed {
                if app_control || !state.held_keys.insert(key_code) {
                    return Ok(());
                }
                captured = Some(SchemaV2InputStep::KeyDown {
                    id: Uuid::new_v4().to_string(),
                    enabled: true,
                    delay_ms: delay()?,
                    key: macos_key(key_code, label),
                });
            } else {
                let closes_external_pair = state.held_keys.remove(&key_code);
                if app_control && !closes_external_pair {
                    return Ok(());
                }
                captured = Some(SchemaV2InputStep::KeyUp {
                    id: Uuid::new_v4().to_string(),
                    enabled: true,
                    delay_ms: delay()?,
                    key: macos_key(key_code, label),
                });
            }
        }
        RawCaptureKind::PointerMove => {
            // On the way to or from the chosen window. A drag may leave it.
            let passing = event.other_window.is_some() && state.held_buttons.is_empty();
            if app_control || passing {
                return Ok(());
            }
            let position = position()?;
            if state.pointer_window.is_some_and(|window| {
                event
                    .timestamp_ns
                    .saturating_sub(window.anchor_timestamp_ns)
                    <= POINTER_COALESCE_NS
            }) {
                if let Some(SchemaV2InputStep::PointerMove {
                    delay_ms,
                    position: current,
                    ..
                }) = state.steps.last_mut()
                {
                    *current = position;
                    *delay_ms = capture_delay_ms(
                        state
                            .pointer_window
                            .expect("coalescing window was checked")
                            .previous_step_timestamp_ns,
                        event.timestamp_ns,
                    )?;
                    state.last_timestamp_ns = Some(event.timestamp_ns);
                    return Ok(());
                }
            }
            let previous_step_timestamp_ns = state.last_timestamp_ns;
            captured = Some(SchemaV2InputStep::PointerMove {
                id: Uuid::new_v4().to_string(),
                enabled: true,
                delay_ms: delay()?,
                position,
            });
            state.pointer_window = Some(PointerCoalescingWindow {
                anchor_timestamp_ns: event.timestamp_ns,
                previous_step_timestamp_ns,
            });
        }
        RawCaptureKind::ButtonDown(raw_button) => {
            let Some(button) = supported_button(raw_button) else {
                return Ok(());
            };
            if app_control {
                return Ok(());
            }
            state.held_buttons.insert(button);
            captured = Some(SchemaV2InputStep::ButtonDown {
                id: Uuid::new_v4().to_string(),
                enabled: true,
                delay_ms: delay()?,
                button,
                position: position()?,
            });
        }
        RawCaptureKind::ButtonUp(raw_button) => {
            let Some(button) = supported_button(raw_button) else {
                return Ok(());
            };
            let closes_external_pair = state.held_buttons.remove(&button);
            if app_control && !closes_external_pair {
                return Ok(());
            }
            captured = Some(SchemaV2InputStep::ButtonUp {
                id: Uuid::new_v4().to_string(),
                enabled: true,
                delay_ms: delay()?,
                button,
                position: position()?,
            });
        }
        RawCaptureKind::Scroll {
            vertical_line_delta,
            horizontal_line_delta,
            precise,
            direction_inverted_from_device,
            phase,
            momentum_phase,
        } => {
            if app_control {
                return Ok(());
            }
            if !vertical_line_delta.is_finite()
                || !horizontal_line_delta.is_finite()
                || horizontal_line_delta != 0.0
                || precise
                || phase != SchemaV2ScrollPhase::None
                || momentum_phase != SchemaV2MomentumPhase::None
            {
                return Err(CaptureDiscontinuity::UnsupportedInput);
            }
            if vertical_line_delta == 0.0 {
                return Ok(());
            }
            captured = Some(SchemaV2InputStep::Scroll {
                id: Uuid::new_v4().to_string(),
                enabled: true,
                delay_ms: delay()?,
                position: position()?,
                scroll: SchemaV2ScrollDelta {
                    axis: SchemaV2ScrollAxis::Vertical,
                    unit: SchemaV2ScrollUnit::Line,
                    delta: FiniteF64::new(vertical_line_delta)
                        .map_err(|_| CaptureDiscontinuity::RunLoopFailure)?,
                    precise: false,
                    direction_inverted_from_device,
                    phase: SchemaV2ScrollPhase::None,
                    momentum_phase: SchemaV2MomentumPhase::None,
                    support: SchemaV2ScrollSupport::Supported,
                },
            });
        }
    }

    if let Some(step) = captured {
        state.trailing_click = match &step {
            SchemaV2InputStep::ButtonDown { .. } if event.click_on_other_app => {
                state.trailing_click.or(Some(state.steps.len()))
            }
            SchemaV2InputStep::ButtonUp { .. } => state.trailing_click,
            _ => None,
        };
        state.steps.push(step);
        state.last_timestamp_ns = Some(event.timestamp_ns);
    }
    Ok(())
}

fn capture_delay_ms(
    previous: Option<u64>,
    current: u64,
) -> Result<JsonSafeU64, CaptureDiscontinuity> {
    let elapsed = previous.map_or(0, |previous| current.saturating_sub(previous));
    JsonSafeU64::new(elapsed / 1_000_000).map_err(|_| CaptureDiscontinuity::RunLoopFailure)
}

fn macos_key(key_code: u16, label: String) -> SchemaV2NativeKey {
    SchemaV2NativeKey::Macos { key_code, label }
}

fn supported_button(button: RawMouseButton) -> Option<SchemaV2MouseButton> {
    match button {
        RawMouseButton::Left => Some(SchemaV2MouseButton::Left),
        RawMouseButton::Right => Some(SchemaV2MouseButton::Right),
        RawMouseButton::Middle => Some(SchemaV2MouseButton::Middle),
        RawMouseButton::Auxiliary(_) => None,
    }
}

fn modifier_label(modifier: RawModifier) -> &'static str {
    match modifier {
        RawModifier::LeftCommand => "Left Command",
        RawModifier::RightCommand => "Right Command",
        RawModifier::LeftShift => "Left Shift",
        RawModifier::RightShift => "Right Shift",
        RawModifier::CapsLock => "Caps Lock",
        RawModifier::LeftOption => "Left Option",
        RawModifier::RightOption => "Right Option",
        RawModifier::LeftControl => "Left Control",
        RawModifier::RightControl => "Right Control",
        RawModifier::Function => "Function",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema_v2::{SchemaV2DisplayBounds, SchemaV2DisplaySnapshot};

    #[derive(Clone, Default)]
    struct FakeAdapter {
        state: Arc<Mutex<FakeAdapterState>>,
    }

    #[derive(Default)]
    struct FakeAdapterState {
        callback: Option<CaptureCallback>,
        ownership: NativeCaptureOwnership,
        calls: Vec<&'static str>,
        start_error: Option<String>,
        leave_context_on_clear: bool,
        advance_epoch_on_start: Option<Arc<AtomicU64>>,
    }

    impl MacosCaptureAdapter for FakeAdapter {
        fn start(&self, callback: CaptureCallback) -> Result<(), String> {
            let mut state = self.state.lock();
            state.calls.push("start");
            if let Some(epoch) = &state.advance_epoch_on_start {
                epoch.fetch_add(1, Ordering::SeqCst);
            }
            if let Some(error) = &state.start_error {
                return Err(error.clone());
            }
            state.callback = Some(callback);
            state.ownership = NativeCaptureOwnership {
                context: true,
                tap: true,
                run_loop_source: true,
                worker: true,
            };
            Ok(())
        }

        fn remove_run_loop_source(&self) -> Result<(), String> {
            let mut state = self.state.lock();
            state.calls.push("remove-source");
            state.ownership.run_loop_source = false;
            Ok(())
        }

        fn disable_and_invalidate_tap(&self) -> Result<(), String> {
            let mut state = self.state.lock();
            state.calls.push("disable-invalidate-tap");
            state.ownership.tap = false;
            Ok(())
        }

        fn stop_and_join_worker(&self) -> Result<(), String> {
            let mut state = self.state.lock();
            state.calls.push("join-native-worker");
            state.ownership.worker = false;
            Ok(())
        }

        fn clear_context(&self) -> Result<(), String> {
            let mut state = self.state.lock();
            state.calls.push("clear-context");
            if !state.leave_context_on_clear {
                state.ownership.context = false;
                state.callback = None;
            }
            Ok(())
        }

        fn ownership(&self) -> NativeCaptureOwnership {
            self.state.lock().ownership
        }
    }

    fn topology() -> SchemaV2DisplayTopology {
        SchemaV2DisplayTopology::new(vec![SchemaV2DisplaySnapshot::new(
            1,
            true,
            SchemaV2DisplayBounds::new(0.0, 0.0, 1440.0, 900.0).unwrap(),
            2880,
            1800,
            2.0,
            2.0,
        )
        .unwrap()])
        .unwrap()
    }

    fn preflight(epoch: u64) -> CapturePreflight {
        CapturePreflight {
            emergency_registered: true,
            input_monitoring_granted: true,
            secure_input_clear: true,
            gui_session_active: true,
            playback_active: false,
            emergency_epoch: epoch,
        }
    }

    fn event(session_id: &str, timestamp_ns: u64, kind: RawCaptureKind) -> RawCaptureEvent {
        RawCaptureEvent {
            session_id: session_id.into(),
            timestamp_ns,
            source_pid: 77,
            source_user_data: 0,
            over_app_window: false,
            other_window: None,
            click_on_other_app: false,
            x: 100.0,
            y: 200.0,
            topology: topology(),
            kind,
        }
    }

    fn ignored_interruption() -> CallbackIngress<String> {
        bounded_callback_channel(1).unwrap().0
    }

    fn started_with_interruption() -> (
        MacosRecorderCore<FakeAdapter>,
        FakeAdapter,
        String,
        Receiver<String>,
    ) {
        let adapter = FakeAdapter::default();
        let recorder = MacosRecorderCore::new(adapter.clone(), Arc::new(AtomicU64::new(4)), 42);
        let (interruption, interruption_receiver) = bounded_callback_channel(1).unwrap();
        let session = recorder
            .start(
                "macro-1".into(),
                Some("com.apple.keylayout.US".into()),
                preflight(4),
                interruption,
            )
            .unwrap();
        (recorder, adapter, session, interruption_receiver)
    }

    fn started() -> (MacosRecorderCore<FakeAdapter>, FakeAdapter, String) {
        let (recorder, adapter, session, _interruption_receiver) = started_with_interruption();
        (recorder, adapter, session)
    }

    fn callback(adapter: &FakeAdapter) -> CaptureCallback {
        adapter
            .state
            .lock()
            .callback
            .clone()
            .expect("capture callback")
    }

    fn flush() {
        thread::sleep(Duration::from_millis(20));
    }

    #[test]
    fn preflight_is_fail_closed_for_every_required_capability() {
        let mut value = preflight(0);
        value.emergency_registered = false;
        assert!(value.validate().unwrap_err().contains("emergency"));
        value = preflight(0);
        value.input_monitoring_granted = false;
        assert!(value.validate().unwrap_err().contains("Input Monitoring"));
        value = preflight(0);
        value.secure_input_clear = false;
        assert!(value.validate().unwrap_err().contains("Secure Input"));
        value = preflight(0);
        value.gui_session_active = false;
        assert!(value.validate().unwrap_err().contains("GUI session"));
        value = preflight(0);
        value.playback_active = true;
        assert!(value.validate().unwrap_err().contains("playback"));
    }

    #[test]
    fn startup_requires_full_native_ownership_and_cleans_failure() {
        let adapter = FakeAdapter::default();
        adapter.state.lock().start_error = Some("tap unavailable".into());
        let recorder = MacosRecorderCore::new(adapter.clone(), Arc::new(AtomicU64::new(0)), 42);
        assert!(recorder
            .start("macro".into(), None, preflight(0), ignored_interruption())
            .unwrap_err()
            .contains("tap unavailable"));
        assert!(!recorder.is_active());
        assert!(adapter.ownership().is_clear());
        assert_eq!(
            adapter.state.lock().calls,
            [
                "start",
                "remove-source",
                "disable-invalidate-tap",
                "join-native-worker",
                "clear-context"
            ]
        );
    }

    #[test]
    fn emergency_during_start_cannot_commit_and_is_cleaned() {
        let epoch = Arc::new(AtomicU64::new(7));
        let adapter = FakeAdapter::default();
        adapter.state.lock().advance_epoch_on_start = Some(epoch.clone());
        let recorder = MacosRecorderCore::new(adapter.clone(), epoch, 42);
        assert!(recorder
            .start("macro".into(), None, preflight(7), ignored_interruption())
            .unwrap_err()
            .contains("emergency stop"));
        assert!(!recorder.is_active());
        assert!(adapter.ownership().is_clear());
    }

    #[test]
    fn physical_keys_use_native_codes_and_ignore_autorepeat() {
        let (recorder, adapter, session) = started();
        callback(&adapter)
            .enqueue(event(
                &session,
                1_000_000,
                RawCaptureKind::KeyDown {
                    key_code: 0,
                    label: "A".into(),
                    autorepeat: false,
                },
            ))
            .unwrap();
        callback(&adapter)
            .enqueue(event(
                &session,
                2_000_000,
                RawCaptureKind::KeyDown {
                    key_code: 0,
                    label: "a".into(),
                    autorepeat: true,
                },
            ))
            .unwrap();
        callback(&adapter)
            .enqueue(event(
                &session,
                3_000_000,
                RawCaptureKind::KeyUp {
                    key_code: 0,
                    label: "A".into(),
                },
            ))
            .unwrap();
        flush();
        let steps = recorder.preview_steps(&session).unwrap();
        assert_eq!(steps.len(), 2);
        assert!(matches!(
            &steps[0],
            SchemaV2InputStep::KeyDown {
                key: SchemaV2NativeKey::Macos { key_code: 0, .. },
                ..
            }
        ));
        recorder.discard().unwrap();
    }

    #[test]
    fn flags_changed_preserves_left_right_and_caps_lock_pairs() {
        let (recorder, adapter, session) = started();
        for (timestamp, key_code, pressed) in [
            (1, 0x38, true),
            (2, 0x3c, true),
            (3, 0x39, true),
            (4, 0x39, false),
            (5, 0x3c, false),
            (6, 0x38, false),
        ] {
            callback(&adapter)
                .enqueue(event(
                    &session,
                    timestamp * 1_000_000,
                    RawCaptureKind::FlagsChanged { key_code, pressed },
                ))
                .unwrap();
        }
        flush();
        let steps = recorder.preview_steps(&session).unwrap();
        assert_eq!(steps.len(), 6);
        let codes = steps
            .iter()
            .map(|step| match step {
                SchemaV2InputStep::KeyDown {
                    key: SchemaV2NativeKey::Macos { key_code, .. },
                    ..
                }
                | SchemaV2InputStep::KeyUp {
                    key: SchemaV2NativeKey::Macos { key_code, .. },
                    ..
                } => *key_code,
                _ => 0,
            })
            .collect::<Vec<_>>();
        assert_eq!(codes, [0x38, 0x3c, 0x39, 0x39, 0x3c, 0x38]);
        recorder.discard().unwrap();
    }

    #[test]
    fn synthetic_and_new_app_control_input_is_excluded_but_release_pair_is_retained() {
        let (recorder, adapter, session) = started();
        let mut synthetic = event(
            &session,
            1_000_000,
            RawCaptureKind::KeyDown {
                key_code: 1,
                label: "S".into(),
                autorepeat: false,
            },
        );
        synthetic.source_pid = 42;
        synthetic.source_user_data = SYNTHETIC_EVENT_MARKER;
        callback(&adapter).enqueue(synthetic).unwrap();
        let mut down = event(
            &session,
            2_000_000,
            RawCaptureKind::ButtonDown(RawMouseButton::Left),
        );
        down.over_app_window = false;
        callback(&adapter).enqueue(down).unwrap();
        let mut up = event(
            &session,
            3_000_000,
            RawCaptureKind::ButtonUp(RawMouseButton::Left),
        );
        up.over_app_window = true;
        callback(&adapter).enqueue(up).unwrap();
        let mut app_key = event(
            &session,
            4_000_000,
            RawCaptureKind::KeyDown {
                key_code: 2,
                label: "D".into(),
                autorepeat: false,
            },
        );
        app_key.over_app_window = true;
        callback(&adapter).enqueue(app_key).unwrap();
        flush();
        let steps = recorder.preview_steps(&session).unwrap();
        assert_eq!(steps.len(), 2);
        assert!(matches!(steps[0], SchemaV2InputStep::ButtonDown { .. }));
        assert!(matches!(steps[1], SchemaV2InputStep::ButtonUp { .. }));
        recorder.discard().unwrap();
    }

    #[test]
    fn passing_moves_are_left_out_and_a_trailing_click_elsewhere_is_known() {
        let (recorder, adapter, session_id) = started();
        let callback = callback(&adapter);
        let send = |at: u64, other_window: Option<u32>, kind: RawCaptureKind| {
            let mut raw = event(&session_id, at * 1_000_000, kind);
            raw.other_window = other_window;
            raw.click_on_other_app = other_window == Some(7);
            callback.enqueue(raw).unwrap();
        };
        let left = RawMouseButton::Left;
        send(0, Some(9), RawCaptureKind::PointerMove);
        send(100, None, RawCaptureKind::PointerMove);
        send(200, None, RawCaptureKind::ButtonDown(left));
        send(300, Some(9), RawCaptureKind::PointerMove);
        send(400, Some(9), RawCaptureKind::ButtonUp(left));
        flush();
        assert_eq!(recorder.trailing_click(), None);
        assert_eq!(recorder.preview_steps(&session_id).unwrap().len(), 4);

        send(500, Some(7), RawCaptureKind::ButtonDown(left));
        send(600, Some(7), RawCaptureKind::ButtonUp(left));
        flush();
        assert_eq!(recorder.trailing_click(), Some(4));

        send(700, None, RawCaptureKind::PointerMove);
        flush();
        assert_eq!(recorder.trailing_click(), None);
        recorder.discard().unwrap();
    }

    #[test]
    fn pointer_moves_coalesce_without_crossing_button_transitions() {
        let (recorder, adapter, session) = started();
        callback(&adapter)
            .enqueue(event(&session, 1_000_000, RawCaptureKind::PointerMove))
            .unwrap();
        callback(&adapter)
            .enqueue(event(&session, 2_000_000, RawCaptureKind::PointerMove))
            .unwrap();
        callback(&adapter)
            .enqueue(event(
                &session,
                3_000_000,
                RawCaptureKind::ButtonDown(RawMouseButton::Left),
            ))
            .unwrap();
        callback(&adapter)
            .enqueue(event(&session, 4_000_000, RawCaptureKind::PointerMove))
            .unwrap();
        flush();
        let steps = recorder.preview_steps(&session).unwrap();
        assert_eq!(steps.len(), 3);
        assert!(matches!(steps[0], SchemaV2InputStep::PointerMove { .. }));
        assert!(matches!(steps[1], SchemaV2InputStep::ButtonDown { .. }));
        assert!(matches!(steps[2], SchemaV2InputStep::PointerMove { .. }));
        recorder.discard().unwrap();
    }

    #[test]
    fn pointer_coalescing_is_bounded_and_preserves_elapsed_timing() {
        let (recorder, adapter, session) = started();
        callback(&adapter)
            .enqueue(event(
                &session,
                1_000_000,
                RawCaptureKind::KeyDown {
                    key_code: 0,
                    label: "A".into(),
                    autorepeat: false,
                },
            ))
            .unwrap();
        for timestamp_ms in 11..=31 {
            callback(&adapter)
                .enqueue(event(
                    &session,
                    timestamp_ms * 1_000_000,
                    RawCaptureKind::PointerMove,
                ))
                .unwrap();
        }
        callback(&adapter)
            .enqueue(event(
                &session,
                41_000_000,
                RawCaptureKind::ButtonDown(RawMouseButton::Left),
            ))
            .unwrap();
        flush();

        let steps = recorder.preview_steps(&session).unwrap();
        let pointer_delay_ms: u64 = steps
            .iter()
            .filter_map(|step| match step {
                SchemaV2InputStep::PointerMove { delay_ms, .. } => Some(delay_ms.get()),
                _ => None,
            })
            .sum();
        let button_delay_ms = match steps.last().unwrap() {
            SchemaV2InputStep::ButtonDown { delay_ms, .. } => delay_ms.get(),
            other => panic!("expected final button down, got {other:?}"),
        };
        assert!(
            steps.len() > 3,
            "continuous movement must not debounce forever"
        );
        assert_eq!(pointer_delay_ms, 30);
        assert_eq!(button_delay_ms, 10);
        recorder.discard().unwrap();
    }

    #[test]
    fn supported_vertical_line_scroll_is_explicit_and_auxiliary_buttons_are_ignored() {
        let (recorder, adapter, session) = started();
        callback(&adapter)
            .enqueue(event(
                &session,
                1_000_000,
                RawCaptureKind::ButtonDown(RawMouseButton::Auxiliary(4)),
            ))
            .unwrap();
        callback(&adapter)
            .enqueue(event(
                &session,
                2_000_000,
                RawCaptureKind::Scroll {
                    vertical_line_delta: -3.0,
                    horizontal_line_delta: 0.0,
                    precise: false,
                    direction_inverted_from_device: true,
                    phase: SchemaV2ScrollPhase::None,
                    momentum_phase: SchemaV2MomentumPhase::None,
                },
            ))
            .unwrap();
        flush();
        let steps = recorder.preview_steps(&session).unwrap();
        assert_eq!(steps.len(), 1);
        assert!(matches!(
            &steps[0],
            SchemaV2InputStep::Scroll {
                scroll: SchemaV2ScrollDelta {
                    axis: SchemaV2ScrollAxis::Vertical,
                    unit: SchemaV2ScrollUnit::Line,
                    support: SchemaV2ScrollSupport::Supported,
                    ..
                },
                ..
            }
        ));
        recorder.discard().unwrap();
    }

    #[test]
    fn unsupported_precise_or_horizontal_scroll_stops_instead_of_coercing() {
        let (recorder, adapter, session, interruption_receiver) = started_with_interruption();
        callback(&adapter)
            .enqueue(event(
                &session,
                1_000_000,
                RawCaptureKind::Scroll {
                    vertical_line_delta: 1.0,
                    horizontal_line_delta: 2.0,
                    precise: true,
                    direction_inverted_from_device: false,
                    phase: SchemaV2ScrollPhase::Changed,
                    momentum_phase: SchemaV2MomentumPhase::None,
                },
            ))
            .unwrap();
        flush();
        assert_eq!(
            interruption_receiver
                .recv_timeout(Duration::from_millis(50))
                .expect("discontinuity must be observable without finalization"),
            CaptureDiscontinuity::UnsupportedInput.message()
        );
        let error = recorder
            .capture_for_finalization("macro-1", &session)
            .unwrap_err();
        assert!(error.contains("unsupported scroll input"));
        assert!(error.contains("retained"));
        assert!(adapter.ownership().is_clear());
        assert!(recorder.is_active());
        assert!(recorder.has_retained_draft());
        assert_eq!(
            recorder.active_session_id().as_deref(),
            Some(session.as_str())
        );
        recorder.discard().unwrap();
    }

    #[test]
    fn every_discontinuity_is_distinct_and_never_auto_reenables() {
        let variants = [
            CaptureDiscontinuity::TapDisabledByTimeout,
            CaptureDiscontinuity::TapDisabledByUserInput,
            CaptureDiscontinuity::PermissionLost,
            CaptureDiscontinuity::QueueOverflow,
            CaptureDiscontinuity::RunLoopFailure,
            CaptureDiscontinuity::SecureInputActive,
            CaptureDiscontinuity::SecureInputUnknown,
            CaptureDiscontinuity::SessionInactive,
            CaptureDiscontinuity::LifecycleLoss,
            CaptureDiscontinuity::EmergencyStop,
            CaptureDiscontinuity::Shutdown,
            CaptureDiscontinuity::UnsupportedInput,
        ];
        let mut messages = HashSet::new();
        for variant in variants {
            assert!(messages.insert(variant.message()));
            let (recorder, _adapter, session) = started();
            recorder.signal_discontinuity(variant);
            let error = recorder
                .capture_for_finalization("macro-1", &session)
                .unwrap_err();
            assert!(error.contains(variant.message()));
            assert!(recorder.is_active());
            recorder.discard().unwrap();
        }
    }

    #[test]
    fn callback_queue_overflow_marks_the_session_and_stops_accepting() {
        let (ingress, _receiver) = bounded_callback_channel(1).unwrap();
        let accepting = Arc::new(AtomicBool::new(true));
        let discontinuity = Arc::new(AtomicU8::new(0));
        let (interruption, interruption_receiver) = bounded_callback_channel(1).unwrap();
        let callback = CaptureCallback {
            session_id: "macos-recording:bounded".into(),
            accepting: accepting.clone(),
            discontinuity: discontinuity.clone(),
            ingress,
            interruption,
        };
        callback
            .enqueue(event(callback.session_id(), 0, RawCaptureKind::PointerMove))
            .unwrap();

        assert_eq!(
            callback
                .enqueue(event(callback.session_id(), 1, RawCaptureKind::PointerMove,))
                .unwrap_err(),
            CallbackEnqueueError::Full
        );
        assert!(!accepting.load(Ordering::SeqCst));
        assert_eq!(
            CaptureDiscontinuity::from_code(discontinuity.load(Ordering::SeqCst)),
            Some(CaptureDiscontinuity::QueueOverflow)
        );
        assert_eq!(
            interruption_receiver.recv().unwrap(),
            CaptureDiscontinuity::QueueOverflow.message()
        );
    }

    #[test]
    fn disconnected_translation_marks_run_loop_failure() {
        let (ingress, receiver) = bounded_callback_channel(1).unwrap();
        drop(receiver);
        let accepting = Arc::new(AtomicBool::new(true));
        let discontinuity = Arc::new(AtomicU8::new(0));
        let (interruption, interruption_receiver) = bounded_callback_channel(1).unwrap();
        let callback = CaptureCallback {
            session_id: "macos-recording:closed".into(),
            accepting: accepting.clone(),
            discontinuity: discontinuity.clone(),
            ingress,
            interruption,
        };

        assert_eq!(
            callback
                .enqueue(event(callback.session_id(), 0, RawCaptureKind::PointerMove,))
                .unwrap_err(),
            CallbackEnqueueError::Closed
        );
        assert!(!accepting.load(Ordering::SeqCst));
        assert_eq!(
            CaptureDiscontinuity::from_code(discontinuity.load(Ordering::SeqCst)),
            Some(CaptureDiscontinuity::RunLoopFailure)
        );
        assert_eq!(
            interruption_receiver.recv().unwrap(),
            CaptureDiscontinuity::RunLoopFailure.message()
        );
    }

    #[test]
    fn stale_session_events_and_commands_are_rejected() {
        let (recorder, adapter, session) = started();
        callback(&adapter)
            .enqueue(event(
                "macos-recording:stale",
                1_000_000,
                RawCaptureKind::KeyDown {
                    key_code: 0,
                    label: "A".into(),
                    autorepeat: false,
                },
            ))
            .unwrap();
        flush();
        assert!(recorder.preview_steps(&session).unwrap().is_empty());
        assert!(recorder
            .capture_for_finalization("macro-1", "macos-recording:stale")
            .unwrap_err()
            .contains("stale"));
        recorder.discard().unwrap();
    }

    #[test]
    fn clean_finalization_retains_draft_until_explicit_commit() {
        let (recorder, adapter, session) = started();
        callback(&adapter)
            .enqueue(event(
                &session,
                1_000_000,
                RawCaptureKind::KeyDown {
                    key_code: 0,
                    label: "A".into(),
                    autorepeat: false,
                },
            ))
            .unwrap();
        flush();
        assert_eq!(
            recorder
                .capture_for_finalization("macro-1", &session)
                .unwrap()
                .len(),
            1
        );
        assert!(recorder.is_active());
        assert!(recorder.has_retained_draft());
        assert_eq!(
            recorder.active_session_id().as_deref(),
            Some(session.as_str())
        );
        assert_eq!(recorder.preview_steps(&session).unwrap().len(), 1);
        recorder.complete_finalization().unwrap();
        assert!(!recorder.is_active());
        assert!(!recorder.has_retained_draft());
        assert!(recorder.active_session_id().is_none());
    }

    #[test]
    fn teardown_failure_never_claims_a_retained_draft() {
        let adapter = FakeAdapter::default();
        adapter.state.lock().leave_context_on_clear = true;
        let recorder = MacosRecorderCore::new(adapter.clone(), Arc::new(AtomicU64::new(0)), 42);
        let session = recorder
            .start("macro".into(), None, preflight(0), ignored_interruption())
            .unwrap();

        assert!(recorder
            .capture_for_finalization("macro", &session)
            .unwrap_err()
            .contains("left native"));
        assert!(recorder.is_active());
        assert!(!recorder.has_retained_draft());
        assert_eq!(
            recorder.active_session_id().as_deref(),
            Some(session.as_str())
        );

        adapter.state.lock().leave_context_on_clear = false;
        recorder.discard().unwrap();
    }

    #[test]
    fn teardown_order_is_idempotent_and_detects_surviving_ownership() {
        let (recorder, adapter, _session) = started();
        recorder.discard().unwrap();
        recorder.discard().unwrap();
        let calls = adapter.state.lock().calls.clone();
        assert_eq!(
            &calls[..6],
            [
                "start",
                "remove-source",
                "disable-invalidate-tap",
                "join-native-worker",
                "clear-context",
                "remove-source"
            ]
        );

        let adapter = FakeAdapter::default();
        adapter.state.lock().leave_context_on_clear = true;
        let recorder = MacosRecorderCore::new(adapter, Arc::new(AtomicU64::new(0)), 42);
        recorder
            .start("macro".into(), None, preflight(0), ignored_interruption())
            .unwrap();
        assert!(recorder.discard().unwrap_err().contains("left native"));
    }

    #[test]
    fn callback_cannot_enqueue_after_teardown_begins() {
        let (recorder, adapter, session) = started();
        let callback = callback(&adapter);
        recorder.discard().unwrap();
        callback
            .enqueue(event(
                &session,
                1_000_000,
                RawCaptureKind::KeyDown {
                    key_code: 0,
                    label: "A".into(),
                    autorepeat: false,
                },
            ))
            .unwrap();
        assert!(recorder.active_session_id().is_none());
    }

    #[test]
    fn accepted_tail_event_drains_after_callback_admission_closes() {
        let state = Mutex::new(CaptureState {
            phase: RecorderPhase::Active,
            macro_id: Some("macro".into()),
            session_id: Some("macos-recording:tail".into()),
            accepting: Arc::new(AtomicBool::new(false)),
            ..CaptureState::default()
        });

        process_event(
            &state,
            event(
                "macos-recording:tail",
                1_000_000,
                RawCaptureKind::KeyUp {
                    key_code: 0,
                    label: "A".into(),
                },
            ),
            42,
            SYNTHETIC_EVENT_MARKER,
        );

        assert_eq!(state.lock().steps.len(), 1);
        assert!(matches!(
            state.lock().steps[0],
            SchemaV2InputStep::KeyUp { .. }
        ));
    }

    #[test]
    fn shutdown_marks_capture_incomplete_and_releases_all_ownership() {
        let (recorder, adapter, _session) = started();

        recorder.shutdown().unwrap();

        assert!(!recorder.is_active());
        assert!(recorder.active_session_id().is_none());
        assert!(adapter.ownership().is_clear());
        assert_eq!(
            &adapter.state.lock().calls[1..],
            [
                "remove-source",
                "disable-invalidate-tap",
                "join-native-worker",
                "clear-context"
            ]
        );
    }

    #[test]
    fn layout_metadata_is_diagnostic_only() {
        let (recorder, _adapter, _session) = started();
        assert_eq!(
            recorder.diagnostic_keyboard_layout().as_deref(),
            Some("com.apple.keylayout.US")
        );
        recorder.discard().unwrap();
    }

    #[test]
    fn dead_key_labels_are_diagnostic_and_function_transitions_are_ignored() {
        let (recorder, adapter, session) = started();
        callback(&adapter)
            .enqueue(event(
                &session,
                1_000_000,
                RawCaptureKind::KeyDown {
                    key_code: 0x0e,
                    label: "Dead Acute (diagnostic only)".into(),
                    autorepeat: false,
                },
            ))
            .unwrap();
        callback(&adapter)
            .enqueue(event(
                &session,
                2_000_000,
                RawCaptureKind::FlagsChanged {
                    key_code: 0x3f,
                    pressed: true,
                },
            ))
            .unwrap();
        flush();

        let steps = recorder.preview_steps(&session).unwrap();
        assert_eq!(steps.len(), 1);
        assert!(matches!(
            &steps[0],
            SchemaV2InputStep::KeyDown {
                key: SchemaV2NativeKey::Macos { key_code: 0x0e, label },
                ..
            } if label == "Dead Acute (diagnostic only)"
        ));
        recorder.discard().unwrap();
    }
}
