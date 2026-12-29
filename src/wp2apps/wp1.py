"""Watch Pro 1 (D395 / ATS3085C / 11.0.0.57) AOTA packager and wireless BLE host client.

Clean-room MIT implementation:
  - AOTA container build/extract/verify for uncompressed nested WP1 firmware images, preserving
    all stock resource partitions and the trailing 1,242,696-byte AGPS region.
  - Host BLE protocol client for fw/wp1-stub v3 custom opcodes (0x90A0..=0x90A5) over 0000fff2/fff1.
"""

from __future__ import annotations

from collections.abc import Iterator
from dataclasses import dataclass
import hashlib
import re
import struct
import zlib

from . import firmware, link, package

# --- WP1 AOTA container constants ---
AOTA_MAGIC = b"AOTA"
AOTA_HDR_SIZE = 0x400
AOTA_DIR_OFF = 0x200
AOTA_ENTRY = struct.Struct("<16sIIII")
AOTA_ALIGN = 0x200
WP1_STOCK_OTA_SHA256 = "0ae464afecb3aa125724b2dfa37fa4a93aa8fc54c06b7be313024d713523362f"

# --- WP1 BLE custom channel constants (fw/wp1-stub/src/ble.rs) ---
CMD_INFO = 0x90A0
CMD_PUSH = 0x90A1
CMD_DELETE = 0x90A2
CMD_MOTOR = 0x90A3
CMD_OPEN = 0x90A4
CMD_MSG = 0x90A5

SLOT_LOADER = 0xFF
SLOT_CLEAR_GUARDS = 0xFE
SLOT_SAFE_MODE = 0xFD
SLOT_CORE = 0xFC
MAX_CHUNK = 240
MSG_MAGIC = b"WP1M"
MSG_SLOT_INFO = 0x04
MSG_HEALTH = 0x05
PUSH_HEADER = struct.Struct("<BBI")

INFO_STRUCT = struct.Struct("<4sBBBBHBBHBBfffBBH")
SLOT_STRUCT = struct.Struct("<BBBBI24s")
HEALTH_STRUCT = struct.Struct("<BBBBIIIB")


@dataclass(frozen=True)
class AotaEntry:
    name: str
    offset: int
    size: int
    reserved: int
    crc32: int


@dataclass(frozen=True)
class Wp1App:
    slot: int
    name: str
    image_bytes: int


@dataclass(frozen=True)
class Wp1Health:
    core_version: int
    drawer_open: bool
    drawer_resident: bool
    last_open_ms: int
    changes: int
    ui_stack_free: int
    drawer_waiting: bool
    core_waiting: bool


@dataclass(frozen=True)
class Wp1Info:
    abi_major: int
    abi_minor: int
    battery_percent: int
    charging: bool
    battery_mv: int
    hr_enabled: bool
    loader_present: bool
    slot_mask: int
    accel_xyz: tuple[float, float, float]
    hr_bpm: int
    hr_valid: int
    flags: int = 0

    @property
    def installed_slots(self) -> list[int]:
        return [i for i in range(16) if (self.slot_mask >> i) & 1]

    @property
    def auth_required(self) -> bool:
        return bool(self.flags & 1)

    @property
    def core_present(self) -> bool:
        return bool(self.flags & 2)

    @property
    def safe_mode(self) -> bool:
        return bool(self.flags & 4)


def _align_up(value: int, step: int = AOTA_ALIGN) -> int:
    return (value + step - 1) & ~(step - 1)


def parse_aota(data: bytes) -> tuple[bytes, int, int, list[AotaEntry]]:
    """Parses an AOTA container and validates header, data, and per-entry CRC32 checksums."""
    if len(data) < AOTA_HDR_SIZE or data[:4] != AOTA_MAGIC:
        raise ValueError("not an AOTA image")
    hdr_crc, _ver, hdr_size, count, _r0, dir_off, data_off, data_end, data_crc = struct.unpack_from(
        "<IHHHHHHII", data, 4
    )
    if hdr_size != AOTA_HDR_SIZE or dir_off != AOTA_DIR_OFF or data_off < AOTA_HDR_SIZE:
        raise ValueError(f"unexpected AOTA header geometry ({hdr_size:#x}, {dir_off:#x}, {data_off:#x})")
    if data_end > len(data) or data_end < data_off:
        raise ValueError(f"AOTA data_end {data_end:#x} out of bounds ({len(data):#x})")
    if zlib.crc32(data[8:AOTA_HDR_SIZE]) != hdr_crc:
        raise ValueError("AOTA header CRC32 mismatch")
    if zlib.crc32(data[data_off:data_end]) != data_crc:
        raise ValueError("AOTA data CRC32 mismatch")

    entries: list[AotaEntry] = []
    for i in range(count):
        raw_name, off, size, res, crc = AOTA_ENTRY.unpack_from(data, dir_off + i * AOTA_ENTRY.size)
        name = raw_name.split(b"\x00", 1)[0].decode("ascii")
        if off < data_off or off + size > data_end:
            raise ValueError(f"AOTA entry {name!r} out of bounds")
        if zlib.crc32(data[off:off + size]) != crc:
            raise ValueError(f"AOTA entry {name!r} CRC32 mismatch")
        entries.append(AotaEntry(name, off, size, res, crc))
    return bytes(data[:AOTA_HDR_SIZE]), data_off, data_end, entries


