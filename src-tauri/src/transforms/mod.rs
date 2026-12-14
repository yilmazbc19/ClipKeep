pub mod core_ops;
pub mod polish;
pub mod selection_win32;
pub mod surgeon;
pub mod template_vars;
#[cfg(test)]
mod tests;

use std::fs;
use std::path::Path;
use std::sync::atomic::AtomicU64;

use serde::{Deserialize, Serialize};

use crate::error::{PanomError, PanomResult};

use self::core_ops::{
    apply_clean_whitespace, apply_pdf_join, apply_plain_text, base64_decode_str,
    base64_encode_str, clean_url_tracking, detect_text_kind_hint, format_iban_compact,
    format_iban_grouped, format_phone_tr_e164, format_phone_tr_spaced, json_minify, json_pretty,
    lines_dedup, lines_join_csv, lines_number, lines_remove_empty, lines_sort_tr, redact_secrets,
    to_camel_case, to_constant_case, to_kebab_case, to_lower_tr, to_slug_tr, to_snake_case,
    to_title_tr, to_upper_tr, url_decode_str, url_encode_str,
};
use self::polish::TextPolishWizard;

pub const TRANSFORMS_CONFIG_FILENAME: &str = "transforms_config.json";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TransformCategory {
    Clean,
    Case,
    Format,
    Lines,
    Encode,
    Polish,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TransformDescriptor {
    pub id: String,
    pub label_tr: String,
    pub short_label: String,
    pub category: TransformCategory,
    pub description: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PipelinePreset {
    pub id: String,
    pub label_tr: String,
    pub step_ids: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuickActionDescriptor {
    pub id: String,
    pub label_tr: String,
    pub requires_writable: bool,
}

/// Extension Point #5 (`TextTransform`) contract for zero-allocation pure text conversions.
pub trait TextTransform {
    fn descriptor(&self) -> TransformDescriptor;
    fn run(&self, input: &str) -> PanomResult<String>;
}

/// Extension Point #6 (`QuickActionPlugin`) contract for local quick-actions bar items.
pub trait QuickActionPlugin {
    fn descriptor(&self) -> QuickActionDescriptor;
    fn is_available(&self, readonly: bool) -> bool {
        !(self.descriptor().requires_writable && readonly)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TransformOutput {
    pub transform_id: String,
    pub text: String,
    pub changed: bool,
    pub char_delta: isize,
}

#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TransformsConfig {
    pub quick_actions_enabled: bool,
    pub allow_ctrl_c_fallback: bool,
    pub enable_windows_spell_check: bool,
    pub spell_language: String,
    pub enable_smart_suggestions: bool,
    pub auto_restore_clipboard_on_rewrite: bool,
}

impl Default for TransformsConfig {
    fn default() -> Self {
        Self {
            quick_actions_enabled: true,
            allow_ctrl_c_fallback: true,
            enable_windows_spell_check: true,
            spell_language: "tr-TR".to_owned(),
            enable_smart_suggestions: true,
            auto_restore_clipboard_on_rewrite: true,
        }
    }
}

impl TransformsConfig {
    #[must_use]
    pub fn validated(mut self) -> Self {
        let lang = self.spell_language.trim();
        self.spell_language = if lang.is_empty() || lang.len() > 16 {
            "tr-TR".to_owned()
        } else {
            lang.to_owned()
        };
        self
    }

    #[must_use]
    pub fn load_from_dir(data_dir: &Path) -> Self {
        let path = data_dir.join(TRANSFORMS_CONFIG_FILENAME);
        let Ok(raw) = fs::read_to_string(path) else {
            return Self::default();
        };
        serde_json::from_str::<Self>(&raw).map_or_else(|_| Self::default(), Self::validated)
    }

    pub fn save_to_dir(&self, data_dir: &Path) -> PanomResult<()> {
        fs::create_dir_all(data_dir).map_err(PanomError::Io)?;
        let path = data_dir.join(TRANSFORMS_CONFIG_FILENAME);
        let tmp = data_dir.join(format!("{TRANSFORMS_CONFIG_FILENAME}.tmp"));
        let json = serde_json::to_string_pretty(&self.clone().validated())
            .map_err(|e| PanomError::Config(format!("Serileştirme hatası: {e}")))?;
        fs::write(&tmp, json).map_err(PanomError::Io)?;
        fs::rename(&tmp, &path).map_err(PanomError::Io)?;
        Ok(())
    }
}

#[allow(clippy::struct_field_names)]
#[derive(Default)]
pub struct TransformsTelemetry {
    pub transforms_applied_count: AtomicU64,
    pub templates_resolved_count: AtomicU64,
    pub in_place_rewrites_count: AtomicU64,
    pub undo_restores_count: AtomicU64,
    pub quick_captures_count: AtomicU64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TransformsStateSnapshot {
    pub config: TransformsConfig,
    pub transforms_applied_count: u64,
    pub templates_resolved_count: u64,
    pub in_place_rewrites_count: u64,
    pub undo_restores_count: u64,
    pub quick_captures_count: u64,
    pub transforms: Vec<TransformDescriptor>,
    pub pipelines: Vec<PipelinePreset>,
    pub quick_actions: Vec<QuickActionDescriptor>,
}

struct BuiltinTransform {
    id: &'static str,
    label_tr: &'static str,
    short_label: &'static str,
    category: TransformCategory,
    description: &'static str,
}

impl TextTransform for BuiltinTransform {
    fn descriptor(&self) -> TransformDescriptor {
        TransformDescriptor {
            id: self.id.to_owned(),
            label_tr: self.label_tr.to_owned(),
            short_label: self.short_label.to_owned(),
            category: self.category,
            description: self.description.to_owned(),
        }
    }

    fn run(&self, input: &str) -> PanomResult<String> {
        match self.id {
            "plain_text" => Ok(apply_plain_text(input)),
            "pdf_join" => Ok(apply_pdf_join(input)),
            "clean_whitespace" => Ok(apply_clean_whitespace(input)),
            "polish" => Ok(TextPolishWizard::polish(input).text),
            "redact_secrets" => Ok(redact_secrets(input)),
            "upper_tr" => Ok(to_upper_tr(input)),
            "lower_tr" => Ok(to_lower_tr(input)),
            "title_tr" => Ok(to_title_tr(input)),
            "snake_case" => Ok(to_snake_case(input)),
            "camel_case" => Ok(to_camel_case(input)),
            "kebab_case" => Ok(to_kebab_case(input)),
            "constant_case" => Ok(to_constant_case(input)),
            "slug_tr" => Ok(to_slug_tr(input)),
            "iban_grouped" => Ok(format_iban_grouped(input)),
            "iban_compact" => Ok(format_iban_compact(input)),
            "phone_tr_spaced" => Ok(format_phone_tr_spaced(input)),
            "phone_tr_e164" => Ok(format_phone_tr_e164(input)),
            "url_clean_tracking" | "strip_utm" => Ok(clean_url_tracking(input)),
            "json_pretty" => json_pretty(input),
            "json_minify" => json_minify(input),
            "url_encode" => Ok(url_encode_str(input)),
            "url_decode" => url_decode_str(input),
            "base64_encode" => Ok(base64_encode_str(input)),
            "base64_decode" => base64_decode_str(input),
            "lines_dedup" => Ok(lines_dedup(input)),
            "lines_sort_tr" => Ok(lines_sort_tr(input)),
            "lines_remove_empty" => Ok(lines_remove_empty(input)),
            "lines_number" => Ok(lines_number(input)),
            "lines_join_csv" => Ok(lines_join_csv(input)),
            other => Err(PanomError::Config(format!("Bilinmeyen dönüştürücü: {other}"))),
        }
    }
}

const BUILTIN_TRANSFORMS: &[BuiltinTransform] = &[
    BuiltinTransform {
        id: "polish",
        label_tr: "İmla Parlat (TR)",
        short_label: "İmla Parlat",
        category: TransformCategory::Polish,
        description: "Kod/URL'leri koruyarak boşluk, noktalama ve Türkçe cümle başlarını düzeltir.",
    },
    BuiltinTransform {
        id: "clean_whitespace",
        label_tr: "Görünmez & Boşluk Temizle",
        short_label: "Temizle",
        category: TransformCategory::Clean,
        description: "Zero-width, NBSP ve fazla boşlukları temizler.",
    },
    BuiltinTransform {
        id: "pdf_join",
        label_tr: "PDF Satır Birleştir",
        short_label: "PDF Birleştir",
        category: TransformCategory::Clean,
        description: "PDF kırık satırlarını ve tireli bölmeleri paragrafta birleştirir.",
    },
    BuiltinTransform {
        id: "plain_text",
        label_tr: "Saf Metin",
        short_label: "Saf Metin",
        category: TransformCategory::Clean,
        description: "Biçim ve CR karakterlerini düz UTF-8 satırlara çevirir.",
    },
    BuiltinTransform {
        id: "redact_secrets",
        label_tr: "Gizli Bilgileri Sansürle",
        short_label: "Sansürle",
        category: TransformCategory::Clean,
        description: "IBAN, TCKN, kart, telefon ve API anahtarlarını PrivacySanitizer ile maskeler.",
    },
    BuiltinTransform {
        id: "url_clean_tracking",
        label_tr: "URL Takip Temizle (30+)",
        short_label: "URL Temizle",
        category: TransformCategory::Format,
        description: "utm_*, fbclid, gclid, srsltid, mc_eid, igshid vb. izleme parametrelerini siler.",
    },
    BuiltinTransform {
        id: "iban_grouped",
        label_tr: "IBAN 4'lü Grupla",
        short_label: "IBAN 4'lü",
        category: TransformCategory::Format,
        description: "TR00 0000 ... 4'lü bloklu biçime çevirir.",
    },
    BuiltinTransform {
        id: "iban_compact",
        label_tr: "IBAN Bitişik",
        short_label: "IBAN Bitişik",
        category: TransformCategory::Format,
        description: "Banka formları için boşluksuz tek blok IBAN üretir.",
    },
    BuiltinTransform {
        id: "phone_tr_spaced",
        label_tr: "TR Telefon (05XX)",
        short_label: "05XX Biçim",
        category: TransformCategory::Format,
        description: "05XX XXX XX XX okunur biçimine çevirir.",
    },
    BuiltinTransform {
        id: "phone_tr_e164",
        label_tr: "TR Telefon (+90 E.164)",
        short_label: "+90 E.164",
        category: TransformCategory::Format,
        description: "+905XXXXXXXXX uluslararası biçime çevirir.",
    },
    BuiltinTransform {
        id: "json_pretty",
        label_tr: "JSON Güzelleştir",
        short_label: "JSON Pretty",
        category: TransformCategory::Format,
        description: "Geçerli JSON verisini 2 boşluklu girintiler.",
    },
    BuiltinTransform {
        id: "json_minify",
        label_tr: "JSON Tek Satır",
        short_label: "JSON Minify",
        category: TransformCategory::Format,
        description: "JSON verisini boşluksuz tek satıra sıkıştırır.",
    },
    BuiltinTransform {
        id: "upper_tr",
        label_tr: "BÜYÜK HARF (TR)",
        short_label: "BÜYÜK",
        category: TransformCategory::Case,
        description: "Türkçe i→İ, ı→I kurallarıyla tümünü büyütür.",
    },
    BuiltinTransform {
        id: "lower_tr",
        label_tr: "küçük harf (TR)",
        short_label: "küçük",
        category: TransformCategory::Case,
        description: "Türkçe İ→i, I→ı kurallarıyla tümünü küçültür.",
    },
    BuiltinTransform {
        id: "title_tr",
        label_tr: "Başlık Düzeni (TR)",
        short_label: "Başlık",
        category: TransformCategory::Case,
        description: "Her kelimenin ilk harfini Türkçe kurallarla büyütür.",
    },
    BuiltinTransform {
        id: "snake_case",
        label_tr: "snake_case",
        short_label: "snake_case",
        category: TransformCategory::Case,
        description: "Kelimeleri alt çizgiyle birleştirir.",
    },
    BuiltinTransform {
        id: "camel_case",
        label_tr: "camelCase",
        short_label: "camelCase",
        category: TransformCategory::Case,
        description: "Değişken adı biçimi (`örnekMetin`).",
    },
    BuiltinTransform {
        id: "kebab_case",
        label_tr: "kebab-case",
        short_label: "kebab-case",
        category: TransformCategory::Case,
        description: "Kelimeleri tire ile birleştirir.",
    },
    BuiltinTransform {
        id: "constant_case",
        label_tr: "CONSTANT_CASE",
        short_label: "CONST",
        category: TransformCategory::Case,
        description: "Sabit adı biçimi (`ORNEK_SABIT`).",
    },
    BuiltinTransform {
        id: "slug_tr",
        label_tr: "Türkçe URL Slug",
        short_label: "Slug",
        category: TransformCategory::Case,
        description: "ş/ğ/ü/ö/ç/ı karakterlerini ASCII'ye dönüştürüp slug üretir.",
    },
    BuiltinTransform {
        id: "lines_dedup",
        label_tr: "Tekrarlayan Satırları Sil",
        short_label: "Satır Dedup",
        category: TransformCategory::Lines,
        description: "Mükerrer satırları ilk geçtiği sırayı koruyarak eler.",
    },
    BuiltinTransform {
        id: "lines_sort_tr",
        label_tr: "Satırları Sırala (A-Z)",
        short_label: "Sırala",
        category: TransformCategory::Lines,
        description: "Satırları Türkçe küçük harfe göre sıralar.",
    },
    BuiltinTransform {
        id: "lines_remove_empty",
        label_tr: "Boş Satırları Sil",
        short_label: "Boş Sil",
        category: TransformCategory::Lines,
        description: "Yalnız boşluk içeren satırları kaldırır.",
    },
    BuiltinTransform {
        id: "lines_number",
        label_tr: "Satırları Numaralandır",
        short_label: "1. 2. 3.",
        category: TransformCategory::Lines,
        description: "Her satırın başına `1. ` numarası ekler.",
    },
    BuiltinTransform {
        id: "lines_join_csv",
        label_tr: "Virgülle Birleştir",
        short_label: "CSV Birleştir",
        category: TransformCategory::Lines,
        description: "Satırları `, ` ayracıyla tek satıra toplar.",
    },
    BuiltinTransform {
        id: "url_encode",
        label_tr: "URL Encode",
        short_label: "URL Enc",
        category: TransformCategory::Encode,
        description: "RFC 3986 uyumlu yüzde kodlama.",
    },
    BuiltinTransform {
        id: "url_decode",
        label_tr: "URL Decode",
        short_label: "URL Dec",
        category: TransformCategory::Encode,
        description: "Yüzde kodlanmış metni UTF-8 olarak çözer.",
    },
    BuiltinTransform {
        id: "base64_encode",
        label_tr: "Base64 Kodla",
        short_label: "B64 Enc",
        category: TransformCategory::Encode,
        description: "UTF-8 metni standart Base64 dizisine çevirir.",
    },
    BuiltinTransform {
        id: "base64_decode",
        label_tr: "Base64 Çöz",
        short_label: "B64 Dec",
        category: TransformCategory::Encode,
        description: "Base64 dizisini UTF-8 metne çözer.",
    },
];

struct BuiltinQuickAction {
    id: &'static str,
    label_tr: &'static str,
    requires_writable: bool,
}

impl QuickActionPlugin for BuiltinQuickAction {
    fn descriptor(&self) -> QuickActionDescriptor {
        QuickActionDescriptor {
            id: self.id.to_owned(),
            label_tr: self.label_tr.to_owned(),
            requires_writable: self.requires_writable,
        }
    }
}

const BUILTIN_QUICK_ACTIONS: &[BuiltinQuickAction] = &[
    BuiltinQuickAction {
        id: "save_note",
        label_tr: "Nota Kaydet",
        requires_writable: false,
    },
    BuiltinQuickAction {
        id: "save_locked_note",
        label_tr: "Kilitli Satır Yap",
        requires_writable: false,
    },
    BuiltinQuickAction {
        id: "clean_copy",
        label_tr: "Temiz Kopyala",
        requires_writable: false,
    },
    BuiltinQuickAction {
        id: "polish_rewrite",
        label_tr: "İmla Parlat (Yerinde)",
        requires_writable: true,
    },
    BuiltinQuickAction {
        id: "redact_rewrite",
        label_tr: "Sansürle (Yerinde)",
        requires_writable: true,
    },
];

#[must_use]
pub fn list_transforms() -> Vec<TransformDescriptor> {
    BUILTIN_TRANSFORMS.iter().map(TextTransform::descriptor).collect()
}

#[must_use]
pub fn list_quick_actions() -> Vec<QuickActionDescriptor> {
    list_quick_actions_for_mode(false)
}

#[must_use]
pub fn list_quick_actions_for_mode(readonly: bool) -> Vec<QuickActionDescriptor> {
    BUILTIN_QUICK_ACTIONS
        .iter()
        .filter(|act| act.is_available(readonly))
        .map(QuickActionPlugin::descriptor)
        .collect()
}

#[must_use]
pub fn list_pipelines() -> Vec<PipelinePreset> {
    vec![
        PipelinePreset {
            id: "pdf_polish".to_owned(),
            label_tr: "PDF Birleştir → Temizle → İmla Parlat".to_owned(),
            step_ids: vec![
                "pdf_join".to_owned(),
                "clean_whitespace".to_owned(),
                "polish".to_owned(),
            ],
        },
        PipelinePreset {
            id: "clean_redact".to_owned(),
            label_tr: "Boşluk Temizle → Gizli Bilgileri Sansürle".to_owned(),
            step_ids: vec![
                "clean_whitespace".to_owned(),
                "redact_secrets".to_owned(),
            ],
        },
        PipelinePreset {
            id: "clean_slug".to_owned(),
            label_tr: "Temizle → Türkçe URL Slug".to_owned(),
            step_ids: vec![
                "clean_whitespace".to_owned(),
                "slug_tr".to_owned(),
            ],
        },
    ]
}

fn find_transform(id: &str) -> PanomResult<&'static BuiltinTransform> {
    BUILTIN_TRANSFORMS
        .iter()
        .find(|t| t.id == id)
        .ok_or_else(|| PanomError::Config(format!("Dönüştürücü bulunamadı: {id}")))
}

#[allow(clippy::cast_possible_wrap)]
pub fn apply_transform(id: &str, input: &str) -> PanomResult<TransformOutput> {
    let tr = find_transform(id)?;
    let out = tr.run(input)?;
    let changed = out != input;
    let delta = out.chars().count() as isize - input.chars().count() as isize;
    Ok(TransformOutput {
        transform_id: id.to_owned(),
        text: out,
        changed,
        char_delta: delta,
    })
}

#[allow(clippy::cast_possible_wrap)]
pub fn apply_transform_pipeline(step_ids: &[String], input: &str) -> PanomResult<TransformOutput> {
    if step_ids.is_empty() {
        return Err(PanomError::Config("Dönüşüm zinciri boş olamaz".to_owned()));
    }
    let mut cur = input.to_owned();
    for id in step_ids {
        cur = find_transform(id.trim())?.run(&cur)?;
    }
    let delta = cur.chars().count() as isize - input.chars().count() as isize;
    Ok(TransformOutput {
        transform_id: step_ids.join("+"),
        changed: cur != input,
        text: cur,
        char_delta: delta,
    })
}

/// Returns up to 3 context-aware transforms best fitting `input` so 320px UI stays unclutterred.
#[must_use]
pub fn suggest_transforms_for_text(input: &str) -> Vec<TransformDescriptor> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }
    let mut ids: Vec<&'static str> = Vec::new();
    let kind = detect_text_kind_hint(trimmed);
    let lower_head: String = trimmed.chars().take(12).collect::<String>().to_ascii_lowercase();

    if kind == "url" || lower_head.starts_with("http://") || lower_head.starts_with("https://") {
        let cleaned_url = clean_url_tracking(trimmed);
        if cleaned_url != trimmed {
            ids.push("url_clean_tracking");
        }
        ids.push("url_decode");
        ids.push("redact_secrets");
    } else if kind == "iban" {
        if trimmed.contains(' ') {
            ids.push("iban_compact");
        } else {
            ids.push("iban_grouped");
        }
        ids.push("redact_secrets");
    } else if kind == "phone" {
        if trimmed.starts_with('+') {
            ids.push("phone_tr_spaced");
        } else {
            ids.push("phone_tr_e164");
        }
        ids.push("redact_secrets");
    } else if (trimmed.starts_with('{') || trimmed.starts_with('['))
        && serde_json::from_str::<serde_json::Value>(trimmed).is_ok()
    {
        if trimmed.contains('\n') {
            ids.push("json_minify");
        } else {
            ids.push("json_pretty");
        }
        ids.push("redact_secrets");
    } else if trimmed.lines().count() >= 3 {
        let total_lines = trimmed.lines().count();
        let short_lines = trimmed.lines().filter(|l| l.trim().len() < 55).count();
        if short_lines == total_lines {
            ids.push("lines_dedup");
            ids.push("lines_sort_tr");
            ids.push("lines_join_csv");
        } else {
            ids.push("pdf_join");
            ids.push("polish");
            ids.push("clean_whitespace");
        }
    } else {
        // Scan at most 4 KB prefix for instant response on large texts
        let head_end = trimmed
            .char_indices()
            .nth(4096)
            .map_or(trimmed.len(), |(idx, _)| idx);
        let sample = &trimmed[..head_end];
        if redact_secrets(sample) != sample {
            ids.push("redact_secrets");
        }
        ids.push("polish");
        ids.push("clean_whitespace");
        if trimmed.split_whitespace().count() <= 8 {
            ids.push("title_tr");
        }
    }

    ids.truncate(3);
    ids.into_iter()
        .filter_map(|id| find_transform(id).ok().map(TextTransform::descriptor))
        .collect()
}
