// 以 Windows GUI 子系统编译：不随程序创建黑色控制台窗口。
#![windows_subsystem = "windows"]

mod config;
mod gamma;
mod icon_res;
mod win32;

use gamma::{MAX_KELVIN, MIN_KELVIN};
use std::ffi::c_void;
use std::time::Instant;
use win32::*;

const WIN_W: i32 = 440;
const WIN_H: i32 = 562;
const PRESETS: [(u16, &str); 4] = [
    (6500, "正常 6500K"),
    (4500, "阅读 4500K"),
    (3400, "夜间 3400K"),
    (2200, "助眠 2200K"),
];
// 护眼配色色板（用户指定），前 11 个为预设，最后一项打开系统取色器。
// 银河白即“正常”；绿豆沙为最常用护眼色，作为一键切换的默认色。
const TINTS: [(u8, u8, u8, &str); 12] = [
    (199, 237, 204, "绿豆沙"),
    (255, 255, 255, "银河白"),
    (250, 249, 222, "杏仁黄"),
    (255, 242, 226, "秋叶褐"),
    (253, 230, 224, "胭脂红"),
    (220, 226, 241, "海天蓝"),
    (233, 235, 254, "葛巾紫"),
    (234, 234, 239, "极光灰"),
    (227, 237, 205, "青草绿"),
    (204, 232, 207, "管家绿"),
    (110, 123, 108, "WPS护眼"),
    (0, 0, 0, "自定"),
];
const TINT_PRESETS: usize = 11;
const DEFAULT_EYE_TINT: (u8, u8, u8) = (199, 237, 204); // 绿豆沙

const C_TEXT: u32 = 0x1E293B; // rgb(30,41,59)
const C_MUTED: u32 = 0x64748B;
const C_BORDER: u32 = 0xE2E8F0;
const C_GRAY: u32 = 0x94A3B8;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Hot {
    None,
    Close,
    Minimize,
    Hero,
    Slider,
    Preset(usize),
    Tint(usize),
    AutoStart,
    About,
    Exit,
}

struct Fonts {
    title: HFONT,
    bold: HFONT,
    body: HFONT,
    small: HFONT,
}

struct App {
    hwnd: HWND,
    enabled: bool,
    kelvin: u16,
    tint: (u8, u8, u8),
    autostart: bool,
    scale: f32,
    dragging: bool,
    hot: Hot,
    icons: [HICON; 2],
    fonts: Fonts,
    original: Option<[u16; 768]>,
    apply_failed: bool,
    tray_added: bool,
    hotkey_added: bool,
    exit_armed: bool,
    exit_armed_at: Instant,
}

#[derive(Clone, Copy)]
struct Layout {
    close: RECT,
    minimize: RECT,
    hero: RECT,
    toggle: RECT,
    track: RECT,
    slider_hit: RECT,
    pills: [RECT; 4],
    tints: [RECT; 12],
    autostart: RECT,
    about: RECT,
    exit: RECT,
}

#[inline]
fn sc(v: i32, scale: f32) -> i32 {
    (v as f32 * scale).round() as i32
}

impl App {
    fn s(&self, v: i32) -> i32 {
        sc(v, self.scale)
    }

    fn layout(&self) -> Layout {
        let s = |v: i32| self.s(v);
        let start = s(24);
        let pw = s(92);
        let gap = s(8);
        Layout {
            close: RECT::new(s(398), s(13), s(28), s(26)),
            minimize: RECT::new(s(362), s(13), s(28), s(26)),
            hero: RECT::new(s(20), s(66), s(400), s(106)),
            toggle: RECT::new(s(344), s(104), s(58), s(30)),
            track: RECT::new(s(32), s(224), s(376), s(8)),
            slider_hit: RECT::new(s(28), s(208), s(384), s(40)),
            pills: [
                RECT::new(start, s(284), pw, s(36)),
                RECT::new(start + pw + gap, s(284), pw, s(36)),
                RECT::new(start + 2 * (pw + gap), s(284), pw, s(36)),
                RECT::new(start + 3 * (pw + gap), s(284), pw, s(36)),
            ],
            // 12 个色块，前 6 后 6 两行，色块间距均匀铺开。
            tints: std::array::from_fn(|i| {
                let row = i / 6;
                let col = i % 6;
                RECT::new(s(28) + (col as i32) * s(64), s(352) + (row as i32) * s(60), s(60), s(56))
            }),
            autostart: RECT::new(s(28), s(486), s(18), s(18)),
            about: RECT::new(s(296), s(484), s(56), s(26)),
            exit: RECT::new(s(360), s(484), s(56), s(26)),
        }
    }

    fn accent(&self) -> u32 {
        if self.enabled { rgb(234, 88, 12) } else { rgb(37, 99, 235) }
    }
}

// ------------------------------ GDI 绘制助手 ------------------------------

unsafe fn fill_rect(hdc: HDC, rc: RECT, color: u32) {
    let br = CreateSolidBrush(color);
    FillRect(hdc, &rc, br);
    DeleteObject(br as HGDIOBJ);
}

unsafe fn round_fill(hdc: HDC, rc: RECT, radius: i32, color: u32) {
    let rgn = CreateRoundRectRgn(rc.left, rc.top, rc.right + 1, rc.bottom + 1, radius * 2, radius * 2);
    let saved = SaveDC(hdc);
    SelectClipRgn(hdc, rgn);
    fill_rect(hdc, rc, color);
    RestoreDC(hdc, saved);
    DeleteObject(rgn as HGDIOBJ);
}

unsafe fn round_border(hdc: HDC, rc: RECT, radius: i32, color: u32, width: i32) {
    let saved = SaveDC(hdc);
    let pen = CreatePen(PS_SOLID, width, color);
    let old_pen = SelectObject(hdc, pen as HGDIOBJ);
    let old_br = SelectObject(hdc, GetStockObject(5)); // NULL_BRUSH
    RoundRect(hdc, rc.left, rc.top, rc.right, rc.bottom, radius * 2, radius * 2);
    SelectObject(hdc, old_br);
    SelectObject(hdc, old_pen);
    DeleteObject(pen as HGDIOBJ);
    RestoreDC(hdc, saved);
}

