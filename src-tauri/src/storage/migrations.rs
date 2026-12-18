use std::fs;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::Connection;

use crate::error::{PanomError, PanomResult};

pub const CURRENT_SCHEMA_VERSION: i64 = 12;

fn now_epoch_ms() -> i64 {
    i64::try_from(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_millis()),
    )
    .unwrap_or(0)
}

const MIGRATION_V1_SQL: &str = r"
CREATE TABLE IF NOT EXISTS clipboard_items (
    id TEXT PRIMARY KEY,
    content_type TEXT NOT NULL,
    content_hash BLOB NOT NULL,
    nonce BLOB NOT NULL,
    ciphertext BLOB NOT NULL,
    preview_nonce BLOB,
    preview_ciphertext BLOB,
    ocr_nonce BLOB,
    ocr_ciphertext BLOB,
    source_meta_nonce BLOB,
    source_meta_ciphertext BLOB,
    source_app TEXT,
    blob_path TEXT,
    thumb_path TEXT,
    byte_size INTEGER NOT NULL,
    char_count INTEGER NOT NULL DEFAULT 0,
    image_width INTEGER,
    image_height INTEGER,
    sensitivity TEXT NOT NULL DEFAULT 'normal',
    is_pinned INTEGER NOT NULL DEFAULT 0,
    pin_order INTEGER,
    use_count INTEGER NOT NULL DEFAULT 1,
    created_at INTEGER NOT NULL,
    last_used_at INTEGER NOT NULL,
    expires_at INTEGER,
    sync_hlc TEXT,
    deleted_at INTEGER
) STRICT;

CREATE INDEX IF NOT EXISTS idx_clip_hash ON clipboard_items(content_hash) WHERE deleted_at IS NULL;
CREATE INDEX IF NOT EXISTS idx_clip_order ON clipboard_items(is_pinned DESC, pin_order ASC, last_used_at DESC) WHERE deleted_at IS NULL;
CREATE INDEX IF NOT EXISTS idx_clip_expires ON clipboard_items(expires_at) WHERE expires_at IS NOT NULL AND deleted_at IS NULL;

CREATE TABLE IF NOT EXISTS folders (
    id TEXT PRIMARY KEY,
    parent_id TEXT REFERENCES folders(id) ON DELETE CASCADE,
    name_nonce BLOB NOT NULL,
    name_ciphertext BLOB NOT NULL,
    icon TEXT,
    color TEXT,
    sort_order INTEGER NOT NULL DEFAULT 0,
    is_locked INTEGER NOT NULL DEFAULT 0,
    profile_id TEXT,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    sync_hlc TEXT,
    deleted_at INTEGER
) STRICT;

CREATE TABLE IF NOT EXISTS notes (
    id TEXT PRIMARY KEY,
    folder_id TEXT REFERENCES folders(id) ON DELETE SET NULL,
    title_nonce BLOB NOT NULL,
    title_ciphertext BLOB NOT NULL,
    meta_nonce BLOB NOT NULL,
    meta_ciphertext BLOB NOT NULL,
    category TEXT NOT NULL DEFAULT 'general',
    lock_scope TEXT NOT NULL DEFAULT 'none',
    is_pinned INTEGER NOT NULL DEFAULT 0,
    is_favorite INTEGER NOT NULL DEFAULT 0,
    use_count INTEGER NOT NULL DEFAULT 0,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    sync_hlc TEXT,
    deleted_at INTEGER
) STRICT;

CREATE TABLE IF NOT EXISTS note_blocks (
    id TEXT PRIMARY KEY,
    note_id TEXT NOT NULL REFERENCES notes(id) ON DELETE CASCADE,
    block_order INTEGER NOT NULL,
    block_type TEXT NOT NULL,
    is_locked INTEGER NOT NULL DEFAULT 0,
    key_scope TEXT NOT NULL,
    label_nonce BLOB,
    label_ciphertext BLOB,
    nonce BLOB NOT NULL,
    ciphertext BLOB NOT NULL,
    is_checked INTEGER,
    updated_at INTEGER NOT NULL,
    sync_hlc TEXT,
    deleted_at INTEGER
) STRICT;

CREATE INDEX IF NOT EXISTS idx_note_blocks_note ON note_blocks(note_id, block_order) WHERE deleted_at IS NULL;

