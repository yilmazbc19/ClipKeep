pub mod crypto;
pub mod hlc;
pub mod pairing;
pub mod transport;
pub mod winhttp;

#[cfg(test)]
mod tests;

use std::collections::HashMap;
use std::fs;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread::{self, JoinHandle};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use tauri::{Emitter, Manager};
use zeroize::{Zeroize, Zeroizing};

use self::crypto::{
    AES_KEY_BYTES, DecodedTunnelFrame, decode_room_key_32, open_tunnel_wire_frame,
    seal_tunnel_wire_frame,
};
use self::hlc::{AntiEchoGuard, ConflictOutcome, HlcClock, HlcStamp, ReplayWindowGuard, resolve_block_conflict};
use self::transport::{
    RemoteCategoryItem, RemoteNoteItem, RemotePortalState, SyncEnvelope, SyncTransport,
    TransportStatus,
};
use self::winhttp::{
    NativeWebSocket, WinHttpAbortSlot, extract_lan_sid_cookie, http_request, stream_sse,
};
use crate::error::{PanomError, PanomResult};
use crate::storage::{
    PeerSecretMaterial, StorageEngine, SyncPeerRecord, SyncTransportKind,
};

pub const SYNC_CONFIG_FILENAME: &str = "sync_config.json";
const DEFAULT_RPC_TIMEOUT_MS: u64 = 15_000;
type TunnelWaiterMap = Arc<Mutex<HashMap<String, mpsc::Sender<PanomResult<(u16, String)>>>>>;

const fn default_true() -> bool {
    true
}

fn default_device_name() -> String {
    std::env::var("COMPUTERNAME")
        .ok()
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "Panom Windows".to_owned())
}

#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SyncConfig {
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub auto_sync_clipboard: bool,
    #[serde(default)]
    pub auto_write_incoming_clipboard: bool,
    #[serde(default = "default_true")]
    pub prefer_lan_over_cloud: bool,
    #[serde(default = "default_true")]
    pub auto_reconnect: bool,
    #[serde(default = "default_device_name")]
    pub device_name: String,
}

impl Default for SyncConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            auto_sync_clipboard: false,
            auto_write_incoming_clipboard: false,
            prefer_lan_over_cloud: true,
            auto_reconnect: true,
            device_name: default_device_name(),
        }
    }
}

impl SyncConfig {
    #[must_use]
    pub fn load_from_dir(dir: &Path) -> Self {
        let path = dir.join(SYNC_CONFIG_FILENAME);
        let Ok(raw) = fs::read_to_string(path) else {
            return Self::default();
        };
        serde_json::from_str::<Self>(&raw).unwrap_or_default().sanitized()
    }

    #[must_use]
    pub fn sanitized(mut self) -> Self {
        let trimmed = self.device_name.trim().chars().take(48).collect::<String>();
        self.device_name = if trimmed.is_empty() {
            default_device_name()
        } else {
            trimmed
        };
        self
    }

    pub fn save_to_dir(&self, dir: &Path) -> PanomResult<()> {
        fs::create_dir_all(dir).map_err(PanomError::Io)?;
        let path = dir.join(SYNC_CONFIG_FILENAME);
        let tmp = dir.join(format!("{SYNC_CONFIG_FILENAME}.{}.tmp", std::process::id()));
        let json = serde_json::to_string_pretty(self)
            .map_err(|e| PanomError::Config(format!("Sync ayar serileştirme hatası: {e}")))?;
        fs::write(&tmp, json).map_err(PanomError::Io)?;
        fs::rename(&tmp, &path).map_err(PanomError::Io)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteClipboardPreview {
    pub text_preview: String,
    pub full_text_len: usize,
    pub is_sensitive: bool,
    pub is_vault: bool,
    pub source_app: String,
    pub from_peer: String,
    pub timestamp_ms: i64,
    pub note_id: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncTelemetrySnapshot {
    pub enabled: bool,
    pub status: TransportStatus,
    pub active_peer_id: Option<String>,
    pub active_peer_name: Option<String>,
    pub active_transport: Option<SyncTransportKind>,
    pub hosts_online: usize,
    pub remote_vault_unlocked: bool,
    pub last_error: Option<String>,
    pub pending_oplog_count: usize,
    pub received_clipboard_count: u64,
    pub sent_clipboard_count: u64,
    pub last_sync_at_ms: Option<i64>,
    pub latest_handoff: Option<RemoteClipboardPreview>,
    pub config: SyncConfig,
}

enum TunnelOutbound {
    Rpc {
        method: String,
        path: String,
        body: Option<String>,
        reply: mpsc::Sender<PanomResult<(u16, String)>>,
    },
    Shutdown,
}

struct LiveTransportHandle {
    generation: u64,
    stop_flag: Arc<AtomicBool>,
    abort_slot: Arc<WinHttpAbortSlot>,
    kind: SyncTransportKind,
    peer_id: String,
    peer_name: String,
    key_scope: String,
    endpoint_url: String,
    auth_token: Mutex<Option<String>>,
    lan_cookie: Mutex<Option<String>>,
    lan_pin: Option<String>,
    ws_tx: Option<mpsc::Sender<TunnelOutbound>>,
    worker_thread: Mutex<Option<JoinHandle<()>>>,
    aux_thread: Mutex<Option<JoinHandle<()>>>,
}

impl LiveTransportHandle {
    fn stop(&self) {
        self.stop_flag.store(true, Ordering::Release);
        if let Some(ref tx) = self.ws_tx {
            let _ = tx.send(TunnelOutbound::Shutdown);
        }
        // Immediately close underlying OS WinHTTP handles to wake blocking WinHttpReadData / WSReceive calls.
        self.abort_slot.abort_all();
        if let Ok(mut g) = self.worker_thread.lock()
            && let Some(h) = g.take()
        {
            h.thread().unpark();
            let _ = h.join();
        }
        if let Ok(mut ag) = self.aux_thread.lock()
            && let Some(h) = ag.take()
        {
            h.thread().unpark();
            let _ = h.join();
        }
    }
}

struct HandoffRamSlot {
    preview: RemoteClipboardPreview,
    plaintext: Zeroizing<String>,
}

pub struct SyncManager {
    config: Mutex<SyncConfig>,
    status: Mutex<TransportStatus>,
    last_error: Mutex<Option<String>>,
    active_handle: Mutex<Option<Arc<LiveTransportHandle>>>,
    connection_gen: AtomicU64,
    hosts_online: AtomicUsize,
    remote_vault_unlocked: AtomicBool,
    received_clipboard_count: AtomicU64,
    sent_clipboard_count: AtomicU64,
    last_sync_at_ms: AtomicI64,
    latest_handoff: Mutex<Option<HandoffRamSlot>>,
    hlc: HlcClock,
    anti_echo: AntiEchoGuard,
    replay_guard: ReplayWindowGuard,
}

#[must_use]
fn now_ms_u64() -> u64 {
    u64::try_from(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_millis()),
    )
    .unwrap_or(0)
}

#[must_use]
fn now_ms_i64() -> i64 {
    i64::try_from(now_ms_u64()).unwrap_or(0)
}

fn looks_sensitive_clipboard(text: &str) -> bool {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return false;
    }
    let cls = crate::clipboard_monitor::classifier::classify_text(trimmed);
    if cls.is_secret || matches!(cls.content_type, "iban" | "card" | "jwt" | "tckn") {
        return true;
    }
    if trimmed.starts_with("eyJ") && trimmed.matches('.').count() == 2 && trimmed.len() >= 24 {
        return true;
    }
    let lower = trimmed.to_ascii_lowercase();
    lower.contains("password")
        || lower.contains("parola")
        || lower.contains("şifre")
        || lower.contains("secret")
        || lower.contains("api_key")
        || lower.contains("bearer ")
        || lower.contains("otp")
        || lower.contains("pin:")
        || lower.contains("doğrulama")
        || lower.contains("-----begin ")
        || ((trimmed.len() == 6 || trimmed.len() == 8)
            && trimmed.bytes().all(|b| b.is_ascii_digit()))
}

fn make_masked_preview(text: &str, sensitive: bool, is_vault: bool) -> String {
    if is_vault || sensitive {
        return "•••••• (Gizli pano / Telefondan)".to_owned();
    }
    let clean = text.replace(['\r', '\n'], " ");
    let chars: Vec<char> = clean.chars().take(120).collect();
    if clean.chars().count() > 120 {
        format!("{}…", chars.into_iter().collect::<String>())
    } else {
        chars.into_iter().collect()
    }
}

fn build_ws_url_from_bridge(endpoint_url: &str, room_id: &str) -> PanomResult<String> {
    let parts = winhttp::parse_url_parts(endpoint_url)?;
    let scheme = if parts.is_tls { "wss" } else { "ws" };
    let default_port = if parts.is_tls { 443 } else { 80 };
    let host_port = if parts.port == default_port {
        parts.host
    } else if parts.host.contains(':') {
        format!("[{}]:{}", parts.host, parts.port)
    } else {
        format!("{}:{}", parts.host, parts.port)
    };
    Ok(format!("{scheme}://{host_port}/ws/{room_id}?role=client"))
}

impl SyncManager {
    #[must_use]
    pub fn new(config: SyncConfig) -> Arc<Self> {
        let node_id = format!("pc-{}", &uuid::Uuid::now_v7().to_string()[..8]);
        Arc::new(Self {
            config: Mutex::new(config.sanitized()),
            status: Mutex::new(TransportStatus::Disconnected),
            last_error: Mutex::new(None),
            active_handle: Mutex::new(None),
            connection_gen: AtomicU64::new(1),
            hosts_online: AtomicUsize::new(0),
            remote_vault_unlocked: AtomicBool::new(false),
            received_clipboard_count: AtomicU64::new(0),
            sent_clipboard_count: AtomicU64::new(0),
            last_sync_at_ms: AtomicI64::new(0),
            latest_handoff: Mutex::new(None),
            hlc: HlcClock::new(node_id),
            anti_echo: AntiEchoGuard::default(),
            replay_guard: ReplayWindowGuard::default(),
        })
    }

    #[must_use]
    pub fn anti_echo(&self) -> &AntiEchoGuard {
        &self.anti_echo
    }

    #[must_use]
    pub fn next_hlc_wire(&self) -> String {
        self.hlc.tick(now_ms_u64()).to_wire()
    }

