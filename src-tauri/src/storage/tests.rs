use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use rusqlite::config::DbConfig;
use rusqlite::{Connection, params};
use zeroize::Zeroize;

use super::crypto::{
    PinnedKey, decrypt_field, derive_kek_argon2id, dpapi_protect, dpapi_unprotect, encrypt_field,
    generate_recovery_key, keyed_dedup_hash, parse_recovery_key,
};
use super::search::{RamSearchIndex, SearchDocKind, SearchDocScope};
use super::vault::compute_backoff_secs;
use super::{SaveClipInput, StorageConfig, StorageEngine};
use crate::error::PanomError;
use crate::paths::AppPaths;

fn test_paths(tag: &str) -> AppPaths {
    let tmp = std::env::temp_dir().join(format!("panom_faz04_{tag}_{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    AppPaths::from_root(tmp, false).expect("create test AppPaths (DPAPI)")
}

fn test_paths_portable(tag: &str) -> AppPaths {
    let tmp = std::env::temp_dir().join(format!("panom_faz04_port_{tag}_{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    AppPaths::from_root(tmp, true).expect("create portable test AppPaths")
}

#[test]
fn crypto_aad_strict_isolation_argon2id_keyed_blake3_and_recovery_work() {
    let dek = PinnedKey::generate().expect("dek");
    let aad = "panom-v1|note_blocks|row1|content|vault_dek";
    let (nonce, mut ct) = encrypt_field(&dek, aad, b"CokGizliMetin").expect("encrypt");

    assert!(
        decrypt_field(
            &dek,
            "panom-v1|note_blocks|row2|content|vault_dek",
            &nonce,
            &ct
        )
        .is_err()
    );

    let last = ct.len() - 1;
    ct[last] ^= 0xFF;
    assert!(decrypt_field(&dek, aad, &nonce, &ct).is_err());
    ct[last] ^= 0xFF;
    assert_eq!(
        decrypt_field(&dek, aad, &nonce, &ct)
            .expect("ok")
            .as_slice(),
        b"CokGizliMetin"
    );

    // Keyed BLAKE3 differs from unkeyed BLAKE3 AND separates by content_type
    let k_text = keyed_dedup_hash(&dek, "text", b"849201");
    let k_iban = keyed_dedup_hash(&dek, "iban", b"849201");
    let raw = *blake3::hash(b"849201").as_bytes();
    assert_ne!(k_text, raw);
    assert_ne!(k_text, k_iban);

    let salt = [0xAB_u8; 32];
    let kek1 = derive_kek_argon2id(b"PanomTestPass!2026", &salt).expect("argon2id");
    let kek2 = derive_kek_argon2id(b"PanomTestPass!2026", &salt).expect("argon2id 2");
    assert_eq!(kek1.as_bytes(), kek2.as_bytes());

    let (rec, rec_str) = generate_recovery_key().expect("rec");
    let parsed = parse_recovery_key(&rec_str.to_lowercase()).expect("parse rec");
    assert_eq!(rec.as_bytes(), parsed.as_bytes());

    // Caller stack buffer passed to PinnedKey::from_bytes MUST be zeroized
    let mut caller_buf = [0x5A_u8; 32];
    let pinned = PinnedKey::from_bytes(&mut caller_buf);
    assert_eq!(caller_buf, [0_u8; 32]);
    assert_eq!(pinned.as_bytes(), &[0x5A_u8; 32]);
    caller_buf.zeroize();
}

#[cfg(target_os = "windows")]
#[test]
#[allow(clippy::too_many_lines)]
fn real_dpapi_roundtrip_reopen_hydrates_clips_notes_titles_and_blobs() {
    let paths = test_paths("forensic_reopen");
    let engine = StorageEngine::open(&paths).expect("open StorageEngine");
    let diag = engine.diagnostics();
    assert!(diag.quick_check_ok);
    assert!(diag.strict_defensive_wal);
    assert_eq!(diag.schema_version, super::migrations::CURRENT_SCHEMA_VERSION);
    assert_eq!(diag.local_dek_provider, "dpapi");
    assert!(!paths.data_dir.join("portable.key").exists());

    let secret_marker = "COK_GIZLI_KELIME_123_FORENSIC";
    let note_title_marker = "KasaGizliBaslikX9";
    let clip_marker = "OZEL_PANO_ISIM_XYZ_FORENSIC";
    let large_payload = format!("BUYUK_BLOB_VERISI_{}", "Z".repeat(22 * 1024));

    let recovery = engine.setup_vault("MasterPass!2026").expect("setup vault");
    let folder_id = engine
        .create_folder("GizliKlasorIsmi", true)
        .expect("locked folder");
    assert_ne!(folder_id, "");

    let _block_id = engine
        .create_note_block(
            "note-1",
            note_title_marker,
            "secret",
            Some("GizliEtiket99"),
            secret_marker,
            true,
        )
        .expect("locked note block");

    let public_block_id = engine
        .create_note_block(
            "note-pub",
            "AcikNotBaslikAranir",
            "text",
            None,
            "AcikNotIcerik99",
            false,
        )
        .expect("public note block");
    assert_ne!(public_block_id, "");

    let saved_clip = engine
        .save_clipboard_item(&SaveClipInput {
            content: clip_marker.to_owned(),
            content_type: "text".to_owned(),
            sensitivity: "normal".to_owned(),
            source_app: Some("notepad.exe".to_owned()),
            source_title: Some("OzelPencereBasligi".to_owned()),
            source_domain: Some("ozel.bank.example".to_owned()),
            is_pinned: false,
            ..Default::default()
        })
        .expect("save clip");

    // > 16 KB item MUST route to blobs/*.enc automatically!
    let saved_large = engine
        .save_clipboard_item(&SaveClipInput {
            content: large_payload.clone(),
            content_type: "text".to_owned(),
            sensitivity: "normal".to_owned(),
            source_app: Some("code.exe".to_owned()),
            source_title: None,
            source_domain: None,
            is_pinned: true,
            ..Default::default()
        })
        .expect("save large clip to blob");

    let bak_path = engine.create_online_backup().expect("online backup");
    assert!(
        Path::new(&bak_path)
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("bak"))
    );
    assert!(Path::new(&bak_path).is_file());
    assert!(
        StorageEngine::verify_backup(Path::new(&bak_path)).expect("verify backup")
    );

    // Close and REOPEN StorageEngine -> exercises REAL dpapi_unprotect + hydrate_public_search_index!
    engine.shutdown();
    drop(engine);

    let engine2 = StorageEngine::open(&paths).expect("reopen StorageEngine via DPAPI");
    assert_eq!(engine2.diagnostics().local_dek_provider, "dpapi");
    assert_eq!(
        engine2
            .get_clipboard_item_content(&saved_clip.id)
            .expect("read small clip after reopen")
            .as_slice(),
        clip_marker.as_bytes()
    );
    assert_eq!(
        engine2
            .get_clipboard_item_content(&saved_large.id)
            .expect("read >16KB blob clip after reopen")
            .as_slice(),
        large_payload.as_bytes()
    );

    // Locked note title & block MUST fail while locked after reopen
    assert!(matches!(
        engine2.read_note_blocks("note-1"),
        Err(PanomError::VaultLocked)
    ));
    assert!(matches!(
        engine2.read_note_title("note-1"),
        Err(PanomError::VaultLocked)
    ));

    // Unlock via recovery key -> locked note title & content accessible again!
    engine2
        .unlock_vault_with_recovery(&recovery, Some("YeniMasterPass!2026"))
        .expect("recovery unlock");
    assert_eq!(
        engine2.read_note_title("note-1").expect("title unlocked"),
        note_title_marker
    );
    assert_eq!(
        engine2.read_note_blocks("note-1").expect("read block")[0].content,
        secret_marker
    );
    engine2.lock_vault();
    engine2
        .unlock_vault_with_password("YeniMasterPass!2026")
        .expect("unlock with new pw");

    // Verify large >16KB item produced a real .enc file in blobs_dir
    let blob_files: Vec<_> = fs::read_dir(&paths.blobs_dir)
        .expect("read blobs dir")
        .filter_map(Result::ok)
        .collect();
    assert!(!blob_files.is_empty(), "expected >16KB clip in blobs/");

    engine2.shutdown();
    drop(engine2);

    // Binary forensic scan across ALL DB, WAL, SHM, Backup and Blob files: ZERO plaintext leaks!
    let mut files_to_scan = vec![paths.db_file(), PathBuf::from(&bak_path)];
    let wal = PathBuf::from(format!("{}-wal", paths.db_file().display()));
    let shm = PathBuf::from(format!("{}-shm", paths.db_file().display()));
    if wal.is_file() {
        files_to_scan.push(wal);
    }
    if shm.is_file() {
        files_to_scan.push(shm);
    }
    for ent in blob_files {
        files_to_scan.push(ent.path());
    }

    let forbidden_needles = [
        secret_marker.as_bytes(),
        note_title_marker.as_bytes(),
        clip_marker.as_bytes(),
        b"GizliKlasorIsmi".as_slice(),
        b"GizliEtiket99".as_slice(),
        b"OzelPencereBasligi".as_slice(),
        b"ozel.bank.example".as_slice(),
        b"BUYUK_BLOB_VERISI_".as_slice(),
        b"AcikNotBaslikAranir".as_slice(),
    ];

    for file in &files_to_scan {
        let bytes = fs::read(file).expect("read artifact for forensic scan");
        for needle in forbidden_needles {
            let found = bytes.windows(needle.len()).any(|w| w == needle);
            assert!(
                !found,
                "FORENSIC LEAK DETECTED: '{}' found in {}",
                String::from_utf8_lossy(needle),
                file.display()
            );
        }
    }

    let raw_conn = Connection::open(paths.db_file()).expect("reopen raw");
    let _ = raw_conn.set_db_config(DbConfig::SQLITE_DBCONFIG_DEFENSIVE, true);
    let strict_err = raw_conn.execute(
        "INSERT INTO clipboard_items (id, content_type, content_hash, nonce, ciphertext, byte_size, created_at, last_used_at)
         VALUES ('x', 'text', X'00', X'00', X'00', 'not_an_integer', 1, 1)",
        [],
    );
    assert!(strict_err.is_err());
    drop(raw_conn);

    let _ = fs::remove_dir_all(&paths.root_dir);
}

#[cfg(target_os = "windows")]
#[test]
fn locked_note_title_cannot_be_decrypted_with_local_dek_and_block_order_increments() {
    let paths = test_paths("note_security");
    let engine = StorageEngine::open(&paths).expect("open");
    engine.setup_vault("SecurePass!2026").expect("setup");

    engine
        .create_note_block("n-lock", "CokGizliNotBasligi", "text", None, "B0", true)
        .expect("b0");
    engine
        .create_note_block("n-lock", "CokGizliNotBasligi", "text", None, "B1", true)
        .expect("b1");
    engine
        .create_note_block("n-lock", "CokGizliNotBasligi", "text", None, "B2", true)
        .expect("b2");

    let blocks = engine.read_note_blocks("n-lock").expect("blocks");
    assert_eq!(blocks.len(), 3);
    assert_eq!(blocks[0].block_order, 0);
    assert_eq!(blocks[1].block_order, 1);
    assert_eq!(blocks[2].block_order, 2);

    // Attempt to decrypt note title with local_dek MUST fail because locked note title uses vault_dek!
    {
        let guard = engine.inner.lock().expect("lock storage");
        let (tn, tc, scope): (Vec<u8>, Vec<u8>, String) = guard
            .conn
            .query_row(
                "SELECT title_nonce, title_ciphertext, lock_scope FROM notes WHERE id = 'n-lock'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .expect("query note");
        assert_eq!(scope, "note");
        assert!(
            decrypt_field(
                &guard.local_dek,
                "panom-v1|notes|n-lock|title|local_dek",
                &tn,
                &tc
            )
            .is_err()
        );
    }

    drop(engine);
    let _ = fs::remove_dir_all(&paths.root_dir);
}

#[cfg(target_os = "windows")]
#[test]
fn expired_secret_items_are_hidden_and_purged_cleanly() {
    let paths = test_paths("expiry");
    let engine = StorageEngine::open(&paths).expect("open");

    let secret = engine
        .save_clipboard_item(&SaveClipInput {
            content: "OTP_849201_SECRET".to_owned(),
            content_type: "otp".to_owned(),
            sensitivity: "secret".to_owned(),
            source_app: None,
            source_title: None,
            source_domain: None,
            is_pinned: false,
            ..Default::default()
        })
        .expect("save secret");

    // Force expires_at into the past
    {
        let guard = engine.inner.lock().expect("lock storage");
        guard
            .conn
            .execute(
                "UPDATE clipboard_items SET expires_at = 1 WHERE id = ?1",
                params![secret.id],
            )
            .expect("expire");
    }

    // Expired secret must NOT appear in list, diagnostics, or get_clipboard_item_content
    assert!(engine.list_clipboard_items(10).expect("list").is_empty());
    assert_eq!(engine.diagnostics().clipboard_count, 0);
    assert!(engine.get_clipboard_item_content(&secret.id).is_err());

    // Purge actually removes the row from SQLite
    assert_eq!(engine.purge_expired_items().expect("purge"), 1);

    drop(engine);
    let _ = fs::remove_dir_all(&paths.root_dir);
}

#[cfg(target_os = "windows")]
#[test]
fn disk_quota_sweep_truncates_wal_and_preserves_pinned_and_delete_works() {
    let paths = test_paths("quota_wal");
    let engine = StorageEngine::open(&paths).expect("open");

    let pinned = engine
        .save_clipboard_item(&SaveClipInput {
            content: "SABIT_ONEMLI_KAYIT".to_owned(),
            content_type: "text".to_owned(),
            sensitivity: "normal".to_owned(),
            source_app: None,
            source_title: None,
            source_domain: None,
            is_pinned: true,
            ..Default::default()
        })
        .expect("pinned");

    for i in 0..10 {
        let _ = engine
            .save_clipboard_item(&SaveClipInput {
                content: format!("Normal kayit #{i} {}", "A".repeat(4000)),
                content_type: "text".to_owned(),
                sensitivity: "normal".to_owned(),
                source_app: None,
                source_title: None,
                source_domain: None,
                is_pinned: false,
                ..Default::default()
            })
            .expect("save");
    }

    // Shrink config to minimum 32 MB and 50 items -> MUST NOT wipe pinned or loop endlessly
    let diag = engine
        .update_config(StorageConfig {
            max_history_items: 50,
            max_disk_mb: 32,
            vault_auto_lock_mins: 15,
            ..StorageConfig::default()
        })
        .expect("cfg");
    assert!(diag.clipboard_count >= 1);

    // Explicitly toggle pin & delete
    assert!(engine.set_clipboard_pinned(&pinned.id, false).expect("unpin"));
    assert!(engine.delete_clipboard_item(&pinned.id).expect("delete"));
    assert!(engine.get_clipboard_item_content(&pinned.id).is_err());

    drop(engine);
    let _ = fs::remove_dir_all(&paths.root_dir);
}

#[cfg(target_os = "windows")]
#[test]
fn turkish_multiword_and_search_kind_filter_and_combining_dot() {
    let paths = test_paths("turkish_search");
    let engine = StorageEngine::open(&paths).expect("open");

    let clip = engine
        .save_clipboard_item(&SaveClipInput {
            content: "İstanbul Şişli Elektrik Faturası TR330006100519786457841326".to_owned(),
            content_type: "iban".to_owned(),
            sensitivity: "normal".to_owned(),
            source_app: Some("chrome.exe".to_owned()),
            source_title: None,
            source_domain: None,
            is_pinned: false,
            ..Default::default()
        })
        .expect("save clip");

    // Add 15 public NoteBlocks with identical keywords to verify they NEVER starve ClipboardItem search limit!
    for i in 0..15 {
        let _ = engine
            .create_note_block(
                &format!("nb-{i}"),
                "İstanbul Fatura Şişli",
                "text",
                None,
                "İstanbul Şişli Fatura detay notu",
                false,
            )
            .expect("note");
    }

    // Non-adjacent multi-word ASCII query + combined dot uppercase I\u{0307}stanbul
    let hits1 = engine
        .search_clipboard_items("istanbul fatura", 3)
        .expect("multiword");
    assert_eq!(hits1.len(), 1);
    assert_eq!(hits1[0].id, clip.id);

    let hits2 = engine
        .search_clipboard_items("I\u{0307}stanbul Şişli", 3)
        .expect("combining dot");
    assert_eq!(hits2.len(), 1);
    assert_eq!(hits2[0].id, clip.id);

    // 500-item micro-benchmark (< 5 ms requirement)
    let mut idx = RamSearchIndex::default();
    for i in 0..500 {
        let txt = if i == 333 {
            "İstanbul Elektrik Faturası ve İş Bankası Şubesi"
        } else {
            "Rastgele günlük çalışma metni ve kopyalama öğesi"
        };
        idx.upsert(
            &format!("doc-{i}"),
            SearchDocScope::Public,
            SearchDocKind::ClipboardItem,
            txt,
        );
    }
    let t0 = Instant::now();
    let hits = idx.search("istanbul subesi", false, Some(SearchDocKind::ClipboardItem), 10);
    let elapsed_ms = t0.elapsed().as_millis();
    assert!(elapsed_ms < 5, "500-item multiword search took {elapsed_ms} ms");
    assert_eq!(hits.first().map(|h| h.id.as_str()), Some("doc-333"));

    drop(engine);
    let _ = fs::remove_dir_all(&paths.root_dir);
}

#[cfg(target_os = "windows")]
#[test]
fn vault_password_policy_backoff_change_password_rotate_recovery_and_autolock() {
    let paths = test_paths("vault_sec");
    let engine = StorageEngine::open(&paths).expect("open");

    // Password < 8 chars MUST fail
    assert!(engine.setup_vault("short").is_err());

    let old_recovery = engine.setup_vault("InitialPass!2026").expect("setup");

    // Duplicate setup MUST fail
    assert!(engine.setup_vault("AnotherPass!2026").is_err());

    // Change password
    assert!(
        engine
            .change_vault_password("WrongPass", "SecondPass!2026")
            .is_err()
    );
    engine
        .change_vault_password("InitialPass!2026", "SecondPass!2026")
        .expect("change password");

    // Rotate recovery key while unlocked -> old recovery MUST no longer work!
    let new_recovery = engine.rotate_recovery_key().expect("rotate recovery");
    assert_ne!(old_recovery, new_recovery);
    engine.lock_vault();

    assert!(engine.unlock_vault_with_recovery(&old_recovery, None).is_err());
    engine
        .unlock_vault_with_recovery(&new_recovery, None)
        .expect("new recovery works");

    // Backoff computation check
    assert_eq!(compute_backoff_secs(1), 0);
    assert_eq!(compute_backoff_secs(2), 0);
    assert_eq!(compute_backoff_secs(3), 2);
    assert_eq!(compute_backoff_secs(4), 4);
    assert_eq!(compute_backoff_secs(10), 30);

    // Auto-lock trigger check
    engine.force_expire_vault_for_test(Duration::from_secs(3600));
    assert!(engine.check_auto_lock());
    assert!(!engine.diagnostics().vault_unlocked);

    // Backup restore test
    let _ = engine
        .save_clipboard_item(&SaveClipInput {
            content: "YedekGeriYukleTest".to_owned(),
            content_type: "text".to_owned(),
            sensitivity: "normal".to_owned(),
            source_app: None,
            source_title: None,
            source_domain: None,
            is_pinned: false,
            ..Default::default()
        })
        .expect("clip");
    let bak = engine.create_online_backup().expect("bak");
    let restored = engine
        .restore_backup(Path::new(&bak))
        .expect("restore backup");
    assert!(!restored.vault_unlocked);
    assert_eq!(engine.search_clipboard_items("YedekGeriYukleTest", 5).expect("search").len(), 1);

    drop(engine);
    let _ = fs::remove_dir_all(&paths.root_dir);
}

#[cfg(target_os = "windows")]
#[test]
fn portable_mode_local_dek_keyfile_reopens_without_dpapi_and_detects_missing_keyfile() {
    let paths = test_paths_portable("portable_keyfile");
    let engine = StorageEngine::open(&paths).expect("open portable");
    assert_eq!(engine.diagnostics().local_dek_provider, "portable_keyfile");

    let key_file = paths.data_dir.join("portable.key");
    assert!(key_file.is_file());

    let clip = engine
        .save_clipboard_item(&SaveClipInput {
            content: "TasinabilirUSBTestVerisi".to_owned(),
            content_type: "text".to_owned(),
            sensitivity: "normal".to_owned(),
            source_app: None,
            source_title: None,
            source_domain: None,
            is_pinned: false,
            ..Default::default()
        })
        .expect("save clip");
    engine.shutdown();
    drop(engine);

    // Reopen works transparently with data/portable.key
    let engine2 = StorageEngine::open(&paths).expect("reopen portable");
    assert_eq!(
        engine2
            .get_clipboard_item_content(&clip.id)
            .expect("read")
            .as_slice(),
        b"TasinabilirUSBTestVerisi"
    );
    engine2.shutdown();
    drop(engine2);

    // Removing portable.key produces honest explicit error rather than silent corruption
    fs::remove_file(&key_file).expect("remove portable.key");
    let err = StorageEngine::open(&paths).err().expect("missing keyfile error");
    assert!(err.to_string().contains("portable.key"));

    let _ = fs::remove_dir_all(&paths.root_dir);
}

#[cfg(target_os = "windows")]
#[test]
fn online_backup_bundle_restores_both_db_and_large_blobs_and_rotates() {
    let paths = test_paths("backup_bundle");
    let engine = StorageEngine::open(&paths).expect("open");

    let large = format!("BACKUP_BLOB_20KB_{}", "X".repeat(20 * 1024));
    let clip = engine
        .save_clipboard_item(&SaveClipInput {
            content: large.clone(),
            content_type: "text".to_owned(),
            sensitivity: "normal".to_owned(),
            source_app: None,
            source_title: None,
            source_domain: None,
            is_pinned: false,
            ..Default::default()
        })
        .expect("save large");

    let bak = engine.create_online_backup().expect("create backup");
    let entries = engine.list_backups().expect("list backups");
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].blob_count, 1);

    // Delete live record + encrypted blob, then restore full bundle
    assert!(engine.delete_clipboard_item(&clip.id).expect("delete"));
    assert!(engine.get_clipboard_item_content(&clip.id).is_err());

    let diag = engine.restore_backup(Path::new(&bak)).expect("restore");
    assert_eq!(diag.clipboard_count, 1);
    assert_eq!(
        engine
            .get_clipboard_item_content(&clip.id)
            .expect("restored blob content")
            .as_slice(),
        large.as_bytes()
    );

    // Verify same-millisecond rapid backups create distinct files and rotate cleanly
    for _ in 0..5 {
        let _ = engine.create_online_backup().expect("create rapid extra bak");
    }
    for _ in 0..7 {
        std::thread::sleep(Duration::from_millis(2));
        let _ = engine.create_online_backup().expect("create extra bak");
    }
    let after_rot = engine.list_backups().expect("list after rotation");
    assert_eq!(after_rot.len(), 10, "expected exact 10 retained backups, got {}", after_rot.len());

    drop(engine);
    let _ = fs::remove_dir_all(&paths.root_dir);
}

#[cfg(target_os = "windows")]
#[test]
fn dpapi_protect_and_unprotect_roundtrip_and_tamper_rejection() {
    let secret = b"PanomDPAPIRoundtripSecret_2026";
    let mut wrapped = dpapi_protect(secret).expect("dpapi_protect");
    assert_ne!(wrapped.as_slice(), secret);
    let restored = dpapi_unprotect(&wrapped).expect("dpapi_unprotect");
    assert_eq!(restored.as_slice(), secret);

    let last = wrapped.len() - 1;
    wrapped[last] ^= 0x5A;
    assert!(dpapi_unprotect(&wrapped).is_err());
}

#[cfg(target_os = "windows")]
#[test]
fn portable_backup_includes_keyfile_and_restores_after_keyfile_loss() {
    let paths = test_paths_portable("port_bak_key");
    let engine = StorageEngine::open(&paths).expect("open portable");
    let clip = engine
        .save_clipboard_item(&SaveClipInput {
            content: "TasinabilirYedekAnahtarTesti".to_owned(),
            content_type: "text".to_owned(),
            sensitivity: "normal".to_owned(),
            source_app: None,
            source_title: None,
            source_domain: None,
            is_pinned: false,
            ..Default::default()
        })
        .expect("save clip");

    let bak = engine.create_online_backup().expect("create backup");
    let bak_stem = Path::new(&bak)
        .file_stem()
        .and_then(|s| s.to_str())
        .expect("stem");
    let companion_key = paths.backups_dir.join(format!("{bak_stem}.portable.key"));
    assert!(companion_key.is_file());

    // Delete live portable.key + clipboard item, then restore
    let live_key = paths.data_dir.join("portable.key");
    fs::remove_file(&live_key).expect("remove live key");
    assert!(engine.delete_clipboard_item(&clip.id).expect("delete"));

    let _ = engine.restore_backup(Path::new(&bak)).expect("restore");
    assert!(live_key.is_file());
    assert_eq!(
        engine
            .get_clipboard_item_content(&clip.id)
            .expect("decrypt after restore")
            .as_slice(),
        b"TasinabilirYedekAnahtarTesti"
    );

    drop(engine);
    let _ = fs::remove_dir_all(&paths.root_dir);
}

#[cfg(target_os = "windows")]
#[test]
fn restore_backup_rejects_unreadable_key_without_corrupting_live_db() {
    let paths_live = test_paths_portable("live_safe");
    let engine_live = StorageEngine::open(&paths_live).expect("open live");
    let live_clip = engine_live
        .save_clipboard_item(&SaveClipInput {
            content: "CanliVeriKorunmali".to_owned(),
            content_type: "text".to_owned(),
            sensitivity: "normal".to_owned(),
            source_app: None,
            source_title: None,
            source_domain: None,
            is_pinned: false,
            ..Default::default()
        })
        .expect("save live");

    // Foreign portable engine creates a backup wrapped with a different portable.key
    let paths_foreign = test_paths_portable("foreign_src");
    let engine_foreign = StorageEngine::open(&paths_foreign).expect("open foreign");
    let _ = engine_foreign
        .save_clipboard_item(&SaveClipInput {
            content: "YabanciYedek".to_owned(),
            content_type: "text".to_owned(),
            sensitivity: "normal".to_owned(),
            source_app: None,
            source_title: None,
            source_domain: None,
            is_pinned: false,
            ..Default::default()
        })
        .expect("save foreign");
    let foreign_bak = engine_foreign.create_online_backup().expect("foreign bak");
    let foreign_stem = Path::new(&foreign_bak)
        .file_stem()
        .and_then(|s| s.to_str())
        .expect("stem");
    let foreign_comp_key = paths_foreign
        .backups_dir
        .join(format!("{foreign_stem}.portable.key"));
    fs::remove_file(&foreign_comp_key).expect("strip companion key");

    // Attempting to restore incompatible foreign backup MUST fail before overwriting live DB
    assert!(engine_live.restore_backup(Path::new(&foreign_bak)).is_err());
    assert_eq!(
        engine_live
            .get_clipboard_item_content(&live_clip.id)
            .expect("live data still readable")
            .as_slice(),
        b"CanliVeriKorunmali"
    );

    drop(engine_foreign);
    drop(engine_live);
    let _ = fs::remove_dir_all(&paths_foreign.root_dir);
    let _ = fs::remove_dir_all(&paths_live.root_dir);
}

#[cfg(target_os = "windows")]
#[test]
fn restore_backup_reloads_config_and_sweeps_newer_stale_blobs() {
    let paths = test_paths("restore_cfg_blobs");
    let engine = StorageEngine::open(&paths).expect("open");
    let _ = engine
        .update_config(StorageConfig {
            max_history_items: 200,
            max_disk_mb: 256,
            vault_auto_lock_mins: 10,
            ..StorageConfig::default()
        })
        .expect("cfg 200");
    let old_clip = engine
        .save_clipboard_item(&SaveClipInput {
            content: "EskiYedekKayit".to_owned(),
            content_type: "text".to_owned(),
            sensitivity: "normal".to_owned(),
            source_app: None,
            source_title: None,
            source_domain: None,
            is_pinned: false,
            ..Default::default()
        })
        .expect("old clip");
    let bak = engine.create_online_backup().expect("bak");

    let _ = engine
        .update_config(StorageConfig {
            max_history_items: 900,
            max_disk_mb: 1024,
            vault_auto_lock_mins: 30,
            ..StorageConfig::default()
        })
        .expect("cfg 900");
    let newer_blob = engine
        .save_clipboard_item(&SaveClipInput {
            content: format!("YENI_ARTIK_BLOB_{}", "Q".repeat(20 * 1024)),
            content_type: "text".to_owned(),
            sensitivity: "normal".to_owned(),
            source_app: None,
            source_title: None,
            source_domain: None,
            is_pinned: false,
            ..Default::default()
        })
        .expect("newer blob");
    assert_eq!(
        fs::read_dir(&paths.blobs_dir)
            .expect("blobs")
            .filter_map(Result::ok)
            .count(),
        1
    );

    let diag = engine.restore_backup(Path::new(&bak)).expect("restore");
    assert_eq!(diag.config.max_history_items, 200);
    assert_eq!(diag.config.vault_auto_lock_mins, 10);
    assert!(engine.get_clipboard_item_content(&newer_blob.id).is_err());
    assert!(engine.get_clipboard_item_content(&old_clip.id).is_ok());
    assert_eq!(
        fs::read_dir(&paths.blobs_dir)
            .expect("blobs swept")
            .filter_map(Result::ok)
            .count(),
        0
    );

    drop(engine);
    let _ = fs::remove_dir_all(&paths.root_dir);
}

#[cfg(target_os = "windows")]
#[test]
fn vault_bruteforce_lockout_persists_across_restart() {
    let paths = test_paths("lockout_persist");
    let engine = StorageEngine::open(&paths).expect("open");
    let _ = engine.setup_vault("LockoutTest!2026").expect("setup");
    engine.lock_vault();

    for _ in 0..3 {
        assert!(engine.unlock_vault_with_password("WrongPass!").is_err());
    }
    engine.shutdown();
    drop(engine);

    let engine2 = StorageEngine::open(&paths).expect("reopen while locked out");
    let err = engine2
        .unlock_vault_with_password("LockoutTest!2026")
        .expect_err("must still be locked out immediately after restart");
    assert!(err.to_string().contains("bekleyin"), "unexpected err: {err}");

    drop(engine2);
    let _ = fs::remove_dir_all(&paths.root_dir);
}

#[cfg(target_os = "windows")]
#[test]
fn folders_list_masks_locked_when_vault_locked_and_delete_enforces_lock() {
    let paths = test_paths("folders_api");
    let engine = StorageEngine::open(&paths).expect("open");
    let _ = engine.setup_vault("FolderPass!2026").expect("setup");

    let pub_id = engine.create_folder("Genel", false).expect("public folder");
    let lock_id = engine
        .create_folder("BankaGirisleri", true)
        .expect("locked folder");

    let unlocked_list = engine.list_folders().expect("list unlocked");
    assert_eq!(unlocked_list.len(), 2);
    assert!(unlocked_list.iter().any(|f| f.id == pub_id && f.name == "Genel"));
    assert!(
        unlocked_list
            .iter()
            .any(|f| f.id == lock_id && f.name == "BankaGirisleri")
    );

    engine.lock_vault();
    let locked_list = engine.list_folders().expect("list while locked");
    assert_eq!(locked_list.len(), 2);
    assert!(locked_list.iter().any(|f| f.id == lock_id && f.name == "Kilitli Klasör"));
    assert!(matches!(
        engine.delete_folder(&lock_id),
        Err(PanomError::VaultLocked)
    ));

    engine
        .unlock_vault_with_password("FolderPass!2026")
        .expect("unlock");
    assert!(engine.delete_folder(&lock_id).expect("delete locked folder"));
    assert!(engine.delete_folder(&pub_id).expect("delete public folder"));
    assert!(engine.list_folders().expect("empty").is_empty());

    drop(engine);
    let _ = fs::remove_dir_all(&paths.root_dir);
}

#[test]
fn ram_search_index_500_docs_under_2mb_heap_and_5ms_query() {
    let mut idx = RamSearchIndex::default();
    for i in 0..500 {
        let txt = format!(
            "Panom İstanbul Şişli Müşteri Kaydı #{i}: Fatura Referans TR330006100519786457841326 Ödeme ve Sözleşme Detayları {}",
            "A".repeat(80)
        );
        idx.upsert(
            &format!("item-{i}"),
            SearchDocScope::Public,
            SearchDocKind::ClipboardItem,
            &txt,
        );
    }
    let heap_bytes = idx.estimated_heap_bytes();
    assert!(
        heap_bytes < 2 * 1024 * 1024,
        "RamSearchIndex heap exceeded 2 MiB: {heap_bytes} bytes"
    );

    let t0 = Instant::now();
    let hits = idx.search("istanbul sozlesme", false, Some(SearchDocKind::ClipboardItem), 10);
    let elapsed_ms = t0.elapsed().as_millis();
    assert!(elapsed_ms < 5, "500-item search took {elapsed_ms} ms");
    assert_eq!(hits.len(), 10);
}

#[test]
fn migration_upgrade_creates_verified_pre_backup_and_aborts_on_backup_failure() {
    use super::migrations::run_migrations_with_steps;
    use super::quota::verify_backup_integrity;

    let paths = test_paths("mig_upgrade");
    let db_path = paths.db_file();
    let mut conn = Connection::open(&db_path).expect("open raw");
    let v1 = run_migrations_with_steps(
        &mut conn,
        &db_path,
        &paths.backups_dir,
        1,
        &[(1, "CREATE TABLE test_v1 (id INTEGER PRIMARY KEY, val TEXT) STRICT;")],
    )
    .expect("v1 migration");
    assert_eq!(v1, 1);

    // Force failure when backups_dir points to an existing regular file -> MUST abort v1->v2!
    let blocker = paths.root_dir.join("not_a_dir");
    fs::write(&blocker, b"blocker").expect("write blocker");
    let fail_res = run_migrations_with_steps(
        &mut conn,
        &db_path,
        &blocker,
        2,
        &[
            (1, "CREATE TABLE test_v1 (id INTEGER PRIMARY KEY, val TEXT) STRICT;"),
            (2, "ALTER TABLE test_v1 ADD COLUMN extra TEXT;"),
        ],
    );
    assert!(fail_res.is_err());
    let cur_ver: i64 = conn
        .query_row("SELECT MAX(version) FROM schema_migrations", [], |r| r.get(0))
        .expect("ver still 1");
    assert_eq!(cur_ver, 1);

    // Valid backups_dir -> creates verified pre_mig_v1_*.bak and advances to v2!
    let v2 = run_migrations_with_steps(
        &mut conn,
        &db_path,
        &paths.backups_dir,
        2,
        &[
            (1, "CREATE TABLE test_v1 (id INTEGER PRIMARY KEY, val TEXT) STRICT;"),
            (2, "ALTER TABLE test_v1 ADD COLUMN extra TEXT;"),
        ],
    )
    .expect("v2 migration");
    assert_eq!(v2, 2);

    let pre_baks: Vec<PathBuf> = fs::read_dir(&paths.backups_dir)
        .expect("read backups")
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with("pre_mig_v1_"))
        })
        .collect();
    assert_eq!(pre_baks.len(), 1);
    assert!(verify_backup_integrity(&pre_baks[0]).expect("pre-migration backup valid"));

    drop(conn);
    let _ = fs::remove_dir_all(&paths.root_dir);
}

