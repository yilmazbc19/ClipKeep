pub mod backup;
pub mod blobs;
pub mod clipboard;
pub mod context_affinity;
pub mod crypto;
pub mod hello_crypto;
pub mod migrations;
pub mod notes;
pub mod profiles;
pub mod quota;
pub mod search;
pub mod snippets;
pub mod sync;
pub mod totp_store;
pub mod vault;

#[cfg(test)]
mod tests;

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use rusqlite::config::DbConfig;
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use zeroize::Zeroize;

use self::blobs::total_blobs_bytes;
use self::crypto::{
    DEFAULT_ARGON2_M_KIB, DEFAULT_ARGON2_P_COST, DEFAULT_ARGON2_T_COST, NONCE_LEN, PinnedKey,
    decrypt_field, dpapi_protect, dpapi_unprotect, encrypt_field,
};
pub use self::hello_crypto::probe_hello_hardware;
pub(crate) use self::hello_crypto::{SETTINGS_KEY_VAULT_HELLO, WrappedHelloVaultEnvelope};
use self::migrations::run_migrations;
use self::notes::hydrate_public_search_index;
pub use self::clipboard::ClearClipsResult;
pub use self::notes::{
    NoteSummaryRecord, UnifiedSearchResponse, UpdateNoteBlockInput, UpsertNoteInput,
};
use self::quota::{enforce_quota_inner, purge_expired_inner};
use self::search::RamSearchIndex;
pub use self::snippets::{
    SnippetDeleteMode, SnippetPasteMode, SnippetRecord, SnippetRuntimeEntry, SnippetTriggerMode,
    UpsertSnippetInput,
};
pub use self::sync::{
    PeerSecretMaterial, SyncPeerRecord, SyncTransportKind, UpsertSyncPeerInput,
};
pub use self::totp_store::TotpLiveRecord;
use crate::error::{PanomError, PanomResult};
use crate::paths::AppPaths;

pub(crate) const SETTINGS_KEY_LOCAL_DEK: &str = "crypto.local_dek_dpapi";
pub(crate) const SETTINGS_KEY_LOCAL_DEK_PORTABLE: &str = "crypto.local_dek_portable";
pub(crate) const SETTINGS_KEY_VAULT_META: &str = "crypto.vault_meta_json";
pub(crate) const SETTINGS_KEY_STORAGE_CFG: &str = "storage.config_json";
pub(crate) const SETTINGS_KEY_VAULT_FAILS: &str = "crypto.vault_failed_attempts";
pub(crate) const SETTINGS_KEY_VAULT_LOCKED_UNTIL: &str = "crypto.vault_locked_until_ms";
pub(crate) const PORTABLE_KEY_FILENAME: &str = "portable.key";
pub(crate) const BLOB_THRESHOLD_BYTES: usize = 16 * 1024;
pub(crate) const MIN_VAULT_PASSWORD_CHARS: usize = 8;
pub(crate) const MAX_BACKUPS_RETAINED: usize = 10;

pub(crate) fn now_epoch_ms() -> i64 {
    i64::try_from(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_millis()),
    )
    .unwrap_or(0)
}

