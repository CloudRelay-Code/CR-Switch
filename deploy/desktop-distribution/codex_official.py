"""Synchronize the official OpenAI Sparkle and Microsoft Store packages."""

from base64 import b64decode, b64encode
from concurrent.futures import ThreadPoolExecutor
import ctypes
from dataclasses import dataclass
from functools import lru_cache
import json
import mmap
import os
from pathlib import Path
import re
from shutil import disk_usage
from struct import unpack
import subprocess
import sys
from urllib.parse import urlsplit
from xml.etree import ElementTree
from zipfile import BadZipFile, ZipFile

from mirror_common import MAX_ARTIFACT, MIN_FREE_SPACE, download, file_sha256, get, probe, write_json

SPARKLE_NS = "http://www.andymatuschak.org/xml-namespaces/sparkle"
SPARKLE = f"{{{SPARKLE_NS}}}"
SPARKLE_KEY = b64decode("mNfr1v9t63BfgDtlw4C8lRvSY6uMggIXABDOCi3tS6k=")
OPENAI_HOSTS = frozenset({"persistent.oaistatic.com"})
OPENAI_BASE = "https://persistent.oaistatic.com/codex-app-prod/"
PUBLIC_BASE = "https://codex-download.cloudrelay.cn/"
STORE_CATALOG_HOSTS = frozenset({"displaycatalog.mp.microsoft.com"})
STORE_CDN_HOSTS = frozenset({"tlu.dl.delivery.mp.microsoft.com", "dl.delivery.mp.microsoft.com"})
PRODUCT_ID = "9PLM9XGG6VKS"
PACKAGE = "OpenAI.Codex"
FAMILY = "OpenAI.Codex_2p2nqsd0c76g0"
PUBLISHER = "CN=50BDFD77-8903-4850-9FFE-6E8522F64D5B"
STORE_CATALOG = (
    f"https://displaycatalog.mp.microsoft.com/v7.0/products/{PRODUCT_ID}?market=US&languages=en-US,en,neutral"
)
STORE_LINK = Path(__file__).resolve().parent / "store-link" / "StoreLink"
FEEDS = {"arm64": "appcast.xml", "x64": "appcast-x64.xml"}
SAFE_NAME = re.compile(r"[a-zA-Z0-9][a-zA-Z0-9._-]*")
MONIKER = re.compile(r"OpenAI\.Codex_([0-9]+(?:\.[0-9]+){3})_(arm64|x64)__2p2nqsd0c76g0")
VERSION = re.compile(r"[0-9]+(?:\.[0-9]+){1,3}")
ElementTree.register_namespace("sparkle", SPARKLE_NS)


@dataclass
class MacRelease:
    tree: ElementTree.Element
    item: ElementTree.Element
    build: int
    version: str


@dataclass(frozen=True)
class SparkleArchive:
    url: str
    name: str
    length: str
    signature: str
    size: int


def load_mac_feed(data: bytes, arch: str) -> MacRelease:
    tree = ElementTree.fromstring(data)
    channel = tree.find("channel")
    if channel is None:
        raise ValueError("Invalid OpenAI Sparkle feed")
    items = channel.findall("item")
    builds = [
        (int(value), item)
        for item in items
        if (value := item.findtext(f"{SPARKLE}version", "")).isdigit()
    ]
    if not builds:
        raise ValueError("No builds in OpenAI Sparkle feed")
    build, item = max(builds, key=lambda entry: entry[0])
    version = item.findtext(f"{SPARKLE}shortVersionString", "")
    if build == 0 or not VERSION.fullmatch(version):
        raise ValueError("Invalid build or version in OpenAI Sparkle feed")
    hardware = item.findtext(f"{SPARKLE}hardwareRequirements")
    if hardware and hardware not in ({"x64", "x86_64"} if arch == "x64" else {"arm64"}):
        raise ValueError(f"OpenAI Sparkle feed has an unexpected architecture for {arch}")
    for older in items:
        if older is not item:
            channel.remove(older)
    return MacRelease(tree, item, build, version)


