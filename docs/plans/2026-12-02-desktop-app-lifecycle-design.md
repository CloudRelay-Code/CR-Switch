# Claude Desktop 和 ChatGPT Desktop 安装、更新与下载分流

2026-12-02。用户确认已获上游作者的接入授权，首版使用作者现成节点。CloudRelay 自建分发安排在后续阶段。开发以 `ed110f13` 为起点，本地集成保留 CR-Switch 4.0.47 及已合入的供应商编辑功能。

## 用户在「应用」页完成操作

Claude Desktop 使用现有应用行，保留供应商接入状态和侧栏开关。ChatGPT Desktop（Codex App）显示在 Codex CLI 下方，使用自己的版本、进度和按钮。桌面应用通过操作系统的安装记录或已签名的应用包识别。配置目录、CLI 版本和活动账号各有原来的用途。

进入「应用」页时查询本机版本和远端可安装版本，已有新鲜结果时复用。手动「检查更新」刷新两款桌面应用。用户逐项点击安装或更新。下载和校验完成后，如果应用仍在运行，提示用户保存工作并退出。点击「继续」时再检查。系统需要权限时呈现自己的授权界面。只有重新读到所选身份、渠道和目标版本，才显示成功。macOS 系统目录的替换被中断后，应用页可从本机事务恢复原位安装，恢复过程可离线进行。

## 首版平台

| 系统                       | Claude Desktop                                                                                                                         | ChatGPT Desktop（Codex App）                                                                                                                                      |
| -------------------------- | -------------------------------------------------------------------------------------------------------------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| macOS 13+ Intel、Apple Silicon | 官方 universal DMG。读取并验证 `com.anthropic.claudefordesktop` 的签名、发行版本和安装位置                                             | 新旧名称 `ChatGPT.app`、`Codex.app` 共用 `com.openai.codex`。按架构、最低系统版本和数字 build 匹配 Sparkle 差量，失败后独立验证同一目标的完整 ZIP                 |
| Windows x64、ARM64         | 新装使用官网 MSIX。官网包族 `Claude_pzs8sxrjxfjjc`，商店包族 `AnthropicPBC.Claude_fnn82j28hfe8t`。官网版可原位更新。商店版可探测，镜像缺少同包族文件。两版并存时可选择实例 | 稳定版系统包族 `OpenAI.Codex_2p2nqsd0c76g0`，Store 产品 ID `9PLM9XGG6VKS`。交付对应架构的官方 Store 签名离线 MSIX。安装权限、许可证与依赖按厂商支持的部署方式处理 |
| Ubuntu、Debian x64、ARM64  | Ubuntu 22.04+、Debian 12+ 的官方 `claude-desktop` DEB                                                                                  | Ubuntu 24.04/26.04、Debian 13 可探测 `chatgpt`。目前区域节点缺少 Linux 预览版 DEB，页面显示原因                                                                                          |

