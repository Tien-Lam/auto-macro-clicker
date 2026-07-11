use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    thread,
    time::{Duration, Instant},
};

use parking_lot::Mutex;
use tauri::{AppHandle, Emitter};

use crate::{
    model::{InputStep, MacroProfile, PlaybackConfig, PlaybackState, PlaybackStatus, TimingMode},
    platform,
};

#[derive(Clone)]
pub struct PlaybackRuntime {
    inner: Arc<Mutex<PlaybackInner>>,
}

struct PlaybackInner {
    status: PlaybackStatus,
    cancel: Option<Arc<AtomicBool>>,
    paused: Option<Arc<AtomicBool>>,
}

impl Default for PlaybackRuntime {
    fn default() -> Self {
        Self {
            inner: Arc::new(Mutex::new(PlaybackInner {
                status: PlaybackStatus {
                    state: PlaybackState::Idle,
                    macro_id: None,
                },
                cancel: None,
                paused: None,
            })),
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

    pub fn play(&self, app: AppHandle, profile: MacroProfile) -> Result<PlaybackStatus, String> {
        let cancel = Arc::new(AtomicBool::new(false));
        let paused = Arc::new(AtomicBool::new(false));
        let status = PlaybackStatus {
            state: PlaybackState::Running,
            macro_id: Some(profile.id.clone()),
        };

        let status = self.try_transition_with_emitter(
            |inner| {
                if matches!(
                    inner.status.state,
                    PlaybackState::Running | PlaybackState::Paused | PlaybackState::Stopping
                ) {
                    return Err("another macro is already running".into());
                }

                inner.status = status.clone();
                inner.cancel = Some(cancel.clone());
                inner.paused = Some(paused.clone());
                Ok(status.clone())
            },
            |status| {
                let _ = app.emit("playback:state", status);
            },
        )?;

        let runtime = self.clone();
        thread::spawn(move || {
            let result = run_profile(profile, cancel, paused);
            if let Err(error) = result {
                let _ = app.emit("error", error);
            }
            runtime.finish(app);
        });

        Ok(status)
    }

    pub fn toggle_pause(&self, app: &AppHandle) -> PlaybackStatus {
        self.toggle_pause_with_emitter(|status| {
            let _ = app.emit("playback:state", status);
        })
    }

    fn toggle_pause_with_emitter(&self, emit: impl FnMut(PlaybackStatus)) -> PlaybackStatus {
        self.transition_with_emitter(
            |inner| {
                match inner.status.state {
                    PlaybackState::Running => {
                        if let Some(paused) = &inner.paused {
                            paused.store(true, Ordering::SeqCst);
                        }
                        inner.status.state = PlaybackState::Paused;
                    }
                    PlaybackState::Paused => {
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
        })
    }

    fn stop_with_emitter(&self, emit: impl FnMut(PlaybackStatus)) -> PlaybackStatus {
        self.transition_with_emitter(
            |inner| {
                if let Some(cancel) = &inner.cancel {
                    cancel.store(true, Ordering::SeqCst);
                }
                if matches!(
                    inner.status.state,
                    PlaybackState::Running | PlaybackState::Paused
                ) {
                    inner.status.state = PlaybackState::Stopping;
                }
                inner.status.clone()
            },
            emit,
        )
    }

    fn finish(&self, app: AppHandle) {
        self.finish_with_emitter(|status| {
            let _ = app.emit("playback:state", status);
        });
    }

    fn finish_with_emitter(&self, emit: impl FnMut(PlaybackStatus)) -> PlaybackStatus {
        self.transition_with_emitter(
            |inner| {
                inner.cancel = None;
                inner.paused = None;
                inner.status = PlaybackStatus {
                    state: PlaybackState::Idle,
                    macro_id: None,
                };
                inner.status.clone()
            },
            emit,
        )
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

fn run_profile(
    profile: MacroProfile,
    cancel: Arc<AtomicBool>,
    paused: Arc<AtomicBool>,
) -> Result<(), String> {
    run_profile_with_input_guard(profile, cancel, paused, |_| Ok(()))
}

fn run_profile_with_input_guard(
    profile: MacroProfile,
    cancel: Arc<AtomicBool>,
    paused: Arc<AtomicBool>,
    mut before_input: impl FnMut(&InputStep) -> Result<(), String>,
) -> Result<(), String> {
    platform::focus_target(&profile.target)?;

    if !wait_with_controls(profile.playback.initial_delay_ms, &cancel, &paused, None) {
        return Ok(());
    }

    let deadline = profile
        .playback
        .duration_ms
        .map(|duration| Instant::now() + Duration::from_millis(duration));
    let max_repeats = repeat_limit(&profile.playback);
    let enabled_steps: Vec<_> = profile
        .steps
        .iter()
        .filter(|step| step.is_enabled())
        .collect();

    for iteration in 0..max_repeats {
        if cancel.load(Ordering::SeqCst) || deadline_expired(deadline) {
            break;
        }

        for step in &enabled_steps {
            if cancel.load(Ordering::SeqCst) || deadline_expired(deadline) {
                break;
            }

            let delay_ms = planned_step_delay(&profile.playback, step);
            if !wait_with_controls(delay_ms, &cancel, &paused, deadline) {
                return Ok(());
            }

            if let InputStep::Wait { duration_ms, .. } = step {
                if !wait_with_controls(*duration_ms, &cancel, &paused, deadline) {
                    return Ok(());
                }
            } else {
                before_input(step)?;
                platform::play_step(step)?;
            }
        }

        if iteration + 1 < max_repeats && profile.playback.repeat_delay_ms > 0 {
            if !wait_with_controls(profile.playback.repeat_delay_ms, &cancel, &paused, deadline) {
                return Ok(());
            }
        }
    }

    Ok(())
}

#[cfg(feature = "native-test-harness")]
pub(crate) fn run_profile_for_native_test(
    profile: MacroProfile,
    cancel: Arc<AtomicBool>,
    paused: Arc<AtomicBool>,
    before_input: impl FnMut(&InputStep) -> Result<(), String>,
) -> Result<(), String> {
    run_profile_with_input_guard(profile, cancel, paused, before_input)
}

fn wait_with_controls(
    ms: u64,
    cancel: &AtomicBool,
    paused: &AtomicBool,
    deadline: Option<Instant>,
) -> bool {
    let start = Instant::now();
    let requested = Duration::from_millis(ms);

    loop {
        if cancel.load(Ordering::SeqCst) || deadline_expired(deadline) {
            return false;
        }

        if paused.load(Ordering::SeqCst) {
            thread::sleep(Duration::from_millis(15));
            continue;
        }

        if start.elapsed() >= requested {
            return true;
        }

        let remaining = requested.saturating_sub(start.elapsed());
        thread::sleep(remaining.min(Duration::from_millis(15)));
    }
}

fn deadline_expired(deadline: Option<Instant>) -> bool {
    deadline.is_some_and(|deadline| Instant::now() >= deadline)
}

pub(crate) fn planned_step_delay(config: &PlaybackConfig, step: &InputStep) -> u64 {
    if matches!(step, InputStep::Wait { .. }) {
        return step.delay_ms();
    }

    match config.timing_mode {
        TimingMode::Recorded => step.delay_ms(),
        TimingMode::Fixed => config.fixed_step_delay_ms,
    }
}

pub(crate) fn repeat_limit(config: &PlaybackConfig) -> u32 {
    config.repeat_count.unwrap_or_else(|| {
        if config.duration_ms.is_some() {
            u32::MAX
        } else {
            1
        }
    })
}

#[cfg(test)]
mod tests {
    use std::sync::{mpsc, Barrier};

    use crate::model::{new_step_id, InputStep};

    use super::*;

    #[test]
    fn fixed_timing_replaces_action_delay_but_not_wait_delay() {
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
            label: "A".into(),
        };
        let wait = InputStep::Wait {
            id: new_step_id(),
            enabled: true,
            delay_ms: 20,
            duration_ms: 400,
        };

        assert_eq!(planned_step_delay(&config, &key), 75);
        assert_eq!(planned_step_delay(&config, &wait), 20);
    }

    #[test]
    fn duration_without_repeat_count_runs_until_deadline() {
        let config = PlaybackConfig {
            repeat_count: None,
            duration_ms: Some(1_000),
            ..PlaybackConfig::default()
        };

        assert_eq!(repeat_limit(&config), u32::MAX);
    }

    #[test]
    fn no_duration_or_repeat_defaults_to_once() {
        let config = PlaybackConfig {
            repeat_count: None,
            duration_ms: None,
            ..PlaybackConfig::default()
        };

        assert_eq!(repeat_limit(&config), 1);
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
        inner.cancel = Some(Arc::new(AtomicBool::new(false)));
        inner.paused = Some(Arc::new(AtomicBool::new(false)));
    }
}
