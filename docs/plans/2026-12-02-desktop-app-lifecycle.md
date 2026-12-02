# Claude Desktop、ChatGPT Desktop 安装与双区域镜像 Implementation Plan

> **For Claude:** REQUIRED SUB-SKILL: Use superpowers:executing-plans to implement this plan task-by-task.

**Goal:** 在 CR-Switch 的「应用」页完成两款桌面应用的安装与逐项更新，让所有支持的应用安装文件通过海外 R2 或国内 S3 镜像交付，包括 Windows 商店身份的离线系统包。

**Architecture:** 厂商或获准的离线发布渠道提供原始文件，同步器校验内容并将相同字节写入两个存储端，Worker 按请求地区选择下载地址。Tauri 后端识别真实本机安装、固定目标版本并重新核验厂商签名，然后调用系统安装机制。React 显示后端操作状态和重新探测出的版本。

**Tech Stack:** Rust、Tauri 2、React 18、TypeScript、TanStack Query、Vitest、Cloudflare Workers/R2、S3 Signature V4、GitHub Actions、Python、Sparkle、MSIX/AppX、APT/dpkg。

---

在 `.worktrees/desktop-app-lifecycle` 的 `cr/desktop-app-lifecycle` 分支执行，起点为 `ed110f13`。每项先写失败用例，运行并确认预期失败，随后实现，再运行同一用例和紧邻的回归组。使用 @superpowers:test-driven-development、@superpowers:verification-before-completion。正式安装验收使用可恢复的目标系统。运行时弹窗与已有「应用」页风格一致。[产品设计与范围](./2026-12-02-desktop-app-lifecycle-design.md)

## 开工数据

| 内容         | 执行时使用的依据                                                                                                                                                                          |
| ------------ | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| 下载地址归属 | 运营方控制的分流域名、全球 R2 域名、国内 S3 endpoint 及桶。自有资源或取得接入授权的合作资源均可。仓库里保留占位配置示例，开发用回环测试服务器                                             |
| 平台安装身份 | Claude 的 macOS bundle ID、官网 MSIX、Store MSIX 和 DEB，ChatGPT 的 macOS bundle、Windows 稳定版系统包和 DEB。精确值见设计表，两个桌面 ID 可独立于供应商 `AppType`                        |
| 上游参考     | `Wangnov/claude-app-mirror@49c06a10`，`Wangnov/Codex-App-Manager@81347979`（发布标签 `v0.5.20`），`Wangnov/agents-mirror-kit@824b5f5b`。涉及复制的源码随附相应完整许可证及版权声明        |
| 起点         | `AppsPage.tsx:229` 当前用配置状态推断 Claude 是否安装。`codex_config.rs:1615` 认识两个 macOS 文件名，`codex_desktop_cli_versions` 返回内置 CLI 版本。「应用」页刷新、分组与重挂载已有测试 |
| 交付界线     | 编写计划、代码、离线测试及一次性系统验收可使用临时资源。向公众提供镜像还需要实际获准的下载节点及可公开分发的厂商包。未取得同包族离线文件的渠道显示可诊断状态，验收表保留未通过项          |

### Task 1: 固定发布清单与桌面应用身份

新增 `src-tauri/src/services/desktop_apps/{mod.rs,catalog.rs,tests.rs}`、`infra/desktop-mirror/fixtures/catalog-v1.json`。修改 `src-tauri/src/services/mod.rs`。生产版通过编译配置取得运营方的 HTTPS 基址与允许的存储域名。测试用本地注入值。

1. 在 `tests.rs` 写 `parses_catalog_for_native_arch`、`rejects_digest_length_and_cross_family_assets`、`does_not_downgrade_newer_local_build`。各平台版本使用自己的比较规则。Windows 用四段整数元组，macOS ChatGPT 用数字 build，Debian 用 dpkg 版本语义。捕捉 `26.9 > 26.10` 的字符串排序错误和官网 `6.28899.6` 与 MSIX `6.28899.6.0` 的等价情况。
2. 运行 `cargo test --manifest-path src-tauri/Cargo.toml --lib desktop_apps::`。先验证编译器报告缺少目录/类型或用例命中错误行为。
3. 用如下数据契约接上共享 fixture。一个清单只覆盖一种平台、架构和发行渠道。`artifacts` 的 `role` 可为 `full`、`delta`、`appcast`、`signed-release`、`package-index`、`dependency` 或 `license`。差量必须带 `fromBuild` 及原厂签名。依赖与许可的可见性跟随发布范围。示例中的摘要仅用于测试，正式同步器实际计算所有摘要。

```json
{
  "schemaVersion": 1,
  "product": "chatgpt-desktop",
  "platform": "macos",
  "arch": "arm64",
  "channel": "stable",
  "identity": "com.openai.codex",
  "version": "26.1123.91003",
  "build": "32706",
  "minimumOs": "13.0",
  "artifacts": [
    {
      "role": "full",
      "filename": "ChatGPT-darwin-arm64.zip",
      "sha256": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
      "size": 17,
      "signature": "fixture-signature"
    }
  ]
}
```

4. 由后端构造 `/v1/catalog/{product}/{platform}/{arch}/{channel}` 和 `/v1/objects/{sha256}`。校验 schema、渠道、产品身份、允许的架构、长度、摘要以及角色组合。对缺包、未发布、网络不可用分别返回状态，保留已探测的本地版本。前端只提交枚举、已探测的安装 ID 和行动意图。
5. 重跑步骤 2，预期 fixture 正确解析，错误身份与损坏字段被拒绝。提交 `git add infra/desktop-mirror/fixtures src-tauri/src/services && git commit -m "feat(desktop): define app identities and mirror catalog"`。

### Task 2: 从已获准的上游收集同版本发布物

**实施分支取决于资源提供方。** 自营或与合作方共建时，执行本任务的同步器和 Task 3 的 Worker。若已有服务获准接入且覆盖全部文件，两项换成 `src-tauri/src/services/desktop_apps/catalog/partner.rs` 和 `src-tauri/tests/fixtures/desktop_apps/partner/` 的目录适配与地区验证。先用该服务实际发布的 Claude manifest、Sparkle appcast 和 Windows/Linux 包集合写失败用例，再实现 Task 1 的统一快照。核对授权 URL、两架构和原厂签名，拒绝旧的 latest 别名返回新摘要。运行 `cargo test --manifest-path src-tauri/Cargo.toml --lib desktop_apps::catalog::partner`。完成真实国内及海外验收后，记录可用渠道。资源方尚未选定时，可用本地 fixture 验证协议与两种落点。

新增 `infra/desktop-mirror/sync/{sources.py,publish.py,test_publish.py}`、`infra/desktop-mirror/sync/requirements.txt`、`infra/desktop-mirror/README.md` 和 `.github/workflows/desktop-app-mirror.yml`。从仓库根运行以下命令。已有 `.github/workflows/sync-r2.yml:45` 面向 `farion1231/cc-switch` 本体，fork 的策略测试约束该继承工作流。

