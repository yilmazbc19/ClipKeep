use std::future::Future;

use serde::{Deserialize, Serialize};
use zeroize::{Zeroize, Zeroizing};

use crate::error::PanomResult;
use crate::storage::SyncTransportKind;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TransportStatus {
    #[default]
    Disconnected,
    Connecting,
    ConnectedLan,
    ConnectedCloud,
    Reconnecting,
    Error,
}

#[derive(Debug, Clone)]
pub struct RemoteClipboardPayload {
    pub text: Zeroizing<String>,
    pub source_app: String,
    pub timestamp_ms: i64,
    pub note_id: Option<i64>,
    pub from_peer: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[allow(clippy::struct_excessive_bools)]
pub struct RemoteNoteItem {
    pub id: i64,
    pub title: String,
    pub body: String,
    pub category_id: i64,
    pub category_name: String,
    pub workspace_id: String,
    pub is_pinned: bool,
    pub is_favorite: bool,
    pub is_vault: bool,
    pub locked: bool,
    pub is_deleted: bool,
    pub updated_at: i64,
    pub source_app_name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteCategoryItem {
    pub id: i64,
    pub name: String,
    pub is_locked: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemotePortalState {
    pub notes: Vec<RemoteNoteItem>,
    pub categories: Vec<RemoteCategoryItem>,
    pub vault_unlocked: bool,
    pub remaining_seconds: i64,
    pub client_ip: String,
    pub active_sse_clients: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SyncEnvelope {
    ClipboardPush {
        text: String,
        save_as_note: bool,
        title: Option<String>,
    },
    PhoneOpenAction {
        action_type: String,
        value: String,
    },
    NoteCreate {
        title: String,
        body: String,
        category_id: i64,
    },
    QueueUpdate {
        texts: Vec<String>,
        mode: String,
    },
    Heartbeat,
}

impl Drop for RemoteClipboardPayload {
    fn drop(&mut self) {
        self.text.zeroize();
    }
}

/// Rust 2024 native `SyncTransport` contract (extension point for LAN HTTP/SSE, Cloudflare WS, and future transports)
/// without `#[async_trait]` macro overhead.
pub trait SyncTransport: Send + Sync {
    fn kind(&self) -> SyncTransportKind;
    fn status(&self) -> TransportStatus;
    fn send_envelope(
        &self,
        env: SyncEnvelope,
    ) -> impl Future<Output = PanomResult<serde_json::Value>> + Send + '_;
    fn disconnect(&self) -> impl Future<Output = PanomResult<()>> + Send + '_;
}
