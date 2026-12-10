#!/usr/bin/env python3
# Makes modules/gui/font.cfl: DejaVu Sans drawn into small alpha bitmaps
# (16 levels), so text looks the same on every system. Needs Pillow.
#   python3 tools/gui_font.py [path/to/fonts] > modules/gui/font.cfl
import sys
from PIL import Image, ImageDraw, ImageFont

DIR = sys.argv[1] if len(sys.argv) > 1 else "/usr/share/fonts/truetype/dejavu"
STYLES = [  # name, file, pixel size
    ("normal", "DejaVuSans.ttf", 13),
    ("bold", "DejaVuSans-Bold.ttf", 13),
    ("big", "DejaVuSans.ttf", 18),
    # twice as big: what Scaling.sharp makes the letters for other scales
    # from (only programs that use it have them)
    ("normal2", "DejaVuSans.ttf", 26),
    ("bold2", "DejaVuSans-Bold.ttf", 26),
    ("big2", "DejaVuSans.ttf", 36),
]
# the letters, in table order: ASCII, Latin-1, Hebrew, then a few more
# (glyph() in the output maps a letter's number to its place)
EXTRA = [0x2013, 0x2014, 0x2018, 0x2019, 0x201C, 0x201D, 0x2022, 0x2026, 0x20AC, 0x05BE, 0x05F3, 0x05F4, 0x20AA]
CODES = list(range(32, 127)) + list(range(160, 256)) + list(range(0x5D0, 0x5EB)) + EXTRA
HEX = "0123456789abcdef"

# One character each: the numbers 0-61, and the pixels' runs (below).
ABC = "0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz"


def runs(vals):
    """Pixels 0-15 as characters: 0-15 a run of 1-16 empty pixels, 16-31 a
    run of 1-16 full ones, 32-45 one pixel of 1-14."""
    out, i = [], 0
    while i < len(vals):
        v = vals[i]
        if v in (0, 15):
            r = 1
            while i + r < len(vals) and vals[i + r] == v and r < 16:
                r += 1
            out.append(ABC[(0 if v == 0 else 16) + r - 1])
            i += r
        else:
            out.append(ABC[32 + v - 1])
            i += 1
    return "".join(out)


def style(name, file, size):
    f = ImageFont.truetype(f"{DIR}/{file}", size)
    ascent, descent = f.getmetrics()
    metrics, vals = [], []
    for code in CODES:
        ch = chr(code)
        adv = round(f.getlength(ch))
        l, t, r, b = f.getbbox(ch)
        w, h = max(r - l, 0), max(b - t, 0)
        if w and h:
            img = Image.new("L", (w, h), 0)
            ImageDraw.Draw(img).text((-l, -t), ch, font=f, fill=255)
            for y in range(h):
                for x in range(w):
                    vals.append(round(img.getpixel((x, y)) / 17))
        for v in (adv, l + 8, t + 8, w, h):
            assert 0 <= v < len(ABC), (name, ch, v)
        metrics += [adv, l + 8, t + 8, w, h]
    m = "".join(ABC[v] for v in metrics)
    px = runs(vals)
    out = [f"fn font_{name}() -> Font {{"]
    out.append(f"    // {file} at {size} px: for each letter (see glyph()) five numbers,")
    out.append("    // one character each (see font_from): its advance, where its picture")
    out.append("    // starts (x + 8, y + 8 from the line's top) and its size; then all")
    out.append("    // the pictures' pixels")
    out.append(f'    m := "{m}"')
    chunks = [px[i:i + 88] for i in range(0, len(px), 88)]
    out.append(f'    p := ("{chunks[0]}" +')
    for c in chunks[1:-1]:
        out.append(f'        "{c}" +')
    out.append(f'        "{chunks[-1]}")')
    out.append(f"    return font_from({ascent + descent}, {ascent}, m, p)")
    out.append("}")
    return "\n".join(out)


