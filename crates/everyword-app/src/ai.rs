//! The shell side of the local AI models: downloading packs from Hugging Face and
//! (in later sections of this module) running their ONNX sessions. Everything that
//! touches the network, the filesystem, or a runtime lives here; the editor only
//! sees pack states, diagnostics, and speech text.

use std::path::Path;
use std::sync::mpsc::Sender;

use everyword_core::{ModelPackSpec, PackFile};

/// Progress messages from a pack download thread to the editor's poll loop.
#[derive(Debug)]
pub enum DownloadMsg {
    Progress(u8),
    Done(Result<(), String>),
}

/// The Hugging Face token from the user's own login: `HF_TOKEN`, else the file
/// `hf auth login` wrote. Public models do not need one; it only raises rate limits.
pub fn hf_token() -> Option<String> {
    if let Ok(token) = std::env::var("HF_TOKEN")
        && !token.trim().is_empty()
    {
        return Some(token.trim().to_string());
    }
    let home = std::env::var_os("HOME")?;
    let path = std::path::Path::new(&home).join(".cache/huggingface/token");
    let token = std::fs::read_to_string(path).ok()?;
    let token = token.trim();
    (!token.is_empty()).then(|| token.to_string())
}

/// Downloads every file of one pack into `dir` (the vault pack directory), verifying
/// each file's size and SHA-256 against the catalogue before it lands. Files already
/// correct on disk are kept; the rest stream to a `.part` sibling and rename into
/// place, so an interrupted download never reads as a complete pack.
pub fn download_pack(spec: &ModelPackSpec, dir: &Path, tx: &Sender<DownloadMsg>) {
    let result = download_pack_inner(spec, dir, tx);
    let _ = tx.send(DownloadMsg::Done(result));
}

fn download_pack_inner(spec: &ModelPackSpec, dir: &Path, tx: &Sender<DownloadMsg>) -> Result<(), String> {
    let _ = std::fs::create_dir_all(dir);
    let total = spec.total_bytes().max(1);
    let mut done_bytes: u64 = 0;
    for file in spec.files {
        download_file(spec, dir, file, &mut done_bytes, total, tx)?;
    }
    Ok(())
}

#[cfg(not(any(target_os = "android", target_family = "wasm")))]
fn download_file(
    spec: &ModelPackSpec,
    dir: &Path,
    file: &PackFile,
    done_bytes: &mut u64,
    total: u64,
    tx: &Sender<DownloadMsg>,
) -> Result<(), String> {
    use std::io::{Read, Write};
    use sha2::{Digest, Sha256};

    let dest = dir.join(file.path);
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    }
    if file_matches(&dest, file) {
        *done_bytes += file.size;
        report(done_bytes, total, tx);
        return Ok(());
    }
    let url = format!("https://huggingface.co/{}/resolve/main/{}", spec.repo, file.path);
    let mut request = ureq::get(&url);
    if let Some(token) = hf_token() {
        request = request.header("Authorization", format!("Bearer {token}"));
    }
    let mut response = request.call().map_err(|e| format!("{url}: {e}"))?;
    let part = {
        let mut p = dest.clone().into_os_string();
        p.push(".part");
        std::path::PathBuf::from(p)
    };
    let mut out = std::fs::File::create(&part).map_err(|e| format!("{}: {e}", part.display()))?;
    let mut hasher = Sha256::new();
    let mut written: u64 = 0;
    let mut buf = [0u8; 64 * 1024];
    loop {
        let read = response.body_mut().as_reader().read(&mut buf).map_err(|e| format!("{url}: {e}"))?;
        if read == 0 {
            break;
        }
        out.write_all(&buf[..read]).map_err(|e| format!("{}: {e}", part.display()))?;
        hasher.update(&buf[..read]);
        written += read as u64;
        report(&(*done_bytes + written), total, tx);
    }
    drop(out);
    let digest = format!("{:x}", hasher.finalize());
    if written != file.size || digest != file.sha256 {
        let _ = std::fs::remove_file(&part);
        return Err(format!("{}: download did not match the catalogue ({} of {} bytes, sha256 {digest})", file.path, written, file.size));
    }
    std::fs::rename(&part, &dest).map_err(|e| format!("{}: {e}", dest.display()))?;
    *done_bytes += file.size;
    report(done_bytes, total, tx);
    Ok(())
}

