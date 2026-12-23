#![cfg(all(windows, feature = "native-test-harness"))]

use std::{
    env,
    fs::{self, OpenOptions},
    io::Write,
    mem::size_of,
    path::{Path, PathBuf},
    process::{Child, Command},
    ptr::{null, null_mut},
    sync::{
        atomic::{AtomicBool, AtomicIsize, Ordering},
        mpsc, Arc, Mutex, MutexGuard, OnceLock,
    },
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use auto_macro_clicker_lib::{
    model::{new_step_id, InputStep, KeyModifier, MacroProfile, MouseButton, TargetSpec},
    native_test,
};
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
    Graphics::Gdi::ClientToScreen,
    System::LibraryLoader::GetModuleHandleW,
    UI::{
        HiDpi::{
            LogicalToPhysicalPointForPerMonitorDPI, SetProcessDpiAwarenessContext,
            DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
        },
        Input::KeyboardAndMouse::{
            GetAsyncKeyState, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBDINPUT,
            KEYEVENTF_KEYUP, MOUSEEVENTF_LEFTUP, MOUSEINPUT,
        },
        WindowsAndMessaging::{
            CallNextHookEx, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW,
            GetAncestor, GetClientRect, GetForegroundWindow, GetMessageW, IsIconic, PostMessageW,
            PostQuitMessage, RegisterClassW, SetForegroundWindow, SetWindowTextW,
            SetWindowsHookExW, ShowWindow, TranslateMessage, UnhookWindowsHookEx, WindowFromPoint,
            GA_ROOT, HC_ACTION, KBDLLHOOKSTRUCT, LLKHF_INJECTED, LLMHF_INJECTED, MSG,
            MSLLHOOKSTRUCT, SW_MINIMIZE, SW_SHOW, WH_KEYBOARD_LL, WH_MOUSE_LL, WM_CHAR, WM_CLOSE,
            WM_DESTROY, WM_KEYDOWN, WM_KEYUP, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE,
            WM_MOUSEWHEEL, WM_SYSKEYDOWN, WM_SYSKEYUP, WNDCLASSW, WS_OVERLAPPEDWINDOW, WS_VISIBLE,
        },
    },
};

static NATIVE_TEST_LOCK: Mutex<()> = Mutex::new(());
static CHILD_OUTPUT_PATH: OnceLock<PathBuf> = OnceLock::new();
static CHILD_HWND: AtomicIsize = AtomicIsize::new(0);
static DPI_AWARENESS_CONFIGURED: OnceLock<()> = OnceLock::new();
const MOUSE_COORD_TOLERANCE: i32 = 4;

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
fn native_harness_activates_covered_nonforeground_target_before_keyboard_replay() {
    let _guard = native_test_lock();
    require_native_integration();

    let target = HarnessTarget::spawn();
    let covered_point = target.client_point(2, 2);
    let covering_window = HarnessTarget::spawn();
    wait_for_foreground(covering_window.hwnd, Duration::from_secs(2))
        .expect("covering disposable window should own foreground before playback");
    assert_ne!(unsafe { GetForegroundWindow() } as isize, target.hwnd);
    assert_eq!(
        unsafe {
            GetAncestor(
                WindowFromPoint(POINT {
                    x: covered_point.screen_x,
                    y: covered_point.screen_y,
                }),
                GA_ROOT,
            )
        } as isize,
        covering_window.hwnd,
        "selected disposable target should be covered before playback"
    );

    let profile = target.profile(
        "Native covered target activation",
        vec![key_down_a(), key_up_a()],
    );
    run_profile_against_target(
        profile,
        target.hwnd,
        Arc::new(AtomicBool::new(false)),
        Arc::new(AtomicBool::new(false)),
    )
    .expect("playback should activate the selected covered target before injecting input");

    assert_eq!(unsafe { GetForegroundWindow() } as isize, target.hwnd);
    assert!(
        wait_for_output(&target.output_path, Duration::from_secs(2), |output| {
            output_contains_complete_a_sequence(output)
        }),
        "selected target should receive actual key and character messages after activation"
    );
    let covering_output = read_output(&covering_window.output_path);
    assert!(
        !output_contains_any_target_key_input(&covering_output, 65, 'a'),
        "covering window must not receive replayed key messages; global hook observations are allowed: {covering_output:?}"
    );
}

#[test]
#[ignore = "requires an interactive Windows desktop and AMC_NATIVE_INTEGRATION=1"]
fn native_harness_restores_minimized_target_before_keyboard_replay() {
    let _guard = native_test_lock();
    require_native_integration();

    let target = HarnessTarget::spawn();
    let foreground_owner = HarnessTarget::spawn();
    unsafe {
        ShowWindow(target.hwnd as HWND, SW_MINIMIZE);
    }
    focus_harness_window(foreground_owner.hwnd, Duration::from_secs(2))
        .expect("other disposable window should own foreground before playback");
    assert_eq!(
        unsafe { GetForegroundWindow() } as isize,
        foreground_owner.hwnd
    );
    assert_ne!(
        unsafe { IsIconic(target.hwnd as HWND) },
        0,
        "selected disposable target should be minimized before playback"
    );

    let profile = target.profile(
        "Native minimized target activation",
        vec![key_down_a(), key_up_a()],
    );
    run_profile_against_target(
        profile,
        target.hwnd,
        Arc::new(AtomicBool::new(false)),
        Arc::new(AtomicBool::new(false)),
    )
    .expect("playback should restore and activate the selected minimized target before input");

    assert_eq!(unsafe { IsIconic(target.hwnd as HWND) }, 0);
    assert_eq!(unsafe { GetForegroundWindow() } as isize, target.hwnd);
    assert!(
        wait_for_output(&target.output_path, Duration::from_secs(2), |output| {
            output_contains_complete_a_sequence(output)
        }),
        "restored selected target should receive actual key and character messages"
    );
    let foreground_output = read_output(&foreground_owner.output_path);
    assert!(
        !output_contains_any_target_key_input(&foreground_output, 65, 'a'),
        "previous foreground owner must not receive replayed key messages; global hook observations are allowed: {foreground_output:?}"
    );
}

