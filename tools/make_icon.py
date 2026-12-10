"""生成 Light Tweak 的应用图标：ICO + 可直接链入 exe 的 Win32 资源字节。

零第三方依赖：PNG 用标准库 zlib 手写，资源目录按 IMAGE_RESOURCE_DIRECTORY 布局拼装。
运行：python tools/make_icon.py
"""

import math
import os
import struct
import zlib

HERE = os.path.dirname(os.path.abspath(__file__))
SRC = os.path.join(HERE, "..", "src")
SIZES = [16, 32, 48, 64, 128, 256]


def mix(a, b, t):
    return tuple(int(a[i] + (b[i] - a[i]) * t) for i in range(3))


def inside_round_rect(u, v, x0, y0, x1, y1, r):
    if u < x0 or u > x1 or v < y0 or v > y1:
        return False
    cx = min(max(u, x0 + r), x1 - r)
    cy = min(max(v, y0 + r), y1 - r)
    return (u - cx) ** 2 + (v - cy) ** 2 <= r * r


def sample(u, v):
    # ---- 圆角方形底：深护眼墨绿渐变 + 左上柔光，质感厚重 ----
    if not inside_round_rect(u, v, 0.02, 0.02, 0.98, 0.98, 0.24):
        return (0, 0, 0, 0)
    t = u * 0.35 + v * 0.65
    bg = mix((28, 78, 63), (9, 34, 27), t)
    if v < 0.34:
        bg = mix(bg, (52, 116, 92), (0.34 - v) / 0.34 * 0.45)

    cx, cy = 0.5, 0.455
    d = math.hypot(u - cx, v - cy)

    # ---- 发光外环 ----
    if d <= 0.378:
        if d > 0.346:
            k = (0.378 - d) / 0.032
            return (*mix((86, 158, 126), (199, 237, 204), k), 255)

        # ---- 圆盘内部：左半暖阳(正常) / 右半月牙(护眼) ----
        if u < 0.5:
            col = mix((255, 168, 40), (255, 216, 92), (v - 0.10) / 0.71)
        else:
            col = mix((198, 224, 214), (255, 252, 240), (v - 0.10) / 0.71)

        # 太阳核心 + 8 道光芒
        sx, sy = 0.352, 0.455
        ds = math.hypot(u - sx, v - sy)
        if ds <= 0.090:
            return (255, 214, 74, 255)
        if 0.105 <= ds <= 0.150:
            for k in range(8):
                a = k * math.pi / 4
                dx, dy = math.cos(a), math.sin(a)
                along = (u - sx) * dx + (v - sy) * dy
                perp = abs(-(u - sx) * dy + (v - sy) * dx)
                if 0.0 <= along <= 0.150 and perp <= 0.010:
                    return (255, 226, 120, 255)

        # 弯月：奶油圆盘减去偏移圆
        mx, my = 0.648, 0.455
        d1 = math.hypot(u - mx, v - my)
        d2 = math.hypot(u - (mx + 0.058), v - (my - 0.048))
        if d1 <= 0.118 and d2 > 0.105:
            return (255, 250, 234, 255)

        # 中央能量分隔线
        if abs(u - 0.5) <= 0.009:
            return (199, 237, 204, 255)

        return (*col, 255)

    # ---- 底部切换双向箭头：表示“一键切换” ----
    ay = 0.888
    if abs(v - ay) <= 0.018 and 0.30 <= u <= 0.70:
        return (199, 237, 204, 255)
    for tip, sign in ((0.285, 1), (0.715, -1)):
        if min(tip, tip + sign * 0.075) <= u <= max(tip, tip + sign * 0.075):
            tt = (u - tip) * sign / 0.075
            if 0 <= tt <= 1 and abs(v - ay) <= 0.050 * (1 - tt):
                return (199, 237, 204, 255)

    return (*bg, 255)


