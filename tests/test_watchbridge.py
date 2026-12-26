import asyncio
import contextlib
import io
import json
import os
from pathlib import Path
import struct
import tempfile
import unittest
from unittest import mock
import subprocess

from Crypto.Hash import SHA256
from Crypto.PublicKey import ECC
from Crypto.Signature import DSS
from PIL import Image

from bridge_double import PAIRING_KEY, FakeWatch, jvm_bridge, python_bridge
from tests.test_wp1_port import scribble
from wp2apps import blegatt, cli, link, wp1, wp1_cards as cards, wp1_link as wl

AUTH_SECONDS = 1.5
FIRMWARE_W = "02f00000-0000-0000-0000-00000000ffe1"


class BridgeTest(unittest.IsolatedAsyncioTestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.home = Path(directory.name)
        key = ECC.generate(curve="P-256")
        self.public = key.public_key()
        self.key_file = self.home / ".config/openform/watchbridge.pem"
        self.key_file.parent.mkdir(parents=True)
        self.key_file.write_text(key.export_key(format="PEM"))
        self.public_der = self.home / "client.der"
        self.public_der.write_bytes(self.public.export_key(format="DER"))
        self.watch = FakeWatch()

    def bridge(self):
        return python_bridge(self.watch, self.public, AUTH_SECONDS)

    def connect(self, port, key_file=None):
        return blegatt.gatt_over_bridge("127.0.0.1", port, key_file or self.key_file)

    async def client(self, gatt):
        client = wp1.Wp1BleClient(gatt)
        await client.attach()
        return client

    async def test_info(self):
        async with self.bridge() as port, self.connect(port) as gatt:
            info = await (await self.client(gatt)).info()
        self.assertEqual((info.battery_percent, info.battery_mv), (87, 4099))
        self.assertEqual(self.watch.subscribed, [link.CMD_N, link.DATA_N])

    async def test_a_scanned_code_reaches_only_a_waiting_computer(self):
        self.watch.scan = bytes(range(16))
        async with self.bridge() as port, self.connect(port) as gatt:
            self.assertTrue(gatt.scans.empty())
            async with asyncio.timeout(10):
                self.assertEqual(await gatt.scan_watch(), self.watch.scan)
                self.assertEqual(await gatt.scan_watch(), self.watch.scan)

    async def test_cli_info(self):
        async with self.bridge() as port:
            out = io.StringIO()
            with mock.patch.dict(os.environ, HOME=str(self.home)), contextlib.redirect_stdout(out):
                code = await asyncio.to_thread(cli.main, ["wp1", "info", "--bridge", f"127.0.0.1:{port}"])
        self.assertEqual(code, 0)
        self.assertEqual(json.loads(out.getvalue())["battery_percent"], 87)

    async def test_large_push_with_a_lost_connection_in_the_middle(self):
        data = os.urandom(100_000)
        self.watch.drop_at_write = 200
        async with self.bridge() as port:
            with self.assertRaises(ConnectionError):
                async with asyncio.timeout(60), self.connect(port) as gatt:
                    client = await self.client(gatt)
                    await client.authenticate(PAIRING_KEY)
                    await client.push(1, data, validate_package=False)
            self.assertLess(len(self.watch.files[1]), len(data))
        self.watch.lost = asyncio.Event()
        self.watch.drop_at_write = None
        async with self.bridge() as port, self.connect(port) as gatt:
            client = await self.client(gatt)
            await client.authenticate(PAIRING_KEY)
            await client.push(1, data, validate_package=False)
        self.assertEqual(self.watch.files[1], data)

    async def test_wrong_key(self):
        other = self.home / "other.pem"
        other.write_text(ECC.generate(curve="P-256").export_key(format="PEM"))
        async with self.bridge() as port:
            with self.assertRaisesRegex(blegatt.BridgeError, "refused the key"):
                async with self.connect(port, other):
                    pass
        self.assertEqual((self.watch.written, self.watch.subscribed), ([], []))

    async def test_second_client(self):
        async with self.bridge() as port, self.connect(port) as gatt:
            with self.assertRaisesRegex(blegatt.BridgeError, "already has a client"):
                async with self.connect(port):
                    pass
            await (await self.client(gatt)).info()

    async def assert_closed(self, reader, within=5.0):
        async with asyncio.timeout(within):
            with contextlib.suppress(ConnectionError):
                while await reader.read(4096):
                    pass

    async def dial(self, port):
        reader, writer = await asyncio.open_connection("127.0.0.1", port)
        self.addCleanup(writer.close)
        kind, challenge = await blegatt.read_bridge_frame(reader)
        self.assertEqual((kind, len(challenge)), (blegatt.CHALLENGE, 32))
        return reader, writer, challenge

    def signature(self, challenge):
        key = ECC.import_key(self.key_file.read_text())
        return DSS.new(key, "fips-186-3", encoding="der").sign(SHA256.new(blegatt.BRIDGE_LABEL + challenge))

    async def test_replayed_answer(self):
        async with self.bridge() as port:
            reader, writer, first = await self.dial(port)
            answer = blegatt.bridge_frame(blegatt.AUTH, self.signature(first))
            writer.write(answer)
            self.assertEqual((await blegatt.read_bridge_frame(reader))[0], blegatt.READY)
            writer.close()
            await asyncio.sleep(0.3)
            reader, writer, second = await self.dial(port)
            self.assertNotEqual(first, second)
            writer.write(answer)
            self.assertEqual(await asyncio.wait_for(reader.read(), 1.0), b"")

    async def test_late_or_missing_answer(self):
        async with self.bridge() as port:
            reader, _, _ = await self.dial(port)
            await self.assert_closed(reader)

    async def test_malformed_frames_close_the_connection(self):
        before_auth = [b"\xff\xff", b"\x00\x00", blegatt.bridge_frame(blegatt.CONNECT)]
        after_auth = [b"\xff\xff", b"\x00\x00", blegatt.bridge_frame(0x7F), blegatt.bridge_frame(blegatt.CONNECT, b"x"),
                      blegatt.bridge_frame(blegatt.SUBSCRIBE, b"short"),
                      blegatt.bridge_frame(blegatt.WRITE, bytes(16)),
                      blegatt.bridge_frame(blegatt.WRITE, bytes(16) + b"\x07data"),
                      struct.pack(">H", 531) + bytes(531)]
        async with self.bridge() as port:
            for bad in before_auth:
                reader, writer, _ = await self.dial(port)
                writer.write(bad)
                await self.assert_closed(reader, 1.0)
            for bad in after_auth:
                await asyncio.sleep(0.05)
                reader, writer, challenge = await self.dial(port)
                writer.write(blegatt.bridge_frame(blegatt.AUTH, self.signature(challenge)))
                self.assertEqual((await blegatt.read_bridge_frame(reader))[0], blegatt.READY)
                writer.write(bad)
                await self.assert_closed(reader, 1.0)
        self.assertEqual(self.watch.written, [])

    async def test_refused_characteristics_and_commands(self):
        info = wp1.frame_wp1(wp1.CMD_INFO)
        writes = [(link.SHELL_W, b"AT GETSECRET\r\n"), (FIRMWARE_W, info), (link.CMD_N, info),
                  (link.CMD_W, link.frame(link.SYSTEM, 0x9052, b"\x00", None)),
                  (link.CMD_W, link.frame(link.SYSTEM, 0x8047, bytes(48), None)),
                  (link.CMD_W, info + link.frame(link.SYSTEM, 0x9052, b"\x00", None))]
        async with self.bridge() as port, self.connect(port) as gatt:
            for uuid, data in writes:
                with self.assertRaisesRegex(blegatt.BridgeError, "allow-list"):
                    await gatt.write(uuid, data, response=False)
            for uuid in (link.SHELL_N, FIRMWARE_W, link.CMD_W):
                with self.assertRaisesRegex(blegatt.BridgeError, "allow-list"):
                    await gatt.subscribe(uuid, print)
            self.assertEqual((self.watch.written, self.watch.subscribed), ([], []))
            await (await self.client(gatt)).info()


@unittest.skipUnless(os.environ.get("WATCHBRIDGE_CLASSES"), "run the Watch Bridge app's test.sh")
class AppOnTheJvmTest(BridgeTest):
    async def test_the_phone_reads_the_code_the_watch_draws(self):
        port = cards.Port()
        port.message(bytes([wl.PAIR]))
        scribble(port)
        shown = port.code().removeprefix("OFW1:").lower()
        screen = port.picture().convert("RGB")
        room = Image.new("RGB", (900, 900), (40, 40, 40))
        room.paste(screen.resize((246, 301)), (300, 280))
        for name, picture in (("straight", screen), ("turned", screen.rotate(90, expand=True)),
                              ("small and tilted", room.rotate(17))):
            path = self.home / "screen.png"
            picture.save(path)
            java = Path(os.environ.get("JAVA_HOME", Path.home() / ".local/opt/jdk-17.0.20.1+1")) / "bin/java"
            read = subprocess.run([java, "-cp", os.environ["WATCHBRIDGE_CLASSES"],
                                   "dev.openform.watchbridge.JvmScan", path], capture_output=True, text=True, check=True)
            self.assertTrue(read.stdout.strip() == shown, f"the phone did not read the {name} code")

    def bridge(self):
        return jvm_bridge(os.environ["WATCHBRIDGE_CLASSES"], self.public_der, self.watch, AUTH_SECONDS)


if __name__ == "__main__":
    unittest.main()
