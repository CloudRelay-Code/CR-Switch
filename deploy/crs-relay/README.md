# crs-relay 部署（KR 服务器）

CloudRelay 公网访问的服务端：桌面端拨一条出站 WSS 到 `remote.cloudrelay.cn/tunnel`，
relay 按账号派生 `<label>.remote.cloudrelay.cn`，把公网 HTTPS 请求沿这条隧道送回桌面。
整个过程不在用户机器上开任何入站端口。

## 两条部署路线

| 路线 | 适用 | 入口 |
| --- | --- | --- |
| 原生二进制 + 现有 Caddy | 这台 KR 服务器（80/443 已被现有 Caddy 占用，无 Docker） | [`native/README.md`](native/README.md) |
| Docker Compose | 一台专用、能独占 80/443 的机器 | 本文件下半部分 |

两条路线用同一个 relay 二进制、同一套隧道协议、同一份 secret 语义，只是 TLS 终止的
进程不同。

## 组成

| 服务 | 作用 | 端口 |
| --- | --- | --- |
| `relay` | Go 隧道网关：`/tunnel` 收桌面隧道，其余路径按 Host 转发 | 仅容器内 8080 |
| `caddy` | 终止 TLS；`*.remote.cloudrelay.cn` 通配证书走 DNS-01 | 80 / 443 |

通配证书必须用 DNS-01：账号子域在桌面连上来之前并不存在，HTTP-01 无法为它应答。
`deploy/crs-relay/Dockerfile` 因此用 `xcaddy` 把 `caddy-dns/cloudflare` 编进 Caddy。

## 前置

1. `remote.cloudrelay.cn` 的 A/AAAA 指向这台 KR 服务器。
2. `*.remote.cloudrelay.cn`（`remote` 下的 `*`）的 A/AAAA 同样指向这台 KR 服务器，代理关闭（灰云）。
   DNS 通配不覆盖裸域本身，两条记录缺一不可——账号子域就靠这条解析。
3. `cloudrelay.cn` 的 NS 已经在 Cloudflare。
4. 一个能改 `cloudrelay.cn` DNS 的 Cloudflare API Token（Zone:DNS:Edit，范围只给这一个域）。
5. 一个 32 字节以上的随机 secret，用来派生账号子域：

   ```sh
   head -c 32 /dev/urandom | base64 > /etc/crs-relay/relay-secret
   chmod 600 /etc/crs-relay/relay-secret
   ```

   **这个 secret 一旦更换，所有账号的公网域名都会变**，旧二维码随即失效。

## 启动

```sh
export CRS_RELAY_DOMAIN=remote.cloudrelay.cn
export CRS_ACME_EMAIL=ops@example.com       # 证书联系人
export CF_DNS_API_TOKEN=...                  # 只在服务器上设置，不要提交
export CRS_RELAY_SECRET_FILE=/etc/crs-relay/relay-secret

docker compose -f deploy/crs-relay/compose.yaml up -d --build
docker compose -f deploy/crs-relay/compose.yaml logs -f caddy   # 等证书签发
```

## 验收

```sh
curl -fsS https://remote.cloudrelay.cn/healthz                                  # 期待 ok
# 裸域必须放行 /tunnel：桌面就是拨这里。不带协议头访问，relay 回 400。
curl -sS -o /dev/null -w '%{http_code}\n' https://remote.cloudrelay.cn/tunnel   # 期待 400
# 账号子域上的 /tunnel 在 Caddy 层直接 404，浏览器永远打不开隧道。
curl -sS -o /dev/null -w '%{http_code}\n' https://probe.remote.cloudrelay.cn/tunnel  # 期待 404
```

然后在一台已登录 CloudRelay 的桌面上打开「通过CloudRelay公网访问」，用手机蜂窝网络扫二维码。
relay 日志里应出现 `tunnel for <label>.remote.cloudrelay.cn is up`。

## 注意

- `relay` 不做任何落盘；重启只影响在线隧道，桌面会按指数退避自动重连。
- 不要给 `relay` 发布端口：它只该从 `caddy` 的网络里被访问。
- 账号子域上的 `/tunnel` 在 Caddy 层已直接 404，浏览器侧永远打不开隧道；裸域上的 `/tunnel` 只给桌面用，且要求 `X-CRS-Relay-Protocol: 1`。
- 账号 API 不可达时 relay 返回 502，不会把上游错误原文透给客户端。
