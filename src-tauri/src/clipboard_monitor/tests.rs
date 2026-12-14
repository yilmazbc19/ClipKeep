use std::fs;
use std::sync::Arc;
use std::time::{Duration, Instant};

use super::classifier::{
    classify_text, default_ignored_processes, extract_url_domain, is_heavy_delayed_render_app,
    is_incognito_browser_window, is_process_ignored, is_valid_credit_card, is_valid_iban,
    is_valid_tckn, is_valid_vkn,
};
use super::{ClipboardMonitorConfig, ClipboardMonitorEngine, SecretGuardPolicy};
use crate::paths::AppPaths;
use crate::storage::StorageEngine;

#[test]
fn classifier_validators_and_2026_secret_guard_work_accurately() {
    assert!(is_valid_iban("TR33 0006 1005 1978 6457 8413 26"));
    assert!(!is_valid_iban("TR00 0006 1005 1978 6457 8413 26"));
    assert!(is_valid_tckn("10000000146"));
    assert!(!is_valid_tckn("10000000147"));
    assert!(is_valid_vkn("1234567890"));
    assert!(!is_valid_vkn("1234567891"));

    // Visa 16-digit Luhn valid vs non-BIN 16-digit number (must NOT false-positive as card!)
    assert!(is_valid_credit_card("4111 1111 1111 1111"));
    assert!(is_valid_credit_card("9792 0000 0000 0011")); // Troy prefix 9792 valid Luhn
    assert!(!is_valid_credit_card("1234 5678 9012 3452")); // Valid Luhn, invalid BIN

    let cls_iban = classify_text("TR330006100519786457841326");
    assert_eq!(cls_iban.content_type, "iban");
    assert!(!cls_iban.is_secret);

    let cls_card = classify_text("4111-1111-1111-1111");
    assert!(cls_card.is_secret);
    assert_eq!(cls_card.secret_kind, Some("card"));
    assert_eq!(cls_card.masked_preview.as_deref(), Some("•••• •••• •••• 1111"));

    // Modern 2026 tokens + entropy filter
    let cls_ant = classify_text("sk-ant-api03-Xy9Kp2Lm4Nq7Rs8Tu0Vw1Za3Bc5De7Fg9Hi");
    assert!(cls_ant.is_secret);
    assert_eq!(cls_ant.secret_kind, Some("api_key"));

    let cls_openai = classify_text("sk-proj-AbC91xYz23MnOpQr45StUvWx67ZaBcDe89GhIj");
    assert!(cls_openai.is_secret);

    let cls_low_entropy = classify_text("sk-proj-aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa");
    assert!(!cls_low_entropy.is_secret);

    let cls_jwt = classify_text(
        "eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9.eyJzdWIiOiIxMjM0NTY3ODkwIiwibmFtZSI6IlBhbm9tIn0.K7f9Qp2Lm4Rs8Tu0Vw1Za3",
    );
    assert!(cls_jwt.is_secret);
    assert_eq!(cls_jwt.secret_kind, Some("jwt_token"));

    assert_eq!(classify_text("https://panom.example/docs").content_type, "url");
    assert_eq!(classify_text("destek@panom.app").content_type, "email");
    assert_eq!(classify_text("#0A84FF").content_type, "color_hex");
    assert_eq!(classify_text("{\"a\":1}").content_type, "json");
    assert_eq!(
        classify_text("const x = 1;\nreturn x;").content_type,
        "code"
    );
    assert!(classify_text("849201").is_secret);
}

#[test]
fn process_shield_and_delayed_render_app_checks_work() {
    let bl = default_ignored_processes();
    assert!(is_process_ignored(Some("KeePassXC.exe"), &bl));
    assert!(is_process_ignored(Some("bitwarden.exe"), &bl));
    assert!(!is_process_ignored(Some("notepad.exe"), &bl));
    assert!(is_heavy_delayed_render_app(Some("EXCEL.EXE")));
    assert!(!is_heavy_delayed_render_app(Some("notepad.exe")));
}

