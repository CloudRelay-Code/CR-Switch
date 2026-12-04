#!/usr/bin/env python3
"""Verify signed CRS packages and rules on KR and atomically publish each channel."""

import argparse
from contextlib import contextmanager
from dataclasses import dataclass
from datetime import datetime
import fcntl
import hashlib
from html import escape
import os
from pathlib import Path
import re
import shutil
import sys
import tarfile
import tempfile

# Install these public validators outside the vhost, in their repository layout.
sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "scripts/packages"))
from release import ORIGIN, VERSION_PATTERN, check_notes, file_set_id, package_metadata, update_feed, verify_signature, version_tuple
from schema_catalog import MAX_ENVELOPE, bounded_read, parse_json, public_key_line, verify_envelope
from verify import digest

DEFAULT_ROOT = "/mnt/data/cloudrelay-app-mirror/public/cr-switch"
DEFAULT_KEY = "/opt/cr-switch-download/catalog-v1.public.key"
CHANNELS = {"app": "apps", "catalog": "database"}
ENVELOPE = "compatibility-v1.json"
APP_METADATA = {"downloads.json", "downloads.json.sig", "latest.json", "SHA256SUMS", "SHA256SUMS.sig"}
MANIFEST_LIMIT = 1024 * 1024


@dataclass
class Verified:
    key: str
    identity: bytes
    manifest: dict


def safe_id(kind, key):
    version = VERSION_PATTERN if kind == "app" else r"[1-9][0-9]{0,19}"
    if kind not in CHANNELS or not re.fullmatch(rf"{version}-[a-f0-9]{{16}}", key):
        raise ValueError("Invalid publication identifier")


def allowed_name(kind, name):
    if kind == "catalog":
        return name == ENVELOPE
    if name in APP_METADATA:
        return True
    match = re.fullmatch(rf"CR-Switch-v({VERSION_PATTERN})-[A-Za-z0-9_.-]+", name)
    return match is not None and name.removesuffix(".sig") in package_metadata(match[1])


def regular_files(directory, kind):
    if directory.is_symlink() or not directory.is_dir():
        raise ValueError("Expected a regular release directory")
    files = list(directory.iterdir())
    for path in files:
        if not allowed_name(kind, path.name) or path.is_symlink() or not path.is_file():
            raise ValueError("Unexpected release file")
    return files


def verify_app(directory, key):
    actual = {path.name for path in regular_files(directory, "app")}
    downloads = parse_json(bounded_read(directory / "downloads.json", MANIFEST_LIMIT))
    fields = {"domain", "format", "version", "buildId", "commit", "tag", "pub_date", "files", "notes"}
    if (not isinstance(downloads, dict) or downloads.keys() != fields or downloads["domain"] != "cr-switch.downloads"
            or type(downloads["format"]) is not int or downloads["format"] != 1
            or not isinstance(downloads["version"], str) or not isinstance(downloads["files"], list)):
        raise ValueError("Invalid signed download manifest")
    version = downloads["version"]
    version_tuple(version)
    trusted_key = public_key_line(key)
    signature = bounded_read(directory / "downloads.json.sig", 4096).decode("ascii").strip()
    verify_signature(directory / "downloads.json", signature, trusted_key, version)
    check_notes(downloads["notes"])
    metadata = package_metadata(version)
    expected = APP_METADATA | set(metadata) | {name + ".sig" for name in metadata}
    if actual != expected:
        raise ValueError("Incomplete installation package set")
    if (not isinstance(downloads["commit"], str) or not re.fullmatch(r"[a-f0-9]{40}", downloads["commit"])
            or downloads["tag"] != "cr-v" + version or not isinstance(downloads["pub_date"], str)
            or datetime.fromisoformat(downloads["pub_date"]).tzinfo is None):
        raise ValueError("Invalid release source or timestamp")

    sum_signature = bounded_read(directory / "SHA256SUMS.sig", 4096).decode("ascii").strip()
    verify_signature(directory / "SHA256SUMS", sum_signature, trusted_key, version)
    checksums = {name: digest(directory / name) for name in expected - {"SHA256SUMS", "SHA256SUMS.sig"}}
    sums = "".join(f"{checksums[name]}  {name}\n" for name in sorted(checksums)).encode("ascii")
    if bounded_read(directory / "SHA256SUMS", MANIFEST_LIMIT) != sums:
        raise ValueError("SHA256SUMS differs from the private build")
    build = file_set_id(version, {name: checksums[name] for name in metadata})
    if downloads["buildId"] != build:
        raise ValueError("Immutable build ID does not match the signed packages")

    seen = set()
    fields = {"name", "platform", "arch", "kind", "version", "size", "sha256", "signature", "url"}
    for row in downloads["files"]:
        if not isinstance(row, dict) or row.keys() != fields or not isinstance(row["name"], str):
            raise ValueError("Invalid download entry")
        name = row["name"]
        path = directory / name
        if (name not in metadata or name in seen or row["version"] != version
                or (row["platform"], row["arch"], row["kind"]) != metadata[name]
                or type(row["size"]) is not int or row["size"] <= 0 or row["size"] != path.stat().st_size
                or row["sha256"] != checksums[name] or row["url"] != f"{ORIGIN}/files/apps/{build}/{name}"):
            raise ValueError("Invalid package metadata")
        detached = bounded_read(directory / (name + ".sig"), 4096).decode("ascii").strip()
        if detached != row["signature"]:
            raise ValueError("Package and manifest signatures differ")
        verify_signature(path, detached, trusted_key, version)
        seen.add(name)
    if seen != metadata.keys() or parse_json(bounded_read(directory / "latest.json", MANIFEST_LIMIT)) != update_feed(downloads):
        raise ValueError("The Tauri feed differs from the signed release")
    return Verified(build, sums, downloads)


