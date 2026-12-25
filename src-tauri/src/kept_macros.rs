//! Keeps what the user removed: deleted macros and thrown-away recordings for
//! 30 days, and the steps that a recording replaced as earlier versions.
use std::{
    collections::BTreeMap,
    fs,
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{
    model::{InputStep, MacroProfile},
    storage::atomic_write,
    visual::Plan,
};

const SCHEMA_VERSION: u32 = 1;
const KEEP_REMOVED_MS: u64 = 30 * 24 * 60 * 60 * 1_000;
const MAX_REMOVED: usize = 100;
const MAX_VERSIONS: usize = 20;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) enum RemovedKind {
    Macro,
    Recording,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(tag = "format", rename_all = "camelCase", deny_unknown_fields)]
enum RemovedContent {
    Windows {
        profile: Box<MacroProfile>,
        conditions: Option<Box<Plan>>,
    },
    /// A Mac macro as the user can export it, with its conditions.
    #[serde(rename_all = "camelCase")]
    Macos {
        profile_json: String,
        conditions: Option<Box<Plan>>,
    },
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Removed {
    id: String,
    kind: RemovedKind,
    name: String,
    step_count: usize,
    removed_at_ms: u64,
    content: RemovedContent,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Version {
    pub(crate) id: String,
    pub(crate) saved_at_ms: u64,
    pub(crate) steps: Vec<InputStep>,
    pub(crate) conditions: Option<Box<Plan>>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct KeptFile {
    schema_version: u32,
    removed: Vec<Removed>,
    versions: BTreeMap<String, Vec<Version>>,
}

impl Default for KeptFile {
    fn default() -> Self {
        Self {
            schema_version: SCHEMA_VERSION,
            removed: Vec::new(),
            versions: BTreeMap::new(),
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RemovedSummary {
    id: String,
    kind: RemovedKind,
    platform: &'static str,
    name: String,
    step_count: usize,
    removed_at_ms: u64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct VersionSummary {
    id: String,
    saved_at_ms: u64,
    step_count: usize,
}

pub(crate) enum Restored {
    Windows(Box<MacroProfile>, Option<Box<Plan>>),
    Macos(String, Option<Box<Plan>>),
}

pub(crate) struct KeptMacros {
    path: PathBuf,
    gate: Mutex<()>,
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |time| time.as_millis() as u64)
}

fn without_empty(conditions: Plan) -> Option<Box<Plan>> {
    (!conditions.rules.is_empty()).then(|| Box::new(conditions))
}

impl KeptMacros {
    pub(crate) fn new(path: PathBuf) -> Self {
        Self {
            path,
            gate: Mutex::new(()),
        }
    }

    fn read(&self, now: u64) -> Result<KeptFile, String> {
        let bytes = match fs::read(&self.path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok(KeptFile::default())
            }
            Err(error) => return Err(format!("removed macros could not be read: {error}")),
        };
        let mut file = match serde_json::from_slice::<KeptFile>(&bytes) {
            Ok(file) if file.schema_version == SCHEMA_VERSION => file,
            // A newer version may read this file, so set it aside unchanged.
            _ => {
                let aside = self.path.with_extension(format!("unreadable-{now}.json"));
                fs::rename(&self.path, &aside).map_err(|error| {
                    format!("removed macros are damaged and could not be set aside: {error}")
                })?;
                KeptFile::default()
            }
        };
        file.removed
            .retain(|item| now.saturating_sub(item.removed_at_ms) < KEEP_REMOVED_MS);
        Ok(file)
    }

    fn change<T>(
        &self,
        change: impl FnOnce(&mut KeptFile, u64) -> Result<T, String>,
    ) -> Result<T, String> {
        let _gate = self.gate.lock();
        let now = now_ms();
        let mut file = self.read(now)?;
        let result = change(&mut file, now)?;
        let bytes = serde_json::to_vec(&file).map_err(|error| error.to_string())?;
        atomic_write(&self.path, &bytes).map_err(|error| error.to_string())?;
        Ok(result)
    }

    fn keep(
        &self,
        kind: RemovedKind,
        name: String,
        step_count: usize,
        content: RemovedContent,
    ) -> Result<String, String> {
        self.change(|file, now| {
            let id = Uuid::new_v4().to_string();
            file.removed.insert(
                0,
                Removed {
                    id: id.clone(),
                    kind,
                    name,
                    step_count,
                    removed_at_ms: now,
                    content,
                },
            );
            file.removed.truncate(MAX_REMOVED);
            Ok(id)
        })
    }

    pub(crate) fn keep_removed(
        &self,
        kind: RemovedKind,
        profile: MacroProfile,
        conditions: Plan,
    ) -> Result<String, String> {
        self.keep(
            kind,
            profile.name.clone(),
            profile.steps.len(),
            RemovedContent::Windows {
                profile: Box::new(profile),
                conditions: without_empty(conditions),
            },
        )
    }

    pub(crate) fn keep_removed_macos(
        &self,
        name: String,
        step_count: usize,
        profile_json: String,
        conditions: Plan,
    ) -> Result<String, String> {
        self.keep(
            RemovedKind::Macro,
            name,
            step_count,
            RemovedContent::Macos {
                profile_json,
                conditions: without_empty(conditions),
            },
        )
    }

    pub(crate) fn removed(&self) -> Result<Vec<RemovedSummary>, String> {
        let _gate = self.gate.lock();
        Ok(self
            .read(now_ms())?
            .removed
            .into_iter()
            .map(|item| RemovedSummary {
                id: item.id,
                kind: item.kind,
                platform: match item.content {
                    RemovedContent::Windows { .. } => "windows",
                    RemovedContent::Macos { .. } => "macos",
                },
                name: item.name,
                step_count: item.step_count,
                removed_at_ms: item.removed_at_ms,
            })
            .collect())
    }

    /// The content of an entry, which stays until `forget_removed`.
    pub(crate) fn find_removed(&self, id: &str) -> Result<Restored, String> {
        let _gate = self.gate.lock();
        self.read(now_ms())?
            .removed
            .into_iter()
            .find(|item| item.id == id)
            .map(|item| match item.content {
                RemovedContent::Windows {
                    profile,
                    conditions,
                } => Restored::Windows(profile, conditions),
                RemovedContent::Macos {
                    profile_json,
                    conditions,
                } => Restored::Macos(profile_json, conditions),
            })
            .ok_or_else(|| "this macro is no longer kept".into())
    }

    pub(crate) fn forget_removed(&self, id: &str) -> Result<(), String> {
        self.change(|file, _| {
            file.removed.retain(|item| item.id != id);
            Ok(())
        })
    }

    pub(crate) fn keep_version(
        &self,
        macro_id: &str,
        steps: Vec<InputStep>,
        conditions: Plan,
    ) -> Result<(), String> {
        self.change(|file, now| {
            let versions = file.versions.entry(macro_id.to_string()).or_default();
            versions.insert(
                0,
                Version {
                    id: Uuid::new_v4().to_string(),
                    saved_at_ms: now,
                    steps,
                    conditions: without_empty(conditions),
                },
            );
            versions.truncate(MAX_VERSIONS);
            Ok(())
        })
    }

    pub(crate) fn versions(&self, macro_id: &str) -> Result<Vec<VersionSummary>, String> {
        let _gate = self.gate.lock();
        Ok(self
            .read(now_ms())?
            .versions
            .remove(macro_id)
            .unwrap_or_default()
            .into_iter()
            .map(|version| VersionSummary {
                id: version.id,
                saved_at_ms: version.saved_at_ms,
                step_count: version.steps.len(),
            })
            .collect())
    }

    pub(crate) fn find_version(&self, macro_id: &str, id: &str) -> Result<Version, String> {
        let _gate = self.gate.lock();
        self.read(now_ms())?
            .versions
            .remove(macro_id)
            .unwrap_or_default()
            .into_iter()
            .find(|version| version.id == id)
            .ok_or_else(|| "this version is no longer kept".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{schema_v2::MacroPlatform, visual::MacroKey};

    struct Folder(PathBuf);
    impl Folder {
        fn new() -> Self {
            let path = std::env::temp_dir().join(format!("amc-kept-{}", Uuid::new_v4()));
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }
        fn kept(&self) -> KeptMacros {
            KeptMacros::new(self.0.join("kept-macros.json"))
        }
    }
    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn no_conditions() -> Plan {
        Plan::empty(MacroKey {
            platform: MacroPlatform::Windows,
            macro_id: "macro".into(),
        })
    }

    fn profile(name: &str) -> MacroProfile {
        serde_json::from_value(serde_json::json!({
            "schemaVersion": 1, "id": "macro", "name": name,
            "target": { "kind": "global" }, "trigger": { "kind": "manual" },
            "playback": {
                "repeatCount": 1, "durationMs": null, "initialDelayMs": 0,
                "repeatDelayMs": 0, "timingMode": "recorded", "fixedStepDelayMs": 100
            },
            "steps": [{ "id": "a", "type": "wait", "enabled": true, "delayMs": 0, "durationMs": 5 }],
            "notes": "", "createdAt": "2026-01-01T00:00:00Z", "updatedAt": "2026-01-01T00:00:00Z"
        }))
        .unwrap()
    }

    #[test]
    fn a_removed_macro_comes_back_whole_and_is_then_forgotten() {
        let folder = Folder::new();
        let id = folder
            .kept()
            .keep_removed(RemovedKind::Macro, profile("Ore run"), no_conditions())
            .unwrap();

        // Read by another instance, as after a restart.
        let kept = folder.kept();
        let [item] = &kept.removed().unwrap()[..] else {
            panic!("one entry");
        };
        assert_eq!((item.name.as_str(), item.step_count), ("Ore run", 1));
        let Restored::Windows(restored, None) = kept.find_removed(&id).unwrap() else {
            panic!("a Windows macro without conditions");
        };
        assert_eq!(restored.steps.len(), 1);

        kept.forget_removed(&id).unwrap();
        assert!(kept.removed().unwrap().is_empty());
        assert!(kept.find_removed(&id).is_err());
    }

    #[test]
    fn removed_macros_are_dropped_after_thirty_days() {
        let folder = Folder::new();
        let kept = folder.kept();
        kept.keep_removed(RemovedKind::Macro, profile("Old"), no_conditions())
            .unwrap();
        let now = now_ms();
        assert_eq!(
            kept.read(now + KEEP_REMOVED_MS - 1_000)
                .unwrap()
                .removed
                .len(),
            1
        );
        assert!(kept
            .read(now + KEEP_REMOVED_MS + 1_000)
            .unwrap()
            .removed
            .is_empty());
    }

    #[test]
    fn the_latest_twenty_versions_are_kept_for_each_macro() {
        let folder = Folder::new();
        let kept = folder.kept();
        for _ in 0..MAX_VERSIONS + 2 {
            kept.keep_version("macro", profile("x").steps, no_conditions())
                .unwrap();
        }
        let versions = kept.versions("macro").unwrap();
        assert_eq!(versions.len(), MAX_VERSIONS);
        assert!(kept.versions("other").unwrap().is_empty());
        assert_eq!(
            kept.find_version("macro", &versions[0].id)
                .unwrap()
                .steps
                .len(),
            1
        );
        assert!(kept.find_version("other", &versions[0].id).is_err());
    }

    #[test]
    fn a_file_that_cannot_be_read_is_set_aside_unchanged() {
        let folder = Folder::new();
        let path = folder.0.join("kept-macros.json");
        fs::write(&path, br#"{"schemaVersion":9}"#).unwrap();
        let kept = folder.kept();
        assert!(kept.removed().unwrap().is_empty());
        let aside: Vec<_> = fs::read_dir(&folder.0)
            .unwrap()
            .map(|entry| fs::read(entry.unwrap().path()).unwrap())
            .collect();
        assert_eq!(aside, [br#"{"schemaVersion":9}"#.to_vec()]);
    }
}
