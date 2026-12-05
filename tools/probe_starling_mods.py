#!/usr/bin/env python3
"""Reproduce real package-reader checks from pinned GitHub release artifacts.

Inspects only: no mods are extracted, installed, compiled or executed. This
is not an Android or gameplay compatibility test. Requires Cargo and network.
"""
import hashlib
import os
from pathlib import Path
import subprocess
import tempfile
import urllib.request

ROOT = Path(__file__).resolve().parents[1]
ASSETS = [
    ("SkyeSlav/letmein", "v1.1.1", "autologin-1.1.1.hnmod", "f0d5138066a980f1a3291a36d696859913a9d2db48f6294d6b741441d186fd91"),
    ("SkyeSlav/letmein", "v1.1.8", "autologin-1.1.8.hmod", "46955524fe0488719bdca5edab5b7e2345b1d83ed246e13b27a850b31d7902cb"),
    ("SkyeSlav/letmein", "v1.2.1", "letmein-1.2.1.smod", "d379e087433e60628dba7b48be39789c612e5113933612edfaac24d171109feb"),
    ("SkyeSlav/locator-heads", "v1.0.0", "locator-heads-1.0.0.hnmod", "107a97a227eaedc0265d93187d46d7c7cb6770e3276d6f00b4b16649c00e7db3"),
    ("SkyeSlav/locator-heads", "v1.1.1", "locator_heads-1.1.1.smod", "bc33b6292e4adf52b1ffa55a719d3a710a3a26a53239116eea67923a87b38b79"),
]


def main():
    with tempfile.TemporaryDirectory(prefix="cs-starling-probe-") as temp:
        for repo, version, name, digest in ASSETS:
            url = f"https://github.com/{repo}/releases/download/{version}/{name}"
            request = urllib.request.Request(url, headers={"User-Agent": "CS-Engine-compatibility-probe"})
            with urllib.request.urlopen(request, timeout=60) as response:
                data = response.read(8 * 1024 * 1024 + 1)
            if len(data) > 8 * 1024 * 1024 or hashlib.sha256(data).hexdigest() != digest:
                raise ValueError(f"{name}: size or pinned SHA-256 mismatch")
            (Path(temp) / name).write_bytes(data)
            print(f"Verified {name}", flush=True)
        env = {**os.environ, "CS_STARLING_ARTIFACT_DIR": temp}
        subprocess.run(["cargo", "test", "-p", "horizon-mods", "--features", "index", "--test", "starling_real_packages", "--", "--nocapture"], cwd=ROOT, env=env, check=True)


if __name__ == "__main__":
    main()
