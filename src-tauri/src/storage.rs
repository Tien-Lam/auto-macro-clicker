use std::{
    collections::HashMap,
    fs,
    fs::OpenOptions,
    io::Write,
    path::{Path, PathBuf},
    sync::Arc,
};

use anyhow::{bail, Context, Result};
use parking_lot::RwLock;
use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;
use sha2::{Digest, Sha256};

use crate::model::{MacroProfile, CURRENT_MACRO_SCHEMA_VERSION, UNVERSIONED_LEGACY_SCHEMA_VERSION};
use crate::schema_v2::{
    validate_schema_v2_import, MacroPlatform, SchemaV2ImportSummary, SchemaV2MacroProfile,
};
use crate::timestamp::UtcTimestamp;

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

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SchemaV2UpgradeStatus {
    pub backup_available: bool,
    pub store_uses_v2: bool,
    pub backup_path: String,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SchemaV2RestoreResult {
    pub restored_profiles: usize,
    pub message: String,
    pub trigger_warning: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InactiveSchemaV2MacroSummary {
    pub storage_key: String,
    pub schema_version: u32,
    pub platform: MacroPlatform,
    pub id: String,
    pub name: String,
    pub reason: String,
}
pub type InactiveSchemaV1MacroSummary = InactiveSchemaV2MacroSummary;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedMacosMacro {
    pub summary: InactiveSchemaV2MacroSummary,
    pub profile: SchemaV2MacroProfile,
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
            parse_macro_file_contents(&raw, host_platform)
                .with_context(|| format!("failed to parse {}", path.display()))?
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
        crate::bundle::ensure_no_pending_transaction(&self.path)?;
        validate_profile_for_host(&macro_profile, self.host_platform)?;
        macro_profile.normalize_timing();

        let mut entries = self.entries.write();
        let mut next_entries = entries.clone();
        let now = UtcTimestamp::now();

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
        crate::bundle::ensure_no_pending_transaction(&self.path)?;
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

    /// Return display-only metadata for complete schema-v2 profiles. Arbitrary
    /// future or malformed raw entries remain export-only and are not exposed
    /// as profiles to the renderer.
    pub fn list_inactive_schema_v2(&self) -> Vec<InactiveSchemaV2MacroSummary> {
        let entries = self.entries.read();
        let mut digest_occurrences = HashMap::<String, usize>::new();
        entries
            .iter()
            .filter_map(|entry| {
                let StoredMacroEntry::Unsupported(raw) = entry else {
                    return None;
                };
                let summary = validate_schema_v2_import(raw.get()).ok()?;
                let digest = inactive_storage_digest(raw.get());
                let occurrence = digest_occurrences.entry(digest.clone()).or_default();
                let storage_key = inactive_storage_key(*occurrence, &digest);
                *occurrence += 1;
                let reason = match self.host_platform {
                    Some(host) if host != summary.platform => format!(
                        "Created for {}; inactive on this {} host",
                        summary.platform, host
                    ),
                    Some(_) => "Schema v2 playback and editing are not enabled yet".into(),
                    None => "Schema v2 playback and editing are not enabled on this host".into(),
                };
                Some(InactiveSchemaV2MacroSummary {
                    storage_key,
                    schema_version: 2,
                    platform: summary.platform,
                    id: summary.id,
                    name: summary.name,
                    reason,
                })
            })
            .collect()
    }

    /// Known Windows v1 data is visible for recovery on foreign hosts, never
    /// promoted into the native runnable list or rewritten by inspection.
    pub fn list_inactive_schema_v1(&self) -> Vec<InactiveSchemaV1MacroSummary> {
        if self.host_platform == Some(MacroPlatform::Windows) {
            return Vec::new();
        }
        let entries = self.entries.read();
        let mut occurrences = HashMap::<String, usize>::new();
        entries.iter().filter_map(|entry| {
            let StoredMacroEntry::Unsupported(raw) = entry else { return None; };
            let profile = crate::bundle::validate_schema_v1(raw.get()).ok()?;
            let digest = inactive_storage_digest(raw.get());
            let occurrence = occurrences.entry(digest.clone()).or_default();
            let storage_key = inactive_storage_key(*occurrence, &digest);
            *occurrence += 1;
            Some(InactiveSchemaV1MacroSummary { storage_key, schema_version:1, platform:MacroPlatform::Windows, id:profile.id, name:profile.name, reason:"Windows-native schema v1 data is inactive on this host; select a Windows host to edit or run it".into() })
        }).collect()
    }

    pub fn inspect_inactive_schema_v1(&self, storage_key: &str) -> Result<MacroProfile> {
        crate::bundle::validate_schema_v1(&self.export_inactive_schema_v1(storage_key)?)
    }

    pub fn export_inactive_schema_v1(&self, storage_key: &str) -> Result<String> {
        if self.host_platform == Some(MacroPlatform::Windows) {
            bail!("schema v1 inactive inspection is only available on foreign hosts");
        }
        let raw = self.inactive_raw(storage_key)?;
        crate::bundle::validate_schema_v1(&raw)?;
        Ok(raw)
    }

    /// Export exactly one displayable inactive entry. The index and digest are
    /// both verified so a stale renderer key can fail safely after a store
    /// mutation instead of selecting a different raw profile.
    pub fn export_inactive_schema_v2(&self, storage_key: &str) -> Result<String> {
        Ok(self.inactive_schema_v2_raw(storage_key)?.to_owned())
    }

    /// Return a fully validated schema-v2 profile for read-only inspection and
    /// an ephemeral export draft. The authoritative stored bytes remain raw and
    /// are never rewritten by this operation.
    pub fn inspect_inactive_schema_v2(&self, storage_key: &str) -> Result<SchemaV2MacroProfile> {
        let raw = self.inactive_schema_v2_raw(storage_key)?;
        let profile: SchemaV2MacroProfile = serde_json::from_str(&raw)
            .context("inactive schema v2 profile changed after validation")?;
        profile.validate().map_err(anyhow::Error::msg)?;
        Ok(profile)
    }

    /// Replace one stored Mac macro. The storage key names the exact bytes the
    /// editor opened, so a stale editor cannot overwrite a newer version.
    /// Every other entry keeps its bytes.
    pub fn save_macos_macro(
        &self,
        storage_key: &str,
        mut profile: SchemaV2MacroProfile,
    ) -> Result<SavedMacosMacro> {
        crate::bundle::ensure_no_pending_transaction(&self.path)?;
        self.ensure_macos_editing(profile.platform)?;

        let mut entries = self.entries.write();
        let index = inactive_index(&entries, storage_key)?;
        let stored = macos_entry(&entries[index])?;
        if stored.id != profile.id {
            bail!("the saved macro does not match the stored macro");
        }
        // A clock that was set back must not make the macro invalid.
        let created_at = UtcTimestamp::parse_rfc3339(&stored.created_at)
            .context("the stored macro has an invalid creation time")?;
        profile.created_at = stored.created_at;
        profile.updated_at = UtcTimestamp::now().max(created_at).to_string();
        profile.validate().map_err(anyhow::Error::msg)?;
        let raw = serde_json::to_string(&profile).context("the macro could not be saved")?;
        validate_schema_v2_import(&raw).map_err(anyhow::Error::msg)?;
        let digest = inactive_storage_digest(&raw);

        let mut next_entries = entries.clone();
        next_entries[index] = StoredMacroEntry::Unsupported(RawValue::from_string(raw)?);
        self.persist_locked(&next_entries)?;
        *entries = next_entries;
        drop(entries);

        let summary = self
            .list_inactive_schema_v2()
            .into_iter()
            .find(|item| item.id == profile.id && item.storage_key.ends_with(&digest))
            .context("the saved macro is missing from the library; reload it")?;
        Ok(SavedMacosMacro { summary, profile })
    }

    /// Delete one stored Mac macro and return its ID.
    pub fn delete_macos_macro(&self, storage_key: &str) -> Result<String> {
        crate::bundle::ensure_no_pending_transaction(&self.path)?;
        self.ensure_macos_editing(MacroPlatform::Macos)?;
        let mut entries = self.entries.write();
        let index = inactive_index(&entries, storage_key)?;
        let id = macos_entry(&entries[index])?.id;
        let mut next_entries = entries.clone();
        next_entries.remove(index);
        self.persist_locked(&next_entries)?;
        *entries = next_entries;
        Ok(id)
    }

    fn ensure_macos_editing(&self, platform: MacroPlatform) -> Result<()> {
        if self.host_platform != Some(MacroPlatform::Macos) || platform != MacroPlatform::Macos {
            bail!("only Mac macros on a Mac can be changed here");
        }
        Ok(())
    }

    fn inactive_schema_v2_raw(&self, storage_key: &str) -> Result<String> {
        let raw = self.inactive_raw(storage_key)?;
        validate_schema_v2_import(&raw).map_err(anyhow::Error::msg)?;
        Ok(raw)
    }

    fn inactive_raw(&self, storage_key: &str) -> Result<String> {
        let entries = self.entries.read();
        let index = inactive_index(&entries, storage_key)?;
        let StoredMacroEntry::Unsupported(raw) = &entries[index] else {
            bail!("inactive macro selection is stale; reload the library");
        };
        Ok(raw.get().to_owned())
    }

    /// Validate a single schema-v2 profile before appending its exact JSON to
    /// the inactive/raw portion of the store. Validation happens before the
    /// write lock, and persistence happens against a clone, so every error
    /// leaves both memory and disk unchanged.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn import_schema_v2(&self, raw: &str) -> Result<SchemaV2ImportSummary> {
        self.import_schema_v2_with_persist(raw, persist_entries)
    }

    fn import_schema_v2_with_persist<P>(
        &self,
        raw: &str,
        persist: P,
    ) -> Result<SchemaV2ImportSummary>
    where
        P: FnOnce(&Path, &[StoredMacroEntry]) -> Result<()>,
    {
        crate::bundle::ensure_no_pending_transaction(&self.path)?;
        let raw_entry: Box<RawValue> =
            serde_json::from_str(raw).context("import is not valid JSON")?;
        let summary = validate_schema_v2_import(raw_entry.get()).map_err(anyhow::Error::msg)?;

        let mut entries = self.entries.write();
        if entries
            .iter()
            .any(|entry| stored_entry_id(entry).as_deref() == Some(summary.id.as_str()))
        {
            bail!("a stored macro already uses id '{}'", summary.id);
        }
        if entries.iter().any(stored_entry_is_schema_v2) && !self.pre_v2_backup_path().is_file() {
            bail!(
                "the active store already contains schema v2 data but no protected pre-v2 backup; export the current store because a recovery backup cannot be reconstructed after the upgrade boundary"
            );
        }
        self.ensure_pre_v2_backup_locked(&entries).with_context(|| {
            "schema v2 upgrade was not started because the protected pre-v2 backup could not be created; the active store is unchanged"
        })?;
        let mut next_entries = entries.clone();
        next_entries.push(StoredMacroEntry::Unsupported(raw_entry));
        persist(&self.path, &next_entries).with_context(|| {
            "schema v2 upgrade could not replace the active store; the protected pre-v2 backup is available for recovery"
        })?;
        *entries = next_entries;
        Ok(summary)
    }

    pub fn schema_v2_upgrade_status(&self) -> SchemaV2UpgradeStatus {
        let backup_path = self.pre_v2_backup_path();
        let store_uses_v2 = self.entries.read().iter().any(stored_entry_is_schema_v2);
        let backup_available = backup_path.is_file();
        let message = if store_uses_v2 && backup_available {
            "This store has crossed the one-way schema v2 boundary. Older app versions must not open it. Export current data before recovery; restoring replaces the active store with the protected pre-v2 copy."
        } else if store_uses_v2 {
            "This store contains schema v2 data but its protected pre-v2 backup is unavailable. Do not open it with an older app version. Export the complete current store; automatic pre-v2 recovery is unavailable."
        } else if backup_available {
            "The protected pre-v2 backup is retained. The active store does not currently contain schema v2 data; importing v2 again crosses the one-way upgrade boundary."
        } else {
            "Schema v2 has not changed this store. A protected pre-v2 backup will be created before the first v2 write."
        };

        SchemaV2UpgradeStatus {
            backup_available,
            store_uses_v2,
            backup_path: backup_path.to_string_lossy().into_owned(),
            message: message.into(),
        }
    }

    pub fn restore_pre_v2_backup(&self) -> Result<SchemaV2RestoreResult> {
        crate::bundle::ensure_no_pending_transaction(&self.path)?;
        let mut entries = self.entries.write();
        let backup_path = self.pre_v2_backup_path();
        let raw = fs::read_to_string(&backup_path).with_context(|| {
            format!(
                "protected pre-v2 backup is unavailable at {}",
                backup_path.display()
            )
        })?;
        let restored_entries =
            parse_macro_file_contents(&raw, self.host_platform).with_context(|| {
                format!(
                    "protected pre-v2 backup at {} is invalid; the active store is unchanged",
                    backup_path.display()
                )
            })?;
        if restored_entries.iter().any(stored_entry_is_schema_v2) {
            bail!(
                "protected backup at {} contains schema v2 data; the active store is unchanged",
                backup_path.display()
            );
        }

        atomic_write(&self.path, raw.as_bytes()).with_context(|| {
            "failed to restore the protected pre-v2 backup; the active store is unchanged"
        })?;
        let restored_profiles = restored_entries
            .iter()
            .filter(|entry| matches!(entry, StoredMacroEntry::Supported(_)))
            .count();
        *entries = restored_entries;
        Ok(SchemaV2RestoreResult {
            restored_profiles,
            message: "Restored the protected pre-v2 store. The backup was retained; schema v2 data from the replaced active store is not downgrade-safe and must be recovered from a prior export if needed."
                .into(),
            trigger_warning: None,
        })
    }

    fn ensure_pre_v2_backup_locked(&self, entries: &[StoredMacroEntry]) -> Result<()> {
        let backup_path = self.pre_v2_backup_path();
        if backup_path.exists() {
            if !backup_path.is_file() {
                bail!(
                    "backup destination {} exists but is not a file",
                    backup_path.display()
                );
            }
            let raw = fs::read_to_string(&backup_path).with_context(|| {
                format!(
                    "failed to read existing protected backup {}",
                    backup_path.display()
                )
            })?;
            let protected_entries = parse_macro_file_contents(&raw, self.host_platform)
                .with_context(|| {
                    format!(
                        "existing protected backup {} is not a valid macro store",
                        backup_path.display()
                    )
                })?;
            if protected_entries.iter().any(stored_entry_is_schema_v2) {
                bail!(
                    "existing protected backup {} already contains schema v2 data",
                    backup_path.display()
                );
            }
            sync_parent_directory(&backup_path).with_context(|| {
                format!(
                    "failed to make existing protected backup {} durable",
                    backup_path.display()
                )
            })?;
            let _ = fs::remove_file(backup_path.with_extension("json.tmp"));
            return Ok(());
        }

        let bytes = if self.path.exists() {
            fs::read(self.path.as_ref())
                .with_context(|| format!("failed to read active store {}", self.path.display()))?
        } else {
            serialize_entries(entries)?.into_bytes()
        };
        atomic_create_new(&backup_path, &bytes)
    }

    /// Whether restoring the protected backup could bring this macro back. A
    /// backup that cannot be read counts as a yes, so callers keep its data.
    pub fn pre_v2_backup_may_contain(&self, id: &str) -> bool {
        let backup_path = self.pre_v2_backup_path();
        if !backup_path.exists() {
            return false;
        }
        fs::read_to_string(&backup_path)
            .ok()
            .and_then(|raw| serde_json::from_str::<Vec<serde_json::Value>>(&raw).ok())
            .is_none_or(|entries| {
                entries
                    .iter()
                    .any(|entry| entry.get("id").and_then(serde_json::Value::as_str) == Some(id))
            })
    }

    /// Whether the store would keep this schema v1 entry inactive because it
    /// holds data this version does not know. Schema v2 has its own checks.
    pub fn is_unreadable_v1_entry(&self, raw: &str) -> bool {
        match parse_macro_file_contents(&format!("[{raw}]"), self.host_platform) {
            Ok(entries) => entries.iter().any(|entry| {
                matches!(entry, StoredMacroEntry::Unsupported(_))
                    && !stored_entry_is_schema_v2(entry)
            }),
            Err(_) => true,
        }
    }

    fn pre_v2_backup_path(&self) -> PathBuf {
        self.path.with_extension("pre-v2.json")
    }

    fn persist_locked(&self, entries: &[StoredMacroEntry]) -> Result<()> {
        persist_entries(&self.path, entries)
    }

    pub(crate) fn append_bundle<F: FnMut() -> Result<()>>(
        &self,
        raws: &[String],
        visual: &crate::visual::VisualStore,
        plans: &[crate::visual::Plan],
        mut guard: F,
    ) -> Result<()> {
        crate::bundle::ensure_no_pending_transaction(&self.path)?;
        let mut entries = self.entries.write();
        let mut next = entries.clone();
        let mut imports_v2 = false;
        let mut ids = next
            .iter()
            .filter_map(stored_entry_id)
            .collect::<std::collections::HashSet<_>>();
        for raw in raws {
            let parsed = parse_macro_file(&format!("[{raw}]"), self.host_platform)?;
            let entry = parsed.into_iter().next().context("empty bundle entry")?;
            imports_v2 |= stored_entry_is_schema_v2(&entry);
            let id = stored_entry_id(&entry).context("missing bundle macro identity")?;
            if !ids.insert(id) {
                bail!("bundle macro identity collision; retry import");
            }
            next.push(entry);
        }
        let macro_bytes = serialize_entries(&next)?.into_bytes();
        if macro_bytes.len() > crate::bundle::MAX_STORE_BYTES {
            bail!("macro store exceeds bundle import size limit");
        }
        let visual_bytes = visual.stage_bundle(plans).map_err(anyhow::Error::msg)?;
        guard()?;
        if imports_v2 && !entries.iter().any(stored_entry_is_schema_v2) {
            self.ensure_pre_v2_backup_locked(&entries)?;
        } else if imports_v2 && !self.pre_v2_backup_path().is_file() {
            bail!("schema v2 store has no protected pre-v2 backup; import refused");
        }
        crate::bundle::persist_transaction(
            &self.path,
            visual.path(),
            &macro_bytes,
            &visual_bytes,
            guard,
        )?;
        *entries = next;
        Ok(())
    }

    pub(crate) fn bundle_sources(&self) -> Vec<String> {
        self.entries
            .read()
            .iter()
            .filter_map(|entry| match entry {
                StoredMacroEntry::Supported(profile) => serde_json::to_string(profile).ok(),
                StoredMacroEntry::Unsupported(raw) => Some(raw.get().to_owned()),
            })
            .collect()
    }
}

fn inactive_index(entries: &[StoredMacroEntry], storage_key: &str) -> Result<usize> {
    let (occurrence, expected_digest) = parse_inactive_storage_key(storage_key)?;
    entries
        .iter()
        .enumerate()
        .filter(|(_, entry)| {
            matches!(entry, StoredMacroEntry::Unsupported(raw)
                if inactive_storage_digest(raw.get()) == expected_digest)
        })
        .map(|(index, _)| index)
        .nth(occurrence)
        .context("inactive macro selection is stale; reload the library")
}

fn macos_entry(entry: &StoredMacroEntry) -> Result<SchemaV2MacroProfile> {
    let StoredMacroEntry::Unsupported(raw) = entry else {
        bail!("this macro is not a Mac macro");
    };
    validate_schema_v2_import(raw.get()).map_err(anyhow::Error::msg)?;
    let profile: SchemaV2MacroProfile = serde_json::from_str(raw.get())?;
    if profile.platform != MacroPlatform::Macos {
        bail!("this macro is not a Mac macro");
    }
    Ok(profile)
}

fn inactive_storage_digest(raw: &str) -> String {
    format!("sha256:{:x}", Sha256::digest(raw.as_bytes()))
}

fn inactive_storage_key(occurrence: usize, digest: &str) -> String {
    format!("{occurrence}:{digest}")
}

fn parse_inactive_storage_key(storage_key: &str) -> Result<(usize, String)> {
    let (occurrence, digest) = storage_key
        .split_once(':')
        .context("inactive macro storage key is invalid")?;
    let occurrence = occurrence
        .parse::<usize>()
        .context("inactive macro storage key is invalid")?;
    if !digest.starts_with("sha256:") || digest.len() != "sha256:".len() + 64 {
        bail!("inactive macro storage key is invalid");
    }
    Ok((occurrence, digest.to_owned()))
}

fn stored_entry_id(entry: &StoredMacroEntry) -> Option<String> {
    match entry {
        StoredMacroEntry::Supported(profile) => Some(profile.id.clone()),
        StoredMacroEntry::Unsupported(raw) => serde_json::from_str::<StoredIdProbe>(raw.get())
            .ok()
            .and_then(|probe| probe.id),
    }
}

fn stored_entry_is_schema_v2(entry: &StoredMacroEntry) -> bool {
    match entry {
        StoredMacroEntry::Supported(profile) => profile.schema_version == 2,
        StoredMacroEntry::Unsupported(raw) => {
            serde_json::from_str::<StoredSchemaProbe>(raw.get())
                .ok()
                .and_then(|probe| probe.schema_version)
                .and_then(|version| serde_json::from_str::<u64>(version.get()).ok())
                == Some(2)
        }
    }
}

#[derive(Deserialize)]
struct StoredIdProbe {
    id: Option<String>,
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
                Ok(mut profile) if profile.validate_steps().is_ok() => {
                    profile.normalize_timing();
                    entries.push(StoredMacroEntry::Supported(Box::new(profile)));
                }
                _ => entries.push(StoredMacroEntry::Unsupported(raw_entry)),
            },
            StoredSchema::PreserveUnsupported => {
                entries.push(StoredMacroEntry::Unsupported(raw_entry));
            }
        }
    }

    Ok(entries)
}

