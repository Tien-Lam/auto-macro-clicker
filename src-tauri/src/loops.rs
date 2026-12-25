//! Repeats a range of steps. A loop start and the matching loop end mark the
//! range, so loops can be inside each other but can never overlap.
use crate::model::InputStep;

pub(crate) const MAX_LOOP_PASSES: u32 = 1_000_000;
/// The least time between two passes. A loop without waits must not keep a
/// processor busy or flood an app with input.
pub(crate) const PASS_PAUSE_MS: u64 = 1;

/// Positions of a loop start and its loop end.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Loop {
    pub start: usize,
    pub end: usize,
    pub count: u32,
}

impl Loop {
    /// The loop end belongs to the loop. The loop start comes before it: a
    /// condition there runs once, when the loop is reached.
    pub fn contains(&self, index: usize) -> bool {
        self.start < index && index <= self.end
    }
}

/// Pairs every start with its end, including disabled ones. The second value
/// tells whether both are enabled.
fn pairs(steps: &[InputStep]) -> Result<Vec<(Loop, bool)>, String> {
    let mut open = Vec::new();
    let mut loops = Vec::new();
    for (index, step) in steps.iter().enumerate() {
        match step {
            InputStep::LoopStart { count, enabled, .. } => open.push((index, *count, *enabled)),
            InputStep::LoopEnd { enabled, .. } => {
                let (start, count, start_enabled) = open.pop().ok_or_else(|| {
                    format!(
                        "step {} ends a loop that does not start before it",
                        index + 1
                    )
                })?;
                loops.push((
                    Loop {
                        start,
                        end: index,
                        count,
                    },
                    start_enabled && *enabled,
                ));
            }
            _ => {}
        }
    }
    match open.pop() {
        Some((start, ..)) => Err(format!(
            "the loop that starts at step {} has no end",
            start + 1
        )),
        None => Ok(loops),
    }
}

pub(crate) fn validate(steps: &[InputStep]) -> Result<(), String> {
    pairs(steps).map(|_| ())
}

/// The loops that repeat, with positions among the enabled steps. A loop whose
/// start or end is disabled does not repeat. Its steps then run once. Inner
/// loops come before the loops around them.
pub(crate) fn enabled(steps: &[InputStep]) -> Result<Vec<Loop>, String> {
    let mut position = 0;
    let positions: Vec<_> = steps
        .iter()
        .map(|step| {
            let current = position;
            position += usize::from(step.is_enabled());
            current
        })
        .collect();
    Ok(pairs(steps)?
        .into_iter()
        .filter(|(_, enabled)| *enabled)
        .map(|(item, _)| Loop {
            start: positions[item.start],
            end: positions[item.end],
            count: item.count,
        })
        .collect())
}

/// The loops that a run is inside of, outermost first.
#[derive(Default)]
pub(crate) struct ActiveLoops(Vec<(Loop, u32)>);

impl ActiveLoops {
    /// Drops the loops that a branch has left.
    pub fn arrive(&mut self, index: usize) {
        self.0.retain(|(item, _)| item.contains(index));
    }
    pub fn enter(&mut self, item: Loop) {
        self.0.push((item, item.count));
    }
    /// At a loop end: the step to go back to, or None after the last pass.
    pub fn next_pass(&mut self, end: usize) -> Option<usize> {
        let (item, passes_left) = self.0.last_mut().filter(|(item, _)| item.end == end)?;
        *passes_left = passes_left.saturating_sub(1);
        (*passes_left > 0).then_some(item.start + 1)
    }
    /// The pass that each loop is in and its number of passes, outermost first.
    pub fn passes(&self) -> impl Iterator<Item = (u32, u32)> + '_ {
        self.0
            .iter()
            .map(|(item, passes_left)| (item.count.saturating_sub(*passes_left) + 1, item.count))
    }
    /// The end of the innermost loop around the current step.
    pub fn innermost_end(&self) -> Option<usize> {
        self.0.last().map(|(item, _)| item.end)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `(` and `)` are loop markers, and lower case letters are disabled.
    fn steps(pattern: &str) -> Vec<InputStep> {
        pattern
            .chars()
            .enumerate()
            .map(|(index, item)| {
                let (kind, enabled) = match item {
                    '(' => (r#""type":"loopStart","count":2"#, true),
                    '[' => (r#""type":"loopStart","count":2"#, false),
                    ')' => (r#""type":"loopEnd""#, true),
                    ']' => (r#""type":"loopEnd""#, false),
                    item => (r#""type":"wait","durationMs":0"#, item.is_uppercase()),
                };
                let json = format!(r#"{{"id":"{index}","enabled":{enabled},"delayMs":0,{kind}}}"#);
                serde_json::from_str(&json).unwrap()
            })
            .collect()
    }
    fn ranges(pattern: &str) -> Vec<(usize, usize)> {
        enabled(&steps(pattern))
            .unwrap()
            .iter()
            .map(|item| (item.start, item.end))
            .collect()
    }

    #[test]
    fn pairs_nested_and_adjacent_loops() {
        assert_eq!(ranges("W(W(W)W)()"), [(3, 5), (1, 7), (8, 9)]);
        assert_eq!(ranges("WWW"), []);
    }
    #[test]
    fn refuses_a_start_or_end_without_its_partner() {
        for pattern in ["(", ")", ")(", "(()", "())"] {
            assert!(validate(&steps(pattern)).is_err(), "{pattern}");
        }
        // Disabled markers still count, so enabling one cannot break a macro.
        assert!(validate(&steps("[")).is_err());
    }
    #[test]
    fn a_half_disabled_loop_does_not_repeat_and_positions_skip_disabled_steps() {
        assert_eq!(ranges("w[W)(wW)"), [(2, 4)]);
        assert_eq!(ranges("(W]"), []);
    }
    #[test]
    fn loop_and_variable_steps_keep_their_form_and_refuse_anything_else() {
        let macro_with = |step: &str| {
            let mut profile = serde_json::to_value(crate::model::MacroProfile::empty("m")).unwrap();
            let end = r#"{"type":"loopEnd","id":"z","enabled":true,"delayMs":0}"#;
            let end = if step.contains("loopStart") {
                end
            } else {
                "null"
            };
            let steps: Vec<serde_json::Value> =
                serde_json::from_str(&format!("[{step},{end}]")).unwrap();
            profile["steps"] = steps.into_iter().filter(|step| !step.is_null()).collect();
            serde_json::from_value::<crate::model::MacroProfile>(profile)
                .map_err(|error| error.to_string())
                .and_then(|profile| profile.validate_steps().map(|()| profile))
        };
        let start = r#"{"type":"loopStart","id":"a","enabled":true,"delayMs":0,"count":3}"#;
        let set = r#"{"type":"setVariable","id":"a","enabled":true,"delayMs":0,"name":"n","change":{"kind":"add","amount":1}}"#;
        for step in [start, set] {
            let profile = macro_with(step).unwrap();
            assert_eq!(serde_json::to_string(&profile.steps[0]).unwrap(), step);
            assert!(macro_with(&step.replace(r#""id""#, r#""future":1,"id""#)).is_err());
        }
        for count in ["0", "1000001", "-1", "1.5", "null"] {
            let changed = start.replace(r#""count":3"#, &format!(r#""count":{count}"#));
            assert!(macro_with(&changed).is_err(), "{count}");
        }
        assert!(macro_with(&set.replace(r#""n""#, r#""""#)).is_err());
        assert!(macro_with(&start.replace("loopStart", "loopend")).is_err());
    }
}
