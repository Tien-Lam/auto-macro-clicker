use crate::{
    harness::{record, Button, Input},
    now_ms, Rect, BAR_SIZE, GRIP_WIDTH, STOP_RGB, STOP_WIDTH,
};
use serde_json::json;
use std::{
    fs::File,
    io::Write,
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicIsize, Ordering},
        mpsc, Mutex,
    },
    thread,
    time::Duration,
};
use windows::{
    core::{w, BOOL, PWSTR},
    Win32::{
        Foundation::*,
        Graphics::{Direct3D::*, Direct3D11::*, Dxgi::Common::*, Dxgi::*, Gdi::*},
        System::{LibraryLoader::GetModuleHandleW, Threading::*},
        UI::{
            HiDpi::*, Input::KeyboardAndMouse::*, Input::Pointer::*, Shell::*,
            WindowsAndMessaging::*,
        },
    },
};

/// `topmost` is a full-screen target that is itself always on top. The two
/// exclusive modes ask Direct3D for exclusive full screen, first as Windows
/// normally grants it and then with "full-screen optimizations" turned off.
pub const MODES: &[&str] = &[
    "normal",
    "fullscreen",
    "topmost",
    "exclusive",
    "exclusive-legacy",
];

/// Where on the grip the bar is being held.
static GRABBED: Mutex<Option<(i32, i32)>> = Mutex::new(None);
static BAR: AtomicIsize = AtomicIsize::new(0);

fn hwnd(value: isize) -> HWND {
    HWND(value as *mut _)
}
fn bar() -> HWND {
    hwnd(BAR.load(Ordering::SeqCst))
}

fn place_bar(window: HWND) {
    unsafe {
        let scale = GetDpiForWindow(window).max(96) as i32;
        let (width, height) = (BAR_SIZE.0 * scale / 96, BAR_SIZE.1 * scale / 96);
        let x = (GetSystemMetrics(SM_CXSCREEN) - width) / 2;
        let _ = SetWindowPos(
            window,
            Some(HWND_TOPMOST),
            x,
            60 * scale / 96,
            width,
            height,
            SWP_NOACTIVATE,
        );
    }
}

pub fn adopt_webview_bar(window: &tauri::WebviewWindow) -> Result<(), Box<dyn std::error::Error>> {
    let handle = window.hwnd()?.0 as isize;
    BAR.store(handle, Ordering::SeqCst);
    place_bar(hwnd(handle));
    Ok(())
}

pub fn create_native_bar() -> Result<(), Box<dyn std::error::Error>> {
    let (sender, receiver) = mpsc::channel();
    // Its own thread, so it answers even while the app's window is busy.
    thread::spawn(move || unsafe {
        let class = w!("AmcStopBarPrototype");
        let instance = GetModuleHandleW(None).unwrap_or_default();
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(bar_proc),
            hInstance: instance.into(),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            lpszClassName: class,
            style: CS_HREDRAW | CS_VREDRAW,
            ..Default::default()
        });
        let window = CreateWindowExW(
            WS_EX_NOACTIVATE | WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            class,
            w!("Stop bar"),
            WS_POPUP,
            0,
            0,
            BAR_SIZE.0,
            BAR_SIZE.1,
            None,
            None,
            Some(instance.into()),
            None,
        );
        match window {
            Ok(window) => {
                BAR.store(window.0 as isize, Ordering::SeqCst);
                place_bar(window);
                let _ = sender.send(Ok(()));
                pump();
            }
            Err(error) => {
                let _ = sender.send(Err(error.to_string()));
            }
        }
    });
    receiver.recv()??;
    Ok(())
}

unsafe fn pump() {
    let mut message = MSG::default();
    while GetMessageW(&mut message, None, 0, 0).0 > 0 {
        let _ = TranslateMessage(&message);
        DispatchMessageW(&message);
    }
}

fn point_of(l: LPARAM) -> (i32, i32) {
    (l.0 as i16 as i32, (l.0 >> 16) as i16 as i32)
}

