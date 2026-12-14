use std::collections::{HashSet, VecDeque};
use std::sync::Mutex;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct HlcStamp {
    pub physical_ms: u64,
    pub logical: u16,
    pub node_id: String,
}

impl HlcStamp {
    #[must_use]
    pub fn to_wire(&self) -> String {
        format!("{:016}:{:04x}:{}", self.physical_ms, self.logical, self.node_id)
    }

    #[must_use]
    pub fn parse_wire(raw: &str) -> Option<Self> {
        let mut parts = raw.splitn(3, ':');
        let phys_s = parts.next()?;
        let log_s = parts.next()?;
        let node = parts.next()?.trim();
        if node.is_empty() {
            return None;
        }
        let physical_ms = phys_s.parse::<u64>().ok()?;
        let logical = u16::from_str_radix(log_s, 16).ok()?;
        Some(Self {
            physical_ms,
            logical,
            node_id: node.to_owned(),
        })
    }
}

pub struct HlcClock {
    node_id: String,
    state: Mutex<(u64, u16)>,
}

impl HlcClock {
    #[must_use]
    pub fn new(node_id: String) -> Self {
        Self {
            node_id,
            state: Mutex::new((0, 0)),
        }
    }

    #[must_use]
    pub fn node_id(&self) -> &str {
        &self.node_id
    }

    #[must_use]
    pub fn tick(&self, wall_ms: u64) -> HlcStamp {
        let mut g = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let (last_phys, last_log) = *g;
        let next_phys = last_phys.max(wall_ms);
        let next_log = if next_phys == last_phys {
            last_log.saturating_add(1)
        } else {
            0
        };
        *g = (next_phys, next_log);
        HlcStamp {
            physical_ms: next_phys,
            logical: next_log,
            node_id: self.node_id.clone(),
        }
    }

    #[must_use]
    pub fn receive(&self, remote: &HlcStamp, wall_ms: u64) -> HlcStamp {
        let mut g = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let (last_phys, last_log) = *g;
        let max_phys = last_phys.max(remote.physical_ms).max(wall_ms);
        let next_log = if max_phys == last_phys && max_phys == remote.physical_ms {
            last_log.max(remote.logical).saturating_add(1)
        } else if max_phys == last_phys {
            last_log.saturating_add(1)
        } else if max_phys == remote.physical_ms {
            remote.logical.saturating_add(1)
        } else {
            0
        };
        *g = (max_phys, next_log);
        HlcStamp {
            physical_ms: max_phys,
            logical: next_log,
            node_id: self.node_id.clone(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConflictOutcome {
    NoChange,
    AcceptRemote { conflict_backup: Option<String> },
    KeepLocal,
}

/// Deterministic HLC conflict resolver: newer HLC wins while keeping differing local edits as
/// non-destructive `[Çakışma Yedeği]` instead of silently discarding data.
#[must_use]
pub fn resolve_block_conflict(
    local_hlc: Option<&str>,
    local_content: &str,
    remote_hlc: &str,
    remote_content: &str,
    local_dirty_since_sync: bool,
) -> ConflictOutcome {
    if local_content == remote_content {
        return ConflictOutcome::NoChange;
    }
    let Some(r_stamp) = HlcStamp::parse_wire(remote_hlc) else {
        return ConflictOutcome::KeepLocal;
    };
    let Some(l_raw) = local_hlc else {
        let backup = (local_dirty_since_sync && !local_content.trim().is_empty())
            .then(|| local_content.to_owned());
        return ConflictOutcome::AcceptRemote {
            conflict_backup: backup,
        };
    };
    let Some(l_stamp) = HlcStamp::parse_wire(l_raw) else {
        return ConflictOutcome::AcceptRemote {
            conflict_backup: Some(local_content.to_owned()),
        };
    };

    if r_stamp > l_stamp {
        let backup = (local_dirty_since_sync && !local_content.trim().is_empty())
            .then(|| local_content.to_owned());
        ConflictOutcome::AcceptRemote {
            conflict_backup: backup,
        }
    } else {
        ConflictOutcome::KeepLocal
    }
}

/// Bounded anti-echo cache: remembers `[u8; 32]` BLAKE3 hashes of text pushed from phone -> PC
/// (or PC -> phone) so Windows clipboard listener never echoes it back in an infinite loop.
pub struct AntiEchoGuard {
    entries: Mutex<VecDeque<([u8; 32], Instant)>>,
    ttl: Duration,
}

impl Default for AntiEchoGuard {
    fn default() -> Self {
        Self::new(Duration::from_secs(12))
    }
}

impl AntiEchoGuard {
    #[must_use]
    pub const fn new(ttl: Duration) -> Self {
        Self {
            entries: Mutex::new(VecDeque::new()),
            ttl,
        }
    }

    pub fn record_text(&self, text: &str) {
        let hash: [u8; 32] = *blake3::hash(text.as_bytes()).as_bytes();
        let now = Instant::now();
        let mut g = self
            .entries
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        while let Some((_, ts)) = g.front() {
            if now.duration_since(*ts) > self.ttl || g.len() >= 64 {
                g.pop_front();
            } else {
                break;
            }
        }
        g.push_back((hash, now));
    }

    #[must_use]
    pub fn should_suppress_echo(&self, text: &str) -> bool {
        let hash: [u8; 32] = *blake3::hash(text.as_bytes()).as_bytes();
        let now = Instant::now();
        let mut g = self
            .entries
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        while let Some((_, ts)) = g.front() {
            if now.duration_since(*ts) > self.ttl {
                g.pop_front();
            } else {
                break;
            }
        }
        g.iter().any(|(h, _)| *h == hash)
    }

    pub fn clear(&self) {
        if let Ok(mut g) = self.entries.lock() {
            g.clear();
        }
    }
}

/// Replay protection window rejecting duplicate envelope IDs / stale replay packets.
pub struct ReplayWindowGuard {
    seen: Mutex<(VecDeque<String>, HashSet<String>)>,
    max_entries: usize,
}

impl Default for ReplayWindowGuard {
    fn default() -> Self {
        Self::new(512)
    }
}

impl ReplayWindowGuard {
    #[must_use]
    pub fn new(max_entries: usize) -> Self {
        Self {
            seen: Mutex::new((VecDeque::new(), HashSet::new())),
            max_entries: max_entries.max(32),
        }
    }

    #[must_use]
    pub fn accept_once(&self, dedup_key: &str) -> bool {
        if dedup_key.is_empty() {
            return false;
        }
        let mut g = self
            .seen
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if g.1.contains(dedup_key) {
            return false;
        }
        if g.0.len() >= self.max_entries
            && let Some(old) = g.0.pop_front()
        {
            g.1.remove(&old);
        }
        let k = dedup_key.to_owned();
        g.1.insert(k.clone());
        g.0.push_back(k);
        true
    }

    pub fn clear(&self) {
        if let Ok(mut g) = self.seen.lock() {
            g.0.clear();
            g.1.clear();
        }
    }
}
