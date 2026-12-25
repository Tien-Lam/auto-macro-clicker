//! Full-screen picker for a point, an area, a picture or a color. It shows a frozen copy
//! of the desktop, so the pixels a user picks are the ones that were captured.
//! It only reads the pointer and keyboard; it never injects input.
//!
//! All coordinates are desktop pixels, the same ones that recordings, playback
//! and visual conditions use.
use crate::visual::{Rect, Reference};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum PickMode {
    Point,
    Area,
    /// An area with its pixels. They cannot be captured afterwards, because then
    /// the app covers the area again.
    Picture,
    Color,
}
#[cfg_attr(not(any(windows, test)), allow(dead_code))]
impl PickMode {
    fn picks_area(self) -> bool {
        matches!(self, Self::Area | Self::Picture)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
#[cfg_attr(not(any(windows, test)), allow(dead_code))]
pub(crate) enum Selection {
    Point {
        x: i32,
        y: i32,
    },
    Area {
        rect: Rect,
    },
    Picture {
        rect: Rect,
        reference: Reference,
    },
    Color {
        x: i32,
        y: i32,
        red: u8,
        green: u8,
        blue: u8,
    },
}

/// Returns `None` when the user cancels.
#[cfg(windows)]
pub(crate) fn pick(
    app_window: &tauri::WebviewWindow,
    mode: PickMode,
    cancelled: &dyn Fn() -> bool,
) -> Result<Option<Selection>, String> {
    native::pick(app_window, mode, cancelled)
}

#[cfg(not(windows))]
pub(crate) fn pick(
    _app_window: &tauri::WebviewWindow,
    _mode: PickMode,
    _cancelled: &dyn Fn() -> bool,
) -> Result<Option<Selection>, String> {
    Err("picking from the screen is available only on Windows".into())
}

#[cfg(any(windows, test))]
mod session {
    use super::{PickMode, Rect};
    use crate::visual::MAX_REFERENCE_PIXELS;

    pub type Point = (i32, i32);

    /// A press and release this close together is a click, not a drag.
    const DRAG_THRESHOLD: i32 = 4;

    fn right(rect: &Rect) -> i32 {
        (i64::from(rect.x) + i64::from(rect.width)).min(i64::from(i32::MAX)) as i32
    }
    fn bottom(rect: &Rect) -> i32 {
        (i64::from(rect.y) + i64::from(rect.height)).min(i64::from(i32::MAX)) as i32
    }
    fn contains(rect: &Rect, (x, y): Point) -> bool {
        x >= rect.x && y >= rect.y && x < right(rect) && y < bottom(rect)
    }

    /// The nearest pixel that is on a display; displays can leave gaps.
    fn nearest_visible(monitors: &[Rect], point: Point) -> Point {
        monitors
            .iter()
            .map(|monitor| {
                (
                    point.0.clamp(monitor.x, right(monitor) - 1),
                    point.1.clamp(monitor.y, bottom(monitor) - 1),
                )
            })
            .min_by_key(|(x, y)| {
                let dx = i128::from(*x) - i128::from(point.0);
                let dy = i128::from(*y) - i128::from(point.1);
                dx * dx + dy * dy
            })
            .unwrap_or(point)
    }

    #[derive(Clone, Debug, PartialEq, Eq)]
    pub enum Picked {
        Pixel(Point),
        Area(Rect),
    }

    pub struct Session {
        pub mode: PickMode,
        monitors: Vec<Rect>,
        cursor: Point,
        anchor: Option<Point>,
        pressed: bool,
        /// The button that is down now also placed the first corner.
        placing_anchor: bool,
        last_mouse: Option<Point>,
        area_refused: bool,
    }

    impl Session {
        pub fn new(mode: PickMode, monitors: Vec<Rect>, pointer: Point) -> Result<Self, String> {
            if monitors.is_empty() || monitors.iter().any(|m| m.width == 0 || m.height == 0) {
                return Err("no visible display is available".into());
            }
            Ok(Self {
                mode,
                cursor: nearest_visible(&monitors, pointer),
                monitors,
                anchor: None,
                pressed: false,
                placing_anchor: false,
                last_mouse: Some(pointer),
                area_refused: false,
            })
        }

        pub fn cursor(&self) -> Point {
            self.cursor
        }
        /// Stays until the next click or Enter, because a hand on the mouse moves
        /// it before the message can be read.
        pub fn area_refused(&self) -> bool {
            self.area_refused
        }
        pub fn monitor_index(&self) -> usize {
            self.monitors
                .iter()
                .position(|monitor| contains(monitor, self.cursor))
                .unwrap_or(0)
        }

        /// Both corner pixels belong to the area.
        pub fn area(&self) -> Option<Rect> {
            let (ax, ay) = self.anchor?;
            let (cx, cy) = self.cursor;
            Some(Rect {
                x: ax.min(cx),
                y: ay.min(cy),
                width: ax.abs_diff(cx) + 1,
                height: ay.abs_diff(cy) + 1,
            })
        }

        /// Windows also reports the mouse when it has not moved. Those reports
        /// must not undo a move made with the keyboard.
        pub fn mouse_moved(&mut self, point: Point) {
            if self.last_mouse != Some(point) {
                self.last_mouse = Some(point);
                self.move_to(point);
            }
        }

        pub fn move_by(&mut self, dx: i32, dy: i32) {
            self.move_to((
                self.cursor.0.saturating_add(dx),
                self.cursor.1.saturating_add(dy),
            ));
        }

        fn move_to(&mut self, point: Point) {
            self.cursor = nearest_visible(&self.monitors, point);
        }

        pub fn next_monitor(&mut self) {
            let next = &self.monitors[(self.monitor_index() + 1) % self.monitors.len()];
            let center = (
                next.x + (next.width / 2) as i32,
                next.y + (next.height / 2) as i32,
            );
            self.move_to(center);
        }

        pub fn press(&mut self, point: Point) {
            self.last_mouse = Some(point);
            self.move_to(point);
            self.pressed = true;
            self.area_refused = false;
            self.placing_anchor = self.mode.picks_area() && self.anchor.is_none();
            if self.placing_anchor {
                self.anchor = Some(self.cursor);
            }
        }

        pub fn release(&mut self, point: Point) -> Option<Picked> {
            if !std::mem::take(&mut self.pressed) {
                return None;
            }
            self.last_mouse = Some(point);
            self.move_to(point);
            if std::mem::take(&mut self.placing_anchor) {
                let anchor = self.anchor?;
                if anchor.0.abs_diff(self.cursor.0) < DRAG_THRESHOLD as u32
                    && anchor.1.abs_diff(self.cursor.1) < DRAG_THRESHOLD as u32
                {
                    return None;
                }
            }
            let picked = self.finish();
            if picked.is_none() {
                // The next drag marks a new area, not one from the old corner.
                self.anchor = None;
            }
            picked
        }

        /// The keyboard's version of a click. The first corner of a refused area
        /// stays, so that the arrow keys can make the area smaller.
        pub fn confirm(&mut self) -> Option<Picked> {
            if self.mode.picks_area() && self.anchor.is_none() {
                self.anchor = Some(self.cursor);
                return None;
            }
            self.area_refused = false;
            self.finish()
        }

        fn finish(&mut self) -> Option<Picked> {
            if !self.mode.picks_area() {
                return Some(Picked::Pixel(self.cursor));
            }
            let area = self.area()?;
            let fits = area.validate().is_ok_and(|pixels| {
                self.mode != PickMode::Picture || pixels <= MAX_REFERENCE_PIXELS
            });
            if !fits {
                self.area_refused = true;
                return None;
            }
            Some(Picked::Area(area))
        }
    }

    /// Keeps clicks from the windows behind the picker while it is see-through.
    /// A button that went down before is let go normally, so that Windows does
    /// not think that it is still down.
    #[derive(Clone, Copy)]
    pub struct ClickGuard {
        blocked: u8,
    }
    impl ClickGuard {
        pub const fn new() -> Self {
            Self { blocked: 0 }
        }
        /// Whether to keep this press or release. `button` is less than 8.
        pub fn blocks(&mut self, button: u8, down: bool) -> bool {
            let bit = 1 << button;
            let was_blocked = self.blocked & bit != 0;
            if down {
                self.blocked |= bit;
            } else {
                self.blocked &= !bit;
            }
            down || was_blocked
        }
    }

    /// Top-left corner for a panel beside the cursor that stays on its display.
    pub fn panel_origin(cursor: Point, monitor: &Rect, size: (i32, i32), gap: i32) -> Point {
        let place = |at: i32, size: i32, low: i32, high: i32| {
            let after = at + gap;
            let position = if after + size <= high {
                after
            } else {
                at - gap - size
            };
            position.clamp(low, (high - size).max(low))
        };
        (
            place(cursor.0, size.0, monitor.x, right(monitor)),
            place(cursor.1, size.1, monitor.y, bottom(monitor)),
        )
    }

    /// Top-left corner for the instructions, on the half without the cursor.
    pub fn banner_origin(cursor: Point, monitor: &Rect, size: (i32, i32), margin: i32) -> Point {
        let x = monitor.x + ((monitor.width as i32 - size.0) / 2).max(0);
        let y = if cursor.1 - monitor.y >= monitor.height as i32 / 2 {
            monitor.y + margin
        } else {
            bottom(monitor) - margin - size.1
        };
        (x, y)
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        fn rect(x: i32, y: i32, width: u32, height: u32) -> Rect {
            Rect {
                x,
                y,
                width,
                height,
            }
        }
        /// A 4K display left of and above a smaller main display.
        fn displays() -> Vec<Rect> {
            vec![rect(0, 0, 1920, 1080), rect(-3840, -600, 3840, 2160)]
        }
        fn session(mode: PickMode) -> Session {
            Session::new(mode, displays(), (100, 100)).unwrap()
        }

        #[test]
        fn point_uses_unscaled_negative_desktop_pixels() {
            let mut session = session(PickMode::Point);
            session.press((-3840, -600));
            assert_eq!(
                session.release((-3840, -600)),
                Some(Picked::Pixel((-3840, -600)))
            );
        }

        #[test]
        fn drag_across_displays_includes_both_corners() {
            let mut session = session(PickMode::Area);
            session.press((9, 20));
            session.mouse_moved((-50, 5));
            assert_eq!(
                session.release((-90, -79)),
                Some(Picked::Area(rect(-90, -79, 100, 100)))
            );
        }

        #[test]
        fn two_clicks_pick_an_area_and_a_shaky_click_does_not() {
            let mut session = session(PickMode::Area);
            session.press((10, 10));
            assert_eq!(session.release((12, 11)), None);
            session.press((10, 10));
            assert_eq!(
                session.release((10, 10)),
                Some(Picked::Area(rect(10, 10, 1, 1)))
            );
        }

        #[test]
        fn keyboard_picks_an_area_and_survives_repeated_mouse_reports() {
            let mut session = session(PickMode::Area);
            assert_eq!(session.confirm(), None);
            session.move_by(10, 0);
            session.mouse_moved((100, 100));
            session.move_by(0, 5);
            assert_eq!(session.confirm(), Some(Picked::Area(rect(100, 100, 11, 6))));
        }

        #[test]
        fn a_release_without_a_press_picks_nothing() {
            assert_eq!(session(PickMode::Point).release((5, 5)), None);
        }

        #[test]
        fn keyboard_moves_between_displays_but_never_into_a_gap() {
            let mut session = session(PickMode::Point);
            session.move_by(-101, 0);
            assert_eq!(session.cursor(), (-1, 100));
            // Below the main display only the left display has pixels.
            session.move_by(0, 1400);
            assert_eq!(session.cursor(), (-1, 1500));
            session.move_by(10, 0);
            assert_eq!(session.cursor(), (-1, 1500));
            session.next_monitor();
            assert_eq!(session.cursor(), (960, 540));
            session.next_monitor();
            assert_eq!(session.cursor(), (-1920, 480));
        }

        #[test]
        fn a_picture_has_a_smaller_limit_than_an_area() {
            let drag = |mode, to| {
                let mut session = session(mode);
                session.press((0, 0));
                (session.release(to), session.area_refused())
            };
            // 512 x 512 pixels, and one more column.
            assert!(matches!(
                drag(PickMode::Picture, (511, 511)),
                (Some(Picked::Area(_)), false)
            ));
            assert_eq!(drag(PickMode::Picture, (512, 511)), (None, true));
            assert!(drag(PickMode::Area, (512, 511)).0.is_some());
        }

        #[test]
        fn a_guard_blocks_whole_clicks_and_lets_an_earlier_press_go() {
            let mut guard = ClickGuard::new();
            assert!(!guard.blocks(0, false), "pressed before the guard");
            assert!(guard.blocks(0, true));
            assert!(!guard.blocks(1, false));
            assert!(guard.blocks(0, false));
            assert!(!guard.blocks(0, false));
        }

        #[test]
        fn a_drag_after_a_refused_one_marks_a_new_area() {
            let mut session = session(PickMode::Picture);
            session.press((0, 0));
            assert_eq!(session.release((900, 900)), None);
            session.mouse_moved((700, 500));
            assert!(session.area_refused(), "the message can still be read");
            assert_eq!(session.area(), None);
            session.press((700, 500));
            assert!(!session.area_refused());
            assert_eq!(
                session.release((799, 579)),
                Some(Picked::Area(rect(700, 500, 100, 80)))
            );
        }

        #[test]
        fn the_keyboard_can_make_a_refused_area_smaller() {
            let mut session =
                Session::new(PickMode::Area, vec![rect(0, 0, 8000, 4000)], (0, 0)).unwrap();
            assert_eq!(session.confirm(), None);
            session.move_by(7999, 3999);
            assert_eq!(session.confirm(), None);
            assert!(session.area_refused());
            session.move_by(-7900, -3950);
            assert_eq!(session.confirm(), Some(Picked::Area(rect(0, 0, 100, 50))));
            assert!(!session.area_refused());
        }

        #[test]
        fn no_display_is_an_error() {
            assert!(Session::new(PickMode::Point, vec![], (0, 0)).is_err());
        }

        #[test]
        fn panels_stay_on_the_display_and_clear_of_the_cursor() {
            let monitor = rect(-1000, -500, 1000, 500);
            for cursor in [(-1000, -500), (-1, -1), (-500, -250), (-1, -500)] {
                let (x, y) = panel_origin(cursor, &monitor, (140, 180), 20);
                assert!(x >= -1000 && x + 140 <= 0 && y >= -500 && y + 180 <= 0);
                assert!(!contains(&rect(x, y, 140, 180), cursor));
                let (x, y) = banner_origin(cursor, &monitor, (600, 40), 24);
                assert!(x >= -1000 && x + 600 <= 0 && y >= -500 && y + 40 <= 0);
                assert!(!contains(&rect(x, y, 600, 40), cursor));
            }
        }
    }
}

#[cfg(windows)]
mod native {
    use super::{
        session::{banner_origin, panel_origin, ClickGuard, Picked, Point, Session},
        PickMode, Rect, Selection,
    };
    use crate::visual::{Raster, Reference};
    use std::{
        cell::Cell,
        mem::{size_of, zeroed},
        ptr::{null, null_mut},
        time::{Duration, Instant},
    };
    use windows_sys::Win32::{
        Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
        Graphics::{Dwm::DwmFlush, Gdi::*},
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            HiDpi::{
                AreDpiAwarenessContextsEqual, GetDpiForMonitor, GetThreadDpiAwarenessContext,
                SetThreadDpiAwarenessContext, DPI_AWARENESS_CONTEXT,
                DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE, MDT_EFFECTIVE_DPI,
            },
            Input::KeyboardAndMouse::*,
            WindowsAndMessaging::*,
        },
    };

    /// Time for Windows to finish hiding the app and for the windows that it
    /// covered to draw themselves again.
    const SETTLE: Duration = Duration::from_millis(250);
    const FOREGROUND_TIMEOUT: Duration = Duration::from_secs(1);
    /// How long another window must stay in front before the app comes back.
    const SWITCH_SETTLED: Duration = Duration::from_millis(250);
    const SWITCH_TIMEOUT: Duration = Duration::from_secs(10);
    const TICK_MS: u32 = 30;
    /// 256 MB of pixels: more than four 5K displays.
    const MAX_DESKTOP_PIXELS: i64 = 64 * 1024 * 1024;
    const CELLS: i32 = 15;
    const CANCELLED: &str = "screen picker cancelled";
    const FOREGROUND_LOST: &str = "picking stopped because another window came to the front";
    const DISPLAYS_CHANGED: &str = "the displays changed while picking; try again";

    const BLACK: COLORREF = 0x0000_0000;
    const WHITE: COLORREF = 0x00FF_FFFF;
    const PANEL: COLORREF = 0x0020_1A18;
    const ACCENT: COLORREF = 0x00F6_823B;

    /// Without this, Windows could report scaled coordinates to this thread.
    struct DpiAware(DPI_AWARENESS_CONTEXT);
    impl DpiAware {
        fn enter() -> Result<Self, String> {
            let wanted = DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE;
            let guard = Self(unsafe { SetThreadDpiAwarenessContext(wanted) });
            if unsafe { AreDpiAwarenessContextsEqual(GetThreadDpiAwarenessContext(), wanted) } == 0
            {
                return Err("this version of Windows cannot report unscaled pixels".into());
            }
            Ok(guard)
        }
    }
    impl Drop for DpiAware {
        fn drop(&mut self) {
            unsafe { SetThreadDpiAwarenessContext(self.0) };
        }
    }

    /// Hides the app, so that it does not cover what the user wants to pick,
    /// and brings it back however the picker ends.
    ///
    /// Tauri's own `hide` first maximizes a maximized window again, which can
    /// take the foreground from the picker.
    struct HiddenApp {
        app: HWND,
        picker: HWND,
    }
    impl HiddenApp {
        fn hide(app: HWND, picker: HWND) -> Self {
            unsafe { ShowWindow(app, SW_HIDE) };
            Self { app, picker }
        }
    }
    impl Drop for HiddenApp {
        fn drop(&mut self) {
            unsafe {
                if GetForegroundWindow() == self.picker {
                    ShowWindow(self.app, SW_SHOW);
                    SetForegroundWindow(self.app);
                } else {
                    // The user went to another window; leave it in front.
                    ShowWindow(self.app, SW_SHOWNA);
                }
            }
        }
    }

    pub fn pick(
        app_window: &tauri::WebviewWindow,
        mode: PickMode,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Option<Selection>, String> {
        let app = app_window.hwnd().map_err(|error| error.to_string())?;
        pick_over(app.0 as HWND, mode, cancelled)
    }

    fn pick_over(
        app: HWND,
        mode: PickMode,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Option<Selection>, String> {
        let _dpi = DpiAware::enter()?;
        // Take the foreground while this app still has it. Once the app is
        // hidden, Windows may refuse, and clicks would reach other programs.
        let shield = Shield::open(mode)?;
        let hidden = HiddenApp::hide(app, shield.0);
        let result = shield.pick(mode, cancelled);
        if matches!(&result, Err(error) if error == FOREGROUND_LOST) {
            shield.let_switch_finish(cancelled);
        }
        // Show the app while the picker still owns the foreground. Otherwise
        // Windows gives focus to another program.
        drop(hidden);
        drop(shield);
        result
    }

    /// An off-screen bitmap with its own device context.
    struct Surface {
        dc: HDC,
        bitmap: HBITMAP,
        previous: HGDIOBJ,
        bits: *const u8,
    }
    impl Surface {
        fn new(width: i32, height: i32) -> Result<Self, String> {
            unsafe {
                let dc = CreateCompatibleDC(null_mut());
                if dc.is_null() {
                    return Err("cannot create a picker surface".into());
                }
                let mut info: BITMAPINFO = zeroed();
                info.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
                info.bmiHeader.biWidth = width;
                info.bmiHeader.biHeight = -height;
                info.bmiHeader.biPlanes = 1;
                info.bmiHeader.biBitCount = 32;
                info.bmiHeader.biCompression = BI_RGB;
                let mut bits = null_mut();
                let bitmap = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
                if bitmap.is_null() || bits.is_null() {
                    DeleteDC(dc);
                    return Err("cannot allocate picker pixels".into());
                }
                Ok(Self {
                    dc,
                    bitmap,
                    previous: SelectObject(dc, bitmap),
                    bits: bits.cast(),
                })
            }
        }
    }
    impl Drop for Surface {
        fn drop(&mut self) {
            unsafe {
                SelectObject(self.dc, self.previous);
                DeleteObject(self.bitmap);
                DeleteDC(self.dc);
            }
        }
    }

    struct Monitor {
        rect: Rect,
        dpi: i32,
    }

    unsafe extern "system" fn collect_monitor(
        handle: HMONITOR,
        _: HDC,
        bounds: *mut RECT,
        data: LPARAM,
    ) -> i32 {
        let monitors = &mut *(data as *mut Vec<Monitor>);
        let bounds = &*bounds;
        let (mut dpi, mut dpi_y) = (96, 96);
        if GetDpiForMonitor(handle, MDT_EFFECTIVE_DPI, &mut dpi, &mut dpi_y) < 0 {
            dpi = 96;
        }
        monitors.push(Monitor {
            rect: Rect {
                x: bounds.left,
                y: bounds.top,
                width: (bounds.right - bounds.left).max(0) as u32,
                height: (bounds.bottom - bounds.top).max(0) as u32,
            },
            dpi: dpi as i32,
        });
        1
    }

    /// Position and size of the rectangle around every display.
    fn desktop_bounds() -> (i32, i32, i32, i32) {
        unsafe {
            (
                GetSystemMetrics(SM_XVIRTUALSCREEN),
                GetSystemMetrics(SM_YVIRTUALSCREEN),
                GetSystemMetrics(SM_CXVIRTUALSCREEN),
                GetSystemMetrics(SM_CYVIRTUALSCREEN),
            )
        }
    }

    struct Desktop {
        x: i32,
        y: i32,
        width: i32,
        height: i32,
        monitors: Vec<Monitor>,
        surface: Surface,
    }
    impl Desktop {
        fn capture() -> Result<Self, String> {
            unsafe {
                let mut monitors = Vec::<Monitor>::new();
                if EnumDisplayMonitors(
                    null_mut(),
                    null(),
                    Some(collect_monitor),
                    &mut monitors as *mut _ as LPARAM,
                ) == 0
                    || monitors.is_empty()
                {
                    return Err("cannot find the visible displays".into());
                }
                let (x, y, width, height) = desktop_bounds();
                if width <= 0 || height <= 0 {
                    return Err("the desktop has no visible pixels".into());
                }
                if i64::from(width) * i64::from(height) > MAX_DESKTOP_PIXELS {
                    return Err("the desktop is too large for the screen picker".into());
                }
                let surface = Surface::new(width, height)?;
                let screen = GetDC(null_mut());
                if screen.is_null() {
                    return Err("cannot read the desktop".into());
                }
                let copied = BitBlt(
                    surface.dc,
                    0,
                    0,
                    width,
                    height,
                    screen,
                    x,
                    y,
                    SRCCOPY | CAPTUREBLT,
                );
                GdiFlush();
                ReleaseDC(null_mut(), screen);
                if copied == 0 {
                    return Err("cannot copy the desktop".into());
                }
                Ok(Self {
                    x,
                    y,
                    width,
                    height,
                    monitors,
                    surface,
                })
            }
        }

        fn rgb(&self, (x, y): Point) -> (u8, u8, u8) {
            let (column, row) = (x - self.x, y - self.y);
            if column < 0 || row < 0 || column >= self.width || row >= self.height {
                return (0, 0, 0);
            }
            let offset = (row as usize * self.width as usize + column as usize) * 4;
            // The bitmap holds width × height four-byte pixels, stored as BGRX.
            unsafe {
                let pixel = self.surface.bits.add(offset);
                (*pixel.add(2), *pixel.add(1), *pixel)
            }
        }

        fn picture(&self, rect: &Rect) -> Result<Reference, String> {
            let mut rgba = Vec::with_capacity(rect.width as usize * rect.height as usize * 4);
            for row in 0..rect.height as i32 {
                for column in 0..rect.width as i32 {
                    let (red, green, blue) = self.rgb((rect.x + column, rect.y + row));
                    rgba.extend([red, green, blue, 255]);
                }
            }
            Reference::from_raster(Raster {
                rect: rect.clone(),
                rgba,
            })
        }

        fn selection(&self, mode: PickMode, picked: Picked) -> Result<Selection, String> {
            Ok(match picked {
                Picked::Area(rect) if mode == PickMode::Picture => Selection::Picture {
                    reference: self.picture(&rect)?,
                    rect,
                },
                Picked::Area(rect) => Selection::Area { rect },
                Picked::Pixel((x, y)) if mode == PickMode::Color => {
                    let (red, green, blue) = self.rgb((x, y));
                    Selection::Color {
                        x,
                        y,
                        red,
                        green,
                        blue,
                    }
                }
                Picked::Pixel((x, y)) => Selection::Point { x, y },
            })
        }
    }

    #[derive(Clone, Copy)]
    enum WindowEvent {
        Closed,
        DisplaysChanged,
    }
    /// Swallows clicks and scrolls. Windows sends the mouse through a window that
    /// is fully see-through, to whatever is behind it.
    struct MouseShield(HHOOK);
    impl MouseShield {
        fn raise() -> Result<Self, String> {
            CLICK_GUARD.set(ClickGuard::new());
            let hook = unsafe { SetWindowsHookExW(WH_MOUSE_LL, Some(guard_mouse), null_mut(), 0) };
            if hook.is_null() {
                return Err("cannot hold back clicks while copying the desktop".into());
            }
            Ok(Self(hook))
        }
    }
    impl Drop for MouseShield {
        fn drop(&mut self) {
            unsafe {
                // Windows asks the hook while this thread looks for messages, so
                // this answers for the clicks that came during the copy.
                let mut message: MSG = zeroed();
                PeekMessageW(&mut message, null_mut(), 0, 0, PM_NOREMOVE);
                UnhookWindowsHookEx(self.0);
            }
        }
    }

    unsafe extern "system" fn guard_mouse(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        if code == HC_ACTION as i32 {
            // The high word tells the two side buttons apart.
            let data = (*(lparam as *const MSLLHOOKSTRUCT)).mouseData >> 16;
            let side = if data == u32::from(XBUTTON1) { 3 } else { 4 };
            let button = match wparam as u32 {
                WM_LBUTTONDOWN => Some((0, true)),
                WM_LBUTTONUP => Some((0, false)),
                WM_RBUTTONDOWN => Some((1, true)),
                WM_RBUTTONUP => Some((1, false)),
                WM_MBUTTONDOWN => Some((2, true)),
                WM_MBUTTONUP => Some((2, false)),
                WM_XBUTTONDOWN => Some((side, true)),
                WM_XBUTTONUP => Some((side, false)),
                WM_MOUSEWHEEL | WM_MOUSEHWHEEL => return 1,
                _ => None,
            };
            if let Some((button, down)) = button {
                let mut guard = CLICK_GUARD.get();
                let blocks = guard.blocks(button, down);
                CLICK_GUARD.set(guard);
                if blocks {
                    return 1;
                }
            }
        }
        CallNextHookEx(null_mut(), code, wparam, lparam)
    }

    thread_local! {
        // Windows calls the hook on the thread that installed it.
        static CLICK_GUARD: Cell<ClickGuard> = const { Cell::new(ClickGuard::new()) };
        // Windows calls the window procedure on the thread that runs the picker.
        static WINDOW_EVENT: Cell<Option<WindowEvent>> = const { Cell::new(None) };
    }

    unsafe extern "system" fn window_procedure(
        hwnd: HWND,
        message: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        match message {
            WM_CLOSE => {
                WINDOW_EVENT.set(Some(WindowEvent::Closed));
                0
            }
            WM_DISPLAYCHANGE => {
                WINDOW_EVENT.set(Some(WindowEvent::DisplaysChanged));
                0
            }
            // The window covers displays with different scaling and always uses
            // real pixels, so it must not resize to match one of them.
            WM_DPICHANGED => 0,
            WM_ERASEBKGND => 1,
            WM_SETCURSOR => {
                SetCursor(null_mut());
                1
            }
            // Alt alone would open a menu loop and freeze the picker.
            WM_SYSCOMMAND if wparam & 0xFFF0 == SC_KEYMENU as usize => 0,
            _ => DefWindowProcW(hwnd, message, wparam, lparam),
        }
    }

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain([0]).collect()
    }

    fn instructions(mode: PickMode) -> &'static str {
        match mode {
            PickMode::Point => {
                "Click a point.  Arrow keys: move, Shift for 10 pixels.  Tab: next display.  Enter: pick.  Esc: cancel."
            }
            PickMode::Area => {
                "Drag over an area, or click two corners.  Arrow keys: move, Shift for 10 pixels.  Tab: next display.  Enter: set corner.  Esc: cancel."
            }
            PickMode::Picture => {
                "Mark what to look for: drag over it, or click two corners.  Arrow keys: move, Shift for 10 pixels.  Tab: next display.  Enter: set corner.  Esc: cancel."
            }
            PickMode::Color => {
                "Click a color.  Arrow keys: move, Shift for 10 pixels.  Tab: next display.  Enter: pick.  Esc: cancel."
            }
        }
    }

    fn expand(rect: RECT, by: i32) -> RECT {
        RECT {
            left: rect.left - by,
            top: rect.top - by,
            right: rect.right + by,
            bottom: rect.bottom + by,
        }
    }

    struct Layout {
        dpi: i32,
        crosshair: RECT,
        panel: RECT,
        banner: RECT,
        area: Option<RECT>,
    }

    /// The picker's window. It starts out all but invisible: it already takes
    /// the mouse and keyboard while the desktop behind it can still change.
    struct Shield(HWND);
    impl Drop for Shield {
        fn drop(&mut self) {
            unsafe { DestroyWindow(self.0) };
        }
    }
    impl Shield {
        fn open(mode: PickMode) -> Result<Self, String> {
            unsafe {
                let class = wide("AutoMacroClickerScreenPicker");
                let title = wide(instructions(mode));
                let instance = GetModuleHandleW(null());
                let mut definition: WNDCLASSEXW = zeroed();
                definition.cbSize = size_of::<WNDCLASSEXW>() as u32;
                definition.lpfnWndProc = Some(window_procedure);
                definition.hInstance = instance;
                definition.lpszClassName = class.as_ptr();
                // Fails harmlessly when an earlier pick registered the class.
                RegisterClassExW(&definition);
                WINDOW_EVENT.set(None);
                let (x, y, width, height) = desktop_bounds();
                let hwnd = CreateWindowExW(
                    WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_LAYERED,
                    class.as_ptr(),
                    title.as_ptr(),
                    WS_POPUP,
                    x,
                    y,
                    width,
                    height,
                    null_mut(),
                    null_mut(),
                    instance,
                    null(),
                );
                if hwnd.is_null() {
                    return Err(format!(
                        "cannot open the screen picker: {}",
                        std::io::Error::last_os_error()
                    ));
                }
                let shield = Self(hwnd);
                // Windows sends the mouse through a window with opacity 0.
                set_opacity(hwnd, 1)?;
                if SetTimer(hwnd, 1, TICK_MS, None) == 0 {
                    return Err("cannot watch for the emergency stop while picking".into());
                }
                ShowWindow(hwnd, SW_SHOW);
                SetForegroundWindow(hwnd);
                let deadline = Instant::now() + FOREGROUND_TIMEOUT;
                while GetForegroundWindow() != hwnd {
                    if Instant::now() >= deadline {
                        return Err(
                            "Windows did not let the screen picker come to the front; try again"
                                .into(),
                        );
                    }
                    shield.next_message()?;
                }
                Ok(shield)
            }
        }

        fn pick(
            &self,
            mode: PickMode,
            cancelled: &dyn Fn() -> bool,
        ) -> Result<Option<Selection>, String> {
            if !self.wait(SETTLE, cancelled)? {
                return Ok(None);
            }
            let desktop = self.capture()?;
            Overlay {
                hwnd: self.0,
                desktop: &desktop,
                mode,
            }
            .run(cancelled)
        }

        /// Alt+Tab passes through moments without a foreground window. If the
        /// app came back or this window closed then, Windows could activate the
        /// app instead of the window that the user chose.
        fn let_switch_finish(&self, cancelled: &dyn Fn() -> bool) {
            // Uncover the desktop, so that the user sees where they are going.
            let _ = set_opacity(self.0, 0);
            let started = Instant::now();
            let mut switch = WindowSwitch::new(started);
            loop {
                let foreground = unsafe { GetForegroundWindow() } as isize;
                let choosing = unsafe { GetAsyncKeyState(VK_MENU as i32) } < 0;
                if switch.finished(Instant::now(), foreground, choosing)
                    || started.elapsed() >= SWITCH_TIMEOUT
                    || cancelled()
                    || self.next_message().is_err()
                {
                    return;
                }
            }
        }

        /// Discards input, because there is nothing to pick from yet. Returns
        /// `false` when the window was closed.
        fn wait(&self, time: Duration, cancelled: &dyn Fn() -> bool) -> Result<bool, String> {
            let deadline = Instant::now() + time;
            while Instant::now() < deadline {
                self.next_message()?;
                if !still_open(self.0, cancelled)? {
                    return Ok(false);
                }
            }
            Ok(true)
        }

        /// The timer keeps this from blocking for longer than one tick.
        fn next_message(&self) -> Result<(), String> {
            unsafe {
                let mut message: MSG = zeroed();
                if GetMessageW(&mut message, null_mut(), 0, 0) <= 0 {
                    return Err("the screen picker stopped unexpectedly".into());
                }
                DispatchMessageW(&message);
            }
            Ok(())
        }

        /// Copies the desktop without this window.
        fn capture(&self) -> Result<Desktop, String> {
            let bounds = desktop_bounds();
            let mouse = MouseShield::raise()?;
            set_opacity(self.0, 0)?;
            // The first flush can finish a frame that began before the change.
            unsafe {
                DwmFlush();
                DwmFlush();
            }
            let desktop = Desktop::capture();
            set_opacity(self.0, 1)?;
            drop(mouse);
            let desktop = desktop?;
            if bounds != (desktop.x, desktop.y, desktop.width, desktop.height) {
                return Err(DISPLAYS_CHANGED.into());
            }
            Ok(desktop)
        }
    }

    fn set_opacity(hwnd: HWND, opacity: u8) -> Result<(), String> {
        if unsafe { SetLayeredWindowAttributes(hwnd, 0, opacity, LWA_ALPHA) } == 0 {
            return Err("cannot show the screen picker".into());
        }
        Ok(())
    }

    /// Decides when Windows has finished moving to another window.
    struct WindowSwitch {
        foreground: isize,
        since: Instant,
    }
    impl WindowSwitch {
        fn new(now: Instant) -> Self {
            Self {
                foreground: 0,
                since: now,
            }
        }
        /// `choosing` is true while Alt still holds the window list open.
        fn finished(&mut self, now: Instant, foreground: isize, choosing: bool) -> bool {
            if choosing || foreground == 0 || foreground != self.foreground {
                self.foreground = foreground;
                self.since = now;
                return false;
            }
            now.duration_since(self.since) >= SWITCH_SETTLED
        }
    }

    /// `false` when the user closed the picker, an error when it must stop.
    fn still_open(hwnd: HWND, cancelled: &dyn Fn() -> bool) -> Result<bool, String> {
        if cancelled() {
            return Err(CANCELLED.into());
        }
        match WINDOW_EVENT.take() {
            Some(WindowEvent::Closed) => return Ok(false),
            Some(WindowEvent::DisplaysChanged) => return Err(DISPLAYS_CHANGED.into()),
            None => {}
        }
        if unsafe { GetForegroundWindow() } != hwnd {
            return Err(FOREGROUND_LOST.into());
        }
        Ok(true)
    }

    struct Overlay<'a> {
        hwnd: HWND,
        desktop: &'a Desktop,
        mode: PickMode,
    }
    impl Overlay<'_> {
        fn run(&self, cancelled: &dyn Fn() -> bool) -> Result<Option<Selection>, String> {
            let mut pointer = POINT { x: 0, y: 0 };
            unsafe { GetCursorPos(&mut pointer) };
            let mut session = Session::new(
                self.mode,
                self.desktop
                    .monitors
                    .iter()
                    .map(|m| m.rect.clone())
                    .collect(),
                (pointer.x, pointer.y),
            )?;
            // Draw first, so that the window does not appear black.
            unsafe { InvalidateRect(self.hwnd, null(), 0) };
            self.paint(&session);
            set_opacity(self.hwnd, 255)?;
            // Keys act when released. The key-up would otherwise reach the app
            // window, where Enter reopens the picker and Esc closes the editor.
            let mut held_key = None;
            loop {
                let mut message: MSG = unsafe { zeroed() };
                if unsafe { GetMessageW(&mut message, null_mut(), 0, 0) } <= 0 {
                    return Err("the screen picker stopped unexpectedly".into());
                }
                if !still_open(self.hwnd, cancelled)? {
                    return Ok(None);
                }
                if message.hwnd != self.hwnd {
                    unsafe { DispatchMessageW(&message) };
                    continue;
                }
                let before = self.layout(&session);
                let key = message.wParam as VIRTUAL_KEY;
                let picked = match message.message {
                    WM_PAINT => {
                        self.paint(&session);
                        continue;
                    }
                    WM_MOUSEMOVE => {
                        session.mouse_moved(self.mouse_point(message.lParam));
                        None
                    }
                    WM_LBUTTONDOWN => {
                        unsafe { SetCapture(self.hwnd) };
                        session.press(self.mouse_point(message.lParam));
                        None
                    }
                    WM_LBUTTONUP => {
                        unsafe { ReleaseCapture() };
                        session.release(self.mouse_point(message.lParam))
                    }
                    WM_KEYDOWN => {
                        let step = if unsafe { GetKeyState(VK_SHIFT as i32) } < 0 {
                            10
                        } else {
                            1
                        };
                        match key {
                            VK_LEFT => session.move_by(-step, 0),
                            VK_RIGHT => session.move_by(step, 0),
                            VK_UP => session.move_by(0, -step),
                            VK_DOWN => session.move_by(0, step),
                            VK_TAB => session.next_monitor(),
                            // A repeat can belong to the key press that opened
                            // the picker.
                            VK_RETURN | VK_SPACE | VK_ESCAPE if message.lParam & (1 << 30) == 0 => {
                                held_key = Some(key)
                            }
                            _ => {}
                        }
                        None
                    }
                    WM_KEYUP if held_key == Some(key) => {
                        held_key = None;
                        if key == VK_ESCAPE {
                            return Ok(None);
                        }
                        session.confirm()
                    }
                    _ => {
                        unsafe { DispatchMessageW(&message) };
                        continue;
                    }
                };
                if let Some(picked) = picked {
                    return self.desktop.selection(self.mode, picked).map(Some);
                }
                self.invalidate(&before);
                self.invalidate(&self.layout(&session));
            }
        }

