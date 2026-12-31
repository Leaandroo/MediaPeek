use std::collections::{HashMap, HashSet};
use std::path::Path;

use super::wasapi::{is_known_media_player_stem, WasapiGroup};

pub(super) fn is_browser_session(
    aumid_lower: &str,
    exe_path: Option<&str>,
    stem: Option<&str>,
) -> bool {
    let p = exe_path.unwrap_or("").to_lowercase();
    let s = stem.unwrap_or("").to_lowercase();
    matches!(
        s.as_str(),
        "chrome"
            | "msedge"
            | "firefox"
            | "brave"
            | "opera"
            | "vivaldi"
            | "zen"
            | "chromium"
            | "waterfox"
            | "librewolf"
            | "floorp"
            | "arc"
            | "yandex"
            | "thorium"
            | "supermium"
    ) || aumid_lower.contains("chrome")
        || aumid_lower.contains("chromium")
        || aumid_lower.contains("helium")
        || aumid_lower.contains("thorium")
        || aumid_lower.contains("supermium")
        || aumid_lower.contains("msedge")
        || aumid_lower.contains("microsoftedge")
        || aumid_lower.contains("firefox")
        || aumid_lower.contains("308046b0af4a39cb")
        || aumid_lower.contains("brave")
        || aumid_lower.contains("opera")
        || aumid_lower.contains("vivaldi")
        || aumid_lower.contains("zen")
        || aumid_lower.contains("floorp")
        || aumid_lower.contains("waterfox")
        || aumid_lower.contains("librewolf")
        || aumid_lower.contains("arc")
        || p.contains("helium")
        || p.contains("chrome")
        || p.contains("chromium")
        || p.contains("firefox")
        || p.contains("msedge")
        || p.contains("brave")
        || p.contains("opera")
        || p.contains("vivaldi")
        || p.contains("thorium")
        || p.contains("supermium")
        || p.contains("floorp")
        || p.contains("waterfox")
        || p.contains("librewolf")
}

pub(super) fn browser_family_tag(text_lower: &str) -> Option<&'static str> {
    if text_lower.contains("helium") {
        Some("helium")
    } else if text_lower.contains("thorium") {
        Some("thorium")
    } else if text_lower.contains("supermium") {
        Some("supermium")
    } else if text_lower.contains("msedge") || text_lower.contains("microsoftedge") {
        Some("msedge")
    } else if text_lower.contains("firefox")
        || text_lower.contains("mozilla")
        || text_lower.contains("308046b0af4a39cb")
    {
        Some("firefox")
    } else if text_lower.contains("brave") {
        Some("brave")
    } else if text_lower.contains("opera") {
        Some("opera")
    } else if text_lower.contains("vivaldi") {
        Some("vivaldi")
    } else if text_lower.contains("waterfox") {
        Some("waterfox")
    } else if text_lower.contains("librewolf") {
        Some("librewolf")
    } else if text_lower.contains("floorp") {
        Some("floorp")
    } else if text_lower.contains("zen") {
        Some("zen")
    } else if text_lower.contains("arc") {
        Some("arc")
    } else if text_lower.contains("chrome") || text_lower.contains("chromium") {
        Some("chrome")
    } else {
        None
    }
}

pub(super) fn is_generic_path_segment(seg: &str) -> bool {
    matches!(
        seg,
        "" | "c:"
            | "d:"
            | "e:"
            | "f:"
            | "users"
            | "appdata"
            | "local"
            | "roaming"
            | "programs"
            | "program files"
            | "program files (x86)"
            | "programdata"
            | "application"
            | "applications"
            | "app"
            | "bin"
            | "win32"
            | "win64"
            | "x64"
            | "x86"
            | "amd64"
            | "arm64"
            | "windows"
            | "system32"
            | "common files"
            | "microsoft"
            | "desktop"
            | "downloads"
            | "temp"
            | "tmp"
            | "portable"
            | "release"
            | "debug"
            | "dist"
            | "build"
            | "resources"
            | "current"
            | "runtime"
            | "packages"
            | "exe"
    )
}

