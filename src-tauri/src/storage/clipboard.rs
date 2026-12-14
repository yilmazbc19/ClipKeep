use std::collections::{HashMap, HashSet};
use std::time::Instant;

use rusqlite::{Connection, OptionalExtension, params};
use serde::Serialize;
use zeroize::Zeroizing;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ClearClipsResult {
    pub deleted: usize,
    pub skipped_locked: usize,
}

use super::blobs::{delete_blob_secure, read_encrypted_blob, write_encrypted_blob};
use super::crypto::{PinnedKey, decrypt_field, encrypt_field, keyed_dedup_hash};
use super::quota::enforce_quota_inner;
use super::search::{SearchDocKind, SearchDocScope, SearchHit};
use super::{
    BLOB_THRESHOLD_BYTES, DecryptedClipSummary, SaveClipInput, SaveMediaClipInput, SourceMeta,
    StorageEngine, now_epoch_ms,
};
use crate::error::{PanomError, PanomResult};

impl StorageEngine {
    pub fn save_clipboard_item(&self, input: &SaveClipInput) -> PanomResult<DecryptedClipSummary> {
        self.save_clipboard_item_with_status(input).map(|(s, _)| s)
    }

    pub fn save_clipboard_item_with_status(
        &self,
        input: &SaveClipInput,
    ) -> PanomResult<(DecryptedClipSummary, bool)> {
        self.save_clipboard_item_with_status_and_table(input, None)
    }

    #[allow(clippy::too_many_lines)]
    pub fn save_clipboard_item_with_status_and_table(
        &self,
        input: &SaveClipInput,
        html_table: Option<(String, String)>,
    ) -> PanomResult<(DecryptedClipSummary, bool)> {
        if input.content.is_empty() {
            return Err(PanomError::Config("Pano içeriği boş olamaz".to_owned()));
        }
        let mut guard = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let now = now_epoch_ms();
        let dedup_hash = keyed_dedup_hash(
            &guard.local_dek,
            &input.content_type,
            input.content.as_bytes(),
        );

        // Merge active, non-expired unlocked duplicate with identical content_type + payload
        let existing: Option<(String, String, bool)> = guard
            .conn
            .query_row(
                "SELECT id, sensitivity, is_pinned FROM clipboard_items
                 WHERE content_hash = ?1 AND deleted_at IS NULL
                   AND is_locked = 0 AND key_scope = 'local_dek'
                   AND (expires_at IS NULL OR expires_at > ?2)
                 LIMIT 1",
                params![dedup_hash.as_slice(), now],
                |r| Ok((r.get(0)?, r.get(1)?, r.get::<_, i64>(2)? != 0)),
            )
            .optional()
            .map_err(|e| PanomError::Database(format!("Mükerrer kontrol hatası: {e}")))?;

        if let Some((id, prev_sens, prev_pinned)) = existing {
            let next_sens = if prev_sens == "secret" || input.sensitivity == "secret" {
                "secret"
            } else if prev_sens == "masked" || input.sensitivity == "masked" {
                "masked"
            } else {
                prev_sens.as_str()
            };
            let next_pinned = prev_pinned || input.is_pinned;
            let requested_ttl_ms = match input.expires_in_secs {
                Some(0) => None,
                Some(s) => Some(now + i64::from(s) * 1000),
                None => {
                    if next_sens == "secret" || next_sens == "masked" {
                        Some(now + 30_000)
                    } else {
                        None
                    }
                }
            };

            if (next_sens == "secret" || next_sens == "masked") && prev_sens == "normal" {
                let preview_raw = input
                    .custom_preview
                    .clone()
                    .unwrap_or_else(|| build_preview_text(&input.content, next_sens));
                let aad_preview = format!("panom-v1|clipboard_items|{id}|preview|local_dek");
                let (p_nonce, p_ct) =
                    encrypt_field(&guard.local_dek, &aad_preview, preview_raw.as_bytes())?;
                guard
                    .conn
                    .execute(
                        "UPDATE clipboard_items
                         SET use_count = use_count + 1, last_used_at = ?2,
                             sensitivity = ?3, expires_at = ?4,
                             is_pinned = ?5, preview_nonce = ?6, preview_ciphertext = ?7
                         WHERE id = ?1",
                        params![
                            id,
                            now,
                            next_sens,
                            requested_ttl_ms,
                            i64::from(next_pinned),
                            p_nonce,
                            p_ct
                        ],
                    )
                    .map_err(|e| {
                        PanomError::Database(format!("Mükerrer gizli güncelleme hatası: {e}"))
                    })?;
                guard.search.remove(&id);
            } else {
                let clear_expiry = matches!(input.expires_in_secs, Some(0));
                guard
                    .conn
                    .execute(
                        "UPDATE clipboard_items
                         SET use_count = use_count + 1, last_used_at = ?2,
                             is_pinned = ?3, sensitivity = ?4,
                             expires_at = CASE WHEN ?6 != 0 THEN NULL ELSE COALESCE(?5, expires_at) END
                         WHERE id = ?1",
                        params![
                            id,
                            now,
                            i64::from(next_pinned),
                            next_sens,
                            requested_ttl_ms,
                            i64::from(clear_expiry)
                        ],
                    )
                    .map_err(|e| {
                        PanomError::Database(format!("Mükerrer güncelleme hatası: {e}"))
                    })?;
            }

            let summary = load_clip_summary_by_id(
                &guard.conn,
                &guard.local_dek,
                guard.vault_dek.as_ref(),
                &id,
                now,
            )?
            .ok_or_else(|| PanomError::Database("Güncellenen kayıt okunamadı".to_owned()))?;
            drop(guard);
            self.bump_mutation_gen();
            return Ok((summary, true));
        }

        let id = uuid::Uuid::now_v7().to_string();
        let char_count = input.content.chars().count();
        let byte_size = input.content.len();
        let preview_raw = input
            .custom_preview
            .clone()
            .unwrap_or_else(|| build_preview_text(&input.content, &input.sensitivity));

        let aad_content = format!("panom-v1|clipboard_items|{id}|content|local_dek");
        let (blob_path, (nonce, ciphertext)) = if byte_size > BLOB_THRESHOLD_BYTES {
            let rel = write_encrypted_blob(
                &guard.blobs_dir,
                &guard.local_dek,
                &id,
                "content",
                "local_dek",
                input.content.as_bytes(),
                false,
            )?;
            let empty_envelope = encrypt_field(&guard.local_dek, &aad_content, b"")?;
            (Some(rel), empty_envelope)
        } else {
            let inline = encrypt_field(&guard.local_dek, &aad_content, input.content.as_bytes())?;
            (None, inline)
        };

        let aad_preview = format!("panom-v1|clipboard_items|{id}|preview|local_dek");
        let (p_nonce, p_ct) =
            encrypt_field(&guard.local_dek, &aad_preview, preview_raw.as_bytes())?;

        let preview_hint = infer_clip_secret_kind(&input.content_type, &input.sensitivity, &preview_raw);
        let inferred_secret_kind = match preview_hint.as_deref() {
            Some("tckn" | "otp" | "card" | "private_key") => preview_hint.clone(),
            _ if input.sensitivity != "normal" || input.content_type == "secret" => {
                crate::clipboard_monitor::classifier::classify_text(&input.content)
                    .secret_kind
                    .map(str::to_owned)
                    .or(preview_hint.clone())
            }
            _ => None,
        };
        let (table_tsv, table_markdown) = match html_table {
            Some((tsv, md)) => (Some(tsv), Some(md)),
            None => (None, None),
        };
        let meta = SourceMeta {
            source_title: input.source_title.clone(),
            source_domain: input.source_domain.clone(),
            local_only: input.local_only,
            secret_kind: inferred_secret_kind.clone(),
            table_tsv: table_tsv.clone(),
            table_markdown: table_markdown.clone(),
        };
        let meta_json = serde_json::to_vec(&meta).unwrap_or_default();
        let aad_meta = format!("panom-v1|clipboard_items|{id}|source_meta|local_dek");
        let (m_nonce, m_ct) = encrypt_field(&guard.local_dek, &aad_meta, &meta_json)?;

        let expires_at = match input.expires_in_secs {
            Some(0) => None,
            Some(s) => Some(now + i64::from(s) * 1000),
            None => {
                if input.sensitivity == "secret" || input.sensitivity == "masked" {
                    Some(now + 30_000)
                } else {
                    None
                }
            }
        };

        let thumb_path: Option<String> = None;
        guard
            .conn
            .execute(
                "INSERT INTO clipboard_items (
                    id, content_type, content_hash, nonce, ciphertext,
                    preview_nonce, preview_ciphertext, source_meta_nonce, source_meta_ciphertext,
                    source_app, blob_path, thumb_path, byte_size, char_count, sensitivity, is_pinned,
                    use_count, created_at, last_used_at, expires_at
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, 1, ?17, ?17, ?18)",
                params![
                    id,
                    input.content_type,
                    dedup_hash.as_slice(),
                    nonce,
                    ciphertext,
                    p_nonce,
                    p_ct,
                    m_nonce,
                    m_ct,
                    input.source_app,
                    blob_path,
                    thumb_path,
                    i64::try_from(byte_size).unwrap_or(i64::MAX),
                    i64::try_from(char_count).unwrap_or(i64::MAX),
                    input.sensitivity,
                    i64::from(input.is_pinned),
                    now,
                    expires_at,
                ],
            )
            .map_err(|e| {
                if let Some(ref rel) = blob_path {
                    delete_blob_secure(&guard.blobs_dir, rel);
                }
                PanomError::Database(format!("clipboard_items ekleme hatası: {e}"))
            })?;

        if input.sensitivity == "normal" {
            let idx_text = format!(
                "{} {} {}",
                input.content,
                input.source_title.as_deref().unwrap_or(""),
                input.source_domain.as_deref().unwrap_or("")
            );
            guard.search.upsert(
                &id,
                SearchDocScope::Public,
                SearchDocKind::ClipboardItem,
                &idx_text,
            );
        }

