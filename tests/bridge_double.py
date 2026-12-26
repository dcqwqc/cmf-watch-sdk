import asyncio
import contextlib
import os
import struct

from Crypto.Hash import SHA256
from Crypto.Signature import DSS

from test_wp1_canvas import FakeGatt
from wp2apps import blegatt, link, wp1

PAIRING_KEY = bytes(range(16))
NONCE = bytes(range(16, 32))
ALLOWED_COMMANDS = {wp1.CMD_INFO, wp1.CMD_PUSH, wp1.CMD_DELETE, wp1.CMD_MOTOR, wp1.CMD_OPEN, wp1.CMD_MSG,
                    0x8049, 0x804B, 0x804D}
MTU = 247


class FakeWatch(FakeGatt):
    def __init__(self):
        super().__init__()
        self.written, self.subscribed = [], []
        self.drop_at_write = None
        self.lost = asyncio.Event()
        self.scan = None

    async def subscribe(self, uuid, callback):
        self.subscribed.append(uuid)
        await super().subscribe(uuid, callback)

    async def write(self, uuid, data, response=True):
        self.written.append((uuid, data))
        if len(self.written) == self.drop_at_write:
            self.inflight = 0
            self.lost.set()
            return
        _, _, c1, seq, _, c2 = link.HEADER.unpack_from(data)
        if c2 == wp1.CMD_PUSH:
            await super().write(uuid, data, response)
            return
        if c2 == wp1.CMD_INFO:
            reply, body = c2, struct.pack("<IIIIfffBBH", 0x42315057, 0x00570101, 0x01001003, 1, 0.0, 0.0, 1.0, 72, 0, 5)
        elif c2 == 0x8049:
            reply, body = 0x0049, link.encrypt(PAIRING_KEY, b"\x00")
        elif c2 == 0x804B:
            reply, body = 0x004C, link.encrypt(PAIRING_KEY, NONCE)
        elif c2 == 0x804D:
            reply, body = 0x0004, link.encrypt(link.session_key(NONCE, PAIRING_KEY), b"\x00")
        else:
            reply, body = c2, b"WP1\x00"
        packet = link.HEADER.pack(link.HEAD, len(body), c1, seq, 1, reply) + body
        asyncio.get_running_loop().call_soon(self.notify, packet)


def allowed_write(uuid: str, data: bytes) -> bool:
    if uuid != link.CMD_W or len(data) < link.HEADER.size:
        return False
    head, length, c1, _, part, c2 = link.HEADER.unpack_from(data)
    return (head, length, c1, part) == (link.HEAD, len(data) - link.HEADER.size, link.SYSTEM, 1) \
        and c2 in ALLOWED_COMMANDS


@contextlib.asynccontextmanager
async def python_bridge(watch: FakeWatch, public_key, auth_seconds: float):
    busy, writers = [False], set()

    async def frame(reader):
        length, = struct.unpack(">H", await reader.readexactly(2))
        if not 1 <= length <= 530:
            raise ValueError("frame length")
        data = await reader.readexactly(length)
        return data[0], data[1:]

    async def session(reader, writer):
        def send(kind, body=b""):
            writer.write(blegatt.bridge_frame(kind, body))

        def notify(uuid, data):
            send(blegatt.NOTIFY, blegatt.UUID(uuid).bytes + data)

        async def lose():
            await watch.lost.wait()
            send(blegatt.LOST)
            writer.close()

        loss = asyncio.create_task(lose())
        try:
            send(blegatt.READY)
            while True:
                kind, body = await frame(reader)
                result = b"\x00"
                if kind == blegatt.CONNECT and not body:
                    result += struct.pack(">H", MTU)
                elif kind == blegatt.SUBSCRIBE and len(body) == 16:
                    uuid = str(blegatt.UUID(bytes=body))
                    if uuid in (link.CMD_N, link.DATA_N):
                        await watch.subscribe(uuid, lambda data, uuid=uuid: notify(uuid, data))
                    else:
                        result = b"\x01refused by the allow-list"
                elif kind == blegatt.WRITE and 17 <= len(body) <= 529 and body[16] in (0, 1):
                    uuid = str(blegatt.UUID(bytes=body[:16]))
                    if allowed_write(uuid, body[17:]):
                        await watch.write(uuid, body[17:], bool(body[16]))
                    else:
                        result = b"\x01refused by the allow-list"
                elif kind == blegatt.SCAN and not body:
                    send(blegatt.RESULT, result)
                    if watch.scan:
                        send(blegatt.SCANNED, watch.scan)
                    continue
                else:
                    raise ValueError("malformed")
                if watch.lost.is_set():
                    return
                send(blegatt.RESULT, result)
        finally:
            loss.cancel()

    async def serve(reader, writer):
        writers.add(writer)
        try:
            challenge = os.urandom(32)
            writer.write(blegatt.bridge_frame(blegatt.CHALLENGE, challenge))
            async with asyncio.timeout(auth_seconds):
                kind, signature = await frame(reader)
            if kind != blegatt.AUTH:
                return
            DSS.new(public_key, "fips-186-3", encoding="der").verify(
                SHA256.new(blegatt.BRIDGE_LABEL + challenge), signature)
            if busy[0]:
                writer.write(blegatt.bridge_frame(blegatt.BUSY))
                return
            busy[0] = True
            try:
                await session(reader, writer)
            finally:
                busy[0] = False
        except (ValueError, TimeoutError, ConnectionError, asyncio.IncompleteReadError):
            pass
        finally:
            writer.close()

    server = await asyncio.start_server(serve, "127.0.0.1", 0)
    try:
        yield server.sockets[0].getsockname()[1]
    finally:
        for writer in writers:
            writer.close()
        server.close()
        await server.wait_closed()


@contextlib.asynccontextmanager
async def jvm_bridge(classes: str, key_der_path, watch: FakeWatch, auth_seconds: float):
    java = os.path.join(os.environ.get("JAVA_HOME", os.path.expanduser("~/.local/opt/jdk-17.0.20.1+1")), "bin/java")
    process = await asyncio.create_subprocess_exec(
        java, "-cp", classes, "dev.openform.watchbridge.JvmBridge", str(key_der_path), str(int(auth_seconds * 1000)),
        stdin=asyncio.subprocess.PIPE, stdout=asyncio.subprocess.PIPE, limit=1 << 16)

    def say(line):
        process.stdin.write(line.encode() + b"\n")

    async def lose():
        await watch.lost.wait()
        say("lost")

    async def operations():
        while line := await process.stdout.readline():
            words = line.decode().split()
            if words[0] == "scanning":
                if watch.scan:
                    say(f"scan {watch.scan.hex()}")
            elif words[0] == "connect":
                say(f"ok {MTU}")
            elif words[0] == "subscribe":
                await watch.subscribe(words[1], lambda data, uuid=words[1]: say(f"notify {uuid} {data.hex()}"))
                say("ok")
            else:
                await watch.write(words[1], bytes.fromhex(words[3]), words[2] == "1")
                if not watch.lost.is_set():
                    say("ok")

    tasks = []
    try:
        port = int((await asyncio.wait_for(process.stdout.readline(), 20)).split()[1])
        tasks = [asyncio.create_task(operations()), asyncio.create_task(lose())]
        yield port
    finally:
        for task in tasks:
            task.cancel()
        process.kill()
        await process.wait()