    #[must_use]
    pub fn is_auto_write_enabled(&self) -> bool {
        self.config
            .lock()
            .is_ok_and(|c| c.enabled && c.auto_write_incoming_clipboard)
    }

    pub fn update_config(
        &self,
        next: SyncConfig,
        data_dir: &Path,
    ) -> PanomResult<SyncTelemetrySnapshot> {
        let clean = next.sanitized();
        clean.save_to_dir(data_dir)?;
        let disable = !clean.enabled;
        if let Ok(mut g) = self.config.lock() {
            *g = clean;
        }
        if disable {
            self.disconnect();
        }
        Ok(self.telemetry(None))
    }

    #[must_use]
    pub fn telemetry(&self, storage: Option<&StorageEngine>) -> SyncTelemetrySnapshot {
        let cfg = self
            .config
            .lock()
            .map_or_else(|_| SyncConfig::default(), |g| g.clone());
        let st = self
            .status
            .lock()
            .map_or(TransportStatus::Disconnected, |g| *g);
        let err = self.last_error.lock().ok().and_then(|g| g.clone());
        let active_meta = self.active_handle.lock().ok().and_then(|g| {
            g.as_ref().map(|h| {
                (
                    h.peer_id.clone(),
                    h.peer_name.clone(),
                    h.kind,
                )
            })
        });
        let pending_oplog_count = storage
            .and_then(|s| s.pending_sync_oplog_count().ok())
            .unwrap_or(0);
        let last_ts = self.last_sync_at_ms.load(Ordering::Acquire);
        let handoff = self
            .latest_handoff
            .lock()
            .ok()
            .and_then(|g| g.as_ref().map(|slot| slot.preview.clone()));

        SyncTelemetrySnapshot {
            enabled: cfg.enabled,
            status: st,
            active_peer_id: active_meta.as_ref().map(|m| m.0.clone()),
            active_peer_name: active_meta.as_ref().map(|m| m.1.clone()),
            active_transport: active_meta.map(|m| m.2),
            hosts_online: self.hosts_online.load(Ordering::Acquire),
            remote_vault_unlocked: self.remote_vault_unlocked.load(Ordering::Acquire),
            last_error: err,
            pending_oplog_count,
            received_clipboard_count: self.received_clipboard_count.load(Ordering::Acquire),
            sent_clipboard_count: self.sent_clipboard_count.load(Ordering::Acquire),
            last_sync_at_ms: (last_ts > 0).then_some(last_ts),
            latest_handoff: handoff,
            config: cfg,
        }
    }

    #[must_use]
    pub fn peek_handoff_plaintext(&self) -> Option<(Zeroizing<String>, bool, bool)> {
        let g = self.latest_handoff.lock().ok()?;
        g.as_ref()
            .map(|s| (s.plaintext.clone(), s.preview.is_sensitive, s.preview.is_vault))
    }

    #[must_use]
    pub fn take_handoff_plaintext(&self) -> Option<(Zeroizing<String>, bool, bool)> {
        let mut g = self.latest_handoff.lock().ok()?;
        let mut slot = g.take()?;
        let out = (slot.plaintext.clone(), slot.preview.is_sensitive, slot.preview.is_vault);
        slot.plaintext.zeroize();
        Some(out)
    }

    pub fn dismiss_handoff(&self) {
        if let Ok(mut g) = self.latest_handoff.lock()
            && let Some(mut old) = g.take()
        {
            old.plaintext.zeroize();
        }
    }

    pub fn clear_sensitive_session(&self) {
        self.dismiss_handoff();
        self.anti_echo.clear();
        self.replay_guard.clear();
        self.remote_vault_unlocked.store(false, Ordering::Release);
        let disconnect_vault_peer = self
            .active_handle
            .lock()
            .ok()
            .and_then(|g| g.as_ref().map(|h| h.key_scope == "vault_dek"))
            .unwrap_or(false);
        if disconnect_vault_peer {
            self.disconnect();
        }
    }

    /// Disconnects ALL active sync peers (both `local_dek` and `vault_dek`) and scrubs RAM state;
    /// invoked on Emergency Panic Lock (`Alt+Shift+L`) and backup restore.
    pub fn clear_all_on_panic_or_restore(&self) {
        self.dismiss_handoff();
        self.anti_echo.clear();
        self.replay_guard.clear();
        self.disconnect();
    }

    pub fn disconnect(&self) {
        self.connection_gen.fetch_add(1, Ordering::AcqRel);
        if let Ok(mut g) = self.active_handle.lock()
            && let Some(h) = g.take()
        {
            h.stop();
        }
        self.hosts_online.store(0, Ordering::Release);
        self.remote_vault_unlocked.store(false, Ordering::Release);
        if let Ok(mut st) = self.status.lock() {
            *st = TransportStatus::Disconnected;
        }
    }

    pub fn boot_auto_connect(
        self: &Arc<Self>,
        app: Option<tauri::AppHandle>,
        storage: &Arc<StorageEngine>,
    ) {
        let enabled = self.config.lock().is_ok_and(|c| c.enabled);
        if !enabled {
            return;
        }
        let Ok(peers) = storage.list_sync_peers() else {
            return;
        };
        let Some(candidate) = peers
            .into_iter()
            .find(|p| p.auto_connect && !p.needs_unlock)
        else {
            // Strict 0-Thread / 0-Socket idle policy when no eligible auto-connect peer exists.
            return;
        };
        let mgr = Arc::clone(self);
        let st_clone = Arc::clone(storage);
        thread::Builder::new()
            .name("panom-sync-boot".to_owned())
            .spawn(move || {
                let _ = mgr.connect_peer(&candidate.id, &st_clone, app);
            })
            .ok();
    }

    fn set_status(&self, st: TransportStatus, err: Option<String>, app: Option<&tauri::AppHandle>) {
        if let Ok(mut g) = self.status.lock() {
            *g = st;
        }
        if let Ok(mut eg) = self.last_error.lock() {
            *eg = err;
        }
        if let Some(a) = app
            && !a.webview_windows().is_empty()
        {
            let _ = a.emit("panom://sync-updated", ());
        }
    }

    #[allow(clippy::too_many_arguments, clippy::needless_pass_by_value)]
    pub fn record_incoming_clipboard(
        self: &Arc<Self>,
        raw_text: String,
        source_app: String,
        from_peer: String,
        timestamp_ms: i64,
        note_id: Option<i64>,
        is_vault: bool,
        app: Option<&tauri::AppHandle>,
    ) {
        let text = Zeroizing::new(raw_text);
        if text.is_empty() || is_vault {
            return;
        }
        let dedup = format!(
            "{}:{}:{}",
            timestamp_ms,
            from_peer,
            blake3::hash(text.as_bytes()).to_hex()
        );
        if !self.replay_guard.accept_once(&dedup) {
            return;
        }
        self.anti_echo.record_text(&text);
        let is_sensitive = looks_sensitive_clipboard(&text);
        let preview = RemoteClipboardPreview {
            text_preview: make_masked_preview(&text, is_sensitive, false),
            full_text_len: text.chars().count(),
            is_sensitive,
            is_vault: false,
            source_app,
            from_peer,
            timestamp_ms,
            note_id,
        };
        if let Ok(mut g) = self.latest_handoff.lock() {
            *g = Some(HandoffRamSlot {
                preview,
                plaintext: text.clone(),
            });
        }
        self.received_clipboard_count
            .fetch_add(1, Ordering::AcqRel);
        self.last_sync_at_ms.store(now_ms_i64(), Ordering::Release);

        if self.is_auto_write_enabled() && !is_sensitive {
            let _ = crate::paste::clipboard_ops::write_automation_clipboard_text(&text, false);
        }

        if let Some(a) = app
            && !a.webview_windows().is_empty()
        {
            let _ = a.emit("panom://sync-handoff", ());
            let _ = a.emit("panom://sync-updated", ());
        }
    }

    pub fn notify_local_clipboard_change(
        self: &Arc<Self>,
        text: &str,
        is_sensitive: bool,
        local_only: bool,
        storage: Option<&Arc<StorageEngine>>,
        app: Option<&tauri::AppHandle>,
    ) {
        if is_sensitive || local_only || text.trim().is_empty() {
            return;
        }
        let auto_push = self
            .config
            .lock()
            .is_ok_and(|c| c.enabled && c.auto_sync_clipboard);
        if !auto_push {
            return;
        }
        if self.anti_echo.should_suppress_echo(text) {
            return;
        }
        let has_active = self.active_handle.lock().is_ok_and(|g| g.is_some());
        if !has_active {
            if let Some(st) = storage {
                let hlc_ts = self.next_hlc_wire();
                let payload = serde_json::json!({ "text": text }).to_string();
                let _ = st.enqueue_sync_oplog(
                    None,
                    "clipboard",
                    &uuid::Uuid::now_v7().to_string(),
                    "push",
                    &hlc_ts,
                    &payload,
                    false,
                );
            }
            return;
        }
        let mgr = Arc::clone(self);
        let txt_z = Zeroizing::new(text.to_owned());
        let st_opt = storage.cloned();
        let app_c = app.cloned();
        thread::Builder::new()
            .name("panom-sync-clip".to_owned())
            .spawn(move || {
                let _ = mgr.push_to_phone(&txt_z, false, None, st_opt.as_deref(), app_c.as_ref());
            })
            .ok();
    }

    #[allow(clippy::too_many_arguments)]
    pub fn enqueue_note_sync_oplog(
        self: &Arc<Self>,
        storage: &Arc<StorageEngine>,
        entity_type: &str,
        entity_id: &str,
        op_kind: &str,
        payload_json: &str,
        protect_with_vault: bool,
        app: Option<&tauri::AppHandle>,
    ) {
        if !self.config.lock().is_ok_and(|c| c.enabled) {
            return;
        }
        let hlc_ts = self.next_hlc_wire();
        if entity_type == "note_block" {
            let _ = storage.set_note_block_sync_hlc(entity_id, &hlc_ts);
        }
        let peer_id = self
            .active_handle
            .lock()
            .ok()
            .and_then(|g| g.as_ref().map(|h| h.peer_id.clone()));
        if storage
            .enqueue_sync_oplog(
                peer_id.as_deref(),
                entity_type,
                entity_id,
                op_kind,
                &hlc_ts,
                payload_json,
                protect_with_vault,
            )
            .is_ok()
        {
            let _ = self.flush_pending_oplog(storage, app);
        }
    }

