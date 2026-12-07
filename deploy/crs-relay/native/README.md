# crs-relay 原生部署（KR 服务器，无 Docker）

这台 KR 服务器上 80/443 已经被 `cloudrelay-download-web.service`（`/usr/local/bin/caddy`）
占用，也没有装 Docker，所以 relay 不以容器运行，而是：

- `crs-relay` 作为 systemd 服务监听 `127.0.0.1:8080`，只对本机可见；
- 现有的 Caddy 在前面终止 TLS，用 `reverse_proxy 127.0.0.1:8080` 把公网请求转进来。

`compose.yaml` / `Dockerfile` 仍然是另一条可用的路径（在没有这套 Caddy 的机器上），
两条路线共用同一个 relay 二进制和同一套协议。

## 文件

| 文件 | 目标位置 | 说明 |
| --- | --- | --- |
| `crs-relay.service` | `/etc/systemd/system/crs-relay.service` | systemd 单元，`LoadCredential` 读 secret |
| `crs-relay.Caddyfile` | `/opt/cloudrelay-app-mirror/crs-relay.Caddyfile` | 两个站点块，由主 Caddyfile `import` |

## 前置

1. 一个 `crs-relay` 系统用户（无登录、无家目录）：

   ```sh
   useradd --system --no-create-home --shell /usr/sbin/nologin crs-relay
   ```

2. 至少 32 字节的随机 secret，用来派生账号子域：

   ```sh
   install -d -m 0755 /etc/crs-relay
   head -c 32 /dev/urandom | base64 > /etc/crs-relay/relay-secret
   chmod 600 /etc/crs-relay/relay-secret
   ```

   **这个 secret 一旦更换，所有账号的公网域名都会变**，旧二维码随即失效。

3. Caddy 必须带 `caddy-dns/cloudflare`（官方下载页勾选该模块构建），否则
   `tls { dns cloudflare ... }` 会报 `unknown module: dns.providers.cloudflare`。
   用 `caddy list-modules | grep dns.providers` 确认。

4. Cloudflare API Token（Zone → DNS → Edit，Zone Resources 只给 `cloudrelay.cn`），
   放到只有 root 能读的环境文件里：

   ```sh
   install -m 0600 /dev/null /etc/crs-relay/caddy.env
   printf 'CF_DNS_API_TOKEN=%s\n' '<token>' > /etc/crs-relay/caddy.env
   ```

## DNS

DNS 通配不覆盖裸域本身，所以要两条 A 记录，都指向这台服务器、都是 **DNS only（灰云）**：

| 名称 | 类型 | 内容 | 代理 |
| --- | --- | --- | --- |
| `remote` | A | `156.9.149.102` | 关闭 |
| `*`（在 `remote` 下） | A | `156.9.149.102` | 关闭 |

橙云会让 Let's Encrypt 的 HTTP-01 校验看到 Cloudflare 的地址而不是源站；DNS-01 虽然
不受影响，但真实流量也会绕一圈，直连更简单，也让 `X-Forwarded-For` 保持单跳。

## 安装

```sh
# 二进制
install -m 0755 crs-relay /usr/local/bin/crs-relay

install -m 0644 deploy/crs-relay/native/crs-relay.service /etc/systemd/system/crs-relay.service
systemctl daemon-reload
systemctl enable --now crs-relay
curl -fsS http://127.0.0.1:8080/healthz          # 期待 ok

# Caddy：把片段放到主 Caddyfile 旁边并 import
install -m 0644 deploy/crs-relay/native/crs-relay.Caddyfile /opt/cloudrelay-app-mirror/crs-relay.Caddyfile
# 在主 Caddyfile 里加一行：
#   import /opt/cloudrelay-app-mirror/crs-relay.Caddyfile
/usr/local/bin/caddy validate --config /opt/cloudrelay-app-mirror/Caddyfile --adapter caddyfile
systemctl reload cloudrelay-download-web.service
```

`crs-relay.service` 本身不读 `caddy.env`；Caddy 的单元需要新增一行
`EnvironmentFile=/etc/crs-relay/caddy.env`，否则 `{$CF_DNS_API_TOKEN}` 展开成空串，
DNS-01 会失败。改完单元记得 `systemctl daemon-reload` 再 `reload`。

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

## 排查

```sh
journalctl -u crs-relay -f                       # relay 自己的日志
journalctl -u cloudrelay-download-web -f         # Caddy：证书签发、转发错误
```

- `no valid A records found for remote.cloudrelay.cn`：裸域缺 A 记录，或仍指向别处。
  `dig +short A remote.cloudrelay.cn @brad.ns.cloudflare.com` 直接问权威 NS，绕开本机 DNS。
- `unknown module: dns.providers.cloudflare`：Caddy 没编进插件，重下带模块的构建。
- `read the relay secret: permission denied`：`LoadCredential` 行没生效，或 secret 文件
  不在 `/etc/crs-relay/relay-secret`。
