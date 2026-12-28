use windows::core::PCWSTR;
use windows::Win32::Foundation::HWND;
use windows::Win32::System::Registry::{
    RegCloseKey, RegCreateKeyExW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW, HKEY,
    HKEY_CURRENT_USER, KEY_READ, KEY_WRITE, REG_DWORD, REG_OPTION_NON_VOLATILE, REG_VALUE_TYPE,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyNameTextW, GetKeyState, MapVirtualKeyW, RegisterHotKey, UnregisterHotKey,
    HOT_KEY_MODIFIERS, MAPVK_VK_TO_VSC, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, MOD_WIN,
    VK_ADD, VK_BACK, VK_CAPITAL, VK_CONTROL, VK_DECIMAL, VK_DELETE, VK_DIVIDE, VK_DOWN, VK_END,
    VK_ESCAPE, VK_F1, VK_F24, VK_HOME, VK_INSERT, VK_LCONTROL, VK_LEFT, VK_LMENU, VK_LSHIFT,
    VK_LWIN, VK_M, VK_MENU, VK_MULTIPLY, VK_NEXT, VK_NUMLOCK, VK_PRIOR, VK_RCONTROL, VK_RETURN,
    VK_RIGHT, VK_RMENU, VK_RSHIFT, VK_RWIN, VK_SCROLL, VK_SHIFT, VK_SPACE, VK_SUBTRACT, VK_TAB,
    VK_UP,
};

use crate::to_wide_null;

/// Win32 RegisterHotKey identifier ("MP").
pub const HOTKEY_ID: i32 = 0x4D50;

const SETTINGS_SUBKEY: &str = "Software\\MediaPeek";
const VALUE_MODIFIERS: &str = "HotkeyModifiers";
const VALUE_VK: &str = "HotkeyVk";

const VALID_MODIFIER_MASK: u32 = MOD_ALT.0 | MOD_CONTROL.0 | MOD_SHIFT.0 | MOD_WIN.0;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Hotkey {
    /// Bitmask of MOD_ALT, MOD_CONTROL, MOD_SHIFT, MOD_WIN.
    pub modifiers: u32,
    /// Win32 virtual-key code (VK_*).
    pub vk: u32,
}

pub const DEFAULT_HOTKEY: Hotkey = Hotkey {
    modifiers: MOD_CONTROL.0 | MOD_ALT.0,
    vk: VK_M.0 as u32,
};

impl Hotkey {
    pub fn display_string(self) -> String {
        let mut parts = modifier_parts(self.modifiers);
        parts.push(key_name(self.vk));
        parts.join(" + ")
    }
}

pub fn format_modifiers_preview(modifiers: u32) -> String {
    let mut parts = modifier_parts(modifiers);
    if parts.is_empty() {
        String::new()
    } else {
        parts.push("...".to_string());
        parts.join(" + ")
    }
}

fn modifier_parts(modifiers: u32) -> Vec<String> {
    let mut parts = Vec::with_capacity(5);
    if (modifiers & MOD_CONTROL.0) != 0 {
        parts.push("Ctrl".to_string());
    }
    if (modifiers & MOD_ALT.0) != 0 {
        parts.push("Alt".to_string());
    }
    if (modifiers & MOD_SHIFT.0) != 0 {
        parts.push("Shift".to_string());
    }
    if (modifiers & MOD_WIN.0) != 0 {
        parts.push("Win".to_string());
    }
    parts
}

pub fn is_modifier_vk(vk: u32) -> bool {
    let v = vk as u16;
    matches!(
        v,
        x if x == VK_SHIFT.0
            || x == VK_LSHIFT.0
            || x == VK_RSHIFT.0
            || x == VK_CONTROL.0
            || x == VK_LCONTROL.0
            || x == VK_RCONTROL.0
            || x == VK_MENU.0
            || x == VK_LMENU.0
            || x == VK_RMENU.0
            || x == VK_LWIN.0
            || x == VK_RWIN.0
    )
}

pub fn is_valid_hotkey(modifiers: u32, vk: u32) -> bool {
    let mods = modifiers & VALID_MODIFIER_MASK;
    if vk == 0 || vk > 0xFE {
        return false;
    }
    // Reject mouse buttons, modifier keys, lock keys, and bare Escape.
    if vk <= 0x06 || is_modifier_vk(vk) {
        return false;
    }
    let v = vk as u16;
    if v == VK_CAPITAL.0 || v == VK_NUMLOCK.0 || v == VK_SCROLL.0 {
        return false;
    }
    if v == VK_ESCAPE.0 && mods == 0 {
        return false;
    }
    // Function keys F1-F24 are valid with or without modifiers.
    if v >= VK_F1.0 && v <= VK_F24.0 {
        return true;
    }
    // All other keys require at least Ctrl, Alt, or Win so normal typing is never hijacked.
    (mods & (MOD_CONTROL.0 | MOD_ALT.0 | MOD_WIN.0)) != 0
}

