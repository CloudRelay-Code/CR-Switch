# 在 Codex 桌面内管理 CR-Switch

**目标**

通过 CRS 启动或接管本机 Codex 后，在其原生导航栏打开同窗供应商编辑、增强设置、微信连接与远程控制。

**实现方式**

CRS 托管桌面连接、微信 iLink 与 Codex 远控。内嵌页与 CRS 管理器使用同一套服务和数据。来自已识别的本机 Codex 窗口的操作、来自管理器的高级设置以及来自已配对手机的会话操作各自沿用对应的授权范围。

**技术栈**

Tauri 2、Rust 1.95、Tokio、React、TypeScript、Vite、Vitest、Node 测试运行器、Codex app-server。

---

## 已确认的行为

1. 展开侧栏的顺序为 Plugins → CR-Switch。显示现有 CRS 图标、文字和后端状态点，行高、缩进、悬停和键盘焦点沿用相邻原生项。收起时显示图标和状态点，悬停提供名称。当前没有 Plugins 时放到同组末尾，Plugins 出现后自动归位。
2. 绿点衡量当前 Codex 窗口与 CRS 管理后端之间的往返。模型代理、微信和远控各有自己的状态。直连模型且微信关闭时，CRS 管理连接仍可为绿色。
3. 窗内供应商操作覆盖 CRS 已有 Codex 供应商编辑，包括高级字段。复用 CRS 配置、切换、CloudRelay 受管字段、外部修改冲突和托盘通知。
4. CRS 的认证、历史和磁盘会话设置与上游增强共同进入管理页。同一字段在两处同步。对浏览器身份、审批资格、模型与官方额度等受原厂授权控制的项目，显示原生状态及原因。可独立移植的增强保留各自的起效条件、默认值、平台和重启提示。
5. 微信扫码、启停、联系人设置、设备配对、撤销和日常远控在当前窗口完成。微信登录凭据、服务地址和 CLI 路径由 CRS 管理器的高级设置维护。微信与远控沿用上游的开关、身份与设备权限。
6. 退役 CRS 随包 CR-Code、多 Agent 手机会话和手机切换供应商。升级静置旧网关目录，新微信登录及设备配对从各自的授权流程开始。产品内的作者微信联系方式是独立入口。
7. Windows、macOS、Linux 都属于交付范围。Linux 已安装桌面的更新归属沿用现有设置。组合发行采用 AGPL-3.0-only，保留原有 MIT 代码归属以及适用的第三方声明。

## 固定版本和宿主绑定

上游为 `27610479bc2c485e7881c48789ff1d37788b0241`，CRS 基线为 `8723ecb5300d3879721e9ebf2dce9717068c81de`。复制源文件和测试时用 @port-features 从固定版本读取。上游修复 `08708d5d`、`2c1f2182`、`66c37b99` 对应同窗导航与宽窄栏，`4e652e1f` 对应微信重新授权后恢复，`6ccbb723` 对应后台与桌面会话写锁，`21c6e75b`、`6762e8ff` 对应设备权限和独立微信专注。

| 固定源 | CRS 目标及绑定 |
| --- | --- |
| `crates/codex-plus-core/src/connect/`、`src/remote_control/`、`assets/remote-control/index.html` | 独立 Rust 2024 crate `src-tauri/crates/crs-codex-connect/`。绑定 CRS 设备目录、有效 Codex 配置目录和桌面实例。 |
| `apps/codex-plus-manager/src-tauri/src/{weixin_connect_bridge,remote_control_commands}.rs`、`commands.rs` 内扫码和启停逻辑 | crate 内的管理入口、内嵌页面动作与 CRS 的启停钩子。 |
| `assets/inject/renderer-inject/{10-style,40-backend-settings,45-remote-control-page,45-weixin-connect-page,50-navigation,85-weixin-desktop-sync}.js` | `src-tauri/src/codex_desktop/renderer/` 中保留本次页面、布局、心跳及桌面同步所用的函数。 |
| `crates/codex-plus-core/src/{app_paths,auto_takeover,cdp}.rs`、管理器 `auto_takeover.rs` | 桌面启动/接管由 `src-tauri/src/codex_desktop/` 及现有 `services/desktop_apps/` 管理，采用 CRS 验证的本用户安装身份。 |
| `crates/codex-plus-core/assets/enhancement-settings.json`、`settings_catalog.rs`、内置行为对应的渲染分片 | 保留目录、默认值和行为的依赖关系，连接 CRS 设置、会话数据与原生能力。 |
| `assets/inject/renderer-inject/43-provider-page.js`、`apps/codex-plus-manager/src/provider-page.test.ts` | 保留列表、详情、保存、切换和编辑冲突交互，使用 CRS 的 Codex provider 服务及现有编辑语义。 |

