use std::{
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc,
    },
    thread,
    time::{Duration, Instant},
};

use parking_lot::{Condvar, Mutex};
use tauri::{AppHandle, Emitter};

use crate::{
    condition_action::click_end,
    loops::{self, ActiveLoops, PASS_PAUSE_MS},
    model::{
        new_step_id, InputStep, KeyCodes, KeyModifier, MacroProfile, MouseButton, PlaybackConfig,
        PlaybackState, PlaybackStatus, TimingMode, DEFAULT_CHAR_DELAY_MS,
    },
    platform::{self, DispatchError},
    run_settings::{ensure_runnable, random_up_to, AtPointer, RunVariation},
    run_watch::{Front, LoopPass, RunEnded, RunEventKind, RunOutcome, RunProgress, RunWatch},
    trigger_runs::PlaybackAtPress,
    variables::Variables,
};

#[derive(Clone)]
pub struct PlaybackRuntime {
    inner: Arc<Mutex<PlaybackInner>>,
    cleanup_gate: Arc<Mutex<()>>,
    watch: RunWatch,
}

const NOT_LAST_INPUT: &str = "a macro sent the hotkey of another macro, which did not start because the first macro had not finished";

/// A macro whose plain start hotkey was sent by the macro that is running.
struct FollowUp {
    vk: u32,
    start: Box<dyn FnOnce() + Send>,
}

/// What to do after a run in which another macro's hotkey was sent.
enum AfterRun {
    Start(Box<dyn FnOnce() + Send>),
    /// The macro sent other input after the hotkey.
    Refuse,
}

struct PlaybackInner {
    last_macro_id: Option<String>,
    /// The last run ended by itself, without a stop or an error, and has not
    /// started another macro yet.
    last_run_finished: bool,
    follow_up: Option<FollowUp>,
    status: PlaybackStatus,
    cancel: Option<PlaybackCancel>,
    paused: Option<Arc<AtomicBool>>,
    completion: Option<Arc<PlaybackCompletion>>,
    pending_releases: Vec<InputStep>,
}

#[derive(Default)]
struct PlaybackCompletion {
    complete: Mutex<bool>,
    changed: Condvar,
}

impl PlaybackCompletion {
    fn mark_complete(&self) {
        *self.complete.lock() = true;
        self.changed.notify_all();
    }

    fn wait(&self) {
        let mut complete = self.complete.lock();
        while !*complete {
            self.changed.wait(&mut complete);
        }
    }
}

#[derive(Clone)]
struct PlaybackCancel {
    flag: Arc<AtomicBool>,
    dispatch_gate: Arc<Mutex<()>>,
    emergency_epoch: Option<(Arc<AtomicU64>, u64)>,
    pause_epoch: Arc<AtomicU64>,
    visual_pause: Option<(u64, Arc<AtomicBool>)>,
}

impl PlaybackCancel {
    fn new() -> Self {
        Self::from_flag(Arc::new(AtomicBool::new(false)))
    }

    fn from_flag(flag: Arc<AtomicBool>) -> Self {
        Self {
            flag,
            dispatch_gate: Arc::new(Mutex::new(())),
            emergency_epoch: None,
            pause_epoch: Arc::new(AtomicU64::new(0)),
            visual_pause: None,
        }
    }

    fn with_emergency_epoch(emergency_epoch: Arc<AtomicU64>, expected_epoch: u64) -> Self {
        Self {
            emergency_epoch: Some((emergency_epoch, expected_epoch)),
            ..Self::new()
        }
    }

    fn request(&self) {
        self.flag.store(true, Ordering::SeqCst);
        // Wait for any dispatch that already passed its final cancellation check.
        let _gate = self.dispatch_gate.lock();
    }

    fn is_cancelled(&self) -> bool {
        self.flag.load(Ordering::SeqCst)
            || self
                .visual_pause
                .as_ref()
                .is_some_and(|(expected, paused)| {
                    self.pause_epoch.load(Ordering::SeqCst) != *expected
                        || paused.load(Ordering::SeqCst)
                })
            || self.is_emergency()
    }

    fn is_emergency(&self) -> bool {
        self.emergency_epoch
            .as_ref()
            .is_some_and(|(epoch, expected)| epoch.load(Ordering::SeqCst) != *expected)
    }

    fn flag(&self) -> &AtomicBool {
        self.flag.as_ref()
    }
    fn with_visual_pause(&self, paused: Arc<AtomicBool>) -> Self {
        Self {
            visual_pause: Some((self.pause_epoch.load(Ordering::SeqCst), paused)),
            ..self.clone()
        }
    }

    fn run_if_not_cancelled(
        &self,
        action: impl FnOnce() -> Result<(), String>,
    ) -> Result<bool, String> {
        let _gate = self.dispatch_gate.lock();
        if self.is_cancelled() {
            return Ok(false);
        }

        action()?;
        Ok(true)
    }
}

impl Default for PlaybackRuntime {
    fn default() -> Self {
        Self {
            inner: Arc::new(Mutex::new(PlaybackInner {
                last_macro_id: None,
                last_run_finished: false,
                follow_up: None,
                status: PlaybackStatus {
                    state: PlaybackState::Idle,
                    macro_id: None,
                },
                cancel: None,
                paused: None,
                completion: None,
                pending_releases: Vec::new(),
            })),
            cleanup_gate: Arc::new(Mutex::new(())),
            watch: RunWatch::default(),
        }
    }
}

impl PlaybackRuntime {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn status(&self) -> PlaybackStatus {
        self.inner.lock().status.clone()
    }

    /// Where the current run is, or where the last one ended.
    pub fn progress(&self) -> RunProgress {
        self.watch.progress()
    }

    pub fn cleanup_is_verified(&self) -> bool {
        let inner = self.inner.lock();
        inner.status.state != PlaybackState::Stopping && inner.pending_releases.is_empty()
    }

    /// `ended` belongs to the trigger that asked for this run. Setting it at any
    /// time cancels the run.
    #[allow(clippy::too_many_arguments)]
    pub fn play(
        &self,
        app: AppHandle,
        profile: MacroProfile,
        ended: Option<Arc<AtomicBool>>,
        emergency_epoch: Arc<AtomicU64>,
        expected_epoch: u64,
        visual: crate::visual::VisualExecution,
        #[cfg(windows)] safety_stop: crate::triggers::SafetyStopSignal,
    ) -> Result<PlaybackStatus, String> {
        ensure_runnable(&profile)?;
        let mut cancel = PlaybackCancel::with_emergency_epoch(emergency_epoch, expected_epoch);
        if let Some(ended) = ended {
            cancel.flag = ended;
        }
        let paused = Arc::new(AtomicBool::new(false));
        let completion = Arc::new(PlaybackCompletion::default());
        let status = PlaybackStatus {
            state: PlaybackState::Running,
            macro_id: Some(profile.id.clone()),
        };

        let status = self.try_transition_with_emitter(
            |inner| {
                if inner.status.state != PlaybackState::Idle || !inner.pending_releases.is_empty() {
                    return Err("another macro is already running".into());
                }
                self.watch.begin(&profile.id);

                inner.status = status.clone();
                inner.last_macro_id = status.macro_id.clone();
                inner.follow_up = None;
                inner.cancel = Some(cancel.clone());
                inner.paused = Some(paused.clone());
                inner.completion = Some(completion.clone());
                inner.pending_releases.clear();
                Ok(status.clone())
            },
            |status| {
                let _ = app.emit("playback:state", status);
            },
        )?;

        let runtime = self.clone();
        thread::spawn(move || {
            // Without this watch, keys that the macro holds could block the
            // emergency stop shortcut, so do not play without it.
            #[cfg(windows)]
            let emergency_watch = match crate::emergency_keys::EmergencyKeyWatch::start(move || {
                safety_stop.signal_emergency().is_ok()
            }) {
                Ok(watch) => watch,
                Err(error) => {
                    runtime.finish_execution(&app, false, None, Default::default());
                    let _ = app.emit(
                        "playback:ended",
                        RunEnded {
                            outcome: RunOutcome::Failed,
                            error: Some(format!("playback did not start: {error}")),
                            inputs_released: true,
                            progress: runtime.progress(),
                        },
                    );
                    completion.mark_complete();
                    return;
                }
            };
            let stop = cancel.clone();
            let target = profile.target.clone();
            let waiting_runtime = runtime.clone();
            let waiting_app = app.clone();
            let execution = run_profile_with_mechanics_detailed(
                profile,
                cancel,
                paused,
                &VisualPlaybackMechanics {
                    visual,
                    watch: runtime.watch.clone(),
                    show_waiting: Box::new(move |waiting| {
                        waiting_runtime.set_waiting(&waiting_app, waiting);
                    }),
                },
                move |step| platform::before_play_step(&target, step),
            );
            let ended = RunEnded {
                outcome: match &execution.result {
                    Err(_) => RunOutcome::Failed,
                    Ok(()) if stop.is_cancelled() => RunOutcome::Stopped,
                    Ok(()) if runtime.watch.was_stopped_by_check() => RunOutcome::StoppedByCheck,
                    Ok(()) => RunOutcome::Finished,
                },
                error: execution.result.as_ref().err().cloned(),
                inputs_released: execution.pending_releases.is_empty(),
                progress: runtime.progress(),
            };
            // Another macro can start as soon as this one is finished.
            #[cfg(windows)]
            let last_sent_press = {
                emergency_watch.finish(|| stop.is_emergency());
                crate::emergency_keys::last_sent_press()
            };
            #[cfg(not(windows))]
            let last_sent_press = None;
            let follow_up = runtime.finish_execution(
                &app,
                execution.result.is_ok(),
                last_sent_press,
                execution.pending_releases,
            );
            let _ = app.emit("playback:ended", ended);
            completion.mark_complete();
            match follow_up {
                Some(AfterRun::Start(start)) => start(),
                Some(AfterRun::Refuse) => {
                    let _ = app.emit("error", NOT_LAST_INPUT);
                }
                None => {}
            }
        });

        Ok(status)
    }

    pub fn toggle_pause(&self, app: &AppHandle) -> PlaybackStatus {
        self.toggle_pause_with_emitter(|status| {
            let _ = app.emit("playback:state", status);
        })
    }

    /// Shows that the run waits because this app is in front, or that it goes on.
    fn set_waiting(&self, app: &AppHandle, waiting: bool) {
        self.set_waiting_with_emitter(waiting, |status| {
            let _ = app.emit("playback:state", status);
        });
    }

    fn set_waiting_with_emitter(&self, waiting: bool, mut emit: impl FnMut(PlaybackStatus)) {
        let mut inner = self.inner.lock();
        let next = match inner.status.state {
            PlaybackState::Running if waiting => PlaybackState::Waiting,
            PlaybackState::Waiting if !waiting => PlaybackState::Running,
            _ => return,
        };
        inner.status.state = next;
        emit(inner.status.clone());
    }

    /// Goes back to the chosen window while the run waits for it.
    pub fn carry_on(&self) -> PlaybackStatus {
        let inner = self.inner.lock();
        if inner.status.state == PlaybackState::Waiting {
            self.watch.ask_to_carry_on();
        }
        inner.status.clone()
    }

    fn toggle_pause_with_emitter(&self, emit: impl FnMut(PlaybackStatus)) -> PlaybackStatus {
        self.transition_with_emitter(
            |inner| {
                match inner.status.state {
                    PlaybackState::Running | PlaybackState::Waiting => {
                        if let Some(cancel) = &inner.cancel {
                            cancel.pause_epoch.fetch_add(1, Ordering::SeqCst);
                        }
                        if let Some(paused) = &inner.paused {
                            paused.store(true, Ordering::SeqCst);
                        }
                        inner.status.state = PlaybackState::Paused;
                    }
                    PlaybackState::Paused => {
                        if let Some(cancel) = &inner.cancel {
                            cancel.pause_epoch.fetch_add(1, Ordering::SeqCst);
                        }
                        // This app has the button that carries on, so the chosen
                        // window has to come back to the front first.
                        self.watch.ask_to_carry_on();
                        if let Some(paused) = &inner.paused {
                            paused.store(false, Ordering::SeqCst);
                        }
                        inner.status.state = PlaybackState::Running;
                    }
                    _ => {}
                }
                inner.status.clone()
            },
            emit,
        )
    }

    pub fn stop(&self, app: &AppHandle) -> PlaybackStatus {
        self.stop_with_emitter(|status| {
            let _ = app.emit("playback:state", status);
        });
        if let Err(error) = self.retry_pending_releases_with_emitter(|status| {
            let _ = app.emit("playback:state", status);
        }) {
            let _ = app.emit("error", error);
        }
        self.status()
    }

    /// Starts a macro whose plain start hotkey the running macro sent, once that
    /// macro has finished by itself. Like `on_trigger_press`, this must not hold
    /// up the hotkey thread.
    ///
    /// Returns an error if that macro has finished and sent other input after
    /// the hotkey.
    #[cfg(any(windows, test))]
    pub(crate) fn start_after_current(
        &self,
        macro_id: &str,
        vk: u32,
        last_sent_press: Option<u32>,
        start: Box<dyn FnOnce() + Send>,
    ) -> Result<(), &'static str> {
        let Some(mut inner) = self.inner.try_lock_for(Duration::from_millis(50)) else {
            return Ok(());
        };
        // A macro that sends its own hotkey must not start itself again.
        if inner.last_macro_id.as_deref() == Some(macro_id) {
            return Ok(());
        }
        match inner.status.state {
            PlaybackState::Running | PlaybackState::Waiting | PlaybackState::Paused => {
                inner.follow_up = Some(FollowUp { vk, start });
            }
            PlaybackState::Idle if inner.last_run_finished => {
                if last_sent_press != Some(vk) {
                    return Err(NOT_LAST_INPUT);
                }
                inner.last_run_finished = false;
                drop(inner);
                start();
            }
            _ => {}
        }
        Ok(())
    }

    /// Reports what a hotkey or button press finds, and stops the macro if it
    /// is the one that runs and `stop` is set.
    pub(crate) fn on_trigger_press(
        &self,
        app: &AppHandle,
        macro_id: &str,
        stop: bool,
    ) -> PlaybackAtPress {
        self.on_trigger_press_with_emitter(macro_id, stop, |status| {
            let _ = app.emit("playback:state", status);
        })
    }

    fn on_trigger_press_with_emitter(
        &self,
        macro_id: &str,
        stop: bool,
        mut emit: impl FnMut(PlaybackStatus),
    ) -> PlaybackAtPress {
        // The hotkey thread also receives the emergency shortcut, so it must not
        // wait. Only a stop that is in progress holds this lock for long.
        let Some(mut inner) = self.inner.try_lock_for(Duration::from_millis(50)) else {
            return PlaybackAtPress::Stopping;
        };
        // A released hold or an emergency stop cancels the run before its state
        // changes.
        if inner
            .cancel
            .as_ref()
            .is_some_and(PlaybackCancel::is_cancelled)
        {
            return PlaybackAtPress::Stopping;
        }
        match inner.status.state {
            PlaybackState::Stopping => PlaybackAtPress::Stopping,
            PlaybackState::Running | PlaybackState::Waiting | PlaybackState::Paused
                if stop && inner.status.macro_id.as_deref() == Some(macro_id) =>
            {
                if let Some(cancel) = &inner.cancel {
                    cancel.flag.store(true, Ordering::SeqCst);
                }
                inner.status.state = PlaybackState::Stopping;
                emit(inner.status.clone());
                PlaybackAtPress::StoppedThis
            }
            _ => PlaybackAtPress::CanAsk,
        }
    }

    pub fn cancel_and_wait(&self) -> Result<(), String> {
        let (cancel, completion) = {
            let inner = self.inner.lock();
            (inner.cancel.clone(), inner.completion.clone())
        };
        if let Some(cancel) = cancel {
            cancel.request();
        }
        if let Some(completion) = completion {
            completion.wait();
        }
        self.retry_pending_releases_with_emitter(|_| {})
    }

    fn stop_with_emitter(&self, emit: impl FnMut(PlaybackStatus)) -> PlaybackStatus {
        self.transition_with_emitter(
            |inner| {
                if let Some(cancel) = &inner.cancel {
                    cancel.request();
                }
                if matches!(
                    inner.status.state,
                    PlaybackState::Running | PlaybackState::Waiting | PlaybackState::Paused
                ) {
                    inner.status.state = PlaybackState::Stopping;
                }
                inner.status.clone()
            },
            emit,
        )
    }

    /// Returns the macro to start next.
    fn finish_execution(
        &self,
        app: &AppHandle,
        completed: bool,
        last_sent_press: Option<u32>,
        pending_releases: Vec<InputStep>,
    ) -> Option<AfterRun> {
        self.finish_execution_with_emitter(completed, last_sent_press, pending_releases, |status| {
            let _ = app.emit("playback:state", status);
        })
    }

    fn finish_execution_with_emitter(
        &self,
        completed: bool,
        last_sent_press: Option<u32>,
        pending_releases: Vec<InputStep>,
        emit: impl FnMut(PlaybackStatus),
    ) -> Option<AfterRun> {
        let mut follow_up = None;
        self.transition_with_emitter(
            |inner| {
                let stopped = inner
                    .cancel
                    .as_ref()
                    .is_some_and(PlaybackCancel::is_cancelled);
                inner.last_run_finished = completed && !stopped && pending_releases.is_empty();
                follow_up = inner
                    .follow_up
                    .take()
                    .filter(|_| inner.last_run_finished)
                    .map(|next| {
                        if last_sent_press == Some(next.vk) {
                            inner.last_run_finished = false;
                            AfterRun::Start(next.start)
                        } else {
                            AfterRun::Refuse
                        }
                    });
                inner.cancel = None;
                inner.paused = None;
                inner.completion = None;
                inner.pending_releases = pending_releases;
                if inner.pending_releases.is_empty() {
                    inner.status = PlaybackStatus {
                        state: PlaybackState::Idle,
                        macro_id: None,
                    };
                } else {
                    inner.status.state = PlaybackState::Stopping;
                }
                inner.status.clone()
            },
            emit,
        );
        follow_up
    }

    #[cfg(test)]
    fn finish_with_emitter(&self, emit: impl FnMut(PlaybackStatus)) -> PlaybackStatus {
        self.transition_with_emitter(
            |inner| {
                inner.cancel = None;
                inner.paused = None;
                inner.completion = None;
                inner.pending_releases.clear();
                inner.status = PlaybackStatus {
                    state: PlaybackState::Idle,
                    macro_id: None,
                };
                inner.status.clone()
            },
            emit,
        )
    }

    fn retry_pending_releases_with_emitter(
        &self,
        emit: impl FnMut(PlaybackStatus),
    ) -> Result<(), String> {
        self.retry_pending_releases_with_mechanics(&PlatformPlaybackMechanics, emit)
    }

    fn retry_pending_releases_with_mechanics<M: PlaybackMechanics>(
        &self,
        mechanics: &M,
        mut emit: impl FnMut(PlaybackStatus),
    ) -> Result<(), String> {
        let _cleanup = self.cleanup_gate.lock();
        let mut pending = self.inner.lock().pending_releases.clone();
        if pending.is_empty() {
            return Ok(());
        }

        let release_result = release_pending_steps(mechanics, &mut pending);
        let mut inner = self.inner.lock();
        inner.pending_releases = pending;
        if inner.pending_releases.is_empty() {
            inner.status = PlaybackStatus {
                state: PlaybackState::Idle,
                macro_id: None,
            };
            let status = inner.status.clone();
            emit(status);
        } else {
            inner.status.state = PlaybackState::Stopping;
        }
        release_result
    }

    fn try_transition_with_emitter(
        &self,
        update: impl FnOnce(&mut PlaybackInner) -> Result<PlaybackStatus, String>,
        mut emit: impl FnMut(PlaybackStatus),
    ) -> Result<PlaybackStatus, String> {
        // Keep state changes and their UI event emission under the same lock.
        // Otherwise a racing finish can emit Idle before an older transition
        // emits, leaving the frontend stuck on stale playback state.
        let mut inner = self.inner.lock();
        let status = update(&mut inner)?;
        emit(status.clone());
        Ok(status)
    }

    fn transition_with_emitter(
        &self,
        update: impl FnOnce(&mut PlaybackInner) -> PlaybackStatus,
        mut emit: impl FnMut(PlaybackStatus),
    ) -> PlaybackStatus {
        // See try_transition_with_emitter for why emission stays lock-ordered.
        let mut inner = self.inner.lock();
        let status = update(&mut inner);
        emit(status.clone());
        status
    }
}

