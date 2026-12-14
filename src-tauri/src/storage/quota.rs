use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::UNIX_EPOCH;

use rusqlite::{Connection, OpenFlags, params};
use serde::Serialize;

use super::blobs::{delete_blob_secure, sweep_orphan_blobs, total_blobs_bytes};
use super::context_affinity::cleanup_orphan_context_affinity;
use super::migrations::run_migrations;
use super::notes::hydrate_public_search_index;
use super::{
    MAX_BACKUPS_RETAINED, PORTABLE_KEY_FILENAME, StorageDiagnosticsSnapshot, StorageEngine,
    StorageInner, file_len_plus_wal, load_failed_unlock_attempts, load_storage_config,
    load_unlock_locked_until, now_epoch_ms, resolve_local_dek_readonly,
};
use crate::error::{PanomError, PanomResult};

static BACKUP_SEQ: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupEntry {
    pub path: String,
    pub file_name: String,
    pub size_bytes: u64,
    pub blob_count: usize,
    pub created_at_ms: i64,
}

fn companion_blobs_dir(bak_path: &Path) -> PathBuf {
    let mut os = bak_path.as_os_str().to_os_string();
    os.push(".blobs");
    if let Some(stem) = bak_path.file_stem().and_then(|s| s.to_str())
        && let Some(parent) = bak_path.parent()
    {
        return parent.join(format!("{stem}.blobs"));
    }
    PathBuf::from(os)
}

fn companion_portable_key_path(bak_path: &Path) -> PathBuf {
    if let Some(stem) = bak_path.file_stem().and_then(|s| s.to_str())
        && let Some(parent) = bak_path.parent()
    {
        return parent.join(format!("{stem}.portable.key"));
    }
    let mut os = bak_path.as_os_str().to_os_string();
    os.push(".portable.key");
    PathBuf::from(os)
}

fn collect_referenced_blobs(conn: &Connection) -> HashSet<String> {
    let mut referenced = HashSet::new();
    if let Ok(mut stmt) =
        conn.prepare("SELECT blob_path, thumb_path FROM clipboard_items WHERE deleted_at IS NULL")
        && let Ok(rows) = stmt.query_map([], |r| {
            Ok((
                r.get::<_, Option<String>>(0)?,
                r.get::<_, Option<String>>(1)?,
            ))
        })
    {
        for (b, t) in rows.flatten() {
            if let Some(name) = b {
                referenced.insert(name);
            }
            if let Some(name) = t {
                referenced.insert(name);
            }
        }
    }
    referenced
}

fn atomic_copy_file(src: &Path, dst: &Path) -> PanomResult<()> {
    let tmp_name = dst
        .file_name()
        .and_then(|n| n.to_str())
        .map_or_else(|| "copy.tmp".to_owned(), |n| format!("{n}.tmp"));
    let tmp_path = dst.with_file_name(tmp_name);
    let copy_res = (|| -> std::io::Result<()> {
        let mut reader = fs::File::open(src)?;
        let mut writer = fs::File::create(&tmp_path)?;
        std::io::copy(&mut reader, &mut writer)?;
        writer.sync_all()?;
        Ok(())
    })();
    if let Err(err) = copy_res {
        let _ = fs::remove_file(&tmp_path);
        return Err(err.into());
    }
    if let Err(err) = fs::rename(&tmp_path, dst) {
        let _ = fs::remove_file(&tmp_path);
        return Err(err.into());
    }
    Ok(())
}

impl StorageEngine {
    /// Deletes any secret clipboard records whose `expires_at` timestamp has elapsed.
    pub fn purge_expired_items(&self) -> PanomResult<usize> {
        let n = {
            let mut guard = self
                .inner
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            purge_expired_inner(&mut guard)?
        };
        if n > 0 {
            self.bump_mutation_gen();
        }
        Ok(n)
    }

    pub fn run_quota_sweep(&self) -> PanomResult<(usize, usize)> {
        let res = {
            let mut guard = self
                .inner
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let max_items = guard.config.max_history_items;
            let max_bytes = u64::from(guard.config.max_disk_mb) * 1024 * 1024;
            enforce_quota_inner(&mut guard, max_items, max_bytes, true)?
        };
        self.bump_mutation_gen();
        Ok(res)
    }

