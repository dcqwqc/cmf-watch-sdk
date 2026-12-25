#!/usr/bin/env python3
import os
from pathlib import Path

from Crypto.PublicKey import ECC

from wp2apps import blegatt

path = Path(blegatt.BRIDGE_KEY_FILE).expanduser()
path.parent.mkdir(mode=0o700, parents=True, exist_ok=True)
if path.exists():
    print(f"kept the existing key {path}")
else:
    pem = ECC.generate(curve="P-256").export_key(format="PEM")
    with os.fdopen(os.open(path, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600), "w") as out:
        out.write(pem + "\n")
    print(f"created {path}; rebuild the Watch Bridge app so it accepts this key")
