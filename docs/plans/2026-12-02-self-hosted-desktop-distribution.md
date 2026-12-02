# Self-hosted Desktop Distribution Implementation Plan

> **For Claude:** REQUIRED SUB-SKILL: Use superpowers:executing-plans to implement this plan task-by-task.

**Goal:** 让 CR-Switch「应用」页使用 `kr` 自建服务安装和更新当前已托管的 Claude Desktop 与 Codex App。

**Architecture:** 复用现有 Caddy 站点和 systemd 计时器。从厂商源同步包，验证字节后发布版本固定的下载目录，再原子切换公开目录。客户端先从各自的 CloudRelay 域名固定一个快照，然后使用该快照的原厂签名材料、清单和安装包。

**Tech Stack:** Python 3、Caddy、systemd、Microsoft Store、Sparkle、APT、Rust、React、Vitest。

---

### Task 1: 固定客户端的下载快照

文件包括 `src-tauri/src/services/desktop_apps/{catalog.rs,catalog_tests.rs,download.rs,mod.rs,linux.rs,linux/apt.rs}`。

1. 在现有目录和下载测试中先断言两个 CloudRelay 入口、固定版本文件名、拒绝跨产品主机及旧节点，以及 Sparkle 完整包和可用差量来自同一快照。运行 `cargo test --manifest-path src-tauri/Cargo.toml --lib desktop_apps::`，确认旧入口下测试失败。
2. 先读取 `/api/releases.json` 的首个版本键。Claude 读取 `/files/<key>/release-manifest.json`，Codex Windows 读取同一快照的 `mirror-manifest.json`，Codex macOS 按架构读取 `appcast.xml` 或 `appcast-x64.xml` 和 `mirror-checksums.txt`。安装包都使用 `/files/<key>/<filename>`。
3. 将下载限制到对应产品的 HTTPS 主机和固定版本路径。下载中断后只向同一 URL 请求剩余字节，保留长度和 SHA-256 检查。用 `gpgv`、Anthropic 固定公钥及同一快照的 `InRelease` 与 `Packages-<arch>.gz` 验证新的 Claude DEB。
4. 更新确认框的各语言文案和现有安装手册。运行 `pnpm test:unit -- tests/components/AppsPage.desktopApps.test.tsx tests/hooks/useDesktopApps.test.tsx`、`pnpm typecheck` 和 Rust 桌面专项测试。确认 Claude Store、Codex Linux 以及应用原生更新器保持用户确认的渠道策略。

### Task 2: 直接向厂商同步并保留现有公共接口

文件包括 `deploy/desktop-distribution/publish.py`、`mirror_common.py`、`claude_official.py`、`codex_official.py`、Microsoft Store 解析器及 Anthropic APT 公钥。

1. Claude 从 Anthropic 固定的最新版本接口解析五种原始包，核对官方 CDN 的长度和摘要。用仓库内固定的公钥验证 `InRelease`，再核对两个索引和 DEB，与对应签名材料一起发布。
2. Codex 从 OpenAI 的两个官方 Sparkle feed 获取同一代的完整包及差量，保留 Ed25519 签名。从 Microsoft 官方目录与交付服务解析两个架构的离线 MSIX，按包族、架构、版本、长度和目录 SHA-256 校验。各平台按自己的官方可用版本推进。
3. 在与发布目录同一文件系统的 `.staging` 准备文件。验证成功后发布 `/files/<version>-<revision>/`，再切换 `.current`。官方探测或传输失败时仍可使用现有已验证快照。定时运行复用校验过的字节，继续应用磁盘保留空间和历史快照保留策略。
4. 本地先用 `python3 -m unittest discover -s deploy/desktop-distribution -p 'test_*.py'` 验证发布失败、未变化和原子切换，再用 `python3 -m py_compile deploy/desktop-distribution/*.py` 核对脚本语法。

### Task 3: 在 `kr` 启用并验收

1. 保存现有脚本和两个 `.current` 链接的目标，再将新脚本装入 `/opt/cloudrelay-app-mirror`。复用现有 `cloudrelay-app-mirror@{claude,codex}.timer`、Caddy、证书、数据目录和 Manager 下载接口。
2. 运行 `ssh kr 'systemctl start cloudrelay-app-mirror@claude.service cloudrelay-app-mirror@codex.service'`，检查两个结果、日志中的版本和下一次定时触发。
3. 匿名请求两个域名的 `/api/releases.json`、固定版本清单、校验和及各架构包。每个包发 `Range: bytes=0-31`，确认 `206`、声明总长度和相同主机。核对新目录的完整 SHA-256 及对应原厂签名材料。
4. 从客户端运行 `cargo test --manifest-path src-tauri/Cargo.toml --lib live_cloudrelay_catalogs -- --ignored --nocapture` 与 `cargo test --manifest-path src-tauri/Cargo.toml --lib live_download_claude_deb_without_installing -- --ignored --nocapture`。结果应覆盖现有支持矩阵，且不用安装第三方应用就能核对下载文件。

### 运维复现

在带 .NET 10 SDK 的 Linux 环境编译 Microsoft Store 解析器。将产物及随附许可证安装到 `kr` 的 `/opt/cloudrelay-app-mirror/store-link/`。系统的 `libcrypto.so.3` 提供 Sparkle 验签，`gpgv` 验证 Anthropic 签名。

```bash
build_dir=$(mktemp -d /tmp/cr-store-link.XXXXXXXX)
dotnet publish deploy/desktop-distribution/store-link/StoreLink.csproj \
  --configuration Release --runtime linux-x64 --self-contained true \
  -p:PublishSingleFile=true --output "$build_dir"
sha256sum "$build_dir/StoreLink"
```

发布脚本由 `cloudrelay-mirror` 用户执行。将 `mirror_common.py`、`claude_official.py`、`codex_official.py` 和 `vendor/claude.gpg` 安装到 `/opt/cloudrelay-app-mirror/` 相应位置，再原子替换同目录的 `publish.py`。将部署前的脚本和 `.current` 目标保存在该目录的 `.before-official.*` 下。首次同步后检查日志和公网目录。

```bash
ssh kr 'systemctl list-timers --all "cloudrelay-app-mirror@*.timer" --no-pager'
ssh kr 'journalctl -u cloudrelay-app-mirror@claude.service -u cloudrelay-app-mirror@codex.service -n 45 --no-pager'
curl --fail --silent --show-error https://claude-download.cloudrelay.cn/api/releases.json
curl --fail --silent --show-error https://codex-download.cloudrelay.cn/api/releases.json
```

每个产品保留三个公开版本。切换旧快照后再保留至少 48 小时，供已固定版本的下载续传。官方探测失败时，公开链接继续指向最后发布的快照。需要人工回滚时，先查看备份里的 `.current` 目标，确认对应快照和文件仍在，再在该产品的站点根目录内原子切换 `.current`。指针切换无需重新加载 Caddy。

厂商安装、更新和静态下载的协议参考。 [Anthropic Windows 部署](https://support.claude.com/en/articles/12622703-deploy-claude-desktop-for-windows) · [Anthropic Linux](https://code.claude.com/docs/en/desktop-linux) · [OpenAI Windows 部署](https://learn.chatgpt.com/docs/enterprise/windows-deployment#install-from-an-offline-package) · [Sparkle 发布](https://sparkle-project.org/documentation/publishing/) · [Caddy 静态文件](https://caddyserver.com/docs/caddyfile/directives/file_server)
