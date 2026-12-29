#!/usr/bin/env python3
"""BLE UCI bridge connecting WP1 Docklys Chess (`CHESS:<uci>` over 0x90A5) to Lichess / stdin UCI.

Usage:
  - Interactive / test mode: sends opponent UCI moves typed on stdin (`e7e5`) and prints watch moves (`e2e4`).
  - Lichess live game mode: pass `--lichess-token <PAT> --game <GAME_ID>` to bridge a real Lichess board game
    directly to your CMF Watch Pro 1 over Phone Watch Bridge (`--bridge 127.0.0.1:47110`) or direct BLE (`--address`).
"""

from __future__ import annotations

import argparse
import asyncio
import json
import sys
import urllib.request

from wp2apps import blegatt, cli, wp1


async def bridge_session(client: wp1.Wp1BleClient, *, lichess_token: str | None, game_id: str | None) -> None:
    print("Chess bridge ready. Open Docklys Games -> CHESS -> tap BRIDGE on watch.", flush=True)

    async def watch_moves():
        while True:
            raw = await client.events.get()
            if raw.startswith(b"CHESS:") and len(raw) >= 10:
                uci = raw[6:10].decode("ascii", "ignore")
                print(f"[watch -> host] {uci}", flush=True)
                if lichess_token and game_id:
                    req = urllib.request.Request(
                        f"https://lichess.org/api/board/game/{game_id}/move/{uci}",
                        method="POST",
                        headers={"Authorization": f"Bearer {lichess_token}"},
                    )
                    try:
                        with urllib.request.urlopen(req, timeout=10) as resp:
                            print(f"[lichess] {resp.status}", flush=True)
                    except Exception as exc:
                        print(f"[lichess error] {exc}", file=sys.stderr, flush=True)

    async def stdin_moves():
        reader = asyncio.StreamReader()
        await asyncio.get_running_loop().connect_read_pipe(lambda: asyncio.StreamReaderProtocol(reader), sys.stdin)
        while line := await reader.readline():
            uci = line.decode().strip().lower()
            if uci in ("quit", "exit"):
                return
            if len(uci) == 4:
                await client.send_raw(b"CHESS:" + uci.encode("ascii"))
                print(f"[host -> watch] {uci}", flush=True)

    task = asyncio.create_task(watch_moves())
    try:
        await stdin_moves()
    finally:
        task.cancel()


def main() -> None:
    ap = argparse.ArgumentParser(description="WP1 Docklys Chess BLE <-> UCI/Lichess bridge")
    ap.add_argument("--bridge", default="127.0.0.1:47110", help="Phone Watch Bridge host:port (default 127.0.0.1:47110)")
    ap.add_argument("--address", help="Direct BLE MAC/UUID instead of phone bridge")
    ap.add_argument("--lichess-token", help="Optional Lichess Board API token")
    ap.add_argument("--game", help="Optional Lichess game ID")
    args = ap.parse_args()

    async def run():
        if args.address:
            ctx = blegatt.gatt_over_ble(args.address, name="CMF Watch Pro")
        else:
            host, port = args.bridge.rsplit(":", 1)
            ctx = blegatt.gatt_over_bridge(host, int(port))
        async with ctx as gatt:
            client = wp1.Wp1BleClient(gatt)
            await client.attach()
            await client.authenticate(cli._wp1_key())
            await bridge_session(client, lichess_token=args.lichess_token, game_id=args.game)

    asyncio.run(run())


if __name__ == "__main__":
    main()
