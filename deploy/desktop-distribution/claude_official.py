"""Mirror unmodified installers and signed Linux proof from Anthropic."""

from base64 import b64decode
from binascii import Error as Base64Error
from dataclasses import dataclass
from datetime import datetime, timedelta, timezone
from email.parser import Parser
from email.utils import parsedate_to_datetime
import gzip
from hashlib import sha256
from io import BytesIO
import json
from pathlib import Path
import re
import subprocess
import tempfile
from urllib.parse import urlsplit

from mirror_common import MAX_ARTIFACT, download, get, probe, write_json


UPDATE_API = "https://api.anthropic.com/api/desktop"
DOWNLOAD_HOST = "downloads.claude.ai"
DOWNLOAD_HOSTS = frozenset({DOWNLOAD_HOST})
PROBE_HOSTS = DOWNLOAD_HOSTS | {"api.anthropic.com"}
APT_BASE = f"https://{DOWNLOAD_HOST}/claude-desktop/apt/stable/dists/stable"
APT_KEY = Path(__file__).resolve().parent / "vendor" / "claude.gpg"
APT_FINGERPRINT = "31DDDE24DDFAB679F42D7BD2BAA929FF1A7ECACE"
MAX_INDEX_BYTES = 12 * 1024 * 1024
MANIFEST = "release-manifest.json"


@dataclass(frozen=True)
class Variant:
    platform: str
    upstream_platform: str
    arch: str
    extension: str
    alias: str
    filename: str
    apt_arch: str | None = None


VARIANTS = (
    Variant("macos", "darwin", "universal", "dmg", "mac", "Claude-mac-universal.dmg"),
    Variant("windows", "win32", "x64", "msix", "win-x64", "Claude-win-x64.msix"),
    Variant("windows", "win32", "arm64", "msix", "win-arm64", "Claude-win-arm64.msix"),
    Variant("linux", "linux", "x64", "deb", "linux-x64", "Claude-linux-x64.deb", "amd64"),
    Variant("linux", "linux", "arm64", "deb", "linux-arm64", "Claude-linux-arm64.deb", "arm64"),
)
PLATFORM_NAMES = {"macos": "macOS", "windows": "Windows", "linux": "Linux"}


@dataclass(frozen=True)
class Artifact:
    variant: Variant
    url: str
    version: str
    size: int
    md5: str


def _version_key(value: object) -> tuple[int, ...]:
    if (
        not isinstance(value, str)
        or len(value) > 64
        or not re.fullmatch(r"[0-9]+(?:\.[0-9]+)*", value)
    ):
        raise ValueError(f"Invalid Claude Desktop release version {value!r}")
    components = tuple(int(component) for component in value.split("."))
    if any(component >= 2**64 for component in components):
        raise ValueError(f"Invalid Claude Desktop release version {value!r}")
    return components


def _probe_artifact(variant: Variant) -> Artifact:
    upstream = f"{variant.upstream_platform}/{variant.arch}"
    endpoint = f"{UPDATE_API}/{upstream}/{variant.extension}/latest/redirect"
    url, headers = probe(endpoint, PROBE_HOSTS, method="GET")
    location = urlsplit(url)
    version_path = re.fullmatch(
        rf"/releases/{upstream}/([0-9.]+)/Claude-[a-zA-Z0-9_-]+\.{variant.extension}",
        location.path,
    )
    if (
        location.scheme != "https"
        or location.netloc != DOWNLOAD_HOST
        or location.query
        or location.fragment
        or version_path is None
    ):
        raise RuntimeError(f"Unexpected Anthropic release URL for {variant.alias}")
    version = version_path[1]
    _version_key(version)

    length = headers.get("content-length", "")
    if not re.fullmatch(r"[1-9][0-9]{0,9}", length) or int(length) > MAX_ARTIFACT:
        raise RuntimeError(f"Invalid Anthropic content length for {variant.alias}")
    hash_fields = (field.strip() for field in headers.get("x-goog-hash", "").split(","))
    md5_values = [field.removeprefix("md5=") for field in hash_fields if field.startswith("md5=")]
    try:
        md5 = b64decode(md5_values[0], validate=True) if len(md5_values) == 1 else b""
    except Base64Error as error:
        raise RuntimeError(f"Invalid Anthropic GCS MD5 for {variant.alias}") from error
    if len(md5) != 16:
        raise RuntimeError(f"Missing or invalid Anthropic GCS MD5 for {variant.alias}")
    return Artifact(variant, url, version, int(length), md5.hex())


