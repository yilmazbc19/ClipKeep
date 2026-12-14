use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::{Duration, SystemTime};

use regex_lite::Regex;
use tracing_appender::non_blocking::{NonBlocking, WorkerGuard};
use tracing_subscriber::EnvFilter;
use tracing_subscriber::fmt::MakeWriter;

const LOG_RETENTION_DAYS: u64 = 7;
const MAX_LINE_BUFFER_BYTES: usize = 64 * 1024;

/// Redacts sensitive strings (IBAN case-insensitive, cards, TCKN mod-10, Bearer/API keys,
/// emails, secrets, tokens) before any diagnostic or crash line reaches disk.
pub struct PrivacySanitizer {
    rules: Vec<(Regex, &'static str)>,
    eleven_digits: Regex,
}

impl PrivacySanitizer {
    #[must_use]
    pub fn global() -> &'static Self {
        static INSTANCE: OnceLock<PrivacySanitizer> = OnceLock::new();
        INSTANCE.get_or_init(Self::new)
    }

    fn new() -> Self {
        let patterns = [
            // Case-insensitive IBAN (handles `tr33...` and `TR33 0006 ... 26`)
            (
                r"(?i)\b[A-Z]{2}\d{2}(?:\s?[A-Z0-9]{4}){2,7}(?:\s?[A-Z0-9]{1,3})?\b",
                "[IBAN_REDACTED]",
            ),
            (r"\b(?:\d{4}[-\s]?){3}\d{4}\b", "[CARD_REDACTED]"),
            (
                r"\beyJ[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]+\.[A-Za-z0-9_-]*\b",
                "[JWT_REDACTED]",
            ),
            // Authorization / Bearer tokens
            (
                r"(?i)\bBearer\s+[A-Za-z0-9._~+/=-]{8,}",
                "Bearer [TOKEN_REDACTED]",
            ),
            // Unprefixed high-risk API keys (Stripe, GitHub, Google)
            (
                r"\b(?:sk_live_|sk_test_|ghp_|gho_|github_pat_|AIza)[A-Za-z0-9_-]{8,}\b",
                "[APIKEY_REDACTED]",
            ),
            // Key-value secrets including Turkish `şifre` / `ŞİFRE`
            (
                r"(?i)(^|[^A-Za-z0-9_])(password|parola|[şŞ][iİıI]fre|pwd|secret|api[_-]?key|token)\s*[:=]\s*\S+",
                "$1$2=[SECRET_REDACTED]",
            ),
            (
                r"[A-Za-z0-9_.+-]+@[A-Za-z0-9-]+\.[A-Za-z0-9-.]+",
                "[EMAIL_REDACTED]",
            ),
            (
                r"(?:\+90|0)?\s*5\d{2}[-\s]?\d{3}[-\s]?\d{2}[-\s]?\d{2}\b",
                "[PHONE_REDACTED]",
            ),
        ];

        let rules = patterns
            .into_iter()
            .filter_map(|(pat, rep)| Regex::new(pat).ok().map(|re| (re, rep)))
            .collect();

        let eleven_digits = Regex::new(r"\b[1-9]\d{10}\b").expect("valid 11-digit regex");

        Self {
            rules,
            eleven_digits,
        }
    }

    #[must_use]
    pub fn sanitize(&self, input: &str) -> String {
        let mut out = input.to_owned();
        for (re, replacement) in &self.rules {
            out = re.replace_all(&out, *replacement).into_owned();
        }
        out = self
            .eleven_digits
            .replace_all(&out, |caps: &regex_lite::Captures<'_>| {
                let candidate = &caps[0];
                if is_valid_tckn(candidate) {
                    "[TCKN_REDACTED]".to_owned()
                } else {
                    candidate.to_owned()
                }
            })
            .into_owned();
        out
    }
}

/// Validates Turkish Republic Identity Number (TCKN) checksum rules to avoid redacting timestamps/IDs.
#[must_use]
pub fn is_valid_tckn(s: &str) -> bool {
    let bytes = s.as_bytes();
    if bytes.len() != 11 || bytes[0] == b'0' || !bytes.iter().all(u8::is_ascii_digit) {
        return false;
    }
    let digits: Vec<i32> = bytes.iter().map(|b| i32::from(b - b'0')).collect();
    let odd_sum = digits[0] + digits[2] + digits[4] + digits[6] + digits[8];
    let even_sum = digits[1] + digits[3] + digits[5] + digits[7];
    let d10 = (odd_sum * 7 - even_sum).rem_euclid(10);
    if d10 != digits[9] {
        return false;
    }
    let first10: i32 = digits[..10].iter().sum();
    (first10 % 10) == digits[10]
}

/// Line-buffered `std::io::Write` wrapper that accumulates partial writes until `\n` before
/// running `PrivacySanitizer`, preventing split-chunk secret leaks across multiple `write()` calls.
struct SanitizingWriter<W: io::Write> {
    inner: W,
    pending: Vec<u8>,
}

impl<W: io::Write> SanitizingWriter<W> {
    fn new(inner: W) -> Self {
        Self {
            inner,
            pending: Vec::with_capacity(256),
        }
    }

    fn flush_line_bytes(&mut self, bytes: &[u8]) -> io::Result<()> {
        let text = String::from_utf8_lossy(bytes);
        let clean = PrivacySanitizer::global().sanitize(&text);
        self.inner.write_all(clean.as_bytes())
    }