fn resolve_aumid_alias(aumid_lower: &str) -> Option<&'static str> {
    if aumid_lower.contains("spotify") {
        Some("spotify")
    } else if aumid_lower.contains("msedge") || aumid_lower.contains("microsoftedge") {
        Some("msedge")
    } else if aumid_lower.contains("firefox")
        || aumid_lower.contains("mozilla")
        || aumid_lower == "308046b0af4a39cb"
    {
        Some("firefox")
    } else if aumid_lower.contains("brave") {
        Some("brave")
    } else if aumid_lower.contains("opera") {
        Some("opera")
    } else if aumid_lower.contains("vivaldi") {
        Some("vivaldi")
    } else if aumid_lower.contains("zen") {
        Some("zen")
    } else if aumid_lower.contains("waterfox") {
        Some("waterfox")
    } else if aumid_lower.contains("librewolf") {
        Some("librewolf")
    } else if aumid_lower.contains("floorp") {
        Some("floorp")
    } else if aumid_lower.contains("arc") {
        Some("arc")
    } else if aumid_lower.contains("vlc") {
        Some("vlc")
    } else if aumid_lower.contains("applemusic") {
        Some("applemusic")
    } else if aumid_lower.contains("zunemusic") || aumid_lower.contains("mediaplayer") {
        Some("microsoft.media.player")
    } else if aumid_lower.contains("tidal") {
        Some("tidal")
    } else if aumid_lower.contains("discord") {
        Some("discord")
    } else if aumid_lower.contains("musicbee") {
        Some("musicbee")
    } else if aumid_lower.contains("foobar") {
        Some("foobar2000")
    } else {
        None
    }
}

fn can_fallback_pair(aumid_lower: &str, group: &WasapiGroup) -> bool {
    // Never steal a dedicated WASAPI-only media player (VLC, mpv, MPC-HC, etc.)
    if is_known_media_player_stem(&group.stem) {
        return false;
    }

    // Known app aliases must never bind to an unrelated process whose stem doesn't match
    if let Some(alias) = resolve_aumid_alias(aumid_lower) {
        if group.stem != alias && !group.stem.contains(alias) && !alias.contains(&group.stem) {
            return false;
        }
    }

    // A recognized browser AUMID (e.g. Helium, Chrome, Firefox) must never bind to a non-browser app (e.g. cs2.exe)
    let aumid_is_browser = is_browser_session(aumid_lower, None, None);
    let group_is_browser = is_browser_session("", Some(&group.exe_path), Some(&group.stem));
    if aumid_is_browser && !group_is_browser {
        return false;
    }

    // Never cross-pair two different known browser families (e.g. Helium vs Google Chrome)
    if let (Some(af), Some(gf)) = (
        browser_family_tag(aumid_lower),
        browser_family_tag(&group.path_lower),
    ) {
        if af != gf {
            return false;
        }
    }

    true
}

pub(super) fn select_fallback_pairing_aumid(
    unmatched_playing_aumids: &[&str],
    group: &WasapiGroup,
) -> Option<String> {
    let unique: HashSet<&str> = unmatched_playing_aumids.iter().copied().collect();
    if unique.len() != 1 {
        return None;
    }
    let owner_aumid = *unique.iter().next()?;
    if !can_fallback_pair(owner_aumid, group) {
        return None;
    }
    Some(owner_aumid.to_string())
}

