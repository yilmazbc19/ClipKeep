use std::sync::Mutex;

use serde::Serialize;
use zeroize::Zeroize;

use crate::storage::now_epoch_ms;

pub const STICKY_SESSION_TTL_MS: i64 = 180_000;
pub const STICKY_DONE_GRACE_MS: i64 = 30_000;

#[derive(Debug, Clone)]
struct StickySessionInner {
    note_id: String,
    note_title: String,
    source_process: Option<String>,
    source_hwnd: isize,
    pasted_block_ids: Vec<String>,
    next_block_id: Option<String>,
    total_blocks: usize,
    last_activity_ms: i64,
    all_done_at_ms: Option<i64>,
}

impl Zeroize for StickySessionInner {
    fn zeroize(&mut self) {
        self.note_id.zeroize();
        self.note_title.zeroize();
        if let Some(ref mut p) = self.source_process {
            p.zeroize();
        }
        self.pasted_block_ids.clear();
        self.next_block_id = None;
        self.source_hwnd = 0;
        self.total_blocks = 0;
        self.last_activity_ms = 0;
        self.all_done_at_ms = None;
    }
}

#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Clone, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct StickySessionSnapshot {
    pub active: bool,
    pub note_id: Option<String>,
    pub note_title: Option<String>,
    pub source_process: Option<String>,
    pub source_hwnd: isize,
    pub pasted_block_ids: Vec<String>,
    pub next_block_id: Option<String>,
    pub total_blocks: usize,
    pub remaining_secs: u64,
    pub all_done_grace: bool,
    pub open_everywhere: bool,
    pub should_auto_open_for_context: bool,
}

/// Zero-plaintext-RAM `180s` multi-field continuation session (`Adım 8.5`).
/// Holds ONLY note/block IDs, target HWND anchor, and timestamps — decrypted payloads are NEVER cached here.
#[derive(Default)]
pub struct StickyNoteSessionManager {
    session: Mutex<Option<StickySessionInner>>,
    open_everywhere: Mutex<bool>,
}

impl StickyNoteSessionManager {
    pub fn clear(&self) {
        if let Ok(mut guard) = self.session.lock()
            && let Some(mut s) = guard.take()
        {
            s.zeroize();
        }
    }

    pub fn set_open_everywhere(&self, enabled: bool) {
        if let Ok(mut guard) = self.open_everywhere.lock() {
            *guard = enabled;
        }
    }

