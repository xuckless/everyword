//! Explicit auto-save lifecycle and local-first JSON vault storage.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use everyword_core::{Document, EditHistory, ModelPackId, StyleSet, model_pack_spec};

#[derive(Debug, thiserror::Error)]
pub enum VaultError {
    #[error("i/o error at {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error(transparent)]
    Document(#[from] everyword_core::CoreError),
    #[error("Invalid document: {0}")]
    InvalidDocument(String),
    #[error("serialization error: {0}")]
    Json(#[from] serde_json::Error),
}

/// Explicit auto-save lifecycle: one enum, no scattered `is_dirty` / `is_saving` booleans.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SaveState {
    Saved { revision: u64 },
    Dirty { revision: u64 },
    Saving { revision: u64 },
    Failed { revision: u64, reason: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SaveEvent {
    Edited,
    FlushStarted,
    FlushSucceeded { flushed_revision: u64 },
    FlushFailed { reason: String },
}

/// Pure transition function for the auto-save lifecycle.
/// Every `(SaveState, SaveEvent)` transition lives here; never mutate save flags elsewhere.
pub fn transition_save_state(state: SaveState, event: SaveEvent) -> SaveState {
    match (state, event) {
        (SaveState::Saved { revision } | SaveState::Dirty { revision }, SaveEvent::Edited) => {
            SaveState::Dirty {
                revision: revision.saturating_add(1),
            }
        }
        (SaveState::Saving { revision }, SaveEvent::Edited) => SaveState::Dirty {
            revision: revision.saturating_add(1),
        },
        (SaveState::Failed { revision, .. }, SaveEvent::Edited) => SaveState::Dirty {
            revision: revision.saturating_add(1),
        },

        (
            SaveState::Saved { revision }
            | SaveState::Dirty { revision }
            | SaveState::Failed { revision, .. },
            SaveEvent::FlushStarted,
        ) => SaveState::Saving { revision },
        (other @ SaveState::Saving { .. }, SaveEvent::FlushStarted) => other,

        (SaveState::Saving { revision }, SaveEvent::FlushSucceeded { flushed_revision }) => {
            if flushed_revision >= revision {
                SaveState::Saved { revision }
            } else {
                SaveState::Dirty { revision }
            }
        }
        (other, SaveEvent::FlushSucceeded { .. }) => other,

        (SaveState::Saving { revision }, SaveEvent::FlushFailed { reason }) => {
            SaveState::Failed { revision, reason }
        }
        (other, SaveEvent::FlushFailed { .. }) => other,
    }
}

/// A vault area: its subdirectory and the file suffix of its entries.
type VaultArea = (&'static str, &'static str);
const DOCUMENTS: VaultArea = ("documents", ".ewd.json");
const STYLES: VaultArea = ("styles", ".json");
const JOURNAL: VaultArea = ("journal", ".ewd.json");
const HISTORY: VaultArea = ("history", ".json");
const SNAPSHOTS: VaultArea = ("snapshots", ".json");
const DICTIONARY: VaultArea = ("dictionary", ".json");
const MODELS: VaultArea = ("models", "");

/// Local-first directory storing documents and the user's global style sets.
#[derive(Debug, Clone)]
pub struct Vault {
    root: PathBuf,
}

/// A fully written revision waiting for the editor to confirm it is still current.
pub struct PendingDocument {
    file: tempfile::NamedTempFile,
    path: PathBuf,
    /// The on-disk revision the staged document was based on (`None` for style sets): re-checked
    /// at commit so a save prepared against an older copy cannot overwrite a newer one.
    based_on: Option<u64>,
}

impl PendingDocument {
    pub fn commit(self) -> Result<PathBuf, VaultError> {
        if let Some(based_on) = self.based_on
            && Vault::file_revision(&self.path)?.unwrap_or(0) != based_on
        {
            return Err(VaultError::InvalidDocument(
                "This document was changed on disk by another copy; refusing to overwrite it. \
                 Use File → Export Document to keep this copy, then reopen the document."
                    .to_string(),
            ));
        }
        self.file.persist(&self.path).map_err(|e| VaultError::Io {
            path: self.path.clone(),
            source: e.error,
        })?;
        // The rename is only power-loss durable once the directory entry is synced too.
        if let Some(dir) = self.path.parent()
            && let Ok(dir) = fs::File::open(dir)
        {
            let _ = dir.sync_all();
        }
        Ok(self.path)
    }
}

impl Vault {
    pub fn open(root: impl Into<PathBuf>) -> Result<Self, VaultError> {
        let root = root.into();
        for (subdir, _) in [DOCUMENTS, STYLES, JOURNAL, HISTORY, SNAPSHOTS, DICTIONARY, MODELS] {
            let dir = root.join(subdir);
            fs::create_dir_all(&dir).map_err(|source| VaultError::Io { path: dir.clone(), source })?;
            // Sweep temp files a crash inside the prepare→commit window left behind — but only
            // stale ones: another live window/instance may have staged a temp seconds ago and
            // be about to commit it, and this process opens the vault again for every new
            // window while earlier windows are still saving.
            if let Ok(entries) = fs::read_dir(&dir) {
                for entry in entries.flatten() {
                    let name = entry.file_name();
                    // A future mtime (clock stepped back after staging) errors from
                    // `elapsed()`; unknown age reads as fresh — never sweep a live temp.
                    let fresh = entry.metadata().and_then(|m| m.modified()).is_ok_and(|t| match t.elapsed() {
                        Ok(age) => age < std::time::Duration::from_secs(60),
                        Err(_) => true,
                    });
                    if !fresh
                        && name.to_str().is_some_and(|n| n.starts_with(".tmp"))
                        && entry.path().is_file()
                    {
                        let _ = fs::remove_file(entry.path());
                    }
                }
            }
        }
        Ok(Self { root })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Where downloadable ONNX model packs live: `<root>/models/<pack>/<file>`. The packs
    /// are never bundled in the installer; this area is empty until a user installs one.
    pub fn model_pack_dir(&self, pack: ModelPackId) -> PathBuf {
        self.root.join(MODELS.0).join(pack.slug())
    }

    /// The weights file a pack installs (`models/<pack>/<file_name>` from the catalogue).
    pub fn model_pack_file(&self, pack: ModelPackId) -> PathBuf {
        self.model_pack_dir(pack).join(model_pack_spec(pack).file_name())
    }

    /// One installed pack file by its catalogue path (`models/<pack>/<path>`).
    pub fn model_pack_path(&self, pack: ModelPackId, relative: &str) -> PathBuf {
        self.model_pack_dir(pack).join(relative)
    }

    /// A pack is ready when every catalogue file is present at its exact size on
    /// disk — a half-downloaded or truncated pack never reads as installed.
    pub fn model_pack_ready(&self, pack: ModelPackId) -> bool {
        model_pack_spec(pack).files.iter().all(|file| {
            let path = self.model_pack_path(pack, file.path);
            fs::metadata(&path).is_ok_and(|m| m.is_file() && m.len() == file.size)
        })
    }

    /// Creates the pack's directory (where a downloaded pack is unpacked).
    pub fn ensure_model_pack_dir(&self, pack: ModelPackId) -> Result<PathBuf, VaultError> {
        let dir = self.model_pack_dir(pack);
        fs::create_dir_all(&dir).map_err(|source| VaultError::Io { path: dir.clone(), source })?;
        Ok(dir)
    }

    /// The user's taught words (names the checker stays silent about), persisted as one
    /// sorted JSON list in the dictionary area.
    pub fn save_user_words(&self, words: &[String]) -> Result<PathBuf, VaultError> {
        let path = self.entry_path(DICTIONARY, "user-words")?;
        // Never overwrite a dictionary that does not decode: the corrupt bytes are the
        // user's taught vocabulary until a human repairs them, not an empty list.
        if let Ok(bytes) = fs::read(&path)
            && serde_json::from_slice::<Vec<String>>(&bytes).is_err()
        {
            return Err(VaultError::InvalidDocument(
                "The saved user dictionary does not decode; refusing to overwrite it. \
                 Repair or remove <vault>/dictionary/user-words.json, then teach words again."
                    .to_string(),
            ));
        }
        Self::stage(path, &serde_json::to_vec_pretty(words)?)?.commit()
    }

    pub fn load_user_words(&self) -> Result<Vec<String>, VaultError> {
        let path = self.entry_path(DICTIONARY, "user-words")?;
        match fs::read(&path) {
            Ok(bytes) => Ok(serde_json::from_slice(&bytes)?),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
            Err(source) => Err(VaultError::Io { path, source }),
        }
    }

    /// Saves `doc`, bumping its `saved_revision` to the revision now on disk. A copy whose
    /// revision no longer matches the file's (another instance saved first) fails instead of
    /// silently overwriting the newer copy. A failed save restores the revision, so a transient
    /// error (disk full, a read-only vault) does not leave this copy looking like a stale one.
    pub fn save_document(&self, doc: &mut Document) -> Result<PathBuf, VaultError> {
        let revision_before = doc.saved_revision;
        let result = self.prepare_document(doc).and_then(PendingDocument::commit);
        if result.is_err() {
            doc.saved_revision = revision_before;
        }
        result
    }

    pub fn prepare_document(&self, doc: &mut Document) -> Result<PendingDocument, VaultError> {
        let path = self.entry_path(DOCUMENTS, &doc.id)?;
        let based_on = doc.saved_revision;
        if Self::file_revision(&path)?.unwrap_or(0) != based_on {
            return Err(VaultError::InvalidDocument(
                "This document was changed on disk by another copy; refusing to overwrite it. \
                 Use File → Export Document to keep this copy, then reopen the document."
                    .to_string(),
            ));
        }
        let next = based_on.checked_add(1).ok_or_else(|| {
            VaultError::InvalidDocument("saved revision overflowed; reopen the document from disk".to_string())
        })?;
        // Bump only for the staged bytes: if serialising or staging fails, the caller's
        // document keeps its on-disk revision, so a later save is not refused as stale.
        doc.saved_revision = next;
        let staged = Self::document_bytes(doc).and_then(|bytes| Self::stage(path.clone(), &bytes));
        match staged {
            Ok(mut pending) => {
                pending.based_on = Some(based_on);
                Ok(pending)
            }
            Err(e) => {
                doc.saved_revision = based_on;
                Err(e)
            }
        }
    }

    /// The `saved_revision` embedded in the document file at `path` (`None` when the file
    /// itself is absent). A file saved before the field existed reads as revision 0, but a
    /// present-but-invalid value (a string, a float) is an error: it must never silently
    /// read as the revision-0 a fresh copy is based on.
    fn file_revision(path: &Path) -> Result<Option<u64>, VaultError> {
        let bytes = match fs::read(path) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(source) => return Err(VaultError::Io { path: path.to_path_buf(), source }),
        };
        let value: serde_json::Value = serde_json::from_slice(&bytes).map_err(VaultError::Json)?;
        match value.get("saved_revision") {
            None => Ok(Some(0)),
            Some(v) => v.as_u64().map(Some).ok_or_else(|| {
                VaultError::InvalidDocument(format!(
                    "saved_revision in {} is not a revision number; refusing to guess",
                    path.display()
                ))
            }),
        }
    }

    /// Writes `bytes` fully to a synced temp file beside `path`; committing renames it over `path`,
    /// so a crash mid-write never leaves a truncated file behind.
    fn stage(path: PathBuf, bytes: &[u8]) -> Result<PendingDocument, VaultError> {
        let write = || -> std::io::Result<_> {
            let dir = path.parent().unwrap_or(Path::new("."));
            let mut file = tempfile::NamedTempFile::new_in(dir)?;
            file.write_all(bytes)?;
            file.as_file().sync_all()?;
            Ok(file)
        };
        let file = write().map_err(|source| VaultError::Io {
            path: path.clone(),
            source,
        })?;
        Ok(PendingDocument {
            file,
            path,
            based_on: None,
        })
    }

    pub fn document_bytes(doc: &Document) -> Result<Vec<u8>, VaultError> {
        Ok(serde_json::to_vec_pretty(doc)?)
    }

    pub fn decode_document(bytes: &[u8]) -> Result<Document, VaultError> {
        let mut document: Document = serde_json::from_slice(bytes)?;
        document.validate_for_editing()?;
        document.normalize_styles();
        Ok(document)
    }

    pub fn load_document(&self, id: &str) -> Result<Document, VaultError> {
        let path = self.entry_path(DOCUMENTS, id)?;
        let bytes = fs::read(&path).map_err(|source| VaultError::Io { path, source })?;
        Self::decode_document(&bytes)
    }

    /// The newest *valid* saved document: candidates newest-first, skipping any that fail to
    /// read, decode, validate, or whose embedded id disagrees with its filename — one corrupt
    /// newest file must not shadow every older document or brick recovery.
    pub fn latest_document(&self) -> Result<Option<Document>, VaultError> {
        let dir = self.root.join(DOCUMENTS.0);
        let entries = fs::read_dir(&dir).map_err(|source| VaultError::Io {
            path: dir.clone(),
            source,
        })?;
        let mut candidates: Vec<(std::time::SystemTime, String)> = Vec::new();
        for entry in entries.flatten() {
            let name = entry.file_name();
            let Some(id) = name.to_str().and_then(|n| n.strip_suffix(DOCUMENTS.1)) else {
                continue;
            };
            let Ok(metadata) = entry.metadata() else { continue };
            if metadata.is_file()
                && let Ok(modified) = metadata.modified()
            {
                candidates.push((modified, id.to_owned()));
            }
        }
        candidates.sort_by(|a, b| b.cmp(a));
        for (_, id) in candidates {
            if let Ok(document) = self.load_document(&id)
                && document.id == id
            {
                return Ok(Some(document));
            }
        }
        Ok(None)
    }

    pub fn save_style_set(&self, slug: &str, set: &StyleSet) -> Result<PathBuf, VaultError> {
        let path = self.entry_path(STYLES, slug)?;
        Self::stage(path, &serde_json::to_vec_pretty(set)?)?.commit()
    }

    pub fn load_style_set(&self, slug: &str) -> Result<StyleSet, VaultError> {
        let path = self.entry_path(STYLES, slug)?;
        let bytes = fs::read(&path).map_err(|source| VaultError::Io { path, source })?;
        Ok(serde_json::from_slice(&bytes)?)
    }

    /// Lists saved global style set slugs in sorted order.
    pub fn list_style_sets(&self) -> Result<Vec<String>, VaultError> {
        let dir = self.root.join(STYLES.0);
        let entries = fs::read_dir(&dir).map_err(|source| VaultError::Io {
            path: dir.clone(),
            source,
        })?;
        let mut slugs = Vec::new();
        for entry in entries {
            let entry = entry.map_err(|source| VaultError::Io {
                path: dir.clone(),
                source,
            })?;
            let path = entry.path();
            if path.is_file()
                && path.extension().and_then(|s| s.to_str()) == Some("json")
                && let Some(stem) = path.file_stem().and_then(|s| s.to_str())
            {
                slugs.push(stem.to_string());
            }
        }
        slugs.sort();
        Ok(slugs)
    }

    /// Default local vault path: `$HOME/.everyword`, or the temp folder's without a home. The web has
    /// no filesystem (its `temp_dir` panics), so no vault: the editor runs without one.
    pub fn default_root() -> Option<PathBuf> {
        if cfg!(target_family = "wasm") {
            return None;
        }
        // An empty HOME is no home (it would make the vault a relative `./.everyword` in the CWD).
        let home = ["HOME", "USERPROFILE"]
            .iter()
            .find_map(|k| std::env::var_os(k).filter(|v| !v.is_empty()))
            .map(PathBuf::from);
        Some(home.unwrap_or_else(std::env::temp_dir).join(".everyword"))
    }

    /// Path of entry `name` in vault area `(subdir, suffix)`; names that could escape the area
    /// (separators, drive colons, dot-only names) are rejected.
    fn entry_path(&self, (subdir, suffix): VaultArea, name: &str) -> Result<PathBuf, VaultError> {
        if name.trim().is_empty() || name.contains(['/', '\\', ':', '\0']) || name.chars().all(|c| c == '.') {
            return Err(VaultError::InvalidDocument(format!("Invalid vault name {name:?}")));
        }
        Ok(self.root.join(subdir).join(format!("{name}{suffix}")))
    }
}

/// Seconds since the Unix epoch (0 before it / on clock failure): snapshot and browser stamps.
fn now_unix() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// `YYYY-MM-DD HH:MM` in UTC for a Unix timestamp (civil-from-days; no clock dependencies).
pub fn format_unix(secs: u64) -> String {
    let days = (secs / 86_400) as i64;
    let tod = secs % 86_400;
    let (hour, minute) = (tod / 3_600, (tod % 3_600) / 60);
    // Howard Hinnant's civil_from_days, shifted so day 0 is 1970-01-01.
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if month <= 2 { y + 1 } else { y };
    format!("{year:04}-{month:02}-{day:02} {hour:02}:{minute:02}")
}

/// One named, restorable copy of a document in the vault's version history.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Snapshot {
    pub id: String,
    pub name: String,
    pub created_unix: u64,
    pub document: Document,
}

/// A snapshot's listing row: id, name, and creation time — everything the version
/// timeline shows, without building the embedded document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SnapshotHeader {
    pub id: String,
    pub name: String,
    pub created_unix: u64,
}

/// One row of the vault document browser: enough to list, search, and open a document
/// without loading its blocks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocumentInfo {
    pub id: String,
    pub title: String,
    pub tags: Vec<String>,
    pub folder: String,
    pub modified_unix: u64,
    pub saved_revision: u64,
    pub words: usize,
}

