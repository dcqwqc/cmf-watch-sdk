import argparse
from pathlib import Path
import re

from PIL import Image, ImageDraw, ImageFont

OUT = Path(__file__).resolve().parent.parent / "fw/openform-cards/src"
TEXT = "".join(map(chr, range(0x20, 0x7F))) + "ÄÖÜäöüßéèà€°·×–—−…„“”‚‘’"
DIGITS = " 0123456789:.,+-−°%"
ICONS = {"⏵": "\ue037", "⏸": "\ue034", "⏮": "\ue045", "⏭": "\ue044"}


def numbers(name: str) -> list[int]:
    found = re.search(rf"{name}: \[i32; 4\] = \[([^\]]+)\]", (OUT / "tokens.rs").read_text())
    return [int(v) for v in found[1].split(",")]


def rle(levels: list[int]) -> bytes:
    out = bytearray()
    i = 0
    while i < len(levels):
        n = 1
        while n < 64 and i + n < len(levels) and levels[i + n] == levels[i]:
            n += 1
        out.append(levels[i] << 6 | n - 1)
        i += n
    return bytes(out)


def render(font: ImageFont.FreeTypeFont, char: str, baseline: int) -> tuple[int, int, int, int, bytes]:
    left, top, right, bottom = font.getbbox(char, anchor="ls")
    w, h = max(right - left, 0), max(bottom - top, 0)
    img = Image.new("L", (w or 1, h or 1))
    ImageDraw.Draw(img).text((-left, -top), char, 255, font=font, anchor="ls")
    box = img.getbbox()
    if not box:
        return 0, 0, 0, 0, b""
    img = img.crop(box)
    levels = [(v * 3 + 127) // 255 for v in img.tobytes()]
    return img.width, img.height, left + box[0], baseline + top + box[1], rle(levels)


def main() -> None:
    ap = argparse.ArgumentParser()
    ap.add_argument("--text-font", default="/usr/share/fonts/truetype/lato/Lato-Semibold.ttf")
    ap.add_argument("--icon-font", required=True, help="Material Symbols Rounded TTF")
    args = ap.parse_args()
    data = bytearray()
    faces = []
    for index, (px, icon_px) in enumerate(zip(numbers("TYPE_PX"), numbers("ICON_PX"))):
        line = px * 6 // 5
        font = ImageFont.truetype(args.text_font, px)
        ascent, descent = font.getmetrics()
        baseline = (line - ascent - descent) // 2 + ascent
        glyphs = []
        for char in sorted(DIGITS if index == 3 else TEXT):
            w, h, ox, oy, packed = render(font, char, baseline)
            glyphs.append((ord(char), round(font.getlength(char)), w, h, ox, oy, len(data)))
            data += packed
        if icon_px:
            icons = ImageFont.truetype(args.icon_font, icon_px)
            icons.set_variation_by_axes([1, 0, 48, 500])
            for char, source in sorted(ICONS.items()):
                w, h, ox, _, packed = render(icons, source, 0)
                glyphs.append((ord(char), icon_px, w, h, ox, (line - h) // 2, len(data)))
                data += packed
        faces.append((line, sorted(glyphs)))
    (OUT / "font.dat").write_bytes(data)
    rows = ["pub static FACES: [Face; 4] = ["]
    for line, glyphs in faces:
        rows.append(f"    Face {{ line: {line}, glyphs: &[")
        rows += [f"        g({c}, {a}, {w}, {h}, {x}, {y}, {o})," for c, a, w, h, x, y, o in glyphs]
        rows.append("    ] },")
    rows.append("];")
    head = """pub struct Glyph {
    pub code: u16,
    pub advance: u8,
    pub w: u8,
    pub h: u8,
    pub x: i8,
    pub y: i16,
    pub at: u32,
}

pub struct Face {
    pub line: i32,
    pub glyphs: &'static [Glyph],
}

pub static DATA: &[u8] = include_bytes!("font.dat");

const fn g(code: u16, advance: u8, w: u8, h: u8, x: i8, y: i16, at: u32) -> Glyph {
    Glyph { code, advance, w, h, x, y, at }
}
"""
    (OUT / "font.rs").write_text(head + "\n" + "\n".join(rows) + "\n")
    print(f"font.dat {len(data)} bytes, {sum(len(g) for _, g in faces)} glyphs")


if __name__ == "__main__":
    main()