#[cfg(target_os = "windows")]
#[test]
fn reopen_excludes_masked_secrets_and_indexes_images_without_reading_png_blob() {
    use super::SaveMediaClipInput;

    let paths = test_paths("reopen_masked_img");
    {
        let engine = StorageEngine::open(&paths).expect("open 1");
        engine
            .save_clipboard_item(&SaveClipInput {
                content: "4111222233334444".to_owned(),
                content_type: "secret".to_owned(),
                sensitivity: "masked".to_owned(),
                source_app: Some("chrome.exe".to_owned()),
                source_title: None,
                source_domain: None,
                is_pinned: false,
                custom_preview: Some("•••• •••• •••• 4444".to_owned()),
                expires_in_secs: Some(60),
                local_only: true,
            })
            .expect("save masked secret");

        // Binary PNG blob containing invalid UTF-8 bytes to verify startup hydration NEVER parses image blobs as UTF-8
        let fake_png = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0xFF, 0xFE, 0x00, 0xFD];
        engine
            .save_media_clipboard_item(&SaveMediaClipInput {
                content_type: "image".to_owned(),
                payload_bytes: fake_png.clone(),
                dedup_bytes: vec![1, 2, 3, 4],
                thumb_bytes: Some(fake_png),
                preview: "Görsel · 640×480 · 1 KB".to_owned(),
                search_text: "gorsel resim image 640x480".to_owned(),
                image_width: Some(640),
                image_height: Some(480),
                source_app: Some("mspaint.exe".to_owned()),
                source_title: Some("Ekran Alıntısı".to_owned()),
                source_domain: None,
                sensitivity: "normal".to_owned(),
                expires_in_secs: None,
                local_only: false,
                is_pinned: false,
            })
            .expect("save image");
    }

    let reopened = StorageEngine::open(&paths).expect("reopen 2");
    // Masked secret MUST NOT leak into RamSearchIndex after restart!
    assert!(
        reopened
            .search_clipboard_items("4111222233334444", 10)
            .expect("search secret")
            .is_empty()
    );
    // Image MUST remain searchable by dimension & "gorsel" after restart without reading binary PNG blob!
    let img_hits = reopened
        .search_clipboard_items("gorsel 640x480 mspaint", 10)
        .expect("search image");
    assert_eq!(img_hits.len(), 1);
    assert_eq!(img_hits[0].content_type, "image");
    assert_eq!(img_hits[0].image_width, Some(640));

    drop(reopened);
    let _ = fs::remove_dir_all(&paths.root_dir);
}

