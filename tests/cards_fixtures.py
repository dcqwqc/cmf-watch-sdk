"""Synthetic cards and pictures for `fw/openform-cards`. Nothing here is real data."""

from __future__ import annotations

import struct

from wp2apps import wp1_cards as cards

LONG = ("Sehr langer Titel über eine außergewöhnliche Überraschung am "
        "Donaudampfschifffahrtsgesellschaftskapitän")

SAMPLES = {
    "clock": ("clock", "14:32", "Freitag, 25. Dezember", "Zahnärztin", "in 28 Min."),
    "lamp": ("lamp", "Schreibtisch", 1, 60),
    "player": ("player", "Nachtzug", "Beispielband", 1, "84/230", "tracks"),
    "podcast": ("player", "Folge 12: Pilze", "Beispielfunk", 0, "754/2712", "15"),
    "timer": ("timer", "Nudeln", "Küchentimer", 1, 250, 600),
    "recipe": ("recipe", "Schritt 3 von 6",
               "Zwiebeln glasig dünsten, dann den Reis zugeben und kurz mitrösten.", 0, 480),
    "value": ("value", "21,5", "°C im Wohnzimmer", "Angenehm warm, das Fenster ist seit einer Stunde zu."),
}

LONG_SAMPLES = {
    "long-player": ("player", LONG, "Ein ebenfalls ziemlich langer Untertitel", 0, "5/3700", "15"),
    "long-clock": ("clock", "09:05", "Donnerstag, 31. September", LONG, "morgen um 08:15"),
    "long-recipe": ("recipe", "Schritt 12 von 12", f"{LONG} {LONG}", 1, 3725),
    "long-value": ("value", "1.234.567,89 €", LONG, LONG),
    "long-lamp": ("lamp", LONG, 0, 0),
}


def card(name: str, **options) -> bytes:
    kind, *fields = {**SAMPLES, **LONG_SAMPLES}[name]
    return cards.compose(kind, *fields, **options)


def scenarios() -> dict[str, dict]:
    def shown(packet: bytes, *more) -> dict:
        return {"steps": [["packet", packet.hex()], *more]}

    out = {name: shown(card(name)) for name in (*SAMPLES, *LONG_SAMPLES)}
    out["stale"] = shown(card("player"), ["link", False])
    out["expired"] = shown(card("value"), ["tick", 600_000])
    out["no-connection"] = {"steps": [["link", False]]}
    out["empty"] = {"steps": []}
    out["pressed"] = shown(card("player"), ["hold", 205, 296])
    deck = [["packet", card(name, surface_id=i).hex()]
            for i, name in enumerate(("clock", "lamp", "player", "recipe"), 1)]
    out["deck-second"] = {"steps": [*deck, ["swipe", 300, 250, 100, 250]]}
    return out


def packet(body: bytes = b"", *, version=1, kind=1, surface_id=1, flags=0, revision=1, base=0, ttl=60,
           length: int | None = None) -> bytes:
    return struct.pack("<BBBBHHHH", version, kind, surface_id, flags, revision, base, ttl,
                       len(body) if length is None else length) + body


def op(code: int, payload: bytes) -> bytes:
    return bytes([code, len(payload)]) + payload


def text(x=40, y=200, w=330, h=44, color=0xFFFF, size=0, align=1, value="Hallo") -> bytes:
    raw = value if isinstance(value, bytes) else value.encode()
    return op(1, struct.pack("<HHHHHB", x, y, w, h, color, size | align << 4) + raw)


def rect(x=100, y=100, w=100, h=100, color=0x07FF, radius=20) -> bytes:
    return op(2, struct.pack("<HHHHHB", x, y, w, h, color, radius))


def line(x0=60, y0=300, x1=350, y1=300, color=0xFFFF, width=6) -> bytes:
    return op(3, struct.pack("<HHHHHB", x0, y0, x1, y1, color, width))


def arc(cx=205, cy=280, r=100, start=0, sweep=270, color=0x07FF, width=12) -> bytes:
    return op(4, struct.pack("<HHHHHHB", cx, cy, r, start, sweep, color, width))


def zone(x=100, y=100, w=100, h=100, action=1, gestures=1) -> bytes:
    return op(5, struct.pack("<HHHHBB", x, y, w, h, action, gestures))


def haptic(action=1, strength=160) -> bytes:
    return op(6, bytes([action, strength]))


def indexed(index: int, item: bytes) -> bytes:
    return op(item[0], bytes([index]) + item[2:])
