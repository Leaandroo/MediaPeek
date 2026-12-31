use std::collections::{HashMap, HashSet};
use std::path::Path;

use windows::core::{PCWSTR, PWSTR};
use windows::Win32::Foundation::{CloseHandle, BOOL, HWND, LPARAM};
use windows::Win32::Storage::FileSystem::{GetLogicalDriveStringsW, QueryDosDeviceW};
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetWindow, GetWindowTextLengthW, GetWindowTextW, GetWindowThreadProcessId,
    IsWindowVisible, GW_OWNER,
};

use super::pairing::browser_family_tag;

pub(super) const TITLE_SEPARATORS: &[&str] = &[" - ", " — ", " – ", " | "];

pub(super) struct ProcessPathCache {
    pid_exe_cache: HashMap<u32, Option<String>>,
    win_pid_exe_cache: HashMap<u32, Option<String>>,
    /// Cached NT device prefix -> Win32 drive prefix map (e.g. `\device\harddiskvolume3\` -> `C:\`).
    nt_device_map: Vec<(String, String)>,
}

impl ProcessPathCache {
    pub(super) fn new() -> Self {
        Self {
            pid_exe_cache: HashMap::new(),
            win_pid_exe_cache: HashMap::new(),
            nt_device_map: build_nt_device_drive_map(),
        }
    }

    pub(super) fn resolve_session_identity(
        &mut self,
        pid: u32,
        session_id: &str,
    ) -> Option<(String, String, String)> {
        let exe_path = self.cached_process_exe_path(pid, session_id).or_else(|| {
            extract_path_from_session_id(session_id)
                .map(|p| normalize_nt_device_path(&p, &self.nt_device_map))
        })?;
        let stem = Path::new(&exe_path)
            .file_stem()
            .and_then(|s| s.to_str())
            .map(|s| s.to_lowercase())?;
        if stem.is_empty() {
            return None;
        }
        let group_key = exe_path.to_lowercase();
        Some((group_key, exe_path, stem))
    }

    fn cached_process_exe_path(&mut self, pid: u32, session_id: &str) -> Option<String> {
        if pid == 0 {
            return None;
        }
        let sid_stem = extract_path_from_session_id(session_id).and_then(|p| {
            Path::new(&p)
                .file_stem()
                .and_then(|s| s.to_str())
                .map(|s| s.to_lowercase())
        });
        if let Some(cached) = self.pid_exe_cache.get(&pid) {
            let matches_sid = match (cached.as_deref(), sid_stem.as_deref()) {
                (Some(cpath), Some(sstem)) => Path::new(cpath)
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .map(|s| s.eq_ignore_ascii_case(sstem))
                    .unwrap_or(false),
                _ => true,
            };
            if matches_sid {
                return cached.clone();
            }
        }
        if self.pid_exe_cache.len() > 256 {
            self.pid_exe_cache.clear();
        }
        let resolved = process_exe_path(pid);
        self.pid_exe_cache.insert(pid, resolved.clone());
        resolved
    }

    pub(super) fn cached_window_exe_path_lower(&mut self, pid: u32) -> Option<String> {
        if pid == 0 {
            return None;
        }
        if let Some(cached) = self.win_pid_exe_cache.get(&pid) {
            return cached.clone();
        }
        if self.win_pid_exe_cache.len() > 128 {
            self.win_pid_exe_cache.clear();
        }
        let resolved = process_exe_path(pid).map(|p| p.to_lowercase());
        self.win_pid_exe_cache.insert(pid, resolved.clone());
        resolved
    }

    /// Evicts PIDs whose audio sessions disappeared so recycled PIDs never linger.
    pub(super) fn retain_pids(&mut self, seen_pids: &HashSet<u32>) {
        self.pid_exe_cache.retain(|pid, _| seen_pids.contains(pid));
    }
}

pub(super) fn take_cotaskmem_string(pwstr: PWSTR) -> String {
    if pwstr.is_null() {
        return String::new();
    }
    unsafe {
        let s = pwstr.to_string().unwrap_or_default();
        CoTaskMemFree(Some(pwstr.0 as *const std::ffi::c_void));
        s
    }
}