unsafe fn gradient(hdc: HDC, rc: RECT, top: (u8, u8, u8), bottom: (u8, u8, u8), rounded: i32) {
    let saved = SaveDC(hdc);
    if rounded > 0 {
        let rgn = CreateRoundRectRgn(rc.left, rc.top, rc.right + 1, rc.bottom + 1, rounded * 2, rounded * 2);
        SelectClipRgn(hdc, rgn);
        // rgn 由 RestoreDC 之后删除
        let vertices = [
            TRIVERTEX {
                x: rc.left,
                y: rc.top,
                Red: top.0 as u16 * 257,
                Green: top.1 as u16 * 257,
                Blue: top.2 as u16 * 257,
                Alpha: 0,
            },
            TRIVERTEX {
                x: rc.right,
                y: rc.bottom,
                Red: bottom.0 as u16 * 257,
                Green: bottom.1 as u16 * 257,
                Blue: bottom.2 as u16 * 257,
                Alpha: 0,
            },
        ];
        let mesh = GRADIENT_RECT { Upper: 0, Lower: 1 };
        GradientFill(hdc, vertices.as_ptr(), 2, &mesh as *const _ as *const c_void, 1, 1);
        RestoreDC(hdc, saved);
        DeleteObject(rgn as HGDIOBJ);
    } else {
        let vertices = [
            TRIVERTEX {
                x: rc.left,
                y: rc.top,
                Red: top.0 as u16 * 257,
                Green: top.1 as u16 * 257,
                Blue: top.2 as u16 * 257,
                Alpha: 0,
            },
            TRIVERTEX {
                x: rc.right,
                y: rc.bottom,
                Red: bottom.0 as u16 * 257,
                Green: bottom.1 as u16 * 257,
                Blue: bottom.2 as u16 * 257,
                Alpha: 0,
            },
        ];
        let mesh = GRADIENT_RECT { Upper: 0, Lower: 1 };
        GradientFill(hdc, vertices.as_ptr(), 2, &mesh as *const _ as *const c_void, 1, 1);
        RestoreDC(hdc, saved);
    }
}

unsafe fn line(hdc: HDC, x1: i32, y1: i32, x2: i32, y2: i32, color: u32, width: i32) {
    let pen = CreatePen(PS_SOLID, width, color);
    let old = SelectObject(hdc, pen as HGDIOBJ);
    MoveToEx(hdc, x1, y1, std::ptr::null_mut());
    LineTo(hdc, x2, y2);
    SelectObject(hdc, old);
    DeleteObject(pen as HGDIOBJ);
}

unsafe fn ellipse_fill(hdc: HDC, rc: RECT, color: u32) {
    let br = CreateSolidBrush(color);
    let old = SelectObject(hdc, br as HGDIOBJ);
    Ellipse(hdc, rc.left, rc.top, rc.right, rc.bottom);
    SelectObject(hdc, old);
    DeleteObject(br as HGDIOBJ);
}

unsafe fn ellipse_outline(hdc: HDC, rc: RECT, color: u32, width: i32) {
    let pen = CreatePen(PS_SOLID, width, color);
    let old_pen = SelectObject(hdc, pen as HGDIOBJ);
    let old_br = SelectObject(hdc, GetStockObject(5));
    Ellipse(hdc, rc.left, rc.top, rc.right, rc.bottom);
    SelectObject(hdc, old_br);
    SelectObject(hdc, old_pen);
    DeleteObject(pen as HGDIOBJ);
}

unsafe fn text(hdc: HDC, s: &str, mut rc: RECT, font: HFONT, color: u32, align: u32) {
    let old_font = SelectObject(hdc, font as HGDIOBJ);
    let old_color = SetTextColor(hdc, color);
    let old_bk = SetBkMode(hdc, TRANSPARENT);
    let w = wide(s);
    DrawTextW(hdc, w.as_ptr(), -1, &mut rc, align | DT_SINGLELINE | DT_VCENTER | DT_NOCLIP);
    SetBkMode(hdc, old_bk);
    SetTextColor(hdc, old_color);
    SelectObject(hdc, old_font);
}

unsafe fn polygon_fill(hdc: HDC, pts: &[POINT], color: u32) {
    let br = CreateSolidBrush(color);
    let old_br = SelectObject(hdc, br as HGDIOBJ);
    let old_pen = SelectObject(hdc, GetStockObject(8)); // NULL_PEN：不画黑边框
    Polygon(hdc, pts.as_ptr(), pts.len() as i32);
    SelectObject(hdc, old_pen);
    SelectObject(hdc, old_br);
    DeleteObject(br as HGDIOBJ);
}

unsafe fn ellipse_fill_flat(hdc: HDC, rc: RECT, color: u32) {
    let br = CreateSolidBrush(color);
    let old_br = SelectObject(hdc, br as HGDIOBJ);
    let old_pen = SelectObject(hdc, GetStockObject(8));
    Ellipse(hdc, rc.left, rc.top, rc.right, rc.bottom);
    SelectObject(hdc, old_pen);
    SelectObject(hdc, old_br);
    DeleteObject(br as HGDIOBJ);
}

