use std::collections::BTreeMap;
use std::ffi::c_void;
use std::fs::{self, File};
use std::io::{Read, Write};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use windows::core::{w, PCWSTR, PWSTR};
use windows::Win32::Foundation::{GetLastError, HWND, LPARAM, WPARAM};
use windows::Win32::Networking::WinHttp::{
    WinHttpAddRequestHeaders, WinHttpCloseHandle, WinHttpConnect, WinHttpCrackUrl, WinHttpOpen,
    WinHttpOpenRequest, WinHttpQueryDataAvailable, WinHttpQueryHeaders, WinHttpReadData,
    WinHttpReceiveResponse, WinHttpSendRequest, WinHttpSetOption, WinHttpSetTimeouts,
    URL_COMPONENTS, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_ACCESS_TYPE_DEFAULT_PROXY,
    WINHTTP_ADDREQ_FLAG_ADD, WINHTTP_FLAG_SECURE, WINHTTP_INTERNET_SCHEME,
    WINHTTP_OPEN_REQUEST_FLAGS, WINHTTP_OPTION_REDIRECT_POLICY,
    WINHTTP_OPTION_REDIRECT_POLICY_ALWAYS, WINHTTP_QUERY_CONTENT_LENGTH, WINHTTP_QUERY_FLAG_NUMBER,
    WINHTTP_QUERY_STATUS_CODE,
};
use windows::Win32::Security::Cryptography::{
    BCryptCloseAlgorithmProvider, BCryptCreateHash, BCryptDestroyHash, BCryptFinishHash,
    BCryptGetProperty, BCryptHashData, BCryptOpenAlgorithmProvider, BCRYPT_ALG_HANDLE,
    BCRYPT_HANDLE, BCRYPT_HASH_HANDLE, BCRYPT_HASH_LENGTH, BCRYPT_OBJECT_LENGTH,
    BCRYPT_OPEN_ALGORITHM_PROVIDER_FLAGS, BCRYPT_SHA256_ALGORITHM,
};
use windows::Win32::System::LibraryLoader::GetModuleFileNameW;
use windows::Win32::System::Registry::{
    RegCloseKey, RegCreateKeyExW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW, HKEY,
    HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ, KEY_WOW64_64KEY, KEY_WRITE, REG_DWORD,
    REG_EXPAND_SZ, REG_OPTION_NON_VOLATILE, REG_SZ, REG_VALUE_TYPE,
};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, SW_SHOWNORMAL};

use crate::to_wide_null;

pub const WM_APP_UPDATE_STATE: u32 = 0x8000 + 35;
pub const WM_APP_UPDATE_READY_TO_EXIT: u32 = 0x8000 + 36;

pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");

const DEFAULT_GITHUB_REPO: &str = match option_env!("MEDIAPEEK_GITHUB_REPO") {
    Some(r) if !r.is_empty() => r,
    _ => "Leaandroo/MediaPeek",
};

const SETTINGS_SUBKEY: &str = "Software\\MediaPeek";
const VALUE_AUTO_UPDATE: &str = "AutoUpdate";
const VALUE_UPDATE_REPO: &str = "UpdateRepo";