#[test]
#[ignore = "requires an interactive Windows desktop and AMC_NATIVE_INTEGRATION=1"]
fn native_harness_replays_mouse_into_disposable_window() {
    let _guard = native_test_lock();
    require_native_integration();

    let target = HarnessTarget::spawn();
    let move_point = target.client_point(1, 2);
    let action_point = target.client_point(3, 2);
    let profile = target.profile(
        "Native mouse replay",
        vec![
            InputStep::MouseMove {
                id: new_step_id(),
                enabled: true,
                delay_ms: 0,
                x: move_point.screen_x,
                y: move_point.screen_y,
            },
            InputStep::Wheel {
                id: new_step_id(),
                enabled: true,
                delay_ms: 100,
                delta: 120,
                x: action_point.screen_x,
                y: action_point.screen_y,
            },
            InputStep::MouseDown {
                id: new_step_id(),
                enabled: true,
                delay_ms: 0,
                button: MouseButton::Left,
                x: action_point.screen_x,
                y: action_point.screen_y,
            },
            InputStep::MouseUp {
                id: new_step_id(),
                enabled: true,
                delay_ms: 0,
                button: MouseButton::Left,
                x: action_point.screen_x,
                y: action_point.screen_y,
            },
        ],
    );
    let cancel = Arc::new(AtomicBool::new(false));
    let paused = Arc::new(AtomicBool::new(false));

    run_profile_against_target(profile, target.hwnd, cancel, paused)
        .expect("native mouse replay should succeed");

    let matched = wait_for_output(&target.output_path, Duration::from_secs(2), |output| {
        output_contains_complete_mouse_sequence(output, move_point, action_point)
    });
    let output = read_output(&target.output_path);
    assert!(
        matched,
        "expected the disposable target to receive mouse messages, observe injected mouse hook events, and confirm the target window was under each routed point; move screen {},{} / hook {},{} / client {},{} and click/wheel screen {},{} / hook {},{} / client {},{}; got: {output:?}",
        move_point.screen_x,
        move_point.screen_y,
        move_point.hook_x,
        move_point.hook_y,
        move_point.client_x,
        move_point.client_y,
        action_point.screen_x,
        action_point.screen_y,
        action_point.hook_x,
        action_point.hook_y,
        action_point.client_x,
        action_point.client_y
    );
}

#[test]
#[ignore = "requires an interactive Windows desktop and AMC_NATIVE_INTEGRATION=1"]
fn native_harness_types_text_double_clicks_and_presses_a_key() {
    let _guard = native_test_lock();
    require_native_integration();

    let target = HarnessTarget::spawn();
    let point = target.client_point(2, 2);
    let text = "Zoë 仕事 😀";
    let profile = target.profile(
        "Native combined steps",
        vec![
            InputStep::Click {
                id: new_step_id(),
                enabled: true,
                delay_ms: 0,
                button: MouseButton::Left,
                clicks: 2,
                x: point.screen_x,
                y: point.screen_y,
            },
            InputStep::TypeText {
                id: new_step_id(),
                enabled: true,
                delay_ms: 100,
                text: text.into(),
                char_delay_ms: None,
            },
            InputStep::KeyPress {
                id: new_step_id(),
                enabled: true,
                delay_ms: 100,
                vk: 0x42,
                scan_code: 0,
                extended: false,
                label: "B".into(),
                modifiers: vec![KeyModifier::Shift],
            },
        ],
    );
    run_profile_against_target(
        profile,
        target.hwnd,
        Arc::new(AtomicBool::new(false)),
        Arc::new(AtomicBool::new(false)),
    )
    .expect("combined steps should succeed");

    let mut expected: Vec<u16> = text.encode_utf16().collect();
    expected.push(u16::from(b'B'));
    let received = |output: &str| -> Vec<u16> {
        output
            .lines()
            .filter_map(|line| line.strip_prefix("target:unit:")?.parse().ok())
            .collect()
    };
    let matched = wait_for_output(&target.output_path, Duration::from_secs(2), |output| {
        received(output) == expected
            && output.matches("hook:left_down:").count() == 2
            && output.matches("hook:left_up:").count() == 2
            && output_contains_key_down_and_up(output, 0x42)
    });
    assert!(
        matched,
        "expected two clicks, the typed text and Shift+B; got: {:?}",
        read_output(&target.output_path)
    );
    assert!(
        unsafe { GetAsyncKeyState(0x10) } >= 0,
        "Shift must not stay held"
    );
}

#[test]
#[ignore = "requires an interactive Windows desktop and AMC_NATIVE_INTEGRATION=1"]
fn native_harness_replays_negative_wheel_at_recorded_point() {
    let _guard = native_test_lock();
    require_native_integration();

    let target = HarnessTarget::spawn();
    let action_point = target.client_point(2, 2);
    let profile = target.profile(
        "Native negative wheel replay",
        vec![InputStep::Wheel {
            id: new_step_id(),
            enabled: true,
            delay_ms: 0,
            delta: -120,
            x: action_point.screen_x,
            y: action_point.screen_y,
        }],
    );
    let cancel = Arc::new(AtomicBool::new(false));
    let paused = Arc::new(AtomicBool::new(false));

    run_profile_against_target(profile, target.hwnd, cancel, paused)
        .expect("negative native wheel replay should succeed");

    let matched = wait_for_output(&target.output_path, Duration::from_secs(2), |output| {
        output.lines().any(|line| {
            mouse_wheel_line_matches(
                line,
                "hook:wheel",
                -120,
                action_point.hook_x,
                action_point.hook_y,
            )
        }) && output.lines().any(|line| {
            mouse_wheel_line_matches(
                line,
                "target:wheel",
                -120,
                action_point.screen_x,
                action_point.screen_y,
            )
        }) && output.lines().any(|line| {
            mouse_route_line_matches(
                line,
                "hook_target:wheel",
                action_point.hook_x,
                action_point.hook_y,
            )
        })
    });
    let output = read_output(&target.output_path);
    assert!(
        matched,
        "expected negative wheel input at the recorded target point, got: {output:?}"
    );
}

