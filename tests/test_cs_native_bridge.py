"""Offline tests for the staged native dependency bridge."""
import importlib.util
from pathlib import Path
import tempfile
import tomllib
import unittest

ROOT = Path(__file__).resolve().parents[1]
spec = importlib.util.spec_from_file_location("cs_native_bridge", ROOT / "tools/cs_native_bridge.py")
bridge = importlib.util.module_from_spec(spec)
spec.loader.exec_module(bridge)


class BridgeTests(unittest.TestCase):
    def setup_root(self, root):
        client = root / "crates/horizon-client"
        android = root / "crates/horizon-android"
        native = root / "native-crates/locator_heads/engine"
        for path in (client, android, native):
            path.mkdir(parents=True)
        (client / "Cargo.toml").write_text('[package]\nname="client"\n[dependencies]\nlocator_heads_engine={path="../../native-crates/locator_heads/engine"}\n')
        (android / "Cargo.toml").write_text('[package]\nname="android"\n[dependencies]\nserde="1"\n')
        (native / "Cargo.toml").write_text('[package]\nname="locator_heads_engine"\nversion="1.0.0"\n')
        return client, android, native

    def test_mirrors_only_staged_native_dependency_and_is_idempotent(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            _, android, _ = self.setup_root(root)
            self.assertEqual(bridge.bridge(root), ["locator_heads_engine"])
            deps = tomllib.loads((android / "Cargo.toml").read_text())["dependencies"]
            self.assertEqual(deps["locator_heads_engine"]["path"], "../../native-crates/locator_heads/engine")
            self.assertEqual(deps["serde"], "1")
            self.assertEqual(bridge.bridge(root), [])

    def test_refuses_missing_dependency_and_collision(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            _, android, native = self.setup_root(root)
            (android / "Cargo.toml").write_text('[package]\nname="android"\n[dependencies]\nlocator_heads_engine="2"\n')
            with self.assertRaisesRegex(ValueError, "collision"):
                bridge.bridge(root)
            (android / "Cargo.toml").write_text('[package]\nname="android"\n[dependencies]\n')
            (native / "Cargo.toml").unlink()
            with self.assertRaisesRegex(ValueError, "missing"):
                bridge.bridge(root)

    def test_rejects_native_path_escape(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            client, _, _ = self.setup_root(root)
            (client / "Cargo.toml").write_text('[dependencies]\nunsafe={path="../../native-crates/../../outside"}\n')
            with self.assertRaisesRegex(ValueError, "escapes"):
                bridge.bridge(root)


if __name__ == "__main__":
    unittest.main()