/// 护眼状态图标：浅绿圆底 + 眼睛（上深绿 / 下亮绿）+ 绿瞳。
/// 参考配色：底 #CDFDE5、上眼睑 #0C5438、下眼睑 #4CD080。
unsafe fn draw_eye_icon(hdc: HDC, rc: RECT) {
    let cx = (rc.left + rc.right) / 2;
    let cy = (rc.top + rc.bottom) / 2;
    let r = rc.w() * 42 / 100;
    let pale = rgb(205, 253, 229);
    let deep = rgb(12, 84, 56);
    let bright = rgb(76, 208, 128);

    // 圆形底：上半深绿、下半亮绿（各自由半圆弧 + 水平直径闭合）
    const N: usize = 48;
    let mut upper = Vec::with_capacity(N + 1);
    let mut lower = Vec::with_capacity(N + 1);
    for i in 0..=N {
        let t = -1.0f32 + 2.0 * i as f32 / N as f32;
        let x = cx + (r as f32 * t) as i32;
        let dy = (r as f32 * (1.0 - t * t).max(0.0).sqrt()) as i32;
        upper.push(POINT { x, y: cy - dy });
        lower.push(POINT { x, y: cy + dy });
    }
    polygon_fill(hdc, &upper, deep);
    polygon_fill(hdc, &lower, bright);

    // 眼白：左右尖角的杏仁形透镜
    let aw = (r as f32 * 0.80) as i32;
    let ah = (r as f32 * 0.44) as i32;
    let mut almond = Vec::with_capacity((N + 1) * 2);
    for i in 0..=N {
        let t = -1.0f32 + 2.0 * i as f32 / N as f32;
        let x = cx + (aw as f32 * t) as i32;
        let dy = (ah as f32 * (1.0 - t * t).max(0.0).sqrt()) as i32;
        almond.push(POINT { x, y: cy - dy });
    }
    for i in (1..N).rev() {
        let t = -1.0f32 + 2.0 * i as f32 / N as f32;
        let x = cx + (aw as f32 * t) as i32;
        let dy = (ah as f32 * (1.0 - t * t).max(0.0).sqrt()) as i32;
        almond.push(POINT { x, y: cy + dy });
    }
    polygon_fill(hdc, &almond, pale);

    // 瞳孔：深绿圆环 + 浅绿圆心
    let pr = (r as f32 * 0.27) as i32;
    ellipse_fill_flat(hdc, RECT::new(cx - pr, cy - pr, pr * 2, pr * 2), deep);
    let ir = (r as f32 * 0.12) as i32;
    ellipse_fill_flat(hdc, RECT::new(cx - ir, cy - ir, ir * 2, ir * 2), pale);
}

unsafe fn draw_sun_moon(hdc: HDC, rc: RECT, warm: bool, s: impl Fn(i32) -> i32) {
    let cx = (rc.left + rc.right) / 2;
    let cy = (rc.top + rc.bottom) / 2;
    let white = rgb(255, 255, 255);
    if warm {
        // 护眼开启：绿色填充的月亮（月牙），与托盘图标的护眼绿一致
        let big = s(38);
        ellipse_fill(hdc, RECT::new(cx - s(19), cy - s(19), big, big), rgb(42, 158, 102));
        let cut = s(34);
        ellipse_fill(hdc, RECT::new(cx - s(1), cy - s(16), cut, cut), rgb(251, 146, 60));
    } else {
        let disc = s(21);
        ellipse_fill(hdc, RECT::new(cx - s(10), cy - s(10), disc, disc), white);
        for k in 0..8 {
            let a = k as f32 * std::f32::consts::PI / 4.0;
            let r1 = s(14) as f32;
            let r2 = s(20) as f32;
            line(
                hdc,
                cx + (a.cos() * r1).round() as i32,
                cy + (a.sin() * r1).round() as i32,
                cx + (a.cos() * r2).round() as i32,
                cy + (a.sin() * r2).round() as i32,
                white,
                s(2).max(1),
            );
        }
    }
}

// ------------------------------ 界面绘制 ------------------------------

