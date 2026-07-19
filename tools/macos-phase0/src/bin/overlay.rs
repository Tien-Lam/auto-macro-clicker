#![deny(unsafe_op_in_unsafe_fn)]

#[cfg(not(target_os = "macos"))]
fn main() {
    eprintln!("the macOS Phase 0 overlay only runs on macOS");
    std::process::exit(1);
}

#[cfg(target_os = "macos")]
mod macos {
    use std::env;
    use std::fs::{self, OpenOptions};
    use std::io::Write;
    use std::path::{Path, PathBuf};
    use std::thread;
    use std::time::{Duration, SystemTime, UNIX_EPOCH};

    use dispatch2::DispatchQueue;
    use objc2::MainThreadOnly;
    use objc2_app_kit::{
        NSApplication, NSApplicationActivationPolicy, NSBackingStoreType, NSStatusWindowLevel,
        NSTextAlignment, NSTextField, NSWindow, NSWindowStyleMask,
    };
    use objc2_foundation::{MainThreadMarker, NSPoint, NSRect, NSSize, NSString};
    use serde::Serialize;

    const EVIDENCE_ENV: &str = "AMC_MACOS_PHASE0_OVERLAY_EVIDENCE";
    const STOP_FILE_ENV: &str = "AMC_MACOS_PHASE0_OVERLAY_STOP_FILE";
    const FRAME_ENV: &str = "AMC_MACOS_PHASE0_OVERLAY_FRAME";

    #[derive(Serialize)]
    #[serde(rename_all = "camelCase")]
    struct OverlayEvidence {
        schema_version: u8,
        kind: &'static str,
        captured_at_unix_ms: u128,
        process_id: u32,
        bundle_id: &'static str,
        window_id: isize,
        frame: RectEvidence,
        window_level: isize,
    }

    #[derive(Serialize)]
    struct RectEvidence {
        x: f64,
        y: f64,
        width: f64,
        height: f64,
    }

    fn parse_frame() -> Result<NSRect, Box<dyn std::error::Error>> {
        let raw = env::var(FRAME_ENV)?;
        let values = raw
            .split(',')
            .map(str::parse::<f64>)
            .collect::<Result<Vec<_>, _>>()?;
        let [x, y, width, height]: [f64; 4] = values
            .try_into()
            .map_err(|_| format!("{FRAME_ENV} must contain x,y,width,height"))?;
        if ![x, y, width, height].iter().all(|value| value.is_finite())
            || width <= 0.0
            || height <= 0.0
        {
            return Err(format!("{FRAME_ENV} must contain finite positive dimensions").into());
        }
        Ok(NSRect::new(NSPoint::new(x, y), NSSize::new(width, height)))
    }

    fn write_evidence(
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

    fn unix_time_ms() -> u128 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("system clock must be after Unix epoch")
            .as_millis()
    }

    pub fn run() -> Result<(), Box<dyn std::error::Error>> {
        if env::var("AMC_MACOS_PHASE0").as_deref() != Ok("1") {
            return Err("set AMC_MACOS_PHASE0=1 to run the disposable overlay".into());
        }
        let evidence_path = env::var_os(EVIDENCE_ENV)
            .map(PathBuf::from)
            .ok_or("AMC_MACOS_PHASE0_OVERLAY_EVIDENCE must name the overlay JSONL file")?;
        let stop_file = env::var_os(STOP_FILE_ENV)
            .map(PathBuf::from)
            .ok_or("AMC_MACOS_PHASE0_OVERLAY_STOP_FILE must name a stop file")?;
        let frame = parse_frame()?;
        let mtm = MainThreadMarker::new().ok_or("overlay must start on the main thread")?;
        let app = NSApplication::sharedApplication(mtm);
        app.setActivationPolicy(NSApplicationActivationPolicy::Accessory);
        app.finishLaunching();

        let window = unsafe {
            NSWindow::initWithContentRect_styleMask_backing_defer(
                NSWindow::alloc(mtm),
                frame,
                NSWindowStyleMask::Titled,
                NSBackingStoreType::Buffered,
                false,
            )
        };
        unsafe { window.setReleasedWhenClosed(false) };
        window.setTitle(&NSString::from_str("AMC Phase 0 Foreign Overlay"));
        window.setLevel(NSStatusWindowLevel);
        let label = NSTextField::labelWithString(
            &NSString::from_str("Foreign overlay: pointer dispatch must refuse"),
            mtm,
        );
        label.setFrame(NSRect::new(
            NSPoint::new(20.0, frame.size.height / 2.0 - 20.0),
            NSSize::new(frame.size.width - 40.0, 40.0),
        ));
        label.setAlignment(NSTextAlignment::Center);
        window
            .contentView()
            .ok_or("overlay window had no content view")?
            .addSubview(&label);
        window.orderFrontRegardless();

        write_evidence(
            &evidence_path,
            &OverlayEvidence {
                schema_version: 1,
                kind: "overlayReady",
                captured_at_unix_ms: unix_time_ms(),
                process_id: std::process::id(),
                bundle_id: "com.automacroclicker.phase0.overlay",
                window_id: window.windowNumber(),
                frame: RectEvidence {
                    x: frame.origin.x,
                    y: frame.origin.y,
                    width: frame.size.width,
                    height: frame.size.height,
                },
                window_level: window.level(),
            },
        )?;
        watch_for_stop_file(stop_file);
        app.run();
        Ok(())
    }
}

#[cfg(target_os = "macos")]
fn main() {
    if let Err(error) = macos::run() {
        eprintln!("macOS Phase 0 overlay failed: {error}");
        std::process::exit(1);
    }
}
