"""Host end of the sealed link to the OpenForm app on the Watch Pro 1. Contract: docs/openform-cards.md."""

from __future__ import annotations

from collections.abc import Callable
import json
import math
import secrets
import struct

from Crypto.Cipher import ChaCha20_Poly1305
from Crypto.Hash import SHA256
from Crypto.Protocol.KDF import HKDF

SEALED, DECLARE, PAIR, UNPAIR, CONFIRM, MEASURE = 0xD0, 0xE0, 0xE1, 0xE2, 0xE3, 0xE4
ACTION, ACK, ALIVE, DECLARATION, UNPAIRED, MEASURED = 0xC1, 0xC2, 0xC3, 0xC4, 0xC5, 0xC6
SECRET = 16
GESTURES = ("tap", "drag", "long_press", "key", "crown")
_PAIR = b"openform micro-surface pair 1"
_DECLARATION = struct.Struct("<BBBHHHBHBBBBHBBBBBBBBH4B")
_MEASURED = struct.Struct("<HHHIHBHB")


def _nonce(counter: int) -> bytes:
    return bytes(8) + struct.pack("<I", counter)


def _crypt(key: bytes, counter: int, aad: bytes) -> ChaCha20_Poly1305.ChaCha20Poly1305Cipher:
    cipher = ChaCha20_Poly1305.new(key=key, nonce=_nonce(counter))
    cipher.update(aad)
    return cipher


class HostLink:
    """One paired watch. `save` gets the new state before a counter is used; it holds the keys, so store it privately."""

    def __init__(self, secret: bytes, save: Callable[[bytes], None], *, salt: bytes | None = None):
        if len(secret) != SECRET:
            raise ValueError("not a pairing secret")
        self._salt = salt or secrets.token_bytes(16)
        self._down, self._up = (
            HKDF(secret, 32, self._salt, SHA256, context=f"openform micro-surface link 1 {way}".encode())
            for way in ("down", "up"))
        self._tx, self._rx, self._save = 1, 1, save

    def __repr__(self) -> str:
        return "<HostLink>"

    @classmethod
    def restore(cls, state: bytes, save: Callable[[bytes], None]) -> HostLink:
        link = cls.__new__(cls)
        raw = json.loads(state)
        link._salt, link._down, link._up = (bytes.fromhex(raw[k]) for k in ("salt", "down", "up"))
        link._tx, link._rx, link._save = raw["tx"], raw["rx"], save
        return link

    def _store(self) -> None:
        self._save(json.dumps({"salt": self._salt.hex(), "down": self._down.hex(), "up": self._up.hex(),
                               "tx": self._tx, "rx": self._rx}).encode())

    def pair_message(self) -> bytes:
        proof = _crypt(self._down, 0, _PAIR).encrypt_and_digest(b"")[1]
        return bytes([CONFIRM]) + self._salt + proof

    def seal(self, plain: bytes) -> bytes:
        counter = self._tx
        self._tx += 1
        self._store()
        head = bytes([SEALED]) + struct.pack("<I", counter)
        body, tag = _crypt(self._down, counter, head).encrypt_and_digest(plain)
        return head + body + tag

    def open(self, message: bytes) -> bytes | None:
        """The frame inside, or None for anything that is not a new message from this watch."""
        if len(message) < 21 or message[0] != SEALED:
            return None
        counter = struct.unpack_from("<I", message, 1)[0]
        if counter < self._rx:
            return None
        try:
            plain = _crypt(self._up, counter, message[:5]).decrypt_and_verify(message[5:-16], message[-16:])
        except ValueError:
            return None
        self._rx = counter + 1
        if plain[0] == ALIVE:
            self._tx = max(self._tx, struct.unpack_from("<I", plain, 3)[0])
        self._store()
        return plain


def measured(frame: bytes) -> dict:
    """A 0xC6 frame: statistics of the finger movement the watch collects random numbers from."""
    if len(frame) != 2 + _MEASURED.size or frame[0] != MEASURED:
        raise ValueError("not a measurement")
    samples, moves, counted, ms, turn_top, turn_used, tick_top, tick_used = _MEASURED.unpack(frame[2:])
    bits = lambda top, total: round(-math.log2(top / total), 2) if top and total else 0.0
    return {"samples": samples, "moves": moves, "counted_bits": counted, "milliseconds_touching": ms,
            "movement_change": {"values": turn_used, "bits_per_move_at_most": bits(turn_top, moves)},
            "clock_step": {"values": tick_used, "bits_per_sample_at_most": bits(tick_top, samples)}}


def declaration(frame: bytes) -> dict:
    """A 0xC4 frame as the `ClientProfile` of openform_sdk::micro_surface, plus what the device says about itself."""
    if len(frame) != _DECLARATION.size or frame[0] != DECLARATION or frame[2] != 1:
        raise ValueError("not a declaration")
    (_, _, _, width, height, ppi, shape, corner, color, bits, refresh, inputs, payload, haptics, sensors, scalable,
     margin, top, bottom, battery, charging, version, *firmware) = _DECLARATION.unpack(frame)
    if sensors:
        raise ValueError("unknown sensor list")
    capabilities = {
        "viewport": {"width": width, "height": height, "density_ppi": ppi},
        "input": [name for i, name in enumerate(GESTURES) if inputs >> i & 1],
        "max_payload_bytes": payload,
        "haptics": bool(haptics),
        "sensors": [],
        "scalable_text": bool(scalable),
    }
    if shape:
        capabilities["shape"] = {"kind": "rect", "corner_radius": corner} if shape == 1 else {"kind": "round"}
    if color:
        name = ("monochrome", "grayscale", "color")[color - 1]
        capabilities["color_depth"] = {"kind": name} | ({"bits": bits} if color > 1 else {})
    if refresh:
        capabilities["refresh"] = ("continuous", "slow")[refresh - 1]
    return {
        "profile": {"capabilities": capabilities, "safe_area": {"margin": margin, "top": top, "bottom": bottom}},
        "battery_percent": None if battery == 255 else battery,
        "charging": bool(charging),
        "app_version": version,
        "firmware": ".".join(map(str, firmware)) if any(firmware) else None,
    }
