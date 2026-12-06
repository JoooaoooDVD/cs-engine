#!/usr/bin/env python3
"""Build the experimental Android preparer kit and helper executables.

No Minecraft files or credentials are included. This is not a working launcher
installer or an APK; the Android engine and CS host must still be integrated.
"""
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import zipfile

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "packaging/android"))
import build_apk  # noqa: E402


def digest(path):
    h = hashlib.sha256()
    with path.open("rb") as f:
        for block in iter(lambda: f.read(1024 * 1024), b""):
            h.update(block)
    return h.hexdigest()


def check_kit(path):
    """Require original exporter classes with matching checksums, and no game jars."""
    with zipfile.ZipFile(path) as archive:
        bad = archive.testzip()
        if bad:
            raise ValueError("Damaged setup kit")
        names = archive.namelist()
        if len(names) != len(set(names)):
            raise ValueError("Duplicate paths in setup kit")
        for name in names:
            parts = Path(name).parts
            if name.startswith("/") or ".." in parts or "\\" in name or name.endswith(".jar"):
                raise ValueError("Unsafe or non-source setup kit content")
        required = {"research-lock.json", "crates/sunrise-prepare/src/exporters.rs", "exporters/manifest.json"}
        if not required.issubset(names):
            raise ValueError("Incomplete setup kit")
        manifest = json.loads(archive.read("exporters/manifest.json"))
        classes = manifest.get("classes")
        if not isinstance(classes, dict) or not classes:
            raise ValueError("Missing preparer classes")
        for relative, expected in classes.items():
            if not relative.startswith(("server/dev/sunriselab/parity/", "client/dev/sunriselab/parity/")) or not relative.endswith(".class") or ".." in Path(relative).parts:
                raise ValueError("Invalid preparer class")
            if hashlib.sha256(archive.read("exporters/" + relative)).hexdigest() != expected:
                raise ValueError("Damaged preparer class")
        return len(classes)


def main():
    out = ROOT / "target/cs-setup-experimental"
    if out.exists():
        shutil.rmtree(out)
    out.mkdir(parents=True)
    # `assets` builds the pinned exporter classes using Mojang's verified
    # public downloads only on the build machine. It bundles no game jars.
    asset_dir = build_apk.assets(out)
    class_count = check_kit(asset_dir / "prepare-kit.zip")
    sdk = build_apk.sdk_dir()
    ndk = Path(os.environ.get("ANDROID_NDK_HOME") or sdk / "ndk" / build_apk.NDK)
    helpers = out / "helpers"
    helpers.mkdir()
    built = build_apk.build_launchers(ndk, helpers, "arm64-v8a")
    readelf = str(build_apk.ndk_tool(ndk, "llvm-readelf"))
    for name in ("libstarling_java.so", "libstarling_javac.so"):
        result = subprocess.check_output([readelf, "-h", str(built[name])], text=True)
        if "AArch64" not in result or "ELF64" not in result or "DYN" not in result:
            raise ValueError("Helper is not an ARM64 position-independent executable")
    shutil.copyfile(ROOT / "LICENSE", out / "LICENSE.txt")
    shutil.copyfile(ROOT / "THIRD_PARTY_NOTICES.md", out / "THIRD_PARTY_NOTICES.md")
    (out / "DO_NOT_INSTALL.txt").write_text(
        "Experimental preparation inputs only. No APK, account bridge or working CS installer.\n"
        "Do not replace the existing CS Engine. See LICENSE.txt before distribution.\n",
        encoding="utf-8",
    )
    files = [p for p in out.rglob("*") if p.is_file() and p.name != "BUILD.json"]
    manifest = {
        "schema": 1, "ready_for_cs_launcher": False, "abi": "arm64-v8a",
        "source_commit": subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=ROOT, text=True).strip(),
        "exporter_classes": class_count,
        "files_sha256": {p.relative_to(out).as_posix(): digest(p) for p in sorted(files)},
    }
    (out / "BUILD.json").write_text(json.dumps(manifest, indent=2) + "\n", encoding="utf-8")
    print(f"Verified setup inputs: {class_count} original exporter classes; {len(files)} files")


if __name__ == "__main__":
    main()
