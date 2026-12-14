use std::collections::HashMap;
use std::sync::Arc;

use zeroize::Zeroizing;

use super::*;
use crate::paths::AppPaths;
use crate::storage::{
    SnippetDeleteMode, SnippetPasteMode, SnippetRuntimeEntry, SnippetTriggerMode, StorageEngine,
    UpsertSnippetInput,
};

fn runtime_item(
    id: &str,
    trigger: &str,
    mode: SnippetTriggerMode,
    domains: &[&str],
    apps: &[&str],
    use_count: i64,
    expansion: &str,
) -> SnippetRuntimeEntry {
    SnippetRuntimeEntry {
        id: id.to_owned(),
        trigger: Zeroizing::new(trigger.to_owned()),
        title: Zeroizing::new(format!("Title-{id}")),
        expansion: Zeroizing::new(expansion.to_owned()),
        category: "general".to_owned(),
        trigger_mode: mode,
        paste_mode: SnippetPasteMode::Auto,
        delete_mode: SnippetDeleteMode::Auto,
        target_domains: domains.iter().map(|s| (*s).to_owned()).collect(),
        target_apps: apps.iter().map(|s| (*s).to_owned()).collect(),
        is_locked: false,
        profile_id: None,
        use_count,
    }
}

#[test]
fn typing_ring_wraps_backspaces_and_zeroizes_on_clear() {
    let mut ring = TypingRing::default();
    for i in 0..70_u32 {
        let ch = char::from_u32(u32::from(b'a') + (i % 26)).unwrap_or('x');
        ring.push_char(ch);
    }
    assert_eq!(ring.len(), RING_CAP);
    let last_before = ring.char_at_rev(0);
    ring.push_char('!');
    assert_eq!(ring.char_at_rev(0), Some('!'));
    assert_eq!(ring.char_at_rev(1), last_before);
    ring.pop_backspace();
    assert_eq!(ring.char_at_rev(0), last_before);

    ring.clear();
    assert!(ring.is_empty());
    assert!(ring.buf.iter().all(|&c| c == '\0'));
}

#[test]
#[allow(clippy::too_many_lines)]
fn reverse_trie_enforces_alphanumeric_boundaries_instant_vs_space_and_context_scope() {
    let entries = vec![
        runtime_item(
            "bank",
            ";iban",
            SnippetTriggerMode::Boundary,
            &["garantibbva.com.tr"],
            &[],
            1,
            "TR00_GARANTI",
        ),
        runtime_item(
            "gen",
            ";iban",
            SnippetTriggerMode::Boundary,
            &[],
            &[],
            5,
            "TR00_GENEL",
        ),
        runtime_item(
            "sig",
            "imza",
            SnippetTriggerMode::Instant,
            &[],
            &[],
            0,
            "Saygılarımla",
        ),
        runtime_item(
            "amb1",
            ";kart",
            SnippetTriggerMode::Boundary,
            &[],
            &[],
            1,
            "4111",
        ),
        runtime_item(
            "amb2",
            ";kart",
            SnippetTriggerMode::Boundary,
            &[],
            &[],
            1,
            "5222",
        ),
    ];
    let trie = ReverseTrie::build(&entries);

    // 1. Mid-word "kimza" must NOT trigger alphanumeric "imza"
    let mut ring = TypingRing::default();
    for ch in "kimza".chars() {
        ring.push_char(ch);
    }
    assert!(matches!(
        match_buffer_suffix(&ring, &trie, &entries, None, None, None),
        MatchDecision::None
    ));

    // 2. Clean boundary " imza" triggers Instant immediately
    ring.clear();
    for ch in "Merhaba imza".chars() {
        ring.push_char(ch);
    }
    match match_buffer_suffix(&ring, &trie, &entries, None, None, None) {
        MatchDecision::Exact {
            delete_chars,
            entry,
            trailing_char,
        } => {
            assert_eq!(delete_chars, 4);
            assert_eq!(entry.id, "sig");
            assert_eq!(trailing_char, None);
        }
        other => panic!("expected Exact for imza, got {other:?}"),
    }

    // 3. Domain eTLD+1 prefers "bank" on sub.garantibbva.com.tr even though "gen" has higher use_count
    ring.clear();
    for ch in ";iban ".chars() {
        ring.push_char(ch);
    }
    match match_buffer_suffix(
        &ring,
        &trie,
        &entries,
        Some(' '),
        Some("sub.garantibbva.com.tr"),
        Some("chrome.exe"),
    ) {
        MatchDecision::Exact {
            delete_chars,
            entry,
            trailing_char,
        } => {
            assert_eq!(delete_chars, 6);
            assert_eq!(entry.id, "bank");
            assert_eq!(trailing_char, Some(' '));
        }
        other => panic!("expected Exact for domain-scoped ;iban, got {other:?}"),
    }

    // 4. Ambiguous equal-priority ";kart " emits Ambiguous picker with both items
    ring.clear();
    for ch in ";kart ".chars() {
        ring.push_char(ch);
    }
    match match_buffer_suffix(&ring, &trie, &entries, Some(' '), None, None) {
        MatchDecision::Ambiguous {
            delete_chars,
            candidates,
            ..
        } => {
            assert_eq!(delete_chars, 6);
            assert_eq!(candidates.len(), 2);
        }
        other => panic!("expected Ambiguous for ;kart, got {other:?}"),
    }
}