#[cfg(target_os = "windows")]
#[test]
fn filtered_search_and_touch_used_count_work() {
    let paths = test_paths("filter_touch");
    let engine = StorageEngine::open(&paths).expect("open");

    let iban = engine
        .save_clipboard_item(&SaveClipInput {
            content: "Şirket Fatura TR330006100519786457841326".to_owned(),
            content_type: "iban".to_owned(),
            sensitivity: "normal".to_owned(),
            is_pinned: true,
            ..Default::default()
        })
        .expect("save iban");
    let _text = engine
        .save_clipboard_item(&SaveClipInput {
            content: "Müşteri fatura açıklaması metin".to_owned(),
            content_type: "text".to_owned(),
            sensitivity: "normal".to_owned(),
            is_pinned: false,
            ..Default::default()
        })
        .expect("save text");

    let iban_hits = engine
        .search_clipboard_items_filtered("fatura", Some("iban"), false, 10)
        .expect("iban filter search");
    assert_eq!(iban_hits.len(), 1);
    assert_eq!(iban_hits[0].id, iban.id);

    let pinned_hits = engine
        .search_clipboard_items_filtered("fatura", None, true, 10)
        .expect("pinned filter search");
    assert_eq!(pinned_hits.len(), 1);
    assert_eq!(pinned_hits[0].id, iban.id);

    assert!(engine.touch_clipboard_item_used(&iban.id).expect("touch"));
    let updated = engine
        .list_clipboard_items_filtered(Some("iban"), true, 5)
        .expect("list after touch");
    assert_eq!(updated[0].use_count, 2);

    drop(engine);
    let _ = fs::remove_dir_all(&paths.root_dir);
}

#[cfg(target_os = "windows")]
#[test]
#[allow(clippy::too_many_lines)]
fn reopen_preserves_encrypted_ocr_search_without_secret_leak() {
    use super::SaveMediaClipInput;
    use crate::ocr::{OcrEntityChip, StoredOcrPayload};

    let paths = test_paths("reopen_ocr");
    let normal_id: String;
    let secret_id: String;
    {
        let engine = StorageEngine::open(&paths).expect("open 1");
        let fake_png = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0xFF, 0x00, 0xFE];

        let (normal_sum, _) = engine
            .save_media_clipboard_item(&SaveMediaClipInput {
                content_type: "image".to_owned(),
                payload_bytes: fake_png.clone(),
                dedup_bytes: vec![11, 22, 33, 44],
                thumb_bytes: None,
                preview: "Görsel · 800×600 · 1 KB".to_owned(),
                search_text: "gorsel resim image 800x600".to_owned(),
                image_width: Some(800),
                image_height: Some(600),
                source_app: Some("browser.exe".to_owned()),
                source_title: None,
                source_domain: None,
                sensitivity: "normal".to_owned(),
                expires_in_secs: None,
                local_only: false,
                is_pinned: false,
            })
            .expect("save normal img");
        normal_id = normal_sum.id;

        engine
            .save_clipboard_ocr_result(
                &normal_id,
                &StoredOcrPayload {
                    text: "Nisan Ayı Doğalgaz Fatura Özeti\ninfo@panom.app".to_owned(),
                    table_text: "Kalem\tTutar".to_owned(),
                    single_line_text: "Nisan Ayı Doğalgaz Fatura Özeti info@panom.app".to_owned(),
                    preview: Some("Nisan Ayı Doğalgaz Fatura Özeti".to_owned()),
                    language_tag: "tr".to_owned(),
                    is_secret: false,
                    secret_kind: None,
                    entities: vec![OcrEntityChip {
                        kind: "email".to_owned(),
                        value: "info@panom.app".to_owned(),
                        label: "info@panom.app".to_owned(),
                    }],
                    encrypted_empty: false,
                    ..Default::default()
                },
            )
            .expect("save normal ocr");

        let (secret_sum, _) = engine
            .save_media_clipboard_item(&SaveMediaClipInput {
                content_type: "image".to_owned(),
                payload_bytes: fake_png,
                dedup_bytes: vec![55, 66, 77, 88],
                thumb_bytes: None,
                preview: "Görsel · 500×120 · 1 KB".to_owned(),
                search_text: "gorsel resim image 500x120".to_owned(),
                image_width: Some(500),
                image_height: Some(120),
                source_app: Some("terminal.exe".to_owned()),
                source_title: None,
                source_domain: None,
                sensitivity: "normal".to_owned(),
                expires_in_secs: None,
                local_only: false,
                is_pinned: false,
            })
            .expect("save secret img");
        secret_id = secret_sum.id;

        engine
            .save_clipboard_ocr_result(
                &secret_id,
                &StoredOcrPayload {
                    text: "SECRET_TOKEN_XYZ_998877".to_owned(),
                    table_text: "SECRET_TOKEN_XYZ_998877".to_owned(),
                    single_line_text: "SECRET_TOKEN_XYZ_998877".to_owned(),
                    preview: Some("Gizli OCR (Secret Guard)".to_owned()),
                    language_tag: "tr".to_owned(),
                    is_secret: true,
                    secret_kind: Some("apiKey".to_owned()),
                    entities: Vec::new(),
                    encrypted_empty: false,
                    ..Default::default()
                },
            )
            .expect("save secret ocr");
    }

    let reopened = StorageEngine::open(&paths).expect("reopen 2");
    let ocr_hits = reopened
        .search_clipboard_items_filtered("doğalgaz", Some("image"), false, 10)
        .expect("ocr search after reopen");
    assert_eq!(ocr_hits.len(), 1);
    assert_eq!(ocr_hits[0].id, normal_id);
    assert!(ocr_hits[0].has_ocr_text);
    assert_eq!(ocr_hits[0].ocr_entities.len(), 1);

    // Secret OCR payload MUST NOT leak into RamSearchIndex after reopen, yet encrypted payload remains decryptable on demand!
    assert!(
        reopened
            .search_clipboard_items("SECRET_TOKEN_XYZ_998877", 10)
            .expect("secret search")
            .is_empty()
    );
    let decrypted_sec = reopened
        .get_clipboard_ocr_payload(&secret_id)
        .expect("decrypt secret ocr")
        .expect("some payload");
    assert!(decrypted_sec.is_secret);
    assert_eq!(decrypted_sec.text, "SECRET_TOKEN_XYZ_998877");

    drop(reopened);
    let _ = fs::remove_dir_all(&paths.root_dir);
}

#[test]
fn migration_v3_replaces_redundant_hash_index_and_prunes_90d_orphans() {
    let paths = test_paths("mig_v3_prune");
    let engine = StorageEngine::open(&paths).expect("open storage");
    assert_eq!(engine.diagnostics().schema_version, super::migrations::CURRENT_SCHEMA_VERSION);

    {
        let g = engine.inner.lock().expect("lock");
        let old_idx: Option<String> = g
            .conn
            .query_row(
                "SELECT name FROM sqlite_master WHERE type='index' AND name='idx_ctx_affinity_hash'",
                [],
                |r| r.get(0),
            )
            .ok();
        assert!(old_idx.is_none());

        let new_idx: String = g
            .conn
            .query_row(
                "SELECT name FROM sqlite_master WHERE type='index' AND name='idx_ctx_affinity_item'",
                [],
                |r| r.get(0),
            )
            .expect("idx_ctx_affinity_item exists");
        assert_eq!(new_idx, "idx_ctx_affinity_item");

        // Insert a stale 100-day single-use row + an orphan non-existent clip row
        let stale_ts = super::now_epoch_ms().saturating_sub(100 * 86_400_000);
        g.conn
            .execute(
                "INSERT INTO context_usage_affinity
                 (context_key_hash, scope_tier, item_type, item_id, use_count, skip_count, last_used_at, last_skipped_at)
                 VALUES (X'01020304', 1, 'clipboard', 'missing-clip-id', 1, 0, ?1, NULL)",
                params![stale_ts],
            )
            .expect("insert orphan");
    }

    let _ = engine.run_quota_sweep().expect("quota sweep");
    assert_eq!(engine.count_context_affinity_rows(), 0);

    engine.shutdown();
    let _ = fs::remove_dir_all(&paths.root_dir);
}

#[test]
fn migration_v3_to_v4_adds_totp_key_scope_and_preserves_data() {
    let paths = test_paths("mig_v3_v4");
    paths.ensure_dirs().expect("dirs");
    let db_path = paths.db_file();
    {
        let conn = rusqlite::Connection::open(&db_path).expect("raw v3 sqlite");
        conn.execute_batch(
            "CREATE TABLE settings (key TEXT PRIMARY KEY, value_blob BLOB NOT NULL, updated_at INTEGER NOT NULL);
             CREATE TABLE folders (id TEXT PRIMARY KEY, name_nonce BLOB NOT NULL, name_ciphertext BLOB NOT NULL, sort_order INTEGER NOT NULL DEFAULT 0, is_locked INTEGER NOT NULL DEFAULT 0, created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL, sync_hlc TEXT, deleted_at INTEGER);
             CREATE TABLE notes (id TEXT PRIMARY KEY, folder_id TEXT, title_nonce BLOB NOT NULL, title_ciphertext BLOB NOT NULL, meta_nonce BLOB, meta_ciphertext BLOB, category TEXT NOT NULL DEFAULT 'general', lock_scope TEXT NOT NULL DEFAULT 'none', is_pinned INTEGER NOT NULL DEFAULT 0, use_count INTEGER NOT NULL DEFAULT 0, created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL, sync_hlc TEXT, deleted_at INTEGER);
             CREATE TABLE note_blocks (id TEXT PRIMARY KEY, note_id TEXT NOT NULL, block_order INTEGER NOT NULL, block_type TEXT NOT NULL DEFAULT 'text', is_locked INTEGER NOT NULL DEFAULT 0, key_scope TEXT NOT NULL DEFAULT 'local_dek', label_nonce BLOB, label_ciphertext BLOB, nonce BLOB NOT NULL, ciphertext BLOB NOT NULL, is_checked INTEGER, created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL, sync_hlc TEXT, deleted_at INTEGER);
             CREATE TABLE clipboard_items (id TEXT PRIMARY KEY, content_hash BLOB NOT NULL, content_type TEXT NOT NULL, mime_types_json TEXT, nonce BLOB NOT NULL, ciphertext BLOB NOT NULL, preview_nonce BLOB, preview_ciphertext BLOB, source_meta_nonce BLOB, source_meta_ciphertext BLOB, blob_path TEXT, thumb_path TEXT, byte_size INTEGER NOT NULL, char_count INTEGER NOT NULL, image_width INTEGER, image_height INTEGER, ocr_nonce BLOB, ocr_ciphertext BLOB, ocr_entities_json TEXT, source_app TEXT, sensitivity TEXT NOT NULL DEFAULT 'normal', is_pinned INTEGER NOT NULL DEFAULT 0, use_count INTEGER NOT NULL DEFAULT 0, expires_at INTEGER, created_at INTEGER NOT NULL, last_used_at INTEGER NOT NULL, sync_hlc TEXT, deleted_at INTEGER);
             CREATE TABLE totp_entries (id TEXT PRIMARY KEY, algorithm TEXT NOT NULL DEFAULT 'SHA1', digits INTEGER NOT NULL DEFAULT 6, period INTEGER NOT NULL DEFAULT 30, issuer_nonce BLOB NOT NULL, issuer_ciphertext BLOB NOT NULL, account_nonce BLOB NOT NULL, account_ciphertext BLOB NOT NULL, nonce BLOB NOT NULL, secret_ciphertext BLOB NOT NULL, notes_nonce BLOB, notes_ciphertext BLOB, use_count INTEGER NOT NULL DEFAULT 0, created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL, sync_hlc TEXT, deleted_at INTEGER);
             CREATE TABLE schema_migrations (version INTEGER PRIMARY KEY, applied_at INTEGER NOT NULL) STRICT;
             INSERT INTO schema_migrations VALUES (1, 1000), (2, 1000), (3, 1000);
             INSERT INTO settings VALUES ('sentinel', X'AABBCC', 1000);",
        )
        .expect("seed v3 db");
    }

    let engine = StorageEngine::open(&paths).expect("upgrade v3->v4");
    assert_eq!(engine.diagnostics().schema_version, super::migrations::CURRENT_SCHEMA_VERSION);
    {
        let g = engine.inner.lock().expect("lock");
        let sentinel: Vec<u8> = g
            .conn
            .query_row(
                "SELECT value_blob FROM settings WHERE key = 'sentinel'",
                [],
                |r| r.get(0),
            )
            .expect("sentinel preserved");
        assert_eq!(sentinel, vec![0xAA, 0xBB, 0xCC]);

        let has_col: bool = g
            .conn
            .prepare("SELECT key_scope FROM totp_entries LIMIT 0")
            .is_ok();
        assert!(has_col, "totp_entries.key_scope column must exist after v4 migration");
    }

    engine.shutdown();
    let _ = fs::remove_dir_all(&paths.root_dir);
}

