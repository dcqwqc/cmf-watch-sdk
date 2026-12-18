"""Emoji pack (docs/emoji.md): a folder of PNGs to the stock emoji font format, installed over BLE into the stub's
emoji slot (stub 15, Watch Pro 2). The stock text font draws its emoji from it after the next restart."""
from pathlib import Path
import struct

from . import icon, install as inst

HEAD = struct.Struct("<II8x")
ENTRY = struct.Struct("<IHHIHH")  # code point, w, h, offset, advance, y
SIDE = 30
GLYPH = SIDE * SIDE * 3
MAX_COUNT = 1024  # wp2_core::emoji::MAX_COUNT
ADVANCE, Y = 33, 7  # as every stock entry
# the stock text font draws code points up to here itself (2 bpp, no colour): a pack glyph there never shows
TEXT_FONT_END = 0x1F2FF
EMOJI_SLOT = 0xFD
STUB_EMOJI = 15
SAMPLES = 4  # per axis and output pixel when a bigger PNG is scaled down
# the stock reader loads this glyph at open and draws it for every emoji the font lacks (docs/emoji.md); without it
# the first glyph of the pack would stand in for them
MISSING = 0x1F53E
# skin tone modifiers fall in the emoji font too: blank and zero-width, 👍🏽 shows as 👍 (a tone with no entry would
# draw the MISSING box after it)
TONES = range(0x1F3FB, 0x1F400)


def pixel(r: int, g: int, b: int, a: int) -> bytes:
    """8-bit RGBA to the font's 24-bit alpha << 18 | red << 12 | green << 6 | blue, little-endian."""
    return ((a >> 2) << 18 | (r >> 2) << 12 | (g >> 2) << 6 | b >> 2).to_bytes(3, "little")