const STARTUP_CHECK_DELAY: Duration = Duration::from_secs(15);
const PERIODIC_CHECK_INTERVAL: Duration = Duration::from_secs(12 * 60 * 60);

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const INTERNET_SCHEME_HTTPS: i32 = 2;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UpdateInfo {
    pub version: String,
    pub tag_name: String,
    pub release_name: String,
    pub release_url: String,
    pub msi_asset_name: String,
    pub msi_download_url: String,
    pub msi_size: u64,
    pub zip_asset_name: String,
    pub zip_download_url: String,
    pub zip_size: u64,
    pub checksums_url: String,
    pub will_use_msi: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UpdatePhase {
    Idle,
    Checking,
    UpToDate { no_releases_yet: bool },
    Available(UpdateInfo),
    Downloading {
        info: UpdateInfo,
        downloaded: u64,
        total: u64,
    },
    Verifying { info: UpdateInfo },
    Applying { info: UpdateInfo },
    Error {
        message: String,
        release_url: String,
    },
}

#[derive(Clone, Debug)]
pub struct UpdateSnapshot {
    pub phase: UpdatePhase,
    pub available: Option<UpdateInfo>,
    pub auto_update_enabled: bool,
}

struct UpdateShared {
    phase: UpdatePhase,
    available: Option<UpdateInfo>,
    busy: bool,
    last_notified_version: Option<String>,
    pending_balloon: Option<UpdateInfo>,
}

pub struct UpdateManager {
    hwnd_raw: isize,
    shared: Arc<Mutex<UpdateShared>>,
    cancel_download: Arc<AtomicBool>,
    shutdown: Arc<AtomicBool>,
}

impl UpdateManager {
    pub fn start(hwnd_raw: isize) -> Self {
        let shared = Arc::new(Mutex::new(UpdateShared {
            phase: UpdatePhase::Idle,
            available: None,
            busy: false,
            last_notified_version: None,
            pending_balloon: None,
        }));
        let cancel_download = Arc::new(AtomicBool::new(false));
        let shutdown = Arc::new(AtomicBool::new(false));

        let mgr = Self {
            hwnd_raw,
            shared: Arc::clone(&shared),
            cancel_download: Arc::clone(&cancel_download),
            shutdown: Arc::clone(&shutdown),
        };

        // Background scheduler: check shortly after startup and every 12h while enabled
        let bg_shared = Arc::clone(&shared);
        let bg_shutdown = Arc::clone(&shutdown);
        let _ = thread::Builder::new()
            .name("mediapeek-updater-bg".to_string())
            .spawn(move || {
                if !sleep_interruptible(STARTUP_CHECK_DELAY, &bg_shutdown) {
                    return;
                }
                loop {
                    if is_auto_update_enabled() {
                        run_check_sync(hwnd_raw, &bg_shared, false);
                    }
                    if !sleep_interruptible(PERIODIC_CHECK_INTERVAL, &bg_shutdown) {
                        return;
                    }
                }
            });

        mgr
    }

    pub fn snapshot(&self) -> UpdateSnapshot {
        let auto_update_enabled = is_auto_update_enabled();
        if let Ok(g) = self.shared.lock() {
            UpdateSnapshot {
                phase: g.phase.clone(),
                available: g.available.clone(),
                auto_update_enabled,
            }
        } else {
            UpdateSnapshot {
                phase: UpdatePhase::Idle,
                available: None,
                auto_update_enabled,
            }
        }
    }

    pub fn take_pending_balloon(&self) -> Option<UpdateInfo> {
        self.shared
            .lock()
            .ok()
            .and_then(|mut g| g.pending_balloon.take())
    }

    pub fn check_now(&self, manual: bool) {
        let should_spawn = {
            let Ok(mut g) = self.shared.lock() else {
                return;
            };
            if g.busy {
                false
            } else {
                g.busy = true;
                if manual {
                    g.phase = UpdatePhase::Checking;
                }
                true
            }
        };

        if !should_spawn {
            return;
        }
        if manual {
            post_ui_msg(self.hwnd_raw, WM_APP_UPDATE_STATE);
        }

        let shared = Arc::clone(&self.shared);
        let hwnd_raw = self.hwnd_raw;
        let _ = thread::Builder::new()
            .name("mediapeek-update-check".to_string())
            .spawn(move || {
                run_check_already_marked_busy(hwnd_raw, &shared, manual);
            });
    }

    pub fn start_download_and_apply(&self) {
        let info = {
            let Ok(mut g) = self.shared.lock() else {
                return;
            };
            if g.busy {
                return;
            }
            let Some(info) = g.available.clone() else {
                return;
            };
            g.busy = true;
            g.phase = UpdatePhase::Downloading {
                info: info.clone(),
                downloaded: 0,
                total: if info.will_use_msi {
                    info.msi_size
                } else {
                    info.zip_size
                },
            };
            info
        };

        self.cancel_download.store(false, Ordering::Release);
        post_ui_msg(self.hwnd_raw, WM_APP_UPDATE_STATE);

        let shared = Arc::clone(&self.shared);
        let cancel = Arc::clone(&self.cancel_download);
        let hwnd_raw = self.hwnd_raw;

        let _ = thread::Builder::new()
            .name("mediapeek-update-apply".to_string())
            .spawn(move || {
                let res = download_and_apply_sync(&info, &cancel, |stage| {
                    if let Ok(mut g) = shared.lock() {
                        g.phase = stage;
                    }
                    post_ui_msg(hwnd_raw, WM_APP_UPDATE_STATE);
                });

                match res {
                    Ok(()) => {
                        if let Ok(mut g) = shared.lock() {
                            g.phase = UpdatePhase::Applying { info: info.clone() };
                            g.busy = false;
                        }
                        post_ui_msg(hwnd_raw, WM_APP_UPDATE_STATE);
                        post_ui_msg(hwnd_raw, WM_APP_UPDATE_READY_TO_EXIT);
                    }
                    Err(err_msg) => {
                        let was_cancelled = cancel.load(Ordering::Acquire);
                        if let Ok(mut g) = shared.lock() {
                            g.busy = false;
                            if was_cancelled {
                                g.phase = UpdatePhase::Available(info.clone());
                            } else {
                                g.phase = UpdatePhase::Error {
                                    message: err_msg,
                                    release_url: info.release_url.clone(),
                                };
                            }
                        }
                        post_ui_msg(hwnd_raw, WM_APP_UPDATE_STATE);
                    }
                }
            });
    }

    pub fn cancel_download(&self) {
        self.cancel_download.store(true, Ordering::Release);
    }

    pub fn shutdown(&self) {
        self.shutdown.store(true, Ordering::Release);
        self.cancel_download.store(true, Ordering::Release);
    }
}

fn sleep_interruptible(total: Duration, stop: &AtomicBool) -> bool {
    let step = Duration::from_millis(500);
    let mut elapsed = Duration::ZERO;
    while elapsed < total {
        if stop.load(Ordering::Acquire) {
            return false;
        }
        let rem = total.saturating_sub(elapsed).min(step);
        thread::sleep(rem);
        elapsed += rem;
    }
    !stop.load(Ordering::Acquire)
}

fn post_ui_msg(hwnd_raw: isize, msg: u32) {
    if hwnd_raw != 0 {
        unsafe {
            let _ = PostMessageW(HWND(hwnd_raw as *mut c_void), msg, WPARAM(0), LPARAM(0));
        }
    }
}

fn run_check_sync(hwnd_raw: isize, shared: &Arc<Mutex<UpdateShared>>, manual: bool) {
    let acquired = {
        let Ok(mut g) = shared.lock() else {
            return;
        };
        if g.busy {
            false
        } else {
            g.busy = true;
            if manual {
                g.phase = UpdatePhase::Checking;
            }
            true
        }
    };
    if !acquired {
        return;
    }
    if manual {
        post_ui_msg(hwnd_raw, WM_APP_UPDATE_STATE);
    }
    run_check_already_marked_busy(hwnd_raw, shared, manual);
}

fn run_check_already_marked_busy(hwnd_raw: isize, shared: &Arc<Mutex<UpdateShared>>, manual: bool) {
    let repo = effective_repo_slug();
    let check_res = check_latest_release_sync(&repo);

    let mut notify_ui = manual;
    if let Ok(mut g) = shared.lock() {
        g.busy = false;
        match check_res {
            CheckOutcome::UpdateAvailable(info) => {
                let is_new_notification =
                    g.last_notified_version.as_deref() != Some(info.version.as_str());
                if !manual && is_new_notification {
                    g.last_notified_version = Some(info.version.clone());
                    g.pending_balloon = Some(info.clone());
                }
                g.available = Some(info.clone());
                g.phase = UpdatePhase::Available(info);
                notify_ui = true;
            }
            CheckOutcome::UpToDate { no_releases_yet } => {
                g.available = None;
                if manual {
                    g.phase = UpdatePhase::UpToDate { no_releases_yet };
                } else if matches!(g.phase, UpdatePhase::Available(_)) {
                    g.phase = UpdatePhase::Idle;
                    notify_ui = true;
                }
            }
            CheckOutcome::Error(msg) => {
                if manual {
                    g.phase = UpdatePhase::Error {
                        message: msg,
                        release_url: format!("https://github.com/{}/releases", repo),
                    };
                }
            }
        }
    }

    if notify_ui {
        post_ui_msg(hwnd_raw, WM_APP_UPDATE_STATE);
    }
}

// =============================================================================
// Settings in HKCU\Software\MediaPeek
// =============================================================================

pub fn is_auto_update_enabled() -> bool {
    unsafe {
        let subkey = to_wide_null(SETTINGS_SUBKEY);
        let name = to_wide_null(VALUE_AUTO_UPDATE);
        let mut hkey = HKEY::default();
        if RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(subkey.as_ptr()),
            0,
            KEY_READ,
            &mut hkey,
        )
        .is_err()
        {
            return true;
        }
        let mut reg_type = REG_VALUE_TYPE::default();
        let mut val: u32 = 1;
        let mut len = std::mem::size_of::<u32>() as u32;
        let ok = RegQueryValueExW(
            hkey,
            PCWSTR(name.as_ptr()),
            None,
            Some(&mut reg_type),
            Some(&mut val as *mut u32 as *mut u8),
            Some(&mut len),
        )
        .is_ok();
        let _ = RegCloseKey(hkey);
        if ok && reg_type == REG_DWORD {
            val != 0
        } else {
            true
        }
    }
}

pub fn set_auto_update_enabled(enabled: bool) -> bool {
    unsafe {
        let subkey = to_wide_null(SETTINGS_SUBKEY);
        let name = to_wide_null(VALUE_AUTO_UPDATE);
        let mut hkey = HKEY::default();
        if RegCreateKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(subkey.as_ptr()),
            0,
            PCWSTR::null(),
            REG_OPTION_NON_VOLATILE,
            KEY_WRITE,
            None,
            &mut hkey,
            None,
        )
        .is_err()
        {
            return false;
        }
        let val: u32 = if enabled { 1 } else { 0 };
        let bytes = val.to_le_bytes();
        let ok = RegSetValueExW(hkey, PCWSTR(name.as_ptr()), 0, REG_DWORD, Some(&bytes)).is_ok();
        let _ = RegCloseKey(hkey);
        ok
    }
}

pub fn effective_repo_slug() -> String {
    if let Some(custom) = read_reg_string(HKEY_CURRENT_USER, SETTINGS_SUBKEY, VALUE_UPDATE_REPO, 0)
    {
        let trimmed = custom.trim().trim_matches('/');
        if trimmed.contains('/') && !trimmed.contains(' ') {
            return trimmed.to_string();
        }
    }
    DEFAULT_GITHUB_REPO.to_string()
}

