use std::{
    fs,
    path::{Path, PathBuf},
    sync::Arc,
};

use anyhow::{bail, Context, Result};
use chrono::Utc;
use parking_lot::RwLock;
use serde_json::Value;

use crate::model::{MacroProfile, CURRENT_MACRO_SCHEMA_VERSION};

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
        macros.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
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
        let now = Utc::now();

        if let Some(existing) = macros.iter_mut().find(|item| item.id == macro_profile.id) {
            macro_profile.created_at = existing.created_at;
            macro_profile.updated_at = now;
            *existing = macro_profile.clone();
        } else {
            if macro_profile.created_at > now {
                macro_profile.created_at = now;
            }
            macro_profile.updated_at = now;
            macros.push(macro_profile.clone());
        }

        self.persist_locked(&macros)?;
        Ok(macro_profile)
    }

    pub fn delete(&self, id: &str) -> Result<bool> {
        let mut macros = self.macros.write();
        let len_before = macros.len();
        macros.retain(|item| item.id != id);
        let removed = macros.len() != len_before;
        if removed {
            self.persist_locked(&macros)?;
        }
        Ok(removed)
    }

    fn persist_locked(&self, macros: &[MacroProfile]) -> Result<()> {
        let mut values = macros
            .iter()
            .map(serde_json::to_value)
            .collect::<std::result::Result<Vec<_>, _>>()
            .context("failed to serialize macros")?;
        values.extend(self.unsupported_macros.read().iter().cloned());
        let raw = serde_json::to_string_pretty(&values).context("failed to serialize macros")?;
        atomic_write(&self.path, raw.as_bytes())
    }
}

fn parse_macro_file(raw: &str) -> Result<(Vec<MacroProfile>, Vec<Value>)> {
    let values: Vec<Value> = serde_json::from_str(raw)?;
    let mut macros = Vec::new();
    let mut unsupported = Vec::new();

    for value in values {
        if schema_version_for_value(&value)
            .is_some_and(|version| version > u64::from(CURRENT_MACRO_SCHEMA_VERSION))
        {
            unsupported.push(value);
        } else {
            macros.push(serde_json::from_value(value)?);
        }
    }

    Ok((macros, unsupported))
}

fn schema_version_for_value(value: &Value) -> Option<u64> {
    value
        .as_object()
        .and_then(|object| object.get("schemaVersion"))
        .and_then(Value::as_u64)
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
}