def verify_dir(kind, directory, public_key):
    if kind == "app":
        return verify_app(directory, public_key)
    if {p.name for p in regular_files(directory, kind)} != {ENVELOPE}:
        raise ValueError("Expected a single signed database catalog")
    catalog, payload = verify_envelope(bounded_read(directory / ENVELOPE), public_key)
    key = f"{catalog['revision']}-{hashlib.sha256(payload).hexdigest()[:16]}"
    return Verified(key, payload, catalog)


def sync(path):
    fd = os.open(path, os.O_RDONLY)
    try:
        os.fsync(fd)
    finally:
        os.close(fd)


def sync_tree(directory):
    for path in directory.iterdir():
        sync(path)
    sync(directory)


def ensure_directory(path, mode=0o755):
    if path.is_symlink():
        raise ValueError("Unexpected symlink in publication directory")
    path.mkdir(mode=mode, exist_ok=True)
    if not path.is_dir():
        raise ValueError("Invalid publication directory")


def initialize(root, kind):
    if kind not in CHANNELS:
        raise ValueError("Unknown publication channel")
    ensure_directory(root)
    ensure_directory(root / ".staging", 0o700)
    ensure_directory(root / ".snapshots")
    if kind == "app":
        ensure_directory(root / "releases")
    ensure_directory(root / "files")
    ensure_directory(root / "files" / CHANNELS[kind])
    sync(root / "files")
    sync(root)


@contextmanager
def lock(root, kind):
    fd = os.open(root / (f".{kind}.lock"), os.O_RDWR | os.O_CREAT | os.O_NOFOLLOW, 0o600)
    try:
        fcntl.flock(fd, fcntl.LOCK_EX)
        yield
    finally:
        os.close(fd)


def check_same(kind, path, key, candidate):
    previous = verify_dir(kind, path, key)
    if previous.key != candidate.key or previous.identity != candidate.identity:
        raise ValueError("Immutable release conflicts with the existing publication")
    return previous


def stage(root, public_key, kind, source):
    initialize(root, kind)
    if kind == "app":
        inputs = regular_files(source, kind)
    else:
        if source.is_symlink() or not source.is_file():
            raise ValueError("Expected a regular catalog envelope")
        inputs = [source]
    staging = root / ".staging"
    with tempfile.TemporaryDirectory(dir=staging) as tmp:
        work = Path(tmp) / "release"
        work.mkdir(mode=0o755)
        for path in inputs:
            target = work / (path.name if kind == "app" else ENVELOPE)
            shutil.copyfile(path, target)
            target.chmod(0o644)
        return stage_prepared(root, public_key, kind, work)


def stage_prepared(root, public_key, kind, work):
    staging = root / ".staging"
    candidate = verify_dir(kind, work, public_key)
    target = staging / (kind + "-" + candidate.key)
    files = root / "files" / CHANNELS[kind] / candidate.key
    with lock(root, kind):
        for existing in (files, target):
            if existing.exists() or existing.is_symlink():
                check_same(kind, existing, public_key, candidate)
                return candidate.key
        sync_tree(work)
        work.rename(target)
        sync(staging)
    return candidate.key


