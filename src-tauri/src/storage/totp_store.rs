use std::collections::HashSet;
use std::time::Instant;

use rusqlite::{OptionalExtension, params};
use serde::Serialize;
use zeroize::Zeroizing;

use super::StorageEngine;
use super::StorageInner;
use super::crypto::{PinnedKey, decrypt_field, encrypt_field};
use super::now_epoch_ms;
use super::search::{SearchDocKind, SearchDocScope};
use super::vault::has_vault_configured;
use crate::error::{PanomError, PanomResult};
use crate::totp::{ParsedTotpAccount, TotpAlgorithm, TotpConfig, decode_base32, generate_totp};

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TotpLiveRecord {
    pub id: String,
    pub issuer: String,
    pub account_name: String,
    pub algorithm: TotpAlgorithm,
    pub digits: u8,
    pub period: u32,
    pub code: String,
    pub next_code: String,
    pub remaining_secs: u32,
    pub use_count: i64,
    pub is_locked: bool,
}

#[derive(Debug, Clone)]
pub struct TotpRankCandidate {
    pub id: String,
    pub issuer: String,
    pub account_name: String,
    pub code: String,
    pub next_code: String,
    pub remaining_secs: u32,
    pub period: u32,
    pub use_count: i64,
}

fn select_totp_write_key<'a>(
    conn: &rusqlite::Connection,
    local_dek: &'a PinnedKey,
    vault_dek: Option<&'a PinnedKey>,
) -> PanomResult<(&'a PinnedKey, &'static str)> {
    if has_vault_configured(conn) {
        let vk = vault_dek.ok_or(PanomError::VaultLocked)?;
        Ok((vk, "vault_dek"))
    } else {
        Ok((local_dek, "local_dek"))
    }
}

