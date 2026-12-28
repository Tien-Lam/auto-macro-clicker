use std::{collections::HashSet, fmt};

use serde::{
    de::{DeserializeSeed, MapAccess, SeqAccess, Visitor},
    Deserialize, Deserializer, Serialize, Serializer,
};
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::run_settings::MIN_UNTIL_STOPPED_DELAY_MS;
use crate::shortcut::{parse_shortcut, ShortcutPlatform};
use crate::timestamp::UtcTimestamp;

pub const MACRO_SCHEMA_VERSION_V2: u32 = 2;
pub const JSON_SAFE_UNSIGNED_INTEGER_MAX: u64 = 9_007_199_254_740_991;

/// A schema-version marker that can only serialize or deserialize as `2`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SchemaVersion2;

impl Serialize for SchemaVersion2 {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_u32(MACRO_SCHEMA_VERSION_V2)
    }
}

impl<'de> Deserialize<'de> for SchemaVersion2 {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let version = u32::deserialize(deserializer)?;
        if version == MACRO_SCHEMA_VERSION_V2 {
            Ok(Self)
        } else {
            Err(serde::de::Error::custom(format!(
                "expected macro schema version {MACRO_SCHEMA_VERSION_V2}, found {version}"
            )))
        }
    }
}

/// Unsigned integer that round-trips exactly through a JavaScript `number`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct JsonSafeU64(u64);

impl JsonSafeU64 {
    pub fn new(value: u64) -> Result<Self, String> {
        if value <= JSON_SAFE_UNSIGNED_INTEGER_MAX {
            Ok(Self(value))
        } else {
            Err(format!(
                "value {value} exceeds JavaScript's safe integer maximum {JSON_SAFE_UNSIGNED_INTEGER_MAX}"
            ))
        }
    }

    pub const fn get(self) -> u64 {
        self.0
    }
}

impl Serialize for JsonSafeU64 {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_u64(self.0)
    }
}

impl<'de> Deserialize<'de> for JsonSafeU64 {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let value = u64::deserialize(deserializer)?;
        Self::new(value).map_err(serde::de::Error::custom)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MacroPlatform {
    Windows,
    Macos,
}

impl fmt::Display for MacroPlatform {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::Windows => "windows",
            Self::Macos => "macos",
        })
    }
}

/// The reserved platform/version discriminator for every schema-v2 macro. The
/// future concrete profile type must own these top-level fields directly; it must
/// not flatten an unrestricted body that could shadow them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "platform",
    rename_all = "lowercase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum SchemaV2MacroOrigin {
    Windows { schema_version: SchemaVersion2 },
    Macos { schema_version: SchemaVersion2 },
}

impl SchemaV2MacroOrigin {
    pub const fn windows() -> Self {
        Self::Windows {
            schema_version: SchemaVersion2,
        }
    }

    pub const fn macos() -> Self {
        Self::Macos {
            schema_version: SchemaVersion2,
        }
    }

