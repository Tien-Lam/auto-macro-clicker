#![cfg(all(windows, feature = "native-test-harness"))]

use std::{
    env,
    fs::{self, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
    process::{Child, Command},
    ptr::{null, null_mut},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex, MutexGuard, OnceLock,
    },
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use auto_macro_clicker_lib::{
    model::{new_step_id, InputStep, MacroProfile, TargetSpec},
    native_test,
};
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, WPARAM},
    System::LibraryLoader::GetModuleHandleW,
    UI::WindowsAndMessaging::{
        CallNextHookEx, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW,
        GetForegroundWindow, GetMessageW, PostMessageW, PostQuitMessage, RegisterClassW,
        SetForegroundWindow, SetWindowsHookExW, ShowWindow, TranslateMessage, UnhookWindowsHookEx,
        CW_USEDEFAULT, HC_ACTION, KBDLLHOOKSTRUCT, LLKHF_INJECTED, MSG, SW_SHOW, WH_KEYBOARD_LL,
        WM_CHAR, WM_CLOSE, WM_DESTROY, WM_KEYDOWN, WM_KEYUP, WM_SYSKEYDOWN, WM_SYSKEYUP, WNDCLASSW,
        WS_OVERLAPPEDWINDOW, WS_VISIBLE,
    },
};

static NATIVE_TEST_LOCK: Mutex<()> = Mutex::new(());
static CHILD_OUTPUT_PATH: OnceLock<PathBuf> = OnceLock::new();

fn native_test_lock() -> MutexGuard<'static, ()> {
    NATIVE_TEST_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

#[test]
#[ignore = "requires an interactive Windows desktop and AMC_NATIVE_INTEGRATION=1"]
fn native_harness_replays_keyboard_into_disposable_window() {
    let _guard = native_test_lock();
    require_native_integration();

    let target = HarnessTarget::spawn();
    let profile = target.profile("Native replay", vec![key_down_a(), key_up_a()]);
    let cancel = Arc::new(AtomicBool::new(false));
    let paused = Arc::new(AtomicBool::new(false));

    run_profile_against_target(profile, target.hwnd, cancel, paused)
        .expect("native replay should succeed");

    assert!(
        wait_for_output(&target.output_path, Duration::from_secs(2), |output| {
            output_contains_complete_a_sequence(output)
        }),
        "expected the disposable target to receive and record the injected A key sequence"
    );
}

#[test]
#[ignore = "requires an interactive Windows desktop and AMC_NATIVE_INTEGRATION=1"]
fn native_harness_cancels_long_running_macro_before_next_input() {
    let _guard = native_test_lock();
    require_native_integration();

    let target = HarnessTarget::spawn();
    let profile = target.profile(
        "Native cancellation",
        vec![
            InputStep::Wait {
                id: new_step_id(),
                enabled: true,
                delay_ms: 0,
                duration_ms: 1_500,
            },
            key_down_a(),
            key_up_a(),
        ],
    );
    let cancel = Arc::new(AtomicBool::new(false));
    let paused = Arc::new(AtomicBool::new(false));
    let playback_cancel = cancel.clone();
    let playback_paused = paused.clone();
    let target_hwnd = target.hwnd;

    let join = thread::spawn(move || {
        run_profile_against_target(profile, target_hwnd, playback_cancel, playback_paused)
    });
    thread::sleep(Duration::from_millis(250));
    cancel.store(true, Ordering::SeqCst);

    join.join()
        .expect("native playback thread should not panic")
        .expect("native playback should return cleanly after cancellation");

    thread::sleep(Duration::from_millis(250));
    let output = read_output(&target.output_path);
    assert!(
        !output_contains_any_a_input(&output),
        "cancelled playback should not inject or deliver the key after the wait step, got: {output:?}"
    );
}

