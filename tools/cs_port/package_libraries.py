#!/usr/bin/env python3
"""Collect the experimental Sunrise game .so and its exact dynamic dependencies.

This is NOT a CS host build and MUST NOT replace a release.  The game cannot be
made launcher-compatible by renaming its ELF; the manifest records the missing
CS JNI exports.  The caller prepares/stages and builds the dynamic game first.
"""
import hashlib
import json
import os
import shutil
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "packaging/android"))
import build_apk  # noqa: E402


def main():
    sdk = build_apk.sdk_dir()
    ndk = Path(os.environ.get("ANDROID_NDK_HOME") or sdk / "ndk" / build_apk.NDK)
    out = ROOT / "target" / "cs-port-experimental"
    built = ROOT / "target/aarch64-linux-android/quick/libsunrise_android.so"
    source = ROOT / "target/android/libsunrise_android.so"
    if not built.is_file() or not source.is_file():
        sys.exit("Build the staged, dynamic arm64 library with build_apk.py --library-only first")
    if not build_apk.rust_dylib_build():
        sys.exit("RUSTFLAGS must include -C prefer-dynamic")
    if out.exists():
        shutil.rmtree(out)
    out.mkdir(parents=True)
    # A distinct name is essential: the launcher's fallback already packages
    # libcs_engine.so. NativeActivity and StarlingActivity load this one.
    primary = out / "libsunrise_android.so"
    shutil.copyfile(source, primary)
    companions = build_apk.rust_dylibs(ndk, built, out)
    if "libemutls.so" not in companions:
        sys.exit("No shared emulated TLS runtime in dependency closure")
    build_apk.compiler_runtime_resolves(ndk, [primary, *companions.values()])
    nm = str(build_apk.ndk_tool(ndk, "llvm-nm"))
    symbols = subprocess.check_output([nm, "-D", "--defined-only", "--format=just-symbols", str(primary)], text=True).split()
    required = [
        "Java_com_craftstudio_cslauncher_engine_horizon_HorizonNative_nativeInstall",
        "Java_com_craftstudio_cslauncher_engine_horizon_HorizonNative_nativeReady",
        "Java_com_craftstudio_cslauncher_engine_horizon_HorizonNative_nativeVersion",
        "Java_com_craftstudio_cslauncher_engine_horizon_HorizonNative_nativeHostSkin",
    ]
    missing = [name for name in required if name not in symbols]
    queries = required[:3]
    absent_queries = [name for name in queries if name not in symbols]
    if absent_queries:
        sys.exit(f"CS JNI query/installer exports unexpectedly absent: {absent_queries}")
    pointer = ["Java_com_craftstudio_cslauncher_engine_horizon_HorizonNative_nativeHost" + name
               for name in ("Cursor", "Look", "Button", "Scroll")]
    absent_pointer = [name for name in pointer if name not in symbols]
    if absent_pointer:
        sys.exit(f"CS pointer JNI exports unexpectedly absent: {absent_pointer}")
    keyboard = ["Java_com_craftstudio_cslauncher_engine_horizon_HorizonNative_nativeHost" + name
                for name in ("Key", "Text", "ReleaseAll", "Poll")]
    absent_keyboard = [name for name in keyboard if name not in symbols]
    if absent_keyboard:
        sys.exit(f"CS keyboard JNI exports unexpectedly absent: {absent_keyboard}")
    setup = ["Java_pro_cslauncher_app_engine_StarlingNative_native" + name for name in ("StartSetup", "SetupStage")]
    absent_setup = [name for name in setup if name not in symbols]
    if absent_setup:
        sys.exit(f"Starling setup JNI exports unexpectedly absent: {absent_setup}")
    if "starling_on_create" not in symbols:
        sys.exit("Sunrise Android entry point is absent")
    if not missing:
        sys.exit("All sampled host symbols are now present: re-review readiness before packaging")
    e4mc = Path(os.environ.get("CS_E4MC_LIB", ""))
    if not e4mc.is_file():
        sys.exit("Missing compiled CS e4mc companion library")
    shutil.copyfile(e4mc, out / "libcs_e4mc.so")
    shutil.copyfile(ROOT / "LICENSE", out / "LICENSE.txt")
    shutil.copyfile(ROOT / "THIRD_PARTY_NOTICES.md", out / "THIRD_PARTY_NOTICES.md")
    (out / "DO_NOT_INSTALL.txt").write_text(
        "EXPERIMENTAL COMPILATION ONLY. NOT compatible with CS Launcher Plus.\n"
        "The CS host bridge, launcher integration, engine data and native mod\n"
        "build/activation are not implemented. Do not replace the released engine.\n"
        "Based on Starling and Sunrise; see LICENSE.txt and third-party notices.\n",
        encoding="utf-8",
    )
    libs = sorted(out.glob("*.so"))
    manifest = {
        "schema": 1,
        "ready_for_cs_launcher": False,
        "abi": "arm64-v8a",
        "game_build": subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=ROOT, text=True).strip(),
        "missing_sample_cs_jni": missing,
        "libraries_sha256": {p.name: hashlib.sha256(p.read_bytes()).hexdigest() for p in libs},
    }
    (out / "BUILD.json").write_text(json.dumps(manifest, indent=2) + "\n", encoding="utf-8")
    print(f"Experimental library set: {len(libs)} libraries; {len(missing)} required CS exports missing")


if __name__ == "__main__":
    main()
