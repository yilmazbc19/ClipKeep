use std::fs;
use std::path::{Path, PathBuf};

use argon2::{Algorithm, Argon2, Params, Version};
use serde::{Deserialize, Serialize};
use zeroize::{Zeroize, ZeroizeOnDrop, Zeroizing};

use crate::error::{PanomError, PanomResult};
use crate::totp::{ParsedTotpAccount, TotpAlgorithm, TotpConfig};

use super::crypto::{
    DEFAULT_ARGON2_M_KIB, DEFAULT_ARGON2_P_COST, DEFAULT_ARGON2_T_COST, KEY_LEN, PinnedKey,
    decrypt_field, encrypt_field, random_bytes,
};
use super::notes::UpsertNoteInput;
use super::profiles::{AppRule, SystemAppearanceConfig, WorkProfile};
use super::snippets::{
    SnippetDeleteMode, SnippetPasteMode, SnippetTriggerMode, UpsertSnippetInput,
};
use super::{StorageEngine, now_epoch_ms};

const BACKUP_MAGIC: &[u8; 8] = b"PANOMBAK";
const BACKUP_FORMAT_VERSION: u8 = 1;
const BACKUP_AAD: &str = "panom-backup-v1";

const MAX_ARGON2_M_KIB: u32 = 262_144; // 256 MiB ceiling to prevent OOM DoS
const MAX_ARGON2_T_COST: u32 = 10;
const MAX_ARGON2_P_COST: u32 = 16;

const STRUCTURAL_SECRET_PATTERNS: &[&str] = &[
    "-----BEGIN PRIVATE KEY-----",
    "-----BEGIN RSA PRIVATE KEY-----",
    "-----BEGIN OPENSSH PRIVATE KEY-----",
    "otpauth://totp/",
    "otpauth-migration://",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BackupRestoreMode {
    Merge,
    Replace,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PanomBackupSummary {
    pub format_version: u8,
    pub created_at_ms: i64,
    pub source_schema_version: i64,
    pub folder_count: usize,
    pub note_count: usize,
    pub totp_count: usize,
    pub snippet_count: usize,
    pub profile_count: usize,
    pub app_rule_count: usize,
    pub file_bytes: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Zeroize, ZeroizeOnDrop)]
#[serde(rename_all = "camelCase")]
struct BackupFolderItem {
    id: String,
    name: String,
    is_locked: bool,
    profile_id: Option<String>,
    #[serde(default)]
    color: Option<String>,
    #[serde(default)]
    icon: Option<String>,
    #[serde(default)]
    parent_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Zeroize, ZeroizeOnDrop)]
#[serde(rename_all = "camelCase")]
struct BackupBlockItem {
    block_type: String,
    label: Option<String>,
    content: String,
    is_locked: bool,
    is_checked: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Zeroize, ZeroizeOnDrop)]
#[serde(rename_all = "camelCase")]
struct BackupNoteItem {
    id: String,
    folder_id: Option<String>,
    title: String,
    category: String,
    is_locked: bool,
    #[serde(default)]
    is_pinned: bool,
    target_domains: Vec<String>,
    tags: Vec<String>,
    profile_id: Option<String>,
    blocks: Vec<BackupBlockItem>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Zeroize, ZeroizeOnDrop)]
#[serde(rename_all = "camelCase")]
struct BackupTotpItem {
    issuer: String,
    account: String,
    secret_b32: String,
    digits: u8,
    period: u32,
    #[zeroize(skip)]
    algorithm: TotpAlgorithm,
    is_locked: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Zeroize, ZeroizeOnDrop)]
#[serde(rename_all = "camelCase")]
struct BackupSnippetItem {
    id: String,
    trigger: String,
    title: String,
    expansion: String,
    category: String,
    #[zeroize(skip)]
    trigger_mode: SnippetTriggerMode,
    #[zeroize(skip)]
    paste_mode: SnippetPasteMode,
    #[zeroize(skip)]
    delete_mode: SnippetDeleteMode,
    target_domains: Vec<String>,
    target_apps: Vec<String>,
    is_locked: bool,
    is_enabled: bool,
    profile_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Zeroize, ZeroizeOnDrop)]
