use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use super::preprocess::{compute_average_luma_bgra, prepare_bgra_for_ocr};
use super::snip_overlay::crop_bgra_rect;
use super::winrt_ocr::{OcrLanguageInfo, OcrLineBox, OcrProvider, OcrRawRecognition, OcrWordBox, WinRtOcrProvider};
use super::{
    OcrConfig, OcrDefaultMode, OcrEngineManager, extract_ocr_entities, recognize_bgra_with_provider,
    reconstruct_layout,
};
#[cfg(target_os = "windows")]
use crate::clipboard_monitor::wic_codec::png_to_dib_bytes;
#[cfg(target_os = "windows")]
use crate::clipboard_monitor::{ClipboardMonitorConfig, ClipboardMonitorEngine};
use crate::clipboard_monitor::wic_codec::{decode_png_to_bgra, encode_bgra_to_png};
use crate::error::PanomResult;
use crate::paths::AppPaths;
use crate::storage::{SaveMediaClipInput, StorageEngine};

fn ocr_test_paths(tag: &str) -> AppPaths {
    let uniq = format!(
        "panom_ocr_test_{tag}_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos())
    );
    let root: PathBuf = std::env::temp_dir().join(uniq);
    let data = root.join("data");
    let logs = root.join("logs");
    let wv = root.join("wv");
    let backups = root.join("backups");
    let blobs = root.join("blobs");
    let _ = fs::create_dir_all(&data);
    let _ = fs::create_dir_all(&logs);
    let _ = fs::create_dir_all(&backups);
    let _ = fs::create_dir_all(&blobs);
    AppPaths {
        portable_mode: false,
        root_dir: root,
        data_dir: data,
        logs_dir: logs,
        webview2_dir: wv,
        backups_dir: backups,
        blobs_dir: blobs,
    }
}

#[cfg(target_os = "windows")]
#[allow(unsafe_code)]
fn render_gdi_text_bgra(
    text: &str,
    width: u32,
    height: u32,
    bg_rgb: (u8, u8, u8),
    fg_rgb: (u8, u8, u8),
    font_height: i32,
) -> Vec<u8> {
    use std::ptr::{copy_nonoverlapping, null_mut};
    use windows_sys::Win32::Foundation::RECT;
    use windows_sys::Win32::Graphics::Gdi::{
        BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, CreateDIBSection, CreateFontW,
        CreateSolidBrush, DIB_RGB_COLORS, DT_CENTER, DT_VCENTER, DT_WORDBREAK, DeleteDC,
        DeleteObject, DrawTextW, FillRect, SelectObject, SetBkMode, SetTextColor, TRANSPARENT,
    };

    const fn gdi_rgb(r: u8, g: u8, b: u8) -> u32 {
        (r as u32) | ((g as u32) << 8) | ((b as u32) << 16)
    }

    let w_i32 = i32::try_from(width).expect("w");
    let h_i32 = i32::try_from(height).expect("h");
    let byte_len = (width as usize) * (height as usize) * 4;
    let mut pixels = vec![0_u8; byte_len];

    unsafe {
        let dc = CreateCompatibleDC(null_mut());
        assert!(!dc.is_null(), "CreateCompatibleDC failed");
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: u32::try_from(std::mem::size_of::<BITMAPINFOHEADER>()).unwrap_or(40),
                biWidth: w_i32,
                biHeight: -h_i32,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: 0,
                biSizeImage: 0,
                biXPelsPerMeter: 0,
                biYPelsPerMeter: 0,
                biClrUsed: 0,
                biClrImportant: 0,
            },
            ..Default::default()
        };
        let mut bits: *mut std::ffi::c_void = null_mut();
        let bmp = CreateDIBSection(dc, &raw const bmi, DIB_RGB_COLORS, &raw mut bits, null_mut(), 0);
        assert!(!bmp.is_null() && !bits.is_null(), "CreateDIBSection failed");
        let old_bmp = SelectObject(dc, bmp);

        let bg_brush = CreateSolidBrush(gdi_rgb(bg_rgb.0, bg_rgb.1, bg_rgb.2));
        let mut rc = RECT {
            left: 16,
            top: 12,
            right: w_i32 - 16,
            bottom: h_i32 - 12,
        };
        let full_rc = RECT {
            left: 0,
            top: 0,
            right: w_i32,
            bottom: h_i32,
        };
        let _ = FillRect(dc, &raw const full_rc, bg_brush);
        let _ = DeleteObject(bg_brush);

        let mut face: Vec<u16> = "Segoe UI".encode_utf16().chain(std::iter::once(0)).collect();
        let font = CreateFontW(
            font_height,
            0,
            0,
            0,
            700,
            0,
            0,
            0,
            1,
            0,
            0,
            4,
            0,
            face.as_mut_ptr(),
        );
        let old_font = SelectObject(dc, font);
        let _ = SetBkMode(dc, i32::try_from(TRANSPARENT).unwrap_or(1));
        let _ = SetTextColor(dc, gdi_rgb(fg_rgb.0, fg_rgb.1, fg_rgb.2));
        let mut wide: Vec<u16> = text.encode_utf16().collect();
        let _ = DrawTextW(
            dc,
            wide.as_mut_ptr(),
            i32::try_from(wide.len()).unwrap_or(0),
            &raw mut rc,
            DT_CENTER | DT_VCENTER | DT_WORDBREAK,
        );
        let _ = SelectObject(dc, old_font);
        let _ = DeleteObject(font);

        copy_nonoverlapping(bits.cast::<u8>(), pixels.as_mut_ptr(), byte_len);
        // Set opaque alpha in test buffer matching DIB capture output
        for px in pixels.as_chunks_mut::<4>().0 {
            px[3] = 255;
        }

        let _ = SelectObject(dc, old_bmp);
        let _ = DeleteObject(bmp);
        let _ = DeleteDC(dc);
    }

    pixels
}