#[test]
#[ignore = "requires an interactive Windows desktop and AMC_NATIVE_INTEGRATION=1"]
fn native_harness_refuses_to_inject_after_foreground_loss() {
    let _guard = native_test_lock();
    require_native_integration();

    let target = HarnessTarget::spawn();
    let profile = target.profile(
        "Native foreground loss",
        vec![
            key_down_b(),
            key_up_b(),
            InputStep::Wait {
                id: new_step_id(),
                enabled: true,
                delay_ms: 0,
                duration_ms: 1_000,
            },
            key_down_a(),
            key_up_a(),
        ],
    );
    let cancel = Arc::new(AtomicBool::new(false));
    let paused = Arc::new(AtomicBool::new(false));
    let playback_cancel = cancel.clone();
    let playback_paused = paused.clone();
    let target_hwnd = target.hwnd;

    let join = thread::spawn(move || {
        run_profile_against_target(profile, target_hwnd, playback_cancel, playback_paused)
    });

    assert!(
        wait_for_output(&target.output_path, Duration::from_secs(2), |output| {
            output_contains_complete_b_sequence(output)
        }),
        "expected the disposable target to receive marker B input before the explicit wait step"
    );

    let foreground_owner = HarnessTarget::spawn();
    wait_for_foreground(foreground_owner.hwnd, Duration::from_secs(2))
        .expect("controlled foreground owner should steal focus before the next input step");

    let error = join
        .join()
        .expect("native playback thread should not panic")
        .expect_err("foreground loss should stop playback before SendInput runs");

    assert!(
        error.contains("refusing to inject") && error.contains("is not foreground"),
        "foreground-loss error should explain why injection was refused, got: {error}"
    );

    thread::sleep(Duration::from_millis(250));
    let target_output = read_output(&target.output_path);
    let foreground_output = read_output(&foreground_owner.output_path);
    assert!(
        output_contains_complete_b_sequence(&target_output),
        "original target output should retain the marker B input that proves capture was working, got: {target_output:?}"
    );
    assert!(
        !output_contains_any_a_input(&target_output),
        "original target should not receive or observe injected A input after foreground loss, got: {target_output:?}"
    );
    assert!(
        !output_contains_any_a_input(&foreground_output),
        "foreground owner should not receive or observe injected A input after foreground loss, got: {foreground_output:?}"
    );
}

#[test]
#[ignore = "spawned by the native harness parent tests"]
fn input_target_child_process() {
    if env::var("AMC_INPUT_TARGET_CHILD").as_deref() != Ok("1") {
        return;
    }

    run_input_target_child();
}

struct HarnessTarget {
    child: Child,
    hwnd: isize,
    process_id: u32,
    title: String,
    exe_name: String,
    ready_path: PathBuf,
    output_path: PathBuf,
}

impl HarnessTarget {
    fn spawn() -> Self {
        let nonce = unique_nonce();
        let ready_path = env::temp_dir().join(format!("amc-native-target-{nonce}.ready"));
        let output_path = env::temp_dir().join(format!("amc-native-target-{nonce}.out"));
        let title = format!("AMC Native Input Target {nonce}");
        let test_binary = env::current_exe().expect("resolve current test binary");

        let _ = fs::remove_file(&ready_path);
        let _ = fs::remove_file(&output_path);

        let mut child = Command::new(&test_binary)
            .arg("--ignored")
            .arg("--exact")
            .arg("input_target_child_process")
            .arg("--nocapture")
            .env("AMC_INPUT_TARGET_CHILD", "1")
            .env("AMC_INPUT_TARGET_READY", &ready_path)
            .env("AMC_INPUT_TARGET_OUTPUT", &output_path)
            .env("AMC_INPUT_TARGET_TITLE", &title)
            .spawn()
            .expect("spawn disposable native input target");

        let ready = wait_for_ready(&ready_path, &mut child, Duration::from_secs(8))
            .expect("disposable native input target should become ready");
        let exe_name = test_binary
            .file_name()
            .and_then(|item| item.to_str())
            .unwrap_or("windows_native_input.exe")
            .to_string();

        thread::sleep(Duration::from_millis(150));

        Self {
            child,
            hwnd: ready.hwnd,
            process_id: ready.process_id,
            title: ready.title,
            exe_name,
            ready_path,
            output_path,
        }
    }