#[serde(rename_all = "camelCase")]
struct PanomBackupPayload {
    created_at_ms: i64,
    source_schema_version: i64,
    active_profile_id: String,
    #[zeroize(skip)]
    appearance: SystemAppearanceConfig,
    #[zeroize(skip)]
    profiles: Vec<WorkProfile>,
    #[zeroize(skip)]
    app_rules: Vec<AppRule>,
    folders: Vec<BackupFolderItem>,
    notes: Vec<BackupNoteItem>,
    totp: Vec<BackupTotpItem>,
    snippets: Vec<BackupSnippetItem>,
}

#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SecurityLeakAuditReport {
    pub passed: bool,
    pub scanned_files: usize,
    pub scanned_bytes: u64,
    pub plaintext_leaks_found: usize,
    pub db_wal_shm_checked: bool,
    pub blobs_checked: bool,
    pub logs_checked: bool,
    pub vault_configured: bool,
    pub vault_unlocked: bool,
    pub ram_pinned_keys: bool,
    pub working_set_mb: f64,
    pub private_mb: f64,
    pub findings: Vec<String>,
}

fn derive_backup_key(
    password: &str,
    salt: &[u8; 32],
    m_kib: u32,
    t_cost: u32,
    p_cost: u32,
) -> PanomResult<PinnedKey> {
    if password.trim().len() < 8 {
        return Err(PanomError::Crypto(
            "Yedekleme parolası en az 8 karakter olmalıdır".to_owned(),
        ));
    }
    if !(1024..=MAX_ARGON2_M_KIB).contains(&m_kib)
        || !(1..=MAX_ARGON2_T_COST).contains(&t_cost)
        || !(1..=MAX_ARGON2_P_COST).contains(&p_cost)
    {
        return Err(PanomError::Crypto(
            "Geçersiz veya güvenli sınırı aşan Argon2id parametreleri".to_owned(),
        ));
    }
    let params = Params::new(m_kib, t_cost, p_cost, Some(KEY_LEN))
        .map_err(|e| PanomError::Crypto(format!("Argon2id parametre hatası: {e}")))?;
    let argon2 = Argon2::new(Algorithm::Argon2id, Version::V0x13, params);
    let mut raw = [0_u8; KEY_LEN];
    argon2
        .hash_password_into(password.as_bytes(), salt, &mut raw)
        .map_err(|e| PanomError::Crypto(format!("Argon2id anahtar türetme hatası: {e}")))?;
    Ok(PinnedKey::from_bytes(&mut raw))
}

fn serialize_and_seal_payload(
    payload: &PanomBackupPayload,
    password: &str,
    m_kib: u32,
    t_cost: u32,
    p_cost: u32,
) -> PanomResult<Vec<u8>> {
    let salt = random_bytes::<32>()?;
    let key = derive_backup_key(password, &salt, m_kib, t_cost, p_cost)?;
    let plain = Zeroizing::new(
        serde_json::to_vec(payload).map_err(|e| PanomError::Database(e.to_string()))?,
    );
    let (nonce, ct) = encrypt_field(&key, BACKUP_AAD, &plain)?;
    let ct_hash = *blake3::hash(&ct).as_bytes();

    // Header: magic(8) + ver(1) + m(4) + t(4) + p(4) + salt(32) + nonce(12) + hash(32) = 97 bytes
    let mut out = Vec::with_capacity(97 + ct.len());
    out.extend_from_slice(BACKUP_MAGIC);
    out.push(BACKUP_FORMAT_VERSION);
    out.extend_from_slice(&m_kib.to_le_bytes());
    out.extend_from_slice(&t_cost.to_le_bytes());
    out.extend_from_slice(&p_cost.to_le_bytes());
    out.extend_from_slice(&salt);
    out.extend_from_slice(&nonce);
    out.extend_from_slice(&ct_hash);
    out.extend_from_slice(&ct);
    Ok(out)
}