fn default_max_history_items() -> u32 {
    500
}
fn default_max_disk_mb() -> u32 {
    512
}
fn default_vault_auto_lock_mins() -> u32 {
    15
}
fn default_kdf_version() -> u8 {
    1
}
fn default_m_kib() -> u32 {
    DEFAULT_ARGON2_M_KIB
}
fn default_t_cost() -> u32 {
    DEFAULT_ARGON2_T_COST
}
fn default_p_cost() -> u32 {
    DEFAULT_ARGON2_P_COST
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StorageConfig {
    #[serde(default = "default_max_history_items")]
    pub max_history_items: u32,
    #[serde(default = "default_max_disk_mb")]
    pub max_disk_mb: u32,
    #[serde(default = "default_vault_auto_lock_mins")]
    pub vault_auto_lock_mins: u32,
    #[serde(default)]
    pub unpinned_retention_days: Option<u32>,
}

impl Default for StorageConfig {
    fn default() -> Self {
        Self {
            max_history_items: default_max_history_items(),
            max_disk_mb: default_max_disk_mb(),
            vault_auto_lock_mins: default_vault_auto_lock_mins(),
            unpinned_retention_days: None,
        }
    }
}

impl StorageConfig {
    #[must_use]
    pub fn validated(self) -> Self {
        Self {
            max_history_items: self.max_history_items.clamp(50, 20_000),
            max_disk_mb: self.max_disk_mb.clamp(32, 16_384),
            vault_auto_lock_mins: self.vault_auto_lock_mins.clamp(1, 240),
            unpinned_retention_days: self
                .unpinned_retention_days
                .filter(|&d| d > 0)
                .map(|d| d.clamp(1, 365)),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct VaultEnvelopeMeta {
    #[serde(default = "default_kdf_version")]
    pub kdf_version: u8,
    #[serde(default = "default_m_kib")]
    pub argon2_m_kib: u32,
    #[serde(default = "default_t_cost")]
    pub argon2_t_cost: u32,
    #[serde(default = "default_p_cost")]
    pub argon2_p_cost: u32,
    pub salt: Vec<u8>,
    pub pw_nonce: Vec<u8>,
    pub pw_wrapped_dek: Vec<u8>,
    pub recovery_nonce: Vec<u8>,
    pub recovery_wrapped_dek: Vec<u8>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SourceMeta {
    pub source_title: Option<String>,
    pub source_domain: Option<String>,
    #[serde(default)]
    pub local_only: bool,
    #[serde(default)]
    pub secret_kind: Option<String>,
    #[serde(default)]
    pub table_tsv: Option<String>,
    #[serde(default)]
    pub table_markdown: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveClipInput {
    pub content: String,
    #[serde(default = "default_text_kind")]
    pub content_type: String,
    #[serde(default = "default_normal_sensitivity")]
    pub sensitivity: String,
    #[serde(default)]
    pub source_app: Option<String>,
    #[serde(default)]
    pub source_title: Option<String>,
    #[serde(default)]
    pub source_domain: Option<String>,
    #[serde(default)]
    pub is_pinned: bool,
    #[serde(default)]
    pub custom_preview: Option<String>,
    #[serde(default)]
    pub expires_in_secs: Option<u32>,
    #[serde(default)]
    pub local_only: bool,
}

#[derive(Debug, Clone)]
pub struct SaveMediaClipInput {
    pub content_type: String,
    pub payload_bytes: Vec<u8>,
    pub dedup_bytes: Vec<u8>,
    pub thumb_bytes: Option<Vec<u8>>,
    pub preview: String,
    pub search_text: String,
    pub image_width: Option<u32>,
    pub image_height: Option<u32>,
    pub source_app: Option<String>,
    pub source_title: Option<String>,
    pub source_domain: Option<String>,
    pub sensitivity: String,
    pub expires_in_secs: Option<u32>,
    pub local_only: bool,
    pub is_pinned: bool,
}

fn default_text_kind() -> String {
    "text".to_owned()
}
fn default_normal_sensitivity() -> String {
    "normal".to_owned()
}

#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DecryptedClipSummary {
    pub id: String,
    pub content_type: String,
    pub preview: String,
    pub char_count: usize,
    pub byte_size: usize,
    pub source_app: Option<String>,
    pub source_title: Option<String>,
    pub source_domain: Option<String>,
    pub sensitivity: String,
    pub is_pinned: bool,
    pub use_count: i64,
    pub created_at: i64,
    pub last_used_at: i64,
    pub image_width: Option<u32>,
    pub image_height: Option<u32>,
    pub has_thumbnail: bool,
    pub expires_at: Option<i64>,
    pub local_only: bool,
    pub has_ocr_text: bool,
    pub ocr_preview: Option<String>,
    pub ocr_is_secret: bool,
    pub ocr_entities: Vec<crate::ocr::OcrEntityChip>,
    pub is_locked: bool,
    pub needs_unlock: bool,
    pub is_content_truncated: bool,
    pub secret_kind: Option<String>,
    pub table_tsv: Option<String>,
    pub table_markdown: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NoteBlockRecord {
    pub id: String,
    pub note_id: String,
    pub block_order: i64,
    pub block_type: String,
    pub is_locked: bool,
    pub label: Option<String>,
    pub content: String,
    pub is_checked: Option<bool>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FolderRecord {
    pub id: String,
    pub name: String,
    pub sort_order: i64,
    pub is_locked: bool,
    pub parent_id: Option<String>,
    pub profile_id: Option<String>,
    pub color: Option<String>,
    pub icon: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
}

#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StorageDiagnosticsSnapshot {
    pub sqlite_version: String,
    pub cipher_suite: String,
    pub strict_defensive_wal: bool,
    pub schema_version: i64,
    pub db_bytes: u64,
    pub blobs_bytes: u64,
    pub clipboard_count: usize,
    pub locked_blocks_count: usize,
    pub ram_public_docs: usize,
    pub ram_vault_docs: usize,
    pub local_dek_ram_locked: bool,
    pub local_dek_provider: String,
    pub vault_configured: bool,
    pub vault_unlocked: bool,
    pub vault_auto_lock_remaining_secs: Option<u64>,
    pub failed_unlock_attempts: u32,
    pub quick_check_ok: bool,
    pub last_search_us: u64,
    pub config: StorageConfig,
}

pub(crate) struct StorageInner {
    pub conn: Connection,
    pub db_path: PathBuf,
    pub data_dir: PathBuf,
    pub blobs_dir: PathBuf,
    pub backups_dir: PathBuf,
    pub portable_mode: bool,
    pub schema_version: i64,
    pub strict_defensive_wal: bool,
    pub local_dek: PinnedKey,
    pub local_dek_provider: &'static str,
    pub vault_dek: Option<PinnedKey>,
    pub vault_last_activity: Option<Instant>,
    pub vault_unlocked_via_hello: bool,
    pub hello_unlocked_at: Option<Instant>,
    pub failed_unlock_attempts: u32,
    pub unlock_locked_until: Option<Instant>,
    pub search: RamSearchIndex,
    pub config: StorageConfig,
}

impl Drop for StorageInner {
    fn drop(&mut self) {
        self.vault_dek.take();
        self.search.clear_all();
        let _ = self
            .conn
            .execute_batch("PRAGMA optimize; PRAGMA wal_checkpoint(TRUNCATE);");
    }
}

pub struct StorageEngine {
    pub(crate) inner: Mutex<StorageInner>,
    pub(crate) quick_check_ok: AtomicBool,
    pub(crate) last_search_us: AtomicU64,
    pub(crate) mutation_gen: AtomicU64,
}

impl StorageEngine {
    pub fn open(paths: &AppPaths) -> PanomResult<Self> {
        paths.ensure_dirs()?;
        let db_path = paths.db_file();
        let mut conn = Connection::open(&db_path)
            .map_err(|e| PanomError::Database(format!("SQLite açılamadı: {e}")))?;

        let defensive_ok = conn
            .set_db_config(DbConfig::SQLITE_DBCONFIG_DEFENSIVE, true)
            .is_ok_and(|enabled| enabled);
        let untrusted_disabled = conn
            .set_db_config(DbConfig::SQLITE_DBCONFIG_TRUSTED_SCHEMA, false)
            .is_ok_and(|trusted| !trusted);

        let cur_auto_vacuum: i64 = conn
            .query_row("PRAGMA auto_vacuum;", [], |r| r.get(0))
            .unwrap_or(0);
        if cur_auto_vacuum != 2 {
            conn.execute_batch("PRAGMA auto_vacuum = INCREMENTAL;")
                .map_err(|e| PanomError::Database(format!("auto_vacuum ayarlanamadı: {e}")))?;
            // Existing DB without incremental auto_vacuum header requires one-time VACUUM to activate.
            if db_path.is_file() && fs::metadata(&db_path).is_ok_and(|m| m.len() > 0) {
                let _ = conn.execute_batch("VACUUM;");
            }
        }

        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA synchronous = NORMAL;
             PRAGMA foreign_keys = ON;
             PRAGMA secure_delete = ON;
             PRAGMA temp_store = MEMORY;
             PRAGMA busy_timeout = 5000;
             PRAGMA cache_size = -4000;
             PRAGMA mmap_size = 0;
             PRAGMA wal_autocheckpoint = 500;",
        )
        .map_err(|e| PanomError::Database(format!("SQLite PRAGMA ayarlanamadı: {e}")))?;

        let qc: String = conn
            .query_row("PRAGMA quick_check;", [], |r| r.get(0))
            .map_err(|e| PanomError::Database(format!("PRAGMA quick_check başarısız: {e}")))?;
        let quick_check_ok = qc.eq_ignore_ascii_case("ok");
        if !quick_check_ok {
            return Err(PanomError::Database(format!(
                "Veritabanı bütünlük kontrolü başarısız: {qc}"
            )));
        }

        let schema_version = run_migrations(&mut conn, &db_path, &paths.backups_dir)?;
        let _ = conn.execute_batch("PRAGMA optimize;");

        let journal_mode: String = conn
            .query_row("PRAGMA journal_mode;", [], |r| r.get(0))
            .unwrap_or_default();
        let effective_auto_vacuum: i64 = conn
            .query_row("PRAGMA auto_vacuum;", [], |r| r.get(0))
            .unwrap_or(0);
        let strict_defensive_wal = defensive_ok
            && untrusted_disabled
            && journal_mode.eq_ignore_ascii_case("wal")
            && effective_auto_vacuum == 2;

        let (local_dek, local_dek_provider) =
            load_or_init_local_dek(&conn, &paths.data_dir, paths.portable_mode)?;
        let config = load_storage_config(&conn);
        let failed_unlock_attempts = load_failed_unlock_attempts(&conn);
        let unlock_locked_until = load_unlock_locked_until(&conn, failed_unlock_attempts);

        let mut inner = StorageInner {
            conn,
            db_path,
            data_dir: paths.data_dir.clone(),
            blobs_dir: paths.blobs_dir.clone(),
            backups_dir: paths.backups_dir.clone(),
            portable_mode: paths.portable_mode,
            schema_version,
            strict_defensive_wal,
            local_dek,
            local_dek_provider,
            vault_dek: None,
            vault_last_activity: None,
            vault_unlocked_via_hello: false,
            hello_unlocked_at: None,
            failed_unlock_attempts,
            unlock_locked_until,
            search: RamSearchIndex::default(),
            config,
        };
        let _ = purge_expired_inner(&mut inner);
        hydrate_public_search_index(&mut inner)?;
        // Startup orphan sweep cleans stale .tmp or crash-orphaned .enc files once.
        let init_max_items = inner.config.max_history_items;
        let init_max_bytes = u64::from(inner.config.max_disk_mb) * 1024 * 1024;
        let _ = enforce_quota_inner(&mut inner, init_max_items, init_max_bytes, true);

        Ok(Self {
            inner: Mutex::new(inner),
            quick_check_ok: AtomicBool::new(quick_check_ok),
            last_search_us: AtomicU64::new(0),
            mutation_gen: AtomicU64::new(1),
        })
    }

    #[must_use]
    pub fn mutation_generation(&self) -> u64 {
        self.mutation_gen
            .load(std::sync::atomic::Ordering::Acquire)
    }

    pub(crate) fn bump_mutation_gen(&self) {
        self.mutation_gen
            .fetch_add(1, std::sync::atomic::Ordering::Release);
    }

    pub fn shutdown(&self) {
        let mut guard = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.vault_dek.take();
        guard.vault_last_activity = None;
        guard.vault_unlocked_via_hello = false;
        guard.hello_unlocked_at = None;
        guard.search.clear_vault();
        let _ = purge_expired_inner(&mut guard);
        let _ = guard
            .conn
            .execute_batch("PRAGMA optimize; PRAGMA wal_checkpoint(TRUNCATE);");
    }

    /// Same as `diagnostics()`, but masks locked clip/block counts when vault is locked and `mask_locked` is true.
    #[must_use]
    pub fn diagnostics_masked(&self, mask_locked: bool) -> StorageDiagnosticsSnapshot {
        let mut snap = self.diagnostics();
        if mask_locked && !snap.vault_unlocked {
            let guard = self
                .inner
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let now = now_epoch_ms();
            let public_clips: i64 = guard
                .conn
                .query_row(
                    "SELECT COUNT(*) FROM clipboard_items
                     WHERE deleted_at IS NULL AND is_locked = 0 AND key_scope = 'local_dek'
                       AND (expires_at IS NULL OR expires_at > ?1)",
                    params![now],
                    |r| r.get(0),
                )
                .unwrap_or(0);
            snap.clipboard_count = usize::try_from(public_clips).unwrap_or(0);
            snap.locked_blocks_count = 0;
        }
        snap
    }

    #[must_use]
    pub fn diagnostics(&self) -> StorageDiagnosticsSnapshot {
        let guard = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let now = now_epoch_ms();
        let db_bytes = file_len_plus_wal(&guard.db_path);
        let blobs_bytes = total_blobs_bytes(&guard.blobs_dir);
        let clipboard_count: i64 = guard
            .conn
            .query_row(
                "SELECT COUNT(*) FROM clipboard_items
                 WHERE deleted_at IS NULL AND (expires_at IS NULL OR expires_at > ?1)",
                params![now],
                |r| r.get(0),
            )
            .unwrap_or(0);
        let locked_blocks_count: i64 = guard
            .conn
            .query_row(
                "SELECT COUNT(*) FROM note_blocks WHERE is_locked = 1 AND deleted_at IS NULL",
                [],
                |r| r.get(0),
            )
            .unwrap_or(0);
        let vault_configured = has_setting(&guard.conn, SETTINGS_KEY_VAULT_META);
        let (ram_public_docs, ram_vault_docs) = guard.search.doc_counts();
        let vault_auto_lock_remaining_secs = guard.vault_last_activity.and_then(|at| {
            guard.vault_dek.as_ref()?;
            let limit = u64::from(guard.config.vault_auto_lock_mins) * 60;
            Some(limit.saturating_sub(at.elapsed().as_secs()))
        });

        StorageDiagnosticsSnapshot {
            sqlite_version: rusqlite::version().to_owned(),
            cipher_suite: "AES-256-GCM-SIV (RFC 8452) + Argon2id + BLAKE3-Keyed".to_owned(),
            strict_defensive_wal: guard.strict_defensive_wal,
            schema_version: guard.schema_version,
            db_bytes,
            blobs_bytes,
            clipboard_count: usize::try_from(clipboard_count).unwrap_or(0),
            locked_blocks_count: usize::try_from(locked_blocks_count).unwrap_or(0),
            ram_public_docs,
            ram_vault_docs,
            local_dek_ram_locked: guard.local_dek.is_ram_locked(),
            local_dek_provider: guard.local_dek_provider.to_owned(),
            vault_configured,
            vault_unlocked: guard.vault_dek.is_some(),
            vault_auto_lock_remaining_secs,
            failed_unlock_attempts: guard.failed_unlock_attempts,
            quick_check_ok: self.quick_check_ok.load(Ordering::Acquire),
            last_search_us: self.last_search_us.load(Ordering::Acquire),
            config: guard.config.clone(),
        }
    }

    pub fn preview_retention_purge(&self, days: Option<u32>) -> PanomResult<usize> {
        let guard = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        quota::count_unpinned_retention_candidates(&guard.conn, days, now_epoch_ms())
    }

    pub fn peek_template_counter(&self) -> PanomResult<u64> {
        let guard = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let cur = get_setting(&guard.conn, "template_counter_v1")?
            .and_then(|b| String::from_utf8(b).ok())
            .and_then(|s| s.trim().parse::<u64>().ok())
            .unwrap_or(0);
        Ok(cur.saturating_add(1))
    }

    pub fn next_template_counter(&self) -> PanomResult<u64> {
        let guard = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let cur = get_setting(&guard.conn, "template_counter_v1")?
            .and_then(|b| String::from_utf8(b).ok())
            .and_then(|s| s.trim().parse::<u64>().ok())
            .unwrap_or(0);
        let next = cur.saturating_add(1);
        put_setting(&guard.conn, "template_counter_v1", next.to_string().as_bytes())?;
        Ok(next)
    }

    pub fn update_config(&self, cfg: StorageConfig) -> PanomResult<StorageDiagnosticsSnapshot> {
        let clean = cfg.validated();
        let raw = serde_json::to_vec(&clean)
            .map_err(|e| PanomError::Database(format!("StorageConfig serileştirme hatası: {e}")))?;
        let mut evicted = 0_usize;
        {
            let mut guard = self
                .inner
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let prev = guard.config.clone();
            put_setting(&guard.conn, SETTINGS_KEY_STORAGE_CFG, &raw)?;
            guard.config = clean.clone();
            if let Some(days) = clean.unpinned_retention_days
                && prev.unpinned_retention_days.is_none_or(|p| days < p)
            {
                evicted += purge_expired_inner(&mut guard).unwrap_or(0);
            }
            if clean.max_history_items < prev.max_history_items
                || clean.max_disk_mb < prev.max_disk_mb
            {
                let max_bytes = u64::from(clean.max_disk_mb) * 1024 * 1024;
                let (removed, _) =
                    enforce_quota_inner(&mut guard, clean.max_history_items, max_bytes, false)
                        .unwrap_or((0, 0));
                evicted += removed;
            }
        }
        if evicted > 0 {
            self.bump_mutation_gen();
        }
        Ok(self.diagnostics())
    }
}

pub(crate) fn load_or_init_local_dek(
    conn: &Connection,
    data_dir: &Path,
    portable_mode: bool,
) -> PanomResult<(PinnedKey, &'static str)> {
    use std::io::Write;
    use zeroize::Zeroizing;

    if portable_mode {
        let key_path = data_dir.join(PORTABLE_KEY_FILENAME);
        if let Some(blob) = get_setting(conn, SETTINGS_KEY_LOCAL_DEK_PORTABLE)? {
            let raw_kf = Zeroizing::new(fs::read(&key_path).map_err(|_| {
                PanomError::Crypto(
                    "Portable anahtar dosyası (data/portable.key) bulunamadı veya okunamadı"
                        .to_owned(),
                )
            })?);
            let mut kf_arr: [u8; 32] = raw_kf.as_slice().try_into().map_err(|_| {
                PanomError::Crypto("Portable anahtar dosyası (data/portable.key) bozuk".to_owned())
            })?;
            let kf_pinned = PinnedKey::from_bytes(&mut kf_arr);
            if blob.len() < NONCE_LEN + 17 {
                return Err(PanomError::Crypto(
                    "Bozuk portable Local DEK zarfı".to_owned(),
                ));
            }
            let (nonce, ct) = blob.split_at(NONCE_LEN);
            let plain = decrypt_field(&kf_pinned, "panom-v1|local_dek|portable", nonce, ct)?;
            let mut arr: [u8; 32] = plain
                .as_slice()
                .try_into()
                .map_err(|_| PanomError::Crypto("Bozuk portable Local DEK boyutu".to_owned()))?;
            return Ok((PinnedKey::from_bytes(&mut arr), "portable_keyfile"));
        }

        // Backward compatibility for legacy portable DBs created with DPAPI
        if let Some(dpapi_wrapped) = get_setting(conn, SETTINGS_KEY_LOCAL_DEK)? {
            let plain = dpapi_unprotect(&dpapi_wrapped).map_err(|e| {
                PanomError::Crypto(format!(
                    "Eski DPAPI portable veritabanı farklı Windows hesabında çözülemedi: {e}"
                ))
            })?;
            let mut arr: [u8; 32] = plain
                .as_slice()
                .try_into()
                .map_err(|_| PanomError::Crypto("Bozuk DPAPI Local DEK boyutu".to_owned()))?;
            return Ok((PinnedKey::from_bytes(&mut arr), "dpapi"));
        }

        let local_dek = PinnedKey::generate()?;
        let portable_key = PinnedKey::generate()?;
        let tmp_key_path = data_dir.join(format!("{PORTABLE_KEY_FILENAME}.tmp"));
        {
            let mut f = fs::File::create(&tmp_key_path)?;
            f.write_all(portable_key.as_bytes())?;
            f.sync_all()?;
        }
        fs::rename(&tmp_key_path, &key_path)?;
        let (nonce, ct) = encrypt_field(
            &portable_key,
            "panom-v1|local_dek|portable",
            local_dek.as_bytes(),
        )?;
        let mut packed = Vec::with_capacity(nonce.len() + ct.len());
        packed.extend_from_slice(&nonce);
        packed.extend_from_slice(&ct);
        put_setting(conn, SETTINGS_KEY_LOCAL_DEK_PORTABLE, &packed)?;
        return Ok((local_dek, "portable_keyfile"));
    }

    if let Some(wrapped) = get_setting(conn, SETTINGS_KEY_LOCAL_DEK)? {
        let plain = dpapi_unprotect(&wrapped)?;
        let mut arr: [u8; 32] = plain
            .as_slice()
            .try_into()
            .map_err(|_| PanomError::Crypto("Bozuk DPAPI Local DEK boyutu".to_owned()))?;
        return Ok((PinnedKey::from_bytes(&mut arr), "dpapi"));
    }

    let key = PinnedKey::generate()?;
    let wrapped = dpapi_protect(key.as_bytes())?;
    put_setting(conn, SETTINGS_KEY_LOCAL_DEK, &wrapped)?;
    Ok((key, "dpapi"))
}

pub(crate) fn resolve_local_dek_readonly(
    conn: &Connection,
    portable_key_path: Option<&Path>,
    portable_mode: bool,
) -> PanomResult<(PinnedKey, &'static str)> {
    use zeroize::Zeroizing;

    if portable_mode {
        if let Some(blob) = get_setting(conn, SETTINGS_KEY_LOCAL_DEK_PORTABLE)? {
            let key_path = portable_key_path.ok_or_else(|| {
                PanomError::Crypto(
                    "Portable anahtar dosyası (data/portable.key) bulunamadı".to_owned(),
                )
            })?;
            let raw_kf = Zeroizing::new(fs::read(key_path).map_err(|_| {
                PanomError::Crypto(
                    "Portable anahtar dosyası (data/portable.key) bulunamadı veya okunamadı"
                        .to_owned(),
                )
            })?);
            let mut kf_arr: [u8; 32] = raw_kf.as_slice().try_into().map_err(|_| {
                PanomError::Crypto("Portable anahtar dosyası (data/portable.key) bozuk".to_owned())
            })?;
            let kf_pinned = PinnedKey::from_bytes(&mut kf_arr);
            if blob.len() < NONCE_LEN + 17 {
                return Err(PanomError::Crypto(
                    "Bozuk portable Local DEK zarfı".to_owned(),
                ));
            }
            let (nonce, ct) = blob.split_at(NONCE_LEN);
            let plain = decrypt_field(&kf_pinned, "panom-v1|local_dek|portable", nonce, ct)?;
            let mut arr: [u8; 32] = plain
                .as_slice()
                .try_into()
                .map_err(|_| PanomError::Crypto("Bozuk portable Local DEK boyutu".to_owned()))?;
            return Ok((PinnedKey::from_bytes(&mut arr), "portable_keyfile"));
        }

        if let Some(dpapi_wrapped) = get_setting(conn, SETTINGS_KEY_LOCAL_DEK)? {
            let plain = dpapi_unprotect(&dpapi_wrapped).map_err(|e| {
                PanomError::Crypto(format!(
                    "Eski DPAPI portable yedeği çözülemedi: {e}"
                ))
            })?;
            let mut arr: [u8; 32] = plain
                .as_slice()
                .try_into()
                .map_err(|_| PanomError::Crypto("Bozuk DPAPI Local DEK boyutu".to_owned()))?;
            return Ok((PinnedKey::from_bytes(&mut arr), "dpapi"));
        }

        return Err(PanomError::Crypto(
            "Yedekte portable Local DEK bulunamadı".to_owned(),
        ));
    }

    if let Some(wrapped) = get_setting(conn, SETTINGS_KEY_LOCAL_DEK)? {
        let plain = dpapi_unprotect(&wrapped)?;
        let mut arr: [u8; 32] = plain
            .as_slice()
            .try_into()
            .map_err(|_| PanomError::Crypto("Bozuk DPAPI Local DEK boyutu".to_owned()))?;
        return Ok((PinnedKey::from_bytes(&mut arr), "dpapi"));
    }

    Err(PanomError::Crypto(
        "Yedekte DPAPI Local DEK bulunamadı".to_owned(),
    ))
}

pub(crate) fn load_storage_config(conn: &Connection) -> StorageConfig {
    let Ok(Some(raw)) = get_setting(conn, SETTINGS_KEY_STORAGE_CFG) else {
        return StorageConfig::default();
    };
    serde_json::from_slice::<StorageConfig>(&raw)
        .map(StorageConfig::validated)
        .unwrap_or_default()
}

pub(crate) fn load_failed_unlock_attempts(conn: &Connection) -> u32 {
    let Ok(Some(raw)) = get_setting(conn, SETTINGS_KEY_VAULT_FAILS) else {
        return 0;
    };
    if raw.len() == 4 {
        let arr: [u8; 4] = raw.try_into().unwrap_or([0; 4]);
        u32::from_le_bytes(arr)
    } else {
        0
    }
}

pub(crate) fn persist_failed_unlock_attempts(conn: &Connection, attempts: u32) {
    let mut bytes = attempts.to_le_bytes();
    let _ = put_setting(conn, SETTINGS_KEY_VAULT_FAILS, &bytes);
    bytes.zeroize();
}

pub(crate) fn persist_vault_locked_until_ms(conn: &Connection, locked_until_ms: i64) {
    let mut bytes = locked_until_ms.to_le_bytes();
    let _ = put_setting(conn, SETTINGS_KEY_VAULT_LOCKED_UNTIL, &bytes);
    bytes.zeroize();
}

pub(crate) fn load_unlock_locked_until(
    conn: &Connection,
    failed_attempts: u32,
) -> Option<Instant> {
    let Ok(Some(raw)) = get_setting(conn, SETTINGS_KEY_VAULT_LOCKED_UNTIL) else {
        return None;
    };
    if raw.len() != 8 {
        return None;
    }
    let arr: [u8; 8] = raw.try_into().ok()?;
    let until_ms = i64::from_le_bytes(arr);
    let now_ms = now_epoch_ms();
    if until_ms <= now_ms {
        return None;
    }
    let remaining_ms = until_ms.saturating_sub(now_ms);
    let max_backoff_secs = self::vault::compute_backoff_secs(failed_attempts).max(1);
    let max_backoff_ms = i64::try_from(max_backoff_secs.saturating_mul(1000)).unwrap_or(30_000);
    let capped_ms = u64::try_from(remaining_ms.min(max_backoff_ms)).ok()?;
    if capped_ms == 0 {
        return None;
    }
    Some(Instant::now() + std::time::Duration::from_millis(capped_ms))
}

pub(crate) fn load_vault_meta(conn: &Connection) -> PanomResult<VaultEnvelopeMeta> {
    let raw = get_setting(conn, SETTINGS_KEY_VAULT_META)?.ok_or(PanomError::VaultLocked)?;
    serde_json::from_slice(&raw)
        .map_err(|e| PanomError::Crypto(format!("Vault meta okuma hatası: {e}")))
}

pub(crate) fn has_setting(conn: &Connection, key: &str) -> bool {
    conn.query_row(
        "SELECT 1 FROM settings WHERE key = ?1 LIMIT 1",
        params![key],
        |_| Ok(true),
    )
    .optional()
    .ok()
    .flatten()
    .unwrap_or(false)
}

pub(crate) fn get_setting(conn: &Connection, key: &str) -> PanomResult<Option<Vec<u8>>> {
    conn.query_row(
        "SELECT value_blob FROM settings WHERE key = ?1",
        params![key],
        |r| r.get(0),
    )
    .optional()
    .map_err(|e| PanomError::Database(format!("Ayar okuma hatası: {e}")))
}

pub(crate) fn put_setting(conn: &Connection, key: &str, value: &[u8]) -> PanomResult<()> {
    conn.execute(
        "INSERT INTO settings (key, value_blob, updated_at)
         VALUES (?1, ?2, ?3)
         ON CONFLICT(key) DO UPDATE SET value_blob = excluded.value_blob, updated_at = excluded.updated_at",
        params![key, value, now_epoch_ms()],
    )
    .map_err(|e| PanomError::Database(format!("Ayar yazma hatası: {e}")))?;
    Ok(())
}

pub(crate) fn file_len_plus_wal(db_path: &Path) -> u64 {
    let base = fs::metadata(db_path).map_or(0, |m| m.len());
    let wal = PathBuf::from(format!("{}-wal", db_path.display()));
    let wal_len = fs::metadata(wal).map_or(0, |m| m.len());
    base.saturating_add(wal_len)
}