#[test]
fn cursor_marker_and_template_prompt_resolve_accurately() {
    let entry = runtime_item(
        "mail",
        ";mail",
        SnippetTriggerMode::Boundary,
        &[],
        &[],
        0,
        "Sayın {{girdi:İsim}},\r\n\r\n{{imleç}}\r\n\r\nİyi günler.",
    );
    let mut inputs = HashMap::new();
    let unresolved = resolve_snippet_expansion(&entry, None, None, &inputs, Some(' '), true)
        .expect("resolve preview");
    assert_eq!(unresolved.unresolved_prompts, vec!["İsim".to_owned()]);
    assert!(unresolved.cursor_left_steps.is_some());

    inputs.insert("İsim".to_owned(), "Ahmet".to_owned());
    let resolved = resolve_snippet_expansion(&entry, None, None, &inputs, None, false)
        .expect("resolve full");
    assert_eq!(resolved.unresolved_prompts, Vec::<String>::new());
    assert!(!resolved.text.contains("{{imleç}}"));
    assert!(resolved.text.starts_with("Sayın Ahmet,"));
    // "\n\nİyi günler." => 13 chars after {{imleç}}
    assert_eq!(resolved.cursor_left_steps, Some(13));

    // Punctuation boundary `,` MUST be preserved even when {{imleç}} exists, placing caret inside and `,` after
    let with_comma = resolve_snippet_expansion(&entry, None, None, &inputs, Some(','), false)
        .expect("resolve comma");
    assert!(with_comma.text.ends_with("İyi günler.,"));
    assert_eq!(with_comma.cursor_left_steps, Some(14));
}

