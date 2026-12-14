pub mod preprocess;
pub mod snip_overlay;
pub mod winrt_ocr;

use std::collections::VecDeque;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager};

use self::preprocess::prepare_bgra_for_ocr;
use self::snip_overlay::{
    SnipAbortReason, SnipModifierMode, capture_snip_region_interactive,
};
use self::winrt_ocr::{OcrLanguageInfo, OcrLineBox, OcrProvider, OcrWordBox, WinRtOcrProvider};
use crate::clipboard_monitor::classifier::{
    classify_text, is_color_hex, is_valid_email, is_valid_iban, is_valid_phone, is_valid_url,
    is_valid_vkn,
};
use crate::clipboard_monitor::{ClipboardMonitorEngine, SecretGuardPolicy};
use crate::clipboard_monitor::wic_codec::{decode_png_to_bgra, encode_bgra_to_png, png_to_dib_bytes};
use crate::detection::DetectionDecision;
use crate::error::{PanomError, PanomResult};
use crate::paste::clipboard_ops::{write_clipboard_image_png, write_clipboard_text};
use crate::paste::{PasteCommandInput, PasteEngine};
use crate::storage::{SaveMediaClipInput, StorageEngine};
use crate::windows_mgr;

const OCR_CONFIG_FILENAME: &str = "ocr_config.json";
const MAX_OCR_QUEUE: usize = 16;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OcrEntityChip {
    pub kind: String,
    pub value: String,
    pub label: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StoredOcrPayload {
    pub text: String,
    pub table_text: String,
    pub single_line_text: String,
    pub preview: Option<String>,
    pub language_tag: String,
    pub is_secret: bool,
    pub secret_kind: Option<String>,
    pub entities: Vec<OcrEntityChip>,
    pub encrypted_empty: bool,
    #[serde(default)]
    pub fallback_warning: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum OcrDefaultMode {
    #[default]
    Paragraph,
    TableTsv,
    SingleLine,
}

fn default_true() -> bool {
    true
}

fn default_preferred_lang() -> String {
    "tr-TR".to_owned()
}

#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OcrConfig {
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default = "default_preferred_lang")]
    pub preferred_language: String,
    #[serde(default = "default_true")]
    pub auto_invert_dark: bool,
    #[serde(default = "default_true")]
    pub upscale_small_regions: bool,
    #[serde(default)]
    pub default_mode: OcrDefaultMode,
    #[serde(default = "default_true")]
    pub snip_auto_paste: bool,
    #[serde(default = "default_true")]
    pub auto_ocr_background: bool,
}

impl Default for OcrConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            preferred_language: default_preferred_lang(),
            auto_invert_dark: true,
            upscale_small_regions: true,
            default_mode: OcrDefaultMode::Paragraph,
            snip_auto_paste: true,
            auto_ocr_background: true,
        }
    }
}

impl OcrConfig {
    #[must_use]
    pub fn validated(self) -> Self {
        let lang = self.preferred_language.trim();
        let clean_lang = if lang.is_empty() {
            default_preferred_lang()
        } else {
            lang.chars().take(24).collect()
        };
        Self {
            enabled: self.enabled,
            preferred_language: clean_lang,
            auto_invert_dark: self.auto_invert_dark,
            upscale_small_regions: self.upscale_small_regions,
            default_mode: self.default_mode,
            snip_auto_paste: self.snip_auto_paste,
            auto_ocr_background: self.auto_ocr_background,
        }
    }

    #[must_use]
    pub fn load_from_dir(data_dir: &Path) -> Self {
        let path = data_dir.join(OCR_CONFIG_FILENAME);
        let Ok(raw) = fs::read_to_string(&path) else {
            return Self::default();
        };
        match serde_json::from_str::<Self>(&raw) {
            Ok(parsed) => parsed.validated(),
            Err(err) => {
                tracing::warn!(error = %err, "Corrupt ocr_config.json; falling back to defaults");
                Self::default()
            }
        }
    }

