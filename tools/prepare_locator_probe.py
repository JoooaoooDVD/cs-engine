#!/usr/bin/env python3
"""Stage one pinned, source-only Starling mod for an isolated CI probe.

No code is executed here. The caller MUST use a disposable runner: compiling
native mods executes third-party code. This is not an installer, an official
API-compatibility declaration, or an authorization to publish the result.
"""
import hashlib
import io
import json
from pathlib import Path, PurePosixPath
import re
import shutil
import sys
import urllib.request
import zipfile

URL = "https://github.com/SkyeSlav/locator-heads/releases/download/v1.0.0/locator-heads-1.0.0.hnmod"
SHA256 = "107a97a227eaedc0265d93187d46d7c7cb6770e3276d6f00b4b16649c00e7db3"
MAX = 8 * 1024 * 1024
PREFIX = "mixins/locator_heads/"


def stage(data, output, revision):
    if len(data) > MAX or hashlib.sha256(data).hexdigest() != SHA256:
        raise ValueError("locator release size or pinned SHA-256 mismatch")
    if not re.fullmatch(r"[0-9a-f]{40}", revision):
        raise ValueError("exact lower-case CS source revision required")
    output = Path(output)
    if output.exists():
        raise ValueError("output must not already exist")
    with zipfile.ZipFile(io.BytesIO(data)) as z:
        entries = z.infolist()
        if len(entries) > 512 or sum(e.file_size for e in entries) > MAX:
            raise ValueError("too many files or expanded bytes")
        names = [e.filename for e in entries]
        if len(set(names)) != len(names):
            raise ValueError("duplicate paths")
        manifest = json.loads(z.read("horizon-native.json"))
        if manifest.get("id") != "locator_heads" or manifest.get("version") != "1.0.0":
            raise ValueError("unexpected package identity")
        files = []
        for entry in entries:
            name = entry.filename
            if name == "horizon-native.json":
                continue
            path = PurePosixPath(name)
            mode = entry.external_attr >> 16
            if (not name.startswith(PREFIX) or path.is_absolute() or "\\" in name
                    or any(p in ("", ".", "..") for p in name.split("/"))
                    or (mode & 0o170000) not in (0, 0o100000)
                    or entry.is_dir()):
                raise ValueError(f"unexpected archive path: {name}")
            relative = name[len(PREFIX):]
            if not relative:
                raise ValueError("empty path")
            files.append((relative, z.read(entry)))
    out = output / "locator_heads"
    try:
        out.mkdir(parents=True)
        for relative, content in files:
            dest = out / relative
            dest.parent.mkdir(parents=True, exist_ok=True)
            dest.write_bytes(content)
        spec = out / "horizon-mixin.toml"
        text = spec.read_text()
        text, replacements = re.subn(r'(?m)^horizon_revision\s*=\s*"[0-9a-f]{40}"',
                                     f'horizon_revision = "{revision}"', text)
        if replacements != 1:
            raise ValueError("expected exactly one old source revision")
        spec.write_text(text)
    except Exception:
        shutil.rmtree(output, ignore_errors=True)
        raise
    print("Staged pinned Locator Heads sources for CI only; no compatibility is implied.")


def main():
    if len(sys.argv) != 3:
        raise SystemExit("usage: prepare_locator_probe.py OUTPUT_DIR CS_COMMIT_SHA")
    request = urllib.request.Request(URL, headers={"User-Agent": "CS-Engine-compatibility-probe"})
    with urllib.request.urlopen(request, timeout=60) as response:
        data = response.read(MAX + 1)
    stage(data, sys.argv[1], sys.argv[2])


if __name__ == "__main__":
    main()
