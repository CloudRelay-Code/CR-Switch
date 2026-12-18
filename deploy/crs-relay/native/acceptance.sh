#!/bin/sh
# CloudRelay 公网访问验收。任何一步不符合预期都会打印 FAIL。
set -u
HOST=remote.cloudrelay.cn
LEGAL=0123456789abcdef
fail=0

check() { # name want got
  if [ "$2" = "$3" ]; then printf '  ok    %-44s %s\n' "$1" "$3"
  else printf '  FAIL  %-44s want %s got %s\n' "$1" "$2" "$3"; fail=$((fail+1)); fi
}

code() { curl -sS -o /dev/null -w '%{http_code}' --max-time 15 "$@" 2>/dev/null; }
body() { curl -sS --max-time 15 "$@" 2>/dev/null; }

echo "== relay 裸域 =="
check "healthz 内容" "ok" "$(body https://$HOST/healthz | tr -d '\n')"
check "/tunnel 无协议头" "400" "$(code https://$HOST/tunnel)"
check "非 GET /tunnel" "405" "$(code -X POST https://$HOST/tunnel)"

echo "== 鉴权矩阵 =="
WS='-H Connection:Upgrade -H Upgrade:websocket -H Sec-WebSocket-Version:13 -H Sec-WebSocket-Key:dGhlIHNhbXBsZSBub25jZQ=='
check "有协议头无 token" "401" "$(code --http1.1 $WS -H 'X-CRS-Relay-Protocol: 1' https://$HOST/tunnel)"
check "有协议头 + 伪 token" "401" "$(code --http1.1 $WS -H 'X-CRS-Relay-Protocol: 1' -H 'Authorization: Bearer not-a-real-token' https://$HOST/tunnel)"

echo "== 账号子域 =="
check "合法标签 /tunnel" "404" "$(code https://$LEGAL.$HOST/tunnel)"
check "合法标签 无隧道" "502" "$(code https://$LEGAL.$HOST/)"
check "非法标签" "404" "$(code https://probe.$HOST/)"

echo "== 邻居站点未受影响 =="
check "codex-download" "200" "$(code https://codex-download.cloudrelay.cn/)"
check "claude-download" "200" "$(code https://claude-download.cloudrelay.cn/)"

echo "== 证书 =="
# 通配证书在 SAN 里写的是 DNS:*.parent，它覆盖任意一级子域。
for n in $HOST $LEGAL.$HOST; do
  san=$(echo | openssl s_client -servername "$n" -connect "$n:443" 2>/dev/null | openssl x509 -noout -ext subjectAltName 2>/dev/null | tr -d ' \n')
  parent=$(echo "$n" | sed 's/^[^.]*\.//')
  hit=no
  case "$san" in *"DNS:$n"*) hit=yes;; esac
  case "$san" in *"DNS:*.$parent"*) hit=yes;; esac
  if [ "$hit" = yes ]; then printf '  ok    %-44s\n' "证书覆盖 $n"
  else printf '  FAIL  %-44s %s\n' "证书覆盖 $n" "$san"; fail=$((fail+1)); fi
done

echo
if [ $fail -eq 0 ]; then echo "全部通过"; else echo "$fail 项失败"; exit 1; fi