    #[must_use]
    pub fn open_everywhere(&self) -> bool {
        self.open_everywhere.lock().is_ok_and(|g| *g)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn start_or_advance(
        &self,
        note_id: &str,
        note_title: &str,
        source_process: Option<&str>,
        source_hwnd: isize,
        pasted_block_id: Option<&str>,
        ordered_block_ids: &[String],
        now_ms: i64,
    ) {
        let single: Vec<String> = pasted_block_id
            .filter(|b| !b.trim().is_empty())
            .map(|b| vec![b.to_owned()])
            .unwrap_or_default();
        self.start_or_advance_many(
            note_id,
            note_title,
            source_process,
            source_hwnd,
            &single,
            ordered_block_ids,
            now_ms,
        );
    }

    #[allow(clippy::too_many_arguments)]
    pub fn start_or_advance_many(
        &self,
        note_id: &str,
        note_title: &str,
        source_process: Option<&str>,
        source_hwnd: isize,
        pasted_block_ids: &[String],
        ordered_block_ids: &[String],
        now_ms: i64,
    ) {
        let mut guard = self
            .session
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut entry = match guard.take() {
            Some(prev) if prev.note_id == note_id && !is_expired(&prev, now_ms) => prev,
            Some(mut prev) => {
                prev.zeroize();
                StickySessionInner {
                    note_id: note_id.to_owned(),
                    note_title: note_title.to_owned(),
                    source_process: source_process.map(str::to_owned),
                    source_hwnd,
                    pasted_block_ids: Vec::new(),
                    next_block_id: None,
                    total_blocks: ordered_block_ids.len(),
                    last_activity_ms: now_ms,
                    all_done_at_ms: None,
                }
            }
            None => StickySessionInner {
                note_id: note_id.to_owned(),
                note_title: note_title.to_owned(),
                source_process: source_process.map(str::to_owned),
                source_hwnd,
                pasted_block_ids: Vec::new(),
                next_block_id: None,
                total_blocks: ordered_block_ids.len(),
                last_activity_ms: now_ms,
                all_done_at_ms: None,
            },
        };

        note_title.clone_into(&mut entry.note_title);
        if source_hwnd != 0 {
            entry.source_hwnd = source_hwnd;
        }
        if let Some(p) = source_process {
            entry.source_process = Some(p.to_owned());
        }
        entry.total_blocks = ordered_block_ids.len();
        entry.last_activity_ms = now_ms;

        for bid in pasted_block_ids {
            if !bid.trim().is_empty() && !entry.pasted_block_ids.iter().any(|x| x == bid) {
                entry.pasted_block_ids.push(bid.to_owned());
            }
        }

        // Next logical un-pasted block appears at #1 for zero-mouse-travel pasting
        let next_unpasted = ordered_block_ids
            .iter()
            .find(|id| !entry.pasted_block_ids.iter().any(|p| p == *id))
            .cloned();
        entry.next_block_id.clone_from(&next_unpasted);
        if ordered_block_ids.len() >= 2 && next_unpasted.is_none() {
            if entry.all_done_at_ms.is_none() {
                entry.all_done_at_ms = Some(now_ms);
            }
        } else {
            entry.all_done_at_ms = None;
        }

        *guard = Some(entry);
    }

    #[must_use]
    pub fn target_hwnd_if_active(&self) -> Option<isize> {
        let now = now_epoch_ms();
        let guard = self.session.lock().ok()?;
        let s = guard.as_ref()?;
        (!is_expired(s, now) && s.source_hwnd != 0).then_some(s.source_hwnd)
    }

    #[must_use]
    pub fn snapshot(
        &self,
        current_hwnd: isize,
        current_process: Option<&str>,
        now_ms: i64,
    ) -> StickySessionSnapshot {
        let open_everywhere = self.open_everywhere();
        let mut guard = self
            .session
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let Some(ref s) = *guard else {
            return StickySessionSnapshot {
                open_everywhere,
                ..StickySessionSnapshot::default()
            };
        };

        if is_expired(s, now_ms) {
            if let Some(mut stale) = guard.take() {
                stale.zeroize();
            }
            return StickySessionSnapshot {
                open_everywhere,
                ..StickySessionSnapshot::default()
            };
        }

        let all_done_grace = s.all_done_at_ms.is_some();
        let remaining_ms = if let Some(done_ms) = s.all_done_at_ms {
            STICKY_DONE_GRACE_MS.saturating_sub(now_ms.saturating_sub(done_ms))
        } else {
            STICKY_SESSION_TTL_MS.saturating_sub(now_ms.saturating_sub(s.last_activity_ms))
        };
        let remaining_secs = u64::try_from((remaining_ms.max(0) + 999) / 1000).unwrap_or(0);

        let same_hwnd = s.source_hwnd != 0 && current_hwnd != 0 && s.source_hwnd == current_hwnd;
        let same_proc = s
            .source_process
            .as_deref()
            .zip(current_process)
            .is_some_and(|(a, b)| a.trim().eq_ignore_ascii_case(b.trim()));
        let should_auto_open = open_everywhere || same_hwnd || same_proc;

        StickySessionSnapshot {
            active: true,
            note_id: Some(s.note_id.clone()),
            note_title: Some(s.note_title.clone()),
            source_process: s.source_process.clone(),
            source_hwnd: s.source_hwnd,
            pasted_block_ids: s.pasted_block_ids.clone(),
            next_block_id: s.next_block_id.clone(),
            total_blocks: s.total_blocks,
            remaining_secs,
            all_done_grace,
            open_everywhere,
            should_auto_open_for_context: should_auto_open,
        }
    }
}

const fn is_expired(s: &StickySessionInner, now_ms: i64) -> bool {
    if let Some(done_ms) = s.all_done_at_ms {
        return now_ms.saturating_sub(done_ms) > STICKY_DONE_GRACE_MS;
    }
    now_ms.saturating_sub(s.last_activity_ms) > STICKY_SESSION_TTL_MS
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sticky_session_8_scenario_gmail_lifecycle_and_win_lock_wipe() {
        let mgr = StickyNoteSessionManager::default();
        let blocks = vec!["blk-email".to_owned(), "blk-pass".to_owned()];
        let t0 = 1_800_000_000_000_i64;

        // 1. User pastes Email in Chrome Gmail -> session starts & recommends Password next
        mgr.start_or_advance(
            "note-gmail",
            "Gmail Giriş",
            Some("chrome.exe"),
            777,
            Some("blk-email"),
            &blocks,
            t0,
        );
        let snap1 = mgr.snapshot(777, Some("chrome.exe"), t0 + 10_000);
        assert!(snap1.active);
        assert!(snap1.should_auto_open_for_context);
        assert_eq!(snap1.next_block_id.as_deref(), Some("blk-pass"));
        assert!(!snap1.all_done_grace);
        assert!(snap1.remaining_secs >= 169 && snap1.remaining_secs <= 170);

        // 2. Switching to WhatsApp shows top resume banner (auto_open == false) unless open_everywhere == true
        let snap_wa = mgr.snapshot(999, Some("whatsapp.exe"), t0 + 20_000);
        assert!(snap_wa.active);
        assert!(!snap_wa.should_auto_open_for_context);
        mgr.set_open_everywhere(true);
        assert!(mgr.snapshot(999, Some("whatsapp.exe"), t0 + 20_000).should_auto_open_for_context);
        mgr.set_open_everywhere(false);

        // 3. Returning to Chrome after 100s stays active cleanly (re-paste extends TTL)
        mgr.start_or_advance(
            "note-gmail",
            "Gmail Giriş",
            Some("chrome.exe"),
            777,
            Some("blk-pass"),
            &blocks,
            t0 + 100_000,
        );
        let snap_done = mgr.snapshot(777, Some("chrome.exe"), t0 + 105_000);
        assert!(snap_done.all_done_grace);
        assert!(snap_done.next_block_id.is_none());
        assert_eq!(snap_done.pasted_block_ids.len(), 2);

        // 4. All-done 30s grace expires cleanly at +31s
        assert!(!mgr.snapshot(777, Some("chrome.exe"), t0 + 131_000).active);

        // 5. Win+L (`clear()`) wipes active session in 0ms
        mgr.start_or_advance(
            "note-gmail",
            "Gmail Giriş",
            Some("chrome.exe"),
            777,
            Some("blk-email"),
            &blocks,
            t0 + 200_000,
        );
        assert!(mgr.snapshot(777, Some("chrome.exe"), t0 + 200_000).active);
        mgr.clear();
        assert!(!mgr.snapshot(777, Some("chrome.exe"), t0 + 200_001).active);
    }
}