unsafe fn draw_all(app: &App, hdc: HDC) {
    let mut cr: RECT = std::mem::zeroed();
    GetClientRect(app.hwnd, &mut cr);
    let s = |v: i32| app.s(v);
    let l = app.layout();
    let accent = app.accent();

    gradient(hdc, cr, (249, 251, 254), (232, 239, 247), 0);
    line(hdc, 0, s(56), cr.right, s(56), rgb(226, 232, 240), s(1).max(1));

    text(hdc, "Light Tweak", RECT::new(s(24), s(11), s(160), s(28)), app.fonts.title, C_TEXT, 0);
    text(
        hdc,
        "EYE CARE  ·  一键切换舒适屏幕",
        RECT::new(s(24), s(33), s(260), s(20)),
        app.fonts.small,
        C_MUTED,
        0,
    );

    // 顶部按钮
    if app.hot == Hot::Minimize {
        round_fill(hdc, l.minimize, s(6), rgb(226, 232, 240));
    }
    if app.hot == Hot::Close {
        round_fill(hdc, l.close, s(6), rgb(254, 226, 226));
    }
    line(
        hdc,
        l.minimize.left + s(7),
        l.minimize.top + l.minimize.h() / 2,
        l.minimize.right - s(7),
        l.minimize.top + l.minimize.h() / 2,
        C_MUTED,
        s(2).max(1),
    );
    let cx = l.close.left + l.close.w() / 2;
    let cy = l.close.top + l.close.h() / 2;
    let d = s(5);
    line(hdc, cx - d, cy - d, cx + d, cy + d, C_MUTED, s(2).max(1));
    line(hdc, cx + d, cy - d, cx - d, cy + d, C_MUTED, s(2).max(1));

    // 主卡片
    if app.enabled {
        gradient(hdc, l.hero, (255, 247, 237), (255, 235, 213), s(16));
        round_border(hdc, l.hero, s(16), rgb(253, 186, 116), s(1).max(1));
    } else {
        gradient(hdc, l.hero, (255, 255, 255), (241, 245, 251), s(16));
        round_border(hdc, l.hero, s(16), C_BORDER, s(1).max(1));
    }
    let icon_rc = RECT::new(l.hero.left + s(22), l.hero.top + s(25), s(56), s(56));
    if app.enabled {
        // 护眼态：浅护眼绿圆底 + 绿色眼睛图标
        ellipse_fill_flat(hdc, icon_rc, rgb(205, 253, 229));
        draw_eye_icon(hdc, icon_rc);
    } else {
        // 正常态：蓝色圆底 + 白色太阳
        ellipse_fill(hdc, icon_rc, rgb(59, 130, 246));
        draw_sun_moon(hdc, icon_rc, false, &s);
    }

    text(
        hdc,
        if app.enabled { "护眼模式已开启" } else { "当前为正常模式" },
        RECT::new(l.hero.left + s(94), l.hero.top + s(19), s(230), s(30)),
        app.fonts.bold,
        C_TEXT,
        0,
    );
    let desc = if app.enabled {
        format!("色温 {} K · 屏幕已变暖，适合长时间阅读", app.kelvin)
    } else {
        format!("色温 {} K · 屏幕原色，适合设计与观影", app.kelvin)
    };
    text(
        hdc,
        &desc,
        RECT::new(l.hero.left + s(94), l.hero.top + s(53), s(240), s(26)),
        app.fonts.small,
        C_MUTED,
        0,
    );

    // 开关
    round_fill(
        hdc,
        l.toggle,
        s(15),
        if app.enabled { accent } else { rgb(203, 213, 225) },
    );
    let knob = s(24);
    let kx = if app.enabled { l.toggle.right - s(27) } else { l.toggle.left + s(3) };
    let ky = l.toggle.top + (l.toggle.h() - knob) / 2;
    ellipse_fill(hdc, RECT::new(kx + s(1), ky + s(1), knob, knob), rgb(148, 163, 184));
    ellipse_fill(hdc, RECT::new(kx, ky, knob, knob), rgb(255, 255, 255));

    // 色温滑杆
    text(hdc, "色温", RECT::new(s(32), s(182), s(60), s(24)), app.fonts.body, C_TEXT, 0);
    text(
        hdc,
        &format!("{} K", app.kelvin),
        RECT::new(s(300), s(182), s(108), s(24)),
        app.fonts.bold,
        accent,
        DT_RIGHT,
    );
    round_fill(hdc, l.track, s(4), rgb(226, 232, 240));
    let ratio = (app.kelvin - MIN_KELVIN) as f32 / (MAX_KELVIN - MIN_KELVIN) as f32;
    let fill_w = (l.track.w() as f32 * ratio).round() as i32;
    if fill_w > 0 {
        round_fill(
            hdc,
            RECT::new(l.track.left, l.track.top, l.track.left + fill_w, l.track.h()),
            s(4),
            accent,
        );
    }
    let kx = l.track.left + fill_w;
    let kd = s(18);
    let ky = l.track.top - (kd - l.track.h()) / 2;
    ellipse_fill(hdc, RECT::new(kx - kd / 2 + s(1), ky + s(1), kd, kd), rgb(148, 163, 184));
    ellipse_fill(hdc, RECT::new(kx - kd / 2, ky, kd, kd), rgb(255, 255, 255));
    ellipse_outline(hdc, RECT::new(kx - kd / 2, ky, kd, kd), accent, s(2).max(1));
    text(hdc, "2200K  暖", RECT::new(s(32), s(246), s(120), s(20)), app.fonts.small, C_GRAY, 0);
    text(
        hdc,
        "冷  6500K",
        RECT::new(s(288), s(246), s(120), s(20)),
        app.fonts.small,
        C_GRAY,
        DT_RIGHT,
    );

    // 预设按钮
    for (i, (kelvin, label)) in PRESETS.iter().enumerate() {
        let rc = l.pills[i];
        let selected = if *kelvin == MAX_KELVIN {
            !app.enabled
        } else {
            app.enabled && app.kelvin == *kelvin
        };
        let hovered = app.hot == Hot::Preset(i);
        if selected {
            let tint = if app.enabled { rgb(255, 237, 213) } else { rgb(219, 234, 254) };
            round_fill(hdc, rc, s(10), tint);
            round_border(hdc, rc, s(10), accent, s(1).max(1));
        } else {
            round_fill(hdc, rc, s(10), if hovered { rgb(241, 245, 249) } else { rgb(255, 255, 255) });
            round_border(hdc, rc, s(10), C_BORDER, s(1).max(1));
        }
        text(
            hdc,
            label,
            rc,
            if selected { app.fonts.body } else { app.fonts.small },
            if selected { accent } else { C_MUTED },
            DT_CENTER,
        );
    }

    // 配色色板（Koodo Reader 风格）
    text(hdc, "配色", RECT::new(s(28), s(326), s(60), s(20)), app.fonts.body, C_TEXT, 0);
    let custom_active = !TINTS[..TINT_PRESETS].iter().any(|t| (t.0, t.1, t.2) == app.tint);
    for (i, item) in TINTS.iter().enumerate() {
        let rc = l.tints[i];
        let d = s(28);
        let sx = rc.left + (rc.w() - d) / 2;
        let sy = rc.top + s(2);
        let selected = if i == TINT_PRESETS {
            custom_active
        } else {
            app.tint.0 == item.0 && app.tint.1 == item.1 && app.tint.2 == item.2
        };
        let color = if i == TINT_PRESETS { rgb(248, 250, 252) } else { rgb(item.0, item.1, item.2) };
        ellipse_fill(hdc, RECT::new(sx + s(1), sy + s(1), d, d), rgb(148, 163, 184));
        if selected || app.hot == Hot::Tint(i) {
            ellipse_outline(
                hdc,
                RECT::new(sx - s(3), sy - s(3), d + s(6), d + s(6)),
                if selected { accent } else { C_BORDER },
                s(2).max(1),
            );
        }
        ellipse_fill(hdc, RECT::new(sx, sy, d, d), color);
        ellipse_outline(hdc, RECT::new(sx, sy, d, d), C_BORDER, s(1).max(1));
        if i == TINT_PRESETS {
            let cx = sx + d / 2;
            let cy = sy + d / 2;
            let dot = s(5);
            ellipse_fill(hdc, RECT::new(cx - s(7), cy - dot / 2, dot, dot), rgb(239, 68, 68));
            ellipse_fill(hdc, RECT::new(cx - dot / 2, cy - dot / 2, dot, dot), rgb(34, 197, 94));
            ellipse_fill(hdc, RECT::new(cx + s(2), cy - dot / 2, dot, dot), rgb(59, 130, 246));
        }
        text(
            hdc,
            item.3,
            RECT::new(rc.left, rc.top + s(34), rc.w(), s(20)),
            app.fonts.small,
            if selected { accent } else { C_MUTED },
            DT_CENTER,
        );
    }

    // 底栏
    line(hdc, s(20), s(470), cr.right - s(20), s(470), C_BORDER, s(1).max(1));
    round_fill(hdc, l.autostart, s(4), rgb(255, 255, 255));
    round_border(hdc, l.autostart, s(4), if app.autostart { accent } else { rgb(148, 163, 184) }, s(1).max(1));
    if app.autostart {
        let x = l.autostart.left;
        let y = l.autostart.top + l.autostart.h() / 2;
        line(hdc, x + s(4), y, x + s(7), y + s(4), accent, s(2).max(1));
        line(hdc, x + s(7), y + s(4), x + s(13), y - s(3), accent, s(2).max(1));
    }
    text(hdc, "开机自启", RECT::new(s(54), s(482), s(110), s(26)), app.fonts.small, C_TEXT, 0);

    if app.hot == Hot::About {
        round_fill(hdc, l.about, s(6), rgb(241, 245, 249));
    }
    let exit_armed = app.exit_armed && app.exit_armed_at.elapsed().as_secs() < 3;
    if exit_armed {
        round_fill(hdc, l.exit, s(6), rgb(220, 38, 38));
    } else if app.hot == Hot::Exit {
        round_fill(hdc, l.exit, s(6), rgb(254, 226, 226));
    }
    text(hdc, "说明", l.about, app.fonts.small, C_MUTED, DT_CENTER);
    text(
        hdc,
        if exit_armed { "再点一次" } else { "退出" },
        l.exit,
        app.fonts.small,
        if exit_armed { rgb(255, 255, 255) } else { rgb(220, 38, 38) },
        DT_CENTER,
    );

    if app.apply_failed {
        text(
            hdc,
            "色温未生效？以管理员身份运行一次即可解锁完整色温范围",
            RECT::new(s(28), s(516), s(384), s(20)),
            app.fonts.small,
            rgb(220, 38, 38),
            0,
        );
    } else {
        text(
            hdc,
            "托盘左键切换 · 双击打开面板 · Ctrl + Alt + E 快捷切换",
            RECT::new(s(28), s(516), s(384), s(20)),
            app.fonts.small,
            C_GRAY,
            0,
        );
    }
}

