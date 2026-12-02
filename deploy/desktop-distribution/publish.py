"""Publish verified desktop installers from official sources on kr."""

import argparse
from datetime import datetime, timezone
import fcntl
import hashlib
from importlib import import_module
import json
import os
from pathlib import Path
import re
import shutil
import tempfile
import time
from urllib.parse import urlsplit
import xml.etree.ElementTree as ET

from mirror_common import SAFE_FILENAME, file_sha256, write_json


BASE = Path('/mnt/data/cloudrelay-app-mirror')
PRODUCTS = {
    'claude': ('Claude', 'https://claude-download.cloudrelay.cn'),
    'codex': ('Codex', 'https://codex-download.cloudrelay.cn'),
}
VERSION = re.compile(r'[0-9]{1,12}(?:\.[0-9]{1,12}){2}')
FILESET = re.compile(r'[0-9]+\.[0-9]+\.[0-9]+-[a-f0-9]{16}')
SNAPSHOT = re.compile(r'publish-[0-9]+')
KEEP_RELEASES = 3
RETIRE_GRACE = 48 * 60 * 60
PUBLICATION_FORMAT = 2
SPARKLE_NS = 'http://www.andymatuschak.org/xml-namespaces/sparkle'
ET.register_namespace('sparkle', SPARKLE_NS)


def read_json(path):
    return json.loads(path.read_bytes())


def version_order(version):
    if not VERSION.fullmatch(version):
        raise ValueError('Official release has an unsupported version')
    return tuple(int(part) for part in version.split('.'))


def release_key(version, directory):
    files = []
    for path in sorted(directory.iterdir()):
        if not SAFE_FILENAME.fullmatch(path.name) or path.is_symlink() or not path.is_file():
            raise ValueError('Official release produced an invalid staged file')
        files.append((path.name, path.stat().st_size, file_sha256(path)))
    if not files:
        raise ValueError('Official release has no files')
    revision = json.dumps([PUBLICATION_FORMAT, files], separators=(',', ':')).encode()
    return f'{version}-{hashlib.sha256(revision).hexdigest()[:16]}'


def write_files(path, data):
    with path.open('wb') as stream:
        stream.write(data)
        stream.flush()
        os.fsync(stream.fileno())


def sync_path(path):
    fd = os.open(path, os.O_RDONLY)
    try:
        os.fsync(fd)
    finally:
        os.close(fd)


def rewrite_appcast(feed, directory, prefix):
    tree = ET.parse(feed)
    enclosures = tree.findall('.//enclosure')
    if not enclosures:
        raise ValueError(f'No Sparkle enclosures in {feed.name}')
    for enclosure in enclosures:
        filename = urlsplit(enclosure.get('url', '')).path.rsplit('/', 1)[-1]
        archive = directory / filename
        if (not SAFE_FILENAME.fullmatch(filename) or archive.suffix not in ('.zip', '.delta')
                or not archive.is_file() or archive.stat().st_size != int(enclosure.get('length', '0'))):
            raise ValueError(f'Sparkle enclosure disagrees with staged bytes in {feed.name}')
        enclosure.set('url', prefix + filename)
    write_files(feed, ET.tostring(tree.getroot(), encoding='utf-8', xml_declaration=True) + b'\n')


def write_checksums(directory, name):
    checksums = [f'{file_sha256(path)}  {path.name}\n' for path in sorted(directory.iterdir())]
    write_files(directory / name, ''.join(checksums).encode('ascii'))


def prepare_record(product, provider, stage, version, key, aliases):
    _, origin = PRODUCTS[product]
    prefix = f'/files/{key}/'
    if product == 'codex':
        for name in ('appcast.xml', 'appcast-x64.xml'):
            if (stage / name).is_file():
                rewrite_appcast(stage / name, stage, origin + prefix)
        write_checksums(stage, 'mirror-checksums.txt')
        aliases['checksums'] = 'mirror-checksums.txt'
    else:
        aliases['checksums'] = 'SHA256SUMS.txt'
    write_checksums(stage, 'SHA256SUMS.txt')
    items = []
    for path in sorted(stage.iterdir()):
        platform, label, kind = provider.describe(path.name) or ('校验', path.name, 'metadata')
        if path.suffix == '.delta':
            kind = 'delta'
        items.append({
            'name': path.name, 'url': prefix + path.name, 'bytes': path.stat().st_size,
            'sha256': file_sha256(path), 'platform': platform, 'label': label, 'kind': kind,
        })
    published = datetime.now(timezone.utc).isoformat(timespec='seconds').replace('+00:00', 'Z')
    record = {'key': key, 'version': version, 'published_at': published, 'assets': items,
              'checksums_url': prefix + 'SHA256SUMS.txt'}
    write_json(stage / '.verified.json', {'aliases': aliases, 'record': record})
    return record


