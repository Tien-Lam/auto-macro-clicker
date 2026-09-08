use std::{
    collections::HashSet,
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
    System::Threading::{
        GetCurrentProcessId, GetCurrentThreadId, GetProcessTimes, OpenProcess,
        QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION,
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
    error: Option<String>,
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
    error: Option<String>,
    input_filter: RecordingInputFilter,
    last_event: Instant,
    last_mouse: Option<(i32, i32)>,
    steps: Vec<InputStep>,
}

#[derive(Default)]
struct RecordingInputFilter {
    captured_keys: HashSet<(u32, u32, bool)>,
    suppressed_keys: HashSet<(u32, u32, bool)>,
    captured_mouse_buttons: u8,
    suppressed_mouse_buttons: u8,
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
            error: None,
            input_filter: RecordingInputFilter::default(),
            last_event: Instant::now(),
            last_mouse: None,
            steps: Vec::new(),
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
            .map(|context| RecordingCapture {
                macro_id: context.macro_id,
                session_id: context.session_id,
                steps: context.steps,
                error: context.error,
            })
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
        if let Some(error) = &context.error {
            return Err(error.clone());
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
        if let Some(error) = &self.error {
            return Err(error.clone());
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
        if keyboard.flags & LLKHF_INJECTED == 0
            && should_capture_keyboard_event(
                w_param as u32,
                &keyboard,
                foreground_belongs_to_current_process(),
            )
        {
            if let Some(step) = keyboard_step_from_hook(w_param as u32, &keyboard) {
                push_recorded_step(step);
            }
        }
    }

    CallNextHookEx(null_mut(), code, w_param, l_param)
}

unsafe extern "system" fn mouse_proc(code: i32, w_param: WPARAM, l_param: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        let mouse = *(l_param as *const MSLLHOOKSTRUCT);
        if mouse.flags & LLMHF_INJECTED == 0
            && should_capture_mouse_event(
                w_param as u32,
                mouse.mouseData,
                point_belongs_to_current_process(mouse.pt),
            )
        {
            let x = mouse.pt.x;
            let y = mouse.pt.y;
            let record_mouse_move = if w_param as u32 == WM_MOUSEMOVE {
                should_record_mouse_move(x, y)
            } else {
                true
            };

            let step = mouse_step_from_hook(w_param as u32, &mouse, record_mouse_move);
            if let Some(step) = step {
                push_recorded_step(step);
            }
        }
    }

    CallNextHookEx(null_mut(), code, w_param, l_param)
}

fn should_capture_keyboard_event(
    message: u32,
    keyboard: &KBDLLHOOKSTRUCT,
    app_has_foreground: bool,
) -> bool {
    let key = (
        keyboard.vkCode,
        keyboard.scanCode,
        keyboard.flags & LLKHF_EXTENDED != 0,
    );
    let mut recording = recording_context().lock();
    let Some(context) = recording.as_mut() else {
        return false;
    };
    context
        .input_filter
        .should_capture_keyboard(message, key, app_has_foreground)
}

fn should_capture_mouse_event(message: u32, mouse_data: u32, point_is_in_app: bool) -> bool {
    let mut recording = recording_context().lock();
    let Some(context) = recording.as_mut() else {
        return false;
    };
    context
        .input_filter
        .should_capture_mouse(message, mouse_data, point_is_in_app)
}

impl RecordingInputFilter {
    fn should_capture_keyboard(
        &mut self,
        message: u32,
        key: (u32, u32, bool),
        app_has_foreground: bool,
    ) -> bool {
        match message {
            WM_KEYDOWN | WM_SYSKEYDOWN => {
                if self.captured_keys.contains(&key) {
                    return true;
                }
                if self.suppressed_keys.contains(&key) {
                    return false;
                }
                if app_has_foreground {
                    self.suppressed_keys.insert(key);
                    false
                } else {
                    self.captured_keys.insert(key);
                    true
                }
            }
            WM_KEYUP | WM_SYSKEYUP => {
                if self.suppressed_keys.remove(&key) {
                    false
                } else {
                    self.captured_keys.remove(&key)
                }
            }
            _ => false,
        }
    }

    fn should_capture_mouse(
        &mut self,
        message: u32,
        mouse_data: u32,
        point_is_in_app: bool,
    ) -> bool {
        let Some((button, down)) = mouse_button_event(message, mouse_data) else {
            return matches!(message, WM_MOUSEMOVE | WM_MOUSEWHEEL) && !point_is_in_app;
        };
        let bit = mouse_button_bit(button);
        if down {
            if self.captured_mouse_buttons & bit != 0 {
                return true;
            }
            if self.suppressed_mouse_buttons & bit != 0 {
                return false;
            }
            if point_is_in_app {
                self.suppressed_mouse_buttons |= bit;
                false
            } else {
                self.captured_mouse_buttons |= bit;
                true
            }
        } else if self.suppressed_mouse_buttons & bit != 0 {
            self.suppressed_mouse_buttons &= !bit;
            false
        } else if self.captured_mouse_buttons & bit != 0 {
            self.captured_mouse_buttons &= !bit;
            true
        } else {
            false
        }
    }
}

fn mouse_button_event(message: u32, mouse_data: u32) -> Option<(MouseButton, bool)> {
    match message {
        WM_LBUTTONDOWN => Some((MouseButton::Left, true)),
        WM_LBUTTONUP => Some((MouseButton::Left, false)),
        WM_RBUTTONDOWN => Some((MouseButton::Right, true)),
        WM_RBUTTONUP => Some((MouseButton::Right, false)),
        WM_MBUTTONDOWN => Some((MouseButton::Middle, true)),
        WM_MBUTTONUP => Some((MouseButton::Middle, false)),
        WM_XBUTTONDOWN => Some((x_button(mouse_data), true)),
        WM_XBUTTONUP => Some((x_button(mouse_data), false)),
        _ => None,
    }
}

fn mouse_button_bit(button: MouseButton) -> u8 {
    match button {
        MouseButton::Left => 1 << 0,
        MouseButton::Right => 1 << 1,
        MouseButton::Middle => 1 << 2,
        MouseButton::X1 => 1 << 3,
        MouseButton::X2 => 1 << 4,
    }
}

fn keyboard_step_from_hook(w_param: u32, keyboard: &KBDLLHOOKSTRUCT) -> Option<InputStep> {
    if keyboard.flags & LLKHF_INJECTED != 0 {
        return None;
    }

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

fn foreground_belongs_to_current_process() -> bool {
    unsafe { window_belongs_to_current_process(GetForegroundWindow()) }
}

fn point_belongs_to_current_process(point: POINT) -> bool {
    unsafe { window_belongs_to_current_process(WindowFromPoint(point)) }
}

unsafe fn window_belongs_to_current_process(hwnd: HWND) -> bool {
    if hwnd.is_null() {
        return false;
    }

    let current_process_id = GetCurrentProcessId();
    if window_process_id(hwnd) == current_process_id {
        return true;
    }

    let root = GetAncestor(hwnd, GA_ROOT);
    !root.is_null() && window_process_id(root) == current_process_id
}

unsafe fn window_process_id(hwnd: HWND) -> u32 {
    let mut process_id = 0;
    GetWindowThreadProcessId(hwnd, &mut process_id);
    process_id
}

fn mouse_step_from_hook(
    w_param: u32,
    mouse: &MSLLHOOKSTRUCT,
    record_mouse_move: bool,
) -> Option<InputStep> {
    if mouse.flags & LLMHF_INJECTED != 0 {
        return None;
    }

    let x = mouse.pt.x;
    let y = mouse.pt.y;
    match w_param {
        WM_MOUSEMOVE if record_mouse_move => Some(InputStep::MouseMove {
            id: new_step_id(),
            enabled: true,
            delay_ms: 0,
            x,
            y,
        }),
        WM_MOUSEMOVE => None,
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

fn should_record_mouse_move(x: i32, y: i32) -> bool {
    let mut context = recording_context().lock();
    let Some(context) = context.as_mut() else {
        return false;
    };

    let record = match context.last_mouse {
        Some((last_x, last_y)) => {
            let dx = (x - last_x).abs();
            let dy = (y - last_y).abs();
            dx + dy >= 8 && context.last_event.elapsed() >= Duration::from_millis(10)
        }
        None => true,
    };

    if record {
        context.last_mouse = Some((x, y));
    }

    record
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
    let maybe_preview = {
        let mut context = recording_context().lock();
        let Some(context) = context.as_mut() else {
            return;
        };
        if context.error.is_some() {
            return;
        }
        if context.steps.len() >= MAX_RECORDED_STEPS {
            let error = format!(
                "recording stopped accepting input after {MAX_RECORDED_STEPS} steps; discard it and record a shorter sequence"
            );
            context.error = Some(error.clone());
            let _ = context.interruption.try_enqueue(error);
            return;
        }

        let now = Instant::now();
        let delay_ms = now
            .saturating_duration_since(context.last_event)
            .as_millis()
            .min(u64::MAX as u128) as u64;
        context.last_event = now;

        let step = step.with_delay(delay_ms);
        context.steps.push(step.clone());
        Some((context.session_id.clone(), context.preview.clone(), step))
    };

    if let Some((session_id, preview, step)) = maybe_preview {
        if let Err(error) = preview.try_enqueue(step) {
            let mut context = recording_context().lock();
            let mut interruption = None;
            if let Some(context) = context.as_mut() {
                if context.session_id == session_id && context.error.is_none() {
                    let error: String = match error {
                        CallbackEnqueueError::Full =>
                            "recording preview queue overflowed; discard the recording and retry"
                                .into(),
                        CallbackEnqueueError::Closed =>
                            "recording preview delivery stopped unexpectedly; discard the recording and retry"
                                .into(),
                    };
                    context.error = Some(error.clone());
                    interruption = Some((context.interruption.clone(), error));
                }
            }
            drop(context);
            if let Some((ingress, error)) = interruption {
                let _ = ingress.try_enqueue(error);
            }
        }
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
        // Each step submits at most one INPUT. A SendInput failure therefore
        // proves that no down event was inserted and needs no matching release.
        play_step(target, step, is_cancelled).map_err(DispatchError::definitely_not_dispatched)
    }

    fn release_held(&self, step: &InputStep) -> Result<(), String> {
        release_step(step)
    }
}

unsafe extern "system" fn enum_windows_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
    if IsWindowVisible(hwnd) == 0 || GetWindowTextLengthW(hwnd) == 0 {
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

pub fn focus_target(target: &TargetSpec) -> Result<(), String> {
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
        )?;

        if IsIconic(hwnd) != 0 {
            ShowWindow(hwnd, SW_RESTORE);
        }
        if GetForegroundWindow() != hwnd && SetForegroundWindow(hwnd) == 0 {
            return Err(target_focus_error_message(
                title,
                exe_name,
                &std::io::Error::last_os_error(),
            ));
        }
        if GetForegroundWindow() != hwnd {
            return Err(target_focus_mismatch_message(title, exe_name));
        }
    }

    Ok(())
}

pub fn before_play_step(target: &TargetSpec, step: &InputStep) -> Result<(), String> {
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
        )?;

        let foreground = GetForegroundWindow();
        if foreground != hwnd {
            return Err(format!(
                "refusing to inject {step:?}: target '{title}' ({exe_name}) is not foreground; current foreground hwnd is {}",
                foreground as isize
            ));
        }

        ensure_mouse_point_targets_window(hwnd, title, exe_name, step)?;
    }

    Ok(())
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

        Err(format!(
            "refusing to inject {step:?}: mouse point {x},{y} is outside target '{title}' ({exe_name}); window at point is hwnd {}",
            window_at_point as isize
        ))
    }
}