unsafe fn paint(app: &App, hdc: HDC) {
    let mut cr: RECT = std::mem::zeroed();
    GetClientRect(app.hwnd, &mut cr);
    let mem = CreateCompatibleDC(hdc);
    let bmp = CreateCompatibleBitmap(hdc, cr.w(), cr.h());
    let old = SelectObject(mem, bmp as HGDIOBJ);
    draw_all(app, mem);
    BitBlt(hdc, 0, 0, cr.w(), cr.h(), mem, 0, 0, SRCCOPY);
    SelectObject(mem, old);
    DeleteObject(bmp as HGDIOBJ);
    DeleteDC(mem);
}

// ------------------------------ 托盘 / 逻辑 ------------------------------

unsafe fn make_font(pt: i32, weight: i32, scale: f32) -> HFONT {
    let height = -((pt as f32 * 4.0 / 3.0 * scale).round() as i32);
    let face = wide("Microsoft YaHei UI");
    CreateFontW(height, 0, 0, 0, weight, 0, 0, 0, 1, 4, 0, 5, 0, face.as_ptr())
}

/// 托盘图标单像素取样：一个明亮的圆形太阳，太阳里面一个绿色半月牙。
///
/// 按 16px 小尺寸设计：只用大色块、不画深色描边、不画细碎细节，
/// 避免缩小后糊成「黑圆圈」。正常/护眼两态图案一致，仅太阳底色
/// 由亮黄转暖橙，用于提示当前模式。
fn tray_pixel(u: f32, v: f32, warm: bool) -> (u8, u8, u8, u8) {
    let d = ((u - 0.5).powi(2) + (v - 0.5).powi(2)).sqrt();
    if d > 0.480 {
        return (0, 0, 0, 0);
    }

    // 太阳圆盘：明亮暖色渐变
    let k = (u * 0.35 + v * 0.65).clamp(0.0, 1.0);
    let (top, bottom) = if warm {
        ((255u8, 188u8, 88u8), (238u8, 132u8, 38u8))
    } else {
        ((255u8, 216u8, 114u8), (247u8, 172u8, 54u8))
    };
    let blend = |a: u8, b: u8| -> u8 { (a as f32 + (b as f32 - a as f32) * k) as u8 };
    let mut col = (blend(top.0, bottom.0), blend(top.1, bottom.1), blend(top.2, bottom.2), 255u8);

    // 外缘一圈略深的暖橙，勾出太阳轮廓（同色系，不用深色描边）
    if d > 0.450 {
        col = ((col.0 as f32 * 0.90) as u8, (col.1 as f32 * 0.88) as u8, (col.2 as f32 * 0.86) as u8, 255);
    }

    // 太阳内部的绿色半月牙：外圆减去右上方内圆，形成居中 C 形月牙
    let outer = ((u - 0.480).powi(2) + (v - 0.500).powi(2)).sqrt();
    let cut = ((u - 0.605).powi(2) + (v - 0.480).powi(2)).sqrt();
    if outer <= 0.275 && cut > 0.245 {
        col = (42, 158, 102, 255); // 护眼绿
    }
    col
}

