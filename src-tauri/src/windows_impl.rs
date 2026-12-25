use std::{
    mem::{size_of, zeroed},
    path::Path,
    ptr::null_mut,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc, OnceLock,
    },
    thread,
    time::{Duration, Instant},
};

use parking_lot::Mutex;
use uuid::Uuid;
use windows_sys::Win32::{
    Foundation::{CloseHandle, BOOL, FILETIME, HWND, LPARAM, LRESULT, POINT, TRUE, WPARAM},
    Graphics::{
        Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED},
        Gdi::{GetMonitorInfoW, MonitorFromPoint, MONITORINFO, MONITOR_DEFAULTTONEAREST},
    },
    System::Threading::{
        GetCurrentThreadId, GetProcessTimes, OpenProcess, QueryFullProcessImageNameW,
        PROCESS_QUERY_LIMITED_INFORMATION,
    },
    UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};

use crate::{
    lifecycle::{CallbackEnqueueError, CallbackIngress},
    model::{new_step_id, InputStep, MouseButton, TargetSpec, TargetWindow},
    platform::{
        DispatchError, InputBackend, PermissionBackend, PlatformPayloadBackend, RecorderBackend,
        TargetBackend,
    },
    recording_tail::{alt_tab_start, is_alt_tab},
    run_settings::{at_point, follow_pointer, AtPointer},
    run_watch::Front,
    schema_v2::{validate_backend_platform_payload, MacroPlatform, SchemaV2PlatformPayload},
};

pub struct Backend;

#[allow(dead_code)] // Capability IPC maps these native permissions into shared state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NativePermission {
    Recorder,
    InputPosting,
    TargetControl,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NativePermissionStatus {
    Available,
}

impl PermissionBackend for Backend {
    type Permission = NativePermission;
    type Status = NativePermissionStatus;

    fn permission_status(&self, _permission: &NativePermission) -> Result<Self::Status, String> {
        Ok(NativePermissionStatus::Available)
    }

    fn request_permission(&self, _permission: &NativePermission) -> Result<Self::Status, String> {
        Ok(NativePermissionStatus::Available)
    }
}

impl PlatformPayloadBackend for Backend {
    fn validate_platform_payload(&self, payload: &SchemaV2PlatformPayload) -> Result<(), String> {
        validate_backend_platform_payload(MacroPlatform::Windows, payload)
            .map_err(|error| error.to_string())
    }
}

const XBUTTON1_VALUE: u32 = 0x0001;
const XBUTTON2_VALUE: u32 = 0x0002;
const MAX_RECORDED_STEPS: usize = 10_000;

static RECORDING_CONTEXT: OnceLock<Mutex<Option<RecordingContext>>> = OnceLock::new();

fn recording_context() -> &'static Mutex<Option<RecordingContext>> {
    RECORDING_CONTEXT.get_or_init(|| Mutex::new(None))
}

#[derive(Clone, Default)]
pub struct Recorder {
    handle: Arc<Mutex<Option<HookThread>>>,
    pending_steps: Arc<RecordingDraft>,
}

#[derive(Default)]
struct RecordingDraft {
    capture: Mutex<Option<RecordingCapture>>,
}

impl RecordingDraft {
    fn get(&self) -> Option<RecordingCapture> {
        self.capture.lock().clone()
    }

    fn replace(&self, capture: RecordingCapture) {
        *self.capture.lock() = Some(capture);
    }

    fn take(&self) -> Option<RecordingCapture> {
        self.capture.lock().take()
    }

    fn clear(&self) {
        *self.capture.lock() = None;
    }

    fn is_pending(&self) -> bool {
        self.capture.lock().is_some()
    }
}

#[derive(Clone)]
struct RecordingCapture {
    macro_id: String,
    session_id: String,
    steps: Vec<InputStep>,
    windows: Vec<isize>,
    interrupted_reason: Option<String>,
}

impl From<RecordingContext> for RecordingCapture {
    fn from(mut context: RecordingContext) -> Self {
        context.drop_last_switch();
        context.release_held_inputs();
        Self {
            macro_id: context.macro_id,
            session_id: context.session_id,
            steps: context.steps,
            windows: context.windows,
            interrupted_reason: context.interrupted_reason,
        }
    }
}

struct HookThread {
    thread_id: u32,
    join: Option<thread::JoinHandle<()>>,
    done_rx: mpsc::Receiver<()>,
}

enum HookThreadStart {
    Ready(u32),
    Installed(Result<(), String>),
}

struct RecordingContext {
    macro_id: String,
    session_id: String,
    preview: CallbackIngress<InputStep>,
    interruption: CallbackIngress<String>,
    interrupted_reason: Option<String>,
    /// Release steps for inputs that are down at this point of the recording.
    held_releases: Vec<InputStep>,
    started_at: Instant,
    recorded_elapsed_ms: u64,
    steps: Vec<InputStep>,
    /// The windows that got the recorded keys, clicks and scrolls.
    windows: Vec<isize>,
    /// Where a switch to another window began, if nothing was recorded since.
    last_switch: Option<(usize, isize)>,
}

impl RecordingContext {
    /// Leaves out what the user does in this app, such as pressing Finish, and
    /// the switch to the first window that they record. An input that is already
    /// down is still let go in the recording.
    fn append_from(&mut self, step: InputStep, window: InputWindow, now: Instant) {
        let is_release = matches!(step, InputStep::KeyUp { .. } | InputStep::MouseUp { .. });
        if is_release {
            // The press can have been left out, or come before the recording.
            if self
                .held_releases
                .iter()
                .any(|held| releases_same_input(held, &step))
            {
                self.append(step, now);
            }
            return;
        }
        match window {
            InputWindow::ThisApp => return,
            InputWindow::WindowSwitcher(_) if self.windows.is_empty() => return,
            _ if matches!(step, InputStep::MouseMove { .. }) => {}
            InputWindow::WindowSwitcher(window) => {
                self.last_switch.get_or_insert((self.steps.len(), window));
            }
            // Alt+Tab begins while the recorded window is still in front.
            InputWindow::Other(window)
                if self.last_switch.is_none() && is_alt_tab(&self.steps, &step) =>
            {
                if !self.windows.contains(&window) {
                    self.windows.push(window);
                }
                self.last_switch = Some((alt_tab_start(&self.steps), window));
            }
            // Tab repeats until the list of windows is there.
            InputWindow::Other(_) if is_alt_tab(&self.steps, &step) => {}
            InputWindow::Other(window) => {
                let switch = self.last_switch.take().map(|(_, window)| window);
                for window in switch.into_iter().chain([window]) {
                    if !self.windows.contains(&window) {
                        self.windows.push(window);
                    }
                }
            }
            InputWindow::None => {}
        }
        self.append(step, now);
    }

    /// Leaves out a switch to another window after the last recorded input. The
    /// user makes it to come back to this app.
    fn drop_last_switch(&mut self) {
        let Some((index, _)) = self.last_switch.take() else {
            return;
        };
        self.steps.truncate(index);
        self.held_releases.clear();
        for step in &self.steps {
            track_held_input(&mut self.held_releases, step);
        }
    }
    fn append(&mut self, step: InputStep, now: Instant) {
        if self.interrupted_reason.is_some() {
            return;
        }
        // Leave room to release everything that is down if capture ends here.
        let mut held_releases = self.held_releases.clone();
        track_held_input(&mut held_releases, &step);
        if self.steps.len() + 1 + held_releases.len() > MAX_RECORDED_STEPS {
            self.interrupt(format!("the {MAX_RECORDED_STEPS} step limit was reached"));
            return;
        }

        // Quantize the cumulative timeline, not each individual interval. This
        // carries sub-millisecond time forward across rapid hook callbacks.
        let elapsed_ms = (now
            .saturating_duration_since(self.started_at)
            .as_millis()
            .min(u64::MAX as u128) as u64)
            .max(self.recorded_elapsed_ms);
        let step = step.with_delay(elapsed_ms - self.recorded_elapsed_ms);
        self.recorded_elapsed_ms = elapsed_ms;
        self.steps.push(step.clone());
        self.held_releases = held_releases;

        if let Err(error) = self.preview.try_enqueue(step) {
            self.interrupt(match error {
                CallbackEnqueueError::Full => {
                    "input arrived faster than the preview could show it".into()
                }
                CallbackEnqueueError::Closed => "the recording preview stopped unexpectedly".into(),
            });
        }
    }

    /// Stop accepting input but keep what was captured, so the user can still
    /// finish and save it.
    fn interrupt(&mut self, reason: String) {
        self.release_held_inputs();
        self.interrupted_reason = Some(reason.clone());
        let _ = self.interruption.try_enqueue(reason);
    }

    /// Capture can end in the middle of a key press or a drag, for example when
    /// Enter is pressed on Stop Rec. Release what is down, because otherwise every
    /// step after the recorded part would be replayed with that input held.
    fn release_held_inputs(&mut self) {
        let pointer = self.steps.iter().rev().find_map(pointer_position);
        for release in std::mem::take(&mut self.held_releases).into_iter().rev() {
            self.steps.push(match (release, pointer) {
                (
                    InputStep::MouseUp {
                        id,
                        enabled,
                        delay_ms,
                        button,
                        ..
                    },
                    Some((x, y)),
                ) => InputStep::MouseUp {
                    id,
                    enabled,
                    delay_ms,
                    button,
                    x,
                    y,
                },
                (release, _) => release,
            });
        }
    }
}

fn pointer_position(step: &InputStep) -> Option<(i32, i32)> {
    match step {
        InputStep::MouseMove { x, y, .. }
        | InputStep::MouseDown { x, y, .. }
        | InputStep::MouseUp { x, y, .. }
        | InputStep::Wheel { x, y, .. } => Some((*x, *y)),
        _ => None,
    }
}

/// Keep one release step for each key or button that is down.
fn track_held_input(held: &mut Vec<InputStep>, step: &InputStep) {
    let release = match step {
        InputStep::KeyDown {
            vk,
            scan_code,
            extended,
            label,
            ..
        }
        | InputStep::KeyUp {
            vk,
            scan_code,
            extended,
            label,
            ..
        } => InputStep::KeyUp {
            id: new_step_id(),
            enabled: true,
            delay_ms: 0,
            vk: *vk,
            scan_code: *scan_code,
            extended: *extended,
            label: label.clone(),
        },
        InputStep::MouseDown { button, x, y, .. } | InputStep::MouseUp { button, x, y, .. } => {
            InputStep::MouseUp {
                id: new_step_id(),
                enabled: true,
                delay_ms: 0,
                button: *button,
                x: *x,
                y: *y,
            }
        }
        _ => return,
    };
    held.retain(|other| !releases_same_input(other, &release));
    if matches!(
        step,
        InputStep::KeyDown { .. } | InputStep::MouseDown { .. }
    ) {
        held.push(release);
    }
}

fn releases_same_input(left: &InputStep, right: &InputStep) -> bool {
    match (left, right) {
        (
            InputStep::KeyUp {
                vk: left_vk,
                scan_code: left_scan,
                extended: left_extended,
                ..
            },
            InputStep::KeyUp {
                vk,
                scan_code,
                extended,
                ..
            },
        ) => left_vk == vk && left_scan == scan_code && left_extended == extended,
        (InputStep::MouseUp { button: left, .. }, InputStep::MouseUp { button, .. }) => {
            left == button
        }
        _ => false,
    }
}

#[derive(Debug)]
struct ProcessIdentity {
    exe_name: String,
    exe_path: String,
    started_at: String,
}

impl Recorder {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn start(
        &self,
        macro_id: String,
        preview: CallbackIngress<InputStep>,
        interruption: CallbackIngress<String>,
    ) -> Result<String, String> {
        let mut active = self.handle.lock();
        if active.is_some() || self.pending_steps.is_pending() {
            return Err("recording is already active".into());
        }

        let session_id = Uuid::new_v4().to_string();
        *recording_context().lock() = Some(RecordingContext {
            macro_id,
            session_id: session_id.clone(),
            preview,
            interruption,
            interrupted_reason: None,
            held_releases: Vec::new(),
            started_at: Instant::now(),
            recorded_elapsed_ms: 0,
            steps: Vec::new(),
            windows: Vec::new(),
            last_switch: None,
        });

        let startup_cancel = Arc::new(AtomicBool::new(false));
        let hook_startup_cancel = startup_cancel.clone();
        let (tx, rx) = mpsc::channel();
        let (done_tx, done_rx) = mpsc::channel();
        let join = thread::spawn(move || {
            run_hook_thread(tx, hook_startup_cancel);
            let _ = done_tx.send(());
        });
        let thread_id = match wait_for_hook_thread_start(&rx, &startup_cancel) {
            Ok(thread_id) => thread_id,
            Err(error) => {
                *recording_context().lock() = None;
                return match done_rx.recv_timeout(Duration::from_secs(2)) {
                    Ok(()) | Err(mpsc::RecvTimeoutError::Disconnected) => match join.join() {
                        Ok(()) => Err(error),
                        Err(_) => Err(format!(
                            "{error}; Windows recording hook thread panicked during failed startup"
                        )),
                    },
                    Err(mpsc::RecvTimeoutError::Timeout) => Err(format!(
                        "{error}; timed out while cleaning up failed Windows recording hook startup"
                    )),
                };
            }
        };

        *active = Some(HookThread {
            thread_id,
            join: Some(join),
            done_rx,
        });
        Ok(session_id)
    }

