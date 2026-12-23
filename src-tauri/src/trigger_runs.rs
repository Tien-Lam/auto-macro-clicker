//! Tracks the runs that a trigger asked for, from the moment a key, button or
//! schedule fires until `play_macro` has started or refused the run.
//!
//! The renderer starts the run, so a second press or a release can arrive
//! before it does. Each run has an `ended` flag that is also the playback
//! cancel flag, so ending it works before, during and after the start.

#[cfg(any(windows, test))]
use std::collections::VecDeque;
use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::{Duration, Instant},
};

use parking_lot::Mutex;

/// A start that waited longer than this is refused, so that a delayed event can
/// never act like a queued run.
const START_LIMIT: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RunKind {
    Toggle,
    Hold,
    Schedule,
}

/// What a press found, decided in the same step that stops a running macro.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PlaybackAtPress {
    /// Nothing runs, or another macro does and the start will be refused.
    CanAsk,
    /// This macro was running and has now been told to stop.
    StoppedThis,
    /// A run is still ending.
    Stopping,
}

struct RequestedRun {
    id: u64,
    macro_id: String,
    kind: RunKind,
    fired_at: Instant,
    starting: bool,
    ended: Arc<AtomicBool>,
}

impl RequestedRun {
    fn is_waiting_too_long(&self, now: Instant) -> bool {
        self.kind != RunKind::Hold
            && !self.starting
            && now.saturating_duration_since(self.fired_at) > START_LIMIT
    }
}

#[derive(Default)]
struct Inner {
    last_id: u64,
    requested: Vec<RequestedRun>,
    holds: Vec<Arc<AtomicBool>>,
}

impl Inner {
    fn add(&mut self, macro_id: &str, kind: RunKind, now: Instant) -> (u64, Arc<AtomicBool>) {
        self.last_id += 1;
        let ended = Arc::new(AtomicBool::new(false));
        self.requested.push(RequestedRun {
            id: self.last_id,
            macro_id: macro_id.to_string(),
            kind,
            fired_at: now,
            starting: false,
            ended: ended.clone(),
        });
        (self.last_id, ended)
    }

    fn drop_old(&mut self, now: Instant) {
        self.requested.retain(|run| {
            !run.is_waiting_too_long(now)
                && (run.starting || run.kind != RunKind::Hold || !run.ended.load(Ordering::SeqCst))
        });
    }
}

#[derive(Clone, Default)]
pub(crate) struct TriggerRuns {
    inner: Arc<Mutex<Inner>>,
}

pub(crate) enum RunClaim {
    Ready(StartingRun),
    /// The key was released or pressed again before the run started.
    Ended,
    Expired(RunKind),
}

/// Keeps a run known until its start has succeeded or failed. Without this, a
/// second press between the two would ask for another run.
pub(crate) struct StartingRun {
    runs: TriggerRuns,
    id: u64,
    pub(crate) kind: RunKind,
    pub(crate) ended: Arc<AtomicBool>,
}

impl Drop for StartingRun {
    fn drop(&mut self) {
        self.runs
            .inner
            .lock()
            .requested
            .retain(|run| run.id != self.id);
    }
}

impl TriggerRuns {
    /// Returns the ID of the run to ask for, or `None` when the press stopped
    /// a run or came while one was stopping.
    pub(crate) fn press_toggle(
        &self,
        macro_id: &str,
        now: Instant,
        playback: impl FnOnce() -> PlaybackAtPress,
    ) -> Option<u64> {
        let mut inner = self.inner.lock();
        inner.drop_old(now);
        if let Some(index) = inner
            .requested
            .iter()
            .position(|run| run.macro_id == macro_id && run.kind != RunKind::Hold)
        {
            inner.requested[index].ended.store(true, Ordering::SeqCst);
            if !inner.requested[index].starting {
                inner.requested.remove(index);
            }
            return None;
        }
        (playback() == PlaybackAtPress::CanAsk).then(|| inner.add(macro_id, RunKind::Toggle, now).0)
    }