def promote(root, source, aliases, catalog):
    snapshots = root / '.snapshots'
    snapshots.mkdir(exist_ok=True)
    for alias, filename in aliases.items():
        if not SAFE_FILENAME.fullmatch(alias) or not SAFE_FILENAME.fullmatch(filename) or not (source / filename).is_file():
            raise ValueError(f'Missing or invalid file for {alias}')
    for name in ('latest', 'api'):
        anchor = root / name
        target = Path('.current') / name
        if not (anchor.exists() or anchor.is_symlink()):
            anchor.symlink_to(target, target_is_directory=True)
        elif not anchor.is_symlink() or anchor.readlink() != target:
            raise ValueError(f'The {name} route has an unexpected target')

    with tempfile.TemporaryDirectory(prefix='.stage-', dir=snapshots) as working:
        candidate = Path(working) / 'snapshot'
        candidate.mkdir(mode=0o755)
        (candidate / 'latest').mkdir()
        (candidate / 'api').mkdir()
        for alias, filename in aliases.items():
            target = Path('../../..') / 'files' / source.name / filename
            (candidate / 'latest' / alias).symlink_to(target)
        write_json(candidate / 'api' / 'releases.json', catalog)
        for directory in (candidate / 'latest', candidate / 'api', candidate):
            sync_path(directory)
        published = snapshots / f'publish-{time.time_ns()}'
        candidate.rename(published)
        sync_path(snapshots)

    current = root / '.current'
    if current.is_symlink() and current.exists():
        os.utime(current.resolve(), None)
    pointer = root / '.next'
    pointer.unlink(missing_ok=True)
    pointer.symlink_to(Path('.snapshots') / published.name, target_is_directory=True)
    pointer.replace(current)
    sync_path(root)


def prune(root):
    active = (root / '.current').resolve()
    threshold = time.time() - RETIRE_GRACE
    retained = set()
    for snapshot in (root / '.snapshots').iterdir():
        if snapshot.is_symlink() or not snapshot.is_dir() or not SNAPSHOT.fullmatch(snapshot.name):
            continue
        if snapshot != active and snapshot.stat().st_mtime < threshold:
            shutil.rmtree(snapshot)
        else:
            retained.update(row['key'] for row in read_json(snapshot / 'api' / 'releases.json')['releases'])
    for release in (root / 'files').iterdir():
        if (not release.is_symlink() and release.is_dir() and FILESET.fullmatch(release.name)
                and release.name not in retained and release.stat().st_mtime < threshold):
            shutil.rmtree(release)
    for candidate in (root / '.staging').iterdir():
        if (candidate.name.startswith('official-') and candidate.is_dir() and not candidate.is_symlink()
                and candidate.stat().st_mtime < threshold):
            shutil.rmtree(candidate)


def sync(product, base=BASE):
    label, origin = PRODUCTS[product]
    provider = import_module(f'{product}_official')
    root = base / 'public' / product
    state = base / 'state' / product
    staging = root / '.staging'
    state.mkdir(mode=0o750, parents=True, exist_ok=True)
    staging.mkdir(mode=0o750, parents=True, exist_ok=True)
    (root / 'files').mkdir(exist_ok=True)
    with (state / 'sync.lock').open('a') as lock:
        fcntl.flock(lock, fcntl.LOCK_EX)
        index = root / 'api' / 'releases.json'
        records = read_json(index)['releases'] if index.is_file() else []
        previous = None
        if records:
            current_key = records[0]['key']
            if not FILESET.fullmatch(current_key):
                raise ValueError('The current catalog has an invalid release key')
            previous = root / 'files' / current_key
            prune(root)

        with tempfile.TemporaryDirectory(prefix='official-', dir=staging) as working:
            stage = Path(working) / 'release'
            stage.mkdir(mode=0o755)
            version, aliases = provider.prepare(stage, previous)
            current_version = version_order(version)
            if records and current_version < version_order(records[0]['version']):
                raise ValueError(f'Official release {version} is older than the published release')
            key = release_key(version, stage)
            if previous is not None and previous.name == key:
                print(f'{label} {version} is already current', flush=True)
                return

            destination = root / 'files' / key
            if destination.is_dir():
                verified = read_json(destination / '.verified.json')
                record, aliases = verified['record'], verified['aliases']
            else:
                record = prepare_record(product, provider, stage, version, key, aliases)
                # Providers can stage raw vendor metadata without opening it for writing here.
                for path in stage.iterdir():
                    sync_path(path)
                sync_path(stage)
                stage.rename(destination)
                sync_path(destination.parent)
            history = [row for row in records if row['version'] != version]
            catalog = {'product': label, 'releases': [record, *history[:KEEP_RELEASES - 1]]}
            promote(root, destination, aliases, catalog)
            print(f'Published {label} {version} at {origin} ({key})', flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('product', choices=PRODUCTS)
    args = parser.parse_args()
    os.umask(0o022)
    if not os.path.ismount('/mnt/data'):
        parser.exit(1, 'The /mnt/data data disk must be mounted before publishing\n')
    try:
        sync(args.product)
    except (OSError, ValueError, KeyError, RuntimeError, ET.ParseError) as error:
        parser.exit(1, f'{args.product} sync failed: {error}\n')


if __name__ == '__main__':
    main()
