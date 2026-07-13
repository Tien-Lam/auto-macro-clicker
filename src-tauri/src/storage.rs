use std::{
    fs,
    path::{Path, PathBuf},
    sync::Arc,
};

use anyhow::{bail, Context, Result};
use chrono::Utc;
use parking_lot::RwLock;
use serde_json::Value;

use crate::model::{MacroProfile, CURRENT_MACRO_SCHEMA_VERSION, UNVERSIONED_LEGACY_SCHEMA_VERSION};

#[derive(Clone)]
pub struct MacroStore {
    path: Arc<PathBuf>,
    macros: Arc<RwLock<Vec<MacroProfile>>>,
    unsupported_macros: Arc<RwLock<Vec<Value>>>,
}

impl MacroStore {
    pub fn open(path: impl Into<PathBuf>) -> Result<Self> {
        let path = path.into();
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).with_context(|| {
                format!("failed to create macro data directory {}", parent.display())
            })?;
        }

        let (macros, unsupported_macros) = if path.exists() {
            let raw = fs::read_to_string(&path)
                .with_context(|| format!("failed to read {}", path.display()))?;
            if raw.trim().is_empty() {
                (Vec::new(), Vec::new())
            } else {
                parse_macro_file(&raw)
                    .with_context(|| format!("failed to parse {}", path.display()))?
            }
        } else {
            (Vec::new(), Vec::new())
        };

        Ok(Self {
            path: Arc::new(path),
            macros: Arc::new(RwLock::new(macros)),
            unsupported_macros: Arc::new(RwLock::new(unsupported_macros)),
        })
    }

    pub fn list(&self) -> Vec<MacroProfile> {
        let mut macros = self.macros.read().clone();
        macros.sort_by_key(|item| std::cmp::Reverse(item.updated_at));
        macros
    }

    pub fn get(&self, id: &str) -> Option<MacroProfile> {
        self.macros
            .read()
            .iter()
            .find(|item| item.id == id)
            .cloned()
    }

    pub fn save(&self, mut macro_profile: MacroProfile) -> Result<MacroProfile> {
        validate_schema_versions(std::slice::from_ref(&macro_profile))?;

        let mut macros = self.macros.write();
        let mut next_macros = macros.clone();
        let now = Utc::now();

        if let Some(existing) = next_macros
            .iter_mut()
            .find(|item| item.id == macro_profile.id)
        {
            macro_profile.created_at = existing.created_at;
            macro_profile.updated_at = now;
            *existing = macro_profile.clone();
        } else {
            if macro_profile.created_at > now {
                macro_profile.created_at = now;
            }
            macro_profile.updated_at = now;
            next_macros.push(macro_profile.clone());
        }

        self.persist_locked(&next_macros)?;
        *macros = next_macros;
        Ok(macro_profile)
    }

    pub fn delete(&self, id: &str) -> Result<bool> {
        let mut macros = self.macros.write();
        let mut next_macros = macros.clone();
        let len_before = next_macros.len();
        next_macros.retain(|item| item.id != id);
        let removed = next_macros.len() != len_before;
        if removed {
            self.persist_locked(&next_macros)?;
            *macros = next_macros;
        }
        Ok(removed)
    }

    pub fn restore_snapshot(&self, snapshot: Vec<MacroProfile>) -> Result<()> {
        validate_schema_versions(&snapshot)?;
        let mut macros = self.macros.write();
        self.persist_locked(&snapshot)?;
        *macros = snapshot;
        Ok(())
    }

    fn persist_locked(&self, macros: &[MacroProfile]) -> Result<()> {
        persist_values(&self.path, macros, &self.unsupported_macros.read())
    }
}

fn parse_macro_file(raw: &str) -> Result<(Vec<MacroProfile>, Vec<Value>)> {
    let values: Vec<Value> = serde_json::from_str(raw)?;
    let mut macros = Vec::new();
    let mut unsupported = Vec::new();

    for value in values {
        match classify_stored_schema(&value) {
            StoredSchema::Load => match serde_json::from_value(value.clone()) {
                Ok(profile) => macros.push(profile),
                Err(_) => unsupported.push(value),
            },
            StoredSchema::PreserveUnsupported => unsupported.push(value),
        }
    }

    Ok((macros, unsupported))
}

