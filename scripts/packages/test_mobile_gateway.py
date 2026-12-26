import base64
import hashlib
import json
from pathlib import Path
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch
from zipfile import ZipFile

import mobile_gateway as gateway


class GatewayStaging(unittest.TestCase):
    def test_signed_payload_pins_platform_binary_and_archive(self):
        with TemporaryDirectory() as tmp:
            root = Path(tmp)
            source = root / "input"
            source.mkdir()
            for name in ("LICENSE", "NOTICE.md", "cr-code", "cr-code.exe"):
                (source / name).write_bytes(name.encode())
            signed = []

            def sign(path, version, public):
                self.assertEqual(version, "0.3.2")
                self.assertTrue(public)
                signed.append(path.read_bytes())
                return "fixture"

            with patch.object(gateway, "sign_package", sign):
                latest = gateway.stage("0.3.2", {target: source for target in gateway.TARGETS}, root)
            self.assertEqual(latest, root / "cr-code/latest/gateway-v1.json")
            envelope = json.loads(latest.read_bytes())
            self.assertEqual(base64.b64decode(envelope["payload"]), signed[0])
            payload = json.loads(signed[0])
            self.assertEqual(payload["domain"], "cr-switch.cr-code-gateway")
            self.assertEqual(payload["version"], "0.3.2")
            for target in gateway.TARGETS:
                archive = root / f"cr-code/releases/v0.3.2/cr-code-{target}.zip"
                exe = "cr-code.exe" if target == "windows-amd64" else "cr-code"
                self.assertEqual(payload["targets"][target], {
                    "size": archive.stat().st_size, "sha256": gateway.digest(archive),
                    "executable": hashlib.sha256(exe.encode()).hexdigest(),
                })
                with ZipFile(archive) as package:
                    self.assertEqual(package.namelist(), ["LICENSE", "NOTICE.md", exe])

    def test_bad_inputs_never_create_a_feed(self):
        with TemporaryDirectory() as tmp:
            root = Path(tmp)
            for version, target in (("../2", "linux-amd64"), ("0.3.2", "other"), ("0.3.2", "windows-amd64")):
                with self.assertRaises(ValueError):
                    gateway.stage(version, {target: root}, root)
            self.assertFalse((root / "cr-code/latest/gateway-v1.json").exists())


if __name__ == "__main__":
    unittest.main()
