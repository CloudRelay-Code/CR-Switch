import base64
import gzip
import hashlib
import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

import claude_official as claude


VARIANTS = (
    ("darwin", "universal", "dmg", "mac", "Claude-mac-universal.dmg"),
    ("win32", "x64", "msix", "win-x64", "Claude-win-x64.msix"),
    ("win32", "arm64", "msix", "win-arm64", "Claude-win-arm64.msix"),
    ("linux", "x64", "deb", "linux-x64", "Claude-linux-x64.deb"),
    ("linux", "arm64", "deb", "linux-arm64", "Claude-linux-arm64.deb"),
)


class ClaudeOfficialTests(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name)
        self.stage = self.root / "staging"
        self.stage.mkdir()
        self.release_urls = {}
        self.payload = {}
        self.versions = {alias: "6.42.5" for _, _, _, alias, _ in VARIANTS}
        self.versions["win-arm64"] = "6.100.1"
        for platform, arch, extension, alias, name in VARIANTS:
            variant = f"{platform}/{arch}/{extension}"
            version = self.versions[alias]
            url = (
                f"https://downloads.claude.ai/releases/{platform}/{arch}/{version}/"
                f"Claude-4187abc.{extension}"
            )
            self.release_urls[variant] = url
            self.payload[url] = f"original bytes for {name}".encode()

        self.signed = b"original signed release bytes"
        self.indexes = {}
        self.release = "Date: Mon, 01 Jan 2024 00:00:00 +0000\nSHA256:\n"
        for upstream_arch, deb_arch in (("x64", "amd64"), ("arm64", "arm64")):
            payload = self.payload[self.release_urls[f"linux/{upstream_arch}/deb"]]
            index = gzip.compress(
                (
                    "Package: claude-desktop\nVersion: 6.42.5\n"
                    f"Architecture: {deb_arch}\nFilename: pool/claude-desktop_{deb_arch}.deb\n"
                    f"Size: {len(payload)}\nSHA256: {hashlib.sha256(payload).hexdigest()}\n\n"
                ).encode(),
                mtime=0,
            )
            self.indexes[deb_arch] = index
            self.release += (
                f" {hashlib.sha256(index).hexdigest()} {len(index)} main/binary-{deb_arch}/Packages.gz\n"
            )

        for method, side_effect in (
            ("probe", self.probe_fixture),
            ("get", self.get_fixture),
            ("download", self.download_fixture),
        ):
            context = patch.object(claude, method, side_effect=side_effect)
            context.start()
            self.addCleanup(context.stop)

    def probe_fixture(self, request, hosts, method):
        self.assertEqual(method, "GET")
        base = "https://api.anthropic.com/api/desktop/"
        self.assertTrue(request.startswith(base))
        url = self.release_urls[request.removeprefix(base).removesuffix("/latest/redirect")]
        payload = self.payload[url]
        md5 = base64.b64encode(hashlib.md5(payload).digest()).decode()
        return url, {
            "content-length": str(len(payload)),
            "x-goog-hash": f"crc32c=AAAAAA==, md5={md5}",
        }

    def get_fixture(self, url, hosts, limit):
        if url.endswith("/InRelease"):
            return self.signed
        arch = url.split("/binary-")[1].split("/")[0]
        return self.indexes[arch]

    def download_fixture(self, url, hosts, destination, size, sha256=None, *, md5, previous):
        payload = self.payload[url]
        result = hashlib.sha256(payload).hexdigest()
        self.assertEqual(len(payload), size)
        self.assertEqual(hashlib.md5(payload).hexdigest(), md5)
        self.assertEqual(sha256, result if url.endswith(".deb") else None)
        destination.write_bytes(payload)
        return result

    def test_prepares_all_variants_with_original_apt_proofs(self):
        with patch.object(claude, "_verify_inrelease", return_value=self.release):
            version, aliases = claude.prepare(self.stage, None)

        self.assertEqual(version, "6.100.1")
        expected = {alias: name for _, _, _, alias, name in VARIANTS}
        self.assertEqual(aliases, expected | {"manifest": "release-manifest.json"})
        self.assertEqual((self.stage / "InRelease").read_bytes(), self.signed)
        for arch in ("amd64", "arm64"):
            self.assertEqual((self.stage / f"Packages-{arch}.gz").read_bytes(), self.indexes[arch])

        manifest = json.loads((self.stage / "release-manifest.json").read_text())
        self.assertEqual(manifest["schemaVersion"], 2)
        self.assertEqual(manifest["sources"]["windows"]["arm64"]["version"], "6.100.1")
        self.assertEqual(manifest["sources"]["windows"]["x64"]["version"], "6.42.5")
        for platform in manifest["sources"].values():
            for entry in platform.values():
                payload = (self.stage / entry["assetName"]).read_bytes()
                self.assertEqual(entry["contentLength"], len(payload))
                self.assertEqual(entry["sha256"], hashlib.sha256(payload).hexdigest())

    def test_describes_installers_as_downloadable_platform_packages(self):
        self.assertEqual({claude.describe(name)[0] for _, _, _, _, name in VARIANTS}, {
            "macOS", "Windows", "Linux"
        })
        for _, _, _, _, name in VARIANTS:
            self.assertEqual(claude.describe(name)[2], "installer")
        self.assertIsNone(claude.describe("InRelease"))

    def test_bad_apt_index_prevents_downloads(self):
        self.indexes["arm64"] += b"changed"
        with patch.object(claude, "_verify_inrelease", return_value=self.release):
            with self.assertRaisesRegex(RuntimeError, "arm64"):
                claude.prepare(self.stage, None)
        claude.download.assert_not_called()

    def test_per_variant_downgrade_prevents_downloads(self):
        with patch.object(claude, "_verify_inrelease", return_value=self.release):
            claude.prepare(self.stage, None)
        manifest_path = self.stage / "release-manifest.json"
        prior = json.loads(manifest_path.read_text())
        prior["sources"]["windows"]["x64"]["version"] = "6.43.0"
        manifest_path.write_text(json.dumps(prior))

        new_stage = self.root / "new-stage"
        new_stage.mkdir()
        claude.download.reset_mock()
        with self.assertRaisesRegex(RuntimeError, "win-x64.*downgrade|downgrade.*win-x64"):
            claude.prepare(new_stage, self.stage)
        claude.download.assert_not_called()

    def test_signed_proof_requires_the_pinned_key_and_original_bytes(self):
        fixtures = (
            Path(__file__).resolve().parents[2] / "src-tauri/src/services/desktop_apps/linux/fixtures"
        )
        proof = (fixtures / "InRelease").read_bytes()
        with self.assertRaises(RuntimeError):
            claude._verify_inrelease(proof)
        with (
            patch.object(claude, "APT_KEY", fixtures / "test-key.gpg"),
            patch.object(claude, "APT_FINGERPRINT", "D1C70FFECA41C86DB3462F497E2E42EF7696227E"),
        ):
            self.assertIn("Origin: Fixture", claude._verify_inrelease(proof))
            with self.assertRaises(RuntimeError):
                claude._verify_inrelease(proof.replace(b"Origin: Fixture", b"Origin: Changed"))


if __name__ == "__main__":
    unittest.main()