    pub fn save_to_dir(&self, data_dir: &Path) -> PanomResult<()> {
        fs::create_dir_all(data_dir)?;
        let target = data_dir.join(OCR_CONFIG_FILENAME);
        let tmp = data_dir.join(format!("{OCR_CONFIG_FILENAME}.tmp"));
        let json = serde_json::to_string_pretty(self)
            .map_err(|e| PanomError::Config(format!("OcrConfig JSON hatası: {e}")))?;
        fs::write(&tmp, json)?;
        if fs::rename(&tmp, &target).is_err() {
            if target.exists() {
                let _ = fs::remove_file(&target);
            }
            fs::rename(&tmp, &target)?;
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OcrTelemetrySnapshot {
    pub active: bool,
    pub queue_depth: usize,
    pub processed_count: u64,
    pub empty_count: u64,
    pub failed_count: u64,
    pub secret_redacted_count: u64,
    pub snip_count: u64,
    pub last_ocr_ms: u64,
    pub last_language: Option<String>,
    pub last_error: Option<String>,
    pub available_languages: Vec<OcrLanguageInfo>,
    pub config: OcrConfig,
}

#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OcrSnipOutcome {
    pub captured: bool,
    pub cancelled: bool,
    pub text_chars: usize,
    pub is_secret: bool,
    pub preview: Option<String>,
    pub saved_clip_id: Option<String>,
    pub pasted: bool,
    pub entities: Vec<OcrEntityChip>,
    pub message: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OcrCompletedEvent {
    pub clip_id: String,
    pub has_text: bool,
    pub is_secret: bool,
    pub preview: Option<String>,
    pub entity_count: usize,
}

#[derive(Clone)]
struct OcrQueueEntry {
    clip_id: String,
    idle_backfill: bool,
}

#[derive(Default)]
struct OcrQueueState {
    shutdown: bool,
    queue: VecDeque<OcrQueueEntry>,
}

struct OcrStats {
    active: AtomicBool,
    processed_count: AtomicU64,
    empty_count: AtomicU64,
    failed_count: AtomicU64,
    secret_redacted_count: AtomicU64,
    snip_count: AtomicU64,
    last_ocr_ms: AtomicU64,
    last_language: Mutex<Option<String>>,
    last_error: Mutex<Option<String>>,
}

impl Default for OcrStats {
    fn default() -> Self {
        Self {
            active: AtomicBool::new(false),
            processed_count: AtomicU64::new(0),
            empty_count: AtomicU64::new(0),
            failed_count: AtomicU64::new(0),
            secret_redacted_count: AtomicU64::new(0),
            snip_count: AtomicU64::new(0),
            last_ocr_ms: AtomicU64::new(0),
            last_language: Mutex::new(None),
            last_error: Mutex::new(None),
        }
    }
}

/// Reconstructs paragraph (`text`), Excel-friendly `\t` table (`table_text`), and `single_line_text`
/// from `OcrLineBox` / `OcrWordBox` geometry.
#[must_use]
pub fn reconstruct_layout(lines: &[OcrLineBox]) -> (String, String, String) {
    if lines.is_empty() {
        return (String::new(), String::new(), String::new());
    }

    let mut paragraph_lines = Vec::with_capacity(lines.len());
    let mut all_words: Vec<&OcrWordBox> = Vec::new();
    for line in lines {
        let clean = if line.text.trim().is_empty() && !line.words.is_empty() {
            line.words
                .iter()
                .map(|w| w.text.as_str())
                .collect::<Vec<_>>()
                .join(" ")
        } else {
            line.text.split_whitespace().collect::<Vec<_>>().join(" ")
        };
        if !clean.is_empty() {
            paragraph_lines.push(clean);
        }
        for w in &line.words {
            if !w.text.trim().is_empty() {
                all_words.push(w);
            }
        }
    }

    let paragraph = paragraph_lines.join("\n");
    let single_line = paragraph_lines.join(" ");

    if all_words.is_empty() {
        return (paragraph.clone(), paragraph, single_line);
    }

    // Group words into visual horizontal rows using Y-center overlap
    all_words.sort_by(|a, b| {
        let ca = a.y + a.height * 0.5;
        let cb = b.y + b.height * 0.5;
        ca.total_cmp(&cb).then_with(|| a.x.total_cmp(&b.x))
    });

    let mut rows: Vec<(f32, f32, Vec<&OcrWordBox>)> = Vec::new();
    for word in all_words {
        let cy = word.y + word.height * 0.5;
        let h = word.height.max(8.0);
        if let Some((row_y, row_h, list)) = rows.last_mut() {
            let tol = (*row_h).max(h) * 0.55;
            if (cy - *row_y).abs() <= tol {
                list.push(word);
                continue;
            }
        }
        rows.push((cy, h, vec![word]));
    }

    let mut tsv_lines = Vec::with_capacity(rows.len());
    for (_, _, mut row_words) in rows {
        row_words.sort_by(|a, b| a.x.total_cmp(&b.x));
        let mut row_out = String::new();
        let mut prev_right = 0.0_f32;
        let mut prev_h = 12.0_f32;
        for (i, w) in row_words.iter().enumerate() {
            if i > 0 {
                let gap = w.x - prev_right;
                let threshold = prev_h.max(w.height).max(8.0) * 1.15;
                if gap > threshold {
                    row_out.push('\t');
                } else {
                    row_out.push(' ');
                }
            }
            row_out.push_str(w.text.trim());
            prev_right = w.x + w.width;
            prev_h = w.height;
        }
        if !row_out.trim().is_empty() {
            tsv_lines.push(row_out);
        }
    }

    let table_text = if tsv_lines.is_empty() {
        paragraph.clone()
    } else {
        tsv_lines.join("\n")
    };
    (paragraph, table_text, single_line)
}

/// Extracts up to 6 unique structured entity chips (`iban`, `url`, `email`, `vkn`, `color_hex`, `phone`)
/// from safe (non-secret) OCR output.
#[must_use]
pub fn extract_ocr_entities(text: &str) -> Vec<OcrEntityChip> {
    let mut out = Vec::new();
    let mut seen: Vec<String> = Vec::new();

    let mut push_unique = |kind: &str, value: String, label: &str| {
        if out.len() >= 6 {
            return;
        }
        let norm = value.trim().to_ascii_lowercase();
        if norm.is_empty() || seen.contains(&norm) {
            return;
        }
        seen.push(norm);
        out.push(OcrEntityChip {
            kind: kind.to_owned(),
            value,
            label: label.to_owned(),
        });
    };

    // 1. Scan anywhere in line for tagged VKN and any valid IBAN occurrences (not stopping at first "TR")
    for line in text.lines() {
        let trimmed_line = line.trim();
        let lower_line = trimmed_line.to_ascii_lowercase();
        for marker in ["vergi kimlik", "vergi no", "vkn"] {
            if let Some(m_pos) = lower_line.find(marker) {
                let tail = &trimmed_line[m_pos + marker.len()..];
                if let Some(digits) = tail
                    .split(|c: char| !c.is_ascii_digit())
                    .find(|d| d.len() == 10 && is_valid_vkn(d))
                {
                    push_unique("vkn", digits.to_owned(), "VKN");
                    break;
                }
            }
        }
        let upper_line = trimmed_line.to_ascii_uppercase();
        for (pos, _) in upper_line.match_indices("TR") {
            let rest = &trimmed_line[pos..];
            let cand: String = rest
                .chars()
                .take(40)
                .take_while(|c| c.is_ascii_alphanumeric() || *c == ' ')
                .collect();
            let compact: String = cand.chars().filter(|c| !c.is_whitespace()).collect();
            if compact.len() >= 26 {
                let tr_26 = compact[..26].to_owned();
                if is_valid_iban(&tr_26) {
                    push_unique("iban", tr_26, "IBAN");
                }
            }
        }
    }

    // 2. Scan whitespace tokens
    for raw_tok in text.split_whitespace() {
        let tok = raw_tok.trim_matches(|c: char| matches!(c, ',' | ';' | '"' | '\'' | '(' | ')' | '[' | ']' | '<' | '>'));
        if tok.is_empty() {
            continue;
        }
        if is_valid_iban(tok) {
            push_unique("iban", tok.to_ascii_uppercase(), "IBAN");
        } else if is_valid_url(tok) {
            push_unique("url", tok.to_owned(), "Link");
        } else if is_valid_email(tok) {
            push_unique("email", tok.to_owned(), "E-posta");
        } else if is_color_hex(tok) {
            push_unique("color_hex", tok.to_owned(), "Renk");
        } else if is_valid_phone(tok) {
            push_unique("phone", tok.to_owned(), "Telefon");
        }
    }

    out
}

fn build_ocr_preview(text: &str, masked: Option<&str>, is_secret: bool) -> Option<String> {
    if is_secret {
        return Some(
            masked
                .unwrap_or("•••••• (Gizli OCR)")
                .to_owned(),
        );
    }
    let single = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if single.is_empty() {
        return None;
    }
    let mut short: String = single.chars().take(120).collect();
    if single.chars().count() > 120 {
        short.push('…');
    }
    Some(short)
}

/// Executes full preprocessing + OCR recognition + layout reconstruction + Secret Guard + Entity Chips.
pub fn recognize_bgra_with_provider(
    provider: &dyn OcrProvider,
    bgra: &[u8],
    width: u32,
    height: u32,
    cfg: &OcrConfig,
) -> PanomResult<StoredOcrPayload> {
    let max_dim = provider.max_image_dimension();
    let prep = prepare_bgra_for_ocr(
        bgra,
        width,
        height,
        max_dim,
        cfg.auto_invert_dark,
        cfg.upscale_small_regions,
    )?;
    let raw = provider.recognize_bgra(
        &prep.bgra,
        prep.width,
        prep.height,
        Some(&cfg.preferred_language),
    )?;
    let (text, table_text, single_line_text) = reconstruct_layout(&raw.lines);
    let fallback_warning = raw.fallback_warning;
    if text.trim().is_empty() {
        return Ok(StoredOcrPayload {
            language_tag: raw.language_tag,
            encrypted_empty: true,
            fallback_warning,
            ..Default::default()
        });
    }

    let cls = classify_text(&text);
    let entities = if cls.is_secret {
        Vec::new()
    } else {
        extract_ocr_entities(&text)
    };
    let preview = build_ocr_preview(&text, cls.masked_preview.as_deref(), cls.is_secret);

    Ok(StoredOcrPayload {
        text,
        table_text,
        single_line_text,
        preview,
        language_tag: raw.language_tag,
        is_secret: cls.is_secret,
        secret_kind: cls.secret_kind.map(str::to_owned),
        entities,
        encrypted_empty: false,
        fallback_warning,
    })
}

pub fn recognize_png_with_provider(
    provider: &dyn OcrProvider,
    png_bytes: &[u8],
    cfg: &OcrConfig,
) -> PanomResult<StoredOcrPayload> {
    let (bgra, w, h) = decode_png_to_bgra(png_bytes)?;
    recognize_bgra_with_provider(provider, &bgra, w, h, cfg)
}

fn emit_ocr_completed(app: Option<&AppHandle>, clip_id: &str, payload: &StoredOcrPayload) {
    let Some(handle) = app else {
        return;
    };
    let popup_open = handle
        .get_webview_window(windows_mgr::LABEL_POPUP)
        .is_some_and(|w| w.is_visible().unwrap_or(false));
    let studio_open = handle
        .get_webview_window(windows_mgr::LABEL_MANAGER)
        .is_some();
    if popup_open || studio_open {
        let ev = OcrCompletedEvent {
            clip_id: clip_id.to_owned(),
            has_text: !payload.encrypted_empty && !payload.text.trim().is_empty(),
            is_secret: payload.is_secret,
            preview: payload.preview.clone(),
            entity_count: payload.entities.len(),
        };
        let _ = handle.emit("panom://ocr-completed", &ev);
    }
}

#[cfg(target_os = "windows")]
fn is_on_battery() -> bool {
    use windows_sys::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};

    let mut status = SYSTEM_POWER_STATUS::default();
    #[allow(unsafe_code)]
    let ok = unsafe { GetSystemPowerStatus(&raw mut status) };
    ok != 0 && status.ACLineStatus == 0
}

#[cfg(not(target_os = "windows"))]
fn is_on_battery() -> bool {
    false
}

#[cfg(target_os = "windows")]
fn set_worker_idle_priority() {
    use windows_sys::Win32::System::Threading::{
        GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_IDLE,
    };

    #[allow(unsafe_code)]
    unsafe {
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_IDLE);
    }
}

#[cfg(not(target_os = "windows"))]
fn set_worker_idle_priority() {}

#[cfg(target_os = "windows")]
fn apply_battery_aware_worker_priority() {
    use windows_sys::Win32::System::Threading::{
        GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL, THREAD_PRIORITY_IDLE,
    };

    let prio = if is_on_battery() {
        THREAD_PRIORITY_IDLE
    } else {
        THREAD_PRIORITY_BELOW_NORMAL
    };
    #[allow(unsafe_code)]
    unsafe {
        let _ = SetThreadPriority(GetCurrentThread(), prio);
    }
}

#[cfg(not(target_os = "windows"))]
fn apply_battery_aware_worker_priority() {}

#[cfg(target_os = "windows")]
fn should_run_idle_ocr_backfill() -> bool {
    use windows_sys::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
    use windows_sys::Win32::System::SystemInformation::GetTickCount;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};