    pub fn create_online_backup(&self) -> PanomResult<String> {
        let mut guard = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let _ = purge_expired_inner(&mut guard);
        fs::create_dir_all(&guard.backups_dir)?;
        let seq = BACKUP_SEQ.fetch_add(1, Ordering::Relaxed) % 10_000;
        let file_name = format!("panom_backup_{}_{seq:04}.bak", now_epoch_ms());
        let dst_path = guard.backups_dir.join(&file_name);
        guard
            .conn
            .backup(
                rusqlite::MAIN_DB,
                &dst_path,
                None::<fn(rusqlite::backup::Progress)>,
            )
            .map_err(|e| PanomError::Database(format!("Online backup hatası: {e}")))?;

        verify_backup_integrity(&dst_path)?;

        if guard.portable_mode {
            let live_portable_key = guard.data_dir.join(PORTABLE_KEY_FILENAME);
            if live_portable_key.is_file() {
                let companion_key = companion_portable_key_path(&dst_path);
                atomic_copy_file(&live_portable_key, &companion_key)?;
            }
        }

        // Back up all active referenced blobs/*.enc into companion `{stem}.blobs/` directory
        let referenced = collect_referenced_blobs(&guard.conn);
        if !referenced.is_empty() {
            let companion = companion_blobs_dir(&dst_path);
            fs::create_dir_all(&companion)?;
            for rel in referenced {
                let src = guard.blobs_dir.join(&rel);
                if src.is_file() {
                    let dst = companion.join(&rel);
                    atomic_copy_file(&src, &dst)?;
                }
            }
        }

        rotate_backups(&guard.backups_dir, MAX_BACKUPS_RETAINED);
        Ok(dst_path.display().to_string())
    }