        let max_items = guard.config.max_history_items;
        let max_bytes = u64::from(guard.config.max_disk_mb) * 1024 * 1024;
        let _ = enforce_quota_inner(&mut guard, max_items, max_bytes, false);
        drop(guard);
        self.bump_mutation_gen();

        let summary_secret_kind = inferred_secret_kind.or(preview_hint);
        let is_content_truncated = compute_is_content_truncated(
            &input.content_type,
            &preview_raw,
            char_count,
            &input.sensitivity,
            false,
        );
        Ok((
            DecryptedClipSummary {
                id,
                content_type: input.content_type.clone(),
                preview: preview_raw,
                char_count,
                byte_size,
                source_app: input.source_app.clone(),
                source_title: input.source_title.clone(),
                source_domain: input.source_domain.clone(),
                sensitivity: input.sensitivity.clone(),
                is_pinned: input.is_pinned,
                use_count: 1,
                created_at: now,
                last_used_at: now,
                image_width: None,
                image_height: None,
                has_thumbnail: false,
                expires_at,
                local_only: input.local_only,
                has_ocr_text: false,
                ocr_preview: None,
                ocr_is_secret: false,
                ocr_entities: Vec::new(),
                is_locked: false,
                needs_unlock: false,
                is_content_truncated,
                secret_kind: summary_secret_kind,
                table_tsv,
                table_markdown,
            },
            false,
        ))
    }

    #[allow(clippy::too_many_lines)]
    pub fn save_media_clipboard_item(
        &self,
        input: &SaveMediaClipInput,
    ) -> PanomResult<(DecryptedClipSummary, bool)> {
        if input.payload_bytes.is_empty() {
            return Err(PanomError::Config("Medya pano içeriği boş olamaz".to_owned()));
        }
        let mut guard = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let now = now_epoch_ms();
        let dedup_source = if input.dedup_bytes.is_empty() {
            input.payload_bytes.as_slice()
        } else {
            input.dedup_bytes.as_slice()
        };
        let dedup_hash = keyed_dedup_hash(&guard.local_dek, &input.content_type, dedup_source);

        let existing: Option<(String, bool)> = guard
            .conn
            .query_row(
                "SELECT id, is_pinned FROM clipboard_items
                 WHERE content_hash = ?1 AND deleted_at IS NULL
                   AND is_locked = 0 AND key_scope = 'local_dek'
                   AND (expires_at IS NULL OR expires_at > ?2)
                 LIMIT 1",
                params![dedup_hash.as_slice(), now],
                |r| Ok((r.get(0)?, r.get::<_, i64>(1)? != 0)),
            )
            .optional()
            .map_err(|e| PanomError::Database(format!("Medya mükerrer sorgu hatası: {e}")))?;

        if let Some((id, prev_pinned)) = existing {
            let next_pinned = prev_pinned || input.is_pinned;
            guard
                .conn
                .execute(
                    "UPDATE clipboard_items
                     SET use_count = use_count + 1, last_used_at = ?2, is_pinned = ?3
                     WHERE id = ?1",
                    params![id, now, i64::from(next_pinned)],
                )
                .map_err(|e| {
                    PanomError::Database(format!("Medya mükerrer güncelleme hatası: {e}"))
                })?;
            let summary = load_clip_summary_by_id(
                &guard.conn,
                &guard.local_dek,
                guard.vault_dek.as_ref(),
                &id,
                now,
            )?
            .ok_or_else(|| PanomError::Database("Güncellenen medya okunamadı".to_owned()))?;
            drop(guard);
            self.bump_mutation_gen();
            return Ok((summary, true));
        }

        let id = uuid::Uuid::now_v7().to_string();
        let byte_size = input.payload_bytes.len();
        let char_count = input.preview.chars().count();
        let aad_content = format!("panom-v1|clipboard_items|{id}|content|local_dek");
        let (blob_path, (nonce, ciphertext)) =
            if input.content_type == "image" || byte_size > BLOB_THRESHOLD_BYTES {
                let rel = write_encrypted_blob(
                    &guard.blobs_dir,
                    &guard.local_dek,
                    &id,
                    "content",
                    "local_dek",
                    &input.payload_bytes,
                    false,
                )?;
                let empty_envelope = encrypt_field(&guard.local_dek, &aad_content, b"")?;
                (Some(rel), empty_envelope)
            } else {
                let inline = encrypt_field(&guard.local_dek, &aad_content, &input.payload_bytes)?;
                (None, inline)
            };

        let thumb_path = if let Some(tb) = input.thumb_bytes.as_deref()
            && !tb.is_empty()
        {
            Some(write_encrypted_blob(
                &guard.blobs_dir,
                &guard.local_dek,
                &id,
                "thumb",
                "local_dek",
                tb,
                true,
            )?)
        } else {
            None
        };

        let aad_preview = format!("panom-v1|clipboard_items|{id}|preview|local_dek");
        let (p_nonce, p_ct) =
            encrypt_field(&guard.local_dek, &aad_preview, input.preview.as_bytes())?;

        let meta = SourceMeta {
            source_title: input.source_title.clone(),
            source_domain: input.source_domain.clone(),
            local_only: input.local_only,
            secret_kind: None,
            table_tsv: None,
            table_markdown: None,
        };
        let meta_json = serde_json::to_vec(&meta).unwrap_or_default();
        let aad_meta = format!("panom-v1|clipboard_items|{id}|source_meta|local_dek");
        let (m_nonce, m_ct) = encrypt_field(&guard.local_dek, &aad_meta, &meta_json)?;

        let expires_at = input
            .expires_in_secs
            .map(|s| now + i64::from(s) * 1000);
        let has_thumb = thumb_path.is_some();

        guard
            .conn
            .execute(
                "INSERT INTO clipboard_items (
                    id, content_type, content_hash, nonce, ciphertext,
                    preview_nonce, preview_ciphertext, source_meta_nonce, source_meta_ciphertext,
                    source_app, blob_path, thumb_path, byte_size, char_count, image_width, image_height,
                    sensitivity, is_pinned, use_count, created_at, last_used_at, expires_at
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, 1, ?19, ?19, ?20)",
                params![
                    id,
                    input.content_type,
                    dedup_hash.as_slice(),
                    nonce,
                    ciphertext,
                    p_nonce,
                    p_ct,
                    m_nonce,
                    m_ct,
                    input.source_app,
                    blob_path,
                    thumb_path,
                    i64::try_from(byte_size).unwrap_or(i64::MAX),
                    i64::try_from(char_count).unwrap_or(i64::MAX),
                    input.image_width.map(i64::from),
                    input.image_height.map(i64::from),
                    input.sensitivity,
                    i64::from(input.is_pinned),
                    now,
                    expires_at,
                ],
            )
            .map_err(|e| {
                if let Some(ref b) = blob_path {
                    delete_blob_secure(&guard.blobs_dir, b);
                }
                if let Some(ref t) = thumb_path {
                    delete_blob_secure(&guard.blobs_dir, t);
                }
                PanomError::Database(format!("Medya ekleme hatası: {e}"))
            })?;

        if input.sensitivity == "normal" && !input.search_text.trim().is_empty() {
            let idx_text = format!(
                "{} {} {}",
                input.search_text,
                input.source_app.as_deref().unwrap_or(""),
                input.source_title.as_deref().unwrap_or("")
            );
            guard.search.upsert(
                &id,
                SearchDocScope::Public,
                SearchDocKind::ClipboardItem,
                &idx_text,
            );
        }

        let max_items = guard.config.max_history_items;
        let max_bytes = u64::from(guard.config.max_disk_mb) * 1024 * 1024;
        let _ = enforce_quota_inner(&mut guard, max_items, max_bytes, false);
        drop(guard);
        self.bump_mutation_gen();

        Ok((
            DecryptedClipSummary {
                id,
                content_type: input.content_type.clone(),
                preview: input.preview.clone(),
                char_count,
                byte_size,
                source_app: input.source_app.clone(),
                source_title: input.source_title.clone(),
                source_domain: input.source_domain.clone(),
                sensitivity: input.sensitivity.clone(),
                is_pinned: input.is_pinned,
                use_count: 1,
                created_at: now,
                last_used_at: now,
                image_width: input.image_width,
                image_height: input.image_height,
                has_thumbnail: has_thumb,
                expires_at,
                local_only: input.local_only,
                has_ocr_text: false,
                ocr_preview: None,
                ocr_is_secret: false,
                ocr_entities: Vec::new(),
                is_locked: false,
                needs_unlock: false,
                is_content_truncated: input.content_type == "files",
                secret_kind: None,
                table_tsv: None,
                table_markdown: None,
            },
            false,
        ))
    }

    pub fn load_clipboard_summaries_by_ids(
        &self,
        ids: &[String],
    ) -> PanomResult<Vec<DecryptedClipSummary>> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let guard = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let refs: Vec<&str> = ids.iter().map(String::as_str).collect();
        load_clip_summaries_by_ids(
            &guard.conn,
            &guard.local_dek,
            guard.vault_dek.as_ref(),
            &refs,
            now_epoch_ms(),
        )
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub fn list_clipboard_items(&self, limit: usize) -> PanomResult<Vec<DecryptedClipSummary>> {
        self.list_clipboard_items_filtered(None, false, limit)
    }

    pub fn list_clipboard_items_filtered(
        &self,
        content_type: Option<&str>,
        pinned_only: bool,
        limit: usize,
    ) -> PanomResult<Vec<DecryptedClipSummary>> {
        self.list_clipboard_items_filtered_page(content_type, pinned_only, limit, 0)
    }

    #[allow(clippy::too_many_lines)]
    pub fn list_clipboard_items_filtered_page(
        &self,
        content_type: Option<&str>,
        pinned_only: bool,
        limit: usize,
        offset: usize,
    ) -> PanomResult<Vec<DecryptedClipSummary>> {
        let guard = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let now = now_epoch_ms();

        let mut where_parts = vec![
            "deleted_at IS NULL".to_owned(),
            "(expires_at IS NULL OR expires_at > ?1)".to_owned(),
        ];
        if pinned_only {
            where_parts.push("is_pinned = 1".to_owned());
        }
        let mut kind_param: Option<String> = None;
        let has_filter_oracle = pinned_only
            || content_type
                .map(str::trim)
                .is_some_and(|k| !k.is_empty() && k != "all");
        if has_filter_oracle && guard.vault_dek.is_none() {
            where_parts.push("(is_locked = 0 AND key_scope = 'local_dek')".to_owned());
        }
        if let Some(kind) = content_type.map(str::trim).filter(|k| !k.is_empty() && *k != "all") {
            match kind {
                "secret" => where_parts.push("sensitivity IN ('secret', 'masked')".to_owned()),
                "finance" => where_parts.push(
                    "(content_type IN ('iban', 'vkn', 'otp', 'secret'))"
                        .to_owned(),
                ),
                "text" => where_parts.push(
                    "content_type IN ('text', 'email', 'phone', 'color_hex', 'json', 'vkn')"
                        .to_owned(),
                ),
                other => {
                    kind_param = Some(other.to_owned());
                    where_parts.push("content_type = ?4".to_owned());
                }
            }
        }

        let sql = format!(
            "SELECT id, content_type, preview_nonce, preview_ciphertext,
                    source_meta_nonce, source_meta_ciphertext,
                    source_app, sensitivity, is_pinned, use_count, byte_size, char_count,
                    image_width, image_height, thumb_path, created_at, last_used_at, expires_at,
                    ocr_nonce, ocr_ciphertext, is_locked, key_scope
             FROM clipboard_items
             WHERE {}
             ORDER BY is_pinned DESC, pin_order ASC, last_used_at DESC
             LIMIT ?2 OFFSET ?3",
            where_parts.join(" AND ")
        );

        let mut stmt = guard
            .conn
            .prepare(&sql)
            .map_err(|e| PanomError::Database(format!("Filtreli liste sorgu hatası: {e}")))?;

        let lim_i64 = i64::try_from(limit.max(1)).unwrap_or(100);
        let off_i64 = i64::try_from(offset).unwrap_or(0);
        let mut sql_params: Vec<&dyn rusqlite::ToSql> = vec![&now, &lim_i64, &off_i64];
        if let Some(ref kp) = kind_param {
            sql_params.push(kp);
        }

        let rows = stmt
            .query_map(rusqlite::params_from_iter(sql_params), map_raw_clip_summary_row)
            .map_err(|e| PanomError::Database(format!("Filtreli liste okuma hatası: {e}")))?;

        let mut out = Vec::new();
        for row in rows {
            let raw = row.map_err(|e| PanomError::Database(format!("Satır okuma hatası: {e}")))?;
            out.push(decrypt_raw_clip_summary(
                &guard.local_dek,
                guard.vault_dek.as_ref(),
                raw,
            ));
        }
        Ok(out)
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub fn search_clipboard_items(
        &self,
        query: &str,
        limit: usize,
    ) -> PanomResult<Vec<DecryptedClipSummary>> {
        self.search_clipboard_items_filtered(query, None, false, limit)
    }

    pub fn search_clipboard_items_filtered(
        &self,
        query: &str,
        content_type: Option<&str>,
        pinned_only: bool,
        limit: usize,
    ) -> PanomResult<Vec<DecryptedClipSummary>> {
        let kind_filter = content_type
            .map(str::trim)
            .filter(|k| !k.is_empty() && *k != "all");

        // Secret/masked & Finance/ID items bypass RamSearchIndex for zero secret leak
        // and search safely in-memory against masked previews, type tags & metadata.
        if matches!(kind_filter, Some("secret" | "finance")) {
            let items = self.list_clipboard_items_filtered(kind_filter, pinned_only, 200)?;
            let q = query.trim().to_ascii_lowercase();
            let mut filtered: Vec<DecryptedClipSummary> = if q.is_empty() {
                items
            } else {
                items
                    .into_iter()
                    .filter(|it| {
                        it.preview.to_ascii_lowercase().contains(&q)
                            || it.content_type.to_ascii_lowercase().contains(&q)
                            || it
                                .secret_kind
                                .as_deref()
                                .is_some_and(|k| k.to_ascii_lowercase().contains(&q))
                            || it
                                .source_app
                                .as_deref()
                                .is_some_and(|a| a.to_ascii_lowercase().contains(&q))
                            || it
                                .source_title
                                .as_deref()
                                .is_some_and(|t| t.to_ascii_lowercase().contains(&q))
                    })
                    .collect()
            };
            filtered.truncate(limit);
            return Ok(filtered);
        }

        let t0 = Instant::now();
        let guard = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let include_vault = guard.vault_dek.is_some();
        let fetch_cap = if kind_filter.is_some() || pinned_only {
            limit.saturating_mul(4).clamp(40, 200)
        } else {
            limit
        };
        let hits: Vec<SearchHit> = guard.search.search(
            query,
            include_vault,
            Some(SearchDocKind::ClipboardItem),
            fetch_cap,
        );
        let elapsed_us = u64::try_from(t0.elapsed().as_micros()).unwrap_or(0);
        self.last_search_us
            .store(elapsed_us, std::sync::atomic::Ordering::Release);

        let now = now_epoch_ms();
        let hit_ids: Vec<&str> = hits.iter().map(|h| h.id.as_str()).collect();
        let mut loaded = load_clip_summaries_by_ids(
            &guard.conn,
            &guard.local_dek,
            guard.vault_dek.as_ref(),
            &hit_ids,
            now,
        )?;
        if pinned_only || kind_filter.is_some() {
            loaded.retain(|item| {
                if pinned_only && !item.is_pinned {
                    return false;
                }
                match kind_filter {
                    None | Some("all") => true,
                    Some("text") => matches!(
                        item.content_type.as_str(),
                        "text" | "email" | "phone" | "color_hex" | "json" | "vkn"
                    ),
                    Some(k) => item.content_type == k,
                }
            });
            loaded.truncate(limit);
        }
        Ok(loaded)
    }

    pub fn touch_clipboard_item_used(&self, id: &str) -> PanomResult<bool> {
        let guard = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let now = now_epoch_ms();
        let affected = guard
            .conn
            .execute(
                "UPDATE clipboard_items
                 SET use_count = use_count + 1, last_used_at = ?2
                 WHERE id = ?1 AND deleted_at IS NULL",
                params![id, now],
            )
            .map_err(|e| PanomError::Database(format!("Kullanım güncelleme hatası: {e}")))?;
        drop(guard);
        if affected > 0 {
            self.bump_mutation_gen();
        }
        Ok(affected > 0)
    }

    /// Decrypts and returns the full raw clipboard payload along with `(content_type, sensitivity, is_locked)`.
    pub fn get_clipboard_item_meta_and_bytes(
        &self,
        id: &str,
    ) -> PanomResult<(String, String, bool, Zeroizing<Vec<u8>>)> {
        type MetaPayloadRow = (String, String, Vec<u8>, Vec<u8>, Option<String>, bool, String);
        let mut guard = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let now = now_epoch_ms();
        let row: Option<MetaPayloadRow> = guard
            .conn
            .query_row(
                "SELECT content_type, sensitivity, nonce, ciphertext, blob_path, is_locked, key_scope
                 FROM clipboard_items
                 WHERE id = ?1 AND deleted_at IS NULL
                   AND (expires_at IS NULL OR expires_at > ?2)",
                params![id, now],
                |r| {
                    Ok((
                        r.get(0)?,
                        r.get(1)?,
                        r.get(2)?,
                        r.get(3)?,
                        r.get(4)?,
                        r.get::<_, i64>(5)? != 0,
                        r.get(6)?,
                    ))
                },
            )
            .optional()
            .map_err(|e| PanomError::Database(format!("İçerik sorgu hatası: {e}")))?;

        let Some((content_type, sensitivity, nonce, ciphertext, blob_path, is_locked, key_scope)) =
            row
        else {
            return Err(PanomError::Database(
                "Pano öğesi bulunamadı veya süresi doldu".to_owned(),
            ));
        };
        let eff_locked = is_locked || key_scope == "vault_dek";
        let (key, scope_str) = if eff_locked {
            let vk = guard.vault_dek.clone().ok_or(PanomError::VaultLocked)?;
            guard.vault_last_activity = Some(Instant::now());
            (vk, "vault_dek")
        } else {
            (guard.local_dek.clone(), "local_dek")
        };

        let bytes = if let Some(rel) = blob_path {
            read_encrypted_blob(&guard.blobs_dir, &rel, &key, id, "content", scope_str)?
        } else {
            let aad = format!("panom-v1|clipboard_items|{id}|content|{scope_str}");
            decrypt_field(&key, &aad, &nonce, &ciphertext)?
        };
        Ok((content_type, sensitivity, eff_locked, bytes))
    }

    /// Decrypts and returns the full raw clipboard payload (inline or `blobs/*.enc`) in a `Zeroizing` buffer.
    pub fn get_clipboard_item_content(&self, id: &str) -> PanomResult<Zeroizing<Vec<u8>>> {
        self.get_clipboard_item_meta_and_bytes(id).map(|(_, _, _, b)| b)
    }

    pub fn get_clipboard_thumbnail_data_url(&self, id: &str) -> PanomResult<Option<String>> {
        let guard = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let now = now_epoch_ms();
        let row: Option<(Option<String>, bool, String)> = guard
            .conn
            .query_row(
                "SELECT thumb_path, is_locked, key_scope FROM clipboard_items
                 WHERE id = ?1 AND deleted_at IS NULL
                   AND (expires_at IS NULL OR expires_at > ?2)",
                params![id, now],
                |r| Ok((r.get(0)?, r.get::<_, i64>(1)? != 0, r.get(2)?)),
            )
            .optional()
            .map_err(|e| PanomError::Database(format!("Thumbnail sorgu hatası: {e}")))?;
        let Some((Some(rel), is_locked, key_scope)) = row else {
            return Ok(None);
        };
        let eff_locked = is_locked || key_scope == "vault_dek";
        let (key, scope_str) = if eff_locked {
            let vk = guard.vault_dek.clone().ok_or(PanomError::VaultLocked)?;
            (vk, "vault_dek")
        } else {
            (guard.local_dek.clone(), "local_dek")
        };
        let bytes = read_encrypted_blob(&guard.blobs_dir, &rel, &key, id, "thumb", scope_str)?;
        Ok(Some(format!("data:image/png;base64,{}", encode_base64(&bytes))))
    }

    pub fn get_clipboard_image_data_url(&self, id: &str) -> PanomResult<Option<String>> {
        let (ctype, _, _, bytes) = self.get_clipboard_item_meta_and_bytes(id)?;
        if ctype != "image" {
            return Ok(None);
        }
        Ok(Some(format!("data:image/png;base64,{}", encode_base64(&bytes))))
    }

    pub fn delete_clipboard_item(&self, id: &str) -> PanomResult<bool> {
        type DeleteRow = (Option<String>, Option<String>, bool, String);
        let mut guard = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let row: Option<DeleteRow> = guard
            .conn
            .query_row(
                "SELECT blob_path, thumb_path, is_locked, key_scope FROM clipboard_items WHERE id = ?1",
                params![id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get::<_, i64>(2)? != 0, r.get(3)?)),
            )
            .optional()
            .map_err(|e| PanomError::Database(format!("Silme sorgu hatası: {e}")))?;

        let Some((blob_path, thumb_path, is_locked, key_scope)) = row else {
            return Ok(false);
        };
        if (is_locked || key_scope == "vault_dek") && guard.vault_dek.is_none() {
            return Err(PanomError::VaultLocked);
        }

        let affected = guard
            .conn
            .execute("DELETE FROM clipboard_items WHERE id = ?1", params![id])
            .map_err(|e| PanomError::Database(format!("Silme hatası: {e}")))?;
        let _ = guard.conn.execute(
            "DELETE FROM context_usage_affinity WHERE item_type = 'clipboard' AND item_id = ?1",
            params![id],
        );
        guard.search.remove(id);
        if let Some(rel) = blob_path {
            delete_blob_secure(&guard.blobs_dir, &rel);
        }
        if let Some(rel) = thumb_path {
            delete_blob_secure(&guard.blobs_dir, &rel);
        }
        if affected > 0 {
            let _ = guard
                .conn
                .execute_batch("PRAGMA incremental_vacuum(32); PRAGMA wal_checkpoint(TRUNCATE);");
        }
        drop(guard);
        if affected > 0 {
            self.bump_mutation_gen();
        }
        Ok(affected > 0)
    }

    pub fn delete_clipboard_items_batch(&self, ids: &[String]) -> PanomResult<ClearClipsResult> {
        type DeleteRow = (Option<String>, Option<String>, bool, String);
        let mut guard = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut deleted = 0_usize;
        let mut skipped_locked = 0_usize;
        let mut seen = HashSet::new();

        for raw_id in ids {
            let id = raw_id.trim();
            if id.is_empty() || !seen.insert(id.to_owned()) {
                continue;
            }
            let row: Option<DeleteRow> = guard
                .conn
                .query_row(
                    "SELECT blob_path, thumb_path, is_locked, key_scope FROM clipboard_items WHERE id = ?1",
                    params![id],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get::<_, i64>(2)? != 0, r.get(3)?)),
                )
                .optional()
                .map_err(|e| PanomError::Database(format!("Toplu silme sorgu hatası: {e}")))?;

            let Some((blob_path, thumb_path, is_locked, key_scope)) = row else {
                continue;
            };
            if (is_locked || key_scope == "vault_dek") && guard.vault_dek.is_none() {
                skipped_locked += 1;
                continue;
            }

            let affected = guard
                .conn
                .execute("DELETE FROM clipboard_items WHERE id = ?1", params![id])
                .map_err(|e| PanomError::Database(format!("Toplu silme hatası: {e}")))?;
            let _ = guard.conn.execute(
                "DELETE FROM context_usage_affinity WHERE item_type = 'clipboard' AND item_id = ?1",
                params![id],
            );
            guard.search.remove(id);
            if let Some(rel) = blob_path {
                delete_blob_secure(&guard.blobs_dir, &rel);
            }
            if let Some(rel) = thumb_path {
                delete_blob_secure(&guard.blobs_dir, &rel);
            }
            if affected > 0 {
                deleted += affected;
            }
        }

        if deleted > 0 {
            let _ = guard
                .conn
                .execute_batch("PRAGMA incremental_vacuum(64); PRAGMA wal_checkpoint(TRUNCATE);");
        }
        drop(guard);
        if deleted > 0 {
            self.bump_mutation_gen();
        }
        Ok(ClearClipsResult {
            deleted,
            skipped_locked,
        })
    }

    pub fn clear_clipboard_items(&self, include_pinned: bool) -> PanomResult<ClearClipsResult> {
        type ClearRow = (String, Option<String>, Option<String>, bool, String);
        let mut guard = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let sql = if include_pinned {
            "SELECT id, blob_path, thumb_path, is_locked, key_scope
             FROM clipboard_items
             WHERE deleted_at IS NULL"
        } else {
            "SELECT id, blob_path, thumb_path, is_locked, key_scope
             FROM clipboard_items
             WHERE deleted_at IS NULL AND is_pinned = 0"
        };
        let rows: Vec<ClearRow> = {
            let mut stmt = guard
                .conn
                .prepare(sql)
                .map_err(|e| PanomError::Database(format!("Pano temizleme sorgu hatası: {e}")))?;
            let iter = stmt
                .query_map([], |r| {
                    Ok((
                        r.get(0)?,
                        r.get(1)?,
                        r.get(2)?,
                        r.get::<_, i64>(3)? != 0,
                        r.get(4)?,
                    ))
                })
                .map_err(|e| PanomError::Database(format!("Pano temizleme okuma hatası: {e}")))?;
            iter.collect::<Result<Vec<_>, _>>()
                .map_err(|e| PanomError::Database(format!("Pano temizleme satır hatası: {e}")))?
        };

        let mut deleted = 0_usize;
        let mut skipped_locked = 0_usize;
        for (id, blob_path, thumb_path, is_locked, key_scope) in rows {
            if (is_locked || key_scope == "vault_dek") && guard.vault_dek.is_none() {
                skipped_locked += 1;
                continue;
            }
            let affected = guard
                .conn
                .execute("DELETE FROM clipboard_items WHERE id = ?1", params![id])
                .map_err(|e| PanomError::Database(format!("Pano temizleme silme hatası: {e}")))?;
            let _ = guard.conn.execute(
                "DELETE FROM context_usage_affinity WHERE item_type = 'clipboard' AND item_id = ?1",
                params![id],
            );
            guard.search.remove(&id);
            if let Some(rel) = blob_path {
                delete_blob_secure(&guard.blobs_dir, &rel);
            }
            if let Some(rel) = thumb_path {
                delete_blob_secure(&guard.blobs_dir, &rel);
            }
            if affected > 0 {
                deleted += affected;
            }
        }

        if deleted > 0 {
            let _ = guard
                .conn
                .execute_batch("PRAGMA incremental_vacuum(64); PRAGMA wal_checkpoint(TRUNCATE);");
        }
        drop(guard);
        if deleted > 0 {
            self.bump_mutation_gen();
        }
        Ok(ClearClipsResult {
            deleted,
            skipped_locked,
        })
    }

    pub fn set_clipboard_pinned(&self, id: &str, pinned: bool) -> PanomResult<bool> {
        let guard = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let locked_row: Option<(bool, String)> = guard
            .conn
            .query_row(
                "SELECT is_locked, key_scope FROM clipboard_items WHERE id = ?1 AND deleted_at IS NULL",
                params![id],
                |r| Ok((r.get::<_, i64>(0)? != 0, r.get(1)?)),
            )
            .optional()
            .map_err(|e| PanomError::Database(format!("Sabitleme kilit sorgu hatası: {e}")))?;
        if let Some((is_locked, key_scope)) = locked_row
            && (is_locked || key_scope == "vault_dek")
            && guard.vault_dek.is_none()
        {
            return Err(PanomError::VaultLocked);
        }
        let affected = guard
            .conn
            .execute(
                "UPDATE clipboard_items SET is_pinned = ?2 WHERE id = ?1 AND deleted_at IS NULL",
                params![id, i64::from(pinned)],
            )
            .map_err(|e| PanomError::Database(format!("Sabitleme hatası: {e}")))?;
        drop(guard);
        if affected > 0 {
            self.bump_mutation_gen();
        }
        Ok(affected > 0)
    }

    /// Atomically locks or unlocks a clipboard item (`🔒 Kasaya Al` / `🔓 Kasadan Çıkar`),
    /// re-encrypting content (inline or `.enc` blob), thumbnail, preview, source meta, and OCR payload
    /// between `local_dek` and `vault_dek`, and moving its entry between Public and Vault `RamSearchIndex`.
    #[allow(clippy::too_many_lines)]
    pub fn set_clipboard_item_locked(&self, id: &str, locked: bool) -> PanomResult<bool> {
        type ClipRekeyRow = (
            String,
            String,
            Vec<u8>,
            Vec<u8>,
            Option<Vec<u8>>,
            Option<Vec<u8>>,
            Option<Vec<u8>>,
            Option<Vec<u8>>,
            Option<String>,
            Option<String>,
            Option<String>,
            Option<Vec<u8>>,
            Option<Vec<u8>>,
            bool,
            String,
        );
        let mut guard = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let vault_dek = guard.vault_dek.clone().ok_or(PanomError::VaultLocked)?;
        let local_dek = guard.local_dek.clone();
        let now = now_epoch_ms();

        let row: Option<ClipRekeyRow> = guard
            .conn
            .query_row(
                "SELECT content_type, sensitivity, nonce, ciphertext,
                        preview_nonce, preview_ciphertext,
                        source_meta_nonce, source_meta_ciphertext,
                        source_app, blob_path, thumb_path, ocr_nonce, ocr_ciphertext,
                        is_locked, key_scope
                 FROM clipboard_items
                 WHERE id = ?1 AND deleted_at IS NULL
                   AND (expires_at IS NULL OR expires_at > ?2)",
                params![id, now],
                |r| {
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
                        r.get(12)?,
                        r.get::<_, i64>(13)? != 0,
                        r.get(14)?,
                    ))
                },
            )
            .optional()
            .map_err(|e| PanomError::Database(format!("Pano kilit sorgu hatası: {e}")))?;
        let Some((
            ctype,
            sensitivity,
            cn,
            cct,
            pn,
            pc,
            mn,
            mc,
            source_app,
            old_blob_path,
            old_thumb_path,
            on,
            oc,
            was_locked,
            old_scope,
        )) = row
        else {
            return Ok(false);
        };
        let eff_was_locked = was_locked || old_scope == "vault_dek";
        if eff_was_locked == locked {
            return Ok(false);
        }

        let (from_key, from_scope) = if eff_was_locked {
            (&vault_dek, "vault_dek")
        } else {
            (&local_dek, "local_dek")
        };
        let (to_key, to_scope, doc_scope) = if locked {
            (&vault_dek, "vault_dek", SearchDocScope::Vault)
        } else {
            (&local_dek, "local_dek", SearchDocScope::Public)
        };

        let mut content_plain_for_search: Option<Zeroizing<String>> = None;
        let (new_blob_path, new_cn, new_cct) = if let Some(ref rel) = old_blob_path {
            let plain =
                read_encrypted_blob(&guard.blobs_dir, rel, from_key, id, "content", from_scope)?;
            if ctype != "image" {
                content_plain_for_search =
                    Some(Zeroizing::new(String::from_utf8_lossy(&plain).into_owned()));
            }
            let written = write_encrypted_blob(
                &guard.blobs_dir,
                to_key,
                id,
                "content",
                to_scope,
                &plain,
                false,
            )?;
            let (empty_n, empty_ct) = encrypt_field(
                to_key,
                &format!("panom-v1|clipboard_items|{id}|content|{to_scope}"),
                b"",
            )?;
            (Some(written), empty_n, empty_ct)
        } else {
            let plain = decrypt_field(
                from_key,
                &format!("panom-v1|clipboard_items|{id}|content|{from_scope}"),
                &cn,
                &cct,
            )?;
            if ctype != "image" {
                content_plain_for_search =
                    Some(Zeroizing::new(String::from_utf8_lossy(&plain).into_owned()));
            }
            let (enc_n, enc_ct) = encrypt_field(
                to_key,
                &format!("panom-v1|clipboard_items|{id}|content|{to_scope}"),
                &plain,
            )?;
            (None, enc_n, enc_ct)
        };

        let new_thumb_path = if let Some(ref rel) = old_thumb_path {
            let t_plain = match read_encrypted_blob(
                &guard.blobs_dir,
                rel,
                from_key,
                id,
                "thumb",
                from_scope,
            ) {
                Ok(tp) => tp,
                Err(e) => {
                    if let Some(ref nb) = new_blob_path {
                        delete_blob_secure(&guard.blobs_dir, nb);
                    }
                    return Err(e);
                }
            };
            match write_encrypted_blob(
                &guard.blobs_dir,
                to_key,
                id,
                "thumb",
                to_scope,
                &t_plain,
                true,
            ) {
                Ok(written) => Some(written),
                Err(e) => {
                    if let Some(ref nb) = new_blob_path {
                        delete_blob_secure(&guard.blobs_dir, nb);
                    }
                    return Err(e);
                }
            }
        } else {
            None
        };

        let mut preview_plain_str = Zeroizing::new(String::new());
        let (enc_prev_nonce, enc_prev_cipher) = if let (Some(p_n), Some(p_c)) = (pn, pc) {
            let p_plain = match decrypt_field(
                from_key,
                &format!("panom-v1|clipboard_items|{id}|preview|{from_scope}"),
                &p_n,
                &p_c,
            ) {
                Ok(v) => v,
                Err(e) => {
                    if let Some(ref nb) = new_blob_path {
                        delete_blob_secure(&guard.blobs_dir, nb);
                    }
                    if let Some(ref nt) = new_thumb_path {
                        delete_blob_secure(&guard.blobs_dir, nt);
                    }
                    return Err(e);
                }
            };
            preview_plain_str = Zeroizing::new(String::from_utf8_lossy(&p_plain).into_owned());
            let (epn, epc) = match encrypt_field(
                to_key,
                &format!("panom-v1|clipboard_items|{id}|preview|{to_scope}"),
                &p_plain,
            ) {
                Ok(v) => v,
                Err(e) => {
                    if let Some(ref nb) = new_blob_path {
                        delete_blob_secure(&guard.blobs_dir, nb);
                    }
                    if let Some(ref nt) = new_thumb_path {
                        delete_blob_secure(&guard.blobs_dir, nt);
                    }
                    return Err(e);
                }
            };
            (Some(epn), Some(epc))
        } else {
            (None, None)
        };

        let mut meta_obj = SourceMeta::default();
        let (enc_meta_nonce, enc_meta_cipher) = if let (Some(m_n), Some(m_c)) = (mn, mc) {
            let m_plain = match decrypt_field(
                from_key,
                &format!("panom-v1|clipboard_items|{id}|source_meta|{from_scope}"),
                &m_n,
                &m_c,
            ) {
                Ok(v) => v,
                Err(e) => {
                    if let Some(ref nb) = new_blob_path {
                        delete_blob_secure(&guard.blobs_dir, nb);
                    }
                    if let Some(ref nt) = new_thumb_path {
                        delete_blob_secure(&guard.blobs_dir, nt);
                    }
                    return Err(e);
                }
            };
            if let Ok(parsed) = serde_json::from_slice::<SourceMeta>(&m_plain) {
                meta_obj = parsed;
            }
            let (emn, emc) = match encrypt_field(
                to_key,
                &format!("panom-v1|clipboard_items|{id}|source_meta|{to_scope}"),
                &m_plain,
            ) {
                Ok(v) => v,
                Err(e) => {
                    if let Some(ref nb) = new_blob_path {
                        delete_blob_secure(&guard.blobs_dir, nb);
                    }
                    if let Some(ref nt) = new_thumb_path {
                        delete_blob_secure(&guard.blobs_dir, nt);
                    }
                    return Err(e);
                }
            };
            (Some(emn), Some(emc))
        } else {
            (None, None)
        };

        let mut ocr_search_text = Zeroizing::new(String::new());
        let (enc_ocr_nonce, enc_ocr_cipher) = if let (Some(o_n), Some(o_c)) = (on, oc) {
            let o_plain = match decrypt_field(
                from_key,
                &format!("panom-v1|clipboard_items|{id}|ocr|{from_scope}"),
                &o_n,
                &o_c,
            ) {
                Ok(v) => v,
                Err(e) => {
                    if let Some(ref nb) = new_blob_path {
                        delete_blob_secure(&guard.blobs_dir, nb);
                    }
                    if let Some(ref nt) = new_thumb_path {
                        delete_blob_secure(&guard.blobs_dir, nt);
                    }
                    return Err(e);
                }
            };
            if let Ok(ocr) = serde_json::from_slice::<crate::ocr::StoredOcrPayload>(&o_plain)
                && !ocr.encrypted_empty
                && !ocr.is_secret
            {
                ocr_search_text = Zeroizing::new(ocr.text);
            }
            let (eon, eoc) = match encrypt_field(
                to_key,
                &format!("panom-v1|clipboard_items|{id}|ocr|{to_scope}"),
                &o_plain,
            ) {
                Ok(v) => v,
                Err(e) => {
                    if let Some(ref nb) = new_blob_path {
                        delete_blob_secure(&guard.blobs_dir, nb);
                    }
                    if let Some(ref nt) = new_thumb_path {
                        delete_blob_secure(&guard.blobs_dir, nt);
                    }
                    return Err(e);
                }
            };
            (Some(eon), Some(eoc))
        } else {
            (None, None)
        };

        let db_res: Result<(), rusqlite::Error> = (|| {
            let tx = guard.conn.transaction()?;
            tx.execute(
                "UPDATE clipboard_items
                 SET is_locked = ?2, key_scope = ?3,
                     nonce = ?4, ciphertext = ?5,
                     preview_nonce = ?6, preview_ciphertext = ?7,
                     source_meta_nonce = ?8, source_meta_ciphertext = ?9,
                     blob_path = ?10, thumb_path = ?11,
                     ocr_nonce = ?12, ocr_ciphertext = ?13
                 WHERE id = ?1",
                params![
                    id,
                    i64::from(locked),
                    to_scope,
                    new_cn,
                    new_cct,
                    enc_prev_nonce,
                    enc_prev_cipher,
                    enc_meta_nonce,
                    enc_meta_cipher,
                    new_blob_path,
                    new_thumb_path,
                    enc_ocr_nonce,
                    enc_ocr_cipher,
                ],
            )?;
            tx.commit()
        })();
        if let Err(err) = db_res {
            if let Some(ref b) = new_blob_path {
                delete_blob_secure(&guard.blobs_dir, b);
            }
            if let Some(ref t) = new_thumb_path {
                delete_blob_secure(&guard.blobs_dir, t);
            }
            return Err(PanomError::Database(format!("Pano kilit güncelleme hatası: {err}")));
        }
        if let Some(ref old_b) = old_blob_path {
            delete_blob_secure(&guard.blobs_dir, old_b);
        }
        if let Some(ref old_t) = old_thumb_path {
            delete_blob_secure(&guard.blobs_dir, old_t);
        }
        if locked {
            let _ = guard.conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);");
        }

        if sensitivity == "normal" {
            let mut idx_text = content_plain_for_search.unwrap_or_else(|| {
                Zeroizing::new(format!(
                    "{} gorsel resim image {}",
                    preview_plain_str.as_str(),
                    ocr_search_text.as_str()
                ))
            });
            if let Some(ref app) = source_app {
                idx_text.push(' ');
                idx_text.push_str(app);
            }
            if let Some(ref t) = meta_obj.source_title {
                idx_text.push(' ');
                idx_text.push_str(t);
            }
            if let Some(ref d) = meta_obj.source_domain {
                idx_text.push(' ');
                idx_text.push_str(d);
            }
            guard
                .search
                .upsert(id, doc_scope, SearchDocKind::ClipboardItem, &idx_text);
        }
        guard.vault_last_activity = Some(Instant::now());
        drop(guard);
        self.bump_mutation_gen();
        Ok(true)
    }

    pub fn list_pending_ocr_image_ids(&self, limit: usize) -> PanomResult<Vec<String>> {
        let guard = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let now = now_epoch_ms();
        let cap = i64::try_from(limit.clamp(1, 64)).unwrap_or(16);
        let mut stmt = guard
            .conn
            .prepare(
                "SELECT id FROM clipboard_items
                 WHERE deleted_at IS NULL
                   AND is_locked = 0
                   AND key_scope = 'local_dek'
                   AND content_type = 'image'
                   AND ocr_nonce IS NULL
                   AND (expires_at IS NULL OR expires_at > ?1)
                 ORDER BY created_at DESC LIMIT ?2",
            )
            .map_err(|e| PanomError::Database(format!("Bekleyen OCR sorgu hatası: {e}")))?;
        let iter = stmt
            .query_map(params![now, cap], |r| r.get::<_, String>(0))
            .map_err(|e| PanomError::Database(format!("Bekleyen OCR satır hatası: {e}")))?;
        let mut ids = Vec::new();
        for id in iter {
            ids.push(id.map_err(|e| PanomError::Database(format!("Bekleyen OCR okuma hatası: {e}")))?);
        }
        Ok(ids)
    }

    #[allow(clippy::too_many_lines)]
    pub fn save_clipboard_ocr_result(
        &self,
        id: &str,
        payload: &crate::ocr::StoredOcrPayload,
    ) -> PanomResult<()> {
        type MetaRow = (
            String,
            Option<Vec<u8>>,
            Option<Vec<u8>>,
            Option<Vec<u8>>,
            Option<Vec<u8>>,
            Option<String>,
            Option<i64>,
            Option<i64>,
        );
        type MetaNonceRow = (Option<Vec<u8>>, Option<Vec<u8>>);
        let mut guard = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let lock_row: Option<(bool, String)> = guard
            .conn
            .query_row(
                "SELECT is_locked, key_scope FROM clipboard_items WHERE id = ?1 AND deleted_at IS NULL",
                params![id],
                |r| Ok((r.get::<_, i64>(0)? != 0, r.get(1)?)),
            )
            .optional()
            .map_err(|e| PanomError::Database(format!("OCR kilit sorgu hatası: {e}")))?;
        let Some((is_locked, key_scope)) = lock_row else {
            return Ok(());
        };
        let eff_locked = is_locked || key_scope == "vault_dek";
        let (active_key, active_scope, search_scope) = if eff_locked {
            let vk = guard.vault_dek.clone().ok_or(PanomError::VaultLocked)?;
            (vk, "vault_dek", SearchDocScope::Vault)
        } else {
            (guard.local_dek.clone(), "local_dek", SearchDocScope::Public)
        };

        let now = now_epoch_ms();
        let json = serde_json::to_vec(payload)
            .map_err(|e| PanomError::Database(format!("OCR JSON hatası: {e}")))?;
        let aad = format!("panom-v1|clipboard_items|{id}|ocr|{active_scope}");
        let (o_nonce, o_ct) = encrypt_field(&active_key, &aad, &json)?;
        let affected = guard
            .conn
            .execute(
                "UPDATE clipboard_items SET ocr_nonce = ?2, ocr_ciphertext = ?3
                 WHERE id = ?1 AND deleted_at IS NULL",
                params![id, o_nonce, o_ct],
            )
            .map_err(|e| PanomError::Database(format!("OCR kaydetme hatası: {e}")))?;
        if affected == 0 {
            return Ok(());
        }
        self.bump_mutation_gen();

        if payload.is_secret {
            guard.search.remove(id);
            let default_exp = now.saturating_add(60_000);
            let (meta_nonce, meta_cipher): MetaNonceRow = guard
                .conn
                .query_row(
                    "SELECT source_meta_nonce, source_meta_ciphertext
                     FROM clipboard_items WHERE id = ?1 AND deleted_at IS NULL",
                    params![id],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .unwrap_or((None, None));
            let mut meta = decrypt_source_meta(&active_key, active_scope, id, meta_nonce, meta_cipher);
            meta.local_only = true;
            let meta_bytes = serde_json::to_vec(&meta)
                .map_err(|e| PanomError::Database(format!("Meta serileştirme hatası: {e}")))?;
            let meta_aad = format!("panom-v1|clipboard_items|{id}|source_meta|{active_scope}");
            let (enc_nonce, enc_cipher) = encrypt_field(&active_key, &meta_aad, &meta_bytes)?;
            guard
                .conn
                .execute(
                    "UPDATE clipboard_items
                     SET sensitivity = CASE WHEN sensitivity = 'normal' THEN 'masked' ELSE sensitivity END,
                         expires_at = COALESCE(expires_at, ?2),
                         source_meta_nonce = ?3,
                         source_meta_ciphertext = ?4
                     WHERE id = ?1 AND deleted_at IS NULL",
                    params![id, default_exp, enc_nonce, enc_cipher],
                )
                .map_err(|e| PanomError::Database(format!("Gizli OCR güncelleme hatası: {e}")))?;
            return Ok(());
        }

        if let Some((sens, pn, pc, mn, mc, app, img_w, img_h)) = guard
            .conn
            .query_row(
                "SELECT sensitivity, preview_nonce, preview_ciphertext,
                        source_meta_nonce, source_meta_ciphertext,
                        source_app, image_width, image_height
                 FROM clipboard_items WHERE id = ?1 AND deleted_at IS NULL",
                params![id],
                |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, Option<Vec<u8>>>(1)?,
                        r.get::<_, Option<Vec<u8>>>(2)?,
                        r.get::<_, Option<Vec<u8>>>(3)?,
                        r.get::<_, Option<Vec<u8>>>(4)?,
                        r.get::<_, Option<String>>(5)?,
                        r.get::<_, Option<i64>>(6)?,
                        r.get::<_, Option<i64>>(7)?,
                    ))
                },
            )
            .optional()
            .map_err(|e| PanomError::Database(format!("OCR indeks sorgu hatası: {e}")))?
            as Option<MetaRow>
        {
            if sens != "normal" {
                guard.search.remove(id);
                return Ok(());
            }
            let mut idx_text = decrypt_preview_str(&active_key, active_scope, id, pn, pc);
            idx_text.push_str(" gorsel resim image");
            if let (Some(w), Some(h)) = (img_w, img_h) {
                let _ = std::fmt::Write::write_fmt(&mut idx_text, format_args!(" {w}x{h}"));
            }
            if let Some(a) = app {
                idx_text.push(' ');
                idx_text.push_str(&a);
            }
            let meta = decrypt_source_meta(&active_key, active_scope, id, mn, mc);
            if let Some(t) = meta.source_title {
                idx_text.push(' ');
                idx_text.push_str(&t);
            }
            if !payload.encrypted_empty && !payload.text.trim().is_empty() {
                idx_text.push(' ');
                idx_text.push_str(&payload.text);
            }
            guard.search.upsert(
                id,
                search_scope,
                SearchDocKind::ClipboardItem,
                &idx_text,
            );
        }
        drop(guard);
        self.bump_mutation_gen();
        Ok(())
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub fn get_clipboard_ocr_payload(
        &self,
        id: &str,
    ) -> PanomResult<Option<crate::ocr::StoredOcrPayload>> {
        self.get_clipboard_ocr_payload_with_lock(id)
            .map(|opt| opt.map(|(p, _)| p))
    }

    pub fn get_clipboard_ocr_payload_with_lock(
        &self,
        id: &str,
    ) -> PanomResult<Option<(crate::ocr::StoredOcrPayload, bool)>> {
        type EncryptedOcrBlobRow = Option<(Option<Vec<u8>>, Option<Vec<u8>>, bool, String)>;
        let guard = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let now = now_epoch_ms();
        let row: EncryptedOcrBlobRow = guard
            .conn
            .query_row(
                "SELECT ocr_nonce, ocr_ciphertext, is_locked, key_scope FROM clipboard_items
                 WHERE id = ?1 AND deleted_at IS NULL
                   AND (expires_at IS NULL OR expires_at > ?2)",
                params![id, now],
                |r| Ok((r.get(0)?, r.get(1)?, r.get::<_, i64>(2)? != 0, r.get(3)?)),
            )
            .optional()
            .map_err(|e| PanomError::Database(format!("OCR okuma hatası: {e}")))?;

        let Some((Some(on), Some(oc), is_locked, key_scope)) = row else {
            return Ok(None);
        };
        let eff_locked = is_locked || key_scope == "vault_dek";
        let (key, scope_str) = if eff_locked {
            (guard.vault_dek.as_ref().ok_or(PanomError::VaultLocked)?, "vault_dek")
        } else {
            (&guard.local_dek, "local_dek")
        };
        let aad = format!("panom-v1|clipboard_items|{id}|ocr|{scope_str}");
        let plain = decrypt_field(key, &aad, &on, &oc)?;
        let parsed = serde_json::from_slice::<crate::ocr::StoredOcrPayload>(&plain)
            .map_err(|e| PanomError::Database(format!("OCR JSON çözümleme hatası: {e}")))?;
        Ok(Some((parsed, eff_locked)))
    }

    #[allow(clippy::too_many_lines)]
    pub fn update_clipboard_item_text(
        &self,
        id: &str,
        new_text: &str,
    ) -> PanomResult<DecryptedClipSummary> {
        type EditMetaRow = (
            String,
            String,
            Option<String>,
            Option<Vec<u8>>,
            Option<Vec<u8>>,
            Option<String>,
            bool,
            String,
        );
        if new_text.is_empty() {
            return Err(PanomError::Config("Pano içeriği boş olamaz".to_owned()));
        }
        let mut guard = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let now = now_epoch_ms();
        let row: Option<EditMetaRow> = guard
            .conn
            .query_row(
                "SELECT content_type, sensitivity, blob_path, source_meta_nonce, source_meta_ciphertext,
                        source_app, is_locked, key_scope
                 FROM clipboard_items
                 WHERE id = ?1 AND deleted_at IS NULL
                   AND (expires_at IS NULL OR expires_at > ?2)",
                params![id, now],
                |r| {
                    Ok((
                        r.get(0)?,
                        r.get(1)?,
                        r.get(2)?,
                        r.get(3)?,
                        r.get(4)?,
                        r.get(5)?,
                        r.get::<_, i64>(6)? != 0,
                        r.get(7)?,
                    ))
                },
            )
            .optional()
            .map_err(|e| PanomError::Database(format!("Düzenlenecek öğe sorgu hatası: {e}")))?;

        let Some((content_type, sensitivity, old_blob, meta_nonce, meta_ct, _app, is_locked, key_scope)) =
            row
        else {
            return Err(PanomError::Database(
                "Pano öğesi bulunamadı veya süresi doldu".to_owned(),
            ));
        };
        if matches!(content_type.as_str(), "image" | "files") {
            return Err(PanomError::Config(
                "Yalnızca metin tabanlı pano öğeleri düzenlenebilir".to_owned(),
            ));
        }

        let eff_locked = is_locked || key_scope == "vault_dek";
        let (key, scope_str, search_scope) = if eff_locked {
            let vk = guard.vault_dek.clone().ok_or(PanomError::VaultLocked)?;
            guard.vault_last_activity = Some(Instant::now());
            (vk, "vault_dek", SearchDocScope::Vault)
        } else {
            (guard.local_dek.clone(), "local_dek", SearchDocScope::Public)
        };

        let char_count = new_text.chars().count();
        let byte_size = new_text.len();
        let dedup_hash = keyed_dedup_hash(&guard.local_dek, &content_type, new_text.as_bytes());
        let preview_raw = build_preview_text(new_text, &sensitivity);

        let aad_content = format!("panom-v1|clipboard_items|{id}|content|{scope_str}");
        let (next_blob, (nonce, ciphertext)) = if byte_size > BLOB_THRESHOLD_BYTES {
            let rel = write_encrypted_blob(
                &guard.blobs_dir,
                &key,
                id,
                "content",
                scope_str,
                new_text.as_bytes(),
                false,
            )?;
            let empty_env = encrypt_field(&key, &aad_content, b"")?;
            (Some(rel), empty_env)
        } else {
            let inline = encrypt_field(&key, &aad_content, new_text.as_bytes())?;
            (None, inline)
        };

        let aad_preview = format!("panom-v1|clipboard_items|{id}|preview|{scope_str}");
        let (p_nonce, p_ct) = encrypt_field(&key, &aad_preview, preview_raw.as_bytes())?;

        guard
            .conn
            .execute(
                "UPDATE clipboard_items
                 SET content_hash = ?2, nonce = ?3, ciphertext = ?4,
                     preview_nonce = ?5, preview_ciphertext = ?6,
                     blob_path = ?7, byte_size = ?8, char_count = ?9, last_used_at = ?10
                 WHERE id = ?1 AND deleted_at IS NULL",
                params![
                    id,
                    dedup_hash.as_slice(),
                    nonce,
                    ciphertext,
                    p_nonce,
                    p_ct,
                    next_blob,
                    i64::try_from(byte_size).unwrap_or(i64::MAX),
                    i64::try_from(char_count).unwrap_or(i64::MAX),
                    now,
                ],
            )
            .map_err(|e| {
                if let Some(ref rel) = next_blob
                    && old_blob.as_ref() != Some(rel)
                {
                    delete_blob_secure(&guard.blobs_dir, rel);
                }
                PanomError::Database(format!("Pano metin güncelleme hatası: {e}"))
            })?;

        if let Some(ref old_rel) = old_blob
            && next_blob.as_ref() != Some(old_rel)
        {
            delete_blob_secure(&guard.blobs_dir, old_rel);
        }

        if sensitivity == "normal" {
            let meta = decrypt_source_meta(&key, scope_str, id, meta_nonce, meta_ct);
            let idx_text = format!(
                "{} {} {}",
                new_text,
                meta.source_title.as_deref().unwrap_or(""),
                meta.source_domain.as_deref().unwrap_or("")
            );
            guard
                .search
                .upsert(id, search_scope, SearchDocKind::ClipboardItem, &idx_text);
        } else {
            guard.search.remove(id);
        }

        let summary = load_clip_summary_by_id(
            &guard.conn,
            &guard.local_dek,
            guard.vault_dek.as_ref(),
            id,
            now,
        )?
        .ok_or_else(|| PanomError::Database("Güncellenen pano öğesi okunamadı".to_owned()))?;
        drop(guard);
        self.bump_mutation_gen();
        Ok(summary)
    }
}

