use std::collections::{HashMap, HashSet};
use std::time::Instant;

use rusqlite::{Connection, OptionalExtension, params};

use serde::{Deserialize, Serialize};
use zeroize::Zeroize;

use super::blobs::read_encrypted_blob;
use super::crypto::{PinnedKey, decrypt_field, encrypt_field};
use super::search::{
    ParsedSearchQuery, SearchDocKind, SearchDocScope, parse_search_query, turkish_ascii_fold,
    turkish_fold,
};
use super::totp_store::TotpLiveRecord;
use super::vault::has_vault_configured;
use super::{
    DecryptedClipSummary, FolderRecord, NoteBlockRecord, SourceMeta, StorageEngine, StorageInner,
    now_epoch_ms,
};
use crate::error::{PanomError, PanomResult};
use crate::security_win32::VaultProtectionCounts;
use crate::totp::TotpConfig;

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub(crate) struct NoteEncryptedMeta {
    #[serde(default)]
    pub target_domains: Vec<String>,
    #[serde(default)]
    pub tags: Vec<String>,
}

#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NoteSummaryRecord {
    pub id: String,
    pub folder_id: Option<String>,
    pub title: String,
    pub category: String,
    pub lock_scope: String,
    pub is_locked: bool,
    pub needs_unlock: bool,
    pub has_secret_block: bool,
    pub is_pinned: bool,
    pub target_domains: Vec<String>,
    pub tags: Vec<String>,
    pub block_count: usize,
    pub todo_total: usize,
    pub todo_done: usize,
    pub preview: String,
    pub profile_id: Option<String>,
    pub use_count: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpsertNoteInput {
    pub id: Option<String>,
    pub folder_id: Option<String>,
    pub title: String,
    pub category: String,
    pub is_locked: bool,
    pub target_domains: Vec<String>,
    pub tags: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateNoteBlockInput {
    pub block_id: String,
    pub block_type: String,
    pub label: Option<String>,
    pub content: String,
    pub is_locked: bool,
    pub is_checked: Option<bool>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TrashedNoteRecord {
    pub id: String,
    pub title: String,
    pub preview: String,
    pub category_name: String,
    pub deleted_at: i64,
    pub days_left: i64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UnifiedSearchResponse {
    pub clips: Vec<DecryptedClipSummary>,
    pub notes: Vec<NoteSummaryRecord>,
    pub totp: Vec<TotpLiveRecord>,
    pub parsed_query: ParsedSearchQuery,
    pub elapsed_us: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NoteBlockDraft {
    pub block_type: String,
    pub label: Option<String>,
    pub content: String,
    #[serde(default)]
    pub is_locked: bool,
    #[serde(default)]
    pub is_checked: Option<bool>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NoteVersionRecord {
    pub id: String,
    pub note_id: String,
    pub title: String,
    pub blocks: Vec<NoteBlockDraft>,
    pub created_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CustomTemplateRecord {
    pub id: String,
    pub name: String,
    pub icon: String,
    pub category_hint: String,
    pub blocks: Vec<NoteBlockDraft>,
    pub created_at: i64,
    pub updated_at: i64,
}

fn pack_version_blob(
    key: &PinnedKey,
    use_vault: bool,
    aad: &str,
    plaintext: &[u8],
) -> PanomResult<Vec<u8>> {
    let (nonce, ct) = encrypt_field(key, aad, plaintext)?;
    let nlen = u8::try_from(nonce.len())
        .map_err(|_| PanomError::Crypto("Nonce uzunluğu geçersiz".to_owned()))?;
    let mut out = Vec::with_capacity(2 + nonce.len() + ct.len());
    out.push(u8::from(use_vault));
    out.push(nlen);
    out.extend_from_slice(&nonce);
    out.extend_from_slice(&ct);
    Ok(out)
}

fn unpack_version_blob(
    local_dek: &PinnedKey,
    vault_dek: Option<&PinnedKey>,
    ver_id: &str,
    field: &str,
    blob: &[u8],
) -> PanomResult<Vec<u8>> {
    if blob.len() < 3 {
        return Err(PanomError::Crypto("Bozuk sürüm verisi".to_owned()));
    }
    let use_vault = blob[0] != 0;
    let nlen = usize::from(blob[1]);
    if blob.len() < 2 + nlen {
        return Err(PanomError::Crypto("Eksik sürüm nonce verisi".to_owned()));
    }
    let nonce = &blob[2..2 + nlen];
    let ct = &blob[2 + nlen..];
    let (key, scope) = if use_vault {
        let vk = vault_dek.ok_or(PanomError::VaultLocked)?;
        (vk, "vault_dek")
    } else {
        (local_dek, "local_dek")
    };
    let aad = format!("panom-v1|note_versions|{ver_id}|{field}|{scope}");
    decrypt_field(key, &aad, nonce, ct).map(|z| z.to_vec())
}

pub(crate) fn pick_default_folder_id_conn(conn: &Connection) -> Option<String> {
    conn.query_row(
        "SELECT id FROM folders
         WHERE deleted_at IS NULL AND is_locked = 0
         ORDER BY sort_order ASC, created_at ASC
         LIMIT 1",
        [],
        |r| r.get::<_, String>(0),
    )
    .optional()
    .ok()
    .flatten()
    .or_else(|| {
        conn.query_row(
            "SELECT id FROM folders
             WHERE deleted_at IS NULL
             ORDER BY sort_order ASC, created_at ASC
             LIMIT 1",
            [],
            |r| r.get::<_, String>(0),
        )
        .optional()
        .ok()
        .flatten()
    })
}

pub(crate) fn repair_orphan_notes_conn(conn: &Connection) -> usize {
    let has_orphans: bool = conn
        .query_row(
            "SELECT EXISTS(
                SELECT 1 FROM notes
                WHERE deleted_at IS NULL
                  AND (
                    folder_id IS NULL
                    OR TRIM(folder_id) = ''
                    OR folder_id NOT IN (SELECT id FROM folders WHERE deleted_at IS NULL)
                  )
            )",
            [],
            |r| r.get::<_, i64>(0),
        )
        .is_ok_and(|v| v != 0);
    if !has_orphans {
        return 0;
    }
    let Some(default_fid) = pick_default_folder_id_conn(conn) else {
        return 0;
    };
    conn.execute(
        "UPDATE notes
         SET folder_id = ?1
         WHERE deleted_at IS NULL
           AND (
             folder_id IS NULL
             OR TRIM(folder_id) = ''
             OR folder_id NOT IN (SELECT id FROM folders WHERE deleted_at IS NULL)
           )",
        params![default_fid],
    )
    .unwrap_or(0)
}

fn resolve_or_create_folder_id_conn(
    conn: &Connection,
    local_dek: &PinnedKey,
    requested: Option<&str>,
    now: i64,
) -> PanomResult<String> {
    if let Some(req) = requested.map(str::trim).filter(|s| !s.is_empty()) {
        let exists: bool = conn
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM folders WHERE id = ?1 AND deleted_at IS NULL)",
                params![req],
                |r| r.get::<_, i64>(0),
            )
            .is_ok_and(|v| v != 0);
        if exists {
            return Ok(req.to_owned());
        }
    }
    if let Some(existing_default) = pick_default_folder_id_conn(conn) {
        return Ok(existing_default);
    }
    let id = uuid::Uuid::now_v7().to_string();
    let aad = format!("panom-v1|folders|{id}|name|local_dek");
    let (nonce, ct) = encrypt_field(local_dek, &aad, "Genel".as_bytes())?;
    conn.execute(
        "INSERT INTO folders (id, name_nonce, name_ciphertext, sort_order, is_locked, created_at, updated_at)
         VALUES (?1, ?2, ?3, 0, 0, ?4, ?4)",
        params![id, nonce, ct, now],
    )
    .map_err(|e| PanomError::Database(format!("Varsayılan klasör oluşturma hatası: {e}")))?;
    Ok(id)
}

impl StorageEngine {
    pub fn create_folder(&self, name: &str, is_locked: bool) -> PanomResult<String> {
        self.create_folder_with_meta(name, is_locked, None, None)
    }

    pub fn create_folder_with_meta(
        &self,
        name: &str,
        is_locked: bool,
        color: Option<&str>,
        icon: Option<&str>,
    ) -> PanomResult<String> {
        self.create_folder_with_parent(name, is_locked, color, icon, None)
    }

    pub fn create_folder_with_parent(
        &self,
        name: &str,
        is_locked: bool,
        color: Option<&str>,
        icon: Option<&str>,
        parent_id: Option<&str>,
    ) -> PanomResult<String> {
        let mut guard = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if is_locked && guard.vault_dek.is_none() {
            return Err(PanomError::VaultLocked);
        }
        let clean_parent = parent_id
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned);
        if let Some(ref pid) = clean_parent {
            let exists: Option<i64> = guard
                .conn
                .query_row(
                    "SELECT 1 FROM folders WHERE id = ?1 AND deleted_at IS NULL",
                    params![pid],
                    |r| r.get(0),
                )
                .optional()
                .map_err(|e| PanomError::Database(format!("Üst klasör kontrol hatası: {e}")))?;
            if exists.is_none() {
                return Err(PanomError::Database("Üst klasör bulunamadı".to_owned()));
            }
        }
        let clean_color = sanitize_folder_color(color);
        let clean_icon = icon
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| s.chars().take(16).collect::<String>());
        let id = uuid::Uuid::now_v7().to_string();
        let now = now_epoch_ms();
        let key = if is_locked {
            guard.vault_last_activity = Some(Instant::now());
            guard.vault_dek.as_ref().ok_or(PanomError::VaultLocked)?
        } else {
            &guard.local_dek
        };
        let scope = if is_locked { "vault_dek" } else { "local_dek" };
        let aad = format!("panom-v1|folders|{id}|name|{scope}");
        let (nonce, ct) = encrypt_field(key, &aad, name.as_bytes())?;
        guard
            .conn
            .execute(
                "INSERT INTO folders (id, name_nonce, name_ciphertext, icon, color, sort_order, is_locked, parent_id, created_at, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, 0, ?6, ?7, ?8, ?8)",
                params![id, nonce, ct, clean_icon, clean_color, i64::from(is_locked), clean_parent, now],
            )
            .map_err(|e| PanomError::Database(format!("Klasör oluşturma hatası: {e}")))?;
        drop(guard);
        self.bump_mutation_gen();
        Ok(id)
    }

    pub fn list_folders(&self) -> PanomResult<Vec<FolderRecord>> {
        let guard = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut rows = Vec::new();
        {
            let mut stmt = guard
                .conn
                .prepare(
                    "SELECT id, name_nonce, name_ciphertext, sort_order, is_locked, created_at, updated_at, profile_id, color, icon, parent_id
                     FROM folders
                     WHERE deleted_at IS NULL
                     ORDER BY sort_order ASC, created_at ASC",
                )
                .map_err(|e| PanomError::Database(format!("Klasör listeleme hatası: {e}")))?;
            let iter = stmt
                .query_map([], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, Vec<u8>>(1)?,
                        r.get::<_, Vec<u8>>(2)?,
                        r.get::<_, i64>(3)?,
                        r.get::<_, i64>(4)? != 0,
                        r.get::<_, i64>(5)?,
                        r.get::<_, i64>(6)?,
                        r.get::<_, Option<String>>(7).unwrap_or(None),
                        r.get::<_, Option<String>>(8).unwrap_or(None),
                        r.get::<_, Option<String>>(9).unwrap_or(None),
                        r.get::<_, Option<String>>(10).unwrap_or(None),
                    ))
                })
                .map_err(|e| PanomError::Database(format!("Klasör satır hatası: {e}")))?;
            for row in iter {
                rows.push(
                    row.map_err(|e| PanomError::Database(format!("Klasör okuma hatası: {e}")))?,
                );
            }
        }

        let mut out = Vec::with_capacity(rows.len());
        for (id, nonce, ct, sort_order, is_locked, created_at, updated_at, profile_id, color, icon, parent_id) in rows {
            let name = if is_locked {
                if let Some(vk) = guard.vault_dek.as_ref() {
                    let aad = format!("panom-v1|folders|{id}|name|vault_dek");
                    let plain = decrypt_field(vk, &aad, &nonce, &ct)?;
                    String::from_utf8_lossy(&plain).into_owned()
                } else {
                    "Kilitli Klasör".to_owned()
                }
            } else {
                let aad = format!("panom-v1|folders|{id}|name|local_dek");
                let plain = decrypt_field(&guard.local_dek, &aad, &nonce, &ct)?;
                String::from_utf8_lossy(&plain).into_owned()
            };
            out.push(FolderRecord {
                id,
                name,
                sort_order,
                is_locked,
                parent_id,
                profile_id,
                color,
                icon,
                created_at,
                updated_at,
            });
        }
        Ok(out)
    }

    pub fn delete_folder(&self, id: &str) -> PanomResult<bool> {
        self.delete_folder_with_strategy(id, None, false)
    }

    pub fn delete_folder_with_strategy(
        &self,
        id: &str,
        reassign_to_folder_id: Option<&str>,
        send_to_trash: bool,
    ) -> PanomResult<bool> {
        let mut guard = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let is_locked: Option<bool> = guard
            .conn
            .query_row(
                "SELECT is_locked FROM folders WHERE id = ?1 AND deleted_at IS NULL",
                params![id],
                |r| Ok(r.get::<_, i64>(0)? != 0),
            )
            .optional()
            .map_err(|e| PanomError::Database(format!("Klasör sorgu hatası: {e}")))?;
        let Some(locked) = is_locked else {
            return Ok(false);
        };
        if locked && guard.vault_dek.is_none() {
            return Err(PanomError::VaultLocked);
        }

        let target_folder = if send_to_trash {
            None
        } else if let Some(raw_target) = reassign_to_folder_id {
            resolve_reassign_target_folder(&guard.conn, id, raw_target, guard.vault_dek.is_none())?
        } else {
            None
        };

        if locked || target_folder.as_ref().is_some_and(|(_, tl)| *tl) {
            guard.vault_last_activity = Some(Instant::now());
        }

        let now = now_epoch_ms();
        let active_note_ids: Vec<String> = {
            let mut stmt = guard
                .conn
                .prepare("SELECT id FROM notes WHERE folder_id = ?1 AND deleted_at IS NULL")
                .map_err(|e| PanomError::Database(format!("Klasör not sorgu hatası: {e}")))?;
            stmt.query_map(params![id], |r| r.get(0))
                .map_err(|e| PanomError::Database(format!("Klasör not satır hatası: {e}")))?
                .filter_map(Result::ok)
                .collect()
        };

        let local_dek = guard.local_dek.clone();
        let vault_dek = guard.vault_dek.clone();
        let mut search_docs: Vec<(String, SearchDocScope, SearchDocKind, String)> = Vec::new();
        let mut removed_search_ids: Vec<String> = Vec::new();

        let parent_of_deleted: Option<String> = guard
            .conn
            .query_row(
                "SELECT parent_id FROM folders WHERE id = ?1 AND deleted_at IS NULL",
                params![id],
                |r| r.get(0),
            )
            .optional()
            .ok()
            .flatten()
            .flatten();

        let tx = guard
            .conn
            .transaction()
            .map_err(|e| PanomError::Database(format!("Klasör silme transaction hatası: {e}")))?;

        let promoted_parent = target_folder
            .as_ref()
            .map(|(tid, _)| tid.as_str())
            .or(parent_of_deleted.as_deref());
        tx.execute(
            "UPDATE folders SET parent_id = ?1, updated_at = ?2 WHERE parent_id = ?3 AND deleted_at IS NULL",
            params![promoted_parent, now, id],
        )
        .map_err(|e| PanomError::Database(format!("Alt klasör taşıma hatası: {e}")))?;

        let affected = apply_folder_delete_tx(
            &tx,
            id,
            send_to_trash,
            target_folder.as_ref().map(|(tid, tl)| (tid.as_str(), *tl)),
            locked,
            now,
            &active_note_ids,
            &local_dek,
            vault_dek.as_ref(),
            &mut search_docs,
        )?;
        if send_to_trash {
            removed_search_ids = active_note_ids;
        }

        tx.commit()
            .map_err(|e| PanomError::Database(format!("Klasör silme commit hatası: {e}")))?;

        for nid in removed_search_ids {
            guard.search.remove(&nid);
        }
        for (doc_id, scope, kind, txt) in search_docs {
            guard.search.upsert(&doc_id, scope, kind, &txt);
        }
        if locked {
            let _ = guard.conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);");
        }
        drop(guard);
        if affected > 0 {
            self.bump_mutation_gen();
        }
        Ok(affected > 0)
    }

    #[allow(clippy::too_many_lines)]
    pub fn create_note_block(
        &self,
        note_id: &str,
        title: &str,
        block_type: &str,
        label: Option<&str>,
        content: &str,
        is_locked: bool,
    ) -> PanomResult<String> {
        let mut guard = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if is_locked && guard.vault_dek.is_none() {
            return Err(PanomError::VaultLocked);
        }
        let now = now_epoch_ms();

        // Ensure parent note exists; locked notes MUST encrypt title + meta with vault_dek (C-04 fix).
        let existing_lock_scope: Option<String> = guard
            .conn
            .query_row(
                "SELECT lock_scope FROM notes WHERE id = ?1 AND deleted_at IS NULL",
                params![note_id],
                |r| r.get(0),
            )
            .optional()
            .map_err(|e| PanomError::Database(format!("Not sorgu hatası: {e}")))?;

        if let Some(ref ls) = existing_lock_scope
            && ls != "none"
            && guard.vault_dek.is_none()
        {
            return Err(PanomError::VaultLocked);
        }

        if existing_lock_scope.is_none() {
            let (note_key, note_scope, lock_scope) = if is_locked {
                (
                    guard.vault_dek.as_ref().ok_or(PanomError::VaultLocked)?,
                    "vault_dek",
                    "note",
                )
            } else {
                (&guard.local_dek, "local_dek", "none")
            };
            let (t_nonce, t_ct) = encrypt_field(
                note_key,
                &format!("panom-v1|notes|{note_id}|title|{note_scope}"),
                title.as_bytes(),
            )?;
            let (m_nonce, m_ct) = encrypt_field(
                note_key,
                &format!("panom-v1|notes|{note_id}|meta|{note_scope}"),
                b"{}",
            )?;
            guard
                .conn
                .execute(
                    "INSERT INTO notes (id, title_nonce, title_ciphertext, meta_nonce, meta_ciphertext, lock_scope, created_at, updated_at)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?7)",
                    params![
                        note_id,
                        t_nonce,
                        t_ct,
                        m_nonce,
                        m_ct,
                        lock_scope,
                        now
                    ],
                )
                .map_err(|e| PanomError::Database(format!("Not ekleme hatası: {e}")))?;
        }

        let next_order: i64 = guard
            .conn
            .query_row(
                "SELECT COALESCE(MAX(block_order), -1) + 1 FROM note_blocks
                 WHERE note_id = ?1 AND deleted_at IS NULL",
                params![note_id],
                |r| r.get(0),
            )
            .unwrap_or(0);

        let block_id = uuid::Uuid::now_v7().to_string();
        let eff_locked = is_locked || existing_lock_scope.as_deref() == Some("note");
        let (key, scope, doc_scope) = if eff_locked {
            let vk = guard.vault_dek.clone().ok_or(PanomError::VaultLocked)?;
            guard.vault_last_activity = Some(Instant::now());
            (vk, "vault_dek", SearchDocScope::Vault)
        } else {
            (guard.local_dek.clone(), "local_dek", SearchDocScope::Public)
        };

        let (c_nonce, c_ct) = encrypt_field(
            &key,
            &format!("panom-v1|note_blocks|{block_id}|content|{scope}"),
            content.as_bytes(),
        )?;
        let (l_nonce, l_ct) = if let Some(lbl) = label {
            let (ln, lc) = encrypt_field(
                &key,
                &format!("panom-v1|note_blocks|{block_id}|label|{scope}"),
                lbl.as_bytes(),
            )?;
            (Some(ln), Some(lc))
        } else {
            (None, None)
        };

        guard
            .conn
            .execute(
                "INSERT INTO note_blocks (
                    id, note_id, block_order, block_type, is_locked, key_scope,
                    label_nonce, label_ciphertext, nonce, ciphertext, updated_at
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
                params![
                    block_id,
                    note_id,
                    next_order,
                    block_type,
                    i64::from(eff_locked),
                    scope,
                    l_nonce,
                    l_ct,
                    c_nonce,
                    c_ct,
                    now
                ],
            )
            .map_err(|e| PanomError::Database(format!("Not bloğu ekleme hatası: {e}")))?;

        let idx_str = if block_type == "secret" {
            format!("{title} {}", label.unwrap_or(""))
        } else {
            format!("{} {} {content}", title, label.unwrap_or(""))
        };
        guard
            .search
            .upsert(&block_id, doc_scope, SearchDocKind::NoteBlock, &idx_str);
        drop(guard);
        self.bump_mutation_gen();

        Ok(block_id)
    }

    pub fn read_note_blocks(&self, note_id: &str) -> PanomResult<Vec<NoteBlockRecord>> {
        let mut guard = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let note_lock_scope: Option<String> = guard
            .conn
            .query_row(
                "SELECT lock_scope FROM notes WHERE id = ?1 AND deleted_at IS NULL",
                params![note_id],
                |r| r.get(0),
            )
            .optional()
            .map_err(|e| PanomError::Database(format!("Not kilit kontrol hatası: {e}")))?;
        if note_lock_scope.as_deref().is_some_and(|s| s != "none") && guard.vault_dek.is_none() {
            return Err(PanomError::VaultLocked);
        }
        let mut raw_rows = Vec::new();
        {
            let mut stmt = guard
                .conn
                .prepare(
                    "SELECT id, block_order, block_type, is_locked, key_scope,
                            label_nonce, label_ciphertext, nonce, ciphertext, is_checked
                     FROM note_blocks
                     WHERE note_id = ?1 AND deleted_at IS NULL
                     ORDER BY block_order ASC",
                )
                .map_err(|e| PanomError::Database(format!("Blok okuma hatası: {e}")))?;

            let rows = stmt
                .query_map(params![note_id], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, i64>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, i64>(3)? != 0,
                        r.get::<_, String>(4)?,
                        r.get::<_, Option<Vec<u8>>>(5)?,
                        r.get::<_, Option<Vec<u8>>>(6)?,
                        r.get::<_, Vec<u8>>(7)?,
                        r.get::<_, Vec<u8>>(8)?,
                        r.get::<_, Option<i64>>(9)?,
                    ))
                })
                .map_err(|e| PanomError::Database(format!("Blok satır hatası: {e}")))?;

            for row in rows {
                raw_rows.push(
                    row.map_err(|e| PanomError::Database(format!("Blok iterasyon hatası: {e}")))?,
                );
            }
        }

        let mut out = Vec::with_capacity(raw_rows.len());
        let mut used_vault = false;
        for (id, order, btype, is_locked, scope, l_n, l_c, c_n, c_ct, checked) in raw_rows {
            let key = if is_locked || scope == "vault_dek" {
                used_vault = true;
                guard.vault_dek.as_ref().ok_or(PanomError::VaultLocked)?
            } else {
                &guard.local_dek
            };
            let plain_bytes = decrypt_field(
                key,
                &format!("panom-v1|note_blocks|{id}|content|{scope}"),
                &c_n,
                &c_ct,
            )?;
            let content = String::from_utf8(plain_bytes.to_vec())
                .map_err(|e| PanomError::Crypto(format!("UTF-8 çözümleme hatası: {e}")))?;
            let label = if let (Some(ln), Some(lc)) = (l_n, l_c) {
                let lb = decrypt_field(
                    key,
                    &format!("panom-v1|note_blocks|{id}|label|{scope}"),
                    &ln,
                    &lc,
                )?;
                Some(String::from_utf8_lossy(&lb).into_owned())
            } else {
                None
            };
            out.push(NoteBlockRecord {
                id,
                note_id: note_id.to_owned(),
                block_order: order,
                block_type: btype,
                is_locked,
                label,
                content,
                is_checked: checked.map(|v| v != 0),
            });
        }
        if used_vault {
            guard.vault_last_activity = Some(Instant::now());
        }
        Ok(out)
    }

    pub fn read_note_title(&self, note_id: &str) -> PanomResult<String> {
        let mut guard = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let row: Option<(Vec<u8>, Vec<u8>, String)> = guard
            .conn
            .query_row(
                "SELECT title_nonce, title_ciphertext, lock_scope FROM notes
                 WHERE id = ?1 AND deleted_at IS NULL",
                params![note_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()
            .map_err(|e| PanomError::Database(format!("Not başlığı okuma hatası: {e}")))?;

        let Some((tn, tc, lock_scope)) = row else {
            return Err(PanomError::Database("Not bulunamadı".to_owned()));
        };
        if lock_scope == "note" {
            let vault_key = guard.vault_dek.as_ref().ok_or(PanomError::VaultLocked)?;
            let bytes = decrypt_field(
                vault_key,
                &format!("panom-v1|notes|{note_id}|title|vault_dek"),
                &tn,
                &tc,
            )?;
            guard.vault_last_activity = Some(Instant::now());
            return Ok(String::from_utf8_lossy(&bytes).into_owned());
        }
        let bytes = decrypt_field(
            &guard.local_dek,
            &format!("panom-v1|notes|{note_id}|title|local_dek"),
            &tn,
            &tc,
        )?;
        Ok(String::from_utf8_lossy(&bytes).into_owned())
    }

    pub fn touch_note_used(&self, note_id: &str) -> PanomResult<()> {
        let now = now_epoch_ms();
        let affected = {
            let guard = self
                .inner
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            guard
                .conn
                .execute(
                    "UPDATE notes
                     SET use_count = use_count + 1, updated_at = ?2
                     WHERE id = ?1 AND deleted_at IS NULL",
                    params![note_id, now],
                )
                .map_err(|e| PanomError::Database(format!("Not kullanım sayacı hatası: {e}")))?
        };
        if affected > 0 {
            self.bump_mutation_gen();
        }
        Ok(())
    }

    pub fn update_folder(&self, id: &str, name: &str) -> PanomResult<bool> {
        self.update_folder_with_meta(id, name, None, None)
    }

    pub fn update_folder_with_meta(
        &self,
        id: &str,
        name: &str,
        color: Option<&str>,
        icon: Option<&str>,
    ) -> PanomResult<bool> {
        let clean = name.trim();
        if clean.is_empty() {
            return Err(PanomError::Config("Klasör adı boş olamaz".to_owned()));
        }
        let mut guard = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let row_meta: Option<(bool, Option<String>, Option<String>)> = guard
            .conn
            .query_row(
                "SELECT is_locked, color, icon FROM folders WHERE id = ?1 AND deleted_at IS NULL",
                params![id],
                |r| Ok((r.get::<_, i64>(0)? != 0, r.get(1)?, r.get(2)?)),
            )
            .optional()
            .map_err(|e| PanomError::Database(format!("Klasör sorgu hatası: {e}")))?;
        let Some((is_locked, cur_color, cur_icon)) = row_meta else {
            return Ok(false);
        };
        let key = if is_locked {
            let vk = guard.vault_dek.clone().ok_or(PanomError::VaultLocked)?;
            guard.vault_last_activity = Some(Instant::now());
            vk
        } else {
            guard.local_dek.clone()
        };
        let scope = if is_locked { "vault_dek" } else { "local_dek" };
        let (nonce, ct) = encrypt_field(
            &key,
            &format!("panom-v1|folders|{id}|name|{scope}"),
            clean.as_bytes(),
        )?;
        let next_color = match color {
            Some(raw) => sanitize_folder_color(Some(raw)),
            None => cur_color,
        };
        let next_icon = match icon {
            Some(raw) => {
                let t = raw.trim();
                if t.is_empty() {
                    None
                } else {
                    Some(t.chars().take(16).collect::<String>())
                }
            }
            None => cur_icon,
        };
        let now = now_epoch_ms();
        let affected = guard
            .conn
            .execute(
                "UPDATE folders
                 SET name_nonce = ?2, name_ciphertext = ?3, color = ?4, icon = ?5, updated_at = ?6
                 WHERE id = ?1",
                params![id, nonce, ct, next_color, next_icon, now],
            )
            .map_err(|e| PanomError::Database(format!("Klasör güncelleme hatası: {e}")))?;
        drop(guard);
        if affected > 0 {
            self.bump_mutation_gen();
        }
        Ok(affected > 0)
    }

    pub fn reorder_folders(&self, ordered_ids: &[String]) -> PanomResult<()> {
        if ordered_ids.is_empty() {
            return Ok(());
        }
        let mut guard = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let tx = guard
            .conn
            .transaction()
            .map_err(|e| PanomError::Database(format!("Klasör sıralama transaction hatası: {e}")))?;
        for (idx, fid) in ordered_ids.iter().enumerate() {
            let order = i64::try_from(idx).unwrap_or(0);
            tx.execute(
                "UPDATE folders SET sort_order = ?2 WHERE id = ?1 AND deleted_at IS NULL",
                params![fid, order],
            )
            .map_err(|e| PanomError::Database(format!("Klasör sıralama hatası: {e}")))?;
        }
        tx.commit()
            .map_err(|e| PanomError::Database(format!("Klasör sıralama commit hatası: {e}")))?;
        drop(guard);
        self.bump_mutation_gen();
        Ok(())
    }

    #[allow(clippy::too_many_lines, clippy::type_complexity)]
    pub fn list_notes(
        &self,
        folder_id: Option<&str>,
        category: Option<&str>,
        pinned_only: bool,
    ) -> PanomResult<Vec<NoteSummaryRecord>> {
        let guard = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let _ = repair_orphan_notes_conn(&guard.conn);

        let mut sql = String::from(
            "SELECT id, folder_id, title_nonce, title_ciphertext, meta_nonce, meta_ciphertext,
                    category, lock_scope, is_pinned, use_count, updated_at, profile_id
             FROM notes
             WHERE deleted_at IS NULL",
        );
        if folder_id.is_some() {
            sql.push_str(" AND folder_id = ?1");
        }
        if pinned_only {
            sql.push_str(" AND is_pinned = 1");
        }
        sql.push_str(" ORDER BY CASE WHEN sort_order IS NULL THEN 1 ELSE 0 END ASC, sort_order ASC, is_pinned DESC, use_count DESC, updated_at DESC LIMIT 1000");

        let rows: Vec<(
            String,
            Option<String>,
            Vec<u8>,
            Vec<u8>,
            Vec<u8>,
            Vec<u8>,
            String,
            String,
            bool,
            i64,
            i64,
            Option<String>,
        )> = {
            let mut stmt = guard
                .conn
                .prepare(&sql)
                .map_err(|e| PanomError::Database(format!("Not listeleme hatası: {e}")))?;
            let map_row = |r: &rusqlite::Row<'_>| -> rusqlite::Result<_> {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                    r.get(6)?,
                    r.get(7)?,
                    r.get::<_, i64>(8)? != 0,
                    r.get(9)?,
                    r.get(10)?,
                    r.get(11).unwrap_or(None),
                ))
            };
            let iter = if let Some(fid) = folder_id {
                stmt.query_map(params![fid], map_row)
            } else {
                stmt.query_map([], map_row)
            }
            .map_err(|e| PanomError::Database(format!("Not sorgu hatası: {e}")))?;
            let mut tmp = Vec::new();
            for row in iter {
                tmp.push(row.map_err(|e| PanomError::Database(format!("Not satır hatası: {e}")))?);
            }
            tmp
        };

        if rows.is_empty() {
            return Ok(Vec::new());
        }
        let note_ids: Vec<&str> = rows.iter().map(|r| r.0.as_str()).collect();
        let placeholders = (1..=note_ids.len())
            .map(|i| format!("?{i}"))
            .collect::<Vec<_>>()
            .join(", ");

        let mut agg_map: HashMap<String, (usize, usize, usize, bool)> = HashMap::new();
        {
            let agg_sql = format!(
                "SELECT note_id,
                        COUNT(*),
                        COALESCE(SUM(CASE WHEN block_type = 'todo' THEN 1 ELSE 0 END), 0),
                        COALESCE(SUM(CASE WHEN block_type = 'todo' AND COALESCE(is_checked, 0) != 0 THEN 1 ELSE 0 END), 0),
                        COALESCE(MAX(CASE WHEN block_type = 'secret' OR is_locked != 0 THEN 1 ELSE 0 END), 0)
                 FROM note_blocks
                 WHERE deleted_at IS NULL AND note_id IN ({placeholders})
                 GROUP BY note_id"
            );
            let mut agg_stmt = guard
                .conn
                .prepare(&agg_sql)
                .map_err(|e| PanomError::Database(format!("Blok özet hatası: {e}")))?;
            let iter = agg_stmt
                .query_map(rusqlite::params_from_iter(note_ids.iter().copied()), |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, i64>(1)?,
                        r.get::<_, i64>(2)?,
                        r.get::<_, i64>(3)?,
                        r.get::<_, i64>(4)? != 0,
                    ))
                })
                .map_err(|e| PanomError::Database(format!("Blok özet satır hatası: {e}")))?;
            for item in iter {
                let (nid, cnt, ttot, tdone, has_sec) =
                    item.map_err(|e| PanomError::Database(format!("Blok özet iter hatası: {e}")))?;
                agg_map.insert(
                    nid,
                    (
                        usize::try_from(cnt).unwrap_or(0),
                        usize::try_from(ttot).unwrap_or(0),
                        usize::try_from(tdone).unwrap_or(0),
                        has_sec,
                    ),
                );
            }
        }

        #[allow(clippy::type_complexity)]
        let mut first_block_map: HashMap<String, (String, String, bool, String, Vec<u8>, Vec<u8>)> =
            HashMap::new();
        {
            let fb_sql = format!(
                "SELECT note_id, id, block_type, is_locked, key_scope, nonce, ciphertext
                 FROM note_blocks
                 WHERE deleted_at IS NULL AND note_id IN ({placeholders})
                 ORDER BY note_id ASC, block_order ASC"
            );
            let mut fb_stmt = guard
                .conn
                .prepare(&fb_sql)
                .map_err(|e| PanomError::Database(format!("İlk blok okuma hatası: {e}")))?;
            let iter = fb_stmt
                .query_map(rusqlite::params_from_iter(note_ids.iter().copied()), |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, i64>(3)? != 0,
                        r.get::<_, String>(4)?,
                        r.get::<_, Vec<u8>>(5)?,
                        r.get::<_, Vec<u8>>(6)?,
                    ))
                })
                .map_err(|e| PanomError::Database(format!("İlk blok satır hatası: {e}")))?;
            for item in iter {
                let (nid, bid, btype, blk_locked, bscope, bn, bc) =
                    item.map_err(|e| PanomError::Database(format!("İlk blok iter hatası: {e}")))?;
                first_block_map
                    .entry(nid)
                    .or_insert((bid, btype, blk_locked, bscope, bn, bc));
            }
        }

        let mut out = Vec::with_capacity(rows.len());
        let cat_filter = category.map(str::trim).filter(|c| !c.is_empty() && *c != "all");

        for (id, fid, tn, tc, mn, mc, cat, lock_scope, is_pinned, use_count, updated_at, profile_id) in rows {
            let is_locked = lock_scope != "none";
            let needs_unlock = is_locked && guard.vault_dek.is_none();
            if needs_unlock && (cat_filter.is_some() || pinned_only) {
                continue;
            }
            if let Some(req_cat) = cat_filter
                && !cat.eq_ignore_ascii_case(req_cat)
            {
                continue;
            }
            let (title, meta) = if is_locked {
                if let Some(ref vk) = guard.vault_dek {
                    let t = decrypt_field(vk, &format!("panom-v1|notes|{id}|title|vault_dek"), &tn, &tc)
                        .map_or_else(|_| "Kilitli Not".to_owned(), |b| String::from_utf8_lossy(&b).into_owned());
                    let m = decrypt_field(vk, &format!("panom-v1|notes|{id}|meta|vault_dek"), &mn, &mc)
                        .ok()
                        .and_then(|b| serde_json::from_slice::<NoteEncryptedMeta>(&b).ok())
                        .unwrap_or_default();
                    (t, m)
                } else {
                    ("Kilitli Not".to_owned(), NoteEncryptedMeta::default())
                }
            } else {
                let t = decrypt_field(&guard.local_dek, &format!("panom-v1|notes|{id}|title|local_dek"), &tn, &tc)
                    .map_or_else(|_| "Not".to_owned(), |b| String::from_utf8_lossy(&b).into_owned());
                let m = decrypt_field(&guard.local_dek, &format!("panom-v1|notes|{id}|meta|local_dek"), &mn, &mc)
                    .ok()
                    .and_then(|b| serde_json::from_slice::<NoteEncryptedMeta>(&b).ok())
                    .unwrap_or_default();
                (t, m)
            };

            let (block_count, todo_total, todo_done, has_secret_block) =
                agg_map.get(&id).copied().unwrap_or((0, 0, 0, false));

            let preview = if needs_unlock {
                "•••••• (Kilitli not)".to_owned()
            } else {
                match first_block_map.get(&id) {
                    Some((_, btype, _, _, _, _)) if btype == "secret" => {
                        "•••••• (Gizli alan)".to_owned()
                    }
                    Some((bid, _, blk_locked, bscope, bn, bc)) => {
                        if *blk_locked || bscope == "vault_dek" {
                            if let Some(ref vk) = guard.vault_dek {
                                decrypt_field(vk, &format!("panom-v1|note_blocks|{bid}|content|{bscope}"), bn, bc)
                                    .map_or_else(|_| "••••••".to_owned(), |b| {
                                        String::from_utf8_lossy(&b).chars().take(64).collect()
                                    })
                            } else {
                                "•••••• (Kilitli alan)".to_owned()
                            }
                        } else {
                            decrypt_field(&guard.local_dek, &format!("panom-v1|note_blocks|{bid}|content|{bscope}"), bn, bc)
                                .map_or_else(|_| String::new(), |b| {
                                    String::from_utf8_lossy(&b).chars().take(64).collect()
                                })
                        }
                    }
                    None => String::new(),
                }
            };

            out.push(NoteSummaryRecord {
                id,
                folder_id: fid,
                title,
                category: cat,
                lock_scope,
                is_locked,
                needs_unlock,
                has_secret_block,
                is_pinned,
                target_domains: meta.target_domains,
                tags: meta.tags,
                block_count,
                todo_total,
                todo_done,
                preview,
                profile_id,
                use_count,
                updated_at,
            });
        }

        Ok(out)
    }

    #[allow(clippy::too_many_lines)]
    pub fn upsert_note(&self, input: &UpsertNoteInput) -> PanomResult<String> {
        let title_clean = input.title.trim();
        if title_clean.is_empty() {
            return Err(PanomError::Config("Not başlığı boş olamaz".to_owned()));
        }
        let cat_clean = if input.category.trim().is_empty() {
            "general"
        } else {
            input.category.trim()
        };
        let mut guard = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let now = now_epoch_ms();
        let note_id = input
            .id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map_or_else(|| uuid::Uuid::now_v7().to_string(), str::to_owned);

        let resolved_folder_id = resolve_or_create_folder_id_conn(
            &guard.conn,
            &guard.local_dek,
            input.folder_id.as_deref(),
            now,
        )?;
        let clean_folder_id_owned = Some(resolved_folder_id);
        let clean_folder_id = clean_folder_id_owned.as_deref();
        let parent_folder_locked = clean_folder_id
            .map(|fid| folder_is_locked_conn(&guard.conn, fid))
            .transpose()?
            .unwrap_or(false);
        let eff_locked = input.is_locked || parent_folder_locked;

        let mut prev_locked = false;
        if let Some(existing_id) = input.id.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            let existing_row: Option<(String, Option<i64>)> = guard
                .conn
                .query_row(
                    "SELECT lock_scope, deleted_at FROM notes WHERE id = ?1",
                    params![existing_id],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()
                .map_err(|e| PanomError::Database(format!("Not kilit sorgu hatası: {e}")))?;
            if let Some((ls, deleted_at)) = existing_row {
                let was_locked = ls != "none";
                if was_locked && guard.vault_dek.is_none() {
                    return Err(PanomError::VaultLocked);
                }
                if deleted_at.is_none() {
                    prev_locked = was_locked;
                } else {
                    return Err(PanomError::Database(
                        "Silinmiş not ID'si yeniden kullanılamaz".to_owned(),
                    ));
                }
            }
        }

        let key = if eff_locked || prev_locked {
            let vk = guard.vault_dek.clone().ok_or(PanomError::VaultLocked)?;
            guard.vault_last_activity = Some(Instant::now());
            if eff_locked { vk } else { guard.local_dek.clone() }
        } else {
            guard.local_dek.clone()
        };
        let (key_scope, lock_scope, search_scope) = if eff_locked {
            ("vault_dek", "note", SearchDocScope::Vault)
        } else {
            ("local_dek", "none", SearchDocScope::Public)
        };

        let meta_obj = NoteEncryptedMeta {
            target_domains: input
                .target_domains
                .iter()
                .map(|d| d.trim().to_ascii_lowercase())
                .filter(|d| !d.is_empty())
                .collect(),
            tags: input
                .tags
                .iter()
                .map(|t| t.trim().to_owned())
                .filter(|t| !t.is_empty())
                .collect(),
        };
        let meta_bytes = serde_json::to_vec(&meta_obj)
            .map_err(|e| PanomError::Crypto(format!("Not metadata hatası: {e}")))?;
        let (tn, tc) = encrypt_field(
            &key,
            &format!("panom-v1|notes|{note_id}|title|{key_scope}"),
            title_clean.as_bytes(),
        )?;
        let (mn, mc) = encrypt_field(
            &key,
            &format!("panom-v1|notes|{note_id}|meta|{key_scope}"),
            &meta_bytes,
        )?;

        let local_dek = guard.local_dek.clone();
        let vault_dek_opt = guard.vault_dek.clone();
        let tx = guard
            .conn
            .transaction()
            .map_err(|e| PanomError::Database(format!("Not transaction hatası: {e}")))?;
        tx.execute(
            "INSERT INTO notes (
                id, folder_id, title_nonce, title_ciphertext,
                meta_nonce, meta_ciphertext, category, lock_scope,
                created_at, updated_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?9)
             ON CONFLICT(id) DO UPDATE SET
                folder_id = excluded.folder_id,
                title_nonce = excluded.title_nonce,
                title_ciphertext = excluded.title_ciphertext,
                meta_nonce = excluded.meta_nonce,
                meta_ciphertext = excluded.meta_ciphertext,
                category = excluded.category,
                lock_scope = excluded.lock_scope,
                updated_at = excluded.updated_at,
                deleted_at = NULL",
            params![
                note_id,
                clean_folder_id,
                tn,
                tc,
                mn,
                mc,
                cat_clean,
                lock_scope,
                now,
            ],
        )
        .map_err(|e| PanomError::Database(format!("Not kaydetme hatası: {e}")))?;

        let mut search_updates: Vec<(String, SearchDocScope, String)> = Vec::new();
        if prev_locked != eff_locked {
            let vk = vault_dek_opt.as_ref().ok_or(PanomError::VaultLocked)?;
            let _ = rekey_blocks_for_note_tx(
                &tx,
                &local_dek,
                vk,
                &note_id,
                title_clean,
                eff_locked,
                true,
                now,
                &mut search_updates,
            )?;
        } else if input.id.as_deref().is_some_and(|s| !s.trim().is_empty()) {
            let mut stmt = tx
                .prepare(
                    "SELECT id, block_type, is_locked, key_scope,
                            label_nonce, label_ciphertext, nonce, ciphertext
                     FROM note_blocks
                     WHERE note_id = ?1 AND deleted_at IS NULL",
                )
                .map_err(|e| PanomError::Database(format!("Blok indeks sorgu hatası: {e}")))?;
            let rows = stmt
                .query_map(params![note_id], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, i64>(2)? != 0,
                        r.get::<_, String>(3)?,
                        r.get::<_, Option<Vec<u8>>>(4)?,
                        r.get::<_, Option<Vec<u8>>>(5)?,
                        r.get::<_, Vec<u8>>(6)?,
                        r.get::<_, Vec<u8>>(7)?,
                    ))
                })
                .map_err(|e| PanomError::Database(format!("Blok indeks okuma hatası: {e}")))?;
            for r in rows {
                let (bid, btype, b_locked, b_scope, l_n, l_c, c_n, c_ct) =
                    r.map_err(|e| PanomError::Database(format!("Blok indeks iterasyon hatası: {e}")))?;
                let blk_is_vault = b_locked || b_scope == "vault_dek";
                let b_key = if blk_is_vault {
                    let Some(vk) = vault_dek_opt.as_ref() else {
                        // Editing an unlocked note while the vault is locked leaves locked child blocks
                        // sealed and excluded from public search until the vault is unlocked.
                        continue;
                    };
                    vk
                } else {
                    &local_dek
                };
                let b_doc_scope = if blk_is_vault {
                    SearchDocScope::Vault
                } else {
                    SearchDocScope::Public
                };
                let mut btxt = format!("{title_clean} ");
                if let (Some(ln), Some(lc)) = (l_n, l_c)
                    && let Ok(lb) = decrypt_field(
                        b_key,
                        &format!("panom-v1|note_blocks|{bid}|label|{b_scope}"),
                        &ln,
                        &lc,
                    )
                {
                    btxt.push_str(&String::from_utf8_lossy(&lb));
                    btxt.push(' ');
                }
                if btype != "secret"
                    && let Ok(cb) = decrypt_field(
                        b_key,
                        &format!("panom-v1|note_blocks|{bid}|content|{b_scope}"),
                        &c_n,
                        &c_ct,
                    )
                {
                    btxt.push_str(&String::from_utf8_lossy(&cb));
                }
                search_updates.push((bid, b_doc_scope, btxt));
            }
        }
        tx.commit()
            .map_err(|e| PanomError::Database(format!("Not commit hatası: {e}")))?;

        let idx_str = format!(
            "{title_clean} {cat_clean} {} {}",
            meta_obj.target_domains.join(" "),
            meta_obj.tags.join(" ")
        );
        guard
            .search
            .upsert(&note_id, search_scope, SearchDocKind::Note, &idx_str);
        for (bid, bscope, btxt) in search_updates {
            guard
                .search
                .upsert(&bid, bscope, SearchDocKind::NoteBlock, &btxt);
        }
        drop(guard);
        self.bump_mutation_gen();
        Ok(note_id)
    }

    /// Atomically converts multiple ordered clipboard items into a multi-block note inside one SQLite transaction (FAZ-61).
    #[allow(clippy::too_many_lines)]
    pub fn create_note_from_clips(
        &self,
        clip_ids: &[String],
        title: Option<&str>,
        folder_id: Option<&str>,
    ) -> PanomResult<String> {
        struct PreparedClipBlock {
            block_type: &'static str,
            label: String,
            content: zeroize::Zeroizing<String>,
            is_locked: bool,
        }
        let mut ordered_ids: Vec<String> = Vec::with_capacity(clip_ids.len().min(50));
        let mut seen_ids = HashSet::new();
        for raw in clip_ids {
            let clean = raw.trim();
            if clean.is_empty() || !seen_ids.insert(clean.to_owned()) {
                continue;
            }
            ordered_ids.push(clean.to_owned());
            if ordered_ids.len() >= 50 {
                break;
            }
        }
        if ordered_ids.is_empty() {
            return Err(PanomError::Config(
                "Not oluşturmak için en az 1 pano öğesi seçilmelidir".to_owned(),
            ));
        }

        let mut guard = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let now = now_epoch_ms();
        let vault_configured = has_vault_configured(&guard.conn);
        let resolved_folder_id = resolve_or_create_folder_id_conn(
            &guard.conn,
            &guard.local_dek,
            folder_id,
            now,
        )?;
        let parent_folder_locked = folder_is_locked_conn(&guard.conn, &resolved_folder_id)?;
        if parent_folder_locked && guard.vault_dek.is_none() {
            return Err(PanomError::VaultLocked);
        }

        let mut prepared_blocks: Vec<PreparedClipBlock> = Vec::with_capacity(ordered_ids.len());
        for (idx, cid) in ordered_ids.iter().enumerate() {
            type ClipBlobRow = (
                String,
                String,
                Vec<u8>,
                Vec<u8>,
                Option<String>,
                bool,
                String,
                Option<Vec<u8>>,
                Option<Vec<u8>>,
            );
            let row: Option<ClipBlobRow> = guard
                .conn
                .query_row(
                    "SELECT content_type, sensitivity, nonce, ciphertext, blob_path, is_locked, key_scope, ocr_nonce, ocr_ciphertext
                     FROM clipboard_items
                     WHERE id = ?1 AND deleted_at IS NULL
                       AND (expires_at IS NULL OR expires_at > ?2)",
                    params![cid, now],
                    |r| {
                        Ok((
                            r.get(0)?,
                            r.get(1)?,
                            r.get(2)?,
                            r.get(3)?,
                            r.get(4)?,
                            r.get::<_, i64>(5)? != 0,
                            r.get(6)?,
                            r.get(7)?,
                            r.get(8)?,
                        ))
                    },
                )
                .optional()
                .map_err(|e| PanomError::Database(format!("Pano öğesi sorgu hatası: {e}")))?;

            let Some((
                ctype,
                sensitivity,
                nonce,
                ciphertext,
                blob_path,
                item_locked,
                key_scope,
                ocr_nonce,
                ocr_ct,
            )) = row
            else {
                continue;
            };

            let item_vault = item_locked || key_scope == "vault_dek";
            if item_vault && guard.vault_dek.is_none() {
                return Err(PanomError::VaultLocked);
            }
            let (read_key, read_scope) = if item_vault {
                (
                    guard.vault_dek.clone().ok_or(PanomError::VaultLocked)?,
                    "vault_dek",
                )
            } else {
                (guard.local_dek.clone(), "local_dek")
            };

            let raw_text = if ctype == "image" {
                let (Some(on), Some(oc)) = (ocr_nonce, ocr_ct) else {
                    continue;
                };
                let ocr_bytes = decrypt_field(
                    &read_key,
                    &format!("panom-v1|clipboard_items|{cid}|ocr|{read_scope}"),
                    &on,
                    &oc,
                )?;
                zeroize::Zeroizing::new(String::from_utf8_lossy(&ocr_bytes).into_owned())
            } else {
                let bytes = if let Some(rel) = blob_path {
                    read_encrypted_blob(&guard.blobs_dir, &rel, &read_key, cid, "content", read_scope)?
                } else {
                    decrypt_field(
                        &read_key,
                        &format!("panom-v1|clipboard_items|{cid}|content|{read_scope}"),
                        &nonce,
                        &ciphertext,
                    )?
                };
                zeroize::Zeroizing::new(String::from_utf8_lossy(&bytes).into_owned())
            };

            if raw_text.trim().is_empty() {
                continue;
            }

            let is_sens = item_vault || sensitivity != "normal";
            if is_sens && vault_configured && guard.vault_dek.is_none() {
                return Err(PanomError::VaultLocked);
            }
            let blk_locked = parent_folder_locked || item_vault || (is_sens && guard.vault_dek.is_some());
            let lower_trim = raw_text.trim().to_ascii_lowercase();
            let block_type = if is_sens {
                "secret"
            } else if ctype == "url"
                || lower_trim.starts_with("http://")
                || lower_trim.starts_with("https://")
            {
                "url"
            } else if ctype == "iban" {
                "iban"
            } else {
                "text"
            };
            let label = match block_type {
                "secret" => format!("Gizli {}", idx + 1),
                "url" => format!("Bağlantı {}", idx + 1),
                "iban" => format!("IBAN {}", idx + 1),
                _ if ctype == "files" => format!("Dosyalar {}", idx + 1),
                _ => format!("Alan {}", idx + 1),
            };
            prepared_blocks.push(PreparedClipBlock {
                block_type,
                label,
                content: raw_text,
                is_locked: blk_locked,
            });
        }

        if prepared_blocks.is_empty() {
            return Err(PanomError::Config(
                "Seçili pano öğelerinde nota dönüştürülebilir metin bulunamadı".to_owned(),
            ));
        }

        let note_title = title
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map_or_else(
                || {
                    let first_public = prepared_blocks
                        .iter()
                        .find(|b| b.block_type != "secret" && !b.is_locked)
                        .map(|b| b.content.split_whitespace().collect::<Vec<_>>().join(" "))
                        .unwrap_or_default();
                    let short: String = first_public.chars().take(36).collect();
                    if short.is_empty() {
                        format!("Pano Paketi ({})", prepared_blocks.len())
                    } else if first_public.chars().count() > 36 {
                        format!("{short}…")
                    } else {
                        short
                    }
                },
                str::to_owned,
            );

        let note_id = uuid::Uuid::now_v7().to_string();
        let (note_key, note_scope, lock_scope, note_search_scope) = if parent_folder_locked {
            let vk = guard.vault_dek.clone().ok_or(PanomError::VaultLocked)?;
            guard.vault_last_activity = Some(Instant::now());
            (vk, "vault_dek", "note", SearchDocScope::Vault)
        } else {
            (guard.local_dek.clone(), "local_dek", "none", SearchDocScope::Public)
        };
        let meta_bytes = serde_json::to_vec(&NoteEncryptedMeta::default())
            .map_err(|e| PanomError::Crypto(format!("Not metadata hatası: {e}")))?;
        let (tn, tc) = encrypt_field(
            &note_key,
            &format!("panom-v1|notes|{note_id}|title|{note_scope}"),
            note_title.as_bytes(),
        )?;
        let (mn, mc) = encrypt_field(
            &note_key,
            &format!("panom-v1|notes|{note_id}|meta|{note_scope}"),
            &meta_bytes,
        )?;

        let local_dek = guard.local_dek.clone();
        let vault_dek_opt = guard.vault_dek.clone();
        let mut search_updates: Vec<(String, SearchDocScope, String)> =
            Vec::with_capacity(prepared_blocks.len());

        let tx = guard
            .conn
            .transaction()
            .map_err(|e| PanomError::Database(format!("Not paketi transaction hatası: {e}")))?;
        tx.execute(
            "INSERT INTO notes (
                id, folder_id, title_nonce, title_ciphertext,
                meta_nonce, meta_ciphertext, category, lock_scope,
                created_at, updated_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, 'general', ?7, ?8, ?8)",
            params![
                note_id,
                Some(resolved_folder_id.as_str()),
                tn,
                tc,
                mn,
                mc,
                lock_scope,
                now
            ],
        )
        .map_err(|e| PanomError::Database(format!("Not paketi ekleme hatası: {e}")))?;

        for (order_idx, blk) in prepared_blocks.iter().enumerate() {
            let block_id = uuid::Uuid::now_v7().to_string();
            let (b_key, b_scope, b_doc_scope) = if blk.is_locked {
                let vk = vault_dek_opt.as_ref().ok_or(PanomError::VaultLocked)?;
                (vk, "vault_dek", SearchDocScope::Vault)
            } else {
                (&local_dek, "local_dek", SearchDocScope::Public)
            };
            let (cn, cc) = encrypt_field(
                b_key,
                &format!("panom-v1|note_blocks|{block_id}|content|{b_scope}"),
                blk.content.as_bytes(),
            )?;
            let (ln, lc) = encrypt_field(
                b_key,
                &format!("panom-v1|note_blocks|{block_id}|label|{b_scope}"),
                blk.label.as_bytes(),
            )?;
            tx.execute(
                "INSERT INTO note_blocks (
                    id, note_id, block_order, block_type, is_locked, key_scope,
                    label_nonce, label_ciphertext, nonce, ciphertext, updated_at
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
                params![
                    block_id,
                    note_id,
                    i64::try_from(order_idx).unwrap_or(0),
                    blk.block_type,
                    i64::from(blk.is_locked),
                    b_scope,
                    ln,
                    lc,
                    cn,
                    cc,
                    now
                ],
            )
            .map_err(|e| PanomError::Database(format!("Blok paketi ekleme hatası: {e}")))?;
            let idx_str = if blk.block_type == "secret" {
                format!("{note_title} {}", blk.label)
            } else {
                format!("{note_title} {} {}", blk.label, blk.content.as_str())
            };
            search_updates.push((block_id, b_doc_scope, idx_str));
        }

        tx.commit()
            .map_err(|e| PanomError::Database(format!("Not paketi commit hatası: {e}")))?;

        guard.search.upsert(
            &note_id,
            note_search_scope,
            SearchDocKind::Note,
            &format!("{note_title} general"),
        );
        for (bid, bscope, btxt) in search_updates {
            guard
                .search
                .upsert(&bid, bscope, SearchDocKind::NoteBlock, &btxt);
        }
        drop(guard);
        self.bump_mutation_gen();
        Ok(note_id)
    }

    /// Re-validates before `paste_repeat_last` (FAZ-63) that a source note still exists,
    /// has not been moved to Trash, and is not currently locked while the Vault is locked.
    pub fn verify_note_paste_allowed(&self, note_id: &str) -> PanomResult<()> {
        let guard = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let row: Option<(Option<i64>, String, Option<String>)> = guard
            .conn
            .query_row(
                "SELECT deleted_at, lock_scope, folder_id FROM notes WHERE id = ?1",
                params![note_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()
            .map_err(|e| PanomError::Database(format!("Not doğrulama sorgu hatası: {e}")))?;

        let Some((deleted_at, lock_scope, folder_id)) = row else {
            return Err(PanomError::Config(
                "Tekrar basılacak not bulunamadı veya kalıcı olarak silinmiş".to_owned(),
            ));
        };
        if deleted_at.is_some() {
            return Err(PanomError::Config(
                "Tekrar basılacak not çöp kutusuna taşınmış".to_owned(),
            ));
        }

        let folder_locked = folder_id
            .as_deref()
            .is_some_and(|fid| folder_is_locked_conn(&guard.conn, fid).unwrap_or(false));
        let any_block_locked: bool = guard
            .conn
            .query_row(
                "SELECT EXISTS(
                    SELECT 1 FROM note_blocks
                    WHERE note_id = ?1 AND (is_locked != 0 OR key_scope = 'vault_dek')
                )",
                params![note_id],
                |r| r.get(0),
            )
            .unwrap_or(false);

        if (lock_scope != "none" || folder_locked || any_block_locked) && guard.vault_dek.is_none()
        {
            return Err(PanomError::VaultLocked);
        }
        Ok(())
    }

    pub fn delete_note(&self, id: &str) -> PanomResult<bool> {
        let mut guard = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let lock_scope: Option<String> = guard
            .conn
            .query_row(
                "SELECT lock_scope FROM notes WHERE id = ?1",
                params![id],
                |r| r.get(0),
            )
            .optional()
            .map_err(|e| PanomError::Database(format!("Not silme sorgu hatası: {e}")))?;
        let Some(ls) = lock_scope else {
            return Ok(false);
        };
        let has_locked_child_block: bool = guard
            .conn
            .query_row(
                "SELECT EXISTS(
                    SELECT 1 FROM note_blocks
                    WHERE note_id = ?1
                      AND (is_locked != 0 OR key_scope = 'vault_dek')
                 )",
                params![id],
                |r| Ok(r.get::<_, i64>(0)? != 0),
            )
            .unwrap_or(false);
        if (ls != "none" || has_locked_child_block) && guard.vault_dek.is_none() {
            return Err(PanomError::VaultLocked);
        }
        let block_ids: Vec<String> = {
            let mut stmt = guard
                .conn
                .prepare("SELECT id FROM note_blocks WHERE note_id = ?1")
                .map_err(|e| PanomError::Database(format!("Blok listesi hatası: {e}")))?;
            stmt.query_map(params![id], |r| r.get(0))
                .map_err(|e| PanomError::Database(format!("Blok satır hatası: {e}")))?
                .filter_map(Result::ok)
                .collect()
        };
        let affected = guard
            .conn
            .execute("DELETE FROM notes WHERE id = ?1", params![id])
            .map_err(|e| PanomError::Database(format!("Not silme hatası: {e}")))?;
        let _ = guard.conn.execute(
            "DELETE FROM context_usage_affinity WHERE item_type = 'note' AND item_id = ?1",
            params![id],
        );
        guard.search.remove(id);
        for bid in block_ids {
            guard.search.remove(&bid);
        }
        drop(guard);
        if affected > 0 {
            self.bump_mutation_gen();
        }
        Ok(affected > 0)
    }

    pub fn trash_note(&self, id: &str) -> PanomResult<bool> {
        let mut guard = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let lock_scope: Option<String> = guard
            .conn
            .query_row(
                "SELECT lock_scope FROM notes WHERE id = ?1",
                params![id],
                |r| r.get(0),
            )
            .optional()
            .map_err(|e| PanomError::Database(format!("Not çöp sorgu hatası: {e}")))?;
        let Some(ls) = lock_scope else {
            return Ok(false);
        };
        if ls != "none" && guard.vault_dek.is_none() {
            return Err(PanomError::VaultLocked);
        }
        let block_ids: Vec<String> = {
            let mut stmt = guard
                .conn
                .prepare("SELECT id FROM note_blocks WHERE note_id = ?1")
                .map_err(|e| PanomError::Database(format!("Blok listesi hatası: {e}")))?;
            stmt.query_map(params![id], |r| r.get(0))
                .map_err(|e| PanomError::Database(format!("Blok satır hatası: {e}")))?
                .filter_map(Result::ok)
                .collect()
        };
        let now = now_epoch_ms();
        let affected = guard
            .conn
            .execute(
                "UPDATE notes SET deleted_at = ?2, updated_at = ?2 WHERE id = ?1 AND deleted_at IS NULL",
                params![id, now],
            )
            .map_err(|e| PanomError::Database(format!("Not çöpe taşıma hatası: {e}")))?;
        guard.search.remove(id);
        for bid in block_ids {
            guard.search.remove(&bid);
        }
        drop(guard);
        if affected > 0 {
            self.bump_mutation_gen();
        }
        Ok(affected > 0)
    }

    pub fn restore_trashed_note(&self, id: &str) -> PanomResult<bool> {
        let guard = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let now = now_epoch_ms();
        let affected = guard
            .conn
            .execute(
                "UPDATE notes SET deleted_at = NULL, updated_at = ?2 WHERE id = ?1 AND deleted_at IS NOT NULL",
                params![id, now],
            )
            .map_err(|e| PanomError::Database(format!("Çöpten geri yükleme hatası: {e}")))?;
        let _ = repair_orphan_notes_conn(&guard.conn);
        drop(guard);
        if affected > 0 {
            self.bump_mutation_gen();
        }
        Ok(affected > 0)
    }

    pub fn empty_trash(&self) -> PanomResult<u64> {
        let mut guard = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let trashed_ids: Vec<String> = {
            let mut stmt = guard
                .conn
                .prepare("SELECT id FROM notes WHERE deleted_at IS NOT NULL")
                .map_err(|e| PanomError::Database(format!("Çöp temizleme sorgu hatası: {e}")))?;
            stmt.query_map([], |r| r.get(0))
                .map_err(|e| PanomError::Database(format!("Çöp satır okuma hatası: {e}")))?
                .filter_map(Result::ok)
                .collect()
        };
        if trashed_ids.is_empty() {
            return Ok(0);
        }
        let tx = guard
            .conn
            .transaction()
            .map_err(|e| PanomError::Database(format!("Çöp boşaltma transaction hatası: {e}")))?;
        for id in &trashed_ids {
            let _ = tx.execute("DELETE FROM note_versions WHERE note_id = ?1", params![id]);
            let _ = tx.execute("DELETE FROM note_blocks WHERE note_id = ?1", params![id]);
            let _ = tx.execute(
                "DELETE FROM context_usage_affinity WHERE item_type = 'note' AND item_id = ?1",
                params![id],
            );
        }
        let affected = tx
            .execute("DELETE FROM notes WHERE deleted_at IS NOT NULL", [])
            .map_err(|e| PanomError::Database(format!("Çöp kutusu silme hatası: {e}")))?;
        tx.commit()
            .map_err(|e| PanomError::Database(format!("Çöp boşaltma commit hatası: {e}")))?;
        for id in &trashed_ids {
            guard.search.remove(id);
        }
        drop(guard);
        if affected > 0 {
            self.bump_mutation_gen();
        }
        Ok(u64::try_from(affected).unwrap_or(0))
    }

    pub fn list_trashed_notes(&self) -> PanomResult<Vec<TrashedNoteRecord>> {
        type RawTrashRow = (
            String,
            Vec<u8>,
            Vec<u8>,
            String,
            String,
            i64,
            Option<String>,
            Option<Vec<u8>>,
            Option<Vec<u8>>,
            Option<i64>,
        );
        let guard = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let now = now_epoch_ms();
        let mut stmt = guard
            .conn
            .prepare(
                "SELECT n.id, n.title_nonce, n.title_ciphertext, n.lock_scope, n.category,
                        n.deleted_at, f.id, f.name_nonce, f.name_ciphertext, f.is_locked
                 FROM notes n
                 LEFT JOIN folders f ON f.id = n.folder_id AND f.deleted_at IS NULL
                 WHERE n.deleted_at IS NOT NULL
                 ORDER BY n.deleted_at DESC",
            )
            .map_err(|e| PanomError::Database(format!("Çöp listesi hazırlama hatası: {e}")))?;

        let raw_rows: Vec<RawTrashRow> = stmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, Vec<u8>>(1)?,
                    r.get::<_, Vec<u8>>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, String>(4)?,
                    r.get::<_, i64>(5)?,
                    r.get::<_, Option<String>>(6)?,
                    r.get::<_, Option<Vec<u8>>>(7)?,
                    r.get::<_, Option<Vec<u8>>>(8)?,
                    r.get::<_, Option<i64>>(9)?,
                ))
            })
            .map_err(|e| PanomError::Database(format!("Çöp listesi okuma hatası: {e}")))?
            .filter_map(Result::ok)
            .collect();
        drop(stmt);

        let mut out = Vec::with_capacity(raw_rows.len());
        for (id, tn, tc, lock_scope, category, deleted_at, fid, fn_, fc, fl) in raw_rows {
            let is_locked = lock_scope != "none";
            let title = decode_trashed_note_title(
                &guard.local_dek,
                guard.vault_dek.as_ref(),
                &id,
                is_locked,
                &tn,
                &tc,
            );
            let category_name = decode_trashed_folder_name(
                &guard.local_dek,
                guard.vault_dek.as_ref(),
                fid.as_deref(),
                fn_.as_deref(),
                fc.as_deref(),
                fl.unwrap_or(0) != 0,
                &category,
            );
            let preview = decode_trashed_note_preview(
                &guard.conn,
                &guard.local_dek,
                guard.vault_dek.as_ref(),
                &id,
                is_locked,
            );
            let remaining_ms = deleted_at
                .saturating_add(super::quota::TRASH_RETENTION_MS)
                .saturating_sub(now);
            let days_left = if remaining_ms == 0 {
                0
            } else {
                ((remaining_ms + 86_400_000 - 1) / 86_400_000).clamp(1, 30)
            };
            out.push(TrashedNoteRecord {
                id,
                title,
                preview,
                category_name,
                deleted_at,
                days_left,
            });
        }
        Ok(out)
    }

    pub fn toggle_note_pin(&self, id: &str, pinned: bool) -> PanomResult<bool> {
        let now = now_epoch_ms();
        let affected = {
            let guard = self
                .inner
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let lock_row: Option<(String, bool)> = guard
                .conn
                .query_row(
                    "SELECT n.lock_scope, COALESCE(f.is_locked, 0)
                     FROM notes n
                     LEFT JOIN folders f ON f.id = n.folder_id AND f.deleted_at IS NULL
                     WHERE n.id = ?1 AND n.deleted_at IS NULL",
                    params![id],
                    |r| Ok((r.get(0)?, r.get::<_, i64>(1)? != 0)),
                )
                .optional()
                .map_err(|e| PanomError::Database(format!("Not kilit sorgu hatası: {e}")))?;
            let has_locked_child: bool = guard
                .conn
                .query_row(
                    "SELECT EXISTS(
                        SELECT 1 FROM note_blocks
                        WHERE note_id = ?1 AND deleted_at IS NULL
                          AND (is_locked != 0 OR key_scope = 'vault_dek')
                     )",
                    params![id],
                    |r| Ok(r.get::<_, i64>(0)? != 0),
                )
                .unwrap_or(false);
            if (lock_row.is_some_and(|(ls, fl)| ls != "none" || fl) || has_locked_child)
                && guard.vault_dek.is_none()
            {
                return Err(PanomError::VaultLocked);
            }
            guard
                .conn
                .execute(
                    "UPDATE notes SET is_pinned = ?2, updated_at = ?3 WHERE id = ?1 AND deleted_at IS NULL",
                    params![id, i64::from(pinned), now],
                )
                .map_err(|e| PanomError::Database(format!("Not sabitleme hatası: {e}")))?
        };
        if affected > 0 {
            self.bump_mutation_gen();
        }
        Ok(affected > 0)
    }

    #[allow(clippy::too_many_lines)]
    pub fn update_note_block(&self, input: &UpdateNoteBlockInput) -> PanomResult<bool> {
        let mut guard = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let existing: Option<(String, bool, String)> = guard
            .conn
            .query_row(
                "SELECT note_id, is_locked, key_scope FROM note_blocks WHERE id = ?1 AND deleted_at IS NULL",
                params![input.block_id],
                |r| Ok((r.get(0)?, r.get::<_, i64>(1)? != 0, r.get(2)?)),
            )
            .optional()
            .map_err(|e| PanomError::Database(format!("Blok sorgu hatası: {e}")))?;
        let Some((note_id, was_locked, _old_scope)) = existing else {
            return Ok(false);
        };
        let parent_locked: bool = guard
            .conn
            .query_row(
                "SELECT n.lock_scope, COALESCE(f.is_locked, 0)
                 FROM notes n
                 LEFT JOIN folders f ON f.id = n.folder_id AND f.deleted_at IS NULL
                 WHERE n.id = ?1 AND n.deleted_at IS NULL",
                params![note_id],
                |r| {
                    let ls: String = r.get(0)?;
                    let fl: i64 = r.get(1)?;
                    Ok(ls != "none" || fl != 0)
                },
            )
            .optional()
            .map_err(|e| PanomError::Database(format!("Üst not kilit sorgu hatası: {e}")))?
            .unwrap_or(false);
        let eff_locked = input.is_locked || parent_locked;
        if (was_locked || eff_locked) && guard.vault_dek.is_none() {
            return Err(PanomError::VaultLocked);
        }
        let (key, scope, search_scope) = if eff_locked {
            guard.vault_last_activity = Some(Instant::now());
            (
                guard.vault_dek.clone().ok_or(PanomError::VaultLocked)?,
                "vault_dek",
                SearchDocScope::Vault,
            )
        } else {
            (guard.local_dek.clone(), "local_dek", SearchDocScope::Public)
        };

        let (cn, cc) = encrypt_field(
            &key,
            &format!("panom-v1|note_blocks|{}|content|{scope}", input.block_id),
            input.content.as_bytes(),
        )?;
        let (ln, lc) = if let Some(lbl) = input.label.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            let (n, c) = encrypt_field(
                &key,
                &format!("panom-v1|note_blocks|{}|label|{scope}", input.block_id),
                lbl.as_bytes(),
            )?;
            (Some(n), Some(c))
        } else {
            (None, None)
        };
        let now = now_epoch_ms();
        let affected = guard
            .conn
            .execute(
                "UPDATE note_blocks
                 SET block_type = ?2, is_locked = ?3, key_scope = ?4,
                     label_nonce = ?5, label_ciphertext = ?6,
                     nonce = ?7, ciphertext = ?8, is_checked = ?9, updated_at = ?10
                 WHERE id = ?1 AND deleted_at IS NULL",
                params![
                    input.block_id,
                    input.block_type,
                    i64::from(eff_locked),
                    scope,
                    ln,
                    lc,
                    cn,
                    cc,
                    input.is_checked.map(i64::from),
                    now,
                ],
            )
            .map_err(|e| PanomError::Database(format!("Blok güncelleme hatası: {e}")))?;
        let parent_title_row: Option<(String, Vec<u8>, Vec<u8>)> = guard
            .conn
            .query_row(
                "SELECT lock_scope, title_nonce, title_ciphertext FROM notes WHERE id = ?1 AND deleted_at IS NULL",
                params![note_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()
            .unwrap_or(None);
        let note_title = parent_title_row
            .and_then(|(nls, t_n, t_c)| {
                let nscope = if nls == "none" { "local_dek" } else { "vault_dek" };
                let nkey = if nls == "none" {
                    Some(&guard.local_dek)
                } else {
                    guard.vault_dek.as_ref()
                };
                nkey.and_then(|k| {
                    decrypt_field(k, &format!("panom-v1|notes|{note_id}|title|{nscope}"), &t_n, &t_c).ok()
                })
                .map(|b| String::from_utf8_lossy(&b).into_owned())
            })
            .unwrap_or_default();
        let idx_str = if input.block_type == "secret" {
            format!("{note_title} {}", input.label.as_deref().unwrap_or(""))
        } else {
            format!(
                "{note_title} {} {}",
                input.label.as_deref().unwrap_or(""),
                input.content
            )
        };
        guard.search.upsert(
            &input.block_id,
            search_scope,
            SearchDocKind::NoteBlock,
            &idx_str,
        );
        let _ = guard.conn.execute(
            "UPDATE notes SET updated_at = ?2 WHERE id = ?1",
            params![note_id, now],
        );
        drop(guard);
        if affected > 0 {
            self.bump_mutation_gen();
        }
        Ok(affected > 0)
    }

    pub fn delete_note_block(&self, block_id: &str) -> PanomResult<bool> {
        let mut guard = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let row: Option<(bool, String, String, bool)> = guard
            .conn
            .query_row(
                "SELECT nb.is_locked, nb.key_scope, n.lock_scope, COALESCE(f.is_locked, 0)
                 FROM note_blocks nb
                 JOIN notes n ON n.id = nb.note_id AND n.deleted_at IS NULL
                 LEFT JOIN folders f ON f.id = n.folder_id AND f.deleted_at IS NULL
                 WHERE nb.id = ?1 AND nb.deleted_at IS NULL",
                params![block_id],
                |r| {
                    Ok((
                        r.get::<_, i64>(0)? != 0,
                        r.get(1)?,
                        r.get(2)?,
                        r.get::<_, i64>(3)? != 0,
                    ))
                },
            )
            .optional()
            .map_err(|e| PanomError::Database(format!("Blok silme sorgu hatası: {e}")))?;
        let Some((blk_locked, blk_scope, note_scope, folder_locked)) = row else {
            return Ok(false);
        };
        let eff_locked = blk_locked || blk_scope == "vault_dek" || note_scope != "none" || folder_locked;
        if eff_locked && guard.vault_dek.is_none() {
            return Err(PanomError::VaultLocked);
        }
        let affected = guard
            .conn
            .execute("DELETE FROM note_blocks WHERE id = ?1", params![block_id])
            .map_err(|e| PanomError::Database(format!("Blok silme hatası: {e}")))?;
        guard.search.remove(block_id);
        if eff_locked {
            let _ = guard.conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);");
        }
        drop(guard);
        if affected > 0 {
            self.bump_mutation_gen();
        }
        Ok(affected > 0)
    }

    pub fn reorder_notes(&self, ordered_ids: &[String]) -> PanomResult<()> {
        if ordered_ids.is_empty() {
            return Ok(());
        }
        let mut guard = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let tx = guard
            .conn
            .transaction()
            .map_err(|e| PanomError::Database(format!("Not sıralama transaction hatası: {e}")))?;
        for (idx, nid) in ordered_ids.iter().enumerate() {
            let order = i64::try_from(idx).unwrap_or(0);
            tx.execute(
                "UPDATE notes SET sort_order = ?2 WHERE id = ?1 AND deleted_at IS NULL",
                params![nid, order],
            )
            .map_err(|e| PanomError::Database(format!("Not sıralama hatası: {e}")))?;
        }
        tx.commit()
            .map_err(|e| PanomError::Database(format!("Not sıralama commit hatası: {e}")))?;
        drop(guard);
        self.bump_mutation_gen();
        Ok(())
    }

    pub fn reorder_note_blocks(&self, note_id: &str, ordered_ids: &[String]) -> PanomResult<()> {
        let mut guard = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let lock_row: Option<(String, bool)> = guard
            .conn
            .query_row(
                "SELECT n.lock_scope, COALESCE(f.is_locked, 0)
                 FROM notes n
                 LEFT JOIN folders f ON f.id = n.folder_id AND f.deleted_at IS NULL
                 WHERE n.id = ?1 AND n.deleted_at IS NULL",
                params![note_id],
                |r| Ok((r.get(0)?, r.get::<_, i64>(1)? != 0)),
            )
            .optional()
            .map_err(|e| PanomError::Database(format!("Sıralama kilit sorgu hatası: {e}")))?;
        let has_locked_child: bool = guard
            .conn
            .query_row(
                "SELECT EXISTS(
                    SELECT 1 FROM note_blocks
                    WHERE note_id = ?1
                      AND (is_locked != 0 OR key_scope = 'vault_dek')
                 )",
                params![note_id],
                |r| Ok(r.get::<_, i64>(0)? != 0),
            )
            .unwrap_or(false);
        if (lock_row.is_some_and(|(ls, fl)| ls != "none" || fl) || has_locked_child)
            && guard.vault_dek.is_none()
        {
            return Err(PanomError::VaultLocked);
        }
        let tx = guard
            .conn
            .transaction()
            .map_err(|e| PanomError::Database(format!("Sıralama transaction hatası: {e}")))?;
        let now = now_epoch_ms();
        for (idx, bid) in ordered_ids.iter().enumerate() {
            let order = i64::try_from(idx).unwrap_or(0);
            tx.execute(
                "UPDATE note_blocks SET block_order = ?3, updated_at = ?4
                 WHERE id = ?1 AND note_id = ?2 AND deleted_at IS NULL",
                params![bid, note_id, order, now],
            )
            .map_err(|e| PanomError::Database(format!("Blok sıralama hatası: {e}")))?;
        }
        tx.commit()
            .map_err(|e| PanomError::Database(format!("Sıralama commit hatası: {e}")))?;
        drop(guard);
        self.bump_mutation_gen();
        Ok(())
    }

    pub fn toggle_note_block_checked(&self, block_id: &str, checked: bool) -> PanomResult<bool> {
        let now = now_epoch_ms();
        let affected = {
            let guard = self
                .inner
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let locked_tuple: Option<(bool, String, String, bool)> = guard
                .conn
                .query_row(
                    "SELECT nb.is_locked, nb.key_scope, COALESCE(n.lock_scope, 'none'), COALESCE(f.is_locked, 0)
                     FROM note_blocks nb
                     LEFT JOIN notes n ON n.id = nb.note_id
                     LEFT JOIN folders f ON f.id = n.folder_id AND f.deleted_at IS NULL
                     WHERE nb.id = ?1 AND nb.deleted_at IS NULL",
                    params![block_id],
                    |r| {
                        Ok((
                            r.get::<_, i64>(0)? != 0,
                            r.get::<_, String>(1)?,
                            r.get::<_, String>(2)?,
                            r.get::<_, i64>(3)? != 0,
                        ))
                    },
                )
                .optional()
                .map_err(|e| PanomError::Database(format!("Görev kilit sorgu hatası: {e}")))?;
            if let Some((blk_locked, blk_scope, note_scope, fld_locked)) = locked_tuple
                && (blk_locked || blk_scope == "vault_dek" || note_scope != "none" || fld_locked)
                && guard.vault_dek.is_none()
            {
                return Err(PanomError::VaultLocked);
            }
            guard
                .conn
                .execute(
                    "UPDATE note_blocks SET is_checked = ?2, updated_at = ?3
                     WHERE id = ?1 AND deleted_at IS NULL",
                    params![block_id, i64::from(checked), now],
                )
                .map_err(|e| PanomError::Database(format!("Görev işaretleme hatası: {e}")))?
        };
        if affected > 0 {
            self.bump_mutation_gen();
        }
        Ok(affected > 0)
    }

    pub fn create_note_from_template(
        &self,
        template_id: &str,
        folder_id: Option<&str>,
    ) -> PanomResult<String> {
        type BlockSeed<'a> = (&'a str, Option<&'a str>, &'a str, bool);
        let vault_configured = {
            let g = self
                .inner
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            has_vault_configured(&g.conn)
        };
        let (title, cat, is_locked, domains, blocks): (&str, &str, bool, Vec<String>, Vec<BlockSeed<'_>>) =
            match template_id.trim() {
                "bank_iban" => (
                    "Banka IBAN Kartı",
                    "iban",
                    false,
                    vec!["garantibbva.com.tr".to_owned()],
                    vec![
                        ("iban", Some("IBAN"), "TR00 0000 0000 0000 0000 0000 00", false),
                        ("text", Some("Alıcı Adı"), "Ad Soyad", false),
                    ],
                ),
                "site_login" => (
                    "Site Girişi (E-posta + Şifre + 2FA)",
                    "login",
                    vault_configured,
                    vec!["github.com".to_owned()],
                    vec![
                        ("text", Some("E-posta"), "kullanici@ornek.com", false),
                        ("secret", Some("Parola"), "DegistirilecekParola!", vault_configured),
                        ("code", Some("2FA / Yedek Kod"), "2FA hesabı veya yedek kod", vault_configured),
                    ],
                ),
                "address_invoice" => (
                    "Fatura & Teslimat Adresi",
                    "address",
                    false,
                    Vec::new(),
                    vec![
                        ("text", Some("Açık Adres"), "Atatürk Cad. No: 42/B Kadıköy İstanbul", false),
                        ("text", Some("Telefon"), "+90 555 000 00 00", false),
                    ],
                ),
                "todo_checklist" => (
                    "Günlük Kontrol Listesi",
                    "todo",
                    false,
                    Vec::new(),
                    vec![
                        ("todo", Some("Adım 1"), "Günlük yedek kontrolü", false),
                        ("todo", Some("Adım 2"), "Fatura ödemesini tamamla", false),
                    ],
                ),
                other => return self.create_note_from_custom_template(other, folder_id, vault_configured),
            };

        let note_id = self.upsert_note(&UpsertNoteInput {
            id: None,
            folder_id: folder_id.map(str::to_owned),
            title: title.to_owned(),
            category: cat.to_owned(),
            is_locked,
            target_domains: domains,
            tags: vec![cat.to_owned()],
        })?;
        for (btype, lbl, content, blk_locked) in blocks {
            let block_id = self.create_note_block(&note_id, title, btype, lbl, content, blk_locked)?;
            if btype == "todo" {
                let _ = self.toggle_note_block_checked(&block_id, false);
            }
        }
        Ok(note_id)
    }

    fn create_note_from_custom_template(
        &self,
        template_id: &str,
        folder_id: Option<&str>,
        vault_configured: bool,
    ) -> PanomResult<String> {
        let custom = self
            .list_custom_templates()
            .ok()
            .and_then(|list| list.into_iter().find(|t| t.id == template_id));
        let Some(tpl) = custom else {
            return Err(PanomError::Config(format!("Bilinmeyen şablon: {template_id}")));
        };
        let cat = if tpl.category_hint.is_empty() {
            "general".to_owned()
        } else {
            tpl.category_hint.clone()
        };
        let note_id = self.upsert_note(&UpsertNoteInput {
            id: None,
            folder_id: folder_id.map(str::to_owned),
            title: tpl.name.clone(),
            category: cat.clone(),
            is_locked: false,
            target_domains: Vec::new(),
            tags: vec![cat],
        })?;
        for blk in tpl.blocks {
            let bid = self.create_note_block(
                &note_id,
                &tpl.name,
                &blk.block_type,
                blk.label.as_deref(),
                &blk.content,
                blk.is_locked && vault_configured,
            )?;
            if blk.block_type == "todo"
                && let Some(checked) = blk.is_checked
            {
                let _ = self.toggle_note_block_checked(&bid, checked);
            }
        }
        Ok(note_id)
    }

    #[allow(clippy::too_many_lines)]
    pub fn unified_search(
        &self,
        raw_query: &str,
        totp_cfg: &TotpConfig,
        unix_secs: i64,
        limit: usize,
    ) -> PanomResult<UnifiedSearchResponse> {
        let t0 = Instant::now();
        let cap = limit.clamp(1, 200);
        let parsed = parse_search_query(raw_query);

        let search_clips = (parsed.kind_filter.is_none()
            || parsed.kind_filter == Some(SearchDocKind::ClipboardItem))
            && !parsed.todo_only;
        let search_notes = (parsed.kind_filter.is_none()
            || parsed.kind_filter == Some(SearchDocKind::Note)
            || parsed.kind_filter == Some(SearchDocKind::NoteBlock)
            || parsed.todo_only)
            && (parsed.content_tag.is_none()
                || matches!(parsed.content_tag, Some("iban" | "code" | "url" | "phone")));
        let search_totp = (parsed.kind_filter.is_none()
            || parsed.kind_filter == Some(SearchDocKind::Totp))
            && !parsed.pinned_only
            && !parsed.todo_only
            && parsed.content_tag.is_none();

        let clips = if search_clips {
            let fetch_limit = if parsed.domain_filter.is_some() {
                cap.saturating_mul(3).clamp(30, 200)
            } else {
                cap
            };
            let kind_arg = if parsed.secret_only {
                Some("secret")
            } else {
                parsed.content_tag
            };
            let mut found = if parsed.free_text.is_empty() {
                self.list_clipboard_items_filtered(kind_arg, parsed.pinned_only, fetch_limit)?
            } else {
                self.search_clipboard_items_filtered(
                    &parsed.free_text,
                    kind_arg,
                    parsed.pinned_only,
                    fetch_limit,
                )?
            };
            if parsed.secret_only
                || parsed.pinned_only
                || parsed.content_tag.is_some()
                || parsed.domain_filter.is_some()
                || !parsed.free_text.is_empty()
            {
                found.retain(|c| !c.needs_unlock);
            }
            if let Some(ref dom) = parsed.domain_filter {
                let dom_low = dom.to_ascii_lowercase();
                found.retain(|c| {
                    c.source_domain
                        .as_deref()
                        .is_some_and(|d| d.to_ascii_lowercase().contains(&dom_low))
                        || c.source_title
                            .as_deref()
                            .is_some_and(|t| t.to_ascii_lowercase().contains(&dom_low))
                });
            }
            found.truncate(cap);
            found
        } else {
            Vec::new()
        };

        let notes = if search_notes {
            let mut all_notes = self.list_notes(None, None, parsed.pinned_only)?;
            let has_metadata_or_text_query = parsed.pinned_only
                || parsed.todo_only
                || parsed.secret_only
                || parsed.content_tag.is_some()
                || parsed.domain_filter.is_some()
                || !parsed.free_text.is_empty();
            if has_metadata_or_text_query {
                all_notes.retain(|n| !n.needs_unlock);
            }
            if parsed.todo_only {
                all_notes.retain(|n| n.todo_total > 0);
            }
            if parsed.secret_only {
                all_notes.retain(|n| n.is_locked || n.has_secret_block);
            }
            if let Some(req_tag) = parsed.content_tag {
                let block_types_by_note = self.list_note_block_types_map()?;
                all_notes.retain(|n| {
                    n.category.eq_ignore_ascii_case(req_tag)
                        || block_types_by_note
                            .get(&n.id)
                            .is_some_and(|set| set.contains(req_tag))
                });
            }
            if let Some(ref dom) = parsed.domain_filter {
                let dom_low = dom.to_ascii_lowercase();
                all_notes.retain(|n| {
                    n.target_domains
                        .iter()
                        .any(|d| d.to_ascii_lowercase().contains(&dom_low))
                        || n.title.to_ascii_lowercase().contains(&dom_low)
                });
            }
            if !parsed.free_text.is_empty() {
                let matched_note_ids = self.resolve_note_ids_for_query(&parsed.free_text, cap * 3);
                let q_ascii = turkish_ascii_fold(&turkish_fold(&parsed.free_text));
                let mut rank_pos: HashMap<String, usize> =
                    HashMap::with_capacity(matched_note_ids.len());
                for (idx, nid) in matched_note_ids.iter().enumerate() {
                    rank_pos.entry(nid.clone()).or_insert(idx);
                }
                all_notes.retain(|n| {
                    rank_pos.contains_key(&n.id)
                        || turkish_ascii_fold(&turkish_fold(&n.title)).contains(&q_ascii)
                        || turkish_ascii_fold(&turkish_fold(&n.preview)).contains(&q_ascii)
                        || n.tags
                            .iter()
                            .any(|t| turkish_ascii_fold(&turkish_fold(t)).contains(&q_ascii))
                });
                all_notes.sort_by_key(|n| {
                    rank_pos
                        .get(&n.id)
                        .copied()
                        .unwrap_or(usize::MAX)
                });
            }
            all_notes.truncate(cap);
            all_notes
        } else {
            Vec::new()
        };

        let totp = if search_totp {
            let mut all_totp = self.list_totp_live(totp_cfg, unix_secs)?;
            if parsed.domain_filter.is_some() || !parsed.free_text.is_empty() {
                all_totp.retain(|t| !t.is_locked || t.code != "••••••");
            }
            if let Some(ref dom) = parsed.domain_filter {
                let dom_low = dom.to_ascii_lowercase();
                let dom_stem = dom_low.split('.').next().unwrap_or(dom_low.as_str());
                all_totp.retain(|t| {
                    let iss = turkish_ascii_fold(&turkish_fold(&t.issuer));
                    let acc = turkish_ascii_fold(&turkish_fold(&t.account_name));
                    iss.contains(&dom_low)
                        || acc.contains(&dom_low)
                        || (dom_stem.len() >= 3 && (iss.contains(dom_stem) || acc.contains(dom_stem)))
                });
            }
            if !parsed.free_text.is_empty() {
                let q_ascii = turkish_ascii_fold(&turkish_fold(&parsed.free_text));
                let hit_ids: HashSet<String> = {
                    let guard = self
                        .inner
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    let include_vault = guard.vault_dek.is_some();
                    guard
                        .search
                        .search(
                            &parsed.free_text,
                            include_vault,
                            Some(SearchDocKind::Totp),
                            cap * 3,
                        )
                        .into_iter()
                        .map(|h| h.id)
                        .collect()
                };
                all_totp.retain(|t| {
                    hit_ids.contains(&t.id)
                        || turkish_ascii_fold(&turkish_fold(&t.issuer)).contains(&q_ascii)
                        || turkish_ascii_fold(&turkish_fold(&t.account_name)).contains(&q_ascii)
                });
            }
            all_totp.truncate(cap);
            all_totp
        } else {
            Vec::new()
        };

        let elapsed_us = u64::try_from(t0.elapsed().as_micros()).unwrap_or(0);
        Ok(UnifiedSearchResponse {
            clips,
            notes,
            totp,
            parsed_query: parsed,
            elapsed_us,
        })
    }

    fn resolve_note_ids_for_query(&self, query: &str, cap: usize) -> Vec<String> {
        let guard = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let include_vault = guard.vault_dek.is_some();
        let note_hits = guard
            .search
            .search(query, include_vault, Some(SearchDocKind::Note), cap);
        let block_hits = guard
            .search
            .search(query, include_vault, Some(SearchDocKind::NoteBlock), cap);

        let mut merged: Vec<(String, u32)> = note_hits
            .into_iter()
            .map(|h| (h.id, h.score.saturating_add(10)))
            .collect();

        if !block_hits.is_empty() {
            let mut block_to_note: HashMap<String, String> = HashMap::new();
            if let Ok(mut stmt) = guard
                .conn
                .prepare("SELECT id, note_id FROM note_blocks WHERE deleted_at IS NULL")
                && let Ok(iter) = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
            {
                for item in iter.flatten() {
                    block_to_note.insert(item.0, item.1);
                }
            }
            for bh in block_hits {
                if let Some(parent_id) = block_to_note.get(&bh.id) {
                    merged.push((parent_id.clone(), bh.score));
                }
            }
        }
        merged.sort_by_key(|a| std::cmp::Reverse(a.1));
        let mut seen = HashSet::with_capacity(merged.len());
        let mut out = Vec::with_capacity(merged.len());
        for (nid, _) in merged {
            if seen.insert(nid.clone()) {
                out.push(nid);
            }
        }
        out
    }

    fn list_note_block_types_map(&self) -> PanomResult<HashMap<String, HashSet<String>>> {
        let guard = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let vault_unlocked = guard.vault_dek.is_some();
        let mut map: HashMap<String, HashSet<String>> = HashMap::new();
        let sql = if vault_unlocked {
            "SELECT DISTINCT b.note_id, b.block_type
             FROM note_blocks b
             JOIN notes n ON n.id = b.note_id AND n.deleted_at IS NULL
             WHERE b.deleted_at IS NULL"
        } else {
            "SELECT DISTINCT b.note_id, b.block_type
             FROM note_blocks b
             JOIN notes n ON n.id = b.note_id AND n.deleted_at IS NULL
             WHERE b.deleted_at IS NULL AND b.is_locked = 0 AND n.lock_scope = 'none'"
        };
        let mut stmt = guard
            .conn
            .prepare(sql)
            .map_err(|e| PanomError::Database(format!("Blok tip sorgu hatası: {e}")))?;
        let iter = stmt
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
            .map_err(|e| PanomError::Database(format!("Blok tip satır hatası: {e}")))?;
        for item in iter {
            let (nid, btype) =
                item.map_err(|e| PanomError::Database(format!("Blok tip iter hatası: {e}")))?;
            map.entry(nid).or_default().insert(btype.to_ascii_lowercase());
        }
        Ok(map)
    }

    /// Atomically locks or unlocks a folder and re-encrypts its name + all descendant notes and blocks
    /// between `local_dek` and `vault_dek` inside a single SQLite transaction.
    pub fn set_folder_locked(&self, folder_id: &str, locked: bool) -> PanomResult<usize> {
        let mut guard = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let vault_dek = guard.vault_dek.clone().ok_or(PanomError::VaultLocked)?;
        let local_dek = guard.local_dek.clone();

        let row: Option<(Vec<u8>, Vec<u8>, bool)> = guard
            .conn
            .query_row(
                "SELECT name_nonce, name_ciphertext, is_locked FROM folders
                 WHERE id = ?1 AND deleted_at IS NULL",
                params![folder_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get::<_, i64>(2)? != 0)),
            )
            .optional()
            .map_err(|e| PanomError::Database(format!("Klasör kilit sorgu hatası: {e}")))?;
        let Some((nn, nc, was_locked)) = row else {
            return Err(PanomError::Database("Klasör bulunamadı".to_owned()));
        };

        let (from_key, from_scope) = if was_locked {
            (&vault_dek, "vault_dek")
        } else {
            (&local_dek, "local_dek")
        };
        let (to_key, to_scope) = if locked {
            (&vault_dek, "vault_dek")
        } else {
            (&local_dek, "local_dek")
        };
        let name_plain = decrypt_field(
            from_key,
            &format!("panom-v1|folders|{folder_id}|name|{from_scope}"),
            &nn,
            &nc,
        )?;
        let (folder_nonce, folder_cipher) = encrypt_field(
            to_key,
            &format!("panom-v1|folders|{folder_id}|name|{to_scope}"),
            &name_plain,
        )?;

        let note_ids: Vec<String> = {
            let mut stmt = guard
                .conn
                .prepare("SELECT id FROM notes WHERE folder_id = ?1 AND deleted_at IS NULL")
                .map_err(|e| PanomError::Database(format!("Klasör not listesi hatası: {e}")))?;
            stmt.query_map(params![folder_id], |r| r.get(0))
                .map_err(|e| PanomError::Database(format!("Klasör not satır hatası: {e}")))?
                .filter_map(Result::ok)
                .collect()
        };

        let now = now_epoch_ms();
        let mut search_docs: Vec<(String, SearchDocScope, SearchDocKind, String)> = Vec::new();
        let tx = guard
            .conn
            .transaction()
            .map_err(|e| PanomError::Database(format!("Klasör kilit transaction hatası: {e}")))?;
        tx.execute(
            "UPDATE folders
             SET is_locked = ?2, name_nonce = ?3, name_ciphertext = ?4, updated_at = ?5
             WHERE id = ?1 AND deleted_at IS NULL",
            params![folder_id, i64::from(locked), folder_nonce, folder_cipher, now],
        )
        .map_err(|e| PanomError::Database(format!("Klasör kilit güncelleme hatası: {e}")))?;

        let mut updated_notes = 0_usize;
        for nid in note_ids {
            if rekey_note_and_blocks_tx(
                &tx,
                &local_dek,
                &vault_dek,
                &nid,
                locked,
                now,
                &mut search_docs,
            )? {
                updated_notes += 1;
            }
        }
        tx.commit()
            .map_err(|e| PanomError::Database(format!("Klasör kilit commit hatası: {e}")))?;

        for (doc_id, scope, kind, txt) in search_docs {
            guard.search.upsert(&doc_id, scope, kind, &txt);
        }
        if locked {
            let _ = guard.conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);");
        }
        guard.vault_last_activity = Some(Instant::now());
        drop(guard);
        self.bump_mutation_gen();
        Ok(updated_notes)
    }

    /// Atomically locks or unlocks a single note and all of its blocks inside one transaction.
    pub fn set_note_locked(&self, note_id: &str, locked: bool) -> PanomResult<usize> {
        let mut guard = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let vault_dek = guard.vault_dek.clone().ok_or(PanomError::VaultLocked)?;
        let local_dek = guard.local_dek.clone();
        if !locked {
            let parent_folder_locked: bool = guard
                .conn
                .query_row(
                    "SELECT COALESCE(f.is_locked, 0)
                     FROM notes n
                     LEFT JOIN folders f ON f.id = n.folder_id AND f.deleted_at IS NULL
                     WHERE n.id = ?1 AND n.deleted_at IS NULL",
                    params![note_id],
                    |r| Ok(r.get::<_, i64>(0)? != 0),
                )
                .optional()
                .map_err(|e| PanomError::Database(format!("Klasör kilit sorgu hatası: {e}")))?
                .unwrap_or(false);
            if parent_folder_locked {
                return Err(PanomError::Config(
                    "Kilitli klasör içindeki notun kilidi tek başına açılamaz; önce klasör kilidini açın"
                        .to_owned(),
                ));
            }
        }
        let now = now_epoch_ms();
        let mut search_docs: Vec<(String, SearchDocScope, SearchDocKind, String)> = Vec::new();
        let tx = guard
            .conn
            .transaction()
            .map_err(|e| PanomError::Database(format!("Not kilit transaction hatası: {e}")))?;
        let changed = rekey_note_and_blocks_tx(
            &tx,
            &local_dek,
            &vault_dek,
            note_id,
            locked,
            now,
            &mut search_docs,
        )?;
        tx.commit()
            .map_err(|e| PanomError::Database(format!("Not kilit commit hatası: {e}")))?;
        for (doc_id, scope, kind, txt) in search_docs {
            guard.search.upsert(&doc_id, scope, kind, &txt);
        }
        if locked {
            let _ = guard.conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);");
        }
        guard.vault_last_activity = Some(Instant::now());
        drop(guard);
        if changed {
            self.bump_mutation_gen();
        }
        Ok(usize::from(changed))
    }

    /// Atomically locks or unlocks all blocks belonging to `note_id` inside one transaction.
    pub fn set_note_all_blocks_locked(&self, note_id: &str, locked: bool) -> PanomResult<usize> {
        let mut guard = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let vault_dek = guard.vault_dek.clone().ok_or(PanomError::VaultLocked)?;
        let local_dek = guard.local_dek.clone();

        let note_row: Option<(Vec<u8>, Vec<u8>, String, bool)> = guard
            .conn
            .query_row(
                "SELECT n.title_nonce, n.title_ciphertext, n.lock_scope, COALESCE(f.is_locked, 0)
                 FROM notes n
                 LEFT JOIN folders f ON f.id = n.folder_id AND f.deleted_at IS NULL
                 WHERE n.id = ?1 AND n.deleted_at IS NULL",
                params![note_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get::<_, i64>(3)? != 0)),
            )
            .optional()
            .map_err(|e| PanomError::Database(format!("Not başlık sorgu hatası: {e}")))?;
        let Some((tn, tc, n_lock_scope, folder_locked)) = note_row else {
            return Err(PanomError::Database("Not bulunamadı".to_owned()));
        };
        if !locked && (n_lock_scope != "none" || folder_locked) {
            return Err(PanomError::Config(
                "Kilitli not veya klasör içindeki blokların kilidi tek başına açılamaz; önce notun kilidini açın"
                    .to_owned(),
            ));
        }
        let n_key_scope = if n_lock_scope == "none" { "local_dek" } else { "vault_dek" };
        let n_key = if n_lock_scope == "none" { &local_dek } else { &vault_dek };
        let title_plain = decrypt_field(
            n_key,
            &format!("panom-v1|notes|{note_id}|title|{n_key_scope}"),
            &tn,
            &tc,
        )?;
        let title_str = String::from_utf8_lossy(&title_plain).into_owned();

        let now = now_epoch_ms();
        let mut search_updates: Vec<(String, SearchDocScope, String)> = Vec::new();
        let tx = guard
            .conn
            .transaction()
            .map_err(|e| PanomError::Database(format!("Blok kilit transaction hatası: {e}")))?;
        let updated = rekey_blocks_for_note_tx(
            &tx,
            &local_dek,
            &vault_dek,
            note_id,
            &title_str,
            locked,
            false,
            now,
            &mut search_updates,
        )?;
        tx.commit()
            .map_err(|e| PanomError::Database(format!("Blok kilit commit hatası: {e}")))?;
        for (bid, bscope, btxt) in search_updates {
            guard
                .search
                .upsert(&bid, bscope, SearchDocKind::NoteBlock, &btxt);
        }
        if locked {
            let _ = guard.conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);");
        }
        guard.vault_last_activity = Some(Instant::now());
        drop(guard);
        if updated > 0 {
            self.bump_mutation_gen();
        }
        Ok(updated)
    }

    /// Returns 3+1 protection counts across folders, notes, note blocks, and locked clipboard items.
    pub fn vault_protection_counts(&self) -> VaultProtectionCounts {
        let guard = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let now = now_epoch_ms();
        let q = |sql: &str| -> usize {
            guard
                .conn
                .query_row(sql, [], |r| r.get::<_, i64>(0))
                .ok()
                .and_then(|v| usize::try_from(v).ok())
                .unwrap_or(0)
        };
        let locked_clips = guard
            .conn
            .query_row(
                "SELECT COUNT(*) FROM clipboard_items
                 WHERE deleted_at IS NULL AND is_locked != 0
                   AND (expires_at IS NULL OR expires_at > ?1)",
                params![now],
                |r| r.get::<_, i64>(0),
            )
            .ok()
            .and_then(|v| usize::try_from(v).ok())
            .unwrap_or(0);
        VaultProtectionCounts {
            locked_folders: q(
                "SELECT COUNT(*) FROM folders WHERE deleted_at IS NULL AND is_locked != 0",
            ),
            locked_notes: q(
                "SELECT COUNT(*) FROM notes WHERE deleted_at IS NULL AND lock_scope != 'none'",
            ),
            locked_blocks: q(
                "SELECT COUNT(*) FROM note_blocks WHERE deleted_at IS NULL AND is_locked != 0",
            ),
            locked_clips,
        }
    }

    pub fn save_note_version(&self, note_id: &str) -> PanomResult<Option<String>> {
        let Ok(title) = self.read_note_title(note_id) else {
            return Ok(None);
        };
        let blocks = self.read_note_blocks(note_id)?;
        let drafts: Vec<NoteBlockDraft> = blocks
            .into_iter()
            .map(|b| NoteBlockDraft {
                block_type: b.block_type,
                label: b.label,
                content: b.content,
                is_locked: b.is_locked,
                is_checked: b.is_checked,
            })
            .collect();
        let blocks_json = serde_json::to_vec(&drafts)
            .map_err(|e| PanomError::Database(format!("Sürüm JSON hatası: {e}")))?;

        let mut guard = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let lock_scope: Option<String> = guard
            .conn
            .query_row(
                "SELECT lock_scope FROM notes WHERE id = ?1 AND deleted_at IS NULL",
                params![note_id],
                |r| r.get(0),
            )
            .optional()
            .map_err(|e| PanomError::Database(format!("Sürüm not kontrol hatası: {e}")))?;
        let Some(ls) = lock_scope else {
            return Ok(None);
        };
        let use_vault = ls != "none" || drafts.iter().any(|d| d.is_locked);
        let key = if use_vault {
            guard.vault_last_activity = Some(Instant::now());
            guard.vault_dek.clone().ok_or(PanomError::VaultLocked)?
        } else {
            guard.local_dek.clone()
        };
        let scope = if use_vault { "vault_dek" } else { "local_dek" };
        let ver_id = uuid::Uuid::now_v7().to_string();
        let now = now_epoch_ms();
        let title_enc = pack_version_blob(
            &key,
            use_vault,
            &format!("panom-v1|note_versions|{ver_id}|title|{scope}"),
            title.as_bytes(),
        )?;
        let blocks_json_enc = pack_version_blob(
            &key,
            use_vault,
            &format!("panom-v1|note_versions|{ver_id}|blocks|{scope}"),
            &blocks_json,
        )?;
        guard
            .conn
            .execute(
                "INSERT INTO note_versions (id, note_id, title_enc, blocks_json_enc, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![ver_id, note_id, title_enc, blocks_json_enc, now],
            )
            .map_err(|e| PanomError::Database(format!("Sürüm kaydetme hatası: {e}")))?;
        // Keep only latest 10 versions per note
        let _ = guard.conn.execute(
            "DELETE FROM note_versions
             WHERE note_id = ?1
               AND id NOT IN (
                   SELECT id FROM note_versions
                   WHERE note_id = ?1
                   ORDER BY created_at DESC
                   LIMIT 10
               )",
            params![note_id],
        );
        Ok(Some(ver_id))
    }

    pub fn list_note_versions(&self, note_id: &str) -> PanomResult<Vec<NoteVersionRecord>> {
        let guard = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut stmt = guard
            .conn
            .prepare(
                "SELECT id, title_enc, blocks_json_enc, created_at
                 FROM note_versions
                 WHERE note_id = ?1
                 ORDER BY created_at DESC
                 LIMIT 10",
            )
            .map_err(|e| PanomError::Database(format!("Sürüm listeleme hatası: {e}")))?;
        let raw_rows: Vec<(String, Vec<u8>, Vec<u8>, i64)> = stmt
            .query_map(params![note_id], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
            })
            .map_err(|e| PanomError::Database(format!("Sürüm satır hatası: {e}")))?
            .filter_map(Result::ok)
            .collect();
        drop(stmt);

        let mut out = Vec::with_capacity(raw_rows.len());
        for (ver_id, title_enc, blocks_enc, created_at) in raw_rows {
            let title_bytes = unpack_version_blob(
                &guard.local_dek,
                guard.vault_dek.as_ref(),
                &ver_id,
                "title",
                &title_enc,
            )?;
            let blocks_bytes = unpack_version_blob(
                &guard.local_dek,
                guard.vault_dek.as_ref(),
                &ver_id,
                "blocks",
                &blocks_enc,
            )?;
            let title = String::from_utf8_lossy(&title_bytes).into_owned();
            let blocks: Vec<NoteBlockDraft> =
                serde_json::from_slice(&blocks_bytes).unwrap_or_default();
            out.push(NoteVersionRecord {
                id: ver_id,
                note_id: note_id.to_owned(),
                title,
                blocks,
                created_at,
            });
        }
        Ok(out)
    }

    pub fn restore_note_version(&self, note_id: &str, version_id: &str) -> PanomResult<bool> {
        type NoteMetaRow = (Option<String>, String, String, Vec<u8>, Vec<u8>);
        let versions = self.list_note_versions(note_id)?;
        let Some(target) = versions.into_iter().find(|v| v.id == version_id) else {
            return Ok(false);
        };
        // Snapshot current state first so restore is never destructive
        let _ = self.save_note_version(note_id);

        let (folder_id, category, is_locked, target_domains, tags, existing_block_ids) = {
            let guard = self
                .inner
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let row: Option<NoteMetaRow> = guard
                .conn
                .query_row(
                    "SELECT folder_id, category, lock_scope, meta_nonce, meta_ciphertext
                     FROM notes WHERE id = ?1 AND deleted_at IS NULL",
                    params![note_id],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
                )
                .optional()
                .map_err(|e| PanomError::Database(format!("Not geri yükleme sorgu hatası: {e}")))?;
            let Some((fid, cat, lock_scope, mn, mc)) = row else {
                return Ok(false);
            };
            let locked = lock_scope != "none";
            let (meta_key, meta_scope) = if locked {
                (
                    guard.vault_dek.as_ref().ok_or(PanomError::VaultLocked)?,
                    "vault_dek",
                )
            } else {
                (&guard.local_dek, "local_dek")
            };
            let meta: NoteEncryptedMeta = decrypt_field(
                meta_key,
                &format!("panom-v1|notes|{note_id}|meta|{meta_scope}"),
                &mn,
                &mc,
            )
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();

            let mut stmt = guard
                .conn
                .prepare("SELECT id FROM note_blocks WHERE note_id = ?1 AND deleted_at IS NULL")
                .map_err(|e| PanomError::Database(format!("Blok sorgu hatası: {e}")))?;
            let bids: Vec<String> = stmt
                .query_map(params![note_id], |r| r.get(0))
                .map_err(|e| PanomError::Database(format!("Blok satır hatası: {e}")))?
                .filter_map(Result::ok)
                .collect();
            (fid, cat, locked, meta.target_domains, meta.tags, bids)
        };

        let _ = self.upsert_note(&UpsertNoteInput {
            id: Some(note_id.to_owned()),
            folder_id,
            title: target.title.clone(),
            category,
            is_locked,
            target_domains,
            tags,
        })?;
        for bid in existing_block_ids {
            let _ = self.delete_note_block(&bid)?;
        }
        for blk in target.blocks {
            let bid = self.create_note_block(
                note_id,
                &target.title,
                &blk.block_type,
                blk.label.as_deref(),
                &blk.content,
                blk.is_locked || is_locked,
            )?;
            if blk.block_type == "todo"
                && let Some(checked) = blk.is_checked
            {
                let _ = self.toggle_note_block_checked(&bid, checked);
            }
        }
        Ok(true)
    }

    pub fn list_custom_templates(&self) -> PanomResult<Vec<CustomTemplateRecord>> {
        let guard = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut stmt = guard
            .conn
            .prepare(
                "SELECT id, name, icon, category_hint, blocks_json, created_at, updated_at
                 FROM custom_templates
                 ORDER BY updated_at DESC",
            )
            .map_err(|e| PanomError::Database(format!("Şablon listeleme hatası: {e}")))?;
        let rows = stmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, String>(4)?,
                    r.get::<_, i64>(5)?,
                    r.get::<_, i64>(6)?,
                ))
            })
            .map_err(|e| PanomError::Database(format!("Şablon satır hatası: {e}")))?;
        let mut out = Vec::new();
        for row in rows {
            let (id, name, icon, category_hint, blocks_json, created_at, updated_at) =
                row.map_err(|e| PanomError::Database(format!("Şablon okuma hatası: {e}")))?;
            let blocks: Vec<NoteBlockDraft> =
                serde_json::from_str(&blocks_json).unwrap_or_default();
            out.push(CustomTemplateRecord {
                id,
                name,
                icon,
                category_hint,
                blocks,
                created_at,
                updated_at,
            });
        }
        Ok(out)
    }

    pub fn save_custom_template(
        &self,
        id: Option<String>,
        name: &str,
        icon: &str,
        category_hint: &str,
        blocks: Vec<NoteBlockDraft>,
    ) -> PanomResult<CustomTemplateRecord> {
        let clean_name = name.trim();
        if clean_name.is_empty() {
            return Err(PanomError::Config("Şablon adı boş olamaz".to_owned()));
        }
        let tpl_id = id
            .filter(|v| !v.trim().is_empty())
            .unwrap_or_else(|| uuid::Uuid::now_v7().to_string());
        let clean_icon = if icon.trim().is_empty() {
            "file-text".to_owned()
        } else {
            icon.trim().to_owned()
        };
        let clean_cat = category_hint.trim().to_owned();
        let blocks_json = serde_json::to_string(&blocks)
            .map_err(|e| PanomError::Database(format!("Şablon JSON hatası: {e}")))?;
        let now = now_epoch_ms();

        let created_at = {
            let guard = self
                .inner
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let prev_created: i64 = guard
                .conn
                .query_row(
                    "SELECT created_at FROM custom_templates WHERE id = ?1",
                    params![tpl_id],
                    |r| r.get(0),
                )
                .optional()
                .map_err(|e| PanomError::Database(format!("Şablon sorgu hatası: {e}")))?
                .unwrap_or(now);
            guard
                .conn
                .execute(
                    "INSERT INTO custom_templates (id, name, icon, category_hint, blocks_json, created_at, updated_at)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
                     ON CONFLICT(id) DO UPDATE SET
                       name = excluded.name,
                       icon = excluded.icon,
                       category_hint = excluded.category_hint,
                       blocks_json = excluded.blocks_json,
                       updated_at = excluded.updated_at",
                    params![
                        tpl_id,
                        clean_name,
                        clean_icon,
                        clean_cat,
                        blocks_json,
                        prev_created,
                        now
                    ],
                )
                .map_err(|e| PanomError::Database(format!("Şablon kaydetme hatası: {e}")))?;
            prev_created
        };
        Ok(CustomTemplateRecord {
            id: tpl_id,
            name: clean_name.to_owned(),
            icon: clean_icon,
            category_hint: clean_cat,
            blocks,
            created_at,
            updated_at: now,
        })
    }

    pub fn delete_custom_template(&self, id: &str) -> PanomResult<bool> {
        let guard = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let affected = guard
            .conn
            .execute("DELETE FROM custom_templates WHERE id = ?1", params![id])
            .map_err(|e| PanomError::Database(format!("Şablon silme hatası: {e}")))?;
        Ok(affected > 0)
    }
}