#[test]
#[ignore = "requires an interactive Windows desktop and AMC_NATIVE_INTEGRATION=1"]
fn native_harness_refuses_window_target_mouse_point_outside_target() {
    let _guard = native_test_lock();
    require_native_integration();

    let target = HarnessTarget::spawn();
    let profile = target.profile(
        "Native mouse route guard",
        vec![InputStep::MouseDown {
            id: new_step_id(),
            enabled: true,
            delay_ms: 0,
            button: MouseButton::Left,
            x: 0,
            y: 0,
        }],
    );
    let cancel = Arc::new(AtomicBool::new(false));
    let paused = Arc::new(AtomicBool::new(false));

    let error = run_profile_against_target(profile, target.hwnd, cancel, paused)
        .expect_err("mouse step outside the selected target should be refused");

    assert!(
        error.contains("Playback stopped before") && error.contains("the point 0,0 is not on"),
        "route-guard error should explain that the mouse point is outside the target, got: {error}"
    );

    thread::sleep(Duration::from_millis(250));
    let output = read_output(&target.output_path);
    assert!(
        !output_contains_hook_mouse_down(&output) && !output.contains("target:left_down:"),
        "route-guarded mouse step should not reach SendInput or the target, got: {output:?}"
    );
}

#[test]
#[ignore = "requires an interactive Windows desktop and AMC_NATIVE_INTEGRATION=1"]
fn native_harness_allows_window_target_title_change() {
    let _guard = native_test_lock();
    require_native_integration();

    let target = HarnessTarget::spawn();
    let profile = target.profile(
        "Native mutable title target",
        vec![key_down_a(), key_up_a()],
    );
    let changed_title = wide("AMC Native Input Retargeted");
    unsafe {
        assert_ne!(
            SetWindowTextW(target.hwnd as HWND, changed_title.as_ptr()),
            0,
            "SetWindowTextW failed: {}",
            std::io::Error::last_os_error()
        );
    }
    let cancel = Arc::new(AtomicBool::new(false));
    let paused = Arc::new(AtomicBool::new(false));

    run_profile_against_target(profile, target.hwnd, cancel, paused)
        .expect("title changes should not invalidate the same hwnd and process target");

    thread::sleep(Duration::from_millis(250));
    let output = read_output(&target.output_path);
    assert!(
        output_contains_complete_a_sequence(&output),
        "title-changed target should receive the complete key sequence, got: {output:?}"
    );
}