    let mut power = SYSTEM_POWER_STATUS::default();
    #[allow(unsafe_code)]
    if unsafe { GetSystemPowerStatus(&raw mut power) } != 0 && power.ACLineStatus == 0 {
        return false;
    }

    let mut lii = LASTINPUTINFO {
        cbSize: u32::try_from(std::mem::size_of::<LASTINPUTINFO>()).unwrap_or(8),
        dwTime: 0,
    };
    #[allow(unsafe_code)]
    if unsafe { GetLastInputInfo(&raw mut lii) } == 0 {
        return false;
    }
    #[allow(unsafe_code)]
    let idle_ms = unsafe { GetTickCount() }.wrapping_sub(lii.dwTime);
    idle_ms >= 15_000
}

#[cfg(not(target_os = "windows"))]
fn should_run_idle_ocr_backfill() -> bool {
    false
}

pub struct OcrEngineManager {
    data_dir: PathBuf,
    config: Arc<Mutex<OcrConfig>>,
    queue_state: Arc<(Mutex<OcrQueueState>, Condvar)>,
    stats: Arc<OcrStats>,
    storage: Arc<StorageEngine>,
    app_handle: Option<AppHandle>,
    worker_join: Mutex<Option<thread::JoinHandle<()>>>,
}

fn run_ocr_worker_loop(
    q_ref: &(Mutex<OcrQueueState>, Condvar),
    cfg_ref: &Mutex<OcrConfig>,
    stats_ref: &OcrStats,
    storage_ref: &StorageEngine,
    app_ref: Option<&AppHandle>,
) {
    // Lazy WinRT provider: OcrEngine is only created when an actual image arrives.
    let provider = WinRtOcrProvider;
    let (lock, cvar) = q_ref;
    let mut failed_backfill_ids = std::collections::HashSet::<String>::new();
    loop {
        let next_item = {
            let mut guard = lock
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            while guard.queue.is_empty() && !guard.shutdown {
                let (next_g, wait_res) = cvar
                    .wait_timeout(guard, Duration::from_secs(20))
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                guard = next_g;
                if wait_res.timed_out() && guard.queue.is_empty() && !guard.shutdown {
                    drop(guard);
                    let cur_cfg = cfg_ref.lock().map(|g| g.clone()).unwrap_or_default();
                    if cur_cfg.enabled
                        && cur_cfg.auto_ocr_background
                        && should_run_idle_ocr_backfill()
                        && let Ok(pending) = storage_ref.list_pending_ocr_image_ids(8)
                        && !pending.is_empty()
                    {
                        guard = lock
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner);
                        for cid in pending {
                            if !failed_backfill_ids.contains(&cid)
                                && !guard.queue.iter().any(|q| q.clip_id == cid)
                                && guard.queue.len() < MAX_OCR_QUEUE
                            {
                                guard.queue.push_back(OcrQueueEntry {
                                    clip_id: cid,
                                    idle_backfill: true,
                                });
                            }
                        }
                        continue;
                    }
                    guard = lock
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                }
            }
            if guard.shutdown {
                break;
            }
            guard.queue.pop_front()
        };

        if let Some(item) = next_item {
            if item.idle_backfill {
                set_worker_idle_priority();
            } else {
                apply_battery_aware_worker_priority();
            }
            let cur_cfg = cfg_ref.lock().map(|g| g.clone()).unwrap_or_default();
            if cur_cfg.enabled {
                let res = run_clip_ocr_job(
                    &provider,
                    &item.clip_id,
                    &cur_cfg,
                    stats_ref,
                    storage_ref,
                    app_ref,
                );
                if res.is_err() && item.idle_backfill {
                    if failed_backfill_ids.len() >= 128 {
                        failed_backfill_ids.clear();
                    }
                    failed_backfill_ids.insert(item.clip_id);
                }
            }
        }
    }
}

