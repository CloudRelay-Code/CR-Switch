"""Exercise the KR publication contract with disposable signing keys and sites."""

import base64
from concurrent.futures import ThreadPoolExecutor
import io
import json
import os
from pathlib import Path
import shutil
import socket
import subprocess
import sys
import tarfile
import tempfile
import time
import unittest
from unittest import mock
from urllib.error import HTTPError, URLError
from urllib.request import Request, urlopen

REPO = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(REPO / "scripts/packages"))
import release
import schema_catalog


class PublishTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.temp = tempfile.TemporaryDirectory()
        cls.addClassCleanup(cls.temp.cleanup)
        cls.fixture = Path(cls.temp.name)
        key = cls.fixture / "test-key"
        env = {k: v for k, v in os.environ.items() if not k.startswith("TAURI_SIGNING_")}
        subprocess.run(["node", "node_modules/@tauri-apps/cli/tauri.js", "signer", "generate",
                        "--ci", "--write-keys", str(key), "--password", ""], env=env,
                       check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        cls.signing = {**env, "TAURI_SIGNING_PRIVATE_KEY_PATH": str(key), "TAURI_SIGNING_PRIVATE_KEY_PASSWORD": ""}
        cls.public = cls.fixture / "public.key"
        cls.public.write_bytes(base64.b64decode(key.with_suffix(".pub").read_bytes()))
        cls.public_line = schema_catalog.public_key_line(cls.public)

    def setUp(self):
        import publish
        self.publish = publish
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.work = Path(self.temp.name)
        self.site = self.work / "publish"
        self.site.mkdir()

    def app(self, version, variant="original"):
        assets = self.fixture / (version + "-" + variant)
        if not assets.exists():
            assets.mkdir()
            for suffix in {*release.UPDATE_PACKAGES.values(), *release.OTHER_PACKAGES}:
                name = f"CR-Switch-v{version}-{suffix}"
                (assets / name).write_bytes((variant + ":" + name + "\n").encode() * 16)
            with mock.patch.dict(os.environ, self.signing, clear=True):
                notes = {language: f"# CR-Switch {version}\n\nfull text for {language}\n" for language in ("zh", "en", "ja")}
                release.prepare_assets(assets, version, "a" * 40, f"cr-v{version}", self.public_line, notes)
        return assets

    def catalog(self, revision, char="a"):
        source = self.work / f"payload-{revision}-{char}.json"
        payload = schema_catalog.canonical_payload({
            "domain": schema_catalog.DOMAIN, "format": 1, "revision": revision,
            "rules": [{"userVersion": 31, "schemaId": char*64, "minClient": "1.0.0", "adapter": "AntigravityProxyV1"}]
        })
        source.write_bytes(payload)
        with mock.patch.dict(os.environ, self.signing, clear=True):
            signature = release.sign_package(source, "1.0.0", self.public_line)
        envelope = source.with_suffix(".envelope")
        envelope.write_text(json.dumps({"signature": signature, "payload": base64.b64encode(payload).decode()}))
        return envelope

    def publish_app(self, version):
        key = self.publish.stage(self.site, self.public, "app", self.app(version))
        self.publish.promote(self.site, self.public, "app", key)
        return key

    def publish_catalog(self, revision):
        key = self.publish.stage(self.site, self.public, "catalog", self.catalog(revision))
        self.publish.promote(self.site, self.public, "catalog", key)
        return key

    def test_missing_asset_keeps_previous_application_current(self):
        first = self.publish_app("4.0.48")
        assets = shutil.copytree(self.app("4.0.49"), self.work / "damaged")
        package = assets / "CR-Switch-v4.0.49-Windows-Portable.zip"
        package.unlink()
        with self.assertRaises(ValueError):
            self.publish.stage(self.site, self.public, "app", assets)
        self.assertEqual((self.site / ".app-current").resolve().name, "app-" + first)
        latest = json.loads((self.site / ".app-current/latest.json").read_bytes())
        self.assertEqual(latest["version"], "4.0.48")

    def test_complete_localized_release_notes_remain_at_the_version_url(self):
        first = self.publish_app("4.0.48")
        home = (self.site/".app-current/index.html").read_bytes()
        stable = self.site / "releases/4.0.48/index.html"
        self.assertTrue(stable.is_file(), "The first version needs a permanent, verified public notes page")
        self.assertEqual(stable.read_bytes(), home)
        manifest = json.loads((self.site / "files/apps" / first / "downloads.json").read_bytes())
        for language in ("zh", "en", "ja"):
            page = home.decode()
            self.assertIn(f'id="release-notes-{language}"', page)
            self.assertIn("full text for " + language, page)
            self.assertIn("full text for " + language, manifest["notes"][language])
        self.publish_app("4.0.49")
        self.assertEqual(stable.read_bytes(), home)
        index = (self.site/".app-current/releases.html").read_text()
        self.assertIn("/releases/4.0.48/", index)
        self.assertIn("/releases/4.0.49/", index)

    def test_catalog_revision_is_independent_of_app_release(self):
        self.publish_app("4.0.48")
        original = (self.site / ".app-current/latest.json").read_bytes()
        self.publish_catalog(1)
        self.publish_catalog(2)
        for rev, char in [(1, "a"), (2, "b")]:
            with self.assertRaises(ValueError):
                key = self.publish.stage(self.site, self.public, "catalog", self.catalog(rev, char))
                self.publish.promote(self.site, self.public, "catalog", key)
        self.assertEqual(original, (self.site / ".app-current/latest.json").read_bytes())
        kept = (self.site / ".catalog-current/compatibility-v1.json").read_bytes()
        self.publish_app("4.0.49")
        self.assertEqual(kept, (self.site / ".catalog-current/compatibility-v1.json").read_bytes())

    def test_public_assets_match_the_signed_private_build(self):
        src = self.app("4.0.48")
        key = self.publish_app("4.0.48")
        files = self.site / "files/apps" / key
        self.assertEqual({p.name for p in src.iterdir()}, {p.name for p in files.iterdir()})
        for file in src.iterdir():
            self.assertEqual(file.read_bytes(), (files/file.name).read_bytes())
        downloads = json.loads((files / "downloads.json").read_bytes())
        page = (self.site / ".app-current/index.html").read_text()
        self.assertEqual(len(downloads["files"]), len(set(release.UPDATE_PACKAGES.values()) | set(release.OTHER_PACKAGES)))
        for row in downloads["files"]:
            self.assertIn(row["url"], page)
            self.assertGreater(row["size"], 0)
            self.assertIn(row["signature"], (files / (row["name"] + ".sig")).read_text())
        self.assertIn("SHA256SUMS", page)
        self.assertIn("downloads.json.sig", page)
        latest = json.loads((self.site / ".app-current/latest.json").read_bytes())
        self.assertIn("windows-x86_64", latest["platforms"])
        self.assertEqual(latest["platforms"]["windows-x86_64"], latest["platforms"]["windows-x86_64-msi"])

    def test_duplicate_publication_is_idempotent_and_concurrent(self):
        def publish_once(_):
            return self.publish_app("4.0.48")
        self.app("4.0.48")
        with ThreadPoolExecutor(max_workers=3) as pool:
            keys = list(pool.map(publish_once, range(3)))
        self.assertEqual(len(set(keys)), 1)
        self.assertEqual(len(list((self.site / ".snapshots").iterdir())), 1)
        with self.assertRaises(ValueError):
            other = self.publish.stage(self.site, self.public, "app", self.app("4.0.48", "different"))
            self.publish.promote(self.site, self.public, "app", other)
        self.assertEqual((self.site/".app-current").resolve().name, "app-" + keys[0])

    def test_promotion_rechecks_signatures_and_survives_interrupted_switch(self):
        first = self.publish_app("4.0.48")
        second = self.publish.stage(self.site, self.public, "app", self.app("4.0.49"))
        staged = self.site / ".staging" / ("app-" + second)
        name = "CR-Switch-v4.0.49-Windows.msi"
        (staged / name).write_bytes(b"changed after upload")
        release.hashes(staged)
        with self.assertRaises(ValueError):
            self.publish.promote(self.site, self.public, "app", second)
        self.assertEqual((self.site/".app-current").resolve().name, "app-" + first)
        shutil.rmtree(staged)
        self.publish.stage(self.site, self.public, "app", self.app("4.0.49"))
        with mock.patch.object(self.publish, "switch_current", side_effect=OSError("simulated interruption")):
            with self.assertRaises(OSError):
                self.publish.promote(self.site, self.public, "app", second)
        self.assertEqual((self.site/".app-current").resolve().name, "app-" + first)
        self.publish.promote(self.site, self.public, "app", second)
        with self.assertRaises(ValueError):
            self.publish.promote(self.site, self.public, "app", first)
        self.publish.promote(self.site, self.public, "app", first, rollback=True)
        self.assertEqual((self.site/".app-current").resolve().name, "app-" + first)

    def test_rejects_version_mismatch_unexpected_names_links_and_foreign_urls(self):
        for mode in ("version", "name", "file-link", "feed"):
            with self.subTest(mode=mode):
                assets = shutil.copytree(self.app("4.0.48"), self.work / mode)
                package = assets / "CR-Switch-v4.0.48-Windows.msi"
                if mode == "version":
                    with mock.patch.dict(os.environ, self.signing, clear=True):
                        release.sign_package(package, "4.0.47", self.public_line)
                if mode == "name":
                    (assets/"unexpected.txt").touch()
                if mode == "file-link":
                    package.unlink()
                    package.symlink_to(self.app("4.0.48") / package.name)
                if mode == "feed":
                    latest = json.loads((assets/"latest.json").read_bytes())
                    latest["platforms"]["windows-x86_64"]["url"] = "https://invalid.example/file"
                    (assets/"latest.json").write_text(json.dumps(latest))
                release.hashes(assets)
                with self.assertRaises(ValueError):
                    self.publish.stage(self.site, self.public, "app", assets)

    def test_feed_byte_changes_are_rejected_even_after_rehashing(self):
        assets = shutil.copytree(self.app("4.0.48"), self.work / "reformatted")
        latest = assets / "latest.json"
        latest.write_bytes(latest.read_bytes() + b" ")
        seal = assets / "SHA256SUMS.sig"
        signature = seal.read_bytes()
        seal.unlink()
        release.hashes(assets)
        seal.write_bytes(signature)
        with self.assertRaises(ValueError):
            self.publish.stage(self.site, self.public, "app", assets)

    def test_restricted_receiver_rejects_unlisted_paths_before_writing(self):
        original = self.catalog(1)
        buf = io.BytesIO()
        with tarfile.open(fileobj=buf, mode="w", format=tarfile.USTAR_FORMAT) as tar:
            tar.add(original, arcname="compatibility-v1.json")
        self.publish.receive(self.site, self.public, "catalog", io.BytesIO(buf.getvalue()))
        before = (self.site/".catalog-current/compatibility-v1.json").read_bytes()
        for name in ("../escape", "nested/escape", "--unexpected"):
            buf = io.BytesIO()
            with tarfile.open(fileobj=buf, mode="w", format=tarfile.USTAR_FORMAT) as tar:
                tar.add(original, arcname=name)
            with self.assertRaises(ValueError):
                self.publish.receive(self.site, self.public, "catalog", io.BytesIO(buf.getvalue()))
        self.assertEqual(before, (self.site/".catalog-current/compatibility-v1.json").read_bytes())

    def test_private_release_tag_checks_follow_authenticated_refs(self):
        sha, tag = "a" * 40, "cr-v4.0.49"
        refs = [{"ref": "refs/tags/" + tag, "object": {"type": "tag", "sha": "b" * 40}}]
        def lookup(*args):
            if "matching-refs" in args[-1]:
                return json.dumps(refs)
            return json.dumps({"object": {"type": "commit", "sha": sha}})
        with mock.patch.object(release, "gh", side_effect=lookup), mock.patch.object(
                release.subprocess, "check_output", side_effect=AssertionError("Private repository requires authenticated tag lookup")):
            release.check_tag("fixture/private", tag, sha)
            with self.assertRaises(ValueError):
                release.check_tag("fixture/private", tag, "c" * 40)
            refs.clear()
            release.check_tag("fixture/private", tag, sha)

    def test_restricted_receiver_refuses_extended_tar_headers(self):
        source = self.catalog(1)
        buf = io.BytesIO()
        with tarfile.open(fileobj=buf, mode="w", format=tarfile.PAX_FORMAT) as tar:
            info = tar.gettarinfo(str(source), arcname="compatibility-v1.json")
            info.pax_headers = {"comment": "unsupported extended metadata"}
            with source.open("rb") as handle:
                tar.addfile(info, handle)
        with self.assertRaises(ValueError):
            self.publish.receive(self.site, self.public, "catalog", io.BytesIO(buf.getvalue()))
        self.assertFalse((self.site/".catalog-current").exists())

    def test_ci_transport_streams_the_force_command_without_exporting_secrets(self):
        upload = self.work / "to-send"
        upload.mkdir()
        shutil.copyfile(self.catalog(1), upload / "compatibility-v1.json")
        shim = self.work / "bin"
        shim.mkdir()
        ssh = shim / "ssh"
        ssh.write_text("""#!/usr/bin/env bash
set -eu
[[ -z "${CR_SWITCH_KR_SSH_KEY+x}" && -z "${CR_SWITCH_KR_KNOWN_HOSTS+x}" ]]
export SSH_ORIGINAL_COMMAND="${!#}"
exec python3 -B "$RECEIVER" --root "$SITE" --public-key "$TEST_KEY" receive
""")
        ssh.chmod(0o755)
        env = {**os.environ, "PATH": str(shim) + os.pathsep + os.environ["PATH"],
               "CR_SWITCH_KR_SSH_TARGET": "fixture@kr.example", "CR_SWITCH_KR_SSH_KEY": "dummy-key",
               "CR_SWITCH_KR_KNOWN_HOSTS": "kr.example dummy-host-key", "RECEIVER": self.publish.__file__,
               "SITE": str(self.site), "TEST_KEY": str(self.public)}
        result = subprocess.run(["bash", "deploy/cr-switch-download/upload.sh", "catalog", str(upload)],
                                env=env, stdout=subprocess.PIPE, stderr=subprocess.PIPE, check=False)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertNotIn(b"dummy-key", result.stdout + result.stderr)
        self.assertEqual((self.site/".catalog-current/compatibility-v1.json").read_bytes(),
                         (upload/"compatibility-v1.json").read_bytes())

    @unittest.skipUnless(shutil.which("caddy"), "Caddy is needed for public HTTP acceptance")
    def test_public_routes_support_anonymous_get_and_ranges(self):
        app = self.publish_app("4.0.48")
        self.publish_catalog(1)
        with socket.socket() as sock:
            sock.bind(("127.0.0.1", 0))
            port = sock.getsockname()[1]
        site_config = (Path(__file__).with_name("Caddyfile")).read_text().replace(
            "cr-switch-download.cloudrelay.cn", f"http://127.0.0.1:{port}").replace(
            "/mnt/data/cloudrelay-app-mirror/public/cr-switch", str(self.site))
        config = self.work / "Caddyfile"
        config.write_text("{\n admin off\n}\n" + site_config)
        with subprocess.Popen(["caddy", "run", "--config", str(config), "--adapter", "caddyfile"],
                              stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL) as server:
            try:
                base = f"http://127.0.0.1:{port}"
                for _ in range(80):
                    try:
                        with urlopen(base + "/", timeout=1) as response:
                            self.assertIn(b"CR-Switch", response.read())
                        break
                    except URLError:
                        if server.poll() is not None:
                            self.fail("Caddy failed to start")
                        time.sleep(.05)
                else:
                    self.fail("Caddy did not accept a local connection")
                for route in ("/latest.json", "/database/compatibility-v1.json", "/releases/"):
                    with urlopen(base + route) as response:
                        self.assertEqual(response.status, 200)
                        self.assertEqual(response.headers["Cache-Control"], "no-cache")
                with urlopen(base + "/releases/4.0.48/") as response:
                    self.assertIn(b'id="release-notes-en"', response.read())
                    self.assertIn("immutable", response.headers["Cache-Control"])
                name = "CR-Switch-v4.0.48-Windows-Portable.zip"
                request = Request(base + f"/files/apps/{app}/{name}", headers={"Range": "bytes=0-31"})
                with urlopen(request) as response:
                    self.assertEqual(response.status, 206)
                    self.assertEqual(response.read(), (self.app("4.0.48")/name).read_bytes()[:32])
                    self.assertIn("immutable", response.headers["Cache-Control"])
                with self.assertRaises(HTTPError) as error:
                    urlopen(base + "/.staging/")
                self.assertEqual(error.exception.code, 404)
            finally:
                server.terminate()
                server.wait(timeout=5)


if __name__ == "__main__":
    unittest.main()
