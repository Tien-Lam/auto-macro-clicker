use std::{
    fs,
    path::{Path, PathBuf},
    sync::Arc,
};

use anyhow::{bail, Context, Result};
use chrono::Utc;
use parking_lot::RwLock;
use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;

use crate::model::{MacroProfile, CURRENT_MACRO_SCHEMA_VERSION, UNVERSIONED_LEGACY_SCHEMA_VERSION};
use crate::schema_v2::MacroPlatform;

#[derive(Clone, Serialize)]
#[serde(untagged)]
enum StoredMacroEntry {
    Supported(Box<MacroProfile>),
    Unsupported(Box<RawValue>),
}

#[derive(Clone)]
pub struct MacroStore {
    path: Arc<PathBuf>,
    host_platform: Option<MacroPlatform>,
    entries: Arc<RwLock<Vec<StoredMacroEntry>>>,
}

impl MacroStore {
    pub fn open(path: impl Into<PathBuf>) -> Result<Self> {
        Self::open_for_platform(path, current_host_platform())
    }

    fn open_for_platform(
        path: impl Into<PathBuf>,
        host_platform: Option<MacroPlatform>,
    ) -> Result<Self> {
        let path = path.into();
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).with_context(|| {
                format!("failed to create macro data directory {}", parent.display())
            })?;
        }

        let entries = if path.exists() {
            let raw = fs::read_to_string(&path)
                .with_context(|| format!("failed to read {}", path.display()))?;
            if raw.trim().is_empty() {
                Vec::new()
            } else {
                parse_macro_file(&raw, host_platform)
                    .with_context(|| format!("failed to parse {}", path.display()))?
            }
        } else {
            Vec::new()
        };

        Ok(Self {
            path: Arc::new(path),
            host_platform,
            entries: Arc::new(RwLock::new(entries)),
        })
    }

    pub fn list(&self) -> Vec<MacroProfile> {
        let mut macros = self
            .entries
            .read()
            .iter()
            .filter_map(|entry| match entry {
                StoredMacroEntry::Supported(profile) => Some(profile.as_ref().clone()),
                StoredMacroEntry::Unsupported(_) => None,
            })
            .collect::<Vec<_>>();
        macros.sort_by_key(|item| std::cmp::Reverse(item.updated_at));
        macros
    }

    pub fn get(&self, id: &str) -> Option<MacroProfile> {
        self.entries.read().iter().find_map(|entry| match entry {
            StoredMacroEntry::Supported(profile) if profile.id == id => {
                Some(profile.as_ref().clone())
            }
            StoredMacroEntry::Supported(_) | StoredMacroEntry::Unsupported(_) => None,
        })
    }

    pub fn save(&self, mut macro_profile: MacroProfile) -> Result<MacroProfile> {
        validate_profile_for_host(&macro_profile, self.host_platform)?;
        macro_profile.normalize_timing();

        let mut entries = self.entries.write();
        let mut next_entries = entries.clone();
        let now = Utc::now();

        if let Some(existing) = next_entries.iter_mut().find_map(|entry| match entry {
            StoredMacroEntry::Supported(profile) if profile.id == macro_profile.id => {
                Some(profile.as_mut())
            }
            StoredMacroEntry::Supported(_) | StoredMacroEntry::Unsupported(_) => None,
        }) {
            macro_profile.created_at = existing.created_at;
            macro_profile.updated_at = now;
            *existing = macro_profile.clone();
        } else {
            if macro_profile.created_at > now {
                macro_profile.created_at = now;
            }
            macro_profile.updated_at = now;
            next_entries.push(StoredMacroEntry::Supported(Box::new(macro_profile.clone())));
        }

        self.persist_locked(&next_entries)?;
        *entries = next_entries;
        Ok(macro_profile)
    }

    pub fn delete(&self, id: &str) -> Result<bool> {
        let mut entries = self.entries.write();
        let mut next_entries = entries.clone();
        let len_before = next_entries.len();
        next_entries.retain(
            |entry| !matches!(entry, StoredMacroEntry::Supported(profile) if profile.id == id),
        );
        let removed = next_entries.len() != len_before;
        if removed {
            self.persist_locked(&next_entries)?;
            *entries = next_entries;
        }
        Ok(removed)
    }

    pub fn export_json(&self) -> Result<String> {
        serialize_entries(&self.entries.read())
    }

    fn persist_locked(&self, entries: &[StoredMacroEntry]) -> Result<()> {
        persist_entries(&self.path, entries)
    }
}

