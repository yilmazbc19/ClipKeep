use rusqlite::params;
use serde::Serialize;

use super::StorageEngine;
use super::crypto::{PinnedKey, decrypt_field};
use super::now_epoch_ms;
use crate::error::{PanomError, PanomResult};

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AffinityRecord {
    pub scope_tier: u8,
    pub item_type: String,
    pub item_id: String,
    pub use_count: u32,
    pub skip_count: u32,
    pub last_used_at: i64,
    pub last_skipped_at: Option<i64>,
}

#[derive(Debug, Clone)]
pub struct NoteRankMeta {
    pub id: String,
    pub title: String,
    pub category: String,
    pub is_locked: bool,
    pub target_domains: Vec<String>,
    pub use_count: i64,
    #[allow(dead_code)]
    pub updated_at: i64,
}

fn keyed_affinity_hash(local_dek: &PinnedKey, raw_key: &str) -> Vec<u8> {
    blake3::keyed_hash(local_dek.as_bytes(), raw_key.as_bytes())
        .as_bytes()
        .to_vec()
}

fn parse_note_target_domains(plain: &[u8]) -> Vec<String> {
    let Ok(val) = serde_json::from_slice::<serde_json::Value>(plain) else {
        return Vec::new();
    };
    let arr = val
        .get("targetDomains")
        .or_else(|| val.get("target_domains"))
        .and_then(|v| v.as_array());
    let Some(items) = arr else {
        return Vec::new();
    };
    items
        .iter()
        .filter_map(|v| v.as_str())
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty())
        .collect()
}

type RawNoteMetaRow = (
    String,
    Vec<u8>,
    Vec<u8>,
    Vec<u8>,
    Vec<u8>,
    String,
    String,
    i64,
    i64,
);

fn decrypt_note_rank_meta_row(
    local_dek: &PinnedKey,
    vault_dek: Option<&PinnedKey>,
    row: RawNoteMetaRow,
) -> NoteRankMeta {
    let (id, tn, tc, mn, mc, category, lock_scope, use_count, updated_at) = row;
    let is_locked = lock_scope != "none";
    let (title, target_domains) = if is_locked {
        if let Some(vk) = vault_dek {
            let t = decrypt_field(vk, &format!("panom-v1|notes|{id}|title|vault_dek"), &tn, &tc)
                .map_or_else(
                    |_| "Kilitli Not".to_owned(),
                    |b| String::from_utf8_lossy(&b).into_owned(),
                );
            let doms = decrypt_field(vk, &format!("panom-v1|notes|{id}|meta|vault_dek"), &mn, &mc)
                .map_or_else(|_| Vec::new(), |b| parse_note_target_domains(&b));
            (t, doms)
        } else {
            ("Kilitli Not".to_owned(), Vec::new())
        }
    } else {
        let t = decrypt_field(
            local_dek,
            &format!("panom-v1|notes|{id}|title|local_dek"),
            &tn,
            &tc,
        )
        .map_or_else(|_| "Not".to_owned(), |b| String::from_utf8_lossy(&b).into_owned());
        let doms = decrypt_field(
            local_dek,
            &format!("panom-v1|notes|{id}|meta|local_dek"),
            &mn,
            &mc,
        )
        .map_or_else(|_| Vec::new(), |b| parse_note_target_domains(&b));
        (t, doms)
    };

    NoteRankMeta {
        id,
        title,
        category,
        is_locked,
        target_domains,
        use_count,
        updated_at,
    }
}