fn folder_is_locked_conn(conn: &Connection, folder_id: &str) -> PanomResult<bool> {
    let locked: Option<bool> = conn
        .query_row(
            "SELECT is_locked FROM folders WHERE id = ?1 AND deleted_at IS NULL",
            params![folder_id],
            |r| Ok(r.get::<_, i64>(0)? != 0),
        )
        .optional()
        .map_err(|e| PanomError::Database(format!("Klasör kilit kontrol hatası: {e}")))?;
    Ok(locked.unwrap_or(false))
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn rekey_note_and_blocks_tx(
    tx: &rusqlite::Transaction<'_>,
    local_dek: &PinnedKey,
    vault_dek: &PinnedKey,
    note_id: &str,
    locked: bool,
    now: i64,
    search_docs: &mut Vec<(String, SearchDocScope, SearchDocKind, String)>,
) -> PanomResult<bool> {
    let row: Option<(Vec<u8>, Vec<u8>, Vec<u8>, Vec<u8>, String, String)> = tx
        .query_row(
            "SELECT title_nonce, title_ciphertext, meta_nonce, meta_ciphertext, category, lock_scope
             FROM notes WHERE id = ?1 AND deleted_at IS NULL",
            params![note_id],
            |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                ))
            },
        )
        .optional()
        .map_err(|e| PanomError::Database(format!("Not kilit okuma hatası: {e}")))?;
    let Some((tn, tc, mn, mc, cat, old_lock_scope)) = row else {
        return Ok(false);
    };
    let was_locked = old_lock_scope != "none";
    let (from_key, from_scope) = if was_locked {
        (vault_dek, "vault_dek")
    } else {
        (local_dek, "local_dek")
    };
    let (to_key, to_scope, new_lock_scope, doc_scope) = if locked {
        (vault_dek, "vault_dek", "note", SearchDocScope::Vault)
    } else {
        (local_dek, "local_dek", "none", SearchDocScope::Public)
    };
    let title_plain = decrypt_field(
        from_key,
        &format!("panom-v1|notes|{note_id}|title|{from_scope}"),
        &tn,
        &tc,
    )?;
    let meta_plain = decrypt_field(
        from_key,
        &format!("panom-v1|notes|{note_id}|meta|{from_scope}"),
        &mn,
        &mc,
    )?;
    let title_str = String::from_utf8_lossy(&title_plain).into_owned();
    let meta_obj = serde_json::from_slice::<NoteEncryptedMeta>(&meta_plain).unwrap_or_default();

    if was_locked != locked {
        let (title_nonce, title_cipher) = encrypt_field(
            to_key,
            &format!("panom-v1|notes|{note_id}|title|{to_scope}"),
            &title_plain,
        )?;
        let (meta_nonce, meta_cipher) = encrypt_field(
            to_key,
            &format!("panom-v1|notes|{note_id}|meta|{to_scope}"),
            &meta_plain,
        )?;
        tx.execute(
            "UPDATE notes
             SET title_nonce = ?2, title_ciphertext = ?3,
                 meta_nonce = ?4, meta_ciphertext = ?5,
                 lock_scope = ?6, updated_at = ?7
             WHERE id = ?1",
            params![
                note_id,
                title_nonce,
                title_cipher,
                meta_nonce,
                meta_cipher,
                new_lock_scope,
                now
            ],
        )
        .map_err(|e| PanomError::Database(format!("Not kilit yazma hatası: {e}")))?;
        let idx_str = format!(
            "{title_str} {cat} {} {}",
            meta_obj.target_domains.join(" "),
            meta_obj.tags.join(" ")
        );
        search_docs.push((note_id.to_owned(), doc_scope, SearchDocKind::Note, idx_str));
    }

    let mut block_updates = Vec::new();
    let updated_blocks = rekey_blocks_for_note_tx(
        tx,
        local_dek,
        vault_dek,
        note_id,
        &title_str,
        locked,
        true,
        now,
        &mut block_updates,
    )?;
    for (bid, bscope, btxt) in block_updates {
        search_docs.push((bid, bscope, SearchDocKind::NoteBlock, btxt));
    }
    Ok(was_locked != locked || updated_blocks > 0)
}

