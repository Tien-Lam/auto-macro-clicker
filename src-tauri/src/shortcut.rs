use std::collections::BTreeSet;

pub const EMERGENCY_STOP_STORAGE: &str = "Ctrl+Alt+Esc";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShortcutPlatform {
    Windows,
    Macos,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum ShortcutModifier {
    Control,
    AltOption,
    Shift,
    Command,
    Windows,
    Function,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shortcut {
    modifiers: BTreeSet<ShortcutModifier>,
    key: String,
}

impl Shortcut {
    #[cfg(windows)]
    pub fn modifiers(&self) -> impl Iterator<Item = ShortcutModifier> + '_ {
        self.modifiers.iter().copied()
    }

    #[cfg(windows)]
    pub fn key(&self) -> &str {
        &self.key
    }

    pub fn is_emergency_stop(&self) -> bool {
        self.key == "Esc"
            && self.modifiers
                == BTreeSet::from([ShortcutModifier::Control, ShortcutModifier::AltOption])
    }

    pub fn storage_combo(&self) -> String {
        let mut parts = self
            .modifiers
            .iter()
            .map(|modifier| match modifier {
                ShortcutModifier::Control => "Ctrl",
                ShortcutModifier::AltOption => "Alt",
                ShortcutModifier::Shift => "Shift",
                ShortcutModifier::Command => "Cmd",
                ShortcutModifier::Windows => "Win",
                ShortcutModifier::Function => "Fn",
            })
            .collect::<Vec<_>>();
        parts.push(&self.key);
        parts.join("+")
    }

    #[cfg(any(target_os = "macos", test))]
    pub fn display_combo(&self, platform: ShortcutPlatform) -> String {
        let mut parts = self
            .modifiers
            .iter()
            .map(|modifier| match (platform, modifier) {
                (ShortcutPlatform::Macos, ShortcutModifier::Control) => "Control",
                (ShortcutPlatform::Macos, ShortcutModifier::AltOption) => "Option",
                (ShortcutPlatform::Macos, ShortcutModifier::Command) => "Command",
                (ShortcutPlatform::Macos, ShortcutModifier::Function) => "Function",
                (_, ShortcutModifier::Control) => "Ctrl",
                (_, ShortcutModifier::AltOption) => "Alt",
                (_, ShortcutModifier::Shift) => "Shift",
                (_, ShortcutModifier::Command) => "Cmd",
                (_, ShortcutModifier::Windows) => "Win",
                (_, ShortcutModifier::Function) => "Fn",
            })
            .map(str::to_owned)
            .collect::<Vec<_>>();
        parts.push(match (platform, self.key.as_str()) {
            (ShortcutPlatform::Macos, "Esc") => "Escape".into(),
            (ShortcutPlatform::Macos, "Enter") => "Return".into(),
            _ => self.key.clone(),
        });
        parts.join("+")
    }

    pub fn ensure_registerable(&self, platform: ShortcutPlatform) -> Result<(), String> {
        if platform == ShortcutPlatform::Macos
            && self.modifiers.contains(&ShortcutModifier::Function)
        {
            return Err("Function-modified global shortcuts are not supported on macOS".into());
        }
        Ok(())
    }
}

pub fn parse_shortcut(combo: &str, platform: ShortcutPlatform) -> Result<Shortcut, String> {
    let mut modifiers = BTreeSet::new();
    let mut key = None;

    for raw_part in combo.split('+') {
        let part = raw_part.trim();
        if part.is_empty() {
            return Err("hotkey must not contain an empty key or modifier".into());
        }
        let normalized = part.to_ascii_lowercase();
        let modifier = match normalized.as_str() {
            "ctrl" | "control" => Some(ShortcutModifier::Control),
            "shift" => Some(ShortcutModifier::Shift),
            "alt" => Some(ShortcutModifier::AltOption),
            "option" if platform == ShortcutPlatform::Macos => Some(ShortcutModifier::AltOption),
            "win" | "windows" if platform == ShortcutPlatform::Windows => {
                Some(ShortcutModifier::Windows)
            }
            "cmd" | "command" if platform == ShortcutPlatform::Macos => {
                Some(ShortcutModifier::Command)
            }
            "meta" if platform == ShortcutPlatform::Windows => Some(ShortcutModifier::Windows),
            "meta" if platform == ShortcutPlatform::Macos => Some(ShortcutModifier::Command),
            "fn" | "function" if platform == ShortcutPlatform::Macos => {
                Some(ShortcutModifier::Function)
            }
            _ => None,
        };
        if let Some(modifier) = modifier {
            if !modifiers.insert(modifier) {
                return Err(format!("hotkey contains duplicate modifier '{part}'"));
            }
            continue;
        }

        if is_foreign_modifier(&normalized, platform) {
            return Err(format!(
                "modifier '{part}' is not supported on {}",
                platform_name(platform)
            ));
        }
        let parsed_key = canonical_key(&normalized)?;
        if key.replace(parsed_key).is_some() {
            return Err("hotkey must contain only one non-modifier key".into());
        }
    }

    let Some(key) = key else {
        return Err("hotkey must include a key".into());
    };
    Ok(Shortcut { modifiers, key })
}

pub fn validate_registration(combo: &str, platform: ShortcutPlatform) -> Result<Shortcut, String> {
    let shortcut = parse_shortcut(combo, platform)?;
    shortcut.ensure_registerable(platform)?;
    if shortcut.is_emergency_stop() {
        return Err(format!(
            "{EMERGENCY_STOP_STORAGE} is reserved for emergency stop"
        ));
    }
    Ok(shortcut)
}

#[cfg(target_os = "macos")]
pub fn emergency_stop_display(platform: ShortcutPlatform) -> String {
    parse_shortcut(EMERGENCY_STOP_STORAGE, platform)
        .expect("the built-in emergency shortcut must remain valid")
        .display_combo(platform)
}

pub fn current_platform() -> Option<ShortcutPlatform> {
    #[cfg(windows)]
    return Some(ShortcutPlatform::Windows);
    #[cfg(target_os = "macos")]
    return Some(ShortcutPlatform::Macos);
    #[cfg(not(any(windows, target_os = "macos")))]
    None
}

fn platform_name(platform: ShortcutPlatform) -> &'static str {
    match platform {
        ShortcutPlatform::Windows => "Windows",
        ShortcutPlatform::Macos => "macOS",
    }
}