unsafe extern "system" fn bar_proc(window: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let mut area = RECT::default();
    let _ = GetClientRect(window, &mut area);
    let logical = |x: i32| x * BAR_SIZE.0 / area.right.max(1);
    match message {
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        // The bar moves itself. Letting Windows move it as if by a title bar
        // (HTCAPTION) brings the bar's app to the front.
        WM_LBUTTONDOWN => {
            let (x, y) = point_of(l);
            if logical(x) < GRIP_WIDTH {
                *GRABBED.lock().unwrap() = Some((x, y));
                SetCapture(window);
            } else if logical(x) >= BAR_SIZE.0 - STOP_WIDTH {
                SetCapture(window);
            }
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let grabbed = *GRABBED.lock().unwrap();
            if let Some((x, y)) = grabbed {
                let (at_x, at_y) = pointer();
                let _ = SetWindowPos(
                    window,
                    None,
                    at_x - x,
                    at_y - y,
                    0,
                    0,
                    SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
                );
            }
            LRESULT(0)
        }
        WM_CAPTURECHANGED => {
            *GRABBED.lock().unwrap() = None;
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            if GetCapture() == window {
                let moving = GRABBED.lock().unwrap().is_some();
                let _ = ReleaseCapture();
                let (x, y) = point_of(l);
                let inside = x < area.right && y >= 0 && y < area.bottom;
                if !moving && inside && logical(x) >= BAR_SIZE.0 - STOP_WIDTH {
                    crate::count_stop();
                }
            }
            LRESULT(0)
        }
        WM_PAINT => {
            let mut paint = PAINTSTRUCT::default();
            let dc = BeginPaint(window, &mut paint);
            let rgb =
                |(r, g, b): (u8, u8, u8)| COLORREF(r as u32 | (g as u32) << 8 | (b as u32) << 16);
            let back = CreateSolidBrush(rgb((0x1f, 0x24, 0x30)));
            FillRect(dc, &area, back);
            let _ = DeleteObject(back.into());
            let mut stop = area;
            stop.left = area.right * (BAR_SIZE.0 - STOP_WIDTH) / BAR_SIZE.0;
            let red = CreateSolidBrush(rgb(STOP_RGB));
            FillRect(dc, &stop, red);
            let _ = DeleteObject(red.into());
            SetBkMode(dc, TRANSPARENT);
            SetTextColor(dc, rgb((255, 255, 255)));
            let centered = DT_CENTER | DT_VCENTER | DT_SINGLELINE;
            DrawTextW(
                dc,
                &mut "Stop".encode_utf16().collect::<Vec<_>>(),
                &mut stop,
                centered,
            );
            let mut label = area;
            label.right = stop.left;
            DrawTextW(
                dc,
                &mut "::  Macro running".encode_utf16().collect::<Vec<_>>(),
                &mut label,
                centered,
            );
            let _ = EndPaint(window, &paint);
            LRESULT(0)
        }
        _ => DefWindowProcW(window, message, w, l),
    }
}

pub fn show_bar(_app: &tauri::AppHandle) {
    unsafe {
        let _ = SetWindowPos(
            bar(),
            Some(HWND_TOPMOST),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
        );
    }
}

pub fn hide_bar(_app: &tauri::AppHandle) {
    unsafe {
        let _ = SetWindowPos(
            bar(),
            None,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_HIDEWINDOW,
        );
    }
}

fn rect_of(window: HWND) -> Option<Rect> {
    let mut rect = RECT::default();
    unsafe { GetWindowRect(window, &mut rect) }.ok()?;
    Some(Rect {
        x: rect.left,
        y: rect.top,
        width: rect.right - rect.left,
        height: rect.bottom - rect.top,
    })
}

pub fn bar_rect() -> Option<Rect> {
    rect_of(bar())
}

/// The same question the app asks before a mouse step.
fn root_at((x, y): (i32, i32)) -> HWND {
    unsafe { GetAncestor(WindowFromPoint(POINT { x, y }), GA_ROOT) }
}

