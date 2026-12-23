//! Starts macros at a set time or a regular interval while the app is open.
//!
//! A start that cannot happen at its time is skipped and reported, never
//! queued. After a safety stop nothing scheduled runs until the user allows it,
//! including after a restart of the app.

use std::{
    fs,
    path::PathBuf,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc,
    },
    thread,
    time::{Duration, Instant},
};

use parking_lot::Mutex;
use tauri::{AppHandle, Emitter};

use crate::{
    model::{MacroProfile, ScheduleSkip, ScheduleStatus, TriggerSchedule, TriggerSpec},
    timestamp::UtcTimestamp,
};

pub(crate) const MIN_INTERVAL_MS: u64 = 1_000;
pub(crate) const MAX_INTERVAL_MS: u64 = 24 * 60 * 60 * 1_000;
const TICK: Duration = Duration::from_millis(200);
/// A computer that slept, or a stalled app, must not start a macro late.
const LATE_LIMIT: Duration = Duration::from_secs(5);

pub(crate) fn validate_schedule(schedule: &TriggerSchedule) -> Result<(), String> {
    match schedule {
        TriggerSchedule::Every { interval_ms }
            if (MIN_INTERVAL_MS..=MAX_INTERVAL_MS).contains(interval_ms) =>
        {
            Ok(())
        }
        TriggerSchedule::Every { .. } => {
            Err("schedule interval must be from 1 second to 24 hours".into())
        }
        TriggerSchedule::Daily { time } => parse_time(time)
            .map(|_| ())
            .ok_or_else(|| format!("schedule time '{time}' must be a 24-hour time such as 09:30")),
    }
}