pub(crate) fn compute_is_content_truncated(
    content_type: &str,
    preview: &str,
    char_count: usize,
    sensitivity: &str,
    is_locked: bool,
) -> bool {
    if matches!(content_type, "image" | "image_ocr") {
        return false;
    }
    if content_type == "files" {
        return true;
    }
    is_locked
        || sensitivity != "normal"
        || preview.ends_with('…')
        || preview.chars().count() < char_count
        || char_count > 120
}

pub(crate) fn build_preview_text(content: &str, sensitivity: &str) -> String {
    let chars = content.chars().count();
    if sensitivity == "secret" {
        return format!("•••••••• ({chars} kar.)");
    }
    let collapsed = content.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut short: String = collapsed.chars().take(120).collect();
    if collapsed.chars().count() > 120 {
        short.push('…');
    }
    if sensitivity == "masked" && short.chars().count() > 6 {
        let tail: String = short
            .chars()
            .rev()
            .take(4)
            .collect::<String>()
            .chars()
            .rev()
            .collect();
        return format!("•••• {tail}");
    }
    short
}

pub(crate) fn load_clip_summary_by_id(
    conn: &Connection,
    local_dek: &PinnedKey,
    vault_dek: Option<&PinnedKey>,
    id: &str,
    now_ms: i64,
) -> PanomResult<Option<DecryptedClipSummary>> {
    let items = load_clip_summaries_by_ids(conn, local_dek, vault_dek, &[id], now_ms)?;
    Ok(items.into_iter().next())
}