impl StorageEngine {
    #[allow(clippy::too_many_lines)]
    pub fn import_totp_accounts(&self, accounts: &[ParsedTotpAccount]) -> PanomResult<Vec<String>> {
        if accounts.is_empty() {
            return Err(PanomError::Config("Eklenecek TOTP hesabı bulunamadı".to_owned()));
        }
        let mut guard = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let (key_ref, scope_str) =
            select_totp_write_key(&guard.conn, &guard.local_dek, guard.vault_dek.as_ref())?;
        let key = key_ref.clone();
        let search_scope = if scope_str == "vault_dek" {
            SearchDocScope::Vault
        } else {
            SearchDocScope::Public
        };

        // Load existing TOTP tuples to skip duplicates deterministically inside one transaction
        let mut existing_keys: HashSet<(String, String, Vec<u8>)> = HashSet::new();
        {
            let mut stmt = guard
                .conn
                .prepare(
                    "SELECT id, issuer_nonce, issuer_ciphertext, account_nonce, account_ciphertext,
                            nonce, secret_ciphertext, key_scope
                     FROM totp_entries WHERE deleted_at IS NULL",
                )
                .map_err(|e| PanomError::Database(format!("2FA mükerrer kontrol hatası: {e}")))?;
            let mut rows = stmt
                .query([])
                .map_err(|e| PanomError::Database(format!("2FA mükerrer sorgu hatası: {e}")))?;
            while let Some(r) = rows
                .next()
                .map_err(|e| PanomError::Database(format!("2FA mükerrer satır hatası: {e}")))?
            {
                let tid: String = r.get(0).unwrap_or_default();
                let inonce: Vec<u8> = r.get(1).unwrap_or_default();
                let ict: Vec<u8> = r.get(2).unwrap_or_default();
                let anonce: Vec<u8> = r.get(3).unwrap_or_default();
                let act: Vec<u8> = r.get(4).unwrap_or_default();
                let snonce: Vec<u8> = r.get(5).unwrap_or_default();
                let sct: Vec<u8> = r.get(6).unwrap_or_default();
                let row_scope: String = r.get(7).unwrap_or_default();
                let dec_key = if row_scope == "local_dek" {
                    Some(&guard.local_dek)
                } else {
                    guard.vault_dek.as_ref()
                };
                if let Some(dk) = dec_key
                    && let Ok(sec) = decrypt_field(
                        dk,
                        &format!("panom-v1|totp|{tid}|secret|{row_scope}"),
                        &snonce,
                        &sct,
                    )
                {
                    let iss = decrypt_field(
                        dk,
                        &format!("panom-v1|totp|{tid}|issuer|{row_scope}"),
                        &inonce,
                        &ict,
                    )
                    .map_or_else(
                        |_| String::new(),
                        |b| String::from_utf8_lossy(&b).trim().to_ascii_lowercase(),
                    );
                    let acc_name = decrypt_field(
                        dk,
                        &format!("panom-v1|totp|{tid}|account|{row_scope}"),
                        &anonce,
                        &act,
                    )
                    .map_or_else(
                        |_| String::new(),
                        |b| String::from_utf8_lossy(&b).trim().to_ascii_lowercase(),
                    );
                    existing_keys.insert((iss, acc_name, sec.to_vec()));
                }
            }
        }

        let now = now_epoch_ms();
        let mut created_ids = Vec::with_capacity(accounts.len());
        let mut pending_search: Vec<(String, String)> = Vec::new();
        {
            let tx = guard
                .conn
                .transaction()
                .map_err(|e| PanomError::Database(format!("2FA transaction hatası: {e}")))?;

            for acc in accounts {
                let secret_bytes = decode_base32(&acc.secret_base32)?;
                let issuer_clean = if acc.issuer.trim().is_empty() {
                    "2FA Hesap"
                } else {
                    acc.issuer.trim()
                };
                let account_clean = if acc.account_name.trim().is_empty() {
                    issuer_clean
                } else {
                    acc.account_name.trim()
                };
                let dup_tuple = (
                    issuer_clean.to_ascii_lowercase(),
                    account_clean.to_ascii_lowercase(),
                    secret_bytes.to_vec(),
                );
                if !existing_keys.insert(dup_tuple) {
                    continue;
                }

                let id = uuid::Uuid::now_v7().to_string();
                let (inonce, ict) = encrypt_field(
                    &key,
                    &format!("panom-v1|totp|{id}|issuer|{scope_str}"),
                    issuer_clean.as_bytes(),
                )?;
                let (anonce, act) = encrypt_field(
                    &key,
                    &format!("panom-v1|totp|{id}|account|{scope_str}"),
                    account_clean.as_bytes(),
                )?;
                let (snonce, sct) = encrypt_field(
                    &key,
                    &format!("panom-v1|totp|{id}|secret|{scope_str}"),
                    &secret_bytes,
                )?;

                tx.execute(
                    "INSERT INTO totp_entries (
                        id, algorithm, digits, period,
                        issuer_nonce, issuer_ciphertext,
                        account_nonce, account_ciphertext,
                        nonce, secret_ciphertext,
                        key_scope, use_count, created_at, updated_at
                     ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, 0, ?12, ?12)",
                    params![
                        id,
                        acc.algorithm.as_str(),
                        i64::from(acc.digits),
                        i64::from(acc.period),
                        inonce,
                        ict,
                        anonce,
                        act,
                        snonce,
                        sct,
                        scope_str,
                        now,
                    ],
                )
                .map_err(|e| PanomError::Database(format!("2FA kayıt hatası: {e}")))?;

                pending_search.push((id.clone(), format!("2fa totp {issuer_clean} {account_clean}")));
                created_ids.push(id);
            }

            if created_ids.is_empty() {
                return Err(PanomError::Config(
                    "Bu 2FA hesabı zaten kayıtlı (mükerrer içe aktarma atlandı)".to_owned(),
                ));
            }
            tx.commit()
                .map_err(|e| PanomError::Database(format!("2FA commit hatası: {e}")))?;
        }

        for (id, idx_text) in pending_search {
            guard
                .search
                .upsert(&id, search_scope, SearchDocKind::Totp, &idx_text);
        }

