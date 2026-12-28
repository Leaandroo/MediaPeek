use std::fs;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

/// Automatically ensures VLC's localhost HTTP interface is enabled in `%APPDATA%\vlc\vlcrc`.
/// Returns `true` if `vlcrc` was found and is configured (or was just configured).
pub fn ensure_default_vlc_integration() -> bool {
    let Some(path) = vlcrc_path() else {
        return false;
    };
    let Ok(content) = fs::read_to_string(&path) else {
        return false;
    };
    let existing = parse_vlcrc_config(&content);
    if existing.is_ready() {
        return true;
    }
    write_vlc_http_in_vlcrc(&path, &content, &existing).is_ok()
}

#[derive(Clone, Debug)]
struct VlcHttpConfig {
    enabled: bool,
    connect_host: String,
    port: u16,
    connect_addr: Option<SocketAddr>,
    password: String,
    auth_header: String,
}

impl VlcHttpConfig {
    fn is_ready(&self) -> bool {
        self.enabled && !self.password.is_empty() && self.connect_addr.is_some()
    }
}

#[derive(Clone, Debug)]
pub struct VlcStatus {
    pub is_playing: bool,
    pub position_secs: f64,
    pub duration_secs: f64,
    pub title: Option<String>,
    pub artist: Option<String>,
}

pub struct VlcHttpClient {
    cached_mtime: Option<SystemTime>,
    cached_cfg: Option<VlcHttpConfig>,
    consecutive_failures: u32,
    retry_after: Option<Instant>,
}

impl VlcHttpClient {
    pub fn new() -> Self {
        Self {
            cached_mtime: None,
            cached_cfg: None,
            consecutive_failures: 0,
            retry_after: None,
        }
    }

    pub fn invalidate_cache(&mut self) {
        self.cached_mtime = None;
        self.cached_cfg = None;
        self.consecutive_failures = 0;
        self.retry_after = None;
    }

    pub fn is_configured(&mut self) -> bool {
        self.config().map(VlcHttpConfig::is_ready).unwrap_or(false)
    }

    fn config(&mut self) -> Option<&VlcHttpConfig> {
        let path = vlcrc_path()?;
        let mtime = fs::metadata(&path).and_then(|m| m.modified()).ok();
        if self.cached_cfg.is_some() && self.cached_mtime == mtime {
            return self.cached_cfg.as_ref();
        }
        self.cached_mtime = mtime;
        self.cached_cfg = fs::read_to_string(&path)
            .ok()
            .map(|content| parse_vlcrc_config(&content));
        // Config changed on disk -> allow immediate reconnection attempt
        self.consecutive_failures = 0;
        self.retry_after = None;
        self.cached_cfg.as_ref()
    }

    fn in_backoff(&self) -> bool {
        self.retry_after
            .is_some_and(|until| Instant::now() < until)
    }

    fn note_result(&mut self, ok: bool) {
        if ok {
            self.consecutive_failures = 0;
            self.retry_after = None;
        } else {
            self.consecutive_failures = self.consecutive_failures.saturating_add(1);
            let delay_ms = if self.consecutive_failures == 1 {
                1500
            } else {
                3000
            };
            self.retry_after = Some(Instant::now() + Duration::from_millis(delay_ms));
        }
    }

    pub fn fetch_status(&mut self) -> Option<VlcStatus> {
        if self.in_backoff() {
            return None;
        }
        let cfg = self.config()?.clone();
        if !cfg.is_ready() {
            return None;
        }
        let body = http_get(&cfg, "/requests/status.json");
        self.note_result(body.is_some());
        parse_vlc_status_json(&body?)
    }

    pub fn send_command(&mut self, query: &str) -> bool {
        if self.in_backoff() {
            return false;
        }
        let Some(cfg) = self.config().cloned() else {
            return false;
        };
        if !cfg.is_ready() {
            return false;
        }
        let path = format!("/requests/status.json?{}", query);
        let ok = http_get(&cfg, &path).is_some();
        self.note_result(ok);
        ok
    }
}

fn vlcrc_path() -> Option<PathBuf> {
    let appdata = std::env::var_os("APPDATA")?;
    let path = PathBuf::from(appdata).join("vlc").join("vlcrc");
    if path.exists() {
        Some(path)
    } else {
        None
    }
}