pub fn current_modifiers_pressed() -> u32 {
    unsafe {
        let mut mods = 0u32;
        if (GetKeyState(VK_CONTROL.0 as i32) as u16 & 0x8000) != 0 {
            mods |= MOD_CONTROL.0;
        }
        if (GetKeyState(VK_MENU.0 as i32) as u16 & 0x8000) != 0 {
            mods |= MOD_ALT.0;
        }
        if (GetKeyState(VK_SHIFT.0 as i32) as u16 & 0x8000) != 0 {
            mods |= MOD_SHIFT.0;
        }
        if ((GetKeyState(VK_LWIN.0 as i32) as u16 & 0x8000) != 0)
            || ((GetKeyState(VK_RWIN.0 as i32) as u16 & 0x8000) != 0)
        {
            mods |= MOD_WIN.0;
        }
        mods
    }
}

pub fn key_name(vk: u32) -> String {
    let v = vk as u16;
    if (0x30..=0x39).contains(&v) || (0x41..=0x5A).contains(&v) {
        return ((v as u8) as char).to_string();
    }
    if v >= VK_F1.0 && v <= VK_F24.0 {
        return format!("F{}", (v - VK_F1.0) + 1);
    }
    if (0x60..=0x69).contains(&v) {
        return format!("Num {}", v - 0x60);
    }
    match v {
        x if x == VK_SPACE.0 => return "Espacio".to_string(),
        x if x == VK_RETURN.0 => return "Enter".to_string(),
        x if x == VK_TAB.0 => return "Tab".to_string(),
        x if x == VK_BACK.0 => return "Retroceso".to_string(),
        x if x == VK_DELETE.0 => return "Supr".to_string(),
        x if x == VK_INSERT.0 => return "Insert".to_string(),
        x if x == VK_HOME.0 => return "Inicio".to_string(),
        x if x == VK_END.0 => return "Fin".to_string(),
        x if x == VK_PRIOR.0 => return "Re Pág".to_string(),
        x if x == VK_NEXT.0 => return "Av Pág".to_string(),
        x if x == VK_UP.0 => return "↑".to_string(),
        x if x == VK_DOWN.0 => return "↓".to_string(),
        x if x == VK_LEFT.0 => return "←".to_string(),
        x if x == VK_RIGHT.0 => return "→".to_string(),
        x if x == VK_MULTIPLY.0 => return "Num *".to_string(),
        x if x == VK_ADD.0 => return "Num +".to_string(),
        x if x == VK_SUBTRACT.0 => return "Num -".to_string(),
        x if x == VK_DECIMAL.0 => return "Num .".to_string(),
        x if x == VK_DIVIDE.0 => return "Num /".to_string(),
        _ => {}
    }

    unsafe {
        let scan = MapVirtualKeyW(vk, MAPVK_VK_TO_VSC);
        if scan != 0 {
            let mut lparam = (scan << 16) as i32;
            if is_extended_vk(v) {
                lparam |= 1 << 24;
            }
            let mut buf = [0u16; 64];
            let len = GetKeyNameTextW(lparam, &mut buf);
            if len > 0 {
                let s = String::from_utf16_lossy(&buf[..len as usize])
                    .trim()
                    .to_string();
                if !s.is_empty() {
                    return s;
                }
            }
        }
    }

    format!("Tecla 0x{:02X}", vk)
}

fn is_extended_vk(v: u16) -> bool {
    v == VK_PRIOR.0
        || v == VK_NEXT.0
        || v == VK_END.0
        || v == VK_HOME.0
        || v == VK_LEFT.0
        || v == VK_UP.0
        || v == VK_RIGHT.0
        || v == VK_DOWN.0
        || v == VK_INSERT.0
        || v == VK_DELETE.0
        || v == VK_DIVIDE.0
}

pub fn register(hwnd: HWND, hotkey: Hotkey) -> bool {
    unregister(hwnd);
    let mods = HOT_KEY_MODIFIERS((hotkey.modifiers & VALID_MODIFIER_MASK) | MOD_NOREPEAT.0);
    unsafe { RegisterHotKey(hwnd, HOTKEY_ID, mods, hotkey.vk).is_ok() }
}

pub fn unregister(hwnd: HWND) {
    unsafe {
        let _ = UnregisterHotKey(hwnd, HOTKEY_ID);
    }
}