        /// Mouse messages carry signed window coordinates.
        fn mouse_point(&self, lparam: LPARAM) -> Point {
            (
                self.desktop.x + i32::from(lparam as i16),
                self.desktop.y + i32::from((lparam >> 16) as i16),
            )
        }

        fn to_window(&self, rect: &Rect) -> RECT {
            let left = rect.x - self.desktop.x;
            let top = rect.y - self.desktop.y;
            RECT {
                left,
                top,
                right: left + rect.width as i32,
                bottom: top + rect.height as i32,
            }
        }

        fn layout(&self, session: &Session) -> Layout {
            let Monitor { rect, dpi } = &self.desktop.monitors[session.monitor_index()];
            let px = |value: i32| value * dpi / 96;
            let place = |(x, y): Point, (width, height): (i32, i32)| {
                self.to_window(&Rect {
                    x,
                    y,
                    width: width as u32,
                    height: height as u32,
                })
            };
            let cursor = session.cursor();
            let lines = if self.mode == PickMode::Point { 1 } else { 2 };
            let panel = (
                CELLS * px(10) + 2 * px(6),
                CELLS * px(10) + 3 * px(6) + lines * px(20),
            );
            let banner = (px(960).min(rect.width as i32), px(60));
            Layout {
                dpi: *dpi,
                crosshair: place(
                    (cursor.0 - px(14), cursor.1 - px(14)),
                    (px(28) + 1, px(28) + 1),
                ),
                panel: place(panel_origin(cursor, rect, panel, px(24)), panel),
                banner: place(banner_origin(cursor, rect, banner, px(24)), banner),
                area: session.area().map(|area| self.to_window(&area)),
            }
        }