fn process_exe_path(pid: u32) -> Option<String> {
    if pid == 0 {
        return None;
    }
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_WIN32,
            PWSTR(buf.as_mut_ptr()),
            &mut len,
        )
        .is_ok();
        let _ = CloseHandle(handle);
        if !ok || len == 0 {
            return None;
        }
        Some(String::from_utf16_lossy(&buf[..len as usize]))
    }
}

fn build_nt_device_drive_map() -> Vec<(String, String)> {
    let mut map = Vec::new();
    let mut drives_buf = [0u16; 256];
    let len = unsafe { GetLogicalDriveStringsW(Some(&mut drives_buf)) } as usize;
    if len == 0 || len > drives_buf.len() {
        return map;
    }

    let mut target_buf = [0u16; 512];
    for entry in drives_buf[..len].split(|&c| c == 0) {
        if entry.len() < 2 {
            continue;
        }
        // QueryDosDeviceW expects "C:" (without trailing backslash)
        let drive_colon = [entry[0], entry[1], 0];
        let written =
            unsafe { QueryDosDeviceW(PCWSTR(drive_colon.as_ptr()), Some(&mut target_buf)) }
                as usize;
        if written == 0 {
            continue;
        }
        let end = target_buf[..written.min(target_buf.len())]
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(written.min(target_buf.len()));
        if end == 0 {
            continue;
        }
        let mut nt_prefix = String::from_utf16_lossy(&target_buf[..end]).to_lowercase();
        if !nt_prefix.ends_with('\\') {
            nt_prefix.push('\\');
        }
        let drive_prefix = format!("{}\\", String::from_utf16_lossy(&entry[..2]));
        map.push((nt_prefix, drive_prefix));
    }
    map
}

fn normalize_nt_device_path(path: &str, nt_device_map: &[(String, String)]) -> String {
    if !path.starts_with('\\') {
        return path.to_string();
    }
    let path_lower = path.to_lowercase();
    for (nt_prefix, drive_prefix) in nt_device_map {
        if path_lower.starts_with(nt_prefix) {
            if let Some(rest) = path.get(nt_prefix.len()..) {
                return format!("{}{}", drive_prefix, rest);
            }
        }
    }
    path.to_string()
}

pub(super) fn extract_path_from_session_id(session_id: &str) -> Option<String> {
    // Typical format: "{0.0.0.00000000}.{guid}|\Device\HarddiskVolume3\...\chrome.exe%b{...}"
    let after_pipe = session_id.split('|').nth(1)?;
    let before_pct = after_pipe.split('%').next()?;
    if before_pct.is_empty() {
        None
    } else {
        Some(before_pct.to_string())
    }
}

pub(super) fn strip_prefix_ignore_case<'a>(s: &'a str, prefix: &str) -> Option<&'a str> {
    if s.len() < prefix.len() || !s.is_char_boundary(prefix.len()) {
        return None;
    }
    let (head, tail) = s.split_at(prefix.len());
    if head.eq_ignore_ascii_case(prefix) {
        Some(tail)
    } else {
        None
    }
}

pub(super) fn strip_suffix_ignore_case<'a>(s: &'a str, suffix: &str) -> Option<&'a str> {
    if s.len() < suffix.len() {
        return None;
    }
    let split_idx = s.len() - suffix.len();
    if !s.is_char_boundary(split_idx) {
        return None;
    }
    let (head, tail) = s.split_at(split_idx);
    if tail.eq_ignore_ascii_case(suffix) {
        Some(head)
    } else {
        None
    }
}