fn read_reg_dword(hkey: HKEY, name: &str) -> Option<u32> {
    unsafe {
        let wide_name = to_wide_null(name);
        let mut reg_type = REG_VALUE_TYPE::default();
        let mut val = 0u32;
        let mut len = std::mem::size_of::<u32>() as u32;
        let ok = RegQueryValueExW(
            hkey,
            PCWSTR(wide_name.as_ptr()),
            None,
            Some(&mut reg_type),
            Some(&mut val as *mut u32 as *mut u8),
            Some(&mut len),
        )
        .is_ok();
        if ok && reg_type == REG_DWORD && len == std::mem::size_of::<u32>() as u32 {
            Some(val)
        } else {
            None
        }
    }
}

fn write_reg_dword(hkey: HKEY, name: &str, value: u32) -> bool {
    unsafe {
        let wide_name = to_wide_null(name);
        let bytes = value.to_le_bytes();
        RegSetValueExW(hkey, PCWSTR(wide_name.as_ptr()), 0, REG_DWORD, Some(&bytes)).is_ok()
    }
}

/// Loads the user's configured global hotkey from `HKCU\Software\MediaPeek`.
/// Returns `Some(DEFAULT_HOTKEY)` on first run, or `None` if explicitly disabled.
pub fn load_hotkey() -> Option<Hotkey> {
    unsafe {
        let subkey = to_wide_null(SETTINGS_SUBKEY);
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
            return Some(DEFAULT_HOTKEY);
        }

        let mods = read_reg_dword(hkey, VALUE_MODIFIERS);
        let vk = read_reg_dword(hkey, VALUE_VK);
        let _ = RegCloseKey(hkey);

        match (mods, vk) {
            (_, Some(0)) => None,
            (Some(m), Some(k)) if is_valid_hotkey(m, k) => Some(Hotkey {
                modifiers: m & VALID_MODIFIER_MASK,
                vk: k,
            }),
            _ => Some(DEFAULT_HOTKEY),
        }
    }
}

/// Persists the user's global hotkey (`None` = disabled) into `HKCU\Software\MediaPeek`.
pub fn save_hotkey(hotkey: Option<Hotkey>) -> bool {
    unsafe {
        let subkey = to_wide_null(SETTINGS_SUBKEY);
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

        let (mods, vk) = match hotkey {
            Some(hk) => (hk.modifiers & VALID_MODIFIER_MASK, hk.vk),
            None => (0, 0),
        };
        let ok1 = write_reg_dword(hkey, VALUE_MODIFIERS, mods);
        let ok2 = write_reg_dword(hkey, VALUE_VK, vk);
        let _ = RegCloseKey(hkey);
        ok1 && ok2
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_default_and_custom_hotkeys() {
        assert_eq!(DEFAULT_HOTKEY.display_string(), "Ctrl + Alt + M");
        let space_hk = Hotkey {
            modifiers: MOD_CONTROL.0 | MOD_SHIFT.0,
            vk: VK_SPACE.0 as u32,
        };
        assert_eq!(space_hk.display_string(), "Ctrl + Shift + Espacio");

        let f9_hk = Hotkey {
            modifiers: 0,
            vk: (VK_F1.0 + 8) as u32,
        };
        assert_eq!(f9_hk.display_string(), "F9");
        assert_eq!(
            format_modifiers_preview(MOD_CONTROL.0 | MOD_ALT.0),
            "Ctrl + Alt + ..."
        );
        assert_eq!(format_modifiers_preview(0), "");
    }

    #[test]
    fn validates_safe_global_hotkey_combinations() {
        // Default Ctrl+Alt+M is valid
        assert!(is_valid_hotkey(MOD_CONTROL.0 | MOD_ALT.0, VK_M.0 as u32));
        // Bare letter or Shift+letter must be rejected to avoid breaking typing
        assert!(!is_valid_hotkey(0, VK_M.0 as u32));
        assert!(!is_valid_hotkey(MOD_SHIFT.0, VK_M.0 as u32));
        // Pure modifiers must be rejected
        assert!(!is_valid_hotkey(MOD_CONTROL.0, VK_CONTROL.0 as u32));
        assert!(!is_valid_hotkey(MOD_ALT.0, VK_LMENU.0 as u32));
        // Function keys are allowed with or without modifiers
        assert!(is_valid_hotkey(0, (VK_F1.0 + 8) as u32));
        assert!(is_valid_hotkey(MOD_ALT.0, (VK_F1.0 + 1) as u32));
        // Bare Escape is reserved for cancelling
        assert!(!is_valid_hotkey(0, VK_ESCAPE.0 as u32));
    }
}