#[cfg(feature = "native-test-harness")]
fn run_profile(
    profile: MacroProfile,
    cancel: PlaybackCancel,
    paused: Arc<AtomicBool>,
) -> PlaybackExecution {
    let target = profile.target.clone();
    run_profile_with_mechanics_detailed(
        profile,
        cancel,
        paused,
        &PlatformPlaybackMechanics,
        move |step| platform::before_play_step(&target, step),
    )
}

#[cfg(feature = "native-test-harness")]
fn run_profile_with_input_guard(
    profile: MacroProfile,
    cancel: Arc<AtomicBool>,
    paused: Arc<AtomicBool>,
    before_input: impl FnMut(&InputStep) -> Result<(), String>,
) -> Result<(), String> {
    run_profile_with_cancelable_input_guard(
        profile,
        PlaybackCancel::from_flag(cancel),
        paused,
        before_input,
    )
}

#[cfg_attr(not(feature = "native-test-harness"), allow(dead_code))]
fn run_profile_with_cancelable_input_guard(
    profile: MacroProfile,
    cancel: PlaybackCancel,
    paused: Arc<AtomicBool>,
    before_input: impl FnMut(&InputStep) -> Result<(), String>,
) -> Result<(), String> {
    run_profile_with_mechanics(
        profile,
        cancel,
        paused,
        &PlatformPlaybackMechanics,
        before_input,
    )
}

struct PlaybackExecution {
    result: Result<(), String>,
    pending_releases: Vec<InputStep>,
}

trait PlaybackMechanics {
    fn has_visual_condition(&self, _: &InputStep) -> bool {
        false
    }
    /// Whether pausing ends the run while this step's condition is checked,
    /// because what was seen on the screen may no longer be there.
    fn condition_goes_stale(&self, step: &InputStep) -> bool {
        self.has_visual_condition(step)
    }
    fn visual_outcome(
        &self,
        _step: &InputStep,
        _held: bool,
        _variables: &mut Variables,
        _cancelled: &dyn Fn() -> bool,
    ) -> Result<crate::condition_action::Decision, String> {
        Ok(crate::visual::Outcome::Continue {}.into())
    }
    /// Which window has the keyboard. A run waits while it is this app.
    fn front(&self, _target: &crate::model::TargetSpec) -> Front {
        Front::Target
    }
    /// What the run is doing, for the user to see.
    fn watch(&self) -> Option<&RunWatch> {
        None
    }
    fn show_waiting(&self, _waiting: bool) {}
    fn focus(&self, target: &crate::model::TargetSpec) -> Result<(), String>;
    fn dispatch(
        &self,
        target: &crate::model::TargetSpec,
        step: &InputStep,
        is_cancelled: &dyn Fn() -> bool,
    ) -> Result<bool, DispatchError>;
    fn release(&self, step: &InputStep) -> Result<(), String>;
    fn pointer_position(&self) -> Result<(i32, i32), String> {
        platform::pointer_position()
    }
    /// Whether the pointer is not yet in the chosen window. Without a chosen
    /// window: whether it is still on this app or on a way to switch apps.
    fn pointer_on_the_way(&self, target: &crate::model::TargetSpec) -> bool {
        platform::pointer_on_the_way(target)
    }
    /// The nearest point that is on a screen.
    fn on_screen(&self, point: (i32, i32)) -> (i32, i32) {
        platform::nearest_screen_point(point)
    }
    /// Dispatches a step whose position came from `pointer_position`. `pointer`
    /// gets the position that the pointer had at dispatch.
    fn dispatch_at_pointer(
        &self,
        target: &crate::model::TargetSpec,
        step: &InputStep,
        pointer: &mut AtPointer,
        is_cancelled: &dyn Fn() -> bool,
    ) -> Result<bool, DispatchError> {
        platform::play_step_at_pointer(target, step, pointer, is_cancelled)
    }
}

struct PlatformPlaybackMechanics;

/// The mechanics of a run that the user started, with its conditions.
struct VisualPlaybackMechanics {
    visual: crate::visual::VisualExecution,
    watch: RunWatch,
    show_waiting: Box<dyn Fn(bool)>,
}
impl PlaybackMechanics for VisualPlaybackMechanics {
    fn has_visual_condition(&self, step: &InputStep) -> bool {
        self.visual.plan.rule_before(step.id()).is_some()
    }
    fn condition_goes_stale(&self, step: &InputStep) -> bool {
        self.visual
            .plan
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
        self.visual.outcome(step.id(), held, variables, cancelled)
    }
    fn front(&self, target: &crate::model::TargetSpec) -> Front {
        platform::front_window(target)
    }
    fn watch(&self) -> Option<&RunWatch> {
        Some(&self.watch)
    }
    fn show_waiting(&self, waiting: bool) {
        (self.show_waiting)(waiting);
    }
    fn focus(&self, target: &crate::model::TargetSpec) -> Result<(), String> {
        PlatformPlaybackMechanics.focus(target)
    }
    fn dispatch(
        &self,
        target: &crate::model::TargetSpec,
        step: &InputStep,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<bool, DispatchError> {
        PlatformPlaybackMechanics.dispatch(target, step, cancelled)
    }
    fn release(&self, step: &InputStep) -> Result<(), String> {
        PlatformPlaybackMechanics.release(step)
    }
}

impl PlaybackMechanics for PlatformPlaybackMechanics {
    fn focus(&self, target: &crate::model::TargetSpec) -> Result<(), String> {
        platform::focus_target(target)
    }

    fn dispatch(
        &self,
        target: &crate::model::TargetSpec,
        step: &InputStep,
        is_cancelled: &dyn Fn() -> bool,
    ) -> Result<bool, DispatchError> {
        platform::play_step(target, step, is_cancelled)
    }

