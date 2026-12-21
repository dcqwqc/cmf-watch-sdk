"""Builds a firmware from its folder, `firmwares/<name>/firmware.toml` (docs/firmwares.md): the stub crate of each
model the manifest names, then that model's stock app.bin patched with it, About showing "<version>-<name>"."""

from pathlib import Path
import subprocess
import sys
import tempfile
import tomllib

from . import firmware, paths

ELF_DIR = paths.ROOT / "fw/target/thumbv7em-none-eabi/release"
MODELS = {"wp2": (paths.FIRMWARE, paths.stock_app), "wp3": (paths.FIRMWARE_WP3, paths.stock_app_wp3)}
KEYS = {"wp2": {"stub", "weak", "motor", "drop_views", "keep_widgets", "empty_res_e", "quiet_hog", "no_message_popup", "blob", "blob_at", "res_e", "nand2"},
        "wp3": {"stub"}}


def load(folder: Path) -> dict:
    cfg = tomllib.loads((folder / "firmware.toml").read_text())
    if unknown := set(cfg) - {"out", *MODELS}:
        raise ValueError(f"{folder}/firmware.toml: unknown key(s) {sorted(unknown)}")
    if not set(cfg) & set(MODELS):
        raise ValueError(f"{folder}/firmware.toml names no model ({', '.join(MODELS)})")
    for model in set(cfg) & set(MODELS):
        if unknown := set(cfg[model]) - KEYS[model]:
            raise ValueError(f"{folder}/firmware.toml [{model}]: unknown key(s) {sorted(unknown)}")
        if "stub" not in cfg[model]:
            raise ValueError(f"{folder}/firmware.toml [{model}]: no stub")
    return cfg


def build(folder: Path, ota: bool = False, version_code: int | None = None) -> list[Path]:
    """Writes <out>/<model>-stub.bin and <out>/app-<model>.bin (and fw-<model>.bin with `ota`) per model. A model
    whose stock image is not in cmf-watch-utils is skipped (the release CI has no 3 Pro image)."""
    name, cfg = folder.resolve().name, load(folder)
    out = paths.ROOT / cfg.get("out", f"target/{name}")
    out.mkdir(parents=True, exist_ok=True)
    built = []
    for model in (m for m in MODELS if m in cfg):
        spec, (image, stock_app) = cfg[model], MODELS[model]
        try:
            paths.firmware(image)
        except FileNotFoundError as error:
            print(f"skipped {name} {model}: {error}", file=sys.stderr)
            continue
        subprocess.run(["cargo", "build", "--release", "-p", spec["stub"]], cwd=paths.ROOT / "fw", check=True)
        stub = out / f"{model}-stub.bin"
        subprocess.run(["llvm-objcopy", "-O", "binary", ELF_DIR / spec["stub"], stub], check=True)
        # res_e's own SDFS: its files by their names on the watch (/NAND:E/<name>)
        res_e = firmware.sdfs({n: (paths.ROOT / f).read_bytes() for n, f in spec["res_e"].items()}) if "res_e" in spec else None
        if spec.get("nand2") and len(res_e or b"") > firmware.NAND2_RESERVE:
            raise ValueError(f"{name}: res_e is {len(res_e)} bytes, /NAND2: starts at {firmware.NAND2_RESERVE:#x}")
        if model == "wp3":
            app = firmware.patch_wp3(stock_app(), stub.read_bytes(), label=name)
        else:
            app = firmware.patch(stock_app(), stub.read_bytes(), motor=spec.get("motor"), weak=spec.get("weak"),
                                 label=name, drop_views=tuple(spec.get("drop_views", ())),
                                 keep_widgets=tuple(spec["keep_widgets"]) if "keep_widgets" in spec else None,
                                 empty_res_e=spec.get("empty_res_e", False), quiet_hog=spec.get("quiet_hog", False),
                                 no_message_popup=spec.get("no_message_popup", False),
                                 blob=(spec["blob_at"], (paths.ROOT / spec["blob"]).read_bytes()) if "blob" in spec else None,
                                 res_e_version=firmware.res_e_version(res_e) if res_e else None,
                                 nand2=spec.get("nand2", False))
        (out / f"app-{model}.bin").write_bytes(app)
        built.append(out / f"app-{model}.bin")
        if ota:
            from .cli import ota_image  # ponytail: cli imports this module; the OTA builder lives there
            with tempfile.TemporaryDirectory() as tmp:
                image_out = ota_image(paths.firmware(image), app, Path(tmp), version_code,
                                      empty_res_e=spec.get("empty_res_e", False), res_e=res_e)
                (out / f"fw-{model}.bin").write_bytes(image_out.read_bytes())
            built.append(out / f"fw-{model}.bin")
    if not built:
        raise ValueError(f"{name}: no model built")
    return built
