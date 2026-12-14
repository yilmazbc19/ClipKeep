use super::*;

#[test]
fn parses_flow_and_mode_directives_preserving_unknown_templates() {
    let p1 = parse_step_directives("TR3300061005{{tab:2}}", QueueFlowAction::NoTab);
    assert_eq!(p1.payload, "TR3300061005");
    assert_eq!(p1.flow, QueueFlowAction::Tab(2));
    assert!(p1.flow_explicit);
    assert!(!p1.pure_directive_only);

    let p2 = parse_step_directives("  {{type_utf16}}{{select_all}}4111{{no_tab}}{{delay:240}}  ", QueueFlowAction::Tab(1));
    assert_eq!(p2.payload, "4111");
    assert_eq!(p2.paste_mode, QueuePasteMode::TypeUtf16);
    assert!(p2.select_all_first);
    assert_eq!(p2.flow, QueueFlowAction::NoTab);
    assert_eq!(p2.delay_ms, Some(240));
    assert!(!p2.pure_directive_only);

    // Pure directive separator block folds cleanly onto preceding block
    let pure = parse_step_directives("{{shift+tab:3}}{{delay:150}}", QueueFlowAction::Tab(1));
    assert!(pure.pure_directive_only);
    assert_eq!(pure.payload, "");
    assert_eq!(pure.flow, QueueFlowAction::ShiftTab(3));
    assert_eq!(pure.delay_ms, Some(150));

    // Unrecognized JSX / dynamic template tags stay untouched
    let keep = parse_step_directives("Kod: {{totp:GitHub}} {{uia_value}}", QueueFlowAction::NoTab);
    assert_eq!(keep.payload, "Kod: {{totp:GitHub}}");
    assert_eq!(keep.paste_mode, QueuePasteMode::UiaValue);
}

