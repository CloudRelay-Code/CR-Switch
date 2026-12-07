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
#
# validate 必须带着 token 跑，否则 TLS 指令里的 {$CF_DNS_API_TOKEN} 展开为空，
# 会报 "missing API token" 并拒绝整个配置——包括那几个无关的下载站。
set -a; . /etc/crs-relay/caddy.env; set +a
/usr/local/bin/caddy validate --config /opt/cloudrelay-app-mirror/Caddyfile --adapter caddyfile
systemctl reload cloudrelay-download-web.service
```

`crs-relay.service` 本身不读 `caddy.env`；Caddy 的单元需要新增一行
`EnvironmentFile=/etc/crs-relay/caddy.env`，否则 `{$CF_DNS_API_TOKEN}` 展开成空串，
DNS-01 会失败。用 drop-in 加，不动原单元，回滚只需删文件：

```sh
install -d -m 0755 /etc/systemd/system/cloudrelay-download-web.service.d
cat > /etc/systemd/system/cloudrelay-download-web.service.d/crs-relay.conf <<'EOF'
[Service]
EnvironmentFile=/etc/crs-relay/caddy.env
EOF
systemctl daemon-reload
```

**换过 Caddy 二进制之后必须 `restart`，不能只 `reload`。** `systemctl reload` 让正在
运行的进程重新读配置，而那个进程仍握着已经被替换掉的旧 inode：新加的模块在
`caddy list-modules` 里看得见（那是磁盘上的新文件），但 reload 时会报
`unknown module: dns.providers.cloudflare`，因为做校验的是旧进程。`restart` 之后才会
真正加载新二进制。

```sh
systemctl restart cloudrelay-download-web.service
journalctl -u cloudrelay-download-web -f | grep -i 'certificate obtained'
```

## 验收

```sh
curl -fsS https://remote.cloudrelay.cn/healthz                                  # 期待 ok
# 裸域必须放行 /tunnel：桌面就是拨这里。不带协议头访问，relay 回 400。
curl -sS -o /dev/null -w '%{http_code}\n' https://remote.cloudrelay.cn/tunnel   # 期待 400
# 账号子域的形状是 16 位小写 hex（HMAC-SHA256 的前 8 字节）。用合法形状验证两条路径：
LEGAL=0123456789abcdef
# 合法形状 + /tunnel：Caddy 层直接 404，浏览器永远打不开隧道。
curl -sS -o /dev/null -w '%{http_code}\n' "https://$LEGAL.remote.cloudrelay.cn/tunnel"   # 期待 404
# 合法形状 + 根路径：进了 relay 的 registry，没有这台电脑的隧道，502。
curl -sS -o /dev/null -w '%{http_code}\n' "https://$LEGAL.remote.cloudrelay.cn/"         # 期待 502

# 长度或字符不对的标签连 relay 都不进，直接 404。
curl -sS -o /dev/null -w '%{http_code}\n' https://probe.remote.cloudrelay.cn/            # 期待 404
```

`502` 和 `404` 的区别就是「这台电脑不在线」和「这个地址根本不存在」，两者不能混。

然后在一台已登录 CloudRelay 的桌面上打开「通过CloudRelay公网访问」，用手机蜂窝网络扫二维码。
relay 日志里应出现 `tunnel for <label>.remote.cloudrelay.cn is up`。

## 排查

```sh
journalctl -u crs-relay -f                       # relay 自己的日志
journalctl -u cloudrelay-download-web -f         # Caddy：证书签发、转发错误
```

- `no valid A records found for remote.cloudrelay.cn`：裸域缺 A 记录，或仍指向别处。
  `dig +short A remote.cloudrelay.cn @brad.ns.cloudflare.com` 直接问权威 NS，绕开本机 DNS。
  注意本机若挂着 fake-IP 代理（`/etc/resolv.conf` 指向 `10.255.255.254` 之类），`dig`
  会返回 `198.18.0.0/15` 里的假地址，看着像「记录被橙云代理了」，其实问不到真东西。
- `missing API token`：`caddy validate` 或 reload 时环境里没有 `CF_DNS_API_TOKEN`。
  先 `set -a; . /etc/crs-relay/caddy.env; set +a`，并确认 drop-in 生效。
- `unknown module: dns.providers.cloudflare`：两种可能，先分清。`caddy list-modules`
  有插件却仍在 reload 时报错，说明**跑着的进程是旧二进制**——`reload` 不会换二进制，
  要 `restart`。`list-modules` 也没有，才是构建里根本没编进去。
- `read the relay secret: permission denied`：`LoadCredential` 行没生效，或 secret 文件
  不在 `/etc/crs-relay/relay-secret`。注意重启计数里的历史失败会一直留在日志里，
  用 `journalctl --since` 而不是 `-n 20` 判断当前状态。
