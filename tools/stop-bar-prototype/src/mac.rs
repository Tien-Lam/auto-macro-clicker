use crate::{
    harness::{record, Button, Input},
    now_ms, Rect, BAR_SIZE, GRIP_WIDTH, STOP_RGB, STOP_WIDTH,
};
use block2::RcBlock;
use objc2::{
    define_class, msg_send, rc::Retained, runtime::AnyObject, sel, ClassType, MainThreadMarker,
    MainThreadOnly,
};
use objc2_app_kit::*;
use objc2_application_services::AXIsProcessTrusted;
use objc2_core_foundation::{kCFRunLoopCommonModes, CFMachPort, CFRetained, CFRunLoop, CGPoint};
use objc2_core_graphics::*;
use objc2_foundation::{
    NSArray, NSDictionary, NSNotification, NSNotificationCenter, NSNotificationName, NSNumber,
    NSPoint, NSRect, NSSize, NSString,
};
use serde_json::json;
use std::{
    ffi::c_void,
    fs::File,
    io::Write,
    path::{Path, PathBuf},
    process::Command,
    ptr::NonNull,
    sync::{
        atomic::{AtomicBool, AtomicIsize, AtomicUsize, Ordering},
        mpsc, Mutex,
    },
    thread,
};

/// `fullscreen` gives the target its own Space, as the green button does.
/// `captured` takes the whole display, as some older games do.
pub const MODES: &[&str] = &["normal", "fullscreen", "captured"];

/// Above full-screen Spaces, menus and the Dock.
const BAR_LEVEL: NSWindowLevel = NSScreenSaverWindowLevel;

static BAR: AtomicUsize = AtomicUsize::new(0);
static BAR_NUMBER: AtomicIsize = AtomicIsize::new(0);
static LEFT_DOWN: AtomicBool = AtomicBool::new(false);

define_class!(
    #[unsafe(super(NSPanel))]
    #[thread_kind = MainThreadOnly]
    #[name = "AMCStopBarPanel"]
    struct BarPanel;

    impl BarPanel {
        #[unsafe(method(canBecomeKeyWindow))]
        fn can_become_key(&self) -> bool {
            false
        }
        #[unsafe(method(canBecomeMainWindow))]
        fn can_become_main(&self) -> bool {
            false
        }
    }
);

define_class!(
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[name = "AMCStopBarView"]
    struct BarView;

    impl BarView {
        #[unsafe(method(acceptsFirstMouse:))]
        fn accepts_first_mouse(&self, _event: Option<&NSEvent>) -> bool {
            true
        }
        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, event: &NSEvent) {
            if event.locationInWindow().x < GRIP_WIDTH.into() {
                if let Some(window) = self.window() {
                    window.performWindowDragWithEvent(event);
                }
            }
        }
        #[unsafe(method(mouseUp:))]
        fn mouse_up(&self, event: &NSEvent) {
            let point = event.locationInWindow();
            let inside = point.y >= 0.0 && point.y < BAR_SIZE.1.into();
            if inside && point.x >= (BAR_SIZE.0 - STOP_WIDTH).into() && point.x < BAR_SIZE.0.into() {
                crate::count_stop();
            }
        }
        #[unsafe(method(drawRect:))]
        fn draw(&self, _dirty: NSRect) {
            let fill = |(r, g, b): (u8, u8, u8), x: i32, width: i32| {
                let part = |value: u8| f64::from(value) / 255.0;
                NSColor::colorWithSRGBRed_green_blue_alpha(part(r), part(g), part(b), 1.0).setFill();
                NSRectFill(rect(x.into(), 0.0, width.into(), BAR_SIZE.1.into()));
            };
            fill((0x1f, 0x24, 0x30), 0, BAR_SIZE.0);
            fill(STOP_RGB, BAR_SIZE.0 - STOP_WIDTH, STOP_WIDTH);
        }
    }
);

