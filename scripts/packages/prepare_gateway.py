"""Build the bundled CR-Code for Tauri's target using its own locked Rust toolchain."""

import argparse
import hashlib
import json
import os
from pathlib import Path, PurePosixPath
import re
import shutil
import subprocess
import tarfile
import tempfile


ROOT = Path(__file__).resolve().parents[2]
VENDOR = ROOT / "vendor" / "cr-code"
STAGE = ROOT / "src-tauri" / "target" / "cr-code-bundle"
MAC_TARGETS = ("x86_64-apple-darwin", "aarch64-apple-darwin")
TARGETS = (*MAC_TARGETS, "universal-apple-darwin", "x86_64-pc-windows-msvc",
           "aarch64-pc-windows-msvc", "x86_64-unknown-linux-gnu", "aarch64-unknown-linux-gnu")


def sources(scratch):
    override = os.environ.get("CR_CODE_SOURCE_DIR")
    if override:
        source = Path(override)
        if not source.is_absolute() or not (source / "Cargo.toml").is_file():
            raise SystemExit("CR_CODE_SOURCE_DIR must be an absolute path to a trusted CR-Code checkout")
        revision = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=source, text=True).strip()
        return source, {"commit": revision, "source": "development checkout"}

    manifest = json.loads((VENDOR / "source.json").read_text(encoding="utf-8"))
    archive = VENDOR / "gateway-source.tar.gz"
    if not re.fullmatch(r"(?:[0-9a-f]{40}|[0-9a-f]{64})", manifest["commit"]):
        raise SystemExit("Invalid source commit in vendor/cr-code/source.json")
    if hashlib.sha256(archive.read_bytes()).hexdigest() != manifest["sha256"]:
        raise SystemExit("CR-Code source archive SHA-256 mismatch")
    source = scratch / "source"
    source.mkdir()
    with tarfile.open(archive, "r:gz") as package:
        for item in package:
            path = PurePosixPath(item.name)
            if path.is_absolute() or ".." in path.parts or "\\" in item.name or ":" in item.name:
                raise SystemExit("Invalid path in CR-Code source archive")
            dest = source.joinpath(*path.parts)
            if item.isdir():
                dest.mkdir(parents=True, exist_ok=True)
            elif item.isfile():
                dest.parent.mkdir(parents=True, exist_ok=True)
                with package.extractfile(item) as src, dest.open("xb") as dst:
                    shutil.copyfileobj(src, dst)
            else:
                raise SystemExit("CR-Code source archive must contain only regular files and directories")
    return source, {"commit": manifest["commit"], "sha256": manifest["sha256"]}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--target", default=os.environ.get("TAURI_ENV_TARGET_TRIPLE"))
    parser.add_argument("--verify", action="store_true", help="check the staged resource before bundling")
    args = parser.parse_args()
    target = args.target
    if not target:
        host = subprocess.check_output(["rustc", "-vV"], cwd=ROOT, text=True)
        target = re.search(r"^host: (.+)$", host, re.M).group(1).strip()
    if target not in TARGETS:
        raise SystemExit(f"Unsupported CR-Switch package target {target}")
    exe = "cr-code.exe" if "windows" in target else "cr-code"
    if args.verify:
        info = json.loads((STAGE / "source.json").read_text(encoding="utf-8"))
        if info["target"] != target or not all((STAGE / f).is_file() for f in (exe, "LICENSE", "NOTICE.md")):
            raise SystemExit("Prepare the CR-Code sidecar for this target before bundling")
        if not os.environ.get("CR_CODE_SOURCE_DIR"):
            pinned = json.loads((VENDOR / "source.json").read_text(encoding="utf-8"))
            if any(pinned[key] != info.get(key) for key in ("sha256", "commit")):
                raise SystemExit("Staged CR-Code source differs from the pinned source")
        return

    target_dir = Path(os.environ.get("CARGO_TARGET_DIR", ROOT / "src-tauri" / "target"))
    cache = Path(os.environ.get("CR_CODE_TARGET_DIR", target_dir / "cr-code-build")).resolve()
    cache.mkdir(parents=True, exist_ok=True)
    env = os.environ.copy()
    # Cargo/rustup must select the gateway's rust-toolchain.toml, including for both macOS slices.
    for key in ("RUSTUP_TOOLCHAIN", "RUSTC", "RUSTDOC"):
        env.pop(key, None)
    with tempfile.TemporaryDirectory(dir=cache) as temp:
        scratch = Path(temp)
        source, info = sources(scratch)
        for required in ("Cargo.toml", "Cargo.lock", "rust-toolchain.toml", "LICENSE", "NOTICE.md"):
            if not (source / required).is_file():
                raise SystemExit(f"Gateway source missing {required}")
        binaries = []
        for arch in MAC_TARGETS if target == "universal-apple-darwin" else (target,):
            subprocess.run(["rustup", "target", "add", arch], cwd=source, env=env, check=True)
            cargo = ["cargo", "xwin"] if "windows-msvc" in arch and os.name != "nt" else ["cargo"]
            subprocess.run([*cargo, "build", "--locked", "--release", "--bin", "cr-code",
                            "--target", arch, "--target-dir", str(cache)], cwd=source, env=env, check=True)
            binaries.append(cache / arch / "release" / exe)
        if len(binaries) == 2:
            built = scratch / exe
            subprocess.run(["lipo", "-create", *binaries, "-output", built], check=True)
            subprocess.run(["lipo", built, "-verify_arch", "x86_64", "arm64"], check=True)
        else:
            built = binaries[0]
        STAGE.mkdir(parents=True, exist_ok=True)
        shutil.copy2(built, STAGE / exe)
        (STAGE / exe).chmod(0o755)
        (STAGE / ("cr-code" if exe.endswith(".exe") else "cr-code.exe")).unlink(missing_ok=True)
        for notice in ("LICENSE", "NOTICE.md"):
            shutil.copyfile(source / notice, STAGE / notice)
        (STAGE / "source.json").write_text(json.dumps({**info, "target": target}, indent=2) + "\n",
                                            encoding="utf-8")
        print(f"CR-Code {info['commit'][:12]} staged for {target}")


if __name__ == "__main__":
    main()