    pub fn capture_for_finalization(
        &self,
        expected_macro_id: &str,
        expected_session_id: &str,
    ) -> Result<Vec<InputStep>, String> {
        if let Some(capture) = self.pending_steps.get() {
            return capture.steps_for_finalization(expected_macro_id, expected_session_id);
        }

        let active_session_id = recording_context()
            .lock()
            .as_ref()
            .map(|context| context.session_id.clone())
            .ok_or_else(|| "recording is not active".to_string())?;
        if active_session_id != expected_session_id {
            return Err(format!(
                "recording session changed from '{expected_session_id}' to '{active_session_id}'; discard or finish the current recording explicitly"
            ));
        }

        let capture = self.stop_hook()?;
        self.pending_steps.replace(capture.clone());
        capture.steps_for_finalization(expected_macro_id, expected_session_id)
    }

    pub fn complete_finalization(&self) {
        self.pending_steps.clear();
    }

    fn stop_hook(&self) -> Result<RecordingCapture, String> {
        let mut active = self.handle.lock();
        let Some(hook_thread) = active.as_mut() else {
            return Err("recording is not active".into());
        };
        let stop_result = stop_hook_thread(hook_thread);
        if hook_thread.join.is_some() {
            if let Err(error) = &stop_result {
                return Err(error.clone());
            }
        }
        active.take();
        stop_result?;

        let capture = recording_context()
            .lock()
            .take()
            .map(RecordingCapture::from)
            .ok_or_else(|| "recording context was unavailable during stop".to_string())?;

        Ok(capture)
    }

    pub fn discard_active(&self) -> Result<bool, String> {
        let mut active = self.handle.lock();
        let had_pending_steps = self.pending_steps.take().is_some();
        let was_active = active.is_some() || had_pending_steps;
        if let Some(hook_thread) = active.as_mut() {
            let stop_result = stop_hook_thread(hook_thread);
            if hook_thread.join.is_some() {
                if let Err(error) = &stop_result {
                    return Err(error.clone());
                }
            }
            active.take();
            stop_result?;
        }

        *recording_context().lock() = None;
        Ok(was_active)
    }

    pub fn shutdown(&self) -> Result<(), String> {
        self.discard_active().map(|_| ())
    }

    pub fn is_active(&self) -> bool {
        self.handle.lock().is_some() || self.pending_steps.is_pending()
    }

    pub fn has_retained_draft(&self) -> bool {
        self.pending_steps.is_pending()
    }

    pub fn active_session_id(&self) -> Option<String> {
        self.pending_steps
            .get()
            .map(|capture| capture.session_id)
            .or_else(|| {
                recording_context()
                    .lock()
                    .as_ref()
                    .map(|context| context.session_id.clone())
            })
    }

    /// The window that got everything in the captured recording. None if there
    /// were several, or if it is not a window that a macro can play into.
    pub fn recorded_window(&self) -> Option<TargetSpec> {
        let [window] = self.pending_steps.get()?.windows[..] else {
            return None;
        };
        list_targets()
            .ok()?
            .into_iter()
            .find_map(|target| match target {
                TargetWindow::Windows {
                    hwnd,
                    process_id,
                    exe_name,
                    exe_path,
                    process_started_at,
                    title,
                } if hwnd == window => Some(TargetSpec::Window {
                    hwnd,
                    process_id,
                    exe_name,
                    exe_path,
                    process_started_at,
                    title,
                }),
                _ => None,
            })
    }

    /// Why capture ended before the user finished it, if it did.
    pub fn interrupted_reason(&self) -> Option<String> {
        match self.pending_steps.get() {
            Some(capture) => capture.interrupted_reason,
            None => recording_context()
                .lock()
                .as_ref()
                .and_then(|context| context.interrupted_reason.clone()),
        }
    }

    pub fn preview_steps_for(&self, expected_macro_id: &str) -> Result<Vec<InputStep>, String> {
        if let Some(capture) = self.pending_steps.get() {
            return capture.steps_for(expected_macro_id);
        }

        let context = recording_context().lock();
        let context = context
            .as_ref()
            .ok_or_else(|| "recording is not active".to_string())?;
        if context.macro_id != expected_macro_id {
            return Err(format!(
                "recording belongs to macro '{}', not '{}'",
                context.macro_id, expected_macro_id
            ));
        }
        Ok(context.steps.clone())
    }
}

fn stop_hook_thread(hook_thread: &mut HookThread) -> Result<(), String> {
    stop_hook_thread_with(hook_thread, Duration::from_secs(2), |thread_id| {
        let posted = unsafe { PostThreadMessageW(thread_id, WM_QUIT, 0, 0) };
        if posted == 0 {
            Err(last_os_error("PostThreadMessageW recording shutdown"))
        } else {
            Ok(())
        }
    })
}

fn stop_hook_thread_with(
    hook_thread: &mut HookThread,
    timeout: Duration,
    mut request_stop: impl FnMut(u32) -> Result<(), String>,
) -> Result<(), String> {
    let Some(join) = hook_thread.join.as_ref() else {
        return Ok(());
    };
    if !join.is_finished() {
        if let Err(error) = request_stop(hook_thread.thread_id) {
            if !join.is_finished() {
                return Err(error);
            }
        }
    }

    match hook_thread.done_rx.recv_timeout(timeout) {
        Ok(()) | Err(mpsc::RecvTimeoutError::Disconnected) => {}
        Err(mpsc::RecvTimeoutError::Timeout) => {
            return Err("timed out while stopping Windows recording hooks".into());
        }
    }

    hook_thread
        .join
        .take()
        .expect("recording hook completion was observed")
        .join()
        .map_err(|_| "Windows recording hook thread panicked during shutdown".to_string())
}

impl RecorderBackend for Recorder {
    type Step = InputStep;

    fn start(
        &self,
        macro_id: String,
        preview: CallbackIngress<InputStep>,
        interruption: CallbackIngress<String>,
    ) -> Result<String, String> {
        Recorder::start(self, macro_id, preview, interruption)
    }

    fn capture_for_finalization(
        &self,
        expected_macro_id: &str,
        expected_session_id: &str,
    ) -> Result<Vec<InputStep>, String> {
        Recorder::capture_for_finalization(self, expected_macro_id, expected_session_id)
    }

    fn complete_finalization(&self) {
        Recorder::complete_finalization(self);
    }

    fn discard_active(&self) -> Result<bool, String> {
        Recorder::discard_active(self)
    }

    fn shutdown(&self) -> Result<(), String> {
        Recorder::shutdown(self)
    }

    fn is_active(&self) -> bool {
        Recorder::is_active(self)
    }

    fn has_retained_draft(&self) -> bool {
        Recorder::has_retained_draft(self)
    }

    fn active_session_id(&self) -> Option<String> {
        Recorder::active_session_id(self)
    }

    fn interrupted_reason(&self) -> Option<String> {
        Recorder::interrupted_reason(self)
    }

    fn preview_steps_for(&self, expected_macro_id: &str) -> Result<Vec<InputStep>, String> {
        Recorder::preview_steps_for(self, expected_macro_id)
    }
}

impl RecordingCapture {
    fn steps_for_finalization(
        &self,
        expected_macro_id: &str,
        expected_session_id: &str,
    ) -> Result<Vec<InputStep>, String> {
        if self.session_id != expected_session_id {
            return Err(format!(
                "recording session changed from '{expected_session_id}' to '{}'; discard or finish the current recording explicitly",
                self.session_id
            ));
        }
        self.steps_for(expected_macro_id)
    }

    fn steps_for(&self, expected_macro_id: &str) -> Result<Vec<InputStep>, String> {
        if self.macro_id != expected_macro_id {
            return Err(format!(
                "recording belongs to macro '{}', not '{}'; select the original macro or discard the recording",
                self.macro_id, expected_macro_id
            ));
        }
        Ok(self.steps.clone())
    }
}

fn wait_for_hook_thread_start(
    rx: &mpsc::Receiver<HookThreadStart>,
    startup_cancel: &AtomicBool,
) -> Result<u32, String> {
    let deadline = Instant::now() + Duration::from_secs(2);
    let mut thread_id = None;

    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return cancel_hook_startup(thread_id, startup_cancel);
        }

        match rx.recv_timeout(remaining) {
            Ok(HookThreadStart::Ready(id)) => thread_id = Some(id),
            Ok(HookThreadStart::Installed(Ok(()))) => {
                return thread_id.ok_or_else(|| {
                    "Windows input hook thread installed hooks before reporting its thread id"
                        .into()
                });
            }
            Ok(HookThreadStart::Installed(Err(error))) => {
                return Err(error);
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {
                return cancel_hook_startup(thread_id, startup_cancel);
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                return Err("Windows input hook thread exited during startup".into());
            }
        }
    }
}

fn cancel_hook_startup(thread_id: Option<u32>, startup_cancel: &AtomicBool) -> Result<u32, String> {
    startup_cancel.store(true, Ordering::SeqCst);
    if let Some(thread_id) = thread_id {
        unsafe {
            PostThreadMessageW(thread_id, WM_QUIT, 0, 0);
        }
    }

    Err("timed out while installing Windows input hooks".into())
}

fn run_hook_thread(started_tx: mpsc::Sender<HookThreadStart>, startup_cancel: Arc<AtomicBool>) {
    unsafe {
        let thread_id = GetCurrentThreadId();
        let mut queue_msg = zeroed::<MSG>();
        PeekMessageW(&mut queue_msg, null_mut(), WM_USER, WM_USER, PM_NOREMOVE);
        let _ = started_tx.send(HookThreadStart::Ready(thread_id));

        if startup_cancel.load(Ordering::SeqCst) {
            return;
        }

        let keyboard_hook = SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard_proc), null_mut(), 0);
        if keyboard_hook.is_null() {
            let _ = started_tx.send(HookThreadStart::Installed(Err(last_os_error(
                "SetWindowsHookExW keyboard",
            ))));
            return;
        }

        if startup_cancel.load(Ordering::SeqCst) {
            UnhookWindowsHookEx(keyboard_hook);
            let _ = started_tx.send(HookThreadStart::Installed(Err(
                "Windows input hook startup was cancelled".into(),
            )));
            return;
        }

        let mouse_hook = SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_proc), null_mut(), 0);
        if mouse_hook.is_null() {
            UnhookWindowsHookEx(keyboard_hook);
            let _ = started_tx.send(HookThreadStart::Installed(Err(last_os_error(
                "SetWindowsHookExW mouse",
            ))));
            return;
        }

        if startup_cancel.load(Ordering::SeqCst) {
            UnhookWindowsHookEx(keyboard_hook);
            UnhookWindowsHookEx(mouse_hook);
            let _ = started_tx.send(HookThreadStart::Installed(Err(
                "Windows input hook startup was cancelled".into(),
            )));
            return;
        }

        let _ = started_tx.send(HookThreadStart::Installed(Ok(())));

        let mut msg = zeroed::<MSG>();
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        UnhookWindowsHookEx(keyboard_hook);
        UnhookWindowsHookEx(mouse_hook);
    }
}

unsafe extern "system" fn keyboard_proc(code: i32, w_param: WPARAM, l_param: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        let keyboard = *(l_param as *const KBDLLHOOKSTRUCT);
        if let Some(step) = keyboard_step_from_hook(w_param as u32, &keyboard) {
            push_recorded_step(step);
        }
    }

    CallNextHookEx(null_mut(), code, w_param, l_param)
}

unsafe extern "system" fn mouse_proc(code: i32, w_param: WPARAM, l_param: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        let mouse = *(l_param as *const MSLLHOOKSTRUCT);
        if let Some(step) = mouse_step_from_hook(w_param as u32, &mouse) {
            push_recorded_step(step);
        }
    }

    CallNextHookEx(null_mut(), code, w_param, l_param)
}

fn keyboard_step_from_hook(w_param: u32, keyboard: &KBDLLHOOKSTRUCT) -> Option<InputStep> {
    match w_param {
        WM_KEYDOWN | WM_SYSKEYDOWN => Some(InputStep::KeyDown {
            id: new_step_id(),
            enabled: true,
            delay_ms: 0,
            vk: keyboard.vkCode as u16,
            scan_code: keyboard.scanCode as u16,
            extended: keyboard.flags & LLKHF_EXTENDED != 0,
            label: key_label(keyboard.vkCode as u16),
        }),
        WM_KEYUP | WM_SYSKEYUP => Some(InputStep::KeyUp {
            id: new_step_id(),
            enabled: true,
            delay_ms: 0,
            vk: keyboard.vkCode as u16,
            scan_code: keyboard.scanCode as u16,
            extended: keyboard.flags & LLKHF_EXTENDED != 0,
            label: key_label(keyboard.vkCode as u16),
        }),
        _ => None,
    }
}

fn mouse_step_from_hook(w_param: u32, mouse: &MSLLHOOKSTRUCT) -> Option<InputStep> {
    let x = mouse.pt.x;
    let y = mouse.pt.y;
    match w_param {
        WM_MOUSEMOVE => Some(InputStep::MouseMove {
            id: new_step_id(),
            enabled: true,
            delay_ms: 0,
            x,
            y,
        }),
        WM_LBUTTONDOWN => Some(mouse_button_step(true, MouseButton::Left, x, y)),
        WM_LBUTTONUP => Some(mouse_button_step(false, MouseButton::Left, x, y)),
        WM_RBUTTONDOWN => Some(mouse_button_step(true, MouseButton::Right, x, y)),
        WM_RBUTTONUP => Some(mouse_button_step(false, MouseButton::Right, x, y)),
        WM_MBUTTONDOWN => Some(mouse_button_step(true, MouseButton::Middle, x, y)),
        WM_MBUTTONUP => Some(mouse_button_step(false, MouseButton::Middle, x, y)),
        WM_XBUTTONDOWN => Some(mouse_button_step(true, x_button(mouse.mouseData), x, y)),
        WM_XBUTTONUP => Some(mouse_button_step(false, x_button(mouse.mouseData), x, y)),
        WM_MOUSEWHEEL => Some(InputStep::Wheel {
            id: new_step_id(),
            enabled: true,
            delay_ms: 0,
            delta: high_word_signed(mouse.mouseData),
            x,
            y,
        }),
        _ => None,
    }
}