fn current_host_platform() -> Option<MacroPlatform> {
    #[cfg(target_os = "windows")]
    {
        Some(MacroPlatform::Windows)
    }
    #[cfg(target_os = "macos")]
    {
        Some(MacroPlatform::Macos)
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        None
    }
}

fn parse_macro_file(
    raw: &str,
    host_platform: Option<MacroPlatform>,
) -> Result<Vec<StoredMacroEntry>> {
    let raw_entries: Vec<Box<RawValue>> = serde_json::from_str(raw)?;
    let mut entries = Vec::with_capacity(raw_entries.len());

    for raw_entry in raw_entries {
        match classify_stored_schema(raw_entry.get(), host_platform) {
            StoredSchema::Load => match serde_json::from_str::<MacroProfile>(raw_entry.get()) {
                Ok(mut profile) => {
                    profile.normalize_timing();
                    entries.push(StoredMacroEntry::Supported(Box::new(profile)));
                }
                Err(_) => entries.push(StoredMacroEntry::Unsupported(raw_entry)),
            },
            StoredSchema::PreserveUnsupported => {
                entries.push(StoredMacroEntry::Unsupported(raw_entry));
            }
        }
    }

    Ok(entries)
}

fn serialize_entries(entries: &[StoredMacroEntry]) -> Result<String> {
    serde_json::to_string_pretty(entries).context("failed to serialize macros")
}

