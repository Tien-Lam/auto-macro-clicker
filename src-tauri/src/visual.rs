//! Versioned companion behavior: existing macro schemas and raw foreign entries
//! are never rewritten by visual-condition edits.
use crate::{
    model::TargetSpec,
    schema_v2::{MacroPlatform, SchemaV2TargetSpec},
};
use base64::{engine::general_purpose::STANDARD, Engine};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;
use std::{
    collections::{BTreeMap, HashSet},
    fs,
    io::Read,
    path::PathBuf,
};

const MAX_PIXELS: usize = 16_000_000;
const MAX_REFERENCE_PIXELS: usize = 262_144;
const MAX_STORE_BYTES: u64 = 64 * 1024 * 1024;
const MATCH_BUDGET: usize = 80_000_000;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Rect {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}
impl Rect {
    pub fn validate(&self) -> Result<usize, String> {
        let pixels = self.width as u64 * self.height as u64;
        if pixels == 0
            || pixels > MAX_PIXELS as u64
            || self.x as i64 + self.width as i64 > i32::MAX as i64
            || self.y as i64 + self.height as i64 > i32::MAX as i64
        {
            return Err(
                "capture rectangle is empty, too large, or outside coordinate limits".into(),
            );
        }
        Ok(pixels as usize)
    }
    pub fn contains(&self, other: &Rect) -> bool {
        other.x >= self.x
            && other.y >= self.y
            && other.x as i64 + other.width as i64 <= self.x as i64 + self.width as i64
            && other.y as i64 + other.height as i64 <= self.y as i64 + self.height as i64
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Reference {
    pub width: u32,
    pub height: u32,
    pub rgba_base64: String,
}
impl Reference {
    pub fn decode(&self) -> Result<Raster, String> {
        let rect = Rect {
            x: 0,
            y: 0,
            width: self.width,
            height: self.height,
        };
        let pixels = rect.validate()?;
        if pixels > MAX_REFERENCE_PIXELS || self.rgba_base64.len() > MAX_REFERENCE_PIXELS * 6 {
            return Err("reference is limited to 262144 pixels".into());
        }
        let rgba = STANDARD
            .decode(&self.rgba_base64)
            .map_err(|_| "invalid reference encoding")?;
        if rgba.len() != pixels * 4 || rgba.chunks_exact(4).any(|p| p[3] != 255) {
            return Err("reference must contain exactly width × height opaque RGBA pixels".into());
        }
        Ok(Raster { rect, rgba })
    }
    pub fn from_raster(raster: Raster) -> Result<Self, String> {
        let reference = Self {
            width: raster.rect.width,
            height: raster.rect.height,
            rgba_base64: STANDARD.encode(raster.rgba),
        };
        reference.decode()?;
        Ok(reference)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub(crate) enum Scope {
    Location { rect: Rect },
    Region { rect: Rect },
    Window {},
    Screen {},
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub(crate) enum Outcome {
    Continue {},
    Stop {},
    Skip {},
    Jump { step_id: String },
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Rule {
    pub id: String,
    pub before_step_id: String,
    pub enabled: bool,
    pub scope: Scope,
    pub reference: Reference,
    pub threshold_percent: u8,
    pub on_match: Outcome,
    pub on_mismatch: Outcome,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct MacroKey {
    pub platform: MacroPlatform,
    pub macro_id: String,
}
impl MacroKey {
    fn storage_key(&self) -> Result<String, String> {
        if self.macro_id.trim().is_empty() || self.macro_id.len() > 128 {
            return Err("invalid visual-condition macro identifier".into());
        }
        Ok(format!("{}:{}", self.platform, self.macro_id))
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Plan {
    pub schema_version: u32,
    pub key: MacroKey,
    pub rules: Vec<Rule>,
}
impl Plan {
    pub fn empty(key: MacroKey) -> Self {
        Self {
            schema_version: 1,
            key,
            rules: vec![],
        }
    }
    pub fn validate(&self) -> Result<(), String> {
        self.key.storage_key()?;
        if self.schema_version != 1 || self.rules.len() > 32 {
            return Err("unsupported visual-condition version or too many conditions".into());
        }
        let mut ids = HashSet::new();
        let mut steps = HashSet::new();
        for rule in &self.rules {
            if rule.id.is_empty()
                || rule.id.len() > 128
                || rule.before_step_id.is_empty()
                || rule.before_step_id.len() > 128
                || !ids.insert(&rule.id)
                || !steps.insert(&rule.before_step_id)
            {
                return Err(
                    "condition IDs and attached step IDs must be nonempty and unique".into(),
                );
            }
            if !(1..=100).contains(&rule.threshold_percent) {
                return Err("similarity must be between 1 and 100 percent".into());
            }
            rule.reference.decode()?;
            match &rule.scope {
                Scope::Location { rect } => {
                    rect.validate()?;
                    if rect.width != rule.reference.width || rect.height != rule.reference.height {
                        return Err("location size must equal reference size".into());
                    }
                }
                Scope::Region { rect } => {
                    rect.validate()?;
                }
                _ => {}
            }
        }
        Ok(())
    }
    pub fn validate_steps(&self, ids: &[&str]) -> Result<(), String> {
        self.validate()?;
        for rule in self.rules.iter().filter(|r| r.enabled) {
            let index = ids.iter().position(|id| *id == rule.before_step_id)
                .ok_or("a visual condition refers to a missing or disabled step; edit its attachment before running")?;
            for outcome in [&rule.on_match, &rule.on_mismatch] {
                if let Outcome::Jump { step_id } = outcome {
                    if !ids.iter().skip(index + 1).any(|id| *id == step_id) {
                        return Err("visual branches must point to a later enabled step".into());
                    }
                }
            }
        }
        Ok(())
    }
}

pub(crate) struct Raster {
    pub rect: Rect,
    pub rgba: Vec<u8>,
}
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct MatchResult {
    pub matched: bool,
    pub similarity_percent: Option<f64>,
    pub x: Option<i32>,
    pub y: Option<i32>,
}
/// Exhaustive translation-only search. Early rejection is an exact lower bound
/// on RGB error. Budget exhaustion is an error, never a negative match.
pub(crate) fn match_reference(
    frame: &Raster,
    reference: &Raster,
    threshold: u8,
    cancelled: &dyn Fn() -> bool,
) -> Result<MatchResult, String> {
    let pixels = frame.rect.validate()?;
    if frame.rgba.len() != pixels * 4 {
        return Err("capture returned invalid pixel data".into());
    }
    let w = reference.rect.width as usize;
    let h = reference.rect.height as usize;
    if w > frame.rect.width as usize || h > frame.rect.height as usize {
        return Err("reference is larger than the search area".into());
    }
    let limit = (100 - threshold as u64) * 255 * 3 * w as u64 * h as u64;
    let mut budget = MATCH_BUDGET;
    for y in 0..=frame.rect.height as usize - h {
        for x in 0..=frame.rect.width as usize - w {
            if cancelled() {
                return Err("visual evaluation cancelled".into());
            }
            let mut error = 0u64;
            let mut opaque = true;
            'candidate: for ry in 0..h {
                for rx in 0..w {
                    if budget == 0 {
                        return Err(
                            "visual search budget exceeded; use a smaller region or reference"
                                .into(),
                        );
                    }
                    budget -= 1;
                    let a = ((y + ry) * frame.rect.width as usize + x + rx) * 4;
                    let b = (ry * w + rx) * 4;
                    if frame.rgba[a + 3] != 255 {
                        opaque = false;
                        break 'candidate;
                    }
                    for channel in 0..3 {
                        error +=
                            frame.rgba[a + channel].abs_diff(reference.rgba[b + channel]) as u64;
                    }
                    if error * 100 > limit {
                        break 'candidate;
                    }
                    if budget.is_multiple_of(4096) && cancelled() {
                        return Err("visual evaluation cancelled".into());
                    }
                }
            }
            if opaque && error * 100 <= limit {
                return Ok(MatchResult {
                    matched: true,
                    similarity_percent: Some(
                        100.0 - error as f64 * 100.0 / (255.0 * 3.0 * w as f64 * h as f64),
                    ),
                    x: Some(frame.rect.x + x as i32),
                    y: Some(frame.rect.y + y as i32),
                });
            }
        }
    }
    Ok(MatchResult {
        matched: false,
        similarity_percent: None,
        x: None,
        y: None,
    })
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "platform", rename_all = "lowercase", deny_unknown_fields)]
pub(crate) enum CaptureTarget {
    Windows { target: TargetSpec },
    Macos { target: SchemaV2TargetSpec },
}

pub(crate) struct VisualExecution {
    pub plan: Plan,
    pub capture: crate::visual_capture::Capture,
}
pub(crate) trait VisualDecider {
    fn has_condition(&self, step_id: &str) -> bool;
    fn validate_steps(&self, ids: &[&str]) -> Result<(), String>;
    fn outcome(
        &self,
        step_id: &str,
        held: bool,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Outcome, String>;
}
impl VisualDecider for VisualExecution {
    fn has_condition(&self, step_id: &str) -> bool {
        self.plan
            .rules
            .iter()
            .any(|r| r.enabled && r.before_step_id == step_id)
    }
    fn validate_steps(&self, ids: &[&str]) -> Result<(), String> {
        self.plan.validate_steps(ids)
    }
    fn outcome(
        &self,
        step_id: &str,
        held: bool,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Outcome, String> {
        VisualExecution::outcome(self, step_id, held, cancelled)
    }
}
impl VisualExecution {
    pub fn outcome(
        &self,
        step_id: &str,
        held: bool,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Outcome, String> {
        let Some(rule) = self
            .plan
            .rules
            .iter()
            .find(|r| r.enabled && r.before_step_id == step_id)
        else {
            return Ok(Outcome::Continue {});
        };
        if held {
            return Err(
                "visual conditions cannot run while a synthetic key or button is held".into(),
            );
        }
        let result = self.capture.evaluate(rule, cancelled)?;
        if cancelled() {
            return Err("visual evaluation cancelled".into());
        }
        Ok(if result.matched {
            rule.on_match.clone()
        } else {
            rule.on_mismatch.clone()
        })
    }
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct StoreFile {
    schema_version: u32,
    #[serde(deserialize_with = "unique_entries")]
    entries: BTreeMap<String, Box<RawValue>>,
}
fn unique_entries<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<BTreeMap<String, Box<RawValue>>, D::Error> {
    struct Visitor;
    impl<'de> serde::de::Visitor<'de> for Visitor {
        type Value = BTreeMap<String, Box<RawValue>>;
        fn expecting(&self, formatter: &mut std::fmt::Formatter) -> std::fmt::Result {
            formatter.write_str("unique visual-condition entries")
        }
        fn visit_map<A: serde::de::MapAccess<'de>>(
            self,
            mut map: A,
        ) -> Result<Self::Value, A::Error> {
            let mut entries = BTreeMap::new();
            while let Some((key, value)) = map.next_entry::<String, Box<RawValue>>()? {
                if entries.insert(key, value).is_some() {
                    return Err(serde::de::Error::custom(
                        "duplicate visual-condition storage key",
                    ));
                }
            }
            Ok(entries)
        }
    }
    deserializer.deserialize_map(Visitor)
}
pub(crate) struct VisualStore {
    path: PathBuf,
    gate: Mutex<()>,
}
impl VisualStore {
    pub fn new(path: PathBuf) -> Self {
        Self {
            path,
            gate: Mutex::new(()),
        }
    }
    fn read(&self) -> Result<StoreFile, String> {
        if !self.path.exists() {
            return Ok(StoreFile {
                schema_version: 1,
                entries: BTreeMap::new(),
            });
        }
        if fs::metadata(&self.path).map_err(|e| e.to_string())?.len() > MAX_STORE_BYTES {
            return Err("visual-condition store exceeds size limit".into());
        }
        let mut bytes = Vec::new();
        fs::File::open(&self.path)
            .map_err(|e| e.to_string())?
            .take(MAX_STORE_BYTES + 1)
            .read_to_end(&mut bytes)
            .map_err(|e| e.to_string())?;
        if bytes.len() as u64 > MAX_STORE_BYTES {
            return Err("visual-condition store exceeds size limit".into());
        }
        let file: StoreFile = serde_json::from_slice(&bytes)
            .map_err(|e| format!("visual-condition store is unsupported or damaged: {e}"))?;
        if file.schema_version != 1 {
            return Err(
                "unsupported visual-condition store version; original file was preserved".into(),
            );
        }
        Ok(file)
    }
    pub fn get(&self, key: MacroKey) -> Result<Plan, String> {
        let _gate = self.gate.lock();
        let storage_key = key.storage_key()?;
        let file = self.read()?;
        let Some(raw) = file.entries.get(&storage_key) else {
            return Ok(Plan::empty(key));
        };
        let plan: Plan = serde_json::from_str(raw.get())
            .map_err(|e| format!("unsupported conditions for this macro: {e}"))?;
        plan.validate()?;
        if plan.key != key {
            return Err("visual-condition key mismatch".into());
        }
        Ok(plan)
    }
    pub fn save(&self, plan: Plan) -> Result<(), String> {
        crate::bundle::ensure_no_pending_transaction(&self.path).map_err(|e| e.to_string())?;
        plan.validate()?;
        let _gate = self.gate.lock();
        let mut file = self.read()?;
        let key = plan.key.storage_key()?;
        // Do not replace an unsupported entry with a current representation.
        if let Some(raw) = file.entries.get(&key) {
            let existing: Plan = serde_json::from_str(raw.get())
                .map_err(|_| "unsupported stored conditions cannot be overwritten")?;
            existing.validate()?;
            if existing.key != plan.key {
                return Err(
                    "stored visual-condition key mismatch; original entry was preserved".into(),
                );
            }
        }
        if plan.rules.is_empty() {
            file.entries.remove(&key);
        } else {
            file.entries.insert(
                key,
                serde_json::value::to_raw_value(&plan).map_err(|e| e.to_string())?,
            );
        }
        let bytes = serde_json::to_vec_pretty(&file).map_err(|e| e.to_string())?;
        if bytes.len() as u64 > MAX_STORE_BYTES {
            return Err("visual-condition store exceeds size limit".into());
        }
        if let Some(parent) = self.path.parent() {
            fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        crate::storage::atomic_write(&self.path, &bytes).map_err(|e| e.to_string())
    }

    /// Remove the conditions of a deleted macro. An entry this version cannot
    /// read is left alone.
    pub fn remove(&self, key: MacroKey) -> Result<(), String> {
        let plan = self.get(key.clone())?;
        if plan.rules.is_empty() {
            return Ok(());
        }
        self.save(Plan::empty(key))
    }

    pub(crate) fn path(&self) -> &std::path::Path {
        &self.path
    }

    /// Stage fresh-key plans while preserving opaque companion entries verbatim.
    pub(crate) fn stage_bundle(&self, plans: &[Plan]) -> Result<Vec<u8>, String> {
        let _gate = self.gate.lock();
        let mut file = self.read()?;
        for plan in plans {
            plan.validate()?;
            let key = plan.key.storage_key()?;
            if file.entries.contains_key(&key) {
                return Err("bundle visual identity collision; retry import".into());
            }
            if !plan.rules.is_empty() {
                file.entries.insert(
                    key,
                    serde_json::value::to_raw_value(plan).map_err(|e| e.to_string())?,
                );
            }
        }
        let bytes = serde_json::to_vec_pretty(&file).map_err(|e| e.to_string())?;
        if bytes.len() as u64 > MAX_STORE_BYTES {
            return Err("visual-condition store exceeds size limit".into());
        }
        Ok(bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn raster(width: u32, pixels: &[[u8; 4]]) -> Raster {
        Raster {
            rect: Rect {
                x: -5,
                y: 10,
                width,
                height: 1,
            },
            rgba: pixels.iter().flatten().copied().collect(),
        }
    }
    #[test]
    fn exact_translation_negative_threshold_and_cancellation() {
        let reference = raster(1, &[[100, 100, 100, 255]]);
        let frame = raster(2, &[[0, 0, 0, 255], [100, 100, 100, 255]]);
        let result = match_reference(&frame, &reference, 100, &|| false).unwrap();
        assert!(result.matched);
        assert_eq!(result.x, Some(-4));
        assert_eq!(result.similarity_percent, Some(100.0));
        let frame = raster(1, &[[90, 90, 90, 255]]);
        assert!(
            !match_reference(&frame, &reference, 97, &|| false)
                .unwrap()
                .matched
        );
        assert!(
            match_reference(&frame, &reference, 96, &|| false)
                .unwrap()
                .matched
        );
        assert!(match_reference(&frame, &reference, 96, &|| true).is_err());
        assert!(
            !match_reference(&raster(1, &[[100, 100, 100, 0]]), &reference, 1, &|| false)
                .unwrap()
                .matched
        );
    }
    #[test]
    fn strict_reference_and_forward_only_branches() {
        let reference = Reference::from_raster(raster(1, &[[100, 100, 100, 255]])).unwrap();
        let mut plan = Plan::empty(MacroKey {
            platform: MacroPlatform::Macos,
            macro_id: "macro".into(),
        });
        plan.rules.push(Rule {
            id: "rule".into(),
            before_step_id: "a".into(),
            enabled: true,
            scope: Scope::Screen {},
            reference,
            threshold_percent: 95,
            on_match: Outcome::Continue {},
            on_mismatch: Outcome::Jump {
                step_id: "b".into(),
            },
        });
        plan.validate_steps(&["a", "b"]).unwrap();
        assert!(plan.validate_steps(&["b", "a"]).is_err());
        assert!(plan.validate_steps(&["b"]).is_err());
        plan.schema_version = 2;
        assert!(plan.validate().is_err());
        assert!(serde_json::from_str::<Outcome>(r#"{"kind":"continue","future":true}"#).is_err());
        assert!(serde_json::from_str::<Scope>(r#"{"kind":"screen","future":true}"#).is_err());
    }
    #[test]
    fn preserves_other_unknown_entries_and_refuses_overwrite() {
        let path = std::env::temp_dir().join(format!("visual-{}.json", uuid::Uuid::new_v4()));
        let store = VisualStore::new(path.clone());
        let raw =
            r#"{"schemaVersion":1,"entries":{"macos:future":{"schemaVersion":99,"future":true}}}"#;
        fs::write(&path, raw).unwrap();
        let key = MacroKey {
            platform: MacroPlatform::Macos,
            macro_id: "current".into(),
        };
        store.save(Plan::empty(key.clone())).unwrap();
        assert!(fs::read_to_string(&path)
            .unwrap()
            .contains("\"schemaVersion\":99"));
        let key = MacroKey {
            macro_id: "future".into(),
            ..key
        };
        assert!(store.get(key.clone()).is_err());
        assert!(store.save(Plan::empty(key.clone())).is_err());
        assert!(store.remove(key).is_err());
        assert!(fs::read_to_string(&path).unwrap().contains("macos:future"));
        fs::remove_file(path).unwrap();
    }
    #[test]
    fn removes_only_the_deleted_macros_conditions() {
        let path = std::env::temp_dir().join(format!("visual-{}.json", uuid::Uuid::new_v4()));
        let store = VisualStore::new(path.clone());
        let key = |id: &str| MacroKey {
            platform: MacroPlatform::Windows,
            macro_id: id.into(),
        };
        for id in ["deleted", "kept"] {
            let mut plan = Plan::empty(key(id));
            plan.rules.push(Rule {
                id: "rule".into(),
                before_step_id: "a".into(),
                enabled: true,
                scope: Scope::Screen {},
                reference: Reference::from_raster(raster(1, &[[1, 2, 3, 255]])).unwrap(),
                threshold_percent: 95,
                on_match: Outcome::Continue {},
                on_mismatch: Outcome::Stop {},
            });
            store.save(plan).unwrap();
        }
        store.remove(key("deleted")).unwrap();
        store.remove(key("never-had-conditions")).unwrap();
        assert!(store.get(key("deleted")).unwrap().rules.is_empty());
        assert_eq!(store.get(key("kept")).unwrap().rules.len(), 1);
        fs::remove_file(path).unwrap();
    }
}