    pub fn flush_pending_oplog(
        &self,
        storage: &StorageEngine,
        app: Option<&tauri::AppHandle>,
    ) -> PanomResult<usize> {
        let Some(handle) = self.active_handle.lock().ok().and_then(|g| g.clone()) else {
            return Ok(0);
        };
        let items = storage.list_pending_sync_oplog(40)?;
        if items.is_empty() {
            return Ok(0);
        }
        let mut synced_ids = Vec::new();
        let mut fail_streak = 0_u8;
        for item in items {
            let ok = match item.entity_type.as_str() {
                "clipboard" => {
                    if let Ok(v) = serde_json::from_str::<serde_json::Value>(&item.payload_json)
                        && let Some(txt) = v.get("text").and_then(serde_json::Value::as_str)
                    {
                        self.push_to_phone(txt, false, None, Some(storage), app).is_ok()
                    } else {
                        true
                    }
                }
                "note" | "note_block" => match handle.kind {
                    SyncTransportKind::LanPortal => {
                        lan_portal_http_json(
                            &handle,
                            "POST",
                            "/api/notes",
                            Some(item.payload_json.as_str()),
                        )
                        .is_ok()
                    }
                    SyncTransportKind::CloudflareWs => dispatch_tunnel_rpc(
                        &handle,
                        "POST",
                        "/api/notes",
                        Some((*item.payload_json).clone()),
                    )
                    .is_ok_and(|(st, _)| st < 400),
                    SyncTransportKind::LanMesh => {
                        // 8765 mesh only syncs clipboard; skip note ops instead of blocking clipboard queue.
                        continue;
                    }
                },
                _ => true,
            };
            if ok {
                synced_ids.push(item.id);
                fail_streak = 0;
            } else {
                fail_streak = fail_streak.saturating_add(1);
                if fail_streak >= 3 {
                    break;
                }
            }
        }
        if synced_ids.is_empty() {
            return Ok(0);
        }
        let n = storage.mark_sync_oplog_synced(&synced_ids)?;
        if n > 0
            && let Some(a) = app
            && !a.webview_windows().is_empty()
        {
            let _ = a.emit("panom://sync-updated", ());
        }
        Ok(n)
    }

    fn handle_incoming_sse_event(
        self: &Arc<Self>,
        peer_name: &str,
        ev: &str,
        data_json: &str,
        storage: Option<&StorageEngine>,
        app: Option<&tauri::AppHandle>,
    ) {
        let Ok(val) = serde_json::from_str::<serde_json::Value>(data_json) else {
            return;
        };
        match ev {
            "clipboard_live" | "clipboard" => {
                let text = val
                    .get("text")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or("")
                    .to_owned();
                let source = val
                    .get("sourceApp")
                    .or_else(|| val.get("sender"))
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or("Android")
                    .to_owned();
                let ts = val
                    .get("timestamp")
                    .and_then(serde_json::Value::as_i64)
                    .unwrap_or_else(now_ms_i64);
                let note_id = val.get("noteId").and_then(serde_json::Value::as_i64);
                let force_sens = val
                    .get("isSensitive")
                    .and_then(serde_json::Value::as_bool)
                    .unwrap_or(false);
                self.record_incoming_clipboard(
                    text,
                    source,
                    peer_name.to_owned(),
                    ts,
                    note_id,
                    force_sens,
                    app,
                );
            }
            "message" => {
                if let Some(text) = val.get("text").and_then(serde_json::Value::as_str) {
                    let ts = val
                        .get("timestamp")
                        .and_then(serde_json::Value::as_i64)
                        .unwrap_or_else(now_ms_i64);
                    self.record_incoming_clipboard(
                        text.to_owned(),
                        "Android Sync".to_owned(),
                        peer_name.to_owned(),
                        ts,
                        None,
                        false,
                        app,
                    );
                }
            }
            "vault_state" => {
                let unlocked = val
                    .get("vaultUnlocked")
                    .and_then(serde_json::Value::as_bool)
                    .unwrap_or(false);
                self.remote_vault_unlocked
                    .store(unlocked, Ordering::Release);
                if !unlocked {
                    self.dismiss_handoff();
                }
                if let Some(a) = app
                    && !a.webview_windows().is_empty()
                {
                    let _ = a.emit("panom://sync-updated", ());
                }
            }
            "note_upsert" | "note_delete" | "category_upsert" | "queue_update" | "sync" => {
                if ev == "note_upsert" {
                    self.apply_incoming_note_hlc(&val, storage);
                }
                self.last_sync_at_ms.store(now_ms_i64(), Ordering::Release);
                if let Some(a) = app
                    && !a.webview_windows().is_empty()
                {
                    let _ = a.emit("panom://sync-updated", ());
                }
            }
            _ => {}
        }
    }

    fn apply_incoming_note_hlc(&self, val: &serde_json::Value, storage: Option<&StorageEngine>) {
        let Some(st) = storage else {
            return;
        };
        // Path A: Real Android LanPortalDeltaHub `{"note": {"id": 42, "title": "...", "body": "...", "isVault": false}}`
        if let Some(note_obj) = val.get("note").and_then(serde_json::Value::as_object)
            && let Some(remote_id) = note_obj.get("id").and_then(serde_json::Value::as_i64)
        {
            let title = note_obj
                .get("title")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("");
            let body = note_obj
                .get("body")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("");
            let is_vault = note_obj
                .get("isVault")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(false)
                || note_obj
                    .get("locked")
                    .and_then(serde_json::Value::as_bool)
                    .unwrap_or(false);
            let hlc_wire = self.next_hlc_wire();
            let _ = st.upsert_remote_android_note(remote_id, title, body, is_vault, &hlc_wire);
            return;
        }
        // Path B: Direct HLC block update `{"hlc": "...", "blockId": "...", "body": "..."}`
        let Some(hlc_raw) = val.get("hlc").and_then(serde_json::Value::as_str) else {
            return;
        };
        let Some(remote_hlc) = HlcStamp::parse_wire(hlc_raw) else {
            return;
        };
        let next_local = self.hlc.receive(&remote_hlc, now_ms_u64());
        if let (Some(bid), Some(rbody)) = (
            val.get("blockId").and_then(serde_json::Value::as_str),
            val.get("body").and_then(serde_json::Value::as_str),
        ) {
            if let Ok(Some((local_content, local_hlc_raw, is_locked))) =
                st.read_note_block_for_sync(bid)
            {
                if is_locked {
                    return;
                }
                let local_dirty = local_hlc_raw.is_none() && !local_content.trim().is_empty();
                match resolve_block_conflict(
                    local_hlc_raw.as_deref(),
                    &local_content,
                    hlc_raw,
                    rbody,
                    local_dirty,
                ) {
                    ConflictOutcome::AcceptRemote { conflict_backup } => {
                        let _ = st.apply_remote_note_block_update(
                            bid,
                            rbody,
                            &next_local.to_wire(),
                            conflict_backup.as_deref(),
                        );
                    }
                    ConflictOutcome::NoChange | ConflictOutcome::KeepLocal => {}
                }
            } else {
                let _ = st.set_note_block_sync_hlc(bid, &next_local.to_wire());
            }
        }
    }

    pub fn connect_peer(
        self: &Arc<Self>,
        peer_id: &str,
        storage: &Arc<StorageEngine>,
        app: Option<tauri::AppHandle>,
    ) -> PanomResult<SyncTelemetrySnapshot> {
        let enabled = self.config.lock().is_ok_and(|c| c.enabled);
        if !enabled {
            return Err(PanomError::Config(
                "Senkronizasyon ayarlarda devre dışı bırakılmış.".to_owned(),
            ));
        }
        let peers = storage.list_sync_peers()?;
        let peer = peers
            .into_iter()
            .find(|p| p.id == peer_id)
            .ok_or_else(|| PanomError::Config(format!("Eş bulunamadı: {peer_id}")))?;
        if peer.needs_unlock {
            return Err(PanomError::VaultLocked);
        }
        let secrets = storage.load_peer_secrets(&peer.id)?.unwrap_or_default();

        self.disconnect();
        self.set_status(TransportStatus::Connecting, None, app.as_ref());

        let prefer_lan = self
            .config
            .lock()
            .map_or(true, |c| c.prefer_lan_over_cloud);

        if peer.transport_kind == SyncTransportKind::CloudflareWs {
            let res = self.connect_cloudflare_peer(&peer, &secrets, storage, app.clone());
            if let Err(ref e) = res {
                self.set_status(TransportStatus::Error, Some(e.to_string()), app.as_ref());
            }
            return res;
        }

        if peer.transport_kind == SyncTransportKind::LanMesh {
            let res = self.connect_lan_mesh_peer(&peer, &secrets, storage, app.clone());
            if let Err(ref e) = res {
                self.set_status(TransportStatus::Error, Some(e.to_string()), app.as_ref());
            }
            return res;
        }

        // LanPortal primary, with optional seamless failover to Cloudflare fallback if configured!
        if prefer_lan {
            match self.connect_lan_portal_peer(&peer, &secrets, storage, app.clone()) {
                Ok(snap) => return Ok(snap),
                Err(lan_err) => {
                    if let (Some(fb), Some(rid), Some(rk)) = (
                        peer.fallback_url.as_deref(),
                        peer.room_id.as_deref(),
                        secrets.room_key_b64url.as_deref(),
                    ) {
                        let cloud_peer = SyncPeerRecord {
                            endpoint_url: fb.to_owned(),
                            transport_kind: SyncTransportKind::CloudflareWs,
                            room_id: Some(rid.to_owned()),
                            ..peer.clone()
                        };
                        let mut cloud_sec = PeerSecretMaterial::default();
                        cloud_sec.room_key_b64url = Some(rk.to_owned());
                        cloud_sec.pin.clone_from(&secrets.pin);
                        return self.connect_cloudflare_peer(
                            &cloud_peer,
                            &cloud_sec,
                            storage,
                            app,
                        );
                    }
                    self.set_status(TransportStatus::Error, Some(lan_err.to_string()), app.as_ref());
                    return Err(lan_err);
                }
            }
        }

        if let (Some(fb), Some(rid), Some(rk)) = (
            peer.fallback_url.as_deref(),
            peer.room_id.as_deref(),
            secrets.room_key_b64url.as_deref(),
        ) {
            let cloud_peer = SyncPeerRecord {
                endpoint_url: fb.to_owned(),
                transport_kind: SyncTransportKind::CloudflareWs,
                room_id: Some(rid.to_owned()),
                ..peer.clone()
            };
            let mut cloud_sec = PeerSecretMaterial::default();
            cloud_sec.room_key_b64url = Some(rk.to_owned());
            cloud_sec.pin.clone_from(&secrets.pin);
            return self.connect_cloudflare_peer(&cloud_peer, &cloud_sec, storage, app);
        }
        self.connect_lan_portal_peer(&peer, &secrets, storage, app)
    }

