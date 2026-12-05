"""Sign or verify the public CR-Switch database compatibility catalog."""

import argparse
import base64
import json
from pathlib import Path
import re
import tempfile

from release import TAURI_CONFIG, VERSION_PATTERN, read_json, release_version, sign_package, verify_signature, version_tuple

DOMAIN = "cr-switch.database-compatibility"
MAX_ENVELOPE = 256 * 1024
SEMVER_ID = r"(?:0|[1-9][0-9]*|[0-9A-Za-z-]*[a-zA-Z-][0-9A-Za-z-]*)"
SEMVER = rf"{VERSION_PATTERN}(?:-{SEMVER_ID}(?:\.{SEMVER_ID})*)?(?:\+[0-9A-Za-z-]+(?:\.[0-9A-Za-z-]+)*)?"


def parse_json(data):
    def unique(pairs):
        result = dict(pairs)
        if len(pairs) != len(result):
            raise ValueError("Duplicate JSON field")
        return result
    return json.loads(data, object_pairs_hook=unique)


def check_catalog(catalog):
    if (not isinstance(catalog, dict) or catalog.keys() != {"domain", "format", "revision", "rules"}
            or catalog["domain"] != DOMAIN or type(catalog["format"]) is not int or catalog["format"] != 1
            or type(catalog["revision"]) is not int or not 0 < catalog["revision"] < 2**64
            or not isinstance(catalog["rules"], list)):
        raise ValueError("Invalid catalog format or revision")
    seen = set()
    for rule in catalog["rules"]:
        if (not isinstance(rule, dict) or rule.keys() != {"userVersion", "schemaId", "adapter", "minClient"}
                or type(rule["userVersion"]) is not int or not 29 < rule["userVersion"] < 2**31
                or not isinstance(rule["schemaId"], str) or not re.fullmatch(r"[a-f0-9]{64}", rule["schemaId"])
                or not isinstance(rule["adapter"], str) or not rule["adapter"]
                or not isinstance(rule["minClient"], str) or not re.fullmatch(SEMVER, rule["minClient"])):
            raise ValueError("Invalid compatibility rule")
        pair = (rule["userVersion"], rule["schemaId"])
        if pair in seen:
            raise ValueError("Duplicate database format")
        seen.add(pair)


def canonical_payload(catalog):
    check_catalog(catalog)
    rules = sorted(catalog["rules"], key=lambda rule: (rule["userVersion"], rule["schemaId"]))
    return (json.dumps({**catalog, "rules": rules}, sort_keys=True, separators=(",", ":")) + "\n").encode("ascii")


def public_key_line(path):
    lines = path.read_text(encoding="ascii").splitlines()
    if len(lines) != 2 or not lines[0].startswith("untrusted comment:"):
        raise ValueError("Expected a Minisign text public key")
    if len(base64.b64decode(lines[1], validate=True)) != 42:
        raise ValueError("Invalid Minisign public key")
    return lines[1]


def bounded_read(path, limit=MAX_ENVELOPE):
    with path.open("rb") as source:
        data = source.read(limit + 1)
    if len(data) > limit:
        raise ValueError(f"{path.name} exceeds the size limit")
    return data


def verify_envelope(data, public_key):
    if len(data) > MAX_ENVELOPE:
        raise ValueError("Catalog envelope exceeds the size limit")
    envelope = parse_json(data)
    if (not isinstance(envelope, dict) or envelope.keys() != {"payload", "signature"}
            or not isinstance(envelope["signature"], str) or not isinstance(envelope["payload"], str)):
        raise ValueError("Invalid catalog envelope")
    payload = base64.b64decode(envelope["payload"], validate=True)
    with tempfile.TemporaryDirectory() as directory:
        path = Path(directory) / "compatibility-v1.payload.json"
        path.write_bytes(payload)
        verify_signature(path, envelope["signature"], public_key_line(public_key))
    catalog = parse_json(payload)
    check_catalog(catalog)
    return catalog, payload


def sign_catalog(source, output, version):
    # The updater public key and the signing secret must identify the same key.
    catalog = parse_json(bounded_read(source))
    payload = canonical_payload(catalog)
    for rule in catalog["rules"]:
        if rule["adapter"] != "AntigravityProxyV1" or version_tuple(rule["minClient"]) > version_tuple(version):
            raise ValueError("Rule requires an adapter absent from this release")
    encoded_key = read_json(TAURI_CONFIG)["plugins"]["updater"]["pubkey"]
    with tempfile.TemporaryDirectory() as directory:
        key = Path(directory) / "public.key"
        key.write_bytes(base64.b64decode(encoded_key, validate=True))
        path = Path(directory) / "compatibility-v1.payload.json"
        path.write_bytes(payload)
        signature = sign_package(path, version, public_key_line(key))
        envelope = {"payload": base64.b64encode(payload).decode("ascii"), "signature": signature}
        data = (json.dumps(envelope, separators=(",", ":")) + "\n").encode()
        verify_envelope(data, key)
    output.write_bytes(data)
    print(f"Signed database rules revision {catalog['revision']} ({len(catalog['rules'])} rules)")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="action", required=True)
    verify = commands.add_parser("verify-public")
    verify.add_argument("--envelope", type=Path, required=True)
    verify.add_argument("--public-key", type=Path, required=True)
    verify.add_argument("--candidate-version", help="Installation version reported alongside this independent revision")
    sign = commands.add_parser("sign")
    sign.add_argument("--source", type=Path, default=Path("deploy/cr-switch-download/catalog.json"))
    sign.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()
    try:
        if args.action == "sign":
            sign_catalog(args.source, args.output, release_version())
        else:
            catalog, _ = verify_envelope(bounded_read(args.envelope), args.public_key)
            candidate = ""
            if args.candidate_version:
                version_tuple(args.candidate_version)
                candidate = f", candidate {args.candidate_version}"
            print(f"Verified database rules revision {catalog['revision']} ({len(catalog['rules'])} rules{candidate})")
    except (OSError, ValueError) as error:
        parser.exit(1, f"Catalog operation failed: {error}\n")


if __name__ == "__main__":
    main()
