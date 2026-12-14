use serde::{Deserialize, Serialize};

use crate::input::system_guard::is_process_blacklisted;
use crate::logging::PrivacySanitizer;

/// Screen-space bounding rectangle in physical pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScreenRect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

/// Semantic target classification derived solely from field metadata (never reading field value).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum FieldKind {
    Password,
    Otp2fa,
    Email,
    Search,
    Url,
    CodeEditor,
    ChatInput,
    RichText,
    PlainText,
    Unknown,
}

/// Canonical Win32 UI Automation `ControlTypeId` constants (`UIA_*ControlTypeId`).
pub mod control_types {
    pub const BUTTON: i32 = 50000;
    pub const CHECK_BOX: i32 = 50002;
    pub const COMBO_BOX: i32 = 50003;
    pub const EDIT: i32 = 50004;
    pub const IMAGE: i32 = 50006;
    pub const MENU_ITEM: i32 = 50011;
    pub const RADIO_BUTTON: i32 = 50013;
    pub const SCROLL_BAR: i32 = 50014;
    pub const SLIDER: i32 = 50015;
    pub const TAB_ITEM: i32 = 50019;
    #[cfg(test)]
    pub const TEXT: i32 = 50020;
    pub const TOOL_BAR: i32 = 50021;
    pub const CUSTOM: i32 = 50025;
    pub const GROUP: i32 = 50026;
    pub const THUMB: i32 = 50027;
    pub const DOCUMENT: i32 = 50030;
    pub const SPLIT_BUTTON: i32 = 50031;
    pub const PANE: i32 = 50033;
    pub const HEADER: i32 = 50034;
    pub const HEADER_ITEM: i32 = 50035;
    pub const TITLE_BAR: i32 = 50037;
}

/// Cached snapshot of a single UIA element (zero field content value).
#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Clone, Default)]
pub struct ElementSnapshot {
    pub control_type_id: i32,
    pub is_enabled: bool,
    pub is_offscreen: bool,
    pub is_password: bool,
    pub is_keyboard_focusable: bool,
    pub has_keyboard_focus: bool,
    pub has_value_pattern: bool,
    pub value_is_read_only: bool,
    pub has_text_edit_pattern: bool,
    pub has_text_pattern2: bool,
    pub caret_active: bool,
    pub native_hwnd: isize,
    pub name: String,
    pub automation_id: String,
    pub class_name: String,
    pub help_text: String,
    pub aria_role: String,
    pub aria_properties: String,
    pub bounding_rect: Option<ScreenRect>,
}

/// Decision returned by an [`AppAdapter`] override for specialized applications.
#[derive(Debug, Clone)]
pub struct AdapterVerdict {
    pub accepted: bool,
    pub is_password: bool,
    pub field_kind: FieldKind,
    pub reason: &'static str,
}

/// Extension point (`FAZ-02`): application-specific detection rules and overrides.
pub trait AppAdapter: Send + Sync {
    fn id(&self) -> &'static str;
    fn evaluate(
        &self,
        snap: &ElementSnapshot,
        process_name: Option<&str>,
        window_class: Option<&str>,
    ) -> Option<AdapterVerdict>;
}

/// Final classification across a leaf element and up to 3 ancestor hops.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChainVerdict {
    pub accepted: bool,
    pub is_password_field: bool,
    pub field_kind: FieldKind,
    pub matched_depth: usize,
    pub matched_hwnd: isize,
    pub control_type_id: i32,
    pub aria_role: Option<String>,
    pub field_label: Option<String>,
    pub automation_id: Option<String>,
    pub help_text: Option<String>,
    pub adapter_id: Option<&'static str>,
    pub reason: String,
    pub bounding_rect: Option<ScreenRect>,
}

const SHELL_WINDOW_CLASSES: &[&str] = &[
    "Progman",
    "WorkerW",
    "Shell_TrayWnd",
    "Shell_SecondaryTrayWnd",
    "NotifyIconOverflowWindow",
];

#[must_use]
pub fn is_shell_window_class(window_class: &str) -> bool {
    SHELL_WINDOW_CLASSES
        .iter()
        .any(|cls| cls.eq_ignore_ascii_case(window_class.trim()))
}

