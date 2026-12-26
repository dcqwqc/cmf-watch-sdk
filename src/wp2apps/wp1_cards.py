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
TARGET = "x86_64-unknown-linux-gnu"
WIDTH, HEIGHT = 410, 502
CORNER = 100
KEY_SHORT_UP = 0x04000001
GESTURE_BITS = {"tap": 1, "drag": 2, "long_press": 4, "key": 8, "crown": 16}
MAX_PACKET = 219
UP, DOWN, MOVE = 0, 1, 2


@lru_cache(maxsize=1)
def library() -> ctypes.CDLL:
    BUILD.mkdir(parents=True, exist_ok=True)
    subprocess.run(["cargo", "build", "--quiet", "--locked", "--offline", "-j3", "--profile", "host", "--target", TARGET,
                    "--target-dir", str(BUILD), "-p", "openform-cards-host"], cwd=ROOT / "fw", check=True)
    lib = ctypes.CDLL(str(BUILD / TARGET / "host/libofc_host.so"))
    u8, u16, u32, i32, size, ptr = (ctypes.c_uint8, ctypes.c_uint16, ctypes.c_uint32, ctypes.c_int32,
                                    ctypes.c_size_t, ctypes.c_void_p)
    text = ctypes.c_char_p
    for name, result, arguments in (
        ("ofc_new", ptr, [ptr]), ("ofc_free", None, [ptr]), ("ofc_receive", u8, [ptr, text, size]),
        ("ofc_tick", u8, [ptr, u32]), ("ofc_link", None, [ptr, u8]),
        ("ofc_touch", None, [ptr, u8, i32, i32, text]), ("ofc_render", None, [ptr, ptr]),
        ("ofc_reason", size, [u8, text, size]), ("ofc_describe", size, [text, size, text, size]),
        ("ofc_compose", size, [u8, u16, u16, text, size, text]), ("ofc_ack", None, [ptr, text, size, text]),
        ("ofc_event", size, [ptr, text, size, u16, text]),
        ("ofp_new", ptr, [text, size]), ("ofp_free", None, [ptr]), ("ofp_set", None, [ptr, u8, u8]),
        ("ofp_message", u8, [ptr, text, size]), ("ofp_touch", u8, [ptr, u8, i32, i32]), ("ofp_key", u8, [ptr, u32]),
        ("ofp_tick", u8, [ptr, u32]), ("ofp_alive", u8, [ptr]), ("ofp_sent", size, [ptr, text]),
        ("ofp_state", size, [ptr, text]), ("ofp_code", size, [ptr, text]), ("ofp_saves", u32, [ptr]), ("ofp_buzz", u8, [ptr]),
        ("ofp_render", None, [ptr, ptr]),
    ):
        function = getattr(lib, name)
        function.restype, function.argtypes = result, arguments
    return lib


def compose(kind: str, *fields: object, surface_id: int = 1, revision: int = 1,
            ttl: int = 600) -> bytes:
    """A made-up card as a full packet, for setup and tests. Real surfaces come from OpenForm."""
    spec = "\x1f".join([kind, *map(str, fields)]).encode()
    out = ctypes.create_string_buffer(MAX_PACKET)
    n = library().ofc_compose(surface_id, revision, ttl, spec, len(spec), out)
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


def profile_words(profile: dict) -> list[int]:
    """A `ClientProfile` as the numbers `ofc_new` takes. What is missing stays 0: absent."""
    c, safe = profile.get("capabilities", {}), profile.get("safe_area", {})
    view, shape = c.get("viewport", {}), c.get("shape", {})
    return [view.get("width", 0), view.get("height", 0), view.get("density_ppi", 0),
            {"rect": 1, "round": 2}.get(shape.get("kind"), 0), shape.get("corner_radius", 0),
            c.get("color_depth", {}).get("bits", 0), sum(GESTURE_BITS[g] for g in c.get("input", ())),
            c.get("max_payload_bytes", 0), int(c.get("haptics", False)),
            safe.get("margin", 0), safe.get("top", 0), safe.get("bottom", 0)]


