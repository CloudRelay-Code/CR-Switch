# CloudRelay 默认供应商 Implementation Plan

> **For Claude:** REQUIRED SUB-SKILL: Use superpowers:executing-plans to implement this plan task-by-task.

**Goal:** 在 CR-Switch 提供 CloudRelay 登录、完整 Key 同步和四种勋章，让用户从 18 个客户端的列表中选择并启用兼容的原有 Key。

**Architecture:** CloudRelay 现有密码会话通过用户 REST API 同步。系统浏览器通过专用 `keys:export` 授权读取相同的 Key。Rust 管理网络、系统凭证和客户端写入。React 使用脱敏目录及现有供应商切换流程展示和启用 Key。

**Tech Stack:** Go 1.27.4、Gin、PostgreSQL、Vue/Vitest、Tauri 2、Rust、Tokio/reqwest、SQLite、React/TypeScript、TanStack Query、系统凭证存储。

---

## 开始前

用户确认服务端纳入交付，两种登录均能导入完整 Key。未登录时每次主窗口启动提示一次并可跳过，后台同步列表，手动启用，倍率使用分组基础值。第二轮按推荐项执行。覆盖全部 18 个适配器，按协议和模型选择可启用条目。账号单连接，退出保留已启用配置。浏览器在 CloudRelay 网页完成登录及明确同意，授权最长 30 天，可在网页撤销。 [设计说明](2026-12-01-cloudrelay-default-provider-design.md)

| 仓库   | 路径与审阅基线                                                                                                                                                                                           |
| ------ | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| 桌面端 | `/home/dev/code/CR-Switch`，`27b4f86f2af1b9c91b999ad3558faf0f442bb431`，实施工作树 `.worktrees/cloudrelay-default-provider`，分支 `cr/cloudrelay-default-provider`                                       |
| 服务端 | `/home/dev/code/sub2api_cloudrelay`，参考文档对应 `1957b499324ab7324563fb33c1e87dae87ff615a`。已核对它是本地 `fork/dev@0bf012567` 的祖先。执行时从最新 `fork/dev` 创建独立工作树，服务端 PR 目标为 `dev` |

