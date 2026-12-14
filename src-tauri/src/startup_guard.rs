use std::fs;
use std::path::{Path, PathBuf};

/// Tracks consecutive unclean startups in `data/startup.lock` so a GPU/WebView2 driver crash
/// automatically switches the next launch into `--disable-gpu` recovery mode.
pub struct StartupGuard {
    lock_file: PathBuf,
}

impl StartupGuard {
    #[must_use]
    pub fn enter(data_dir: &Path) -> (Self, bool) {
        let lock_file = data_dir.join("startup.lock");
        let previous_failures = fs::read_to_string(&lock_file)
            .ok()
            .and_then(|s| s.trim().parse::<u8>().ok())
            .unwrap_or(0);

        let next_count = previous_failures.saturating_add(1);
        let _ = fs::write(&lock_file, next_count.to_string());
        let auto_safe_mode = next_count >= 2;
        (Self { lock_file }, auto_safe_mode)
    }

    pub fn mark_healthy(&self) {
        let _ = fs::remove_file(&self.lock_file);
    }
}

/// Shows a native Win32 error box before exiting if fatal initialization fails (no silent disappearance).
pub fn show_fatal_error_dialog(title: &str, message: &str) {
    #[cfg(target_os = "windows")]
    {
        use windows_sys::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK, MessageBoxW};

        let mut wide_title: Vec<u16> = title.encode_utf16().collect();
        wide_title.push(0);
        let mut wide_msg: Vec<u16> = message.encode_utf16().collect();
        wide_msg.push(0);

        #[allow(unsafe_code)]
        unsafe {
            let _ = MessageBoxW(
                std::ptr::null_mut(),
                wide_msg.as_ptr(),
                wide_title.as_ptr(),
                MB_OK | MB_ICONERROR,
            );
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        eprintln!("{title}: {message}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn consecutive_crashes_enable_safe_mode_and_healthy_boot_clears_it() {
        let tmp = std::env::temp_dir().join(format!("panom_guard_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(&tmp).expect("create temp guard dir");

        let (g1, safe1) = StartupGuard::enter(&tmp);
        assert!(!safe1);
        drop(g1); // Simulated crash without mark_healthy()

        let (g2, safe2) = StartupGuard::enter(&tmp);
        assert!(safe2);
        g2.mark_healthy();

        let (g3, safe3) = StartupGuard::enter(&tmp);
        assert!(!safe3);
        g3.mark_healthy();

        let _ = fs::remove_dir_all(&tmp);
    }
}