@lru_cache
def crypto_functions() -> ctypes.CDLL:
    lib = ctypes.CDLL("libcrypto.so.3")
    signatures = {
        "EVP_PKEY_new_raw_public_key_ex": (
            ctypes.c_void_p, (ctypes.c_void_p, ctypes.c_char_p, ctypes.c_char_p, ctypes.c_char_p, ctypes.c_size_t),
        ),
        "EVP_PKEY_free": (None, (ctypes.c_void_p,)),
        "EVP_MD_CTX_new": (ctypes.c_void_p, ()),
        "EVP_MD_CTX_free": (None, (ctypes.c_void_p,)),
        "EVP_DigestVerifyInit": (ctypes.c_int, (ctypes.c_void_p,) * 5),
        "EVP_DigestVerify": (
            ctypes.c_int, (ctypes.c_void_p, ctypes.c_char_p, ctypes.c_size_t, ctypes.c_void_p, ctypes.c_size_t),
        ),
    }
    for name, (result, arguments) in signatures.items():
        function = getattr(lib, name)
        function.restype = result
        function.argtypes = arguments
    return lib


def verify_sparkle(path: Path, signature: str) -> None:
    signed = b64decode(signature, validate=True)
    if len(signed) != 64:
        raise ValueError(f"Invalid Sparkle signature for {path.name}")
    lib = crypto_functions()
    key = lib.EVP_PKEY_new_raw_public_key_ex(None, b"ED25519", None, SPARKLE_KEY, len(SPARKLE_KEY))
    context = lib.EVP_MD_CTX_new()
    try:
        if not key or not context or lib.EVP_DigestVerifyInit(context, None, None, None, key) != 1:
            raise RuntimeError("Could not initialize Sparkle signature validation")
        # Ed25519 needs the whole message. Mapping it lets the OS reclaim the
        # underlying file pages without copying a large archive into Python.
        with path.open("rb") as stream, mmap.mmap(stream.fileno(), 0, access=mmap.ACCESS_COPY) as memory:
            pointer = ctypes.c_ubyte.from_buffer(memory)
            try:
                result = lib.EVP_DigestVerify(
                    context, signed, len(signed), ctypes.addressof(pointer), len(memory),
                )
            finally:
                del pointer
        if result != 1:
            raise ValueError(f"Invalid Sparkle signature for {path.name}")
    finally:
        lib.EVP_MD_CTX_free(context)
        lib.EVP_PKEY_free(key)


def package_size(size: int) -> int:
    if type(size) is not int or not 0 < size <= MAX_ARTIFACT:
        raise ValueError("Invalid official package size")
    return size


def valid_sha(value: str) -> str | None:
    return value if isinstance(value, str) and re.fullmatch(r"[0-9a-f]{64}", value) else None


def check_previous_mac(
    previous: Path | None, arch: str, directory_was_verified: bool, release: MacRelease,
) -> dict[tuple[str, str, str], str]:
    if previous is None:
        return {}
    prior_feed = previous / FEEDS[arch]
    if not prior_feed.is_file():
        return {}
    prior = load_mac_feed(prior_feed.read_bytes(), arch)
    if prior.build > release.build:
        raise ValueError(f"OpenAI Sparkle feed would downgrade macOS {arch} from build {prior.build}")
    if not directory_was_verified:
        return {}
    checksum_path = previous / "mirror-checksums.txt"
    if not checksum_path.is_file():
        return {}
    digests = {}
    for row in checksum_path.read_text().splitlines():
        fields = row.split()
        if len(fields) == 2 and valid_sha(fields[0]):
            digests[fields[1].lstrip("*")] = fields[0]
    previous_enclosures = {}
    for node in prior.item.iter("enclosure"):
        name = urlsplit(node.get("url", "")).path.rsplit("/", 1)[-1]
        if name in digests:
            entry = (name, node.get("length", ""), node.get(f"{SPARKLE}edSignature", ""))
            previous_enclosures[entry] = digests[name]
    return previous_enclosures


def parse_enclosure(node: ElementTree.Element, kind: str) -> SparkleArchive:
    url = node.get("url", "")
    name = url.removeprefix(OPENAI_BASE)
    if not SAFE_NAME.fullmatch(name) or not name.endswith(kind):
        raise ValueError("Unexpected OpenAI Sparkle artifact URL")
    length = node.get("length", "")
    signature = node.get(f"{SPARKLE}edSignature", "")
    if len(b64decode(signature, validate=True)) != 64:
        raise ValueError(f"Missing Sparkle signature for {name}")
    return SparkleArchive(url, name, length, signature, package_size(int(length)))


