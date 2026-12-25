//! The scripted trial. It only ever sends input to its own two windows, and it
//! stops if something else covers the point it is about to press.
use crate::{now_ms, os, Kind, STOPS};
use serde_json::{json, Value};
use std::{
    fs,
    path::Path,
    process::{Child, Command},
    sync::{
        atomic::{AtomicBool, AtomicU32, Ordering},
        Arc, Mutex,
    },
    thread,
    time::{Duration, Instant},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Button {
    Left,
    Right,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Input {
    Move,
    Down(Button),
    Up(Button),
    Wheel,
}

#[derive(Clone, Copy, Debug)]
pub struct Recorded {
    pub input: Input,
    pub x: i32,
    pub y: i32,
    pub kept: bool,
}

pub static RECORDED: Mutex<Vec<Recorded>> = Mutex::new(Vec::new());
/// Buttons that went down on the bar and are not up yet.
static HELD_ON_BAR: Mutex<Vec<Button>> = Mutex::new(Vec::new());

/// The rule the real recorder would need: a press on the bar is left out
/// together with its release, wherever the release happens, and a release on
/// the bar is kept when its press was kept.
pub fn record(input: Input, x: i32, y: i32, over_bar: bool) {
    let mut held = HELD_ON_BAR.lock().unwrap();
    let kept = match input {
        Input::Down(button) => {
            if over_bar {
                held.push(button);
            }
            !over_bar
        }
        Input::Up(button) => {
            let before = held.len();
            held.retain(|other| *other != button);
            held.len() == before
        }
        Input::Move | Input::Wheel => !over_bar && held.is_empty(),
    };
    RECORDED
        .lock()
        .unwrap()
        .push(Recorded { input, x, y, kept });
}

fn pause(ms: u64) {
    thread::sleep(Duration::from_millis(ms));
}

fn wait_for(timeout_ms: u64, mut done: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + Duration::from_millis(timeout_ms);
    while Instant::now() < deadline {
        if done() {
            return true;
        }
        pause(10);
    }
    done()
}

struct Target {
    child: Child,
    log: std::path::PathBuf,
}

impl Target {
    fn start(mode: &str, out: &Path, kind: Kind) -> Result<Self, String> {
        let log = out.join(format!("target-{kind:?}-{mode}.jsonl"));
        let _ = fs::remove_file(&log);
        let mut command = Command::new(std::env::current_exe().map_err(|e| e.to_string())?);
        command.arg("target").arg(mode).arg(&log);
        os::prepare_target(&mut command, mode);
        let child = command.spawn().map_err(|e| e.to_string())?;
        Ok(Self { child, log })
    }
    fn events(&self) -> Vec<Value> {
        fs::read_to_string(&self.log)
            .unwrap_or_default()
            .lines()
            .filter_map(|line| serde_json::from_str(line).ok())
            .collect()
    }
    fn count(&self, name: &str, since: u64) -> usize {
        self.events()
            .iter()
            .filter(|event| event["event"] == name && event["ms"].as_u64() >= Some(since))
            .count()
    }
}

impl Drop for Target {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Moves in small steps, as a hand would, so that hover effects happen.
fn glide(to: (i32, i32)) {
    let from = os::pointer();
    for step in 1..=12 {
        let at = |a: i32, b: i32| a + (b - a) * step / 12;
        os::send(Input::Move, at(from.0, to.0), at(from.1, to.1));
        pause(8);
    }
    pause(40);
}

fn press(point: (i32, i32), expect_bar: bool, pid: u32) -> Result<(), String> {
    let fine = if expect_bar {
        os::bar_at(point)
    } else {
        os::process_at(point) == Some(pid)
    };
    if fine {
        Ok(())
    } else {
        Err(format!(
            "expected {} at {point:?}, found {}",
            if expect_bar { "the bar" } else { "the target" },
            os::describe_at(point)
        ))
    }
}

fn click(point: (i32, i32), button: Button, on_bar: bool, pid: u32) -> Result<(), String> {
    glide(point);
    press(point, on_bar, pid)?;
    os::send(Input::Down(button), point.0, point.1);
    pause(40);
    os::send(Input::Up(button), point.0, point.1);
    pause(200);
    Ok(())
}

fn drag(from: (i32, i32), to: (i32, i32), from_bar: bool, pid: u32) -> Result<(), String> {
    glide(from);
    press(from, from_bar, pid)?;
    os::send(Input::Down(Button::Left), from.0, from.1);
    pause(80);
    glide(to);
    os::send(Input::Up(Button::Left), to.0, to.1);
    pause(250);
    Ok(())
}

pub fn run(app: &tauri::AppHandle, kind: Kind, out: &Path, modes: &[String]) -> Result<(), String> {
    fs::create_dir_all(out).map_err(|e| e.to_string())?;
    pause(1500);
    let modes = if modes.is_empty() {
        os::MODES.iter().map(|mode| mode.to_string()).collect()
    } else {
        modes.to_vec()
    };
    os::start_recorder()?;
    let mut results = Vec::new();
    for mode in &modes {
        let mut checks = Vec::<Value>::new();
        let outcome = trial(app, kind, mode, out, &mut checks);
        os::hide_bar(app);
        // Never leave a button down after a trial that ended early.
        let (x, y) = os::pointer();
        if outcome.is_err() {
            os::send(Input::Up(Button::Left), x, y);
            os::send(Input::Up(Button::Right), x, y);
        }
        for check in &checks {
            println!(
                "{:?} {mode}: {} {} {}",
                kind,
                if check["pass"] == true {
                    "PASS"
                } else {
                    "FAIL"
                },
                check["name"].as_str().unwrap_or_default(),
                check["detail"]
            );
        }
        if let Err(error) = &outcome {
            println!("{kind:?} {mode}: ENDED EARLY {error}");
        }
        results.push(json!({ "mode": mode, "checks": checks, "endedEarly": outcome.err() }));
        // Written after every mode, so a run that is cut short keeps its results.
        let report = json!({
            "bar": format!("{kind:?}"),
            "system": os::system_facts(),
            "results": results,
        });
        fs::write(
            out.join(format!("result-{kind:?}.json")),
            serde_json::to_string_pretty(&report).unwrap(),
        )
        .map_err(|e| e.to_string())?;
        pause(700);
    }
    Ok(())
}

fn trial(
    app: &tauri::AppHandle,
    kind: Kind,
    mode: &str,
    out: &Path,
    checks: &mut Vec<Value>,
) -> Result<(), String> {
    let mut check = |name: &str, pass: bool, detail: Value| {
        checks.push(json!({ "name": name, "pass": pass, "detail": detail }));
    };
    let target = Target::start(mode, out, kind)?;
    let pid = target.child.id();
    if !wait_for(12_000, || target.count("ready", 0) > 0) {
        return Err("the target window did not get ready".into());
    }
    pause(500);
    let area = os::target_rect(pid).ok_or("the target window was not found")?;
    let middle = (area.x + area.width / 2, area.y + area.height * 2 / 3);
    click(middle, Button::Left, false, pid)?;
    if !wait_for(2_000, || os::front_process() == Some(pid)) {
        return Err("the target did not come to the front".into());
    }

    if mode.starts_with("exclusive") {
        // Only a real exclusive mode proves anything about exclusive games.
        let entered = wait_for(4_000, || target.count("exclusiveEntered", 0) > 0);
        check(
            "target got exclusive full screen",
            entered,
            json!(os::display_state()),
        );
    }

    // From here on nothing may take focus from the target.
    pause(200);
    let started = now_ms();
    RECORDED.lock().unwrap().clear();
    HELD_ON_BAR.lock().unwrap().clear();
    let macro_run = MacroRun::start(pid);
    let stops = STOPS.load(Ordering::SeqCst);
    let pressed = || STOPS.load(Ordering::SeqCst) - stops;

    os::show_bar(app);
    pause(500);
    let bar = os::bar_rect().ok_or("the bar has no position")?;
    let stop = bar.at(crate::BAR_SIZE.0 - crate::STOP_WIDTH / 2, 22);
    let label = bar.at(110, 22);
    let grip = bar.at(20, 22);
    let is_on_top = os::bar_at(stop);
    check(
        "bar is the top window",
        is_on_top,
        json!(os::describe_at(stop)),
    );
    let picture = out.join(format!("screen-{kind:?}-{mode}.png"));
    if let Some(red) = os::screenshot(bar, &picture) {
        check(
            "bar can be seen in a screenshot",
            red > 500,
            json!({ "redPixels": red }),
        );
    }
    check(
        "showing the bar kept focus",
        target.count("focusLost", started) == 0,
        json!(os::display_state()),
    );

    // Tells which action moved focus, and gives it back so the next one counts.
    let lost_so_far = std::cell::Cell::new(target.count("focusLost", started));
    let focus_after = |action: &str| -> Result<(String, bool, Value), String> {
        let lost = target.count("focusLost", started);
        let kept = lost == lost_so_far.get();
        let front = os::front_name();
        if os::front_process() != Some(pid) {
            click(middle, Button::Left, false, pid)?;
        }
        lost_so_far.set(target.count("focusLost", started));
        Ok((format!("focus kept: {action}"), kept, json!(front)))
    };
    let result = (|| -> Result<(), String> {
        click(stop, Button::Left, true, pid)?;
        check("click presses Stop", pressed() == 1, json!(pressed()));
        let (name, kept, front) = focus_after("click on Stop")?;
        check(&name, kept, front);
        for _ in 0..2 {
            os::send(Input::Down(Button::Left), stop.0, stop.1);
            pause(25);
            os::send(Input::Up(Button::Left), stop.0, stop.1);
            pause(60);
        }
        pause(200);
        check(
            "quick double click is received",
            pressed() == 3,
            json!(pressed()),
        );
        let (name, kept, front) = focus_after("double click on Stop")?;
        check(&name, kept, front);
        click(label, Button::Right, true, pid)?;
        os::send(Input::Wheel, label.0, label.1);
        pause(80);

        let (name, kept, front) = focus_after("right click and wheel")?;
        check(&name, kept, front);
        if let Some(tapped) = os::touch(stop) {
            pause(400);
            check(
                "touch tap presses Stop",
                tapped.is_ok() && pressed() == 4,
                json!({ "presses": pressed(), "error": tapped.err() }),
            );
            let (name, kept, front) = focus_after("touch tap on Stop")?;
            check(&name, kept, front);
        }

        // Dragging the bar by its grip, then back.
        let away = (grip.0 - bar.width / 2, grip.1 + bar.height * 2);
        drag(grip, away, true, pid)?;
        let moved = os::bar_rect().unwrap_or(bar);
        check(
            "bar can be dragged",
            (moved.x - bar.x - (away.0 - grip.0)).abs() < 12
                && (moved.y - bar.y - (away.1 - grip.1)).abs() < 12,
            json!({ "x": moved.x - bar.x, "y": moved.y - bar.y }),
        );
        drag(moved.at(20, 22), grip, true, pid)?;

        let (name, kept, front) = focus_after("dragging the bar")?;
        check(&name, kept, front);
        let bar = os::bar_rect().unwrap_or(bar);
        let label = bar.at(110, 22);
        // A press on one window with its release on the other.
        drag(label, middle, true, pid)?;
        drag(middle, label, false, pid)?;

        let (name, kept, front) = focus_after("drags between bar and target")?;
        check(&name, kept, front);
        click(middle, Button::Left, false, pid)?;
        Ok(())
    })();
    pause(200);

    let run = macro_run.finish();
    let lost = target.count("focusLost", started);
    check(
        "target never lost focus",
        lost == 0,
        json!({ "focusLost": lost, "log": target.events().iter()
            .filter(|event| event["ms"].as_u64() >= Some(started)
                && event["event"].as_str().is_some_and(|name| name.contains("focus") || name.contains("exclusive")))
            .collect::<Vec<_>>() }),
    );
    let got = target.count("keyDown", started);
    check(
        "macro kept playing into the target",
        run.refused == 0 && run.sent > 20 && got as u32 >= run.sent * 9 / 10,
        json!({ "sent": run.sent, "received": got, "refused": run.refused }),
    );
    let recorded = RECORDED.lock().unwrap().clone();
    let of = |kept: bool, wanted: fn(Input) -> bool| {
        recorded
            .iter()
            .filter(|event| event.kept == kept && wanted(event.input))
            .count()
    };
    let down = |input: Input| matches!(input, Input::Down(_));
    let up = |input: Input| matches!(input, Input::Up(_));
    let wheel = |input: Input| input == Input::Wheel;
    let target_presses = target.count("mouseDown", started);
    if result.is_ok() {
        check(
            "only target clicks stay in the recording",
            of(true, down) == target_presses
                && of(true, up) == target_presses
                && of(true, wheel) == 0
                && of(true, |input| input == Input::Move) > 10
                && of(false, |input| input == Input::Move) > 10
                && of(false, down) >= 7
                && target_presses >= 2,
            json!({
                "keptPresses": of(true, down), "keptReleases": of(true, up),
                "keptWheel": of(true, wheel),
                "leftOutPresses": of(false, down), "leftOutReleases": of(false, up),
                "keptMoves": of(true, |input| input == Input::Move),
                "leftOutMoves": of(false, |input| input == Input::Move),
                "targetPresses": target_presses,
            }),
        );
    }
    check(
        "bar is still on top at the end",
        os::bar_rect().is_some_and(|bar| os::bar_at(bar.at(110, 22))),
        json!(os::display_state()),
    );
    result
}

/// Plays a key into the target the way the app does: it checks that the target
/// is in front before every key and counts each time it would have stopped.
struct MacroRun {
    stop: Arc<AtomicBool>,
    sent: Arc<AtomicU32>,
    refused: Arc<AtomicU32>,
    thread: thread::JoinHandle<()>,
}

struct MacroResult {
    sent: u32,
    refused: u32,
}

impl MacroRun {
    fn start(pid: u32) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let sent = Arc::new(AtomicU32::new(0));
        let refused = Arc::new(AtomicU32::new(0));
        let thread = thread::spawn({
            let (stop, sent, refused) = (stop.clone(), sent.clone(), refused.clone());
            move || {
                while !stop.load(Ordering::SeqCst) {
                    if os::front_process() == Some(pid) {
                        os::type_key();
                        sent.fetch_add(1, Ordering::SeqCst);
                    } else {
                        refused.fetch_add(1, Ordering::SeqCst);
                    }
                    pause(20);
                }
            }
        });
        Self {
            stop,
            sent,
            refused,
            thread,
        }
    }
    fn finish(self) -> MacroResult {
        self.stop.store(true, Ordering::SeqCst);
        let _ = self.thread.join();
        pause(200);
        MacroResult {
            sent: self.sent.load(Ordering::SeqCst),
            refused: self.refused.load(Ordering::SeqCst),
        }
    }
}

static HAND_LOG: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// Hand trial: say which window was in front around every press of Stop.
pub fn watch(app: &tauri::AppHandle) {
    pause(1000);
    let recording = os::start_recorder();
    if let Err(error) = &recording {
        HAND_LOG
            .lock()
            .unwrap()
            .push(format!("Recording check is off: {error}"));
    }
    os::show_bar(app);
    let mut seen = STOPS.load(Ordering::SeqCst);
    let mut front = os::front_name();
    loop {
        pause(15);
        let presses = STOPS.load(Ordering::SeqCst);
        if presses != seen {
            seen = presses;
            pause(250);
            let after = os::front_name();
            let leaked = RECORDED
                .lock()
                .unwrap()
                .iter()
                .filter(|event| {
                    event.kept
                        && event.input != Input::Move
                        && os::bar_rect().is_some_and(|bar| bar.contains((event.x, event.y)))
                })
                .count();
            let line = format!(
                "Stop {presses}: before \"{front}\", after \"{after}\" -> {}; bar clicks in the recording: {leaked}; {}",
                if front == after { "FOCUS KEPT" } else { "FOCUS MOVED" },
                os::display_state(),
            );
            println!("{line}");
            HAND_LOG.lock().unwrap().push(line);
        }
        front = os::front_name();
    }
}

pub fn interactive_status() -> String {
    let log = HAND_LOG.lock().unwrap();
    format!(
        "In front now: {}\n\n{}",
        os::front_name(),
        log.iter().rev().cloned().collect::<Vec<_>>().join("\n")
    )
}