fn open_and_verify_payload(raw: &[u8], password: &str) -> PanomResult<PanomBackupPayload> {
    if raw.len() < 97 || &raw[0..8] != BACKUP_MAGIC {
        return Err(PanomError::Crypto(
            "Geçersiz .panombackup dosya biçimi".to_owned(),
        ));
    }
    if raw[8] != BACKUP_FORMAT_VERSION {
        return Err(PanomError::Crypto(format!(
            "Desteklenmeyen .panombackup sürümü: {}",
            raw[8]
        )));
    }
    let m_kib = u32::from_le_bytes(
        raw[9..13]
            .try_into()
            .map_err(|_| PanomError::Crypto("Bozuk başlık".into()))?,
    );
    let t_cost = u32::from_le_bytes(
        raw[13..17]
            .try_into()
            .map_err(|_| PanomError::Crypto("Bozuk başlık".into()))?,
    );
    let p_cost = u32::from_le_bytes(
        raw[17..21]
            .try_into()
            .map_err(|_| PanomError::Crypto("Bozuk başlık".into()))?,
    );
    let salt: [u8; 32] = raw[21..53]
        .try_into()
        .map_err(|_| PanomError::Crypto("Bozuk tuz".into()))?;
    let nonce = &raw[53..65];
    let expected_hash = &raw[65..97];
    let ct = &raw[97..];

    let actual_hash = blake3::hash(ct);
    if actual_hash.as_bytes() != expected_hash {
        return Err(PanomError::Crypto(
            "Yedek bütünlük doğrulaması (BLAKE3) başarısız; dosya bozulmuş".to_owned(),
        ));
    }

    let key = derive_backup_key(password, &salt, m_kib, t_cost, p_cost)?;
    let plain = decrypt_field(&key, BACKUP_AAD, nonce, ct)?;
    serde_json::from_slice(&plain)
        .map_err(|e| PanomError::Crypto(format!("Yedek JSON ayrıştırma hatası: {e}")))
}

impl StorageEngine {
    pub fn export_panombackup(
        &self,
        dest_path: &Path,
        password: &str,
    ) -> PanomResult<PanomBackupSummary> {
        self.export_panombackup_with_params(
            dest_path,
            password,
            DEFAULT_ARGON2_M_KIB,
            DEFAULT_ARGON2_T_COST,
            DEFAULT_ARGON2_P_COST,
        )
    }

    #[allow(clippy::too_many_lines)]
    pub fn export_panombackup_with_params(
        &self,
        dest_path: &Path,
        password: &str,
        m_kib: u32,
        t_cost: u32,
        p_cost: u32,
    ) -> PanomResult<PanomBackupSummary> {
        let diag = self.diagnostics();
        if diag.vault_configured && !diag.vault_unlocked {
            return Err(PanomError::VaultLocked);
        }

        let folders_raw = self.list_folders()?;
        let folders: Vec<BackupFolderItem> = folders_raw
            .into_iter()
            .map(|f| BackupFolderItem {
                id: f.id,
                name: f.name,
                is_locked: f.is_locked,
                profile_id: f.profile_id,
                color: f.color,
                icon: f.icon,
                parent_id: f.parent_id,
            })
            .collect();

        let notes_raw = self.list_notes(None, None, false)?;
        let mut notes = Vec::with_capacity(notes_raw.len());
        for n in notes_raw {
            let blks = self.read_note_blocks(&n.id)?;
            notes.push(BackupNoteItem {
                id: n.id,
                folder_id: n.folder_id,
                title: n.title,
                category: n.category,
                is_locked: n.is_locked,
                is_pinned: n.is_pinned,
                target_domains: n.target_domains,
                tags: n.tags,
                profile_id: n.profile_id,
                blocks: blks
                    .into_iter()
                    .map(|b| BackupBlockItem {
                        block_type: b.block_type,
                        label: b.label,
                        content: b.content,
                        is_locked: b.is_locked,
                        is_checked: b.is_checked,
                    })
                    .collect(),
            });
        }

        let totp_raw = self.list_totp_live(&TotpConfig::default(), now_epoch_ms() / 1000)?;
        let mut totp = Vec::with_capacity(totp_raw.len());
        if let Ok(guard) = self.inner.lock() {
            for t in totp_raw {
                let row_res: Result<(String, Vec<u8>, Vec<u8>), rusqlite::Error> = guard.conn.query_row(
                    "SELECT key_scope, nonce, secret_ciphertext FROM totp_entries WHERE id = ?1",
                    rusqlite::params![t.id],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                );
                if let Ok((scope, sn, sc)) = row_res {
                    let key_opt = if scope == "vault_dek" {
                        guard.vault_dek.as_ref()
                    } else {
                        Some(&guard.local_dek)
                    };
                    if let Some(k) = key_opt
                        && let Ok(plain) = decrypt_field(
                            k,
                            &format!("panom-v1|totp|{}|secret|{scope}", t.id),
                            &sn,
                            &sc,
                        )
                    {
                        totp.push(BackupTotpItem {
                            issuer: t.issuer,
                            account: t.account_name,
                            secret_b32: (*crate::totp::encode_base32(&plain)).clone(),
                            digits: t.digits,
                            period: t.period,
                            algorithm: t.algorithm,
                            is_locked: t.is_locked,
                        });
                    }
                }
            }
        }

        let snippets_raw = self.list_all_snippets_for_backup()?;
        let snippets: Vec<BackupSnippetItem> = snippets_raw
            .into_iter()
            .map(|(s, is_enabled)| BackupSnippetItem {
                id: s.id,
                trigger: (*s.trigger).clone(),
                title: (*s.title).clone(),
                expansion: (*s.expansion).clone(),
                category: s.category,
                trigger_mode: s.trigger_mode,
                paste_mode: s.paste_mode,
                delete_mode: s.delete_mode,
                target_domains: s.target_domains,
                target_apps: s.target_apps,
                is_locked: s.is_locked,
                is_enabled,
                profile_id: s.profile_id,
            })
            .collect();

        let profiles = self.list_work_profiles()?;
        let app_rules = self.list_app_rules()?;
        let appearance = self.get_appearance_settings()?;
        let active_profile_id = self.get_active_profile_id()?;
        let created_at_ms = now_epoch_ms();

        let summary = PanomBackupSummary {
            format_version: BACKUP_FORMAT_VERSION,
            created_at_ms,
            source_schema_version: diag.schema_version,
            folder_count: folders.len(),
            note_count: notes.len(),
            totp_count: totp.len(),
            snippet_count: snippets.len(),
            profile_count: profiles.len(),
            app_rule_count: app_rules.len(),
            file_bytes: 0,
        };

        let payload = PanomBackupPayload {
            created_at_ms,
            source_schema_version: diag.schema_version,
            active_profile_id,
            appearance,
            profiles,
            app_rules,
            folders,
            notes,
            totp,
            snippets,
        };

        let bytes = serialize_and_seal_payload(&payload, password, m_kib, t_cost, p_cost)?;
        if let Some(parent) = dest_path.parent() {
            fs::create_dir_all(parent)?;
        }
        let tmp_path = PathBuf::from(format!("{}.tmp", dest_path.display()));
        fs::write(&tmp_path, &bytes)?;
        if dest_path.exists() {
            let _ = fs::remove_file(dest_path);
        }
        fs::rename(&tmp_path, dest_path)?;

        Ok(PanomBackupSummary {
            file_bytes: u64::try_from(bytes.len()).unwrap_or(0),
            ..summary
        })
    }

