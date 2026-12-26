"""Pin the buildable gateway sources from a local CR-Code Git revision."""

import argparse
import hashlib
import json
from pathlib import Path
import subprocess
import tempfile


VENDOR = Path(__file__).resolve().parents[2] / "vendor" / "cr-code"
INPUTS = (
    "Cargo.toml", "Cargo.lock", "rust-toolchain.toml", "LICENSE", "NOTICE.md",
    "src", "migrations", "npm/cr-code/desktop-auto.ps1", "npm/cr-code/desktop-pipe.ps1", "branding/cr-code.svg", "tools/p0-quick-check.html",
)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("checkout", type=Path)
    parser.add_argument("revision", nargs="?", default="HEAD")
    args = parser.parse_args()
    commit = subprocess.check_output(
        ["git", "rev-parse", "--verify", "--end-of-options", f"{args.revision}^{{commit}}"],
        cwd=args.checkout, text=True,
    ).strip()
    VENDOR.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=VENDOR) as temp:
        archive = Path(temp) / "gateway-source.tar.gz"
        subprocess.run(
            ["git", "-c", "core.autocrlf=false", "-c", "core.eol=lf", "archive", "--format=tar.gz", f"--output={archive}", commit, "--", *INPUTS],
            cwd=args.checkout, check=True,
        )
        digest = hashlib.sha256(archive.read_bytes()).hexdigest()
        metadata = Path(temp) / "source.json"
        metadata.write_text(json.dumps({"commit": commit, "sha256": digest}, indent=2) + "\n", encoding="utf-8")
        archive.replace(VENDOR / archive.name)
        metadata.replace(VENDOR / metadata.name)
    print(f"Pinned CR-Code {commit} ({digest})")


if __name__ == "__main__":
    main()