#[test]
fn notes_crud_templates_reorder_todo_domains_and_vault_lock_work() {
    let paths = test_paths("notes_crud_tpl");
    let engine = StorageEngine::open(&paths).expect("open storage");

    let fld_id = engine.create_folder("İş", false).expect("folder");
    assert!(engine.update_folder(&fld_id, "Finans & Banka").expect("rename"));
    assert_eq!(engine.list_folders().expect("list folders")[0].name, "Finans & Banka");

    for tpl in ["bank_iban", "site_login", "address_invoice", "todo_checklist"] {
        let nid = engine
            .create_note_from_template(tpl, Some(&fld_id))
            .expect("create template");
        assert_ne!(nid, "");
    }

    let notes = engine.list_notes(Some(&fld_id), None, false).expect("list notes");
    assert_eq!(notes.len(), 4);

    let login_note = notes.iter().find(|n| n.category == "login").expect("site_login note");
    let login_blocks = engine.read_note_blocks(&login_note.id).expect("login blocks");
    assert_eq!(login_blocks.len(), 3);
    assert_eq!(login_blocks[0].label.as_deref(), Some("E-posta"));
    assert_eq!(login_blocks[1].block_type, "secret");
    assert_eq!(login_blocks[2].label.as_deref(), Some("2FA / Yedek Kod"));

    let todo_note = notes.iter().find(|n| n.category == "todo").expect("todo note");
    assert_eq!(todo_note.todo_total, 2);
    assert_eq!(todo_note.todo_done, 0);

    let blocks = engine.read_note_blocks(&todo_note.id).expect("read blocks");
    assert_eq!(blocks.len(), 2);
    assert!(engine.toggle_note_block_checked(&blocks[0].id, true).expect("check"));
    let updated_todo = engine
        .list_notes(Some(&fld_id), None, false)
        .expect("relist")
        .into_iter()
        .find(|n| n.id == todo_note.id)
        .expect("updated todo");
    assert_eq!(updated_todo.todo_done, 1);

    // Reorder reversed
    let rev_ids = vec![blocks[1].id.clone(), blocks[0].id.clone()];
    engine.reorder_note_blocks(&todo_note.id, &rev_ids).expect("reorder");
    let reordered = engine.read_note_blocks(&todo_note.id).expect("reordered");
    assert_eq!(reordered[0].id, blocks[1].id);

    // Pin + domain binding + vault lock enforcement
    assert!(engine.toggle_note_pin(&todo_note.id, true).expect("pin"));
    let _ = engine.setup_vault("PanomVault!2026").expect("setup vault");
    let locked_nid = engine
        .upsert_note(&super::UpsertNoteInput {
            id: None,
            folder_id: Some(fld_id.clone()),
            title: "Gizli SSH Notum".to_owned(),
            category: "login".to_owned(),
            is_locked: true,
            target_domains: vec!["github.com".to_owned()],
            tags: vec!["ssh".to_owned()],
        })
        .expect("upsert locked note");
    engine
        .create_note_block(&locked_nid, "Gizli SSH Notum", "secret", Some("Token"), "ghp_secret", true)
        .expect("locked block");

    engine.lock_vault();
    let after_lock = engine.list_notes(None, None, false).expect("list after lock");
    let locked_summary = after_lock.iter().find(|n| n.id == locked_nid).expect("summary present");
    assert!(locked_summary.is_locked);
    assert_eq!(locked_summary.title, "Kilitli Not");
    assert!(engine.read_note_blocks(&locked_nid).is_err());

    engine.unlock_vault_with_password("PanomVault!2026").expect("unlock");
    let blocks_unlocked = engine.read_note_blocks(&locked_nid).expect("read unlocked");
    assert_eq!(blocks_unlocked[0].content, "ghp_secret");

    assert!(engine.delete_note(&locked_nid).expect("delete"));

    engine.shutdown();
    let _ = fs::remove_dir_all(&paths.root_dir);
}

#[test]
fn totp_store_pre_and_post_vault_lock_and_under_3s_next_code_work() {
    let paths = test_paths("totp_store");
    let engine = StorageEngine::open(&paths).expect("open storage");

    let parsed = crate::totp::parse_totp_import_input(
        "otpauth://totp/GitHub:ali%40panom.tr?secret=GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ&issuer=GitHub",
        None,
        None,
    )
    .expect("parse uri");
    let ids = engine.import_totp_accounts(&parsed).expect("import pre-vault");
    assert_eq!(ids.len(), 1);

    let cfg = crate::totp::TotpConfig {
        clock_skew_secs: 0,
        prefer_next_code_under_3s: true,
        auto_wipe_secs: 30,
    };
    // unix_secs = 28 -> remaining_secs = 2 <= 3 -> prefer_next_code_under_3s picks next_code!
    let live_at_28 = engine.list_totp_live(&cfg, 28).expect("live at 28");
    assert_eq!(live_at_28.len(), 1);
    assert!(!live_at_28[0].is_locked);
    assert_eq!(live_at_28[0].remaining_secs, 2);
    let (pasted_code, issuer) = engine.get_totp_paste_code(&ids[0], &cfg, 28).expect("paste code");
    assert_eq!(issuer, "GitHub");
    assert_eq!(*pasted_code, live_at_28[0].next_code);

    // Setup Vault -> existing pre-vault local_dek + post-vault vault_dek both lock when Vault is locked!
    let _ = engine.setup_vault("PanomTotpVault!26").expect("setup vault");
    let parsed2 = crate::totp::parse_totp_import_input(
        "otpauth://totp/Cloudflare:sec%40panom.tr?secret=JBSWY3DPEHPK3PXP&issuer=Cloudflare",
        None,
        None,
    )
    .expect("parse uri 2");
    let ids2 = engine.import_totp_accounts(&parsed2).expect("import post-vault");
    assert_eq!(ids2.len(), 1);

    engine.lock_vault();
    let locked_list = engine.list_totp_live(&cfg, 28).expect("locked list");
    assert_eq!(locked_list.len(), 2);
    assert!(locked_list.iter().all(|e| e.is_locked && e.code == "••••••"));
    assert!(engine.get_totp_paste_code(&ids2[0], &cfg, 28).is_err());

    engine.unlock_vault_with_password("PanomTotpVault!26").expect("unlock");
    let unlocked = engine.list_totp_live(&cfg, 28).expect("unlocked");
    assert!(unlocked.iter().all(|e| !e.is_locked));
    assert!(engine.delete_totp_entry(&ids[0]).expect("delete totp"));

    engine.shutdown();
    let _ = fs::remove_dir_all(&paths.root_dir);
}

#[test]
fn unified_search_v2_operators_and_fuzzy_typo_matching_work() {
    let paths = test_paths("unified_search_v2");
    let engine = StorageEngine::open(&paths).expect("open storage");

    engine
        .save_clipboard_item(&SaveClipInput {
            content: "TR330006100519786457841326".to_owned(),
            content_type: "iban".to_owned(),
            sensitivity: "normal".to_owned(),
            source_app: Some("chrome.exe".to_owned()),
            source_title: Some("Garanti Bankacılık".to_owned()),
            source_domain: Some("garantibbva.com.tr".to_owned()),
            is_pinned: true,
            ..Default::default()
        })
        .expect("save iban clip");

    let nid = engine
        .upsert_note(&super::UpsertNoteInput {
            id: None,
            folder_id: None,
            title: "İstanbul Fatura Kalemi".to_owned(),
            category: "bank".to_owned(),
            is_locked: false,
            target_domains: vec!["garantibbva.com.tr".to_owned()],
            tags: vec!["fatura".to_owned()],
        })
        .expect("note");
    engine
        .create_note_block(&nid, "İstanbul Fatura Kalemi", "todo", Some("Kontrol"), "Faturayı yatır", false)
        .expect("todo block");

    let totp_acc = crate::totp::parse_totp_import_input(
        "otpauth://totp/Garanti:kurumsal%40panom.tr?secret=JBSWY3DPEHPK3PXP&issuer=Garanti",
        None,
        None,
    )
    .expect("totp");
    engine.import_totp_accounts(&totp_acc).expect("import totp");

    let cfg = crate::totp::TotpConfig::default();

    // Operator `#iban is:pinned @garanti`
    let r_iban = engine
        .unified_search("#iban is:pinned @garanti", &cfg, 1_700_000_000, 10)
        .expect("search iban");
    assert_eq!(r_iban.clips.len(), 1);
    assert!(r_iban.notes.is_empty());

    // Operator `#not is:todo @garanti`
    let r_not = engine
        .unified_search("#not is:todo @garanti", &cfg, 1_700_000_000, 10)
        .expect("search not");
    assert_eq!(r_not.notes.len(), 1);
    assert!(r_not.clips.is_empty());

    // Operator `#2fa`
    let r_2fa = engine
        .unified_search("#2fa garanti", &cfg, 1_700_000_000, 10)
        .expect("search 2fa");
    assert_eq!(r_2fa.totp.len(), 1);

    // Fuzzy typo matching: `garntibbva` or `istanbl fatrua`
    let r_fuzzy = engine
        .unified_search("fatura", &cfg, 1_700_000_000, 10)
        .expect("search exact");
    assert_eq!(r_fuzzy.notes.len(), 1);
    let r_typo = engine
        .unified_search("fatrua", &cfg, 1_700_000_000, 10)
        .expect("search fuzzy typo");
    assert_eq!(r_typo.notes.len(), 1);

    engine.shutdown();
    let _ = fs::remove_dir_all(&paths.root_dir);
}

#[test]
fn vault_locked_guards_note_mutations_and_masks_secret_preview_and_ram_index() {
    let paths = test_paths("f8_vault_note_guards");
    let engine = StorageEngine::open(&paths).expect("open");
    engine.setup_vault("PanomNoteGuard!26").expect("setup");

    let secret_nid = engine
        .upsert_note(&super::UpsertNoteInput {
            id: None,
            folder_id: None,
            title: "Üretim Gizli Notu".to_owned(),
            category: "login".to_owned(),
            is_locked: false,
            target_domains: vec!["github.com".to_owned()],
            tags: vec!["secret".to_owned()],
        })
        .expect("secret note");
    engine
        .create_note_block(
            &secret_nid,
            "Üretim Gizli Notu",
            "secret",
            Some("API Key"),
            "SuperSecretToken999!",
            false,
        )
        .expect("secret block");

    let summaries = engine
        .list_notes(None, None, false)
        .expect("list notes");
    let s = summaries.iter().find(|n| n.id == secret_nid).expect("find note");
    assert!(s.has_secret_block);
    assert!(!s.preview.contains("SuperSecretToken999!"));

    let cfg = crate::totp::TotpConfig::default();
    let leaked = engine
        .unified_search("SuperSecretToken999", &cfg, 1_700_000_000, 10)
        .expect("search secret plaintext");
    assert!(leaked.notes.is_empty());

    let locked_nid = engine
        .upsert_note(&super::UpsertNoteInput {
            id: None,
            folder_id: None,
            title: "Kilitli Kasa Notu".to_owned(),
            category: "bank".to_owned(),
            is_locked: true,
            target_domains: vec!["garanti.com.tr".to_owned()],
            tags: vec![],
        })
        .expect("locked note");
    let block_id = engine
        .create_note_block(
            &locked_nid,
            "Kilitli Kasa Notu",
            "todo",
            Some("Gizli Madde"),
            "Kasa içi metin",
            true,
        )
        .expect("locked block");

    engine.lock_vault();

    let locked_summaries = engine
        .list_notes(None, None, false)
        .expect("list locked");
    let ls = locked_summaries
        .iter()
        .find(|n| n.id == locked_nid)
        .expect("find locked summary");
    assert!(ls.needs_unlock);
    assert!(!ls.preview.contains("Kasa içi metin"));

    assert!(matches!(
        engine.upsert_note(&super::UpsertNoteInput {
            id: Some(locked_nid.clone()),
            folder_id: None,
            title: "Dışarıdan Değiştirildi".to_owned(),
            category: "bank".to_owned(),
            is_locked: false,
            target_domains: vec![],
            tags: vec![],
        }),
        Err(PanomError::VaultLocked)
    ));
    assert!(matches!(
        engine.toggle_note_pin(&locked_nid, true),
        Err(PanomError::VaultLocked)
    ));
    assert!(matches!(
        engine.reorder_note_blocks(&locked_nid, std::slice::from_ref(&block_id)),
        Err(PanomError::VaultLocked)
    ));
    assert!(matches!(
        engine.toggle_note_block_checked(&block_id, true),
        Err(PanomError::VaultLocked)
    ));
    assert!(matches!(
        engine.create_note_block(&locked_nid, "X", "text", None, "Bypass", false),
        Err(PanomError::VaultLocked)
    ));

    engine.shutdown();
    let _ = fs::remove_dir_all(&paths.root_dir);
}

#[test]
fn passive_note_and_totp_reads_do_not_extend_vault_auto_lock_timer() {
    let paths = test_paths("f8_passive_timer");
    let engine = StorageEngine::open(&paths).expect("open");
    engine.setup_vault("PanomTimer!26").expect("setup");
    let old_instant = Instant::now()
        .checked_sub(Duration::from_secs(75))
        .unwrap_or_else(Instant::now);
    {
        let mut guard = engine
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.vault_last_activity = Some(old_instant);
    }

    let _ = engine.list_notes(None, None, false).expect("list notes");
    let _ = engine
        .list_totp_live(&crate::totp::TotpConfig::default(), 1_700_000_000)
        .expect("list totp");

    let guard = engine
        .inner
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    assert_eq!(guard.vault_last_activity, Some(old_instant));
    drop(guard);

    engine.shutdown();
    let _ = fs::remove_dir_all(&paths.root_dir);
}

#[test]
fn setup_vault_migrates_local_totp_and_import_dedups_transactionally() {
    let paths = test_paths("f8_totp_migrate");
    let engine = StorageEngine::open(&paths).expect("open");

    let batch1 = crate::totp::parse_totp_import_input(
        "otpauth://totp/GitHub:ali@panom.tr?secret=JBSWY3DPEHPK3PXP&issuer=GitHub",
        None,
        None,
    )
    .expect("parse1");
    let inserted1 = engine.import_totp_accounts(&batch1).expect("import1");
    assert_eq!(inserted1.len(), 1);

    let batch2 = crate::totp::parse_totp_import_input(
        "otpauth://totp/GitHub:ali@panom.tr?secret=JBSWY3DPEHPK3PXP&issuer=GitHub\n\
         otpauth://totp/Garanti:kurumsal@panom.tr?secret=GEZDGNBVGY3TQOJQ&issuer=Garanti",
        None,
        None,
    )
    .expect("parse2");
    let inserted2 = engine.import_totp_accounts(&batch2).expect("import2");
    assert_eq!(inserted2.len(), 1);

    // Setup vault migrates local TOTP entries to AES-GCM-SIV vault scope
    engine.setup_vault("PanomMigrateTotp!26").expect("setup vault");
    engine.lock_vault();

    let cfg = crate::totp::TotpConfig::default();
    let locked_entries = engine.list_totp_live(&cfg, 1_700_000_000).expect("locked");
    assert_eq!(locked_entries.len(), 2);
    assert!(locked_entries.iter().all(|e| e.is_locked && e.code == "••••••"));

    engine
        .unlock_vault_with_password("PanomMigrateTotp!26")
        .expect("unlock");
    let unlocked = engine.list_totp_live(&cfg, 1_700_000_000).expect("unlocked");
    assert_eq!(unlocked.len(), 2);
    assert!(unlocked.iter().all(|e| !e.is_locked && e.code.len() == 6));

    engine.shutdown();
    let _ = fs::remove_dir_all(&paths.root_dir);
}

