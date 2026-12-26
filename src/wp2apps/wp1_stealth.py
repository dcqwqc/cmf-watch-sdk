"""Host compiler, codecs (RLE1, RLE2, PAL4), OFV1 offline vault packer, and 0x90A5 wire codec
for `fw/wp1-stealth-vault` on CMF Watch Pro 1 (410x502 AMOLED).

Pure Python + Pillow (zero extra dependencies outside the locked cmf-watch-sdk venv).
"""

from __future__ import annotations

import asyncio
from dataclasses import dataclass
from pathlib import Path
import re
import struct
import time
import zlib

from PIL import Image, ImageDraw, ImageFont, ImageOps

from . import wp1

SCREEN_W = 410
SCREEN_H = 502
EDGE_LEFT = 78
EDGE_RIGHT = 332
BODY_TOP = 74
BODY_BOTTOM = 428
THUMB_SZ = 108  # Corner-safe 3x3 grid inside BODY_TOP..BODY_BOTTOM (35..375, 81..421)
FULL_W = 178    # 2x scaled = 356x352 strictly inside rounded bezel corners (BODY_TOP..BODY_BOTTOM)
FULL_H = 176
VAULT_MAX_BYTES = 65_536  # matches Wp1Api::STORE_MAX (/NOR:/WP1Dnn.DAT)

VAULT_MAGIC = b"OFV1"
VAULT_VERSION = 1
CARD_KIND_RLE1 = 2
CARD_KIND_RLE2 = 3
CARD_KIND_PAL4 = 4
CARD_FLAG_AUTOSCROLL = 1 << 0
CARD_FLAG_PINNED_PHOTO = 1 << 1

WIRE_MAGIC = 0x56  # 'V'

OP_PING = 0x01
OP_SET_TIME = 0x02
OP_VAULT_BEGIN = 0x10
OP_VAULT_CHUNK = 0x11
OP_VAULT_COMMIT = 0x12
OP_GALLERY_BEGIN = 0x20
OP_GALLERY_CHUNK = 0x21
OP_GALLERY_COMMIT = 0x22
OP_IMU_STREAM = 0x30

OUT_ACK = 0x01
OUT_READY = 0x02
OUT_REQ_THUMBS = 0x10
OUT_REQ_FULL = 0x11
OUT_REQ_CROP = 0x12
OUT_REQ_PIN = 0x13
OUT_IMU_SAMPLE = 0x20

GALLERY_KIND_THUMB = 1
GALLERY_KIND_FULL = 2


def rgb565(r: int, g: int, b: int) -> int:
    return ((r & 0xF8) << 8) | ((g & 0xFC) << 3) | (b >> 3)


# --- RLE1 & RLE2 (pure-black AMOLED note & formula strip codecs) ---

def encode_rle2(levels: bytes | bytearray) -> bytes:
    """Encode flat 2-bit pixel values (0..3) into RLE2 bytes (max run 64/byte)."""
    if not levels:
        return b""
    out = bytearray()
    prev = levels[0] & 0x03
    run = 1
    for px in levels[1:]:
        v = px & 0x03
        if v == prev and run < 64:
            run += 1
        else:
            out.append((prev << 6) | (run - 1))
            prev = v
            run = 1
    out.append((prev << 6) | (run - 1))
    return bytes(out)


def decode_rle2(data: bytes, total_pixels: int) -> bytes:
    out = bytearray()
    for b in data:
        if len(out) >= total_pixels:
            break
        val = (b >> 6) & 0x03
        run = min((b & 0x3F) + 1, total_pixels - len(out))
        out.extend([val] * run)
    if len(out) < total_pixels:
        out.extend(bytes(total_pixels - len(out)))
    return bytes(out)


def encode_rle1(bits: bytes | bytearray) -> bytes:
    """Encode flat 1-bit pixel values (0/1) into RLE1 bytes (max run 128/byte)."""
    if not bits:
        return b""
    out = bytearray()
    prev = 1 if bits[0] else 0
    run = 1
    for px in bits[1:]:
        v = 1 if px else 0
        if v == prev and run < 128:
            run += 1
        else:
            out.append((0x80 if prev else 0x00) | (run - 1))
            prev = v
            run = 1
    out.append((0x80 if prev else 0x00) | (run - 1))
    return bytes(out)