unsafe fn make_icon(warm: bool) -> HICON {
    // 按系统实际托盘小图标尺寸生成，避免 Windows 把 32×32 缩小到 16×16 时糊成一团。
    const SM_CXSMICON: i32 = 49;
    let n = GetSystemMetrics(SM_CXSMICON).clamp(16, 32) as usize;
    const SS: usize = 8; // 小尺寸图标用更高倍超采样
    let mut color = vec![0u8; n * n * 4];
    for y in 0..n {
        for x in 0..n {
            // 预乘 alpha 累加：透明样本(0,0,0,0)不能参与 RGB 平均，
            // 否则圆形边缘会被黑色污染，看起来像一圈黑边。
            let mut acc = [0f32; 4];
            for sy in 0..SS {
                for sx in 0..SS {
                    let u = (x as f32 + (sx as f32 + 0.5) / SS as f32) / n as f32;
                    let v = (y as f32 + (sy as f32 + 0.5) / SS as f32) / n as f32;
                    let c = tray_pixel(u, v, warm);
                    let a = f32::from(c.3) / 255.0;
                    acc[0] += f32::from(c.0) * a;
                    acc[1] += f32::from(c.1) * a;
                    acc[2] += f32::from(c.2) * a;
                    acc[3] += a;
                }
            }
            let (r, g, b) = if acc[3] > 0.0 {
                (acc[0] / acc[3], acc[1] / acc[3], acc[2] / acc[3])
            } else {
                (0.0, 0.0, 0.0)
            };
            let alpha = acc[3] / (SS * SS) as f32;
            let i = (y * n + x) * 4;
            color[i] = b as u8;     // B
            color[i + 1] = g as u8; // G
            color[i + 2] = r as u8; // R
            color[i + 3] = (alpha * 255.0).round() as u8; // A
        }
    }
    // 1bpp AND mask：每行必须按 DWORD(4 字节) 对齐，全 0 表示不做遮罩
    let row_bytes = ((n + 31) / 32) * 4;
    let mask = vec![0u8; row_bytes * n];
    let hbm_color = CreateBitmap(n as i32, n as i32, 1, 32, color.as_ptr().cast::<c_void>());
    let hbm_mask = CreateBitmap(n as i32, n as i32, 1, 1, mask.as_ptr().cast::<c_void>());
    let info = ICONINFO {
        fIcon: 1,
        xHotspot: 0,
        yHotspot: 0,
        hbmMask: hbm_mask,
        hbmColor: hbm_color,
    };
    CreateIconIndirect(&info)
}

unsafe fn notify(app: &App, message: u32) {
    let mut nid: NOTIFYICONDATAW = std::mem::zeroed();
    nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
    nid.hWnd = app.hwnd;
    nid.uID = TRAY_ID;
    nid.uFlags = NIF_ICON | NIF_TIP | NIF_MESSAGE;
    nid.uCallbackMessage = TRAY_MSG;
    nid.hIcon = app.icons[if app.enabled { 1 } else { 0 }];
    let tip = if app.enabled {
        format!("Light Tweak · 护眼模式 {}K（单击切换）", app.kelvin)
    } else {
        "Light Tweak · 正常模式（单击切换）".to_string()
    };
    for (i, c) in tip.encode_utf16().take(127).enumerate() {
        nid.szTip[i] = c;
    }
    Shell_NotifyIconW(message, &mut nid);
}

unsafe fn apply_current(app: &mut App) {
    let ok = if app.enabled {
        gamma::apply_tint(app.kelvin, app.tint)
    } else if let Some(original) = app.original {
        gamma::restore(&original)
    } else {
        true
    };
    app.apply_failed = !ok;
}

unsafe fn save_settings(app: &App) {
    config::save(&config::Settings {
        enabled: app.enabled,
        kelvin: app.kelvin,
        autostart: app.autostart,
        tint: app.tint,
    });
}

unsafe fn toggle_mode(app: &mut App) {
    // 开关只负责开/关护眼，不改变用户已选的色调与色温。
    app.enabled = !app.enabled;
    if app.enabled && app.tint == (255, 255, 255) {
        // 仍是默认白色时，开启护眼采用绿豆沙（最常用）
        app.tint = DEFAULT_EYE_TINT;
    }
    apply_current(app);
    notify(app, NIM_MODIFY);
    save_settings(app);
    InvalidateRect(app.hwnd, std::ptr::null(), 1);
}

unsafe fn apply_preset(app: &mut App, index: usize) {
    // 色温预设只改色温，不改开关状态；是否护眼由开关/配色决定。
    let (kelvin, _) = PRESETS[index];
    app.kelvin = kelvin;
    apply_current(app);
    notify(app, NIM_MODIFY);
    save_settings(app);
    InvalidateRect(app.hwnd, std::ptr::null(), 1);
}

unsafe fn apply_tint_choice(app: &mut App, index: usize) {
    if index == TINT_PRESETS {
        // 自定义：调用 Windows 取色器，配色立即作用于屏幕。
        let mut custom = [0u32; 16];
        let mut cc: CHOOSECOLORW = std::mem::zeroed();
        cc.lStructSize = std::mem::size_of::<CHOOSECOLORW>() as u32;
        cc.hwndOwner = app.hwnd;
        cc.rgbResult = rgb(app.tint.0, app.tint.1, app.tint.2);
        cc.lpCustColors = custom.as_mut_ptr();
        cc.Flags = CC_RGBINIT | CC_FULLOPEN | CC_ANYCOLOR;
        if ChooseColorW(&mut cc) == 0 {
            return; // 用户取消
        }
        app.tint = (
            (cc.rgbResult & 0xFF) as u8,
            ((cc.rgbResult >> 8) & 0xFF) as u8,
            ((cc.rgbResult >> 16) & 0xFF) as u8,
        );
    } else {
        let (r, g, b, _) = TINTS[index];
        app.tint = (r, g, b);
    }
    // 色板只负责“选用哪个护眼色”：一律开启护眼，绝不关闭开关、也不改色温。
    // 想恢复原色请用大开关；色温由滑杆/预设单独控制，互不干扰。
    app.enabled = true;
    apply_current(app);
    notify(app, NIM_MODIFY);
    save_settings(app);
    InvalidateRect(app.hwnd, std::ptr::null(), 1);
}

unsafe fn set_kelvin_from_x(app: &mut App, x: i32) {
    let track = app.layout().track;
    let ratio = ((x - track.left) as f32 / track.w().max(1) as f32).clamp(0.0, 1.0);
    app.kelvin = (MIN_KELVIN as f32 + ratio * (MAX_KELVIN - MIN_KELVIN) as f32).round() as u16;
    apply_current(app);
    InvalidateRect(app.hwnd, std::ptr::null(), 0);
}

unsafe fn toggle_autostart(app: &mut App) {
    let target = !app.autostart;
    if config::set_autostart(target) {
        app.autostart = target;
        save_settings(app);
    } else {
        MessageBoxW(
            app.hwnd,
            wide("设置开机自启失败，请检查注册表权限。").as_ptr(),
            wide("Light Tweak").as_ptr(),
            0,
        );
    }
    InvalidateRect(app.hwnd, std::ptr::null(), 1);
}

