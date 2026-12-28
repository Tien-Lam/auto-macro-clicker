//! Versioned companion behavior: existing macro schemas and raw foreign entries
//! are never rewritten by visual-condition edits.
use crate::{
    condition_action::{Decision, MatchPosition, Wait},
    detectors::{image::ImageDetector, Detection, Detector},
    model::{InputStep, PlaybackConfig, TargetSpec},
    schema_v2::{MacroPlatform, SchemaV2TargetSpec},
    variables::Variables,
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
pub(crate) const MAX_REFERENCE_PIXELS: usize = 262_144;
const MAX_STORE_BYTES: u64 = 64 * 1024 * 1024;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Rect {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}
impl Rect {
    /// For an area whose pixels are captured or searched.
    pub fn validate(&self) -> Result<usize, String> {
        self.validate_bounds()?;
        let pixels = self.width as u64 * self.height as u64;
        if pixels > MAX_PIXELS as u64 {
            return Err("capture rectangle is limited to 16000000 pixels".into());
        }
        Ok(pixels as usize)
    }
    /// For a desktop or display that only has to contain the captured area.
    /// Several large displays together can exceed the capture limit.
    pub fn validate_bounds(&self) -> Result<(), String> {
        if self.width == 0
            || self.height == 0
            || self.x as i64 + self.width as i64 > i32::MAX as i64
            || self.y as i64 + self.height as i64 > i32::MAX as i64
        {
            return Err("capture rectangle is empty or outside coordinate limits".into());
        }
        Ok(())
    }
    pub fn contains(&self, other: &Rect) -> bool {
        other.x >= self.x
            && other.y >= self.y
            && other.x as i64 + other.width as i64 <= self.x as i64 + self.width as i64
            && other.y as i64 + other.height as i64 <= self.y as i64 + self.height as i64
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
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
impl Scope {
    pub fn validate(&self) -> Result<(), String> {
        match self {
            Self::Location { rect } | Self::Region { rect } => rect.validate().map(|_| ()),
            Self::Window {} | Self::Screen {} => Ok(()),
        }
    }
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
    /// Skip a button press together with the rest of its click. On any other
    /// step this is the same as `Skip`.
    SkipClick {},
    Jump {
        step_id: String,
    },
    /// Go on after the innermost loop around the attached step.
    ExitLoop {},
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Rule {
    pub id: String,
    pub before_step_id: String,
    pub enabled: bool,
    pub detector: Detector,
    pub on_match: Outcome,
    pub on_mismatch: Outcome,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub wait: Option<Wait>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub match_position: Option<MatchPosition>,
    /// The variable that keeps what the check read.
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub store_as: Option<String>,
}
impl Rule {
    fn fits_version_1(&self) -> bool {
        matches!(self.detector, Detector::Image(_))
            && self.wait.is_none()
            && self.match_position.is_none()
            && self.store_as.is_none()
            && !self.has_version_2_outcome()
    }
    /// Whether the answer is about the screen or took time to reach, so that a
    /// pause can make it wrong.
    pub fn goes_stale(&self) -> bool {
        self.detector.scope().is_some() || self.wait.is_some()
    }
    fn has_version_2_outcome(&self) -> bool {
        self.outcomes()
            .any(|o| matches!(o, Outcome::ExitLoop {} | Outcome::SkipClick {}))
    }
    /// Loops, variables and skipping a whole click exist only in macros that
    /// this app plays on Windows.
    pub fn needs_windows_playback(&self) -> bool {
        matches!(self.detector, Detector::Variable(_))
            || self.store_as.is_some()
            || self.has_version_2_outcome()
    }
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
#[serde(try_from = "StoredPlan", into = "StoredPlan")]
pub(crate) struct Plan {
    pub key: MacroKey,
    pub rules: Vec<Rule>,
}

/// The saved and exported form. Version 1 is what 1.1.0 reads: every rule is an
/// image rule with its fields beside `id`. Version 2 puts the fields of each
/// kind under `detector`, and can hold `wait`, `matchPosition`, `storeAs` and the
/// `exitLoop` and `skipClick` outcomes. A plan is written as version 1 whenever that can hold it.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct StoredPlan {
    schema_version: u32,
    key: MacroKey,
    rules: Vec<StoredRule>,
}
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct StoredRule {
    id: String,
    before_step_id: String,
    enabled: bool,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    detector: Option<Detector>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    scope: Option<Scope>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    reference: Option<Reference>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    threshold_percent: Option<u8>,
    on_match: Outcome,
    on_mismatch: Outcome,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    wait: Option<Wait>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    match_position: Option<MatchPosition>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    store_as: Option<String>,
}
/// A field may be left out, but an explicit null is refused.
pub(crate) fn present<'de, D: serde::Deserializer<'de>, T: Deserialize<'de>>(
    deserializer: D,
) -> Result<Option<T>, D::Error> {
    T::deserialize(deserializer).map(Some)
}
impl TryFrom<StoredPlan> for Plan {
    type Error = String;
    fn try_from(stored: StoredPlan) -> Result<Self, String> {
        let rules = stored
            .rules
            .into_iter()
            .map(|rule| {
                let detector = match (
                    stored.schema_version,
                    rule.detector,
                    rule.scope,
                    rule.reference,
                    rule.threshold_percent,
                ) {
                    (1, None, Some(scope), Some(reference), Some(threshold_percent)) => {
                        Detector::Image(ImageDetector {
                            scope,
                            reference,
                            threshold_percent,
                        })
                    }
                    (2, Some(detector), None, None, None) => detector,
                    _ => return Err("condition fields do not match their version".to_string()),
                };
                let rule = Rule {
                    id: rule.id,
                    before_step_id: rule.before_step_id,
                    enabled: rule.enabled,
                    detector,
                    on_match: rule.on_match,
                    on_mismatch: rule.on_mismatch,
                    wait: rule.wait,
                    match_position: rule.match_position,
                    store_as: rule.store_as,
                };
                if stored.schema_version == 1 && !rule.fits_version_1() {
                    return Err("condition fields do not match their version".to_string());
                }
                Ok(rule)
            })
            .collect::<Result<_, _>>()?;
        if !(1..=2).contains(&stored.schema_version) {
            return Err("unsupported visual-condition version".into());
        }
        Ok(Self {
            key: stored.key,
            rules,
        })
    }
}
impl From<Plan> for StoredPlan {
    fn from(plan: Plan) -> Self {
        let version_1 = plan.rules.iter().all(Rule::fits_version_1);
        let rules = plan.rules.into_iter().map(|rule| {
            let (detector, image) = match rule.detector {
                Detector::Image(image) if version_1 => (None, Some(image)),
                detector => (Some(detector), None),
            };
            let (scope, reference, threshold_percent) = match image {
                Some(image) => (
                    Some(image.scope),
                    Some(image.reference),
                    Some(image.threshold_percent),
                ),
                None => (None, None, None),
            };
            StoredRule {
                id: rule.id,
                before_step_id: rule.before_step_id,
                enabled: rule.enabled,
                detector,
                scope,
                reference,
                threshold_percent,
                on_match: rule.on_match,
                on_mismatch: rule.on_mismatch,
                wait: rule.wait,
                match_position: rule.match_position,
                store_as: rule.store_as,
            }
        });
        Self {
            schema_version: if version_1 { 1 } else { 2 },
            key: plan.key,
            rules: rules.collect(),
        }
    }
}
impl Plan {
    pub fn empty(key: MacroKey) -> Self {
        Self { key, rules: vec![] }
    }
    pub fn validate(&self) -> Result<(), String> {
        self.key.storage_key()?;
        if self.rules.len() > 32 {
            return Err("too many conditions".into());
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
            rule.detector.validate()?;
            if rule.detector.windows_only() && self.key.platform != MacroPlatform::Windows {
                return Err("conditions that read text need Windows".into());
            }
            rule.validate_action()?;
            if rule.match_position.is_some() && self.key.platform != MacroPlatform::Windows {
                return Err("using the matched place is available on Windows only".into());
            }
            if rule.needs_windows_playback() && self.key.platform != MacroPlatform::Windows {
                return Err(
                    "loops, variables and skipping a whole click are available on Windows only"
                        .into(),
                );
            }
        }
        Ok(())
    }
    /// Only an action that starts at its pointer position can move to a match.
    /// Without this, the setting would be ignored on a key press.
    pub fn validate_match_positions(&self, steps: &[InputStep]) -> Result<(), String> {
        for rule in self
            .rules
            .iter()
            .filter(|r| r.enabled && r.match_position.is_some())
        {
            let attached = steps.iter().find(|step| step.id() == rule.before_step_id);
            if attached.is_some_and(|step| !step.can_move_to_match()) {
                return Err(
                    "only a pointer move, button press, click or wheel action can use the matched place"
                        .into(),
                );
            }
        }
        Ok(())
    }
    /// Checks branches against loops, and that every compared variable gets a
    /// value somewhere. Only enabled conditions and steps count.
    pub fn validate_flow(&self, steps: &[InputStep]) -> Result<(), String> {
        let loops = crate::loops::enabled(steps)?;
        let enabled: Vec<_> = steps.iter().filter(|step| step.is_enabled()).collect();
        let position = |id: &str| enabled.iter().position(|step| step.id() == id);
        let rules = || self.rules.iter().filter(|rule| rule.enabled);
        for rule in rules() {
            let from = position(&rule.before_step_id)
                .ok_or("a condition refers to a missing or disabled step")?;
            for outcome in rule.outcomes() {
                match outcome {
                    Outcome::ExitLoop {} if !loops.iter().any(|item| item.contains(from)) => {
                        return Err("only a condition inside a loop can leave the loop".into());
                    }
                    Outcome::Jump { step_id } => {
                        let to = position(step_id)
                            .ok_or("a branch refers to a missing or disabled step")?;
                        if loops
                            .iter()
                            .any(|item| item.contains(to) && !item.contains(from))
                        {
                            return Err("a branch cannot lead into a loop from outside; use the loop start as the destination".into());
                        }
                    }
                    _ => {}
                }
            }
            if let Detector::Variable(detector) = &rule.detector {
                let stored = rules().any(|other| other.store_as.as_ref() == Some(&detector.name));
                let set = enabled.iter().any(
                    |step| matches!(step, InputStep::SetVariable { name, .. } if *name == detector.name),
                );
                if !stored && !set {
                    return Err(format!(
                        "a condition compares the variable '{}', but nothing sets it",
                        detector.name
                    ));
                }
            }
        }
        Ok(())
    }
    /// Clicking at the current pointer position would silently ignore the match.
    pub fn validate_playback(&self, playback: &PlaybackConfig) -> Result<(), String> {
        if playback.use_current_position
            && self
                .rules
                .iter()
                .any(|r| r.enabled && r.match_position.is_some())
        {
            return Err(
                "clicking at the current pointer position cannot be combined with a condition that uses the matched place; turn one of them off"
                    .into(),
            );
        }
        Ok(())
    }
    pub fn validate_steps(&self, ids: &[&str]) -> Result<(), String> {
        self.validate()?;
        for rule in self.rules.iter().filter(|r| r.enabled) {
            let index = ids.iter().position(|id| *id == rule.before_step_id)
                .ok_or("a visual condition refers to a missing or disabled step; edit its attachment before running")?;
            for outcome in rule.outcomes() {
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

#[derive(Clone)]
pub(crate) struct Raster {
    pub rect: Rect,
    pub rgba: Vec<u8>,
}
#[derive(Debug)]
pub(crate) struct MatchResult {
    pub matched: bool,
    pub similarity_percent: Option<f64>,
    pub x: Option<i32>,
    pub y: Option<i32>,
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
    ) -> Result<Decision, String>;
}
impl VisualDecider for VisualExecution {
    fn has_condition(&self, step_id: &str) -> bool {
        self.plan.rule_before(step_id).is_some()
    }
    fn validate_steps(&self, ids: &[&str]) -> Result<(), String> {
        self.plan.validate_steps(ids)
    }
    fn outcome(
        &self,
        step_id: &str,
        held: bool,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Decision, String> {
        // Variables are for Windows macros, and validation refuses them here.
        VisualExecution::outcome(self, step_id, held, &mut Variables::default(), cancelled)
    }
}
impl VisualExecution {
    pub fn outcome(
        &self,
        step_id: &str,
        held: bool,
        variables: &mut Variables,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Decision, String> {
        let evaluate = |detector: &Detector, variables: &Variables| {
            self.capture.evaluate(detector, variables, cancelled)
        };
        let decision = self
            .plan
            .decide(step_id, held, variables, &evaluate, cancelled)?;
        if let Some(position) = decision.position {
            crate::visual_capture::ensure_on_display(position)?;
        }
        Ok(decision)
    }
}
impl Plan {
    pub fn rule_before(&self, step_id: &str) -> Option<&Rule> {
        self.rules
            .iter()
            .find(|rule| rule.enabled && rule.before_step_id == step_id)
    }
    /// Checks the condition before a step, and keeps what it read.
    pub fn decide(
        &self,
        step_id: &str,
        held: bool,
        variables: &mut Variables,
        evaluate: &dyn Fn(&Detector, &Variables) -> Result<Detection, String>,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Decision, String> {
        let Some(rule) = self.rule_before(step_id) else {
            return Ok(Outcome::Continue {}.into());
        };
        if held {
            return Err(
                "visual conditions cannot run while a synthetic key or button is held".into(),
            );
        }
        let decision = rule.decide(&|| evaluate(&rule.detector, variables), cancelled)?;
        if let Some((name, kind)) = rule.store_as.as_ref().zip(rule.detector.reading_kind()) {
            variables.store_reading(name, kind, decision.reading.as_deref())?;
        }
        Ok(decision)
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
            detector: Detector::Image(ImageDetector {
                scope: Scope::Screen {},
                reference,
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
        plan.validate_steps(&["a", "b"]).unwrap();
        assert!(plan.validate_steps(&["b", "a"]).is_err());
        assert!(plan.validate_steps(&["b"]).is_err());
        assert!(serde_json::from_str::<Outcome>(r#"{"kind":"continue","future":true}"#).is_err());
        assert!(serde_json::from_str::<Scope>(r#"{"kind":"screen","future":true}"#).is_err());
    }
    // The exact text 1.1.0 writes for one condition.
    const VERSION_1: &str = r#"{"schemaVersion":1,"key":{"platform":"windows","macroId":"m"},"rules":[{"id":"r","beforeStepId":"a","enabled":true,"scope":{"kind":"location","rect":{"x":-5,"y":10,"width":1,"height":1}},"reference":{"width":1,"height":1,"rgbaBase64":"AQID/w=="},"thresholdPercent":95,"onMatch":{"kind":"continue"},"onMismatch":{"kind":"jump","stepId":"b"}}]}"#;
    const CHANCE_RULE: &str = r#"{"id":"c","beforeStepId":"b","enabled":true,"detector":{"kind":"chance","percent":30},"onMatch":{"kind":"continue"},"onMismatch":{"kind":"skip"}}"#;
    fn chance_plan() -> String {
        format!(
            r#"{{"schemaVersion":2,"key":{{"platform":"windows","macroId":"m"}},"rules":[{CHANCE_RULE}]}}"#
        )
    }
    #[test]
    fn plans_from_1_1_0_are_written_back_unchanged() {
        let plan: Plan = serde_json::from_str(VERSION_1).unwrap();
        plan.validate_steps(&["a", "b"]).unwrap();
        assert_eq!(serde_json::to_string(&plan).unwrap(), VERSION_1);
        let empty = serde_json::to_value(Plan::empty(plan.key)).unwrap();
        assert_eq!(empty["schemaVersion"], 1);
    }
    #[test]
    fn a_new_kind_is_written_as_version_2_for_every_rule() {
        let mut plan: Plan = serde_json::from_str(&chance_plan()).unwrap();
        assert_eq!(serde_json::to_string(&plan).unwrap(), chance_plan());
        let image: Plan = serde_json::from_str(VERSION_1).unwrap();
        plan.rules.extend(image.rules);
        let stored = serde_json::to_value(&plan).unwrap();
        assert_eq!(stored["schemaVersion"], 2);
        assert_eq!(stored["rules"][1]["detector"]["kind"], "image");
        assert!(stored["rules"][1].get("scope").is_none());
        serde_json::from_value::<Plan>(stored)
            .unwrap()
            .validate_steps(&["a", "b"])
            .unwrap();
        // Without the new kind, the plan is 1.1.0's again.
        plan.rules.remove(0);
        assert_eq!(serde_json::to_string(&plan).unwrap(), VERSION_1);
    }
    #[test]
    fn refuses_mixed_versions_and_unknown_kinds_or_fields() {
        let refused = |text: String| serde_json::from_str::<Plan>(&text).is_err();
        assert!(refused(
            VERSION_1.replace(r#""schemaVersion":1"#, r#""schemaVersion":2"#)
        ));
        assert!(refused(
            VERSION_1.replace(r#""schemaVersion":1"#, r#""schemaVersion":3"#)
        ));
        assert!(refused(VERSION_1.replace(
            r#""enabled":true"#,
            r#""enabled":true,"detector":null"#
        )));
        assert!(refused(VERSION_1.replace(
            r#""enabled":true"#,
            r#""enabled":true,"enabled":true"#
        )));
        assert!(refused(
            chance_plan().replace(r#""schemaVersion":2"#, r#""schemaVersion":1"#)
        ));
        assert!(refused(
            chance_plan().replace(r#""schemaVersion":2"#, r#""schemaVersion":3"#)
        ));
        assert!(refused(
            chance_plan().replace(r#""kind":"chance""#, r#""kind":"future""#)
        ));
        assert!(refused(
            chance_plan().replace(r#""percent":30"#, r#""percent":30,"future":1"#)
        ));
        assert!(refused(
            chance_plan().replace(r#""percent":30"#, r#""percent":30,"percent":40"#)
        ));
        let empty_future =
            r#"{"schemaVersion":3,"key":{"platform":"windows","macroId":"m"},"rules":[]}"#;
        assert!(refused(empty_future.into()));
    }
    #[test]
    fn color_and_bar_rules_keep_their_exact_form_and_refuse_anything_else() {
        let with =
            |detector: &str| chance_plan().replace(r#"{"kind":"chance","percent":30}"#, detector);
        let accepted = |text: &str| {
            serde_json::from_str::<Plan>(text).is_ok_and(|plan| plan.validate().is_ok())
        };
        const AREA: &str = r#""rect":{"x":-5,"y":10,"width":90,"height":4}"#;
        let pixel = format!(
            r##"{{"kind":"pixel","scope":{{"kind":"region",{AREA}}},"color":"#c80000","tolerance":10}}"##
        );
        let bar = format!(
            r##"{{"kind":"bar","scope":{{"kind":"region",{AREA}}},"direction":"right","color":"#c80000","tolerance":10,"comparison":"atLeast","percent":50}}"##
        );
        let two_colors = bar.replace(r#""tolerance""#, r##""emptyColor":"#282828","tolerance""##);
        for detector in [&pixel, &bar, &two_colors] {
            let text = with(detector);
            assert!(accepted(&text), "{text}");
            let plan: Plan = serde_json::from_str(&text).unwrap();
            assert_eq!(serde_json::to_string(&plan).unwrap(), text);
            for (from, to) in [
                (r#""tolerance":10"#, r#""tolerance":256"#),
                (r#""tolerance":10"#, r#""tolerance":10,"future":1"#),
                (r##""#c80000""##, r##""#C80000""##),
                (r#""region""#, r#""location""#),
            ] {
                assert!(!accepted(&with(&detector.replace(from, to))), "{to}");
            }
        }
        for (from, to) in [
            (r#""right""#, r#""sideways""#),
            (r#""atLeast""#, r#""equals""#),
            (r#""percent":50"#, r#""percent":101"#),
            (r#""tolerance""#, r#""emptyColor":null,"tolerance""#),
        ] {
            assert!(!accepted(&with(&bar.replace(from, to))), "{to}");
        }
    }
    #[test]
    fn text_and_number_rules_keep_their_exact_form_and_refuse_anything_else() {
        let with =
            |detector: &str| chance_plan().replace(r#"{"kind":"chance","percent":30}"#, detector);
        let accepted = |text: &str| {
            serde_json::from_str::<Plan>(text).is_ok_and(|plan| plan.validate().is_ok())
        };
        const TEXT: &str =
            r#"{"kind":"text","scope":{"kind":"window"},"text":"Bag full","wholeWords":true}"#;
        const NUMBER: &str = r#"{"kind":"number","scope":{"kind":"region","rect":{"x":-5,"y":10,"width":90,"height":20}},"decimalMark":"point","comparison":"atLeast","value":-12.5}"#;
        let second = NUMBER.replace(r#""decimalMark""#, r#""position":2,"decimalMark""#);
        for detector in [TEXT, NUMBER, &second] {
            let text = with(detector);
            assert!(accepted(&text), "{text}");
            let plan: Plan = serde_json::from_str(&text).unwrap();
            assert_eq!(serde_json::to_string(&plan).unwrap(), text);
            assert!(!accepted(&text.replace(r#""windows""#, r#""macos""#)));
            // A variable can keep what was read, and a mouse action can use the place.
            let mut plan = plan;
            plan.rules[0].store_as = Some("seen".into());
            plan.rules[0].match_position =
                serde_json::from_str(r#"{"offsetX":0,"offsetY":0}"#).unwrap();
            plan.validate().unwrap();
        }
        for (detector, from, to) in [
            (TEXT, r#""Bag full""#, r#"" ""#),
            (TEXT, r#""wholeWords":true"#, r#""wholeWords":null"#),
            (
                TEXT,
                r#""wholeWords":true"#,
                r#""wholeWords":true,"future":1"#,
            ),
            (NUMBER, r#""region""#, r#""location""#),
            (NUMBER, r#""atLeast""#, r#""near""#),
            (NUMBER, r#""point""#, r#""either""#),
            (NUMBER, "-12.5", r#""-12.5""#),
            (NUMBER, "-12.5", "2e15"),
            (NUMBER, "-12.5", r#"1,"future":1"#),
            (&second, r#""position":2"#, r#""position":0"#),
            (&second, r#""position":2"#, r#""position":100"#),
            (&second, r#""position":2"#, r#""position":null"#),
        ] {
            assert!(!accepted(&with(&detector.replace(from, to))), "{to}");
        }
    }
    #[test]
    fn waiting_and_the_matched_place_are_written_as_version_2() {
        let mut plan: Plan = serde_json::from_str(VERSION_1).unwrap();
        let place = r#"{"offsetX":3,"offsetY":-4}"#;
        plan.rules[0].match_position = serde_json::from_str(place).unwrap();
        let stored = serde_json::to_string(&plan).unwrap();
        assert!(stored.starts_with(r#"{"schemaVersion":2,"#));
        assert!(stored.contains(&format!(r#""matchPosition":{place}"#)));
        assert!(!stored.contains("wait"));
        plan.rules[0].match_position = None;
        let wait = r#"{"until":"match","timeoutMs":1000,"intervalMs":250,"onTimeout":{"kind":"jump","stepId":"b"}}"#;
        plan.rules[0].wait = serde_json::from_str(wait).unwrap();
        plan.rules[0].on_mismatch = Outcome::Stop {};
        let stored = serde_json::to_string(&plan).unwrap();
        assert!(stored.contains(&format!(r#""wait":{wait}"#)));
        let read: Plan = serde_json::from_str(&stored).unwrap();
        assert_eq!(serde_json::to_string(&read).unwrap(), stored);
        // The time-out branch must go forward too.
        read.validate_steps(&["a", "b"]).unwrap();
        assert!(read.validate_steps(&["b", "a"]).is_err());
        // Version 1 never had these fields.
        let field = format!(r#""enabled":true,"wait":{wait}"#);
        assert!(
            serde_json::from_str::<Plan>(&VERSION_1.replace(r#""enabled":true"#, &field)).is_err()
        );
    }
    #[test]
    fn only_a_windows_pointer_action_can_use_the_matched_place() {
        let mut plan: Plan = serde_json::from_str(VERSION_1).unwrap();
        plan.rules[0].match_position =
            serde_json::from_str(r#"{"offsetX":0,"offsetY":0}"#).unwrap();
        plan.validate().unwrap();
        let step = |json: &str| {
            let json = format!(r#"{{"id":"a","enabled":true,"delayMs":0,{json}}}"#);
            [serde_json::from_str::<InputStep>(&json).unwrap()]
        };
        for (json, allowed) in [
            (r#""type":"mouseMove","x":1,"y":2"#, true),
            (r#""type":"mouseDown","button":"left","x":1,"y":2"#, true),
            (
                r#""type":"click","button":"left","clicks":2,"x":1,"y":2"#,
                true,
            ),
            (r#""type":"typeText","text":"a""#, false),
            (r#""type":"wheel","delta":120,"x":1,"y":2"#, true),
            (r#""type":"mouseUp","button":"left","x":1,"y":2"#, false),
            (r#""type":"wait","durationMs":5"#, false),
        ] {
            let result = plan.validate_match_positions(&step(json));
            assert_eq!(result.is_ok(), allowed, "{json}");
        }
        let mut playback = PlaybackConfig::default();
        plan.validate_playback(&playback).unwrap();
        playback.use_current_position = true;
        assert!(plan.validate_playback(&playback).is_err());
        plan.rules[0].enabled = false;
        plan.validate_playback(&playback).unwrap();
        plan.rules[0].enabled = true;
        plan.key.platform = MacroPlatform::Macos;
        assert!(plan.validate().unwrap_err().contains("Windows only"));
    }
    #[test]
    fn loop_and_variable_rules_need_version_2_and_windows() {
        let compare = r#"{"kind":"variable","name":"n","comparison":"below","value":3}"#;
        let text = chance_plan()
            .replace(r#"{"kind":"chance","percent":30}"#, compare)
            .replace("skip", "exitLoop");
        let plan: Plan = serde_json::from_str(&text).unwrap();
        plan.validate().unwrap();
        assert_eq!(serde_json::to_string(&plan).unwrap(), text);
        for (from, to) in [
            (r#""value":3"#, r#""value":3,"future":1"#),
            (r#""value":3"#, r#""value":"3""#),
            ("below", "roughly"),
            (r#""name":"n""#, r#""name":" ""#),
            ("windows", "macos"),
            // Nothing is read that a variable could keep.
            (r#""enabled":true"#, r#""enabled":true,"storeAs":"n""#),
        ] {
            let accepted = serde_json::from_str::<Plan>(&text.replace(from, to))
                .is_ok_and(|plan| plan.validate().is_ok());
            assert!(!accepted, "{to}");
        }
        // A picture rule with a newer outcome is not a 1.1.0 rule.
        for (outcome, json) in [
            (Outcome::ExitLoop {}, r#"{"kind":"exitLoop"}"#),
            (Outcome::SkipClick {}, r#"{"kind":"skipClick"}"#),
        ] {
            let mut plan: Plan = serde_json::from_str(VERSION_1).unwrap();
            plan.rules[0].on_mismatch = outcome;
            plan.validate().unwrap();
            let stored = serde_json::to_string(&plan).unwrap();
            assert!(stored.starts_with(r#"{"schemaVersion":2,"#));
            assert!(stored.contains(json));
            let old = VERSION_1.replace(r#"{"kind":"jump","stepId":"b"}"#, json);
            assert!(serde_json::from_str::<Plan>(&old).is_err());
            plan.key.platform = MacroPlatform::Macos;
            assert!(plan.validate().unwrap_err().contains("Windows only"));
        }
    }
    #[test]
    fn a_reading_can_be_kept_in_a_variable() {
        let color = r##"{"kind":"pixel","scope":{"kind":"location","rect":{"x":1,"y":2,"width":1,"height":1}},"color":"#c80000","tolerance":1}"##;
        let text = chance_plan()
            .replace(r#"{"kind":"chance","percent":30}"#, color)
            .replace(r#""kind":"skip"}}"#, r#""kind":"skip"},"storeAs":"seen"}"#);
        let plan: Plan = serde_json::from_str(&text).unwrap();
        plan.validate().unwrap();
        assert_eq!(serde_json::to_string(&plan).unwrap(), text);
        assert!(serde_json::from_str::<Plan>(
            &text.replace(r#""storeAs":"seen""#, r#""storeAs":null"#)
        )
        .is_err());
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
                detector: Detector::Image(ImageDetector {
                    scope: Scope::Screen {},
                    reference: Reference::from_raster(raster(1, &[[1, 2, 3, 255]])).unwrap(),
                    threshold_percent: 95,
                }),
                on_match: Outcome::Continue {},
                on_mismatch: Outcome::Stop {},
                wait: None,
                match_position: None,
                store_as: None,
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