    fn release(&self, step: &InputStep) -> Result<(), String> {
        platform::release_step(step)
    }
}

fn run_profile_with_mechanics<M: PlaybackMechanics>(
    profile: MacroProfile,
    cancel: PlaybackCancel,
    paused: Arc<AtomicBool>,
    mechanics: &M,
    before_input: impl FnMut(&InputStep) -> Result<(), String>,
) -> Result<(), String> {
    run_profile_with_mechanics_detailed(profile, cancel, paused, mechanics, before_input).result
}

fn run_profile_with_mechanics_detailed<M: PlaybackMechanics>(
    profile: MacroProfile,
    cancel: PlaybackCancel,
    paused: Arc<AtomicBool>,
    mechanics: &M,
    mut before_input: impl FnMut(&InputStep) -> Result<(), String>,
) -> PlaybackExecution {
    let mut held_inputs = Vec::new();
    let result = run_profile_inner(
        profile,
        cancel,
        paused,
        mechanics,
        &mut held_inputs,
        &mut before_input,
    );
    let release_result = release_held_inputs(mechanics, &mut held_inputs);

    let result = match (result, release_result) {
        (Ok(()), Ok(())) => Ok(()),
        (Err(error), Ok(())) => Err(error),
        (Ok(()), Err(release_error)) => Err(release_error),
        (Err(error), Err(release_error)) => Err(format!("{error}; {release_error}")),
    };
    let pending_releases = held_inputs.iter().map(HeldInput::release_step).collect();
    PlaybackExecution {
        result,
        pending_releases,
    }
}

fn run_profile_inner<M: PlaybackMechanics>(
    profile: MacroProfile,
    cancel: PlaybackCancel,
    paused: Arc<AtomicBool>,
    mechanics: &M,
    held_inputs: &mut Vec<HeldInput>,
    before_input: &mut impl FnMut(&InputStep) -> Result<(), String>,
) -> Result<(), String> {
    let was_in_front = !matches!(profile.target, crate::model::TargetSpec::Window { .. })
        || mechanics.front(&profile.target) == Front::Target;
    if !cancel.run_if_not_cancelled(|| mechanics.focus(&profile.target))? {
        return Ok(());
    }

    let watch = mechanics.watch();
    if let Some(watch) = watch.filter(|_| profile.playback.initial_delay_ms > 0) {
        watch.starts_in(Duration::from_millis(profile.playback.initial_delay_ms));
    }
    let mut initial_delay_clock = ActiveClock::new(paused.load(Ordering::SeqCst));
    let start_delay_ms = if was_in_front {
        profile.playback.initial_delay_ms
    } else {
        let settle_ms = SETTLE_TIME.as_millis() as u64;
        profile.playback.initial_delay_ms.max(settle_ms)
    };
    if !wait_with_controls(
        start_delay_ms,
        cancel.flag(),
        &paused,
        &mut initial_delay_clock,
        None,
    ) {
        return Ok(());
    }

    if let Some(watch) = watch {
        watch.started();
    }

    let duration_limit = profile
        .playback
        .duration_ms
        .filter(|duration_ms| *duration_ms > 0)
        .map(Duration::from_millis);
    let mut clock = ActiveClock::new(paused.load(Ordering::SeqCst));
    let max_repeats = repeat_limit(&profile.playback);
    let mut variation = RunVariation::new(&profile.playback, random_up_to);
    let enabled_steps: Vec<_> = profile
        .steps
        .iter()
        .filter(|step| step.is_enabled())
        .collect();
    let loops = loops::enabled(&profile.steps)?;
    // Variables carry over between repeats and start empty on every run.
    let mut variables = Variables::default();
    let has_condition = |step: &InputStep| mechanics.has_visual_condition(step);
    let step_time = |step: &InputStep| match step {
        InputStep::Wait { duration_ms, .. } => *duration_ms,
        InputStep::TypeText {
            text,
            char_delay_ms,
            ..
        } => char_delay_ms
            .unwrap_or(DEFAULT_CHAR_DELAY_MS)
            .saturating_mul(text.chars().count() as u64)
            .saturating_add(planned_step_delay(&profile.playback, step)),
        _ => planned_step_delay(&profile.playback, step),
    };

    // A press that moves to a matched place, or is skipped, takes the rest of its
    // click with it. Otherwise the release would go to the recorded position.
    let mut click: Option<ActiveClick> = None;

    let mut finished_runs = 0;
    let mut starting = true;
    loop {
        if cancel.is_cancelled() || duration_expired(&mut clock, &paused, duration_limit) {
            break;
        }

        // Only a press that is still held continues into the next run.
        click = click.filter(|click| click.end.is_none());
        variation.begin_run();
        let mut active_loops = ActiveLoops::default();
        let mut cursor = 0;
        'steps: while cursor < enabled_steps.len() {
            let step = enabled_steps[cursor];
            active_loops.arrive(cursor);
            if cancel.is_cancelled() || duration_expired(&mut clock, &paused, duration_limit) {
                break;
            }

            click = click.filter(|click| click.end.is_none_or(|end| cursor <= end));
            let skipped =
                matches!(click, Some(ActiveClick { place: None, .. })) && step.position().is_some();
            // The second press of a moved double-click is compared with the first
            // one where that went, so that no random wait comes between them.
            let at_click = click
                .and_then(|click| click.place)
                .and_then(|place| step.at_position(place));

            variation.begin_step(step);
            let planned_delay_ms = planned_step_delay(&profile.playback, step);
            let delay_ms = planned_delay_ms.saturating_add(variation.extra_delay(
                at_click.as_ref().unwrap_or(step),
                planned_delay_ms,
                clock.tick(paused.load(Ordering::SeqCst)),
                skipped || !held_inputs.is_empty(),
            ));
            let holds = !held_inputs.is_empty();
            if !wait_in_run(
                mechanics,
                &profile.target,
                holds,
                delay_ms,
                &cancel,
                &paused,
                &mut clock,
                duration_limit,
            )? {
                return Ok(());
            }

            if skipped {
                cursor += 1;
                continue;
            }

            // A held key or button cannot wait, so then the input itself is refused.
            let may_wait = held_inputs.is_empty();
            let arrived = |kind| {
                if let Some(watch) = watch {
                    let passes = active_loops
                        .passes()
                        .map(|(pass, count)| LoopPass { pass, count })
                        .collect();
                    watch.arrived(kind, step.id(), passes);
                }
            };
            let (step_cancel, decision) = loop {
                if may_wait
                    && !wait_while_in_app(
                        mechanics,
                        &profile,
                        &mut starting,
                        &cancel,
                        &paused,
                        &mut clock,
                    )?
                {
                    return Ok(());
                }
                if has_condition(step) {
                    arrived(RunEventKind::Check);
                }
                let step_cancel = if mechanics.condition_goes_stale(step) {
                    cancel.with_visual_pause(paused.clone())
                } else {
                    cancel.clone()
                };
                // A pause ends the check, so active time runs like the wall clock.
                let deadline = clock.deadline(paused.load(Ordering::SeqCst), duration_limit);
                // Only an error that the time limit caused is an ordinary end.
                let out_of_time = std::cell::Cell::new(false);
                let decision = mechanics.visual_outcome(
                    step,
                    !held_inputs.is_empty(),
                    &mut variables,
                    &|| {
                        if deadline.is_some_and(|end| Instant::now() >= end) {
                            out_of_time.set(true);
                        }
                        step_cancel.is_cancelled() || out_of_time.get()
                    },
                );
                // Stopping during a capture is not a capture failure.
                if cancel.is_cancelled() {
                    return Ok(());
                }
                // The user came to look at this app during the check, perhaps to
                // pause. Nothing was sent, so the check is made again afterwards.
                if may_wait
                    && (decision.is_err() || step_cancel.is_cancelled())
                    && user_came_to_app(mechanics, &profile.target)
                    && !duration_expired(&mut clock, &paused, duration_limit)
                {
                    continue;
                }
                if decision.is_err() && !step_cancel.is_cancelled() && out_of_time.get() {
                    return Ok(());
                }
                break (step_cancel, decision);
            };
            let decision = decision.map_err(|error| {
                if step_cancel.is_cancelled() {
                    "playback stopped because it was paused while a visual condition was being checked; run the macro again".to_string()
                } else {
                    error
                }
            })?;
            if step_cancel.is_cancelled() {
                return Ok(());
            }
            match decision.outcome {
                crate::visual::Outcome::Continue {} => {}
                crate::visual::Outcome::Stop {} => {
                    if let Some(watch) = watch {
                        watch.stopped_by_check();
                    }
                    return Ok(());
                }
                crate::visual::Outcome::Skip {} | crate::visual::Outcome::SkipClick {} => {
                    if decision.skip_whole_click {
                        let end = click_end(&enabled_steps, cursor, &has_condition, &step_time);
                        if end.is_some() {
                            click = Some(ActiveClick {
                                press: cursor,
                                place: None,
                                end,
                            });
                        }
                    }
                    // Skipping a loop start skips its loop, and skipping a loop
                    // end does not go back.
                    cursor = loops
                        .iter()
                        .find(|item| item.start == cursor)
                        .map_or(cursor, |item| item.end)
                        + 1;
                    continue;
                }
                crate::visual::Outcome::ExitLoop {} => {
                    cursor = active_loops
                        .innermost_end()
                        .ok_or("a condition outside a loop cannot leave a loop")?
                        + 1;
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
            if !wait_with_control_probe(
                0,
                &|| step_cancel.is_cancelled(),
                &paused,
                &mut clock,
                duration_limit,
            ) || cancel.is_cancelled()
            {
                return Ok(());
            }

            arrived(RunEventKind::Step);
            if let InputStep::Wait { duration_ms, .. } = step {
                if !wait_in_run(
                    mechanics,
                    &profile.target,
                    !held_inputs.is_empty(),
                    *duration_ms,
                    &cancel,
                    &paused,
                    &mut clock,
                    duration_limit,
                )? {
                    return Ok(());
                }
            } else if let InputStep::SetVariable { name, change, .. } = step {
                variables.change(name, change)?;
            } else if let InputStep::LoopStart { .. } = step {
                if let Some(item) = loops.iter().find(|item| item.start == cursor) {
                    active_loops.enter(*item);
                }
            } else if let InputStep::LoopEnd { .. } = step {
                if let Some(first) = active_loops.next_pass(cursor) {
                    if !wait_in_run(
                        mechanics,
                        &profile.target,
                        !held_inputs.is_empty(),
                        PASS_PAUSE_MS,
                        &cancel,
                        &paused,
                        &mut clock,
                        duration_limit,
                    )? {
                        return Ok(());
                    }
                    // A skipped press is decided again in the next pass. A moved
                    // one that is still held keeps its place until its release.
                    // For a press inside the loop, that can now be an earlier step.
                    click = click
                        .filter(|click| {
                            click.place.is_some()
                                && held_inputs
                                    .iter()
                                    .any(|input| matches!(input, HeldInput::Mouse { .. }))
                        })
                        .map(|click| ActiveClick {
                            end: click.end.filter(|_| click.press < first),
                            ..click
                        });
                    // As in a new run, clicks in this pass get their own random settings.
                    variation.begin_run();
                    cursor = first;
                    continue;
                }
            } else {
                if decision.position.is_some() && !step.can_move_to_match() {
                    return Err("this action cannot use the matched place".into());
                }
                let position = decision.position.or(click.and_then(|click| click.place));
                let moved = position.and_then(|position| step.at_position(position));
                let step = moved.as_ref().unwrap_or(step);
                // A pause only ends the run before the first input that follows
                // a visual condition. Later inputs of the step wait for resume.
                let mut input_cancel = &step_cancel;
                for inputs in presses(step, held_inputs) {
                    for input in &inputs {
                        let mut pointer;
                        let dispatched = loop {
                            if held_inputs.is_empty()
                                && mechanics.front(&profile.target) == Front::ThisApp
                            {
                                if !wait_while_in_app(
                                    mechanics,
                                    &profile,
                                    &mut starting,
                                    &cancel,
                                    &paused,
                                    &mut clock,
                                )? {
                                    return Ok(());
                                }
                                // What a condition saw may be gone by now.
                                if input_cancel.visual_pause.is_some() {
                                    continue 'steps;
                                }
                            }
                            // Read after any wait, because the pointer was in this app.
                            let now = clock.tick(paused.load(Ordering::SeqCst));
                            let placed =
                                variation.place(input, now, || mechanics.pointer_position())?;
                            pointer = variation.at_pointer();
                            let dispatched = dispatch_input_step_if_not_cancelled(
                                input_cancel,
                                &profile.target,
                                placed.as_ref().unwrap_or(input),
                                pointer.as_mut(),
                                mechanics,
                                held_inputs,
                                before_input,
                            );
                            // Nothing was sent if nothing has to be let go.
                            let try_again = dispatched.is_err()
                                && held_inputs.is_empty()
                                && user_came_to_app(mechanics, &profile.target);
                            if !try_again {
                                break dispatched;
                            }
                        }
                        .map_err(|error| match position.filter(|_| moved.is_some()) {
                            Some((x, y)) => format!(
                                "{error} This action used the matched place at {x}, {y}, not its recorded position."
                            ),
                            None => error,
                        })?;
                        if !dispatched {
                            return Ok(());
                        }
                        if let Some(pointer) = pointer {
                            variation.dispatched(pointer, mechanics.pointer_position()?, |point| {
                                mechanics.on_screen(point)
                            });
                        }
                        input_cancel = &cancel;
                    }
                    // The wait also follows the last character, because the next
                    // step could replace it.
                    if let InputStep::TypeText { char_delay_ms, .. } = step {
                        if !wait_in_run(
                            mechanics,
                            &profile.target,
                            !held_inputs.is_empty(),
                            char_delay_ms.unwrap_or(DEFAULT_CHAR_DELAY_MS),
                            &cancel,
                            &paused,
                            &mut clock,
                            duration_limit,
                        )? {
                            return Ok(());
                        }
                    }
                }
                if decision.position.is_some() && matches!(step, InputStep::MouseDown { .. }) {
                    click = Some(ActiveClick {
                        press: cursor,
                        place: decision.position,
                        end: click_end(&enabled_steps, cursor, &has_condition, &step_time),
                    });
                } else if click.is_some_and(|click| click.end.is_none())
                    && !held_inputs
                        .iter()
                        .any(|input| matches!(input, HeldInput::Mouse { .. }))
                {
                    click = None;
                }
            }
            cursor += 1;
        }

        if let Some(watch) = watch {
            watch.completed_run();
        }
        if let Some(max_repeats) = max_repeats {
            finished_runs += 1;
            if finished_runs >= max_repeats {
                break;
            }
        }
        if profile.playback.repeat_delay_ms > 0
            && !wait_in_run(
                mechanics,
                &profile.target,
                !held_inputs.is_empty(),
                profile.playback.repeat_delay_ms,
                &cancel,
                &paused,
                &mut clock,
                duration_limit,
            )?
        {
            return Ok(());
        }
    }

    Ok(())
}

/// Whether a refusal has a harmless cause: the user opened this app. Windows
/// names no foreground window for a moment while it changes to another one.
fn user_came_to_app<M: PlaybackMechanics>(
    mechanics: &M,
    target: &crate::model::TargetSpec,
) -> bool {
    for _ in 0..20 {
        match mechanics.front(target) {
            Front::ThisApp => return true,
            Front::Target => return false,
            Front::Elsewhere => thread::sleep(Duration::from_millis(10)),
        }
    }
    false
}

/// Windows can name another window for a moment while it changes the foreground
/// one, so a held input is let go only after this time.
const LEFT_TIME: Duration = Duration::from_millis(200);

/// A wait between the inputs of a run. A key or button that is down keeps acting
/// on whatever the user does next, so it cannot stay down when they leave: then
/// this is an error, and the run ends and lets go of everything.
#[allow(clippy::too_many_arguments)]
fn wait_in_run<M: PlaybackMechanics>(
    mechanics: &M,
    target: &crate::model::TargetSpec,
    holds_input: bool,
    ms: u64,
    cancel: &PlaybackCancel,
    paused: &AtomicBool,
    clock: &mut ActiveClock,
    duration_limit: Option<Duration>,
) -> Result<bool, String> {
    if !holds_input {
        return Ok(wait_with_controls(
            ms,
            cancel.flag(),
            paused,
            clock,
            duration_limit,
        ));
    }
    let has_window = matches!(target, crate::model::TargetSpec::Window { .. });
    let left_at = std::cell::Cell::new(None);
    let problem = std::cell::Cell::new(None);
    let left = || {
        match mechanics.front(target) {
            Front::ThisApp => problem.set(Some(
                "you opened this app while the macro held a key or button down",
            )),
            Front::Elsewhere if has_window => {
                let since = left_at.get().unwrap_or_else(Instant::now);
                left_at.set(Some(since));
                if since.elapsed() >= LEFT_TIME {
                    problem.set(Some(
                        "the chosen window is no longer in front, and the macro held a key or button down",
                    ));
                }
            }
            _ => left_at.set(None),
        }
        problem.get().is_some()
    };
    let finished = wait_with_control_probe(
        ms,
        &|| cancel.is_cancelled() || left(),
        paused,
        clock,
        duration_limit,
    );
    match problem.get() {
        Some(problem) if !cancel.is_cancelled() => Err(problem.into()),
        _ => Ok(finished),
    }
}

/// How long a window has to be in front before it gets input. A window that has
/// just come to the front can get the first character wrong, and without a chosen
/// window the user may only be passing through it.
const SETTLE_TIME: Duration = Duration::from_millis(300);

/// Waits while a window of this app is in front, so that the user can look
/// around during a run. Goes on when the chosen window is back in front, or when
/// the user asks to carry on. Without a chosen window, any other app will do. A run
/// that clicks where the pointer is also waits until the pointer is there.
/// Returns false when the run was cancelled.
fn wait_while_in_app<M: PlaybackMechanics>(
    mechanics: &M,
    profile: &MacroProfile,
    starting: &mut bool,
    cancel: &PlaybackCancel,
    paused: &AtomicBool,
    clock: &mut ActiveClock,
) -> Result<bool, String> {
    let target = &profile.target;
    let has_window = matches!(target, crate::model::TargetSpec::Window { .. });
    // A click where the pointer is would land on the button that the user has just
    // used to start the run, or to switch apps.
    let clicks_at_pointer = profile.playback.use_current_position
        && profile
            .steps
            .iter()
            .any(|step| step.is_enabled() && step.position().is_some());
    let on_the_way = || clicks_at_pointer && mechanics.pointer_on_the_way(target);
    let front = mechanics.front(target);
    // The chosen window comes to the front at the start, but the pointer stays.
    // Later, a pointer that leaves that window ends the run.
    let starts_elsewhere =
        std::mem::take(starting) && has_window && front == Front::Target && on_the_way();
    if front != Front::ThisApp && !starts_elsewhere {
        // An old request must not take the user away from this app later.
        if let Some(watch) = mechanics.watch() {
            watch.take_carry_on();
        }
        return Ok(true);
    }

    // Like a pause, this does not count as running time.
    clock.tick(true);
    let mut in_front_since = None;
    let goes_on = loop {
        if cancel.is_cancelled() {
            break false;
        }
        if !paused.load(Ordering::SeqCst) {
            if mechanics.front(target) == Front::Target && !on_the_way() {
                let since = *in_front_since.get_or_insert_with(Instant::now);
                if since.elapsed() >= SETTLE_TIME {
                    break true;
                }
            } else {
                in_front_since = None;
            }
            if has_window
                && mechanics.watch().is_some_and(RunWatch::take_carry_on)
                && !cancel.run_if_not_cancelled(|| mechanics.focus(target))?
            {
                break false;
            }
            mechanics.show_waiting(true);
        } else {
            in_front_since = None;
        }
        thread::sleep(Duration::from_millis(15));
    };
    clock.tick(paused.load(Ordering::SeqCst));
    if goes_on {
        mechanics.show_waiting(false);
    }
    Ok(goes_on)
}

/// The click that a condition moved or skipped.
#[derive(Clone, Copy)]
struct ActiveClick {
    /// Index of the press that begins it.
    press: usize,
    /// None when the click is skipped.
    place: Option<(i32, i32)>,
    /// Index of its last step. None while no later step of this run releases it.
    end: Option<usize>,
}

/// Splits a step into the single inputs that the backend accepts, so that each
/// one gets its own target check, stop check and held-input tracking. Playback
/// can pause between two groups, but not inside one.
fn presses<'a>(
    step: &'a InputStep,
    held_inputs: &[HeldInput],
) -> Box<dyn Iterator<Item = Vec<InputStep>> + 'a> {
    match step {
        InputStep::TypeText { text, .. } => Box::new(
            text.chars()
                .map(move |character| character_inputs(step, character)),
        ),
        InputStep::Click { .. } => Box::new(std::iter::once(click_inputs(step))),
        InputStep::KeyPress { .. } => {
            Box::new(std::iter::once(key_press_inputs(step, held_inputs)))
        }
        _ => Box::new(std::iter::once(vec![step.clone()])),
    }
}

fn key_input(step_id: &str, key: KeyCodes, label: &str, down: bool) -> InputStep {
    let (id, enabled, delay_ms) = (step_id.to_string(), true, 0);
    let KeyCodes {
        vk,
        scan_code,
        extended,
    } = key;
    let label = label.to_string();
    if down {
        InputStep::KeyDown {
            id,
            enabled,
            delay_ms,
            vk,
            scan_code,
            extended,
            label,
        }
    } else {
        InputStep::KeyUp {
            id,
            enabled,
            delay_ms,
            vk,
            scan_code,
            extended,
            label,
        }
    }
}

/// The inputs that type one character of a text step. Line breaks and tabs are
/// keys, because apps do not expect them as characters.
fn character_inputs(step: &InputStep, character: char) -> Vec<InputStep> {
    let (vk, scan_code, label) = match character {
        '\n' => (0x0D, 0x1C, "Enter"),
        '\t' => (0x09, 0x0F, "Tab"),
        _ => {
            return vec![InputStep::TypeText {
                id: step.id().to_string(),
                enabled: true,
                delay_ms: 0,
                text: character.to_string(),
                char_delay_ms: None,
            }]
        }
    };
    let key = KeyCodes {
        vk,
        scan_code,
        extended: false,
    };
    [true, false]
        .map(|down| key_input(step.id(), key, label, down))
        .into()
}

fn click_inputs(step: &InputStep) -> Vec<InputStep> {
    let InputStep::Click {
        id,
        button,
        clicks,
        x,
        y,
        ..
    } = step
    else {
        return Vec::new();
    };
    (0..*clicks)
        .flat_map(|_| {
            [
                InputStep::MouseDown {
                    id: id.clone(),
                    enabled: true,
                    delay_ms: 0,
                    button: *button,
                    x: *x,
                    y: *y,
                },
                InputStep::MouseUp {
                    id: id.clone(),
                    enabled: true,
                    delay_ms: 0,
                    button: *button,
                    x: *x,
                    y: *y,
                },
            ]
        })
        .collect()
}