1. 写两个内存对象存储和含两个连续版本的测试源。用例覆盖国内上传失败、同步进程中断、摘要不一致、同版本重构与两个任务竞争推进指针。运行 `python3 -m unittest discover -s infra/desktop-mirror/sync -p 'test_*.py' -v`，初次应报告发布函数缺失。
2. 依渠道准备候选发布。Anthropic 官网 DMG/MSIX 读取 `https://api.anthropic.com/api/desktop/{platform}/{arch}/{format}/latest/redirect` 的实际重定向（示例 `darwin/universal/dmg`、`win32/arm64/msix`）。ChatGPT macOS 分别读 OpenAI 的 `appcast.xml` 和 `appcast-x64.xml`，复制完整 ZIP 与各条适用 delta 的原字节、长度、签名和 `deltaFrom`。Linux 保存厂商已签名的 InRelease、对应架构原始 Packages 索引和 DEB。Windows 离线渠道按 Windows 任务接入已获准的包、必要依赖和许可证。各平台独立推进，使用能真正提供并核验的版本。
3. 实现以下发布顺序。`ensure_verified` 对已有不可变对象也核对长度与内容校验，支持分片上传和失败淘汰分片。可用平台提供且覆盖完整对象的 SHA-256 或下载回读验 SHA-256。multipart ETag 单独记录用于缓存。`publish_if_current` 用存储端的 ETag 条件写防止迟到任务覆盖较新指针，平台可比较版本再判断是否更新。清单序列化算法固定，分别校验两端的清单摘要。

```python
def publish_release(candidate, global_store, mainland_store, catalog):
    catalog.require_distribution_rights(candidate.artifacts, catalog.audience)
    previous = catalog.current(candidate.channel_key)
    if previous and candidate.is_older_than(previous):
        return previous
    for artifact in candidate.artifacts:
        key = f"objects/sha256/{artifact.sha256}"
        global_store.ensure_verified(key, artifact)
        mainland_store.ensure_verified(key, artifact)
    snapshot = candidate.serialize_and_hash()
    for store in (global_store, mainland_store):
        store.ensure_verified(f"snapshots/{snapshot.sha256}.json", snapshot)
    return catalog.publish_if_current(candidate.channel_key, previous, snapshot)
```

