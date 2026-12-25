import json
from pathlib import Path
import sys

ROOT = Path(__file__).resolve().parents[1]
OUT = ROOT / "fw/openform-cards/src/tokens.rs"
SOURCE = ROOT.parents[1] / "design/language/tokens/v2.json"
ROLES = {
    "CANVAS": "canvas",
    "INK": "ink",
    "MUTED": "muted",
    "PLATE": "surfaceTinted",
    "MARK": "surfaceInverted",
    "ON_MARK": "inkInverted",
    "DOT": "track",
    "ACCENT": "accent",
    "ON_ACCENT": "onAccent",
}


def rgb565(value: str) -> int:
    v = int(value.removeprefix("#"), 16)
    return v >> 8 & 0xF800 | v >> 5 & 0x07E0 | v >> 3 & 0x001F


def generate(source: Path) -> str:
    dark = json.loads(source.read_text())["themes"]["dark"]
    return "".join(f"pub const {name}: u16 = {rgb565(dark[role]):#06x};\n" for name, role in ROLES.items())


if __name__ == "__main__":
    OUT.write_text(generate(Path(sys.argv[1]) if len(sys.argv) > 1 else SOURCE))