fn rect(x: f64, y: f64, width: f64, height: f64) -> NSRect {
    NSRect::new(NSPoint::new(x, y), NSSize::new(width, height))
}

fn main_screen_height() -> f64 {
    CGDisplayBounds(CGMainDisplayID()).size.height
}

/// Everything that makes the window float without taking focus.
fn configure(panel: &NSPanel) {
    let screen = CGDisplayBounds(CGMainDisplayID()).size;
    panel.setStyleMask(NSWindowStyleMask::Borderless | NSWindowStyleMask::NonactivatingPanel);
    panel.setFloatingPanel(true);
    panel.setHidesOnDeactivate(false);
    panel.setLevel(BAR_LEVEL);
    panel.setCollectionBehavior(
        NSWindowCollectionBehavior::CanJoinAllSpaces
            | NSWindowCollectionBehavior::FullScreenAuxiliary
            | NSWindowCollectionBehavior::Stationary
            | NSWindowCollectionBehavior::IgnoresCycle,
    );
    let (width, height) = (f64::from(BAR_SIZE.0), f64::from(BAR_SIZE.1));
    panel.setFrame_display(
        rect(
            (screen.width - width) / 2.0,
            screen.height - 60.0 - height,
            width,
            height,
        ),
        true,
    );
    BAR.store(panel as *const NSPanel as usize, Ordering::SeqCst);
    BAR_NUMBER.store(panel.windowNumber(), Ordering::SeqCst);
}

/// Turns the Tauri window into a panel, as the tauri-nspanel plugin does.
pub fn adopt_webview_bar(window: &tauri::WebviewWindow) -> Result<(), Box<dyn std::error::Error>> {
    let raw = window.ns_window()?.cast::<AnyObject>();
    // SAFETY: Tauri keeps the window alive for the whole run, and BarPanel adds
    // no storage of its own to NSPanel.
    unsafe {
        AnyObject::set_class(&*raw, BarPanel::class());
        configure(&*raw.cast::<NSPanel>());
    }
    Ok(())
}

pub fn create_native_bar() -> Result<(), Box<dyn std::error::Error>> {
    let mtm = MainThreadMarker::new().ok_or("the bar needs the main thread")?;
    let size = rect(0.0, 0.0, BAR_SIZE.0.into(), BAR_SIZE.1.into());
    let panel: Retained<BarPanel> = unsafe {
        msg_send![
            BarPanel::alloc(mtm),
            initWithContentRect: size,
            styleMask: NSWindowStyleMask::Borderless | NSWindowStyleMask::NonactivatingPanel,
            backing: NSBackingStoreType::Buffered,
            defer: false,
        ]
    };
    unsafe { panel.setReleasedWhenClosed(false) };
    let view: Retained<BarView> = unsafe { msg_send![BarView::alloc(mtm), initWithFrame: size] };
    panel.setContentView(Some(&view));
    configure(&panel);
    // The bar lives as long as the program.
    std::mem::forget(panel);
    Ok(())
}

fn with_bar(app: &tauri::AppHandle, action: fn(&NSPanel)) {
    let (sender, receiver) = mpsc::channel();
    let _ = app.run_on_main_thread(move || {
        // SAFETY: the bar is never freed, and this is the main thread.
        action(unsafe { &*(BAR.load(Ordering::SeqCst) as *const NSPanel) });
        let _ = sender.send(());
    });
    let _ = receiver.recv();
}

pub fn show_bar(app: &tauri::AppHandle) {
    with_bar(app, |bar| {
        bar.orderFrontRegardless();
        BAR_NUMBER.store(bar.windowNumber(), Ordering::SeqCst);
    });
}

pub fn hide_bar(app: &tauri::AppHandle) {
    with_bar(app, |bar| bar.orderOut(None));
}

struct Listed {
    number: isize,
    pid: i32,
    rect: Rect,
    layer: i32,
    owner: String,
}