pub fn open_release_page(url: &str) {
    if url.trim().is_empty() {
        return;
    }
    let wide = to_wide_null(url);
    unsafe {
        let _ = ShellExecuteW(
            HWND::default(),
            w!("open"),
            PCWSTR(wide.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        );
    }
}

fn read_reg_string(root: HKEY, subkey: &str, value_name: &str, extra_flags: u32) -> Option<String> {
    unsafe {
        let sub = to_wide_null(subkey);
        let name = to_wide_null(value_name);
        let mut hkey = HKEY::default();
        let access = windows::Win32::System::Registry::REG_SAM_FLAGS(KEY_READ.0 | extra_flags);
        if RegOpenKeyExW(root, PCWSTR(sub.as_ptr()), 0, access, &mut hkey).is_err() {
            return None;
        }
        let mut reg_type = REG_VALUE_TYPE::default();
        let mut data_len = 0u32;
        let ok = RegQueryValueExW(
            hkey,
            PCWSTR(name.as_ptr()),
            None,
            Some(&mut reg_type),
            None,
            Some(&mut data_len),
        )
        .is_ok();
        if !ok
            || (reg_type != REG_SZ && reg_type != REG_EXPAND_SZ)
            || data_len <= 2
            || data_len > 8192
        {
            let _ = RegCloseKey(hkey);
            return None;
        }
        let mut buf = vec![0u16; (data_len as usize).div_ceil(2)];
        let mut actual_len = (buf.len() * std::mem::size_of::<u16>()) as u32;
        let read_ok = RegQueryValueExW(
            hkey,
            PCWSTR(name.as_ptr()),
            None,
            Some(&mut reg_type),
            Some(buf.as_mut_ptr() as *mut u8),
            Some(&mut actual_len),
        )
        .is_ok();
        let _ = RegCloseKey(hkey);
        if !read_ok {
            return None;
        }
        let chars = (actual_len as usize / 2).min(buf.len());
        let end = buf[..chars].iter().position(|&c| c == 0).unwrap_or(chars);
        let s = String::from_utf16_lossy(&buf[..end]).trim().to_string();
        if s.is_empty() {
            None
        } else {
            Some(s)
        }
    }
}

// =============================================================================
// SemVer comparison
// =============================================================================

pub fn parse_semver(version_text: &str) -> Option<(u32, u32, u32)> {
    let s = version_text.trim();
    let s = s.strip_prefix('v').or_else(|| s.strip_prefix('V')).unwrap_or(s);
    // Strip optional pre-release/build suffix for numeric triple comparison
    let core = s.split(['-', '+']).next().unwrap_or(s);
    let mut parts = [0u32; 3];
    let mut count = 0usize;
    for token in core.split('.') {
        if count >= 3 || token.is_empty() || !token.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        parts[count] = token.parse::<u32>().ok()?;
        count += 1;
    }
    if count == 0 {
        return None;
    }
    Some((parts[0], parts[1], parts[2]))
}

pub fn is_version_newer(candidate: &str, current: &str) -> bool {
    let Some(c) = parse_semver(candidate) else {
        return false;
    };
    let Some(cur) = parse_semver(current) else {
        return false;
    };
    c > cur
}

// =============================================================================
// Installation mode detection (MSI vs Portable)
// =============================================================================

fn current_exe_path() -> Option<PathBuf> {
    let mut buf = vec![0u16; 1024];
    loop {
        let len = unsafe { GetModuleFileNameW(None, &mut buf) } as usize;
        if len == 0 {
            return None;
        }
        if len < buf.len() {
            return Some(PathBuf::from(String::from_utf16_lossy(&buf[..len])));
        }
        if buf.len() >= 32768 {
            return None;
        }
        buf.resize(buf.len() * 2, 0);
    }
}

fn normalize_dir_for_compare(p: &Path) -> String {
    let mut s = p.to_string_lossy().replace('/', "\\");
    while s.len() > 3 && s.ends_with('\\') {
        s.pop();
    }
    s.to_ascii_lowercase()
}

pub fn is_installed_via_msi() -> bool {
    let Some(install_dir) = read_reg_string(
        HKEY_LOCAL_MACHINE,
        SETTINGS_SUBKEY,
        "InstallDir",
        KEY_WOW64_64KEY.0,
    ) else {
        return false;
    };
    let Some(exe_path) = current_exe_path() else {
        return false;
    };
    let Some(exe_dir) = exe_path.parent() else {
        return false;
    };
    normalize_dir_for_compare(exe_dir) == normalize_dir_for_compare(Path::new(&install_dir))
}

fn can_write_to_dir(dir: &Path) -> bool {
    let probe = dir.join(format!(".mediapeek_write_probe_{}.tmp", std::process::id()));
    match File::create(&probe) {
        Ok(f) => {
            drop(f);
            let _ = fs::remove_file(&probe);
            true
        }
        Err(_) => false,
    }
}

fn should_prefer_msi(msi_available: bool, zip_available: bool) -> bool {
    let msi_installed = is_installed_via_msi();
    let writable = current_exe_path()
        .and_then(|p| p.parent().map(can_write_to_dir))
        .unwrap_or(false);

    if msi_installed || !writable {
        msi_available || !zip_available
    } else {
        !zip_available && msi_available
    }
}

// =============================================================================
// GitHub Releases check
// =============================================================================

enum CheckOutcome {
    UpdateAvailable(UpdateInfo),
    UpToDate { no_releases_yet: bool },
    Error(String),
}

fn check_latest_release_sync(repo_slug: &str) -> CheckOutcome {
    let api_url = format!("https://api.github.com/repos/{}/releases/latest", repo_slug);
    let headers = "Accept: application/vnd.github+json\r\nX-GitHub-Api-Version: 2022-11-28\r\n";

    let resp = match http_get_string(&api_url, Some(headers), 2 * 1024 * 1024) {
        Ok(r) => r,
        Err(e) => return CheckOutcome::Error(e),
    };

    if resp.status_code == 404 {
        return CheckOutcome::UpToDate {
            no_releases_yet: true,
        };
    }
    if resp.status_code == 403 || resp.status_code == 429 {
        return CheckOutcome::Error(
            "Límite de consultas de GitHub alcanzado. Intentá más tarde.".to_string(),
        );
    }
    if !(200..300).contains(&resp.status_code) {
        return CheckOutcome::Error(format!(
            "GitHub respondió con código HTTP {}.",
            resp.status_code
        ));
    }

    match parse_github_release_json(&resp.body, repo_slug) {
        Ok(None) => CheckOutcome::UpToDate {
            no_releases_yet: false,
        },
        Ok(Some(mut info)) => {
            info.will_use_msi = should_prefer_msi(
                !info.msi_download_url.is_empty(),
                !info.zip_download_url.is_empty(),
            );
            if is_version_newer(&info.version, CURRENT_VERSION) {
                CheckOutcome::UpdateAvailable(info)
            } else {
                CheckOutcome::UpToDate {
                    no_releases_yet: false,
                }
            }
        }
        Err(e) => CheckOutcome::Error(e),
    }
}

fn parse_github_release_json(body: &str, repo_slug: &str) -> Result<Option<UpdateInfo>, String> {
    let root = parse_json(body)
        .ok_or_else(|| "No se pudo interpretar la respuesta de GitHub.".to_string())?;
    let JsonValue::Object(_) = root else {
        return Err("La respuesta de GitHub no tiene formato de objeto JSON.".to_string());
    };

    if root.get("draft").and_then(JsonValue::as_bool).unwrap_or(false) {
        return Ok(None);
    }

    let tag_name = root
        .get("tag_name")
        .and_then(JsonValue::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "La release de GitHub no contiene un tag válido.".to_string())?
        .to_string();

    let version = tag_name
        .strip_prefix('v')
        .or_else(|| tag_name.strip_prefix('V'))
        .unwrap_or(&tag_name)
        .to_string();

    let release_name = root
        .get("name")
        .and_then(JsonValue::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
        .unwrap_or_else(|| format!("MediaPeek {}", tag_name));

    let release_url = root
        .get("html_url")
        .and_then(JsonValue::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
        .unwrap_or_else(|| format!("https://github.com/{}/releases", repo_slug));

    let mut info = UpdateInfo {
        version,
        tag_name,
        release_name,
        release_url,
        msi_asset_name: String::new(),
        msi_download_url: String::new(),
        msi_size: 0,
        zip_asset_name: String::new(),
        zip_download_url: String::new(),
        zip_size: 0,
        checksums_url: String::new(),
        will_use_msi: false,
    };

    if let Some(JsonValue::Array(assets)) = root.get("assets") {
        for asset in assets {
            let Some(name) = asset.get("name").and_then(JsonValue::as_str) else {
                continue;
            };
            let Some(url) = asset.get("browser_download_url").and_then(JsonValue::as_str) else {
                continue;
            };
            let size = asset.get("size").and_then(JsonValue::as_u64).unwrap_or(0);
            let lower = name.to_ascii_lowercase();

            if lower.ends_with(".msi") {
                if info.msi_download_url.is_empty() || lower.contains("x64") {
                    info.msi_asset_name = name.to_string();
                    info.msi_download_url = url.to_string();
                    info.msi_size = size;
                }
            } else if lower.ends_with(".zip") {
                if info.zip_download_url.is_empty() || lower.contains("x64") {
                    info.zip_asset_name = name.to_string();
                    info.zip_download_url = url.to_string();
                    info.zip_size = size;
                }
            } else if lower == "sha256sums.txt" {
                info.checksums_url = url.to_string();
            }
        }
    }

    Ok(Some(info))
}

// =============================================================================
// Download, SHA-256 verification, and installer launch
// =============================================================================

fn download_and_apply_sync<F>(
    info: &UpdateInfo,
    cancel: &AtomicBool,
    mut on_stage: F,
) -> Result<(), String>
where
    F: FnMut(UpdatePhase),
{
    let exe_path =
        current_exe_path().ok_or_else(|| "No se pudo determinar la ruta de MediaPeek.exe.".to_string())?;
    let exe_dir = exe_path
        .parent()
        .ok_or_else(|| "No se pudo determinar la carpeta de MediaPeek.exe.".to_string())?;

    let msi_installed = is_installed_via_msi();
    let writable = can_write_to_dir(exe_dir);

    let (use_msi, download_url, asset_name, expected_size) = if msi_installed || !writable {
        if !info.msi_download_url.is_empty() {
            (
                true,
                info.msi_download_url.as_str(),
                info.msi_asset_name.as_str(),
                info.msi_size,
            )
        } else if writable && !info.zip_download_url.is_empty() {
            (
                false,
                info.zip_download_url.as_str(),
                info.zip_asset_name.as_str(),
                info.zip_size,
            )
        } else {
            return Err("La release no incluye un instalador .msi descargable.".to_string());
        }
    } else if !info.zip_download_url.is_empty() {
        (
            false,
            info.zip_download_url.as_str(),
            info.zip_asset_name.as_str(),
            info.zip_size,
        )
    } else if !info.msi_download_url.is_empty() {
        (
            true,
            info.msi_download_url.as_str(),
            info.msi_asset_name.as_str(),
            info.msi_size,
        )
    } else {
        return Err("La release no incluye un archivo .msi ni .zip descargable.".to_string());
    };

    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let work_dir = std::env::temp_dir().join(format!("MediaPeekUpdate_{}", stamp));
    fs::create_dir_all(&work_dir)
        .map_err(|_| "No se pudo crear la carpeta temporal de actualización.".to_string())?;

    let local_asset = work_dir.join(asset_name);

    let mut last_reported_pct: u64 = u64::MAX;
    let dl_res = http_download_to_file(
        download_url,
        &local_asset,
        expected_size,
        cancel,
        |downloaded, total| {
            let pct = if total > 0 {
                (downloaded.saturating_mul(100) / total).min(100)
            } else {
                downloaded / (64 * 1024)
            };
            if pct != last_reported_pct {
                last_reported_pct = pct;
                on_stage(UpdatePhase::Downloading {
                    info: info.clone(),
                    downloaded,
                    total,
                });
            }
        },
    );

    if let Err(e) = dl_res {
        let _ = fs::remove_dir_all(&work_dir);
        return Err(e);
    }

    if !info.checksums_url.is_empty() {
        on_stage(UpdatePhase::Verifying { info: info.clone() });
        if let Err(e) = verify_optional_checksum(&info.checksums_url, asset_name, &local_asset) {
            let _ = fs::remove_dir_all(&work_dir);
            return Err(e);
        }
    }

    on_stage(UpdatePhase::Applying { info: info.clone() });

    let script_path = work_dir.join("apply-update.ps1");
    let pid = std::process::id();
    let ps_script = build_apply_script(use_msi, pid, &local_asset, &exe_path, exe_dir, &work_dir);

    if write_utf8_bom_file(&script_path, &ps_script).is_err() {
        let _ = fs::remove_dir_all(&work_dir);
        return Err("No se pudo preparar el script de actualización.".to_string());
    }

    if !launch_hidden_powershell(&script_path) {
        let _ = fs::remove_dir_all(&work_dir);
        return Err("No se pudo iniciar el proceso de actualización.".to_string());
    }

    Ok(())
}

fn escape_ps_single_quote(s: &str) -> String {
    s.replace('\'', "''")
}

fn build_apply_script(
    use_msi: bool,
    current_pid: u32,
    local_asset: &Path,
    exe_path: &Path,
    exe_dir: &Path,
    work_dir: &Path,
) -> String {
    let asset_s = escape_ps_single_quote(&local_asset.to_string_lossy());
    let work_s = escape_ps_single_quote(&work_dir.to_string_lossy());

    if use_msi {
        format!(
            concat!(
                "$ErrorActionPreference = 'SilentlyContinue'\r\n",
                "$pidToWait = {pid}\r\n",
                "try {{ Wait-Process -Id $pidToWait -Timeout 20 -ErrorAction SilentlyContinue }} catch {{}}\r\n",
                "$msiPath = '{asset}'\r\n",
                "$msiArgs = '/i \"' + $msiPath + '\" /passive'\r\n",
                "$p = Start-Process -FilePath 'msiexec.exe' -ArgumentList $msiArgs -Wait -PassThru\r\n",
                "if ($p -and ($p.ExitCode -eq 0 -or $p.ExitCode -eq 3010)) {{\r\n",
                "    $installDir = (Get-ItemProperty -Path 'HKLM:\\Software\\MediaPeek' -Name 'InstallDir' -ErrorAction SilentlyContinue).InstallDir\r\n",
                "    if ([string]::IsNullOrWhiteSpace($installDir)) {{ $installDir = Join-Path $env:ProgramFiles 'MediaPeek' }}\r\n",
                "    $exe = Join-Path $installDir 'MediaPeek.exe'\r\n",
                "    if (Test-Path -LiteralPath $exe) {{ Start-Process -FilePath $exe -WorkingDirectory $installDir }}\r\n",
                "}}\r\n",
                "Remove-Item -LiteralPath '{work}' -Recurse -Force -ErrorAction SilentlyContinue\r\n"
            ),
            pid = current_pid,
            asset = asset_s,
            work = work_s
        )
    } else {
        let extract_s = escape_ps_single_quote(&work_dir.join("extracted").to_string_lossy());
        let target_exe_s = escape_ps_single_quote(&exe_path.to_string_lossy());
        let target_dir_s = escape_ps_single_quote(&exe_dir.to_string_lossy());
        format!(
            concat!(
                "$ErrorActionPreference = 'Stop'\r\n",
                "$pidToWait = {pid}\r\n",
                "try {{ Wait-Process -Id $pidToWait -Timeout 20 -ErrorAction SilentlyContinue }} catch {{}}\r\n",
                "Start-Sleep -Milliseconds 250\r\n",
                "$zipPath = '{asset}'\r\n",
                "$extractDir = '{extract}'\r\n",
                "$targetExe = '{target_exe}'\r\n",
                "$targetDir = '{target_dir}'\r\n",
                "Expand-Archive -LiteralPath $zipPath -DestinationPath $extractDir -Force\r\n",
                "$newExe = Get-ChildItem -LiteralPath $extractDir -Recurse -Filter 'MediaPeek.exe' | Select-Object -First 1\r\n",
                "if (-not $newExe) {{ throw 'No se encontró MediaPeek.exe en el paquete ZIP.' }}\r\n",
                "$copied = $false\r\n",
                "for ($i = 0; $i -lt 30; $i++) {{\r\n",
                "    try {{\r\n",
                "        Copy-Item -LiteralPath $newExe.FullName -Destination $targetExe -Force\r\n",
                "        $copied = $true\r\n",
                "        break\r\n",
                "    }} catch {{\r\n",
                "        Start-Sleep -Milliseconds 300\r\n",
                "    }}\r\n",
                "}}\r\n",
                "if ($copied) {{ Start-Process -FilePath $targetExe -WorkingDirectory $targetDir }}\r\n",
                "Remove-Item -LiteralPath '{work}' -Recurse -Force -ErrorAction SilentlyContinue\r\n"
            ),
            pid = current_pid,
            asset = asset_s,
            extract = extract_s,
            target_exe = target_exe_s,
            target_dir = target_dir_s,
            work = work_s
        )
    }
}

fn write_utf8_bom_file(path: &Path, text: &str) -> std::io::Result<()> {
    let mut f = File::create(path)?;
    f.write_all(&[0xEF, 0xBB, 0xBF])?;
    f.write_all(text.as_bytes())?;
    Ok(())
}

fn launch_hidden_powershell(script_path: &Path) -> bool {
    Command::new("powershell.exe")
        .args([
            "-NoProfile",
            "-ExecutionPolicy",
            "Bypass",
            "-WindowStyle",
            "Hidden",
            "-File",
        ])
        .arg(script_path)
        .current_dir(std::env::temp_dir())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .is_ok()
}

// =============================================================================
// SHA-256 verification via Windows CNG (bcrypt.dll)
// =============================================================================

fn compute_file_sha256_hex(path: &Path) -> Result<String, String> {
    let mut file =
        File::open(path).map_err(|_| "No se pudo abrir el archivo descargado para SHA-256.".to_string())?;

    unsafe {
        let mut h_alg = BCRYPT_ALG_HANDLE::default();
        let st = BCryptOpenAlgorithmProvider(
            &mut h_alg,
            BCRYPT_SHA256_ALGORITHM,
            PCWSTR::null(),
            BCRYPT_OPEN_ALGORITHM_PROVIDER_FLAGS(0),
        );
        if st.0 != 0 {
            return Err("No se pudo inicializar SHA-256 en Windows CNG.".to_string());
        }

        struct AlgGuard(BCRYPT_ALG_HANDLE);
        impl Drop for AlgGuard {
            fn drop(&mut self) {
                unsafe {
                    let _ = BCryptCloseAlgorithmProvider(self.0, 0);
                }
            }
        }
        let _alg_guard = AlgGuard(h_alg);

        let mut obj_len_bytes = [0u8; 4];
        let mut cb_result = 0u32;
        if BCryptGetProperty(
            BCRYPT_HANDLE(h_alg.0),
            BCRYPT_OBJECT_LENGTH,
            Some(&mut obj_len_bytes),
            &mut cb_result,
            0,
        )
        .0 != 0
        {
            return Err("No se pudo consultar el tamaño de objeto SHA-256.".to_string());
        }
        let obj_len = u32::from_le_bytes(obj_len_bytes) as usize;

        let mut hash_len_bytes = [0u8; 4];
        if BCryptGetProperty(
            BCRYPT_HANDLE(h_alg.0),
            BCRYPT_HASH_LENGTH,
            Some(&mut hash_len_bytes),
            &mut cb_result,
            0,
        )
        .0 != 0
        {
            return Err("No se pudo consultar la longitud de hash SHA-256.".to_string());
        }
        let hash_len = u32::from_le_bytes(hash_len_bytes) as usize;

        let mut hash_obj = vec![0u8; obj_len];
        let mut hash_out = vec![0u8; hash_len];
        let mut h_hash = BCRYPT_HASH_HANDLE::default();
        if BCryptCreateHash(h_alg, &mut h_hash, Some(&mut hash_obj), None, 0).0 != 0 {
            return Err("No se pudo crear el contexto SHA-256.".to_string());
        }

        struct HashGuard(BCRYPT_HASH_HANDLE);
        impl Drop for HashGuard {
            fn drop(&mut self) {
                unsafe {
                    let _ = BCryptDestroyHash(self.0);
                }
            }
        }
        let _hash_guard = HashGuard(h_hash);

        let mut buf = vec![0u8; 64 * 1024];
        loop {
            let n = file
                .read(&mut buf)
                .map_err(|_| "Error leyendo el archivo para calcular SHA-256.".to_string())?;
            if n == 0 {
                break;
            }
            if BCryptHashData(h_hash, &buf[..n], 0).0 != 0 {
                return Err("Error calculando SHA-256.".to_string());
            }
        }

        if BCryptFinishHash(h_hash, &mut hash_out, 0).0 != 0 {
            return Err("Error finalizando el cálculo SHA-256.".to_string());
        }

        const HEX: &[u8; 16] = b"0123456789abcdef";
        let mut hex = String::with_capacity(hash_out.len() * 2);
        for b in hash_out {
            hex.push(HEX[(b >> 4) as usize] as char);
            hex.push(HEX[(b & 0x0F) as usize] as char);
        }
        Ok(hex)
    }
}

fn find_expected_sha256(sums_text: &str, asset_name: &str) -> Option<String> {
    let target = asset_name.to_ascii_lowercase();
    for raw_line in sums_text.lines() {
        let line = raw_line.trim_start_matches('\u{FEFF}').trim();
        if line.is_empty() {
            continue;
        }
        let mut parts = line.splitn(2, |c: char| c == ' ' || c == '\t');
        let hash_part = parts.next()?.trim();
        let name_part = parts.next()?.trim().trim_start_matches('*');
        if hash_part.len() != 64 || !hash_part.bytes().all(|b| b.is_ascii_hexdigit()) {
            continue;
        }
        let file_name = Path::new(name_part)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or(name_part);
        if file_name.to_ascii_lowercase() == target {
            return Some(hash_part.to_ascii_lowercase());
        }
    }
    None
}

fn verify_optional_checksum(
    checksums_url: &str,
    asset_name: &str,
    local_path: &Path,
) -> Result<(), String> {
    if checksums_url.is_empty() {
        return Ok(());
    }
    let resp = http_get_string(checksums_url, None, 256 * 1024).map_err(|_| {
        "No se pudo descargar SHA256SUMS.txt para verificar la integridad.".to_string()
    })?;
    if !(200..300).contains(&resp.status_code) {
        return Err(
            "No se pudo descargar SHA256SUMS.txt para verificar la integridad.".to_string(),
        );
    }
    let Some(expected) = find_expected_sha256(&resp.body, asset_name) else {
        return Ok(());
    };
    let actual = compute_file_sha256_hex(local_path)?;
    if actual != expected {
        return Err("La verificación SHA-256 falló. El archivo podría estar dañado.".to_string());
    }
    Ok(())
}

// =============================================================================
// Native WinHTTP client (HTTPS + redirects + streaming progress)
// =============================================================================

struct WinHttpHandle(*mut c_void);

impl WinHttpHandle {
    fn new(raw: *mut c_void) -> Option<Self> {
        if raw.is_null() {
            None
        } else {
            Some(Self(raw))
        }
    }
}

impl Drop for WinHttpHandle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                let _ = WinHttpCloseHandle(self.0);
            }
            self.0 = std::ptr::null_mut();
        }
    }
}

