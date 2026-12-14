//! Local-first vault, auto-save state machine, and persistent style library for `everyword`.

pub mod vault;

pub use vault::{
    DocumentInfo, SaveEvent, SaveState, Snapshot, SnapshotHeader, Vault, VaultError, browser_filter,
    format_unix, transition_save_state,
};