        fn invalidate(&self, layout: &Layout) {
            let area = layout.area.map(|area| expand(area, 2));
            for rect in [
                Some(layout.crosshair),
                Some(layout.panel),
                Some(layout.banner),
                area,
            ]
            .iter()
            .flatten()
            {
                unsafe { InvalidateRect(self.hwnd, rect, 0) };
            }
        }

        fn paint(&self, session: &Session) {
            unsafe {
                let mut paint: PAINTSTRUCT = zeroed();
                let window = BeginPaint(self.hwnd, &mut paint);
                let RECT {
                    left,
                    top,
                    right,
                    bottom,
                } = paint.rcPaint;
                let (width, height) = (right - left, bottom - top);
                if !window.is_null() && width > 0 && height > 0 {
                    // Draw off screen first, so that the picker does not flicker.
                    if let Ok(buffer) = Surface::new(width, height) {
                        SetViewportOrgEx(buffer.dc, -left, -top, null_mut());
                        BitBlt(
                            buffer.dc,
                            left,
                            top,
                            width,
                            height,
                            self.desktop.surface.dc,
                            left,
                            top,
                            SRCCOPY,
                        );
                        self.draw(buffer.dc, session);
                        BitBlt(
                            window, left, top, width, height, buffer.dc, left, top, SRCCOPY,
                        );
                    }
                }
                EndPaint(self.hwnd, &paint);
            }
        }