def prepare_enclosure(
    archive: SparkleArchive,
    stage: Path,
    previous: Path | None,
    old_digests: dict[tuple[str, str, str], str],
) -> None:
    cached_sha = old_digests.get((archive.name, archive.length, archive.signature))
    path = stage / archive.name
    if path.exists():
        raise ValueError(f"Duplicate OpenAI Sparkle artifact {archive.name}")
    try:
        cached_path = previous / archive.name if previous is not None else None
        download(archive.url, OPENAI_HOSTS, path, archive.size, cached_sha, previous=cached_path)
        if cached_sha is None:
            verify_sparkle(path, archive.signature)
    except (OSError, RuntimeError, ValueError):
        path.unlink(missing_ok=True)
        raise


def prepare_dmg(url: str, name: str, stage: Path, previous: Path | None, old: dict) -> dict:
    _, headers = probe(url, OPENAI_HOSTS, "HEAD")
    size = package_size(int(headers.get("content-length", "0")))
    etag = headers.get("etag")
    md5 = headers.get("content-md5")
    if md5 is not None:
        md5 = b64decode(md5, validate=True).hex()
        if len(md5) != 32:
            raise ValueError(f"Invalid OpenAI macOS DMG digest for {name}")
    cached_sha = None
    if etag and old.get("url") == url and old.get("etag") == etag and old.get("contentLength") == size:
        cached_sha = valid_sha(old.get("sha256"))
    sha = download(
        url, OPENAI_HOSTS, stage / name, size, cached_sha, md5=md5,
        previous=previous / name if previous is not None else None,
    )
    return {
        "downloadable": True, "etag": etag, "sha256": sha, "contentLength": size,
        "assetName": name, "url": url, "lastModified": headers.get("last-modified"),
    }


def prepare_mac(
    stage: Path, previous: Path | None, old_data: dict,
) -> tuple[str, dict[str, dict], dict[str, str]]:
    releases = {arch: load_mac_feed(get(OPENAI_BASE + feed, OPENAI_HOSTS), arch) for arch, feed in FEEDS.items()}
    versions = {(release.build, release.version) for release in releases.values()}
    if len(versions) != 1:
        raise ValueError("OpenAI Sparkle architectures currently advertise different builds")
    build, version = versions.pop()
    metadata = {}
    aliases = {}
    verified = old_data.get("syncSource") == "official"
    mac_metadata = old_data.get("sources", {}).get("macos", {}) if verified else {}
    archives = {}
    disks = {}
    caches = {}
    optional = []
    names = set()
    # Each DMG is probed by its download worker. Use the upper bound when
    # deciding whether parallel file writes can preserve the disk reserve.
    planned_bytes = len(releases) * MAX_ARTIFACT
    for arch, release in releases.items():
        caches[arch] = check_previous_mac(previous, arch, verified, release)
        full = release.item.find("enclosure")
        if full is None:
            raise ValueError(f"No OpenAI Sparkle full archive for {arch}")
        archive = parse_enclosure(full, ".zip")
        bundle = re.fullmatch(rf"(Codex|ChatGPT)-darwin-{arch}-{re.escape(version)}\.zip", archive.name)
        if bundle is None:
            raise ValueError(f"Unexpected OpenAI Sparkle archive name {archive.name}")
        archives[arch] = archive
        planned_bytes += archive.size
        disks[arch] = (f"{OPENAI_BASE}{bundle[1]}-{version}-{arch}.dmg", f"Codex-mac-{arch}.dmg")
        deltas = release.item.find(f"{SPARKLE}deltas")
        if deltas is not None:
            for delta in deltas.findall("enclosure"):
                try:
                    patch = parse_enclosure(delta, ".delta")
                    if patch.name in names:
                        raise ValueError("Duplicate OpenAI Sparkle delta")
                    names.add(patch.name)
                    planned_bytes += patch.size
                    optional.append((arch, deltas, delta, patch))
                except ValueError:
                    print(f"Omitting an unavailable or unverified OpenAI Sparkle delta for {arch}", file=sys.stderr)
                    deltas.remove(delta)

    workers = 3 if disk_usage(stage).free >= MIN_FREE_SPACE + planned_bytes else 1
    with ThreadPoolExecutor(max_workers=workers) as pool:
        full_downloads = [
            pool.submit(prepare_enclosure, archive, stage, previous, caches[arch])
            for arch, archive in archives.items()
        ]
        dmg_downloads = {
            arch: pool.submit(prepare_dmg, url, name, stage, previous, mac_metadata.get(arch, {}))
            for arch, (url, name) in disks.items()
        }
        for result in full_downloads:
            result.result()
        for arch, result in dmg_downloads.items():
            metadata[arch] = result.result()

        deltas_downloads = [
            (arch, parent, delta, pool.submit(prepare_enclosure, patch, stage, previous, caches[arch]))
            for arch, parent, delta, patch in optional
        ]
        for arch, parent, delta, result in deltas_downloads:
            try:
                result.result()
            except (OSError, RuntimeError, ValueError):
                print(f"Omitting an unavailable or unverified OpenAI Sparkle delta for {arch}", file=sys.stderr)
                parent.remove(delta)

    for arch, release in releases.items():
        feed = FEEDS[arch]
        ElementTree.ElementTree(release.tree).write(stage / feed, encoding="utf-8", xml_declaration=True)
        metadata[arch].update({
            "bundleVersion": str(build), "bundleShortVersion": version,
            "appcastUrl": PUBLIC_BASE + "latest/" + feed, "upstreamAppcastUrl": OPENAI_BASE + feed,
            "sparkleArchiveFileName": archives[arch].name,
            "sparklePublicEdKey": b64encode(SPARKLE_KEY).decode(),
            "minimumSystemVersion": release.item.findtext(f"{SPARKLE}minimumSystemVersion"),
        })
        aliases[f"mac-{'intel' if arch == 'x64' else arch}"] = disks[arch][1]
        aliases[feed] = feed
    return version, metadata, aliases


