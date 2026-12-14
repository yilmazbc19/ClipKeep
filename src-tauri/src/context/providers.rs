use crate::clipboard_monitor::classifier::is_incognito_browser_window;
use crate::detection::FieldKind;
use crate::storage::search::{turkish_ascii_fold, turkish_fold};

use super::browser_url::{
    contains_word_match, is_browser_process, resolve_target_domain, to_registrable_domain,
};
use super::ranker::{ContextIntent, ContextSnapshot};

#[derive(Debug, Clone)]
pub struct RawTargetSignals {
    pub target_hwnd: isize,
    pub process_name: Option<String>,
    pub window_title: Option<String>,
    pub field_kind: FieldKind,
    pub is_password_field: bool,
    pub field_label: Option<String>,
    pub aria_role: Option<String>,
    pub automation_id: Option<String>,
    pub help_text: Option<String>,
    #[allow(dead_code)]
    pub adapter_id: Option<String>,
    pub enable_browser_omnibox_uia: bool,
}

/// Modular FAZ-07 extension contract (`ContextSignalProvider`) for extracting semantic
/// domain/project/form cues without reading sensitive field values.
pub trait ContextSignalProvider: Send + Sync {
    fn id(&self) -> &'static str;
    fn enrich(&self, raw: &RawTargetSignals, out: &mut ContextSnapshot);
}

#[derive(Debug, Default)]
pub struct BrowserDomainProvider;

impl ContextSignalProvider for BrowserDomainProvider {
    fn id(&self) -> &'static str {
        "browser_domain"
    }

    fn enrich(&self, raw: &RawTargetSignals, out: &mut ContextSnapshot) {
        if is_incognito_browser_window(raw.process_name.as_deref(), raw.window_title.as_deref()) {
            out.is_incognito = true;
            if is_browser_process(raw.process_name.as_deref()) {
                out.provider_tags.push("browser");
            }
            return;
        }
        let (domain, from_omnibox, _) = resolve_target_domain(
            raw.target_hwnd,
            raw.process_name.as_deref(),
            raw.window_title.as_deref(),
            raw.enable_browser_omnibox_uia,
        );
        if let Some(dom) = domain {
            out.registrable_domain = Some(to_registrable_domain(&dom));
            out.domain = Some(dom);
            out.domain_from_omnibox = from_omnibox;
        }
        if is_browser_process(raw.process_name.as_deref()) {
            out.provider_tags.push("browser");
        }
    }
}

#[derive(Debug, Default)]
pub struct IdeWorkspaceProvider;

const IDE_PROCESSES: &[&str] = &[
    "code.exe",
    "cursor.exe",
    "windsurf.exe",
    "devenv.exe",
    "idea64.exe",
    "rustrover64.exe",
    "clion64.exe",
    "pycharm64.exe",
    "webstorm64.exe",
    "windowsterminal.exe",
    "powershell.exe",
    "pwsh.exe",
    "cmd.exe",
    "wt.exe",
];

impl ContextSignalProvider for IdeWorkspaceProvider {
    fn id(&self) -> &'static str {
        "ide_workspace"
    }

    fn enrich(&self, raw: &RawTargetSignals, out: &mut ContextSnapshot) {
        let is_ide = raw.process_name.as_deref().is_some_and(|p| {
            let low = p.trim().to_ascii_lowercase();
            IDE_PROCESSES.iter().any(|candidate| *candidate == low)
        }) || matches!(raw.field_kind, FieldKind::CodeEditor);
        if !is_ide {
            return;
        }
        out.provider_tags.push("ide_terminal");
        if let Some(title) = raw.window_title.as_deref() {
            let lower = title.to_ascii_lowercase();
            for ext in [".rs", ".ts", ".tsx", ".js", ".py", ".sql", ".json", ".toml", ".yaml"] {
                if lower.contains(ext) {
                    out.workspace_hint = Some(ext.to_owned());
                    break;
                }
            }
            if out.workspace_hint.is_none()
                && let Some(first_seg) = title.split(" - ").next()
            {
                let trimmed = first_seg.trim();
                if !trimmed.is_empty() && trimmed.len() <= 48 {
                    out.workspace_hint = Some(trimmed.to_owned());
                }
            }
        }
        if matches!(out.intent, ContextIntent::General) {
            out.intent = ContextIntent::Code;
            out.intent_label_tr = "Kod / Terminal";
            out.confidence = 0.80;
        }
    }
}

#[derive(Debug, Default)]
pub struct TurkishFinanceFormProvider;

fn combined_folded_metadata(raw: &RawTargetSignals, include_window_title: bool) -> String {
    let mut parts = Vec::new();
    let title_slot = if include_window_title {
        raw.window_title.as_deref()
    } else {
        None
    };
    for s in [
        raw.field_label.as_deref(),
        raw.automation_id.as_deref(),
        raw.help_text.as_deref(),
        title_slot,
        raw.aria_role.as_deref(),
    ]
    .into_iter()
    .flatten()
    {
        let trimmed = s.trim();
        if !trimmed.is_empty() {
            parts.push(trimmed);
        }
    }
    turkish_ascii_fold(&turkish_fold(&parts.join(" ")))
}

fn build_control_hint(raw: &RawTargetSignals) -> Option<String> {
    let candidate = raw
        .field_label
        .as_deref()
        .or(raw.help_text.as_deref())
        .or(raw.automation_id.as_deref())?;
    let folded = turkish_ascii_fold(&turkish_fold(candidate));
    let clean: String = folded
        .split_whitespace()
        .take(4)
        .collect::<Vec<_>>()
        .join(" ");
    (!clean.is_empty()).then_some(clean)
}