impl StorageEngine {
    pub fn record_context_affinity_use(
        &self,
        keys: &[(u8, String)],
        item_type: &str,
        item_id: &str,
    ) -> PanomResult<()> {
        if keys.is_empty() || item_id.trim().is_empty() {
            return Ok(());
        }
        let guard = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let now = now_epoch_ms();
        for (tier, raw_key) in keys {
            if raw_key.trim().is_empty() {
                continue;
            }
            let hash = keyed_affinity_hash(&guard.local_dek, raw_key);
            guard
                .conn
                .execute(
                    "INSERT INTO context_usage_affinity
                        (context_key_hash, scope_tier, item_type, item_id, use_count, skip_count, last_used_at, last_skipped_at)
                     VALUES (?1, ?2, ?3, ?4, 1, 0, ?5, NULL)
                     ON CONFLICT(context_key_hash, item_type, item_id) DO UPDATE SET
                        scope_tier = excluded.scope_tier,
                        use_count = context_usage_affinity.use_count + 1,
                        skip_count = 0,
                        last_used_at = excluded.last_used_at",
                    params![hash, i64::from(*tier), item_type, item_id, now],
                )
                .map_err(|e| PanomError::Database(format!("Bağlam kullanım kayıt hatası: {e}")))?;
        }
        self.bump_mutation_gen();
        Ok(())
    }

    pub fn record_context_affinity_skip(
        &self,
        keys: &[(u8, String)],
        item_type: &str,
        item_id: &str,
    ) -> PanomResult<()> {
        if keys.is_empty() || item_id.trim().is_empty() {
            return Ok(());
        }
        let guard = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let now = now_epoch_ms();
        for (tier, raw_key) in keys {
            if raw_key.trim().is_empty() {
                continue;
            }
            let hash = keyed_affinity_hash(&guard.local_dek, raw_key);
            guard
                .conn
                .execute(
                    "INSERT INTO context_usage_affinity
                        (context_key_hash, scope_tier, item_type, item_id, use_count, skip_count, last_used_at, last_skipped_at)
                     VALUES (?1, ?2, ?3, ?4, 0, 1, ?5, ?5)
                     ON CONFLICT(context_key_hash, item_type, item_id) DO UPDATE SET
                        skip_count = MIN(context_usage_affinity.skip_count + 1, 20),
                        last_skipped_at = excluded.last_skipped_at",
                    params![hash, i64::from(*tier), item_type, item_id, now],
                )
                .map_err(|e| PanomError::Database(format!("Bağlam ret kayıt hatası: {e}")))?;
        }
        self.bump_mutation_gen();
        Ok(())
    }

    /// Suppresses an item inside specific context keys (`use_count = 0, skip_count = 20`)
    /// so intent-matched recommendations do not immediately bounce back after `Unut (×)`.
    /// Re-pasting the same item manually clears `skip_count` back to `0`.
    pub fn suppress_context_affinity_item(
        &self,
        keys: &[(u8, String)],
        item_type: &str,
        item_id: &str,
    ) -> PanomResult<usize> {
        if item_id.trim().is_empty() {
            return Ok(0);
        }
        if keys.is_empty() {
            return self.forget_context_affinity_item(keys, item_type, item_id);
        }
        let guard = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let now = now_epoch_ms();
        let mut updated = 0_usize;
        for (tier, raw_key) in keys {
            if raw_key.trim().is_empty() {
                continue;
            }
            let hash = keyed_affinity_hash(&guard.local_dek, raw_key);
            let affected = guard
                .conn
                .execute(
                    "INSERT INTO context_usage_affinity
                        (context_key_hash, scope_tier, item_type, item_id, use_count, skip_count, last_used_at, last_skipped_at)
                     VALUES (?1, ?2, ?3, ?4, 0, 20, ?5, ?5)
                     ON CONFLICT(context_key_hash, item_type, item_id) DO UPDATE SET
                        use_count = 0,
                        skip_count = 20,
                        last_skipped_at = excluded.last_skipped_at",
                    params![hash, i64::from(*tier), item_type, item_id, now],
                )
                .map_err(|e| PanomError::Database(format!("Bağlam baskılama hatası: {e}")))?;
            updated += affected;
        }
        self.bump_mutation_gen();
        Ok(updated)
    }