    fn next_generation(&self) -> u64 {
        self.connection_gen.fetch_add(1, Ordering::AcqRel) + 1
    }

    fn spawn_reconnect_loop(
        self: &Arc<Self>,
        expected_gen: u64,
        peer_id: String,
        storage: Arc<StorageEngine>,
        app: Option<tauri::AppHandle>,
    ) {
        let mgr = Arc::clone(self);
        thread::Builder::new()
            .name("panom-sync-reconn".to_owned())
            .spawn(move || {
                let mut attempt = 0_u32;
                loop {
                    if mgr.connection_gen.load(Ordering::Acquire) != expected_gen {
                        break;
                    }
                    let (enabled, auto_recon) = mgr
                        .config
                        .lock()
                        .map_or((false, false), |c| (c.enabled, c.auto_reconnect));
                    if !enabled || !auto_recon {
                        break;
                    }
                    let exp = 1_200_u64.saturating_mul(1_u64 << attempt.min(4)).min(15_000);
                    let jitter = now_ms_u64() % 450;
                    let wait_ms = exp + jitter;
                    let start = std::time::Instant::now();
                    while start.elapsed() < Duration::from_millis(wait_ms) {
                        if mgr.connection_gen.load(Ordering::Acquire) != expected_gen {
                            return;
                        }
                        thread::sleep(Duration::from_millis(120));
                    }
                    if mgr.connection_gen.load(Ordering::Acquire) != expected_gen {
                        break;
                    }
                    mgr.set_status(TransportStatus::Reconnecting, None, app.as_ref());
                    match mgr.connect_peer(&peer_id, &storage, app.clone()) {
                        Ok(_) => break,
                        Err(err) => {
                            attempt = attempt.saturating_add(1);
                            mgr.set_status(
                                TransportStatus::Reconnecting,
                                Some(err.to_string()),
                                app.as_ref(),
                            );
                        }
                    }
                }
            })
            .ok();
    }

    #[allow(clippy::too_many_lines)]
    fn connect_lan_portal_peer(
        self: &Arc<Self>,
        peer: &SyncPeerRecord,
        secrets: &PeerSecretMaterial,
        storage: &Arc<StorageEngine>,
        app: Option<tauri::AppHandle>,
    ) -> PanomResult<SyncTelemetrySnapshot> {
        let base = peer.endpoint_url.trim_end_matches('/');
        let mut cookie = secrets.session_token.as_ref().and_then(|t| {
            t.strip_prefix("cookie:")
                .map(ToOwned::to_owned)
        });
        let mut bearer = secrets.session_token.as_ref().and_then(|t| {
            if t.starts_with("cookie:") {
                None
            } else {
                Some(t.clone())
            }
        });

        if cookie.is_none() && bearer.is_none() {
            let Some(ref pin) = secrets.pin else {
                return Err(PanomError::Config(
                    "Android LAN Portal bağlantısı için 6 haneli PIN gereklidir.".to_owned(),
                ));
            };
            (cookie, bearer) = authenticate_lan_portal(base, pin)?;
        }

        let stored_tok = cookie
            .as_ref()
            .map(|c| format!("cookie:{c}"))
            .or_else(|| bearer.clone());
        let _ = storage.update_peer_last_seen(&peer.id, stored_tok.as_deref());

        let conn_gen = self.next_generation();
        let stop_flag = Arc::new(AtomicBool::new(false));
        let abort_slot = Arc::new(WinHttpAbortSlot::new());
        let handle = Arc::new(LiveTransportHandle {
            generation: conn_gen,
            stop_flag: Arc::clone(&stop_flag),
            abort_slot: Arc::clone(&abort_slot),
            kind: SyncTransportKind::LanPortal,
            peer_id: peer.id.clone(),
            peer_name: peer.name.clone(),
            key_scope: peer.key_scope.clone(),
            endpoint_url: base.to_owned(),
            auth_token: Mutex::new(bearer.clone()),
            lan_cookie: Mutex::new(cookie.clone()),
            lan_pin: secrets.pin.clone(),
            ws_tx: None,
            worker_thread: Mutex::new(None),
            aux_thread: Mutex::new(None),
        });

        // Probe `/api/live-clipboard`; if stale cached token returns HTTP 401 and PIN exists, refresh automatically.
        let mut probe_warning: Option<String> = None;
        let initial_live = match lan_portal_http_json(&handle, "GET", "/api/live-clipboard", None) {
            Ok(v) => Some(v),
            Err(e) if e.to_string().contains("HTTP 401") => {
                if let Some(ref pin) = secrets.pin {
                    let (nc, nb) = authenticate_lan_portal(base, pin)?;
                    cookie.clone_from(&nc);
                    bearer.clone_from(&nb);
                    if let Ok(mut cg) = handle.lan_cookie.lock() {
                        *cg = nc;
                    }
                    if let Ok(mut bg) = handle.auth_token.lock() {
                        *bg = nb;
                    }
                    let refreshed_tok = cookie
                        .as_ref()
                        .map(|c| format!("cookie:{c}"))
                        .or_else(|| bearer.clone());
                    let _ = storage.update_peer_last_seen(&peer.id, refreshed_tok.as_deref());
                    match lan_portal_http_json(&handle, "GET", "/api/live-clipboard", None) {
                        Ok(v) => Some(v),
                        Err(e2) => {
                            probe_warning = Some(format!("İlk pano okuma uyarısı: {e2}"));
                            None
                        }
                    }
                } else {
                    return Err(e);
                }
            }
            Err(e) => {
                probe_warning = Some(format!("İlk pano okuma uyarısı: {e}"));
                None
            }
        };

        if let Some(live_val) = initial_live
            && let Some(txt) = live_val.get("text").and_then(serde_json::Value::as_str)
            && !txt.is_empty()
        {
            let src = live_val
                .get("sourceApp")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("Android")
                .to_owned();
            let ts = live_val
                .get("timestamp")
                .and_then(serde_json::Value::as_i64)
                .unwrap_or_else(now_ms_i64);
            let nid = live_val.get("noteId").and_then(serde_json::Value::as_i64);
            self.record_incoming_clipboard(
                txt.to_owned(),
                src,
                peer.name.clone(),
                ts,
                nid,
                false,
                app.as_ref(),
            );
        }

        self.hosts_online.store(1, Ordering::Release);
        self.set_status(TransportStatus::ConnectedLan, probe_warning, app.as_ref());

        let mgr = Arc::clone(self);
        let h_worker = Arc::clone(&handle);
        let st_clone = Arc::clone(storage);
        let peer_c = peer.clone();
        let sec_c = secrets.clone();
        let sse_url = if let Some(ref b) = bearer {
            format!("{base}/api/events?token={b}")
        } else {
            format!("{base}/api/events")
        };
        let cookie_hdr = cookie.map(|c| format!("lan_sid={c}"));

        let app_sse = app.clone();
        let jh = thread::Builder::new()
            .name("panom-sync-lan".to_owned())
            .spawn(move || {
                let mut hdrs: Vec<(&str, &str)> = vec![("Accept", "text/event-stream")];
                if let Some(ref ch) = cookie_hdr {
                    hdrs.push(("Cookie", ch.as_str()));
                }
                let res = stream_sse(
                    &sse_url,
                    &hdrs,
                    &h_worker.stop_flag,
                    Some(&h_worker.abort_slot),
                    |ev, data| {
                        mgr.handle_incoming_sse_event(
                            &peer_c.name,
                            ev,
                            data,
                            Some(st_clone.as_ref()),
                            app_sse.as_ref(),
                        );
                    },
                );
                if !h_worker.stop_flag.load(Ordering::Acquire) {
                    if let Err(ref e) = res
                        && e.to_string().contains("HTTP 401")
                    {
                        let _ = st_clone.update_peer_last_seen(&peer_c.id, None);
                    }
                    let auto_recon = mgr.config.lock().is_ok_and(|c| c.auto_reconnect);
                    if auto_recon
                        && let (Some(fb), Some(rid), Some(rk)) = (
                            peer_c.fallback_url.as_deref(),
                            peer_c.room_id.as_deref(),
                            sec_c.room_key_b64url.as_deref(),
                        )
                    {
                        mgr.set_status(TransportStatus::Reconnecting, None, app_sse.as_ref());
                        // Retire the dead LAN handle without self-joining this worker thread.
                        h_worker.stop_flag.store(true, Ordering::Release);
                        h_worker.abort_slot.abort_all();
                        if let Ok(mut ah) = mgr.active_handle.lock()
                            && ah.as_ref().is_some_and(|cur| cur.generation == h_worker.generation)
                        {
                            *ah = None;
                        }
                        let cloud_peer = SyncPeerRecord {
                            endpoint_url: fb.to_owned(),
                            transport_kind: SyncTransportKind::CloudflareWs,
                            room_id: Some(rid.to_owned()),
                            ..peer_c.clone()
                        };
                        let mut cloud_sec = PeerSecretMaterial::default();
                        cloud_sec.room_key_b64url = Some(rk.to_owned());
                        cloud_sec.pin.clone_from(&sec_c.pin);
                        if mgr
                            .connect_cloudflare_peer(
                                &cloud_peer,
                                &cloud_sec,
                                &st_clone,
                                app_sse.clone(),
                            )
                            .is_ok()
                        {
                            return;
                        }
                        // `connect_cloudflare_peer` incremented `connection_gen` before failing;
                        // re-read current generation so `spawn_reconnect_loop` stays armed.
                        let cur_gen = mgr.connection_gen.load(Ordering::Acquire);
                        let msg = res.err().map_or_else(
                            || "LAN SSE ve yedek tünel bağlantısı kapandı".to_owned(),
                            |e| e.to_string(),
                        );
                        mgr.hosts_online.store(0, Ordering::Release);
                        mgr.set_status(TransportStatus::Reconnecting, Some(msg), app_sse.as_ref());
                        mgr.spawn_reconnect_loop(
                            cur_gen,
                            peer_c.id.clone(),
                            Arc::clone(&st_clone),
                            app_sse,
                        );
                        return;
                    }
                    mgr.hosts_online.store(0, Ordering::Release);
                    let msg = res.err().map_or_else(
                        || "LAN SSE akışı kapandı".to_owned(),
                        |e| e.to_string(),
                    );
                    if auto_recon && mgr.connection_gen.load(Ordering::Acquire) == h_worker.generation {
                        mgr.set_status(TransportStatus::Reconnecting, Some(msg), app_sse.as_ref());
                        mgr.spawn_reconnect_loop(
                            h_worker.generation,
                            peer_c.id.clone(),
                            Arc::clone(&st_clone),
                            app_sse,
                        );
                    } else {
                        mgr.set_status(TransportStatus::Error, Some(msg), app_sse.as_ref());
                    }
                }
            })
            .map_err(|e| PanomError::Sync(format!("LAN dinleyici thread açılamadı: {e}")))?;

        if let Ok(mut wg) = handle.worker_thread.lock() {
            *wg = Some(jh);
        }
        if let Ok(mut ah) = self.active_handle.lock() {
            *ah = Some(handle);
        }
        let mgr_flush = Arc::clone(self);
        let st_flush = Arc::clone(storage);
        let app_flush = app;
        thread::Builder::new()
            .name("panom-sync-flush".to_owned())
            .spawn(move || {
                let _ = mgr_flush.flush_pending_oplog(&st_flush, app_flush.as_ref());
            })
            .ok();
        Ok(self.telemetry(Some(storage)))
    }

