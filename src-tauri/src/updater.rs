use std::io::Write;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::Mutex;
use tauri::{Emitter, Manager};

use crate::error::{PanomError, PanomResult};
use crate::{AppState, windows_mgr};

const GITHUB_LATEST_API: &str = "https://api.github.com/repos/yilmazbc19/ClipKeep/releases/latest";
const CHECK_COOLDOWN_MS: i64 = 2 * 60 * 1000;

static LAST_CHECK_MS: AtomicI64 = AtomicI64::new(0);
static UPDATE_IN_PROGRESS: AtomicBool = AtomicBool::new(false);
static PENDING_UPDATE: Mutex<Option<PendingUpdateInfo>> = Mutex::new(None);
static DISMISSED_VERSION: Mutex<Option<String>> = Mutex::new(None);

#[derive(Debug, Clone, serde::Deserialize)]
struct GithubAsset {
    name: String,
    browser_download_url: String,
    #[serde(default)]
    size: u64,
}

#[derive(Debug, Clone, serde::Deserialize)]
struct GithubRelease {
    tag_name: Option<String>,
    html_url: Option<String>,
    body: Option<String>,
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

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PendingUpdateInfo {
    pub current_version: String,
    pub latest_version: String,
    pub release_url: String,
    pub release_notes: String,
    pub asset_name: String,
    pub asset_url: String,
    pub asset_size_bytes: u64,
    pub is_portable: bool,
}

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateProgressEvent {
    pub stage: String,
    pub downloaded_bytes: u64,
    pub total_bytes: u64,
    pub percent: u8,
    pub version: String,
    pub message: Option<String>,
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

fn resolve_relaunch_flag(app: &tauri::AppHandle, prefer_target: Option<&str>) -> &'static str {
    match prefer_target {
        Some("popup") => return "--show-popup",
        Some("studio") => return "--show-studio",
        _ => {}
    }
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
fn winhttp_fetch_with_progress<F>(
    url: &str,
    accept_header: Option<&str>,
    dest_file: Option<&Path>,
    mut on_progress: F,
) -> PanomResult<Vec<u8>>
where
    F: FnMut(u64, u64),
{
    use windows_sys::Win32::Networking::WinHttp::{
        URL_COMPONENTS, WINHTTP_ACCESS_TYPE_DEFAULT_PROXY, WINHTTP_FLAG_SECURE,
        WINHTTP_OPTION_REDIRECT_POLICY, WINHTTP_OPTION_REDIRECT_POLICY_ALWAYS,
        WINHTTP_QUERY_CONTENT_LENGTH, WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_STATUS_CODE,
        WinHttpCloseHandle, WinHttpConnect, WinHttpCrackUrl, WinHttpOpen, WinHttpOpenRequest,
        WinHttpQueryDataAvailable, WinHttpQueryHeaders, WinHttpReadData, WinHttpReceiveResponse,
        WinHttpSendRequest, WinHttpSetOption, WinHttpSetTimeouts,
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

    let agent: Vec<u16> = "ClipKeep-Updater/2.0\0".encode_utf16().collect();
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
        // Generous timeouts for large release binaries (120s receive timeout).
        let _ = WinHttpSetTimeouts(session, 8000, 12000, 15000, 120_000);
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

    let hdr_wide: Option<Vec<u16>> = accept_header.map(|h| {
        format!("Accept: {h}\r\n\0")
            .encode_utf16()
            .collect()
    });
    let hdr_ptr = hdr_wide.as_ref().map_or(std::ptr::null(), |v| v.as_ptr());
    let hdr_len = if hdr_wide.is_some() { u32::MAX } else { 0 };

    let sent = unsafe {
        WinHttpSendRequest(req, hdr_ptr, hdr_len, std::ptr::null(), 0, 0, 0)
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

    let mut content_len: u32 = 0;
    let mut cl_size = u32::try_from(std::mem::size_of::<u32>()).unwrap_or(4);
    let has_cl = unsafe {
        WinHttpQueryHeaders(
            req,
            WINHTTP_QUERY_CONTENT_LENGTH | WINHTTP_QUERY_FLAG_NUMBER,
            std::ptr::null(),
            (&raw mut content_len).cast(),
            &mut cl_size,
            std::ptr::null_mut(),
        )
    } != 0;
    let total_bytes = if has_cl { u64::from(content_len) } else { 0 };

    let mut file_writer = match dest_file {
        Some(p) => Some(std::io::BufWriter::new(
            std::fs::File::create(p).map_err(PanomError::Io)?,
        )),
        None => None,
    };
    let mut out = Vec::new();
    let mut downloaded: u64 = 0;

    loop {
        let mut avail: u32 = 0;
        if unsafe { WinHttpQueryDataAvailable(req, &mut avail) } == 0 {
            return Err(PanomError::Io(std::io::Error::last_os_error()));
        }
        if avail == 0 {
            break;
        }
        let mut chunk = vec![0u8; usize::try_from(avail).unwrap_or(8192).min(65536)];
        let chunk_cap = u32::try_from(chunk.len()).unwrap_or(65536);
        let mut read: u32 = 0;
        if unsafe { WinHttpReadData(req, chunk.as_mut_ptr().cast(), chunk_cap, &mut read) } == 0 {
            return Err(PanomError::Io(std::io::Error::last_os_error()));
        }
        if read == 0 {
            break;
        }
        let n = usize::try_from(read).unwrap_or(0);
        if let Some(w) = file_writer.as_mut() {
            w.write_all(&chunk[..n]).map_err(PanomError::Io)?;
        } else {
            out.extend_from_slice(&chunk[..n]);
        }
        downloaded = downloaded.saturating_add(u64::from(read));
        on_progress(downloaded, total_bytes);
    }

    if let Some(mut w) = file_writer {
        w.flush().map_err(PanomError::Io)?;
    }
    Ok(out)
}

#[cfg(not(target_os = "windows"))]
fn winhttp_fetch_with_progress<F>(
    _url: &str,
    _accept_header: Option<&str>,
    _dest_file: Option<&Path>,
    _on_progress: F,
) -> PanomResult<Vec<u8>>
where
    F: FnMut(u64, u64),
{
    Err(PanomError::Config("Yalnızca Windows'ta desteklenir".to_owned()))
}

fn fetch_latest_release() -> PanomResult<GithubRelease> {
    let bytes = winhttp_fetch_with_progress(
        GITHUB_LATEST_API,
        Some("application/vnd.github+json"),
        None,
        |_, _| {},
    )?;
    serde_json::from_slice(&bytes)
        .map_err(|e| PanomError::Config(format!("GitHub sürüm bilgisi okunamadı: {e}")))
}

#[cfg(target_os = "windows")]
fn spawn_powershell_updater(script_path: &Path) -> PanomResult<()> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    // Do NOT pass DETACHED_PROCESS so ShellExecuteEx / UAC elevation and GUI relaunch
    // retain access to the interactive desktop session.
    std::process::Command::new("powershell.exe")
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-WindowStyle",
            "Hidden",
            "-File",
            &script_path.to_string_lossy(),
        ])
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map_err(PanomError::Io)?;
    Ok(())
}

#[cfg(not(target_os = "windows"))]
fn spawn_powershell_updater(_script_path: &Path) -> PanomResult<()> {
    Ok(())
}

fn emit_progress(app: &tauri::AppHandle, ev: &UpdateProgressEvent) {
    if !app.webview_windows().is_empty() {
        let _ = app.emit("panom://update-progress", ev);
    }
}

#[must_use]
pub fn get_pending_update() -> Option<PendingUpdateInfo> {
    let pending = PENDING_UPDATE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone();
    let dismissed = DISMISSED_VERSION
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone();
    match (pending, dismissed) {
        (Some(info), Some(dis)) if info.latest_version == dis => None,
        (Some(info), _) => Some(info),
        _ => None,
    }
}

pub fn dismiss_pending_update(version: Option<&str>) {
    let target = version.map(ToOwned::to_owned).or_else(|| {
        PENDING_UPDATE
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .as_ref()
            .map(|p| p.latest_version.clone())
    });
    if let Some(ver) = target {
        *DISMISSED_VERSION
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(ver);
    }
}

/// Checks GitHub for a newer release WITHOUT exiting or auto-installing.
/// When a newer release is found, stores it in `PENDING_UPDATE` and emits `panom://update-available`
/// so whichever window is open (Mini Pano or Ana Pano) can show the interactive update prompt.
pub fn check_for_update_only(
    app: &tauri::AppHandle,
    force: bool,
) -> PanomResult<AutoUpdateCheckResult> {
    if force {
        *DISMISSED_VERSION
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
    }

    let now = now_epoch_ms();
    if !force {
        let prev = LAST_CHECK_MS.load(Ordering::Acquire);
        if prev > 0 && now.saturating_sub(prev) < CHECK_COOLDOWN_MS {
            if let Some(pending) = get_pending_update() {
                if !app.webview_windows().is_empty() {
                    let _ = app.emit("panom://update-available", &pending);
                }
                return Ok(AutoUpdateCheckResult {
                    current_version: pending.current_version,
                    latest_version: pending.latest_version,
                    has_update: true,
                    installing: UPDATE_IN_PROGRESS.load(Ordering::Acquire),
                    release_url: pending.release_url,
                });
            }
            let cur = env!("CARGO_PKG_VERSION").to_owned();
            return Ok(AutoUpdateCheckResult {
                current_version: cur.clone(),
                latest_version: cur,
                has_update: false,
                installing: UPDATE_IN_PROGRESS.load(Ordering::Acquire),
                release_url: "https://github.com/yilmazbc19/ClipKeep/releases/latest".to_owned(),
            });
        }
    }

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

    if has_update {
        let is_portable = app
            .try_state::<AppState>()
            .map_or(false, |st| st.paths.portable_mode);
        let asset_name = if is_portable {
            "ClipKeep-Portable.zip"
        } else {
            "ClipKeep-Setup.exe"
        };
        if let Some(asset) = release.assets.iter().find(|a| a.name == asset_name) {
            let info = PendingUpdateInfo {
                current_version: current.clone(),
                latest_version: latest.clone(),
                release_url: release_url.clone(),
                release_notes: release.body.clone().unwrap_or_default(),
                asset_name: asset.name.clone(),
                asset_url: asset.browser_download_url.clone(),
                asset_size_bytes: asset.size,
                is_portable,
            };
            *PENDING_UPDATE
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(info.clone());
            if !app.webview_windows().is_empty() {
                let _ = app.emit("panom://update-available", &info);
            }
        }
    } else {
        *PENDING_UPDATE
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
    }

    Ok(AutoUpdateCheckResult {
        current_version: current,
        latest_version: latest,
        has_update,
        installing: UPDATE_IN_PROGRESS.load(Ordering::Acquire),
        release_url,
    })
}

/// Downloads the pending release with live progress events and launches the PowerShell
/// installer/updater that preserves UAC elevation and relaunches Mini Pano or Ana Pano.
pub fn download_and_install_update(
    app: &tauri::AppHandle,
    prefer_target: Option<&str>,
) -> PanomResult<bool> {
    struct ResetGuard;
    impl Drop for ResetGuard {
        fn drop(&mut self) {
            UPDATE_IN_PROGRESS.store(false, Ordering::Release);
        }
    }

    if cfg!(debug_assertions) && std::env::var_os("PANOM_ALLOW_DEV_UPDATER").is_none() {
        return Err(PanomError::Config(
            "Geliştirme (dev) modunda otomatik kurulum devre dışıdır".to_owned(),
        ));
    }

    if UPDATE_IN_PROGRESS
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        return Ok(true);
    }
    let _guard = ResetGuard;