CREATE TABLE IF NOT EXISTS totp_entries (
    id TEXT PRIMARY KEY,
    algorithm TEXT NOT NULL DEFAULT 'SHA1',
    digits INTEGER NOT NULL DEFAULT 6,
    period INTEGER NOT NULL DEFAULT 30,
    issuer_nonce BLOB NOT NULL,
    issuer_ciphertext BLOB NOT NULL,
    account_nonce BLOB NOT NULL,
    account_ciphertext BLOB NOT NULL,
    nonce BLOB NOT NULL,
    secret_ciphertext BLOB NOT NULL,
    notes_nonce BLOB,
    notes_ciphertext BLOB,
    use_count INTEGER NOT NULL DEFAULT 0,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    sync_hlc TEXT,
    deleted_at INTEGER
) STRICT;

CREATE TABLE IF NOT EXISTS paste_queues (
    id TEXT PRIMARY KEY,
    name_nonce BLOB NOT NULL,
    name_ciphertext BLOB NOT NULL,
    current_index INTEGER NOT NULL DEFAULT 0,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
) STRICT;

CREATE TABLE IF NOT EXISTS queue_items (
    id TEXT PRIMARY KEY,
    queue_id TEXT NOT NULL REFERENCES paste_queues(id) ON DELETE CASCADE,
    item_order INTEGER NOT NULL,
    key_scope TEXT NOT NULL DEFAULT 'local_dek',
    label_nonce BLOB,
    label_ciphertext BLOB,
    nonce BLOB NOT NULL,
    ciphertext BLOB NOT NULL,
    tab_after INTEGER NOT NULL DEFAULT 0
) STRICT;

CREATE TABLE IF NOT EXISTS snippets (
    id TEXT PRIMARY KEY,
    trigger_hash BLOB UNIQUE NOT NULL,
    trigger_nonce BLOB NOT NULL,
    trigger_ciphertext BLOB NOT NULL,
    expansion_nonce BLOB NOT NULL,
    expansion_ciphertext BLOB NOT NULL,
    key_scope TEXT NOT NULL DEFAULT 'local_dek',
    is_enabled INTEGER NOT NULL DEFAULT 1,
    use_count INTEGER NOT NULL DEFAULT 0,
    updated_at INTEGER NOT NULL
) STRICT;

CREATE TABLE IF NOT EXISTS profiles (
    id TEXT PRIMARY KEY,
    name_nonce BLOB NOT NULL,
    name_ciphertext BLOB NOT NULL,
    is_active INTEGER NOT NULL DEFAULT 0,
    created_at INTEGER NOT NULL
) STRICT;

CREATE TABLE IF NOT EXISTS app_rules (
    id TEXT PRIMARY KEY,
    process_name TEXT UNIQUE NOT NULL,
    rule_kind TEXT NOT NULL DEFAULT 'allow',
    paste_method TEXT NOT NULL DEFAULT 'auto',
    restore_delay_ms INTEGER,
    profile_id TEXT,
    updated_at INTEGER NOT NULL
) STRICT;

CREATE TABLE IF NOT EXISTS sync_peers (
    id TEXT PRIMARY KEY,
    name_nonce BLOB NOT NULL,
    name_ciphertext BLOB NOT NULL,
    endpoint_nonce BLOB NOT NULL,
    endpoint_ciphertext BLOB NOT NULL,
    key_nonce BLOB NOT NULL,
    key_ciphertext BLOB NOT NULL,
    last_seen_at INTEGER
) STRICT;

CREATE TABLE IF NOT EXISTS sync_oplog (
    id TEXT PRIMARY KEY,
    entity_table TEXT NOT NULL,
    entity_id TEXT NOT NULL,
    op_kind TEXT NOT NULL,
    hlc TEXT NOT NULL,
    payload_nonce BLOB NOT NULL,
    payload_ciphertext BLOB NOT NULL,
    synced_at INTEGER
) STRICT;

CREATE TABLE IF NOT EXISTS settings (
    key TEXT PRIMARY KEY,
    value_blob BLOB NOT NULL,
    updated_at INTEGER NOT NULL
) STRICT;
";