def _pack_aota(template_hdr: bytes, items: list[tuple[str, bytes, int]], *, second_offset: int | None = None) -> bytes:
    """Packs an AOTA container from a stock 0x400-byte header template and (name, payload, reserved) tuples."""
    hdr = bytearray(template_hdr)
    data_off = struct.unpack_from("<H", hdr, 0x12)[0]
    out = bytearray(hdr)
    if len(out) < data_off:
        out += bytes(data_off - len(out))

    # Clear directory area before writing fresh entries.
    out[AOTA_DIR_OFF:AOTA_HDR_SIZE] = bytes(AOTA_HDR_SIZE - AOTA_DIR_OFF)
    struct.pack_into("<H", out, 0x0C, len(items))

    for idx, (name, payload, reserved) in enumerate(items):
        if idx == 1 and second_offset is not None and len(out) < second_offset:
            out += bytes(second_offset - len(out))
        else:
            pad = _align_up(len(out)) - len(out)
            if pad:
                out += bytes(pad)
        off = len(out)
        out += payload
        crc = zlib.crc32(payload)
        encoded = name.encode("ascii")
        if len(encoded) > 16:
            raise ValueError(f"AOTA entry name too long: {name!r}")
        AOTA_ENTRY.pack_into(
            out,
            AOTA_DIR_OFF + idx * AOTA_ENTRY.size,
            encoded.ljust(16, b"\x00"),
            off,
            len(payload),
            reserved,
            crc,
        )

    pad_end = _align_up(len(out)) - len(out)
    if pad_end:
        out += bytes(pad_end)
    data_end = len(out)
    struct.pack_into("<I", out, 0x14, data_end)
    struct.pack_into("<I", out, 0x18, zlib.crc32(out[data_off:data_end]))
    struct.pack_into("<I", out, 0x04, zlib.crc32(out[8:AOTA_HDR_SIZE]))
    return bytes(out)


def _xml_set(xml: str, file_name: str | None = None, **fields: int) -> str:
    """Updates `<tag>0x...</tag>` values in WP1 ota.xml (matching stock hex formatting)."""
    if file_name is not None:
        blocks = [
            m for m in re.finditer(r"<partition>.*?</partition>", xml, re.S)
            if f"<file_name>{file_name}</file_name>" in m.group()
        ]
        if len(blocks) != 1:
            raise ValueError(f"ota.xml has {len(blocks)} partition(s) named {file_name!r}")
        a, b = blocks[0].span()
        return xml[:a] + _xml_set(xml[a:b], **fields) + xml[b:]
    for tag, value in fields.items():
        xml, n = re.subn(rf"<{tag}>[^<]*</{tag}>", f"<{tag}>{value:#x}</{tag}>", xml)
        if n != 1:
            raise ValueError(f"ota.xml has {n} <{tag}> tags")
    return xml


def extract_app_wp1(ota_bytes: bytes) -> bytes:
    """Extracts and CRC-verifies nested app.bin from a WP1 AOTA image."""
    _, _, _, outer_entries = parse_aota(ota_bytes)
    temp_e = next((e for e in outer_entries if e.name == "TEMP.bin"), None)
    if temp_e is None:
        raise ValueError("WP1 AOTA missing TEMP.bin")
    temp_bytes = ota_bytes[temp_e.offset:temp_e.offset + temp_e.size]
    _, _, _, inner_entries = parse_aota(temp_bytes)
    app_e = next((e for e in inner_entries if e.name == "app.bin"), None)
    if app_e is None:
        raise ValueError("WP1 TEMP.bin missing app.bin")
    return temp_bytes[app_e.offset:app_e.offset + app_e.size]


