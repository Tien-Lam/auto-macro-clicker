//! Throwaway prototype: can a floating Stop bar be clicked without taking focus
//! from the window that a macro is playing into?
//!
//!   auto <native|webview> <output folder> [mode...]   scripted trial
//!   interactive <native|webview>                      try it by hand
//!   ask                                               request the Mac permissions
//!   target <mode> <log file>                          the stand-in target window
mod harness;
#[cfg(target_os = "macos")]
#[path = "mac.rs"]
mod os;
#[cfg(windows)]
#[path = "win.rs"]
mod os;

use std::{
    path::PathBuf,
    sync::atomic::{AtomicU32, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

/// Bar size in logical pixels: a grip, a label and a Stop button.
pub const BAR_SIZE: (i32, i32) = (260, 44);
pub const GRIP_WIDTH: i32 = 60;
pub const STOP_WIDTH: i32 = 100;
/// The Stop button's color, looked for in screenshots.
pub const STOP_RGB: (u8, u8, u8) = (0xd9, 0x2d, 0x20);

pub static STOPS: AtomicU32 = AtomicU32::new(0);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// A bar drawn with the system's own window functions.
    Native,
    /// A Tauri window like the rest of the app.
    Webview,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

impl Rect {
    pub fn contains(&self, (x, y): (i32, i32)) -> bool {
        x >= self.x && y >= self.y && x < self.x + self.width && y < self.y + self.height
    }
    /// A point given in the bar's logical pixels.
    pub fn at(&self, x: i32, y: i32) -> (i32, i32) {
        (
            self.x + x * self.width / BAR_SIZE.0,
            self.y + y * self.height / BAR_SIZE.1,
        )
    }
}

pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |time| time.as_millis() as u64)
}

pub fn count_stop() {
    STOPS.fetch_add(1, Ordering::SeqCst);
}

#[tauri::command]
fn stop_pressed() {
    count_stop();
}

#[tauri::command]
fn status() -> String {
    harness::interactive_status()
}

fn main() {
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    let word = |index: usize| args.get(index).map(String::as_str);
    match (word(0), word(1), word(2)) {
        (Some("target"), Some(mode), Some(log)) => {
            // A full-screen target must not stay behind if the trial dies.
            std::thread::spawn(|| {
                std::thread::sleep(std::time::Duration::from_secs(60));
                std::process::exit(3);
            });
            os::run_target(mode, PathBuf::from(log));
        }
        (Some("auto"), Some(kind), Some(out)) => run_app(
            parse_kind(kind),
            Some((PathBuf::from(out), args[3..].to_vec())),
        ),
        #[cfg(target_os = "macos")]
        (Some("ask"), None, None) => os::ask_for_permissions(),
        (Some("interactive"), Some(kind), None) => run_app(parse_kind(kind), None),
        (None, None, None) => run_app(Kind::Native, None),
        _ => {
            eprintln!(
                "usage: auto <native|webview> <folder> [mode...] | interactive <native|webview>"
            );
            std::process::exit(2);
        }
    }
}

fn parse_kind(value: &str) -> Kind {
    match value {
        "webview" => Kind::Webview,
        "native" => Kind::Native,
        other => panic!("unknown kind of bar: {other}"),
    }
}

fn run_app(kind: Kind, auto: Option<(PathBuf, Vec<String>)>) {
    tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![stop_pressed, status])
        .setup(move |app| {
            // The real app has an ordinary window open too, so keep one here.
            // Wine has no WebView2, so a rehearsal there goes without it.
            if std::env::var_os("AMC_STOP_BAR_REHEARSAL").is_none() {
                tauri::WebviewWindowBuilder::new(
                    app,
                    "main",
                    tauri::WebviewUrl::App("index.html".into()),
                )
                .title("Stop bar prototype")
                .inner_size(560.0, 420.0)
                .build()?;
            }
            if kind == Kind::Webview {
                let bar = tauri::WebviewWindowBuilder::new(
                    app,
                    "bar",
                    tauri::WebviewUrl::App("bar.html".into()),
                )
                .title("Stop bar")
                .inner_size(BAR_SIZE.0.into(), BAR_SIZE.1.into())
                .decorations(false)
                .shadow(false)
                .resizable(false)
                .always_on_top(true)
                .visible_on_all_workspaces(true)
                .skip_taskbar(true)
                .focusable(false)
                .focused(false)
                .accept_first_mouse(true)
                .visible(false)
                .build()?;
                os::adopt_webview_bar(&bar)?;
            } else {
                os::create_native_bar()?;
            }
            let app = app.handle().clone();
            std::thread::spawn(move || {
                match auto {
                    Some((out, modes)) => {
                        let code = match harness::run(&app, kind, &out, &modes) {
                            Ok(()) => 0,
                            Err(error) => {
                                eprintln!("trial stopped: {error}");
                                1
                            }
                        };
                        app.exit(code);
                    }
                    None => harness::watch(&app),
                };
            });
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("the prototype could not start");
}