fn encode_base64(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = usize::from(chunk[0]);
        let b1 = usize::from(chunk.get(1).copied().unwrap_or(0));
        let b2 = usize::from(chunk.get(2).copied().unwrap_or(0));
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(char::from(TABLE[(n >> 18) & 0x3F]));
        out.push(char::from(TABLE[(n >> 12) & 0x3F]));
        out.push(if chunk.len() > 1 {
            char::from(TABLE[(n >> 6) & 0x3F])
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            char::from(TABLE[n & 0x3F])
        } else {
            '='
        });
    }
    out
}

fn decrypt_preview_str(
    key: &PinnedKey,
    scope: &str,
    id: &str,
    pn: Option<Vec<u8>>,
    pc: Option<Vec<u8>>,
) -> String {
    if let (Some(n), Some(c)) = (pn, pc) {
        let aad = format!("panom-v1|clipboard_items|{id}|preview|{scope}");
        decrypt_field(key, &aad, &n, &c).map_or_else(
            |_| "(Şifre çözme hatası)".to_owned(),
            |b| String::from_utf8_lossy(&b).into_owned(),
        )
    } else {
        String::new()
    }
}

fn infer_clip_secret_kind(content_type: &str, sensitivity: &str, preview: &str) -> Option<String> {
    if content_type == "otp" || preview.ends_with(" (otp)") {
        return Some("otp".to_owned());
    }
    if preview.ends_with(" (tckn)") {
        return Some("tckn".to_owned());
    }
    if preview.starts_with("•••• •••• •••• ") && preview.len() >= 19 {
        return Some("card".to_owned());
    }
    if preview.contains("[ÖZEL ANAHTAR]") {
        return Some("private_key".to_owned());
    }
    if sensitivity != "normal" || content_type == "secret" {
        return Some("secret".to_owned());
    }
    None
}