    pub fn list_backups(&self) -> PanomResult<Vec<BackupEntry>> {
        let guard = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if !guard.backups_dir.is_dir() {
            return Ok(Vec::new());
        }
        let mut out = Vec::new();
        for ent in fs::read_dir(&guard.backups_dir)?.flatten() {
            let path = ent.path();
            if !path.is_file() {
                continue;
            }
            let Some(file_name) = ent.file_name().to_str().map(str::to_owned) else {
                continue;
            };
            if !file_name.starts_with("panom_backup_")
                || !Path::new(&file_name)
                    .extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("bak"))
            {
                continue;
            }
            let meta = ent.metadata()?;
            let size_bytes = meta.len();
            let created_at_ms = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .and_then(|d| i64::try_from(d.as_millis()).ok())
                .unwrap_or(0);
            let comp = companion_blobs_dir(&path);
            let blob_count = if comp.is_dir() {
                fs::read_dir(&comp)
                    .map_or(0, |it| it.flatten().filter(|e| e.path().is_file()).count())
            } else {
                0
            };
            out.push(BackupEntry {
                path: path.display().to_string(),
                file_name,
                size_bytes,
                blob_count,
                created_at_ms,
            });
        }
        out.sort_by(|a, b| {
            b.created_at_ms
                .cmp(&a.created_at_ms)
                .then_with(|| b.file_name.cmp(&a.file_name))
        });
        Ok(out)
    }

    pub fn verify_backup(bak_path: &Path) -> PanomResult<bool> {
        verify_backup_integrity(bak_path)
    }

    pub fn restore_backup(&self, bak_path: &Path) -> PanomResult<StorageDiagnosticsSnapshot> {
        verify_backup_integrity(bak_path)?;
        let src_conn = Connection::open_with_flags(
            bak_path,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )
        .map_err(|e| PanomError::Database(format!("Yedek açılamadı: {e}")))?;

        {
            let mut guard = self
                .inner
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);

            // Pre-validate Local DEK BEFORE modifying live database or clearing RAM state.
            let companion_key = companion_portable_key_path(bak_path);
            let live_portable_key = guard.data_dir.join(PORTABLE_KEY_FILENAME);
            let key_candidate = if companion_key.is_file() {
                &companion_key
            } else {
                &live_portable_key
            };
            let (validated_dek, validated_provider) = resolve_local_dek_readonly(
                &src_conn,
                Some(key_candidate),
                guard.portable_mode,
            )?;

            let pre_hello_key = super::get_setting(
                &guard.conn,
                super::hello_crypto::SETTINGS_KEY_VAULT_HELLO,
            )
            .ok()
            .flatten()
            .and_then(|raw| {
                serde_json::from_slice::<super::hello_crypto::WrappedHelloVaultEnvelope>(&raw).ok()
            })
            .and_then(|env| env.key_name);

            guard.vault_dek.take();
            guard.vault_last_activity = None;
            guard.vault_unlocked_via_hello = false;
            guard.hello_unlocked_at = None;
            guard.search.clear_all();

            {
                let backup = rusqlite::backup::Backup::new(&src_conn, &mut guard.conn)
                    .map_err(|e| PanomError::Database(format!("Yedek geri yükleme hatası: {e}")))?;
                backup
                    .step(-1)
                    .map_err(|e| PanomError::Database(format!("Yedek kopyalama hatası: {e}")))?;
            }
            drop(src_conn);

            let db_path = guard.db_path.clone();
            let backups_dir = guard.backups_dir.clone();
            guard.schema_version =
                run_migrations(&mut guard.conn, &db_path, &backups_dir)?;

            if guard.portable_mode && companion_key.is_file() {
                atomic_copy_file(&companion_key, &live_portable_key)?;
            }

            reconcile_hello_tpm_keys_after_restore(&guard.conn, pre_hello_key.as_deref());

            // Restore companion encrypted blobs if backup bundle includes them
            let companion = companion_blobs_dir(bak_path);
            if companion.is_dir() {
                fs::create_dir_all(&guard.blobs_dir)?;
                for ent in fs::read_dir(&companion)?.flatten() {
                    let src_blob = ent.path();
                    if src_blob.is_file()
                        && let Some(fname) = ent.file_name().to_str()
                        && Path::new(fname)
                            .extension()
                            .is_some_and(|ext| ext.eq_ignore_ascii_case("enc"))
                    {
                        let dst_blob = guard.blobs_dir.join(fname);
                        atomic_copy_file(&src_blob, &dst_blob)?;
                    }
                }
            }

            // Remove newer/stale .enc blobs not referenced by the restored database
            let referenced = collect_referenced_blobs(&guard.conn);
            let _ = sweep_orphan_blobs(&guard.blobs_dir, &referenced);

            let _ = guard.conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);");
            guard.local_dek = validated_dek;
            guard.local_dek_provider = validated_provider;
            guard.config = load_storage_config(&guard.conn);
            guard.failed_unlock_attempts = load_failed_unlock_attempts(&guard.conn);
            guard.unlock_locked_until =
                load_unlock_locked_until(&guard.conn, guard.failed_unlock_attempts);

            let _ = purge_expired_inner(&mut guard);
            hydrate_public_search_index(&mut guard)?;
        }
        self.bump_mutation_gen();

        Ok(self.diagnostics())
    }
}

pub(crate) fn verify_backup_integrity(bak_path: &Path) -> PanomResult<bool> {
    if !bak_path.is_file() {
        return Err(PanomError::Database("Yedek dosyası bulunamadı".to_owned()));
    }
    let conn = Connection::open_with_flags(
        bak_path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(|e| PanomError::Database(format!("Yedek integrity bağlantısı açılamadı: {e}")))?;
    let res: String = conn
        .query_row("PRAGMA integrity_check;", [], |r| r.get(0))
        .map_err(|e| PanomError::Database(format!("Yedek integrity_check hatası: {e}")))?;
    if !res.eq_ignore_ascii_case("ok") {
        return Err(PanomError::Database(format!(
            "Yedek bütünlük doğrulaması başarısız: {res}"
        )));
    }
    Ok(true)
}

fn rotate_backups(backups_dir: &Path, keep: usize) {
    let Ok(entries) = fs::read_dir(backups_dir) else {
        return;
    };
    let mut baks: Vec<(std::time::SystemTime, String, PathBuf)> = entries
        .filter_map(Result::ok)
        .filter(|e| {
            e.path().is_file()
                && e.file_name().to_str().is_some_and(|n| {
                    n.starts_with("panom_backup_")
                        && Path::new(n)
                            .extension()
                            .is_some_and(|ext| ext.eq_ignore_ascii_case("bak"))
                })
        })
        .map(|e| {
            let mtime = e
                .metadata()
                .and_then(|m| m.modified())
                .unwrap_or(UNIX_EPOCH);
            let name = e.file_name().to_string_lossy().into_owned();
            (mtime, name, e.path())
        })
        .collect();

    if baks.len() <= keep {
        return;
    }
    baks.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.cmp(&a.1)));
    for (_, _, old_path) in baks.into_iter().skip(keep) {
        let comp = companion_blobs_dir(&old_path);
        if comp.is_dir() {
            let _ = fs::remove_dir_all(&comp);
        }
        let comp_key = companion_portable_key_path(&old_path);
        if comp_key.is_file() {
            let _ = fs::remove_file(&comp_key);
        }
        let _ = fs::remove_file(old_path);
    }
}

