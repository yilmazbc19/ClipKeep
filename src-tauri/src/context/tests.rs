use std::fs;
use std::sync::Arc;

use super::browser_url::{
    extract_registrable_host, infer_domain_from_window_title, is_gecko_browser,
    to_registrable_domain,
};
use super::providers::{
    ContextSignalProvider, IdeWorkspaceProvider, RawTargetSignals, TurkishFinanceFormProvider,
};
use super::ranker::{
    ContextConfig, ContextIntent, ContextSimulationInput, ContextSnapshot, build_affinity_keys,
    rank_candidates,
};
use super::ContextEngine;
use crate::detection::classifier::FieldKind;
use crate::ocr::OcrEntityChip;
use crate::paths::AppPaths;
use crate::storage::context_affinity::{AffinityRecord, NoteRankMeta};
use crate::storage::{DecryptedClipSummary, SaveClipInput, StorageEngine};

fn make_test_clip(
    id: &str,
    content_type: &str,
    preview: &str,
    sensitivity: &str,
    created_at: i64,
) -> DecryptedClipSummary {
    DecryptedClipSummary {
        id: id.to_owned(),
        content_type: content_type.to_owned(),
        preview: preview.to_owned(),
        char_count: preview.chars().count(),
        byte_size: preview.len(),
        source_app: None,
        source_title: None,
        source_domain: None,
        sensitivity: sensitivity.to_owned(),
        is_pinned: false,
        use_count: 1,
        created_at,
        last_used_at: created_at,
        image_width: None,
        image_height: None,
        has_thumbnail: false,
        expires_at: None,
        local_only: false,
        has_ocr_text: false,
        ocr_preview: None,
        ocr_is_secret: false,
        ocr_entities: Vec::new(),
        is_locked: false,
        needs_unlock: false,
        is_content_truncated: false,
        secret_kind: None,
        table_tsv: None,
        table_markdown: None,
    }
}