def windows_sha256(entry: dict) -> str:
    metadata = entry["catalog"]
    if metadata["hashAlgorithm"] != "SHA256":
        raise ValueError("Invalid Microsoft Store package hash algorithm")
    digest = b64decode(metadata["hash"], validate=True)
    if len(digest) != 32:
        raise ValueError("Invalid Microsoft Store package SHA-256")
    return digest.hex()


def catalog_records(data: dict) -> dict[str, dict]:
    records = {}
    for sku in data["Product"]["DisplaySkuAvailabilities"]:
        for entry in sku["Sku"]["Properties"].get("Packages", []):
            moniker = entry.get("PackageFullName", "")
            identity = MONIKER.fullmatch(moniker)
            if (
                identity is None
                or entry.get("PackageFormat") != "Msix"
                or entry.get("PackageFamilyName") != FAMILY
                or entry.get("Architectures") != [identity[2]]
            ):
                continue
            size = package_size(entry["MaxDownloadSizeInBytes"])
            record = {
                "architecture": identity[2], "downloadable": True, "version": identity[1],
                "packageMoniker": moniker, "contentLength": size, "assetName": f"{moniker}.Msix",
                "catalog": {
                    "packageFamilyName": FAMILY, "packageFullName": moniker,
                    "hashAlgorithm": entry["HashAlgorithm"], "hash": entry["Hash"], "contentLength": size,
                },
            }
            windows_sha256(record)
            if moniker in records and record != records[moniker]:
                raise ValueError(f"Microsoft Store returned conflicting metadata for {moniker}")
            records[moniker] = record
    return records


def resolve_store(arch: str) -> tuple[str, str]:
    result = subprocess.run(
        [STORE_LINK, PRODUCT_ID, arch, PACKAGE], capture_output=True, text=True, timeout=150, check=False,
    )
    fields = result.stdout.split()
    if result.returncode != 0 or len(fields) != 2:
        raise RuntimeError(f"Microsoft Store could not resolve the {arch} MSIX")
    moniker, url = fields
    identity = MONIKER.fullmatch(moniker)
    if identity is None or identity[2] != arch:
        raise ValueError(f"Microsoft Store returned the wrong MSIX identity for {arch}")
    parsed = urlsplit(url)
    if (
        parsed.scheme not in {"http", "https"} or parsed.hostname not in STORE_CDN_HOSTS
        or parsed.username is not None or parsed.password is not None or parsed.port is not None
        or parsed.fragment or not parsed.path.startswith("/filestreamingservice/files/")
    ):
        raise ValueError("Microsoft Store returned an unexpected download URL")
    return moniker, url