        unsafe fn draw(&self, dc: HDC, session: &Session) {
            let layout = self.layout(session);
            let px = |value: i32| value * layout.dpi / 96;
            for monitor in &self.desktop.monitors {
                let edge = self.to_window(&monitor.rect);
                for inset in 0..(3 * monitor.dpi / 96) {
                    frame(dc, expand(edge, -inset), ACCENT);
                }
            }
            if let Some(area) = layout.area {
                // Outside the area, so that every selected pixel stays visible.
                frame(dc, expand(area, 1), BLACK);
                frame(dc, expand(area, 2), WHITE);
            }
            let (x, y) = (
                session.cursor().0 - self.desktop.x,
                session.cursor().1 - self.desktop.y,
            );
            for (thickness, color) in [(1, BLACK), (0, WHITE)] {
                for (from, to) in [(-px(13), -px(4)), (px(4), px(13))] {
                    let bar = |left, top, right, bottom| RECT {
                        left: left - thickness,
                        top: top - thickness,
                        right: right + 1 + thickness,
                        bottom: bottom + 1 + thickness,
                    };
                    fill(dc, bar(x + from, y, x + to, y), color);
                    fill(dc, bar(x, y + from, x, y + to), color);
                }
            }
            self.draw_panel(dc, session, &layout);
            fill(dc, layout.banner, PANEL);
            frame(dc, layout.banner, ACCENT);
            let text = if session.area_refused() && self.mode == PickMode::Picture {
                "That picture is too large. Mark one of up to 262,144 pixels, such as 512 by 512.  Esc: cancel."
            } else if session.area_refused() {
                "That area is too large. Pick one of up to 16,000,000 pixels.  Esc: cancel."
            } else {
                instructions(self.mode)
            };
            draw_text(
                dc,
                text,
                expand(layout.banner, -px(8)),
                px(15),
                DT_CENTER | DT_WORDBREAK,
            );
        }