def _verify_inrelease(signed: bytes) -> str:
    with tempfile.TemporaryDirectory() as directory:
        temp = Path(directory)
        source = temp / "InRelease"
        source.write_bytes(signed)
        release = temp / "Release"
        result = subprocess.run(
            [
                "gpgv", "--homedir", directory, "--keyring", str(APT_KEY),
                "--status-fd", "1", "--output", str(release), str(source),
            ],
            capture_output=True,
            text=True,
            timeout=15,
        )
        status = [
            line.removeprefix("[GNUPG:] ").split()
            for line in result.stdout.splitlines()
            if line.startswith("[GNUPG:] ")
        ]
        valid = any(
            fields[0] == "VALIDSIG"
            and (fields[1:2] == [APT_FINGERPRINT] or fields[10:11] == [APT_FINGERPRINT])
            for fields in status if fields
        )
        rejected = any(
            fields[0] in {"REVKEYSIG", "EXPKEYSIG", "EXPSIG", "BADSIG"}
            for fields in status if fields
        )
        if result.returncode or not valid or rejected:
            raise RuntimeError("Anthropic InRelease did not validate against the pinned signing key")
        return release.read_text(encoding="utf-8")


def _verified_date(value: str) -> datetime:
    try:
        date = parsedate_to_datetime(value)
    except (TypeError, ValueError) as error:
        raise RuntimeError("Invalid date in the signed Anthropic InRelease") from error
    if date.tzinfo is None:
        raise RuntimeError("Missing timezone in the signed Anthropic InRelease")
    return date


def _apt_proof(stage: Path, assets: list[Artifact]) -> dict[str, str]:
    signed = get(f"{APT_BASE}/InRelease", DOWNLOAD_HOSTS, MAX_INDEX_BYTES)
    release = Parser().parsestr(_verify_inrelease(signed), headersonly=True)
    now = datetime.now(timezone.utc)
    dates = release.get_all("Date", [])
    expirations = release.get_all("Valid-Until", [])
    if len(dates) != 1 or len(expirations) > 1:
        raise RuntimeError("Missing or ambiguous date in the signed Anthropic InRelease")
    if _verified_date(dates[0]) > now + timedelta(minutes=10):
        raise RuntimeError("Anthropic InRelease is dated in the future")
    if expirations and _verified_date(expirations[0]) <= now:
        raise RuntimeError("Anthropic InRelease has expired")

    hashes = release.get_all("SHA256", [])
    if len(hashes) != 1:
        raise RuntimeError("Anthropic InRelease must have one SHA256 section")
    checksums = [line.split() for line in hashes[0].splitlines()]

    deb_digests = {}
    for asset in assets:
        arch = asset.variant.apt_arch
        index_path = f"main/binary-{arch}/Packages.gz"
        index = get(f"{APT_BASE}/{index_path}", DOWNLOAD_HOSTS, MAX_INDEX_BYTES)
        rows = [row for row in checksums if len(row) == 3 and row[2] == index_path]
        if (
            len(rows) != 1
            or rows[0][0].lower() != sha256(index).hexdigest()
            or rows[0][1] != str(len(index))
        ):
            raise RuntimeError(f"Anthropic InRelease does not match the {arch} package index")

        with gzip.GzipFile(fileobj=BytesIO(index)) as compressed:
            raw = compressed.read(MAX_INDEX_BYTES + 1)
        if len(raw) > MAX_INDEX_BYTES:
            raise RuntimeError(f"Anthropic {arch} package index exceeds its size limit")
        packages = [
            Parser().parsestr(block, headersonly=True)
            for block in raw.decode("utf-8").replace("\r\n", "\n").split("\n\n")
        ]
        matches = [
            package
            for package in packages
            if package.get_all("Package") == ["claude-desktop"]
            and package.get_all("Architecture") == [arch]
            and package.get_all("Version") == [asset.version]
        ]
        if len(matches) != 1:
            raise RuntimeError(f"Signed Anthropic {arch} index does not uniquely cover Claude {asset.version}")
        package = matches[0]
        digest = package.get_all("SHA256", [])
        paths = package.get_all("Filename", [])
        if (
            package.get_all("Size") != [str(asset.size)]
            or len(digest) != 1
            or not re.fullmatch(r"[a-fA-F0-9]{64}", digest[0])
            or len(paths) != 1
            or not paths[0].startswith("pool/")
            or not paths[0].endswith(".deb")
            or any(part in {"", ".", ".."} for part in paths[0].split("/"))
        ):
            raise RuntimeError(f"Invalid Anthropic {arch} package record for Claude {asset.version}")
        (stage / f"Packages-{arch}.gz").write_bytes(index)
        deb_digests[asset.variant.alias] = digest[0].lower()

    (stage / "InRelease").write_bytes(signed)
    return deb_digests