pub(crate) const TRASH_RETENTION_MS: i64 = 30 * 86_400_000;
const DAY_MS: i64 = 86_400_000;

pub(crate) fn count_unpinned_retention_candidates(
    conn: &Connection,
    days: Option<u32>,
    now_ms: i64,
) -> PanomResult<usize> {
    let Some(clean_days) = days.filter(|&d| d > 0).map(|d| d.clamp(1, 365)) else {
        return Ok(0);
    };
    let cutoff = now_ms.saturating_sub(i64::from(clean_days).saturating_mul(DAY_MS));
    let count: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM clipboard_items
             WHERE deleted_at IS NULL AND is_pinned = 0 AND is_locked = 0
               AND key_scope = 'local_dek' AND last_used_at <= ?1",
            params![cutoff],
            |r| r.get(0),
        )
        .map_err(|e| PanomError::Database(format!("Süre sonu önizleme sorgu hatası: {e}")))?;
    Ok(usize::try_from(count.max(0)).unwrap_or(0))
}

#[allow(clippy::too_many_lines)]
pub(crate) fn purge_expired_inner(inner: &mut StorageInner) -> PanomResult<usize> {
    let now = now_epoch_ms();
    let mut seen_ids = HashSet::new();
    let mut expired: Vec<(String, Option<String>, Option<String>)> = {
        let mut stmt = inner
            .conn
            .prepare(
                "SELECT id, blob_path, thumb_path FROM clipboard_items
                 WHERE expires_at IS NOT NULL AND expires_at <= ?1",
            )
            .map_err(|e| PanomError::Database(format!("Süresi dolan sorgu hatası: {e}")))?;
        let iter = stmt
            .query_map(params![now], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .map_err(|e| PanomError::Database(format!("Süresi dolan okuma hatası: {e}")))?;
        iter.filter_map(Result::ok).collect()
    };
    for (id, _, _) in &expired {
        seen_ids.insert(id.clone());
    }

    if let Some(days) = inner
        .config
        .unpinned_retention_days
        .filter(|&d| d > 0)
        .map(|d| d.clamp(1, 365))
    {
        let cutoff = now.saturating_sub(i64::from(days).saturating_mul(DAY_MS));
        let mut stmt = inner
            .conn
            .prepare(
                "SELECT id, blob_path, thumb_path FROM clipboard_items
                 WHERE deleted_at IS NULL AND is_pinned = 0 AND is_locked = 0
                   AND key_scope = 'local_dek' AND last_used_at <= ?1",
            )
            .map_err(|e| PanomError::Database(format!("Otomatik temizlik sorgu hatası: {e}")))?;
        let iter = stmt
            .query_map(params![cutoff], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, Option<String>>(1)?,
                    r.get::<_, Option<String>>(2)?,
                ))
            })
            .map_err(|e| PanomError::Database(format!("Otomatik temizlik okuma hatası: {e}")))?;
        for row in iter.filter_map(Result::ok) {
            if seen_ids.insert(row.0.clone()) {
                expired.push(row);
            }
        }
    }

    let trash_cutoff = now.saturating_sub(TRASH_RETENTION_MS);
    let expired_trashed_notes: Vec<String> = {
        let mut stmt = inner
            .conn
            .prepare(
                "SELECT id FROM notes
                 WHERE deleted_at IS NOT NULL AND deleted_at <= ?1",
            )
            .map_err(|e| PanomError::Database(format!("Çöp süre dolumu sorgu hatası: {e}")))?;
        let iter = stmt
            .query_map(params![trash_cutoff], |r| r.get(0))
            .map_err(|e| PanomError::Database(format!("Çöp süre dolumu okuma hatası: {e}")))?;
        iter.filter_map(Result::ok).collect()
    };

    if expired.is_empty() && expired_trashed_notes.is_empty() {
        return Ok(0);
    }

    let mut purged = 0_usize;
    if !expired.is_empty() {
        let tx = inner
            .conn
            .transaction()
            .map_err(|e| PanomError::Database(format!("Süresi dolan pano silme transaction hatası: {e}")))?;
        for (id, _, _) in &expired {
            let _ = tx.execute("DELETE FROM clipboard_items WHERE id = ?1", params![id]);
            let _ = tx.execute(
                "DELETE FROM context_usage_affinity WHERE item_type = 'clipboard' AND item_id = ?1",
                params![id],
            );
        }
        tx.commit()
            .map_err(|e| PanomError::Database(format!("Süresi dolan pano silme commit hatası: {e}")))?;
        for (id, blob, thumb) in expired {
            inner.search.remove(&id);
            if let Some(b) = blob {
                delete_blob_secure(&inner.blobs_dir, &b);
            }
            if let Some(t) = thumb {
                delete_blob_secure(&inner.blobs_dir, &t);
            }
            purged += 1;
        }
    }

    if !expired_trashed_notes.is_empty() {
        let tx = inner
            .conn
            .transaction()
            .map_err(|e| PanomError::Database(format!("Çöp kalıcı silme transaction hatası: {e}")))?;
        for nid in &expired_trashed_notes {
            let _ = tx.execute("DELETE FROM note_versions WHERE note_id = ?1", params![nid]);
            let _ = tx.execute("DELETE FROM note_blocks WHERE note_id = ?1", params![nid]);
            let _ = tx.execute(
                "DELETE FROM context_usage_affinity WHERE item_type = 'note' AND item_id = ?1",
                params![nid],
            );
            let _ = tx.execute("DELETE FROM notes WHERE id = ?1", params![nid]);
        }
        tx.commit()
            .map_err(|e| PanomError::Database(format!("Çöp kalıcı silme commit hatası: {e}")))?;
        for nid in &expired_trashed_notes {
            inner.search.remove(nid);
            purged += 1;
        }
    }

    let _ = inner
        .conn
        .execute_batch("PRAGMA incremental_vacuum(32); PRAGMA wal_checkpoint(TRUNCATE);");
    Ok(purged)
}

