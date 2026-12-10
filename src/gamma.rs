//! GammaRamp 调色温：借鉴 redshift / KissLight 的标准实现思路。
//! 屏幕硬件 LUT 直接生效，无遮罩窗口、无性能损耗。

use crate::win32::*;
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, Ordering};

pub const MIN_KELVIN: u16 = 2200;
pub const MAX_KELVIN: u16 = 6500;

static UNLOCKED: AtomicBool = AtomicBool::new(false);

/// 尝试解锁 Windows 默认受限的 GammaRamp 范围（HKLM，需管理员；失败则静默跳过）。
pub fn unlock_once() -> bool {
    if UNLOCKED.load(Ordering::Relaxed) {
        return true;
    }
    let ok = unsafe { unlock_range() };
    UNLOCKED.store(ok, Ordering::Relaxed);
    ok
}

unsafe fn unlock_range() -> bool {
    let subkey = wide(r"Software\Microsoft\Windows NT\CurrentVersion\ICM");
    let name = wide("GdiICMGammaRange");
    let mut key: HKEY = 0;
    if RegOpenKeyExW(
        HKEY_LOCAL_MACHINE,
        subkey.as_ptr(),
        0,
        KEY_QUERY_VALUE | KEY_SET_VALUE,
        &mut key,
    ) != ERROR_SUCCESS {
        return false;
    }
    let mut current: u32 = 0;
    let mut kind: u32 = 0;
    let mut size: u32 = 4;
    let queried = RegQueryValueExW(
        key,
        name.as_ptr(),
        std::ptr::null_mut(),
        &mut kind,
        (&mut current as *mut u32).cast::<u8>(),
        &mut size,
    );
    let already = queried == ERROR_SUCCESS && kind == REG_DWORD && size == 4 && current == 256;
    let result = if already {
        true
    } else {
        let value = 256u32.to_le();
        RegSetValueExW(
            key,
            name.as_ptr(),
            0,
            REG_DWORD,
            (&value as *const u32).cast::<u8>(),
            4,
        ) == ERROR_SUCCESS
    };
    RegCloseKey(key);
    result
}

/// 读取当前 ramp，退出时写回，避免残留偏色。
pub fn save_original() -> Option<[u16; 768]> {
    unsafe {
        let hdc = GetDC(std::ptr::null_mut());
        if hdc.is_null() {
            return None;
        }
        let mut ramp = [0u16; 768];
        let ok = GetDeviceGammaRamp(hdc, ramp.as_mut_ptr().cast::<c_void>()) != 0;
        ReleaseDC(std::ptr::null_mut(), hdc);
        ok.then_some(ramp)
    }
}

/// 把 ramp 应用到所有显示器。
pub fn apply_ramp(ramp: &[u16; 768]) -> bool {
    unsafe {
        let mut applied = false;
        let mut index = 0u32;
        loop {
            let mut device: DISPLAY_DEVICEW = std::mem::zeroed();
            device.cb = std::mem::size_of::<DISPLAY_DEVICEW>() as u32;
            if EnumDisplayDevicesW(std::ptr::null(), index, &mut device, 0) == 0 {
                break;
            }
            let hdc = CreateDCW(device.DeviceName.as_ptr(), std::ptr::null(), std::ptr::null(), std::ptr::null());
            if !hdc.is_null() {
                if SetDeviceGammaRamp(hdc, ramp.as_ptr().cast::<c_void>()) != 0 {
                    applied = true;
                }
                DeleteDC(hdc);
            }
            index += 1;
        }
        if !applied {
            let hdc = GetDC(std::ptr::null_mut());
            if !hdc.is_null() {
                applied = SetDeviceGammaRamp(hdc, ramp.as_ptr().cast::<c_void>()) != 0;
                ReleaseDC(std::ptr::null_mut(), hdc);
            }
        }
        applied
    }
}

pub fn restore(original: &[u16; 768]) -> bool {
    apply_ramp(original)
}