    pub fn preview_panombackup(src_path: &Path, password: &str) -> PanomResult<PanomBackupSummary> {
        let raw = fs::read(src_path)?;
        let file_bytes = u64::try_from(raw.len()).unwrap_or(0);
        let payload = open_and_verify_payload(&raw, password)?;
        Ok(PanomBackupSummary {
            format_version: BACKUP_FORMAT_VERSION,
            created_at_ms: payload.created_at_ms,
            source_schema_version: payload.source_schema_version,
            folder_count: payload.folders.len(),
            note_count: payload.notes.len(),
            totp_count: payload.totp.len(),
            snippet_count: payload.snippets.len(),
            profile_count: payload.profiles.len(),
            app_rule_count: payload.app_rules.len(),
            file_bytes,
        })
    }

    #[allow(clippy::too_many_lines)]
    pub fn restore_panombackup(
        &self,
        src_path: &Path,
        password: &str,
        mode: BackupRestoreMode,
    ) -> PanomResult<PanomBackupSummary> {
        let raw = fs::read(src_path)?;
        let file_bytes = u64::try_from(raw.len()).unwrap_or(0);
        let payload = open_and_verify_payload(&raw, password)?;

        let has_locked = payload.folders.iter().any(|f| f.is_locked)
            || payload
                .notes
                .iter()
                .any(|n| n.is_locked || n.blocks.iter().any(|b| b.is_locked))
            || payload.totp.iter().any(|t| t.is_locked)
            || payload.snippets.iter().any(|s| s.is_locked);
        let diag = self.diagnostics();
        if has_locked && !diag.vault_unlocked {
            return Err(PanomError::VaultLocked);
        }

        // Pre-restore safety snapshot for rollback if Replace/Merge encounters an error
        let safety_bak = self.create_online_backup().ok();

        let apply_res: PanomResult<()> = (|| {
            if mode == BackupRestoreMode::Replace {
                for n in self.list_notes(None, None, false)? {
                    self.delete_note(&n.id)?;
                }
                for f in self.list_folders()? {
                    self.delete_folder(&f.id)?;
                }
                for s in self.list_snippets()? {
                    self.delete_snippet(&s.id)?;
                }
                for t in self.list_totp_live(&TotpConfig::default(), now_epoch_ms() / 1000)? {
                    self.delete_totp_entry(&t.id)?;
                }
                for r in self.list_app_rules()? {
                    self.delete_app_rule(&r.process_name)?;
                }
                for p in self.list_work_profiles()? {
                    if !p.is_builtin {
                        self.delete_work_profile(&p.id)?;
                    }
                }
            }

            let mut folder_id_map = std::collections::HashMap::<String, String>::new();
            let mut pending: Vec<&BackupFolderItem> = payload.folders.iter().collect();
            while !pending.is_empty() {
                let before_len = pending.len();
                let mut next_pending = Vec::new();
                for f in pending {
                    let parent_ready = match f.parent_id.as_ref() {
                        None => true,
                        Some(pid) => {
                            folder_id_map.contains_key(pid)
                                || !payload.folders.iter().any(|x| &x.id == pid)
                        }
                    };
                    if parent_ready {
                        let mapped_parent = f
                            .parent_id
                            .as_ref()
                            .and_then(|pid| folder_id_map.get(pid).cloned());
                        let new_fid = self.create_folder_with_parent(
                            &f.name,
                            f.is_locked && diag.vault_unlocked,
                            f.color.as_deref(),
                            f.icon.as_deref(),
                            mapped_parent.as_deref(),
                        )?;
                        self.set_item_profile_id("folder", &new_fid, f.profile_id.as_deref())?;
                        folder_id_map.insert(f.id.clone(), new_fid);
                    } else {
                        next_pending.push(f);
                    }
                }
                if next_pending.len() == before_len {
                    // Break any theoretical cycle by inserting remaining as roots
                    for f in next_pending {
                        let new_fid = self.create_folder_with_parent(
                            &f.name,
                            f.is_locked && diag.vault_unlocked,
                            f.color.as_deref(),
                            f.icon.as_deref(),
                            None,
                        )?;
                        self.set_item_profile_id("folder", &new_fid, f.profile_id.as_deref())?;
                        folder_id_map.insert(f.id.clone(), new_fid);
                    }
                    break;
                }
                pending = next_pending;
            }

            for n in &payload.notes {
                let mapped_fid = n
                    .folder_id
                    .as_ref()
                    .and_then(|old| folder_id_map.get(old).cloned());
                let new_nid = self.upsert_note(&UpsertNoteInput {
                    id: None,
                    folder_id: mapped_fid,
                    title: n.title.clone(),
                    category: n.category.clone(),
                    is_locked: n.is_locked && diag.vault_unlocked,
                    target_domains: n.target_domains.clone(),
                    tags: n.tags.clone(),
                })?;
                self.set_item_profile_id("note", &new_nid, n.profile_id.as_deref())?;
                if n.is_pinned {
                    self.toggle_note_pin(&new_nid, true)?;
                }
                for b in &n.blocks {
                    let restored_block_id = self.create_note_block(
                        &new_nid,
                        &n.title,
                        &b.block_type,
                        b.label.as_deref(),
                        &b.content,
                        b.is_locked && diag.vault_unlocked,
                    )?;
                    if let Some(checked) = b.is_checked
                        && let Ok(guard) = self.inner.lock()
                    {
                        guard
                            .conn
                            .execute(
                                "UPDATE note_blocks SET is_checked = ?1 WHERE id = ?2",
                                rusqlite::params![i64::from(checked), restored_block_id],
                            )
                            .map_err(|e| PanomError::Database(e.to_string()))?;
                    }
                }
            }

            if !payload.totp.is_empty() {
                let totp_accounts: Vec<ParsedTotpAccount> = payload
                    .totp
                    .iter()
                    .map(|t| ParsedTotpAccount {
                        issuer: t.issuer.clone(),
                        account_name: t.account.clone(),
                        secret_base32: Zeroizing::new(t.secret_b32.clone()),
                        algorithm: t.algorithm,
                        digits: t.digits,
                        period: t.period,
                    })
                    .collect();
                self.import_totp_accounts(&totp_accounts)?;
            }

            for s in &payload.snippets {
                self.upsert_snippet(&UpsertSnippetInput {
                    id: None,
                    trigger: s.trigger.clone(),
                    title: s.title.clone(),
                    expansion: s.expansion.clone(),
                    category: s.category.clone(),
                    trigger_mode: s.trigger_mode,
                    paste_mode: s.paste_mode,
                    delete_mode: s.delete_mode,
                    target_domains: s.target_domains.clone(),
                    target_apps: s.target_apps.clone(),
                    is_locked: s.is_locked && diag.vault_unlocked,
                    is_enabled: s.is_enabled,
                    profile_id: s.profile_id.clone(),
                })?;
            }

            for p in &payload.profiles {
                if !p.is_builtin {
                    self.upsert_work_profile(&p.id, &p.name, &p.icon, &p.auto_apps)?;
                }
            }
            for r in &payload.app_rules {
                self.upsert_app_rule(r)?;
            }
            self.save_appearance_settings(payload.appearance.clone())?;
            self.set_active_profile_id(&payload.active_profile_id)?;
            Ok(())
        })();

        if let Err(err) = apply_res {
            if let Some(ref bak) = safety_bak {
                let _ = self.restore_backup(Path::new(bak));
            }
            return Err(err);
        }

        Ok(PanomBackupSummary {
            format_version: BACKUP_FORMAT_VERSION,
            created_at_ms: payload.created_at_ms,
            source_schema_version: payload.source_schema_version,
            folder_count: payload.folders.len(),
            note_count: payload.notes.len(),
            totp_count: payload.totp.len(),
            snippet_count: payload.snippets.len(),
            profile_count: payload.profiles.len(),
            app_rule_count: payload.app_rules.len(),
            file_bytes,
        })
    }

