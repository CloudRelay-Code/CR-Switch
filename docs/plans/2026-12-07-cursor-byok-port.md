# CRS Cursor BYOK 移植 Implementation Plan

> **For Claude:** REQUIRED SUB-SKILL: Use superpowers:executing-plans to implement this plan task-by-task.

**Goal:** 在 CRS 增加 Cursor 桌面入口，用户能用 CloudRelay 或自带供应商完成一次内置聊天，并可部署本仓库的个人 HTTPS 网关来轮换 Key、故障切换和查看真实用量。

**Architecture:** CRS 的 React/Tauri 窗口负责供应商卡片、配置引导、旧档案预览和发布。Go 模块复用固定上游的模型、路由、用量算法与测试，同一程序提供本机一次性命令及显式启动的网关服务。Cursor 内置聊天访问可达的供应商或个人网关，网关通过自己的管理接口把脱敏数据交给 CRS。

**Tech Stack:** React、TypeScript、Tauri 2、Rust、SQLite、Go 1.26.11、HTTP/SSE、Vitest、Rust nextest、Go test。

---

## 已确认的交付和验收顺序

| 交付 | 用户从哪里操作 | 完成证据 |
| --- | --- | --- |
| M1 内置聊天直连 | 在 CRS 的 Cursor 供应商页选 CloudRelay 卡或自填地址、Key 和模型，再到 Cursor 的 Models 设置保存 | 两类供应商各完成一次真正的 Cursor 桌面聊天。记录客户端版本、模型及可核对的供应商请求。复制或供应商探测仅能证明各自的步骤 |
| M2 个人网关 | 同仓构建可自部署的服务。用户在 CRS 登记自己的 HTTPS 地址与管理令牌，选定卡片及备用 Key 后手动发布。在 Cursor 填聊天令牌和网关地址 | 一次真实内置聊天与网关记录相符，受控测试另证实 Key 轮换、故障切换、可见输出后的终止和用量归属 |
| 旧配置 | 从 Cursor 页选择原助手导出的无密钥 JSON 档案，预览模型、路由及字段差异，逐项绑定已有 Key，保存为草稿 | 离线可预览与绑定。重试幂等，失败可回滚，导入后只在 CRS 保存。旧请求历史、旧用量和账号恢复包各属不同数据来源 |
| 诊断 | 在 CRS 的用量页选择个人网关并查看实际请求 | 仅记录时间、模型、供应商、耗时、可得用量、切换与脱敏错误。直连展示“CRS 未观测到此请求”。会话关联须有可核实的标识 |

首版客户端范围是 Cursor 桌面。现有 Claude、Codex、Grok Build 等各自有独立的供应商和路由语义。CloudRelay 导入和普通新增只保存 Cursor 卡。旧档案导入只新增带本机绑定引用的草稿。向网关发送选中的凭据是独立、显式的操作。

## 固定版本与代码证据

| 项目 | 固定输入 |
| --- | --- |
| 源 | `/home/dev/code/cursor-byok-sakana-yuyu`，`84d292ebe4e9d0d2fc364c8445cd6d71f34cb84a`，`v1.0.28-1-g84d292ebe`。`release-notes.md:7` 记录 Cursor 3.32.24 适配 |
| 目标 | `/home/dev/code/CR-Switch`，`8723ecb5300d3879721e9ebf2dce9717068c81de`。`src-tauri/src/app_config.rs:320` 和 `src/lib/api/types.ts:2` 均列出 18 个供应商客户端，缺少 Cursor |
| 验收候选 | 通过已安装程序的包元数据读到 Windows Cursor `3.29.15`、WSL/Linux Cursor `3.28.7`。这次调研没有发起真实聊天。macOS 的聊天验收需要可用的 Mac 与 Cursor |
| 源基线 | Go 1.26.11 下 `internal/modelchannel`、`internal/routing`、`internal/historymetrics` 通过。干净 checkout 中 `internal/configprofile` 缺少构建期生成的消息类型，临时补齐编译输入后原档案测试通过。专用工作树内 CRS `tests/config/appSpecs.test.ts` 20/20、`tests/components/CloudRelayPage.test.tsx` 14/14 通过。Task 1 的复制命令在临时模块先触发缺少实现的红灯，再使四个包的测试与 `go vet` 通过 |