#[allow(clippy::too_many_arguments)]
fn rekey_blocks_for_note_tx(
    tx: &rusqlite::Transaction<'_>,
    local_dek: &PinnedKey,
    vault_dek: &PinnedKey,
    note_id: &str,
    note_title: &str,
    locked: bool,
    preserve_secret_on_unlock: bool,
    now: i64,
    search_updates: &mut Vec<(String, SearchDocScope, String)>,
) -> PanomResult<usize> {
    type RawBlockRow = (
        String,
        String,
        bool,
        String,
        Option<Vec<u8>>,
        Option<Vec<u8>>,
        Vec<u8>,
        Vec<u8>,
    );
    let mut rows: Vec<RawBlockRow> = Vec::new();
    {
        let mut stmt = tx
            .prepare(
                "SELECT id, block_type, is_locked, key_scope,
                        label_nonce, label_ciphertext, nonce, ciphertext
                 FROM note_blocks WHERE note_id = ?1 AND deleted_at IS NULL",
            )
            .map_err(|e| PanomError::Database(format!("Blok yeniden şifreleme sorgu hatası: {e}")))?;
        let iter = stmt
            .query_map(params![note_id], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, i64>(2)? != 0,
                    r.get::<_, String>(3)?,
                    r.get::<_, Option<Vec<u8>>>(4)?,
                    r.get::<_, Option<Vec<u8>>>(5)?,
                    r.get::<_, Vec<u8>>(6)?,
                    r.get::<_, Vec<u8>>(7)?,
                ))
            })
            .map_err(|e| PanomError::Database(format!("Blok yeniden şifreleme satır hatası: {e}")))?;
        for r in iter {
            rows.push(r.map_err(|e| PanomError::Database(format!("Blok iter hatası: {e}")))?);
        }
    }

    let mut changed = 0_usize;
    for row in rows {
        if !locked && preserve_secret_on_unlock && row.1 == "secret" {
            continue;
        }
        if let Some((bid, scope, txt)) =
            rekey_single_block_tx(tx, local_dek, vault_dek, note_title, locked, now, row)?
        {
            search_updates.push((bid, scope, txt));
            changed += 1;
        }
    }
    Ok(changed)
}