    /// Returns the run to ask for and the flag to set when the key is released.
    pub(crate) fn press_hold(
        &self,
        macro_id: &str,
        now: Instant,
        playback: impl FnOnce() -> PlaybackAtPress,
    ) -> Option<(u64, Arc<AtomicBool>)> {
        let mut inner = self.inner.lock();
        inner.drop_old(now);
        if playback() != PlaybackAtPress::CanAsk {
            return None;
        }
        let (id, ended) = inner.add(macro_id, RunKind::Hold, now);
        inner.holds.retain(|hold| !hold.load(Ordering::SeqCst));
        inner.holds.push(ended.clone());
        Some((id, ended))
    }

    /// Returns `None` while any other start is still being handled.
    pub(crate) fn request_scheduled(&self, macro_id: &str, now: Instant) -> Option<u64> {
        let mut inner = self.inner.lock();
        inner.drop_old(now);
        inner
            .requested
            .is_empty()
            .then(|| inner.add(macro_id, RunKind::Schedule, now).0)
    }

    pub(crate) fn end_holds(&self) {
        for hold in self.inner.lock().holds.drain(..) {
            hold.store(true, Ordering::SeqCst);
        }
    }

    pub(crate) fn claim(&self, id: u64, macro_id: &str, now: Instant) -> RunClaim {
        let mut inner = self.inner.lock();
        let Some(index) = inner
            .requested
            .iter()
            .position(|run| run.id == id && run.macro_id == macro_id && !run.starting)
        else {
            return RunClaim::Ended;
        };
        if inner.requested[index].is_waiting_too_long(now) {
            return RunClaim::Expired(inner.requested.remove(index).kind);
        }
        if inner.requested[index].ended.load(Ordering::SeqCst) {
            inner.requested.remove(index);
            return RunClaim::Ended;
        }
        let run = &mut inner.requested[index];
        run.starting = true;
        RunClaim::Ready(StartingRun {
            runs: self.clone(),
            id,
            kind: run.kind,
            ended: run.ended.clone(),
        })
    }
}

/// Follows the keys of hotkeys that need to know when they are released.
#[cfg(any(windows, test))]
#[derive(Default)]
pub(crate) struct HeldHotkeys {
    held: Vec<(u32, Arc<AtomicBool>)>,
}

#[cfg(any(windows, test))]
impl HeldHotkeys {
    pub(crate) fn hold(&mut self, vk: u32, ended: Arc<AtomicBool>) {
        self.held.push((vk, ended));
    }

    pub(crate) fn update(&mut self, is_down: impl Fn(u32) -> bool) {
        self.held.retain(|(vk, ended)| {
            if !is_down(*vk) {
                ended.store(true, Ordering::SeqCst);
            }
            !ended.load(Ordering::SeqCst)
        });
    }

    #[cfg(windows)]
    pub(crate) fn end_all(&mut self) {
        for (_, ended) in self.held.drain(..) {
            ended.store(true, Ordering::SeqCst);
        }
    }
}

/// A key and the exact modifiers of a hotkey, as `MOD_` bits.
#[cfg(any(windows, test))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct HotkeyKeys {
    pub(crate) vk: u32,
    pub(crate) modifiers: u32,
}

/// Longer than the longest keyboard repeat delay, which is about one second.
#[cfg(any(windows, test))]
const REPEAT_LIMIT: Duration = Duration::from_millis(1_100);

/// How long Windows' key state can lag behind a press that the key watch saw.
#[cfg(any(windows, test))]
const KEY_STATE_DELAY: Duration = Duration::from_millis(100);

/// How far apart Windows and the key watch can report the same press.
#[cfg(any(windows, test))]
const SAME_PRESS_MS: u32 = 150;

/// More presses than can wait to be read.
#[cfg(any(windows, test))]
const MAX_REPORTED: usize = 32;