    fn connect_lan_mesh_peer(
        self: &Arc<Self>,
        peer: &SyncPeerRecord,
        secrets: &PeerSecretMaterial,
        storage: &Arc<StorageEngine>,
        app: Option<tauri::AppHandle>,
    ) -> PanomResult<SyncTelemetrySnapshot> {
        let base = peer.endpoint_url.trim_end_matches('/');
        let pin = secrets.pin.as_deref().ok_or_else(|| {
            PanomError::Config("8765 yerel pano köprüsü için 6 haneli PIN gereklidir.".to_owned())
        })?;
        let auth_url = format!("{base}/auth");
        let body = serde_json::json!({ "password": pin, "pin": pin }).to_string();
        let resp = http_request(
            "POST",
            &auth_url,
            &[("Content-Type", "application/json")],
            Some(body.as_bytes()),
            4_000,
        )?;
        if resp.status >= 400 {
            return Err(PanomError::Sync(format!(
                "8765 PIN reddedildi (HTTP {})",
                resp.status
            )));
        }
        let val: serde_json::Value = serde_json::from_slice(&resp.body).unwrap_or_default();
        let token = val
            .get("token")
            .and_then(serde_json::Value::as_str)
            .ok_or_else(|| PanomError::Sync("8765 oturum belirteci alınamadı".to_owned()))?
            .to_owned();
        let _ = storage.update_peer_last_seen(&peer.id, Some(&token));

        let conn_gen = self.next_generation();
        let stop_flag = Arc::new(AtomicBool::new(false));
        let abort_slot = Arc::new(WinHttpAbortSlot::new());
        let handle = Arc::new(LiveTransportHandle {
            generation: conn_gen,
            stop_flag: Arc::clone(&stop_flag),
            abort_slot: Arc::clone(&abort_slot),
            kind: SyncTransportKind::LanMesh,
            peer_id: peer.id.clone(),
            peer_name: peer.name.clone(),
            key_scope: peer.key_scope.clone(),
            endpoint_url: base.to_owned(),
            auth_token: Mutex::new(Some(token.clone())),
            lan_cookie: Mutex::new(None),
            lan_pin: Some(pin.to_owned()),
            ws_tx: None,
            worker_thread: Mutex::new(None),
            aux_thread: Mutex::new(None),
        });

        self.hosts_online.store(1, Ordering::Release);
        self.set_status(TransportStatus::ConnectedLan, None, app.as_ref());

        let mgr = Arc::clone(self);
        let h_worker = Arc::clone(&handle);
        let st_clone = Arc::clone(storage);
        let sse_url = format!("{base}/events?token={token}");
        let pname = peer.name.clone();
        let pid = peer.id.clone();
        let jh = thread::Builder::new()
            .name("panom-sync-mesh".to_owned())
            .spawn(move || {
                let res = stream_sse(
                    &sse_url,
                    &[("Accept", "text/event-stream")],
                    &h_worker.stop_flag,
                    Some(&h_worker.abort_slot),
                    |ev, data| {
                        mgr.handle_incoming_sse_event(
                            &pname,
                            ev,
                            data,
                            Some(st_clone.as_ref()),
                            app.as_ref(),
                        );
                    },
                );
                if !h_worker.stop_flag.load(Ordering::Acquire) {
                    mgr.hosts_online.store(0, Ordering::Release);
                    let msg = res.err().map_or_else(
                        || "LAN 8765 akışı kapandı".to_owned(),
                        |e| e.to_string(),
                    );
                    let auto_recon = mgr.config.lock().is_ok_and(|c| c.auto_reconnect);
                    if auto_recon && mgr.connection_gen.load(Ordering::Acquire) == h_worker.generation {
                        mgr.set_status(TransportStatus::Reconnecting, Some(msg), app.as_ref());
                        mgr.spawn_reconnect_loop(h_worker.generation, pid, st_clone, app);
                    } else {
                        mgr.set_status(TransportStatus::Error, Some(msg), app.as_ref());
                    }
                }
            })
            .map_err(|e| PanomError::Sync(format!("8765 thread açılamadı: {e}")))?;

        if let Ok(mut wg) = handle.worker_thread.lock() {
            *wg = Some(jh);
        }
        if let Ok(mut ah) = self.active_handle.lock() {
            *ah = Some(handle);
        }
        Ok(self.telemetry(Some(storage)))
    }