    fn drain_complete_lines(&mut self) -> io::Result<()> {
        while let Some(pos) = self.pending.iter().position(|&b| b == b'\n') {
            let line: Vec<u8> = self.pending.drain(..=pos).collect();
            self.flush_line_bytes(&line)?;
        }
        if self.pending.len() >= MAX_LINE_BUFFER_BYTES {
            let overflow = std::mem::take(&mut self.pending);
            self.flush_line_bytes(&overflow)?;
        }
        Ok(())
    }

    fn flush_remaining(&mut self) -> io::Result<()> {
        self.drain_complete_lines()?;
        if !self.pending.is_empty() {
            let tail = std::mem::take(&mut self.pending);
            self.flush_line_bytes(&tail)?;
        }
        Ok(())
    }
}

impl<W: io::Write> io::Write for SanitizingWriter<W> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.pending.extend_from_slice(buf);
        self.drain_complete_lines()?;
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.flush_remaining()?;
        self.inner.flush()
    }
}

impl<W: io::Write> Drop for SanitizingWriter<W> {
    fn drop(&mut self) {
        let _ = self.flush_remaining();
    }
}

struct SanitizingMakeWriter {
    inner: NonBlocking,
}

impl<'a> MakeWriter<'a> for SanitizingMakeWriter {
    type Writer = SanitizingWriter<NonBlocking>;

    fn make_writer(&'a self) -> Self::Writer {
        SanitizingWriter::new(self.inner.clone())
    }
}

pub struct LogGuard {
    _guard: WorkerGuard,
}

/// Initializes 7-day rolling structured logs wrapped in line-buffered `PrivacySanitizer`, plus a sanitized panic hook.
pub fn init_logging(logs_dir: &Path) -> LogGuard {
    purge_old_logs(logs_dir, LOG_RETENTION_DAYS);

    let file_appender = tracing_appender::rolling::daily(logs_dir, "panom.log");
    let (non_blocking, guard) = tracing_appender::non_blocking(file_appender);
    let sanitized_writer = SanitizingMakeWriter {
        inner: non_blocking,
    };

    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    let _ = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(sanitized_writer)
        .with_ansi(false)
        .with_target(true)
        .try_init();

    install_sanitized_panic_hook(logs_dir.to_path_buf());
    LogGuard { _guard: guard }
}

fn install_sanitized_panic_hook(logs_dir: PathBuf) {
    let prev = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let raw = format!("PANIC: {info}");
        let clean = PrivacySanitizer::global().sanitize(&raw);
        let crash_path = logs_dir.join("last-crash-sanitized.log");
        let _ = fs::write(crash_path, &clean);
        tracing::error!(crash = %clean, "Sanitized panic recorded");
        prev(info);
    }));
}

fn purge_old_logs(logs_dir: &Path, keep_days: u64) {
    let cutoff = SystemTime::now()
        .checked_sub(Duration::from_secs(keep_days * 24 * 60 * 60))
        .unwrap_or(SystemTime::UNIX_EPOCH);

    let Ok(entries) = fs::read_dir(logs_dir) else {
        return;
    };

    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if let Ok(modified) = meta.modified()
            && modified < cutoff
        {
            let _ = fs::remove_file(path);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use super::*;

    #[test]
    fn sanitizer_redacts_case_insensitive_iban_tokens_and_keys() {
        let samples = "tr330006100519786457841326 | TR33 0006 1005 1978 6457 8413 26 | Bearer eyJhbGciOi.payload | sk_live_abc123456 | AIzaSyDemoKey12345";
        let out = PrivacySanitizer::global().sanitize(samples);
        assert!(!out.contains("tr330006"));
        assert!(!out.contains("TR33 0006"));
        assert!(!out.contains("eyJhbGciOi"));
        assert!(!out.contains("sk_live_abc123456"));
        assert!(!out.contains("AIzaSyDemoKey12345"));
        assert!(out.contains("[IBAN_REDACTED]"));
        assert!(out.contains("Bearer [TOKEN_REDACTED]"));
        assert!(out.contains("[APIKEY_REDACTED]"));
    }

    #[test]
    fn line_buffered_writer_prevents_split_chunk_secret_leaks() {
        let mut sink: Vec<u8> = Vec::new();
        {
            let mut writer = SanitizingWriter::new(&mut sink);
            writer
                .write_all("user log şifre=".as_bytes())
                .expect("chunk 1");
            writer.write_all(b"Gizli123! end\n").expect("chunk 2");
            writer.flush().expect("flush");
        }
        let output = String::from_utf8(sink).expect("utf8 output");
        assert!(!output.contains("Gizli123!"));
        assert!(output.contains("şifre=[SECRET_REDACTED]"));
    }

    #[test]
    fn sanitizer_validates_tckn_checksum() {
        assert!(is_valid_tckn("10000000146"));
        assert!(!is_valid_tckn("12345678901"));
        let mixed = "tckn 10000000146 order 12345678901";
        let out = PrivacySanitizer::global().sanitize(mixed);
        assert_eq!(out, "tckn [TCKN_REDACTED] order 12345678901");
    }

    #[test]
    fn old_logs_are_cleaned_up() {
        let tmp = std::env::temp_dir().join(format!("panom_log_clean_{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(&tmp).expect("create temp dir");
        let file = tmp.join("panom.log.old");
        fs::write(&file, "test").expect("write log fixture");
        purge_old_logs(&tmp, 7);
        assert!(file.exists());
        let _ = fs::remove_dir_all(&tmp);
    }
}