#[test]
fn snippet_engine_sync_sandbox_and_disabled_hook_behave_cleanly() {
    let dir = std::env::temp_dir().join(format!("panom_snip_eng_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let paths = AppPaths::from_root(dir.clone(), false).expect("paths");
    let storage = Arc::new(StorageEngine::open(&paths).expect("open"));

    let _id = storage
        .upsert_snippet(&UpsertSnippetInput {
            id: None,
            trigger: ";kod".to_owned(),
            title: "Kod Bloğu".to_owned(),
            expansion: "fn main() { {{imleç}} }".to_owned(),
            category: "code".to_owned(),
            trigger_mode: SnippetTriggerMode::Instant,
            paste_mode: SnippetPasteMode::Utf16,
            delete_mode: SnippetDeleteMode::Backspace,
            target_domains: Vec::new(),
            target_apps: Vec::new(),
            profile_id: None,
            is_locked: false,
            is_enabled: true,
        })
        .expect("insert");

    let eng = SnippetEngine::new(SnippetsConfig {
        enabled: false,
        auto_undo_on_backspace: true,
        prefer_shift_left_in_browsers: true,
    });
    eng.sync_from_storage(&storage, None).expect("sync");
    let tel = eng.telemetry();
    assert!(!tel.enabled);
    assert!(!tel.hook_active);
    assert_eq!(tel.active_snippet_count, 1);

    let sim = eng
        .simulate_sandbox_test(
            Some(&storage),
            None,
            "test ;kod",
            None,
            None,
            &HashMap::new(),
        )
        .expect("sandbox");
    assert!(sim.matched);
    assert_eq!(sim.trigger.as_deref(), Some(";kod"));
    assert_eq!(sim.output_text, "test fn main() {  }");
    assert_eq!(sim.cursor_pos, Some(17));
    assert_eq!(sim.delete_chars, 4);

    storage.shutdown();
    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(target_os = "windows")]
#[test]
fn tounicodeex_flag_0x04_translates_shifted_and_caps_states_without_deadkey_mutation() {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetKeyboardLayout, ToUnicodeEx};

    let mut out = [0_u16; 4];
    #[allow(unsafe_code)]
    let hkl = unsafe { GetKeyboardLayout(0) };

    let unshifted = hook_win32::build_kbd_state_from_mods(0);
    #[allow(unsafe_code)]
    let rc_low = unsafe {
        ToUnicodeEx(u32::from(b'A'), 0x1E, unshifted.as_ptr(), out.as_mut_ptr(), 4, 0x04, hkl)
    };
    assert_eq!(rc_low, 1);
    assert_eq!(out[0], u16::from(b'a'));

    let shifted = hook_win32::build_kbd_state_from_mods(1); // MOD_SHIFT
    #[allow(unsafe_code)]
    let rc_hi = unsafe {
        ToUnicodeEx(u32::from(b'A'), 0x1E, shifted.as_ptr(), out.as_mut_ptr(), 4, 0x04, hkl)
    };
    assert_eq!(rc_hi, 1);
    assert_eq!(out[0], u16::from(b'A'));

    let caps = hook_win32::build_kbd_state_from_mods(1 << 5); // MOD_CAPS
    #[allow(unsafe_code)]
    let rc_caps = unsafe {
        ToUnicodeEx(u32::from(b'A'), 0x1E, caps.as_ptr(), out.as_mut_ptr(), 4, 0x04, hkl)
    };
    assert_eq!(rc_caps, 1);
    assert_eq!(out[0], u16::from(b'A'));

    assert!(hook_win32::is_standalone_modifier_vk(0xA2)); // VK_LCONTROL
    assert!(hook_win32::is_standalone_modifier_vk(0xA5)); // VK_RMENU
    assert!(!hook_win32::is_standalone_modifier_vk(0x32)); // VK_2 (`Ctrl+2` clears ring, not standalone)
    assert!(hook_win32::is_shortcut_modifier_held(1 << 1)); // LCtrl blocked
    assert!(hook_win32::is_shortcut_modifier_held(1 << 3)); // LAlt blocked
    assert!(hook_win32::is_shortcut_modifier_held(1 << 6)); // Win blocked
    assert!(!hook_win32::is_shortcut_modifier_held((1 << 1) | (1 << 4))); // AltGr (LCtrl+RAlt) allowed
}

#[test]
fn turkish_case_folding_punctuation_boundary_and_secret_masking_work() {
    let entries = vec![
        runtime_item(
            "tr1",
            ";ŞİFRE",
            SnippetTriggerMode::Boundary,
            &[],
            &[],
            0,
            "Sır:{{totp:GitHub}}",
        ),
        runtime_item(
            "iban",
            ";iban",
            SnippetTriggerMode::Boundary,
            &[],
            &[],
            1,
            "TR330006",
        ),
    ];
    let trie = ReverseTrie::build(&entries);

    // 1. Mid-word punctuation (`foo;iban `) must NOT trigger falsely
    let mut ring = TypingRing::default();
    for ch in "foo;iban ".chars() {
        ring.push_char(ch);
    }
    assert!(matches!(
        match_buffer_suffix(&ring, &trie, &entries, Some(' '), None, None),
        MatchDecision::None
    ));

    // 2. Turkish uppercase `;ŞİFRE` matches lowercase `;şifre,` punctuation boundary cleanly
    ring.clear();
    for ch in ";şifre,".chars() {
        ring.push_char(ch);
    }
    match match_buffer_suffix(&ring, &trie, &entries, Some(','), None, None) {
        MatchDecision::Exact {
            delete_chars,
            entry,
            trailing_char,
        } => {
            assert_eq!(delete_chars, 7);
            assert_eq!(entry.id, "tr1");
            assert_eq!(trailing_char, Some(','));
            let sum = summary_from_entry(&entry);
            assert_eq!(sum.preview, "•••••• (Gizli şablon)");
        }
        other => panic!("expected Exact Turkish trigger, got {other:?}"),
    }
}

#[test]
fn clear_sensitive_session_purges_locked_snippets_and_transactional_import_rolls_back() {
    let dir = std::env::temp_dir().join(format!("panom_snip_purge_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let paths = AppPaths::from_root(dir.clone(), false).expect("paths");
    let storage = Arc::new(StorageEngine::open(&paths).expect("open"));
    storage
        .setup_vault("Sifrem123456!Panom")
        .expect("setup vault");

    let open_id = storage
        .upsert_snippet(&UpsertSnippetInput {
            id: None,
            trigger: ";acik".to_owned(),
            title: "Açık".to_owned(),
            expansion: "Her zaman".to_owned(),
            category: "general".to_owned(),
            trigger_mode: SnippetTriggerMode::Instant,
            paste_mode: SnippetPasteMode::Utf16,
            delete_mode: SnippetDeleteMode::Auto,
            target_domains: Vec::new(),
            target_apps: Vec::new(),
            profile_id: None,
            is_locked: false,
            is_enabled: true,
        })
        .expect("insert open");

    let locked_id = storage
        .upsert_snippet(&UpsertSnippetInput {
            id: None,
            trigger: ";kasa".to_owned(),
            title: "KasaGizli".to_owned(),
            expansion: "CokGizliBilgi".to_owned(),
            category: "secret".to_owned(),
            trigger_mode: SnippetTriggerMode::Instant,
            paste_mode: SnippetPasteMode::Utf16,
            delete_mode: SnippetDeleteMode::Backspace,
            target_domains: Vec::new(),
            target_apps: Vec::new(),
            profile_id: None,
            is_locked: true,
            is_enabled: true,
        })
        .expect("insert locked");

    let eng = SnippetEngine::new(SnippetsConfig::default());
    eng.sync_from_storage(&storage, None).expect("sync");
    assert_eq!(eng.telemetry().active_snippet_count, 2);
    assert!(eng.find_entry_by_id(&locked_id).is_some());

    // Vault auto-lock / panic-lock RAM clear must purge locked entries immediately
    eng.clear_sensitive_session();
    assert!(eng.find_entry_by_id(&locked_id).is_none());
    assert!(eng.find_entry_by_id(&open_id).is_some());

    // Soft-deleted locked snippet cannot be resurrected when vault is locked
    storage.delete_snippet(&locked_id).expect("delete locked");
    storage.lock_vault();
    let res = storage.upsert_snippet(&UpsertSnippetInput {
        id: Some(locked_id),
        trigger: ";yeni".to_owned(),
        title: "Hack".to_owned(),
        expansion: "hacked".to_owned(),
        category: "general".to_owned(),
        trigger_mode: SnippetTriggerMode::Instant,
        paste_mode: SnippetPasteMode::Utf16,
        delete_mode: SnippetDeleteMode::Auto,
        target_domains: Vec::new(),
        target_apps: Vec::new(),
        profile_id: None,
        is_locked: false,
        is_enabled: true,
    });
    assert!(res.is_err());

    // Transactional import rollback: invalid second entry must roll back first entry too
    let before_cnt = storage.list_snippets().expect("list before").len();
    let bad_pack = r#"[
      {"trigger":";bir","title":"Bir","expansion":"OK"},
      {"trigger":"x","title":"Bad","expansion":"too short"}
    ]"#;
    assert!(storage.import_snippets_json(bad_pack).is_err());
    let after_cnt = storage.list_snippets().expect("list after").len();
    assert_eq!(before_cnt, after_cnt);

    storage.shutdown();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn terminal_delete_mode_and_picker_key_classification_behave_accurately() {
    use crate::popup_win32::{PopupKeyAction, classify_picker_key_with_mods};

    assert!(!hook_win32::resolve_use_shift_left(
        SnippetDeleteMode::Auto,
        true,
        Some("wt.exe")
    ));
    assert!(hook_win32::resolve_use_shift_left(
        SnippetDeleteMode::Auto,
        true,
        Some("chrome.exe")
    ));
    assert!(hook_win32::is_terminal_proc(Some("WindowsTerminal.exe")));

    // Candidate mode intercepts ArrowDown / Enter / 1..9 / Esc / Alt+B
    assert_eq!(
        classify_picker_key_with_mods(0x28, false, false, false, false, false),
        Some(PopupKeyAction::ArrowDown)
    );
    assert_eq!(
        classify_picker_key_with_mods(0x0D, false, false, false, false, false),
        Some(PopupKeyAction::Confirm {
            plain_text_only: false,
            with_enter: false
        })
    );
    assert_eq!(
        classify_picker_key_with_mods(0x32, false, false, false, false, false),
        Some(PopupKeyAction::PasteSlot {
            slot_index: 1,
            plain_text_only: false,
            with_enter: false
        })
    );
    // Prompt input focus mode allows Enter / Digits while keeping Esc & Alt+B active
    assert_eq!(
        classify_picker_key_with_mods(0x0D, false, false, false, false, true),
        None
    );
    assert_eq!(
        classify_picker_key_with_mods(0x32, false, false, false, false, true),
        None
    );
    assert_eq!(
        classify_picker_key_with_mods(0x1B, false, false, false, false, true),
        Some(PopupKeyAction::Escape)
    );
    assert_eq!(
        classify_picker_key_with_mods(0x42, false, false, true, false, true),
        Some(PopupKeyAction::TogglePrivacyBlur)
    );
}

#[test]
fn punctuation_boundary_preserves_comma_across_picker_sandbox_and_uia_safety() {
    let dir = std::env::temp_dir().join(format!("panom_snip_punct_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let paths = AppPaths::from_root(dir.clone(), false).expect("paths");
    let storage = Arc::new(StorageEngine::open(&paths).expect("open"));

    let id = storage
        .upsert_snippet(&UpsertSnippetInput {
            id: None,
            trigger: ";selam".to_owned(),
            title: "Selamla".to_owned(),
            expansion: "Merhaba {{girdi:Ad}} ({{imleç}})".to_owned(),
            category: "general".to_owned(),
            trigger_mode: SnippetTriggerMode::Boundary,
            paste_mode: SnippetPasteMode::UiaValue,
            delete_mode: SnippetDeleteMode::Auto,
            target_domains: Vec::new(),
            target_apps: Vec::new(),
            profile_id: None,
            is_locked: false,
            is_enabled: true,
        })
        .expect("insert");

    let eng = SnippetEngine::new(SnippetsConfig {
        enabled: false,
        auto_undo_on_backspace: true,
        prefer_shift_left_in_browsers: true,
    });
    eng.sync_from_storage(&storage, None).expect("sync");

    // 1. Sandbox MUST recognize `,`, `.`, `!`, `?` boundaries and keep them after `{{imleç}}` suffix
    let mut inputs = HashMap::new();
    inputs.insert("Ad".to_owned(), "Ali".to_owned());
    let sim = eng
        .simulate_sandbox_test(
            Some(&storage),
            None,
            "Not: ;selam,",
            None,
            None,
            &inputs,
        )
        .expect("sandbox comma");
    assert!(sim.matched);
    assert_eq!(sim.delete_chars, 7);
    assert_eq!(sim.output_text, "Not: Merhaba Ali (),");
    assert_eq!(sim.cursor_pos, Some(18)); // before "),", right inside ()

    // 2. Picker session transitions keep `trailing_char` intact through prompt phase
    let entry = eng.find_entry_by_id(&id).expect("entry");
    eng.set_picker_session(Some(SnippetPickerSession {
        active: true,
        trigger: ";selam".to_owned(),
        delete_chars: 7,
        trailing_space: false,
        trailing_char: Some('?'),
        target_hwnd: 0,
        target_process: None,
        target_domain: None,
        candidates: vec![summary_from_entry(&entry)],
        prompt_fields: Vec::new(),
        prompt_snippet_id: None,
    }));
    let next = eng
        .execute_picker_choice(&id, Some(&storage), None, None, &HashMap::new())
        .expect("prompt phase")
        .expect("must return updated prompt session");
    assert_eq!(next.trailing_char, Some('?'));
    assert_eq!(next.prompt_fields, vec!["Ad".to_owned()]);

    // 3. UIA SetValue safety guard MUST allow ONLY empty field after delete and refuse non-empty overwrite
    #[cfg(target_os = "windows")]
    {
        assert!(crate::automation::uia_bridge::should_apply_uia_set_value(Some("")));
        assert!(!crate::automation::uia_bridge::should_apply_uia_set_value(Some(
            "Önceki metin "
        )));
        assert!(!crate::automation::uia_bridge::should_apply_uia_set_value(None));
    }

    storage.shutdown();
    let _ = std::fs::remove_dir_all(&dir);
}