fn mouse_button_step(down: bool, button: MouseButton, x: i32, y: i32) -> InputStep {
    if down {
        InputStep::MouseDown {
            id: new_step_id(),
            enabled: true,
            delay_ms: 0,
            button,
            x,
            y,
        }
    } else {
        InputStep::MouseUp {
            id: new_step_id(),
            enabled: true,
            delay_ms: 0,
            button,
            x,
            y,
        }
    }
}

fn x_button(mouse_data: u32) -> MouseButton {
    match (mouse_data >> 16) & 0xffff {
        XBUTTON1_VALUE => MouseButton::X1,
        XBUTTON2_VALUE => MouseButton::X2,
        _ => MouseButton::X1,
    }
}

fn high_word_signed(value: u32) -> i32 {
    ((value >> 16) as i16) as i32
}

fn push_recorded_step(step: InputStep) {
    let window = input_window(&step);
    if let Some(context) = recording_context().lock().as_mut() {
        context.append_from(step, window, Instant::now());
    }
}

/// Where a recorded input goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum InputWindow {
    ThisApp,
    /// The taskbar, or the list that Alt+Tab shows.
    WindowSwitcher(isize),
    Other(isize),
    None,
}

fn class_name(hwnd: HWND) -> String {
    let mut name = [0u16; 64];
    let length = unsafe { GetClassNameW(hwnd, name.as_mut_ptr(), name.len() as i32) };
    String::from_utf16_lossy(&name[..length.max(0) as usize])
}

/// The Start menu, search and the notification area. The windows of Store apps
/// have another class.
fn is_shell_surface(hwnd: HWND) -> bool {
    class_name(hwnd) == "Windows.UI.Core.CoreWindow"
}

fn is_window_switcher(hwnd: HWND) -> bool {
    [
        "Shell_TrayWnd",
        "Shell_SecondaryTrayWnd",
        "TaskListThumbnailWnd",
        "XamlExplorerHostIslandWindow",
        "MultitaskingViewFrame",
        "ForegroundStaging",
    ]
    .contains(&class_name(hwnd).as_str())
}

/// A click goes to the window under the pointer, which comes to the front only
/// after the hook. A key goes to the window that is in front.
fn input_window(step: &InputStep) -> InputWindow {
    let hwnd = unsafe {
        match pointer_position(step) {
            Some((x, y)) => GetAncestor(WindowFromPoint(POINT { x, y }), GA_ROOT),
            None => GetForegroundWindow(),
        }
    };
    if hwnd.is_null() {
        InputWindow::None
    } else if is_own_window(hwnd) && !cfg!(feature = "native-test-harness") {
        InputWindow::ThisApp
    } else if is_window_switcher(hwnd) {
        InputWindow::WindowSwitcher(hwnd as isize)
    } else {
        InputWindow::Other(hwnd as isize)
    }
}

pub fn list_targets() -> Result<Vec<TargetWindow>, String> {
    let mut targets = Vec::<TargetWindow>::new();
    unsafe {
        let ptr = &mut targets as *mut Vec<TargetWindow>;
        if EnumWindows(Some(enum_windows_proc), ptr as LPARAM) == 0 {
            return Err(last_os_error("EnumWindows"));
        }
    }
    targets.sort_by_key(|target| match target {
        TargetWindow::Windows { title, .. } => title.to_lowercase(),
        TargetWindow::Macos { label, .. } => label.to_lowercase(),
    });
    Ok(targets)
}

impl TargetBackend for Backend {
    type Target = TargetSpec;
    type ListedTarget = TargetWindow;
    type Step = InputStep;

    fn list_targets(&self) -> Result<Vec<TargetWindow>, String> {
        list_targets()
    }

    fn focus_and_verify(&self, target: &TargetSpec) -> Result<(), String> {
        focus_target(target)
    }

    fn verify_before_step(&self, target: &TargetSpec, step: &InputStep) -> Result<(), String> {
        before_play_step(target, step)
    }
}

impl InputBackend for Backend {
    type Target = TargetSpec;
    type Step = InputStep;

    fn dispatch(
        &self,
        target: &TargetSpec,
        step: &InputStep,
        is_cancelled: &dyn Fn() -> bool,
    ) -> Result<bool, DispatchError> {
        if let InputStep::TypeText { text, .. } = step {
            if is_cancelled() {
                return Ok(false);
            }
            return type_character(text).map(|()| true);
        }
        // Each other step submits at most one INPUT. A SendInput failure therefore
        // proves that no down event was inserted and needs no matching release.
        play_step(target, step, is_cancelled).map_err(DispatchError::definitely_not_dispatched)
    }

    fn release_held(&self, step: &InputStep) -> Result<(), String> {
        release_step(step)
    }
}

unsafe fn is_selectable_target(hwnd: HWND) -> bool {
    if IsWindowVisible(hwnd) == 0 || GetWindowTextLengthW(hwnd) == 0 {
        return false;
    }
    // The desktop is a visible titled window but can never be a target.
    if hwnd == GetShellWindow() {
        return false;
    }
    let mut process_id = 0u32;
    GetWindowThreadProcessId(hwnd, &mut process_id);
    if process_id == std::process::id() {
        return false;
    }
    if GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW != 0 {
        return false;
    }
    // DWM cloaks suspended Store apps and windows on other virtual desktops
    // while they still count as visible. Keep the window if DWM cannot answer.
    let mut cloaked = 0u32;
    let known = DwmGetWindowAttribute(
        hwnd,
        DWMWA_CLOAKED as u32,
        (&mut cloaked as *mut u32).cast(),
        size_of::<u32>() as u32,
    ) == 0;
    !(known && cloaked != 0)
}

unsafe extern "system" fn enum_windows_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
    if !is_selectable_target(hwnd) {
        return TRUE;
    }

    let length = GetWindowTextLengthW(hwnd);
    let mut title_buffer = vec![0u16; length as usize + 1];
    let copied = GetWindowTextW(hwnd, title_buffer.as_mut_ptr(), title_buffer.len() as i32);
    if copied == 0 {
        return TRUE;
    }

    let title = String::from_utf16_lossy(&title_buffer[..copied as usize])
        .trim()
        .to_string();
    if title.is_empty() {
        return TRUE;
    }

    let mut process_id = 0u32;
    GetWindowThreadProcessId(hwnd, &mut process_id);
    let identity = process_identity(process_id);

    let targets = &mut *(lparam as *mut Vec<TargetWindow>);
    targets.push(TargetWindow::Windows {
        hwnd: hwnd as isize,
        process_id,
        exe_name: identity
            .as_ref()
            .map(|value| value.exe_name.clone())
            .unwrap_or_else(|| format!("pid:{process_id}")),
        exe_path: identity
            .as_ref()
            .map(|value| value.exe_path.clone())
            .unwrap_or_default(),
        process_started_at: identity.map(|value| value.started_at).unwrap_or_default(),
        title,
    });

    TRUE
}

fn process_identity(process_id: u32) -> Option<ProcessIdentity> {
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, process_id);
        if handle.is_null() {
            return None;
        }

        let mut buffer = vec![0u16; 32768];
        let mut size = buffer.len() as u32;
        let path_ok = QueryFullProcessImageNameW(handle, 0, buffer.as_mut_ptr(), &mut size);
        let mut creation_time = zeroed::<FILETIME>();
        let mut exit_time = zeroed::<FILETIME>();
        let mut kernel_time = zeroed::<FILETIME>();
        let mut user_time = zeroed::<FILETIME>();
        let times_ok = GetProcessTimes(
            handle,
            &mut creation_time,
            &mut exit_time,
            &mut kernel_time,
            &mut user_time,
        );
        CloseHandle(handle);

        if path_ok == 0 || times_ok == 0 || size == 0 {
            return None;
        }

        let exe_path = String::from_utf16_lossy(&buffer[..size as usize]);
        let exe_name = Path::new(&exe_path)
            .file_name()
            .and_then(|item| item.to_str())
            .unwrap_or(&exe_path)
            .to_string();
        let started_at = ((u64::from(creation_time.dwHighDateTime) << 32)
            | u64::from(creation_time.dwLowDateTime))
        .to_string();

        Some(ProcessIdentity {
            exe_name,
            exe_path,
            started_at,
        })
    }
}

#[cfg(feature = "native-test-harness")]
pub fn process_identity_for_native_test(process_id: u32) -> Option<(String, String)> {
    process_identity(process_id).map(|identity| (identity.exe_path, identity.started_at))
}

/// Windows names a restored window as the foreground window while it is still
/// animating and the app has not redrawn it, so leave time for both.
const RESTORE_SETTLE_TIME: Duration = Duration::from_millis(500);

/// When this app last restored a minimized target.
static LAST_RESTORE: Mutex<Option<Instant>> = Mutex::new(None);

/// Waits until a target that this app restored has had time to be drawn.
/// Returns at once when nothing was restored recently.
pub(crate) fn wait_for_restored_target(cancelled: &dyn Fn() -> bool) -> Result<(), String> {
    let restored = *LAST_RESTORE.lock();
    wait_for_restore(restored, RESTORE_SETTLE_TIME, cancelled)
}

fn wait_for_restore(
    restored: Option<Instant>,
    settle: Duration,
    cancelled: &dyn Fn() -> bool,
) -> Result<(), String> {
    let Some(restored) = restored else {
        return Ok(());
    };
    while restored.elapsed() < settle {
        if cancelled() {
            return Err("screen capture cancelled".into());
        }
        thread::sleep(Duration::from_millis(5));
    }
    Ok(())
}

const FOREGROUND_SWITCH_TIMEOUT: Duration = Duration::from_millis(500);

