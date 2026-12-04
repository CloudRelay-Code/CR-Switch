"""Assemble and publish the signed private release and its public download feed."""

import base64
import hashlib
from datetime import datetime, timezone
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile

from verify import digest, hashes

ORIGIN = "https://cr-switch-download.cloudrelay.cn"
ASSETS = Path("release-assets")
TAURI_CONFIG = Path("src-tauri/tauri.conf.json")
VERSION_PATTERN = r"(?:0|[1-9][0-9]*)\.(?:0|[1-9][0-9]*)\.(?:0|[1-9][0-9]*)"
UPDATE_PACKAGES = {
    "windows-x86_64-msi": "Windows.msi",
    "windows-aarch64-msi": "Windows-arm64.msi",
    "darwin-x86_64-app": "macOS.app.tar.gz",
    "darwin-aarch64-app": "macOS.app.tar.gz",
    "linux-x86_64-appimage": "Linux-x86_64.AppImage",
    "linux-aarch64-appimage": "Linux-arm64.AppImage",
    "linux-x86_64-deb": "Linux-x86_64.deb",
    "linux-aarch64-deb": "Linux-arm64.deb",
    "linux-x86_64-rpm": "Linux-x86_64.rpm",
    "linux-aarch64-rpm": "Linux-arm64.rpm",
}
OTHER_PACKAGES = ("Windows-Portable.zip", "Windows-arm64-Portable.zip", "macOS.dmg", "macOS.zip")


def read_json(path):
    return json.loads(Path(path).read_text(encoding="utf-8"))


def version_tuple(version):
    if not re.fullmatch(VERSION_PATTERN, version):
        raise ValueError(f"Expected a three-part numeric installation version, got {version}")
    major, minor, patch = map(int, version.split("."))
    if major > 255 or minor > 255 or patch > 65535:
        raise ValueError(f"Version {version} exceeds the MSI version limits")
    return major, minor, patch


def release_version():
    import tomllib
    version = read_json("package.json")["version"]
    cargo = tomllib.loads(Path("src-tauri/Cargo.toml").read_text(encoding="utf-8"))["package"]
    lock = tomllib.loads(Path("src-tauri/Cargo.lock").read_text(encoding="utf-8"))["package"]
    lock_version = next(package["version"] for package in lock if package["name"] == cargo["name"])
    if {version, read_json(TAURI_CONFIG)["version"], cargo["version"], lock_version} != {version}:
        raise ValueError("Update the installation version in package.json, tauri.conf.json, Cargo.toml and Cargo.lock together")
    version_tuple(version)
    return version


def set_version(previous, version):
    if version_tuple(version) <= version_tuple(previous):
        raise ValueError(f"Use a version higher than {previous}")
    changes = {
        Path("package.json"): f'"version": "{previous}"',
        TAURI_CONFIG: f'"version": "{previous}"',
        Path("src-tauri/Cargo.toml"): f'version = "{previous}"',
        Path("src-tauri/Cargo.lock"): f'name = "cc-switch"\nversion = "{previous}"',
    }
    updated = {}
    for path, marker in changes.items():
        content = path.read_text(encoding="utf-8")
        if content.count(marker) != 1:
            raise ValueError(f"Could not locate the version in {path}")
        updated[path] = content.replace(marker, marker.replace(previous, version), 1)
    for path, content in updated.items():
        path.write_text(content, encoding="utf-8", newline="\n")
    print(f"Updated the installation version to {release_version()}.")


def gh(*args):
    return subprocess.check_output(["gh", *args], encoding="utf-8")


def releases(repo):
    pages = gh("api", f"repos/{repo}/releases?per_page=100", "--paginate", "--slurp")
    return [release for page in json.loads(pages) for release in page]


def published_versions(history):
    for release in history:
        if release["draft"] or release["prerelease"]:
            continue
        # Legacy tags record the upstream base. The package filename records the installed version.
        for asset in release["assets"]:
            match = re.fullmatch(rf"CR-Switch-v({VERSION_PATTERN})-Windows\.msi", asset["name"])
            if match:
                yield version_tuple(match[1])