#[must_use]
pub const fn is_hard_reject_control(control_type_id: i32) -> bool {
    matches!(
        control_type_id,
        control_types::BUTTON
            | control_types::CHECK_BOX
            | control_types::IMAGE
            | control_types::MENU_ITEM
            | control_types::RADIO_BUTTON
            | control_types::SCROLL_BAR
            | control_types::SLIDER
            | control_types::TAB_ITEM
            | control_types::TOOL_BAR
            | control_types::TITLE_BAR
            | control_types::THUMB
            | control_types::HEADER
            | control_types::HEADER_ITEM
            | control_types::SPLIT_BUTTON
    )
}

/// Unicode + Turkish dotted-I tolerant lowercase folding (`"ŞİFRE"` -> `"şifre"`).
#[must_use]
pub fn fold_lowercase_tr(text: &str) -> String {
    text.to_lowercase().replace('\u{307}', "")
}

#[must_use]
pub fn contains_any_ci(haystack: &str, needles: &[&str]) -> bool {
    if haystack.is_empty() {
        return false;
    }
    let lower = fold_lowercase_tr(haystack);
    needles.iter().any(|n| lower.contains(n))
}

#[must_use]
pub fn has_standalone_word(haystack: &str, word: &str) -> bool {
    if haystack.is_empty() {
        return false;
    }
    fold_lowercase_tr(haystack)
        .split(|c: char| !c.is_alphanumeric())
        .any(|tok| tok == word)
}

#[must_use]
pub fn has_editable_marker(snap: &ElementSnapshot) -> bool {
    let role = snap.aria_role.trim();
    if role.eq_ignore_ascii_case("textbox")
        || role.eq_ignore_ascii_case("searchbox")
        || role.eq_ignore_ascii_case("combobox")
    {
        return !snap.value_is_read_only;
    }
    let marker_fields = [
        snap.class_name.as_str(),
        snap.automation_id.as_str(),
        snap.aria_properties.as_str(),
    ];
    let markers = [
        "contenteditable",
        "richedit",
        "scintilla",
        "monaco",
        "lexical",
        "slate",
        "codemirror",
        "prosemirror",
        "multiline=true",
    ];
    let has_marker = marker_fields.iter().any(|f| contains_any_ci(f, &markers));
    let aria_readonly = contains_any_ci(&snap.aria_properties, &["readonly=true"]);
    has_marker && !aria_readonly && !snap.value_is_read_only
}

fn sanitize_short_label(snap: &ElementSnapshot) -> Option<String> {
    let raw = [
        snap.name.as_str(),
        snap.help_text.as_str(),
        snap.automation_id.as_str(),
    ]
    .into_iter()
    .map(str::trim)
    .find(|s| !s.is_empty())?;
    let clean: String = PrivacySanitizer::global()
        .sanitize(raw)
        .chars()
        .take(128)
        .collect();
    if clean.is_empty() { None } else { Some(clean) }
}

/// Infers semantic [`FieldKind`] strictly from structural metadata (never reads input value).
#[must_use]
pub fn classify_field_kind(snap: &ElementSnapshot, process_name: Option<&str>) -> FieldKind {
    if snap.is_password {
        return FieldKind::Password;
    }

    let meta = fold_lowercase_tr(&format!(
        "{} {} {} {} {}",
        snap.name, snap.automation_id, snap.help_text, snap.aria_role, snap.class_name,
    ));

    if contains_any_ci(&meta, &["password", "parola", "şifre", "sifre", "passcode"])
        || has_standalone_word(&meta, "pin")
    {
        return FieldKind::Password;
    }
    if contains_any_ci(
        &meta,
        &[
            "otp",
            "2fa",
            "totp",
            "verification",
            "doğrulama",
            "dogrulama",
            "one-time",
        ],
    ) {
        return FieldKind::Otp2fa;
    }
    if contains_any_ci(&meta, &["email", "e-mail", "e-posta", "eposta"]) {
        return FieldKind::Email;
    }
    // Check URL/address bar BEFORE generic search so Chrome/Edge omnibox classifies as Url.
    if contains_any_ci(
        &meta,
        &[
            "address and search",
            "address bar",
            "adres çubuğu",
            "adres ve arama",
            "url",
            "http://",
            "https://",
            "web address",
        ],
    ) {
        return FieldKind::Url;
    }
    if snap.aria_role.eq_ignore_ascii_case("searchbox")
        || contains_any_ci(&meta, &["search", "arama", "ara..."])
    {
        return FieldKind::Search;
    }

    let proc_lower = process_name.unwrap_or_default().to_ascii_lowercase();
    if matches!(
        proc_lower.as_str(),
        "code.exe" | "cursor.exe" | "windsurf.exe" | "devenv.exe" | "idea64.exe"
    ) || contains_any_ci(&meta, &["monaco", "scintilla", "codemirror", "editor"])
    {
        return FieldKind::CodeEditor;
    }

    if matches!(
        proc_lower.as_str(),
        "whatsapp.exe"
            | "discord.exe"
            | "slack.exe"
            | "teams.exe"
            | "ms-teams.exe"
            | "telegram.exe"
    ) || contains_any_ci(&meta, &["lexical", "slate", "mesaj", "message"])
    {
        return FieldKind::ChatInput;
    }

    if snap.control_type_id == control_types::DOCUMENT
        || contains_any_ci(&meta, &["richedit", "prosemirror", "contenteditable"])
    {
        return FieldKind::RichText;
    }

    FieldKind::PlainText
}