fn decrypt_source_meta(
    key: &PinnedKey,
    scope: &str,
    id: &str,
    mn: Option<Vec<u8>>,
    mc: Option<Vec<u8>>,
) -> SourceMeta {
    if let (Some(n), Some(c)) = (mn, mc) {
        let aad = format!("panom-v1|clipboard_items|{id}|source_meta|{scope}");
        if let Ok(plain) = decrypt_field(key, &aad, &n, &c)
            && let Ok(meta) = serde_json::from_slice::<SourceMeta>(&plain)
        {
            return meta;
        }
    }
    SourceMeta::default()
}

fn decrypt_ocr_summary(
    key: &PinnedKey,
    scope: &str,
    id: &str,
    on: Option<Vec<u8>>,
    oc: Option<Vec<u8>>,
) -> (bool, Option<String>, bool, Vec<crate::ocr::OcrEntityChip>) {
    if let (Some(n), Some(c)) = (on, oc) {
        let aad = format!("panom-v1|clipboard_items|{id}|ocr|{scope}");
        if let Ok(plain) = decrypt_field(key, &aad, &n, &c)
            && let Ok(payload) = serde_json::from_slice::<crate::ocr::StoredOcrPayload>(&plain)
        {
            let has_text = !payload.encrypted_empty && !payload.text.trim().is_empty();
            return (has_text, payload.preview, payload.is_secret, payload.entities);
        }
    }
    (false, None, false, Vec::new())
}

