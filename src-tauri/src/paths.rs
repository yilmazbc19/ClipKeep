use std::fs;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use serde::Serialize;

use crate::error::{PanomError, PanomResult};

#[derive(Debug, Clone, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct ExternalDataSourceInfo {
    pub found: bool,
    pub source_mode: String,
    pub source_root: String,
    pub db_path: String,
    pub db_bytes: u64,
    pub modified_at_ms: i64,
    pub latest_backup_path: Option<String>,
}

/// Isolated storage layout for Panom Windows (`%LOCALAPPDATA%\PanomWindows\` or `./data` in portable mode).
#[derive(Debug, Clone)]
pub struct AppPaths {
    pub root_dir: PathBuf,
    pub data_dir: PathBuf,
    pub blobs_dir: PathBuf,
    pub logs_dir: PathBuf,
    pub backups_dir: PathBuf,
    pub webview2_dir: PathBuf,
    pub portable_mode: bool,
}

impl AppPaths {
    /// Resolves the storage root: uses the executable's directory if `portable.flag` exists beside it,
    /// otherwise `%LOCALAPPDATA%\PanomWindows\`.
    pub fn resolve() -> PanomResult<Self> {
        let exe_dir = std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(Path::to_path_buf));

        if let Some(dir) = exe_dir.as_ref()
            && dir.join("portable.flag").exists()
        {
            return Self::from_root(dir.join("PanomData"), true);
        }

        let local_app_data = std::env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .or_else(|| exe_dir.clone())
            .ok_or_else(|| PanomError::Config("LOCALAPPDATA bulunamadı".to_owned()))?;

        Self::from_root(local_app_data.join("PanomWindows"), false)
    }

    pub fn from_root(root_dir: PathBuf, portable_mode: bool) -> PanomResult<Self> {
        let paths = Self {
            data_dir: root_dir.join("data"),
            blobs_dir: root_dir.join("blobs"),
            logs_dir: root_dir.join("logs"),
            backups_dir: root_dir.join("backups"),
            webview2_dir: root_dir.join("webview2"),
            root_dir,
            portable_mode,
        };
        paths.ensure_dirs()?;
        Ok(paths)
    }

    pub fn ensure_dirs(&self) -> PanomResult<()> {
        for dir in [
            &self.root_dir,
            &self.data_dir,
            &self.blobs_dir,
            &self.logs_dir,
            &self.backups_dir,
            &self.webview2_dir,
        ] {
            fs::create_dir_all(dir)?;
        }
        // Restrict NTFS DACL on sensitive DB/blob/backup directories to SYSTEM + current user SID.
        for dir in [&self.data_dir, &self.blobs_dir, &self.backups_dir] {
            harden_sensitive_dir_permissions(dir);
        }
        Ok(())
    }

    #[must_use]
    pub fn db_file(&self) -> PathBuf {
        self.data_dir.join("panom.db")
    }

    #[must_use]
    pub fn detect_external_data_source(&self) -> ExternalDataSourceInfo {
        let exe_dir = std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(Path::to_path_buf));
        let local_app_data = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
        self.detect_external_data_source_with_dirs(exe_dir.as_deref(), local_app_data.as_deref())
    }

    #[must_use]
    pub fn detect_external_data_source_with_dirs(
        &self,
        exe_dir: Option<&Path>,
        local_app_data: Option<&Path>,
    ) -> ExternalDataSourceInfo {
        let (source_mode, candidate_root) = if self.portable_mode {
            let Some(lad) = local_app_data else {
                return ExternalDataSourceInfo::default();
            };
            ("installed", lad.join("PanomWindows"))
        } else {
            let Some(ed) = exe_dir else {
                return ExternalDataSourceInfo::default();
            };
            ("portable", ed.join("PanomData"))
        };

        if candidate_root == self.root_dir {
            return ExternalDataSourceInfo::default();
        }
        let db_path = candidate_root.join("data").join("panom.db");
        let Ok(meta) = fs::metadata(&db_path) else {
            return ExternalDataSourceInfo::default();
        };
        if !meta.is_file() || meta.len() == 0 {
            return ExternalDataSourceInfo::default();
        }
        let modified_at_ms = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .and_then(|d| i64::try_from(d.as_millis()).ok())
            .unwrap_or(0);

        let latest_backup_path = find_latest_panombackup(&candidate_root.join("backups"));

        ExternalDataSourceInfo {
            found: true,
            source_mode: source_mode.to_owned(),
            source_root: candidate_root.to_string_lossy().into_owned(),
            db_path: db_path.to_string_lossy().into_owned(),
            db_bytes: meta.len(),
            modified_at_ms,
            latest_backup_path,
        }
    }
}

fn find_latest_panombackup(dir: &Path) -> Option<String> {
    let entries = fs::read_dir(dir).ok()?;
    let mut best: Option<(i64, PathBuf)> = None;
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let is_bak = path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("panombackup"));
        if !is_bak {
            continue;
        }
        let mtime = entry
            .metadata()
            .ok()
            .and_then(|m| m.modified().ok())
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .and_then(|d| i64::try_from(d.as_millis()).ok())
            .unwrap_or(0);
        if best.as_ref().is_none_or(|(best_t, _)| mtime > *best_t) {
            best = Some((mtime, path));
        }
    }
    best.map(|(_, p)| p.to_string_lossy().into_owned())
}

