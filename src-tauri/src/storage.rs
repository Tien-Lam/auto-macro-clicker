use std::{
    fs,
    path::{Path, PathBuf},
    sync::Arc,
};

use anyhow::{Context, Result};
use chrono::Utc;
use parking_lot::RwLock;

use crate::model::MacroProfile;

#[derive(Clone)]
pub struct MacroStore {
    path: Arc<PathBuf>,
    macros: Arc<RwLock<Vec<MacroProfile>>>,
}

impl MacroStore {
    pub fn open(path: impl Into<PathBuf>) -> Result<Self> {
        let path = path.into();
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).with_context(|| {
                format!("failed to create macro data directory {}", parent.display())
            })?;
        }

        let macros = if path.exists() {
            let raw = fs::read_to_string(&path)
                .with_context(|| format!("failed to read {}", path.display()))?;
            if raw.trim().is_empty() {
                Vec::new()
            } else {
                serde_json::from_str(&raw)
                    .with_context(|| format!("failed to parse {}", path.display()))?
            }
        } else {
            Vec::new()
        };

        Ok(Self {
            path: Arc::new(path),
            macros: Arc::new(RwLock::new(macros)),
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
        let raw = serde_json::to_string_pretty(macros).context("failed to serialize macros")?;
        atomic_write(&self.path, raw.as_bytes())
    }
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
}