#[test]
#[ignore = "requires an interactive Windows desktop and AMC_NATIVE_INTEGRATION=1"]
fn native_harness_refuses_window_target_executable_path_mismatch() {
    let _guard = native_test_lock();
    require_native_integration();

    let target = HarnessTarget::spawn();
    let mut profile = target.profile(
        "Native executable identity guard",
        vec![key_down_a(), key_up_a()],
    );
    let unexpected_path = r"C:\unexpected\target.exe";
    if let TargetSpec::Window { exe_path, .. } = &mut profile.target {
        *exe_path = unexpected_path.into();
    }
    let cancel = Arc::new(AtomicBool::new(false));
    let paused = Arc::new(AtomicBool::new(false));

    let error = run_profile_against_target(profile, target.hwnd, cancel, paused)
        .expect_err("executable mismatch should invalidate the selected target");

    assert!(
        error.contains("Target window changed")
            && error.contains(unexpected_path)
            && error.contains(&target.exe_path),
        "executable-mismatch error should explain that target identity changed, got: {error}"
    );

    thread::sleep(Duration::from_millis(250));
    let output = read_output(&target.output_path);
    assert!(
        !output_contains_any_a_input(&output),
        "executable-mismatched target should not receive input, got: {output:?}"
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
    let playback = NativePlaybackThread::spawn(profile, target.hwnd, cancel.clone(), paused);
    thread::sleep(Duration::from_millis(250));
    playback.cancel();

    playback
        .join()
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
fn native_harness_pre_cancelled_playback_does_not_focus_target() {
    let _guard = native_test_lock();
    require_native_integration();

    let target = HarnessTarget::spawn();
    let foreground_owner = HarnessTarget::spawn();
    wait_for_foreground(foreground_owner.hwnd, Duration::from_secs(2))
        .expect("controlled foreground owner should be foreground before playback starts");

    let profile = target.profile(
        "Native pre-cancel focus guard",
        vec![key_down_a(), key_up_a()],
    );
    let cancel = Arc::new(AtomicBool::new(true));
    let paused = Arc::new(AtomicBool::new(false));

    run_profile_against_target(profile, target.hwnd, cancel, paused)
        .expect("pre-cancelled playback should finish without side effects");

    thread::sleep(Duration::from_millis(250));
    assert_eq!(
        unsafe { GetForegroundWindow() } as isize,
        foreground_owner.hwnd,
        "pre-cancelled playback should not focus the configured target"
    );
    let target_output = read_output(&target.output_path);
    let foreground_output = read_output(&foreground_owner.output_path);
    assert!(
        !output_contains_any_a_input(&target_output) && !output_contains_any_a_input(&foreground_output),
        "pre-cancelled playback should not inject input, target: {target_output:?}, foreground: {foreground_output:?}"
    );
}

#[test]
#[ignore = "requires an interactive Windows desktop and AMC_NATIVE_INTEGRATION=1"]
fn native_harness_cancellation_from_guard_prevents_current_input_dispatch() {
    let _guard = native_test_lock();
    require_native_integration();

    let target = HarnessTarget::spawn();
    let profile = target.profile("Native guard cancellation", vec![key_down_a(), key_up_a()]);
    let cancel = Arc::new(AtomicBool::new(false));
    let guard_cancel = cancel.clone();
    let paused = Arc::new(AtomicBool::new(false));

    native_test::run_profile_with_input_guard(profile, cancel, paused, move |_step| {
        guard_cancel.store(true, Ordering::SeqCst);
        Ok(())
    })
    .expect("cancellation from the input guard should stop playback cleanly");

    thread::sleep(Duration::from_millis(250));
    let output = read_output(&target.output_path);
    assert!(
        !output_contains_any_a_input(&output),
        "cancellation from the input guard should stop the current input before SendInput, got: {output:?}"
    );
}

#[test]
#[ignore = "requires an interactive Windows desktop and AMC_NATIVE_INTEGRATION=1"]
fn native_harness_runtime_stop_during_guard_prevents_current_input_dispatch() {
    let _guard = native_test_lock();
    require_native_integration();

    let target = HarnessTarget::spawn();
    let profile = target.profile(
        "Native runtime stop during guard",
        vec![key_down_a(), key_down_b(), key_up_b(), key_up_a()],
    );
    let paused = Arc::new(AtomicBool::new(false));

    native_test::run_profile_with_runtime_stop_during_input_guard(profile, paused)
        .expect("runtime stop during the input guard should stop playback cleanly");

    thread::sleep(Duration::from_millis(250));
    let output = read_output(&target.output_path);
    assert!(
        !output_contains_any_a_input(&output) && !output_contains_any_b_input(&output),
        "runtime stop should become visible during the guard and prevent the current input before SendInput, got: {output:?}"
    );
}

#[test]
#[ignore = "requires an interactive Windows desktop and AMC_NATIVE_INTEGRATION=1"]
fn native_harness_releases_held_key_after_cancellation() {
    let _guard = native_test_lock();
    require_native_integration();

    let target = HarnessTarget::spawn();
    let profile = target.profile(
        "Native held key cancellation",
        vec![
            key_down_a(),
            InputStep::Wait {
                id: new_step_id(),
                enabled: true,
                delay_ms: 0,
                duration_ms: 10_000,
            },
            key_down_b(),
            key_up_b(),
            key_up_a(),
        ],
    );
    let cancel = Arc::new(AtomicBool::new(false));
    let paused = Arc::new(AtomicBool::new(false));
    let (playback, done_rx) =
        NativePlaybackThread::spawn_with_done(profile, target.hwnd, cancel.clone(), paused);
    let mut cleanup = NativeHeldInputCleanup::key(0x41);

    assert!(
        wait_for_output(&target.output_path, Duration::from_secs(2), |output| {
            output_contains_key_down(output, 65)
        }),
        "expected the disposable target to observe A key down before cancellation"
    );
    cancel.store(true, Ordering::SeqCst);

    let completed_before_recorded_key_up =
        done_rx.recv_timeout(Duration::from_millis(1_000)).is_ok();
    if !completed_before_recorded_key_up {
        cleanup.release_now();
    }

    playback
        .join()
        .expect("native playback should release the held key after cancellation");
    assert!(
        completed_before_recorded_key_up,
        "native playback should finish promptly after cancellation, before the recorded post-wait key-up step can run"
    );

    let matched = wait_for_output(&target.output_path, Duration::from_secs(2), |output| {
        output_contains_key_down_and_up(output, 65)
    });
    if matched {
        cleanup.disarm();
    }
    let output = read_output(&target.output_path);
    assert!(
        matched,
        "expected cancellation cleanup to release the held A key, got: {output:?}"
    );
    assert!(
        !output_contains_any_b_input(&output),
        "cancelled playback should not reach the recorded post-wait B marker before cleanup release, got: {output:?}"
    );
}

#[test]
#[ignore = "requires an interactive Windows desktop and AMC_NATIVE_INTEGRATION=1"]
fn native_harness_releases_held_key_and_stops_if_foreground_lost_before_recorded_release() {
    let _guard = native_test_lock();
    require_native_integration();

    let target = HarnessTarget::spawn();
    let profile = target.profile(
        "Native held key foreground loss",
        vec![
            key_down_a(),
            InputStep::Wait {
                id: new_step_id(),
                enabled: true,
                delay_ms: 0,
                duration_ms: 5_000,
            },
            key_up_a(),
            key_down_b(),
            key_up_b(),
        ],
    );
    let cancel = Arc::new(AtomicBool::new(false));
    let paused = Arc::new(AtomicBool::new(false));
    let playback = NativePlaybackThread::spawn(profile, target.hwnd, cancel, paused);

    assert!(
        wait_for_output(&target.output_path, Duration::from_secs(2), |output| {
            output_contains_key_down(output, 65)
        }),
        "expected the disposable target to receive held A key down before foreground loss"
    );

    let foreground_owner = HarnessTarget::spawn();
    wait_for_foreground(foreground_owner.hwnd, Duration::from_secs(2))
        .expect("controlled foreground owner should steal focus before the recorded key-up step");

    let error = playback
        .join()
        .expect_err("foreground loss before a recorded held release should stop playback");

    assert!(
        error.contains("releasing") && error.contains("is no longer in front"),
        "foreground-loss error should point at the recorded held release step, got: {error}"
    );

    let target_output = read_output(&target.output_path);
    let foreground_output = read_output(&foreground_owner.output_path);
    assert!(
        output_contains_hook_key_down_and_up(&target_output, 65),
        "recorded held release should still release A for safety after foreground loss, got: {target_output:?}"
    );
    assert!(
        !output_contains_any_b_input(&target_output) && !output_contains_any_b_input(&foreground_output),
        "playback should stop at the recorded held release instead of continuing to B, target: {target_output:?}, foreground: {foreground_output:?}"
    );
}

#[test]
#[ignore = "requires an interactive Windows desktop and AMC_NATIVE_INTEGRATION=1"]
fn native_harness_releases_held_mouse_button_after_cancellation() {
    let _guard = native_test_lock();
    require_native_integration();

    let target = HarnessTarget::spawn();
    let action_point = target.client_point(2, 2);
    let profile = target.profile(
        "Native held mouse cancellation",
        vec![
            InputStep::MouseMove {
                id: new_step_id(),
                enabled: true,
                delay_ms: 0,
                x: action_point.screen_x,
                y: action_point.screen_y,
            },
            InputStep::MouseDown {
                id: new_step_id(),
                enabled: true,
                delay_ms: 100,
                button: MouseButton::Left,
                x: action_point.screen_x,
                y: action_point.screen_y,
            },
            InputStep::Wait {
                id: new_step_id(),
                enabled: true,
                delay_ms: 0,
                duration_ms: 10_000,
            },
            key_down_b(),
            key_up_b(),
            InputStep::MouseUp {
                id: new_step_id(),
                enabled: true,
                delay_ms: 0,
                button: MouseButton::Left,
                x: action_point.screen_x,
                y: action_point.screen_y,
            },
        ],
    );
    let cancel = Arc::new(AtomicBool::new(false));
    let paused = Arc::new(AtomicBool::new(false));
    let (playback, done_rx) =
        NativePlaybackThread::spawn_with_done(profile, target.hwnd, cancel.clone(), paused);
    let mut cleanup = NativeHeldInputCleanup::left_mouse_button();

    let mouse_down_observed = wait_for_output(
        &target.output_path,
        Duration::from_secs(2),
        output_contains_hook_mouse_down,
    );
    let output = read_output(&target.output_path);
    assert!(
        mouse_down_observed,
        "expected the disposable target hook to observe injected left mouse down before cancellation, got: {output:?}"
    );
    cancel.store(true, Ordering::SeqCst);

    let completed_before_recorded_mouse_up =
        done_rx.recv_timeout(Duration::from_millis(1_000)).is_ok();
    if !completed_before_recorded_mouse_up {
        cleanup.release_now();
    }

    playback
        .join()
        .expect("native playback should release the held mouse button after cancellation");
    assert!(
        completed_before_recorded_mouse_up,
        "native playback should finish promptly after cancellation, before the recorded post-wait mouse-up step can run"
    );

    let matched = wait_for_output(
        &target.output_path,
        Duration::from_secs(2),
        output_contains_hook_mouse_down_and_up,
    );
    if matched {
        cleanup.disarm();
    }
    let output = read_output(&target.output_path);
    assert!(
        matched,
        "expected cancellation cleanup to release the held left mouse button at the injected-input hook, got: {output:?}"
    );
    assert!(
        !output_contains_any_b_input(&output),
        "cancelled playback should not reach the recorded post-wait B marker before cleanup release, got: {output:?}"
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
    let playback = NativePlaybackThread::spawn(profile, target.hwnd, cancel, paused);

    assert!(
        wait_for_output(&target.output_path, Duration::from_secs(2), |output| {
            output_contains_complete_b_sequence(output)
        }),
        "expected the disposable target to receive marker B input before the explicit wait step"
    );

    let foreground_owner = HarnessTarget::spawn();
    wait_for_foreground(foreground_owner.hwnd, Duration::from_secs(2))
        .expect("controlled foreground owner should steal focus before the next input step");

    let error = playback
        .join()
        .expect_err("foreground loss should stop playback before SendInput runs");

    assert!(
        error.contains("Playback stopped before") && error.contains("is no longer in front"),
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
    exe_path: String,
    process_started_at: String,
    ready_path: PathBuf,
    output_path: PathBuf,
}

#[derive(Clone, Copy)]
struct MousePoint {
    screen_x: i32,
    screen_y: i32,
    hook_x: i32,
    hook_y: i32,
    client_x: i32,
    client_y: i32,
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

        let ready = wait_for_ready(&ready_path, &mut child, Duration::from_secs(8)).unwrap_or_else(
            |error| {
                let _ = child.kill();
                let _ = child.wait();
                panic!("disposable native input target should become ready: {error}");
            },
        );
        let exe_name = test_binary
            .file_name()
            .and_then(|item| item.to_str())
            .unwrap_or("windows_native_input.exe")
            .to_string();
        let (exe_path, process_started_at) = native_test::target_process_identity(ready.process_id)
            .expect("query disposable target process identity");

        focus_harness_window(ready.hwnd, Duration::from_secs(2)).unwrap_or_else(|error| {
            let _ = child.kill();
            let _ = child.wait();
            panic!("disposable native input target should become foreground: {error}");
        });

        Self {
            child,
            hwnd: ready.hwnd,
            process_id: ready.process_id,
            title: ready.title,
            exe_name,
            exe_path,
            process_started_at,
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
            exe_path: self.exe_path.clone(),
            process_started_at: self.process_started_at.clone(),
            title: self.title.clone(),
        };
        profile.playback.initial_delay_ms = 100;
        profile.playback.repeat_delay_ms = 0;
        profile.steps = steps;
        profile
    }

    fn client_point(&self, x_quarter: i32, y_quarter: i32) -> MousePoint {
        let mut rect = RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };

        unsafe {
            assert_ne!(
                GetClientRect(self.hwnd as HWND, &mut rect),
                0,
                "GetClientRect failed: {}",
                std::io::Error::last_os_error()
            );

            let client_width = rect.right - rect.left;
            let client_height = rect.bottom - rect.top;
            let client_x = rect.left + (client_width * x_quarter) / 4;
            let client_y = rect.top + (client_height * y_quarter) / 4;
            let mut screen_point = POINT {
                x: client_x,
                y: client_y,
            };

            assert_ne!(
                ClientToScreen(self.hwnd as HWND, &mut screen_point),
                0,
                "ClientToScreen failed: {}",
                std::io::Error::last_os_error()
            );

            let mut hook_point = screen_point;
            assert_ne!(
                LogicalToPhysicalPointForPerMonitorDPI(self.hwnd as HWND, &mut hook_point),
                0,
                "LogicalToPhysicalPointForPerMonitorDPI failed: {}",
                std::io::Error::last_os_error()
            );

            MousePoint {
                screen_x: screen_point.x,
                screen_y: screen_point.y,
                hook_x: hook_point.x,
                hook_y: hook_point.y,
                client_x,
                client_y,
            }
        }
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

struct NativePlaybackThread {
    cancel: Arc<AtomicBool>,
    join: Option<thread::JoinHandle<Result<(), String>>>,
}

impl NativePlaybackThread {
    fn spawn(
        profile: MacroProfile,
        target_hwnd: isize,
        cancel: Arc<AtomicBool>,
        paused: Arc<AtomicBool>,
    ) -> Self {
        Self::spawn_inner(profile, target_hwnd, cancel, paused, None)
    }

    fn spawn_with_done(
        profile: MacroProfile,
        target_hwnd: isize,
        cancel: Arc<AtomicBool>,
        paused: Arc<AtomicBool>,
    ) -> (Self, mpsc::Receiver<()>) {
        let (done_tx, done_rx) = mpsc::channel();
        (
            Self::spawn_inner(profile, target_hwnd, cancel, paused, Some(done_tx)),
            done_rx,
        )
    }

    fn spawn_inner(
        profile: MacroProfile,
        target_hwnd: isize,
        cancel: Arc<AtomicBool>,
        paused: Arc<AtomicBool>,
        done_tx: Option<mpsc::Sender<()>>,
    ) -> Self {
        let playback_cancel = cancel.clone();
        let join = thread::spawn(move || {
            let result = run_profile_against_target(profile, target_hwnd, playback_cancel, paused);
            if let Some(done_tx) = done_tx {
                let _ = done_tx.send(());
            }
            result
        });

        Self {
            cancel,
            join: Some(join),
        }
    }

    fn cancel(&self) {
        self.cancel.store(true, Ordering::SeqCst);
    }

    fn join(mut self) -> Result<(), String> {
        let join = self
            .join
            .take()
            .expect("native playback thread should be joined once");
        join.join()
            .expect("native playback thread should not panic")
    }
}

impl Drop for NativePlaybackThread {
    fn drop(&mut self) {
        if let Some(join) = self.join.take() {
            self.cancel();
            let _ = join.join();
        }
    }
}

enum NativeHeldInputRelease {
    Key { vk: u16 },
    LeftMouseButton,
}

struct NativeHeldInputCleanup {
    release: Option<NativeHeldInputRelease>,
}

impl NativeHeldInputCleanup {
    fn key(vk: u16) -> Self {
        Self {
            release: Some(NativeHeldInputRelease::Key { vk }),
        }
    }

    fn left_mouse_button() -> Self {
        Self {
            release: Some(NativeHeldInputRelease::LeftMouseButton),
        }
    }

    fn disarm(&mut self) {
        self.release = None;
    }

    fn release_now(&mut self) {
        match self.release.take() {
            Some(NativeHeldInputRelease::Key { vk }) => release_key_best_effort(vk),
            Some(NativeHeldInputRelease::LeftMouseButton) => release_left_mouse_best_effort(),
            None => {}
        }
    }
}

impl Drop for NativeHeldInputCleanup {
    fn drop(&mut self) {
        self.release_now();
    }
}

fn release_key_best_effort(vk: u16) {
    send_keyboard_input_best_effort(vk, true);
}

fn send_alt_focus_unlock() {
    send_keyboard_input_best_effort(0x12, false);
    send_keyboard_input_best_effort(0x12, true);
}

fn send_keyboard_input_best_effort(vk: u16, key_up: bool) {
    let input = INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                wScan: 0,
                dwFlags: if key_up { KEYEVENTF_KEYUP } else { 0 },
                time: 0,
                dwExtraInfo: 0,
            },
        },
    };
    send_input_best_effort(input);
}

fn release_left_mouse_best_effort() {
    let input = INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx: 0,
                dy: 0,
                mouseData: 0,
                dwFlags: MOUSEEVENTF_LEFTUP,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    };
    send_input_best_effort(input);
}