    #[allow(clippy::too_many_lines)]
    fn connect_cloudflare_peer(
        self: &Arc<Self>,
        peer: &SyncPeerRecord,
        secrets: &PeerSecretMaterial,
        storage: &Arc<StorageEngine>,
        app: Option<tauri::AppHandle>,
    ) -> PanomResult<SyncTelemetrySnapshot> {
        let room_id = peer
            .room_id
            .as_deref()
            .filter(|s| !s.is_empty())
            .ok_or_else(|| PanomError::Config("Cloudflare oda kimliği (roomId) eksik".to_owned()))?
            .to_owned();
        let key_b64 = secrets.room_key_b64url.as_deref().ok_or_else(|| {
            PanomError::Config("Cloudflare E2EE `#k=` oda anahtarı eksik".to_owned())
        })?;
        let key_32: Zeroizing<[u8; AES_KEY_BYTES]> = decode_room_key_32(key_b64)?;
        let ws_url = build_ws_url_from_bridge(&peer.endpoint_url, &room_id)?;

        let conn_gen = self.next_generation();
        let abort_slot = Arc::new(WinHttpAbortSlot::new());
        let ws = Arc::new(NativeWebSocket::connect_with_abort(
            &ws_url,
            10_000,
            Some(&abort_slot),
        )?);
        let stop_flag = Arc::new(AtomicBool::new(false));
        let (tx, rx) = mpsc::channel::<TunnelOutbound>();

        let handle = Arc::new(LiveTransportHandle {
            generation: conn_gen,
            stop_flag: Arc::clone(&stop_flag),
            abort_slot: Arc::clone(&abort_slot),
            kind: SyncTransportKind::CloudflareWs,
            peer_id: peer.id.clone(),
            peer_name: peer.name.clone(),
            key_scope: peer.key_scope.clone(),
            endpoint_url: peer.endpoint_url.clone(),
            auth_token: Mutex::new(Some("e2ee-tunnel".to_owned())),
            lan_cookie: Mutex::new(None),
            lan_pin: None,
            ws_tx: Some(tx.clone()),
            worker_thread: Mutex::new(None),
            aux_thread: Mutex::new(None),
        });

        let pending_map: TunnelWaiterMap = Arc::new(Mutex::new(HashMap::new()));

        // Reader thread receives encrypted tunnel frames (`res`, `sse`, `peer_status`, `pong`).
        let ws_reader = Arc::clone(&ws);
        let stop_reader = Arc::clone(&stop_flag);
        let pending_reader = Arc::clone(&pending_map);
        let key_reader = key_32.clone();
        let room_reader = room_id.clone();
        let mgr_reader = Arc::clone(self);
        let st_reader = Arc::clone(storage);
        let pname_reader = peer.name.clone();
        let pid_reader = peer.id.clone();
        let app_reader = app.clone();
        let tx_shutdown_signal = tx;

        let reader_jh = thread::Builder::new()
            .name("panom-ws-read".to_owned())
            .spawn(move || {
                let mut close_reason = "Cloudflare tünel bağlantısı kapandı".to_owned();
                while !stop_reader.load(Ordering::Acquire) {
                    match ws_reader.recv_text() {
                        Ok(Some(raw)) => match open_tunnel_wire_frame(&key_reader, &room_reader, &raw) {
                            Ok(Some(DecodedTunnelFrame::PeerStatus {
                                hosts,
                                host_offline,
                                ..
                            })) => {
                                mgr_reader.hosts_online.store(hosts, Ordering::Release);
                                if hosts > 0 {
                                    mgr_reader.set_status(
                                        TransportStatus::ConnectedCloud,
                                        None,
                                        app_reader.as_ref(),
                                    );
                                } else if host_offline && hosts == 0 {
                                    mgr_reader.set_status(
                                        TransportStatus::Connecting,
                                        Some("Telefon köprüsü odada bekleniyor (HOST_OFFLINE)".to_owned()),
                                        app_reader.as_ref(),
                                    );
                                    let mut pg = pending_reader
                                        .lock()
                                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                                    for (_, ch) in pg.drain() {
                                        let _ = ch.send(Err(PanomError::Sync(
                                            "Telefon köprüsü çevrimdışı (HOST_OFFLINE)".to_owned(),
                                        )));
                                    }
                                }
                                if let Some(ref a) = app_reader
                                    && !a.webview_windows().is_empty()
                                {
                                    let _ = a.emit("panom://sync-updated", ());
                                }
                            }
                            Ok(Some(DecodedTunnelFrame::Decrypted { payload_json, .. })) => {
                                if let Ok(inner) = serde_json::from_str::<serde_json::Value>(&payload_json) {
                                    let t = inner
                                        .get("t")
                                        .and_then(serde_json::Value::as_str)
                                        .unwrap_or("");
                                    if t == "res"
                                        && let Some(id) = inner.get("id").and_then(serde_json::Value::as_str)
                                    {
                                        let st_code = u16::try_from(
                                            inner
                                                .get("st")
                                                .and_then(serde_json::Value::as_u64)
                                                .unwrap_or(500),
                                        )
                                        .unwrap_or(500);
                                        let body_str = inner
                                            .get("body")
                                            .and_then(serde_json::Value::as_str)
                                            .unwrap_or("{}")
                                            .to_owned();
                                        let waiter = pending_reader
                                            .lock()
                                            .unwrap_or_else(std::sync::PoisonError::into_inner)
                                            .remove(id);
                                        if let Some(ch) = waiter {
                                            let _ = ch.send(Ok((st_code, body_str)));
                                        }
                                    } else if t == "sse"
                                        && let Some(ev) = inner.get("ev").and_then(serde_json::Value::as_str)
                                    {
                                        let d = inner
                                            .get("d")
                                            .and_then(serde_json::Value::as_str)
                                            .unwrap_or("{}");
                                        mgr_reader.handle_incoming_sse_event(
                                            &pname_reader,
                                            ev,
                                            d,
                                            Some(st_reader.as_ref()),
                                            app_reader.as_ref(),
                                        );
                                    }
                                }
                            }
                            Ok(Some(DecodedTunnelFrame::Pong) | None) | Err(_) => {}
                        },
                        Ok(None) => {
                            "Cloudflare tüneli uzak uç tarafından kapatıldı"
                                .clone_into(&mut close_reason);
                            break;
                        }
                        Err(e) => {
                            close_reason = format!("Cloudflare tünel okuma hatası: {e}");
                            break;
                        }
                    }
                }
                let unexpected = !stop_reader.swap(true, Ordering::AcqRel);
                let _ = tx_shutdown_signal.send(TunnelOutbound::Shutdown);
                if unexpected && !mgr_reader.status.lock().map_or(true, |g| *g == TransportStatus::Disconnected) {
                    mgr_reader.hosts_online.store(0, Ordering::Release);
                    let auto_recon = mgr_reader.config.lock().is_ok_and(|c| c.auto_reconnect);
                    if auto_recon && mgr_reader.connection_gen.load(Ordering::Acquire) == conn_gen {
                        mgr_reader.set_status(
                            TransportStatus::Reconnecting,
                            Some(format!("{close_reason}, yeniden deneniyor")),
                            app_reader.as_ref(),
                        );
                        mgr_reader.spawn_reconnect_loop(conn_gen, pid_reader, st_reader, app_reader);
                    } else {
                        mgr_reader.set_status(
                            TransportStatus::Error,
                            Some(close_reason),
                            app_reader.as_ref(),
                        );
                    }
                }
            })
            .map_err(|e| PanomError::Sync(format!("WS okuma thread açılamadı: {e}")))?;

        // Writer + 25s ping hibernation keepalive thread
        let ws_writer = Arc::clone(&ws);
        let stop_writer = Arc::clone(&stop_flag);
        let pending_writer = Arc::clone(&pending_map);
        let key_writer = key_32;
        let room_writer = room_id;

        let writer_jh = thread::Builder::new()
            .name("panom-ws-write".to_owned())
            .spawn(move || {
                loop {
                    if stop_writer.load(Ordering::Acquire) {
                        break;
                    }
                    match rx.recv_timeout(Duration::from_secs(25)) {
                        Ok(TunnelOutbound::Shutdown)
                        | Err(mpsc::RecvTimeoutError::Disconnected) => break,
                        Ok(TunnelOutbound::Rpc {
                            method,
                            path,
                            body,
                            reply,
                        }) => {
                            let req_id = uuid::Uuid::now_v7().simple().to_string();
                            let mut req_obj = serde_json::json!({
                                "t": "req",
                                "id": req_id,
                                "m": method,
                                "p": path,
                                "h": {
                                    "content-type": "application/json",
                                    "x-lan-client": "portal",
                                    "user-agent": "PanomWindows/1.0"
                                }
                            });
                            if let Some(b) = body
                                && let Some(map) = req_obj.as_object_mut()
                            {
                                map.insert("body".to_owned(), serde_json::Value::String(b));
                            }
                            let inner_str = req_obj.to_string();
                            match seal_tunnel_wire_frame(&key_writer, &room_writer, &inner_str, None)
                            {
                                Ok(wire) => {
                                    pending_writer
                                        .lock()
                                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                                        .insert(req_id.clone(), reply);
                                    if let Err(send_err) = ws_writer.send_text(&wire) {
                                        let removed = pending_writer
                                            .lock()
                                            .unwrap_or_else(std::sync::PoisonError::into_inner)
                                            .remove(&req_id);
                                        if let Some(ch) = removed {
                                            let _ = ch.send(Err(send_err));
                                        }
                                    }
                                }
                                Err(err) => {
                                    let _ = reply.send(Err(err));
                                }
                            }
                        }
                        Err(mpsc::RecvTimeoutError::Timeout) => {
                            if ws_writer.send_text("{\"type\":\"ping\"}").is_err() {
                                break;
                            }
                        }
                    }
                }
                ws_writer.close();
            })
            .map_err(|e| PanomError::Sync(format!("WS yazma thread açılamadı: {e}")))?;

        if let Ok(mut wg) = handle.worker_thread.lock() {
            *wg = Some(writer_jh);
        }
        if let Ok(mut ag) = handle.aux_thread.lock() {
            *ag = Some(reader_jh);
        }
        if let Ok(mut ah) = self.active_handle.lock() {
            *ah = Some(Arc::clone(&handle));
        }

        self.hosts_online.store(0, Ordering::Release);
        self.set_status(
            TransportStatus::Connecting,
            Some("Bulut odasında telefon bağlantısı bekleniyor…".to_owned()),
            app.as_ref(),
        );
        let _ = storage.update_peer_last_seen(&peer.id, Some("e2ee-tunnel"));

        // Perform magic auth, initial clipboard pull & oplog flush asynchronously without blocking UI thread
        let mgr_init = Arc::clone(self);
        let h_init = Arc::clone(&handle);
        let st_init = Arc::clone(storage);
        let pname = peer.name.clone();
        let app_init = app;
        thread::Builder::new()
            .name("panom-ws-init".to_owned())
            .spawn(move || {
                let _ = dispatch_tunnel_rpc(&h_init, "POST", "/api/auth/magic", Some("{}".to_owned()));
                if let Ok((st, raw_clip)) =
                    dispatch_tunnel_rpc(&h_init, "GET", "/api/live-clipboard", None)
                    && st < 300
                    && let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw_clip)
                    && let Some(txt) = val.get("text").and_then(serde_json::Value::as_str)
                    && !txt.is_empty()
                {
                    let src = val
                        .get("sourceApp")
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or("Android")
                        .to_owned();
                    let ts = val
                        .get("timestamp")
                        .and_then(serde_json::Value::as_i64)
                        .unwrap_or_else(now_ms_i64);
                    let nid = val.get("noteId").and_then(serde_json::Value::as_i64);
                    mgr_init.record_incoming_clipboard(
                        txt.to_owned(),
                        src,
                        pname,
                        ts,
                        nid,
                        false,
                        app_init.as_ref(),
                    );
                }
                let _ = mgr_init.flush_pending_oplog(&st_init, app_init.as_ref());
            })
            .ok();

        Ok(self.telemetry(Some(storage)))
    }

    pub fn push_to_phone(
        &self,
        text: &str,
        save_as_note: bool,
        title: Option<&str>,
        storage: Option<&StorageEngine>,
        app: Option<&tauri::AppHandle>,
    ) -> PanomResult<SyncTelemetrySnapshot> {
        if text.trim().is_empty() {
            return Err(PanomError::Config(
                "Telefona gönderilecek metin boş olamaz.".to_owned(),
            ));
        }
        let handle = self
            .active_handle
            .lock()
            .ok()
            .and_then(|g| g.clone())
            .ok_or_else(|| {
                PanomError::Sync(
                    "Bağlı Android Panom cihazı yok. Önce Stüdyo'dan eşleştirip bağlanın."
                        .to_owned(),
                )
            })?;

        self.anti_echo.record_text(text);
        match handle.kind {
            SyncTransportKind::LanPortal => {
                let body = serde_json::json!({
                    "text": text,
                    "saveAsNote": save_as_note,
                    "title": title.unwrap_or(""),
                })
                .to_string();
                let resp = lan_portal_http_json(&handle, "POST", "/api/phone-clipboard", Some(&body))?;
                if resp.get("ok").and_then(serde_json::Value::as_bool) == Some(false) {
                    return Err(PanomError::Sync(
                        "Telefon panosu yazmayı reddetti (ok=false)".to_owned(),
                    ));
                }
            }
            SyncTransportKind::LanMesh => push_lan_mesh_copy(&handle, text)?,
            SyncTransportKind::CloudflareWs => {
                let body = serde_json::json!({
                    "text": text,
                    "saveAsNote": save_as_note,
                    "title": title.unwrap_or(""),
                })
                .to_string();
                let (st, raw) =
                    dispatch_tunnel_rpc(&handle, "POST", "/api/phone-clipboard", Some(body))?;
                if st >= 400 {
                    return Err(PanomError::Sync(format!(
                        "Tünel telefona gönderim hatası (HTTP {st}): {raw}"
                    )));
                }
                if let Ok(jv) = serde_json::from_str::<serde_json::Value>(&raw)
                    && jv.get("ok").and_then(serde_json::Value::as_bool) == Some(false)
                {
                    return Err(PanomError::Sync(
                        "Tünel telefon panosu yazmayı reddetti (ok=false)".to_owned(),
                    ));
                }
            }
        }
        self.sent_clipboard_count.fetch_add(1, Ordering::AcqRel);
        self.last_sync_at_ms.store(now_ms_i64(), Ordering::Release);
        if let Some(a) = app
            && !a.webview_windows().is_empty()
        {
            let _ = a.emit("panom://sync-updated", ());
        }
        Ok(self.telemetry(storage))
    }

