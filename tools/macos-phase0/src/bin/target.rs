#![deny(unsafe_op_in_unsafe_fn)]

#[cfg(not(target_os = "macos"))]
fn main() {
    eprintln!("the macOS Phase 0 target only runs on macOS");
    std::process::exit(1);
}

#[cfg(target_os = "macos")]
mod macos {
    use std::cell::OnceCell;
    use std::env;
    use std::fs::{self, OpenOptions};
    use std::io::Write;
    use std::os::unix::process::CommandExt;
    use std::path::{Path, PathBuf};
    use std::process::Command;
    use std::thread;
    use std::time::{Duration, SystemTime, UNIX_EPOCH};

    use block2::RcBlock;
    use dispatch2::DispatchQueue;
    use objc2::rc::Retained;
    use objc2::runtime::{AnyObject, ProtocolObject};
    use objc2::{define_class, msg_send, DefinedClass, MainThreadOnly};
    use objc2_app_kit::{
        NSApplication, NSApplicationActivationPolicy, NSApplicationDelegate,
        NSAutoresizingMaskOptions, NSBackingStoreType, NSEvent, NSEventMask, NSEventType,
        NSSecureTextField, NSTextAlignment, NSTextField, NSWindow, NSWindowOrderingMode,
        NSWindowStyleMask,
    };
    use objc2_core_graphics::{CGEvent, CGEventField};
    use objc2_foundation::{
        MainThreadMarker, NSNotification, NSObject, NSObjectProtocol, NSPoint, NSRect, NSSize,
        NSString,
    };
    use serde::Serialize;

    const EVIDENCE_ENV: &str = "AMC_MACOS_PHASE0_TARGET_EVIDENCE";
    const STOP_FILE_ENV: &str = "AMC_MACOS_PHASE0_TARGET_STOP_FILE";
    const PROTECTED_FIXTURE_ENV: &str = "AMC_MACOS_PHASE0_TARGET_PROTECTED_FIXTURE";
    const GLOBAL_AMBIGUITY_FIXTURE_ENV: &str = "AMC_MACOS_PHASE0_TARGET_GLOBAL_AMBIGUITY_FIXTURE";
    const EXIT_ON_MARKED_DOWN_ENV: &str = "AMC_MACOS_PHASE0_TARGET_EXIT_ON_MARKED_DOWN";
    const FOCUS_SWITCH_FILE_ENV: &str = "AMC_MACOS_PHASE0_TARGET_FOCUS_SWITCH_FILE";
    const EXEC_FILE_ENV: &str = "AMC_MACOS_PHASE0_TARGET_EXEC_FILE";
    const WINDOW_RECREATE_FILE_ENV: &str = "AMC_MACOS_PHASE0_TARGET_WINDOW_RECREATE_FILE";

    #[derive(Debug)]
    struct TargetIvars {
        windows: OnceCell<Vec<Retained<NSWindow>>>,
        event_monitor: OnceCell<Retained<AnyObject>>,
        evidence_path: PathBuf,
    }

    #[derive(Serialize)]
    #[serde(rename_all = "camelCase")]
    struct ReadyEvidence {
        schema_version: u8,
        kind: &'static str,
        captured_at_unix_ms: u128,
        process_id: u32,
        bundle_id: &'static str,
        launch_date_unix_seconds: Option<f64>,
        ambiguity_window_id: isize,
        ambiguity_peer_window_id: isize,
        focus_window_id: isize,
        protected_window_id: isize,
        windows: Vec<TargetWindowEvidence>,
    }

    #[derive(Serialize)]
    #[serde(rename_all = "camelCase")]
    struct TargetWindowEvidence {
        purpose: &'static str,
        window_id: isize,
        title: &'static str,
        requested_frame: RectEvidence,
    }

    #[derive(Serialize)]
    #[serde(rename_all = "camelCase")]
    struct TerminatingEvidence {
        schema_version: u8,
        kind: &'static str,
        captured_at_unix_ms: u128,
        process_id: u32,
    }