impl OcrEngineManager {
    pub fn start(
        cfg: OcrConfig,
        data_dir: PathBuf,
        storage: Arc<StorageEngine>,
        app_handle: Option<AppHandle>,
    ) -> Self {
        let clean = cfg.validated();
        let initial_pending: Vec<OcrQueueEntry> =
            if clean.enabled && clean.auto_ocr_background && !is_on_battery() {
                storage
                    .list_pending_ocr_image_ids(MAX_OCR_QUEUE)
                    .unwrap_or_default()
                    .into_iter()
                    .map(|clip_id| OcrQueueEntry {
                        clip_id,
                        idle_backfill: true,
                    })
                    .collect()
            } else {
                Vec::new()
            };
        let config = Arc::new(Mutex::new(clean));
        let queue_state = Arc::new((
            Mutex::new(OcrQueueState {
                shutdown: false,
                queue: VecDeque::from(initial_pending),
            }),
            Condvar::new(),
        ));
        let stats = Arc::new(OcrStats::default());
        stats.active.store(true, Ordering::Release);

        let q_ref = Arc::clone(&queue_state);
        let cfg_ref = Arc::clone(&config);
        let stats_ref = Arc::clone(&stats);
        let storage_ref = Arc::clone(&storage);
        let app_ref = app_handle.clone();

        let worker_join = thread::Builder::new()
            .name("panom-ocr-worker".to_owned())
            .spawn(move || {
                run_ocr_worker_loop(&q_ref, &cfg_ref, &stats_ref, &storage_ref, app_ref.as_ref());
            })
            .ok();

        Self {
            data_dir,
            config,
            queue_state,
            stats,
            storage,
            app_handle,
            worker_join: Mutex::new(worker_join),
        }
    }