pub(super) fn clean_media_window_title(
    raw_title: &str,
    stem: &str,
    app_name: &str,
) -> Option<String> {
    let mut t = raw_title.trim();
    if t.is_empty() {
        return None;
    }

    // Dynamically strip " - <app_name>" / " — <app_name>" / " | <app_name>" suffixes and "<app_name> - " prefixes
    if !app_name.is_empty() {
        if let Some(before_app) = strip_suffix_ignore_case(t, app_name) {
            for sep in TITLE_SEPARATORS {
                if let Some(stripped) = before_app.strip_suffix(sep) {
                    t = stripped.trim();
                    break;
                }
            }
        } else if let Some(after_app) = strip_prefix_ignore_case(t, app_name) {
            for sep in TITLE_SEPARATORS {
                if let Some(stripped) = after_app.strip_prefix(sep) {
                    let candidate = stripped.trim();
                    if !candidate.is_empty() {
                        t = candidate;
                        break;
                    }
                }
            }
        }
    }

    // Strip common player suffixes (localized Spanish & English)
    const SUFFIXES: &[&str] = &[
        " - Reproductor multimedia VLC",
        " - VLC media player",
        " - VLC",
        " - Media Player Classic Home Cinema",
        " - MPC-HC",
        " - MPC-BE",
        " - PotPlayer",
        " - mpv",
        " - foobar2000",
        " - MusicBee",
        " - Windows Media Player",
        " - Reproductor de Windows Media",
    ];
    for sfx in SUFFIXES {
        if let Some(stripped) = strip_suffix_ignore_case(t, sfx) {
            t = stripped.trim();
            break;
        }
    }

    // If only the bare app name remains (e.g. VLC with nothing loaded), treat as no media title
    let low = t.to_lowercase();
    if low.is_empty()
        || low == "reproductor multimedia vlc"
        || low == "vlc media player"
        || low == "vlc"
        || low == app_name.to_lowercase()
        || low == stem
    {
        return None;
    }

    Some(t.to_string())
}

fn strip_leading_notification_badge(s: &str) -> &str {
    let trimmed = s.trim_start();
    if let Some(rest) = trimmed.strip_prefix('(') {
        if let Some(close_idx) = rest.find(')') {
            let inside = &rest[..close_idx];
            if !inside.is_empty() && inside.chars().all(|c| c.is_ascii_digit() || c == '+') {
                return rest[close_idx + 1..].trim_start();
            }
        }
    }
    trimmed
}

fn is_valid_post_youtube_suffix(after: &str) -> bool {
    if after.is_empty() {
        return true;
    }
    let after_low = after.to_lowercase();
    if after_low.starts_with(" music") {
        return false;
    }
    TITLE_SEPARATORS.iter().any(|sep| after.starts_with(sep))
        || after_low.starts_with(" and ")
        || after_low.starts_with(" y ")
        || after_low.starts_with(" und ")
        || after_low.starts_with(" et ")
}

fn extract_youtube_page_title(raw_title: &str) -> Option<String> {
    let cleaned: String = raw_title
        .chars()
        .filter(|&c| !matches!(c, '\u{200b}' | '\u{feff}' | '\u{200e}' | '\u{200f}'))
        .collect();
    let s = strip_leading_notification_badge(cleaned.trim());
    if s.is_empty() {
        return None;
    }
    let mut best_pos: Option<usize> = None;
    for (byte_idx, _) in s.char_indices() {
        let tail = &s[byte_idx..];
        for marker in [" - YouTube", " — YouTube", " – YouTube"] {
            if let Some(after) = strip_prefix_ignore_case(tail, marker) {
                if is_valid_post_youtube_suffix(after) {
                    best_pos = Some(byte_idx);
                }
            }
        }
    }
    if let Some(pos) = best_pos {
        let page = strip_leading_notification_badge(s[..pos].trim());
        return Some(page.trim().to_string());
    }
    if let Some(after) = strip_prefix_ignore_case(s, "YouTube") {
        if is_valid_post_youtube_suffix(after) {
            return Some(String::new());
        }
    }
    None
}

fn normalize_title_for_match(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut prev_ws = true;
    for c in s.chars() {
        if matches!(c, '\u{200b}' | '\u{feff}' | '\u{200e}' | '\u{200f}') {
            continue;
        }
        if c.is_whitespace() {
            if !prev_ws {
                out.push(' ');
                prev_ws = true;
            }
        } else {
            for lc in c.to_lowercase() {
                out.push(lc);
            }
            prev_ws = false;
        }
    }
    out.trim()
        .trim_end_matches("...")
        .trim_end_matches('…')
        .trim()
        .to_string()
}