fn parse_macro_file_contents(
    raw: &str,
    host_platform: Option<MacroPlatform>,
) -> Result<Vec<StoredMacroEntry>> {
    if raw.trim().is_empty() {
        Ok(Vec::new())
    } else {
        parse_macro_file(raw, host_platform)
    }
}

fn serialize_entries(entries: &[StoredMacroEntry]) -> Result<String> {
    serde_json::to_string_pretty(entries).context("failed to serialize macros")
}

fn persist_entries(path: &Path, entries: &[StoredMacroEntry]) -> Result<()> {
    let raw = serialize_entries(entries)?;
    atomic_write(path, raw.as_bytes())
}

fn atomic_create_new(path: &Path, bytes: &[u8]) -> Result<()> {
    let tmp = path.with_extension("json.tmp");
    let mut file = OpenOptions::new()
        .create(true)
        .truncate(true)
        .write(true)
        .open(&tmp)
        .with_context(|| format!("failed to create backup staging file {}", tmp.display()))?;
    file.write_all(bytes)
        .with_context(|| format!("failed to write backup staging file {}", tmp.display()))?;
    file.sync_all()
        .with_context(|| format!("failed to sync backup staging file {}", tmp.display()))?;
    drop(file);

    match publish_backup(&tmp, path) {
        Ok(()) => {
            let _ = fs::remove_file(&tmp);
            Ok(())
        }
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
            let _ = fs::remove_file(&tmp);
            Err(error).with_context(|| {
                format!(
                    "protected pre-v2 backup {} appeared concurrently; retry so it can be validated",
                    path.display()
                )
            })
        }
        Err(error) => {
            let _ = fs::remove_file(&tmp);
            Err(error).with_context(|| {
                format!(
                    "failed to publish protected pre-v2 backup {}",
                    path.display()
                )
            })
        }
    }
}