fn mouse_point_for_step(step: &InputStep) -> Option<(i32, i32)> {
    match step {
        InputStep::MouseMove { x, y, .. }
        | InputStep::MouseDown { x, y, .. }
        | InputStep::MouseUp { x, y, .. }
        | InputStep::Wheel { x, y, .. } => Some((*x, *y)),
        InputStep::KeyDown { .. } | InputStep::KeyUp { .. } | InputStep::Wait { .. } => None,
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
    }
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
        "refusing to inject {step:?}: cursor moved to {},{} instead of recorded point {expected_x},{expected_y}",
        actual.x, actual.y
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

        Err(format!(
            "refusing to inject {step:?}: actual cursor point {},{} is outside target '{}' ({}); window at cursor is hwnd {}",
            actual.x,
            actual.y,
            title,
            exe_name,
            window_at_cursor as isize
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
                dwExtraInfo: 0,
            },
        },
    }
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
    unsafe {
        let expected = inputs.len() as u32;
        let sent = SendInput(expected, inputs.as_ptr(), size_of::<INPUT>() as i32);
        if sent != expected {
            return Err(send_input_error_message(&std::io::Error::last_os_error()));
        }
    }
    Ok(())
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
        "Target window unavailable: {} is no longer open. Refresh targets and select an open window, or switch to Global target.",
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
        "Target validation failed for {}: this saved target lacks a durable process identity. Refresh targets and reselect the intended window before replay, or switch to Global target.",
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
        "Target validation failed for {}: Windows could not verify the target executable. Refresh targets and reselect the intended window, use matching privileges, or switch to Global target.",
        target_name(title, expected_exe_name)
    )
}