    /// Scans `panom.db`, `-wal`, `-shm`, `blobs/`, and `logs/` for raw plaintext leaks of `canaries`
    /// plus structural secret patterns (`-----BEGIN PRIVATE KEY-----`, `otpauth://`, etc.).
    pub fn run_security_leak_audit(
        &self,
        logs_dir: &Path,
        canaries: &[&str],
    ) -> PanomResult<SecurityLeakAuditReport> {
        let diag = self.diagnostics();
        let (db_path, blobs_dir, ram_pinned_keys) = if let Ok(guard) = self.inner.lock() {
            let _ = guard.conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);");
            let pinned = guard.local_dek.is_ram_locked()
                && guard
                    .vault_dek
                    .as_ref()
                    .is_none_or(PinnedKey::is_ram_locked);
            (guard.db_path.clone(), guard.blobs_dir.clone(), pinned)
        } else {
            return Err(PanomError::Database("StorageEngine mutex kilitli".to_owned()));
        };

        let mut files = vec![
            db_path.clone(),
            PathBuf::from(format!("{}-wal", db_path.display())),
            PathBuf::from(format!("{}-shm", db_path.display())),
        ];
        if let Ok(entries) = fs::read_dir(&blobs_dir) {
            for e in entries.flatten() {
                if e.path().is_file() {
                    files.push(e.path());
                }
            }
        }
        if let Ok(entries) = fs::read_dir(logs_dir) {
            for e in entries.flatten() {
                if e.path().is_file() {
                    files.push(e.path());
                }
            }
        }