pub fn bar_at(point: (i32, i32)) -> bool {
    root_at(point) == bar()
}

fn process_of(window: HWND) -> u32 {
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(window, Some(&mut pid)) };
    pid
}

pub fn process_at(point: (i32, i32)) -> Option<u32> {
    Some(process_of(root_at(point))).filter(|pid| *pid != 0)
}

fn name_of(window: HWND) -> String {
    let mut title = [0u16; 200];
    let length = unsafe { GetWindowTextW(window, &mut title) } as usize;
    let title = String::from_utf16_lossy(&title[..length]);
    let program = unsafe {
        OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, process_of(window))
            .ok()
            .and_then(|process| {
                let mut path = [0u16; 500];
                let mut size = path.len() as u32;
                let named = QueryFullProcessImageNameW(
                    process,
                    PROCESS_NAME_WIN32,
                    PWSTR(path.as_mut_ptr()),
                    &mut size,
                );
                let _ = CloseHandle(process);
                named.ok()?;
                let path = String::from_utf16_lossy(&path[..size as usize]);
                path.rsplit('\\').next().map(str::to_string)
            })
            .unwrap_or_default()
    };
    format!("{title} ({program})")
}

pub fn describe_at(point: (i32, i32)) -> String {
    name_of(root_at(point))
}

pub fn front_process() -> Option<u32> {
    Some(process_of(unsafe { GetForegroundWindow() })).filter(|pid| *pid != 0)
}

pub fn front_name() -> String {
    name_of(unsafe { GetForegroundWindow() })
}

pub fn target_rect(pid: u32) -> Option<Rect> {
    struct Search(u32, Option<Rect>);
    unsafe extern "system" fn each(window: HWND, l: LPARAM) -> BOOL {
        let search = &mut *(l.0 as *mut Search);
        if process_of(window) == search.0 && IsWindowVisible(window).as_bool() {
            if let Some(rect) = rect_of(window).filter(|rect| rect.width > 300) {
                search.1 = Some(rect);
                return FALSE;
            }
        }
        TRUE
    }
    let mut search = Search(pid, None);
    unsafe {
        let _ = EnumWindows(Some(each), LPARAM(&mut search as *mut Search as isize));
    }
    search.1
}

pub fn pointer() -> (i32, i32) {
    let mut point = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut point);
    }
    (point.x, point.y)
}

pub fn send(input: Input, x: i32, y: i32) {
    unsafe {
        // Moves go through SendInput, because the recorder's hook never hears
        // about SetCursorPos.
        let (mut dx, mut dy) = (0, 0);
        if input == Input::Move {
            let part = |at: i32, size: i32| (at * 65535 + (size - 1) / 2) / (size - 1).max(1);
            dx = part(x, GetSystemMetrics(SM_CXSCREEN));
            dy = part(y, GetSystemMetrics(SM_CYSCREEN));
        } else {
            let _ = SetCursorPos(x, y);
        }
        let (flags, data) = match input {
            Input::Move => (MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE, 0),
            Input::Down(Button::Left) => (MOUSEEVENTF_LEFTDOWN, 0),
            Input::Up(Button::Left) => (MOUSEEVENTF_LEFTUP, 0),
            Input::Down(Button::Right) => (MOUSEEVENTF_RIGHTDOWN, 0),
            Input::Up(Button::Right) => (MOUSEEVENTF_RIGHTUP, 0),
            Input::Wheel => (MOUSEEVENTF_WHEEL, 120),
        };
        SendInput(
            &[INPUT {
                r#type: INPUT_MOUSE,
                Anonymous: INPUT_0 {
                    mi: MOUSEINPUT {
                        dx,
                        dy,
                        dwFlags: flags,
                        mouseData: data,
                        ..Default::default()
                    },
                },
            }],
            size_of::<INPUT>() as i32,
        );
    }
}