fn titles_match_normalized(page_title: &str, media_title: &str) -> bool {
    let a = normalize_title_for_match(page_title);
    let b = normalize_title_for_match(media_title);
    if a.is_empty() || b.is_empty() {
        return false;
    }
    if a == b {
        return true;
    }
    let (short, long) = if a.len() <= b.len() {
        (a.as_str(), b.as_str())
    } else {
        (b.as_str(), a.as_str())
    };
    short.chars().count() >= 6 && long.starts_with(short)
}

unsafe extern "system" fn enum_youtube_windows_cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let list = &mut *(lparam.0 as *mut Vec<(isize, u32, String)>);
    if list.len() >= 64 {
        return BOOL(0);
    }
    if !IsWindowVisible(hwnd).as_bool() {
        return BOOL(1);
    }
    let is_unowned = GetWindow(hwnd, GW_OWNER)
        .map(|owner| owner.is_invalid())
        .unwrap_or(true);
    if !is_unowned {
        return BOOL(1);
    }
    let len = GetWindowTextLengthW(hwnd);
    if len <= 0 {
        return BOOL(1);
    }
    let mut buf = vec![0u16; (len + 1) as usize];
    let copied = GetWindowTextW(hwnd, &mut buf);
    if copied <= 0 {
        return BOOL(1);
    }
    let title = String::from_utf16_lossy(&buf[..copied as usize]);
    if extract_youtube_page_title(&title).is_none() {
        return BOOL(1);
    }
    let mut pid = 0u32;
    let _ = GetWindowThreadProcessId(hwnd, Some(&mut pid));
    if pid != 0 {
        list.push((hwnd.0 as isize, pid, title));
    }
    BOOL(1)
}

/// Locates the visible browser window showing YouTube for this browser session.
/// Only called when GSMTC is confirmed corrupted or a transport action failed.
pub(super) fn find_youtube_browser_window(
    procs: &mut ProcessPathCache,
    aumid_lower: &str,
    matched_exe_lower: Option<&str>,
    expected_title: &str,
) -> Option<isize> {
    let mut candidates: Vec<(isize, u32, String)> = Vec::new();
    unsafe {
        let _ = EnumWindows(
            Some(enum_youtube_windows_cb),
            LPARAM(&mut candidates as *mut Vec<(isize, u32, String)> as isize),
        );
    }
    if candidates.is_empty() {
        return None;
    }

    let mut fallback_any_yt: Option<isize> = None;
    for (hwnd, pid, raw_title) in candidates {
        let Some(win_exe_lower) = procs.cached_window_exe_path_lower(pid) else {
            continue;
        };
        let same_browser = if let Some(m) = matched_exe_lower.filter(|s| !s.is_empty()) {
            win_exe_lower == m
        } else {
            match (
                browser_family_tag(&win_exe_lower),
                browser_family_tag(aumid_lower),
            ) {
                (Some(wf), Some(af)) => wf == af,
                _ => false,
            }
        };
        if !same_browser {
            continue;
        }
        if let Some(yt_page) = extract_youtube_page_title(&raw_title) {
            if titles_match_normalized(&yt_page, expected_title) {
                return Some(hwnd);
            }
            if fallback_any_yt.is_none() {
                fallback_any_yt = Some(hwnd);
            }
        }
    }
    fallback_any_yt
}

struct WindowBatchCtx<'a> {
    pids: &'a HashSet<u32>,
    best_by_pid: HashMap<u32, (isize, String, i32)>,
}

pub(super) fn collect_main_windows_for_pids(
    pids: &HashSet<u32>,
) -> HashMap<u32, (isize, String, i32)> {
    if pids.is_empty() {
        return HashMap::new();
    }
    let mut ctx = WindowBatchCtx {
        pids,
        best_by_pid: HashMap::new(),
    };
    unsafe {
        let _ = EnumWindows(
            Some(enum_windows_batch_cb),
            LPARAM(&mut ctx as *mut WindowBatchCtx as isize),
        );
    }
    ctx.best_by_pid
}