    pub fn enqueue_clip(&self, clip_id: String) -> bool {
        let enabled = self.config.lock().map_or(true, |g| g.enabled);
        if !enabled {
            return false;
        }
        let (lock, cvar) = &*self.queue_state;
        if let Ok(mut guard) = lock.lock() {
            if guard.shutdown || guard.queue.iter().any(|q| q.clip_id == clip_id) {
                return false;
            }
            while guard.queue.len() >= MAX_OCR_QUEUE {
                let _ = guard.queue.pop_front();
            }
            guard.queue.push_back(OcrQueueEntry {
                clip_id,
                idle_backfill: false,
            });
            cvar.notify_one();
            return true;
        }
        false
    }

    pub fn process_clip_now(&self, clip_id: &str) -> PanomResult<StoredOcrPayload> {
        let cur_cfg = self.config.lock().map(|g| g.clone()).unwrap_or_default();
        let provider = WinRtOcrProvider;
        run_clip_ocr_job(
            &provider,
            clip_id,
            &cur_cfg,
            &self.stats,
            &self.storage,
            self.app_handle.as_ref(),
        )
    }

    #[allow(clippy::too_many_lines)]
    pub fn run_interactive_snip(
        &self,
        paste_engine: Option<&PasteEngine>,
        target_decision: Option<&DetectionDecision>,
        clipboard_monitor: Option<&ClipboardMonitorEngine>,
    ) -> PanomResult<OcrSnipOutcome> {
        // Minimize or hide main overlay race: run freeze-frame capture synchronously on caller blocking thread.
        let snip = match capture_snip_region_interactive() {
            Ok(s) => s,
            Err(SnipAbortReason::Cancelled) => {
                return Ok(OcrSnipOutcome {
                    captured: false,
                    cancelled: true,
                    text_chars: 0,
                    is_secret: false,
                    preview: None,
                    saved_clip_id: None,
                    pasted: false,
                    entities: Vec::new(),
                    message: "Ekran OCR Snip iptal edildi.".to_owned(),
                });
            }
            Err(SnipAbortReason::AlreadyActive) => {
                return Ok(OcrSnipOutcome {
                    captured: false,
                    cancelled: false,
                    text_chars: 0,
                    is_secret: false,
                    preview: None,
                    saved_clip_id: None,
                    pasted: false,
                    entities: Vec::new(),
                    message: "Ekran OCR Snip seçimi zaten açık.".to_owned(),
                });
            }
            Err(SnipAbortReason::Unavailable) => {
                return Err(PanomError::Window(
                    "Ekran yakalama yüzeyi başlatılamadı".to_owned(),
                ));
            }
        };

        let cfg = self.config.lock().map(|g| g.clone()).unwrap_or_default();
        let provider = WinRtOcrProvider;
        let t0 = Instant::now();
        let payload =
            recognize_bgra_with_provider(&provider, &snip.bgra, snip.width, snip.height, &cfg)?;
        let elapsed_ms = u64::try_from(t0.elapsed().as_millis()).unwrap_or(0);
        self.stats.last_ocr_ms.store(elapsed_ms, Ordering::Relaxed);
        self.stats.snip_count.fetch_add(1, Ordering::Relaxed);
        if payload.is_secret {
            self.stats
                .secret_redacted_count
                .fetch_add(1, Ordering::Relaxed);
        }
        if payload.encrypted_empty {
            self.stats.empty_count.fetch_add(1, Ordering::Relaxed);
        } else {
            self.stats.processed_count.fetch_add(1, Ordering::Relaxed);
        }
        if let Ok(mut guard) = self.stats.last_language.lock() {
            *guard = Some(payload.language_tag.clone());
        }
        if let Ok(mut guard) = self.stats.last_error.lock() {
            guard.clone_from(&payload.fallback_warning);
        }

        let (guard_policy, wipe_secs) = clipboard_monitor.map_or(
            (SecretGuardPolicy::MaskedAutoWipe, 30),
            |m| {
                let mon_cfg = m.telemetry().config;
                (mon_cfg.secret_guard_policy, mon_cfg.secret_wipe_secs)
            },
        );
        let wipe_secs_opt = Some(wipe_secs.max(5));

        let effective_mode = match snip.modifier {
            SnipModifierMode::TableTsv => OcrDefaultMode::TableTsv,
            SnipModifierMode::NormalText | SnipModifierMode::SaveImageAndOcr => cfg.default_mode,
        };
        let chosen_text = match effective_mode {
            OcrDefaultMode::Paragraph => payload.text.clone(),
            OcrDefaultMode::TableTsv => payload.table_text.clone(),
            OcrDefaultMode::SingleLine => payload.single_line_text.clone(),
        };

        // Optional Ctrl+Drag: save/copy image clip (even if OCR found no text), scheduling wipe if secret.
        let mut saved_clip_id = None;
        if snip.modifier == SnipModifierMode::SaveImageAndOcr
            && let Ok(raw_png) = encode_bgra_to_png(&snip.bgra, snip.width, snip.height)
            && let Ok(proc_img) = crate::clipboard_monitor::wic_codec::process_clipboard_image(
                Some(&raw_png),
                None,
                25 * 1024 * 1024,
            )
        {
            let dib = png_to_dib_bytes(&proc_img.png_bytes).ok();
            if let Ok(img_seq) =
                write_clipboard_image_png(&proc_img.png_bytes, dib.as_deref(), payload.is_secret)
                && payload.is_secret
                && let Some(mon) = clipboard_monitor
            {
                mon.schedule_secret_wipe(img_seq);
            }
            let allow_save =
                !payload.is_secret || guard_policy != SecretGuardPolicy::ZeroTraceWipeOnly;
            if allow_save {
                let media = SaveMediaClipInput {
                    content_type: "image".to_owned(),
                    payload_bytes: proc_img.png_bytes,
                    dedup_bytes: proc_img.pixel_fingerprint.to_vec(),
                    thumb_bytes: Some(proc_img.thumb_png_bytes),
                    preview: format!("Snip Görsel · {}×{}", snip.width, snip.height),
                    search_text: format!("gorsel snip {}x{}", snip.width, snip.height),
                    image_width: Some(snip.width),
                    image_height: Some(snip.height),
                    source_app: Some("panom-snip".to_owned()),
                    source_title: Some("Alt+Shift+O Ekran Snip".to_owned()),
                    source_domain: None,
                    sensitivity: if payload.is_secret {
                        "masked".to_owned()
                    } else {
                        "normal".to_owned()
                    },
                    expires_in_secs: if payload.is_secret { wipe_secs_opt } else { None },
                    local_only: payload.is_secret,
                    is_pinned: false,
                };
                if let Ok((summary, _)) = self.storage.save_media_clipboard_item(&media) {
                    let _ = self.storage.save_clipboard_ocr_result(&summary.id, &payload);
                    emit_ocr_completed(self.app_handle.as_ref(), &summary.id, &payload);
                    saved_clip_id = Some(summary.id);
                }
            }
        }

        if chosen_text.trim().is_empty() {
            return Ok(OcrSnipOutcome {
                captured: true,
                cancelled: false,
                text_chars: 0,
                is_secret: false,
                preview: None,
                saved_clip_id,
                pasted: false,
                entities: Vec::new(),
                message: if snip.modifier == SnipModifierMode::SaveImageAndOcr {
                    "Ekran bölgesi görsel olarak panoya alındı (metin tespit edilmedi).".to_owned()
                } else {
                    "Seçilen ekran bölgesinde okunabilir metin bulunamadı.".to_owned()
                },
            });
        }

        // For non-image snip modes, copy recognized text cleanly with privacy flags + secret wipe
        if snip.modifier != SnipModifierMode::SaveImageAndOcr
            && let Ok(seq) = write_clipboard_text(&chosen_text, payload.is_secret)
            && payload.is_secret
            && let Some(mon) = clipboard_monitor
        {
            mon.schedule_secret_wipe(seq);
        }

        if saved_clip_id.is_none()
            && (!payload.is_secret || guard_policy != SecretGuardPolicy::ZeroTraceWipeOnly)
        {
            let cls = classify_text(&chosen_text);
            let input = crate::storage::SaveClipInput {
                content: chosen_text.clone(),
                content_type: if cls.is_secret {
                    "secret".to_owned()
                } else {
                    cls.content_type.to_owned()
                },
                sensitivity: if cls.is_secret {
                    "masked".to_owned()
                } else {
                    "normal".to_owned()
                },
                source_app: Some("panom-ocr-snip".to_owned()),
                source_title: Some("Alt+Shift+O Ekran OCR".to_owned()),
                source_domain: None,
                is_pinned: false,
                custom_preview: cls.masked_preview.clone(),
                expires_in_secs: if cls.is_secret { wipe_secs_opt } else { None },
                local_only: cls.is_secret,
            };
            if let Ok(summary) = self.storage.save_clipboard_item(&input) {
                saved_clip_id = Some(summary.id);
            }
        }

        let mut pasted = false;
        if snip.modifier != SnipModifierMode::SaveImageAndOcr
            && cfg.snip_auto_paste
            && target_decision.is_some_and(|d| d.accepted)
            && let Some(pe) = paste_engine
        {
            let req = PasteCommandInput {
                text: chosen_text.clone(),
                use_live_clipboard: false,
                session_item_id: None,
                storage_item_id: None,
                note_id: None,
                is_sensitive: payload.is_secret,
                suffix: None,
                plain_text_only: Some(true),
                secret_wipe_override_secs: None,
                template_inputs: None,
                ..Default::default()
            };
            if let Ok(out) = pe.execute_paste(&req, target_decision) {
                pasted = out.success;
            }
        }

        Ok(OcrSnipOutcome {
            captured: true,
            cancelled: false,
            text_chars: chosen_text.chars().count(),
            is_secret: payload.is_secret,
            preview: payload.preview.clone(),
            saved_clip_id,
            pasted,
            entities: payload.entities.clone(),
            message: if pasted {
                format!(
                    "Ekran OCR ({} kar · {} ms) yakalandı ve hedefe yapıştırıldı.",
                    chosen_text.chars().count(),
                    elapsed_ms
                )
            } else {
                format!(
                    "Ekran OCR ({} kar · {} ms) panoya ve geçmişe alındı.",
                    chosen_text.chars().count(),
                    elapsed_ms
                )
            },
        })
    }