/// On-screen windows from front to back, the list the app uses as well.
fn listed() -> Vec<Listed> {
    let options =
        CGWindowListOption::OptionOnScreenOnly | CGWindowListOption::ExcludeDesktopElements;
    let Some(list) = CGWindowListCopyWindowInfo(options, 0) else {
        return Vec::new();
    };
    // SAFETY: CFArray and CFDictionary are toll-free bridged, and every key that
    // is read below is checked for its type.
    let list = unsafe {
        &*(CFRetained::as_ptr(&list).as_ptr() as *const NSArray<NSDictionary<NSString, AnyObject>>)
    };
    let number = |entry: &NSDictionary<NSString, AnyObject>, key: &str| {
        entry
            .objectForKey(&NSString::from_str(key))
            .and_then(|value| value.downcast::<NSNumber>().ok())
            .map(|value| value.as_f64())
    };
    list.iter()
        .filter_map(|entry| {
            let bounds = entry
                .objectForKey(&NSString::from_str("kCGWindowBounds"))?
                .downcast::<NSDictionary>()
                .ok()?;
            // SAFETY: the bounds dictionary has text keys.
            let bounds = unsafe {
                &*(Retained::as_ptr(&bounds) as *const NSDictionary<NSString, AnyObject>)
            };
            Some(Listed {
                number: number(&entry, "kCGWindowNumber")? as isize,
                pid: number(&entry, "kCGWindowOwnerPID")? as i32,
                layer: number(&entry, "kCGWindowLayer")? as i32,
                rect: Rect {
                    x: number(bounds, "X")? as i32,
                    y: number(bounds, "Y")? as i32,
                    width: number(bounds, "Width")? as i32,
                    height: number(bounds, "Height")? as i32,
                },
                owner: entry
                    .objectForKey(&NSString::from_str("kCGWindowOwnerName"))
                    .and_then(|value| value.downcast::<NSString>().ok())
                    .map(|value| value.to_string())
                    .unwrap_or_default(),
            })
        })
        .collect()
}

fn top_at(point: (i32, i32)) -> Option<Listed> {
    listed()
        .into_iter()
        .find(|window| window.rect.contains(point))
}

pub fn bar_rect() -> Option<Rect> {
    let number = BAR_NUMBER.load(Ordering::SeqCst);
    listed()
        .into_iter()
        .find(|window| window.number == number)
        .map(|window| window.rect)
}

pub fn bar_at(point: (i32, i32)) -> bool {
    top_at(point).is_some_and(|top| top.number == BAR_NUMBER.load(Ordering::SeqCst))
}

pub fn process_at(point: (i32, i32)) -> Option<u32> {
    top_at(point).map(|top| top.pid as u32)
}

pub fn describe_at(point: (i32, i32)) -> String {
    top_at(point).map_or("nothing".into(), |top| {
        format!("{} window {} on layer {}", top.owner, top.number, top.layer)
    })
}

pub fn front_process() -> Option<u32> {
    NSWorkspace::sharedWorkspace()
        .frontmostApplication()
        .map(|app| app.processIdentifier() as u32)
}

pub fn front_name() -> String {
    NSWorkspace::sharedWorkspace()
        .frontmostApplication()
        .and_then(|app| app.localizedName())
        .map_or("nothing".into(), |name| name.to_string())
}

pub fn target_rect(pid: u32) -> Option<Rect> {
    listed()
        .into_iter()
        .find(|window| window.pid as u32 == pid && window.rect.width > 300)
        .map(|window| window.rect)
}

pub fn pointer() -> (i32, i32) {
    let point = CGEvent::location(CGEvent::new(None).as_deref());
    (point.x as i32, point.y as i32)
}

