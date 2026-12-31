use std::collections::HashMap;

use windows::core::{w, PCWSTR};
use windows::Win32::Storage::FileSystem::{
    GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW,
};
use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_SZ};
use windows::Win32::UI::Shell::{IShellItem, SHCreateItemFromParsingName, SIGDN_NORMALDISPLAY};

use crate::to_wide_null;

use super::pairing::is_generic_path_segment;
use super::win32_inspect::{
    find_main_window_for_pids, strip_suffix_ignore_case, take_cotaskmem_string, TITLE_SEPARATORS,
};

const TECHNICAL_SUFFIXES: &[&str] = &[
    "shell", "ng", "gui", "bin", "cli", "win64", "win32", "win", "x64", "x86", "amd64", "arm64",
    "desktop", "client", "app", "helper", "service", "runtime", "host", "wrapper", "launcher",
    "electron", "webview",
];

pub(super) struct AppNameCache {
    aumid_name_cache: HashMap<String, Option<String>>,
    exe_meta_cache: HashMap<String, Option<String>>,
}

impl AppNameCache {
    pub(super) fn new() -> Self {
        Self {
            aumid_name_cache: HashMap::new(),
            exe_meta_cache: HashMap::new(),
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn resolve_app_name(
        &mut self,
        aumid: Option<&str>,
        exe_path: Option<&str>,
        wasapi_stem: Option<&str>,
        wasapi_display_name: Option<&str>,
        window_title: Option<&str>,
        pids_for_lazy_win_lookup: Option<&[u32]>,
    ) -> String {
        let is_chrome_fork = is_non_google_chrome_fork(exe_path, wasapi_stem);

        // 1. Windows Shell AppsFolder display name (canonical for Store/MSIX & registered AUMIDs)
        if let Some(id) = aumid.filter(|s| !s.is_empty()) {
            let cache_key = id.to_lowercase();
            if self.aumid_name_cache.len() > 128 && !self.aumid_name_cache.contains_key(&cache_key)
            {
                self.aumid_name_cache.clear();
            }
            let cached = self
                .aumid_name_cache
                .entry(cache_key)
                .or_insert_with(|| resolve_aumid_display_name(id))
                .clone();
            if let Some(raw) = cached {
                if let Some(clean) = clean_candidate_app_name(&raw, wasapi_stem, is_chrome_fork) {
                    return clean;
                }
            }
        }

        // 2. Executable PE VS_VERSION_INFO (ProductName / FileDescription) + Windows MuiCache
        if let Some(path) = exe_path.filter(|s| !s.is_empty()) {
            let cache_key = path.to_lowercase();
            if self.exe_meta_cache.len() > 128 && !self.exe_meta_cache.contains_key(&cache_key) {
                self.exe_meta_cache.clear();
            }
            let cached = self
                .exe_meta_cache
                .entry(cache_key)
                .or_insert_with(|| {
                    let (prod, desc) = read_pe_version_strings(path);
                    pick_best_pe_name(
                        prod.as_deref(),
                        desc.as_deref(),
                        wasapi_stem,
                        is_chrome_fork,
                    )
                    .or_else(|| {
                        read_muicache_app_name(path)
                            .and_then(|m| clean_candidate_app_name(&m, wasapi_stem, is_chrome_fork))
                    })
                })
                .clone();
            if let Some(name) = cached {
                return name;
            }
        }

        // 3. WASAPI session display name (if clean & non-technical)
        if let Some(dn) = wasapi_display_name.filter(|s| !s.is_empty()) {
            if let Some(clean) = clean_candidate_app_name(dn, wasapi_stem, is_chrome_fork) {
                return clean;
            }
        }

        // 4. Parent install folder matching the app stem (or fork brand for Chromium forks)
        if let Some(path) = exe_path.filter(|s| !s.is_empty()) {
            if let Some(brand) = extract_brand_from_exe_path(path, wasapi_stem, is_chrome_fork) {
                return brand;
            }
        }

        // 5. Main window title segment matching the app stem (lazy lookup if needed)
        let lazy_title = if window_title.is_none() {
            pids_for_lazy_win_lookup
                .and_then(find_main_window_for_pids)
                .map(|(_, t)| t)
        } else {
            None
        };
        if let Some(wt) = window_title.or(lazy_title.as_deref()) {
            if let Some(brand) = extract_brand_from_window_title(wt, wasapi_stem) {
                return brand;
            }
        }

        // 6. Clean fallback from stem / AUMID, stripping technical suffixes (-shell, -ng, -win64, etc.)
        let raw = if let Some(stem) = wasapi_stem.filter(|s| !s.is_empty()) {
            stem.to_string()
        } else if let Some(id) = aumid.filter(|s| !s.is_empty()) {
            let after_bang = id.rsplit('!').next().unwrap_or(id);
            let without_exe = after_bang
                .strip_suffix(".exe")
                .or_else(|| after_bang.strip_suffix(".EXE"))
                .unwrap_or(after_bang);
            without_exe
                .rsplit('\\')
                .next()
                .unwrap_or(without_exe)
                .to_string()
        } else {
            String::new()
        };

        let cleaned = strip_technical_suffixes(&raw);
        capitalize_first(cleaned)
    }
}

fn strip_technical_suffixes(stem: &str) -> &str {
    let mut current = stem.trim();
    loop {
        let mut stripped_any = false;
        for sfx in TECHNICAL_SUFFIXES {
            if let Some(without_sfx) = strip_suffix_ignore_case(current, sfx) {
                if let Some(before_sep) = without_sfx
                    .strip_suffix('-')
                    .or_else(|| without_sfx.strip_suffix('_'))
                {
                    if before_sep.len() >= 2 {
                        current = before_sep;
                        stripped_any = true;
                        break;
                    }
                }
            }
        }
        if !stripped_any {
            break;
        }
    }
    current
}

fn has_technical_suffix(name: &str) -> bool {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return false;
    }
    strip_technical_suffixes(trimmed).len() < trimmed.len()
}

fn strip_trailing_version(name: &str) -> &str {
    let t = name.trim();
    if let Some(pos) = t.rfind(['-', '_', ' ']) {
        let suffix = t[pos + 1..].trim_start_matches(['v', 'V']);
        if !suffix.is_empty()
            && suffix.chars().all(|c| c.is_ascii_digit() || c == '.')
            && suffix.chars().any(|c| c.is_ascii_digit())
            && pos >= 2
        {
            return t[..pos].trim();
        }
    }
    t
}

fn is_non_google_chrome_fork(exe_path: Option<&str>, stem: Option<&str>) -> bool {
    let Some(s) = stem else {
        return false;
    };
    if !s.eq_ignore_ascii_case("chrome") {
        return false;
    }
    let Some(p) = exe_path else {
        return false;
    };
    !p.is_empty() && !p.to_lowercase().contains("\\google\\chrome\\")
}

fn is_generic_host_stem(stem: Option<&str>) -> bool {
    let Some(s) = stem else {
        return false;
    };
    matches!(
        s.to_lowercase().as_str(),
        "electron" | "nw" | "nwjs" | "app" | "main" | "launcher" | "shell" | "runner" | "player"
    )
}

fn is_generic_os_or_runtime_name(name: &str) -> bool {
    let low = name.trim().to_lowercase();
    if low.is_empty() || low.len() > 64 || low.starts_with("todo:") || low.contains('\\') {
        return true;
    }
    if low.contains("operating system") || low.contains("sistema operativo") {
        return true;
    }
    matches!(
        low.as_str(),
        "electron"
            | "nw.js"
            | "nwjs"
            | "qt"
            | "libmpv"
            | "libvlc"
            | "audio"
            | "sound"
            | "application"
            | "executable"
            | "host"
            | "webview2"
            | "msedgewebview2"
            | "microsoft edge webview2"
    )
}

fn is_generic_chromium_brand(name: &str) -> bool {
    matches!(
        name.trim().to_lowercase().as_str(),
        "chromium" | "google chrome" | "chrome"
    )
}

fn clean_candidate_app_name(
    raw: &str,
    stem: Option<&str>,
    is_chrome_fork: bool,
) -> Option<String> {
    let mut s = raw.trim().to_string();
    if s.is_empty() || s.starts_with('@') || s.contains("%SystemRoot%") {
        return None;
    }
    // Strip trailing ".exe" if a metadata field echoed the executable filename
    if strip_suffix_ignore_case(&s, ".exe").is_some() {
        return None;
    }
    // Strip trailing library/version parentheticals like "VLC media player (LibVLC 3.0.24)"
    if let Some(open) = s.rfind(" (") {
        if s.ends_with(')') && open >= 2 {
            s = s[..open].trim().to_string();
        }
    }
    if is_generic_os_or_runtime_name(&s) {
        return None;
    }
    if is_chrome_fork && is_generic_chromium_brand(&s) {
        return None;
    }
    // Reject if the metadata merely echoed a technical executable stem like "stremio-ng-shell"
    if has_technical_suffix(&s) {
        if let Some(st) = stem {
            if s.eq_ignore_ascii_case(st) {
                return None;
            }
        }
        // Also reject raw lowercase hyphenated technical names like "stremio-shell-ng"
        if !s.contains(' ') && s.chars().all(|c| !c.is_uppercase()) {
            return None;
        }
    }
    Some(s)
}

fn resolve_aumid_display_name(aumid: &str) -> Option<String> {
    if aumid.is_empty() {
        return None;
    }
    let parsing_name = to_wide_null(&format!("shell:AppsFolder\\{}", aumid));
    unsafe {
        let item: IShellItem =
            SHCreateItemFromParsingName(PCWSTR(parsing_name.as_ptr()), None).ok()?;
        let pwstr = item.GetDisplayName(SIGDN_NORMALDISPLAY).ok()?;
        let name = take_cotaskmem_string(pwstr);
        let trimmed = name.trim();
        if trimmed.is_empty() || trimmed.eq_ignore_ascii_case(aumid) || trimmed.contains('!') {
            None
        } else {
            Some(trimmed.to_string())
        }
    }
}

fn query_pe_version_string(buf: &[u8], lang: u16, cp: u16, field: &str) -> Option<String> {
    let sub = to_wide_null(&format!("\\StringFileInfo\\{:04x}{:04x}\\{}", lang, cp, field));
    let mut ptr: *mut std::ffi::c_void = std::ptr::null_mut();
    let mut len: u32 = 0;
    unsafe {
        let ok = VerQueryValueW(
            buf.as_ptr() as *const std::ffi::c_void,
            PCWSTR(sub.as_ptr()),
            &mut ptr,
            &mut len,
        )
        .as_bool();
        if !ok || ptr.is_null() || len == 0 {
            return None;
        }
        let slice = std::slice::from_raw_parts(ptr as *const u16, len as usize);
        let end = slice.iter().position(|&c| c == 0).unwrap_or(slice.len());
        let text = String::from_utf16_lossy(&slice[..end]).trim().to_string();
        if text.is_empty() {
            None
        } else {
            Some(text)
        }
    }
}

fn read_pe_version_strings(exe_path: &str) -> (Option<String>, Option<String>) {
    if exe_path.is_empty() || exe_path.starts_with("\\Device\\") {
        return (None, None);
    }
    let wide = to_wide_null(exe_path);
    let mut handle = 0u32;
    let size = unsafe { GetFileVersionInfoSizeW(PCWSTR(wide.as_ptr()), Some(&mut handle)) };
    if size == 0 || size > 4 * 1024 * 1024 {
        return (None, None);
    }

    let mut buf = vec![0u8; size as usize];
    if unsafe {
        GetFileVersionInfoW(
            PCWSTR(wide.as_ptr()),
            0,
            size,
            buf.as_mut_ptr() as *mut std::ffi::c_void,
        )
    }
    .is_err()
    {
        return (None, None);
    }

    let mut translations: Vec<(u16, u16)> = Vec::new();
    let mut trans_ptr: *mut std::ffi::c_void = std::ptr::null_mut();
    let mut trans_len: u32 = 0;
    unsafe {
        if VerQueryValueW(
            buf.as_ptr() as *const std::ffi::c_void,
            w!("\\VarFileInfo\\Translation"),
            &mut trans_ptr,
            &mut trans_len,
        )
        .as_bool()
            && !trans_ptr.is_null()
            && trans_len >= 4
        {
            let count = (trans_len as usize / 4).min(8);
            let pairs = std::slice::from_raw_parts(trans_ptr as *const u16, count * 2);
            for &[lang, cp] in pairs.as_chunks::<2>().0 {
                translations.push((lang, cp));
            }
        }
    }
    for fallback in [(0x0409u16, 0x04B0u16), (0x0409, 0x04E4), (0x0000, 0x04B0)] {
        if !translations.contains(&fallback) {
            translations.push(fallback);
        }
    }

    let mut product_name = None;
    let mut file_desc = None;
    for (lang, cp) in translations {
        if product_name.is_none() {
            product_name = query_pe_version_string(&buf, lang, cp, "ProductName");
        }
        if file_desc.is_none() {
            file_desc = query_pe_version_string(&buf, lang, cp, "FileDescription");
        }
        if product_name.is_some() && file_desc.is_some() {
            break;
        }
    }
    (product_name, file_desc)
}

fn read_muicache_app_name(exe_path: &str) -> Option<String> {
    if exe_path.is_empty() || exe_path.starts_with("\\Device\\") {
        return None;
    }
    let val_name = to_wide_null(&format!("{}.FriendlyAppName", exe_path));
    let mut buf = [0u16; 260];
    let mut bytes = (buf.len() * std::mem::size_of::<u16>()) as u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!("Software\\Classes\\Local Settings\\Software\\Microsoft\\Windows\\Shell\\MuiCache"),
            PCWSTR(val_name.as_ptr()),
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr() as *mut std::ffi::c_void),
            Some(&mut bytes),
        )
    };
    if status.is_err() || bytes < 2 {
        return None;
    }
    let chars = (bytes as usize / 2).min(buf.len());
    let end = buf[..chars].iter().position(|&c| c == 0).unwrap_or(chars);
    let text = String::from_utf16_lossy(&buf[..end]).trim().to_string();
    if text.is_empty() {
        None
    } else {
        Some(text)
    }
}