        if scope_str == "vault_dek" {
            guard.vault_last_activity = Some(Instant::now());
        }
        drop(guard);
        self.bump_mutation_gen();
        Ok(created_ids)
    }

    #[allow(clippy::type_complexity, clippy::too_many_lines)]
    pub fn list_totp_live(&self, cfg: &TotpConfig, unix_secs: i64) -> PanomResult<Vec<TotpLiveRecord>> {
        let guard = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let vault_configured = has_vault_configured(&guard.conn);
        let rows: Vec<(
            String,
            String,
            i64,
            i64,
            Vec<u8>,
            Vec<u8>,
            Vec<u8>,
            Vec<u8>,
            Vec<u8>,
            Vec<u8>,
            String,
            i64,
        )> = {
            let mut stmt = guard
                .conn
                .prepare(
                    "SELECT id, algorithm, digits, period,
                            issuer_nonce, issuer_ciphertext,
                            account_nonce, account_ciphertext,
                            nonce, secret_ciphertext, key_scope, use_count
                     FROM totp_entries
                     WHERE deleted_at IS NULL
                     ORDER BY use_count DESC, updated_at DESC",
                )
                .map_err(|e| PanomError::Database(format!("2FA listeleme hatası: {e}")))?;
            let iter = stmt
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
                        r.get(9)?,
                        r.get(10)?,
                        r.get(11)?,
                    ))
                })
                .map_err(|e| PanomError::Database(format!("2FA satır hatası: {e}")))?;
            let mut collected = Vec::new();
            for item in iter {
                collected.push(item.map_err(|e| PanomError::Database(format!("2FA iter hatası: {e}")))?);
            }
            collected
        };

        let mut out = Vec::with_capacity(rows.len());
        let skew = i64::from(cfg.clock_skew_secs);

        for (id, alg_str, digits_i, period_i, inonce, ict, anonce, act, snonce, sct, scope, use_count) in rows {
            let alg = TotpAlgorithm::parse_strict(&alg_str).unwrap_or(TotpAlgorithm::Sha1);
            let digits = if digits_i == 8 { 8_u8 } else { 6_u8 };
            let period = if period_i == 60 { 60_u32 } else { 30_u32 };
            let key_opt = if scope == "local_dek" {
                if vault_configured && guard.vault_dek.is_none() {
                    None
                } else {
                    Some(&guard.local_dek)
                }
            } else {
                guard.vault_dek.as_ref()
            };

            let Some(key) = key_opt else {
                out.push(TotpLiveRecord {
                    id,
                    issuer: "Kilitli 2FA Hesabı".to_owned(),
                    account_name: "Kasa Kilitli".to_owned(),
                    algorithm: alg,
                    digits,
                    period,
                    code: "••••••".to_owned(),
                    next_code: "••••••".to_owned(),
                    remaining_secs: 0,
                    use_count,
                    is_locked: true,
                });
                continue;
            };

            let issuer = decrypt_field(key, &format!("panom-v1|totp|{id}|issuer|{scope}"), &inonce, &ict)
                .map_or_else(|_| "2FA".to_owned(), |b| String::from_utf8_lossy(&b).into_owned());
            let account_name = decrypt_field(key, &format!("panom-v1|totp|{id}|account|{scope}"), &anonce, &act)
                .map_or_else(|_| "Hesap".to_owned(), |b| String::from_utf8_lossy(&b).into_owned());
            let sec_bytes = decrypt_field(key, &format!("panom-v1|totp|{id}|secret|{scope}"), &snonce, &sct)?;
            let live = generate_totp(&sec_bytes, alg, digits, period, unix_secs, skew)?;

            out.push(TotpLiveRecord {
                id,
                issuer,
                account_name,
                algorithm: alg,
                digits,
                period: live.period,
                code: live.code,
                next_code: live.next_code,
                remaining_secs: live.remaining_secs,
                use_count,
                is_locked: false,
            });
        }

        Ok(out)
    }

    pub fn get_totp_paste_code(
        &self,
        id: &str,
        cfg: &TotpConfig,
        unix_secs: i64,
    ) -> PanomResult<(Zeroizing<String>, String)> {
        self.read_totp_code_internal(id, cfg, unix_secs, true)
    }

    pub fn peek_totp_code_readonly(
        &self,
        id: &str,
        cfg: &TotpConfig,
        unix_secs: i64,
    ) -> PanomResult<(Zeroizing<String>, String)> {
        self.read_totp_code_internal(id, cfg, unix_secs, false)
    }

    fn read_totp_code_internal(
        &self,
        id: &str,
        cfg: &TotpConfig,
        unix_secs: i64,
        bump_usage: bool,
    ) -> PanomResult<(Zeroizing<String>, String)> {
        let mut guard = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let vault_configured = has_vault_configured(&guard.conn);
        #[allow(clippy::type_complexity)]
        let row: Option<(String, i64, i64, Vec<u8>, Vec<u8>, Vec<u8>, Vec<u8>, String)> = guard
            .conn
            .query_row(
                "SELECT algorithm, digits, period, issuer_nonce, issuer_ciphertext, nonce, secret_ciphertext, key_scope
                 FROM totp_entries WHERE id = ?1 AND deleted_at IS NULL",
                params![id],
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
                    ))
                },
            )
            .optional()
            .map_err(|e| PanomError::Database(format!("2FA sorgu hatası: {e}")))?;

        let Some((alg_str, digits_i, period_i, inonce, ict, snonce, sct, scope)) = row else {
            return Err(PanomError::Database("2FA hesabı bulunamadı".to_owned()));
        };

        let key = if scope == "local_dek" {
            if vault_configured {
                let _ = guard.vault_dek.as_ref().ok_or(PanomError::VaultLocked)?;
                guard.vault_last_activity = Some(Instant::now());
            }
            guard.local_dek.clone()
        } else {
            let vk = guard.vault_dek.clone().ok_or(PanomError::VaultLocked)?;
            guard.vault_last_activity = Some(Instant::now());
            vk
        };

        let issuer = decrypt_field(&key, &format!("panom-v1|totp|{id}|issuer|{scope}"), &inonce, &ict)
            .map_or_else(|_| "2FA".to_owned(), |b| String::from_utf8_lossy(&b).into_owned());
        let sec = decrypt_field(&key, &format!("panom-v1|totp|{id}|secret|{scope}"), &snonce, &sct)?;
        let alg = TotpAlgorithm::parse_strict(&alg_str).unwrap_or(TotpAlgorithm::Sha1);
        let digits = if digits_i == 8 { 8_u8 } else { 6_u8 };
        let period = if period_i == 60 { 60_u32 } else { 30_u32 };
        let live = generate_totp(&sec, alg, digits, period, unix_secs, i64::from(cfg.clock_skew_secs))?;

        let chosen = if cfg.prefer_next_code_under_3s && live.remaining_secs <= 3 {
            Zeroizing::new(live.next_code)
        } else {
            Zeroizing::new(live.code)
        };

        if bump_usage {
            let now = now_epoch_ms();
            let _ = guard.conn.execute(
                "UPDATE totp_entries SET use_count = use_count + 1, updated_at = ?2 WHERE id = ?1",
                params![id, now],
            );
            drop(guard);
            self.bump_mutation_gen();
        }
        Ok((chosen, issuer))
    }

    pub fn delete_totp_entry(&self, id: &str) -> PanomResult<bool> {
        let mut guard = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let vault_configured = has_vault_configured(&guard.conn);
        let scope: Option<String> = guard
            .conn
            .query_row(
                "SELECT key_scope FROM totp_entries WHERE id = ?1 AND deleted_at IS NULL",
                params![id],
                |r| r.get(0),
            )
            .optional()
            .map_err(|e| PanomError::Database(format!("2FA silme sorgu hatası: {e}")))?;
        let Some(sc) = scope else {
            return Ok(false);
        };
        if (sc == "vault_dek" || vault_configured) && guard.vault_dek.is_none() {
            return Err(PanomError::VaultLocked);
        }
        let affected = guard
            .conn
            .execute("DELETE FROM totp_entries WHERE id = ?1", params![id])
            .map_err(|e| PanomError::Database(format!("2FA silme hatası: {e}")))?;
        let _ = guard.conn.execute(
            "DELETE FROM context_usage_affinity WHERE item_type = 'totp' AND item_id = ?1",
            params![id],
        );
        guard.search.remove(id);
        drop(guard);
        if affected > 0 {
            self.bump_mutation_gen();
        }
        Ok(affected > 0)
    }

    pub fn list_totp_rank_candidates(
        &self,
        cfg: &TotpConfig,
        unix_secs: i64,
    ) -> PanomResult<Vec<TotpRankCandidate>> {
        let live = self.list_totp_live(cfg, unix_secs)?;
        Ok(live
            .into_iter()
            .filter(|r| !r.is_locked)
            .map(|r| TotpRankCandidate {
                id: r.id,
                issuer: r.issuer,
                account_name: r.account_name,
                code: r.code,
                next_code: r.next_code,
                remaining_secs: r.remaining_secs,
                period: r.period,
                use_count: r.use_count,
            })
            .collect())
    }
}