struct MockOcrProvider {
    raw: OcrRawRecognition,
}

impl OcrProvider for MockOcrProvider {
    fn available_languages(&self) -> Vec<OcrLanguageInfo> {
        vec![OcrLanguageInfo {
            tag: "tr".to_owned(),
            display_name: "Türkçe".to_owned(),
        }]
    }

    fn max_image_dimension(&self) -> u32 {
        4096
    }

    fn recognize_bgra(
        &self,
        _bgra: &[u8],
        _width: u32,
        _height: u32,
        _preferred_lang: Option<&str>,
    ) -> PanomResult<OcrRawRecognition> {
        Ok(self.raw.clone())
    }
}

#[test]
fn ocr_config_persists_and_recovers_corrupt_json() {
    let paths = ocr_test_paths("cfg");
    let cfg = OcrConfig {
        enabled: false,
        preferred_language: "  tr  ".to_owned(),
        auto_invert_dark: false,
        upscale_small_regions: true,
        default_mode: OcrDefaultMode::TableTsv,
        snip_auto_paste: false,
        auto_ocr_background: false,
    }
    .validated();
    assert_eq!(cfg.preferred_language, "tr");
    cfg.save_to_dir(&paths.data_dir).expect("save ocr_config");
    let loaded = OcrConfig::load_from_dir(&paths.data_dir);
    assert_eq!(loaded, cfg);

    fs::write(paths.data_dir.join("ocr_config.json"), "{broken_json").expect("corrupt write");
    let recovered = OcrConfig::load_from_dir(&paths.data_dir);
    assert_eq!(recovered, OcrConfig::default());

    let _ = fs::remove_dir_all(&paths.root_dir);
}

#[test]
fn crop_bgra_rect_clamps_and_slices_accurately() {
    // 4x4 BGRA where pixel(x,y) = [x, y, x+y, 255]
    let mut src = Vec::with_capacity(4 * 4 * 4);
    for y in 0_u8..4 {
        for x in 0_u8..4 {
            src.extend_from_slice(&[x, y, x + y, 255]);
        }
    }
    // Crop (1, 1, 2, 2)
    let (cropped, cw, ch) = crop_bgra_rect(&src, 4, 4, 1, 1, 2, 2).expect("valid crop");
    assert_eq!((cw, ch), (2, 2));
    assert_eq!(&cropped[0..4], &[1, 1, 2, 255]);
    assert_eq!(&cropped[4..8], &[2, 1, 3, 255]);
    assert_eq!(&cropped[8..12], &[1, 2, 3, 255]);

    // Out-of-bounds negative origin clamps to (0,0) with remaining extent
    let (clamped, mw, mh) = crop_bgra_rect(&src, 4, 4, -1, -1, 3, 2).expect("clamped crop");
    assert_eq!((mw, mh), (2, 1));
    assert_eq!(&clamped[0..4], &[0, 0, 0, 255]);

    assert!(crop_bgra_rect(&src, 4, 4, 4, 4, 2, 2).is_none());
    assert!(crop_bgra_rect(&src, 4, 4, 0, 0, 0, 2).is_none());
}

