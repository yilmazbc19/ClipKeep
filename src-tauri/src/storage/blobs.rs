use std::collections::HashSet;
use std::fs::{self, File};
use std::io::Write;
use std::path::Path;

use uuid::Uuid;
use zeroize::{Zeroize, Zeroizing};

use super::crypto::{NONCE_LEN, PinnedKey, decrypt_field, encrypt_field};
use crate::error::{PanomError, PanomResult};

fn validate_safe_rel_name(name: &str) -> PanomResult<()> {
    if name.is_empty() || name.contains('/') || name.contains('\\') || name.contains("..") {
        return Err(PanomError::Crypto("Geçersiz blob dosya adı".to_owned()));
    }
    Ok(())
}

/// Atomically writes an `AES-256-GCM-SIV` encrypted blob to `blobs/{uuid}[.thumb].enc`
/// (`[12-byte nonce || versioned ciphertext]`) via `.tmp -> sync_all() -> rename`.
pub fn write_encrypted_blob(
    blobs_dir: &Path,
    key: &PinnedKey,
    row_id: &str,
    field: &str,
    key_scope: &str,
    plaintext: &[u8],
    is_thumb: bool,
) -> PanomResult<String> {
    fs::create_dir_all(blobs_dir)?;
    let file_id = Uuid::now_v7();
    let final_name = if is_thumb {
        format!("{file_id}.thumb.enc")
    } else {
        format!("{file_id}.enc")
    };
    validate_safe_rel_name(&final_name)?;

    let aad = format!("panom-v1|blobs|{row_id}|{field}|{key_scope}");
    let (nonce, ct) = encrypt_field(key, &aad, plaintext)?;

    let tmp_path = blobs_dir.join(format!("{final_name}.tmp"));
    let final_path = blobs_dir.join(&final_name);

    {
        let mut f = File::create(&tmp_path)?;
        f.write_all(&nonce)?;
        f.write_all(&ct)?;
        f.sync_all()?;
    }
    fs::rename(&tmp_path, &final_path)?;
    Ok(final_name)
}

/// Reads and verifies an encrypted blob from `blobs_dir` into a `Zeroizing` buffer.
pub fn read_encrypted_blob(
    blobs_dir: &Path,
    rel_name: &str,
    key: &PinnedKey,
    row_id: &str,
    field: &str,
    key_scope: &str,
) -> PanomResult<Zeroizing<Vec<u8>>> {
    validate_safe_rel_name(rel_name)?;
    let path = blobs_dir.join(rel_name);
    let raw = fs::read(&path)?;
    if raw.len() < NONCE_LEN + 17 {
        return Err(PanomError::Crypto(
            "Blob dosyası bozuk veya eksik".to_owned(),
        ));
    }
    let aad = format!("panom-v1|blobs|{row_id}|{field}|{key_scope}");
    let (nonce, ct) = raw.split_at(NONCE_LEN);
    decrypt_field(key, &aad, nonce, ct)
}

/// Zero-overwrites a blob file before removing it from disk to avoid stale image fragments.
pub fn delete_blob_secure(blobs_dir: &Path, rel_name: &str) {
    if validate_safe_rel_name(rel_name).is_err() {
        return;
    }
    let path = blobs_dir.join(rel_name);
    if !path.is_file() {
        return;
    }
    if let Ok(meta) = fs::metadata(&path)
        && meta.len() > 0
        && let Ok(mut f) = fs::OpenOptions::new().write(true).open(&path)
    {
        let len = usize::try_from(meta.len()).unwrap_or(0);
        let mut zeros = vec![0_u8; len.min(64 * 1024)];
        let mut rem = len;
        while rem > 0 {
            let chunk = rem.min(zeros.len());
            if f.write_all(&zeros[..chunk]).is_err() {
                break;
            }
            rem -= chunk;
        }
        zeros.zeroize();
        let _ = f.sync_all();
    }
    let _ = fs::remove_file(&path);
}

/// Removes unreferenced `.enc` blobs and stale `.tmp` files; returns `(removed_files, freed_bytes)`.
pub fn sweep_orphan_blobs(
    blobs_dir: &Path,
    referenced: &HashSet<String>,
) -> PanomResult<(usize, u64)> {
    if !blobs_dir.is_dir() {
        return Ok((0, 0));
    }
    let mut removed = 0_usize;
    let mut freed = 0_u64;
    for entry in fs::read_dir(blobs_dir)? {
        let Ok(ent) = entry else {
            continue;
        };
        let path = ent.path();
        if !path.is_file() {
            continue;
        }
        let Some(name) = ent.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        let path_obj = Path::new(&name);
        let is_tmp = path_obj
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("tmp"));
        let is_enc = path_obj
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("enc"));
        if (is_tmp || is_enc) && !referenced.contains(&name) {
            let len = ent.metadata().map_or(0, |m| m.len());
            if is_enc {
                delete_blob_secure(blobs_dir, &name);
            } else {
                let _ = fs::remove_file(&path);
            }
            removed += 1;
            freed = freed.saturating_add(len);
        }
    }
    Ok((removed, freed))
}

#[must_use]
pub fn total_blobs_bytes(blobs_dir: &Path) -> u64 {
    let Ok(entries) = fs::read_dir(blobs_dir) else {
        return 0;
    };
    entries
        .filter_map(Result::ok)
        .filter(|e| e.path().is_file())
        .map(|e| e.metadata().map_or(0, |m| m.len()))
        .sum()
}
