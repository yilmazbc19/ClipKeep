use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use tauri::{Emitter, Manager};

use crate::error::{PanomError, PanomResult};
use crate::{AppState, windows_mgr};

const GITHUB_LATEST_API: &str = "https://api.github.com/repos/yilmazbc19/ClipKeep/releases/latest";
const CHECK_COOLDOWN_MS: i64 = 2 * 60 * 1000;

static LAST_CHECK_MS: AtomicI64 = AtomicI64::new(0);
static UPDATE_IN_PROGRESS: AtomicBool = AtomicBool::new(false);

#[derive(Debug, Clone, serde::Deserialize)]
struct GithubAsset {
    name: String,
    browser_download_url: String,
}

#[derive(Debug, Clone, serde::Deserialize)]
struct GithubRelease {
    tag_name: Option<String>,
    html_url: Option<String>,
    #[serde(default)]
    assets: Vec<GithubAsset>,
}

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AutoUpdateCheckResult {
    pub current_version: String,
    pub latest_version: String,
    pub has_update: bool,
    pub installing: bool,
    pub release_url: String,
}

fn now_epoch_ms() -> i64 {
    i64::try_from(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_millis()),
    )
    .unwrap_or(0)
}

#[must_use]
pub fn parse_semver_tuple(raw: &str) -> (u64, u64, u64) {
    let clean = raw.trim().trim_start_matches(['v', 'V']);
    let core = clean.split('-').next().unwrap_or(clean);
    let mut parts = core.split('.');
    let major = parts.next().and_then(|s| s.parse::<u64>().ok()).unwrap_or(0);
    let minor = parts.next().and_then(|s| s.parse::<u64>().ok()).unwrap_or(0);
    let patch = parts.next().and_then(|s| s.parse::<u64>().ok()).unwrap_or(0);
    (major, minor, patch)
}

#[must_use]
pub fn is_newer_version(latest: &str, current: &str) -> bool {
    parse_semver_tuple(latest) > parse_semver_tuple(current)
}

#[must_use]
pub fn determine_relaunch_flag(popup_visible: bool, studio_visible: bool) -> &'static str {
    if popup_visible {
        "--show-popup"
    } else if studio_visible {
        "--show-studio"
    } else {
        "--minimized"
    }
}

fn active_relaunch_flag(app: &tauri::AppHandle) -> &'static str {
    let popup_visible = app
        .get_webview_window(windows_mgr::LABEL_POPUP)
        .and_then(|w| w.is_visible().ok())
        .unwrap_or(false);
    let studio_visible = app
        .get_webview_window(windows_mgr::LABEL_MANAGER)
        .and_then(|w| w.is_visible().ok())
        .unwrap_or(false);
    determine_relaunch_flag(popup_visible, studio_visible)
}