impl Vault {
    /// Writes the crash-recovery journal for `doc`: the latest edit before the debounced
    /// auto-save lands. Written on every edit (stage + atomic rename, like a save), cleared
    /// by the next successful save.
    pub fn write_journal(&self, doc: &Document) -> Result<PathBuf, VaultError> {
        let path = self.entry_path(JOURNAL, &doc.id)?;
        Self::stage(path, &Self::document_bytes(doc)?)?.commit()
    }

    pub fn clear_journal(&self, id: &str) -> Result<(), VaultError> {
        let path = self.entry_path(JOURNAL, id)?;
        match fs::remove_file(&path) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(source) => Err(VaultError::Io { path, source }),
        }
    }

    /// The journal copy of `id` when it is newer than the saved document (or no saved copy
    /// exists): the edits that were inside the auto-save debounce window when the app died.
    pub fn recoverable_document(&self, id: &str) -> Result<Option<Document>, VaultError> {
        let journal_path = self.entry_path(JOURNAL, id)?;
        let Ok(journal_bytes) = fs::read(&journal_path) else {
            return Ok(None);
        };
        let journal = Self::decode_document(&journal_bytes)?;
        if journal.id != id {
            return Ok(None);
        }
        let saved_path = self.entry_path(DOCUMENTS, id)?;
        // Revisions settle it before clocks do: a save that committed after this journal
        // was written carries a higher revision, and mtimes can tie (or a journal-clear
        // can fail) — the stale journal must not resurrect over the newer save.
        let newer = match Self::file_revision(&saved_path)? {
            None => true,
            Some(s) if journal.saved_revision < s => false,
            Some(s) if journal.saved_revision > s => true,
            Some(_) => {
                let journal_mtime = fs::metadata(&journal_path).and_then(|m| m.modified()).ok();
                let saved_mtime = fs::metadata(&saved_path).and_then(|m| m.modified()).ok();
                match (journal_mtime, saved_mtime) {
                    (Some(j), Some(s)) => j >= s,
                    (Some(_), None) => true,
                    _ => false,
                }
            }
        };
        Ok(newer.then_some(journal))
    }

    /// The document to reopen on launch: the most recently *active* one (saved copy or its
    /// newer journal), including a never-saved document whose journal is all that survived a
    /// crash inside the first autosave debounce. Journal-only documents are invisible to
    /// `latest_document`, which is why this walks both directories instead.
    pub fn resume_document(&self) -> Result<Option<Document>, VaultError> {
        fn mtime(path: &Path) -> std::time::SystemTime {
            fs::metadata(path)
                .and_then(|m| m.modified())
                .unwrap_or(std::time::SystemTime::UNIX_EPOCH)
        }
        // Activity stamp, then journal-backed: at equal stamps (coarse fs timestamps) the
        // candidate carrying unsaved crashed edits beats a merely-saved one.
        let mut best: Option<(std::time::SystemTime, bool, Document)> = None;
        let consider = |activity: std::time::SystemTime,
                            from_journal: bool,
                            doc: Document,
                            best: &mut Option<(std::time::SystemTime, bool, Document)>| {
            if best.as_ref().is_none_or(|(a, j, _)| (activity, from_journal) >= (*a, *j)) {
                *best = Some((activity, from_journal, doc));
            }
        };
        let mut saved_ids: std::collections::HashSet<String> = std::collections::HashSet::new();
        for info in self.list_documents()? {
            saved_ids.insert(info.id.clone());
            let doc_path = self.entry_path(DOCUMENTS, &info.id)?;
            let mut activity = mtime(&doc_path);
            let mut doc = self.load_document(&info.id)?;
            let mut from_journal = false;
            if let Ok(Some(journal)) = self.recoverable_document(&info.id) {
                if let Ok(journal_path) = self.entry_path(JOURNAL, &info.id) {
                    activity = activity.max(mtime(&journal_path));
                }
                doc = journal;
                from_journal = true;
            }
            consider(activity, from_journal, doc, &mut best);
        }
        // Journals with no saved copy: the session's edits exist only here.
        let journal_dir = self.root.join(JOURNAL.0);
        if let Ok(entries) = fs::read_dir(&journal_dir) {
            for entry in entries.flatten() {
                let Some(id) = entry
                    .file_name()
                    .to_str()
                    .and_then(|n| n.strip_suffix(JOURNAL.1))
                    .map(str::to_string)
                else {
                    continue;
                };
                if saved_ids.contains(&id) {
                    continue;
                }
                if let Ok(Some(doc)) = self.recoverable_document(&id) {
                    consider(mtime(&entry.path()), true, doc, &mut best);
                }
            }
        }
        Ok(best.map(|(_, _, doc)| doc))
    }

    /// Persists the undo/redo log for `id` so it survives closing and reopening the app.
    pub fn save_history(&self, id: &str, history: &EditHistory) -> Result<PathBuf, VaultError> {
        let path = self.entry_path(HISTORY, id)?;
        Self::stage(path, &serde_json::to_vec(history)?)?.commit()
    }

    pub fn load_history(&self, id: &str) -> Result<Option<EditHistory>, VaultError> {
        let path = self.entry_path(HISTORY, id)?;
        match fs::read(&path) {
            Ok(bytes) => Ok(Some(serde_json::from_slice(&bytes)?)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(source) => Err(VaultError::Io { path, source }),
        }
    }

    /// Takes a named snapshot of `doc` into the version history (newest first when listed).
    pub fn create_snapshot(&self, doc: &Document, name: impl Into<String>) -> Result<Snapshot, VaultError> {
        let created_unix = now_unix();
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let id = format!("{stamp:020}");
        let snapshot = Snapshot { id: id.clone(), name: name.into(), created_unix, document: doc.clone() };
        let path = self.entry_path(SNAPSHOTS, &format!("{}--{id}", doc.id))?;
        Self::stage(path, &serde_json::to_vec_pretty(&snapshot)?)?.commit()?;
        Ok(snapshot)
    }

    /// Snapshot headers for `doc_id`, newest first (the version-history timeline order).
    pub fn list_snapshots(&self, doc_id: &str) -> Result<Vec<Snapshot>, VaultError> {
        let dir = self.root.join(SNAPSHOTS.0);
        let prefix = format!("{doc_id}--");
        let mut out = Vec::new();
        if let Ok(entries) = fs::read_dir(&dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                let Some(name) = path.file_name().and_then(|n| n.to_str()).map(str::to_string) else { continue };
                if !name.starts_with(&prefix) || !name.ends_with(".json") {
                    continue;
                }
                if let Ok(bytes) = fs::read(&path)
                    && let Ok(snapshot) = serde_json::from_slice::<Snapshot>(&bytes)
                    && snapshot.document.id == doc_id
                {
                    out.push(snapshot);
                }
            }
        }
        // Newest first; same-second snapshots keep creation order by id suffix descending.
        out.sort_by(|a, b| b.created_unix.cmp(&a.created_unix).then_with(|| b.id.cmp(&a.id)));
        Ok(out)
    }

    /// Snapshot headers for `doc_id`, newest first — the timeline's data source. Parses
    /// only id/name/created_unix (plus the embedded document's id for the mismatch check),
    /// so listing never builds each snapshot's full document.
    pub fn list_snapshot_headers(&self, doc_id: &str) -> Result<Vec<SnapshotHeader>, VaultError> {
        #[derive(serde::Deserialize)]
        struct HeaderDocRef {
            id: String,
        }
        #[derive(serde::Deserialize)]
        struct SnapshotHeaderFile {
            id: String,
            name: String,
            created_unix: u64,
            document: HeaderDocRef,
        }
        let dir = self.root.join(SNAPSHOTS.0);
        let prefix = format!("{doc_id}--");
        let mut out = Vec::new();
        if let Ok(entries) = fs::read_dir(&dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                let Some(name) = path.file_name().and_then(|n| n.to_str()).map(str::to_string) else { continue };
                if !name.starts_with(&prefix) || !name.ends_with(".json") {
                    continue;
                }
                if let Ok(bytes) = fs::read(&path)
                    && let Ok(header) = serde_json::from_slice::<SnapshotHeaderFile>(&bytes)
                    && header.document.id == doc_id
                {
                    out.push(SnapshotHeader { id: header.id, name: header.name, created_unix: header.created_unix });
                }
            }
        }
        out.sort_by(|a, b| b.created_unix.cmp(&a.created_unix).then_with(|| b.id.cmp(&a.id)));
        Ok(out)
    }

    pub fn load_snapshot(&self, doc_id: &str, snapshot_id: &str) -> Result<Snapshot, VaultError> {
        let path = self.entry_path(SNAPSHOTS, &format!("{doc_id}--{snapshot_id}"))?;
        let bytes = fs::read(&path).map_err(|source| VaultError::Io { path: path.clone(), source })?;
        Ok(serde_json::from_slice(&bytes)?)
    }

    pub fn delete_snapshot(&self, doc_id: &str, snapshot_id: &str) -> Result<(), VaultError> {
        let path = self.entry_path(SNAPSHOTS, &format!("{doc_id}--{snapshot_id}"))?;
        match fs::remove_file(&path) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(source) => Err(VaultError::Io { path, source }),
        }
    }

    /// Every valid document in the vault, newest first — the browser's data source. Corrupt
    /// or id-mismatched files are skipped, exactly as in `latest_document`.
    pub fn list_documents(&self) -> Result<Vec<DocumentInfo>, VaultError> {
        let dir = self.root.join(DOCUMENTS.0);
        let entries = fs::read_dir(&dir).map_err(|source| VaultError::Io { path: dir.clone(), source })?;
        let mut infos = Vec::new();
        for entry in entries.flatten() {
            let name = entry.file_name();
            let Some(id) = name.to_str().and_then(|n| n.strip_suffix(DOCUMENTS.1)).map(str::to_string) else { continue };
            let Ok(document) = self.load_document(&id) else { continue };
            if document.id != id {
                continue;
            }
            let modified_unix = entry
                .metadata()
                .and_then(|m| m.modified())
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map_or(0, |d| d.as_secs());
            infos.push(DocumentInfo {
                title: document.title.clone(),
                tags: document.tags.clone(),
                folder: document.folder.clone(),
                saved_revision: document.saved_revision,
                words: document.word_and_char_count().0,
                modified_unix,
                id,
            });
        }
        infos.sort_by(|a, b| b.modified_unix.cmp(&a.modified_unix).then_with(|| a.title.cmp(&b.title)));
        Ok(infos)
    }
}