def inline_notes(text):
    # Release notes are signed Markdown. Render text, emphasis, code and HTTPS
    # links used by the maintained documents, always escaping both text and URLs.
    chunks = []
    start = 0
    for match in re.finditer(r"\*\*([^*\n]+)\*\*|`([^`\n]+)`|\[([^]\n]+)\]\((https://[^\s)]+)\)", text):
        chunks.append(escape(text[start:match.start()]))
        bold, code, label, url = match.groups()
        if bold is not None:
            chunks.append(f"<strong>{escape(bold)}</strong>")
        elif code is not None:
            chunks.append(f"<code>{escape(code)}</code>")
        else:
            chunks.append(f'<a href="{escape(url, quote=True)}">{escape(label)}</a>')
        start = match.end()
    chunks.append(escape(text[start:]))
    return "".join(chunks)


def note_sections(notes):
    sections = []
    for locale, label in (("zh", "发行说明"), ("en", "Release notes"), ("ja", "リリースノート")):
        sections.append(f'<section lang="{locale}" id="release-notes-{locale}"><h2>{label}</h2>')
        for paragraph in re.split(r"\n\s*\n", notes[locale].strip()):
            lines = paragraph.splitlines()
            if all(line.startswith("- ") for line in lines):
                sections.append("<ul>" + "".join(f"<li>{inline_notes(line[2:])}</li>" for line in lines) + "</ul>")
            elif len(lines) == 1 and re.match(r"^#{1,6} ", lines[0]):
                sections.append(f"<h3>{inline_notes(lines[0].lstrip('# '))}</h3>")
            else:
                sections.append("<p>" + "<br>".join(map(inline_notes, lines)) + "</p>")
        sections.append("</section>")
    return "".join(sections)


def release_index(root, version):
    versions = {version}
    for item in (root / "releases").iterdir():
        if item.is_symlink() and re.fullmatch(VERSION_PATTERN, item.name) and version_tuple(item.name) <= version_tuple(version):
            versions.add(item.name)
    entries = []
    for item in sorted(versions, key=version_tuple, reverse=True):
        base = f"/releases/{item}/"
        entries.append(f'<li><a href="{base}">CR-Switch {item}</a> · '
                       f'<a href="{base}#release-notes-zh">中文</a> · <a href="{base}#release-notes-en">English</a> · '
                       f'<a href="{base}#release-notes-ja">日本語</a></li>')
    return ('<!doctype html><html lang="zh-CN"><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">'
            '<title>CR-Switch 发行说明</title><main><h1>CR-Switch 发行说明</h1><ul>' + ''.join(entries)
            + '</ul><p><a href="/">下载安装包</a></p></main></html>').encode("utf-8")


def homepage(downloads):
    base = f"{ORIGIN}/files/apps/{downloads['buildId']}/"
    rows = []
    kind_labels = {"msi": "MSI", "portable": "便携 ZIP", "app": "App tar.gz",
                   "dmg": "DMG", "zip": "ZIP", "appimage": "AppImage", "deb": "DEB", "rpm": "RPM"}
    for record in sorted(downloads["files"], key=lambda r: (["Windows", "macOS", "Linux"].index(r["platform"]), r["arch"], r["kind"])):
        url = escape(record["url"], quote=True)
        size = f"{record['size'] / 1048576:.1f} MiB"
        rows.append(f'<tr><th scope="row">{record["platform"]}</th><td>{record["arch"]}</td>'
                    f'<td><a href="{url}">{kind_labels[record["kind"]]}</a></td>'
                    f'<td>{size}</td><td><a href="{url}.sig" aria-label="{escape(record["name"])} 签名">签名</a></td></tr>')
    return f"""<!doctype html>
<html lang="zh-CN"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">
<title>CR-Switch {downloads["version"]} 下载</title>
<style>
:root{{color-scheme:light dark;--fg:#132c2d;--bg:#f9faf7;--link:#00685f;--rule:#ccdad5}}
@media(prefers-color-scheme:dark){{:root{{--fg:#edf6ef;--bg:#142321;--link:#84ded3;--rule:#38504b}}}}
*{{box-sizing:border-box}}body{{margin:0;background:var(--bg);color:var(--fg);font:16px/1.6 "Source Sans 3",sans-serif}}
main{{width:min(100% - 2rem,58rem);margin:3rem auto}}h1{{font-size:clamp(1.8rem,5vw,3rem);line-height:1.15}}
table{{width:100%;border-collapse:collapse}}thead{{border-bottom:2px solid var(--fg)}}th,td{{text-align:left;padding:.6rem .45rem;border-bottom:1px solid var(--rule)}}
nav{{margin:1.5rem 0}}section{{padding-top:1.5rem}}section p,section li{{max-width:72ch}}a{{color:var(--link);text-underline-offset:.18em}}footer{{margin-top:1.65rem;display:flex;gap:1.5rem;flex-wrap:wrap}}
@media(max-width:520px){{main{{width:calc(100% - 1rem);margin:1.5rem auto}}th,td{{padding:.45rem .15rem}}table{{font-size:.83rem}}}}
</style></head><body><main><h1>CR-Switch {downloads["version"]}</h1>
<table aria-label="安装包下载"><thead><tr><th>系统</th><th>架构</th><th>下载</th><th>大小</th><th>校验</th></tr></thead>
<tbody>{''.join(rows)}</tbody></table>
<footer><a href="{base}SHA256SUMS">SHA-256 校验和</a><a href="{base}SHA256SUMS.sig">校验和签名</a><a href="{base}downloads.json">下载清单</a>
<a href="{base}downloads.json.sig">清单签名</a></footer>
<nav aria-label="发行说明"><a href="/releases/{downloads["version"]}/#release-notes-zh">中文发行说明</a> ·
<a href="/releases/{downloads["version"]}/#release-notes-en">Release notes</a> ·
<a href="/releases/{downloads["version"]}/#release-notes-ja">リリースノート</a> · <a href="/releases/">历次发行</a></nav>
{note_sections(downloads["notes"])}</main></body></html>
""".encode("utf-8")