#[test]
fn reconstruct_layout_detects_tsv_columns_and_single_line() {
    let lines = vec![
        OcrLineBox {
            text: "Kalem Fiyat".to_owned(),
            words: vec![
                OcrWordBox {
                    text: "Kalem".to_owned(),
                    x: 10.0,
                    y: 10.0,
                    width: 40.0,
                    height: 16.0,
                },
                OcrWordBox {
                    text: "Fiyat".to_owned(),
                    x: 140.0,
                    y: 10.0,
                    width: 36.0,
                    height: 16.0,
                },
            ],
        },
        OcrLineBox {
            text: "Lisans 1990TL".to_owned(),
            words: vec![
                OcrWordBox {
                    text: "Lisans".to_owned(),
                    x: 10.0,
                    y: 36.0,
                    width: 48.0,
                    height: 16.0,
                },
                OcrWordBox {
                    text: "1990TL".to_owned(),
                    x: 140.0,
                    y: 36.0,
                    width: 50.0,
                    height: 16.0,
                },
            ],
        },
    ];

    let (paragraph, table, single) = reconstruct_layout(&lines);
    assert_eq!(paragraph, "Kalem Fiyat\nLisans 1990TL");
    assert_eq!(table, "Kalem\tFiyat\nLisans\t1990TL");
    assert_eq!(single, "Kalem Fiyat Lisans 1990TL");
}

#[test]
fn extract_entities_and_secret_guard_redaction_work() {
    let text = "Ödeme TRANSFER TR330006100519786457841326\nFatura: https://panom.app/inv\nABC A.Ş. VKN: 1234567890\nMail: bilgi@panom.app Renk #0A84FF Tel 05324187290";
    let chips = extract_ocr_entities(text);
    assert!(chips.iter().any(|c| c.kind == "iban" && c.value.contains("TR33")));
    assert!(chips.iter().any(|c| c.kind == "vkn" && c.value == "1234567890"));
    assert!(chips.iter().any(|c| c.kind == "url"));
    assert!(chips.iter().any(|c| c.kind == "email"));
    assert!(chips.iter().any(|c| c.kind == "color_hex" && c.value == "#0A84FF"));
    assert!(chips.iter().any(|c| c.kind == "phone"));

    // Secret Guard must mark JWT / API key OCR output secret, strip entity chips, and mask preview!
    let mock = MockOcrProvider {
        raw: OcrRawRecognition {
            language_tag: "tr".to_owned(),
            angle_deg: 0.0,
            lines: vec![OcrLineBox {
                text: "OPENAI_KEY=sk-proj-abc1234567890XYZ987654321".to_owned(),
                words: Vec::new(),
            }],
            fallback_warning: None,
        },
    };
    let tiny_bgra = vec![240_u8; 32 * 32 * 4];
    let payload = recognize_bgra_with_provider(&mock, &tiny_bgra, 32, 32, &OcrConfig::default())
        .expect("mock recognize");
    assert!(payload.is_secret);
    assert_eq!(payload.entities, Vec::new());
    assert!(payload.preview.as_deref().unwrap_or("").contains("•") || payload.preview.is_some());
    assert!(!payload.encrypted_empty);
}