    #[derive(Serialize)]
    #[serde(rename_all = "camelCase")]
    struct WindowRecreatedEvidence {
        schema_version: u8,
        kind: &'static str,
        captured_at_unix_ms: u128,
        process_id: u32,
        replaced_window_id: isize,
        replacement_window_id: isize,
        replaced_title: String,
        replacement_title: String,
        replaced_frame: RectEvidence,
        replacement_frame: RectEvidence,
        replacement_is_key_window: bool,
        application_active: bool,
        focused_window_id: Option<isize>,
    }

    #[derive(Serialize)]
    #[serde(rename_all = "camelCase")]
    struct InputObservedEvidence {
        schema_version: u8,
        kind: &'static str,
        captured_at_unix_ms: u128,
        process_id: u32,
        event_type: &'static str,
        key_code: Option<u16>,
        scrolling_delta_y: Option<f64>,
        has_precise_scrolling_deltas: Option<bool>,
        direction_inverted_from_device: Option<bool>,
        cg_delta_axis_1: Option<i64>,
        cg_fixed_delta_axis_1: Option<i64>,
        cg_point_delta_axis_1: Option<i64>,
        cg_is_continuous: Option<i64>,
        cg_scroll_phase: Option<i64>,
        cg_momentum_phase: Option<i64>,
        window_number: Option<isize>,
        global_location: Option<TargetPointEvidence>,
        source_user_data: Option<i64>,
    }

    #[derive(Serialize)]
    struct TargetPointEvidence {
        x: f64,
        y: f64,
    }

    #[derive(Serialize)]
    struct RectEvidence {
        x: f64,
        y: f64,
        width: f64,
        height: f64,
    }

    define_class!(
        // SAFETY: NSObject has no subclassing requirements and TargetDelegate
        // does not implement Drop.
        #[unsafe(super = NSObject)]
        #[thread_kind = MainThreadOnly]
        #[ivars = TargetIvars]
        struct TargetDelegate;

        // SAFETY: NSObjectProtocol has no additional safety requirements.
        unsafe impl NSObjectProtocol for TargetDelegate {}

        // SAFETY: NSApplicationDelegate has no additional safety requirements.
        unsafe impl NSApplicationDelegate for TargetDelegate {
            #[unsafe(method(applicationDidFinishLaunching:))]
            fn did_finish_launching(&self, notification: &NSNotification) {
                if let Err(error) = self.finish_launching(notification) {
                    eprintln!("Phase 0 target failed: {error}");
                    NSApplication::sharedApplication(self.mtm()).terminate(None);
                }
            }

            #[unsafe(method(applicationShouldTerminateAfterLastWindowClosed:))]
            fn should_terminate_after_last_window_closed(
                &self,
                _application: &NSApplication,
            ) -> bool {
                true
            }

            #[unsafe(method(applicationWillTerminate:))]
            fn will_terminate(&self, _notification: &NSNotification) {
                if let Some(monitor) = self.ivars().event_monitor.get() {
                    // SAFETY: This is the monitor token returned by NSEvent and
                    // it is removed once on the AppKit main thread.
                    unsafe { NSEvent::removeMonitor(monitor) };
                }
                let result = append_json_line(
                    &self.ivars().evidence_path,
                    &TerminatingEvidence {
                        schema_version: 1,
                        kind: "targetTerminating",
                        captured_at_unix_ms: unix_time_ms(),
                        process_id: std::process::id(),
                    },
                );
                if let Err(error) = result {
                    eprintln!("Phase 0 target could not record termination: {error}");
                }
            }
        }
    );

    impl TargetDelegate {
        fn new(mtm: MainThreadMarker, evidence_path: PathBuf) -> Retained<Self> {
            let this = Self::alloc(mtm).set_ivars(TargetIvars {
                windows: OnceCell::new(),
                event_monitor: OnceCell::new(),
                evidence_path,
            });
            // SAFETY: NSObject's init signature is correct.
            unsafe { msg_send![super(this), init] }
        }