pub fn send(input: Input, x: i32, y: i32) {
    let point = CGPoint::new(x.into(), y.into());
    let (kind, button) = match input {
        Input::Wheel => {
            let event = CGEvent::new_scroll_wheel_event2(None, CGScrollEventUnit::Line, 1, 1, 0, 0);
            CGEvent::post(CGEventTapLocation::HIDEventTap, event.as_deref());
            return;
        }
        Input::Move if LEFT_DOWN.load(Ordering::SeqCst) => {
            (CGEventType::LeftMouseDragged, CGMouseButton::Left)
        }
        Input::Move => (CGEventType::MouseMoved, CGMouseButton::Left),
        Input::Down(Button::Left) => {
            LEFT_DOWN.store(true, Ordering::SeqCst);
            (CGEventType::LeftMouseDown, CGMouseButton::Left)
        }
        Input::Up(Button::Left) => {
            LEFT_DOWN.store(false, Ordering::SeqCst);
            (CGEventType::LeftMouseUp, CGMouseButton::Left)
        }
        Input::Down(Button::Right) => (CGEventType::RightMouseDown, CGMouseButton::Right),
        Input::Up(Button::Right) => (CGEventType::RightMouseUp, CGMouseButton::Right),
    };
    let event = CGEvent::new_mouse_event(None, kind, point, button);
    CGEvent::post(CGEventTapLocation::HIDEventTap, event.as_deref());
}

/// Presses and releases A.
pub fn type_key() {
    for down in [true, false] {
        let event = CGEvent::new_keyboard_event(None, 0, down);
        CGEvent::post(CGEventTapLocation::HIDEventTap, event.as_deref());
    }
}

pub fn touch(_point: (i32, i32)) -> Option<Result<(), String>> {
    None
}

/// `None` without Screen Recording permission.
pub fn screenshot(area: Rect, path: &Path) -> Option<usize> {
    if !CGPreflightScreenCaptureAccess() {
        return None;
    }
    let region = format!(
        "{},{},{},{}",
        area.x - 40,
        area.y - 40,
        area.width + 80,
        area.height + 80
    );
    Command::new("/usr/sbin/screencapture")
        .args(["-x", "-R", &region])
        .arg(path)
        .status()
        .ok()?;
    let mut decoder = png::Decoder::new(File::open(path).ok()?);
    decoder.set_transformations(png::Transformations::STRIP_16 | png::Transformations::EXPAND);
    let mut reader = decoder.read_info().ok()?;
    let mut pixels = vec![0; reader.output_buffer_size()];
    let info = reader.next_frame(&mut pixels).ok()?;
    // Wide tolerance: the picture is in the display's own color space.
    let near = |value: u8, wanted: u8| value.abs_diff(wanted) < 45;
    Some(
        pixels[..info.buffer_size()]
            .chunks_exact(info.color_type.samples())
            .filter(|p| near(p[0], STOP_RGB.0) && near(p[1], STOP_RGB.1) && near(p[2], STOP_RGB.2))
            .count(),
    )
}

pub fn display_state() -> String {
    if CGDisplayIsActive(CGMainDisplayID()) {
        "display active".into()
    } else {
        "display not active".into()
    }
}

pub fn system_facts() -> serde_json::Value {
    let version = Command::new("/usr/bin/sw_vers")
        .arg("-productVersion")
        .output()
        .map(|output| String::from_utf8_lossy(&output.stdout).trim().to_string())
        .unwrap_or_default();
    json!({
        "macOS": version,
        "mayControl": unsafe { AXIsProcessTrusted() },
        "maySendInput": CGPreflightPostEventAccess(),
        "mayListen": CGPreflightListenEventAccess(),
        "mayCaptureScreen": CGPreflightScreenCaptureAccess(),
    })
}

/// Puts this program in the permission lists, where only the user can allow it.
pub fn ask_for_permissions() {
    CGRequestPostEventAccess();
    CGRequestListenEventAccess();
    println!("{}", system_facts());
}