#[allow(clippy::type_complexity)]
fn rekey_single_block_tx(
    tx: &rusqlite::Transaction<'_>,
    local_dek: &PinnedKey,
    vault_dek: &PinnedKey,
    note_title: &str,
    locked: bool,
    now: i64,
    row: (
        String,
        String,
        bool,
        String,
        Option<Vec<u8>>,
        Option<Vec<u8>>,
        Vec<u8>,
        Vec<u8>,
    ),
) -> PanomResult<Option<(String, SearchDocScope, String)>> {
    let (bid, btype, old_locked, old_scope, ln, lc, cn, cc) = row;
    let was_vault = old_locked || old_scope == "vault_dek";
    if was_vault == locked {
        return Ok(None);
    }
    let from_key = if was_vault { vault_dek } else { local_dek };
    let (to_key, to_scope, doc_scope) = if locked {
        (vault_dek, "vault_dek", SearchDocScope::Vault)
    } else {
        (local_dek, "local_dek", SearchDocScope::Public)
    };
    let content_plain = decrypt_field(
        from_key,
        &format!("panom-v1|note_blocks|{bid}|content|{old_scope}"),
        &cn,
        &cc,
    )?;
    let (body_nonce, body_cipher) = encrypt_field(
        to_key,
        &format!("panom-v1|note_blocks|{bid}|content|{to_scope}"),
        &content_plain,
    )?;
    let mut label_str = String::new();
    let (lbl_nonce, lbl_cipher) = if let (Some(l_n), Some(l_c)) = (ln, lc) {
        let lbl_plain = decrypt_field(
            from_key,
            &format!("panom-v1|note_blocks|{bid}|label|{old_scope}"),
            &l_n,
            &l_c,
        )?;
        label_str = String::from_utf8_lossy(&lbl_plain).into_owned();
        let (nonce_lbl, cipher_lbl) = encrypt_field(
            to_key,
            &format!("panom-v1|note_blocks|{bid}|label|{to_scope}"),
            &lbl_plain,
        )?;
        (Some(nonce_lbl), Some(cipher_lbl))
    } else {
        (None, None)
    };
    tx.execute(
        "UPDATE note_blocks
         SET is_locked = ?2, key_scope = ?3,
             label_nonce = ?4, label_ciphertext = ?5,
             nonce = ?6, ciphertext = ?7, updated_at = ?8
         WHERE id = ?1",
        params![
            bid,
            i64::from(locked),
            to_scope,
            lbl_nonce,
            lbl_cipher,
            body_nonce,
            body_cipher,
            now
        ],
    )
    .map_err(|e| PanomError::Database(format!("Blok yeniden şifreleme güncelleme hatası: {e}")))?;

    let idx_str = if btype == "secret" {
        format!("{note_title} {label_str}")
    } else {
        format!(
            "{note_title} {label_str} {}",
            String::from_utf8_lossy(&content_plain)
        )
    };
    Ok(Some((bid, doc_scope, idx_str)))
}