功能源码以源文件或可独立定位的函数整体复制。每一份迁入范围在 `THIRD_PARTY_NOTICES.md` 中登记。保留 iLink 头和扫码状态值、Codex 协议方法、已写入用户会话的工具名、微信命令及远控角色值。用户界面及 CRS 的本地状态使用 CR-Switch 名称。

## 任务 1: 建立移植基线和许可证

**相关文件**

`LICENSE`、`THIRD_PARTY_NOTICES.md`、`package.json`、`src-tauri/Cargo.toml`、现有 README 的许可证段。

1. 从固定提交读取上游许可证，登记版权所有者、版本和实际复制范围。保存既有 MIT 归属与原始许可全文。同步组合发行元数据和用户可见的源码地址。
2. 在工作树基线运行已有测试。命令为 `pnpm exec vitest run tests/components/AppsPage.desktopApps.test.tsx tests/components/CodexAuthSettings.test.tsx tests/components/MobileControlSection.test.tsx`，基线为 39 项通过。
3. 运行 `git diff --check` 并核对发布说明与许可证。许可证变更独立提交，便于审查分发范围。

## 任务 2: 移植微信、远控与设备权限

**相关文件**

`src-tauri/crates/crs-codex-connect/{Cargo.toml,src/lib.rs,src/connect,src/remote_control,assets/remote-control/index.html,tests}`、`src-tauri/src/codex_desktop/mod.rs`、`src-tauri/src/lib.rs`。

1. 先复制上游微信会话、媒体、远控分权、真实本地 TLS 测试及扫码管理用例。复用测试临时目录和假的 iLink、stdio、IPC，对原始行为建立断言。
2. 从相同提交复制生产目录、设备存储、内嵌手机网页和扫码／服务启停函数。绑定 `config::device_dir()`、`codex_config::get_codex_config_dir()` 和所选桌面 CLI。独立恢复微信与远控，保存用户的恢复开关，并在 CRS 的两条退出路径释放线程及监听连接。
3. 原样保留允许联系人、绑定本人、专注授权、临时配对、三档角色、请求来源和附件工作区检查。长连接降级后立即停止需要完全控制的操作。真实账号凭据只进管理器接口，本地私有文件原子保存。
4. 写一个隔离生命周期案例。两个扫码请求交错完成，只让当前账号进入轮询，切换账号立即撤销旧附件许可。用模拟远控测试本机主令牌在 LAN 返回 401，只读设备写操作返回 403。
5. 运行 `cargo test --manifest-path src-tauri/crates/crs-codex-connect/Cargo.toml`。检查并发启停、重新配对、重复审批、后台线程写锁、关闭后的 listener 和有效 CODEX_HOME。保存测试结果并提交。

## 任务 3: 接上本机桌面和原生导航

**相关文件**

`src-tauri/src/codex_desktop/{mod,launch}.rs`、`src-tauri/src/codex_desktop/renderer/navigation.js`、`src/components/apps/DesktopAppRow.tsx`、`src/lib/api/codexDesktop.ts`、`tests/components/AppsPage.desktopApps.test.tsx`、`tests/components/CodexDesktopNavigation.test.ts`。

1. 为一个英／中文 Plugins、折叠图标栏、暂缺 Plugins、替换原生节点和重复挂载各写 DOM 用例。每个用例都断言当前文档仅有一个入口，例如

   ```ts
   const plugins = within(nav).getByRole("button", { name: /^(Plugins|插件)$/i });
   const entry = within(nav).getByRole("button", { name: "CR-Switch" });
   expect(plugins.nextElementSibling?.contains(entry)).toBe(true);
   ```

2. 按所选安装 ID 启动本机 Codex。显式接管时优先复用这个安装的已管理实例，需要重启时向用户显示状态，活跃工作延后。处理首次启动、后台启动结果迟到、应用正常退出和 CRS 重连。只绑定自己核实的实例和主窗口。
3. 从固定源码保留导航克隆、原生返回、选中状态和更新代次。只安装 CR-Switch 顶层入口，采用 Plugins 实际所在的父组。监听布局变化并在重建后重排。使用 CRS 品牌标记。
4. 本地管理请求按功能和参数派发。心跳在首帧后立即执行，随后每 5 秒检查。三次失败显示失联，成功往返恢复绿色。返回 Codex 原生页面时移除管理页和其轮询。
5. 运行 `pnpm exec vitest run tests/components/CodexDesktopNavigation.test.ts tests/components/AppsPage.desktopApps.test.tsx`，再在安装身份和模拟进程 fixture 上验证三个平台入口。提交启动和导航切片。