官方 BYOK 文档现由原 Cursor 地址跳转到 Grok Build。文档说明自带 Key 用于聊天、Tab 使用内置模型，请求经厂商后端。发布说明记载 OpenAI 的 Base URL 覆盖入口。分别用实际目标版本验证可用字段、模型选择和网络可达性。在 CRS 所在机器对 `localhost` 发请求不能证明 Cursor 后端可以访问该地址。[官方 BYOK](https://docs.grok.com/build/agents-window/help/models-and-usage/api-keys) · [Cursor 设置发布说明](https://cursor.com/docs/release-notes/agents-window)

## 原助手能力与 CRS 落点

| 原能力 | 本计划的落点及独立验收 |
| --- | --- |
| 模型目录、按供应商分组、匹配上下文、单个/批量测试、可用性保护 | 用 CRS 供应商页承载。拉到目录、手动新增模型、真实探测、按策略停用并恢复分别测 |
| OpenAI Chat/Responses、Anthropic Messages、Gemini 原生供应商 | 直连按 Cursor 支持的 Key 字段和地址显示适用模型。网关按协议分别验收文本、流式、工具调用数据与错误，兼容矩阵随结果更新 |
| 同模型多 Key、按 Key 冷却、候选评分、故障切换与决策预览 | 个人网关。跨请求轮换、单次失败换 Key、跨供应商切换、可见输出后不重放各有测试 |
| 请求历史、用量、费用、供应商余额和额度窗口 | 网关只输出选定元数据，供应商支持相应接口时可显示余额。未知价格、缺用量、未观测到请求有各自的状态。窗口与余额能力只在有该供应商实现及实测的情况下开放 |
| 控制中心的配置档案 | 首版接入模型和模型组、支持的路由字段。其他域在预览中逐项显示处理结果，整份文件中的账号或密钥恢复不属于该档案格式 |
| 原助手实时浮窗、诊断报告、请求实验室、任务工作台 | 首版交付网关元数据和脱敏导出，浮窗和独立实验工具另列能力。各自需要展示真实网关样本或对应交互后才可标记迁入 |
| Tab 行内补全 | 首先取得目标版本支持自带模型供给 Tab 的公开接口。验收要求从真实编辑器产生并接受行内建议、核对其模型归属。当前官方资料只为内置模型的 Tab 提供依据 |
| Explorer、视觉委派、Multitask、监督和任务状态 | 分别需要 Cursor 支持的公开任务接口及可观测的模型、子任务 ID 和终态。验证启动 Explorer 并取回结果、用图像任务查到实际执行模型、并发任务及取消/错误回到正确任务。公开能力未核实的项目留在后续清单 |
| MCP、Skills、提示模板、Git 提交说明、桌面任务执行 | CRS 已有 MCP/Skills/提示词管理。按目标版本公开入口验证 Cursor 实际发现和使用，再独立决定客户端覆盖与工具权限。聊天回包不能作为这些项的验收 |
| 原助手桌面壳、托盘、更新、发行与账号恢复 | CRS 使用现有桌面生命周期，网关有独立部署方式。原助手专用登录恢复包和无密钥配置档案在导入预览中区分 |

本机默认的 `/usr/bin/go` 为 1.18.1。实施前用 `go version` 验证工具链。当前 Linux 工作站可先执行 `export PATH="/home/dev/go/pkg/mod/golang.org/toolchain@v0.0.1-go1.26.11.linux-amd64/bin:$PATH"`。CI 安装锁定的 Go 1.26.11。新工作树按锁文件运行 `pnpm install --frozen-lockfile`。

执行用 @port-features、@superpowers:test-driven-development 和 @superpowers:verification-before-completion。本计划选用同一 Go 程序承载本机一次性命令与服务器入口，网关采用 SQLite、本机凭据引用和独立的管理／聊天令牌，部署示例使用 Caddy。这些是实施选择。以下 `git` 与 `pnpm` 命令默认从专用工作树根执行，Go 命令用 `(cd gateway/cursor && …)`，Rust 命令从根指定 `--manifest-path src-tauri/Cargo.toml`。每个任务先运行能证明用户行为的失败用例，再接生产入口、重跑并只提交该任务的路径。M1 的关键路径是 Task 2 → 3。不以网关部署为前置条件。M2 在 Task 4–10 接线后用 Task 11 从安装包验收。

### Task 1 · 固定上游源码、复制通用 Go 模块并建立署名

**文件**　新建 `gateway/cursor/go.mod`、`gateway/cursor/internal/{modelchannel,modelcontext,routing,historymetrics}/`、`gateway/cursor/internal/controlcenter/support.go` 和根 `THIRD_PARTY_NOTICES.md`。源目录中相应的 `*_test.go`、`modelcontext/models.json` 一并复制。

1. 固定 `src_ref` 和模块名。先取原测试，运行 `go test`，预期缺少实现符号。全程以提交对象作为复制来源。下列命令在尚未建立模块的工作树执行一次。

```bash
set -eu
upstream=/home/dev/code/cursor-byok-sakana-yuyu
src_ref=84d292ebe4e9d0d2fc364c8445cd6d71f34cb84a
module=github.com/CloudRelay-Code/CR-Switch/gateway/cursor
mkdir -p gateway/cursor
(cd gateway/cursor && go mod init "$module" && go mod edit -go=1.26.0 -toolchain=go1.26.11)
git -C "$upstream" ls-tree -r --name-only "$src_ref" -- \
  internal/modelchannel internal/modelcontext internal/routing internal/historymetrics |
  rg '_test\.go$' |
  while IFS= read -r p; do
    mkdir -p "gateway/cursor/$(dirname "$p")"
    git -C "$upstream" show "$src_ref:$p" > "gateway/cursor/$p"
  done
(cd gateway/cursor && go test ./...)
```

2. 复制带测试的整包，保留预算、协议、评分、价格计算和采样边界。仅将内部 Go import 绑定到 CRS 模块。以后每引入一个源包都用同一固定提交和方法。

```bash
git -C "$upstream" archive "$src_ref" internal/modelchannel internal/modelcontext \
  internal/routing internal/historymetrics internal/controlcenter/support.go |
  tar -xf - -C gateway/cursor
python3 - <<'PY'
from pathlib import Path
prefix = b'"github.com/CloudRelay-Code/CR-Switch/gateway/cursor/internal/'
for path in Path("gateway/cursor/internal").rglob("*.go"):
    data = path.read_bytes()
    updated = data.replace(b'"cursor/internal/', prefix)
    if data != updated:
        path.write_bytes(updated)
PY
(cd gateway/cursor && go test -count=1 ./... && go vet ./...)
```

3. 在单一第三方声明文件写入源 MIT 全文、`Copyright (c) 2026 leookun`、固定提交与实际移植路径。对用到的额度窗口、诊断、冷却和协议兼容代码保留上游 `THIRD_PARTY_NOTICES.md` 中 Oh My Pi 的版权及 MIT 声明。打包时从同一文件生成制品内副本。每增加新的源路径，补充同一张路径对照表。
4. 对照 `git -C "$upstream" show "$src_ref:internal/routing/engine.go"` 和复制文件。第一批的差异应只有模块 import。`modelcontext/models.json` 必须逐字节相同。执行 `git add THIRD_PARTY_NOTICES.md gateway/cursor/go.mod gateway/cursor/internal && git commit -m "feat(cursor): import model routing and usage core"`。

### Task 2 · 注册独立 Cursor 客户端，保存供应商卡片

**改动位置**
前端改 `src/lib/api/types.ts`、`src/config/{appSpecs.ts,appConfig.tsx}`、`src/components/shell/AppGlyph.tsx`、`src/components/apps/AppsPage.tsx`、`src/components/providers/{ProviderList.tsx,presentation.ts,forms/ProviderForm.tsx}`、`src/App.tsx` 及 `src/i18n/locales/*.json`。新增 `src/components/providers/forms/CursorProviderForm.tsx`。
后端改 `src-tauri/src/{app_config,settings,lib}.rs`、`src-tauri/src/commands/provider.rs`、`src-tauri/src/services/provider/{mod,live}.rs`、`src-tauri/src/deeplink/provider.rs`。在其他穷举分支中声明 Cursor 实际支持的能力。

1. 在现有 `tests/config/appSpecs.test.ts` 加 `expect(APP_IDS).toContain("cursor")`。在 `tests/components/ProviderList.test.tsx` 增加 Cursor 用例，断言已保存的卡片可编辑、可进入配置引导，界面没有“使用中”或“切换”。在 `src-tauri/tests/integration/provider_commands.rs` 增加前缀 `cursor_manual_` 的测试，用 `"cursor".parse::<AppType>()`、临时 home 和内存数据库，从普通新增、编辑、深链接的 `enabled=true/false` 分别操作第一张和第二张卡。沿用现有 `first_switch_mode_provider_respects_enabled_toggle` 的断言方式。

   ```rust
   assert!(state.db.get_provider_by_id(&id, &app).unwrap().is_some());
   assert_eq!(ProviderService::current(&state, app.clone()).unwrap(), "");
   assert_eq!(before_cursor_files, after_cursor_files);
   ```

2. 先运行 `pnpm exec vitest run tests/config/appSpecs.test.ts tests/components/ProviderList.test.tsx` 和 `cargo test --locked --manifest-path src-tauri/Cargo.toml --features test-hooks --test integration cursor_manual_`。预期新用例分别报告能力表缺项、卡片动作不符和无法解析 `cursor`。核对执行用例数。
3. 为 `AppType` 添加 `Cursor`，更新 `spec`、`display_name`、`ALL`、`FromStr`、旧版 `VisibleApps` 默认值与侧栏名称、图标、排序。新增与前后端共享的手动配置能力判定，Cursor 的 `localProxy/routeMode/stack/additive` 均为 false。应用管理行参考 ZCode 的用户自主管理方式，支持显示和隐藏。使用既有 `ProviderList`、`ProviderCard`、拖动和推荐排序，为手动配置卡生成自己的 `CardPresentation`。
4. 在供应商服务入口统一处理手动配置。新增调用 `add_without_switching`。手填凭据使用 `src-tauri/src/services/agy_account/keychain.rs` 的 scoped 存取函数与 Cursor 专用 service 名，卡片只写引用。编辑和删除先提交卡片，再回收旧引用，卡片保存失败时清理未提交的新引用。普通 IPC、深链接、还原后同步、启动导入及后台配置提取都遵循同一规则。直接调用 `switch_provider` 或 `add_provider_to_live_config` 返回明确的手动配置说明。Cursor 的当前指针为空，`meta.liveConfigManaged`、CloudRelay placement 和故障转移队列均不得因保存、导入、复制或打开向导改变。
5. 用 `cargo check --locked --manifest-path src-tauri/Cargo.toml --all-targets --features test-hooks` 和 `pnpm typecheck` 找齐穷举分支，并核查 `AppType::all()` 的启动、恢复、Skills、MCP、提示词、配置目录和 CloudRelay 遍历。给手动客户端显式返回不适用或跳过。防止旧备份的 current 标记使恢复路径写入 Cursor 文件。在 `src-tauri/tests/integration/provider_commands.rs` 加重启、恢复与直接 IPC 回归。保留旧客户端的原有能力断言。
6. 执行 `CC_SWITCH_UPDATE_GOLDEN=1 cargo test --locked --manifest-path src-tauri/Cargo.toml --lib app_specs_match_shared_fixture` 更新 `tests/config/appSpecs.json`，审阅新增能力字段及 Cursor 行。再以未设置更新变量的命令运行同一 Rust 用例，复跑第 2 步、类型检查和 Rust 检查。预期 Cursor 可保存多张卡，重复启动仍无当前项，所有临时 Cursor 目录的文件名与内容均符合初始快照。
7. 在任务工作树按文件和差异块提交。

   ```bash
   git add -- src/components/providers/forms/CursorProviderForm.tsx
   git add -p -- src src-tauri/src src-tauri/tests/integration/provider_commands.rs tests/config tests/components/ProviderList.test.tsx
   git diff --cached --check
   git commit -m "feat(cursor): register the client and save manual provider cards"
   ```

### Task 3 · 配置手填及 CloudRelay 供应商，验收 Cursor 的一次真实聊天

**改动位置**
新增 `src/components/cursor/CursorSetupDialog.tsx`、`src-tauri/src/commands/cursor.rs` 和 `tests/components/CursorSetupDialog.test.tsx`。改 Task 2 的 Cursor 表单和卡片、`src/lib/api/providers.ts`、`src-tauri/src/{commands/mod.rs,lib.rs}` 及 `src-tauri/src/services/cloudrelay/{compatibility,providers,provider_edit_save}.rs`。复用 `src/components/providers/forms/shared/{ApiKeySection,EndpointField,ModelInputWithFetch}.tsx`、`forms/hooks/useCloudRelayEditor.ts` 与 CloudRelay 后端剪贴板。

1. 在已注册的 Cursor 列表触发配置引导，新增 UI 测试覆盖手填卡、托管卡、复制地址/模型/凭据、复制失败及空 Key。用假凭据库验证普通卡的真实 Key 不进入数据库、SQL 备份、前端查询或错误信息。断言实际调用的是对应复制命令，`switch_provider`、live 写入、placement 和连接成功提示的调用次数为零。以现有 `tests/components/CloudRelayPage.test.tsx` 的“复制 Key、打开兼容客户端”用例做回归。在 `src-tauri/src/services/cloudrelay/{compatibility_tests,provider_tests}.rs` 加 `cloudrelay_cursor_` 用例，覆盖待验证模型、相容 Chat 文本模型、错误协议、失效 Key、目录不可用及托管连接字段保护。
2. 运行下面两条命令。先确认新增断言失败。实现后重跑原命令，既有 CloudRelay 和其他客户端用例继续通过。

   ```bash
   pnpm exec vitest run tests/components/CursorSetupDialog.test.tsx tests/components/ProviderForm.cloudRelay.test.tsx tests/components/CloudRelayPage.test.tsx
   cargo test --locked --manifest-path src-tauri/Cargo.toml --lib cloudrelay_cursor_
   ```

3. 表单保存供应商名称、连接方式、端点和模型 ID，沿用凭据引用。官方原生 Key 按目标版本官方 Models 页面列出的供应商及模型填写。自定义地址使用该版本支持的 OpenAI 兼容 Chat 入口。CloudRelay 结合现有 Key 有效期、分组协议及目录的文本模型元数据生成候选。托管 Key/地址保持受管理，使用 `useProviderModelFetch` 走后端查询，模型 ID 仍可选择。只把有适用文档且完成对应版本实测的组合标为已验证。手填未知模型或仅返回 `/models` 时标为待验证。
4. 用户按向导打开该版本 Cursor 自带的 Models 设置，选择供应商或自定义 Chat 地址，复制 Key、端点、精确模型 ID，按页面提供的校验方式操作，选定该模型后发起一次聊天。允许独立复制各字段。CloudRelay 复用 `cloudrelay_copy_key(generation,keyId)`，手填卡在后端按本卡凭据引用复制，命令只返回成功或脱敏错误。界面只有在剪贴板写入成功后才显示“已复制”。旧 Cursor 官方文档入口当前跳向 Grok Build，向导保留按版本验证的字段、证据日期和适用范围。
5. 用已安装的 Windows Cursor 3.29.15 和 Linux Cursor 3.28.7 分别验收官方原生 Key 和 Cursor 请求链实际可达的 Chat 端点。使用获准的测试 Key，记录版本、连接方式、UTC 时间窗和模型 ID。每次在 Cursor 新聊天发送一次唯一测试标记，要求原样返回，核对界面可见答复。用专用测试 Key 的供应商用量/请求 ID 核对同时间窗唯一一笔请求，或在受控端点临时按标记关联请求，只保留请求 ID 和脱敏元数据。请求来源无法唯一关联、版本缺少该入口或凭据不可用时记为待验证。其他目标平台按实际版本复验。
6. 在验收表分别记录字段复制、供应商可达、Cursor 实际聊天的结果。直连在产品内显示“CRS 未观测到此请求”，诊断与导出不保留提示词、回复正文、API Key 或原始日志。已验证组合才进入正式支持清单。复跑第 2 步，并执行 `cargo test --locked --manifest-path src-tauri/Cargo.toml --lib cloudrelay_compat_matrix_covers_all_apps`、`pnpm typecheck`。
7. 提交本节的向导、凭据复制和兼容性改动。

   ```bash
   git add -- src/components/cursor/CursorSetupDialog.tsx src-tauri/src/commands/cursor.rs tests/components/CursorSetupDialog.test.tsx
   git add -p -- src/components/providers src/lib/api/providers.ts src/i18n/locales src-tauri/src/commands/mod.rs src-tauri/src/lib.rs src-tauri/src/services/cloudrelay tests/components/ProviderForm.cloudRelay.test.tsx tests/components/CloudRelayPage.test.tsx
   git diff --cached --check
   git commit -m "feat(cursor): guide manual BYOK setup and verify supported models"
   ```

### Task 4 · 供应商模型目录、自动上下文和单个或批量测试

**复制来源**　以 `84d292e` 的 `internal/client/{model_catalog,auto_match_context,model_probe,model_adapter_benchmark,metadata_cache}.go` 为源。带上同名测试及 `auto_match_context_capability_test.go`、`auto_match_redact_test.go`、`model_adapter_throughput_probe_test.go`。Task 1 已复制 `internal/modelcontext/catalog.go`、`models.json` 与测试。批量测试和停用行为分别见上游 `frontend/src/composables/useModelProbe.js:21`、`frontend/src/state/appState.js:725`、`frontend/src/services/configWriter.test.js:158`。

**CRS 落点**　新建 `gateway/cursor/internal/catalog/`、`gateway/cursor/cmd/crs-cursor/{main.go,probe.go,probe_test.go}`、`src-tauri/src/services/cursor_tools.rs`、`src/components/cursor/CursorModelTools.tsx` 和 `tests/components/CursorModelTools.test.tsx`。接入 Task 3 的 `src-tauri/src/commands/cursor.rs`、`src/lib/api/providers.ts`、`src/components/providers/forms/CursorProviderForm.tsx` 及现有 `ProviderList.tsx:195`、`forms/shared/ModelInputWithFetch.tsx:20`。翻译随现有 `src/i18n/locales/*.json` 交付。

1. 在 `gateway/cursor/internal/catalog/context_match_test.go` 写下自动匹配边界。把上游 `auto_match_context.go:110,156` 的同一条判定提取为 `matchedContext`，供内置目录命中与供应商目录回填同时调用。

   ```go
   package catalog

   import "testing"

   func TestContextWindowPreservesSmallerSetting(t *testing.T) {
       cases := []struct{ configured, known, want int }{
           {0, 128000, 128000}, {64000, 128000, 64000},
           {256000, 128000, 128000}, {64000, 0, 64000},
       }
       for _, c := range cases {
           if got := matchedContext(c.configured, c.known); got != c.want {
               t.Errorf("matchedContext(%d, %d) = %d, want %d", c.configured, c.known, got, c.want)
           }
       }
   }
   ```

2. 先运行 `(cd gateway/cursor && go test -count=1 ./internal/catalog -run '^TestContextWindowPreservesSmallerSetting$')`，预期缺少 `matchedContext`。在 React 用受控 Promise 先测两项并行、刷新后旧失败晚到、自动停用默认关闭、开启后失败停用、复测成功及手动启用恢复。运行 `pnpm exec vitest run tests/components/CursorModelTools.test.tsx`，预期缺少组件或状态断言失败。
3. 从上述 Go 文件及测试复制实际目录解析、上下文、公开供应商流式测试、测速指标及缓存身份代码，绑定 Task 1 的模块和 `context.Context`、可注入 HTTP 客户端。对照 `git -C /home/dev/code/cursor-byok-sakana-yuyu show 84d292e:internal/client/model_catalog.go` 复核同源鉴权、跨源跳转清除凭据、强制刷新、目录大小上限及脱敏错误。用 `httptest.Server` 跑原行为测试。一次性进程间的五分钟目录缓存由 CRS 内存保存，索引含卡片、模型协议、请求参数和凭据版本。换 Key 或改端点后失效。
4. 在同一 `crs-cursor` 入口添加 `probe`，受限 JSON 通过 stdin 进入、stdout 返回一份脱敏结果后退出。支持拉目录、测单模型及测选定分组。批量默认最多三个并发任务。Rust 从可信安装位置启动 helper，使用卡片引用解析 Task 3 托管或手填 Key，用户取消时停止子进程。前端只取得模型、状态、可得首响应与首个可见文本耗时、吞吐、估算标识及请求时间。协议样例只走用户配置的供应商公开接口。
5. 模型表单显示目录来源、已知上下文与实际可用窗口。优先内置能力，未命中时按供应商查询。明确填写的较小窗口保留，显式值超出已知上限时同时显示原值与有效上限。未知窗口标为未知。模型列表原有“测试”按钮测单项，Cursor 分组入口测选中项。成功显示“供应商测试通过”。确认上游只报输入上限时不将其当作总窗口，多个模型别名命中时保留歧义。真实聊天的记录由 Task 3 验收。
6. 请求带卡片配置版本和探测批次。换 Key、模型或端点、重新测试和取消均使此前批次失效。Rust 在保存测试结果的同一临界区核对这两个值，React 在写回结果时也核对。过期、已取消或晚到结果不能修改可用状态。历史结果保留上次测试时间、配置版本和“需重新测试”状态，刷新目录不能延长模型探测结果的有效期。
   开关以 Cursor 客户端为作用域，失败时仅更改该模型的自动停用标记，复测成功或手动启用清除该状态，手动停用在主动启用前保留。批测的状态以模型为单位合并，自动停用的模型仍允许主动复测。网关使用用户显式发布的有效模型清单。
7. 复跑两条红灯命令，执行 `(cd gateway/cursor && go test -race -count=1 ./internal/catalog ./internal/modelcontext ./cmd/crs-cursor)`、`cargo test --locked --manifest-path src-tauri/Cargo.toml --lib cursor_tools::tests` 和 `pnpm typecheck`。Rust 测试覆盖配置改动后晚到、并发改不同模型及进程取消，CLI 测试确认退出且输出不含原始错误正文或 Key。各过滤器须执行到对应新增用例。
8. 只暂存该任务文件并检查暂存区。

   ```bash
   git add -- gateway/cursor/internal/catalog gateway/cursor/cmd/crs-cursor/{main.go,probe.go,probe_test.go} src-tauri/src/services/cursor_tools.rs src/components/cursor/CursorModelTools.tsx tests/components/CursorModelTools.test.tsx
   git add -p -- THIRD_PARTY_NOTICES.md gateway/cursor/go.mod gateway/cursor/go.sum src-tauri/src/{services/mod.rs,commands/cursor.rs,lib.rs} src/lib/api/providers.ts src/components/providers/ProviderList.tsx src/components/providers/forms/CursorProviderForm.tsx src/i18n/locales
   git diff --cached --check
   git commit -m "feat(cursor): add model catalog and availability tests"
   ```

### Task 5 · 离线预览上游无密钥配置档案，明确重绑后保存草稿

**复制来源**　`internal/configprofile/store.go:70,274,299,481,532,568,601,850` 定义 v1 信封、导出、导入限制、适配器字段、绑定状态和差异。对照 `internal/configprofile/{store_test,import_test,apply_test}.go` 与 `frontend/src/components/control-center/ConfigProfilesPanel.vue:109` 的选择文件行为。源 `Import` 会写源档案库，CRS 的预览是纯解析，保存位置改为用户确认后的 CRS 草稿事务。

**CRS 落点**　新建 `gateway/cursor/internal/configprofile/{preview.go,preview_test.go}`、`gateway/cursor/cmd/crs-cursor/{preview.go,preview_test.go}`、`src-tauri/src/database/dao/cursor_profiles.rs`、`src/components/cursor/CursorProfileImport.tsx` 与 `tests/components/CursorProfileImport.test.tsx`。接入同一 CLI、Task 3 命令、Task 4 helper 和 Cursor 的供应商列表。DAO 使用 `database/schema.rs:171` 的 `settings` 与 `database/dao/providers.rs:372` 的事务习惯。托管 Key 引用复用 CloudRelay 的账户来源、账户 ID 和 Key ID，手填卡使用 Task 2 的本机凭据引用。

1. 在 `preview_test.go` 固定一个符合旧导出结构的最小无密钥样例，断言离线解析后仍需用户绑定。另迁移上游测试的导出字段过滤、逐字段差异和保留原绑定样例。

   ```go
   package configprofile

   import "testing"

   func TestLegacyProfileNeedsExplicitBinding(t *testing.T) {
       data := []byte(`{"schemaVersion":1,"summary":{"id":"10101010-1010-4010-8010-101010101010","name":"demo","domains":["models"]},"payload":{"adapters":[{"id":"a","displayName":"demo","type":"openai","baseURL":"https://api.example.invalid/v1","modelID":"demo-model"}]}}`)
       preview, err := PreviewJSON(data)
       if err != nil {
           t.Fatal(err)
       }
       if len(preview.Models) != 1 || preview.Models[0].AdapterID != "a" ||
           preview.Models[0].BindingState != "missing" {
           t.Fatalf("unexpected model preview: %+v", preview.Models)
       }
   }
   ```

2. 先运行 `(cd gateway/cursor && go test -count=1 ./internal/configprofile -run '^TestLegacyProfileNeedsExplicitBinding$')`，预期缺少 `PreviewJSON`。补 Rust 内存数据库和 UI 红灯用例，覆盖缺 Key、重复适配器 ID、同名多个 Key、取消、只选部分项目、事务中途失败及成功回执丢失后重试。使用假的 IPC、凭据元数据和文件选择器。
3. 从固定源移入信封和适配器字段列表、解析限制、脱敏与逐字段差异函数，`crs-cursor preview` 从 stdin 读取最多 1 MiB 的 v1 JSON。限定所声明的 `models`、`model_groups`、`routing` 域。`payload.adapters[].groupName` 和支持的 `routing.mode/policy` 字段入预览，其余域逐项提示。无适配器的有效路由档案也能预览。整库文件、账号恢复包、携带密钥的 JSON、未知版本或无效信封返回不同的脱敏说明。输出只含允许展示的字段，拒收带用户名、密码或疑似凭据参数的端点，错误、stdout 和日志均不带源文件正文。
4. Cursor 列表的“导入旧配置”使用用户选择的 JSON。预览仅在本机完成，可查看新增、相同、冲突、保留显式编辑或跳过的字段。展示已有 CRS 卡和可绑定的 Key 名称及来源。托管卡检查本地目录与绑定标识，手填卡检查本地凭据引用。离线不能确认的 Key 状态明确提示。使用同名标签、旧 ID 或排序只提供候选，每个选入的适配器均要显式选定。重复源 ID、Key 缺失、选中后被替换或移除时提示改选或跳过。允许用户把不同模型明确绑到同一有效 Key。
5. 保存时以唯一事务重读选中卡和绑定版本，核对预览依据、保留现有卡、地址/Key 所有权和显式编辑。
   把所选模型、组、适用的路由字段及本机引用保存到 Cursor 草稿，卡片库和当前配置不产生导入写入。以经规范化的有效档案、所选项、绑定引用和用户选择生成幂等 ID，保留影响路由的原顺序。已成功的相同请求返回原草稿 ID，用户随后编辑过的草稿也不被重放覆盖。首次失败整笔回滚。取消或预览不写 DB，保存后的唯一可见变化是 Cursor 草稿列表。以启动、网络、模型测试和网关发布四个调用计数均为零作为验收断言。
6. 在 `Database::memory()` 中用触发器或可注入故障模拟提交失败、失去回执重试、两次并发保存及预览后卡片被编辑。逐项断言草稿数量、原卡内容、每项绑定与用户编辑。用零网络调用的 CLI 假环境测试合法与截断 JSON、缺字段、超限、未知域、含凭据的嵌套字段和脱敏错误。React 测试同时断言保存与取消均未触发配置发布或 Cursor 启动。
7. 执行 `(cd gateway/cursor && go test -race -count=1 ./internal/configprofile ./cmd/crs-cursor)`、`cargo test --locked --manifest-path src-tauri/Cargo.toml --lib cursor_profiles::tests`、`pnpm exec vitest run tests/components/CursorProfileImport.test.tsx` 和 `pnpm typecheck`。所有新增用例应通过，验收记录给出预览、确认保存及重试各自的草稿数量与数据库副作用。
8. 审阅源代码差异和暂存内容，再提交。

   ```bash
   git add -- gateway/cursor/internal/configprofile gateway/cursor/cmd/crs-cursor/{preview.go,preview_test.go} src-tauri/src/database/dao/cursor_profiles.rs src/components/cursor/CursorProfileImport.tsx tests/components/CursorProfileImport.test.tsx
   git add -p -- THIRD_PARTY_NOTICES.md gateway/cursor/cmd/crs-cursor/main.go src-tauri/src/{database/dao/mod.rs,services/cursor_tools.rs,commands/cursor.rs,lib.rs} src/lib/api/providers.ts src/components/providers/ProviderList.tsx src/i18n/locales
   git diff --cached --check
   git commit -m "feat(cursor): preview and bind legacy configuration drafts"
   ```

### Task 6 · 个人 HTTPS 网关和两类令牌

**复制**　源 `internal/backend/externalapi/handler.go`、`handler_test.go` 到 `gateway/cursor/internal/externalapi/`。保留公开模型目录、请求验证、受保护的覆盖字段、安全头、超时、取消与流式复制。公网宿主针对两类用户令牌建立独立权限边界，保留原来“拒绝未经授权请求”的用例。

**新建**　`gateway/cursor/internal/access/scopes.go`、`scopes_test.go`、`gateway/cursor/internal/server/http.go`、`http_test.go`。**修改**　Task 4 已创建的 `gateway/cursor/cmd/crs-cursor/main.go`。本机子命令与 `serve` 共用这个入口，只有 `serve` 才监听。Task 7 接上管理接口，Task 8–9 接上模型执行。

1. 写表驱动测试，先运行 `(cd gateway/cursor && go test ./internal/access -run TestTokenScopes -count=1)`，预期缺少 `accepts`。配置层验证两个令牌都非空且不同。下列是待实现的权限边界和完整测试输入。

```go
func accepts(scope, supplied, chat, admin string) bool {
    if supplied == "" || chat == "" || admin == "" || chat == admin {
        return false
    }
    var expected string
    switch scope {
    case "chat":
        expected = chat
    case "admin":
        expected = admin
    default:
        return false
    }
    return subtle.ConstantTimeCompare([]byte(supplied), []byte(expected)) == 1
}

func TestTokenScopes(t *testing.T) {
    for _, c := range []struct {
        scope, supplied string
        want bool
    }{
        {"chat", "chat-test", true}, {"admin", "admin-test", true},
        {"chat", "admin-test", false}, {"admin", "chat-test", false},
        {"admin", "", false}, {"unknown", "chat-test", false},
    } {
        if got := accepts(c.scope, c.supplied, "chat-test", "admin-test"); got != c.want {
            t.Errorf("scope %q: got %t, want %t", c.scope, got, c.want)
        }
    }
}
```

2. 注册 `GET /v1/models`、`POST /v1/chat/completions`、`POST /v1/responses`、`POST /v1/messages`，四条路由只认聊天令牌。管理、版本发布和诊断读接口统一置于 `/admin/v1/`。未知路径、无令牌、用错令牌或空配置均在选择上游前终止。当前源码的 `/byok/v1` 与回环来源检查属于原助手的本机部署方式，新的 `/v1` 是 Cursor 设置中填写的网关地址契约。
3. `crs-cursor init` 在用户指定的数据目录创建随机、不同的聊天令牌、管理令牌和加密主密钥，私密文件仅所属用户可读。重复执行保留已有值。`serve` 默认监听回环地址，部署示例用 HTTPS 反代转发。网关上游使用管理员发布的供应商 URL、凭据和模型，客户端请求不会指定新的上游或转发聊天令牌。保留上游客户端禁止自动重定向的行为。
4. 使用 `httptest.Server` 记录上游收到的头与调用次数。聊天令牌访问管理接口、管理令牌访问聊天接口均被拒绝且上游调用为 0。合法请求只携带测试供应商的凭据。覆盖状态码、终止于客户端取消、有限 body、流式 idle。重跑 `(cd gateway/cursor && go test -race ./internal/access ./internal/server ./internal/externalapi && go build ./cmd/crs-cursor)`，预期全部通过。
5. 执行 `git add gateway/cursor/internal/access gateway/cursor/internal/server gateway/cursor/internal/externalapi gateway/cursor/cmd/crs-cursor/main.go THIRD_PARTY_NOTICES.md && git commit -m "feat(cursor): serve authenticated personal gateway"`。

### Task 7 · 手动发布所选凭据和原子切换网关配置

**新建**　`gateway/cursor/internal/admin/publication.go`、`publication_test.go`、`gateway/cursor/internal/store/publication.go`、`publication_test.go`、`src-tauri/src/services/cursor_gateway.rs`、`src/lib/api/cursorGateway.ts`、`src/components/cursor/CursorGatewayPanel.tsx`、`tests/components/CursorGatewayPanel.test.tsx`。**修改**　`src-tauri/src/commands/cursor.rs`、`src-tauri/src/lib.rs`、`src-tauri/src/services/mod.rs` 和 `gateway/cursor/internal/server/http.go`。已经存在的 CloudRelay 凭据由 `src-tauri/src/services/cloudrelay/credentials.rs` 及 `providers.rs` 的托管卡解析路径提供。

1. 先写测试 `TestPublishRevision` 和 `TestPublishSecrets`。A 用版本 `0` 发布一张含两个 Key 槽的卡，响应版本为 `1`。将同一 operation ID 和同一内容重发，应返回同一版本。同一 ID 换内容报冲突。B 持旧版本发新请求得到 `409`。在事务提交前注入失败，重启后仍使用上一版。运行 `(cd gateway/cursor && go test ./internal/admin ./internal/store -run TestPublish -count=1)`，预期欠缺发布实现。
2. 首次连接时，用户在自己部署的服务器执行 `crs-cursor init`，在指定的私密文件中分别取得管理、聊天令牌。CRS 的“连接个人网关”接收 HTTPS 地址与管理令牌，Rust 用 `GET /admin/v1/config` 校验后将管理令牌按精确 origin 存进系统凭据库，前端仅保留网关名称和连接状态。此步骤不解析或发送供应商 Key。用户在 Cursor 的配置引导手动填写聊天令牌。如选择让 CRS 代为复制，须由用户另行保存到该网关的聊天令牌槽。换地址重新校验且不得带上旧地址的令牌。错误、取消、重启和多网关切换都有测试。
3. 本机 Tauri 接口传 `gatewayId, expectedRevision, operationId, draftId?, selectedCards[{providerId, modelIds, slotIds}]`。选择 Task 5 导入的草稿时，在本机解析显式绑定，预览并逐项选定要发布的模型、路由和槽位。旧档案不会隐式授权发送凭据。确认页渲染确切 HTTPS 目标、卡片、模型及槽位名称。用户点击“发布”时 Rust 后端才解析所选 Key，拒绝状态已失效的绑定，从系统凭据库读取管理令牌。禁用发送凭据的重定向。点击取消、同步 CloudRelay、首次导入、编辑或关闭窗口均不触发发布。
4. `PUT /admin/v1/config` 接收 `operationId, expectedRevision, routes`，只传所选凭据与必要配置。桌面层先展示目标网关现有版本、增加/更新/移除项，再发布完整快照。`GET /admin/v1/config` 只返回版本和可展示元数据。HTTP 客户端与日志均屏蔽原始 body、Authorization、供应商 Key。下列为后端持久化边界，冲突须在同一事务内返回。

```sql
CREATE TABLE config_revision (
    revision INTEGER PRIMARY KEY,
    operation_id TEXT NOT NULL UNIQUE,
    payload_mac BLOB NOT NULL,
    nonce BLOB NOT NULL,
    sealed_routes BLOB NOT NULL
);
CREATE TABLE active_config (
    singleton INTEGER PRIMARY KEY CHECK (singleton = 1),
    revision INTEGER NOT NULL REFERENCES config_revision(revision)
);
```

5. 网关复用上游使用的 `modernc.org/sqlite`。每次写入使用唯一 nonce，从设备私密文件读取主密钥，以 AES-GCM 密封路由与供应商 Key。用带密钥的内容摘要做幂等比较。在一个事务内验证版本、写配置、切换当前版本，提交成功后才交换内存快照。已开始的请求持有原版本，之后的请求使用新版本。管理 API、错误、应用诊断导出、应用渲染和数据库明文检索只产生脱敏结果。恢复服务所需的数据库与设备主密钥分别持久化，恢复方式写入部署手册。
6. UI 测试取消与两次点击、编辑之后旧确认页失效、连接目标改变需重新确认、过期 Key 发布失败。断言 IPC 参数不含原始 Key。运行 `pnpm exec vitest run tests/components/CursorGatewayPanel.test.tsx`、`cargo test --manifest-path src-tauri/Cargo.toml cursor_gateway`、`(cd gateway/cursor && go test -race ./internal/admin ./internal/store)`，预期全部通过，失败时仍能通过健康检查及后续测试请求观测到上一版配置。网关标识、令牌和未发布的编辑分别记录，重启不发送配置。
7. 执行 `git add gateway/cursor/internal/admin gateway/cursor/internal/store gateway/cursor/internal/server/http.go gateway/cursor/go.mod gateway/cursor/go.sum src-tauri/src/services/cursor_gateway.rs src-tauri/src/services/mod.rs src-tauri/src/commands/cursor.rs src-tauri/src/lib.rs src/lib/api/cursorGateway.ts src/components/cursor/CursorGatewayPanel.tsx tests/components/CursorGatewayPanel.test.tsx && git commit -m "feat(cursor): publish selected providers to personal gateways"`。

### Task 8 · 把模型路由接到网关的正常 HTTP 请求

本节在 `gateway/cursor` 接通已授权的供应商。固定源版的 External API 按公开模型 ID 取首个匹配适配器，连续请求会轮换其主、备用 Key。每条请求只做一次 HTTP 调用。自适应评分、流式故障切换和决策记录由源项目的模型路由处理。上游依据为 `internal/backend/externalapi/handler.go:155`、`:227`、`:255` 和 `internal/backend/server/config/resolver.go:19`、`:99`。

**文件与移植来源**

- 目标 `gateway/cursor/internal/config/{resolver,key_slots,api_key_pool_test}.go`。从 `internal/backend/server/config/{resolver,api_key_pool_test,routing_metrics}.go` 复制匹配与展开、并发轮询和用量快照合并逻辑，接 CRS 的供应商配置及凭据引用。
- 目标 `gateway/cursor/internal/routing/{engine,usage,metrics_snapshot,engine_test,usage_test}.go`。保留上游同名文件及其错误、分页依赖，接前文已经自然化的 `internal/modelchannel`。预览调用同一 `Rank`，取快照时保持真实请求的轮询游标。
- 目标 `gateway/cursor/internal/model/{router,router_policy,health,key_lane,session_affinity,retry,replay_safety,stream_reconnect}.go`。从 `internal/backend/agent/model` 的 `router.go`、`router_policy.go`、`key_lane.go`、`session_affinity.go`、`retry.go`、`replay_safety.go`、`stream_reconnect.go` 复制普通供应商选择、故障判定与重试。健康状态从 `router.go` 对应函数切出到 `health.go`。
- 移植该目录的 `{router_policy,router_health,key_lane,session_affinity,router_affinity_stream,retry_policy,replay_safety}_test.go`。真实入口修改 `gateway/cursor/internal/externalapi/handler.go`，新增 `handler_routing_test.go`。

**步骤 1　先让 HTTP 级用例暴露同一适配器的 Key 丢失。**

- 用 `httptest` 调正常 Chat handler，给一条公开模型建一个适配器和两个合成 Key。首个被尝试的 Key 在写任何响应内容前返回 503，另一把返回一段 `ok`。设置均衡评分，允许一次故障切换。
- 上游 `84d292e`，Go 1.26.11，本机复测三轮，三轮结果一致。解析得到 `[a/A,a/B]`，评分后实际对象是 `[B,B]`，仅尝试 B，最终 503。两个适配器 ID 或关闭评分的对照均尝试 A、B 并成功。回取逻辑见 `router_policy.go:70`、`:93`。
- RED 命令从仓库根目录执行。断言必须检查上游收到的两种凭据、对外文本恰好一次和结果状态。只数候选数组长度会漏掉这次退化。

```bash
(cd gateway/cursor && go test ./internal/externalapi -run '^TestGatewayAdaptivePoolFailover$' -count=1 -v)
```

```go
if got := fixture.AttemptedSlotIDs(); !slices.Equal(got, []string{slotA, slotB}) {
    t.Fatalf("upstream attempts = %v, want both slots in order", got)
}
```

**步骤 2　给候选分配可稳定识别的本机凭据槽位。**

- 优先复用 CRS 已持久化的凭据引用。缺少引用的旧主、备用 Key，在凭据所属的配置记录中一次性分配与密钥值和数组下标无关的随机槽位 ID。去重后，同一凭据的槽位 ID 在编辑、重排、重启后保留。替换凭据或改变影响健康的连接配置时更新配置修订号，给上述操作分别加回归。展示层使用供应商 ID、公开模型 ID 和非敏感槽位引用，秘密只进入上游请求。
- `ResolveAdapterIndexes` 选定公开模型对应的授权组，过滤停用模型，展开并去重主、备用 Key。以 `(adapterID, slotID)` 标识一个候选，排序结果和已尝试集合均用该身份回取。不同请求在合格槽位间推进原子游标。同一请求在允许的失败条件及次数上限内选择尚未尝试的槽位。
- 价格和供应商额度取适配器快照。冷却、会话亲和与并发闸门保留上游的渠道凭据作用域。健康状态区分配置修订，旧请求成功时按版本清理。并发票据覆盖整段流，等待超时仅跳过繁忙槽位，取消或结束时释放。等分时沿用此次轮询后的配置次序。
- `RecentTTFTMS` 和近期成功率有真实观测才填入快照，价格未知保留未知。过滤耗尽额度与冷却候选，在允许共享的同一公开模型组内排序，保留显式配置的候选范围。
- CRS 的 Cursor 网关面板提供路由策略表单与“预览候选”。通过管理令牌调用 `POST /admin/v1/routes/preview`，沿用源 `internal/client/control_center.go:160` 的预览语义，输出候选的非敏感 ID、资格、分数及原因。连续两次预览不消耗轮换游标、不发供应商请求。用户确认后把策略随 Task 7 的配置修订发布。用 `GET /admin/v1/routes/decisions` 分页查看实际决策，CRS 用请求 ID 跳到 Task 10 的诊断。

**步骤 3　让 HTTP 层写出的结果决定可否重试。**

- 把原 `forward` 的单次发送交给调度器。提交响应前检查错误类别、回放安全性、取消、`Retry-After` 及尝试预算，避免适配器与调度器各自重复重试。原始状态和响应体留到成功提交或最终失败。输出任何客户端可见事件，或开始写响应后即关闭整次重发，包括文本、推理、工具参数和用量。
- 未输出且可重放的 503 可以尝试下一候选，已输出后断流只返回当次中断。无回放保证的有状态请求和用户取消直接结束。每个逻辑请求只结算一次，记录供应商/槽位引用、尝试次数、耗时、终态和可取得的用量。路由决策通过事件回调交给 Task 10 的统计接口。
- 增加对照，包括同一适配器的多个 Key 跨请求轮询、同一请求两槽位故障切换、不同适配器、评分关闭、额度用尽、限次、排队取消、并发旧成功与新冷却。把上游 `TestRouterStreamEnabledPolicyFailoversBeforeOutput` 与 `TestRouterStreamEnabledPolicyStopsAfterObservableOutput` 的断言也放到真实 HTTP/SSE 边界。决策、HTTP 响应和日志不含主、备用 Key 原文。

**步骤 4　GREEN、并发校验与提交。**

```bash
(cd gateway/cursor && go test -race ./internal/config ./internal/routing ./internal/model ./internal/externalapi -count=1)
(cd gateway/cursor && go test ./internal/externalapi -run '^TestGatewayAdaptivePoolFailover$' -count=10)
routing_files=(gateway/cursor/internal/config/{resolver,key_slots,api_key_pool_test}.go gateway/cursor/internal/routing/{engine,usage,metrics_snapshot,engine_test,usage_test}.go)
routing_files+=(gateway/cursor/internal/model/{router,router_policy,health,key_lane,session_affinity,retry,replay_safety,stream_reconnect,router_policy_test,router_health_test,key_lane_test,session_affinity_test,router_affinity_stream_test,retry_policy_test,replay_safety_test}.go gateway/cursor/internal/externalapi/{handler,handler_routing_test}.go)
routing_files+=(gateway/cursor/internal/admin/routes.go gateway/cursor/internal/admin/routes_test.go src/components/cursor/CursorGatewayPanel.tsx tests/components/CursorGatewayPanel.test.tsx src/lib/api/cursorGateway.ts src-tauri/src/services/cursor_gateway.rs src-tauri/src/commands/cursor.rs THIRD_PARTY_NOTICES.md)
git add -- "${routing_files[@]}"
git diff --cached --check -- "${routing_files[@]}"
git commit --only -m "feat(cursor): route gateway requests across eligible provider keys" -- "${routing_files[@]}"
```

### Task 9 · 用公开 Chat 接口调用四类供应商协议

沿用前文网关的 base URL。公开 Chat 请求可选 OpenAI Chat Completions、OpenAI Responses、Anthropic Messages 或 Gemini Native 模型。原 Chat 对 Chat、Responses 对 Responses、Messages 对 Messages 的调用仍透传原协议。跨协议转换属于 CRS 的 Chat 入口，本节用真实 handler 的 HTTP 对照验证。

**文件与移植来源**

- 目标 `gateway/cursor/internal/externalapi/{handler,chat,handler_protocol_test}.go`。从 `internal/backend/externalapi/{handler,handler_test}.go` 保留 `validateProtocol`、`rewriteBody`、请求头过滤、状态及原生 SSE 转发。沿用 `internal/modelchannel/{protocol,transport,auth}.go` 的协议和 URL 判定，其中 Gemini 区分流式和非流式调用。
- 目标 `gateway/cursor/internal/model/{wire,content_parts,tool_call_id,tool_schema_normalize,provider_compatibility,request_override,http_error,stream_idle}.go`。普通供应商来源为 `internal/backend/agent/model/{types,content_parts,protocol_transform,tool_call_id,tool_schema_normalize,provider_compatibility,request_override,http_error,stream_idle}.go`。按公开消息、内容块、工具数据、终态和用量取符号，连接生命周期复用 Task 8。
- 同目录 OpenAI 源 `{openai,openai_request,openai_stream_chat,openai_stream_chat_compat,openai_stream_responses}.go`，目标同名。保留 `buildOpenAIResponsesBodyMap`、消息/工具转换和终态识别。Chat 同协议优先用原生 passthrough。
- 同目录 Anthropic 源 `{anthropic,anthropic_request,anthropic_stream}.go`，目标同名。保留 `normalizeAnthropicProviderMessages`、兼容鉴权、工具调用关联、cache breakpoints、`message_delta/message_stop` 与 refusal 处理。
- 同目录 Gemini 源 `gemini.go`，目标同名。保留 `geminiRequestBody`、`geminiMessagePartsWithProviderCallIDs`、`streamGeminiEvents` 和 `geminiFinishReason`，涵盖文本、图片、函数数据和零用量的在场标识。
- 移植普通供应商测试 `{openai_body_equiv,openai_parallel_tool_calls,openai_reasoning_summary,openai_reasoning_tokens,openai_responses_terminal,openai_tool_args,openai_tool_schema,anthropic_refusal,anthropic_stream,anthropic,gemini_stream,gemini_tool_args,transport_integration,provider_compatibility,request_override}_test.go`。每个供应商的转换结果统一由 `handler_protocol_test.go` 从公开 Chat 调用验证。
- 源事件模型中的生成消息类型、内部工具执行对象、任务进度和本机文件工件，分别在复制后改用公开的 JSON 内容块、函数调用 ID/名称/参数分片、协议终态和调用方提交的图片数据。工具定义、调用、结果均按消息数据传递。工具的实际执行归调用方。

**步骤 1　写 RED 协议矩阵。**

- 测试使用固定的网关模型目录、四个内存或 loopback 假上游，分别记录方法、路径、鉴权与请求体。每行同时验证 `stream=false` 的 Chat JSON 和 `stream=true` 的 Chat SSE。保留原生三条入口对供应商扩展字段和状态码的断言。RED 应在跨协议行观察到缺少模型或协议错配，原生三条对照应通过。

| 入站与目标 | 预期上游 | 对外验收 |
| --- | --- | --- |
| Chat → Chat | 原生 Chat Completions，保留请求体扩展 | 原始 JSON/SSE 含工具、图片、usage、`[DONE]` |
| Chat → Responses | `input`、函数定义、输出上限 | 文本和并行工具增量有正确索引，完整终态后结束 |
| Chat → Messages | system、消息内容块、`tool_use/tool_result` | 首条与后续 usage 按协议合并，同一调用 ID 往返 |
| Chat → Gemini | `contents`、function declarations、inlineData | 保留函数 ID，归并 usageMetadata，截断 EOF 显示中断 |
| Responses → Responses、Messages → Messages | 同协议原生路径 | 原扩展字段、流、错误正文及状态通过。Responses → 仅 Chat 模型继续返回 400，上游零调用 |

```bash
(cd gateway/cursor && go test ./internal/externalapi -run '^TestGateway(ChatProtocolMatrix|NativePassthrough)$' -count=1 -v)
```

**步骤 2　先选供应商协议，再编码输出。**

- 公开模型列表纳入能通过 Chat 入口服务的已启用第三方通道，包括 Gemini。模型别名解析到已授权的具体供应商模型。按入站和通道协议选择原生转发或 Chat 转换，两者均经过 Task 8 的同一调度、输出提交与统计入口。
- 对需要转换协议的 Chat 请求解码公开字段，保留角色、系统消息、文本/图片顺序、工具定义、`tool_choice`、工具响应、采样参数和输出限制。将有对应语义的字段映射到供应商原生表示，无法表达的请求选项返回具名参数错误。原生转发仍保留任意兼容扩展及供应商返回内容。
- 将收到的普通文本、协议支持的 reasoning、并行工具调用及结果 ID、标准终态、缓存/推理用量投影回 Chat。非流式调用返回 `chat.completion`，流式按调用 ID 和索引增量生成 `chat.completion.chunk`，处理 `stream_options.include_usage`，只在正常完成时输出一次 `[DONE]`。
- 验证首个可见输出后供应商出错或 EOF 时只有一次上游尝试，拒绝或截断的终态不产生已完成的工具调用。验证 ID 与函数参数能经过下一轮工具结果回送，缓存命中和 reasoning tokens 与供应商给出的实际用量一致，未知与显式零值保持区分。
- 使用同协议透传和跨协议各自的合成图片样例。只消费调用方提交的公开图片数据或目标协议能原生表达的 URL，网关只处理来源明确的公开图片内容，不从服务器本地文件取图。通过编译依赖核查普通供应商适配器只依赖网关公共模型及传输层。

**步骤 3　GREEN 与提交。**

```bash
(cd gateway/cursor && go test -race ./internal/modelchannel ./internal/model ./internal/externalapi -count=1)
(cd gateway/cursor && go test ./internal/externalapi -run '^TestGateway(ChatProtocolMatrix|NativePassthrough)$' -count=3)
(cd gateway/cursor && go list -deps ./internal/model ./internal/externalapi)
protocol_files=(gateway/cursor/internal/externalapi/{handler,chat,handler_protocol_test}.go gateway/cursor/internal/model/{wire,content_parts,tool_call_id,tool_schema_normalize,provider_compatibility,request_override,http_error,stream_idle}.go)
protocol_files+=(gateway/cursor/internal/model/{openai,openai_request,openai_stream_chat,openai_stream_chat_compat,openai_stream_responses,anthropic,anthropic_request,anthropic_stream,gemini}.go)
protocol_files+=(gateway/cursor/internal/model/{openai_body_equiv,openai_parallel_tool_calls,openai_reasoning_summary,openai_reasoning_tokens,openai_responses_terminal,openai_tool_args,openai_tool_schema,anthropic_refusal,anthropic_stream,anthropic,gemini_stream,gemini_tool_args,transport_integration,provider_compatibility,request_override}_test.go)
git add -- "${protocol_files[@]}"
git diff --cached --check -- "${protocol_files[@]}"
git commit --only -m "feat(cursor): adapt public chat requests to supported provider protocols" -- "${protocol_files[@]}"
```

### Task 10 · 网关观测、余额、用量和诊断导出

**复制**　沿用 Task 1 的 `gateway/cursor/internal/historymetrics/`、`internal/routing/usage.go`。对接源 `internal/backend/server/config/routing_metrics.go` 与 `routing_metrics_test.go`、`internal/client/routing_metrics.go` 和 `routing_metrics_test.go`。如要展示源项目支持的余额，复制 `internal/client/provider_balance.go`、所支持供应商的 `provider_balance_*` 实现和原用例到 `gateway/cursor/internal/observations/balance/`，列入 `THIRD_PARTY_NOTICES.md`。

**新建**　`gateway/cursor/internal/observations/store.go`、`store_test.go`、`http_test.go`、`src/components/cursor/CursorUsageSource.tsx`、`tests/components/CursorUsageSource.test.tsx`。**修改**　`gateway/cursor/internal/server/http.go`、`src-tauri/src/services/cursor_gateway.rs`、`src-tauri/src/commands/cursor.rs`、`src/lib/api/cursorGateway.ts`、`src/components/usage/UsagePage.tsx`。使用 CRS 已有 `UsageDashboard.tsx`／`RequestLogTable.tsx` 及 `RequestDetailPanel.tsx` 的布局、筛选和字段展示。

1. 先写 `TestUsageObservedAtHTTPEntry`。合成上游 A 在首段前失败，B 发送一段文本、输入 4、输出 2 和终态。同一请求的诊断显示两次尝试，一次逻辑请求成功，总输入 4、输出 2。另一请求已输出部分文本再断线，上游只调用一次，状态为流中断。运行 `(cd gateway/cursor && go test ./internal/observations -run TestUsageObservedAtHTTPEntry -count=1)`，预期缺少真实入口和终结事件关联。
2. 每次入站生成网关请求 ID，按 attempt 写元数据，用 `(request_id, attempt_index, event_kind)` 唯一约束防止重复聚合。记录各尝试已报告的供应商用量，一次逻辑终态，复用 `FilterProviderEvents` 和 `SummarizeEvents` 的 provider_call/turn_finalized 区别。GET 分页采用能区分同时到达请求的游标。只有协议提供可验证的会话 ID 才以持久化密钥计算带域隔离的 HMAC 并归组。其余显示“未提供会话标识”，始终可按请求查看。
3. 对流增量/终态累积用量分别测试，最终供应商未回报、显式 0、未知价格、有价与缓存读取/写入各有样本。将真实 TTFT、成功比例、支持的余额窗口接入评分。原 `routing_metrics.go` 能提供价格与余额，延迟/成功率需要在新入口实际采样。数据缺失仍用上游未知值规则。客户端直连和无网关样本分别展示“CRS 未观测到此请求”和“此网关尚无请求记录”。
4. 日志、SQLite、导出及管理 API 只允许约定的元数据字段。会话正文、提示、模型输出、工具参数、请求头和供应商原始错误不进入存储或导出。将供应商错误映射为稳定错误码，在 UI 展示可行动的脱敏原因。新增下列输入组合，用同一合成哨兵检查持久化文件、响应及导出的 JSON 行。

```json
{"fixtures":[
  {"case":"known_usage","input":4,"output":2,"currency":"USD"},
  {"case":"reported_zero","input":0,"output":0},
  {"case":"missing_usage","input":null,"output":null},
  {"case":"body_and_header_marker","marker":"TEST_ONLY_PRIVATE_CONTENT"}
]}
```

5. `GET /admin/v1/requests` 用于分页列表与元数据导出，`GET /admin/v1/usage` 返回相同筛选条件的聚合。切换网关 ID 或直连时清空对应缓存。重试分页不重复，总数与首次响应一致。余额查询只向显式配置且实际支持的供应商发起。表格支持确认来源、无用量状态和估算费用，导出用同一白名单。执行 `pnpm exec vitest run tests/components/CursorUsageSource.test.tsx`、`(cd gateway/cursor && go test -race ./internal/observations ./internal/historymetrics ./internal/routing)` 和 `cargo test --manifest-path src-tauri/Cargo.toml cursor_gateway`，预期均通过。
6. 执行 `git add gateway/cursor/internal/observations gateway/cursor/internal/server/http.go src-tauri/src/services/cursor_gateway.rs src-tauri/src/commands/cursor.rs src/lib/api/cursorGateway.ts src/components/cursor/CursorUsageSource.tsx src/components/usage/UsagePage.tsx tests/components/CursorUsageSource.test.tsx THIRD_PARTY_NOTICES.md && git commit -m "feat(cursor): show observed gateway usage and diagnostics"`。同一提交中暂存本任务确实使用的供应商余额实现与测试。

### Task 11 · 桌面打包、个人 HTTPS 部署和真实验收

**新建**　`scripts/packages/prepare_cursor_byok.py`、`gateway/cursor/Dockerfile`、`deploy/cursor-gateway/compose.yaml`、`deploy/cursor-gateway/Caddyfile`、`deploy/cursor-gateway/README.md`、`gateway/cursor/tests/compose_https_smoke.py`、`.github/workflows/cursor-gateway.yml`。**修改**　`src-tauri/tauri.conf.json`、`src-tauri/tauri.windows.conf.json`、`src-tauri/tauri.macos.conf.json`、`scripts/packages/{windows.ps1,linux.sh,macos.sh,verify.py}`、`.github/workflows/cr-switch-packages.yml`。Windows WiX/NSIS 资源入口是 `src-tauri/wix/gateway.wxs` 与 `gateway.nsh`。现有 `scripts/packages/prepare_gateway.py` 提供 CR-Code 二进制，使用独立的 `cursor-byok` 资源目录与校验。

1. 先为制品检查写用例，断言每款包内有对应架构的 `crs-cursor`、第三方声明，并能在无网无 Go 环境执行 `crs-cursor version` 和一份合成档案的预览。跑现有打包检查，预期缺少上述资源。桌面捆绑的一次性命令通过 stdin 接收由 Rust 后端解析的输入，stdout 只返回约定 JSON，设置超时/取消，处理崩溃和截断输出。日常用户无需安装 Go。
2. 同一 Go 模块构建自部署程序和本机工具。指定工具链版本并支持现有 Windows/Linux x86_64、ARM64 和 macOS Intel/Apple Silicon。macOS universal 应含两个切片且在签名之前加入资源。Windows MSI、自定义安装目录、Portable ZIP。Linux DEB、RPM、AppImage 等现有制品按其实际清单检验。命名与文件校验避免撞到现有 CR-Code。
3. 容器使用模块锁定的 Go 工具链，纯 Go SQLite，最终镜像带 CA 根、网关程序和来自仓库根同一份第三方声明。Caddy 提供用户域名 HTTPS，在 Compose 私有网络访问 `gateway:8080`。网关容器的启动参数显式指定 `serve --listen 0.0.0.0:8080`，该容器不映射宿主端口。只有 Caddy 对外开放 HTTP/HTTPS，相当于直装时用户自己配置的 HTTPS 反代。可达的运维地址和令牌文件由用户在自己机器初始化，在手册说明域名、数据目录、令牌轮换、主密钥恢复和服务停止/升级。以下为容器构建与部署样例验证，不向任何真实环境发布。

```bash
(cd gateway/cursor && go test -race ./... && go vet ./... && go build -o /tmp/crs-cursor-check ./cmd/crs-cursor)
docker build -f gateway/cursor/Dockerfile -t crs-cursor-gateway:local .
CRS_GATEWAY_DOMAIN=gateway.example.test docker compose -f deploy/cursor-gateway/compose.yaml config --quiet
python3 gateway/cursor/tests/compose_https_smoke.py
pnpm typecheck
pnpm exec vitest run tests/config/appSpecs.test.ts tests/components/CloudRelayPage.test.tsx
pnpm build:renderer
cargo fmt --manifest-path src-tauri/Cargo.toml -- --check
cargo nextest run --manifest-path src-tauri/Cargo.toml -E 'test(cursor)'
```

4. 烟测用临时 Compose project、本机测试域名、Caddy 内部 CA 与合成令牌启动两个容器。仅测试客户端信任临时 CA，经真实 HTTPS 和聊天令牌访问 `/v1/models` 得到 200，错误令牌得到 401，聊天令牌访问管理端得到拒绝。最后清理本次测试的临时 project 和卷。新 workflow 对模块、部署、署名或打包工具改动触发 test/vet/build、合成 HTTPS 端到端测试及容器烟测。`.github/workflows/cr-switch-packages.yml` 覆盖桌面现有架构。用户帮助链接接到 Cursor 的配置、连接测试、导入、发布及诊断错误处。`docs/user-manual/{zh,en,ja}/README.md` 链接对应手册中的 Cursor 使用页，新建 `docs/user-manual/{zh,en,ja}/2-providers/2.7-cursor.md`。功能字符串随 `src/i18n/locales/{de,en,ja,ko,ru,tr,zh-TW,zh}.json` 补齐。顶层 README 如改动则运行 `pnpm exec vitest run tests/config/readmeParity.test.ts`。
5. 从安装包在真实 Cursor 使用公开 Models 设置。先做 M1 的 CloudRelay 和手填卡各一轮，然后做 M2 个人网关。每轮选具体模型、用一次性无敏感内容的测试标记发起新聊天、看到预期答复、核对目标模型和请求归属。M2 的证据为时间窗、脱敏 request ID、模型、终态及网关可得用量。M1 以供应商侧可控记录或可信用量明细核对，CRS 显示直连未观测。不可将 Postman、curl、Vitest、截图中的模型列表或包内二进制检查计成真实聊天。
6. 验收表分别记宿主 OS、架构、Cursor 版本、卡类型、直连/网关、选中的模型及结果。已有 Windows 3.29.15 与 WSL/Linux 3.28.7 只说明存在安装实例。WSL 这次验收应注明 WSLg，普通 Linux 和 macOS 需各自样本。缺少可达 HTTPS 站点、可用测试凭据或实机时明确该行“未实测”和缺项。实现、打包和真实聊天的状态独立登记。闭源客户端设置、GUI 的复制动作和测试凭据以用户授权的临时测试环境操作。
7. 执行 `git add scripts/packages/prepare_cursor_byok.py scripts/packages/windows.ps1 scripts/packages/linux.sh scripts/packages/macos.sh scripts/packages/verify.py src-tauri/tauri.conf.json src-tauri/tauri.windows.conf.json src-tauri/tauri.macos.conf.json src-tauri/wix/gateway.wxs src-tauri/wix/gateway.nsh gateway/cursor/Dockerfile gateway/cursor/tests/compose_https_smoke.py deploy/cursor-gateway .github/workflows/cursor-gateway.yml .github/workflows/cr-switch-packages.yml docs/user-manual && git commit -m "build(cursor): package desktop tools and document HTTPS gateway"`。帮助按钮、翻译和测试按对应任务的实际文件单独暂存。

## 与上游的逐项差异和交接条件

| 差异 | 实施后应能给出的证据 |
| --- | --- |
| Go/Wails/Vue 桌面环境适配到 Tauri/Rust/React | 精确列出复制的 Go 包、前端纯逻辑和测试。UI 渲染与宿主 IPC 在 CRS 中适配。控制台或公开 HTTPS 接口与原 Wails 宿主职责对应 |
| 本机标准 API 接入远端个人网关 | `internal/backend/externalapi/handler.go` 原来只在本机按匹配协议转发一次。单请求切换、跨协议桥接和用量记录要通过本仓库真实 HTTP 测试。CRS 旧的 Codex `/v1/chat/completions` 按其原 AppType 选卡 |
| 候选身份修正 | 固定源的同适配器、两个合成 Key、评分开启时，初始 `[A,B]` 被映射为 `[B,B]`，第一把实际被选的 B 返回 503 后只有一次 dispatch。重复三轮结果一致。两个不同适配器 ID 与关闭评分的对照均成功切换。将“候选槽位”和“模型/供应商统计 ID”各自用于正确边界，保留历史评分与流式行为 |
| 配置档案上的 CRS Key 显式绑定 | 原 `configprofile/store.go:568` 要求本地同 ID 且已有凭据。记录源适配器 ID 与选中 CRS 卡的映射。无绑定、冲突和不支持的域都有可见预览。应用仅保存草稿。发布操作由用户另行发起 |
| 采集与展示 | 源本机标准 API 没有完整写入请求观测。网关在实际出站调用和真实终态采集，CRS 用量数据标明来源，原价格/缓存聚合规则继续有对照测试 |
| 原助手的桌面代理壳、私有会话与专用登录工具 | 官方 Models 配置与用户自管网关是确认的接入路径。下游工具调用只以协议数据转发，网关不执行 Cursor 的工具。Tab、Explorer／视觉委派和 Multitask 的接入与实机条件记录在能力表 |

在实施结束时对每个移植路径从固定提交读取原文件，列出原路径、目标路径、源码 blob ID、实际差异原因及保留的用例。先比对原样复制，再比对名称、宿主接口变更、已证实的缺陷修正。执行 `git diff --check`、逐包 Go 测试和相应 Rust/前端回归，检查用户可见源品牌仅出现在署名、真实 Cursor 产品名称、外部协议或导入格式。技术文档中的历史出处以单独的对照记录保留。代码执行完成后再将两段真实聊天的版本与样本登记到验收表。
