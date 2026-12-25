"""Host side of `fw/openform-canvas`: packet codec and a live session over the WP1 mailbox (0x90A5).

The wire format is documented at the top of `fw/openform-canvas/src/main.rs`.
"""

from __future__ import annotations

import asyncio
from dataclasses import dataclass
import secrets
import struct
import sys

from . import wp1

MAGIC = 0x01
WIDTH, HEIGHT = 410, 502
TOUCH_STATES = ("up", "down", "move")
EVENTS = {1: "ready", 2: "cleared", 3: "exit", 4: "undone"}
INK = 0x5F17

OUTBOX = b"\x07"
HELLO = b"\x08"


@dataclass(frozen=True)
class Point:
    x: int
    y: int
    state: str


@dataclass(frozen=True)
class Touch:
    seq: int
    points: tuple[Point, ...]


@dataclass(frozen=True)
class Ack:
    seq: int
    host_seq: int
    done: int
    ok: bool


@dataclass(frozen=True)
class Event:
    seq: int
    name: str
    size: tuple[int, int] | None = None


@dataclass(frozen=True)
class Pen:
    """How the strokes after it look; colour 0 erases."""
    seq: int
    color: int
    r: int


def rgb(value: str) -> int:
    """`#rrggbb` as RGB565."""
    v = int(value.removeprefix("#"), 16)
    return (v >> 8 & 0xF800) | (v >> 5 & 0x07E0) | (v >> 3 & 0x001F)


def clear(color: int = 0) -> bytes:
    return struct.pack("<BH", 1, color)


def line(x0: int, y0: int, x1: int, y1: int, color: int = INK, r: int = 4) -> bytes:
    return struct.pack("<BHHHHHB", 2, x0, y0, x1, y1, color, r)


def rect(x: int, y: int, w: int, h: int, color: int = INK) -> bytes:
    return struct.pack("<BHHHHH", 3, x, y, w, h, color)


def dot(x: int, y: int, r: int = 8, color: int = INK) -> bytes:
    return struct.pack("<BHHBH", 4, x, y, r, color)


def text(value: str) -> bytes:
    raw = value.encode()[:63]
    return bytes([5, len(raw)]) + raw


def buzz(strength: int = 200) -> bytes:
    return bytes([6, strength])


def packet(seq: int, *ops: bytes) -> bytes:
    raw = struct.pack("<BH", MAGIC, seq) + b"".join(ops)
    if len(raw) > wp1.MAX_CHUNK:
        raise ValueError(f"canvas packet is {len(raw)} bytes, the mailbox takes {wp1.MAX_CHUNK}")
    return raw


def decode(raw: bytes) -> Touch | Ack | Event | Pen:
    if len(raw) < 4 or raw[0] != MAGIC:
        raise ValueError(f"not a canvas packet: {raw!r}")
    kind, seq = struct.unpack_from("<BH", raw, 1)
    body = raw[4:]
    if kind == 1 and body and len(body) % 4 == 0:
        return Touch(seq, tuple(
            Point(v & 0xFFF, v >> 12 & 0xFFF, TOUCH_STATES[v >> 24]) for (v,) in struct.iter_unpack("<I", body)))
    if kind == 2 and len(body) == 4:
        host_seq, done, ok = struct.unpack("<HBB", body)
        return Ack(seq, host_seq, done, bool(ok))
    if kind == 3 and body and body[0] in EVENTS:
        return Event(seq, EVENTS[body[0]], struct.unpack_from("<HH", body, 1) if len(body) == 5 else None)
    if kind == 4 and len(body) == 3:
        return Pen(seq, *struct.unpack("<HB", body))
    raise ValueError(f"unknown canvas packet: {raw!r}")