#[allow(clippy::too_many_lines)]
pub(crate) fn hydrate_public_search_index(inner: &mut StorageInner) -> PanomResult<()> {
    type HydrateClipRow = (
        String,
        String,
        Vec<u8>,
        Vec<u8>,
        Option<String>,
        Option<Vec<u8>>,
        Option<Vec<u8>>,
        Option<Vec<u8>>,
        Option<Vec<u8>>,
        Option<String>,
        Option<i64>,
        Option<i64>,
        Option<Vec<u8>>,
        Option<Vec<u8>>,
    );

    let now = now_epoch_ms();
    let mut rows: Vec<HydrateClipRow> = Vec::new();
    {
        let mut stmt = inner
            .conn
            .prepare(
                "SELECT id, content_type, nonce, ciphertext, blob_path,
                        preview_nonce, preview_ciphertext,
                        source_meta_nonce, source_meta_ciphertext,
                        source_app, image_width, image_height,
                        ocr_nonce, ocr_ciphertext
                 FROM clipboard_items
                 WHERE deleted_at IS NULL AND sensitivity = 'normal'
                   AND is_locked = 0 AND key_scope = 'local_dek'
                   AND (expires_at IS NULL OR expires_at > ?1)",
            )
            .map_err(|e| PanomError::Database(format!("İndeks okuma hatası: {e}")))?;
        let iter = stmt
            .query_map(params![now], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, Vec<u8>>(2)?,
                    r.get::<_, Vec<u8>>(3)?,
                    r.get::<_, Option<String>>(4)?,
                    r.get::<_, Option<Vec<u8>>>(5)?,
                    r.get::<_, Option<Vec<u8>>>(6)?,
                    r.get::<_, Option<Vec<u8>>>(7)?,
                    r.get::<_, Option<Vec<u8>>>(8)?,
                    r.get::<_, Option<String>>(9)?,
                    r.get::<_, Option<i64>>(10)?,
                    r.get::<_, Option<i64>>(11)?,
                    r.get::<_, Option<Vec<u8>>>(12)?,
                    r.get::<_, Option<Vec<u8>>>(13)?,
                ))
            })
            .map_err(|e| PanomError::Database(format!("İndeks satır hatası: {e}")))?;
        for row in iter {
            rows.push(row.map_err(|e| PanomError::Database(format!("İndeks iter hatası: {e}")))?);
        }
    }

    for (id, ctype, n, ct, blob_path, pn, pc, mn, mc, source_app, img_w, img_h, on, oc) in rows {
        let mut full_opt: Option<String> = if ctype == "image" {
            // Never read multi-MB binary PNG blobs during startup RAM index hydration;
            // only decrypt compact encrypted preview + non-secret OCR JSON if available.
            let mut text = if let (Some(p_nonce), Some(p_ct)) = (pn, pc)
                && let Ok(pb) = decrypt_field(
                    &inner.local_dek,
                    &format!("panom-v1|clipboard_items|{id}|preview|local_dek"),
                    &p_nonce,
                    &p_ct,
                )
            {
                String::from_utf8_lossy(&pb).into_owned()
            } else {
                String::new()
            };
            text.push_str(" gorsel resim image");
            if let (Some(w), Some(h)) = (img_w, img_h) {
                let _ = std::fmt::Write::write_fmt(&mut text, format_args!(" {w}x{h}"));
            }
            if let (Some(o_nonce), Some(o_ct)) = (on, oc)
                && let Ok(ob) = decrypt_field(
                    &inner.local_dek,
                    &format!("panom-v1|clipboard_items|{id}|ocr|local_dek"),
                    &o_nonce,
                    &o_ct,
                )
                && let Ok(ocr) = serde_json::from_slice::<crate::ocr::StoredOcrPayload>(&ob)
                && !ocr.encrypted_empty
                && !ocr.is_secret
                && !ocr.text.trim().is_empty()
            {
                text.push(' ');
                text.push_str(&ocr.text);
            }
            Some(text)
        } else {
            let plain_res = if let Some(rel) = blob_path {
                read_encrypted_blob(
                    &inner.blobs_dir,
                    &rel,
                    &inner.local_dek,
                    &id,
                    "content",
                    "local_dek",
                )
            } else {
                decrypt_field(
                    &inner.local_dek,
                    &format!("panom-v1|clipboard_items|{id}|content|local_dek"),
                    &n,
                    &ct,
                )
            };
            plain_res
                .ok()
                .map(|plain| String::from_utf8_lossy(&plain).into_owned())
        };

        if let Some(ref mut full) = full_opt {
            if let Some(ref app) = source_app {
                full.push(' ');
                full.push_str(app);
            }
            if let (Some(m_nonce), Some(m_ct)) = (mn, mc)
                && let Ok(mb) = decrypt_field(
                    &inner.local_dek,
                    &format!("panom-v1|clipboard_items|{id}|source_meta|local_dek"),
                    &m_nonce,
                    &m_ct,
                )
                && let Ok(meta) = serde_json::from_slice::<SourceMeta>(&mb)
            {
                if let Some(t) = meta.source_title {
                    full.push(' ');
                    full.push_str(&t);
                }
                if let Some(d) = meta.source_domain {
                    full.push(' ');
                    full.push_str(&d);
                }
            }
            inner.search.upsert(
                &id,
                SearchDocScope::Public,
                SearchDocKind::ClipboardItem,
                full,
            );
        }
    }

    // Hydrate public Note headers (`SearchDocKind::Note`: title + category + target_domains + tags)
    let mut public_notes = Vec::new();
    {
        let mut stmt = inner
            .conn
            .prepare(
                "SELECT id, title_nonce, title_ciphertext, meta_nonce, meta_ciphertext, category
                 FROM notes WHERE deleted_at IS NULL AND lock_scope = 'none'",
            )
            .map_err(|e| PanomError::Database(format!("Not indeks hatası: {e}")))?;
        let iter = stmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, Vec<u8>>(1)?,
                    r.get::<_, Vec<u8>>(2)?,
                    r.get::<_, Vec<u8>>(3)?,
                    r.get::<_, Vec<u8>>(4)?,
                    r.get::<_, String>(5)?,
                ))
            })
            .map_err(|e| PanomError::Database(format!("Not indeks satır hatası: {e}")))?;
        for r in iter {
            public_notes.push(r.map_err(|e| PanomError::Database(format!("Not indeks iter: {e}")))?);
        }
    }
    for (nid, tn, tc, mn, mc, cat) in public_notes {
        if let Ok(tb) = decrypt_field(
            &inner.local_dek,
            &format!("panom-v1|notes|{nid}|title|local_dek"),
            &tn,
            &tc,
        ) {
            let title = String::from_utf8_lossy(&tb);
            let meta = decrypt_field(
                &inner.local_dek,
                &format!("panom-v1|notes|{nid}|meta|local_dek"),
                &mn,
                &mc,
            )
            .ok()
            .and_then(|b| serde_json::from_slice::<NoteEncryptedMeta>(&b).ok())
            .unwrap_or_default();
            let mut idx_str = format!(
                "{title} {cat} {} {}",
                meta.target_domains.join(" "),
                meta.tags.join(" ")
            );
            inner
                .search
                .upsert(&nid, SearchDocScope::Public, SearchDocKind::Note, &idx_str);
            idx_str.zeroize();
        }
    }

    // Hydrate non-locked note blocks WITH parent note title
    let mut block_rows = Vec::new();
    {
        let mut stmt = inner
            .conn
            .prepare(
                "SELECT nb.id, nb.block_type, nb.label_nonce, nb.label_ciphertext, nb.nonce, nb.ciphertext,
                        n.id, n.title_nonce, n.title_ciphertext, n.lock_scope
                 FROM note_blocks nb
                 LEFT JOIN notes n ON n.id = nb.note_id AND n.deleted_at IS NULL
                 WHERE nb.deleted_at IS NULL AND nb.is_locked = 0 AND nb.key_scope = 'local_dek'",
            )
            .map_err(|e| PanomError::Database(format!("Blok indeks hatası: {e}")))?;
        let iter = stmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, Option<Vec<u8>>>(2)?,
                    r.get::<_, Option<Vec<u8>>>(3)?,
                    r.get::<_, Vec<u8>>(4)?,
                    r.get::<_, Vec<u8>>(5)?,
                    r.get::<_, Option<String>>(6)?,
                    r.get::<_, Option<Vec<u8>>>(7)?,
                    r.get::<_, Option<Vec<u8>>>(8)?,
                    r.get::<_, Option<String>>(9)?,
                ))
            })
            .map_err(|e| PanomError::Database(format!("Blok indeks satır hatası: {e}")))?;
        for row in iter {
            block_rows
                .push(row.map_err(|e| PanomError::Database(format!("Blok iter hatası: {e}")))?);
        }
    }

    for (id, btype, ln, lc, cn, cct, note_id, tn, tc, lock_scope) in block_rows {
        if let Ok(plain) = decrypt_field(
            &inner.local_dek,
            &format!("panom-v1|note_blocks|{id}|content|local_dek"),
            &cn,
            &cct,
        ) {
            let mut txt = String::new();
            if let (Some(nid), Some(t_n), Some(t_c)) = (note_id, tn, tc)
                && lock_scope.as_deref() != Some("note")
                && let Ok(tb) = decrypt_field(
                    &inner.local_dek,
                    &format!("panom-v1|notes|{nid}|title|local_dek"),
                    &t_n,
                    &t_c,
                )
            {
                txt.push_str(&String::from_utf8_lossy(&tb));
                txt.push(' ');
            }
            if let (Some(l_n), Some(l_c)) = (ln, lc)
                && let Ok(lb) = decrypt_field(
                    &inner.local_dek,
                    &format!("panom-v1|note_blocks|{id}|label|local_dek"),
                    &l_n,
                    &l_c,
                )
            {
                txt.push_str(&String::from_utf8_lossy(&lb));
                txt.push(' ');
            }
            if btype != "secret" {
                txt.push_str(&String::from_utf8_lossy(&plain));
            }
            inner
                .search
                .upsert(&id, SearchDocScope::Public, SearchDocKind::NoteBlock, &txt);
            txt.zeroize();
        }
    }

    // Hydrate TOTP metadata (only issuer/account — NEVER secret bytes!)
    let vault_cfg = has_vault_configured(&inner.conn);
    let mut totp_rows = Vec::new();
    {
        let mut stmt = inner
            .conn
            .prepare(
                "SELECT id, issuer_nonce, issuer_ciphertext, account_nonce, account_ciphertext, key_scope
                 FROM totp_entries WHERE deleted_at IS NULL",
            )
            .map_err(|e| PanomError::Database(format!("2FA indeks hatası: {e}")))?;
        let iter = stmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, Vec<u8>>(1)?,
                    r.get::<_, Vec<u8>>(2)?,
                    r.get::<_, Vec<u8>>(3)?,
                    r.get::<_, Vec<u8>>(4)?,
                    r.get::<_, String>(5)?,
                ))
            })
            .map_err(|e| PanomError::Database(format!("2FA indeks satır hatası: {e}")))?;
        for r in iter {
            totp_rows.push(r.map_err(|e| PanomError::Database(format!("2FA indeks okuma: {e}")))?);
        }
    }
    for (tid, inonce, ict, anonce, act, scope) in totp_rows {
        if scope == "local_dek" && !vault_cfg {
            let iss = decrypt_field(
                &inner.local_dek,
                &format!("panom-v1|totp|{tid}|issuer|{scope}"),
                &inonce,
                &ict,
            )
            .map_or_else(|_| String::new(), |b| String::from_utf8_lossy(&b).into_owned());
            let acc = decrypt_field(
                &inner.local_dek,
                &format!("panom-v1|totp|{tid}|account|{scope}"),
                &anonce,
                &act,
            )
            .map_or_else(|_| String::new(), |b| String::from_utf8_lossy(&b).into_owned());
            let mut joined = format!("2fa totp {iss} {acc}");
            inner.search.upsert(&tid, SearchDocScope::Public, SearchDocKind::Totp, &joined);
            joined.zeroize();
        }
    }

    Ok(())
}

