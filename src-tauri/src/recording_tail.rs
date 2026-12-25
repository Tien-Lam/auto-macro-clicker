//! Leaves the keys out of a recording that only ended it: the stop keys, and
//! Alt+Tab back to this app.
use crate::model::InputStep;

#[derive(Clone, Copy, PartialEq, Eq)]
enum StopKey {
    Control,
    Alt,
    Escape,
}

fn stop_key(vk: u16) -> Option<StopKey> {
    match vk {
        0x11 | 0xa2 | 0xa3 => Some(StopKey::Control),
        0x12 | 0xa4 | 0xa5 => Some(StopKey::Alt),
        0x1b => Some(StopKey::Escape),
        _ => None,
    }
}

/// Removes the last press of each stop key, with its repeats and its release.
/// Anything the user did earlier stays, also an earlier press of one of the keys.
pub(crate) fn without_stop_keys(mut steps: Vec<InputStep>) -> Vec<InputStep> {
    let mut pressed = Vec::new();
    let mut remove = vec![false; steps.len()];
    for (index, step) in steps.iter().enumerate().rev() {
        let (key, down) = match step {
            InputStep::KeyDown { vk, .. } => (stop_key(*vk), true),
            InputStep::KeyUp { vk, .. } => (stop_key(*vk), false),
            InputStep::MouseMove { .. } => continue,
            _ => break,
        };
        let Some(key) = key else { break };
        if down {
            if !pressed.contains(&key) {
                pressed.push(key);
            }
        } else if pressed.contains(&key) {
            // This release belongs to an earlier press.
            break;
        }
        remove[index] = true;
    }
    // A release alone was not part of the stop keys.
    for (index, step) in steps.iter().enumerate() {
        if let InputStep::KeyUp { vk, .. } = step {
            if stop_key(*vk).is_some_and(|key| !pressed.contains(&key)) {
                remove[index] = false;
            }
        }
    }
    let mut remove = remove.into_iter();
    steps.retain(|_| !remove.next().unwrap_or(false));
    steps
}

const TAB: u16 = 0x09;

fn is_alt(vk: u16) -> bool {
    stop_key(vk) == Some(StopKey::Alt)
}

/// Whether this step presses Tab while the recorded steps hold Alt.
#[cfg_attr(not(windows), allow(dead_code))] // Only the Windows recorder asks.
pub(crate) fn is_alt_tab(steps: &[InputStep], next: &InputStep) -> bool {
    matches!(next, InputStep::KeyDown { vk: TAB, .. })
        && steps
            .iter()
            .rev()
            .find_map(|step| match step {
                InputStep::KeyDown { vk, .. } if is_alt(*vk) => Some(true),
                InputStep::KeyUp { vk, .. } if is_alt(*vk) => Some(false),
                _ => None,
            })
            .unwrap_or(false)
}

/// Where the Alt+Tab begins whose Tab comes after these steps. That is the press
/// of Alt, unless the user did something else while it was down.
#[cfg_attr(not(windows), allow(dead_code))] // Only the Windows recorder asks.
pub(crate) fn alt_tab_start(steps: &[InputStep]) -> usize {
    let mut start = steps.len();
    for (index, step) in steps.iter().enumerate().rev() {
        match step {
            InputStep::KeyDown { vk, .. } if is_alt(*vk) => start = index,
            InputStep::MouseMove { .. } => {}
            _ => break,
        }
    }
    start
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `C`, `A` and `E` press Ctrl, Alt and Esc, lower case lets them go, `S` and
    /// `s` are another key and `.` is a pointer move.
    fn kept(pattern: &str) -> String {
        let steps = pattern
            .chars()
            .enumerate()
            .map(|(index, item)| {
                let vk = match item.to_ascii_uppercase() {
                    'C' => 0xa2,
                    'A' => 0xa4,
                    'E' => 0x1b,
                    _ => 0x53,
                };
                let kind = if item == '.' {
                    r#""type":"mouseMove","x":1,"y":2"#.to_string()
                } else {
                    format!(
                        r#""type":"{}","vk":{vk},"scanCode":1,"extended":false,"label":"{item}""#,
                        if item.is_uppercase() {
                            "keyDown"
                        } else {
                            "keyUp"
                        }
                    )
                };
                serde_json::from_str(&format!(
                    r#"{{"id":"{index}","enabled":true,"delayMs":0,{kind}}}"#
                ))
                .unwrap()
            })
            .collect();
        without_stop_keys(steps)
            .iter()
            .map(|step| match step {
                InputStep::KeyDown { label, .. } | InputStep::KeyUp { label, .. } => label.clone(),
                _ => ".".into(),
            })
            .collect()
    }

    fn key(vk: u16, down: bool) -> InputStep {
        serde_json::from_value(serde_json::json!({
            "type": if down { "keyDown" } else { "keyUp" }, "id": "k", "enabled": true,
            "delayMs": 0, "vk": vk, "scanCode": 1, "extended": false, "label": "k",
        }))
        .unwrap()
    }

    #[test]
    fn alt_tab_begins_with_the_press_of_alt() {
        let tab = key(0x09, true);
        let typed = [key(0x41, true), key(0x41, false)];
        let held = [&typed[..], &[key(0xa4, true), key(0xa4, true)]].concat();
        assert!(is_alt_tab(&held, &tab));
        assert!(!is_alt_tab(&held, &key(0x41, true)));
        assert_eq!(alt_tab_start(&held), 2);

        let released = [&held[..], &[key(0xa4, false)]].concat();
        assert!(!is_alt_tab(&released, &tab));
        assert!(!is_alt_tab(&typed, &tab));

        // Alt+A came first, so only the Tab belongs to the switch.
        let used = [&held[..], &typed[..]].concat();
        assert!(is_alt_tab(&used, &tab));
        assert_eq!(alt_tab_start(&used), used.len());
    }

    #[test]
    fn the_stop_keys_leave_no_trace() {
        for pattern in ["CAEeac", "CCCAAE", "C.A.E.", "ACEcae", "CA"] {
            assert_eq!(
                kept(&format!("Ss{pattern}")).replace('.', ""),
                "Ss",
                "{pattern}"
            );
        }
    }

    #[test]
    fn earlier_keys_stay() {
        assert_eq!(kept("CSscCAEeac"), "CSsc");
        assert_eq!(kept("EeCAEeac"), "Ee");
        assert_eq!(
            kept("CSsAEeac"),
            "CSsc",
            "Ctrl was held for another key first"
        );
        assert_eq!(kept("Ss"), "Ss");
        assert_eq!(kept(""), "");
    }
}