Windows 上「沿原渠道升级」保留已安装包的包族、发行者、架构和用户数据，安装文件改由国内可达的镜像交付。两个 Claude 包族不互换。OpenAI 的公开离线部署文档面向组织设备，全设备预配需要管理员权限。已有当前用户注册与仅预配状态分别探测。作者现有的 OpenAI 离线 MSIX 可使用系统签名和包族核验。[Claude 官网部署](https://support.claude.com/en/articles/12622703-deploy-claude-desktop-for-windows) · [Claude 商店登记](https://apps.microsoft.com/detail/9P6K58THS811) · [OpenAI Windows 部署](https://learn.chatgpt.com/docs/enterprise/windows-deployment#install-from-an-offline-package) · [WinGet 离线下载](https://learn.microsoft.com/en-us/windows/package-manager/winget/download)

## 海外 R2、中国大陆 S3

首版访问作者运营的 `claudeapp.agentsmirror.com` 和 `codexapp.agentsmirror.com`。Worker 按自身配置将安装包和元数据导向全球 R2 或国内 IHEP S3。客户端跟随受信任的 HTTPS 重定向，用固定的长度、摘要和原厂身份验证下载文件。传输中断时按同一份已选版本恢复，从项目公布的 R2 节点补读；路由服务拒绝或要求退避时停止。真实国内线路的可达性按节点、时间和文件分别验证。

本次实测 Codex 清单、appcast 和校验和经 Worker 302 到 IHEP，Claude 清单经 302 到 R2。作者明确记录 ChatGPT Linux Preview 仅发布在 GitHub，未上载到这些存储。Claude Windows 的镜像为官网家族，作者没有为 Claude Store 家族公布安装包。界面保留本机信息，并解释该渠道缺少区域镜像。后续自建分发时才建设同步器与自有 Worker。[Linux 预览发布规则](https://github.com/Wangnov/codex-app-mirror/blob/8d5aa6a55a881ae8549a958b07f9586bc8aa2765/README.md#L92-L99) · [Claude 发布包清单](https://github.com/Wangnov/claude-app-mirror/releases/latest)

未来自营时，先在两个节点写入相同的不可变文件并核验长度、SHA-256 和原厂信任材料，再激活该渠道的发布指针。当前客户端可继续使用同一套软件身份与版本复核逻辑。

```mermaid
flowchart LR
  upstream[厂商或获准离线分发渠道] --> sync[取包、校验、同步]
  sync --> r2[全球 R2]
  sync --> s3[国内 S3]
  sync --> catalog[发布已齐备的版本清单]
  app[CR-Switch 应用页] --> worker[统一下载域名和 Worker]
  worker --> catalog
  worker -->|中国大陆| s3
  worker -->|其他地区| r2
```

用户已确认 Wangnov 授权 CR-Switch 使用这些公益节点。客户端使用真实项目名和版本请求，界面确认框及项目文档注明镜像维护者。后续 CloudRelay 自建时，再按所需渠道确认二进制分发范围。[Claude 镜像条款](https://github.com/Wangnov/claude-app-mirror/blob/49c06a1088a2194c49335b3f8df791f387e34a96/TERMS.md#L22-L45) · [Codex 镜像条款](https://github.com/Wangnov/codex-app-mirror/blob/8d5aa6a55a881ae8549a958b07f9586bc8aa2765/TERMS.md) · [Worker 代码许可](https://github.com/Wangnov/agents-mirror-kit/blob/824b5f5bf687945ba5871d3394a97990ead3e5d4/LICENSE)

## 故障与验收

- 下载中断后按摘要恢复，签名、长度、架构或发行者不符时丢弃候选包。macOS 差量和完整包使用各自的验证信息，替换前保存原应用，同卷替换并在失败时恢复。
- 已装版本较高、来源未知、有管理策略、权限被拒或仅留下配置时，分别显示本机事实和可执行操作。运行中、已预配、等待授权和已安装是不同状态。
- 对同一产品和安装位置防止重复写入。离开页面或窗口重新挂载后可恢复进度。安装工作只改操作系统的应用文件和软件包登记。
- 在 Windows、macOS 与两款应用支持的 Linux 版本用可重置系统验证新装、同身份升级、目标运行中、授权取消、失败恢复。大陆和海外分别从公布域名做完整下载校验，记录渠道、地区、最终节点、字节数与摘要。

当前已核对参考仓库、厂商文档、发布元数据和两套 APT 签名链。基线的「应用」页、升级、Tauri 命令注册和 fork 更新策略共 57 个用例通过。真实国内节点和原厂离线包的操作系统安装验收属于实施阶段。[Anthropic Linux](https://code.claude.com/docs/en/desktop-linux) · [OpenAI Linux](https://learn.chatgpt.com/docs/linux/linux-app) · [Codex 差量引擎](https://github.com/Wangnov/Codex-App-Manager/blob/8134797936f76f59226c7f6144866353bd393769/crates/codex-mac-engine/src/lib.rs#L15-L42)

## 2026-12-02 验证记录

| 目标 | 实际验证 |
| --- | --- |
| Claude Desktop | 海外 R2 提供 macOS 通用 DMG、两种架构的 Windows MSIX 和 Linux DEB，五个完整文件均与清单的长度及 SHA-256 一致。DMG 为 402,202,476 字节。镜像内的 plist 和两种架构的 CodeDirectory 记录了 6.28899.6、最低 macOS 13.0 及 Anthropic Team `Q6L2SF6YDW`。[Anthropic 系统要求](https://support.claude.com/en/articles/10065433-install-claude-desktop) |
| ChatGPT Desktop（Codex App） | 国内 IHEP S3 提供两种架构的 Windows MSIX，以及 macOS Intel 和 Apple Silicon 的完整 ZIP 与对应差量。四个 macOS 文件均通过 OpenAI Sparkle Ed25519 验签。发布版本为 26.1123.91003，build 32706。 |
| Windows | 系统 PowerShell 对四个原始 MSIX 返回有效签名。已安装的 Claude 官网包为 6.28899.6.0，OpenAI.Codex 包为 26.1120.6357.0。真实宿主只读核验了当前用户注册、原生架构和应用运行状态。 |
| Linux | 在一次性 Ubuntu 22.04.5 amd64 系统中，实际安装脚本使用镜像 DEB 完成 Claude 首装。`dpkg-query` 返回 `claude-desktop amd64 6.28899.6 installed`。本次同时核对了可执行文件、原厂 postinst 写入的 APT 源，以及同名全局缓存不能取代已校验文件。 |

本次没有在实际 macOS 桌面执行原位替换、重启恢复或管理员授权，也没有在真实 Windows 桌面执行部署或 UAC。Linux ARM64 已验证原始安装包，图形授权及安装仍待实机验收。上述节点记录来自实测的 HTTP 重定向，路由由作者的 Worker 决定。
