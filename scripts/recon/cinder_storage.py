"""Compare a WP2 AOTA's decoded NAND payloads with experimental Cinder layouts. Offline only."""
import argparse
from pathlib import Path
import xml.etree.ElementTree as ET

from fwkit import aota
from fwkit.image import Image

MIB = 1 << 20
BLOCK = 128 << 10
# JX402 1.0.0.73 logical NAND. Keys are OTA file IDs.
FIXED = {
    254: ("fw0_temp", 0, 3584 << 10),
    20: ("sdfs_k", 3584 << 10, MIB),
    249: ("dstorage", 4608 << 10, 2 * MIB),
    12: ("font", 6656 << 10, 12 * MIB),
    10: ("res_a", 0x1280000, 10 * MIB),
}
# res_b, res_e and end of udisk. The two trials include the 10.5 MiB logical tail.
TRIALS = {
    "stock": (8 * MIB, 64 * MIB, 0x7080000),
    "keep-b": (8 * MIB, MIB, 123 * MIB),
    "small-b": (BLOCK, MIB, 123 * MIB),
}


def layout(trial):
    """Return partition names, logical offsets and lengths. Never change a partition table."""
    b, e, end = TRIALS[trial]
    start = 0x1C80000
    disk = start + b + e + 2 * MIB
    return {
        **FIXED,
        11: ("res_b", start, b),
        14: ("res_e", start + b, e),
        250: ("runtimel", disk - 2 * MIB, 2 * MIB),
        40: ("udisk", disk, end - disk),
    }


def payloads(path):
    """Measure every supplied part, even if a running version would skip it."""
    image = Image(path.read_bytes())
    if (image.data[:4] != b"AOTA" or not aota.verify_header(image.header)
            or not all(aota.verify_entry(image.data, entry) for entry in image.entries)):
        raise ValueError("Invalid AOTA header or entry checksum")
    xml = ET.fromstring(image.xml)
    if xml.findtext("firmware_version/board_name") != "jx402_01_3089c":
        raise ValueError("Expected a Watch Pro 2 package")
    sizes = {}
    names = set()
    stock = layout("stock")
    for part in xml.findall("partitions/partition"):
        fid = int(part.findtext("file_id", ""), 0)
        name = part.findtext("file_name")
        if (fid not in (254, 20, 10, 11, 12, 14) or fid in sizes or name in names
                or part.findtext("storage_id") != "2" or name not in image.names
                or part.findtext("name") != stock[fid][0]):
            raise ValueError(f"Unexpected or repeated partition {name} (ID {fid})")
        names.add(name)
        sizes[fid] = len(image.decompressed(name))
        if not sizes[fid]:
            raise ValueError(f"Empty payload for {name}")
    if not sizes or len(image.names) != len(names):
        raise ValueError("Empty or incomplete partition inventory")
    return sizes


def compare(sizes, trial):
    """List all size conflicts before considering any transfer."""
    parts = layout(trial)
    return [f"{parts[key][0]} needs {size} bytes, has {parts[key][2]}"
            for key, size in sizes.items() if size > parts[key][2]]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("image", type=Path)
    parser.add_argument("--layout", choices=TRIALS)
    args = parser.parse_args()
    try:
        sizes = payloads(args.image)
    except (OSError, ValueError, ET.ParseError) as error:
        parser.error(str(error))
    print("Decoded payload sizes only. A fit does not establish OTA safety.")
    failed = False
    for trial in ([args.layout] if args.layout else TRIALS):
        problems = compare(sizes, trial)
        disk = layout(trial)[40]
        print(f"{trial}: udisk {disk[2] / MIB:g} MiB at {disk[1]:#010x}",
              " | ".join(problems) or "within size limits")
        failed |= bool(problems)
    return int(failed)


if __name__ == "__main__":
    raise SystemExit(main())