def read_windows_app_version(archive: ZipFile) -> str:
    # Electron stores the display version in the root package.json of its
    # ASAR archive. The four-word Chromium Pickle prefix is documented in
    # Electron's ASAR format and also used by the upstream MIT mirror reader.
    info = [
        item for item in archive.infolist()
        if (name := item.filename.replace("\\", "/").lower()) == "resources/app.asar"
        or name.endswith("/resources/app.asar")
    ]
    if len(info) != 1:
        raise ValueError("Cannot locate the Codex Electron application in MSIX")
    with archive.open(info[0]) as stream:
        prefix = stream.read(16)
        if len(prefix) != 16:
            raise ValueError("Missing Codex ASAR header in MSIX")
        marker, header_size, _, json_size = unpack("<IIII", prefix)
        if marker != 4 or not 0 < json_size <= header_size - 8 <= 8 * 1024**2:
            raise ValueError("Invalid Codex ASAR header in MSIX")
        header = json.loads(stream.read(json_size))
        try:
            entry = header["files"]["package.json"]
            start = int(entry["offset"])
            size = int(entry["size"])
        except (KeyError, TypeError, ValueError) as error:
            raise ValueError("Invalid root Codex package.json record in MSIX") from error
        offset = 8 + header_size + start
        if not 0 <= start <= 256 * 1024**2 or not 0 < size <= 1024**2 or offset + size > info[0].file_size:
            raise ValueError("Invalid root Codex package.json bounds in MSIX")
        stream.seek(offset)
        metadata = json.loads(stream.read(size))
    version = metadata.get("version") if isinstance(metadata, dict) else None
    if not isinstance(version, str) or not VERSION.fullmatch(version):
        raise ValueError("Invalid Codex Electron app version in MSIX")
    return version


def verify_windows(path: Path, record: dict) -> str:
    with ZipFile(path) as archive:
        manifests = [item for item in archive.infolist() if item.filename == "AppxManifest.xml"]
        if len(manifests) != 1 or manifests[0].file_size > 4 * 1024**2 or "AppxSignature.p7x" not in archive.namelist():
            raise ValueError("Invalid signed MSIX package")
        manifest = ElementTree.fromstring(archive.read(manifests[0]))
        identity = manifest.find("{*}Identity")
        expected = {
            "Name": PACKAGE, "Publisher": PUBLISHER,
            "Version": record["version"], "ProcessorArchitecture": record["architecture"],
        }
        if identity is None or any(identity.get(key) != value for key, value in expected.items()):
            raise ValueError(f"MSIX identity differs from the official Microsoft Store metadata for {path.name}")
        return record.get("appVersion") or read_windows_app_version(archive)


def published_data(previous: Path | None, name: str) -> dict:
    if previous is None or not (previous / name).is_file():
        return {}
    with (previous / name).open() as document:
        return json.load(document)


def previous_windows(previous: Path | None, arch: str) -> dict | None:
    try:
        data = published_data(previous, "mirror-manifest.json")["sources"]["windows"]
        entry = data["architectures"][arch]
        moniker = entry["packageMoniker"]
        identity = MONIKER.fullmatch(moniker)
        if (
            data["productId"] != PRODUCT_ID or identity is None or identity[2] != arch
            or entry["architecture"] != arch or not entry["downloadable"] or entry["version"] != identity[1]
            or entry["catalog"]["packageFamilyName"] != FAMILY
            or entry["catalog"]["contentLength"] != package_size(entry["contentLength"])
        ):
            return None
        windows_sha256(entry)
        old = {
            "architecture": arch, "downloadable": True, "version": identity[1],
            "packageMoniker": moniker, "contentLength": entry["contentLength"], "assetName": f"{moniker}.Msix",
            "catalog": {
                "packageFamilyName": FAMILY, "packageFullName": moniker,
                "hashAlgorithm": "SHA256", "hash": entry["catalog"]["hash"], "contentLength": entry["contentLength"],
            },
        }
        version = entry.get("appVersion")
        if isinstance(version, str) and VERSION.fullmatch(version):
            old["appVersion"] = version
        return old
    except (KeyError, TypeError, ValueError, OSError):
        return None


def version_key(version: str) -> tuple[int, ...]:
    return tuple(map(int, version.split(".")))


def reuse_windows(old: dict, previous: Path, stage: Path) -> dict:
    source = previous / old["assetName"]
    if source.stat().st_size != old["contentLength"] or file_sha256(source) != windows_sha256(old):
        raise ValueError(f"Previous Windows MSIX failed validation for {old['architecture']}")
    version = verify_windows(source, old)
    os.link(source, stage / source.name)
    return {**old, "appVersion": version}


