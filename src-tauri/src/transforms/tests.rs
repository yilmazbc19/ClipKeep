use std::collections::HashMap;
use std::fs;
use std::sync::Arc;

use super::core_ops::*;
use super::polish::TextPolishWizard;
use super::selection_win32::{IN_PLACE_UNDO_TTL_SECS, InPlaceUndoStore, is_terminal_process_name};
use super::surgeon::{TextSurgeonEngine, WrapType};
use super::template_vars::{
    LocalDateTime, TemplateResolveContext, contains_template_tags, extract_template_prompts,
    resolve_template_vars,
};
use super::{apply_transform, apply_transform_pipeline, suggest_transforms_for_text};

#[test]
fn clear_urls_30_plus_params_and_fragments_clean_accurately() {
    let dirty = "https://shop.example.com/urun?id=42&utm_source=ig&utm_medium=social&fbclid=FB99&gclid=GC12&srsltid=SRSL9&mc_eid=MC1&igshid=IG7&ttclid=TT1&twclid=TW2&li_fat_id=LI3&yclid=Y1&_hsenc=H1&_ga=GA1&_gl=GL2&epik=EP3#yorumlar";
    let clean = clean_url_tracking(dirty);
    assert_eq!(clean, "https://shop.example.com/urun?id=42#yorumlar");

    let yt = "https://youtu.be/dQw4w9WgXcQ?si=YT8&t=10";
    assert_eq!(clean_url_tracking(yt), "https://youtu.be/dQw4w9WgXcQ?t=10");

    let amz = "https://www.amazon.com/dp/B001?ref=home&utm_source=ig";
    assert_eq!(clean_url_tracking(amz), "https://www.amazon.com/dp/B001");

    let only_trackers = "https://panom.tr/sayfa?utm_campaign=launch&gclid=abc";
    assert_eq!(clean_url_tracking(only_trackers), "https://panom.tr/sayfa");
}

