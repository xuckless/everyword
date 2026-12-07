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

/// Local-first directory storing documents and the user's global style sets.
#[derive(Debug, Clone)]
pub struct Vault {
    root: PathBuf,
}

/// A fully written revision waiting for the editor to confirm it is still current.
pub struct PendingDocument {
    file: tempfile::NamedTempFile,
    path: PathBuf,
}

impl PendingDocument {
    pub fn commit(self) -> Result<PathBuf, VaultError> {
        self.file.persist(&self.path).map_err(|e| VaultError::Io {
            path: self.path.clone(),
            source: e.error,
        })?;
        Ok(self.path)
    }
}

impl Vault {
    pub fn open(root: impl Into<PathBuf>) -> Result<Self, VaultError> {
        let root = root.into();
        for sub in ["documents", "styles"] {
            let dir = root.join(sub);
            fs::create_dir_all(&dir).map_err(|source| VaultError::Io { path: dir, source })?;
        }
        Ok(Self { root })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn save_document(&self, doc: &Document) -> Result<PathBuf, VaultError> {
        self.prepare_document(doc)?.commit()
    }

    pub fn prepare_document(&self, doc: &Document) -> Result<PendingDocument, VaultError> {
        let path = self.document_path(&doc.id)?;
        let bytes = Self::document_bytes(doc)?;
        let write = || -> std::io::Result<_> {
            let mut file = tempfile::NamedTempFile::new_in(self.root.join("documents"))?;
            file.write_all(&bytes)?;
            file.as_file().sync_all()?;
            Ok(file)
        };
        let file = write().map_err(|source| VaultError::Io {
            path: path.clone(),
            source,
        })?;
        Ok(PendingDocument { file, path })
    }

    pub fn document_bytes(doc: &Document) -> Result<Vec<u8>, VaultError> {
        Ok(serde_json::to_vec_pretty(doc)?)
    }

    pub fn decode_document(bytes: &[u8]) -> Result<Document, VaultError> {
        let document: Document = serde_json::from_slice(bytes)?;
        document.validate_for_editing()?;
        Ok(document)
    }

    pub fn load_document(&self, id: &str) -> Result<Document, VaultError> {
        let path = self.document_path(id)?;
        let bytes = fs::read(&path).map_err(|source| VaultError::Io { path, source })?;
        Self::decode_document(&bytes)
    }

    pub fn latest_document(&self) -> Result<Option<Document>, VaultError> {
        let dir = self.root.join("documents");
        let entries = fs::read_dir(&dir).map_err(|source| VaultError::Io {
            path: dir.clone(),
            source,
        })?;
        let mut latest = None;
        for entry in entries {
            let entry = entry.map_err(|source| VaultError::Io {
                path: dir.clone(),
                source,
            })?;
            let name = entry.file_name();
            let Some(id) = name.to_str().and_then(|n| n.strip_suffix(".ewd.json")) else {
                continue;
            };
            let metadata = entry.metadata().map_err(|source| VaultError::Io {
                path: entry.path(),
                source,
            })?;
            if metadata.is_file() {
                let modified = metadata.modified().map_err(|source| VaultError::Io {
                    path: entry.path(),
                    source,
                })?;
                latest = latest.max(Some((modified, id.to_owned())));
            }
        }
        latest
            .map(|(_, id)| {
                let mut document = self.load_document(&id)?;
                document.id = id;
                Ok(document)
            })
            .transpose()
    }

    pub fn save_style_set(&self, slug: &str, set: &StyleSet) -> Result<PathBuf, VaultError> {
        let path = self.root.join("styles").join(format!("{slug}.json"));
        let bytes = serde_json::to_vec_pretty(set)?;
        fs::write(&path, bytes).map_err(|source| VaultError::Io {
            path: path.clone(),
            source,
        })?;
        Ok(path)
    }

    pub fn load_style_set(&self, slug: &str) -> Result<StyleSet, VaultError> {
        let path = self.root.join("styles").join(format!("{slug}.json"));
        let bytes = fs::read(&path).map_err(|source| VaultError::Io { path, source })?;
        Ok(serde_json::from_slice(&bytes)?)
    }

    /// Lists saved global style set slugs in sorted order.
    pub fn list_style_sets(&self) -> Result<Vec<String>, VaultError> {
        let dir = self.root.join("styles");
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
            if path.extension().and_then(|s| s.to_str()) == Some("json")
                && let Some(stem) = path.file_stem().and_then(|s| s.to_str())
            {
                slugs.push(stem.to_string());
            }
        }
        slugs.sort();
        Ok(slugs)
    }

    /// Default local vault path (`$HOME/.everyword` or temp fallback).
    pub fn default_root() -> PathBuf {
        std::env::var_os("HOME")
            .or_else(|| std::env::var_os("USERPROFILE"))
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir)
            .join(".everyword")
    }

    fn document_path(&self, id: &str) -> Result<PathBuf, VaultError> {
        if id.is_empty() || id.contains(['/', '\\', ':']) {
            return Err(VaultError::InvalidDocument("Invalid vault filename".into()));
        }
        Ok(self.root.join("documents").join(format!("{id}.ewd.json")))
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
        vault.save_document(&doc)?;
        let original = doc.clone();
        doc.title = "Next revision".into();
        let pending = vault.prepare_document(&doc)?;
        assert_eq!(vault.latest_document()?, Some(original));
        pending.commit()?;
        assert_eq!(vault.latest_document()?, Some(doc.clone()));
        doc.id = "../outside".into();
        assert!(vault.save_document(&doc).is_err());
        Ok(())
    }

    #[test]
    fn vault_round_trips_document_and_style_set() -> Result<(), Box<dyn std::error::Error>> {
        let dir = std::env::temp_dir().join(format!("everyword-vault-test-{}", std::process::id()));
        let vault = Vault::open(&dir)?;

        let doc = Document::sample_assignment();
        vault.save_document(&doc)?;
        let loaded = vault.load_document(&doc.id)?;
        assert_eq!(loaded, doc);

        let set = StyleSet::assignment_qa_preset();
        vault.save_style_set("assignment-qa", &set)?;
        let loaded_set = vault.load_style_set("assignment-qa")?;
        assert_eq!(loaded_set, set);
        assert_eq!(vault.list_style_sets()?, vec!["assignment-qa".to_string()]);

        let _ = fs::remove_dir_all(&dir);
        Ok(())
    }
}