#[cfg(target_os = "windows")]
#[allow(unsafe_code)]
fn winhttp_get_bytes(url: &str) -> PanomResult<Vec<u8>> {
    use windows_sys::Win32::Networking::WinHttp::{
        URL_COMPONENTS, WINHTTP_ACCESS_TYPE_DEFAULT_PROXY, WINHTTP_FLAG_SECURE,
        WINHTTP_OPTION_REDIRECT_POLICY, WINHTTP_OPTION_REDIRECT_POLICY_ALWAYS, WinHttpCloseHandle,
        WinHttpConnect, WinHttpCrackUrl, WinHttpOpen, WinHttpOpenRequest, WinHttpQueryDataAvailable,
        WinHttpQueryHeaders, WinHttpReadData, WinHttpReceiveResponse, WinHttpSendRequest,
        WinHttpSetOption, WinHttpSetTimeouts, WINHTTP_QUERY_FLAG_NUMBER,
        WINHTTP_QUERY_STATUS_CODE,
    };

    let wide_url: Vec<u16> = url.encode_utf16().chain(std::iter::once(0)).collect();
    let mut host_buf = vec![0u16; 256];
    let mut path_buf = vec![0u16; 2048];
    let mut comps: URL_COMPONENTS = unsafe { std::mem::zeroed() };
    comps.dwStructSize = u32::try_from(std::mem::size_of::<URL_COMPONENTS>()).unwrap_or(0);
    comps.lpszHostName = host_buf.as_mut_ptr();
    comps.dwHostNameLength = u32::try_from(host_buf.len()).unwrap_or(256);
    comps.lpszUrlPath = path_buf.as_mut_ptr();
    comps.dwUrlPathLength = u32::try_from(path_buf.len()).unwrap_or(2048);

    let cracked = unsafe {
        WinHttpCrackUrl(
            wide_url.as_ptr(),
            u32::try_from(url.encode_utf16().count()).unwrap_or(0),
            0,
            &mut comps,
        )
    };
    if cracked == 0 {
        return Err(PanomError::Config(format!("Geçersiz güncelleme URL'si: {url}")));
    }

    let agent: Vec<u16> = "ClipKeep-Updater/1.0\0".encode_utf16().collect();
    let session = unsafe {
        WinHttpOpen(
            agent.as_ptr(),
            WINHTTP_ACCESS_TYPE_DEFAULT_PROXY,
            std::ptr::null(),
            std::ptr::null(),
            0,
        )
    };
    if session.is_null() {
        return Err(PanomError::Io(std::io::Error::last_os_error()));
    }

    struct HandleGuard(*mut core::ffi::c_void);
    impl Drop for HandleGuard {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe {
                    let _ = WinHttpCloseHandle(self.0);
                }
            }
        }
    }
    let _session_guard = HandleGuard(session);

    unsafe {
        let _ = WinHttpSetTimeouts(session, 5000, 8000, 10000, 30000);
    }

    let host_len = usize::try_from(comps.dwHostNameLength).unwrap_or(0);
    let mut host_wide = host_buf[..host_len].to_vec();
    host_wide.push(0);

    let conn = unsafe { WinHttpConnect(session, host_wide.as_ptr(), comps.nPort, 0) };
    if conn.is_null() {
        return Err(PanomError::Io(std::io::Error::last_os_error()));
    }
    let _conn_guard = HandleGuard(conn);

    let path_len = usize::try_from(comps.dwUrlPathLength).unwrap_or(0);
    let mut path_wide = path_buf[..path_len].to_vec();
    path_wide.push(0);

    let method: Vec<u16> = "GET\0".encode_utf16().collect();
    let flags = if comps.nPort == 443 {
        WINHTTP_FLAG_SECURE
    } else {
        0
    };
    let req = unsafe {
        WinHttpOpenRequest(
            conn,
            method.as_ptr(),
            path_wide.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            std::ptr::null(),
            flags,
        )
    };
    if req.is_null() {
        return Err(PanomError::Io(std::io::Error::last_os_error()));
    }
    let _req_guard = HandleGuard(req);

    unsafe {
        let policy = WINHTTP_OPTION_REDIRECT_POLICY_ALWAYS;
        let _ = WinHttpSetOption(
            req,
            WINHTTP_OPTION_REDIRECT_POLICY,
            (&raw const policy).cast(),
            u32::try_from(std::mem::size_of::<u32>()).unwrap_or(4),
        );
    }

    let headers: Vec<u16> = "Accept: application/vnd.github+json\r\n\0"
        .encode_utf16()
        .collect();
    let sent = unsafe {
        WinHttpSendRequest(
            req,
            headers.as_ptr(),
            u32::MAX,
            std::ptr::null(),
            0,
            0,
            0,
        )
    };
    if sent == 0 {
        return Err(PanomError::Io(std::io::Error::last_os_error()));
    }
    if unsafe { WinHttpReceiveResponse(req, std::ptr::null_mut()) } == 0 {
        return Err(PanomError::Io(std::io::Error::last_os_error()));
    }

    let mut status: u32 = 0;
    let mut status_len = u32::try_from(std::mem::size_of::<u32>()).unwrap_or(4);
    let _ = unsafe {
        WinHttpQueryHeaders(
            req,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            std::ptr::null(),
            (&raw mut status).cast(),
            &mut status_len,
            std::ptr::null_mut(),
        )
    };
    if status >= 400 {
        return Err(PanomError::Config(format!("GitHub HTTP {status}")));
    }

    let mut out = Vec::new();
    loop {
        let mut avail: u32 = 0;
        if unsafe { WinHttpQueryDataAvailable(req, &mut avail) } == 0 {
            return Err(PanomError::Io(std::io::Error::last_os_error()));
        }
        if avail == 0 {
            break;
        }
        let mut chunk = vec![0u8; usize::try_from(avail).unwrap_or(8192)];
        let mut read: u32 = 0;
        if unsafe {
            WinHttpReadData(
                req,
                chunk.as_mut_ptr().cast(),
                avail,
                &mut read,
            )
        } == 0
        {
            return Err(PanomError::Io(std::io::Error::last_os_error()));
        }
        chunk.truncate(usize::try_from(read).unwrap_or(0));
        out.extend_from_slice(&chunk);
    }
    Ok(out)
}

#[cfg(not(target_os = "windows"))]
fn winhttp_get_bytes(_url: &str) -> PanomResult<Vec<u8>> {
    Err(PanomError::Config("Yalnızca Windows'ta desteklenir".to_owned()))
}