    fn profile(&self, name: &str, steps: Vec<InputStep>) -> MacroProfile {
        let mut profile = MacroProfile::empty(name);
        profile.target = TargetSpec::Window {
            hwnd: self.hwnd,
            process_id: self.process_id,
            exe_name: self.exe_name.clone(),
            title: self.title.clone(),
        };
        profile.playback.initial_delay_ms = 100;
        profile.playback.repeat_delay_ms = 0;
        profile.steps = steps;
        profile
    }
}

impl Drop for HarnessTarget {
    fn drop(&mut self) {
        unsafe {
            let _ = PostMessageW(self.hwnd as HWND, WM_CLOSE, 0, 0);
        }

        let deadline = Instant::now() + Duration::from_secs(2);
        loop {
            match self.child.try_wait() {
                Ok(Some(_)) => break,
                Ok(None) if Instant::now() < deadline => thread::sleep(Duration::from_millis(50)),
                Ok(None) | Err(_) => {
                    let _ = self.child.kill();
                    let _ = self.child.wait();
                    break;
                }
            }
        }

        let _ = fs::remove_file(&self.ready_path);
        let _ = fs::remove_file(&self.output_path);
    }
}

struct ReadyInfo {
    hwnd: isize,
    process_id: u32,
    title: String,
}

fn require_native_integration() {
    assert_eq!(
        env::var("AMC_NATIVE_INTEGRATION").ok().as_deref(),
        Some("1"),
        "set AMC_NATIVE_INTEGRATION=1 before running ignored native input harness tests"
    );
}

fn run_profile_against_target(
    profile: MacroProfile,
    target_hwnd: isize,
    cancel: Arc<AtomicBool>,
    paused: Arc<AtomicBool>,
) -> Result<(), String> {
    native_test::run_profile_with_input_guard(profile, cancel, paused, move |step| {
        ensure_target_foreground(target_hwnd, step)
    })
}

fn ensure_target_foreground(target_hwnd: isize, step: &InputStep) -> Result<(), String> {
    let foreground = unsafe { GetForegroundWindow() } as isize;
    if foreground == target_hwnd {
        return Ok(());
    }

    Err(format!(
        "refusing to inject {step:?}: disposable target hwnd {target_hwnd} is not foreground, current foreground hwnd is {foreground}"
    ))
}

fn wait_for_foreground(hwnd: isize, timeout: Duration) -> Result<(), String> {
    let deadline = Instant::now() + timeout;

    loop {
        let foreground = unsafe { GetForegroundWindow() } as isize;
        if foreground == hwnd {
            return Ok(());
        }

        if Instant::now() >= deadline {
            return Err(format!(
                "timed out waiting for hwnd {hwnd} to become foreground; current foreground hwnd is {foreground}"
            ));
        }

        thread::sleep(Duration::from_millis(50));
    }
}

fn wait_for_ready(path: &Path, child: &mut Child, timeout: Duration) -> Result<ReadyInfo, String> {
    let deadline = Instant::now() + timeout;

    loop {
        if let Ok(Some(info)) = parse_ready_file(path) {
            return Ok(info);
        }

        if let Some(status) = child
            .try_wait()
            .map_err(|error| format!("checking child process failed: {error}"))?
        {
            return Err(format!(
                "child process exited before becoming ready: {status}"
            ));
        }

        if Instant::now() >= deadline {
            return Err("timed out waiting for disposable native input target".into());
        }

        thread::sleep(Duration::from_millis(50));
    }
}

fn parse_ready_file(path: &Path) -> Result<Option<ReadyInfo>, String> {
    let raw = match fs::read_to_string(path) {
        Ok(raw) => raw,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(format!("reading ready file failed: {error}")),
    };

    let mut hwnd = None;
    let mut process_id = None;
    let mut title = None;

    for line in raw.lines() {
        if let Some(value) = line.strip_prefix("hwnd=") {
            hwnd = value.parse::<isize>().ok();
        } else if let Some(value) = line.strip_prefix("pid=") {
            process_id = value.parse::<u32>().ok();
        } else if let Some(value) = line.strip_prefix("title=") {
            title = Some(value.to_string());
        }
    }

    Ok(match (hwnd, process_id, title) {
        (Some(hwnd), Some(process_id), Some(title)) => Some(ReadyInfo {
            hwnd,
            process_id,
            title,
        }),
        _ => None,
    })
}

