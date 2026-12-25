"""Synthetic cards, pictures and packet vectors for `fw/openform-cards`. Nothing here is real data."""

from __future__ import annotations

import struct

from wp2apps import wp1_cards as cards

LONG = ("Sehr langer Titel über eine außergewöhnliche Überraschung am "
        "Donaudampfschifffahrtsgesellschaftskapitän")

SAMPLES = {
    "clock": ("clock", "14:32", "Freitag, 25. Dezember", "Zahnärztin", "in 28 Min."),
    "lamp": ("lamp", "Schreibtisch", 1, 60),
    "player": ("player", "Nachtzug", "Die Beispielband", 1, "84/230", "tracks"),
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
    def shown(packet: bytes, *more, skin: int = 0) -> dict:
        return {"skin": skin, "steps": [["packet", packet.hex()], *more]}

    out = {name: shown(card(name)) for name in (*SAMPLES, *LONG_SAMPLES)}
    out |= {f"paper-{name}": shown(card(name, skin=1), skin=1) for name in SAMPLES}
    out["stale"] = shown(card("player"), ["link", False])
    out["paper-stale"] = shown(card("lamp", skin=1), ["link", False], skin=1)
    out["expired"] = shown(card("value"), ["tick", 600_000])
    out["no-connection"] = {"skin": 0, "steps": [["link", False]]}
    out["empty"] = {"skin": 0, "steps": []}
    out["pressed"] = shown(card("player"), ["hold", 205, 296])
    deck = [["packet", card(name, surface_id=i).hex()]
            for i, name in enumerate(("clock", "lamp", "player", "recipe"), 1)]
    out["deck-second"] = {"skin": 0, "steps": [*deck, ["swipe", 300, 250, 100, 250]]}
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


def vectors() -> list[dict]:
    """(name, surfaces already on the watch, packet, expected result)."""
    base = packet(rect() + text() + zone() + haptic(), revision=4)
    good = [
        ("text", [], packet(text(value="Grüße, 21,5 °C …"))),
        ("rect", [], packet(rect())),
        ("line", [], packet(line())),
        ("arc", [], packet(arc())),
        ("touch-zone-with-haptic", [], packet(zone(gestures=3) + haptic())),
        ("background-and-every-opcode", [], packet(
            rect(0, 0, 410, 502, 0, 0) + text() + line() + arc() + zone() + haptic() + rect(150, 380, 110, 60))),
        ("empty-full", [], packet()),
        ("card-clock", [], card("clock")),
        ("card-lamp", [], card("lamp")),
        ("card-player", [], card("player")),
        ("card-recipe", [], card("recipe")),
        ("card-value", [], card("value")),
        ("card-timer", [], card("timer")),
        ("delta-replaces-two-ops", [base],
         packet(indexed(0, rect(color=0xF800)) + indexed(1, text(value="Neu")), kind=2, revision=5, base=4)),
        ("delta-empty-renews-ttl", [base], packet(kind=2, revision=5, base=4, ttl=300)),
        ("clear", [base], packet(kind=3, revision=5, ttl=0)),
        ("expire", [base], packet(kind=4, revision=5, ttl=0)),
        ("full-after-wrap", [packet(rect(), revision=65535)], packet(rect(), revision=1)),
    ]
    bad = [
        ("short-header", [], packet()[:11], "short"),
        ("too-long", [], packet(text(value="x" * 218)), "too-long"),
        ("version", [], packet(rect(), version=2), "version"),
        ("kind", [], packet(rect(), kind=9), "kind"),
        ("flags", [], packet(rect(), flags=1), "flags"),
        ("body-length-truncated", [base], packet(rect(), revision=9)[:-1], "body-length"),
        ("body-length-trailing", [base], packet(rect(), revision=9) + b"\0", "body-length"),
        ("ttl-zero", [], packet(rect(), ttl=0), "ttl"),
        ("ttl-over-an-hour", [], packet(rect(), ttl=3601), "ttl"),
        ("revision-zero", [], packet(rect(), revision=0), "revision"),
        ("delta-old-revision", [base], packet(indexed(0, rect()), kind=2, revision=4, base=4), "revision"),
        ("delta-wrong-base", [base], packet(indexed(0, rect()), kind=2, revision=9, base=3), "base-revision"),
        ("delta-without-surface", [], packet(indexed(0, rect()), kind=2, revision=5, base=4), "base-revision"),
        ("delta-index-out-of-range", [base], packet(indexed(7, rect()), kind=2, revision=5, base=4), "index"),
        ("delta-other-opcode", [base], packet(indexed(1, rect()), kind=2, revision=5, base=4), "index"),
        ("unknown-opcode", [base], packet(rect() + op(7, b""), revision=9), "opcode"),
        ("op-overruns-body", [], packet(bytes([2, 12]) + bytes(11)), "overrun"),
        ("body-ends-in-an-opcode", [], packet(rect() + b"\x02"), "overrun"),
        ("rect-payload-short", [], packet(op(2, bytes(10))), "op-size"),
        ("rect-in-round-corner", [], packet(rect(12, 56, 100, 100, radius=0)), "bounds"),
        ("text-under-status-strip", [], packet(text(y=10)), "bounds"),
        ("off-screen", [], packet(rect(400, 200, 40, 40)), "bounds"),
        ("text-size-4", [], packet(text(size=4)), "value"),
        ("arc-sweep-361", [], packet(arc(sweep=361)), "value"),
        ("text-not-utf8", [], packet(text(value=b"\xff")), "text"),
        ("text-control-char", [], packet(text(value="a\nb")), "text"),
        ("letters-in-digit-face", [], packet(text(y=150, h=160, size=3, value="abc")), "text"),
        ("zone-under-44", [], packet(zone(w=43)), "zone"),
        ("zones-overlap", [], packet(zone() + zone(x=150, action=2)), "zone"),
        ("haptic-without-zone", [], packet(rect() + haptic()), "haptic"),
    ]
    out = []
    for name, before, data, *reason in [*good, *bad]:
        watch = cards.Watch()
        for earlier in before:
            watch.receive(earlier)
        entry = {"name": name, "before": [p.hex() for p in before], "packet": data.hex(),
                 "result": reason[0] if reason else "ok", "ack": watch.ack(data).hex()}
        if not reason:
            entry["decoded"] = cards.describe(data)
        out.append(entry)
    return out
