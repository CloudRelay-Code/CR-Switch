# Cursor BYOK 移植验收记录

本次交付位于 `cr/cursor-byok-port`。CRS 基线为 `8723ecb5`，原助手固定在 `84d292ebe4e9d0d2fc364c8445cd6d71f34cb84a`。逐文件对照记录包含 84 条来源及测试，根目录的第三方声明随桌面工具和容器镜像分发。[源码与测试对照](2026-12-07-cursor-byok-provenance.tsv) · [第三方声明](../../THIRD_PARTY_NOTICES.md)

## 本机功能验收

| 入口 | 检查方式 | 观察结果 |
| --- | --- | --- |
| Linux CRS 桌面 | 从 DEB 解包，在独立 WebKit 配置和临时数据库启动。点击 Cursor 侧栏，新建手填卡，从模型工具保存上下文，从文件选择器导入无密钥档案 | 实际界面显示模型、档案和网关三个入口。SQLite 有一张未激活的 Cursor 卡、上限为 123456 的模型配置和一份 balanced 草稿。凭据值计数为 0，完整性检查返回 ok。1000 × 650 窗口内离线帮助正文高 467 px，可以滚至文末展开联系方式 |
| 桌面发布至真实网关 | 在临时回环 TLS、隔离数据库与合成凭据库中，运行实际 Rust connect、prepare、publish 和真实 Go 服务 | prepare 期间 0 次 PUT、0 次上游调用。确认发布 1 张卡和 2 个所选槽，生成版本 1。一次 Chat 主槽 503、备槽 200，管理端记录 1 次逻辑请求、2 次尝试，输入 13、输出 5。同一操作重发后仍为版本 1，上游调用数仍为 2 |
| 上游供应商 | 向用户指定的 `https://vpsairobot.com` 发送 OpenAI Responses 流式测试，模型为 `gpt-6.1-terra` | HTTP 200，唯一标记吻合，收到 `response.completed`。首轮供应商回报输入 25、输出 12 个 token |
| 本机真实网关 | 在临时私有数据目录初始化并启动 `crs-cursor serve`，手动发布一条 Responses 路由，从客户端发送 `/v1/chat/completions` | HTTP 200，唯一标记吻合，收到 `[DONE]`。聊天响应 ID 和管理记录 ID 一致，脱敏摘要为 `b436578239`。一次请求、一次尝试，耗时 2365 ms，输入 24、输出 10、缓存读取 0 个 token |
| 本机 HTTPS | 构建最终 Docker 镜像，在临时 Compose 项目通过仓库中的 Caddyfile 和本机信任的测试 CA 发起请求 | 聊天令牌访问模型目录得 200，管理令牌访问管理配置得 200。错误令牌和两种越权访问均得 401。镜像内声明与仓库原文件 SHA-256 一致 |
| 已登录 Cursor 桌面 | WSLg、x86_64、Cursor 3.28.7。在官方 Models 页设置测试地址和 Key，启用模型，在 Agents Window 新聊天选择 GPT-6.1 Terra Medium 发送唯一标记 | 内置聊天返回了原样标记，第二轮标记摘要为 `eaf1ea26a8`。从北京时间 02:33:52 到 02:35:45，这把 Key 当日请求数和该模型请求数的增量均为 0。供应商归属未通过 |
| 供应商计数对照 | 同一把 Key 在北京时间 02:40:12 至 02:40:15 进行一笔直接 Responses 调用并读取供应商侧 `/v1/usage` | 同一模型请求数与 Key 当日请求数均增加 1，输出增加 11 个 token。测试结束后已清除 Cursor 官方设置中的测试 Key、关闭 Base URL override 及临时 UI 调试监听 |

真实 Cursor 的 IDE 入口还进行了补测。临时项目中的输入框保留了测试文字，没有观察到送达后的模型回复。这次记录能确认 Agents Window 的界面聊天，尚缺 Cursor 经所选供应商消费这把 Key 的证据。公网个人网关转发、CloudRelay 托管卡实机直连、其他桌面平台的真实聊天留待对应环境验收。

## 交付范围

- Cursor 专属卡片支持手填、CloudRelay 同步、批量探测、停用与恢复。CloudRelay 的发布、复制与探测核对当前账号、Key 状态、有效期及绑定版本。导入旧档案先预览、逐项绑定，再保存草稿。
- 个人网关接受已选供应商及 Key 槽的人工发布。预览会列出将被删除的路由，配置替换使用版本与幂等操作 ID。聊天支持 Chat Completions、Responses、Anthropic Messages 和 Gemini 上游。流已对用户输出内容后发生故障会记录中断。
- 诊断按逻辑请求和上游尝试分别计数，提供分页、筛选、JSONL 导出、可得的费用估算和支持供应商的额度窗口。未知与真实零用量在接口和显示中分别保留。
- Tab 补全、Explorer／视觉委派、Multitask 和历史请求迁移尚未交付。各项所需的公开接入条件和实机证据见实施计划。[首版范围与后续验收条件](2026-12-07-cursor-byok-port.md)

## 自动回归与分发

| 检查 | 本机结果 |
| --- | --- |
| `pnpm test:unit`、`pnpm typecheck`、`pnpm build:renderer` | 379 个测试文件、5013 项通过。类型检查和生产渲染构建成功 |
| `cargo nextest run --locked --features test-hooks --lib --test integration` | 5643 项通过，15 项跳过。另在最终源码执行 `cursor_gateway` 过滤器，8 项通过 |
| `go test -race -count=1 ./...`、`go vet ./...` | 网关模块 15 个有用例的包通过竞态测试，vet 通过 |
| 辅助程序交叉构建 | Linux、Windows、macOS 的 amd64 和 arm64 共六个目标实际编译成功，逐个核对 ELF、PE 或 Mach-O 文件头。Windows 安装流程和 macOS 签名、universal 安装留给对应平台 runner |
| Docker 交付 | Linux amd64 镜像配置摘要 `50f9e277af0bda734798cd2427b4a6bb390a03dcbfe4510367606e866bc37cd0`。本机交付的压缩镜像可通过 `docker load -i crs-cursor-gateway-linux-amd64.tar.gz` 加载。接着按部署文档初始化私有数据并启动 Compose |
| 署名和凭据 | 制品内核对根声明 SHA-256 `1cde3cfe1d2e17e215bcedb30aab61074664b33573c32db1790c6dec4841de18`。本次授权的测试 Key 未出现在改动源码中 |

## 本地 Linux x86_64 制品

桌面版本沿用本仓库的 4.0.49。DEB 经过真实 GUI 操作和数据核验。另在临时 RPM 数据库安装并校验 RPM 文件，在临时目录解开 AppImage。三种包内都实际执行了离线 `version`、档案 `preview` 和模型 `probe`，并核对内置声明和测试凭据。安装包及镜像归档在工作树的 `src-tauri/target/cursor-acceptance/`。

| 文件 | SHA-256 |
| --- | --- |
| `cr-switch_4.0.49_amd64.deb` | `bc4093415760ded7a5286630be6958ee18b40689be5aef54e3eb142dec8f6207` |
| `cr-switch-4.0.49-1.x86_64.rpm` | `30ff31b981361d2391e655d3a3291a6fa42f65911e57cc0e200f9bf6baca0f9b` |
| `cr-switch_4.0.49_amd64.AppImage` | `381069c5ae975de6469d4490d488f4dcc81c076f8931d40a5504d6d0d352ca39` |
| `crs-cursor-gateway-linux-amd64.tar.gz` | `f6fbe24cb3498f13592c65c6a7b6430a9292f6012692e30ba3d4a725c6bb8a58` |