/// Decides which hotkey reports are new presses. `MOD_NOREPEAT` is not enough,
/// because Windows reports a held key as new once a macro has sent another key.
#[cfg(any(windows, test))]
#[derive(Default)]
pub(crate) struct HotkeyPresses {
    /// Keys that must be released before they count again. Until the given time,
    /// Windows can say that the key is up although the user still holds it.
    waiting: Vec<(u32, Option<Instant>)>,
    /// Hotkeys that the key watch reports itself. Windows does not report them
    /// while a macro holds a modifier that they do not have.
    watched: Vec<HotkeyKeys>,
    watched_presses: Vec<(HotkeyKeys, u32)>,
    /// The latest presses that the key watch reported.
    reported: VecDeque<(u32, u32)>,
    /// Keys that were kept from Windows and that the user still holds.
    kept: Vec<u32>,
}

#[cfg(any(windows, test))]
impl HotkeyPresses {
    pub(crate) const fn new() -> Self {
        Self {
            waiting: Vec::new(),
            watched: Vec::new(),
            watched_presses: Vec::new(),
            reported: VecDeque::new(),
            kept: Vec::new(),
        }
    }

    pub(crate) fn watch(&mut self, hotkeys: Vec<HotkeyKeys>) {
        self.watched = hotkeys;
        self.watched_presses.clear();
    }

    /// Returns whether a press that Windows reported is a new one.
    pub(crate) fn accept(&mut self, vk: u32, message_time: u32) -> bool {
        let already_reported = self.reported.iter().any(|(reported, time)| {
            // The two clocks can differ by one tick.
            *reported == vk && message_time.wrapping_sub(time.wrapping_sub(16)) < SAME_PRESS_MS
        });
        if already_reported || self.is_waiting(vk) {
            return false;
        }
        self.waiting.push((vk, None));
        true
    }

    /// Handles a key that the user pressed or repeated during playback. Returns
    /// whether to keep it from other apps, because Windows will not take it as a
    /// hotkey.
    pub(crate) fn on_user_down(
        &mut self,
        keys: HotkeyKeys,
        windows_modifiers: u32,
        time: u32,
        now: Instant,
    ) -> bool {
        if !self.watched.contains(&keys) {
            return false;
        }
        let keep = windows_modifiers != keys.modifiers;
        if !self.is_waiting(keys.vk) {
            self.waiting.push((keys.vk, Some(now + KEY_STATE_DELAY)));
            self.watched_presses.push((keys, time));
            self.reported.truncate(MAX_REPORTED - 1);
            self.reported.push_front((keys.vk, time));
        }
        if keep {
            // Windows does not learn that a kept key is down.
            self.distrust_key_state(keys.vk, now);
            if !self.kept.contains(&keys.vk) {
                self.kept.push(keys.vk);
            }
        }
        keep
    }

    pub(crate) fn on_user_release(&mut self, vk: u32) {
        self.waiting.retain(|(waiting, _)| *waiting != vk);
        self.kept.retain(|kept| *kept != vk);
    }

    pub(crate) fn has_kept_key(&self) -> bool {
        !self.kept.is_empty()
    }

    #[cfg(windows)]
    pub(crate) fn forget_kept_keys(&mut self) {
        self.kept.clear();
    }

    /// A macro that sends a key also changes what Windows says about a key that
    /// the user still holds.
    pub(crate) fn distrust_key_state(&mut self, vk: u32, now: Instant) {
        for (waiting, until) in &mut self.waiting {
            if *waiting == vk {
                *until = Some(now + REPEAT_LIMIT);
            }
        }
    }

    pub(crate) fn take_watched_presses(&mut self) -> Vec<(HotkeyKeys, u32)> {
        std::mem::take(&mut self.watched_presses)
    }

    /// Makes these keys count again only after they have been released.
    pub(crate) fn require_release(&mut self, keys: impl Iterator<Item = u32>) {
        for vk in keys {
            if !self.is_waiting(vk) {
                self.waiting.push((vk, None));
            }
        }
    }

    pub(crate) fn update(&mut self, now: Instant, is_down: impl Fn(u32) -> bool) {
        self.waiting
            .retain(|(vk, until)| is_down(*vk) || until.is_some_and(|until| now < until));
    }