def should_publish(version, history):
    latest = max(published_versions(history), default=None)
    if latest is None or version_tuple(version) > latest:
        return True
    print(f"CR-Switch {version} is already covered by published version {'.'.join(map(str, latest))}.")
    return False


def plan(version, repo):
    main_push = os.environ["GITHUB_EVENT_NAME"] == "push" and os.environ["GITHUB_REF"] == "refs/heads/main"
    publish = main_push and should_publish(version, releases(repo))
    build = not main_push or publish
    with Path(os.environ["GITHUB_OUTPUT"]).open("a", encoding="utf-8") as output:
        output.write(f"build={str(build).lower()}\npublish={str(publish).lower()}\n")


def collect_packages(download_dir, version):
    prefix = f"CR-Switch-v{version}-"
    expected = {prefix + suffix for suffix in (*UPDATE_PACKAGES.values(), *OTHER_PACKAGES)}
    packages = {}
    for checksum in download_dir.glob("*/SHA256SUMS"):
        entries = {
            filename: hash_value
            for hash_value, filename in (line.split("  ", 1) for line in checksum.read_text().splitlines())
        }
        files = {file.name for file in checksum.parent.iterdir() if file.is_file()} - {"SHA256SUMS"}
        if entries.keys() != files or files - expected or packages.keys() & files:
            raise ValueError(f"Unexpected package list in {checksum.parent}")
        for name, hash_value in entries.items():
            package = checksum.parent / name
            if digest(package) != hash_value:
                raise ValueError(f"Unexpected SHA-256 for {package}")
            packages[name] = package

    if packages.keys() != expected:
        raise ValueError(f"Missing packages: {', '.join(sorted(expected - packages.keys()))}")
    ASSETS.mkdir()
    for package in packages.values():
        shutil.copy2(package, ASSETS)


def sign_package(path, version, public_key):
    # The CLI reads the private key and its password from the environment.
    signed = subprocess.run(
        ["node", "node_modules/@tauri-apps/cli/tauri.js", "signer", "sign", "--app-version", version, str(path)],
        stdout=subprocess.DEVNULL,
        stderr=subprocess.DEVNULL,
    )
    if signed.returncode:
        raise ValueError(f"Could not sign {path.name}. Check the Tauri signing secrets.")
    signature = Path(f"{path}.sig").read_text(encoding="ascii").strip()
    verify_signature(path, signature, public_key, version)
    return signature


def verify_signature(path, signature, public_key, version=None):
    try:
        raw_signature = base64.b64decode(signature, validate=True)
        lines = raw_signature.decode("ascii").splitlines()
        if len(lines) != 4 or base64.b64decode(lines[1], validate=True)[:2] != b"ED":
            raise ValueError("Expected a prehashed Minisign signature")
        versions = [field for field in lines[2].split("\t") if field.startswith("version:")]
        if version is not None and versions != [f"version:{version}"]:
            raise ValueError(f"Signature for {path.name} does not match version {version}")
    except (UnicodeError, ValueError) as error:
        raise ValueError(f"Invalid signature for {path.name}") from error
    with tempfile.TemporaryDirectory() as directory:
        raw_path = Path(directory) / "signature"
        raw_path.write_bytes(raw_signature)
        verified = subprocess.run(
            ["minisign", "-q", "-Vm", str(path), "-x", str(raw_path), "-P", public_key],
            stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
        )
        if verified.returncode:
            raise ValueError(f"Signature verification failed for {path.name}")



