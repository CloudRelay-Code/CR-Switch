import base64
import json
import os
import subprocess
from pathlib import Path
import tempfile
import unittest
from unittest import mock

FIXTURES = Path(__file__).resolve().parents[2] / "src-tauri/tests/fixtures/schema_catalog"


class SchemaCatalogTests(unittest.TestCase):
    def setUp(self):
        import schema_catalog
        self.catalog = schema_catalog
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.key = Path(self.tmp.name) / "public.key"
        self.key.write_bytes(base64.b64decode((FIXTURES / "test-key.b64").read_bytes()))

    def test_verifies_original_bytes_and_rejects_tampering(self):
        envelope = (FIXTURES / "revision-2.json").read_bytes()
        catalog, payload = self.catalog.verify_envelope(envelope, self.key)
        self.assertEqual((catalog["revision"], len(catalog["rules"])), (2, 3))
        encoded = json.loads(envelope)
        encoded["payload"] = base64.b64encode(payload + b" ").decode()
        with self.assertRaises(ValueError):
            self.catalog.verify_envelope(json.dumps(encoded).encode(), self.key)

    def test_signing_encoding_is_reproducible_and_only_accepts_rules(self):
        rule = dict(userVersion=30, schemaId="a"*64, adapter="AntigravityProxyV1", minClient="4.0.48")
        catalog = dict(revision=1, format=1, domain="cr-switch.database-compatibility", rules=[rule])
        raw = self.catalog.canonical_payload(catalog)
        self.assertEqual(raw, self.catalog.canonical_payload(dict(reversed(list(catalog.items())))))
        for field, value in (("schemaId", "unsafe"), ("minClient", "latest"), ("userVersion", 29),
                             ("adapter", ""), ("handler", "unknown"), ("userVersion", True)):
            with self.subTest(field=field), self.assertRaises(ValueError):
                self.catalog.canonical_payload({**catalog, "rules": [{**rule, field: value}]})
        with self.assertRaises(ValueError):
            self.catalog.canonical_payload({**catalog, "rules": [rule, rule]})

    def test_sign_command_roundtrips_disposable_tauri_secret(self):
        directory = Path(self.tmp.name)
        private_key = directory / "disposable"
        env = {name: value for name, value in os.environ.items() if not name.startswith("TAURI_SIGNING_")}
        with mock.patch.dict(os.environ, env, clear=True):
            subprocess.run(["node", "node_modules/@tauri-apps/cli/tauri.js", "signer", "generate",
                            "--ci", "--write-keys", str(private_key), "--password", ""], check=True,
                           stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
            b64key = private_key.with_suffix(".pub").read_text().strip()
            self.key.write_bytes(base64.b64decode(b64key))
            config = directory / "tauri.conf.json"
            config.write_text(json.dumps({"plugins": {"updater": {"pubkey": b64key}}}))
            source = FIXTURES.parents[3] / "deploy/cr-switch-download/catalog.json"
            output = directory / "catalog.json"
            with mock.patch.object(self.catalog, "TAURI_CONFIG", config), mock.patch.dict(
                os.environ, {"TAURI_SIGNING_PRIVATE_KEY_PATH": str(private_key), "TAURI_SIGNING_PRIVATE_KEY_PASSWORD": ""}
            ):
                self.catalog.sign_catalog(source, output, "4.0.48")
            catalog, payload = self.catalog.verify_envelope(output.read_bytes(), self.key)
            self.assertEqual(payload, self.catalog.canonical_payload(json.loads(source.read_bytes())))
            self.assertEqual(catalog["revision"], 1)

    def test_rejects_untrusted_key_duplicate_envelope_keys_and_large_data(self):
        envelope = (FIXTURES / "revision-1.json").read_bytes()
        production = json.loads((FIXTURES.parents[2] / "tauri.conf.json").read_bytes())["plugins"]["updater"]
        self.key.write_bytes(base64.b64decode(production["pubkey"]))
        with self.assertRaises(ValueError):
            self.catalog.verify_envelope(envelope, self.key)
        self.key.write_bytes(base64.b64decode((FIXTURES / "test-key.b64").read_bytes()))
        for candidate in (b'{"payload":"ignored",' + envelope[1:], envelope+b" "*262144):
            with self.assertRaises(ValueError):
                self.catalog.verify_envelope(candidate, self.key)


if __name__ == "__main__":
    unittest.main()