fn evict_excess_unpinned(inner: &mut StorageInner, max_items: u32) -> PanomResult<usize> {
    let excess_ids: Vec<(String, Option<String>, Option<String>)> = {
        let mut stmt = inner
            .conn
            .prepare(
                "SELECT id, blob_path, thumb_path FROM clipboard_items
                 WHERE is_pinned = 0 AND is_locked = 0 AND key_scope = 'local_dek'
                   AND deleted_at IS NULL
                 ORDER BY last_used_at DESC, created_at DESC
                 LIMIT -1 OFFSET ?1",
            )
            .map_err(|e| PanomError::Database(format!("Kota sorgu hatası: {e}")))?;
        let iter = stmt
            .query_map(params![i64::from(max_items)], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?))
            })
            .map_err(|e| PanomError::Database(format!("Kota okuma hatası: {e}")))?;
        iter.filter_map(Result::ok).collect()
    };

    let mut removed = 0_usize;
    for (id, blob, thumb) in excess_ids {
        let _ = inner
            .conn
            .execute("DELETE FROM clipboard_items WHERE id = ?1", params![id]);
        let _ = inner.conn.execute(
            "DELETE FROM context_usage_affinity WHERE item_type = 'clipboard' AND item_id = ?1",
            params![id],
        );
        inner.search.remove(&id);
        if let Some(b) = blob {
            delete_blob_secure(&inner.blobs_dir, &b);
        }
        if let Some(t) = thumb {
            delete_blob_secure(&inner.blobs_dir, &t);
        }
        removed += 1;
    }
    if removed > 0 {
        let _ = inner
            .conn
            .execute_batch("PRAGMA incremental_vacuum(64); PRAGMA wal_checkpoint(TRUNCATE);");
    }
    Ok(removed)
}