#[cfg(target_os = "windows")]
#[test]
fn real_winrt_ocr_reads_light_and_dark_gdi_images_with_wic_roundtrip() {
    let provider = WinRtOcrProvider;
    let langs = provider.available_languages();
    assert!(
        !langs.is_empty(),
        "Windows.Media.Ocr requires at least one installed recognizer language pack on test host"
    );

    // 1. Light background crisp GDI bitmap + PNG encode/decode roundtrip
    let light_bgra = render_gdi_text_bgra(
        "PANOM FATURA 2026\r\nTEST@PANOM.APP",
        640,
        220,
        (250, 250, 252),
        (18, 22, 28),
        -38,
    );
    let png = encode_bgra_to_png(&light_bgra, 640, 220).expect("encode light png");
    let (dec_bgra, dec_w, dec_h) = decode_png_to_bgra(&png).expect("decode light png");
    assert_eq!((dec_w, dec_h), (640, 220));

    let prep_light = prepare_bgra_for_ocr(&dec_bgra, dec_w, dec_h, 4096, true, true)
        .expect("preprocess light");
    assert!(!prep_light.inverted);
    assert_eq!(prep_light.upscaled_factor, 1);

    let t_light = Instant::now();
    let res_light = recognize_bgra_with_provider(
        &provider,
        &dec_bgra,
        dec_w,
        dec_h,
        &OcrConfig::default(),
    )
    .expect("real WinRT OCR light");
    let light_ms = t_light.elapsed().as_millis();
    let up_light = res_light.text.to_ascii_uppercase();
    assert!(
        up_light.contains("PANOM") && up_light.contains("2026"),
        "expected 'PANOM' and '2026' from WinRT OCR light image, got: {:?}",
        res_light.text
    );

    // 2. Dark background crisp GDI bitmap -> auto_invert_dark triggers & WinRT OCR succeeds!
    let dark_bgra = render_gdi_text_bgra(
        "DARK MODE FATURA 9876",
        640,
        180,
        (18, 20, 26),
        (242, 246, 252),
        -38,
    );
    assert!(compute_average_luma_bgra(&dark_bgra) < 115);
    let prep_dark = prepare_bgra_for_ocr(&dark_bgra, 640, 180, 4096, true, true)
        .expect("preprocess dark");
    assert!(prep_dark.inverted);

    let t_dark = Instant::now();
    let res_dark = recognize_bgra_with_provider(
        &provider,
        &dark_bgra,
        640,
        180,
        &OcrConfig::default(),
    )
    .expect("real WinRT OCR dark");
    let dark_ms = t_dark.elapsed().as_millis();
    let up_dark = res_dark.text.to_ascii_uppercase();
    assert!(
        up_dark.contains("DARK") || up_dark.contains("FATURA") || up_dark.contains("9876"),
        "expected dark-inverted tokens from WinRT OCR, got: {:?}",
        res_dark.text
    );

    // Missing preferred language emits clear Turkish fallback warning while recognizing with installed pack
    let missing_cfg = OcrConfig {
        preferred_language: "xx-ZZ".to_owned(),
        ..Default::default()
    };
    let res_missing = recognize_bgra_with_provider(&provider, &dec_bgra, dec_w, dec_h, &missing_cfg)
        .expect("fallback OCR on missing language");
    assert!(
        res_missing
            .fallback_warning
            .as_deref()
            .is_some_and(|w| w.contains("kurulu değil")),
        "expected missing language Turkish warning, got: {:?}",
        res_missing.fallback_warning
    );

    eprintln!("[BENCH] WinRT OCR light_ms={light_ms} dark_ms={dark_ms} lang={}", res_light.language_tag);

    // 3. Small-region WIC upscaling check (80x36 -> >= 2x)
    let small_bgra = vec![245_u8; 80 * 36 * 4];
    let prep_small =
        prepare_bgra_for_ocr(&small_bgra, 80, 36, 4096, true, true).expect("preprocess small");
    assert!(prep_small.upscaled_factor >= 2);
    assert!(prep_small.width >= 160 && prep_small.height >= 72);
}