    pub fn forget_context_affinity_item(
        &self,
        keys: &[(u8, String)],
        item_type: &str,
        item_id: &str,
    ) -> PanomResult<usize> {
        let guard = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if keys.is_empty() {
            let deleted = guard
                .conn
                .execute(
                    "DELETE FROM context_usage_affinity WHERE item_type = ?1 AND item_id = ?2",
                    params![item_type, item_id],
                )
                .map_err(|e| PanomError::Database(format!("Bağlam unutma hatası: {e}")))?;
            drop(guard);
            self.bump_mutation_gen();
            return Ok(deleted);
        }
        let mut total = 0_usize;
        for (_, raw_key) in keys {
            let hash = keyed_affinity_hash(&guard.local_dek, raw_key);
            let affected = guard
                .conn
                .execute(
                    "DELETE FROM context_usage_affinity
                     WHERE context_key_hash = ?1 AND item_type = ?2 AND item_id = ?3",
                    params![hash, item_type, item_id],
                )
                .map_err(|e| PanomError::Database(format!("Bağlam unutma hatası: {e}")))?;
            total += affected;
        }
        drop(guard);
        self.bump_mutation_gen();
        Ok(total)
    }

    pub fn reset_all_context_affinity(&self) -> PanomResult<usize> {
        let deleted = {
            let guard = self
                .inner
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            guard
                .conn
                .execute("DELETE FROM context_usage_affinity", [])
                .map_err(|e| PanomError::Database(format!("Bağlam sıfırlama hatası: {e}")))?
        };
        self.bump_mutation_gen();
        Ok(deleted)
    }

    pub fn query_context_affinity_scores(
        &self,
        keys: &[(u8, String)],
    ) -> PanomResult<Vec<AffinityRecord>> {
        if keys.is_empty() {
            return Ok(Vec::new());
        }
        let guard = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut out = Vec::new();
        let mut stmt = guard
            .conn
            .prepare(
                "SELECT scope_tier, item_type, item_id, use_count, skip_count, last_used_at, last_skipped_at
                 FROM context_usage_affinity
                 WHERE context_key_hash = ?1",
            )
            .map_err(|e| PanomError::Database(format!("Bağlam skor sorgu hatası: {e}")))?;

        for (tier, raw_key) in keys {
            if raw_key.trim().is_empty() {
                continue;
            }
            let hash = keyed_affinity_hash(&guard.local_dek, raw_key);
            let iter = stmt
                .query_map(params![hash], |r| {
                    Ok(AffinityRecord {
                        scope_tier: u8::try_from(r.get::<_, i64>(0)?).unwrap_or(*tier),
                        item_type: r.get(1)?,
                        item_id: r.get(2)?,
                        use_count: u32::try_from(r.get::<_, i64>(3)?).unwrap_or(0),
                        skip_count: u32::try_from(r.get::<_, i64>(4)?).unwrap_or(0),
                        last_used_at: r.get(5)?,
                        last_skipped_at: r.get(6)?,
                    })
                })
                .map_err(|e| PanomError::Database(format!("Bağlam skor okuma hatası: {e}")))?;
            for row in iter {
                out.push(
                    row.map_err(|e| PanomError::Database(format!("Bağlam satır hatası: {e}")))?,
                );
            }
        }
        Ok(out)
    }

    #[must_use]
    pub fn count_context_affinity_rows(&self) -> usize {
        let guard = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard
            .conn
            .query_row("SELECT COUNT(*) FROM context_usage_affinity", [], |r| {
                r.get::<_, i64>(0)
            })
            .ok()
            .and_then(|v| usize::try_from(v).ok())
            .unwrap_or(0)
    }