const MIGRATION_V2_SQL: &str = r"
CREATE TABLE IF NOT EXISTS context_usage_affinity (
    context_key_hash BLOB NOT NULL,
    scope_tier INTEGER NOT NULL,
    item_type TEXT NOT NULL,
    item_id TEXT NOT NULL,
    use_count INTEGER NOT NULL DEFAULT 1,
    skip_count INTEGER NOT NULL DEFAULT 0,
    last_used_at INTEGER NOT NULL,
    last_skipped_at INTEGER,
    PRIMARY KEY (context_key_hash, item_type, item_id)
) STRICT;

CREATE INDEX IF NOT EXISTS idx_ctx_affinity_hash ON context_usage_affinity(context_key_hash);
";

const MIGRATION_V3_SQL: &str = r"
DROP INDEX IF EXISTS idx_ctx_affinity_hash;
CREATE INDEX IF NOT EXISTS idx_ctx_affinity_item ON context_usage_affinity(item_type, item_id);
";

const MIGRATION_V4_SQL: &str = r"
ALTER TABLE totp_entries ADD COLUMN key_scope TEXT NOT NULL DEFAULT 'vault_dek';
CREATE INDEX IF NOT EXISTS idx_notes_folder ON notes(folder_id, is_pinned DESC, updated_at DESC) WHERE deleted_at IS NULL;
";

const MIGRATION_V5_SQL: &str = r"
ALTER TABLE clipboard_items ADD COLUMN is_locked INTEGER NOT NULL DEFAULT 0;
ALTER TABLE clipboard_items ADD COLUMN key_scope TEXT NOT NULL DEFAULT 'local_dek';
CREATE INDEX IF NOT EXISTS idx_clipboard_locked ON clipboard_items(is_locked, last_used_at DESC) WHERE deleted_at IS NULL;
";

const MIGRATION_V6_SQL: &str = r"
CREATE TABLE IF NOT EXISTS snippets (
    id TEXT PRIMARY KEY,
    trigger_hash BLOB UNIQUE NOT NULL,
    trigger_nonce BLOB NOT NULL,
    trigger_ciphertext BLOB NOT NULL,
    expansion_nonce BLOB NOT NULL,
    expansion_ciphertext BLOB NOT NULL,
    key_scope TEXT NOT NULL DEFAULT 'local_dek',
    is_enabled INTEGER NOT NULL DEFAULT 1,
    use_count INTEGER NOT NULL DEFAULT 0,
    updated_at INTEGER NOT NULL
) STRICT;

CREATE TABLE IF NOT EXISTS snippets_v6 (
    id TEXT PRIMARY KEY,
    trigger_hash BLOB NOT NULL,
    trigger_nonce BLOB NOT NULL,
    trigger_ciphertext BLOB NOT NULL,
    expansion_nonce BLOB NOT NULL,
    expansion_ciphertext BLOB NOT NULL,
    meta_nonce BLOB,
    meta_ciphertext BLOB,
    key_scope TEXT NOT NULL DEFAULT 'local_dek',
    is_locked INTEGER NOT NULL DEFAULT 0,
    is_enabled INTEGER NOT NULL DEFAULT 1,
    trigger_mode TEXT NOT NULL DEFAULT 'boundary',
    paste_mode TEXT NOT NULL DEFAULT 'auto',
    delete_mode TEXT NOT NULL DEFAULT 'auto',
    category TEXT NOT NULL DEFAULT 'general',
    profile_id TEXT,
    use_count INTEGER NOT NULL DEFAULT 0,
    updated_at INTEGER NOT NULL,
    deleted_at INTEGER
) STRICT;

INSERT INTO snippets_v6 (
    id, trigger_hash, trigger_nonce, trigger_ciphertext,
    expansion_nonce, expansion_ciphertext, key_scope,
    is_locked, is_enabled, use_count, updated_at
)
SELECT
    id, trigger_hash, trigger_nonce, trigger_ciphertext,
    expansion_nonce, expansion_ciphertext, key_scope,
    CASE WHEN key_scope = 'vault_dek' THEN 1 ELSE 0 END,
    is_enabled, use_count, updated_at
FROM snippets;

DROP TABLE snippets;
ALTER TABLE snippets_v6 RENAME TO snippets;
CREATE INDEX IF NOT EXISTS idx_snippets_active ON snippets(is_enabled, use_count DESC, updated_at DESC) WHERE deleted_at IS NULL;
CREATE INDEX IF NOT EXISTS idx_snippets_hash ON snippets(trigger_hash) WHERE deleted_at IS NULL;
";

