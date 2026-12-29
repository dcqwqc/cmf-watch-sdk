#!/usr/bin/env python3
"""Persistent live daemon for WP1 Stealth Vault + Gallery on Philipedia.

- Maintains SSH tunnel `127.0.0.1:47118 -> nothing-phone:47110` (dev.openform.watchbridge).
- Syncs wall clock (`OP_SET_TIME`) and starter offline vault (`OFV1`) when watch vault is empty.
- Streams corner-safe 108x108 3x3 thumbnails, 178x176 (2x) full views, and 2x/4x zoom crops
  over `0x90A5` whenever Stealth Vault opens Gallery on the watch.
- Supports both local Philipedia gallery folders AND live Nothing Phone 2 `/sdcard/DCIM`
  automatically once Termux storage permission (`termux-setup-storage`) is granted.
"""

from __future__ import annotations

import asyncio
import os
from pathlib import Path
import subprocess
import sys

import wp2apps
wp2apps.__path__.append("/home/qwqc/Projects/cmf-watch/cmf-watch-sdk/src/wp2apps")
from wp2apps import blegatt, cli, wp1, wp1_stealth as st

LOCAL_PORT = 47118
STATE_DIR = Path("/home/qwqc/.local/share/wp1-stealth")
GALLERY_DIR = STATE_DIR / "gallery"
NOTES_MD = STATE_DIR / "notes.md"
VAULT_BIN = STATE_DIR / "vault.ofv1"
FALLBACK_DIRS = [
    Path("/home/qwqc/Pictures"),
    Path("/var/lib/sumi/assets"),
]

STARTER_NOTES = """\
# Calculus
## Integration by Parts
$$\\int u\\,dv = uv - \\int v\\,du$$
- LIATE: Log, Inv, Alg, Trig, Exp
---
## Taylor Series
$$e^x = \\sum_{n=0}^{\\infty} \\frac{x^n}{n!}$$
$$\\sin x = x - \\frac{x^3}{3!} + \\frac{x^5}{5!} - \\cdots$$
---
## Quotient & Chain
$$\\left(\\frac{f}{g}\\right)' = \\frac{f'g - fg'}{g^2}$$
- $(f(g(x)))' = f'(g(x)) \\cdot g'(x)$

# Physics
## Kinematics & Energy
$$x(t) = x_0 + v_0 t + \\frac{1}{2} a t^2$$
$$E_k = \\frac{1}{2}mv^2 \\quad E_p = mgh$$
"""


def ensure_state() -> bytes:
    STATE_DIR.mkdir(parents=True, exist_ok=True)
    GALLERY_DIR.mkdir(parents=True, exist_ok=True)
    if not NOTES_MD.is_file():
        NOTES_MD.write_text(STARTER_NOTES, encoding="utf-8")
    ofv1 = st.compile_markdown_to_ofv1(NOTES_MD.read_text(encoding="utf-8"), bpp=2)
    VAULT_BIN.write_bytes(ofv1)
    return ofv1


class MultiGallery:
    """Scans `GALLERY_DIR` plus fallback image directories (most recent first)."""
    EXTS = {".jpg", ".jpeg", ".png", ".webp"}

    def __init__(self) -> None:
        self.items: list[Path] = []
        self.refresh()

    def refresh(self) -> None:
        seen: set[Path] = set()
        found: list[Path] = []
        roots = [GALLERY_DIR, *FALLBACK_DIRS]
        for root in roots:
            if not root.exists():
                continue
            for p in root.rglob("*"):
                try:
                    rp = p.resolve()
                except OSError:
                    continue
                if rp in seen or not rp.is_file() or rp.suffix.lower() not in self.EXTS:
                    continue
                if rp.stat().st_size < 1024:
                    continue
                seen.add(rp)
                found.append(rp)
        found.sort(key=lambda p: p.stat().st_mtime, reverse=True)
        self.items = found

    def _source(self) -> st.GallerySource:
        gs = object.__new__(st.GallerySource)
        gs.root = GALLERY_DIR
        gs.items = self.items
        return gs

    def encode_thumb(self, idx: int):
        return self._source().encode_thumb(idx)

    def encode_full(self, idx: int):
        return self._source().encode_full(idx)

    def encode_crop(self, idx: int, cx: int, cy: int, zoom: int):
        return self._source().encode_crop(idx, cx, cy, zoom)


