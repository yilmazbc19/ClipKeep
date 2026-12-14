use std::collections::HashSet;

use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use zeroize::{Zeroize, Zeroizing};

use super::StorageEngine;
use super::crypto::{PinnedKey, decrypt_field, encrypt_field};
use super::now_epoch_ms;
use crate::error::{PanomError, PanomResult};

pub const MIN_SNIPPET_TRIGGER_CHARS: usize = 2;
pub const MAX_SNIPPET_TRIGGER_CHARS: usize = 24;
pub const MAX_SNIPPET_EXPANSION_BYTES: usize = 32 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SnippetTriggerMode {
    #[default]
    Boundary,
    Instant,
}

impl SnippetTriggerMode {
    #[must_use]
    pub const fn as_db(self) -> &'static str {
        match self {
            Self::Boundary => "boundary",
            Self::Instant => "instant",
        }
    }

    #[must_use]
    pub fn from_db(raw: &str) -> Self {
        if raw.eq_ignore_ascii_case("instant") {
            Self::Instant
        } else {
            Self::Boundary
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SnippetPasteMode {
    #[default]
    Auto,
    Clipboard,
    Utf16,
    UiaValue,
}

impl SnippetPasteMode {
    #[must_use]
    pub const fn as_db(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Clipboard => "clipboard",
            Self::Utf16 => "utf16",
            Self::UiaValue => "uiaValue",
        }
    }

    #[must_use]
    pub fn from_db(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "clipboard" => Self::Clipboard,
            "utf16" => Self::Utf16,
            "uiavalue" | "uia_value" => Self::UiaValue,
            _ => Self::Auto,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SnippetDeleteMode {
    #[default]
    Auto,
    Backspace,
    ShiftLeft,
}

impl SnippetDeleteMode {
    #[must_use]
    pub const fn as_db(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Backspace => "backspace",
            Self::ShiftLeft => "shiftLeft",
        }
    }

    #[must_use]
    pub fn from_db(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "backspace" => Self::Backspace,
            "shiftleft" | "shift_left" => Self::ShiftLeft,
            _ => Self::Auto,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct SnippetEncryptedMeta {
    #[serde(default)]
    title: String,
    #[serde(default)]
    target_domains: Vec<String>,
    #[serde(default)]
    target_apps: Vec<String>,
}

#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SnippetRecord {
    pub id: String,
    pub trigger: String,
    pub title: String,
    pub expansion: String,
    pub expansion_preview: String,
    pub category: String,
    pub trigger_mode: SnippetTriggerMode,
    pub paste_mode: SnippetPasteMode,
    pub delete_mode: SnippetDeleteMode,
    pub target_domains: Vec<String>,
    pub target_apps: Vec<String>,
    pub profile_id: Option<String>,
    pub is_locked: bool,
    pub needs_unlock: bool,
    pub is_enabled: bool,
    pub use_count: i64,
    pub updated_at: i64,
    pub has_cursor_marker: bool,
    pub has_secret_template: bool,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpsertSnippetInput {
    pub id: Option<String>,
    pub trigger: String,
    pub title: String,
    pub expansion: String,
    #[serde(default = "default_category")]
    pub category: String,
    #[serde(default)]
    pub trigger_mode: SnippetTriggerMode,
    #[serde(default)]
    pub paste_mode: SnippetPasteMode,
    #[serde(default)]
    pub delete_mode: SnippetDeleteMode,
    #[serde(default)]
    pub target_domains: Vec<String>,
    #[serde(default)]
    pub target_apps: Vec<String>,
    #[serde(default)]
    pub profile_id: Option<String>,
    #[serde(default)]
    pub is_locked: bool,
    #[serde(default = "default_true")]
    pub is_enabled: bool,
}

fn default_category() -> String {
    "general".to_owned()
}

const fn default_true() -> bool {
    true
}

#[derive(Debug, Clone)]
pub struct SnippetRuntimeEntry {
    pub id: String,
    pub trigger: Zeroizing<String>,
    pub title: Zeroizing<String>,
    pub expansion: Zeroizing<String>,
    pub category: String,
    pub trigger_mode: SnippetTriggerMode,
    pub paste_mode: SnippetPasteMode,
    pub delete_mode: SnippetDeleteMode,
    pub target_domains: Vec<String>,
    pub target_apps: Vec<String>,
    pub is_locked: bool,
    pub profile_id: Option<String>,
    pub use_count: i64,
}

fn trigger_aad(id: &str, scope: &str) -> String {
    format!("panom-v1|snippets|{id}|trigger|{scope}")
}

fn expansion_aad(id: &str, scope: &str) -> String {
    format!("panom-v1|snippets|{id}|expansion|{scope}")
}

fn meta_aad(id: &str, scope: &str) -> String {
    format!("panom-v1|snippets|{id}|meta|{scope}")
}

fn normalize_domain_list(domains: &[String]) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for raw in domains {
        let trimmed = raw.trim().to_ascii_lowercase();
        if trimmed.is_empty() {
            continue;
        }
        let reg = crate::context::browser_url::to_registrable_domain(&trimmed);
        let chosen = if reg.is_empty() { trimmed } else { reg };
        if seen.insert(chosen.clone()) {
            out.push(chosen);
        }
    }
    out
}

fn normalize_app_list(apps: &[String]) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for raw in apps {
        let trimmed = raw.trim().to_ascii_lowercase();
        if !trimmed.is_empty() && seen.insert(trimmed.clone()) {
            out.push(trimmed);
        }
    }
    out
}

fn normalize_trigger(raw: &str) -> PanomResult<String> {
    let trimmed = raw.trim();
    let len = trimmed.chars().count();
    if !(MIN_SNIPPET_TRIGGER_CHARS..=MAX_SNIPPET_TRIGGER_CHARS).contains(&len) {
        return Err(PanomError::Config(format!(
            "Kısaltma tetikleyicisi {MIN_SNIPPET_TRIGGER_CHARS}–{MAX_SNIPPET_TRIGGER_CHARS} karakter olmalıdır."
        )));
    }
    if trimmed.chars().any(char::is_control) || trimmed.chars().any(char::is_whitespace) {
        return Err(PanomError::Config(
            "Kısaltma tetikleyicisi boşluk veya kontrol karakteri içeremez.".to_owned(),
        ));
    }
    Ok(trimmed.to_owned())
}

#[must_use]
pub(crate) fn fold_trigger_char(ch: char) -> char {
    match ch {
        'İ' => 'i',
        'Ş' => 'ş',
        'Ğ' => 'ğ',
        'Ü' => 'ü',
        'Ö' => 'ö',
        'Ç' => 'ç',
        _ => ch.to_ascii_lowercase(),
    }
}

fn trigger_hash_keyed(local_dek: &PinnedKey, trigger: &str) -> Vec<u8> {
    let lowered: String = trigger.chars().map(fold_trigger_char).collect();
    blake3::keyed_hash(local_dek.as_bytes(), lowered.as_bytes())
        .as_bytes()
        .to_vec()
}

fn mask_snippet_preview(text: &str, is_locked: bool, has_secret_tpl: bool) -> String {
    if is_locked || has_secret_tpl {
        return "•••••• (Gizli şablon)".to_owned();
    }
    let clean = text
        .replace("{{imleç}}", "|")
        .replace("{{cursor}}", "|")
        .replace(['\r', '\n'], " ");
    let chars: Vec<char> = clean.chars().take(72).collect();
    if clean.chars().count() > 72 {
        format!("{}…", chars.into_iter().collect::<String>())
    } else {
        chars.into_iter().collect()
    }
}

fn has_secret_template_tag(expansion: &str) -> bool {
    let low = expansion.to_ascii_lowercase();
    low.contains("{{totp:") || low.contains("{{rastgele_sifre:") || low.contains("{{random_pass:")
}

fn has_cursor_tag(expansion: &str) -> bool {
    expansion.contains("{{imleç}}")
        || expansion.to_ascii_lowercase().contains("{{cursor}}")
        || expansion.to_ascii_lowercase().contains("{{imlec}}")
}

#[derive(Debug, Clone)]
struct RawSnippetRow {
    id: String,
    trig_nonce: Vec<u8>,
    trig_ct: Vec<u8>,
    exp_nonce: Vec<u8>,
    exp_ct: Vec<u8>,
    meta_nonce: Option<Vec<u8>>,
    meta_ct: Option<Vec<u8>>,
    key_scope: String,
    is_locked: bool,
    is_enabled: bool,
    trigger_mode: String,
    paste_mode: String,
    delete_mode: String,
    category: String,
    profile_id: Option<String>,
    use_count: i64,
    updated_at: i64,
}

fn decrypt_snippet_fields(
    row: &RawSnippetRow,
    key: &PinnedKey,
) -> PanomResult<(Zeroizing<String>, Zeroizing<String>, SnippetEncryptedMeta)> {
    let trig_bytes = decrypt_field(
        key,
        &trigger_aad(&row.id, &row.key_scope),
        &row.trig_nonce,
        &row.trig_ct,
    )?;
    let mut trig_vec = trig_bytes.to_vec();
    let trigger = Zeroizing::new(
        String::from_utf8(std::mem::take(&mut trig_vec))
            .map_err(|e| PanomError::Crypto(format!("Snippet tetik UTF-8 hatası: {e}")))?,
    );

    let exp_bytes = decrypt_field(
        key,
        &expansion_aad(&row.id, &row.key_scope),
        &row.exp_nonce,
        &row.exp_ct,
    )?;
    let mut exp_vec = exp_bytes.to_vec();
    let expansion = Zeroizing::new(
        String::from_utf8(std::mem::take(&mut exp_vec))
            .map_err(|e| PanomError::Crypto(format!("Snippet metin UTF-8 hatası: {e}")))?,
    );

    let meta = if let (Some(mn), Some(mc)) = (&row.meta_nonce, &row.meta_ct) {
        let meta_bytes = decrypt_field(key, &meta_aad(&row.id, &row.key_scope), mn, mc)?;
        serde_json::from_slice::<SnippetEncryptedMeta>(&meta_bytes).unwrap_or_default()
    } else {
        SnippetEncryptedMeta::default()
    };
    Ok((trigger, expansion, meta))
}

impl StorageEngine {
    #[allow(clippy::too_many_lines)]
    pub fn list_snippets(&self) -> PanomResult<Vec<SnippetRecord>> {
        let guard = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut stmt = guard
            .conn
            .prepare(
                "SELECT id, trigger_nonce, trigger_ciphertext, expansion_nonce, expansion_ciphertext,
                        meta_nonce, meta_ciphertext, key_scope, is_locked, is_enabled,
                        trigger_mode, paste_mode, delete_mode, category, profile_id,
                        use_count, updated_at
                 FROM snippets
                 WHERE deleted_at IS NULL
                 ORDER BY is_enabled DESC, use_count DESC, updated_at DESC",
            )
            .map_err(|e| PanomError::Database(format!("Snippet listeleme hatası: {e}")))?;

        let rows = stmt
            .query_map([], |r| {
                Ok(RawSnippetRow {
                    id: r.get(0)?,
                    trig_nonce: r.get(1)?,
                    trig_ct: r.get(2)?,
                    exp_nonce: r.get(3)?,
                    exp_ct: r.get(4)?,
                    meta_nonce: r.get(5)?,
                    meta_ct: r.get(6)?,
                    key_scope: r.get(7)?,
                    is_locked: r.get::<_, i64>(8)? != 0,
                    is_enabled: r.get::<_, i64>(9)? != 0,
                    trigger_mode: r.get(10)?,
                    paste_mode: r.get(11)?,
                    delete_mode: r.get(12)?,
                    category: r.get(13)?,
                    profile_id: r.get(14)?,
                    use_count: r.get(15)?,
                    updated_at: r.get(16)?,
                })
            })
            .map_err(|e| PanomError::Database(format!("Snippet satır okuma hatası: {e}")))?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| PanomError::Database(format!("Snippet satır toplama hatası: {e}")))?;

        let mut out = Vec::with_capacity(rows.len());
        for row in rows {
            let locked_row = row.is_locked || row.key_scope == "vault_dek";
            let key_opt: Option<&PinnedKey> = if locked_row {
                guard.vault_dek.as_ref()
            } else {
                Some(&guard.local_dek)
            };

            let Some(key) = key_opt else {
                out.push(SnippetRecord {
                    id: row.id,
                    trigger: "••••".to_owned(),
                    title: "🔒 Kilitli Kısaltma".to_owned(),
                    expansion: String::new(),
                    expansion_preview: "Kasa kilitliyken gizlendi".to_owned(),
                    category: row.category,
                    trigger_mode: SnippetTriggerMode::from_db(&row.trigger_mode),
                    paste_mode: SnippetPasteMode::from_db(&row.paste_mode),
                    delete_mode: SnippetDeleteMode::from_db(&row.delete_mode),
                    target_domains: Vec::new(),
                    target_apps: Vec::new(),
                    profile_id: row.profile_id,
                    is_locked: true,
                    needs_unlock: true,
                    is_enabled: row.is_enabled,
                    use_count: row.use_count,
                    updated_at: row.updated_at,
                    has_cursor_marker: false,
                    has_secret_template: true,
                });
                continue;
            };

            let (trig, exp, meta) = decrypt_snippet_fields(&row, key)?;
            let has_secret_tpl = has_secret_template_tag(&exp);
            let title = if meta.title.trim().is_empty() {
                (*trig).clone()
            } else {
                meta.title.clone()
            };
            let preview = mask_snippet_preview(&exp, locked_row, has_secret_tpl);
            out.push(SnippetRecord {
                id: row.id,
                trigger: (*trig).clone(),
                title,
                expansion: (*exp).clone(),
                expansion_preview: preview,
                category: row.category,
                trigger_mode: SnippetTriggerMode::from_db(&row.trigger_mode),
                paste_mode: SnippetPasteMode::from_db(&row.paste_mode),
                delete_mode: SnippetDeleteMode::from_db(&row.delete_mode),
                target_domains: meta.target_domains,
                target_apps: meta.target_apps,
                profile_id: row.profile_id,
                is_locked: locked_row,
                needs_unlock: false,
                is_enabled: row.is_enabled,
                use_count: row.use_count,
                updated_at: row.updated_at,
                has_cursor_marker: has_cursor_tag(&exp),
                has_secret_template: has_secret_tpl,
            });
        }
        Ok(out)
    }

    pub fn list_active_runtime_snippets(&self) -> PanomResult<Vec<SnippetRuntimeEntry>> {
        Ok(self
            .list_runtime_snippets_internal(false)?
            .into_iter()
            .map(|(entry, _)| entry)
            .collect())
    }

    pub fn list_all_snippets_for_backup(&self) -> PanomResult<Vec<(SnippetRuntimeEntry, bool)>> {
        self.list_runtime_snippets_internal(true)
    }

    fn list_runtime_snippets_internal(
        &self,
        include_disabled: bool,
    ) -> PanomResult<Vec<(SnippetRuntimeEntry, bool)>> {
        let guard = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let sql = if include_disabled {
            "SELECT id, trigger_nonce, trigger_ciphertext, expansion_nonce, expansion_ciphertext,
                    meta_nonce, meta_ciphertext, key_scope, is_locked, is_enabled,
                    trigger_mode, paste_mode, delete_mode, category, profile_id,
                    use_count, updated_at
             FROM snippets
             WHERE deleted_at IS NULL
             ORDER BY use_count DESC, updated_at DESC"
        } else {
            "SELECT id, trigger_nonce, trigger_ciphertext, expansion_nonce, expansion_ciphertext,
                    meta_nonce, meta_ciphertext, key_scope, is_locked, is_enabled,
                    trigger_mode, paste_mode, delete_mode, category, profile_id,
                    use_count, updated_at
             FROM snippets
             WHERE deleted_at IS NULL AND is_enabled != 0
             ORDER BY use_count DESC, updated_at DESC"
        };
        let mut stmt = guard
            .conn
            .prepare(sql)
            .map_err(|e| PanomError::Database(format!("Aktif snippet sorgu hatası: {e}")))?;

        let rows = stmt
            .query_map([], |r| {
                Ok(RawSnippetRow {
                    id: r.get(0)?,
                    trig_nonce: r.get(1)?,
                    trig_ct: r.get(2)?,
                    exp_nonce: r.get(3)?,
                    exp_ct: r.get(4)?,
                    meta_nonce: r.get(5)?,
                    meta_ct: r.get(6)?,
                    key_scope: r.get(7)?,
                    is_locked: r.get::<_, i64>(8)? != 0,
                    is_enabled: r.get::<_, i64>(9)? != 0,
                    trigger_mode: r.get(10)?,
                    paste_mode: r.get(11)?,
                    delete_mode: r.get(12)?,
                    category: r.get(13)?,
                    profile_id: r.get(14)?,
                    use_count: r.get(15)?,
                    updated_at: r.get(16)?,
                })
            })
            .map_err(|e| PanomError::Database(format!("Aktif snippet okuma hatası: {e}")))?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| PanomError::Database(format!("Aktif snippet toplama hatası: {e}")))?;

        let mut out = Vec::new();
        for row in rows {
            let is_enabled = row.is_enabled;
            let locked_row = row.is_locked || row.key_scope == "vault_dek";
            let key_opt: Option<&PinnedKey> = if locked_row {
                guard.vault_dek.as_ref()
            } else {
                Some(&guard.local_dek)
            };
            let Some(key) = key_opt else {
                continue;
            };
            let (trig, exp, meta) = decrypt_snippet_fields(&row, key)?;
            let title_str = if meta.title.trim().is_empty() {
                (*trig).clone()
            } else {
                meta.title
            };
            out.push((
                SnippetRuntimeEntry {
                    id: row.id,
                    trigger: trig,
                    title: Zeroizing::new(title_str),
                    expansion: exp,
                    category: row.category,
                    trigger_mode: SnippetTriggerMode::from_db(&row.trigger_mode),
                    paste_mode: SnippetPasteMode::from_db(&row.paste_mode),
                    delete_mode: SnippetDeleteMode::from_db(&row.delete_mode),
                    target_domains: meta.target_domains,
                    target_apps: meta.target_apps,
                    is_locked: locked_row,
                    profile_id: row.profile_id,
                    use_count: row.use_count,
                },
                is_enabled,
            ));
        }
        Ok(out)
    }

    #[allow(clippy::too_many_lines)]
    fn upsert_snippet_with_conn(
        conn: &rusqlite::Connection,
        local_dek: &PinnedKey,
        vault_dek: Option<&PinnedKey>,
        input: &UpsertSnippetInput,
    ) -> PanomResult<String> {
        let trigger = normalize_trigger(&input.trigger)?;
        if input.expansion.trim().is_empty() {
            return Err(PanomError::Config(
                "Genişletme metni boş olamaz.".to_owned(),
            ));
        }
        if input.expansion.len() > MAX_SNIPPET_EXPANSION_BYTES {
            return Err(PanomError::Config(
                "Genişletme metni 32 KB sınırını aşamaz.".to_owned(),
            ));
        }

        let existing_id = input
            .id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());

        if let Some(id) = existing_id {
            let existing_meta: Option<(String, i64, Option<i64>)> = conn
                .query_row(
                    "SELECT key_scope, is_locked, deleted_at FROM snippets WHERE id = ?1",
                    params![id],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )
                .optional()
                .map_err(|e| PanomError::Database(format!("Snippet kontrol hatası: {e}")))?;
            if let Some((scope, locked_flag, deleted_at)) = existing_meta {
                if (locked_flag != 0 || scope == "vault_dek") && vault_dek.is_none() {
                    return Err(PanomError::VaultLocked);
                }
                if deleted_at.is_some() {
                    return Err(PanomError::Database(format!(
                        "Silinmiş kısaltma geri yüklenemez: {id}"
                    )));
                }
            }
        }

        if input.is_locked && vault_dek.is_none() {
            return Err(if super::vault::has_vault_configured(conn) {
                PanomError::VaultLocked
            } else {
                PanomError::VaultNotConfigured
            });
        }

        let id = existing_id.map_or_else(|| uuid::Uuid::now_v7().to_string(), str::to_owned);
        let scope = if input.is_locked {
            "vault_dek"
        } else {
            "local_dek"
        };
        let key: PinnedKey = if input.is_locked {
            vault_dek.cloned().ok_or(PanomError::VaultLocked)?
        } else {
            local_dek.clone()
        };

        let meta = SnippetEncryptedMeta {
            title: input.title.trim().to_owned(),
            target_domains: normalize_domain_list(&input.target_domains),
            target_apps: normalize_app_list(&input.target_apps),
        };
        let mut meta_json = serde_json::to_vec(&meta)
            .map_err(|e| PanomError::Database(format!("Snippet meta serileştirme hatası: {e}")))?;

        let (tn, tc) = encrypt_field(&key, &trigger_aad(&id, scope), trigger.as_bytes())?;
        let (en, ec) =
            encrypt_field(&key, &expansion_aad(&id, scope), input.expansion.as_bytes())?;
        let (mn, mc) = encrypt_field(&key, &meta_aad(&id, scope), &meta_json)?;
        meta_json.zeroize();

        let thash = trigger_hash_keyed(local_dek, &trigger);
        let now = now_epoch_ms();
        let cat = if input.category.trim().is_empty() {
            "general"
        } else {
            input.category.trim()
        };

        if existing_id.is_some() {
            let changed = conn
                .execute(
                    "UPDATE snippets
                     SET trigger_hash = ?1, trigger_nonce = ?2, trigger_ciphertext = ?3,
                         expansion_nonce = ?4, expansion_ciphertext = ?5,
                         meta_nonce = ?6, meta_ciphertext = ?7,
                         key_scope = ?8, is_locked = ?9, is_enabled = ?10,
                         trigger_mode = ?11, paste_mode = ?12, delete_mode = ?13,
                         category = ?14, profile_id = ?15, updated_at = ?16
                     WHERE id = ?17 AND deleted_at IS NULL",
                    params![
                        thash,
                        tn,
                        tc,
                        en,
                        ec,
                        mn,
                        mc,
                        scope,
                        i64::from(input.is_locked),
                        i64::from(input.is_enabled),
                        input.trigger_mode.as_db(),
                        input.paste_mode.as_db(),
                        input.delete_mode.as_db(),
                        cat,
                        input.profile_id,
                        now,
                        id
                    ],
                )
                .map_err(|e| PanomError::Database(format!("Snippet güncelleme hatası: {e}")))?;
            if changed == 0 {
                return Err(PanomError::Database(format!("Snippet bulunamadı: {id}")));
            }
        } else {
            conn.execute(
                "INSERT INTO snippets (
                    id, trigger_hash, trigger_nonce, trigger_ciphertext,
                    expansion_nonce, expansion_ciphertext,
                    meta_nonce, meta_ciphertext,
                    key_scope, is_locked, is_enabled,
                    trigger_mode, paste_mode, delete_mode,
                    category, profile_id, use_count, updated_at
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, 0, ?17)",
                params![
                    id,
                    thash,
                    tn,
                    tc,
                    en,
                    ec,
                    mn,
                    mc,
                    scope,
                    i64::from(input.is_locked),
                    i64::from(input.is_enabled),
                    input.trigger_mode.as_db(),
                    input.paste_mode.as_db(),
                    input.delete_mode.as_db(),
                    cat,
                    input.profile_id,
                    now
                ],
            )
            .map_err(|e| PanomError::Database(format!("Snippet ekleme hatası: {e}")))?;
        }
        Ok(id)
    }

    pub fn upsert_snippet(&self, input: &UpsertSnippetInput) -> PanomResult<String> {
        let mut guard = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let id = Self::upsert_snippet_with_conn(
            &guard.conn,
            &guard.local_dek,
            guard.vault_dek.as_ref(),
            input,
        )?;
        if input.is_locked {
            guard.vault_last_activity = Some(std::time::Instant::now());
        }
        drop(guard);
        self.bump_mutation_gen();
        Ok(id)
    }

    pub fn set_snippet_enabled(&self, id: &str, enabled: bool) -> PanomResult<()> {
        let guard = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let row: Option<(String, i64)> = guard
            .conn
            .query_row(
                "SELECT key_scope, is_locked FROM snippets WHERE id = ?1 AND deleted_at IS NULL",
                params![id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
            .map_err(|e| PanomError::Database(format!("Snippet durum kontrol hatası: {e}")))?;
        let Some((scope, locked_flag)) = row else {
            return Err(PanomError::Database(format!("Snippet bulunamadı: {id}")));
        };
        if (locked_flag != 0 || scope == "vault_dek") && guard.vault_dek.is_none() {
            return Err(PanomError::VaultLocked);
        }
        guard
            .conn
            .execute(
                "UPDATE snippets SET is_enabled = ?1, updated_at = ?2 WHERE id = ?3",
                params![i64::from(enabled), now_epoch_ms(), id],
            )
            .map_err(|e| PanomError::Database(format!("Snippet etkinlik güncelleme hatası: {e}")))?;
        drop(guard);
        self.bump_mutation_gen();
        Ok(())
    }

    pub fn set_snippet_locked(&self, id: &str, locked: bool) -> PanomResult<()> {
        let mut guard = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let vault_key = guard.vault_dek.clone().ok_or_else(|| {
            if super::vault::has_vault_configured(&guard.conn) {
                PanomError::VaultLocked
            } else {
                PanomError::VaultNotConfigured
            }
        })?;
        let local_key = guard.local_dek.clone();

        let row: Option<RawSnippetRow> = guard
            .conn
            .query_row(
                "SELECT id, trigger_nonce, trigger_ciphertext, expansion_nonce, expansion_ciphertext,
                        meta_nonce, meta_ciphertext, key_scope, is_locked, is_enabled,
                        trigger_mode, paste_mode, delete_mode, category, profile_id,
                        use_count, updated_at
                 FROM snippets WHERE id = ?1 AND deleted_at IS NULL",
                params![id],
                |r| {
                    Ok(RawSnippetRow {
                        id: r.get(0)?,
                        trig_nonce: r.get(1)?,
                        trig_ct: r.get(2)?,
                        exp_nonce: r.get(3)?,
                        exp_ct: r.get(4)?,
                        meta_nonce: r.get(5)?,
                        meta_ct: r.get(6)?,
                        key_scope: r.get(7)?,
                        is_locked: r.get::<_, i64>(8)? != 0,
                        is_enabled: r.get::<_, i64>(9)? != 0,
                        trigger_mode: r.get(10)?,
                        paste_mode: r.get(11)?,
                        delete_mode: r.get(12)?,
                        category: r.get(13)?,
                        profile_id: r.get(14)?,
                        use_count: r.get(15)?,
                        updated_at: r.get(16)?,
                    })
                },
            )
            .optional()
            .map_err(|e| PanomError::Database(format!("Snippet kilit okuma hatası: {e}")))?;
        let Some(row) = row else {
            return Err(PanomError::Database(format!("Snippet bulunamadı: {id}")));
        };

        let old_key = if row.is_locked || row.key_scope == "vault_dek" {
            &vault_key
        } else {
            &local_key
        };
        let (trig, exp, meta) = decrypt_snippet_fields(&row, old_key)?;
        let new_scope = if locked { "vault_dek" } else { "local_dek" };
        let new_key = if locked { &vault_key } else { &local_key };
        let mut meta_json = serde_json::to_vec(&meta)
            .map_err(|e| PanomError::Database(format!("Snippet meta serileştirme hatası: {e}")))?;
        let (tn, tc) = encrypt_field(new_key, &trigger_aad(id, new_scope), trig.as_bytes())?;
        let (en, ec) = encrypt_field(new_key, &expansion_aad(id, new_scope), exp.as_bytes())?;
        let (mn, mc) = encrypt_field(new_key, &meta_aad(id, new_scope), &meta_json)?;
        meta_json.zeroize();

        guard
            .conn
            .execute(
                "UPDATE snippets
                 SET trigger_nonce = ?1, trigger_ciphertext = ?2,
                     expansion_nonce = ?3, expansion_ciphertext = ?4,
                     meta_nonce = ?5, meta_ciphertext = ?6,
                     key_scope = ?7, is_locked = ?8, updated_at = ?9
                 WHERE id = ?10",
                params![
                    tn,
                    tc,
                    en,
                    ec,
                    mn,
                    mc,
                    new_scope,
                    i64::from(locked),
                    now_epoch_ms(),
                    id
                ],
            )
            .map_err(|e| PanomError::Database(format!("Snippet kilit yazma hatası: {e}")))?;
        guard.vault_last_activity = Some(std::time::Instant::now());
        drop(guard);
        self.bump_mutation_gen();
        Ok(())
    }

    pub fn delete_snippet(&self, id: &str) -> PanomResult<()> {
        let guard = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let row: Option<(String, i64)> = guard
            .conn
            .query_row(
                "SELECT key_scope, is_locked FROM snippets WHERE id = ?1 AND deleted_at IS NULL",
                params![id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
            .map_err(|e| PanomError::Database(format!("Snippet silme kontrol hatası: {e}")))?;
        let Some((scope, locked_flag)) = row else {
            return Err(PanomError::Database(format!("Snippet bulunamadı: {id}")));
        };
        if (locked_flag != 0 || scope == "vault_dek") && guard.vault_dek.is_none() {
            return Err(PanomError::VaultLocked);
        }
        guard
            .conn
            .execute(
                "UPDATE snippets SET deleted_at = ?1, updated_at = ?1 WHERE id = ?2",
                params![now_epoch_ms(), id],
            )
            .map_err(|e| PanomError::Database(format!("Snippet silme hatası: {e}")))?;
        drop(guard);
        self.bump_mutation_gen();
        Ok(())
    }

    pub fn touch_snippet_used(&self, id: &str) -> PanomResult<()> {
        let guard = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard
            .conn
            .execute(
                "UPDATE snippets SET use_count = use_count + 1, updated_at = ?1 WHERE id = ?2 AND deleted_at IS NULL",
                params![now_epoch_ms(), id],
            )
            .map_err(|e| PanomError::Database(format!("Snippet kullanım sayacı hatası: {e}")))?;
        Ok(())
    }

    pub fn export_snippets_json(&self, include_locked: bool) -> PanomResult<String> {
        let items = self.list_snippets()?;
        let filtered: Vec<UpsertSnippetInput> = items
            .into_iter()
            .filter(|s| !s.is_locked || (include_locked && !s.needs_unlock))
            .map(|s| UpsertSnippetInput {
                id: None,
                trigger: s.trigger,
                title: s.title,
                expansion: s.expansion,
                category: s.category,
                trigger_mode: s.trigger_mode,
                paste_mode: s.paste_mode,
                delete_mode: s.delete_mode,
                target_domains: s.target_domains,
                target_apps: s.target_apps,
                profile_id: s.profile_id,
                is_locked: s.is_locked,
                is_enabled: s.is_enabled,
            })
            .collect();
        serde_json::to_string_pretty(&filtered)
            .map_err(|e| PanomError::Config(format!("JSON dışa aktarım hatası: {e}")))
    }

    pub fn import_snippets_json(&self, raw_json: &str) -> PanomResult<usize> {
        if raw_json.len() > 2 * 1024 * 1024 {
            return Err(PanomError::Config(
                "Kısaltma JSON paketi 2 MB sınırını aşamaz.".to_owned(),
            ));
        }
        let entries: Vec<UpsertSnippetInput> = serde_json::from_str(raw_json)
            .map_err(|e| PanomError::Config(format!("Geçersiz kısaltma JSON biçimi: {e}")))?;
        if entries.len() > 250 {
            return Err(PanomError::Config(
                "Tek seferde en fazla 250 kısaltma içe aktarılabilir.".to_owned(),
            ));
        }
        let mut guard = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let local_dek = guard.local_dek.clone();
        let vault_dek = guard.vault_dek.clone();
        let tx = guard
            .conn
            .unchecked_transaction()
            .map_err(|e| PanomError::Database(format!("Snippet içe aktarım işlem hatası: {e}")))?;
        let mut imported = 0_usize;
        let mut touched_locked = false;
        for mut entry in entries {
            entry.id = None;
            if entry.is_locked {
                touched_locked = true;
            }
            Self::upsert_snippet_with_conn(&tx, &local_dek, vault_dek.as_ref(), &entry)?;
            imported += 1;
        }
        tx.commit()
            .map_err(|e| PanomError::Database(format!("Snippet içe aktarım onay hatası: {e}")))?;
        if touched_locked {
            guard.vault_last_activity = Some(std::time::Instant::now());
        }
        drop(guard);
        self.bump_mutation_gen();
        Ok(imported)
    }

    pub fn seed_default_snippets_if_empty(&self) -> PanomResult<usize> {
        let guard = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let existing: i64 = guard
            .conn
            .query_row(
                "SELECT COUNT(*) FROM snippets WHERE deleted_at IS NULL",
                [],
                |r| r.get(0),
            )
            .unwrap_or(0);
        drop(guard);
        if existing > 0 {
            return Ok(0);
        }
        let samples = [
            UpsertSnippetInput {
                id: None,
                trigger: ";imza".to_owned(),
                title: "Hızlı İmza ({{imleç}})".to_owned(),
                expansion: "Merhaba,\n\n{{imleç}}\n\nİyi çalışmalar dilerim.\n({{bugün}})"
                    .to_owned(),
                category: "general".to_owned(),
                trigger_mode: SnippetTriggerMode::Boundary,
                paste_mode: SnippetPasteMode::Auto,
                delete_mode: SnippetDeleteMode::Auto,
                target_domains: Vec::new(),
                target_apps: Vec::new(),
                profile_id: None,
                is_locked: false,
                is_enabled: true,
            },
            UpsertSnippetInput {
                id: None,
                trigger: ";tarih".to_owned(),
                title: "Bugünün Tarihi".to_owned(),
                expansion: "{{bugün}} {{saat}}".to_owned(),
                category: "general".to_owned(),
                trigger_mode: SnippetTriggerMode::Boundary,
                paste_mode: SnippetPasteMode::Utf16,
                delete_mode: SnippetDeleteMode::Auto,
                target_domains: Vec::new(),
                target_apps: Vec::new(),
                profile_id: None,
                is_locked: false,
                is_enabled: true,
            },
            UpsertSnippetInput {
                id: None,
                trigger: ";iban".to_owned(),
                title: "Örnek IBAN".to_owned(),
                expansion: "TR33 0006 1005 1978 6457 8413 26".to_owned(),
                category: "bank".to_owned(),
                trigger_mode: SnippetTriggerMode::Boundary,
                paste_mode: SnippetPasteMode::Auto,
                delete_mode: SnippetDeleteMode::Auto,
                target_domains: Vec::new(),
                target_apps: Vec::new(),
                profile_id: None,
                is_locked: false,
                is_enabled: true,
            },
        ];
        for s in &samples {
            self.upsert_snippet(s)?;
        }
        Ok(samples.len())
    }
}