struct DesktopShellRejectAdapter;
impl AppAdapter for DesktopShellRejectAdapter {
    fn id(&self) -> &'static str {
        "desktop_shell_guard"
    }

    fn evaluate(
        &self,
        _snap: &ElementSnapshot,
        _process_name: Option<&str>,
        window_class: Option<&str>,
    ) -> Option<AdapterVerdict> {
        let cls = window_class?;
        if is_shell_window_class(cls) {
            return Some(AdapterVerdict {
                accepted: false,
                is_password: false,
                field_kind: FieldKind::Unknown,
                reason: "Masaüstü / Görev Çubuğu kabuğu engellendi",
            });
        }
        None
    }
}

struct OfficeWordExcelAdapter;
impl AppAdapter for OfficeWordExcelAdapter {
    fn id(&self) -> &'static str {
        "office_word_excel"
    }

    fn evaluate(
        &self,
        snap: &ElementSnapshot,
        process_name: Option<&str>,
        _window_class: Option<&str>,
    ) -> Option<AdapterVerdict> {
        let proc = process_name?;
        let is_office = proc.eq_ignore_ascii_case("winword.exe")
            || proc.eq_ignore_ascii_case("excel.exe")
            || proc.eq_ignore_ascii_case("outlook.exe");
        if !is_office {
            return None;
        }
        if snap.class_name.contains("_WwG") || snap.class_name.contains("EXCEL6") {
            return Some(AdapterVerdict {
                accepted: !snap.value_is_read_only,
                is_password: snap.is_password,
                field_kind: FieldKind::RichText,
                reason: if snap.value_is_read_only {
                    "Office alanı salt-okunur"
                } else {
                    "Office Word/Excel editör yüzeyi doğrulandı"
                },
            });
        }
        None
    }
}

struct CodeEditorAdapter;
impl AppAdapter for CodeEditorAdapter {
    fn id(&self) -> &'static str {
        "code_editor"
    }

    fn evaluate(
        &self,
        snap: &ElementSnapshot,
        process_name: Option<&str>,
        _window_class: Option<&str>,
    ) -> Option<AdapterVerdict> {
        let proc = process_name?;
        if !(proc.eq_ignore_ascii_case("code.exe")
            || proc.eq_ignore_ascii_case("cursor.exe")
            || proc.eq_ignore_ascii_case("windsurf.exe")
            || proc.eq_ignore_ascii_case("devenv.exe"))
        {
            return None;
        }
        if snap.control_type_id == control_types::DOCUMENT
            || snap.control_type_id == control_types::EDIT
        {
            let writable = (!snap.has_value_pattern || !snap.value_is_read_only)
                && (snap.caret_active
                    || snap.has_text_edit_pattern
                    || snap.is_keyboard_focusable
                    || has_editable_marker(snap));
            if writable {
                return Some(AdapterVerdict {
                    accepted: true,
                    is_password: snap.is_password,
                    field_kind: if snap.is_password {
                        FieldKind::Password
                    } else {
                        FieldKind::CodeEditor
                    },
                    reason: "Kod editörü aktif yazılabilir alan",
                });
            }
            if snap.has_value_pattern && snap.value_is_read_only {
                return Some(AdapterVerdict {
                    accepted: false,
                    is_password: false,
                    field_kind: FieldKind::Unknown,
                    reason: "IDE salt-okunur çıktı/log paneli reddedildi",
                });
            }
        }
        None
    }
}