pub fn start_recorder() -> Result<(), String> {
    println!("{}", system_facts());
    // Creating the tap without permission would bring up a macOS prompt.
    if !CGPreflightListenEventAccess() {
        return Err("Input Monitoring is not allowed for this program".into());
    }
    let (sender, receiver) = mpsc::channel();
    thread::spawn(move || {
        let mask = [
            CGEventType::MouseMoved,
            CGEventType::LeftMouseDragged,
            CGEventType::RightMouseDragged,
            CGEventType::LeftMouseDown,
            CGEventType::LeftMouseUp,
            CGEventType::RightMouseDown,
            CGEventType::RightMouseUp,
            CGEventType::ScrollWheel,
        ]
        .into_iter()
        .fold(0u64, |mask, kind| mask | (1 << kind.0));
        // SAFETY: the callback uses no context, and the tap lives with this thread.
        let tap = unsafe {
            CGEvent::tap_create(
                CGEventTapLocation::SessionEventTap,
                CGEventTapPlacement::TailAppendEventTap,
                CGEventTapOptions::ListenOnly,
                mask,
                Some(heard),
                std::ptr::null_mut(),
            )
        };
        let source = tap
            .as_ref()
            .and_then(|tap| CFMachPort::new_run_loop_source(None, Some(tap), 0));
        let (Some(run_loop), Some(source)) = (CFRunLoop::current(), source) else {
            let _ = sender.send(Err(
                "macOS refused to let the prototype listen to the mouse".to_string(),
            ));
            return;
        };
        run_loop.add_source(Some(&source), unsafe { kCFRunLoopCommonModes });
        let _ = sender.send(Ok(()));
        CFRunLoop::run();
    });
    receiver.recv().map_err(|error| error.to_string())?
}

/// Uses the window number that macOS puts in the event, like the app's recorder.
unsafe extern "C-unwind" fn heard(
    _proxy: CGEventTapProxy,
    kind: CGEventType,
    event: NonNull<CGEvent>,
    _context: *mut c_void,
) -> *mut CGEvent {
    let input = match kind {
        CGEventType::LeftMouseDown => Some(Input::Down(Button::Left)),
        CGEventType::LeftMouseUp => Some(Input::Up(Button::Left)),
        CGEventType::RightMouseDown => Some(Input::Down(Button::Right)),
        CGEventType::RightMouseUp => Some(Input::Up(Button::Right)),
        CGEventType::ScrollWheel => Some(Input::Wheel),
        CGEventType::MouseMoved
        | CGEventType::LeftMouseDragged
        | CGEventType::RightMouseDragged => Some(Input::Move),
        _ => None,
    };
    if let Some(input) = input {
        let seen = Some(unsafe { event.as_ref() });
        let under =
            CGEvent::integer_value_field(seen, CGEventField::MouseEventWindowUnderMousePointer);
        let point = CGEvent::location(seen);
        let over_bar = under == BAR_NUMBER.load(Ordering::SeqCst) as i64;
        record(input, point.x as i32, point.y as i32, over_bar);
    }
    event.as_ptr()
}

pub fn prepare_target(_command: &mut Command, _mode: &str) {}

static LOG: Mutex<Option<File>> = Mutex::new(None);

fn log(event: &str) {
    if let Some(file) = LOG.lock().unwrap().as_mut() {
        let _ = writeln!(file, "{}", json!({ "ms": now_ms(), "event": event }));
    }
}

define_class!(
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[name = "AMCStopBarTargetView"]
    struct TargetView;

    impl TargetView {
        #[unsafe(method(acceptsFirstResponder))]
        fn accepts_first_responder(&self) -> bool {
            true
        }
        #[unsafe(method(acceptsFirstMouse:))]
        fn accepts_first_mouse(&self, _event: Option<&NSEvent>) -> bool {
            true
        }
        #[unsafe(method(keyDown:))]
        fn key_down(&self, _event: &NSEvent) {
            log("keyDown");
        }
        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, _event: &NSEvent) {
            log("mouseDown");
        }
        #[unsafe(method(mouseUp:))]
        fn mouse_up(&self, _event: &NSEvent) {
            log("mouseUp");
        }
        #[unsafe(method(rightMouseDown:))]
        fn right_mouse_down(&self, _event: &NSEvent) {
            log("mouseDown");
        }
        #[unsafe(method(drawRect:))]
        fn draw(&self, dirty: NSRect) {
            NSColor::colorWithSRGBRed_green_blue_alpha(0.63, 0.78, 0.63, 1.0).setFill();
            NSRectFill(dirty);
        }
    }
);

