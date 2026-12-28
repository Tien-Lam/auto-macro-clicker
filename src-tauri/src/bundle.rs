//! Strict portable bundles and a rollback journal for the two authoritative stores.
use crate::{
    model::{MacroProfile, TargetSpec, TriggerSpec},
    schema_v2::{self, MacroPlatform, SchemaV2MacroProfile},
    storage::{self, MacroStore},
    timestamp::UtcTimestamp,
    visual::{MacroKey, Outcome, Plan, VisualStore},
};
use anyhow::{bail, Context, Result};
use base64::{engine::general_purpose::STANDARD, Engine};
use serde::{Deserialize, Serialize};
use serde_json::{value::RawValue, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, HashSet},
    fs,
    io::Read,
    path::{Path, PathBuf},
};
use uuid::Uuid;

pub(crate) const MAX_BUNDLE_BYTES: usize = 32 * 1024 * 1024;
pub(crate) const MAX_STORE_BYTES: usize = 64 * 1024 * 1024;
const MAX_ENTRIES: usize = 128;
const MAX_STEPS: usize = 10_000;
const FORMAT: &str = "auto-macro-clicker-bundle";
type ProfileInfo = (String, String, u32, MacroPlatform, Vec<(String, bool)>);

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Metadata {
    pub tags: Vec<String>,
    pub favorite: bool,
}
impl Metadata {
    fn validate(&self) -> Result<()> {
        if self.tags.len() > 32 {
            bail!("bundle metadata has too many tags");
        }
        let mut seen = HashSet::new();
        for tag in &self.tags {
            let normalized = tag.split_whitespace().collect::<Vec<_>>().join(" ");
            if tag.is_empty()
                || tag.encode_utf16().count() > 64
                || normalized != *tag
                || tag.chars().any(|c| c.is_control() || c == ',')
                || !seen.insert(tag.to_lowercase())
            {
                bail!("bundle tags must be bounded, canonical and distinct");
            }
        }
        Ok(())
    }
}
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Bundle {
    format: String,
    bundle_version: u32,
    entries: Vec<Entry>,
}
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Entry {
    entry_id: String,
    #[serde(rename = "macro")]
    profile: Box<RawValue>,
    visual_conditions: Plan,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[serde(deserialize_with = "deserialize_metadata")]
    metadata: Option<Metadata>,
}
fn deserialize_metadata<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> std::result::Result<Option<Metadata>, D::Error> {
    Metadata::deserialize(deserializer).map(Some)
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Selection {
    pub macro_id: Option<String>,
    pub storage_key: Option<String>,
    pub metadata: Option<Metadata>,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PreviewEntry {
    entry_id: String,
    name: String,
    macro_id: String,
    schema_version: u32,
    platform: MacroPlatform,
    step_count: usize,
    condition_count: usize,
    conflicts: Vec<String>,
    inactive: bool,
    metadata: Option<Metadata>,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Preview {
    pub digest: String,
    entries: Vec<PreviewEntry>,
    warnings: Vec<String>,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ImportedEntry {
    entry_id: String,
    macro_id: String,
    name: String,
    inactive: bool,
    storage_key: Option<String>,
    metadata: Option<Metadata>,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ImportResult {
    imported: Vec<ImportedEntry>,
    message: String,
}

fn bounded_text(value: &str, max: usize, field: &str) -> Result<()> {
    if value.trim().is_empty() || value.len() > max {
        bail!("bundle {field} is empty or too long");
    }
    Ok(())
}
fn profile_info(raw: &str) -> Result<ProfileInfo> {
    let value: Value = serde_json::from_str(raw)?;
    let version = value
        .get("schemaVersion")
        .and_then(Value::as_u64)
        .context("bundle macros require explicit schemaVersion")?;
    let (id, name, notes, platform, steps) = match version {
        1 => {
            let profile: MacroProfile =
                serde_json::from_str(raw).context("invalid bundle schema v1 macro")?;
            profile.validate_steps().map_err(anyhow::Error::msg)?;
            if profile.updated_at < profile.created_at {
                bail!("updatedAt must not be earlier than createdAt");
            }
            if let TargetSpec::Window {
                hwnd,
                process_id,
                exe_name,
                ..
            } = &profile.target
            {
                if *hwnd <= 0
                    || *hwnd as u64 > schema_v2::JSON_SAFE_UNSIGNED_INTEGER_MAX
                    || *process_id == 0
                {
                    bail!("invalid Windows bundle target identity");
                }
                bounded_text(exe_name, 512, "target exeName")?;
            }
            if profile.playback.repeat_count == Some(0) || profile.playback.duration_ms == Some(0) {
                bail!("invalid playback repeat or duration");
            }
            if profile.playback.random_delay_ms == Some(0)
                || profile.playback.random_radius_px == Some(0)
            {
                bail!("invalid playback random setting");
            }
            crate::run_settings::validate_run_settings(&profile.playback)
                .map_err(anyhow::Error::msg)?;
            let playback = &profile.playback;
            let mut timings = vec![
                playback.initial_delay_ms,
                playback.repeat_delay_ms,
                playback.fixed_step_delay_ms,
            ];
            timings.extend(playback.duration_ms);
            for step in &profile.steps {
                timings.push(step.delay_ms());
                if let crate::model::InputStep::Wait { duration_ms, .. } = step {
                    timings.push(*duration_ms);
                }
            }
            if timings
                .into_iter()
                .any(|time| time > schema_v2::JSON_SAFE_UNSIGNED_INTEGER_MAX)
            {
                bail!("bundle timing exceeds JavaScript safe integer range");
            }
            match &profile.trigger {
                TriggerSpec::Hotkey { combo, .. } => {
                    crate::shortcut::parse_shortcut(
                        combo,
                        crate::shortcut::ShortcutPlatform::Windows,
                    )
                    .map_err(anyhow::Error::msg)?;
                }
                TriggerSpec::GamepadButton { device, button, .. }
                    if device
                        .as_ref()
                        .is_some_and(|s| s.trim().is_empty() || s.len() > 512)
                        || !matches!(
                            button.as_str(),
                            "South"
                                | "East"
                                | "North"
                                | "West"
                                | "C"
                                | "Z"
                                | "LeftTrigger"
                                | "LeftTrigger2"
                                | "RightTrigger"
                                | "RightTrigger2"
                                | "Select"
                                | "Start"
                                | "Mode"
                                | "LeftThumb"
                                | "RightThumb"
                                | "DPadUp"
                                | "DPadDown"
                                | "DPadLeft"
                                | "DPadRight"
                                | "Unknown"
                        ) =>
                {
                    bail!("unknown bundle gamepad trigger");
                }
                TriggerSpec::Schedule { schedule } => {
                    crate::schedules::validate_schedule(schedule).map_err(anyhow::Error::msg)?;
                }
                _ => {}
            }
            let steps = profile
                .steps
                .iter()
                .map(|s| (s.id().to_owned(), s.is_enabled()))
                .collect();
            (
                profile.id,
                profile.name,
                profile.notes,
                MacroPlatform::Windows,
                steps,
            )
        }
        2 => {
            schema_v2::validate_schema_v2_import(raw).map_err(anyhow::Error::msg)?;
            let profile: SchemaV2MacroProfile = serde_json::from_str(raw)?;
            let steps = profile
                .steps
                .iter()
                .zip(value["steps"].as_array().unwrap())
                .map(|(s, value)| {
                    (
                        s.id().to_owned(),
                        value["enabled"].as_bool().unwrap_or(false),
                    )
                })
                .collect();
            (
                profile.id,
                profile.name,
                profile.notes,
                profile.platform,
                steps,
            )
        }
        _ => bail!("unsupported macro schema in bundle"),
    };
    bounded_text(&id, 128, "macro id")?;
    bounded_text(&name, 512, "macro name")?;
    if notes.len() > 65536 {
        bail!("bundle notes exceed size limit");
    }
    let steps: Vec<(String, bool)> = steps;
    if steps.len() > MAX_STEPS {
        bail!("bundle macro has too many steps");
    }
    let mut seen = HashSet::new();
    for (id, _) in &steps {
        bounded_text(id, 128, "step id")?;
        if !seen.insert(id) {
            bail!("duplicate bundle step id");
        }
    }
    Ok((id, name, version as u32, platform, steps))
}
pub(crate) fn validate_schema_v1(raw: &str) -> Result<MacroProfile> {
    schema_v2::reject_duplicate_json_fields(raw).map_err(anyhow::Error::msg)?;
    let profile: MacroProfile = serde_json::from_str(raw)?;
    if !profile.has_supported_schema_version() {
        bail!("unsupported schema v1 macro");
    }
    profile_info(&serde_json::to_string(&profile)?)?;
    Ok(profile)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        detectors::{image::ImageDetector, Detector},
        model::InputStep,
        visual::{Reference, Rule, Scope},
    };
    struct Temp(PathBuf);
    impl Temp {
        fn new() -> Self {
            let path = std::env::temp_dir().join(format!("amc-bundle-{}", Uuid::new_v4()));
            fs::create_dir(&path).unwrap();
            Self(path)
        }
    }
    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    fn profile() -> MacroProfile {
        let mut profile = MacroProfile::empty("Guarded");
        profile.trigger = TriggerSpec::Hotkey {
            combo: "Ctrl+F8".into(),
            mode: None,
        };
        profile.steps = vec![
            InputStep::Wait {
                id: "a".into(),
                enabled: true,
                delay_ms: 0,
                duration_ms: 1,
            },
            InputStep::Wait {
                id: "b".into(),
                enabled: true,
                delay_ms: 0,
                duration_ms: 2,
            },
        ];
        profile
    }
    fn bundle_for(profile: &MacroProfile) -> String {
        let mut plan = Plan::empty(MacroKey {
            platform: MacroPlatform::Windows,
            macro_id: profile.id.clone(),
        });
        plan.rules.push(Rule {
            id: "guard".into(),
            before_step_id: "a".into(),
            enabled: true,
            detector: Detector::Image(ImageDetector {
                scope: Scope::Screen {},
                reference: Reference {
                    width: 1,
                    height: 1,
                    rgba_base64: STANDARD.encode([1, 2, 3, 255]),
                },
                threshold_percent: 95,
            }),
            on_match: Outcome::Continue {},
            on_mismatch: Outcome::Jump {
                step_id: "b".into(),
            },
            wait: None,
            match_position: None,
            store_as: None,
        });
        serde_json::to_string(&Bundle {
            format: FORMAT.into(),
            bundle_version: 1,
            entries: vec![Entry {
                entry_id: "one".into(),
                profile: serde_json::value::to_raw_value(profile).unwrap(),
                visual_conditions: plan,
                metadata: Some(Metadata {
                    tags: vec!["Work".into()],
                    favorite: true,
                }),
            }],
        })
        .unwrap()
    }
    #[test]
    fn new_copy_remaps_complete_guards_and_preserves_unsupported_entries() {
        let temp = Temp::new();
        let path = temp.0.join("macros.json");
        let unsupported = r#"{"schemaVersion":99,"id":"future","opaque": [1, 2]}"#;
        fs::write(&path, format!("[{unsupported}]")).unwrap();
        let store = MacroStore::open(&path).unwrap();
        let visual = VisualStore::new(temp.0.join("visual-conditions.json"));
        fs::write(
            visual.path(),
            r#"{"schemaVersion":1,"entries":{"macos:future":{"schemaVersion":99,"opaque":true}}}"#,
        )
        .unwrap();
        let original = profile();
        let raw = bundle_for(&original);
        let digest = preview(&store, &raw).unwrap().digest;
        let result = import(&store, &visual, &raw, vec!["one".into()], &digest).unwrap();
        let new_id = &result.imported[0].macro_id;
        if !cfg!(target_os = "windows") {
            assert!(result.imported[0].storage_key.is_some());
        }
        assert_ne!(new_id, &original.id);
        let exported = store.export_json().unwrap();
        assert!(exported.contains(unsupported));
        let values: Vec<Value> = serde_json::from_str(&exported).unwrap();
        let copy = values.iter().find(|p| p["id"] == *new_id).unwrap();
        assert_eq!(copy["trigger"]["kind"], "manual");
        assert_ne!(copy["steps"][0]["id"], "a");
        let plan = visual
            .get(MacroKey {
                platform: MacroPlatform::Windows,
                macro_id: new_id.clone(),
            })
            .unwrap();
        assert_eq!(
            plan.rules[0].before_step_id,
            copy["steps"][0]["id"].as_str().unwrap()
        );
        assert_eq!(
            plan.rules[0].on_mismatch,
            Outcome::Jump {
                step_id: copy["steps"][1]["id"].as_str().unwrap().into()
            }
        );
        assert_ne!(plan.rules[0].id, "guard");
        assert!(fs::read_to_string(visual.path())
            .unwrap()
            .contains("\"schemaVersion\":99"));
        assert!(!temp.0.join("bundle-transaction.json").exists());
        let again = export(
            &store,
            &visual,
            vec![Selection {
                macro_id: Some(new_id.clone()),
                storage_key: None,
                metadata: None,
            }],
        )
        .unwrap();
        assert!(validate(&again).is_ok());
    }
    #[test]
    fn a_condition_kind_newer_than_1_1_0_survives_import_and_export() {
        let temp = Temp::new();
        let store = MacroStore::open(temp.0.join("macros.json")).unwrap();
        let visual = VisualStore::new(temp.0.join("visual-conditions.json"));
        let mut bundle: Value = serde_json::from_str(&bundle_for(&profile())).unwrap();
        let plan = &mut bundle["entries"][0]["visualConditions"];
        plan["schemaVersion"] = 2.into();
        let rule = plan["rules"][0].as_object_mut().unwrap();
        for field in ["scope", "reference", "thresholdPercent"] {
            rule.remove(field).unwrap();
        }
        rule.insert(
            "detector".into(),
            serde_json::json!({"kind": "chance", "percent": 30}),
        );
        let raw = bundle.to_string();
        let digest = preview(&store, &raw).unwrap().digest;
        let result = import(&store, &visual, &raw, vec!["one".into()], &digest).unwrap();
        let selection = Selection {
            macro_id: Some(result.imported[0].macro_id.clone()),
            storage_key: None,
            metadata: None,
        };
        let again: Value =
            serde_json::from_str(&export(&store, &visual, vec![selection]).unwrap()).unwrap();
        let stored = &again["entries"][0]["visualConditions"];
        assert_eq!(stored["schemaVersion"], 2);
        assert_eq!(stored["rules"][0]["detector"]["percent"], 30);
        assert_eq!(stored["rules"][0]["onMismatch"]["kind"], "jump");
    }
    #[test]
    fn rejects_entire_invalid_bundle_stale_digest_and_bad_selections_without_writes() {
        let temp = Temp::new();
        let store = MacroStore::open(temp.0.join("macros.json")).unwrap();
        let visual = VisualStore::new(temp.0.join("visual-conditions.json"));
        let raw = bundle_for(&profile());
        let digest = preview(&store, &raw).unwrap().digest;
        for selected in [
            vec![],
            vec!["missing".into()],
            vec!["one".into(), "one".into()],
        ] {
            assert!(import(&store, &visual, &raw, selected, &digest).is_err());
        }
        assert!(import(&store, &visual, &raw, vec!["one".into()], "stale").is_err());
        let duplicate = raw.replacen(
            "\"bundleVersion\":1",
            "\"bundleVersion\":1,\"bundleVersion\":1",
            1,
        );
        assert!(preview(&store, &duplicate).is_err());
        let mut bad: Value = serde_json::from_str(&raw).unwrap();
        let mut sibling = bad["entries"][0].clone();
        sibling["entryId"] = "unselected".into();
        sibling["macro"]["schemaVersion"] = 99.into();
        bad["entries"].as_array_mut().unwrap().push(sibling);
        assert!(import(
            &store,
            &visual,
            &bad.to_string(),
            vec!["one".into()],
            &digest
        )
        .is_err());
        bad = serde_json::from_str(&raw).unwrap();
        bad["entries"][0]["visualConditions"]["rules"][0]["enabled"] = false.into();
        bad["entries"][0]["visualConditions"]["rules"][0]["beforeStepId"] = "missing".into();
        assert!(validate(&bad.to_string()).is_err());
        bad = serde_json::from_str(&raw).unwrap();
        bad["entries"][0]["visualConditions"]["rules"][0]["reference"]["rgbaBase64"] =
            "broken".into();
        assert!(validate(&bad.to_string()).is_err());
        assert!(validate(&" ".repeat(MAX_BUNDLE_BYTES + 1)).is_err());
        assert!(!temp.0.join("macros.json").exists());
        assert!(!visual.path().exists());
    }
    #[test]
    fn failure_at_each_publish_boundary_rolls_back_both_stores_exactly() {
        for point in 1..=3 {
            let temp = Temp::new();
            let macros = temp.0.join("macros.json");
            let visual = temp.0.join("visual-conditions.json");
            fs::write(&macros, b"old macros").unwrap();
            fs::write(&visual, b"old guards").unwrap();
            assert!(persist_with_checkpoint(
                &macros,
                &visual,
                b"new macros",
                b"new guards",
                |at| {
                    if at == point {
                        bail!("injected failure");
                    }
                    Ok(())
                }
            )
            .is_err());
            assert_eq!(fs::read(&macros).unwrap(), b"old macros");
            assert_eq!(fs::read(&visual).unwrap(), b"old guards");
            assert!(!temp.0.join("bundle-transaction.json").exists());
        }
    }
    #[test]
    fn crash_at_each_boundary_recovers_before_loading_and_restores_absent_files() {
        for point in 1..=3 {
            let temp = Temp::new();
            let macros = temp.0.join("macros.json");
            let visual = temp.0.join("visual-conditions.json");
            fs::write(&macros, b"[]").unwrap();
            let crashed = std::panic::catch_unwind(|| {
                let _ =
                    persist_with_checkpoint(&macros, &visual, b"new macros", b"new guards", |at| {
                        if at == point {
                            panic!("simulated process crash");
                        }
                        Ok(())
                    });
            });
            assert!(crashed.is_err());
            assert!(ensure_no_pending_transaction(&macros).is_err());
            recover(&temp.0).unwrap();
            assert_eq!(fs::read(&macros).unwrap(), b"[]");
            assert!(!visual.exists());
            assert!(MacroStore::open(macros).unwrap().list().is_empty());
        }
    }
    #[test]
    fn blocked_rollback_retains_journal_and_all_mutations_fail_closed() {
        let temp = Temp::new();
        let macros = temp.0.join("macros.json");
        let visual = temp.0.join("visual-conditions.json");
        let store = MacroStore::open(&macros).unwrap();
        let error = persist_with_checkpoint(&macros, &visual, b"new macros", b"new guards", |at| {
            if at == 2 {
                fs::remove_file(&visual)?;
                fs::create_dir(&visual)?;
                bail!("injected rollback obstruction");
            }
            Ok(())
        });
        assert!(error.is_err());
        assert!(temp.0.join("bundle-transaction.json").exists());
        assert!(store.delete("none").is_err());
        assert!(store.restore_pre_v2_backup().is_err());
        let visual_store = VisualStore::new(visual.clone());
        assert!(visual_store
            .save(Plan::empty(MacroKey {
                platform: MacroPlatform::Windows,
                macro_id: "fresh".into()
            }))
            .is_err());
        assert!(recover(&temp.0).is_err());
        fs::remove_dir(visual).unwrap();
        recover(&temp.0).unwrap();
    }
    #[test]
    fn bundle_exported_by_1_1_0_validates_and_keeps_its_timestamps() {
        let raw = include_str!("../tests/fixtures/bundle-1.1.0.json");
        let bundle = validate(raw).unwrap();
        assert_eq!(bundle.entries.len(), 5);
        for entry in &bundle.entries {
            let profile: MacroProfile = serde_json::from_str(entry.profile.get()).unwrap();
            assert_eq!(
                serde_json::to_string(&profile).unwrap(),
                entry.profile.get()
            );
        }

        let temp = Temp::new();
        let path = temp.0.join("macros.json");
        let store = MacroStore::open(&path).unwrap();
        let visual = VisualStore::new(temp.0.join("visual-conditions.json"));
        let entry_id = bundle.entries[0].entry_id.clone();
        let digest = preview(&store, raw).unwrap().digest;
        import(&store, &visual, raw, vec![entry_id], &digest).unwrap();
        let stored: Value = serde_json::from_str(&fs::read_to_string(path).unwrap()).unwrap();
        let imported_at = stored[0]["createdAt"].as_str().unwrap();
        assert!(UtcTimestamp::parse_rfc3339(imported_at).is_some());
        assert_eq!(stored[0]["updatedAt"], imported_at);
    }
    #[test]
    fn v2_copies_stay_inactive_backed_up_and_lose_retained_macos_authority() {
        let temp = Temp::new();
        let store = MacroStore::open(temp.0.join("macros.json")).unwrap();
        let visual = VisualStore::new(temp.0.join("visual-conditions.json"));
        let mut profile: Value = serde_json::from_str(include_str!(
            "../tests/fixtures/schema-v2-macos-profile.json"
        ))
        .unwrap();
        profile["target"] = serde_json::json!({"kind":"window","platform":"macos","windowId":42,"processId":7,"bundleId":"test.app","executablePath":"/test/app","processStartedAt":"old-start","userSessionId":"retained-token","title":"Example"});
        let id = profile["id"].as_str().unwrap().to_owned();
        let raw = serde_json::to_string(&Bundle {
            format: FORMAT.into(),
            bundle_version: 1,
            entries: vec![Entry {
                entry_id: "one".into(),
                profile: serde_json::value::to_raw_value(&profile).unwrap(),
                visual_conditions: Plan::empty(MacroKey {
                    platform: MacroPlatform::Macos,
                    macro_id: id,
                }),
                metadata: None,
            }],
        })
        .unwrap();
        let result = import(
            &store,
            &visual,
            &raw,
            vec!["one".into()],
            &preview(&store, &raw).unwrap().digest,
        )
        .unwrap();
        assert!(result.imported[0].inactive);
        assert!(store.list().is_empty());
        let key = result.imported[0].storage_key.as_ref().unwrap();
        let copied: Value =
            serde_json::from_str(&store.export_inactive_schema_v2(key).unwrap()).unwrap();
        let imported_at = copied["createdAt"].as_str().unwrap();
        assert!(imported_at.ends_with("+00:00"), "{imported_at}");
        assert_eq!(copied["target"]["windowId"], 42);
        assert!(copied["target"]["userSessionId"]
            .as_str()
            .unwrap()
            .starts_with("bundle-reselect:"));
        assert_eq!(copied["target"]["kind"], "window");
        assert!(store.schema_v2_upgrade_status().backup_available);
    }
    #[test]
    fn corrupt_second_journal_store_is_rejected_before_either_store_changes() {
        let temp = Temp::new();
        let macros = temp.0.join("macros.json");
        let visual = temp.0.join("visual-conditions.json");
        fs::write(&macros, b"current macros").unwrap();
        fs::write(&visual, b"current guards").unwrap();
        let macros_before = Some(STANDARD.encode(b"old macros"));
        let journal = Journal {
            schema_version: 1,
            macros_digest: journal_digest(&macros_before).unwrap(),
            macros_before,
            visual_before: Some("not valid base64!".into()),
            visual_digest: Some("invalid".into()),
        };
        fs::write(
            journal_path(&macros).unwrap(),
            serde_json::to_vec(&journal).unwrap(),
        )
        .unwrap();
        assert!(recover(&temp.0).is_err());
        assert_eq!(fs::read(&macros).unwrap(), b"current macros");
        assert_eq!(fs::read(&visual).unwrap(), b"current guards");
        assert!(temp.0.join("bundle-transaction.json").exists());
    }
    #[test]
    fn all_shape_limits_unknown_fields_and_reference_relationships_are_strict() {
        let raw = bundle_for(&profile());
        let base: Value = serde_json::from_str(&raw).unwrap();
        let edits: &[(&str, Value)] = &[
            ("/bundleVersion", 2.into()),
            ("/entries/0/entryId", " ".into()),
            ("/entries/0/macro/id", "x".repeat(129).into()),
            ("/entries/0/macro/name", "x".repeat(513).into()),
            ("/entries/0/macro/notes", "x".repeat(65537).into()),
            ("/entries/0/macro/playback/repeatCount", 0.into()),
            (
                "/entries/0/macro/playback/initialDelayMs",
                (schema_v2::JSON_SAFE_UNSIGNED_INTEGER_MAX + 1).into(),
            ),
            (
                "/entries/0/macro/playback",
                serde_json::json!({
                    "repeatCount": 1, "durationMs": null, "initialDelayMs": 0,
                    "repeatDelayMs": 9, "timingMode": "recorded", "fixedStepDelayMs": 40,
                    "runUntilStopped": true
                }),
            ),
            (
                "/entries/0/macro/playback",
                serde_json::json!({
                    "repeatCount": 1, "durationMs": null, "initialDelayMs": 0,
                    "repeatDelayMs": 0, "timingMode": "recorded", "fixedStepDelayMs": 40,
                    "randomRadiusPx": 0
                }),
            ),
            ("/entries/0/macro/trigger/kind", "future".into()),
            ("/entries/0/visualConditions/key/macroId", "other".into()),
            (
                "/entries/0/visualConditions/rules/0/onMismatch/stepId",
                "a".into(),
            ),
            (
                "/entries/0/metadata/tags",
                serde_json::json!(["Work", "work"]),
            ),
            ("/entries/0/metadata/favorite", "true".into()),
        ];
        for (pointer, replacement) in edits {
            let mut bad = base.clone();
            *bad.pointer_mut(pointer).unwrap() = replacement.clone();
            assert!(validate(&bad.to_string()).is_err(), "accepted {pointer}");
        }
        let mut bad = base.clone();
        bad["future"] = true.into();
        assert!(validate(&bad.to_string()).is_err());
        let mut bad = base.clone();
        bad["entries"][0]["macro"]["future"] = true.into();
        assert!(validate(&bad.to_string()).is_err());
        let mut bad = base.clone();
        bad["entries"][0]["visualConditions"]["rules"][0]["scope"]["future"] = true.into();
        assert!(validate(&bad.to_string()).is_err());
        let mut bad = base.clone();
        bad["entries"] = serde_json::json!([]);
        assert!(validate(&bad.to_string()).is_err());
        let mut bad = base.clone();
        bad["entries"] = Value::Array(vec![base["entries"][0].clone(); MAX_ENTRIES + 1]);
        assert!(validate(&bad.to_string()).is_err());
        let mut bad = base.clone();
        bad["entries"][0]["macro"]["steps"] =
            Value::Array(vec![
                base["entries"][0]["macro"]["steps"][0].clone();
                MAX_STEPS + 1
            ]);
        assert!(validate(&bad.to_string()).is_err());
    }
    #[test]
    fn a_copy_keeps_waiting_and_the_matched_place_on_a_pointer_action_only() {
        let temp = Temp::new();
        let store = MacroStore::open(temp.0.join("macros.json")).unwrap();
        let visual = VisualStore::new(temp.0.join("visual-conditions.json"));
        let mut original = profile();
        original.steps[0] = InputStep::MouseMove {
            id: "a".into(),
            enabled: true,
            delay_ms: 0,
            x: 1,
            y: 2,
        };
        let with_action = |profile: &MacroProfile| {
            let mut bundle: Value = serde_json::from_str(&bundle_for(profile)).unwrap();
            let plan = &mut bundle["entries"][0]["visualConditions"];
            plan["schemaVersion"] = 2.into();
            let rule = plan["rules"][0].as_object_mut().unwrap();
            let mut detector = serde_json::json!({"kind": "image"});
            for field in ["scope", "reference", "thresholdPercent"] {
                detector[field] = rule.remove(field).unwrap();
            }
            rule.insert("detector".into(), detector);
            rule.insert("onMismatch".into(), serde_json::json!({"kind": "stop"}));
            rule.insert(
                "matchPosition".into(),
                serde_json::json!({"offsetX": 4, "offsetY": 5}),
            );
            rule.insert(
                "wait".into(),
                serde_json::json!({"until": "match", "timeoutMs": 900, "intervalMs": 100,
                    "onTimeout": {"kind": "jump", "stepId": "b"}}),
            );
            bundle.to_string()
        };
        let raw = with_action(&original);
        let digest = preview(&store, &raw).unwrap().digest;
        let result = import(&store, &visual, &raw, vec!["one".into()], &digest).unwrap();
        let exported: Vec<Value> = serde_json::from_str(&store.export_json().unwrap()).unwrap();
        let plan = visual
            .get(MacroKey {
                platform: MacroPlatform::Windows,
                macro_id: result.imported[0].macro_id.clone(),
            })
            .unwrap();
        assert!(plan.rules[0].match_position.is_some());
        assert_eq!(
            plan.rules[0].wait.as_ref().unwrap().on_timeout,
            Outcome::Jump {
                step_id: exported[0]["steps"][1]["id"].as_str().unwrap().into()
            }
        );
        // The same condition on a wait step has no pointer position to change.
        assert!(preview(&store, &with_action(&profile())).is_err());
    }
    #[test]
    fn a_copy_keeps_loops_and_variables_and_broken_ones_are_refused() {
        let temp = Temp::new();
        let store = MacroStore::open(temp.0.join("macros.json")).unwrap();
        let visual = VisualStore::new(temp.0.join("visual-conditions.json"));
        let mut original = profile();
        original.steps = serde_json::from_value(serde_json::json!([
            {"type": "loopStart", "id": "a", "enabled": true, "delayMs": 0, "count": 3},
            {"type": "setVariable", "id": "b", "enabled": true, "delayMs": 0, "name": "n",
                "change": {"kind": "add", "amount": 0.5}},
            {"type": "loopEnd", "id": "c", "enabled": true, "delayMs": 0},
        ]))
        .unwrap();
        let mut bundle: Value = serde_json::from_str(&bundle_for(&original)).unwrap();
        let plan = &mut bundle["entries"][0]["visualConditions"];
        plan["schemaVersion"] = 2.into();
        plan["rules"] = serde_json::json!([{"id": "r", "beforeStepId": "c", "enabled": true,
            "detector": {"kind": "variable", "name": "n", "comparison": "atLeast", "value": 1},
            "onMatch": {"kind": "exitLoop"}, "onMismatch": {"kind": "continue"}}]);
        let raw = bundle.to_string();
        let digest = preview(&store, &raw).unwrap().digest;
        let result = import(&store, &visual, &raw, vec!["one".into()], &digest).unwrap();
        let plan = visual
            .get(MacroKey {
                platform: MacroPlatform::Windows,
                macro_id: result.imported[0].macro_id.clone(),
            })
            .unwrap();
        let exported: Vec<MacroProfile> =
            serde_json::from_str(&store.export_json().unwrap()).unwrap();
        plan.validate_flow(&exported[0].steps).unwrap();
        for (from, to) in [
            // The condition is no longer inside the loop, or nothing sets its variable.
            (r#""beforeStepId":"c""#, r#""beforeStepId":"a""#),
            (r#""name":"n","value""#, r#""name":"m","value""#),
            (r#""type":"loopEnd""#, r#""type":"wait","durationMs":0"#),
        ] {
            assert!(raw.contains(from), "{from}");
            assert!(preview(&store, &raw.replace(from, to)).is_err(), "{to}");
        }
    }
    #[test]
    fn preview_reports_conflicts_and_each_import_is_a_distinct_copy() {
        let temp = Temp::new();
        let original = profile();
        let path = temp.0.join("macros.json");
        fs::write(&path, serde_json::to_string(&vec![&original]).unwrap()).unwrap();
        let store = MacroStore::open(path).unwrap();
        let visual = VisualStore::new(temp.0.join("visual-conditions.json"));
        let raw = bundle_for(&original);
        let preview = preview(&store, &raw).unwrap();
        assert_eq!(preview.entries[0].conflicts.len(), 2);
        let first = import(&store, &visual, &raw, vec!["one".into()], &preview.digest).unwrap();
        let second = import(&store, &visual, &raw, vec!["one".into()], &preview.digest).unwrap();
        assert_ne!(first.imported[0].macro_id, second.imported[0].macro_id);
        assert_eq!(store.bundle_sources().len(), 3);
    }
    #[test]
    fn legacy_window_copy_keeps_scope_but_clears_durable_authority() {
        let temp = Temp::new();
        let store = MacroStore::open(temp.0.join("macros.json")).unwrap();
        let visual = VisualStore::new(temp.0.join("visual-conditions.json"));
        let mut original = profile();
        original.target = TargetSpec::Window {
            hwnd: 42,
            process_id: 7,
            exe_name: "example.exe".into(),
            exe_path: "C:/example.exe".into(),
            process_started_at: "old-start".into(),
            title: "Example".into(),
        };
        let raw = bundle_for(&original);
        let digest = preview(&store, &raw).unwrap().digest;
        let result = import(&store, &visual, &raw, vec!["one".into()], &digest).unwrap();
        let values: Vec<Value> = serde_json::from_str(&store.export_json().unwrap()).unwrap();
        let copied = values
            .iter()
            .find(|p| p["id"] == result.imported[0].macro_id)
            .unwrap();
        assert_eq!(copied["target"]["kind"], "window");
        assert_eq!(copied["target"]["exePath"], "");
        assert_eq!(copied["target"]["processStartedAt"], "");
        assert_eq!(copied["target"]["hwnd"], 42);
    }
    #[test]
    fn stale_generation_after_guard_publication_rolls_back_without_visibility() {
        let temp = Temp::new();
        let path = temp.0.join("macros.json");
        fs::write(&path, b"[]").unwrap();
        let store = MacroStore::open(&path).unwrap();
        let visual = VisualStore::new(temp.0.join("visual-conditions.json"));
        let raw = bundle_for(&profile());
        let digest = preview(&store, &raw).unwrap().digest;
        let mut count = 0;
        assert!(
            import_guarded(&store, &visual, &raw, vec!["one".into()], &digest, || {
                count += 1;
                if count == 5 {
                    bail!("emergency generation changed");
                }
                Ok(())
            })
            .is_err()
        );
        assert_eq!(store.bundle_sources().len(), 0);
        assert_eq!(fs::read(&path).unwrap(), b"[]");
        assert!(!visual.path().exists());
        assert!(!temp.0.join("bundle-transaction.json").exists());
    }
    #[test]
    fn unsupported_saved_guards_refuse_bundle_export_and_import_without_mutation() {
        let temp = Temp::new();
        let original = profile();
        let path = temp.0.join("macros.json");
        fs::write(&path, serde_json::to_string(&vec![&original]).unwrap()).unwrap();
        let store = MacroStore::open(&path).unwrap();
        let visual = VisualStore::new(temp.0.join("visual-conditions.json"));
        let damaged=serde_json::json!({"schemaVersion":1,"entries":{format!("windows:{}",original.id):{"schemaVersion":99}}}).to_string();
        fs::write(visual.path(), &damaged).unwrap();
        assert!(export(
            &store,
            &visual,
            vec![Selection {
                macro_id: Some(original.id),
                storage_key: None,
                metadata: None
            }]
        )
        .is_err());
        let unknown = serde_json::json!({"schemaVersion":99,"entries":{}}).to_string();
        fs::write(visual.path(), &unknown).unwrap();
        let before = fs::read(&path).unwrap();
        let raw = bundle_for(&profile());
        let digest = preview(&store, &raw).unwrap().digest;
        assert!(import(&store, &visual, &raw, vec!["one".into()], &digest).is_err());
        assert_eq!(fs::read(&path).unwrap(), before);
        assert_eq!(fs::read_to_string(visual.path()).unwrap(), unknown);
    }
}
fn validate(raw: &str) -> Result<Bundle> {
    if raw.len() > MAX_BUNDLE_BYTES {
        bail!("bundle exceeds 32 MiB limit");
    }
    schema_v2::reject_duplicate_json_fields(raw).map_err(anyhow::Error::msg)?;
    let bundle: Bundle = serde_json::from_str(raw).context("invalid complete macro bundle")?;
    if bundle.format != FORMAT || bundle.bundle_version != 1 {
        bail!("unsupported bundle format or version");
    }
    if bundle.entries.is_empty() || bundle.entries.len() > MAX_ENTRIES {
        bail!("bundle must contain between 1 and 128 entries");
    }
    let mut entry_ids = HashSet::new();
    let mut macro_ids = HashSet::new();
    for entry in &bundle.entries {
        bounded_text(&entry.entry_id, 128, "entry id")?;
        if !entry_ids.insert(&entry.entry_id) {
            bail!("duplicate bundle entry id");
        }
        let (id, _, _, platform, steps) = profile_info(entry.profile.get())?;
        if !macro_ids.insert((platform.to_string(), id.clone())) {
            bail!("duplicate bundle macro identity");
        }
        if entry.visual_conditions.key
            != (MacroKey {
                platform,
                macro_id: id,
            })
        {
            bail!("bundle visual-condition key does not match macro");
        }
        entry
            .visual_conditions
            .validate()
            .map_err(anyhow::Error::msg)?;
        let version_1 = serde_json::from_str::<MacroProfile>(entry.profile.get())
            .ok()
            .filter(MacroProfile::has_supported_schema_version);
        if version_1.is_none()
            && entry
                .visual_conditions
                .rules
                .iter()
                .any(|rule| rule.match_position.is_some() || rule.needs_windows_playback())
        {
            bail!("only a Windows version 1 macro can use the matched place, loops, variables or whole-click skips");
        }
        if let Some(profile) = version_1 {
            entry
                .visual_conditions
                .validate_match_positions(&profile.steps)
                .and_then(|()| entry.visual_conditions.validate_flow(&profile.steps))
                .map_err(anyhow::Error::msg)?;
        }
        // Disabled conditions are still imported behavior and must have valid attachments.
        for rule in &entry.visual_conditions.rules {
            let index = steps
                .iter()
                .position(|(id, _)| id == &rule.before_step_id)
                .context("bundle visual attachment is missing")?;
            if rule.enabled && !steps[index].1 {
                bail!("enabled condition attaches to disabled step");
            }
            for outcome in rule.outcomes() {
                if let Outcome::Jump { step_id } = outcome {
                    if !steps
                        .iter()
                        .skip(index + 1)
                        .any(|(id, enabled)| id == step_id && (!rule.enabled || *enabled))
                    {
                        bail!("bundle visual branch must point to a later valid step");
                    }
                }
            }
        }
        if let Some(metadata) = &entry.metadata {
            metadata.validate()?;
        }
    }
    Ok(bundle)
}
fn inactive(version: u32) -> bool {
    version == 2 || !cfg!(target_os = "windows")
}
fn copy_name(name: &str) -> String {
    let suffix = " (imported)";
    let mut end = name.len().min(512 - suffix.len());
    while !name.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}{suffix}", &name[..end])
}
pub(crate) fn export(
    store: &MacroStore,
    visual: &VisualStore,
    selections: Vec<Selection>,
) -> Result<String> {
    if selections.is_empty() || selections.len() > MAX_ENTRIES {
        bail!("select between 1 and 128 bundle macros");
    }
    let sources = store.bundle_sources();
    let mut entries = Vec::new();
    for selection in selections {
        let raw = match (selection.macro_id, selection.storage_key) {
            (Some(id), None) => {
                let matches = sources
                    .iter()
                    .filter(|raw| {
                        serde_json::from_str::<Value>(raw)
                            .ok()
                            .is_some_and(|v| v["id"] == id)
                    })
                    .collect::<Vec<_>>();
                if matches.len() != 1 {
                    bail!("bundle macro selection is missing or ambiguous; reload library");
                }
                matches[0].clone()
            }
            (None, Some(key)) => store
                .export_inactive_schema_v2(&key)
                .or_else(|_| store.export_inactive_schema_v1(&key))?,
            _ => bail!("bundle selection requires exactly one macroId or storageKey"),
        };
        // Legacy standalone JSON aliases/defaults remain readable, while the
        // portable envelope always emits the canonical complete v1 shape.
        let raw = if schema_v2::inspect_macro_import(&raw)
            .map_err(anyhow::Error::msg)?
            .schema_version
            == 1
        {
            serde_json::to_string(&validate_schema_v1(&raw)?)?
        } else {
            raw
        };
        let (id, _, _, platform, _) = profile_info(&raw)?;
        entries.push(Entry {
            entry_id: Uuid::new_v4().to_string(),
            profile: serde_json::from_str(&raw)?,
            visual_conditions: visual
                .get(MacroKey {
                    platform,
                    macro_id: id,
                })
                .map_err(anyhow::Error::msg)?,
            metadata: selection.metadata,
        });
    }
    let raw = serde_json::to_string_pretty(&Bundle {
        format: FORMAT.into(),
        bundle_version: 1,
        entries,
    })?;
    validate(&raw)?;
    Ok(raw)
}
pub(crate) fn preview(store: &MacroStore, raw: &str) -> Result<Preview> {
    let bundle = validate(raw)?;
    let existing = store
        .bundle_sources()
        .iter()
        .filter_map(|s| serde_json::from_str::<Value>(s).ok())
        .collect::<Vec<_>>();
    let mut entries = Vec::new();
    for entry in bundle.entries {
        let (id, name, version, platform, steps) = profile_info(entry.profile.get())?;
        let mut conflicts = Vec::new();
        if existing.iter().any(|v| v["id"] == id) {
            conflicts.push("An existing macro has the same ID; import creates a fresh copy".into());
        }
        if existing.iter().any(|v| v["name"] == name) {
            conflicts.push(
                "An existing macro has the same name; no existing macro will be replaced".into(),
            );
        }
        entries.push(PreviewEntry {
            entry_id: entry.entry_id,
            macro_id: id,
            name,
            schema_version: version,
            platform,
            step_count: steps.len(),
            condition_count: entry.visual_conditions.rules.len(),
            conflicts,
            inactive: inactive(version),
            metadata: entry.metadata,
        });
    }
    Ok(Preview { digest: format!("{:x}", Sha256::digest(raw.as_bytes())), entries, warnings: vec!["Imported copies use Manual triggers. Window targets require fresh selection; no native activity is restored. Schema v2 remains inactive.".into()] })
}
#[cfg(test)]
fn import(
    store: &MacroStore,
    visual: &VisualStore,
    raw: &str,
    selected: Vec<String>,
    expected_digest: &str,
) -> Result<ImportResult> {
    import_guarded(store, visual, raw, selected, expected_digest, || Ok(()))
}

pub(crate) fn import_guarded<F: FnMut() -> Result<()>>(
    store: &MacroStore,
    visual: &VisualStore,
    raw: &str,
    selected: Vec<String>,
    expected_digest: &str,
    mut guard: F,
) -> Result<ImportResult> {
    let bundle = validate(raw)?;
    guard()?;
    if format!("{:x}", Sha256::digest(raw.as_bytes())) != expected_digest {
        bail!("bundle changed after preview; preview again");
    }
    let chosen = selected.iter().collect::<HashSet<_>>();
    if selected.is_empty()
        || chosen.len() != selected.len()
        || selected
            .iter()
            .any(|id| !bundle.entries.iter().any(|e| &e.entry_id == id))
    {
        bail!("select valid unique bundle entries before importing");
    }
    let mut raws = Vec::new();
    let mut plans = Vec::new();
    let mut imported = Vec::new();
    for entry in bundle
        .entries
        .into_iter()
        .filter(|e| chosen.contains(&e.entry_id))
    {
        let (_, name, version, _, steps) = profile_info(entry.profile.get())?;
        let name = copy_name(&name);
        let new_id = Uuid::new_v4().to_string();
        let step_ids = steps
            .into_iter()
            .map(|(id, _)| (id, Uuid::new_v4().to_string()))
            .collect::<HashMap<_, _>>();
        let mut profile: Value = serde_json::from_str(entry.profile.get())?;
        profile["id"] = new_id.clone().into();
        profile["name"] = name.clone().into();
        profile["trigger"] = serde_json::json!({"kind":"manual"});
        let now = UtcTimestamp::now().to_rfc3339_with_offset();
        profile["createdAt"] = now.clone().into();
        profile["updatedAt"] = now.into();
        if profile["target"]["kind"] == "window" {
            if version == 1 {
                let target = profile["target"].as_object_mut().unwrap();
                for key in [
                    "exePath",
                    "exe_path",
                    "processStartedAt",
                    "process_started_at",
                ] {
                    target.remove(key);
                }
                target.insert("exePath".into(), "".into());
                target.insert("processStartedAt".into(), "".into());
            } else if profile["target"]["platform"] == "macos" {
                profile["target"]["userSessionId"] =
                    format!("bundle-reselect:{}", Uuid::new_v4()).into();
            }
        }
        for step in profile["steps"].as_array_mut().unwrap() {
            step["id"] = step_ids[step["id"].as_str().unwrap()].clone().into();
        }
        let mut plan = entry.visual_conditions;
        plan.key.macro_id = new_id.clone();
        for rule in &mut plan.rules {
            rule.id = Uuid::new_v4().to_string();
            rule.before_step_id = step_ids[&rule.before_step_id].clone();
            for outcome in rule.outcomes_mut() {
                if let Outcome::Jump { step_id } = outcome {
                    *step_id = step_ids[step_id].clone();
                }
            }
        }
        let raw = serde_json::to_string(&profile)?;
        profile_info(&raw)?;
        raws.push(raw);
        plans.push(plan);
        imported.push(ImportedEntry {
            entry_id: entry.entry_id,
            macro_id: new_id,
            name,
            inactive: inactive(version),
            storage_key: None,
            metadata: entry.metadata,
        });
    }
    store.append_bundle(&raws, visual, &plans, &mut guard)?;
    let inactive_entries = store.list_inactive_schema_v2();
    let inactive_v1 = store.list_inactive_schema_v1();
    for entry in &mut imported {
        entry.storage_key = inactive_entries
            .iter()
            .find(|i| i.id == entry.macro_id)
            .map(|i| i.storage_key.clone());
        if entry.storage_key.is_none() {
            entry.storage_key = inactive_v1
                .iter()
                .find(|i| i.id == entry.macro_id)
                .map(|i| i.storage_key.clone());
        }
    }
    Ok(ImportResult { imported, message: "Imported selected entries as new Manual copies with their saved visual guards. Reselect window targets before use; schema v2 copies remain inactive.".into() })
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Journal {
    schema_version: u32,
    macros_before: Option<String>,
    visual_before: Option<String>,
    macros_digest: Option<String>,
    visual_digest: Option<String>,
}
fn journal_digest(raw: &Option<String>) -> Result<Option<String>> {
    raw.as_ref()
        .map(|raw| {
            let bytes = STANDARD
                .decode(raw)
                .context("invalid bundle journal encoding")?;
            if bytes.len() > MAX_STORE_BYTES {
                bail!("bundle journal store exceeds size limit");
            }
            Ok(format!("{:x}", Sha256::digest(&bytes)))
        })
        .transpose()
}
fn validate_journal(journal: &Journal) -> Result<()> {
    if journal.schema_version != 1 {
        bail!("unsupported bundle recovery journal; stores were preserved");
    }
    if journal_digest(&journal.macros_before)? != journal.macros_digest
        || journal_digest(&journal.visual_before)? != journal.visual_digest
    {
        bail!("bundle recovery journal checksum mismatch; stores were preserved");
    }
    Ok(())
}
fn journal_path(path: &Path) -> Result<PathBuf> {
    Ok(path
        .parent()
        .context("bundle store has no parent")?
        .join("bundle-transaction.json"))
}
pub(crate) fn ensure_no_pending_transaction(path: &Path) -> Result<()> {
    if journal_path(path)?.exists() {
        bail!("unfinished bundle transaction blocks changes; restart to recover safely");
    }
    Ok(())
}
fn read_before(path: &Path) -> Result<Option<String>> {
    match fs::File::open(path) {
        Ok(file) => {
            let mut raw = Vec::new();
            file.take(MAX_STORE_BYTES as u64 + 1)
                .read_to_end(&mut raw)?;
            if raw.len() > MAX_STORE_BYTES {
                bail!("store exceeds bounded bundle transaction limit");
            }
            Ok(Some(STANDARD.encode(raw)))
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}
fn restore(path: &Path, raw: &Option<String>) -> Result<()> {
    if let Some(raw) = raw {
        let bytes = STANDARD
            .decode(raw)
            .context("invalid bundle journal encoding")?;
        if bytes.len() > MAX_STORE_BYTES {
            bail!("bundle journal store exceeds size limit");
        }
        storage::atomic_write(path, &bytes)?;
    } else if path.exists() {
        fs::remove_file(path)?;
    }
    storage::sync_parent_directory(path)
}
fn rollback(macros: &Path, visual: &Path, journal: &Journal) -> Result<()> {
    // Validate BOTH old stores before touching either current file.
    validate_journal(journal)?;
    let path = journal_path(macros)?;
    // A directory-sync failure after journal removal must not leave an
    // interrupted rollback without a durable recovery marker.
    if !path.exists() {
        storage::atomic_write(&path, &serde_json::to_vec(journal)?)?;
        storage::sync_parent_directory(&path)?;
    }
    // Remove published macros before restoring old guards. On recovery failure
    // startup fails, and in-process mutations remain blocked by the journal.
    restore(macros, &journal.macros_before)?;
    restore(visual, &journal.visual_before)?;
    fs::remove_file(path)?;
    storage::sync_parent_directory(macros)
}
pub(crate) fn recover(data_dir: &Path) -> Result<()> {
    let macros = data_dir.join("macros.json");
    let visual = data_dir.join("visual-conditions.json");
    let path = journal_path(&macros)?;
    if !path.exists() {
        return Ok(());
    }
    let mut raw = String::new();
    fs::File::open(path)?
        .take((MAX_STORE_BYTES * 4 + 4096) as u64 + 1)
        .read_to_string(&mut raw)?;
    if raw.len() > MAX_STORE_BYTES * 4 + 4096 {
        bail!("bundle recovery journal exceeds size limit");
    }
    schema_v2::reject_duplicate_json_fields(&raw).map_err(anyhow::Error::msg)?;
    let journal: Journal = serde_json::from_str(&raw)
        .context("bundle recovery journal is damaged; stores were preserved")?;
    validate_journal(&journal)?;
    rollback(&macros, &visual, &journal)
}
pub(crate) fn persist_transaction<F: FnMut() -> Result<()>>(
    macros: &Path,
    visual: &Path,
    macro_bytes: &[u8],
    visual_bytes: &[u8],
    mut guard: F,
) -> Result<()> {
    guard()?;
    persist_with_checkpoint(macros, visual, macro_bytes, visual_bytes, |_| guard())
}
fn persist_with_checkpoint<F: FnMut(u8) -> Result<()>>(
    macros: &Path,
    visual: &Path,
    macro_bytes: &[u8],
    visual_bytes: &[u8],
    mut checkpoint: F,
) -> Result<()> {
    ensure_no_pending_transaction(macros)?;
    let macros_before = read_before(macros)?;
    let visual_before = read_before(visual)?;
    let journal = Journal {
        schema_version: 1,
        macros_digest: journal_digest(&macros_before)?,
        visual_digest: journal_digest(&visual_before)?,
        macros_before,
        visual_before,
    };
    let path = journal_path(macros)?;
    storage::atomic_write(&path, &serde_json::to_vec(&journal)?)?;
    storage::sync_parent_directory(&path)?;
    let result: Result<()> = (|| {
        checkpoint(1)?;
        storage::atomic_write(visual, visual_bytes)?;
        storage::sync_parent_directory(visual)?;
        checkpoint(2)?;
        storage::atomic_write(macros, macro_bytes)?;
        storage::sync_parent_directory(macros)?;
        checkpoint(3)?;
        fs::remove_file(&path)?;
        storage::sync_parent_directory(&path)?;
        Ok(())
    })();
    if let Err(error) = result {
        rollback(macros, visual, &journal).with_context(|| {
            format!("bundle import failed ({error:#}); rollback incomplete, restart required")
        })?;
        return Err(error).context("bundle import failed; neither store was changed");
    }
    Ok(())
}