def package_metadata(version):
    """Names and human-readable platform metadata are part of the signed contract."""
    metadata = {}
    for target, suffix in UPDATE_PACKAGES.items():
        platform, arch, kind = target.split("-")
        # The same universal macOS archive serves both updater aliases.
        metadata[suffix] = ({"darwin": "macOS", "windows": "Windows", "linux": "Linux"}[platform],
                            "universal" if platform == "darwin" else arch, kind)
    metadata.update({
        "Windows-Portable.zip": ("Windows", "x86_64", "portable"),
        "Windows-arm64-Portable.zip": ("Windows", "aarch64", "portable"),
        "macOS.dmg": ("macOS", "universal", "dmg"),
        "macOS.zip": ("macOS", "universal", "zip"),
    })
    return {f"CR-Switch-v{version}-{suffix}": value for suffix, value in metadata.items()}


def file_set_id(version, digests):
    encoded = json.dumps(digests, sort_keys=True, separators=(",", ":")).encode()
    return version + "-" + hashlib.sha256(encoded).hexdigest()[:16]


def update_feed(downloads):
    version = downloads["version"]
    records = {row["name"]: {"url": row["url"], "signature": row["signature"]} for row in downloads["files"]}
    platforms = {target: records[f"CR-Switch-v{version}-{suffix}"] for target, suffix in UPDATE_PACKAGES.items()}
    for target, entry in list(platforms.items()):
        if target.endswith(("-msi", "-app", "-appimage")):
            platforms[target.rsplit("-", 1)[0]] = entry
    return {"version": version, "pub_date": downloads["pub_date"], "platforms": platforms}


def write_json(path, value):
    path.write_bytes((json.dumps(value, indent=2, sort_keys=True) + "\n").encode("utf-8"))


def check_notes(notes):
    if (not isinstance(notes, dict) or notes.keys() != {"zh", "en", "ja"}
            or any(not isinstance(note, str) or not note.strip() or len(note.encode()) > 64 * 1024
                   for note in notes.values())):
        raise ValueError("Expected the full release notes in Chinese, English and Japanese")


def prepare_assets(assets, version, commit, tag, public_key, notes):
    check_notes(notes)
    version_tuple(version)
    if not re.fullmatch(r"[0-9a-f]{40}", commit) or tag != f"cr-v{version}":
        raise ValueError("Invalid source commit or release tag")
    metadata = package_metadata(version)
    if {entry.name for entry in assets.iterdir()} != metadata.keys():
        raise ValueError("The build does not contain exactly the expected packages")
    digests = {}
    for name in metadata:
        package = assets / name
        if package.is_symlink() or not package.is_file() or not package.stat().st_size:
            raise ValueError(f"Missing regular package {name}")
        digests[name] = digest(package)
    build_id = file_set_id(version, digests)
    files = []
    for name, (platform, arch, kind) in sorted(metadata.items()):
        package = assets / name
        files.append({
            "name": name, "platform": platform, "arch": arch, "kind": kind, "version": version,
            "size": package.stat().st_size, "sha256": digests[name],
            "signature": sign_package(package, version, public_key),
            "url": f"{ORIGIN}/files/apps/{build_id}/{name}",
        })
    downloads = {
        "domain": "cr-switch.downloads", "format": 1, "version": version, "buildId": build_id,
        "commit": commit, "tag": tag, "pub_date": datetime.now(timezone.utc).isoformat(timespec="seconds"),
        "files": files, "notes": notes,
    }
    manifest = assets / "downloads.json"
    write_json(manifest, downloads)
    sign_package(manifest, version, public_key)
    write_json(assets / "latest.json", update_feed(downloads))
    hashes(assets)
    sign_package(assets / "SHA256SUMS", version, public_key)
    return build_id


def assemble(download_dir, version, repo, tag):
    if not os.environ.get("TAURI_SIGNING_PRIVATE_KEY"):
        raise ValueError("Set the TAURI_SIGNING_PRIVATE_KEY Actions secret")
    key = read_json(TAURI_CONFIG)["plugins"]["updater"]["pubkey"]
    public_key = base64.b64decode(key, validate=True).decode("ascii").splitlines()[1]
    collect_packages(download_dir, version)
    notes = {locale: Path(f"docs/release-notes/v{version}-{locale}.md").read_text(encoding="utf-8")
             for locale in ("zh", "en", "ja")}
    build_id = prepare_assets(ASSETS, version, os.environ["GITHUB_SHA"], tag, public_key, notes)
    print(f"Verified and signed CR-Switch packages in {build_id}")