    let pending = if let Some(p) = PENDING_UPDATE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone()
    {
        p
    } else {
        let _ = check_for_update_only(app, true)?;
        PENDING_UPDATE
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
            .ok_or_else(|| PanomError::Config("Yüklenecek yeni sürüm bulunamadı".to_owned()))?
    };

    let current_exe = std::env::current_exe().map_err(PanomError::Io)?;
    let relaunch_flag = resolve_relaunch_flag(app, prefer_target);

    let update_dir = std::env::temp_dir().join("ClipKeep-Update");
    std::fs::create_dir_all(&update_dir).map_err(PanomError::Io)?;
    let target_file = update_dir.join(&pending.asset_name);

    emit_progress(
        app,
        &UpdateProgressEvent {
            stage: "downloading".to_owned(),
            downloaded_bytes: 0,
            total_bytes: pending.asset_size_bytes,
            percent: 0,
            version: pending.latest_version.clone(),
            message: None,
        },
    );

    let mut last_emit_ms = 0_i64;
    let mut last_pct = 255_u8;
    let expected_total = pending.asset_size_bytes;

    let dl_res = winhttp_fetch_with_progress(
        &pending.asset_url,
        None,
        Some(&target_file),
        |downloaded, header_total| {
            let total = if header_total > 0 { header_total } else { expected_total };
            let pct = downloaded
                .saturating_mul(100)
                .checked_div(total)
                .map_or(0, |v| u8::try_from(v.min(100)).unwrap_or(100));
            let now = now_epoch_ms();
            if pct != last_pct || now.saturating_sub(last_emit_ms) >= 90 {
                last_pct = pct;
                last_emit_ms = now;
                emit_progress(
                    app,
                    &UpdateProgressEvent {
                        stage: "downloading".to_owned(),
                        downloaded_bytes: downloaded,
                        total_bytes: total,
                        percent: pct,
                        version: pending.latest_version.clone(),
                        message: None,
                    },
                );
            }
        },
    );