fn wait_until(timeout: Duration, mut done: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + timeout;
    loop {
        if done() {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        thread::sleep(Duration::from_millis(5));
    }
}

pub fn focus_target(target: &TargetSpec) -> Result<(), String> {
    let TargetSpec::Window {
        hwnd,
        exe_name,
        title,
        ..
    } = target
    else {
        return Ok(());
    };

    unsafe {
        let hwnd = *hwnd as HWND;
        ensure_target_window_is_current(target)?;

        if IsIconic(hwnd) != 0 {
            ShowWindow(hwnd, SW_RESTORE);
            *LAST_RESTORE.lock() = Some(Instant::now());
        }
        if GetForegroundWindow() == hwnd {
            return Ok(());
        }
        let refused = (SetForegroundWindow(hwnd) == 0).then(std::io::Error::last_os_error);
        // Windows can finish the switch after the call returns.
        if !wait_until(FOREGROUND_SWITCH_TIMEOUT, || GetForegroundWindow() == hwnd) {
            return Err(match refused {
                Some(error) => target_focus_error_message(title, exe_name, &error),
                None => target_focus_mismatch_message(title, exe_name),
            });
        }
    }

    Ok(())
}

pub fn before_play_step(target: &TargetSpec, step: &InputStep) -> Result<(), String> {
    let TargetSpec::Window {
        hwnd,
        exe_name,
        title,
        ..
    } = target
    else {
        return Ok(());
    };

    unsafe {
        let hwnd = *hwnd as HWND;
        ensure_target_window_is_current(target)?;

        let foreground = GetForegroundWindow();
        if foreground != hwnd {
            return Err(target_foreground_lost_message(title, exe_name, step));
        }

        ensure_mouse_point_targets_window(hwnd, title, exe_name, step)?;
    }

    Ok(())
}

/// Whether a window belongs to this app.
fn is_own_window(hwnd: HWND) -> bool {
    let mut process_id = 0;
    unsafe { GetWindowThreadProcessId(hwnd, &mut process_id) };
    process_id != 0 && process_id == std::process::id()
}

pub(crate) fn pointer_on_the_way(target: &TargetSpec) -> bool {
    let Ok((x, y)) = cursor_position() else {
        return false;
    };
    let at_point = unsafe { WindowFromPoint(POINT { x, y }) };
    let hwnd = unsafe { GetAncestor(at_point, GA_ROOT) };
    match target {
        TargetSpec::Window { hwnd: chosen, .. } => {
            hwnd as isize != *chosen && at_point as isize != *chosen
        }
        TargetSpec::Global => {
            !hwnd.is_null()
                && (is_own_window(hwnd) || is_window_switcher(hwnd) || is_shell_surface(hwnd))
        }
    }
}

pub(crate) fn front_window(target: &TargetSpec) -> Front {
    let foreground = unsafe { GetForegroundWindow() };
    match target {
        // Windows names no window while it is changing the foreground one.
        _ if foreground.is_null() => Front::Elsewhere,
        _ if is_own_window(foreground) => Front::ThisApp,
        TargetSpec::Window { hwnd, .. } if foreground as isize != *hwnd => Front::Elsewhere,
        // The user is still on the way to the window that the input is for.
        TargetSpec::Global if is_window_switcher(foreground) || is_shell_surface(foreground) => {
            Front::Elsewhere
        }
        _ => Front::Target,
    }
}

/// Confirms, without changing focus, that the target is the foreground window
/// and still the selected window.
pub(crate) fn verify_target_in_front(target: &TargetSpec) -> Result<(), String> {
    let TargetSpec::Window {
        hwnd,
        exe_name,
        title,
        ..
    } = target
    else {
        return Ok(());
    };

    // Read first: the identity checks below leave time for focus to return.
    let foreground = unsafe { GetForegroundWindow() };
    ensure_target_window_is_current(target)?;
    ensure_target_is_in_front(title, exe_name, *hwnd, foreground as isize)
}

fn ensure_target_is_in_front(
    title: &str,
    exe_name: &str,
    hwnd: isize,
    foreground: isize,
) -> Result<(), String> {
    if foreground == hwnd {
        Ok(())
    } else {
        Err(target_capture_foreground_lost_message(title, exe_name))
    }
}

fn ensure_target_window_is_current(target: &TargetSpec) -> Result<(), String> {
    let TargetSpec::Window {
        hwnd,
        process_id,
        exe_name,
        exe_path,
        process_started_at,
        title,
        ..
    } = target
    else {
        return Ok(());
    };

    unsafe {
        let hwnd = *hwnd as HWND;
        if hwnd.is_null() || IsWindow(hwnd) == 0 {
            return Err(target_unavailable_message(title, exe_name));
        }

        let mut current_process_id = 0;
        let thread_id = GetWindowThreadProcessId(hwnd, &mut current_process_id);
        if thread_id == 0 || current_process_id == 0 {
            return Err(target_unavailable_message(title, exe_name));
        }
        if current_process_id != *process_id {
            return Err(target_changed_message(
                title,
                exe_name,
                *process_id,
                current_process_id,
            ));
        }
        ensure_process_identity_matches(
            current_process_id,
            title,
            exe_name,
            exe_path,
            process_started_at,
        )
    }
}

fn ensure_process_identity_matches(
    process_id: u32,
    title: &str,
    expected_exe_name: &str,
    expected_exe_path: &str,
    expected_started_at: &str,
) -> Result<(), String> {
    let actual = process_identity(process_id);
    validate_process_identity(
        title,
        expected_exe_name,
        expected_exe_path,
        expected_started_at,
        actual.as_ref(),
    )
}

fn validate_process_identity(
    title: &str,
    expected_exe_name: &str,
    expected_exe_path: &str,
    expected_started_at: &str,
    actual: Option<&ProcessIdentity>,
) -> Result<(), String> {
    if expected_exe_path.is_empty() || expected_started_at.is_empty() {
        return Err(target_identity_missing_message(title, expected_exe_name));
    }

    match actual {
        Some(actual)
            if actual.exe_path.eq_ignore_ascii_case(expected_exe_path)
                && actual.started_at == expected_started_at =>
        {
            Ok(())
        }
        Some(actual) => Err(target_identity_changed_message(
            title,
            expected_exe_name,
            expected_exe_path,
            expected_started_at,
            actual,
        )),
        None => Err(target_executable_unverified_message(
            title,
            expected_exe_name,
        )),
    }
}

fn ensure_mouse_point_targets_window(
    hwnd: HWND,
    title: &str,
    exe_name: &str,
    step: &InputStep,
) -> Result<(), String> {
    let Some((x, y)) = mouse_point_for_step(step) else {
        return Ok(());
    };

    unsafe {
        let point = POINT { x, y };
        let window_at_point = WindowFromPoint(point);
        let root_at_point = GetAncestor(window_at_point, GA_ROOT);

        if window_at_point == hwnd || root_at_point == hwnd {
            return Ok(());
        }

        Err(target_pointer_route_message(title, exe_name, step, (x, y)))
    }
}

fn mouse_point_for_step(step: &InputStep) -> Option<(i32, i32)> {
    match step {
        InputStep::MouseMove { x, y, .. }
        | InputStep::MouseDown { x, y, .. }
        | InputStep::MouseUp { x, y, .. }
        | InputStep::Wheel { x, y, .. } => Some((*x, *y)),
        InputStep::Click { x, y, .. } => Some((*x, *y)),
        InputStep::KeyDown { .. }
        | InputStep::KeyUp { .. }
        | InputStep::Wait { .. }
        | InputStep::TypeText { .. }
        | InputStep::KeyPress { .. }
        | InputStep::LoopStart { .. }
        | InputStep::LoopEnd { .. }
        | InputStep::SetVariable { .. } => None,
    }
}

pub fn play_step(
    target: &TargetSpec,
    step: &InputStep,
    is_cancelled: impl Fn() -> bool,
) -> Result<bool, String> {
    match step {
        InputStep::KeyDown {
            vk,
            scan_code,
            extended,
            ..
        } => {
            send_key(*vk, *scan_code, *extended, false)?;
            Ok(true)
        }
        InputStep::KeyUp {
            vk,
            scan_code,
            extended,
            ..
        } => {
            send_key(*vk, *scan_code, *extended, true)?;
            Ok(true)
        }
        InputStep::MouseMove { x, y, .. } => {
            set_cursor(*x, *y)?;
            Ok(true)
        }
        InputStep::MouseDown { button, x, y, .. } => {
            set_cursor(*x, *y)?;
            if !pointer_action_is_safe(target, step, &is_cancelled)? {
                return Ok(false);
            }
            send_mouse_button_at(*x, *y, *button, true)?;
            Ok(true)
        }
        InputStep::MouseUp { button, x, y, .. } => {
            set_cursor(*x, *y)?;
            if !pointer_action_is_safe(target, step, &is_cancelled)? {
                return Ok(false);
            }
            send_mouse_button_at(*x, *y, *button, false)?;
            Ok(true)
        }
        InputStep::Wheel { delta, x, y, .. } => {
            set_cursor(*x, *y)?;
            if !pointer_action_is_safe(target, step, &is_cancelled)? {
                return Ok(false);
            }
            send_mouse_wheel_at(*x, *y, *delta)?;
            Ok(true)
        }
        InputStep::Wait { .. } => Ok(true),
        InputStep::TypeText { .. }
        | InputStep::Click { .. }
        | InputStep::KeyPress { .. }
        | InputStep::LoopStart { .. }
        | InputStep::LoopEnd { .. }
        | InputStep::SetVariable { .. } => {
            Err(format!("not a single input that can be sent: {step:?}"))
        }
    }
}

pub(crate) fn cursor_position() -> Result<(i32, i32), String> {
    let mut actual = POINT { x: 0, y: 0 };
    if unsafe { GetCursorPos(&mut actual) } == 0 {
        return Err(last_os_error("GetCursorPos"));
    }
    Ok((actual.x, actual.y))
}

pub(crate) fn nearest_screen_point((x, y): (i32, i32)) -> (i32, i32) {
    let mut info: MONITORINFO = unsafe { std::mem::zeroed() };
    info.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
    let monitor = unsafe { MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONEAREST) };
    if unsafe { GetMonitorInfoW(monitor, &mut info) } == 0 {
        return (x, y);
    }
    let area = info.rcMonitor;
    (
        x.min(area.right - 1).max(area.left),
        y.min(area.bottom - 1).max(area.top),
    )
}

/// Plays a button or wheel step that belongs to the current pointer position.
///
/// The input itself has no position, so it cannot undo a movement by the user.
/// Only a press with a random offset moves the pointer first. That uses
/// `SetCursorPos`, right after the pointer was read, because a position sent
/// with `SendInput` takes effect late enough to undo a jump made meanwhile.
pub(crate) fn play_step_at_pointer(
    target: &TargetSpec,
    step: &InputStep,
    pointer: &mut AtPointer,
    is_cancelled: impl Fn() -> bool,
) -> Result<bool, String> {
    let input = match step {
        InputStep::MouseDown { button, .. } => mouse_button_input(*button, true),
        InputStep::MouseUp { button, .. } => mouse_button_input(*button, false),
        InputStep::Wheel { delta, .. } => mouse_wheel_input(*delta),
        _ => return play_step(target, step, is_cancelled),
    };

    before_play_step(target, step)?;
    let ensure_target = |point| match target {
        TargetSpec::Window {
            hwnd,
            title,
            exe_name,
            ..
        } => {
            let step = at_point(step.clone(), point);
            ensure_mouse_point_targets_window(*hwnd as HWND, title, exe_name, &step)
        }
        _ => Ok(()),
    };
    let point = follow_pointer(pointer, cursor_position, ensure_target)?;
    if is_cancelled() {
        return Ok(false);
    }

    if point != pointer.seen {
        if unsafe { SetCursorPos(point.0, point.1) } == 0 {
            return Err(last_os_error("SetCursorPos"));
        }
        // A screen edge or the user can put the pointer elsewhere.
        let landed = cursor_position()?;
        if landed != point {
            ensure_target(landed)?;
        }
    }
    send_input(input)?;
    Ok(true)
}

fn pointer_action_is_safe(
    target: &TargetSpec,
    step: &InputStep,
    is_cancelled: &impl Fn() -> bool,
) -> Result<bool, String> {
    if is_cancelled() {
        return Ok(false);
    }
    let _ = ensure_cursor_matches_step(step)?;
    before_play_step(target, step)?;
    if let Some(actual_cursor) = ensure_cursor_matches_step(step)? {
        ensure_actual_cursor_targets_window(target, step, actual_cursor)?;
    }
    Ok(!is_cancelled())
}

fn ensure_cursor_matches_step(step: &InputStep) -> Result<Option<POINT>, String> {
    let Some((expected_x, expected_y)) = mouse_point_for_step(step) else {
        return Ok(None);
    };
    let mut actual = POINT { x: 0, y: 0 };
    if unsafe { GetCursorPos(&mut actual) } == 0 {
        return Err(last_os_error("GetCursorPos"));
    }
    if cursor_position_matches(actual.x, actual.y, expected_x, expected_y) {
        return Ok(Some(actual));
    }

    Err(format!(
        "Playback stopped before {}: the pointer moved to {},{} instead of {expected_x},{expected_y}. Keep the mouse still, check the step's coordinates, and run the macro again.",
        describe_input(step), actual.x, actual.y
    ))
}

fn ensure_actual_cursor_targets_window(
    target: &TargetSpec,
    step: &InputStep,
    actual: POINT,
) -> Result<(), String> {
    let TargetSpec::Window {
        hwnd,
        title,
        exe_name,
        ..
    } = target
    else {
        return Ok(());
    };

    unsafe {
        let expected = *hwnd as HWND;
        let window_at_cursor = WindowFromPoint(actual);
        let root_at_cursor = GetAncestor(window_at_cursor, GA_ROOT);
        if window_at_cursor == expected || root_at_cursor == expected {
            return Ok(());
        }

        Err(target_pointer_route_message(
            title,
            exe_name,
            step,
            (actual.x, actual.y),
        ))
    }
}

fn cursor_position_matches(actual_x: i32, actual_y: i32, expected_x: i32, expected_y: i32) -> bool {
    i64::from(actual_x).abs_diff(i64::from(expected_x)) <= 1
        && i64::from(actual_y).abs_diff(i64::from(expected_y)) <= 1
}

pub fn release_step(step: &InputStep) -> Result<(), String> {
    match step {
        InputStep::KeyUp {
            vk,
            scan_code,
            extended,
            ..
        } => send_key(*vk, *scan_code, *extended, true),
        InputStep::MouseUp { button, .. } => send_mouse_button(*button, false),
        InputStep::TypeText { text, .. } => send_inputs(&character_key_inputs(text, true)),
        _ => Err(format!("input step is not a held-input release: {step:?}")),
    }
}

fn set_cursor(x: i32, y: i32) -> Result<(), String> {
    send_input(mouse_move_input(x, y)?)
}

fn mouse_move_input(x: i32, y: i32) -> Result<INPUT, String> {
    let (dx, dy) = absolute_mouse_coordinates(x, y)?;
    Ok(INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx,
                dy,
                mouseData: 0,
                dwFlags: MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    })
}

fn absolute_mouse_coordinates(x: i32, y: i32) -> Result<(i32, i32), String> {
    let left = unsafe { GetSystemMetrics(SM_XVIRTUALSCREEN) };
    let top = unsafe { GetSystemMetrics(SM_YVIRTUALSCREEN) };
    let width = unsafe { GetSystemMetrics(SM_CXVIRTUALSCREEN) };
    let height = unsafe { GetSystemMetrics(SM_CYVIRTUALSCREEN) };

    if width <= 1 || height <= 1 {
        return Err(format!(
            "virtual desktop metrics are invalid: left={left}, top={top}, width={width}, height={height}"
        ));
    }

    Ok((
        normalize_absolute_mouse_coordinate(x, left, width),
        normalize_absolute_mouse_coordinate(y, top, height),
    ))
}

fn normalize_absolute_mouse_coordinate(value: i32, origin: i32, size: i32) -> i32 {
    let max = i64::from(size - 1);
    let relative = (i64::from(value) - i64::from(origin)).clamp(0, max);
    ((relative * 65_535 + (max / 2)) / max) as i32
}

fn send_key(vk: u16, scan_code: u16, extended: bool, key_up: bool) -> Result<(), String> {
    if !key_up {
        crate::emergency_keys::note_own_press(u32::from(vk));
    }
    send_input(keyboard_input(vk, scan_code, extended, key_up))
}