// A borderless window normally refuses the keyboard.
define_class!(
    #[unsafe(super(NSWindow))]
    #[thread_kind = MainThreadOnly]
    #[name = "AMCStopBarTargetWindow"]
    struct TargetWindow;

    impl TargetWindow {
        #[unsafe(method(canBecomeKeyWindow))]
        fn can_become_key(&self) -> bool {
            true
        }
    }
);

fn when(name: &NSNotificationName, event: &'static str) {
    let block = RcBlock::new(move |_: NonNull<NSNotification>| log(event));
    let observer = unsafe {
        NSNotificationCenter::defaultCenter().addObserverForName_object_queue_usingBlock(
            Some(name),
            None,
            None,
            &block,
        )
    };
    std::mem::forget(observer);
}

pub fn run_target(mode: &str, log_path: PathBuf) {
    *LOG.lock().unwrap() = File::create(log_path).ok();
    let mtm = MainThreadMarker::new().expect("main thread");
    let app = NSApplication::sharedApplication(mtm);
    app.setActivationPolicy(NSApplicationActivationPolicy::Regular);
    unsafe {
        when(NSApplicationDidResignActiveNotification, "focusLost");
        when(NSWindowDidResignKeyNotification, "focusLost");
        when(NSApplicationDidBecomeActiveNotification, "focusGained");
        when(NSWindowDidBecomeKeyNotification, "focusGained");
        when(NSWindowDidEnterFullScreenNotification, "ready");
    }
    let screen = CGDisplayBounds(CGMainDisplayID()).size;
    let captured = mode == "captured";
    let (frame, style) = if captured {
        (
            rect(0.0, 0.0, screen.width, screen.height),
            NSWindowStyleMask::Borderless,
        )
    } else {
        // Reaches up behind the bar's place.
        let (width, height) = (screen.width * 0.7, main_screen_height() * 0.7);
        (
            rect(
                screen.width * 0.15,
                screen.height - 60.0 - height,
                width,
                height,
            ),
            NSWindowStyleMask::Titled | NSWindowStyleMask::Closable | NSWindowStyleMask::Resizable,
        )
    };
    let window: Retained<TargetWindow> = unsafe {
        msg_send![
            TargetWindow::alloc(mtm),
            initWithContentRect: frame,
            styleMask: style,
            backing: NSBackingStoreType::Buffered,
            defer: false,
        ]
    };
    unsafe { window.setReleasedWhenClosed(false) };
    window.setTitle(&NSString::from_str("Stop bar test target"));
    let view: Retained<TargetView> =
        unsafe { msg_send![TargetView::alloc(mtm), initWithFrame: frame] };
    window.setContentView(Some(&view));
    window.makeFirstResponder(Some(&view));
    if captured {
        let error = CGDisplayCapture(CGMainDisplayID());
        if error != CGError::Success {
            log(&format!("capture refused: {}", error.0));
        }
        window.setLevel(CGShieldingWindowLevel() as NSWindowLevel);
    }
    window.makeKeyAndOrderFront(None);
    #[allow(deprecated)]
    app.activateIgnoringOtherApps(true);
    if mode == "fullscreen" {
        window.setCollectionBehavior(NSWindowCollectionBehavior::FullScreenPrimary);
        // After the app has started, or macOS ignores it.
        unsafe {
            let _: () = msg_send![
                &*window,
                performSelector: sel!(toggleFullScreen:),
                withObject: None::<&AnyObject>,
                afterDelay: 0.5f64,
            ];
        }
    } else {
        log("ready");
    }
    app.run();
}