struct ChatElectronAdapter;
impl AppAdapter for ChatElectronAdapter {
    fn id(&self) -> &'static str {
        "chat_electron"
    }

    fn evaluate(
        &self,
        snap: &ElementSnapshot,
        process_name: Option<&str>,
        _window_class: Option<&str>,
    ) -> Option<AdapterVerdict> {
        let proc = process_name?;
        if !(proc.eq_ignore_ascii_case("whatsapp.exe")
            || proc.eq_ignore_ascii_case("discord.exe")
            || proc.eq_ignore_ascii_case("slack.exe")
            || proc.eq_ignore_ascii_case("teams.exe")
            || proc.eq_ignore_ascii_case("ms-teams.exe")
            || proc.eq_ignore_ascii_case("telegram.exe"))
        {
            return None;
        }
        if (snap.control_type_id == control_types::DOCUMENT
            || snap.control_type_id == control_types::EDIT)
            && !snap.value_is_read_only
            && (snap.caret_active || snap.is_keyboard_focusable || has_editable_marker(snap))
        {
            return Some(AdapterVerdict {
                accepted: true,
                is_password: snap.is_password,
                field_kind: FieldKind::ChatInput,
                reason: "Sohbet / mesajlaşma yazma kutusu doğrulandı",
            });
        }
        None
    }
}

fn evaluate_single_snapshot(
    snap: &ElementSnapshot,
    process_name: Option<&str>,
    window_class: Option<&str>,
) -> Option<(bool, bool, FieldKind, Option<&'static str>, &'static str)> {
    let adapters: [&dyn AppAdapter; 4] = [
        &DesktopShellRejectAdapter,
        &OfficeWordExcelAdapter,
        &CodeEditorAdapter,
        &ChatElectronAdapter,
    ];
    for adapter in adapters {
        if let Some(v) = adapter.evaluate(snap, process_name, window_class) {
            return Some((
                v.accepted,
                v.is_password,
                v.field_kind,
                Some(adapter.id()),
                v.reason,
            ));
        }
    }

    let kind = classify_field_kind(snap, process_name);
    let is_pwd = snap.is_password || kind == FieldKind::Password;
    evaluate_by_control_type(snap, is_pwd, kind)
}

fn evaluate_by_control_type(
    snap: &ElementSnapshot,
    is_pwd: bool,
    kind: FieldKind,
) -> Option<(bool, bool, FieldKind, Option<&'static str>, &'static str)> {
    match snap.control_type_id {
        control_types::EDIT => {
            if snap.has_value_pattern && snap.value_is_read_only {
                return Some((
                    false,
                    false,
                    FieldKind::Unknown,
                    None,
                    "Edit alanı salt-okunur (IsReadOnly)",
                ));
            }
            if snap.has_value_pattern
                || snap.is_keyboard_focusable
                || snap.has_keyboard_focus
                || snap.has_text_edit_pattern
                || snap.caret_active
            {
                return Some((true, is_pwd, kind, None, "Edit kontrolü yazılabilir"));
            }
            Some((
                false,
                false,
                FieldKind::Unknown,
                None,
                "Edit kontrolü odaklanabilir değil",
            ))
        }
        control_types::COMBO_BOX => {
            if snap.has_value_pattern && !snap.value_is_read_only {
                return Some((
                    true,
                    is_pwd,
                    kind,
                    None,
                    "ComboBox düzenlenebilir metin alanı",
                ));
            }
            if snap.aria_role.eq_ignore_ascii_case("combobox")
                && !snap.value_is_read_only
                && (snap.is_keyboard_focusable || snap.has_keyboard_focus)
            {
                return Some((
                    true,
                    is_pwd,
                    kind,
                    None,
                    "ARIA combobox alanı düzenlenebilir",
                ));
            }
            Some((
                false,
                false,
                FieldKind::Unknown,
                None,
                "Salt-seçimli ComboBox (yazılamaz)",
            ))
        }
        control_types::DOCUMENT => {
            let editable_doc = (snap.has_value_pattern && !snap.value_is_read_only)
                || snap.caret_active
                || snap.has_text_edit_pattern
                || has_editable_marker(snap);
            if editable_doc && !snap.value_is_read_only {
                return Some((
                    true,
                    is_pwd,
                    kind,
                    None,
                    "Düzenlenebilir Document/contenteditable alanı",
                ));
            }
            Some((
                false,
                false,
                FieldKind::Unknown,
                None,
                "Salt-okunur Document / makale yüzeyi reddedildi",
            ))
        }
        control_types::CUSTOM | control_types::PANE | control_types::GROUP => {
            let writable = (snap.has_value_pattern && !snap.value_is_read_only)
                || snap.caret_active
                || (has_editable_marker(snap) && !snap.value_is_read_only);
            if writable {
                return Some((
                    true,
                    is_pwd,
                    kind,
                    None,
                    "Özel kapsayıcı aktif düzenlenebilir metin destekliyor",
                ));
            }
            None
        }
        _ => None,
    }
}