fn pick_best_pe_name(
    product_name: Option<&str>,
    file_desc: Option<&str>,
    stem: Option<&str>,
    is_chrome_fork: bool,
) -> Option<String> {
    let prod = product_name.and_then(|p| clean_candidate_app_name(p, stem, is_chrome_fork));
    let desc = file_desc.and_then(|d| clean_candidate_app_name(d, stem, is_chrome_fork));

    match (prod, desc) {
        (Some(p), Some(d)) => {
            let p_low = p.to_lowercase();
            let d_low = d.to_lowercase();
            if d_low.contains(&p_low) {
                Some(p)
            } else if p_low.contains(&d_low) {
                Some(d)
            } else if p.len() <= 32 {
                Some(p)
            } else {
                Some(d)
            }
        }
        (Some(p), None) => Some(p),
        (None, Some(d)) => Some(d),
        (None, None) => None,
    }
}

fn leading_stem_token(stem: &str) -> String {
    let cleaned = strip_technical_suffixes(stem);
    cleaned
        .split(|c: char| !c.is_alphanumeric())
        .find(|t| t.len() >= 3)
        .unwrap_or(cleaned)
        .to_lowercase()
}

fn extract_brand_from_exe_path(
    exe_path: &str,
    stem: Option<&str>,
    is_chrome_fork: bool,
) -> Option<String> {
    let parts: Vec<&str> = exe_path.split(['\\', '/']).collect();
    if parts.len() < 2 {
        return None;
    }
    let stem_tok = stem.map(leading_stem_token).unwrap_or_default();
    let stem_low = stem.unwrap_or("").to_lowercase();
    let allow_any_parent = is_chrome_fork || is_generic_host_stem(stem);

    for &seg in parts[..parts.len() - 1].iter().rev() {
        let low = seg.to_lowercase();
        if is_generic_path_segment(&low) || (is_chrome_fork && (low == "google" || low == "chrome"))
        {
            continue;
        }
        let cleaned = strip_trailing_version(seg);
        if cleaned.len() < 2 {
            continue;
        }
        if allow_any_parent {
            return Some(cleaned.to_string());
        }
        let cleaned_alnum: String = cleaned
            .chars()
            .filter(|c| c.is_alphanumeric())
            .flat_map(|c| c.to_lowercase())
            .collect();
        if cleaned_alnum.len() >= 3
            && !stem_tok.is_empty()
            && (cleaned_alnum == stem_tok
                || stem_low.starts_with(&cleaned_alnum)
                || cleaned_alnum.starts_with(&stem_tok))
        {
            return Some(cleaned.to_string());
        }
    }
    None
}