unsafe fn show_window(app: &App) {
    ShowWindow(app.hwnd, SW_SHOW);
    SetForegroundWindow(app.hwnd);
    InvalidateRect(app.hwnd, std::ptr::null(), 1);
}

unsafe fn show_about(app: &App) {
    let msg = wide(
        "Light Tweak v1.0\n\n\
         · 单击大开关或托盘图标：护眼 / 正常一键切换\n\
         · 拖动滑杆：即时调节 2200K ~ 6500K 色温\n\
         · 配色色板：绿豆沙/银河白/杏仁黄等 11 种护眼色，或点“自定”取色\n\
         · Ctrl + Alt + E：全局快捷键切换\n\
         · 关闭窗口仅隐藏到托盘，右下角托盘菜单可退出\n\n\
         如果屏幕颜色没有变化，说明系统限制了 Gamma 范围，\n\
         请右键本程序选择“以管理员身份运行”一次完成解锁。",
    );
    MessageBoxW(app.hwnd, msg.as_ptr(), wide("关于Light Tweak").as_ptr(), 0);
}

unsafe fn handle_command(app: &mut App, id: usize) {
    match id {
        IDM_OPEN => show_window(app),
        IDM_TOGGLE => toggle_mode(app),
        IDM_AUTOSTART => toggle_autostart(app),
        IDM_EXIT => PostQuitMessage(0),
        _ => {}
    }
}

/// 退出防误触：第一次点击进入“待确认”（3 秒有效），第二次点击才真正退出。
unsafe fn arm_exit(app: &mut App) {
    let now = Instant::now();
    if app.exit_armed && now.duration_since(app.exit_armed_at).as_secs() < 3 {
        app.exit_armed = false;
        PostQuitMessage(0);
        return;
    }
    app.exit_armed = true;
    app.exit_armed_at = now;
    InvalidateRect(app.hwnd, std::ptr::null(), 1);
}

unsafe fn show_tray_menu(app: &mut App) {
    let mut pt: POINT = std::mem::zeroed();
    GetCursorPos(&mut pt);
    SetForegroundWindow(app.hwnd);
    let menu = CreatePopupMenu();
    AppendMenuW(menu, MF_STRING, IDM_OPEN, wide("打开面板").as_ptr());
    AppendMenuW(menu, MF_STRING, IDM_TOGGLE, wide("切换护眼模式").as_ptr());
    AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null());
    AppendMenuW(menu, MF_STRING, IDM_AUTOSTART, wide("开机自启").as_ptr());
    AppendMenuW(menu, MF_STRING, IDM_EXIT, wide("退出").as_ptr());
    let cmd = TrackPopupMenu(
        menu,
        TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_LEFTALIGN,
        pt.x,
        pt.y,
        0,
        app.hwnd,
        std::ptr::null(),
    );
    DestroyMenu(menu);
    if cmd > 0 {
        handle_command(app, cmd as usize);
    }
}

unsafe fn hit_test(app: &App, x: i32, y: i32) -> Hot {
    let l = app.layout();
    if l.close.contains(x, y) { return Hot::Close; }
    if l.minimize.contains(x, y) { return Hot::Minimize; }
    if l.hero.contains(x, y) { return Hot::Hero; }
    if l.slider_hit.contains(x, y) { return Hot::Slider; }
    for (i, rc) in l.pills.iter().enumerate() {
        if rc.contains(x, y) { return Hot::Preset(i); }
    }
    for (i, rc) in l.tints.iter().enumerate() {
        if rc.contains(x, y) { return Hot::Tint(i); }
    }
    if l.autostart.contains(x, y) { return Hot::AutoStart; }
    if l.about.contains(x, y) { return Hot::About; }
    if l.exit.contains(x, y) { return Hot::Exit; }
    Hot::None
}

unsafe fn app_from(hwnd: HWND) -> Option<&'static mut App> {
    let p = GetWindowLongPtrW(hwnd, GWLP_USERDATA);
    if p == 0 {
        None
    } else {
        Some(&mut *(p as *mut App))
    }
}

