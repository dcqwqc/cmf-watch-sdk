"""Host simulator for `fw/openform-cards`: builds the watch library for this machine and drives it.

Nothing here talks to a watch. The packet contract is documented in `docs/openform-cards.md`.

    python -m wp2apps.wp1_cards --simulate scenarios.json --out DIR
"""

from __future__ import annotations

import argparse
import ctypes
from collections.abc import Callable
from functools import lru_cache
import json
from pathlib import Path
import struct
import subprocess

from PIL import Image, ImageDraw

ROOT = Path(__file__).resolve().parents[2]
CRATE = ROOT / "fw/openform-cards"
BUILD = ROOT / "target/openform-cards-host"
WIDTH, HEIGHT = 410, 502
CORNER = 100
MAX_PACKET = 240
UP, DOWN, MOVE = 0, 1, 2


@lru_cache(maxsize=1)
def library() -> ctypes.CDLL:
    BUILD.mkdir(parents=True, exist_ok=True)
    rustc = ["rustc", "--edition", "2024", "-C", "opt-level=2", "-C", "debug-assertions=on",
             "-C", "overflow-checks=on", "--out-dir", str(BUILD)]
    subprocess.run([*rustc, "--crate-type", "rlib", "--crate-name", "openform_cards",
                    str(CRATE / "src/lib.rs")], check=True)
    subprocess.run([*rustc, "--crate-type", "cdylib", "--crate-name", "ofc_host", "--extern",
                    f"openform_cards={BUILD / 'libopenform_cards.rlib'}", str(CRATE / "host.rs")], check=True)
    lib = ctypes.CDLL(str(BUILD / "libofc_host.so"))
    u8, u16, u32, i32, size, ptr = (ctypes.c_uint8, ctypes.c_uint16, ctypes.c_uint32, ctypes.c_int32,
                                    ctypes.c_size_t, ctypes.c_void_p)
    text = ctypes.c_char_p
    for name, result, arguments in (
        ("ofc_new", ptr, [u8]), ("ofc_free", None, [ptr]), ("ofc_receive", u8, [ptr, text, size]),
        ("ofc_tick", u8, [ptr, u32]), ("ofc_link", None, [ptr, u8]),
        ("ofc_touch", None, [ptr, u8, i32, i32, text]), ("ofc_render", None, [ptr, ptr]),
        ("ofc_reason", size, [u8, text, size]), ("ofc_describe", size, [text, size, text, size]),
        ("ofc_compose", size, [u8, u8, u16, u16, text, size, text]), ("ofc_ack", None, [ptr, text, size, text]),
    ):
        function = getattr(lib, name)
        function.restype, function.argtypes = result, arguments
    return lib


def compose(kind: str, *fields: object, skin: int = 0, surface_id: int = 1, revision: int = 1,
            ttl: int = 600) -> bytes:
    """A card as a full packet, laid out by the reference compiler in `compose.rs`."""
    spec = "\x1f".join([kind, *map(str, fields)]).encode()
    out = ctypes.create_string_buffer(MAX_PACKET)
    n = library().ofc_compose(skin, surface_id, revision, ttl, spec, len(spec), out)
    if not n:
        raise ValueError(f"unknown card {kind!r}")
    return out.raw[:n]


def describe(packet: bytes) -> dict:
    out = ctypes.create_string_buffer(8192)
    n = library().ofc_describe(packet, len(packet), out, len(out))
    return json.loads(out.raw[:n])


def reason(code: int) -> str:
    out = ctypes.create_string_buffer(32)
    n = library().ofc_reason(code, out, len(out))
    return out.raw[:n].decode()


class Watch:
    """The watch's deck: the same `Deck` the app runs, on this machine."""

    def __init__(self, skin: int = 0, *, link: bool = True):
        self.lib = library()
        self.deck = self.lib.ofc_new(skin)
        self.link(link)

    def __del__(self):
        if getattr(self, "deck", None):
            self.lib.ofc_free(self.deck)

    def receive(self, packet: bytes) -> str:
        return reason(self.lib.ofc_receive(self.deck, packet, len(packet)))

    def ack(self, packet: bytes) -> bytes:
        """`receive`, answered with the frame the watch would send back (sequence byte 0)."""
        out = ctypes.create_string_buffer(6)
        self.lib.ofc_ack(self.deck, packet, len(packet), out)
        return out.raw

    def tick(self, ms: int) -> bool:
        return bool(self.lib.ofc_tick(self.deck, ms))

    def link(self, up: bool) -> None:
        self.lib.ofc_link(self.deck, up)

    def touch(self, state: int, x: int, y: int) -> dict:
        out = ctypes.create_string_buffer(11)
        self.lib.ofc_touch(self.deck, state, x, y, out)
        v = out.raw
        event = None
        if v[2]:
            _, _, surface, action, gesture, value, revision = struct.unpack("<BBBBBbH", v[3:11])
            event = {"surface_id": surface, "action_id": action, "gesture": gesture, "value": value,
                     "revision": revision, "frame": v[3:11].hex()}
        return {"redraw": bool(v[0]), "buzz": v[1], "event": event}

    def gesture(self, start: tuple[int, int], end: tuple[int, int] | None = None) -> dict:
        end = end or start
        down = self.touch(DOWN, *start)
        self.touch(MOVE, *end)
        return {**self.touch(UP, *end), "buzz": down["buzz"]}

    def pixels(self) -> bytes:
        buffer = (ctypes.c_uint16 * (WIDTH * HEIGHT))()
        self.lib.ofc_render(self.deck, buffer)
        return bytes(buffer)

    def picture(self) -> Image.Image:
        """The panel as the eye sees it: round corners transparent."""
        image = Image.frombuffer("RGB", (WIDTH, HEIGHT), self.pixels(), "raw", "BGR;16", 0, 1).convert("RGBA")
        mask = Image.new("L", (WIDTH * 4, HEIGHT * 4))
        ImageDraw.Draw(mask).rounded_rectangle((0, 0, WIDTH * 4 - 1, HEIGHT * 4 - 1), CORNER * 4, 255)
        image.putalpha(mask.resize((WIDTH, HEIGHT), Image.LANCZOS))
        return image


def play(scenario: dict, log: Callable[[str], None] = lambda _: None) -> Watch:
    watch = Watch(scenario.get("skin", 0))
    for step, *args in scenario["steps"]:
        if step == "packet":
            log(f"  packet: {watch.receive(bytes.fromhex(args[0]))}")
        elif step == "tick":
            watch.tick(args[0])
        elif step == "link":
            watch.link(args[0])
        elif step in ("tap", "hold", "swipe"):
            start = (args[0], args[1])
            if step == "hold":
                watch.touch(DOWN, *start)
            else:
                log(f"  {step}: {watch.gesture(start, tuple(args[2:4]) if step == 'swipe' else None)}")
        else:
            raise ValueError(f"unknown step {step!r}")
    return watch


def main(argv: list[str] | None = None) -> None:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--simulate", type=Path, required=True,
                    help='JSON: [{"name": "x", "skin": 0, "steps": [["packet", HEX], ["link", false], ...]}]')
    ap.add_argument("--out", type=Path, required=True, help="directory for the PNG files")
    args = ap.parse_args(argv)
    args.out.mkdir(parents=True, exist_ok=True)
    for scenario in json.loads(args.simulate.read_text()):
        name = Path(scenario["name"]).name
        print(name)
        play(scenario, print).picture().save(args.out / f"{name}.png")


if __name__ == "__main__":
    main()
