"""Helpers for package QA on disposable runners. No external Python dependencies."""
import hashlib
import json
import os
from pathlib import Path
import sqlite3
import subprocess
import sys

RELEASE = "https://github.com/farion1231/cc-switch/releases/download/v4.0.45"
# Digests published by the upstream release for the previous installation.
DIGESTS = {
    "Linux-arm64.AppImage": "122cb4d275670e74a55931c140d1800a439423faf51f7ec2815db62efc0d2de6",
    "Linux-x86_64.AppImage": "df641bceab11d4ec6197ff3b68758576d3cecc4d7b0d7b420d6ec7d056768ec6",
    "Linux-arm64.rpm": "5ac8eabf4a5baf08568b58405c3db2c27072c76166c4709952483ba3d9d9f0dc",
    "Linux-x86_64.rpm": "8913aef40e123e796b7eeeb2ee9cfce104768fa8ccb61a0fe7e15f3b6bf23597",
    "Linux-arm64.deb": "c99df3cd89d9eaa5d47e853163f8e1285eecc692d95db3ad0138f6e6f41f311f",
    "Linux-x86_64.deb": "5e83e29cab76106371d0dc6ec35b15f94174b87dc74fc82037f608a626ca7056",
    "macOS.zip": "123cbe16959e9351f551ed0d7fdd3c803623819c05d9687e6a06d454564548ff",
    "Windows-arm64.msi": "07281e03afb2d525f26c18a10d271016f934d283b6b321eaf530fba109cdfd67",
    "Windows.msi": "eb57b8c6caf61e51655382a09ce54066f8896610e6686ef256d23e1b1ad29302",
    "Windows-arm64-Portable.zip": "10b08f80d25b28778f2d3700e615b491b9c6348ecbcc58cc9f28d83a90290ca8",
    "Windows-Portable.zip": "67e042421b02f8ec379bce1e50ed7dbe543150c76e2501bfcf0a297a7f5feb24",
}


def digest(path):
    result = hashlib.sha256()
    with path.open("rb") as handle:
        for block in iter(lambda: handle.read(1024 * 1024), b""):
            result.update(block)
    return result.hexdigest()


def download(suffix):
    filename = "CC-Switch-v4.0.45-" + suffix
    dest = Path(os.environ["RUNNER_TEMP"]) / filename
    subprocess.run(["curl", "--fail", "--silent", "--show-error", "--location",
                    "--retry", "3", "-o", str(dest), f"{RELEASE}/{filename}"], check=True)
    if digest(dest) != DIGESTS[suffix]:
        raise ValueError(f"Unexpected SHA256 for {filename}")
    print(dest)


def fixture(create):
    # This fixture exercises the installer only. Application schema migration is tested in Rust.
    data = Path.home() / ".cc-switch"
    db = data / "cc-switch.db"
    settings = data / "settings.json"
    backup = data / "backups" / "ci-upgrade.db"
    before = Path(os.environ["RUNNER_TEMP"]) / "cr-switch-previous-data.json"
    if create:
        data.mkdir(exist_ok=False)
        backup.parent.mkdir()
        with sqlite3.connect(db) as connection:
            connection.executescript("CREATE TABLE fixture(id TEXT PRIMARY KEY);"
                                     "INSERT INTO fixture VALUES ('old-install');")
        settings.write_text('{"autoUpdateEnabled":true}\n', encoding="utf-8")
        backup.write_bytes(db.read_bytes())
        before.write_text(json.dumps({f.name: digest(f) for f in (db, settings, backup)}))
    else:
        saved = json.loads(before.read_text())
        if saved != {f.name: digest(f) for f in (db, settings, backup)}:
            raise ValueError("The package upgrade changed existing data or backups")


def hashes():
    assets = Path("release-assets")
    files = sorted(p for p in assets.iterdir() if p.is_file() and p.name != "SHA256SUMS")
    if not files:
        raise ValueError("No packages to hash")
    # GNU sha256sum treats a Windows CR before the newline as part of the filename.
    lines = (f"{digest(p)}  {p.name}\n" for p in files)
    (assets / "SHA256SUMS").write_bytes("".join(lines).encode("utf-8"))


if __name__ == "__main__":
    task = sys.argv[1]
    if task == "download":
        download(sys.argv[2])
    elif task == "seed" or task == "verify":
        if os.environ.get("RUNNER_ENVIRONMENT") != "github-hosted":
            raise SystemExit("Installer fixtures require a disposable GitHub-hosted runner")
        fixture(create=task == "seed")
    elif task == "hashes":
        hashes()
    else:
        raise SystemExit(f"Unknown action: {task}")
