//! Visible desktop pixels only. This module never injects input or requests
//! permissions implicitly, and never captures an isolated background window.
use crate::{
    platform,
    visual::{CaptureTarget, MatchResult, Raster, Rect, Rule, Scope},
};
use std::sync::Arc;

#[derive(Clone)]
pub(crate) struct Capture {
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    // Retained exact-window registry is Mac-specific.
    pub environment: Arc<platform::Environment>,
    pub target: CaptureTarget,
}
impl Capture {
    pub fn evaluate(
        &self,
        rule: &Rule,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<MatchResult, String> {
        let reference = rule.reference.decode()?;
        let frame = self.capture(&rule.scope, cancelled)?;
        crate::visual::match_reference(&frame, &reference, rule.threshold_percent, cancelled)
    }
    pub fn capture(&self, scope: &Scope, cancelled: &dyn Fn() -> bool) -> Result<Raster, String> {
        if cancelled() {
            return Err("screen capture cancelled".into());
        }
        let result = native::capture(self, scope, cancelled)?;
        if cancelled() {
            return Err("screen capture cancelled".into());
        }
        Ok(result)
    }
}
pub(crate) fn permission(request: bool) -> bool {
    native::permission(request)
}

// DWM frame bounds and monitor bounds are desktop pixels, unlike the
// DPI-virtualized GetWindowRect. Capture only their visible intersection;
// holes between monitors remain transparent in the assembled raster.
#[cfg(any(windows, test))]
fn visible_window_capture_rect(
    bounds: (i32, i32, i32, i32),
    monitors: &[Rect],
) -> Result<Rect, String> {
    let (left, top, right, bottom) = bounds;
    if right <= left || bottom <= top {
        return Err("selected window has invalid visible bounds".into());
    }
    let mut visible: Option<(i64, i64, i64, i64)> = None;
    for monitor in monitors {
        monitor.validate()?;
        let x = i64::from(left).max(i64::from(monitor.x));
        let y = i64::from(top).max(i64::from(monitor.y));
        let r = i64::from(right).min(i64::from(monitor.x) + i64::from(monitor.width));
        let b = i64::from(bottom).min(i64::from(monitor.y) + i64::from(monitor.height));
        if r > x && b > y {
            visible = Some(match visible {
                Some((vx, vy, vr, vb)) => (vx.min(x), vy.min(y), vr.max(r), vb.max(b)),
                None => (x, y, r, b),
            });
        }
    }
    let (x, y, right, bottom) = visible.ok_or("selected window has no visible display pixels")?;
    let rect = Rect {
        x: x as i32,
        y: y as i32,
        width: (right - x) as u32,
        height: (bottom - y) as u32,
    };
    rect.validate()?;
    Ok(rect)
}

#[cfg(target_os = "macos")]
mod native {
    use super::*;
    use crate::schema_v2::{SchemaV2TargetSpec, SchemaV2WindowTarget};
    use block2::RcBlock;
    use objc2::{msg_send, AnyThread, ClassType};
    use objc2_core_foundation::{CGPoint, CGRect, CGSize};
    use objc2_core_graphics::{
        CGBitmapContextCreate, CGColorSpace, CGContext, CGImage, CGPreflightScreenCaptureAccess,
        CGRequestScreenCaptureAccess,
    };
    use objc2_foundation::{NSArray, NSError};
    use objc2_screen_capture_kit::{
        SCContentFilter, SCScreenshotManager, SCShareableContent, SCStreamConfiguration, SCWindow,
    };
    use std::{
        ffi::c_void,
        sync::mpsc,
        time::{Duration, Instant},
    };
    pub fn permission(request: bool) -> bool {
        if request {
            CGRequestScreenCaptureAccess()
        } else {
            CGPreflightScreenCaptureAccess()
        }
    }
    fn rect(frame: CGRect) -> Result<Rect, String> {
        let values = [
            frame.origin.x,
            frame.origin.y,
            frame.size.width,
            frame.size.height,
        ];
        if values.iter().any(|v| !v.is_finite())
            || frame.origin.x < i32::MIN as f64
            || frame.origin.y < i32::MIN as f64
            || frame.origin.x > i32::MAX as f64
            || frame.origin.y > i32::MAX as f64
            || frame.size.width <= 0.0
            || frame.size.height <= 0.0
            || frame.size.width > 16000000.0
            || frame.size.height > 16000000.0
        {
            return Err("invalid native screen bounds".into());
        }
        let result = Rect {
            x: frame.origin.x.round() as i32,
            y: frame.origin.y.round() as i32,
            width: frame.size.width.round() as u32,
            height: frame.size.height.round() as u32,
        };
        result.validate()?;
        Ok(result)
    }
    fn intersect(a: &Rect, b: &Rect) -> Option<Rect> {
        let x = a.x.max(b.x);
        let y = a.y.max(b.y);
        let right = (a.x as i64 + a.width as i64).min(b.x as i64 + b.width as i64);
        let bottom = (a.y as i64 + a.height as i64).min(b.y as i64 + b.height as i64);
        if right <= x as i64 || bottom <= y as i64 {
            None
        } else {
            Some(Rect {
                x,
                y,
                width: (right - x as i64) as u32,
                height: (bottom - y as i64) as u32,
            })
        }
    }
    // Copy inside the callback: borrowed Objective-C/CF objects never cross
    // threads, and a timeout cannot leave a callback pointing into stack data.
    unsafe fn pixels(image: *mut CGImage, rect: Rect) -> Result<Raster, String> {
        let image = image.as_ref().ok_or("screen capture returned no image")?;
        if CGImage::width(Some(image)) != rect.width as usize
            || CGImage::height(Some(image)) != rect.height as usize
        {
            return Err("screen capture returned unexpected dimensions".into());
        }
        let mut rgba = vec![0; rect.validate()? * 4];
        let space = CGColorSpace::new_device_rgb().ok_or("cannot create capture color space")?;
        let context = CGBitmapContextCreate(
            rgba.as_mut_ptr().cast::<c_void>(),
            rect.width as usize,
            rect.height as usize,
            8,
            rect.width as usize * 4,
            Some(&space),
            1,
        )
        .ok_or("cannot create capture bitmap")?;
        // CGImage and bitmap storage share row order. Flipping the context
        // would invert previews and global match coordinates.
        CGContext::draw_image(
            Some(&context),
            CGRect::new(
                CGPoint::new(0.0, 0.0),
                CGSize::new(rect.width as f64, rect.height as f64),
            ),
            Some(image),
        );
        drop(context);
        for pixel in rgba.chunks_exact_mut(4) {
            pixel[3] = 255;
        }
        Ok(Raster { rect, rgba })
    }
    enum Message {
        Begin(Rect, usize),
        Piece(Result<Raster, String>),
        Error(String),
    }
    pub fn capture(
        capture: &Capture,
        scope: &Scope,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Raster, String> {
        // SCScreenshotManager was introduced in macOS 14. Refuse older hosts
        // without sending an unavailable selector.
        let supported: bool = unsafe {
            msg_send![SCScreenshotManager::class(), respondsToSelector:objc2::sel!(captureImageWithFilter:configuration:completionHandler:)]
        };
        if !supported {
            return Err("visual capture requires macOS 14 or later".into());
        }
        if !permission(false) {
            return Err(
                "Screen Recording permission is required; use the explicit permission button"
                    .into(),
            );
        }
        let window = if matches!(scope, Scope::Window {}) {
            let CaptureTarget::Macos {
                target:
                    SchemaV2TargetSpec::Window {
                        target: target @ SchemaV2WindowTarget::Macos { window_id, .. },
                    },
            } = &capture.target
            else {
                return Err("choose an exact macOS target window first".into());
            };
            capture.environment.revalidate_target(target.clone())?;
            Some((*window_id, target.clone()))
        } else {
            None
        };
        let scope = scope.clone();
        let window_id = window.as_ref().map(|w| w.0);
        let (tx, rx) = mpsc::channel();
        let completion = RcBlock::new(
            move |content: *mut SCShareableContent, error: *mut NSError| unsafe {
                let Some(content) = content.as_ref() else {
                    let _ = tx.send(Message::Error(if error.is_null() {
                        "screen enumeration returned no content".into()
                    } else {
                        "screen enumeration failed".into()
                    }));
                    return;
                };
                let prepare = (|| -> Result<(), String> {
                    let displays = content.displays();
                    let bounds: Vec<Rect> = displays
                        .iter()
                        .map(|display| rect(display.frame()))
                        .collect::<Result<_, _>>()?;
                    if bounds.is_empty() {
                        return Err("no visible display is available".into());
                    }
                    let x = bounds.iter().map(|r| r.x).min().unwrap();
                    let y = bounds.iter().map(|r| r.y).min().unwrap();
                    let right = bounds
                        .iter()
                        .map(|r| r.x as i64 + r.width as i64)
                        .max()
                        .unwrap();
                    let bottom = bounds
                        .iter()
                        .map(|r| r.y as i64 + r.height as i64)
                        .max()
                        .unwrap();
                    let desktop = Rect {
                        x,
                        y,
                        width: (right - x as i64) as u32,
                        height: (bottom - y as i64) as u32,
                    };
                    desktop.validate()?;
                    let requested = match &scope {
                        Scope::Location { rect } | Scope::Region { rect } => rect.clone(),
                        Scope::Screen {} => desktop.clone(),
                        Scope::Window {} => {
                            let windows = content.windows();
                            let selected = windows
                                .iter()
                                .find(|w| Some(w.windowID()) == window_id && w.isOnScreen())
                                .ok_or("selected window is no longer visible")?;
                            rect(selected.frame())?
                        }
                    };
                    requested.validate()?;
                    if !desktop.contains(&requested) {
                        return Err("capture area extends beyond the visible desktop".into());
                    }
                    let count = bounds
                        .iter()
                        .filter(|r| intersect(r, &requested).is_some())
                        .count();
                    if count == 0 {
                        return Err("capture area has no visible display pixels".into());
                    }
                    tx.send(Message::Begin(requested.clone(), count))
                        .map_err(|_| "capture consumer stopped")?;
                    for (display, bounds) in displays.iter().zip(bounds) {
                        let Some(piece) = intersect(&bounds, &requested) else {
                            continue;
                        };
                        let excluded = NSArray::<SCWindow>::new();
                        let filter = SCContentFilter::initWithDisplay_excludingWindows(
                            SCContentFilter::alloc(),
                            &display,
                            &excluded,
                        );
                        let config = SCStreamConfiguration::new();
                        config.setWidth(piece.width as usize);
                        config.setHeight(piece.height as usize);
                        config.setShowsCursor(false);
                        config.setSourceRect(CGRect::new(
                            CGPoint::new((piece.x - bounds.x) as f64, (piece.y - bounds.y) as f64),
                            CGSize::new(piece.width as f64, piece.height as f64),
                        ));
                        let sender = tx.clone();
                        let block =
                            RcBlock::new(move |image: *mut CGImage, error: *mut NSError| {
                                let result = if error.is_null() {
                                    pixels(image, piece.clone())
                                } else {
                                    Err("screen capture failed; no condition outcome was taken"
                                        .into())
                                };
                                let _ = sender.send(Message::Piece(result));
                            });
                        SCScreenshotManager::captureImageWithFilter_configuration_completionHandler(
                            &filter,
                            &config,
                            Some(&block),
                        );
                    }
                    Ok(())
                })();
                if let Err(error) = prepare {
                    let _ = tx.send(Message::Error(error));
                }
            },
        );
        unsafe {
            SCShareableContent::getShareableContentWithCompletionHandler(&completion);
        }
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut frame: Option<Raster> = None;
        let mut remaining = 0;
        loop {
            if cancelled() {
                return Err("screen capture cancelled".into());
            }
            if Instant::now() >= deadline {
                return Err("screen capture timed out".into());
            }
            match rx.recv_timeout(Duration::from_millis(20)) {
                Ok(Message::Error(e)) => return Err(e),
                Ok(Message::Begin(rect, count)) => {
                    remaining = count;
                    frame = Some(Raster {
                        rgba: vec![0; rect.validate()? * 4],
                        rect,
                    });
                }
                Ok(Message::Piece(piece)) => {
                    let piece = piece?;
                    let output = frame.as_mut().ok_or("capture sequence failed")?;
                    for row in 0..piece.rect.height as usize {
                        let start = ((piece.rect.y - output.rect.y) as usize + row)
                            * output.rect.width as usize
                            * 4
                            + (piece.rect.x - output.rect.x) as usize * 4;
                        let source = row * piece.rect.width as usize * 4;
                        let length = piece.rect.width as usize * 4;
                        output.rgba[start..start + length]
                            .copy_from_slice(&piece.rgba[source..source + length]);
                    }
                    remaining -= 1;
                    if remaining == 0 {
                        break;
                    }
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(_) => return Err("screen capture callback ended unexpectedly".into()),
            }
        }
        if let Some((_, target)) = window {
            capture.environment.revalidate_target(target)?;
        }
        frame.ok_or("screen capture returned no pixels".into())
    }
    #[cfg(test)]
    mod tests {
        use super::*;
        #[test]
        fn bitmap_conversion_preserves_top_row_and_rgb_channels_without_live_capture() {
            unsafe {
                let mut source = vec![255u8, 0, 0, 255, 0, 0, 255, 255];
                let space = CGColorSpace::new_device_rgb().unwrap();
                let context =
                    CGBitmapContextCreate(source.as_mut_ptr().cast(), 1, 2, 8, 4, Some(&space), 1)
                        .unwrap();
                let image =
                    objc2_core_graphics::CGBitmapContextCreateImage(Some(&context)).unwrap();
                let output = pixels(
                    objc2_core_foundation::CFRetained::as_ptr(&image).as_ptr(),
                    Rect {
                        x: 0,
                        y: 0,
                        width: 1,
                        height: 2,
                    },
                )
                .unwrap();
                assert_eq!(output.rgba, source);
            }
        }
    }
}

#[cfg(windows)]
mod native {
    use super::*;
    use crate::model::TargetSpec;
    use std::{mem::size_of, ptr};
    use windows_sys::Win32::{
        Foundation::RECT,
        Graphics::{
            Dwm::{DwmGetWindowAttribute, DWMWA_EXTENDED_FRAME_BOUNDS},
            Gdi::*,
        },
        UI::WindowsAndMessaging::*,
    };
    pub fn permission(_: bool) -> bool {
        true
    }
    unsafe extern "system" fn collect_monitor(
        _: HMONITOR,
        _: HDC,
        bounds: *mut RECT,
        data: isize,
    ) -> i32 {
        if bounds.is_null() {
            return 0;
        }
        let monitors = &mut *(data as *mut Vec<Rect>);
        if monitors.len() >= 64 {
            return 0;
        }
        let bounds = &*bounds;
        monitors.push(Rect {
            x: bounds.left,
            y: bounds.top,
            width: (bounds.right - bounds.left) as u32,
            height: (bounds.bottom - bounds.top) as u32,
        });
        1
    }
    pub fn capture(
        capture: &Capture,
        scope: &Scope,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Raster, String> {
        unsafe {
            let mut monitors = Vec::<Rect>::with_capacity(64);
            if EnumDisplayMonitors(
                ptr::null_mut(),
                ptr::null(),
                Some(collect_monitor),
                &mut monitors as *mut _ as isize,
            ) == 0
                || monitors.is_empty()
            {
                return Err("cannot enumerate visible display bounds".into());
            }
            let desktop = Rect {
                x: GetSystemMetrics(SM_XVIRTUALSCREEN),
                y: GetSystemMetrics(SM_YVIRTUALSCREEN),
                width: GetSystemMetrics(SM_CXVIRTUALSCREEN) as u32,
                height: GetSystemMetrics(SM_CYVIRTUALSCREEN) as u32,
            };
            desktop.validate()?;
            let requested = match scope {
                Scope::Location { rect } | Scope::Region { rect } => rect.clone(),
                Scope::Screen {} => desktop.clone(),
                Scope::Window {} => {
                    let CaptureTarget::Windows {
                        target: target @ TargetSpec::Window { hwnd, .. },
                    } = &capture.target
                    else {
                        return Err("choose an exact Windows target first".into());
                    };
                    if cancelled() {
                        return Err("screen capture cancelled".into());
                    }
                    platform::focus_target(target)?;
                    let mut bounds: RECT = std::mem::zeroed();
                    if IsIconic(*hwnd as _) != 0 || IsWindowVisible(*hwnd as _) == 0 {
                        return Err("selected window is no longer visible".into());
                    }
                    if DwmGetWindowAttribute(
                        *hwnd as _,
                        DWMWA_EXTENDED_FRAME_BOUNDS as u32,
                        (&mut bounds as *mut RECT).cast(),
                        size_of::<RECT>() as u32,
                    ) < 0
                    {
                        return Err("cannot obtain selected window visible bounds".into());
                    }
                    visible_window_capture_rect(
                        (bounds.left, bounds.top, bounds.right, bounds.bottom),
                        &monitors,
                    )?
                }
            };
            let pixels = requested.validate()?;
            if !desktop.contains(&requested) {
                return Err("capture area extends beyond the visible desktop".into());
            }
            if cancelled() {
                return Err("screen capture cancelled".into());
            }
            let screen = GetDC(ptr::null_mut());
            if screen.is_null() {
                return Err("cannot acquire desktop pixels".into());
            }
            let memory = CreateCompatibleDC(screen);
            if memory.is_null() {
                ReleaseDC(ptr::null_mut(), screen);
                return Err("cannot create capture surface".into());
            }
            let mut info: BITMAPINFO = std::mem::zeroed();
            info.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
            info.bmiHeader.biWidth = requested.width as i32;
            info.bmiHeader.biHeight = -(requested.height as i32);
            info.bmiHeader.biPlanes = 1;
            info.bmiHeader.biBitCount = 32;
            info.bmiHeader.biCompression = BI_RGB;
            let mut bits = ptr::null_mut();
            let bitmap =
                CreateDIBSection(screen, &info, DIB_RGB_COLORS, &mut bits, ptr::null_mut(), 0);
            if bitmap.is_null() {
                DeleteDC(memory);
                ReleaseDC(ptr::null_mut(), screen);
                return Err("cannot allocate capture pixels".into());
            }
            let previous = SelectObject(memory, bitmap);
            let succeeded = BitBlt(
                memory,
                0,
                0,
                requested.width as i32,
                requested.height as i32,
                screen,
                requested.x,
                requested.y,
                SRCCOPY | CAPTUREBLT,
            ) != 0;
            // GDI may batch the copy, so finish it before checking. Focusing the
            // target here instead would accept a frame of whatever covered it.
            GdiFlush();
            let target_in_front = match (scope, &capture.target) {
                (Scope::Window {}, CaptureTarget::Windows { target }) => {
                    platform::verify_target_in_front(target)
                }
                _ => Ok(()),
            };
            let mut rgba = if succeeded {
                std::slice::from_raw_parts(bits.cast::<u8>(), pixels * 4).to_vec()
            } else {
                vec![]
            };
            SelectObject(memory, previous);
            DeleteObject(bitmap);
            DeleteDC(memory);
            ReleaseDC(ptr::null_mut(), screen);
            if !succeeded {
                return Err("desktop capture failed".into());
            }
            for (index, pixel) in rgba.chunks_exact_mut(4).enumerate() {
                pixel.swap(0, 2);
                let x = requested.x as i64 + (index % requested.width as usize) as i64;
                let y = requested.y as i64 + (index / requested.width as usize) as i64;
                pixel[3] = if monitors.iter().any(|r| {
                    x >= r.x as i64
                        && y >= r.y as i64
                        && x < r.x as i64 + r.width as i64
                        && y < r.y as i64 + r.height as i64
                }) {
                    255
                } else {
                    0
                };
            }
            if cancelled() {
                return Err("screen capture cancelled".into());
            }
            target_in_front?;
            Ok(Raster {
                rect: requested,
                rgba,
            })
        }
    }
}

#[cfg(test)]
#[allow(clippy::items_after_test_module)]
mod geometry_tests {
    use super::*;

    fn monitor(x: i32, y: i32, width: u32, height: u32) -> Rect {
        Rect {
            x,
            y,
            width,
            height,
        }
    }

    #[test]
    fn maximized_window_and_outer_borders_use_visible_desktop_pixels() {
        let desktop = monitor(0, 0, 1920, 1080);
        assert_eq!(
            visible_window_capture_rect((0, 0, 1920, 1040), std::slice::from_ref(&desktop)).unwrap(),
            monitor(0, 0, 1920, 1040)
        );
        assert_eq!(
            visible_window_capture_rect((-8, -8, 1928, 1088), std::slice::from_ref(&desktop)).unwrap(),
            desktop
        );
    }

    #[test]
    fn partially_offscreen_window_is_clipped_without_coordinate_scaling() {
        assert_eq!(
            visible_window_capture_rect((-200, 100, 800, 1200), &[monitor(0, 0, 1920, 1080)])
                .unwrap(),
            monitor(0, 100, 800, 980)
        );
        assert_eq!(
            visible_window_capture_rect(
                (-2100, -300, -1700, 300),
                &[monitor(-1920, -200, 1920, 1080)]
            )
            .unwrap(),
            monitor(-1920, -200, 220, 500)
        );
    }

    #[test]
    fn disconnected_or_gap_only_window_fails_closed() {
        let monitors = [monitor(-1920, 0, 1920, 1080), monitor(200, 0, 1920, 1080)];
        assert!(visible_window_capture_rect((0, 100, 200, 300), &monitors).is_err());
        assert!(visible_window_capture_rect((3000, 0, 3100, 100), &monitors).is_err());
        assert!(visible_window_capture_rect((0, 0, 100, 100), &[]).is_err());
        assert!(visible_window_capture_rect((100, 0, 0, 100), &monitors).is_err());
    }

    #[test]
    fn spanning_displays_retains_global_bounds() {
        let monitors = [monitor(-1920, 0, 1920, 1080), monitor(200, 0, 1920, 1080)];
        let rect = visible_window_capture_rect((-100, 100, 300, 200), &monitors).unwrap();
        assert_eq!(rect, monitor(-100, 100, 400, 100));
    }
}
#[cfg(not(any(windows, target_os = "macos")))]
mod native {
    use super::*;
    pub fn permission(_: bool) -> bool {
        false
    }
    pub fn capture(_: &Capture, _: &Scope, _: &dyn Fn() -> bool) -> Result<Raster, String> {
        Err("screen capture is unavailable on this platform".into())
    }
}

// Temporary measurement for #262. Removed before review.
#[cfg(all(test, windows))]
mod redraw_probe {
    use super::*;
    use crate::model::TargetSpec;
    use std::{
        ptr::{null, null_mut},
        thread::sleep,
        time::{Duration, Instant},
    };
    use windows_sys::Win32::{
        Foundation::HWND,
        Graphics::Dwm::{DwmFlush, DwmIsCompositionEnabled},
        UI::WindowsAndMessaging::*,
    };

    fn pump(time: Duration) {
        let end = Instant::now() + time;
        unsafe {
            let mut message: MSG = std::mem::zeroed();
            while Instant::now() < end {
                while PeekMessageW(&mut message, null_mut(), 0, 0, PM_REMOVE) != 0 {
                    TranslateMessage(&message);
                    DispatchMessageW(&message);
                }
                sleep(Duration::from_millis(1));
            }
        }
    }
    fn window(style: u32, fill: u32) -> HWND {
        let class: Vec<u16> = "STATIC\0".encode_utf16().collect();
        let hwnd = unsafe {
            CreateWindowExW(
                0,
                class.as_ptr(),
                class.as_ptr(),
                style | WS_VISIBLE | fill,
                100,
                100,
                400,
                300,
                null_mut(),
                null_mut(),
                null_mut(),
                null(),
            )
        };
        assert!(!hwnd.is_null());
        hwnd
    }
    fn spec(hwnd: HWND) -> TargetSpec {
        TargetSpec::Window {
            hwnd: hwnd as isize,
            process_id: std::process::id(),
            exe_name: String::new(),
            exe_path: crate::platform::probe_identity().0,
            process_started_at: crate::platform::probe_identity().1,
            title: "probe".into(),
        }
    }

    #[test]
    fn measure() {
        if std::env::var_os("GITHUB_ACTIONS").is_none() {
            return;
        }
        let mut composed = 0;
        unsafe { DwmIsCompositionEnabled(&mut composed) };
        let mut report = format!("composition={composed}\n");
        for (name, style) in [("popup", WS_POPUP), ("framed", WS_OVERLAPPEDWINDOW)] {
            // 6 is SS_WHITERECT and 4 is SS_BLACKRECT.
            let target = window(style, 6);
            let cover = window(style, 4);
            pump(Duration::from_millis(500));
            let spec = spec(target);
            let capture = Capture {
                environment: Arc::new(platform::Environment),
                target: CaptureTarget::Windows {
                    target: spec.clone(),
                },
            };
            let scope = Scope::Region {
                rect: Rect {
                    x: 250,
                    y: 220,
                    width: 60,
                    height: 60,
                },
            };
            let shows_target = || {
                let frame = capture.capture(&scope, &|| false).unwrap();
                frame.rgba.chunks_exact(4).all(|p| p[0] > 200)
            };
            for flushes in 0..=3 {
                let (mut stale, mut refused, mut not_covered) = (0, 0, 0);
                let mut slowest = Duration::ZERO;
                for _ in 0..100 {
                    unsafe { SetForegroundWindow(cover) };
                    pump(Duration::from_millis(40));
                    if shows_target() {
                        not_covered += 1;
                    }
                    if platform::focus_target(&spec).is_err() {
                        refused += 1;
                        continue;
                    }
                    let start = Instant::now();
                    for _ in 0..flushes {
                        unsafe { DwmFlush() };
                    }
                    slowest = slowest.max(start.elapsed());
                    if !shows_target() {
                        stale += 1;
                    }
                }
                report += &format!("{name} flushes={flushes} stale={stale}/100 refused={refused} not_covered={not_covered} slowest_flush={slowest:?}\n");
            }
            // The production path: focus and copy inside one call.
            let mut stale = 0;
            for _ in 0..100 {
                unsafe { SetForegroundWindow(cover) };
                pump(Duration::from_millis(40));
                let frame = capture.capture(&Scope::Window {}, &|| false);
                match frame {
                    Ok(frame) => {
                        let index = ((frame.rect.height / 2) * frame.rect.width
                            + frame.rect.width / 2) as usize
                            * 4;
                        if frame.rgba[index] < 200 {
                            stale += 1;
                        }
                    }
                    Err(error) => report += &format!("{error}\n"),
                }
            }
            report += &format!("{name} production stale={stale}/100\n");
            // Restoring a minimized target: how long until it is drawn.
            let mut times = vec![];
            for _ in 0..15 {
                unsafe { SetForegroundWindow(cover) };
                unsafe { ShowWindow(target, SW_MINIMIZE) };
                pump(Duration::from_millis(400));
                let _ = platform::focus_target(&spec);
                let start = Instant::now();
                while !shows_target() && start.elapsed() < Duration::from_secs(2) {
                    pump(Duration::from_millis(2));
                }
                times.push(start.elapsed().as_millis());
            }
            report += &format!("{name} restore_ms={times:?}\n");
            unsafe {
                DestroyWindow(target);
                DestroyWindow(cover);
            }
        }
        panic!("PROBE\n{report}");
    }
}