    pub fn update_config(&self, next: OcrConfig) -> PanomResult<OcrTelemetrySnapshot> {
        let clean = next.validated();
        clean.save_to_dir(&self.data_dir)?;
        if let Ok(mut guard) = self.config.lock() {
            *guard = clean;
        }
        Ok(self.telemetry())
    }

    #[must_use]
    pub fn telemetry(&self) -> OcrTelemetrySnapshot {
        let cfg = self.config.lock().map(|g| g.clone()).unwrap_or_default();
        let queue_depth = self
            .queue_state
            .0
            .lock()
            .map_or(0, |g| g.queue.len());
        let langs = WinRtOcrProvider.available_languages();
        OcrTelemetrySnapshot {
            active: self.stats.active.load(Ordering::Acquire),
            queue_depth,
            processed_count: self.stats.processed_count.load(Ordering::Relaxed),
            empty_count: self.stats.empty_count.load(Ordering::Relaxed),
            failed_count: self.stats.failed_count.load(Ordering::Relaxed),
            secret_redacted_count: self.stats.secret_redacted_count.load(Ordering::Relaxed),
            snip_count: self.stats.snip_count.load(Ordering::Relaxed),
            last_ocr_ms: self.stats.last_ocr_ms.load(Ordering::Relaxed),
            last_language: self.stats.last_language.lock().ok().and_then(|g| g.clone()),
            last_error: self.stats.last_error.lock().ok().and_then(|g| g.clone()),
            available_languages: langs,
            config: cfg,
        }
    }