class Canvas:
    """A live canvas: `draw` returns once the watch has drawn; touches and events arrive on `inbox`."""

    def __init__(self, client: wp1.Wp1BleClient, seq: int = 0):
        self.client = client
        self.inbox: asyncio.Queue[Touch | Event | Pen] = asyncio.Queue()
        self.seq = seq & 0xFFFF
        self.last = None
        self.lost = 0
        self.acks: asyncio.Queue[Ack] = asyncio.Queue()
        self.lock = asyncio.Lock()

    async def pump(self) -> None:
        while True:
            raw = await self.client.events.get()
            try:
                msg = decode(raw)
            except ValueError as error:
                print(error, file=sys.stderr)
                continue
            # BlueZ can deliver a notification twice: the packet's own number tells the copies apart.
            if msg.seq == self.last:
                continue
            if self.last is not None and not (isinstance(msg, Event) and msg.name == "ready"):
                self.lost += (msg.seq - self.last - 1) & 0xFFFF
            self.last = msg.seq
            (self.acks if isinstance(msg, Ack) else self.inbox).put_nowait(msg)

    async def draw(self, *ops: bytes, timeout: float = 4.0, tries: int = 3) -> Ack:
        """The mailbox holds one message, so the next one waits for this ACK. A repeat is confirmed, not redrawn."""
        async with self.lock:
            self.seq = self.seq + 1 & 0xFFFF or 1
            raw = packet(self.seq, *ops)
            for _ in range(tries):
                await self.client.send_raw(raw)
                try:
                    async with asyncio.timeout(timeout):
                        while (ack := await self.acks.get()).host_seq != self.seq:
                            pass
                except TimeoutError:
                    continue
                if not ack.ok:
                    raise ValueError(f"the watch rejected op {ack.done + 1} of the packet")
                return ack
        raise TimeoutError("no answer from the canvas: is OpenForm Canvas open on the watch?")


DEMO = (
    (clear(), text("hello from mirai")),
    (rect(55, 90, 300, 4, rgb("#5ce1b8")), rect(55, 410, 300, 4, rgb("#5ce1b8"))),
    tuple(line(205, 250, 205 + dx, 250 + dy, rgb("#40f4ff"), 3)
          for dx, dy in ((0, -120), (104, -60), (104, 60), (0, 120), (-104, 60), (-104, -60))),
    (dot(205, 250, 24, rgb("#ff9800")), buzz()),
)


def parse_command(words: list[str]) -> tuple[bytes, ...]:
    """One typed line as ops: `text …`, `dot x y [r] [#rgb]`, `line x0 y0 x1 y1 [#rgb]`, `rect x y w h [#rgb]`, …"""
    name, *rest = words
    color = rgb(rest.pop()) if rest and rest[-1].startswith("#") and name != "text" else None
    paint = {} if color is None else {"color": color}
    if name == "text":
        return (text(" ".join(rest)),)
    numbers = [int(v) for v in rest]
    makers = {"clear": clear, "dot": dot, "line": line, "rect": rect, "buzz": buzz}
    if name not in makers:
        raise ValueError("commands: text, dot, line, rect, clear, buzz, demo, quit")
    return (makers[name](*numbers, **paint),)


async def run(client: wp1.Wp1BleClient, *, demo: bool = False, seconds: float | None = None) -> None:
    """Prints touches as they happen and sends the lines typed on stdin."""
    canvas = Canvas(client, seq=secrets.randbelow(0x10000))

    async def show() -> None:
        while True:
            msg = await canvas.inbox.get()
            if isinstance(msg, Event):
                print(f"[{msg.name}]", flush=True)
            elif isinstance(msg, Pen):
                print(f"[pen {msg.color:#06x} r{msg.r}]" if msg.color else f"[eraser r{msg.r}]", flush=True)
            else:
                print("  ".join(f"{p.state} {p.x},{p.y}" for p in msg.points), flush=True)

    async def play() -> None:
        for ops in DEMO:
            await canvas.draw(*ops)

    async def typed() -> None:
        reader = asyncio.StreamReader()
        await asyncio.get_running_loop().connect_read_pipe(lambda: asyncio.StreamReaderProtocol(reader), sys.stdin)
        while raw := await reader.readline():
            words = raw.decode().split()
            if words == ["quit"]:
                return
            if not words:
                continue
            try:
                await (play() if words == ["demo"] else canvas.draw(*parse_command(words)))
            except (TypeError, ValueError, struct.error, TimeoutError) as error:
                print(error, file=sys.stderr)
        if seconds is None:
            await asyncio.Event().wait()

    background = [asyncio.create_task(canvas.pump()), asyncio.create_task(show())]
    try:
        print("open OpenForm Canvas on the watch", flush=True)
        # one greeting is enough: it stays in the mailbox until the app opens and takes it
        await canvas.draw(HELLO, timeout=300, tries=1)
        print("connected: draw on the watch, or type text/dot/line/rect/clear/buzz/demo/quit", flush=True)
        if demo:
            await play()
        if seconds is None:
            await typed()
        else:
            await asyncio.sleep(seconds)
    finally:
        for task in background:
            task.cancel()
        if canvas.lost:
            print(f"{canvas.lost} packets lost", file=sys.stderr)
