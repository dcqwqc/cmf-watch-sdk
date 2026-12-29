#!/usr/bin/env python3
"""Host CLI for WP1 Stealth Vault:
  1) Compile Markdown + LaTeX notes into an offline <=64 KiB OFV1 vault (`--compile`).
  2) Push an OFV1 vault to `/NOR:/WP1Dnn.DAT` over 0x90A5 (`--sync-vault`).
  3) Serve a live photo folder (3x3 thumbs, full views, server-side zoom crops, pin-to-vault) (`--gallery-dir`).
  4) Log live STK8321 accel & stationarity telemetry for threshold tuning (`--tune-imu`).
"""

from __future__ import annotations

import argparse
import asyncio
from pathlib import Path

from wp2apps import blegatt, cli, wp1, wp1_stealth as st


async def run_live(args: argparse.Namespace) -> None:
    gallery = st.GallerySource(args.gallery_dir) if args.gallery_dir and args.gallery_dir.exists() else None
    ofv1_bytes = args.sync_vault.read_bytes() if args.sync_vault else None
    pinned_specs: list[st.VaultCardSpec] = []

    if args.bridge:
        host, port_s = args.bridge.rsplit(":", 1)
        ctx = blegatt.gatt_over_bridge(host, int(port_s))
    elif args.address:
        ctx = blegatt.gatt_over_ble(args.address, name="CMF Watch Pro")
    else:
        ctx = blegatt.gatt_over_ble(cli._wp1_address(), name="CMF Watch Pro")

    async with ctx as gatt:
        client = wp1.Wp1BleClient(gatt)
        await client.attach()
        await client.authenticate(cli._wp1_key())
        sess = st.StealthSession(client)
        pump_task = asyncio.create_task(sess.pump())
        try:
            await sess.sync_time()
            print("Synced local time to Stealth Vault.")

            if ofv1_bytes is not None:
                await sess.sync_vault(ofv1_bytes)
                print(f"Synced OFV1 vault ({len(ofv1_bytes)} B) -> /NOR:/WP1Dnn.DAT")

            if args.tune_imu:
                await sess.send_ack(st.host_packet(sess._seq, st.OP_IMU_STREAM, b"\x01"))
                sess._seq += 1
                print("Streaming live STK8321 accel + stationarity energy (Ctrl+C to stop)...")

            if gallery is not None:
                print(f"Live Gallery bridge serving {len(gallery.items)} images from {args.gallery_dir}")

            if gallery is None and not args.tune_imu:
                return

            while True:
                ev = await sess.requests.get()
                if ev["type"] == "imu":
                    print(
                        f"[IMU] x={ev['x_g']:+.3f}g y={ev['y_g']:+.3f}g z={ev['z_g']:+.3f}g "
                        f"stat_e={ev['stat_e']}",
                        flush=True,
                    )
                elif gallery is not None and ev["type"] == "req_thumbs":
                    start = ev["page"] * ev["count"]
                    for slot in range(ev["count"]):
                        idx = start + slot
                        if idx >= len(gallery.items):
                            break
                        w, h, sc, blob = gallery.encode_thumb(idx)
                        await sess.send_gallery_image(st.GALLERY_KIND_THUMB, slot, idx, w, h, sc, blob)
                elif gallery is not None and ev["type"] == "req_full":
                    idx = ev["item_id"]
                    if idx < len(gallery.items):
                        w, h, sc, blob = gallery.encode_full(idx)
                        await sess.send_gallery_image(st.GALLERY_KIND_FULL, 0, idx, w, h, sc, blob)
                elif gallery is not None and ev["type"] == "req_crop":
                    idx = ev["item_id"]
                    if idx < len(gallery.items):
                        w, h, sc, blob = gallery.encode_crop(idx, ev["cx_q16"], ev["cy_q16"], ev["zoom_q8"])
                        await sess.send_gallery_image(st.GALLERY_KIND_FULL, 1, idx, w, h, sc, blob)
                elif gallery is not None and ev["type"] == "req_pin":
                    idx = ev["item_id"]
                    if idx < len(gallery.items):
                        w, h, sc, blob = gallery.encode_full(idx)
                        pinned_specs.append(
                            st.VaultCardSpec("PINNED", st.CARD_KIND_PAL4, st.CARD_FLAG_PINNED_PHOTO, w, h, blob)
                        )
                        merged = st.pack_ofv1(pinned_specs)
                        if len(merged) <= st.VAULT_MAX_BYTES:
                            await sess.sync_vault(merged)
                            print(f"Pinned gallery item {idx} into offline vault ({len(merged)} B).")
        finally:
            pump_task.cancel()


def main() -> None:
    ap = argparse.ArgumentParser(description="WP1 Stealth Vault compiler & live BLE gallery bridge")
    ap.add_argument("--compile", type=Path, help="Compile Markdown+LaTeX file to OFV1 vault")
    ap.add_argument("-o", "--output", type=Path, default=Path("target/wp1/vault.ofv1"))
    ap.add_argument("--bpp", type=int, choices=[1, 2], default=2)
    ap.add_argument("--previews", type=Path, help="Optional directory to save rendered card PNGs")
    ap.add_argument("--bridge", help="Phone Watch Bridge host:port (e.g. 127.0.0.1:47110)")
    ap.add_argument("--address", help="BLE MAC/UUID (defaults to ~/.config/wp1/address)")
    ap.add_argument("--sync-vault", type=Path, help="Sync compiled OFV1 vault to watch over 0x90A5")
    ap.add_argument("--gallery-dir", type=Path, help="Serve live phone/PC photo directory over 0x90A5")
    ap.add_argument("--tune-imu", action="store_true", help="Stream live STK8321 telemetry for tap tuning")
    args = ap.parse_args()

    if args.compile:
        raw = st.compile_markdown_to_ofv1(
            args.compile.read_text(encoding="utf-8"),
            bpp=args.bpp,
            preview_dir=args.previews,
        )
        args.output.parent.mkdir(parents=True, exist_ok=True)
        args.output.write_bytes(raw)
        parsed = st.parse_ofv1(raw)
        print(
            f"Compiled {len(parsed['cards'])} cards across {len(parsed['decks'])} decks -> "
            f"{args.output} ({len(raw)} B / {st.VAULT_MAX_BYTES} B limit)"
        )
        if not (args.sync_vault or args.gallery_dir or args.tune_imu):
            return
        if args.sync_vault is None:
            args.sync_vault = args.output

    if args.sync_vault or args.gallery_dir or args.tune_imu:
        asyncio.run(run_live(args))
    else:
        ap.print_help()


if __name__ == "__main__":
    main()