    if let Err(err) = dl_res {
        emit_progress(
            app,
            &UpdateProgressEvent {
                stage: "error".to_owned(),
                downloaded_bytes: 0,
                total_bytes: expected_total,
                percent: 0,
                version: pending.latest_version,
                message: Some(err.to_string()),
            },
        );
        return Err(err);
    }

    emit_progress(
        app,
        &UpdateProgressEvent {
            stage: "verifying".to_owned(),
            downloaded_bytes: expected_total,
            total_bytes: expected_total,
            percent: 100,
            version: pending.latest_version.clone(),
            message: None,
        },
    );

    let meta = std::fs::metadata(&target_file).map_err(PanomError::Io)?;
    if meta.len() < 100_000 {
        return Err(PanomError::Config("İndirilen güncelleme dosyası geçersiz".to_owned()));
    }
    let mut magic = [0u8; 2];
    {
        use std::io::Read;
        let mut f = std::fs::File::open(&target_file).map_err(PanomError::Io)?;
        f.read_exact(&mut magic).map_err(PanomError::Io)?;
    }
    if !pending.is_portable && &magic != b"MZ" {
        return Err(PanomError::Config(
            "İndirilen kurulum dosyası geçerli bir EXE değil".to_owned(),
        ));
    }
    if pending.is_portable && &magic != b"PK" {
        return Err(PanomError::Config(
            "İndirilen taşınabilir paket geçerli bir ZIP değil".to_owned(),
        ));
    }