#[cfg(unix)]
fn publish_backup(tmp: &Path, path: &Path) -> std::io::Result<()> {
    fs::hard_link(tmp, path)?;
    sync_parent_directory(path).map_err(|error| {
        std::io::Error::other(format!("failed to sync backup directory: {error:#}"))
    })
}

#[cfg(windows)]
fn publish_backup(tmp: &Path, path: &Path) -> std::io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::{MoveFileExW, MOVEFILE_WRITE_THROUGH};

    let source = tmp
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect::<Vec<_>>();
    let destination = path
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect::<Vec<_>>();
    // No REPLACE_EXISTING flag: concurrent or stale destinations fail closed.
    let moved = unsafe {
        MoveFileExW(
            source.as_ptr(),
            destination.as_ptr(),
            MOVEFILE_WRITE_THROUGH,
        )
    };
    if moved == 0 {
        Err(std::io::Error::last_os_error())
    } else {
        Ok(())
    }
}

#[cfg(not(any(unix, windows)))]
fn publish_backup(tmp: &Path, path: &Path) -> std::io::Result<()> {
    fs::hard_link(tmp, path)
}

#[cfg(unix)]
pub(crate) fn sync_parent_directory(path: &Path) -> Result<()> {
    let parent = path
        .parent()
        .context("protected backup path has no parent directory")?;
    fs::File::open(parent)
        .with_context(|| format!("failed to open backup directory {}", parent.display()))?
        .sync_all()
        .with_context(|| format!("failed to sync backup directory {}", parent.display()))
}

#[cfg(not(unix))]
pub(crate) fn sync_parent_directory(_path: &Path) -> Result<()> {
    Ok(())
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

    macro_profile.validate_steps().map_err(anyhow::Error::msg)
}

pub(crate) fn atomic_write(path: &Path, bytes: &[u8]) -> Result<()> {
    atomic_write_with_before_replace(path, bytes, |_| Ok(()))
}

fn atomic_write_with_before_replace<F>(path: &Path, bytes: &[u8], before_replace: F) -> Result<()>
where
    F: FnOnce(&Path) -> Result<()>,
{
    let tmp = path.with_extension("json.tmp");
    let mut file = OpenOptions::new()
        .create(true)
        .truncate(true)
        .write(true)
        .open(&tmp)
        .with_context(|| format!("failed to create {}", tmp.display()))?;
    file.write_all(bytes)
        .with_context(|| format!("failed to write {}", tmp.display()))?;
    file.sync_all()
        .with_context(|| format!("failed to sync {}", tmp.display()))?;
    drop(file);
    before_replace(&tmp)?;
    replace_active_store(&tmp, path).with_context(|| {
        format!(
            "failed to replace {} with {}",
            path.display(),
            tmp.display()
        )
    })?;
    Ok(())
}

#[cfg(not(windows))]
fn replace_active_store(tmp: &Path, path: &Path) -> std::io::Result<()> {
    fs::rename(tmp, path)
}