print("""// gui's letters: DejaVu Sans, drawn into small pictures by
// tools/gui_font.py (in corfli's source), so text looks the same everywhere.
//
// DejaVu fonts: Bitstream Vera Fonts Copyright (c) 2003 by Bitstream, Inc.
// All Rights Reserved. Bitstream Vera is a trademark of Bitstream, Inc.
// DejaVu changes are in the public domain. Permission is hereby granted,
// free of charge, to any person obtaining a copy of the fonts accompanying
// this license ("Fonts") and associated documentation files (the "Font
// Software"), to reproduce and distribute the Font Software, including
// without limitation the rights to use, copy, merge, publish, distribute,
// and/or sell copies of the Font Software, and to permit persons to whom the
// Font Software is furnished to do so, subject to the conditions in the
// Bitstream Vera license (https://dejavu-fonts.github.io/License.html).
""")
print('''// ---------- letters ----------

struct Font {
    int height
    int ascent
    int[] metrics
    // how much each pixel is covered, 0 to 15
    byte[] alpha
}

// Where a letter is in a font's tables: ASCII, Latin-1 (é, ñ, ü...), Hebrew,
// and a few more (– — ‘ ’ “ ” • … € ₪ and Hebrew punctuation); others are ?.
fn glyph(int code) -> int {
    if code >= 32 and code <= 126 {
        return code - 32
    }
    if code >= 160 and code <= 255 {
        return code - 65
    }
    if code >= 0x5D0 and code <= 0x5EA {
        return code - 0x5D0 + 191
    }
    switch code {
        case 0x2013:
            return 218
        case 0x2014:
            return 219
        case 0x2018:
            return 220
        case 0x2019:
            return 221
        case 0x201C:
            return 222
        case 0x201D:
            return 223
        case 0x2022:
            return 224
        case 0x2026:
            return 225
        case 0x20AC:
            return 226
        case 0x05BE:
            return 227
        case 0x05F3:
            return 228
        case 0x05F4:
            return 229
        case 0x20AA:
            return 230
    }
    return 31
}

fn text_width(Font f, string s) -> int {
    w := 0
    for c in s.chars() {
        w += f.metrics[glyph(int(c)) * 6]
    }
    return w
}

// A font from the characters font_normal() and the others give: five
// numbers a letter (advance, x + 8, y + 8, width, height) and the pixels'
// runs; metrics gets a sixth, where the letter's pixels start in alpha.
fn font_from(int height, int ascent, string m, string p) -> Font {
    int[] digit := [0].repeat(128)
    abc := "0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz"
    k := 0
    for c in abc.chars() {
        digit[int(c)] = k
        k += 1
    }
    // made as big as they'll be first, so nothing is left over from growing
    ms := m.chars()
    int[] metrics := [0].repeat(ms.len / 5 * 6)
    at := 0
    for g in 0..ms.len / 5 {
        w := digit[int(ms[5 * g + 3])]
        h := digit[int(ms[5 * g + 4])]
        metrics[6 * g] = digit[int(ms[5 * g])]
        metrics[6 * g + 1] = digit[int(ms[5 * g + 1])] - 8
        metrics[6 * g + 2] = digit[int(ms[5 * g + 2])] - 8
        metrics[6 * g + 3] = w
        metrics[6 * g + 4] = h
        metrics[6 * g + 5] = at
        at += w * h
    }
    byte[] alpha := [0].repeat(at)
    i := 0
    for c in p {
        v := digit[int(c)]
        if v < 32 {
            // a run of empty (or full) pixels
            if v >= 16 {
                for r in 0..v % 16 + 1 {
                    alpha[i + r] = 15
                }
            }
            i += v % 16 + 1
        } else {
            alpha[i] = byte(v - 31)
            i += 1
        }
    }
    return Font(height = height, ascent = ascent, metrics = metrics, alpha = alpha)
}

// A font's letters at pct percent of the plain size, from the ones twice
// that (font_scaled(font_normal2(), 150) is normal at 1.5 times): each new
// pixel the average of 16 points of the bigger picture. The widths stay the
// plain letters' (gui lays text out with those).
fn font_scaled(Font big, int pct) -> Font {
    n := big.metrics.len / 6
    int[] metrics := [0].repeat(n * 6)
    byte[] alpha := []
    for g in 0..n {
        ml := big.metrics[6 * g + 1]
        mt := big.metrics[6 * g + 2]
        mw := big.metrics[6 * g + 3]
        mh := big.metrics[6 * g + 4]
        off := big.metrics[6 * g + 5]
        metrics[6 * g] = (big.metrics[6 * g] * pct + 100) / 200
        metrics[6 * g + 5] = alpha.len
        if mw == 0 or mh == 0 {
            continue
        }
        // the new picture's box, in the new size's pixels
        left := floor_div(ml * pct, 200)
        top := floor_div(mt * pct, 200)
        right := -floor_div(-(ml + mw) * pct, 200)
        bottom := -floor_div(-(mt + mh) * pct, 200)
        metrics[6 * g + 1] = left
        metrics[6 * g + 2] = top
        metrics[6 * g + 3] = right - left
        metrics[6 * g + 4] = bottom - top
        for ty in top..bottom {
            for tx in left..right {
                sum := 0
                for sy in 0..4 {
                    my := floor_div((ty * 8 + sy * 2 + 1) * 200, 8 * pct) - mt
                    if my < 0 or my >= mh {
                        continue
                    }
                    for sx in 0..4 {
                        mx := floor_div((tx * 8 + sx * 2 + 1) * 200, 8 * pct) - ml
                        if mx >= 0 and mx < mw {
                            sum += int(big.alpha[off + my * mw + mx])
                        }
                    }
                }
                alpha.add(byte((sum + 8) / 16))
            }
        }
    }
    return Font(height = (big.height * pct + 100) / 200, ascent = (big.ascent * pct + 100) / 200, metrics = metrics, alpha = alpha)
}

// a / b rounded down (b > 0), negative a too.
fn floor_div(int a, int b) -> int {
    if a >= 0 {
        return a / b
    }
    return -((b - 1 - a) / b)
}

// ---------- right to left ----------

fn is_rtl(int code) -> bool {
    return code >= 0x590 and code <= 0x5FF
}

// Does it lead a direction (a letter or a digit), or follow (spaces, most
// punctuation)?
fn is_strong(int code) -> bool {
    if code >= 48 and code <= 57 {
        return true
    }
    if code >= 65 and code <= 90 or code >= 97 and code <= 122 {
        return true
    }
    return code >= 0xC0 and code != 0xD7 and code != 0xF7 and code < 0x2000
}

// Which way each letter goes: 1 right to left, 0 left to right. Hebrew
// leads one way, letters and digits the other, and spaces and punctuation
// between two of the same direction go with them, else with the text's
// (the direction of its first letter).
fn bidi_dirs(char[] cs) -> int[] {
    n := cs.len
    // -1: not decided yet
    int[] dir := []
    base := -1
    for c in cs {
        code := int(c)
        if is_rtl(code) {
            dir.add(1)
        } else if is_strong(code) {
            dir.add(0)
        } else {
            dir.add(-1)
        }
        if base < 0 and dir[dir.len - 1] >= 0 {
            base = dir[dir.len - 1]
        }
    }
    base = max(base, 0)
    i := 0
    while i < n {
        if dir[i] != -1 {
            i += 1
            continue
        }
        j := i
        while j < n and dir[j] == -1 {
            j += 1
        }
        before := base
        if i > 0 {
            before = dir[i - 1]
        }
        after := base
        if j < n {
            after = dir[j]
        }
        d := base
        if before == after {
            d = before
        }
        for k in i..j {
            dir[k] = d
        }
        i = j
    }
    return dir
}

// The order to show the letters in (their places in cs, left to right):
// right to left runs backwards, and in text that starts with Hebrew, the
// runs themselves right to left. A simplified Unicode bidi: enough for
// Hebrew mixed with words and numbers.
fn bidi_order(char[] cs) -> int[] {
    dir := bidi_dirs(cs)
    n := cs.len
    int[] order := []
    rtl_text := false
    any := false
    for c in cs {
        code := int(c)
        if is_rtl(code) {
            any = true
        }
    }
    for c in cs {
        code := int(c)
        if is_rtl(code) {
            rtl_text = true
            break
        }
        if is_strong(code) {
            break
        }
    }
    if !any {
        for i in 0..n {
            order.add(i)
        }
        return order
    }
    int[] starts := []
    int[] ends := []
    i := 0
    while i < n {
        j := i
        while j < n and dir[j] == dir[i] {
            j += 1
        }
        starts.add(i)
        ends.add(j)
        i = j
    }
    for r in 0..starts.len {
        run := r
        if rtl_text {
            run = starts.len - 1 - r
        }
        a := starts[run]
        b := ends[run]
        if dir[a] == 1 {
            k := b - 1
            while k >= a {
                order.add(k)
                k -= 1
            }
        } else {
            for k in a..b {
                order.add(k)
            }
        }
    }
    return order
}

// The letters in the order they're shown, brackets turned around where
// they go right to left.
fn bidi(string s) -> string {
    cs := s.chars()
    order := bidi_order(cs)
    dir := bidi_dirs(cs)
    out := ""
    for k in 0..order.len {
        c := cs[order[k]]
        if dir[order[k]] != 1 {
            out += "{c}"
            continue
        }
        switch c {
            case '(':
                out += ")"
            case ')':
                out += "("
            case '[':
                out += "]"
            case ']':
                out += "["
            case '<':
                out += ">"
            case '>':
                out += "<"
            default:
                out += "{c}"
        }
    }
    return out
}''')
print()
print("\n\n".join(style(*s) for s in STYLES))