fn fetch_latest_release() -> PanomResult<GithubRelease> {
    let bytes = winhttp_get_bytes(GITHUB_LATEST_API)?;
    serde_json::from_slice(&bytes)
        .map_err(|e| PanomError::Config(format!("GitHub sürüm bilgisi okunamadı: {e}")))
}

#[cfg(target_os = "windows")]
fn spawn_detached_cmd(script_path: &Path) -> PanomResult<()> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    const DETACHED_PROCESS: u32 = 0x0000_0008;

    std::process::Command::new("cmd.exe")
        .args(["/C", &script_path.to_string_lossy()])
        .creation_flags(CREATE_NO_WINDOW | DETACHED_PROCESS)
        .spawn()
        .map_err(PanomError::Io)?;
    Ok(())
}

#[cfg(not(target_os = "windows"))]
fn spawn_detached_cmd(_script_path: &Path) -> PanomResult<()> {
    Ok(())
}

fn launch_self_update(
    app: &tauri::AppHandle,
    release: &GithubRelease,
    latest_ver: &str,
) -> PanomResult<bool> {
    if cfg!(debug_assertions) && std::env::var_os("PANOM_ALLOW_DEV_UPDATER").is_none() {
        return Ok(false);
    }

    let st = app
        .try_state::<AppState>()
        .ok_or_else(|| PanomError::Config("Uygulama durumu bulunamadı".to_owned()))?;
    let is_portable = st.paths.portable_mode;
    let current_exe = std::env::current_exe().map_err(PanomError::Io)?;
    let relaunch_flag = active_relaunch_flag(app);

    let asset_name = if is_portable {
        "ClipKeep-Portable.zip"
    } else {
        "ClipKeep-Setup.exe"
    };
    let Some(asset) = release.assets.iter().find(|a| a.name == asset_name) else {
        return Ok(false);
    };

    if !app.webview_windows().is_empty() {
        let _ = app.emit(
            "panom://update-installing",
            serde_json::json!({ "version": latest_ver, "relaunchFlag": relaunch_flag }),
        );
    }

    let bytes = winhttp_get_bytes(&asset.browser_download_url)?;
    if bytes.len() < 100_000 {
        return Err(PanomError::Config("İndirilen güncelleme dosyası geçersiz".to_owned()));
    }
    if !is_portable && !bytes.starts_with(b"MZ") {
        return Err(PanomError::Config("İndirilen kurulum dosyası geçerli bir EXE değil".to_owned()));
    }
    if is_portable && !bytes.starts_with(b"PK") {
        return Err(PanomError::Config("İndirilen taşınabilir paket geçerli bir ZIP değil".to_owned()));
    }

    let update_dir = std::env::temp_dir().join("ClipKeep-Update");
    std::fs::create_dir_all(&update_dir).map_err(PanomError::Io)?;
    let pid = std::process::id();
    let exe_str = current_exe.to_string_lossy().into_owned();
    let script_path = update_dir.join("apply_update.cmd");

    if is_portable {
        let zip_path = update_dir.join("ClipKeep-Portable.zip");
        let extract_dir = update_dir.join("extracted");
        let _ = std::fs::remove_dir_all(&extract_dir);
        std::fs::write(&zip_path, &bytes).map_err(PanomError::Io)?;
        let script = format!(
            "@echo off\r\n\
            :waitloop\r\n\
            tasklist /FI \"PID eq {pid}\" 2>NUL | find \"{pid}\" >NUL\r\n\
            if not errorlevel 1 (\r\n\
              timeout /t 1 /nobreak >NUL\r\n\
              goto waitloop\r\n\
            )\r\n\
            powershell -NoProfile -ExecutionPolicy Bypass -Command \"Expand-Archive -Path '{zip}' -DestinationPath '{ext}' -Force\"\r\n\
            if exist \"{ext}\\ClipKeep.exe\" copy /Y \"{ext}\\ClipKeep.exe\" \"{exe}\" >NUL\r\n\
            start \"\" \"{exe}\" {flag}\r\n",
            pid = pid,
            zip = zip_path.display(),
            ext = extract_dir.display(),
            exe = exe_str,
            flag = relaunch_flag
        );
        std::fs::write(&script_path, script).map_err(PanomError::Io)?;
    } else {
        let setup_path = update_dir.join("ClipKeep-Setup.exe");
        std::fs::write(&setup_path, &bytes).map_err(PanomError::Io)?;
        let script = format!(
            "@echo off\r\n\
            :waitloop\r\n\
            tasklist /FI \"PID eq {pid}\" 2>NUL | find \"{pid}\" >NUL\r\n\
            if not errorlevel 1 (\r\n\
              timeout /t 1 /nobreak >NUL\r\n\
              goto waitloop\r\n\
            )\r\n\
            timeout /t 1 /nobreak >NUL\r\n\
            start /wait \"\" \"{setup}\" /S\r\n\
            timeout /t 1 /nobreak >NUL\r\n\
            start \"\" \"{exe}\" {flag}\r\n",
            pid = pid,
            setup = setup_path.display(),
            exe = exe_str,
            flag = relaunch_flag
        );
        std::fs::write(&script_path, script).map_err(PanomError::Io)?;
    }

    spawn_detached_cmd(&script_path)?;
    tracing::info!(
        version = latest_ver,
        relaunch_flag,
        portable = is_portable,
        "Güncelleme başlatıldı, uygulama yeniden açılıyor"
    );
    app.exit(0);
    Ok(true)
}

