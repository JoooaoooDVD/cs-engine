#!/usr/bin/env python3
"""Bridge staged mixin crates to the Android crate that embeds game.rs.

Run only after horizon-mixins stages source; this does not fetch, build, or
approve mods. The normal Android crate has no dependencies on unstaged mods.
"""
import json
import os
from pathlib import Path
import sys
import tomllib


def bridge(root: Path) -> list[str]:
    root = root.resolve()
    client = root / "crates/horizon-client/Cargo.toml"
    android = root / "crates/horizon-android/Cargo.toml"
    native = (root / "native-crates").resolve()
    if not native.is_relative_to(root):
        raise ValueError("native-crates must stay inside the staged workspace")
    client_deps = tomllib.loads(client.read_text()).get("dependencies", {})
    android_text = android.read_text()
    android_deps = tomllib.loads(android_text).get("dependencies", {})
    additions = []
    for name, spec in sorted(client_deps.items()):
        if not isinstance(spec, dict) or not isinstance(spec.get("path"), str):
            continue
        target = (client.parent / spec["path"]).resolve()
        if not target.is_relative_to(native):
            if "native-crates" in Path(spec["path"]).parts:
                raise ValueError(f"native crate path escapes the stage: {name}")
            continue
        if not (target / "Cargo.toml").is_file():
            raise ValueError(f"missing staged native crate: {name}")
        package = tomllib.loads((target / "Cargo.toml").read_text()).get("package", {})
        if package.get("name") != name or set(spec) != {"path"}:
            raise ValueError(f"unexpected staged native dependency: {name}")
        relative = os.path.relpath(target, android.parent).replace(os.sep, "/")
        if name in android_deps:
            existing = android_deps[name]
            if not isinstance(existing, dict) or (android.parent / existing.get("path", "")).resolve() != target:
                raise ValueError(f"Android dependency name collision: {name}")
            continue
        additions.append((name, relative))
    if additions:
        marker = "[dependencies]\n"
        if android_text.count(marker) != 1:
            raise ValueError("expected exactly one Android dependency table")
        lines = "".join(f"{json.dumps(name)} = {{ path = {json.dumps(path)} }}\n" for name, path in additions)
        result = android_text.replace(marker, marker + lines, 1)
        tomllib.loads(result)
        android.write_text(result)
    return [name for name, _ in additions]


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit("usage: cs_native_bridge.py STAGED_WORKSPACE")
    print("CS Android staged native dependencies:", ", ".join(bridge(Path(sys.argv[1]))) or "none")
