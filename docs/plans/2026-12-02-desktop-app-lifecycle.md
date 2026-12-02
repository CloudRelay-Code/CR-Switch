# Claude Desktop、ChatGPT Desktop 安装与更新 Implementation Plan

> 执行时使用 `superpowers:executing-plans`，先用针对性用例重现行为，再实现并运行相邻回归。

**目标**　从 CR-Switch 的「应用」页通过 Wangnov 已授权的节点安装和逐项更新桌面应用，用户确认目标版本，安装后核验本机登记。

**实现**　客户端读取作者的版本目录，经其 Cloudflare Worker 获取原厂安装文件。Worker 按其配置选用全球 R2 或中国大陆 IHEP S3。Rust 后端负责下载、身份验证和系统安装，React 页面订阅操作进度。后续自建分发可复用后端的包身份和安装接口。[设计与平台矩阵](./2026-12-02-desktop-app-lifecycle-design.md)

**技术**　Tauri 2、Rust、React、TypeScript、Vitest、Sparkle、MSIX、Debian APT/dpkg。在 `cr/desktop-app-lifecycle` 工作区，以 `ed110f13` 为起点。

## 1. 从现成节点固定版本和工件

1. 在 `src-tauri/src/services/desktop_apps/catalog_tests.rs` 用各平台真实清单结构建立样例。区分 macOS 的发行版本与 build、Windows 的 MSIX 版本与应用内部版本、Claude 清单顶层与对应架构的版本。
2. 在同目录 `mod.rs` 和 `catalog.rs` 定义产品、宿主、安装记录和发行工件。Claude 使用 `/latest/manifest` 及各平台短链，ChatGPT macOS 使用对应架构的 appcast 和 `/latest/checksums`，ChatGPT Windows 从 Microsoft 目录字段读取稳定包族的哈希。
3. 用可信入口、工件长度及 SHA-256 固定一次操作所选的内容。每个 macOS 差量和完整包各自携带厂商签名。拒绝跨产品 URL 和未知目录结构。自动查询复用 30 分钟内的结果，手动查询合并相邻请求。
4. 运行 `cargo test --locked --manifest-path src-tauri/Cargo.toml --lib desktop_apps::catalog`。再显式运行 `live_partner_catalogs -- --ignored --nocapture` 测试真实服务。版本、安装包名和长度可记录，预签名 URL 仅用于当前请求。

## 2. 下载、授权操作和实装复查

1. 在 `download.rs` 跟随作者公布的 HTTPS 节点，保留设备代理。请求携带 CR-Switch 的真实版本和项目主页。大文件流式落到私有临时目录，断线后从已写字节续传，仅在内容范围正确且整包摘要匹配时交给系统。海外备选节点使用本次已固定的工件元数据。回归测试覆盖错误重定向、断线、Range 被忽略以及摘要不符。
2. 在 `operations.rs` 使用每产品的操作锁和有序进度。检查用户确认的 `expectedVersion`，重新识别选定安装实例及包族。应用运行中让用户保存并自行退出，点击继续后复查。安装过程中换版、移动或重开应用须重新判断。
3. 在 `commands/desktop_apps.rs` 暴露 `get_desktop_app_status`、`start_desktop_app_action`、`continue_desktop_app_action`，在 `lib.rs` 注册。页面只传产品、操作、探测出的实例 ID 和所确认的版本。原厂身份和具体安装路径由后端确定。复查所选包达到目标版本后才发送完成事件。
4. 运行 `cargo test --locked --manifest-path src-tauri/Cargo.toml --lib desktop_apps::` 和前端 `tests/lib/registeredCommands.test.ts`，覆盖重复提交、迟到的操作进度、确认后远端换版、已有其他包族及终态。

## 3. 安装 macOS 应用包