        fn finish_launching(
            &self,
            notification: &NSNotification,
        ) -> Result<(), Box<dyn std::error::Error>> {
            let mtm = self.mtm();
            self.install_input_monitor()?;
            let app = notification
                .object()
                .ok_or("launch notification had no application")?
                .downcast::<NSApplication>()
                .map_err(|_| "launch notification object was not NSApplication")?;

            let ambiguous_frame =
                NSRect::new(NSPoint::new(760.0, 180.0), NSSize::new(420.0, 260.0));
            let specs = [
                WindowSpec {
                    purpose: "ambiguousA",
                    title: "AMC Phase 0 Ambiguous",
                    detail: "This window intentionally matches another window.",
                    frame: ambiguous_frame,
                    protected: false,
                },
                WindowSpec {
                    purpose: "ambiguousB",
                    title: "AMC Phase 0 Ambiguous",
                    detail: "This window intentionally matches another window.",
                    frame: ambiguous_frame,
                    protected: false,
                },
                WindowSpec {
                    purpose: "secondary",
                    title: "AMC Phase 0 Secondary",
                    detail: "A distinct same-process destination.",
                    frame: NSRect::new(NSPoint::new(600.0, 500.0), NSSize::new(420.0, 260.0)),
                    protected: false,
                },
                WindowSpec {
                    purpose: "unique",
                    title: "AMC Phase 0 Unique",
                    detail: "The only eligible live-posting destination.",
                    frame: NSRect::new(NSPoint::new(120.0, 500.0), NSSize::new(420.0, 260.0)),
                    protected: false,
                },
                WindowSpec {
                    purpose: "protected",
                    title: "AMC Phase 0 Protected",
                    detail: "A secure text field used only to prove fail-closed refusal.",
                    frame: NSRect::new(NSPoint::new(1040.0, 500.0), NSSize::new(420.0, 260.0)),
                    protected: true,
                },
            ];

            let mut windows = Vec::with_capacity(specs.len());
            let mut evidence = Vec::with_capacity(specs.len());
            let mut protected_field = None;
            for spec in specs {
                let (window, secure_field) = make_window(mtm, &spec);
                window.orderFront(None);
                evidence.push(TargetWindowEvidence {
                    purpose: spec.purpose,
                    window_id: window.windowNumber(),
                    title: spec.title,
                    requested_frame: rect_evidence(spec.frame),
                });
                if secure_field.is_some() {
                    protected_field = secure_field;
                }
                windows.push(window);
            }

            let ambiguous_parent = windows
                .first()
                .cloned()
                .ok_or("target created no ambiguous parent")?;
            let ambiguous_child = windows
                .get(1)
                .cloned()
                .ok_or("target created no ambiguous child")?;
            // SAFETY: Both windows are retained for the process lifetime. Grouping
            // them keeps their live frames coupled under Stage Manager so the
            // public correlation probe can exercise a real ambiguous pair.
            unsafe {
                ambiguous_parent
                    .addChildWindow_ordered(&ambiguous_child, NSWindowOrderingMode::Above)
            };
            ambiguous_child.setFrame_display(ambiguous_frame, true);
            let ambiguity_window_id = ambiguous_parent.windowNumber();
            let ambiguity_peer_window_id = ambiguous_child.windowNumber();

            let unique = windows
                .get(3)
                .cloned()
                .ok_or("target created no unique window")?;
            // SAFETY: The retained unique window joins the same active group so
            // Stage Manager cannot replace it with an unrelated thumbnail
            // geometry while the ambiguity pair remains observable.
            unsafe {
                ambiguous_parent.addChildWindow_ordered(&unique, NSWindowOrderingMode::Above)
            };
            let focus_window_id = unique.windowNumber();
            unique.makeKeyAndOrderFront(None);
            let protected = windows
                .get(4)
                .cloned()
                .ok_or("target created no protected window")?;
            let protected_window_id = protected.windowNumber();
            if let Some(path) = env::var_os(FOCUS_SWITCH_FILE_ENV) {
                watch_for_focus_switch(PathBuf::from(path), windows[2].windowNumber());
            }
            if let Some(path) = env::var_os(WINDOW_RECREATE_FILE_ENV) {
                watch_for_window_recreation(
                    PathBuf::from(path),
                    focus_window_id,
                    self.ivars().evidence_path.clone(),
                );
            }
            self.ivars()
                .windows
                .set(windows)
                .map_err(|_| "target windows were already initialized")?;

            app.setActivationPolicy(NSApplicationActivationPolicy::Regular);
            #[allow(deprecated)]
            app.activateIgnoringOtherApps(true);
            // WindowManager may relocate the active group during activation.
            // Reapply one shared outer frame afterwards so both public AX
            // windows are genuine candidates for the same current CG bounds.
            let live_ambiguous_frame = ambiguous_parent.frame();
            ambiguous_child.setFrame_display(live_ambiguous_frame, true);
            unique.setFrame_display(
                NSRect::new(NSPoint::new(160.0, 650.0), NSSize::new(420.0, 292.0)),
                true,
            );
            if let Some(unique_evidence) = evidence.get_mut(3) {
                unique_evidence.requested_frame = rect_evidence(unique.frame());
            }
            if env::var(PROTECTED_FIXTURE_ENV).as_deref() == Ok("1") {
                let protected_frame =
                    NSRect::new(NSPoint::new(1080.0, 650.0), NSSize::new(420.0, 292.0));
                protected.setFrame_display(protected_frame, true);
                protected.makeKeyAndOrderFront(None);
                // WindowManager may reapply its group layout when the key window
                // changes. Reassert a distinct public frame before publishing the
                // fixture so exact correlation is tested independently of the
                // deliberately ambiguous windows.
                protected.setFrame_display(protected_frame, true);
                let field = protected_field
                    .as_deref()
                    .ok_or("protected fixture had no secure text field")?;
                if !protected.makeFirstResponder(Some(field)) {
                    return Err("protected fixture could not focus its secure text field".into());
                }
            } else if env::var(GLOBAL_AMBIGUITY_FIXTURE_ENV).as_deref() == Ok("1") {
                ambiguous_parent.makeKeyAndOrderFront(None);
                ambiguous_child.setFrame_display(ambiguous_parent.frame(), true);
            }

            create_json_line(
                &self.ivars().evidence_path,
                &ReadyEvidence {
                    schema_version: 1,
                    kind: "targetReady",
                    captured_at_unix_ms: unix_time_ms(),
                    process_id: std::process::id(),
                    bundle_id: "com.automacroclicker.phase0.target",
                    launch_date_unix_seconds:
                        objc2_app_kit::NSRunningApplication::currentApplication()
                            .launchDate()
                            .map(|date| date.timeIntervalSince1970()),
                    ambiguity_window_id,
                    ambiguity_peer_window_id,
                    focus_window_id,
                    protected_window_id,
                    windows: evidence,
                },
            )?;

            Ok(())
        }