fn persist_entries(path: &Path, entries: &[StoredMacroEntry]) -> Result<()> {
    let raw = serialize_entries(entries)?;
    atomic_write(path, raw.as_bytes())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StoredSchema {
    Load,
    PreserveUnsupported,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct StoredSchemaProbe {
    #[serde(default)]
    schema_version: Option<Box<RawValue>>,
}

fn classify_stored_schema(raw: &str, host_platform: Option<MacroPlatform>) -> StoredSchema {
    let Ok(probe) = serde_json::from_str::<StoredSchemaProbe>(raw) else {
        return StoredSchema::PreserveUnsupported;
    };

    let version = match probe.schema_version {
        None => u64::from(UNVERSIONED_LEGACY_SCHEMA_VERSION),
        Some(value) => match serde_json::from_str::<u64>(value.get()) {
            Ok(version) => version,
            Err(_) => return StoredSchema::PreserveUnsupported,
        },
    };

    let current = u64::from(CURRENT_MACRO_SCHEMA_VERSION);
    let legacy = u64::from(UNVERSIONED_LEGACY_SCHEMA_VERSION);

    if (version == current || version == legacy) && host_platform == Some(MacroPlatform::Windows) {
        StoredSchema::Load
    } else {
        StoredSchema::PreserveUnsupported
    }
}

fn validate_profile_for_host(
    macro_profile: &MacroProfile,
    host_platform: Option<MacroPlatform>,
) -> Result<()> {
    if !macro_profile.has_supported_schema_version() {
        bail!(
            "macro '{}' uses unsupported schema version {}",
            macro_profile.name,
            macro_profile.schema_version
        );
    }

    if host_platform != Some(MacroPlatform::Windows) {
        bail!(
            "macro '{}' uses Windows-native schema version 1 and cannot be saved on this platform",
            macro_profile.name
        );
    }

    Ok(())
}

fn atomic_write(path: &Path, bytes: &[u8]) -> Result<()> {
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, bytes).with_context(|| format!("failed to write {}", tmp.display()))?;
    fs::rename(&tmp, path).with_context(|| {
        format!(
            "failed to replace {} with {}",
            path.display(),
            tmp.display()
        )
    })?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use crate::model::{new_step_id, InputStep};
    use serde_json::Value;

    use super::*;

    fn open_windows_store(path: &Path) -> MacroStore {
        MacroStore::open_for_platform(path, Some(MacroPlatform::Windows)).unwrap()
    }

    fn open_macos_store(path: &Path) -> MacroStore {
        MacroStore::open_for_platform(path, Some(MacroPlatform::Macos)).unwrap()
    }

    #[test]
    fn save_and_delete_round_trip() {
        let path = std::env::temp_dir().join(format!(
            "auto_macro_clicker_test_{}.json",
            uuid::Uuid::new_v4()
        ));
        let store = open_windows_store(&path);
        let saved = store.save(MacroProfile::empty("Smoke")).unwrap();

        assert_eq!(store.list().len(), 1);
        assert_eq!(store.get(&saved.id).unwrap().name, "Smoke");
        assert!(store.delete(&saved.id).unwrap());
        assert!(store.list().is_empty());

        let _ = fs::remove_file(path);
    }

    #[test]
    fn save_normalizes_legacy_ambiguous_timing() {
        let path = std::env::temp_dir().join(format!(
            "auto_macro_clicker_test_{}.json",
            uuid::Uuid::new_v4()
        ));
        let store = open_windows_store(&path);
        let mut macro_profile = MacroProfile::empty("Timing");
        macro_profile.playback.repeat_count = None;
        macro_profile.playback.duration_ms = Some(0);
        macro_profile.steps.push(InputStep::Wait {
            id: new_step_id(),
            enabled: true,
            delay_ms: 900,
            duration_ms: 250,
        });

        let saved = store.save(macro_profile).unwrap();

        assert_eq!(saved.playback.repeat_count, Some(1));
        assert_eq!(saved.playback.duration_ms, None);
        assert!(matches!(
            saved.steps.as_slice(),
            [InputStep::Wait {
                delay_ms: 0,
                duration_ms: 250,
                ..
            }]
        ));

        let _ = fs::remove_file(path);
    }

    #[test]
    fn rejects_unsupported_schema_version_before_save() {
        let path = std::env::temp_dir().join(format!(
            "auto_macro_clicker_test_{}.json",
            uuid::Uuid::new_v4()
        ));
        let store = open_windows_store(&path);
        let mut macro_profile = MacroProfile::empty("Future");
        macro_profile.schema_version += 1;

        let error = store.save(macro_profile).unwrap_err().to_string();

        assert!(error.contains("unsupported schema version"));
        assert!(store.list().is_empty());

        let _ = fs::remove_file(path);
    }

    #[test]
    fn failed_persistence_does_not_mutate_in_memory_store() {
        let path = std::env::temp_dir().join(format!(
            "auto_macro_clicker_test_{}.json",
            uuid::Uuid::new_v4()
        ));
        let tmp_path = path.with_extension("json.tmp");
        let store = open_windows_store(&path);
        let original = store.save(MacroProfile::empty("Original")).unwrap();
        fs::create_dir(&tmp_path).unwrap();

        let mut changed = original.clone();
        changed.name = "Unsaved change".into();
        assert!(store.save(changed).is_err());
        assert_eq!(store.get(&original.id).unwrap().name, "Original");

        assert!(store.delete(&original.id).is_err());
        assert_eq!(store.get(&original.id).unwrap().name, "Original");

        let reopened = open_windows_store(&path);
        assert_eq!(reopened.get(&original.id).unwrap().name, "Original");

        let _ = fs::remove_dir(tmp_path);
        let _ = fs::remove_file(path);
    }

    #[test]
    fn preserves_unsupported_stored_macros_without_loading_them() {
        let path = std::env::temp_dir().join(format!(
            "auto_macro_clicker_test_{}.json",
            uuid::Uuid::new_v4()
        ));
        let supported = serde_json::to_value(MacroProfile::empty("Supported")).unwrap();
        let unsupported = serde_json::json!({
            "schemaVersion": CURRENT_MACRO_SCHEMA_VERSION + 1,
            "id": "future-1",
            "name": "Future macro"
        });
        fs::write(
            &path,
            serde_json::to_string_pretty(&vec![supported, unsupported]).unwrap(),
        )
        .unwrap();

        let store = open_windows_store(&path);
        assert_eq!(store.list().len(), 1);
        store.save(MacroProfile::empty("New supported")).unwrap();

        let raw = fs::read_to_string(&path).unwrap();
        assert!(raw.contains("Future macro"));
        assert!(raw.contains("New supported"));

        let _ = fs::remove_file(path);
    }

    #[test]
    fn preserves_invalid_explicit_schema_versions_without_loading_them() {
        let path = std::env::temp_dir().join(format!(
            "auto_macro_clicker_test_{}.json",
            uuid::Uuid::new_v4()
        ));
        let invalid = serde_json::json!({
            "schemaVersion": 0,
            "id": "invalid-1",
            "name": "Invalid schema macro",
            "trigger": { "kind": "hotkey", "combo": "Ctrl+Alt+I" }
        });
        fs::write(&path, serde_json::to_string_pretty(&vec![invalid]).unwrap()).unwrap();

        let store = open_windows_store(&path);
        assert!(store.list().is_empty());
        assert!(store.get("invalid-1").is_none());
        store.save(MacroProfile::empty("New supported")).unwrap();

        let raw = fs::read_to_string(&path).unwrap();
        assert!(raw.contains("Invalid schema macro"));
        assert!(raw.contains("New supported"));

        let _ = fs::remove_file(path);
    }

    #[test]
    fn preserves_oversized_legacy_scan_codes_without_loading_them() {
        let path = std::env::temp_dir().join(format!(
            "auto_macro_clicker_test_{}.json",
            uuid::Uuid::new_v4()
        ));
        fs::write(
            &path,
            include_str!("../tests/fixtures/schema-v1-u32-scan-code.json"),
        )
        .unwrap();

        let store = open_windows_store(&path);
        assert_eq!(store.list().len(), 1);
        assert_eq!(store.list()[0].name, "Valid");
        assert!(store.get("parent-u32-scan-code").is_none());

        store.save(MacroProfile::empty("New supported")).unwrap();
        let persisted: Vec<Value> =
            serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        let preserved = persisted
            .iter()
            .find(|value| value["id"] == "parent-u32-scan-code")
            .unwrap();
        assert_eq!(preserved["steps"][0]["scanCode"], u32::MAX);
        assert_eq!(preserved["steps"][1]["scan_code"], u32::MAX);

        let _ = fs::remove_file(path);
    }

    #[test]
    fn preserves_one_malformed_current_profile_without_hiding_valid_profiles() {
        let path = std::env::temp_dir().join(format!(
            "auto_macro_clicker_test_{}.json",
            uuid::Uuid::new_v4()
        ));
        let malformed = serde_json::json!({
            "schemaVersion": CURRENT_MACRO_SCHEMA_VERSION,
            "id": "malformed",
            "name": "Malformed"
        });
        let valid = serde_json::to_value(MacroProfile::empty("Valid")).unwrap();
        fs::write(
            &path,
            serde_json::to_string_pretty(&vec![malformed, valid]).unwrap(),
        )
        .unwrap();

        let store = open_windows_store(&path);
        assert_eq!(store.list().len(), 1);
        assert_eq!(store.list()[0].name, "Valid");
        store.save(MacroProfile::empty("Another valid")).unwrap();
        assert!(fs::read_to_string(&path).unwrap().contains("Malformed"));

        let _ = fs::remove_file(path);
    }

    #[test]
    fn macos_preserves_windows_v1_profiles_without_loading_or_rewriting_them() {
        let path = std::env::temp_dir().join(format!(
            "auto_macro_clicker_test_{}.json",
            uuid::Uuid::new_v4()
        ));
        let mut windows_v1 = MacroProfile::empty("Windows-only macro");
        windows_v1.id = "windows-v1".into();
        let raw = serde_json::to_string_pretty(&vec![serde_json::to_value(&windows_v1).unwrap()])
            .unwrap();
        fs::write(&path, &raw).unwrap();

        let store = open_macos_store(&path);

        assert!(store.list().is_empty());
        assert!(store.get("windows-v1").is_none());
        assert_eq!(fs::read_to_string(&path).unwrap(), raw);

        let error = store
            .save(MacroProfile::empty("Not writable on macOS"))
            .unwrap_err()
            .to_string();
        assert!(error.contains("Windows-native schema version 1"));
        assert_eq!(fs::read_to_string(&path).unwrap(), raw);

        let windows_store = open_windows_store(&path);
        assert_eq!(
            windows_store.get("windows-v1").unwrap().name,
            windows_v1.name
        );

        let _ = fs::remove_file(path);
    }

    #[test]
    fn preserves_foreign_v2_profile_across_supported_sibling_save_and_delete() {
        let path = std::env::temp_dir().join(format!(
            "auto_macro_clicker_test_{}.json",
            uuid::Uuid::new_v4()
        ));
        let mut first = MacroProfile::empty("First supported");
        first.id = "supported-first".into();
        let mut second = MacroProfile::empty("Second supported");
        second.id = "supported-second".into();
        let foreign = serde_json::json!({
            "schemaVersion": 2,
            "platform": "macos",
            "id": "foreign-macos-v2",
            "name": "Foreign macOS macro",
            "target": {
                "kind": "window",
                "platform": "macos",
                "windowId": 77,
                "processId": 88,
                "bundleId": "com.example.Foreign",
                "executablePath": "/Applications/Foreign.app/Contents/MacOS/Foreign",
                "processStartedAt": "2026-08-17T00:00:00Z",
                "userSessionId": "session-a",
                "title": "Foreign"
            },
            "steps": [{
                "type": "keyDown",
                "platform": "macos",
                "keyCode": 0,
                "label": "A",
                "futureMetadata": { "mustRemain": true }
            }]
        });
        fs::write(
            &path,
            serde_json::to_string_pretty(&vec![
                serde_json::to_value(&first).unwrap(),
                foreign.clone(),
                serde_json::to_value(&second).unwrap(),
            ])
            .unwrap(),
        )
        .unwrap();

        let store = open_windows_store(&path);
        assert_eq!(store.list().len(), 2);
        assert!(store.get("foreign-macos-v2").is_none());

        first.name = "Edited supported sibling".into();
        store.save(first).unwrap();
        assert!(store.delete("supported-second").unwrap());

        let persisted: Vec<Value> =
            serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(
            persisted
                .iter()
                .find(|value| value["id"] == "foreign-macos-v2"),
            Some(&foreign)
        );
        assert_eq!(
            persisted
                .iter()
                .find(|value| value["id"] == "supported-first")
                .unwrap()["name"],
            "Edited supported sibling"
        );
        assert!(persisted
            .iter()
            .all(|value| value["id"] != "supported-second"));

        let _ = fs::remove_file(path);
    }

    #[test]
    fn unknown_nested_fields_preserve_the_containing_profile_raw_and_inactive() {
        let path = std::env::temp_dir().join(format!(
            "auto_macro_clicker_test_{}.json",
            uuid::Uuid::new_v4()
        ));
        let mut unknown_nested =
            serde_json::to_value(MacroProfile::empty("Future nested")).unwrap();
        unknown_nested["id"] = Value::String("future-nested".into());
        unknown_nested["playback"]["futureTimingPolicy"] = serde_json::json!({
            "mode": "adaptive",
            "mustRemain": true
        });
        fs::write(
            &path,
            serde_json::to_string_pretty(&vec![unknown_nested.clone()]).unwrap(),
        )
        .unwrap();

        let store = open_windows_store(&path);
        assert!(store.list().is_empty());
        assert!(store.get("future-nested").is_none());

        store
            .save(MacroProfile::empty("Supported sibling"))
            .unwrap();
        let persisted: Vec<Value> =
            serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(
            persisted
                .iter()
                .find(|value| value["id"] == "future-nested"),
            Some(&unknown_nested)
        );

        let _ = fs::remove_file(path);
    }

    #[test]
    fn opening_a_store_never_rewrites_legacy_values() {
        let path = std::env::temp_dir().join(format!(
            "auto_macro_clicker_test_{}.json",
            uuid::Uuid::new_v4()
        ));
        let mut legacy = MacroProfile::empty("Legacy timing");
        legacy.playback.repeat_count = None;
        legacy.playback.duration_ms = Some(0);
        let raw = serde_json::to_string(&vec![serde_json::to_value(legacy).unwrap()]).unwrap();
        fs::write(&path, &raw).unwrap();

        let store = open_windows_store(&path);

        assert_eq!(store.list()[0].playback.repeat_count, Some(1));
        assert_eq!(store.list()[0].playback.duration_ms, None);
        assert_eq!(fs::read_to_string(&path).unwrap(), raw);

        let _ = fs::remove_file(path);
    }

    #[test]
    fn export_and_persistence_retain_future_numbers_as_exact_raw_lexemes() {
        let path = std::env::temp_dir().join(format!(
            "auto_macro_clicker_test_{}.json",
            uuid::Uuid::new_v4()
        ));
        let supported = serde_json::to_string(&MacroProfile::empty("Supported")).unwrap();
        let future = r#"{"schemaVersion":99,"id":"future-numbers","huge":18446744073709551616,"exponent":1e400,"fraction":0.123456789012345678901234567890}"#;
        let raw = format!("[{supported},{future}]");
        fs::write(&path, raw).unwrap();

        let store = open_windows_store(&path);
        assert_eq!(store.list().len(), 1);

        store
            .save(MacroProfile::empty("Another supported"))
            .unwrap();
        let persisted = fs::read_to_string(&path).unwrap();
        let exported = store.export_json().unwrap();

        for output in [&persisted, &exported] {
            assert!(output.contains("18446744073709551616"));
            assert!(output.contains("1e400"));
            assert!(output.contains("0.123456789012345678901234567890"));
            let entries: Vec<Box<RawValue>> = serde_json::from_str(output).unwrap();
            assert_eq!(
                entries
                    .iter()
                    .find(|entry| entry.get().contains("\"id\":\"future-numbers\""))
                    .unwrap()
                    .get(),
                future
            );
        }

        let _ = fs::remove_file(path);
    }
}