/// Re-encrypts pre-vault `local_dek` TOTP rows under the new `vault_dek` inside a single SQLite transaction (`F8-04`).
pub(crate) fn migrate_local_totp_to_vault(inner: &mut StorageInner) -> PanomResult<usize> {
    let Some(vault_key) = inner.vault_dek.clone() else {
        return Err(PanomError::VaultLocked);
    };
    #[allow(clippy::type_complexity)]
    let mut rows: Vec<(String, Vec<u8>, Vec<u8>, Vec<u8>, Vec<u8>, Vec<u8>, Vec<u8>)> = Vec::new();
    {
        let mut stmt = inner
            .conn
            .prepare(
                "SELECT id, issuer_nonce, issuer_ciphertext, account_nonce, account_ciphertext,
                        nonce, secret_ciphertext
                 FROM totp_entries
                 WHERE deleted_at IS NULL AND key_scope = 'local_dek'",
            )
            .map_err(|e| PanomError::Database(format!("2FA vault göç okuma hatası: {e}")))?;
        let iter = stmt
            .query_map([], |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                    r.get(6)?,
                ))
            })
            .map_err(|e| PanomError::Database(format!("2FA vault göç satır hatası: {e}")))?;
        for r in iter {
            rows.push(r.map_err(|e| PanomError::Database(format!("2FA vault göç iter hatası: {e}")))?);
        }
    }
    if rows.is_empty() {
        return Ok(0);
    }

    let local_key = inner.local_dek.clone();
    let now = now_epoch_ms();
    let mut migrated_ids = Vec::with_capacity(rows.len());
    {
        let tx = inner
            .conn
            .transaction()
            .map_err(|e| PanomError::Database(format!("2FA vault göç transaction hatası: {e}")))?;
        for (id, inonce, ict, anonce, act, snonce, sct) in rows {
            let iss = decrypt_field(&local_key, &format!("panom-v1|totp|{id}|issuer|local_dek"), &inonce, &ict)?;
            let acc = decrypt_field(&local_key, &format!("panom-v1|totp|{id}|account|local_dek"), &anonce, &act)?;
            let sec = decrypt_field(&local_key, &format!("panom-v1|totp|{id}|secret|local_dek"), &snonce, &sct)?;

            let (iss_n, iss_c) = encrypt_field(&vault_key, &format!("panom-v1|totp|{id}|issuer|vault_dek"), &iss)?;
            let (acc_n, acc_c) = encrypt_field(&vault_key, &format!("panom-v1|totp|{id}|account|vault_dek"), &acc)?;
            let (sec_n, sec_c) = encrypt_field(&vault_key, &format!("panom-v1|totp|{id}|secret|vault_dek"), &sec)?;

            tx.execute(
                "UPDATE totp_entries
                 SET issuer_nonce = ?2, issuer_ciphertext = ?3,
                     account_nonce = ?4, account_ciphertext = ?5,
                     nonce = ?6, secret_ciphertext = ?7,
                     key_scope = 'vault_dek', updated_at = ?8
                 WHERE id = ?1",
                params![id, iss_n, iss_c, acc_n, acc_c, sec_n, sec_c, now],
            )
            .map_err(|e| PanomError::Database(format!("2FA vault göç güncelleme hatası: {e}")))?;
            migrated_ids.push(id);
        }
        tx.commit()
            .map_err(|e| PanomError::Database(format!("2FA vault göç commit hatası: {e}")))?;
    }

    for id in &migrated_ids {
        inner.search.remove(id);
    }
    Ok(migrated_ids.len())
}