1. 在 `macos.rs` 从系统与用户 Applications 目录识别签名 bundle、已装位置、架构、发行版本与 build。Claude 使用 `com.anthropic.claudefordesktop`。ChatGPT 的现代和历史应用名共用 `com.openai.codex`。
2. 在 `macos/archive.rs` 校验原厂 DMG 或 Sparkle 签名。ChatGPT 已装 build 与差量匹配时先尝试差量。差量不可用时独立核验同一发布项的完整 ZIP，校验解包路径、链接、厂商与架构。
3. 在 `macos/transaction.rs` 按原安装路径做同卷提交和失败恢复，替换前再次检测运行中进程。普通用户首装可使用自己的 Applications 目录。升级受保护的系统安装位置时由 macOS 授权与受限的提交程序处理。系统替换被中断时，本机事务提供显式的恢复操作，复验并重新探测该路径的实际版本。
4. 在 macOS 包构建中准备已校验的 BinaryDelta 和必要的授权程序，核验打包后的资源、架构和签名。将发布物与其许可证放在一起。验证两种 CPU 架构、旧名称、差量失效后的完整包、用户取消以及原位回滚。[Codex App Manager](https://github.com/Wangnov/Codex-App-Manager)

## 4. 安装 Windows 系统包

1. 在 `windows.rs` 与 `windows/detect.ps1` 按当前用户的真实包族探测。区分 Claude 官网、Claude Store、OpenAI 稳定版和仅设备预配的状态。默认新装 Claude 官网版。并存时由用户选定一处。
2. 在 `windows/verify.ps1` 用 Windows Authenticode 和已签名 AppxManifest 核对发行者、原包族、架构和四段包版本。原生安装器再次检查同一份下载字节。包声明服务时显示系统 UAC。Windows 帐户必须能为当前用户注册这个包。
3. 通过 `windows/{running,deploy,elevate}.ps1` 确认用户已退出应用，调用系统包安装 API，再核对 `Get-AppxPackage`。作者的 Claude Windows 文件属于官网包族。已装 Claude Store 版显示本机版本和「自行维护更新」，用户通过 Microsoft Store 更新。
4. 在 Windows 的系统 PowerShell 对真实发行包做签名与只读身份核验，在可恢复的 Windows 设备单独验收首次部署、UAC 取消及原位更新。

## 5. 安装 Ubuntu、Debian 的 DEB

1. 在 `linux.rs` 用发行版 ID、版本和 dpkg 原生架构判定支持范围。用完整 dpkg 状态和包拥有的可执行文件查询安装、版本及运行情况。配置残留和安装未完成分别报告。
2. 在 `linux/apt.rs` 绑定原厂签名的 InRelease、公钥、Packages 及工件摘要。镜像未提供原厂索引时可使用已核验发行物的精确摘要，或本机缓存和厂商签名元数据。大型应用 DEB 始终走选定的区域镜像。
3. 在 `linux/install.sh` 通过系统授权复制、复验私有的本地安装文件。APT 可从用户配置的发行版源预取缺少的系统依赖，最后的安装通过本地 APT 获取方法处理已经准备好的文件。用新建的 Ubuntu 根文件系统安装真实 DEB，再读 `dpkg-query` 和包所属可执行文件。Claude 原厂 postinst 会注册其更新源。
4. 作者目前仅在 GitHub prerelease 提供 ChatGPT Linux Preview。本机 dpkg 已登记 `chatgpt` 时，显示版本并交由用户通过原安装渠道更新。尚未安装的 Ubuntu 24.04/26.04 和 Debian 13 显示区域镜像暂无 DEB。[上游 Linux Preview 发布规则](https://github.com/Wangnov/codex-app-mirror/blob/8d5aa6a55a881ae8549a958b07f9586bc8aa2765/README.md#L92-L99)

## 6. 接入应用页并验证交互

1. 在 `src/lib/api/desktopApps.ts` 包装三个 IPC，在 `src/components/apps/useDesktopApps.ts` 恢复操作并丢弃迟到的状态。登录、启动和提供商切换各自使用原有入口。进入应用页和点击「检查更新」时都刷新本机版本。只有 CR-Switch 可安装或更新的渠道才查远端版本。
2. 在 `AppsPage.tsx`、`AppRow.tsx`、`DesktopAppRow.tsx` 保留 Claude 原行的配置与开关，在 Codex CLI 下增加独立的桌面子行。确认弹窗显示目标版本、实例与安装来源。「全部升级」保持 CLI 批处理行为。
3. 更新八种界面语言及中英日手册。测试实际按钮、重挂载恢复、旧请求覆盖、远端无法访问、退出后继续，以及批量 CLI 更新。覆盖 Claude 商店版与官网版并存，以及 ChatGPT Linux 已安装与未安装时的显示。
4. 在仓库根执行下列检查。真实系统/架构的安装验收由可恢复的宿主分别执行。

```sh
cargo fmt --manifest-path src-tauri/Cargo.toml -- --check
cargo test --locked --manifest-path src-tauri/Cargo.toml --lib desktop_apps::
cargo test --locked --manifest-path src-tauri/Cargo.toml --lib desktop_apps::catalog::tests::live_ -- --ignored --nocapture
pnpm typecheck
pnpm exec vitest run tests/components/AppsPage.desktopApps.test.tsx tests/components/AppsPage.test.tsx tests/components/AppsPage.upgrades.test.tsx tests/hooks/useDesktopApps.test.tsx tests/lib/registeredCommands.test.ts tests/config/localeParity.test.ts tests/config/readmeParity.test.ts tests/config/crSwitchPolicy.test.ts
pnpm build:renderer
```

## 后续自建分发

用户采购云资源后，再指定自有域名、R2 和国内 S3，建立同步器和区域 Worker。先核对两个存储端相同版本的长度和摘要，再切换发布目录。届时按实际发布清单对接需要在 CR-Switch 内安装和更新的渠道。[Claude 镜像](https://github.com/Wangnov/claude-app-mirror) · [ChatGPT 镜像](https://github.com/Wangnov/codex-app-mirror)
