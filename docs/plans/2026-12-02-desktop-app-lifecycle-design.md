# Claude Desktop 和 ChatGPT Desktop 安装、更新与下载分流

2026-12-02。CR-Switch 基线为 `ed110f1307d7057799cfd787ff2e2c772b1203bb`。

## 用户在「应用」页完成操作

Claude Desktop 使用现有应用行，保留供应商接入状态和侧栏开关。ChatGPT Desktop（Codex App）显示在 Codex CLI 下方，使用自己的版本、进度和按钮。桌面应用通过操作系统的安装记录或已签名的应用包识别。配置目录、CLI 版本和活动账号各有原来的用途。

进入「应用」页时查询本机版本和远端可安装版本，已有新鲜结果时复用。手动「检查更新」刷新两款桌面应用。用户逐项点击安装或更新。下载和校验完成后，如果应用仍在运行，提示用户保存工作并退出。点击「继续」时再检查。系统需要权限时呈现自己的授权界面。只有重新读到所选身份、渠道和目标版本，才显示成功。

## 首版平台

| 系统                       | Claude Desktop                                                                                                                         | ChatGPT Desktop（Codex App）                                                                                                                                      |
| -------------------------- | -------------------------------------------------------------------------------------------------------------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| macOS Intel、Apple Silicon | 官方 universal DMG。读取并验证 `com.anthropic.claudefordesktop` 的签名、发行版本和安装位置                                             | 新旧名称 `ChatGPT.app`、`Codex.app` 共用 `com.openai.codex`。按架构、最低系统版本和数字 build 匹配 Sparkle 差量，失败后独立验证同一目标的完整 ZIP                 |
| Windows x64、ARM64         | 新装使用官网 MSIX。官网包族 `Claude_pzs8sxrjxfjjc`，商店包族 `AnthropicPBC.Claude_fnn82j28hfe8t`。更新已安装的那一份，并存时让用户选择 | 稳定版系统包族 `OpenAI.Codex_2p2nqsd0c76g0`，Store 产品 ID `9PLM9XGG6VKS`。交付对应架构的官方 Store 签名离线 MSIX。安装权限、许可证与依赖按厂商支持的部署方式处理 |
| Ubuntu、Debian x64、ARM64  | Ubuntu 22.04+、Debian 12+ 的官方 `claude-desktop` DEB                                                                                  | Ubuntu 24.04/26.04、Debian 13 的官方 `chatgpt` DEB。UI 标注 Linux 预览版                                                                                          |

Windows 上「沿原渠道升级」保留已安装包的包族、发行者、架构和用户数据，安装文件改由国内可达的镜像交付。两个 Claude 包族不互换。OpenAI 的公开离线部署文档面向组织设备，全设备预配需要管理员权限。已有当前用户注册与仅预配状态分别探测。公开的商店 ID 和 SKU 能确认产品身份，实际离线包和分发许可需另行核实。[Claude 官网部署](https://support.claude.com/en/articles/12622703-deploy-claude-desktop-for-windows) · [Claude 商店登记](https://apps.microsoft.com/detail/9P6K58THS811) · [OpenAI Windows 部署](https://learn.chatgpt.com/docs/enterprise/windows-deployment#install-from-an-offline-package) · [WinGet 离线下载](https://learn.microsoft.com/en-us/windows/package-manager/winget/download)

## 海外 R2、中国大陆 S3

自营或共建时，CR-Switch 访问运营方控制的同一 HTTPS 下载域名。Cloudflare Worker 依据 `request.cf.country` 选路。大陆 `CN` 返回国内 S3 兼容存储的短时签名地址，其他已知地区使用 R2。未知地区优先使用已在大陆验证可达的 R2，尚未验证时尝试国内 S3。接入获准的现成服务时沿用该服务的分流设施，并用相同的国内外实测验证下载体验。镜像运营方可为 CloudRelay、明确授权接入的合作方或上游维护者。生产域名、R2 桶、国内 S3 节点和授权情况尚待选定。

同步器从厂商或获准的离线渠道取得发布物，按产品、平台、架构和渠道建档。下载文件、原厂签名和许可证按各自授权范围处理。对每个对象保存长度和 SHA-256，用摘要作为不可变存储键。两端校验一致、该版本所需资产齐全后，才推进该平台的当前发布指针。同步中断时用户仍能下载上一份完整发布。签名 URL 仅用于当次请求。

客户端下载固定到同一次发布。大陆端的落地地址过期时获取新签名地址。若落地存储故障，可尝试经大陆验证可达的自有 R2 路径，继续验证同一摘要。两处均不可达时保留现有安装，显示故障和重试。厂商原站承担上游取包。终端验收要求从大陆真实网络完成每个目标安装包的下载，包括 Windows 商店身份、Linux DEB 和 macOS 差量及全量回退。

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

上游公益镜像面向个人用户，并对其他客户端内置或反代其托管服务设有独立条款，其中明确限制含 API 中转配置功能的软件。镜像脚本与相关 Worker 的 MIT 许可允许复用代码。Claude 和 ChatGPT 桌面二进制由各自权利人管理。开发和本地验收可以使用测试包与临时存储。生产公开发布按实际获准的文件和服务接入方式验收。维护者对公益节点的授权和厂商对二进制的分发许可分别核实。[Claude 镜像条款](https://github.com/Wangnov/claude-app-mirror/blob/49c06a1088a2194c49335b3f8df791f387e34a96/TERMS.md#L22-L45) · [Codex 镜像条款](https://github.com/Wangnov/codex-app-mirror/blob/8d5aa6a55a881ae8549a958b07f9586bc8aa2765/TERMS.md) · [Worker 代码许可](https://github.com/Wangnov/agents-mirror-kit/blob/824b5f5bf687945ba5871d3394a97990ead3e5d4/LICENSE)

## 故障与验收

- 下载中断后按摘要恢复，签名、长度、架构或发行者不符时丢弃候选包。macOS 差量和完整包使用各自的验证信息，替换前保存原应用，同卷替换并在失败时恢复。
- 已装版本较高、来源未知、有管理策略、权限被拒或仅留下配置时，分别显示本机事实和可执行操作。运行中、已预配、等待授权和已安装是不同状态。
- 对同一产品和安装位置防止重复写入。离开页面或窗口重新挂载后可恢复进度。安装工作只改操作系统的应用文件和软件包登记。
- 在 Windows、macOS 与两款应用支持的 Linux 版本用可重置系统验证新装、同身份升级、目标运行中、授权取消、失败恢复。大陆和海外分别从公布域名做完整下载校验，记录渠道、地区、最终节点、字节数与摘要。

当前已核对参考仓库、厂商文档、发布元数据和两套 APT 签名链。基线的「应用」页、升级、Tauri 命令注册和 fork 更新策略共 57 个用例通过。真实国内节点和原厂离线包的操作系统安装验收属于实施阶段。[Anthropic Linux](https://code.claude.com/docs/en/desktop-linux) · [OpenAI Linux](https://learn.chatgpt.com/docs/linux/linux-app) · [Codex 差量引擎](https://github.com/Wangnov/Codex-App-Manager/blob/8134797936f76f59226c7f6144866353bd393769/crates/codex-mac-engine/src/lib.rs#L15-L42)