struct CrackedUrl {
    host: String,
    port: u16,
    path_and_query: String,
    is_https: bool,
}

fn crack_url(url: &str) -> Option<CrackedUrl> {
    let url_w: Vec<u16> = url.encode_utf16().collect();
    let mut host_buf = vec![0u16; 512];
    let mut path_buf = vec![0u16; 2048];
    let mut extra_buf = vec![0u16; 1024];

    let mut uc = URL_COMPONENTS {
        dwStructSize: std::mem::size_of::<URL_COMPONENTS>() as u32,
        lpszHostName: PWSTR(host_buf.as_mut_ptr()),
        dwHostNameLength: host_buf.len() as u32,
        lpszUrlPath: PWSTR(path_buf.as_mut_ptr()),
        dwUrlPathLength: path_buf.len() as u32,
        lpszExtraInfo: PWSTR(extra_buf.as_mut_ptr()),
        dwExtraInfoLength: extra_buf.len() as u32,
        ..Default::default()
    };

    unsafe {
        WinHttpCrackUrl(&url_w, 0, &mut uc).ok()?;
    }

    if uc.dwHostNameLength == 0 {
        return None;
    }

    let host = String::from_utf16_lossy(&host_buf[..uc.dwHostNameLength as usize]);
    let mut path_and_query = if uc.dwUrlPathLength > 0 {
        String::from_utf16_lossy(&path_buf[..uc.dwUrlPathLength as usize])
    } else {
        "/".to_string()
    };
    if uc.dwExtraInfoLength > 0 {
        path_and_query.push_str(&String::from_utf16_lossy(
            &extra_buf[..uc.dwExtraInfoLength as usize],
        ));
    }

    Some(CrackedUrl {
        host,
        port: uc.nPort,
        path_and_query,
        is_https: uc.nScheme == WINHTTP_INTERNET_SCHEME(INTERNET_SCHEME_HTTPS),
    })
}