fn send_input_best_effort(input: INPUT) {
    unsafe {
        let _ = SendInput(1, &input, size_of::<INPUT>() as i32);
    }
}

fn require_native_integration() {
    ensure_native_harness_dpi_awareness();
    assert_eq!(
        env::var("AMC_NATIVE_INTEGRATION").ok().as_deref(),
        Some("1"),
        "set AMC_NATIVE_INTEGRATION=1 before running ignored native input harness tests"
    );
}

fn ensure_native_harness_dpi_awareness() {
    DPI_AWARENESS_CONFIGURED.get_or_init(|| unsafe {
        assert_ne!(
            SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2),
            0,
            "SetProcessDpiAwarenessContext failed: {}",
            std::io::Error::last_os_error()
        );
    });
}

fn run_profile_against_target(
    profile: MacroProfile,
    _target_hwnd: isize,
    cancel: Arc<AtomicBool>,
    paused: Arc<AtomicBool>,
) -> Result<(), String> {
    native_test::run_profile(profile, cancel, paused)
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

fn focus_harness_window(hwnd: isize, timeout: Duration) -> Result<(), String> {
    let deadline = Instant::now() + timeout;

    loop {
        let foreground = unsafe { GetForegroundWindow() } as isize;
        if foreground == hwnd {
            return Ok(());
        }

        unsafe {
            ShowWindow(hwnd as HWND, SW_SHOW);
            send_alt_focus_unlock();
            SetForegroundWindow(hwnd as HWND);
        }

        if Instant::now() >= deadline {
            return Err(format!(
                "timed out focusing hwnd {hwnd}; current foreground hwnd is {foreground}"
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

fn output_contains_any_b_input(output: &str) -> bool {
    output_contains_any_key_input(output, 66, 'b')
}

fn output_contains_key_down(output: &str, vk: u32) -> bool {
    output.contains(&format!("hook:down:{vk}")) && output.contains(&format!("target:down:{vk}"))
}

fn output_contains_key_down_and_up(output: &str, vk: u32) -> bool {
    let mut hook_down = false;
    let mut hook_up_after_down = false;
    let mut target_down = false;
    let mut target_up_after_down = false;

    for line in output.lines() {
        if line == format!("hook:down:{vk}") {
            hook_down = true;
        } else if hook_down && line == format!("hook:up:{vk}") {
            hook_up_after_down = true;
        } else if line == format!("target:down:{vk}") {
            target_down = true;
        } else if target_down && line == format!("target:up:{vk}") {
            target_up_after_down = true;
        }
    }

    hook_down && hook_up_after_down && target_down && target_up_after_down
}

fn output_contains_hook_key_down_and_up(output: &str, vk: u32) -> bool {
    let mut hook_down = false;

    for line in output.lines() {
        if line == format!("hook:down:{vk}") {
            hook_down = true;
        } else if hook_down && line == format!("hook:up:{vk}") {
            return true;
        }
    }

    false
}

fn output_contains_complete_mouse_sequence(
    output: &str,
    move_point: MousePoint,
    action_point: MousePoint,
) -> bool {
    output_contains_target_mouse_sequence(output, move_point, action_point)
        && output_contains_hook_mouse_sequence(output, move_point, action_point)
        && output_contains_hook_target_route_sequence(output, move_point, action_point)
}

fn output_contains_hook_mouse_down(output: &str) -> bool {
    output
        .lines()
        .any(|line| line.starts_with("hook:left_down:"))
}

fn output_contains_hook_mouse_down_and_up(output: &str) -> bool {
    let mut saw_down = false;

    for line in output.lines() {
        if !saw_down && line.starts_with("hook:left_down:") {
            saw_down = true;
        } else if saw_down && line.starts_with("hook:left_up:") {
            return true;
        }
    }

    false
}

fn output_contains_hook_target_route_sequence(
    output: &str,
    move_point: MousePoint,
    action_point: MousePoint,
) -> bool {
    let mut stage = 0;
    for line in output.lines() {
        match stage {
            0 if mouse_route_line_matches(
                line,
                "hook_target:mouse_move",
                move_point.hook_x,
                move_point.hook_y,
            ) =>
            {
                stage = 1
            }
            1 if mouse_route_line_matches(
                line,
                "hook_target:wheel",
                action_point.hook_x,
                action_point.hook_y,
            ) =>
            {
                stage = 2
            }
            2 if mouse_route_line_matches(
                line,
                "hook_target:left_down",
                action_point.hook_x,
                action_point.hook_y,
            ) =>
            {
                stage = 3
            }
            3 if mouse_route_line_matches(
                line,
                "hook_target:left_up",
                action_point.hook_x,
                action_point.hook_y,
            ) =>
            {
                return true;
            }
            _ => {}
        }
    }

    false
}

fn output_contains_target_mouse_sequence(
    output: &str,
    move_point: MousePoint,
    action_point: MousePoint,
) -> bool {
    let mut stage = 0;
    for line in output.lines() {
        match stage {
            0 if mouse_point_line_matches(
                line,
                "target:mouse_move",
                move_point.client_x,
                move_point.client_y,
            ) =>
            {
                stage = 1
            }
            1 if mouse_wheel_line_matches(
                line,
                "target:wheel",
                120,
                action_point.screen_x,
                action_point.screen_y,
            ) =>
            {
                stage = 2
            }
            2 if mouse_point_line_matches(
                line,
                "target:left_down",
                action_point.client_x,
                action_point.client_y,
            ) =>
            {
                stage = 3
            }
            3 if mouse_point_line_matches(
                line,
                "target:left_up",
                action_point.client_x,
                action_point.client_y,
            ) =>
            {
                return true;
            }
            _ => {}
        }
    }

    false
}

fn output_contains_hook_mouse_sequence(
    output: &str,
    move_point: MousePoint,
    action_point: MousePoint,
) -> bool {
    let mut stage = 0;
    for line in output.lines() {
        match stage {
            0 if mouse_point_line_matches(
                line,
                "hook:mouse_move",
                move_point.hook_x,
                move_point.hook_y,
            ) =>
            {
                stage = 1
            }
            1 if mouse_wheel_line_matches(
                line,
                "hook:wheel",
                120,
                action_point.hook_x,
                action_point.hook_y,
            ) =>
            {
                stage = 2
            }
            2 if mouse_point_line_matches(
                line,
                "hook:left_down",
                action_point.hook_x,
                action_point.hook_y,
            ) =>
            {
                stage = 3
            }
            3 if mouse_point_line_matches(
                line,
                "hook:left_up",
                action_point.hook_x,
                action_point.hook_y,
            ) =>
            {
                return true;
            }
            _ => {}
        }
    }

    false
}

fn mouse_point_line_matches(line: &str, prefix: &str, expected_x: i32, expected_y: i32) -> bool {
    let Some(values) = line
        .strip_prefix(prefix)
        .and_then(|value| value.strip_prefix(':'))
    else {
        return false;
    };
    let mut parts = values.split(':');
    let Some(x) = parts.next().and_then(|value| value.parse::<i32>().ok()) else {
        return false;
    };
    let Some(y) = parts.next().and_then(|value| value.parse::<i32>().ok()) else {
        return false;
    };

    parts.next().is_none() && mouse_coords_match(x, y, expected_x, expected_y)
}

fn mouse_route_line_matches(line: &str, prefix: &str, expected_x: i32, expected_y: i32) -> bool {
    let Some(values) = line
        .strip_prefix(prefix)
        .and_then(|value| value.strip_prefix(':'))
    else {
        return false;
    };
    let mut parts = values.split(':');
    let Some(window_at_point) = parts.next().and_then(|value| value.parse::<isize>().ok()) else {
        return false;
    };
    let Some(root_at_point) = parts.next().and_then(|value| value.parse::<isize>().ok()) else {
        return false;
    };
    let Some(foreground) = parts.next().and_then(|value| value.parse::<isize>().ok()) else {
        return false;
    };
    let Some(target_window) = parts.next().and_then(|value| value.parse::<isize>().ok()) else {
        return false;
    };
    let Some(x) = parts.next().and_then(|value| value.parse::<i32>().ok()) else {
        return false;
    };
    let Some(y) = parts.next().and_then(|value| value.parse::<i32>().ok()) else {
        return false;
    };

    parts.next().is_none()
        && (window_at_point == target_window || root_at_point == target_window)
        && foreground == target_window
        && mouse_coords_match(x, y, expected_x, expected_y)
}

fn mouse_wheel_line_matches(
    line: &str,
    prefix: &str,
    expected_delta: i32,
    expected_x: i32,
    expected_y: i32,
) -> bool {
    let Some(values) = line
        .strip_prefix(prefix)
        .and_then(|value| value.strip_prefix(':'))
    else {
        return false;
    };
    let mut parts = values.split(':');
    let Some(delta) = parts.next().and_then(|value| value.parse::<i32>().ok()) else {
        return false;
    };
    let Some(x) = parts.next().and_then(|value| value.parse::<i32>().ok()) else {
        return false;
    };
    let Some(y) = parts.next().and_then(|value| value.parse::<i32>().ok()) else {
        return false;
    };

    parts.next().is_none()
        && delta == expected_delta
        && mouse_coords_match(x, y, expected_x, expected_y)
}

fn mouse_coords_match(actual_x: i32, actual_y: i32, expected_x: i32, expected_y: i32) -> bool {
    (actual_x - expected_x).abs() <= MOUSE_COORD_TOLERANCE
        && (actual_y - expected_y).abs() <= MOUSE_COORD_TOLERANCE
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

fn output_contains_any_target_key_input(output: &str, vk: u32, character: char) -> bool {
    output.contains(&format!("target:down:{vk}"))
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
        extended: false,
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
        extended: false,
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
        extended: false,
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
        extended: false,
        label: "B".into(),
    }
}

fn run_input_target_child() {
    ensure_native_harness_dpi_awareness();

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

        let mouse_hook =
            SetWindowsHookExW(WH_MOUSE_LL, Some(target_mouse_hook_proc), null_mut(), 0);
        assert!(
            !mouse_hook.is_null(),
            "SetWindowsHookExW mouse failed: {}",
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
            80,
            80,
            520,
            260,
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
        CHILD_HWND.store(hwnd as isize, Ordering::SeqCst);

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
        UnhookWindowsHookEx(mouse_hook);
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

unsafe extern "system" fn target_mouse_hook_proc(
    code: i32,
    w_param: WPARAM,
    l_param: LPARAM,
) -> LRESULT {
    if code == HC_ACTION as i32 {
        let mouse = *(l_param as *const MSLLHOOKSTRUCT);
        if mouse.flags & LLMHF_INJECTED != 0 {
            match w_param as u32 {
                WM_MOUSEMOVE => {
                    append_mouse_route("mouse_move", mouse.pt);
                    append_output_line(format!("hook:mouse_move:{}:{}", mouse.pt.x, mouse.pt.y))
                }
                WM_LBUTTONDOWN => {
                    append_mouse_route("left_down", mouse.pt);
                    append_output_line(format!("hook:left_down:{}:{}", mouse.pt.x, mouse.pt.y))
                }
                WM_LBUTTONUP => {
                    append_mouse_route("left_up", mouse.pt);
                    append_output_line(format!("hook:left_up:{}:{}", mouse.pt.x, mouse.pt.y))
                }
                WM_MOUSEWHEEL => {
                    append_mouse_route("wheel", mouse.pt);
                    append_output_line(format!(
                        "hook:wheel:{}:{}:{}",
                        high_word_signed(mouse.mouseData),
                        mouse.pt.x,
                        mouse.pt.y
                    ))
                }
                _ => {}
            }
        }
    }

    CallNextHookEx(null_mut(), code, w_param, l_param)
}

fn append_mouse_route(event: &str, point: POINT) {
    let target = CHILD_HWND.load(Ordering::SeqCst);
    if target == 0 {
        return;
    }

    let window_at_point = unsafe { WindowFromPoint(point) } as isize;
    let root_at_point = unsafe { GetAncestor(window_at_point as HWND, GA_ROOT) } as isize;
    let foreground = unsafe { GetForegroundWindow() } as isize;
    append_output_line(format!(
        "hook_target:{event}:{window_at_point}:{root_at_point}:{foreground}:{target}:{}:{}",
        point.x, point.y
    ));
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
        WM_MOUSEMOVE => {
            let (x, y) = point_from_lparam(l_param);
            append_output_line(format!("target:mouse_move:{x}:{y}"));
            DefWindowProcW(hwnd, message, w_param, l_param)
        }
        WM_LBUTTONDOWN => {
            let (x, y) = point_from_lparam(l_param);
            append_output_line(format!("target:left_down:{x}:{y}"));
            DefWindowProcW(hwnd, message, w_param, l_param)
        }
        WM_LBUTTONUP => {
            let (x, y) = point_from_lparam(l_param);
            append_output_line(format!("target:left_up:{x}:{y}"));
            DefWindowProcW(hwnd, message, w_param, l_param)
        }
        WM_MOUSEWHEEL => {
            let (x, y) = point_from_lparam(l_param);
            append_output_line(format!(
                "target:wheel:{}:{x}:{y}",
                high_word_signed(w_param as u32)
            ));
            DefWindowProcW(hwnd, message, w_param, l_param)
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
    append_output_line(format!("target:unit:{value}"));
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

fn point_from_lparam(l_param: LPARAM) -> (i32, i32) {
    let value = l_param as u32;
    (
        (value & 0xffff) as i16 as i32,
        ((value >> 16) & 0xffff) as i16 as i32,
    )
}

fn high_word_signed(value: u32) -> i32 {
    ((value >> 16) as i16) as i32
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
