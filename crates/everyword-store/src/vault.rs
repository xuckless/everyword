//! Explicit auto-save lifecycle and local-first JSON vault storage.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use everyword_core::{Document, StyleSet};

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
                revision: revision + 1,
            }
        }
        (SaveState::Saving { revision }, SaveEvent::Edited) => SaveState::Dirty {
            revision: revision + 1,
        },
        (SaveState::Failed { revision, .. }, SaveEvent::Edited) => SaveState::Dirty {
            revision: revision + 1,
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
        for (subdir, _) in [DOCUMENTS, STYLES] {
            let dir = root.join(subdir);
            fs::create_dir_all(&dir).map_err(|source| VaultError::Io { path: dir.clone(), source })?;
            // Sweep temp files a crash inside the prepare→commit window left behind: nothing is
            // staged yet in this process, so every `.tmp*` file here is stale.
            if let Ok(entries) = fs::read_dir(&dir) {
                for entry in entries.flatten() {
                    let name = entry.file_name();
                    if name.to_str().is_some_and(|n| n.starts_with(".tmp")) && entry.path().is_file() {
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

    /// Saves `doc`, bumping its `saved_revision` to the revision now on disk. A copy whose
    /// revision no longer matches the file's (another instance saved first) fails instead of
    /// silently overwriting the newer copy.
    pub fn save_document(&self, doc: &mut Document) -> Result<PathBuf, VaultError> {
        self.prepare_document(doc)?.commit()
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
        doc.saved_revision = based_on + 1;
        let bytes = Self::document_bytes(doc)?;
        let mut pending = Self::stage(path, &bytes)?;
        pending.based_on = Some(based_on);
        Ok(pending)
    }

    /// The `saved_revision` embedded in the document file at `path` (`None` when absent);
    /// a present-but-unreadable file reads as a revision no copy can be based on.
    fn file_revision(path: &Path) -> Result<Option<u64>, VaultError> {
        let bytes = match fs::read(path) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(source) => return Err(VaultError::Io { path: path.to_path_buf(), source }),
        };
        let value: serde_json::Value = serde_json::from_slice(&bytes).map_err(VaultError::Json)?;
        Ok(Some(value.get("saved_revision").and_then(serde_json::Value::as_u64).unwrap_or(0)))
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
        if name.is_empty() || name.contains(['/', '\\', ':', '\0']) || name.chars().all(|c| c == '.') {
            return Err(VaultError::InvalidDocument(format!("Invalid vault name {name:?}")));
        }
        Ok(self.root.join(subdir).join(format!("{name}{suffix}")))
    }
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

    #[test]
    fn open_sweeps_stale_temp_files() -> Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let vault = Vault::open(dir.path())?;
        let stale = dir.path().join("documents/.tmpAbC123");
        std::fs::write(&stale, b"half-written")?;
        let keep = dir.path().join("documents/keep.ewd.json");
        std::fs::write(&keep, b"{}")?;
        drop(vault);
        let _ = Vault::open(dir.path())?;
        assert!(!stale.exists(), "stale temp swept");
        assert!(keep.exists(), "real entries kept");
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
}