fn open_winhttp_session() -> Option<WinHttpHandle> {
    let ua = to_wide_null(&format!("MediaPeek/{}", CURRENT_VERSION));
    unsafe {
        let raw = WinHttpOpen(
            PCWSTR(ua.as_ptr()),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        );
        if let Some(h) = WinHttpHandle::new(raw) {
            return Some(h);
        }
        let fallback = WinHttpOpen(
            PCWSTR(ua.as_ptr()),
            WINHTTP_ACCESS_TYPE_DEFAULT_PROXY,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        );
        WinHttpHandle::new(fallback)
    }
}

struct HttpStringResponse {
    status_code: u32,
    body: String,
}

fn http_get_string(
    url: &str,
    extra_headers: Option<&str>,
    max_bytes: usize,
) -> Result<HttpStringResponse, String> {
    let parsed = crack_url(url).ok_or_else(|| "URL inválida.".to_string())?;
    let session = open_winhttp_session().ok_or_else(|| "No se pudo inicializar WinHTTP.".to_string())?;

    unsafe {
        let _ = WinHttpSetTimeouts(session.0, 10_000, 10_000, 15_000, 20_000);

        let host_w = to_wide_null(&parsed.host);
        let connect = WinHttpHandle::new(WinHttpConnect(
            session.0,
            PCWSTR(host_w.as_ptr()),
            parsed.port,
            0,
        ))
        .ok_or_else(|| "No se pudo conectar con GitHub.".to_string())?;

        let path_w = to_wide_null(&parsed.path_and_query);
        let flags = if parsed.is_https {
            WINHTTP_FLAG_SECURE
        } else {
            WINHTTP_OPEN_REQUEST_FLAGS(0)
        };
        let request = WinHttpHandle::new(WinHttpOpenRequest(
            connect.0,
            w!("GET"),
            PCWSTR(path_w.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            std::ptr::null(),
            flags,
        ))
        .ok_or_else(|| "No se pudo crear la solicitud HTTP.".to_string())?;

        let redirect_policy = WINHTTP_OPTION_REDIRECT_POLICY_ALWAYS.to_le_bytes();
        let _ = WinHttpSetOption(
            Some(request.0),
            WINHTTP_OPTION_REDIRECT_POLICY,
            Some(&redirect_policy),
        );

        if let Some(hdrs) = extra_headers {
            if !hdrs.is_empty() {
                let hdrs_w: Vec<u16> = hdrs.encode_utf16().collect();
                let _ = WinHttpAddRequestHeaders(request.0, &hdrs_w, WINHTTP_ADDREQ_FLAG_ADD);
            }
        }

        if WinHttpSendRequest(request.0, None, None, 0, 0, 0).is_err()
            || WinHttpReceiveResponse(request.0, std::ptr::null_mut()).is_err()
        {
            let err = GetLastError().0;
            return Err(format!("Error de conexión al consultar GitHub ({}).", err));
        }

        let mut status_code: u32 = 0;
        let mut status_len = std::mem::size_of::<u32>() as u32;
        let mut header_idx = 0u32;
        let _ = WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some(&mut status_code as *mut u32 as *mut c_void),
            &mut status_len,
            &mut header_idx,
        );

        let mut raw_body = Vec::new();
        let mut chunk = vec![0u8; 16 * 1024];
        loop {
            let mut available = 0u32;
            if WinHttpQueryDataAvailable(request.0, &mut available).is_err() {
                return Err("Error al leer la respuesta del servidor.".to_string());
            }
            if available == 0 {
                break;
            }
            let to_read = (available as usize).min(chunk.len()) as u32;
            let mut bytes_read = 0u32;
            if WinHttpReadData(
                request.0,
                chunk.as_mut_ptr() as *mut c_void,
                to_read,
                &mut bytes_read,
            )
            .is_err()
            {
                return Err("Error durante la lectura de datos.".to_string());
            }
            if bytes_read == 0 {
                break;
            }
            if raw_body.len() + bytes_read as usize > max_bytes {
                return Err("La respuesta del servidor excede el tamaño permitido.".to_string());
            }
            raw_body.extend_from_slice(&chunk[..bytes_read as usize]);
        }

        let body = String::from_utf8_lossy(&raw_body).into_owned();
        Ok(HttpStringResponse { status_code, body })
    }
}