#[test]
fn startup_hydrates_note_search_index_and_unified_search_iban_secret_filters_work() {
    let paths = test_paths("f8_startup_hydrate");
    {
        let engine = StorageEngine::open(&paths).expect("open1");
        let iban_nid = engine
            .upsert_note(&super::UpsertNoteInput {
                id: None,
                folder_id: None,
                title: "Banka IBAN Paketim".to_owned(),
                category: "iban".to_owned(),
                is_locked: false,
                target_domains: vec!["ziraatbank.com.tr".to_owned()],
                tags: vec!["banka".to_owned()],
            })
            .expect("iban note");
        engine
            .create_note_block(
                &iban_nid,
                "Banka IBAN Paketim",
                "iban",
                Some("IBAN"),
                "TR330006100519786457841326",
                false,
            )
            .expect("iban block");

        let sec_nid = engine
            .upsert_note(&super::UpsertNoteInput {
                id: None,
                folder_id: None,
                title: "Sunucu Parolası".to_owned(),
                category: "login".to_owned(),
                is_locked: false,
                target_domains: vec![],
                tags: vec![],
            })
            .expect("sec note");
        engine
            .create_note_block(
                &sec_nid,
                "Sunucu Parolası",
                "secret",
                Some("Parola"),
                "TopSecretPass!1",
                false,
            )
            .expect("sec block");
        engine.shutdown();
    }

    let engine2 = StorageEngine::open(&paths).expect("reopen");
    let cfg = crate::totp::TotpConfig::default();
    let r_iban = engine2
        .unified_search("#iban ziraat", &cfg, 1_700_000_000, 10)
        .expect("iban search after restart");
    assert_eq!(r_iban.notes.len(), 1);
    assert_eq!(r_iban.notes[0].title, "Banka IBAN Paketim");

    let r_secret = engine2
        .unified_search("is:secret", &cfg, 1_700_000_000, 10)
        .expect("secret search");
    assert_eq!(r_secret.notes.len(), 1);
    assert!(r_secret.notes[0].has_secret_block);
    assert!(!r_secret.notes[0].preview.contains("TopSecretPass!1"));

    engine2.shutdown();
    let _ = fs::remove_dir_all(&paths.root_dir);
}

#[test]
fn migration_v4_to_v5_adds_clipboard_vault_columns_and_preserves_data() {
    let paths = test_paths("mig_v4_v5");
    paths.ensure_dirs().expect("dirs");
    let db_path = paths.db_file();
    {
        let conn = rusqlite::Connection::open(&db_path).expect("raw v4 sqlite");
        conn.execute_batch(
            "CREATE TABLE settings (key TEXT PRIMARY KEY, value_blob BLOB NOT NULL, updated_at INTEGER NOT NULL);
             CREATE TABLE folders (id TEXT PRIMARY KEY, name_nonce BLOB NOT NULL, name_ciphertext BLOB NOT NULL, sort_order INTEGER NOT NULL DEFAULT 0, is_locked INTEGER NOT NULL DEFAULT 0, created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL, sync_hlc TEXT, deleted_at INTEGER);
             CREATE TABLE notes (id TEXT PRIMARY KEY, folder_id TEXT, title_nonce BLOB NOT NULL, title_ciphertext BLOB NOT NULL, meta_nonce BLOB, meta_ciphertext BLOB, category TEXT NOT NULL DEFAULT 'general', lock_scope TEXT NOT NULL DEFAULT 'none', is_pinned INTEGER NOT NULL DEFAULT 0, use_count INTEGER NOT NULL DEFAULT 0, created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL, sync_hlc TEXT, deleted_at INTEGER);
             CREATE TABLE note_blocks (id TEXT PRIMARY KEY, note_id TEXT NOT NULL, block_order INTEGER NOT NULL, block_type TEXT NOT NULL DEFAULT 'text', is_locked INTEGER NOT NULL DEFAULT 0, key_scope TEXT NOT NULL DEFAULT 'local_dek', label_nonce BLOB, label_ciphertext BLOB, nonce BLOB NOT NULL, ciphertext BLOB NOT NULL, is_checked INTEGER, created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL, sync_hlc TEXT, deleted_at INTEGER);
             CREATE TABLE clipboard_items (id TEXT PRIMARY KEY, content_hash BLOB NOT NULL, content_type TEXT NOT NULL, mime_types_json TEXT, nonce BLOB NOT NULL, ciphertext BLOB NOT NULL, preview_nonce BLOB, preview_ciphertext BLOB, source_meta_nonce BLOB, source_meta_ciphertext BLOB, blob_path TEXT, thumb_path TEXT, byte_size INTEGER NOT NULL, char_count INTEGER NOT NULL, image_width INTEGER, image_height INTEGER, ocr_nonce BLOB, ocr_ciphertext BLOB, ocr_entities_json TEXT, source_app TEXT, sensitivity TEXT NOT NULL DEFAULT 'normal', is_pinned INTEGER NOT NULL DEFAULT 0, use_count INTEGER NOT NULL DEFAULT 0, expires_at INTEGER, created_at INTEGER NOT NULL, last_used_at INTEGER NOT NULL, sync_hlc TEXT, deleted_at INTEGER);
             CREATE TABLE totp_entries (id TEXT PRIMARY KEY, algorithm TEXT NOT NULL DEFAULT 'SHA1', digits INTEGER NOT NULL DEFAULT 6, period INTEGER NOT NULL DEFAULT 30, issuer_nonce BLOB NOT NULL, issuer_ciphertext BLOB NOT NULL, account_nonce BLOB NOT NULL, account_ciphertext BLOB NOT NULL, nonce BLOB NOT NULL, secret_ciphertext BLOB NOT NULL, notes_nonce BLOB, notes_ciphertext BLOB, use_count INTEGER NOT NULL DEFAULT 0, created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL, sync_hlc TEXT, deleted_at INTEGER, key_scope TEXT NOT NULL DEFAULT 'vault_dek');
             CREATE TABLE context_usage_affinity (context_key_hash BLOB NOT NULL, scope_tier INTEGER NOT NULL, item_type TEXT NOT NULL, item_id TEXT NOT NULL, use_count INTEGER NOT NULL DEFAULT 0, skip_count INTEGER NOT NULL DEFAULT 0, last_used_at INTEGER NOT NULL, last_skipped_at INTEGER, PRIMARY KEY (context_key_hash, scope_tier, item_type, item_id));
             CREATE TABLE schema_migrations (version INTEGER PRIMARY KEY, applied_at INTEGER NOT NULL) STRICT;
             INSERT INTO schema_migrations VALUES (1, 1000), (2, 1000), (3, 1000), (4, 1000);
             INSERT INTO settings VALUES ('sentinel_v5', X'112233', 1000);",
        )
        .expect("seed v4 db");
    }

    let engine = StorageEngine::open(&paths).expect("upgrade v4->v5");
    assert_eq!(engine.diagnostics().schema_version, super::migrations::CURRENT_SCHEMA_VERSION);
    let backups = paths
        .backups_dir
        .read_dir()
        .expect("backups dir")
        .filter_map(Result::ok)
        .filter(|e| e.file_name().to_string_lossy().starts_with("pre_mig_v4_"))
        .count();
    assert_eq!(backups, 1, "v4->v5 migration must create a pre-upgrade .bak");

    {
        let g = engine.inner.lock().expect("lock");
        let sentinel: Vec<u8> = g
            .conn
            .query_row(
                "SELECT value_blob FROM settings WHERE key = 'sentinel_v5'",
                [],
                |r| r.get(0),
            )
            .expect("sentinel preserved");
        assert_eq!(sentinel, vec![0x11, 0x22, 0x33]);
        let col_count: i64 = g
            .conn
            .query_row(
                "SELECT COUNT(*) FROM pragma_table_info('clipboard_items') WHERE name IN ('is_locked', 'key_scope')",
                [],
                |r| r.get(0),
            )
            .expect("columns exist");
        assert_eq!(col_count, 2);
    }

    engine.shutdown();
    let _ = fs::remove_dir_all(&paths.root_dir);
}

#[test]
fn locked_folder_inheritance_and_atomic_folder_note_all_blocks_rekeying() {
    let paths = test_paths("f10_3plus1_notes");
    let engine = StorageEngine::open(&paths).expect("open");
    engine.setup_vault("Panom3Plus1!26").expect("setup vault");

    // 1. Locked folder enforces inheritance even if `is_locked = false` passed to `upsert_note`
    let fid = engine
        .create_folder("GizliMusteriler", true)
        .expect("locked folder");
    let nid = engine
        .upsert_note(&super::UpsertNoteInput {
            id: None,
            folder_id: Some(fid.clone()),
            title: "MirasAlinanNot".to_owned(),
            category: "login".to_owned(),
            is_locked: false,
            target_domains: vec![],
            tags: vec![],
        })
        .expect("inherited note");
    let bid = engine
        .create_note_block(
            &nid,
            "MirasAlinanNot",
            "text",
            Some("Not"),
            "GizliSifrePayload99",
            false,
        )
        .expect("inherited block");

    engine.lock_vault();
    let notes_locked = engine.list_notes(Some(&fid), None, false).expect("list locked");
    assert_eq!(notes_locked.len(), 1);
    assert!(notes_locked[0].is_locked);
    assert!(notes_locked[0].needs_unlock);
    assert_eq!(notes_locked[0].title, "Kilitli Not");
    assert!(engine.read_note_blocks(&nid).is_err());

    // 2. Unlock folder -> note & all blocks atomically re-keyed to local_dek
    engine
        .unlock_vault_with_password("Panom3Plus1!26")
        .expect("unlock");
    let rekeyed = engine.set_folder_locked(&fid, false).expect("unlock folder");
    assert_eq!(rekeyed, 1);

    engine.lock_vault();
    let notes_public = engine.list_notes(Some(&fid), None, false).expect("list public");
    assert!(!notes_public[0].is_locked);
    assert_eq!(notes_public[0].title, "MirasAlinanNot");
    let blocks_public = engine.read_note_blocks(&nid).expect("blocks readable");
    assert_eq!(blocks_public[0].id, bid);
    assert!(!blocks_public[0].is_locked);
    assert_eq!(blocks_public[0].content, "GizliSifrePayload99");

    // 3. Re-lock at block level ("Tümünü Kilitle"), then note level ("set_note_locked")
    engine
        .unlock_vault_with_password("Panom3Plus1!26")
        .expect("unlock");
    let blk_cnt = engine
        .set_note_all_blocks_locked(&nid, true)
        .expect("lock all blocks");
    assert_eq!(blk_cnt, 1);
    let counts = engine.vault_protection_counts();
    assert_eq!(counts.locked_blocks, 1);
    assert_eq!(counts.locked_notes, 0);

    let note_cnt = engine.set_note_locked(&nid, true).expect("lock note");
    assert_eq!(note_cnt, 1);
    let counts2 = engine.vault_protection_counts();
    assert_eq!(counts2.locked_notes, 1);

    engine.shutdown();
    let _ = fs::remove_dir_all(&paths.root_dir);
}

#[test]
fn clipboard_item_vault_lock_rekeys_blob_and_masks_while_locked() {
    let paths = test_paths("f10_clip_vault");
    let engine = StorageEngine::open(&paths).expect("open");
    engine.setup_vault("PanomClipVault!26").expect("setup vault");

    let big_secret = format!("BIG_CLIP_VAULT_{}", "Q".repeat(24 * 1024));
    let saved = engine
        .save_clipboard_item(&SaveClipInput {
            content: big_secret.clone(),
            content_type: "text".to_owned(),
            sensitivity: "normal".to_owned(),
            source_app: Some("Code.exe".to_owned()),
            source_title: Some("prod.env".to_owned()),
            source_domain: Some("internal.corp".to_owned()),
            is_pinned: false,
            custom_preview: None,
            expires_in_secs: None,
            local_only: false,
        })
        .expect("save big clip");
    assert!(!saved.is_locked);

    assert!(
        engine
            .set_clipboard_item_locked(&saved.id, true)
            .expect("lock clip in vault")
    );
    let counts = engine.vault_protection_counts();
    assert_eq!(counts.locked_clips, 1);

    // Searchable while vault unlocked
    let hits_unlocked = engine
        .search_clipboard_items("BIG_CLIP_VAULT", 10)
        .expect("search unlocked");
    assert_eq!(hits_unlocked.len(), 1);
    assert!(hits_unlocked[0].is_locked);
    assert!(!hits_unlocked[0].needs_unlock);

    // Lock vault -> masked summary, VaultLocked on content, zero public search leak
    engine.lock_vault();
    let hits_locked = engine
        .search_clipboard_items("BIG_CLIP_VAULT", 10)
        .expect("search locked");
    assert!(hits_locked.is_empty());
    let list_locked = engine.list_clipboard_items(10).expect("list locked");
    assert_eq!(list_locked.len(), 1);
    assert!(list_locked[0].is_locked);
    assert!(list_locked[0].needs_unlock);
    assert_eq!(list_locked[0].preview, "🔒 •••••••• (Kasa Kilitli)");
    assert!(list_locked[0].source_domain.is_none());
    assert!(engine.get_clipboard_item_content(&saved.id).is_err());

    // Unlock -> full blob decrypts and can be moved back to local_dek
    engine
        .unlock_vault_with_password("PanomClipVault!26")
        .expect("unlock");
    let raw = engine
        .get_clipboard_item_content(&saved.id)
        .expect("read unlocked vault blob");
    assert_eq!(String::from_utf8_lossy(&raw), big_secret);
    assert!(
        engine
            .set_clipboard_item_locked(&saved.id, false)
            .expect("unlock clip")
    );
    engine.lock_vault();
    let restored = engine
        .get_clipboard_item_content(&saved.id)
        .expect("read unlocked clip after lock");
    assert_eq!(String::from_utf8_lossy(&restored), big_secret);

    engine.shutdown();
    let _ = fs::remove_dir_all(&paths.root_dir);
}

#[test]
fn hybrid_system_idle_auto_lock_and_hello_require_unlocked_vault() {
    let paths = test_paths("f10_idle_hello");
    let engine = StorageEngine::open(&paths).expect("open");
    engine.setup_vault("PanomHybrid!26").expect("setup");

    // 1. OS idle shorter than limit -> stays unlocked
    assert!(!engine.check_auto_lock_with_system_idle(Some(30)));
    assert!(engine.diagnostics().vault_unlocked);

    // 2. OS idle >= limit (15m = 900s) -> auto-locks immediately even if internal activity was recent!
    assert!(engine.check_auto_lock_with_system_idle(Some(905)));
    assert!(!engine.diagnostics().vault_unlocked);

    // 3. Re-unlock -> verify disable_windows_hello fails cleanly when locked, succeeds when unlocked
    assert!(engine.disable_windows_hello().is_err());
    engine
        .unlock_vault_with_password("PanomHybrid!26")
        .expect("unlock");
    assert!(engine.disable_windows_hello().is_ok());
    assert!(engine.windows_hello_backing().is_none());

    engine.shutdown();
    let _ = fs::remove_dir_all(&paths.root_dir);
}

#[test]
fn audit_fixes_parent_lock_inheritance_and_ocr_filter() {
    let paths = test_paths("f10_audit_parent_ocr");
    let engine = StorageEngine::open(&paths).expect("open");
    engine.setup_vault("PanomAudit10!26").expect("setup vault");

    let locked_folder_id = engine
        .create_folder("AuditGizliKlasor", true)
        .expect("create locked folder");
    let child_note_id = engine
        .upsert_note(&super::UpsertNoteInput {
            id: None,
            folder_id: Some(locked_folder_id),
            title: "AuditChildGizliNot".to_owned(),
            category: "bank".to_owned(),
            is_locked: false,
            target_domains: vec!["audit.example".to_owned()],
            tags: vec!["audit".to_owned()],
        })
        .expect("create child note in locked folder");
    let child_block_id = engine
        .create_note_block(
            &child_note_id,
            "AuditChildGizliNot",
            "todo",
            Some("AuditGizliMadde"),
            "Gizli icerik metni",
            false,
        )
        .expect("create child block");

    assert!(engine.set_note_locked(&child_note_id, false).is_err());
    assert!(
        engine
            .update_note_block(&super::UpdateNoteBlockInput {
                block_id: child_block_id,
                block_type: "todo".to_owned(),
                label: Some("AuditGizliMadde".to_owned()),
                content: "Gizli icerik metni".to_owned(),
                is_locked: false,
                is_checked: None,
            })
            .is_ok()
    );

    let img_clip = engine
        .save_clipboard_item(&SaveClipInput {
            content: "[image] audit".to_owned(),
            content_type: "image".to_owned(),
            sensitivity: "normal".to_owned(),
            source_app: Some("mspaint.exe".to_owned()),
            source_title: None,
            source_domain: None,
            is_pinned: false,
            custom_preview: None,
            expires_in_secs: None,
            local_only: false,
        })
        .expect("save image clip");
    assert!(
        engine
            .list_pending_ocr_image_ids(20)
            .expect("pending ocr before lock")
            .contains(&img_clip.id)
    );
    assert!(
        engine
            .set_clipboard_item_locked(&img_clip.id, true)
            .expect("lock image clip")
    );
    assert!(
        !engine
            .list_pending_ocr_image_ids(20)
            .expect("pending ocr after lock")
            .contains(&img_clip.id)
    );

    engine.shutdown();
    let _ = fs::remove_dir_all(&paths.root_dir);
}