    pub fn send_phone_action(
        &self,
        action_type: &str,
        value: &str,
    ) -> PanomResult<()> {
        let handle = self
            .active_handle
            .lock()
            .ok()
            .and_then(|g| g.clone())
            .ok_or_else(|| {
                PanomError::Sync("Bağlı Android Panom cihazı yok.".to_owned())
            })?;
        let body = serde_json::json!({
            "type": action_type,
            "value": value,
        })
        .to_string();
        match handle.kind {
            SyncTransportKind::LanPortal => {
                let _ = lan_portal_http_json(&handle, "POST", "/api/phone/open-action", Some(&body))?;
                Ok(())
            }
            SyncTransportKind::CloudflareWs => {
                let (st, raw) =
                    dispatch_tunnel_rpc(&handle, "POST", "/api/phone/open-action", Some(body))?;
                if st >= 400 {
                    return Err(PanomError::Sync(format!(
                        "Telefon eylemi başarısız (HTTP {st}): {raw}"
                    )));
                }
                Ok(())
            }
            SyncTransportKind::LanMesh => Err(PanomError::Config(
                "Telefon eylemi (Arama/URL/Çaldır) 8443 LanPortal veya E2EE Bulut gerektirir."
                    .to_owned(),
            )),
        }
    }

    #[allow(clippy::too_many_lines)]
    pub fn fetch_remote_state(&self, local_vault_unlocked: bool) -> PanomResult<RemotePortalState> {
        let handle = self
            .active_handle
            .lock()
            .ok()
            .and_then(|g| g.clone())
            .ok_or_else(|| {
                PanomError::Sync("Bağlı Android Panom cihazı yok.".to_owned())
            })?;
        let raw_val = match handle.kind {
            SyncTransportKind::LanPortal => {
                lan_portal_http_json(&handle, "GET", "/api/state", None)?
            }
            SyncTransportKind::CloudflareWs => {
                let (st, raw) = dispatch_tunnel_rpc(&handle, "GET", "/api/state", None)?;
                if st >= 400 {
                    return Err(PanomError::Sync(format!("Uzak durum HTTP {st}: {raw}")));
                }
                serde_json::from_str(&raw)
                    .map_err(|e| PanomError::Sync(format!("Uzak JSON ayrıştırma hatası: {e}")))?
            }
            SyncTransportKind::LanMesh => return Ok(RemotePortalState::default()),
        };

        let remote_vault = raw_val
            .get("vaultUnlocked")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false);
        self.remote_vault_unlocked
            .store(remote_vault, Ordering::Release);