const MIGRATION_V7_SQL: &str = r"
DROP TABLE IF EXISTS sync_oplog;
DROP TABLE IF EXISTS sync_peers;

CREATE TABLE sync_peers (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    transport_kind TEXT NOT NULL,
    endpoint_url TEXT NOT NULL,
    fallback_url TEXT,
    room_id TEXT,
    key_scope TEXT NOT NULL DEFAULT 'local_dek',
    secret_nonce BLOB,
    secret_ciphertext BLOB,
    auto_connect INTEGER NOT NULL DEFAULT 1,
    last_seen_at INTEGER,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
) STRICT;

CREATE TABLE sync_oplog (
    id TEXT PRIMARY KEY,
    peer_id TEXT,
    entity_type TEXT NOT NULL,
    entity_id TEXT NOT NULL,
    op_kind TEXT NOT NULL,
    hlc_ts TEXT NOT NULL,
    key_scope TEXT NOT NULL DEFAULT 'local_dek',
    payload_nonce BLOB NOT NULL,
    payload_ciphertext BLOB NOT NULL,
    synced INTEGER NOT NULL DEFAULT 0,
    created_at INTEGER NOT NULL
) STRICT;

CREATE INDEX IF NOT EXISTS idx_sync_oplog_pending ON sync_oplog(synced, hlc_ts ASC);
CREATE INDEX IF NOT EXISTS idx_note_blocks_hlc ON note_blocks(sync_hlc) WHERE sync_hlc IS NOT NULL;
";

const MIGRATION_V8_SQL: &str = r"
CREATE TABLE IF NOT EXISTS work_profiles (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    icon TEXT NOT NULL DEFAULT 'briefcase',
    is_builtin INTEGER NOT NULL DEFAULT 0,
    auto_apps_json TEXT NOT NULL DEFAULT '[]',
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
) STRICT;

INSERT OR IGNORE INTO work_profiles (id, name, icon, is_builtin, auto_apps_json, created_at, updated_at) VALUES
    ('all', 'Tümü', 'layers', 1, '[]', 0, 0),
    ('work', 'İş', 'briefcase', 1, '[]', 0, 0),
    ('personal', 'Kişisel', 'home', 1, '[]', 0, 0);

CREATE TABLE IF NOT EXISTS app_rules (
    id TEXT PRIMARY KEY,
    process_name TEXT UNIQUE NOT NULL,
    rule_kind TEXT NOT NULL DEFAULT 'allow',
    paste_method TEXT NOT NULL DEFAULT 'auto',
    restore_delay_ms INTEGER,
    profile_id TEXT,
    updated_at INTEGER NOT NULL
) STRICT;

ALTER TABLE app_rules ADD COLUMN note TEXT NOT NULL DEFAULT '';
ALTER TABLE notes ADD COLUMN profile_id TEXT;

CREATE INDEX IF NOT EXISTS idx_app_rules_profile ON app_rules(profile_id) WHERE profile_id IS NOT NULL;
CREATE INDEX IF NOT EXISTS idx_notes_profile ON notes(profile_id) WHERE profile_id IS NOT NULL;
";

const MIGRATION_V9_SQL: &str = r"
CREATE TABLE IF NOT EXISTS note_versions (
    id TEXT PRIMARY KEY,
    note_id TEXT NOT NULL REFERENCES notes(id) ON DELETE CASCADE,
    title_enc BLOB NOT NULL,
    blocks_json_enc BLOB NOT NULL,
    created_at INTEGER NOT NULL
) STRICT;

CREATE INDEX IF NOT EXISTS idx_note_versions_note_created
    ON note_versions(note_id, created_at DESC);

CREATE TABLE IF NOT EXISTS custom_templates (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    icon TEXT NOT NULL DEFAULT 'file-text',
    category_hint TEXT NOT NULL DEFAULT '',
    blocks_json TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
) STRICT;
";

const MIGRATION_V10_SQL: &str = r"
CREATE INDEX IF NOT EXISTS idx_clips_unpinned_retention
    ON clipboard_items(last_used_at)
    WHERE deleted_at IS NULL AND is_pinned = 0 AND is_locked = 0 AND key_scope = 'local_dek';
";

const MIGRATION_V11_SQL: &str = r"
ALTER TABLE notes ADD COLUMN sort_order INTEGER;
CREATE INDEX IF NOT EXISTS idx_notes_sort_order
    ON notes(folder_id, sort_order)
    WHERE deleted_at IS NULL;
