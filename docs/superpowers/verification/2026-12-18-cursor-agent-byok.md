# Cursor 桌面 Agent 代理验收记录

2026-12-18，CR-Switch PR 基线 `d3633fb4179c35a469e655efef5e94a4f269e6c1`，移植源 `5c12b1e6a3ce1280e0482959b3bfae1ae927f27c`。[规格](../specs/2026-12-18-cursor-agent-byok-design.md) · [实施计划](../plans/2026-12-18-cursor-agent-byok.md) · [源文件和目标文件](cursor-agent-sources.tsv) · [使用指南](../../guides/cursor-agent-byok-zh.md)

**结论**　代理核心、桌面控制、合成客户端及一次真实供应商链路已有验证。macOS 与 Windows 的真实 Cursor 接入仍待验证。尚不能确认某个 IDE 版本的原生菜单、实际计费归属或正常启动恢复。没有关闭现有实例、替换已安装的应用、修改用户登录或写入系统信任。

初次移植在本地开发分支完成，以下实机状态、测试包及真实服务记录均来自该阶段。移入 PR 分支后另行复测自动化套件和辅助程序，详见[构建及回归](#构建及回归)。

## 客户端逐端结论

| 平台 | 版本及构建 | 实际 IDE 请求和菜单 | 选卡、工具、用量及停止恢复 |
| --- | --- | --- | --- |
| macOS arm64 | 安装元数据为 Grok Build 内的 Cursor 3.35.4。已构建本地 arm64 测试包 | 现有 Cursor 正在运行。按不强退的约束，未把测试目录或参数交给旧实例 | 使用独立合成进程验证了系统套接字归属、临时 TLS、模型目录、选卡、用量和停止清理。真实 IDE 未执行 |
| macOS x86_64 | Go 辅助程序及通用双架构辅助程序构建核验通过 | 未在 Intel Mac 运行 | 未执行 |
| Windows x86_64、arm64 | Go 辅助程序交叉构建和 PE 架构核验通过。未生成或安装 Windows 桌面包 | 测试机连接超时，未读取实际版本 | Windows 进程归属、Tauri 启停、工具、供应商归属和恢复均未实机验证 |

## 合成客户端与本机证据

| 规格 | 已检查的行为 | 结果与限制 |
| --- | --- | --- |
| C1 | macOS 合成进程、系统端口与启动时间匹配、复用 PID 拒绝、重复启动与停止、管道 EOF、辅助进程超时、证书目录删除、端口重绑 | 自动化通过。无密钥目录和推理探针分别可用。未验证真实客户端重开 |
| C2 | 两张卡使用同名模型。实际打包的 Go 程序经 Rust 监督向独立进程返回两条不同 UUID，目录阶段 0 次模型请求。旧 ID、冲突 ID、无授权 Auto 和未保存模型均拒绝 | 通过。实际菜单是否展示仍取决于客户端 |
| C3 | 两个回环上游，A 主、备均返回 503，B 主成功。每次重新建立会话。另测冷却、评分、授权变更、取消、输出后断流及 6 次上限 | Auto 依次 A 主、A 备、B 主。手选 A 只发 A 主、A 备，B 收到 0 次。手选 B 只发 B 主。重试前撤权阻断后续发送 |
| C4 | InferenceService、AgentService，HTTP/2 双向流、HTTP/1.1 BidiAppend 与 SSE/Poll，四上游协议，预热、读写、工具关联、拒绝、签名、终态和重连 | 本机协议测试通过。拒绝命令委派、缓存保活和未完成工具。旧协议只在明确 Agent 模式声明 Write。各层分别测试，未在真实 IDE 穷举所有组合 |
| C5 | 合成调用方使用真实服务完成读、写、工具结果回传和追问 | 供应商增量与返回用量一致，详情见下。**真实 IDE 端到端验收尚未执行** |
| C6 | 来源地址必须为 127.0.0.1，父进程核对套接字和进程树。伪造、过期、已换绑、不同账号和错误地址均拒绝。日志、前端和程序包检查合成敏感标记 | 本机检查通过。没有把 Key、提示或文件内容写入验收材料。Windows 内核归属仍待核对 |
| C7 | 回归测试、前端构建、辅助程序构建及安装目录检查、来源哈希与许可声明 | Mac 测试包通过离线检查。macOS CI 静态路径覆盖检查仍有一项失败。没有发布包、安装或公证结果 |

最终 Mac 测试包中的 `crs-cursor agent` 还使用独立 Node 24.24.0 进程跑过一次 `check`。测试父进程只允许该进程拥有的套接字，客户端只接收临时环境和公有 PEM，远端 DNS 查询被禁用。Node 报告 TLS 已验证，辅助程序识别 `InferenceService/Stream`，按检查模式返回 HTTP 503 并正常停止。此测试没有取钥或访问真实服务。Node 的结果不能推断 Electron Chromium 或其他网络栈一定信任该证书。

## 真实第三方 API 的独立核对

在本次移植期间，从测试供应商的模型目录中选取支持工具调用的模型，协议为 Chat Completions。全程只用单个临时测试 Key 和合成数据，共 5 笔推理。未把测试 Key 存到卡片、配置或仓库。

| 时间窗内的操作 | 指定 Key 请求增量 | 指定模型请求增量 | 输入 / 输出 token 增量 |
| --- | ---: | ---: | ---: |
| 一次直连校准，HTTP 200 与 SSE 终态，随机标记匹配 | +1 | +1 | 38 / 28 |
| 本机代理，四次调用含工具回传与追问 | +4 | +4 | 1,236 / 202 |

第二个窗口使用当时已打包的 Go 辅助程序、模拟 Rust 管道父进程和合成 Connect 客户端。经本机 CONNECT 和限定证书，调用 `AiService/AvailableModels` 及 `InferenceService/Stream`。先确认单卡目录，再在临时目录执行以下步骤。

1. 模型请求 ReadFile。测试客户端从 `source.txt` 读取提示中没有的随机字符串。
2. 模型请求 WriteFile。测试客户端仅在目标为 `answer.txt` 且内容精确匹配时写入。输入与输出文件 SHA-256 一致。
3. 将写入结果回传，模型返回完成标记。
4. 下一轮追问命中相同原文。临时目录已清理。

四条本地记录的输入 / 输出 token 依次为 399 / 74、460 / 73、153 / 11、224 / 44。第 2、3 次锁在原槽，第 4 次开始新轮。加总与 `/v1/usage` 同期增量完全相符，辅助程序正常退出。该轮实测早于最后的区域主机、逐次确认、重连和终态防护调整。后续使用本地合成服务复测，未追加付费请求。其余三种上游协议和跨卡故障没有使用真实付费服务验证。

## 构建及回归

- Go 1.26.11 的 `go test -race -mod=readonly -count=1 -timeout 2m ./...` 通过 16 个有测试的包，`go vet ./...`、`go mod tidy -diff`、只读依赖构建通过。使用 libprotoc 35.1 和 protoc-gen-go 1.36.11 复核生成文件。
- Rust 1.95 的 `cargo test --locked --manifest-path src-tauri/Cargo.toml --features test-hooks --lib --test integration cursor_` 通过 76 个单元测试和 3 个集成测试，默认跳过 3 个手工用例。其中 `desktop_staged_helper_probe` 在 Mac 上另行运行通过，余下两个需要真实客户端。
- Node 22.12.0、pnpm 10.12.3。Cursor 相关前端 10 个文件共 104 项通过，含本次 Agent 的 52 项。类型检查、改动文件 Prettier 和渲染构建通过。使用临时目录中的 Darwin 原生工具依赖，未改依赖锁。1000 × 650 的模拟 WebView 检查了八种语言与中文无卡界面，未见水平溢出，可滚到末尾。
- [WorkBuddy 授权中心测试](../../../tests/components/workbuddyQuota.test.ts#L235) 在基线也会因固定日期过期而失败，现使用相对测试当天的日期，同时覆盖到期前显示和到期后隐藏两种情况。
- PR 分支在 macOS arm64 上本地复测。前端 5,092 项通过，1 项失败。Rust 主项目 5,823 项、连接组件 259 项、Go Cursor 模块 454 项和 Python 30 项通过。Rust 另有 18 项按配置忽略。
- 本次未修改 GitHub Actions 工作流。[CI 路径覆盖检查](../../../tests/config/ciWorkflow.test.ts#L347) 发现 `macos_full` 未包含 `src-tauri/src/services/cursor.rs` 和 `src-tauri/src/services/cursor_agent/**`，共涉及 6 个文件。单独修改 `scripts/packages/cursor_agent_schema.py` 也不会触发网关工作流。
- `pnpm typecheck`、`pnpm format:check`、`pnpm knip`、`pnpm build:renderer`、`cargo fmt --check` 和 `cargo clippy --all-targets -- -D warnings` 均通过。保留了远端在打包前签名的流程，macOS 通用版辅助程序通过 `--verify`、`--check-installed` 和签名校验，Windows x86_64、arm64 辅助程序通过交叉构建和 `--verify`。
- `prepare_cursor_byok.py` 构建并验证 macOS x86_64、arm64、通用版及 Windows x86_64、arm64 辅助程序的架构、校验值和声明。本机的 `lipo` 将第二个架构名解析成输入文件，相关打包脚本现分别核验两个架构。没有可用 Docker，未跑 Compose。
- 本地测试包位于 `src-tauri/target/debug/bundle/macos/CR-Switch.app`。使用 Tauri CLI 2.12.4、嵌入的渲染产物和本机调试构建的 BundleCommit。校验资源哈希与许可文件，执行辅助程序 `--check-installed` 及 `codesign --verify --deep --strict`。采用本地 ad hoc 签名，仅供本机试用。与正在运行的正式应用共用应用标识，试用前应先正常退出原应用。

## 待完成的真实客户端验证

每个系统先保存并正常退出本机 Cursor，确保只会打开临时工作区。分别运行以下两个测试，每次正常退出测试客户端后再进行下一项。测试仅在 macOS 或 Windows 编译，均使用 `check`，遇到目录或推理请求只返回拒绝，不提供凭据。

```bash
cargo test --locked --manifest-path src-tauri/Cargo.toml --lib desktop_catalog_probe -- --ignored --nocapture
cargo test --locked --manifest-path src-tauri/Cargo.toml --lib desktop_rpc_probe -- --ignored --nocapture
```

记录客户端版本、已校验的进程归属、目录与实际 Agent 方法。目录命中只能证明菜单通路。未见 Agent 请求、客户端要求系统信任或拒绝后改走官方时，停止该版本验证。代理只管经过它的请求，无法阻止绕行客户端自行发起直连。跨重连去重还依赖客户端提供稳定的轮次或调用 ID，无标识时不能可靠识别完全相同的重发。

确认进程通路后，按[实施计划第 11 项](../plans/2026-12-18-cursor-agent-byok.md#task-11-安装包来源和真实-agent-验收)在无敏感内容的工作区核对单渠道菜单、手选与 Auto、读写及追问、实际供应商用量、取消和停用后正常直启。保留 C5 未完成状态，直到真实 Cursor 和指定供应商两端证据吻合。
