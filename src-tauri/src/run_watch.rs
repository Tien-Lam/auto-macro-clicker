//! What a run is doing, for the user to see, and where the run waits while the
//! user looks at this app.
use std::{
    collections::{HashMap, VecDeque},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::Instant,
};

use parking_lot::Mutex;
use serde::Serialize;

/// The latest events of a run that are kept for the user.
const KEPT_EVENTS: usize = 60;

/// Which window has the keyboard, as seen from a run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(windows), allow(dead_code))] // Only Windows is asked.
pub(crate) enum Front {
    /// A window of this app. Input would land here or stop the run.
    ThisApp,
    /// The chosen window, or any other app when no window is chosen.
    Target,
    /// Another app, the taskbar or another way to switch apps when no window is
    /// chosen, or none while Windows is changing it.
    Elsewhere,
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum RunEventKind {
    Step,
    /// A condition was checked before the step. The step itself may be skipped.
    Check,
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct LoopPass {
    pub pass: u32,
    pub count: u32,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RunEvent {
    pub kind: RunEventKind,
    pub step_id: String,
    /// The repeats around the step, outermost first.
    pub passes: Vec<LoopPass>,
    /// Which time the whole macro runs, from 1.
    pub run: u64,
    /// Time since the start of the run, without the start delay.
    pub at_ms: u64,
}

#[derive(Debug, Clone, Serialize, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RunProgress {
    pub macro_id: Option<String>,
    /// Counts up with every run, so that two runs of one macro differ.
    pub run_id: u64,
    /// Set while the start delay counts down.
    pub starts_in_ms: Option<u64>,
    /// How many times the macro has played all its steps.
    pub completed_runs: u64,
    /// The latest events, oldest first. The last one is where the run is.
    pub events: Vec<RunEvent>,
    /// How often each step was reached.
    pub step_counts: HashMap<String, u64>,
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum RunOutcome {
    /// It played to its end, its number of runs or its time limit.
    Finished,
    /// The user stopped it, or let go of the key that held it.
    Stopped,
    /// A condition in the macro chose to stop it.
    StoppedByCheck,
    Failed,
}

/// Sent once when a run is over and every input was let go.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RunEnded {
    pub outcome: RunOutcome,
    pub error: Option<String>,
    /// False when a key or button could not be let go.
    pub inputs_released: bool,
    pub progress: RunProgress,
}

#[derive(Default)]
struct Watched {
    progress: RunProgress,
    events: VecDeque<RunEvent>,
    started: Option<Instant>,
    starts_at: Option<Instant>,
    stopped_by_check: bool,
}

/// Shared by the running thread, which writes, and the commands, which read.
#[derive(Clone, Default)]
pub(crate) struct RunWatch {
    state: Arc<Mutex<Watched>>,
    /// The user asked to go back to the chosen window and carry on.
    carry_on: Arc<AtomicBool>,
}

impl RunWatch {
    pub(crate) fn begin(&self, macro_id: &str) {
        let mut state = self.state.lock();
        let run_id = state.progress.run_id + 1;
        *state = Watched {
            progress: RunProgress {
                macro_id: Some(macro_id.to_string()),
                run_id,
                ..RunProgress::default()
            },
            ..Watched::default()
        };
        self.carry_on.store(false, Ordering::SeqCst);
    }

    pub(crate) fn starts_in(&self, delay: std::time::Duration) {
        self.state.lock().starts_at = Instant::now().checked_add(delay);
    }

    pub(crate) fn started(&self) {
        let mut state = self.state.lock();
        state.starts_at = None;
        state.started = Some(Instant::now());
    }

    pub(crate) fn arrived(&self, kind: RunEventKind, step_id: &str, passes: Vec<LoopPass>) {
        let mut state = self.state.lock();
        let at_ms = state
            .started
            .map_or(0, |started| started.elapsed().as_millis() as u64);
        let run = state.progress.completed_runs + 1;
        if kind == RunEventKind::Step {
            *state
                .progress
                .step_counts
                .entry(step_id.to_string())
                .or_default() += 1;
        }
        if state.events.len() == KEPT_EVENTS {
            state.events.pop_front();
        }
        state.events.push_back(RunEvent {
            kind,
            step_id: step_id.to_string(),
            passes,
            run,
            at_ms,
        });
    }

    pub(crate) fn completed_run(&self) {
        self.state.lock().progress.completed_runs += 1;
    }

    pub(crate) fn stopped_by_check(&self) {
        self.state.lock().stopped_by_check = true;
    }

    pub(crate) fn was_stopped_by_check(&self) -> bool {
        self.state.lock().stopped_by_check
    }

    pub(crate) fn progress(&self) -> RunProgress {
        let state = self.state.lock();
        RunProgress {
            events: state.events.iter().cloned().collect(),
            starts_in_ms: state
                .starts_at
                .map(|at| at.saturating_duration_since(Instant::now()).as_millis() as u64),
            ..state.progress.clone()
        }
    }

    pub(crate) fn ask_to_carry_on(&self) {
        self.carry_on.store(true, Ordering::SeqCst);
    }

    /// Whether the user asked, which counts once.
    pub(crate) fn take_carry_on(&self) -> bool {
        self.carry_on.swap(false, Ordering::SeqCst)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn progress_keeps_the_latest_events_and_counts_every_step() {
        let watch = RunWatch::default();
        watch.begin("macro");
        watch.started();
        for index in 0..KEPT_EVENTS + 5 {
            watch.arrived(RunEventKind::Step, &format!("step-{}", index % 2), vec![]);
        }
        watch.completed_run();
        watch.arrived(RunEventKind::Check, "step-0", vec![]);

        let progress = watch.progress();
        assert_eq!(progress.events.len(), KEPT_EVENTS);
        let last = progress.events.last().unwrap();
        assert_eq!((last.kind, last.run), (RunEventKind::Check, 2));
        assert_eq!(progress.step_counts["step-0"], 33, "a check is not a step");
        assert_eq!(progress.step_counts["step-1"], 32);
        assert_eq!(progress.completed_runs, 1);
    }

    #[test]
    fn the_end_of_a_run_matches_the_shared_ipc_contract() {
        let ended = RunEnded {
            outcome: RunOutcome::StoppedByCheck,
            error: None,
            inputs_released: true,
            progress: RunProgress {
                macro_id: Some("macro-1".into()),
                run_id: 3,
                starts_in_ms: None,
                completed_runs: 1,
                events: vec![RunEvent {
                    kind: RunEventKind::Check,
                    step_id: "step-1".into(),
                    passes: vec![LoopPass { pass: 2, count: 5 }],
                    run: 2,
                    at_ms: 1_250,
                }],
                step_counts: HashMap::from([("step-1".to_string(), 7)]),
            },
        };
        let contract: serde_json::Value = serde_json::from_str(include_str!(
            "../tests/fixtures/ipc-run-ended-contract.json"
        ))
        .unwrap();
        assert_eq!(serde_json::to_value(ended).unwrap(), contract);
    }

    #[test]
    fn a_new_run_starts_empty_and_forgets_an_old_request_to_carry_on() {
        let watch = RunWatch::default();
        watch.begin("first");
        watch.arrived(RunEventKind::Step, "a", vec![]);
        watch.stopped_by_check();
        watch.ask_to_carry_on();
        let first = watch.progress().run_id;

        watch.begin("second");
        let progress = watch.progress();
        assert!(progress.events.is_empty() && progress.step_counts.is_empty());
        assert_eq!(progress.macro_id.as_deref(), Some("second"));
        assert_ne!(progress.run_id, first);
        assert!(!watch.was_stopped_by_check());
        assert!(!watch.take_carry_on());
    }

    #[test]
    fn the_start_delay_is_shown_until_the_run_starts() {
        let watch = RunWatch::default();
        watch.begin("macro");
        watch.starts_in(std::time::Duration::from_secs(5));
        assert!(watch.progress().starts_in_ms.is_some_and(|ms| ms > 4_000));
        watch.started();
        assert_eq!(watch.progress().starts_in_ms, None);
    }
}
