use std::collections::HashMap;
use std::sync::{Arc, RwLock};

use rusqlite::params;
use serde::{Deserialize, Serialize};

use crate::error::{PanomError, PanomResult};

use super::{StorageEngine, get_setting, put_setting};

fn now_ms() -> i64 {
    i64::try_from(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_millis()),
    )
    .unwrap_or(0)
}

const SETTINGS_KEY_ACTIVE_PROFILE: &str = "faz14_active_profile";
const SETTINGS_KEY_APPEARANCE: &str = "faz14_appearance";
const SETTINGS_KEY_AUTO_BACKUP_PW: &str = "auto_backup_password_enc";
const SETTINGS_KEY_UI_LOCALE: &str = "ui_locale";
const SETTINGS_KEY_CLIPBOARD_RULES: &str = "clipboard_rules_v1";
const AUTO_BACKUP_PW_AAD: &str = "panom-v1|app_settings|auto_backup_password_enc|local_dek";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum PasteRuleMethod {
    #[default]
    Auto,
    CtrlV,
    CtrlShiftV,
    ShiftInsert,
    TypeUnicode,
    UiaValue,
}

impl PasteRuleMethod {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::CtrlV => "ctrl_v",
            Self::CtrlShiftV => "ctrl_shift_v",
            Self::ShiftInsert => "shift_insert",
            Self::TypeUnicode => "type_unicode",
            Self::UiaValue => "uia_value",
        }
    }

    #[must_use]
    pub fn parse(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "ctrl_v" | "ctrlv" => Self::CtrlV,
            "ctrl_shift_v" | "ctrlshiftv" => Self::CtrlShiftV,
            "shift_insert" | "shiftinsert" => Self::ShiftInsert,
            "type_unicode" | "typeunicode" => Self::TypeUnicode,
            "uia_value" | "uiavalue" => Self::UiaValue,
            _ => Self::Auto,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ThemeMode {
    #[default]
    System,
    Dark,
    Light,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum BackdropKind {
    #[default]
    Mica,
    Acrylic,
    Flat,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum TrayDoubleClickAction {
    #[default]
    Popup,
    Manager,
    Hud,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[allow(clippy::struct_excessive_bools)]
pub struct SystemAppearanceConfig {
    #[serde(default)]
    pub theme: ThemeMode,
    #[serde(default)]
    pub backdrop: BackdropKind,
    #[serde(default = "default_opacity")]
    pub opacity: f32,
    #[serde(default = "default_autostart_minimized")]
    pub autostart_minimized: bool,
    #[serde(default)]
    pub tray_double_click: TrayDoubleClickAction,
    #[serde(default = "default_auto_profile_switch")]
    pub auto_profile_switch: bool,
    #[serde(default = "default_font_scale")]
    pub font_scale: String,
    #[serde(default = "default_density")]
    pub density: String,
    #[serde(default = "default_color_palette")]
    pub color_palette: String,
    #[serde(default = "default_popup_size")]
    pub popup_size: String,
    #[serde(default)]
    pub popup_custom_width: Option<f64>,
    #[serde(default)]
    pub popup_custom_height: Option<f64>,
    #[serde(default)]
    pub popup_pinned_position: bool,
    #[serde(default)]
    pub popup_custom_x: Option<i32>,
    #[serde(default)]
    pub popup_custom_y: Option<i32>,
    #[serde(default)]
    pub popup_always_plain_paste: bool,
    #[serde(default)]
    pub popup_serial_paste: bool,
    #[serde(default)]
    pub popup_quick_slot_note_ids: [Option<String>; 3],
    #[serde(default)]
    pub auto_backup_enabled: bool,
    #[serde(default)]
    pub auto_backup_dir: String,
    #[serde(default)]
    pub last_auto_backup_ms: i64,
    #[serde(default)]
    pub auto_backup_password_set: bool,
}

const fn default_opacity() -> f32 {
    0.92
}

const fn default_autostart_minimized() -> bool {
    true
}

const fn default_auto_profile_switch() -> bool {
    true
}

fn default_font_scale() -> String {
    "md".to_owned()
}

fn default_density() -> String {
    "comfortable".to_owned()
}

fn default_color_palette() -> String {
    "sapphire".to_owned()
}

fn default_popup_size() -> String {
    "md".to_owned()
}

impl Default for SystemAppearanceConfig {
    fn default() -> Self {
        Self {
            theme: ThemeMode::System,
            backdrop: BackdropKind::Mica,
            opacity: default_opacity(),
            autostart_minimized: default_autostart_minimized(),
            tray_double_click: TrayDoubleClickAction::Popup,
            auto_profile_switch: true,
            font_scale: default_font_scale(),
            density: default_density(),
            color_palette: default_color_palette(),
            popup_size: default_popup_size(),
            popup_custom_width: None,
            popup_custom_height: None,
            popup_pinned_position: false,
            popup_custom_x: None,
            popup_custom_y: None,
            popup_always_plain_paste: false,
            popup_serial_paste: false,
            popup_quick_slot_note_ids: [None, None, None],
            auto_backup_enabled: false,
            auto_backup_dir: String::new(),
            last_auto_backup_ms: 0,
            auto_backup_password_set: false,
        }
    }
}

impl SystemAppearanceConfig {
    #[must_use]
    pub fn sanitized(mut self) -> Self {
        if !self.opacity.is_finite() {
            self.opacity = default_opacity();
        }
        self.opacity = self.opacity.clamp(0.65, 1.0);
        self.font_scale = match self.font_scale.trim() {
            "sm" | "lg" => self.font_scale.trim().to_owned(),
            _ => "md".to_owned(),
        };
        self.density = match self.density.trim() {
            "compact" => "compact".to_owned(),
            _ => "comfortable".to_owned(),
        };
        self.color_palette = match self.color_palette.trim() {
            "emerald" | "amethyst" | "amber" | "rose" | "cyan" | "slate" | "nord"
            | "obsidian" | "aurora" | "sunset" | "lavender" | "crimson" | "forest"
            | "gold" | "glacier" => self.color_palette.trim().to_owned(),
            _ => "sapphire".to_owned(),
        };
        self.popup_size = match self.popup_size.trim() {
            "sm" | "lg" => self.popup_size.trim().to_owned(),
            _ => "md".to_owned(),
        };
        self.popup_custom_width = self
            .popup_custom_width
            .filter(|v| v.is_finite())
            .map(|v| v.clamp(300.0, 760.0));
        self.popup_custom_height = self
            .popup_custom_height
            .filter(|v| v.is_finite())
            .map(|v| v.clamp(320.0, 860.0));
        self.popup_custom_x = self.popup_custom_x.map(|v| v.clamp(-7680, 15360));
        self.popup_custom_y = self.popup_custom_y.map(|v| v.clamp(-4320, 8640));
        self.auto_backup_dir = self.auto_backup_dir.trim().chars().take(512).collect();
        self
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkProfile {
    pub id: String,
    pub name: String,
    pub icon: String,
    pub is_builtin: bool,
    pub auto_apps: Vec<String>,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppRule {
    pub process_name: String,
    pub block_trigger: bool,
    pub paste_method: PasteRuleMethod,
    pub auto_profile_id: Option<String>,
    #[serde(default)]
    pub force_plain_paste: bool,
    #[serde(default)]
    pub popup_size: Option<String>,
    pub note: String,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecentAppEntry {
    pub process_name: String,
    pub last_seen_ms: i64,
}

/// Lock-light in-memory runtime snapshot read by hot paths (`WH_MOUSE_LL`, `PasteEngine`, `Popup`).
#[derive(Debug, Clone, Default)]
pub struct SystemRuntimeSnapshot {
    pub active_profile_id: String,
    pub rules: HashMap<String, AppRule>,
    pub profile_auto_apps: HashMap<String, Vec<String>>,
    pub recent_apps: Vec<RecentAppEntry>,
    pub appearance: SystemAppearanceConfig,
}

#[derive(Debug, Clone)]
pub struct SystemRuntimeCache {
    inner: Arc<RwLock<SystemRuntimeSnapshot>>,
}

impl Default for SystemRuntimeCache {
    fn default() -> Self {
        Self::new()
    }
}

impl SystemRuntimeCache {
    #[must_use]
    pub fn new() -> Self {
        Self {
            inner: Arc::new(RwLock::new(SystemRuntimeSnapshot {
                active_profile_id: "all".to_owned(),
                rules: HashMap::new(),
                profile_auto_apps: HashMap::new(),
                recent_apps: Vec::new(),
                appearance: SystemAppearanceConfig::default(),
            })),
        }
    }

    #[must_use]
    pub fn active_profile_id(&self) -> String {
        self.inner
            .read()
            .map_or_else(|_| "all".to_owned(), |g| g.active_profile_id.clone())
    }

    pub fn set_active_profile_id(&self, profile_id: &str) {
        let normalized = normalize_profile_id(profile_id);
        if let Ok(mut g) = self.inner.write() {
            g.active_profile_id = normalized;
        }
    }

    #[must_use]
    pub fn appearance(&self) -> SystemAppearanceConfig {
        self.inner
            .read()
            .map_or_else(|_| SystemAppearanceConfig::default(), |g| g.appearance.clone())
    }

    pub fn set_appearance(&self, cfg: SystemAppearanceConfig) {
        let clean = cfg.sanitized();
        if let Ok(mut g) = self.inner.write() {
            g.appearance = clean;
        }
    }

    pub fn replace_rules(&self, rules: Vec<AppRule>) {
        let mut map = HashMap::with_capacity(rules.len());
        for rule in rules {
            let key = normalize_process_name(&rule.process_name);
            if !key.is_empty() {
                map.insert(key, rule);
            }
        }
        if let Ok(mut g) = self.inner.write() {
            g.rules = map;
        }
    }

    pub fn replace_profiles(&self, profiles: &[WorkProfile]) {
        let mut map = HashMap::with_capacity(profiles.len());
        for p in profiles {
            if p.id != "all" && !p.auto_apps.is_empty() {
                map.insert(
                    p.id.clone(),
                    p.auto_apps
                        .iter()
                        .map(|a| normalize_process_name(a))
                        .filter(|a| !a.is_empty())
                        .collect(),
                );
            }
        }
        if let Ok(mut g) = self.inner.write() {
            g.profile_auto_apps = map;
        }
    }

    #[must_use]
    pub fn auto_profile_for_process(&self, process_name: Option<&str>) -> Option<String> {
        let key = normalize_process_name(process_name?);
        if key.is_empty() {
            return None;
        }
        let g = self.inner.read().ok()?;
        if let Some(rule) = g.rules.get(&key)
            && let Some(ref pid) = rule.auto_profile_id
        {
            return Some(pid.clone());
        }
        for (pid, apps) in &g.profile_auto_apps {
            if apps.iter().any(|a| a == &key) {
                return Some(pid.clone());
            }
        }
        None
    }

    #[must_use]
    pub fn rule_for_process(&self, process_name: Option<&str>) -> Option<AppRule> {
        let key = normalize_process_name(process_name?);
        if key.is_empty() {
            return None;
        }
        self.inner.read().ok()?.rules.get(&key).cloned()
    }

    #[must_use]
    pub fn is_process_blocked_by_rule(&self, process_name: Option<&str>) -> bool {
        self.rule_for_process(process_name)
            .is_some_and(|r| r.block_trigger)
    }

    #[must_use]
    pub fn paste_method_for_process(&self, process_name: Option<&str>) -> PasteRuleMethod {
        self.rule_for_process(process_name)
            .map_or(PasteRuleMethod::Auto, |r| r.paste_method)
    }

    pub fn record_recent_app(&self, process_name: Option<&str>) {
        let Some(raw) = process_name else {
            return;
        };
        let key = normalize_process_name(raw);
        if key.is_empty() {
            return;
        }
        if let Ok(mut g) = self.inner.write() {
            g.recent_apps
                .retain(|entry| !entry.process_name.eq_ignore_ascii_case(&key));
            g.recent_apps.insert(
                0,
                RecentAppEntry {
                    process_name: key,
                    last_seen_ms: now_ms(),
                },
            );
            if g.recent_apps.len() > 10 {
                g.recent_apps.truncate(10);
            }
        }
    }

    #[must_use]
    pub fn recent_apps(&self) -> Vec<RecentAppEntry> {
        self.inner
            .read()
            .map_or_else(|_| Vec::new(), |g| g.recent_apps.clone())
    }
}

#[must_use]
pub fn normalize_process_name(raw: &str) -> String {
    let trimmed = raw.trim();
    let basename = trimmed
        .rsplit(['\\', '/'])
        .next()
        .unwrap_or(trimmed)
        .trim();
    basename.to_ascii_lowercase()
}

#[must_use]
pub fn normalize_profile_id(raw: &str) -> String {
    let clean = raw.trim().to_ascii_lowercase();
    if clean.is_empty() {
        "all".to_owned()
    } else {
        clean
    }
}

/// Checks whether an item belonging to `item_profile_id` is visible under `active_profile_id`.
#[must_use]
pub fn matches_active_profile(item_profile_id: Option<&str>, active_profile_id: &str) -> bool {
    let active = normalize_profile_id(active_profile_id);
    if active == "all" {
        return true;
    }
    match item_profile_id.map(str::trim).filter(|s| !s.is_empty()) {
        None => true,
        Some(pid) if pid.eq_ignore_ascii_case("all") => true,
        Some(pid) => pid.eq_ignore_ascii_case(&active),
    }
}

impl StorageEngine {
    fn with_inner<F, T>(&self, f: F) -> PanomResult<T>
    where
        F: FnOnce(&mut super::StorageInner) -> Result<T, rusqlite::Error>,
    {
        let mut guard = self
            .inner
            .lock()
            .map_err(|_| PanomError::Database("StorageEngine mutex kilitli/bozuk".to_owned()))?;
        f(&mut guard).map_err(|e| PanomError::Database(e.to_string()))
    }

    fn with_inner_res<F, T>(&self, f: F) -> PanomResult<T>
    where
        F: FnOnce(&mut super::StorageInner) -> PanomResult<T>,
    {
        let mut guard = self
            .inner
            .lock()
            .map_err(|_| PanomError::Database("StorageEngine mutex kilitli/bozuk".to_owned()))?;
        f(&mut guard)
    }

    pub fn list_work_profiles(&self) -> PanomResult<Vec<WorkProfile>> {
        self.with_inner(|guard| {
            let mut stmt = guard.conn.prepare(
                "SELECT id, name, icon, is_builtin, auto_apps_json, updated_at
                 FROM work_profiles
                 ORDER BY is_builtin DESC, CASE id WHEN 'all' THEN 0 WHEN 'work' THEN 1 WHEN 'personal' THEN 2 ELSE 3 END, name ASC",
            )?;
            let rows = stmt.query_map([], |row| {
                let apps_json: String = row.get(4)?;
                let auto_apps: Vec<String> = serde_json::from_str(&apps_json).unwrap_or_default();
                Ok(WorkProfile {
                    id: row.get(0)?,
                    name: row.get(1)?,
                    icon: row.get(2)?,
                    is_builtin: row.get::<_, i64>(3)? != 0,
                    auto_apps,
                    updated_at: row.get(5)?,
                })
            })?;
            let mut out = Vec::new();
            for item in rows {
                out.push(item?);
            }
            Ok(out)
        })
    }

    pub fn upsert_work_profile(
        &self,
        id: &str,
        name: &str,
        icon: &str,
        auto_apps: &[String],
    ) -> PanomResult<WorkProfile> {
        let clean_id = normalize_profile_id(id);
        let clean_name = name.trim();
        if clean_name.is_empty() {
            return Err(PanomError::Database("Profil adı boş olamaz".to_owned()));
        }
        let clean_icon = if icon.trim().is_empty() {
            "layers"
        } else {
            icon.trim()
        };
        let apps: Vec<String> = auto_apps
            .iter()
            .map(|a| normalize_process_name(a))
            .filter(|a| !a.is_empty())
            .take(32)
            .collect();
        let apps_json =
            serde_json::to_string(&apps).map_err(|e| PanomError::Database(e.to_string()))?;
        let now = now_ms();

        self.with_inner(|guard| {
            guard.conn.execute(
                "INSERT INTO work_profiles (id, name, icon, is_builtin, auto_apps_json, created_at, updated_at)
                 VALUES (?1, ?2, ?3, 0, ?4, ?5, ?5)
                 ON CONFLICT(id) DO UPDATE SET
                   name = excluded.name,
                   icon = excluded.icon,
                   auto_apps_json = excluded.auto_apps_json,
                   updated_at = excluded.updated_at",
                params![clean_id, clean_name, clean_icon, apps_json, now],
            )?;
            let is_builtin: i64 = guard.conn.query_row(
                "SELECT is_builtin FROM work_profiles WHERE id = ?1",
                params![clean_id],
                |r| r.get(0),
            )?;
            Ok(WorkProfile {
                id: clean_id,
                name: clean_name.to_owned(),
                icon: clean_icon.to_owned(),
                is_builtin: is_builtin != 0,
                auto_apps: apps,
                updated_at: now,
            })
        })
    }

    pub fn delete_work_profile(&self, id: &str) -> PanomResult<bool> {
        let clean_id = normalize_profile_id(id);
        if matches!(clean_id.as_str(), "all" | "work" | "personal") {
            return Err(PanomError::Database(
                "Yerleşik profiller (Tümü / İş / Kişisel) silinemez".to_owned(),
            ));
        }
        self.with_inner(|guard| {
            let deleted = guard.conn.execute(
                "DELETE FROM work_profiles WHERE id = ?1 AND is_builtin = 0",
                params![clean_id],
            )?;
            Ok(deleted > 0)
        })
    }

    pub fn get_active_profile_id(&self) -> PanomResult<String> {
        self.with_inner_res(|guard| {
            let raw = get_setting(&guard.conn, SETTINGS_KEY_ACTIVE_PROFILE)?;
            Ok(raw
                .and_then(|bytes| String::from_utf8(bytes).ok())
                .map_or_else(|| "all".to_owned(), |s| normalize_profile_id(&s)))
        })
    }

    pub fn set_active_profile_id(&self, id: &str) -> PanomResult<String> {
        let clean = normalize_profile_id(id);
        self.with_inner_res(|guard| {
            put_setting(&guard.conn, SETTINGS_KEY_ACTIVE_PROFILE, clean.as_bytes())?;
            Ok(clean)
        })
    }

    pub fn get_appearance_settings(&self) -> PanomResult<SystemAppearanceConfig> {
        self.with_inner_res(|guard| {
            let pw_set = get_setting(&guard.conn, SETTINGS_KEY_AUTO_BACKUP_PW)?
                .is_some_and(|b| b.len() > super::NONCE_LEN);
            let mut cfg: SystemAppearanceConfig =
                match get_setting(&guard.conn, SETTINGS_KEY_APPEARANCE)? {
                    Some(bytes) => serde_json::from_slice(&bytes).unwrap_or_default(),
                    None => SystemAppearanceConfig::default(),
                }
                .sanitized();
            cfg.auto_backup_password_set = pw_set;
            Ok(cfg)
        })
    }

    pub fn save_appearance_settings(
        &self,
        cfg: SystemAppearanceConfig,
    ) -> PanomResult<SystemAppearanceConfig> {
        let mut clean = cfg.sanitized();
        self.with_inner_res(|guard| {
            let pw_set = get_setting(&guard.conn, SETTINGS_KEY_AUTO_BACKUP_PW)?
                .is_some_and(|b| b.len() > super::NONCE_LEN);
            clean.auto_backup_password_set = pw_set;
            let bytes =
                serde_json::to_vec(&clean).map_err(|e| PanomError::Database(e.to_string()))?;
            put_setting(&guard.conn, SETTINGS_KEY_APPEARANCE, &bytes)?;
            Ok(clean)
        })
    }

    pub fn get_ui_locale(&self) -> PanomResult<Option<String>> {
        self.with_inner_res(|guard| {
            let raw = get_setting(&guard.conn, SETTINGS_KEY_UI_LOCALE)?;
            Ok(raw
                .and_then(|bytes| String::from_utf8(bytes).ok())
                .map(|s| s.trim().to_owned())
                .filter(|s| !s.is_empty()))
        })
    }

    pub fn set_ui_locale(&self, locale: &str) -> PanomResult<String> {
        let clean = locale.trim().to_owned();
        if clean.is_empty() {
            return Err(PanomError::Database("Geçersiz dil kodu".to_owned()));
        }
        self.with_inner_res(|guard| {
            put_setting(&guard.conn, SETTINGS_KEY_UI_LOCALE, clean.as_bytes())?;
            Ok(clean)
        })
    }

    pub fn list_clipboard_rules(&self) -> PanomResult<Vec<crate::clipboard_monitor::rules::ClipboardRule>> {
        self.with_inner_res(|guard| {
            let Some(bytes) = get_setting(&guard.conn, SETTINGS_KEY_CLIPBOARD_RULES)? else {
                return Ok(Vec::new());
            };
            Ok(serde_json::from_slice(&bytes).unwrap_or_default())
        })
    }

    pub fn save_clipboard_rules(
        &self,
        rules: &[crate::clipboard_monitor::rules::ClipboardRule],
    ) -> PanomResult<Vec<crate::clipboard_monitor::rules::ClipboardRule>> {
        let clean = crate::clipboard_monitor::rules::validate_clipboard_rules(rules)?;
        let bytes = serde_json::to_vec(&clean)
            .map_err(|e| PanomError::Database(format!("Kural serileştirme hatası: {e}")))?;
        self.with_inner_res(|guard| {
            put_setting(&guard.conn, SETTINGS_KEY_CLIPBOARD_RULES, &bytes)?;
            Ok(clean)
        })
    }

    pub fn set_auto_backup_password(&self, password: &str) -> PanomResult<bool> {
        let trimmed = password.trim();
        if trimmed.is_empty() {
            return self.with_inner_res(|guard| {
                guard
                    .conn
                    .execute(
                        "DELETE FROM settings WHERE key = ?1",
                        params![SETTINGS_KEY_AUTO_BACKUP_PW],
                    )
                    .map_err(|e| PanomError::Database(format!("Otomatik yedek parolası silme hatası: {e}")))?;
                Ok(false)
            });
        }
        if trimmed.chars().count() < 8 {
            return Err(PanomError::Config(
                "Otomatik yedekleme parolası en az 8 karakter olmalıdır".to_owned(),
            ));
        }
        self.with_inner_res(|guard| {
            let (nonce, ct) =
                super::crypto::encrypt_field(&guard.local_dek, AUTO_BACKUP_PW_AAD, trimmed.as_bytes())?;
            let mut combined = Vec::with_capacity(nonce.len() + ct.len());
            combined.extend_from_slice(&nonce);
            combined.extend_from_slice(&ct);
            put_setting(&guard.conn, SETTINGS_KEY_AUTO_BACKUP_PW, &combined)?;
            Ok(true)
        })
    }

    pub fn get_auto_backup_password(&self) -> PanomResult<Option<zeroize::Zeroizing<String>>> {
        self.with_inner_res(|guard| {
            let Some(blob) = get_setting(&guard.conn, SETTINGS_KEY_AUTO_BACKUP_PW)? else {
                return Ok(None);
            };
            if blob.len() <= super::NONCE_LEN {
                return Ok(None);
            }
            let (nonce, ct) = blob.split_at(super::NONCE_LEN);
            let raw =
                super::crypto::decrypt_field(&guard.local_dek, AUTO_BACKUP_PW_AAD, nonce, ct)?;
            let text = String::from_utf8(raw.to_vec())
                .map_err(|e| PanomError::Crypto(format!("Otomatik yedek parolası UTF-8 hatası: {e}")))?;
            Ok(Some(zeroize::Zeroizing::new(text)))
        })
    }

    pub fn has_auto_backup_password(&self) -> PanomResult<bool> {
        self.with_inner_res(|guard| {
            Ok(get_setting(&guard.conn, SETTINGS_KEY_AUTO_BACKUP_PW)?
                .is_some_and(|b| b.len() > super::NONCE_LEN))
        })
    }

    pub fn set_item_profile_id(
        &self,
        kind: &str,
        id: &str,
        profile_id: Option<&str>,
    ) -> PanomResult<()> {
        let clean_profile = profile_id
            .map(normalize_profile_id)
            .filter(|p| p != "all");
        let now = now_ms();
        self.with_inner(|guard| {
            let sql = match kind {
                "folder" => "UPDATE folders SET profile_id = ?1, updated_at = ?2 WHERE id = ?3",
                "snippet" => "UPDATE snippets SET profile_id = ?1, updated_at = ?2 WHERE id = ?3",
                _ => "UPDATE notes SET profile_id = ?1, updated_at = ?2 WHERE id = ?3",
            };
            guard.conn.execute(sql, params![clean_profile, now, id])?;
            Ok(())
        })
    }

    pub fn note_profile_map(&self) -> PanomResult<HashMap<String, Option<String>>> {
        self.with_inner(|guard| {
            let mut stmt = guard
                .conn
                .prepare("SELECT id, profile_id FROM notes WHERE deleted_at IS NULL")?;
            let rows = stmt.query_map([], |row| Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?)))?;
            let mut out = HashMap::new();
            for item in rows {
                let (id, pid) = item?;
                out.insert(id, pid);
            }
            Ok(out)
        })
    }

    pub fn folder_profile_map(&self) -> PanomResult<HashMap<String, Option<String>>> {
        self.with_inner(|guard| {
            let mut stmt = guard
                .conn
                .prepare("SELECT id, profile_id FROM folders WHERE deleted_at IS NULL")?;
            let rows = stmt.query_map([], |row| Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?)))?;
            let mut out = HashMap::new();
            for item in rows {
                let (id, pid) = item?;
                out.insert(id, pid);
            }
            Ok(out)
        })
    }

    pub fn list_app_rules(&self) -> PanomResult<Vec<AppRule>> {
        self.with_inner(|guard| {
            let ui_prefs: std::collections::HashMap<String, (bool, Option<String>)> =
                get_setting(&guard.conn, "app_rule_ui_prefs_v1")
                    .ok()
                    .flatten()
                    .and_then(|b| serde_json::from_slice(&b).ok())
                    .unwrap_or_default();
            let mut stmt = guard.conn.prepare(
                "SELECT process_name, CASE WHEN rule_kind = 'block' THEN 1 ELSE 0 END, paste_method, profile_id, note, updated_at
                 FROM app_rules
                 ORDER BY process_name ASC",
            )?;
            let rows = stmt.query_map([], |row| {
                let method_raw: String = row.get(2)?;
                let proc_name: String = row.get(0)?;
                let (force_plain, p_size) =
                    ui_prefs.get(&proc_name).cloned().unwrap_or((false, None));
                Ok(AppRule {
                    process_name: proc_name,
                    block_trigger: row.get::<_, i64>(1)? != 0,
                    paste_method: PasteRuleMethod::parse(&method_raw),
                    auto_profile_id: row.get(3)?,
                    force_plain_paste: force_plain,
                    popup_size: p_size,
                    note: row.get(4)?,
                    updated_at: row.get(5)?,
                })
            })?;
            let mut out = Vec::new();
            for row in rows {
                out.push(row?);
            }
            Ok(out)
        })
    }

    pub fn upsert_app_rule(&self, rule: &AppRule) -> PanomResult<AppRule> {
        let proc_name = normalize_process_name(&rule.process_name);
        if proc_name.is_empty() {
            return Err(PanomError::Database(
                "Uygulama adı (ör. WindowsTerminal.exe) boş olamaz".to_owned(),
            ));
        }
        let auto_profile = rule
            .auto_profile_id
            .as_deref()
            .map(normalize_profile_id)
            .filter(|p| p != "all");
        let now = now_ms();
        let clean_popup_size = rule
            .popup_size
            .as_deref()
            .filter(|s| matches!(*s, "sm" | "md" | "lg"))
            .map(ToOwned::to_owned);
        let saved = AppRule {
            process_name: proc_name,
            block_trigger: rule.block_trigger,
            paste_method: rule.paste_method,
            auto_profile_id: auto_profile,
            force_plain_paste: rule.force_plain_paste,
            popup_size: clean_popup_size,
            note: rule.note.trim().chars().take(120).collect(),
            updated_at: now,
        };
        self.with_inner(|guard| {
            let mut ui_prefs: std::collections::HashMap<String, (bool, Option<String>)> =
                get_setting(&guard.conn, "app_rule_ui_prefs_v1")
                    .ok()
                    .flatten()
                    .and_then(|b| serde_json::from_slice(&b).ok())
                    .unwrap_or_default();
            if saved.force_plain_paste || saved.popup_size.is_some() {
                ui_prefs.insert(
                    saved.process_name.clone(),
                    (saved.force_plain_paste, saved.popup_size.clone()),
                );
            } else {
                ui_prefs.remove(&saved.process_name);
            }
            if let Ok(raw) = serde_json::to_vec(&ui_prefs) {
                let _ = put_setting(&guard.conn, "app_rule_ui_prefs_v1", &raw);
            }
            let rule_kind = if saved.block_trigger { "block" } else { "allow" };
            guard.conn.execute(
                "INSERT INTO app_rules (id, process_name, rule_kind, paste_method, profile_id, note, updated_at)
                 VALUES (?1, ?1, ?2, ?3, ?4, ?5, ?6)
                 ON CONFLICT(process_name) DO UPDATE SET
                   rule_kind = excluded.rule_kind,
                   paste_method = excluded.paste_method,
                   profile_id = excluded.profile_id,
                   note = excluded.note,
                   updated_at = excluded.updated_at",
                params![
                    saved.process_name,
                    rule_kind,
                    saved.paste_method.as_str(),
                    saved.auto_profile_id,
                    saved.note,
                    saved.updated_at,
                ],
            )?;
            Ok(saved)
        })
    }

    pub fn delete_app_rule(&self, process_name: &str) -> PanomResult<bool> {
        let clean = normalize_process_name(process_name);
        self.with_inner(|guard| {
            let deleted = guard.conn.execute(
                "DELETE FROM app_rules WHERE process_name = ?1",
                params![clean],
            )?;
            Ok(deleted > 0)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::paths::AppPaths;
    use crate::storage::StorageEngine;
    use std::path::PathBuf;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "panom_faz14_profiles_{name}_{}_{}",
            std::process::id(),
            now_ms()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    #[allow(clippy::too_many_lines)]
    #[test]
    fn migration_v8_seeds_profiles_and_persists_app_rules_and_appearance() {
        let dir = temp_dir("v8");
        let paths = AppPaths::from_root(dir.clone(), false).expect("paths");
        let engine = StorageEngine::open(&paths).expect("open");

        let profiles = engine.list_work_profiles().expect("profiles");
        assert!(profiles.iter().any(|p| p.id == "all" && p.is_builtin));
        assert!(profiles.iter().any(|p| p.id == "work" && p.is_builtin));
        assert!(profiles.iter().any(|p| p.id == "personal" && p.is_builtin));

        let custom = engine
            .upsert_work_profile(
                "dev",
                "Geliştirme",
                "code",
                &[r"C:\Tools\Code.exe".to_owned()],
            )
            .expect("custom");
        assert_eq!(custom.auto_apps, vec!["code.exe".to_owned()]);
        assert!(engine.delete_work_profile("work").is_err());
        assert!(engine.delete_work_profile("dev").expect("del dev"));

        let rule = engine
            .upsert_app_rule(&AppRule {
                process_name: "C:\\Windows\\System32\\WindowsTerminal.exe".to_owned(),
                block_trigger: false,
                paste_method: PasteRuleMethod::CtrlShiftV,
                auto_profile_id: Some("work".to_owned()),
                force_plain_paste: true,
                popup_size: Some("lg".to_owned()),
                note: "Terminal".to_owned(),
                updated_at: 0,
            })
            .expect("upsert rule");
        assert_eq!(rule.process_name, "windowsterminal.exe");
        assert_eq!(rule.paste_method, PasteRuleMethod::CtrlShiftV);

        let cache = SystemRuntimeCache::new();
        cache.replace_rules(engine.list_app_rules().expect("list rules"));
        assert_eq!(
            cache.paste_method_for_process(Some("WindowsTerminal.exe")),
            PasteRuleMethod::CtrlShiftV
        );
        cache.record_recent_app(Some("mspaint.exe"));
        assert_eq!(cache.recent_apps()[0].process_name, "mspaint.exe");

        let app_cfg = engine
            .save_appearance_settings(SystemAppearanceConfig {
                theme: ThemeMode::Dark,
                backdrop: BackdropKind::Acrylic,
                opacity: 0.40,
                autostart_minimized: true,
                tray_double_click: TrayDoubleClickAction::Manager,
                auto_profile_switch: true,
                ..SystemAppearanceConfig::default()
            })
            .expect("save appearance");
        assert!((app_cfg.opacity - 0.65).abs() < 0.001);
        assert!(engine.get_appearance_settings().expect("read").autostart_minimized);

        assert!(matches_active_profile(None, "work"));
        assert!(matches_active_profile(Some("work"), "work"));
        assert!(!matches_active_profile(Some("personal"), "work"));
        assert!(matches_active_profile(Some("personal"), "all"));

        // Verify auto_profile_for_process checks both app_rules and WorkProfile.auto_apps
        cache.replace_profiles(&[WorkProfile {
            id: "dev".to_owned(),
            name: "Dev".to_owned(),
            icon: "code".to_owned(),
            is_builtin: false,
            auto_apps: vec!["figma.exe".to_owned()],
            updated_at: 0,
        }]);
        assert_eq!(
            cache.auto_profile_for_process(Some("WindowsTerminal.exe")).as_deref(),
            Some("work")
        );
        assert_eq!(
            cache.auto_profile_for_process(Some("FIGMA.EXE")).as_deref(),
            Some("dev")
        );

        // Verify notes.profile_id & folders.profile_id roundtrip via Migration v8
        let fid = engine.create_folder("İş Klasörü", false).expect("folder");
        engine
            .set_item_profile_id("folder", &fid, Some("work"))
            .expect("tag folder");
        let folders = engine.list_folders().expect("list folders");
        assert_eq!(
            folders.iter().find(|f| f.id == fid).and_then(|f| f.profile_id.as_deref()),
            Some("work")
        );

        let nid = engine
            .upsert_note(&crate::storage::notes::UpsertNoteInput {
                id: None,
                folder_id: Some(fid),
                title: "İş Notu".to_owned(),
                category: "general".to_owned(),
                is_locked: false,
                target_domains: vec![],
                tags: vec![],
            })
            .expect("note");
        engine
            .set_item_profile_id("note", &nid, Some("work"))
            .expect("tag note");
        let notes = engine
            .list_notes(None, None, false)
            .expect("list notes");
        assert_eq!(
            notes.iter().find(|n| n.id == nid).and_then(|n| n.profile_id.as_deref()),
            Some("work")
        );

        engine.shutdown();
        let _ = std::fs::remove_dir_all(&dir);
    }
}