fn http_download_to_file<F>(
    url: &str,
    dest_path: &Path,
    expected_size_hint: u64,
    cancel: &AtomicBool,
    mut on_progress: F,
) -> Result<(), String>
where
    F: FnMut(u64, u64),
{
    let parsed = crack_url(url).ok_or_else(|| "URL de descarga inválida.".to_string())?;
    let session = open_winhttp_session().ok_or_else(|| "No se pudo inicializar WinHTTP.".to_string())?;

    unsafe {
        let _ = WinHttpSetTimeouts(session.0, 15_000, 15_000, 30_000, 60_000);

        let host_w = to_wide_null(&parsed.host);
        let connect = WinHttpHandle::new(WinHttpConnect(
            session.0,
            PCWSTR(host_w.as_ptr()),
            parsed.port,
            0,
        ))
        .ok_or_else(|| "No se pudo conectar para descargar la actualización.".to_string())?;

        let path_w = to_wide_null(&parsed.path_and_query);
        let flags = if parsed.is_https {
            WINHTTP_FLAG_SECURE
        } else {
            WINHTTP_OPEN_REQUEST_FLAGS(0)
        };
        let request = WinHttpHandle::new(WinHttpOpenRequest(
            connect.0,
            w!("GET"),
            PCWSTR(path_w.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            std::ptr::null(),
            flags,
        ))
        .ok_or_else(|| "No se pudo iniciar la descarga.".to_string())?;

        let redirect_policy = WINHTTP_OPTION_REDIRECT_POLICY_ALWAYS.to_le_bytes();
        let _ = WinHttpSetOption(
            Some(request.0),
            WINHTTP_OPTION_REDIRECT_POLICY,
            Some(&redirect_policy),
        );

        if WinHttpSendRequest(request.0, None, None, 0, 0, 0).is_err()
            || WinHttpReceiveResponse(request.0, std::ptr::null_mut()).is_err()
        {
            let err = GetLastError().0;
            return Err(format!("Error de red al descargar ({}).", err));
        }

        let mut status_code: u32 = 0;
        let mut status_len = std::mem::size_of::<u32>() as u32;
        let mut header_idx = 0u32;
        let _ = WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some(&mut status_code as *mut u32 as *mut c_void),
            &mut status_len,
            &mut header_idx,
        );
        if !(200..300).contains(&status_code) {
            return Err(format!(
                "El servidor devolvió HTTP {} al descargar.",
                status_code
            ));
        }

        let mut total_bytes = expected_size_hint;
        let mut len_buf = [0u16; 64];
        let mut len_bytes = (len_buf.len() * 2) as u32;
        let mut cl_idx = 0u32;
        if WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_CONTENT_LENGTH,
            PCWSTR::null(),
            Some(len_buf.as_mut_ptr() as *mut c_void),
            &mut len_bytes,
            &mut cl_idx,
        )
        .is_ok()
        {
            let chars = (len_bytes as usize / 2).min(len_buf.len());
            let end = len_buf[..chars]
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(chars);
            if let Ok(parsed_len) = String::from_utf16_lossy(&len_buf[..end])
                .trim()
                .parse::<u64>()
            {
                if parsed_len > 0 {
                    total_bytes = parsed_len;
                }
            }
        }

        let mut file = File::create(dest_path)
            .map_err(|_| "No se pudo crear el archivo temporal de descarga.".to_string())?;
        let mut buf = vec![0u8; 32 * 1024];
        let mut downloaded = 0u64;
        on_progress(0, total_bytes);

        loop {
            if cancel.load(Ordering::Acquire) {
                drop(file);
                let _ = fs::remove_file(dest_path);
                return Err("Descarga cancelada.".to_string());
            }

            let mut available = 0u32;
            if WinHttpQueryDataAvailable(request.0, &mut available).is_err() {
                drop(file);
                let _ = fs::remove_file(dest_path);
                return Err("Se interrumpió la descarga.".to_string());
            }
            if available == 0 {
                break;
            }

            let to_read = (available as usize).min(buf.len()) as u32;
            let mut bytes_read = 0u32;
            if WinHttpReadData(
                request.0,
                buf.as_mut_ptr() as *mut c_void,
                to_read,
                &mut bytes_read,
            )
            .is_err()
            {
                drop(file);
                let _ = fs::remove_file(dest_path);
                return Err("Error al leer datos de la descarga.".to_string());
            }
            if bytes_read == 0 {
                break;
            }
            if file.write_all(&buf[..bytes_read as usize]).is_err() {
                drop(file);
                let _ = fs::remove_file(dest_path);
                return Err("Error al guardar el archivo descargado.".to_string());
            }
            downloaded = downloaded.saturating_add(bytes_read as u64);
            on_progress(downloaded, total_bytes);
        }

        drop(file);
        if downloaded == 0 {
            let _ = fs::remove_file(dest_path);
            return Err("El archivo descargado está vacío.".to_string());
        }
        Ok(())
    }
}