#[cfg(any(target_os = "android", target_family = "wasm"))]
fn download_file(
    _spec: &ModelPackSpec,
    _dir: &Path,
    _file: &PackFile,
    _done_bytes: &mut u64,
    _total: u64,
    _tx: &Sender<DownloadMsg>,
) -> Result<(), String> {
    Err("Model downloads are not available in this build".to_string())
}

fn report(done: &u64, total: u64, tx: &Sender<DownloadMsg>) {
    let pct = ((*done * 100) / total).min(100) as u8;
    let _ = tx.send(DownloadMsg::Progress(pct));
}

/// True when `path` is exactly the catalogue file (size and SHA-256).
fn file_matches(path: &Path, file: &PackFile) -> bool {
    #[cfg(not(any(target_os = "android", target_family = "wasm")))]
    {
        use sha2::{Digest, Sha256};
        use std::io::Read;
        let Ok(mut input) = std::fs::File::open(path) else { return false };
        if !matches!(input.metadata(), Ok(m) if m.len() == file.size) {
            return false;
        }
        let mut hasher = Sha256::new();
        let mut buf = [0u8; 64 * 1024];
        loop {
            match input.read(&mut buf) {
                Ok(0) => break,
                Ok(read) => hasher.update(&buf[..read]),
                Err(_) => return false,
            }
        }
        format!("{:x}", hasher.finalize()) == file.sha256
    }
    #[cfg(any(target_os = "android", target_family = "wasm"))]
    {
        let _ = (path, file);
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn token_lookup_never_panics() {
        let _ = hf_token();
    }

    #[test]
    #[ignore = "needs the downloaded pack files under models/ (and network to re-fetch a deleted one)"]
    fn fetcher_verifies_and_refetches_a_pack() {
        let source = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../models/grammar");
        if !source.exists() {
            return;
        }
        let spec = everyword_core::model_pack_spec(everyword_core::ModelPackId::Grammar);
        let dir = tempfile::tempdir().expect("temp pack dir");
        for file in spec.files {
            let dest = dir.path().join(file.path);
            std::fs::create_dir_all(dest.parent().expect("pack parent")).expect("pack parent creates");
            std::fs::copy(source.join(file.path), &dest).expect("pack file copies");
        }
        let (tx, rx) = std::sync::mpsc::channel();
        download_pack(spec, dir.path(), &tx);
        let mut last_pct = 0u8;
        loop {
            match rx.recv().expect("download messages arrive") {
                DownloadMsg::Progress(pct) => last_pct = pct,
                DownloadMsg::Done(result) => {
                    result.expect("already-installed verified pack is kept");
                    break;
                }
            }
        }
        assert_eq!(last_pct, 100);
        // Delete one file: the fetcher re-downloads exactly it from the hub.
        std::fs::remove_file(dir.path().join("labels.json")).expect("labels removed");
        let (tx, rx) = std::sync::mpsc::channel();
        download_pack(spec, dir.path(), &tx);
        loop {
            match rx.recv().expect("download messages arrive") {
                DownloadMsg::Progress(_) => {}
                DownloadMsg::Done(result) => {
                    result.expect("deleted file is re-fetched and verified");
                    break;
                }
            }
        }
        assert!(dir.path().join("labels.json").exists());
        assert!(std::fs::read_dir(dir.path()).expect("pack dir").flatten().all(|e| !e.file_name().to_string_lossy().ends_with(".part")), "no partial files remain");
    }

    #[test]
    fn download_urls_follow_the_catalogue() {
        for spec in everyword_core::MODEL_PACKS {
            for file in spec.files {
                assert!(file.path.starts_with("onnx/") || !file.path.contains('\\'), "pack {} file {}", spec.repo, file.path);
                assert!(file.size > 0, "pack {} file {} has a size", spec.repo, file.path);
            }
        }
    }
}
