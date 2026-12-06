"""Verify the packaged gateway through Caddy HTTPS in an isolated Compose project."""
import argparse
import json
import os
from pathlib import Path
import secrets
import ssl
import subprocess
import tempfile
import time
import urllib.error
import urllib.request

ROOT = Path(__file__).resolve().parents[3]
DEPLOY = ROOT / "deploy/cursor-gateway"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--no-build", action="store_true", help="use the already built local image")
    args = parser.parse_args()
    project = "crs-cursor-smoke-" + secrets.token_hex(5)
    env = {**os.environ, "CRS_GATEWAY_DOMAIN": "localhost"}
    with tempfile.TemporaryDirectory() as tmp:
        stage = Path(tmp)
        override = stage / "override.yaml"
        # Caddy provisions its local CA for localhost using the deployment's real Caddyfile.
        override.write_text('services:\n  caddy:\n    ports: !override ["127.0.0.1::443"]\n', encoding="utf-8")
        compose = ["docker", "compose", "-p", project, "-f", str(DEPLOY / "compose.yaml"), "-f", str(override)]

        def run(*commands, capture=False):
            return subprocess.run(compose + list(commands), check=True, env=env, text=True,
                                  stdout=subprocess.PIPE if capture else None).stdout

        try:
            if not args.no_build:
                run("build", "gateway")
            run("run", "--rm", "--no-deps", "gateway", "init", "--data-dir", "/data")
            run("up", "-d", "--no-build")
            port = run("port", "caddy", "443", capture=True).strip().rsplit(":", 1)[1]
            for i in range(90):
                cert = stage / "root.crt"
                try:
                    run("cp", "caddy:/data/caddy/pki/authorities/local/root.crt", str(cert), capture=True)
                    break
                except subprocess.CalledProcessError:
                    if i == 89:
                        raise
                    time.sleep(1)
            client = urllib.request.build_opener(urllib.request.ProxyHandler({}),
                     urllib.request.HTTPSHandler(context=ssl.create_default_context(cafile=str(cert))))
            tokens = {}
            for scope in ("chat", "admin"):
                dest = stage / scope
                run("cp", f"gateway:/data/{scope}.token", str(dest))
                tokens[scope] = dest.read_text().strip()

            def status(path, token):
                req = urllib.request.Request(f"https://localhost:{port}{path}", headers={"Authorization": "Bearer " + token})
                try:
                    with client.open(req, timeout=5) as res:
                        return res.status, json.load(res)
                except urllib.error.HTTPError as err:
                    return err.status, {}

            # The local CA may already exist while Caddy or the upstream is still starting.
            for i in range(45):
                try:
                    models = status("/v1/models", tokens["chat"])
                except (urllib.error.URLError, TimeoutError):
                    if i == 44:
                        raise
                else:
                    if models[0] not in (502, 503, 504) or i == 44:
                        break
                time.sleep(1)
            assert models == (200, {"object": "list", "data": []})
            assert status("/v1/models", "fixture-wrong")[0] == 401
            assert status("/v1/models", tokens["admin"])[0] == 401
            assert status("/admin/v1/config", tokens["chat"])[0] == 401
            assert status("/admin/v1/config", tokens["admin"])[0] == 200
            print("Verified HTTPS models, admin config and separate token scopes")
        finally:
            run("down", "--volumes", "--remove-orphans")


if __name__ == "__main__":
    main()