type RawClipSummaryRow = (
    String,
    String,
    Option<Vec<u8>>,
    Option<Vec<u8>>,
    Option<Vec<u8>>,
    Option<Vec<u8>>,
    Option<String>,
    String,
    bool,
    i64,
    usize,
    usize,
    Option<i64>,
    Option<i64>,
    Option<String>,
    i64,
    i64,
    Option<i64>,
    Option<Vec<u8>>,
    Option<Vec<u8>>,
    bool,
    String,
);

fn map_raw_clip_summary_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<RawClipSummaryRow> {
    Ok((
        r.get::<_, String>(0)?,
        r.get::<_, String>(1)?,
        r.get::<_, Option<Vec<u8>>>(2)?,
        r.get::<_, Option<Vec<u8>>>(3)?,
        r.get::<_, Option<Vec<u8>>>(4)?,
        r.get::<_, Option<Vec<u8>>>(5)?,
        r.get::<_, Option<String>>(6)?,
        r.get::<_, String>(7)?,
        r.get::<_, i64>(8)? != 0,
        r.get::<_, i64>(9)?,
        usize::try_from(r.get::<_, i64>(10)?).unwrap_or(0),
        usize::try_from(r.get::<_, i64>(11)?).unwrap_or(0),
        r.get::<_, Option<i64>>(12)?,
        r.get::<_, Option<i64>>(13)?,
        r.get::<_, Option<String>>(14)?,
        r.get::<_, i64>(15)?,
        r.get::<_, i64>(16)?,
        r.get::<_, Option<i64>>(17)?,
        r.get::<_, Option<Vec<u8>>>(18)?,
        r.get::<_, Option<Vec<u8>>>(19)?,
        r.get::<_, i64>(20)? != 0,
        r.get::<_, String>(21)?,
    ))
}