def check_tag(repo, tag, commit):
    # Checkout credentials are disabled. Use gh's scoped token for private refs.
    refs = json.loads(gh("api", f"repos/{repo}/git/matching-refs/tags/{tag}"))
    ref = next((entry for entry in refs if entry["ref"] == f"refs/tags/{tag}"), None)
    if ref is None:
        return
    target = ref["object"]
    visited = set()
    while target["type"] == "tag":
        sha = target["sha"]
        if not re.fullmatch(r"[0-9a-f]{40}", sha) or sha in visited:
            raise ValueError(f"Invalid annotated tag {tag}")
        visited.add(sha)
        target = json.loads(gh("api", f"repos/{repo}/git/tags/{sha}"))["object"]
    if target["type"] != "commit" or target["sha"] != commit:
        raise ValueError(f"Existing tag {tag} points to a different commit")


def publish(version, repo, tag):
    if not (ASSETS / "latest.json").is_file() or not (ASSETS / "SHA256SUMS").is_file():
        raise ValueError("Assemble the signed release assets before publishing")
    history = releases(repo)
    if not should_publish(version, history):
        return
    commit = os.environ["GITHUB_SHA"]
    check_tag(repo, tag, commit)
    draft = next((release for release in history if release["tag_name"] == tag), None)
    if draft is None:
        notes_path = Path(f"docs/release-notes/v{version}-zh.md")
        notes = notes_path.read_text(encoding="utf-8").strip() if notes_path.is_file() else ""
        run_url = f"https://github.com/{repo}/actions/runs/{os.environ['GITHUB_RUN_ID']}"
        source = f"https://github.com/{repo}/commit/{commit}"
        subprocess.run(
            ["gh", "release", "create", tag, "--repo", repo, "--draft", "--target", commit,
             "--title", f"CR-Switch {version}", "--notes-file", "-"],
            input=f"{notes}\n\n[构建记录]({run_url}) · [源代码]({source})\n".encode("utf-8"),
            check=True,
        )
        draft = next(release for release in releases(repo) if release["tag_name"] == tag)
    if not draft["draft"] or draft["prerelease"] or draft["target_commitish"] != commit:
        raise ValueError(f"Release {tag} is not a draft for commit {commit}")

    files = sorted(ASSETS.iterdir())
    subprocess.run(["gh", "release", "upload", tag, "--repo", repo, "--clobber", *map(str, files)], check=True)
    endpoint = f"repos/{repo}/releases/{draft['id']}"
    uploaded = json.loads(gh("api", endpoint))
    expected = {file.name: f"sha256:{digest(file)}" for file in files}
    actual = {asset["name"]: asset["digest"] for asset in uploaded["assets"] if asset["state"] == "uploaded"}
    if not uploaded["draft"] or actual != expected:
        raise ValueError(f"Assets in the GitHub draft {tag} do not match the verified release files")
    gh("api", endpoint, "--method", "PATCH", "-F", "draft=false", "-f", "make_latest=true")
    print(f"Published https://github.com/{repo}/releases/tag/{tag}")


if __name__ == "__main__":
    action = sys.argv[1]
    version = release_version()
    if action == "set-version":
        set_version(version, sys.argv[2])
        sys.exit(0)
    repo = os.environ["GITHUB_REPOSITORY"]
    tag = f"cr-v{version}"
    if action == "plan":
        plan(version, repo)
    elif action == "assemble":
        assemble(Path(sys.argv[2]), version, repo, tag)
    elif action == "publish":
        publish(version, repo, tag)
    else:
        raise SystemExit(f"Unknown action: {action}")
