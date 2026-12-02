"""Read official release metadata and stage verified artifact bytes."""

from functools import lru_cache
from http.client import HTTPException
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import time
from urllib.error import HTTPError, URLError
from urllib.parse import urlsplit
from urllib.request import HTTPRedirectHandler, Request, build_opener


USER_AGENT = 'CloudRelay-Desktop-Mirror/2.0 (+https://cloudrelay.cn)'
SAFE_FILENAME = re.compile(r'[A-Za-z0-9][A-Za-z0-9._+~-]{0,185}')
MIN_FREE_SPACE = 3 * 1024**3
MAX_ARTIFACT = 2 * 1024**3
CHUNK_BYTES = 1024 * 1024


class SourceError(RuntimeError):
    """The official source could not return usable metadata or bytes."""


def validate_source(url, hosts, allow_http):
    address = urlsplit(url)
    expected_ports = {'https': 443}
    if allow_http:
        expected_ports['http'] = 80
    if (address.scheme not in expected_ports or address.hostname not in hosts
            or address.username is not None or address.password is not None
            or address.fragment or address.port not in (None, expected_ports[address.scheme])):
        raise SourceError('Unexpected official download destination')
    return address.hostname


class OfficialRedirect(HTTPRedirectHandler):
    max_redirections = 3

    def __init__(self, hosts, allow_http):
        self.hosts = hosts
        self.allow_http = allow_http

    def redirect_request(self, req, fp, code, msg, headers, newurl):
        validate_source(newurl, self.hosts, self.allow_http)
        if req.get_method() == 'HEAD':
            return Request(newurl, headers=req.headers, method='HEAD')
        return super().redirect_request(req, fp, code, msg, headers, newurl)


def open_source(url, hosts, method='GET', headers=None, allow_http=False):
    hosts = frozenset(hosts)
    host = validate_source(url, hosts, allow_http)
    request = Request(url, method=method, headers={
        'User-Agent': USER_AGENT, 'Accept-Encoding': 'identity', **(headers or {}),
    })
    try:
        opener = build_opener(OfficialRedirect(hosts, allow_http))
        return opener.open(request, timeout=30)
    except HTTPError as error:
        error.close()
        raise SourceError(f'{host} returned HTTP {error.code}') from None
    except (URLError, OSError, HTTPException):
        raise SourceError(f'Could not connect to {host}') from None


def get(url, hosts, limit=2_000_000):
    try:
        with open_source(url, hosts) as response:
            data = response.read(limit + 1)
    except (HTTPException, OSError):
        raise SourceError(f'Could not read metadata from {urlsplit(url).hostname}') from None
    if len(data) > limit:
        raise SourceError('Official release metadata exceeds its size limit')
    return data


def probe(url, hosts, method='HEAD'):
    with open_source(url, hosts, method=method) as response:
        headers = {name.lower(): ', '.join(response.headers.get_all(name)) for name in response.headers}
        return response.geturl(), headers


@lru_cache(maxsize=64)
def _hashes(path, inode, size, modified):
    sha256 = hashlib.sha256()
    md5 = hashlib.md5(usedforsecurity=False)
    with path.open('rb') as stream:
        for chunk in iter(lambda: stream.read(CHUNK_BYTES), b''):
            sha256.update(chunk)
            md5.update(chunk)
    return sha256.hexdigest(), md5.hexdigest()


def file_hashes(path):
    stat = path.stat()
    return _hashes(path, stat.st_ino, stat.st_size, stat.st_mtime_ns)


def file_sha256(path):
    return file_hashes(path)[0]


def _transfer(url, hosts, destination, size, allow_http):
    offset = destination.stat().st_size if destination.is_file() else 0
    if offset >= size:
        return
    if shutil.disk_usage(destination.parent).free < size - offset + MIN_FREE_SPACE:
        raise ValueError(f'Insufficient disk space to stage {destination.name} with the 3 GiB reserve')
    range_header = {'Range': f'bytes={offset}-'} if offset else None
    with open_source(url, hosts, headers=range_header, allow_http=allow_http) as response:
        if response.status == 200:
            offset = 0
        elif (response.status != 206 or not offset
              or response.headers.get('Content-Range') != f'bytes {offset}-{size - 1}/{size}'):
            raise SourceError(f'Unexpected download range for {destination.name}')
        expected_length = response.headers.get('Content-Length')
        if expected_length is not None and expected_length != str(size - offset):
            raise SourceError(f'Unexpected download length for {destination.name}')
        with destination.open('ab' if offset else 'wb') as stream:
            remaining = size - offset
            while remaining:
                chunk = response.read(min(CHUNK_BYTES, remaining))
                if not chunk:
                    raise SourceError(f'Incomplete download for {destination.name}')
                stream.write(chunk)
                remaining -= len(chunk)
            if response.read(1):
                destination.unlink()
                raise SourceError(f'Download exceeds the expected size for {destination.name}')
            stream.flush()
            os.fsync(stream.fileno())


def download(url, hosts, destination, size, sha256=None, *, md5=None, previous=None, allow_http=False):
    """Keep vendor bytes unchanged and return their SHA-256 after verification."""
    if not SAFE_FILENAME.fullmatch(destination.name) or not 0 < size <= MAX_ARTIFACT:
        raise ValueError('Invalid official artifact name or size')
    if allow_http and not (sha256 and re.fullmatch(r'[a-f0-9]{64}', sha256)):
        raise ValueError('Microsoft delivery over HTTP requires an authenticated SHA-256')
    validate_source(url, frozenset(hosts), allow_http)
    if previous and previous.is_file() and not previous.is_symlink() and previous.stat().st_size == size:
        if sha256 or md5:
            old_sha256, old_md5 = file_hashes(previous)
            if (sha256 is None or sha256 == old_sha256) and (md5 is None or md5 == old_md5):
                os.link(previous, destination)
                print(f'Reused verified {destination.name} ({size:,} bytes)', flush=True)
                return old_sha256

    for attempt in range(3):
        try:
            _transfer(url, hosts, destination, size, allow_http)
            actual_sha256, actual_md5 = file_hashes(destination)
            if (sha256 is not None and sha256 != actual_sha256) or (md5 is not None and md5 != actual_md5):
                destination.unlink()
                raise SourceError(f'Official checksum mismatch for {destination.name}')
            print(f'Staged {destination.name} ({size:,} bytes)', flush=True)
            return actual_sha256
        except (SourceError, OSError, HTTPException):
            if attempt == 2:
                raise SourceError(f'Could not verify download for {destination.name}') from None
            time.sleep(2 ** attempt)
    raise AssertionError('Download attempts exhausted')


def write_json(path: Path, value):
    with path.open('w', encoding='utf-8', newline='\n') as stream:
        json.dump(value, stream, ensure_ascii=False, indent=2, sort_keys=True)
        stream.write('\n')
        stream.flush()
        os.fsync(stream.fileno())