fn contains_any_word(haystack: &str, terms: &[&str]) -> bool {
    terms
        .iter()
        .any(|t| contains_word_match(haystack, t, t.len() <= 4))
}

impl ContextSignalProvider for TurkishFinanceFormProvider {
    fn id(&self) -> &'static str {
        "tr_finance_form"
    }

    #[allow(clippy::too_many_lines)]
    fn enrich(&self, raw: &RawTargetSignals, out: &mut ContextSnapshot) {
        out.control_hint = build_control_hint(raw);
        let is_ide = out.provider_tags.contains(&"ide_terminal");
        // In IDEs / terminals, never let filenames in window_title (e.g. `iban_parser.rs`) override Code!
        let meta = combined_folded_metadata(raw, !is_ide);
        let is_chat_proc = raw.process_name.as_deref().is_some_and(|p| {
            matches!(
                p.trim().to_ascii_lowercase().as_str(),
                "whatsapp.exe" | "discord.exe" | "slack.exe" | "telegram.exe" | "ms-teams.exe" | "teams.exe"
            )
        });
        out.is_chat_or_search_surface = !raw.is_password_field
            && (is_chat_proc
                || matches!(raw.field_kind, FieldKind::ChatInput | FieldKind::Search));

        // Priority order: 2FA/OTP -> IBAN -> Card -> TCKN/VKN -> Password -> Email -> Phone -> Address -> URL -> Chat -> Search
        if matches!(raw.field_kind, FieldKind::Otp2fa)
            || contains_any_word(
                &meta,
                &[
                    "otp",
                    "2fa",
                    "authenticator",
                    "dogrulama kodu",
                    "onay kodu",
                    "tek kullanimlik",
                    "verification code",
                    "6-digit",
                    "totp",
                ],
            )
        {
            out.intent = ContextIntent::Otp2fa;
            out.intent_label_tr = "2FA / Doğrulama";
            out.confidence = 0.96;
            out.is_chat_or_search_surface = false;
            return;
        }

        if contains_any_word(&meta, &["iban", "alici hesap", "hesap no", "swift", "banka hesap"]) {
            out.intent = ContextIntent::Iban;
            out.intent_label_tr = "IBAN / Hesap";
            out.confidence = 0.95;
            out.is_chat_or_search_surface = false;
            return;
        }

        if contains_any_word(
            &meta,
            &["kredi kart", "kart numara", "card number", "cvv", "cvc", "son kullanma"],
        ) {
            out.intent = ContextIntent::Card;
            out.intent_label_tr = "Kart / Ödeme";
            out.confidence = 0.92;
            out.is_chat_or_search_surface = false;
            return;
        }

        if contains_any_word(&meta, &["tckn", "t.c. kimlik", "tc kimlik", "kimlik no"]) {
            out.intent = ContextIntent::Tckn;
            out.intent_label_tr = "TCKN / Kimlik";
            out.confidence = 0.93;
            out.is_chat_or_search_surface = false;
            return;
        }

        if contains_any_word(&meta, &["vkn", "vergi kimlik", "vergi no"]) {
            out.intent = ContextIntent::Vkn;
            out.intent_label_tr = "Vergi No (VKN)";
            out.confidence = 0.91;
            out.is_chat_or_search_surface = false;
            return;
        }

        if raw.is_password_field || matches!(raw.field_kind, FieldKind::Password) {
            out.intent = ContextIntent::Password;
            out.intent_label_tr = "Parola Alanı";
            out.confidence = 0.94;
            out.is_chat_or_search_surface = false;
            return;
        }

        if matches!(raw.field_kind, FieldKind::Email)
            || contains_any_word(&meta, &["eposta", "e-posta", "email", "e-mail", "mail adresi"])
        {
            out.intent = ContextIntent::Email;
            out.intent_label_tr = "E-posta";
            out.confidence = 0.90;
            return;
        }

        if contains_any_word(&meta, &["telefon", "cep tel", "gsm", "phone", "mobile"]) {
            out.intent = ContextIntent::Phone;
            out.intent_label_tr = "Telefon";
            out.confidence = 0.88;
            return;
        }

        if contains_any_word(
            &meta,
            &["teslimat adres", "fatura adres", "acik adres", "adres", "address", "sokak", "mahalle"],
        ) {
            out.intent = ContextIntent::Address;
            out.intent_label_tr = "Adres";
            out.confidence = 0.86;
            return;
        }

        if matches!(raw.field_kind, FieldKind::Url)
            || (!is_ide && contains_any_word(&meta, &["url", "web site", "baglanti", "link"]))
        {
            out.intent = ContextIntent::Url;
            out.intent_label_tr = "Bağlantı (URL)";
            out.confidence = 0.82;
            return;
        }

        if matches!(raw.field_kind, FieldKind::ChatInput) || is_chat_proc {
            out.intent = ContextIntent::Chat;
            out.intent_label_tr = "Sohbet / Mesaj";
            out.confidence = 0.82;
            return;
        }

        if matches!(raw.field_kind, FieldKind::Search) {
            out.intent = ContextIntent::Search;
            out.intent_label_tr = "Arama Kutusu";
            out.confidence = 0.72;
        }
    }
}
