use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{
    loops::MAX_LOOP_PASSES,
    timestamp::UtcTimestamp,
    variables::{validate_name, VariableChange},
};

pub const CURRENT_MACRO_SCHEMA_VERSION: u32 = 1;
pub const UNVERSIONED_LEGACY_SCHEMA_VERSION: u32 = 1;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MacroProfile {
    #[serde(default = "default_schema_version")]
    pub schema_version: u32,
    pub id: String,
    pub name: String,
    pub target: TargetSpec,
    pub trigger: TriggerSpec,
    pub playback: PlaybackConfig,
    pub steps: Vec<InputStep>,
    pub notes: String,
    pub created_at: UtcTimestamp,
    pub updated_at: UtcTimestamp,
}

impl MacroProfile {
    pub fn empty(name: impl Into<String>) -> Self {
        let now = UtcTimestamp::now();
        Self {
            schema_version: CURRENT_MACRO_SCHEMA_VERSION,
            id: Uuid::new_v4().to_string(),
            name: name.into(),
            target: TargetSpec::Global,
            trigger: TriggerSpec::Manual,
            playback: PlaybackConfig::default(),
            steps: Vec::new(),
            notes: String::new(),
            created_at: now,
            updated_at: now,
        }
    }

    pub fn has_supported_schema_version(&self) -> bool {
        self.schema_version == CURRENT_MACRO_SCHEMA_VERSION
    }

    /// Checks what the step types alone cannot express.
    pub fn validate_steps(&self) -> Result<(), String> {
        self.steps
            .iter()
            .enumerate()
            .try_for_each(|(index, step)| {
                step.validate()
                    .map_err(|error| format!("step {}: {error}", index + 1))
            })?;
        crate::loops::validate(&self.steps)
    }

    pub fn normalize_timing(&mut self) {
        self.playback.repeat_count = Some(self.playback.repeat_count.unwrap_or(1).max(1));
        self.playback.duration_ms = self
            .playback
            .duration_ms
            .filter(|duration_ms| *duration_ms > 0);
        self.playback.random_delay_ms = self.playback.random_delay_ms.filter(|delay| *delay > 0);
        self.playback.random_radius_px =
            self.playback.random_radius_px.filter(|radius| *radius > 0);
        for step in &mut self.steps {
            step.normalize_timing();
        }
    }
}

fn default_schema_version() -> u32 {
    UNVERSIONED_LEGACY_SCHEMA_VERSION
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum TargetSpec {
    Global,
    Window {
        hwnd: isize,
        #[serde(alias = "process_id")]
        process_id: u32,
        #[serde(alias = "exe_name")]
        exe_name: String,
        #[serde(default, alias = "exe_path")]
        exe_path: String,
        #[serde(default, alias = "process_started_at")]
        process_started_at: String,
        title: String,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
pub enum TriggerSpec {
    Manual,
    Hotkey {
        combo: String,
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "present_value"
        )]
        mode: Option<TriggerMode>,
    },
    GamepadButton {
        device: Option<String>,
        button: String,
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "present_value"
        )]
        mode: Option<TriggerMode>,
    },
    Schedule {
        schedule: TriggerSchedule,
    },
}

/// What a hotkey or button does besides starting the macro. A trigger that only
/// starts it has no mode, which is the form that version 1.1.0 wrote.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum TriggerMode {
    Toggle,
    Hold,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum TriggerSchedule {
    Every {
        interval_ms: u64,
    },
    /// A local 24-hour time such as `09:30`.
    Daily {
        time: String,
    },
}

/// Refuses `null` for a field that is left out when it is unset.
fn present_value<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    T::deserialize(deserializer).map(Some)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PlaybackConfig {
    pub repeat_count: Option<u32>,
    pub duration_ms: Option<u64>,
    pub initial_delay_ms: u64,
    pub repeat_delay_ms: u64,
    pub timing_mode: TimingMode,
    pub fixed_step_delay_ms: u64,
    // Left out when unset, so a macro that does not use them keeps the exact
    // form that version 1.1.0 wrote and can read.
    #[serde(default, skip_serializing_if = "is_false")]
    pub run_until_stopped: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub use_current_position: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub random_delay_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub random_radius_px: Option<u32>,
}

