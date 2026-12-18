# Stock Caddy cannot solve a DNS-01 challenge. The wildcard certificate for
# *.remote.cloudrelay.cn needs one, so this image carries the Cloudflare plugin.
FROM caddy:2-builder AS build
RUN xcaddy build --with github.com/caddy-dns/cloudflare

FROM caddy:2-alpine
COPY --from=build /usr/bin/caddy /usr/bin/caddy