def panel(pixels: bytes) -> Image.Image:
    """The panel as the eye sees it: round corners transparent."""
    image = Image.frombuffer("RGB", (WIDTH, HEIGHT), pixels, "raw", "BGR;16", 0, 1).convert("RGBA")
    mask = Image.new("L", (WIDTH * 4, HEIGHT * 4))
    ImageDraw.Draw(mask).rounded_rectangle((0, 0, WIDTH * 4 - 1, HEIGHT * 4 - 1), CORNER * 4, 255)
    image.putalpha(mask.resize((WIDTH, HEIGHT), Image.LANCZOS))
    return image


class Port:
    """The whole app on this machine: what the BLE mailbox, the panel, the button and the flash file see."""

    def __init__(self, state: bytes = b""):
        self.lib = library()
        self.sim = self.lib.ofp_new(state, len(state))

    def __del__(self):
        if getattr(self, "sim", None):
            self.lib.ofp_free(self.sim)

    def conditions(self, *, link: bool = True, flash: bool = True) -> None:
        self.lib.ofp_set(self.sim, link, flash)

    def message(self, data: bytes) -> list[bytes]:
        self.lib.ofp_message(self.sim, data, len(data))
        return self.sent()

    def sent(self) -> list[bytes]:
        out = []
        buffer = ctypes.create_string_buffer(60)
        while n := self.lib.ofp_sent(self.sim, buffer):
            out.append(buffer.raw[:n])
        return out

    def touch(self, state: int, x: int, y: int) -> None:
        self.lib.ofp_touch(self.sim, state, x, y)

    def tap(self, x: int, y: int) -> list[bytes]:
        self.touch(DOWN, x, y)
        self.touch(UP, x, y)
        return self.sent()

    def key(self, code: int = KEY_SHORT_UP) -> bool:
        """True: the app kept the press. False: the loader leaves the app."""
        return bool(self.lib.ofp_key(self.sim, code))

    def tick(self, ms: int) -> list[bytes]:
        self.lib.ofp_tick(self.sim, ms)
        return self.sent()

    def alive(self) -> list[bytes]:
        self.lib.ofp_alive(self.sim)
        return self.sent()

    def state(self) -> bytes:
        buffer = ctypes.create_string_buffer(256)
        n = self.lib.ofp_state(self.sim, buffer)
        return buffer.raw[:n]

    def code(self) -> str | None:
        """What the code screen says now."""
        buffer = ctypes.create_string_buffer(64)
        n = self.lib.ofp_code(self.sim, buffer)
        return buffer.raw[:n].decode() or None

    def saves(self) -> int:
        return self.lib.ofp_saves(self.sim)

    def buzz(self) -> int:
        return self.lib.ofp_buzz(self.sim)

    def pixels(self) -> bytes:
        buffer = (ctypes.c_uint16 * (WIDTH * HEIGHT))()
        self.lib.ofp_render(self.sim, buffer)
        return bytes(buffer)

    def picture(self) -> Image.Image:
        return panel(self.pixels())


class Watch:
    """The watch's deck: the same `Deck` the app runs, on this machine."""

    def __init__(self, profile: dict | None = None, *, link: bool = True):
        self.lib = library()
        self.deck = self.lib.ofc_new((ctypes.c_uint16 * 12)(*profile_words(profile)) if profile is not None else None)
        self.link(link)

    def __del__(self):
        if getattr(self, "deck", None):
            self.lib.ofc_free(self.deck)

    def receive(self, packet: bytes) -> str:
        return reason(self.lib.ofc_receive(self.deck, packet, len(packet)))

    def event(self, frame: bytes, revision: int) -> str:
        out = ctypes.create_string_buffer(16)
        n = self.lib.ofc_event(self.deck, frame, len(frame), revision, out)
        return out.raw[:n].decode()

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
        return panel(self.pixels())


def play(scenario: dict, log: Callable[[str], None] = lambda _: None) -> Watch:
    watch = Watch()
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
                    help='JSON: [{"name": "x", "steps": [["packet", HEX], ["link", false], ...]}]')
    ap.add_argument("--out", type=Path, required=True, help="directory for the PNG files")
    args = ap.parse_args(argv)
    args.out.mkdir(parents=True, exist_ok=True)
    for scenario in json.loads(args.simulate.read_text()):
        name = Path(scenario["name"]).name
        print(name)
        play(scenario, print).picture().save(args.out / f"{name}.png")


if __name__ == "__main__":
    main()
