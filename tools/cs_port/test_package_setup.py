import hashlib
import json
import tempfile
import unittest
import zipfile
from pathlib import Path
from package_setup import check_kit


class KitTest(unittest.TestCase):
    def kit(self, changes=None):
        data = {
            "research-lock.json": b"{}",
            "crates/sunrise-prepare/src/exporters.rs": b"source",
            "exporters/server/dev/sunriselab/parity/Good.class": b"test-class",
        }
        key = "server/dev/sunriselab/parity/Good.class"
        data["exporters/manifest.json"] = json.dumps({"classes": {key: hashlib.sha256(b"test-class").hexdigest()}}).encode()
        data.update(changes or {})
        path = Path(self.temp.name) / "kit.zip"
        with zipfile.ZipFile(path, "w") as f:
            for name, contents in data.items():
                f.writestr(name, contents)
        return path

    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()

    def tearDown(self):
        self.temp.cleanup()

    def test_valid_exporters(self):
        self.assertEqual(check_kit(self.kit()), 1)

    def test_tampering_is_rejected(self):
        with self.assertRaises(ValueError):
            check_kit(self.kit({"exporters/server/dev/sunriselab/parity/Good.class": b"bad"}))

    def test_game_jars_and_path_traversal_are_rejected(self):
        for name in ("minecraft.jar", "../unsafe", "/outside", "bad\\name"):
            with self.subTest(name=name), self.assertRaises(ValueError):
                check_kit(self.kit({name: b"bad"}))


if __name__ == "__main__":
    unittest.main()