def verify_aota_wp1(ota_bytes: bytes) -> dict[str, object]:
    """Verifies outer AOTA, nested TEMP.bin AOTA, XML checksums, ACTH app.bin, and AGPS trailer."""
    _, _, data_end, outer_entries = parse_aota(ota_bytes)
    outer_map = {e.name: e for e in outer_entries}
    outer_xml = ota_bytes[outer_map["ota.xml"].offset:outer_map["ota.xml"].offset + outer_map["ota.xml"].size].decode()
    temp_e = outer_map["TEMP.bin"]
    temp_bytes = ota_bytes[temp_e.offset:temp_e.offset + temp_e.size]
    _, _, _, inner_entries = parse_aota(temp_bytes)
    inner_map = {e.name: e for e in inner_entries}
    inner_xml = temp_bytes[inner_map["ota.xml"].offset:inner_map["ota.xml"].offset + inner_map["ota.xml"].size].decode()
    app_e = inner_map["app.bin"]
    app_bytes = temp_bytes[app_e.offset:app_e.offset + app_e.size]
    firmware.check_acth(app_bytes, max_len=firmware.WP1_NOR_APP_SIZE)

    # Confirm XML checksum & file_size match actual payloads for TEMP.bin and app.bin.
    for xml_text, name, payload in ((outer_xml, "TEMP.bin", temp_bytes), (inner_xml, "app.bin", app_bytes)):
        m = re.search(
            rf"<partition>(?:(?!</partition>).)*<file_name>{re.escape(name)}</file_name>.*?</partition>",
            xml_text,
            re.S,
        )
        if not m:
            raise ValueError(f"ota.xml missing partition block for {name}")
        sz_m = re.search(r"<file_size>([^<]+)</file_size>", m.group())
        crc_m = re.search(r"<checksum>([^<]+)</checksum>", m.group())
        if not sz_m or not crc_m:
            raise ValueError(f"ota.xml incomplete metadata for {name}")
        if int(sz_m.group(1), 0) != len(payload):
            raise ValueError(f"ota.xml file_size mismatch for {name}")
        if int(crc_m.group(1), 0) != zlib.crc32(payload):
            raise ValueError(f"ota.xml checksum mismatch for {name}")

    agps_bytes = len(ota_bytes) - data_end
    return {
        "outer_entries": [e.name for e in outer_entries],
        "inner_entries": [e.name for e in inner_entries],
        "temp_size": len(temp_bytes),
        "app_size": len(app_bytes),
        "app_sha256": hashlib.sha256(app_bytes).hexdigest(),
        "agps_bytes": agps_bytes,
        "total_bytes": len(ota_bytes),
    }


def build_aota_wp1(
    stock_ota: bytes,
    app_bytes: bytes,
    *,
    version_code: int | None = None,
    temp_only: bool = False,
) -> bytes:
    """Rebuilds a WP1 11.0.0.57 AOTA image with `app_bytes`, updating nested XML/CRCs and preserving AGPS."""
    firmware.check_acth(app_bytes, max_len=firmware.WP1_NOR_APP_SIZE)
    outer_hdr, _, outer_data_end, outer_entries = parse_aota(stock_ota)
    agps_trailer = stock_ota[outer_data_end:]
    outer_map = {e.name: e for e in outer_entries}

    # Rebuild inner TEMP.bin (uncompressed AOTA: ota.xml, app.bin, sdfs.bin).
    temp_e = outer_map["TEMP.bin"]
    temp_stock = stock_ota[temp_e.offset:temp_e.offset + temp_e.size]
    inner_hdr, _, _, inner_entries = parse_aota(temp_stock)
    inner_items: list[tuple[str, bytes, int]] = []
    inner_second_off = inner_entries[1].offset if len(inner_entries) > 1 else None
    for e in inner_entries:
        if e.name == "ota.xml":
            xml = temp_stock[e.offset:e.offset + e.size].decode("utf-8")
            xml = _xml_set(xml, "app.bin", file_size=len(app_bytes), checksum=zlib.crc32(app_bytes))
            if version_code is not None:
                xml = _xml_set(xml, version_code=version_code)
            inner_items.append((e.name, xml.encode("utf-8"), e.reserved))
        elif e.name == "app.bin":
            inner_items.append((e.name, app_bytes, e.reserved))
        else:
            inner_items.append((e.name, temp_stock[e.offset:e.offset + e.size], e.reserved))
    new_temp = _pack_aota(inner_hdr, inner_items, second_offset=inner_second_off)

    # Rebuild outer AOTA.
    outer_second_off = outer_entries[1].offset if len(outer_entries) > 1 else None
    outer_items: list[tuple[str, bytes, int]] = []
    for e in outer_entries:
        if e.name == "ota.xml":
            xml = stock_ota[e.offset:e.offset + e.size].decode("utf-8")
            xml = _xml_set(xml, "TEMP.bin", file_size=len(new_temp), checksum=zlib.crc32(new_temp))
            if version_code is not None:
                xml = _xml_set(xml, version_code=version_code)
            if temp_only:
                xml = firmware.ota_xml_only(xml, "TEMP.bin")
            outer_items.append((e.name, xml.encode("utf-8"), e.reserved))
        elif e.name == "TEMP.bin":
            outer_items.append((e.name, new_temp, e.reserved))
        elif not temp_only:
            outer_items.append((e.name, stock_ota[e.offset:e.offset + e.size], e.reserved))

    rebuilt = _pack_aota(outer_hdr, outer_items, second_offset=outer_second_off)
    if not temp_only:
        rebuilt += agps_trailer
    verify_aota_wp1(rebuilt)
    return rebuilt