// =============================================================================
// Minimal RFC-8259 JSON parser (zero external dependencies)
// =============================================================================

#[derive(Debug, Clone, PartialEq)]
enum JsonValue {
    Null,
    Bool(bool),
    Number(f64),
    String(String),
    Array(Vec<JsonValue>),
    Object(BTreeMap<String, JsonValue>),
}

impl JsonValue {
    fn get(&self, key: &str) -> Option<&JsonValue> {
        match self {
            JsonValue::Object(map) => map.get(key),
            _ => None,
        }
    }

    fn as_str(&self) -> Option<&str> {
        match self {
            JsonValue::String(s) => Some(s.as_str()),
            _ => None,
        }
    }

    fn as_bool(&self) -> Option<bool> {
        match self {
            JsonValue::Bool(b) => Some(*b),
            _ => None,
        }
    }

    fn as_u64(&self) -> Option<u64> {
        match self {
            JsonValue::Number(n) if *n >= 0.0 => Some(*n as u64),
            _ => None,
        }
    }
}

struct JsonParser<'a> {
    bytes: &'a [u8],
    pos: usize,
}

fn parse_json(input: &str) -> Option<JsonValue> {
    let mut p = JsonParser {
        bytes: input.as_bytes(),
        pos: 0,
    };
    p.skip_ws();
    let val = p.parse_value(0)?;
    p.skip_ws();
    if p.pos == p.bytes.len() {
        Some(val)
    } else {
        None
    }
}

impl<'a> JsonParser<'a> {
    const MAX_DEPTH: usize = 64;

