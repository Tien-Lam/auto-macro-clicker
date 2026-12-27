//! A run waits while a window of this app is in front.
use super::*;
use crate::{
    model::TargetSpec,
    run_watch::{Front, RunEventKind, RunWatch},
    visual::Outcome,
};
use std::sync::atomic::AtomicUsize;

/// A backend whose foreground window the test chooses.
struct Desk {
    front: Mutex<Front>,
    pointer_on_the_way: AtomicBool,
    watch: RunWatch,
    sent: Mutex<Vec<String>>,
    released: AtomicUsize,
    checks: AtomicUsize,
    waiting: Mutex<Vec<bool>>,
    focused: AtomicUsize,
    /// This many inputs are refused, as if the window had just changed.
    refusals: AtomicUsize,
    check_opens_app: bool,
    condition_before: Option<String>,
}

impl Desk {
    fn new(front: Front) -> Self {
        Self {
            front: Mutex::new(front),
            pointer_on_the_way: AtomicBool::new(false),
            watch: RunWatch::default(),
            sent: Mutex::default(),
            released: AtomicUsize::new(0),
            checks: AtomicUsize::new(0),
            waiting: Mutex::default(),
            focused: AtomicUsize::new(0),
            refusals: AtomicUsize::new(0),
            check_opens_app: false,
            condition_before: None,
        }
    }
}

impl PlaybackMechanics for Desk {
    fn has_visual_condition(&self, step: &InputStep) -> bool {
        self.condition_before.as_deref() == Some(step.id())
    }
    fn visual_outcome(
        &self,
        step: &InputStep,
        _: bool,
        _: &mut Variables,
        _: &dyn Fn() -> bool,
    ) -> Result<crate::condition_action::Decision, String> {
        if self.has_visual_condition(step)
            && self.checks.fetch_add(1, Ordering::SeqCst) == 0
            && self.check_opens_app
        {
            *self.front.lock() = Front::ThisApp;
            return Err("the chosen window is not in front".into());
        }
        Ok(Outcome::Continue {}.into())
    }
    fn front(&self, _: &TargetSpec) -> Front {
        *self.front.lock()
    }
    fn pointer_on_the_way(&self, _: &TargetSpec) -> bool {
        self.pointer_on_the_way.load(Ordering::SeqCst)
    }
    fn pointer_position(&self) -> Result<(i32, i32), String> {
        Ok((5, 5))
    }
    fn on_screen(&self, point: (i32, i32)) -> (i32, i32) {
        point
    }
    fn watch(&self) -> Option<&RunWatch> {
        Some(&self.watch)
    }
    fn show_waiting(&self, waiting: bool) {
        let mut shown = self.waiting.lock();
        if shown.last() != Some(&waiting) {
            shown.push(waiting);
        }
    }
    fn focus(&self, _: &TargetSpec) -> Result<(), String> {
        // The run also brings the window to the front when it starts.
        self.focused.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }
    fn dispatch(
        &self,
        _: &TargetSpec,
        step: &InputStep,
        _: &dyn Fn() -> bool,
    ) -> Result<bool, DispatchError> {
        if self.refusals.load(Ordering::SeqCst) > 0 {
            self.refusals.fetch_sub(1, Ordering::SeqCst);
            *self.front.lock() = Front::ThisApp;
            return Err(DispatchError::definitely_not_dispatched(
                "the chosen window is no longer in front",
            ));
        }
        self.sent.lock().push(step.id().to_string());
        Ok(true)
    }
    fn dispatch_at_pointer(
        &self,
        target: &TargetSpec,
        step: &InputStep,
        _: &mut AtPointer,
        is_cancelled: &dyn Fn() -> bool,
    ) -> Result<bool, DispatchError> {
        self.dispatch(target, step, is_cancelled)
    }
    fn release(&self, _: &InputStep) -> Result<(), String> {
        self.released.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }
}

fn steps(kinds: &[(&str, &str)]) -> Vec<InputStep> {
    kinds
        .iter()
        .map(|(kind, id)| {
            serde_json::from_value(serde_json::json!({
                "type": kind, "id": id, "enabled": true, "delayMs": 0,
                "vk": 65, "scanCode": 30, "extended": false, "label": "A",
            }))
            .unwrap()
        })
        .collect()
}

fn two_presses(with_window: bool) -> MacroProfile {
    let mut profile = MacroProfile::empty("Looked at");
    profile.steps = steps(&[
        ("keyDown", "a"),
        ("keyUp", "b"),
        ("keyDown", "c"),
        ("keyUp", "d"),
    ]);
    if with_window {
        profile.target = TargetSpec::Window {
            hwnd: 1,
            process_id: 2,
            exe_name: "notepad.exe".into(),
            exe_path: "C:\\notepad.exe".into(),
            process_started_at: "3".into(),
            title: "Notes".into(),
        };
    }
    profile
}