# Critical stock recovery/OTA/power/settings views whose 24-byte descriptors must stay 100% untouched in flash.
CRITICAL_RECOVERY_VIEWS = (
    (0x000F, "ota_view"),
    (0x0072, "ota_success_view"),
    (0x0073, "ota_fail_view_"),
    (0x001C, "power_view"),
    (0x001D, "power_restart_view"),
    (0x001E, "poweroff_view"),
    (0x002F, "welcome_view"),
    (0x0031, "watch_setlist"),
    (0x008A, "pair_prompt_view"),
)


def build_stock_revert_aota_wp1(stock_ota: bytes, *, version_code: int = 0x100FF) -> bytes:
    """Builds a 100% unmodified stock 11.0.0.57 AOTA with bumped version_code for BLE rollback."""
    if hashlib.sha256(stock_ota).hexdigest() != WP1_STOCK_OTA_SHA256:
        raise ValueError("stock_ota SHA-256 does not match verified D395 11.0.0.57 archive")
    if version_code <= 0x10000:
        raise ValueError("revert version_code must exceed stock 0x10000")
    stock_app = extract_app_wp1(stock_ota)
    return build_aota_wp1(stock_ota, stock_app, version_code=version_code)


def audit_aota_wp1(ota_bytes: bytes, stock_ota: bytes) -> dict[str, object]:
    """Runs strict anti-brick safety checks comparing a candidate WP1 AOTA against verified stock 11.0.0.57."""
    if hashlib.sha256(stock_ota).hexdigest() != WP1_STOCK_OTA_SHA256:
        raise ValueError("stock_ota SHA-256 mismatch")

    info = verify_aota_wp1(ota_bytes)
    _, _, stock_data_end, stock_outer = parse_aota(stock_ota)
    _, _, cand_data_end, cand_outer = parse_aota(ota_bytes)
    stock_map = {e.name: e for e in stock_outer}
    cand_map = {e.name: e for e in cand_outer}

    # 1. All stock resource partitions + AGPS trailer must be byte-for-byte identical.
    for part in ("res.bin", "fonts.bin", "res_b.bin", "sdfs_k.bin"):
        if part not in cand_map:
            raise ValueError(f"candidate AOTA missing stock resource partition {part}")
        s_raw = stock_ota[stock_map[part].offset:stock_map[part].offset + stock_map[part].size]
        c_raw = ota_bytes[cand_map[part].offset:cand_map[part].offset + cand_map[part].size]
        if s_raw != c_raw:
            raise ValueError(f"resource partition {part} differs from stock 11.0.0.57")
    if ota_bytes[cand_data_end:] != stock_ota[stock_data_end:]:
        raise ValueError("AGPS trailer differs from stock 11.0.0.57")

    # 2. Inner sdfs.bin must be byte-for-byte identical.
    s_temp = stock_ota[stock_map["TEMP.bin"].offset:stock_map["TEMP.bin"].offset + stock_map["TEMP.bin"].size]
    c_temp = ota_bytes[cand_map["TEMP.bin"].offset:cand_map["TEMP.bin"].offset + cand_map["TEMP.bin"].size]
    _, _, _, s_inner = parse_aota(s_temp)
    _, _, _, c_inner = parse_aota(c_temp)
    s_imap = {e.name: e for e in s_inner}
    c_imap = {e.name: e for e in c_inner}
    s_sdfs = s_temp[s_imap["sdfs.bin"].offset:s_imap["sdfs.bin"].offset + s_imap["sdfs.bin"].size]
    c_sdfs = c_temp[c_imap["sdfs.bin"].offset:c_imap["sdfs.bin"].offset + c_imap["sdfs.bin"].size]
    if s_sdfs != c_sdfs:
        raise ValueError("nested sdfs.bin differs from stock 11.0.0.57")

    # 3. Reset vector & Cortex-M4 vector table (0x200..0x340, 80 entries) must be byte-for-byte identical.
    stock_app = extract_app_wp1(stock_ota)
    cand_app = extract_app_wp1(ota_bytes)
    if cand_app[0x200:firmware.WP1_STUB_OFFSET] != stock_app[0x200:firmware.WP1_STUB_OFFSET]:
        raise ValueError("Cortex-M4 vector table (0x200..0x340) modified")

    # 4. Enforce exact stock sizes (app.bin == 0x19B880, TEMP.bin == 0x1A4200, data_end == 0xBA4200)
    #    so D395 physical fw0_temp and fw0_sys partition size checks pass with zero growth.
    if len(cand_app) != len(stock_app):
        raise ValueError(f"app.bin size {len(cand_app):#x} != stock {len(stock_app):#x}")
    if len(c_temp) != len(s_temp):
        raise ValueError(f"TEMP.bin size {len(c_temp):#x} != stock {len(s_temp):#x}")
    if cand_data_end != stock_data_end or len(ota_bytes) != len(stock_ota):
        raise ValueError(f"outer AOTA size/data_end differs from stock ({len(ota_bytes)} vs {len(stock_ota)})")

    is_stock_revert = cand_app == stock_app
    changed_stock_bytes = 0
    if not is_stock_revert:
        # Stub must live strictly inside the 0x340..0x1000 0xFF alignment cave.
        cave_end = firmware.WP1_STUB_OFFSET + firmware.WP1_STUB_MAX
        if cand_app[firmware.WP1_STUB_OFFSET:firmware.WP1_STUB_OFFSET + 4] != b"WP1S":
            raise ValueError("missing WP1S stub header at 0x10000340")
        stub_ver = struct.unpack_from("<I", cand_app, firmware.WP1_STUB_OFFSET + 4)[0]

        # Only the exact allowlisted sites outside [0x000..0x200) ACTH header and [0x340..0x1000) cave may differ.
        longview_off = firmware.WP1_TEST_LONGVIEW_REC - firmware.APP_VBASE
        ble_off = firmware.WP1_BLE_CALL - firmware.APP_VBASE
        allowed_offsets = (
            set(range(longview_off, longview_off + firmware.VIEW_RECORD.size))
            | set(range(ble_off, ble_off + 4))
        )
        if stub_ver >= 4:
            for rec_va, _ in firmware.WP1_SURFACE_VIEWS:
                off = (rec_va - firmware.APP_VBASE) + 4
                allowed_offsets.update(range(off, off + 4))
            for va in (
                firmware.WP1_BOOT_CALL,
                firmware.WP1_MSG_CALL,
                firmware.WP1_KEY_CALL,
                firmware.WP1_KEY_CB_LIT,
                firmware.WP1_KEY_WL_SLOT,
            ):
                off = va - firmware.APP_VBASE
                allowed_offsets.update(range(off, off + 4))
            for va in (firmware.WP1_AT_GETSECRET_BR, firmware.WP1_AT_SETSECRET_BR):
                off = va - firmware.APP_VBASE
                allowed_offsets.update(range(off, off + 2))
        else:
            applist_proc_off = (firmware.WP1_APPLIST_VIEW_REC - firmware.APP_VBASE) + 4
            allowed_offsets.update(range(applist_proc_off, applist_proc_off + 4))
        unexpected = [
            off for off in range(cave_end, len(stock_app))
            if cand_app[off] != stock_app[off] and off not in allowed_offsets
        ]
        if unexpected:
            raise ValueError(f"unexpected stock byte changes outside cave/allowlist: {[hex(x) for x in unexpected[:16]]}")
        changed_stock_bytes = sum(1 for off in allowed_offsets if cand_app[off] != stock_app[off])

        # 5. Verify ui_view_create boundary literals and all critical OTA/clock/settings views stay untouched.
        for lit in firmware.WP1_VIEW_START_LITERALS + firmware.WP1_VIEW_END_LITERALS:
            lo = lit - firmware.APP_VBASE
            if cand_app[lo:lo + 4] != stock_app[lo:lo + 4]:
                raise ValueError(f"ui_view_create literal {lit:#x} modified")
        stock_records: dict[int, bytes] = {}
        cand_records: dict[int, bytes] = {}
        for off in range(firmware.WP1_VIEW_TABLE - firmware.APP_VBASE, firmware.WP1_VIEW_TABLE_END - firmware.APP_VBASE, firmware.VIEW_RECORD.size):
            srec = stock_app[off:off + firmware.VIEW_RECORD.size]
            crec = cand_app[off:off + firmware.VIEW_RECORD.size]
            stock_records[struct.unpack_from("<H", srec, 16)[0]] = srec
            cand_records[struct.unpack_from("<H", crec, 16)[0]] = crec
        for vid, label in CRITICAL_RECOVERY_VIEWS:
            if cand_records.get(vid) != stock_records.get(vid):
                raise ValueError(f"critical recovery view {label} ({vid:#06x}) altered in view table")
        if firmware.WP1_VIEW_ID not in cand_records:
            raise ValueError(f"custom view {firmware.WP1_VIEW_ID:#06x} missing from view table")

    outer_xml = ota_bytes[cand_map["ota.xml"].offset:cand_map["ota.xml"].offset + cand_map["ota.xml"].size].decode()
    vm = re.search(r"<version_code>([^<]+)</version_code>", outer_xml)
    version_code = int(vm.group(1), 0) if vm else 0

    return {
        **info,
        "safe_audit_passed": True,
        "mode": "stock_revert" if is_stock_revert else "wp1_stub_patched",
        "version_code": f"{version_code:#x}",
        "exact_stock_size": True,
        "changed_stock_bytes": changed_stock_bytes,
        "critical_views_intact": [name for _, name in CRITICAL_RECOVERY_VIEWS],
        "resources_and_agps_identical_to_stock": True,
    }