#[test]
fn audit_fixes_hello_reauth_and_locked_search_masks() {
    let paths = test_paths("f10_audit_hello_masks");
    let engine = StorageEngine::open(&paths).expect("open");
    engine.setup_vault("PanomAudit10!26").expect("setup vault");

    let locked_nid = engine
        .upsert_note(&super::UpsertNoteInput {
            id: None,
            folder_id: None,
            title: "AuditLockedNoteTitle".to_owned(),
            category: "bank".to_owned(),
            is_locked: true,
            target_domains: vec![],
            tags: vec![],
        })
        .expect("create locked note");
    engine
        .create_note_block(
            &locked_nid,
            "AuditLockedNoteTitle",
            "secret",
            Some("Key"),
            "Secret999",
            true,
        )
        .expect("create locked block");

    engine.force_expire_hello_for_test(Duration::from_secs(10));
    assert!(!engine.check_hello_reauth_ttl(1800));
    assert!(engine.diagnostics().vault_unlocked);
    assert!(engine.lock_if_unlocked_via_hello());
    assert!(!engine.diagnostics().vault_unlocked);

    engine
        .unlock_vault_with_password("PanomAudit10!26")
        .expect("re-unlock");
    engine.force_expire_hello_for_test(Duration::from_secs(1805));
    assert!(engine.check_hello_reauth_ttl(1800));
    assert!(!engine.diagnostics().vault_unlocked);

    let unmasked = engine.diagnostics_masked(false);
    assert!(unmasked.locked_blocks_count > 0);
    let masked = engine.diagnostics_masked(true);
    assert_eq!(masked.locked_blocks_count, 0);
    assert_eq!(masked.ram_vault_docs, 0);

    assert!(matches!(
        engine.read_note_blocks(&locked_nid),
        Err(PanomError::VaultLocked)
    ));
    let cfg = crate::totp::TotpConfig::default();
    let leaked_notes = engine
        .unified_search("AuditLockedNoteTitle", &cfg, 1_700_000_000, 10)
        .expect("search locked note");
    assert!(leaked_notes.notes.is_empty());

    engine.shutdown();
    let _ = fs::remove_dir_all(&paths.root_dir);
}

#[test]
fn f10_v153_note_block_lock_isolation_and_secret_preserve() {
    let paths = test_paths("f10_v153_note_isolation");
    let engine = StorageEngine::open(&paths).expect("open");
    engine.setup_vault("PanomV153!2026").expect("setup vault");

    // 1. Unlocked parent note containing one public block and one locked secret block (C-06)
    let parent_nid = engine
        .upsert_note(&super::UpsertNoteInput {
            id: None,
            folder_id: None,
            title: "HybridParentNote".to_owned(),
            category: "bank".to_owned(),
            is_locked: false,
            target_domains: vec!["banka.example".to_owned()],
            tags: vec!["hybrid".to_owned()],
        })
        .expect("upsert unlocked parent note");
    let pub_bid = engine
        .create_note_block(&parent_nid, "HybridParentNote", "text", Some("Public"), "Val1", false)
        .expect("create public block");
    let sec_bid = engine
        .create_note_block(&parent_nid, "HybridParentNote", "secret", Some("Pin"), "9876", true)
        .expect("create secret block");

    engine.lock_vault();

    // Deleting an unlocked note that still holds a locked child block while locked MUST fail
    assert!(matches!(
        engine.delete_note(&parent_nid),
        Err(PanomError::VaultLocked)
    ));
    // Updating unlocked parent metadata while locked preserves the locked child block in search index
    let updated_id = engine
        .upsert_note(&super::UpsertNoteInput {
            id: Some(parent_nid.clone()),
            folder_id: None,
            title: "HybridParentNoteRenamed".to_owned(),
            category: "bank".to_owned(),
            is_locked: false,
            target_domains: vec![],
            tags: vec![],
        })
        .expect("update unlocked parent metadata");
    assert_eq!(updated_id, parent_nid);
    // Child locked block keeps read_note_blocks sealed while vault is locked, and survives intact after unlock
    assert!(matches!(
        engine.read_note_blocks(&parent_nid),
        Err(PanomError::VaultLocked)
    ));
    engine
        .unlock_vault_with_password("PanomV153!2026")
        .expect("re-unlock to verify preserved locked child block");
    let visible_blocks = engine
        .read_note_blocks(&parent_nid)
        .expect("read blocks after unlock");
    assert!(visible_blocks.iter().any(|b| b.id == pub_bid && !b.is_locked));
    assert!(visible_blocks.iter().any(|b| b.id == sec_bid && b.is_locked && b.content == "9876"));

    // 2. Create locked note + soft-delete it, then verify upsert cannot resurrect while locked
    let locked_nid = engine
        .upsert_note(&super::UpsertNoteInput {
            id: None,
            folder_id: None,
            title: "SoftDeletedLocked".to_owned(),
            category: "general".to_owned(),
            is_locked: true,
            target_domains: vec![],
            tags: vec![],
        })
        .expect("create locked note");
    {
        let guard = engine.inner.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        guard
            .conn
            .execute("UPDATE notes SET deleted_at = 1700000000000 WHERE id = ?1", params![&locked_nid])
            .expect("soft delete locked note");
    }
    engine.lock_vault();
    assert!(matches!(
        engine.upsert_note(&super::UpsertNoteInput {
            id: Some(locked_nid.clone()),
            folder_id: None,
            title: "ResurrectAttempt".to_owned(),
            category: "general".to_owned(),
            is_locked: false,
            target_domains: vec![],
            tags: vec![],
        }),
        Err(PanomError::VaultLocked)
    ));
    engine
        .unlock_vault_with_password("PanomV153!2026")
        .expect("re-unlock to verify soft-delete guard");
    assert!(matches!(
        engine.upsert_note(&super::UpsertNoteInput {
            id: Some(locked_nid),
            folder_id: None,
            title: "ResurrectAttempt".to_owned(),
            category: "general".to_owned(),
            is_locked: false,
            target_domains: vec![],
            tags: vec![],
        }),
        Err(PanomError::Database(_))
    ));

    // 3. H-04: Folder unlock preserves block_type == "secret" blocks cleanly
    engine.shutdown();
    let _ = fs::remove_dir_all(&paths.root_dir);
}

#[test]
fn f10_v153_folder_unlock_preserves_secret_blocks() {
    let paths = test_paths("f10_v153_folder_secret_preserve");
    let engine = StorageEngine::open(&paths).expect("open");
    engine.setup_vault("PanomV153!2026").expect("setup vault");
    let fid = engine.create_folder("SecretFolder", true).expect("create locked folder");
    let folder_note_id = engine
        .upsert_note(&super::UpsertNoteInput {
            id: None,
            folder_id: Some(fid.clone()),
            title: "FolderSecretNote".to_owned(),
            category: "general".to_owned(),
            is_locked: true,
            target_domains: vec![],
            tags: vec![],
        })
        .expect("create note in locked folder");
    let plain_blk = engine
        .create_note_block(&folder_note_id, "FolderSecretNote", "text", Some("Note"), "PublicText", true)
        .expect("create text block");
    let secret_blk = engine
        .create_note_block(&folder_note_id, "FolderSecretNote", "secret", Some("Token"), "TopSecret", true)
        .expect("create secret block");

    engine.set_folder_locked(&fid, false).expect("unlock folder");
    let blocks_after = engine
        .read_note_blocks(&folder_note_id)
        .expect("read blocks after folder unlock");
    let plain_row = blocks_after.iter().find(|b| b.id == plain_blk).expect("plain blk");
    let secret_row = blocks_after.iter().find(|b| b.id == secret_blk).expect("secret blk");
    assert!(!plain_row.is_locked);
    assert!(secret_row.is_locked);

    engine.shutdown();
    let _ = fs::remove_dir_all(&paths.root_dir);
}

#[test]
fn f10_v153_autolock_app_idle_restore_and_clip_lock_masks() {
    let paths = test_paths("f10_v153_autolock_masks");
    let engine = StorageEngine::open(&paths).expect("open");
    engine.setup_vault("PanomV153!2026").expect("setup vault");

    // 1. G-01 & G-09: get_clipboard_item_meta_and_bytes + filtered queries when locked
    let locked_clip = engine
        .save_clipboard_item(&super::SaveClipInput {
            content: "SecretApiToken_V153".to_owned(),
            content_type: "text".to_owned(),
            sensitivity: "normal".to_owned(),
            source_app: None,
            source_title: None,
            source_domain: None,
            is_pinned: true,
            custom_preview: None,
            expires_in_secs: None,
            local_only: false,
        })
        .expect("save clip");
    assert!(engine.set_clipboard_item_locked(&locked_clip.id, true).expect("lock clip"));

    let (_, _, eff_locked_open, bytes_open) = engine
        .get_clipboard_item_meta_and_bytes(&locked_clip.id)
        .expect("meta+bytes while unlocked");
    assert!(eff_locked_open);
    assert_eq!(bytes_open.as_slice(), b"SecretApiToken_V153");

    // Online backup captured before lock to verify restore_backup resets Hello flags (G-06)
    let bak_path = engine.create_online_backup().expect("online backup");

    // C-07: Active OS user typing outside Panom (sys_idle=1) still auto-locks once app_idle >= limit
    engine.force_expire_vault_for_test(Duration::from_secs(905));
    assert!(engine.check_auto_lock_with_system_idle(Some(1)));
    assert!(!engine.diagnostics().vault_unlocked);

    // Locked filtered queries must exclude locked pinned clips
    let filtered = engine
        .list_clipboard_items_filtered(Some("text"), true, 20)
        .expect("filtered list while locked");
    assert!(!filtered.iter().any(|c| c.id == locked_clip.id));

    // Locked meta+bytes returns VaultLocked
    assert!(matches!(
        engine.get_clipboard_item_meta_and_bytes(&locked_clip.id),
        Err(PanomError::VaultLocked)
    ));

    // G-06: restore_backup clears Hello unlocked flags cleanly
    engine.force_expire_hello_for_test(Duration::from_secs(5));
    let _restored = engine.restore_backup(Path::new(&bak_path)).expect("restore backup");
    assert!(!engine.check_hello_reauth_ttl(1800));
    assert!(!engine.lock_if_unlocked_via_hello());

    engine.shutdown();
    let _ = fs::remove_dir_all(&paths.root_dir);
}

#[test]
fn f10_v154_passive_vs_active_touch_and_block_lock_enforcements() {
    let paths = test_paths("f10_v154_passive_touch_and_block_locks");
    let engine = StorageEngine::open(&paths).expect("open");
    engine.setup_vault("PanomV154!2026").expect("setup vault");

    // 1. C-06: Passive list_folders must NOT reset vault auto-lock inactivity timer
    let fid = engine.create_folder("KlasorA", false).expect("create folder");
    let nid = engine
        .upsert_note(&super::UpsertNoteInput {
            id: None,
            folder_id: Some(fid.clone()),
            title: "KilitliNot".to_owned(),
            category: "todo".to_owned(),
            is_locked: true,
            target_domains: vec![],
            tags: vec![],
        })
        .expect("create locked note");
    let b1 = engine
        .create_note_block(&nid, "KilitliNot", "todo", Some("G1"), "Todo 1", false)
        .expect("create block 1");
    let b2 = engine
        .create_note_block(&nid, "KilitliNot", "todo", Some("G2"), "Todo 2", false)
        .expect("create block 2");

    // Lock child block via vault
    engine.set_folder_locked(&fid, true).expect("lock folder");

    engine.force_expire_vault_for_test(Duration::from_secs(905));
    let _folders = engine.list_folders().expect("list folders");
    assert!(
        engine.check_auto_lock_with_system_idle(Some(905)),
        "passive list_folders must not reset vault_last_activity"
    );
    assert!(!engine.diagnostics().vault_unlocked);

    // 2. B-04: Mutating pin / block order / todo check on locked note/folder/block fails while locked
    assert!(matches!(
        engine.toggle_note_pin(&nid, true),
        Err(PanomError::VaultLocked)
    ));
    assert!(matches!(
        engine.reorder_note_blocks(&nid, &[b2.clone(), b1.clone()]),
        Err(PanomError::VaultLocked)
    ));
    assert!(matches!(
        engine.toggle_note_block_checked(&b1, true),
        Err(PanomError::VaultLocked)
    ));

    // Unlock restores mutations cleanly
    engine
        .unlock_vault_with_password("PanomV154!2026")
        .expect("unlock vault");
    assert!(engine.toggle_note_pin(&nid, true).expect("pin unlocked"));
    engine
        .reorder_note_blocks(&nid, &[b2, b1.clone()])
        .expect("reorder unlocked");
    assert!(engine
        .toggle_note_block_checked(&b1, true)
        .expect("check unlocked"));

    engine.shutdown();
    let _ = fs::remove_dir_all(&paths.root_dir);
}

#[test]
#[allow(clippy::too_many_lines)]
fn snippets_v6_crud_vault_lock_rekey_and_json_roundtrip() {
    use super::snippets::{
        SnippetDeleteMode, SnippetPasteMode, SnippetTriggerMode, UpsertSnippetInput,
    };

    let paths = test_paths("snippets_v6");
    let engine = StorageEngine::open(&paths).expect("open storage");
    assert_eq!(engine.diagnostics().schema_version, super::migrations::CURRENT_SCHEMA_VERSION);
    engine.setup_vault("PanomSnip!2026").expect("setup vault");

    let seeded = engine
        .seed_default_snippets_if_empty()
        .expect("seed defaults");
    assert_eq!(seeded, 3);
    assert_eq!(
        engine
            .seed_default_snippets_if_empty()
            .expect("idempotent seed"),
        0
    );

    // Public snippet + domain/app-scoped locked snippet sharing the same trigger `;sirket`
    let pub_id = engine
        .upsert_snippet(&UpsertSnippetInput {
            id: None,
            trigger: ";sirket".to_owned(),
            title: "Şirket Adresi".to_owned(),
            expansion: "Maslak Mah. {{imleç}} İstanbul".to_owned(),
            category: "general".to_owned(),
            trigger_mode: SnippetTriggerMode::Boundary,
            paste_mode: SnippetPasteMode::Clipboard,
            delete_mode: SnippetDeleteMode::ShiftLeft,
            target_domains: vec!["odeme.garantibbva.com.tr".to_owned()],
            target_apps: vec!["chrome.exe".to_owned()],
            profile_id: None,
            is_locked: false,
            is_enabled: true,
        })
        .expect("public snippet");
    let lock_id = engine
        .upsert_snippet(&UpsertSnippetInput {
            id: None,
            trigger: ";sirket".to_owned(),
            title: "Gizli Şirket PIN".to_owned(),
            expansion: "998877".to_owned(),
            category: "secret".to_owned(),
            trigger_mode: SnippetTriggerMode::Instant,
            paste_mode: SnippetPasteMode::Utf16,
            delete_mode: SnippetDeleteMode::Backspace,
            target_domains: vec![],
            target_apps: vec![],
            profile_id: None,
            is_locked: true,
            is_enabled: true,
        })
        .expect("locked snippet");

    // Unlocked runtime returns both and normalizes eTLD+1 domain
    let all = engine.list_snippets().expect("list unlocked");
    let pub_rec = all.iter().find(|s| s.id == pub_id).expect("pub found");
    assert_eq!(pub_rec.target_domains, vec!["garantibbva.com.tr"]);
    assert!(pub_rec.has_cursor_marker);
    assert_eq!(
        engine
            .list_active_runtime_snippets()
            .expect("runtime unlocked")
            .len(),
        5
    );

    // Export excluding locked omits secret trigger
    let exported_pub = engine.export_snippets_json(false).expect("export public");
    assert!(!exported_pub.contains("998877"));

    // Lock vault -> locked snippet masked in list, omitted in runtime, rejected for mutations
    engine.lock_vault();
    let masked = engine.list_snippets().expect("list locked");
    let lock_rec = masked.iter().find(|s| s.id == lock_id).expect("lock rec");
    assert!(lock_rec.needs_unlock);
    assert_eq!(lock_rec.trigger, "••••");
    assert_eq!(lock_rec.expansion, "");
    assert_eq!(
        engine
            .list_active_runtime_snippets()
            .expect("runtime locked")
            .len(),
        4
    );
    assert!(matches!(
        engine.set_snippet_enabled(&lock_id, false),
        Err(PanomError::VaultLocked)
    ));
    assert!(matches!(
        engine.delete_snippet(&lock_id),
        Err(PanomError::VaultLocked)
    ));

    // Unlock and rekey locked -> unlocked cleanly
    engine
        .unlock_vault_with_password("PanomSnip!2026")
        .expect("unlock");
    engine
        .set_snippet_locked(&lock_id, false)
        .expect("rekey unlock");
    engine.lock_vault();
    let after_rekey = engine.list_snippets().expect("list after rekey");
    let unlocked_rec = after_rekey
        .iter()
        .find(|s| s.id == lock_id)
        .expect("rec");
    assert!(!unlocked_rec.needs_unlock);
    assert_eq!(unlocked_rec.expansion, "998877");

    engine.delete_snippet(&pub_id).expect("delete public");
    assert!(
        engine
            .list_snippets()
            .expect("after del")
            .iter()
            .all(|s| s.id != pub_id)
    );

    engine.shutdown();
    let _ = fs::remove_dir_all(&paths.root_dir);
}

