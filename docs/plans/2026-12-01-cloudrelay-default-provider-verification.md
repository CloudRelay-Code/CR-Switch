# CloudRelay 默认供应商验收记录

## 验收环境

2026 年 12 月 1 日，在 Linux x86_64（WSL2）使用临时用户配置、独立 PostgreSQL 和 Redis、合成账号和 Key 验证。测试桌面版通过 `test-hooks` 指向 `https://127.0.0.1:54444`。CloudRelay 测试站使用服务端提交 `78ebf8d28dc52a2c7608aab29c55e85e83838225` 的二进制，SHA-256 为 `a78eb12d59709b01df6d8bc7ca79786a6c6ba0b46ec0587ed5bfe7a3a75c2acf`。

桌面源代码为 `39f7136078f8698f4336926967a8242eb3c03b0e`，测试二进制 SHA-256 为 `eda0104d1b7984968b370340d46cc5f885cdcd29da95714b9a307b09309424c6`。构建命令见[实施计划](2026-12-01-cloudrelay-default-provider.md)。

## 自动化测试

- 桌面前端 4,776 项通过。通过 TypeScript、Knip、Prettier、推广链接扫描和上游同步夹具检查。
- 桌面 Rust 5,436 项通过，12 项跳过。通过 `cargo fmt --check`、严格 Clippy 和 Linux Tauri 调试版构建。用例包含 18 个客户端原生启用和 Key 保管，以及同时启用直连和路由后的同步、退出配置恢复。
- 服务端 171 项 Go 定向测试和子测试、5 项 PostgreSQL/Redis 集成测试、43 项网页及翻译测试通过。Wire 重新生成结果一致，四套 Compose 配置通过渲染验证。

## 两种登录与 Key 导入

- 密码登录和 Chromium 授权返回同一账号的 205 条完整 Key，共三页。逐条比对 ID、完整值、名称、分组、平台和基础倍率，涵盖 `0×`、停用和未分组。
- 浏览器走独立的 `keys:export` 授权、PKCE 和本机回调。验证同意、拒绝、刷新令牌轮换、重放授权码失效、网页个人资料撤销，以及桌面令牌与普通用户接口的权限隔离。
- 密码加 TOTP 使用一次性登录票据。Linux 桌面表单登录 TOTP 账号后导入一条 Key，再切到独立空账号时显示空目录。
- Linux 原生桌面窗口在首次显示时提醒登录，**稍后**关闭提示。重新加载窗口时保留确认，新进程在无会话时重新提醒。浏览器会话通过 Linux Secret Service 在桌面进程重启后恢复。

桌面目录的脱敏样例。完整 Key 由应用在用户复制或启用客户端时解析。

```json
{
  "id": "4",
  "name": "Fixture Key 4",
  "groupName": "CloudRelay Fixture Group",
  "platform": "openai",
  "groupRateMultiplier": "0",
  "maskedKey": "••••ey_4",
  "status": "active"
}
```

## 客户端配置与模型请求

隔离的 Rust 用例覆盖全部 18 个适配器。登录同步后，客户端原生配置保持原样。用正常切换入口启用后，对应客户端获得自己的端点、模型和 Key。WorkBuddy 和 CodeBuddy 用相同真实模型 ID 切换两条 Key，已有用户槽位或外部修改会触发冲突，提交失败会回滚原文件。Copilot CLI 写入 BYOK 供应商后仍由用户在 `/model` 选模型。

在 Linux 桌面版通过正常 IPC 入口，验证 Codex、WorkBuddy 和 CodeBuddy 手动切换两条 Key、原生文件中的实际凭证以及同步期间的原生配置。检查 IPC 回读、SQLite、存在时的 WAL 和 SQL 导出，均未发现完整 Key。

首次启用 Claude Code 路由时可选一个 OpenAI 分组的 CloudRelay Key。本机 Messages 请求经 CR-Switch 转换为 Responses 并转发到隔离 HTTPS 网关。

真实客户端使用独立配置，对受信 HTTPS 合成网关完成最小模型请求。

| 客户端           | 版本         | 验证协议                    |
| ---------------- | ------------ | --------------------------- |
| Claude Code      | `2.1.328`    | Messages SSE                |
| Codex CLI        | `0.159.2`    | Responses SSE               |
| Gemini CLI       | `0.57.0`     | Gemini SSE                  |
| OpenCode         | `1.19.6`     | Chat Completions SSE        |
| Grok Build       | `1.0.52`     | Responses SSE               |
| OpenClaw         | `2026.7.1-2` | Responses SSE               |
| DeepSeek Harness | `0.2.2-rc.5` | Responses SSE（无界面模式） |
| Pi               | `1.5.0`      | Responses SSE               |

WorkBuddy `5.4.3` 附带的 CodeBuddy 引擎 `2.132.0` 读取两种原生 `models.json`，选择 `custom-local:gpt-5.6-sol` 后分别完成 Chat Completions SSE。两个独立客户端界面仍待验收。

## 发布前的验证范围

剩余 10 个适配器的实际客户端模型请求、macOS 和 Windows 系统凭证读写与重启恢复、正式安装包验收待补。服务端须先部署桌面授权和迁移 `269`，再启用 `DESKTOP_OAUTH_PUBLIC_ORIGIN=https://vpsairobot.com` 与 `DESKTOP_OAUTH_ENABLED=true`。上线后通过公开设置核对能力，并用授权测试账号验收两种登录，再交付桌面安装包。