struct Run {
    desk: Arc<Desk>,
    cancel: PlaybackCancel,
    paused: Arc<AtomicBool>,
    thread: thread::JoinHandle<Result<(), String>>,
}

fn start(profile: MacroProfile, desk: Desk) -> Run {
    let desk = Arc::new(desk);
    let cancel = PlaybackCancel::with_emergency_epoch(Arc::new(AtomicU64::new(1)), 1);
    let paused = Arc::new(AtomicBool::new(false));
    let thread = thread::spawn({
        let (desk, cancel, paused) = (desk.clone(), cancel.clone(), paused.clone());
        move || run_profile_with_mechanics(profile, cancel, paused, &*desk, |_| Ok(()))
    });
    Run {
        desk,
        cancel,
        paused,
        thread,
    }
}

fn until(what: &str, ready: impl Fn() -> bool) {
    let end = Instant::now() + Duration::from_secs(5);
    while !ready() {
        assert!(Instant::now() < end, "timed out: {what}");
        thread::sleep(Duration::from_millis(2));
    }
}

#[test]
fn nothing_is_sent_while_this_app_is_in_front() {
    for with_window in [false, true] {
        let run = start(two_presses(with_window), Desk::new(Front::ThisApp));
        until("waiting", || run.desk.waiting.lock().last() == Some(&true));
        thread::sleep(Duration::from_millis(50));
        assert!(run.desk.sent.lock().is_empty());

        *run.desk.front.lock() = Front::Target;
        run.thread.join().unwrap().unwrap();
        assert_eq!(*run.desk.sent.lock(), ["a", "b", "c", "d"]);
        assert_eq!(*run.desk.waiting.lock(), [true, false]);
    }
}

#[test]
fn a_window_that_the_user_only_passes_does_not_end_the_wait() {
    let run = start(two_presses(false), Desk::new(Front::ThisApp));
    until("waiting", || run.desk.waiting.lock().last() == Some(&true));
    for front in [Front::Target, Front::Elsewhere, Front::ThisApp] {
        *run.desk.front.lock() = front;
        thread::sleep(Duration::from_millis(40));
        assert!(run.desk.sent.lock().is_empty());
    }
    *run.desk.front.lock() = Front::Target;
    run.thread.join().unwrap().unwrap();
    assert_eq!(run.desk.sent.lock().len(), 4);
}

fn at_pointer(with_window: bool) -> MacroProfile {
    let mut profile = two_presses(with_window);
    profile.playback.use_current_position = true;
    profile.steps = [("mouseDown", "a"), ("mouseUp", "b")]
        .iter()
        .map(|(kind, id)| {
            serde_json::from_value(serde_json::json!({
                "type": kind, "id": id, "enabled": true, "delayMs": 0,
                "button": "left", "x": 1, "y": 2,
            }))
            .unwrap()
        })
        .collect();
    profile
}

#[test]
fn clicks_at_the_pointer_wait_until_the_pointer_has_left_the_taskbar() {
    for with_window in [false, true] {
        let desk = Desk::new(Front::ThisApp);
        desk.pointer_on_the_way.store(true, Ordering::SeqCst);
        let run = start(at_pointer(with_window), desk);
        until("waiting", || run.desk.waiting.lock().last() == Some(&true));
        *run.desk.front.lock() = Front::Target;
        thread::sleep(SETTLE_TIME + Duration::from_millis(100));
        assert!(run.desk.sent.lock().is_empty());
        run.desk.pointer_on_the_way.store(false, Ordering::SeqCst);
        run.thread.join().unwrap().unwrap();
        assert_eq!(run.desk.sent.lock().len(), 2);
    }
}

#[test]
fn keys_do_not_wait_for_the_pointer() {
    let mut profile = two_presses(true);
    profile.playback.use_current_position = true;
    let desk = Desk::new(Front::Target);
    desk.pointer_on_the_way.store(true, Ordering::SeqCst);
    let run = start(profile, desk);
    run.thread.join().unwrap().unwrap();
    assert!(run.desk.waiting.lock().is_empty());
}