## 任务 4: 同窗管理 CRS 的 Codex 供应商

**相关文件**

`src-tauri/src/codex_desktop/providers.rs`、`src-tauri/src/commands/provider.rs`、`src/components/providers/EditProviderDialog.tsx`、`src/components/providers/forms/CodexFormFields.tsx`、`src-tauri/src/codex_desktop/renderer/`、`src-tauri/tests/integration/provider_commands.rs`、`tests/components/EditProviderDialog.nativeSession.test.tsx`。

1. 先验证在窗内创建一张测试卡、修改已有卡的高级字段、切换供应商，以及原生文件在编辑期间被外部修改时的冲突处理。测试使用临时 HOME，分别覆盖直连、路由与聚合。
2. 复用 `get_provider_editor_view`、`ProviderService::add_from_editor`、`ProviderService::update_from_editor` 和现有切换及通知逻辑。列表只返回必要摘要。将已有 Key 的遮罩、空值与替换操作分开；受管 Key/地址沿用 CRS 的限制。
3. 将高级模型、协议、请求头及 Codex TOML 编辑接入同窗。保存未改字段、CloudRelay 用户覆盖、切换失败回滚与托盘事件均走同一条 CRS 服务链。
4. 运行 `pnpm exec vitest run tests/hooks/useProviderActions.test.tsx tests/hooks/useSwitchProviderResult.test.tsx tests/components/EditProviderDialog.nativeSession.test.tsx` 和 `cargo test --manifest-path src-tauri/Cargo.toml --features test-hooks --test integration provider_commands::switch_provider_updates_codex_live_and_state -- --exact`。复核存储后的高级设置与当前 provider ID，再提交。

## 任务 5: 增强目录、实际行为与跨窗口同步

**相关文件**

`src-tauri/src/codex_desktop/enhancements/`、`src-tauri/src/settings.rs`、`src/types.ts`、`src/components/settings/CodexAuthSettings.tsx`、`src-tauri/src/codex_desktop/renderer/`、`tests/components/CodexAuthSettings.test.tsx`。

1. 从上游目录读出 35 个 setting key，校验各平台可见项、总开关、子选项和重启标签。27 项绑定内置行为，11 个独立内置 ID 另列。生命周期能力如语音、桌宠、特定模型和活动线程，在对应宿主能力就绪时生效。
2. 从上游逐项复制实际实现与回归。归属同步、会话恢复、额度、输入与模型参数对接 CRS 当前有效模式及有效配置目录。同一迁移动作只由一处写入已有会话。原生权限项显示原生返回的可用状态和具体原因，许可与审批继续由其原生服务决定。
3. CRS 的磁盘会话压缩、上游按服务用量判断的上下文压缩、第三方过程折叠分别建模。后台保存按字段合并，避免两个窗口同时编辑时把较新的值覆回。设置变化通知当前窗口，需重启的项显示起效时间。
4. 测试旧 CRS 配置缺少新字段、两个窗口同时修改两项、外部保存后刷新、签出账号、原生能力未知、直连和路由差异。运行 `pnpm exec vitest run tests/components/CodexAuthSettings.test.tsx` 及各移入行为的 Node/Rust 测试。按行为类别独立提交。

## 任务 6: 微信和远控的两处入口

**相关文件**

`src/components/settings/sections/MobileControlSection.tsx`、`src/lib/api/mobileControl.ts`、`src-tauri/src/codex_desktop/renderer/`、`tests/components/MobileControlSection.test.tsx`、现有各语言资源。

1. 移植上游的管理器与内嵌页面交互、二维码过期、已扫码待确认、授权成功后自动启动、正在停止、重新登录和设备角色变更。两个入口共享同一组操作，返回值依入口授权脱敏。
2. 从 Codex 打开微信高级设置时聚焦 CRS 管理器并定位到相应设置。正常扫码与配对留在当前窗口。保留远控关闭时微信直连，以及单独授权的微信专注。
3. 用相同模拟服务在两个入口验证启停、过期、权限降级、错误恢复、重复点击和关闭页面后取消轮询。运行 `pnpm exec vitest run tests/components/MobileControlSection.test.tsx` 和两个内嵌页面的迁入用例。提交页面与本地化。

## 任务 7: 退役旧网关并验收三端

**相关文件**

`src-tauri/src/mobile_control/`、`vendor/cr-code/`、`scripts/packages/{prepare_gateway,pin_gateway}.py`、`scripts/packages/{windows.ps1,linux.sh,macos.sh,verify.py}`、`src-tauri/build.rs`、`src-tauri/tauri{,.windows,.macos}.conf.json`、`src-tauri/wix/{gateway.wxs,gateway.nsh}`、`.github/workflows/cr-switch-packages.yml`。

