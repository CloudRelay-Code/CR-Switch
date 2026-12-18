"""Stage and verify the CRS Cursor helper for a Tauri package target."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import struct
import subprocess
import sys
import tempfile

ROOT = Path(__file__).resolve().parents[2]
MODULE = ROOT / "gateway/cursor"
STAGE = ROOT / "src-tauri/target/cursor-byok"
NOTICE = "THIRD_PARTY_NOTICES.md"
TARGETS = {
    "x86_64-unknown-linux-gnu": ("linux", "amd64"),
    "aarch64-unknown-linux-gnu": ("linux", "arm64"),
    "x86_64-pc-windows-msvc": ("windows", "amd64"),
    "aarch64-pc-windows-msvc": ("windows", "arm64"),
    "x86_64-apple-darwin": ("darwin", "amd64"),
    "aarch64-apple-darwin": ("darwin", "arm64"),
    "universal-apple-darwin": ("darwin", "universal"),
}


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def host_target():
    info = subprocess.check_output(["rustc", "-vV"], text=True, cwd=ROOT)
    return next(line.split(": ", 1)[1] for line in info.splitlines() if line.startswith("host: "))


def check_architecture(exe, goos, arch):
    with exe.open("rb") as binary:
        header = binary.read(64)
        if goos == "linux":
            machine = {"amd64": 62, "arm64": 183}[arch]
            valid = (header.startswith(b"\x7fELF\x02\x01") and len(header) >= 20
                     and int.from_bytes(header[18:20], "little") == machine)
        elif goos == "windows":
            valid = False
            if header.startswith(b"MZ") and len(header) >= 64:
                binary.seek(int.from_bytes(header[60:64], "little"))
                pe = binary.read(6)
                machine = {"amd64": 0x8664, "arm64": 0xAA64}[arch]
                valid = pe == b"PE\0\0" + machine.to_bytes(2, "little")
        else:
            mach_arches = {"amd64": 0x01000007, "arm64": 0x0100000C}
            if arch == "universal":
                # lipo writes a big-endian fat header. Each entry points to a distinct Mach-O.
                entry_size = {b"\xca\xfe\xba\xbe": 20, b"\xca\xfe\xba\xbf": 32}.get(header[:4])
                valid = entry_size is not None and header[4:8] == b"\0\0\0\2"
                if valid:
                    binary.seek(8)
                    actual = set()
                    for _ in range(2):
                        entry = binary.read(entry_size)
                        if len(entry) != entry_size:
                            break
                        actual.add(struct.unpack_from(">I", entry)[0])
                    valid = actual == set(mach_arches.values())
            else:
                valid = (header[:4] == b"\xcf\xfa\xed\xfe" and len(header) >= 8
                         and int.from_bytes(header[4:8], "little") == mach_arches[arch])
    if not valid:
        raise SystemExit(f"Cursor helper architecture does not match {goos}/{arch}")


def check_files(directory, target, signed_macos=False):
    goos, arch = TARGETS[target]
    exe = directory / ("crs-cursor.exe" if goos == "windows" else "crs-cursor")
    if not all((directory / name).is_file() for name in (exe.name, NOTICE, "build.json")):
        raise SystemExit("Cursor helper, manifest or notice is missing")
    try:
        recorded = json.loads((directory / "build.json").read_text(encoding="utf-8"))
    except (ValueError, OSError) as error:
        raise SystemExit("Invalid Cursor helper manifest") from error
    if (not isinstance(recorded, dict) or recorded.get("target") != target
            or not re.fullmatch(r"[0-9a-f]{64}", str(recorded.get("sha256", "")))):
        raise SystemExit(f"Cursor helper manifest does not describe {target}")
    if digest(directory / NOTICE) != digest(ROOT / NOTICE):
        raise SystemExit("Installed Cursor third-party notice differs from the project notice")
    check_architecture(exe, goos, arch)
    if signed_macos:
        # Release signing may replace the signature recorded in the staging hash.
        subprocess.run(["codesign", "--verify", "--strict", exe], check=True)
    elif digest(exe) != recorded["sha256"]:
        raise SystemExit("Cursor helper checksum differs from the staged build")
    return exe


def check_agent(exe):
    result = subprocess.run([exe, "agent"], input=b'{"kind":"check"}\n{"kind":"stop"}\n',
                            capture_output=True, timeout=15)
    if result.returncode or b"PRIVATE KEY" in result.stdout or result.stderr:
        raise SystemExit("Cursor Agent offline check failed")
    events = [json.loads(line) for line in result.stdout.splitlines()]
    if [event["kind"] for event in events] != ["ready", "stopped"]:
        raise SystemExit("Unexpected Cursor Agent lifetime")
    ready = events[0]["data"]
    if not 0 < ready["port"] <= 65535 or "BEGIN CERTIFICATE" not in ready["certPem"]:
        raise SystemExit("Invalid Cursor Agent listener")


def check_install(directory, target):
    exe = check_files(directory, target, signed_macos=TARGETS[target][0] == "darwin")
    result = subprocess.check_output([exe, "version"], timeout=15)
    if json.loads(result).get("name") != "crs-cursor":
        raise SystemExit("Cursor helper version check failed")
    profile = {"schemaVersion": 1, "summary": {"id": "smoke", "name": "Package smoke", "domains": ["models"]},
               "payload": {"adapters": [{"id": "sample", "type": "openai", "modelID": "smoke-model"}]}}
    result = subprocess.check_output([exe, "preview"], input=json.dumps(profile).encode(), timeout=15)
    models = json.loads(result)["models"]
    if [(item["modelId"], item["bindingState"]) for item in models] != [("smoke-model", "missing")]:
        raise SystemExit("Installed Cursor helper failed the offline profile check")
    probe = {"operation": "match", "models": [{"id": "gpt-6.1-sol", "configuredWindow": 32000}]}
    result = subprocess.check_output([exe, "probe"], input=json.dumps(probe).encode(), timeout=15)
    rows = json.loads(result)["models"]
    if [(row["id"], row["effectiveWindow"], row["knownWindow"]) for row in rows] != [("gpt-6.1-sol", 32000, 272000)]:
        raise SystemExit("Installed Cursor helper failed the offline model check")
    check_agent(exe)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--target", choices=TARGETS, default=os.environ.get("TAURI_ENV_TARGET_TRIPLE"))
    parser.add_argument("--verify", action="store_true")
    parser.add_argument("--check-installed", type=Path)
    args = parser.parse_args()
    target = args.target or host_target()
    if target not in TARGETS:
        raise SystemExit(f"Unsupported Cursor helper target {target}")
    if args.check_installed is not None:
        check_install(args.check_installed.resolve(), target)
        return
    goos, arch = TARGETS[target]
    exe = "crs-cursor.exe" if goos == "windows" else "crs-cursor"
    manifest = STAGE / "build.json"
    if args.verify:
        check_files(STAGE, target)
        return
    STAGE.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=STAGE.parent) as scratch:
        tmp = Path(scratch)
        arches = ["amd64", "arm64"] if arch == "universal" else [arch]
        slices = []
        for build_arch in arches:
            output = tmp / f"{exe}.{build_arch}"
            env = {**os.environ, "GOOS": goos, "GOARCH": build_arch, "CGO_ENABLED": "0"}
            subprocess.run(["go", "build", "-mod=readonly", "-trimpath", "-ldflags=-s -w",
                            "-o", str(output), "./cmd/crs-cursor"], cwd=MODULE, env=env, check=True)
            slices.append(output)
        built = slices[0]
        if len(slices) == 2:
            built = tmp / exe
            subprocess.run(["lipo", "-create", *slices, "-output", built], check=True)
            for machine in ("x86_64", "arm64"):
                subprocess.run(["lipo", built, "-verify_arch", machine], check=True)
        check_architecture(built, goos, arch)
        built.chmod(0o755)
        if goos == "darwin" and sys.platform == "darwin":
            # Tauri copies bundle resources without signing their executables.
            subprocess.run(
                ["/usr/bin/codesign", "--force", "--sign", "-", built], check=True
            )
        os.replace(built, STAGE / exe)
        (STAGE / ("crs-cursor" if goos == "windows" else "crs-cursor.exe")).unlink(missing_ok=True)
        shutil.copyfile(ROOT / NOTICE, STAGE / NOTICE)
        manifest.write_text(json.dumps({"target": target, "sha256": digest(STAGE / exe)}) + "\n", encoding="utf-8")


if __name__ == "__main__":
    main()