def render_pixels(size):
    ss = 4 if size <= 32 else 3 if size <= 64 else 2
    out = bytearray(size * size * 4)
    for py in range(size):
        for px in range(size):
            acc = [0, 0, 0, 0]
            for sy in range(ss):
                for sx in range(ss):
                    u = (px + (sx + 0.5) / ss) / size
                    v = (py + (sy + 0.5) / ss) / size
                    c = sample(u, v)
                    for i in range(4):
                        acc[i] += c[i]
            n = ss * ss
            idx = (py * size + px) * 4
            out[idx:idx + 4] = bytes(acc[i] // n for i in range(4))
    return bytes(out)


def png_chunk(tag, data):
    return (
        struct.pack(">I", len(data))
        + tag
        + data
        + struct.pack(">I", zlib.crc32(tag + data) & 0xFFFFFFFF)
    )


def make_png(size, pixels):
    raw = b"".join(
        b"\x00" + pixels[y * size * 4:(y + 1) * size * 4] for y in range(size)
    )
    ihdr = struct.pack(">IIBBBBB", size, size, 8, 6, 0, 0, 0)
    return (
        b"\x89PNG\r\n\x1a\n"
        + png_chunk(b"IHDR", ihdr)
        + png_chunk(b"IDAT", zlib.compress(raw, 9))
        + png_chunk(b"IEND", b"")
    )


class Blob:
    def __init__(self):
        self.buf = bytearray(32)  # 预留根资源目录

    def align(self):
        while len(self.buf) % 4:
            self.buf.append(0)
        return len(self.buf)

    def add(self, data):
        off = self.align()
        self.buf.extend(data)
        return off

    def patch_root(self, data):
        self.buf[0:len(data)] = data


def dir_header(n_id):
    return struct.pack("<IIHHHH", 0, 0, 0, 0, 0, n_id)


def dir_entry(name_id, offset, is_dir):
    return struct.pack("<II", name_id, (0x80000000 if is_dir else 0) | offset)


def data_entry(offset, size):
    return struct.pack("<IIII", offset, size, 0, 0)


def fix_rsrc_rva(exe_path):
    """链接后修正 exe 资源段：IMAGE_RESOURCE_DATA_ENTRY.OffsetToData 必须是 RVA
    （相对 PE 映像基址），GNU ld 直接注入的原始字节里我们写的是段内偏移，
    Windows 按 RVA 解析会读到 PE 头导致图标无效。此函数遍历资源树，把每个
    DATA_ENTRY 的 OffsetToData 改为 段RVA + 段内偏移。"""
    d = bytearray(open(exe_path, "rb").read())
    pe = struct.unpack_from("<I", d, 0x3C)[0]
    coff = pe + 4
    nsec = struct.unpack_from("<H", d, coff + 2)[0]
    optsz = struct.unpack_from("<H", d, coff + 16)[0]
    magic = struct.unpack_from("<H", d, coff + 20)[0]
    ddoff = coff + 20 + (112 if magic == 0x20B else 96)
    res_rva, res_size = struct.unpack_from("<II", d, ddoff + 16)
    sec = coff + 20 + optsz
    secs = []
    for i in range(nsec):
        o = sec + i * 40
        name = bytes(d[o:o + 8]).rstrip(b"\0").decode("ascii", "replace")
        vs, va, rs, ro = struct.unpack_from("<IIII", d, o + 8)
        secs.append((name, va, vs, ro, rs))
    rsrc = next(s for s in secs if s[0] == ".rsrc")
    _, rva_base, _, raw, raw_size = rsrc
    RO = raw

    def hdr(off):
        return struct.unpack_from("<HH", d, RO + off + 12)  # named, id counts

    def walk_dir(off, depth=0):
        nn, ni = hdr(off)
        for i in range(nn + ni):
            _, ofs = struct.unpack_from("<II", d, RO + off + 16 + i * 8)
            is_dir = bool(ofs & 0x80000000)
            ofs &= 0x7FFFFFFF
            if is_dir:
                walk_dir(ofs, depth + 1)
            else:
                # IMAGE_RESOURCE_DATA_ENTRY: OffsetToData(RVA), Size, CodePage, Reserved
                cur = struct.unpack_from("<I", d, RO + ofs)[0]
                if cur < rva_base:  # 仍是段内偏移 → 转成 RVA
                    struct.pack_into("<I", d, RO + ofs, rva_base + cur)

    walk_dir(0)
    open(exe_path, "wb").write(d)
    print(f"fixed resource RVA in {os.path.basename(exe_path)} (base=0x{rva_base:x})")


def main():
    pngs = {s: make_png(s, render_pixels(s)) for s in SIZES}

    # ICO 文件（供检视/其他用途）
    ico = bytearray(struct.pack("<HHH", 0, 1, len(SIZES)))
    offset = 6 + 16 * len(SIZES)
    for s in SIZES:
        dim = s if s < 256 else 0
        ico.extend(struct.pack("<BBBBHHII", dim, dim, 0, 0, 1, 32, len(pngs[s]), offset))
        offset += len(pngs[s])
    for s in SIZES:
        ico.extend(pngs[s])
    with open(os.path.join(SRC, "icon.ico"), "wb") as f:
        f.write(ico)

    # Win32 资源树：RT_ICON(3) → 6 张 PNG；RT_GROUP_ICON(14) → 组目录
    blob = Blob()
    icon_data = []
    for idx, s in enumerate(SIZES, start=1):
        off = blob.add(pngs[s])
        icon_data.append((idx, off, len(pngs[s])))

    group = bytearray(struct.pack("<HHH", 0, 1, len(SIZES)))
    for idx, s in enumerate(SIZES, start=1):
        dim = s if s < 256 else 0
        group.extend(struct.pack("<BBBBHHIH", dim, dim, 0, 0, 1, 32, len(pngs[s]), idx))
    group_off = blob.add(bytes(group))

    icon_descriptors = [
        blob.add(data_entry(off, size)) for _, off, size in icon_data
    ]
    group_descriptor = blob.add(data_entry(group_off, len(group)))

    type3 = dir_header(len(SIZES)) + b"".join(
        dir_entry(idx, desc, False) for (idx, _, _), desc in zip(icon_data, icon_descriptors)
    )
    type3_off = blob.add(type3)
    type14 = dir_header(1) + dir_entry(1, group_descriptor, False)
    type14_off = blob.add(type14)

    root = (
        dir_header(2)
        + dir_entry(3, type3_off, True)
        + dir_entry(14, type14_off, True)
    )
    blob.patch_root(root)
    resource = bytes(blob.buf)

    # 输出可被 Rust 直接链入 .rsrc 段的静态数组
    lines = [
        "// @generated by tools/make_icon.py — 请勿手工修改",
        "#![allow(dead_code)]",
        "#[used]",
        '#[link_section = ".rsrc"]',
        f"pub static ICON_RESOURCE: [u8; {len(resource)}] = [",
    ]
    for i in range(0, len(resource), 16):
        chunk = resource[i:i + 16]
        lines.append("    " + ", ".join(f"0x{b:02x}" for b in chunk) + ",")
    lines.append("];")
    lines.append("")
    with open(os.path.join(SRC, "icon_res.rs"), "w", encoding="utf-8") as f:
        f.write("\n".join(lines))

    print(f"icon.ico: {len(ico)} bytes; .rsrc: {len(resource)} bytes")


if __name__ == "__main__":
    import sys
    if len(sys.argv) > 1 and sys.argv[1] == "--fix-exe":
        for arg in sys.argv[2:]:
            fix_rsrc_rva(arg)
    else:
        main()