/// Presses and releases A.
pub fn type_key() {
    let key = |flags| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VK_A,
                wScan: 0x1e,
                dwFlags: flags,
                ..Default::default()
            },
        },
    };
    unsafe {
        SendInput(
            &[key(KEYBD_EVENT_FLAGS(0)), key(KEYEVENTF_KEYUP)],
            size_of::<INPUT>() as i32,
        );
    }
}

/// A finger tap. `None` when this PC cannot simulate one.
pub fn touch((x, y): (i32, i32)) -> Option<Result<(), String>> {
    static READY: Mutex<Option<bool>> = Mutex::new(None);
    // Wine ends the program when touch input is asked for.
    if std::env::var_os("AMC_STOP_BAR_REHEARSAL").is_some() {
        return None;
    }
    unsafe {
        let ready = *READY
            .lock()
            .unwrap()
            .get_or_insert_with(|| InitializeTouchInjection(1, TOUCH_FEEDBACK_DEFAULT).is_ok());
        if !ready {
            return None;
        }
        let contact = |flags| POINTER_TOUCH_INFO {
            pointerInfo: POINTER_INFO {
                pointerType: PT_TOUCH,
                pointerId: 0,
                pointerFlags: flags,
                ptPixelLocation: POINT { x, y },
                ..Default::default()
            },
            touchMask: TOUCH_MASK_CONTACTAREA,
            rcContact: RECT {
                left: x - 2,
                top: y - 2,
                right: x + 2,
                bottom: y + 2,
            },
            ..Default::default()
        };
        let down = InjectTouchInput(&[contact(
            POINTER_FLAG_DOWN | POINTER_FLAG_INRANGE | POINTER_FLAG_INCONTACT,
        )]);
        thread::sleep(Duration::from_millis(60));
        let up = InjectTouchInput(&[contact(POINTER_FLAG_UP)]);
        Some(down.and(up).map_err(|error| error.to_string()))
    }
}

/// How many pixels of the Stop button's color are on screen where the bar is.
/// Saves a picture of the area as well.
pub fn screenshot(area: Rect, path: &Path) -> Option<usize> {
    let (width, height) = (area.width + 80, area.height + 80);
    let mut pixels = vec![0u8; (width * height * 4) as usize];
    unsafe {
        let screen = GetDC(None);
        let memory = CreateCompatibleDC(Some(screen));
        let bitmap = CreateCompatibleBitmap(screen, width, height);
        let old = SelectObject(memory, bitmap.into());
        let copied = BitBlt(
            memory,
            0,
            0,
            width,
            height,
            Some(screen),
            area.x - 40,
            area.y - 40,
            SRCCOPY,
        );
        SelectObject(memory, old);
        let mut info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: -height,
                biPlanes: 1,
                biBitCount: 32,
                ..Default::default()
            },
            ..Default::default()
        };
        GetDIBits(
            memory,
            bitmap,
            0,
            height as u32,
            Some(pixels.as_mut_ptr().cast()),
            &mut info,
            DIB_RGB_COLORS,
        );
        let _ = DeleteObject(bitmap.into());
        let _ = DeleteDC(memory);
        ReleaseDC(None, screen);
        copied.ok()?;
    }
    for pixel in pixels.chunks_exact_mut(4) {
        pixel.swap(0, 2);
        pixel[3] = 255;
    }
    if let Ok(file) = File::create(path) {
        let mut encoder = png::Encoder::new(file, width as u32, height as u32);
        encoder.set_color(png::ColorType::Rgba);
        if let Ok(mut writer) = encoder.write_header() {
            let _ = writer.write_image_data(&pixels);
        }
    }
    let near = |value: u8, wanted: u8| value.abs_diff(wanted) < 12;
    Some(
        pixels
            .chunks_exact(4)
            .filter(|p| near(p[0], STOP_RGB.0) && near(p[1], STOP_RGB.1) && near(p[2], STOP_RGB.2))
            .count(),
    )
}