#[cfg(target_os = "windows")]
#[allow(unsafe_code)]
fn current_user_sid_string() -> Option<String> {
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, LocalFree};
    use windows_sys::Win32::Security::Authorization::ConvertSidToStringSidW;
    use windows_sys::Win32::Security::{GetTokenInformation, TOKEN_QUERY, TOKEN_USER, TokenUser};
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

    unsafe {
        let mut token: HANDLE = std::ptr::null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &raw mut token) == 0 || token.is_null()
        {
            return None;
        }

        let mut needed: u32 = 0;
        let _ = GetTokenInformation(token, TokenUser, std::ptr::null_mut(), 0, &raw mut needed);
        if needed == 0 {
            let _ = CloseHandle(token);
            return None;
        }

        let mut buf = vec![0_u8; needed as usize];
        let ok = GetTokenInformation(
            token,
            TokenUser,
            buf.as_mut_ptr().cast(),
            needed,
            &raw mut needed,
        );
        let _ = CloseHandle(token);
        if ok == 0 {
            return None;
        }

        let token_user = std::ptr::read_unaligned(buf.as_ptr().cast::<TOKEN_USER>());
        let mut sid_wstr: *mut u16 = std::ptr::null_mut();
        if ConvertSidToStringSidW(token_user.User.Sid, &raw mut sid_wstr) == 0
            || sid_wstr.is_null()
        {
            return None;
        }

        let mut len = 0_usize;
        while *sid_wstr.add(len) != 0 {
            len += 1;
        }
        let slice = std::slice::from_raw_parts(sid_wstr, len);
        let result = String::from_utf16_lossy(slice);
        let _ = LocalFree(sid_wstr.cast());
        Some(result)
    }
}

#[cfg(target_os = "windows")]
#[allow(unsafe_code)]
fn harden_sensitive_dir_permissions(dir: &Path) {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Authorization::{
        ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1, SE_FILE_OBJECT,
        SetNamedSecurityInfoW,
    };
    use windows_sys::Win32::Security::{
        ACL, DACL_SECURITY_INFORMATION, GetSecurityDescriptorDacl, PSECURITY_DESCRIPTOR,
        PROTECTED_DACL_SECURITY_INFORMATION,
    };

    let Some(user_sid) = current_user_sid_string() else {
        return;
    };
    let sddl = format!("D:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)(A;OICI;FA;;;{user_sid})");
    let sddl_wide: Vec<u16> = sddl.encode_utf16().chain(std::iter::once(0)).collect();
    let mut path_wide: Vec<u16> = dir
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();

    unsafe {
        let mut sd: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
        if ConvertStringSecurityDescriptorToSecurityDescriptorW(
            sddl_wide.as_ptr(),
            SDDL_REVISION_1,
            &raw mut sd,
            std::ptr::null_mut(),
        ) == 0
            || sd.is_null()
        {
            return;
        }

        let mut dacl_present = 0_i32;
        let mut dacl_defaulted = 0_i32;
        let mut p_dacl: *mut ACL = std::ptr::null_mut();
        if GetSecurityDescriptorDacl(sd, &raw mut dacl_present, &raw mut p_dacl, &raw mut dacl_defaulted)
            != 0
            && dacl_present != 0
            && !p_dacl.is_null()
        {
            let res = SetNamedSecurityInfoW(
                path_wide.as_mut_ptr(),
                SE_FILE_OBJECT,
                DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                p_dacl,
                std::ptr::null_mut(),
            );
            if res != 0 {
                tracing::warn!(dir = %dir.display(), code = res, "NTFS DACL hardening failed; continuing");
            }
        }
        let _ = LocalFree(sd.cast());
    }
}

#[cfg(not(target_os = "windows"))]
fn harden_sensitive_dir_permissions(_dir: &Path) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn creates_expected_subdirectories() {
        let tmp = std::env::temp_dir().join(format!("panom_paths_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);

        let paths = AppPaths::from_root(tmp.clone(), true).expect("paths should initialize");
        assert!(paths.portable_mode);
        assert!(paths.data_dir.is_dir());
        assert!(paths.blobs_dir.is_dir());
        assert!(paths.logs_dir.is_dir());
        assert!(paths.backups_dir.is_dir());
        assert!(paths.webview2_dir.is_dir());
        assert_eq!(paths.db_file(), tmp.join("data").join("panom.db"));

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn detects_external_portable_and_installed_data_sources() {
        let tmp = std::env::temp_dir().join(format!("panom_ext_src_{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        let exe_dir = tmp.join("portable_bin");
        let lad_dir = tmp.join("local_app_data");
        let portable_root = exe_dir.join("PanomData");
        let installed_root = lad_dir.join("PanomWindows");

        let p_paths = AppPaths::from_root(portable_root.clone(), true).expect("portable root");
        let i_paths = AppPaths::from_root(installed_root.clone(), false).expect("installed root");

        fs::write(p_paths.db_file(), b"sqlite-placeholder").expect("write portable db");
        fs::write(i_paths.db_file(), b"sqlite-installed-placeholder").expect("write installed db");
        let bak_file = portable_root.join("backups").join("auto.panombackup");
        fs::write(&bak_file, b"bak").expect("write backup");

        // Installed instance should detect portable PanomData + latest .panombackup
        let found_portable =
            i_paths.detect_external_data_source_with_dirs(Some(&exe_dir), Some(&lad_dir));
        assert!(found_portable.found);
        assert_eq!(found_portable.source_mode, "portable");
        assert_eq!(found_portable.db_bytes, 18);
        assert!(found_portable.latest_backup_path.is_some());

        // Portable instance should detect installed PanomWindows
        let found_installed =
            p_paths.detect_external_data_source_with_dirs(Some(&exe_dir), Some(&lad_dir));
        assert!(found_installed.found);
        assert_eq!(found_installed.source_mode, "installed");
        assert!(found_installed.db_bytes > 0);

        let _ = fs::remove_dir_all(&tmp);
    }
}