# --- WP1 BLE wire protocol & host client ---


def frame_wp1(cmd_id: int, payload: bytes = b"", seq: int = 1) -> bytes:
    """Encodes an 11-byte 0xF5 big-endian WP1 BLE frame for fw/wp1-stub v3 (0x90A0..=0x90A4)."""
    return link.HEADER.pack(link.HEAD, len(payload), link.SYSTEM, seq, 1, cmd_id) + payload


def parse_info(raw: bytes) -> Wp1Info:
    """Decodes the 32-byte WP1B reply from CMD_INFO (0x90A0)."""
    if len(raw) < INFO_STRUCT.size:
        raise ValueError(f"WP1 INFO reply too short ({len(raw)} bytes)")
    (
        magic,
        abi_maj,
        abi_min,
        bat_pct,
        chg,
        bat_mv,
        hr_on,
        loader_ok,
        slot_mask,
        _r0,
        _r1,
        ax,
        ay,
        az,
        hr_bpm,
        _r2,
        hr_valid,
    ) = INFO_STRUCT.unpack_from(raw)
    if magic != b"WP1B":
        raise ValueError(f"unexpected WP1 INFO magic {magic!r}")
    return Wp1Info(
        abi_major=abi_maj,
        abi_minor=abi_min,
        battery_percent=bat_pct,
        charging=bool(chg),
        battery_mv=bat_mv,
        hr_enabled=bool(hr_on),
        loader_present=bool(loader_ok),
        slot_mask=slot_mask,
        accel_xyz=(ax, ay, az),
        hr_bpm=hr_bpm,
        hr_valid=hr_valid,
        flags=_r0,
    )