        fn install_input_monitor(&self) -> Result<(), Box<dyn std::error::Error>> {
            let evidence_path = self.ivars().evidence_path.clone();
            let exit_on_marked_down = env::var(EXIT_ON_MARKED_DOWN_ENV).as_deref() == Ok("1");
            let handler = RcBlock::new(move |raw_event: std::ptr::NonNull<NSEvent>| {
                // SAFETY: AppKit supplies a live NSEvent for the duration of the
                // local monitor callback.
                let event = unsafe { raw_event.as_ref() };
                let raw_type = event.r#type();
                let (event_type, key_code) = match raw_type {
                    NSEventType::KeyDown => ("keyDown", Some(event.keyCode())),
                    NSEventType::KeyUp => ("keyUp", Some(event.keyCode())),
                    NSEventType::LeftMouseDown => ("leftMouseDown", None),
                    NSEventType::LeftMouseUp => ("leftMouseUp", None),
                    NSEventType::ScrollWheel => ("scrollWheel", None),
                    _ => return raw_event.as_ptr(),
                };
                let scrolling_delta_y =
                    (raw_type == NSEventType::ScrollWheel).then(|| event.scrollingDeltaY());
                let has_precise_scrolling_deltas = (raw_type == NSEventType::ScrollWheel)
                    .then(|| event.hasPreciseScrollingDeltas());
                let direction_inverted_from_device = (raw_type == NSEventType::ScrollWheel)
                    .then(|| event.isDirectionInvertedFromDevice());
                let window_number =
                    (raw_type == NSEventType::ScrollWheel).then(|| event.windowNumber());
                let cg_event = event.CGEvent();
                let source_user_data = cg_event.as_ref().map(|cg_event| {
                    CGEvent::integer_value_field(Some(cg_event), CGEventField::EventSourceUserData)
                });
                let global_location = cg_event.as_ref().map(|cg_event| {
                    let point = CGEvent::location(Some(cg_event));
                    TargetPointEvidence {
                        x: point.x,
                        y: point.y,
                    }
                });
                let cg_field = |field| {
                    (raw_type == NSEventType::ScrollWheel).then(|| {
                        cg_event.as_ref().map_or(0, |cg_event| {
                            CGEvent::integer_value_field(Some(cg_event), field)
                        })
                    })
                };
                if source_user_data != Some(71_800_097_622_064) {
                    return raw_event.as_ptr();
                }
                let evidence = InputObservedEvidence {
                    schema_version: 1,
                    kind: "targetInputObserved",
                    captured_at_unix_ms: unix_time_ms(),
                    process_id: std::process::id(),
                    event_type,
                    key_code,
                    scrolling_delta_y,
                    has_precise_scrolling_deltas,
                    direction_inverted_from_device,
                    cg_delta_axis_1: cg_field(CGEventField::ScrollWheelEventDeltaAxis1),
                    cg_fixed_delta_axis_1: cg_field(
                        CGEventField::ScrollWheelEventFixedPtDeltaAxis1,
                    ),
                    cg_point_delta_axis_1: cg_field(CGEventField::ScrollWheelEventPointDeltaAxis1),
                    cg_is_continuous: cg_field(CGEventField::ScrollWheelEventIsContinuous),
                    cg_scroll_phase: cg_field(CGEventField::ScrollWheelEventScrollPhase),
                    cg_momentum_phase: cg_field(CGEventField::ScrollWheelEventMomentumPhase),
                    window_number,
                    global_location,
                    source_user_data,
                };
                if let Err(error) = append_json_line(&evidence_path, &evidence) {
                    eprintln!("Phase 0 target could not record input observation: {error}");
                }
                if exit_on_marked_down && event_type == "keyDown" {
                    let mtm = MainThreadMarker::new()
                        .expect("the local input monitor must run on the main thread");
                    NSApplication::sharedApplication(mtm).terminate(None);
                }
                raw_event.as_ptr()
            });
            // SAFETY: The block returns the same live event pointer supplied by
            // AppKit, and the returned monitor token is retained until shutdown.
            let monitor = unsafe {
                NSEvent::addLocalMonitorForEventsMatchingMask_handler(
                    NSEventMask::KeyDown
                        | NSEventMask::KeyUp
                        | NSEventMask::LeftMouseDown
                        | NSEventMask::LeftMouseUp
                        | NSEventMask::ScrollWheel,
                    &handler,
                )
            }
            .ok_or("could not install target-local input monitor")?;
            self.ivars()
                .event_monitor
                .set(monitor)
                .map_err(|_| "target input monitor was already initialized")?;
            Ok(())
        }
    }