参考文档为 `sub2api_cloudrelay/docs/desktop-sub2api-integration-prompt.md`，其路径在服务器仓库本地忽略。下文记录完整协议，执行环境可用参考提交核对源代码。2026-12-01 对 `vpsairobot.com` 做匿名公开检查，`/api/v1/settings/public` 为 `200`，`api_base_url` 为空，`mcp_enabled` 和三种人机验证开关为 `false`。现有 MCP OAuth 两个发现端点为 `503`。该结果用于选择默认站点和独立授权入口。 [公开配置](https://vpsairobot.com/api/v1/settings/public)

服务端依次执行 1 → 2 → 3。桌面端依次执行 4–9，可用模拟 API 与服务端并行。任务 10 集成验收。用 `@superpowers:test-driven-development` 完成各红绿步骤，用 `@superpowers:verification-before-completion` 核对验收证据。

服务端 `go test` 在 `backend/` 下执行并用 Go 1.27.4。桌面 Rust 测试从桌面工作树根运行。每次 Rust 测试用 `CC_SWITCH_TEST_HOME="$(mktemp -d)"` 隔离原生 Agent 配置。所有夹具使用合成账号、Key 和令牌。所有提交命令都在对应的实施分支执行。

服务端准备命令在 `/home/dev/code/sub2api_cloudrelay` 执行。首次进入新工作树后检查最近迁移和 `AGENTS.md`。

```bash
git fetch fork refs/heads/dev:refs/remotes/fork/dev
git worktree add -b feat/cr-switch-desktop-key-export ../sub2api-cloudrelay-desktop-keys fork/dev
```

### 任务 1　隔离桌面 OAuth 授权与 MCP 授权

**文件**　新建 Sub2API 的 `backend/migrations/269_desktop_key_export_oauth.sql`、`backend/internal/service/desktop_oauth_service.go`、`backend/internal/service/desktop_oauth_service_test.go`。修改 `backend/internal/service/mcp_oauth_service.go`、`backend/internal/repository/mcp_oauth.go`、`backend/internal/repository/mcp_oauth_test.go`、`backend/internal/repository/mcp_oauth_integration_test.go`。本地 `fork/dev` 已用到 `268`。执行前用 `git ls-files 'backend/migrations/[0-9]*.sql' | sort -V | tail` 核对并使用下一个可用迁移号。

1. 用现有内存仓库夹具新增 `TestDesktopOAuthRedirectURI`、`TestDesktopOAuthPurposeIsolation`、`TestDesktopOAuthRefreshAndReplay`。覆盖错误端口或路径、错误 resource、错误 PKCE、授权码并发消费、拒绝不创建授权、两类凭证交叉调用及撤销不串授权。仓库测试覆盖现存 MCP 记录可续期、两类授权各自计数、重放撤销已提交和用户级撤销覆盖两类授权。
2. 在 `backend/` 运行 `go test -tags=unit ./internal/service ./internal/repository -run 'Test(DesktopOAuth|MCPOAuth)' -count=1`。预期新增测试因桌面授权入口尚未定义而失败。
3. 在 `mcp_oauth_grants` 追加下面的 `purpose`，现存 MCP 数据由默认值兼容。保留 `scope` 当前 `user/admin` 作用域，桌面固定存 `user`，授权权限由 `purpose` 及协议中的精确 `keys:export` 判断。新增带 purpose 的仓库查询和撤销，新增索引 `(user_id, purpose, created_at DESC)`。`RevokeUserGrants` 继续按账号吊销全部授权。

   ```sql
   ALTER TABLE mcp_oauth_grants
       ADD COLUMN purpose varchar(32) NOT NULL DEFAULT 'mcp'
       CHECK (purpose IN ('mcp', 'desktop_keys_export'));
   CREATE INDEX idx_mcp_oauth_grants_user_purpose_created
       ON mcp_oauth_grants (user_id, purpose, created_at DESC);
   ```

4. 在新服务入口固化桌面协议参数，预览及确认都校验固定 `client_id`、精确 resource、非空有界 `state`、S256 PKCE 和 IPv4 回调。公网产物使用 `https://vpsairobot.com/api/v1/desktop/keys`，测试环境由受信 HTTPS 配置生成 resource。回调原串与授权码记录严格匹配。

   ```go
   // desktop_oauth_service.go，使用 net/url 与 strconv。
   const (
       DesktopOAuthClientID = "cr-switch-desktop"
       DesktopOAuthScope = "keys:export"
       DesktopOAuthCallback = "/oauth/cloudrelay/callback"
       DesktopOAuthPurpose = "desktop_keys_export"
   )

   func validDesktopOAuthRedirectURI(raw string) bool {
       u, err := url.Parse(raw)
       if err != nil || u.Hostname() != "127.0.0.1" {
           return false
       }
       port, err := strconv.Atoi(u.Port())
       if err != nil || port < 1 || port > 65535 {
           return false
       }
       return raw == "http://127.0.0.1:" + strconv.Itoa(port) + DesktopOAuthCallback
   }
   ```

5. 从 `MCPOAuthService` 复用授权码哈希、PKCE、单次消费、刷新轮换与重放撤销。桌面生成独立类型的随机凭证前缀，访问令牌最长 10 分钟、授权码 5 分钟、授权自同意起最多 30 天。校验访问及刷新凭证时绑定 purpose、客户端、resource 与账号 token version，检查账号有效状态、授权撤销和到期。校验通过后才进入仓库事务，事务在同一授权锁下校验 purpose 和有效期、消耗旧凭证并保存替换值。保留 MCP 原注册和 scope 行为，MCP service 的认证、刷新与 revoke 同样强制 `purpose=mcp`。
6. 重跑 unit 命令，并运行 `go test -tags=integration ./internal/repository -run 'Test(DesktopOAuth|MCPOAuth)' -count=1`。预期全部 PASS，旧授权可用，新增桌面授权不会出现在旧 MCP 列表。
7. 在 Sub2API 工作树根目录提交 `git add backend/migrations/269_desktop_key_export_oauth.sql backend/internal/service/{desktop_oauth_service*,mcp_oauth_service*}.go backend/internal/repository/mcp_oauth*.go` 后执行 `git commit -m 'feat(oauth): isolate desktop API key export grants'`。

### 任务 2　接线、公开开关与按账号分页导出

**文件**　新建 `backend/internal/handler/desktop_oauth_handler.go`、`backend/internal/server/routes/desktop_oauth.go`、`backend/internal/server/routes/desktop_oauth_test.go`。修改 `backend/internal/config/config.go`、`backend/internal/handler/{handler,wire,setting_handler}.go`、`backend/internal/handler/dto/settings.go`、`backend/internal/service/{settings_view,setting_public}.go`、`backend/internal/server/{router,middleware/audit_log}.go`、`deploy/{config.example.yaml,.env.example,docker-compose.yml,docker-compose.local.yml,docker-compose.standalone.yml,docker-compose.dev.yml}`，生成 `backend/cmd/server/wire_gen.go`。

1. 在 Gin 路由测试加入 `TestDesktopOAuthOnlyOnPublicRouter`、`TestDesktopKeysAccountPagination`、`TestDesktopKeysRedactsAudit`、`TestDesktopKeysExportFeatureFlag`。夹具含其他账号、空账号、跨页、停用、未分组和 `0` 倍率。对浏览器 JWT、MCP bearer、模型 Key、伪造 `user_id`、错误 resource、已撤销 bearer 分别断言，审计只出现授权 ID、账号 ID、请求 ID 和状态等字段。运行 `go test -tags=unit ./internal/{config,handler,server/routes,server/middleware} -run 'Test(Desktop|MCPOAuth|PublicSettings)' -count=1`，预期新增路由、字段或安全断言失败。
2. 添加 `desktop_oauth.enabled` 默认 `false` 和 `desktop_oauth.public_origin`，校验 HTTPS canonical origin。Compose 显式传入 `DESKTOP_OAUTH_ENABLED` 和 `DESKTOP_OAUTH_PUBLIC_ORIGIN`。生产源为 `https://vpsairobot.com`，服务端按配置构建 resource，忽略 Host/转发头。`desktop_keys_export_enabled` 取有效配置，JSON `/api/v1/settings/public` 和网页注入结构使用同名字段。保持开关与 MCP 独立。
3. 注册以下路由。`RegisterDesktopOAuthRoutes` 仅由外层 `registerRoutes` 调用，网站路由用真实 JWT、既有用户守卫、面板限流和审计。MCP 内部反代沿用 `RegisterUserRoutes`，两套授权路由各自校验身份与权限。桌面 bearer 校验后设置已有的请求主体和用户角色，再应用用户守卫、按账号限流及导出审计。对授权、读 Key 及令牌入口设置 `Cache-Control: no-store`、限流、请求体上限和固定错误文本。撤销 API 与网站撤销管理在关闭导出后仍可清理存量授权。

   | 方法与路径                                                                  | 身份和结果                                                                                                                                                                                                                            |
   | --------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
   | `GET /api/v1/user/desktop/authorize`                                        | 网站 JWT。预览 `response_type`, `client_id`, `redirect_uri`, `scope`, `state`, `code_challenge`, `code_challenge_method`, `resource`。返回固定名称及当前账号。                                                                        |
   | `POST /api/v1/user/desktop/authorize`                                       | 网站 JWT，JSON `{authorization, approved}`。再次校验全部参数，仅返回验证后的 loopback `redirect_url`，带单次 code/state 或 `access_denied`/state。                                                                                    |
   | `GET /api/v1/user/desktop/grants`、`DELETE /api/v1/user/desktop/grants/:id` | 网站 JWT，只能列出及撤销当前账号的桌面授权。                                                                                                                                                                                          |
   | `POST /api/v1/desktop/oauth/token`                                          | 表单，换码须 `grant_type`,`client_id`,`code`,`redirect_uri`,`code_verifier`,`resource`，刷新须 `grant_type`,`client_id`,`refresh_token`,`resource`。顶层返回 OAuth `access_token`,`refresh_token`,`token_type`,`expires_in`,`scope`。 |
   | `POST /api/v1/desktop/oauth/revoke`                                         | 表单 `client_id`,`token`,`resource`。同一授权簇幂等撤销。                                                                                                                                                                             |
   | `GET /api/v1/desktop/keys?page=1&page_size=100&sort_by=id&sort_order=asc`   | 桌面访问 bearer。`{code,data}` 包裹结果，`data` 包含 `account:{id,email}`、`items`,`total`,`page`,`page_size`,`pages`。                                                                                                               |

4. Key 查询只使用桌面授权派生的账号 ID，复用 `APIKeyService.List`，固定 ID 正序、100 条上限、无状态过滤。用窄 DTO 派生 `id`,`name`,`key`,`status`,`expires_at`,`group`。`group` 可空并带 `name`,`platform`,`rate_multiplier`,`claude_code_only`,`fallback_group_id`,`allow_messages_dispatch`，以 `Accept-Language` 本地化分组名。`rate_multiplier` 不使用 `omitempty`。空页也返回账号和空数组。示例中的授权验证和分页参数先由 handler 校验。

   ```go
   type desktopKeysPage struct {
       response.PaginatedData
       Account desktopExportAccount `json:"account"`
   }

   func desktopKeyPagination(page, pageSize int) pagination.PaginationParams {
       return pagination.PaginationParams{
           Page: page, PageSize: min(pageSize, 100), SortBy: "id", SortOrder: "asc",
       }
   }
   ```

5. 将导出 GET 加入 `auditSensitiveReads`，在已认证的 handler/middleware 设置审计账号与 grant ID。账号口令、code、PKCE verifier、state、access/refresh token、Key 及含 code 的跳转地址均不进日志、审计、错误报告、反代捕获或响应缓存。审计计数状态，测试用合成凭证全文扫描。
6. 在 `backend/` 执行 `go generate ./cmd/server` 后重跑第 1 步。预期新增及 MCP 回归全部 PASS。核对旧 JWT `GET /api/v1/keys` 的完整值读取仍按原规则工作。在 Sub2API 根目录执行以下命令，检查暂存清单后提交。

   ```bash
   git add backend/cmd/server/wire_gen.go backend/internal/config/config.go backend/internal/handler/{desktop_oauth_handler,handler,wire,setting_handler}.go backend/internal/handler/dto/settings.go backend/internal/service/{settings_view,setting_public}.go backend/internal/server/router.go backend/internal/server/routes/desktop_oauth{,_test}.go backend/internal/server/middleware/audit_log.go deploy/{config.example.yaml,.env.example,docker-compose.yml,docker-compose.local.yml,docker-compose.standalone.yml,docker-compose.dev.yml}
   git commit -m 'feat(api): expose scoped desktop API key export'
   ```

### 任务 3　网页同意与授权撤销

**文件**　新建 `frontend/src/api/desktopOAuth.ts`、`frontend/src/views/auth/DesktopOAuthAuthorizeView.vue`、`frontend/src/components/user/profile/ProfileDesktopAuthorizations.vue`、`frontend/src/views/auth/__tests__/DesktopOAuthAuthorizeView.spec.ts`、`frontend/src/components/user/profile/__tests__/ProfileDesktopAuthorizations.spec.ts`。修改 `frontend/src/router/index.ts`、`frontend/src/views/user/ProfileView.vue`、`frontend/src/types/index.ts`、`frontend/src/i18n/locales/{zh,en}/index.ts`。

1. 写 `DesktopOAuthAuthorizeView` 与 Profile 测试，覆盖未登录按原流程登录后回到原页、当前账号显示、等候预览时操作禁用、同意/拒绝各提交一次、请求失败留页、非法 loopback 跳转被拒绝、撤销只影响所选项。断言 JSX/Vue 渲染和浏览器网络里无 Key 数据。运行 `pnpm --dir frontend exec vitest run src/views/auth/__tests__/DesktopOAuthAuthorizeView.spec.ts src/components/user/profile/__tests__/ProfileDesktopAuthorizations.spec.ts`，预期因组件尚未创建而失败。
2. 参照 `MCPOAuthAuthorizeView.vue` 建立要求网页登录的 `/oauth/desktop/authorize`。调用预览后显示已登录账号和固定应用名，写明读取所有已有完整 Key、可调用模型并产生费用、授权最长 30 天。提供「允许导出」「取消」，取消回调 `access_denied`，通过时把 code/state 发给已验证的本机回调。复用站点登录和登录过程自有二次验证。页面使用 `Referrer-Policy: no-referrer`，凭证表单和回调不经第三方统计。
3. 在个人资料的安全区加入桌面授权列表。显示应用名称、创建时间、到期时间和状态。撤销后刷新该列表，说明已写入客户端的 Key 可在网站 Key 管理中单独停用或轮换。使用现有 `apiClient`。

   ```ts
   import { apiClient } from "./client";

   export interface DesktopAuthorization {
     client_id: "cr-switch-desktop";
     response_type: "code";
     redirect_uri: string;
     scope: "keys:export";
     state: string;
     code_challenge: string;
     code_challenge_method: "S256";
     resource: string;
   }

   export async function decideDesktopAuthorization(
     authorization: DesktopAuthorization,
     approved: boolean,
   ): Promise<string> {
     const { data } = await apiClient.post<{ redirect_url: string }>(
       "/user/desktop/authorize",
       {
         authorization,
         approved,
       },
     );
     return data.redirect_url;
   }
   ```

4. 重跑新增 Vue 测试、`pnpm --dir frontend exec vitest run src/views/auth/__tests__/MCPOAuthAuthorizeView.spec.ts src/views/auth/__tests__/MCPLoginRedirect.spec.ts`、`pnpm --dir frontend run typecheck` 与 `pnpm --dir frontend run check:i18n`。预期全部 PASS，网页不能通过 MCP 或其他账号撤销桌面授权。执行 `git add frontend/src/api/desktopOAuth.ts frontend/src/components/user/profile/ProfileDesktopAuthorizations.vue frontend/src/components/user/profile/__tests__/ProfileDesktopAuthorizations.spec.ts frontend/src/views/auth/DesktopOAuthAuthorizeView.vue frontend/src/views/auth/__tests__/DesktopOAuthAuthorizeView.spec.ts frontend/src/views/user/ProfileView.vue frontend/src/router/index.ts frontend/src/types/index.ts frontend/src/i18n/locales/{zh,en}/index.ts` 并核对暂存清单，再执行 `git commit -m 'feat(web): add desktop key export consent and revocation'`。

### 任务 4　桌面密码登录和会话存储

- 新建 `src-tauri/src/services/cloudrelay/{mod,api,credentials,session}.rs`、`src-tauri/src/commands/cloudrelay.rs`。
- 修改 `src-tauri/src/services/mod.rs`、`src-tauri/src/commands/mod.rs`、`src-tauri/src/store.rs`，实现在 `AppState` 中注入同一个 `Arc<CloudRelayService>`。任务 9 将 Tauri 命令和前端 wrapper 一起注册。测试放各模块的 `#[cfg(test)]`。系统凭证平台代码参考 `src-tauri/src/services/agy_account/keychain.rs` 和 `src-tauri/src/services/agy_account/keychain/linux.rs`。

1. 写 `cloudrelay_password_login_returns_pending_totp_without_persisting_password`、`cloudrelay_restore_refreshes_once`、`cloudrelay_rotated_refresh_is_committed_before_waiters_continue`、`cloudrelay_missing_keychain_keeps_session_in_memory`。用已有 Tokio/axum 与独立本地模拟 API，凭证存储替换为可注入的内存实现。检查两个并发请求遇到 `401`，只接受一次刷新，之后读到同一代访问令牌。模拟刷新返回成功但写钥匙串失败、网络超时和无 `refresh_token`。
2. 执行测试，确认 RED 来自会话 API 或存储行为缺失。

   ```bash
   CC_SWITCH_TEST_HOME="$(mktemp -d)" cargo test --locked --manifest-path src-tauri/Cargo.toml --lib cloudrelay_
   ```

3. 在 `api.rs` 加固定账号站点与禁用自动重定向的 HTTPS 客户端。单独定义管理 API 模型、敏感响应和供 IPC 序列化的 DTO。REST 检查 HTTP 及 `code == 0`。密码入口发 `POST /api/v1/auth/login`，请求 `{email,password}`。收到 `requires_2fa` 保存内存中的 `temp_token`，前端只收到需输验证码的状态。`POST /api/v1/auth/login/2fa` 发 `{temp_token,totp_code}`。用户 ID 取成功 `data.user.id`，恢复时以 `GET /api/v1/auth/me` 的 `data.id` 核对。`POST /api/v1/auth/refresh` 读取新令牌对和 `expires_in` 秒数。兼容初次登录仅返回访问令牌时缺少 `refresh_token` 与 `expires_in`，本次会话收到 `401` 后提示重登。密码退出按现有接口发送 `POST /api/v1/auth/logout`，有刷新令牌时随请求提交。公开配置只解析所需字段，容纳当前较大的公开响应。站点打开人机验证时显示原因及浏览器入口。在当前站点关闭人机验证的配置下，密码/TOTP 可直接使用。
4. 账号 API、浏览器授权 URL 和 OAuth resource 使用同一个 canonical origin 构造器。发行版固定 `https://vpsairobot.com`，测试构建从 `test-hooks` 注入测试站 HTTPS 源，本地模拟使用同一构造器的测试夹具。从该站点读取 `api_base_url`，空值取当次站点源。非空地址须为当前发行配置允许的 HTTPS 源，允许站点发布路径前缀，拒绝 userinfo、查询和 fragment。首版允许列表包含账号站点。只有原始模型 Key 可发往模型 API。目录查询与启用共享校验结果，原生适配器按表中规则拼接路径。
5. 实现 `credentials.rs` 的 `CredentialStore`，生产用 macOS Keychain、Windows Credential Manager、Linux Secret Service，测试由内存注入。刷新凭证按 `origin / user_id / login_kind` 保存，Key 按 `origin / user_id / key_id` 保存。分条存储，处理 Windows 条目长度上限。macOS 使用系统 API 或现有安全的标准输入路径，过长时返回凭证存储错误。系统命令参数只包含非秘密的条目标识。钥匙串不可用时告知本次会话只在内存，可查看和复制。启用前检查凭证可持久化，失败时沿用当前配置。刷新以账号会话 Mutex 串行，再核对已读令牌代次，保存新刷新令牌后放行剩余请求。在 `401` 后刷新并重试原请求一次。无效授权回登录状态，`429` 和超时保留可恢复状态。刷新请求结果不明时提示重新登录，避免重放已消费的刷新令牌。

   ```rust
   pub trait CredentialStore: Send + Sync {
       fn load(&self, reference: &str) -> Result<Option<String>, crate::error::AppError>;
       fn store(&self, reference: &str, value: &str) -> Result<(), crate::error::AppError>;
       fn remove(&self, reference: &str) -> Result<(), crate::error::AppError>;
   }
   ```

6. 重跑第 2 步和 `cargo fmt --manifest-path src-tauri/Cargo.toml -- --check`，预期所有新用例通过。提交任务文件。

   ```bash
   git add src-tauri/src/services/cloudrelay src-tauri/src/commands/cloudrelay.rs src-tauri/src/services/mod.rs src-tauri/src/commands/mod.rs src-tauri/src/store.rs
   git commit -m 'feat(cloudrelay): add password session and system credentials'
   ```

### 任务 5　全量同步和账号隔离

- 新建 `src-tauri/src/services/cloudrelay/catalog.rs`、`src-tauri/tests/integration/cloudrelay_sync.rs`。
- 修改 `src-tauri/src/services/cloudrelay/{mod,api,credentials,session}.rs`、`src-tauri/src/commands/cloudrelay.rs`、`src-tauri/tests/integration/main.rs`。

1. 用 205 条合成 Key 写 `cloudrelay_sync_paginates_all_and_preserves_zero`、`cloudrelay_page_error_keeps_last_complete_snapshot`、`cloudrelay_relogin_ignores_previous_generation`、`cloudrelay_same_id_two_accounts_remain_isolated`、`cloudrelay_sync_repeated_rename_keeps_stable_id`。夹具包含相同显示名、停用、过期、未分组、未知平台、`0` 倍率、零条 Key、多页中途超时及切换账号时迟到的第一页。另用相同夹具核对两种 HTTP 凭证模式的归一化结果。
2. 执行以下过滤测试，确认 RED 缺失分页或隔离行为。

   ```bash
   CC_SWITCH_TEST_HOME="$(mktemp -d)" cargo test --locked --manifest-path src-tauri/Cargo.toml --features test-hooks --test integration cloudrelay_sync
   ```

3. 对密码会话请求 `GET /api/v1/keys?page=1&page_size=100&sort_by=id&sort_order=asc`，对浏览器会话请求 `/api/v1/desktop/keys`，使用同一分页参数。浏览器页核对 `data.account.id`。密码页的归属通过 `/api/v1/auth/me` 已核对的 JWT 和会话代次确认，再校验列表项的 `user_id`。业务状态成功后按 `data.pages` 取完，核对页码、`total` 与 ID 去重后的数量。页间结果变化时重试一次整轮。遍历时保留 `group:null`，读 `name`、`key`、`status`、`expires_at` 和 `group.{name,platform,rate_multiplier,claude_code_only,fallback_group_id,allow_messages_dispatch}`。账号及 Key ID 转成字符串发给 IPC，避免 JavaScript 大整数舍入。倍率在 Rust 转成十进制展示字符串。

   ```rust
   #[derive(serde::Serialize)]
   #[serde(rename_all = "camelCase")]
   pub struct KeyMetadata {
       pub id: String,
       pub name: String,
       pub group_name: Option<String>,
       pub platform: Option<String>,
       pub group_rate_multiplier: Option<String>,
       pub masked_key: String,
   }
   ```

4. 把完整响应作为暂存结果。先写带版本号的系统凭证条目，再用 `DeviceStore::for_device().file("cloudrelay-state.json")` 原子提交账号代次、密钥引用和元数据。重启恢复按提交代次读取。失败时保留上次快照并回收暂存项。系统凭证服务不可用时，本次会话的独立内存目录仍可查看和复制。页面提示恢复系统凭证服务后再次同步才能启用，内存目录随进程退出释放。供应商 ID 使用任务 6 的 `cloudrelay_card_id`。同一次同步只发布一组变更，按代次拒绝晚到的旧账号响应。未观察到的旧 Key 停止在列表里提供新启用，保持已有经用户启用的记录。在后端校验当前账号后通过 `arboard` 完成主动复制，命令仅返回操作状态。
5. 重跑第 2 步，验证 205 条只提交一次，部分页失败时保留上次结果，旧账号查不到当前 Key。提交目录及测试。

   ```bash
   git add src-tauri/src/services/cloudrelay src-tauri/src/commands/cloudrelay.rs src-tauri/tests/integration/main.rs src-tauri/tests/integration/cloudrelay_sync.rs
   git commit -m 'feat(cloudrelay): sync complete account key snapshots'
   ```

### 任务 6　生成各客户端的 CloudRelay 供应商卡片

**文件**

- 新建 `src-tauri/src/services/cloudrelay/compatibility.rs`、`src-tauri/src/services/cloudrelay/providers.rs`。
- 修改 `src-tauri/src/services/cloudrelay/{mod,catalog}.rs`、`src-tauri/src/provider.rs`、`src-tauri/src/services/provider/mod.rs`、`src-tauri/src/services/model_fetch.rs`、`src-tauri/src/database/dao/providers.rs`。
- 测试在 `compatibility.rs`、`providers.rs` 同文件放置 `#[cfg(test)]`，场景集成测试放入 `src-tauri/tests/integration/cloudrelay_adapters.rs` 并在 `src-tauri/tests/integration/main.rs` 注册。

#### 6.1　写失败测试并运行

- `cloudrelay_compat_matrix_covers_all_apps` 遍历 `AppType::ALL`，断言 18 个应用都有路径、认证方式、应用限制与可预期结果。用 `claude_code_only=true` 且 `fallback_group_id=null` 验证只有 Claude Code 可用，OpenAI 组的 Messages 按 `allow_messages_dispatch` 校验。
- `cloudrelay_compat_requires_visible_text_model` 断言缺组、停用、到期、未知平台及无可用文本模型都可展示原因。覆盖 Gemini 原生模型目录、Antigravity 专用目录、Composite 按模型的协议，保留真实模型 ID 和 `0×`。
- `cloudrelay_compat_card_id_is_stable_and_account_scoped` 覆盖同 ID 跨账号、改名重同步、目录返回顺序变化。`cloudrelay_compat_import_is_list_only` 用空数据库及带用户配置的临时目录各执行一次，验证客户端文件逐字节一致、current 不变、托管卡无原值。
- `cloudrelay_compat_mid_batch_error_rolls_back` 在批量写入中途注入 SQL 错误。验证旧代次和已有 `is_current` 状态可见、没有部分客户端列表被更新，重启后一个快照能正常加载。

```bash
CC_SWITCH_TEST_HOME="$(mktemp -d)" cargo test --manifest-path src-tauri/Cargo.toml --lib cloudrelay_compat_
CC_SWITCH_TEST_HOME="$(mktemp -d)" cargo test --manifest-path src-tauri/Cargo.toml --features test-hooks --test integration cloudrelay_compat_
```

预期 RED 为缺少生成规则或列表导入触发客户配置写入。新增测试必须实际执行到断言。

#### 6.2　实现单一兼容性判定

Rust 使用同一份结果驱动卡片导入、可切换状态和启用前校验。基础结果从 Key 状态、有效期限及 `group` 开始，按网关平台、分组限制和当前客户端选择可用协议。优先使用客户端原生协议。已有路由仅在应用已经处于相应模式或用户自己切入时使用原有转换。网页 `UseKeyModal.vue:572` 可核对分组规则，具体请求以服务端 `backend/internal/server/routes/gateway.go:221` 和网关测试为准。对 fallback 或 Composite，按该模型与目标协议已有证据匹配。未知能力显示待验证，确认支持后再启用。

目录读取使用相应 Key，按受信 API 地址发送 `GET /v1/models`、`GET /v1beta/models` 或 Antigravity 的对应目录，保留有文本产出能力的真实模型。使用有限并发和带期限的本机目录缓存，并尊重 `Retry-After`。网关在部分分组返回兜底模型列表，目录数据还须满足由分组限制、网关路由和回归测试证实的协议与模型能力。复用 `services/model_fetch.rs` 的纯解析逻辑，CloudRelay 请求使用专用受信地址和无重定向策略。启用时目录不确定或已过期就重新验证。区分目录暂不可用、没有兼容模型和 Key 失效。兼容性探测只读，真实推理在发行前使用隔离测试 Key 验收。

| 客户端           | 原生请求协议与配置投影                                                                                                                                                                                                                                                                        |
| ---------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Claude Code      | Messages。`ANTHROPIC_BASE_URL` 为根地址或 `/antigravity`，`ANTHROPIC_AUTH_TOKEN` 保存模型 Key，客户端拼 `/v1/messages`。已有本地路由可在支持时选 Chat、Responses、Gemini。                                                                                                                    |
| Claude Desktop   | Messages。`ANTHROPIC_AUTH_TOKEN` 使用 Bearer，URL 使用客户端可拼接 Messages 的根地址，直连只选 `is_claude_safe_model_id` 认可的 ID。路由模型映射沿用现有界面，依平台与安装状态提示。                                                                                                          |
| Codex            | Responses。`config.toml` 自定义 `model_provider`、`wire_api="responses"`、`base_url` 以 `/v1` 为版本前缀，设置真实默认模型。临时投影的 `auth.OPENAI_API_KEY` 交给 `live/project/codex.rs`，由它在配置表写入 `experimental_bearer_token` 并保留独立的登录文件。已有路由支持 Chat 或 Messages。 |
| Gemini CLI       | Gemini Native。`GEMINI_API_KEY`、`GOOGLE_GEMINI_BASE_URL` 使用根地址或 `/antigravity`，由客户端追加 `/v1beta`。                                                                                                                                                                               |
| Grok Build       | Responses。原生 TOML 模型段 `api_backend="responses"`、`base_url=<根地址>/v1`、`api_key`。已有路由支持 Chat 或 Messages。                                                                                                                                                                     |
| OpenCode         | Chat、Responses、Messages、Gemini。依次使用 `@ai-sdk/openai-compatible`、`@ai-sdk/openai`、`@ai-sdk/anthropic`、`@ai-sdk/google` 和 `options.baseURL/apiKey`，按照 SDK 使用 `/v1` 或 `/v1beta`。                                                                                              |
| OpenClaw         | 四协议，使用 `api`、`baseUrl/apiKey`、`models[].id`，沿用 `openclaw_config.rs` 和已有协议预设。                                                                                                                                                                                               |
| Hermes           | Chat、Responses、Messages，使用 `api_mode=chat_completions/codex_responses/anthropic_messages`、`base_url/api_key`、目录模型。                                                                                                                                                                |
| DeepSeek Harness | Chat、Responses、Messages，使用 `api`、`options.baseURL/apiKey`、`models`，按 `dsh_config.rs` 投影。                                                                                                                                                                                          |
| Kimi Code        | 四协议，使用 `provider.type=openai/openai_responses/anthropic/google-genai`、`provider.base_url/api_key` 和模型映射，保留订阅登录。                                                                                                                                                           |
| MiniMax Code     | Chat、Responses、Messages，使用 `api`、`options.baseURL/apiKey`、`models`，按 `mcode_config.rs` 投影。                                                                                                                                                                                        |
| Pi               | 四协议，使用 `api`、`baseUrl/apiKey`、`models[].id`，复用 `pi_config/` 原生写入。                                                                                                                                                                                                             |
| WorkBuddy        | Chat，`url=<根地址>/v1/chat/completions`、`apiKey` 与真实模型 ID。每个真实模型只有一个原生槽位。                                                                                                                                                                                              |
| CodeBuddy        | Chat，`url=<根地址>/v1/chat/completions`、`apiKey` 与真实模型 ID。每张卡按所选真实模型投影一个原生记录。                                                                                                                                                                                      |
| ZCode            | Chat、Responses、Messages，使用 `kind=openai-compatible/openai/anthropic`、`options.baseURL/apiKey`，复用 `zcode_config.rs` 的自定义连接。                                                                                                                                                    |
| Antigravity      | Gemini 或 Chat。`gateway.wireProtocol=genai/openai` 和明确的 gateway 模型目录。Antigravity 分组的 Gemini 原生配置用根地址加 `/antigravity`。Chat 用站点网关根地址并校验该 Key 和模型支持。按 `live/project/agy.rs` 交给客户端追加版本。按现有适配器提示启用 Enterprise Gateway 或重启。       |
| Oh My Pi         | 四协议，使用 `api`、`baseUrl/apiKey`、`models[].id`，复用 `omp_config.rs`。                                                                                                                                                                                                                   |
| Copilot CLI      | BYOK Chat、Responses、Messages，使用 `type=openai/anthropic`、`wireApi` 和 `models[].wireModel`。允许可信原生模型别名，线上请求仍用真实 ID。启用后提供 `/model` 操作提示。                                                                                                                    |

表中四协议为 Chat、Responses、Messages、Gemini。除客户端自行追加版本的路径外，按各 writer 已有预设确认版本拼接。对每个适配器抓取合成请求并断言最终 URL、认证头与模型 ID。Dsh、MiniMax Code、OpenClaw、Pi、Oh My Pi 使用已有协议字段值 `openai-completions`、`openai-responses`、`anthropic-messages`，支持 Gemini 的应用使用 `google-generative-ai`。核对各客户端所需的模型字段，缺失时遵循已有原生默认值。

#### 6.3　实现身份与列表导入

输入为规范化的 account origin、字符串账号 ID、字符串服务端 Key ID。每个客户端按 `(app, id)` 复用同一个逻辑身份。模型名不参与哈希，也不进入身份字段。重复同步更新托管记录和元数据，只有存在本机所有权的记录才可覆盖。

```rust
use std::fmt::Write as _;
use sha2::{Digest, Sha256};

fn cloudrelay_card_id(origin: &str, account_id: &str, key_id: &str) -> String {
    let identity = serde_json::to_vec(&(origin, account_id, key_id))
        .expect("string tuple serializes to JSON");
    let digest = Sha256::digest(identity);
    let mut card_id = String::from("cr-");
    for byte in &digest[..24] {
        write!(card_id, "{byte:02x}").expect("writing to String succeeds");
    }
    card_id
}
```

整批更新托管卡时沿用 `ProviderService::add_without_switching` 的仅存列表语义。现有 `Database::save_provider` 逐条持有连接锁并开启事务。提取接收 `&Transaction` 的写行逻辑，让普通保存和 CloudRelay 批量更新共享，整个批次只开一次事务并保留 `is_current`。校验模板形状后保存纯元数据及无密钥模板。真实凭证在启用时交给各客户端 validator，覆盖 DeepSeek Harness 等要求凭证的客户端。库内生成的条目没有可被写入原生的假 Key。

同一提交锁下先暂存钥匙串和设备代次，再提交 SQLite 批次并标为可见。记录待提交代次，重启能基于数据库事务实际结果完成提交或清理暂存。查询与切换只使用已提交代次；数据库投影缺失时依据已提交代次重建。适配器以设备侧托管记录校验身份与端点。`ProviderMeta.cloudrelay` 保留四项显示字段，倍率为可空值并保留零。成本估算继续读取独立的 `billingMultiplier`。同一账号改名或变更分组后维持身份。如果已启用的 Key 值或网关配置变更，标记需重新启用，用户确认后更新对应原生写入版本。

#### 6.4　验证并提交

重跑 6.1。预期可用组合的渲染配置通过现有 validator，协议不明确的组合未发生客户端写入。

```bash
git add src-tauri/src/services/cloudrelay/{mod,catalog,compatibility,providers}.rs src-tauri/src/provider.rs src-tauri/src/services/model_fetch.rs src-tauri/src/services/provider/mod.rs src-tauri/src/database/dao/providers.rs src-tauri/tests/integration/{main,cloudrelay_adapters}.rs
git commit -m "feat: project CloudRelay keys into agent provider lists"
```

### 任务 7　通过客户端正常入口启用和切换 Key

**文件**

- 新建 `src-tauri/src/services/cloudrelay/placements.rs`，修改同目录 `{mod,providers,catalog,session}.rs`。
- 修改 `src-tauri/src/commands/{provider,model_fetch,stream_check,failover}.rs`、`src-tauri/src/services/provider/{mod,live,pi,omp,agy_direct,copilot_direct}.rs` 和 `src-tauri/src/services/proxy.rs`。
- 修改 `src-tauri/src/{codebuddy_config,workbuddy_config,claude_desktop_config,tray}.rs`、`src-tauri/src/mode/{controller,operation}.rs`、`src-tauri/src/proxy/{forwarder,server,handler_context}.rs`、`src-tauri/src/live/engine.rs`。沿用各客户端的配置投影。
- 核对 `src-tauri/src/database/backup.rs`、`src-tauri/src/services/{webdav_sync,s3_sync}.rs` 的导出和还原路径。
- 测试 `src-tauri/tests/integration/cloudrelay_adapters.rs` 及各特殊原生 writer 就近测试。

#### 7.1　写故障和切换测试并运行

- `cloudrelay_activation_uses_real_model_and_one_target` 给两个账号与多个客户端各建同名 Key。切换其中一张后客户端回读命中选中的 Key 和真实模型，其他文件及 current 指针保留原值。
- `cloudrelay_activation_model_slot_compares_owner_and_value` 逐一测试 WorkBuddy、CodeBuddy 用户槽位冲突、从 Key A 正常切换到 Key B、外部修改和写入失败。拒绝或失败时文件和托管所有权保持原状。
- `cloudrelay_activation_preserves_enabled_placement_after_logout` 验证直连和路由在退出账号并重启后能继续使用，后续读回和导出不出现合成密钥。撤掉最后一个启用位置后释放本机凭证。测试手动路由和托盘入口、缺少凭证、跨账号及以失败的原生写入触发恢复。
- `cloudrelay_activation_copilot_and_unsupported_modes` 区分 Copilot 供应商写入和模型选中，验证 Claude Desktop 支持检测、Antigravity 专用前缀与不会跨模式自动启动代理。
- `cloudrelay_activation_blocks_wrong_origin_and_remote_peer`、`cloudrelay_activation_live_reads_and_backups_redact_key` 用合成 Key 覆盖数据库及 WAL、首次写入备份、启动回读、重复列表查询、导出、还原旧 SQL 和 WebDAV/S3。伪造 `ProviderMeta`、改写 host、加入局域网代理请求都要拒绝使用该凭证。

```bash
CC_SWITCH_TEST_HOME="$(mktemp -d)" cargo test --manifest-path src-tauri/Cargo.toml --features test-hooks --test integration cloudrelay_activation_
```

预期 RED 为原生启用缺托管凭证解析，或者同模型竞争写入没有归属保护。

#### 7.2　在正式启用点解析并注入凭证

复用 `switch_provider`、`add_provider_to_live_config`、托盘和现有 per-app 锁。先用本机登记校验托管 ID、站点、账号、目标协议、有效模型与启用权限，再在写动作内部生成短命 native 配置。生效状态按客户端原生能力返回，Copilot 写入完成后由用户用 `/model` 选模型。真实 Key 只进入目标 Agent 的私有文件或上游鉴权头。同步和启用冲突时按既有锁或世代检查处理，失败回滚写入及凭证引用。

`placements.rs` 在 `DeviceStore` 中记录已成功生效的账号、客户端、原生位置、模式、URL 与凭证引用。先建立可恢复的写入意图，核对原生写入后提交引用。核心密钥在系统凭证存储中，暂存写入沿用私有文件权限。退出按账号代次取消请求和撤销会话，清空目录和不再引用的 Key。已生效直连、路由和聚合仅保留运行、恢复和禁用需要的本机记录及凭证引用，对外展示「已启用的 CloudRelay 配置」。旧账号名称、分组和勋章从通用供应商列表移除。当前账号目录及复制接口只查当前会话。远端撤销请求暂时失败时报告本机退出结果及网页撤销入口。

已存在的本地路由在发出上游请求前解析凭证，绑定预先核验的 CloudRelay HTTPS 地址并禁用重定向。对使用托管 Key 的代理请求检查实际连接对端为同机，或通过现有客户端认证。沿用 Claude Desktop 的代理 token、现有转换与 failover 链，未满足本机访问条件的实例返回受控错误。切出路由、启动恢复及托盘操作使用同一凭证检查。模型目录与用量探测通过受信任后端路径解析托管引用，通用 URL 编辑、复制配置和脚本入口缺乏该授权时拒绝使用托管凭证。

跨账号、原生列表回读和 SQL 还原均用设备登记中的 `(app, native_slot)` 识别已有的托管位置。`ProviderService::list`、`import_default_config`、累加式 `import_*_from_live` 和 Pi/Oh My Pi 回读只取字段白名单，保留原生设置的其他字段。`read_live_provider_settings` 返回脱敏结果。已有代理备份、首次写入快照和恢复意图用设备引用或加密存储保存所需的还原信息。测试扫描数据库、导出、缓存、日志和临时文件，合成 Key 只允许存在于预期的原生配置和私有暂存中。

#### 7.3　处理同一原生槽位的切换

WorkBuddy 借 `ccSwitchProviderId` 与设备登记校验模型槽位，CodeBuddy 由设备记录跟踪 `card_id → native_model_id`、上次写入的凭证引用和非秘密指纹。在原生写锁内取实况，比较归属、指纹与系统凭证对应的 Key。仅在内存进行 Key 比较。有本机拥有的 CloudRelay 槽位时，用任务 6 的同一真实模型 ID 替换内容，完成后提交新归属。发现非托管或已外改的值则返回冲突，保留文件。用客户端 writer 现有原子替换和状态恢复机制，原生回读保留卡片身份。同一模型的另一个 Key 仍留在 CR-Switch 的列表里，等待显式切换。

#### 7.4　验证并提交

重跑 7.1，额外复测相关 writer 和懒加载供应商列表。按 18 客户端矩阵核对每种最低可用组合，多协议组合由各协议的合成请求断言。预期原生配置只变化于选中的目标，失败返回的状态与文件落地结果一致。

```bash
CC_SWITCH_TEST_HOME="$(mktemp -d)" cargo test --manifest-path src-tauri/Cargo.toml --lib workbuddy_config::
CC_SWITCH_TEST_HOME="$(mktemp -d)" cargo test --manifest-path src-tauri/Cargo.toml --lib codebuddy_config::
git add src-tauri/src/commands/{provider,model_fetch,stream_check,failover}.rs src-tauri/src/services/cloudrelay/{mod,providers,catalog,session,placements}.rs src-tauri/src/services/provider/{mod,live,pi,omp,agy_direct,copilot_direct}.rs src-tauri/src/services/proxy.rs src-tauri/src/{codebuddy_config,workbuddy_config,claude_desktop_config,tray}.rs src-tauri/src/mode/{controller,operation}.rs src-tauri/src/proxy/{forwarder,server,handler_context}.rs src-tauri/src/live/engine.rs src-tauri/tests/integration/cloudrelay_adapters.rs
git commit -m "feat: activate CloudRelay keys through native agent adapters"
```

### 任务 8　通过系统浏览器取得桌面授权并同步

- 新建 `src-tauri/src/services/cloudrelay/browser.rs` 和 `src-tauri/tests/integration/cloudrelay_browser.rs`。
- 修改 `src-tauri/src/services/cloudrelay/{mod,api,session,catalog}.rs`、`src-tauri/src/commands/cloudrelay.rs`、`src-tauri/Cargo.toml`、`src-tauri/Cargo.lock`、`src-tauri/tests/integration/main.rs`。

1. 写 `cloudrelay_browser_port_pkce_and_state`、`cloudrelay_browser_cancel_and_timeout`、`cloudrelay_browser_restore_and_revoke`、`cloudrelay_browser_both_methods_sync_identical_keys`。用本地假账号服务器和模拟系统浏览器，覆盖收到不同 `state` 和重复回调、取消后迟到的回调、令牌轮换失败、公网能力关闭、退出和授权失效。两种入口用同一测试账号和 205 条夹具，断言完整值仅在系统凭证存储可读。
2. 执行下列过滤命令。预期 RED 出在系统浏览器授权或回调绑定缺失。

   ```bash
   CC_SWITCH_TEST_HOME="$(mktemp -d)" cargo test --locked --manifest-path src-tauri/Cargo.toml --features test-hooks --test integration cloudrelay_browser
   ```

3. `GET /api/v1/settings/public` 的 `desktop_keys_export_enabled` 为 `true` 时开放浏览器入口。在 Rust 绑定 `127.0.0.1:0`，构造具体 `redirect_uri`。通过已在锁文件中的 `getrandom` 0.3 生成独立 `state` 和 verifier。把下列参数用 URL builder 编码后交给 `tauri-plugin-opener`。`response_type=code`，`client_id=cr-switch-desktop`，`scope=keys:export`，`code_challenge_method=S256`，以及本次的 `redirect_uri`、`state`、`code_challenge`。从任务 4 的 canonical origin 构造 `resource` 与授权页。生产分别为 `https://vpsairobot.com/api/v1/desktop/keys` 和 `https://vpsairobot.com/oauth/desktop/authorize`。

   ```rust
   use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
   use sha2::{Digest, Sha256};

   fn new_pkce() -> Result<(String, String), getrandom::Error> {
       let mut random = [0u8; 32];
       getrandom::fill(&mut random)?;
       let verifier = URL_SAFE_NO_PAD.encode(random);
       let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
       Ok((verifier, challenge))
   }
   ```

4. 只接受该尝试的 GET `/oauth/cloudrelay/callback`。检查 loopback 对端、Host、短路径和一次性 `state`，对重复字段、请求过大和错误路径返回固定错误，不消费有效尝试。拒绝或取消立即结束本次等待，五分钟未完成关闭监听。成功取出 code 并关闭监听，向固定 token 端点提交任务 2 的表单。解析顶层 OAuth 令牌响应，从专用分页的 `data.account.id` 绑定账号。后续刷新与退出走桌面 OAuth 表单。窗口只收到本次尝试的状态与匿名标识。状态回调及轮询重入均只提交一次账号快照。
5. 重跑第 2 步。确认两个入口进入同一同步流程，浏览器错误不会污染之前的账号或成功快照。提交任务文件。

   ```bash
   git add src-tauri/Cargo.toml src-tauri/Cargo.lock src-tauri/src/commands/cloudrelay.rs src-tauri/src/services/cloudrelay src-tauri/tests/integration/main.rs src-tauri/tests/integration/cloudrelay_browser.rs
   git commit -m 'feat(cloudrelay): authorize full key sync in the system browser'
   ```

### 任务 9　启动登录、账号目录和四种勋章

- 新建 `src/lib/api/cloudrelay.ts`、`src/hooks/useCloudRelay.ts`、`src/components/cloudrelay/{CloudRelayPage,CloudRelayLoginDialog,CloudRelayKeyBadges}.tsx`。
- 修改 `src-tauri/src/lib.rs`、`src-tauri/src/commands/cloudrelay.rs`、`src/App.tsx`、`src/lib/{navigation,windowActivity}.ts`、`src/components/shell/Sidebar.tsx`、`src/components/providers/{ProviderCard,ProviderList}.tsx`、`src/types.ts`、现有八份 `src/i18n/locales/*.json`。
- 新建 `tests/components/CloudRelayPage.test.tsx`、`tests/components/CloudRelayLoginDialog.test.tsx` 和 `tests/components/CloudRelayKeyBadges.test.tsx`，扩展 `tests/components/ProviderList.test.tsx`、`tests/lib/windowActivity.test.ts`。

1. 写启动和表单测试。未登录且主窗口首次可见才打开，可按 Esc 选**稍后**，同一进程切回前台或重建 WebView 不重复，新进程再次提示。验证升级用户、托盘静默启动、深链接、已有欢迎弹窗、成功恢复、离线恢复、授权失效、错误密码或 TOTP、浏览器成功/取消。UI 测试以实际按钮、输入标签、焦点和状态变化断言。
2. 写目录和勋章测试。列表按 Key 名、分组、平台搜索，`0×` 和缺省值不同，四种图标和文字标签存在。覆盖同步中、部分失败保留结果、空目录、未分组、兼容性原因及重新同步。复制通过调用仅返回状态的命令，启用经既有客户端切换入口。迁移或退出后旧账号内容不出现在 React Query 目录缓存。
3. 运行下列命令。预期 RED 来自入口、可访问名称或列表行为缺失。

   ```bash
   pnpm test:unit tests/components/CloudRelayPage.test.tsx tests/components/CloudRelayLoginDialog.test.tsx tests/components/CloudRelayKeyBadges.test.tsx tests/components/ProviderList.test.tsx tests/lib/windowActivity.test.ts
   ```

4. 注册并封装 `cloudrelay_get_status`、`cloudrelay_acknowledge_startup_prompt`、`cloudrelay_login_password`、`cloudrelay_verify_totp`、`cloudrelay_start_browser_login`、`cloudrelay_cancel_login`、`cloudrelay_sync_keys`、`cloudrelay_logout`、`cloudrelay_copy_key`。状态包含会话状态、能力、同步代次、脱敏目录和当前待处理授权。先订阅状态变更，再读取当前状态。目录数据按账号代次缓存，退出及切换账号时取消请求并失效旧目录及 18 个客户端的供应商查询。密码和验证码由当次表单直接调用 IPC，保留在短暂输入状态，提交或关闭后清空。TanStack Query 仅保存脱敏状态，错误用现有翻译和稳定错误码。
5. 将 `cloudrelay` 加入 `GlobalPage` 和 `Sidebar` 的常驻入口，`App.tsx` 通过现有全局视图渲染目录。登录弹窗由会话恢复结果及窗口可见性控制。`windowActivity.ts` 在拿到原生初始状态前标记 `unknown`，随后同步可见性订阅，复用 show/hide 事件和最小化检测。桌面后端保存进程内提醒确认标志，显示后确认，避免轻量模式重建 WebView 重复。与深链接导入和欢迎弹窗协调，提醒关闭后焦点回到 CloudRelay 入口。
6. 在 CloudRelay 页面和 `ProviderCard` 复用 `CloudRelayKeyBadges`。钥匙、层叠、方格、计算器分别对应名称、分组、平台、基础倍率。沿用现有 `Badge`、主题色及焦点样式，在窄窗口换行，图标用 `aria-hidden`。显式处理空值，让 `0×` 正常展示。

   ```tsx
   const multiplier = metadata.groupRateMultiplier;
   const multiplierLabel = multiplier == null ? "—" : `${multiplier}×`;

   return (
     <Badge variant="outline" className="gap-1 bg-amber-500/10">
       <Calculator aria-hidden="true" className="size-3" />
       {t("cloudrelay.badges.groupRate", { value: multiplierLabel })}
     </Badge>
   );
   ```

   供应商卡片避免重复显示名称。增加分组、平台搜索字段。托管卡显示由当前账号或保留配置管理的状态，提供现有启用动作。分组、平台、密钥和 API 站点由同步管理。附上模型选择、重启或原生连接状态提示。新增八语言条目覆盖登录、TOTP、浏览器、人机验证、键状态、同步、退出、勋章和失败原因。

7. 重跑第 3 步，补跑注册一致性、翻译、供应商卡片及类型校验。以现有 Playwright 或桌面窗口验证窄宽和宽窗口、明暗主题、键盘聚焦、勋章换行。

   ```bash
   pnpm test:unit tests/config/localeParity.test.ts tests/lib/registeredCommands.test.ts tests/components/ProviderCardActions.test.tsx
   pnpm typecheck
   pnpm knip
   git add src-tauri/src/lib.rs src-tauri/src/commands/cloudrelay.rs src/App.tsx src/components/cloudrelay src/components/providers/{ProviderCard,ProviderList}.tsx src/components/shell/Sidebar.tsx src/hooks/useCloudRelay.ts src/i18n/locales src/lib/{navigation,windowActivity}.ts src/lib/api/cloudrelay.ts src/types.ts tests/components/CloudRelay{Page,LoginDialog,KeyBadges}.test.tsx tests/components/ProviderList.test.tsx tests/lib/windowActivity.test.ts
   git commit -m 'feat(ui): surface CloudRelay sign-in and key badges'
   ```

### 任务 10　在测试站验收并记录两仓发布证据

- 验收桌面端前端、Rust 和两仓完整集成。验收记录包括两仓提交、构建 ID、操作系统和客户端版本、测试日期及脱敏场景。按 `docs/maintenance/upstream-sync.md` 记录桌面包校验信息。

1. 从桌面工作树运行下列检查。预期新旧用例均通过，源代码与打包流程通过检查。将实际失败和未覆盖的环境写进验收记录。

   ```bash
   pnpm install --frozen-lockfile
   pnpm test:unit
   pnpm typecheck
   pnpm knip
   pnpm format:check
   CC_SWITCH_TEST_HOME="$(mktemp -d)" cargo nextest run --manifest-path src-tauri/Cargo.toml --profile ci
   CC_SWITCH_TEST_HOME="$(mktemp -d)" cargo test --locked --manifest-path src-tauri/Cargo.toml --features test-hooks --test integration cloudrelay_
   ```

2. 用 `test-hooks` 构建桌面测试版，注入与服务端 `DESKTOP_OAUTH_PUBLIC_ORIGIN` 相同的测试站受信 HTTPS 源。构建时读取 `CR_SWITCH_CLOUDRELAY_TEST_ORIGIN`。用密码、密码加 TOTP、系统浏览器分别同步同一账号，并用 205 条合成 Key 核对跨页、完整值、名称、分组、平台、倍率、停用、未分组和空账号。模拟并发续期、拒绝授权、网页撤销、无桌面授权开关、离线启动和账号切换。控制台、导出、运行日志及测试报告均用脱敏夹具检查。

   ```bash
   CR_SWITCH_CLOUDRELAY_TEST_ORIGIN="${CR_CLOUDRELAY_STAGING_ORIGIN:?填入测试站 HTTPS 源}" \
     pnpm tauri build --debug --no-bundle --features test-hooks
   ```

3. 按任务 6 的 18 个客户端矩阵验收已安装和已有配置场景。逐个比对同步前后原生文件、启用后生成的原生配置与一次最小模型请求。每个适配器至少记录一个受支持操作系统上的真实客户端成功证据。各构建平台验证系统凭证读写和应用重启。在 WorkBuddy、CodeBuddy 用同一模型通过两条 Key 分别请求，核对切回后的生效值，Copilot CLI 在 `/model` 选取后执行请求。
4. 用本机合成 Key 验证备份边界。检查 SQLite、WAL、普通 SQL 和 WebDAV/S3 同步包、原生配置回读、IPC、代理和故障恢复。退出后使用已启用 Agent，验证新的登录不显示旧账号数据。对内容覆盖、快照一致性或授权隔离失败先补用例再修复。
5. CloudRelay 先通过迁移并部署。核对运行容器的 `DESKTOP_OAUTH_PUBLIC_ORIGIN=https://vpsairobot.com` 和生效的 `DESKTOP_OAUTH_ENABLED=true`，匿名探测公开能力，再用授权测试账号验收密码和浏览器的完整导入。两条路径均通过后发布桌面候选包。回滚可关闭桌面导出，保留网页撤销入口。生产发布单独按仓库流程交付。

   ```bash
   curl --fail --silent --show-error https://vpsairobot.com/api/v1/settings/public \
     | jq -e '.data.desktop_keys_export_enabled == true'
   ```