fn is_foreign_modifier(part: &str, platform: ShortcutPlatform) -> bool {
    match platform {
        ShortcutPlatform::Windows => {
            matches!(part, "option" | "cmd" | "command" | "fn" | "function")
        }
        ShortcutPlatform::Macos => matches!(part, "win" | "windows"),
    }
}

fn canonical_key(key: &str) -> Result<String, String> {
    if key.len() == 1
        && key
            .chars()
            .all(|character| character.is_ascii_alphanumeric())
    {
        return Ok(key.to_ascii_uppercase());
    }
    if let Some(digits) = key.strip_prefix('f') {
        if (1..=2).contains(&digits.len())
            && digits.chars().all(|character| character.is_ascii_digit())
        {
            let number = digits
                .parse::<u8>()
                .expect("one or two ASCII digits fit in u8");
            if (1..=24).contains(&number) {
                return Ok(format!("F{number}"));
            }
        }
    }
    let canonical = match key {
        "escape" | "esc" => "Esc",
        "space" => "Space",
        "enter" | "return" => "Enter",
        "tab" => "Tab",
        "backspace" => "Backspace",
        "delete" | "del" => "Delete",
        "insert" | "ins" => "Insert",
        "home" => "Home",
        "end" => "End",
        "pageup" | "pgup" => "PageUp",
        "pagedown" | "pgdn" => "PageDown",
        "left" => "Left",
        "right" => "Right",
        "up" => "Up",
        "down" => "Down",
        _ => return Err(format!("unsupported hotkey key '{key}'")),
    };
    Ok(canonical.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn emergency_identity_round_trips_with_native_macos_display() {
        let shortcut = parse_shortcut("Control+Option+Escape", ShortcutPlatform::Macos).unwrap();
        assert!(shortcut.is_emergency_stop());
        assert_eq!(shortcut.storage_combo(), EMERGENCY_STOP_STORAGE);
        assert_eq!(
            shortcut.display_combo(ShortcutPlatform::Macos),
            "Control+Option+Escape"
        );
        assert_eq!(
            parse_shortcut(EMERGENCY_STOP_STORAGE, ShortcutPlatform::Macos).unwrap(),
            shortcut
        );
    }

    #[test]
    fn emergency_matching_requires_exact_modifiers() {
        assert!(parse_shortcut("Ctrl+Alt+Esc", ShortcutPlatform::Windows)
            .unwrap()
            .is_emergency_stop());
        assert!(!parse_shortcut("Ctrl+Esc", ShortcutPlatform::Windows)
            .unwrap()
            .is_emergency_stop());
        assert!(
            !parse_shortcut("Ctrl+Alt+Shift+Esc", ShortcutPlatform::Windows)
                .unwrap()
                .is_emergency_stop()
        );
        assert!(parse_shortcut("Ctrl+Ctrl+Alt+Esc", ShortcutPlatform::Windows).is_err());
    }

    #[test]
    fn command_and_windows_are_distinct_storage_modifiers() {
        let command = parse_shortcut("Command+P", ShortcutPlatform::Macos).unwrap();
        let windows = parse_shortcut("Win+P", ShortcutPlatform::Windows).unwrap();
        assert_eq!(command.storage_combo(), "Cmd+P");
        assert_eq!(windows.storage_combo(), "Win+P");
        assert_ne!(command, windows);
        assert!(parse_shortcut("Command+P", ShortcutPlatform::Windows).is_err());
        assert!(parse_shortcut("Win+P", ShortcutPlatform::Macos).is_err());
    }

    #[test]
    fn meta_follows_platform_without_collapsing_native_identity() {
        assert_eq!(
            parse_shortcut("Meta+P", ShortcutPlatform::Macos)
                .unwrap()
                .storage_combo(),
            "Cmd+P"
        );
        assert_eq!(
            parse_shortcut("Meta+P", ShortcutPlatform::Windows)
                .unwrap()
                .storage_combo(),
            "Win+P"
        );
    }

    #[test]
    fn conflict_identity_ignores_alias_case_and_order() {
        let first = parse_shortcut("Option+Control+p", ShortcutPlatform::Macos).unwrap();
        let second = parse_shortcut("P+Ctrl+Alt", ShortcutPlatform::Macos).unwrap();
        assert_eq!(first.storage_combo(), second.storage_combo());
    }

    #[test]
    fn function_is_distinct_but_fails_registration_visibly() {
        let shortcut = parse_shortcut("Function+F1", ShortcutPlatform::Macos).unwrap();
        assert_eq!(shortcut.storage_combo(), "Fn+F1");
        assert!(shortcut
            .ensure_registerable(ShortcutPlatform::Macos)
            .unwrap_err()
            .contains("not supported"));
        assert!(parse_shortcut("Command+F0001", ShortcutPlatform::Macos).is_err());
    }
}
