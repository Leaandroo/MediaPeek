use windows::core::PCWSTR;
use windows::Win32::System::LibraryLoader::GetModuleFileNameW;
use windows::Win32::System::Registry::{
    RegCloseKey, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW, HKEY,
    HKEY_CURRENT_USER, KEY_READ, KEY_WRITE, REG_SZ, REG_VALUE_TYPE,
};

use crate::to_wide_null;

const RUN_SUBKEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
const VALUE_NAME: &str = "MediaPeek";
const LEGACY_VALUE_NAME: &str = "MultiControl";
pub const AUTOSTART_ARG: &str = "--minimized";

fn current_exe_path() -> Option<String> {
    let mut buf = [0u16; 1024];
    let len = unsafe { GetModuleFileNameW(None, &mut buf) } as usize;
    if len == 0 || len >= buf.len() {
        return None;
    }
    Some(String::from_utf16_lossy(&buf[..len]))
}

fn format_autostart_command(exe_path: &str) -> String {
    format!("\"{}\" {}", exe_path, AUTOSTART_ARG)
}

fn has_minimized_arg(cmd: &str) -> bool {
    cmd.split_whitespace().any(|tok| {
        tok.eq_ignore_ascii_case("--minimized")
            || tok.eq_ignore_ascii_case("--tray")
            || tok.eq_ignore_ascii_case("--background")
    })
}

fn ensure_minimized_arg_in_command(existing: &str) -> Option<String> {
    let trimmed = existing.trim();
    if trimmed.is_empty() || has_minimized_arg(trimmed) {
        return None;
    }
    Some(format!("{} {}", trimmed, AUTOSTART_ARG))
}

fn read_run_value(value_name: &str) -> Option<String> {
    unsafe {
        let subkey = to_wide_null(RUN_SUBKEY);
        let name = to_wide_null(value_name);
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
        if !ok || reg_type != REG_SZ || data_len <= 2 || data_len > 8192 {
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

fn delete_run_value(value_name: &str) -> bool {
    unsafe {
        let subkey = to_wide_null(RUN_SUBKEY);
        let name = to_wide_null(value_name);
        let mut hkey = HKEY::default();
        if RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(subkey.as_ptr()),
            0,
            KEY_WRITE,
            &mut hkey,
        )
        .is_err()
        {
            return false;
        }
        let res = RegDeleteValueW(hkey, PCWSTR(name.as_ptr())).is_ok();
        let _ = RegCloseKey(hkey);
        res
    }
}

fn write_autostart_value(cmd: &str) -> bool {
    unsafe {
        let subkey = to_wide_null(RUN_SUBKEY);
        let name = to_wide_null(VALUE_NAME);
        let mut hkey = HKEY::default();
        if RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(subkey.as_ptr()),
            0,
            KEY_WRITE,
            &mut hkey,
        )
        .is_err()
        {
            return false;
        }
        let wide = to_wide_null(cmd);
        let bytes = std::slice::from_raw_parts(
            wide.as_ptr() as *const u8,
            wide.len() * std::mem::size_of::<u16>(),
        );
        let ok = RegSetValueExW(hkey, PCWSTR(name.as_ptr()), 0, REG_SZ, Some(bytes)).is_ok();
        let _ = RegCloseKey(hkey);
        ok
    }
}

pub fn is_autostart_enabled() -> bool {
    read_run_value(VALUE_NAME).is_some()
}

/// Automatically migrates legacy autostart entries (old `"MultiControl"` value or
/// entries missing `--minimized`) so Windows startup launches MediaPeek minimized in the tray.
pub fn upgrade_autostart_if_needed() {
    if read_run_value(LEGACY_VALUE_NAME).is_some() {
        if let Some(exe) = current_exe_path() {
            let cmd = format_autostart_command(&exe);
            if write_autostart_value(&cmd) {
                let _ = delete_run_value(LEGACY_VALUE_NAME);
            }
        }
    }
    if let Some(existing) = read_run_value(VALUE_NAME) {
        if let Some(upgraded) = ensure_minimized_arg_in_command(&existing) {
            let _ = write_autostart_value(&upgraded);
        }
    }
}

pub fn set_autostart(enable: bool) -> bool {
    if enable {
        let _ = delete_run_value(LEGACY_VALUE_NAME);
        if let Some(exe) = current_exe_path() {
            let cmd = format_autostart_command(&exe);
            write_autostart_value(&cmd)
        } else {
            false
        }
    } else {
        let _ = delete_run_value(LEGACY_VALUE_NAME);
        delete_run_value(VALUE_NAME)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_and_upgrades_autostart_command_with_minimized_flag() {
        assert_eq!(
            format_autostart_command(r"C:\Apps\MediaPeek.exe"),
            r#""C:\Apps\MediaPeek.exe" --minimized"#
        );
        assert_eq!(
            ensure_minimized_arg_in_command(r#""C:\Apps\MediaPeek.exe""#),
            Some(r#""C:\Apps\MediaPeek.exe" --minimized"#.to_string())
        );
        assert_eq!(
            ensure_minimized_arg_in_command(r#""C:\Apps\MediaPeek.exe" --minimized"#),
            None
        );
        assert_eq!(
            ensure_minimized_arg_in_command(r#""C:\Apps\MediaPeek.exe" --TRAY"#),
            None
        );
        assert_eq!(ensure_minimized_arg_in_command("   "), None);
    }
}
