"""Offline checks for the experimental contextual-layer port and probe staging."""
import hashlib
import importlib.util
import io
import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch
import zipfile

ROOT = Path(__file__).resolve().parents[1]
spec = importlib.util.spec_from_file_location("prepare_locator_probe", ROOT / "tools/prepare_locator_probe.py")
probe = importlib.util.module_from_spec(spec)
spec.loader.exec_module(probe)
REV = "a" * 40


def package(extra=None):
    buf = io.BytesIO()
    with zipfile.ZipFile(buf, "w") as z:
        z.writestr("horizon-native.json", json.dumps({"id": "locator_heads", "version": "1.0.0"}))
        z.writestr("mixins/locator_heads/horizon-mixin.toml", '[compatibility]\nhorizon_revision = "' + "b" * 40 + '"\n')
        z.writestr("mixins/locator_heads/hud.rs", "// example\n")
        if extra:
            z.writestr(extra, "not a source file")
    return buf.getvalue()


class LocatorProbeTests(unittest.TestCase):
    def test_valid_staging_and_exact_repin(self):
        data = package()
        with tempfile.TemporaryDirectory() as temp, patch.object(probe, "SHA256", hashlib.sha256(data).hexdigest()):
            out = Path(temp) / "mods"
            probe.stage(data, out, REV)
            self.assertIn(REV, (out / "locator_heads/horizon-mixin.toml").read_text())
            self.assertTrue((out / "locator_heads/hud.rs").is_file())
            with self.assertRaises(ValueError):
                probe.stage(data, out, REV)

    def test_invalid_hash_revision_and_traversal_fail_closed(self):
        data = package()
        with tempfile.TemporaryDirectory() as temp:
            with self.assertRaisesRegex(ValueError, "SHA-256"):
                probe.stage(data, Path(temp) / "bad", REV)
            with patch.object(probe, "SHA256", hashlib.sha256(data).hexdigest()):
                with self.assertRaisesRegex(ValueError, "revision"):
                    probe.stage(data, Path(temp) / "bad", "not-a-commit")
            evil = package("mixins/locator_heads/../outside.rs")
            with patch.object(probe, "SHA256", hashlib.sha256(evil).hexdigest()):
                with self.assertRaisesRegex(ValueError, "archive path"):
                    probe.stage(evil, Path(temp) / "bad", REV)
            self.assertFalse((Path(temp) / "outside.rs").exists())


class ContextualHookTests(unittest.TestCase):
    def test_narrow_catalog_contract(self):
        data = json.loads((ROOT / "native-hooks.json").read_text())
        hooks = {h["name"]: h for h in data["hooks"]}
        for name in ("gui_layer_pre", "gui_layer_post"):
            self.assertEqual(hooks[name]["version"], 1)
            self.assertTrue(hooks[name]["target"].endswith("::native_" + name))
        # Adding these two names does not implement the rest of Horizon API 139.
        source = (ROOT / "crates/horizon-client/src/game/native_hooks.rs").read_text()
        self.assertIn("NATIVE_HOOKS_API: u32 = 45;", source)

    def test_contextual_bar_hook_order_and_unrelated_hearts(self):
        source = (ROOT / "crates/horizon-client/src/game.rs").read_text()
        start = source.index('let contextual_layer = "minecraft:contextual_info_bar"')
        end = source.index("self.draw_selected_name", start)
        layer = source[start:end]
        self.assertLess(layer.index("self.native_gui_layer_pre"), layer.index("self.draw_mount_hud"))
        self.assertIn("ContextualBar::JumpableVehicle && !contextual_canceled", layer)
        self.assertEqual(layer.count("ContextualBar::Locator && !contextual_canceled"), 2)
        self.assertIn("if !contextual_canceled {", layer)
        self.assertLess(layer.index("self.native_health_hud"), layer.index("self.native_gui_layer_post"))
        self.assertLess(layer.index("self.locator_bar_draws"), layer.index("self.native_gui_layer_post"))


if __name__ == "__main__":
    unittest.main()