    emit_progress(
        app,
        &UpdateProgressEvent {
            stage: "installing".to_owned(),
            downloaded_bytes: meta.len(),
            total_bytes: meta.len(),
            percent: 100,
            version: pending.latest_version.clone(),
            message: None,
        },
    );

    let pid = std::process::id();
    let exe_str = current_exe.to_string_lossy().replace('\'', "''");
    let script_path = update_dir.join("apply_update.ps1");

    let ps_script = if pending.is_portable {
        let zip_str = target_file.to_string_lossy().replace('\'', "''");
        let ext_dir = update_dir.join("extracted");
        let unpacked_str = ext_dir.to_string_lossy().replace('\'', "''");
        format!(
            "$ErrorActionPreference = 'Stop'\r\n\
            try {{ Wait-Process -Id {pid} -Timeout 20 -ErrorAction SilentlyContinue }} catch {{}}\r\n\
            Start-Sleep -Milliseconds 350\r\n\
            try {{\r\n\
              if (Test-Path '{unpacked_str}') {{ Remove-Item -Recurse -Force '{unpacked_str}' -ErrorAction SilentlyContinue }}\r\n\
              Expand-Archive -Path '{zip_str}' -DestinationPath '{unpacked_str}' -Force\r\n\
              $newExe = Join-Path '{unpacked_str}' 'ClipKeep.exe'\r\n\
              if (-not (Test-Path $newExe)) {{ $newExe = Join-Path '{unpacked_str}' 'panom-windows.exe' }}\r\n\
              if (Test-Path $newExe) {{\r\n\
                for ($i = 0; $i -lt 15; $i++) {{\r\n\
                  try {{ Copy-Item -Path $newExe -Destination '{exe_str}' -Force; break }} catch {{ Start-Sleep -Milliseconds 250 }}\r\n\
                }}\r\n\
              }}\r\n\
            }} catch {{}}\r\n\
            Start-Process -FilePath '{exe_str}' -ArgumentList '{relaunch_flag}'\r\n"
        )
    } else {
        let setup_str = target_file.to_string_lossy().replace('\'', "''");
        format!(
            "$ErrorActionPreference = 'Stop'\r\n\
            try {{ Wait-Process -Id {pid} -Timeout 20 -ErrorAction SilentlyContinue }} catch {{}}\r\n\
            Start-Sleep -Milliseconds 400\r\n\
            try {{\r\n\
              Start-Process -FilePath '{setup_str}' -ArgumentList '/S' -Verb RunAs -Wait\r\n\
            }} catch {{\r\n\
              try {{ Start-Process -FilePath '{setup_str}' -ArgumentList '/S' -Wait }} catch {{}}\r\n\
            }}\r\n\
            Start-Sleep -Milliseconds 400\r\n\
            if (Test-Path '{exe_str}') {{\r\n\
              Start-Process -FilePath '{exe_str}' -ArgumentList '{relaunch_flag}'\r\n\
            }}\r\n"
        )
    };