pub(super) fn find_matching_wasapi_group(
    aumid_lower: &str,
    groups: &[WasapiGroup],
    used_owners: &HashMap<String, String>,
    cached_group_key: Option<&str>,
) -> Option<usize> {
    let aumid_stem = Path::new(aumid_lower)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or(aumid_lower);
    let aumid_tokens: Vec<&str> = aumid_lower
        .split(|c: char| !c.is_alphanumeric())
        .filter(|t| t.len() >= 3 && !is_generic_path_segment(t))
        .collect();

    let alias_stem = resolve_aumid_alias(aumid_lower);

    let mut best: Option<(usize, i32)> = None;

    for (idx, g) in groups.iter().enumerate() {
        if let Some(owner) = used_owners.get(&g.group_key) {
            if owner != aumid_lower {
                continue;
            }
        }
        let path_lower = g.path_lower.as_str();
        let mut score = 0;

        // 0. Persistent cached pairing from an earlier poll (keeps opaque/hash-AUMID forks paired
        // across pauses, while staying strictly below deterministic matches >= 150 so real matches always win)
        if cached_group_key == Some(g.group_key.as_str()) && can_fallback_pair(aumid_lower, g) {
            score = score.max(120);
        }

        // 1. Exact directory/segment match in full exe path (handles Chromium forks like Helium, Thorium, etc.!)
        for tok in &aumid_tokens {
            for seg in path_lower
                .split(['\\', '/'])
                .filter(|s| !is_generic_path_segment(s))
            {
                if seg == *tok {
                    score = score.max(300);
                } else if tok.len() >= 4
                    && (seg.contains(tok) || (seg.len() >= 4 && tok.contains(seg)))
                {
                    score = score.max(220);
                }
            }
        }

        // 2. Match against WASAPI session identifier (often contains the exact AUMID or full exe path)
        if g.session_ids_lower
            .iter()
            .any(|sid| sid.contains(aumid_lower))
        {
            score = score.max(260);
        }

        // 3. Direct executable stem match (guarding chrome.exe so Chromium forks don't steal Google Chrome)
        if g.stem == aumid_stem {
            if g.stem == "chrome" {
                if path_lower.contains("\\google\\chrome\\") || path_lower.is_empty() {
                    score = score.max(240);
                } else {
                    score = score.max(80);
                }
            } else {
                score = score.max(240);
            }
        }

        // 3b. Chromium-branded AUMIDs prefer non-Google Chromium forks (e.g. Helium) over Google Chrome
        if aumid_lower.contains("chromium") && (g.stem == "chrome" || g.stem == "chromium") {
            if path_lower.contains("\\google\\chrome\\") {
                score = score.max(100);
            } else {
                score = score.max(160);
            }
        }

        // 4. Known AUMID aliases
        if let Some(alias) = alias_stem {
            if g.stem == alias || g.stem.contains(alias) || alias.contains(&g.stem) {
                score = score.max(200);
            }
        }

        // 5. Token substring match against WASAPI stem
        for tok in &aumid_tokens {
            if tok.len() >= 4
                && g.stem.len() >= 3
                && (g.stem.contains(tok) || tok.contains(&g.stem))
            {
                score = score.max(150);
            }
        }

        // Tie-breaker: prefer active/sounding sessions
        if score > 0 {
            if g.peak > 0.001 {
                score += 15;
            } else if g.is_active {
                score += 5;
            }
            if best.map(|(_, bs)| score > bs).unwrap_or(true) {
                best = Some((idx, score));
            }
        }
    }

    best.map(|(idx, _)| idx)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shares_wasapi_group_across_duplicate_aumid_sessions_only() {
        let helium_group = WasapiGroup {
            group_key: r"c:\users\leandro\appdata\local\imput\helium\application\chrome.exe"
                .to_string(),
            exe_path: r"C:\Users\Leandro\AppData\Local\imput\Helium\Application\chrome.exe"
                .to_string(),
            path_lower: r"c:\users\leandro\appdata\local\imput\helium\application\chrome.exe"
                .to_string(),
            stem: "chrome".to_string(),
            display_name: String::new(),
            pids: vec![1234],
            session_ids_lower: Vec::new(),
            volume: 0.8,
            muted: false,
            is_active: true,
            peak: 0.2,
        };
        let groups = [helium_group];
        let mut owners: HashMap<String, String> = HashMap::new();

        // First Chromium/Helium session claims the group
        let idx1 = find_matching_wasapi_group("chromium.helium", &groups, &owners, None);
        assert_eq!(idx1, Some(0));
        owners.insert(groups[0].group_key.clone(), "chromium.helium".to_string());

        // Second session with the SAME AUMID can still share volume control
        let idx2 = find_matching_wasapi_group("chromium.helium", &groups, &owners, None);
        assert_eq!(idx2, Some(0));

        // A DIFFERENT app AUMID cannot steal it
        let idx3 = find_matching_wasapi_group("chrome", &groups, &owners, None);
        assert_eq!(idx3, None);
    }

    #[test]
    fn helium_never_splits_or_hijacks_unrelated_active_wasapi_app() {
        let cs2_group = WasapiGroup {
            group_key: r"c:\program files (x86)\steam\steamapps\common\counter-strike global offensive\game\bin\win64\cs2.exe"
                .to_string(),
            exe_path: r"C:\Program Files (x86)\Steam\steamapps\common\Counter-Strike Global Offensive\game\bin\win64\cs2.exe"
                .to_string(),
            path_lower: r"c:\program files (x86)\steam\steamapps\common\counter-strike global offensive\game\bin\win64\cs2.exe"
                .to_string(),
            stem: "cs2".to_string(),
            display_name: String::new(),
            pids: vec![16256],
            session_ids_lower: Vec::new(),
            volume: 1.0,
            muted: false,
            is_active: true,
            peak: 0.08,
        };
        let helium_group = WasapiGroup {
            group_key: r"c:\users\leandro\appdata\local\imput\helium\application\chrome.exe"
                .to_string(),
            exe_path: r"C:\Users\Leandro\AppData\Local\imput\Helium\Application\chrome.exe"
                .to_string(),
            path_lower: r"c:\users\leandro\appdata\local\imput\helium\application\chrome.exe"
                .to_string(),
            stem: "chrome".to_string(),
            display_name: String::new(),
            pids: vec![15172],
            session_ids_lower: Vec::new(),
            volume: 1.0,
            muted: false,
            is_active: true,
            peak: 0.12,
        };
        let google_chrome_group = WasapiGroup {
            group_key: r"c:\program files\google\chrome\application\chrome.exe".to_string(),
            exe_path: r"C:\Program Files\Google\Chrome\Application\chrome.exe".to_string(),
            path_lower: r"c:\program files\google\chrome\application\chrome.exe".to_string(),
            stem: "chrome".to_string(),
            display_name: String::new(),
            pids: vec![9999],
            session_ids_lower: Vec::new(),
            volume: 1.0,
            muted: false,
            is_active: true,
            peak: 0.05,
        };

        let helium_aumid = "helium.n7x43mgj27uyzibkx56kcbeuom";

        // 1. Paused GSMTC session (empty playing list) must never fallback-pair with cs2.exe
        assert_eq!(select_fallback_pairing_aumid(&[], &cs2_group), None);

        // 2. Even if Helium claims playing, browser AUMID must never fallback-pair with cs2.exe or Google Chrome
        assert_eq!(
            select_fallback_pairing_aumid(&[helium_aumid], &cs2_group),
            None
        );
        assert_eq!(
            select_fallback_pairing_aumid(&[helium_aumid], &google_chrome_group),
            None
        );

        // 3. Even if cache was somehow poisoned with cs2.exe or Google Chrome, Helium's real group always wins
        let groups = [cs2_group, helium_group];
        let owners = HashMap::new();
        assert_eq!(
            find_matching_wasapi_group(
                helium_aumid,
                &groups,
                &owners,
                Some(groups[0].group_key.as_str()),
            ),
            Some(1)
        );

        // 4. Opaque hash-AUMID browser still fallback-pairs when playing and keeps its cached pairing across pauses
        let opaque_aumid = "e7cf176e110c211b";
        assert_eq!(
            select_fallback_pairing_aumid(&[opaque_aumid], &groups[1]),
            Some(opaque_aumid.to_string())
        );
        assert_eq!(
            find_matching_wasapi_group(
                opaque_aumid,
                &groups,
                &owners,
                Some(groups[1].group_key.as_str()),
            ),
            Some(1)
        );
    }
}