fn parse_time(time: &str) -> Option<u16> {
    let bytes = time.as_bytes();
    if bytes.len() != 5 || bytes[2] != b':' {
        return None;
    }
    let digit = |index: usize| {
        bytes[index]
            .is_ascii_digit()
            .then(|| u16::from(bytes[index] - b'0'))
    };
    let hour = digit(0)? * 10 + digit(1)?;
    let minute = digit(3)? * 10 + digit(4)?;
    (hour < 24 && minute < 60).then_some(hour * 60 + minute)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct LocalTime {
    date: (u16, u16, u16),
    minute: u16,
    second: u16,
}

#[cfg(windows)]
fn local_time() -> Option<LocalTime> {
    let mut now = unsafe { std::mem::zeroed() };
    unsafe { windows_sys::Win32::System::SystemInformation::GetLocalTime(&mut now) };
    Some(LocalTime {
        date: (now.wYear, now.wMonth, now.wDay),
        minute: now.wHour * 60 + now.wMinute,
        second: now.wSecond,
    })
}

/// Scheduled macros are refused before they are saved on other systems.
#[cfg(not(windows))]
fn local_time() -> Option<LocalTime> {
    None
}

enum Timer {
    Every {
        interval: Duration,
        due: Instant,
    },
    Daily {
        minute: u16,
        checked: Option<LocalTime>,
        handled_on: Option<(u16, u16, u16)>,
    },
}

struct Planned {
    macro_id: String,
    schedule: TriggerSchedule,
    timer: Timer,
}

/// A start whose time has come, or has passed without the app noticing.
#[derive(Debug, PartialEq, Eq)]
struct Due {
    macro_id: String,
    on_time: bool,
}

/// Returns whether the daily time came between two checks, and if so whether
/// it is still that time now.
fn daily_due(minute: u16, checked: LocalTime, now: LocalTime) -> Option<bool> {
    let passed = match now.date.cmp(&checked.date) {
        std::cmp::Ordering::Equal => checked.minute < minute && minute <= now.minute,
        std::cmp::Ordering::Greater => minute <= now.minute || checked.minute < minute,
        std::cmp::Ordering::Less => false,
    };
    passed.then_some(now.minute == minute && u64::from(now.second) <= LATE_LIMIT.as_secs())
}

#[derive(Default)]
struct Planner {
    planned: Vec<Planned>,
}

impl Planner {
    /// Keeps the timers of unchanged schedules, because saving any macro
    /// refreshes all of them.
    fn refresh(&mut self, macros: &[MacroProfile], now: Instant, local: Option<LocalTime>) {
        let mut previous = std::mem::take(&mut self.planned);
        for profile in macros {
            let TriggerSpec::Schedule { schedule } = &profile.trigger else {
                continue;
            };
            if let Some(index) = previous
                .iter()
                .position(|old| old.macro_id == profile.id && old.schedule == *schedule)
            {
                self.planned.push(previous.swap_remove(index));
                continue;
            }
            if validate_schedule(schedule).is_err() {
                continue;
            }
            let timer = match schedule {
                TriggerSchedule::Every { interval_ms } => {
                    let interval = Duration::from_millis(*interval_ms);
                    Timer::Every {
                        interval,
                        due: now + interval,
                    }
                }
                TriggerSchedule::Daily { time } => {
                    let Some(minute) = parse_time(time) else {
                        continue;
                    };
                    Timer::Daily {
                        minute,
                        checked: local,
                        handled_on: None,
                    }
                }
            };
            self.planned.push(Planned {
                macro_id: profile.id.clone(),
                schedule: schedule.clone(),
                timer,
            });
        }
    }

    fn restart_intervals(&mut self, now: Instant) {
        for planned in &mut self.planned {
            if let Timer::Every { interval, due } = &mut planned.timer {
                *due = now + *interval;
            }
        }
    }

    fn take_due(&mut self, now: Instant, local: Option<LocalTime>) -> Vec<Due> {
        let mut due_macros = Vec::new();
        for planned in &mut self.planned {
            let on_time = match &mut planned.timer {
                Timer::Every { interval, due } => {
                    let Some(late) = now.checked_duration_since(*due) else {
                        continue;
                    };
                    let on_time = late <= LATE_LIMIT;
                    *due = if on_time {
                        // Keep the rhythm unless this start was itself late.
                        (*due + *interval).max(now)
                    } else {
                        now + *interval
                    };
                    on_time
                }
                Timer::Daily {
                    minute,
                    checked,
                    handled_on,
                } => {
                    let Some(local) = local else {
                        continue;
                    };
                    let due = checked
                        .replace(local)
                        .and_then(|checked| daily_due(*minute, checked, local));
                    // A clock that is set back must not start it twice.
                    if due.is_none() || *handled_on == Some(local.date) {
                        continue;
                    }
                    if *minute <= local.minute {
                        *handled_on = Some(local.date);
                    }
                    due == Some(true)
                }
            };
            due_macros.push(Due {
                macro_id: planned.macro_id.clone(),
                on_time,
            });
        }
        due_macros
    }
}

/// Remembers a safety stop until the user allows schedules again. The file
/// keeps that decision when the app is restarted.
struct Pause {
    marker: PathBuf,
    marked: bool,
    allowed_epoch: u64,
}

impl Pause {
    fn open(marker: PathBuf, epoch: u64) -> Self {
        // An unreadable marker counts as a pause.
        let marked = marker.try_exists().unwrap_or(true);
        Self {
            marker,
            marked,
            allowed_epoch: epoch,
        }
    }

    fn is_paused(&self, epoch: u64) -> bool {
        self.marked || epoch != self.allowed_epoch
    }

    fn mark(&mut self) -> Result<(), String> {
        self.marked = true;
        fs::write(&self.marker, b"Scheduled macros are paused.\n").map_err(|error| {
            format!("scheduled macros are paused, but only until the app restarts: {error}")
        })
    }

    fn allow(&mut self, epoch: u64) -> Result<(), String> {
        match fs::remove_file(&self.marker) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
                return Err(format!("scheduled macros are still paused: {error}"));
            }
            _ => {}
        }
        self.marked = false;
        self.allowed_epoch = epoch;
        Ok(())
    }
}

