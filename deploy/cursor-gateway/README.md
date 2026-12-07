# Deploy a personal Cursor gateway

CRS publishes the provider cards and key slots you select. Cursor sends requests using a separate chat token. The gateway exposes the OpenAI-compatible model list and Chat Completions at `/v1`. It can translate chat to OpenAI Responses, Anthropic Messages or Gemini, and route across the published slots.

## Start the gateway with HTTPS

Point a hostname you control at the host running Docker Compose. Allow inbound TCP ports 80 and 443 so Caddy can obtain and renew a certificate. Run the following commands from this directory. Replace the example hostname with yours and keep the variable set for subsequent Compose commands.

```sh
export CRS_GATEWAY_DOMAIN=gateway.example.com
docker compose build gateway
docker compose run --rm --no-deps gateway init --data-dir /data
docker compose up -d
```

Initialization creates `chat.token`, `admin.token`, and `master.key` in the private gateway volume. Running it again keeps the existing values. Only Caddy exposes host ports. The gateway listens on the internal Compose network.

## Connect CRS and Cursor

On the Docker host, copy the two client tokens into a private directory.

```sh
umask 077
mkdir -m 700 cursor-tokens
docker compose cp gateway:/data/admin.token cursor-tokens/admin.token
docker compose cp gateway:/data/chat.token cursor-tokens/chat.token
chmod 600 cursor-tokens/*.token
```

1. In the CRS Cursor page, connect a personal gateway using `https://gateway.example.com`, the admin token. Add the chat token if you want CRS to copy it for Cursor. CRS stores the supplied tokens in the desktop credential store.
2. Select a provider, the upstream model, its public model name and the key slots to use. Review the target URL, revision, routes and any removals. Confirm the replacement to publish. A revision conflict requires a new preview.
3. In Cursor Settings → Models → API Keys, enable the OpenAI base URL override and enter `https://gateway.example.com/v1`. Enter the chat token in the OpenAI key field and enable it. Add the published model ID, enable it, select it in a new chat and send a test message.
4. In CRS Usage, select Cursor and the gateway. Inspect the matching request, provider attempts, finish status and any reported tokens. Use the native save dialog to export filtered metadata as JSONL.

For a manual connectivity check, use the chat token to call `GET /v1/models`. An empty model list indicates that the gateway is reachable and has no enabled published models. HTTP 401 indicates a missing, incorrect or wrong-scope token. CRS takes management credentials only at the configured HTTPS address.

## Storage, upgrades and recovery

The `gateway-data` volume contains private token files, the encryption key and the SQLite database. The database contains encrypted route revisions and request metadata. Prompts, responses and tool arguments are excluded from the diagnostic schema. Unknown token usage and unknown prices are displayed as unavailable.

Before a backup, stop the gateway and copy its whole data directory, including any SQLite journal files, to storage accessible only to you. Keep a separately protected copy of the matching master key. Restore the database and its matching master key with their original file permissions. Losing `master.key` prevents decrypting the old revisions. Start with a fresh volume and republish from CRS if recovery of the original key is impossible.

Run `docker compose stop` to stop services. For an upgrade, build the new gateway image from the same repository checkout, then run `docker compose up -d` with the existing volumes. To rotate a client token, stop the gateway, prepare a new private 32-byte random hex token (for example with `openssl rand -hex 32` in a private directory), replace only the matching token file, restore owner UID/GID 65532 and mode 0600, then start the gateway. Update CRS and the relevant Cursor setting. Keep the master key alongside the matching database when backing up.

For a native deployment, run `crs-cursor init --data-dir <private-directory>` once and `crs-cursor serve --data-dir <private-directory>` under the same user. The default listen address is `127.0.0.1:8080`. Configure your HTTPS reverse proxy to reach that address and to flush streamed responses.