fn target_focus_error_message(title: &str, exe_name: &str, error: &std::io::Error) -> String {
    format!(
        "Target focus failed for {}: {}. Windows may block focus changes for elevated, secure-desktop, or inactive apps. Bring the target to the foreground manually, run Auto Macro Clicker at the same privilege level as the target, or use Global target.",
        target_name(title, exe_name),
        windows_failure_detail("SetForegroundWindow", "Windows did not allow focus transfer", error)
    )
}

fn target_focus_mismatch_message(title: &str, exe_name: &str) -> String {
    format!(
        "Target focus failed for {}: Windows reported success but the selected window is not foreground. Bring the target to the foreground manually, run Auto Macro Clicker at the same privilege level as the target, or use Global target.",
        target_name(title, exe_name)
    )
}

fn send_input_error_message(error: &std::io::Error) -> String {
    format!(
        "Input replay failed: {}. Windows can block input to elevated/admin or secure-desktop apps through UIPI. Run Auto Macro Clicker at the same privilege level as the target, choose a normal foreground target, or use Global target. Background input is not supported in V1.",
        windows_failure_detail("SendInput", "SendInput sent no input events", error)
    )
}

fn windows_failure_detail(api: &str, fallback: &str, error: &std::io::Error) -> String {
    match error.raw_os_error() {
        Some(0) | None => fallback.to_string(),
        Some(_) => format!("{fallback} ({api} failed: {error})"),
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;

    use windows_sys::Win32::Foundation::POINT;

    use super::*;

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
    fn keyboard_hook_conversion_records_key_events() {
        let keyboard = KBDLLHOOKSTRUCT {
            vkCode: 0x41,
            scanCode: 30,
            flags: 0,
            time: 0,
            dwExtraInfo: 0,
        };

        let down = keyboard_step_from_hook(WM_KEYDOWN, &keyboard).expect("key down step");
        let up = keyboard_step_from_hook(WM_KEYUP, &keyboard).expect("key up step");

        assert!(matches!(
            down,
            InputStep::KeyDown {
                vk: 0x41,
                scan_code: 30,
                ..
            }
        ));
        assert!(matches!(
            up,
            InputStep::KeyUp {
                vk: 0x41,
                scan_code: 30,
                ..
            }
        ));
    }

    #[test]
    fn keyboard_hook_conversion_preserves_extended_key_identity() {
        let keyboard = KBDLLHOOKSTRUCT {
            vkCode: VK_RCONTROL as u32,
            scanCode: 0x1d,
            flags: LLKHF_EXTENDED,
            time: 0,
            dwExtraInfo: 0,
        };

        assert!(matches!(
            keyboard_step_from_hook(WM_KEYDOWN, &keyboard),
            Some(InputStep::KeyDown {
                vk,
                scan_code: 0x1d,
                extended: true,
                ..
            }) if vk == VK_RCONTROL
        ));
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
    fn keyboard_hook_conversion_ignores_injected_events() {
        let keyboard = KBDLLHOOKSTRUCT {
            vkCode: 0x41,
            scanCode: 30,
            flags: LLKHF_INJECTED,
            time: 0,
            dwExtraInfo: 0,
        };

        assert!(keyboard_step_from_hook(WM_KEYDOWN, &keyboard).is_none());
        assert!(keyboard_step_from_hook(WM_KEYUP, &keyboard).is_none());
    }

    #[test]
    fn recording_filter_suppresses_complete_app_keyboard_sequences() {
        let mut filter = RecordingInputFilter::default();
        let key = (VK_SPACE as u32, 0x39, false);

        assert!(!filter.should_capture_keyboard(WM_KEYDOWN, key, true));
        assert!(!filter.should_capture_keyboard(WM_KEYUP, key, false));
        assert!(!filter.should_capture_keyboard(WM_KEYUP, key, false));
    }

    #[test]
    fn recording_filter_keeps_external_keyboard_release_after_focus_moves_to_app() {
        let mut filter = RecordingInputFilter::default();
        let key = (VK_TAB as u32, 0x0f, false);

        assert!(filter.should_capture_keyboard(WM_KEYDOWN, key, false));
        assert!(filter.should_capture_keyboard(WM_KEYUP, key, true));
    }

    #[test]
    fn recording_filter_suppresses_stop_control_click() {
        let mut filter = RecordingInputFilter::default();

        assert!(!filter.should_capture_mouse(WM_LBUTTONDOWN, 0, true));
        assert!(!filter.should_capture_mouse(WM_LBUTTONUP, 0, true));
        assert!(!filter.should_capture_mouse(WM_MOUSEMOVE, 0, true));
    }

    #[test]
    fn recording_filter_keeps_external_button_release_over_app() {
        let mut filter = RecordingInputFilter::default();

        assert!(filter.should_capture_mouse(WM_LBUTTONDOWN, 0, false));
        assert!(filter.should_capture_mouse(WM_LBUTTONUP, 0, true));
    }

    #[test]
    fn mouse_hook_conversion_records_move_buttons_and_wheel() {
        let mouse = MSLLHOOKSTRUCT {
            pt: POINT { x: 320, y: 240 },
            mouseData: (120u32 & 0xffff) << 16,
            flags: 0,
            time: 0,
            dwExtraInfo: 0,
        };

        let move_step = mouse_step_from_hook(WM_MOUSEMOVE, &mouse, true).expect("mouse move step");
        let down = mouse_step_from_hook(WM_LBUTTONDOWN, &mouse, true).expect("mouse down step");
        let up = mouse_step_from_hook(WM_LBUTTONUP, &mouse, true).expect("mouse up step");
        let wheel = mouse_step_from_hook(WM_MOUSEWHEEL, &mouse, true).expect("wheel step");

        assert!(matches!(
            move_step,
            InputStep::MouseMove { x: 320, y: 240, .. }
        ));
        assert!(matches!(
            down,
            InputStep::MouseDown {
                button: MouseButton::Left,
                x: 320,
                y: 240,
                ..
            }
        ));
        assert!(matches!(
            up,
            InputStep::MouseUp {
                button: MouseButton::Left,
                x: 320,
                y: 240,
                ..
            }
        ));
        assert!(matches!(
            wheel,
            InputStep::Wheel {
                delta: 120,
                x: 320,
                y: 240,
                ..
            }
        ));
    }

    #[test]
    fn mouse_hook_conversion_ignores_injected_events() {
        let mouse = MSLLHOOKSTRUCT {
            pt: POINT { x: 320, y: 240 },
            mouseData: 0,
            flags: LLMHF_INJECTED,
            time: 0,
            dwExtraInfo: 0,
        };

        assert!(mouse_step_from_hook(WM_MOUSEMOVE, &mouse, true).is_none());
        assert!(mouse_step_from_hook(WM_LBUTTONDOWN, &mouse, true).is_none());
        assert!(mouse_step_from_hook(WM_MOUSEWHEEL, &mouse, true).is_none());
    }

    #[test]
    fn mouse_hook_conversion_respects_move_throttle_decision() {
        let mouse = MSLLHOOKSTRUCT {
            pt: POINT { x: 320, y: 240 },
            mouseData: 0,
            flags: 0,
            time: 0,
            dwExtraInfo: 0,
        };

        assert!(mouse_step_from_hook(WM_MOUSEMOVE, &mouse, false).is_none());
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
            error: None,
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
            error: None,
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
            error: None,
        };

        assert!(capture.steps_for("macro-1").is_ok());
        let error = capture
            .steps_for("macro-2")
            .expect_err("recording destination must remain immutable");
        assert!(error.contains("macro-1"));
        assert!(error.contains("macro-2"));
    }

    #[test]
    fn captured_recording_rejects_a_stale_session_identity() {
        let capture = RecordingCapture {
            macro_id: "macro-1".into(),
            session_id: "session-2".into(),
            steps: Vec::new(),
            error: None,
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
    fn captured_recording_preserves_callback_overflow_as_a_fail_closed_error() {
        let capture = RecordingCapture {
            macro_id: "macro-1".into(),
            session_id: "session-1".into(),
            steps: vec![InputStep::Wait {
                id: "captured-before-overflow".into(),
                enabled: true,
                delay_ms: 0,
                duration_ms: 1,
            }],
            error: Some("recording preview queue overflowed".into()),
        };

        let error = capture.steps_for("macro-1").unwrap_err();
        assert!(error.contains("queue overflowed"));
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
            error: None,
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
        assert!(message.contains("same privilege level"));
        assert!(message.contains("Global target"));
    }

    #[test]
    fn send_input_failure_message_mentions_uipi_and_background_limit() {
        let error = std::io::Error::from_raw_os_error(0);
        let message = send_input_error_message(&error);

        assert!(message.contains("Input replay failed"));
        assert!(message.contains("SendInput"));
        assert!(message.contains("UIPI"));
        assert!(message.contains("Background input is not supported in V1"));
        assert!(!message.contains("operation completed successfully"));
    }

    #[test]
    fn unavailable_target_message_prompts_refresh() {
        let message = target_unavailable_message("Old Window", "old.exe");

        assert!(message.contains("Target window unavailable"));
        assert!(message.contains("Refresh targets"));
        assert!(message.contains("Global target"));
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
        assert!(error.contains("Global target"));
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