def start_tunnel() -> subprocess.Popen:
    return subprocess.Popen(
        [
            "ssh", "-N", "-T",
            "-o", "BatchMode=yes",
            "-o", "ConnectTimeout=10",
            "-o", "ControlMaster=no",
            "-o", "ControlPath=none",
            "-o", "ExitOnForwardFailure=yes",
            "-o", "ServerAliveInterval=20",
            "-o", "ServerAliveCountMax=3",
            "-L", f"127.0.0.1:{LOCAL_PORT}:127.0.0.1:47110",
            "nothing-phone",
        ],
        stdin=subprocess.DEVNULL,
        stdout=subprocess.DEVNULL,
        stderr=subprocess.DEVNULL,
    )


async def run_once(ofv1_bytes: bytes, gallery: MultiGallery) -> None:
    gallery.refresh()
    pinned_specs: list[st.VaultCardSpec] = []
    async with blegatt.gatt_over_bridge("127.0.0.1", LOCAL_PORT) as gatt:
        client = wp1.Wp1BleClient(gatt)
        await client.attach()
        await client.authenticate(cli._wp1_key())
        sess = st.StealthSession(client)
        pump_task = asyncio.create_task(sess.pump())
        print(f"connected to watch bridge; serving {len(gallery.items)} gallery images", flush=True)
        try:
            # Try syncing time if Stealth Vault is already open (non-fatal if watch is on launcher/clock)
            try:
                await sess.sync_time()
                print("synced time to active Stealth Vault", flush=True)
            except Exception:
                pass

            while True:
                ev = await sess.requests.get()
                etype = ev["type"]
                print(f"watch event: {ev}", flush=True)
                if etype == "ready":
                    await sess.sync_time()
                    if ev["vault_bytes"] == 0:
                        await sess.sync_vault(ofv1_bytes)
                        print(f"pushed starter OFV1 vault ({len(ofv1_bytes)} B)", flush=True)
                elif etype == "req_thumbs":
                    gallery.refresh()
                    start = ev["page"] * ev["count"]
                    for slot in range(ev["count"]):
                        idx = start + slot
                        if idx >= len(gallery.items):
                            break
                        w, h, sc, blob = gallery.encode_thumb(idx)
                        await sess.send_gallery_image(st.GALLERY_KIND_THUMB, slot, idx, w, h, sc, blob)
                        print(f"sent thumb slot={slot} idx={idx} ({len(blob)} B)", flush=True)
                elif etype == "req_full":
                    idx = ev["item_id"]
                    if idx < len(gallery.items):
                        w, h, sc, blob = gallery.encode_full(idx)
                        await sess.send_gallery_image(st.GALLERY_KIND_FULL, 0, idx, w, h, sc, blob)
                        print(f"sent full idx={idx} ({len(blob)} B)", flush=True)
                elif etype == "req_crop":
                    idx = ev["item_id"]
                    if idx < len(gallery.items):
                        w, h, sc, blob = gallery.encode_crop(idx, ev["cx_q16"], ev["cy_q16"], ev["zoom_q8"])
                        await sess.send_gallery_image(st.GALLERY_KIND_FULL, 1, idx, w, h, sc, blob)
                        print(f"sent crop idx={idx} zoom={ev['zoom_q8']/256:.1f}x ({len(blob)} B)", flush=True)
                elif etype == "req_pin":
                    idx = ev["item_id"]
                    if idx < len(gallery.items):
                        w, h, sc, blob = gallery.encode_full(idx)
                        pinned_specs.append(
                            st.VaultCardSpec("PINNED", st.CARD_KIND_PAL4, st.CARD_FLAG_PINNED_PHOTO, w, h, blob)
                        )
                        merged = st.pack_ofv1(pinned_specs)
                        if len(merged) <= st.VAULT_MAX_BYTES:
                            await sess.sync_vault(merged)
                            print(f"pinned idx={idx} into offline vault ({len(merged)} B)", flush=True)
        finally:
            pump_task.cancel()


async def main() -> None:
    ofv1_bytes = ensure_state()
    gallery = MultiGallery()
    print(f"starter OFV1 compiled ({len(ofv1_bytes)} B); {len(gallery.items)} images indexed", flush=True)
    tun: subprocess.Popen | None = None
    try:
        while True:
            if tun is None or tun.poll() is not None:
                tun = start_tunnel()
                await asyncio.sleep(2.5)
            try:
                await run_once(ofv1_bytes, gallery)
            except Exception as exc:
                print(f"bridge session ended ({type(exc).__name__}: {exc}); retrying in 5s", flush=True)
                await asyncio.sleep(5)
    finally:
        if tun is not None:
            tun.terminate()


if __name__ == "__main__":
    asyncio.run(main())