";

const MIGRATION_V12_SQL: &str = r"
CREATE INDEX IF NOT EXISTS idx_folders_parent_id
    ON folders(parent_id, sort_order)
    WHERE deleted_at IS NULL;
";

/// Runs forward-only idempotent `STRICT` schema migrations with automatic pre-upgrade `.bak` snapshots.
pub fn run_migrations(
    conn: &mut Connection,
    db_path: &Path,
    backups_dir: &Path,
) -> PanomResult<i64> {
    run_migrations_with_steps(
        conn,
        db_path,
        backups_dir,
        CURRENT_SCHEMA_VERSION,
        &[
            (1, MIGRATION_V1_SQL),
            (2, MIGRATION_V2_SQL),
            (3, MIGRATION_V3_SQL),
            (4, MIGRATION_V4_SQL),
            (5, MIGRATION_V5_SQL),
            (6, MIGRATION_V6_SQL),
            (7, MIGRATION_V7_SQL),
            (8, MIGRATION_V8_SQL),
            (9, MIGRATION_V9_SQL),
            (10, MIGRATION_V10_SQL),
            (11, MIGRATION_V11_SQL),
            (12, MIGRATION_V12_SQL),
        ],
    )
}

pub(crate) fn run_migrations_with_steps(
    conn: &mut Connection,
    db_path: &Path,
    backups_dir: &Path,
    target_version: i64,
    steps: &[(i64, &str)],
) -> PanomResult<i64> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS schema_migrations (
            version INTEGER PRIMARY KEY,
            applied_at INTEGER NOT NULL
        ) STRICT;",
    )
    .map_err(|e| PanomError::Database(format!("schema_migrations hatası: {e}")))?;

    let applied_version: i64 = conn
        .query_row(
            "SELECT COALESCE(MAX(version), 0) FROM schema_migrations",
            [],
            |row| row.get(0),
        )
        .map_err(|e| PanomError::Database(format!("Sürüm sorgusu hatası: {e}")))?;

    if applied_version >= target_version {
        return Ok(applied_version);
    }

    if applied_version > 0 && db_path.is_file() {
        fs::create_dir_all(backups_dir)?;
        let bak_path =
            backups_dir.join(format!("pre_mig_v{applied_version}_{}.bak", now_epoch_ms()));
        conn.backup(
            rusqlite::MAIN_DB,
            &bak_path,
            None::<fn(rusqlite::backup::Progress)>,
        )
        .map_err(|e| PanomError::Database(format!("Migration öncesi yedek alınamadı: {e}")))?;
    }

    for (ver, sql) in steps {
        if *ver > applied_version && *ver <= target_version {
            let tx = conn
                .transaction()
                .map_err(|e| PanomError::Database(format!("Migration transaction hatası: {e}")))?;
            if *ver == 12 {
                let mut stmt = tx
                    .prepare("PRAGMA table_info(folders)")
                    .map_err(|e| PanomError::Database(format!("Migration v12 pragma hatası: {e}")))?;
                let has_parent_id = stmt
                    .query_map([], |row| row.get::<_, String>(1))
                    .map_err(|e| PanomError::Database(format!("Migration v12 sütun sorgusu hatası: {e}")))?
                    .filter_map(Result::ok)
                    .any(|col| col == "parent_id");
                drop(stmt);
                if !has_parent_id {
                    tx.execute(
                        "ALTER TABLE folders ADD COLUMN parent_id TEXT REFERENCES folders(id) ON DELETE CASCADE",
                        [],
                    )
                    .map_err(|e| PanomError::Database(format!("Migration v12 parent_id ekleme hatası: {e}")))?;
                }
            }
            tx.execute_batch(sql)
                .map_err(|e| PanomError::Database(format!("Migration v{ver} SQL hatası: {e}")))?;
            tx.execute(
                "INSERT INTO schema_migrations (version, applied_at) VALUES (?1, ?2)",
                rusqlite::params![ver, now_epoch_ms()],
            )
            .map_err(|e| PanomError::Database(format!("Migration kayıt hatası: {e}")))?;
            tx.commit()
                .map_err(|e| PanomError::Database(format!("Migration commit hatası: {e}")))?;
        }
    }

    Ok(target_version)
}