#[cfg(windows)]
fn replace_active_store(tmp: &Path, path: &Path) -> std::io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::{
        MoveFileExW, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH,
    };

    let source = tmp
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect::<Vec<_>>();
    let destination = path
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect::<Vec<_>>();
    let moved = unsafe {
        MoveFileExW(
            source.as_ptr(),
            destination.as_ptr(),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )
    };
    if moved == 0 {
        Err(std::io::Error::last_os_error())
    } else {
        Ok(())
    }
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
    fn foreign_v1_inspection_is_exact_read_only_bounded_and_selection_verified() {
        let path =
            std::env::temp_dir().join(format!("amc-foreign-v1-{}.json", uuid::Uuid::new_v4()));
        let mut profile = MacroProfile::empty("Foreign Windows v1");
        profile.id = "foreign-v1".into();
        let raw = serde_json::to_string_pretty(&profile).unwrap();
        let opaque = r#"{"id":"future","schemaVersion":99,"opaque":true}"#;
        fs::write(&path, format!("[{raw},{opaque}]")).unwrap();
        let store = open_macos_store(&path);
        let before = fs::read(&path).unwrap();
        let summaries = store.list_inactive_schema_v1();
        assert_eq!(summaries.len(), 1);
        assert_eq!(summaries[0].schema_version, 1);
        assert_eq!(summaries[0].platform, MacroPlatform::Windows);
        assert_eq!(
            store
                .export_inactive_schema_v1(&summaries[0].storage_key)
                .unwrap(),
            raw
        );
        assert!(store.list().is_empty());
        assert_eq!(fs::read(&path).unwrap(), before);
        let wrong = summaries[0].storage_key.replacen("0:", "1:", 1);
        assert!(store.export_inactive_schema_v1(&wrong).is_err());
        assert!(store
            .export_inactive_schema_v2(&summaries[0].storage_key)
            .is_err());
        fs::write(&path, format!("[{opaque}]")).unwrap();
        let reopened = open_macos_store(&path);
        assert!(reopened
            .export_inactive_schema_v1(&summaries[0].storage_key)
            .is_err());
        fs::write(&path, format!("[{raw}]")).unwrap();
        let windows = open_windows_store(&path);
        assert!(windows.list_inactive_schema_v1().is_empty());
        assert!(windows
            .export_inactive_schema_v1(&summaries[0].storage_key)
            .is_err());
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn legacy_foreign_v1_inspection_and_bundle_export_are_canonical_without_rewriting_raw() {
        let directory =
            std::env::temp_dir().join(format!("amc-legacy-foreign-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&directory).unwrap();
        let path = directory.join("macros.json");
        let mut value = serde_json::to_value(MacroProfile::empty("Legacy Windows")).unwrap();
        value.as_object_mut().unwrap().remove("schemaVersion");
        value["target"] = serde_json::json!({"kind":"window","hwnd":42,"process_id":99,"exe_name":"editor.exe","title":"Editor"});
        value["steps"] = serde_json::json!([{"type":"wait","id":"wait","enabled":true,"delay_ms":0,"duration_ms":123}]);
        let raw = serde_json::to_string_pretty(&value).unwrap();
        fs::write(&path, format!("[{raw}]")).unwrap();
        let store = open_macos_store(&path);
        let before = fs::read(&path).unwrap();
        let key = store.list_inactive_schema_v1()[0].storage_key.clone();
        let inspected =
            serde_json::to_value(store.inspect_inactive_schema_v1(&key).unwrap()).unwrap();
        assert_eq!(inspected["schemaVersion"], 1);
        assert_eq!(inspected["steps"][0]["durationMs"], 123);
        assert_eq!(inspected["target"]["exeName"], "editor.exe");
        let visual = crate::visual::VisualStore::new(directory.join("visual-conditions.json"));
        let bundle = crate::bundle::export(
            &store,
            &visual,
            vec![crate::bundle::Selection {
                macro_id: None,
                storage_key: Some(key.clone()),
                metadata: None,
            }],
        )
        .unwrap();
        let bundle: Value = serde_json::from_str(&bundle).unwrap();
        assert_eq!(bundle["entries"][0]["macro"], inspected);
        assert_eq!(store.export_inactive_schema_v1(&key).unwrap(), raw);
        assert_eq!(fs::read(&path).unwrap(), before);
        assert!(store.list().is_empty());
        fs::remove_file(&path).unwrap();
        fs::remove_dir(&directory).unwrap();
    }

    fn valid_schema_v2_profile() -> Value {
        let pointer: Value = serde_json::from_str(include_str!(
            "../tests/fixtures/schema-v2-macos-mixed-display-pointer.json"
        ))
        .unwrap();
        let scrolls: Value = serde_json::from_str(include_str!(
            "../tests/fixtures/schema-v2-macos-unsupported-scroll.json"
        ))
        .unwrap();
        serde_json::json!({
            "schemaVersion": 2,
            "platform": "macos",
            "id": "imported-v2",
            "name": "Imported macOS v2",
            "target": {
                "kind": "window",
                "platform": "macos",
                "windowId": 789,
                "processId": 456,
                "bundleId": "com.example.Editor",
                "executablePath": "/Applications/Editor.app/Contents/MacOS/Editor",
                "processStartedAt": "2026-08-19T00:00:00Z",
                "userSessionId": "session-1",
                "title": "Draft"
            },
            "trigger": { "kind": "manual" },
            "playback": {
                "repeatCount": 1,
                "durationMs": null,
                "initialDelayMs": 0,
                "repeatDelayMs": 0,
                "timingMode": "recorded",
                "fixedStepDelayMs": 40
            },
            "steps": [
                {
                    "type": "keyDown",
                    "id": "step-key-down",
                    "enabled": true,
                    "delayMs": 0,
                    "key": { "platform": "macos", "keyCode": 0, "label": "A" }
                },
                {
                    "type": "pointerMove",
                    "id": "step-pointer",
                    "enabled": true,
                    "delayMs": 12,
                    "position": pointer.clone()
                },
                {
                    "type": "scroll",
                    "id": "step-scroll",
                    "enabled": true,
                    "delayMs": 4,
                    "position": pointer,
                    "scroll": scrolls[0].clone()
                },
                {
                    "type": "keyUp",
                    "id": "step-key-up",
                    "enabled": true,
                    "delayMs": 5,
                    "key": { "platform": "macos", "keyCode": 0, "label": "A" }
                }
            ],
            "notes": "inactive until schema v2 activation",
            "createdAt": "2026-08-19T00:00:00Z",
            "updatedAt": "2026-08-19T00:00:00Z"
        })
    }

    fn valid_windows_schema_v2_profile() -> Value {
        serde_json::json!({
            "schemaVersion": 2,
            "platform": "windows",
            "id": "imported-windows-v2",
            "name": "Imported Windows v2",
            "target": { "kind": "global", "platform": "windows" },
            "trigger": { "kind": "manual" },
            "playback": {
                "repeatCount": 1,
                "durationMs": null,
                "initialDelayMs": 0,
                "repeatDelayMs": 0,
                "timingMode": "recorded",
                "fixedStepDelayMs": 40
            },
            "steps": [
                {
                    "type": "keyDown",
                    "id": "key-down",
                    "enabled": true,
                    "delayMs": 0,
                    "key": {
                        "platform": "windows",
                        "vk": 65,
                        "scanCode": 30,
                        "extended": false,
                        "label": "A"
                    }
                },
                {
                    "type": "wait",
                    "id": "wait",
                    "enabled": true,
                    "delayMs": 0,
                    "durationMs": 25
                },
                {
                    "type": "keyUp",
                    "id": "key-up",
                    "enabled": true,
                    "delayMs": 0,
                    "key": {
                        "platform": "windows",
                        "vk": 65,
                        "scanCode": 30,
                        "extended": false,
                        "label": "A"
                    }
                }
            ],
            "notes": "inactive until schema v2 activation",
            "createdAt": "2026-08-19T00:00:00Z",
            "updatedAt": "2026-08-19T00:00:00Z"
        })
    }

    fn set_json_path(value: &mut Value, path: &[&str], replacement: Value) {
        let mut cursor = value;
        for segment in &path[..path.len() - 1] {
            cursor = match cursor {
                Value::Array(items) => &mut items[segment.parse::<usize>().unwrap()],
                Value::Object(fields) => fields.get_mut(*segment).unwrap(),
                _ => panic!("test path traversed a scalar value"),
            };
        }
        match cursor {
            Value::Array(items) => {
                items[path[path.len() - 1].parse::<usize>().unwrap()] = replacement;
            }
            Value::Object(fields) => {
                fields.insert(path[path.len() - 1].to_owned(), replacement);
            }
            _ => panic!("test path ended at a scalar value"),
        }
    }

    fn assert_inactive_v2_fixture_round_trip(
        raw: &str,
        host_platform: MacroPlatform,
        profile_platform: MacroPlatform,
        expected_id: &str,
    ) {
        let raw = raw.trim_end();
        let path = std::env::temp_dir().join(format!(
            "auto_macro_clicker_v2_fixture_{}.json",
            uuid::Uuid::new_v4()
        ));
        let round_trip_path = std::env::temp_dir().join(format!(
            "auto_macro_clicker_v2_fixture_round_trip_{}.json",
            uuid::Uuid::new_v4()
        ));
        let file = format!("[\n{raw}\n]\n");
        fs::write(&path, &file).unwrap();

        let store = MacroStore::open_for_platform(&path, Some(host_platform)).unwrap();

        assert!(store.list().is_empty());
        assert_eq!(fs::read_to_string(&path).unwrap(), file);
        let summaries = store.list_inactive_schema_v2();
        assert_eq!(summaries.len(), 1);
        assert_eq!(summaries[0].platform, profile_platform);
        assert_eq!(summaries[0].id, expected_id);
        if host_platform == profile_platform {
            assert!(summaries[0].reason.contains("not enabled yet"));
        } else {
            assert!(summaries[0]
                .reason
                .contains(&format!("inactive on this {host_platform} host")));
        }
        assert_eq!(
            store
                .export_inactive_schema_v2(&summaries[0].storage_key)
                .unwrap(),
            raw
        );
        let inspected = store
            .inspect_inactive_schema_v2(&summaries[0].storage_key)
            .unwrap();
        assert_eq!(inspected.id, expected_id);
        assert_eq!(inspected.platform, profile_platform);
        assert_eq!(
            store
                .export_inactive_schema_v2(&summaries[0].storage_key)
                .unwrap(),
            raw,
            "validated inspection must not rewrite the authoritative stored bytes"
        );

        let exported = store.export_json().unwrap();
        let exported_entries: Vec<Box<RawValue>> = serde_json::from_str(&exported).unwrap();
        assert_eq!(exported_entries.len(), 1);
        assert_eq!(exported_entries[0].get(), raw);
        fs::write(&round_trip_path, &exported).unwrap();

        let reopened =
            MacroStore::open_for_platform(&round_trip_path, Some(host_platform)).unwrap();
        assert!(reopened.list().is_empty());
        let reopened_summaries = reopened.list_inactive_schema_v2();
        assert_eq!(reopened_summaries.len(), 1);
        assert_eq!(
            reopened
                .export_inactive_schema_v2(&reopened_summaries[0].storage_key)
                .unwrap(),
            raw
        );

        let _ = fs::remove_file(round_trip_path);
        let _ = fs::remove_file(path);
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
    fn windows_v1_boundary_fixture_loads_and_round_trips_only_on_windows() {
        let path = std::env::temp_dir().join(format!(
            "auto_macro_clicker_v1_fixture_{}.json",
            uuid::Uuid::new_v4()
        ));
        let round_trip_path = std::env::temp_dir().join(format!(
            "auto_macro_clicker_v1_fixture_round_trip_{}.json",
            uuid::Uuid::new_v4()
        ));
        let fixture = include_str!("../tests/fixtures/schema-v1-windows-boundaries.json");
        fs::write(&path, fixture).unwrap();

        let windows_store = open_windows_store(&path);
        assert_eq!(fs::read_to_string(&path).unwrap(), fixture);
        let profiles = windows_store.list();
        assert_eq!(profiles.len(), 1);
        let profile = &profiles[0];
        assert_eq!(profile.id, "windows-v1-boundaries");
        assert_eq!(profile.playback.repeat_count, Some(u32::MAX));
        assert_eq!(profile.playback.duration_ms, Some(9_007_199_254_740_991));
        assert!(matches!(
            &profile.target,
            crate::model::TargetSpec::Window {
                hwnd: 9_007_199_254_740_991,
                process_id: u32::MAX,
                ..
            }
        ));
        assert!(matches!(
            profile.steps.as_slice(),
            [
                InputStep::KeyDown {
                    vk: 0,
                    scan_code: 0,
                    extended: false,
                    ..
                },
                InputStep::KeyUp {
                    vk: u16::MAX,
                    scan_code: u16::MAX,
                    extended: true,
                    delay_ms: 9_007_199_254_740_991,
                    ..
                },
                InputStep::MouseMove {
                    x: i32::MIN,
                    y: i32::MAX,
                    ..
                },
                InputStep::MouseDown {
                    x: i32::MAX,
                    y: i32::MIN,
                    ..
                },
                InputStep::MouseUp {
                    x: i32::MIN,
                    y: i32::MAX,
                    ..
                },
                InputStep::Wheel {
                    delta: i32::MIN,
                    x: i32::MAX,
                    y: i32::MIN,
                    ..
                },
                InputStep::Wait {
                    delay_ms: 0,
                    duration_ms: 9_007_199_254_740_991,
                    ..
                }
            ]
        ));

        let exported = windows_store.export_json().unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(&exported).unwrap(),
            serde_json::from_str::<Value>(fixture).unwrap()
        );
        fs::write(&round_trip_path, &exported).unwrap();
        let reopened = open_windows_store(&round_trip_path);
        assert_eq!(reopened.list().len(), 1);
        assert_eq!(reopened.list()[0].id, profile.id);

        let macos_store = open_macos_store(&path);
        assert!(macos_store.list().is_empty());
        assert!(macos_store.get(&profile.id).is_none());
        assert_eq!(fs::read_to_string(&path).unwrap(), fixture);
        let fixture_entries: Vec<Box<RawValue>> = serde_json::from_str(fixture).unwrap();
        let macos_export = macos_store.export_json().unwrap();
        let macos_entries: Vec<Box<RawValue>> = serde_json::from_str(&macos_export).unwrap();
        assert_eq!(macos_entries[0].get(), fixture_entries[0].get());
        assert!(macos_store
            .save(MacroProfile::empty("macOS must not rewrite v1"))
            .is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), fixture);

        let _ = fs::remove_file(round_trip_path);
        let _ = fs::remove_file(path);
    }

    #[test]
    fn combined_steps_round_trip_and_invalid_ones_are_kept_but_not_loaded() {
        let fixture = include_str!("../tests/fixtures/schema-v1-combined-steps.json");
        let path = std::env::temp_dir().join(format!(
            "auto_macro_clicker_combined_steps_{}.json",
            uuid::Uuid::new_v4()
        ));
        fs::write(&path, fixture).unwrap();
        let store = open_windows_store(&path);
        let profile = store.list().remove(0);
        assert_eq!(
            serde_json::from_str::<Value>(&store.export_json().unwrap()).unwrap(),
            serde_json::from_str::<Value>(fixture).unwrap()
        );

        let original: Value = serde_json::from_str(fixture).unwrap();
        let too_long = "a".repeat(crate::model::MAX_TYPED_CHARACTERS + 1);
        for (step, field, value) in [
            (0, "text", serde_json::json!("")),
            (0, "text", serde_json::json!("bell \u{7}")),
            (0, "text", serde_json::json!(too_long)),
            (0, "speed", serde_json::json!(1)),
            (1, "charDelayMs", serde_json::json!(u64::MAX)),
            (2, "clicks", serde_json::json!(3)),
            (2, "button", serde_json::json!("fourth")),
            (3, "modifiers", serde_json::json!(["ctrl", "ctrl"])),
            (3, "modifiers", serde_json::json!(["hyper"])),
            (3, "vk", serde_json::json!(0x11)),
            (3, "label", serde_json::json!(" ")),
        ] {
            let mut changed = original.clone();
            changed[0]["steps"][step][field] = value;
            let raw = serde_json::to_string(&changed).unwrap();
            fs::write(&path, &raw).unwrap();
            let store = open_windows_store(&path);
            assert!(store.list().is_empty(), "{field} should be refused");
            assert_eq!(
                serde_json::from_str::<Value>(&store.export_json().unwrap()).unwrap(),
                changed
            );
            assert!(crate::bundle::validate_schema_v1(&changed[0].to_string()).is_err());
        }

        let mut emergency_stop = profile;
        let crate::model::InputStep::KeyPress {
            vk,
            scan_code,
            modifiers,
            ..
        } = &mut emergency_stop.steps[3]
        else {
            panic!("the fixture ends with a key press");
        };
        (*vk, *scan_code) = (0x1B, 0x01);
        *modifiers = vec![
            crate::model::KeyModifier::Alt,
            crate::model::KeyModifier::Ctrl,
        ];
        fs::write(&path, "[]").unwrap();
        let error = open_windows_store(&path).save(emergency_stop).unwrap_err();
        assert!(error.to_string().contains("reserved for emergency stop"));
        let _ = fs::remove_file(path);
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn actual_windows_host_detection_activates_v1_and_identifies_windows_v2() {
        let v1_path = std::env::temp_dir().join(format!(
            "auto_macro_clicker_actual_windows_v1_{}.json",
            uuid::Uuid::new_v4()
        ));
        let v2_path = std::env::temp_dir().join(format!(
            "auto_macro_clicker_actual_windows_v2_{}.json",
            uuid::Uuid::new_v4()
        ));
        let v1 = include_str!("../tests/fixtures/schema-v1-windows-boundaries.json");
        let v2 = include_str!("../tests/fixtures/schema-v2-windows-profile.json").trim_end();
        fs::write(&v1_path, v1).unwrap();
        fs::write(&v2_path, format!("[{v2}]")).unwrap();

        let v1_store = MacroStore::open(&v1_path).unwrap();
        assert_eq!(v1_store.list().len(), 1);
        assert_eq!(v1_store.list()[0].id, "windows-v1-boundaries");
        let v2_store = MacroStore::open(&v2_path).unwrap();
        assert!(v2_store.list().is_empty());
        let summaries = v2_store.list_inactive_schema_v2();
        assert_eq!(summaries.len(), 1);
        assert_eq!(summaries[0].platform, MacroPlatform::Windows);
        assert!(summaries[0].reason.contains("not enabled yet"));

        let _ = fs::remove_file(v2_path);
        let _ = fs::remove_file(v1_path);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn actual_macos_host_detection_preserves_v1_and_identifies_macos_v2() {
        let v1_path = std::env::temp_dir().join(format!(
            "auto_macro_clicker_actual_macos_v1_{}.json",
            uuid::Uuid::new_v4()
        ));
        let v2_path = std::env::temp_dir().join(format!(
            "auto_macro_clicker_actual_macos_v2_{}.json",
            uuid::Uuid::new_v4()
        ));
        let v1 = include_str!("../tests/fixtures/schema-v1-windows-boundaries.json");
        let v2 = include_str!("../tests/fixtures/schema-v2-macos-profile.json").trim_end();
        fs::write(&v1_path, v1).unwrap();
        fs::write(&v2_path, format!("[{v2}]")).unwrap();

        let v1_store = MacroStore::open(&v1_path).unwrap();
        assert!(v1_store.list().is_empty());
        assert_eq!(fs::read_to_string(&v1_path).unwrap(), v1);
        let v2_store = MacroStore::open(&v2_path).unwrap();
        assert!(v2_store.list().is_empty());
        let summaries = v2_store.list_inactive_schema_v2();
        assert_eq!(summaries.len(), 1);
        assert_eq!(summaries[0].platform, MacroPlatform::Macos);
        assert!(summaries[0].reason.contains("not enabled yet"));

        let _ = fs::remove_file(v2_path);
        let _ = fs::remove_file(v1_path);
    }

    #[test]
    fn complete_v2_fixtures_round_trip_exactly_on_owning_and_foreign_hosts() {
        let windows = include_str!("../tests/fixtures/schema-v2-windows-profile.json");
        let macos = include_str!("../tests/fixtures/schema-v2-macos-profile.json");

        for host in [MacroPlatform::Windows, MacroPlatform::Macos] {
            assert_inactive_v2_fixture_round_trip(
                windows,
                host,
                MacroPlatform::Windows,
                "windows-v2-boundaries",
            );
            assert_inactive_v2_fixture_round_trip(
                macos,
                host,
                MacroPlatform::Macos,
                "macos-v2-boundaries",
            );
        }
    }

    #[test]
    fn unknown_fixture_import_rejects_without_mutating_memory_or_disk() {
        let path = std::env::temp_dir().join(format!(
            "auto_macro_clicker_unknown_fixture_{}.json",
            uuid::Uuid::new_v4()
        ));
        let store = open_windows_store(&path);
        let backup_path = path.with_extension("pre-v2.json");
        let backup_tmp = backup_path.with_extension("json.tmp");
        let active_tmp = path.with_extension("json.tmp");
        store
            .save(MacroProfile::empty("Before unknown fixture"))
            .unwrap();
        let before_export = store.export_json().unwrap();
        let before_file = fs::read(&path).unwrap();
        let before_status = store.schema_v2_upgrade_status();

        let error = store
            .import_schema_v2(include_str!(
                "../tests/fixtures/schema-v2-unknown-import.json"
            ))
            .unwrap_err()
            .to_string();

        assert!(error.contains("dispatchMode"));
        assert_eq!(store.export_json().unwrap(), before_export);
        assert_eq!(fs::read(&path).unwrap(), before_file);
        assert_eq!(store.schema_v2_upgrade_status(), before_status);
        assert!(!backup_path.exists());
        assert!(!backup_tmp.exists());
        assert!(!active_tmp.exists());
        assert_eq!(
            open_windows_store(&path).export_json().unwrap(),
            before_export
        );

        let _ = fs::remove_file(path);
    }

    #[test]
    fn known_foreign_v2_import_is_strictly_validated_but_remains_inactive() {
        let path = std::env::temp_dir().join(format!(
            "auto_macro_clicker_v2_import_{}.json",
            uuid::Uuid::new_v4()
        ));
        let store = open_windows_store(&path);
        let supported = store.save(MacroProfile::empty("Windows sibling")).unwrap();
        let mut profile = valid_schema_v2_profile();
        profile["name"] = serde_json::json!("Imported \"macOS\" v2\nexactly");
        let mut raw = serde_json::to_string(&profile).unwrap();
        raw = raw.replacen("\"delta\":-0.75", "\"delta\":-7.5e-1", 1);

        let summary = store.import_schema_v2(&raw).unwrap();

        assert_eq!(summary.platform, MacroPlatform::Macos);
        assert_eq!(summary.id, "imported-v2");
        assert!(!summary.active);
        assert_eq!(store.list().len(), 1);
        assert_eq!(store.list()[0].id, supported.id);
        let exported = store.export_json().unwrap();
        let exported_entries: Vec<Box<RawValue>> = serde_json::from_str(&exported).unwrap();
        assert_eq!(exported_entries[1].get(), raw);

        let reopened = open_windows_store(&path);
        assert_eq!(reopened.list().len(), 1);
        let reopened_export = reopened.export_json().unwrap();
        let reopened_entries: Vec<Box<RawValue>> = serde_json::from_str(&reopened_export).unwrap();
        assert_eq!(reopened_entries[1].get(), raw);
        let _ = fs::remove_file(path);
    }

    #[test]
    fn first_v2_write_atomically_preserves_the_exact_pre_upgrade_store_once() {
        let path = std::env::temp_dir().join(format!(
            "auto_macro_clicker_v2_backup_{}.json",
            uuid::Uuid::new_v4()
        ));
        let backup_path = path.with_extension("pre-v2.json");
        let store = open_windows_store(&path);
        store.save(MacroProfile::empty("Pre-upgrade")).unwrap();
        let original = fs::read(&path).unwrap();

        store
            .import_schema_v2(&serde_json::to_string(&valid_windows_schema_v2_profile()).unwrap())
            .unwrap();

        assert_eq!(fs::read(&backup_path).unwrap(), original);
        assert_ne!(fs::read(&path).unwrap(), original);
        let status = store.schema_v2_upgrade_status();
        assert!(status.backup_available);
        assert!(status.store_uses_v2);

        store
            .save(MacroProfile::empty("Post-upgrade v1 sibling"))
            .unwrap();
        let protected = fs::read(&backup_path).unwrap();
        let mut second_v2 = valid_windows_schema_v2_profile();
        second_v2["id"] = serde_json::json!("second-v2");
        store
            .import_schema_v2(&serde_json::to_string(&second_v2).unwrap())
            .unwrap();
        assert_eq!(fs::read(&backup_path).unwrap(), protected);
        assert_eq!(protected, original);

        let _ = fs::remove_file(backup_path);
        let _ = fs::remove_file(path);
    }

    #[test]
    fn inactive_v2_summaries_are_read_only_and_export_exact_raw_bytes() {
        let path = std::env::temp_dir().join(format!(
            "auto_macro_clicker_v2_summary_{}.json",
            uuid::Uuid::new_v4()
        ));
        let backup_path = path.with_extension("pre-v2.json");
        let store = open_windows_store(&path);
        let supported = store
            .save(MacroProfile::empty("Editable neighbor"))
            .unwrap();
        let mut profile = valid_schema_v2_profile();
        profile["name"] = serde_json::json!("Foreign macOS profile");
        let raw = serde_json::to_string(&profile).unwrap().replacen(
            "\"delta\":-0.75",
            "\"delta\":-7.5e-1",
            1,
        );
        store.import_schema_v2(&raw).unwrap();

        let summaries = store.list_inactive_schema_v2();
        assert_eq!(summaries.len(), 1);
        assert_eq!(summaries[0].schema_version, 2);
        assert_eq!(summaries[0].platform, MacroPlatform::Macos);
        assert_eq!(summaries[0].name, "Foreign macOS profile");
        assert!(summaries[0]
            .reason
            .contains("inactive on this windows host"));
        assert_eq!(
            store
                .export_inactive_schema_v2(&summaries[0].storage_key)
                .unwrap(),
            raw
        );

        store.delete(&supported.id).unwrap();
        assert_eq!(
            store
                .export_inactive_schema_v2(&summaries[0].storage_key)
                .unwrap(),
            raw
        );
        assert!(store
            .export_inactive_schema_v2(&format!("1:{}", inactive_storage_digest(&raw)))
            .unwrap_err()
            .to_string()
            .contains("stale"));
        assert_eq!(store.list_inactive_schema_v2().len(), 1);

        let _ = fs::remove_file(backup_path);
        let _ = fs::remove_file(path);
    }

    #[test]
    fn failed_backup_blocks_the_first_v2_write_without_mutating_the_store() {
        let path = std::env::temp_dir().join(format!(
            "auto_macro_clicker_v2_backup_failure_{}.json",
            uuid::Uuid::new_v4()
        ));
        let backup_path = path.with_extension("pre-v2.json");
        let backup_tmp = backup_path.with_extension("json.tmp");
        let store = open_windows_store(&path);
        store.save(MacroProfile::empty("Still v1")).unwrap();
        let before_export = store.export_json().unwrap();
        let before_file = fs::read(&path).unwrap();
        fs::create_dir(&backup_tmp).unwrap();

        let error = store
            .import_schema_v2(&serde_json::to_string(&valid_windows_schema_v2_profile()).unwrap())
            .unwrap_err()
            .to_string();

        assert!(error.contains("upgrade was not started"));
        assert_eq!(store.export_json().unwrap(), before_export);
        assert_eq!(fs::read(&path).unwrap(), before_file);
        assert!(!backup_path.exists());
        let reopened = open_windows_store(&path);
        assert_eq!(reopened.export_json().unwrap(), before_export);

        let _ = fs::remove_dir(backup_tmp);
        let _ = fs::remove_file(path);
    }

    #[test]
    fn existing_backup_must_be_a_valid_pre_v2_store_before_upgrade() {
        let path = std::env::temp_dir().join(format!(
            "auto_macro_clicker_invalid_v2_backup_{}.json",
            uuid::Uuid::new_v4()
        ));
        let backup_path = path.with_extension("pre-v2.json");
        let store = open_windows_store(&path);
        store
            .save(MacroProfile::empty("Protected active store"))
            .unwrap();
        let before_export = store.export_json().unwrap();
        let before_file = fs::read(&path).unwrap();
        let import = serde_json::to_string(&valid_windows_schema_v2_profile()).unwrap();

        fs::write(&backup_path, "{").unwrap();
        assert!(store.import_schema_v2(&import).is_err());
        assert_eq!(store.export_json().unwrap(), before_export);
        assert_eq!(fs::read(&path).unwrap(), before_file);

        fs::write(&backup_path, format!("[{import}]")).unwrap();
        assert!(store.import_schema_v2(&import).is_err());
        assert!(store.restore_pre_v2_backup().is_err());
        assert_eq!(store.export_json().unwrap(), before_export);
        assert_eq!(fs::read(&path).unwrap(), before_file);

        let _ = fs::remove_file(backup_path);
        let _ = fs::remove_file(path);
    }

    #[test]
    fn exact_empty_store_backup_is_idempotent_and_restorable() {
        let path = std::env::temp_dir().join(format!(
            "auto_macro_clicker_empty_v2_backup_{}.json",
            uuid::Uuid::new_v4()
        ));
        let backup_path = path.with_extension("pre-v2.json");
        let empty_store = b"  \n";
        fs::write(&path, empty_store).unwrap();
        let store = open_windows_store(&path);
        let import = serde_json::to_string(&valid_windows_schema_v2_profile()).unwrap();

        store.import_schema_v2(&import).unwrap();
        assert_eq!(fs::read(&backup_path).unwrap(), empty_store);

        let mut second = valid_windows_schema_v2_profile();
        second["id"] = serde_json::json!("empty-store-second-v2");
        store
            .import_schema_v2(&serde_json::to_string(&second).unwrap())
            .unwrap();
        assert_eq!(fs::read(&backup_path).unwrap(), empty_store);

        let result = store.restore_pre_v2_backup().unwrap();
        assert_eq!(result.restored_profiles, 0);
        assert!(store.list().is_empty());
        assert_eq!(fs::read(&path).unwrap(), empty_store);

        let _ = fs::remove_file(backup_path);
        let _ = fs::remove_file(path);
    }

    #[test]
    fn existing_v2_store_without_backup_cannot_invent_pre_upgrade_recovery() {
        let path = std::env::temp_dir().join(format!(
            "auto_macro_clicker_v2_without_backup_{}.json",
            uuid::Uuid::new_v4()
        ));
        let backup_path = path.with_extension("pre-v2.json");
        let first = serde_json::to_string(&valid_windows_schema_v2_profile()).unwrap();
        fs::write(&path, format!("[{first}]")).unwrap();
        let store = open_windows_store(&path);
        let before_export = store.export_json().unwrap();
        let before_file = fs::read(&path).unwrap();
        let mut second = valid_windows_schema_v2_profile();
        second["id"] = serde_json::json!("copied-store-second-v2");

        let status = store.schema_v2_upgrade_status();
        assert!(status.store_uses_v2);
        assert!(!status.backup_available);
        let error = store
            .import_schema_v2(&serde_json::to_string(&second).unwrap())
            .unwrap_err()
            .to_string();

        assert!(error.contains("cannot be reconstructed"));
        assert!(!backup_path.exists());
        assert_eq!(store.export_json().unwrap(), before_export);
        assert_eq!(fs::read(&path).unwrap(), before_file);

        let _ = fs::remove_file(path);
    }

    #[test]
    fn failure_after_backup_keeps_the_active_store_and_known_good_copy() {
        let path = std::env::temp_dir().join(format!(
            "auto_macro_clicker_v2_after_backup_failure_{}.json",
            uuid::Uuid::new_v4()
        ));
        let backup_path = path.with_extension("pre-v2.json");
        let active_tmp = path.with_extension("json.tmp");
        let store = open_windows_store(&path);
        store
            .save(MacroProfile::empty("Before replacement"))
            .unwrap();
        let before_export = store.export_json().unwrap();
        let before_file = fs::read(&path).unwrap();
        fs::create_dir(&active_tmp).unwrap();

        let error = store
            .import_schema_v2(&serde_json::to_string(&valid_windows_schema_v2_profile()).unwrap())
            .unwrap_err()
            .to_string();

        assert!(error.contains("protected pre-v2 backup is available"));
        assert_eq!(fs::read(&backup_path).unwrap(), before_file);
        assert_eq!(fs::read(&path).unwrap(), before_file);
        assert_eq!(store.export_json().unwrap(), before_export);

        let _ = fs::remove_dir(active_tmp);
        let _ = fs::remove_file(backup_path);
        let _ = fs::remove_file(path);
    }

    #[test]
    fn interruption_during_store_replacement_is_retryable_and_never_commits_memory() {
        let path = std::env::temp_dir().join(format!(
            "auto_macro_clicker_v2_replacement_fault_{}.json",
            uuid::Uuid::new_v4()
        ));
        let backup_path = path.with_extension("pre-v2.json");
        let active_tmp = path.with_extension("json.tmp");
        let store = open_windows_store(&path);
        store
            .save(MacroProfile::empty("Before simulated crash"))
            .unwrap();
        let before_export = store.export_json().unwrap();
        let before_file = fs::read(&path).unwrap();
        let import = serde_json::to_string(&valid_windows_schema_v2_profile()).unwrap();

        let error = store
            .import_schema_v2_with_persist(&import, |path, entries| {
                let raw = serialize_entries(entries)?;
                atomic_write_with_before_replace(path, raw.as_bytes(), |_| {
                    bail!("simulated interruption before active-store replacement")
                })
            })
            .unwrap_err()
            .to_string();

        assert!(error.contains("could not replace the active store"));
        assert_eq!(fs::read(&backup_path).unwrap(), before_file);
        assert_eq!(fs::read(&path).unwrap(), before_file);
        assert_eq!(store.export_json().unwrap(), before_export);
        assert!(active_tmp.is_file());
        let reopened = open_windows_store(&path);
        assert_eq!(reopened.export_json().unwrap(), before_export);

        store.import_schema_v2(&import).unwrap();
        assert!(store.schema_v2_upgrade_status().store_uses_v2);

        let _ = fs::remove_file(active_tmp);
        let _ = fs::remove_file(backup_path);
        let _ = fs::remove_file(path);
    }

    #[test]
    fn restore_replaces_memory_and_disk_from_backup_without_consuming_it() {
        let path = std::env::temp_dir().join(format!(
            "auto_macro_clicker_v2_restore_{}.json",
            uuid::Uuid::new_v4()
        ));
        let backup_path = path.with_extension("pre-v2.json");
        let store = open_windows_store(&path);
        let original = store.save(MacroProfile::empty("Recover me")).unwrap();
        let pre_upgrade_file = fs::read(&path).unwrap();
        store
            .import_schema_v2(&serde_json::to_string(&valid_windows_schema_v2_profile()).unwrap())
            .unwrap();

        let result = store.restore_pre_v2_backup().unwrap();

        assert_eq!(result.restored_profiles, 1);
        assert_eq!(store.list()[0].id, original.id);
        assert_eq!(fs::read(&path).unwrap(), pre_upgrade_file);
        assert_eq!(fs::read(&backup_path).unwrap(), pre_upgrade_file);
        let status = store.schema_v2_upgrade_status();
        assert!(status.backup_available);
        assert!(!status.store_uses_v2);
        let reopened = open_windows_store(&path);
        assert_eq!(reopened.list()[0].id, original.id);

        let _ = fs::remove_file(backup_path);
        let _ = fs::remove_file(path);
    }

    #[test]
    fn backup_membership_covers_deleted_macros_and_unreadable_backups() {
        let path = std::env::temp_dir().join(format!(
            "auto_macro_clicker_v2_membership_{}.json",
            uuid::Uuid::new_v4()
        ));
        let backup_path = path.with_extension("pre-v2.json");
        let store = open_windows_store(&path);
        let original = store.save(MacroProfile::empty("Guarded")).unwrap();
        assert!(!store.pre_v2_backup_may_contain(&original.id));
        store
            .import_schema_v2(&serde_json::to_string(&valid_windows_schema_v2_profile()).unwrap())
            .unwrap();
        assert!(store.delete(&original.id).unwrap());

        assert!(store.pre_v2_backup_may_contain(&original.id));
        assert!(!store.pre_v2_backup_may_contain("another-macro"));
        fs::write(&backup_path, b"damaged").unwrap();
        assert!(store.pre_v2_backup_may_contain("another-macro"));

        let _ = fs::remove_file(backup_path);
        let _ = fs::remove_file(path);
    }

    #[test]
    fn list_import_entries_with_unknown_data_are_unreadable() {
        let path = std::env::temp_dir().join(format!(
            "auto_macro_clicker_unreadable_{}.json",
            uuid::Uuid::new_v4()
        ));
        let store = open_windows_store(&path);
        let mut entry = serde_json::to_value(MacroProfile::empty("Known")).unwrap();
        assert!(!store.is_unreadable_v1_entry(&entry.to_string()));
        entry["playback"]["futureMode"] = serde_json::json!("fast");
        assert!(store.is_unreadable_v1_entry(&entry.to_string()));
        assert!(store.is_unreadable_v1_entry("{}"));
        assert!(!store.is_unreadable_v1_entry(&valid_windows_schema_v2_profile().to_string()));
        let _ = fs::remove_file(path);
    }

    #[test]
    fn schema_v2_import_rejects_ids_already_present_in_supported_or_raw_entries() {
        let path = std::env::temp_dir().join(format!(
            "auto_macro_clicker_v2_collision_{}.json",
            uuid::Uuid::new_v4()
        ));
        let store = open_windows_store(&path);
        let supported = store.save(MacroProfile::empty("Existing v1")).unwrap();
        let mut colliding_supported = valid_windows_schema_v2_profile();
        colliding_supported["id"] = serde_json::json!(supported.id);
        let before_supported_collision = store.export_json().unwrap();
        let before_supported_file = fs::read(&path).unwrap();

        assert!(store
            .import_schema_v2(&serde_json::to_string(&colliding_supported).unwrap())
            .is_err());
        assert_eq!(store.export_json().unwrap(), before_supported_collision);
        assert_eq!(fs::read(&path).unwrap(), before_supported_file);

        let raw = serde_json::to_string(&valid_windows_schema_v2_profile()).unwrap();
        store.import_schema_v2(&raw).unwrap();
        let before_raw_collision = store.export_json().unwrap();
        let before_raw_file = fs::read(&path).unwrap();

        assert!(store.import_schema_v2(&raw).is_err());
        assert_eq!(store.export_json().unwrap(), before_raw_collision);
        assert_eq!(fs::read(&path).unwrap(), before_raw_file);
        let _ = fs::remove_file(path);
    }

    #[test]
    fn known_same_platform_v2_import_also_remains_inactive_until_activation() {
        let path = std::env::temp_dir().join(format!(
            "auto_macro_clicker_native_v2_import_{}.json",
            uuid::Uuid::new_v4()
        ));
        let store = open_windows_store(&path);
        let raw = serde_json::to_string(&valid_windows_schema_v2_profile()).unwrap();

        let summary = store.import_schema_v2(&raw).unwrap();

        assert_eq!(summary.platform, MacroPlatform::Windows);
        assert!(!summary.active);
        assert!(store.list().is_empty());
        assert!(store.export_json().unwrap().contains("imported-windows-v2"));
        let _ = fs::remove_file(path);
    }

    #[test]
    fn parsed_but_unregistrable_macos_hotkey_is_preserved_exactly_while_inactive() {
        let path = std::env::temp_dir().join(format!(
            "auto_macro_clicker_inactive_function_hotkey_{}.json",
            uuid::Uuid::new_v4()
        ));
        let backup_path = path.with_extension("pre-v2.json");
        let store = open_macos_store(&path);
        let mut profile = valid_schema_v2_profile();
        profile["id"] = serde_json::json!("inactive-function-hotkey");
        profile["trigger"] = serde_json::json!({
            "kind": "hotkey",
            "combo": "Function+F1"
        });
        let raw = serde_json::to_string(&profile).unwrap();

        let summary = store.import_schema_v2(&raw).unwrap();

        assert_eq!(summary.platform, MacroPlatform::Macos);
        assert!(!summary.active);
        assert!(store.list().is_empty());
        let inactive = store.list_inactive_schema_v2();
        assert_eq!(inactive.len(), 1);
        assert_eq!(
            store
                .export_inactive_schema_v2(&inactive[0].storage_key)
                .unwrap(),
            raw
        );
        let _ = fs::remove_file(path);
        let _ = fs::remove_file(backup_path);
    }

    #[test]
    fn every_rejected_v2_import_leaves_memory_and_disk_unchanged() {
        let path = std::env::temp_dir().join(format!(
            "auto_macro_clicker_rejected_v2_import_{}.json",
            uuid::Uuid::new_v4()
        ));
        let store = open_windows_store(&path);
        store
            .save(MacroProfile::empty("Before rejected imports"))
            .unwrap();
        let before_export = store.export_json().unwrap();
        let before_file = fs::read(&path).unwrap();

        let cases: &[(&str, &[&str], Value)] = &[
            ("platform", &["platform"], serde_json::json!("linux")),
            (
                "mixed target platform",
                &["target"],
                serde_json::json!({ "kind": "global", "platform": "windows" }),
            ),
            (
                "target",
                &["target", "kind"],
                serde_json::json!("foreground"),
            ),
            (
                "key",
                &["steps", "0", "key", "platform"],
                serde_json::json!("linux"),
            ),
            (
                "mixed key platform",
                &["steps", "0", "key"],
                serde_json::json!({
                    "platform": "windows",
                    "vk": 65,
                    "scanCode": 30,
                    "extended": false,
                    "label": "A"
                }),
            ),
            (
                "pointer space",
                &["steps", "1", "position", "space"],
                serde_json::json!("futureSpace"),
            ),
            (
                "scroll unit",
                &["steps", "2", "scroll", "unit"],
                serde_json::json!("degree"),
            ),
            ("step", &["steps", "1", "type"], serde_json::json!("drag")),
            (
                "trigger",
                &["trigger", "kind"],
                serde_json::json!("schedule"),
            ),
            (
                "gamepad button",
                &["trigger"],
                serde_json::json!({
                    "kind": "gamepadButton",
                    "device": null,
                    "button": "LaunchMissiles"
                }),
            ),
            (
                "durable identity",
                &["target", "bundleId"],
                serde_json::json!(""),
            ),
            (
                "numeric bound",
                &["playback", "repeatCount"],
                serde_json::json!(0),
            ),
            (
                "JSON-safe numeric bound",
                &["steps", "0", "delayMs"],
                serde_json::json!(9_007_199_254_740_992_u64),
            ),
            (
                "duplicate step id",
                &["steps", "3", "id"],
                serde_json::json!("step-key-down"),
            ),
            (
                "invalid timestamp ordering",
                &["updatedAt"],
                serde_json::json!("2026-08-18T00:00:00Z"),
            ),
            (
                "unknown top-level field",
                &["futureField"],
                serde_json::json!(true),
            ),
        ];

        for (label, path_segments, replacement) in cases {
            let mut rejected = valid_schema_v2_profile();
            set_json_path(&mut rejected, path_segments, replacement.clone());

            assert!(
                store
                    .import_schema_v2(&serde_json::to_string(&rejected).unwrap())
                    .is_err(),
                "{label} import unexpectedly succeeded"
            );
            assert_eq!(store.export_json().unwrap(), before_export, "{label}");
            assert_eq!(fs::read(&path).unwrap(), before_file, "{label}");
        }

        let mut unknown_nested = valid_schema_v2_profile();
        unknown_nested["steps"][2]["scroll"]["futureField"] = serde_json::json!(true);
        assert!(store
            .import_schema_v2(&serde_json::to_string(&unknown_nested).unwrap())
            .is_err());
        assert_eq!(store.export_json().unwrap(), before_export);
        assert_eq!(fs::read(&path).unwrap(), before_file);

        let mut missing_platform = valid_schema_v2_profile();
        missing_platform.as_object_mut().unwrap().remove("platform");
        assert!(store
            .import_schema_v2(&serde_json::to_string(&missing_platform).unwrap())
            .is_err());
        assert_eq!(store.export_json().unwrap(), before_export);
        assert_eq!(fs::read(&path).unwrap(), before_file);

        let mut missing_duration = valid_schema_v2_profile();
        missing_duration["playback"]
            .as_object_mut()
            .unwrap()
            .remove("durationMs");
        assert!(store
            .import_schema_v2(&serde_json::to_string(&missing_duration).unwrap())
            .is_err());
        assert_eq!(store.export_json().unwrap(), before_export);
        assert_eq!(fs::read(&path).unwrap(), before_file);

        let mut missing_gamepad_device = valid_schema_v2_profile();
        missing_gamepad_device["trigger"] = serde_json::json!({
            "kind": "gamepadButton",
            "button": "South"
        });
        assert!(store
            .import_schema_v2(&serde_json::to_string(&missing_gamepad_device).unwrap())
            .is_err());
        assert_eq!(store.export_json().unwrap(), before_export);
        assert_eq!(fs::read(&path).unwrap(), before_file);

        for malformed in ["{", "[]", "null"] {
            assert!(store.import_schema_v2(malformed).is_err());
            assert_eq!(store.export_json().unwrap(), before_export);
            assert_eq!(fs::read(&path).unwrap(), before_file);
        }

        let valid_raw = serde_json::to_string(&valid_schema_v2_profile()).unwrap();
        for duplicate in [
            valid_raw.replacen(
                "\"kind\":\"window\"",
                "\"kind\":\"future\",\"kind\":\"window\"",
                1,
            ),
            valid_raw.replacen(
                "\"kind\":\"window\",\"platform\":\"macos\"",
                "\"kind\":\"window\",\"platform\":\"visionos\",\"platform\":\"macos\"",
                1,
            ),
            valid_raw.replacen(
                "\"unit\":\"pixel\"",
                "\"unit\":\"degree\",\"unit\":\"pixel\"",
                1,
            ),
            valid_raw.replacen("\"schemaVersion\":2", "\"schemaVersion\":2.0", 1),
            valid_raw.replacen("\"repeatCount\":1", "\"repeatCount\":1e0", 1),
            valid_raw.replacen(
                "\"initialDelayMs\":0",
                "\"initialDelayMs\":9007199254740990.5",
                1,
            ),
            valid_raw
                .replacen(
                    "\"createdAt\":\"2026-08-19T00:00:00Z\"",
                    "\"createdAt\":\"2026-08-19T00:00:00.0009Z\"",
                    1,
                )
                .replacen(
                    "\"updatedAt\":\"2026-08-19T00:00:00Z\"",
                    "\"updatedAt\":\"2026-08-19T00:00:00.0008Z\"",
                    1,
                ),
        ] {
            assert!(store.import_schema_v2(&duplicate).is_err());
            assert_eq!(store.export_json().unwrap(), before_export);
            assert_eq!(fs::read(&path).unwrap(), before_file);
        }

        for version in [serde_json::json!(1), serde_json::json!(3)] {
            let mut wrong_version = valid_schema_v2_profile();
            wrong_version["schemaVersion"] = version;
            assert!(store
                .import_schema_v2(&serde_json::to_string(&wrong_version).unwrap())
                .is_err());
            assert_eq!(store.export_json().unwrap(), before_export);
            assert_eq!(fs::read(&path).unwrap(), before_file);
        }

        let _ = fs::remove_file(path);
    }

    #[test]
    fn store_written_by_1_1_0_keeps_every_timestamp_when_rewritten() {
        let path = std::env::temp_dir().join(format!(
            "macro-timestamp-store-{}.json",
            uuid::Uuid::new_v4()
        ));
        let fixture =
            include_str!("../tests/fixtures/schema-v1-store-1.1.0.json").replace("\r\n", "\n");
        let fixture = fixture.trim_end();
        fs::write(&path, fixture).unwrap();

        let store = open_windows_store(&path);
        assert_eq!(store.list().len(), 5);
        assert_eq!(store.export_json().unwrap(), fixture);

        let mut added = MacroProfile::empty("Added later");
        added.id = "added-later".into();
        store.save(added).unwrap();
        assert!(store.delete("added-later").unwrap());
        assert_eq!(fs::read_to_string(&path).unwrap(), fixture);

        fs::remove_file(path).unwrap();
    }

    #[test]
    fn preserves_v1_profile_with_loose_timestamp_without_hiding_valid_profiles() {
        let path = std::env::temp_dir().join(format!(
            "macro-loose-timestamp-{}.json",
            uuid::Uuid::new_v4()
        ));
        let mut loose = serde_json::to_value(MacroProfile::empty("Loose")).unwrap();
        loose["createdAt"] = serde_json::json!("2026-08-19 00:00:00 UTC");
        let valid = serde_json::to_value(MacroProfile::empty("Valid")).unwrap();
        fs::write(&path, serde_json::json!([loose, valid]).to_string()).unwrap();

        let store = open_windows_store(&path);
        let loaded = store.list();
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0].name, "Valid");

        store.save(loaded[0].clone()).unwrap();
        let stored: Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(stored[0], loose);

        fs::remove_file(path).unwrap();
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

        let before_failed_import = store.export_json().unwrap();
        let before_failed_file = fs::read(&path).unwrap();
        let import = serde_json::to_string(&valid_windows_schema_v2_profile()).unwrap();
        assert!(store.import_schema_v2(&import).is_err());
        assert_eq!(store.export_json().unwrap(), before_failed_import);
        assert_eq!(fs::read(&path).unwrap(), before_failed_file);

        assert!(store.delete(&original.id).is_err());
        assert_eq!(store.get(&original.id).unwrap().name, "Original");

        let reopened = open_windows_store(&path);
        assert_eq!(reopened.get(&original.id).unwrap().name, "Original");
        assert_eq!(reopened.export_json().unwrap(), before_failed_import);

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
        let fixture = include_str!("../tests/fixtures/schema-v1-u32-scan-code.json");
        fs::write(&path, fixture).unwrap();

        let store = open_windows_store(&path);
        assert_eq!(fs::read_to_string(&path).unwrap(), fixture);
        assert_eq!(store.list().len(), 1);
        assert_eq!(store.list()[0].name, "Valid");
        assert!(store.get("parent-u32-scan-code").is_none());

        store.save(MacroProfile::empty("New supported")).unwrap();
        let fixture_entries: Vec<Box<RawValue>> = serde_json::from_str(fixture).unwrap();
        let persisted_raw = fs::read_to_string(&path).unwrap();
        let persisted_entries: Vec<Box<RawValue>> = serde_json::from_str(&persisted_raw).unwrap();
        let preserved = persisted_entries
            .iter()
            .find(|raw| {
                serde_json::from_str::<Value>(raw.get()).unwrap()["id"] == "parent-u32-scan-code"
            })
            .unwrap();
        assert_eq!(preserved.get(), fixture_entries[0].get());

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
        let foreign = include_str!("../tests/fixtures/schema-v2-macos-profile.json").trim_end();
        fs::write(
            &path,
            format!(
                "[{},{foreign},{}]",
                serde_json::to_string(&first).unwrap(),
                serde_json::to_string(&second).unwrap()
            ),
        )
        .unwrap();

        let store = open_windows_store(&path);
        assert_eq!(store.list().len(), 2);
        assert!(store.get("macos-v2-boundaries").is_none());

        first.name = "Edited supported sibling".into();
        store.save(first).unwrap();
        assert!(store.delete("supported-second").unwrap());

        let persisted_raw = fs::read_to_string(&path).unwrap();
        let persisted: Vec<Box<RawValue>> = serde_json::from_str(&persisted_raw).unwrap();
        let persisted_foreign = persisted
            .iter()
            .find(|raw| {
                serde_json::from_str::<Value>(raw.get()).unwrap()["id"] == "macos-v2-boundaries"
            })
            .unwrap();
        assert_eq!(persisted_foreign.get(), foreign);
        assert_eq!(
            persisted
                .iter()
                .map(|raw| serde_json::from_str::<Value>(raw.get()).unwrap())
                .find(|value| value["id"] == "supported-first")
                .unwrap()["name"],
            "Edited supported sibling"
        );
        assert!(persisted
            .iter()
            .map(|raw| serde_json::from_str::<Value>(raw.get()).unwrap())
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

    #[test]
    fn a_mac_macro_can_be_saved_renamed_and_deleted_without_touching_other_entries() {
        let path = std::env::temp_dir().join(format!(
            "auto_macro_clicker_mac_save_{}.json",
            uuid::Uuid::new_v4()
        ));
        let windows = include_str!("../tests/fixtures/schema-v2-windows-profile.json").trim();
        let mac = include_str!("../tests/fixtures/schema-v2-macos-profile.json").trim();
        let store = open_macos_store(&path);
        store.import_schema_v2(windows).unwrap();
        store.import_schema_v2(mac).unwrap();

        // A store written before saving existed still opens and stays unchanged.
        let store = open_macos_store(&path);
        let opened = store
            .list_inactive_schema_v2()
            .into_iter()
            .find(|item| item.platform == MacroPlatform::Macos)
            .unwrap();
        assert_eq!(
            store
                .export_inactive_schema_v2(&opened.storage_key)
                .unwrap(),
            mac
        );

        let mut edited = store
            .inspect_inactive_schema_v2(&opened.storage_key)
            .unwrap();
        let created_at = edited.created_at.clone();
        edited.name = "Renamed".into();
        edited.created_at = "2030-01-01T00:00:00Z".into();
        edited.steps.truncate(1);
        let saved = store
            .save_macos_macro(&opened.storage_key, edited.clone())
            .unwrap();
        assert_ne!(saved.summary.storage_key, opened.storage_key);
        assert_eq!(saved.summary.name, "Renamed");
        assert_eq!(saved.profile.created_at, created_at);

        let reopened = open_macos_store(&path);
        assert_eq!(
            reopened
                .inspect_inactive_schema_v2(&saved.summary.storage_key)
                .unwrap(),
            saved.profile
        );
        let entries: Vec<Box<RawValue>> =
            serde_json::from_str(&reopened.export_json().unwrap()).unwrap();
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].get(), windows);

        // The old key names bytes that are gone, so an old editor cannot win.
        assert!(reopened
            .save_macos_macro(&opened.storage_key, edited.clone())
            .is_err());
        assert!(reopened.delete_macos_macro(&opened.storage_key).is_err());

        edited.id = "another".into();
        assert!(reopened
            .save_macos_macro(&saved.summary.storage_key, edited.clone())
            .is_err());
        edited.id = saved.profile.id.clone();
        edited.name = " ".into();
        assert!(reopened
            .save_macos_macro(&saved.summary.storage_key, edited)
            .is_err());
        let windows_key = reopened
            .list_inactive_schema_v2()
            .into_iter()
            .find(|item| item.platform == MacroPlatform::Windows)
            .unwrap()
            .storage_key;
        assert!(reopened.delete_macos_macro(&windows_key).is_err());
        assert!(open_windows_store(&path)
            .delete_macos_macro(&saved.summary.storage_key)
            .is_err());

        assert_eq!(
            reopened
                .delete_macos_macro(&saved.summary.storage_key)
                .unwrap(),
            saved.profile.id
        );
        let entries: Vec<Box<RawValue>> =
            serde_json::from_str(&open_macos_store(&path).export_json().unwrap()).unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].get(), windows);
        let _ = fs::remove_file(path.with_extension("pre-v2.json"));
        let _ = fs::remove_file(path);
    }
}