def decode_rle1(data: bytes, total_pixels: int) -> bytes:
    out = bytearray()
    for b in data:
        if len(out) >= total_pixels:
            break
        val = 1 if (b & 0x80) else 0
        run = min((b & 0x7F) + 1, total_pixels - len(out))
        out.extend([val] * run)
    if len(out) < total_pixels:
        out.extend(bytes(total_pixels - len(out)))
    return bytes(out)


# --- PAL4 (16-color adaptive RGB565 palette + 4-bit PackBits nibble RLE) ---

def encode_pal4_image(im: Image.Image) -> bytes:
    """Quantize an RGB Pillow image to 16 adaptive colors + 4-bit PackBits nibble RLE.
    Matches `wp1_stealth_core::codec::blit_pal4` byte-for-byte.
    """
    rgb = im.convert("RGB")
    q = rgb.quantize(colors=16, method=Image.Quantize.MEDIANCUT, dither=Image.Dither.FLOYDSTEINBERG)
    raw_pal = q.getpalette() or []
    pal_bytes = bytearray(32)
    for i in range(16):
        r = raw_pal[i * 3] if i * 3 + 2 < len(raw_pal) else 0
        g = raw_pal[i * 3 + 1] if i * 3 + 2 < len(raw_pal) else 0
        b = raw_pal[i * 3 + 2] if i * 3 + 2 < len(raw_pal) else 0
        struct.pack_into("<H", pal_bytes, i * 2, rgb565(r, g, b))

    indices = q.tobytes()
    out = bytearray(pal_bytes)
    n = len(indices)
    i = 0
    lit = bytearray()

    def flush_lit():
        nonlocal lit
        pos = 0
        while pos < len(lit):
            chunk = lit[pos:pos + 128]
            out.append(len(chunk) - 1)
            for j in range(0, len(chunk), 2):
                hi = chunk[j] & 0x0F
                lo = (chunk[j + 1] & 0x0F) if (j + 1) < len(chunk) else 0
                out.append((hi << 4) | lo)
            pos += len(chunk)
        lit = bytearray()

    while i < n:
        val = indices[i] & 0x0F
        run = 1
        while i + run < n and (indices[i + run] & 0x0F) == val and run < 129:
            run += 1
        if run >= 4:
            flush_lit()
            out.append(128 + (run - 2))
            out.append(val)
            i += run
        else:
            lit.append(val)
            i += 1
    flush_lit()
    return bytes(out)


