//! Tracks the runs that a trigger asked for, from the moment a key, button or
//! schedule fires until `play_macro` has started or refused the run.
//!
//! The renderer starts the run, so a second press or a release can arrive
//! before it does. Each run has an `ended` flag that is also the playback
//! cancel flag, so ending it works before, during and after the start.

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
    /// Keys that were already down when their hotkey was registered. Windows
    /// can report their next repeat as a new press.
    ignored_until_released: Vec<u32>,
}

#[cfg(any(windows, test))]
impl HeldHotkeys {
    pub(crate) fn registered(
        &mut self,
        keys: impl Iterator<Item = u32>,
        is_down: impl Fn(u32) -> bool,
    ) {
        self.end_all();
        self.ignored_until_released = keys.filter(|vk| is_down(*vk)).collect();
    }

    pub(crate) fn accepts_press(&self, vk: u32) -> bool {
        !self.ignored_until_released.contains(&vk)
    }

    pub(crate) fn hold(&mut self, vk: u32, ended: Arc<AtomicBool>) {
        self.held.push((vk, ended));
    }

    pub(crate) fn update(&mut self, is_down: impl Fn(u32) -> bool) {
        self.ignored_until_released.retain(|vk| is_down(*vk));
        self.held.retain(|(vk, ended)| {
            if !is_down(*vk) {
                ended.store(true, Ordering::SeqCst);
            }
            !ended.load(Ordering::SeqCst)
        });
    }

    pub(crate) fn end_all(&mut self) {
        for (_, ended) in self.held.drain(..) {
            ended.store(true, Ordering::SeqCst);
        }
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

    #[test]
    fn key_held_through_a_refresh_is_ignored_until_released() {
        let mut keys = HeldHotkeys::default();
        let ended = Arc::new(AtomicBool::new(false));
        keys.hold(0x75, ended.clone());
        keys.registered([0x75, 0x76].into_iter(), |vk| vk == 0x75);
        assert!(ended.load(Ordering::SeqCst));
        assert!(!keys.accepts_press(0x75));
        assert!(keys.accepts_press(0x76));
        keys.update(|_| false);
        assert!(keys.accepts_press(0x75));
    }
}