fn build_locked_clip_summary(row: RawClipSummaryRow) -> DecryptedClipSummary {
    let (
        id,
        content_type,
        _pn,
        _pc,
        _mn,
        _mc,
        _source_app,
        sensitivity,
        is_pinned,
        use_count,
        byte_size,
        char_count,
        _img_w,
        _img_h,
        _thumb_path,
        created_at,
        last_used_at,
        expires_at,
        _on,
        _oc,
        _is_locked,
        _key_scope,
    ) = row;
    let is_content_truncated = !matches!(content_type.as_str(), "image" | "image_ocr");
    let secret_kind = infer_clip_secret_kind(&content_type, &sensitivity, "");
    DecryptedClipSummary {
        id,
        content_type,
        preview: "🔒 •••••••• (Kasa Kilitli)".to_owned(),
        char_count,
        byte_size,
        source_app: None,
        source_title: None,
        source_domain: None,
        sensitivity,
        is_pinned,
        use_count,
        created_at,
        last_used_at,
        image_width: None,
        image_height: None,
        has_thumbnail: false,
        expires_at,
        local_only: true,
        has_ocr_text: false,
        ocr_preview: None,
        ocr_is_secret: false,
        ocr_entities: Vec::new(),
        is_locked: true,
        needs_unlock: true,
        is_content_truncated,
        secret_kind,
        table_tsv: None,
        table_markdown: None,
    }
}