/// What Windows says about full-screen programs; the app could use the same
/// answer to warn that the bar can't be seen.
pub fn display_state() -> String {
    match unsafe { SHQueryUserNotificationState() } {
        Ok(QUNS_RUNNING_D3D_FULL_SCREEN) => "exclusive full screen".into(),
        Ok(QUNS_BUSY) => "full-screen window".into(),
        Ok(QUNS_ACCEPTS_NOTIFICATIONS) => "normal desktop".into(),
        Ok(other) => format!("notification state {}", other.0),
        Err(error) => error.to_string(),
    }
}

pub fn system_facts() -> serde_json::Value {
    unsafe {
        json!({
            "screen": [GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)],
            "dpi": GetDpiForSystem(),
            "touchPoints": GetSystemMetrics(SM_MAXIMUMTOUCHES),
        })
    }
}

pub fn start_recorder() -> Result<(), String> {
    let (sender, receiver) = mpsc::channel();
    thread::spawn(move || unsafe {
        let hook = SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_hook), None, 0);
        let failed = hook.as_ref().err().map(|error| error.to_string());
        let _ = sender.send(failed.map_or(Ok(()), Err));
        if hook.is_ok() {
            pump();
        }
    });
    receiver.recv().map_err(|error| error.to_string())?
}

unsafe extern "system" fn mouse_hook(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        let mouse = &*(l.0 as *const MSLLHOOKSTRUCT);
        let input = match w.0 as u32 {
            WM_MOUSEMOVE => Some(Input::Move),
            WM_LBUTTONDOWN => Some(Input::Down(Button::Left)),
            WM_LBUTTONUP => Some(Input::Up(Button::Left)),
            WM_RBUTTONDOWN => Some(Input::Down(Button::Right)),
            WM_RBUTTONUP => Some(Input::Up(Button::Right)),
            WM_MOUSEWHEEL => Some(Input::Wheel),
            _ => None,
        };
        if let Some(input) = input {
            let point = (mouse.pt.x, mouse.pt.y);
            record(input, point.0, point.1, bar_at(point));
        }
    }
    CallNextHookEx(None, code, w, l)
}

pub fn prepare_target(command: &mut std::process::Command, mode: &str) {
    if mode == "exclusive-legacy" {
        // Same as "Disable full-screen optimizations", for this process only.
        command.env("__COMPAT_LAYER", "DISABLEDXMAXIMIZEDWINDOWEDMODE");
    }
    command.creation_flags(CREATE_NO_WINDOW.0);
}

static LOG: Mutex<Option<File>> = Mutex::new(None);
static EXCLUSIVE: AtomicBool = AtomicBool::new(false);

fn log(event: &str) {
    if let Some(file) = LOG.lock().unwrap().as_mut() {
        let _ = writeln!(file, "{}", json!({ "ms": now_ms(), "event": event }));
    }
}

unsafe extern "system" fn target_proc(window: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match message {
        WM_ACTIVATE => log(if w.0 & 0xffff == 0 {
            "focusLost"
        } else {
            "focusGained"
        }),
        WM_KILLFOCUS => log("focusLost"),
        WM_KEYDOWN => log("keyDown"),
        WM_LBUTTONDOWN | WM_RBUTTONDOWN => log("mouseDown"),
        WM_LBUTTONUP | WM_RBUTTONUP => log("mouseUp"),
        WM_DESTROY => PostQuitMessage(0),
        _ => {}
    }
    DefWindowProcW(window, message, w, l)
}