pub fn check_and_maybe_install(
    app: &tauri::AppHandle,
    force: bool,
) -> PanomResult<AutoUpdateCheckResult> {
    let now = now_epoch_ms();
    if !force {
        let prev = LAST_CHECK_MS.load(Ordering::Acquire);
        if prev > 0 && now.saturating_sub(prev) < CHECK_COOLDOWN_MS {
            let cur = env!("CARGO_PKG_VERSION").to_owned();
            return Ok(AutoUpdateCheckResult {
                current_version: cur.clone(),
                latest_version: cur,
                has_update: false,
                installing: false,
                release_url: "https://github.com/yilmazbc19/ClipKeep/releases/latest".to_owned(),
            });
        }
    }

    if UPDATE_IN_PROGRESS
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        let cur = env!("CARGO_PKG_VERSION").to_owned();
        return Ok(AutoUpdateCheckResult {
            current_version: cur.clone(),
            latest_version: cur,
            has_update: false,
            installing: true,
            release_url: "https://github.com/yilmazbc19/ClipKeep/releases/latest".to_owned(),
        });
    }

    struct ResetGuard;
    impl Drop for ResetGuard {
        fn drop(&mut self) {
            UPDATE_IN_PROGRESS.store(false, Ordering::Release);
        }
    }
    let _guard = ResetGuard;

    LAST_CHECK_MS.store(now, Ordering::Release);
    let current = env!("CARGO_PKG_VERSION").to_owned();
    let release = fetch_latest_release()?;
    let latest = release
        .tag_name
        .as_deref()
        .unwrap_or(&current)
        .trim_start_matches(['v', 'V'])
        .to_owned();
    let release_url = release
        .html_url
        .clone()
        .unwrap_or_else(|| "https://github.com/yilmazbc19/ClipKeep/releases/latest".to_owned());
    let has_update = is_newer_version(&latest, &current);

    let mut installing = false;
    if has_update {
        installing = launch_self_update(app, &release, &latest)?;
    }

    Ok(AutoUpdateCheckResult {
        current_version: current,
        latest_version: latest,
        has_update,
        installing,
        release_url,
    })
}

pub(crate) fn spawn_auto_update_watcher(app: tauri::AppHandle) {
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_secs(4)).await;
        let app_c = app.clone();
        let _ = tauri::async_runtime::spawn_blocking(move || {
            if let Err(err) = check_and_maybe_install(&app_c, false) {
                tracing::debug!(error = %err, "Açılış otomatik güncelleme kontrolü atlandı");
            }
        })
        .await;
    });
}

pub(crate) fn maybe_check_on_popup_open(app: tauri::AppHandle) {
    let now = now_epoch_ms();
    let prev = LAST_CHECK_MS.load(Ordering::Acquire);
    if prev > 0 && now.saturating_sub(prev) < CHECK_COOLDOWN_MS {
        return;
    }
    tauri::async_runtime::spawn_blocking(move || {
        if let Err(err) = check_and_maybe_install(&app, false) {
            tracing::debug!(error = %err, "Mini Pano güncelleme kontrolü atlandı");
        }
    });
}

#[cfg(test)]
mod tests {
    use super::{determine_relaunch_flag, is_newer_version, parse_semver_tuple};

    #[test]
    fn semver_comparison_handles_v_prefix_and_prerelease() {
        assert_eq!(parse_semver_tuple("v0.1.4"), (0, 1, 4));
        assert!(is_newer_version("v0.1.4", "0.1.3"));
        assert!(is_newer_version("0.2.0", "0.1.9"));
        assert!(!is_newer_version("v0.1.3", "0.1.3"));
        assert!(!is_newer_version("0.1.2", "0.1.3"));
    }

    #[test]
    fn relaunch_flag_preserves_open_window_priority() {
        assert_eq!(determine_relaunch_flag(true, false), "--show-popup");
        assert_eq!(determine_relaunch_flag(true, true), "--show-popup");
        assert_eq!(determine_relaunch_flag(false, true), "--show-studio");
        assert_eq!(determine_relaunch_flag(false, false), "--minimized");
    }
}