def parse_app(raw: bytes) -> Wp1App | None:
    slot, present, _, _, size, name = SLOT_STRUCT.unpack_from(raw)
    return Wp1App(slot, name.split(b"\0")[0].decode("utf-8", "replace"), size) if present else None


def parse_health(raw: bytes) -> Wp1Health:
    kind, version, opened, resident, ms, changes, stack, waiting = HEALTH_STRUCT.unpack_from(raw)
    if kind != MSG_HEALTH:
        raise ValueError(f"unexpected WP1 health reply {raw!r}")
    return Wp1Health(version, bool(opened), bool(resident), ms, changes, stack, bool(waiting & 1), bool(waiting & 2))


def parse_status(raw: bytes) -> int:
    """Decodes the 4-byte 'WP1' + i8 status reply from CMD_PUSH / CMD_DELETE / CMD_MOTOR / CMD_OPEN."""
    if len(raw) < 4 or raw[:3] != b"WP1":
        raise ValueError(f"unexpected WP1 status reply {raw!r}")
    status = struct.unpack_from("<b", raw, 3)[0]
    if status != 0:
        raise Wp1StatusError(status)
    return status


def build_push_chunks(slot: int, data: bytes, chunk_size: int = MAX_CHUNK) -> Iterator[bytes]:
    """Splits a package into CMD_PUSH payloads: [slot, flags, u32 offset_le, data...]."""
    if slot not in (SLOT_LOADER, SLOT_CORE) and not 0 <= slot < 16:
        raise ValueError(f"invalid WP1 slot {slot:#x}")
    if not 1 <= chunk_size <= MAX_CHUNK:
        raise ValueError(f"chunk_size must be 1..{MAX_CHUNK}")
    if not data:
        yield struct.pack("<BBI", slot, 3, 0)
        return
    total = len(data)
    for off in range(0, total, chunk_size):
        chunk = data[off:off + chunk_size]
        flags = 0
        if off == 0:
            flags |= 1  # truncate/start
        if off + len(chunk) >= total:
            flags |= 2  # fs_sync on final chunk
        yield struct.pack("<BBI", slot, flags, off) + chunk