#[allow(clippy::too_many_lines)]
pub(crate) fn hydrate_vault_search_index(inner: &mut StorageInner) -> PanomResult<()> {
    let Some(vault_key) = inner.vault_dek.clone() else {
        inner.search.clear_vault();
        return Ok(());
    };
    inner.search.clear_vault();
    // Hydrate locked Note headers (`SearchDocKind::Note` in Vault scope)
    let mut vault_notes = Vec::new();
    {
        let mut stmt = inner
            .conn
            .prepare(
                "SELECT id, title_nonce, title_ciphertext, meta_nonce, meta_ciphertext, category
                 FROM notes WHERE deleted_at IS NULL AND lock_scope != 'none'",
            )
            .map_err(|e| PanomError::Database(format!("Kasa not indeks hatası: {e}")))?;
        let iter = stmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, Vec<u8>>(1)?,
                    r.get::<_, Vec<u8>>(2)?,
                    r.get::<_, Vec<u8>>(3)?,
                    r.get::<_, Vec<u8>>(4)?,
                    r.get::<_, String>(5)?,
                ))
            })
            .map_err(|e| PanomError::Database(format!("Kasa not satır hatası: {e}")))?;
        for r in iter {
            vault_notes.push(r.map_err(|e| PanomError::Database(format!("Kasa not iter: {e}")))?);
        }
    }
    for (nid, tn, tc, mn, mc, cat) in vault_notes {
        if let Ok(tb) = decrypt_field(
            &vault_key,
            &format!("panom-v1|notes|{nid}|title|vault_dek"),
            &tn,
            &tc,
        ) {
            let title = String::from_utf8_lossy(&tb);
            let meta = decrypt_field(
                &vault_key,
                &format!("panom-v1|notes|{nid}|meta|vault_dek"),
                &mn,
                &mc,
            )
            .ok()
            .and_then(|b| serde_json::from_slice::<NoteEncryptedMeta>(&b).ok())
            .unwrap_or_default();
            let mut idx_str = format!(
                "{title} {cat} {} {}",
                meta.target_domains.join(" "),
                meta.tags.join(" ")
            );
            inner
                .search
                .upsert(&nid, SearchDocScope::Vault, SearchDocKind::Note, &idx_str);
            idx_str.zeroize();
        }
    }

    let mut rows = Vec::new();
    {
        let mut stmt = inner
            .conn
            .prepare(
                "SELECT nb.id, nb.block_type, nb.label_nonce, nb.label_ciphertext, nb.nonce, nb.ciphertext,
                        n.id, n.title_nonce, n.title_ciphertext, n.lock_scope
                 FROM note_blocks nb
                 LEFT JOIN notes n ON n.id = nb.note_id AND n.deleted_at IS NULL
                 WHERE nb.deleted_at IS NULL AND (nb.is_locked = 1 OR nb.key_scope = 'vault_dek')",
            )
            .map_err(|e| PanomError::Database(format!("Kasa indeks hatası: {e}")))?;
        let iter = stmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, Option<Vec<u8>>>(2)?,
                    r.get::<_, Option<Vec<u8>>>(3)?,
                    r.get::<_, Vec<u8>>(4)?,
                    r.get::<_, Vec<u8>>(5)?,
                    r.get::<_, Option<String>>(6)?,
                    r.get::<_, Option<Vec<u8>>>(7)?,
                    r.get::<_, Option<Vec<u8>>>(8)?,
                    r.get::<_, Option<String>>(9)?,
                ))
            })
            .map_err(|e| PanomError::Database(format!("Kasa indeks satır hatası: {e}")))?;
        for row in iter {
            rows.push(row.map_err(|e| PanomError::Database(format!("Kasa iter hatası: {e}")))?);
        }
    }

    for (id, btype, ln, lc, cn, cct, note_id, tn, tc, lock_scope) in rows {
        if let Ok(plain) = decrypt_field(
            &vault_key,
            &format!("panom-v1|note_blocks|{id}|content|vault_dek"),
            &cn,
            &cct,
        ) {
            let mut txt = String::new();
            if let (Some(nid), Some(t_n), Some(t_c)) = (note_id, tn, tc) {
                let title_bytes = if lock_scope.as_deref() == Some("note") {
                    decrypt_field(
                        &vault_key,
                        &format!("panom-v1|notes|{nid}|title|vault_dek"),
                        &t_n,
                        &t_c,
                    )
                    .ok()
                } else {
                    decrypt_field(
                        &inner.local_dek,
                        &format!("panom-v1|notes|{nid}|title|local_dek"),
                        &t_n,
                        &t_c,
                    )
                    .ok()
                };
                if let Some(tb) = title_bytes {
                    txt.push_str(&String::from_utf8_lossy(&tb));
                    txt.push(' ');
                }
            }
            if let (Some(l_n), Some(l_c)) = (ln, lc)
                && let Ok(lb) = decrypt_field(
                    &vault_key,
                    &format!("panom-v1|note_blocks|{id}|label|vault_dek"),
                    &l_n,
                    &l_c,
                )
            {
                txt.push_str(&String::from_utf8_lossy(&lb));
                txt.push(' ');
            }
            if btype != "secret" {
                txt.push_str(&String::from_utf8_lossy(&plain));
            }
            inner
                .search
                .upsert(&id, SearchDocScope::Vault, SearchDocKind::NoteBlock, &txt);
            txt.zeroize();
        }
    }

    // Hydrate TOTP metadata into vault RAM search index (never secret bytes!)
    let mut totp_rows = Vec::new();
    {
        let mut stmt = inner
            .conn
            .prepare(
                "SELECT id, issuer_nonce, issuer_ciphertext, account_nonce, account_ciphertext, key_scope
                 FROM totp_entries WHERE deleted_at IS NULL",
            )
            .map_err(|e| PanomError::Database(format!("Kasa 2FA indeks hatası: {e}")))?;
        let iter = stmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, Vec<u8>>(1)?,
                    r.get::<_, Vec<u8>>(2)?,
                    r.get::<_, Vec<u8>>(3)?,
                    r.get::<_, Vec<u8>>(4)?,
                    r.get::<_, String>(5)?,
                ))
            })
            .map_err(|e| PanomError::Database(format!("Kasa 2FA satır hatası: {e}")))?;
        for r in iter {
            totp_rows.push(r.map_err(|e| PanomError::Database(format!("Kasa 2FA okuma: {e}")))?);
        }
    }
    for (tid, inonce, ict, anonce, act, scope) in totp_rows {
        let key = if scope == "local_dek" { &inner.local_dek } else { &vault_key };
        let iss = decrypt_field(key, &format!("panom-v1|totp|{tid}|issuer|{scope}"), &inonce, &ict)
            .map_or_else(|_| String::new(), |b| String::from_utf8_lossy(&b).into_owned());
        let acc = decrypt_field(key, &format!("panom-v1|totp|{tid}|account|{scope}"), &anonce, &act)
            .map_or_else(|_| String::new(), |b| String::from_utf8_lossy(&b).into_owned());
        let mut joined = format!("2fa totp {iss} {acc}");
        inner.search.upsert(&tid, SearchDocScope::Vault, SearchDocKind::Totp, &joined);
        joined.zeroize();
    }

    hydrate_vault_clipboard_search_index(inner, &vault_key)?;
    Ok(())
}