def current_key(root, kind):
    pointer = root / ("." + kind + "-current")
    if not pointer.is_symlink():
        if pointer.exists():
            raise ValueError("The current pointer is not a symlink")
        return None
    target = pointer.readlink()
    if target.parent != Path(".snapshots") or not target.name.startswith(kind + "-"):
        raise ValueError("Unexpected current pointer")
    key = target.name.removeprefix(kind + "-")
    safe_id(kind, key)
    if (root / target).is_symlink() or not (root / target).is_dir():
        raise ValueError("Invalid current snapshot")
    return key


def switch_current(root, kind, snapshot):
    if kind not in CHANNELS or snapshot.parent != root / ".snapshots":
        raise ValueError("Invalid pointer target")
    pointer = root / ("." + kind + "-current")
    pending = pointer.with_suffix(".next")
    pending.unlink(missing_ok=True)
    pending.symlink_to(snapshot.relative_to(root), target_is_directory=True)
    os.replace(pending, pointer)
    sync(root)


def promote(root, public_key, kind, key, rollback=False):
    safe_id(kind, key)
    initialize(root, kind)
    staged = root / ".staging" / (kind + "-" + key)
    release_dir = root / "files" / CHANNELS[kind]
    files = release_dir / key
    snapshots = root / ".snapshots"
    snapshot = snapshots / (kind + "-" + key)
    with lock(root, kind):
        source = staged if staged.exists() or staged.is_symlink() else files
        candidate = verify_dir(kind, source, public_key)
        if candidate.key != key:
            raise ValueError("Candidate bytes differ from the requested immutable ID")
        version = key.rsplit("-", 1)[0]
        if any(item != files for item in release_dir.glob(version + "-*")):
            raise ValueError("Conflicting content for an immutable version")
        current = current_key(root, kind)
        if rollback and (kind != "app" or not snapshot.is_dir() or source != files):
            raise ValueError("Only a previously published application snapshot can be restored")
        if current:
            order = version_tuple if kind == "app" else int
            if order(version) < order(current.rsplit("-", 1)[0]) and not rollback:
                raise ValueError("Refusing an older publication")
        if files.exists() or files.is_symlink():
            if source != files:
                candidate = check_same(kind, files, public_key, candidate)
        else:
            source.rename(files)
            sync(release_dir)
            sync(staged.parent)
        content = ({"latest.json": bounded_read(files / "latest.json", MANIFEST_LIMIT), "index.html": homepage(candidate.manifest),
                    "releases.html": release_index(root, version)}
                   if kind == "app" else {ENVELOPE: bounded_read(files / ENVELOPE)})
        if snapshot.exists() or snapshot.is_symlink():
            if (snapshot.is_symlink() or not snapshot.is_dir() or {p.name for p in snapshot.iterdir()} != content.keys()
                    or any((snapshot/name).is_symlink() or not (snapshot/name).is_file() or bounded_read(snapshot/name, len(data)) != data
                           for name, data in content.items())):
                raise ValueError("Existing snapshot differs from the verified release")
        else:
            with tempfile.TemporaryDirectory(dir=snapshots) as tmp:
                work = Path(tmp) / "current"
                work.mkdir(mode=0o755)
                for name, data in content.items():
                    target = work / name
                    target.write_bytes(data)
                    target.chmod(0o644)
                sync_tree(work)
                work.rename(snapshot)
            sync(snapshots)
        if kind == "app":
            alias = root / "releases" / version
            expected_target = Path("..") / ".snapshots" / snapshot.name
            if alias.is_symlink():
                if alias.readlink() != expected_target:
                    raise ValueError("Existing release page targets a different snapshot")
            else:
                alias.symlink_to(expected_target, target_is_directory=True)
                sync(alias.parent)
        if current != key:
            switch_current(root, kind, snapshot)