        let mut scanned_files = 0usize;
        let mut scanned_bytes = 0u64;
        let mut plaintext_leaks_found = 0usize;
        let mut findings = Vec::new();

        if diag.vault_unlocked {
            findings.push(
                "Bilgi: Kasa şu an açık (Vault DEK RAM'de aktif); tam kapalı denetim için kasayı kilitleyin."
                    .to_owned(),
            );
        }

        for path in files {
            let Ok(bytes) = fs::read(&path) else {
                continue;
            };
            scanned_files += 1;
            scanned_bytes = scanned_bytes.saturating_add(u64::try_from(bytes.len()).unwrap_or(0));
            let file_label = path
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("?");
            for canary in canaries.iter().chain(STRUCTURAL_SECRET_PATTERNS.iter()) {
                let needle = canary.as_bytes();
                if !needle.is_empty() && bytes.windows(needle.len()).any(|w| w == needle) {
                    plaintext_leaks_found += 1;
                    findings.push(format!("Düz metin sızıntısı: {file_label} ({canary})"));
                }
            }
        }

        let (working_set_mb, private_mb) = crate::system_win32::query_process_memory_mb();
        let passed = plaintext_leaks_found == 0;
        Ok(SecurityLeakAuditReport {
            passed,
            scanned_files,
            scanned_bytes,
            plaintext_leaks_found,
            db_wal_shm_checked: true,
            blobs_checked: blobs_dir.exists(),
            logs_checked: logs_dir.exists(),
            vault_configured: diag.vault_configured,
            vault_unlocked: diag.vault_unlocked,
            ram_pinned_keys,
            working_set_mb,
            private_mb,
            findings,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::paths::AppPaths;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "panom_faz15_backup_{name}_{}_{}",
            std::process::id(),
            now_epoch_ms()
        ));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn security_leak_audit_finds_zero_plaintext_in_db_wal_shm_blobs_logs() {
        let dir = temp_dir("audit");
        let paths = AppPaths::from_root(dir.clone(), false).expect("paths");
        let engine = StorageEngine::open(&paths).expect("open");
        engine.setup_vault("Faz15SuperSifre!99").expect("setup");

        let secret_note_title = "CANARY_SECRET_TITLE_XYZ_9182";
        let secret_block_text = "CANARY_LOCKED_BLOCK_SECRET_7741";
        let secret_totp_b32 = "JBSWY3DPEHPK3PXP";
        let secret_snippet_exp = "CANARY_SNIPPET_EXPANSION_5532";

        let nid = engine
            .upsert_note(&UpsertNoteInput {
                id: None,
                folder_id: None,
                title: secret_note_title.to_owned(),
                category: "secret".to_owned(),
                is_locked: true,
                target_domains: vec![],
                tags: vec![],
            })
            .expect("upsert note");
        let _ = engine
            .create_note_block(&nid, secret_note_title, "secret", Some("API"), secret_block_text, true)
            .expect("block");
        let _ = engine
            .import_totp_accounts(&[ParsedTotpAccount {
                issuer: "CanaryBank".to_owned(),
                account_name: "user@canary".to_owned(),
                secret_base32: Zeroizing::new(secret_totp_b32.to_owned()),
                algorithm: TotpAlgorithm::Sha1,
                digits: 6,
                period: 30,
            }])
            .expect("totp");
        let _ = engine
            .upsert_snippet(&UpsertSnippetInput {
                id: None,
                trigger: ";canary".to_owned(),
                title: "Canary".to_owned(),
                expansion: secret_snippet_exp.to_owned(),
                category: "secret".to_owned(),
                trigger_mode: SnippetTriggerMode::Boundary,
                paste_mode: SnippetPasteMode::Auto,
                delete_mode: SnippetDeleteMode::Auto,
                target_domains: vec![],
                target_apps: vec![],
                is_locked: true,
                is_enabled: true,
                profile_id: None,
            })
            .expect("snippet");

        engine.lock_vault();
        assert!(!engine.diagnostics().vault_unlocked);

        let report = engine
            .run_security_leak_audit(
                &paths.logs_dir,
                &[
                    secret_note_title,
                    secret_block_text,
                    secret_totp_b32,
                    secret_snippet_exp,
                ],
            )
            .expect("audit");
        assert!(report.passed, "Found leaks: {:?}", report.findings);
        assert_eq!(report.plaintext_leaks_found, 0);
        assert!(report.scanned_files >= 1);

        engine.shutdown();
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn panombackup_roundtrip_wrong_password_tamper_dos_and_cross_machine_restore() {
        let dir_a = temp_dir("pc_a");
        let dir_b = temp_dir("pc_b");
        let paths_a = AppPaths::from_root(dir_a.clone(), false).expect("paths_a");
        let paths_b = AppPaths::from_root(dir_b.clone(), false).expect("paths_b");

        let engine_a = StorageEngine::open(&paths_a).expect("open A");
        engine_a.setup_vault("VaultMasterPass!A1").expect("vault A");
        let fid = engine_a.create_folder("Taşınan Klasör", true).expect("folder");
        let _sub_fid = engine_a
            .create_folder_with_parent("Taşınan Alt Klasör", true, None, None, Some(&fid))
            .expect("subfolder");
        let nid = engine_a
            .upsert_note(&UpsertNoteInput {
                id: None,
                folder_id: Some(fid),
                title: "Taşınan Not".to_owned(),
                category: "bank".to_owned(),
                is_locked: true,
                target_domains: vec!["garantibbva.com.tr".to_owned()],
                tags: vec!["iban".to_owned()],
            })
            .expect("note");
        engine_a.toggle_note_pin(&nid, true).expect("pin");
        let bid = engine_a
            .create_note_block(&nid, "Taşınan Not", "todo", Some("Kontrol"), "Görev 1", true)
            .expect("blk");
        engine_a.toggle_note_block_checked(&bid, true).expect("check");
        engine_a.set_item_profile_id("note", &nid, Some("work")).expect("tag");

        engine_a
            .import_totp_accounts(&[ParsedTotpAccount {
                issuer: "BackupBank".to_owned(),
                account_name: "u@bank".to_owned(),
                secret_base32: Zeroizing::new("JBSWY3DPEHPK3PXP".to_owned()),
                algorithm: TotpAlgorithm::Sha1,
                digits: 6,
                period: 30,
            }])
            .expect("totp A");

        engine_a
            .upsert_snippet(&UpsertSnippetInput {
                id: None,
                trigger: ";off".to_owned(),
                title: "Disabled".to_owned(),
                expansion: "Kapalı Kısaltma".to_owned(),
                category: "general".to_owned(),
                trigger_mode: SnippetTriggerMode::Boundary,
                paste_mode: SnippetPasteMode::Auto,
                delete_mode: SnippetDeleteMode::Auto,
                target_domains: vec![],
                target_apps: vec![],
                is_locked: false,
                is_enabled: false,
                profile_id: Some("work".to_owned()),
            })
            .expect("snippet A");

        let backup_file = dir_a.join("test_export.panombackup");
        let sum = engine_a
            .export_panombackup_with_params(&backup_file, "BackupPass!2026", 4096, 1, 1)
            .expect("export");
        assert_eq!(sum.note_count, 1);
        assert_eq!(sum.folder_count, 2);
        assert_eq!(sum.totp_count, 1);
        assert_eq!(sum.snippet_count, 1);

        // Wrong password fails
        assert!(StorageEngine::preview_panombackup(&backup_file, "WrongPass!123").is_err());

        // Tamper detection (BLAKE3) fails
        let mut tampered = fs::read(&backup_file).expect("read");
        let last = tampered.len() - 1;
        tampered[last] ^= 0xFF;
        let tampered_path = dir_a.join("tampered.panombackup");
        fs::write(&tampered_path, tampered).expect("write tampered");
        assert!(StorageEngine::preview_panombackup(&tampered_path, "BackupPass!2026").is_err());

        // DoS header protection: m_kib = u32::MAX rejected even with valid BLAKE3
        let mut dos_bytes = fs::read(&backup_file).expect("read");
        dos_bytes[9..13].copy_from_slice(&u32::MAX.to_le_bytes());
        let dos_path = dir_a.join("dos.panombackup");
        fs::write(&dos_path, dos_bytes).expect("write dos");
        assert!(StorageEngine::preview_panombackup(&dos_path, "BackupPass!2026").is_err());

        // Cross-machine restore onto PC B
        let engine_b = StorageEngine::open(&paths_b).expect("open B");
        engine_b.setup_vault("VaultMasterPass!B2").expect("vault B");
        let restored = engine_b
            .restore_panombackup(&backup_file, "BackupPass!2026", BackupRestoreMode::Merge)
            .expect("restore B");
        assert_eq!(restored.note_count, 1);
        assert_eq!(restored.totp_count, 1);
        assert_eq!(restored.snippet_count, 1);

        let notes_b = engine_b.list_notes(None, None, false).expect("notes B");
        assert_eq!(notes_b.len(), 1);
        assert_eq!(notes_b[0].title, "Taşınan Not");
        assert!(notes_b[0].is_pinned);
        assert_eq!(notes_b[0].profile_id.as_deref(), Some("work"));
        let blks_b = engine_b.read_note_blocks(&notes_b[0].id).expect("blocks B");
        assert_eq!(blks_b[0].is_checked, Some(true));

        let totps_b = engine_b.list_totp_live(&TotpConfig::default(), now_epoch_ms() / 1000).expect("totps B");
        assert_eq!(totps_b.len(), 1);
        assert_eq!(totps_b[0].issuer, "BackupBank");

        let folders_b = engine_b.list_folders().expect("folders B");
        let parent_b = folders_b
            .iter()
            .find(|f| f.name == "Taşınan Klasör")
            .expect("parent B");
        let child_b = folders_b
            .iter()
            .find(|f| f.name == "Taşınan Alt Klasör")
            .expect("child B");
        assert_eq!(child_b.parent_id.as_deref(), Some(parent_b.id.as_str()));

        let snips_b = engine_b.list_snippets().expect("snips B");
        assert_eq!(snips_b.len(), 1);
        assert!(!snips_b[0].is_enabled);

        engine_a.shutdown();
        engine_b.shutdown();
        let _ = fs::remove_dir_all(&dir_a);
        let _ = fs::remove_dir_all(&dir_b);
    }
}