def prepare_windows(arch: str, records: dict, stage: Path, previous: Path | None) -> dict:
    old = previous_windows(previous, arch)
    available = [record for record in records.values() if record["architecture"] == arch]
    current = records.get(old["packageMoniker"]) if old else None
    if current and current["catalog"] == old["catalog"] and all(
        version_key(record["version"]) <= version_key(old["version"]) for record in available
    ):
        try:
            return reuse_windows(old, previous, stage)
        except (OSError, ValueError, BadZipFile, ElementTree.ParseError):
            # Repair a damaged cache from official sources.
            pass
    path = None
    try:
        if not available:
            raise ValueError(f"No Microsoft catalog metadata for {arch}")
        moniker, url = resolve_store(arch)
        record = records.get(moniker)
        if record is None or record["architecture"] != arch:
            raise ValueError(f"Microsoft Store delivery and its catalog disagree for {arch}")
        if old and version_key(record["version"]) < version_key(old["version"]):
            raise ValueError(f"Microsoft Store would downgrade the {arch} MSIX")
        path = stage / record["assetName"]
        download(
            url, STORE_CDN_HOSTS, path, record["contentLength"], windows_sha256(record),
            previous=previous / path.name if previous is not None else None, allow_http=True,
        )
        if old and old["catalog"] == record["catalog"] and "appVersion" in old:
            record = {**record, "appVersion": old["appVersion"]}
        return {**record, "appVersion": verify_windows(path, record)}
    except (OSError, ValueError, RuntimeError, subprocess.TimeoutExpired, BadZipFile, ElementTree.ParseError) as error:
        if path is not None:
            path.unlink(missing_ok=True)
        if old is None:
            raise
        print(f"Keeping the previously verified Windows {arch} MSIX: {type(error).__name__}", file=sys.stderr)
        return reuse_windows(old, previous, stage)


def describe(name: str) -> tuple[str, str, str] | None:
    if name.endswith(".Msix") and (match := MONIKER.fullmatch(name.removesuffix(".Msix"))):
        return "Windows", f"Windows {match[2].upper()} 安装包", "installer"
    if name in {"Codex-mac-arm64.dmg", "Codex-mac-x64.dmg"}:
        arch = "Apple 芯片" if "-arm64" in name else "Intel"
        return "macOS", f"macOS {arch} 安装包", "installer"
    if re.fullmatch(r"(ChatGPT|Codex)-darwin-(arm64|x64)-[0-9.]+\.zip", name):
        arch = "Apple 芯片" if "-arm64-" in name else "Intel"
        return "macOS", f"macOS {arch} 完整更新包", "update"
    if re.fullmatch(r"(ChatGPT|Codex)[0-9]+-[0-9]+-(arm64|x64)\.delta", name):
        arch = "Apple 芯片" if "-arm64." in name else "Intel"
        return "macOS", f"macOS {arch} 增量更新包", "delta"
    return None


def prepare(stage: Path, previous: Path | None) -> tuple[str, dict[str, str]]:
    version, macos, aliases = prepare_mac(stage, previous, published_data(previous, "release-manifest.json"))
    try:
        records = catalog_records(json.loads(get(STORE_CATALOG, STORE_CATALOG_HOSTS)))
    except (OSError, RuntimeError, KeyError, TypeError, ValueError):
        print("Microsoft Store catalog is unavailable", file=sys.stderr)
        records = {}
    windows = {arch: prepare_windows(arch, records, stage, previous) for arch in ("x64", "arm64")}
    manifest = {
        "schemaVersion": 5, "codexVersion": version, "syncSource": "official",
        "sources": {
            "macos": macos,
            "windows": {
                **windows["x64"], "productId": PRODUCT_ID, "architectures": windows,
                "updateManifest": {"storeProductId": PRODUCT_ID, "packageIdentity": PACKAGE},
            },
        },
    }
    write_json(stage / "mirror-manifest.json", manifest)
    write_json(stage / "release-manifest.json", manifest)
    aliases.update({
        "manifest": "mirror-manifest.json",
        "win": windows["x64"]["assetName"], "win-x64": windows["x64"]["assetName"],
        "win-arm64": windows["arm64"]["assetName"],
    })
    return version, aliases
