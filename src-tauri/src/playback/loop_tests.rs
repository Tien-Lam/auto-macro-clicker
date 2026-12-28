//! Loops, variables and the conditions that use them, played without native input.
use super::*;
use crate::{
    detectors::{Detection, Detector},
    visual::Plan,
};
use serde_json::{json, Value};
use std::cell::RefCell;

/// Conditions that look at the screen read the next of these values instead.
struct Mechanics {
    plan: Plan,
    readings: RefCell<Vec<&'static str>>,
    played: RefCell<Vec<String>>,
    /// Runs after each input, for example to stop the macro.
    after_input: Box<dyn Fn(usize)>,
}

impl PlaybackMechanics for Mechanics {
    fn has_visual_condition(&self, step: &InputStep) -> bool {
        self.plan.rule_before(step.id()).is_some()
    }
    fn condition_goes_stale(&self, step: &InputStep) -> bool {
        self.plan
            .rule_before(step.id())
            .is_some_and(|rule| rule.goes_stale())
    }
    fn visual_outcome(
        &self,
        step: &InputStep,
        held: bool,
        variables: &mut Variables,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<crate::condition_action::Decision, String> {
        let evaluate = |detector: &Detector, variables: &Variables| {
            if detector.scope().is_none() {
                return detector.detect(None, variables, cancelled);
            }
            Ok(match self.readings.borrow_mut().remove(0) {
                "unreadable" => Detection::Unreadable {
                    reason: "the bar is covered".into(),
                },
                reading => Detection::NotMatched {
                    reading: Some(reading.into()),
                },
            })
        };
        self.plan
            .decide(step.id(), held, variables, &evaluate, cancelled)
    }
    fn focus(&self, _: &crate::model::TargetSpec) -> Result<(), String> {
        Ok(())
    }
    fn dispatch(
        &self,
        _: &crate::model::TargetSpec,
        step: &InputStep,
        _: &dyn Fn() -> bool,
    ) -> Result<bool, DispatchError> {
        self.played.borrow_mut().push(step.id().into());
        let count = self.played.borrow().len();
        (self.after_input)(count);
        Ok(true)
    }
    fn release(&self, step: &InputStep) -> Result<(), String> {
        let InputStep::KeyUp { label, .. } = step else {
            return Err("only keys are held here".into());
        };
        self.played.borrow_mut().push(format!("release {label}"));
        Ok(())
    }
}

fn step(id: &str, fields: Value) -> InputStep {
    let mut step = json!({"id": id, "enabled": true, "delayMs": 0});
    step.as_object_mut()
        .unwrap()
        .extend(fields.as_object().unwrap().clone());
    serde_json::from_value(step).unwrap()
}
fn key(id: &str, kind: &str) -> InputStep {
    step(
        id,
        json!({"type": kind, "vk": 65, "scanCode": 30, "extended": false, "label": "A"}),
    )
}
/// `3(` starts a loop of three passes, `)` ends it, `n+1` and `n=1` change a
/// variable, and anything else moves the pointer. The text is also the step's
/// ID, with a number added when it is used before.
fn steps(text: &str) -> Vec<InputStep> {
    let mut used = std::collections::HashMap::new();
    text.split_whitespace()
        .map(|word| {
            let count = used.entry(word).or_insert(0);
            *count += 1;
            let id = match *count {
                1 => word.to_string(),
                count => format!("{word}{count}"),
            };
            let change = |name: &str, change: Value| json!({"type": "setVariable", "name": name, "change": change});
            let fields = if let Some(count) = word.strip_suffix('(') {
                json!({"type": "loopStart", "count": count.parse::<u32>().unwrap()})
            } else if word == ")" {
                json!({"type": "loopEnd"})
            } else if let Some((name, amount)) = word.split_once('+') {
                change(name, json!({"kind": "add", "amount": amount.parse::<i32>().unwrap()}))
            } else if let Some((name, value)) = word.split_once('=') {
                change(name, json!({"kind": "set", "value": value.parse::<i32>().unwrap()}))
            } else {
                json!({"type": "mouseMove", "x": 0, "y": 0})
            };
            step(&id, fields)
        })
        .collect()
}
fn rule(before: &str, detector: Value, on_match: Value, on_mismatch: Value) -> Value {
    json!({"id": before, "beforeStepId": before, "enabled": true, "detector": detector,
        "onMatch": on_match, "onMismatch": on_mismatch})
}
fn variable(name: &str, comparison: &str, value: i32) -> Value {
    json!({"kind": "variable", "name": name, "comparison": comparison, "value": value})
}
fn outcome(kind: &str) -> Value {
    json!({ "kind": kind })
}
fn jump(step_id: &str) -> Value {
    json!({"kind": "jump", "stepId": step_id})
}
fn bar(before: &str, store_as: &str) -> Value {
    let mut rule = rule(
        before,
        json!({"kind": "bar", "scope": {"kind": "region", "rect": {"x": 0, "y": 0, "width": 9, "height": 9}},
            "direction": "right", "color": "#ff0000", "tolerance": 0, "comparison": "atLeast", "percent": 100}),
        outcome("continue"),
        outcome("continue"),
    );
    rule["storeAs"] = json!(store_as);
    rule
}
fn plan(rules: Vec<Value>) -> Plan {
    serde_json::from_value(json!({"schemaVersion": 2,
        "key": {"platform": "windows", "macroId": "m"}, "rules": rules}))
    .unwrap()
}

struct Run {
    profile: MacroProfile,
    mechanics: Mechanics,
    cancel: PlaybackCancel,
    paused: Arc<AtomicBool>,
}
impl Run {
    fn new(steps: Vec<InputStep>, rules: Vec<Value>) -> Self {
        let mut profile = MacroProfile::empty("loops");
        profile.steps = steps;
        profile.validate_steps().unwrap();
        let plan = plan(rules);
        plan.validate().unwrap();
        plan.validate_flow(&profile.steps).unwrap();
        Self {
            profile,
            mechanics: Mechanics {
                plan,
                readings: RefCell::default(),
                played: RefCell::default(),
                after_input: Box::new(|_| {}),
            },
            cancel: PlaybackCancel::new(),
            paused: Arc::default(),
        }
    }
    fn play(&self) -> Result<(), String> {
        run_profile_with_mechanics(
            self.profile.clone(),
            self.cancel.clone(),
            self.paused.clone(),
            &self.mechanics,
            |_| Ok(()),
        )
    }
    fn played(&self) -> String {
        self.mechanics.played.borrow().join(" ")
    }
}
fn played(text: &str, rules: Vec<Value>) -> String {
    let run = Run::new(steps(text), rules);
    run.play().unwrap();
    run.played()
}

#[test]
fn repeats_nested_loops_the_set_number_of_times() {
    assert_eq!(played("a 2( b 3( c ) ) d", vec![]), "a b c c c b c c c d");
    assert_eq!(played("1( a )", vec![]), "a");
    assert_eq!(played("5( ) a", vec![]), "a");
}

#[test]
fn a_disabled_loop_runs_its_steps_once() {
    let mut half = steps("9( a )");
    half[2] = step(")", json!({"type": "loopEnd", "enabled": false}));
    let run = Run::new(half, vec![]);
    run.play().unwrap();
    assert_eq!(run.played(), "a");
}

#[test]
fn a_condition_leaves_only_the_innermost_loop() {
    let counted = |before| {
        rule(
            before,
            variable("n", "atLeast", 2),
            outcome("exitLoop"),
            outcome("continue"),
        )
    };
    // At the loop end this is "repeat until".
    assert_eq!(
        played("2( n=0 9( a n+1 ) b )", vec![counted(")")]),
        "a a b a a b"
    );
    // Inside the loop, the rest of the pass is left out.
    assert_eq!(played("n=0 9( n+1 a b ) c", vec![counted("a")]), "a b c");
    // A loop that ends the macro can be left too.
    assert_eq!(played("n=2 9( a )", vec![counted(")")]), "a");
}

#[test]
fn skipping_and_branching_respect_loops() {
    let when = |before, matched, outcome_on_match| {
        rule(
            before,
            variable("n", "equal", matched),
            outcome_on_match,
            outcome("continue"),
        )
    };
    let skip = || outcome("skip");
    assert_eq!(played("n=1 3( a ) b", vec![when("3(", 1, skip())]), "b");
    assert_eq!(played("n=1 3( a ) b", vec![when(")", 1, skip())]), "a b");
    // To the loop end: go on with the next pass.
    let text = "n=0 3( n+1 a b ) c";
    assert_eq!(played(text, vec![when("a", 2, jump(")"))]), "a b a b c");
    // Out of both loops, and the outer loop starts afresh in the next run.
    let mut run = Run::new(
        steps("n=0 2( 2( n+1 a ) ) b"),
        vec![when("a", 3, jump("b"))],
    );
    run.profile.playback.repeat_count = Some(2);
    run.play().unwrap();
    assert_eq!(run.played(), "a a b a a b");
}

#[test]
fn variables_carry_over_between_repeats_and_start_empty_on_each_run() {
    let twice = rule(
        "a",
        variable("n", "above", 2),
        outcome("stop"),
        outcome("continue"),
    );
    let mut run = Run::new(steps("n+1 a"), vec![twice]);
    run.profile.playback.repeat_count = Some(9);
    run.play().unwrap();
    assert_eq!(run.played(), "a a");
    run.play().unwrap();
    assert_eq!(run.played(), "a a a a");
}

#[test]
fn a_condition_keeps_what_it_read_for_a_later_one() {
    let low = rule(
        "b",
        variable("health", "below", 40),
        outcome("exitLoop"),
        outcome("skip"),
    );
    let run = Run::new(steps("9( a b ) c"), vec![bar("a", "health"), low]);
    *run.mechanics.readings.borrow_mut() = vec!["80%", "40%", "39%"];
    run.play().unwrap();
    assert_eq!(run.played(), "a a a c");
}

#[test]
fn an_unreadable_check_or_a_missing_value_stops_before_the_action() {
    let run = Run::new(steps("a"), vec![bar("a", "health")]);
    *run.mechanics.readings.borrow_mut() = vec!["unreadable"];
    assert_eq!(run.play().unwrap_err(), "the bar is covered");
    let compare = rule(
        "a",
        variable("n", "equal", 1),
        outcome("continue"),
        outcome("continue"),
    );
    let run = Run::new(steps("a n=1"), vec![compare]);
    assert!(run.play().unwrap_err().contains("no value yet"));
    assert_eq!(run.played(), "");
}

#[test]
fn rejects_branches_into_a_loop_and_leaving_without_one() {
    let steps = steps("a n=1 2( b 2( c ) ) d");
    let check = |before: &str, on_match: Value| {
        plan(vec![rule(
            before,
            variable("n", "equal", 1),
            on_match,
            outcome("continue"),
        )])
        .validate_flow(&steps)
    };
    for (before, target, allowed) in [
        ("a", "2(", true),
        ("a", "b", false),
        ("a", ")2", false),
        ("2(", "b", false),
        ("b", "2(2", true),
        ("b", "c", false),
        ("b", ")2", true),
        ("c", ")", true),
        ("c", "d", true),
    ] {
        let result = check(before, jump(target));
        assert_eq!(result.is_ok(), allowed, "{before} to {target}");
    }
    for (before, allowed) in [
        ("a", false),
        ("2(", false),
        ("b", true),
        (")2", true),
        ("d", false),
    ] {
        assert_eq!(
            check(before, outcome("exitLoop")).is_ok(),
            allowed,
            "{before}"
        );
    }
    let unset = plan(vec![rule(
        "a",
        variable("other", "equal", 1),
        outcome("continue"),
        outcome("continue"),
    )]);
    assert!(unset
        .validate_flow(&steps)
        .unwrap_err()
        .contains("nothing sets it"));
}

/// Runs a macro that would take hours, and stops it from another thread.
fn stop_while_running(
    run: Run,
    stop: impl FnOnce(&PlaybackCancel, &AtomicBool) + Send,
) -> Duration {
    let (cancel, paused) = (run.cancel.clone(), run.paused.clone());
    thread::scope(|scope| {
        let stopped = scope.spawn(move || {
            thread::sleep(Duration::from_millis(60));
            let started = Instant::now();
            stop(&cancel, &paused);
            started
        });
        run.play().unwrap();
        stopped.join().unwrap().elapsed()
    })
}

#[test]
fn an_empty_loop_without_waits_stops_promptly() {
    let endless = || {
        let mut run = Run::new(steps("1000000( 1000000( n+0 ) 1000000( ) )"), vec![]);
        run.profile.playback.repeat_count = Some(u32::MAX);
        run
    };
    let limit = Duration::from_millis(500);
    assert!(stop_while_running(endless(), |cancel, _| cancel.request()) < limit);
    // The emergency stop changes the epoch before anything else happens.
    let mut run = endless();
    let epoch = Arc::new(AtomicU64::new(1));
    run.cancel = PlaybackCancel::with_emergency_epoch(epoch.clone(), 1);
    let taken = stop_while_running(run, move |cancel, _| {
        epoch.store(2, Ordering::SeqCst);
        cancel.request();
    });
    assert!(taken < limit);
    // Stopping also works while the loop is paused.
    let taken = stop_while_running(endless(), |cancel, paused| {
        paused.store(true, Ordering::SeqCst);
        thread::sleep(Duration::from_millis(40));
        cancel.request();
    });
    assert!(taken < limit);
}

#[test]
fn the_time_limit_ends_an_empty_loop() {
    let mut run = Run::new(steps("1000000( )"), vec![]);
    run.profile.playback.duration_ms = Some(50);
    let started = Instant::now();
    run.play().unwrap();
    assert!(started.elapsed() >= Duration::from_millis(50));
    assert!(started.elapsed() < Duration::from_secs(5));
}

#[test]
fn a_loop_without_waits_pauses_between_passes() {
    let started = Instant::now();
    played("40( )", vec![]);
    assert!(started.elapsed() >= Duration::from_millis(39));
}

#[test]
fn pausing_holds_a_loop_that_compares_variables_and_resuming_goes_on() {
    let compare = rule(
        "a",
        variable("n", "above", 200),
        outcome("exitLoop"),
        outcome("continue"),
    );
    let run = Run::new(steps("1000000( n+1 a )"), vec![compare]);
    let (paused, epoch) = (run.paused.clone(), run.cancel.pause_epoch.clone());
    let toggle = move |pause| {
        epoch.fetch_add(1, Ordering::SeqCst);
        paused.store(pause, Ordering::SeqCst);
    };
    thread::scope(|scope| {
        scope.spawn(move || {
            for _ in 0..10 {
                thread::sleep(Duration::from_millis(7));
                toggle(true);
                thread::sleep(Duration::from_millis(3));
                toggle(false);
            }
        });
        run.play().unwrap();
    });
    assert_eq!(run.mechanics.played.borrow().len(), 200);
}

#[test]
fn stopping_inside_a_loop_releases_a_key_that_the_loop_holds() {
    let mut run = Run::new(
        vec![
            step("start", json!({"type": "loopStart", "count": 1_000_000})),
            key("down", "keyDown"),
            step("end", json!({"type": "loopEnd"})),
            key("up", "keyUp"),
        ],
        vec![],
    );
    let flag = run.cancel.flag.clone();
    run.mechanics.after_input = Box::new(move |count| {
        if count == 3 {
            flag.store(true, Ordering::SeqCst);
        }
    });
    run.play().unwrap();
    assert_eq!(run.played(), "down down down release A");
}

#[test]
fn a_click_that_was_skipped_in_one_pass_is_decided_again_in_the_next() {
    let mouse = |id, kind| step(id, json!({"type": kind, "button": "left", "x": 1, "y": 2}));
    let mut skip = rule(
        "down",
        variable("n", "equal", 1),
        outcome("skip"),
        outcome("continue"),
    );
    // Any condition that waits or uses the match skips the whole click.
    skip["detector"] = json!({"kind": "pixel", "scope": {"kind": "location", "rect": {"x": 0, "y": 0, "width": 1, "height": 1}},
        "color": "#ff0000", "tolerance": 0});
    skip["onMatch"] = outcome("stop");
    skip["onMismatch"] = outcome("skip");
    skip["wait"] = json!({"until": "noMatch", "timeoutMs": 50, "intervalMs": 50, "onTimeout": {"kind": "stop"}});
    let run = Run::new(
        vec![
            step("start", json!({"type": "loopStart", "count": 2})),
            step("move", json!({"type": "mouseMove", "x": 5, "y": 5})),
            mouse("down", "mouseDown"),
            step("end", json!({"type": "loopEnd"})),
            mouse("up", "mouseUp"),
        ],
        vec![skip],
    );
    *run.mechanics.readings.borrow_mut() = vec!["#000000", "#000000"];
    run.play().unwrap();
    assert_eq!(run.played(), "move move");
}

#[test]
fn a_check_that_looks_once_skips_the_press_alone_or_the_whole_click() {
    let mouse = |id, kind| step(id, json!({"type": kind, "button": "left", "x": 1, "y": 2}));
    let click = || {
        vec![
            mouse("down", "mouseDown"),
            step("drag", json!({"type": "mouseMove", "x": 5, "y": 5})),
            mouse("up", "mouseUp"),
            step("after", json!({"type": "mouseMove", "x": 9, "y": 9})),
        ]
    };
    let skipping = |kind| {
        let mut check = rule("down", json!({}), outcome("stop"), outcome(kind));
        check["detector"] = json!({"kind": "pixel", "scope": {"kind": "screen"},
            "color": "#ff0000", "tolerance": 0});
        let run = Run::new(click(), vec![check]);
        *run.mechanics.readings.borrow_mut() = vec!["#000000"];
        run.play().unwrap();
        run.played()
    };
    assert_eq!(skipping("skipClick"), "after");
    // What 1.1.0 saved keeps its meaning.
    assert_eq!(skipping("skip"), "drag up after");
}

/// Records where each input goes. Only the step `down` moves to a matched place.
struct Moves(RefCell<Vec<(String, (i32, i32))>>);
impl PlaybackMechanics for Moves {
    fn has_visual_condition(&self, step: &InputStep) -> bool {
        step.id() == "down"
    }
    fn visual_outcome(
        &self,
        step: &InputStep,
        _: bool,
        _: &mut Variables,
        _: &dyn Fn() -> bool,
    ) -> Result<crate::condition_action::Decision, String> {
        let mut decision: crate::condition_action::Decision =
            crate::visual::Outcome::Continue {}.into();
        decision.position = (step.id() == "down").then_some((70, 80));
        Ok(decision)
    }
    fn focus(&self, _: &crate::model::TargetSpec) -> Result<(), String> {
        Ok(())
    }
    fn dispatch(
        &self,
        _: &crate::model::TargetSpec,
        step: &InputStep,
        _: &dyn Fn() -> bool,
    ) -> Result<bool, DispatchError> {
        let input = (step.id().to_string(), step.position().unwrap());
        self.0.borrow_mut().push(input);
        Ok(true)
    }
    fn release(&self, _: &InputStep) -> Result<(), String> {
        Ok(())
    }
}

#[test]
fn a_moved_press_loses_its_place_when_an_earlier_step_of_the_next_pass_releases_it() {
    let mouse = |id, kind, x| step(id, json!({"type": kind, "button": "left", "x": x, "y": x}));
    let place = (70, 80);
    let play = |steps: Vec<InputStep>| {
        let mut profile = MacroProfile::empty("moved");
        profile.steps = steps;
        let mechanics = Moves(RefCell::default());
        run_profile_with_mechanics(
            profile,
            PlaybackCancel::new(),
            Arc::default(),
            &mechanics,
            |_| Ok(()),
        )
        .unwrap();
        mechanics.0.into_inner()
    };
    let played = play(vec![
        step("start", json!({"type": "loopStart", "count": 2})),
        mouse("release", "mouseUp", 1),
        step("move", json!({"type": "mouseMove", "x": 2, "y": 2})),
        mouse("down", "mouseDown", 3),
        step("end", json!({"type": "loopEnd"})),
        mouse("last", "mouseUp", 4),
    ]);
    let expected = [
        ("release", (1, 1)),
        ("move", (2, 2)),
        ("down", place),
        ("release", place),
        ("move", (2, 2)),
        ("down", place),
        ("last", place),
    ];
    assert_eq!(played, expected.map(|(id, at)| (id.to_string(), at)));
    // A press before the loop keeps its place for the whole double-click.
    let played = play(vec![
        mouse("down", "mouseDown", 3),
        step("start", json!({"type": "loopStart", "count": 2})),
        step("end", json!({"type": "loopEnd"})),
        mouse("up", "mouseUp", 3),
        mouse("again", "mouseDown", 3),
        mouse("last", "mouseUp", 3),
    ]);
    assert!(played.len() == 4 && played.iter().all(|(_, at)| *at == place));
}

#[test]
fn fixed_timing_does_not_slow_loops_and_variables() {
    let mut run = Run::new(steps("20( n+1 )"), vec![]);
    run.profile.playback.timing_mode = TimingMode::Fixed;
    run.profile.playback.fixed_step_delay_ms = 10_000;
    let started = Instant::now();
    run.play().unwrap();
    assert!(started.elapsed() < Duration::from_secs(5));
}

#[test]
fn every_pass_draws_its_own_random_click_position() {
    let mut profile = MacroProfile::empty("random");
    profile.playback.random_radius_px = Some(1_000);
    profile.steps = vec![
        step("start", json!({"type": "loopStart", "count": 6})),
        step(
            "click",
            json!({"type": "click", "button": "left", "clicks": 1, "x": 0, "y": 0}),
        ),
        step("end", json!({"type": "loopEnd"})),
    ];
    let mechanics = Moves(RefCell::default());
    run_profile_with_mechanics(
        profile,
        PlaybackCancel::new(),
        Arc::default(),
        &mechanics,
        |_| Ok(()),
    )
    .unwrap();
    let places: Vec<_> = mechanics.0.into_inner().iter().map(|(_, at)| *at).collect();
    assert_eq!(places.len(), 12);
    assert!(places.chunks(2).all(|click| click[0] == click[1]));
    // Two passes that run right after each other are not one double-click.
    assert!(places.chunks(2).any(|click| click[0] != places[0]));
    assert!(places[2] != places[0] || places[4] != places[2]);
}