/// A modifier that an earlier step already holds is used as it is, and stays
/// held for the steps that follow.
fn key_press_inputs(step: &InputStep, held_inputs: &[HeldInput]) -> Vec<InputStep> {
    let InputStep::KeyPress {
        id,
        vk,
        scan_code,
        extended,
        label,
        modifiers,
        ..
    } = step
    else {
        return Vec::new();
    };
    let is_held = |modifier: &KeyModifier| {
        held_inputs.iter().any(|input| {
            matches!(
                input,
                HeldInput::Key { vk, scan_code, extended, .. }
                    if modifier.is_key(KeyCodes {
                        vk: *vk,
                        scan_code: *scan_code,
                        extended: *extended,
                    })
            )
        })
    };
    let mut keys: Vec<_> = modifiers
        .iter()
        .filter(|modifier| !is_held(modifier))
        .map(|modifier| (modifier.codes(), modifier.label()))
        .collect();
    keys.push((
        KeyCodes {
            vk: *vk,
            scan_code: *scan_code,
            extended: *extended,
        },
        label.as_str(),
    ));
    let downs = keys
        .iter()
        .map(|(key, label)| key_input(id, *key, label, true));
    let ups = keys
        .iter()
        .rev()
        .map(|(key, label)| key_input(id, *key, label, false));
    downs.chain(ups).collect()
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum HeldInput {
    Key {
        vk: u16,
        scan_code: u16,
        extended: bool,
        label: String,
    },
    Mouse {
        button: MouseButton,
        x: i32,
        y: i32,
    },
    /// A typed character whose release Windows did not accept.
    Character(String),
}

impl HeldInput {
    fn release_step(&self) -> InputStep {
        match self {
            Self::Key {
                vk,
                scan_code,
                extended,
                label,
            } => InputStep::KeyUp {
                id: new_step_id(),
                enabled: true,
                delay_ms: 0,
                vk: *vk,
                scan_code: *scan_code,
                extended: *extended,
                label: label.clone(),
            },
            Self::Mouse { button, x, y } => InputStep::MouseUp {
                id: new_step_id(),
                enabled: true,
                delay_ms: 0,
                button: *button,
                x: *x,
                y: *y,
            },
            Self::Character(text) => InputStep::TypeText {
                id: new_step_id(),
                enabled: true,
                delay_ms: 0,
                text: text.clone(),
                char_delay_ms: None,
            },
        }
    }
}

fn play_step_with_tracking<M: PlaybackMechanics>(
    target: &crate::model::TargetSpec,
    step: &InputStep,
    pointer: Option<&mut AtPointer>,
    mechanics: &M,
    held_inputs: &mut Vec<HeldInput>,
    cancel: &PlaybackCancel,
) -> Result<bool, String> {
    let is_cancelled = || cancel.is_cancelled();
    let dispatched = match pointer {
        Some(pointer) => mechanics.dispatch_at_pointer(target, step, pointer, &is_cancelled),
        None => mechanics.dispatch(target, step, &is_cancelled),
    };
    match dispatched {
        Ok(true) => {
            remember_or_forget_held_input(held_inputs, step);
            Ok(true)
        }
        Ok(false) => Ok(false),
        Err(error) => {
            if error.may_require_release() {
                reserve_potential_held_input(held_inputs, step);
            }
            Err(error.into_message())
        }
    }
}

fn dispatch_input_step_if_not_cancelled<M: PlaybackMechanics>(
    cancel: &PlaybackCancel,
    target: &crate::model::TargetSpec,
    step: &InputStep,
    pointer: Option<&mut AtPointer>,
    mechanics: &M,
    held_inputs: &mut Vec<HeldInput>,
    before_input: &mut impl FnMut(&InputStep) -> Result<(), String>,
) -> Result<bool, String> {
    let _gate = cancel.dispatch_gate.lock();
    if cancel.is_cancelled() {
        return Ok(false);
    }

    if step_releases_held_input(held_inputs, step) {
        if let Err(error) = before_input(step) {
            return release_held_step_after_guard_failure(mechanics, step, held_inputs, error)
                .map(|_| false);
        }
    } else {
        before_input(step)?;
    }

    if cancel.is_cancelled() {
        return Ok(false);
    }

    play_step_with_tracking(target, step, pointer, mechanics, held_inputs, cancel)
}

fn release_held_step_after_guard_failure<M: PlaybackMechanics>(
    mechanics: &M,
    step: &InputStep,
    held_inputs: &mut Vec<HeldInput>,
    guard_error: String,
) -> Result<(), String> {
    match release_step_with_tracking(mechanics, step, held_inputs) {
        Ok(()) => Err(guard_error),
        Err(release_error) => Err(format!(
            "{guard_error}; also failed to release held input after guard failure: {release_error}"
        )),
    }
}

fn release_step_with_tracking<M: PlaybackMechanics>(
    mechanics: &M,
    step: &InputStep,
    held_inputs: &mut Vec<HeldInput>,
) -> Result<(), String> {
    mechanics.release(step)?;
    remember_or_forget_held_input(held_inputs, step);
    Ok(())
}

fn reserve_potential_held_input(held_inputs: &mut Vec<HeldInput>, step: &InputStep) -> bool {
    let before = held_inputs.len();
    if let InputStep::TypeText { text, .. } = step {
        held_inputs.push(HeldInput::Character(text.clone()));
    } else if matches!(
        step,
        InputStep::KeyDown { .. } | InputStep::MouseDown { .. }
    ) {
        remember_or_forget_held_input(held_inputs, step);
    }
    held_inputs.len() != before
}

fn remember_or_forget_held_input(held_inputs: &mut Vec<HeldInput>, step: &InputStep) {
    match step {
        InputStep::KeyDown {
            vk,
            scan_code,
            extended,
            label,
            ..
        } => {
            let held = HeldInput::Key {
                vk: *vk,
                scan_code: *scan_code,
                extended: *extended,
                label: label.clone(),
            };
            if !held_inputs.contains(&held) {
                held_inputs.push(held);
            }
        }
        InputStep::KeyUp {
            vk,
            scan_code,
            extended,
            ..
        } => {
            remove_held_input(held_inputs, |input| {
                matches!(
                    input,
                    HeldInput::Key {
                        vk: held_vk,
                        scan_code: held_scan_code,
                        extended: held_extended,
                        ..
                    } if held_vk == vk && held_scan_code == scan_code && held_extended == extended
                )
            });
        }
        InputStep::MouseDown { button, x, y, .. } => {
            let held = HeldInput::Mouse {
                button: *button,
                x: *x,
                y: *y,
            };
            if !held_inputs.iter().any(|input| {
                matches!(
                    input,
                    HeldInput::Mouse {
                        button: held_button,
                        ..
                    } if held_button == button
                )
            }) {
                held_inputs.push(held);
            }
        }
        InputStep::MouseUp { button, .. } => {
            remove_held_input(held_inputs, |input| {
                matches!(
                    input,
                    HeldInput::Mouse {
                        button: held_button,
                        ..
                    } if held_button == button
                )
            });
        }
        // A character is pressed and released in one call, and the other steps
        // here reach the backend as separate downs and ups.
        InputStep::MouseMove { .. }
        | InputStep::Wheel { .. }
        | InputStep::Wait { .. }
        | InputStep::TypeText { .. }
        | InputStep::Click { .. }
        | InputStep::KeyPress { .. }
        | InputStep::LoopStart { .. }
        | InputStep::LoopEnd { .. }
        | InputStep::SetVariable { .. } => {}
    }
}

fn step_releases_held_input(held_inputs: &[HeldInput], step: &InputStep) -> bool {
    match step {
        InputStep::KeyUp {
            vk,
            scan_code,
            extended,
            ..
        } => held_inputs.iter().any(|input| {
            matches!(
                input,
                HeldInput::Key {
                    vk: held_vk,
                    scan_code: held_scan_code,
                    extended: held_extended,
                    ..
                } if held_vk == vk && held_scan_code == scan_code && held_extended == extended
            )
        }),
        InputStep::MouseUp { button, .. } => held_inputs.iter().any(|input| {
            matches!(
                input,
                HeldInput::Mouse {
                    button: held_button,
                    ..
                } if held_button == button
            )
        }),
        InputStep::KeyDown { .. }
        | InputStep::MouseMove { .. }
        | InputStep::MouseDown { .. }
        | InputStep::Wheel { .. }
        | InputStep::Wait { .. }
        | InputStep::TypeText { .. }
        | InputStep::Click { .. }
        | InputStep::KeyPress { .. }
        | InputStep::LoopStart { .. }
        | InputStep::LoopEnd { .. }
        | InputStep::SetVariable { .. } => false,
    }
}

fn remove_held_input<F>(held_inputs: &mut Vec<HeldInput>, predicate: F)
where
    F: Fn(&HeldInput) -> bool,
{
    if let Some(index) = held_inputs.iter().position(predicate) {
        held_inputs.remove(index);
    }
}

fn release_held_inputs<M: PlaybackMechanics>(
    mechanics: &M,
    held_inputs: &mut Vec<HeldInput>,
) -> Result<(), String> {
    let mut errors = Vec::new();
    let mut failed = Vec::new();

    while let Some(input) = held_inputs.pop() {
        let release_step = input.release_step();
        // Releasing held input is a safety cleanup, not a normal replay action.
        // It must run even if target focus changed after the corresponding down event.
        if let Err(error) = mechanics.release(&release_step) {
            errors.push(error);
            failed.push(input);
        }
    }
    failed.reverse();
    *held_inputs = failed;

    if errors.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "failed to release held input after playback cancellation: {}",
            errors.join("; ")
        ))
    }
}

fn release_pending_steps<M: PlaybackMechanics>(
    mechanics: &M,
    pending: &mut Vec<InputStep>,
) -> Result<(), String> {
    let mut errors = Vec::new();
    let mut failed = Vec::new();
    while let Some(step) = pending.pop() {
        if let Err(error) = mechanics.release(&step) {
            errors.push(error);
            failed.push(step);
        }
    }
    failed.reverse();
    *pending = failed;

    if errors.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "failed to release held input after playback cancellation: {}",
            errors.join("; ")
        ))
    }
}

#[cfg(feature = "native-test-harness")]
pub(crate) fn run_profile_for_native_test(
    profile: MacroProfile,
    cancel: Arc<AtomicBool>,
    paused: Arc<AtomicBool>,
) -> Result<(), String> {
    run_profile(profile, PlaybackCancel::from_flag(cancel), paused).result
}

#[cfg(feature = "native-test-harness")]
pub(crate) fn run_profile_with_input_guard_for_native_test(
    profile: MacroProfile,
    cancel: Arc<AtomicBool>,
    paused: Arc<AtomicBool>,
    before_input: impl FnMut(&InputStep) -> Result<(), String>,
) -> Result<(), String> {
    run_profile_with_input_guard(profile, cancel, paused, before_input)
}

#[cfg(feature = "native-test-harness")]
pub(crate) fn run_profile_with_runtime_stop_during_input_guard_for_native_test(
    profile: MacroProfile,
    paused: Arc<AtomicBool>,
) -> Result<(), String> {
    let cancel = PlaybackCancel::new();
    let stop_cancel = cancel.clone();
    let (requested_tx, requested_rx) = std::sync::mpsc::channel();
    let mut request_completed_early = false;
    let mut stop_join = None;

    let result = run_profile_with_cancelable_input_guard(profile, cancel, paused, |_step| {
        if stop_join.is_some() {
            return Ok(());
        }

        let stop_cancel = stop_cancel.clone();
        let requested_tx = requested_tx.clone();
        stop_join = Some(thread::spawn(move || {
            stop_cancel.request();
            let _ = requested_tx.send(());
        }));

        match requested_rx.recv_timeout(Duration::from_millis(50)) {
            Ok(()) => {
                request_completed_early = true;
                Err("runtime stop completed before the input dispatch gate was released".into())
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => Ok(()),
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                Err("runtime stop thread exited before requesting cancellation".into())
            }
        }
    });

    if !request_completed_early {
        requested_rx
            .recv_timeout(Duration::from_secs(2))
            .map_err(|_| "runtime stop did not complete after input dispatch".to_string())?;
    }

    if let Some(join) = stop_join {
        join.join()
            .map_err(|_| "runtime stop thread panicked".to_string())?;
    }

    result
}

pub(crate) struct ActiveClock {
    last_tick: Instant,
    last_paused: bool,
    active_elapsed: Duration,
}

impl ActiveClock {
    pub(crate) fn new(paused: bool) -> Self {
        Self {
            last_tick: Instant::now(),
            last_paused: paused,
            active_elapsed: Duration::ZERO,
        }
    }

    /// When the active time reaches the limit, if playback is not paused before.
    pub(crate) fn deadline(&mut self, paused: bool, limit: Option<Duration>) -> Option<Instant> {
        let remaining = limit?.saturating_sub(self.tick(paused));
        self.last_tick.checked_add(remaining)
    }

    pub(crate) fn tick(&mut self, paused: bool) -> Duration {
        self.tick_at(Instant::now(), paused)
    }

    fn tick_at(&mut self, now: Instant, paused: bool) -> Duration {
        if !self.last_paused {
            self.active_elapsed += now.saturating_duration_since(self.last_tick);
        }
        self.last_tick = now;
        self.last_paused = paused;
        self.active_elapsed
    }
}

fn wait_with_controls(
    ms: u64,
    cancel: &AtomicBool,
    paused: &AtomicBool,
    clock: &mut ActiveClock,
    duration_limit: Option<Duration>,
) -> bool {
    wait_with_control_probe(
        ms,
        &|| cancel.load(Ordering::SeqCst),
        paused,
        clock,
        duration_limit,
    )
}

pub(crate) fn wait_with_control_probe(
    ms: u64,
    is_cancelled: &dyn Fn() -> bool,
    paused: &AtomicBool,
    clock: &mut ActiveClock,
    duration_limit: Option<Duration>,
) -> bool {
    let wait_started = clock.tick(paused.load(Ordering::SeqCst));
    let requested = Duration::from_millis(ms);

    loop {
        let is_paused = paused.load(Ordering::SeqCst);
        let active_elapsed = clock.tick(is_paused);
        if is_cancelled() || duration_limit.is_some_and(|limit| active_elapsed >= limit) {
            return false;
        }

        if is_paused {
            thread::sleep(Duration::from_millis(15));
            continue;
        }

        let wait_elapsed = active_elapsed.saturating_sub(wait_started);
        if wait_elapsed >= requested {
            return true;
        }

        let remaining = requested.saturating_sub(wait_elapsed);
        thread::sleep(remaining.min(Duration::from_millis(15)));
    }
}

pub(crate) fn duration_expired(
    clock: &mut ActiveClock,
    paused: &AtomicBool,
    duration_limit: Option<Duration>,
) -> bool {
    duration_limit.is_some_and(|limit| clock.tick(paused.load(Ordering::SeqCst)) >= limit)
}

pub(crate) fn planned_step_delay(config: &PlaybackConfig, step: &InputStep) -> u64 {
    if matches!(step, InputStep::Wait { .. }) {
        return 0;
    }

    match config.timing_mode {
        TimingMode::Recorded => step.delay_ms(),
        TimingMode::Fixed if step.is_flow_step() => 0,
        TimingMode::Fixed => config.fixed_step_delay_ms,
    }
}

/// How many times to run, or `None` to run until stopped.
pub(crate) fn repeat_limit(config: &PlaybackConfig) -> Option<u32> {
    (!config.run_until_stopped).then(|| config.repeat_count.unwrap_or(1).max(1))
}

#[cfg(test)]
mod loop_tests;

#[cfg(test)]
mod waiting_tests;

#[cfg(test)]
mod tests {
    use std::sync::{atomic::AtomicUsize, mpsc, Barrier};

    use crate::model::{new_step_id, InputStep, MouseButton};

    use super::*;
    use crate::run_settings::{at_point, follow_pointer};

    struct InjectedPlaybackMechanics {
        calls: Arc<Mutex<Vec<String>>>,
        dispatch_count: AtomicUsize,
        fail_focus: bool,
        fail_dispatch_at: Option<usize>,
        failed_dispatch_may_have_run: bool,
        fail_release_label: Option<String>,
        release_started: Option<Arc<Barrier>>,
        release_continue: Option<Arc<Barrier>>,
        release_blocked: AtomicBool,
    }

    impl InjectedPlaybackMechanics {
        fn failing_on(dispatch: usize) -> Self {
            Self {
                calls: Arc::new(Mutex::new(Vec::new())),
                dispatch_count: AtomicUsize::new(0),
                fail_focus: false,
                fail_dispatch_at: Some(dispatch),
                failed_dispatch_may_have_run: true,
                fail_release_label: None,
                release_started: None,
                release_continue: None,
                release_blocked: AtomicBool::new(false),
            }
        }
    }

    impl PlaybackMechanics for InjectedPlaybackMechanics {
        fn focus(&self, _target: &crate::model::TargetSpec) -> Result<(), String> {
            self.calls.lock().push("focus".into());
            if self.fail_focus {
                return Err("injected target activation refusal".into());
            }
            Ok(())
        }

        fn dispatch(
            &self,
            _target: &crate::model::TargetSpec,
            step: &InputStep,
            _is_cancelled: &dyn Fn() -> bool,
        ) -> Result<bool, DispatchError> {
            let count = self.dispatch_count.fetch_add(1, Ordering::SeqCst) + 1;
            self.calls
                .lock()
                .push(format!("dispatch:{}", input_label(step)));
            if self.fail_dispatch_at == Some(count) {
                if self.failed_dispatch_may_have_run {
                    Err(DispatchError::may_have_dispatched(
                        "injected dispatch failure",
                    ))
                } else {
                    Err(DispatchError::definitely_not_dispatched(
                        "injected dispatch failure",
                    ))
                }
            } else {
                Ok(true)
            }
        }

        fn release(&self, step: &InputStep) -> Result<(), String> {
            let label = input_label(step);
            self.calls.lock().push(format!("release:{label}"));
            if !self.release_blocked.swap(true, Ordering::SeqCst) {
                if let Some(started) = &self.release_started {
                    started.wait();
                }
                if let Some(continue_release) = &self.release_continue {
                    continue_release.wait();
                }
            }
            if self.fail_release_label.as_deref() == Some(label) {
                Err(format!("injected release failure for {label}"))
            } else {
                Ok(())
            }
        }
    }

    fn input_label(step: &InputStep) -> &str {
        match step {
            InputStep::KeyDown { label, .. } | InputStep::KeyUp { label, .. } => label,
            InputStep::TypeText { text, .. } => text,
            _ => "mouse",
        }
    }

    fn key_down(label: &str, vk: u16) -> InputStep {
        InputStep::KeyDown {
            id: new_step_id(),
            enabled: true,
            delay_ms: 0,
            vk,
            scan_code: vk,
            extended: false,
            label: label.into(),
        }
    }

    fn type_text(text: &str, char_delay_ms: Option<u64>) -> InputStep {
        InputStep::TypeText {
            id: "text".into(),
            enabled: true,
            delay_ms: 0,
            text: text.into(),
            char_delay_ms,
        }
    }

    fn key_press(modifiers: Vec<KeyModifier>) -> InputStep {
        InputStep::KeyPress {
            id: "press".into(),
            enabled: true,
            delay_ms: 0,
            vk: 0x43,
            scan_code: 0,
            extended: false,
            label: "C".into(),
            modifiers,
        }
    }