/// Pure vault-browser filter: case-insensitive substring over title/id/tags/folder (the `query`),
/// plus optional exact tag and folder matches. Empty everything lists all, newest first
/// (callers pass `list_documents` output, already sorted).
pub fn browser_filter<'a>(infos: &'a [DocumentInfo], query: &str, tag: Option<&str>, folder: Option<&str>) -> Vec<&'a DocumentInfo> {
    let q = query.trim().to_ascii_lowercase();
    infos
        .iter()
        .filter(|info| {
            let text_ok = q.is_empty()
                || info.title.to_ascii_lowercase().contains(&q)
                || info.id.to_ascii_lowercase().contains(&q)
                || info.folder.to_ascii_lowercase().contains(&q)
                || info.tags.iter().any(|t| t.to_ascii_lowercase().contains(&q));
            let tag_ok = tag.is_none_or(|t| info.tags.iter().any(|x| x == t));
            let folder_ok = folder.is_none_or(|f| info.folder == f);
            text_ok && tag_ok && folder_ok
        })
        .collect()
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn save_state_transition_table() {
        let cases = [
            (
                "edit from saved marks dirty",
                SaveState::Saved { revision: 1 },
                SaveEvent::Edited,
                SaveState::Dirty { revision: 2 },
            ),
            (
                "flush from dirty enters saving",
                SaveState::Dirty { revision: 2 },
                SaveEvent::FlushStarted,
                SaveState::Saving { revision: 2 },
            ),
            (
                "matching flush completion marks saved",
                SaveState::Saving { revision: 2 },
                SaveEvent::FlushSucceeded {
                    flushed_revision: 2,
                },
                SaveState::Saved { revision: 2 },
            ),
            (
                "stale flush completion keeps dirty",
                SaveState::Saving { revision: 3 },
                SaveEvent::FlushSucceeded {
                    flushed_revision: 2,
                },
                SaveState::Dirty { revision: 3 },
            ),
            (
                "edit while saving bumps revision to dirty",
                SaveState::Saving { revision: 2 },
                SaveEvent::Edited,
                SaveState::Dirty { revision: 3 },
            ),
            (
                "flush failure records reason",
                SaveState::Saving { revision: 2 },
                SaveEvent::FlushFailed {
                    reason: "disk full".to_string(),
                },
                SaveState::Failed {
                    revision: 2,
                    reason: "disk full".to_string(),
                },
            ),
            (
                "explicit save of an unchanged document can report an I/O error",
                SaveState::Saved { revision: 2 },
                SaveEvent::FlushStarted,
                SaveState::Saving { revision: 2 },
            ),
            (
                "revision saturates at u64::MAX instead of wrapping or panicking",
                SaveState::Saved { revision: u64::MAX },
                SaveEvent::Edited,
                SaveState::Dirty { revision: u64::MAX },
            ),
            (
                "edit while saving at u64::MAX saturates too",
                SaveState::Saving { revision: u64::MAX },
                SaveEvent::Edited,
                SaveState::Dirty { revision: u64::MAX },
            ),
        ];

        for (name, start, event, expected) in cases {
            assert_eq!(
                transition_save_state(start, event),
                expected,
                "case: {name}"
            );
        }
    }

    #[test]
    fn recovery_ignores_uncommitted_revisions() -> Result<(), VaultError> {
        let temp = tempfile::tempdir().map_err(|source| VaultError::Io {
            path: std::env::temp_dir(),
            source,
        })?;
        let vault = Vault::open(temp.path())?;
        assert_eq!(vault.latest_document()?, None);
        let mut doc = Document::sample_assignment();
        vault.save_document(&mut doc)?;
        let original = doc.clone();
        doc.title = "Next revision".into();
        let pending = vault.prepare_document(&mut doc)?;
        assert_eq!(vault.latest_document()?, Some(original));
        pending.commit()?;
        assert_eq!(vault.latest_document()?, Some(doc.clone()));
        doc.id = "../outside".into();
        assert!(vault.save_document(&mut doc).is_err());
        Ok(())
    }

    #[test]
    fn vault_round_trips_document_and_style_set() -> Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let vault = Vault::open(dir.path())?;

        let mut doc = Document::sample_assignment();
        vault.save_document(&mut doc)?;
        let loaded = vault.load_document(&doc.id)?;
        assert_eq!(loaded, doc);

        let set = StyleSet::assignment_qa_preset();
        vault.save_style_set("assignment-qa", &set)?;
        let loaded_set = vault.load_style_set("assignment-qa")?;
        assert_eq!(loaded_set, set);
        assert_eq!(vault.list_style_sets()?, vec!["assignment-qa".to_string()]);
        Ok(())
    }

    #[test]
    fn entry_names_cannot_escape_the_vault() -> Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let vault = Vault::open(dir.path())?;
        let set = StyleSet::default_presets();
        let cases = [
            ("parent traversal", "../escape", false),
            ("absolute", "/tmp/x", false),
            ("windows separator", "a\\b", false),
            ("drive colon", "c:x", false),
            ("dot only", "..", false),
            ("empty", "", false),
            ("plain slug", "my-set", true),
        ];
        for (name, slug, ok) in cases {
            assert_eq!(vault.save_style_set(slug, &set).is_ok(), ok, "style set: {name}");
            let mut doc = Document::sample_assignment();
            doc.id = slug.to_string();
            assert_eq!(vault.save_document(&mut doc).is_ok(), ok, "document: {name}");
        }
        Ok(())
    }

    #[test]
    fn latest_document_skips_corrupt_and_mismatched_newest() -> Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let vault = Vault::open(dir.path())?;
        let mut older = Document::sample_assignment();
        vault.save_document(&mut older)?;
        let mut newer = Document::sample_assignment();
        newer.id = "newer-doc".into();
        vault.save_document(&mut newer)?;
        // Pin mtimes explicitly: filesystems with coarse timestamps would otherwise tie.
        let bump = |path: &std::path::Path, secs: u64| -> Result<(), Box<dyn std::error::Error>> {
            let f = std::fs::OpenOptions::new().write(true).open(path)?;
            let t = std::time::SystemTime::now() + std::time::Duration::from_secs(secs);
            f.set_times(std::fs::FileTimes::new().set_modified(t))?;
            Ok(())
        };
        bump(&dir.path().join("documents/newer-doc.ewd.json"), 60)?;
        assert_eq!(vault.latest_document()?, Some(newer.clone()));

        // Corrupt the newest file: recovery falls back to the older valid document.
        std::fs::write(dir.path().join("documents/newer-doc.ewd.json"), b"{ truncated")?;
        assert_eq!(vault.latest_document()?, Some(older.clone()));

        // A file whose embedded id disagrees with its filename is skipped too.
        let mut impostor = newer.clone();
        impostor.saved_revision = 41;
        std::fs::write(dir.path().join("documents/zz-impostor.ewd.json"), Vault::document_bytes(&impostor)?)?;
        bump(&dir.path().join("documents/zz-impostor.ewd.json"), 120)?;
        assert_eq!(vault.latest_document()?, Some(older));
        Ok(())
    }

    #[test]
    fn stale_copy_cannot_overwrite_a_newer_save() -> Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let vault = Vault::open(dir.path())?;
        let mut doc = Document::sample_assignment();
        vault.save_document(&mut doc)?;
        // Two copies loaded at revision 1; the first save wins, the second refuses loudly.
        let mut copy_a = vault.load_document(&doc.id)?;
        let mut copy_b = copy_a.clone();
        copy_a.title = "A wins".into();
        vault.save_document(&mut copy_a)?;
        copy_b.title = "B loses".into();
        assert!(matches!(vault.save_document(&mut copy_b), Err(VaultError::InvalidDocument(_))));
        assert_eq!(vault.load_document(&doc.id)?.title, "A wins");
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn a_failed_save_restores_the_revision_instead_of_blocking_later_saves() -> Result<(), Box<dyn std::error::Error>> {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = tempfile::tempdir()?;
        let vault = Vault::open(dir.path())?;
        let mut doc = Document::sample_assignment();
        vault.save_document(&mut doc)?;
        let saved = doc.saved_revision;

        // Make the documents directory unwritable so staging the next save fails.
        let documents = dir.path().join("documents");
        let original = fs::metadata(&documents)?.permissions();
        let mut closed = original.clone();
        closed.set_mode(0o500);
        fs::set_permissions(&documents, closed)?;
        // Permission bits do not bind for root; skip rather than assert a failure never happens.
        let binds = fs::write(documents.join(".probe"), b"x").is_err();
        let _ = fs::remove_file(documents.join(".probe"));

        doc.title = "Could not save".into();
        let result = vault.save_document(&mut doc);
        fs::set_permissions(&documents, original)?;
        if binds {
            assert!(result.is_err(), "an unwritable vault fails the save");
            assert_eq!(doc.saved_revision, saved, "a failed save leaves the revision alone");
        }
        // Whether the first attempt failed or not, the same copy must save once the vault is
        // writable again: a bumped revision would be refused as a stale copy forever.
        vault.save_document(&mut doc)?;
        assert_eq!(vault.load_document(&doc.id)?.title, "Could not save");
        Ok(())
    }

    #[test]
    fn open_keeps_fresh_temp_files() -> Result<(), Box<dyn std::error::Error>> {
        // A temp staged seconds ago may belong to a live window about to commit it (this
        // process reopens the vault per new window), so only stale temps are swept.
        let dir = tempfile::tempdir()?;
        let vault = Vault::open(dir.path())?;
        let fresh = dir.path().join("documents/.tmpAbC123");
        std::fs::write(&fresh, b"half-written")?;
        // A clock stepped backwards after staging puts the temp's mtime in the future:
        // `elapsed()` errors there, and unknown age must read as fresh, not stale.
        let future = dir.path().join("documents/.tmpFuture");
        std::fs::write(&future, b"half-written")?;
        let f = std::fs::OpenOptions::new().write(true).open(&future)?;
        f.set_times(std::fs::FileTimes::new().set_modified(
            std::time::SystemTime::now() + std::time::Duration::from_secs(3600),
        ))?;
        drop(f);
        let keep = dir.path().join("documents/keep.ewd.json");
        std::fs::write(&keep, b"{}")?;
        drop(vault);
        let _ = Vault::open(dir.path())?;
        assert!(fresh.exists(), "fresh temp kept for its live owner");
        assert!(future.exists(), "future-mtime temp kept: unknown age is not stale");
        assert!(keep.exists(), "real entries kept");
        Ok(())
    }

    #[test]
    fn corrupt_user_dictionary_is_surfaced_and_never_overwritten() -> Result<(), Box<dyn std::error::Error>> {
        // A truncated/hand-edited dictionary used to decode as an empty list, and the next
        // learned word then saved a one-word list over the whole taught vocabulary.
        let dir = tempfile::tempdir()?;
        let vault = Vault::open(dir.path())?;
        let path = vault.entry_path(DICTIONARY, "user-words")?;
        std::fs::write(&path, b"[\"zorblax\", \"xuck")?;
        assert!(matches!(vault.load_user_words(), Err(VaultError::Json(_))), "corrupt dictionary is an error, not an empty list");
        assert!(vault.save_user_words(&["new-word".to_string()]).is_err(), "saving must not overwrite the corrupt file");
        assert_eq!(std::fs::read(&path)?, b"[\"zorblax\", \"xuck", "the corrupt file survives untouched");
        // A corrupt history file surfaces the same way instead of reading as "no history".
        let history_path = vault.entry_path(HISTORY, "some-doc")?;
        std::fs::write(&history_path, b"{ truncated")?;
        assert!(matches!(vault.load_history("some-doc"), Err(VaultError::Json(_))));
        Ok(())
    }

    #[test]
    fn resume_prefers_the_most_recently_active_document() -> Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let vault = Vault::open(dir.path())?;
        let mut a = Document::new("a", "A", StyleSet::default_presets());
        a.push_paragraph("body", "saved a")?;
        vault.save_document(&mut a)?;
        let mut b = Document::new("b", "B", StyleSet::default_presets());
        b.push_paragraph("body", "saved b")?;
        vault.save_document(&mut b)?;
        // Session edits to A live only in its journal (crash inside the debounce window);
        // B was saved after, so B is the newest *saved* — but A was active after its save.
        let mut a_journal = a.clone();
        let first = a_journal.blocks[0].id;
        a_journal.replace_range(first, 0..usize::MAX, "crashed a edits")?;
        vault.write_journal(&a_journal)?;
        let resumed = vault.resume_document()?;
        assert!(resumed.is_some(), "a resumable document");
        if let Some(resumed) = resumed {
            assert_eq!(resumed.blocks[0].plain_text(), "crashed a edits", "journal copy of A resumes");
        }

        // A never-saved document exists only as a journal and must still resume.
        let mut fresh = Document::new("fresh", "Fresh", StyleSet::default_presets());
        fresh.push_paragraph("body", "never saved")?;
        vault.write_journal(&fresh)?;
        let resumed = vault.resume_document()?;
        assert!(resumed.is_some(), "a resumable document");
        if let Some(resumed) = resumed {
            assert_eq!(resumed.id, "fresh", "journal-only document resumes");
        }
        Ok(())
    }

    #[test]
    fn decoding_repairs_orphaned_styles() -> Result<(), VaultError> {
        let mut doc = Document::sample_assignment();
        doc.blocks[1].style = everyword_core::StyleId::new("deleted-elsewhere");
        let loaded = Vault::decode_document(&Vault::document_bytes(&doc)?)?;
        assert_eq!(loaded.blocks[1].style.as_str(), "body");
        Ok(())
    }

    #[test]
    fn journal_recovers_edits_newer_than_the_save() -> Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let vault = Vault::open(dir.path())?;
        let mut doc = Document::sample_assignment();
        vault.save_document(&mut doc)?;
        assert_eq!(vault.recoverable_document(&doc.id)?, None, "clean save has no journal");
        // An edit made inside the debounce window, then a crash: the journal is newer.
        let mut edited = doc.clone();
        edited.title = "Typed just before the crash".into();
        std::thread::sleep(std::time::Duration::from_millis(10));
        vault.write_journal(&edited)?;
        let recovered = vault.recoverable_document(&doc.id)?.ok_or("journal recovered")?;
        assert_eq!(recovered.title, "Typed just before the crash");
        // The next successful save clears the journal.
        vault.save_document(&mut edited)?;
        vault.clear_journal(&edited.id)?;
        assert_eq!(vault.recoverable_document(&doc.id)?, None);
        Ok(())
    }

    #[test]
    fn stale_journal_does_not_resurrect_over_a_newer_save() -> Result<(), Box<dyn std::error::Error>> {
        // A save that commits after the journal was written wins over the journal even when
        // both files share an mtime (coarse fs timestamps) and the journal-clear never ran:
        // the saved file's higher revision settles it, not the clock.
        let dir = tempfile::tempdir()?;
        let vault = Vault::open(dir.path())?;
        let mut doc = Document::sample_assignment();
        vault.save_document(&mut doc)?;
        let mut edited = doc.clone();
        edited.title = "Journalled edits".into();
        vault.write_journal(&edited)?;
        // The same edits then save successfully (revision bumps), but the journal file is
        // left behind — the crash/failed-clear window recoverable_document must survive.
        vault.save_document(&mut edited)?;
        let pin = |path: &std::path::Path| -> Result<(), Box<dyn std::error::Error>> {
            let f = std::fs::OpenOptions::new().write(true).open(path)?;
            f.set_times(std::fs::FileTimes::new().set_modified(std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000)))?;
            Ok(())
        };
        pin(&dir.path().join("journal").join(format!("{}.ewd.json", doc.id)))?;
        pin(&dir.path().join("documents").join(format!("{}.ewd.json", doc.id)))?;
        assert_eq!(vault.recoverable_document(&doc.id)?, None, "the newer save beats the stale journal");
        Ok(())
    }

    #[test]
    fn invalid_saved_revision_on_disk_refuses_the_save() -> Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let vault = Vault::open(dir.path())?;
        let mut doc = Document::sample_assignment();
        // A present-but-invalid revision (string, not a number) is not revision 0: a fresh
        // copy based on 0 must not silently overwrite whatever is on disk.
        let path = dir.path().join("documents").join(format!("{}.ewd.json", doc.id));
        std::fs::write(&path, br#"{"saved_revision": "five"}"#)?;
        assert!(matches!(vault.save_document(&mut doc), Err(VaultError::InvalidDocument(_))));
        assert_eq!(std::fs::read(&path)?, br#"{"saved_revision": "five"}"#);
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn a_failed_prepare_leaves_the_callers_revision_alone() -> Result<(), Box<dyn std::error::Error>> {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = tempfile::tempdir()?;
        let vault = Vault::open(dir.path())?;
        let mut doc = Document::sample_assignment();
        vault.save_document(&mut doc)?;
        let saved = doc.saved_revision;
        let documents = dir.path().join("documents");
        let original = fs::metadata(&documents)?.permissions();
        let mut closed = original.clone();
        closed.set_mode(0o500);
        fs::set_permissions(&documents, closed)?;
        let binds = fs::write(documents.join(".probe"), b"x").is_err();
        let _ = fs::remove_file(documents.join(".probe"));
        doc.title = "Prepare must fail".into();
        let result = vault.prepare_document(&mut doc);
        fs::set_permissions(&documents, original)?;
        if binds {
            assert!(result.is_err(), "staging into a read-only vault fails");
            assert_eq!(doc.saved_revision, saved, "a failed prepare must not bump the caller's revision");
        }
        Ok(())
    }

    #[test]
    fn history_survives_a_round_trip() -> Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let vault = Vault::open(dir.path())?;
        use everyword_core::EditGroup;
        let mut history = EditHistory::new(10);
        let d0 = Document::sample_assignment();
        let mut d1 = d0.clone();
        d1.title = "After one edit".into();
        history.record(d0.clone(), EditGroup::Discrete);
        vault.save_history(&d0.id, &history)?;
        let mut loaded = vault.load_history(&d0.id)?.ok_or("history loads")?;
        assert!(loaded.can_undo());
        assert_eq!(loaded.undo(d1.clone()), Some(d0));
        assert!(vault.load_history("never-saved")?.is_none());
        Ok(())
    }

    #[test]
    fn snapshots_list_newest_first_and_restore() -> Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let vault = Vault::open(dir.path())?;
        let mut doc = Document::sample_assignment();
        vault.save_document(&mut doc)?;
        let first = vault.create_snapshot(&doc, "before rewrite")?;
        doc.title = "Rewritten".into();
        let second = vault.create_snapshot(&doc, "after rewrite")?;
        let listed = vault.list_snapshots(&doc.id)?;
        assert_eq!(listed.len(), 2);
        assert_eq!(listed[0].id, second.id, "newest first");
        assert_eq!(listed[0].name, "after rewrite");
        assert_eq!(vault.load_snapshot(&doc.id, &first.id)?.document.title, "CS 101 — Assignment 1");
        vault.delete_snapshot(&doc.id, &second.id)?;
        assert_eq!(vault.list_snapshots(&doc.id)?.len(), 1);

        // Header listing reads id/name/time without building the embedded document: a
        // snapshot whose document payload is not a real Document still lists by header.
        let header_path = dir.path().join("snapshots").join(format!("{}--99999999999999999999.json", doc.id));
        std::fs::write(
            &header_path,
            format!(
                r#"{{"id":"99999999999999999999","name":"header only","created_unix":9999999999,"document":{{"id":"{}","blocks":"not-a-document"}}}}"#,
                doc.id
            ),
        )?;
        let headers = vault.list_snapshot_headers(&doc.id)?;
        assert_eq!(headers.len(), 2, "both snapshots list by header");
        assert_eq!(headers[0].name, "header only", "newest first by created_unix");
        assert_eq!(headers[0].id, "99999999999999999999");
        assert_eq!(vault.list_snapshots(&doc.id)?.len(), 1, "full listing still skips the unparseable payload");
        assert_eq!(format_unix(0), "1970-01-01 00:00");
        assert_eq!(format_unix(1_700_000_000), "2023-11-14 22:13");
        Ok(())
    }

    #[test]
    fn model_packs_and_user_words_persist_in_the_vault() -> Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let vault = Vault::open(dir.path())?;
        for pack in ModelPackId::ALL {
            assert!(!vault.model_pack_ready(pack), "{pack:?} starts uninstalled");
            assert!(vault.model_pack_file(pack).starts_with(vault.model_pack_dir(pack)), "{pack:?} installs under its pack dir");
        }
        // Every catalogue file at its exact size is a pack; anything less is not.
        let spec = model_pack_spec(ModelPackId::Grammar);
        for file in spec.files {
            let path = vault.model_pack_path(ModelPackId::Grammar, file.path);
            std::fs::create_dir_all(path.parent().ok_or("pack subdir")?)?;
            std::fs::File::create(&path)?.set_len(file.size)?;
        }
        assert!(vault.model_pack_ready(ModelPackId::Grammar));
        let one = vault.model_pack_path(ModelPackId::Grammar, spec.files[0].path);
        std::fs::File::create(&one)?.set_len(spec.files[0].size - 1)?;
        assert!(!vault.model_pack_ready(ModelPackId::Grammar), "a truncated file un-readies the pack");
        assert_eq!(vault.ensure_model_pack_dir(ModelPackId::Voice)?, vault.model_pack_dir(ModelPackId::Voice));

        assert_eq!(vault.load_user_words()?, Vec::<String>::new());
        vault.save_user_words(&["Xuckl".to_string(), "Zorblax".to_string()])?;
        assert_eq!(vault.load_user_words()?, vec!["Xuckl".to_string(), "Zorblax".to_string()]);
        Ok(())
    }

    #[test]
    fn browser_lists_recent_and_filters_by_query_tag_folder() -> Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let vault = Vault::open(dir.path())?;
        let mut a = Document::sample_assignment();
        a.title = "Alpha Report".into();
        a.tags = vec!["work".to_string(), "q1".to_string()];
        a.folder = "Projects".to_string();
        vault.save_document(&mut a)?;
        let mut b = Document::sample_assignment();
        b.id = "beta-notes".into();
        b.title = "Beta Notes".into();
        b.folder = "Personal".to_string();
        vault.save_document(&mut b)?;

        let all = vault.list_documents()?;
        assert_eq!(all.len(), 2);
        let ids = |v: Vec<&DocumentInfo>| v.iter().map(|i| i.id.clone()).collect::<Vec<_>>();
        assert_eq!(ids(browser_filter(&all, "alpha", None, None)), vec![a.id.clone()]);
        assert_eq!(ids(browser_filter(&all, "projects", None, None)), vec![a.id.clone()], "folder matches the query");
        assert_eq!(ids(browser_filter(&all, "", Some("work"), None)), vec![a.id.clone()]);
        assert_eq!(ids(browser_filter(&all, "", None, Some("Personal"))), vec!["beta-notes".to_string()]);
        assert!(browser_filter(&all, "missing", None, None).is_empty());
        Ok(())
    }
}