#[test]
fn trash_note_lists_restores_and_purges_cleanly() {
    use super::UpsertNoteInput;

    let paths = test_paths("note_trash");
    let engine = StorageEngine::open(&paths).expect("open");

    let folder_id = engine.create_folder("Genel", false).expect("create folder");
    let note_id = engine
        .upsert_note(&UpsertNoteInput {
            id: None,
            folder_id: Some(folder_id),
            title: "Çöp Kutusu Testi".to_owned(),
            category: "general".to_owned(),
            is_locked: false,
            target_domains: vec![],
            tags: vec![],
        })
        .expect("upsert note");
    let _block_id = engine
        .create_note_block(
            &note_id,
            "Çöp Kutusu Testi",
            "text",
            Some("Satır 1"),
            "Deneme içerik",
            false,
        )
        .expect("create block");

    assert!(engine.trash_note(&note_id).expect("trash note"));
    assert!(
        engine
            .list_notes(None, None, false)
            .expect("list active")
            .iter()
            .all(|n| n.id != note_id)
    );
    let trashed = engine.list_trashed_notes().expect("list trash");
    assert_eq!(trashed.len(), 1);
    assert_eq!(trashed[0].id, note_id);
    assert_eq!(trashed[0].title, "Çöp Kutusu Testi");

    assert!(engine.restore_trashed_note(&note_id).expect("restore note"));
    assert!(engine.list_trashed_notes().expect("empty trash").is_empty());
    assert!(
        engine
            .list_notes(None, None, false)
            .expect("list active again")
            .iter()
            .any(|n| n.id == note_id)
    );

    assert!(engine.trash_note(&note_id).expect("trash note again"));
    assert!(engine.delete_note(&note_id).expect("purge note"));
    assert!(
        engine
            .list_notes(None, None, false)
            .expect("list after purge")
            .iter()
            .all(|n| n.id != note_id)
    );
    assert!(
        engine
            .list_trashed_notes()
            .expect("trash after purge")
            .is_empty()
    );

    engine.shutdown();
    let _ = fs::remove_dir_all(&paths.root_dir);
}

#[test]
fn v9_note_versions_pruning_custom_templates_and_empty_trash() {
    use super::notes::{NoteBlockDraft, UpdateNoteBlockInput, UpsertNoteInput};

    let paths = test_paths("v9_versions_templates_trash");
    let engine = StorageEngine::open(&paths).expect("open storage");
    assert_eq!(
        engine.diagnostics().schema_version,
        super::migrations::CURRENT_SCHEMA_VERSION
    );

    let folder_id = engine.create_folder("V9 Test", false).expect("folder");
    let note_id = engine
        .upsert_note(&UpsertNoteInput {
            id: None,
            folder_id: Some(folder_id.clone()),
            title: "Sürüm v1".to_owned(),
            category: "general".to_owned(),
            is_locked: false,
            target_domains: vec![],
            tags: vec!["acil".to_owned()],
        })
        .expect("note");
    let blk_id = engine
        .create_note_block(&note_id, "Sürüm v1", "text", Some("Ana"), "İlk metin", false)
        .expect("block");

    // Save 12 versions -> automatically pruned to latest 10
    let mut first_ver_id = String::new();
    for i in 1..=12 {
        engine
            .update_note_block(&UpdateNoteBlockInput {
                block_id: blk_id.clone(),
                block_type: "text".to_owned(),
                label: Some("Ana".to_owned()),
                content: format!("İçerik #{i}"),
                is_locked: false,
                is_checked: None,
            })
            .expect("update block");
        let vid = engine
            .save_note_version(&note_id)
            .expect("save version")
            .expect("ver id");
        if i == 3 {
            first_ver_id = vid;
        }
        std::thread::sleep(std::time::Duration::from_millis(2));
    }

    let versions = engine.list_note_versions(&note_id).expect("list versions");
    assert_eq!(versions.len(), 10);
    assert_eq!(versions[0].blocks[0].content, "İçerik #12");

    // Restore version #3
    assert!(
        engine
            .restore_note_version(&note_id, &first_ver_id)
            .expect("restore version")
    );
    let restored_blocks = engine.read_note_blocks(&note_id).expect("read restored");
    assert_eq!(restored_blocks[0].content, "İçerik #3");

    // Custom templates CRUD & note creation from custom template
    let tpl = engine
        .save_custom_template(
            None,
            "Özel Şablonum",
            "file-text",
            "general",
            vec![NoteBlockDraft {
                block_type: "text".to_owned(),
                label: Some("Özet".to_owned()),
                content: "Merhaba {{bugün}}".to_owned(),
                is_locked: false,
                is_checked: None,
            }],
        )
        .expect("save tpl");
    let listed_tpls = engine.list_custom_templates().expect("list tpls");
    assert_eq!(listed_tpls.len(), 1);
    assert_eq!(listed_tpls[0].id, tpl.id);

    let tpl_note_id = engine
        .create_note_from_template(&tpl.id, Some(&folder_id))
        .expect("create from custom tpl");
    let tpl_blocks = engine.read_note_blocks(&tpl_note_id).expect("tpl note blocks");
    assert_eq!(tpl_blocks[0].content, "Merhaba {{bugün}}");

    assert!(engine.delete_custom_template(&tpl.id).expect("del tpl"));
    assert!(engine.list_custom_templates().expect("empty tpls").is_empty());

    // Empty trash purges only trashed notes while keeping active ones
    assert!(engine.trash_note(&tpl_note_id).expect("trash note"));
    assert_eq!(engine.empty_trash().expect("empty trash"), 1);
    assert!(engine.list_trashed_notes().expect("trash cleared").is_empty());
    let active_after = engine.list_notes(None, None, false).expect("list active");
    assert!(active_after.iter().any(|n| n.id == note_id));
    assert!(active_after.iter().all(|n| n.id != tpl_note_id));

    engine.shutdown();
    let _ = fs::remove_dir_all(&paths.root_dir);
}

#[test]
fn clipboard_100_items_batch_delete_and_clear_all() {
    let paths = test_paths("clip_100_batch_clear");
    let engine = StorageEngine::open(&paths).expect("open");

    let mut batch_ids = Vec::new();
    for i in 0..105 {
        let saved = engine
            .save_clipboard_item(&SaveClipInput {
                content: format!("Kopya metin #{i:03}"),
                content_type: "text".to_owned(),
                sensitivity: "normal".to_owned(),
                is_pinned: i < 2,
                ..Default::default()
            })
            .expect("save clip");
        if (10..13).contains(&i) {
            batch_ids.push(saved.id);
        }
        std::thread::sleep(std::time::Duration::from_millis(1));
    }

    let top100 = engine
        .list_clipboard_items_filtered(None, false, 100)
        .expect("list 100");
    assert_eq!(top100.len(), 100);

    let batch_res = engine
        .delete_clipboard_items_batch(&batch_ids)
        .expect("batch delete");
    assert_eq!(batch_res.deleted, 3);
    assert_eq!(batch_res.skipped_locked, 0);

    // Clear unpinned preserves the 2 pinned items
    let clear_unpinned = engine.clear_clipboard_items(false).expect("clear unpinned");
    assert_eq!(clear_unpinned.deleted, 100);
    let remaining = engine
        .list_clipboard_items_filtered(None, false, 100)
        .expect("list pinned");
    assert_eq!(remaining.len(), 2);
    assert!(remaining.iter().all(|c| c.is_pinned));

    // Clear all removes pinned items too
    let clear_all = engine.clear_clipboard_items(true).expect("clear all");
    assert_eq!(clear_all.deleted, 2);
    assert!(
        engine
            .list_clipboard_items_filtered(None, false, 100)
            .expect("list empty")
            .is_empty()
    );

    engine.shutdown();
    let _ = fs::remove_dir_all(&paths.root_dir);
}

#[test]
fn auto_backup_encrypted_password_roundtrip_and_clear() {
    let paths = test_paths("auto_bk_pw");
    let engine = StorageEngine::open(&paths).expect("open");

    assert!(
        engine
            .get_auto_backup_password()
            .expect("empty pw")
            .is_none()
    );
    assert!(engine.set_auto_backup_password("kisa").is_err());

    assert!(
        engine
            .set_auto_backup_password("Guv3nli!Yedek99")
            .expect("set pw")
    );
    let cfg = engine.get_appearance_settings().expect("get appearance");
    assert!(cfg.auto_backup_password_set);
    let loaded = engine
        .get_auto_backup_password()
        .expect("get pw")
        .expect("some pw");
    assert_eq!(&*loaded, "Guv3nli!Yedek99");

    assert!(!engine.set_auto_backup_password("").expect("clear pw"));
    let cfg_after = engine.get_appearance_settings().expect("get after");
    assert!(!cfg_after.auto_backup_password_set);
    assert!(
        engine
            .get_auto_backup_password()
            .expect("cleared")
            .is_none()
    );

    engine.shutdown();
    let _ = fs::remove_dir_all(&paths.root_dir);
}

#[test]
fn faz17_trash_retention_purges_expired_notes_after_30_days_and_preserves_recent() {
    use super::notes::UpsertNoteInput;

    let paths = test_paths("faz17_trash");
    let engine = StorageEngine::open(&paths).expect("open");

    let folder_id = engine.create_folder("Genel", false).expect("folder");
    let n_old_id = engine
        .upsert_note(&UpsertNoteInput {
            id: None,
            folder_id: Some(folder_id.clone()),
            title: "EskiCopNot".to_owned(),
            category: "general".to_owned(),
            is_locked: false,
            target_domains: vec![],
            tags: vec![],
        })
        .expect("old note");
    let _ = engine
        .create_note_block(&n_old_id, "EskiCopNot", "text", None, "EskiSilinecek", false)
        .expect("old block");

    let n_recent_id = engine
        .upsert_note(&UpsertNoteInput {
            id: None,
            folder_id: Some(folder_id),
            title: "YeniCopNot".to_owned(),
            category: "general".to_owned(),
            is_locked: false,
            target_domains: vec![],
            tags: vec![],
        })
        .expect("recent note");
    let _ = engine
        .create_note_block(&n_recent_id, "YeniCopNot", "text", None, "GuncelKorunacak", false)
        .expect("recent block");

    assert!(engine.trash_note(&n_old_id).expect("trash old"));
    assert!(engine.trash_note(&n_recent_id).expect("trash recent"));

    let now = super::now_epoch_ms();
    let thirty_one_days_ago = now - (31 * 86_400_000);
    let ten_days_ago = now - (10 * 86_400_000);
    {
        let guard = engine.inner.lock().expect("lock");
        guard
            .conn
            .execute(
                "UPDATE notes SET deleted_at = ?1 WHERE id = ?2",
                params![thirty_one_days_ago, n_old_id],
            )
            .expect("backdate old");
        guard
            .conn
            .execute(
                "UPDATE notes SET deleted_at = ?1 WHERE id = ?2",
                params![ten_days_ago, n_recent_id],
            )
            .expect("backdate recent");
    }

    let purged = engine.purge_expired_items().expect("purge");
    assert_eq!(purged, 1);

    let trashed = engine.list_trashed_notes().expect("list trash");
    assert_eq!(trashed.len(), 1);
    assert_eq!(trashed[0].id, n_recent_id);
    assert!(trashed[0].days_left >= 19 && trashed[0].days_left <= 21);

    let guard = engine.inner.lock().expect("lock");
    let old_blocks: i64 = guard
        .conn
        .query_row(
            "SELECT COUNT(*) FROM note_blocks WHERE note_id = ?1",
            params![n_old_id],
            |r| r.get(0),
        )
        .expect("count blocks");
    assert_eq!(old_blocks, 0);
    drop(guard);

    engine.shutdown();
    let _ = fs::remove_dir_all(&paths.root_dir);
}

#[test]
fn faz20_delete_folder_with_strategy_reassigns_or_trashes_notes() {
    use super::notes::UpsertNoteInput;

    let paths = test_paths("faz20_folder_del");
    let engine = StorageEngine::open(&paths).expect("open");

    let src = engine.create_folder("Kaynak", false).expect("src");
    let dst = engine.create_folder("Genel", false).expect("dst");
    let trash_src = engine.create_folder("Silinecek", false).expect("trash_src");

    let moved_id = engine
        .upsert_note(&UpsertNoteInput {
            id: None,
            folder_id: Some(src.clone()),
            title: "TasinacakNot".to_owned(),
            category: "general".to_owned(),
            is_locked: false,
            target_domains: vec![],
            tags: vec![],
        })
        .expect("moved_note");

    let trashed_id = engine
        .upsert_note(&UpsertNoteInput {
            id: None,
            folder_id: Some(trash_src.clone()),
            title: "CopeGidecekNot".to_owned(),
            category: "general".to_owned(),
            is_locked: false,
            target_domains: vec![],
            tags: vec![],
        })
        .expect("trashed_note");

    // Reassigning to same folder MUST fail
    assert!(
        engine
            .delete_folder_with_strategy(&src, Some(&src), false)
            .is_err()
    );

    // Move notes to dst and delete src
    assert!(
        engine
            .delete_folder_with_strategy(&src, Some(&dst), false)
            .expect("delete with reassign")
    );
    let dst_notes = engine.list_notes(Some(&dst), None, false).expect("dst notes");
    assert_eq!(dst_notes.len(), 1);
    assert_eq!(dst_notes[0].id, moved_id);

    // Send notes to trash and delete trash_src
    assert!(
        engine
            .delete_folder_with_strategy(&trash_src, None, true)
            .expect("delete with trash")
    );
    let trashed = engine.list_trashed_notes().expect("trash list");
    assert_eq!(trashed.len(), 1);
    assert_eq!(trashed[0].id, trashed_id);

    engine.shutdown();
    let _ = fs::remove_dir_all(&paths.root_dir);
}