#[test]
#[allow(clippy::too_many_lines)]
fn preflight_prepares_note_and_fifo_clips_masks_secrets_and_zeroizes_on_clear() {
    let dir = std::env::temp_dir().join(format!("panom_auto_test_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let paths = crate::paths::AppPaths::from_root(dir.clone(), false).expect("init test paths");
    let engine = Arc::new(StorageEngine::open(&paths).expect("open storage"));
    engine.setup_vault("PanomAutoTest!2026").expect("setup vault");

    let nid = engine
        .upsert_note(&crate::storage::UpsertNoteInput {
            id: None,
            folder_id: None,
            title: "Banka Formu".to_owned(),
            category: "bank".to_owned(),
            is_locked: false,
            target_domains: vec!["garantibbva.com.tr".to_owned()],
            tags: vec![],
        })
        .expect("create note");

    let _b1 = engine
        .create_note_block(&nid, "Banka Formu", "text", Some("Ad"), "Ali{{select_all}}", false)
        .expect("b1");
    // Pure directive separator line
    let _b_sep = engine
        .create_note_block(&nid, "Banka Formu", "text", None, "{{tab:2}}{{delay:140}}", false)
        .expect("b_sep");
    let _b2 = engine
        .create_note_block(&nid, "Banka Formu", "secret", Some("Sifre"), "Secret!99{{no_tab}}", true)
        .expect("b2");

    // 1. Preflight resolves note steps + folds separator directive
    let batch = prepare_note_automation_steps(
        &engine,
        &TotpConfig::default(),
        &nid,
        &HashMap::new(),
        &[],
        true,
    )
    .expect("prepare note batch");
    assert_eq!(batch.steps.len(), 2);
    assert!(batch.any_sensitive);
    assert_eq!(batch.steps[0].payload.as_str(), "Ali");
    assert!(batch.steps[0].select_all_first);
    assert_eq!(batch.steps[0].flow, QueueFlowAction::Tab(2));
    assert_eq!(batch.steps[0].delay_ms, Some(140));
    assert_eq!(batch.steps[1].payload.as_str(), "Secret!99");
    assert_eq!(batch.steps[1].flow, QueueFlowAction::NoTab);

    // 2. PasteQueueManager hides raw sensitive payload in snapshot & supports pause/skip/rewind/clear
    let qmgr = PasteQueueManager::default();
    let snap = qmgr.start_batch(batch, Some("garantibbva.com.tr"), 101, Some("chrome.exe".to_owned()));
    assert!(snap.active);
    assert_eq!(snap.total, 2);
    assert_eq!(snap.steps[0].masked_preview, "Ali");
    assert_eq!(snap.steps[1].masked_preview, "•••••• (Gizli)");
    assert!(!snap.steps[1].masked_preview.contains("Secret!99"));

    // Domain form hint stored cleanly for FAZ-07 × FAZ-11
    let hint = qmgr.get_domain_form_hint(Some("GARANTIBBVA.COM.TR")).expect("hint");
    assert_eq!(hint.note_id, nid);
    assert_eq!(hint.step_count, 2);

    assert!(qmgr.is_active_unpaused());
    let paused = qmgr.toggle_pause();
    assert!(paused.paused);
    assert!(!qmgr.is_active_unpaused());
    let resumed = qmgr.toggle_pause();
    assert!(!resumed.paused);

    let skipped = qmgr.skip_step();
    assert_eq!(skipped.current_index, 1);
    let (rewound, _) = qmgr.prev_step(false);
    assert_eq!(rewound.current_index, 0);

    qmgr.clear();
    assert!(!qmgr.snapshot().active);
    assert_eq!(qmgr.snapshot().total, 0);

    // 3. VaultLocked blocks locked note preflight
    engine.lock_vault();
    let locked_err = prepare_note_automation_steps(
        &engine,
        &TotpConfig::default(),
        &nid,
        &HashMap::new(),
        &[],
        true,
    );
    assert!(matches!(locked_err, Err(PanomError::VaultLocked)));

    // 4. FIFO clip queue preserves oldest -> newest order
    let _c1 = engine
        .save_clipboard_item(&crate::storage::SaveClipInput {
            content: "IlkKopya".to_owned(),
            content_type: "text".to_owned(),
            sensitivity: "normal".to_owned(),
            source_app: None,
            source_title: None,
            source_domain: None,
            is_pinned: false,
            custom_preview: None,
            expires_in_secs: None,
            local_only: false,
        })
        .expect("c1");
    let _c2 = engine
        .save_clipboard_item(&crate::storage::SaveClipInput {
            content: "IkinciKopya".to_owned(),
            content_type: "text".to_owned(),
            sensitivity: "normal".to_owned(),
            source_app: None,
            source_title: None,
            source_domain: None,
            is_pinned: false,
            custom_preview: None,
            expires_in_secs: None,
            local_only: false,
        })
        .expect("c2");
    let clip_batch = prepare_clips_automation_steps(&engine, &[], Some(2)).expect("clip batch");
    assert_eq!(clip_batch.steps.len(), 2);
    assert_eq!(clip_batch.steps[0].payload.as_str(), "IlkKopya");
    assert_eq!(clip_batch.steps[1].payload.as_str(), "IkinciKopya");

    engine.shutdown();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
#[allow(clippy::too_many_lines)]
fn domain_hint_etld_cold_start_locked_wipe_and_rewind_payload_preserved() {
    let dir = std::env::temp_dir().join(format!("panom_auto_etld_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let paths = crate::paths::AppPaths::from_root(dir.clone(), false).expect("init test paths");
    let engine = Arc::new(StorageEngine::open(&paths).expect("open storage"));
    engine.setup_vault("PanomAutoTest!2026").expect("setup vault");

    let nid = engine
        .upsert_note(&crate::storage::UpsertNoteInput {
            id: None,
            folder_id: None,
            title: "Banka Ödeme".to_owned(),
            category: "bank".to_owned(),
            is_locked: false,
            target_domains: vec!["garantibbva.com.tr".to_owned()],
            tags: vec![],
        })
        .expect("create note");
    let _b1 = engine
        .create_note_block(&nid, "Banka Ödeme", "text", Some("Ad"), "Mehmet", false)
        .expect("b1");
    let _b2 = engine
        .create_note_block(&nid, "Banka Ödeme", "secret", Some("PIN"), "4321", true)
        .expect("b2");

    // Cold-start lookup resolves eTLD+1 subdomain before any queue is started
    let qmgr = PasteQueueManager::default();
    let cold_hint = qmgr
        .get_domain_form_hint_with_storage(Some("odeme.garantibbva.com.tr"), Some(&engine), true)
        .expect("cold-start eTLD+1 hint");
    assert_eq!(cold_hint.domain, "garantibbva.com.tr");
    assert_eq!(cold_hint.note_id, nid);
    assert_eq!(cold_hint.step_count, 2);

    // Start batch, mark step 0 pasted (payload MUST stay intact for rewind/re-paste), record failure, rewind
    let batch = prepare_note_automation_steps(
        &engine,
        &TotpConfig::default(),
        &nid,
        &HashMap::new(),
        &[],
        true,
    )
    .expect("batch");
    qmgr.start_batch(batch, Some("sube.garantibbva.com.tr"), 202, Some("msedge.exe".to_owned()));

    let (_, _, _, _prompts, step0) = qmgr.take_current_step_payload().expect("step0");
    assert_eq!(step0.payload.as_str(), "Mehmet");
    let after_fail = qmgr.record_step_failure("UIA yazılamadı".to_owned());
    assert_eq!(after_fail.completed_count, 0);
    assert_eq!(after_fail.current_index, 0);
    assert!(after_fail.status_message.contains("UIA yazılamadı"));

    let (after_ok, completed, _) = qmgr.mark_step_pasted(0, 202, false);
    assert!(!completed);
    assert_eq!(after_ok.completed_count, 1);
    assert_eq!(after_ok.current_index, 1);

    let (rewound, _) = qmgr.prev_step(false);
    assert_eq!(rewound.current_index, 0);
    assert_eq!(rewound.completed_count, 0);
    let (_, _, _, _p2, retaken0) = qmgr.take_current_step_payload().expect("retaken step0");
    assert_eq!(retaken0.payload.as_str(), "Mehmet");

    // Locked note domain hint is blocked when vault is locked (allow_locked_cache = false)
    let locked_nid = engine
        .upsert_note(&crate::storage::UpsertNoteInput {
            id: None,
            folder_id: None,
            title: "Gizli".to_owned(),
            category: "bank".to_owned(),
            is_locked: true,
            target_domains: vec!["yapikredi.com.tr".to_owned()],
            tags: vec![],
        })
        .expect("create locked note while unlocked");
    let _lb1 = engine
        .create_note_block(&locked_nid, "Gizli", "secret", Some("Kullanıcı"), "user1", true)
        .expect("lb1");
    let _lb2 = engine
        .create_note_block(&locked_nid, "Gizli", "secret", Some("Şifre"), "pass1", true)
        .expect("lb2");
    qmgr.record_domain_form_hint("yapikredi.com.tr", &locked_nid, "Gizli", 2);

    engine.lock_vault();
    assert!(qmgr
        .get_domain_form_hint_with_storage(Some("garantibbva.com.tr"), Some(&engine), false)
        .is_some());
    assert!(qmgr
        .get_domain_form_hint_with_storage(Some("sube.yapikredi.com.tr"), Some(&engine), false)
        .is_none());

    qmgr.clear();
    assert!(qmgr
        .get_domain_form_hint_with_storage(Some("garantibbva.com.tr"), None, false)
        .is_none());

    engine.shutdown();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn tab_chain_abort_guard_rapid_arm_and_drop_does_not_hang() {
    for _ in 0..5 {
        let _guard = uia_bridge::TabChainKeyAbortGuard::arm(Arc::new(AtomicU64::new(1)));
    }
}

#[test]
fn unicode_key_pairs_group_utf16_surrogates_and_bmp() {
    let pairs = crate::paste::injector::build_unicode_key_pairs("A\u{1F600}B");
    // 'A' (2 events) + U+1F600 [0xD83D down, 0xDE00 down, 0xDE00 up, 0xD83D up] (4 events) + 'B' (2 events) = 8 events
    assert_eq!(pairs.len(), 8);
    assert_eq!(pairs[0], (0x0041, 0x0004));
    assert_eq!(pairs[1], (0x0041, 0x0006));
    assert_eq!(pairs[2], (0xD83D, 0x0004));
    assert_eq!(pairs[3], (0xDE00, 0x0004));
    assert_eq!(pairs[4], (0xDE00, 0x0006));
    assert_eq!(pairs[5], (0xD83D, 0x0006));
    assert_eq!(pairs[6], (0x0042, 0x0004));
    assert_eq!(pairs[7], (0x0042, 0x0006));
}

#[test]
fn clipboard_ring_holds_32_slots_and_oversize_snapshot_never_wipes() {
    for seq in 90_001_u32..90_033_u32 {
        crate::paste::clipboard_ops::record_internal_seq(seq);
    }
    assert!(crate::paste::clipboard_ops::is_internal_clipboard_seq(90_001));
    assert!(crate::paste::clipboard_ops::is_internal_clipboard_seq(90_032));

    let oversized_empty = crate::paste::clipboard_ops::ClipboardSnapshot {
        formats: Vec::new(),
        captured_bytes: 0,
        truncated_oversize: true,
    };
    let res = crate::paste::clipboard_ops::restore_snapshot_if_seq_matches(
        &oversized_empty,
        12345,
    );
    assert_eq!(res, Ok(false));
}

#[test]
fn sticky_session_start_or_advance_many_marks_all_blocks_done_without_wrap() {
    let mgr = crate::sticky_session::StickyNoteSessionManager::default();
    let ordered = vec!["b1".to_owned(), "b2".to_owned(), "b3".to_owned()];
    mgr.start_or_advance_many("n1", "Form", Some("chrome.exe"), 77, &ordered, &ordered, 1_000);
    let snap = mgr.snapshot(77, Some("chrome.exe"), 1_200);
    assert!(snap.active);
    assert!(snap.all_done_grace);
    assert_eq!(snap.pasted_block_ids.len(), 3);
    assert_eq!(snap.total_blocks, 3);
    assert_eq!(snap.next_block_id, None);
}

#[cfg(target_os = "windows")]
#[test]
fn compute_hud_bounds_clamps_dynamic_height() {
    let (_x1, _y1, w1, h1, s1) = crate::popup_win32::compute_hud_bounds_for_height(0, 0, 10.0);
    let (_x2, _y2, w2, h2, s2) = crate::popup_win32::compute_hud_bounds_for_height(0, 0, 999.0);
    assert!((s1 - s2).abs() < f64::EPSILON);
    assert_eq!(w1, w2);
    assert!((f64::from(h1) / s1).round() >= 84.0);
    assert!((f64::from(h2) / s2).round() <= 460.0);
    assert!(h2 > h1);
}

#[test]
#[allow(clippy::too_many_lines)]
fn prompt_missing_and_abort_epoch_stop_adaptive_wait() {
    let dir = std::env::temp_dir().join(format!("panom_auto_prompt_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let paths = crate::paths::AppPaths::from_root(dir.clone(), false).expect("init test paths");
    let engine = Arc::new(StorageEngine::open(&paths).expect("open storage"));

    let nid = engine
        .upsert_note(&crate::storage::UpsertNoteInput {
            id: None,
            folder_id: None,
            title: "PromptForm".to_owned(),
            category: "general".to_owned(),
            is_locked: false,
            target_domains: vec![],
            tags: vec![],
        })
        .expect("note");
    let _b = engine
        .create_note_block(&nid, "PromptForm", "text", Some("VergiNo"), "{{girdi:VergiNo}}", false)
        .expect("b");

    let err = prepare_note_automation_steps(
        &engine,
        &TotpConfig::default(),
        &nid,
        &HashMap::new(),
        &[],
        true,
    );
    match err {
        Err(PanomError::Config(msg)) => assert!(msg.contains("TEMPLATE_PROMPTS_REQUIRED:VergiNo")),
        _ => panic!("expected TEMPLATE_PROMPTS_REQUIRED"),
    }

    // Prompt field containing '|' must encode via JSON so delimiters are never split
    let empty_inputs = HashMap::new();
    let pipe_ctx = crate::transforms::template_vars::TemplateResolveContext {
        storage: None,
        totp_cfg: None,
        now_local: None,
        unix_secs: None,
        clipboard_override: None,
        inputs: &empty_inputs,
        preview_mode: false,
    };
    let pipe_tpl = crate::transforms::template_vars::resolve_template_vars(
        "Merhaba {{girdi:Ad | Soyad}}",
        &pipe_ctx,
    )
    .expect("resolve pipe prompt");
    assert_eq!(pipe_tpl.unresolved_prompts, vec!["Ad | Soyad".to_owned()]);
    let pipe_err = crate::transforms::template_vars::format_template_prompts_required_error(
        &pipe_tpl.unresolved_prompts,
    );
    match pipe_err {
        PanomError::Config(msg) => {
            assert!(msg.starts_with("TEMPLATE_PROMPTS_REQUIRED_JSON:"));
            assert!(msg.contains("Ad | Soyad"));
        }
        other => panic!("unexpected error variant: {other:?}"),
    }

    let mut inputs = HashMap::new();
    inputs.insert("VergiNo".to_owned(), "1234567890".to_owned());
    let ok_batch = prepare_note_automation_steps(
        &engine,
        &TotpConfig::default(),
        &nid,
        &inputs,
        &[],
        true,
    )
    .expect("resolved prompt");
    assert_eq!(ok_batch.steps[0].payload.as_str(), "1234567890");

    // Atomic abort interrupts wait immediately
    let epoch = Arc::new(AtomicU64::new(5));
    epoch.store(6, Ordering::Release);
    let wait_res = wait_for_focus_shift_or_abort(0, None, 10, 500, || {
        epoch.load(Ordering::Acquire) != 5
    });
    assert_eq!(wait_res, WaitAbortOutcome::UserInterrupted);

    // FAZ-65: Enter separator sets QueueFlowAction::Enter for plain blocks without overriding @tab(2)
    let sep_nid = engine
        .upsert_note(&crate::storage::UpsertNoteInput {
            id: None,
            folder_id: Some("genel".to_owned()),
            title: "SepChain".to_owned(),
            category: "general".to_owned(),
            is_locked: false,
            target_domains: Vec::new(),
            tags: Vec::new(),
        })
        .expect("sep note");
    engine
        .create_note_block(&sep_nid, "SepChain", "text", Some("Satir1"), "Merhabalar", false)
        .expect("sep blk 1");
    engine
        .create_note_block(
            &sep_nid,
            "SepChain",
            "text",
            Some("Satir2"),
            "{{tab:2}} SonrakiSutun",
            false,
        )
        .expect("sep blk 2");
    engine
        .create_note_block(&sep_nid, "SepChain", "text", Some("Satir3"), "SonSatir", false)
        .expect("sep blk 3");
    let enter_batch = prepare_note_automation_steps_with_separator(
        &engine,
        &TotpConfig::default(),
        &sep_nid,
        &HashMap::new(),
        &[],
        true,
        QueueStepSeparator::Enter,
    )
    .expect("enter batch");
    assert_eq!(enter_batch.steps.len(), 3);
    assert_eq!(enter_batch.steps[0].flow, QueueFlowAction::Enter);
    assert_eq!(enter_batch.steps[1].flow, QueueFlowAction::Tab(2));
    assert_eq!(enter_batch.steps[2].flow, QueueFlowAction::NoTab);

    engine.shutdown();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn faz68_target_window_lock_and_active_clip_chain_batch_work() {
    let qmgr = PasteQueueManager::default();
    let batch = super::PreparedAutomationBatch {
        source_note_id: None,
        source_title: Some("Pano Kuyruğu".to_owned()),
        all_block_ids: Vec::new(),
        prompt_inputs: HashMap::new(),
        resolved_tpl_count: 0,
        any_sensitive: false,
        steps: vec![
            super::PreparedStepInput {
                block_id: None,
                label: "Öğe 1".to_owned(),
                payload: zeroize::Zeroizing::new("Ali".to_owned()),
                live_totp_template: None,
                is_sensitive: false,
                secret_wipe_override_secs: None,
                paste_mode: super::QueuePasteMode::Auto,
                select_all_first: false,
                flow: QueueFlowAction::Tab(1),
                flow_explicit: true,
                delay_ms: None,
            },
            super::PreparedStepInput {
                block_id: None,
                label: "Öğe 2".to_owned(),
                payload: zeroize::Zeroizing::new("Veli".to_owned()),
                live_totp_template: None,
                is_sensitive: false,
                secret_wipe_override_secs: None,
                paste_mode: super::QueuePasteMode::Auto,
                select_all_first: false,
                flow: QueueFlowAction::NoTab,
                flow_explicit: true,
                delay_ms: None,
            },
        ],
    };

    let snap = qmgr.start_batch(batch, None, 1111, Some("notepad.exe".to_owned()));
    assert!(!snap.lock_target_window);

    let locked = qmgr.set_target_lock(true, 1111);
    assert!(locked.lock_target_window);

    assert!(qmgr.verify_locked_target_or_pause(1111).is_none());
    let paused_msg = qmgr.verify_locked_target_or_pause(2222);
    assert!(paused_msg.is_some());
    assert!(qmgr.snapshot().paused);

    let chain = qmgr
        .build_active_chain_batch(QueueStepSeparator::Enter)
        .expect("active chain batch");
    assert_eq!(chain.steps.len(), 2);
    assert_eq!(chain.steps[0].flow, QueueFlowAction::Enter);
    assert_eq!(chain.steps[1].flow, QueueFlowAction::NoTab);

    qmgr.advance_completed_steps(1);
    assert_eq!(qmgr.snapshot().current_index, 1);
    assert_eq!(qmgr.snapshot().completed_count, 1);
}