def unpack_upload(kind, stream, incoming):
    # The CI producer sends flat USTAR. Read fixed-size headers ourselves so a
    # PAX/long-name header cannot allocate its declared size before validation.
    total = 0
    count = 0
    while True:
        header = stream.read(tarfile.BLOCKSIZE)
        if header == bytes(tarfile.BLOCKSIZE):
            if stream.read(tarfile.BLOCKSIZE) != bytes(tarfile.BLOCKSIZE):
                raise ValueError("Incomplete tar end marker")
            padding = stream.read(tarfile.RECORDSIZE + 1)
            if len(padding) > tarfile.RECORDSIZE or any(padding):
                raise ValueError("Unexpected data following the upload")
            return
        if len(header) != tarfile.BLOCKSIZE or header[257:263] != tarfile.POSIX_MAGIC[:6]:
            raise ValueError("Expected a plain USTAR upload")
        member = tarfile.TarInfo.frombuf(header, "ascii", "strict")
        if member.type not in (tarfile.REGTYPE, tarfile.AREGTYPE) or not allowed_name(kind, member.name):
            raise ValueError("Unexpected upload entry")
        limit = 2 * 1024**3
        if kind == "catalog":
            limit = MAX_ENVELOPE
        elif member.name.endswith(".sig"):
            limit = 4096
        elif member.name in APP_METADATA:
            limit = MANIFEST_LIMIT
        count += 1
        total += member.size
        if not 0 < member.size <= limit or count > 40 or total > 12 * 1024**3:
            raise ValueError("Upload exceeds the release size limit")
        with (incoming / member.name).open("xb") as dst:
            remaining = member.size
            while remaining:
                block = stream.read(min(remaining, 1024 * 1024))
                if not block:
                    raise ValueError("Truncated upload")
                dst.write(block)
                remaining -= len(block)
        block_padding = (-member.size) % tarfile.BLOCKSIZE
        if stream.read(block_padding) != bytes(block_padding):
            raise ValueError("Invalid tar padding")


def receive(root, public_key, kind, stream):
    """Accept a stream of flat regular files from a forced-command SSH key."""
    initialize(root, kind)
    with tempfile.TemporaryDirectory(dir=root / ".staging") as tmp:
        incoming = Path(tmp) / "release"
        incoming.mkdir(mode=0o755)
        unpack_upload(kind, stream, incoming)
        key = stage_prepared(root, public_key, kind, incoming)
        promote(root, public_key, kind, key)
    return key


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--root", type=Path, default=os.environ.get("CR_SWITCH_ROOT", DEFAULT_ROOT))
    parser.add_argument("--public-key", type=Path, default=os.environ.get("CR_SWITCH_PUBLIC_KEY", DEFAULT_KEY))
    commands = parser.add_subparsers(dest="action", required=True)
    for channel in CHANNELS:
        command = commands.add_parser("stage-" + channel)
        command.add_argument("--source", type=Path, required=True)
    command = commands.add_parser("promote")
    command.add_argument("channel", choices=CHANNELS)
    command.add_argument("id")
    command.add_argument("--rollback", action="store_true", help="Restore a previously verified application snapshot")
    commands.add_parser("receive", help="Receive the tar stream from a forced-command SSH key")
    args = parser.parse_args()
    os.umask(0o022)
    try:
        if args.action.startswith("stage-"):
            print(stage(args.root, args.public_key, args.action.removeprefix("stage-"), args.source))
        elif args.action == "promote":
            promote(args.root, args.public_key, args.channel, args.id, args.rollback)
            print(args.id)
        else:
            original = os.environ.get("SSH_ORIGINAL_COMMAND", "")
            if original not in {"receive app", "receive catalog"}:
                raise ValueError("Invalid SSH upload command")
            print(receive(args.root, args.public_key, original.split()[1], sys.stdin.buffer))
    except (ValueError, OSError, tarfile.TarError) as error:
        parser.exit(1, f"Publication failed: {error}\n")


if __name__ == "__main__":
    main()
