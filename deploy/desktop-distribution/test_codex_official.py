import base64
import hashlib
import json
from pathlib import Path
from struct import pack
from tempfile import TemporaryDirectory
from threading import Barrier, Lock
from types import SimpleNamespace
import unittest
from unittest.mock import patch
from zipfile import ZIP_DEFLATED, ZipFile

import codex_official as codex


class CodexOfficialTest(unittest.TestCase):
    def test_sparkle_verification_rejects_modified_bytes(self):
        key = bytes.fromhex("3d4017c3e843895a92b70aa74d1b7ebc9c982ccf2ec4968cc0cd55f12af4660c")
        signature = base64.b64encode(bytes.fromhex(
            "92a009a9f0d4cab8720e820b5f642540a2b27b5416503f8fb3762223ebdb69da08"
            "5ac1e43e15996e458f3613d0f11d8c387b2eaeb4302aeeb00d291612bb0c00"
        )).decode()
        with TemporaryDirectory() as work, patch.object(codex, "SPARKLE_KEY", key):
            archive = Path(work) / "test.zip"
            archive.write_bytes(b"r")
            codex.verify_sparkle(archive, signature)
            archive.write_bytes(b"R")
            with self.assertRaisesRegex(ValueError, "Sparkle signature"):
                codex.verify_sparkle(archive, signature)

    def test_appcast_uses_highest_valid_build_and_ignores_old_items(self):
        metadata = b'''<rss xmlns:sparkle="http://www.andymatuschak.org/xml-namespaces/sparkle">
        <channel>
          <item><sparkle:version>30866</sparkle:version><sparkle:shortVersionString>26.1120.50957</sparkle:shortVersionString></item>
          <item><sparkle:version>32706</sparkle:version><sparkle:shortVersionString>26.1123.91003</sparkle:shortVersionString><sparkle:hardwareRequirements>arm64</sparkle:hardwareRequirements></item>
        </channel></rss>'''
        release = codex.load_mac_feed(metadata, "arm64")
        self.assertEqual((release.build, release.version), (32706, "26.1123.91003"))
        self.assertEqual(len(release.tree.findall("./channel/item")), 1)
        with self.assertRaisesRegex(ValueError, "architecture"):
            codex.load_mac_feed(metadata, "x64")

    def test_microsoft_catalog_sha256_and_size_bind_to_exact_moniker(self):
        moniker = "OpenAI.Codex_26.1120.6357.0_x64__2p2nqsd0c76g0"
        catalog = {
            "PackageFormat": "Msix",
            "PackageFullName": moniker,
            "PackageFamilyName": "OpenAI.Codex_2p2nqsd0c76g0",
            "Architectures": ["x64"],
            "HashAlgorithm": "SHA256",
            "Hash": "cKCcAqDasUEf/0Km2eyK6KbvHANobAyP3P2/D8kNu9w=",
            "MaxDownloadSizeInBytes": 770050306,
        }
        payload = {"Product": {"DisplaySkuAvailabilities": [{"Sku": {"Properties": {"Packages": [catalog, catalog]}}}]}}
        records = codex.catalog_records(payload)
        self.assertEqual(len(records), 1)
        record = records[moniker]
        self.assertEqual(record["assetName"], f"{moniker}.Msix")
        self.assertEqual(record["contentLength"], 770050306)
        self.assertEqual(codex.windows_sha256(record), "70a09c02a0dab1411fff42a6d9ec8ae8a6ef1c03686c0c8fdcfdbf0fc90dbbdc")
        conflicting = dict(catalog, MaxDownloadSizeInBytes=1)
        payload["Product"]["DisplaySkuAvailabilities"][0]["Sku"]["Properties"]["Packages"].append(conflicting)
        with self.assertRaisesRegex(ValueError, "conflicting"):
            codex.catalog_records(payload)

    def test_windows_retains_previous_verified_msix_during_fe3_failure(self):
        with TemporaryDirectory() as work:
            root = Path(work)
            stage = root / "stage"
            previous = root / "previous"
            stage.mkdir()
            previous.mkdir()
            moniker = "OpenAI.Codex_26.1120.6357.0_x64__2p2nqsd0c76g0"
            filename = f"{moniker}.Msix"
            package = previous / filename
            with ZipFile(package, "w") as archive:
                archive.writestr("AppxManifest.xml", """<Package xmlns="http://schemas.microsoft.com/appx/manifest/foundation/windows10"><Identity Name="OpenAI.Codex" Publisher="CN=50BDFD77-8903-4850-9FFE-6E8522F64D5B" Version="26.1120.6357.0" ProcessorArchitecture="x64"/></Package>""")
                archive.writestr("AppxSignature.p7x", b"fixture")
            metadata = {
                "architecture": "x64",
                "downloadable": True,
                "version": "26.1120.6357.0",
                "appVersion": "26.1120.50957",
                "packageMoniker": moniker,
                "contentLength": package.stat().st_size,
                "catalog": {
                    "packageFamilyName": "OpenAI.Codex_2p2nqsd0c76g0",
                    "hashAlgorithm": "SHA256",
                    "hash": base64.b64encode(hashlib.sha256(package.read_bytes()).digest()).decode(),
                    "contentLength": package.stat().st_size,
                },
            }
            (previous / "mirror-manifest.json").write_text(json.dumps({
                "sources": {"windows": {"productId": "9PLM9XGG6VKS", "architectures": {"x64": metadata}}}
            }))
            newer = dict(metadata, version="26.1123.12123.0")
            with patch.object(codex, "resolve_store", side_effect=RuntimeError("temporary resolver error")) as resolver:
                record = codex.prepare_windows("x64", {moniker: newer}, stage, previous)
            resolver.assert_called_once_with("x64")
            self.assertEqual(record["assetName"], filename)
            self.assertEqual(record["version"], "26.1120.6357.0")
            self.assertEqual(record["appVersion"], "26.1120.50957")
            self.assertEqual((stage / filename).read_bytes(), package.read_bytes())


    def test_reads_windows_app_version_from_root_asar_package_json(self):
        package_json = b'{"name":"openai-codex-electron","version":"26.1120.50957"}'
        offset = 2 * 1024**2 + 3
        header = json.dumps({"files": {"package.json": {
            "offset": str(offset), "size": len(package_json),
        }}}).encode()
        padding = b"\0" * (-len(header) % 4)
        archive = pack("<IIII", 4, 8 + len(header) + len(padding), 4 + len(header) + len(padding), len(header))
        archive += header + padding + b"\0" * offset + package_json
        with TemporaryDirectory() as work:
            path = Path(work) / "official.Msix"
            with ZipFile(path, "w", compression=ZIP_DEFLATED) as package:
                package.writestr("app/resources/app.asar", archive)
            with ZipFile(path) as package:
                self.assertEqual(codex.read_windows_app_version(package), "26.1120.50957")


    def test_mac_asset_downloads_use_at_most_three_workers(self):
        body = b'archive'
        version = "26.1123.91003"
        signature = base64.b64encode(b"\0" * 64).decode()
        expected = {
            ("mac-arm64", "Codex-mac-arm64.dmg"),
            ("mac-intel", "Codex-mac-x64.dmg"),
            ("appcast.xml", "appcast.xml"),
            ("appcast-x64.xml", "appcast-x64.xml"),
        }

        def feed(url, _):
            arch = "x64" if url.endswith("appcast-x64.xml") else "arm64"
            name = f"ChatGPT-darwin-{arch}-{version}.zip"
            return f"""<rss xmlns:sparkle="{codex.SPARKLE_NS}"><channel><item>
            <sparkle:version>32706</sparkle:version><sparkle:shortVersionString>{version}</sparkle:shortVersionString>
            <enclosure url="{codex.OPENAI_BASE}{name}" length="{len(body)}" sparkle:edSignature="{signature}"/>
            </item></channel></rss>""".encode()

        started = Barrier(3, timeout=2)
        counter_lock = Lock()
        active = 0
        peak = 0
        count = 0

        def fetch(url, hosts, destination, size, *args, **kwargs):
            nonlocal active, peak, count
            with counter_lock:
                count += 1
                order = count
                active += 1
                peak = max(peak, active)
            try:
                if order <= 3:
                    started.wait()
                destination.write_bytes(body)
                return hashlib.sha256(body).hexdigest()
            finally:
                with counter_lock:
                    active -= 1

        with (
            TemporaryDirectory() as work,
            patch.object(codex, "get", side_effect=feed),
            patch.object(codex, "probe", return_value=("source", {"content-length": str(len(body))})),
            patch.object(codex, "download", side_effect=fetch),
            patch.object(codex, "verify_sparkle"),
            patch.object(codex, "disk_usage", return_value=SimpleNamespace(free=100 * 1024**3)),
        ):
            actual, _, aliases = codex.prepare_mac(Path(work), None, {})
        self.assertEqual(actual, version)
        self.assertEqual(set(aliases.items()), expected)
        self.assertEqual(count, 4)
        self.assertEqual(peak, 3)


if __name__ == "__main__":
    unittest.main()