1. 替换设置入口、Tauri 命令和退出钩子后，移除旧 sidecar 的生产源码、固定归档、构建钩子和安装清单。升级程序不清理设备上的历史 SQLite 或独立 CR-Code 实例。在移动端提示重新登录、重新配对。
2. 在全新装包和从旧版升级的临时目录分别检查产物。Windows MSI/NSIS/便携、macOS 通用包、Linux DEB/RPM/AppImage 都检查资源、许可证及启动。验证实际分发脚本中没有旧 sidecar 探测。
3. 执行 `pnpm typecheck`、`pnpm run build:renderer`、功能前端测试、`cargo check --locked --manifest-path src-tauri/Cargo.toml`、新 crate 测试、`git diff --check`。按 @port-features 对比固定版本与最终目录，并核对第三方声明。
4. 三种桌面各验收一遍从 CRS 启动、已有 Codex 接管、Plugins 相邻、状态断开/恢复、同窗高级编辑及保存、扫码、设备降级/撤销、退出后无残留。记录实际操作系统、桌面版本及是否使用模拟设备。源码测试、构建和已进行的实机验收分别报告。

## 本地合并版本的验收

以下安装包与测试对应本地 `main` 的 `ab238d75`，其父提交为 `8723ecb5`。提交给私有仓库的 PR 从远端 `main` 的 `6adba731` 单独移植同一项功能。该分支沿用远端已有的 CRS 图标，其源码清单含 2,341 个文件。

- 在打包版 DEB 的 WebKitGTK 管理窗口，通过同窗编辑器实际使用的 IPC 逐一读取 142 个预设，核对名称、分类、端点、模型和协议。139 个非托管预设全部完成保存与回读。签出状态下，官方卡可保留 Codex 原生登录，Copilot 和 xAI 会提示先登录。另验证了带凭据候选端点的遮盖、复制、跨窗口新增与精确删除。已有的 CloudRelay 编辑回归 40 项通过。
- 整仓前端 373 个测试文件、4,975 项通过。Rust 主应用和集成测试通过 5,735 项，其中包含同窗供应商分类与切换。nextest 跳过了 16 项有额外环境条件的用例。另用 Codex CLI 0.173.0 和官方桌面随附的 0.174.0-alpha.17，在隔离目录验证了旁支跨重启持久化。需要指定真实历史记录的只读回归未执行。
- 微信及远控 Rust 测试通过 258 项，包含模拟 iLink 扫码、并发授权、真实本地 HTTPS 配对、设备角色、镜像降级和撤销。会话同步与增强脚本的 Node 测试通过 41 项。
- Linux 官方桌面 26.1201.41126 在隔离配置下完成了真实主窗口与 CRS 后端的往返。登录页没有导航栏。按官方渲染包中的两种左栏结构，在 Electron 和 DOM 测试中验证了 Plugins 后方的位置、隐藏后再出现的插件行、收起提示，以及图标栏与展开侧栏同时存在时管理页的边界。未使用真实账号或实体手机。
- Linux x86_64 的 DEB、RPM、AppImage 调试包均实际启动。WebKitGTK 实测确认 CRS「设置」中的微信和远控可经主管理窗口 IPC 操作。三个包的手机页均提供对应源码，2,342 个文件与工作树逐一相符。两次在无 Git 的目录重建源码归档，字节均一致，归档也能独立构建前端。与 Windows 构建一致的归档 SHA-256 为 `99c389266a05ba973747bc01a7091aa5a5cd4746a00938b039ac62a3c177a6df`。
- Windows 官方 Store 包 26.1201.5006.0 的发布签名、可执行文件、AUMID 和随包 CLI 均通过原生检查。CRS 4.0.49 x64 的 MSI、NSIS、便携 ZIP 均已生成。分别解包后在原生 Windows 运行主程序，微信加加 MCP 各返回 13 个工具。检查了安装类型、两份许可证、对应源码和旧便携目录覆盖后的数据校验。三个包均未签名，验收使用隔离目录，没有在用户系统执行安装。
- macOS 的 ARM64 与 Intel 两个目标均完成微信及远控 crate 的静态编译。整应用编译在当前 WSL 工具链缺少 Apple SDK 的 `CoreServices/CoreServices.h` 时停止。通用安装包和 Mac 实机验收尚待验证。
- `cargo clippy --all-targets -- -D warnings` 仍在原有的三个位置报错。分别是 `services/codex_session_compression/archive.rs` 的 Unix 错误分支、`services/usage_stats.rs` 和 `session_manager/search.rs` 的取模判断。已逐一核对这三个文件与移植前的提交相同。放行这两类既有告警后，全目标检查通过。