class Wp1StatusError(ValueError):
    """The watch answered a command with a negative status (`status`, an errno)."""

    def __init__(self, status: int):
        super().__init__(f"WP1 watch returned error status {status}")
        self.status = status


class Wp1BleClient:
    """Async BLE client for WP1 stub v3 over stock GATT 0000fff2 (write) / 0000fff1 (notify).

    The stub echoes a request's sequence number. Replies are matched by it, not only by command: BlueZ can
    deliver every notification twice, and a copy taken for the next chunk's answer lets CMD_PUSH run ahead of
    the watch's flash writes. Frames with sequence 0 are unsolicited (`Wp1Api::msg_stream`) and go to `events`.
    """

    def __init__(self, gatt):
        self.gatt = gatt
        self.replies = None
        self.events = None
        self.chunk_size = MAX_CHUNK
        self._buf = b""
        self._seq = 0
        self._session_key: bytes | None = None
        self._encrypt_cmd: bool = False
        self._info_probed: bool = False

    async def attach(self) -> None:
        import asyncio
        self.replies = asyncio.Queue()
        self.events = asyncio.Queue()
        client = getattr(self.gatt, "client", None)
        # bleak reports the default 23 on BlueZ until the MTU is asked for
        acquire = getattr(getattr(client, "_backend", None), "_acquire_mtu", None)
        if acquire is not None:
            await acquire()
        room = getattr(client, "mtu_size", 0) - 3 - link.HEADER.size - PUSH_HEADER.size - 20
        if room >= 64:  # else a full chunk goes as one long write
            self.chunk_size = min(MAX_CHUNK, room)
        await self.gatt.subscribe(link.CMD_N, self._feed)
        await self.gatt.subscribe(link.DATA_N, lambda _data: None)
        await asyncio.sleep(0.4)

    def _feed(self, data: bytes) -> None:
        self._buf += data
        while (start := self._buf.find(bytes([link.HEAD]))) >= 0:
            self._buf = self._buf[start:]
            if len(self._buf) < link.HEADER.size:
                return
            _, length, c1, seq, _, c2 = link.HEADER.unpack_from(self._buf)
            end = link.HEADER.size + length
            if len(self._buf) < end:
                return
            body, self._buf = self._buf[link.HEADER.size:end], self._buf[end:]
            if c1 != link.SYSTEM:
                continue
            if c2 == CMD_MSG and seq == 0:
                if body[:4] == MSG_MAGIC:
                    self.events.put_nowait(body[4:])
            else:
                self.replies.put_nowait((seq, c2, body))
        self._buf = b""

    async def _request(
        self,
        cmd_id: int,
        payload: bytes = b"",
        timeout: float = 6.0,
        *,
        force_aes: bool = False,
    ) -> bytes:
        import asyncio
        assert self.replies is not None
        if cmd_id != CMD_INFO and not self._info_probed and self._session_key is not None:
            await self.info()
        self._seq = (self._seq + 1) & 0x7FFF or 1
        use_aes = force_aes or (self._encrypt_cmd and cmd_id != CMD_INFO)
        wire_payload = payload
        if use_aes:
            if self._session_key is None:
                raise PermissionError("WP1 v4 stub requires authenticate(K1) before sending encrypted commands")
            if not wire_payload:
                raise ValueError(f"WP1 v4 K1-AES command {cmd_id:#x} requires non-empty payload")
            wire_payload = link.encrypt(self._session_key, wire_payload)
        pkt = frame_wp1(cmd_id, wire_payload, seq=self._seq)
        await self.gatt.write(link.CMD_W, pkt, response=False)
        async with asyncio.timeout(timeout):
            while True:
                seq, c2, body = await self.replies.get()
                if (seq, c2) == (self._seq, cmd_id):
                    if use_aes:
                        # Unencrypted 4-byte WP1 error (e.g. -13 EACCES) is returned verbatim by stub on auth reject
                        if len(body) == 4 and body[:3] == b"WP1":
                            return body
                        assert self._session_key is not None
                        return link.decrypt(self._session_key, body)
                    return body

    async def _secure(self, c2: int, payload: bytes, expect: int, key: bytes) -> bytes:
        import asyncio
        await self.gatt.write(link.CMD_W, link.frame(link.SYSTEM, c2, payload, key), response=False)
        async with asyncio.timeout(6):
            while True:
                _, got, body = await self.replies.get()
                if got == expect:
                    return link.decrypt(key, body)

    async def authenticate(self, key: bytes) -> None:
        """The stock reconnect handshake with the pairing's K1. Derives and caches the live 16-byte
        AES-128-CBC session key (`0x1800D147`) used by WP1 stub v4 (ABI 1.2) for 0x90A1..=0x90FF."""
        await self._secure(0x8049, link.PHONE, 0x0049, key)
        nonce = await self._secure(0x804B, bytes([0xA5]), 0x004C, key)
        skey = link.session_key(nonce, key)
        await self._secure(0x804D, bytes([0xA5]), 0x0004, skey)
        self._session_key = skey

    async def info(self) -> Wp1Info:
        if self._session_key is not None and self._encrypt_cmd:
            return parse_info(await self._request(CMD_INFO, b"\x01", force_aes=True))
        info = parse_info(await self._request(CMD_INFO))
        self._info_probed = True
        self._encrypt_cmd = info.abi_major == 1 and info.abi_minor >= 2 and info.auth_required
        if self._session_key is not None and self._encrypt_cmd:
            # Paired v4 stub scrubs plaintext CMD_INFO; re-query over K1-AES for full telemetry.
            return parse_info(await self._request(CMD_INFO, b"\x01", force_aes=True))
        return info

    async def push(self, slot: int, data: bytes, *, validate_package: bool = True, tries: int = 3) -> None:
        if validate_package:
            pkg = package.parse(data)
            if slot in (SLOT_LOADER, SLOT_CORE) and (pkg.kind != package.KIND_LOADER or pkg.model != "wp1"):
                raise ValueError(f"slot {slot:#x} requires a WP1 loader/core package (model=wp1)")
            if slot not in (SLOT_LOADER, SLOT_CORE) and pkg.kind != package.KIND_APP:
                raise ValueError(f"slot {slot} requires an app package (KIND_APP)")
        for payload in build_push_chunks(slot, data, self.chunk_size):
            for left in reversed(range(tries)):  # a chunk writes at its own offset: repeating it is harmless
                try:
                    parse_status(await self._request(CMD_PUSH, payload))
                    break
                except (TimeoutError, Wp1StatusError):
                    if not left:
                        raise

    async def delete(self, slot: int) -> None:
        parse_status(await self._request(CMD_DELETE, bytes([slot])))

    async def apps(self) -> list[Wp1App]:
        found = [parse_app(await self._request(CMD_MSG, bytes([MSG_SLOT_INFO, slot]))) for slot in range(16)]
        return [app for app in found if app]

    async def health(self) -> Wp1Health:
        reply = await self._request(CMD_MSG, bytes([MSG_HEALTH]))
        if reply[:3] == b"WP1":
            parse_status(reply)
        return parse_health(reply)

    async def clear_guards(self) -> None:
        parse_status(await self._request(CMD_DELETE, bytes([SLOT_CLEAR_GUARDS])))

    async def set_safe_mode(self) -> None:
        parse_status(await self._request(CMD_DELETE, bytes([SLOT_SAFE_MODE])))

    async def motor(self, strength: int = 220, pattern: int = 0) -> None:
        if not 0 <= strength <= 255:
            raise ValueError("strength must be 0..255")
        parse_status(await self._request(CMD_MOTOR, bytes([strength, pattern & 0xFF])))

    async def open_apps(self, view_id: int = firmware.WP1_VIEW_ID) -> None:
        parse_status(await self._request(CMD_OPEN, struct.pack("<H", view_id)))

    async def send_msg(self, text: str) -> None:
        await self.send_raw(text.encode("utf-8"))

    async def send_raw(self, raw: bytes) -> None:
        if len(raw) > MAX_CHUNK:
            raise ValueError(f"message exceeds {MAX_CHUNK} bytes")
        parse_status(await self._request(CMD_MSG, b"\x01" + raw))

    async def poll_msg(self) -> bytes:
        reply = await self._request(CMD_MSG, b"\x02")
        if reply[:4] != MSG_MAGIC:
            raise ValueError(f"unexpected WP1 MSG reply {reply!r}")
        return reply[4:]

    async def clear_msg(self) -> None:
        parse_status(await self._request(CMD_MSG, b"\x03"))