/// Safely enables VLC's localhost-only HTTP interface in `%APPDATA%\vlc\vlcrc`
/// so MediaPeek can show live progress bar and seeking for VLC.
/// Preserves existing settings and binds strictly to `127.0.0.1`.
fn write_vlc_http_in_vlcrc(
    path: &Path,
    content: &str,
    existing: &VlcHttpConfig,
) -> Result<(), String> {
    let password = if !existing.password.is_empty() {
        existing.password.as_str()
    } else {
        "mediapeek_local"
    };
    let port = existing.port;

    let mut has_extraintf = false;
    let mut has_password = false;
    let mut has_host = false;
    let mut has_port = false;

    let mut out_lines: Vec<String> = Vec::new();
    for line in content.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("extraintf=") || trimmed.starts_with("#extraintf=") {
            if !has_extraintf {
                let current_val = trimmed
                    .split_once('=')
                    .map(|(_, v)| v.trim())
                    .unwrap_or("");
                let new_val = if current_val.is_empty() {
                    "http".to_string()
                } else if current_val
                    .split(':')
                    .any(|p| p.eq_ignore_ascii_case("http"))
                {
                    current_val.to_string()
                } else {
                    format!("{}:http", current_val)
                };
                out_lines.push(format!("extraintf={}", new_val));
                has_extraintf = true;
            } else {
                out_lines.push(line.to_string());
            }
        } else if trimmed.starts_with("http-password=") || trimmed.starts_with("#http-password=") {
            if !has_password {
                out_lines.push(format!("http-password={}", password));
                has_password = true;
            } else {
                out_lines.push(line.to_string());
            }
        } else if trimmed.starts_with("http-host=") || trimmed.starts_with("#http-host=") {
            if !has_host {
                out_lines.push("http-host=127.0.0.1".to_string());
                has_host = true;
            } else {
                out_lines.push(line.to_string());
            }
        } else if trimmed.starts_with("http-port=") || trimmed.starts_with("#http-port=") {
            if !has_port {
                out_lines.push(format!("http-port={}", port));
                has_port = true;
            } else {
                out_lines.push(line.to_string());
            }
        } else {
            out_lines.push(line.to_string());
        }
    }

    if !has_extraintf {
        out_lines.push("extraintf=http".to_string());
    }
    if !has_password {
        out_lines.push(format!("http-password={}", password));
    }
    if !has_host {
        out_lines.push("http-host=127.0.0.1".to_string());
    }
    if !has_port {
        out_lines.push(format!("http-port={}", port));
    }

    let line_ending = if content.contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    let mut new_content = out_lines.join(line_ending);
    new_content.push_str(line_ending);

    fs::write(path, new_content).map_err(|e| e.to_string())
}

fn parse_vlcrc_config(content: &str) -> VlcHttpConfig {
    let mut enabled = false;
    let mut host = "127.0.0.1".to_string();
    let mut port = 8080u16;
    let mut password = String::new();

    for line in content.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') || trimmed.starts_with('[') {
            continue;
        }
        let Some((k, v)) = trimmed.split_once('=') else {
            continue;
        };
        let key = k.trim();
        let val = v.trim();
        match key {
            "extraintf" => {
                if val
                    .split(':')
                    .any(|p| p.trim().eq_ignore_ascii_case("http"))
                {
                    enabled = true;
                }
            }
            "http-host" => {
                if !val.is_empty() {
                    host = val.to_string();
                }
            }
            "http-port" => {
                if let Ok(p) = val.parse::<u16>() {
                    port = p;
                }
            }
            "http-password" => {
                password = val.to_string();
            }
            _ => {}
        }
    }

    let connect_host = if host.is_empty() || host == "0.0.0.0" || host == "localhost" {
        "127.0.0.1".to_string()
    } else {
        host
    };
    let connect_addr = format!("{}:{}", connect_host, port).parse().ok();
    let auth_header = if password.is_empty() {
        String::new()
    } else {
        format!("Basic {}", base64_encode(format!(":{}", password).as_bytes()))
    };

    VlcHttpConfig {
        enabled,
        connect_host,
        port,
        connect_addr,
        password,
        auth_header,
    }
}

fn http_get(cfg: &VlcHttpConfig, path_and_query: &str) -> Option<String> {
    let addr = cfg.connect_addr?;
    let mut stream = TcpStream::connect_timeout(&addr, Duration::from_millis(90)).ok()?;
    let _ = stream.set_read_timeout(Some(Duration::from_millis(120)));
    let _ = stream.set_write_timeout(Some(Duration::from_millis(120)));

    let req = format!(
        "GET {} HTTP/1.1\r\nHost: {}:{}\r\nAuthorization: {}\r\nConnection: close\r\n\r\n",
        path_and_query, cfg.connect_host, cfg.port, cfg.auth_header
    );
    stream.write_all(req.as_bytes()).ok()?;

    let mut resp = Vec::with_capacity(4096);
    let _ = stream.read_to_end(&mut resp);
    let text = String::from_utf8_lossy(&resp);
    let (header, body) = text.split_once("\r\n\r\n")?;
    if !header.starts_with("HTTP/1.1 200") && !header.starts_with("HTTP/1.0 200") {
        return None;
    }
    Some(body.to_string())
}