    fn is_waiting(&self, vk: u32) -> bool {
        self.waiting.iter().any(|(waiting, _)| *waiting == vk)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn idle() -> PlaybackAtPress {
        PlaybackAtPress::CanAsk
    }

    fn ready(claim: RunClaim) -> StartingRun {
        match claim {
            RunClaim::Ready(run) => run,
            RunClaim::Ended => panic!("the run had ended"),
            RunClaim::Expired(_) => panic!("the run had expired"),
        }
    }

    #[test]
    fn second_press_before_the_start_cancels_it() {
        let runs = TriggerRuns::default();
        let now = Instant::now();
        let id = runs.press_toggle("a", now, idle).unwrap();
        assert_eq!(runs.press_toggle("a", now, idle), None);
        assert!(matches!(runs.claim(id, "a", now), RunClaim::Ended));
        assert!(runs.press_toggle("a", now, idle).is_some());
    }

    #[test]
    fn second_press_while_starting_ends_that_run() {
        let runs = TriggerRuns::default();
        let now = Instant::now();
        let id = runs.press_toggle("a", now, idle).unwrap();
        let starting = ready(runs.claim(id, "a", now));
        assert_eq!(runs.press_toggle("a", now, idle), None);
        assert_eq!(runs.press_toggle("a", now, idle), None);
        assert!(starting.ended.load(Ordering::SeqCst));
    }

    #[test]
    fn press_during_stopping_or_a_stop_never_asks_for_a_run() {
        let runs = TriggerRuns::default();
        let now = Instant::now();
        for state in [PlaybackAtPress::Stopping, PlaybackAtPress::StoppedThis] {
            assert_eq!(runs.press_toggle("a", now, || state), None);
            assert!(runs.press_hold("a", now, || state).is_none());
        }
        assert!(runs.inner.lock().requested.is_empty());
    }

    #[test]
    fn failed_start_does_not_swallow_the_next_press() {
        let runs = TriggerRuns::default();
        let now = Instant::now();
        let id = runs.press_toggle("a", now, idle).unwrap();
        drop(ready(runs.claim(id, "a", now)));
        assert!(runs.press_toggle("a", now, idle).is_some());
    }

    #[test]
    fn release_or_refresh_ends_a_hold_before_and_after_it_starts() {
        let runs = TriggerRuns::default();
        let now = Instant::now();
        let (id, ended) = runs.press_hold("a", now, idle).unwrap();
        ended.store(true, Ordering::SeqCst);
        assert!(matches!(runs.claim(id, "a", now), RunClaim::Ended));

        let (id, _) = runs.press_hold("a", now, idle).unwrap();
        let ended = ready(runs.claim(id, "a", now)).ended.clone();
        runs.end_holds();
        assert!(ended.load(Ordering::SeqCst));
    }

    #[test]
    fn refresh_leaves_a_run_that_was_not_held() {
        let runs = TriggerRuns::default();
        let now = Instant::now();
        let id = runs.press_toggle("a", now, idle).unwrap();
        runs.end_holds();
        assert!(!ready(runs.claim(id, "a", now)).ended.load(Ordering::SeqCst));
    }

    #[test]
    fn delayed_scheduled_start_is_refused_instead_of_queued() {
        let runs = TriggerRuns::default();
        let now = Instant::now();
        let id = runs.request_scheduled("a", now).unwrap();
        assert_eq!(runs.request_scheduled("b", now), None);
        let late = now + START_LIMIT + Duration::from_millis(1);
        assert!(matches!(
            runs.claim(id, "a", late),
            RunClaim::Expired(RunKind::Schedule)
        ));
        assert!(runs.request_scheduled("b", late).is_some());
    }

    #[test]
    fn a_run_can_be_claimed_once_and_only_for_its_macro() {
        let runs = TriggerRuns::default();
        let now = Instant::now();
        let id = runs.press_toggle("a", now, idle).unwrap();
        assert!(matches!(runs.claim(id, "b", now), RunClaim::Ended));
        let _starting = ready(runs.claim(id, "a", now));
        assert!(matches!(runs.claim(id, "a", now), RunClaim::Ended));
    }

    #[test]
    fn hotkey_release_ends_the_hold() {
        let mut keys = HeldHotkeys::default();
        let ended = Arc::new(AtomicBool::new(false));
        keys.hold(0x75, ended.clone());
        keys.update(|_| true);
        assert!(!ended.load(Ordering::SeqCst));
        keys.update(|_| false);
        assert!(ended.load(Ordering::SeqCst));
    }

    const F20: HotkeyKeys = HotkeyKeys {
        vk: 0x83,
        modifiers: 0,
    };
    const SHIFT: u32 = 4;

    fn watching_f20() -> HotkeyPresses {
        let mut presses = HotkeyPresses::new();
        presses.watch(vec![F20]);
        presses
    }

    #[test]
    fn repeats_of_a_held_key_are_not_new_presses() {
        let mut presses = HotkeyPresses::new();
        let now = Instant::now();
        assert!(presses.accept(F20.vk, 1_000));
        presses.update(now, |_| true);
        assert!(!presses.accept(F20.vk, 1_500));
        assert!(presses.accept(F20.vk + 1, 1_500));
        presses.update(now, |_| false);
        assert!(presses.accept(F20.vk, 1_600));
    }

    #[test]
    fn key_held_through_a_refresh_or_a_stop_must_be_released_first() {
        let mut presses = HotkeyPresses::new();
        let now = Instant::now();
        presses.require_release([F20.vk].into_iter());
        assert!(!presses.accept(F20.vk, 1_000));
        presses.update(now, |_| false);
        assert!(presses.accept(F20.vk, 2_000));
    }

    #[test]
    fn a_macro_that_sends_a_held_key_does_not_release_it() {
        let mut presses = HotkeyPresses::new();
        let now = Instant::now();
        assert!(presses.accept(F20.vk, 1_000));
        presses.distrust_key_state(F20.vk, now);
        presses.update(now, |_| false);
        assert!(!presses.accept(F20.vk, 1_600));
        presses.on_user_release(F20.vk);
        assert!(presses.accept(F20.vk, 1_700));

        presses.distrust_key_state(F20.vk, now);
        presses.update(now + REPEAT_LIMIT, |_| false);
        assert!(presses.accept(F20.vk, 3_000));
    }

    #[test]
    fn watched_press_counts_once_when_windows_reports_it_too() {
        let mut presses = watching_f20();
        let now = Instant::now();
        assert!(!presses.on_user_down(F20, 0, 1_000, now));
        assert_eq!(presses.take_watched_presses(), [(F20, 1_000)]);
        // Windows' key state can still be old here.
        presses.update(now, |_| false);
        assert!(!presses.on_user_down(F20, 0, 1_050, now));
        presses.on_user_release(F20.vk);
        assert!(!presses.accept(F20.vk, 1_001));
        assert!(presses.take_watched_presses().is_empty());

        // Two presses can wait before Windows' reports of them are read.
        assert!(!presses.on_user_down(F20, 0, 1_200, now));
        presses.on_user_release(F20.vk);
        assert!(!presses.accept(F20.vk, 1_001));
        assert!(!presses.accept(F20.vk, 1_201));
        assert!(presses.accept(F20.vk, 1_400));
    }

    #[test]
    fn hotkey_works_while_a_macro_holds_another_modifier() {
        let mut presses = watching_f20();
        let now = Instant::now();
        assert!(presses.on_user_down(F20, SHIFT, 1_000, now));
        assert!(presses.on_user_down(F20, SHIFT, 1_500, now));
        assert_eq!(presses.take_watched_presses(), [(F20, 1_000)]);
        // The next repeat reaches Windows once the macro has ended.
        presses.update(now, |_| false);
        assert!(!presses.accept(F20.vk, 1_530));
        assert!(presses.has_kept_key());
        presses.on_user_release(F20.vk);
        assert!(!presses.has_kept_key());
        assert!(presses.accept(F20.vk, 1_700));

        let user_holds_shift = HotkeyKeys {
            modifiers: SHIFT,
            ..F20
        };
        assert!(!presses.on_user_down(user_holds_shift, SHIFT, 2_000, now));
    }
}