    #[derive(Clone, Copy)]
    struct WindowSpec {
        purpose: &'static str,
        title: &'static str,
        detail: &'static str,
        frame: NSRect,
        protected: bool,
    }

    fn make_window(
        mtm: MainThreadMarker,
        spec: &WindowSpec,
    ) -> (Retained<NSWindow>, Option<Retained<NSSecureTextField>>) {
        let window = unsafe {
            NSWindow::initWithContentRect_styleMask_backing_defer(
                NSWindow::alloc(mtm),
                spec.frame,
                NSWindowStyleMask::Titled
                    | NSWindowStyleMask::Closable
                    | NSWindowStyleMask::Miniaturizable,
                NSBackingStoreType::Buffered,
                false,
            )
        };
        // SAFETY: Windows are retained by TargetDelegate for the process lifetime.
        unsafe { window.setReleasedWhenClosed(false) };
        let title = NSString::from_str(spec.title);
        window.setTitle(&title);

        let detail = NSString::from_str(spec.detail);
        let label = NSTextField::labelWithString(&detail, mtm);
        label.setFrame(NSRect::new(
            NSPoint::new(24.0, 84.0),
            NSSize::new(spec.frame.size.width - 48.0, 92.0),
        ));
        label.setAlignment(NSTextAlignment::Center);
        label.setAutoresizingMask(
            NSAutoresizingMaskOptions::ViewWidthSizable
                | NSAutoresizingMaskOptions::ViewMinYMargin
                | NSAutoresizingMaskOptions::ViewMaxYMargin,
        );
        let mut secure_field = None;
        if let Some(content_view) = window.contentView() {
            content_view.addSubview(&label);
            if spec.protected {
                let field = NSSecureTextField::initWithFrame(
                    NSSecureTextField::alloc(mtm),
                    NSRect::new(
                        NSPoint::new(72.0, 44.0),
                        NSSize::new(spec.frame.size.width - 144.0, 28.0),
                    ),
                );
                content_view.addSubview(&field);
                secure_field = Some(field);
            }
        }
        (window, secure_field)
    }