fn persist_values(path: &Path, macros: &[MacroProfile], unsupported: &[Value]) -> Result<()> {
    let mut values = macros
        .iter()
        .map(serde_json::to_value)
        .collect::<std::result::Result<Vec<_>, _>>()
        .context("failed to serialize macros")?;
    values.extend(unsupported.iter().cloned());
    let raw = serde_json::to_string_pretty(&values).context("failed to serialize macros")?;
    atomic_write(path, raw.as_bytes())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StoredSchema {
    Load,
    PreserveUnsupported,
}

fn classify_stored_schema(value: &Value) -> StoredSchema {
    let Some(schema_version) = value
        .as_object()
        .and_then(|object| object.get("schemaVersion"))
    else {
        return StoredSchema::Load;
    };

    let Some(version) = schema_version.as_u64() else {
        return StoredSchema::PreserveUnsupported;
    };

    let current = u64::from(CURRENT_MACRO_SCHEMA_VERSION);
    let legacy = u64::from(UNVERSIONED_LEGACY_SCHEMA_VERSION);

    if version == current || version == legacy {
        StoredSchema::Load
    } else {
        StoredSchema::PreserveUnsupported
    }
}

fn validate_schema_versions(macros: &[MacroProfile]) -> Result<()> {
    for macro_profile in macros {
        if !macro_profile.has_supported_schema_version() {
            bail!(
                "macro '{}' uses unsupported schema version {}",
                macro_profile.name,
                macro_profile.schema_version
            );
        }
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
    use super::*;

    #[test]
    fn save_and_delete_round_trip() {
        let path = std::env::temp_dir().join(format!(
            "auto_macro_clicker_test_{}.json",
            uuid::Uuid::new_v4()
        ));
        let store = MacroStore::open(&path).unwrap();
        let saved = store.save(MacroProfile::empty("Smoke")).unwrap();

        assert_eq!(store.list().len(), 1);
        assert_eq!(store.get(&saved.id).unwrap().name, "Smoke");
        assert!(store.delete(&saved.id).unwrap());
        assert!(store.list().is_empty());

        let _ = fs::remove_file(path);
    }

    #[test]
    fn rejects_unsupported_schema_version_before_save() {
        let path = std::env::temp_dir().join(format!(
            "auto_macro_clicker_test_{}.json",
            uuid::Uuid::new_v4()
        ));
        let store = MacroStore::open(&path).unwrap();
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
        let store = MacroStore::open(&path).unwrap();
        let original = store.save(MacroProfile::empty("Original")).unwrap();
        fs::create_dir(&tmp_path).unwrap();

        let mut changed = original.clone();
        changed.name = "Unsaved change".into();
        assert!(store.save(changed).is_err());
        assert_eq!(store.get(&original.id).unwrap().name, "Original");

        assert!(store.delete(&original.id).is_err());
        assert_eq!(store.get(&original.id).unwrap().name, "Original");

        let reopened = MacroStore::open(&path).unwrap();
        assert_eq!(reopened.get(&original.id).unwrap().name, "Original");

        let _ = fs::remove_dir(tmp_path);
        let _ = fs::remove_file(path);
    }

    #[test]
    fn snapshot_restore_reverts_memory_and_disk_exactly() {
        let path = std::env::temp_dir().join(format!(
            "auto_macro_clicker_test_{}.json",
            uuid::Uuid::new_v4()
        ));
        let store = MacroStore::open(&path).unwrap();
        let original = store.save(MacroProfile::empty("Original")).unwrap();
        let snapshot = store.list();

        let mut changed = original.clone();
        changed.name = "Changed".into();
        store.save(changed).unwrap();
        store.restore_snapshot(snapshot.clone()).unwrap();

        assert_eq!(store.get(&original.id).unwrap().name, "Original");
        assert_eq!(
            store.get(&original.id).unwrap().updated_at,
            snapshot[0].updated_at
        );
        let reopened = MacroStore::open(&path).unwrap();
        assert_eq!(reopened.get(&original.id).unwrap().name, "Original");
        assert_eq!(
            reopened.get(&original.id).unwrap().updated_at,
            snapshot[0].updated_at
        );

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

        let store = MacroStore::open(&path).unwrap();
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

        let store = MacroStore::open(&path).unwrap();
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

        let store = MacroStore::open(&path).unwrap();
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

        let store = MacroStore::open(&path).unwrap();
        assert_eq!(store.list().len(), 1);
        assert_eq!(store.list()[0].name, "Valid");
        store.save(MacroProfile::empty("Another valid")).unwrap();
        assert!(fs::read_to_string(&path).unwrap().contains("Malformed"));

        let _ = fs::remove_file(path);
    }
}