struct ScheduleState {
    planner: Planner,
    pause: Pause,
    /// The latest skipped start of each macro that has not started since.
    skips: Vec<ScheduleSkip>,
    revision: u64,
}

#[derive(Clone)]
pub(crate) struct ScheduleRuntime {
    app: AppHandle,
    epoch: Arc<AtomicU64>,
    state: Arc<Mutex<ScheduleState>>,
}

impl ScheduleRuntime {
    /// `start` asks for a run, for the given emergency epoch only, and returns
    /// why it could not, if it could not.
    pub(crate) fn new(
        app: AppHandle,
        epoch: Arc<AtomicU64>,
        marker: PathBuf,
        start: impl Fn(&str, u64) -> Result<(), String> + Send + 'static,
    ) -> Self {
        let runtime = Self {
            app,
            state: Arc::new(Mutex::new(ScheduleState {
                planner: Planner::default(),
                pause: Pause::open(marker, epoch.load(Ordering::SeqCst)),
                skips: Vec::new(),
                revision: 0,
            })),
            epoch,
        };
        let worker = runtime.clone();
        thread::spawn(move || loop {
            thread::sleep(TICK);
            let epoch = worker.epoch.load(Ordering::SeqCst);
            let due = {
                let mut state = worker.state.lock();
                let due = state.planner.take_due(Instant::now(), local_time());
                if state.pause.is_paused(epoch) {
                    continue;
                }
                due
            };
            for Due { macro_id, on_time } in due {
                let result = if on_time {
                    start(&macro_id, epoch)
                } else {
                    Err("the computer was asleep or the app was not responding".into())
                };
                if let Err(reason) = result {
                    worker.skipped(&macro_id, reason);
                }
            }
        });
        runtime
    }

    pub(crate) fn refresh(&self, macros: &[MacroProfile]) {
        self.state
            .lock()
            .planner
            .refresh(macros, Instant::now(), local_time());
    }

    pub(crate) fn status(&self) -> ScheduleStatus {
        self.status_of(&self.state.lock())
    }

    fn status_of(&self, state: &ScheduleState) -> ScheduleStatus {
        ScheduleStatus {
            revision: state.revision,
            paused: state.pause.is_paused(self.epoch.load(Ordering::SeqCst)),
            skips: state.skips.clone(),
        }
    }

    fn changed(&self, state: &mut ScheduleState) {
        state.revision += 1;
        let _ = self.app.emit("schedule:status", self.status_of(state));
    }

    pub(crate) fn skipped(&self, macro_id: &str, reason: String) {
        let mut state = self.state.lock();
        state.skips.retain(|skip| skip.macro_id != macro_id);
        state.skips.push(ScheduleSkip {
            macro_id: macro_id.to_string(),
            reason,
            skipped_at: UtcTimestamp::now(),
        });
        self.changed(&mut state);
    }

    pub(crate) fn started(&self, macro_id: &str) {
        let mut state = self.state.lock();
        let before = state.skips.len();
        state.skips.retain(|skip| skip.macro_id != macro_id);
        if state.skips.len() != before {
            self.changed(&mut state);
        }
    }

    pub(crate) fn pause(&self) -> Result<(), String> {
        let mut state = self.state.lock();
        let result = state.pause.mark();
        self.changed(&mut state);
        result
    }