#[allow(clippy::too_many_lines)]
fn hydrate_vault_clipboard_search_index(
    inner: &mut StorageInner,
    vault_key: &PinnedKey,
) -> PanomResult<()> {
    type HydrateVaultClip = (
        String,
        String,
        Vec<u8>,
        Vec<u8>,
        Option<String>,
        Option<Vec<u8>>,
        Option<Vec<u8>>,
        Option<Vec<u8>>,
        Option<Vec<u8>>,
        Option<String>,
        Option<Vec<u8>>,
        Option<Vec<u8>>,
    );
    let now = now_epoch_ms();
    let mut rows: Vec<HydrateVaultClip> = Vec::new();
    {
        let mut stmt = inner
            .conn
            .prepare(
                "SELECT id, content_type, nonce, ciphertext, blob_path,
                        preview_nonce, preview_ciphertext,
                        source_meta_nonce, source_meta_ciphertext,
                        source_app, ocr_nonce, ocr_ciphertext
                 FROM clipboard_items
                 WHERE deleted_at IS NULL AND sensitivity = 'normal'
                   AND (is_locked = 1 OR key_scope = 'vault_dek')
                   AND (expires_at IS NULL OR expires_at > ?1)",
            )
            .map_err(|e| PanomError::Database(format!("Kasa pano indeks okuma hatası: {e}")))?;
        let iter = stmt
            .query_map(params![now], |r| {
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
                    r.get(9)?,
                    r.get(10)?,
                    r.get(11)?,
                ))
            })
            .map_err(|e| PanomError::Database(format!("Kasa pano indeks satır hatası: {e}")))?;
        for r in iter {
            rows.push(r.map_err(|e| PanomError::Database(format!("Kasa pano iter hatası: {e}")))?);
        }
    }
    for (id, ctype, n, ct, blob_path, pn, pc, mn, mc, source_app, on, oc) in rows {
        let mut idx_opt: Option<String> = if ctype == "image" {
            let mut text = if let (Some(p_n), Some(p_c)) = (pn, pc)
                && let Ok(pb) = decrypt_field(
                    vault_key,
                    &format!("panom-v1|clipboard_items|{id}|preview|vault_dek"),
                    &p_n,
                    &p_c,
                ) {
                String::from_utf8_lossy(&pb).into_owned()
            } else {
                String::new()
            };
            text.push_str(" gorsel resim image");
            if let (Some(o_n), Some(o_c)) = (on, oc)
                && let Ok(ob) = decrypt_field(
                    vault_key,
                    &format!("panom-v1|clipboard_items|{id}|ocr|vault_dek"),
                    &o_n,
                    &o_c,
                )
                && let Ok(ocr) = serde_json::from_slice::<crate::ocr::StoredOcrPayload>(&ob)
                && !ocr.encrypted_empty
                && !ocr.is_secret
                && !ocr.text.trim().is_empty()
            {
                text.push(' ');
                text.push_str(&ocr.text);
            }
            Some(text)
        } else {
            let plain_res = if let Some(rel) = blob_path {
                read_encrypted_blob(&inner.blobs_dir, &rel, vault_key, &id, "content", "vault_dek")
            } else {
                decrypt_field(
                    vault_key,
                    &format!("panom-v1|clipboard_items|{id}|content|vault_dek"),
                    &n,
                    &ct,
                )
            };
            plain_res
                .ok()
                .map(|plain| String::from_utf8_lossy(&plain).into_owned())
        };
        if let Some(ref mut full) = idx_opt {
            if let Some(ref app) = source_app {
                full.push(' ');
                full.push_str(app);
            }
            if let (Some(m_n), Some(m_c)) = (mn, mc)
                && let Ok(mb) = decrypt_field(
                    vault_key,
                    &format!("panom-v1|clipboard_items|{id}|source_meta|vault_dek"),
                    &m_n,
                    &m_c,
                )
                && let Ok(meta) = serde_json::from_slice::<SourceMeta>(&mb)
            {
                if let Some(t) = meta.source_title {
                    full.push(' ');
                    full.push_str(&t);
                }
                if let Some(d) = meta.source_domain {
                    full.push(' ');
                    full.push_str(&d);
                }
            }
            inner.search.upsert(&id, SearchDocScope::Vault, SearchDocKind::ClipboardItem, full);
            full.zeroize();
        }
    }
    Ok(())
}