#[cfg(target_os = "windows")]
#[test]
fn native_wic_encodes_dib_to_png_thumbnail_dedups_and_roundtrips() {
    use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize};

    use super::wic_codec::{png_to_dib_bytes, process_clipboard_image};
    use crate::storage::SaveMediaClipInput;

    #[allow(unsafe_code)]
    let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };

    // Build synthetic 320x320 bottom-up 32bpp BI_RGB DIB
    let (w, h) = (320_u32, 320_u32);
    let mut dib = Vec::with_capacity(40 + (w * h * 4) as usize);
    dib.extend_from_slice(&40_u32.to_le_bytes());
    dib.extend_from_slice(&i32::try_from(w).expect("w").to_le_bytes());
    dib.extend_from_slice(&i32::try_from(h).expect("h").to_le_bytes());
    dib.extend_from_slice(&1_u16.to_le_bytes());
    dib.extend_from_slice(&32_u16.to_le_bytes());
    dib.extend_from_slice(&0_u32.to_le_bytes());
    dib.extend_from_slice(&(w * h * 4).to_le_bytes());
    dib.extend_from_slice(&0_i32.to_le_bytes());
    dib.extend_from_slice(&0_i32.to_le_bytes());
    dib.extend_from_slice(&0_u32.to_le_bytes());
    dib.extend_from_slice(&0_u32.to_le_bytes());
    for y in 0..h {
        for x in 0..w {
            dib.push(u8::try_from(x % 256).unwrap_or(0)); // B
            dib.push(u8::try_from(y % 256).unwrap_or(0)); // G
            dib.push(0x80); // R
            dib.push(0xFF); // A
        }
    }

    let from_dib = process_clipboard_image(None, Some(&dib), 10 * 1024 * 1024).expect("wic dib");
    assert_eq!(from_dib.width, 320);
    assert_eq!(from_dib.height, 320);
    assert!(from_dib.png_bytes.starts_with(b"\x89PNG\r\n\x1a\n"));
    assert!(from_dib.thumb_png_bytes.starts_with(b"\x89PNG\r\n\x1a\n"));
    assert!(from_dib.thumb_png_bytes.len() < from_dib.png_bytes.len());

    // Passing encoded PNG back produces identical normalized pixel fingerprint for image deduplication
    let from_png = process_clipboard_image(Some(&from_dib.png_bytes), None, 10 * 1024 * 1024)
        .expect("wic png");
    assert_eq!(from_dib.pixel_fingerprint, from_png.pixel_fingerprint);

    let round_dib = png_to_dib_bytes(&from_dib.png_bytes).expect("png to dib");
    assert_eq!(round_dib.len(), dib.len());

    // Store encrypted image + encrypted 240px thumbnail in StorageEngine and verify pixel-hash dedup
    let tmp = std::env::temp_dir().join(format!("panom_wic_store_{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    let paths = AppPaths::from_root(tmp, false).expect("paths");
    let storage = StorageEngine::open(&paths).expect("storage");
    let media_dib = SaveMediaClipInput {
        content_type: "image".to_owned(),
        payload_bytes: from_dib.png_bytes.clone(),
        dedup_bytes: from_dib.pixel_fingerprint.to_vec(),
        thumb_bytes: Some(from_dib.thumb_png_bytes.clone()),
        preview: "Görsel · 320×320".to_owned(),
        search_text: "gorsel 320x320".to_owned(),
        image_width: Some(320),
        image_height: Some(320),
        source_app: Some("mspaint.exe".to_owned()),
        source_title: None,
        source_domain: None,
        sensitivity: "normal".to_owned(),
        expires_in_secs: None,
        local_only: false,
        is_pinned: false,
    };
    let (saved1, dedup1) = storage.save_media_clipboard_item(&media_dib).expect("save img 1");
    assert!(!dedup1);
    assert!(saved1.has_thumbnail);

    let media_png = SaveMediaClipInput {
        payload_bytes: from_png.png_bytes.clone(),
        dedup_bytes: from_png.pixel_fingerprint.to_vec(),
        thumb_bytes: Some(from_png.thumb_png_bytes.clone()),
        ..media_dib
    };
    let (saved2, dedup2) = storage.save_media_clipboard_item(&media_png).expect("save img 2");
    assert!(dedup2);
    assert_eq!(saved2.id, saved1.id);
    assert_eq!(saved2.use_count, 2);

    let imgs = storage
        .list_clipboard_items_filtered(Some("image"), false, 10)
        .expect("list images");
    assert_eq!(imgs.len(), 1);
    assert_eq!(imgs[0].image_width, Some(320));
    assert_eq!(imgs[0].image_height, Some(320));
    assert!(imgs[0].has_thumbnail);

    let data_url = storage
        .get_clipboard_thumbnail_data_url(&saved1.id)
        .expect("thumb query")
        .expect("thumb url");
    assert!(data_url.starts_with("data:image/png;base64,"));

    drop(storage);
    let _ = fs::remove_dir_all(&paths.root_dir);

    if hr.is_ok() {
        #[allow(unsafe_code)]
        unsafe {
            CoUninitialize();
        }
    }
}

#[cfg(target_os = "windows")]
#[test]
#[allow(clippy::too_many_lines)]
fn real_win32_clipboard_listener_captures_dedups_respects_privacy_and_pauses() {
    use crate::paste::clipboard_ops::tests::CLIPBOARD_TEST_LOCK;
    use crate::paste::clipboard_ops::{
        capture_snapshot, cf_exclude_monitor, clear_clipboard_if_seq_matches,
        current_sequence_number, restore_snapshot_if_seq_matches,
        write_external_clipboard_for_test,
    };

    let _lock = CLIPBOARD_TEST_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let orig = capture_snapshot(12 * 1024 * 1024).unwrap_or_default();

    let tmp = std::env::temp_dir().join(format!("panom_faz05_e2e_{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    let paths = AppPaths::from_root(tmp, false).expect("paths");
    let storage = Arc::new(StorageEngine::open(&paths).expect("storage"));

    let cfg = ClipboardMonitorConfig {
        debounce_ms: 25,
        ignored_processes: Vec::new(),
        ..Default::default()
    };
    let monitor = ClipboardMonitorEngine::start(
        cfg,
        paths.data_dir.clone(),
        Arc::clone(&storage),
        None,
        None,
    );
    assert!(monitor.telemetry().active);

    // 1. Copy normal text -> captured to encrypted SQLite
    let _ = write_external_clipboard_for_test("PanomFaz05CanliYakalama_XYZ", &[]).expect("copy 1");
    let t0 = Instant::now();
    let mut captured_ok = false;
    while t0.elapsed() < Duration::from_secs(2) {
        if !storage
            .search_clipboard_items("PanomFaz05CanliYakalama_XYZ", 5)
            .unwrap_or_default()
            .is_empty()
        {
            captured_ok = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    assert!(captured_ok, "Win32 listener failed to capture clipboard text");

    // 2. Duplicate copy merges into same record with use_count == 2
    let _ = write_external_clipboard_for_test("PanomFaz05TempBreak", &[]).expect("copy break");
    std::thread::sleep(Duration::from_millis(120));
    let _ = write_external_clipboard_for_test("PanomFaz05CanliYakalama_XYZ", &[]).expect("copy dup");
    let t1 = Instant::now();
    let mut merged = false;
    while t1.elapsed() < Duration::from_secs(2) {
        if let Ok(items) = storage.search_clipboard_items("PanomFaz05CanliYakalama_XYZ", 5)
            && items.first().is_some_and(|i| i.use_count >= 2)
        {
            merged = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    assert!(merged, "duplicate copy was not merged by listener");
    assert!(monitor.telemetry().deduped_count >= 1);

    // 3. Password-manager ExcludeClipboardContentFromMonitorProcessing marker -> MUST NOT save
    let excl = cf_exclude_monitor();
    let one = 1_u32.to_ne_bytes();
    let _ = write_external_clipboard_for_test("GizliBitwardenParolasi_NO_SAVE", &[(excl, &one)])
        .expect("copy private");
    let t2 = Instant::now();
    while t2.elapsed() < Duration::from_secs(2) {
        if monitor.telemetry().skipped_privacy_marker_count >= 1 {
            break;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    assert!(monitor.telemetry().skipped_privacy_marker_count >= 1);
    assert!(
        storage
            .search_clipboard_items("GizliBitwardenParolasi_NO_SAVE", 5)
            .unwrap_or_default()
            .is_empty()
    );

    // 4. Luhn Visa card -> captured masked + Secret Guard count incremented
    let _ = write_external_clipboard_for_test("4111 1111 1111 1111", &[]).expect("copy card");
    let t3 = Instant::now();
    while t3.elapsed() < Duration::from_secs(2) {
        if monitor.telemetry().secret_masked_count >= 1 {
            break;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    assert!(monitor.telemetry().secret_masked_count >= 1);
    let masked_list = storage
        .list_clipboard_items_filtered(Some("secret"), false, 10)
        .expect("secret filter");
    assert!(masked_list.iter().any(|i| i.preview == "•••• •••• •••• 1111"));

    // 5. Pause ignores copy; resume captures next copy
    let p_tel = monitor.pause(5);
    assert!(p_tel.paused);
    let _ = write_external_clipboard_for_test("DuraklatilmisKopya_SKIP", &[]).expect("copy paused");
    std::thread::sleep(Duration::from_millis(150));
    assert!(
        storage
            .search_clipboard_items("DuraklatilmisKopya_SKIP", 5)
            .unwrap_or_default()
            .is_empty()
    );

    let r_tel = monitor.resume();
    assert!(!r_tel.paused);
    let _ = write_external_clipboard_for_test("DevamEdenKopya_OK", &[]).expect("copy resumed");
    let t4 = Instant::now();
    let mut resumed_ok = false;
    while t4.elapsed() < Duration::from_secs(2) {
        if !storage
            .search_clipboard_items("DevamEdenKopya_OK", 5)
            .unwrap_or_default()
            .is_empty()
        {
            resumed_ok = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    assert!(resumed_ok, "resumed monitor did not capture text");

    monitor.stop();
    if orig.formats.is_empty() {
        let _ = clear_clipboard_if_seq_matches(None);
    } else {
        let cur = current_sequence_number();
        let _ = restore_snapshot_if_seq_matches(&orig, cur);
    }
    drop(storage);
    let _ = fs::remove_dir_all(&paths.root_dir);
}

#[test]
fn tckn_negative_diff_and_embedded_secret_and_spaced_otp_and_vkn_and_incognito() {
    // Boundary TCKN where odd_sum*7 < even_sum (odd=1, even=36):
    // 190909090 -> (7 - 36).rem_euclid(10) = 1, sum(1..0)=38%10=8 -> 19090909018 is VALID
    assert!(is_valid_tckn("19090909018"));
    // Old buggy wrapping_sub gave ((7u32.wrapping_sub(36)) % 10) = (4294967267 % 10) = 7:
    assert!(!is_valid_tckn("19090909074"));

    // Embedded card & TCKN in short multi-word text
    let emb_card = classify_text("Ödeme Kartım: 4111 1111 1111 1111");
    assert!(emb_card.is_secret);
    assert_eq!(emb_card.secret_kind, Some("card"));
    assert_eq!(emb_card.masked_preview.as_deref(), Some("•••• •••• •••• 1111"));

    let emb_tckn = classify_text("TCKN: 10000000146");
    assert!(emb_tckn.is_secret);
    assert_eq!(emb_tckn.secret_kind, Some("tckn"));
    assert!(
        emb_tckn
            .masked_preview
            .as_deref()
            .is_some_and(|p| p.ends_with(" (tckn)"))
    );

    // Spaced & dashed OTP codes
    let otp_space = classify_text("849 201");
    assert!(otp_space.is_secret);
    assert_eq!(otp_space.content_type, "otp");
    let otp_dash = classify_text("1234-5678");
    assert!(otp_dash.is_secret);
    assert_eq!(otp_dash.content_type, "otp");

    // Tagged VKN & URL domain extraction
    let vkn_cls = classify_text("VKN: 1234567890");
    assert_eq!(vkn_cls.content_type, "vkn");
    assert!(!vkn_cls.is_secret);
    assert_eq!(
        extract_url_domain("https://github.com/tauri-apps/tauri?q=1"),
        Some("github.com".to_owned())
    );
    assert_eq!(
        extract_url_domain("http://user@Sub.Domain.TR:8443/path"),
        Some("sub.domain.tr".to_owned())
    );

    // Incognito browser detector (browsers only, never random notepad titles)
    assert!(is_incognito_browser_window(
        Some("msedge.exe"),
        Some("Banka Giriş - [InPrivate] - Microsoft Edge")
    ));
    assert!(is_incognito_browser_window(
        Some("chrome.exe"),
        Some("Gizli sekme - Google Chrome")
    ));
    assert!(is_incognito_browser_window(
        Some("chrome.exe"),
        Some("Banka - Google Chrome (Gizli)")
    ));
    assert!(is_incognito_browser_window(
        Some("chrome.exe"),
        Some("Sayfa - Chrome (Inkognito)")
    ));
    assert!(!is_incognito_browser_window(
        Some("chrome.exe"),
        Some("Gizli Bahçe - Google Chrome")
    ));
    assert!(!is_incognito_browser_window(
        Some("notepad.exe"),
        Some("Gizli notlarım.txt - Not Defteri")
    ));
}

#[test]
fn config_persistence_corrupt_recovery_and_validation_work() {
    let tmp = std::env::temp_dir().join(format!("panom_mon_cfg_{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    fs::create_dir_all(&tmp).expect("mkdir");

    let custom = ClipboardMonitorConfig {
        debounce_ms: 5,       // clamped to 20
        max_text_kb: 999_999, // clamped to 16_384
        max_image_mb: 1,      // clamped to 2
        secret_wipe_secs: 1,  // clamped to 5
        ignore_incognito_browsers: false,
        ignored_processes: vec![" MyVault.EXE ".to_owned(), "myvault.exe".to_owned()],
        ..Default::default()
    }
    .validated();
    assert_eq!(custom.debounce_ms, 20);
    assert_eq!(custom.max_text_kb, 16_384);
    assert_eq!(custom.max_image_mb, 2);
    assert_eq!(custom.secret_wipe_secs, 5);
    assert_eq!(custom.ignored_processes, vec!["myvault.exe".to_owned()]);

    custom.save_to_dir(&tmp).expect("save cfg");
    let loaded = ClipboardMonitorConfig::load_from_dir(&tmp);
    assert_eq!(loaded, custom);

    fs::write(tmp.join("clipboard_monitor_config.json"), b"{invalid json").expect("corrupt");
    let recovered = ClipboardMonitorConfig::load_from_dir(&tmp);
    assert_eq!(recovered, ClipboardMonitorConfig::default());

    let _ = fs::remove_dir_all(&tmp);
}

#[cfg(target_os = "windows")]
#[test]
fn wic_png_to_dib_works_on_fresh_thread_without_manual_com_init_and_supports_alphabitfields() {
    use super::wic_codec::{png_to_dib_bytes, process_clipboard_image, wrap_dib_as_bmp};

    // BI_ALPHABITFIELDS (compression == 6) header must add 16-byte RGBA mask offset (14+40+16 = 70)
    let mut alpha_dib = vec![0_u8; 60];
    alpha_dib[0..4].copy_from_slice(&40_u32.to_le_bytes());
    alpha_dib[14..16].copy_from_slice(&32_u16.to_le_bytes());
    alpha_dib[16..20].copy_from_slice(&6_u32.to_le_bytes());
    let bmp_hdr = wrap_dib_as_bmp(&alpha_dib).expect("alphabitfields wrap");
    let off_bits = u32::from_le_bytes([bmp_hdr[10], bmp_hdr[11], bmp_hdr[12], bmp_hdr[13]]);
    assert_eq!(off_bits, 70);

    // Build synthetic 16x16 BI_RGB DIB and convert to PNG first
    let (w, h) = (16_u32, 16_u32);
    let mut dib = Vec::with_capacity(40 + (w * h * 4) as usize);
    dib.extend_from_slice(&40_u32.to_le_bytes());
    dib.extend_from_slice(&16_i32.to_le_bytes());
    dib.extend_from_slice(&16_i32.to_le_bytes());
    dib.extend_from_slice(&1_u16.to_le_bytes());
    dib.extend_from_slice(&32_u16.to_le_bytes());
    dib.extend_from_slice(&0_u32.to_le_bytes());
    dib.extend_from_slice(&(w * h * 4).to_le_bytes());
    dib.extend_from_slice(&[0_u8; 16]);
    dib.resize(40 + (w * h * 4) as usize, 0xCC);

    // Run directly inside a brand-new OS thread with ZERO manual CoInitializeEx (simulates Tokio spawn_blocking)
    let png = std::thread::spawn(move || {
        let proc = process_clipboard_image(None, Some(&dib), 1024 * 1024).expect("worker wic");
        proc.png_bytes
    })
    .join()
    .expect("thread 1 join");

    let dib_out = std::thread::spawn(move || png_to_dib_bytes(&png).expect("worker png_to_dib"))
        .join()
        .expect("thread 2 join");
    assert_eq!(dib_out.len(), 40 + (16 * 16 * 4));
}

#[cfg(target_os = "windows")]
#[test]
fn zero_trace_policy_and_cancellable_sequence_wipe_scheduler_work() {
    use super::{MonitorStats, SecretWipeScheduler, process_sequence_update};
    use crate::paste::clipboard_ops::tests::CLIPBOARD_TEST_LOCK;
    use crate::paste::clipboard_ops::{
        capture_snapshot, clear_clipboard_if_seq_matches, current_sequence_number,
        read_clipboard_text_preview, restore_snapshot_if_seq_matches,
        write_external_clipboard_for_test,
    };

    let _lock = CLIPBOARD_TEST_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let orig = capture_snapshot(12 * 1024 * 1024).unwrap_or_default();

    let tmp = std::env::temp_dir().join(format!("panom_zt_wipe_{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    let paths = AppPaths::from_root(tmp, false).expect("paths");
    let storage = StorageEngine::open(&paths).expect("storage");

    let cfg = ClipboardMonitorConfig {
        secret_guard_policy: SecretGuardPolicy::ZeroTraceWipeOnly,
        ignored_processes: Vec::new(),
        ..Default::default()
    };
    let stats = MonitorStats::default();
    let scheduler = SecretWipeScheduler::start(None);

    // 1. ZeroTraceWipeOnly MUST increment secret_zero_trace_count and write 0 rows to SQLite
    let s1 = write_external_clipboard_for_test("4111 1111 1111 1111", &[]).expect("copy secret");
    process_sequence_update(s1, &cfg, &stats, &storage, &scheduler, None, None);
    assert_eq!(
        stats
            .secret_zero_trace_count
            .load(std::sync::atomic::Ordering::Relaxed),
        1
    );
    assert!(storage.list_clipboard_items(10).expect("list").is_empty());

    // 2. Modified clipboard BEFORE wipe deadline MUST NOT be wiped
    let s_old = write_external_clipboard_for_test("OLD_SECRET_1", &[]).expect("old secret");
    scheduler.schedule_ms(s_old, 90);
    let _s_new = write_external_clipboard_for_test("USER_NEW_SAFE_TEXT", &[]).expect("new text");
    std::thread::sleep(Duration::from_millis(160));
    assert_eq!(
        read_clipboard_text_preview(32).map(|(p, _)| p),
        Some("USER_NEW_SAFE_TEXT".to_owned())
    );

    // 3. Unmodified clipboard IS wiped automatically when sequence matches
    let s_wipe = write_external_clipboard_for_test("AUTO_WIPE_ME", &[]).expect("wipe target");
    scheduler.schedule_ms(s_wipe, 70);
    let t0 = Instant::now();
    let mut wiped = false;
    while t0.elapsed() < Duration::from_secs(2) {
        if read_clipboard_text_preview(32).is_none() {
            wiped = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(wiped, "unmodified clipboard was not auto-wiped by scheduler");

    // 4. Stopping scheduler cancels long pending 60s jobs immediately
    scheduler.schedule(999_999, 60);
    let t_stop = Instant::now();
    scheduler.stop();
    assert!(t_stop.elapsed() < Duration::from_millis(500));

    if orig.formats.is_empty() {
        let _ = clear_clipboard_if_seq_matches(None);
    } else {
        let cur = current_sequence_number();
        let _ = restore_snapshot_if_seq_matches(&orig, cur);
    }
    drop(storage);
    let _ = fs::remove_dir_all(&paths.root_dir);
}

#[cfg(target_os = "windows")]
#[test]
#[allow(clippy::too_many_lines)]
fn privacy_markers_oversize_hdrop_files_and_png_priority_capture_work() {
    use super::wic_codec::process_clipboard_image;
    use super::{MonitorStats, SecretWipeScheduler, process_sequence_update};
    use crate::paste::clipboard_ops::tests::CLIPBOARD_TEST_LOCK;
    use crate::paste::clipboard_ops::{
        build_hdrop_bytes_for_test, capture_snapshot, cf_can_include_history,
        cf_can_upload_cloud, cf_png_format, clear_clipboard_if_seq_matches,
        current_sequence_number, register_test_format, restore_snapshot_if_seq_matches,
        write_clipboard_image_png, write_external_clipboard_for_test,
        write_external_clipboard_formats_only_for_test,
    };

    let _lock = CLIPBOARD_TEST_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let orig = capture_snapshot(12 * 1024 * 1024).unwrap_or_default();

    let tmp = std::env::temp_dir().join(format!("panom_adv_cap_{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    let paths = AppPaths::from_root(tmp, false).expect("paths");
    let storage = StorageEngine::open(&paths).expect("storage");
    let scheduler = SecretWipeScheduler::start(None);
    let stats = MonitorStats::default();
    let cfg = ClipboardMonitorConfig {
        max_text_kb: 1, // validated() clamps min to 64 KB
        ignored_processes: Vec::new(),
        ..Default::default()
    }
    .validated();

    // A. All privacy markers MUST be skipped without saving
    let zero_dword = 0_u32.to_ne_bytes();
    let privacy_markers = [
        (cf_can_include_history(), zero_dword.as_slice()),
        (register_test_format("Clipboard Viewer Ignore\0"), b"1"),
        (register_test_format("AutoGenerated\0"), b"1"),
        (register_test_format("org.nspasteboard.ConcealedType\0"), b"1"),
        (register_test_format("org.nspasteboard.TransientType\0"), b"1"),
        (register_test_format("org.nspasteboard.AutoGeneratedType\0"), b"1"),
        (register_test_format("x-kde-passwordManagerHint\0"), b"secret"),
    ];
    for (idx, (fmt, payload)) in privacy_markers.iter().enumerate() {
        let secret = format!("MarkerSecret_{idx}_NO_SAVE");
        let seq = write_external_clipboard_for_test(&secret, &[(*fmt, *payload)]).expect("seed");
        process_sequence_update(seq, &cfg, &stats, &storage, &scheduler, None, None);
        assert!(
            storage
                .search_clipboard_items(&secret, 5)
                .expect("search")
                .is_empty(),
            "privacy marker {idx} leaked into DB"
        );
    }
    assert_eq!(
        stats
            .skipped_privacy_marker_count
            .load(std::sync::atomic::Ordering::Relaxed),
        u64::try_from(privacy_markers.len()).unwrap_or(0)
    );

    // B. CanUploadClipboardContentToCloudClipboard == 0 saves with local_only == true
    let cloud_zero = write_external_clipboard_for_test(
        "LocalOnlyClip_Check_99",
        &[(cf_can_upload_cloud(), &zero_dword)],
    )
    .expect("cloud opt-out");
    process_sequence_update(cloud_zero, &cfg, &stats, &storage, &scheduler, None, None);
    let local_hits = storage
        .search_clipboard_items("LocalOnlyClip_Check_99", 5)
        .expect("local search");
    assert_eq!(local_hits.len(), 1);
    assert!(local_hits[0].local_only);

    // C. Oversize text (> 64 KB validated min) increments skipped_oversize_count
    let giant = "Z".repeat(70 * 1024);
    let over_seq = write_external_clipboard_for_test(&giant, &[]).expect("oversize");
    process_sequence_update(over_seq, &cfg, &stats, &storage, &scheduler, None, None);
    assert_eq!(
        stats
            .skipped_oversize_count
            .load(std::sync::atomic::Ordering::Relaxed),
        1
    );

    // D. CF_HDROP + CF_UNICODETEXT -> CF_HDROP wins!
    let hdrop_payload = build_hdrop_bytes_for_test(&[r"C:\Temp\rapor.pdf", r"C:\Temp\fatura.xlsx"]);
    let hdrop_seq = write_external_clipboard_for_test(
        "MetinOnceligiOlmamali_HDROP_Kazanmali",
        &[(15_u32, &hdrop_payload)],
    )
    .expect("hdrop");
    process_sequence_update(hdrop_seq, &cfg, &stats, &storage, &scheduler, None, None);
    assert_eq!(
        stats
            .files_captured_count
            .load(std::sync::atomic::Ordering::Relaxed),
        1
    );
    let file_items = storage
        .list_clipboard_items_filtered(Some("files"), false, 10)
        .expect("files list");
    assert_eq!(file_items.len(), 1);
    assert!(file_items[0].preview.contains("rapor.pdf"));

    // E. PNG + CF_UNICODETEXT (e.g. browser Copy Image) -> PNG image wins + PNG paste roundtrip!
    let mut dib = vec![0_u8; 40 + (8 * 8 * 4)];
    dib[0..4].copy_from_slice(&40_u32.to_le_bytes());
    dib[4..8].copy_from_slice(&8_i32.to_le_bytes());
    dib[8..12].copy_from_slice(&8_i32.to_le_bytes());
    dib[12..14].copy_from_slice(&1_u16.to_le_bytes());
    dib[14..16].copy_from_slice(&32_u16.to_le_bytes());
    let processed = process_clipboard_image(None, Some(&dib), 1024 * 1024).expect("make png");
    let png_seq = write_external_clipboard_for_test(
        "https://example.com/alt-text-should-not-win",
        &[(cf_png_format(), &processed.png_bytes)],
    )
    .expect("png + text");
    process_sequence_update(png_seq, &cfg, &stats, &storage, &scheduler, None, None);
    assert_eq!(
        stats
            .image_captured_count
            .load(std::sync::atomic::Ordering::Relaxed),
        1
    );

    // Test write_clipboard_image_png also writes PNG + CF_DIB cleanly & records internal seq for FAZ-43 echo dedup
    let paste_img_seq =
        write_clipboard_image_png(&processed.png_bytes, Some(&dib), false).expect("write image");
    assert!(paste_img_seq > 0);
    assert!(crate::paste::clipboard_ops::is_internal_clipboard_seq(paste_img_seq));
    // Test formats-only empty write behaves cleanly when wiped
    let _ = write_external_clipboard_formats_only_for_test(&[(cf_png_format(), &processed.png_bytes)])
        .expect("png only");

    scheduler.stop();
    if orig.formats.is_empty() {
        let _ = clear_clipboard_if_seq_matches(None);
    } else {
        let cur = current_sequence_number();
        let _ = restore_snapshot_if_seq_matches(&orig, cur);
    }
    drop(storage);
    let _ = fs::remove_dir_all(&paths.root_dir);
}

#[test]
fn env_and_json_api_keys_are_detected_and_masked_accurately() {
    let env_cls = classify_text("OPENAI_API_KEY=sk-proj-AbC91xYz23MnOpQr45StUvWx67ZaBcDe89GhIj");
    assert!(env_cls.is_secret);
    assert_eq!(env_cls.secret_kind, Some("api_key"));
    let env_prev = env_cls.masked_preview.expect("masked env preview");
    assert!(env_prev.starts_with("sk-proj"));
    assert!(!env_prev.contains("OPENAI_API_KEY"));
    assert!(!env_prev.contains("StUvWx"));

    let json_cls =
        classify_text(r#"{"api_key":"sk-ant-api03-Xy9Kp2Lm4Nq7Rs8Tu0Vw1Za3Bc5De7Fg9Hi"}"#);
    assert!(json_cls.is_secret);
    assert_eq!(json_cls.secret_kind, Some("api_key"));
    let json_prev = json_cls.masked_preview.expect("masked json preview");
    assert!(json_prev.starts_with("sk-ant-"));
    assert!(!json_prev.contains("api_key"));

    let auth_cls = classify_text(
        "Authorization: Bearer eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9.eyJzdWIiOiIxMjM0NTY3ODkwIiwibmFtZSI6IlBhbm9tIn0.K7f9Qp2Lm4Rs8Tu0Vw1Za3",
    );
    assert!(auth_cls.is_secret);
    assert_eq!(auth_cls.secret_kind, Some("jwt_token"));
}

#[cfg(target_os = "windows")]
#[test]
#[allow(clippy::too_many_lines)]
fn safe_live_preview_masks_secrets_respects_markers_and_photoshop_dib_captures() {
    use super::win32_listener::platform::capture_clipboard_payload_fast;
    use super::win32_listener::{CapturedClipboardPayload, FastCaptureOutcome};
    use super::{
        MonitorStats, SecretWipeScheduler, process_sequence_update, read_safe_live_clipboard_preview,
    };
    use crate::paste::clipboard_ops::tests::CLIPBOARD_TEST_LOCK;
    use crate::paste::clipboard_ops::{
        capture_snapshot, cf_can_include_history, cf_exclude_monitor,
        clear_clipboard_if_seq_matches, current_sequence_number, is_internal_clipboard_seq,
        restore_snapshot_if_seq_matches, write_clipboard_text,
        write_external_clipboard_for_test, write_external_clipboard_formats_only_for_test,
    };

    let _lock = CLIPBOARD_TEST_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let orig = capture_snapshot(12 * 1024 * 1024).unwrap_or_default();

    let cfg = ClipboardMonitorConfig {
        ignored_processes: Vec::new(),
        ..Default::default()
    };

    // 1. Live clipboard with KeePass/Win11 privacy markers MUST return None from safe preview!
    let zero_dword = 0_u32.to_ne_bytes();
    let one_dword = 1_u32.to_ne_bytes();
    let _ = write_external_clipboard_for_test(
        "SuperGizliBitwardenParolasi",
        &[(cf_exclude_monitor(), &one_dword)],
    )
    .expect("seed exclude marker");
    assert!(read_safe_live_clipboard_preview(180, &cfg).is_none());

    let _ = write_external_clipboard_for_test(
        "CanIncludeZeroSecret",
        &[(cf_can_include_history(), &zero_dword)],
    )
    .expect("seed canInclude=0");
    assert!(read_safe_live_clipboard_preview(180, &cfg).is_none());

    // 2. Live clipboard credit card MUST be masked in PopupShell row #1!
    let card_seq = write_external_clipboard_for_test("4111 1111 1111 1111", &[]).expect("card");
    let card_prev = read_safe_live_clipboard_preview(180, &cfg).expect("masked card preview");
    assert_eq!(card_prev.0, "•••• •••• •••• 1111");
    assert!(card_prev.2);

    // 3. SecretWipeScheduler exposes pending wipe deadline only while clipboard seq matches
    let scheduler = SecretWipeScheduler::start(None);
    scheduler.schedule(card_seq, 30);
    let (rem, until_ms) = scheduler.next_pending_wipe().expect("pending wipe active");
    assert!((1..=30).contains(&rem));
    assert!(until_ms > 0);

    // 4. Normal live text passes unmasked with is_sensitive == false and invalidates old wipe seq
    let _ = write_external_clipboard_for_test("Merhaba   Panom  Test", &[]).expect("normal text");
    assert!(scheduler.next_pending_wipe().is_none());
    let norm_prev = read_safe_live_clipboard_preview(180, &cfg).expect("normal preview");
    assert_eq!(norm_prev.0, "Merhaba Panom Test");
    assert!(!norm_prev.2);
    scheduler.stop();

    // 5. Recovery key written via write_clipboard_text(..., true) marks internal_seq + Win11 flags
    let rec_seq = write_clipboard_text("AAAA1111-BBBB2222-CCCC3333-DDDD4444", true)
        .expect("sensitive copy");
    assert!(is_internal_clipboard_seq(rec_seq));
    assert!(read_safe_live_clipboard_preview(180, &cfg).is_none());
    let tmp = std::env::temp_dir().join(format!("panom_rec_skip_{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    let paths = AppPaths::from_root(tmp, false).expect("paths");
    let storage = StorageEngine::open(&paths).expect("storage");
    let stats = MonitorStats::default();
    let sched2 = SecretWipeScheduler::start(None);
    process_sequence_update(rec_seq, &cfg, &stats, &storage, &sched2, None, None);
    assert!(storage.list_clipboard_items(10).expect("empty").is_empty());
    sched2.stop();

    // 6. Photoshop DIB-only capture works, whereas Excel text+DIB keeps Unicode text!
    let mut dib = vec![0_u8; 40 + (4 * 4 * 4)];
    dib[0..4].copy_from_slice(&40_u32.to_le_bytes());
    dib[4..8].copy_from_slice(&4_i32.to_le_bytes());
    dib[8..12].copy_from_slice(&4_i32.to_le_bytes());
    dib[12..14].copy_from_slice(&1_u16.to_le_bytes());
    dib[14..16].copy_from_slice(&32_u16.to_le_bytes());

    let ps_seq = write_external_clipboard_formats_only_for_test(&[(8_u32, &dib)]).expect("dib only");
    match capture_clipboard_payload_fast(
        ps_seq,
        true,
        true,
        1024 * 1024,
        5 * 1024 * 1024,
        Some("photoshop.exe".to_owned()),
        Some("Canvas.psd".to_owned()),
    ) {
        FastCaptureOutcome::Captured(cap) => {
            assert!(matches!(cap.payload, CapturedClipboardPayload::Image { .. }));
        }
        other => panic!("Photoshop DIB capture failed: {other:?}"),
    }

    let xl_seq = write_external_clipboard_for_test("A1\tB1\r\n100\t200", &[(8_u32, &dib)])
        .expect("excel cell");
    match capture_clipboard_payload_fast(
        xl_seq,
        true,
        true,
        1024 * 1024,
        5 * 1024 * 1024,
        Some("excel.exe".to_owned()),
        Some("Kitap1.xlsx".to_owned()),
    ) {
        FastCaptureOutcome::Captured(cap) => {
            assert!(matches!(cap.payload, CapturedClipboardPayload::Text { .. }));
        }
        other => panic!("Excel text+DIB capture failed: {other:?}"),
    }

    if orig.formats.is_empty() {
        let _ = clear_clipboard_if_seq_matches(None);
    } else {
        let cur = current_sequence_number();
        let _ = restore_snapshot_if_seq_matches(&orig, cur);
    }
    drop(storage);
    let _ = fs::remove_dir_all(&paths.root_dir);
}

#[test]
fn faz69_process_flood_guard_and_sensitive_expire_config_work() {
    let mut fg = super::ProcessFloodGuard::default();
    let t0 = std::time::Instant::now();
    for i in 0..6 {
        assert!(
            !fg.should_coalesce_at(Some("rdpclip.exe"), t0 + std::time::Duration::from_millis(i * 100))
        );
    }
    assert!(fg.should_coalesce_at(Some("rdpclip.exe"), t0 + std::time::Duration::from_millis(700)));
    assert!(!fg.should_coalesce_at(Some("notepad.exe"), t0 + std::time::Duration::from_millis(750)));
    assert!(!fg.should_coalesce_at(Some("rdpclip.exe"), t0 + std::time::Duration::from_secs(3)));

    let cfg = super::ClipboardMonitorConfig {
        sensitive_auto_expire_mins: Some(15),
        ..Default::default()
    }
    .validated();
    assert_eq!(cfg.sensitive_auto_expire_mins, Some(15));
    let zero_cfg = super::ClipboardMonitorConfig {
        sensitive_auto_expire_mins: Some(0),
        ..Default::default()
    }
    .validated();
    assert_eq!(zero_cfg.sensitive_auto_expire_mins, None);
}
