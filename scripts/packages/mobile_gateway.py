"""Stage signed, separately downloadable CR-Code gateways. Does not upload files."""

import argparse
import base64
import hashlib
import json
from pathlib import Path
import tempfile
from zipfile import ZipFile, ZIP_DEFLATED

from release import TAURI_CONFIG, read_json, sign_package, version_tuple
from schema_catalog import public_key_line

TARGETS = {"windows-amd64", "linux-amd64", "macos-universal"}


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def package(target, source, output):
    if target not in TARGETS:
        raise ValueError(f"Unsupported gateway platform {target}")
    exe = "cr-code.exe" if target == "windows-amd64" else "cr-code"
    archive = output / f"cr-code-{target}.zip"
    with ZipFile(archive, "x", ZIP_DEFLATED) as bundle:
        for name in ("LICENSE", "NOTICE.md", exe):
            path = source / name
            limit = 256 if name == exe else 4
            if path.is_symlink() or not path.is_file() or not 0 < path.stat().st_size <= limit * 1024**2:
                raise ValueError(f"Missing or invalid {path}")
            bundle.write(path, name)
    size = archive.stat().st_size
    if size > 128 * 1024**2:
        raise ValueError(f"Oversized gateway archive {archive}")
    return {"sha256": digest(archive), "size": size, "executable": digest(source / exe)}


def stage(version, sources, output):
    version_tuple(version)
    if not sources or not sources.keys() <= TARGETS:
        raise ValueError("Expected a supported target and its gateway directory")
    directory = output / "cr-code" / "releases" / f"v{version}"
    directory.mkdir(parents=True, exist_ok=False)
    assets = {name: package(name, path, directory) for name, path in sorted(sources.items())}
    manifest = {"domain": "cr-switch.cr-code-gateway", "format": 1, "version": version, "targets": assets}
    payload = json.dumps(manifest, sort_keys=True, separators=(",", ":")).encode("ascii")
    with tempfile.TemporaryDirectory() as temp:
        public = Path(temp) / "updater.pub"
        public.write_bytes(base64.b64decode(read_json(TAURI_CONFIG)["plugins"]["updater"]["pubkey"], validate=True))
        path = Path(temp) / "gateway-v1.payload.json"
        path.write_bytes(payload)
        signature = sign_package(path, version, public_key_line(public))
    envelope = {"payload": base64.b64encode(payload).decode("ascii"), "signature": signature}
    latest = output / "cr-code" / "latest" / "gateway-v1.json"
    latest.parent.mkdir(parents=True, exist_ok=True)
    with latest.open("x", encoding="ascii") as out:
        json.dump(envelope, out, separators=(",", ":"))
    return latest


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("version")
    parser.add_argument("output", type=Path)
    parser.add_argument("--target", action="append", required=True, metavar="PLATFORM=DIR")
    args = parser.parse_args()
    try:
        sources = {}
        for target in args.target:
            name, directory = target.split("=", 1)
            if not directory or name in sources:
                raise ValueError(f"Invalid or duplicate target {name}")
            sources[name] = Path(directory)
        print(stage(args.version, sources, args.output))
    except (OSError, ValueError) as error:
        parser.error(str(error))


if __name__ == "__main__":
    main()
