import asyncio
from contextlib import asynccontextmanager
from pathlib import Path
import struct
from uuid import UUID

from bleak import BleakClient, BleakScanner
from Crypto.Hash import SHA256
from Crypto.PublicKey import ECC
from Crypto.Signature import DSS

NAME = "CMF Watch Pro 2"
ATT_OVERHEAD = 3

BRIDGE_KEY_FILE = "~/.config/openform/watchbridge.pem"
BRIDGE_LABEL = b"openform-watch-bridge-v1"
BRIDGE_TIMEOUT = 60.0
CHALLENGE, AUTH, READY, BUSY = 0x01, 0x02, 0x03, 0x04
CONNECT, SUBSCRIBE, WRITE, SCAN = 0x10, 0x11, 0x12, 0x13
RESULT, NOTIFY, LOST, SCANNED = 0x20, 0x21, 0x22, 0x23


def looks_like_cmf(name: str | None) -> bool:
    return bool(name) and "cmf" in name.lower()


class Gatt:
    """Same interface as h4.Gatt: write(uuid, data, response) and subscribe(uuid, callback)."""

    def __init__(self, client):
        self.client = client

    async def write(self, uuid: str, data: bytes, response: bool = True) -> None:
        # A frame longer than MTU-3 must go as a write with response: the OS then does an ATT long write
        # (Prepare/Execute) and the watch reassembles it. Split write commands do not work (emulator probe).
        if len(data) > self.client.mtu_size - ATT_OVERHEAD:
            response = True
        await self.client.write_gatt_char(uuid, data, response=response)

    async def subscribe(self, uuid: str, callback) -> None:
        # bleak picks notify or indicate from the characteristic's properties
        await self.client.start_notify(uuid, lambda _sender, data: callback(bytes(data)))


async def scan(timeout: float = 5.0):
    found = await BleakScanner.discover(timeout=timeout, return_adv=True)
    return [(d.name or adv.local_name, adv.rssi, d.address) for d, adv in found.values()
            if looks_like_cmf(d.name or adv.local_name)]


@asynccontextmanager
async def gatt_over_ble(address: str | None, name: str = NAME, timeout: float = 20.0):
    target = address
    if target is None:
        target = await BleakScanner.find_device_by_filter(
            lambda d, adv: (d.name or adv.local_name or "").lower() == name.lower(), timeout=timeout)
        if target is None:
            raise ConnectionError(f"no advertisement named {name!r}")
    async with BleakClient(target, timeout=timeout) as client:
        yield Gatt(client)


class BridgeError(ConnectionError):
    pass


def bridge_frame(kind: int, body: bytes = b"") -> bytes:
    return struct.pack(">HB", len(body) + 1, kind) + body


async def read_bridge_frame(reader) -> tuple[int, bytes]:
    try:
        length, = struct.unpack(">H", await reader.readexactly(2))
        frame = await reader.readexactly(length)
    except (asyncio.IncompleteReadError, ConnectionError) as error:
        raise BridgeError("the Watch Bridge closed the connection") from error
    if not frame:
        raise BridgeError("empty frame from the Watch Bridge")
    return frame[0], frame[1:]


class BridgeGatt:
    def __init__(self, reader, writer):
        self.reader, self.writer = reader, writer
        self.client = self
        self.mtu_size = 23
        self.callbacks = {}
        self.lock = asyncio.Lock()
        self.results = asyncio.Queue()
        self.scans = asyncio.Queue()
        self.failure = None
        self.pump = asyncio.create_task(self._pump())

    async def _pump(self):
        try:
            while True:
                kind, body = await read_bridge_frame(self.reader)
                if kind == RESULT and body:
                    self.results.put_nowait(body)
                elif kind == NOTIFY and len(body) >= 16:
                    callback = self.callbacks.get(str(UUID(bytes=body[:16])))
                    if callback:
                        callback(body[16:])
                elif kind == SCANNED and len(body) == 16:
                    self.scans.put_nowait(body)
                elif kind == LOST:
                    raise BridgeError("the phone lost its link to the watch")
                else:
                    raise BridgeError(f"unexpected frame {kind:#04x} from the Watch Bridge")
        except BridgeError as error:
            self.failure = error
            self.results.put_nowait(None)
            self.scans.put_nowait(None)

    async def scan_watch(self) -> bytes:
        """The secret in the watch's code, once the person has scanned it with the phone."""
        await self.request(SCAN)
        secret = await self.scans.get()
        if secret is None:
            raise self.failure
        return secret

    async def request(self, kind: int, body: bytes = b"") -> bytes:
        async with self.lock:
            if self.failure:
                raise self.failure
            self.writer.write(bridge_frame(kind, body))
            try:
                async with asyncio.timeout(BRIDGE_TIMEOUT):
                    await self.writer.drain()
                    result = await self.results.get()
            except (TimeoutError, ConnectionError, asyncio.CancelledError) as error:
                self.failure = BridgeError("a request to the Watch Bridge was not answered")
                if isinstance(error, asyncio.CancelledError):
                    raise
                raise self.failure from error
            if result is None:
                raise self.failure
            if result[0]:
                raise BridgeError(f"Watch Bridge: {result[1:].decode(errors='replace')}")
            return result[1:]

    async def write(self, uuid: str, data: bytes, response: bool = True) -> None:
        if len(data) > self.mtu_size - ATT_OVERHEAD:
            response = True
        await self.request(WRITE, UUID(uuid).bytes + bytes([response]) + data)

    async def subscribe(self, uuid: str, callback) -> None:
        self.callbacks[str(UUID(uuid))] = callback
        await self.request(SUBSCRIBE, UUID(uuid).bytes)


@asynccontextmanager
async def gatt_over_bridge(host: str, port: int, key_file=BRIDGE_KEY_FILE, timeout: float = 20.0):
    key = ECC.import_key(Path(key_file).expanduser().read_text())
    async with asyncio.timeout(timeout):
        reader, writer = await asyncio.open_connection(host, port)
    gatt = None
    try:
        async with asyncio.timeout(timeout):
            kind, challenge = await read_bridge_frame(reader)
            if kind != CHALLENGE or len(challenge) != 32:
                raise BridgeError("that port is not a Watch Bridge")
            signer = DSS.new(key, "fips-186-3", encoding="der")
            writer.write(bridge_frame(AUTH, signer.sign(SHA256.new(BRIDGE_LABEL + challenge))))
            try:
                kind, _ = await read_bridge_frame(reader)
            except BridgeError as error:
                raise BridgeError("the Watch Bridge refused the key") from error
        if kind == BUSY:
            raise BridgeError("the Watch Bridge already has a client")
        if kind != READY:
            raise BridgeError(f"unexpected frame {kind:#04x} from the Watch Bridge")
        gatt = BridgeGatt(reader, writer)
        gatt.mtu_size, = struct.unpack(">H", await gatt.request(CONNECT))
        yield gatt
    finally:
        if gatt:
            gatt.pump.cancel()
        writer.close()