fn decrypt_raw_clip_summary(
    local_dek: &PinnedKey,
    vault_dek: Option<&PinnedKey>,
    row: RawClipSummaryRow,
) -> DecryptedClipSummary {
    if (row.20 || row.21 == "vault_dek") && vault_dek.is_none() {
        return build_locked_clip_summary(row);
    }
    let (
        id,
        content_type,
        pn,
        pc,
        mn,
        mc,
        source_app,
        sensitivity,
        is_pinned,
        use_count,
        byte_size,
        char_count,
        img_w,
        img_h,
        thumb_path,
        created_at,
        last_used_at,
        expires_at,
        on,
        oc,
        is_locked,
        key_scope,
    ) = row;
    let effective_locked = is_locked || key_scope == "vault_dek";

    let (active_key, active_scope) = if effective_locked {
        (vault_dek.unwrap_or(local_dek), "vault_dek")
    } else {
        (local_dek, "local_dek")
    };
    let preview = decrypt_preview_str(active_key, active_scope, &id, pn, pc);
    let meta = decrypt_source_meta(active_key, active_scope, &id, mn, mc);
    let (has_ocr_text, ocr_preview, ocr_is_secret, ocr_entities) =
        decrypt_ocr_summary(active_key, active_scope, &id, on, oc);
    let is_content_truncated = compute_is_content_truncated(
        &content_type,
        &preview,
        char_count,
        &sensitivity,
        effective_locked,
    );
    let secret_kind = meta
        .secret_kind
        .or_else(|| infer_clip_secret_kind(&content_type, &sensitivity, &preview));

    DecryptedClipSummary {
        id,
        content_type,
        preview,
        char_count,
        byte_size,
        source_app,
        source_title: meta.source_title,
        source_domain: meta.source_domain,
        sensitivity,
        is_pinned,
        use_count,
        created_at,
        last_used_at,
        image_width: img_w.and_then(|v| u32::try_from(v).ok()),
        image_height: img_h.and_then(|v| u32::try_from(v).ok()),
        has_thumbnail: thumb_path.is_some(),
        expires_at,
        local_only: meta.local_only,
        has_ocr_text,
        ocr_preview,
        ocr_is_secret,
        ocr_entities,
        is_locked: effective_locked,
        needs_unlock: false,
        is_content_truncated,
        secret_kind,
        table_tsv: meta.table_tsv,
        table_markdown: meta.table_markdown,
    }
}

#[allow(clippy::too_many_lines)]
pub(crate) fn load_clip_summaries_by_ids(
    conn: &Connection,
    local_dek: &PinnedKey,
    vault_dek: Option<&PinnedKey>,
    ids: &[&str],
    now_ms: i64,
) -> PanomResult<Vec<DecryptedClipSummary>> {
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let placeholders: Vec<String> = (0..ids.len()).map(|i| format!("?{}", i + 2)).collect();
    let sql = format!(
        "SELECT id, content_type, preview_nonce, preview_ciphertext,
                source_meta_nonce, source_meta_ciphertext,
                source_app, sensitivity, is_pinned, use_count, byte_size, char_count,
                image_width, image_height, thumb_path, created_at, last_used_at, expires_at,
                ocr_nonce, ocr_ciphertext, is_locked, key_scope
         FROM clipboard_items
         WHERE deleted_at IS NULL
           AND (expires_at IS NULL OR expires_at > ?1)
           AND id IN ({})",
        placeholders.join(",")
    );

    let mut stmt = conn
        .prepare(&sql)
        .map_err(|e| PanomError::Database(format!("Toplu öğe sorgu hatası: {e}")))?;
    let mut sql_params: Vec<&dyn rusqlite::ToSql> = Vec::with_capacity(ids.len() + 1);
    sql_params.push(&now_ms);
    for id in ids {
        sql_params.push(id);
    }

    let rows = stmt
        .query_map(rusqlite::params_from_iter(sql_params), map_raw_clip_summary_row)
        .map_err(|e| PanomError::Database(format!("Toplu okuma hatası: {e}")))?;

    let mut by_id: HashMap<String, DecryptedClipSummary> = HashMap::with_capacity(ids.len());
    for row in rows {
        let raw = row.map_err(|e| PanomError::Database(format!("Satır okuma hatası: {e}")))?;
        let summary = decrypt_raw_clip_summary(local_dek, vault_dek, raw);
        by_id.insert(summary.id.clone(), summary);
    }

    // Preserve hit ranking order returned by RamSearchIndex.
    let mut ordered = Vec::with_capacity(by_id.len());
    for id in ids {
        if let Some(item) = by_id.remove(*id) {
            ordered.push(item);
        }
    }
    Ok(ordered)
}

#[cfg(test)]
mod clip_edit_tests {
    use super::SaveClipInput;
    use crate::paths::AppPaths;
    use crate::storage::StorageEngine;

    #[test]
    fn update_clipboard_item_text_updates_cipher_preview_and_search() {
        let dir = std::env::temp_dir().join(format!("panom_clip_edit_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let paths = AppPaths::from_root(dir.clone(), true).expect("portable paths");
        let engine = StorageEngine::open(&paths).expect("open");

        let saved = engine
            .save_clipboard_item(&SaveClipInput {
                content_type: "text".to_owned(),
                content: "Eski Pano Metni".to_owned(),
                source_app: Some("notepad.exe".to_owned()),
                source_title: None,
                source_domain: None,
                sensitivity: "normal".to_owned(),
                is_pinned: false,
                expires_in_secs: None,
                local_only: false,
                custom_preview: None,
            })
            .expect("save clip");

        let updated = engine
            .update_clipboard_item_text(&saved.id, "Yeni Duzenlenmis Pano Metni")
            .expect("update clip text");
        assert_eq!(updated.id, saved.id);
        assert_eq!(updated.preview, "Yeni Duzenlenmis Pano Metni");
        assert_eq!(updated.char_count, "Yeni Duzenlenmis Pano Metni".chars().count());

        let loaded = engine
            .get_clipboard_item_content(&saved.id)
            .expect("read updated bytes");
        assert_eq!(
            String::from_utf8(loaded.to_vec()).expect("utf8"),
            "Yeni Duzenlenmis Pano Metni"
        );

        let hits = engine
            .search_clipboard_items("Duzenlenmis", 10)
            .expect("search updated clip");
        assert!(hits.iter().any(|h| h.id == saved.id));

        assert!(engine.update_clipboard_item_text(&saved.id, "").is_err());

        drop(engine);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