fn wait_for_output(path: &Path, timeout: Duration, predicate: impl Fn(&str) -> bool) -> bool {
    let deadline = Instant::now() + timeout;

    loop {
        let output = fs::read_to_string(path).unwrap_or_default();
        if predicate(&output) {
            return true;
        }

        if Instant::now() >= deadline {
            return false;
        }

        thread::sleep(Duration::from_millis(50));
    }
}

fn read_output(path: &Path) -> String {
    fs::read_to_string(path).unwrap_or_else(|error| {
        panic!(
            "reading native harness output file {} failed: {error}",
            path.display()
        )
    })
}

fn output_contains_complete_a_sequence(output: &str) -> bool {
    output_contains_complete_key_sequence(output, 65, 'a')
}

fn output_contains_complete_b_sequence(output: &str) -> bool {
    output_contains_complete_key_sequence(output, 66, 'b')
}

fn output_contains_any_a_input(output: &str) -> bool {
    output_contains_any_key_input(output, 65, 'a')
}

fn output_contains_complete_key_sequence(output: &str, vk: u32, character: char) -> bool {
    output.contains(&format!("hook:down:{vk}"))
        && output.contains(&format!("hook:up:{vk}"))
        && output.contains(&format!("target:down:{vk}"))
        && output.contains(&format!("target:up:{vk}"))
        && output
            .to_ascii_lowercase()
            .contains(&format!("target:char:{}", character.to_ascii_lowercase()))
}

fn output_contains_any_key_input(output: &str, vk: u32, character: char) -> bool {
    output.contains(&format!("hook:down:{vk}"))
        || output.contains(&format!("hook:up:{vk}"))
        || output.contains(&format!("target:down:{vk}"))
        || output.contains(&format!("target:up:{vk}"))
        || output
            .to_ascii_lowercase()
            .contains(&format!("target:char:{}", character.to_ascii_lowercase()))
}

fn key_down_a() -> InputStep {
    InputStep::KeyDown {
        id: new_step_id(),
        enabled: true,
        delay_ms: 0,
        vk: 0x41,
        scan_code: 0,
        label: "A".into(),
    }
}

fn key_up_a() -> InputStep {
    InputStep::KeyUp {
        id: new_step_id(),
        enabled: true,
        delay_ms: 0,
        vk: 0x41,
        scan_code: 0,
        label: "A".into(),
    }
}

fn key_down_b() -> InputStep {
    InputStep::KeyDown {
        id: new_step_id(),
        enabled: true,
        delay_ms: 0,
        vk: 0x42,
        scan_code: 0,
        label: "B".into(),
    }
}

fn key_up_b() -> InputStep {
    InputStep::KeyUp {
        id: new_step_id(),
        enabled: true,
        delay_ms: 0,
        vk: 0x42,
        scan_code: 0,
        label: "B".into(),
    }
}

