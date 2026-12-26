#!/usr/bin/env python3
"""Pair this computer with the OpenForm app on a Watch Pro 1, unpair it, or measure its random numbers.
Protocol: docs/openform-cards.md."""

import argparse
import asyncio
import json
import os
from pathlib import Path

from wp2apps import blegatt, cli, wp1, wp1_link

STATE = "~/.config/openform/watch-link.json"
WAIT_SECONDS = 180
PAIR_SECONDS = 600
ANSWER_SECONDS = 10
ALREADY_OPEN_SECONDS = 3


def saver(path: Path):
    def save(state: bytes) -> None:
        path.parent.mkdir(parents=True, exist_ok=True)
        part = path.with_suffix(".part")
        part.unlink(missing_ok=True)
        with os.fdopen(os.open(part, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600), "wb") as out:
            out.write(state)
        part.replace(path)

    return save


async def frame(client, kind: int, link=None, seconds: float = WAIT_SECONDS) -> bytes:
    async with asyncio.timeout(seconds):
        while True:
            event = await client.events.get()
            if link is None and event[:1] == bytes([wp1_link.SEALED]):
                raise SystemExit("The watch is already paired. Unpair it first (docs/openform-cards.md).")
            plain = link.open(event) if link else event
            if plain and plain[0] == kind:
                return plain


async def wait_for_app(client, link=None) -> None:
    try:
        await frame(client, wp1_link.ALIVE, link, ALREADY_OPEN_SECONDS)
    except TimeoutError:
        await client.open_apps()
        await frame(client, wp1_link.ALIVE, link)


async def confirm(client, link, seconds: float = ANSWER_SECONDS) -> dict:
    await client.send_raw(link.pair_message())
    return wp1_link.declaration(await frame(client, wp1_link.DECLARATION, link, seconds))


async def pair(client, path: Path, scan, show=print) -> None:
    await wait_for_app(client)
    await client.send_raw(bytes([wp1_link.PAIR]))
    show("Move a finger over the watch until it shows a code, then tap Scan watch on the phone.")
    async with asyncio.timeout(PAIR_SECONDS):
        while True:
            try:
                declared = await confirm(client, wp1_link.HostLink(await scan(), saver(path)))
                break
            except TimeoutError:
                show("The watch did not take that code. Scan the code it shows now.")
    show(json.dumps(declared))


async def measure(client, path: Path, show=print) -> None:
    link = wp1_link.HostLink.restore(path.read_bytes(), saver(path)) if path.exists() else None
    await wait_for_app(client, link)
    ask = bytes([wp1_link.MEASURE])
    await client.send_raw(link.seal(ask) if link else ask)
    show("Move a finger over the watch until the bar is full.")
    show(json.dumps(wp1_link.measured(await frame(client, wp1_link.MEASURED, link))))


async def unpair(client, path: Path, show=print) -> None:
    link = wp1_link.HostLink.restore(path.read_bytes(), saver(path))
    await wait_for_app(client, link)
    await client.send_raw(link.seal(bytes([wp1_link.UNPAIR])))
    await frame(client, wp1_link.UNPAIRED, link)
    path.unlink()
    show("Unpaired: the key is erased on both sides.")


async def main() -> None:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("action", choices=("pair", "unpair", "measure"))
    ap.add_argument("--bridge", type=cli._host_port, metavar="HOST:PORT", help="reach the watch through the phone")
    ap.add_argument("--state", type=Path, default=Path(STATE), help=f"where the keys are kept (default: {STATE})")
    args = ap.parse_args()
    if args.action == "pair" and not args.bridge:
        ap.error("pairing by scanning needs the phone: --bridge HOST:PORT")
    transport = (blegatt.gatt_over_bridge(*args.bridge) if args.bridge
                 else blegatt.gatt_over_ble(cli._wp1_address(), name="CMF Watch Pro"))
    async with transport as gatt:
        client = wp1.Wp1BleClient(gatt)
        await client.attach()
        await client.authenticate(cli._wp1_key())
        path = args.state.expanduser()
        if args.action == "pair":
            await pair(client, path, gatt.scan_watch)
        else:
            await {"unpair": unpair, "measure": measure}[args.action](client, path)


if __name__ == "__main__":
    asyncio.run(main())
