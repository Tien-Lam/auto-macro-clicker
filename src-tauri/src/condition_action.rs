//! What a condition does with its answer besides branching: wait for it, and
//! use the matched place for the attached mouse action.
use crate::{
    detectors::{Detection, Detector},
    model::InputStep,
    variables::validate_name,
    visual::{Outcome, Rect, Rule},
};
use serde::{Deserialize, Serialize};
use std::{
    thread,
    time::{Duration, Instant},
};

const MIN_INTERVAL_MS: u32 = 50;
const MAX_WAIT_MS: u32 = 86_400_000;
const MAX_OFFSET: i32 = 32_767;
/// How long a stop request can go unnoticed between two checks.
const STOP_POLL: Duration = Duration::from_millis(15);

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) enum WaitUntil {
    Match,
    NoMatch,
}

/// Check again and again until the answer is the wanted one.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Wait {
    pub until: WaitUntil,
    pub timeout_ms: u32,
    /// Pause between the end of one check and the start of the next.
    pub interval_ms: u32,
    pub on_timeout: Outcome,
}

/// Use the centre of the match, moved by this offset, instead of the position
/// stored in the attached mouse action.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct MatchPosition {
    pub offset_x: i32,
    pub offset_y: i32,
}
impl MatchPosition {
    fn point(&self, place: &Rect) -> Result<(i32, i32), String> {
        let axis = |start: i32, size: u32, offset: i32| {
            i32::try_from(i64::from(start) + i64::from(size / 2) + i64::from(offset))
                .map_err(|_| "the matched place is outside coordinate limits".to_string())
        };
        Ok((
            axis(place.x, place.width, self.offset_x)?,
            axis(place.y, place.height, self.offset_y)?,
        ))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Decision {
    pub outcome: Outcome,
    /// Where the attached mouse action goes instead of its stored position.
    pub position: Option<(i32, i32)>,
    /// Skipping a press also skips the rest of its click.
    pub skip_whole_click: bool,
    /// What the deciding check read, for a variable to keep.
    pub reading: Option<String>,
}
impl From<Outcome> for Decision {
    fn from(outcome: Outcome) -> Self {
        Self {
            outcome,
            position: None,
            skip_whole_click: false,
            reading: None,
        }
    }
}

/// How far apart, in pixels, two presses can be and still be one double-click.
const SAME_SPOT: u32 = 4;
/// The longest time between two presses of one double-click.
const DOUBLE_CLICK_MS: u64 = 500;

/// The last step of the click that the press at `start` begins: its release, or
/// that of the last press that quickly repeats it on the same spot, as in a
/// recorded double-click. `delay_ms` is the time a step takes before its input. None when no release follows.
pub(crate) fn click_end(
    steps: &[&InputStep],
    start: usize,
    has_condition: &dyn Fn(&InputStep) -> bool,
    delay_ms: &dyn Fn(&InputStep) -> u64,
) -> Option<usize> {
    let InputStep::MouseDown {
        button,
        x: start_x,
        y: start_y,
        ..
    } = steps.get(start)?
    else {
        return None;
    };
    let same_spot =
        |(x, y): (i32, i32)| x.abs_diff(*start_x) <= SAME_SPOT && y.abs_diff(*start_y) <= SAME_SPOT;
    let release_after = |press: usize| {
        (press + 1..steps.len())
            .find_map(|index| match steps[index] {
                InputStep::MouseUp { button: up, .. } if up == button => Some(Some(index)),
                InputStep::MouseDown { button: down, .. } if down == button => Some(None),
                _ => None,
            })
            .flatten()
    };
    let mut end = release_after(start)?;
    let mut press = start;
    while let Some(again) = (end + 1..steps.len()).find(|index| {
        !matches!(
            steps[*index],
            InputStep::Wait { .. } | InputStep::MouseMove { .. }
        )
    }) {
        let is_press =
            matches!(steps[again], InputStep::MouseDown { button: down, .. } if down == button);
        let Some(release) = release_after(again).filter(|_| is_press) else {
            break;
        };
        let elapsed = steps[press + 1..=again]
            .iter()
            .fold(0_u64, |total, step| total.saturating_add(delay_ms(step)));
        // A slower click, or a drag from the same spot, is a separate action.
        if elapsed > DOUBLE_CLICK_MS
            || steps[end + 1..=release]
                .iter()
                .any(|step| has_condition(step) || step.position().is_some_and(|at| !same_spot(at)))
        {
            break;
        }
        press = again;
        end = release;
    }
    Some(end)
}

impl Rule {
    pub fn outcomes(&self) -> impl Iterator<Item = &Outcome> {
        [&self.on_match, &self.on_mismatch]
            .into_iter()
            .chain(self.wait.as_ref().map(|wait| &wait.on_timeout))
    }
    pub fn outcomes_mut(&mut self) -> impl Iterator<Item = &mut Outcome> {
        [&mut self.on_match, &mut self.on_mismatch]
            .into_iter()
            .chain(self.wait.as_mut().map(|wait| &mut wait.on_timeout))
    }

    pub(crate) fn validate_action(&self) -> Result<(), String> {
        if let Some(name) = &self.store_as {
            validate_name(name)?;
            if self.detector.reading_kind().is_none() {
                return Err("this kind of condition reads nothing that a variable can keep".into());
            }
        }
        if let Some(wait) = &self.wait {
            if matches!(self.detector, Detector::Variable(_)) {
                return Err("a variable cannot change while the macro waits for it".into());
            }
            if !(1..=MAX_WAIT_MS).contains(&wait.timeout_ms)
                || !(MIN_INTERVAL_MS..=MAX_WAIT_MS).contains(&wait.interval_ms)
            {
                return Err(
                    "a wait needs a time limit of at most 24 hours and at least 50 ms between checks"
                        .into(),
                );
            }
            let unused = match wait.until {
                WaitUntil::Match => &self.on_mismatch,
                WaitUntil::NoMatch => &self.on_match,
            };
            if *unused != (Outcome::Stop {}) {
                return Err("the outcome that a wait never takes must be stop".into());
            }
        }
        let Some(position) = &self.match_position else {
            return Ok(());
        };
        let offsets = -MAX_OFFSET..=MAX_OFFSET;
        if !offsets.contains(&position.offset_x) || !offsets.contains(&position.offset_y) {
            return Err("the offset from the match is too large".into());
        }
        if !self.detector.reports_place() {
            return Err("this kind of condition has no matched place to use".into());
        }
        // Only a match has a place. Running the action after any other answer
        // would silently send it to the stored position.
        if self.on_match != (Outcome::Continue {})
            || self.outcomes().skip(1).any(|o| *o == Outcome::Continue {})
        {
            return Err(
                "an action that uses the matched place can only continue on a match".into(),
            );
        }
        Ok(())
    }

    /// Checks once, or repeatedly when the rule waits. An error from `evaluate`
    /// ends a wait at once. An unreadable check does not, because the thing to
    /// read may not be there yet, but it never selects an outcome: a wait that
    /// ends on one is an error.
    pub fn decide(
        &self,
        evaluate: &dyn Fn() -> Result<Detection, String>,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Decision, String> {
        let started = Instant::now();
        // A plain `skip`, as 1.1.0 saved it, keeps skipping only the attached action.
        let decided = |outcome: &Outcome| Decision {
            skip_whole_click: self.wait.is_some()
                || self.match_position.is_some()
                || *outcome == Outcome::SkipClick {},
            ..outcome.clone().into()
        };
        let mut gone_once = false;
        loop {
            let detection = evaluate()?;
            if cancelled() {
                return Err("visual evaluation cancelled".into());
            }
            let Some(wait) = &self.wait else {
                return self.decision(detection, &decided);
            };
            if matches!(
                (&detection, wait.until),
                (Detection::Matched { .. }, WaitUntil::Match)
                    | (Detection::NotMatched { .. }, WaitUntil::NoMatch)
            ) {
                // One overlooked reading must not count as gone.
                if gone_once || wait.until == WaitUntil::Match || !self.detector.can_overlook() {
                    return self.decision(detection, &decided);
                }
                gone_once = true;
            } else {
                gone_once = false;
            }
            let limit = Duration::from_millis(wait.timeout_ms.into());
            let remaining = limit.saturating_sub(started.elapsed());
            if remaining.is_zero() && !gone_once {
                return match detection {
                    Detection::Unreadable { reason } => Err(reason),
                    detection => Ok(Decision {
                        reading: detection.into_reading(),
                        ..decided(&wait.on_timeout)
                    }),
                };
            }
            // The last check happens when the time limit is reached.
            let interval = Duration::from_millis(wait.interval_ms.into()).min(remaining);
            let interval = if gone_once {
                interval.max(Duration::from_millis(MIN_INTERVAL_MS.into()))
            } else {
                interval
            };
            let next_check = Instant::now() + interval;
            loop {
                if cancelled() {
                    return Err("visual evaluation cancelled".into());
                }
                let left = next_check.saturating_duration_since(Instant::now());
                if left.is_zero() {
                    break;
                }
                thread::sleep(left.min(STOP_POLL));
            }
        }
    }

    fn decision(
        &self,
        detection: Detection,
        decided: &dyn Fn(&Outcome) -> Decision,
    ) -> Result<Decision, String> {
        match detection {
            Detection::Matched { place, reading, .. } => Ok(Decision {
                position: match &self.match_position {
                    Some(position) => {
                        let place = place.ok_or("the match has no place to use")?;
                        Some(position.point(&place)?)
                    }
                    None => None,
                },
                reading,
                ..decided(&self.on_match)
            }),
            Detection::NotMatched { reading } => Ok(Decision {
                reading,
                ..decided(&self.on_mismatch)
            }),
            Detection::Unreadable { reason } => Err(reason),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::{Cell, RefCell};

    fn matched(place: Option<Rect>) -> Detection {
        Detection::Matched {
            place,
            similarity_percent: None,
            reading: None,
        }
    }
    const NOT_MATCHED: Detection = Detection::NotMatched { reading: None };
    fn unreadable() -> Detection {
        Detection::Unreadable {
            reason: "no number".into(),
        }
    }
    fn place(x: i32, y: i32, width: u32, height: u32) -> Option<Rect> {
        Some(Rect {
            x,
            y,
            width,
            height,
        })
    }
    /// A picture rule with extra or replaced fields.
    fn rule(changes: serde_json::Value) -> Result<Rule, String> {
        let mut rule = serde_json::json!({
            "id": "r", "beforeStepId": "a", "enabled": true,
            "detector": {"kind": "image", "scope": {"kind": "screen"}, "thresholdPercent": 95,
                "reference": {"width": 1, "height": 1, "rgbaBase64": "AQID/w=="}},
            "onMatch": {"kind": "continue"}, "onMismatch": {"kind": "stop"},
        });
        for (key, value) in changes.as_object().unwrap() {
            rule[key] = value.clone();
        }
        let rule: Rule = serde_json::from_value(rule).map_err(|error| error.to_string())?;
        rule.validate_action()?;
        Ok(rule)
    }
    fn wait(until: &str, timeout: u32) -> serde_json::Value {
        serde_json::json!({"until": until, "timeoutMs": timeout, "intervalMs": 50, "onTimeout": {"kind": "skip"}})
    }
    fn after_wait(outcome: Outcome) -> Decision {
        Decision {
            skip_whole_click: true,
            ..outcome.into()
        }
    }
    /// Answers in order, then repeats the last one.
    fn run(rule: &Rule, answers: Vec<Detection>) -> (Result<Decision, String>, usize) {
        let answers = RefCell::new(answers);
        let checks = Cell::new(0);
        let result = rule.decide(
            &|| {
                checks.set(checks.get() + 1);
                let mut answers = answers.borrow_mut();
                Ok(if answers.len() > 1 {
                    answers.remove(0)
                } else {
                    answers[0].clone()
                })
            },
            &|| false,
        );
        (result, checks.get())
    }

    #[test]
    fn waits_for_a_match_or_for_it_to_go_and_then_takes_that_outcome() {
        let appear = rule(serde_json::json!({"wait": wait("match", 60_000)})).unwrap();
        assert_eq!(
            run(&appear, vec![NOT_MATCHED, unreadable(), matched(None)]),
            (Ok(after_wait(Outcome::Continue {})), 3)
        );
        let vanish = rule(serde_json::json!({
            "wait": wait("noMatch", 60_000),
            "onMatch": {"kind": "stop"}, "onMismatch": {"kind": "continue"},
        }))
        .unwrap();
        assert_eq!(
            run(&vanish, vec![matched(None), unreadable(), NOT_MATCHED]),
            (Ok(after_wait(Outcome::Continue {})), 3)
        );
    }
    #[test]
    fn words_are_gone_only_after_two_checks_in_a_row() {
        let vanish = |timeout| {
            rule(serde_json::json!({
                "detector": {"kind": "text", "scope": {"kind": "screen"}, "text": "Loading", "wholeWords": true},
                "wait": wait("noMatch", timeout),
                "onMatch": {"kind": "stop"}, "onMismatch": {"kind": "continue"},
            }))
            .unwrap()
        };
        let answers = vec![
            matched(None),
            NOT_MATCHED,
            matched(None),
            NOT_MATCHED,
            unreadable(),
            NOT_MATCHED,
        ];
        assert_eq!(
            run(&vanish(60_000), answers),
            (Ok(after_wait(Outcome::Continue {})), 7)
        );
        // The second check may come just after the time limit.
        assert_eq!(
            run(&vanish(1), vec![NOT_MATCHED]),
            (Ok(after_wait(Outcome::Continue {})), 2)
        );
        let (result, _) = run(&vanish(1), vec![NOT_MATCHED, matched(None)]);
        assert_eq!(result, Ok(after_wait(Outcome::Skip {})));
    }
    #[test]
    fn running_out_of_time_has_its_own_outcome_unless_the_last_check_could_not_tell() {
        let rule = rule(serde_json::json!({"wait": wait("match", 60)})).unwrap();
        let started = Instant::now();
        let (result, checks) = run(&rule, vec![NOT_MATCHED]);
        assert_eq!(result, Ok(after_wait(Outcome::Skip {})));
        // At once and at the time limit. A slow computer can miss the one between.
        assert!((2..=3).contains(&checks), "{checks} checks");
        assert!(started.elapsed() >= Duration::from_millis(60));
        let (result, _) = run(&rule, vec![NOT_MATCHED, unreadable()]);
        assert_eq!(result, Err("no number".into()));
    }
    #[test]
    fn an_unreadable_check_is_an_error_when_not_waiting() {
        let (result, checks) = run(&rule(serde_json::json!({})).unwrap(), vec![unreadable()]);
        assert_eq!((result, checks), (Err("no number".into()), 1));
    }
    #[test]
    fn stopping_or_a_failed_check_ends_a_long_wait_at_once() {
        let mut forever = wait("match", MAX_WAIT_MS);
        forever["intervalMs"] = MAX_WAIT_MS.into();
        let rule = rule(serde_json::json!({ "wait": forever })).unwrap();
        let started = Instant::now();
        let result = rule.decide(&|| Ok(NOT_MATCHED), &|| {
            started.elapsed() > Duration::from_millis(40)
        });
        assert!(result.unwrap_err().contains("cancelled"));
        let result = rule.decide(&|| Err("capture failure".into()), &|| false);
        assert_eq!(result, Err("capture failure".into()));
        assert!(started.elapsed() < Duration::from_secs(5));
    }
    #[test]
    fn uses_the_centre_of_the_match_with_its_offset() {
        let centre = rule(serde_json::json!({"matchPosition": {"offsetX": 0, "offsetY": 0}}));
        let centre = centre.unwrap();
        let position = |rule: &Rule, place| run(rule, vec![matched(place)]).0.map(|d| d.position);
        assert_eq!(
            position(&centre, place(-100, 20, 30, 11)),
            Ok(Some((-85, 25)))
        );
        assert_eq!(position(&centre, place(7, 8, 1, 1)), Ok(Some((7, 8))));
        assert!(position(&centre, None).is_err());
        let offset = rule(serde_json::json!({"matchPosition": {"offsetX": -5, "offsetY": 40}}));
        let offset = offset.unwrap();
        assert_eq!(
            position(&offset, place(-100, 20, 30, 11)),
            Ok(Some((-90, 65)))
        );
        assert!(position(&offset, place(0, i32::MAX - 5, 1, 1)).is_err());
        let without = rule(serde_json::json!({})).unwrap();
        assert!(!run(&without, vec![NOT_MATCHED]).0.unwrap().skip_whole_click);
        assert_eq!(position(&without, place(7, 8, 1, 1)), Ok(None));
    }
    #[test]
    fn refuses_combinations_that_would_be_ignored_or_have_no_place() {
        let at = serde_json::json!({"offsetX": 0, "offsetY": 0});
        let go = serde_json::json!({"kind": "continue"});
        let stop = serde_json::json!({"kind": "stop"});
        let with = |field: &str, value: serde_json::Value| {
            let mut wait = wait("match", 1_000);
            wait[field] = value;
            serde_json::json!({ "wait": wait })
        };
        for refused in [
            serde_json::json!({"wait": null}),
            serde_json::json!({"matchPosition": null}),
            with("timeoutMs", 0.into()),
            with("timeoutMs", (MAX_WAIT_MS + 1).into()),
            with("intervalMs", (MIN_INTERVAL_MS - 1).into()),
            with("until", "later".into()),
            with("future", true.into()),
            serde_json::json!({"wait": wait("match", 1_000), "onMismatch": {"kind": "skip"}}),
            serde_json::json!({"wait": wait("noMatch", 1_000)}),
            serde_json::json!({"matchPosition": {"offsetX": 0}}),
            serde_json::json!({"matchPosition": {"offsetX": 0, "offsetY": MAX_OFFSET + 1}}),
            serde_json::json!({"matchPosition": {"offsetX": 0, "offsetY": 0, "future": 1}}),
            serde_json::json!({"matchPosition": at, "detector": {"kind": "chance", "percent": 50}}),
            serde_json::json!({"matchPosition": at, "onMatch": stop}),
            serde_json::json!({"matchPosition": at, "onMismatch": go}),
            serde_json::json!({"matchPosition": at, "wait": wait("noMatch", 1_000), "onMatch": stop, "onMismatch": go}),
            {
                let mut timeout = with("onTimeout", go.clone());
                timeout["matchPosition"] = at.clone();
                timeout
            },
        ] {
            assert!(rule(refused.clone()).is_err(), "accepted {refused}");
        }
        rule(serde_json::json!({"matchPosition": at, "wait": wait("match", 1_000)})).unwrap();
        let area = serde_json::json!({"kind": "region", "rect": {"x": 0, "y": 0, "width": 9, "height": 2}});
        for detector in [
            serde_json::json!({"kind": "pixel", "scope": area, "color": "#c80000", "tolerance": 10}),
            serde_json::json!({"kind": "bar", "scope": area, "direction": "right", "color": "#c80000", "tolerance": 10, "comparison": "atMost", "percent": 50}),
        ] {
            rule(serde_json::json!({"matchPosition": at, "detector": detector})).unwrap();
        }
    }
}