#[test]
fn turkish_cases_slug_iban_phone_json_lines_and_pipeline_work() {
    assert_eq!(to_upper_tr("i̇stanbul şğüöçı"), "İ̇STANBUL ŞĞÜÖÇI".replace("\u{307}", ""));
    assert_eq!(to_upper_tr("istanbul şğüöçı"), "İSTANBUL ŞĞÜÖÇI");
    assert_eq!(to_lower_tr("İSTANBUL IŞIK"), "istanbul ışık");
    assert_eq!(to_title_tr("istanbul ŞİRKETİ"), "İstanbul Şirketi");
    assert_eq!(to_slug_tr("İstanbul Şubesi — Özel Not 2026!"), "istanbul-subesi-ozel-not-2026");
    assert_eq!(to_snake_case("helloWorldTest"), "hello_world_test");
    assert_eq!(to_camel_case("panom_akilli_pano"), "panomAkilliPano");

    let grouped = format_iban_grouped("tr330006100519786457841326");
    assert_eq!(grouped, "TR33 0006 1005 1978 6457 8413 26");
    assert_eq!(format_iban_compact(&grouped), "TR330006100519786457841326");

    assert_eq!(format_phone_tr_spaced("+905324187290"), "0532 418 72 90");
    assert_eq!(format_phone_tr_e164("0532 418 72 90"), "+905324187290");

    let b64 = base64_encode_str("Panom Türkçe ✓");
    assert_eq!(base64_decode_str(&b64).expect("b64 decode"), "Panom Türkçe ✓");

    let enc = url_encode_str("şifre & test");
    assert_eq!(url_decode_str(&enc).expect("url decode"), "şifre & test");

    let pretty = json_pretty(r#"{"a":1,"b":[2,3]}"#).expect("pretty");
    assert!(pretty.contains('\n'));
    assert_eq!(json_minify(&pretty).expect("minify"), r#"{"a":1,"b":[2,3]}"#);

    assert_eq!(lines_dedup("elma\narmut\nelma\nçilek"), "elma\narmut\nçilek");
    assert_eq!(lines_sort_tr("İzmir\nAnkara\nBursa"), "Ankara\nBursa\nİzmir");
    assert_eq!(lines_join_csv("a\n\nb\n c "), "a, b, c");

    let joined = apply_pdf_join("Merhaba dün-\nya nasılsın\n\n*   madde bir");
    assert!(joined.contains("dünya nasılsın"));
    assert!(joined.contains("*   madde bir") || joined.contains("* madde bir"));

    let piped = apply_transform_pipeline(
        &["pdf_join".to_owned(), "polish".to_owned()],
        "merhaba dün-\nya , bugun 3.14 cok iyi...\n\n\n\nikinci satır",
    )
    .expect("pipeline");
    assert!(piped.text.starts_with("Merhaba dünya, bugun 3.14"));
    assert!(piped.text.contains("iyi..."));
    assert!(piped.text.contains("İkinci satır"));

    let redacted = apply_transform("redact_secrets", "IBAN TR330006100519786457841326 ve tel 05324187290").expect("redact");
    assert!(!redacted.text.contains("841326"));
}

#[test]
fn text_polish_wizard_protects_code_urls_emails_and_enforces_256kb_guard() {
    let raw = "merhaba  ekip ,  https://api.example.com/v1?utm_source=a&keep=1  ve ali@panom.tr   için:\n```rust\nlet  x   =  1 ;\n```\nsatır `inline   code` bitti .   değer 3.14 ve bekle...\n\n\n\n\nısparta güldür.";
    let out = TextPolishWizard::polish(raw);
    assert!(out.protected_count >= 4);
    assert!(!out.guard_skipped);
    assert!(out.text.contains("https://api.example.com/v1?utm_source=a&keep=1"));
    assert!(out.text.contains("ali@panom.tr"));
    assert!(out.text.contains("let  x   =  1 ;"));
    assert!(out.text.contains("`inline   code`"));
    assert!(out.text.contains("3.14"));
    assert!(out.text.contains("bekle..."));
    assert!(out.text.starts_with("Merhaba ekip,"));
    assert!(out.text.contains("Isparta güldür."));

    let huge = "a".repeat(260 * 1024);
    let guarded = TextPolishWizard::polish(&huge);
    assert!(guarded.guard_skipped);
    assert_eq!(guarded.text.len(), huge.len());
}

#[test]
fn text_surgeon_engine_wraps_selection_word_at_caret_and_empty_pair_correctly() {
    let res_sel = TextSurgeonEngine::apply_wrap("merhaba panom dünyası", 8, 13, WrapType::DoubleQuote);
    assert_eq!(res_sel.text, "merhaba \"panom\" dünyası");
    assert_eq!(res_sel.cursor_start, 9);
    assert_eq!(res_sel.cursor_end, 14);
    assert_eq!(res_sel.mode_used, "selection");

    let res_word = TextSurgeonEngine::apply_wrap("let x = deger + 1", 10, 10, WrapType::Parens);
    assert_eq!(res_word.text, "let x = (deger) + 1");
    assert_eq!(res_word.cursor_start, 9);
    assert_eq!(res_word.cursor_end, 14);
    assert_eq!(res_word.mode_used, "word");

    let res_end_word = TextSurgeonEngine::apply_wrap("fn test", 7, 7, WrapType::Braces);
    assert_eq!(res_end_word.text, "fn {test}");
    assert_eq!(res_end_word.mode_used, "word");

    let res_empty = TextSurgeonEngine::apply_wrap("fn test ", 8, 8, WrapType::Braces);
    assert_eq!(res_empty.text, "fn test {}");
    assert_eq!(res_empty.cursor_start, 9);
    assert_eq!(res_empty.cursor_end, 9);
    assert_eq!(res_empty.mode_used, "emptyPair");
}

#[test]
fn template_vars_handle_dates_csprng_sensitive_clipboard_vault_totp_and_prompts() {
    let base = LocalDateTime {
        year: 2026,
        month: 12,
        day: 10,
        hour: 9,
        minute: 48,
        weekday_sun0: 4,
    };
    let inputs = HashMap::from([("Müşteri".to_owned(), "Ahmet Bey".to_owned())]);
    let ctx = TemplateResolveContext {
        storage: None,
        totp_cfg: None,
        now_local: Some(base),
        unix_secs: Some(1_700_000_000),
        clipboard_override: Some("TR330006100519786457841326".to_owned()),
        inputs: &inputs,
        preview_mode: false,
    };

    assert_eq!(extract_template_prompts("Sayın {{girdi:Müşteri}}, {{girdi:Tutar}}, {{input:Project}}"), vec!["Müşteri", "Tutar", "Project"]);
    assert!(contains_template_tags("{{bugün}}"));
    assert!(contains_template_tags("{{today}}"));
    assert!(!contains_template_tags("const style = {{ color: 'red' }}"));

    let tpl = "Sayın {{girdi:Müşteri}}, {{bugün}} / {{today}} / {{tomorrow}} / {{tarih:YYYY-MM-DD+22g}} ({{gün}} {{time}}) · {{uuid}} · {{uuid7}} · Şifre={{rastgele_sifre:14}} · Pano={{clipboard}} · JSX={{literalVar}}";
    let res = resolve_template_vars(tpl, &ctx).expect("resolve");
    assert!(res.text.contains("Sayın Ahmet Bey"));
    assert!(res.text.contains("10.12.2026 / 10.12.2026 / 11.12.2026 / 2027-01-01 (Perşembe 09:48)"));
    assert!(res.text.contains("TR330006100519786457841326"));
    assert!(res.text.contains("JSX={{literalVar}}"));
    assert!(res.is_sensitive);
    assert_eq!(res.secret_wipe_secs_hint, Some(30));

    // Verify CSPRNG 14-char password has all 4 char classes
    let pw_part = res
        .text
        .split("Şifre=")
        .nth(1)
        .and_then(|s| s.split(" · ").next())
        .expect("pw part");
    assert_eq!(pw_part.len(), 14);
    assert!(pw_part.chars().any(|c| c.is_ascii_uppercase()));
    assert!(pw_part.chars().any(|c| c.is_ascii_lowercase()));
    assert!(pw_part.chars().any(|c| c.is_ascii_digit()));
    assert!(pw_part.chars().any(|c| !c.is_ascii_alphanumeric()));

    // Vault TOTP template test (`VaultLocked` guard -> unlock -> live code)
    let tmp = std::env::temp_dir().join(format!("panom_faz09_totp_{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    let paths = crate::paths::AppPaths::from_root(tmp.clone(), false).expect("paths");
    let engine = Arc::new(crate::storage::StorageEngine::open(&paths).expect("storage"));
    engine.setup_vault("PanomFaz09!26").expect("setup vault");
    let accounts = crate::totp::parse_totp_import_input(
        "otpauth://totp/GitHub:ali@panom.tr?secret=GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ&issuer=GitHub",
        None,
        None,
    )
    .expect("parse totp");
    engine.import_totp_accounts(&accounts).expect("import totp");
    engine.lock_vault();

    let tcfg = crate::totp::TotpConfig::default();
    let locked_ctx = TemplateResolveContext {
        storage: Some(&engine),
        totp_cfg: Some(&tcfg),
        now_local: Some(base),
        unix_secs: Some(40),
        clipboard_override: Some(String::new()),
        inputs: &inputs,
        preview_mode: false,
    };
    let locked_err = resolve_template_vars("Kod: {{totp:GitHub}}", &locked_ctx).expect_err("expected VaultLocked");
    assert!(matches!(locked_err, crate::error::PanomError::VaultLocked));

    engine.unlock_vault_with_password("PanomFaz09!26").expect("unlock");
    let live_entries = engine.list_totp_live(&tcfg, 40).expect("live totp");
    let expected_code = &live_entries[0].code;
    assert_eq!(live_entries[0].use_count, 0);

    let preview_ctx = TemplateResolveContext {
        storage: Some(&engine),
        totp_cfg: Some(&tcfg),
        now_local: Some(base),
        unix_secs: Some(40),
        clipboard_override: Some(String::new()),
        inputs: &inputs,
        preview_mode: true,
    };
    let preview_totp = resolve_template_vars("Kod: {{totp:GitHub}}", &preview_ctx).expect("preview totp");
    assert_eq!(preview_totp.text, format!("Kod: {expected_code}"));
    let after_preview = engine.list_totp_live(&tcfg, 40).expect("after preview");
    assert_eq!(after_preview[0].use_count, 0, "preview mode must NOT bump totp use_count");

    let ok_totp = resolve_template_vars("Kod: {{totp:GitHub}}", &locked_ctx).expect("unlocked totp");
    assert_eq!(ok_totp.text, format!("Kod: {expected_code}"));
    assert!(ok_totp.is_sensitive);
    let after_paste = engine.list_totp_live(&tcfg, 40).expect("after paste");
    assert_eq!(after_paste[0].use_count, 1, "paste mode MUST bump totp use_count");

    let empty_totp = resolve_template_vars("{{totp:}}", &locked_ctx);
    assert!(empty_totp.is_err(), "empty totp query should fail cleanly");

    engine.shutdown();
    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn in_place_undo_terminal_blacklist_and_smart_suggestions_work() {
    let store = InPlaceUndoStore::default();
    store.save("Önceki seçili metin".to_owned(), 12345);
    assert!(store.remaining_secs().is_some_and(|s| s <= IN_PLACE_UNDO_TTL_SECS));
    let (taken, hwnd) = store.take_if_valid().expect("undo available");
    assert_eq!(&*taken, "Önceki seçili metin");
    assert_eq!(hwnd, 12345);
    assert!(store.take_if_valid().is_none());

    assert!(is_terminal_process_name(Some("wt.exe")));
    assert!(is_terminal_process_name(Some("C:\\Windows\\System32\\WindowsPowerShell\\v1.0\\pwsh.exe")));
    assert!(!is_terminal_process_name(Some("chrome.exe")));

    let url_sug = suggest_transforms_for_text("https://example.com/?utm_source=x&fbclid=y");
    assert_eq!(url_sug[0].id, "url_clean_tracking");

    let iban_sug = suggest_transforms_for_text("TR33 0006 1005 1978 6457 8413 26");
    assert_eq!(iban_sug[0].id, "iban_compact");

    let list_sug = suggest_transforms_for_text("a\nb\nc\nd");
    assert_eq!(list_sug[0].id, "lines_dedup");
}

#[test]
fn remediation_audit_regressions_all_pass() {
    // 1. C-01: Multibyte bullet "• " must never panic in TextPolishWizard
    let bullet_polished = TextPolishWizard::polish("•  merhaba dünya.\n•   ikinci satır.");
    assert!(bullet_polished.text.starts_with("• "));
    assert!(bullet_polished.text.contains("Merhaba dünya."));
    assert!(bullet_polished.text.contains("İkinci satır."));

    // 2. Polish protections: email + trailing dot, filename, abbreviation, and no-op fast path
    let prot = TextPolishWizard::polish("ali@panom.tr. dosyayı main.rs içinde dr. ahmet inceledi.");
    assert!(prot.text.contains("ali@panom.tr."));
    assert!(prot.text.contains("main.rs"));
    assert!(prot.text.contains("dr. ahmet"));

    let clean_noop = TextPolishWizard::polish("Merhaba dünya.");
    assert_eq!(clean_noop.text, "Merhaba dünya.");

    // 3. C-07: Full Turkish CompareStringEx alphabetical sorting (ç/ğ/ı/i/ö/ş/ü)
    let sorted = lines_sort_tr("zeytin\nüzüm\niğne\nırmak\nışık\nçınar\ncam\ngül\nğ\nşeker\nsu\nödev\nodun");
    let order: Vec<&str> = sorted.lines().collect();
    let pos = |s: &str| order.iter().position(|&x| x == s).expect(s);
    assert!(pos("cam") < pos("çınar"));
    assert!(pos("gül") < pos("odun"));
    assert!(pos("ırmak") < pos("ışık") || pos("ışık") < pos("iğne"));
    assert!(pos("ışık") < pos("iğne"));
    assert!(pos("odun") < pos("ödev"));
    assert!(pos("su") < pos("şeker"));
    assert!(pos("üzüm") < pos("zeytin"));

    // 4. D-03 / C-08: ClearURLs uppercase scheme, ??, host-scoped ref, multi-URL prose
    assert_eq!(
        clean_url_tracking("HTTPS://SHOP.EXAMPLE.COM/item?id=5&UTM_SOURCE=x&fbclid=y"),
        "HTTPS://SHOP.EXAMPLE.COM/item?id=5"
    );
    assert_eq!(
        clean_url_tracking("https://github.com/org/repo?ref=main&utm_source=tw"),
        "https://github.com/org/repo?ref=main"
    );
    assert_eq!(
        clean_url_tracking("İlk https://a.com/?utm_source=1 ve https://b.com/?_gl=2 bitti."),
        "İlk https://a.com/ ve https://b.com/ bitti."
    );

    // 5. URL decode (+ only in query), Base64 strict padding & URL-safe, IBAN/Phone validation, acronyms
    assert_eq!(url_decode_str("https://a.com/c++?q=a+b").expect("url"), "https://a.com/c++?q=a b");
    assert!(base64_decode_str("SG==bG8=").is_err());
    assert_eq!(base64_decode_str("SGVsbG8").expect("unpadded"), "Hello");
    assert_eq!(base64_decode_str("SGVsbG8td29ybGRf").expect("url-safe"), "Hello-world_");
    assert_eq!(base64_decode_str("SGVsbG8=").expect("padded"), "Hello");
    assert_eq!(format_iban_grouped("TR000000000000000000000000"), "TR000000000000000000000000");
    assert_eq!(format_phone_tr_spaced("123456"), "123456");
    assert_eq!(to_snake_case("XMLHTTPRequest"), "xmlhttp_request");
    assert_eq!(to_constant_case("İstanbul Şubesi 1"), "ISTANBUL_SUBESI_1");

    // 6. C-06: Emoji / surrogate-pair UTF-16 wrap offsets
    let emoji_wrap = TextSurgeonEngine::apply_wrap_utf16("🔥 hello", 3, 8, WrapType::InlineCode);
    assert_eq!(emoji_wrap.text, "🔥 `hello`");
    assert_eq!(emoji_wrap.cursor_start, 4);
    assert_eq!(emoji_wrap.cursor_end, 9);

    // 7. C-11: Turkish template tags + non-clobbering YYYY literals + safe clamped offset
    let base = LocalDateTime {
        year: 2026,
        month: 12,
        day: 10,
        hour: 9,
        minute: 48,
        weekday_sun0: 4,
    };
    let inputs = HashMap::from([("MÜŞTERİ".to_owned(), "Veli".to_owned())]);
    let ctx = TemplateResolveContext {
        storage: None,
        totp_cfg: None,
        now_local: Some(base),
        unix_secs: Some(1_700_000_000),
        clipboard_override: None,
        inputs: &inputs,
        preview_mode: false,
    };
    assert!(contains_template_tags("{{TARİH:YYYY}}"));
    assert!(contains_template_tags("{{sayac}}"));
    assert!(contains_template_tags("{{sayac:0001}}"));
    let tr_tpl = resolve_template_vars("{{GİRDİ:Müşteri}} · {{TARİH:YYYY-MM-2025+999999g}}", &ctx).expect("tr tpl");
    assert!(tr_tpl.text.starts_with("Veli · "));
    assert!(tr_tpl.text.contains("-2025"));
    let c1 = resolve_template_vars("INV-{{sayac:0001}}", &ctx).expect("c1");
    let c2 = resolve_template_vars("INV-{{sayac:4}}", &ctx).expect("c2");
    assert_eq!(c1.text, "INV-0001");
    assert_eq!(c2.text, "INV-0002");

    // 8. Metadata undo store + read-only quick actions filter + 8-slot seq ring
    let store = InPlaceUndoStore::default();
    store.save_with_meta("Eski".to_owned(), 42, Some("notepad.exe".to_owned()), false, true);
    let entry = store.take_entry_if_valid().expect("entry");
    assert_eq!(entry.target_hwnd, 42);
    assert!(entry.is_sensitive);
    assert_eq!(entry.process_name.as_deref(), Some("notepad.exe"));

    let readonly_actions = super::list_quick_actions_for_mode(true);
    let editable_actions = super::list_quick_actions_for_mode(false);
    assert!(readonly_actions.iter().any(|a| a.id == "clean_copy"));
    assert!(!readonly_actions.iter().any(|a| a.id == "polish_rewrite"));
    assert!(editable_actions.iter().any(|a| a.id == "polish_rewrite"));

    for seq in 900_001..=900_008 {
        crate::paste::clipboard_ops::record_internal_seq(seq);
    }
    for seq in 900_001..=900_008 {
        assert!(crate::paste::clipboard_ops::is_internal_clipboard_seq(seq));
    }
}