fn keyboard_input(vk: u16, scan_code: u16, extended: bool, key_up: bool) -> INPUT {
    let mut flags = if key_up { KEYEVENTF_KEYUP } else { 0 };
    let (virtual_key, scan) = if scan_code == 0 {
        (vk, 0)
    } else {
        flags |= KEYEVENTF_SCANCODE;
        (0, scan_code)
    };
    if extended {
        flags |= KEYEVENTF_EXTENDEDKEY;
    }

    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: virtual_key,
                wScan: scan,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: crate::emergency_keys::OWN_INPUT_TAG,
            },
        },
    }
}

/// Presses and releases one character in a single call, so that nothing can
/// come between the two halves of a character outside the basic plane.
fn type_character(text: &str) -> Result<(), DispatchError> {
    let mut inputs = character_key_inputs(text, false);
    inputs.extend(character_key_inputs(text, true));
    let Err((sent, error)) = submit_inputs(&inputs) else {
        return Ok(());
    };
    if sent == 0 {
        return Err(DispatchError::definitely_not_dispatched(error));
    }
    Err(DispatchError::may_have_dispatched(error))
}

fn character_key_inputs(text: &str, key_up: bool) -> Vec<INPUT> {
    text.encode_utf16()
        .map(|unit| INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: 0,
                    wScan: unit,
                    dwFlags: KEYEVENTF_UNICODE | if key_up { KEYEVENTF_KEYUP } else { 0 },
                    time: 0,
                    dwExtraInfo: crate::emergency_keys::OWN_INPUT_TAG,
                },
            },
        })
        .collect()
}

fn send_mouse_button(button: MouseButton, down: bool) -> Result<(), String> {
    send_input(mouse_button_input(button, down))
}

fn send_mouse_button_at(x: i32, y: i32, button: MouseButton, down: bool) -> Result<(), String> {
    let (flags, data) = mouse_button_flags(button, down);
    send_input(mouse_action_at_input(x, y, flags, data)?)
}

fn mouse_button_input(button: MouseButton, down: bool) -> INPUT {
    let (flags, data) = mouse_button_flags(button, down);

    INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx: 0,
                dy: 0,
                mouseData: data,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

fn mouse_button_flags(button: MouseButton, down: bool) -> (u32, u32) {
    match (button, down) {
        (MouseButton::Left, true) => (MOUSEEVENTF_LEFTDOWN, 0),
        (MouseButton::Left, false) => (MOUSEEVENTF_LEFTUP, 0),
        (MouseButton::Right, true) => (MOUSEEVENTF_RIGHTDOWN, 0),
        (MouseButton::Right, false) => (MOUSEEVENTF_RIGHTUP, 0),
        (MouseButton::Middle, true) => (MOUSEEVENTF_MIDDLEDOWN, 0),
        (MouseButton::Middle, false) => (MOUSEEVENTF_MIDDLEUP, 0),
        (MouseButton::X1, true) => (MOUSEEVENTF_XDOWN, XBUTTON1_VALUE),
        (MouseButton::X1, false) => (MOUSEEVENTF_XUP, XBUTTON1_VALUE),
        (MouseButton::X2, true) => (MOUSEEVENTF_XDOWN, XBUTTON2_VALUE),
        (MouseButton::X2, false) => (MOUSEEVENTF_XUP, XBUTTON2_VALUE),
    }
}

fn mouse_wheel_input(delta: i32) -> INPUT {
    INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx: 0,
                dy: 0,
                mouseData: delta as u32,
                dwFlags: MOUSEEVENTF_WHEEL,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

fn send_mouse_wheel_at(x: i32, y: i32, delta: i32) -> Result<(), String> {
    send_input(mouse_action_at_input(
        x,
        y,
        MOUSEEVENTF_WHEEL,
        delta as u32,
    )?)
}

fn mouse_action_at_input(
    x: i32,
    y: i32,
    action_flags: u32,
    mouse_data: u32,
) -> Result<INPUT, String> {
    let (dx, dy) = absolute_mouse_coordinates(x, y)?;
    Ok(INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx,
                dy,
                mouseData: mouse_data,
                dwFlags: MOUSEEVENTF_MOVE
                    | MOUSEEVENTF_ABSOLUTE
                    | MOUSEEVENTF_VIRTUALDESK
                    | action_flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    })
}

fn send_input(input: INPUT) -> Result<(), String> {
    send_inputs(std::slice::from_ref(&input))
}

fn send_inputs(inputs: &[INPUT]) -> Result<(), String> {
    submit_inputs(inputs).map_err(|(_, error)| error)
}

/// On failure, also returns how many of the inputs Windows accepted.
fn submit_inputs(inputs: &[INPUT]) -> Result<(), (u32, String)> {
    if !inputs.iter().all(is_release) {
        crate::emergency_keys::forget_last_sent_press();
    }
    let expected = inputs.len() as u32;
    let sent = unsafe { SendInput(expected, inputs.as_ptr(), size_of::<INPUT>() as i32) };
    if sent == expected {
        Ok(())
    } else {
        Err((
            sent,
            send_input_error_message(&std::io::Error::last_os_error()),
        ))
    }
}

fn is_release(input: &INPUT) -> bool {
    const MOUSE_RELEASES: u32 =
        MOUSEEVENTF_LEFTUP | MOUSEEVENTF_RIGHTUP | MOUSEEVENTF_MIDDLEUP | MOUSEEVENTF_XUP;
    unsafe {
        if input.r#type == INPUT_KEYBOARD {
            input.Anonymous.ki.dwFlags & KEYEVENTF_KEYUP != 0
        } else {
            input.Anonymous.mi.dwFlags & MOUSE_RELEASES != 0
        }
    }
}

fn key_label(vk: u16) -> String {
    match vk {
        0x08 => "Backspace".into(),
        0x09 => "Tab".into(),
        0x0D => "Enter".into(),
        0x10 => "Shift".into(),
        0x11 => "Ctrl".into(),
        0x12 => "Alt".into(),
        0x13 => "Pause".into(),
        0x14 => "CapsLock".into(),
        0x1B => "Esc".into(),
        0x20 => "Space".into(),
        0x21 => "PageUp".into(),
        0x22 => "PageDown".into(),
        0x23 => "End".into(),
        0x24 => "Home".into(),
        0x25 => "Left".into(),
        0x26 => "Up".into(),
        0x27 => "Right".into(),
        0x28 => "Down".into(),
        0x2D => "Insert".into(),
        0x2E => "Delete".into(),
        0x30..=0x39 | 0x41..=0x5A => char::from_u32(vk as u32)
            .map(|item| item.to_string())
            .unwrap_or_else(|| format!("VK {}", vk)),
        0x70..=0x87 => format!("F{}", vk - 0x6F),
        _ => format!("VK {}", vk),
    }
}

fn last_os_error(context: &str) -> String {
    format!("{} failed: {}", context, std::io::Error::last_os_error())
}

fn target_name(title: &str, exe_name: &str) -> String {
    if title.trim().is_empty() {
        exe_name.to_string()
    } else {
        format!("{} ({})", title, exe_name)
    }
}

fn target_unavailable_message(title: &str, exe_name: &str) -> String {
    format!(
        "Target window unavailable: {} is no longer open. Refresh targets and select the intended open window before replay.",
        target_name(title, exe_name)
    )
}

fn target_changed_message(
    title: &str,
    exe_name: &str,
    expected_process_id: u32,
    actual_process_id: u32,
) -> String {
    format!(
        "Target window changed: {} now belongs to process {} instead of expected process {}. Refresh targets and select the intended window before replay.",
        target_name(title, exe_name),
        actual_process_id,
        expected_process_id
    )
}

fn target_identity_missing_message(title: &str, expected_exe_name: &str) -> String {
    format!(
        "Target validation failed for {}: this saved target lacks a durable process identity. Refresh targets and reselect the intended window before replay.",
        target_name(title, expected_exe_name)
    )
}

fn target_identity_changed_message(
    title: &str,
    expected_exe_name: &str,
    expected_exe_path: &str,
    expected_started_at: &str,
    actual: &ProcessIdentity,
) -> String {
    format!(
        "Target window changed: {} no longer matches the selected process instance (expected path '{}' and start token '{}', found path '{}' and start token '{}'). Refresh targets and select the intended window before replay.",
        target_name(title, expected_exe_name),
        expected_exe_path,
        expected_started_at,
        actual.exe_path,
        actual.started_at
    )
}

fn target_executable_unverified_message(title: &str, expected_exe_name: &str) -> String {
    format!(
        "Target validation failed for {}: Windows could not verify the target executable. Refresh targets and reselect the intended window, or use matching privileges with a normal target. Playback does not fall back to another window.",
        target_name(title, expected_exe_name)
    )
}

fn target_focus_error_message(title: &str, exe_name: &str, error: &std::io::Error) -> String {
    format!(
        "Target focus failed for {}: {}. Windows may block focus changes for elevated, secure-desktop, or inactive apps. Bring the target to the foreground manually, use matching privileges with a normal target, and run again. Background input is not supported.",
        target_name(title, exe_name),
        windows_failure_detail("SetForegroundWindow", "Windows did not allow focus transfer", error)
    )
}

fn target_focus_mismatch_message(title: &str, exe_name: &str) -> String {
    format!(
        "Target focus failed for {}: Windows reported success but the selected window is not foreground. Bring the target to the foreground manually, use matching privileges with a normal target, and run again. Background input is not supported.",
        target_name(title, exe_name)
    )
}

fn send_input_error_message(error: &std::io::Error) -> String {
    format!(
        "Input replay failed: {}. Windows can block input to elevated/admin or secure-desktop apps through UIPI. Use matching privileges with a normal foreground target and run again. Background input is not supported.",
        windows_failure_detail("SendInput", "SendInput sent no input events", error)
    )
}

fn target_foreground_lost_message(title: &str, exe_name: &str, step: &InputStep) -> String {
    format!(
        "Playback stopped before {}: {} is no longer in front. Bring it forward and run the macro again.",
        describe_input(step),
        target_name(title, exe_name)
    )
}

fn target_capture_foreground_lost_message(title: &str, exe_name: &str) -> String {
    format!(
        "Window capture refused: {} is not in front, so the screen may show another window. Bring the target forward and run again.",
        target_name(title, exe_name)
    )
}

fn target_pointer_route_message(
    title: &str,
    exe_name: &str,
    step: &InputStep,
    point: (i32, i32),
) -> String {
    format!(
        "Playback stopped before {}: the point {},{} is not on {}. Another window may be covering it. Uncover the target or check the step's coordinates, and run the macro again.",
        describe_input(step),
        point.0,
        point.1,
        target_name(title, exe_name)
    )
}

/// Says what an input does, without the text that a step types.
fn describe_input(step: &InputStep) -> String {
    match step {
        InputStep::KeyDown { label, .. } => format!("pressing {label}"),
        InputStep::KeyUp { label, .. } => format!("releasing {label}"),
        InputStep::KeyPress { label, .. } => format!("pressing {label}"),
        InputStep::MouseMove { .. } => "moving the pointer".into(),
        InputStep::MouseDown { button, .. } => {
            format!("pressing the {} mouse button", button_name(*button))
        }
        InputStep::MouseUp { button, .. } => {
            format!("releasing the {} mouse button", button_name(*button))
        }
        InputStep::Click { button, .. } => {
            format!("clicking the {} mouse button", button_name(*button))
        }
        InputStep::Wheel { .. } => "turning the mouse wheel".into(),
        InputStep::Wait { .. } => "waiting".into(),
        InputStep::TypeText { .. } => "typing the next character".into(),
        InputStep::LoopStart { .. } | InputStep::LoopEnd { .. } => "repeating a loop".into(),
        InputStep::SetVariable { .. } => "changing a variable".into(),
    }
}

fn button_name(button: MouseButton) -> &'static str {
    match button {
        MouseButton::Left => "left",
        MouseButton::Right => "right",
        MouseButton::Middle => "middle",
        MouseButton::X1 => "X1",
        MouseButton::X2 => "X2",
    }
}

fn windows_failure_detail(api: &str, fallback: &str, error: &std::io::Error) -> String {
    match error.raw_os_error() {
        Some(0) | None => fallback.to_string(),
        Some(_) => format!("{fallback} ({api} failed: {error})"),
    }
}

