//! 设置持久化与开机自启（INI + HKCU Run，均在当前用户范围内）。

use crate::win32::*;
use std::ffi::c_void;

#[derive(Clone, Copy)]
pub struct Settings {
    pub enabled: bool,
    pub kelvin: u16,
    pub autostart: bool,
    pub tint: (u8, u8, u8),
}

impl Default for Settings {
    fn default() -> Self {
        Self { enabled: false, kelvin: 6500, autostart: false, tint: (199, 237, 204) }
    }
}

fn dir() -> Vec<u16> {
    unsafe {
        let name = wide("APPDATA");
        let len = GetEnvironmentVariableW(name.as_ptr(), std::ptr::null_mut(), 0) as usize;
        if len <= 1 {
            return wide(".");
        }
        let mut buf = vec![0u16; len];
        let got = GetEnvironmentVariableW(name.as_ptr(), buf.as_mut_ptr(), len as u32) as usize;
        if got == 0 || got >= len {
            return wide(".");
        }
        buf.truncate(got);
        let mut path: Vec<u16> = buf;
        path.extend_from_slice(&wide("\\Light Tweak"));
        // 末尾已含 0，CreateDirectoryW 接受；追加时保证结尾仍有 0
        if path.last() != Some(&0) {
            path.push(0);
        }
        CreateDirectoryW(path.as_ptr(), std::ptr::null_mut());
        path
    }
}

fn ini_path() -> Vec<u16> {
    let mut p = dir();
    if p.last() == Some(&0) {
        p.pop();
    }
    p.extend_from_slice(&wide("\\settings.ini"));
    p
}

fn get_string(key: &str, default: &str) -> String {
    unsafe {
        let mut buf = [0u16; 64];
        let n = GetPrivateProfileStringW(
            wide("Settings").as_ptr(),
            wide(key).as_ptr(),
            wide(default).as_ptr(),
            buf.as_mut_ptr(),
            buf.len() as u32,
            ini_path().as_ptr(),
        ) as usize;
        String::from_utf16_lossy(&buf[..n.min(buf.len())])
    }
}

pub fn load() -> Settings {
    let enabled = get_string("Enabled", "0") == "1";
    let kelvin = get_string("Kelvin", "6500").parse::<u16>().unwrap_or(6500).clamp(2200, 6500);
    let autostart = get_string("AutoStart", "0") == "1";
    let tint = (
        get_string("TintR", "199").parse::<u8>().unwrap_or(199),
        get_string("TintG", "237").parse::<u8>().unwrap_or(237),
        get_string("TintB", "204").parse::<u8>().unwrap_or(204),
    );
    Settings { enabled, kelvin, autostart, tint }
}

pub fn save(s: &Settings) {
    unsafe {
        let file = ini_path();
        let app = wide("Settings");
        let file_ptr = file.as_ptr();
        let app_ptr = app.as_ptr();
        WritePrivateProfileStringW(app_ptr, wide("Enabled").as_ptr(), wide(if s.enabled { "1" } else { "0" }).as_ptr(), file_ptr);
        WritePrivateProfileStringW(app_ptr, wide("Kelvin").as_ptr(), wide(&s.kelvin.to_string()).as_ptr(), file_ptr);
        WritePrivateProfileStringW(app_ptr, wide("AutoStart").as_ptr(), wide(if s.autostart { "1" } else { "0" }).as_ptr(), file_ptr);
        WritePrivateProfileStringW(app_ptr, wide("TintR").as_ptr(), wide(&s.tint.0.to_string()).as_ptr(), file_ptr);
        WritePrivateProfileStringW(app_ptr, wide("TintG").as_ptr(), wide(&s.tint.1.to_string()).as_ptr(), file_ptr);
        WritePrivateProfileStringW(app_ptr, wide("TintB").as_ptr(), wide(&s.tint.2.to_string()).as_ptr(), file_ptr);
    }
}

pub fn exe_path() -> Vec<u16> {
    unsafe {
        let mut buf = vec![0u16; 4096];
        let n = GetModuleFileNameW(std::ptr::null_mut(), buf.as_mut_ptr(), buf.len() as u32) as usize;
        buf.truncate(n.min(buf.len() - 1));
        buf
    }
}

/// 设置/取消开机自启，返回是否成功。
pub fn set_autostart(enable: bool) -> bool {
    unsafe {
        let subkey = wide(r"Software\Microsoft\Windows\CurrentVersion\Run");
        let value = wide("Light Tweak");
        let mut key: HKEY = 0;
        if RegOpenKeyExW(
            HKEY_CURRENT_USER,
            subkey.as_ptr(),
            0,
            KEY_QUERY_VALUE | KEY_SET_VALUE,
            &mut key,
        ) != ERROR_SUCCESS {
            return false;
        }
        let result = if enable {
            let path = exe_path();
            let mut quoted = vec!['"' as u16];
            quoted.extend_from_slice(&path);
            quoted.push('"' as u16);
            quoted.push(0);
            RegSetValueExW(
                key,
                value.as_ptr(),
                0,
                REG_SZ,
                quoted.as_ptr().cast::<u8>(),
                (quoted.len() * 2) as u32,
            ) == ERROR_SUCCESS
        } else {
            RegDeleteValueW(key, value.as_ptr()) == ERROR_SUCCESS || GetLastError() == 2
        };
        RegCloseKey(key);
        result
    }
}

/// 单实例：已存在实例时返回 false，并尝试激活已有窗口。
pub fn acquire_single_instance() -> bool {
    unsafe {
        let name = wide("LightTweak_SingleInstance_Mutex");
        let mutex = CreateMutexW(std::ptr::null_mut::<c_void>(), 1, name.as_ptr());
        if mutex.is_null() {
            return false;
        }
        if GetLastError() == ERROR_ALREADY_EXISTS {
            let class = wide("LightTweakClass");
            let hwnd = FindWindowW(class.as_ptr(), std::ptr::null());
            if !hwnd.is_null() {
                ShowWindow(hwnd, SW_RESTORE);
                SetForegroundWindow(hwnd);
            }
            CloseHandle(mutex);
            return false;
        }
        // 故意不关闭：句柄随进程存活，防止被意外释放后第二个实例进入。
        true
    }
}