pub(super) fn best_window_from_map<'a>(
    pids: &[u32],
    win_map: &'a HashMap<u32, (isize, String, i32)>,
) -> Option<(isize, &'a str)> {
    pids.iter()
        .filter_map(|pid| win_map.get(pid))
        .max_by_key(|(_, _, score)| *score)
        .map(|(h, title, _)| (*h, title.as_str()))
}

pub(super) fn find_main_window_for_pids(pids: &[u32]) -> Option<(isize, String)> {
    if pids.is_empty() {
        return None;
    }
    let pid_set: HashSet<u32> = pids.iter().copied().collect();
    let map = collect_main_windows_for_pids(&pid_set);
    best_window_from_map(pids, &map).map(|(h, t)| (h, t.to_string()))
}

unsafe extern "system" fn enum_windows_batch_cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let ctx = &mut *(lparam.0 as *mut WindowBatchCtx);
    let mut pid = 0u32;
    let _ = GetWindowThreadProcessId(hwnd, Some(&mut pid));
    if pid == 0 || !ctx.pids.contains(&pid) {
        return BOOL(1);
    }
    if !IsWindowVisible(hwnd).as_bool() {
        return BOOL(1);
    }
    let is_unowned = GetWindow(hwnd, GW_OWNER)
        .map(|owner| owner.is_invalid())
        .unwrap_or(true);
    let len = GetWindowTextLengthW(hwnd);
    if len <= 0 {
        return BOOL(1);
    }
    let mut buf = vec![0u16; (len + 1) as usize];
    let copied = GetWindowTextW(hwnd, &mut buf);
    if copied <= 0 {
        return BOOL(1);
    }
    let title = String::from_utf16_lossy(&buf[..copied as usize]);
    if title.trim().is_empty() {
        return BOOL(1);
    }

    // Prefer top-level unowned main windows with longer informative titles
    let score = if is_unowned { 1000 } else { 100 } + (title.len().min(300) as i32);

    let replace = ctx
        .best_by_pid
        .get(&pid)
        .map(|(_, _, prev_score)| score > *prev_score)
        .unwrap_or(true);
    if replace {
        ctx.best_by_pid.insert(pid, (hwnd.0 as isize, title, score));
    }
    BOOL(1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cleans_dynamic_window_titles() {
        assert_eq!(
            clean_media_window_title(
                "Breaking.Bad.S01E01.1080p.WEB-DL.mkv - Stremio",
                "stremio-ng-shell",
                "Stremio",
            ),
            Some("Breaking.Bad.S01E01.1080p.WEB-DL.mkv".to_string())
        );
        assert_eq!(
            clean_media_window_title(
                "Stremio - Freedom to Stream",
                "stremio-ng-shell",
                "Stremio"
            ),
            Some("Freedom to Stream".to_string())
        );
        assert_eq!(
            clean_media_window_title("Stremio", "stremio-ng-shell", "Stremio"),
            None
        );
    }

    #[test]
    fn normalizes_nt_device_paths_for_wasapi_grouping() {
        let map = vec![
            ("\\device\\harddiskvolume3\\".to_string(), "C:\\".to_string()),
            ("\\device\\harddiskvolume30\\".to_string(), "D:\\".to_string()),
        ];
        assert_eq!(
            normalize_nt_device_path(
                r"\Device\HarddiskVolume3\Users\Leandro\AppData\Local\imput\Helium\Application\chrome.exe",
                &map,
            ),
            r"C:\Users\Leandro\AppData\Local\imput\Helium\Application\chrome.exe"
        );
        assert_eq!(
            normalize_nt_device_path(r"\Device\HarddiskVolume30\Apps\Helium\chrome.exe", &map),
            r"D:\Apps\Helium\chrome.exe"
        );
        // Already Win32 path stays untouched
        assert_eq!(
            normalize_nt_device_path(r"C:\Program Files\VLC\vlc.exe", &map),
            r"C:\Program Files\VLC\vlc.exe"
        );
    }
}