fn is_false(value: &bool) -> bool {
    !value
}

impl Default for PlaybackConfig {
    fn default() -> Self {
        Self {
            repeat_count: Some(1),
            duration_ms: None,
            initial_delay_ms: 0,
            repeat_delay_ms: 0,
            timing_mode: TimingMode::Recorded,
            fixed_step_delay_ms: 40,
            run_until_stopped: false,
            use_current_position: false,
            random_delay_ms: None,
            random_radius_px: None,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum TimingMode {
    Recorded,
    Fixed,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum InputStep {
    KeyDown {
        id: String,
        enabled: bool,
        #[serde(alias = "delay_ms")]
        delay_ms: u64,
        vk: u16,
        #[serde(alias = "scan_code")]
        scan_code: u16,
        #[serde(default)]
        extended: bool,
        label: String,
    },
    KeyUp {
        id: String,
        enabled: bool,
        #[serde(alias = "delay_ms")]
        delay_ms: u64,
        vk: u16,
        #[serde(alias = "scan_code")]
        scan_code: u16,
        #[serde(default)]
        extended: bool,
        label: String,
    },
    MouseMove {
        id: String,
        enabled: bool,
        #[serde(alias = "delay_ms")]
        delay_ms: u64,
        x: i32,
        y: i32,
    },
    MouseDown {
        id: String,
        enabled: bool,
        #[serde(alias = "delay_ms")]
        delay_ms: u64,
        button: MouseButton,
        x: i32,
        y: i32,
    },
    MouseUp {
        id: String,
        enabled: bool,
        #[serde(alias = "delay_ms")]
        delay_ms: u64,
        button: MouseButton,
        x: i32,
        y: i32,
    },
    Wheel {
        id: String,
        enabled: bool,
        #[serde(alias = "delay_ms")]
        delay_ms: u64,
        delta: i32,
        x: i32,
        y: i32,
    },
    Wait {
        id: String,
        enabled: bool,
        #[serde(alias = "delay_ms")]
        delay_ms: u64,
        #[serde(alias = "duration_ms")]
        duration_ms: u64,
    },
    /// Types characters, whatever the keyboard layout is.
    TypeText {
        id: String,
        enabled: bool,
        delay_ms: u64,
        text: String,
        /// Wait after each character, or `DEFAULT_CHAR_DELAY_MS`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        char_delay_ms: Option<u64>,
    },
    /// Presses and releases a mouse button, once or twice.
    Click {
        id: String,
        enabled: bool,
        delay_ms: u64,
        button: MouseButton,
        clicks: u8,
        x: i32,
        y: i32,
    },
    /// Presses and releases a key while the modifiers are held.
    KeyPress {
        id: String,
        enabled: bool,
        delay_ms: u64,
        vk: u16,
        scan_code: u16,
        extended: bool,
        label: String,
        modifiers: Vec<KeyModifier>,
    },
    /// Repeats the steps up to the matching loop end. See `loops.rs`.
    LoopStart {
        id: String,
        enabled: bool,
        delay_ms: u64,
        /// How many times the steps run at most.
        count: u32,
    },
    LoopEnd {
        id: String,
        enabled: bool,
        delay_ms: u64,
    },
    SetVariable {
        id: String,
        enabled: bool,
        delay_ms: u64,
        name: String,
        change: VariableChange,
    },
}

pub const MAX_TYPED_CHARACTERS: usize = 10_000;
/// Some apps, such as Notepad, read a typed character late and then find the
/// newest one in its place. In Notepad on Windows 11, 20 ms still lost
/// characters and 30 ms did not.
pub const DEFAULT_CHAR_DELAY_MS: u64 = 50;

/// A modifier of a key press step. Playback uses the left key.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum KeyModifier {
    Ctrl,
    Shift,
    Alt,
    Win,
}

/// The Windows codes of one keyboard key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct KeyCodes {
    pub vk: u16,
    pub scan_code: u16,
    pub extended: bool,
}

impl KeyCodes {
    /// Playback sends the scan code when there is one, and the virtual key
    /// otherwise, so that is what tells two keys apart.
    pub(crate) fn is_same_key(self, other: Self) -> bool {
        if self.scan_code != 0 && other.scan_code != 0 {
            self.scan_code == other.scan_code && self.extended == other.extended
        } else {
            self.vk == other.vk
        }
    }
}

impl KeyModifier {
    pub(crate) fn codes(self) -> KeyCodes {
        let (vk, scan_code, extended) = match self {
            Self::Ctrl => (0xA2, 0x1D, false),
            Self::Shift => (0xA0, 0x2A, false),
            Self::Alt => (0xA4, 0x38, false),
            Self::Win => (0x5B, 0x5B, true),
        };
        KeyCodes {
            vk,
            scan_code,
            extended,
        }
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Ctrl => "Ctrl",
            Self::Shift => "Shift",
            Self::Alt => "Alt",
            Self::Win => "Win",
        }
    }

    /// Whether a key is this modifier, including the virtual key that stands
    /// for both its left and right keys.
    pub(crate) fn is_key(self, key: KeyCodes) -> bool {
        let either_side = match self {
            Self::Ctrl => 0x11,
            Self::Shift => 0x10,
            Self::Alt => 0x12,
            Self::Win => 0x5B,
        };
        self.codes().is_same_key(key) || (key.scan_code == 0 && key.vk == either_side)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum RecordingEdit {
    ReplaceAll,
    Insert { index: usize },
    ReplaceRange { start: usize, end: usize },
}

impl RecordingEdit {
    pub(crate) fn replaces_steps(&self) -> bool {
        !matches!(self, Self::Insert { .. })
    }
}

impl InputStep {
    pub(crate) fn id(&self) -> &str {
        match self {
            Self::KeyDown { id, .. }
            | Self::KeyUp { id, .. }
            | Self::MouseMove { id, .. }
            | Self::MouseDown { id, .. }
            | Self::MouseUp { id, .. }
            | Self::Wheel { id, .. }
            | Self::Wait { id, .. }
            | Self::TypeText { id, .. }
            | Self::Click { id, .. }
            | Self::KeyPress { id, .. }
            | Self::LoopStart { id, .. }
            | Self::LoopEnd { id, .. }
            | Self::SetVariable { id, .. } => id,
        }
    }
    /// Whether this step only steers the macro and sends no input.
    pub(crate) fn is_flow_step(&self) -> bool {
        matches!(
            self,
            Self::LoopStart { .. } | Self::LoopEnd { .. } | Self::SetVariable { .. }
        )
    }
    fn normalize_timing(&mut self) {
        if let Self::Wait { delay_ms, .. } = self {
            *delay_ms = 0;
        }
    }

    pub fn delay_ms(&self) -> u64 {
        match self {
            Self::KeyDown { delay_ms, .. }
            | Self::KeyUp { delay_ms, .. }
            | Self::MouseMove { delay_ms, .. }
            | Self::MouseDown { delay_ms, .. }
            | Self::MouseUp { delay_ms, .. }
            | Self::Wheel { delay_ms, .. }
            | Self::Wait { delay_ms, .. }
            | Self::TypeText { delay_ms, .. }
            | Self::Click { delay_ms, .. }
            | Self::KeyPress { delay_ms, .. }
            | Self::LoopStart { delay_ms, .. }
            | Self::LoopEnd { delay_ms, .. }
            | Self::SetVariable { delay_ms, .. } => *delay_ms,
        }
    }

    pub fn is_enabled(&self) -> bool {
        match self {
            Self::KeyDown { enabled, .. }
            | Self::KeyUp { enabled, .. }
            | Self::MouseMove { enabled, .. }
            | Self::MouseDown { enabled, .. }
            | Self::MouseUp { enabled, .. }
            | Self::Wheel { enabled, .. }
            | Self::Wait { enabled, .. }
            | Self::TypeText { enabled, .. }
            | Self::Click { enabled, .. }
            | Self::KeyPress { enabled, .. }
            | Self::LoopStart { enabled, .. }
            | Self::LoopEnd { enabled, .. }
            | Self::SetVariable { enabled, .. } => *enabled,
        }
    }

    /// Whether this step can start at a matched place. A release cannot: it
    /// belongs where its press was.
    pub(crate) fn can_move_to_match(&self) -> bool {
        match self {
            Self::MouseMove { .. }
            | Self::MouseDown { .. }
            | Self::Wheel { .. }
            | Self::Click { .. } => true,
            Self::MouseUp { .. }
            | Self::KeyDown { .. }
            | Self::KeyUp { .. }
            | Self::Wait { .. }
            | Self::TypeText { .. }
            | Self::KeyPress { .. }
            | Self::LoopStart { .. }
            | Self::LoopEnd { .. }
            | Self::SetVariable { .. } => false,
        }
    }

    pub(crate) fn position(&self) -> Option<(i32, i32)> {
        match self {
            Self::MouseMove { x, y, .. }
            | Self::MouseDown { x, y, .. }
            | Self::MouseUp { x, y, .. }
            | Self::Wheel { x, y, .. }
            | Self::Click { x, y, .. } => Some((*x, *y)),
            Self::KeyDown { .. }
            | Self::KeyUp { .. }
            | Self::Wait { .. }
            | Self::TypeText { .. }
            | Self::KeyPress { .. }
            | Self::LoopStart { .. }
            | Self::LoopEnd { .. }
            | Self::SetVariable { .. } => None,
        }
    }

    /// The same step at another pointer position. None for a step without one.
    pub(crate) fn at_position(&self, position: (i32, i32)) -> Option<Self> {
        let mut step = self.clone();
        match &mut step {
            Self::MouseMove { x, y, .. }
            | Self::MouseDown { x, y, .. }
            | Self::MouseUp { x, y, .. }
            | Self::Wheel { x, y, .. }
            | Self::Click { x, y, .. } => (*x, *y) = position,
            Self::KeyDown { .. }
            | Self::KeyUp { .. }
            | Self::Wait { .. }
            | Self::TypeText { .. }
            | Self::KeyPress { .. }
            | Self::LoopStart { .. }
            | Self::LoopEnd { .. }
            | Self::SetVariable { .. } => return None,
        }
        Some(step)
    }

    pub fn with_delay(mut self, new_delay_ms: u64) -> Self {
        match &mut self {
            Self::KeyDown { delay_ms, .. }
            | Self::KeyUp { delay_ms, .. }
            | Self::MouseMove { delay_ms, .. }
            | Self::MouseDown { delay_ms, .. }
            | Self::MouseUp { delay_ms, .. }
            | Self::Wheel { delay_ms, .. }
            | Self::Wait { delay_ms, .. }
            | Self::TypeText { delay_ms, .. }
            | Self::Click { delay_ms, .. }
            | Self::KeyPress { delay_ms, .. }
            | Self::LoopStart { delay_ms, .. }
            | Self::LoopEnd { delay_ms, .. }
            | Self::SetVariable { delay_ms, .. } => *delay_ms = new_delay_ms,
        }
        self
    }

    fn validate(&self) -> Result<(), String> {
        match self {
            Self::TypeText {
                text,
                char_delay_ms,
                ..
            } => {
                if text.is_empty() {
                    return Err("enter the text to type".into());
                }
                if text.chars().count() > MAX_TYPED_CHARACTERS {
                    return Err(format!(
                        "text to type can have at most {MAX_TYPED_CHARACTERS} characters"
                    ));
                }
                if text
                    .chars()
                    .any(|item| item.is_control() && item != '\n' && item != '\t')
                {
                    return Err("text to type contains an unsupported control character".into());
                }
                if char_delay_ms
                    .is_some_and(|delay| delay > crate::schema_v2::JSON_SAFE_UNSIGNED_INTEGER_MAX)
                {
                    return Err("the wait after each character is too long".into());
                }
                Ok(())
            }
            Self::Click { clicks, .. } if !matches!(clicks, 1 | 2) => {
                Err("a click step must click once or twice".into())
            }
            Self::KeyPress {
                vk,
                scan_code,
                extended,
                label,
                modifiers,
                ..
            } => {
                if label.trim().is_empty() {
                    return Err("key label is required".into());
                }
                let key = KeyCodes {
                    vk: *vk,
                    scan_code: *scan_code,
                    extended: *extended,
                };
                for (index, modifier) in modifiers.iter().enumerate() {
                    if modifiers[..index].contains(modifier) || modifier.is_key(key) {
                        return Err(format!("{} is used twice in a key press", modifier.label()));
                    }
                }
                let is_escape = key.is_same_key(KeyCodes {
                    vk: 0x1B,
                    scan_code: 0x01,
                    extended: false,
                });
                if is_escape
                    && modifiers.contains(&KeyModifier::Ctrl)
                    && modifiers.contains(&KeyModifier::Alt)
                {
                    return Err("Ctrl+Alt+Esc is reserved for emergency stop".into());
                }
                Ok(())
            }
            Self::LoopStart { count, .. } if !(1..=MAX_LOOP_PASSES).contains(count) => {
                Err(format!("a loop must run 1 to {MAX_LOOP_PASSES} times"))
            }
            Self::SetVariable { name, change, .. } => {
                validate_name(name)?;
                change.validate()
            }
            _ => Ok(()),
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum MouseButton {
    Left,
    Right,
    Middle,
    X1,
    X2,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(untagged, rename_all_fields = "camelCase")]
pub enum TargetWindow {
    Windows {
        hwnd: isize,
        process_id: u32,
        exe_name: String,
        exe_path: String,
        process_started_at: String,
        title: String,
    },
    Macos {
        platform: MacosTargetPlatform,
        target_id: String,
        label: String,
    },
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum MacosTargetPlatform {
    Macos,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum PermissionCapabilityState {
    Available,
    NotGranted,
    Error,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum HotkeyCapabilityState {
    Available,
    Unavailable,
    Error,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum SecureInputState {
    Clear,
    Active,
    Unknown,
    Error,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum UserSessionState {
    Active,
    Inactive,
    Unknown,
    Error,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum RuntimePlatform {
    Windows,
    Macos,
    Unsupported,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum InputCleanupState {
    Verified,
    Unverified,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CapabilityStatus<T> {
    pub state: T,
    pub detail: Option<String>,
}

impl<T> CapabilityStatus<T> {
    pub fn new(state: T, detail: Option<String>) -> Self {
        Self { state, detail }
    }
}

pub type PermissionCapability = CapabilityStatus<PermissionCapabilityState>;
pub type HotkeyCapability = CapabilityStatus<HotkeyCapabilityState>;
pub type SecureInputCapability = CapabilityStatus<SecureInputState>;
pub type UserSessionCapability = CapabilityStatus<UserSessionState>;
pub type InputCleanupCapability = CapabilityStatus<InputCleanupState>;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum CapabilityRequestKind {
    Recording,
    InputPosting,
    TargetControl,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CapabilityRequestAttempts {
    pub recording: bool,
    pub input_posting: bool,
    pub target_control: bool,
}

impl CapabilityRequestAttempts {
    pub fn mark(&mut self, capability: CapabilityRequestKind) -> bool {
        let attempted = match capability {
            CapabilityRequestKind::Recording => &mut self.recording,
            CapabilityRequestKind::InputPosting => &mut self.input_posting,
            CapabilityRequestKind::TargetControl => &mut self.target_control,
        };
        if *attempted {
            return false;
        }
        *attempted = true;
        true
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PlatformCapabilitySnapshot {
    pub revision: u64,
    pub platform: RuntimePlatform,
    pub recording: PermissionCapability,
    pub input_posting: PermissionCapability,
    pub target_control: PermissionCapability,
    pub hotkeys: HotkeyCapability,
    pub secure_input: SecureInputCapability,
    pub user_session: UserSessionCapability,
    pub input_cleanup: InputCleanupCapability,
    pub request_attempts: CapabilityRequestAttempts,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum TargetSelectionFailureKind {
    StaleTarget,
    MissingTarget,
    AmbiguousTarget,
    FocusRefused,
    PermissionLost,
    ProtectedDestination,
    Unsupported,
    BackendError,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MacosTargetIdentity {
    pub platform: MacosTargetPlatform,
    pub window_id: u32,
    pub process_id: u32,
    pub bundle_id: String,
    pub executable_path: String,
    pub process_started_at: String,
    pub user_session_id: String,
    pub title: String,
}

impl TryFrom<crate::schema_v2::SchemaV2WindowTarget> for MacosTargetIdentity {
    type Error = String;

    fn try_from(target: crate::schema_v2::SchemaV2WindowTarget) -> Result<Self, Self::Error> {
        match target {
            crate::schema_v2::SchemaV2WindowTarget::Macos {
                window_id,
                process_id,
                bundle_id,
                executable_path,
                process_started_at,
                user_session_id,
                title,
            } => Ok(Self {
                platform: MacosTargetPlatform::Macos,
                window_id,
                process_id,
                bundle_id,
                executable_path,
                process_started_at,
                user_session_id,
                title,
            }),
            crate::schema_v2::SchemaV2WindowTarget::Windows { .. } => {
                Err("macOS target selection returned a foreign platform identity".into())
            }
        }
    }
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(
    tag = "status",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum TargetSelectionOutcome {
    Selected {
        platform: MacosTargetPlatform,
        selection_id: String,
        label: String,
        target: MacosTargetIdentity,
    },
    Rejected {
        reason: TargetSelectionFailureKind,
        detail: String,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct GamepadInfo {
    pub id: String,
    pub name: String,
    pub power: Option<String>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum GamepadAvailability {
    Initializing,
    Available,
    Unavailable,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct GamepadRegistrationStatus {
    pub macro_id: String,
    pub device: Option<String>,
    pub button: String,
    pub registered: bool,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct GamepadStatus {
    pub revision: u64,
    pub availability: GamepadAvailability,
    pub error: Option<String>,
    pub restart_required: bool,
    pub devices: Vec<GamepadInfo>,
    pub registrations: Vec<GamepadRegistrationStatus>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct TriggerHealthStatus {
    pub revision: u64,
    pub dispatch_enabled: bool,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct HotkeyRegistrationStatus {
    pub macro_id: String,
    pub combo: String,
    pub registered: bool,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecordingStatus {
    pub active: bool,
    pub macro_id: Option<String>,
    pub macro_profile: Option<MacroProfile>,
    pub session_id: Option<String>,
    #[serde(default)]
    pub steps: Vec<InputStep>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub edit: Option<RecordingEdit>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub interrupted_reason: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecordingEvent {
    pub session_id: String,
    pub step: InputStep,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PlaybackStatus {
    pub state: PlaybackState,
    pub macro_id: Option<String>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum PlaybackState {
    Idle,
    Running,
    /// This app is in front, so the run waits before its next step.
    Waiting,
    Paused,
    Stopping,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TriggerFired {
    pub macro_id: String,
    pub source: String,
    pub generation: u64,
    pub trigger_revision: u64,
    /// Set when the start can still be ended or refused by the trigger itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trigger_run: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ScheduleSkip {
    pub macro_id: String,
    pub reason: String,
    pub skipped_at: UtcTimestamp,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ScheduleStatus {
    pub revision: u64,
    /// A safety stop happened and the user has not allowed schedules since.
    pub paused: bool,
    /// The latest skipped start of each macro that has not started since.
    pub skips: Vec<ScheduleSkip>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EmergencyStopStatus {
    pub hotkey: String,
    pub generation: u64,
    pub recording_stopped: bool,
    /// The stop keys finished a recording, which waits to be saved.
    pub recording_draft_retained: bool,
    pub trigger_restoration_error: Option<String>,
    pub playback: PlaybackStatus,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlatformSafetyStopStatus {
    pub reason: String,
    pub generation: u64,
    pub recording_stopped: bool,
    pub recording_draft_retained: bool,
    pub trigger_restoration_error: Option<String>,
    pub playback: PlaybackStatus,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EmergencyStopHotkeyStatus {
    pub hotkey: String,
    pub generation: u64,
    pub registered: bool,
    pub error: Option<String>,
}

pub fn new_step_id() -> String {
    Uuid::new_v4().to_string()
}
