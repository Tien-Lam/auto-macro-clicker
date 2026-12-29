//! Phase 5 macOS playback core.
//!
//! Production remains fail-closed in `macos_impl`: schema-v2 profiles are still
//! inactive and the shipping input backend is unavailable. This module makes
//! the complete event, final-gate, and cleanup policy testable behind an
//! injected adapter. The native poster is reachable only from the opt-in test
//! harness or the explicitly feature-gated, undistributed Final Phase candidate;
//! ordinary builds use an observer and never insert input.

#![allow(dead_code)]

use std::{
    cell::Cell,
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc,
    },
    time::{Duration, Instant},
};

use parking_lot::{Condvar, Mutex};

use crate::{
    macos_recording::SYNTHETIC_EVENT_MARKER,
    playback::{self, ActiveClock},
    schema_v2::{
        classify_macos_pointer_mapping, MacroPlatform, SchemaV2InputStep, SchemaV2MacroProfile,
        SchemaV2MomentumPhase, SchemaV2MouseButton, SchemaV2NativeKey,
        SchemaV2PointerMappingStatus, SchemaV2PointerPosition, SchemaV2ScrollAxis,
        SchemaV2ScrollPhase, SchemaV2ScrollSupport, SchemaV2ScrollUnit, SchemaV2TargetSpec,
        SchemaV2TimingMode, SchemaV2WindowTarget,
    },
};