def _reject_downgrades(previous: Path, assets: list[Artifact]) -> None:
    try:
        manifest = json.loads((previous / MANIFEST).read_text(encoding="utf-8"))
        sources = manifest["sources"]
        versions = {
            asset.variant.alias: _version_key(sources[asset.variant.platform][asset.variant.arch]["version"])
            for asset in assets
        }
    except (OSError, TypeError, ValueError, KeyError) as error:
        raise RuntimeError("Cannot read current Claude Desktop versions for downgrade protection") from error

    for asset in assets:
        if _version_key(asset.version) < versions[asset.variant.alias]:
            raise RuntimeError(f"Refusing Anthropic downgrade for {asset.variant.alias} to {asset.version}")


def prepare(stage: Path, previous: Path | None) -> tuple[str, dict[str, str]]:
    """Prepare a complete Claude Desktop snapshot for the publisher."""
    assets = [_probe_artifact(variant) for variant in VARIANTS]
    if previous is not None:
        _reject_downgrades(previous, assets)
    apt_digests = _apt_proof(stage, [asset for asset in assets if asset.variant.apt_arch])

    sources = {}
    aliases = {"manifest": MANIFEST}
    for asset in assets:
        variant = asset.variant
        digest = download(
            asset.url, DOWNLOAD_HOSTS, stage / variant.filename, asset.size,
            sha256=apt_digests.get(variant.alias), md5=asset.md5,
            previous=previous / variant.filename if previous is not None else None,
        )
        sources.setdefault(variant.platform, {})[variant.arch] = {
            "assetName": variant.filename,
            "version": asset.version,
            "url": asset.url,
            "contentLength": asset.size,
            "sha256": digest,
        }
        aliases[variant.alias] = variant.filename
    version = max((asset.version for asset in assets), key=_version_key)
    write_json(stage / MANIFEST, {"schemaVersion": 2, "version": version, "sources": sources})
    return version, aliases


def describe(name: str) -> tuple[str, str, str] | None:
    """Return the platform, display label, and type for a published installer."""
    for variant in VARIANTS:
        if variant.filename == name:
            platform = PLATFORM_NAMES[variant.platform]
            arch = "通用" if variant.arch == "universal" else variant.arch.upper()
            return platform, f"{platform} {arch} 安装包", "installer"
    return None
