use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use zeroize::{Zeroize, Zeroizing};

use super::StorageEngine;
use super::crypto::{PinnedKey, decrypt_field, encrypt_field};
use super::now_epoch_ms;
use crate::error::{PanomError, PanomResult};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SyncTransportKind {
    #[default]
    LanPortal,
    LanMesh,
    CloudflareWs,
}

impl SyncTransportKind {
    #[must_use]
    pub const fn as_db(self) -> &'static str {
        match self {
            Self::LanPortal => "lanPortal",
            Self::LanMesh => "lanMesh",
            Self::CloudflareWs => "cloudflareWs",
        }
    }

    #[must_use]
    pub fn from_db(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "lanmesh" | "lan_mesh" => Self::LanMesh,
            "cloudflarews" | "cloudflare_ws" | "cloudflare" => Self::CloudflareWs,
            _ => Self::LanPortal,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PeerSecretMaterial {
    pub room_key_b64url: Option<String>,
    pub pin: Option<String>,
    pub session_token: Option<String>,
}

impl Drop for PeerSecretMaterial {
    fn drop(&mut self) {
        if let Some(ref mut v) = self.room_key_b64url {
            v.zeroize();
        }
        if let Some(ref mut v) = self.pin {
            v.zeroize();
        }
        if let Some(ref mut v) = self.session_token {
            v.zeroize();
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncPeerRecord {
    pub id: String,
    pub name: String,
    pub transport_kind: SyncTransportKind,
    pub endpoint_url: String,
    pub fallback_url: Option<String>,
    pub room_id: Option<String>,
    pub key_scope: String,
    pub auto_connect: bool,
    pub has_secret: bool,
    pub needs_unlock: bool,
    pub last_seen_at: Option<i64>,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpsertSyncPeerInput {
    pub id: Option<String>,
    pub name: String,
    pub transport_kind: SyncTransportKind,
    pub endpoint_url: String,
    pub fallback_url: Option<String>,
    pub room_id: Option<String>,
    pub protect_with_vault: bool,
    pub auto_connect: bool,
    pub room_key_b64url: Option<String>,
    pub pin: Option<String>,
    pub session_token: Option<String>,
}

#[derive(Debug, Clone)]
pub struct SyncOplogItem {
    pub id: String,
    pub peer_id: Option<String>,
    pub entity_type: String,
    pub entity_id: String,
    pub op_kind: String,
    pub hlc_ts: String,
    pub payload_json: Zeroizing<String>,
    pub synced: bool,
    pub created_at: i64,
}

fn peer_aad(id: &str, scope: &str) -> String {
    format!("sync_peer:{id}:{scope}")
}

fn oplog_aad(id: &str, scope: &str) -> String {
    format!("sync_op:{id}:{scope}")
}

fn key_for_scope<'a>(
    scope: &str,
    local_dek: &'a PinnedKey,
    vault_dek: Option<&'a PinnedKey>,
) -> Option<&'a PinnedKey> {
    if scope == "vault_dek" {
        vault_dek
    } else {
        Some(local_dek)
    }
}

fn parse_optional_secret(
    nonce: Option<&[u8]>,
    cipher: Option<&[u8]>,
    aad: &str,
    key: Option<&PinnedKey>,
) -> (Option<PeerSecretMaterial>, bool) {
    match (nonce, cipher) {
        (Some(n), Some(c)) if !c.is_empty() => {
            let Some(k) = key else {
                return (None, true);
            };
            let Ok(raw) = decrypt_field(k, aad, n, c) else {
                return (None, true);
            };
            let json_str = Zeroizing::new(String::from_utf8_lossy(&raw).into_owned());
            let parsed = serde_json::from_str::<PeerSecretMaterial>(&json_str).ok();
            (parsed, false)
        }
        _ => (None, false),
    }
}

impl StorageEngine {
    #[allow(clippy::too_many_lines)]
    pub fn upsert_sync_peer(&self, input: &UpsertSyncPeerInput) -> PanomResult<String> {
        let endpoint = input.endpoint_url.trim();
        if endpoint.is_empty() {
            return Err(PanomError::Config("Bağlantı adresi boş olamaz".to_owned()));
        }
        if endpoint.len() > 2048 {
            return Err(PanomError::Config("Bağlantı adresi çok uzun".to_owned()));
        }
        let name = if input.name.trim().is_empty() {
            "Android Panom".to_owned()
        } else {
            input.name.trim().chars().take(64).collect()
        };
        let fallback = input
            .fallback_url
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty() && s.len() <= 2048)
            .map(ToOwned::to_owned);
        let room_id = input
            .room_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty() && s.len() <= 128)
            .map(ToOwned::to_owned);

        let id = input
            .id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map_or_else(|| uuid::Uuid::now_v7().to_string(), ToOwned::to_owned);

        let guard = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);

        let vault_configured = guard
            .conn
            .query_row(
                "SELECT 1 FROM settings WHERE key = ?1",
                params![super::SETTINGS_KEY_VAULT_META],
                |_| Ok(true),
            )
            .optional()
            .map_err(|e| PanomError::Database(e.to_string()))?
            .unwrap_or(false);

        let target_scope = if input.protect_with_vault && vault_configured {
            if guard.vault_dek.is_none() {
                return Err(PanomError::VaultLocked);
            }
            "vault_dek"
        } else {
            "local_dek"
        };

        let existing_secret = if input.room_key_b64url.is_none()
            && input.pin.is_none()
            && input.session_token.is_none()
        {
            guard
                .conn
                .query_row(
                    "SELECT key_scope, secret_nonce, secret_ciphertext FROM sync_peers WHERE id = ?1",
                    params![&id],
                    |row| {
                        Ok((
                            row.get::<_, String>(0)?,
                            row.get::<_, Option<Vec<u8>>>(1)?,
                            row.get::<_, Option<Vec<u8>>>(2)?,
                        ))
                    },
                )
                .optional()
                .map_err(|e| PanomError::Database(e.to_string()))?
                .and_then(|(old_scope, n, c)| {
                    let k = key_for_scope(&old_scope, &guard.local_dek, guard.vault_dek.as_ref());
                    let (mat, needs) =
                        parse_optional_secret(n.as_deref(), c.as_deref(), &peer_aad(&id, &old_scope), k);
                    if needs { None } else { mat }
                })
        } else {
            Some(PeerSecretMaterial {
                room_key_b64url: input.room_key_b64url.clone(),
                pin: input.pin.clone(),
                session_token: input.session_token.clone(),
            })
        };

        let enc_key = key_for_scope(target_scope, &guard.local_dek, guard.vault_dek.as_ref())
            .ok_or(PanomError::VaultLocked)?;

        let (sec_nonce, sec_cipher) = if let Some(mat) = existing_secret
            && (mat.room_key_b64url.is_some() || mat.pin.is_some() || mat.session_token.is_some())
        {
            let raw_json = Zeroizing::new(
                serde_json::to_vec(&mat)
                    .map_err(|e| PanomError::Database(format!("Sır serileştirme hatası: {e}")))?,
            );
            let (n, c) = encrypt_field(enc_key, &peer_aad(&id, target_scope), &raw_json)?;
            (Some(n), Some(c))
        } else {
            (None, None)
        };

        let now = now_epoch_ms();
        guard
            .conn
            .execute(
                "INSERT INTO sync_peers (
                    id, name, transport_kind, endpoint_url, fallback_url, room_id,
                    key_scope, secret_nonce, secret_ciphertext, auto_connect,
                    last_seen_at, created_at, updated_at
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, NULL, ?11, ?11)
                 ON CONFLICT(id) DO UPDATE SET
                    name = excluded.name,
                    transport_kind = excluded.transport_kind,
                    endpoint_url = excluded.endpoint_url,
                    fallback_url = excluded.fallback_url,
                    room_id = excluded.room_id,
                    key_scope = excluded.key_scope,
                    secret_nonce = excluded.secret_nonce,
                    secret_ciphertext = excluded.secret_ciphertext,
                    auto_connect = excluded.auto_connect,
                    updated_at = excluded.updated_at",
                params![
                    id,
                    name,
                    input.transport_kind.as_db(),
                    endpoint,
                    fallback,
                    room_id,
                    target_scope,
                    sec_nonce,
                    sec_cipher,
                    i64::from(input.auto_connect),
                    now
                ],
            )
            .map_err(|e| PanomError::Database(format!("sync_peers kayıt hatası: {e}")))?;

        Ok(id)
    }

    pub fn list_sync_peers(&self) -> PanomResult<Vec<SyncPeerRecord>> {
        let guard = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let vault_unlocked = guard.vault_dek.is_some();

        let mut stmt = guard
            .conn
            .prepare(
                "SELECT id, name, transport_kind, endpoint_url, fallback_url, room_id,
                        key_scope, secret_ciphertext IS NOT NULL, auto_connect,
                        last_seen_at, updated_at
                 FROM sync_peers
                 ORDER BY updated_at DESC",
            )
            .map_err(|e| PanomError::Database(e.to_string()))?;

        let rows = stmt
            .query_map([], |row| {
                let key_scope: String = row.get(6)?;
                let has_secret: bool = row.get::<_, i64>(7)? != 0;
                let needs_unlock = has_secret && key_scope == "vault_dek" && !vault_unlocked;
                Ok(SyncPeerRecord {
                    id: row.get(0)?,
                    name: row.get(1)?,
                    transport_kind: SyncTransportKind::from_db(&row.get::<_, String>(2)?),
                    endpoint_url: row.get(3)?,
                    fallback_url: row.get(4)?,
                    room_id: row.get(5)?,
                    key_scope,
                    auto_connect: row.get::<_, i64>(8)? != 0,
                    has_secret,
                    needs_unlock,
                    last_seen_at: row.get(9)?,
                    updated_at: row.get(10)?,
                })
            })
            .map_err(|e| PanomError::Database(e.to_string()))?;

        let mut out = Vec::new();
        for r in rows {
            out.push(r.map_err(|e| PanomError::Database(e.to_string()))?);
        }
        Ok(out)
    }

    pub fn load_peer_secrets(&self, peer_id: &str) -> PanomResult<Option<PeerSecretMaterial>> {
        let guard = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let row = guard
            .conn
            .query_row(
                "SELECT key_scope, secret_nonce, secret_ciphertext FROM sync_peers WHERE id = ?1",
                params![peer_id],
                |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, Option<Vec<u8>>>(1)?,
                        r.get::<_, Option<Vec<u8>>>(2)?,
                    ))
                },
            )
            .optional()
            .map_err(|e| PanomError::Database(e.to_string()))?;

        let Some((scope, nonce, cipher)) = row else {
            return Ok(None);
        };
        let key = key_for_scope(&scope, &guard.local_dek, guard.vault_dek.as_ref());
        let (mat, needs_unlock) =
            parse_optional_secret(nonce.as_deref(), cipher.as_deref(), &peer_aad(peer_id, &scope), key);
        if needs_unlock {
            return Err(PanomError::VaultLocked);
        }
        Ok(mat)
    }

    pub fn update_peer_last_seen(
        &self,
        peer_id: &str,
        session_token: Option<&str>,
    ) -> PanomResult<()> {
        let guard = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let now = now_epoch_ms();
        if let Some(tok) = session_token
            && let Some((scope, nonce, cipher)) = guard
                .conn
                .query_row(
                    "SELECT key_scope, secret_nonce, secret_ciphertext FROM sync_peers WHERE id = ?1",
                    params![peer_id],
                    |r| {
                        Ok((
                            r.get::<_, String>(0)?,
                            r.get::<_, Option<Vec<u8>>>(1)?,
                            r.get::<_, Option<Vec<u8>>>(2)?,
                        ))
                    },
                )
                .optional()
                .map_err(|e| PanomError::Database(e.to_string()))?
            && let Some(key) = key_for_scope(&scope, &guard.local_dek, guard.vault_dek.as_ref())
        {
            let (mat_opt, needs) = parse_optional_secret(
                nonce.as_deref(),
                cipher.as_deref(),
                &peer_aad(peer_id, &scope),
                Some(key),
            );
            if !needs {
                let mut mat = mat_opt.unwrap_or_default();
                mat.session_token = Some(tok.to_owned());
                let raw = Zeroizing::new(serde_json::to_vec(&mat).unwrap_or_default());
                if let Ok((n, c)) = encrypt_field(key, &peer_aad(peer_id, &scope), &raw) {
                    let _ = guard.conn.execute(
                        "UPDATE sync_peers SET secret_nonce = ?2, secret_ciphertext = ?3, last_seen_at = ?4, updated_at = ?4 WHERE id = ?1",
                        params![peer_id, n, c, now],
                    );
                    return Ok(());
                }
            }
        }
        guard
            .conn
            .execute(
                "UPDATE sync_peers SET last_seen_at = ?2, updated_at = ?2 WHERE id = ?1",
                params![peer_id, now],
            )
            .map_err(|e| PanomError::Database(e.to_string()))?;
        Ok(())
    }

    pub fn delete_sync_peer(&self, peer_id: &str) -> PanomResult<()> {
        let guard = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard
            .conn
            .execute("DELETE FROM sync_oplog WHERE peer_id = ?1", params![peer_id])
            .map_err(|e| PanomError::Database(e.to_string()))?;
        guard
            .conn
            .execute("DELETE FROM sync_peers WHERE id = ?1", params![peer_id])
            .map_err(|e| PanomError::Database(e.to_string()))?;
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    pub fn enqueue_sync_oplog(
        &self,
        peer_id: Option<&str>,
        entity_type: &str,
        entity_id: &str,
        op_kind: &str,
        hlc_ts: &str,
        payload_json: &str,
        protect_with_vault: bool,
    ) -> PanomResult<String> {
        let guard = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let vault_configured = guard
            .conn
            .query_row(
                "SELECT 1 FROM settings WHERE key = ?1",
                params![super::SETTINGS_KEY_VAULT_META],
                |_| Ok(true),
            )
            .optional()
            .map_err(|e| PanomError::Database(e.to_string()))?
            .unwrap_or(false);
        let scope = if protect_with_vault && vault_configured {
            if guard.vault_dek.is_none() {
                return Err(PanomError::VaultLocked);
            }
            "vault_dek"
        } else {
            "local_dek"
        };
        let key = key_for_scope(scope, &guard.local_dek, guard.vault_dek.as_ref())
            .ok_or(PanomError::VaultLocked)?;
        let id = uuid::Uuid::now_v7().to_string();
        let (n, c) = encrypt_field(key, &oplog_aad(&id, scope), payload_json.as_bytes())?;
        let now = now_epoch_ms();
        guard
            .conn
            .execute(
                "INSERT INTO sync_oplog (
                    id, peer_id, entity_type, entity_id, op_kind, hlc_ts,
                    key_scope, payload_nonce, payload_ciphertext, synced, created_at
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, 0, ?10)",
                params![
                    id,
                    peer_id,
                    entity_type,
                    entity_id,
                    op_kind,
                    hlc_ts,
                    scope,
                    n,
                    c,
                    now
                ],
            )
            .map_err(|e| PanomError::Database(format!("sync_oplog ekleme hatası: {e}")))?;
        Ok(id)
    }

    pub fn list_pending_sync_oplog(&self, limit: usize) -> PanomResult<Vec<SyncOplogItem>> {
        let guard = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let lim = i64::try_from(limit.clamp(1, 500)).unwrap_or(100);
        let mut stmt = guard
            .conn
            .prepare(
                "SELECT id, peer_id, entity_type, entity_id, op_kind, hlc_ts,
                        key_scope, payload_nonce, payload_ciphertext, synced, created_at
                 FROM sync_oplog
                 WHERE synced = 0
                 ORDER BY hlc_ts ASC
                 LIMIT ?1",
            )
            .map_err(|e| PanomError::Database(e.to_string()))?;

        let rows = stmt
            .query_map(params![lim], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, Option<String>>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, String>(4)?,
                    row.get::<_, String>(5)?,
                    row.get::<_, String>(6)?,
                    row.get::<_, Vec<u8>>(7)?,
                    row.get::<_, Vec<u8>>(8)?,
                    row.get::<_, i64>(9)? != 0,
                    row.get::<_, i64>(10)?,
                ))
            })
            .map_err(|e| PanomError::Database(e.to_string()))?;

        let mut out = Vec::new();
        for r in rows {
            let (id, peer_id, entity_type, entity_id, op_kind, hlc_ts, scope, nonce, cipher, synced, created_at) =
                r.map_err(|e| PanomError::Database(e.to_string()))?;
            let Some(key) = key_for_scope(&scope, &guard.local_dek, guard.vault_dek.as_ref()) else {
                continue;
            };
            let Ok(raw) = decrypt_field(key, &oplog_aad(&id, &scope), &nonce, &cipher) else {
                continue;
            };
            out.push(SyncOplogItem {
                id,
                peer_id,
                entity_type,
                entity_id,
                op_kind,
                hlc_ts,
                payload_json: Zeroizing::new(String::from_utf8_lossy(&raw).into_owned()),
                synced,
                created_at,
            });
        }
        Ok(out)
    }

    pub fn mark_sync_oplog_synced(&self, ids: &[String]) -> PanomResult<usize> {
        if ids.is_empty() {
            return Ok(0);
        }
        let mut guard = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let tx = guard
            .conn
            .transaction()
            .map_err(|e| PanomError::Database(e.to_string()))?;
        let mut count = 0_usize;
        for id in ids {
            count += tx
                .execute("UPDATE sync_oplog SET synced = 1 WHERE id = ?1", params![id])
                .map_err(|e| PanomError::Database(e.to_string()))?;
        }
        tx.commit().map_err(|e| PanomError::Database(e.to_string()))?;
        Ok(count)
    }

    pub fn pending_sync_oplog_count(&self) -> PanomResult<usize> {
        let guard = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let cnt: i64 = guard
            .conn
            .query_row("SELECT COUNT(*) FROM sync_oplog WHERE synced = 0", [], |r| {
                r.get(0)
            })
            .map_err(|e| PanomError::Database(e.to_string()))?;
        Ok(usize::try_from(cnt.max(0)).unwrap_or(0))
    }

    pub fn set_note_block_sync_hlc(&self, block_id: &str, hlc_ts: &str) -> PanomResult<()> {
        let guard = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard
            .conn
            .execute(
                "UPDATE note_blocks SET sync_hlc = ?2 WHERE id = ?1",
                params![block_id, hlc_ts],
            )
            .map_err(|e| PanomError::Database(e.to_string()))?;
        Ok(())
    }

    pub fn get_note_block_sync_hlc(&self, block_id: &str) -> PanomResult<Option<String>> {
        let guard = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard
            .conn
            .query_row(
                "SELECT sync_hlc FROM note_blocks WHERE id = ?1",
                params![block_id],
                |r| r.get(0),
            )
            .optional()
            .map_err(|e| PanomError::Database(e.to_string()))
            .map(Option::flatten)
    }

    /// Reads `(content_plain, sync_hlc, is_locked)` for HLC conflict resolution.
    pub fn read_note_block_for_sync(
        &self,
        block_id: &str,
    ) -> PanomResult<Option<(String, Option<String>, bool)>> {
        type SyncBlockRow = (String, Vec<u8>, Vec<u8>, Option<String>, bool);
        let guard = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let row: Option<SyncBlockRow> = guard
            .conn
            .query_row(
                "SELECT key_scope, nonce, ciphertext, sync_hlc, is_locked
                 FROM note_blocks WHERE id = ?1 AND deleted_at IS NULL",
                params![block_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get::<_, i64>(4)? != 0)),
            )
            .optional()
            .map_err(|e| PanomError::Database(e.to_string()))?;
        let Some((scope, cn, cc, hlc, is_locked)) = row else {
            return Ok(None);
        };
        let key = if scope == "vault_dek" {
            guard.vault_dek.clone().ok_or(PanomError::VaultLocked)?
        } else {
            guard.local_dek.clone()
        };
        let plain = decrypt_field(
            &key,
            &format!("panom-v1|note_blocks|{block_id}|content|{scope}"),
            &cn,
            &cc,
        )?;
        Ok(Some((
            String::from_utf8_lossy(&plain).into_owned(),
            hlc,
            is_locked,
        )))
    }

    /// Applies an accepted remote HLC note block update and preserves any differing local edit as `[Çakışma Yedeği]`.
    pub fn apply_remote_note_block_update(
        &self,
        block_id: &str,
        new_content: &str,
        next_hlc: &str,
        conflict_backup: Option<&str>,
    ) -> PanomResult<bool> {
        let mut guard = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let row: Option<(String, String, bool)> = guard
            .conn
            .query_row(
                "SELECT note_id, key_scope, is_locked FROM note_blocks WHERE id = ?1 AND deleted_at IS NULL",
                params![block_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get::<_, i64>(2)? != 0)),
            )
            .optional()
            .map_err(|e| PanomError::Database(e.to_string()))?;
        let Some((note_id, scope, is_locked)) = row else {
            return Ok(false);
        };
        if is_locked && guard.vault_dek.is_none() {
            return Err(PanomError::VaultLocked);
        }
        let key = if scope == "vault_dek" {
            guard.vault_dek.clone().ok_or(PanomError::VaultLocked)?
        } else {
            guard.local_dek.clone()
        };
        let (cn, cc) = encrypt_field(
            &key,
            &format!("panom-v1|note_blocks|{block_id}|content|{scope}"),
            new_content.as_bytes(),
        )?;
        let now = now_epoch_ms();
        let tx = guard
            .conn
            .transaction()
            .map_err(|e| PanomError::Database(e.to_string()))?;
        tx.execute(
            "UPDATE note_blocks SET nonce = ?2, ciphertext = ?3, sync_hlc = ?4, updated_at = ?5 WHERE id = ?1",
            params![block_id, cn, cc, next_hlc, now],
        )
        .map_err(|e| PanomError::Database(e.to_string()))?;
        if let Some(backup_text) = conflict_backup.map(str::trim).filter(|s| !s.is_empty()) {
            let backup_id = uuid::Uuid::now_v7().to_string();
            let max_ord: i64 = tx
                .query_row(
                    "SELECT COALESCE(MAX(block_order), -1) FROM note_blocks WHERE note_id = ?1 AND deleted_at IS NULL",
                    params![note_id],
                    |r| r.get(0),
                )
                .unwrap_or(-1);
            let (bn, bc) = encrypt_field(
                &key,
                &format!("panom-v1|note_blocks|{backup_id}|content|{scope}"),
                backup_text.as_bytes(),
            )?;
            let (ln, lc) = encrypt_field(
                &key,
                &format!("panom-v1|note_blocks|{backup_id}|label|{scope}"),
                "Çakışma Yedeği".as_bytes(),
            )?;
            tx.execute(
                "INSERT INTO note_blocks (id, note_id, block_order, block_type, is_locked, key_scope, label_nonce, label_ciphertext, nonce, ciphertext, sync_hlc, updated_at)
                 VALUES (?1, ?2, ?3, 'text', ?4, ?5, ?6, ?7, ?8, ?9, NULL, ?10)",
                params![
                    backup_id,
                    note_id,
                    max_ord + 1,
                    i64::from(is_locked),
                    scope,
                    ln,
                    lc,
                    bn,
                    bc,
                    now
                ],
            )
            .map_err(|e| PanomError::Database(e.to_string()))?;
        }
        tx.commit()
            .map_err(|e| PanomError::Database(e.to_string()))?;
        Ok(true)
    }

    /// Idempotently creates or updates a mirrored Android note (`android-note-<id>`) when unlocked.
    pub fn upsert_remote_android_note(
        &self,
        remote_note_id: i64,
        title: &str,
        body: &str,
        is_vault: bool,
        next_hlc: &str,
    ) -> PanomResult<()> {
        let note_id = format!("android-note-{remote_note_id}");
        let block_id = format!("android-blk-{remote_note_id}");
        let clean_title = if title.trim().is_empty() {
            "Android Notu"
        } else {
            title.trim()
        };
        if let Some((_cur, _hlc, _locked)) = self.read_note_block_for_sync(&block_id)? {
            let _ = self.apply_remote_note_block_update(&block_id, body, next_hlc, None)?;
            return Ok(());
        }
        let mut guard = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if is_vault && guard.vault_dek.is_none() {
            return Err(PanomError::VaultLocked);
        }
        let (key, scope) = if is_vault {
            (
                guard.vault_dek.clone().ok_or(PanomError::VaultLocked)?,
                "vault_dek",
            )
        } else {
            (guard.local_dek.clone(), "local_dek")
        };
        let (tn, tc) = encrypt_field(
            &key,
            &format!("panom-v1|notes|{note_id}|title|{scope}"),
            clean_title.as_bytes(),
        )?;
        let (mn, mc) = encrypt_field(
            &key,
            &format!("panom-v1|notes|{note_id}|meta|{scope}"),
            br#"{"category":"Android","tags":["android-sync"]}"#,
        )?;
        let (cn, cc) = encrypt_field(
            &key,
            &format!("panom-v1|note_blocks|{block_id}|content|{scope}"),
            body.as_bytes(),
        )?;
        let now = now_epoch_ms();
        let lock_scope = if is_vault { "note" } else { "none" };
        let tx = guard
            .conn
            .transaction()
            .map_err(|e| PanomError::Database(e.to_string()))?;
        tx.execute(
            "INSERT OR IGNORE INTO notes (id, title_nonce, title_ciphertext, meta_nonce, meta_ciphertext, lock_scope, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?7)",
            params![note_id, tn, tc, mn, mc, lock_scope, now],
        )
        .map_err(|e| PanomError::Database(e.to_string()))?;
        tx.execute(
            "INSERT OR IGNORE INTO note_blocks (id, note_id, block_order, block_type, is_locked, key_scope, nonce, ciphertext, sync_hlc, updated_at)
             VALUES (?1, ?2, 0, 'text', ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                block_id,
                note_id,
                i64::from(is_vault),
                scope,
                cn,
                cc,
                next_hlc,
                now
            ],
        )
        .map_err(|e| PanomError::Database(e.to_string()))?;
        tx.commit()
            .map_err(|e| PanomError::Database(e.to_string()))?;
        Ok(())
    }
}