const SOURCE_ID: u64 = SYNTHETIC_EVENT_MARKER;
const CLEANUP_ATTEMPTS: usize = 2;
/// How often a run that holds input looks whether its window is still in front.
const FRONT_CHECK_INTERVAL: Duration = Duration::from_millis(50);
/// The second failure in a row counts, so that one slow answer does not end a run.
const FRONT_CHECK_FAILURES: u32 = 2;
/// How long the pointer has to be over the chosen window before the first click
/// that lands where the pointer is.
const POINTER_SETTLE_TIME: Duration = Duration::from_millis(300);
const POINTER_CHECK_INTERVAL_MS: u64 = 50;
/// How soon a press is tried again when the user moved the pointer meanwhile.
const POINTER_RETRY_MS: u64 = 15;
/// How long another app may be in front before a run that waits for the pointer ends.
/// macOS takes a moment to say which app came to the front.
const OTHER_APP_TIME: Duration = Duration::from_millis(500);
/// How long a refused step waits to see whether this app came to the front. Nothing
/// is held meanwhile, and macOS can take a while to say so, such as in Stage Manager.
const THIS_APP_TIME: Duration = Duration::from_secs(1);
const THIS_APP_CHECK_INTERVAL: Duration = Duration::from_millis(15);
/// How long the start of a run, or going on after a pause, tries again when the
/// chosen app is too busy to answer.
const BUSY_APP_TIME: Duration = Duration::from_secs(2);
const BUSY_APP_RETRY: Duration = Duration::from_millis(50);
/// How often a run that waits for the user looks whether its window still exists.
const TARGET_CHECK_INTERVAL: Duration = Duration::from_secs(1);
/// A window can be missing for a moment while macOS switches between screens.
const TARGET_CHECK_FAILURES: u32 = 3;
/// A run says that it waits only after this, so that the words do not flicker.
const SHOW_WAITING_AFTER: Duration = Duration::from_millis(200);
/// The shortest time between two clicks of a clicker.
const CLICK_GAP: Duration = Duration::from_millis(10);
/// Presses this close together are one double-click. macOS leaves the counting to
/// whoever posts them.
const DOUBLE_CLICK_TIME_MS: u64 = 500;
const DOUBLE_CLICK_REAL_TIME: Duration = Duration::from_millis(1_500);
const DOUBLE_CLICK_DISTANCE: f64 = 4.0;
/// The second refusal of a resting pointer counts, so that one slow answer does not
/// end a run.
const POINTER_FAILURES: u32 = 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DispatchEvidence {
    PostIssuedTargetObserved,
    PostIssuedUnobserved,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum DispatchFailure {
    DefinitelyNotIssued(String),
    IssuedUnobserved(String),
}

impl DispatchFailure {
    fn message(self) -> String {
        match self {
            Self::DefinitelyNotIssued(message) | Self::IssuedUnobserved(message) => message,
        }
    }
}

impl From<String> for DispatchFailure {
    fn from(message: String) -> Self {
        Self::DefinitelyNotIssued(message)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CleanupState {
    Verified,
    CleanupUnverified,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum MacosEventKind {
    Key {
        key_code: u16,
        down: bool,
    },
    PointerMove {
        x: f64,
        y: f64,
        drag_button: Option<SchemaV2MouseButton>,
    },
    Button {
        button: SchemaV2MouseButton,
        down: bool,
        x: f64,
        y: f64,
        /// 1 for a click, 2 for the second click of a double-click, and so on.
        clicks: u32,
    },
    VerticalScroll {
        lines: i32,
        x: f64,
        y: f64,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct MacosEvent {
    pub(crate) source_id: u64,
    pub(crate) kind: MacosEventKind,
    pub(crate) destination: Option<SchemaV2PointerPosition>,
}

#[derive(Clone)]
pub(crate) struct PlaybackControl {
    pub(crate) expected_generation: u64,
    pub(crate) generation: Arc<AtomicU64>,
    pub(crate) cancelled: Arc<AtomicBool>,
    pub(crate) paused: Arc<AtomicBool>,
    pub(crate) pause_epoch: Arc<AtomicU64>,
    pub(crate) visual_pause: Option<u64>,
    /// Told when the run starts or stops waiting because this app is in front.
    pub(crate) show_waiting: Arc<dyn Fn(bool) + Send + Sync>,
}

impl PlaybackControl {
    fn require_current(&self) -> Result<(), String> {
        if self.cancelled.load(Ordering::SeqCst)
            || self.visual_pause.is_some_and(|expected| {
                self.pause_epoch.load(Ordering::SeqCst) != expected
                    || self.paused.load(Ordering::SeqCst)
            })
            || self.generation.load(Ordering::SeqCst) != self.expected_generation
        {
            Err("macOS playback was cancelled, emergency-stopped, or superseded".into())
        } else {
            Ok(())
        }
    }
}

/// `commit` owns the final destination/cancellation gate and the post as one
/// indivisible operation. Implementations must repeat all ordinary safety
/// checks immediately before their sink and must not offer a fallback sink.
pub(crate) trait MacosPlaybackAdapter {
    fn preflight(
        &self,
        target: &SchemaV2WindowTarget,
        control: &PlaybackControl,
    ) -> Result<(), String>;
    fn focus(&self, target: &SchemaV2WindowTarget, control: &PlaybackControl)
        -> Result<(), String>;
    fn current_topology(&self) -> Result<crate::schema_v2::SchemaV2DisplayTopology, String>;
    fn current_cursor(&self) -> Result<(f64, f64), String>;
    /// Whether a click at this place would reach the window.
    fn check_pointer(
        &self,
        target: &SchemaV2WindowTarget,
        position: &SchemaV2PointerPosition,
        control: &PlaybackControl,
    ) -> Result<(), String>;
    fn commit(
        &self,
        target: &SchemaV2WindowTarget,
        event: &MacosEvent,
        control: &PlaybackControl,
    ) -> Result<DispatchEvidence, DispatchFailure>;
    /// Whether the window still has the keyboard.
    fn require_in_front(
        &self,
        target: &SchemaV2WindowTarget,
        control: &PlaybackControl,
    ) -> Result<(), String>;
    /// Whether the window can still be brought back to the front.
    fn require_present(&self, target: &SchemaV2WindowTarget) -> Result<(), String>;
    /// Whether a window of this app has the keyboard.
    fn this_app_in_front(&self) -> bool;
    /// Cleanup deliberately has no target or ordinary permission argument.
    /// It must try to release synthetic ownership even after destination loss.
    fn commit_cleanup(&self, event: &MacosEvent) -> Result<DispatchEvidence, String>;
}

#[derive(Debug, Clone, PartialEq)]
enum HeldIdentity {
    Key(u16),
    Button(SchemaV2MouseButton),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HeldPhase {
    PendingDown,
    Held,
}

#[derive(Debug, Clone, PartialEq)]
struct HeldInput {
    identity: HeldIdentity,
    phase: HeldPhase,
}

#[derive(Default)]
struct PlaybackState {
    running: bool,
    stop_requests: usize,
    shutting_down: bool,
    active_cancel: Option<Arc<AtomicBool>>,
    cleanup_unverified: bool,
    held: Vec<HeldInput>,
}

/// What a run last saw of its window while it held input.
#[derive(Default)]
struct FrontWatch {
    checked: Cell<Option<Instant>>,
    failures: Cell<u32>,
    lost: Cell<bool>,
}

impl FrontWatch {
    fn reset(&self) {
        self.checked.set(None);
        self.failures.set(0);
        self.lost.set(false);
    }
}

/// The last press of a run, to tell which presses are one double-click.
struct LastPress {
    button: SchemaV2MouseButton,
    place: (f64, f64),
    clicks: u32,
    at: Instant,
}

/// Counts presses that belong together. The waits that the macro plans decide, so
/// that slow checks do not split a double-click. The time that really passed and
/// the place where the press landed must also fit, because the run may have waited
/// for the pointer, for a check of the screen or for the user.
#[derive(Default)]
struct ClickCounter {
    last: Option<LastPress>,
    planned_ms: u64,
}

impl ClickCounter {
    fn wait(&mut self, ms: u64) {
        self.planned_ms = self.planned_ms.saturating_add(ms);
    }

    /// Sets how many clicks this press or release belongs to.
    fn count(&self, event: &mut MacosEvent) {
        let MacosEventKind::Button {
            button,
            down,
            x,
            y,
            clicks,
        } = &mut event.kind
        else {
            return;
        };
        *clicks = match self.last.as_ref().filter(|last| last.button == *button) {
            Some(last) if !*down => last.clicks,
            Some(last)
                if self.planned_ms <= DOUBLE_CLICK_TIME_MS
                    && last.at.elapsed() <= DOUBLE_CLICK_REAL_TIME
                    && (last.place.0 - *x).abs() <= DOUBLE_CLICK_DISTANCE
                    && (last.place.1 - *y).abs() <= DOUBLE_CLICK_DISTANCE =>
            {
                last.clicks + 1
            }
            _ => 1,
        };
    }

    fn posted(&mut self, kind: &MacosEventKind) {
        if let MacosEventKind::Button {
            button,
            down: true,
            x,
            y,
            clicks,
        } = *kind
        {
            self.last = Some(LastPress {
                button,
                place: (x, y),
                clicks,
                at: Instant::now(),
            });
            self.planned_ms = 0;
        }
    }
}

pub(crate) struct StopRequest<'a> {
    state: &'a Mutex<PlaybackState>,
}

impl Drop for StopRequest<'_> {
    fn drop(&mut self) {
        self.state.lock().stop_requests -= 1;
    }
}

pub(crate) struct MacosPlaybackCore<A> {
    adapter: A,
    state: Mutex<PlaybackState>,
    cleanup_gate: Mutex<()>,
    dispatch_gate: Mutex<()>,
    stop_gate: Mutex<()>,
    stopped: Condvar,
}

impl<A: MacosPlaybackAdapter> MacosPlaybackCore<A> {
    pub(crate) fn new(adapter: A) -> Self {
        Self {
            adapter,
            state: Mutex::new(PlaybackState::default()),
            cleanup_gate: Mutex::new(()),
            dispatch_gate: Mutex::new(()),
            stop_gate: Mutex::new(()),
            stopped: Condvar::new(),
        }
    }

    pub(crate) fn cleanup_state(&self) -> CleanupState {
        if self.state.lock().cleanup_unverified {
            CleanupState::CleanupUnverified
        } else {
            CleanupState::Verified
        }
    }

    pub(crate) fn execute(
        &self,
        profile: &SchemaV2MacroProfile,
        control: PlaybackControl,
    ) -> Result<(), String> {
        self.execute_with_visual(profile, control, None)
    }

    pub(crate) fn execute_with_visual(
        &self,
        profile: &SchemaV2MacroProfile,
        control: PlaybackControl,
        visual: Option<&dyn crate::visual::VisualDecider>,
    ) -> Result<(), String> {
        // A cleanup retry owns this same gate through its ledger replacement,
        // so a new run cannot reserve input while retry is reconciling state.
        let start_gate = self.cleanup_gate.lock();
        {
            let mut state = self.state.lock();
            if state.running {
                return Err("another macOS playback is already running".into());
            }
            if state.stop_requests != 0 {
                return Err("macOS playback is stopping and cannot restart yet".into());
            }
            if state.shutting_down {
                return Err("macOS playback has shut down and cannot restart".into());
            }
            if state.cleanup_unverified || !state.held.is_empty() {
                return Err(
                    "macOS playback is blocked until held-input cleanup is verified".into(),
                );
            }
            state.running = true;
            state.active_cancel = Some(control.cancelled.clone());
        }
        drop(start_gate);

        let result = self.execute_inner(profile, &control, visual);
        let cleanup = if self.finish_for_stop_request() {
            Ok(())
        } else {
            let cleanup = {
                let _cleanup = self.cleanup_gate.lock();
                self.release_all()
            };
            self.finish(&mut self.state.lock());
            cleanup
        };
        match (result, cleanup) {
            (Ok(()), Ok(())) => Ok(()),
            (Err(error), Ok(())) => Err(error),
            (Ok(()), Err(cleanup)) => Err(cleanup),
            (Err(error), Err(cleanup)) => Err(format!("{error}; {cleanup}")),
        }
    }

    /// Ends the run without releasing held input when a stop or shutdown waits for
    /// it, because each of them releases everything itself afterwards. They can
    /// wait on the main thread, where a release from this worker would have to run
    /// and could only time out. Deciding and ending under one lock means that a
    /// later request cannot be missed.
    fn finish_for_stop_request(&self) -> bool {
        let mut state = self.state.lock();
        if state.stop_requests == 0 && !state.shutting_down {
            return false;
        }
        state.cleanup_unverified = !state.held.is_empty();
        self.finish(&mut state);
        true
    }

    fn finish(&self, state: &mut PlaybackState) {
        state.running = false;
        state.active_cancel = None;
        self.stopped.notify_all();
    }

    pub(crate) fn retry_cleanup(&self) -> Result<(), String> {
        let _cleanup = self.cleanup_gate.lock();
        if self.state.lock().running {
            return Err("cannot retry cleanup while macOS playback is running".into());
        }
        self.release_all()
    }

    pub(crate) fn cancel_and_wait(&self) -> Result<(), String> {
        // Count the request before waiting for another stop owner. A run cannot
        // start in the handoff between concurrent UI, emergency, or lifecycle
        // stop sources.
        let _request = self.request_stop();
        let _stop = self.stop_gate.lock();
        let active_cancel = self.state.lock().active_cancel.clone();
        if let Some(cancel) = active_cancel {
            // Publish cancellation immediately so a native validation already
            // inside the dispatch gate observes it before reaching its sink.
            cancel.store(true, Ordering::SeqCst);
            // Then wait for any already-linearized dispatch/observation to
            // finish before terminal cleanup begins.
            let _dispatch = self.dispatch_gate.lock();
        }
        let mut state = self.state.lock();
        while state.running {
            self.stopped.wait(&mut state);
        }
        drop(state);
        let _cleanup = self.cleanup_gate.lock();
        self.release_all()
    }

    /// Announces a stop until the guard is dropped. Take it before cancelling a run
    /// in any other way, and call `cancel_and_wait` while holding it: the run then
    /// leaves the release of held input to that call.
    pub(crate) fn request_stop(&self) -> StopRequest<'_> {
        self.state.lock().stop_requests += 1;
        StopRequest { state: &self.state }
    }

    /// Whether a stop is under way that still releases held input itself.
    pub(crate) fn stop_is_pending(&self) -> bool {
        self.state.lock().stop_requests != 0
    }

    /// Announces the shutdown. Call it before cancelling a run in any other way, and
    /// `shutdown` afterwards, which releases held input.
    pub(crate) fn begin_shutdown(&self) {
        self.state.lock().shutting_down = true;
    }

    pub(crate) fn shutdown(&self) -> Result<(), String> {
        self.begin_shutdown();
        let _stop = self.stop_gate.lock();
        let active_cancel = self.state.lock().active_cancel.clone();
        if let Some(cancel) = active_cancel {
            // As with ordinary Stop, publish before waiting so an in-progress
            // native gate can fail closed before its sink.
            cancel.store(true, Ordering::SeqCst);
            let _dispatch = self.dispatch_gate.lock();
        }
        let mut state = self.state.lock();
        while state.running {
            self.stopped.wait(&mut state);
        }
        drop(state);
        let _cleanup = self.cleanup_gate.lock();
        self.release_all()
    }

    fn execute_inner(
        &self,
        profile: &SchemaV2MacroProfile,
        control: &PlaybackControl,
        visual: Option<&dyn crate::visual::VisualDecider>,
    ) -> Result<(), String> {
        // Full profile validation precedes native interpretation. This also
        // rejects foreign keys without coercing their stored representation.
        profile.platform_payload()?;
        if profile.platform != MacroPlatform::Macos {
            return Err("macOS playback refuses a foreign-platform macro".into());
        }
        let target = match &profile.target {
            SchemaV2TargetSpec::Window {
                target: target @ SchemaV2WindowTarget::Macos { .. },
            } => target,
            SchemaV2TargetSpec::Global { .. } => {
                return Err(
                    "macOS Global playback is unsupported and no input was constructed".into(),
                )
            }
            SchemaV2TargetSpec::Window { .. } => {
                return Err("macOS playback refuses a foreign target".into())
            }
        };

        ensure_runnable(profile)?;
        control.require_current()?;
        // A pause from here on means that the window has to come back to the front.
        let seen_pause = Cell::new(control.pause_epoch.load(Ordering::SeqCst));
        ask_busy_app(control, || self.adapter.preflight(target, control))?;
        control.require_current()?;
        if let Err(error) = ask_busy_app(control, || self.adapter.focus(target, control)) {
            // After a pause the window is brought to the front again.
            if control.pause_epoch.load(Ordering::SeqCst) == seen_pause.get() {
                return Err(error);
            }
            control.require_current()?;
        }

        let front = FrontWatch::default();
        let cancelled = || {
            control.require_current().is_err()
                || self.lost_window_while_holding(target, control, &front)
        };
        // A wait ends early when the user stops the run or its window went away.
        let interrupted = || {
            if front.lost.get() {
                Err("The chosen window was no longer in front, so every key and button was let go and the run ended.".to_string())
            } else {
                Ok(())
            }
        };
        let mut initial_clock = ActiveClock::new(control.paused.load(Ordering::SeqCst));
        if !playback::wait_with_control_probe(
            profile.playback.initial_delay_ms.get(),
            &cancelled,
            &control.paused,
            &mut initial_clock,
            None,
        ) {
            return interrupted();
        }
        let at_pointer = profile.playback.use_current_position
            && profile
                .steps
                .iter()
                .any(|step| step_enabled(step) && dependent_pointer_position(step).is_some());
        if !self.wait_until_ready(
            target,
            control,
            &mut initial_clock,
            &seen_pause,
            at_pointer,
            at_pointer,
        )? {
            return interrupted();
        }
        let duration_limit = profile
            .playback
            .duration_ms
            .map(|value| Duration::from_millis(value.get()));
        let mut clock = ActiveClock::new(control.paused.load(Ordering::SeqCst));
        let not_paused = AtomicBool::new(false);
        let enabled_steps: Vec<_> = profile
            .steps
            .iter()
            .filter(|step| step_enabled(step))
            .collect();
        if let Some(visual) = visual {
            visual.validate_steps(&enabled_steps.iter().map(|s| s.id()).collect::<Vec<_>>())?;
        }
        let runs = (!profile.playback.run_until_stopped)
            .then_some(u64::from(profile.playback.repeat_count));
        let paces_clicks = is_clicker(&enabled_steps, &profile.playback)
            && !visual.is_some_and(|v| enabled_steps.iter().any(|s| v.has_condition(s.id())));
        let mut click_due = Duration::ZERO;
        let mut run: u64 = 0;
        'repeat: loop {
            run += 1;
            // A press that was let go early, so that its own release is left out.
            let mut let_go: Option<HeldIdentity> = None;
            let mut counter = ClickCounter::default();
            let mut cursor = 0;
            while cursor < enabled_steps.len() {
                let step = enabled_steps[cursor];
                control.require_current()?;
                if !step_enabled(step) {
                    continue;
                }
                if playback::duration_expired(&mut clock, &control.paused, duration_limit) {
                    break 'repeat;
                }
                let release = release_identity(step);
                if release.is_some() && release == let_go {
                    let_go = None;
                    cursor += 1;
                    continue;
                }
                let step_visual = visual.filter(|v| v.has_condition(step.id()));
                // A pause waits until a click or key press that has begun is over.
                let finishes_press = step_visual.is_none()
                    && release.is_some_and(|identity| self.holds_only(&identity));
                let delay_ms = step_delay_ms(step, &profile.playback);
                if !playback::wait_with_control_probe(
                    delay_ms,
                    &cancelled,
                    if finishes_press {
                        &not_paused
                    } else {
                        &control.paused
                    },
                    &mut clock,
                    duration_limit,
                ) {
                    if front.lost.get() {
                        if let Some(released) = self.set_aside_for_this_app(
                            &enabled_steps,
                            cursor,
                            at_pointer,
                            control,
                        )? {
                            front.reset();
                            let_go = released;
                            continue;
                        }
                    }
                    return interrupted();
                }
                counter.wait(delay_ms);
                if self.state.lock().held.is_empty()
                    && !self.wait_until_ready(
                        target,
                        control,
                        &mut clock,
                        &seen_pause,
                        at_pointer,
                        false,
                    )?
                {
                    return interrupted();
                }
                let guarded = PlaybackControl {
                    visual_pause: step_visual.map(|_| control.pause_epoch.load(Ordering::SeqCst)),
                    ..control.clone()
                };
                if let Some(visual) = step_visual {
                    let held = !self.state.lock().held.is_empty();
                    let deadline =
                        clock.deadline(control.paused.load(Ordering::SeqCst), duration_limit);
                    let out_of_time = std::cell::Cell::new(false);
                    let decision = visual.outcome(step.id(), held, &|| {
                        if deadline.is_some_and(|end| std::time::Instant::now() >= end) {
                            out_of_time.set(true);
                        }
                        guarded.require_current().is_err()
                            || out_of_time.get()
                            || self.lost_window_while_holding(target, control, &front)
                    });
                    interrupted()?;
                    guarded.require_current()?;
                    if decision.is_err() && out_of_time.get() {
                        return Ok(());
                    }
                    let decision = decision?;
                    if decision.position.is_some() {
                        return Err("macOS playback cannot use the matched place".into());
                    }
                    match decision.outcome {
                        crate::visual::Outcome::Continue {} => {}
                        crate::visual::Outcome::Stop {} => return Ok(()),
                        crate::visual::Outcome::ExitLoop {} => {
                            return Err("macOS playback has no loops to leave".into())
                        }
                        crate::visual::Outcome::SkipClick {} => {
                            return Err("macOS playback cannot skip a whole click".into())
                        }
                        crate::visual::Outcome::Skip {} => {
                            cursor += 1;
                            continue;
                        }
                        crate::visual::Outcome::Jump { step_id } => {
                            cursor = enabled_steps
                                .iter()
                                .enumerate()
                                .skip(cursor + 1)
                                .find(|(_, s)| s.id() == step_id)
                                .map(|(i, _)| i)
                                .ok_or("invalid visual branch destination")?;
                            continue;
                        }
                    }
                    if !playback::wait_with_control_probe(
                        0,
                        &|| guarded.require_current().is_err(),
                        &control.paused,
                        &mut clock,
                        duration_limit,
                    ) {
                        return interrupted();
                    }
                    guarded.require_current()?;
                }
                if let SchemaV2InputStep::Wait { duration_ms, .. } = step {
                    if !playback::wait_with_control_probe(
                        duration_ms.get(),
                        &cancelled,
                        &control.paused,
                        &mut clock,
                        duration_limit,
                    ) {
                        if front.lost.get() {
                            if let Some(released) = self.set_aside_for_this_app(
                                &enabled_steps,
                                cursor,
                                at_pointer,
                                control,
                            )? {
                                front.reset();
                                let_go = released;
                                cursor += 1;
                                continue;
                            }
                        }
                        return interrupted();
                    }
                    counter.wait(duration_ms.get());
                    cursor += 1;
                    continue;
                }
                let dispatched = if at_pointer && dependent_pointer_position(step).is_some() {
                    self.dispatch_at_pointer(target, step, &mut counter, &guarded, &mut || {
                        playback::wait_with_control_probe(
                            POINTER_RETRY_MS,
                            &cancelled,
                            &control.paused,
                            &mut clock,
                            duration_limit,
                        )
                    })
                } else {
                    self.dispatch_step(target, step, &mut counter, &guarded)
                        .map(|()| true)
                };
                match dispatched {
                    Ok(true) => cursor += 1,
                    Ok(false) => return interrupted(),
                    Err(error) => {
                        // The user may have gone back to this app, such as to press
                        // Pause. Then the run waits instead of ending.
                        let issued = matches!(error, DispatchFailure::IssuedUnobserved(_));
                        // A press that was posted is over once it is let go. Any other
                        // step that failed is still to come.
                        let next = cursor + usize::from(issued && is_press(step));
                        let Some(released) =
                            self.set_aside_for_this_app(&enabled_steps, next, at_pointer, control)?
                        else {
                            return Err(error.message());
                        };
                        front.reset();
                        // The release of what was let go is left out when it comes.
                        // A release that was posted has already had its turn.
                        let_go = released.filter(|_| !(issued && next == cursor));
                        cursor += usize::from(issued);
                    }
                }
            }
            if runs.is_some_and(|runs| run >= runs) {
                break;
            }
            let mut delay_ms = profile.playback.repeat_delay_ms.get();
            if paces_clicks {
                // The checks around a click take time. The next click is due when the
                // user asked for it, not that much later.
                let now = clock.tick(control.paused.load(Ordering::SeqCst));
                let interval = Duration::from_millis(delay_ms);
                let wait = (click_due + interval)
                    .saturating_sub(now)
                    .max(interval.min(CLICK_GAP));
                click_due = now + wait;
                delay_ms = wait.as_millis() as u64;
            }
            if !playback::wait_with_control_probe(
                delay_ms,
                &cancelled,
                &control.paused,
                &mut clock,
                duration_limit,
            ) {
                return interrupted();
            }
        }
        Ok(())
    }

    /// Input that is still held would go to whatever is in front now.
    fn lost_window_while_holding(
        &self,
        target: &SchemaV2WindowTarget,
        control: &PlaybackControl,
        front: &FrontWatch,
    ) -> bool {
        if front.lost.get() {
            return true;
        }
        if self.state.lock().held.is_empty()
            || front
                .checked
                .get()
                .is_some_and(|at| at.elapsed() < FRONT_CHECK_INTERVAL)
        {
            return false;
        }
        let result = self.adapter.require_in_front(target, control);
        front.checked.set(Some(Instant::now()));
        if result.is_ok() || control.require_current().is_err() {
            front.failures.set(0);
            return false;
        }
        front.failures.set(front.failures.get() + 1);
        front.lost.set(front.failures.get() >= FRONT_CHECK_FAILURES);
        front.lost.get()
    }

    /// Waits while a window of this app is in front, so that the user can look around
    /// or press Pause, and brings the chosen window back after a pause. A run that
    /// clicks where the pointer is then also waits until the pointer rests over the
    /// window, because it is still where the user pressed the button.
    /// This does not count as running time. Returns false when the run was cancelled.
    fn wait_until_ready(
        &self,
        target: &SchemaV2WindowTarget,
        control: &PlaybackControl,
        clock: &mut ActiveClock,
        seen_pause: &Cell<u64>,
        at_pointer: bool,
        mut needs_pointer: bool,
    ) -> Result<bool, String> {
        let pause = || control.pause_epoch.load(Ordering::SeqCst);
        if !needs_pointer && pause() == seen_pause.get() && !self.adapter.this_app_in_front() {
            return Ok(true);
        }
        clock.tick(true);
        let mut there_since: Option<Instant> = None;
        let mut other_app_since: Option<Instant> = None;
        // Since when the run waits for the user to come back from this app.
        let mut away_since: Option<Instant> = None;
        let mut target_checked = Instant::now();
        let mut target_missing = 0;
        let mut shown = false;
        let ready = loop {
            if control.require_current().is_err() {
                break false;
            }
            if control.paused.load(Ordering::SeqCst) {
                (there_since, other_app_since, away_since) = (None, None, None);
            } else {
                let epoch = pause();
                if epoch != seen_pause.get() {
                    if let Err(error) =
                        ask_busy_app(control, || self.adapter.focus(target, control))
                    {
                        // Another pause meanwhile; the window comes back after that.
                        if pause() != epoch {
                            continue;
                        }
                        return Err(error);
                    }
                    seen_pause.set(epoch);
                    needs_pointer = at_pointer;
                    (there_since, other_app_since, away_since) = (None, None, None);
                }
                let this_app = self.adapter.this_app_in_front();
                if this_app {
                    away_since.get_or_insert_with(Instant::now);
                    needs_pointer = at_pointer;
                }
                let there = !this_app
                    && if needs_pointer {
                        self.pointer_position()
                            .and_then(|position| {
                                self.adapter.check_pointer(target, &position, control)
                            })
                            .is_ok()
                    } else {
                        self.adapter.require_in_front(target, control).is_ok()
                    };
                if there {
                    other_app_since = None;
                    if there_since.get_or_insert_with(Instant::now).elapsed() >= POINTER_SETTLE_TIME
                    {
                        break true;
                    }
                } else {
                    there_since = None;
                    let front = self.adapter.require_in_front(target, control);
                    // An app that does not answer can still be in front.
                    let in_front = front.is_ok();
                    let busy = front.err().filter(|error| is_busy(error));
                    let limit = if busy.is_some() {
                        BUSY_APP_TIME
                    } else {
                        OTHER_APP_TIME
                    };
                    if !this_app && in_front {
                        (other_app_since, away_since) = (None, None);
                    } else if this_app || away_since.is_some() {
                        // From this app the user may go through others on the way back.
                        other_app_since = None;
                    } else if other_app_since.get_or_insert_with(Instant::now).elapsed() >= limit
                        && control.require_current().is_ok()
                    {
                        if let Some(error) = busy {
                            return Err(error);
                        }
                        return Err(if at_pointer {
                            "Another window came to the front before the pointer was over the chosen window, so nothing was clicked."
                        } else {
                            "The chosen window was no longer in front, so the run ended."
                        }
                        .into());
                    }
                }
                if away_since.is_none() {
                    target_missing = 0;
                } else if target_checked.elapsed() >= TARGET_CHECK_INTERVAL {
                    target_checked = Instant::now();
                    match self.adapter.require_present(target) {
                        Ok(()) => target_missing = 0,
                        Err(error) if is_busy(&error) => {}
                        Err(error) => {
                            target_missing += 1;
                            if target_missing >= TARGET_CHECK_FAILURES
                                && control.require_current().is_ok()
                            {
                                return Err(error);
                            }
                        }
                    }
                }
                let waits = away_since.is_some_and(|since| since.elapsed() >= SHOW_WAITING_AFTER);
                if waits != shown {
                    (control.show_waiting)(waits);
                    shown = waits;
                }
            }
            std::thread::sleep(Duration::from_millis(POINTER_CHECK_INTERVAL_MS));
        };
        clock.tick(control.paused.load(Ordering::SeqCst));
        if shown && ready {
            (control.show_waiting)(false);
        }
        Ok(ready)
    }

    fn holds_only(&self, identity: &HeldIdentity) -> bool {
        matches!(self.state.lock().held.as_slice(), [held] if held.identity == *identity)
    }

    /// Whether this app came to the front. A window can cover the chosen one a moment
    /// before macOS says that its app is in front.
    fn this_app_came_forward(&self, control: &PlaybackControl) -> bool {
        let started = Instant::now();
        while control.require_current().is_ok() {
            if self.adapter.this_app_in_front() {
                return true;
            }
            if started.elapsed() >= THIS_APP_TIME {
                break;
            }
            std::thread::sleep(THIS_APP_CHECK_INTERVAL);
        }
        false
    }

    /// Lets go of a click or key press that was interrupted because the user went to
    /// this app, so that the run can wait there. `next` is the first step that is still
    /// to come. Returns what was let go, or None when the run has to end: another app
    /// came forward, or the macro does more while it holds the input, such as a drag.
    fn set_aside_for_this_app(
        &self,
        steps: &[&SchemaV2InputStep],
        next: usize,
        at_pointer: bool,
        control: &PlaybackControl,
    ) -> Result<Option<Option<HeldIdentity>>, String> {
        // A stop lets go of everything itself.
        if control.require_current().is_err() || self.stop_is_pending() {
            return Ok(None);
        }
        let held = self.state.lock().held.clone();
        let identity = match held.as_slice() {
            [] => None,
            [held] => {
                let is_wait =
                    |step: &&&SchemaV2InputStep| matches!(step, SchemaV2InputStep::Wait { .. });
                let release = steps[next..].iter().find(|step| !is_wait(step));
                let press = steps[..next].iter().rfind(|step| !is_wait(step));
                let (Some(press), Some(release)) = (press, release) else {
                    return Ok(None);
                };
                if release_identity(release).as_ref() != Some(&held.identity)
                    || !is_press(press)
                    || (!at_pointer
                        && dependent_pointer_position(press) != dependent_pointer_position(release))
                {
                    return Ok(None);
                }
                Some(held.identity.clone())
            }
            _ => return Ok(None),
        };
        if identity.is_some() {
            let _cleanup = self.cleanup_gate.lock();
            self.release_all()?;
        }
        Ok(self.this_app_came_forward(control).then_some(identity))
    }

    fn pointer_position(&self) -> Result<SchemaV2PointerPosition, String> {
        let (x, y) = self.adapter.current_cursor()?;
        SchemaV2PointerPosition::macos_quartz_global(x, y, self.adapter.current_topology()?)
    }

    /// Clicks or scrolls where the pointer is, without moving it. `wait` returns
    /// false when the run is over, and so does this.
    fn dispatch_at_pointer(
        &self,
        target: &SchemaV2WindowTarget,
        step: &SchemaV2InputStep,
        counter: &mut ClickCounter,
        control: &PlaybackControl,
        wait: &mut dyn FnMut() -> bool,
    ) -> Result<bool, DispatchFailure> {
        let (template, down_identity, up_identity) = construct_event(step)?;
        let mut failures = 0;
        loop {
            control.require_current()?;
            let position = self.pointer_position()?;
            let mut event = template.clone();
            if let MacosEventKind::Button { x, y, .. }
            | MacosEventKind::VerticalScroll { x, y, .. } = &mut event.kind
            {
                (*x, *y) = (position.x.get(), position.y.get());
            }
            counter.count(&mut event);
            if let Some(identity) = &up_identity {
                // The release belongs to the press, wherever the pointer is by now.
                // It must not wait for the pointer to rest.
                event.destination = None;
                self.try_commit_event(target, event, None, control)?;
                remove_held(&mut self.state.lock().held, identity);
                return Ok(true);
            }
            event.destination = Some(position.clone());
            let kind = event.kind.clone();
            let error = match self.try_commit_event(target, event, down_identity.clone(), control) {
                Ok(()) => {
                    counter.posted(&kind);
                    return Ok(true);
                }
                Err(error @ DispatchFailure::IssuedUnobserved(_)) => return Err(error),
                Err(DispatchFailure::DefinitelyNotIssued(error)) => error,
            };
            control.require_current()?;
            // The checks take a moment. If the user moved the pointer meanwhile,
            // nothing was posted, and the new place is checked from the start.
            if points_match(
                self.adapter.current_cursor()?,
                (position.x.get(), position.y.get()),
            ) {
                failures += 1;
                if failures >= POINTER_FAILURES {
                    return Err(DispatchFailure::DefinitelyNotIssued(
                        if error.contains("macOS pointer destination") {
                            "The pointer left the chosen window, or something covers the window there, so the run ended.".into()
                        } else {
                            error
                        },
                    ));
                }
            } else {
                failures = 0;
            }
            if !wait() {
                return Ok(false);
            }
        }
    }

    fn dispatch_step(
        &self,
        target: &SchemaV2WindowTarget,
        step: &SchemaV2InputStep,
        counter: &mut ClickCounter,
        control: &PlaybackControl,
    ) -> Result<(), DispatchFailure> {
        // Classify support and native identity before any pointer move or sink.
        // Unsupported button/key/scroll data cannot cause a partial action.
        let (mut event, down_identity, up_identity) = construct_event(step)?;
        if let SchemaV2InputStep::PointerMove { position, .. } = step {
            self.require_exact_pointer(position)?;
        }
        if let MacosEventKind::PointerMove { drag_button, .. } = &mut event.kind {
            *drag_button = current_drag_button(&self.state.lock().held);
        }
        if let Some(position) = dependent_pointer_position(step) {
            self.require_exact_pointer(position)?;
            let move_event = MacosEvent {
                source_id: SOURCE_ID,
                kind: MacosEventKind::PointerMove {
                    x: position.x.get(),
                    y: position.y.get(),
                    drag_button: current_drag_button(&self.state.lock().held),
                },
                destination: Some(position.clone()),
            };
            // Even if it was issued, the action itself was not.
            self.try_commit_event(target, move_event, None, control)
                .map_err(DispatchFailure::message)?;
            let observed = self.adapter.current_cursor()?;
            if !points_match(observed, (position.x.get(), position.y.get())) {
                return Err(DispatchFailure::DefinitelyNotIssued(
                    "macOS cursor readback did not match the requested destination".into(),
                ));
            }
            control.require_current()?;
        }

        counter.count(&mut event);
        let kind = event.kind.clone();
        self.try_commit_event(target, event, down_identity, control)?;
        counter.posted(&kind);
        if let Some(identity) = up_identity {
            remove_held(&mut self.state.lock().held, &identity);
        }
        Ok(())
    }

    fn require_exact_pointer(&self, position: &SchemaV2PointerPosition) -> Result<(), String> {
        let topology = self.adapter.current_topology()?;
        match classify_macos_pointer_mapping(position, &topology) {
            SchemaV2PointerMappingStatus::Exact => Ok(()),
            SchemaV2PointerMappingStatus::TopologyChanged => {
                Err("macOS display topology changed since recording".into())
            }
            SchemaV2PointerMappingStatus::OutOfBounds => {
                Err("macOS pointer position is outside the active displays".into())
            }
            SchemaV2PointerMappingStatus::Ambiguous => {
                Err("macOS pointer position maps to overlapping displays".into())
            }
        }
    }

    fn try_commit_event(
        &self,
        target: &SchemaV2WindowTarget,
        event: MacosEvent,
        down_identity: Option<HeldIdentity>,
        control: &PlaybackControl,
    ) -> Result<(), DispatchFailure> {
        let reserved = down_identity
            .clone()
            .is_some_and(|identity| reserve_pending(&mut self.state.lock().held, identity));
        if let Err(error) = control.require_current() {
            if reserved {
                remove_held(
                    &mut self.state.lock().held,
                    down_identity
                        .as_ref()
                        .expect("a reservation has an identity"),
                );
            }
            return Err(DispatchFailure::DefinitelyNotIssued(error));
        }
        let _dispatch = self.dispatch_gate.lock();
        if let Err(error) = control.require_current() {
            if reserved {
                remove_held(
                    &mut self.state.lock().held,
                    down_identity
                        .as_ref()
                        .expect("a reservation has an identity"),
                );
            }
            return Err(DispatchFailure::DefinitelyNotIssued(error));
        }
        match self.adapter.commit(target, &event, control) {
            Ok(DispatchEvidence::PostIssuedTargetObserved) => {
                if let Some(identity) = down_identity {
                    promote_held(&mut self.state.lock().held, &identity);
                }
                Ok(())
            }
            Ok(DispatchEvidence::PostIssuedUnobserved) => Err(DispatchFailure::IssuedUnobserved(
                "macOS post was issued but destination observation was inconclusive".into(),
            )),
            Err(DispatchFailure::DefinitelyNotIssued(message)) => {
                if reserved {
                    remove_held(
                        &mut self.state.lock().held,
                        down_identity
                            .as_ref()
                            .expect("a reservation has an identity"),
                    );
                }
                Err(DispatchFailure::DefinitelyNotIssued(message))
            }
            Err(error @ DispatchFailure::IssuedUnobserved(_)) => Err(error),
        }
    }

    fn release_all(&self) -> Result<(), String> {
        let mut errors = Vec::new();
        let mut pending = {
            let mut state = self.state.lock();
            std::mem::take(&mut state.held)
        };
        let mut failed = Vec::new();
        while let Some(held) = pending.pop() {
            let event = match cleanup_event(&self.adapter, &held.identity) {
                Ok(event) => event,
                Err(error) => {
                    failed.push(held);
                    errors.push(error);
                    continue;
                }
            };
            let mut last_error = None;
            for attempt in 0..CLEANUP_ATTEMPTS {
                match self.adapter.commit_cleanup(&event) {
                    Ok(DispatchEvidence::PostIssuedTargetObserved) => {
                        last_error = None;
                        break;
                    }
                    Ok(DispatchEvidence::PostIssuedUnobserved) => {
                        last_error = Some("macOS release post was not observed".into());
                    }
                    Err(error) => last_error = Some(error),
                }
                if last_error.is_some() && attempt + 1 < CLEANUP_ATTEMPTS {
                    std::thread::sleep(Duration::from_millis(5));
                }
            }
            if let Some(error) = last_error {
                failed.push(held);
                errors.push(error);
            }
        }
        failed.reverse();
        let mut state = self.state.lock();
        state.held = failed;
        state.cleanup_unverified = !state.held.is_empty();
        if errors.is_empty() {
            Ok(())
        } else {
            Err(format!(
                "macOS held-input cleanup is unverified and new playback is blocked: {}",
                errors.join("; ")
            ))
        }
    }
}

#[cfg(test)]
// Keep platform-independent contract tests next to the core they exercise;
// the macOS-only native adapter follows so non-macOS test builds exclude it.
#[allow(clippy::items_after_test_module)]
mod tests {
    use std::{
        collections::VecDeque,
        sync::{
            atomic::{AtomicBool, AtomicU64, Ordering},
            mpsc, Arc, Barrier,
        },
    };

    use serde_json::{json, Value};

    use super::*;
    use crate::schema_v2::{
        SchemaV2DisplayBounds, SchemaV2DisplaySnapshot, SchemaV2DisplayTopology,
    };

    #[derive(Clone)]
    struct ObserverAdapter {
        log: Arc<Mutex<Vec<String>>>,
        topology: Arc<Mutex<SchemaV2DisplayTopology>>,
        cursor: Arc<Mutex<(f64, f64)>>,
        commits: Arc<Mutex<VecDeque<Result<DispatchEvidence, DispatchFailure>>>>,
        cleanups: Arc<Mutex<VecDeque<Result<DispatchEvidence, String>>>>,
        /// Set once the window is no longer in front.
        window_lost: Arc<AtomicBool>,
        window_closed: Arc<AtomicBool>,
        focus_errors: Arc<Mutex<VecDeque<String>>>,
        /// Set while this app is in front, which also covers the window.
        this_app: Arc<AtomicBool>,
        /// Places that the user moves the pointer to just before the next posts.
        moves: Arc<Mutex<VecDeque<(f64, f64)>>>,
        /// The post, counted from 1, at which this app comes to the front, and
        /// whether that post still reached the window.
        this_app_at: Arc<Mutex<Option<(usize, bool)>>>,
        came_forward: Arc<AtomicBool>,
        /// How long the checks of a step take.
        commit_time: Duration,
        /// The window covers what is left of this.
        window_right: f64,
        cancel_during_focus: Option<Arc<AtomicBool>>,
        cancel_at_commit: Option<Arc<AtomicBool>>,
        commit_pause: Arc<Mutex<Option<Arc<Barrier>>>>,
        cleanup_pause: Arc<Mutex<Option<Arc<Barrier>>>>,
    }

    impl ObserverAdapter {
        fn new(topology: SchemaV2DisplayTopology) -> Self {
            Self {
                log: Arc::new(Mutex::new(Vec::new())),
                topology: Arc::new(Mutex::new(topology)),
                cursor: Arc::new(Mutex::new((25.0, 30.0))),
                commits: Arc::new(Mutex::new(VecDeque::new())),
                cleanups: Arc::new(Mutex::new(VecDeque::new())),
                window_lost: Arc::new(AtomicBool::new(false)),
                window_closed: Arc::new(AtomicBool::new(false)),
                focus_errors: Arc::new(Mutex::new(VecDeque::new())),
                this_app: Arc::new(AtomicBool::new(false)),
                moves: Arc::new(Mutex::new(VecDeque::new())),
                this_app_at: Arc::new(Mutex::new(None)),
                came_forward: Arc::new(AtomicBool::new(false)),
                commit_time: Duration::ZERO,
                window_right: 700.0,
                cancel_during_focus: None,
                cancel_at_commit: None,
                commit_pause: Arc::new(Mutex::new(None)),
                cleanup_pause: Arc::new(Mutex::new(None)),
            }
        }

        fn events(&self) -> Vec<String> {
            self.log.lock().clone()
        }

        fn describe(prefix: &str, event: &MacosEvent) -> String {
            let kind = match event.kind {
                MacosEventKind::Key { key_code, down } => {
                    format!("key:{key_code}:{}", if down { "down" } else { "up" })
                }
                MacosEventKind::PointerMove { x, y, drag_button } => drag_button.map_or_else(
                    || format!("move:{x}:{y}"),
                    |button| format!("move:{x}:{y}:drag:{button:?}"),
                ),
                MacosEventKind::Button {
                    button,
                    down,
                    clicks,
                    ..
                } => {
                    format!("button:{button:?}:{}", if down { "down" } else { "up" })
                        + &(if clicks > 1 {
                            format!(":{clicks}")
                        } else {
                            String::new()
                        })
                }
                MacosEventKind::VerticalScroll { lines, .. } => format!("scroll:{lines}"),
            };
            format!("{prefix}:{kind}")
        }
    }

    impl MacosPlaybackAdapter for ObserverAdapter {
        fn preflight(
            &self,
            _target: &SchemaV2WindowTarget,
            control: &PlaybackControl,
        ) -> Result<(), String> {
            self.log.lock().push("preflight".into());
            control.require_current()
        }

        fn focus(
            &self,
            _target: &SchemaV2WindowTarget,
            control: &PlaybackControl,
        ) -> Result<(), String> {
            self.log.lock().push("focus".into());
            if let Some(error) = self.focus_errors.lock().pop_front() {
                return Err(error);
            }
            self.this_app.store(false, Ordering::SeqCst);
            if let Some(cancel) = &self.cancel_during_focus {
                cancel.store(true, Ordering::SeqCst);
            }
            control.require_current()
        }

        fn current_topology(&self) -> Result<SchemaV2DisplayTopology, String> {
            self.log.lock().push("topology".into());
            Ok(self.topology.lock().clone())
        }

        fn current_cursor(&self) -> Result<(f64, f64), String> {
            self.log.lock().push("cursor".into());
            Ok(*self.cursor.lock())
        }

        fn check_pointer(
            &self,
            _target: &SchemaV2WindowTarget,
            position: &SchemaV2PointerPosition,
            _control: &PlaybackControl,
        ) -> Result<(), String> {
            if position.x.get() < self.window_right && !self.this_app.load(Ordering::SeqCst) {
                Ok(())
            } else {
                Err("macOS pointer destination is covered".into())
            }
        }

        fn commit(
            &self,
            _target: &SchemaV2WindowTarget,
            event: &MacosEvent,
            control: &PlaybackControl,
        ) -> Result<DispatchEvidence, DispatchFailure> {
            self.log.lock().push("final-gate".into());
            if let Some(barrier) = self.commit_pause.lock().take() {
                barrier.wait();
                barrier.wait();
            }
            std::thread::sleep(self.commit_time);
            if let Some((left, issued)) = self.this_app_at.lock().as_mut() {
                *left = left.saturating_sub(1);
                if *left == 0 && !self.came_forward.swap(true, Ordering::SeqCst) {
                    self.this_app.store(true, Ordering::SeqCst);
                    if *issued {
                        self.log.lock().push(Self::describe("post", event));
                        return Err(DispatchFailure::IssuedUnobserved("not observed".into()));
                    }
                }
            }
            if self.this_app.load(Ordering::SeqCst) {
                return Err(DispatchFailure::DefinitelyNotIssued(
                    "macOS pointer destination is covered".into(),
                ));
            }
            if let Some(cancel) = &self.cancel_at_commit {
                cancel.store(true, Ordering::SeqCst);
            }
            control
                .require_current()
                .map_err(DispatchFailure::DefinitelyNotIssued)?;
            if let Some(place) = self.moves.lock().pop_front() {
                *self.cursor.lock() = place;
            }
            if let (Some(position), MacosEventKind::Button { .. }) =
                (&event.destination, &event.kind)
            {
                let place = (position.x.get(), position.y.get());
                if !points_match(*self.cursor.lock(), place) || place.0 >= self.window_right {
                    return Err(DispatchFailure::DefinitelyNotIssued(
                        "macOS pointer destination is covered".into(),
                    ));
                }
            }
            let outcome = self
                .commits
                .lock()
                .pop_front()
                .unwrap_or(Ok(DispatchEvidence::PostIssuedTargetObserved));
            if matches!(&outcome, Err(DispatchFailure::DefinitelyNotIssued(_))) {
                return outcome;
            }
            self.log.lock().push(Self::describe("post", event));
            if let MacosEventKind::PointerMove { x, y, .. } = event.kind {
                *self.cursor.lock() = (x, y);
            }
            outcome
        }

        fn require_in_front(
            &self,
            _target: &SchemaV2WindowTarget,
            _control: &PlaybackControl,
        ) -> Result<(), String> {
            if self.window_lost.load(Ordering::SeqCst) || self.this_app.load(Ordering::SeqCst) {
                Err("another window is in front".into())
            } else {
                Ok(())
            }
        }

        fn require_present(&self, _target: &SchemaV2WindowTarget) -> Result<(), String> {
            if self.window_closed.load(Ordering::SeqCst) {
                Err("the window was closed".into())
            } else {
                Ok(())
            }
        }

        fn this_app_in_front(&self) -> bool {
            self.this_app.load(Ordering::SeqCst)
        }

        fn commit_cleanup(&self, event: &MacosEvent) -> Result<DispatchEvidence, String> {
            self.log.lock().push(Self::describe("cleanup", event));
            if let Some(barrier) = self.cleanup_pause.lock().take() {
                barrier.wait();
                barrier.wait();
            }
            self.cleanups
                .lock()
                .pop_front()
                .unwrap_or(Ok(DispatchEvidence::PostIssuedTargetObserved))
        }
    }

    fn topology(id: u32) -> SchemaV2DisplayTopology {
        SchemaV2DisplayTopology::new(vec![SchemaV2DisplaySnapshot::new(
            id,
            true,
            SchemaV2DisplayBounds::new(0.0, 0.0, 800.0, 600.0).unwrap(),
            1600,
            1200,
            2.0,
            2.0,
        )
        .unwrap()])
        .unwrap()
    }

    fn position(topology: &SchemaV2DisplayTopology) -> Value {
        json!({
            "space": "macosQuartzGlobalPoints",
            "x": 25.0,
            "y": 30.0,
            "topology": topology,
        })
    }

    fn profile(target: Value, steps: Vec<Value>) -> SchemaV2MacroProfile {
        serde_json::from_value(json!({
            "schemaVersion": 2,
            "platform": "macos",
            "id": "phase5-contract",
            "name": "Phase 5 contract",
            "target": target,
            "trigger": { "kind": "manual" },
            "playback": {
                "repeatCount": 1,
                "durationMs": null,
                "initialDelayMs": 0,
                "repeatDelayMs": 0,
                "timingMode": "recorded",
                "fixedStepDelayMs": 0
            },
            "steps": steps,
            "notes": "",
            "createdAt": "2026-09-11T00:00:00Z",
            "updatedAt": "2026-09-11T00:00:00Z"
        }))
        .unwrap()
    }

    fn window_target() -> Value {
        json!({
            "kind": "window",
            "platform": "macos",
            "windowId": 42,
            "processId": 7,
            "bundleId": "com.example.Target",
            "executablePath": "/Applications/Target.app/Contents/MacOS/Target",
            "processStartedAt": "launch-date:1234",
            "userSessionId": "console:501",
            "title": "Target"
        })
    }

    fn key_step(kind: &str, id: &str, code: u16, label: &str) -> Value {
        json!({
            "type": kind,
            "id": id,
            "enabled": true,
            "delayMs": 0,
            "key": { "platform": "macos", "keyCode": code, "label": label }
        })
    }

    fn button_step(
        kind: &str,
        id: &str,
        button: &str,
        topology: &SchemaV2DisplayTopology,
    ) -> Value {
        json!({
            "type": kind,
            "id": id,
            "enabled": true,
            "delayMs": 0,
            "button": button,
            "position": position(topology)
        })
    }

    fn control(generation: Arc<AtomicU64>, cancelled: Arc<AtomicBool>) -> PlaybackControl {
        PlaybackControl {
            expected_generation: 1,
            generation,
            cancelled,
            paused: Arc::new(AtomicBool::new(false)),
            pause_epoch: Arc::new(AtomicU64::new(0)),
            visual_pause: None,
            show_waiting: Arc::new(|_| {}),
        }
    }
    struct ScriptedVisual {
        attach: &'static str,
        outcome: crate::visual::Outcome,
        fail: bool,
        cancel: Option<Arc<AtomicBool>>,
        pause_epoch: Option<Arc<AtomicU64>>,
    }
    impl crate::visual::VisualDecider for ScriptedVisual {
        fn has_condition(&self, id: &str) -> bool {
            id == self.attach
        }
        fn validate_steps(&self, _: &[&str]) -> Result<(), String> {
            Ok(())
        }
        fn outcome(
            &self,
            id: &str,
            held: bool,
            _: &dyn Fn() -> bool,
        ) -> Result<crate::condition_action::Decision, String> {
            if id != self.attach {
                return Ok(crate::visual::Outcome::Continue {}.into());
            }
            if held {
                return Err("visual condition reached while input held".into());
            }
            if self.fail {
                return Err("capture failure".into());
            }
            if let Some(cancel) = &self.cancel {
                cancel.store(true, Ordering::SeqCst);
            }
            if let Some(epoch) = &self.pause_epoch {
                epoch.fetch_add(2, Ordering::SeqCst);
            }
            Ok(self.outcome.clone().into())
        }
    }
    #[test]
    fn visual_branch_failure_cancellation_and_held_input_cleanup() {
        for (outcome, count) in [
            (
                crate::visual::Outcome::Jump {
                    step_id: "b-down".into(),
                },
                2,
            ),
            (crate::visual::Outcome::Stop {}, 0),
            (crate::visual::Outcome::Skip {}, 3),
        ] {
            let adapter = ObserverAdapter::new(topology(1));
            let core = MacosPlaybackCore::new(adapter.clone());
            let candidate = profile(
                window_target(),
                vec![
                    key_step("keyDown", "a-down", 0, "A"),
                    key_step("keyUp", "a-up", 0, "A"),
                    key_step("keyDown", "b-down", 1, "S"),
                    key_step("keyUp", "b-up", 1, "S"),
                ],
            );
            let visual = ScriptedVisual {
                attach: "a-down",
                outcome,
                fail: false,
                cancel: None,
                pause_epoch: None,
            };
            core.execute_with_visual(
                &candidate,
                control(
                    Arc::new(AtomicU64::new(1)),
                    Arc::new(AtomicBool::new(false)),
                ),
                Some(&visual),
            )
            .unwrap();
            assert_eq!(
                adapter
                    .events()
                    .iter()
                    .filter(|e| e.starts_with("post:key:"))
                    .count(),
                count
            );
        }
        for attach in ["down", "up"] {
            let adapter = ObserverAdapter::new(topology(1));
            let core = MacosPlaybackCore::new(adapter.clone());
            let candidate = profile(
                window_target(),
                vec![
                    key_step("keyDown", "down", 0, "A"),
                    key_step("keyUp", "up", 0, "A"),
                ],
            );
            let visual = ScriptedVisual {
                attach,
                outcome: crate::visual::Outcome::Skip {},
                fail: true,
                cancel: None,
                pause_epoch: None,
            };
            assert!(core
                .execute_with_visual(
                    &candidate,
                    control(
                        Arc::new(AtomicU64::new(1)),
                        Arc::new(AtomicBool::new(false))
                    ),
                    Some(&visual)
                )
                .is_err());
            assert_eq!(core.cleanup_state(), CleanupState::Verified);
            if attach == "up" {
                assert!(adapter.events().iter().any(|e| e == "cleanup:key:0:up"));
            } else {
                assert!(!adapter.events().iter().any(|e| e.starts_with("post:key:")));
            }
        }
        let adapter = ObserverAdapter::new(topology(1));
        let core = MacosPlaybackCore::new(adapter.clone());
        let cancel = Arc::new(AtomicBool::new(false));
        let candidate = profile(window_target(), vec![key_step("keyDown", "down", 0, "A")]);
        let visual = ScriptedVisual {
            attach: "down",
            outcome: crate::visual::Outcome::Continue {},
            fail: false,
            cancel: Some(cancel.clone()),
            pause_epoch: None,
        };
        let _ = core.execute_with_visual(
            &candidate,
            control(Arc::new(AtomicU64::new(1)), cancel),
            Some(&visual),
        );
        assert!(!adapter.events().iter().any(|e| e.starts_with("post:key:")));
    }

    #[test]
    fn visual_match_is_invalidated_by_completed_pause_resume_during_capture() {
        let adapter = ObserverAdapter::new(topology(1));
        let core = MacosPlaybackCore::new(adapter.clone());
        let candidate = profile(window_target(), vec![key_step("keyDown", "down", 0, "A")]);
        let control = control(
            Arc::new(AtomicU64::new(1)),
            Arc::new(AtomicBool::new(false)),
        );
        let visual = ScriptedVisual {
            attach: "down",
            outcome: crate::visual::Outcome::Continue {},
            fail: false,
            cancel: None,
            pause_epoch: Some(control.pause_epoch.clone()),
        };
        assert!(core
            .execute_with_visual(&candidate, control, Some(&visual))
            .is_err());
        assert!(!adapter.events().iter().any(|e| e.starts_with("post:key:")));
    }
    #[test]
    fn global_scope_refuses_before_event_construction_or_sink() {
        let topology = topology(1);
        let adapter = ObserverAdapter::new(topology);
        let core = MacosPlaybackCore::new(adapter.clone());
        let global_profile = profile(
            json!({ "kind": "global", "platform": "macos" }),
            vec![key_step("keyDown", "down", 0, "A")],
        );
        let generation = Arc::new(AtomicU64::new(1));
        let cancelled = Arc::new(AtomicBool::new(false));
        let error = core
            .execute(
                &global_profile,
                control(generation.clone(), cancelled.clone()),
            )
            .unwrap_err();
        assert!(error.contains("Global playback is unsupported"));
        assert!(adapter.events().is_empty());
    }

    #[test]
    fn native_events_use_physical_identity_private_source_and_supported_subset() {
        let topology = topology(1);
        let position = position(&topology);
        let adapter = ObserverAdapter::new(topology);
        let core = MacosPlaybackCore::new(adapter.clone());
        let supported_profile = profile(
            window_target(),
            vec![
                key_step("keyDown", "down", 56, "Left Shift label is diagnostic"),
                key_step("keyUp", "up", 56, "anything"),
                json!({
                    "type": "scroll", "id": "scroll", "enabled": true, "delayMs": 0,
                    "position": position,
                    "scroll": {
                        "axis": "vertical", "unit": "line", "delta": -3,
                        "precise": false, "directionInvertedFromDevice": false,
                        "phase": "none", "momentumPhase": "none", "support": { "status": "supported" }
                    }
                }),
            ],
        );
        let generation = Arc::new(AtomicU64::new(1));
        let cancelled = Arc::new(AtomicBool::new(false));
        core.execute(
            &supported_profile,
            control(generation.clone(), cancelled.clone()),
        )
        .unwrap();
        let events = adapter.events();
        assert!(events.contains(&"post:key:56:down".into()));
        assert!(events.contains(&"post:key:56:up".into()));
        assert!(events.contains(&"post:scroll:-3".into()));
        assert_eq!(SOURCE_ID, SYNTHETIC_EVENT_MARKER);

        let unsupported = profile(window_target(), vec![key_step("keyDown", "fn", 63, "Fn")]);
        let error = core
            .execute(&unsupported, control(generation.clone(), cancelled.clone()))
            .unwrap_err();
        assert!(error.contains("unsupported macOS Fn"));
    }

    #[test]
    fn scheduler_preserves_fixed_wait_and_repeat_timing_with_control_checks() {
        let topology = topology(1);
        let adapter = ObserverAdapter::new(topology);
        let core = MacosPlaybackCore::new(adapter.clone());
        let mut profile = profile(
            window_target(),
            vec![
                key_step("keyDown", "down", 0, "A"),
                json!({
                    "type": "wait", "id": "wait", "enabled": true,
                    "delayMs": 99, "durationMs": 7
                }),
                key_step("keyUp", "up", 0, "A"),
            ],
        );
        profile.playback.repeat_count = 2;
        profile.playback.initial_delay_ms = crate::schema_v2::JsonSafeU64::new(3).unwrap();
        profile.playback.repeat_delay_ms = crate::schema_v2::JsonSafeU64::new(4).unwrap();
        profile.playback.timing_mode = SchemaV2TimingMode::Fixed;
        profile.playback.fixed_step_delay_ms = crate::schema_v2::JsonSafeU64::new(5).unwrap();
        assert_eq!(step_delay_ms(&profile.steps[0], &profile.playback), 5);
        assert_eq!(step_delay_ms(&profile.steps[1], &profile.playback), 0);
        let generation = Arc::new(AtomicU64::new(1));
        let cancelled = Arc::new(AtomicBool::new(false));
        core.execute(&profile, control(generation.clone(), cancelled.clone()))
            .unwrap();
        let posts: Vec<_> = adapter
            .events()
            .into_iter()
            .filter(|event| event.starts_with("post:key"))
            .collect();
        assert_eq!(posts.len(), 4);
    }

    #[test]
    fn final_gate_repeats_after_focus_and_cancellation_wins_before_sink() {
        let topology = topology(1);
        let cancelled = Arc::new(AtomicBool::new(false));
        let mut adapter = ObserverAdapter::new(topology);
        adapter.cancel_during_focus = Some(cancelled.clone());
        let core = MacosPlaybackCore::new(adapter.clone());
        let profile = profile(window_target(), vec![key_step("keyDown", "down", 0, "A")]);
        let generation = Arc::new(AtomicU64::new(1));
        let result = core.execute(
            &profile,
            PlaybackControl {
                expected_generation: 1,
                generation,
                cancelled,
                paused: Arc::new(AtomicBool::new(false)),
                pause_epoch: Arc::new(AtomicU64::new(0)),
                visual_pause: None,
                show_waiting: Arc::new(|_| {}),
            },
        );
        assert!(result.unwrap_err().contains("cancelled"));
        assert_eq!(adapter.events(), ["preflight", "focus"]);
    }

    #[test]
    fn pointer_move_is_observed_before_action_and_topology_changes_fail_closed() {
        let recorded = topology(1);
        let adapter = ObserverAdapter::new(recorded.clone());
        let core = MacosPlaybackCore::new(adapter.clone());
        let profile = profile(
            window_target(),
            vec![
                button_step("buttonDown", "down", "left", &recorded),
                button_step("buttonUp", "up", "left", &recorded),
            ],
        );
        let generation = Arc::new(AtomicU64::new(1));
        let cancelled = Arc::new(AtomicBool::new(false));
        core.execute(&profile, control(generation.clone(), cancelled.clone()))
            .unwrap();
        let events = adapter.events();
        let move_index = events
            .iter()
            .position(|event| event == "post:move:25:30")
            .unwrap();
        let cursor_index = events.iter().position(|event| event == "cursor").unwrap();
        let down_index = events
            .iter()
            .position(|event| event == "post:button:Left:down")
            .unwrap();
        assert!(move_index < cursor_index && cursor_index < down_index);

        *adapter.topology.lock() = topology(2);
        let before = adapter.events().len();
        let error = core
            .execute(&profile, control(generation.clone(), cancelled.clone()))
            .unwrap_err();
        assert!(error.contains("topology changed"));
        assert!(!adapter.events()[before..]
            .iter()
            .any(|event| event.starts_with("post:")));
    }

    fn clicker(topology: &SchemaV2DisplayTopology, clicks: usize) -> SchemaV2MacroProfile {
        let steps = (0..clicks)
            .flat_map(|index| {
                ["buttonDown", "buttonUp"]
                    .map(|kind| button_step(kind, &format!("{kind}-{index}"), "left", topology))
            })
            .collect();
        let mut clicker = profile(window_target(), steps);
        clicker.playback.use_current_position = true;
        clicker
    }

    fn posts(adapter: &ObserverAdapter) -> Vec<String> {
        let mut events = adapter.events();
        events.retain(|event| event.starts_with("post:") || event.starts_with("cleanup:"));
        events
    }

    fn fresh_control() -> PlaybackControl {
        control(
            Arc::new(AtomicU64::new(1)),
            Arc::new(AtomicBool::new(false)),
        )
    }

    #[test]
    fn clicks_at_the_pointer_never_move_it_and_ignore_the_recorded_screens() {
        let adapter = ObserverAdapter::new(topology(2));
        *adapter.cursor.lock() = (400.0, 300.0);
        let core = MacosPlaybackCore::new(adapter.clone());
        core.execute(&clicker(&topology(1), 1), fresh_control())
            .unwrap();
        assert_eq!(
            posts(&adapter),
            ["post:button:Left:down", "post:button:Left:up"]
        );
        assert_eq!(*adapter.cursor.lock(), (400.0, 300.0));
    }

    #[test]
    fn a_press_waits_for_a_moving_pointer_and_its_release_does_not() {
        let adapter = ObserverAdapter::new(topology(1));
        // The pointer moves before the press, stops, and moves away before the release.
        adapter
            .moves
            .lock()
            .extend([(40.0, 40.0), (60.0, 60.0), (60.0, 60.0), (790.0, 60.0)]);
        let core = MacosPlaybackCore::new(adapter.clone());
        core.execute(&clicker(&topology(1), 1), fresh_control())
            .unwrap();
        assert_eq!(
            posts(&adapter),
            ["post:button:Left:down", "post:button:Left:up"]
        );
        assert_eq!(core.cleanup_state(), CleanupState::Verified);
    }

    #[test]
    fn a_pointer_that_leaves_the_window_ends_the_run_without_a_click() {
        let adapter = ObserverAdapter::new(topology(1));
        adapter
            .moves
            .lock()
            .extend([(25.0, 30.0), (25.0, 30.0), (790.0, 30.0), (790.0, 30.0)]);
        let core = MacosPlaybackCore::new(adapter.clone());
        let mut endless = clicker(&topology(1), 1);
        endless.playback.run_until_stopped = true;
        endless.playback.repeat_delay_ms = crate::schema_v2::JsonSafeU64::new(10).unwrap();
        let error = core.execute(&endless, fresh_control()).unwrap_err();
        assert!(error.contains("pointer left the chosen window"), "{error}");
        assert_eq!(
            posts(&adapter),
            ["post:button:Left:down", "post:button:Left:up"]
        );
    }

    #[test]
    fn a_run_at_the_pointer_starts_once_the_pointer_is_over_the_window() {
        let start = |adapter: &ObserverAdapter| {
            *adapter.cursor.lock() = (790.0, 30.0);
            let core = Arc::new(MacosPlaybackCore::new(adapter.clone()));
            let worker_core = core.clone();
            let worker = std::thread::spawn(move || {
                worker_core.execute(&clicker(&topology(1), 1), fresh_control())
            });
            std::thread::sleep(Duration::from_millis(150));
            assert!(posts(adapter).is_empty());
            worker
        };
        let adapter = ObserverAdapter::new(topology(1));
        let worker = start(&adapter);
        *adapter.cursor.lock() = (100.0, 30.0);
        worker.join().unwrap().unwrap();
        assert_eq!(posts(&adapter).len(), 2);

        let adapter = ObserverAdapter::new(topology(1));
        let worker = start(&adapter);
        adapter.window_lost.store(true, Ordering::SeqCst);
        let error = worker.join().unwrap().unwrap_err();
        assert!(error.contains("nothing was clicked"), "{error}");
        assert!(posts(&adapter).is_empty());
    }

    #[test]
    fn a_run_without_an_end_goes_on_until_stopped_or_out_of_time() {
        let adapter = ObserverAdapter::new(topology(1));
        let core = Arc::new(MacosPlaybackCore::new(adapter.clone()));
        let mut endless = clicker(&topology(1), 1);
        endless.playback.use_current_position = false;
        endless.playback.run_until_stopped = true;
        endless.playback.repeat_delay_ms = crate::schema_v2::JsonSafeU64::new(10).unwrap();
        let mut limited = endless.clone();
        let worker_core = core.clone();
        let worker = std::thread::spawn(move || worker_core.execute(&endless, fresh_control()));
        while posts(&adapter).len() < 30 {
            std::thread::yield_now();
        }
        core.cancel_and_wait().unwrap();
        let _ = worker.join().unwrap();
        assert_eq!(core.cleanup_state(), CleanupState::Verified);

        limited.playback.duration_ms = Some(crate::schema_v2::JsonSafeU64::new(60).unwrap());
        core.execute(&limited, fresh_control()).unwrap();

        for step in &mut limited.steps {
            if let SchemaV2InputStep::ButtonDown { enabled, .. }
            | SchemaV2InputStep::ButtonUp { enabled, .. } = step
            {
                *enabled = false;
            }
        }
        assert!(core.execute(&limited, fresh_control()).is_err());
    }

    #[test]
    fn a_macro_cannot_move_the_pointer_and_click_where_it_is() {
        let topology = topology(1);
        let adapter = ObserverAdapter::new(topology.clone());
        let core = MacosPlaybackCore::new(adapter.clone());
        let mut mixed = profile(
            window_target(),
            vec![json!({
                "type": "pointerMove", "id": "move", "enabled": true, "delayMs": 0,
                "position": position(&topology)
            })],
        );
        mixed.playback.use_current_position = true;
        let error = core.execute(&mixed, fresh_control()).unwrap_err();
        assert!(error.contains("cannot also move"));
        assert!(adapter.events().is_empty());
    }

    #[test]
    fn only_close_presses_of_one_run_count_as_a_double_click() {
        let topology = topology(1);
        let downs = |macro_profile: SchemaV2MacroProfile| {
            let adapter = ObserverAdapter::new(topology.clone());
            MacosPlaybackCore::new(adapter.clone())
                .execute(&macro_profile, fresh_control())
                .unwrap();
            let mut events = posts(&adapter);
            events.retain(|event| event.contains("button"));
            events
        };
        let mut double = clicker(&topology, 2);
        double.playback.repeat_count = 2;
        let once = [
            "post:button:Left:down",
            "post:button:Left:up",
            "post:button:Left:down:2",
            "post:button:Left:up:2",
        ];
        assert_eq!(downs(double.clone()), [once, once].concat());

        double.playback.repeat_count = 1;
        double.steps.insert(
            2,
            serde_json::from_value(json!({
                "type": "wait", "id": "wait", "enabled": true, "delayMs": 0, "durationMs": 501
            }))
            .unwrap(),
        );
        assert!(downs(double).iter().all(|event| !event.ends_with(":2")));

        // The user moves to another place between the two clicks.
        let adapter = ObserverAdapter::new(topology.clone());
        adapter
            .moves
            .lock()
            .extend([(25.0, 30.0), (25.0, 30.0), (90.0, 30.0), (90.0, 30.0)]);
        MacosPlaybackCore::new(adapter.clone())
            .execute(&clicker(&topology, 2), fresh_control())
            .unwrap();
        let events = posts(&adapter);
        assert_eq!(events.len(), 4);
        assert!(events.iter().all(|event| !event.ends_with(":2")));
    }

    #[test]
    fn time_that_the_macro_did_not_plan_splits_a_double_click() {
        let press = |clicks| MacosEvent {
            source_id: SOURCE_ID,
            kind: MacosEventKind::Button {
                button: SchemaV2MouseButton::Left,
                down: true,
                x: 1.0,
                y: 1.0,
                clicks,
            },
            destination: None,
        };
        let mut counter = ClickCounter::default();
        counter.posted(&press(1).kind);
        let mut second = press(1);
        counter.count(&mut second);
        assert_eq!(second, press(2));
        counter.last.as_mut().unwrap().at -= DOUBLE_CLICK_REAL_TIME;
        counter.count(&mut second);
        assert_eq!(second, press(1));
    }

    #[test]
    fn one_refusal_of_a_resting_pointer_does_not_end_the_run() {
        let adapter = ObserverAdapter::new(topology(1));
        adapter
            .commits
            .lock()
            .push_back(Err(DispatchFailure::DefinitelyNotIssued("slow".into())));
        let core = MacosPlaybackCore::new(adapter.clone());
        core.execute(&clicker(&topology(1), 1), fresh_control())
            .unwrap();
        assert_eq!(posts(&adapter).len(), 2);
    }

    #[test]
    fn pointer_motion_uses_drag_event_identity_while_a_button_is_held() {
        let topology = topology(1);
        let adapter = ObserverAdapter::new(topology.clone());
        let core = MacosPlaybackCore::new(adapter.clone());
        let profile = profile(
            window_target(),
            vec![
                button_step("buttonDown", "down", "right", &topology),
                json!({
                    "type": "pointerMove", "id": "drag", "enabled": true, "delayMs": 0,
                    "position": position(&topology)
                }),
                button_step("buttonUp", "up", "right", &topology),
            ],
        );
        let generation = Arc::new(AtomicU64::new(1));
        let cancelled = Arc::new(AtomicBool::new(false));
        core.execute(&profile, control(generation, cancelled))
            .unwrap();
        assert!(adapter
            .events()
            .iter()
            .any(|event| event == "post:move:25:30:drag:Right"));
    }

    #[test]
    fn pending_and_held_inputs_release_in_reverse_order_on_terminal_failure() {
        let topology = topology(1);
        let adapter = ObserverAdapter::new(topology.clone());
        adapter.commits.lock().extend([
            Ok(DispatchEvidence::PostIssuedTargetObserved),
            Ok(DispatchEvidence::PostIssuedTargetObserved),
            Err(DispatchFailure::IssuedUnobserved(
                "sink acknowledgement lost".into(),
            )),
        ]);
        let core = MacosPlaybackCore::new(adapter.clone());
        let profile = profile(
            window_target(),
            vec![
                key_step("keyDown", "key", 0, "A"),
                button_step("buttonDown", "button", "left", &topology),
            ],
        );
        let generation = Arc::new(AtomicU64::new(1));
        let cancelled = Arc::new(AtomicBool::new(false));
        assert!(core
            .execute(&profile, control(generation.clone(), cancelled.clone()))
            .is_err());
        let cleanups: Vec<_> = adapter
            .events()
            .into_iter()
            .filter(|event| event.starts_with("cleanup:"))
            .collect();
        assert_eq!(cleanups, ["cleanup:button:Left:up", "cleanup:key:0:up"]);
        assert_eq!(core.cleanup_state(), CleanupState::Verified);
    }

    #[test]
    fn a_lost_window_ends_a_wait_only_while_input_is_held() {
        let wait = |ms: u64| {
            json!({
                "type": "wait", "id": "wait", "enabled": true,
                "delayMs": 0, "durationMs": ms
            })
        };
        let run = |steps: Vec<Value>| {
            let adapter = ObserverAdapter::new(topology(1));
            adapter.window_lost.store(true, Ordering::SeqCst);
            let core = MacosPlaybackCore::new(adapter.clone());
            let started = Instant::now();
            let result = core.execute(
                &profile(window_target(), steps),
                control(
                    Arc::new(AtomicU64::new(1)),
                    Arc::new(AtomicBool::new(false)),
                ),
            );
            assert_eq!(core.cleanup_state(), CleanupState::Verified);
            (result, adapter.events(), started.elapsed())
        };

        let (result, events, took) = run(vec![key_step("keyDown", "down", 0, "A"), wait(20_000)]);
        assert!(result.unwrap_err().contains("no longer in front"));
        assert_eq!(events.last().unwrap(), "cleanup:key:0:up");
        assert!(took < Duration::from_secs(5));

        // Nothing is held, so the next step decides.
        let (result, events, _) = run(vec![wait(150)]);
        result.unwrap();
        assert!(!events.iter().any(|event| event.starts_with("cleanup")));
    }

    type Worker = std::thread::JoinHandle<Result<(), String>>;

    fn start(
        adapter: &ObserverAdapter,
        profile: SchemaV2MacroProfile,
        control: &PlaybackControl,
    ) -> (Arc<MacosPlaybackCore<ObserverAdapter>>, Worker) {
        let core = Arc::new(MacosPlaybackCore::new(adapter.clone()));
        let (worker_core, control) = (core.clone(), control.clone());
        let worker = std::thread::spawn(move || worker_core.execute(&profile, control));
        (core, worker)
    }

    fn wait_for_posts(adapter: &ObserverAdapter, count: usize) {
        let started = Instant::now();
        while posts(adapter).len() < count {
            assert!(started.elapsed() < Duration::from_secs(5), "no new input");
            std::thread::yield_now();
        }
    }

    fn endless_clicker(at_pointer: bool) -> SchemaV2MacroProfile {
        let mut endless = clicker(&topology(1), 1);
        endless.playback.use_current_position = at_pointer;
        endless.playback.run_until_stopped = true;
        endless.playback.repeat_delay_ms = crate::schema_v2::JsonSafeU64::new(10).unwrap();
        endless
    }

    fn set_paused(control: &PlaybackControl, paused: bool) {
        control.paused.store(paused, Ordering::SeqCst);
        control.pause_epoch.fetch_add(1, Ordering::SeqCst);
    }

    fn balanced(events: &[String]) -> bool {
        let count = |end: &str| events.iter().filter(|event| event.ends_with(end)).count();
        count(":down") == count(":up")
    }

    #[test]
    fn a_paused_run_goes_on_in_its_window() {
        for at_pointer in [false, true] {
            let adapter = ObserverAdapter::new(topology(1));
            let control = fresh_control();
            let (core, worker) = start(&adapter, endless_clicker(at_pointer), &control);
            wait_for_posts(&adapter, 6);
            // Pressing Pause brings this app to the front first.
            adapter.this_app.store(true, Ordering::SeqCst);
            std::thread::sleep(Duration::from_millis(100));
            set_paused(&control, true);
            std::thread::sleep(Duration::from_millis(400));
            let before = posts(&adapter);
            assert!(balanced(&before), "{before:?}");
            std::thread::sleep(Duration::from_millis(100));
            assert_eq!(posts(&adapter).len(), before.len());
            assert!(!worker.is_finished());

            set_paused(&control, false);
            wait_for_posts(&adapter, before.len() + 6);
            let focused = adapter.events().iter().filter(|e| *e == "focus").count();
            assert_eq!(focused, 2);
            core.cancel_and_wait().unwrap();
            let _ = worker.join().unwrap();
            assert_eq!(core.cleanup_state(), CleanupState::Verified);
        }
    }

    #[test]
    fn a_busy_app_gets_time_to_come_to_the_front() {
        let busy = "AXWindows failed with AX error -25204".to_string();
        let adapter = ObserverAdapter::new(topology(1));
        let errors = || std::iter::repeat_n(busy.clone(), 3);
        adapter.focus_errors.lock().extend(errors());
        let control = fresh_control();
        let (core, worker) = start(&adapter, endless_clicker(false), &control);
        wait_for_posts(&adapter, 4);
        set_paused(&control, true);
        std::thread::sleep(Duration::from_millis(100));
        adapter.focus_errors.lock().extend(errors());
        let before = posts(&adapter).len();
        set_paused(&control, false);
        wait_for_posts(&adapter, before + 4);
        core.cancel_and_wait().unwrap();
        let _ = worker.join().unwrap();

        // It gives up in the end, and at once for any other reason.
        let run = |error: &str, count: usize| {
            let adapter = ObserverAdapter::new(topology(1));
            let errors = std::iter::repeat_n(error.to_string(), count);
            adapter.focus_errors.lock().extend(errors);
            let started = Instant::now();
            let result = MacosPlaybackCore::new(adapter.clone())
                .execute(&endless_clicker(false), fresh_control());
            assert_eq!(result.unwrap_err(), error);
            assert!(posts(&adapter).is_empty());
            started.elapsed()
        };
        let took = run(&busy, 1_000);
        assert!(
            took >= BUSY_APP_TIME && took < BUSY_APP_TIME * 2,
            "{took:?}"
        );
        assert!(run("the window was closed", 1) < Duration::from_secs(1));
    }

    #[test]
    fn a_run_waits_while_this_app_is_in_front() {
        let adapter = ObserverAdapter::new(topology(1));
        let shown = Arc::new(Mutex::new(Vec::new()));
        let seen = shown.clone();
        let mut control = fresh_control();
        control.show_waiting = Arc::new(move |waiting| seen.lock().push(waiting));
        let (core, worker) = start(&adapter, endless_clicker(false), &control);
        wait_for_posts(&adapter, 6);
        adapter.this_app.store(true, Ordering::SeqCst);
        std::thread::sleep(Duration::from_millis(500));
        let before = posts(&adapter);
        assert!(balanced(&before), "{before:?}");
        assert_eq!(*shown.lock(), [true]);
        // On the way back the user passes through another app.
        adapter.window_lost.store(true, Ordering::SeqCst);
        adapter.this_app.store(false, Ordering::SeqCst);
        std::thread::sleep(Duration::from_millis(700));
        assert_eq!(posts(&adapter).len(), before.len());
        adapter.window_lost.store(false, Ordering::SeqCst);
        wait_for_posts(&adapter, before.len() + 4);
        assert_eq!(*shown.lock(), [true, false]);
        core.cancel_and_wait().unwrap();
        let _ = worker.join().unwrap();
    }

    #[test]
    fn a_run_that_waits_for_the_pointer_can_be_paused() {
        let adapter = ObserverAdapter::new(topology(1));
        *adapter.cursor.lock() = (790.0, 30.0);
        let control = fresh_control();
        let (_core, worker) = start(&adapter, clicker(&topology(1), 1), &control);
        std::thread::sleep(Duration::from_millis(100));
        adapter.this_app.store(true, Ordering::SeqCst);
        std::thread::sleep(Duration::from_millis(700));
        set_paused(&control, true);
        std::thread::sleep(Duration::from_millis(100));
        set_paused(&control, false);
        std::thread::sleep(Duration::from_millis(200));
        assert!(posts(&adapter).is_empty());
        *adapter.cursor.lock() = (100.0, 30.0);
        worker.join().unwrap().unwrap();
        assert_eq!(posts(&adapter).len(), 2);
    }

    #[test]
    fn a_held_key_is_let_go_when_the_user_goes_to_this_app() {
        let held = |steps: Vec<Value>| {
            let adapter = ObserverAdapter::new(topology(1));
            let control = fresh_control();
            let downs = steps
                .iter()
                .take_while(|step| step["type"] == "keyDown")
                .count();
            let (_core, worker) = start(&adapter, profile(window_target(), steps), &control);
            wait_for_posts(&adapter, downs);
            adapter.this_app.store(true, Ordering::SeqCst);
            std::thread::sleep(Duration::from_millis(500));
            adapter.this_app.store(false, Ordering::SeqCst);
            (worker.join().unwrap(), posts(&adapter))
        };
        let wait = json!({
            "type": "wait", "id": "wait", "enabled": true, "delayMs": 0, "durationMs": 20_000
        });
        let (result, events) = held(vec![
            key_step("keyDown", "a-down", 0, "A"),
            wait.clone(),
            key_step("keyUp", "a-up", 0, "A"),
            key_step("keyDown", "b-down", 11, "B"),
            key_step("keyUp", "b-up", 11, "B"),
        ]);
        result.unwrap();
        assert_eq!(
            events,
            [
                "post:key:0:down",
                "cleanup:key:0:up",
                "post:key:11:down",
                "post:key:11:up"
            ]
        );

        // Going on without the first key would do something else.
        let (result, events) = held(vec![
            key_step("keyDown", "a-down", 0, "A"),
            key_step("keyDown", "b-down", 11, "B"),
            wait,
            key_step("keyUp", "b-up", 11, "B"),
            key_step("keyUp", "a-up", 0, "A"),
        ]);
        assert!(result.unwrap_err().contains("no longer in front"));
        assert!(balanced(&events), "{events:?}");
    }

    /// Runs the steps, with this app coming to the front at the given post.
    fn interrupted_at(
        steps: Vec<Value>,
        post: usize,
        issued: bool,
    ) -> (Result<(), String>, Vec<String>) {
        let adapter = ObserverAdapter::new(topology(1));
        *adapter.this_app_at.lock() = Some((post, issued));
        let (_core, worker) = start(&adapter, profile(window_target(), steps), &fresh_control());
        while !adapter.this_app.load(Ordering::SeqCst) {
            std::thread::yield_now();
        }
        std::thread::sleep(Duration::from_millis(400));
        adapter.this_app.store(false, Ordering::SeqCst);
        (worker.join().unwrap(), posts(&adapter))
    }

    #[test]
    fn only_a_plain_click_or_key_press_survives_an_interruption() {
        let screens = topology(1);
        let button = |kind: &str| button_step(kind, kind, "left", &screens);
        let place = |x: f64| {
            let mut place = position(&screens);
            place["x"] = json!(x);
            place
        };
        let after = || key_step("keyDown", "after-down", 11, "B");
        let after_up = || key_step("keyUp", "after-up", 11, "B");
        let ends = |steps: Vec<Value>, post: usize| {
            for issued in [false, true] {
                let (result, events) = interrupted_at(steps.clone(), post, issued);
                assert!(result.is_err(), "{events:?}");
                assert!(balanced(&events), "{events:?}");
                assert!(
                    !events.iter().any(|event| event.contains("key:11")),
                    "{events:?}"
                );
            }
        };
        // A scroll with a key held, refused at the scroll.
        ends(
            vec![
                key_step("keyDown", "a-down", 0, "A"),
                json!({
                    "type": "pointerMove", "id": "move", "enabled": true, "delayMs": 0,
                    "position": place(300.0)
                }),
                key_step("keyUp", "a-up", 0, "A"),
                after(),
                after_up(),
            ],
            2,
        );
        // A drag whose end is refused.
        let mut end = button("buttonUp");
        end["position"] = place(300.0);
        ends(vec![button("buttonDown"), end, after(), after_up()], 3);

        // A click at one place: the pointer moves there, then the button goes down.
        for (post, issued) in [(2, false), (2, true), (4, false), (4, true)] {
            let (result, events) = interrupted_at(
                vec![
                    button("buttonDown"),
                    button("buttonUp"),
                    after(),
                    after_up(),
                ],
                post,
                issued,
            );
            result.unwrap();
            let events: Vec<_> = events
                .iter()
                .filter(|event| !event.contains("move"))
                .collect();
            let downs = events.iter().filter(|e| e.contains("Left:down")).count();
            assert_eq!(downs, 1, "{events:?}");
            assert_eq!(events.last().unwrap().as_str(), "post:key:11:up");
        }
    }

    #[test]
    fn an_unseen_release_does_not_leave_out_a_later_one() {
        let screens = topology(1);
        let steps = [
            ("buttonDown", "1"),
            ("buttonUp", "2"),
            ("buttonDown", "3"),
            ("buttonUp", "4"),
        ]
        .map(|(kind, id)| button_step(kind, id, "left", &screens));
        let (result, events) = interrupted_at(steps.to_vec(), 4, true);
        result.unwrap();
        // As the second click of a double-click.
        assert_eq!(events.last().unwrap(), "post:button:Left:up:2");
    }

    #[test]
    fn a_run_does_not_wait_for_a_window_that_was_closed() {
        let adapter = ObserverAdapter::new(topology(1));
        let (_core, worker) = start(&adapter, endless_clicker(false), &fresh_control());
        wait_for_posts(&adapter, 4);
        adapter.this_app.store(true, Ordering::SeqCst);
        adapter.window_closed.store(true, Ordering::SeqCst);
        let started = Instant::now();
        while !worker.is_finished() {
            assert!(started.elapsed() < Duration::from_secs(10));
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(worker.join().unwrap().unwrap_err(), "the window was closed");
    }

    #[test]
    fn a_clicker_keeps_its_speed_when_the_checks_take_time() {
        let mut adapter = ObserverAdapter::new(topology(1));
        adapter.commit_time = Duration::from_millis(20);
        let mut clicks = clicker(&topology(1), 1);
        clicks.playback.repeat_count = 11;
        clicks.playback.repeat_delay_ms = crate::schema_v2::JsonSafeU64::new(100).unwrap();
        let control = fresh_control();
        let started = Instant::now();
        MacosPlaybackCore::new(adapter.clone())
            .execute(&clicks, control)
            .unwrap();
        // 10 intervals, the last click and the time to see the pointer. Adding the
        // checks to every interval would take 1.4 s.
        let took = started.elapsed() - POINTER_SETTLE_TIME;
        assert!(took >= Duration::from_millis(990), "{took:?}");
        assert!(took < Duration::from_millis(1_250), "{took:?}");
    }

    #[test]
    fn cleanup_unverified_blocks_new_starts_until_retry_succeeds() {
        let topology = topology(1);
        let adapter = ObserverAdapter::new(topology);
        adapter
            .commits
            .lock()
            .push_back(Ok(DispatchEvidence::PostIssuedUnobserved));
        adapter.cleanups.lock().extend([
            Err("release receipt missing".into()),
            Err("release receipt missing after retry".into()),
        ]);
        let core = MacosPlaybackCore::new(adapter.clone());
        let profile = profile(window_target(), vec![key_step("keyDown", "down", 0, "A")]);
        let generation = Arc::new(AtomicU64::new(1));
        let cancelled = Arc::new(AtomicBool::new(false));
        let error = core
            .execute(&profile, control(generation.clone(), cancelled.clone()))
            .unwrap_err();
        assert!(error.contains("cleanup is unverified"));
        assert_eq!(core.cleanup_state(), CleanupState::CleanupUnverified);
        assert!(core
            .execute(&profile, control(generation.clone(), cancelled.clone()))
            .unwrap_err()
            .contains("blocked"));
        core.retry_cleanup().unwrap();
        assert_eq!(core.cleanup_state(), CleanupState::Verified);
    }

    #[test]
    fn cleanup_attempts_every_release_after_one_identity_exhausts_retries() {
        let topology = topology(1);
        let adapter = ObserverAdapter::new(topology.clone());
        adapter.cleanups.lock().extend([
            Err("button release failed".into()),
            Err("button release retry failed".into()),
            Ok(DispatchEvidence::PostIssuedTargetObserved),
        ]);
        let core = MacosPlaybackCore::new(adapter.clone());
        let profile = profile(
            window_target(),
            vec![
                key_step("keyDown", "key", 0, "A"),
                button_step("buttonDown", "button", "left", &topology),
                key_step("keyDown", "unsupported", 63, "Fn"),
            ],
        );
        let generation = Arc::new(AtomicU64::new(1));
        let cancelled = Arc::new(AtomicBool::new(false));
        assert!(core
            .execute(&profile, control(generation, cancelled))
            .unwrap_err()
            .contains("cleanup is unverified"));
        let events = adapter.events();
        assert_eq!(
            events
                .iter()
                .filter(|event| event.as_str() == "cleanup:button:Left:up")
                .count(),
            CLEANUP_ATTEMPTS
        );
        assert!(events.iter().any(|event| event == "cleanup:key:0:up"));
        assert_eq!(core.cleanup_state(), CleanupState::CleanupUnverified);
        core.retry_cleanup().unwrap();
    }

    #[test]
    fn cleanup_retry_and_new_start_are_mutually_exclusive() {
        let adapter = ObserverAdapter::new(topology(1));
        adapter
            .commits
            .lock()
            .push_back(Ok(DispatchEvidence::PostIssuedUnobserved));
        adapter.cleanups.lock().extend([
            Err("first release missing".into()),
            Err("release retry missing".into()),
        ]);
        let core = Arc::new(MacosPlaybackCore::new(adapter.clone()));
        let profile = profile(window_target(), vec![key_step("keyDown", "down", 0, "A")]);
        let generation = Arc::new(AtomicU64::new(1));
        let cancelled = Arc::new(AtomicBool::new(false));
        assert!(core
            .execute(&profile, control(generation.clone(), cancelled.clone()))
            .is_err());

        let barrier = Arc::new(Barrier::new(2));
        *adapter.cleanup_pause.lock() = Some(barrier.clone());
        let retry_core = core.clone();
        let retry = std::thread::spawn(move || retry_core.retry_cleanup());
        barrier.wait();

        let start_core = core.clone();
        let (done_tx, done_rx) = mpsc::channel();
        let start = std::thread::spawn(move || {
            let result = start_core.execute(&profile, control(generation, cancelled));
            done_tx.send(result).unwrap();
        });
        assert!(done_rx.recv_timeout(Duration::from_millis(20)).is_err());
        barrier.wait();
        retry.join().unwrap().unwrap();
        done_rx
            .recv_timeout(Duration::from_secs(1))
            .unwrap()
            .unwrap();
        start.join().unwrap();
        assert_eq!(core.cleanup_state(), CleanupState::Verified);
    }

    #[test]
    fn definitely_not_issued_down_needs_no_release_and_shutdown_is_idempotent() {
        let topology = topology(1);
        let adapter = ObserverAdapter::new(topology);
        adapter
            .commits
            .lock()
            .push_back(Err(DispatchFailure::DefinitelyNotIssued(
                "final gate refused".into(),
            )));
        let core = MacosPlaybackCore::new(adapter.clone());
        let profile = profile(window_target(), vec![key_step("keyDown", "down", 0, "A")]);
        let generation = Arc::new(AtomicU64::new(1));
        let cancelled = Arc::new(AtomicBool::new(false));
        assert_eq!(
            core.execute(&profile, control(generation.clone(), cancelled.clone()))
                .unwrap_err(),
            "final gate refused"
        );
        assert!(!adapter
            .events()
            .iter()
            .any(|event| event.starts_with("post:")));
        assert!(!adapter
            .events()
            .iter()
            .any(|event| event.starts_with("cleanup:")));
        core.shutdown().unwrap();
        core.shutdown().unwrap();
    }

    #[test]
    fn pending_reservation_is_transactional_and_duplicate_down_keeps_original_hold() {
        let topology = topology(1);
        let cancelled = Arc::new(AtomicBool::new(false));
        let mut adapter = ObserverAdapter::new(topology.clone());
        adapter.cancel_at_commit = Some(cancelled.clone());
        let core = MacosPlaybackCore::new(adapter.clone());
        let one_down = profile(window_target(), vec![key_step("keyDown", "down", 0, "A")]);
        let generation = Arc::new(AtomicU64::new(1));
        assert!(core
            .execute(&one_down, control(generation.clone(), cancelled.clone()))
            .is_err());
        assert!(!adapter
            .events()
            .iter()
            .any(|event| event.starts_with("cleanup:")));

        let adapter = ObserverAdapter::new(topology);
        adapter.commits.lock().extend([
            Ok(DispatchEvidence::PostIssuedTargetObserved),
            Err(DispatchFailure::DefinitelyNotIssued(
                "duplicate final gate refused".into(),
            )),
        ]);
        let core = MacosPlaybackCore::new(adapter.clone());
        let duplicate = profile(
            window_target(),
            vec![
                key_step("keyDown", "first", 0, "A"),
                key_step("keyDown", "duplicate", 0, "A"),
            ],
        );
        let cancelled = Arc::new(AtomicBool::new(false));
        assert!(core
            .execute(&duplicate, control(generation, cancelled))
            .is_err());
        assert_eq!(
            adapter
                .events()
                .iter()
                .filter(|event| event.as_str() == "cleanup:key:0:up")
                .count(),
            1
        );
    }

    #[test]
    fn shutdown_cancels_waits_and_returns_only_after_terminal_cleanup() {
        let adapter = ObserverAdapter::new(topology(1));
        let core = Arc::new(MacosPlaybackCore::new(adapter.clone()));
        let mut profile = profile(window_target(), vec![key_step("keyDown", "down", 0, "A")]);
        profile.playback.initial_delay_ms = crate::schema_v2::JsonSafeU64::new(1_000).unwrap();
        let restart_profile = profile.clone();
        let generation = Arc::new(AtomicU64::new(1));
        let cancelled = Arc::new(AtomicBool::new(false));
        let worker_core = core.clone();
        let worker_cancelled = cancelled.clone();
        let worker = std::thread::spawn(move || {
            worker_core.execute(&profile, control(generation, worker_cancelled))
        });
        while !core.state.lock().running {
            std::thread::yield_now();
        }
        core.shutdown().unwrap();
        assert!(cancelled.load(Ordering::SeqCst));
        let worker_result = worker.join().unwrap();
        assert!(
            worker_result.is_ok()
                || worker_result
                    .as_ref()
                    .is_err_and(|error| error.contains("cancelled"))
        );
        assert!(!core.state.lock().running);
        assert!(!adapter
            .events()
            .iter()
            .any(|event| event.starts_with("post:")));
        let restart_generation = Arc::new(AtomicU64::new(1));
        let restart_cancelled = Arc::new(AtomicBool::new(false));
        assert!(core
            .execute(
                &restart_profile,
                control(restart_generation, restart_cancelled)
            )
            .unwrap_err()
            .contains("shut down"));
    }

    #[test]
    fn stop_cancels_waits_cleans_up_and_allows_a_later_run() {
        let adapter = ObserverAdapter::new(topology(1));
        let core = Arc::new(MacosPlaybackCore::new(adapter.clone()));
        let mut delayed = profile(window_target(), vec![key_step("keyDown", "down", 0, "A")]);
        delayed.playback.initial_delay_ms = crate::schema_v2::JsonSafeU64::new(1_000).unwrap();
        let generation = Arc::new(AtomicU64::new(1));
        let cancelled = Arc::new(AtomicBool::new(false));
        let worker_core = core.clone();
        let worker_cancelled = cancelled.clone();
        let worker = std::thread::spawn(move || {
            worker_core.execute(&delayed, control(generation, worker_cancelled))
        });
        while !core.state.lock().running {
            std::thread::yield_now();
        }

        core.cancel_and_wait().unwrap();
        assert!(cancelled.load(Ordering::SeqCst));
        let result = worker.join().unwrap();
        assert!(
            result.is_ok()
                || result
                    .as_ref()
                    .is_err_and(|error| error.contains("cancelled"))
        );
        assert!(!core.state.lock().running);
        assert_eq!(core.state.lock().stop_requests, 0);
        assert!(!adapter
            .events()
            .iter()
            .any(|event| event.starts_with("post:")));

        let later = profile(window_target(), vec![]);
        core.execute(
            &later,
            control(
                Arc::new(AtomicU64::new(1)),
                Arc::new(AtomicBool::new(false)),
            ),
        )
        .unwrap();
    }

    #[test]
    fn stop_publishes_cancellation_during_an_inflight_native_gate_before_post() {
        let adapter = ObserverAdapter::new(topology(1));
        let barrier = Arc::new(Barrier::new(2));
        *adapter.commit_pause.lock() = Some(barrier.clone());
        let core = Arc::new(MacosPlaybackCore::new(adapter.clone()));
        let candidate = profile(window_target(), vec![key_step("keyDown", "down", 0, "A")]);
        let generation = Arc::new(AtomicU64::new(1));
        let cancelled = Arc::new(AtomicBool::new(false));
        let worker_core = core.clone();
        let worker_cancelled = cancelled.clone();
        let worker = std::thread::spawn(move || {
            worker_core.execute(&candidate, control(generation, worker_cancelled))
        });
        barrier.wait();

        let stop_core = core.clone();
        let stop = std::thread::spawn(move || stop_core.cancel_and_wait());
        while !cancelled.load(Ordering::SeqCst) {
            std::thread::yield_now();
        }
        barrier.wait();

        let result = worker.join().unwrap();
        assert!(result.is_err_and(|error| error.contains("cancelled")));
        stop.join().unwrap().unwrap();
        assert!(!adapter
            .events()
            .iter()
            .any(|event| event.starts_with("post:")));
        assert_eq!(core.cleanup_state(), CleanupState::Verified);
    }

    /// Plays a macro that holds a key and then waits, until the key is held.
    fn hold_key_in_worker(
        core: &Arc<MacosPlaybackCore<ObserverAdapter>>,
        generation: &Arc<AtomicU64>,
    ) -> std::thread::JoinHandle<Result<(), String>> {
        let mut candidate = profile(
            window_target(),
            vec![
                key_step("keyDown", "down", 0, "A"),
                key_step("keyDown", "later", 1, "S"),
            ],
        );
        let SchemaV2InputStep::KeyDown { delay_ms, .. } = &mut candidate.steps[1] else {
            unreachable!()
        };
        *delay_ms = crate::schema_v2::JsonSafeU64::new(60_000).unwrap();
        let worker_core = core.clone();
        let worker_generation = generation.clone();
        let worker = std::thread::spawn(move || {
            worker_core.execute(
                &candidate,
                control(worker_generation, Arc::new(AtomicBool::new(false))),
            )
        });
        while core
            .state
            .lock()
            .held
            .iter()
            .all(|held| held.phase != HeldPhase::Held)
        {
            std::thread::yield_now();
        }
        worker
    }

    #[test]
    fn an_announced_stop_or_shutdown_releases_held_input_on_its_own_thread() {
        type Finish = fn(&MacosPlaybackCore<ObserverAdapter>) -> Result<(), String>;
        type Announce = fn(&MacosPlaybackCore<ObserverAdapter>) -> Option<StopRequest<'_>>;
        let cases: [(Announce, Finish); 2] = [
            (
                |core| Some(core.request_stop()),
                |core| core.cancel_and_wait(),
            ),
            (
                |core| {
                    core.begin_shutdown();
                    None
                },
                |core| core.shutdown(),
            ),
        ];
        for (announce, finish) in cases {
            let adapter = ObserverAdapter::new(topology(1));
            let core = Arc::new(MacosPlaybackCore::new(adapter.clone()));
            let generation = Arc::new(AtomicU64::new(1));
            let worker = hold_key_in_worker(&core, &generation);

            let request = announce(&core);
            // The run ends before the stop itself starts to wait for it.
            generation.store(2, Ordering::SeqCst);
            let _ = worker.join().unwrap();
            let released = |adapter: &ObserverAdapter| {
                adapter
                    .events()
                    .iter()
                    .filter(|event| event.as_str() == "cleanup:key:0:up")
                    .count()
            };
            assert_eq!(released(&adapter), 0);
            assert_eq!(core.cleanup_state(), CleanupState::CleanupUnverified);

            finish(&core).unwrap();
            drop(request);
            assert_eq!(released(&adapter), 1);
            assert_eq!(core.cleanup_state(), CleanupState::Verified);
            assert_eq!(core.state.lock().stop_requests, 0);
        }
    }

    #[test]
    fn a_run_that_nobody_stops_releases_held_input_itself() {
        let adapter = ObserverAdapter::new(topology(1));
        let core = Arc::new(MacosPlaybackCore::new(adapter.clone()));
        let generation = Arc::new(AtomicU64::new(1));
        let worker = hold_key_in_worker(&core, &generation);
        generation.store(2, Ordering::SeqCst);
        let _ = worker.join().unwrap();
        assert_eq!(adapter.events().last().unwrap(), "cleanup:key:0:up");
        assert_eq!(core.cleanup_state(), CleanupState::Verified);
    }

    #[test]
    fn concurrent_stop_requests_keep_new_starts_blocked_until_all_finish() {
        let adapter = ObserverAdapter::new(topology(1));
        let core = Arc::new(MacosPlaybackCore::new(adapter));
        let stop_owner = core.stop_gate.lock();
        let first_core = core.clone();
        let first = std::thread::spawn(move || first_core.cancel_and_wait());
        let second_core = core.clone();
        let second = std::thread::spawn(move || second_core.cancel_and_wait());
        while core.state.lock().stop_requests != 2 {
            std::thread::yield_now();
        }

        let candidate = profile(window_target(), vec![]);
        let error = core
            .execute(
                &candidate,
                control(
                    Arc::new(AtomicU64::new(1)),
                    Arc::new(AtomicBool::new(false)),
                ),
            )
            .unwrap_err();
        assert!(error.contains("stopping"));

        drop(stop_owner);
        first.join().unwrap().unwrap();
        second.join().unwrap().unwrap();
        assert_eq!(core.state.lock().stop_requests, 0);
        core.execute(
            &candidate,
            control(
                Arc::new(AtomicU64::new(1)),
                Arc::new(AtomicBool::new(false)),
            ),
        )
        .unwrap();
    }
}

/// Whether the chosen app only took too long to answer.
fn is_busy(error: &str) -> bool {
    [
        "AX error -25204",
        "macOS exact-window focus operation exceeded",
        "main-thread operation timed out",
    ]
    .iter()
    .any(|text| error.contains(text))
}

/// Tries again for a moment while the chosen app is too busy to answer. Only for
/// questions that are asked while nothing is held.
fn ask_busy_app(
    control: &PlaybackControl,
    ask: impl Fn() -> Result<(), String>,
) -> Result<(), String> {
    let started = Instant::now();
    loop {
        let result = ask();
        let retry = result.as_ref().is_err_and(|error| is_busy(error))
            && started.elapsed() < BUSY_APP_TIME
            && control.require_current().is_ok()
            && !control.paused.load(Ordering::SeqCst);
        if !retry {
            return result;
        }
        std::thread::sleep(BUSY_APP_RETRY);
    }
}

/// Checks the run settings against the steps, as Windows does in `run_settings.rs`.
fn ensure_runnable(profile: &SchemaV2MacroProfile) -> Result<(), String> {
    let mut enabled = profile.steps.iter().filter(|step| step_enabled(step));
    if profile.playback.run_until_stopped && enabled.clone().next().is_none() {
        return Err("A macro that runs until stopped needs at least one step that is on.".into());
    }
    if profile.playback.use_current_position
        && enabled.any(|step| matches!(step, SchemaV2InputStep::PointerMove { .. }))
    {
        return Err("This macro clicks where your pointer is, so it cannot also move the pointer. Turn that setting off, or take out the steps that move the pointer.".into());
    }
    Ok(())
}

fn step_enabled(step: &SchemaV2InputStep) -> bool {
    match step {
        SchemaV2InputStep::KeyDown { enabled, .. }
        | SchemaV2InputStep::KeyUp { enabled, .. }
        | SchemaV2InputStep::PointerMove { enabled, .. }
        | SchemaV2InputStep::ButtonDown { enabled, .. }
        | SchemaV2InputStep::ButtonUp { enabled, .. }
        | SchemaV2InputStep::Scroll { enabled, .. }
        | SchemaV2InputStep::Wait { enabled, .. } => *enabled,
    }
}

fn step_delay_ms(
    step: &SchemaV2InputStep,
    playback: &crate::schema_v2::SchemaV2PlaybackConfig,
) -> u64 {
    if matches!(step, SchemaV2InputStep::Wait { .. }) {
        return 0;
    }
    if playback.timing_mode == SchemaV2TimingMode::Fixed {
        return playback.fixed_step_delay_ms.get();
    }
    match step {
        SchemaV2InputStep::KeyDown { delay_ms, .. }
        | SchemaV2InputStep::KeyUp { delay_ms, .. }
        | SchemaV2InputStep::PointerMove { delay_ms, .. }
        | SchemaV2InputStep::ButtonDown { delay_ms, .. }
        | SchemaV2InputStep::ButtonUp { delay_ms, .. }
        | SchemaV2InputStep::Scroll { delay_ms, .. }
        | SchemaV2InputStep::Wait { delay_ms, .. } => delay_ms.get(),
    }
}

fn is_press(step: &SchemaV2InputStep) -> bool {
    matches!(
        step,
        SchemaV2InputStep::KeyDown { .. } | SchemaV2InputStep::ButtonDown { .. }
    )
}

/// What this step lets go of.
fn release_identity(step: &SchemaV2InputStep) -> Option<HeldIdentity> {
    match step {
        SchemaV2InputStep::KeyUp { .. } | SchemaV2InputStep::ButtonUp { .. } => {
            construct_event(step).ok()?.2
        }
        _ => None,
    }
}

/// Whether the macro only clicks, with no time of its own. Its delay between runs is
/// then how often it clicks.
fn is_clicker(
    steps: &[&SchemaV2InputStep],
    playback: &crate::schema_v2::SchemaV2PlaybackConfig,
) -> bool {
    steps.iter().all(|step| {
        matches!(
            step,
            SchemaV2InputStep::ButtonDown { .. } | SchemaV2InputStep::ButtonUp { .. }
        ) && step_delay_ms(step, playback) == 0
    })
}

fn dependent_pointer_position(step: &SchemaV2InputStep) -> Option<&SchemaV2PointerPosition> {
    match step {
        SchemaV2InputStep::ButtonDown { position, .. }
        | SchemaV2InputStep::ButtonUp { position, .. }
        | SchemaV2InputStep::Scroll { position, .. } => Some(position),
        _ => None,
    }
}

fn construct_event(
    step: &SchemaV2InputStep,
) -> Result<(MacosEvent, Option<HeldIdentity>, Option<HeldIdentity>), String> {
    let (kind, down, up) = match step {
        SchemaV2InputStep::KeyDown { key, .. } => {
            let key_code = supported_key_code(key)?;
            (
                MacosEventKind::Key {
                    key_code,
                    down: true,
                },
                Some(HeldIdentity::Key(key_code)),
                None,
            )
        }
        SchemaV2InputStep::KeyUp { key, .. } => {
            let key_code = supported_key_code(key)?;
            (
                MacosEventKind::Key {
                    key_code,
                    down: false,
                },
                None,
                Some(HeldIdentity::Key(key_code)),
            )
        }
        SchemaV2InputStep::PointerMove { position, .. } => (
            MacosEventKind::PointerMove {
                x: position.x.get(),
                y: position.y.get(),
                drag_button: None,
            },
            None,
            None,
        ),
        SchemaV2InputStep::ButtonDown {
            button, position, ..
        } => {
            require_supported_button(*button)?;
            (
                MacosEventKind::Button {
                    button: *button,
                    down: true,
                    x: position.x.get(),
                    y: position.y.get(),
                    clicks: 1,
                },
                Some(HeldIdentity::Button(*button)),
                None,
            )
        }
        SchemaV2InputStep::ButtonUp {
            button, position, ..
        } => {
            require_supported_button(*button)?;
            (
                MacosEventKind::Button {
                    button: *button,
                    down: false,
                    x: position.x.get(),
                    y: position.y.get(),
                    clicks: 1,
                },
                None,
                Some(HeldIdentity::Button(*button)),
            )
        }
        SchemaV2InputStep::Scroll {
            position, scroll, ..
        } => {
            if scroll.axis != SchemaV2ScrollAxis::Vertical
                || scroll.unit != SchemaV2ScrollUnit::Line
                || scroll.precise
                || scroll.phase != SchemaV2ScrollPhase::None
                || scroll.momentum_phase != SchemaV2MomentumPhase::None
                || !matches!(scroll.support, SchemaV2ScrollSupport::Supported)
            {
                return Err("unsupported macOS scroll semantics are never coerced".into());
            }
            let delta = scroll.delta.get();
            if delta.fract() != 0.0 || delta < i32::MIN as f64 || delta > i32::MAX as f64 {
                return Err(
                    "macOS line scroll delta must be an exact signed 32-bit integer".into(),
                );
            }
            (
                MacosEventKind::VerticalScroll {
                    lines: delta as i32,
                    x: position.x.get(),
                    y: position.y.get(),
                },
                None,
                None,
            )
        }
        SchemaV2InputStep::Wait { .. } => {
            return Err("wait steps do not construct native events".into())
        }
    };
    Ok((
        MacosEvent {
            source_id: SOURCE_ID,
            kind,
            destination: match step {
                SchemaV2InputStep::PointerMove { position, .. }
                | SchemaV2InputStep::ButtonDown { position, .. }
                | SchemaV2InputStep::ButtonUp { position, .. }
                | SchemaV2InputStep::Scroll { position, .. } => Some(position.clone()),
                SchemaV2InputStep::KeyDown { .. }
                | SchemaV2InputStep::KeyUp { .. }
                | SchemaV2InputStep::Wait { .. } => None,
            },
        },
        down,
        up,
    ))
}

fn supported_key_code(key: &SchemaV2NativeKey) -> Result<u16, String> {
    let SchemaV2NativeKey::Macos { key_code, .. } = key else {
        return Err("foreign key identity is never translated for macOS".into());
    };
    // 0-126 are physical ANSI/ISO/JIS virtual-key positions. 63 is Fn,
    // which Quartz does not model as a reliable independent key transition.
    if *key_code > 126 || *key_code == 63 {
        return Err("unsupported macOS Fn, media, or unknown key identity".into());
    }
    Ok(*key_code)
}

fn require_supported_button(button: SchemaV2MouseButton) -> Result<(), String> {
    match button {
        SchemaV2MouseButton::Left | SchemaV2MouseButton::Right | SchemaV2MouseButton::Middle => {
            Ok(())
        }
        SchemaV2MouseButton::X1 | SchemaV2MouseButton::X2 => {
            Err("unsupported macOS auxiliary mouse button".into())
        }
    }
}

fn reserve_pending(held: &mut Vec<HeldInput>, identity: HeldIdentity) -> bool {
    if !held.iter().any(|entry| entry.identity == identity) {
        held.push(HeldInput {
            identity,
            phase: HeldPhase::PendingDown,
        });
        true
    } else {
        false
    }
}

fn promote_held(held: &mut [HeldInput], identity: &HeldIdentity) {
    if let Some(entry) = held.iter_mut().find(|entry| &entry.identity == identity) {
        entry.phase = HeldPhase::Held;
    }
}

fn remove_held(held: &mut Vec<HeldInput>, identity: &HeldIdentity) {
    if let Some(index) = held.iter().position(|entry| &entry.identity == identity) {
        held.remove(index);
    }
}

fn current_drag_button(held: &[HeldInput]) -> Option<SchemaV2MouseButton> {
    held.iter().rev().find_map(|entry| match &entry.identity {
        HeldIdentity::Button(button) => Some(*button),
        HeldIdentity::Key(_) => None,
    })
}

fn cleanup_event<A: MacosPlaybackAdapter>(
    adapter: &A,
    identity: &HeldIdentity,
) -> Result<MacosEvent, String> {
    let kind = match identity {
        HeldIdentity::Key(key_code) => MacosEventKind::Key {
            key_code: *key_code,
            down: false,
        },
        HeldIdentity::Button(button) => {
            let (x, y) = adapter.current_cursor()?;
            MacosEventKind::Button {
                button: *button,
                down: false,
                x,
                y,
                clicks: 1,
            }
        }
    };
    Ok(MacosEvent {
        source_id: SOURCE_ID,
        kind,
        destination: None,
    })
}

fn points_match(left: (f64, f64), right: (f64, f64)) -> bool {
    const EPSILON: f64 = 0.5;
    (left.0 - right.0).abs() <= EPSILON && (left.1 - right.1).abs() <= EPSILON
}

#[cfg(target_os = "macos")]
mod native {
    use std::{
        cell::RefCell,
        sync::{
            atomic::{AtomicBool, AtomicU64, Ordering},
            Arc,
        },
        time::{Duration, Instant},
    };

    use super::{
        DispatchEvidence, DispatchFailure, MacosEvent, MacosEventKind, MacosPlaybackAdapter,
        PlaybackControl,
    };
    use crate::{
        lifecycle::CancellationProbe,
        model::{PermissionCapabilityState, SecureInputState, UserSessionState},
        platform::Environment,
        schema_v2::{
            SchemaV2DisplayTopology, SchemaV2MouseButton, SchemaV2PointerPosition,
            SchemaV2WindowTarget,
        },
    };
    use objc2_core_foundation::{CFRetained, CGPoint};
    use objc2_core_graphics::{
        CGEvent, CGEventField, CGEventSource, CGEventSourceStateID, CGEventTapLocation,
        CGEventType, CGMouseButton, CGScrollEventUnit,
    };
    const RELEASE_OBSERVATION_TIMEOUT: Duration = Duration::from_millis(250);
    const RELEASE_OBSERVATION_POLL: Duration = Duration::from_millis(2);

    /// Complete native composition kept private while the production backend is
    /// disabled. Every ordinary post is supplied as a closure to the retained
    /// exact-window gate; only unconditional cleanup can call the poster without
    /// target/focus/ordinary-permission checks.
    pub(crate) struct NativePlaybackAdapter {
        environment: Arc<Environment>,
        source_session: u64,
    }

    impl NativePlaybackAdapter {
        pub(crate) fn new(environment: Arc<Environment>) -> Self {
            static NEXT_SOURCE_SESSION: AtomicU64 = AtomicU64::new(1);
            Self {
                environment,
                source_session: NEXT_SOURCE_SESSION.fetch_add(1, Ordering::SeqCst),
            }
        }

        fn cancellation_probe(control: &PlaybackControl) -> CancellationProbe {
            let control = control.clone();
            Arc::new(move || control.require_current().is_err())
        }

        fn observe_destination(
            &self,
            target: &SchemaV2WindowTarget,
            event: &MacosEvent,
            control: &PlaybackControl,
        ) -> Result<(), String> {
            control.require_current()?;
            if let Some(position) = &event.destination {
                self.environment.validate_pointer_before_move(
                    target.clone(),
                    position.clone(),
                    Self::cancellation_probe(control),
                )
            } else {
                self.environment
                    .observe_exact_playback_focus(target.clone(), Self::cancellation_probe(control))
            }
        }
    }

    impl MacosPlaybackAdapter for NativePlaybackAdapter {
        fn preflight(
            &self,
            target: &SchemaV2WindowTarget,
            control: &PlaybackControl,
        ) -> Result<(), String> {
            control.require_current()?;
            let snapshot = self.environment.capability_snapshot();
            if snapshot.input_posting.state != PermissionCapabilityState::Available {
                return Err("macOS Event Posting permission is unavailable".into());
            }
            if snapshot.target_control.state != PermissionCapabilityState::Available {
                return Err("macOS Accessibility target control is unavailable".into());
            }
            if snapshot.secure_input.state != SecureInputState::Clear {
                return Err("Secure Input prevents macOS playback".into());
            }
            if snapshot.user_session.state != UserSessionState::Active {
                return Err("the active macOS GUI session is unavailable".into());
            }
            self.environment.revalidate_target_patiently(target.clone())
        }

        fn focus(
            &self,
            target: &SchemaV2WindowTarget,
            control: &PlaybackControl,
        ) -> Result<(), String> {
            self.environment
                .focus_and_verify_target(target.clone(), Self::cancellation_probe(control))
        }

        fn current_topology(&self) -> Result<SchemaV2DisplayTopology, String> {
            self.environment.current_playback_topology()
        }

        fn current_cursor(&self) -> Result<(f64, f64), String> {
            self.environment.current_playback_cursor()
        }

        fn check_pointer(
            &self,
            target: &SchemaV2WindowTarget,
            position: &SchemaV2PointerPosition,
            control: &PlaybackControl,
        ) -> Result<(), String> {
            self.environment.validate_pointer_before_move(
                target.clone(),
                position.clone(),
                Self::cancellation_probe(control),
            )
        }

        fn commit(
            &self,
            target: &SchemaV2WindowTarget,
            event: &MacosEvent,
            control: &PlaybackControl,
        ) -> Result<DispatchEvidence, DispatchFailure> {
            let sink_entered = Arc::new(AtomicBool::new(false));
            let entered_at_sink = sink_entered.clone();
            let descriptor = event.clone();
            let source_session = self.source_session;
            let dispatch = Box::new(move || {
                // Once the final gate enters the native sink, every error is
                // conservatively cleanup-requiring: CGEventPost has no receipt.
                entered_at_sink.store(true, Ordering::SeqCst);
                with_native_poster(source_session, |poster| poster.post(&descriptor))?;
                Ok(())
            });
            let result = if let Some(position) = &event.destination {
                if matches!(event.kind, MacosEventKind::PointerMove { .. }) {
                    self.environment.dispatch_validated_pointer_move(
                        target.clone(),
                        position.clone(),
                        Self::cancellation_probe(control),
                        dispatch,
                    )
                } else {
                    self.environment.dispatch_validated_pointer_action(
                        target.clone(),
                        position.clone(),
                        Self::cancellation_probe(control),
                        dispatch,
                    )
                }
            } else {
                self.environment.dispatch_validated_nonpointer_action(
                    target.clone(),
                    Self::cancellation_probe(control),
                    dispatch,
                )
            };
            if let Err(error) = result {
                return Err(if sink_entered.load(Ordering::SeqCst) {
                    DispatchFailure::IssuedUnobserved(error)
                } else {
                    DispatchFailure::DefinitelyNotIssued(error)
                });
            }
            // Like an unobserved post, this keeps input held for the cleanup, but it
            // also says why, such as that the window is no longer in front.
            self.observe_destination(target, event, control)
                .map_err(DispatchFailure::IssuedUnobserved)?;
            Ok(DispatchEvidence::PostIssuedTargetObserved)
        }

        fn require_in_front(
            &self,
            target: &SchemaV2WindowTarget,
            control: &PlaybackControl,
        ) -> Result<(), String> {
            self.environment
                .observe_exact_playback_focus(target.clone(), Self::cancellation_probe(control))
        }

        fn require_present(&self, target: &SchemaV2WindowTarget) -> Result<(), String> {
            self.environment.revalidate_target(target.clone())
        }

        fn this_app_in_front(&self) -> bool {
            self.environment.this_app_is_active()
        }

        fn commit_cleanup(&self, event: &MacosEvent) -> Result<DispatchEvidence, String> {
            let descriptor = event.clone();
            let source_session = self.source_session;
            self.environment
                .dispatch_unconditional_playback_cleanup(Box::new(move || {
                    with_native_poster(source_session, |poster| poster.post(&descriptor))
                }))?;
            // macOS delivers the event a little later than the post returns.
            let deadline = Instant::now() + RELEASE_OBSERVATION_TIMEOUT;
            loop {
                if release_observed(event)? {
                    return Ok(DispatchEvidence::PostIssuedTargetObserved);
                }
                if Instant::now() >= deadline {
                    return Ok(DispatchEvidence::PostIssuedUnobserved);
                }
                std::thread::sleep(RELEASE_OBSERVATION_POLL);
            }
        }
    }

    /// Owns one private-state event source for an entire playback session.
    /// It has no target-specific posting API and always uses the system HID tap.
    struct NativeEventPoster {
        source: CFRetained<CGEventSource>,
    }

    thread_local! {
        static NATIVE_EVENT_POSTER: RefCell<Option<(u64, NativeEventPoster)>> = const { RefCell::new(None) };
    }

    fn with_native_poster<T>(
        source_session: u64,
        operation: impl FnOnce(&NativeEventPoster) -> Result<T, String>,
    ) -> Result<T, String> {
        NATIVE_EVENT_POSTER.with(|poster| {
            let mut poster = poster.borrow_mut();
            if poster
                .as_ref()
                .is_none_or(|(active_session, _)| *active_session != source_session)
            {
                *poster = Some((source_session, NativeEventPoster::new()?));
            }
            operation(
                &poster
                    .as_ref()
                    .expect("native event poster was initialized")
                    .1,
            )
        })
    }

    impl NativeEventPoster {
        fn new() -> Result<Self, String> {
            let source = CGEventSource::new(CGEventSourceStateID::Private)
                .ok_or_else(|| "failed to create a private macOS event source".to_string())?;
            CGEventSource::set_user_data(Some(&source), super::SOURCE_ID as i64);
            Ok(Self { source })
        }

        fn post(&self, descriptor: &MacosEvent) -> Result<(), String> {
            if descriptor.source_id != super::SOURCE_ID {
                return Err("macOS event marker did not match the owned playback source".into());
            }
            let event = match descriptor.kind {
                MacosEventKind::Key { key_code, down } => {
                    CGEvent::new_keyboard_event(Some(&self.source), key_code, down)
                }
                MacosEventKind::PointerMove { x, y, drag_button } => {
                    let (event_type, native_button) = match drag_button {
                        None => (CGEventType::MouseMoved, CGMouseButton::Left),
                        Some(SchemaV2MouseButton::Left) => {
                            (CGEventType::LeftMouseDragged, CGMouseButton::Left)
                        }
                        Some(SchemaV2MouseButton::Right) => {
                            (CGEventType::RightMouseDragged, CGMouseButton::Right)
                        }
                        Some(SchemaV2MouseButton::Middle) => {
                            (CGEventType::OtherMouseDragged, CGMouseButton::Center)
                        }
                        Some(SchemaV2MouseButton::X1 | SchemaV2MouseButton::X2) => {
                            unreachable!(
                                "auxiliary buttons are rejected before native construction"
                            )
                        }
                    };
                    CGEvent::new_mouse_event(
                        Some(&self.source),
                        event_type,
                        CGPoint { x, y },
                        native_button,
                    )
                }
                MacosEventKind::Button {
                    button,
                    down,
                    x,
                    y,
                    clicks,
                } => {
                    let (event_type, native_button) = mouse_event(button, down);
                    // Without a place of its own it belongs where the pointer is now.
                    // An older place would pull a moving pointer back.
                    let place = if descriptor.destination.is_none() {
                        CGEvent::new(None).map(|now| CGEvent::location(Some(&now)))
                    } else {
                        None
                    }
                    .unwrap_or(CGPoint { x, y });
                    CGEvent::new_mouse_event(Some(&self.source), event_type, place, native_button)
                        .inspect(|event| {
                            CGEvent::set_integer_value_field(
                                Some(event),
                                CGEventField::MouseEventClickState,
                                i64::from(clicks),
                            );
                        })
                }
                MacosEventKind::VerticalScroll { lines, .. } => CGEvent::new_scroll_wheel_event2(
                    Some(&self.source),
                    CGScrollEventUnit::Line,
                    1,
                    lines,
                    0,
                    0,
                ),
            }
            .ok_or_else(|| "CoreGraphics refused to construct a macOS input event".to_string())?;
            CGEvent::set_integer_value_field(
                Some(&event),
                CGEventField::EventSourceUserData,
                descriptor.source_id as i64,
            );
            CGEvent::post(CGEventTapLocation::HIDEventTap, Some(&event));
            Ok(())
        }
    }

    fn release_observed(descriptor: &MacosEvent) -> Result<bool, String> {
        match descriptor.kind {
            MacosEventKind::Key {
                key_code,
                down: false,
            } => Ok(!CGEventSource::key_state(
                CGEventSourceStateID::CombinedSessionState,
                key_code,
            )),
            MacosEventKind::Button {
                button,
                down: false,
                ..
            } => Ok(!CGEventSource::button_state(
                CGEventSourceStateID::CombinedSessionState,
                mouse_event(button, false).1,
            )),
            _ => Err("release observation requires a key-up or button-up event".into()),
        }
    }

    fn mouse_event(button: SchemaV2MouseButton, down: bool) -> (CGEventType, CGMouseButton) {
        match (button, down) {
            (SchemaV2MouseButton::Left, true) => (CGEventType::LeftMouseDown, CGMouseButton::Left),
            (SchemaV2MouseButton::Left, false) => (CGEventType::LeftMouseUp, CGMouseButton::Left),
            (SchemaV2MouseButton::Right, true) => {
                (CGEventType::RightMouseDown, CGMouseButton::Right)
            }
            (SchemaV2MouseButton::Right, false) => {
                (CGEventType::RightMouseUp, CGMouseButton::Right)
            }
            (SchemaV2MouseButton::Middle, true) => {
                (CGEventType::OtherMouseDown, CGMouseButton::Center)
            }
            (SchemaV2MouseButton::Middle, false) => {
                (CGEventType::OtherMouseUp, CGMouseButton::Center)
            }
            (SchemaV2MouseButton::X1 | SchemaV2MouseButton::X2, _) => {
                unreachable!("auxiliary buttons are rejected before native construction")
            }
        }
    }
    #[cfg(test)]
    mod tests {
        use super::*;
        #[test]
        fn native_cancellation_probe_retains_visual_pause_guard_without_native_input() {
            let epoch = Arc::new(AtomicU64::new(0));
            let control = PlaybackControl {
                expected_generation: 1,
                generation: Arc::new(AtomicU64::new(1)),
                cancelled: Arc::new(AtomicBool::new(false)),
                paused: Arc::new(AtomicBool::new(false)),
                pause_epoch: epoch.clone(),
                visual_pause: Some(0),
                show_waiting: Arc::new(|_| {}),
            };
            let probe = NativePlaybackAdapter::cancellation_probe(&control);
            assert!(!probe());
            epoch.fetch_add(2, Ordering::SeqCst);
            assert!(probe());
            let ordinary = PlaybackControl {
                visual_pause: None,
                show_waiting: Arc::new(|_| {}),
                ..control.clone()
            };
            assert!(!NativePlaybackAdapter::cancellation_probe(&ordinary)());
            ordinary.cancelled.store(true, Ordering::SeqCst);
            assert!(NativePlaybackAdapter::cancellation_probe(&ordinary)());
        }
    }
}

#[cfg(all(
    target_os = "macos",
    any(feature = "native-test-harness", feature = "macos-final-candidate")
))]
pub(crate) use native::NativePlaybackAdapter;