    std::fs::write(&script_path, ps_script.as_bytes()).map_err(PanomError::Io)?;
    spawn_powershell_updater(&script_path)?;

    tracing::info!(
        version = %pending.latest_version,
        relaunch_flag,
        portable = pending.is_portable,
        "Güncelleme indirildi, kurulum ve yeniden başlatma başlatılıyor"
    );

    // Give the UI ~300ms to render the "relaunching" stage before exiting.
    emit_progress(
        app,
        &UpdateProgressEvent {
            stage: "relaunching".to_owned(),
            downloaded_bytes: meta.len(),
            total_bytes: meta.len(),
            percent: 100,
            version: pending.latest_version,
            message: None,
        },
    );
    let app_exit = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(300));
        app_exit.exit(0);
    });
    Ok(true)
}

pub(crate) fn spawn_auto_update_watcher(app: tauri::AppHandle) {
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_secs(2)).await;
        let app_c = app.clone();
        let _ = tauri::async_runtime::spawn_blocking(move || {
            if let Err(err) = check_for_update_only(&app_c, false) {
                tracing::debug!(error = %err, "Açılış otomatik güncelleme kontrolü atlandı");
            }
        })
        .await;
    });
}

pub(crate) fn maybe_check_on_window_open(app: tauri::AppHandle) {
    if let Some(pending) = get_pending_update() {
        if !app.webview_windows().is_empty() {
            let _ = app.emit("panom://update-available", &pending);
        }
        return;
    }
    let now = now_epoch_ms();
    let prev = LAST_CHECK_MS.load(Ordering::Acquire);
    if prev > 0 && now.saturating_sub(prev) < CHECK_COOLDOWN_MS {
        return;
    }
    tauri::async_runtime::spawn_blocking(move || {
        if let Err(err) = check_for_update_only(&app, false) {
            tracing::debug!(error = %err, "Pencere açılışı güncelleme kontrolü atlandı");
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