4. 支持定时发现、手动指定渠道、dry-run 和重试同一候选。在第一次写对象前核对整批材料的受众。用组织专用 license fixture 验证公共部署的两端均为零写入，公共目录无该条目。受限材料使用相应组织独立的私有部署。调度在 CloudRelay fork 自己的工作流中运作。CI 写入令牌与下载 Worker 只读权限分别保存。公开日志只包含产品、平台、版本、长度、摘要和节点名。国内对象缺失时，当前完整发布继续对外服务。暂缺生产资源时仅运行 dry-run 与 fixture。
5. 重跑步骤 1，预期中断和竞争不会暴露缺件的新版本。提交 `git add infra/desktop-mirror/sync infra/desktop-mirror/README.md .github/workflows/desktop-app-mirror.yml && git commit -m "feat(mirror): publish verified desktop assets to both regions"`。[Claude 版本发现](https://github.com/Wangnov/claude-app-mirror/blob/49c06a1088a2194c49335b3f8df791f387e34a96/scripts/probe-release.sh#L322-L360) · [原项目的同步顺序](https://github.com/Wangnov/codex-app-mirror/blob/8d5aa6a55a881ae8549a958b07f9586bc8aa2765/cloudflare/secondary-sync/README.md#L7-L23)

### Task 3: 实现 Worker 地域选路与国内可达性验证

新增 `infra/desktop-mirror/worker/{src/index.js,test/router.test.mjs,wrangler.example.jsonc}`，更新 `infra/desktop-mirror/README.md`。使用现成 Web Crypto 的 SigV4 实现或固定版本的签名库。复用 MIT 代码时在 `infra/desktop-mirror/LICENSES/agents-mirror-kit.txt` 保留完整许可证。

1. 将 `{country, regionOverride, getSnapshot, signMainland, globalOrigin}` 注入纯路由函数，生产入口从 Worker 绑定构造参数。用 `node --test infra/desktop-mirror/worker/test/router.test.mjs` 写并运行 CN、海外、国家缺失、GET/HEAD、无效路径、签名失败及同摘要 R2 备用路径用例。大陆显式选择 `?region=global` 但 R2 未经大陆验证时应返回 503，响应不含 Location。预期初次找不到入口。
2. 对 `/v1/catalog/...` 按已发布指针返回快照，支持 ETag 条件读取。`/v1/objects/...` 仅接收已公开列入快照的不可变摘要。落地地址由后端参数构造，保持文件原字节和续传语义。客户提交的 URL、主机和任意 bucket key 均无法加入路由。签名 URL 含有效期和固定对象，签名方法与实际 GET/HEAD 相同。示例展示对象选路核心。

```javascript
export async function objectRedirect(request, target, services) {
  const key = "objects/sha256/" + target.sha256;
  const forceGlobal =
    new URL(request.url).searchParams.get("region") === "global";
  const country = request.cf?.country;
  const mainland = country === "CN";
  const unknown = !country || country === "XX" || country === "T1";
  const preferMainland =
    mainland || (unknown && !services.globalReachableFromMainland);
  let url = new URL(key, services.globalOrigin);
  let servedByMainland = false;
  if (preferMainland && !forceGlobal) {
    try {
      url = await services.signMainland(key, request.method);
      servedByMainland = true;
    } catch {
      // A signing failure can use the verified global route below.
    }
  }
  if (
    (mainland || unknown) &&
    !servedByMainland &&
    !services.globalReachableFromMainland
  ) {
    return new Response(null, {
      status: 503,
      headers: { "Retry-After": "60" },
    });
  }
  return new Response(null, {
    status: 307,
    headers: { Location: url.toString(), "Cache-Control": "private, no-store" },
  });
}
```

3. 生产请求取 `request.cf.country`。用测试注入模拟 CN，只在真实大陆出口测试通过后启用「大陆请求回退 R2」。全球 R2 origin 使用本项目批准的独立域名或私有桶受控读入口，避免 Worker 转回自身。区域重定向响应不共享缓存。不可变文件可长缓存。若地区线路异常，UI 通过同摘要的备用路由恢复。
4. 用本地 S3 兼容测试服务检查签名 GET、HEAD、带 Range 的 GET、过期重签及大包断线恢复。完整过期 URL 从诊断记录中清除。重跑 `node --test infra/desktop-mirror/worker/test/router.test.mjs`，预期两地区落点、方法、长度和路径断言通过。
5. 提交 `git add infra/desktop-mirror && git commit -m "feat(mirror): route verified desktop downloads by region"`。[Cloudflare 请求地区](https://developers.cloudflare.com/workers/runtime-apis/request/#incomingrequestcfproperties) · [R2 读取和 Range](https://developers.cloudflare.com/r2/api/workers/workers-api-reference/) · [上游实现和可复用签名逻辑](https://github.com/Wangnov/agents-mirror-kit/blob/824b5f5bf687945ba5871d3394a97990ead3e5d4/workers/download-router/src/index.js#L77-L123)

### Task 4: 下载固定快照中的文件并续传

新增 `src-tauri/src/services/desktop_apps/{download.rs,download_tests.rs}`，依赖变动写入 `src-tauri/Cargo.toml` 和同目录的 `Cargo.lock`。使用项目已有的 `reqwest`、`sha2`、`tempfile` 和 `crate::proxy::http_client::no_redirect()`。

1. 本地启动两个 HTTP 测试服务，模拟大陆节点 302 后落地 404、半途断线、签名过期及 Range 行为。调用 `cargo test --manifest-path src-tauri/Cargo.toml --lib desktop_apps::download`，先确认下载器缺失。
2. 绑定 `(snapshot, sha256, size)`，在私有目录流式写 `.part`。仅允许项目配置内的 HTTPS 分流入口及授权存储域名，每次重定向重验主机和端口。用短连接超时和分块停滞超时，不用固定短下载总时长。根据声明大小、剩余磁盘空间和暂存开销预判容量。对超长响应立即停止。IPC 仅发送计数和阶段。
3. `206` 必须匹配已收起点与声明总长，`200` 重新开始写，`416` 且本地长度完整时先验摘要，错误长度则重新下载。请求过期先重新取得同一对象的地址。失败时最终回退同一镜像目录中已验证可达的 R2 路径。切换源复用合法 partial。同一版本名而摘要不同视作不同对象。最后对整个文件校验长度和 SHA-256 并由平台模块验厂商签名。HTTP 0 字节、未认证、权限取消及两端均不可达保持分别可诊断。
4. 重跑步骤 1，加测恶意 Location、错误 Range、同名换包和内存上限。确认临时文件清理与重试正确，再提交 `git add src-tauri/src/services/desktop_apps src-tauri/Cargo.toml src-tauri/Cargo.lock && git commit -m "feat(desktop): verify and resume mirror downloads"`。

### Task 5: 把系统操作接入 Tauri

新增 `src-tauri/src/services/desktop_apps/operations.rs`、`src-tauri/src/commands/desktop_apps.rs`。修改 `src-tauri/src/commands/mod.rs`、`src-tauri/src/lib.rs` 和 `src/lib/api/desktopApps.ts`。后端运行业务操作，前端订阅 `desktop-app-progress` 并通过状态接口恢复最近进度。

1. 使用假安装器和进程探测测试双击、旧窗口迟到消息、另一个产品并发检查、用户退出后继续、操作中应用重新打开、本机被其他 updater 改动、错误的系统包版本和退出码为零却没有安装。运行 `cargo test --manifest-path src-tauri/Cargo.toml --lib desktop_apps::operations`，预期状态机缺失。
2. 登记下面三个 IPC。开始时从后端重新获取本机安装实例和目标快照，为该产品及目标位置加锁。`start` 返回后台任务 ID。操作持有锁到实际系统任务结束，离开页面可恢复。等待退出期间持有已校验的文件，继续时复核原安装身份、版本、进程和暂存状态。安装后的本机身份和版本与预期一致才能完成。若同期厂商已升级到更高版本，单独报告检测结果。

```typescript
export type DesktopAppId = "claude-desktop" | "chatgpt-desktop";
export type DesktopAction = "install" | "update";
export type DesktopPhase =
  | "queued"
  | "downloading"
  | "verifying"
  | "awaitingExit"
  | "awaitingAuthorization"
  | "installing"
  | "rechecking"
  | "awaitingLogin"
  | "completed"
  | "cancelled"
  | "failed";

// ipc 输入。操作 ID 与安装实例 ID 均由后端生成。
interface StartDesktopAction {
  id: DesktopAppId;
  action: DesktopAction;
  installationId?: string;
}
```

| IPC                                                     | 行为                                                                                 |
| ------------------------------------------------------- | ------------------------------------------------------------------------------------ |
| `get_desktop_app_status(id, force)`                     | 返回操作系统能力、真实安装实例、可用清单或故障、当前操作。已装信息在网络失败时可展示 |
| `start_desktop_app_action(id, action, installationId?)` | 后端选择可信目标和固定快照。创建后台作业并返回 `operationId`                         |
| `continue_desktop_app_action(operationId)`              | 仅恢复正在等待用户退出的作业。仍在运行时继续停留在该状态                             |

3. macOS 提交前写恢复日志并 fsync，重启后依据阶段恢复上一份或确认新版本。Windows/Linux 重启时先读系统实际状态，对未完成系统事务提示重新检查。任何记录均不包含下载签名 URL 或令牌。
4. 重跑步骤 1。应用页前端接入后运行 `pnpm exec vitest run tests/lib/registeredCommands.test.ts` 检查可达性。提交 `git add src-tauri/src/services/desktop_apps src-tauri/src/commands src-tauri/src/lib.rs src/lib/api/desktopApps.ts && git commit -m "feat(desktop): coordinate installation and verify outcomes"`。

### Task 6: 在 macOS 识别应用、安装 Claude 并保护旧版本

前置条件是共用下载器能给出已校验的暂存文件、固定版本清单和取消状态。macOS 使用现有的两个产品标识。ChatGPT Desktop 和原 Codex App 共用一个安装项。

**改动范围**

- 创建 `src-tauri/src/services/desktop_apps/macos.rs`，单元测试放在文件内。
- 修改基础任务已创建的 `src-tauri/src/services/desktop_apps/mod.rs`，以 `#[cfg(target_os = "macos")]` 注册平台实现。
- 修改 `src-tauri/Cargo.toml`、`src-tauri/Cargo.lock`，创建 `src-tauri/resources/desktop-apps/Codex-App-Manager-LICENSE.txt`，复制固定提交的 MIT 全文。
- 在 macOS target 依赖中固定 `codex-mac-engine` 的 Git rev 为 `8134797936f76f59226c7f6144866353bd393769`，即上游 `v0.5.20`。只使用解析、验证和文件替换接口，下载走本项目的分发服务。记录解析后的版本到 Cargo.lock。[依赖](https://github.com/Wangnov/Codex-App-Manager/blob/8134797936f76f59226c7f6144866353bd393769/crates/codex-mac-engine/Cargo.toml#L8-L21) · [许可](https://github.com/Wangnov/Codex-App-Manager/blob/8134797936f76f59226c7f6144866353bd393769/LICENSE#L1-L13)

1. 在 `macos.rs` 先写身份和事务的失败测试。以下是生产签名检查中使用的身份匹配方法的测试。

```rust
#[test]
fn accepts_only_the_expected_product_and_publisher() {
    assert!(CLAUDE.matches("com.anthropic.claudefordesktop", "Q6L2SF6YDW"));
    assert!(CHATGPT.matches("com.openai.codex", "2DC432GLL2"));
    assert!(!CHATGPT.matches("com.openai.chat", "2DC432GLL2"));
    assert!(!CLAUDE.matches("com.anthropic.claudefordesktop", "OTHERTEAM0"));
}
```

2. 在 macOS 运行 `cargo test --manifest-path src-tauri/Cargo.toml --lib services::desktop_apps::macos::tests`。首次运行应因缺少 `CLAUDE`、`CHATGPT` 或 `matches` 失败。补上身份描述及实现，再把同一检查接到暂存应用和正式安装路径。

```rust
struct Identity { bundle_id: &'static str, team_id: &'static str }
impl Identity {
    fn matches(&self, bundle_id: &str, team_id: &str) -> bool {
        self.bundle_id == bundle_id && self.team_id == team_id
    }
}
const CLAUDE: Identity = Identity {
    bundle_id: "com.anthropic.claudefordesktop", team_id: "Q6L2SF6YDW",
};
const CHATGPT: Identity = Identity {
    bundle_id: "com.openai.codex", team_id: "2DC432GLL2",
};
```

3. 遍历 `/Applications`、`~/Applications`。Claude 候选为 `Claude.app`，ChatGPT 候选为 `ChatGPT.app`、`Codex.app`。读取 `Contents/Info.plist` 的标识、显示版本、内部 build 和实际可执行文件。按标识认领，多处安装显示各自路径并在操作前确定目标。更新沿用已选原路径。首装选可写目录，拒绝覆盖同名的其他身份。若 `ChatGPT.app` 被 Classic 占用，向用户提供未被占用的目标目录或已验证可用的旧名称 `Codex.app`。磁盘上的版本独立于 CLI 的版本。[OpenAI 身份](https://github.com/Wangnov/Codex-App-Manager/blob/8134797936f76f59226c7f6144866353bd393769/crates/codex-mac-engine/src/sys.rs#L179-L226) · [Anthropic Team](https://github.com/Installomator/Installomator/blob/6404d361bb6d98833c1891a963ebfd6fbfabd9e7/fragments/labels/claudedesktop.sh#L2-L8)

4. Claude 从同一份 CloudRelay 发布清单取官方 universal DMG，核对实际字节数与 SHA-256。在具有写权限的目标父目录创建私有暂存区。普通账户更新不可写的既有 /Applications 安装时，先在用户私有目录完成下载与验签，获系统授权后将验证过的内容复制到目标同卷的受保护暂存位置。拒绝授权保留旧安装。以 `hdiutil attach -readonly -nobrowse -plist` 挂载到独立空目录，确定唯一顶层目标 bundle，检查展开大小及剩余空间，用系统 `ditto` 保留资源和签名，退出时卸载。参考上游私有 `unpack_app_dmg`，将其中的产品身份换成本任务的 Claude 描述。[DMG 暂存](https://github.com/Wangnov/Codex-App-Manager/blob/8134797936f76f59226c7f6144866353bd393769/src-tauri/src/app/mac_update.rs#L1315-L1374)

5. 对暂存 bundle 调用 `codesign::verify_signature(&Path)`，检查已封装 plist 及 `codesign::team_identifier(&Path)`，再调用 `codesign::assess_gatekeeper(&Path)`。Claude 还需验证 `CFBundleShortVersionString` 等于已确认版本，且主 Mach-O 同时含 arm64 与 x86_64。镜像的 SHA-256 用于核对传输，Anthropic 的 Apple 签名用于验证发布者。[原生签名接口](https://github.com/Wangnov/Codex-App-Manager/blob/8134797936f76f59226c7f6144866353bd393769/crates/codex-mac-engine/src/codesign.rs#L82-L140)

6. 提交前重新核对旧路径、身份、版本和运行状态。若目标仍运行，返回“退出应用后继续”，保留可用暂存文件。用户继续时再次检查。使用共用操作锁，同卷暂存、备份和落盘事务记录。升级调用 `swap_in_place_with_observer(install: &Path, staged: &Path, backup: &Path, observer: &mut SwapObserver<'_>)`，在旧包移走、新包写入、回滚边界持久化状态。首装须以独占目标的方式提交并处理并发占用。正式路径执行相同签名和版本检查，通过才清备份。失败调用 `rollback(install: &Path, backup: &Path)`，下次启动恢复未完成记录。系统授权路径使用固定的安装助手入口，由系统弹窗取得本次许可。助手仅接受本次已选产品与规范化目标，重新核对签名、版本和目标父目录后执行同一套事务。用户目录与系统目录分别测试。产品进程由用户自行退出或启动。[交换与回滚](https://github.com/Wangnov/Codex-App-Manager/blob/8134797936f76f59226c7f6144866353bd393769/crates/codex-mac-engine/src/swap.rs#L230-L344)

7. 用测试临时目录放带不同标记的旧、新 bundle，注入旧包移走后失败以及新包写入后终止。重启恢复后应有且仅有一个已验证安装。未知文件保留。另测运行中、身份冲突、同名 Classic、文件被替换、DMG hash/Team/版本不符、磁盘空间不足和外部卷暂存。运行上述 `cargo test`，确认实际执行用例数大于零，随后运行 `cargo fmt --manifest-path src-tauri/Cargo.toml -- --check`。

```bash
git add src-tauri/Cargo.toml src-tauri/Cargo.lock src-tauri/src/services/desktop_apps/{mod,macos}.rs src-tauri/resources/desktop-apps/Codex-App-Manager-LICENSE.txt
git commit -m "feat(desktop-apps): install and verify macOS desktop bundles"
```

### Task 7: 为 macOS ChatGPT 接入 Sparkle 差量和完整包回退

**改动范围**

- 创建 `src-tauri/src/services/desktop_apps/sparkle.rs`、`scripts/packages/prepare-binary-delta.sh`、`src-tauri/tauri.macos.conf.json` 和 `src-tauri/resources/desktop-apps/Sparkle-LICENSE.txt`。
- 修改 `src-tauri/src/services/desktop_apps/{mod,macos}.rs`、`.gitignore`、`.github/workflows/cr-switch-packages.yml`、`scripts/packages/macos.sh`。忽略生成的 `src-tauri/resources/desktop-apps/BinaryDelta`，随包提供两份完整许可证。
- 复用任务 6 的安装事务与共用下载器。只在 macOS 编译、打包和运行 Sparkle helper。

1. 先写纯规划测试。为同一官方 item 放入一个差量和一个全量，用新函数冻结回退候选。

```rust
#[test]
fn delta_and_full_target_the_same_item() {
    let xml = r#"<rss xmlns:sparkle="http://www.andymatuschak.org/xml-namespaces/sparkle">
        <channel><item><sparkle:version>8</sparkle:version><sparkle:shortVersionString>26.12.8</sparkle:shortVersionString>
        <enclosure url="https://persistent.oaistatic.com/full.zip" length="120" sparkle:edSignature="full"/>
        <sparkle:deltas><enclosure url="https://persistent.oaistatic.com/7.delta" length="20"
          sparkle:deltaFrom="7" sparkle:edSignature="delta"/></sparkle:deltas></item></channel></rss>"#;
    let feed = codex_mac_engine::parse_appcast(xml).unwrap();
    let (plan, full) = freeze_plan(&feed, 7).unwrap();
    assert!(matches!(plan.strategy, codex_mac_engine::UpdateStrategy::Delta { from_build: 7 }));
    assert_eq!(plan.latest_build, 8);
    assert_eq!(full.ed_signature.as_deref(), Some("full"));
    assert!(matches!(freeze_plan(&feed, 6).unwrap().0.strategy, codex_mac_engine::UpdateStrategy::Full));
}
```

2. 在 Mac 运行 `cargo test --manifest-path src-tauri/Cargo.toml --lib services::desktop_apps::sparkle::tests`。应因 `freeze_plan` 缺失失败，再实现以下包装，并为已安装 build 大于等于目标、宿主低于最低 macOS 版本、缺少签名编写断言。上述 XML 中的占位签名只测试规划。实际验签测试使用固定 Ed25519 测试向量，配套一字节篡改和缺签名用例。

```rust
fn freeze_plan(
    feed: &codex_mac_engine::Appcast, current_build: u64,
) -> Option<(codex_mac_engine::UpdatePlan, codex_mac_engine::Enclosure)> {
    let item = feed.latest()?;
    Some((codex_mac_engine::plan_update(feed, current_build)?, item.full.clone()))
}
```

3. 从当前镜像快照读取已选架构的原始官方 appcast，再进行规划。首装用宿主原生架构，更新用已装应用的 Mach-O 架构。校验 `minimumSystemVersion`、`sparkle:version` 与正长度，在共用操作记录中冻结架构、目标 build、旧 build、官方 enclosure URL、`edSignature` 及 CloudRelay 对象摘要。实际下载地址由自有分发清单映射。改选 R2、国内 S3 或重试都须取得同一个对象。首次安装使用这个 item 的完整 ZIP。原厂公钥固定为 `mNfr1v9t63BfgDtlw4C8lRvSY6uMggIXABDOCi3tS6k=`，变更须核验官方签名包并随 CR-Switch 版本交付。[Sparkle 公钥](https://github.com/Wangnov/Codex-App-Manager/blob/8134797936f76f59226c7f6144866353bd393769/crates/codex-mac-engine/src/verify.rs#L14-L35)

4. 对暂存的 `.delta` 或 ZIP 核对长度、SHA-256，再以 `verify_sparkle(message: &[u8], ed_signature_b64: &str)` 核原厂签名。校验后的文件到提交前由当前操作独占。只对验证成功的 patch 调用 `apply_delta(binary_delta: &Path, basis_app: &Path, out_app: &Path, patch: &Path)`。delta 无匹配、校验失败、工具缺失或应用失败时丢弃该候选，取同一已冻结 item 的完整 ZIP 并独立核对长度、摘要和原厂签名。完整包无法通过信任链、清单或身份核验时保留旧包并报告原因。[差量应用](https://github.com/Wangnov/Codex-App-Manager/blob/8134797936f76f59226c7f6144866353bd393769/crates/codex-mac-engine/src/apply.rs#L19-L43) · [已验签全量重建](https://github.com/Wangnov/Codex-App-Manager/blob/8134797936f76f59226c7f6144866353bd393769/src-tauri/src/app/mac_update.rs#L1438-L1465)

5. ZIP 参考上游私有 `preflight_app_zip` 和 `unpack_app_zip`。在独立暂存区预检路径、symlink 目标和实际解压量，用 `/usr/bin/ditto -x -k`，保留 macOS 签名所需元数据。差量与全量都走 `gate_reconstructed(app: &Path)`，另核目标 build、架构，并复用任务 6 的运行状态检查、同卷替换和回滚。测试模拟工具缺失和 apply 失败时只能取冻结的全量。损坏的差量须触发完整包独立验签。完整包错签、用户取消或基础版本变化时保留原应用。[解包预检](https://github.com/Wangnov/Codex-App-Manager/blob/8134797936f76f59226c7f6144866353bd393769/src-tauri/src/app/mac_update.rs#L936-L981) · [Apple 身份检查](https://github.com/Wangnov/Codex-App-Manager/blob/8134797936f76f59226c7f6144866353bd393769/crates/codex-mac-engine/src/codesign.rs#L166-L200)

6. 准备脚本从 Sparkle 官方 `2.9.1` Release 取 `Sparkle-2.9.1.tar.xz`，先核归档 SHA-256 `c0dde519fd2a43ddfc6a1eb76aec284d7d888fe281414f9177de3164d98ba4c7`，只提取 `bin/BinaryDelta`，核其原始 SHA-256 `5c31312b5dd6bbfa4d3adf79360f0851b9369a72b5facf7f7b4df0906f4fcf67`。用 `lipo -verify_arch x86_64 arm64` 验架构，设置可执行位。许可证采用 Sparkle 此 tag 的完整文本，含 bsdiff/bspatch 署名。[准备脚本参考](https://github.com/Wangnov/Codex-App-Manager/blob/8134797936f76f59226c7f6144866353bd393769/scripts/vendor-binary-delta.sh#L14-L67) · [Sparkle 许可](https://github.com/sparkle-project/Sparkle/blob/066e75a8b3e99962685d6a90cdd5293ebffd9261/LICENSE)

7. 在 macOS 配置中将 `resources/desktop-apps/` 整个目录映射成 `desktop-apps/`。运行时只经 Tauri `BaseDirectory::Resource` 解析 `desktop-apps/BinaryDelta`。开发构建可只含许可证，此时回退至已验签全量。Fork workflow 在 `pnpm tauri build --target universal-apple-darwin --bundles app` 前运行准备脚本。打包脚本要求 helper 已存在、有执行位且双架构齐全，先签 helper、后签外层 `CC Switch.app`，按当前 fork 的 ad hoc 身份交付，再制作 ZIP/DMG。重签前校验原始 helper 哈希，重签后独立检验签名。[现有工作流](https://github.com/CloudRelay-Code/CR-Switch/blob/d6063ad9722544e74dc2c534e2710d285cdb2185/.github/workflows/cr-switch-packages.yml#L71-L76) · [现有签名](https://github.com/CloudRelay-Code/CR-Switch/blob/d6063ad9722544e74dc2c534e2710d285cdb2185/scripts/packages/macos.sh#L19-L31)

```bash
cargo test --manifest-path src-tauri/Cargo.toml --lib services::desktop_apps
bash scripts/packages/prepare-binary-delta.sh
pnpm tauri build --target universal-apple-darwin --bundles app
app='src-tauri/target/universal-apple-darwin/release/bundle/macos/CC Switch.app'
helper="$app/Contents/Resources/desktop-apps/BinaryDelta"
test -x "$helper" && lipo "$helper" -verify_arch x86_64 arm64
codesign --force --sign - "$helper"
codesign --force --sign - "$app"
codesign --verify --strict "$helper" && codesign --verify --deep --strict "$app"
```

8. 在 Intel 和 Apple Silicon 测试机各执行一次。安装 Claude 后复核 bundle、Team、universal 架构及版本。为 ChatGPT 准备一个官方旧 build，记录差量文件摘要、字节数、每份签名验证和新 build。再测试无 delta、工具缺失、正在运行、国内 S3 传输中断转同 digest R2、故意损坏暂存签名、标准账户更新不可写的既有安装、取消系统授权及替换中断恢复。成功以重读过的目标身份及版本为准，失败时旧应用仍能打开，第三方凭据和用户数据均保留。打包验收须在实际 ZIP 与 DMG 解包后重复检查 helper。Linux 上的交叉编译结果仅计入编译验收。

```bash
git add .gitignore .github/workflows/cr-switch-packages.yml scripts/packages/{prepare-binary-delta,macos}.sh src-tauri/tauri.macos.conf.json
git add src-tauri/src/services/desktop_apps/{mod,macos,sparkle}.rs src-tauri/resources/desktop-apps/Sparkle-LICENSE.txt
git commit -m "feat(desktop-apps): apply verified Sparkle updates on macOS"
```

### Task 8: 获取并核验 Windows 对应包族的离线集合

新增 `src-tauri/src/services/desktop_apps/windows_packages.rs`、`infra/desktop-mirror/sync/import-windows.ps1` 和 `src-tauri/tests/fixtures/desktop_apps/windows/`。后端和同步器共用相同的产品身份表。初次下载使用本机原生架构，更新锁定用户选定的已有包族。

| 产品渠道                   | 允许的 PackageFamilyName            | 镜像同步器取件                                                                       |
| -------------------------- | ----------------------------------- | ------------------------------------------------------------------------------------ |
| Claude 官网                | `Claude_pzs8sxrjxfjjc`              | Anthropic 的两个官网 MSIX 入口                                                       |
| Claude Microsoft Store     | `AnthropicPBC.Claude_fnn82j28hfe8t` | 正式 Store 产品 `9P6K58THS811` 的有权离线取件，或由厂商/获准合作方交付的相同包族材料 |
| ChatGPT（Codex App）稳定版 | `OpenAI.Codex_2p2nqsd0c76g0`        | OpenAI 官方 `ChatGPT-x64.msix`、`ChatGPT-arm64.msix` 和适用的 `ChatGPT-License.xml`  |

1. 用三份测试 manifest 建立正反例。断言同名不同 Publisher、Beta、其他架构、缺依赖/许可、包内版本与清单不符均被发现。特别测试目标为 `AnthropicPBC.Claude_fnn82j28hfe8t` 时官网包不能满足该操作。运行 `cargo test --manifest-path src-tauri/Cargo.toml --lib desktop_apps::windows_packages`，初次应报告缺少实现或用例失败。
2. 在同步器的授权 Windows 取件机验证签名、系统信任链和完整 Appx 包。通过受信的 MSIX/AppX API 读取 `AppxManifest.xml` 或 `AppxBundleManifest.xml`，比对计算出的包族、系统最低版本、架构、依赖、实际四段版本。Store Catalog 用于识别产品。能分发的版本取自同一批已校验的文件。
3. OpenAI 同步器使用 `https://persistent.oaistatic.com/codex-app-prod/ChatGPT-x64.msix`、`ChatGPT-arm64.msix` 与同目录的离线许可证 `ChatGPT-License.xml`。官网将此流程提供给组织审核、存储和部署到受管设备。对外公开分发时使用相应权利人允许的材料和受众范围。受限的组织许可证放在对应的私有部署中。
4. Claude 商店版已查实产品 ID、两种架构和独立包族。官方公开目录没有提供可据以确定完整离线材料与公众分发权的证据。在获准的同步环境执行正式取件。对 SaaS 运营方和终端用户分别处理许可。`--skip-license` 只略过许可证的取得。正式取件或获准导入均须取得主包、依赖和实际适用的许可，才能发布该渠道并进入真机验收。

```powershell
winget show --source msstore --id 9P6K58THS811 --exact
winget download --source msstore --id 9P6K58THS811 --exact --architecture x64 --download-directory .\claude-store-x64
```

5. 重跑步骤 1，在 Windows 验证 `Get-AuthenticodeSignature` 或 Windows 信任 API 对真实文件的结果，另验包内签名和包族。普通 ZIP 摘要与 Windows 发行者验证分别记录。提交 `git add infra/desktop-mirror/sync/import-windows.ps1 src-tauri/src/services/desktop_apps src-tauri/tests/fixtures/desktop_apps/windows && git commit -m "feat(desktop): validate offline Windows package sets"`。[微软正式取件机制](https://learn.microsoft.com/en-us/windows/package-manager/winget/download) · [Claude Store 目录](https://displaycatalog.mp.microsoft.com/v7.0/products/9P6K58THS811?market=US&languages=en-us) · [OpenAI 离线部署](https://learn.chatgpt.com/docs/enterprise/windows-deployment#install-from-an-offline-package) · [Microsoft Store 取得产品的商业分发条款](https://www.microsoft.com/en-us/storedocs/terms-of-sale)

### Task 9: 在 Windows 执行离线安装并复查当前用户

新增 `src-tauri/src/services/desktop_apps/windows.rs`。修改 `src-tauri/src/services/desktop_apps/mod.rs`，注册 Windows 实现。对 MSIX 主包、资源/框架依赖和实际需要的许可逐个使用镜像下载器。

1. 写 `reports_provisioned_separately_from_current_user`、`preserves_original_claude_package_family`、`denied_elevation_preserves_installed_package` 和 `mirror_missing_never_starts_a_store_download`。用转换后的固定数据覆盖 x64、原生 ARM64，以及运行在 ARM64 上的 x64 进程。运行 `cargo test --manifest-path src-tauri/Cargo.toml --lib desktop_apps::windows::`，先看到预期失败。
2. 通过 `IsWow64Process2` 获取原生架构。对当前用户 `Get-AppxPackage` 结果按表中完整包族匹配，再读取已预配状态。历史 `AnthropicClaude` EXE 登记作为来源线索，同一产品已有两个包族时展示两份。只对所选包族读取 PID/包身份和版本，避免把 ChatGPT Classic 或 Codex CLI 判为正在运行的目标。
3. 从缓存的受保护目录向系统传递已校验本地路径。当前用户模式采用 `Add-AppxPackage -Path <MSIX> -DependencyPath <verified dependencies>`。产品文档要求的设备离线预配采用 `Add-AppxProvisionedPackage -Online -PackagePath <MSIX> -LicensePath <XML> -Regions all`，必要时传 `-DependencyPackagePath`。使用固定受控命令/API 与参数，系统授权前交代影响范围。预配成功而当前用户尚未注册时显示“设备已预配，等待用户登录”。Claude 官网包含服务的 MSIX 可能需要提升权限，保留系统错误码 `0x80073D28` 的诊断。
4. 关闭应用前只暂存。用户自行退出后，重新验证所选包族、下载字节、版本和权限，再进入系统操作。失败或拒绝 UAC 时保留旧注册。系统报告成功后再次读取本机包族和版本。镜像缺少已装 Claude Store 的完整离线集合时，报告此渠道暂缺，保留它作为未达标的验收项。
5. 重跑步骤 1。在可重置的 Windows x64 与 ARM64 机器测三种包族，阻断通往厂商/微软商店的安装文件下载，保留获准镜像可达。覆盖干净安装、旧版原位升级、已开应用、取消、需重登和两种 Claude 共存。记录实际文件来源、四段版本、当前用户注册、应用数据与结果。提交 `git add src-tauri/src/services/desktop_apps && git commit -m "feat(desktop): install Windows desktop apps from verified mirror packages"`。[单用户安装](https://learn.microsoft.com/en-us/powershell/module/appx/add-appxpackage) · [Windows 设备预配](https://learn.microsoft.com/en-us/powershell/module/dism/add-appxprovisionedpackage) · [Claude 官网部署](https://support.claude.com/en/articles/12622703-deploy-claude-desktop-for-windows)

### Task 10: 验证 InRelease、Packages 和 DEB 三段链路

涉及 `src-tauri/src/services/desktop_apps/apt.rs`，并在同目录 `mod.rs` 注册子模块。新增 `src-tauri/tests/fixtures/desktop_apps/apt/`，含测试公钥、清签 InRelease、Packages、Packages.gz 和一个离线可安装的最小 DEB。

1. 在 `apt.rs` 的 `tests` 模块先写 `verified_index_selects_exact_package_version_and_arch`。使用测试包 `desktop-fixture` 的 `1.0-1/amd64`，在同一索引加入另一架构和另一版本。输入镜像中的原始字节，断言返回的路径、版本、架构、长度及 SHA-256 都对应目标项。
2. 加入表驱动反例，依次替换签名公钥、篡改 InRelease、翻转压缩索引的一字节、替换 DEB 内容、引入重复冲突条目或 `../` 文件名。失败时断言调用安装器次数为零。分别覆盖签名 Release 引用 `Packages` 与 `Packages.gz`。
3. 运行下列命令，红灯阶段确认缺少验证实现，绿灯阶段确认上述所有正反例通过。

```sh
cargo test --manifest-path src-tauri/Cargo.toml --lib services::desktop_apps::apt::tests
```

4. 定义 `verify_release(inrelease: &Path, keyring: &Path, expected_fingerprint: &str) -> Result<VerifiedRelease, DesktopError>`。用固定程序和独立 argv 运行 `gpgv --keyring <绝对路径> --status-fd 1 --output <临时 Release> <InRelease>`。要求正常退出并核对 `VALIDSIG` 对应厂商主密钥指纹，签名子密钥归属于该主密钥。测试公钥只用于 fixture，Anthropic 公钥指纹为 `31DDDE24DDFAB679F42D7BD2BAA929FF1A7ECACE`，OpenAI APT 公钥指纹为 `3BFA0E4AE8B8CC16A2D9BA684A3B4A566C4660E4`。核对签发时间与存在的 Valid-Until，保留原始签名索引。
5. 定义 `select_deb(release: &VerifiedRelease, index_path: &str, index_bytes: &[u8], target: &AptTarget) -> Result<DebArtifact, DesktopError>`。先在 Release 的 SHA256 段核对索引相对路径、长度和所存字节的摘要，随后按格式解压并解析 Deb822。用包名、Debian 完整版本和架构选择记录，按同一版镜像快照定位 `Filename`。
6. 下载时流式核对该记录的 `Size` 和 `SHA256`。校验 `dpkg-deb --field` 读出的包名、架构和完整版本后，向平台安装层交付私有临时文件守卫。厂商签名、索引和包均保留原始字节，镜像缺任一环节时返回可重试原因。
7. 提交 `git add src-tauri/src/services/desktop_apps src-tauri/tests/fixtures/desktop_apps/apt && git commit -m "feat(desktop): verify vendor apt metadata and deb artifacts"`。[Anthropic 签名与安装说明](https://code.claude.com/docs/en/desktop-linux#install) · [OpenAI APT 签名链](https://github.com/Wangnov/codex-app-mirror/blob/8d5aa6a55a881ae8549a958b07f9586bc8aa2765/scripts/probe-linux-preview.sh#L78-L128)

### Task 11: 按宿主发行版、架构与 dpkg 状态执行安装

涉及 `src-tauri/src/services/desktop_apps/linux.rs`、`src-tauri/src/services/desktop_apps/apt.rs`、对应的共用平台分发入口。将系统探测和命令执行作为可注入依赖，单元测试不需要 root 或图形会话。

| 应用                         | Ubuntu       | Debian    | dpkg 架构        |
| ---------------------------- | ------------ | --------- | ---------------- |
| Claude Desktop               | 22.04 及以上 | 12 及以上 | `amd64`、`arm64` |
| ChatGPT Desktop（Codex App） | 24.04、26.04 | 13        | `amd64`、`arm64` |

1. 先写 `linux::tests`，喂入模拟 `os-release`、`dpkg --print-architecture` 及 `dpkg-query`。断言 Ubuntu 22.04 arm64 仅支持 Claude，Ubuntu 24.04 amd64、26.04 arm64 和 Debian 13 amd64 两者均支持，Debian 12 仅支持 Claude，Fedora 与 i386 均不可安装。
2. 用记录 argv 的假执行器覆盖首次安装、更新、已是当前版本、已装较新版本、权限被取消、包管理器忙、命令 0 退出但版本未变。包数据库读取异常保留本机最新已知信息和错误原因，已安装状态应与单纯留下配置文件的状态分别断言。
3. 运行下列命令，先观察宿主或状态断言失败，完成实现后确认矩阵与操作用例全绿。

```sh
cargo test --manifest-path src-tauri/Cargo.toml --lib services::desktop_apps::linux::tests
```

4. 定义 `supported_linux(app: DesktopAppId, os_release: &OsRelease, dpkg_arch: &str) -> bool`。只匹配真实 `ID`、`VERSION_ID` 和 dpkg 原生架构。用 `dpkg-query -W` 的固定格式读取 `${db:Status-Status}\t${Package}\t${Architecture}\t${Version}\n`，按已核实包名和架构查询。`installed` 才作为已安装，`unpacked` 或 `half-configured` 单独报告。版本排序用 Debian 规则，覆盖 `1:1.0-1`、`1.0~rc1-2`。
5. 定义 `install_verified_deb(staged: &VerifiedDeb, host: &LinuxHost, runner: &impl CommandRunner) -> Result<(), DesktopError>`。用户点确认后按宿主能力选已验证的固定命令。APT 路径为 `/usr/bin/pkexec --disable-internal-agent /usr/bin/apt-get --assume-yes --no-remove --no-download install <主 DEB 及缺少的已验证本地依赖路径>`。已通过断网验证 PackageKit 只处理这些本地文件的宿主可使用 `/usr/bin/pkexec --disable-internal-agent /usr/bin/pkcon --noninteractive install-local <绝对 DEB 路径>`，安装确认由应用弹窗完成，授权由系统图形代理完成。使用图形授权代理，持有已验证文件直到安装器结束。若提升权限跨越可写暂存目录，将文件以防 symlink 的独占方式复制到受保护位置并在系统调用前重验摘要，以免校验与安装之间发生替换。选定路径出现拒绝或失败时报告原原因。
6. 快照断言 argv 只有本次安装目标，覆盖目录含空格的情况。缺少系统依赖时先判断本机现有发行版镜像在大陆是否可达，按相应发行版签名索引预取实际缺少的依赖包，将受保护的本地路径一并交给安装器。实际 apt 安装使用 `--no-download`。确认软件源的前后差异，分别记录原厂 DEB 默认注册的更新源和 CR-Switch 调用的固定安装命令。无系统图形授权或发行版超出矩阵时展示原因。
7. 以属于目标应用包的正在运行进程触发“请保存并退出”。点继续后再查，在写入前再次核实。模拟客户端仍运行、已退出和无法判定三种结果，断言查询与操作均不会发退出或终止进程信号。
8. 进程成功退出后重新运行 `dpkg-query`，要求目标包、架构与完整版本符合本次安装目标。签名成功、下载完成、系统弹窗打开、包管理器返回 0 各自均有独立断言，最终成功只在本机版本验证后发出。
9. 提交 `git add src-tauri/src/services/desktop_apps && git commit -m "feat(desktop): install verified debs on supported linux hosts"`。

### Task 12: 建立可恢复的桌面查询与操作状态

涉及 `src/lib/api/desktopApps.ts`、`src/components/apps/useDesktopApps.ts`、`tests/hooks/useDesktopApps.test.tsx` 和 `tests/lib/registeredCommands.test.ts`。包装中央 Tauri IPC，复用后端产品、动作、结果及操作 ID 的定义。

1. 先写 hook 测试。制造本机已装、镜像断网的响应，断言本机版本保留，更新状态说明失败且可重试。随后模拟网络恢复、远端版本相等、新版可用和本机探测失败，断言界面没有把失败结果改成“未安装”。
2. 让版本检查 A 先发后回，检查 B 与操作完成后的本机复查先返回。卸载并重挂 hook，发送同操作的迟到进度与上一操作的完成事件。断言当前版本、进行中操作 ID 和终态不被旧结果覆盖，重挂次数不改变安装调用次数。
3. 测试操作正运行时退出「应用」页再返回，在“等待用户自行退出”阶段点继续。校验针对已有操作 ID 调用继续命令，同项重复点击只启动一次。模拟 CLI「全部升级」和应用启动检测，两者的桌面安装和查询调用次数均为零。
4. 运行下列用例，红灯阶段验证行为缺失，绿灯阶段同时核对 IPC 包装器从实际界面可达。

```sh
pnpm test:unit --project=jsdom tests/hooks/useDesktopApps.test.tsx
pnpm test:unit --project=node-unisolated tests/lib/registeredCommands.test.ts
```

5. 在 `desktopApps.ts` 定义 `DesktopAppId = "claude-desktop" | "chatgpt-desktop"`，下列包装器在测试中逐个断言 IPC 名称与参数。
   - `getStatus(id: DesktopAppId, force: boolean)` 调 `get_desktop_app_status`，返回本机各安装实例、catalog、可用版本和当前 operation。
   - `start(id: DesktopAppId, action: DesktopAction, installationId?: string)` 调 `start_desktop_app_action`。后端冻结发布版本、所选安装实例及工件摘要，持有本目标操作锁。
   - `continueAction(operationId: string)` 调 `continue_desktop_app_action`，由后端重新检查该目标的进程状态。

6. `useDesktopApps()` 仅在「应用」页挂载与手动刷新时发起版本查询。进入页面查询两项，手动刷新传 `force: true`，检查中保留上一结果。先注册 `desktop-app-progress` 会话监听，再从 `get_desktop_app_status` 恢复当前 operation，按操作 ID 和顺序应用最新状态。区分排队、下载、校验、等待用户退出、系统安装、版本复查及终态。
7. 用户点选桌面客户端行后才启动更新。由 Rust 核对实例的渠道、安装位置、镜像版本和真实系统包版本，多份安装时选择目标实例并传回对应 `installationId`。渠道未知或镜像故障显示本机事实、具体原因与重试。
8. 提交 `git add src/lib/api/desktopApps.ts src/components/apps/useDesktopApps.ts tests/hooks/useDesktopApps.test.tsx && git commit -m "feat(desktop): track per-client checks and resumable actions"`。

### Task 13: 接入 Claude 原行与 Codex 桌面子行并验证交互

涉及 `src/components/apps/DesktopAppRow.tsx`、`src/components/apps/AppsPage.tsx`、`tests/components/AppsPage.desktopApps.test.tsx`、既有 `tests/components/AppsPage.test.tsx` 和 `tests/components/AppsPage.upgrades.test.tsx`。

1. 先写渲染测试。给 Claude 同时返回“已接入”和本机软件版本。给 Codex CLI 返回 0.9.0、ChatGPT Desktop 返回 1.2.3，点击桌面子行的 1.2.4 更新。断言 Claude 原行继续显示接入状态，两套 Codex 版本、按钮和调用分开，侧栏继续只有一个 Codex 开关。
2. 模拟只装了 ChatGPT 桌面端。Codex 组合归到“已安装”，上方 CLI 仍可安装。模拟只剩 Claude 配置、桌面程序已移除，Claude 软件行显示真实未安装并保留其接入信息。单独覆盖平台无支持、渠道不明与版本已是当前。
3. 给支持的 Linux 主机渲染确认弹窗，断言文案明确“应用来自国内可达的镜像，缺少的系统依赖须从可达的发行版镜像取得”。取消后安装调用次数为零。模拟运行中提示，用户继续时仍在运行则留在提示。已退出时继续系统操作。
4. 模拟 CLI 及桌面同时有新版，点击“全部升级”，断言批量目标和计数均只含旧 CLI。点手动刷新则同时刷新现有工具与两款桌面应用。无新版时显示“已是当前版本”，失败时显示可核实的本机事实、原因与重试。
5. 运行以下命令，红灯阶段应失败在未渲染子行或错误调用，绿灯阶段三份页面测试和 TypeScript 检查都应通过。

```sh
pnpm test:unit --project=jsdom tests/components/AppsPage.desktopApps.test.tsx tests/components/AppsPage.test.tsx tests/components/AppsPage.upgrades.test.tsx
pnpm typecheck
```

6. `DesktopAppRow` 接收产品、已核实状态、当前操作及回调，使用页内现有版本列、操作列和 HelpTip。Claude 使用原行与原侧栏开关。ChatGPT Desktop（Codex App）使用 Codex CLI 的 `subRow`，通过父行开关和排序。对 Codex 组合按 CLI 与桌面任一已安装分组。
7. 更新 `src/i18n/locales/{de,en,ja,ko,ru,tr,zh,zh-TW}.json` 的桌面状态和确认文案。同步 `docs/user-manual/{en,ja,zh}/1-getting-started/{1.2-installation,1.3-interface}.md`，交代安装来源、逐项更新、运行中自行退出及 Linux 依赖来源。
8. 在受支持的 Ubuntu 和 Debian 图形环境分别执行未安装 → 安装 → 有新版 → 自行退出 → 更新，记录工件摘要、授权结果和实际 `dpkg-query` 输出。覆盖 amd64 与 arm64，并记录发行版、版本与两种系统授权路径的实际结果。
9. 大陆网络验收按全平台发布矩阵逐件从自有镜像下载原始安装包并核对摘要。Linux 另核对同一快照中厂商的 InRelease、Packages 索引与 DEB。镜像资源或厂商授权待落实的项目列为待验收。
10. 提交 `git add src/components/apps src/i18n/locales tests/components docs/user-manual && git commit -m "feat(apps): manage Claude and ChatGPT Desktop individually"`。

### Task 14: 验证完整安装链路和大陆下载体验

更新 `infra/desktop-mirror/README.md`，记录实际域名、对象发布方式、原厂许可的适用范围、节点故障表现和恢复方法。测试结果用去除签名查询参数的节点名和对象摘要记录。客户端复查软件身份、同位置数据和版本。面向公开用户的上线结论逐个渠道填写。

1. 在仓库根运行本地检查。预期单元测试执行数大于零，命令注册检查、TypeScript 和渲染构建通过。

```bash
python3 -m unittest discover -s infra/desktop-mirror/sync -p 'test_*.py' -v
node --test infra/desktop-mirror/worker/test/router.test.mjs
cargo fmt --manifest-path src-tauri/Cargo.toml -- --check
cargo test --manifest-path src-tauri/Cargo.toml --lib desktop_apps::
pnpm typecheck
pnpm exec vitest run tests/components/AppsPage.desktopApps.test.tsx tests/components/AppsPage.test.tsx tests/components/AppsPage.upgrades.test.tsx tests/hooks/useDesktopApps.test.tsx tests/lib/registeredCommands.test.ts tests/config/crSwitchPolicy.test.ts
pnpm build:renderer
```

2. 使用一次性国内 S3 和 R2 测试桶，将同一份自制的可分发测试包和发布清单写入两端。切换为旧清单、延迟副本、落地对象暂缺、过期签名 URL、断线、错误文件大小，验证消费者仍固定到原摘要。跑一次「部署方尚未配置」场景，应用页仍能显示本机事实。日常开发使用本地 MinIO 等 S3 兼容服务模拟两端即可。
3. 运营方确认实际资源后，先在真实大陆网络和一个海外网络测试域名解析、TLS、首字节、最终节点、Range 续传及完整 SHA-256。方位信息由各网络实际发起的请求取得。每个可发布渠道从干净状态完整下载一次。国内下载日志中应只有批准的镜像节点承载应用文件、厂商必要依赖和许可。
4. 按平台测试表执行原厂软件包验收。记录宿主系统和原生架构、实际包族或 bundle ID、安装前后版本、授权结果、是否需重登和原有数据。macOS 另录差量与全量恢复的实际字节及回滚。Windows 另录三种包族并存/缺件行为。Linux 另录签名链、系统依赖来源与 dpkg 状态。目录未发布的渠道不得写成已支持。
5. 在无相关云资源的开发环境验证同步器、Worker 和客户端时，使用自制可分发测试包、测试密钥与本地模拟存储。如果选用维护者授权的现成服务，则由目录适配器把其 release manifest、Sparkle appcast 或离线包清单转换成 Task 1 的固定快照。下载地址按服务方批准的地区路由，下载后用冻结的摘要和原厂签名复核。取得可覆盖全部目标的服务，就不必为同一批文件再建两套对象存储。对方缺少的包族仍须找到获准来源。选定服务后再开发对应的目录适配器。上线前核对接入范围、包族和受众。
6. 提交 `git add infra/desktop-mirror/README.md && git commit -m "docs(desktop): record regional mirror and native installation verification"`。发布 CR-Switch、为生产桶设公开读取或启用有流量费用的生产 Worker 是独立的运营动作。

## 当前证据与待落实事项

- CR-Switch `main@ed110f13` 的已有应用页、CLI 升级、命令注册及 fork 策略 4 个测试文件共 57 项通过。这是实施前基线。上列 Task 1–14 的目标输出供实施时核对。
- Anthropic 与 OpenAI 的 Linux 签名索引、macOS Sparkle 清单、OpenAI Windows 离线文件入口和两家 Store 目录已只读核对。真实 MSIX 验签、设备离线安装、macOS 增量替换和失败回滚需要原生平台实测。
- 两个上游均向个人提供公益下载入口，其客户端接入规则明确限制 API 中转配置器。现有资料未证明 CR-Switch 拥有专项授权，也未指定自有国内桶。可分别落实节点接入权、可分发的厂商文件和真实国内线路，开发阶段无需提供访问密钥。[Claude 公益镜像与服务条款](https://github.com/Wangnov/claude-app-mirror/blob/49c06a1088a2194c49335b3f8df791f387e34a96/TERMS.md#L22-L45) · [Codex 公益镜像与服务条款](https://github.com/Wangnov/Codex-App-Manager/blob/8ac8e4d0c570f195271c640f9acb70c12d0410af/docs/terms-of-service.md#L7-L20)
- 当前公开资料能确认 Claude 商店版身份，但仍需同包族、面向计划受众的完整可分发离线集合。GitHub Release 和厂商官方链接是取件依据，终端的正式验收走运营方获准的国内/海外镜像。