fn resolve_reassign_target_folder(
    conn: &Connection,
    deleted_id: &str,
    raw_target: &str,
    vault_locked: bool,
) -> PanomResult<Option<(String, bool)>> {
    let target_id = raw_target.trim();
    if target_id.is_empty() || target_id == deleted_id {
        return Err(PanomError::Config(
            "Hedef klasör silinen klasörle aynı veya boş olamaz".to_owned(),
        ));
    }
    let target_locked: Option<bool> = conn
        .query_row(
            "SELECT is_locked FROM folders WHERE id = ?1 AND deleted_at IS NULL",
            params![target_id],
            |r| Ok(r.get::<_, i64>(0)? != 0),
        )
        .optional()
        .map_err(|e| PanomError::Database(format!("Hedef klasör sorgu hatası: {e}")))?;
    let Some(t_locked) = target_locked else {
        return Err(PanomError::Config("Hedef klasör bulunamadı".to_owned()));
    };
    if t_locked && vault_locked {
        return Err(PanomError::VaultLocked);
    }
    Ok(Some((target_id.to_owned(), t_locked)))
}

#[allow(clippy::too_many_arguments)]
fn apply_folder_delete_tx(
    tx: &rusqlite::Transaction<'_>,
    id: &str,
    send_to_trash: bool,
    target_folder: Option<(&str, bool)>,
    locked: bool,
    now: i64,
    active_note_ids: &[String],
    local_dek: &PinnedKey,
    vault_dek: Option<&PinnedKey>,
    search_docs: &mut Vec<(String, SearchDocScope, SearchDocKind, String)>,
) -> PanomResult<usize> {
    if send_to_trash {
        tx.execute(
            "UPDATE notes
             SET deleted_at = ?1, folder_id = NULL, updated_at = ?1
             WHERE folder_id = ?2 AND deleted_at IS NULL",
            params![now, id],
        )
        .map_err(|e| PanomError::Database(format!("Klasör notları çöpe taşınamadı: {e}")))?;
    } else if let Some((target_id, target_locked)) = target_folder {
        tx.execute(
            "UPDATE notes
             SET folder_id = ?1, updated_at = ?2
             WHERE folder_id = ?3 AND deleted_at IS NULL",
            params![target_id, now, id],
        )
        .map_err(|e| PanomError::Database(format!("Notlar hedef klasöre taşınamadı: {e}")))?;
        if target_locked != locked {
            let v_key = vault_dek.ok_or(PanomError::VaultLocked)?;
            for nid in active_note_ids {
                let _ = rekey_note_and_blocks_tx(
                    tx,
                    local_dek,
                    v_key,
                    nid,
                    target_locked,
                    now,
                    search_docs,
                )?;
            }
        }
    }
    tx.execute(
        "UPDATE notes SET folder_id = NULL WHERE folder_id = ?1 AND deleted_at IS NOT NULL",
        params![id],
    )
    .map_err(|e| PanomError::Database(format!("Çöp referans temizleme hatası: {e}")))?;
    tx.execute("DELETE FROM folders WHERE id = ?1", params![id])
        .map_err(|e| PanomError::Database(format!("Klasör silme hatası: {e}")))
}

fn decode_trashed_note_title(
    local_dek: &PinnedKey,
    vault_dek: Option<&PinnedKey>,
    id: &str,
    is_locked: bool,
    tn: &[u8],
    tc: &[u8],
) -> String {
    if is_locked {
        vault_dek
            .and_then(|vk| {
                decrypt_field(vk, &format!("panom-v1|notes|{id}|title|vault_dek"), tn, tc).ok()
            })
            .map_or_else(
                || "Kilitli Not".to_owned(),
                |b| String::from_utf8_lossy(b.as_slice()).into_owned(),
            )
    } else {
        decrypt_field(
            local_dek,
            &format!("panom-v1|notes|{id}|title|local_dek"),
            tn,
            tc,
        )
        .map_or_else(
            |_| "Not".to_owned(),
            |b| String::from_utf8_lossy(b.as_slice()).into_owned(),
        )
    }
}

fn decode_trashed_folder_name(
    local_dek: &PinnedKey,
    vault_dek: Option<&PinnedKey>,
    fid: Option<&str>,
    fn_: Option<&[u8]>,
    fc: Option<&[u8]>,
    is_locked: bool,
    fallback_cat: &str,
) -> String {
    match (fid, fn_, fc, is_locked) {
        (Some(folder_id), Some(n), Some(c), false) => decrypt_field(
            local_dek,
            &format!("panom-v1|folders|{folder_id}|name|local_dek"),
            n,
            c,
        )
        .map_or_else(
            |_| fallback_cat.to_owned(),
            |b| String::from_utf8_lossy(b.as_slice()).into_owned(),
        ),
        (Some(folder_id), Some(n), Some(c), true) => vault_dek
            .and_then(|vk| {
                decrypt_field(
                    vk,
                    &format!("panom-v1|folders|{folder_id}|name|vault_dek"),
                    n,
                    c,
                )
                .ok()
            })
            .map_or_else(
                || "Kilitli Klasör".to_owned(),
                |b| String::from_utf8_lossy(b.as_slice()).into_owned(),
            ),
        _ => fallback_cat.to_owned(),
    }
}

fn decode_trashed_note_preview(
    conn: &Connection,
    local_dek: &PinnedKey,
    vault_dek: Option<&PinnedKey>,
    id: &str,
    is_locked: bool,
) -> String {
    type PreviewBlkRow = (String, String, bool, String, Vec<u8>, Vec<u8>);
    if is_locked && vault_dek.is_none() {
        return "Kilitli içerik".to_owned();
    }
    let blk: Option<PreviewBlkRow> = conn
        .query_row(
            "SELECT id, block_type, is_locked, key_scope, nonce, ciphertext
             FROM note_blocks
             WHERE note_id = ?1 AND deleted_at IS NULL
             ORDER BY block_order ASC
             LIMIT 1",
            params![id],
            |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get::<_, i64>(2)? != 0,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                ))
            },
        )
        .optional()
        .unwrap_or(None);
    let Some((bid, btype, b_locked, b_scope, bn, bc)) = blk else {
        return String::new();
    };
    if btype == "secret" || b_locked {
        return "••••••".to_owned();
    }
    let key = if b_scope == "vault_dek" {
        vault_dek
    } else {
        Some(local_dek)
    };
    key.and_then(|k| {
        decrypt_field(
            k,
            &format!("panom-v1|note_blocks|{bid}|content|{b_scope}"),
            &bn,
            &bc,
        )
        .ok()
    })
    .map(|b| String::from_utf8_lossy(b.as_slice()).chars().take(80).collect())
    .unwrap_or_default()
}

fn sanitize_folder_color(raw: Option<&str>) -> Option<String> {
    let trimmed = raw?.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("none") {
        return None;
    }
    match trimmed {
        "sapphire" | "emerald" | "amethyst" | "amber" | "rose" | "cyan" | "slate" | "nord"
        | "blue" | "green" | "orange" | "red" | "purple" | "teal" | "indigo" => {
            Some(trimmed.to_owned())
        }
        s if s.starts_with('#')
            && (s.len() == 4 || s.len() == 7)
            && s[1..].bytes().all(|b| b.is_ascii_hexdigit()) =>
        {
            Some(s.to_ascii_lowercase())
        }
        _ => None,
    }
}