    pub const fn platform(self) -> MacroPlatform {
        match self {
            Self::Windows { .. } => MacroPlatform::Windows,
            Self::Macos { .. } => MacroPlatform::Macos,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "platform",
    rename_all = "lowercase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum SchemaV2WindowTarget {
    Windows {
        hwnd: JsonSafeU64,
        process_id: u32,
        exe_name: String,
        exe_path: String,
        process_started_at: String,
        title: String,
    },
    Macos {
        window_id: u32,
        process_id: u32,
        bundle_id: String,
        executable_path: String,
        process_started_at: String,
        user_session_id: String,
        title: String,
    },
}

impl SchemaV2WindowTarget {
    pub const fn platform(&self) -> MacroPlatform {
        match self {
            Self::Windows { .. } => MacroPlatform::Windows,
            Self::Macos { .. } => MacroPlatform::Macos,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum SchemaV2TargetSpec {
    Global {
        platform: MacroPlatform,
    },
    Window {
        #[serde(flatten)]
        target: SchemaV2WindowTarget,
    },
}

impl<'de> Deserialize<'de> for SchemaV2TargetSpec {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let mut raw = Value::deserialize(deserializer)?;
        let object = raw
            .as_object_mut()
            .ok_or_else(|| serde::de::Error::custom("target must be a JSON object"))?;
        let kind = object
            .get("kind")
            .and_then(Value::as_str)
            .ok_or_else(|| serde::de::Error::custom("target kind must be a string"))?
            .to_owned();
        let platform = object
            .get("platform")
            .and_then(Value::as_str)
            .ok_or_else(|| serde::de::Error::custom("target platform must be a string"))?
            .to_owned();

        let allowed_fields: &[&str] = match (kind.as_str(), platform.as_str()) {
            ("global", "windows" | "macos") => &["kind", "platform"],
            ("window", "windows") => &[
                "kind",
                "platform",
                "hwnd",
                "processId",
                "exeName",
                "exePath",
                "processStartedAt",
                "title",
            ],
            ("window", "macos") => &[
                "kind",
                "platform",
                "windowId",
                "processId",
                "bundleId",
                "executablePath",
                "processStartedAt",
                "userSessionId",
                "title",
            ],
            (unknown, _) if unknown != "global" && unknown != "window" => {
                return Err(serde::de::Error::custom(format!(
                    "unknown target kind `{unknown}`"
                )))
            }
            (_, unknown) => {
                return Err(serde::de::Error::custom(format!(
                    "unknown target platform `{unknown}`"
                )))
            }
        };

        if let Some(unknown) = object
            .keys()
            .find(|field| !allowed_fields.contains(&field.as_str()))
        {
            return Err(serde::de::Error::custom(format!(
                "unknown field `{unknown}` in {platform} {kind} target"
            )));
        }

        if kind == "global" {
            let platform = serde_json::from_value(
                object
                    .get("platform")
                    .cloned()
                    .expect("platform checked above"),
            )
            .map_err(serde::de::Error::custom)?;
            return Ok(Self::Global { platform });
        }

        object.remove("kind");
        let target = serde_json::from_value(raw).map_err(serde::de::Error::custom)?;
        Ok(Self::Window { target })
    }
}

impl SchemaV2TargetSpec {
    pub const fn platform(&self) -> MacroPlatform {
        match self {
            Self::Global { platform } => *platform,
            Self::Window { target } => target.platform(),
        }
    }
}

/// Labels are retained for display only. Dispatch identity is always the native
/// numeric payload inside the matching platform variant.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "platform",
    rename_all = "lowercase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum SchemaV2NativeKey {
    Windows {
        vk: u16,
        scan_code: u16,
        extended: bool,
        label: String,
    },
    Macos {
        key_code: u16,
        label: String,
    },
}

impl SchemaV2NativeKey {
    pub const fn platform(&self) -> MacroPlatform {
        match self {
            Self::Windows { .. } => MacroPlatform::Windows,
            Self::Macos { .. } => MacroPlatform::Macos,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SchemaV2MouseButton {
    Left,
    Right,
    Middle,
    X1,
    X2,
}

/// A finite JSON number. JSON cannot spell NaN or infinity, and the renderer
/// contract applies the same restriction before constructing v2 payloads.
#[derive(Debug, Clone, Copy, PartialEq, PartialOrd)]
pub struct FiniteF64(f64);

impl FiniteF64 {
    pub fn new(value: f64) -> Result<Self, String> {
        if value.is_finite() {
            // Treat negative zero as the same coordinate/value as positive zero
            // so equivalent topologies have one fingerprint.
            Ok(Self(if value == 0.0 { 0.0 } else { value }))
        } else {
            Err("value must be a finite JSON number".into())
        }
    }

    pub const fn get(self) -> f64 {
        self.0
    }
}

impl Serialize for FiniteF64 {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_f64(self.0)
    }
}

impl<'de> Deserialize<'de> for FiniteF64 {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        Self::new(f64::deserialize(deserializer)?).map_err(serde::de::Error::custom)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SchemaV2DisplayBounds {
    x: FiniteF64,
    y: FiniteF64,
    width: FiniteF64,
    height: FiniteF64,
}

impl SchemaV2DisplayBounds {
    pub fn new(x: f64, y: f64, width: f64, height: f64) -> Result<Self, String> {
        let bounds = Self {
            x: FiniteF64::new(x)?,
            y: FiniteF64::new(y)?,
            width: FiniteF64::new(width)?,
            height: FiniteF64::new(height)?,
        };
        bounds.validate()?;
        Ok(bounds)
    }

    fn validate(&self) -> Result<(), String> {
        if self.width.get() <= 0.0 || self.height.get() <= 0.0 {
            return Err("display bounds must have positive width and height".into());
        }
        if !(self.x.get() + self.width.get()).is_finite()
            || !(self.y.get() + self.height.get()).is_finite()
        {
            return Err("display bounds endpoints must remain finite".into());
        }
        Ok(())
    }

    fn contains(&self, x: f64, y: f64) -> bool {
        x >= self.x.get()
            && x < self.x.get() + self.width.get()
            && y >= self.y.get()
            && y < self.y.get() + self.height.get()
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SchemaV2DisplaySnapshot {
    display_id: u32,
    main: bool,
    bounds: SchemaV2DisplayBounds,
    pixels_wide: u32,
    pixels_high: u32,
    points_to_pixels_x: FiniteF64,
    points_to_pixels_y: FiniteF64,
}

impl SchemaV2DisplaySnapshot {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        display_id: u32,
        main: bool,
        bounds: SchemaV2DisplayBounds,
        pixels_wide: u32,
        pixels_high: u32,
        points_to_pixels_x: f64,
        points_to_pixels_y: f64,
    ) -> Result<Self, String> {
        let display = Self {
            display_id,
            main,
            bounds,
            pixels_wide,
            pixels_high,
            points_to_pixels_x: FiniteF64::new(points_to_pixels_x)?,
            points_to_pixels_y: FiniteF64::new(points_to_pixels_y)?,
        };
        display.validate()?;
        Ok(display)
    }

    fn validate(&self) -> Result<(), String> {
        self.bounds.validate()?;
        if self.pixels_wide == 0 || self.pixels_high == 0 {
            return Err("display pixel dimensions must be positive".into());
        }
        if self.points_to_pixels_x.get() <= 0.0 || self.points_to_pixels_y.get() <= 0.0 {
            return Err("display point-to-pixel ratios must be positive".into());
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SchemaV2DisplayTopology {
    fingerprint: String,
    displays: Vec<SchemaV2DisplaySnapshot>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RawSchemaV2DisplayTopology {
    fingerprint: String,
    displays: Vec<SchemaV2DisplaySnapshot>,
}

impl SchemaV2DisplayTopology {
    pub fn new(mut displays: Vec<SchemaV2DisplaySnapshot>) -> Result<Self, String> {
        validate_and_sort_displays(&mut displays)?;
        let fingerprint = topology_fingerprint(&displays);
        Ok(Self {
            fingerprint,
            displays,
        })
    }

    pub fn fingerprint(&self) -> &str {
        &self.fingerprint
    }

    pub fn displays(&self) -> &[SchemaV2DisplaySnapshot] {
        &self.displays
    }
}

impl<'de> Deserialize<'de> for SchemaV2DisplayTopology {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let raw = RawSchemaV2DisplayTopology::deserialize(deserializer)?;
        let topology = Self::new(raw.displays).map_err(serde::de::Error::custom)?;
        if raw.fingerprint != topology.fingerprint {
            return Err(serde::de::Error::custom(
                "display topology fingerprint does not match its canonical display snapshot",
            ));
        }
        Ok(topology)
    }
}

fn validate_and_sort_displays(displays: &mut [SchemaV2DisplaySnapshot]) -> Result<(), String> {
    if displays.is_empty() {
        return Err("display topology must contain at least one display".into());
    }
    for display in displays.iter() {
        display.validate()?;
    }
    displays.sort_unstable_by_key(|display| display.display_id);
    if displays
        .windows(2)
        .any(|pair| pair[0].display_id == pair[1].display_id)
    {
        return Err("display topology contains a duplicate displayId".into());
    }
    if displays.iter().filter(|display| display.main).count() != 1 {
        return Err("display topology must contain exactly one main display".into());
    }
    Ok(())
}

fn topology_fingerprint(displays: &[SchemaV2DisplaySnapshot]) -> String {
    let mut canonical = String::from("amc-display-topology-v1");
    for display in displays {
        use std::fmt::Write as _;
        write!(
            canonical,
            "|{}:{}:{:016x}:{:016x}:{:016x}:{:016x}:{}:{}:{:016x}:{:016x}",
            display.display_id,
            u8::from(display.main),
            display.bounds.x.get().to_bits(),
            display.bounds.y.get().to_bits(),
            display.bounds.width.get().to_bits(),
            display.bounds.height.get().to_bits(),
            display.pixels_wide,
            display.pixels_high,
            display.points_to_pixels_x.get().to_bits(),
            display.points_to_pixels_y.get().to_bits(),
        )
        .expect("writing to a String cannot fail");
    }
    format!("sha256:{:x}", Sha256::digest(canonical.as_bytes()))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SchemaV2PointerSpace {
    MacosQuartzGlobalPoints,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SchemaV2PointerPosition {
    pub space: SchemaV2PointerSpace,
    pub x: FiniteF64,
    pub y: FiniteF64,
    pub topology: SchemaV2DisplayTopology,
}

impl SchemaV2PointerPosition {
    pub fn macos_quartz_global(
        x: f64,
        y: f64,
        topology: SchemaV2DisplayTopology,
    ) -> Result<Self, String> {
        Ok(Self {
            space: SchemaV2PointerSpace::MacosQuartzGlobalPoints,
            x: FiniteF64::new(x)?,
            y: FiniteF64::new(y)?,
            topology,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SchemaV2PointerMappingStatus {
    Exact,
    OutOfBounds,
    Ambiguous,
    TopologyChanged,
}

pub fn classify_macos_pointer_mapping(
    recorded: &SchemaV2PointerPosition,
    current: &SchemaV2DisplayTopology,
) -> SchemaV2PointerMappingStatus {
    if recorded.topology.fingerprint != current.fingerprint {
        return SchemaV2PointerMappingStatus::TopologyChanged;
    }
    match current
        .displays
        .iter()
        .filter(|display| display.bounds.contains(recorded.x.get(), recorded.y.get()))
        .count()
    {
        0 => SchemaV2PointerMappingStatus::OutOfBounds,
        1 => SchemaV2PointerMappingStatus::Exact,
        _ => SchemaV2PointerMappingStatus::Ambiguous,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SchemaV2ScrollAxis {
    Vertical,
    Horizontal,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SchemaV2ScrollUnit {
    Line,
    Pixel,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SchemaV2MomentumPhase {
    None,
    Began,
    Changed,
    Ended,
    Cancelled,
    MayBegin,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SchemaV2ScrollPhase {
    None,
    Began,
    Changed,
    Ended,
    Cancelled,
    MayBegin,
}

/// Stored support metadata is diagnostic only. A backend must still apply its
/// current capability and safety gates before dispatch.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "status",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum SchemaV2ScrollSupport {
    Supported,
    Unverified { reason: String },
    Unsupported { reason: String },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SchemaV2ScrollDelta {
    pub axis: SchemaV2ScrollAxis,
    pub unit: SchemaV2ScrollUnit,
    pub delta: FiniteF64,
    pub precise: bool,
    pub direction_inverted_from_device: bool,
    pub phase: SchemaV2ScrollPhase,
    pub momentum_phase: SchemaV2MomentumPhase,
    pub support: SchemaV2ScrollSupport,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum SchemaV2TriggerSpec {
    Manual,
    Hotkey {
        combo: String,
    },
    GamepadButton {
        #[serde(deserialize_with = "deserialize_required_option")]
        device: Option<String>,
        button: SchemaV2GamepadButton,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SchemaV2GamepadButton {
    South,
    East,
    North,
    West,
    C,
    Z,
    LeftTrigger,
    LeftTrigger2,
    RightTrigger,
    RightTrigger2,
    Select,
    Start,
    Mode,
    LeftThumb,
    RightThumb,
    DPadUp,
    DPadDown,
    DPadLeft,
    DPadRight,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SchemaV2PlaybackConfig {
    pub repeat_count: u32,
    #[serde(deserialize_with = "deserialize_required_option")]
    pub duration_ms: Option<JsonSafeU64>,
    pub initial_delay_ms: JsonSafeU64,
    pub repeat_delay_ms: JsonSafeU64,
    pub timing_mode: SchemaV2TimingMode,
    pub fixed_step_delay_ms: JsonSafeU64,
    /// Left out of the stored macro when off, like the same settings of version 1.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub run_until_stopped: bool,
    /// Click where the pointer is instead of at the recorded position.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub use_current_position: bool,
}

fn deserialize_required_option<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::<T>::deserialize(deserializer)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SchemaV2TimingMode {
    Recorded,
    Fixed,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum SchemaV2InputStep {
    KeyDown {
        id: String,
        enabled: bool,
        delay_ms: JsonSafeU64,
        key: SchemaV2NativeKey,
    },
    KeyUp {
        id: String,
        enabled: bool,
        delay_ms: JsonSafeU64,
        key: SchemaV2NativeKey,
    },
    PointerMove {
        id: String,
        enabled: bool,
        delay_ms: JsonSafeU64,
        position: SchemaV2PointerPosition,
    },
    ButtonDown {
        id: String,
        enabled: bool,
        delay_ms: JsonSafeU64,
        button: SchemaV2MouseButton,
        position: SchemaV2PointerPosition,
    },
    ButtonUp {
        id: String,
        enabled: bool,
        delay_ms: JsonSafeU64,
        button: SchemaV2MouseButton,
        position: SchemaV2PointerPosition,
    },
    Scroll {
        id: String,
        enabled: bool,
        delay_ms: JsonSafeU64,
        position: SchemaV2PointerPosition,
        scroll: SchemaV2ScrollDelta,
    },
    Wait {
        id: String,
        enabled: bool,
        delay_ms: JsonSafeU64,
        duration_ms: JsonSafeU64,
    },
}

impl SchemaV2InputStep {
    pub(crate) fn id(&self) -> &str {
        match self {
            Self::KeyDown { id, .. }
            | Self::KeyUp { id, .. }
            | Self::PointerMove { id, .. }
            | Self::ButtonDown { id, .. }
            | Self::ButtonUp { id, .. }
            | Self::Scroll { id, .. }
            | Self::Wait { id, .. } => id,
        }
    }

    pub(crate) fn platform(&self) -> Option<MacroPlatform> {
        match self {
            Self::KeyDown { key, .. } | Self::KeyUp { key, .. } => Some(key.platform()),
            Self::PointerMove { .. }
            | Self::ButtonDown { .. }
            | Self::ButtonUp { .. }
            | Self::Scroll { .. } => Some(MacroPlatform::Macos),
            Self::Wait { .. } => None,
        }
    }
}

/// Strict, complete schema-v2 import boundary. V2 remains inactive in the
/// runtime store until migration and renderer synchronization explicitly enable
/// it, but imports can already be validated and retained without coercion.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SchemaV2MacroProfile {
    pub schema_version: SchemaVersion2,
    pub platform: MacroPlatform,
    pub id: String,
    pub name: String,
    pub target: SchemaV2TargetSpec,
    pub trigger: SchemaV2TriggerSpec,
    pub playback: SchemaV2PlaybackConfig,
    pub steps: Vec<SchemaV2InputStep>,
    pub notes: String,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SchemaV2ImportSummary {
    pub platform: MacroPlatform,
    pub id: String,
    pub name: String,
    pub active: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MacroImportInspection {
    pub schema_version: u32,
}

impl SchemaV2MacroProfile {
    /// Build the complete native payload only after the containing profile has
    /// passed strict validation. Callers cannot accidentally validate a subset
    /// that omits pointer, scroll, or key steps.
    pub fn platform_payload(&self) -> Result<SchemaV2PlatformPayload, String> {
        self.validate()?;
        let origin = match self.platform {
            MacroPlatform::Windows => SchemaV2MacroOrigin::windows(),
            MacroPlatform::Macos => SchemaV2MacroOrigin::macos(),
        };
        Ok(SchemaV2PlatformPayload {
            origin,
            target: self.target.clone(),
            steps: self.steps.clone(),
        })
    }

    pub(crate) fn validate(&self) -> Result<(), String> {
        require_nonempty(&self.id, "macro id")?;
        require_nonempty(&self.name, "macro name")?;
        validate_target_identity(&self.target)?;
        if self.target.platform() != self.platform {
            return Err(format!(
                "{} macro contains {} target identity",
                self.platform,
                self.target.platform()
            ));
        }
        validate_trigger(&self.trigger, self.platform)?;
        if self.playback.repeat_count == 0 {
            return Err("playback repeatCount must be at least 1".into());
        }
        if self
            .playback
            .duration_ms
            .is_some_and(|value| value.get() == 0)
        {
            return Err("playback durationMs must be positive when present".into());
        }
        if self.playback.run_until_stopped
            && self.playback.repeat_delay_ms.get() < MIN_UNTIL_STOPPED_DELAY_MS
        {
            return Err(format!(
                "a macro that runs until stopped needs at least {MIN_UNTIL_STOPPED_DELAY_MS} ms between runs"
            ));
        }
        let mut step_ids = HashSet::with_capacity(self.steps.len());
        for (index, step) in self.steps.iter().enumerate() {
            require_nonempty(step.id(), &format!("step {} id", index + 1))?;
            if !step_ids.insert(step.id()) {
                return Err(format!("step {} duplicates id '{}'", index + 1, step.id()));
            }
            if let Some(step_platform) = step.platform() {
                if step_platform != self.platform {
                    return Err(format!(
                        "{} macro contains {} native step at index {index}",
                        self.platform, step_platform
                    ));
                }
            }
            if let SchemaV2InputStep::KeyDown { key, .. } | SchemaV2InputStep::KeyUp { key, .. } =
                step
            {
                match key {
                    SchemaV2NativeKey::Windows { label, .. }
                    | SchemaV2NativeKey::Macos { label, .. } => {
                        require_nonempty(label, &format!("step {} key label", index + 1))?;
                    }
                }
            }
        }
        let created_at = parse_timestamp(&self.created_at, "createdAt")?;
        let updated_at = parse_timestamp(&self.updated_at, "updatedAt")?;
        if updated_at < created_at {
            return Err("updatedAt must not be earlier than createdAt".into());
        }
        Ok(())
    }

    fn summary(&self) -> SchemaV2ImportSummary {
        SchemaV2ImportSummary {
            platform: self.platform,
            id: self.id.clone(),
            name: self.name.clone(),
            active: false,
        }
    }
}

pub fn validate_schema_v2_import(raw: &str) -> Result<SchemaV2ImportSummary, String> {
    reject_duplicate_json_fields(raw)?;
    let profile: SchemaV2MacroProfile = serde_json::from_str(raw)
        .map_err(|error| format!("schema v2 import is invalid: {error}"))?;
    profile.validate()?;
    Ok(profile.summary())
}

/// Classify raw import JSON before the renderer selects its legacy or v2 path.
/// Duplicate fields are rejected first so conflicting schemaVersion members can
/// never bypass the strict v2 boundary.
pub fn inspect_macro_import(raw: &str) -> Result<MacroImportInspection, String> {
    reject_duplicate_json_fields(raw)?;
    let value: Value =
        serde_json::from_str(raw).map_err(|error| format!("import is not valid JSON: {error}"))?;
    let object = value
        .as_object()
        .ok_or_else(|| "import must contain one macro profile object".to_owned())?;
    let schema_version = match object.get("schemaVersion") {
        None | Some(Value::Null) => 1,
        Some(value) => serde_json::from_value::<u32>(value.clone())
            .map_err(|_| "import schemaVersion must be an unsigned 32-bit integer".to_owned())?,
    };
    Ok(MacroImportInspection { schema_version })
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MacroImportEntry {
    pub name: String,
    pub raw: String,
    /// The macro store could not load this entry without dropping data.
    pub unreadable: bool,
}

/// Split an "Export all" list into its entries. Each entry keeps its exact
/// source text, so later validation sees what the file really contained. An
/// entry with duplicate fields or invalid numbers is marked, not fatal, because
/// it must not block the others.
pub fn split_macro_import(raw: &str) -> Result<Vec<MacroImportEntry>, String> {
    let entries: Vec<Box<serde_json::value::RawValue>> = serde_json::from_str(raw)
        .map_err(|_| "import must contain a list of macro profiles".to_owned())?;
    Ok(entries
        .into_iter()
        .enumerate()
        .map(|(index, entry)| {
            let name = serde_json::from_str::<Value>(entry.get())
                .ok()
                .and_then(|value| value.get("name")?.as_str().map(str::to_owned))
                .filter(|name| !name.trim().is_empty())
                .unwrap_or_else(|| format!("Entry {}", index + 1));
            MacroImportEntry {
                name,
                raw: entry.get().to_owned(),
                unreadable: reject_duplicate_json_fields(entry.get()).is_err(),
            }
        })
        .collect())
}

/// Serde's ordinary struct deserializers reject duplicate declared fields, but
/// the custom target discriminator must inspect a `Value` before selecting its
/// concrete variant. Reject duplicates recursively before that conversion so a
/// later key can never hide an unknown or conflicting earlier discriminator.
pub(crate) fn reject_duplicate_json_fields(raw: &str) -> Result<(), String> {
    let mut deserializer = serde_json::Deserializer::from_str(raw);
    RejectDuplicateJsonFields
        .deserialize(&mut deserializer)
        .and_then(|()| deserializer.end())
        .map_err(|error| format!("schema v2 import is invalid: {error}"))
}

#[derive(Clone, Copy)]
struct RejectDuplicateJsonFields;

impl<'de> DeserializeSeed<'de> for RejectDuplicateJsonFields {
    type Value = ();

    fn deserialize<D>(self, deserializer: D) -> Result<Self::Value, D::Error>
    where
        D: Deserializer<'de>,
    {
        deserializer.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for RejectDuplicateJsonFields {
    type Value = ();

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("a JSON value without duplicate object fields")
    }

    fn visit_bool<E>(self, _value: bool) -> Result<Self::Value, E> {
        Ok(())
    }

    fn visit_i64<E>(self, _value: i64) -> Result<Self::Value, E> {
        Ok(())
    }

    fn visit_u64<E>(self, _value: u64) -> Result<Self::Value, E> {
        Ok(())
    }

    fn visit_f64<E>(self, _value: f64) -> Result<Self::Value, E> {
        Ok(())
    }

    fn visit_str<E>(self, _value: &str) -> Result<Self::Value, E> {
        Ok(())
    }

    fn visit_string<E>(self, _value: String) -> Result<Self::Value, E> {
        Ok(())
    }

    fn visit_none<E>(self) -> Result<Self::Value, E> {
        Ok(())
    }

    fn visit_unit<E>(self) -> Result<Self::Value, E> {
        Ok(())
    }

    fn visit_seq<A>(self, mut sequence: A) -> Result<Self::Value, A::Error>
    where
        A: SeqAccess<'de>,
    {
        while sequence.next_element_seed(self)?.is_some() {}
        Ok(())
    }

    fn visit_map<A>(self, mut object: A) -> Result<Self::Value, A::Error>
    where
        A: MapAccess<'de>,
    {
        let mut fields = HashSet::new();
        while let Some(field) = object.next_key::<String>()? {
            if !fields.insert(field.clone()) {
                return Err(serde::de::Error::custom(format!(
                    "duplicate object field `{field}`"
                )));
            }
            object.next_value_seed(self)?;
        }
        Ok(())
    }
}

fn validate_target_identity(target: &SchemaV2TargetSpec) -> Result<(), String> {
    match target {
        SchemaV2TargetSpec::Global { .. } => Ok(()),
        SchemaV2TargetSpec::Window {
            target:
                SchemaV2WindowTarget::Windows {
                    hwnd,
                    process_id,
                    exe_name,
                    exe_path,
                    process_started_at,
                    ..
                },
        } => {
            if hwnd.get() == 0 || *process_id == 0 {
                return Err("Windows window target requires nonzero hwnd and processId".into());
            }
            require_nonempty(exe_name, "Windows target exeName")?;
            require_nonempty(exe_path, "Windows target exePath")?;
            require_nonempty(process_started_at, "Windows target processStartedAt")
        }
        SchemaV2TargetSpec::Window {
            target:
                SchemaV2WindowTarget::Macos {
                    window_id,
                    process_id,
                    bundle_id,
                    executable_path,
                    process_started_at,
                    user_session_id,
                    ..
                },
        } => {
            if *window_id == 0 || *process_id == 0 {
                return Err("macOS window target requires nonzero windowId and processId".into());
            }
            require_nonempty(bundle_id, "macOS target bundleId")?;
            require_nonempty(executable_path, "macOS target executablePath")?;
            require_nonempty(process_started_at, "macOS target processStartedAt")?;
            require_nonempty(user_session_id, "macOS target userSessionId")
        }
    }
}

fn validate_trigger(trigger: &SchemaV2TriggerSpec, platform: MacroPlatform) -> Result<(), String> {
    match trigger {
        SchemaV2TriggerSpec::Manual => Ok(()),
        SchemaV2TriggerSpec::Hotkey { combo } => {
            require_nonempty(combo, "hotkey combo")?;
            let platform = match platform {
                MacroPlatform::Windows => ShortcutPlatform::Windows,
                MacroPlatform::Macos => ShortcutPlatform::Macos,
            };
            parse_shortcut(combo, platform).map(|_| ())
        }
        SchemaV2TriggerSpec::GamepadButton { device, .. } => {
            if device.as_ref().is_some_and(|value| value.trim().is_empty()) {
                return Err("gamepad device must be nonempty when present".into());
            }
            Ok(())
        }
    }
}

fn require_nonempty(value: &str, field: &str) -> Result<(), String> {
    if value.trim().is_empty() {
        Err(format!("{field} must be nonempty"))
    } else {
        Ok(())
    }
}

fn parse_timestamp(value: &str, field: &str) -> Result<UtcTimestamp, String> {
    UtcTimestamp::parse_rfc3339(value)
        .ok_or_else(|| format!("{field} must be an RFC 3339 timestamp"))
}

pub fn classify_stored_schema_v2_pointer(
    raw: Value,
) -> StoredSchemaV2Value<SchemaV2PointerPosition> {
    classify_stored_schema_v2(raw)
}

pub fn classify_stored_schema_v2_scroll(raw: Value) -> StoredSchemaV2Value<SchemaV2ScrollDelta> {
    classify_stored_schema_v2(raw)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlatformContractError {
    ForeignMacro {
        backend: MacroPlatform,
        macro_platform: MacroPlatform,
    },
    TargetMismatch {
        macro_platform: MacroPlatform,
        target_platform: MacroPlatform,
    },
    StepMismatch {
        macro_platform: MacroPlatform,
        step_platform: MacroPlatform,
        index: usize,
    },
    UnsupportedTargetMode {
        backend: MacroPlatform,
        kind: &'static str,
    },
}

impl fmt::Display for PlatformContractError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ForeignMacro {
                backend,
                macro_platform,
            } => write!(
                formatter,
                "{backend} backend refuses {macro_platform} macro payload"
            ),
            Self::TargetMismatch {
                macro_platform,
                target_platform,
            } => write!(
                formatter,
                "{macro_platform} macro contains {target_platform} target payload"
            ),
            Self::StepMismatch {
                macro_platform,
                step_platform,
                index,
            } => write!(
                formatter,
                "{macro_platform} macro contains {step_platform} native step payload at index {index}"
            ),
            Self::UnsupportedTargetMode { backend, kind } => {
                write!(
                    formatter,
                    "{backend} backend does not support {kind} targets"
                )
            }
        }
    }
}

impl std::error::Error for PlatformContractError {}

/// Complete platform-bearing subset extracted from a schema-v2 profile. This is
/// not dispatch authorization; later capability, identity, focus, and lifecycle
/// gates remain mandatory.
#[derive(Debug, Clone, PartialEq)]
pub struct SchemaV2PlatformPayload {
    origin: SchemaV2MacroOrigin,
    target: SchemaV2TargetSpec,
    steps: Vec<SchemaV2InputStep>,
}

/// Refuse foreign or internally mixed native identities before a backend is
/// allowed to interpret the platform-bearing payload.
pub fn validate_backend_platform_payload(
    backend: MacroPlatform,
    payload: &SchemaV2PlatformPayload,
) -> Result<(), PlatformContractError> {
    let macro_platform = payload.origin.platform();
    if macro_platform != backend {
        return Err(PlatformContractError::ForeignMacro {
            backend,
            macro_platform,
        });
    }

    let target_platform = payload.target.platform();
    if target_platform != macro_platform {
        return Err(PlatformContractError::TargetMismatch {
            macro_platform,
            target_platform,
        });
    }

    if backend == MacroPlatform::Macos
        && matches!(payload.target, SchemaV2TargetSpec::Global { .. })
    {
        return Err(PlatformContractError::UnsupportedTargetMode {
            backend,
            kind: "global",
        });
    }

    for (index, step) in payload.steps.iter().enumerate() {
        if let Some(step_platform) = step.platform() {
            if step_platform != macro_platform {
                return Err(PlatformContractError::StepMismatch {
                    macro_platform,
                    step_platform,
                    index,
                });
            }
        }
    }

    Ok(())
}

/// Existing stored values must remain recoverable even when a future platform,
/// target, or key discriminator is unknown to this build. Import policy remains
/// strict and is intentionally separate from this storage representation.
#[derive(Debug, Clone, PartialEq)]
pub enum StoredSchemaV2Value<T> {
    Supported(T),
    Unsupported { raw: Value, error: String },
}

fn classify_stored_schema_v2<T: for<'de> Deserialize<'de>>(raw: Value) -> StoredSchemaV2Value<T> {
    match serde_json::from_value(raw.clone()) {
        Ok(value) => StoredSchemaV2Value::Supported(value),
        Err(error) => StoredSchemaV2Value::Unsupported {
            raw,
            error: error.to_string(),
        },
    }
}

pub fn classify_stored_schema_v2_origin(raw: Value) -> StoredSchemaV2Value<SchemaV2MacroOrigin> {
    classify_stored_schema_v2(raw)
}

pub fn classify_stored_schema_v2_target(raw: Value) -> StoredSchemaV2Value<SchemaV2TargetSpec> {
    classify_stored_schema_v2(raw)
}

pub fn classify_stored_schema_v2_native_key(raw: Value) -> StoredSchemaV2Value<SchemaV2NativeKey> {
    classify_stored_schema_v2(raw)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::model::{InputStep, MacroProfile, CURRENT_MACRO_SCHEMA_VERSION};

    #[test]
    fn raw_import_inspection_rejects_conflicting_schema_fields_before_routing() {
        assert_eq!(
            inspect_macro_import(r#"{"name":"Legacy"}"#).unwrap(),
            MacroImportInspection { schema_version: 1 }
        );
        assert_eq!(
            inspect_macro_import(r#"{"schemaVersion":2}"#).unwrap(),
            MacroImportInspection { schema_version: 2 }
        );
        assert!(
            inspect_macro_import(r#"{"schemaVersion":2,"schemaVersion":1}"#)
                .unwrap_err()
                .contains("duplicate")
        );
    }

    #[test]
    fn exported_lists_split_into_exact_entries_and_reject_other_shapes() {
        let raw = r#"[{"name":"One","n":18446744073709551616}, {"schemaVersion":2,"id":"two"}, 7]"#;
        let entries = split_macro_import(raw).unwrap();
        assert_eq!(entries.len(), 3);
        assert_eq!(entries[0].name, "One");
        assert_eq!(entries[0].raw, r#"{"name":"One","n":18446744073709551616}"#);
        assert_eq!(entries[1].name, "Entry 2");
        assert_eq!(entries[2].raw, "7");
        assert!(split_macro_import(r#"{"name":"One"}"#).is_err());
        let mixed = split_macro_import(
            r#"[{"name":"Twice","id":"a","id":"b"}, {"name":"Huge","n":1e999}, {"name":"Good"}]"#,
        )
        .unwrap();
        assert_eq!(
            mixed
                .iter()
                .map(|entry| entry.unreadable)
                .collect::<Vec<_>>(),
            [true, true, false]
        );
    }

    fn display(
        id: u32,
        main: bool,
        x: f64,
        y: f64,
        width: f64,
        height: f64,
        scale: f64,
    ) -> SchemaV2DisplaySnapshot {
        SchemaV2DisplaySnapshot::new(
            id,
            main,
            SchemaV2DisplayBounds::new(x, y, width, height).unwrap(),
            (width * scale) as u32,
            (height * scale) as u32,
            scale,
            scale,
        )
        .unwrap()
    }

    #[test]
    fn v2_origin_requires_an_explicit_known_platform_and_exact_version() {
        let windows = serde_json::to_value(SchemaV2MacroOrigin::windows()).unwrap();
        let macos = serde_json::to_value(SchemaV2MacroOrigin::macos()).unwrap();

        assert_eq!(
            windows,
            json!({ "platform": "windows", "schemaVersion": 2 })
        );
        assert_eq!(macos, json!({ "platform": "macos", "schemaVersion": 2 }));
        assert!(serde_json::from_value::<SchemaV2MacroOrigin>(
            json!({ "platform": "linux", "schemaVersion": 2 })
        )
        .is_err());
        assert!(serde_json::from_value::<SchemaV2MacroOrigin>(
            json!({ "platform": "windows", "schemaVersion": 1 })
        )
        .is_err());
    }

    #[test]
    fn hotkey_validation_uses_the_owning_platform_without_collapsing_command_to_win() {
        let mut windows: SchemaV2MacroProfile = serde_json::from_str(include_str!(
            "../tests/fixtures/schema-v2-windows-profile.json"
        ))
        .unwrap();
        windows.trigger = SchemaV2TriggerSpec::Hotkey {
            combo: "Win+Shift+P".into(),
        };
        assert!(windows.validate().is_ok());
        windows.trigger = SchemaV2TriggerSpec::Hotkey {
            combo: "Command+P".into(),
        };
        assert!(windows.validate().unwrap_err().contains("Windows"));

        let mut macos: SchemaV2MacroProfile = serde_json::from_str(include_str!(
            "../tests/fixtures/schema-v2-macos-profile.json"
        ))
        .unwrap();
        macos.trigger = SchemaV2TriggerSpec::Hotkey {
            combo: "Command+Option+P".into(),
        };
        assert!(macos.validate().is_ok());
        macos.trigger = SchemaV2TriggerSpec::Hotkey {
            combo: "Function+F1".into(),
        };
        assert!(macos.validate().is_ok());
        macos.trigger = SchemaV2TriggerSpec::Hotkey {
            combo: "Control+Option+Escape".into(),
        };
        assert!(macos.validate().is_ok());
        macos.trigger = SchemaV2TriggerSpec::Hotkey {
            combo: "Win+P".into(),
        };
        assert!(macos.validate().unwrap_err().contains("macOS"));
    }

    #[test]
    fn defining_v2_contracts_does_not_mutate_the_active_v1_profile_shape() {
        let current = serde_json::to_value(MacroProfile::empty("Windows v1")).unwrap();

        assert_eq!(CURRENT_MACRO_SCHEMA_VERSION, 1);
        assert_eq!(current["schemaVersion"], 1);
        assert!(current.get("platform").is_none());
        assert_eq!(current["target"], json!({ "kind": "global" }));
    }

    #[test]
    fn window_and_key_json_never_reuse_foreign_native_fields() {
        let windows_target = SchemaV2TargetSpec::Window {
            target: SchemaV2WindowTarget::Windows {
                hwnd: JsonSafeU64::new(123).unwrap(),
                process_id: 456,
                exe_name: "editor.exe".into(),
                exe_path: r"C:\Apps\editor.exe".into(),
                process_started_at: "133700000000000001".into(),
                title: "Draft".into(),
            },
        };
        let macos_target = SchemaV2TargetSpec::Window {
            target: SchemaV2WindowTarget::Macos {
                window_id: 789,
                process_id: 456,
                bundle_id: "com.example.Editor".into(),
                executable_path: "/Applications/Editor.app/Contents/MacOS/Editor".into(),
                process_started_at: "2026-07-20T00:00:00Z".into(),
                user_session_id: "session-1".into(),
                title: "Draft".into(),
            },
        };
        let windows_key = SchemaV2NativeKey::Windows {
            vk: 65,
            scan_code: 30,
            extended: false,
            label: "A".into(),
        };
        let macos_key = SchemaV2NativeKey::Macos {
            key_code: 0,
            label: "A".into(),
        };
        let windows_target_json = serde_json::to_value(windows_target).unwrap();
        let macos_target_json = serde_json::to_value(macos_target).unwrap();
        let windows_key_json = serde_json::to_value(windows_key).unwrap();
        let macos_key_json = serde_json::to_value(macos_key).unwrap();

        assert_eq!(windows_target_json["platform"], "windows");
        assert!(windows_target_json.get("hwnd").is_some());
        assert!(windows_target_json.get("windowId").is_none());
        assert_eq!(macos_target_json["platform"], "macos");
        assert!(macos_target_json.get("windowId").is_some());
        assert!(macos_target_json.get("hwnd").is_none());
        assert!(windows_key_json.get("scanCode").is_some());
        assert!(windows_key_json.get("keyCode").is_none());
        assert!(macos_key_json.get("keyCode").is_some());
        assert!(macos_key_json.get("vk").is_none());

        let parsed_windows_target: SchemaV2TargetSpec =
            serde_json::from_value(windows_target_json.clone()).unwrap();
        let parsed_macos_target: SchemaV2TargetSpec =
            serde_json::from_value(macos_target_json.clone()).unwrap();
        let parsed_windows_key: SchemaV2NativeKey =
            serde_json::from_value(windows_key_json.clone()).unwrap();
        let parsed_macos_key: SchemaV2NativeKey =
            serde_json::from_value(macos_key_json.clone()).unwrap();

        assert_eq!(parsed_windows_target.platform(), MacroPlatform::Windows);
        assert_eq!(parsed_macos_target.platform(), MacroPlatform::Macos);
        assert_eq!(parsed_windows_key.platform(), MacroPlatform::Windows);
        assert_eq!(parsed_macos_key.platform(), MacroPlatform::Macos);
    }

    #[test]
    fn backend_validation_refuses_foreign_and_mixed_native_payloads() {
        let windows_target = SchemaV2TargetSpec::Global {
            platform: MacroPlatform::Windows,
        };
        let macos_target = SchemaV2TargetSpec::Global {
            platform: MacroPlatform::Macos,
        };
        let windows_key = SchemaV2NativeKey::Windows {
            vk: 65,
            scan_code: 30,
            extended: false,
            label: "A".into(),
        };
        let macos_key = SchemaV2NativeKey::Macos {
            key_code: 0,
            label: "A".into(),
        };
        let key_step = |key| SchemaV2InputStep::KeyDown {
            id: "step".into(),
            enabled: true,
            delay_ms: JsonSafeU64::new(0).unwrap(),
            key,
        };

        assert!(matches!(
            validate_backend_platform_payload(
                MacroPlatform::Macos,
                &SchemaV2PlatformPayload {
                    origin: SchemaV2MacroOrigin::windows(),
                    target: windows_target.clone(),
                    steps: vec![key_step(windows_key.clone())],
                }
            ),
            Err(PlatformContractError::ForeignMacro { .. })
        ));
        assert!(matches!(
            validate_backend_platform_payload(
                MacroPlatform::Windows,
                &SchemaV2PlatformPayload {
                    origin: SchemaV2MacroOrigin::windows(),
                    target: macos_target.clone(),
                    steps: vec![key_step(windows_key.clone())],
                }
            ),
            Err(PlatformContractError::TargetMismatch { .. })
        ));
        assert!(matches!(
            validate_backend_platform_payload(
                MacroPlatform::Windows,
                &SchemaV2PlatformPayload {
                    origin: SchemaV2MacroOrigin::windows(),
                    target: windows_target,
                    steps: vec![key_step(macos_key.clone())],
                }
            ),
            Err(PlatformContractError::StepMismatch { index: 0, .. })
        ));
        assert!(matches!(
            validate_backend_platform_payload(
                MacroPlatform::Macos,
                &SchemaV2PlatformPayload {
                    origin: SchemaV2MacroOrigin::macos(),
                    target: macos_target,
                    steps: vec![key_step(macos_key)],
                }
            ),
            Err(PlatformContractError::UnsupportedTargetMode {
                backend: MacroPlatform::Macos,
                kind: "global",
            })
        ));
    }

    #[test]
    fn platform_payload_is_built_from_every_validated_native_step() {
        let profile: SchemaV2MacroProfile = serde_json::from_str(include_str!(
            "../tests/fixtures/schema-v2-macos-profile.json"
        ))
        .unwrap();
        let payload = profile.platform_payload().unwrap();

        assert_eq!(payload.origin.platform(), profile.platform);
        assert_eq!(payload.target, profile.target);
        assert_eq!(payload.steps, profile.steps);
    }

    #[test]
    fn run_settings_are_optional_and_left_out_when_off() {
        let read = |extra: Value| {
            let mut playback = json!({
                "repeatCount": 1, "durationMs": null, "initialDelayMs": 0, "repeatDelayMs": 9,
                "timingMode": "recorded", "fixedStepDelayMs": 0
            });
            for (key, value) in extra.as_object().unwrap() {
                playback[key] = value.clone();
            }
            let profile: SchemaV2MacroProfile = serde_json::from_value(json!({
                "schemaVersion": 2, "platform": "macos", "id": "clicker", "name": "Clicker",
                "target": { "kind": "global", "platform": "macos" },
                "trigger": { "kind": "manual" }, "playback": playback, "steps": [], "notes": "",
                "createdAt": "2026-07-20T00:00:00Z", "updatedAt": "2026-07-20T00:00:00Z"
            }))
            .map_err(|error| error.to_string())?;
            profile.validate()?;
            Ok::<_, String>(serde_json::to_value(profile.playback).unwrap())
        };
        assert_eq!(read(json!({})).unwrap().as_object().unwrap().len(), 6);
        let on = read(
            json!({ "runUntilStopped": true, "useCurrentPosition": true, "repeatDelayMs": 10 }),
        )
        .unwrap();
        assert_eq!(on["runUntilStopped"], json!(true));
        assert_eq!(on["useCurrentPosition"], json!(true));
        assert!(read(json!({ "runUntilStopped": true }))
            .unwrap_err()
            .contains("at least 10 ms"));
        assert!(read(json!({ "useCurrentPosition": null })).is_err());
        assert!(read(json!({ "randomDelayMs": 5 })).is_err());
    }

    #[test]
    fn unknown_stored_discriminators_remain_exact_raw_values() {
        let future_origin = json!({ "platform": "linux", "schemaVersion": 2 });
        let future_target = json!({
            "kind": "window",
            "platform": "visionos",
            "windowToken": "future"
        });
        let future_key = json!({
            "platform": "linux",
            "keyCode": 30,
            "label": "A"
        });

        assert!(matches!(
            classify_stored_schema_v2_origin(future_origin.clone()),
            StoredSchemaV2Value::Unsupported { raw, .. } if raw == future_origin
        ));
        assert!(matches!(
            classify_stored_schema_v2_target(future_target.clone()),
            StoredSchemaV2Value::Unsupported { raw, .. } if raw == future_target
        ));
        assert!(matches!(
            classify_stored_schema_v2_native_key(future_key.clone()),
            StoredSchemaV2Value::Unsupported { raw, .. } if raw == future_key
        ));
    }

    #[test]
    fn mixed_or_extended_known_variants_remain_exact_raw_values() {
        let mixed_target = json!({
            "kind": "window",
            "platform": "windows",
            "hwnd": 123,
            "windowId": 789,
            "processId": 456,
            "exeName": "editor.exe",
            "exePath": "C:\\Apps\\editor.exe",
            "processStartedAt": "133700000000000001",
            "title": "Draft"
        });
        let extended_key = json!({
            "platform": "macos",
            "keyCode": 0,
            "vk": 65,
            "label": "A"
        });
        let extended_global = json!({
            "kind": "global",
            "platform": "macos",
            "futurePolicy": "unknown"
        });

        assert!(matches!(
            classify_stored_schema_v2_target(mixed_target.clone()),
            StoredSchemaV2Value::Unsupported { raw, .. } if raw == mixed_target
        ));
        assert!(matches!(
            classify_stored_schema_v2_native_key(extended_key.clone()),
            StoredSchemaV2Value::Unsupported { raw, .. } if raw == extended_key
        ));
        assert!(matches!(
            classify_stored_schema_v2_target(extended_global.clone()),
            StoredSchemaV2Value::Unsupported { raw, .. } if raw == extended_global
        ));
    }

    #[test]
    fn identifier_bounds_match_the_javascript_contract() {
        assert_eq!(
            JsonSafeU64::new(JSON_SAFE_UNSIGNED_INTEGER_MAX)
                .unwrap()
                .get(),
            JSON_SAFE_UNSIGNED_INTEGER_MAX
        );
        assert!(JsonSafeU64::new(JSON_SAFE_UNSIGNED_INTEGER_MAX + 1).is_err());

        let oversized_target = json!({
            "kind": "window",
            "platform": "windows",
            "hwnd": JSON_SAFE_UNSIGNED_INTEGER_MAX + 1,
            "processId": 456,
            "exeName": "editor.exe",
            "exePath": "C:\\Apps\\editor.exe",
            "processStartedAt": "133700000000000001",
            "title": "Draft"
        });
        assert!(matches!(
            classify_stored_schema_v2_target(oversized_target.clone()),
            StoredSchemaV2Value::Unsupported { raw, .. } if raw == oversized_target
        ));
    }

    #[test]
    fn mixed_display_pointer_fixture_is_canonical_and_exact() {
        let pointer: SchemaV2PointerPosition = serde_json::from_str(include_str!(
            "../tests/fixtures/schema-v2-macos-mixed-display-pointer.json"
        ))
        .unwrap();

        assert_eq!(pointer.space, SchemaV2PointerSpace::MacosQuartzGlobalPoints);
        assert_eq!(pointer.topology.displays()[0].display_id, 10);
        assert_eq!(pointer.topology.displays()[1].display_id, 20);
        assert_eq!(
            pointer.topology.fingerprint(),
            "sha256:e4023db1efb9ee841a17b4f0b1df9acf14af2153f6b91e0236214ee22b08a3e0"
        );
        assert_eq!(
            classify_macos_pointer_mapping(&pointer, &pointer.topology),
            SchemaV2PointerMappingStatus::Exact
        );
    }

    #[test]
    fn pointer_mapping_distinguishes_unsafe_topology_states() {
        let base =
            SchemaV2DisplayTopology::new(vec![display(10, true, 0.0, 0.0, 100.0, 100.0, 2.0)])
                .unwrap();
        let out_of_bounds =
            SchemaV2PointerPosition::macos_quartz_global(150.0, 50.0, base.clone()).unwrap();
        assert_eq!(
            classify_macos_pointer_mapping(&out_of_bounds, &base),
            SchemaV2PointerMappingStatus::OutOfBounds
        );
        let upper_edge =
            SchemaV2PointerPosition::macos_quartz_global(100.0, 50.0, base.clone()).unwrap();
        let inside_edge =
            SchemaV2PointerPosition::macos_quartz_global(99.999, 50.0, base.clone()).unwrap();
        assert_eq!(
            classify_macos_pointer_mapping(&upper_edge, &base),
            SchemaV2PointerMappingStatus::OutOfBounds
        );
        assert_eq!(
            classify_macos_pointer_mapping(&inside_edge, &base),
            SchemaV2PointerMappingStatus::Exact
        );

        let overlapping = SchemaV2DisplayTopology::new(vec![
            display(10, true, 0.0, 0.0, 100.0, 100.0, 2.0),
            display(20, false, 25.0, 25.0, 100.0, 100.0, 1.0),
        ])
        .unwrap();
        let ambiguous =
            SchemaV2PointerPosition::macos_quartz_global(50.0, 50.0, overlapping.clone()).unwrap();
        assert_eq!(
            classify_macos_pointer_mapping(&ambiguous, &overlapping),
            SchemaV2PointerMappingStatus::Ambiguous
        );

        let changed =
            SchemaV2DisplayTopology::new(vec![display(10, true, 0.0, 0.0, 100.0, 100.0, 1.0)])
                .unwrap();
        let recorded =
            SchemaV2PointerPosition::macos_quartz_global(50.0, 50.0, base.clone()).unwrap();
        assert_eq!(
            classify_macos_pointer_mapping(&recorded, &changed),
            SchemaV2PointerMappingStatus::TopologyChanged
        );
    }

    #[test]
    fn topology_rejects_empty_duplicate_and_tampered_snapshots() {
        assert!(SchemaV2DisplayTopology::new(Vec::new()).is_err());
        assert!(SchemaV2DisplayBounds::new(f64::MAX, 0.0, f64::MAX, 100.0).is_err());
        assert!(SchemaV2DisplayBounds::new(0.0, 0.0, 0.0, 100.0).is_err());
        assert!(SchemaV2DisplaySnapshot::new(
            10,
            true,
            SchemaV2DisplayBounds::new(0.0, 0.0, 100.0, 100.0).unwrap(),
            0,
            200,
            2.0,
            2.0,
        )
        .is_err());
        assert!(SchemaV2DisplaySnapshot::new(
            10,
            true,
            SchemaV2DisplayBounds::new(0.0, 0.0, 100.0, 100.0).unwrap(),
            200,
            200,
            0.0,
            2.0,
        )
        .is_err());
        assert!(SchemaV2DisplayTopology::new(vec![display(
            10, false, 0.0, 0.0, 100.0, 100.0, 2.0,
        )])
        .is_err());
        assert!(SchemaV2DisplayTopology::new(vec![
            display(10, true, 0.0, 0.0, 100.0, 100.0, 2.0),
            display(10, false, 100.0, 0.0, 100.0, 100.0, 1.0),
        ])
        .is_err());

        let raw = json!({
            "space": "macosQuartzGlobalPoints",
            "x": 1,
            "y": 1,
            "topology": {
                "fingerprint": "sha256:not-the-snapshot",
                "displays": [{
                    "displayId": 10,
                    "main": true,
                    "bounds": { "x": 0, "y": 0, "width": 100, "height": 100 },
                    "pixelsWide": 200,
                    "pixelsHigh": 200,
                    "pointsToPixelsX": 2,
                    "pointsToPixelsY": 2
                }]
            }
        });
        assert!(matches!(
            classify_stored_schema_v2_pointer(raw.clone()),
            StoredSchemaV2Value::Unsupported { raw: preserved, .. } if preserved == raw
        ));

        let mut nested_extra = serde_json::from_str::<Value>(include_str!(
            "../tests/fixtures/schema-v2-macos-mixed-display-pointer.json"
        ))
        .unwrap();
        nested_extra["topology"]["displays"][0]["futureField"] = json!(true);
        assert!(matches!(
            classify_stored_schema_v2_pointer(nested_extra.clone()),
            StoredSchemaV2Value::Unsupported { raw, .. } if raw == nested_extra
        ));
    }

    #[test]
    fn topology_fingerprint_is_stable_across_enumeration_order() {
        let main = display(10, true, 0.0, 0.0, 1512.0, 982.0, 2.0);
        let secondary = display(20, false, -1920.0, -200.0, 1920.0, 1080.0, 1.0);
        let ordered = SchemaV2DisplayTopology::new(vec![main.clone(), secondary.clone()]).unwrap();
        let reversed = SchemaV2DisplayTopology::new(vec![secondary, main]).unwrap();

        assert_eq!(ordered.fingerprint(), reversed.fingerprint());
        assert_eq!(ordered.displays(), reversed.displays());
    }

    #[test]
    fn unsupported_scroll_fixture_preserves_axis_precision_and_momentum() {
        let scrolls: Vec<SchemaV2ScrollDelta> = serde_json::from_str(include_str!(
            "../tests/fixtures/schema-v2-macos-unsupported-scroll.json"
        ))
        .unwrap();

        assert_eq!(scrolls[0].axis, SchemaV2ScrollAxis::Horizontal);
        assert_eq!(scrolls[0].unit, SchemaV2ScrollUnit::Pixel);
        assert_eq!(scrolls[0].delta.get(), -0.75);
        assert!(scrolls[0].precise);
        assert!(scrolls[0].direction_inverted_from_device);
        assert_eq!(scrolls[0].phase, SchemaV2ScrollPhase::Changed);
        assert_eq!(scrolls[0].momentum_phase, SchemaV2MomentumPhase::Changed);
        assert!(matches!(
            scrolls[0].support,
            SchemaV2ScrollSupport::Unsupported { .. }
        ));
        assert_eq!(scrolls[1].delta.get(), 12.5);
        assert!(matches!(
            scrolls[1].support,
            SchemaV2ScrollSupport::Unverified { .. }
        ));
    }

    #[test]
    fn unknown_pointer_and_scroll_values_remain_exact_raw_values() {
        let pointer = json!({
            "space": "futureSpatialCoordinates",
            "x": 1,
            "y": 2,
            "topology": { "fingerprint": "future", "displays": [] }
        });
        let scroll = json!({
            "axis": "vertical",
            "unit": "degree",
            "delta": 1.25,
            "precise": true,
            "directionInvertedFromDevice": false,
            "phase": "changed",
            "momentumPhase": "none",
            "support": { "status": "unverified", "reason": "future" }
        });

        assert!(matches!(
            classify_stored_schema_v2_pointer(pointer.clone()),
            StoredSchemaV2Value::Unsupported { raw, .. } if raw == pointer
        ));
        assert!(matches!(
            classify_stored_schema_v2_scroll(scroll.clone()),
            StoredSchemaV2Value::Unsupported { raw, .. } if raw == scroll
        ));

        for (field, value) in [
            ("axis", json!("diagonal")),
            ("phase", json!("futurePhase")),
            ("momentumPhase", json!("futureMomentum")),
        ] {
            let mut extended = json!({
                "axis": "vertical",
                "unit": "line",
                "delta": -3,
                "precise": false,
                "directionInvertedFromDevice": false,
                "phase": "none",
                "momentumPhase": "none",
                "support": { "status": "unverified", "reason": "live validation pending" }
            });
            extended[field] = value;
            assert!(matches!(
                classify_stored_schema_v2_scroll(extended.clone()),
                StoredSchemaV2Value::Unsupported { raw, .. } if raw == extended
            ));
        }

        for extended in [
            json!({
                "axis": "vertical",
                "unit": "line",
                "delta": -3,
                "precise": false,
                "directionInvertedFromDevice": false,
                "phase": "none",
                "momentumPhase": "none",
                "support": { "status": "futureStatus" }
            }),
            json!({
                "axis": "vertical",
                "unit": "line",
                "delta": -3,
                "precise": false,
                "directionInvertedFromDevice": false,
                "phase": "none",
                "momentumPhase": "none",
                "support": {
                    "status": "unverified",
                    "reason": "live validation pending",
                    "futureField": true
                }
            }),
        ] {
            assert!(matches!(
                classify_stored_schema_v2_scroll(extended.clone()),
                StoredSchemaV2Value::Unsupported { raw, .. } if raw == extended
            ));
        }
    }

    #[test]
    fn defining_v2_pointer_and_scroll_does_not_rewrite_windows_v1_steps() {
        let pointer = InputStep::MouseMove {
            id: "pointer-1".into(),
            enabled: true,
            delay_ms: 7,
            x: -123,
            y: 456,
        };
        let wheel = InputStep::Wheel {
            id: "wheel-1".into(),
            enabled: true,
            delay_ms: 8,
            delta: -120,
            x: -123,
            y: 456,
        };

        assert_eq!(
            serde_json::to_value(pointer).unwrap(),
            json!({
                "type": "mouseMove",
                "id": "pointer-1",
                "enabled": true,
                "delayMs": 7,
                "x": -123,
                "y": 456
            })
        );
        assert_eq!(
            serde_json::to_value(wheel).unwrap(),
            json!({
                "type": "wheel",
                "id": "wheel-1",
                "enabled": true,
                "delayMs": 8,
                "delta": -120,
                "x": -123,
                "y": 456
            })
        );
    }
}