    /// Runs the steps and returns the result, the inputs that passed the
    /// target check, and every call that reached the backend.
    fn run_steps(
        steps: Vec<InputStep>,
        mechanics: InjectedPlaybackMechanics,
        mut before_input: impl FnMut(&InputStep, &Arc<AtomicBool>) -> Result<(), String>,
    ) -> (Result<(), String>, Vec<InputStep>, Vec<String>) {
        let mut profile = MacroProfile::empty("combined steps");
        profile.steps = steps;
        let cancel = Arc::new(AtomicBool::new(false));
        let mut checked = Vec::new();
        let execution = run_profile_with_mechanics_detailed(
            profile,
            PlaybackCancel::from_flag(cancel.clone()),
            Arc::new(AtomicBool::new(false)),
            &mechanics,
            |step| {
                checked.push(step.clone());
                before_input(step, &cancel)
            },
        );
        assert!(execution.pending_releases.is_empty());
        let calls = mechanics.calls.lock().split_off(1);
        (execution.result, checked, calls)
    }

    #[test]
    fn typed_text_checks_the_target_before_each_character_and_presses_enter_and_tab() {
        let (result, checked, calls) = run_steps(
            vec![type_text("é😀\n\t", None)],
            InjectedPlaybackMechanics::failing_on(usize::MAX),
            |_, _| Ok(()),
        );
        result.unwrap();
        assert_eq!(
            calls,
            [
                "dispatch:é",
                "dispatch:😀",
                "dispatch:Enter",
                "dispatch:Enter",
                "dispatch:Tab",
                "dispatch:Tab"
            ]
        );
        assert_eq!(checked.len(), calls.len());
        assert!(matches!(checked[2], InputStep::KeyDown { vk: 0x0D, .. }));
        assert!(matches!(checked[3], InputStep::KeyUp { vk: 0x0D, .. }));
    }

