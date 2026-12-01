"""Helpers for package QA on disposable runners. No external Python dependencies."""
import hashlib
import json
import os
from pathlib import Path
import sqlite3
import subprocess
import sys

# Digests published by the upstream releases and CR-Switch r1's SHA256SUMS.
UPSTREAM_4_0_45 = {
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
UPSTREAM_4_0_46 = {
    "Linux-arm64.AppImage": "4ee72233694fdedbeb8c9a9c5937f220024ed8e5a2ec3d021b432d727df08ebf",
    "Linux-x86_64.AppImage": "004ef23dec28badffbe9f4a327af24e28e78dbaaf750a6ec2a1ceb2ef29e87a1",
    "Linux-arm64.rpm": "a9e9ad546b1441f3930e4a9a6d556822d541590411800c4636fd281ac2ad617c",
    "Linux-x86_64.rpm": "819f06651bb81cc097d12f9e93964f4d05b992817aadffc151f3e24aee901e60",
    "Linux-arm64.deb": "02c378981d84ce3702c99acafe4fe2199b74de09361eca9c93a539dab377ca73",
    "Linux-x86_64.deb": "a06c056d5457327b439ca7c5d30f85e999a302d48517794f2341b36a94111fa7",
    "macOS.zip": "bd831486807168fbc71dfe91a8084864b599f03d553caf82016d055ee967795b",
    "Windows-arm64.msi": "55b41a97e415fd9deef3cc4c3e09a577c038beada2572801f41490bce93c6ad4",
    "Windows.msi": "dad5a6b4ebcdfe95cf7ef406388fc502ca599407816123dea3a75bf80b37f504",
    "Windows-arm64-Portable.zip": "a4675fefb02efd4869da42e8ccf08f8224c9a100ff5c5fa904c5d095af68031b",
    "Windows-Portable.zip": "135e047710b0589ff5056ef70c340f27d2e0dc6922c2cec37bb6fb845ff1dd13",
}
CR_SWITCH_R1 = {
    "Linux-arm64.AppImage": "92ddee90ecbc180c6cbdf494ea0f5196e090bf915cd5b068a5e3fe09fac89dc5",
    "Linux-x86_64.AppImage": "6f4079ec024e1695b58474339061abdf86cbd5441183731f623f6100171a4928",
    "Linux-arm64.rpm": "843a24a7de199ea616b5ac07cdf743a4f485b014b64c313915070cd7522ce95e",
    "Linux-x86_64.rpm": "2d5e889132a5fddcaf2e5c5d1cff1f10fccc822f211ee6194628fa2270808450",
    "Linux-arm64.deb": "4e9a6af0d1d37a52faada5e38a588774cc77cf30d5569aaffb5e7a1ed717277a",
    "Linux-x86_64.deb": "1de93352d23675d873607efa3aaf8d65734d835994d09e39a0009e4a78d41916",
    "macOS.zip": "5a800bbfa3d550757671f29bd699a95fbb5d058313053dd94f543b254f4f3965",
    "Windows-arm64.msi": "29dcd7e70c72c6439b034d513bb39858f0c1bf799dc52428dc7a2cf75e9541a",
    "Windows.msi": "f4e41feff0dedd70156d3064a0a11aac6657f2bf1405ce5d84dcb19f6eb40709",
    "Windows-arm64-Portable.zip": "c0cba77b1da7335bff035e6f383299b3bad2ba83fbc8f44d34dafff5938a6158",
    "Windows-Portable.zip": "7197d8e24b2bdb3e09c76886743166e2db1e9b2aaf12f9b3ec6b8e9676a657aa",
}
BASELINES = {
    "4.0.45": ("farion1231/cc-switch", "v4.0.45", "CC-Switch-v4.0.45", UPSTREAM_4_0_45),
    "4.0.46": ("farion1231/cc-switch", "v4.0.46", "CC-Switch-v4.0.46", UPSTREAM_4_0_46),
    "r1": ("CloudRelay-Code/CR-Switch", "cr-v4.0.45-r1", "CR-Switch-v4.0.46", CR_SWITCH_R1),
}


def digest(path):
    result = hashlib.sha256()
    with path.open("rb") as handle:
        for block in iter(lambda: handle.read(1024 * 1024), b""):
            result.update(block)
    return result.hexdigest()


def download(suffix, baseline):
    repo, tag, prefix, digests = BASELINES[baseline]
    expected = digests[suffix]
    filename = f"{prefix}-{suffix}"
    release = f"https://github.com/{repo}/releases/download/{tag}"
    dest = Path(os.environ["RUNNER_TEMP"]) / filename
    subprocess.run(["curl", "--fail", "--silent", "--show-error", "--location",
                    "--retry", "3", "-o", str(dest), f"{release}/{filename}"], check=True)
    if digest(dest) != expected:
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
        download(sys.argv[2], sys.argv[3] if len(sys.argv) > 3 else "4.0.45")
    elif task == "seed" or task == "verify":
        if os.environ.get("RUNNER_ENVIRONMENT") != "github-hosted":
            raise SystemExit("Installer fixtures require a disposable GitHub-hosted runner")
        fixture(create=task == "seed")
    elif task == "hashes":
        hashes()
    else:
        raise SystemExit(f"Unknown action: {task}")
