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

        {
            let mut inner = self.inner.lock();
            if matches!(
                inner.status.state,
                PlaybackState::Running | PlaybackState::Paused | PlaybackState::Stopping
            ) {
                return Err("another macro is already running".into());
            }

            inner.status = status.clone();
            inner.cancel = Some(cancel.clone());
            inner.paused = Some(paused.clone());
        }

        let _ = app.emit("playback:state", status.clone());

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
        let status = {
            let mut inner = self.inner.lock();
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
        };
        let _ = app.emit("playback:state", status.clone());
        status
    }

    pub fn stop(&self, app: &AppHandle) -> PlaybackStatus {
        let status = {
            let mut inner = self.inner.lock();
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
        };
        let _ = app.emit("playback:state", status.clone());
        status
    }

    fn finish(&self, app: AppHandle) {
        let status = {
            let mut inner = self.inner.lock();
            inner.cancel = None;
            inner.paused = None;
            inner.status = PlaybackStatus {
                state: PlaybackState::Idle,
                macro_id: None,
            };
            inner.status.clone()
        };
        let _ = app.emit("playback:state", status);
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
}