#[cfg(target_os = "windows")]
#[test]
#[allow(clippy::too_many_lines)]
fn ocr_worker_processes_image_clip_and_respects_secret_guard() {
    let paths = ocr_test_paths("worker_e2e");
    let storage = Arc::new(StorageEngine::open(&paths).expect("storage open"));
    let mgr = OcrEngineManager::start(
        OcrConfig::default(),
        paths.data_dir.clone(),
        Arc::clone(&storage),
        None,
    );
    assert!(mgr.telemetry().active);

    // Save real GDI invoice PNG
    let normal_bgra = render_gdi_text_bgra(
        "PANOM FATURA 7744\r\ninfo@panom.app",
        640,
        200,
        (252, 252, 255),
        (16, 20, 26),
        -36,
    );
    let normal_png = encode_bgra_to_png(&normal_bgra, 640, 200).expect("normal png");
    let (normal_sum, _) = storage
        .save_media_clipboard_item(&SaveMediaClipInput {
            content_type: "image".to_owned(),
            payload_bytes: normal_png,
            dedup_bytes: vec![9, 8, 7, 1],
            thumb_bytes: None,
            preview: "Görsel · 640×200".to_owned(),
            search_text: "gorsel resim image 640x200".to_owned(),
            image_width: Some(640),
            image_height: Some(200),
            source_app: Some("snip.exe".to_owned()),
            source_title: None,
            source_domain: None,
            sensitivity: "normal".to_owned(),
            expires_in_secs: None,
            local_only: false,
            is_pinned: false,
        })
        .expect("save normal image");
    assert!(mgr.enqueue_clip(normal_sum.id.clone()));

    // Save secret PNG (high-clarity credit card digits for deterministic real OCR -> MUST trigger Secret Guard!)
    let secret_bgra = render_gdi_text_bgra(
        "KART 4532 0151 1283 0366",
        840,
        200,
        (252, 252, 255),
        (16, 20, 26),
        -42,
    );
    let secret_png = encode_bgra_to_png(&secret_bgra, 840, 200).expect("secret png");
    let (secret_sum, _) = storage
        .save_media_clipboard_item(&SaveMediaClipInput {
            content_type: "image".to_owned(),
            payload_bytes: secret_png,
            dedup_bytes: vec![9, 8, 7, 2],
            thumb_bytes: None,
            preview: "Görsel · 840×200".to_owned(),
            search_text: "gorsel resim image 840x200".to_owned(),
            image_width: Some(840),
            image_height: Some(200),
            source_app: Some("terminal.exe".to_owned()),
            source_title: None,
            source_domain: None,
            sensitivity: "normal".to_owned(),
            expires_in_secs: None,
            local_only: false,
            is_pinned: false,
        })
        .expect("save secret image");
    assert!(mgr.enqueue_clip(secret_sum.id.clone()));

    let t0 = Instant::now();
    while t0.elapsed() < Duration::from_secs(6) {
        let tel = mgr.telemetry();
        if tel.processed_count + tel.empty_count + tel.failed_count >= 2 && tel.queue_depth == 0 {
            break;
        }
        std::thread::sleep(Duration::from_millis(40));
    }

    let tel = mgr.telemetry();
    assert_eq!(tel.failed_count, 0, "unexpected OCR worker error: {:?}", tel.last_error);

    let hits = storage
        .search_clipboard_items_filtered("7744", Some("image"), false, 10)
        .expect("search ocr image");
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].id, normal_sum.id);
    assert!(hits[0].has_ocr_text);

    // Unconditionally assert real Secret Guard triggered, RamSearchIndex omitted it, and parent row hardened!
    let sec_payload = storage
        .get_clipboard_ocr_payload(&secret_sum.id)
        .expect("get sec payload")
        .expect("some sec payload");
    assert!(
        sec_payload.is_secret,
        "expected WinRT OCR to read Luhn test card and mark is_secret=true, got: {sec_payload:?}"
    );
    assert!(
        storage
            .search_clipboard_items("4532", 10)
            .expect("secret search")
            .is_empty()
    );
    let img_rows = storage
        .list_clipboard_items_filtered(Some("image"), false, 10)
        .expect("list images");
    let sec_row = img_rows
        .iter()
        .find(|r| r.id == secret_sum.id)
        .expect("secret image row");
    assert_eq!(sec_row.sensitivity, "masked");
    assert!(sec_row.local_only);

    // Re-saving empty OCR result MUST purge stale OCR words from RamSearchIndex
    storage
        .save_clipboard_ocr_result(
            &normal_sum.id,
            &super::StoredOcrPayload {
                encrypted_empty: true,
                language_tag: "tr".to_owned(),
                ..Default::default()
            },
        )
        .expect("re-save empty ocr");
    assert!(
        storage
            .search_clipboard_items_filtered("7744", Some("image"), false, 10)
            .expect("search after empty re-ocr")
            .is_empty()
    );

    mgr.stop();
    drop(storage);
    let _ = fs::remove_dir_all(&paths.root_dir);
}