/// Runs a check against a window that is never shown, so it does not disturb
/// the desktop, then confirms that the check left focus alone.
#[cfg(test)]
pub(crate) fn with_background_target<T>(check: impl FnOnce(&TargetSpec) -> T) -> T {
    let class: Vec<u16> = "STATIC\0".encode_utf16().collect();
    let hwnd = unsafe {
        CreateWindowExW(
            0,
            class.as_ptr(),
            class.as_ptr(),
            WS_OVERLAPPEDWINDOW,
            0,
            0,
            100,
            100,
            null_mut(),
            null_mut(),
            null_mut(),
            std::ptr::null(),
        )
    };
    assert!(!hwnd.is_null());
    let process_id = std::process::id();
    let identity = process_identity(process_id).unwrap();
    let result = check(&TargetSpec::Window {
        hwnd: hwnd as isize,
        process_id,
        exe_name: identity.exe_name,
        exe_path: identity.exe_path,
        process_started_at: identity.started_at,
        title: "Background".into(),
    });
    let foreground = unsafe { GetForegroundWindow() };
    unsafe { DestroyWindow(hwnd) };
    assert_ne!(foreground, hwnd, "the check must not focus the target");
    result
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;

    use windows_sys::Win32::Foundation::POINT;

    use super::*;

    fn owned_recording_context(
        preview_capacity: usize,
    ) -> (
        RecordingContext,
        mpsc::Receiver<InputStep>,
        mpsc::Receiver<String>,
    ) {
        let (preview, preview_rx) =
            crate::lifecycle::bounded_callback_channel(preview_capacity).unwrap();
        let (interruption, interruption_rx) =
            crate::lifecycle::bounded_callback_channel(1).unwrap();
        (
            RecordingContext {
                macro_id: "macro-owned".into(),
                session_id: "session-owned".into(),
                preview,
                interruption,
                interrupted_reason: None,
                held_releases: Vec::new(),
                started_at: Instant::now(),
                recorded_elapsed_ms: 0,
                steps: Vec::new(),
                windows: Vec::new(),
                last_switch: None,
            },
            preview_rx,
            interruption_rx,
        )
    }

    fn named_key(id: &str, vk: u16, down: bool) -> InputStep {
        serde_json::from_value(serde_json::json!({
            "type": if down { "keyDown" } else { "keyUp" }, "id": id, "enabled": true,
            "delayMs": 0, "vk": vk, "scanCode": vk, "extended": false, "label": id,
        }))
        .unwrap()
    }

    fn recorded_ids(context: &RecordingContext) -> Vec<&str> {
        context.steps.iter().map(InputStep::id).collect()
    }

    #[test]
    fn a_recording_leaves_out_this_app_and_the_switches_around_it() {
        let (mut context, _preview, _interruption) = owned_recording_context(32);
        let now = Instant::now();
        let mut add = |id, vk, down, window| {
            context.append_from(named_key(id, vk, down), window, now);
        };
        // The user's own click in this app, then the taskbar.
        add("own", 13, true, InputWindow::ThisApp);
        add("own up", 13, false, InputWindow::Other(7));
        add("first switch", 9, true, InputWindow::WindowSwitcher(3));
        add("first switch up", 9, false, InputWindow::Other(7));
        add("a", 65, true, InputWindow::Other(7));
        add("a up", 65, false, InputWindow::Other(7));
        // Back to this app to press Finish.
        add("last switch", 9, true, InputWindow::WindowSwitcher(3));
        add("last switch up", 9, false, InputWindow::WindowSwitcher(3));
        add("finish", 13, true, InputWindow::ThisApp);

        assert_eq!(
            recorded_ids(&context),
            ["a", "a up", "last switch", "last switch up"]
        );
        let capture = RecordingCapture::from(context);
        let ids: Vec<_> = capture.steps.iter().map(InputStep::id).collect();
        assert_eq!(ids, ["a", "a up"]);
        assert_eq!(capture.windows, [7]);
    }

    #[test]
    fn alt_tab_back_to_this_app_is_left_out_from_the_press_of_alt() {
        for back_in_app in [true, false] {
            let (mut context, _preview, _interruption) = owned_recording_context(32);
            let now = Instant::now();
            for (id, vk, down, window) in [
                ("a", 65, true, InputWindow::Other(7)),
                ("a up", 65, false, InputWindow::Other(7)),
                ("alt", 0xa4, true, InputWindow::Other(7)),
                ("tab", 9, true, InputWindow::Other(7)),
                ("tab again", 9, true, InputWindow::Other(7)),
                ("tab in the list", 9, true, InputWindow::WindowSwitcher(3)),
                ("tab up", 9, false, InputWindow::WindowSwitcher(3)),
                ("alt up", 0xa4, false, InputWindow::ThisApp),
            ] {
                context.append_from(named_key(id, vk, down), window, now);
            }
            if !back_in_app {
                context.append_from(named_key("b", 66, true), InputWindow::Other(8), now);
                context.append_from(named_key("b up", 66, false), InputWindow::Other(8), now);
            }
            let capture = RecordingCapture::from(context);
            let count = if back_in_app { 2 } else { 10 };
            assert_eq!(capture.steps.len(), count);
            assert_eq!(capture.windows.len(), if back_in_app { 1 } else { 2 });
        }
    }

    #[test]
    fn a_switch_between_two_recorded_windows_is_kept() {
        let (mut context, _preview, _interruption) = owned_recording_context(32);
        let now = Instant::now();
        for (id, vk, down, window) in [
            ("a", 65, true, InputWindow::Other(7)),
            ("a up", 65, false, InputWindow::Other(7)),
            ("switch", 9, true, InputWindow::WindowSwitcher(3)),
            ("switch up", 9, false, InputWindow::WindowSwitcher(3)),
            ("b", 66, true, InputWindow::Other(8)),
        ] {
            context.append_from(named_key(id, vk, down), window, now);
        }
        // A key that is still down is let go even if this app came to the front.
        context.append_from(named_key("b up", 66, false), InputWindow::ThisApp, now);

        let capture = RecordingCapture::from(context);
        let ids: Vec<_> = capture.steps.iter().map(InputStep::id).collect();
        assert_eq!(ids, ["a", "a up", "switch", "switch up", "b", "b up"]);
        assert_eq!(capture.windows, [7, 3, 8], "no single window was recorded");
    }

    fn recorded_move() -> InputStep {
        mouse_step_from_hook(
            WM_MOUSEMOVE,
            &MSLLHOOKSTRUCT {
                pt: POINT { x: -320, y: 240 },
                mouseData: 0,
                flags: LLMHF_INJECTED,
                time: 0,
                dwExtraInfo: 0,
            },
        )
        .unwrap()
    }

    fn assert_early_stop_keeps_captured_steps(context: &RecordingContext) {
        let capture = RecordingCapture {
            windows: Vec::new(),
            macro_id: context.macro_id.clone(),
            session_id: context.session_id.clone(),
            steps: context.steps.clone(),
            interrupted_reason: context.interrupted_reason.clone(),
        };
        assert!(context.interrupted_reason.is_some());
        assert_eq!(
            capture
                .steps_for_finalization(&context.macro_id, &context.session_id)
                .unwrap()
                .len(),
            context.steps.len()
        );
    }

    #[test]
    fn recording_timing_carries_sub_millisecond_intervals_across_rapid_events() {
        let (mut context, preview_rx, interruption_rx) = owned_recording_context(1);
        let started_at = context.started_at;
        for event in 1..=8_000 {
            context.append(
                recorded_move(),
                started_at + Duration::from_micros(event * 125),
            );
            let preview = preview_rx
                .try_recv()
                .expect("every rapid event is previewed");
            assert_eq!(preview.delay_ms(), if event % 8 == 0 { 1 } else { 0 });
        }
        assert_eq!(context.steps.len(), 8_000);
        assert_eq!(
            context.steps.iter().map(InputStep::delay_ms).sum::<u64>(),
            1_000
        );
        assert_eq!(context.recorded_elapsed_ms, 1_000);
        assert!(context.interrupted_reason.is_none());
        assert_eq!(interruption_rx.try_recv(), Err(mpsc::TryRecvError::Empty));
    }

    #[test]
    fn recording_timing_preserves_initial_and_ordinary_inter_event_delays() {
        let (mut context, preview_rx, interruption_rx) = owned_recording_context(1);
        let started_at = context.started_at;
        for (elapsed_us, expected_delay_ms) in [(12_500, 12), (35_750, 23), (100_000, 65)] {
            context.append(
                recorded_move(),
                started_at + Duration::from_micros(elapsed_us),
            );
            assert_eq!(preview_rx.try_recv().unwrap().delay_ms(), expected_delay_ms);
            assert_eq!(context.steps.last().unwrap().delay_ms(), expected_delay_ms);
        }
        assert_eq!(
            context.steps.iter().map(InputStep::delay_ms).sum::<u64>(),
            100
        );
        assert!(context.interrupted_reason.is_none());
        assert_eq!(interruption_rx.try_recv(), Err(mpsc::TryRecvError::Empty));
    }

    #[test]
    fn recording_full_preview_queue_interrupts_once_and_keeps_captured_steps() {
        let (mut context, preview_rx, interruption_rx) = owned_recording_context(1);
        let started_at = context.started_at;
        context.append(recorded_move(), started_at);
        context.append(recorded_move(), started_at + Duration::from_millis(1));

        let error = interruption_rx
            .try_recv()
            .expect("full queue must interrupt recording");
        assert!(error.contains("faster than the preview"));
        assert_eq!(context.steps.len(), 2);
        assert_early_stop_keeps_captured_steps(&context);

        preview_rx.try_recv().unwrap();
        context.append(recorded_move(), started_at + Duration::from_millis(2));
        assert_eq!(context.steps.len(), 2);
        assert_eq!(context.recorded_elapsed_ms, 1);
        assert!(matches!(
            preview_rx.try_recv(),
            Err(mpsc::TryRecvError::Empty)
        ));
        assert_eq!(interruption_rx.try_recv(), Err(mpsc::TryRecvError::Empty));
    }

    fn recorded_key(down: bool, vk: u16) -> InputStep {
        let (id, enabled, delay_ms) = (new_step_id(), true, 0);
        let (scan_code, extended, label) = (vk, false, format!("key {vk}"));
        if down {
            InputStep::KeyDown {
                id,
                enabled,
                delay_ms,
                vk,
                scan_code,
                extended,
                label,
            }
        } else {
            InputStep::KeyUp {
                id,
                enabled,
                delay_ms,
                vk,
                scan_code,
                extended,
                label,
            }
        }
    }

    fn recorded_left_down() -> InputStep {
        InputStep::MouseDown {
            id: new_step_id(),
            enabled: true,
            delay_ms: 0,
            button: MouseButton::Left,
            x: 1,
            y: 2,
        }
    }

    #[test]
    fn normal_stop_releases_a_key_that_is_still_down() {
        for presses in [vec![true], vec![true, false]] {
            let (mut context, _preview_rx, _interruption_rx) = owned_recording_context(2);
            let started_at = context.started_at;
            for down in presses {
                context.append(recorded_key(down, 0x0D), started_at);
            }
            let capture = RecordingCapture::from(context);
            assert!(capture.interrupted_reason.is_none());
            assert!(matches!(
                capture.steps.as_slice(),
                [
                    InputStep::KeyDown { vk: 0x0D, .. },
                    InputStep::KeyUp { vk: 0x0D, .. }
                ]
            ));
        }
    }

    #[test]
    fn early_stop_releases_held_inputs_in_reverse_order_where_capture_ended() {
        let (mut context, _preview_rx, interruption_rx) = owned_recording_context(7);
        let started_at = context.started_at;
        for step in [
            recorded_key(true, 0xA0),
            recorded_key(true, 0xA0),
            recorded_key(true, 0x41),
            recorded_key(false, 0x41),
            recorded_left_down(),
            recorded_move(),
            recorded_move(),
        ] {
            context.append(step, started_at);
        }
        assert_eq!(context.steps.len(), 7);
        context.append(recorded_move(), started_at);

        assert!(interruption_rx.try_recv().is_ok());
        assert_eq!(context.steps.len(), 10);
        assert!(matches!(
            &context.steps[8],
            InputStep::MouseUp {
                button: MouseButton::Left,
                x: -320,
                y: 240,
                delay_ms: 0,
                ..
            }
        ));
        assert!(matches!(
            &context.steps[9],
            InputStep::KeyUp {
                vk: 0xA0,
                delay_ms: 0,
                ..
            }
        ));
        assert_early_stop_keeps_captured_steps(&context);
    }

    #[test]
    fn step_limit_leaves_room_to_release_held_inputs() {
        let (mut context, preview_rx, interruption_rx) = owned_recording_context(2);
        let started_at = context.started_at;
        context.append(recorded_key(true, 0xA2), started_at);
        context.append(recorded_left_down(), started_at);
        while context.interrupted_reason.is_none() {
            while preview_rx.try_recv().is_ok() {}
            context.append(recorded_move(), started_at);
        }
        assert!(interruption_rx.try_recv().unwrap().contains("step limit"));
        assert_eq!(context.steps.len(), MAX_RECORDED_STEPS);
        assert!(matches!(
            context.steps.last().unwrap(),
            InputStep::KeyUp { vk: 0xA2, .. }
        ));
    }

    #[test]
    fn recording_closed_preview_queue_interrupts_and_keeps_captured_steps() {
        let (mut context, preview_rx, interruption_rx) = owned_recording_context(1);
        let started_at = context.started_at;
        drop(preview_rx);
        context.append(recorded_move(), started_at);

        let error = interruption_rx
            .try_recv()
            .expect("closed queue must interrupt recording");
        assert!(error.contains("preview stopped unexpectedly"));
        assert_early_stop_keeps_captured_steps(&context);

        context.append(recorded_move(), started_at + Duration::from_millis(1));
        assert_eq!(context.steps.len(), 1);
        assert_eq!(interruption_rx.try_recv(), Err(mpsc::TryRecvError::Empty));
    }

    #[test]
    fn recording_step_capacity_interrupts_without_appending_or_previewing_excess_input() {
        let (mut context, preview_rx, interruption_rx) = owned_recording_context(1);
        let started_at = context.started_at;
        for event in 0..MAX_RECORDED_STEPS {
            context.append(
                recorded_move(),
                started_at + Duration::from_micros(event as u64),
            );
            preview_rx
                .try_recv()
                .expect("all accepted steps are previewed");
        }
        assert!(context.interrupted_reason.is_none());
        assert_eq!(context.steps.len(), MAX_RECORDED_STEPS);

        context.append(recorded_move(), started_at + Duration::from_secs(1));
        let error = interruption_rx
            .try_recv()
            .expect("step limit must interrupt recording");
        assert!(error.contains(&format!("{MAX_RECORDED_STEPS} step limit")));
        assert_early_stop_keeps_captured_steps(&context);

        context.append(recorded_move(), started_at + Duration::from_secs(2));
        assert_eq!(context.steps.len(), MAX_RECORDED_STEPS);
        assert_eq!(
            context.recorded_elapsed_ms,
            (MAX_RECORDED_STEPS - 1) as u64 / 1_000
        );
        assert!(matches!(
            preview_rx.try_recv(),
            Err(mpsc::TryRecvError::Empty)
        ));
        assert_eq!(interruption_rx.try_recv(), Err(mpsc::TryRecvError::Empty));
    }

    fn waiting_hook_thread(panic_after_stop: bool) -> (HookThread, mpsc::Sender<()>) {
        let (stop_tx, stop_rx) = mpsc::channel();
        let (done_tx, done_rx) = mpsc::channel();
        let join = thread::spawn(move || {
            let _ = stop_rx.recv();
            let _ = done_tx.send(());
            assert!(!panic_after_stop, "injected hook worker panic");
        });
        (
            HookThread {
                thread_id: 7,
                join: Some(join),
                done_rx,
            },
            stop_tx,
        )
    }

    #[test]
    fn recording_hook_shutdown_failure_is_bounded_and_retryable() {
        let (mut hook, stop_tx) = waiting_hook_thread(false);

        assert_eq!(
            stop_hook_thread_with(&mut hook, Duration::from_millis(1), |_| {
                Err("injected quit failure".into())
            }),
            Err("injected quit failure".into())
        );
        assert!(hook.join.is_some());

        stop_hook_thread_with(&mut hook, Duration::from_secs(1), |_| {
            stop_tx.send(()).map_err(|error| error.to_string())
        })
        .unwrap();
        assert!(hook.join.is_none());
    }

    #[test]
    fn recording_hook_shutdown_timeout_retains_worker_for_retry() {
        let (mut hook, stop_tx) = waiting_hook_thread(false);

        assert!(
            stop_hook_thread_with(&mut hook, Duration::from_millis(1), |_| Ok(()))
                .unwrap_err()
                .contains("timed out")
        );
        assert!(hook.join.is_some());

        stop_hook_thread_with(&mut hook, Duration::from_secs(1), |_| {
            stop_tx.send(()).map_err(|error| error.to_string())
        })
        .unwrap();
        assert!(hook.join.is_none());
    }

    #[test]
    fn recording_hook_worker_panic_is_reported() {
        let (mut hook, stop_tx) = waiting_hook_thread(true);

        let error = stop_hook_thread_with(&mut hook, Duration::from_secs(1), |_| {
            stop_tx.send(()).map_err(|error| error.to_string())
        })
        .unwrap_err();
        assert!(error.contains("panicked"));
        assert!(hook.join.is_none());
    }

    #[test]
    fn keyboard_hook_conversion_records_all_key_messages_and_flag_combinations() {
        // Every low-byte combination includes ordinary, injected, lower-integrity
        // injected, extended, Alt-context, and up flags independently of message.
        for flags in (0..=u8::MAX as u32).chain([u32::MAX]) {
            let keyboard = KBDLLHOOKSTRUCT {
                vkCode: VK_RCONTROL as u32,
                scanCode: 0x1d,
                flags,
                time: 123,
                dwExtraInfo: usize::MAX,
            };
            for message in [WM_KEYDOWN, WM_SYSKEYDOWN, WM_KEYUP, WM_SYSKEYUP] {
                let step =
                    keyboard_step_from_hook(message, &keyboard).expect("supported key event");
                let (down, id, enabled, delay_ms, vk, scan_code, extended, label) = match step {
                    InputStep::KeyDown {
                        id,
                        enabled,
                        delay_ms,
                        vk,
                        scan_code,
                        extended,
                        label,
                    } => (true, id, enabled, delay_ms, vk, scan_code, extended, label),
                    InputStep::KeyUp {
                        id,
                        enabled,
                        delay_ms,
                        vk,
                        scan_code,
                        extended,
                        label,
                    } => (false, id, enabled, delay_ms, vk, scan_code, extended, label),
                    _ => panic!(
                        "unexpected key conversion for message {message:#x}, flags {flags:#x}"
                    ),
                };
                assert_eq!(down, matches!(message, WM_KEYDOWN | WM_SYSKEYDOWN));
                assert!(!id.is_empty());
                assert!(enabled);
                assert_eq!(delay_ms, 0);
                assert_eq!(vk, VK_RCONTROL);
                assert_eq!(scan_code, 0x1d);
                assert_eq!(extended, flags & LLKHF_EXTENDED != 0);
                assert_eq!(label, key_label(VK_RCONTROL));
            }
        }
    }

    #[test]
    fn keyboard_replay_uses_scan_code_extended_and_release_flags() {
        let down = keyboard_input(VK_RCONTROL, 0x1d, true, false);
        let up = keyboard_input(VK_RCONTROL, 0x1d, true, true);
        let down_keyboard = unsafe { down.Anonymous.ki };
        let up_keyboard = unsafe { up.Anonymous.ki };

        assert_eq!(down_keyboard.wVk, 0);
        assert_eq!(down_keyboard.wScan, 0x1d);
        assert_ne!(down_keyboard.dwFlags & KEYEVENTF_SCANCODE, 0);
        assert_ne!(down_keyboard.dwFlags & KEYEVENTF_EXTENDEDKEY, 0);
        assert_eq!(down_keyboard.dwFlags & KEYEVENTF_KEYUP, 0);
        assert_ne!(up_keyboard.dwFlags & KEYEVENTF_SCANCODE, 0);
        assert_ne!(up_keyboard.dwFlags & KEYEVENTF_EXTENDEDKEY, 0);
        assert_ne!(up_keyboard.dwFlags & KEYEVENTF_KEYUP, 0);
    }

    #[test]
    fn typed_characters_use_unicode_input_for_both_halves_of_a_pair() {
        for key_up in [false, true] {
            let inputs = character_key_inputs("😀", key_up);
            let units: Vec<_> = inputs
                .iter()
                .map(|input| {
                    let key = unsafe { input.Anonymous.ki };
                    assert_eq!(key.wVk, 0);
                    assert_eq!(key.dwFlags & KEYEVENTF_UNICODE, KEYEVENTF_UNICODE);
                    assert_eq!(key.dwFlags & KEYEVENTF_KEYUP != 0, key_up);
                    assert_eq!(key.dwExtraInfo, crate::emergency_keys::OWN_INPUT_TAG);
                    key.wScan
                })
                .collect();
            assert_eq!(units, "😀".encode_utf16().collect::<Vec<_>>());
        }
    }

    #[test]
    fn keyboard_hook_conversion_ignores_unsupported_messages() {
        let keyboard = KBDLLHOOKSTRUCT {
            vkCode: 0x41,
            scanCode: 30,
            flags: LLKHF_INJECTED,
            time: 0,
            dwExtraInfo: 0,
        };

        for message in [0, WM_CHAR, WM_SYSCHAR, WM_MOUSEMOVE, WM_HOTKEY, u32::MAX] {
            assert!(keyboard_step_from_hook(message, &keyboard).is_none());
        }
    }

    #[test]
    fn mouse_hook_conversion_records_all_buttons_and_injected_flag_combinations() {
        for flags in (0..=LLMHF_INJECTED | LLMHF_LOWER_IL_INJECTED).chain([u32::MAX]) {
            for (down_message, up_message, mouse_data, expected_button) in [
                (WM_LBUTTONDOWN, WM_LBUTTONUP, 0, MouseButton::Left),
                (WM_RBUTTONDOWN, WM_RBUTTONUP, 0, MouseButton::Right),
                (WM_MBUTTONDOWN, WM_MBUTTONUP, 0, MouseButton::Middle),
                (
                    WM_XBUTTONDOWN,
                    WM_XBUTTONUP,
                    XBUTTON1_VALUE << 16,
                    MouseButton::X1,
                ),
                (
                    WM_XBUTTONDOWN,
                    WM_XBUTTONUP,
                    XBUTTON2_VALUE << 16,
                    MouseButton::X2,
                ),
            ] {
                let mouse = MSLLHOOKSTRUCT {
                    pt: POINT { x: -320, y: 240 },
                    mouseData: mouse_data,
                    flags,
                    time: 123,
                    dwExtraInfo: usize::MAX,
                };
                for (message, expected_down) in [(down_message, true), (up_message, false)] {
                    let step =
                        mouse_step_from_hook(message, &mouse).expect("supported button event");
                    let (down, id, enabled, delay_ms, button, x, y) = match step {
                        InputStep::MouseDown { id, enabled, delay_ms, button, x, y } =>
                            (true, id, enabled, delay_ms, button, x, y),
                        InputStep::MouseUp { id, enabled, delay_ms, button, x, y } =>
                            (false, id, enabled, delay_ms, button, x, y),
                        _ => panic!("unexpected mouse conversion for message {message:#x}, flags {flags:#x}"),
                    };
                    assert_eq!(down, expected_down);
                    assert!(!id.is_empty());
                    assert!(enabled);
                    assert_eq!(delay_ms, 0);
                    assert_eq!(button, expected_button);
                    assert_eq!((x, y), (-320, 240));
                }
            }
        }
    }

    #[test]
    fn mouse_hook_conversion_ignores_unsupported_messages() {
        let mouse = MSLLHOOKSTRUCT {
            pt: POINT { x: 320, y: 240 },
            mouseData: 0,
            flags: LLMHF_INJECTED,
            time: 0,
            dwExtraInfo: 0,
        };

        for message in [
            0,
            WM_KEYDOWN,
            WM_MOUSEHWHEEL,
            WM_LBUTTONDBLCLK,
            WM_RBUTTONDBLCLK,
            WM_MBUTTONDBLCLK,
            WM_XBUTTONDBLCLK,
            u32::MAX,
        ] {
            assert!(mouse_step_from_hook(message, &mouse).is_none());
        }
    }

    #[test]
    fn mouse_hook_conversion_records_short_rapid_and_repeated_moves_with_injected_flags() {
        for flags in (0..=LLMHF_INJECTED | LLMHF_LOWER_IL_INJECTED).chain([u32::MAX]) {
            let mut ids = std::collections::HashSet::new();
            for (x, y) in [(-320, 240), (-319, 240), (-319, 240), (-319, 241)] {
                let mouse = MSLLHOOKSTRUCT {
                    pt: POINT { x, y },
                    mouseData: 0,
                    flags,
                    time: 123,
                    dwExtraInfo: usize::MAX,
                };
                match mouse_step_from_hook(WM_MOUSEMOVE, &mouse).expect("every mouse move") {
                    InputStep::MouseMove {
                        id,
                        enabled,
                        delay_ms,
                        x: actual_x,
                        y: actual_y,
                    } => {
                        assert!(ids.insert(id));
                        assert!(enabled);
                        assert_eq!(delay_ms, 0);
                        assert_eq!((actual_x, actual_y), (x, y));
                    }
                    _ => panic!("mouse movement must produce a movement step"),
                }
            }
        }
    }

    #[test]
    fn mouse_hook_conversion_preserves_signed_wheel_delta_with_injected_flags() {
        for flags in (0..=LLMHF_INJECTED | LLMHF_LOWER_IL_INJECTED).chain([u32::MAX]) {
            for delta in [i16::MIN, -120, 0, 120, i16::MAX] {
                let mouse = MSLLHOOKSTRUCT {
                    pt: POINT { x: -320, y: 240 },
                    mouseData: ((delta as u16 as u32) << 16) | 0xffff,
                    flags,
                    time: 123,
                    dwExtraInfo: usize::MAX,
                };
                match mouse_step_from_hook(WM_MOUSEWHEEL, &mouse).expect("signed wheel event") {
                    InputStep::Wheel {
                        id,
                        enabled,
                        delay_ms,
                        delta: actual_delta,
                        x,
                        y,
                    } => {
                        assert!(!id.is_empty());
                        assert!(enabled);
                        assert_eq!(delay_ms, 0);
                        assert_eq!(actual_delta, delta as i32);
                        assert_eq!((x, y), (-320, 240));
                    }
                    _ => panic!("mouse wheel must produce a wheel step"),
                }
            }
        }
    }

    #[test]
    fn absolute_mouse_coordinate_normalization_clamps_to_virtual_desktop() {
        assert_eq!(normalize_absolute_mouse_coordinate(100, 100, 801), 0);
        assert_eq!(normalize_absolute_mouse_coordinate(900, 100, 801), 65_535);
        assert_eq!(normalize_absolute_mouse_coordinate(500, 100, 801), 32_768);
        assert_eq!(normalize_absolute_mouse_coordinate(50, 100, 801), 0);
        assert_eq!(normalize_absolute_mouse_coordinate(950, 100, 801), 65_535);
        assert_eq!(normalize_absolute_mouse_coordinate(-500, -500, 1001), 0);
        assert_eq!(normalize_absolute_mouse_coordinate(0, -500, 1001), 32_768);
        assert_eq!(normalize_absolute_mouse_coordinate(500, -500, 1001), 65_535);
        assert_eq!(normalize_absolute_mouse_coordinate(i32::MIN, -500, 1001), 0);
        assert_eq!(
            normalize_absolute_mouse_coordinate(i32::MAX, -500, 1001),
            65_535
        );
    }

    #[test]
    fn pointer_action_requires_cursor_to_remain_at_recorded_point() {
        assert!(cursor_position_matches(100, 200, 100, 200));
        assert!(cursor_position_matches(101, 199, 100, 200));
        assert!(!cursor_position_matches(102, 200, 100, 200));
        assert!(!cursor_position_matches(100, 198, 100, 200));
        assert!(!cursor_position_matches(
            i32::MAX,
            i32::MIN,
            i32::MIN,
            i32::MAX,
        ));
    }

    #[test]
    fn pointer_action_combines_absolute_move_and_button_in_one_input() {
        let input = mouse_action_at_input(100, 200, MOUSEEVENTF_LEFTDOWN, 0)
            .expect("construct combined pointer action");
        let mouse = unsafe { input.Anonymous.mi };

        assert_ne!(mouse.dwFlags & MOUSEEVENTF_MOVE, 0);
        assert_ne!(mouse.dwFlags & MOUSEEVENTF_ABSOLUTE, 0);
        assert_ne!(mouse.dwFlags & MOUSEEVENTF_VIRTUALDESK, 0);
        assert_ne!(mouse.dwFlags & MOUSEEVENTF_LEFTDOWN, 0);
    }

    #[test]
    fn pointer_action_preserves_x_button_data() {
        for (button, down, expected_flag, expected_data) in [
            (MouseButton::X1, true, MOUSEEVENTF_XDOWN, XBUTTON1_VALUE),
            (MouseButton::X1, false, MOUSEEVENTF_XUP, XBUTTON1_VALUE),
            (MouseButton::X2, true, MOUSEEVENTF_XDOWN, XBUTTON2_VALUE),
            (MouseButton::X2, false, MOUSEEVENTF_XUP, XBUTTON2_VALUE),
        ] {
            let (flags, data) = mouse_button_flags(button, down);
            let input = mouse_action_at_input(100, 200, flags, data)
                .expect("construct combined X-button pointer action");
            let mouse = unsafe { input.Anonymous.mi };

            assert_ne!(mouse.dwFlags & MOUSEEVENTF_MOVE, 0);
            assert_ne!(mouse.dwFlags & MOUSEEVENTF_ABSOLUTE, 0);
            assert_ne!(mouse.dwFlags & MOUSEEVENTF_VIRTUALDESK, 0);
            assert_ne!(mouse.dwFlags & expected_flag, 0);
            assert_eq!(mouse.dwFlags & MOUSEEVENTF_WHEEL, 0);
            assert_eq!(mouse.mouseData, expected_data);
        }
    }

    #[test]
    fn pointer_action_preserves_positive_and_negative_wheel_data() {
        for delta in [120_i32, -120_i32] {
            let input = mouse_action_at_input(100, 200, MOUSEEVENTF_WHEEL, delta as u32)
                .expect("construct combined wheel pointer action");
            let mouse = unsafe { input.Anonymous.mi };

            assert_ne!(mouse.dwFlags & MOUSEEVENTF_MOVE, 0);
            assert_ne!(mouse.dwFlags & MOUSEEVENTF_ABSOLUTE, 0);
            assert_ne!(mouse.dwFlags & MOUSEEVENTF_VIRTUALDESK, 0);
            assert_ne!(mouse.dwFlags & MOUSEEVENTF_WHEEL, 0);
            assert_eq!(mouse.dwFlags & (MOUSEEVENTF_XDOWN | MOUSEEVENTF_XUP), 0);
            assert_eq!(mouse.mouseData as i32, delta);
        }
    }

    #[test]
    fn release_step_rejects_non_release_steps() {
        let error = release_step(&InputStep::Wait {
            id: new_step_id(),
            enabled: true,
            delay_ms: 0,
            duration_ms: 1,
        })
        .expect_err("non-release steps should not use the safety release path");

        assert!(error.contains("not a held-input release"));
    }

    #[test]
    fn captured_recording_remains_active_until_finalization_commits_or_discards() {
        let draft = RecordingDraft::default();
        let steps = vec![InputStep::Wait {
            id: new_step_id(),
            enabled: true,
            delay_ms: 0,
            duration_ms: 25,
        }];
        draft.replace(RecordingCapture {
            macro_id: "macro-1".into(),
            session_id: "session-1".into(),
            steps: steps.clone(),
            windows: Vec::new(),
            interrupted_reason: None,
        });
        assert!(draft.is_pending());
        let pending = draft.get().unwrap();
        assert_eq!(pending.macro_id, "macro-1");
        assert_eq!(pending.steps.len(), 1);
        assert_eq!(draft.take().unwrap().steps.len(), steps.len());
        assert!(!draft.is_pending());

        draft.replace(RecordingCapture {
            macro_id: "macro-1".into(),
            session_id: "session-2".into(),
            steps: Vec::new(),
            windows: Vec::new(),
            interrupted_reason: None,
        });
        draft.clear();
        assert!(!draft.is_pending());
    }

    #[test]
    fn captured_recording_rejects_a_different_macro_destination() {
        let capture = RecordingCapture {
            macro_id: "macro-1".into(),
            session_id: "session-1".into(),
            steps: Vec::new(),
            windows: Vec::new(),
            interrupted_reason: None,
        };

        assert!(capture.steps_for("macro-1").is_ok());
        let error = capture
            .steps_for("macro-2")
            .expect_err("recording destination must remain immutable");
        assert!(error.contains("macro-1"));
        assert!(error.contains("macro-2"));
    }

    #[test]
    fn target_list_never_offers_this_process() {
        for target in list_targets().unwrap() {
            if let TargetWindow::Windows { process_id, .. } = target {
                assert_ne!(process_id, std::process::id());
            }
        }
    }

    #[test]
    fn captured_recording_rejects_a_stale_session_identity() {
        let capture = RecordingCapture {
            macro_id: "macro-1".into(),
            session_id: "session-2".into(),
            steps: Vec::new(),
            windows: Vec::new(),
            interrupted_reason: None,
        };

        assert!(capture
            .steps_for_finalization("macro-1", "session-2")
            .is_ok());
        let error = capture
            .steps_for_finalization("macro-1", "session-1")
            .expect_err("stale finalization must not consume a newer recording");
        assert!(error.contains("session-1"));
        assert!(error.contains("session-2"));
    }

    #[test]
    fn pending_recording_exposes_preview_steps_for_renderer_rehydration() {
        let recorder = Recorder::new();
        recorder.pending_steps.replace(RecordingCapture {
            macro_id: "macro-a".into(),
            session_id: "session-a".into(),
            steps: vec![InputStep::Wait {
                id: "wait-a".into(),
                enabled: true,
                delay_ms: 5,
                duration_ms: 10,
            }],
            windows: Vec::new(),
            interrupted_reason: None,
        });

        let steps = recorder.preview_steps_for("macro-a").unwrap();

        assert_eq!(steps.len(), 1);
        assert!(matches!(steps[0], InputStep::Wait { .. }));
        assert!(recorder.has_retained_draft());
        assert!(recorder.preview_steps_for("macro-b").is_err());
    }

    #[test]
    fn focus_failure_message_is_actionable() {
        let error = std::io::Error::from_raw_os_error(5);
        let message = target_focus_error_message("Admin Tool", "admin.exe", &error);

        assert!(message.contains("Target focus failed"));
        assert!(message.contains("SetForegroundWindow failed"));
        assert!(message.contains("matching privileges"));
        assert!(message.contains("foreground manually"));
        assert!(message.contains("Background input is not supported"));
        assert!(!message.contains("Global target"));
    }

    #[test]
    fn focus_success_without_foreground_is_actionable_and_never_suggests_global() {
        let message = target_focus_mismatch_message("Editor", "editor.exe");
        assert!(message.contains("selected window is not foreground"));
        assert!(message.contains("foreground manually"));
        assert!(message.contains("run again"));
        assert!(!message.contains("Global target"));
    }

    #[test]
    fn foreground_loss_message_says_what_stopped_without_the_typed_text() {
        let typed = InputStep::TypeText {
            id: new_step_id(),
            enabled: true,
            delay_ms: 0,
            text: "§".into(),
            char_delay_ms: None,
        };
        for (step, action) in [
            (recorded_move(), "moving the pointer"),
            (recorded_key(false, 0x41), "releasing "),
            (typed, "typing the next character"),
        ] {
            let message = target_foreground_lost_message("Editor", "editor.exe", &step);
            assert!(message.starts_with(&format!("Playback stopped before {action}")));
            assert!(message.contains("Editor"));
            assert!(message.contains("is no longer in front"));
            assert!(message.contains("Bring it forward and run the macro again"));
            assert!(!message.contains("Global target"));
            assert!(!message.contains('{') && !message.contains('§'));
        }
    }

    #[test]
    fn capture_waits_only_after_a_recent_restore() {
        let settle = Duration::from_millis(40);
        let never = || false;

        let started = Instant::now();
        wait_for_restore(Some(started), settle, &never).unwrap();
        assert!(started.elapsed() >= settle);

        // A cancelled check shows whether the function waited at all.
        let cancelled = || true;
        wait_for_restore(None, settle, &cancelled).unwrap();
        wait_for_restore(Some(started), settle, &cancelled).unwrap();
    }

    #[test]
    fn stopping_ends_the_wait_after_a_restore() {
        let error =
            wait_for_restore(Some(Instant::now()), Duration::from_secs(60), &|| true).unwrap_err();
        assert!(error.contains("cancelled"));
    }

    #[test]
    fn capture_is_kept_only_when_the_target_was_in_front() {
        ensure_target_is_in_front("Editor", "editor.exe", 42, 42).unwrap();

        // Windows reports no foreground window while focus is changing.
        for foreground in [99, 0] {
            let error =
                ensure_target_is_in_front("Editor", "editor.exe", 42, foreground).unwrap_err();
            assert!(error.contains("Window capture refused"));
            assert!(error.contains("Editor"));
        }
    }

    #[test]
    fn in_front_check_refuses_a_background_target_without_focusing_it() {
        let target = with_background_target(|target| {
            let error = verify_target_in_front(target).unwrap_err();
            assert!(error.contains("Window capture refused"), "{error}");
            target.clone()
        });

        assert!(verify_target_in_front(&target)
            .unwrap_err()
            .contains("Target window unavailable"));
    }

    #[test]
    fn pointer_route_message_explains_uncover_and_coordinate_recovery_without_fallback() {
        let message =
            target_pointer_route_message("Editor", "editor.exe", &recorded_move(), (-320, 240));
        assert!(message.starts_with("Playback stopped before moving the pointer"));
        assert!(message.contains("the point -320,240 is not on"));
        assert!(message.contains("Uncover the target or check the step's coordinates"));
        assert!(!message.contains("Global target"));
        assert!(!message.contains('{'));
    }

    #[test]
    fn send_input_failure_message_mentions_uipi_and_background_limit() {
        let error = std::io::Error::from_raw_os_error(0);
        let message = send_input_error_message(&error);

        assert!(message.contains("Input replay failed"));
        assert!(message.contains("SendInput"));
        assert!(message.contains("UIPI"));
        assert!(message.contains("Background input is not supported"));
        assert!(!message.contains("Global target"));
        assert!(!message.contains("operation completed successfully"));
    }

    #[test]
    fn unavailable_target_message_prompts_refresh() {
        let message = target_unavailable_message("Old Window", "old.exe");

        assert!(message.contains("Target window unavailable"));
        assert!(message.contains("Refresh targets"));
        assert!(!message.contains("Global target"));
    }

    #[test]
    fn changed_target_message_reports_process_mismatch() {
        let message = target_changed_message("Other App", "other.exe", 100, 200);

        assert!(message.contains("Target window changed"));
        assert!(message.contains("process 200"));
        assert!(message.contains("expected process 100"));
        assert!(message.contains("Refresh targets"));
    }

    #[test]
    fn executable_identity_fails_closed_when_query_is_unavailable() {
        let error =
            validate_process_identity("Editor", "editor.exe", "C:\\Apps\\editor.exe", "123", None)
                .expect_err("known executable targets must be verifiable");

        assert!(error.contains("Target validation failed"));
        assert!(error.contains("could not verify the target executable"));
        assert!(error.contains("matching privileges"));
        assert!(!error.contains("Global target"));
    }

    #[test]
    fn wait_until_accepts_a_late_result_and_gives_up_after_the_timeout() {
        let mut checks = 0;
        assert!(wait_until(Duration::from_secs(5), || {
            checks += 1;
            checks == 3
        }));
        assert!(!wait_until(Duration::from_millis(10), || false));
    }

    #[test]
    fn process_identity_requires_durable_fields_and_matches_path_case_insensitively() {
        let missing = validate_process_identity("Old", "old.exe", "", "", None)
            .expect_err("legacy targets without durable identity must be rejected");
        assert!(missing.contains("lacks a durable process identity"));

        let actual = ProcessIdentity {
            exe_name: "editor.exe".into(),
            exe_path: "c:\\apps\\editor.exe".into(),
            started_at: "123".into(),
        };
        validate_process_identity(
            "Editor",
            "Editor.EXE",
            "C:\\Apps\\Editor.exe",
            "123",
            Some(&actual),
        )
        .unwrap();

        let error = validate_process_identity(
            "Editor",
            "Editor.EXE",
            "C:\\Apps\\Editor.exe",
            "124",
            Some(&actual),
        )
        .expect_err("a recycled process must be rejected");
        assert!(error.contains("no longer matches the selected process instance"));
    }
}