#[test]
fn faz40_orphan_notes_repaired_to_default_folder() {
    use super::notes::UpsertNoteInput;

    let paths = test_paths("faz40_orphan_repair");
    let engine = StorageEngine::open(&paths).expect("open");

    let default_fid = engine.create_folder("Genel", false).expect("create Genel");

    // 1) Upserting with folder_id: None attaches directly to the first unlocked folder.
    let auto_id = engine
        .upsert_note(&UpsertNoteInput {
            id: None,
            folder_id: None,
            title: "AutoAttached".to_owned(),
            category: "general".to_owned(),
            is_locked: false,
            target_domains: vec![],
            tags: vec![],
        })
        .expect("upsert auto");

    let notes_after_upsert = engine.list_notes(None, None, false).expect("list notes");
    let attached = notes_after_upsert
        .iter()
        .find(|n| n.id == auto_id)
        .expect("found auto note");
    assert_eq!(attached.folder_id.as_deref(), Some(default_fid.as_str()));

    // 2) Simulate an orphan note in SQLite (e.g. from legacy import or restored trashed folder)
    // and verify list_notes repairs it back into default_fid automatically.
    let orphan_id = engine
        .upsert_note(&UpsertNoteInput {
            id: None,
            folder_id: Some(default_fid.clone()),
            title: "LegacyOrphan".to_owned(),
            category: "general".to_owned(),
            is_locked: false,
            target_domains: vec![],
            tags: vec![],
        })
        .expect("upsert orphan");
    {
        let guard = engine.inner.lock().expect("lock");
        guard
            .conn
            .execute(
                "UPDATE notes SET folder_id = NULL WHERE id = ?1",
                rusqlite::params![orphan_id],
            )
            .expect("clear folder_id");
    }

    let repaired = engine
        .list_notes(Some(&default_fid), None, false)
        .expect("list after orphan repair");
    let found_orphan = repaired
        .iter()
        .find(|n| n.id == orphan_id)
        .expect("repaired orphan note visible inside default folder");
    assert_eq!(
        found_orphan.folder_id.as_deref(),
        Some(default_fid.as_str())
    );

    // 3) Upserting with an unknown/stale folder ID resolves cleanly without FK violation
    let stale_id = engine
        .upsert_note(&UpsertNoteInput {
            id: None,
            folder_id: Some("non-existent-folder-xyz".to_owned()),
            title: "StaleFolderResolved".to_owned(),
            category: "general".to_owned(),
            is_locked: false,
            target_domains: vec![],
            tags: vec![],
        })
        .expect("upsert with unknown folder_id");
    let after_stale = engine.list_notes(Some(&default_fid), None, false).expect("list");
    assert!(after_stale.iter().any(|n| n.id == stale_id));

    engine.shutdown();
    let _ = fs::remove_dir_all(&paths.root_dir);
}

#[test]
fn faz38_clipboard_pagination_exceeds_100_and_supports_offset() {
    let paths = test_paths("faz38_pagination");
    let engine = StorageEngine::open(&paths).expect("open");
    engine
        .update_config(StorageConfig {
            max_history_items: 250,
            max_disk_mb: 128,
            vault_auto_lock_mins: 15,
            ..StorageConfig::default()
        })
        .expect("update cfg");

    for i in 0..135 {
        engine
            .save_clipboard_item(&SaveClipInput {
                content: format!("Paginated clip item #{i}"),
                content_type: "text".to_owned(),
                sensitivity: "normal".to_owned(),
                ..Default::default()
            })
            .expect("save clip");
    }

    let page0 = engine
        .list_clipboard_items_filtered_page(Some("text"), false, 60, 0)
        .expect("page 0");
    let page1 = engine
        .list_clipboard_items_filtered_page(Some("text"), false, 60, 60)
        .expect("page 1");
    let page2 = engine
        .list_clipboard_items_filtered_page(Some("text"), false, 60, 120)
        .expect("page 2");
    assert_eq!(page0.len(), 60);
    assert_eq!(page1.len(), 60);
    assert_eq!(page2.len(), 15);
    assert_ne!(page0[0].id, page1[0].id);

    engine.shutdown();
    let _ = fs::remove_dir_all(&paths.root_dir);
}

#[test]
#[allow(clippy::too_many_lines)]
fn faz59_secret_kind_metadata_and_finance_filter_work() {
    let paths = test_paths("faz59_secret_kind");
    let engine = StorageEngine::open(&paths).expect("open");

    let card_sum = engine
        .save_clipboard_item(&SaveClipInput {
            content: "4543 1234 5678 9010".to_owned(),
            content_type: "secret".to_owned(),
            sensitivity: "masked".to_owned(),
            custom_preview: Some("•••• •••• •••• 9010".to_owned()),
            expires_in_secs: Some(60),
            local_only: true,
            ..Default::default()
        })
        .expect("save card");
    assert_eq!(card_sum.secret_kind.as_deref(), Some("card"));

    let tckn_sum = engine
        .save_clipboard_item(&SaveClipInput {
            content: "10000000146".to_owned(),
            content_type: "secret".to_owned(),
            sensitivity: "masked".to_owned(),
            custom_preview: Some("10••••46 (tckn)".to_owned()),
            expires_in_secs: Some(60),
            local_only: true,
            ..Default::default()
        })
        .expect("save tckn");
    assert_eq!(tckn_sum.secret_kind.as_deref(), Some("tckn"));

    let _iban_sum = engine
        .save_clipboard_item(&SaveClipInput {
            content: "TR33 0006 1005 1978 6457 8413 26".to_owned(),
            content_type: "iban".to_owned(),
            sensitivity: "normal".to_owned(),
            ..Default::default()
        })
        .expect("save iban");

    let _plain_sum = engine
        .save_clipboard_item(&SaveClipInput {
            content: "Normal note text".to_owned(),
            content_type: "text".to_owned(),
            sensitivity: "normal".to_owned(),
            ..Default::default()
        })
        .expect("save text");

    let finance = engine
        .list_clipboard_items_filtered(Some("finance"), false, 50)
        .expect("finance filter");
    assert_eq!(finance.len(), 3);
    assert!(finance.iter().any(|c| c.secret_kind.as_deref() == Some("card")));
    assert!(finance.iter().any(|c| c.secret_kind.as_deref() == Some("tckn")));
    assert!(finance.iter().any(|c| c.content_type == "iban"));
    assert!(!finance.iter().any(|c| c.preview.contains("4543")));

    // B-2: search_clipboard_items_filtered must honor "finance" across card, tckn & iban
    let searched_card = engine
        .search_clipboard_items_filtered("9010", Some("finance"), false, 20)
        .expect("finance search card");
    assert_eq!(searched_card.len(), 1);
    assert_eq!(searched_card[0].secret_kind.as_deref(), Some("card"));

    let searched_iban = engine
        .search_clipboard_items_filtered("TR33", Some("finance"), false, 20)
        .expect("finance search iban");
    assert_eq!(searched_iban.len(), 1);
    assert_eq!(searched_iban[0].content_type, "iban");

    // B-1: save_media_clipboard_item for "files" must mark is_content_truncated = true
    let (file_sum, _) = engine
        .save_media_clipboard_item(&super::SaveMediaClipInput {
            content_type: "files".to_owned(),
            payload_bytes: b"C:\\a.txt".to_vec(),
            dedup_bytes: b"C:\\a.txt".to_vec(),
            thumb_bytes: None,
            preview: "Dosya: a.txt".to_owned(),
            search_text: "a.txt".to_owned(),
            image_width: None,
            image_height: None,
            source_app: Some("explorer.exe".to_owned()),
            source_title: None,
            source_domain: None,
            sensitivity: "normal".to_owned(),
            expires_in_secs: None,
            local_only: false,
            is_pinned: false,
        })
        .expect("save files");
    assert!(file_sum.is_content_truncated);
    let listed_files = engine
        .list_clipboard_items_filtered(Some("files"), false, 10)
        .expect("list files");
    assert_eq!(listed_files.len(), 1);
    assert!(listed_files[0].is_content_truncated);

    // N-4: Multi-file (>3) + directory segment path search works via bounded path indexing
    let four_paths = "C:\\Alpha\\f1.txt\nD:\\Projeler\\f2.txt\nE:\\f3.txt\nF:\\Ozel\\file4.txt";
    let (four_sum, _) = engine
        .save_media_clipboard_item(&super::SaveMediaClipInput {
            content_type: "files".to_owned(),
            payload_bytes: four_paths.as_bytes().to_vec(),
            dedup_bytes: four_paths.as_bytes().to_vec(),
            thumb_bytes: None,
            preview: "4 dosya · f1.txt, f2.txt, f3.txt".to_owned(),
            search_text: four_paths.chars().take(4096).collect(),
            image_width: None,
            image_height: None,
            source_app: Some("explorer.exe".to_owned()),
            source_title: None,
            source_domain: None,
            sensitivity: "normal".to_owned(),
            expires_in_secs: None,
            local_only: false,
            is_pinned: false,
        })
        .expect("save 4 files");
    assert_eq!(four_sum.content_type, "files");
    let found_dir = engine
        .search_clipboard_items_filtered("Projeler", Some("files"), false, 10)
        .expect("search dir");
    assert_eq!(found_dir.len(), 1);
    let found_4th = engine
        .search_clipboard_items_filtered("file4", Some("files"), false, 10)
        .expect("search 4th file");
    assert_eq!(found_4th.len(), 1);

    engine.shutdown();
    let _ = fs::remove_dir_all(&paths.root_dir);
}

#[cfg(target_os = "windows")]
#[test]
#[allow(clippy::too_many_lines)]
fn faz61_atomic_note_from_clips_and_faz64_unpinned_retention_work() {
    let paths = test_paths("faz61_faz64");
    let engine = StorageEngine::open(&paths).expect("open");
    engine.setup_vault("GucluKasa!2026").expect("setup vault");

    let fld = engine
        .create_folder("Paketler", false)
        .expect("folder");
    let c1 = engine
        .save_clipboard_item(&SaveClipInput {
            content: "https://panom.example.com/form".to_owned(),
            content_type: "url".to_owned(),
            sensitivity: "normal".to_owned(),
            is_pinned: true,
            ..Default::default()
        })
        .expect("save url");
    let c2 = engine
        .save_clipboard_item(&SaveClipInput {
            content: "CokGizliSifre#2026".to_owned(),
            content_type: "text".to_owned(),
            sensitivity: "password".to_owned(),
            is_pinned: false,
            ..Default::default()
        })
        .expect("save secret");
    let c3 = engine
        .save_clipboard_item(&SaveClipInput {
            content: "Eski gecici metin".to_owned(),
            content_type: "text".to_owned(),
            sensitivity: "normal".to_owned(),
            is_pinned: false,
            ..Default::default()
        })
        .expect("save old");

    // FAZ-61: Atomic single-transaction note creation preserves order and secret block flagging
    let note_id = engine
        .create_note_from_clips(
            &[c1.id.clone(), c2.id.clone(), c3.id.clone()],
            Some("Başvuru Paketi"),
            Some(&fld),
        )
        .expect("create note from clips");
    let blocks = engine.read_note_blocks(&note_id).expect("read blocks");
    assert_eq!(blocks.len(), 3);
    assert_eq!(blocks[0].block_type, "url");
    assert!(!blocks[0].is_locked);
    assert_eq!(blocks[1].block_type, "secret");
    assert!(blocks[1].is_locked);
    assert_eq!(blocks[1].content, "CokGizliSifre#2026");
    assert_eq!(blocks[2].content, "Eski gecici metin");

    // Lock vault -> locked block rejects unauthorized read cleanly
    engine.lock_vault();
    assert!(matches!(
        engine.read_note_blocks(&note_id),
        Err(crate::error::PanomError::VaultLocked)
    ));

    // FAZ-64: Backdate pinned c1 + unpinned c3 by 25 hours, keep c2 recent (<1 min)
    let cutoff_25h_ago = super::now_epoch_ms().saturating_sub(25 * 3_600_000);
    {
        let guard = engine.inner.lock().expect("lock");
        guard
            .conn
            .execute(
                "UPDATE clipboard_items SET last_used_at = ?1 WHERE id IN (?2, ?3)",
                params![cutoff_25h_ago, c1.id, c3.id],
            )
            .expect("backdate clips");
    }

    assert_eq!(engine.preview_retention_purge(Some(1)).expect("preview"), 1);

    // Enabling 1-day retention immediately purges c3 while keeping pinned c1 & fresh c2
    let diag = engine
        .update_config(StorageConfig {
            unpinned_retention_days: Some(1),
            ..StorageConfig::default()
        })
        .expect("update retention");
    assert_eq!(diag.config.unpinned_retention_days, Some(1));
    assert!(engine.get_clipboard_item_content(&c1.id).is_ok());
    assert!(engine.get_clipboard_item_content(&c2.id).is_ok());
    assert!(engine.get_clipboard_item_content(&c3.id).is_err());

    // Audit A10-1 & A10-4: note_id validation on Ctrl+Alt+R & locked-vault sensitive clip protection
    assert!(matches!(
        engine.verify_note_paste_allowed(&note_id),
        Err(crate::error::PanomError::VaultLocked)
    ));
    engine
        .unlock_vault_with_password("GucluKasa!2026")
        .expect("unlock vault");
    let normal_nid = engine
        .create_note_from_clips(std::slice::from_ref(&c1.id), Some("Acik Not"), Some(&fld))
        .expect("normal note");
    assert!(engine.verify_note_paste_allowed(&normal_nid).is_ok());
    engine.trash_note(&normal_nid).expect("trash note");
    assert!(engine.verify_note_paste_allowed(&normal_nid).is_err());
    engine
        .restore_trashed_note(&normal_nid)
        .expect("restore note");
    assert!(engine.verify_note_paste_allowed(&normal_nid).is_ok());

    let auto_sens = engine
        .save_clipboard_item(&SaveClipInput {
            content: "TR330006100519786457841326".to_owned(),
            content_type: "iban".to_owned(),
            sensitivity: "iban".to_owned(),
            is_pinned: false,
            ..Default::default()
        })
        .expect("save auto sens");
    engine.lock_vault();
    assert!(matches!(
        engine.create_note_from_clips(&[auto_sens.id], None, Some(&fld)),
        Err(crate::error::PanomError::VaultLocked)
    ));

    engine.shutdown();
    let _ = fs::remove_dir_all(&paths.root_dir);
}

#[test]
fn faz69_skip_secret_db_expiry_and_notes_reorder_persist() {
    let paths = test_paths("faz69_expire_and_note_order");
    let engine = StorageEngine::open(&paths).expect("open");

    // 1. Live clipboard wipe only (expires_in_secs = Some(0)) must keep DB item (expires_at = None)
    let saved_secret = engine
        .save_clipboard_item(&SaveClipInput {
            content: "sk-live-secret-1234567890".to_owned(),
            content_type: "secret".to_owned(),
            sensitivity: "masked".to_owned(),
            is_pinned: false,
            expires_in_secs: Some(0),
            local_only: true,
            ..Default::default()
        })
        .expect("save masked with Some(0)");
    assert!(saved_secret.expires_at.is_none());

    // 2. Reordering notes persists custom sort_order across reopen
    let fld = engine.create_folder("Sıra", false).expect("folder");
    let n1 = engine
        .upsert_note(&super::UpsertNoteInput {
            id: None,
            folder_id: Some(fld.clone()),
            title: "Not 1".to_owned(),
            category: fld.clone(),
            is_locked: false,
            target_domains: Vec::new(),
            tags: Vec::new(),
        })
        .expect("n1");
    let n2 = engine
        .upsert_note(&super::UpsertNoteInput {
            id: None,
            folder_id: Some(fld.clone()),
            title: "Not 2".to_owned(),
            category: fld.clone(),
            is_locked: false,
            target_domains: Vec::new(),
            tags: Vec::new(),
        })
        .expect("n2");
    engine
        .reorder_notes(&[n2.clone(), n1.clone()])
        .expect("reorder notes");
    engine.shutdown();

    let reopened = StorageEngine::open(&paths).expect("reopen");
    let listed = reopened
        .list_notes(Some(&fld), None, false)
        .expect("list notes");
    assert_eq!(listed.len(), 2);
    assert_eq!(listed[0].id, n2);
    assert_eq!(listed[1].id, n1);

    reopened.shutdown();
    let _ = fs::remove_dir_all(&paths.root_dir);
}

#[test]
fn v12_nested_subfolders_and_safe_promotion_on_delete() {
    let paths = test_paths("v12_nested_subfolders");
    let engine = StorageEngine::open(&paths).expect("open storage");

    let root = engine
        .create_folder_with_parent("İş", false, Some("#3b82f6"), None, None)
        .expect("root");
    let child = engine
        .create_folder_with_parent("Müşteriler", false, None, None, Some(&root))
        .expect("child");
    let grandchild = engine
        .create_folder_with_parent("VIP", false, None, None, Some(&child))
        .expect("grandchild");

    let folders = engine.list_folders().expect("list");
    assert_eq!(folders.iter().find(|f| f.id == root).and_then(|f| f.parent_id.as_deref()), None);
    assert_eq!(
        folders.iter().find(|f| f.id == child).and_then(|f| f.parent_id.as_deref()),
        Some(root.as_str())
    );
    assert_eq!(
        folders
            .iter()
            .find(|f| f.id == grandchild)
            .and_then(|f| f.parent_id.as_deref()),
        Some(child.as_str())
    );

    // Deleting `child` promotes `grandchild` to `root` instead of leaving it orphaned
    assert!(engine.delete_folder(&child).expect("delete child"));
    let after = engine.list_folders().expect("list after");
    assert_eq!(
        after
            .iter()
            .find(|f| f.id == grandchild)
            .and_then(|f| f.parent_id.as_deref()),
        Some(root.as_str())
    );

    engine.shutdown();
    let _ = fs::remove_dir_all(&paths.root_dir);
}