        let cats: Vec<RemoteCategoryItem> = raw_val
            .get("categories")
            .and_then(serde_json::Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(|c| {
                        Some(RemoteCategoryItem {
                            id: c.get("id")?.as_i64()?,
                            name: c.get("name")?.as_str()?.to_owned(),
                            is_locked: c
                                .get("isLocked")
                                .and_then(serde_json::Value::as_bool)
                                .unwrap_or(false),
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();

        let notes: Vec<RemoteNoteItem> = raw_val
            .get("notes")
            .and_then(serde_json::Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(|n| {
                        let is_vault = n
                            .get("isVault")
                            .and_then(serde_json::Value::as_bool)
                            .unwrap_or(false);
                        let is_cat_locked = n
                            .get("isCategoryLocked")
                            .and_then(serde_json::Value::as_bool)
                            .unwrap_or(false);
                        let raw_locked = n
                            .get("locked")
                            .and_then(serde_json::Value::as_bool)
                            .unwrap_or(false);
                        let effective_locked = raw_locked || ((is_vault || is_cat_locked) && !local_vault_unlocked);
                        Some(RemoteNoteItem {
                            id: n.get("id")?.as_i64()?,
                            title: n
                                .get("title")
                                .and_then(serde_json::Value::as_str)
                                .unwrap_or("")
                                .to_owned(),
                            body: if effective_locked {
                                String::new()
                            } else {
                                n.get("body")
                                    .and_then(serde_json::Value::as_str)
                                    .unwrap_or("")
                                    .to_owned()
                            },
                            category_id: n
                                .get("categoryId")
                                .and_then(serde_json::Value::as_i64)
                                .unwrap_or(1),
                            category_name: n
                                .get("categoryName")
                                .and_then(serde_json::Value::as_str)
                                .unwrap_or("")
                                .to_owned(),
                            workspace_id: n
                                .get("workspaceId")
                                .and_then(serde_json::Value::as_str)
                                .unwrap_or("default")
                                .to_owned(),
                            is_pinned: n
                                .get("isPinned")
                                .and_then(serde_json::Value::as_bool)
                                .unwrap_or(false),
                            is_favorite: n
                                .get("isFavorite")
                                .and_then(serde_json::Value::as_bool)
                                .unwrap_or(false),
                            is_vault: is_vault || is_cat_locked,
                            locked: effective_locked,
                            is_deleted: n
                                .get("isDeleted")
                                .and_then(serde_json::Value::as_bool)
                                .unwrap_or(false),
                            updated_at: n
                                .get("updatedDateTime")
                                .and_then(serde_json::Value::as_i64)
                                .unwrap_or(0),
                            source_app_name: n
                                .get("sourceAppName")
                                .and_then(serde_json::Value::as_str)
                                .unwrap_or("")
                                .to_owned(),
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();

        Ok(RemotePortalState {
            notes,
            categories: cats,
            vault_unlocked: remote_vault,
            remaining_seconds: raw_val
                .get("remainingSeconds")
                .and_then(serde_json::Value::as_i64)
                .unwrap_or(0),
            client_ip: raw_val
                .get("clientIp")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("")
                .to_owned(),
            active_sse_clients: usize::try_from(
                raw_val
                    .get("activeSseClients")
                    .and_then(serde_json::Value::as_u64)
                    .unwrap_or(0),
            )
            .unwrap_or(0),
        })
    }

    pub fn unlock_remote_vault(
        &self,
        pin: &str,
        app: Option<&tauri::AppHandle>,
    ) -> PanomResult<bool> {
        let handle = self
            .active_handle
            .lock()
            .ok()
            .and_then(|g| g.clone())
            .ok_or_else(|| PanomError::Sync("Bağlı Android Panom cihazı yok.".to_owned()))?;
        let body = serde_json::json!({ "password": pin, "pin": pin }).to_string();
        let val = match handle.kind {
            SyncTransportKind::LanPortal => {
                lan_portal_http_json(&handle, "POST", "/api/vault/unlock", Some(&body))?
            }
            SyncTransportKind::CloudflareWs => {
                let (st, raw) =
                    dispatch_tunnel_rpc(&handle, "POST", "/api/vault/unlock", Some(body))?;
                if st >= 400 {
                    return Err(PanomError::Sync(format!(
                        "Uzak kasa kilidi açılamadı (HTTP {st}): {raw}"
                    )));
                }
                serde_json::from_str(&raw).unwrap_or_default()
            }
            SyncTransportKind::LanMesh => {
                return Err(PanomError::Config(
                    "Uzak kasa kilidi 8443 LanPortal veya E2EE Bulut gerektirir.".to_owned(),
                ));
            }
        };
        let unlocked = val
            .get("vaultUnlocked")
            .or_else(|| val.get("ok"))
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(true);
        self.remote_vault_unlocked.store(unlocked, Ordering::Release);
        if let Some(a) = app
            && !a.webview_windows().is_empty()
        {
            let _ = a.emit("panom://sync-updated", ());
        }
        Ok(unlocked)
    }

    pub fn fetch_remote_queue(&self) -> PanomResult<Vec<String>> {
        let handle = self
            .active_handle
            .lock()
            .ok()
            .and_then(|g| g.clone())
            .ok_or_else(|| PanomError::Sync("Bağlı Android Panom cihazı yok.".to_owned()))?;
        let val = match handle.kind {
            SyncTransportKind::LanPortal => lan_portal_http_json(&handle, "GET", "/api/queue", None)?,
            SyncTransportKind::CloudflareWs => {
                let (st, raw) = dispatch_tunnel_rpc(&handle, "GET", "/api/queue", None)?;
                if st >= 400 {
                    return Err(PanomError::Sync(format!(
                        "Uzak kuyruk alınamadı (HTTP {st}): {raw}"
                    )));
                }
                serde_json::from_str(&raw).unwrap_or_default()
            }
            SyncTransportKind::LanMesh => return Ok(Vec::new()),
        };
        let has_numeric_ids = val
            .get("ids")
            .and_then(serde_json::Value::as_array)
            .is_some_and(|a| a.iter().any(serde_json::Value::is_i64));
        let remote_notes = if has_numeric_ids {
            self.fetch_remote_state(false)
                .map(|st| st.notes)
                .unwrap_or_default()
        } else {
            Vec::new()
        };
        let items = val
            .get("items")
            .or_else(|| val.get("queue"))
            .or_else(|| val.get("texts"))
            .or_else(|| val.get("ids"))
            .and_then(serde_json::Value::as_array)
            .or_else(|| val.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|v| {
                        v.as_str()
                            .map(ToOwned::to_owned)
                            .or_else(|| {
                                v.get("text")
                                    .and_then(serde_json::Value::as_str)
                                    .map(ToOwned::to_owned)
                            })
                            .or_else(|| {
                                v.as_i64().map(|id| {
                                    if let Some(note) = remote_notes.iter().find(|n| n.id == id) {
                                        if note.locked {
                                            format!("🔒 Kilitli Not #{id}")
                                        } else if !note.body.trim().is_empty() {
                                            format!(
                                                "{} — {}",
                                                if note.title.trim().is_empty() {
                                                    "Not"
                                                } else {
                                                    note.title.trim()
                                                },
                                                note.body.trim()
                                            )
                                        } else if !note.title.trim().is_empty() {
                                            note.title.trim().to_owned()
                                        } else {
                                            format!("Not #{id}")
                                        }
                                    } else {
                                        format!("Not #{id}")
                                    }
                                })
                            })
                    })
                    .collect()
            })
            .unwrap_or_default();
        Ok(items)
    }

    pub fn push_queue_to_phone(&self, texts: &[String]) -> PanomResult<()> {
        let handle = self
            .active_handle
            .lock()
            .ok()
            .and_then(|g| g.clone())
            .ok_or_else(|| PanomError::Sync("Bağlı Android Panom cihazı yok.".to_owned()))?;
        let body = serde_json::json!({
            "texts": texts,
            "mode": "FIFO",
        })
        .to_string();
        match handle.kind {
            SyncTransportKind::LanPortal => {
                let _ = lan_portal_http_json(&handle, "POST", "/api/queue", Some(&body))?;
                Ok(())
            }
            SyncTransportKind::CloudflareWs => {
                let (st, raw) = dispatch_tunnel_rpc(&handle, "POST", "/api/queue", Some(body))?;
                if st >= 400 {
                    return Err(PanomError::Sync(format!(
                        "Uzak kuyruk gönderilemedi (HTTP {st}): {raw}"
                    )));
                }
                Ok(())
            }
            SyncTransportKind::LanMesh => Err(PanomError::Config(
                "Kuyruk eşleştirme 8443 LanPortal veya E2EE Bulut gerektirir.".to_owned(),
            )),
        }
    }
}

impl SyncTransport for SyncManager {
    fn kind(&self) -> SyncTransportKind {
        self.active_handle
            .lock()
            .ok()
            .and_then(|g| g.as_ref().map(|h| h.kind))
            .unwrap_or(SyncTransportKind::LanPortal)
    }

    fn status(&self) -> TransportStatus {
        self.status
            .lock()
            .map_or(TransportStatus::Disconnected, |g| *g)
    }

    fn send_envelope(&self, env: SyncEnvelope) -> impl Future<Output = PanomResult<serde_json::Value>> {
        let res = (|| match env {
            SyncEnvelope::ClipboardPush {
                text,
                save_as_note,
                title,
            } => {
                let tel = self.push_to_phone(&text, save_as_note, title.as_deref(), None, None)?;
                serde_json::to_value(tel).map_err(|e| PanomError::Sync(e.to_string()))
            }
            SyncEnvelope::PhoneOpenAction { action_type, value } => {
                self.send_phone_action(&action_type, &value)?;
                Ok(serde_json::json!({ "ok": true }))
            }
            SyncEnvelope::NoteCreate {
                title,
                body,
                category_id,
            } => {
                let handle = self
                    .active_handle
                    .lock()
                    .ok()
                    .and_then(|g| g.clone())
                    .ok_or_else(|| PanomError::Sync("Bağlı Android Panom cihazı yok.".to_owned()))?;
                let req_body = serde_json::json!({
                    "title": title,
                    "body": body,
                    "categoryId": category_id,
                })
                .to_string();
                match handle.kind {
                    SyncTransportKind::LanPortal => {
                        lan_portal_http_json(&handle, "POST", "/api/notes", Some(&req_body))
                    }
                    SyncTransportKind::CloudflareWs => {
                        let (st, raw) =
                            dispatch_tunnel_rpc(&handle, "POST", "/api/notes", Some(req_body))?;
                        if st >= 400 {
                            return Err(PanomError::Sync(format!(
                                "Not oluşturma hatası (HTTP {st}): {raw}"
                            )));
                        }
                        Ok(serde_json::from_str(&raw)
                            .unwrap_or_else(|_| serde_json::json!({ "ok": true })))
                    }
                    SyncTransportKind::LanMesh => Err(PanomError::Config(
                        "Not gönderimi 8443 LanPortal veya E2EE Bulut gerektirir.".to_owned(),
                    )),
                }
            }
            SyncEnvelope::QueueUpdate { texts, .. } => {
                self.push_queue_to_phone(&texts)?;
                Ok(serde_json::json!({ "ok": true }))
            }
            SyncEnvelope::Heartbeat => Ok(serde_json::json!({ "ok": true })),
        })();
        std::future::ready(res)
    }

    fn disconnect(&self) -> impl Future<Output = PanomResult<()>> {
        Self::disconnect(self);
        std::future::ready(Ok(()))
    }
}

fn push_lan_mesh_copy(handle: &LiveTransportHandle, text: &str) -> PanomResult<()> {
    let url = format!("{}/copy", handle.endpoint_url);
    let body = serde_json::json!({ "text": text }).to_string();
    let tok = handle
        .auth_token
        .lock()
        .ok()
        .and_then(|g| g.clone())
        .unwrap_or_default();
    let auth_hdr = format!("Bearer {tok}");
    let mut resp = http_request(
        "POST",
        &url,
        &[
            ("Content-Type", "application/json"),
            ("Authorization", auth_hdr.as_str()),
        ],
        Some(body.as_bytes()),
        5_000,
    )?;
    if (resp.status == 401 || resp.status == 403)
        && let Some(ref pin) = handle.lan_pin
    {
        let auth_url = format!("{}/auth", handle.endpoint_url);
        let auth_body = serde_json::json!({ "pin": pin }).to_string();
        if let Ok(ar) = http_request(
            "POST",
            &auth_url,
            &[("Content-Type", "application/json")],
            Some(auth_body.as_bytes()),
            4_000,
        ) && ar.status < 400
            && let Ok(av) = serde_json::from_slice::<serde_json::Value>(&ar.body)
            && let Some(new_tok) = av.get("token").and_then(serde_json::Value::as_str)
        {
            if let Ok(mut tg) = handle.auth_token.lock() {
                *tg = Some(new_tok.to_owned());
            }
            let new_hdr = format!("Bearer {new_tok}");
            resp = http_request(
                "POST",
                &url,
                &[
                    ("Content-Type", "application/json"),
                    ("Authorization", new_hdr.as_str()),
                ],
                Some(body.as_bytes()),
                5_000,
            )?;
        }
    }
    if resp.status >= 400 {
        return Err(PanomError::Sync(format!(
            "8765 gönderim hatası HTTP {}",
            resp.status
        )));
    }
    if let Ok(jv) = serde_json::from_slice::<serde_json::Value>(&resp.body)
        && jv.get("ok").and_then(serde_json::Value::as_bool) == Some(false)
    {
        return Err(PanomError::Sync(
            "8765 telefon panosu yazmayı reddetti (ok=false)".to_owned(),
        ));
    }
    Ok(())
}

fn authenticate_lan_portal(
    base: &str,
    pin: &str,
) -> PanomResult<(Option<String>, Option<String>)> {
    let auth_url = format!("{base}/api/auth/pin");
    let payload = serde_json::json!({ "pin": pin }).to_string();
    let resp = http_request(
        "POST",
        &auth_url,
        &[
            ("Content-Type", "application/json"),
            ("X-Lan-Client", "portal"),
        ],
        Some(payload.as_bytes()),
        4_500,
    )?;
    if resp.status >= 400 {
        let err_txt = String::from_utf8_lossy(&resp.body);
        return Err(PanomError::Sync(format!(
            "Android PIN doğrulama reddedildi (HTTP {}): {err_txt}",
            resp.status
        )));
    }
    let cookie = extract_lan_sid_cookie(resp.set_cookie.as_deref());
    let body_json: serde_json::Value = serde_json::from_slice(&resp.body).unwrap_or_default();
    let bearer = body_json
        .get("token")
        .and_then(serde_json::Value::as_str)
        .map(ToOwned::to_owned);
    Ok((cookie, bearer))
}

fn lan_portal_http_json(
    handle: &LiveTransportHandle,
    method: &str,
    path: &str,
    body_json: Option<&str>,
) -> PanomResult<serde_json::Value> {
    let url = format!("{}{path}", handle.endpoint_url);
    let cookie_val = handle.lan_cookie.lock().ok().and_then(|g| g.clone());
    let bearer_val = handle.auth_token.lock().ok().and_then(|g| g.clone());

    let mut hdr_owned: Vec<(&str, String)> = vec![
        ("Content-Type", "application/json".to_owned()),
        ("X-Lan-Client", "portal".to_owned()),
    ];
    if let Some(c) = cookie_val {
        hdr_owned.push(("Cookie", format!("lan_sid={c}")));
    }
    if let Some(b) = bearer_val {
        hdr_owned.push(("Authorization", format!("Bearer {b}")));
    }
    let hdr_refs: Vec<(&str, &str)> = hdr_owned.iter().map(|(k, v)| (*k, v.as_str())).collect();
    let resp = http_request(
        method,
        &url,
        &hdr_refs,
        body_json.map(str::as_bytes),
        6_000,
    )?;
    if resp.status >= 400 {
        let txt = String::from_utf8_lossy(&resp.body);
        return Err(PanomError::Sync(format!(
            "LAN Portal HTTP {}: {txt}",
            resp.status
        )));
    }
    serde_json::from_slice(&resp.body)
        .map_err(|e| PanomError::Sync(format!("LAN JSON ayrıştırma hatası: {e}")))
}

fn dispatch_tunnel_rpc(
    handle: &LiveTransportHandle,
    method: &str,
    path: &str,
    body: Option<String>,
) -> PanomResult<(u16, String)> {
    let tx = handle.ws_tx.as_ref().ok_or_else(|| {
        PanomError::Sync("Cloudflare WS kanalı açık değil".to_owned())
    })?;
    let (reply_tx, reply_rx) = mpsc::channel();
    tx.send(TunnelOutbound::Rpc {
        method: method.to_owned(),
        path: path.to_owned(),
        body,
        reply: reply_tx,
    })
    .map_err(|_| PanomError::Sync("Cloudflare WS yazma işçisi kapandı".to_owned()))?;
    match reply_rx.recv_timeout(Duration::from_millis(DEFAULT_RPC_TIMEOUT_MS)) {
        Ok(res) => res,
        Err(mpsc::RecvTimeoutError::Timeout) => Err(PanomError::Sync(
            "Cloudflare E2EE tünel yanıtı zaman aşımına uğradı".to_owned(),
        )),
        Err(mpsc::RecvTimeoutError::Disconnected) => Err(PanomError::Sync(
            "Cloudflare E2EE tünel yanıt kanalı beklenmedik şekilde kapandı".to_owned(),
        )),
    }
}
