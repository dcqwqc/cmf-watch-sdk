"""Disassemble Thumb code of the stock JX402 1.0.0.73 app.bin: uv run python scripts/recon/thumb_dis.py ADDR [COUNT].
The first run extracts app.bin from the firmware image into runs/recon/app.bin."""
import sys
from pathlib import Path

import capstone

from wp2apps import paths

B = 0x10000000
cache = Path(__file__).resolve().parents[2] / "runs/recon/app.bin"
if not cache.exists():
    cache.parent.mkdir(parents=True, exist_ok=True)
    cache.write_bytes(paths.stock_app())
img = cache.read_bytes()
md = capstone.Cs(capstone.CS_ARCH_ARM, capstone.CS_MODE_THUMB | capstone.CS_MODE_MCLASS)
addr, count = int(sys.argv[1], 16) & ~1, int(sys.argv[2]) if len(sys.argv) > 2 else 30
for ins in list(md.disasm(img[addr - B: addr - B + count * 4], addr))[:count]:
    print(f"{ins.address:#x} {ins.mnemonic} {ins.op_str}")