#[test]
fn a_run_that_brings_its_window_forward_waits_for_the_pointer_once() {
    let desk = Desk::new(Front::Target);
    desk.pointer_on_the_way.store(true, Ordering::SeqCst);
    let mut profile = at_pointer(true);
    profile.playback.repeat_count = Some(2);
    profile.playback.repeat_delay_ms = 100;
    let run = start(profile, desk);
    until("waiting", || run.desk.waiting.lock().last() == Some(&true));
    assert!(run.desk.sent.lock().is_empty());
    run.desk.pointer_on_the_way.store(false, Ordering::SeqCst);
    until("the first click", || run.desk.sent.lock().len() == 2);
    // The backend refuses a click beside the window, so the run must not wait here.
    run.desk.pointer_on_the_way.store(true, Ordering::SeqCst);
    run.thread.join().unwrap().unwrap();
    assert_eq!(*run.desk.waiting.lock(), [true, false]);
}

#[test]
fn carry_on_also_waits_for_the_pointer() {
    let desk = Desk::new(Front::ThisApp);
    desk.pointer_on_the_way.store(true, Ordering::SeqCst);
    let run = start(at_pointer(true), desk);
    until("waiting", || run.desk.waiting.lock().last() == Some(&true));
    let before = run.desk.focused.load(Ordering::SeqCst);
    run.desk.watch.ask_to_carry_on();
    until("focus", || {
        run.desk.focused.load(Ordering::SeqCst) == before + 1
    });
    *run.desk.front.lock() = Front::Target;
    thread::sleep(Duration::from_millis(60));
    assert!(run.desk.sent.lock().is_empty());
    run.desk.pointer_on_the_way.store(false, Ordering::SeqCst);
    run.thread.join().unwrap().unwrap();
    assert_eq!(run.desk.sent.lock().len(), 2);
}

#[test]
fn a_window_other_than_the_chosen_one_does_not_end_the_wait() {
    let run = start(two_presses(true), Desk::new(Front::ThisApp));
    until("waiting", || run.desk.waiting.lock().last() == Some(&true));
    *run.desk.front.lock() = Front::Elsewhere;
    thread::sleep(Duration::from_millis(60));
    assert!(run.desk.sent.lock().is_empty());
    run.cancel.flag().store(true, Ordering::SeqCst);
    run.thread.join().unwrap().unwrap();
    assert!(run.desk.sent.lock().is_empty());
}

#[test]
fn carry_on_goes_back_to_the_chosen_window_once() {
    let run = start(two_presses(true), Desk::new(Front::ThisApp));
    until("waiting", || run.desk.waiting.lock().last() == Some(&true));
    let before = run.desk.focused.load(Ordering::SeqCst);
    run.desk.watch.ask_to_carry_on();
    until("focus", || {
        run.desk.focused.load(Ordering::SeqCst) == before + 1
    });
    *run.desk.front.lock() = Front::Target;
    run.thread.join().unwrap().unwrap();
    assert_eq!(run.desk.sent.lock().len(), 4);
}

#[test]
fn a_window_that_has_just_come_to_the_front_gets_a_moment_first() {
    for front in [Front::Elsewhere, Front::ThisApp] {
        let run = start(two_presses(true), Desk::new(front));
        until("focus", || run.desk.focused.load(Ordering::SeqCst) == 1);
        *run.desk.front.lock() = Front::Target;
        let in_front = Instant::now();
        until("input", || !run.desk.sent.lock().is_empty());
        assert!(in_front.elapsed() >= SETTLE_TIME - Duration::from_millis(50));
        run.thread.join().unwrap().unwrap();
        assert_eq!(run.desk.sent.lock().len(), 4);
    }
}

#[test]
fn a_paused_run_stays_paused_when_another_app_comes_to_the_front() {
    let run = start(two_presses(false), Desk::new(Front::ThisApp));
    until("waiting", || run.desk.waiting.lock().last() == Some(&true));
    run.paused.store(true, Ordering::SeqCst);
    *run.desk.front.lock() = Front::Target;
    thread::sleep(Duration::from_millis(60));
    assert!(run.desk.sent.lock().is_empty());
    run.paused.store(false, Ordering::SeqCst);
    run.thread.join().unwrap().unwrap();
    assert_eq!(run.desk.sent.lock().len(), 4);
}

#[test]
fn a_check_that_the_user_interrupted_is_made_again() {
    let mut desk = Desk::new(Front::Target);
    desk.condition_before = Some("c".into());
    desk.check_opens_app = true;
    let run = start(two_presses(true), desk);
    until("waiting", || run.desk.waiting.lock().last() == Some(&true));
    *run.desk.front.lock() = Front::Target;
    run.thread.join().unwrap().unwrap();
    assert_eq!(run.desk.checks.load(Ordering::SeqCst), 2);
    assert_eq!(*run.desk.sent.lock(), ["a", "b", "c", "d"]);
}