    fn skip_ws(&mut self) {
        while self.pos < self.bytes.len() {
            match self.bytes[self.pos] {
                b' ' | b'\t' | b'\r' | b'\n' => self.pos += 1,
                _ => break,
            }
        }
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn parse_value(&mut self, depth: usize) -> Option<JsonValue> {
        if depth > Self::MAX_DEPTH {
            return None;
        }
        self.skip_ws();
        match self.peek()? {
            b'"' => self.parse_string().map(JsonValue::String),
            b'{' => self.parse_object(depth + 1),
            b'[' => self.parse_array(depth + 1),
            b't' => self.consume_lit(b"true").map(|()| JsonValue::Bool(true)),
            b'f' => self.consume_lit(b"false").map(|()| JsonValue::Bool(false)),
            b'n' => self.consume_lit(b"null").map(|()| JsonValue::Null),
            b'-' | b'0'..=b'9' => self.parse_number().map(JsonValue::Number),
            _ => None,
        }
    }

    fn consume_lit(&mut self, lit: &[u8]) -> Option<()> {
        if self.bytes.get(self.pos..self.pos + lit.len()) == Some(lit) {
            self.pos += lit.len();
            Some(())
        } else {
            None
        }
    }

    fn parse_hex4(&mut self) -> Option<u32> {
        if self.pos + 4 > self.bytes.len() {
            return None;
        }
        let mut val = 0u32;
        for _ in 0..4 {
            let b = self.bytes[self.pos];
            self.pos += 1;
            let digit = match b {
                b'0'..=b'9' => (b - b'0') as u32,
                b'a'..=b'f' => (10 + b - b'a') as u32,
                b'A'..=b'F' => (10 + b - b'A') as u32,
                _ => return None,
            };
            val = (val << 4) | digit;
        }
        Some(val)
    }

    fn parse_string(&mut self) -> Option<String> {
        if self.peek()? != b'"' {
            return None;
        }
        self.pos += 1;
        let mut out = String::new();
        while self.pos < self.bytes.len() {
            let b = self.bytes[self.pos];
            if b == b'"' {
                self.pos += 1;
                return Some(out);
            }
            if b == b'\\' {
                self.pos += 1;
                let esc = *self.bytes.get(self.pos)?;
                self.pos += 1;
                match esc {
                    b'"' => out.push('"'),
                    b'\\' => out.push('\\'),
                    b'/' => out.push('/'),
                    b'b' => out.push('\u{0008}'),
                    b'f' => out.push('\u{000C}'),
                    b'n' => out.push('\n'),
                    b'r' => out.push('\r'),
                    b't' => out.push('\t'),
                    b'u' => {
                        let mut cp = self.parse_hex4()?;
                        if (0xD800..=0xDBFF).contains(&cp)
                            && self.bytes.get(self.pos..self.pos + 2) == Some(b"\\u")
                        {
                            self.pos += 2;
                            let low = self.parse_hex4()?;
                            if (0xDC00..=0xDFFF).contains(&low) {
                                cp = 0x10000 + (((cp - 0xD800) << 10) | (low - 0xDC00));
                            }
                        }
                        if let Some(ch) = char::from_u32(cp) {
                            out.push(ch);
                        }
                    }
                    _ => return None,
                }
            } else {
                // Copy UTF-8 chunk directly up to next '"' or '\'
                let start = self.pos;
                while self.pos < self.bytes.len()
                    && self.bytes[self.pos] != b'"'
                    && self.bytes[self.pos] != b'\\'
                {
                    self.pos += 1;
                }
                let slice = std::str::from_utf8(&self.bytes[start..self.pos]).ok()?;
                out.push_str(slice);
            }
        }
        None
    }

    fn parse_number(&mut self) -> Option<f64> {
        let start = self.pos;
        if self.peek() == Some(b'-') {
            self.pos += 1;
        }
        if !matches!(self.peek(), Some(b'0'..=b'9')) {
            return None;
        }
        while matches!(self.peek(), Some(b'0'..=b'9')) {
            self.pos += 1;
        }
        if self.peek() == Some(b'.') {
            self.pos += 1;
            if !matches!(self.peek(), Some(b'0'..=b'9')) {
                return None;
            }
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                self.pos += 1;
            }
        }
        if matches!(self.peek(), Some(b'e' | b'E')) {
            self.pos += 1;
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.pos += 1;
            }
            if !matches!(self.peek(), Some(b'0'..=b'9')) {
                return None;
            }
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                self.pos += 1;
            }
        }
        std::str::from_utf8(&self.bytes[start..self.pos])
            .ok()?
            .parse::<f64>()
            .ok()
    }

    fn parse_array(&mut self, depth: usize) -> Option<JsonValue> {
        self.pos += 1; // '['
        let mut items = Vec::new();
        self.skip_ws();
        if self.peek() == Some(b']') {
            self.pos += 1;
            return Some(JsonValue::Array(items));
        }
        loop {
            items.push(self.parse_value(depth)?);
            self.skip_ws();
            match self.peek()? {
                b',' => {
                    self.pos += 1;
                    self.skip_ws();
                }
                b']' => {
                    self.pos += 1;
                    return Some(JsonValue::Array(items));
                }
                _ => return None,
            }
        }
    }

    fn parse_object(&mut self, depth: usize) -> Option<JsonValue> {
        self.pos += 1; // '{'
        let mut map = BTreeMap::new();
        self.skip_ws();
        if self.peek() == Some(b'}') {
            self.pos += 1;
            return Some(JsonValue::Object(map));
        }
        loop {
            self.skip_ws();
            let key = self.parse_string()?;
            self.skip_ws();
            if self.peek()? != b':' {
                return None;
            }
            self.pos += 1;
            let val = self.parse_value(depth)?;
            map.insert(key, val);
            self.skip_ws();
            match self.peek()? {
                b',' => {
                    self.pos += 1;
                }
                b'}' => {
                    self.pos += 1;
                    return Some(JsonValue::Object(map));
                }
                _ => return None,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_and_compares_semver_versions() {
        assert_eq!(parse_semver("0.1.0"), Some((0, 1, 0)));
        assert_eq!(parse_semver("v1.2.3"), Some((1, 2, 3)));
        assert_eq!(parse_semver("V2.0.1-rc1"), Some((2, 0, 1)));
        assert_eq!(parse_semver("not-a-version"), None);

        assert!(is_version_newer("v0.2.0", "0.1.0"));
        assert!(is_version_newer("1.0.0", "0.9.9"));
        assert!(!is_version_newer("0.1.0", "0.1.0"));
        assert!(!is_version_newer("0.1.0", "0.2.0"));
    }

    #[test]
    fn parses_github_release_json_assets_and_ignores_drafts() {
        let payload = r#"{
            "tag_name": "v0.2.0",
            "name": "MediaPeek v0.2.0",
            "html_url": "https://github.com/Leaandroo/MediaPeek/releases/tag/v0.2.0",
            "draft": false,
            "assets": [
                {
                    "name": "MediaPeek-0.2.0-x64.msi",
                    "browser_download_url": "https://example.com/MediaPeek-0.2.0-x64.msi",
                    "size": 376832
                },
                {
                    "name": "MediaPeek-0.2.0-x64.zip",
                    "browser_download_url": "https://example.com/MediaPeek-0.2.0-x64.zip",
                    "size": 290112
                },
                {
                    "name": "SHA256SUMS.txt",
                    "browser_download_url": "https://example.com/SHA256SUMS.txt",
                    "size": 164
                }
            ]
        }"#;

        let info = parse_github_release_json(payload, "Leaandroo/MediaPeek")
            .unwrap()
            .expect("release should parse");
        assert_eq!(info.version, "0.2.0");
        assert_eq!(info.tag_name, "v0.2.0");
        assert_eq!(info.msi_asset_name, "MediaPeek-0.2.0-x64.msi");
        assert_eq!(info.msi_size, 376832);
        assert_eq!(info.zip_asset_name, "MediaPeek-0.2.0-x64.zip");
        assert_eq!(info.zip_size, 290112);
        assert_eq!(info.checksums_url, "https://example.com/SHA256SUMS.txt");

        let draft = r#"{"tag_name":"v9.9.9","draft":true}"#;
        assert!(parse_github_release_json(draft, "Leaandroo/MediaPeek")
            .unwrap()
            .is_none());
    }

    #[test]
    fn parses_sha256sums_with_bom_and_star_prefix() {
        let sums = "\u{FEFF}ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad  MediaPeek-0.2.0-x64.msi\r\n\
                    e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855 *MediaPeek-0.2.0-x64.zip\r\n";
        assert_eq!(
            find_expected_sha256(sums, "mediapeek-0.2.0-x64.msi").as_deref(),
            Some("ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad")
        );
        assert_eq!(
            find_expected_sha256(sums, "MediaPeek-0.2.0-x64.zip").as_deref(),
            Some("e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855")
        );
        assert_eq!(find_expected_sha256(sums, "other.exe"), None);
    }

    #[test]
    fn computes_sha256_via_windows_cng() {
        let tmp = std::env::temp_dir().join(format!(
            "mediapeek_sha256_test_{}.tmp",
            std::process::id()
        ));
        fs::write(&tmp, b"abc").unwrap();
        let hex = compute_file_sha256_hex(&tmp).unwrap();
        let _ = fs::remove_file(&tmp);
        assert_eq!(
            hex,
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn msi_apply_script_quotes_path_with_spaces() {
        let script = build_apply_script(
            true,
            1234,
            Path::new(r"C:\Users\My User\AppData\Local\Temp\MediaPeekUpdate_1\MediaPeek-0.1.1-x64.msi"),
            Path::new(r"C:\Program Files\MediaPeek\MediaPeek.exe"),
            Path::new(r"C:\Program Files\MediaPeek"),
            Path::new(r"C:\Users\My User\AppData\Local\Temp\MediaPeekUpdate_1"),
        );
        assert!(script.contains("$msiArgs = '/i \"' + $msiPath + '\" /passive'"));
        assert!(script.contains("-ArgumentList $msiArgs"));
    }
}