fn run_input_target_child() {
    let ready_path = PathBuf::from(
        env::var_os("AMC_INPUT_TARGET_READY").expect("AMC_INPUT_TARGET_READY is required"),
    );
    let output_path = PathBuf::from(
        env::var_os("AMC_INPUT_TARGET_OUTPUT").expect("AMC_INPUT_TARGET_OUTPUT is required"),
    );
    let title = env::var("AMC_INPUT_TARGET_TITLE").expect("AMC_INPUT_TARGET_TITLE is required");

    fs::write(&output_path, "").expect("create target output file");
    CHILD_OUTPUT_PATH
        .set(output_path)
        .expect("set target output file once");

    unsafe {
        let class_name = wide(&format!("AutoMacroClickerNativeTarget{}", unique_nonce()));
        let title_wide = wide(&title);
        let hinstance = GetModuleHandleW(null());
        assert!(!hinstance.is_null(), "GetModuleHandleW failed");

        let keyboard_hook = SetWindowsHookExW(
            WH_KEYBOARD_LL,
            Some(target_keyboard_hook_proc),
            null_mut(),
            0,
        );
        assert!(
            !keyboard_hook.is_null(),
            "SetWindowsHookExW failed: {}",
            std::io::Error::last_os_error()
        );

        let window_class = WNDCLASSW {
            lpfnWndProc: Some(target_window_proc),
            hInstance: hinstance,
            lpszClassName: class_name.as_ptr(),
            ..std::mem::zeroed()
        };
        assert_ne!(
            RegisterClassW(&window_class),
            0,
            "RegisterClassW failed: {}",
            std::io::Error::last_os_error()
        );

        let hwnd = CreateWindowExW(
            0,
            class_name.as_ptr(),
            title_wide.as_ptr(),
            WS_OVERLAPPEDWINDOW | WS_VISIBLE,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            360,
            180,
            null_mut(),
            null_mut(),
            hinstance,
            null_mut(),
        );
        assert!(
            !hwnd.is_null(),
            "CreateWindowExW failed: {}",
            std::io::Error::last_os_error()
        );

        ShowWindow(hwnd, SW_SHOW);
        SetForegroundWindow(hwnd);
        fs::write(
            ready_path,
            format!(
                "hwnd={}\npid={}\ntitle={title}\n",
                hwnd as isize,
                std::process::id()
            ),
        )
        .expect("write target ready file");

        let mut message = std::mem::zeroed::<MSG>();
        while GetMessageW(&mut message, null_mut(), 0, 0) > 0 {
            TranslateMessage(&message);
            DispatchMessageW(&message);
        }

        UnhookWindowsHookEx(keyboard_hook);
    }
}

unsafe extern "system" fn target_keyboard_hook_proc(
    code: i32,
    w_param: WPARAM,
    l_param: LPARAM,
) -> LRESULT {
    if code == HC_ACTION as i32 {
        let keyboard = *(l_param as *const KBDLLHOOKSTRUCT);
        if keyboard.flags & LLKHF_INJECTED != 0 {
            match w_param as u32 {
                WM_KEYDOWN | WM_SYSKEYDOWN => append_key_event("hook:down", keyboard.vkCode),
                WM_KEYUP | WM_SYSKEYUP => append_key_event("hook:up", keyboard.vkCode),
                _ => {}
            }
        }
    }

    CallNextHookEx(null_mut(), code, w_param, l_param)
}

unsafe extern "system" fn target_window_proc(
    hwnd: HWND,
    message: u32,
    w_param: WPARAM,
    l_param: LPARAM,
) -> LRESULT {
    match message {
        WM_KEYDOWN | WM_SYSKEYDOWN => {
            append_key_event("target:down", w_param as u32);
            DefWindowProcW(hwnd, message, w_param, l_param)
        }
        WM_KEYUP | WM_SYSKEYUP => {
            append_key_event("target:up", w_param as u32);
            DefWindowProcW(hwnd, message, w_param, l_param)
        }
        WM_CHAR => {
            append_received_char(w_param as u32);
            0
        }
        WM_CLOSE => {
            DestroyWindow(hwnd);
            0
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hwnd, message, w_param, l_param),
    }
}

fn append_received_char(value: u32) {
    let Some(character) = char::from_u32(value) else {
        return;
    };
    if character.is_control() {
        return;
    }

    append_output_line(format!("target:char:{character}"));
}

fn append_key_event(prefix: &str, vk: u32) {
    append_output_line(format!("{prefix}:{vk}"));
}

fn append_output_line(line: String) {
    let Some(path) = CHILD_OUTPUT_PATH.get() else {
        return;
    };

    if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(file, "{line}");
    }
}

fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(std::iter::once(0)).collect()
}

fn unique_nonce() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    format!("{}-{nanos}", std::process::id())
}