    pub fn list_context_note_and_totp_candidates(
        &self,
    ) -> PanomResult<(Vec<NoteRankMeta>, usize, bool)> {
        let guard = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let vault_unlocked = guard.vault_dek.is_some();

        let totp_count: usize = guard
            .conn
            .query_row(
                "SELECT COUNT(*) FROM totp_entries WHERE deleted_at IS NULL",
                [],
                |r| r.get::<_, i64>(0),
            )
            .ok()
            .and_then(|v| usize::try_from(v).ok())
            .unwrap_or(0);

        let mut stmt = guard
            .conn
            .prepare(
                "SELECT id, title_nonce, title_ciphertext, meta_nonce, meta_ciphertext,
                        category, lock_scope, use_count, updated_at
                 FROM notes
                 WHERE deleted_at IS NULL
                 ORDER BY is_pinned DESC, use_count DESC, updated_at DESC
                 LIMIT 64",
            )
            .map_err(|e| PanomError::Database(format!("Not bağlam sorgu hatası: {e}")))?;

        let rows: Vec<RawNoteMetaRow> = stmt
            .query_map([], |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                    r.get(6)?,
                    r.get(7)?,
                    r.get(8)?,
                ))
            })
            .map_err(|e| PanomError::Database(format!("Not bağlam satır hatası: {e}")))?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| PanomError::Database(format!("Not bağlam okuma hatası: {e}")))?;

        let notes = rows
            .into_iter()
            .map(|row| decrypt_note_rank_meta_row(&guard.local_dek, guard.vault_dek.as_ref(), row))
            .collect();

        Ok((notes, totp_count, vault_unlocked))
    }

    pub fn load_note_rank_meta_by_ids(&self, ids: &[String]) -> PanomResult<Vec<NoteRankMeta>> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let guard = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut stmt = guard
            .conn
            .prepare(
                "SELECT id, title_nonce, title_ciphertext, meta_nonce, meta_ciphertext,
                        category, lock_scope, use_count, updated_at
                 FROM notes
                 WHERE id = ?1 AND deleted_at IS NULL",
            )
            .map_err(|e| PanomError::Database(format!("Not ID bağlam sorgu hatası: {e}")))?;

        let mut out = Vec::with_capacity(ids.len());
        for note_id in ids {
            if let Ok(row) = stmt.query_row(params![note_id], |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                    r.get(6)?,
                    r.get(7)?,
                    r.get(8)?,
                ))
            }) {
                out.push(decrypt_note_rank_meta_row(
                    &guard.local_dek,
                    guard.vault_dek.as_ref(),
                    row,
                ));
            }
        }
        Ok(out)
    }

    #[cfg(test)]
    pub(crate) fn query_raw_affinity_hash_for_test(
        conn: &rusqlite::Connection,
        item_id: &str,
    ) -> Vec<Vec<u8>> {
        let Ok(mut stmt) =
            conn.prepare("SELECT context_key_hash FROM context_usage_affinity WHERE item_id = ?1")
        else {
            return Vec::new();
        };
        stmt.query_map(params![item_id], |r| r.get::<_, Vec<u8>>(0))
            .map(|iter| iter.filter_map(Result::ok).collect())
            .unwrap_or_default()
    }
}

/// Removes orphaned `context_usage_affinity` entries whose target clipboard item/note was deleted,
/// plus stale single-use entries older than 90 days (`H-03`).
pub(crate) fn cleanup_orphan_context_affinity(conn: &rusqlite::Connection, now_ms: i64) -> usize {
    let mut removed = 0_usize;
    let cutoff_90d = now_ms.saturating_sub(90 * 86_400_000);
    if let Ok(n) = conn.execute(
        "DELETE FROM context_usage_affinity
         WHERE item_type = 'clipboard'
           AND NOT EXISTS (
               SELECT 1 FROM clipboard_items c
               WHERE c.id = context_usage_affinity.item_id AND c.deleted_at IS NULL
           )",
        [],
    ) {
        removed += n;
    }
    if let Ok(n) = conn.execute(
        "DELETE FROM context_usage_affinity
         WHERE item_type = 'note'
           AND NOT EXISTS (
               SELECT 1 FROM notes n
               WHERE n.id = context_usage_affinity.item_id AND n.deleted_at IS NULL
           )",
        [],
    ) {
        removed += n;
    }
    if let Ok(n) = conn.execute(
        "DELETE FROM context_usage_affinity
         WHERE item_type = 'totp'
           AND NOT EXISTS (
               SELECT 1 FROM totp_entries t
               WHERE t.id = context_usage_affinity.item_id AND t.deleted_at IS NULL
           )",
        [],
    ) {
        removed += n;
    }
    if let Ok(n) = conn.execute(
        "DELETE FROM context_usage_affinity
         WHERE use_count <= 1 AND skip_count = 0 AND last_used_at < ?1",
        params![cutoff_90d],
    ) {
        removed += n;
    }
    removed
}
