use std::fmt;

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::Value;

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
    KeyMismatch {
        macro_platform: MacroPlatform,
        key_platform: MacroPlatform,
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
            Self::KeyMismatch {
                macro_platform,
                key_platform,
                index,
            } => write!(
                formatter,
                "{macro_platform} macro contains {key_platform} key payload at index {index}"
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
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SchemaV2PlatformPayload {
    pub origin: SchemaV2MacroOrigin,
    pub target: SchemaV2TargetSpec,
    pub native_keys: Vec<SchemaV2NativeKey>,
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

    for (index, key) in payload.native_keys.iter().enumerate() {
        let key_platform = key.platform();
        if key_platform != macro_platform {
            return Err(PlatformContractError::KeyMismatch {
                macro_platform,
                key_platform,
                index,
            });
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
    use crate::model::{MacroProfile, CURRENT_MACRO_SCHEMA_VERSION};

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

        assert!(matches!(
            validate_backend_platform_payload(
                MacroPlatform::Macos,
                &SchemaV2PlatformPayload {
                    origin: SchemaV2MacroOrigin::windows(),
                    target: windows_target.clone(),
                    native_keys: vec![windows_key.clone()],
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
                    native_keys: vec![windows_key.clone()],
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
                    native_keys: vec![macos_key.clone()],
                }
            ),
            Err(PlatformContractError::KeyMismatch { index: 0, .. })
        ));
        assert!(matches!(
            validate_backend_platform_payload(
                MacroPlatform::Macos,
                &SchemaV2PlatformPayload {
                    origin: SchemaV2MacroOrigin::macos(),
                    target: macos_target,
                    native_keys: vec![macos_key],
                }
            ),
            Err(PlatformContractError::UnsupportedTargetMode {
                backend: MacroPlatform::Macos,
                kind: "global",
            })
        ));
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
}