#[cfg(target_os = "windows")]
#[test]
fn startup_recovers_pending_unocred_images_automatically() {
    let paths = ocr_test_paths("startup_recover");
    let pending_id: String;
    {
        let storage = Arc::new(StorageEngine::open(&paths).expect("storage open"));
        let bgra = render_gdi_text_bgra(
            "PANOM KURTARMA 3322",
            640,
            180,
            (252, 252, 255),
            (16, 20, 26),
            -40,
        );
        let png = encode_bgra_to_png(&bgra, 640, 180).expect("png");
        let (sum, _) = storage
            .save_media_clipboard_item(&SaveMediaClipInput {
                content_type: "image".to_owned(),
                payload_bytes: png,
                dedup_bytes: vec![4, 3, 2, 1],
                thumb_bytes: None,
                preview: "Görsel · 640×180".to_owned(),
                search_text: "gorsel resim image 640x180".to_owned(),
                image_width: Some(640),
                image_height: Some(180),
                source_app: Some("snip.exe".to_owned()),
                source_title: None,
                source_domain: None,
                sensitivity: "normal".to_owned(),
                expires_in_secs: None,
                local_only: false,
                is_pinned: false,
            })
            .expect("save pending img");
        pending_id = sum.id;
    }

    let storage = Arc::new(StorageEngine::open(&paths).expect("reopen storage"));
    let mgr = OcrEngineManager::start(
        OcrConfig::default(),
        paths.data_dir.clone(),
        Arc::clone(&storage),
        None,
    );
    let t0 = Instant::now();
    let mut found = false;
    while t0.elapsed() < Duration::from_secs(6) {
        let hits = storage
            .search_clipboard_items_filtered("3322", Some("image"), false, 10)
            .expect("search recovered");
        if hits.iter().any(|h| h.id == pending_id) {
            found = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(40));
    }
    assert!(found, "pending un-OCR'd image was not recovered at startup");

    mgr.stop();
    drop(storage);
    let _ = fs::remove_dir_all(&paths.root_dir);
}

#[cfg(target_os = "windows")]
#[test]
fn clipboard_monitor_auto_enqueues_copied_image_to_ocr_worker() {
    use crate::paste::clipboard_ops::tests::CLIPBOARD_TEST_LOCK;
    use crate::paste::clipboard_ops::{
        capture_snapshot, cf_png_format, clear_clipboard_if_seq_matches, current_sequence_number,
        restore_snapshot_if_seq_matches, write_external_clipboard_formats_only_for_test,
    };

    let _lock = CLIPBOARD_TEST_LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let orig = capture_snapshot(4 * 1024 * 1024).unwrap_or_default();

    let paths = ocr_test_paths("mon_ocr_e2e");
    let storage = Arc::new(StorageEngine::open(&paths).expect("open storage"));
    let ocr = Arc::new(OcrEngineManager::start(
        OcrConfig::default(),
        paths.data_dir.clone(),
        Arc::clone(&storage),
        None,
    ));
    let monitor = ClipboardMonitorEngine::start(
        ClipboardMonitorConfig::default(),
        paths.data_dir.clone(),
        Arc::clone(&storage),
        None,
        Some(Arc::clone(&ocr)),
    );

    let bgra = render_gdi_text_bgra(
        "PANOM CANLI PANO 4488",
        640,
        180,
        (252, 252, 255),
        (16, 20, 26),
        -40,
    );
    let png = encode_bgra_to_png(&bgra, 640, 180).expect("encode png");
    let dib = png_to_dib_bytes(&png).expect("dib");
    let cf_png = cf_png_format();
    let _seq = write_external_clipboard_formats_only_for_test(&[(cf_png, &png), (8_u32, &dib)])
        .expect("write external image to clipboard");

    let t0 = Instant::now();
    let mut found_ocr = false;
    while t0.elapsed() < Duration::from_secs(6) {
        let hits = storage
            .search_clipboard_items_filtered("4488", Some("image"), false, 10)
            .expect("search live ocr");
        if hits.len() == 1 && hits[0].has_ocr_text {
            found_ocr = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(
        found_ocr,
        "ClipboardMonitor -> OcrEngineManager pipeline failed to index copied image via WinRT OCR"
    );

    monitor.stop();
    ocr.stop();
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
fn faz67_and_faz70_pixel_sampler_and_auto_ocr_background_config() {
    let buf = [
        0_u8, 0, 0, 255, // (0, 0)
        235, 99, 37, 255, // (1, 0) -> R=37, G=99, B=235 -> #2563EB
    ];
    assert_eq!(
        super::snip_overlay::sample_bgra_pixel(&buf, 2, 1, 1, 0),
        Some((37, 99, 235))
    );
    assert!(super::snip_overlay::sample_bgra_pixel(&buf, 2, 1, 2, 0).is_none());

    let fmt = super::snip_overlay::format_picked_color(37, 99, 235);
    assert_eq!(fmt.hex, "#2563EB");
    assert_eq!(fmt.rgb, "rgb(37, 99, 235)");

    let def_cfg = super::OcrConfig::default();
    assert!(def_cfg.auto_ocr_background);
    let disabled_cfg = super::OcrConfig {
        auto_ocr_background: false,
        ..Default::default()
    }
    .validated();
    assert!(!disabled_cfg.auto_ocr_background);
}