    pub(crate) fn allow(&self, epoch: u64) -> Result<ScheduleStatus, String> {
        let mut state = self.state.lock();
        state.pause.allow(epoch)?;
        state.planner.restart_intervals(Instant::now());
        state.skips.clear();
        self.changed(&mut state);
        Ok(self.status_of(&state))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scheduled(id: &str, schedule: TriggerSchedule) -> MacroProfile {
        let mut profile = MacroProfile::empty(id);
        profile.id = id.into();
        profile.trigger = TriggerSpec::Schedule { schedule };
        profile
    }

    fn every(id: &str, interval_ms: u64) -> MacroProfile {
        scheduled(id, TriggerSchedule::Every { interval_ms })
    }

    fn daily(id: &str, time: &str) -> MacroProfile {
        scheduled(id, TriggerSchedule::Daily { time: time.into() })
    }

    fn at(day: u16, minute: u16) -> Option<LocalTime> {
        Some(LocalTime {
            date: (2026, 12, day),
            minute,
            second: 0,
        })
    }

    fn on_time(due: Vec<Due>) -> Vec<String> {
        due.into_iter()
            .filter(|due| due.on_time)
            .map(|due| due.macro_id)
            .collect()
    }

    fn missed(due: Vec<Due>) -> usize {
        due.iter().filter(|due| !due.on_time).count()
    }

    fn seconds(value: u64) -> Duration {
        Duration::from_secs(value)
    }

    #[test]
    fn accepts_only_bounded_intervals_and_24_hour_times() {
        for interval_ms in [MIN_INTERVAL_MS, MAX_INTERVAL_MS] {
            assert!(validate_schedule(&TriggerSchedule::Every { interval_ms }).is_ok());
        }
        for interval_ms in [0, MIN_INTERVAL_MS - 1, MAX_INTERVAL_MS + 1, u64::MAX] {
            assert!(validate_schedule(&TriggerSchedule::Every { interval_ms }).is_err());
        }
        assert_eq!(parse_time("00:00"), Some(0));
        assert_eq!(parse_time("23:59"), Some(1439));
        for time in [
            "", "9:30", "24:00", "12:60", "12-30", "+1:30", "12:3a", "12:300",
        ] {
            assert_eq!(parse_time(time), None, "{time}");
        }
    }

    #[test]
    fn interval_waits_first_and_keeps_its_rhythm() {
        let start = Instant::now();
        let mut planner = Planner::default();
        planner.refresh(&[every("a", 10_000)], start, None);
        assert!(planner.take_due(start + seconds(9), None).is_empty());
        assert_eq!(on_time(planner.take_due(start + seconds(11), None)), ["a"]);
        assert!(planner.take_due(start + seconds(19), None).is_empty());
        assert_eq!(on_time(planner.take_due(start + seconds(20), None)), ["a"]);
    }

    #[test]
    fn interval_missed_during_sleep_is_not_started_late() {
        let start = Instant::now();
        let mut planner = Planner::default();
        planner.refresh(&[every("a", 10_000)], start, None);
        assert_eq!(missed(planner.take_due(start + seconds(3_600), None)), 1);
        assert!(planner.take_due(start + seconds(3_609), None).is_empty());
        assert_eq!(
            on_time(planner.take_due(start + seconds(3_610), None)),
            ["a"]
        );
    }

    #[test]
    fn saving_another_macro_keeps_the_timer_and_changing_the_schedule_resets_it() {
        let start = Instant::now();
        let mut planner = Planner::default();
        planner.refresh(&[every("a", 10_000)], start, None);
        planner.refresh(
            &[MacroProfile::empty("other"), every("a", 10_000)],
            start + seconds(9),
            None,
        );
        assert_eq!(on_time(planner.take_due(start + seconds(10), None)), ["a"]);
        planner.refresh(&[every("a", 5_000)], start + seconds(11), None);
        assert!(planner.take_due(start + seconds(15), None).is_empty());
        assert_eq!(on_time(planner.take_due(start + seconds(16), None)), ["a"]);
        planner.refresh(&[], start + seconds(17), None);
        assert!(planner.take_due(start + seconds(60), None).is_empty());
    }

    #[test]
    fn daily_time_starts_once_a_day_and_only_in_its_minute() {
        let now = Instant::now();
        let mut planner = Planner::default();
        planner.refresh(&[daily("a", "09:30")], now, at(1, 569));
        assert!(planner.take_due(now, at(1, 569)).is_empty());
        assert_eq!(on_time(planner.take_due(now, at(1, 570))), ["a"]);
        assert!(planner.take_due(now, at(1, 570)).is_empty());
        assert_eq!(missed(planner.take_due(now, at(2, 600))), 1);
        assert!(planner.take_due(now, at(2, 601)).is_empty());
        assert_eq!(on_time(planner.take_due(now, at(3, 570))), ["a"]);
    }

    #[test]
    fn daily_time_set_during_its_minute_waits_until_tomorrow() {
        let now = Instant::now();
        let mut planner = Planner::default();
        planner.refresh(&[daily("a", "09:30")], now, at(1, 570));
        assert!(planner.take_due(now, at(1, 570)).is_empty());
        assert_eq!(on_time(planner.take_due(now, at(2, 570))), ["a"]);
    }

    #[test]
    fn daily_time_missed_during_sleep_is_reported_and_not_started_late() {
        let late_in_minute = Some(LocalTime {
            second: 45,
            ..at(1, 570).unwrap()
        });
        // Woke later in the same minute, the next morning before the time, and
        // the next day after it.
        for woke in [late_in_minute, at(2, 100), at(2, 600)] {
            let now = Instant::now();
            let mut planner = Planner::default();
            planner.refresh(&[daily("a", "09:30")], now, at(1, 540));
            assert!(planner.take_due(now, at(1, 541)).is_empty());
            assert_eq!(missed(planner.take_due(now, woke)), 1, "{woke:?}");
            assert!(planner.take_due(now, woke).is_empty());
            assert_eq!(on_time(planner.take_due(now, at(3, 570))), ["a"]);
        }
    }

    #[test]
    fn clock_set_back_does_not_start_twice_in_a_day() {
        let now = Instant::now();
        let mut planner = Planner::default();
        planner.refresh(&[daily("a", "01:30")], now, at(1, 80));
        assert_eq!(on_time(planner.take_due(now, at(1, 90))), ["a"]);
        assert!(planner.take_due(now, at(1, 60)).is_empty());
        assert!(planner.take_due(now, at(1, 90)).is_empty());
    }

    #[test]
    fn schedules_due_together_are_all_returned() {
        let start = Instant::now();
        let mut planner = Planner::default();
        planner.refresh(&[every("a", 10_000), every("b", 5_000)], start, None);
        planner.restart_intervals(start);
        assert_eq!(on_time(planner.take_due(start + seconds(5), None)), ["b"]);
        assert_eq!(
            on_time(planner.take_due(start + seconds(10), None)),
            ["a", "b"]
        );
    }

    #[test]
    fn invalid_stored_schedule_never_starts() {
        let now = Instant::now();
        let mut planner = Planner::default();
        planner.refresh(&[every("a", 0), daily("b", "99:99")], now, at(1, 0));
        assert!(planner.planned.is_empty());
    }

    #[test]
    fn allowing_schedules_restarts_the_interval() {
        let start = Instant::now();
        let mut planner = Planner::default();
        planner.refresh(&[every("a", 10_000)], start, None);
        planner.restart_intervals(start + seconds(9));
        assert!(planner.take_due(start + seconds(18), None).is_empty());
        assert_eq!(on_time(planner.take_due(start + seconds(19), None)), ["a"]);
    }

    #[test]
    fn safety_stop_pauses_until_allowed_even_after_a_restart() {
        let marker =
            std::env::temp_dir().join(format!("amc-schedule-pause-{}", uuid::Uuid::new_v4()));
        let mut pause = Pause::open(marker.clone(), 0);
        assert!(!pause.is_paused(0));
        // The new epoch pauses before the marker is written.
        assert!(pause.is_paused(1));
        pause.mark().unwrap();

        let mut restarted = Pause::open(marker.clone(), 0);
        assert!(restarted.is_paused(0));
        restarted.allow(0).unwrap();
        assert!(!restarted.is_paused(0));
        // A stop after the permission pauses again.
        assert!(restarted.is_paused(1));
        assert!(!Pause::open(marker, 0).is_paused(0));
    }
}