pub fn run_target(mode: &str, log_path: PathBuf) {
    *LOG.lock().unwrap() = File::create(log_path).ok();
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let instance = GetModuleHandleW(None).unwrap_or_default();
        let class = w!("AmcStopBarTarget");
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(target_proc),
            hInstance: instance.into(),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            hbrBackground: CreateSolidBrush(COLORREF(0x00a0_c8a0)),
            lpszClassName: class,
            ..Default::default()
        });
        let (width, height) = (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN));
        let full = mode != "normal";
        let window = CreateWindowExW(
            if mode == "topmost" {
                WS_EX_TOPMOST
            } else {
                WINDOW_EX_STYLE(0)
            },
            class,
            w!("Stop bar test target"),
            WS_VISIBLE | if full { WS_POPUP } else { WS_OVERLAPPEDWINDOW },
            if full { 0 } else { width / 8 },
            if full { 0 } else { 0 },
            if full { width } else { width * 3 / 4 },
            if full { height } else { height * 3 / 4 },
            None,
            None,
            Some(instance.into()),
            None,
        )
        .expect("target window");
        let _ = SetForegroundWindow(window);
        if mode.starts_with("exclusive") {
            if let Err(error) = run_exclusive(window, width as u32, height as u32) {
                log(&format!("exclusive failed: {error}"));
            }
        } else {
            log("ready");
            pump();
        }
    }
}

unsafe fn run_exclusive(window: HWND, width: u32, height: u32) -> windows::core::Result<()> {
    let description = DXGI_SWAP_CHAIN_DESC {
        BufferDesc: DXGI_MODE_DESC {
            Width: width,
            Height: height,
            Format: DXGI_FORMAT_R8G8B8A8_UNORM,
            ..Default::default()
        },
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
        BufferCount: 2,
        OutputWindow: window,
        Windowed: TRUE,
        SwapEffect: DXGI_SWAP_EFFECT_DISCARD,
        Flags: DXGI_SWAP_CHAIN_FLAG_ALLOW_MODE_SWITCH.0 as u32,
    };
    let (mut chain, mut device, mut context) = (None, None, None);
    D3D11CreateDeviceAndSwapChain(
        None,
        D3D_DRIVER_TYPE_HARDWARE,
        HMODULE::default(),
        D3D11_CREATE_DEVICE_FLAG(0),
        None,
        D3D11_SDK_VERSION,
        Some(&description),
        Some(&mut chain),
        Some(&mut device),
        None,
        Some(&mut context),
    )?;
    let (chain, device, context): (IDXGISwapChain, ID3D11Device, ID3D11DeviceContext) =
        (chain.unwrap(), device.unwrap(), context.unwrap());
    let mut frames = 0u32;
    let mut entered = chain.SetFullscreenState(true, None).is_ok();
    if !entered {
        log("exclusive refused");
    }
    let mut resized = false;
    loop {
        let mut message = MSG::default();
        while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
            if message.message == WM_QUIT {
                let _ = chain.SetFullscreenState(false, None);
                return Ok(());
            }
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }
        if !resized {
            resized = true;
            chain.ResizeBuffers(
                0,
                0,
                0,
                DXGI_FORMAT_UNKNOWN,
                DXGI_SWAP_CHAIN_FLAG_ALLOW_MODE_SWITCH,
            )?;
        }
        let mut full = BOOL(0);
        chain.GetFullscreenState(Some(&mut full), None)?;
        if full.as_bool() != EXCLUSIVE.swap(full.as_bool(), Ordering::SeqCst) {
            log(if full.as_bool() {
                "exclusiveEntered"
            } else {
                "exclusiveLeft"
            });
            entered = full.as_bool();
            resized = false;
        }
        // Windows can refuse until the window is in front, so ask again.
        if !entered && frames % 60 == 59 && GetForegroundWindow() == window {
            let _ = chain.SetFullscreenState(true, None);
        }
        let buffer: ID3D11Texture2D = chain.GetBuffer(0)?;
        let mut view = None;
        device.CreateRenderTargetView(&buffer, None, Some(&mut view))?;
        if let Some(view) = view {
            // A slow color change shows whether the picture is still live.
            let blue = (frames % 240) as f32 / 240.0;
            context.ClearRenderTargetView(&view, &[0.2, 0.5, blue, 1.0]);
        }
        let _ = chain.Present(1, DXGI_PRESENT(0));
        frames += 1;
        if frames == 90 {
            log(if entered {
                "exclusive ready"
            } else {
                "windowed ready"
            });
            log("ready");
        }
    }
}