fn evict_disk_quota(inner: &mut StorageInner, max_disk_bytes: u64) -> usize {
    let mut removed = 0_usize;
    let mut stalled_rounds = 0_u8;
    loop {
        let cur_bytes =
            file_len_plus_wal(&inner.db_path).saturating_add(total_blobs_bytes(&inner.blobs_dir));
        if cur_bytes <= max_disk_bytes {
            break;
        }
        let Ok(mut stmt) = inner.conn.prepare(
            "SELECT id, blob_path, thumb_path FROM clipboard_items
             WHERE is_pinned = 0 AND is_locked = 0 AND key_scope = 'local_dek'
               AND deleted_at IS NULL
             ORDER BY last_used_at ASC, created_at ASC LIMIT 8",
        ) else {
            break;
        };
        let Ok(iter) = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))) else {
            break;
        };
        let victims: Vec<(String, Option<String>, Option<String>)> =
            iter.filter_map(Result::ok).collect();
        drop(stmt);
        if victims.is_empty() {
            break;
        }

        for (id, blob, thumb) in victims {
            let _ = inner
                .conn
                .execute("DELETE FROM clipboard_items WHERE id = ?1", params![id]);
            let _ = inner.conn.execute(
                "DELETE FROM context_usage_affinity WHERE item_type = 'clipboard' AND item_id = ?1",
                params![id],
            );
            inner.search.remove(&id);
            if let Some(b) = blob {
                delete_blob_secure(&inner.blobs_dir, &b);
            }
            if let Some(t) = thumb {
                delete_blob_secure(&inner.blobs_dir, &t);
            }
            removed += 1;
        }

        let _ = inner
            .conn
            .execute_batch("PRAGMA incremental_vacuum(128); PRAGMA wal_checkpoint(TRUNCATE);");
        let after_bytes =
            file_len_plus_wal(&inner.db_path).saturating_add(total_blobs_bytes(&inner.blobs_dir));
        if after_bytes >= cur_bytes {
            stalled_rounds += 1;
            if stalled_rounds >= 2 {
                break;
            }
        } else {
            stalled_rounds = 0;
        }
    }
    removed
}

pub(crate) fn enforce_quota_inner(
    inner: &mut StorageInner,
    max_items: u32,
    max_disk_bytes: u64,
    sweep_orphans: bool,
) -> PanomResult<(usize, usize)> {
    let mut removed_rows = purge_expired_inner(inner)?;
    removed_rows += evict_excess_unpinned(inner, max_items)?;
    removed_rows += evict_disk_quota(inner, max_disk_bytes);

    let orphan_removed = if sweep_orphans || removed_rows > 0 {
        let aff_pruned = cleanup_orphan_context_affinity(&inner.conn, now_epoch_ms());
        let referenced = collect_referenced_blobs(&inner.conn);
        let (orphans, _) = sweep_orphan_blobs(&inner.blobs_dir, &referenced)?;
        if removed_rows > 0 || orphans > 0 || aff_pruned > 0 {
            let _ = inner
                .conn
                .execute_batch("PRAGMA incremental_vacuum(64); PRAGMA wal_checkpoint(TRUNCATE);");
        }
        orphans
    } else {
        0
    };

    Ok((removed_rows, orphan_removed))
}

fn reconcile_hello_tpm_keys_after_restore(
    conn: &rusqlite::Connection,
    pre_hello_key: Option<&str>,
) {
    let post_hello_env = super::get_setting(
        conn,
        super::hello_crypto::SETTINGS_KEY_VAULT_HELLO,
    )
    .ok()
    .flatten()
    .and_then(|raw| {
        serde_json::from_slice::<super::hello_crypto::WrappedHelloVaultEnvelope>(&raw).ok()
    });
    let post_hello_key = post_hello_env.as_ref().and_then(|env| env.key_name.clone());
    if let Some(prev_k) = pre_hello_key
        && post_hello_key.as_deref() != Some(prev_k)
    {
        super::hello_crypto::delete_hello_tpm_key(Some(prev_k));
    }
    if let Some(ref post_env) = post_hello_env
        && post_env.backing_mode == "tpm_oaep"
        && !super::hello_crypto::tpm_key_exists(post_env.key_name.as_deref())
    {
        let _ = conn.execute(
            "DELETE FROM settings WHERE key = ?1",
            params![super::hello_crypto::SETTINGS_KEY_VAULT_HELLO],
        );
        tracing::warn!(
            "Yedek geri yükleme sonrası eşleşmeyen TPM Windows Hello anahtarı temizlendi"
        );
    }
}