def scale(w: int, h: int, rgba: bytes) -> bytes:
    """A square RGBA image to SIDE x SIDE: the mean of SAMPLES^2 points per pixel, colour weighted by alpha."""
    if w != h:
        raise ValueError(f"{w}x{h} is not square")
    if w == SIDE:
        return rgba
    out = bytearray()
    for oy in range(SIDE):
        for ox in range(SIDE):
            acc = [0, 0, 0, 0]
            for sy in range(SAMPLES):
                y = min(h - 1, ((oy * SAMPLES + sy) * 2 + 1) * h // (2 * SIDE * SAMPLES))
                for sx in range(SAMPLES):
                    x = min(w - 1, ((ox * SAMPLES + sx) * 2 + 1) * w // (2 * SIDE * SAMPLES))
                    r, g, b, a = rgba[(y * w + x) * 4:(y * w + x) * 4 + 4]
                    acc[0] += r * a
                    acc[1] += g * a
                    acc[2] += b * a
                    acc[3] += a
            alpha = acc[3]
            n = SAMPLES * SAMPLES
            out += bytes((acc[0] // alpha, acc[1] // alpha, acc[2] // alpha, alpha // n) if alpha else (0, 0, 0, 0))
    return bytes(out)


def glyph(w: int, h: int, rgba: bytes) -> bytes:
    px = scale(w, h, rgba)
    return b"".join(pixel(*px[i:i + 4]) for i in range(0, len(px), 4))


def missing() -> bytes:
    """A grey outlined box, the stand-in for emoji a pack lacks (MISSING)."""
    grey, clear = (154, 154, 154, 255), (0, 0, 0, 0)
    edge = lambda v: v in (4, 5, SIDE - 6, SIDE - 5)  # noqa: E731
    inside = lambda v: 4 <= v <= SIDE - 5  # noqa: E731
    return b"".join(pixel(*(grey if inside(x) and inside(y) and (edge(x) or edge(y)) else clear))
                    for y in range(SIDE) for x in range(SIDE))


def build(glyphs: dict[int, bytes]) -> bytes:
    """code point -> GLYPH bytes (glyph()) to a pack, index ascending; MISSING is added when the pack has none, the
    TONES always, blank and zero-width."""
    glyphs = {MISSING: missing(), **glyphs, **{t: bytes(GLYPH) for t in TONES}}
    if not 1 <= len(glyphs) <= MAX_COUNT:
        raise ValueError(f"{len(glyphs)} glyphs; a pack holds 1..{MAX_COUNT}")
    cps = sorted(glyphs)
    start = HEAD.size + ENTRY.size * len(cps)
    out = bytearray(HEAD.pack(0, len(cps)))
    for i, cp in enumerate(cps):
        if len(glyphs[cp]) != GLYPH:
            raise ValueError(f"U+{cp:04X}: {len(glyphs[cp])} bytes, not {GLYPH}")
        out += ENTRY.pack(cp, SIDE, SIDE, start + i * GLYPH, 0 if cp in TONES else ADVANCE, Y)
    for cp in cps:
        out += glyphs[cp]
    return bytes(out)


def check(data: bytes) -> list[int]:
    """The code points of a pack the stub takes (wp2_core::emoji::Check); ValueError says what it refuses."""
    if len(data) < HEAD.size:
        raise ValueError("shorter than the header")
    zero, count = HEAD.unpack_from(data)
    if zero or data[8:16] != bytes(8) or not 1 <= count <= MAX_COUNT:
        raise ValueError("bad header")
    end = HEAD.size + count * ENTRY.size
    if len(data) < HEAD.size + count * (ENTRY.size + GLYPH):
        raise ValueError("shorter than its glyphs")
    cps, prev = [], 0
    for i in range(count):
        cp, w, h, off, _, _ = ENTRY.unpack_from(data, HEAD.size + i * ENTRY.size)
        if cp <= prev or cp > 0x10FFFF:
            raise ValueError(f"entry {i}: code points must ascend")
        if (w, h) != (SIDE, SIDE):
            raise ValueError(f"U+{cp:04X}: {w}x{h}, not {SIDE}x{SIDE}")
        if off < end or off + GLYPH > len(data):
            raise ValueError(f"U+{cp:04X}: pixels outside the file")
        cps.append(cp)
        prev = cp
    return cps


def code_point(stem: str) -> int | None:
    """Twemoji-style names: `1f308`, `1f308-fe0f`, `U+1F308`. A sequence (`1f468-200d-1f469`) is None."""
    parts = [p for p in stem.lower().removeprefix("u+").split("-") if p != "fe0f"]
    if len(parts) != 1:
        return None
    try:
        return int(parts[0], 16)
    except ValueError:
        return None


def from_dir(folder: Path) -> tuple[dict[int, bytes], list[str]]:
    """Glyphs from every <code point>.png in folder, and the names left out with the reason."""
    glyphs, skipped = {}, []
    for png in sorted(folder.glob("*.png")):
        cp = code_point(png.stem)
        if cp is None:
            skipped.append(f"{png.name}: not a single code point")
        elif cp <= TEXT_FONT_END:
            skipped.append(f"{png.name}: U+{cp:04X} is drawn by the text font")
        else:
            try:
                glyphs[cp] = glyph(*icon.read_png(png.read_bytes()))
            except ValueError as e:
                skipped.append(f"{png.name}: {e}")
    return glyphs, skipped


async def install(s, data: bytes) -> int:
    """Uploads a pack into the emoji slot; the watch shows it from its next start. Returns its glyph count."""
    count = len(check(data))
    st = await inst.stub(s)
    if st.model != inst.MODEL_WP2 or st.version < STUB_EMOJI:
        raise ValueError(f"emoji packs need a Watch Pro 2 with stub {STUB_EMOJI}; this one runs "
                         f"{inst.MODEL_NAMES[st.model]} stub {st.version}")
    await inst.upload(s, EMOJI_SLOT, data, st.data_opcode)
    return count


async def remove(s) -> None:
    await inst.remove(s, EMOJI_SLOT)