/// 立即应用色温 + 自定义色调（RGB 来自调色板/取色器）。
pub fn apply_tint(kelvin: u16, tint: (u8, u8, u8)) -> bool {
    unlock_once();
    apply_ramp(&build_ramp(kelvin, tint))
}

/// 生成 3×256 的 GammaRamp（红、绿、蓝各 256 项，单调不减）。
/// 色调按最大通道归一化，保留通道比例与亮度层次。
///
/// 重要（Windows 约束）：当 Gamma 范围未解锁（GdiICMGammaRange 未设为 256）时，
/// SetDeviceGammaRamp 会静默拒绝"因子过低"的 ramp（返回 FALSE），实测每个通道
/// 因子必须 >= 0.5（即 ramp[255] >= 32768），且最大通道须能到 65535。
/// 因此把三通道因子归一化到最大=1.0，并把每通道下限钳制到 0.5。
/// 早期版本按绝对亮度压缩（0.35 + 0.65*max/255），使多数护眼色因子 < 0.5 被拒，
/// 屏幕颜色卡在最后一次成功的状态（银河白），表现为"选色后不再切换"。
pub fn build_ramp(kelvin: u16, tint: (u8, u8, u8)) -> [u16; 768] {
    let t = f64::from(kelvin.clamp(MIN_KELVIN, MAX_KELVIN));
    let max_channel = tint.0.max(tint.1).max(tint.2).max(1) as f64;
    // 各通道相对比例（0..1），最大通道为 1.0
    let tr = f64::from(tint.0) / max_channel;
    let tg = f64::from(tint.1) / max_channel;
    let tb = f64::from(tint.2) / max_channel;
    let mut r = red_factor(t) * tr;
    let mut g = green_factor(t) * tg;
    let mut b = blue_factor(t) * tb;
    // 归一化：让最大因子为 1.0 → 该通道 ramp[255] 精确为 65535。
    // 红通道因子在 <=6600K 恒为 1.0，且多数护眼色红色占比最高，通常无需缩放；
    // 但对偏蓝/偏绿的自定色必须缩放，否则会被 Windows 拒绝。
    let peak = r.max(g).max(b).max(f64::MIN_POSITIVE);
    r /= peak;
    g /= peak;
    b /= peak;
    // Windows 未解锁 Gamma 范围时要求每通道因子 >= 0.5，否则整段 ramp 被拒。
    // 钳制下限会稍微削弱极深色的色调，但保证任何颜色都能真实生效。
    const MIN_FACTOR: f64 = 0.5;
    r = r.max(MIN_FACTOR);
    g = g.max(MIN_FACTOR);
    b = b.max(MIN_FACTOR);
    let mut ramp = [0u16; 768];
    for i in 0..256 {
        let level = (i as f64 / 255.0 * 65535.0) as u16;
        ramp[i] = scale(level, r);
        ramp[256 + i] = scale(level, g);
        ramp[512 + i] = scale(level, b);
    }
    ramp
}

fn scale(level: u16, factor: f64) -> u16 {
    (f64::from(level) * factor).clamp(0.0, 65535.0) as u16
}

// Tanner Helland 色温 → RGB 乘数，Windows 夜间模式常用近似。
fn red_factor(t: f64) -> f64 {
    if t > 6600.0 {
        (329.698_727_446 * (t / 100.0 - 60.0).powf(-0.133_204_759_2) / 255.0).clamp(0.0, 1.0)
    } else {
        1.0
    }
}

fn green_factor(t: f64) -> f64 {
    if t > 6600.0 {
        (288.122_169_528_3 * (t / 100.0 - 60.0).powf(-0.075_514_849_2) / 255.0).clamp(0.0, 1.0)
    } else {
        ((99.470_802_586_1 * (t / 100.0).ln() - 161.119_568_166_1) / 255.0).clamp(0.0, 1.0)
    }
}

fn blue_factor(t: f64) -> f64 {
    if t >= 6600.0 {
        1.0
    } else if t <= 1900.0 {
        0.0
    } else {
        ((138.517_731_223_1 * (t / 100.0 - 10.0).ln() - 305.044_792_730_7) / 255.0).clamp(0.0, 1.0)
    }
}