def decode_pal4(blob: bytes, width: int, height: int) -> tuple[list[int], bytes]:
    """Decode PAL4 back into `(palette_rgb565[16], pixel_indices[w*h])` for testing."""
    if len(blob) < 32:
        raise ValueError("PAL4 blob shorter than 32-byte palette")
    pal = list(struct.unpack_from("<16H", blob, 0))
    total = width * height
    px = bytearray()
    pos = 32
    while pos < len(blob) and len(px) < total:
        ctrl = blob[pos]
        pos += 1
        if ctrl < 128:
            count = ctrl + 1
            need = (count + 1) // 2
            for k in range(count):
                if len(px) >= total:
                    break
                b = blob[pos + (k // 2)]
                px.append((b >> 4) & 0x0F if (k & 1) == 0 else (b & 0x0F))
            pos += need
        else:
            count = (ctrl - 128) + 2
            val = blob[pos] & 0x0F
            pos += 1
            take = min(count, total - len(px))
            px.extend([val] * take)
    return pal, bytes(px)


# --- Markdown + LaTeX -> 410x502 Glanceable Flashcards & OFV1 Single-Blob Vault ---

_LATEX_MAP = (
    (r"\oint", "∮"), (r"\int", "∫"), (r"\sum", "∑"), (r"\prod", "∏"),
    (r"\infty", "∞"), (r"\partial", "∂"), (r"\nabla", "∇"), (r"\sqrt", "√"),
    (r"\cdot", "·"), (r"\times", "×"), (r"\pm", "±"), (r"\mp", "∓"),
    (r"\approx", "≈"), (r"\neq", "≠"), (r"\le", "≤"), (r"\ge", "≥"),
    (r"\to", "→"), (r"\rightarrow", "→"), (r"\Rightarrow", "⇒"),
    (r"\alpha", "α"), (r"\beta", "β"), (r"\gamma", "γ"), (r"\delta", "δ"),
    (r"\Delta", "Δ"), (r"\varepsilon", "ε"), (r"\epsilon", "ε"), (r"\theta", "θ"),
    (r"\lambda", "λ"), (r"\mu", "μ"), (r"\pi", "π"), (r"\rho", "ρ"),
    (r"\sigma", "σ"), (r"\Sigma", "Σ"), (r"\phi", "φ"), (r"\omega", "ω"),
    (r"\Omega", "Ω"), (r"\ell", "ℓ"), (r"\quad", "  "), (r"\,", " "),
    (r"\left", ""), (r"\right", ""), (r"\cdots", "…"), (r"\dots", "…"),
)

_SUP_MAP = str.maketrans("0123456789+-=()nxi", "⁰¹²³⁴⁵⁶⁷⁸⁹⁺⁻⁼⁽⁾ⁿˣⁱ")
_SUB_MAP = str.maketrans("0123456789+-=()aeoxn", "₀₁₂₃₄₅₆₇₈₉₊₋₌₍₎ₐₑₒₓₙ")


def prettify_latex(text: str) -> str:
    """Convert common LaTeX math into crisp readable Unicode for pure-Pillow rendering."""
    s = re.sub(r"\\text\{([^}]*)\}", r"\1", text)
    s = re.sub(r"\\mathrm\{([^}]*)\}", r"\1", s)
    s = re.sub(r"\\vec\{([^}]*)\}", r"\1⃗", s)
    s = re.sub(r"\\d?frac\{([^{}]+)\}\{([^{}]+)\}", r"(\1)/(\2)", s)
    for k, v in _LATEX_MAP:
        s = s.replace(k, v)
    s = re.sub(r"\^\{([^}]+)\}", lambda m: m.group(1).translate(_SUP_MAP), s)
    s = re.sub(r"\^([0-9nxi])", lambda m: m.group(1).translate(_SUP_MAP), s)
    s = re.sub(r"_\{([^}]+)\}", lambda m: m.group(1).translate(_SUB_MAP), s)
    s = re.sub(r"_([0-9a-z])", lambda m: m.group(1).translate(_SUB_MAP), s)
    s = s.replace("$", "").replace("{", "").replace("}", "")
    return re.sub(r"\s{3,}", "  ", s).strip()


def _load_font(size: int, bold: bool = False) -> ImageFont.FreeTypeFont | ImageFont.ImageFont:
    candidates = [
        f"/usr/share/fonts/liberation/LiberationSans-{'Bold' if bold else 'Regular'}.ttf",
        f"/usr/share/fonts/TTF/DejaVuSans{'-Bold' if bold else ''}.ttf",
        f"/usr/share/fonts/truetype/dejavu/DejaVuSans{'-Bold' if bold else ''}.ttf",
    ]
    for path in candidates:
        if Path(path).is_file():
            return ImageFont.truetype(path, size=size)
    return ImageFont.load_default()


def parse_markdown_decks(md_text: str) -> list[tuple[str, list[str]]]:
    decks: list[tuple[str, list[str]]] = []
    cur_deck = "NOTES"
    cur_lines: list[str] = []

    def flush():
        raw = "\n".join(cur_lines).strip()
        if not raw:
            return
        cards = [c.strip() for c in re.split(r"(?m)^---+$", raw) if c.strip()]
        if cards:
            decks.append((cur_deck, cards))

    for line in md_text.splitlines():
        if line.startswith("# ") and not line.startswith("## "):
            flush()
            cur_deck = line[2:].strip()[:24] or "NOTES"
            cur_lines = []
        else:
            cur_lines.append(line)
    flush()
    return decks


def _wrap_line(draw: ImageDraw.ImageDraw, text: str, font, max_w: int) -> list[str]:
    words = text.split()
    if not words:
        return []
    lines: list[str] = []
    cur = words[0]
    for w in words[1:]:
        trial = cur + " " + w
        if draw.textlength(trial, font=font) <= max_w:
            cur = trial
        else:
            lines.append(cur)
            cur = w
    lines.append(cur)
    return lines


def render_card_image(card_md: str, width: int = SCREEN_W, min_height: int = SCREEN_H) -> Image.Image:
    """Render a 0.5-second glanceable flashcard (20-24px clean typography, pure #000000 bg)."""
    f_head = _load_font(22, bold=True)
    f_math = _load_font(25, bold=False)
    f_body = _load_font(21, bold=False)

    # First pass: layout blocks to determine exact strip height
    probe = ImageDraw.Draw(Image.new("L", (width, 64), 0))
    blocks: list[tuple[str, str, object, int]] = []  # (kind, text, font, y_step)
    for raw_ln in card_md.splitlines():
        ln = raw_ln.strip()
        if not ln:
            continue
        if ln.startswith("## "):
            for w in _wrap_line(probe, prettify_latex(ln[3:].strip()), f_head, width - 44):
                blocks.append(("head", w, f_head, 34))
        elif ln.startswith("$$") and ln.endswith("$$"):
            expr = prettify_latex(ln[2:-2].strip())
            for w in _wrap_line(probe, expr, f_math, width - 36):
                blocks.append(("math", w, f_math, 42))
        else:
            body = prettify_latex(ln.lstrip("-* ").strip())
            for w in _wrap_line(probe, body, f_body, width - 44):
                blocks.append(("body", w, f_body, 32))

    # Top/bottom safe margins match DisplayCaps::WP1 (BODY_TOP=74..BODY_BOTTOM=428, x=40..370)
    total_h = max(min_height, BODY_TOP + 76 + sum(b[3] for b in blocks))
    im = Image.new("L", (width, total_h), 0)
    draw = ImageDraw.Draw(im)

    y = BODY_TOP + 6
    for kind, text, font, step in blocks:
        if kind == "math":
            tw = draw.textlength(text, font=font)
            draw.text((max(40, (width - tw) / 2), y), text, fill=255, font=font)
        elif kind == "head":
            draw.text((40, y), text, fill=190, font=font)
        else:
            draw.text((40, y), text, fill=235, font=font)
        y += step
    return im


def quantize_gray_2bit(im: Image.Image) -> bytes:
    raw = im.convert("L").tobytes()
    lut = bytes(0 if v < 48 else (1 if v < 112 else (2 if v < 184 else 3)) for v in range(256))
    return raw.translate(lut)


def quantize_gray_1bit(im: Image.Image) -> bytes:
    raw = im.convert("L").tobytes()
    lut = bytes(0 if v < 96 else 1 for v in range(256))
    return raw.translate(lut)


@dataclass
class VaultCardSpec:
    deck_title: str
    kind: int
    flags: int
    width: int
    height: int
    blob: bytes


def pack_ofv1(cards: list[VaultCardSpec]) -> bytes:
    """Pack cards into a single atomic `OFV1` blob matching `wp1_stealth_core::vault::VaultView`."""
    deck_order: list[str] = []
    by_deck: dict[str, list[VaultCardSpec]] = {}
    for c in cards:
        if c.deck_title not in by_deck:
            deck_order.append(c.deck_title)
            by_deck[c.deck_title] = []
        by_deck[c.deck_title].append(c)

    meta_end = 16 + len(deck_order) * 32 + len(cards) * 24
    blob_offset = meta_end
    deck_recs: list[bytes] = []
    card_recs: list[bytes] = []
    blobs: list[bytes] = []
    has_pinned = 0
    cid = 0

    for did, title in enumerate(deck_order):
        dcards = by_deck[title]
        first = cid
        tb = title.encode("utf-8")[:24].ljust(24, b"\x00")
        deck_recs.append(struct.pack("<HHHH24s", did, first, len(dcards), 0, tb))
        for c in dcards:
            if c.flags & CARD_FLAG_PINNED_PHOTO:
                has_pinned = 1
            bcrc = zlib.crc32(c.blob) & 0xFFFFFFFF
            card_recs.append(
                struct.pack(
                    "<HHBBHHIIIH",
                    cid, did, c.kind, c.flags, c.width, c.height,
                    blob_offset, len(c.blob), bcrc, 0,
                )
            )
            blobs.append(c.blob)
            blob_offset += len(c.blob)
            cid += 1

    rest = b"".join(deck_recs) + b"".join(card_recs) + b"".join(blobs)
    header = struct.pack(
        "<4sHHHHI",
        VAULT_MAGIC, VAULT_VERSION, len(deck_order), cid, has_pinned, zlib.crc32(rest) & 0xFFFFFFFF,
    )
    return header + rest


def parse_ofv1(raw: bytes) -> dict:
    magic, ver, d_cnt, c_cnt, flags, crc = struct.unpack_from("<4sHHHHI", raw, 0)
    if magic != VAULT_MAGIC or ver != VAULT_VERSION:
        raise ValueError("Invalid OFV1 header")
    if (zlib.crc32(raw[16:]) & 0xFFFFFFFF) != crc:
        raise ValueError("OFV1 CRC32 mismatch")
    decks = []
    pos = 16
    for _ in range(d_cnt):
        did, first, cnt, _, tb = struct.unpack_from("<HHHH24s", raw, pos)
        decks.append({
            "deck_id": did, "first_card": first, "card_count": cnt,
            "title": tb.split(b"\x00", 1)[0].decode("utf-8", errors="replace"),
        })
        pos += 32
    cards = []
    for _ in range(c_cnt):
        cid, did, kind, cflags, w, h, off, blen, bcrc, _ = struct.unpack_from("<HHBBHHIIIH", raw, pos)
        blob = raw[off:off + blen]
        if (zlib.crc32(blob) & 0xFFFFFFFF) != bcrc:
            raise ValueError(f"Card {cid} blob CRC mismatch")
        cards.append({
            "card_id": cid, "deck_id": did, "kind": kind, "flags": cflags,
            "width": w, "height": h, "blob_offset": off, "blob_len": blen, "blob": blob,
        })
        pos += 24
    return {"version": ver, "flags": flags, "decks": decks, "cards": cards}


def compile_markdown_to_ofv1(md_text: str, *, bpp: int = 2, preview_dir: Path | None = None) -> bytes:
    decks = parse_markdown_decks(md_text)
    specs: list[VaultCardSpec] = []
    if preview_dir is not None:
        preview_dir.mkdir(parents=True, exist_ok=True)
    idx = 0
    for deck_title, cards in decks:
        for card_md in cards:
            im = render_card_image(card_md)
            w, h = im.size
            if bpp == 1:
                blob = encode_rle1(quantize_gray_1bit(im))
                kind = CARD_KIND_RLE1
            else:
                blob = encode_rle2(quantize_gray_2bit(im))
                kind = CARD_KIND_RLE2
            flags = CARD_FLAG_AUTOSCROLL if h > SCREEN_H else 0
            specs.append(VaultCardSpec(deck_title, kind, flags, w, h, blob))
            if preview_dir is not None:
                im.save(preview_dir / f"card_{idx:03d}.png")
            idx += 1
    return pack_ofv1(specs)


# --- Live Gallery Image Preparation (3x3 Thumbs, Full View, Server-Side Zoom Crops) ---

class GallerySource:
    EXTS = {".jpg", ".jpeg", ".png", ".webp"}

    def __init__(self, root: Path):
        self.root = root
        self.items: list[Path] = sorted(
            [p for p in root.rglob("*") if p.is_file() and p.suffix.lower() in self.EXTS],
            key=lambda p: p.stat().st_mtime,
            reverse=True,
        )

    def encode_thumb(self, item_id: int) -> tuple[int, int, int, bytes]:
        with Image.open(self.items[item_id]) as im:
            im = ImageOps.fit(ImageOps.exif_transpose(im).convert("RGB"), (THUMB_SZ, THUMB_SZ), Image.Resampling.LANCZOS)
            return THUMB_SZ, THUMB_SZ, 1, encode_pal4_image(im)

    def encode_full(self, item_id: int) -> tuple[int, int, int, bytes]:
        """178x176 (2x scaled = 356x352 strictly inside WP1 rounded bezel corners)."""
        tw, th = FULL_W, FULL_H
        with Image.open(self.items[item_id]) as im:
            im = ImageOps.exif_transpose(im).convert("RGB")
            im.thumbnail((tw, th), Image.Resampling.LANCZOS)
            canvas = Image.new("RGB", (tw, th), (0, 0, 0))
            canvas.paste(im, ((tw - im.width) // 2, (th - im.height) // 2))
            return tw, th, 2, encode_pal4_image(canvas)

    def encode_crop(self, item_id: int, cx_q16: int, cy_q16: int, zoom_q8: int) -> tuple[int, int, int, bytes]:
        """Server-side normalized crop-box zoom rendered at 178x176 (2x) inside WP1 safe band."""
        zoom = max(1.0, zoom_q8 / 256.0)
        cx, cy = cx_q16 / 65535.0, cy_q16 / 65535.0
        tw, th = FULL_W, FULL_H
        with Image.open(self.items[item_id]) as im:
            im = ImageOps.exif_transpose(im).convert("RGB")
            w, h = im.size
            cw = max(64, int(w / zoom))
            ch = max(64, int(cw * (th / tw)))
            if ch > h:
                ch = h
                cw = int(ch * (tw / th))
            left = max(0, min(w - cw, int(cx * w - cw / 2)))
            top = max(0, min(h - ch, int(cy * h - ch / 2)))
            tile = im.crop((left, top, left + cw, top + ch)).resize((tw, th), Image.Resampling.LANCZOS)
            return tw, th, 2, encode_pal4_image(tile)


# --- 0x90A5 Wire Packet Helpers ---

def host_packet(seq: int, op: int, payload: bytes = b"") -> bytes:
    pkt = struct.pack("<BHB", WIRE_MAGIC, seq & 0xFFFF, op) + payload
    if len(pkt) > wp1.MAX_CHUNK:
        raise ValueError(f"packet {len(pkt)} B exceeds 0x90A5 limit {wp1.MAX_CHUNK}")
    return pkt


def build_vault_packets(ofv1_bytes: bytes, start_seq: int = 1) -> list[bytes]:
    if len(ofv1_bytes) > VAULT_MAX_BYTES:
        raise ValueError(f"OFV1 vault ({len(ofv1_bytes)} B) exceeds {VAULT_MAX_BYTES} B STORE_MAX")
    seq = start_seq
    crc = zlib.crc32(ofv1_bytes) & 0xFFFFFFFF
    pkts = [host_packet(seq, OP_VAULT_BEGIN, struct.pack("<II", len(ofv1_bytes), crc))]
    seq += 1
    chunk_cap = wp1.MAX_CHUNK - 8  # 4B wire hdr + 4B offset
    for off in range(0, len(ofv1_bytes), chunk_cap):
        pkts.append(host_packet(seq, OP_VAULT_CHUNK, struct.pack("<I", off) + ofv1_bytes[off:off + chunk_cap]))
        seq += 1
    pkts.append(host_packet(seq, OP_VAULT_COMMIT))
    return pkts


def build_gallery_packets(
    kind: int, slot: int, item_id: int, w: int, h: int, scale: int, blob: bytes, start_seq: int = 1
) -> list[bytes]:
    seq = start_seq
    begin_pl = struct.pack("<BBIHHBI", kind, slot, item_id, w, h, scale, len(blob))
    pkts = [host_packet(seq, OP_GALLERY_BEGIN, begin_pl)]
    seq += 1
    chunk_cap = wp1.MAX_CHUNK - 8
    for off in range(0, len(blob), chunk_cap):
        pkts.append(host_packet(seq, OP_GALLERY_CHUNK, struct.pack("<I", off) + blob[off:off + chunk_cap]))
        seq += 1
    pkts.append(host_packet(seq, OP_GALLERY_COMMIT))
    return pkts


def decode_watch_event(raw: bytes) -> dict:
    if len(raw) < 4 or raw[0] != WIRE_MAGIC:
        raise ValueError(f"not a stealth watch packet: {raw!r}")
    kind, seq = struct.unpack_from("<BH", raw, 1)
    body = raw[4:]
    if kind == OUT_ACK and len(body) >= 3:
        hseq, st = struct.unpack_from("<HB", body, 0)
        return {"type": "ack", "seq": seq, "host_seq": hseq, "status": st}
    if kind == OUT_READY and len(body) >= 6:
        cards, vlen = struct.unpack_from("<HI", body, 0)
        return {"type": "ready", "seq": seq, "cards": cards, "vault_bytes": vlen}
    if kind == OUT_REQ_THUMBS and len(body) >= 3:
        page, cnt = struct.unpack_from("<HB", body, 0)
        return {"type": "req_thumbs", "seq": seq, "page": page, "count": cnt}
    if kind == OUT_REQ_FULL and len(body) >= 4:
        (item_id,) = struct.unpack_from("<I", body, 0)
        return {"type": "req_full", "seq": seq, "item_id": item_id}
    if kind == OUT_REQ_CROP and len(body) >= 10:
        item_id, cx, cy, zoom = struct.unpack_from("<IHHH", body, 0)
        return {"type": "req_crop", "seq": seq, "item_id": item_id, "cx_q16": cx, "cy_q16": cy, "zoom_q8": zoom}
    if kind == OUT_REQ_PIN and len(body) >= 4:
        (item_id,) = struct.unpack_from("<I", body, 0)
        return {"type": "req_pin", "seq": seq, "item_id": item_id}
    if kind == OUT_IMU_SAMPLE and len(body) >= 8:
        x, y, z, se = struct.unpack_from("<hhhH", body, 0)
        return {"type": "imu", "seq": seq, "x_g": x / 1024.0, "y_g": y / 1024.0, "z_g": z / 1024.0, "stat_e": se}
    raise ValueError(f"unknown stealth watch packet kind={kind:#x} len={len(body)}")


class StealthSession:
    """Async BLE session driving `fw/wp1-stealth-vault` over `wp1.Wp1BleClient` (0x90A5)."""

    def __init__(self, client: wp1.Wp1BleClient):
        self.client = client
        self._seq = 1
        self._acks: asyncio.Queue[dict] = asyncio.Queue()
        self.requests: asyncio.Queue[dict] = asyncio.Queue()
        self._last_rx_seq: int | None = None

    async def pump(self) -> None:
        while True:
            raw = await self.client.events.get()
            try:
                ev = decode_watch_event(raw)
            except ValueError:
                continue
            if ev["seq"] == self._last_rx_seq:
                continue
            self._last_rx_seq = ev["seq"]
            if ev["type"] == "ack":
                self._acks.put_nowait(ev)
            else:
                self.requests.put_nowait(ev)

    async def send_ack(self, pkt: bytes, timeout: float = 4.0) -> dict:
        expected_seq = struct.unpack_from("<H", pkt, 1)[0]
        await self.client.send_raw(pkt)
        async with asyncio.timeout(timeout):
            while True:
                ack = await self._acks.get()
                if ack["host_seq"] == expected_seq:
                    if ack["status"] != 0:
                        raise RuntimeError(f"watch rejected seq={expected_seq} status={ack['status']}")
                    return ack

    async def sync_time(self) -> None:
        lt = time.localtime()
        pkt = host_packet(self._seq, OP_SET_TIME, bytes([lt.tm_hour, lt.tm_min, lt.tm_sec]))
        self._seq += 1
        await self.send_ack(pkt)

    async def sync_vault(self, ofv1_bytes: bytes) -> None:
        pkts = build_vault_packets(ofv1_bytes, start_seq=self._seq)
        self._seq += len(pkts)
        for p in pkts:
            await self.send_ack(p)

    async def send_gallery_image(
        self, kind: int, slot: int, item_id: int, w: int, h: int, scale: int, blob: bytes
    ) -> None:
        pkts = build_gallery_packets(kind, slot, item_id, w, h, scale, blob, start_seq=self._seq)
        self._seq += len(pkts)
        for p in pkts:
            await self.send_ack(p)