fn temp_paths(tag: &str) -> AppPaths {
    let dir = std::env::temp_dir().join(format!("panom_faz07_{tag}_{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    AppPaths::from_root(dir, false).expect("create test paths")
}

#[test]
fn browser_url_strips_tokens_ports_www_and_rejects_internal_schemes() {
    assert_eq!(
        extract_registrable_host("https://www.garantibbva.com.tr/sube/eft?token=SECRET99#top")
            .as_deref(),
        Some("garantibbva.com.tr")
    );
    assert_eq!(
        extract_registrable_host("https://user:pass@sub.github.com:8443/org/repo").as_deref(),
        Some("sub.github.com")
    );
    assert_eq!(
        extract_registrable_host("github.com/rust-lang/rust").as_deref(),
        Some("github.com")
    );
    assert_eq!(extract_registrable_host("chrome://settings/passwords"), None);
    assert_eq!(extract_registrable_host("edge://flags"), None);
    assert_eq!(extract_registrable_host("file:///C:/secret.txt"), None);
    assert_eq!(extract_registrable_host("about:blank"), None);
    assert_eq!(extract_registrable_host("javascript:alert(1)"), None);
}

#[test]
fn title_inference_detects_browsers_and_skips_non_browsers() {
    assert_eq!(
        infer_domain_from_window_title(
            Some("Garanti BBVA İnternet Bankacılığı - Google Chrome"),
            Some("chrome.exe")
        )
        .as_deref(),
        Some("garantibbva.com.tr")
    );
    assert_eq!(
        infer_domain_from_window_title(
            Some("Pull requests · org/panom · GitHub - Mozilla Firefox"),
            Some("firefox.exe")
        )
        .as_deref(),
        Some("github.com")
    );
    assert_eq!(
        infer_domain_from_window_title(Some("WhatsApp Web - Edge"), Some("msedge.exe")).as_deref(),
        Some("web.whatsapp.com")
    );
    assert_eq!(
        infer_domain_from_window_title(
            Some("panel.example.org — Yönetim - Brave"),
            Some("brave.exe")
        )
        .as_deref(),
        Some("panel.example.org")
    );
    assert_eq!(
        infer_domain_from_window_title(Some("github.com notları - Notepad"), Some("notepad.exe")),
        None
    );
}

#[test]
fn providers_classify_ide_and_turkish_finance_forms() {
    let ide = IdeWorkspaceProvider;
    let mut code_snap = ContextSnapshot {
        process_name: Some("code.exe".to_owned()),
        ..ContextSnapshot::default()
    };
    let code_raw = RawTargetSignals {
        target_hwnd: 0,
        process_name: Some("code.exe".to_owned()),
        window_title: Some("ranker.rs - panom - Visual Studio Code".to_owned()),
        field_kind: FieldKind::CodeEditor,
        is_password_field: false,
        field_label: None,
        aria_role: None,
        automation_id: None,
        help_text: None,
        adapter_id: None,
        enable_browser_omnibox_uia: false,
    };
    ide.enrich(&code_raw, &mut code_snap);
    assert_eq!(code_snap.intent, ContextIntent::Code);
    assert_eq!(code_snap.workspace_hint.as_deref(), Some(".rs"));

    let tr = TurkishFinanceFormProvider;
    let cases = [
        (FieldKind::Unknown, Some("Alıcı IBAN Numarası"), None, ContextIntent::Iban),
        (FieldKind::Otp2fa, Some("SMS Doğrulama Kodu"), None, ContextIntent::Otp2fa),
        (FieldKind::Unknown, Some("T.C. Kimlik Numaranız"), None, ContextIntent::Tckn),
        (FieldKind::Unknown, Some("Vergi No (VKN)"), None, ContextIntent::Vkn),
        (FieldKind::Unknown, None, Some("Teslimat Adresiniz"), ContextIntent::Address),
    ];
    for (fk, label, help, expected) in cases {
        let raw = RawTargetSignals {
            target_hwnd: 0,
            process_name: Some("chrome.exe".to_owned()),
            window_title: Some("Ödeme - Chrome".to_owned()),
            field_kind: fk,
            is_password_field: false,
            field_label: label.map(str::to_owned),
            aria_role: None,
            automation_id: None,
            help_text: help.map(str::to_owned),
            adapter_id: None,
            enable_browser_omnibox_uia: false,
        };
        let mut snap = ContextSnapshot::default();
        tr.enrich(&raw, &mut snap);
        assert_eq!(snap.intent, expected, "label={label:?} help={help:?}");
    }

    let wa_raw = RawTargetSignals {
        target_hwnd: 0,
        process_name: Some("whatsapp.exe".to_owned()),
        window_title: Some("WhatsApp".to_owned()),
        field_kind: FieldKind::ChatInput,
        is_password_field: false,
        field_label: Some("Mesaj yazın".to_owned()),
        aria_role: None,
        automation_id: None,
        help_text: None,
        adapter_id: None,
        enable_browser_omnibox_uia: false,
    };
    let mut wa_snap = ContextSnapshot::default();
    tr.enrich(&wa_raw, &mut wa_snap);
    assert_eq!(wa_snap.intent, ContextIntent::Chat);
    assert!(wa_snap.is_chat_or_search_surface);
}

#[allow(clippy::too_many_lines)]
#[test]
fn ranker_enforces_ocr_synergy_chat_guard_and_locked_vault_privacy() {
    let now = 1_800_000_000_000_i64;
    let cfg = ContextConfig::default();

    // 1) IBAN + OCR Entity synergy
    let iban_snap = ContextSnapshot {
        intent: ContextIntent::Iban,
        intent_label_tr: "IBAN / Hesap",
        confidence: 0.95,
        domain: Some("garantibbva.com.tr".to_owned()),
        has_strong_context: true,
        ..ContextSnapshot::default()
    };
    let mut ocr_clip = make_test_clip("clip-img", "image", "[Ekran Alıntısı]", "normal", now - 5_000);
    ocr_clip.has_ocr_text = true;
    ocr_clip.ocr_entities = vec![OcrEntityChip {
        kind: "iban".to_owned(),
        value: "TR330006100519786457841326".to_owned(),
        label: "IBAN".to_owned(),
    }];
    let text_clip = make_test_clip("clip-txt", "text", "Merhaba", "normal", now - 1_000);
    let (rec_iban, _, _) = rank_candidates(
        &iban_snap,
        &cfg,
        &[text_clip.clone(), ocr_clip],
        &[],
        0,
        false,
        &[],
        now,
    );
    assert_eq!(rec_iban.len(), 1);
    assert_eq!(rec_iban[0].item_id, "clip-img");
    assert_eq!(
        rec_iban[0]
            .recommended_entity
            .as_ref()
            .map(|e| e.value.as_str()),
        Some("TR330006100519786457841326")
    );

    // 2) Fresh (<2m) OTP bonus beats older plain code
    let otp_snap = ContextSnapshot {
        intent: ContextIntent::Otp2fa,
        intent_label_tr: "2FA / Doğrulama",
        confidence: 0.96,
        has_strong_context: true,
        ..ContextSnapshot::default()
    };
    let fresh_otp = make_test_clip("otp-fresh", "otp", "•••••• (otp)", "secret", now - 30_000);
    let stale_otp = make_test_clip("otp-old", "otp", "•••••• (otp)", "secret", now - 600_000);
    let locked_note = NoteRankMeta {
        id: "note-secret".to_owned(),
        title: "SUPER_GIZLI_BASLIK_ASLA_GORUNMEMELI".to_owned(),
        category: "totp".to_owned(),
        is_locked: true,
        target_domains: vec!["github.com".to_owned()],
        use_count: 5,
        updated_at: now,
    };
    let (rec_otp, locked_hint, _) = rank_candidates(
        &otp_snap,
        &cfg,
        &[stale_otp, fresh_otp],
        &[locked_note],
        2,
        false,
        &[],
        now,
    );
    assert_eq!(rec_otp[0].item_id, "otp-fresh");
    let hint = locked_hint.expect("locked vault hint should appear");
    assert!(hint.contains("Kasa Kilitli"));
    assert!(!hint.contains("SUPER_GIZLI_BASLIK_ASLA_GORUNMEMELI"));
    assert!(
        rec_otp
            .iter()
            .all(|r| !r.preview.contains("SUPER_GIZLI_BASLIK_ASLA_GORUNMEMELI"))
    );

    // 3) Chat Context Safety Guard blocks secret items cleanly
    let chat_snap = ContextSnapshot {
        intent: ContextIntent::Chat,
        intent_label_tr: "Sohbet / Mesaj",
        confidence: 0.85,
        is_chat_or_search_surface: true,
        has_strong_context: true,
        ..ContextSnapshot::default()
    };
    let secret_clip = make_test_clip("sec-1", "secret", "ghp_••••abcd", "secret", now - 10_000);
    let secret_aff = AffinityRecord {
        scope_tier: 3,
        item_type: "clipboard".to_owned(),
        item_id: "sec-1".to_owned(),
        use_count: 10,
        skip_count: 0,
        last_used_at: now - 10_000,
        last_skipped_at: None,
    };
    let (rec_chat, _, blocked) = rank_candidates(
        &chat_snap,
        &cfg,
        &[secret_clip, text_clip],
        &[],
        0,
        false,
        &[secret_aff],
        now,
    );
    assert_eq!(blocked, 1);
    assert!(rec_chat.iter().all(|r| r.item_id != "sec-1"));
}

#[test]
fn ranker_half_life_decay_and_backoff_tiers_behave_monotonically() {
    let now = 1_800_000_000_000_i64;
    let day_ms = 86_400_000_i64;
    let cfg = ContextConfig {
        half_life_days: 7.0,
        ..ContextConfig::default()
    };
    let snap = ContextSnapshot {
        intent: ContextIntent::General,
        intent_label_tr: "Genel",
        confidence: 0.6,
        domain: Some("example.com".to_owned()),
        has_strong_context: true,
        ..ContextSnapshot::default()
    };
    let c_recent = make_test_clip("c-recent", "text", "Yeni sık kullanılan", "normal", now - day_ms);
    let c_stale = make_test_clip(
        "c-stale",
        "text",
        "21 gün önce kullanılmış",
        "normal",
        now - 21 * day_ms,
    );
    let recs = vec![
        AffinityRecord {
            scope_tier: 1,
            item_type: "clipboard".to_owned(),
            item_id: "c-recent".to_owned(),
            use_count: 3,
            skip_count: 0,
            last_used_at: now - day_ms,
            last_skipped_at: None,
        },
        AffinityRecord {
            scope_tier: 1,
            item_type: "clipboard".to_owned(),
            item_id: "c-stale".to_owned(),
            use_count: 3,
            skip_count: 0,
            last_used_at: now - 21 * day_ms,
            last_skipped_at: None,
        },
    ];
    let (ranked, _, _) = rank_candidates(
        &snap,
        &cfg,
        &[c_stale, c_recent],
        &[],
        0,
        false,
        &recs,
        now,
    );
    assert_eq!(ranked.len(), 2);
    assert_eq!(ranked[0].item_id, "c-recent");
    assert!(ranked[0].score > ranked[1].score);
}

#[allow(clippy::too_many_lines)]
#[test]
fn storage_keyed_blake3_backoff_skip_penalty_and_engine_lifecycle_work() {
    let paths_a = temp_paths("engine_a");
    let paths_b = temp_paths("engine_b");

    let storage_a = Arc::new(StorageEngine::open(&paths_a).expect("open storage a"));
    let storage_b = Arc::new(StorageEngine::open(&paths_b).expect("open storage b"));

    let saved_iban_1 = storage_a
        .save_clipboard_item(&SaveClipInput {
            content: "TR330006100519786457841326".to_owned(),
            content_type: "iban".to_owned(),
            sensitivity: "normal".to_owned(),
            source_app: Some("chrome.exe".to_owned()),
            source_title: Some("Garanti BBVA".to_owned()),
            source_domain: Some("garantibbva.com.tr".to_owned()),
            ..Default::default()
        })
        .expect("save iban 1");
    let saved_iban_2 = storage_a
        .save_clipboard_item(&SaveClipInput {
            content: "TR120006200119000006295812".to_owned(),
            content_type: "iban".to_owned(),
            sensitivity: "normal".to_owned(),
            source_app: Some("chrome.exe".to_owned()),
            source_title: Some("Garanti BBVA".to_owned()),
            source_domain: Some("garantibbva.com.tr".to_owned()),
            ..Default::default()
        })
        .expect("save iban 2");

    let ctx_a = ContextEngine::start(
        &paths_a.data_dir,
        Arc::clone(&storage_a),
        Arc::new(std::sync::Mutex::new(crate::totp::TotpConfig::default())),
    );

    let sim_in = ContextSimulationInput {
        process_name: Some("chrome.exe".to_owned()),
        window_title: Some("Garanti BBVA İnternet - Chrome".to_owned()),
        field_kind: Some(FieldKind::Unknown),
        field_label: Some("Alıcı IBAN".to_owned()),
        explicit_domain: Some("garantibbva.com.tr".to_owned()),
        ..Default::default()
    };

    let res1 = ctx_a.simulate_context(&sim_in).expect("simulate initial");
    assert_eq!(res1.snapshot.intent, ContextIntent::Iban);
    assert_eq!(res1.snapshot.domain.as_deref(), Some("garantibbva.com.tr"));
    assert_eq!(res1.recommended.len(), 2);

    // Teach 2x preference for IBAN 1 on L1/L2/L3
    ctx_a
        .record_paste_feedback(Some(&res1.snapshot), "clipboard", &saved_iban_1.id, None)
        .expect("feedback 1");
    ctx_a
        .record_paste_feedback(Some(&res1.snapshot), "clipboard", &saved_iban_1.id, None)
        .expect("feedback 2");

    let res_learned = ctx_a.simulate_context(&sim_in).expect("simulate after learning");
    assert_eq!(res_learned.recommended[0].item_id, saved_iban_1.id);
    assert_eq!(res_learned.recommended[0].affinity_uses, 2);

    // Check Keyed-BLAKE3 dictionary resistance: same key in storage_b yields different hash!
    let keys = build_affinity_keys(&res_learned.snapshot);
    storage_b
        .record_context_affinity_use(&keys, "clipboard", &saved_iban_1.id)
        .expect("record storage b");
    let hashes_a = {
        let g = storage_a.inner.lock().expect("lock a");
        StorageEngine::query_raw_affinity_hash_for_test(&g.conn, &saved_iban_1.id)
    };
    let hashes_b = {
        let g = storage_b.inner.lock().expect("lock b");
        StorageEngine::query_raw_affinity_hash_for_test(&g.conn, &saved_iban_1.id)
    };
    assert_eq!(hashes_a.len(), 3);
    assert_eq!(hashes_b.len(), 3);
    let unkeyed_l1 = blake3::hash(keys[0].1.as_bytes()).as_bytes().to_vec();
    assert!(!hashes_a.contains(&unkeyed_l1));
    assert_ne!(hashes_a, hashes_b);

    // Hierarchical backoff: same domain + chrome.exe with General intent still matches L2 (tier 2)
    let gen_sim = ContextSimulationInput {
        process_name: Some("chrome.exe".to_owned()),
        explicit_domain: Some("garantibbva.com.tr".to_owned()),
        ..Default::default()
    };
    let res_backoff = ctx_a.simulate_context(&gen_sim).expect("backoff query");
    assert_eq!(res_backoff.recommended[0].item_id, saved_iban_1.id);

    // Implicit skip penalty: user ignores top #1 (iban_1) and picks iban_2 twice
    let prev_top = ("clipboard".to_owned(), saved_iban_1.id.clone());
    for _ in 0..3 {
        ctx_a
            .record_paste_feedback(
                Some(&res_learned.snapshot),
                "clipboard",
                &saved_iban_2.id,
                Some(&prev_top),
            )
            .expect("skip + pick iban 2");
    }
    let res_flipped = ctx_a.simulate_context(&sim_in).expect("flipped order");
    assert_eq!(res_flipped.recommended[0].item_id, saved_iban_2.id);

    // Single-item forget removes iban_2 affinity rows for current keys
    let removed = ctx_a
        .forget_recommendation(Some(&res_learned.snapshot), "clipboard", &saved_iban_2.id)
        .expect("forget iban 2");
    assert!(removed >= 1);

    // Reset clears everything cleanly
    let cleared = ctx_a.reset_learning().expect("reset");
    assert!(cleared >= 1);
    assert_eq!(ctx_a.telemetry().affinity_rows_count, 0);

    // Evaluate decision None works safely without panicking
    let empty_eval = ctx_a.evaluate_for_decision(None).expect("none eval");
    assert_eq!(empty_eval.snapshot.intent, ContextIntent::General);

    storage_a.shutdown();
    storage_b.shutdown();
    let _ = fs::remove_dir_all(&paths_a.root_dir);
    let _ = fs::remove_dir_all(&paths_b.root_dir);
}

#[allow(clippy::too_many_lines)]
#[test]
fn audit_fixes_word_boundaries_ide_protection_incognito_suppression_orphan_cleanup_work() {
    // F7-A06: "gibi" MUST NOT match "gib", "curl" MUST NOT match "url", "hotspot" MUST NOT match "otp"
    assert_eq!(
        infer_domain_from_window_title(
            Some("Bunun gibi 5 yol · gibimsi - Google Chrome"),
            Some("chrome.exe")
        ),
        None
    );
    assert_eq!(
        infer_domain_from_window_title(
            Some("GİB İnternet Vergi Dairesi - Chrome"),
            Some("chrome.exe")
        )
        .as_deref(),
        Some("gib.gov.tr")
    );
    assert!(is_gecko_browser(Some("zen.exe")));
    assert_eq!(to_registrable_domain("sube.garantibbva.com.tr"), "garantibbva.com.tr");
    assert_eq!(to_registrable_domain("sub.github.com"), "github.com");

    // F7-A06: VS Code `iban_parser.rs` & `curl_notes.txt` must stay `Code`!
    let ide = IdeWorkspaceProvider;
    let tr = TurkishFinanceFormProvider;
    let vscode_raw = RawTargetSignals {
        target_hwnd: 0,
        process_name: Some("code.exe".to_owned()),
        window_title: Some("iban_parser_curl.rs - panom - Visual Studio Code".to_owned()),
        field_kind: FieldKind::CodeEditor,
        is_password_field: false,
        field_label: None,
        aria_role: None,
        automation_id: None,
        help_text: None,
        adapter_id: None,
        enable_browser_omnibox_uia: false,
    };
    let mut vscode_snap = ContextSnapshot::default();
    ide.enrich(&vscode_raw, &mut vscode_snap);
    tr.enrich(&vscode_raw, &mut vscode_snap);
    assert_eq!(vscode_snap.intent, ContextIntent::Code);

    // F7-A05 & F7-A04: Tckn, Card, Address, workspace_hint, and suppressed/negative items never leak
    let now = 1_800_000_000_000_i64;
    let cfg = ContextConfig::default();
    let tckn_clip = make_test_clip("c-tckn", "secret", "10••••146 (tckn)", "secret", now - 1000);
    let card_clip = make_test_clip("c-card", "secret", "•••• •••• •••• 4242", "secret", now - 1000);
    let addr_clip = make_test_clip(
        "c-addr",
        "text",
        "Atatürk Cad. No: 42/B Kadıköy İstanbul",
        "normal",
        now - 1000,
    );
    let json_clip = make_test_clip("c-json", "json", "{\"port\": 8080}", "normal", now - 1000);

    let (r_tckn, _, _) = rank_candidates(
        &ContextSnapshot {
            intent: ContextIntent::Tckn,
            confidence: 0.93,
            has_strong_context: true,
            ..ContextSnapshot::default()
        },
        &cfg,
        &[tckn_clip.clone(), addr_clip.clone()],
        &[],
        0,
        false,
        &[],
        now,
    );
    assert_eq!(r_tckn.first().map(|r| r.item_id.as_str()), Some("c-tckn"));

    let (r_card, _, _) = rank_candidates(
        &ContextSnapshot {
            intent: ContextIntent::Card,
            confidence: 0.92,
            has_strong_context: true,
            ..ContextSnapshot::default()
        },
        &cfg,
        &[card_clip],
        &[],
        0,
        false,
        &[],
        now,
    );
    assert_eq!(r_card.first().map(|r| r.item_id.as_str()), Some("c-card"));

    let (r_addr, _, _) = rank_candidates(
        &ContextSnapshot {
            intent: ContextIntent::Address,
            confidence: 0.86,
            has_strong_context: true,
            ..ContextSnapshot::default()
        },
        &cfg,
        &[addr_clip],
        &[],
        0,
        false,
        &[],
        now,
    );
    assert_eq!(r_addr.first().map(|r| r.item_id.as_str()), Some("c-addr"));

    let (r_code, _, _) = rank_candidates(
        &ContextSnapshot {
            intent: ContextIntent::Code,
            confidence: 0.80,
            workspace_hint: Some(".json".to_owned()),
            has_strong_context: true,
            ..ContextSnapshot::default()
        },
        &cfg,
        std::slice::from_ref(&json_clip),
        &[],
        0,
        false,
        &[],
        now,
    );
    assert!(r_code[0].reason_badges.iter().any(|b| b.contains(".json")));

    // Negative affinity skipped item (use=1, skip=5 -> score < 2.0) MUST NOT recommend!
    let neg_aff = AffinityRecord {
        scope_tier: 1,
        item_type: "clipboard".to_owned(),
        item_id: "c-tckn".to_owned(),
        use_count: 1,
        skip_count: 5,
        last_used_at: now - 1000,
        last_skipped_at: Some(now - 500),
    };
    let (r_neg, _, _) = rank_candidates(
        &ContextSnapshot {
            intent: ContextIntent::Tckn,
            confidence: 0.93,
            has_strong_context: true,
            ..ContextSnapshot::default()
        },
        &cfg,
        &[tckn_clip],
        &[],
        0,
        false,
        &[neg_aff],
        now,
    );
    assert!(r_neg.is_empty());

    // Real engine: Incognito zero-write, Unut (x) suppression, enabled=false short-circuit, >80 items, delete orphan cleanup
    let paths = temp_paths("audit_fixes");
    let storage = Arc::new(StorageEngine::open(&paths).expect("open storage"));
    let ctx = ContextEngine::start(
        &paths.data_dir,
        Arc::clone(&storage),
        Arc::new(std::sync::Mutex::new(crate::totp::TotpConfig::default())),
    );

    let iban_saved = storage
        .save_clipboard_item(&SaveClipInput {
            content: "TR330006100519786457841326".to_owned(),
            content_type: "iban".to_owned(),
            sensitivity: "normal".to_owned(),
            source_app: Some("chrome.exe".to_owned()),
            source_title: Some("Garanti BBVA".to_owned()),
            source_domain: Some("sube.garantibbva.com.tr".to_owned()),
            ..Default::default()
        })
        .expect("save iban");

    // Push 85 newer dummy items so `iban_saved` leaves top-80 recent slice
    for idx in 0..85 {
        storage
            .save_clipboard_item(&SaveClipInput {
                content: format!("Doldurma öğesi numara {idx} deneme metni"),
                content_type: "text".to_owned(),
                sensitivity: "normal".to_owned(),
                ..Default::default()
            })
            .expect("save filler");
    }

    // Incognito MUST NOT record feedback or build keys
    let incog_raw = RawTargetSignals {
        target_hwnd: 0,
        process_name: Some("msedge.exe".to_owned()),
        window_title: Some("Garanti BBVA - [InPrivate] - Microsoft Edge".to_owned()),
        field_kind: FieldKind::Unknown,
        is_password_field: false,
        field_label: Some("Alıcı IBAN".to_owned()),
        aria_role: None,
        automation_id: None,
        help_text: None,
        adapter_id: None,
        enable_browser_omnibox_uia: false,
    };
    let incog_eval = ctx.evaluate_raw(&incog_raw).expect("incog eval");
    assert!(incog_eval.snapshot.is_incognito);
    assert!(incog_eval.snapshot.domain.is_none());
    ctx.record_paste_feedback(Some(&incog_eval.snapshot), "clipboard", &iban_saved.id, None)
        .expect("incog feedback");
    assert_eq!(ctx.telemetry().affinity_rows_count, 0);

    // Normal subdomain L2 sharing: teach on `sube.garantibbva.com.tr`, recall on `internet.garantibbva.com.tr` + >80 items
    let sube_sim = ContextSimulationInput {
        process_name: Some("chrome.exe".to_owned()),
        field_label: Some("Alıcı IBAN".to_owned()),
        explicit_domain: Some("sube.garantibbva.com.tr".to_owned()),
        ..Default::default()
    };
    let res_sube = ctx.simulate_context(&sube_sim).expect("sube sim");
    ctx.record_paste_feedback(Some(&res_sube.snapshot), "clipboard", &iban_saved.id, None)
        .expect("teach iban beyond 80");

    let inet_sim = ContextSimulationInput {
        process_name: Some("chrome.exe".to_owned()),
        explicit_domain: Some("internet.garantibbva.com.tr".to_owned()),
        ..Default::default()
    };
    let res_inet = ctx.simulate_context(&inet_sim).expect("inet sim");
    assert_eq!(res_inet.recommended[0].item_id, iban_saved.id);

    // F7-A15: `forget_recommendation` suppresses intent-matched item so it stays hidden!
    ctx.forget_recommendation(Some(&res_sube.snapshot), "clipboard", &iban_saved.id)
        .expect("suppress iban");
    let res_after_forget = ctx.simulate_context(&sube_sim).expect("after forget");
    assert!(
        res_after_forget
            .recommended
            .iter()
            .all(|r| r.item_id != iban_saved.id)
    );

    // Re-pasting manually clears suppression cleanly!
    ctx.record_paste_feedback(Some(&res_sube.snapshot), "clipboard", &iban_saved.id, None)
        .expect("re-paste clears suppression");
    let res_re_enabled = ctx.simulate_context(&sube_sim).expect("after re-paste");
    assert_eq!(res_re_enabled.recommended[0].item_id, iban_saved.id);

    // Delete item cleans up orphan `context_usage_affinity` rows immediately!
    assert!(ctx.telemetry().affinity_rows_count >= 1);
    assert!(storage.delete_clipboard_item(&iban_saved.id).expect("delete"));
    assert_eq!(ctx.telemetry().affinity_rows_count, 0);

    // Disabled engine short-circuits cleanly
    let mut disabled_cfg = ctx.config();
    disabled_cfg.enabled = false;
    ctx.update_config(disabled_cfg).expect("disable");
    let res_dis = ctx.evaluate_for_decision(None).expect("disabled eval");
    assert!(res_dis.recommended.is_empty());

    storage.shutdown();
    let _ = fs::remove_dir_all(&paths.root_dir);
}

#[allow(clippy::too_many_lines)]
#[test]
fn e2e_classify_tckn_card_site_scoped_unut_tier_priority_eval_cache_and_note_hydration() {
    use crate::clipboard_monitor::classifier::classify_text;
    use crate::storage::now_epoch_ms;

    let paths = temp_paths("e2e_audit_gaps");
    let storage = Arc::new(StorageEngine::open(&paths).expect("open storage"));
    let ctx = ContextEngine::start(
        &paths.data_dir,
        Arc::clone(&storage),
        Arc::new(std::sync::Mutex::new(crate::totp::TotpConfig::default())),
    );

    // 1. Real classify_text -> save_clipboard_item -> evaluate_raw for TCKN and Credit Card
    let tckn_cls = classify_text("10000000146");
    let saved_tckn = storage
        .save_clipboard_item(&SaveClipInput {
            content: "10000000146".to_owned(),
            content_type: tckn_cls.content_type.to_owned(),
            custom_preview: tckn_cls.masked_preview.clone(),
            sensitivity: "secret".to_owned(),
            ..Default::default()
        })
        .expect("save real tckn");

    let card_cls = classify_text("4532 0151 1283 0366");
    let saved_card = storage
        .save_clipboard_item(&SaveClipInput {
            content: "4532 0151 1283 0366".to_owned(),
            content_type: card_cls.content_type.to_owned(),
            custom_preview: card_cls.masked_preview.clone(),
            sensitivity: "secret".to_owned(),
            ..Default::default()
        })
        .expect("save real card");

    let tckn_raw = RawTargetSignals {
        target_hwnd: 42,
        process_name: Some("chrome.exe".to_owned()),
        window_title: Some("e-Devlet Başvuru - Chrome".to_owned()),
        field_kind: FieldKind::PlainText,
        is_password_field: false,
        field_label: None,
        aria_role: None,
        automation_id: Some("tckn_input".to_owned()),
        help_text: None,
        adapter_id: None,
        enable_browser_omnibox_uia: false,
    };
    let eval_tckn_1 = ctx.evaluate_raw(&tckn_raw).expect("eval tckn 1");
    assert_eq!(eval_tckn_1.snapshot.intent, ContextIntent::Tckn);
    assert_eq!(
        eval_tckn_1.recommended.first().map(|r| r.item_id.as_str()),
        Some(saved_tckn.id.as_str())
    );
    assert_eq!(ctx.telemetry().evaluations_count, 1);

    // Identical RawTargetSignals hits EvalCache (evaluations_count stays 1)
    let eval_tckn_cached = ctx.evaluate_raw(&tckn_raw).expect("eval tckn cached");
    assert_eq!(ctx.telemetry().evaluations_count, 1);
    assert_eq!(
        eval_tckn_cached.recommended.first().map(|r| r.item_id.as_str()),
        Some(saved_tckn.id.as_str())
    );

    // Changing automation_id MUST miss EvalCache (same HWND/title/field_label!)
    let card_raw = RawTargetSignals {
        automation_id: Some("card_number".to_owned()),
        help_text: Some("Kart numarası".to_owned()),
        ..tckn_raw.clone()
    };
    let eval_card = ctx.evaluate_raw(&card_raw).expect("eval card");
    assert_eq!(ctx.telemetry().evaluations_count, 2);
    assert_eq!(eval_card.snapshot.intent, ContextIntent::Card);
    assert_eq!(
        eval_card.recommended.first().map(|r| r.item_id.as_str()),
        Some(saved_card.id.as_str())
    );

    // Saving a new clip bumps mutation_gen and invalidates EvalCache
    let iban_saved = storage
        .save_clipboard_item(&SaveClipInput {
            content: "TR330006100519786457841326".to_owned(),
            content_type: "iban".to_owned(),
            sensitivity: "normal".to_owned(),
            ..Default::default()
        })
        .expect("save iban");
    let _ = ctx.evaluate_raw(&tckn_raw).expect("cache invalidated by mutation_gen");
    assert_eq!(ctx.telemetry().evaluations_count, 3);

    // 2. Site-scoped `Unut (x)`: forgetting on `garantibbva.com.tr` hides ONLY there, stays on `akbank.com`
    let garanti_sim = ContextSimulationInput {
        process_name: Some("chrome.exe".to_owned()),
        field_label: Some("Alıcı IBAN".to_owned()),
        explicit_domain: Some("garantibbva.com.tr".to_owned()),
        ..Default::default()
    };
    let akbank_sim = ContextSimulationInput {
        process_name: Some("chrome.exe".to_owned()),
        field_label: Some("Alıcı IBAN".to_owned()),
        explicit_domain: Some("akbank.com".to_owned()),
        ..Default::default()
    };
    let res_garanti = ctx.simulate_context(&garanti_sim).expect("garanti sim");
    ctx.record_paste_feedback(Some(&res_garanti.snapshot), "clipboard", &iban_saved.id, None)
        .expect("teach garanti");
    ctx.forget_recommendation(Some(&res_garanti.snapshot), "clipboard", &iban_saved.id)
        .expect("forget ONLY garanti");

    let garanti_after = ctx.simulate_context(&garanti_sim).expect("garanti after forget");
    assert!(garanti_after.recommended.iter().all(|r| r.item_id != iban_saved.id));

    let akbank_after = ctx.simulate_context(&akbank_sim).expect("akbank still shows iban");
    assert_eq!(
        akbank_after.recommended.first().map(|r| r.item_id.as_str()),
        Some(iban_saved.id.as_str())
    );

    // 3. Tier priority: negative L3 penalty MUST NOT override strong positive L1
    let now = now_epoch_ms();
    let rec_l1_pos = AffinityRecord {
        scope_tier: 1,
        item_type: "clipboard".to_owned(),
        item_id: iban_saved.id.clone(),
        use_count: 5,
        skip_count: 0,
        last_used_at: now - 1000,
        last_skipped_at: None,
    };
    let rec_l3_neg = AffinityRecord {
        scope_tier: 3,
        item_type: "clipboard".to_owned(),
        item_id: iban_saved.id.clone(),
        use_count: 0,
        skip_count: 4,
        last_used_at: now - 1000,
        last_skipped_at: Some(now - 500),
    };
    let iban_clip = make_test_clip(
        &iban_saved.id,
        "iban",
        "TR330006100519786457841326",
        "normal",
        now - 1000,
    );
    let (ranked_tier, _, _) = rank_candidates(
        &ContextSnapshot {
            intent: ContextIntent::Iban,
            confidence: 0.95,
            has_strong_context: true,
            ..ContextSnapshot::default()
        },
        &ContextConfig::default(),
        &[iban_clip],
        &[],
        0,
        false,
        &[rec_l3_neg, rec_l1_pos],
        now,
    );
    assert_eq!(ranked_tier.len(), 1);
    assert_eq!(ranked_tier[0].affinity_uses, 5);

    // 4. Note touch_use_count + beyond-64 note hydration
    let learned_note_id = "note-learned-old";
    storage
        .create_note_block(
            learned_note_id,
            "Eski Banka Notum",
            "text",
            None,
            "TR330006100519786457841326",
            false,
        )
        .expect("create learned note");
    for i in 0..66 {
        let nid = format!("note-filler-{i}");
        storage
            .create_note_block(&nid, &format!("Dolgu Not {i}"), "text", None, "içerik", false)
            .expect("create filler note");
        // Give filler notes higher use_count so `learned_note_id` leaves LIMIT 64 slice!
        storage.touch_note_used(&nid).expect("bump filler note");
    }
    let note_ctx_sim = ContextSimulationInput {
        process_name: Some("notepad.exe".to_owned()),
        window_title: Some("Özel Hesap Defteri".to_owned()),
        ..Default::default()
    };
    let res_note_base = ctx.simulate_context(&note_ctx_sim).expect("note base sim");
    ctx.record_paste_feedback(Some(&res_note_base.snapshot), "note", learned_note_id, None)
        .expect("teach note affinity");
    ctx.record_paste_feedback(Some(&res_note_base.snapshot), "note", learned_note_id, None)
        .expect("teach note affinity 2x");
    storage.touch_note_used(learned_note_id).expect("touch_note_used");

    let res_note_recalled = ctx.simulate_context(&note_ctx_sim).expect("beyond-64 note recalled");
    assert_eq!(
        res_note_recalled.recommended.first().map(|r| r.item_id.as_str()),
        Some(learned_note_id)
    );

    storage.shutdown();
    let _ = fs::remove_dir_all(&paths.root_dir);
}

#[test]
fn live_2fa_context_bridge_ranks_totp_and_populates_live_code() {
    let totp_cand = crate::storage::totp_store::TotpRankCandidate {
        id: "totp-gh-1".to_owned(),
        issuer: "GitHub".to_owned(),
        account_name: "ali@panom.tr".to_owned(),
        code: "482915".to_owned(),
        next_code: "913704".to_owned(),
        remaining_secs: 21,
        period: 30,
        use_count: 4,
    };
    let snap = ContextSnapshot {
        intent: ContextIntent::Otp2fa,
        confidence: 0.96,
        domain: Some("github.com".to_owned()),
        registrable_domain: Some("github.com".to_owned()),
        has_strong_context: true,
        ..ContextSnapshot::default()
    };
    let (recs, _, _) = crate::context::ranker::rank_candidates_with_totp(
        &snap,
        &ContextConfig::default(),
        &[],
        &[],
        &[totp_cand],
        1,
        true,
        &[],
        1_800_000_000_000,
    );
    assert_eq!(recs.len(), 1);
    assert_eq!(recs[0].item_type, "totp");
    assert_eq!(recs[0].item_id, "totp-gh-1");
    assert_eq!(recs[0].totp_code.as_deref(), Some("482915"));
    assert_eq!(recs[0].totp_next_code.as_deref(), Some("913704"));
    assert_eq!(recs[0].totp_remaining_secs, Some(21));
    assert_eq!(recs[0].totp_period, Some(30));
    assert!(recs[0].is_secret);

    // Locked clipboard items (needs_unlock = true) MUST NOT be leaked into recommendations while vault is locked
    let locked_clip = crate::storage::DecryptedClipSummary {
        id: "clip-locked-1".to_owned(),
        content_type: "otp".to_owned(),
        preview: "🔒 •••••••• (Kasa Kilitli)".to_owned(),
        char_count: 0,
        byte_size: 0,
        source_app: None,
        source_title: None,
        source_domain: Some("github.com".to_owned()),
        sensitivity: "normal".to_owned(),
        is_pinned: true,
        use_count: 10,
        created_at: 1_800_000_000_000,
        last_used_at: 1_800_000_000_000,
        image_width: None,
        image_height: None,
        has_thumbnail: false,
        expires_at: None,
        local_only: false,
        has_ocr_text: false,
        ocr_preview: None,
        ocr_is_secret: false,
        ocr_entities: Vec::new(),
        is_locked: true,
        needs_unlock: true,
        is_content_truncated: true,
        secret_kind: Some("otp".to_owned()),
        table_tsv: None,
        table_markdown: None,
    };
    let (recs_locked, _, _) = crate::context::ranker::rank_candidates_with_totp(
        &snap,
        &ContextConfig::default(),
        &[locked_clip],
        &[],
        &[],
        0,
        false,
        &[],
        1_800_000_000_000,
    );
    assert!(recs_locked.is_empty());
}

#[test]
fn f10_v153_chat_guard_blocks_locked_notes() {
    let snap = crate::context::ContextSnapshot {
        process_name: Some("slack.exe".to_owned()),
        window_title: Some("General - Slack".to_owned()),
        intent: ContextIntent::Chat,
        intent_label_tr: "Sohbet / Mesaj",
        confidence: 0.9,
        is_chat_or_search_surface: true,
        has_strong_context: true,
        ..ContextSnapshot::default()
    };
    let locked_note = crate::storage::context_affinity::NoteRankMeta {
        id: "note-locked-chat-1".to_owned(),
        title: "Banka Şifresi".to_owned(),
        category: "bank".to_owned(),
        is_locked: true,
        target_domains: Vec::new(),
        use_count: 5,
        updated_at: 1_800_000_000_000,
    };
    let (recs, _, blocked_count) = crate::context::ranker::rank_candidates_with_totp(
        &snap,
        &ContextConfig {
            enable_chat_secret_guard: true,
            ..ContextConfig::default()
        },
        &[],
        &[locked_note],
        &[],
        0,
        true,
        &[],
        1_800_000_000_000,
    );
    assert!(recs.is_empty());
    assert_eq!(blocked_count, 1);
}