        unsafe fn draw_panel(&self, dc: HDC, session: &Session, layout: &Layout) {
            let px = |value: i32| value * layout.dpi / 96;
            let (panel, pad, cell) = (layout.panel, px(6), px(10));
            fill(dc, panel, PANEL);
            frame(dc, panel, WHITE);
            let (cursor_x, cursor_y) = session.cursor();
            for row in 0..CELLS {
                for column in 0..CELLS {
                    let left = panel.left + pad + column * cell;
                    let top = panel.top + pad + row * cell;
                    let (red, green, blue) = self
                        .desktop
                        .rgb((cursor_x + column - CELLS / 2, cursor_y + row - CELLS / 2));
                    fill(
                        dc,
                        RECT {
                            left,
                            top,
                            right: left + cell,
                            bottom: top + cell,
                        },
                        u32::from(red) | u32::from(green) << 8 | u32::from(blue) << 16,
                    );
                }
            }
            let left = panel.left + pad + CELLS / 2 * cell;
            let top = panel.top + pad + CELLS / 2 * cell;
            let center = RECT {
                left,
                top,
                right: left + cell,
                bottom: top + cell,
            };
            frame(dc, expand(center, 1), BLACK);
            frame(dc, expand(center, 2), WHITE);

            let line = |index: i32| {
                let top = panel.top + 2 * pad + CELLS * cell + index * px(20);
                RECT {
                    left: panel.left + pad,
                    top,
                    right: panel.right - pad,
                    bottom: top + px(20),
                }
            };
            let style = DT_CENTER | DT_SINGLELINE | DT_VCENTER;
            draw_text(
                dc,
                &format!("X {cursor_x}   Y {cursor_y}"),
                line(0),
                px(14),
                style,
            );
            let detail = match self.mode {
                PickMode::Point => return,
                PickMode::Area | PickMode::Picture => {
                    session.area().map_or("Set first corner".into(), |area| {
                        format!("{} × {}", area.width, area.height)
                    })
                }
                PickMode::Color => {
                    let (red, green, blue) = self.desktop.rgb((cursor_x, cursor_y));
                    format!("#{red:02X}{green:02X}{blue:02X}")
                }
            };
            draw_text(dc, &detail, line(1), px(14), style);
        }
    }

    unsafe fn fill(dc: HDC, rect: RECT, color: COLORREF) {
        SetDCBrushColor(dc, color);
        FillRect(dc, &rect, GetStockObject(DC_BRUSH));
    }
    unsafe fn frame(dc: HDC, rect: RECT, color: COLORREF) {
        SetDCBrushColor(dc, color);
        FrameRect(dc, &rect, GetStockObject(DC_BRUSH));
    }
    unsafe fn draw_text(dc: HDC, text: &str, mut rect: RECT, height: i32, style: u32) {
        let face = wide("Segoe UI");
        let font = CreateFontW(
            -height,
            0,
            0,
            0,
            FW_NORMAL as i32,
            0,
            0,
            0,
            DEFAULT_CHARSET as u32,
            OUT_DEFAULT_PRECIS as u32,
            CLIP_DEFAULT_PRECIS as u32,
            CLEARTYPE_QUALITY as u32,
            0,
            face.as_ptr(),
        );
        let previous = SelectObject(dc, font);
        SetBkMode(dc, TRANSPARENT as i32);
        SetTextColor(dc, WHITE);
        let text: Vec<u16> = text.encode_utf16().collect();
        if style & DT_WORDBREAK != 0 {
            // DrawText centers only single lines vertically.
            let mut needed = rect;
            let format = style | DT_NOPREFIX | DT_CALCRECT;
            DrawTextW(dc, text.as_ptr(), text.len() as i32, &mut needed, format);
            rect.top += ((rect.bottom - needed.bottom) / 2).max(0);
        }
        DrawTextW(
            dc,
            text.as_ptr(),
            text.len() as i32,
            &mut rect,
            style | DT_NOPREFIX,
        );
        SelectObject(dc, previous);
        DeleteObject(font);
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use std::{
            io::Write,
            sync::{Mutex, MutexGuard},
        };

        /// Each picker needs the foreground, so only one can be open.
        static ONE_PICKER: Mutex<()> = Mutex::new(());

        /// A window in front, as the app is when the user asks for a pick.
        struct InFront {
            window: HWND,
            _only: MutexGuard<'static, ()>,
        }
        impl Drop for InFront {
            fn drop(&mut self) {
                unsafe { DestroyWindow(self.window) };
            }
        }
        /// `None` when Windows refuses the foreground, as it can for tests that
        /// a background program started. The test is then skipped, but never in CI.
        fn in_front() -> Option<InFront> {
            let only = ONE_PICKER.lock().unwrap_or_else(|error| error.into_inner());
            let front = InFront {
                window: plain_window(WS_MAXIMIZE),
                _only: only,
            };
            unsafe { SetForegroundWindow(front.window) };
            // Opening a window can change the foreground more than once.
            let mut switch = WindowSwitch::new(Instant::now());
            let deadline = Instant::now() + FOREGROUND_TIMEOUT;
            loop {
                let foreground = unsafe { GetForegroundWindow() };
                if switch.finished(Instant::now(), foreground as isize, false)
                    && foreground == front.window
                {
                    return Some(front);
                }
                if Instant::now() >= deadline {
                    assert!(
                        std::env::var_os("CI").is_none(),
                        "CI must run the picker tests, but Windows refused the foreground"
                    );
                    // Written directly, because Cargo hides the output of passing tests.
                    let _ = std::io::stderr().write_all(
                        b"SKIPPED a screen picker test: Windows refused the foreground\n",
                    );
                    return None;
                }
                unsafe {
                    let mut message: MSG = zeroed();
                    while PeekMessageW(&mut message, null_mut(), 0, 0, PM_REMOVE) != 0 {
                        DispatchMessageW(&message);
                    }
                }
                std::thread::sleep(Duration::from_millis(10));
            }
        }

        /// Opens the real window and sends it messages. No input is injected.
        fn drive(
            mode: PickMode,
            messages: &[(u32, usize, Point)],
            cancelled: &dyn Fn() -> bool,
        ) -> (Desktop, Result<Option<Selection>, String>) {
            let _dpi = DpiAware::enter().unwrap();
            let shield = Shield::open(mode).unwrap();
            let desktop = shield.capture().unwrap();
            for (message, wparam, (x, y)) in messages {
                let lparam = (*x & 0xFFFF) | (*y << 16);
                unsafe { PostMessageW(shield.0, *message, *wparam, lparam as LPARAM) };
            }
            let result = Overlay {
                hwnd: shield.0,
                desktop: &desktop,
                mode,
            }
            .run(cancelled);
            drop(shield);
            (desktop, result)
        }
        fn running() -> bool {
            false
        }

        #[test]
        fn window_messages_pick_desktop_pixels() {
            let Some(_front) = in_front() else { return };
            let (desktop, result) = drive(
                PickMode::Area,
                &[
                    (WM_LBUTTONDOWN, 0, (30, 20)),
                    (WM_MOUSEMOVE, 0, (60, 50)),
                    (WM_LBUTTONUP, 0, (89, 59)),
                ],
                &running,
            );
            assert_eq!(
                result.unwrap(),
                Some(Selection::Area {
                    rect: Rect {
                        x: desktop.x + 30,
                        y: desktop.y + 20,
                        width: 60,
                        height: 40,
                    }
                })
            );
            let (desktop, result) = drive(
                PickMode::Picture,
                &[(WM_LBUTTONDOWN, 0, (30, 20)), (WM_LBUTTONUP, 0, (89, 59))],
                &running,
            );
            let Some(Selection::Picture { rect, reference }) = result.unwrap() else {
                panic!("a picture was picked");
            };
            let pixels = reference.decode().unwrap().rgba;
            assert_eq!((reference.width, reference.height), (60, 40));
            for (at, (column, row)) in [(0, (0, 0)), (61, (1, 1)), (60 * 40 - 1, (59, 39))] {
                let (red, green, blue) = desktop.rgb((rect.x + column, rect.y + row));
                assert_eq!(pixels[at * 4..][..4], [red, green, blue, 255]);
            }
            let (desktop, result) = drive(
                PickMode::Color,
                &[(WM_LBUTTONDOWN, 0, (30, 20)), (WM_LBUTTONUP, 0, (30, 20))],
                &running,
            );
            let (x, y) = (desktop.x + 30, desktop.y + 20);
            let (red, green, blue) = desktop.rgb((x, y));
            assert_eq!(
                result.unwrap(),
                Some(Selection::Color {
                    x,
                    y,
                    red,
                    green,
                    blue
                })
            );
        }

        #[test]
        fn escape_cancels_when_released() {
            let Some(_front) = in_front() else { return };
            let escape = VK_ESCAPE as usize;
            let (_, result) = drive(
                PickMode::Point,
                &[(WM_KEYDOWN, escape, (0, 0)), (WM_KEYUP, escape, (0, 0))],
                &running,
            );
            assert_eq!(result.unwrap(), None);
        }

        #[test]
        fn emergency_stop_closes_an_open_picker_before_it_returns_a_pick() {
            let Some(_front) = in_front() else { return };
            let (_, result) = drive(
                PickMode::Point,
                &[(WM_LBUTTONDOWN, 0, (5, 5)), (WM_LBUTTONUP, 0, (5, 5))],
                &|| true,
            );
            assert_eq!(result.unwrap_err(), CANCELLED);
        }

        #[test]
        fn emergency_stop_closes_an_idle_picker_and_the_wait_before_it() {
            let Some(_front) = in_front() else { return };
            let started = Instant::now();
            let stop = || started.elapsed() > Duration::from_millis(200);
            assert_eq!(drive(PickMode::Point, &[], &stop).1.unwrap_err(), CANCELLED);
            let shield = Shield::open(PickMode::Point).unwrap();
            assert_eq!(shield.wait(SETTLE, &stop).unwrap_err(), CANCELLED);
        }

        #[test]
        fn input_before_the_picture_is_ready_picks_nothing() {
            let Some(_front) = in_front() else { return };
            let shield = Shield::open(PickMode::Point).unwrap();
            unsafe { PostMessageW(shield.0, WM_LBUTTONDOWN, 0, 0) };
            assert_eq!(shield.wait(SETTLE, &running), Ok(true));
            let desktop = shield.capture().unwrap();
            for (message, key) in [(WM_LBUTTONUP, 0), (WM_CLOSE, 0)] {
                unsafe { PostMessageW(shield.0, message, key, 0) };
            }
            let overlay = Overlay {
                hwnd: shield.0,
                desktop: &desktop,
                mode: PickMode::Point,
            };
            assert_eq!(overlay.run(&running), Ok(None));
        }

        fn plain_window(style: WINDOW_STYLE) -> HWND {
            let class = wide("STATIC");
            let window = unsafe {
                CreateWindowExW(
                    0,
                    class.as_ptr(),
                    class.as_ptr(),
                    WS_OVERLAPPEDWINDOW | WS_VISIBLE | style,
                    0,
                    0,
                    300,
                    200,
                    null_mut(),
                    null_mut(),
                    null_mut(),
                    null(),
                )
            };
            assert!(!window.is_null());
            window
        }

        #[test]
        fn a_switch_is_finished_once_one_window_stays_in_front() {
            let start = Instant::now();
            let at = |ms| start + Duration::from_millis(ms);
            let mut switch = WindowSwitch::new(start);
            // No window, then the window list, then the window the user chose.
            assert!(!switch.finished(at(30), 0, false));
            assert!(!switch.finished(at(400), 0, false));
            assert!(!switch.finished(at(430), 7, true));
            assert!(!switch.finished(at(3000), 7, true));
            assert!(!switch.finished(at(3030), 8, false));
            assert!(!switch.finished(at(3270), 8, false));
            assert!(switch.finished(at(3280), 8, false));
        }

        #[test]
        fn the_window_the_user_switches_to_stays_in_front() {
            let Some(_front) = in_front() else { return };
            let other = plain_window(0);
            let app = plain_window(0);
            let started = Instant::now();
            let switched = Cell::new(false);
            let switch_away = || {
                if started.elapsed() > SETTLE * 2 && !switched.replace(true) {
                    unsafe { SetForegroundWindow(other) };
                }
                false
            };
            let result = pick_over(app, PickMode::Point, &switch_away);
            let foreground = unsafe { GetForegroundWindow() };
            let visible = unsafe { IsWindowVisible(app) };
            unsafe {
                DestroyWindow(app);
                DestroyWindow(other);
            }
            assert_eq!(result.unwrap_err(), FOREGROUND_LOST);
            assert_eq!(foreground, other);
            assert_ne!(visible, 0);
        }

        #[test]
        fn a_maximized_app_window_is_hidden_and_restored_around_a_pick() {
            let Some(_front) = in_front() else { return };
            let app = plain_window(WS_MAXIMIZE);
            let shield = Shield::open(PickMode::Point).unwrap();
            let hidden = HiddenApp::hide(app, shield.0);
            assert_eq!(unsafe { IsWindowVisible(app) }, 0);
            assert_eq!(shield.wait(SETTLE, &running), Ok(true));
            drop(hidden);
            drop(shield);
            let (visible, maximized) = unsafe { (IsWindowVisible(app), IsZoomed(app)) };
            let foreground = unsafe { GetForegroundWindow() };
            unsafe { DestroyWindow(app) };
            assert!(visible != 0 && maximized != 0);
            assert_eq!(foreground, app);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selections_match_the_renderer_contract() {
        let json = |selection| serde_json::to_value(selection).unwrap();
        assert_eq!(
            json(Selection::Point { x: -5, y: 7 }),
            serde_json::json!({ "kind": "point", "x": -5, "y": 7 })
        );
        assert_eq!(
            json(Selection::Area {
                rect: Rect {
                    x: -5,
                    y: 7,
                    width: 2,
                    height: 3
                }
            }),
            serde_json::json!({ "kind": "area", "rect": { "x": -5, "y": 7, "width": 2, "height": 3 } })
        );
        assert_eq!(
            json(Selection::Picture {
                rect: Rect {
                    x: -5,
                    y: 7,
                    width: 1,
                    height: 1
                },
                reference: Reference {
                    width: 1,
                    height: 1,
                    rgba_base64: "AQID/w==".into()
                }
            }),
            serde_json::json!({
                "kind": "picture",
                "rect": { "x": -5, "y": 7, "width": 1, "height": 1 },
                "reference": { "width": 1, "height": 1, "rgbaBase64": "AQID/w==" }
            })
        );
        assert_eq!(
            json(Selection::Color {
                x: 1,
                y: 2,
                red: 3,
                green: 4,
                blue: 5
            }),
            serde_json::json!({ "kind": "color", "x": 1, "y": 2, "red": 3, "green": 4, "blue": 5 })
        );
        assert!(serde_json::from_str::<PickMode>("\"window\"").is_err());
    }
}