fn reject_verdict(
    reason: String,
    adapter_id: Option<&'static str>,
    leaf: Option<&ElementSnapshot>,
) -> ChainVerdict {
    ChainVerdict {
        accepted: false,
        is_password_field: false,
        field_kind: FieldKind::Unknown,
        matched_depth: 0,
        matched_hwnd: leaf.map_or(0, |s| s.native_hwnd),
        control_type_id: leaf.map_or(0, |s| s.control_type_id),
        aria_role: leaf
            .and_then(|s| (!s.aria_role.trim().is_empty()).then(|| s.aria_role.trim().to_owned())),
        field_label: leaf.and_then(sanitize_short_label),
        automation_id: leaf.and_then(|s| {
            (!s.automation_id.trim().is_empty()).then(|| s.automation_id.trim().chars().take(80).collect())
        }),
        help_text: leaf.and_then(|s| {
            (!s.help_text.trim().is_empty()).then(|| s.help_text.trim().chars().take(80).collect())
        }),
        adapter_id,
        reason,
        bounding_rect: leaf.and_then(|s| s.bounding_rect),
    }
}

/// Evaluates a leaf element and up to 3 parent hops (`chain[0..=3]`).
#[must_use]
#[allow(clippy::too_many_lines)]
pub fn evaluate_element_chain(
    chain: &[ElementSnapshot],
    process_name: Option<&str>,
    window_class: Option<&str>,
    allowlist: &[String],
) -> ChainVerdict {
    if let Some(cls) = window_class
        && is_shell_window_class(cls)
    {
        return reject_verdict(
            "Masaüstü / Görev Çubuğu kabuğu engellendi".to_owned(),
            Some("desktop_shell_guard"),
            chain.first(),
        );
    }

    let Some(leaf) = chain.first() else {
        return reject_verdict(
            "Hedef koordinatta UIA öğesi bulunamadı".to_owned(),
            None,
            None,
        );
    };

    if !leaf.is_enabled {
        return reject_verdict(
            "Devre dışı (IsEnabled=false) kontrol reddedildi".to_owned(),
            None,
            Some(leaf),
        );
    }

    if leaf.is_offscreen && !leaf.has_keyboard_focus && !leaf.caret_active {
        return reject_verdict(
            "Ekran dışı (IsOffscreen) odaklanmamış kontrol reddedildi".to_owned(),
            None,
            Some(leaf),
        );
    }

    if is_hard_reject_control(leaf.control_type_id) {
        return reject_verdict(
            format!(
                "Yazı alanı olmayan kontrol (ControlType={}) reddedildi",
                leaf.control_type_id
            ),
            None,
            Some(leaf),
        );
    }

    for (depth, snap) in chain.iter().take(4).enumerate() {
        if !snap.is_enabled && depth > 0 {
            break;
        }
        if let Some((accepted, is_pwd, kind, adapter_id, reason)) =
            evaluate_single_snapshot(snap, process_name, window_class)
        {
            return ChainVerdict {
                accepted,
                is_password_field: is_pwd,
                field_kind: kind,
                matched_depth: depth,
                matched_hwnd: if snap.native_hwnd != 0 {
                    snap.native_hwnd
                } else {
                    leaf.native_hwnd
                },
                control_type_id: snap.control_type_id,
                aria_role: (!snap.aria_role.trim().is_empty())
                    .then(|| snap.aria_role.trim().to_owned()),
                field_label: sanitize_short_label(snap).or_else(|| sanitize_short_label(leaf)),
                automation_id: (!snap.automation_id.trim().is_empty())
                    .then(|| snap.automation_id.trim().chars().take(80).collect())
                    .or_else(|| {
                        (!leaf.automation_id.trim().is_empty())
                            .then(|| leaf.automation_id.trim().chars().take(80).collect())
                    }),
                help_text: (!snap.help_text.trim().is_empty())
                    .then(|| snap.help_text.trim().chars().take(80).collect())
                    .or_else(|| {
                        (!leaf.help_text.trim().is_empty())
                            .then(|| leaf.help_text.trim().chars().take(80).collect())
                    }),
                adapter_id,
                reason: reason.to_owned(),
                bounding_rect: snap.bounding_rect.or(leaf.bounding_rect),
            };
        }
    }

    if is_process_blacklisted(process_name, allowlist) {
        let kind = classify_field_kind(leaf, process_name);
        let is_pwd = leaf.is_password || kind == FieldKind::Password;
        let field_kind = if is_pwd {
            FieldKind::Password
        } else if kind == FieldKind::Unknown {
            FieldKind::PlainText
        } else {
            kind
        };
        return ChainVerdict {
            accepted: true,
            is_password_field: is_pwd,
            field_kind,
            matched_depth: 0,
            matched_hwnd: leaf.native_hwnd,
            control_type_id: leaf.control_type_id,
            aria_role: (!leaf.aria_role.trim().is_empty())
                .then(|| leaf.aria_role.trim().to_owned()),
            field_label: sanitize_short_label(leaf),
            automation_id: (!leaf.automation_id.trim().is_empty())
                .then(|| leaf.automation_id.trim().chars().take(80).collect()),
            help_text: (!leaf.help_text.trim().is_empty())
                .then(|| leaf.help_text.trim().chars().take(80).collect()),
            adapter_id: Some("user_allowlist"),
            reason: "Kullanıcı allowlist kuralı ile kabul edildi".to_owned(),
            bounding_rect: leaf.bounding_rect,
        };
    }

    reject_verdict(
        "3 seviye ata taramasında düzenlenebilir metin alanı bulunamadı".to_owned(),
        None,
        Some(leaf),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snap(control_type_id: i32) -> ElementSnapshot {
        ElementSnapshot {
            control_type_id,
            is_enabled: true,
            ..ElementSnapshot::default()
        }
    }

    #[test]
    fn rejects_desktop_shell_buttons_and_disabled_controls() {
        let edit = ElementSnapshot {
            has_value_pattern: true,
            ..snap(control_types::EDIT)
        };
        let shell = evaluate_element_chain(
            std::slice::from_ref(&edit),
            Some("explorer.exe"),
            Some("Progman"),
            &[],
        );
        assert!(!shell.accepted);

        let btn = snap(control_types::BUTTON);
        // Even if button sits inside an editable container, leaf button must reject immediately.
        let btn_res = evaluate_element_chain(&[btn, edit], Some("chrome.exe"), None, &[]);
        assert!(!btn_res.accepted);

        let mut disabled_edit = snap(control_types::EDIT);
        disabled_edit.is_enabled = false;
        disabled_edit.has_value_pattern = true;
        let disabled_res = evaluate_element_chain(&[disabled_edit], Some("notepad.exe"), None, &[]);
        assert!(!disabled_res.accepted);
    }

    #[test]
    fn edit_and_combobox_respect_readonly_flags() {
        let mut editable = snap(control_types::EDIT);
        editable.has_value_pattern = true;
        editable.value_is_read_only = false;
        assert!(evaluate_element_chain(&[editable], Some("notepad.exe"), None, &[]).accepted);

        let mut ro = snap(control_types::EDIT);
        ro.has_value_pattern = true;
        ro.value_is_read_only = true;
        assert!(!evaluate_element_chain(&[ro], Some("notepad.exe"), None, &[]).accepted);

        let mut combo = snap(control_types::COMBO_BOX);
        combo.has_value_pattern = true;
        combo.value_is_read_only = false;
        assert!(evaluate_element_chain(&[combo], Some("explorer.exe"), None, &[]).accepted);

        let combo_ro = snap(control_types::COMBO_BOX);
        assert!(!evaluate_element_chain(&[combo_ro], Some("chrome.exe"), None, &[]).accepted);
    }

    #[test]
    fn chrome_news_document_rejects_while_contenteditable_or_caret_accepts() {
        let article_doc = ElementSnapshot {
            is_keyboard_focusable: true,
            ..snap(control_types::DOCUMENT)
        };
        assert!(!evaluate_element_chain(&[article_doc], Some("chrome.exe"), None, &[]).accepted);

        let content_editable = ElementSnapshot {
            aria_role: "textbox".to_owned(),
            is_keyboard_focusable: true,
            ..snap(control_types::DOCUMENT)
        };
        let res = evaluate_element_chain(&[content_editable], Some("chrome.exe"), None, &[]);
        assert!(res.accepted);
        assert_eq!(res.field_kind, FieldKind::RichText);

        let caret_doc = ElementSnapshot {
            caret_active: true,
            ..snap(control_types::DOCUMENT)
        };
        assert!(evaluate_element_chain(&[caret_doc], Some("msedge.exe"), None, &[]).accepted);
    }

    #[test]
    fn placeholder_leaf_walks_up_three_hops_to_editable_parent() {
        let leaf_text = snap(control_types::TEXT);
        let wrapper1 = snap(control_types::GROUP);
        let wrapper2 = snap(control_types::PANE);
        let parent_edit = ElementSnapshot {
            has_value_pattern: true,
            is_keyboard_focusable: true,
            name: "E-posta adresiniz".to_owned(),
            ..snap(control_types::EDIT)
        };

        let res = evaluate_element_chain(
            &[leaf_text, wrapper1, wrapper2, parent_edit],
            Some("chrome.exe"),
            None,
            &[],
        );
        assert!(res.accepted);
        assert_eq!(res.matched_depth, 3);
        assert_eq!(res.field_kind, FieldKind::Email);
    }

    #[test]
    fn classifies_password_otp_search_url_code_and_chat_fields() {
        let pwd = ElementSnapshot {
            is_password: true,
            has_value_pattern: true,
            ..snap(control_types::EDIT)
        };
        let pwd_res = evaluate_element_chain(&[pwd], Some("chrome.exe"), None, &[]);
        assert!(pwd_res.accepted);
        assert!(pwd_res.is_password_field);
        assert_eq!(pwd_res.field_kind, FieldKind::Password);

        let otp = ElementSnapshot {
            has_value_pattern: true,
            name: "2FA doğrulama kodu".to_owned(),
            ..snap(control_types::EDIT)
        };
        assert_eq!(
            evaluate_element_chain(&[otp], Some("chrome.exe"), None, &[]).field_kind,
            FieldKind::Otp2fa
        );

        let search = ElementSnapshot {
            has_value_pattern: true,
            aria_role: "searchbox".to_owned(),
            ..snap(control_types::EDIT)
        };
        assert_eq!(
            evaluate_element_chain(&[search], Some("edge.exe"), None, &[]).field_kind,
            FieldKind::Search
        );

        let vscode = ElementSnapshot {
            caret_active: true,
            is_keyboard_focusable: true,
            ..snap(control_types::DOCUMENT)
        };
        let code_res = evaluate_element_chain(&[vscode], Some("Code.exe"), None, &[]);
        assert!(code_res.accepted);
        assert_eq!(code_res.field_kind, FieldKind::CodeEditor);
        assert_eq!(code_res.adapter_id, Some("code_editor"));

        let whatsapp = ElementSnapshot {
            class_name: "lexical-rich-text".to_owned(),
            is_keyboard_focusable: true,
            ..snap(control_types::DOCUMENT)
        };
        let chat_res = evaluate_element_chain(&[whatsapp], Some("WhatsApp.exe"), None, &[]);
        assert!(chat_res.accepted);
        assert_eq!(chat_res.field_kind, FieldKind::ChatInput);
        assert_eq!(chat_res.adapter_id, Some("chat_electron"));
    }

    #[test]
    fn allowlist_overrides_hidden_uia_apps() {
        let opaque_pane = snap(control_types::PANE);
        assert!(
            !evaluate_element_chain(
                std::slice::from_ref(&opaque_pane),
                Some("mintty.exe"),
                None,
                &[]
            )
            .accepted
        );

        let allow = vec!["MINTTY.EXE".to_owned()];
        let allowed = evaluate_element_chain(&[opaque_pane], Some("mintty.exe"), None, &allow);
        assert!(allowed.accepted);
        assert_eq!(allowed.adapter_id, Some("user_allowlist"));

        // Buttons must still hard-reject even inside allowlisted apps
        let btn = snap(control_types::BUTTON);
        assert!(!evaluate_element_chain(&[btn], Some("mintty.exe"), None, &allow).accepted);

        // Real password Edit inside an allowlisted app uses normal UIA classification (preserves is_password_field)
        let pwd_edit = ElementSnapshot {
            has_value_pattern: true,
            name: "Parola".to_owned(),
            ..snap(control_types::EDIT)
        };
        let pwd_res = evaluate_element_chain(&[pwd_edit], Some("mintty.exe"), None, &allow);
        assert!(pwd_res.accepted);
        assert!(pwd_res.is_password_field);
        assert_eq!(pwd_res.field_kind, FieldKind::Password);
        assert_eq!(pwd_res.adapter_id, None);
    }

    #[test]
    fn turkish_uppercase_and_url_vs_security_classification_work_accurately() {
        let tr_pwd = ElementSnapshot {
            has_value_pattern: true,
            name: "ŞİFRE GİRİŞİ".to_owned(),
            ..snap(control_types::EDIT)
        };
        let r1 = evaluate_element_chain(&[tr_pwd], Some("chrome.exe"), None, &[]);
        assert_eq!(r1.field_kind, FieldKind::Password);
        assert!(r1.is_password_field);
        assert_eq!(r1.field_label.as_deref(), Some("ŞİFRE GİRİŞİ"));

        let tr_otp = ElementSnapshot {
            has_value_pattern: true,
            name: "DOĞRULAMA KODU".to_owned(),
            ..snap(control_types::EDIT)
        };
        assert_eq!(
            evaluate_element_chain(&[tr_otp], Some("chrome.exe"), None, &[]).field_kind,
            FieldKind::Otp2fa
        );

        let tr_email = ElementSnapshot {
            has_value_pattern: true,
            name: "E-POSTA".to_owned(),
            ..snap(control_types::EDIT)
        };
        assert_eq!(
            evaluate_element_chain(&[tr_email], Some("chrome.exe"), None, &[]).field_kind,
            FieldKind::Email
        );

        // "Security question" contains "uri" -> MUST NOT falsely become Url
        let sec_q = ElementSnapshot {
            has_value_pattern: true,
            name: "Security question".to_owned(),
            ..snap(control_types::EDIT)
        };
        assert_ne!(
            evaluate_element_chain(&[sec_q], Some("chrome.exe"), None, &[]).field_kind,
            FieldKind::Url
        );

        // Chrome omnibox "Address and search bar" -> Url, not Search
        let omnibox = ElementSnapshot {
            has_value_pattern: true,
            name: "Address and search bar".to_owned(),
            ..snap(control_types::EDIT)
        };
        assert_eq!(
            evaluate_element_chain(&[omnibox], Some("chrome.exe"), None, &[]).field_kind,
            FieldKind::Url
        );

        let pin_end = ElementSnapshot {
            has_value_pattern: true,
            name: "Enter PIN".to_owned(),
            ..snap(control_types::EDIT)
        };
        assert_eq!(
            evaluate_element_chain(&[pin_end], Some("chrome.exe"), None, &[]).field_kind,
            FieldKind::Password
        );

        let spinning = ElementSnapshot {
            has_value_pattern: true,
            name: "Spinning wheel label".to_owned(),
            ..snap(control_types::EDIT)
        };
        assert_ne!(
            evaluate_element_chain(&[spinning], Some("chrome.exe"), None, &[]).field_kind,
            FieldKind::Password
        );
    }
}