#[test]
fn an_input_refused_because_the_user_came_here_is_sent_afterwards() {
    let desk = Desk::new(Front::Target);
    desk.refusals.store(1, Ordering::SeqCst);
    let run = start(two_presses(true), desk);
    until("waiting", || run.desk.waiting.lock().last() == Some(&true));
    *run.desk.front.lock() = Front::Target;
    run.thread.join().unwrap().unwrap();
    assert_eq!(*run.desk.sent.lock(), ["a", "b", "c", "d"]);
}

#[test]
fn a_held_key_is_let_go_and_never_waits() {
    let mut profile = two_presses(true);
    profile.steps = steps(&[("keyDown", "a"), ("keyDown", "c")]);
    if let InputStep::KeyDown { vk, scan_code, .. } = &mut profile.steps[1] {
        (*vk, *scan_code) = (66, 48);
    }
    let desk = Arc::new(Desk::new(Front::Target));
    let opened = desk.clone();
    let result = run_profile_with_mechanics(
        profile,
        PlaybackCancel::with_emergency_epoch(Arc::new(AtomicU64::new(1)), 1),
        Arc::new(AtomicBool::new(false)),
        &*desk,
        move |step| {
            if step.id() == "c" {
                opened.refusals.store(1, Ordering::SeqCst);
            }
            Ok(())
        },
    );
    assert!(result.unwrap_err().contains("no longer in front"));
    assert_eq!(*desk.sent.lock(), ["a"]);
    assert_eq!(desk.released.load(Ordering::SeqCst), 1);
    assert!(desk.waiting.lock().is_empty());
}

#[test]
fn a_key_that_is_held_during_a_wait_is_let_go_when_the_user_leaves() {
    for (with_window, front, ends) in [
        (true, Front::ThisApp, true),
        (false, Front::ThisApp, true),
        (true, Front::Elsewhere, true),
        (false, Front::Elsewhere, false),
    ] {
        let mut profile = two_presses(with_window);
        profile.steps.truncate(2);
        if let InputStep::KeyUp { delay_ms, .. } = &mut profile.steps[1] {
            *delay_ms = if ends { 60_000 } else { 400 };
        }
        let run = start(profile, Desk::new(Front::Target));
        until("the key is down", || run.desk.sent.lock().len() == 1);
        *run.desk.front.lock() = front;
        let left = Instant::now();
        let result = run.thread.join().unwrap();
        if ends {
            assert!(result.unwrap_err().contains("held a key or button down"));
            assert!(left.elapsed() < Duration::from_secs(5));
            assert_eq!(*run.desk.sent.lock(), ["a"]);
            assert_eq!(run.desk.released.load(Ordering::SeqCst), 1);
        } else {
            result.unwrap();
            assert_eq!(*run.desk.sent.lock(), ["a", "b"]);
        }
    }
}

#[test]
fn a_held_key_stays_down_while_windows_changes_the_front_window() {
    let mut profile = two_presses(true);
    profile.steps.truncate(2);
    if let InputStep::KeyUp { delay_ms, .. } = &mut profile.steps[1] {
        *delay_ms = 400;
    }
    let run = start(profile, Desk::new(Front::Target));
    until("the key is down", || run.desk.sent.lock().len() == 1);
    *run.desk.front.lock() = Front::Elsewhere;
    thread::sleep(Duration::from_millis(30));
    *run.desk.front.lock() = Front::Target;
    run.thread.join().unwrap().unwrap();
    assert_eq!(*run.desk.sent.lock(), ["a", "b"]);
}

#[test]
fn time_spent_waiting_does_not_use_up_the_time_limit() {
    let mut profile = two_presses(false);
    profile.playback.duration_ms = Some(60);
    let run = start(profile, Desk::new(Front::ThisApp));
    until("waiting", || run.desk.waiting.lock().last() == Some(&true));
    thread::sleep(Duration::from_millis(120));
    *run.desk.front.lock() = Front::Target;
    run.thread.join().unwrap().unwrap();
    assert_eq!(run.desk.sent.lock().len(), 4);
}

#[test]
fn the_run_reports_its_checks_and_steps() {
    let mut desk = Desk::new(Front::Target);
    desk.condition_before = Some("c".into());
    let run = start(two_presses(false), desk);
    let desk = run.desk.clone();
    run.thread.join().unwrap().unwrap();
    let progress = desk.watch.progress();
    let events: Vec<_> = progress
        .events
        .iter()
        .map(|event| (event.kind, event.step_id.as_str()))
        .collect();
    let step = RunEventKind::Step;
    assert_eq!(
        events,
        [
            (step, "a"),
            (step, "b"),
            (RunEventKind::Check, "c"),
            (step, "c"),
            (step, "d")
        ]
    );
    assert_eq!(progress.completed_runs, 1);
}