unsafe extern "system" fn wnd_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_CREATE => {
            let cs = &*(lparam as *const CREATESTRUCTW);
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, cs.lpCreateParams as isize);
            0
        }
        WM_PAINT => {
            let mut ps: PAINTSTRUCT = std::mem::zeroed();
            let hdc = BeginPaint(hwnd, &mut ps);
            if let Some(app) = app_from(hwnd) {
                paint(app, hdc);
            }
            EndPaint(hwnd, &ps);
            0
        }
        WM_MOUSEMOVE => {
            if let Some(app) = app_from(hwnd) {
                let x = lo_word(lparam);
                let y = hi_word(lparam);
                if app.dragging {
                    set_kelvin_from_x(app, x);
                } else {
                    let hot = hit_test(app, x, y);
                    if hot != app.hot {
                        app.hot = hot;
                        InvalidateRect(hwnd, std::ptr::null(), 0);
                    }
                    let cursor = if hot == Hot::None { IDC_ARROW } else { 32649 }; // IDC_HAND
                    SetCursor(LoadCursorW(std::ptr::null_mut(), cursor as *const u16));
                }
            }
            0
        }
        WM_LBUTTONDOWN => {
            if let Some(app) = app_from(hwnd) {
                let x = lo_word(lparam);
                let y = hi_word(lparam);
                let hot = hit_test(app, x, y);
                // 点击退出按钮以外的任何位置，都解除退出待确认状态。
                if hot != Hot::Exit && app.exit_armed {
                    app.exit_armed = false;
                    InvalidateRect(hwnd, std::ptr::null(), 1);
                }
                match hot {
                    Hot::Slider => {
                        app.dragging = true;
                        SetCapture(hwnd);
                        set_kelvin_from_x(app, x);
                    }
                    Hot::Hero => toggle_mode(app),
                    Hot::Preset(i) => apply_preset(app, i),
                    Hot::Tint(i) => apply_tint_choice(app, i),
                    Hot::AutoStart => toggle_autostart(app),
                    Hot::About => show_about(app),
                    Hot::Exit => arm_exit(app),
                    Hot::Minimize | Hot::Close => { ShowWindow(hwnd, SW_HIDE); }
                    Hot::None => {}
                }
            }
            0
        }
        WM_LBUTTONUP => {
            if let Some(app) = app_from(hwnd) {
                if app.dragging {
                    app.dragging = false;
                    ReleaseCapture();
                    save_settings(app);
                    notify(app, NIM_MODIFY);
                }
            }
            0
        }
        WM_COMMAND => {
            if let Some(app) = app_from(hwnd) {
                handle_command(app, (wparam & 0xFFFF) as usize);
            }
            0
        }
        WM_HOTKEY => {
            if wparam == HOTKEY_ID {
                if let Some(app) = app_from(hwnd) {
                    toggle_mode(app);
                }
            }
            0
        }
        TRAY_MSG => {
            if let Some(app) = app_from(hwnd) {
                match lparam as u32 {
                    0x0201 => toggle_mode(app), // WM_LBUTTONDOWN：一键切换
                    0x0203 => show_window(app), // WM_LBUTTONDBLCLK：打开面板
                    0x0204 => show_tray_menu(app), // WM_RBUTTONDOWN：菜单
                    _ => {}
                }
            }
            0
        }
        WM_CLOSE => {
            ShowWindow(hwnd, SW_HIDE);
            0
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

fn main() {
    unsafe {
        enable_dpi_awareness();
        if !config::acquire_single_instance() {
            return;
        }

        let settings = config::load();
        let instance = GetModuleHandleW(std::ptr::null());
        let class_name = wide("LightTweakClass");

        let mut wc: WNDCLASSEXW = std::mem::zeroed();
        wc.cbSize = std::mem::size_of::<WNDCLASSEXW>() as u32;
        wc.style = CS_HREDRAW | CS_VREDRAW;
        wc.lpfnWndProc = Some(wnd_proc);
        wc.hInstance = instance;
        wc.hCursor = LoadCursorW(std::ptr::null_mut(), IDC_ARROW as *const u16);
        wc.lpszClassName = class_name.as_ptr();
        if RegisterClassExW(&wc) == 0 {
            return;
        }

        let scale = {
            let dc = GetDC(std::ptr::null_mut());
            let dpi = GetDeviceCaps(dc, LOGPIXELSX);
            ReleaseDC(std::ptr::null_mut(), dc);
            (dpi as f32 / 96.0).clamp(1.0, 2.5)
        };
        let w = sc(WIN_W, scale);
        let h = sc(WIN_H, scale);
        let x = (GetSystemMetrics(SM_CXSCREEN) - w) / 2;
        let y = (GetSystemMetrics(SM_CYSCREEN) - h) / 2;

        let fonts = Fonts {
            title: make_font(15, 700, scale),
            bold: make_font(11, 600, scale),
            body: make_font(10, 500, scale),
            small: make_font(9, 400, scale),
        };
        let icons = make_icon(false);
        let icons = [icons, make_icon(true)];

        // 先记录原始 ramp，再决定是否上色；退出时还原，不留残色。
        let original = gamma::save_original();

        let app = Box::new(App {
            hwnd: std::ptr::null_mut(),
            enabled: settings.enabled,
            kelvin: settings.kelvin,
            tint: settings.tint,
            autostart: settings.autostart,
            scale,
            dragging: false,
            hot: Hot::None,
            icons,
            fonts,
            original,
            apply_failed: false,
            tray_added: false,
            hotkey_added: false,
            exit_armed: false,
            exit_armed_at: Instant::now(),
        });

        let ptr = Box::into_raw(app);
        let hwnd = CreateWindowExW(
            WS_EX_TOOLWINDOW,
            class_name.as_ptr(),
            wide("Light Tweak").as_ptr(),
            WS_POPUP,
            x,
            y,
            w,
            h,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            instance,
            ptr as *mut c_void,
        );
        if hwnd.is_null() {
            drop(Box::from_raw(ptr));
            return;
        }
        (*ptr).hwnd = hwnd;
        let rgn = CreateRoundRectRgn(0, 0, w + 1, h + 1, sc(18, scale) * 2, sc(18, scale) * 2);
        SetWindowRgn(hwnd, rgn, 1);
        SendMessageW(hwnd, WM_SETICON, 0, (*ptr).icons[0] as LPARAM);

        gamma::unlock_once();
        if let Some(original) = (*ptr).original {
            gamma::restore(&original);
        }
        if (*ptr).enabled {
            (*ptr).apply_failed = !gamma::apply_tint((*ptr).kelvin, (*ptr).tint);
        }

        notify(&*ptr, NIM_ADD);
        (*ptr).tray_added = true;
        (*ptr).hotkey_added = RegisterHotKey(
            hwnd,
            HOTKEY_ID as i32,
            MOD_CONTROL | MOD_ALT | MOD_NOREPEAT,
            b'E' as u32,
        ) != 0;

        ShowWindow(hwnd, SW_SHOW);
        UpdateWindow(hwnd);

        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        // 干净退出：托盘 → 热键 → 还原屏幕 → 释放 GDI 资源
        let app = &mut *ptr;
        if app.tray_added {
            notify(app, NIM_DELETE);
            app.tray_added = false;
        }
        if app.hotkey_added {
            UnregisterHotKey(app.hwnd, HOTKEY_ID as i32);
            app.hotkey_added = false;
        }
        if let Some(original) = app.original {
            gamma::restore(&original);
            app.original = None;
        }
        DestroyIcon(app.icons[0]);
        DestroyIcon(app.icons[1]);
        DeleteObject(app.fonts.title as HGDIOBJ);
        DeleteObject(app.fonts.bold as HGDIOBJ);
        DeleteObject(app.fonts.body as HGDIOBJ);
        DeleteObject(app.fonts.small as HGDIOBJ);
        drop(Box::from_raw(ptr));
    }
}