fn extract_brand_from_window_title(window_title: &str, stem: Option<&str>) -> Option<String> {
    let stem_tok = stem.map(leading_stem_token)?;
    if stem_tok.len() < 3 {
        return None;
    }
    let trimmed = window_title.trim();
    if trimmed.is_empty() {
        return None;
    }

    let mut candidates: Vec<&str> = Vec::new();
    for sep in TITLE_SEPARATORS {
        if let Some((first, _)) = trimmed.split_once(sep) {
            candidates.push(first.trim());
        }
        if let Some((_, last)) = trimmed.rsplit_once(sep) {
            candidates.push(last.trim());
        }
    }
    candidates.push(trimmed);

    for cand in candidates {
        if cand.len() < 2 || cand.len() > 36 {
            continue;
        }
        let norm: String = cand
            .chars()
            .filter(|c| c.is_alphanumeric())
            .flat_map(|c| c.to_lowercase())
            .collect();
        if norm == stem_tok {
            return Some(cand.to_string());
        }
    }
    None
}

fn capitalize_first(s: &str) -> String {
    let mut chars = s.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
        None => "Audio".to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_stremio_without_hardcoding() {
        // 1. PE metadata says "Stremio"
        assert_eq!(
            pick_best_pe_name(
                Some("Stremio"),
                Some("Stremio Shell"),
                Some("stremio-ng-shell"),
                false,
            ),
            Some("Stremio".to_string())
        );

        // 2. PE ProductName echoes raw technical stem, FileDescription has clean name
        assert_eq!(
            pick_best_pe_name(
                Some("stremio-ng-shell"),
                Some("Stremio"),
                Some("stremio-ng-shell"),
                false,
            ),
            Some("Stremio".to_string())
        );

        // 3. PE metadata missing or raw technical stem -> parent install folder
        assert_eq!(
            extract_brand_from_exe_path(
                r"C:\Users\Leandro\AppData\Local\Programs\LNV\Stremio-5\stremio-ng-shell.exe",
                Some("stremio-ng-shell"),
                false,
            ),
            Some("Stremio".to_string())
        );

        // 4. Window title fallback
        assert_eq!(
            extract_brand_from_window_title(
                "Stremio - Freedom to Stream",
                Some("stremio-ng-shell")
            ),
            Some("Stremio".to_string())
        );

        // 5. Stem suffix cleanup fallback
        assert_eq!(
            capitalize_first(strip_technical_suffixes("stremio-ng-shell")),
            "Stremio"
        );
        assert_eq!(
            capitalize_first(strip_technical_suffixes("stremio-shell-ng")),
            "Stremio"
        );
    }

    #[test]
    fn handles_os_generic_and_chromium_forks() {
        // Windows built-in app with generic OS ProductName
        assert_eq!(
            pick_best_pe_name(
                Some("Microsoft® Windows® Operating System"),
                Some("Windows Media Player"),
                Some("wmplayer"),
                false,
            ),
            Some("Windows Media Player".to_string())
        );

        // Chromium fork whose PE still reports "Chromium"
        let helium_path = r"C:\Users\Leandro\AppData\Local\imput\Helium\Application\chrome.exe";
        let is_fork = is_non_google_chrome_fork(Some(helium_path), Some("chrome"));
        assert!(is_fork);
        assert_eq!(
            pick_best_pe_name(Some("Chromium"), Some("Chromium"), Some("chrome"), is_fork),
            None
        );
        assert_eq!(
            extract_brand_from_exe_path(helium_path, Some("chrome"), is_fork),
            Some("Helium".to_string())
        );
    }

    #[test]
    fn clean_candidate_app_name_handles_utf8_and_emoji_safely() {
        assert_eq!(
            clean_candidate_app_name("Vídeo", Some("video"), false).as_deref(),
            Some("Vídeo")
        );
        assert_eq!(
            clean_candidate_app_name("💩App", Some("app"), false).as_deref(),
            Some("💩App")
        );
        assert_eq!(
            clean_candidate_app_name("Música", Some("musica"), false).as_deref(),
            Some("Música")
        );
        assert_eq!(
            clean_candidate_app_name("Player.EXE", Some("player"), false),
            None
        );
    }
}
