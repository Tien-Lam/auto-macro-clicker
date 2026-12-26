//! Leaves the keys out of a recording that only ended it: the stop keys, and
//! the keys that brought this app back to the front.
use crate::model::InputStep;
#[cfg(any(target_os = "macos", test))]
use crate::schema_v2::{SchemaV2InputStep, SchemaV2NativeKey};

#[derive(Clone, Copy, PartialEq, Eq)]
enum StopKey {
    Control,
    Alt,
    Escape,
}

/// What a step means for the keys that ended the recording.
enum Part<K> {
    Down(K),
    Up(K),
    PointerMove,
    Other,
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
pub(crate) fn without_stop_keys(steps: Vec<InputStep>) -> Vec<InputStep> {
    without_last_presses(steps, |step| match step {
        InputStep::KeyDown { vk, .. } => stop_key(*vk).map_or(Part::Other, Part::Down),
        InputStep::KeyUp { vk, .. } => stop_key(*vk).map_or(Part::Other, Part::Up),
        InputStep::MouseMove { .. } => Part::PointerMove,
        _ => Part::Other,
    })
}

fn without_last_presses<S, K: Copy + PartialEq>(
    mut steps: Vec<S>,
    part: impl Fn(&S) -> Part<K>,
) -> Vec<S> {
    let mut pressed = Vec::new();
    let mut remove = vec![false; steps.len()];
    for (index, step) in steps.iter().enumerate().rev() {
        match part(step) {
            Part::Down(key) => {
                if !pressed.contains(&key) {
                    pressed.push(key);
                }
            }
            // This release belongs to an earlier press.
            Part::Up(key) if pressed.contains(&key) => break,
            Part::Up(_) => {}
            Part::PointerMove => continue,
            Part::Other => break,
        }
        remove[index] = true;
    }
    // A release alone was not part of the stop keys.
    for (index, step) in steps.iter().enumerate() {
        if matches!(part(step), Part::Up(key) if !pressed.contains(&key)) {
            remove[index] = false;
        }
    }
    let mut remove = remove.into_iter();
    steps.retain(|_| !remove.next().unwrap_or(false));
    steps
}

#[cfg(any(target_os = "macos", test))]
fn mac_part<K>(step: &SchemaV2InputStep, key: impl Fn(u16) -> Option<K>) -> Part<K> {
    match step {
        SchemaV2InputStep::KeyDown {
            key: SchemaV2NativeKey::Macos { key_code, .. },
            ..
        } => key(*key_code).map_or(Part::Other, Part::Down),
        SchemaV2InputStep::KeyUp {
            key: SchemaV2NativeKey::Macos { key_code, .. },
            ..
        } => key(*key_code).map_or(Part::Other, Part::Up),
        SchemaV2InputStep::PointerMove { .. } => Part::PointerMove,
        _ => Part::Other,
    }
}

/// The same for Control+Option+Escape on a Mac.
#[cfg(any(target_os = "macos", test))]
#[cfg_attr(not(feature = "macos-final-candidate"), allow(dead_code))]
pub(crate) fn without_mac_stop_keys(steps: Vec<SchemaV2InputStep>) -> Vec<SchemaV2InputStep> {
    without_last_presses(steps, |step| {
        mac_part(step, |key_code| match key_code {
            0x3b | 0x3e => Some(StopKey::Control),
            0x3a | 0x3d => Some(StopKey::Alt),
            0x35 => Some(StopKey::Escape),
            _ => None,
        })
    })
}

/// Removes the Command+Tab at the end, which brought the user back to this app to
/// stop. macOS can keep the Tab to itself, so Command alone counts too.
#[cfg(any(target_os = "macos", test))]
#[cfg_attr(not(feature = "macos-final-candidate"), allow(dead_code))]
pub(crate) fn without_app_switch(mut steps: Vec<SchemaV2InputStep>) -> Vec<SchemaV2InputStep> {
    const COMMAND: [u16; 2] = [0x37, 0x36];
    // Tab, both Shift keys and the left and right arrows choose the app.
    let part = |step: &SchemaV2InputStep| {
        mac_part(step, |key_code| {
            matches!(key_code, 0x30 | 0x36 | 0x37 | 0x38 | 0x3c | 0x7b | 0x7c).then_some(key_code)
        })
    };
    let mut start = None;
    for (index, step) in steps.iter().enumerate().rev() {
        match part(step) {
            Part::Down(key) if COMMAND.contains(&key) => {
                start = Some(index);
                break;
            }
            Part::Other => break,
            _ => {}
        }
    }
    let Some(start) = start else {
        return steps;
    };
    let mut pressed = Vec::new();
    let mut index = 0;
    steps.retain(|step| {
        let inside = index >= start;
        index += 1;
        match part(step) {
            Part::Down(key) if inside => {
                pressed.push(key);
                false
            }
            Part::Up(key) if inside => !pressed.contains(&key),
            _ => true,
        }
    });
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
    use crate::schema_v2::{
        JsonSafeU64, SchemaV2DisplayBounds, SchemaV2DisplaySnapshot, SchemaV2DisplayTopology,
        SchemaV2PointerPosition,
    };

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

    /// `C`, `O`, `E`, `M`, `T` and `H` press Control, Option, Escape, Command, Tab and
    /// Shift on a Mac. The rest is as above.
    fn mac(pattern: &str) -> Vec<SchemaV2InputStep> {
        pattern
            .chars()
            .enumerate()
            .map(|(index, item)| {
                let key_code = match item.to_ascii_uppercase() {
                    'C' => 0x3b,
                    'O' => 0x3a,
                    'E' => 0x35,
                    'M' => 0x37,
                    'T' => 0x30,
                    'H' => 0x38,
                    _ => 0x01,
                };
                let key = SchemaV2NativeKey::Macos {
                    key_code,
                    label: item.to_string(),
                };
                let id = index.to_string();
                let delay_ms = JsonSafeU64::new(0).unwrap();
                if item == '.' {
                    let bounds = SchemaV2DisplayBounds::new(0.0, 0.0, 100.0, 100.0).unwrap();
                    let display =
                        SchemaV2DisplaySnapshot::new(1, true, bounds, 100, 100, 1.0, 1.0).unwrap();
                    let topology = SchemaV2DisplayTopology::new(vec![display]).unwrap();
                    SchemaV2InputStep::PointerMove {
                        id,
                        enabled: true,
                        delay_ms,
                        position: SchemaV2PointerPosition::macos_quartz_global(1.0, 2.0, topology)
                            .unwrap(),
                    }
                } else if item.is_uppercase() {
                    SchemaV2InputStep::KeyDown {
                        id,
                        enabled: true,
                        delay_ms,
                        key,
                    }
                } else {
                    SchemaV2InputStep::KeyUp {
                        id,
                        enabled: true,
                        delay_ms,
                        key,
                    }
                }
            })
            .collect()
    }

    fn mac_text(steps: Vec<SchemaV2InputStep>) -> String {
        steps
            .iter()
            .map(|step| match step {
                SchemaV2InputStep::KeyDown { key, .. } | SchemaV2InputStep::KeyUp { key, .. } => {
                    match key {
                        SchemaV2NativeKey::Macos { label, .. } => label.clone(),
                        SchemaV2NativeKey::Windows { .. } => unreachable!(),
                    }
                }
                _ => ".".into(),
            })
            .collect()
    }

    #[test]
    fn mac_stop_keys_are_left_out_and_earlier_keys_stay() {
        for (recorded, expected) in [
            ("SsCOE", "Ss"),
            ("SsCO", "Ss"),
            ("Ss.C.OEeoc", "Ss.."),
            ("CcSsCOE", "CcSs"),
            ("SsEe", "Ss"),
            ("Sso", "Sso"),
        ] {
            assert_eq!(mac_text(without_mac_stop_keys(mac(recorded))), expected);
        }
    }

    #[test]
    fn the_command_tab_back_to_this_app_is_left_out() {
        for (recorded, expected) in [
            ("SsMTtm", "Ss"),
            ("SsMTtTtm", "Ss"),
            ("SsMm", "Ss"),
            ("SsM.Tm.", "Ss.."),
            ("SsMHThtm", "Ss"),
            ("MSsm", "MSsm"),
            ("MTtmSs", "MTtmSs"),
            ("SsTt", "SsTt"),
            ("HSsMThm", "HSsh"),
            ("", ""),
        ] {
            assert_eq!(mac_text(without_app_switch(mac(recorded))), expected);
        }
    }
}