    fn rect_evidence(rect: NSRect) -> RectEvidence {
        RectEvidence {
            x: rect.origin.x,
            y: rect.origin.y,
            width: rect.size.width,
            height: rect.size.height,
        }
    }

    fn append_json_line(
        path: &Path,
        value: &impl Serialize,
    ) -> Result<(), Box<dyn std::error::Error>> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let mut file = OpenOptions::new().create(true).append(true).open(path)?;
        serde_json::to_writer(&mut file, value)?;
        file.write_all(b"\n")?;
        file.sync_all()?;
        Ok(())
    }

    fn create_json_line(
        path: &Path,
        value: &impl Serialize,
    ) -> Result<(), Box<dyn std::error::Error>> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let mut file = OpenOptions::new().write(true).create_new(true).open(path)?;
        serde_json::to_writer(&mut file, value)?;
        file.write_all(b"\n")?;
        file.sync_all()?;
        Ok(())
    }

    fn unix_time_ms() -> u128 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("system clock must be after Unix epoch")
            .as_millis()
    }

    fn watch_for_stop_file(stop_file: PathBuf) {
        thread::spawn(move || {
            while !stop_file.exists() {
                thread::sleep(Duration::from_millis(25));
            }
            DispatchQueue::main().exec_async(|| {
                let mtm = MainThreadMarker::new()
                    .expect("dispatch main queue must execute on the main thread");
                NSApplication::sharedApplication(mtm).terminate(None);
            });
        });
    }

    fn watch_for_focus_switch(switch_file: PathBuf, window_number: isize) {
        thread::spawn(move || {
            while !switch_file.exists() {
                thread::sleep(Duration::from_millis(5));
            }
            DispatchQueue::main().exec_async(move || {
                let mtm = MainThreadMarker::new()
                    .expect("dispatch main queue must execute on the main thread");
                let app = NSApplication::sharedApplication(mtm);
                if let Some(window) = app.windowWithWindowNumber(window_number) {
                    window.makeKeyAndOrderFront(None);
                }
            });
        });
    }

    fn watch_for_same_binary_exec(exec_file: PathBuf) {
        thread::spawn(move || {
            while !exec_file.exists() {
                thread::sleep(Duration::from_millis(5));
            }
            if let Err(error) = fs::remove_file(&exec_file) {
                eprintln!("Phase 0 target could not consume exec fixture: {error}");
                std::process::exit(1);
            }
            let executable = match env::current_exe() {
                Ok(executable) => executable,
                Err(error) => {
                    eprintln!("Phase 0 target could not resolve itself for exec: {error}");
                    std::process::exit(1);
                }
            };
            // `exec` replaces this process image without changing the PID. The
            // harness must observe NOTE_EXEC from the retained kqueue identity
            // monitor; path/hash/launch-date comparisons alone cannot prove this
            // same-binary transition occurred.
            let error = Command::new(executable).exec();
            eprintln!("Phase 0 target same-binary exec failed: {error}");
            std::process::exit(1);
        });
    }

    fn watch_for_window_recreation(
        recreate_file: PathBuf,
        window_number: isize,
        evidence_path: PathBuf,
    ) {
        thread::spawn(move || {
            while !recreate_file.exists() {
                thread::sleep(Duration::from_millis(5));
            }
            DispatchQueue::main().exec_async(move || {
                let mtm = MainThreadMarker::new()
                    .expect("dispatch main queue must execute on the main thread");
                let app = NSApplication::sharedApplication(mtm);
                let Some(previous) = app.windowWithWindowNumber(window_number) else {
                    eprintln!("Phase 0 target could not find selected window to recreate");
                    return;
                };
                let frame = previous.frame();
                let replaced_title = previous.title().to_string();
                let parent = previous.parentWindow();
                previous.close();
                let spec = WindowSpec {
                    purpose: "unique",
                    title: "AMC Phase 0 Unique",
                    detail: "Replacement with the same title and frame.",
                    frame,
                    protected: false,
                };
                let (replacement, _) = make_window(mtm, &spec);
                if let Some(parent) = parent.as_deref() {
                    // SAFETY: The parent is retained above and the replacement is
                    // deliberately leaked for the short fixture lifetime. Keep
                    // the recreated window in the original AppKit group so
                    // WindowManager cannot substitute unrelated group geometry.
                    unsafe {
                        parent.addChildWindow_ordered(&replacement, NSWindowOrderingMode::Above)
                    };
                }
                replacement.setFrame_display(frame, true);
                replacement.makeKeyAndOrderFront(None);
                #[allow(deprecated)]
                app.activateIgnoringOtherApps(true);
                // Activation can reapply WindowManager group layout. Publish and
                // acknowledge the fixture only after the saved outer frame is
                // restored on the active, key replacement.
                replacement.setFrame_display(frame, true);
                let replacement_window_id = replacement.windowNumber();
                let replacement_title = replacement.title().to_string();
                let replacement_frame = replacement.frame();
                let replacement_is_key_window = replacement.isKeyWindow();
                let application_active = app.isActive();
                let focused_window_id = app.keyWindow().map(|window| window.windowNumber());
                if let Err(error) = append_json_line(
                    &evidence_path,
                    &WindowRecreatedEvidence {
                        schema_version: 1,
                        kind: "targetWindowRecreated",
                        captured_at_unix_ms: unix_time_ms(),
                        process_id: std::process::id(),
                        replaced_window_id: window_number,
                        replacement_window_id,
                        replaced_title,
                        replacement_title,
                        replaced_frame: rect_evidence(frame),
                        replacement_frame: rect_evidence(replacement_frame),
                        replacement_is_key_window,
                        application_active,
                        focused_window_id,
                    },
                ) {
                    eprintln!("Phase 0 target could not record window recreation: {error}");
                }
                if let Err(error) = fs::remove_file(&recreate_file) {
                    eprintln!("Phase 0 target could not acknowledge window recreation: {error}");
                }
                // The disposable target intentionally retains this replacement
                // for the remainder of the short probe so AppKit cannot destroy
                // it after this callback returns.
                std::mem::forget(replacement);
            });
        });
    }

    pub fn run() -> Result<(), Box<dyn std::error::Error>> {
        if env::var("AMC_MACOS_PHASE0").as_deref() != Ok("1") {
            return Err("set AMC_MACOS_PHASE0=1 to run the disposable target".into());
        }
        let evidence_path = env::var_os(EVIDENCE_ENV)
            .map(PathBuf::from)
            .ok_or("AMC_MACOS_PHASE0_TARGET_EVIDENCE must name the target JSONL file")?;
        if let Some(stop_file) = env::var_os(STOP_FILE_ENV) {
            watch_for_stop_file(PathBuf::from(stop_file));
        }
        if let Some(exec_file) = env::var_os(EXEC_FILE_ENV) {
            watch_for_same_binary_exec(PathBuf::from(exec_file));
        }
        let mtm = MainThreadMarker::new().ok_or("target must start on the main thread")?;
        let app = NSApplication::sharedApplication(mtm);
        let delegate = TargetDelegate::new(mtm, evidence_path);
        app.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
        app.run();
        Ok(())
    }
}

#[cfg(target_os = "macos")]
fn main() {
    if let Err(error) = macos::run() {
        eprintln!("macOS Phase 0 target failed: {error}");
        std::process::exit(1);
    }
}