    #[test]
    fn typing_stops_when_the_target_is_lost_or_playback_is_cancelled() {
        let (result, _, calls) = run_steps(
            vec![type_text("abc", None)],
            InjectedPlaybackMechanics::failing_on(usize::MAX),
            |step, _| match step {
                InputStep::TypeText { text, .. } if text == "b" => Err("target lost".into()),
                _ => Ok(()),
            },
        );
        assert_eq!(result.unwrap_err(), "target lost");
        assert_eq!(calls, ["dispatch:a"]);

        let started = Instant::now();
        let (result, _, calls) = run_steps(
            vec![type_text("abc", Some(60_000))],
            InjectedPlaybackMechanics::failing_on(usize::MAX),
            |_, cancel| {
                let cancel = cancel.clone();
                thread::spawn(move || {
                    thread::sleep(Duration::from_millis(30));
                    cancel.store(true, Ordering::SeqCst);
                });
                Ok(())
            },
        );
        result.unwrap();
        assert_eq!(calls, ["dispatch:a"]);
        assert!(started.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn stop_after_limit_and_pause_apply_between_typed_characters() {
        let mut profile = MacroProfile::empty("slow typing");
        profile.steps = vec![type_text("abc", Some(60_000))];
        profile.playback.duration_ms = Some(40);
        let mechanics = InjectedPlaybackMechanics::failing_on(usize::MAX);
        run_profile_with_mechanics(
            profile.clone(),
            PlaybackCancel::new(),
            Arc::new(AtomicBool::new(false)),
            &mechanics,
            |_| Ok(()),
        )
        .unwrap();
        assert_eq!(*mechanics.calls.lock(), ["focus", "dispatch:a"]);

        profile.steps = vec![type_text("ab", None)];
        profile.playback.duration_ms = None;
        let mechanics = InjectedPlaybackMechanics::failing_on(usize::MAX);
        let calls = mechanics.calls.clone();
        let paused = Arc::new(AtomicBool::new(false));
        let mut resume = None;
        run_profile_with_mechanics(
            profile,
            PlaybackCancel::new(),
            paused.clone(),
            &mechanics,
            |_| {
                if resume.is_none() {
                    paused.store(true, Ordering::SeqCst);
                    let (paused, calls) = (paused.clone(), calls.clone());
                    resume = Some(thread::spawn(move || {
                        thread::sleep(Duration::from_millis(60));
                        let while_paused = calls.lock().clone();
                        paused.store(false, Ordering::SeqCst);
                        while_paused
                    }));
                }
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(
            resume.unwrap().join().unwrap(),
            ["focus", "dispatch:a"],
            "nothing is typed while playback is paused"
        );
        assert_eq!(*calls.lock(), ["focus", "dispatch:a", "dispatch:b"]);
    }

    #[test]
    fn every_character_is_followed_by_the_default_wait_when_none_is_set() {
        for (delay, characters_wait) in [(None, true), (Some(0), false)] {
            let started = Instant::now();
            let (result, _, calls) = run_steps(
                vec![type_text("ab", delay)],
                InjectedPlaybackMechanics::failing_on(usize::MAX),
                |_, _| Ok(()),
            );
            result.unwrap();
            assert_eq!(calls, ["dispatch:a", "dispatch:b"]);
            assert_eq!(
                started.elapsed() >= Duration::from_millis(2 * DEFAULT_CHAR_DELAY_MS),
                characters_wait
            );
        }
    }

    #[test]
    fn a_character_that_may_be_down_is_released() {
        let (result, _, calls) = run_steps(
            vec![type_text("ab", None)],
            InjectedPlaybackMechanics::failing_on(1),
            |_, _| Ok(()),
        );
        assert_eq!(result.unwrap_err(), "injected dispatch failure");
        assert_eq!(calls, ["dispatch:a", "release:a"]);
    }

    #[test]
    fn key_press_holds_modifiers_around_the_key_and_releases_in_reverse() {
        let (result, checked, calls) = run_steps(
            vec![key_press(vec![KeyModifier::Ctrl, KeyModifier::Shift])],
            InjectedPlaybackMechanics::failing_on(usize::MAX),
            |_, _| Ok(()),
        );
        result.unwrap();
        let expected = ["Ctrl", "Shift", "C", "C", "Shift", "Ctrl"];
        assert_eq!(calls, expected.map(|label| format!("dispatch:{label}")));
        assert!(checked[..3]
            .iter()
            .all(|step| matches!(step, InputStep::KeyDown { .. })));
        assert!(checked[3..]
            .iter()
            .all(|step| matches!(step, InputStep::KeyUp { .. })));
    }

    #[test]
    fn stopping_or_losing_the_target_inside_a_key_press_releases_what_it_holds() {
        for lose_target in [false, true] {
            let (result, _, calls) = run_steps(
                vec![key_press(vec![KeyModifier::Ctrl, KeyModifier::Shift])],
                InjectedPlaybackMechanics::failing_on(usize::MAX),
                |step, cancel| {
                    if input_label(step) == "C" {
                        if lose_target {
                            return Err("target lost".into());
                        }
                        cancel.store(true, Ordering::SeqCst);
                    }
                    Ok(())
                },
            );
            assert_eq!(result.is_err(), lose_target);
            assert_eq!(
                calls,
                [
                    "dispatch:Ctrl",
                    "dispatch:Shift",
                    "release:Shift",
                    "release:Ctrl"
                ]
            );
        }
    }

    #[test]
    fn key_press_keeps_a_modifier_that_an_earlier_step_holds() {
        let held_ctrl = key_input("held", KeyModifier::Ctrl.codes(), "Held Ctrl", true);
        let (result, _, calls) = run_steps(
            vec![
                held_ctrl,
                key_press(vec![KeyModifier::Ctrl, KeyModifier::Alt]),
            ],
            InjectedPlaybackMechanics::failing_on(usize::MAX),
            |_, _| Ok(()),
        );
        result.unwrap();
        assert_eq!(
            calls,
            [
                "dispatch:Held Ctrl",
                "dispatch:Alt",
                "dispatch:C",
                "dispatch:C",
                "dispatch:Alt",
                "release:Held Ctrl"
            ]
        );
    }

    #[test]
    fn double_click_makes_two_full_clicks_and_a_stop_releases_the_button() {
        let click = InputStep::Click {
            id: "click".into(),
            enabled: true,
            delay_ms: 0,
            button: MouseButton::Right,
            clicks: 2,
            x: 5,
            y: 6,
        };
        let (result, checked, _) = run_steps(
            vec![click.clone()],
            InjectedPlaybackMechanics::failing_on(usize::MAX),
            |_, _| Ok(()),
        );
        result.unwrap();
        assert_eq!(checked.len(), 4);
        for pair in checked.chunks(2) {
            assert!(matches!(
                pair,
                [
                    InputStep::MouseDown {
                        button: MouseButton::Right,
                        x: 5,
                        y: 6,
                        ..
                    },
                    InputStep::MouseUp {
                        button: MouseButton::Right,
                        x: 5,
                        y: 6,
                        ..
                    }
                ]
            ));
        }

        let (result, _, calls) = run_steps(
            vec![click],
            InjectedPlaybackMechanics::failing_on(usize::MAX),
            |step, cancel| {
                if matches!(step, InputStep::MouseUp { .. }) {
                    cancel.store(true, Ordering::SeqCst);
                }
                Ok(())
            },
        );
        result.unwrap();
        assert_eq!(calls, ["dispatch:mouse", "release:mouse"]);
    }

    struct ScriptedVisualMechanics {
        backend: InjectedPlaybackMechanics,
        attach: String,
        outcome: crate::visual::Outcome,
        position: Option<(i32, i32)>,
        skip_whole_click: bool,
        delay: Duration,
        fail: bool,
        cancel: Option<Arc<AtomicBool>>,
        pause_epoch: Option<Arc<AtomicU64>>,
    }
    impl PlaybackMechanics for ScriptedVisualMechanics {
        fn has_visual_condition(&self, step: &InputStep) -> bool {
            step.id() == self.attach
        }
        fn visual_outcome(
            &self,
            step: &InputStep,
            held: bool,
            _: &mut Variables,
            _: &dyn Fn() -> bool,
        ) -> Result<crate::condition_action::Decision, String> {
            if step.id() != self.attach {
                return Ok(crate::visual::Outcome::Continue {}.into());
            }
            if held {
                return Err("visual condition reached while input held".into());
            }
            if let Some(cancel) = &self.cancel {
                cancel.store(true, Ordering::SeqCst);
            }
            if let Some(epoch) = &self.pause_epoch {
                epoch.fetch_add(2, Ordering::SeqCst);
            }
            thread::sleep(self.delay);
            if self.fail {
                return Err("capture failure".into());
            }
            Ok(crate::condition_action::Decision {
                outcome: self.outcome.clone(),
                position: self.position,
                skip_whole_click: self.skip_whole_click,
                reading: None,
            })
        }
        fn focus(&self, target: &crate::model::TargetSpec) -> Result<(), String> {
            self.backend.focus(target)
        }
        fn dispatch(
            &self,
            target: &crate::model::TargetSpec,
            step: &InputStep,
            cancelled: &dyn Fn() -> bool,
        ) -> Result<bool, DispatchError> {
            self.backend.dispatch(target, step, cancelled)
        }
        fn release(&self, step: &InputStep) -> Result<(), String> {
            self.backend.release(step)
        }
    }
    #[test]
    fn visual_skip_forward_branch_stop_failure_and_stale_match_never_dispatch_the_attached_action()
    {
        for (outcome, expected) in [
            (crate::visual::Outcome::Skip {}, 2),
            (
                crate::visual::Outcome::Jump {
                    step_id: "c".into(),
                },
                1,
            ),
            (crate::visual::Outcome::Stop {}, 0),
        ] {
            let mut profile = MacroProfile::empty("visual");
            profile.steps = ["a", "b", "c"]
                .into_iter()
                .map(|id| InputStep::MouseMove {
                    id: id.into(),
                    enabled: true,
                    delay_ms: 0,
                    x: 0,
                    y: 0,
                })
                .collect();
            let mechanics = ScriptedVisualMechanics {
                backend: InjectedPlaybackMechanics::failing_on(usize::MAX),
                attach: "a".into(),
                outcome,
                position: None,
                skip_whole_click: false,
                delay: Duration::ZERO,
                fail: false,
                cancel: None,
                pause_epoch: None,
            };
            run_profile_with_mechanics(
                profile,
                PlaybackCancel::new(),
                Arc::new(AtomicBool::new(false)),
                &mechanics,
                |_| Ok(()),
            )
            .unwrap();
            assert_eq!(
                mechanics.backend.dispatch_count.load(Ordering::SeqCst),
                expected
            );
        }
        for fail in [false, true] {
            let cancel = Arc::new(AtomicBool::new(false));
            let mut profile = MacroProfile::empty("stale");
            let down = key_down("A", 65);
            let mechanics = ScriptedVisualMechanics {
                backend: InjectedPlaybackMechanics::failing_on(usize::MAX),
                attach: down.id().into(),
                outcome: crate::visual::Outcome::Continue {},
                position: None,
                skip_whole_click: false,
                delay: Duration::ZERO,
                fail,
                cancel: (!fail).then(|| cancel.clone()),
                pause_epoch: None,
            };
            profile.steps = vec![down];
            let result = run_profile_with_mechanics(
                profile,
                PlaybackCancel::from_flag(cancel),
                Arc::new(AtomicBool::new(false)),
                &mechanics,
                |_| Ok(()),
            );
            assert_eq!(result.is_err(), fail);
            assert_eq!(mechanics.backend.dispatch_count.load(Ordering::SeqCst), 0);
        }
    }
    #[test]
    fn stopping_during_a_failing_capture_is_not_reported_as_an_error() {
        let cancel = Arc::new(AtomicBool::new(false));
        let step = key_down("A", 65);
        let mechanics = ScriptedVisualMechanics {
            backend: InjectedPlaybackMechanics::failing_on(usize::MAX),
            attach: step.id().into(),
            outcome: crate::visual::Outcome::Continue {},
            position: None,
            skip_whole_click: false,
            delay: Duration::ZERO,
            fail: true,
            cancel: Some(cancel.clone()),
            pause_epoch: None,
        };
        let mut profile = MacroProfile::empty("stopped");
        profile.steps = vec![step];
        run_profile_with_mechanics(
            profile,
            PlaybackCancel::from_flag(cancel),
            Arc::new(AtomicBool::new(false)),
            &mechanics,
            |_| Ok(()),
        )
        .unwrap();
        assert_eq!(mechanics.backend.dispatch_count.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn pausing_during_a_failing_capture_says_that_pausing_ended_the_run() {
        let cancel = PlaybackCancel::new();
        let step = key_down("A", 65);
        let mechanics = ScriptedVisualMechanics {
            backend: InjectedPlaybackMechanics::failing_on(usize::MAX),
            attach: step.id().into(),
            outcome: crate::visual::Outcome::Continue {},
            position: None,
            skip_whole_click: false,
            delay: Duration::ZERO,
            fail: true,
            cancel: None,
            pause_epoch: Some(cancel.pause_epoch.clone()),
        };
        let mut profile = MacroProfile::empty("paused");
        profile.steps = vec![step];
        let error = run_profile_with_mechanics(
            profile,
            cancel,
            Arc::new(AtomicBool::new(false)),
            &mechanics,
            |_| Ok(()),
        )
        .unwrap_err();
        assert!(error.contains("paused"), "{error}");
        assert_eq!(mechanics.backend.dispatch_count.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn visual_condition_encountered_while_held_fails_and_releases_input() {
        let mut profile = MacroProfile::empty("held");
        let first = key_down("A", 65);
        let second = key_down("B", 66);
        let mechanics = ScriptedVisualMechanics {
            backend: InjectedPlaybackMechanics::failing_on(usize::MAX),
            attach: second.id().into(),
            outcome: crate::visual::Outcome::Skip {},
            position: None,
            skip_whole_click: false,
            delay: Duration::ZERO,
            fail: false,
            cancel: None,
            pause_epoch: None,
        };
        profile.steps = vec![first, second];
        let result = run_profile_with_mechanics(
            profile,
            PlaybackCancel::new(),
            Arc::new(AtomicBool::new(false)),
            &mechanics,
            |_| Ok(()),
        );
        assert!(result.unwrap_err().contains("held"));
        assert!(mechanics.backend.calls.lock().contains(&"release:A".into()));
    }

    #[test]
    fn visual_match_is_invalidated_even_if_pause_and_resume_finish_during_capture() {
        let mut profile = MacroProfile::empty("pause");
        let step = key_down("A", 65);
        let cancel = PlaybackCancel::new();
        let mechanics = ScriptedVisualMechanics {
            backend: InjectedPlaybackMechanics::failing_on(usize::MAX),
            attach: step.id().into(),
            outcome: crate::visual::Outcome::Continue {},
            position: None,
            skip_whole_click: false,
            delay: Duration::ZERO,
            fail: false,
            cancel: None,
            pause_epoch: Some(cancel.pause_epoch.clone()),
        };
        profile.steps = vec![step];
        run_profile_with_mechanics(
            profile,
            cancel,
            Arc::new(AtomicBool::new(false)),
            &mechanics,
            |_| Ok(()),
        )
        .unwrap();
        assert_eq!(mechanics.backend.dispatch_count.load(Ordering::SeqCst), 0);
    }
    fn mouse(kind: &str, button: &str, x: i32) -> InputStep {
        serde_json::from_value(serde_json::json!({
            "type": kind, "id": format!("{kind}-{button}-{x}"), "enabled": true, "delayMs": 0,
            "x": x, "y": 1,
        }))
        .or_else(|_| {
            serde_json::from_value(serde_json::json!({
                "type": kind, "id": format!("{kind}-{button}-{x}"), "enabled": true, "delayMs": 0,
                "button": button, "x": x, "y": 1,
            }))
        })
        .unwrap()
    }
    fn at_match(attach: &InputStep) -> ScriptedVisualMechanics {
        ScriptedVisualMechanics {
            backend: InjectedPlaybackMechanics::failing_on(usize::MAX),
            attach: attach.id().into(),
            outcome: crate::visual::Outcome::Continue {},
            position: Some((500, 600)),
            skip_whole_click: true,
            delay: Duration::ZERO,
            fail: false,
            cancel: None,
            pause_epoch: None,
        }
    }
    /// The steps that reached the target check, which sees the final positions.
    fn checked_positions(
        steps: Vec<InputStep>,
        mechanics: &ScriptedVisualMechanics,
        refuse: bool,
    ) -> (Result<(), String>, Vec<(i32, i32)>) {
        let mut profile = MacroProfile::empty("at match");
        profile.steps = steps;
        let mut positions = Vec::new();
        let result = run_profile_with_mechanics(
            profile,
            PlaybackCancel::new(),
            Arc::new(AtomicBool::new(false)),
            mechanics,
            |step| {
                if let InputStep::MouseMove { x, y, .. }
                | InputStep::MouseDown { x, y, .. }
                | InputStep::MouseUp { x, y, .. } = step
                {
                    positions.push((*x, *y));
                }
                if refuse {
                    Err("outside the target.".into())
                } else {
                    Ok(())
                }
            },
        );
        (result, positions)
    }

    #[test]
    fn everything_until_the_release_uses_the_place_of_a_matched_press() {
        let steps = vec![
            mouse("mouseMove", "", 1),
            mouse("mouseDown", "left", 2),
            mouse("mouseMove", "", 3),
            mouse("mouseUp", "right", 4),
            mouse("mouseUp", "left", 5),
            mouse("mouseMove", "", 6),
        ];
        let mechanics = at_match(&steps[1]);
        let (result, positions) = checked_positions(steps, &mechanics, false);
        result.unwrap();
        let place = (500, 600);
        assert_eq!(positions, [(1, 1), place, place, place, place, (6, 1)]);
    }

    fn double_click() -> Vec<InputStep> {
        vec![
            mouse("mouseDown", "left", 20),
            mouse("mouseUp", "left", 21),
            mouse("mouseMove", "", 22),
            mouse("mouseDown", "left", 23),
            mouse("mouseUp", "left", 24),
            mouse("mouseDown", "left", 90),
            mouse("mouseUp", "left", 91),
        ]
    }

    #[test]
    fn a_double_click_stays_together_but_a_click_elsewhere_does_not_move() {
        let steps = double_click();
        let mechanics = at_match(&steps[0]);
        let (result, positions) = checked_positions(steps, &mechanics, false);
        result.unwrap();
        let place = (500, 600);
        assert_eq!(
            positions,
            [place, place, place, place, place, (90, 1), (91, 1)]
        );
    }

    #[test]
    fn random_waits_and_positions_keep_a_moved_double_click_together() {
        let steps = double_click();
        let mechanics = at_match(&steps[0]);
        let mut profile = MacroProfile::empty("random at match");
        profile.steps = steps;
        profile.playback.repeat_count = Some(15);
        profile.playback.random_delay_ms = Some(60);
        profile.playback.random_radius_px = Some(20);
        let mut presses = Vec::new();
        run_profile_with_mechanics(
            profile,
            PlaybackCancel::new(),
            Arc::new(AtomicBool::new(false)),
            &mechanics,
            |step| {
                if let InputStep::MouseDown { x, y, .. } = step {
                    presses.push((Instant::now(), (*x, *y)));
                }
                Ok(())
            },
        )
        .unwrap();
        // Each run has the double-click at the match and one more click.
        let mut gaps = Vec::new();
        for run in presses.chunks(3) {
            assert_eq!(run[0].1, run[1].1);
            let (x, y) = (run[0].1 .0 - 500, run[0].1 .1 - 600);
            assert!(x * x + y * y <= 400, "{x},{y} from the matched place");
            gaps.push(run[1].0 - run[0].0);
        }
        gaps.sort();
        assert!(gaps[7] < Duration::from_millis(15), "{gaps:?}");
    }

    #[test]
    fn a_slow_repeat_or_a_drag_from_the_same_spot_is_a_separate_action() {
        let place = (500, 600);
        for (between, release, together) in [(400, 21, true), (501, 21, false), (0, 301, false)] {
            let steps = vec![
                mouse("mouseDown", "left", 20),
                mouse("mouseUp", "left", 20),
                InputStep::Wait {
                    id: "between".into(),
                    enabled: true,
                    delay_ms: 0,
                    duration_ms: between,
                },
                mouse("mouseDown", "left", 21),
                mouse("mouseUp", "left", release),
            ];
            let mechanics = at_match(&steps[0]);
            let (result, positions) = checked_positions(steps, &mechanics, false);
            result.unwrap();
            let second = if together {
                [place, place]
            } else {
                [(21, 1), (release, 1)]
            };
            assert_eq!(positions, [place, place, second[0], second[1]]);
        }
    }

    #[test]
    fn typing_during_a_click_counts_towards_the_double_click_time() {
        for (characters, moved) in [("abcde", true), ("abcdefghijkl", false)] {
            let steps = vec![
                mouse("mouseDown", "left", 20),
                type_text(characters, None),
                mouse("mouseUp", "left", 20),
                mouse("mouseDown", "left", 21),
                mouse("mouseUp", "left", 21),
            ];
            let mechanics = at_match(&steps[0]);
            let (result, positions) = checked_positions(steps, &mechanics, false);
            result.unwrap();
            let last = if moved { (500, 600) } else { (21, 1) };
            assert_eq!(positions.last(), Some(&last), "{characters}");
        }
    }

    #[test]
    fn skipping_a_press_after_a_wait_skips_its_whole_click() {
        for (whole, expected) in [(true, 2), (false, 6)] {
            let steps = double_click();
            let mut mechanics = at_match(&steps[0]);
            mechanics.outcome = crate::visual::Outcome::Skip {};
            mechanics.position = None;
            mechanics.skip_whole_click = whole;
            let (result, positions) = checked_positions(steps, &mechanics, false);
            result.unwrap();
            assert_eq!(positions.len(), expected);
        }
        // Without a release, nothing after the press is skipped.
        let steps = vec![mouse("mouseDown", "left", 2), mouse("mouseMove", "", 3)];
        let mut mechanics = at_match(&steps[0]);
        mechanics.outcome = crate::visual::Outcome::Skip {};
        let (_, positions) = checked_positions(steps, &mechanics, false);
        assert_eq!(positions, [(3, 1)]);
    }

    #[test]
    fn a_real_failure_after_the_time_limit_is_still_reported() {
        let step = mouse("mouseDown", "left", 1);
        let mut mechanics = at_match(&step);
        mechanics.fail = true;
        mechanics.delay = Duration::from_millis(60);
        let mut profile = MacroProfile::empty("late failure");
        profile.steps = vec![step];
        profile.playback.duration_ms = Some(30);
        let paused = Arc::new(AtomicBool::new(false));
        let result =
            run_profile_with_mechanics(profile, PlaybackCancel::new(), paused, &mechanics, |_| {
                Ok(())
            });
        assert_eq!(result, Err("capture failure".into()));
    }

    #[test]
    fn a_click_step_clicks_only_at_the_matched_place() {
        let click = InputStep::Click {
            id: "click".into(),
            enabled: true,
            delay_ms: 0,
            button: MouseButton::Left,
            clicks: 2,
            x: 1,
            y: 1,
        };
        let mechanics = at_match(&click);
        let steps = vec![click, mouse("mouseMove", "", 6)];
        let (result, positions) = checked_positions(steps, &mechanics, false);
        result.unwrap();
        let place = (500, 600);
        assert_eq!(positions, [place, place, place, place, (6, 1)]);
    }

    #[test]
    fn a_moved_pointer_does_not_move_the_press_after_it() {
        let steps = vec![mouse("mouseMove", "", 1), mouse("mouseDown", "left", 2)];
        let mechanics = at_match(&steps[0]);
        let (result, positions) = checked_positions(steps, &mechanics, false);
        result.unwrap();
        assert_eq!(positions, [(500, 600), (2, 1)]);
    }

    #[test]
    fn a_matched_place_outside_the_target_or_on_a_key_is_never_dispatched() {
        let press = mouse("mouseDown", "left", 2);
        let mechanics = at_match(&press);
        let (result, positions) = checked_positions(vec![press], &mechanics, true);
        assert!(result.unwrap_err().contains("matched place at 500, 600"));
        assert_eq!(positions, [(500, 600)]);
        assert_eq!(mechanics.backend.dispatch_count.load(Ordering::SeqCst), 0);

        for step in [key_down("A", 65), mouse("mouseUp", "left", 2)] {
            let mechanics = at_match(&step);
            let (result, _) = checked_positions(vec![step], &mechanics, false);
            assert!(result.unwrap_err().contains("cannot use the matched place"));
            assert_eq!(mechanics.backend.dispatch_count.load(Ordering::SeqCst), 0);
        }
    }

    /// Never matches, like a wait for something that does not appear.
    struct EndlessWait(InjectedPlaybackMechanics);
    impl PlaybackMechanics for EndlessWait {
        fn has_visual_condition(&self, _: &InputStep) -> bool {
            true
        }
        fn visual_outcome(
            &self,
            _: &InputStep,
            _: bool,
            _: &mut Variables,
            cancelled: &dyn Fn() -> bool,
        ) -> Result<crate::condition_action::Decision, String> {
            let rule: crate::visual::Rule = serde_json::from_value(serde_json::json!({
                "id": "r", "beforeStepId": "a", "enabled": true,
                "detector": {"kind": "chance", "percent": 1},
                "onMatch": {"kind": "continue"}, "onMismatch": {"kind": "stop"},
                "wait": {"until": "match", "timeoutMs": 10_000, "intervalMs": 10_000,
                    "onTimeout": {"kind": "continue"}},
            }))
            .unwrap();
            let no_match = || Ok(crate::detectors::Detection::NotMatched { reading: None });
            rule.decide(&no_match, cancelled)
        }
        fn focus(&self, target: &crate::model::TargetSpec) -> Result<(), String> {
            self.0.focus(target)
        }
        fn dispatch(
            &self,
            target: &crate::model::TargetSpec,
            step: &InputStep,
            cancelled: &dyn Fn() -> bool,
        ) -> Result<bool, DispatchError> {
            self.0.dispatch(target, step, cancelled)
        }
        fn release(&self, step: &InputStep) -> Result<(), String> {
            self.0.release(step)
        }
    }

    #[test]
    fn stop_emergency_stop_pause_and_the_time_limit_all_end_a_wait() {
        for ending in ["stop", "emergency", "pause", "limit"] {
            let mut profile = MacroProfile::empty("endless wait");
            profile.steps = vec![mouse("mouseDown", "left", 1)];
            if ending == "limit" {
                profile.playback.duration_ms = Some(40);
            }
            let epoch = Arc::new(AtomicU64::new(7));
            let cancel = PlaybackCancel::with_emergency_epoch(epoch.clone(), 7);
            let paused = Arc::new(AtomicBool::new(false));
            let mechanics = EndlessWait(InjectedPlaybackMechanics::failing_on(usize::MAX));
            let (stop, pause) = (cancel.clone(), paused.clone());
            let trigger = thread::spawn(move || {
                thread::sleep(Duration::from_millis(40));
                match ending {
                    "stop" => stop.request(),
                    "emergency" => epoch.store(8, Ordering::SeqCst),
                    "pause" => pause.store(true, Ordering::SeqCst),
                    _ => {}
                }
            });
            let result =
                run_profile_with_mechanics(profile, cancel, paused, &mechanics, |_| Ok(()));
            trigger.join().unwrap();
            match ending {
                "pause" => assert!(result.unwrap_err().contains("paused")),
                _ => assert_eq!(result, Ok(()), "{ending}"),
            }
            assert_eq!(mechanics.0.dispatch_count.load(Ordering::SeqCst), 0);
        }
    }

    #[test]
    fn target_activation_refusal_stops_before_guard_or_ordinary_dispatch() {
        let mechanics = InjectedPlaybackMechanics {
            fail_focus: true,
            ..InjectedPlaybackMechanics::failing_on(usize::MAX)
        };
        let mut profile = MacroProfile::empty("Activation refused");
        profile.target = crate::model::TargetSpec::Window {
            hwnd: 42,
            process_id: 7,
            exe_name: "disposable.exe".into(),
            exe_path: "C:\\Disposable\\disposable.exe".into(),
            process_started_at: "123".into(),
            title: "Disposable target".into(),
        };
        profile.steps = vec![key_down("A", 65)];
        let mut guard_calls = 0;
        let execution = run_profile_with_mechanics_detailed(
            profile,
            PlaybackCancel::new(),
            Arc::new(AtomicBool::new(false)),
            &mechanics,
            |_| {
                guard_calls += 1;
                Ok(())
            },
        );
        assert_eq!(
            execution.result.unwrap_err(),
            "injected target activation refusal"
        );
        assert_eq!(guard_calls, 0);
        assert_eq!(mechanics.dispatch_count.load(Ordering::SeqCst), 0);
        assert_eq!(*mechanics.calls.lock(), vec!["focus"]);
        assert!(execution.pending_releases.is_empty());
    }

    #[test]
    fn backend_dispatch_failure_still_releases_every_possible_hold_in_reverse_order() {
        let mechanics = InjectedPlaybackMechanics {
            fail_release_label: Some("B".into()),
            ..InjectedPlaybackMechanics::failing_on(2)
        };
        let calls = mechanics.calls.clone();
        let mut profile = MacroProfile::empty("Injected backend failure");
        profile.steps = vec![key_down("A", 65), key_down("B", 66)];

        let execution = run_profile_with_mechanics_detailed(
            profile,
            PlaybackCancel::new(),
            Arc::new(AtomicBool::new(false)),
            &mechanics,
            |_| Ok(()),
        );
        let error = execution.result.unwrap_err();

        assert!(error.contains("injected dispatch failure"));
        assert!(error.contains("injected release failure for B"));
        assert_eq!(
            *calls.lock(),
            vec![
                "focus",
                "dispatch:A",
                "dispatch:B",
                "release:B",
                "release:A"
            ]
        );
        assert!(matches!(
            execution.pending_releases.as_slice(),
            [InputStep::KeyUp { label, .. }] if label == "B"
        ));
    }

    #[test]
    fn definite_dispatch_failure_does_not_emit_an_unmatched_release() {
        let mechanics = InjectedPlaybackMechanics {
            failed_dispatch_may_have_run: false,
            ..InjectedPlaybackMechanics::failing_on(2)
        };
        let calls = mechanics.calls.clone();
        let mut profile = MacroProfile::empty("Definite backend failure");
        profile.steps = vec![key_down("A", 65), key_down("B", 66)];

        let error = run_profile_with_mechanics(
            profile,
            PlaybackCancel::new(),
            Arc::new(AtomicBool::new(false)),
            &mechanics,
            |_| Ok(()),
        )
        .unwrap_err();

        assert!(error.contains("injected dispatch failure"));
        assert_eq!(
            *calls.lock(),
            vec!["focus", "dispatch:A", "dispatch:B", "release:A"]
        );
    }

    #[test]
    fn failed_release_stays_stopping_and_is_retryable_before_idle() {
        let runtime = PlaybackRuntime::new();
        let pending = key_down("A", 65);
        let InputStep::KeyDown {
            vk,
            scan_code,
            extended,
            label,
            ..
        } = pending
        else {
            unreachable!()
        };
        {
            let mut inner = runtime.inner.lock();
            inner.status = PlaybackStatus {
                state: PlaybackState::Stopping,
                macro_id: Some("macro-1".into()),
            };
            inner.pending_releases = vec![InputStep::KeyUp {
                id: new_step_id(),
                enabled: true,
                delay_ms: 0,
                vk,
                scan_code,
                extended,
                label,
            }];
        }

        let failing = InjectedPlaybackMechanics {
            fail_release_label: Some("A".into()),
            ..InjectedPlaybackMechanics::failing_on(usize::MAX)
        };
        let error = runtime
            .retry_pending_releases_with_mechanics(&failing, |_| {})
            .unwrap_err();
        assert!(error.contains("injected release failure for A"));
        assert!(!runtime.cleanup_is_verified());
        assert_eq!(runtime.status().state, PlaybackState::Stopping);
        assert_eq!(runtime.inner.lock().pending_releases.len(), 1);

        let succeeding = InjectedPlaybackMechanics::failing_on(usize::MAX);
        let states = Arc::new(Mutex::new(Vec::new()));
        let observed = states.clone();
        runtime
            .retry_pending_releases_with_mechanics(&succeeding, move |status| {
                observed.lock().push(status.state);
            })
            .unwrap();
        assert_eq!(runtime.status().state, PlaybackState::Idle);
        assert!(runtime.cleanup_is_verified());
        assert!(runtime.inner.lock().pending_releases.is_empty());
        assert_eq!(*states.lock(), vec![PlaybackState::Idle]);
    }

    #[test]
    fn playback_result_waits_for_unconditional_release_after_backend_error() {
        let release_started = Arc::new(Barrier::new(2));
        let release_continue = Arc::new(Barrier::new(2));
        let mechanics = InjectedPlaybackMechanics {
            release_started: Some(release_started.clone()),
            release_continue: Some(release_continue.clone()),
            ..InjectedPlaybackMechanics::failing_on(2)
        };
        let mut profile = MacroProfile::empty("Blocking cleanup");
        profile.steps = vec![key_down("A", 65), key_down("B", 66)];
        let (result_tx, result_rx) = mpsc::channel();

        let worker = thread::spawn(move || {
            let result = run_profile_with_mechanics(
                profile,
                PlaybackCancel::new(),
                Arc::new(AtomicBool::new(false)),
                &mechanics,
                |_| Ok(()),
            );
            result_tx.send(result).expect("result receiver");
        });

        release_started.wait();
        assert!(result_rx.try_recv().is_err());
        release_continue.wait();
        assert!(result_rx
            .recv_timeout(Duration::from_secs(1))
            .expect("playback result after cleanup")
            .is_err());
        worker.join().expect("playback worker");
    }

    #[test]
    fn emergency_epoch_blocks_dispatch_to_a_replacement_backend_after_guard_work() {
        let emergency_epoch = Arc::new(AtomicU64::new(4));
        let cancel = PlaybackCancel::with_emergency_epoch(emergency_epoch.clone(), 4);
        let mechanics = InjectedPlaybackMechanics {
            calls: Arc::new(Mutex::new(Vec::new())),
            dispatch_count: AtomicUsize::new(0),
            fail_focus: false,
            fail_dispatch_at: None,
            failed_dispatch_may_have_run: false,
            fail_release_label: None,
            release_started: None,
            release_continue: None,
            release_blocked: AtomicBool::new(false),
        };
        let backend_generation = Arc::new(AtomicU64::new(1));
        let replacement_generation = backend_generation.clone();
        let emergency = emergency_epoch.clone();
        let mut held_inputs = Vec::new();
        let mut before_input = move |_step: &InputStep| {
            replacement_generation.store(2, Ordering::SeqCst);
            emergency.store(5, Ordering::SeqCst);
            Ok(())
        };

        let dispatched = dispatch_input_step_if_not_cancelled(
            &cancel,
            &crate::model::TargetSpec::Global,
            &key_down("A", 65),
            None,
            &mechanics,
            &mut held_inputs,
            &mut before_input,
        )
        .unwrap();

        assert!(!dispatched);
        assert_eq!(backend_generation.load(Ordering::SeqCst), 2);
        assert_eq!(mechanics.dispatch_count.load(Ordering::SeqCst), 0);
        assert!(held_inputs.is_empty());
    }

    #[test]
    fn wait_steps_have_one_explicit_duration_in_every_timing_mode() {
        let config = PlaybackConfig {
            timing_mode: TimingMode::Fixed,
            fixed_step_delay_ms: 75,
            ..PlaybackConfig::default()
        };
        let key = InputStep::KeyDown {
            id: new_step_id(),
            enabled: true,
            delay_ms: 12,
            vk: 65,
            scan_code: 30,
            extended: false,
            label: "A".into(),
        };
        let wait = InputStep::Wait {
            id: new_step_id(),
            enabled: true,
            delay_ms: 20,
            duration_ms: 400,
        };

        assert_eq!(planned_step_delay(&config, &key), 75);
        assert_eq!(planned_step_delay(&config, &wait), 0);

        let recorded = PlaybackConfig::default();
        assert_eq!(planned_step_delay(&recorded, &wait), 0);
    }

    #[test]
    fn missing_or_zero_repeat_count_runs_once() {
        let config = PlaybackConfig {
            repeat_count: None,
            duration_ms: Some(1_000),
            ..PlaybackConfig::default()
        };

        assert_eq!(repeat_limit(&config), Some(1));
        assert_eq!(
            repeat_limit(&PlaybackConfig {
                repeat_count: Some(0),
                ..PlaybackConfig::default()
            }),
            Some(1)
        );
    }

    /// Gets the number of finished actions and the pointer, and returns the pointer.
    type UserMove = fn(usize, (i32, i32)) -> (i32, i32);

    /// Whether something happens at a reading or action with this number.
    type OnCount = fn(usize) -> bool;

    /// Records pointer actions and moves a pretend pointer.
    struct PointerMechanics {
        pointer: Mutex<(i32, i32)>,
        actions: Mutex<Vec<(&'static str, (i32, i32))>>,
        releases: AtomicUsize,
        on_action: Box<dyn Fn(usize) + Send + Sync>,
        /// Where the user moves the pointer while the target is being checked.
        user_move: Option<UserMove>,
        is_target: fn((i32, i32)) -> bool,
        /// Where the pointer was before its last move.
        previous: Mutex<(i32, i32)>,
        reads: AtomicUsize,
        /// Which readings are late and give the previous position.
        late_read: OnCount,
        /// After which actions the pointer really goes back.
        goes_back: OnCount,
        /// After which actions it goes to where it was at the start.
        returns_to_start: OnCount,
        start: (i32, i32),
    }

    impl PointerMechanics {
        fn new(pointer: (i32, i32), on_action: impl Fn(usize) + Send + Sync + 'static) -> Self {
            Self {
                pointer: Mutex::new(pointer),
                actions: Mutex::new(Vec::new()),
                releases: AtomicUsize::new(0),
                on_action: Box::new(on_action),
                user_move: None,
                is_target: |_| true,
                previous: Mutex::new(pointer),
                reads: AtomicUsize::new(0),
                late_read: |_| false,
                goes_back: |_| false,
                returns_to_start: |_| false,
                start: pointer,
            }
        }

        fn record(&self, step: &InputStep) -> Result<bool, DispatchError> {
            let action = match step {
                InputStep::MouseDown { x, y, .. } => ("down", (*x, *y)),
                InputStep::MouseUp { x, y, .. } => ("up", (*x, *y)),
                _ => panic!("unexpected step {step:?}"),
            };
            let before = std::mem::replace(&mut *self.pointer.lock(), action.1);
            if before != action.1 {
                *self.previous.lock() = before;
            }
            let count = {
                let mut actions = self.actions.lock();
                actions.push(action);
                actions.len()
            };
            if (self.goes_back)(count) {
                *self.pointer.lock() = *self.previous.lock();
            }
            if (self.returns_to_start)(count) {
                *self.pointer.lock() = self.start;
            }
            (self.on_action)(count);
            Ok(true)
        }
    }

    impl PlaybackMechanics for PointerMechanics {
        fn focus(&self, _: &crate::model::TargetSpec) -> Result<(), String> {
            Ok(())
        }
        fn dispatch(
            &self,
            _: &crate::model::TargetSpec,
            step: &InputStep,
            _: &dyn Fn() -> bool,
        ) -> Result<bool, DispatchError> {
            self.record(step)
        }
        fn release(&self, _: &InputStep) -> Result<(), String> {
            self.releases.fetch_add(1, Ordering::SeqCst);
            Ok(())
        }
        fn pointer_position(&self) -> Result<(i32, i32), String> {
            let read = self.reads.fetch_add(1, Ordering::SeqCst);
            Ok(if (self.late_read)(read) {
                *self.previous.lock()
            } else {
                *self.pointer.lock()
            })
        }
        fn on_screen(&self, point: (i32, i32)) -> (i32, i32) {
            point
        }
        fn dispatch_at_pointer(
            &self,
            _: &crate::model::TargetSpec,
            step: &InputStep,
            pointer: &mut AtPointer,
            _: &dyn Fn() -> bool,
        ) -> Result<bool, DispatchError> {
            if let Some(user_move) = self.user_move {
                let mut position = self.pointer.lock();
                *position = user_move(self.actions.lock().len(), *position);
            }
            let point = follow_pointer(
                pointer,
                || self.pointer_position(),
                |point| {
                    if (self.is_target)(point) {
                        Ok(())
                    } else {
                        Err("off target".into())
                    }
                },
            )
            .map_err(DispatchError::definitely_not_dispatched)?;
            self.record(&at_point(step.clone(), point))
        }
    }

    fn clicker(x: i32, y: i32) -> MacroProfile {
        let mut profile = MacroProfile::empty("Clicker");
        profile.steps = vec![
            InputStep::MouseDown {
                id: new_step_id(),
                enabled: true,
                delay_ms: 0,
                button: MouseButton::Left,
                x,
                y,
            },
            InputStep::MouseUp {
                id: new_step_id(),
                enabled: true,
                delay_ms: 0,
                button: MouseButton::Left,
                x,
                y,
            },
        ];
        profile
    }

    #[test]
    fn emergency_stop_ends_an_endless_run_at_the_shortest_interval_and_releases_the_button() {
        let epoch = Arc::new(AtomicU64::new(1));
        let cancel = PlaybackCancel::with_emergency_epoch(epoch.clone(), 1);
        let mut profile = clicker(10, 20);
        profile.playback.run_until_stopped = true;
        profile.playback.repeat_delay_ms = crate::run_settings::MIN_UNTIL_STOPPED_DELAY_MS;
        ensure_runnable(&profile).unwrap();
        // The seventh action is a press, so the button is down at the stop.
        let mechanics = PointerMechanics::new((0, 0), move |count| {
            if count == 7 {
                epoch.fetch_add(1, Ordering::SeqCst);
            }
        });
        let started = Instant::now();
        let execution = run_profile_with_mechanics_detailed(
            profile,
            cancel,
            Arc::new(AtomicBool::new(false)),
            &mechanics,
            |_| Ok(()),
        );
        execution.result.unwrap();
        assert!(execution.pending_releases.is_empty());
        let actions = mechanics.actions.lock();
        assert_eq!(actions.len(), 7, "nothing may follow the emergency stop");
        assert_eq!(actions[6].0, "down");
        assert_eq!(mechanics.releases.load(Ordering::SeqCst), 1);
        assert!(
            started.elapsed() >= Duration::from_millis(30),
            "three waits between runs of at least 10 ms each"
        );
    }

    #[test]
    fn an_endless_run_still_obeys_the_stop_after_limit() {
        let mut profile = clicker(10, 20);
        profile.playback.run_until_stopped = true;
        profile.playback.repeat_count = Some(1);
        profile.playback.repeat_delay_ms = 10;
        profile.playback.duration_ms = Some(60);
        let mechanics = PointerMechanics::new((0, 0), |_| {});
        run_profile_with_mechanics(
            profile,
            PlaybackCancel::new(),
            Arc::new(AtomicBool::new(false)),
            &mechanics,
            |_| Ok(()),
        )
        .unwrap();
        assert!(mechanics.actions.lock().len() > 2, "it ran more than once");
    }

    #[test]
    fn clicks_at_the_current_position_are_checked_where_they_land() {
        let mut profile = clicker(0, 0);
        profile.playback.repeat_count = Some(30);
        profile.playback.use_current_position = true;
        profile.playback.random_radius_px = Some(8);
        let mechanics = PointerMechanics::new((500, 300), |_| {});
        let mut checked = Vec::new();
        run_profile_with_mechanics(
            profile,
            PlaybackCancel::new(),
            Arc::new(AtomicBool::new(false)),
            &mechanics,
            |step| {
                if let InputStep::MouseDown { x, y, .. } | InputStep::MouseUp { x, y, .. } = step {
                    checked.push((*x, *y));
                }
                Ok(())
            },
        )
        .unwrap();
        let actions = mechanics.actions.lock();
        assert_eq!(actions.len(), 60);
        assert_eq!(
            checked,
            actions.iter().map(|action| action.1).collect::<Vec<_>>()
        );
        for click in actions.chunks(2) {
            assert_eq!((click[0].0, click[1].0), ("down", "up"));
            assert_eq!(click[0].1, click[1].1);
            let (x, y) = (click[0].1 .0 - 500, click[0].1 .1 - 300);
            assert!(x * x + y * y <= 64, "drifted to {x},{y}");
        }
    }

    #[test]
    fn a_click_does_not_pull_the_pointer_back_from_where_the_user_moves_it() {
        const HERE: (i32, i32) = (100, 100);
        const AWAY: (i32, i32) = (900, 700);
        // The user jumps away during the check before action 2 (a press) in one
        // run, and before action 3 (a release) in the other.
        let cases: [(usize, UserMove); 2] = [
            (2, |done, pointer| if done == 2 { AWAY } else { pointer }),
            (3, |done, pointer| if done == 3 { AWAY } else { pointer }),
        ];
        for (jump_before, user_move) in cases {
            let mut profile = clicker(0, 0);
            profile.playback.repeat_count = Some(4);
            profile.playback.use_current_position = true;
            let mut mechanics = PointerMechanics::new(HERE, |_| {});
            mechanics.user_move = Some(user_move);
            run_profile_with_mechanics(
                profile,
                PlaybackCancel::new(),
                Arc::new(AtomicBool::new(false)),
                &mechanics,
                |_| Ok(()),
            )
            .unwrap();
            let points: Vec<_> = mechanics.actions.lock().iter().map(|a| a.1).collect();
            let expected: Vec<_> = (0..8)
                .map(|action| if action < jump_before { HERE } else { AWAY })
                .collect();
            assert_eq!(points, expected);
            assert_eq!(*mechanics.pointer.lock(), AWAY);
        }
    }

    #[test]
    fn late_pointer_readings_do_not_move_the_centre_of_random_clicks() {
        const CENTRE: (i32, i32) = (750, 900);
        const NEVER: OnCount = |_| false;
        // Every kind of reading is late at some time: 7 and 101 share no factor
        // with the number of readings per click.
        let cases: [(OnCount, OnCount, OnCount); 6] = [
            (|read| read % 101 == 0, NEVER, NEVER),
            (|read| read % 7 == 0, NEVER, NEVER),
            (NEVER, |action| action % 101 == 0, NEVER),
            (NEVER, NEVER, |action| action % 101 == 0),
            (NEVER, NEVER, |action| action % 7 == 0),
            (|read| read % 101 == 0, |action| action % 7 == 0, NEVER),
        ];
        for radius in [1, 20, 300] {
            for (late_read, goes_back, returns_to_start) in cases {
                let mut profile = clicker(0, 0);
                profile.playback.repeat_count = Some(5_000);
                profile.playback.repeat_delay_ms = 0;
                profile.playback.use_current_position = true;
                profile.playback.random_radius_px = Some(radius);
                let mut mechanics = PointerMechanics::new(CENTRE, |_| {});
                mechanics.late_read = late_read;
                mechanics.goes_back = goes_back;
                mechanics.returns_to_start = returns_to_start;
                run_profile_with_mechanics(
                    profile,
                    PlaybackCancel::new(),
                    Arc::new(AtomicBool::new(false)),
                    &mechanics,
                    |_| Ok(()),
                )
                .unwrap();
                let actions = mechanics.actions.lock();
                assert_eq!(actions.len(), 10_000);
                for (index, (_, (x, y))) in actions.iter().enumerate() {
                    let (dx, dy) = (i64::from(x - CENTRE.0), i64::from(y - CENTRE.1));
                    assert!(
                        dx * dx + dy * dy <= i64::from(radius * radius),
                        "action {index} at {x},{y} with radius {radius}"
                    );
                }
            }
        }
    }

    #[test]
    fn a_jump_off_the_target_stops_the_run_and_releases_the_button() {
        for radius in [None, Some(100)] {
            for (jump_before, releases) in [(2, 0), (3, 1)] {
                let mut profile = clicker(0, 0);
                profile.playback.repeat_count = Some(4);
                profile.playback.use_current_position = true;
                profile.playback.random_radius_px = radius;
                let mut mechanics = PointerMechanics::new((300, 100), |_| {});
                // The jump is shorter than the random distance.
                mechanics.is_target = |point| point.0 < 401;
                mechanics.user_move = Some(if jump_before == 2 {
                    |done, pointer| if done == 2 { (410, 100) } else { pointer }
                } else {
                    |done, pointer| if done == 3 { (410, 100) } else { pointer }
                });
                run_profile_with_mechanics(
                    profile,
                    PlaybackCancel::new(),
                    Arc::new(AtomicBool::new(false)),
                    &mechanics,
                    |_| Ok(()),
                )
                .unwrap_err();
                assert_eq!(mechanics.actions.lock().len(), jump_before);
                assert_eq!(mechanics.releases.load(Ordering::SeqCst), releases);
                assert_eq!(*mechanics.pointer.lock(), (410, 100));
            }
        }
    }

    #[test]
    fn overlapping_buttons_do_not_pull_the_pointer_back() {
        let mut profile = clicker(0, 0);
        let mut right = clicker(0, 0).steps;
        for step in &mut right {
            if let InputStep::MouseDown { button, .. } | InputStep::MouseUp { button, .. } = step {
                *button = MouseButton::Right;
            }
        }
        profile.steps.splice(1..1, right);
        profile.playback.use_current_position = true;
        let mut mechanics = PointerMechanics::new((100, 100), |_| {});
        mechanics.user_move = Some(|done, pointer| if done == 1 { (900, 700) } else { pointer });
        run_profile_with_mechanics(
            profile,
            PlaybackCancel::new(),
            Arc::new(AtomicBool::new(false)),
            &mechanics,
            |_| Ok(()),
        )
        .unwrap();
        assert_eq!(
            *mechanics.actions.lock(),
            [
                ("down", (100, 100)),
                ("down", (900, 700)),
                ("up", (900, 700)),
                ("up", (900, 700)),
            ]
        );
        assert_eq!(*mechanics.pointer.lock(), (900, 700));
    }

    #[test]
    fn a_double_click_step_keeps_one_random_position() {
        let mut profile = clicker(100, 100);
        let click = |clicks| InputStep::Click {
            id: new_step_id(),
            enabled: true,
            delay_ms: 0,
            button: MouseButton::Left,
            clicks,
            x: 100,
            y: 100,
        };
        profile.steps = vec![click(1), click(2)];
        profile.playback.repeat_count = Some(20);
        profile.playback.random_radius_px = Some(50);
        let mechanics = PointerMechanics::new((0, 0), |_| {});
        run_profile_with_mechanics(
            profile,
            PlaybackCancel::new(),
            Arc::new(AtomicBool::new(false)),
            &mechanics,
            |_| Ok(()),
        )
        .unwrap();
        let actions = mechanics.actions.lock();
        assert_eq!(actions.len(), 120);
        for run in actions.chunks(6) {
            assert!(run[2..].iter().all(|action| action.1 == run[2].1));
        }
    }

    #[test]
    fn a_random_wait_ends_at_once_when_playback_is_stopped() {
        let cancel = PlaybackCancel::new();
        let stop = cancel.clone();
        let mut profile = clicker(0, 0);
        profile.steps[0] = profile.steps[0].clone().with_delay(60_000);
        profile.playback.random_delay_ms = Some(60_000);
        let mechanics = PointerMechanics::new((0, 0), |_| {});
        let stopper = thread::spawn(move || {
            thread::sleep(Duration::from_millis(40));
            stop.request();
        });
        let started = Instant::now();
        run_profile_with_mechanics(
            profile,
            cancel,
            Arc::new(AtomicBool::new(false)),
            &mechanics,
            |_| Ok(()),
        )
        .unwrap();
        stopper.join().unwrap();
        assert!(started.elapsed() < Duration::from_secs(5));
        assert!(mechanics.actions.lock().is_empty());
    }

    #[test]
    fn paused_wall_time_does_not_complete_a_wait() {
        let cancel = AtomicBool::new(false);
        let paused = Arc::new(AtomicBool::new(true));
        let resume = paused.clone();
        let resumed_after = Duration::from_millis(60);
        let requested = Duration::from_millis(30);
        let worker = thread::spawn(move || {
            thread::sleep(resumed_after);
            resume.store(false, Ordering::SeqCst);
        });
        let started = Instant::now();
        let mut clock = ActiveClock::new(true);

        assert!(wait_with_controls(
            requested.as_millis() as u64,
            &cancel,
            &paused,
            &mut clock,
            None,
        ));
        worker.join().expect("resume worker should finish");
        assert!(started.elapsed() >= resumed_after + requested);
    }

    #[test]
    fn paused_wall_time_does_not_exhaust_duration_limit() {
        let started = Instant::now();
        let mut clock = ActiveClock {
            last_tick: started,
            last_paused: true,
            active_elapsed: Duration::ZERO,
        };

        assert_eq!(
            clock.tick_at(started + Duration::from_millis(60), true),
            Duration::ZERO
        );
        assert_eq!(
            clock.tick_at(started + Duration::from_millis(70), false),
            Duration::ZERO
        );
        assert_eq!(
            clock.tick_at(started + Duration::from_millis(80), false),
            Duration::from_millis(10)
        );
        assert!(clock.active_elapsed < Duration::from_millis(30));
    }

    #[test]
    fn stop_event_cannot_be_emitted_after_finish_event() {
        assert_transition_event_precedes_finish(
            PlaybackState::Running,
            PlaybackState::Stopping,
            |runtime, emit| {
                runtime.stop_with_emitter(emit);
            },
        );
    }

    #[test]
    fn trigger_press_stops_only_its_own_running_macro_and_never_waits() {
        let runtime = PlaybackRuntime::new();
        let press = |macro_id: &str, stop| {
            let mut events = Vec::new();
            let found = runtime.on_trigger_press_with_emitter(macro_id, stop, |status| {
                events.push(status.state);
            });
            (found, events)
        };
        assert_eq!(press("a", true), (PlaybackAtPress::CanAsk, vec![]));

        for state in [PlaybackState::Running, PlaybackState::Paused] {
            let cancel = PlaybackCancel::new();
            {
                let mut inner = runtime.inner.lock();
                inner.status = PlaybackStatus {
                    state,
                    macro_id: Some("a".into()),
                };
                inner.cancel = Some(cancel.clone());
            }
            assert_eq!(press("b", true), (PlaybackAtPress::CanAsk, vec![]));
            assert_eq!(press("a", false), (PlaybackAtPress::CanAsk, vec![]));
            assert!(!cancel.is_cancelled());

            // A dispatch in progress must not hold up the hotkey thread.
            let _dispatch = cancel.dispatch_gate.lock();
            assert_eq!(
                press("a", true),
                (PlaybackAtPress::StoppedThis, vec![PlaybackState::Stopping])
            );
            assert!(cancel.is_cancelled());
            assert_eq!(press("a", true), (PlaybackAtPress::Stopping, vec![]));
            assert_eq!(press("b", true), (PlaybackAtPress::Stopping, vec![]));
        }

        let released = PlaybackCancel::new();
        released.request();
        {
            let mut inner = runtime.inner.lock();
            inner.status.state = PlaybackState::Running;
            inner.cancel = Some(released);
        }
        for macro_id in ["a", "b"] {
            assert_eq!(press(macro_id, false), (PlaybackAtPress::Stopping, vec![]));
        }

        let _stop_in_progress = runtime.inner.lock();
        assert_eq!(press("a", true), (PlaybackAtPress::Stopping, vec![]));
    }

    #[test]
    fn a_macro_sent_hotkey_starts_the_next_macro_only_after_a_finished_run() {
        const F6: u32 = 0x75;
        let runtime = PlaybackRuntime::new();
        let started = Arc::new(AtomicU64::new(0));
        let send_hotkey = |macro_id: &str, last_sent_press| {
            let started = started.clone();
            runtime.start_after_current(
                macro_id,
                F6,
                last_sent_press,
                Box::new(move || {
                    started.fetch_add(1, Ordering::SeqCst);
                }),
            )
        };
        let run = |state| {
            let cancel = PlaybackCancel::new();
            let mut inner = runtime.inner.lock();
            inner.status.state = state;
            inner.last_macro_id = Some("a".into());
            inner.cancel = Some(cancel.clone());
            cancel
        };
        let finish = |completed, last_sent_press| {
            runtime.finish_execution_with_emitter(completed, last_sent_press, vec![], |_| {})
        };
        let count = || started.load(Ordering::SeqCst);

        // Nothing has run yet.
        send_hotkey("b", Some(F6)).unwrap();
        run(PlaybackState::Running);
        send_hotkey("a", Some(F6)).unwrap();
        assert!(finish(true, Some(F6)).is_none());
        assert_eq!(count(), 0);

        // The press can be read before or after the run ends, or both when the
        // macro sends it twice. The next macro starts once.
        run(PlaybackState::Running);
        send_hotkey("b", Some(F6)).unwrap();
        assert_eq!(count(), 0);
        let Some(AfterRun::Start(start)) = finish(true, Some(F6)) else {
            panic!("the next macro must start");
        };
        start();
        send_hotkey("b", Some(F6)).unwrap();
        assert_eq!(count(), 1);
        run(PlaybackState::Running);
        assert!(finish(true, Some(F6)).is_none());
        send_hotkey("a", Some(F6)).unwrap();
        send_hotkey("b", Some(F6)).unwrap();
        send_hotkey("b", Some(F6)).unwrap();
        assert_eq!(count(), 2);

        // Other input came after the hotkey.
        run(PlaybackState::Running);
        send_hotkey("b", Some(F6)).unwrap();
        assert!(matches!(finish(true, None), Some(AfterRun::Refuse)));
        assert!(send_hotkey("b", None).is_err());

        let stopped = run(PlaybackState::Running);
        send_hotkey("b", Some(F6)).unwrap();
        stopped.request();
        assert!(finish(true, Some(F6)).is_none());
        send_hotkey("b", Some(F6)).unwrap();
        run(PlaybackState::Running);
        send_hotkey("b", Some(F6)).unwrap();
        assert!(finish(false, Some(F6)).is_none());
        send_hotkey("b", Some(F6)).unwrap();
        run(PlaybackState::Stopping);
        send_hotkey("b", Some(F6)).unwrap();
        assert!(finish(true, Some(F6)).is_none());
        assert_eq!(count(), 2);
    }

    #[test]
    fn ending_a_held_run_releases_what_the_macro_holds() {
        let ended = Arc::new(AtomicBool::new(false));
        let mechanics = InjectedPlaybackMechanics::failing_on(usize::MAX);
        let mut profile = MacroProfile::empty("held run");
        profile.steps = vec![
            key_down("Shift", 16),
            InputStep::Wait {
                id: "wait".into(),
                enabled: true,
                delay_ms: 0,
                duration_ms: 60_000,
            },
            key_down("Never", 65),
        ];
        let release = ended.clone();
        let user = thread::spawn(move || {
            thread::sleep(Duration::from_millis(60));
            release.store(true, Ordering::SeqCst);
        });
        run_profile_with_mechanics(
            profile,
            PlaybackCancel::from_flag(ended),
            Arc::new(AtomicBool::new(false)),
            &mechanics,
            |_| Ok(()),
        )
        .unwrap();
        user.join().unwrap();
        let calls = mechanics.calls.lock();
        assert!(calls.iter().any(|call| call.starts_with("release")));
        assert!(!calls.iter().any(|call| call.contains("Never")));
    }

    #[test]
    fn pause_event_cannot_be_emitted_after_finish_event() {
        assert_transition_event_precedes_finish(
            PlaybackState::Running,
            PlaybackState::Paused,
            |runtime, emit| {
                runtime.toggle_pause_with_emitter(emit);
            },
        );
    }

    #[test]
    fn resume_event_cannot_be_emitted_after_finish_event() {
        assert_transition_event_precedes_finish(
            PlaybackState::Paused,
            PlaybackState::Running,
            |runtime, emit| {
                runtime.toggle_pause_with_emitter(emit);
            },
        );
    }

    #[test]
    fn cancellation_is_visible_while_request_waits_for_dispatch_gate() {
        let cancel = PlaybackCancel::new();
        let dispatch_gate = cancel.dispatch_gate.lock();
        let requested_cancel = cancel.clone();
        let (tx, rx) = mpsc::channel();

        let requester = thread::spawn(move || {
            requested_cancel.request();
            tx.send(requested_cancel.is_cancelled())
                .expect("test receiver should still be alive");
        });

        let deadline = Instant::now() + Duration::from_secs(1);
        while !cancel.is_cancelled() && Instant::now() < deadline {
            thread::yield_now();
        }
        assert!(cancel.is_cancelled());
        assert!(rx.recv_timeout(Duration::from_millis(50)).is_err());

        drop(dispatch_gate);

        assert!(rx
            .recv_timeout(Duration::from_secs(1))
            .expect("request should finish after the dispatch gate is released"));
        requester.join().expect("cancel requester should not panic");
    }

    #[test]
    fn emergency_epoch_cancels_playback_without_waiting_for_stop_worker() {
        let emergency_epoch = Arc::new(AtomicU64::new(3));
        let cancel = PlaybackCancel::with_emergency_epoch(emergency_epoch.clone(), 3);

        assert!(!cancel.is_cancelled());
        emergency_epoch.store(4, Ordering::SeqCst);
        assert!(cancel.is_cancelled());
    }

    fn assert_transition_event_precedes_finish<F>(
        initial_state: PlaybackState,
        expected_transition_state: PlaybackState,
        transition: F,
    ) where
        F: FnOnce(PlaybackRuntime, Box<dyn FnMut(PlaybackStatus) + Send>) + Send + 'static,
    {
        let runtime = PlaybackRuntime::new();
        seed_playback(&runtime, initial_state);

        let events = Arc::new(Mutex::new(Vec::new()));
        let transition_emit_started = Arc::new(Barrier::new(2));
        let (finish_started_tx, finish_started_rx) = mpsc::channel();

        let transition_runtime = runtime.clone();
        let transition_events = events.clone();
        let transition_barrier = transition_emit_started.clone();
        let transition_thread = thread::spawn(move || {
            transition(
                transition_runtime,
                Box::new(move |status| {
                    transition_barrier.wait();
                    finish_started_rx
                        .recv_timeout(Duration::from_secs(1))
                        .expect("finish thread should start while transition is emitting");
                    thread::sleep(Duration::from_millis(50));
                    transition_events.lock().push(status.state);
                }),
            );
        });

        transition_emit_started.wait();

        let finish_runtime = runtime.clone();
        let finish_events = events.clone();
        let finish_thread = thread::spawn(move || {
            finish_started_tx
                .send(())
                .expect("transition thread should still be waiting");
            finish_runtime.finish_with_emitter(|status| {
                finish_events.lock().push(status.state);
            });
        });

        transition_thread
            .join()
            .expect("transition thread should not panic");
        finish_thread
            .join()
            .expect("finish thread should not panic");

        assert_eq!(
            *events.lock(),
            vec![expected_transition_state, PlaybackState::Idle]
        );
    }

    fn seed_playback(runtime: &PlaybackRuntime, state: PlaybackState) {
        let mut inner = runtime.inner.lock();
        inner.status = PlaybackStatus {
            state,
            macro_id: Some("macro-1".into()),
        };
        inner.cancel = Some(PlaybackCancel::new());
        inner.paused = Some(Arc::new(AtomicBool::new(false)));
        inner.completion = None;
    }

    #[test]
    fn shutdown_cancellation_waits_for_worker_cleanup() {
        let runtime = PlaybackRuntime::new();
        let cancel = PlaybackCancel::new();
        let completion = Arc::new(PlaybackCompletion::default());
        {
            let mut inner = runtime.inner.lock();
            inner.status = PlaybackStatus {
                state: PlaybackState::Running,
                macro_id: Some("macro-1".into()),
            };
            inner.cancel = Some(cancel.clone());
            inner.paused = Some(Arc::new(AtomicBool::new(false)));
            inner.completion = Some(completion.clone());
        }

        let worker = thread::spawn(move || {
            while !cancel.is_cancelled() {
                thread::yield_now();
            }
            thread::sleep(Duration::from_millis(25));
            completion.mark_complete();
        });

        runtime.cancel_and_wait().unwrap();
        worker.join().expect("cleanup worker should finish");
    }

    #[test]
    fn held_key_is_tracked_until_matching_key_up() {
        let key_down = InputStep::KeyDown {
            id: new_step_id(),
            enabled: true,
            delay_ms: 0,
            vk: 65,
            scan_code: 30,
            extended: false,
            label: "A".into(),
        };
        let key_up = InputStep::KeyUp {
            id: new_step_id(),
            enabled: true,
            delay_ms: 0,
            vk: 65,
            scan_code: 30,
            extended: false,
            label: "A".into(),
        };
        let mut held_inputs = Vec::new();

        remember_or_forget_held_input(&mut held_inputs, &key_down);
        remember_or_forget_held_input(&mut held_inputs, &key_down);
        assert_eq!(held_inputs.len(), 1);

        remember_or_forget_held_input(&mut held_inputs, &key_up);
        assert!(held_inputs.is_empty());
    }

    #[test]
    fn held_mouse_button_release_step_preserves_button_identity() {
        let mut held_inputs = vec![HeldInput::Mouse {
            button: MouseButton::Left,
            x: 40,
            y: 50,
        }];

        let release_step = held_inputs.pop().unwrap().release_step();

        assert!(matches!(
            release_step,
            InputStep::MouseUp {
                button: MouseButton::Left,
                ..
            }
        ));
    }

    #[test]
    fn matching_up_steps_are_treated_as_held_releases() {
        let held_inputs = vec![
            HeldInput::Key {
                vk: 65,
                scan_code: 30,
                extended: false,
                label: "A".into(),
            },
            HeldInput::Mouse {
                button: MouseButton::Left,
                x: 40,
                y: 50,
            },
        ];

        assert!(step_releases_held_input(
            &held_inputs,
            &InputStep::KeyUp {
                id: new_step_id(),
                enabled: true,
                delay_ms: 0,
                vk: 65,
                scan_code: 30,
                extended: false,
                label: "A".into(),
            }
        ));
        assert!(step_releases_held_input(
            &held_inputs,
            &InputStep::MouseUp {
                id: new_step_id(),
                enabled: true,
                delay_ms: 0,
                button: MouseButton::Left,
                x: 80,
                y: 90,
            }
        ));
        assert!(!step_releases_held_input(
            &held_inputs,
            &InputStep::KeyUp {
                id: new_step_id(),
                enabled: true,
                delay_ms: 0,
                vk: 66,
                scan_code: 48,
                extended: false,
                label: "B".into(),
            }
        ));
    }
}