    pub fn stop(&self) {
        self.stats.active.store(false, Ordering::Release);
        let (lock, cvar) = &*self.queue_state;
        if let Ok(mut guard) = lock.lock() {
            guard.shutdown = true;
            guard.queue.clear();
            cvar.notify_all();
        }
        if let Ok(mut j_guard) = self.worker_join.lock()
            && let Some(j) = j_guard.take()
        {
            let _ = j.join();
        }
    }
}

impl Drop for OcrEngineManager {
    fn drop(&mut self) {
        self.stop();
    }
}

fn run_clip_ocr_job(
    provider: &dyn OcrProvider,
    clip_id: &str,
    cfg: &OcrConfig,
    stats: &OcrStats,
    storage: &StorageEngine,
    app: Option<&AppHandle>,
) -> PanomResult<StoredOcrPayload> {
    let t0 = Instant::now();
    let (ctype, _sens, _locked, raw_bytes) = match storage.get_clipboard_item_meta_and_bytes(clip_id) {
        Ok(v) => v,
        Err(err) => {
            stats.failed_count.fetch_add(1, Ordering::Relaxed);
            if let Ok(mut g) = stats.last_error.lock() {
                *g = Some(err.to_string());
            }
            return Err(err);
        }
    };
    if ctype != "image" {
        return Err(PanomError::Config(
            "OCR yalnızca görsel pano öğelerinde çalıştırılabilir".to_owned(),
        ));
    }

    let payload = match recognize_png_with_provider(provider, &raw_bytes, cfg) {
        Ok(p) => p,
        Err(err) => {
            stats.failed_count.fetch_add(1, Ordering::Relaxed);
            if let Ok(mut g) = stats.last_error.lock() {
                *g = Some(err.to_string());
            }
            tracing::warn!(clip_id, error = %err, "FAZ-06 WinRT OCR failed");
            return Err(err);
        }
    };

    let elapsed_ms = u64::try_from(t0.elapsed().as_millis()).unwrap_or(0);
    stats.last_ocr_ms.store(elapsed_ms, Ordering::Relaxed);
    if let Ok(mut g) = stats.last_language.lock() {
        *g = Some(payload.language_tag.clone());
    }
    if let Ok(mut g) = stats.last_error.lock() {
        g.clone_from(&payload.fallback_warning);
    }
    if payload.is_secret {
        stats.secret_redacted_count.fetch_add(1, Ordering::Relaxed);
    }
    if payload.encrypted_empty {
        stats.empty_count.fetch_add(1, Ordering::Relaxed);
    } else {
        stats.processed_count.fetch_add(1, Ordering::Relaxed);
    }

    if let Err(err) = storage.save_clipboard_ocr_result(clip_id, &payload) {
        tracing::warn!(clip_id, error = %err, "FAZ-06 failed to persist encrypted OCR payload");
        return Err(err);
    }
    emit_ocr_completed(app, clip_id, &payload);
    Ok(payload)
}

#[cfg(test)]
mod tests;
