"""Mirror current public CloudRelay packages from R2 on the KR download host."""

import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
from urllib.parse import quote, unquote, urlsplit


R2 = "https://downloads.vpsairobot.com"
FEEDS = {
    "cr-switch": ("update.json", "latest.json"),
    "cr-code": ("update.json", "cr-code-update.json"),
    "cursor-byok": ("update.json", "latest.json", "portable-latest.json"),
}
RELEASE = re.compile(r"v([0-9]+)\.([0-9]+)\.([0-9]+)")
FILENAME = re.compile(r"[A-Za-z0-9_][A-Za-z0-9_.+-]*")
MAX_PACKAGE_BYTES = 1024 * 1024 * 1024
CURL = ["curl", "--fail", "--silent", "--show-error", "--connect-timeout", "5"]


def release_files(product):
    manifests = {}
    files = {}
    for feed in FEEDS[product]:
        raw = subprocess.run(
            [*CURL, "--max-time", "30", "--max-filesize", "1048576",
             f"{R2}/{product}/latest/{feed}"],
            stdout=subprocess.PIPE, check=True,
        ).stdout
        if len(raw) > 1024 * 1024:
            raise ValueError(f"Manifest exceeds the size limit: {feed}")
        manifest = json.loads(raw)
        manifests[feed] = raw
        version = f"v{manifest['version']}"
        if not RELEASE.fullmatch(version):
            raise ValueError(f"Invalid release version in {feed}")
        prefix = f"/{product}/releases/{version}/"
        if feed == "cr-code-update.json":
            name = "CR-Code-Android.apk"
            asset = manifest["assets"][name]
            files.setdefault(prefix + name, (int(asset["size"]), asset["sha256"]))
            continue
        for asset in manifest["platforms"].values():
            path = urlsplit(asset["url"]).path
            name = unquote(path.removeprefix(prefix))
            if not FILENAME.fullmatch(name) or asset["url"] != R2 + prefix + quote(name):
                raise ValueError(f"Unexpected package URL in {feed}")
            record = (None, None)
            if feed == "update.json":
                record = (int(asset["size"]), asset["checksum"].removeprefix("sha256:"))
            files.setdefault(path, record)
    return manifests, files


def mirror_package(root, path, size, checksum):
    destination = root / path.lstrip("/")
    if destination.is_file() and (size is None or destination.stat().st_size == size):
        return
    destination.parent.mkdir(parents=True, exist_ok=True)
    descriptor, name = tempfile.mkstemp(prefix=".incoming-", dir=destination.parent)
    os.close(descriptor)
    staged = Path(name)
    try:
        headers = subprocess.run(
            [*CURL, "--max-time", "600", "--speed-time", "30", "--speed-limit", "1024",
             "--max-filesize", str(MAX_PACKAGE_BYTES), "--dump-header", "-",
             "--output", str(staged), R2 + path],
            stdout=subprocess.PIPE, check=True,
        ).stdout.decode("iso-8859-1")
        length = staged.stat().st_size
        if not 0 < length <= MAX_PACKAGE_BYTES or (size is not None and length != size):
            raise ValueError(f"Unexpected download length for {path}")
        ranges = re.findall(r"^Content-Range: (.+)\r?$", headers, re.IGNORECASE | re.MULTILINE)
        if ranges and ranges[-1].strip() != f"bytes 0-{length - 1}/{length}":
            raise ValueError(f"Received a partial package for {path}")
        if checksum is not None:
            digest = hashlib.sha256()
            with staged.open("rb") as source:
                for block in iter(lambda: source.read(1024 * 1024), b""):
                    digest.update(block)
            if digest.hexdigest() != checksum:
                raise ValueError(f"Package verification failed for {path}")
        staged.chmod(0o644)
        staged.replace(destination)
        print(f"Mirrored {path} ({length} bytes)", flush=True)
    finally:
        staged.unlink(missing_ok=True)


def sync_product(root, product):
    manifests, files = release_files(product)
    if not files:
        raise ValueError("Empty package listing")
    for path, (size, checksum) in files.items():
        mirror_package(root, path, size, checksum)

    latest = root / product / "latest"
    latest.mkdir(parents=True, exist_ok=True)
    for name, data in manifests.items():
        with tempfile.NamedTemporaryFile(dir=latest, prefix=".incoming-", delete=False) as output:
            staged = Path(output.name)
            output.write(data)
        try:
            staged.chmod(0o644)
            staged.replace(latest / name)
        finally:
            staged.unlink(missing_ok=True)

    advertised = {Path(path).parent.name for path in files}
    release_dir = root / product / "releases"
    versions = {
        path: tuple(map(int, match.groups()))
        for path in release_dir.iterdir()
        if (match := RELEASE.fullmatch(path.name)) and path.is_dir() and not path.is_symlink()
    }
    for path in sorted(versions, key=versions.get, reverse=True)[2:]:
        if path.name not in advertised:
            shutil.rmtree(path)
    print(f"{product}: {len(files)} packages available", flush=True)


def main(root):
    success = True
    for product in FEEDS:
        try:
            sync_product(root, product)
        except (OSError, ValueError, KeyError, TypeError, subprocess.CalledProcessError) as error:
            print(f"{product}: {error}", file=sys.stderr)
            success = False
    return 0 if success else 1


if __name__ == "__main__":
    sys.exit(main(Path(sys.argv[1])))