fn parse_vlc_status_json(json: &str) -> Option<VlcStatus> {
    let state = extract_json_string(json, "state").unwrap_or_default();
    let is_playing = state.eq_ignore_ascii_case("playing");
    let length = extract_json_number(json, "length").unwrap_or(0.0);
    let time = extract_json_number(json, "time").unwrap_or(0.0);
    let position = extract_json_number(json, "position").unwrap_or(0.0);

    // Use position * length when available for sub-second smoothness, else fallback to integer `time`
    let pos_secs = if length > 0.0 && position > 0.0 && position <= 1.0 {
        (position * length).clamp(0.0, length)
    } else {
        time.max(0.0)
    };

    let title = extract_json_string(json, "title")
        .or_else(|| extract_json_string(json, "filename"))
        .filter(|s| !s.trim().is_empty());
    let artist = extract_json_string(json, "artist").filter(|s| !s.trim().is_empty());

    Some(VlcStatus {
        is_playing,
        position_secs: pos_secs,
        duration_secs: length.max(0.0),
        title,
        artist,
    })
}

fn find_json_value<'a>(json: &'a str, key: &str) -> Option<&'a str> {
    let bytes = json.as_bytes();
    let klen = key.len();
    let mut offset = 0;
    while let Some(rel) = json[offset..].find(key) {
        let idx = offset + rel;
        let after = idx + klen;
        if idx > 0
            && bytes[idx - 1] == b'"'
            && after + 1 < bytes.len()
            && bytes[after] == b'"'
            && bytes[after + 1] == b':'
        {
            return Some(json[after + 2..].trim_start());
        }
        offset = idx + 1;
    }
    None
}

fn extract_json_number(json: &str, key: &str) -> Option<f64> {
    let rest = find_json_value(json, key)?;
    let end = rest
        .find(|c: char| !c.is_ascii_digit() && c != '.' && c != '-' && c != 'e' && c != 'E' && c != '+')
        .unwrap_or(rest.len());
    rest[..end].parse::<f64>().ok()
}

fn extract_json_string(json: &str, key: &str) -> Option<String> {
    let rest = find_json_value(json, key)?;
    if !rest.starts_with('"') {
        return None;
    }
    let mut out = String::new();
    let mut chars = rest[1..].chars();
    while let Some(c) = chars.next() {
        match c {
            '"' => return Some(out),
            '\\' => {
                if let Some(esc) = chars.next() {
                    match esc {
                        '"' => out.push('"'),
                        '\\' => out.push('\\'),
                        '/' => out.push('/'),
                        'n' => out.push(' '),
                        'r' => {}
                        't' => out.push(' '),
                        'u' => {
                            let hex: String = chars.by_ref().take(4).collect();
                            if let Ok(code) = u32::from_str_radix(&hex, 16) {
                                if let Some(ch) = char::from_u32(code) {
                                    out.push(ch);
                                }
                            }
                        }
                        other => out.push(other),
                    }
                }
            }
            other => out.push(other),
        }
    }
    None
}

fn base64_encode(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    let mut i = 0;
    while i < input.len() {
        let b0 = input[i];
        let b1 = if i + 1 < input.len() { input[i + 1] } else { 0 };
        let b2 = if i + 2 < input.len() { input[i + 2] } else { 0 };
        out.push(TABLE[(b0 >> 2) as usize] as char);
        out.push(TABLE[(((b0 & 0x03) << 4) | (b1 >> 4)) as usize] as char);
        if i + 1 < input.len() {
            out.push(TABLE[(((b1 & 0x0F) << 2) | (b2 >> 6)) as usize] as char);
        } else {
            out.push('=');
        }
        if i + 2 < input.len() {
            out.push(TABLE[(b2 & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
        i += 3;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_vlcrc_and_status_json() {
        let cfg = parse_vlcrc_config(
            "# comment\nextraintf=http\nhttp-host=localhost\nhttp-port=8081\nhttp-password=secret\n",
        );
        assert!(cfg.is_ready());
        assert_eq!(cfg.connect_host, "127.0.0.1");
        assert_eq!(cfg.port, 8081);
        assert_eq!(cfg.auth_header, "Basic OnNlY3JldA==");

        let json = r#"{"state":"playing","length":200,"time":45,"position":0.25,"information":{"category":{"meta":{"title":"Canción \u00e9pica","artist":"Banda"}}}}"#;
        let st = parse_vlc_status_json(json).expect("status parsed");
        assert!(st.is_playing);
        assert!((st.position_secs - 50.0).abs() < 0.01);
        assert!((st.duration_secs - 200.0).abs() < 0.01);
        assert_eq!(st.title.as_deref(), Some("Canción épica"));
        assert_eq!(st.artist.as_deref(), Some("Banda"));
    }
}
