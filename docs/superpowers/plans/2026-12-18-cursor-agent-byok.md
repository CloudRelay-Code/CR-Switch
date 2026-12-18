# Cursor 桌面 Agent 第三方 API Key 代理 Implementation Plan

**Goal:** 从 CR-Switch 启动使用第三方模型的 Cursor 桌面 Agent，保留单渠道原生选模，在 Auto 下支持经授权的多卡切换，并能证明工具回传和实际扣量归属。

**Architecture:** React 负责配置和展示，Tauri 负责客户端身份、授权、密钥与子进程生命周期。现有 Go 辅助程序新增独立的 `agent` 命令，本地处理目录和两类 Agent RPC，复用网关的四种上游转换、评分和冷却。启动前先用无密钥模式验证进程级接入，桌面入口与对外网关保持隔离。

**Tech Stack:** React 18、TypeScript、Vitest、Tauri 2、Rust、Tokio、Go、Connect、Protocol Buffers、HTTP/2、SSE。

**Spec:** [桌面 Cursor Agent 自带密钥代理规格](../specs/2026-12-18-cursor-agent-byok-design.md)

## Global Constraints

- 目标为 macOS（arm64、x86_64）和 Windows（x86_64、arm64）上的本地 Cursor 桌面 Agent。只由 CR-Switch 显式启动，沿用原资料，不强退。
- 仅本次启动的 Cursor 进程树使用本机代理与临时证书。禁止修改系统代理、系统或用户根证书库、全局环境、Cursor 设置、登录态、权限、安装文件和终端配置。
- Cursor 原生菜单仅列单渠道。手选锁定卡和模型，允许该卡已授权的备用 Key。只有 Auto 或用户在 CR-Switch 明选的多卡模式可以跨卡。
- 只用明确勾选的卡、模型和 Key 槽。同卡优先。仅在可安全重放且尚无模型输出或工具调用时重试，取消、工具回传、部分输出和全部失败均禁止自动转官方。
- 支持 Chat Completions、Responses、Anthropic Messages、Gemini 原生协议。工具由 Cursor 按原权限执行，CR-Switch 不直接读写项目或运行模型指定的命令。
- 凭据沿用钥匙串或 CloudRelay 授权。密钥只通过匿名管道交给本机辅助进程。日志、用量、报错和测试制品不得包含密钥、对话、文件内容、工具参数、原始标头或证书私钥。
- 保留 Cursor 手动配置、个人 HTTPS 网关及 Grok Build CLI 现有语义。个人网关不开放桌面 RPC，不要求安装原助手或部署远端服务。
- 工具链沿用 Go 1.26.0（toolchain go1.26.11，CGO_ENABLED=0 打包）、Rust 1.95、Node 22.12.0、pnpm 10.12.3。新增协议依赖固定为 connectrpc.com/connect v1.19.1 和 google.golang.org/protobuf v1.36.11。
- 各平台分开取证。真实 Agent、实际供应商归属、工具回传、跨卡切换和恢复必须分别验证。自动化协议测试和交叉编译不能替代实机结论。

---

## 开始前

以下勾选项表示对应的工程工作已完成。原始代码块和预期报错保留为设计示例，实际接口、合并提交及验证范围以当前代码和[验收记录](../verification/2026-12-18-cursor-agent-byok.md)为准。相对路径从 CR-Switch 根目录解析。

- 3.5、3.6 的无密钥探针及自动化已完成。当前 Mac 的 Cursor 正在运行，Windows 连接超时，保留两端真实客户端的验证项。
- 11.2 已验证 macOS 本地测试包和各目标辅助程序。已修正 WorkBuddy 到期测试。此 PR 沿用现有工作流，macOS 静态路径覆盖检查仍有一项失败。Windows 安装、Linux Compose 及正式发布验证待执行。
- 11.4 已用合成客户端通过真实第三方 API 核对工具往返和计数。真实 IDE 的端到端结果仍待验证。

实施中补充了逐次授权。私有管道的 `authorize` 含本轮协议，`confirm` 在每次供应商请求前按轮次和槽重新核验授权及绑定。Go 先核对完整工具批次和终态，再发布成功记录。Rust 只在本机记录写入成功后报告连接协议。停止时先处理已确认请求的取消记录，再退出辅助程序。

```bash
export BYOK_SRC="${BYOK_SRC:-../cursor-byok}"
export BYOK_REF=5c12b1e6a3ce1280e0482959b3bfae1ae927f27c
git status --short --branch
git -C "$BYOK_SRC" cat-file -e "$BYOK_REF^{commit}"
git merge-base --is-ancestor d3633fb4179c35a469e655efef5e94a4f269e6c1 HEAD
go version
rustc --version
node --version
pnpm --version
```

优先顺序为 1 → 2 → 3（先证实本机客户端能接入），4 → 5（授权和安全切换），6 → 7 → 8（两类协议），9 → 10 → 11（集成、界面和验收）。4 与 6 可独立准备。每个编号是一个可单独验收的变更，协议用例只连接受控服务。示例代码中的包名依所在目录，使用 `gofmt` 与 `cargo fmt`，Go 的 `config`、`routing`、`model`、`externalapi` 均指 `github.com/CloudRelay-Code/CR-Switch/gateway/cursor/internal/` 下的同名包。`ai` 与 `av` 指 Task 6 生成的 `agent/wire/ai` 与 `agent/wire/av`。

## 文件和职责

| 文件或目录 | 责任 |
| --- | --- |
| `gateway/cursor/cmd/crs-cursor/agent.go`，`gateway/cursor/internal/agent/{pipe,proxy,dispatch}.go` | 独立命令、父进程管道、只对本次启动有效的网络入口 |
| `src-tauri/src/services/cursor_agent/{mod,launch,peer,profile,journal}.rs` | 进程管理、系统身份验证、配置授权及本机记录 |
| `gateway/cursor/internal/model/agent_plan.go`，`gateway/cursor/internal/externalapi/{agent,agent_sink}.go` | 单卡与 Auto 决策、逐槽尝试、流输出边界及固定轮次 |
| `scripts/packages/cursor_agent_schema.py`，`gateway/cursor/internal/agent/wire/` | 最小协议和可再生成 Go 类型，只在维护协议时需要生成工具 |
| `gateway/cursor/internal/agent/{catalog,inference,classic,transport}.go` | 单渠道菜单、客户端编排、旧版服务端编排、双向流与分离上下行 |
| `src-tauri/src/commands/cursor_agent.rs`，`src/lib/api/cursorAgent.ts` | 只接收渠道及槽引用、只返回允许展示的状态和统计 |
| `src/components/cursor/CursorAgentPanel.tsx`，`src/i18n/cursorAgent.ts` | 启停、渠道授权、Auto 顺序、状态和实际记录 |
| `docs/superpowers/verification/2026-12-18-cursor-agent-byok.md`，`docs/superpowers/verification/cursor-agent-sources.tsv` | 平台报告和新增源文件的逐项归属。旧版 84d292e 对照继续保留 |

### Task 1: 只对指定 RPC 生效的接入规则

**Files:**
- Create: `gateway/cursor/internal/agent/dispatch.go`
- Test: `gateway/cursor/internal/agent/dispatch_test.go`
- Reference: 源 `internal/mitm/{agent_transport,grok_services}.go`，`internal/backend/host.go:688–794`

**Interfaces:**
- Consumes: 由 TLS 连接校验的目标、请求方法和规范化的路径。
- Produces: `classify(host, method, path string) action`，取值 `tunnel`、`official`、`catalog`、`inference`、`classic`、`appendRPC` 或 `reject`。`host` 为小写 DNS 名，不带端口。

- [x] **1.1 写请求分类失败测试。** 认证域的判断在握手前完成，非目标域不解密。

```go
func TestDispatch(t *testing.T) {
    for _, c := range []struct{ host, method, path string; want action }{
        {"api2.cursor.sh","POST","/aiserver.v1.AiService/AvailableModels",catalog},
        {"api2direct.cursor.sh","POST","/agent.v1.AgentService/Run",classic},
        {"api2.cursor.sh","POST","/aiserver.v1.InferenceService/RunInference",inference},
        {"api2.cursor.sh","POST","/aiserver.v1.BidiService/BidiAppend",appendRPC},
        {"api2.cursor.sh","POST","/agent.v1.AgentService/RunNew",reject},
        {"api2.cursor.sh","GET","/auth/poll",official},
        {"authenticator.cursor.sh","POST","/oauth/token",tunnel},
        {"api2.cursor.sh.other.test","POST","/agent.v1.AgentService/Run",tunnel},
    } {
        if got := classify(c.host,c.method,c.path); got != c.want { t.Errorf("%+v got %d",c,got) }
    }
}
```

- [x] **1.2 运行** `(cd gateway/cursor && go test ./internal/agent -run '^TestDispatch$')`，预期缺少 `classify`。
- [x] **1.3 实现精确主机和方法表。** 初始主机取源 `isAgentAPIHost`。Task 3 若见其他 API 主机，仅在确认其属于上游 `grokAPIHost`、确实承载本机推理且补齐回归用例后逐一增加。禁止通配域名。源支持 `api2direct` 承载发往 `api2` 的请求。默认按 Task 2 严格同名校验，如实机确需这一个别名对，须单独验证 CONNECT 目标、SNI 与 authority 的完整组合，限定本地 RPC 并补上反向和跨站拒绝用例。

```go
type action uint8
const ( tunnel action = iota; official; catalog; inference; classic; appendRPC; reject )
func classify(host, method, path string) action {
    if host!="api2.cursor.sh" && host!="api2direct.cursor.sh" { return tunnel }
    svc, name, ok := strings.Cut(strings.TrimPrefix(path,"/"),"/")
    if !ok { return official }
    switch svc {
    case "aiserver.v1.AiService":
        switch name {
        case "AvailableModels", "GetUsableModels", "GetDefaultModel":
            if method=="POST" { return catalog }
            return reject
        }
    case "aiserver.v1.InferenceService":
        if method=="POST" {
            switch name { case "RunInference","RunInferenceSSE","RunInferencePoll","Stream": return inference }
        }
        return reject
    case "agent.v1.AgentService":
        if method=="POST" {
            switch name { case "Run","RunSSE","RunPoll": return classic }
        }
        return reject
    case "aiserver.v1.BidiService":
        if method=="POST" && name=="BidiAppend" { return appendRPC }
        return reject
    }
    return official
}
```

- [x] **1.4 复跑 1.2**，期望 8 个分支匹配。`official` 只是转发候选。Task 2 仅向原目标转发已确认的非推理方法，其他推理前缀和不明上传一律拒绝。
- [x] **1.5 提交。**

```bash
git add gateway/cursor/internal/agent/dispatch{,_test}.go
git commit -m "feat(cursor): classify local desktop RPCs separately from gateway traffic"
```

### Task 2: 辅助进程、回环入口和无密钥检查模式

**Files:**
- Create: `gateway/cursor/cmd/crs-cursor/agent.go`，`gateway/cursor/internal/agent/pipe.go`，`gateway/cursor/internal/agent/proxy.go`
- Modify: `gateway/cursor/cmd/crs-cursor/main.go:23–37` 的帮助文本
- Test: `gateway/cursor/cmd/crs-cursor/agent_test.go`，`gateway/cursor/internal/agent/proxy_test.go`

**Interfaces:**
- Consumes: `localCommands map[string]func(io.Reader,io.Writer) error`，Task 1 的 `classify`。
- Produces: `agent.Serve(in io.Reader,out io.Writer) error`，`type Ask func(context.Context,string,any,any) error`，`type Peer func(context.Context,uint16,uint16) bool`，`start(ctx context.Context,peer Peer,local http.Handler) (*instance,error)`。`instance` 持有监听器、连接集合、仅公有 PEM 和 `Close() error`。`local` 在检查模式只报告 RPC 类型并拒绝推理。

- [x] **2.1 写 EOF、非法输入和身份拒绝测试。**

```go
func TestAgentRejectsExtraArguments(t *testing.T) {
    if err:=run([]string{"agent","--listen=0.0.0.0"},strings.NewReader(""),io.Discard); err==nil {
        t.Fatal("accepted a network override")
    }
}
func TestAgentLifetime(t *testing.T) {
    var out bytes.Buffer
    err:=run([]string{"agent"},strings.NewReader("{\"kind\":\"check\"}\n"),&out)
    if err!=nil || !strings.Contains(out.String(),"\"ready\"") ||
        strings.Contains(out.String(),"PRIVATE KEY") { t.Fatal("bad ready or EOF") }
}
```

```go
func TestPeerDenied(t *testing.T) {
    s,err:=start(t.Context(),func(context.Context,uint16,uint16)bool{return false},http.NotFoundHandler())
    if err!=nil { t.Fatal(err) }
    defer s.Close()
    c,err:=net.DialTimeout("tcp",s.ln.Addr().String(),time.Second)
    if err!=nil { t.Fatal(err) }
    defer c.Close()
    c.SetDeadline(time.Now().Add(time.Second))
    fmt.Fprint(c,"CONNECT api2.cursor.sh:443 HTTP/1.1\r\nHost: api2.cursor.sh:443\r\n\r\n")
    line,_:=bufio.NewReader(c).ReadString('\n')
    if strings.Contains(line," 200 ") { t.Fatal("unowned socket was accepted") }
}
```

- [x] **2.2 运行** `(cd gateway/cursor && go test ./cmd/crs-cursor ./internal/agent -run 'TestAgent|TestPeer')`，预期 `unknown command` 或 `start` 未定义。
- [x] **2.3 写协议和生命周期。** 新命令通过已有注册表进入，stdin/stdout 每行一个 UTF-8 JSON，首帧仅 `check` 或 `start`。本任务只启用 `check`，Task 9 接通 `start`。枚举及负载如下，示例均无凭据。

```go
// cmd/crs-cursor/agent.go
func init() { localCommands["agent"] = agent.Serve }
```

```go
// internal/agent/pipe.go
type frame struct {
    Kind string `json:"kind"`
    ID uint64 `json:"id,omitempty"`
    Data json.RawMessage `json:"data,omitempty"`
}
type Ask func(context.Context,string,any,any) error
type Peer func(context.Context,uint16,uint16) bool
func scanFrames(in io.Reader, handle func(frame) error) error {
    s:=bufio.NewScanner(in)
    s.Buffer(make([]byte,4096),4<<20)
    for s.Scan() {
        var f frame
        if json.Unmarshal(s.Bytes(),&f)!=nil || f.Kind=="" { return errors.New("invalid_frame") }
        if err:=handle(f); err!=nil { return err }
        if f.Kind=="stop" { return nil }
    }
    if s.Err()!=nil { return errors.New("control_read_failed") }
    return nil
}
```

| 方向 | kind | data 和响应规则 |
| --- | --- | --- |
| 父 → 子 | check / start / stop | 首帧选择模式。stop 或 EOF 取消根上下文，关闭隧道与请求 |
| 子 → 父 | ready | `{port,certPem}`。只含本次回环端口和公有证书，Rust 内部消费 |
| 子 → 父 → 子 | peer / reply | `{clientPort,proxyPort}` → `{allow}`。每条新连接检查一次，超时或旧 ID 拒绝 |
| 子 → 父 | seen | `{protocol,method}`。只使用预定枚举，不输出未知路径和请求内容 |
| 子 → 父 → 子 | catalog / reply | 取已批准菜单项及 Auto 配置，不取 Key |
| 子 → 父 → 子 | authorize / reply | `{turn,revision,selection,channelIds,locked}` → 仅本轮获批的 `config.Snapshot`。拒绝用 `{denied:true}`，该帧不能转交 WebView |
| 子 → 父 | observation / endTurn / stopped | Task 9 的记录、释放本轮选择的 `{turn}` 或关闭完成标志 |

```go
// 每次请求分配独立 id。只有读循环调用 deliver，输出用一把锁串行化。
type bus struct {
    seq atomic.Uint64
    pending sync.Map
    mu sync.Mutex
    out io.Writer
    done <-chan struct{}
}
func (b *bus) emit(f frame) error {
    b.mu.Lock(); defer b.mu.Unlock()
    return json.NewEncoder(b.out).Encode(f)
}
func (b *bus) deliver(f frame) {
    if v,ok:=b.pending.LoadAndDelete(f.ID); ok { v.(chan frame)<-f }
}
func (b *bus) ask(ctx context.Context, kind string, q,a any) error {
    data,err:=json.Marshal(q); if err!=nil { return err }
    id:=b.seq.Add(1); ch:=make(chan frame,1)
    b.pending.Store(id,ch); defer b.pending.Delete(id)
    if err=b.emit(frame{Kind:kind,ID:id,Data:data}); err!=nil { return err }
    select {
    case r:=<-ch: return json.Unmarshal(r.Data,a)
    case <-ctx.Done(): return ctx.Err()
    case <-b.done: return io.EOF
    case <-time.After(5*time.Second): return errors.New("parent_timeout")
    }
}
```

- [x] **2.4 实现受限监听器。** 在 `Serve` 的首帧分支调用 `start`，先发送 ready 再继续读 reply。检查模式的处理器调用 `emit` 发 seen 后返回 `503`，不向供应商或官方发送待测推理。用下列判断约束每条连接。

```go
func allowed(ctx context.Context,c net.Conn,peer Peer) bool {
    src,ok:=c.RemoteAddr().(*net.TCPAddr); if !ok || !src.IP.IsLoopback() { return false }
    dst,ok:=c.LocalAddr().(*net.TCPAddr)
    return ok && dst.IP.Equal(net.IPv4(127,0,0,1)) && peer(ctx,uint16(src.Port),uint16(dst.Port))
}
func localRequest(r *http.Request, host string) bool {
    return r.TLS!=nil && strings.EqualFold(r.TLS.ServerName,host) &&
        strings.EqualFold(strings.TrimSuffix(r.Host,":443"),host) &&
        r.Method!="CONNECT" && !r.URL.IsAbs() && r.URL.User==nil &&
        r.URL.RawPath=="" && path.Clean(r.URL.Path)==r.URL.Path
}
```

实现参照固定源 `internal/mitm/agent_transport.go:21–81` 的单连接 listener 和 Go `http.Server`，只借用协商 HTTP/2 与 HTTP/1.1 的方法。`net.Listen("tcp4","127.0.0.1:0")` 成功后逐个校验 `allowed`。仅支持合法的 CONNECT，拒绝自身、私网、回环和任意管理端点。非目标域只按原目标建立字节隧道。检查 IP 与实际拨号使用同一次解析结果。对精确 API 主机使用 Go `crypto/x509.CreateCertificate` 创建本次进程短期证书，限定 DNS 名、TLS 服务端用途和最小 TLS 1.2，私钥不离开进程。不要导入系统信任，不能关闭校验。共域非 Agent 方法只转原 TLS 目的地，不能从请求头选择上游，禁用重定向。遇到不匹配的 authority、未知推理、嵌套 CONNECT 或假冒来源立即拒绝。关停时用 `sync.Once` 同时清理普通连接和被接管的连接。

- [x] **2.5 复跑 2.2 并用竞态检查测试断流。**

```bash
(cd gateway/cursor && go test -race -count=1 ./cmd/crs-cursor ./internal/agent)
```

预期父管道关闭后进程退出，端口可重新绑定。反向核对 `serve` 仍对桌面 RPC 返回 404 或鉴权拒绝。
- [x] **2.6 提交。**

```bash
git add gateway/cursor/cmd/crs-cursor/{agent,agent_test,main}.go gateway/cursor/internal/agent/{pipe,proxy,proxy_test}.go
git commit -m "feat(cursor): scope desktop proxy to a supervised local session"
```

### Task 3: 先证实两端可按进程接入

**Files:**
- Create: `src-tauri/src/services/cursor_agent/{mod,launch,peer}.rs`，`src-tauri/src/services/cursor_agent/launch_tests.rs`
- Modify: `src-tauri/src/services/mod.rs:13–16`，`src-tauri/src/services/cursor_tools.rs:36–61`
- Test: `src-tauri/src/services/cursor_agent/launch_tests.rs`
- Reference: `src-tauri/src/codex_desktop/launch/identity.rs:94–165`、`src-tauri/src/services/desktop_apps/windows.rs:557–602`

**Interfaces:**
- Consumes: Task 2 的 `check`、`ready`、`peer`、`seen`、`stop`。已有 `helper_binary(resource_dir: Option<&Path>) -> Result<PathBuf,AppError>` 仅扩大为 `pub(crate)`。
- Produces: `launch::command(exe: &Path,port: u16,cert: &Path,running: bool) -> Result<std::process::Command,String>`，`peer::owns(root: &Root,client_port: u16,proxy_port: u16) -> bool`。`Root { pid: u32, birth: String, exe: PathBuf }` 属于 `peer.rs`。`launch::probe_catalog(workspace: &Path) -> Result<bool,String>` 为仅在测试中编译的异步检查入口。

- [x] **3.1 定义启动测试，在 `services/mod.rs` 注册 `pub(crate) mod cursor_agent;`，`mod.rs` 声明 `mod launch; mod peer; #[cfg(test)] mod launch_tests;`。**

```rust
#[test]
fn only_child_gets_proxy() {
    use std::path::Path;
    let exe = Path::new("Cursor.exe");
    let cert = Path::new("temporary-public.pem");
    let old = std::env::var_os("HTTPS_PROXY");
    assert!(super::launch::command(exe, 51234, cert, true).is_err());
    let cmd = super::launch::command(exe, 51234, cert, false).unwrap();
    assert!(cmd.get_envs().any(|(k,v)| k=="HTTPS_PROXY" &&
        v == Some(std::ffi::OsStr::new("http://127.0.0.1:51234"))));
    assert_eq!(old, std::env::var_os("HTTPS_PROXY"));
    assert!(!cmd.get_args().any(|a| a.to_string_lossy().contains("ignore-certificate")));
}
```

- [x] **3.2 运行** `cargo test --locked --manifest-path src-tauri/Cargo.toml --lib cursor_agent::launch_tests`，预期无法解析 `command`。
- [x] **3.3 组装子进程。** 入口仅从已验证的安装清单取路径。Mac 检查上述两种包名的 `Contents/Resources/app/product.json` 中 `applicationName=cursor` 和 `Contents/MacOS/Cursor`。Windows 检查用户或 Program Files 下 Cursor/Grok Build 安装目录及其 `resources/app/product.json`。验证规范路径、可执行文件和同一安装根。不要从 WebView 接收命令或额外启动参数。

```rust
pub(super) fn command(exe:&Path,port:u16,cert:&Path,running:bool)
    -> Result<std::process::Command,String> {
    if running { return Err("cursorAlreadyRunning".into()); }
    if port==0 { return Err("cursorAgentInvalidPort".into()); }
    let addr=format!("http://127.0.0.1:{port}");
    let mut cmd=std::process::Command::new(exe);
    let bypass=std::env::var("NO_PROXY").unwrap_or_default();
    cmd.arg(format!("--proxy-server={addr}"))
        .env_remove("http_proxy").env_remove("https_proxy").env_remove("no_proxy")
        .env("HTTP_PROXY",&addr).env("HTTPS_PROXY",&addr)
        .env("NODE_USE_ENV_PROXY","1").env("NODE_EXTRA_CA_CERTS",cert)
        .env("NO_PROXY",format!("localhost,127.0.0.1,::1,{bypass}"));
    Ok(cmd)
}
```

子进程已有额外 CA 时将原公有证书与临时公有证书拼成仅本次使用的私有文件。若存在冲突的代理链、NO_PROXY 排除了目标或额外 CA 无法安全读取，显示冲突并停下。不能覆盖父进程环境。明确提示进程树内的集成终端可能继承环境，禁止替用户改终端配置。

- [x] **3.4 证明连接属于本次实例。** 比对端口方向、用户、映像和启动时间。对 Electron 网络子进程查父链，允许本安装目录的已验证网络组件。不能仅信任进程名。用以下过滤器作为两端共同的最后一步。

```rust
pub(super) struct Root { pub pid:u32, pub birth:String, pub exe:PathBuf }
pub(super) fn match_chain(root:&Root, chain:&[Root], install:&Path) -> bool {
    !chain.is_empty() && chain.len()<=32 &&
    chain.iter().all(|p| p.pid>1 && p.exe.starts_with(install)) &&
    chain.last().is_some_and(|p| p.pid==root.pid && p.birth==root.birth && p.exe==root.exe)
}
```

Mac 取 `/usr/sbin/lsof -nP -a -u "$(id -u)" -iTCP@127.0.0.1:"$clientPort" -sTCP:ESTABLISHED -Fpn` 的 PID 和完整四元组。用 `desktop_apps/macos/native.rs:16–54` 的 `proc_pidinfo`、`proc_pidpath` 读取真实父进程、出生时间、用户和路径。Windows 沿用 `codex_socket_owner` 的 `Get-NetTCPConnection`，本地端口为 clientPort，远端为 proxyPort，逐级核对 `Win32_Process` 的 SID、SessionId、CreationDate、ExecutablePath 和 ParentProcessId。两端都复查连接未消失或易主，无法确认时 `false`。Linux 实现返回不支持。把阻塞查询放入 `spawn_blocking`。

- [ ] **3.5 用临时工作区验证检查模式。** 入口为仅测试用的忽略用例，Task 9 共用此收发顺序。临时目录作为唯一工作区参数。仅在 Cursor 现有实例已正常退出时运行。

```rust
#[test]
fn reject_reused_pid() {
    use super::peer::Root;
    let a=Root{pid:21,birth:"old".into(),exe:"app/Cursor".into()};
    let b=Root{pid:21,birth:"new".into(),exe:a.exe.clone()};
    assert!(!super::peer::match_chain(&a,&[b],std::path::Path::new("app")));
}
```

在 `launch.rs` 新增只在测试时编译的 `pub(super) async fn probe_catalog(workspace: &Path) -> Result<bool,String>`。复用 3.3 的安装发现、3.4 的归属检查和 Task 2 的帧。用 `helper_binary(None)` 启动 `agent`，以 `check` 为首帧，只有本次进程的目录请求命中才返回 true。超时、收到 authorize、读管道失败或测试退出时清理本次辅助进程和临时证书。测试中先用模拟应用走一遍相同的授权判断，再在两台测试机各运行一次以下忽略用例。连接校验和临时信任分别记录，未命中时不发送普通项目内容。

```rust
#[tokio::test]
#[ignore = "manual desktop check with a temporary workspace"]
async fn desktop_catalog_probe() {
    let dir = tempfile::tempdir().unwrap();
    let seen = tokio::time::timeout(std::time::Duration::from_secs(120),
        super::launch::probe_catalog(dir.path())).await;
    assert!(matches!(seen, Ok(Ok(true))));
}
```

```bash
python3 scripts/packages/prepare_cursor_byok.py
cargo test --locked --manifest-path src-tauri/Cargo.toml --lib desktop_catalog_probe -- --ignored --nocapture
```

```text
父写 {"kind":"check"} → 收 ready → 临时目录写公有证书 → 启动已核验 Cursor
子发 peer → Rust 校验连接 → 同 id 回复 allow → 打开模型选择器
子发 seen(catalog,AvailableModels) → 确认没有 authorize → 写 stop → 等待 EOF
```

- [ ] **3.6 复跑 3.2**，期望环境隔离和 PID 复用测试都通过。实机只见目录不能证明推理可用。另用合成空工作区观察本地 Agent 请求类型并让 `check` 模式拒绝该请求，确认没有读取凭据。若仅推理接入且原生目录不可用，单独记录菜单限制并验证 CR-Switch 控制来源。若某个版本的请求绕过回环入口、不能限定临时信任，或拒绝后自动请求官方推理，则将该版本标为不兼容，不在其上启用第三方凭据。继续与其无关的协议测试。
- [x] **3.7 提交。**

```bash
git add src-tauri/src/services/{mod,cursor_tools}.rs src-tauri/src/services/cursor_agent
git commit -m "feat(cursor): launch a verified desktop process with scoped proxy settings"
```

### Task 4: 保存本机授权并在发送前重新验证

**Files:**
- Create: `src-tauri/src/services/cursor_agent/profile.rs`
- Modify: `src-tauri/src/services/cursor_agent/mod.rs`，`src-tauri/src/services/cursor_gateway.rs:346–409`，`src-tauri/src/services/cursor_tools.rs:305–318,849–859`
- Test: `src-tauri/src/services/cursor_agent/profile.rs` 的 `#[cfg(test)]` 模块及 `src-tauri/src/services/cursor_tools.rs` 现有测试模块

**Interfaces:**
- Consumes: `cursor_gateway::Selection`、`selected(&AppState,&[Selection],bool) -> Result<Value,AppError>`、`cursor::authorized_key`。`selected` 的可见性改为 `pub(crate)`，不要把它注册成 IPC。
- Produces: `Profile { revision: u64, strategy: String, retries: u8, control: String, rows: Vec<Row> }`，`Row { id: String, provider_id: String, model: String, slot_ids: Vec<String>, auto: bool }`。`control` 默认 `native`，只接受 `native`、`auto` 或某行 ID。`save(&AppState,Profile) -> Result<Profile,AppError>`，`load(&AppState) -> Result<Option<Profile>,AppError>`，`authorize(&AppState,&Profile,&[String]) -> Result<Value,AppError>`。Rust 字段序列化为 camelCase。

- [x] **4.1 增加越权和未保存模型测试。**

```rust
#[test]
fn rejects_unapproved_inputs() {
    let mut row=Row{id:"a".into(),provider_id:"p".into(),model:"m".into(),
                    slot_ids:vec!["primary".into()],auto:true};
    assert!(row.valid());
    row.slot_ids.push("primary".into());
    assert!(!row.valid());
    assert!(serde_json::from_value::<Row>(serde_json::json!({
        "id":"a","providerId":"p","model":"m","slotIds":["primary"],
        "auto":true,"baseUrl":"https://elsewhere.invalid","key":"synthetic"
    })).is_err());
}
```

```rust
// 放进 cursor_tools.rs 的 tests，使用已有 db() 和 CARD。
#[test]
fn agent_requires_saved_model() {
    let db=db();
    let conn=crate::database::lock_recovering(&db.conn).unwrap();
    let card=CardData::read(&conn,CARD).unwrap();
    assert!(!card.selections().contains_key("unlisted-model"));
}
```

- [x] **4.2 运行** `cargo test --locked --manifest-path src-tauri/Cargo.toml --lib cursor_agent::profile`，预期缺少 `Row`。第二个用例先确认既有卡片数据，不得将“未禁用”解释为“已经保存”。
- [x] **4.3 在 `mod.rs` 声明 `mod profile;` 并定义严格输入。** 初次保存由 Rust 分配新的 UUID。编辑只能复用同一 providerId、model 的 ID，改名不改变身份。以数据库 `settings` 键 `cursor.agent.profile.v1` 保存静态选择和无秘密的绑定指纹，使用独立写锁检查 revision 并递增。只返回 Profile，指纹留在后端。

```rust
#[derive(Clone,serde::Deserialize,serde::Serialize)]
#[serde(rename_all="camelCase", deny_unknown_fields)]
pub(crate) struct Row {
    pub id:String, pub provider_id:String, pub model:String,
    pub slot_ids:Vec<String>, pub auto:bool,
}
impl Row {
    fn valid(&self)->bool {
        let mut seen=std::collections::HashSet::new();
        !self.provider_id.trim().is_empty() && !self.model.trim().is_empty()
        && (1..=64).contains(&self.slot_ids.len())
        && self.slot_ids.iter().all(|x| !x.trim().is_empty() && seen.insert(x))
    }
    fn choice(&self)->crate::services::cursor_gateway::Selection {
        let mut slots=self.slot_ids.clone();
        slots.sort_by_key(|id| id!="primary");
        crate::services::cursor_gateway::Selection{provider_id:self.provider_id.clone(),
            model:self.model.clone(),public_model:Some(self.id.clone()),slot_ids:slots}
    }
}
#[derive(Clone,serde::Deserialize,serde::Serialize)]
#[serde(rename_all="camelCase", deny_unknown_fields)]
pub(crate) struct Profile {
    pub revision:u64, pub strategy:String, pub retries:u8,
    pub control:String, pub rows:Vec<Row>,
}
fn valid_profile(p:&Profile)->bool {
    let mut pairs=std::collections::HashSet::new();
    let mut ids=std::collections::HashSet::new();
    (1..=512).contains(&p.rows.len()) && p.retries<=5
        && (p.control!="auto" || p.rows.iter().any(|r|r.auto))
        && matches!(p.strategy.as_str(),"manual"|"balanced"|"latency"|"cost"|"stability")
        && p.rows.iter().all(|r|r.valid() && uuid::Uuid::parse_str(&r.id).is_ok()
            && ids.insert(&r.id) && pairs.insert((&r.provider_id,&r.model)))
        && (matches!(p.control.as_str(),"native"|"auto") || ids.contains(&p.control))
}
```

- [x] **4.4 在 `cursor_tools.rs` 内增加已保存校验。** 在 `save` 与 `authorize` 对每行先调用它，再复用 `selected` 检查可用状态、槽和 CloudRelay 绑定。

```rust
pub(crate) fn agent_saved(state:&AppState,id:&str,model:&str)->Result<bool,AppError>{
    transact(&state.db,id,|_,card| Ok(card.selections().contains_key(model)))
}
```

```rust
// profile.rs
fn binding(state:&AppState,row:&Row)->Result<Vec<u8>,AppError>{
    if !cursor_tools::agent_saved(state,&row.provider_id,&row.model)? {
        return Err(AppError::Message("cursorAgentModelMissing".into()))
    }
    let snap=cursor_gateway::selected(state,&[row.choice()],false)?;
    let base=cursor::endpoint(snap[0]["baseUrl"].as_str().unwrap_or(""),false)?;
    if base.scheme()!="https" && !matches!(base.host_str(),Some("127.0.0.1"|"[::1]")) {
        return Err(AppError::Message("cursorAgentEndpoint".into()))
    }
    use sha2::{Digest,Sha256};
    let bytes=serde_json::to_vec(&snap).map_err(|_|AppError::Message("cursorAgentProfile".into()))?;
    Ok(Sha256::digest(bytes).to_vec())
}
```

保存时写入 `{profile,bindings}`，bindings 为按渠道 ID 索引的哈希。父进程按随机 turn 记录本轮选择、获批版本、顺序、非秘密绑定和槽标签。初次请求必须匹配最新 revision。手选仅允许所选 ID 一行，Auto 必须与全部勾选的 Auto 行按原顺序相同。空集合、重复项、未知 ID、伪造版本均拒绝。工具续调要求与本轮原版本及先前胜出槽一致，只重新签发该渠道的该槽。即使用户只改变了下一轮排序，已开始的轮次仍能完成。撤权、替换绑定、禁用或凭据轮换则终止。结束、取消或超时释放该轮授权。

依保存顺序调用 `selected(state,&choices,true)`，前后重新比较原绑定，避免在取钥时发生换卡。`id` 改成渠道 UUID，`model` 统一为内部逻辑名 `agent`，`upstreamModel` 保留真实名称。有可信模型资料时在 `metrics` 中显式设置 `available=true`，附 `capabilities`、`estimatedCostMicrosUsd` 和 `pricingKnown`。沿用 `config.Candidate.Metrics()` 的目录信息，价格未知时保持未知，同分按用户顺序。真实 Key 仅用于管道 reply。以下是没有可选指标的合成示例。

```json
{"revision":3,"policy":{"enabled":true,"strategy":"manual","maxFailoverAttempts":5,"sessionAffinity":false,"latencyWeight":25,"costWeight":25,"reliabilityWeight":25,"balanceWeight":25},"routes":[{"id":"1a0e2990-4b51-4f3f-925e-58ac4ddc3a74","model":"agent","upstreamModel":"alpha","protocol":"responses","baseUrl":"https://provider.invalid/v1","enabled":true,"slots":[{"id":"primary","key":"synthetic"}]}]}
```

- [x] **4.5 运行 Rust 测试。** 在 `cursor::with_test_credentials` 内使用内存 DB 和合成卡。参考 `cursor_gateway.rs` 的 `publication_fingerprint_tracks_binding_and_revision_without_credentials`，验证更换地址、删除槽、禁用卡和换账号后 `authorize` 均失败，保存结果不包含合成 Key。

```bash
cargo test --locked --manifest-path src-tauri/Cargo.toml --lib cursor_
cargo test --locked --manifest-path src-tauri/Cargo.toml --features test-hooks --test integration cursor_manual_
```

- [x] **4.6 提交。**

```bash
git add src-tauri/src/services/cursor_agent/{mod,profile}.rs src-tauri/src/services/{cursor_tools,cursor_gateway}.rs
git commit -m "feat(cursor): validate desktop grants against current card bindings"
```

### Task 5: 保留手选边界和有序故障切换

**Files:**
- Create: `gateway/cursor/internal/model/agent_plan.go`，`gateway/cursor/internal/externalapi/agent.go`，`gateway/cursor/internal/externalapi/agent_sink.go`
- Modify: `gateway/cursor/internal/externalapi/chat.go` 的 `convertedStream`，增加仅本机接收器实现的输出观察接口
- Test: `gateway/cursor/internal/model/agent_plan_test.go`，`gateway/cursor/internal/externalapi/agent_test.go`
- Reference: `internal/model/{router,router_policy,replay_safety}.go`，`internal/externalapi/{handler,stream,chat,provider_result}.go`（均在 `gateway/cursor` 下）

**Interfaces:**
- Consumes: Task 4 产生的 `config.Snapshot`，已有 `model.Router.Plan`、`Router.Run`、`model.ReplaySafe` 和 `externalapi.Handler.attempt`。
- Produces: `(*Router).AgentPlan(s config.Snapshot,q routing.Request,channel,locked string) Plan`，`externalapi.NewTurn(h *Handler,channel string) *Turn`，`(*Turn).Invoke(ctx context.Context,s config.Snapshot,body map[string]json.RawMessage,send func(json.RawMessage) error) error`。`channel` 是单渠道 ID 或 `auto`，`locked` 是胜出 `Candidate.ID()`。`send` 仅接收 Chat 格式业务增量。每个活动轮次一个 Turn，共用专属 Handler，禁用外部 HTTP 访问。

- [x] **5.1 增加顺序、锁定和失效测试。**

```go
func TestAgentOrder(t *testing.T) {
    s:=config.Snapshot{Revision:1,Policy:routing.Policy{Enabled:true,Strategy:"manual",MaxFailoverAttempts:5}}
    for _,id:=range []string{"A","B"} {
        s.Routes=append(s.Routes,config.Route{ID:id,Model:"agent",Enabled:true,
            Protocol:"responses",UpstreamModel:"same",Slots:[]config.Slot{
                {ID:"main",Key:"fabricated-main"},{ID:"spare",Key:"fabricated-spare"}}})
    }
    var r Router
    for _,tc:=range []struct{ ch, lock, want string }{
        {"auto","","A/main A/spare B/main B/spare"},
        {"auto","","A/main A/spare B/main B/spare"},
        {"A","","A/main A/spare"},{"B","","B/main B/spare"},
        {"removed","",""},{"auto","B/spare","B/spare"},{"A","B/main",""},
    } {
        plan:=r.AgentPlan(s,routing.Request{},tc.ch,tc.lock)
        var ids []string
        for _,c:=range plan.Candidates { ids=append(ids,c.ID()) }
        if strings.Join(ids," ")!=tc.want { t.Fatalf("%+v got %v",tc,ids) }
    }
}
```

- [x] **5.2 运行** `(cd gateway/cursor && go test ./internal/model -run TestAgentOrder)`，预期缺少 AgentPlan。
- [x] **5.3 用独立的 Router 做静态排序。** 仅 Agent 调用 `Plan(s,q,"chat",true)`，保持该实例的轮转游标始终为零。手选过滤必须在排名前执行，防止展示或计分时混入未授权渠道。先按卡的最佳合格槽确定卡序，再按原授权顺序展开同卡槽。

```go
func (r *Router) AgentPlan(s config.Snapshot,q routing.Request,channel,locked string) Plan {
    rows:=make([]config.Route,0,len(s.Routes))
    for _,row:=range s.Routes {
        if channel=="auto" || row.ID==channel { rows=append(rows,row) }
    }
    s.Routes=rows
    if _,err:=routing.NormalizePolicy(s.Policy); err!=nil || !s.Policy.Enabled { return Plan{} }
    s.Policy.SessionAffinity=false
    q.ModelID="agent"
    p:=r.Plan(s,q,"chat",true)
    ok:=map[string]bool{}
    var order []string
    for _,c:=range p.Candidates {
        ok[c.ID()]=true
        if !slices.Contains(order,c.Route.ID) { order=append(order,c.Route.ID) }
    }
    p.Candidates=nil
    all:=config.Candidates(s,"agent","chat")
    for _,card:=range order {
        for _,c:=range all {
            if c.Route.ID==card && ok[c.ID()] && (locked=="" || locked==c.ID()) {
                p.Candidates=append(p.Candidates,c)
            }
        }
    }
    return p
}
```

- [x] **5.4 写真实 HTTP 假上游测试。** 核心断言为手选 A 发两笔，Auto 发三笔，已有输出后只发一笔。另用每个协议的 `TestGatewayChatProtocolMatrix` 夹具比对 `tool_calls` 和用量。

```go
func TestAgentFailover(t *testing.T) {
    for _,tc:=range []struct{ch,first string; count int; ok bool}{
        {"A","",2,false},{"auto","",3,true},
        {"auto",": keep-alive\n\n",3,true},
        {"auto","data: {\"choices\":[{\"delta\":{\"content\":\"x\"}}]}\n\n",1,false},
        {"auto","data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0}]}}]}\n\n",1,false},
    } {
        var n atomic.Int32
        u:=httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter,r *http.Request){
            i:=n.Add(1)
            if i==1 && tc.first!="" { w.Header().Set("Content-Type","text/event-stream"); io.WriteString(w,tc.first); return }
            if i<3 { http.Error(w,"private-detail",503); return }
            w.Header().Set("Content-Type","text/event-stream")
            io.WriteString(w,"data: {\"choices\":[{\"delta\":{\"content\":\"ok\"},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n")
        }))
        s:=config.Snapshot{Revision:1,Policy:routing.Policy{Enabled:true,Strategy:"manual",MaxFailoverAttempts:5}}
        for _,id:=range []string{"A","B"} {
            s.Routes=append(s.Routes,config.Route{ID:id,Enabled:true,BaseURL:u.URL+"/v1",
                Model:"agent",UpstreamModel:"m",Protocol:"chat_completions",
                Slots:[]config.Slot{{ID:"main",Key:"dummy-one"},{ID:"spare",Key:"dummy-two"}}})
        }
        turn:=NewTurn(NewHandler(func()config.Snapshot{return s},nil),tc.ch)
        err:=turn.Invoke(t.Context(),s,map[string]json.RawMessage{
            "messages":json.RawMessage(`[{"role":"user","content":"synthetic"}]`),
        },func(json.RawMessage)error{return nil})
        u.Close()
        if (err==nil)!=tc.ok || int(n.Load())!=tc.count { t.Fatalf("%+v calls=%d err=%v",tc,n.Load(),err) }
    }
}
```

- [x] **5.5 运行** `(cd gateway/cursor && go test ./internal/externalapi -run TestAgentFailover)`，预期缺少 `NewTurn`。
- [x] **5.6 新建只消费 Chat 增量的 writer。** `attempt` 对 Chat 返回原生 SSE，对另外三个协议调用既有 `convertedStream`。两条路径每次 Write 都是一条 SSE 事件。只保留传出的增量，不能把整个响应留在内存或日志。

```go
type agentSink struct {
    header http.Header
    send func(json.RawMessage)error
    started, done, observed bool
}
func (w *agentSink) Header() http.Header { return w.header }
func (w *agentSink) WriteHeader(int) {}
func (w *agentSink) observeOutput() { w.observed=true }
func (w *agentSink) Write(p []byte)(int,error) {
    if len(p)>maxSSEEventSize { return 0,errors.New("event_too_large") }
    ev,err:=readSSE(bufio.NewReader(bytes.NewReader(p)))
    if err!=nil && !errors.Is(err,io.EOF) { return 0,err }
    if bytes.Equal(bytes.TrimSpace(ev.data),[]byte("[DONE]")) { w.done=true; return len(p),nil }
    obj:=rawObject(ev.data)
    if nativeBusinessEvent("chat_completions",ev.name,obj) {
        w.started=true
        if err:=w.send(bytes.Clone(ev.data)); err!=nil { return 0,err }
    }
    return len(p),nil
}
```

在 `chat.go` 的 `convertedStream` 中，确认没有错误信封后、调用 `p.consume(ev)` 之前，标记转换器可能暂存的工具片段或思考。下面的判断只触发私有 writer，不改变个人网关的写入时机。对三种转换协议各测一次“只有工具开始帧就断流”，均应只请求首槽。

```go
if sink,ok:=w.(interface{ observeOutput() });ok {
    obj:=rawObject(ev.data)
    kind:=ev.name
    if kind=="" { kind=rawString(obj["type"]) }
    business:=nativeBusinessEvent(group,kind,obj)
    if group=="gemini_native" {
        for _,c:=range rawArray(obj["candidates"]) {
            for _,part:=range rawArray(rawObject(c["content"])["parts"]) {
                if rawString(part["text"])!="" || len(part["functionCall"])>0 { business=true }
            }
        }
    }
    if business { sink.observeOutput() }
}
```

- [x] **5.7 每次调用只允许 Router 做一层重试。** 以 `Turn` 内的互斥锁串行处理同轮调用。`h.attempt` 的 Committed 还会因心跳置位，只有本地未输出业务帧且无副作用时可以重算。计费观察使用 `handler.go:101–193` 的 `Observation`、`Attempt` 和 `usage.accounting`，仅记录尝试的渠道 ID、槽、耗时、状态和分类。每次调用构建独立记录，所有返回路径通过 defer 发一次。

```go
type Turn struct { mu sync.Mutex; h *Handler; channel, locked, id string }
func NewTurn(h *Handler,channel string)*Turn { return &Turn{h:h,channel:channel,id:uuid.NewString()} }
func (t *Turn) Scope()(string,string){
    t.mu.Lock(); defer t.mu.Unlock()
    return t.id,t.locked
}
func (t *Turn) Invoke(ctx context.Context,s config.Snapshot,body map[string]json.RawMessage,send func(json.RawMessage) error) error {
    t.mu.Lock(); defer t.mu.Unlock()
    body=maps.Clone(body)
    body["model"]=json.RawMessage(`"agent"`)
    body["stream"]=json.RawMessage("true")
    body["stream_options"]=json.RawMessage(`{"include_usage":true}`)
    id:=uuid.NewString()
    started:=time.Now()
    record:=Observation{RequestID:id, SessionHash:t.id, TimestampUnixMS:started.UnixMilli(),
        Result:"failed",ErrorCode:"no_eligible_slot",Attempts:[]Attempt{}}
    defer func(){
        record.DurationMS=time.Since(started).Milliseconds()
        if ctx.Err()!=nil { record.Result,record.ErrorCode="canceled","canceled" }
        if t.h.observe!=nil { t.h.observe(record) }
    }()
    q:=routing.Request{RequestHash:id,Requirements:requestRequirements(body)}
    plan:=t.h.router.AgentPlan(s,q,t.channel,t.locked)
    safe:=t.locked=="" && model.ReplaySafe("chat",body)
    req,err:=http.NewRequestWithContext(ctx,"POST","http://localhost/v1/chat/completions",nil)
    if err!=nil { return err }
    success:=false
    code:="no_eligible_slot"
    err=t.h.router.Run(ctx,plan,safe,func(c config.Candidate) model.Outcome{
        w:=&agentSink{header:make(http.Header),send:send}
        w.header.Set("X-Request-ID",id)
        begin:=time.Now()
        result:=t.h.attempt(w,req,protocolChat,true,body,c,s.StreamIdleTimeout,begin)
        o:=result.outcome
        o.Committed=w.observed || w.started || t.locked!=""
        if w.observed || w.started { t.locked=c.ID() }
        success=ctx.Err()==nil && result.code=="" && w.done && w.started
        code=result.code
        if !success && code=="" { code="invalid_stream" }
        o.Success=success
        record.Result="failed"
        switch {
        case ctx.Err()!=nil: record.Result,code="canceled","canceled"
        case success: record.Result="succeeded"
        case o.Committed: record.Result="interrupted"
        }
        record.ErrorCode=code
        record.Usage=result.usage.accounting(c.Route.Group())
        if o.Attempted {
            record.Attempts=append(record.Attempts,Attempt{ProviderID:c.Route.ID,SlotID:c.Slot.ID,
                Result:record.Result,ErrorCode:code,Status:o.Status,Usage:record.Usage,
                DurationMS:time.Since(begin).Milliseconds(),TTFTMS:o.TTFTMS})
        }
        return o
    })
    if err!=nil { return err }
    if !success { return errors.New(code) }
    return nil
}
```

`SessionHash` 在这条私有路径只携带随机轮次 UUID，`ProviderID` 为授权渠道 UUID。Task 9 以白名单字段重新组装数据。仅关联到本轮待处理工具的结果才能续调，关联丢失时直接报错。上一轮已经闭合的工具历史不影响新一轮的重试。工具片段一旦被适配层接受，即使 JSON 还没拼完也必须上锁。`s.StreamIdleTimeout` 未设时沿用 90 秒。不得以 `Router.Run` 返回 nil 认定成功。

- [x] **5.8 验证路由及原网关回归。** 加入同名模型跨协议、无 Auto 授权、受限候选、策略同分、冷却后恢复和试满 6 次的案例。使用不同的回环 URL 及合成槽记录 `(card,slot)` 顺序，逐项比对规格第 1 节，禁止只按总次数判断手选未跨卡。

```bash
(cd gateway/cursor && go test -race -count=1 ./internal/model ./internal/externalapi -run 'TestAgent|TestGateway')
```

期望新矩阵与旧 `TestGatewayPoolRotationAndPreview`、`TestGatewayStopsAfterObservableOutput`、`TestGatewayChatProtocolMatrix`、`TestGatewayNeverSendsProviderCredentialsAcrossRedirect` 同时通过。
- [x] **5.9 提交。**

```bash
git add gateway/cursor/internal/model/agent_plan{,_test}.go gateway/cursor/internal/externalapi/{agent,agent_sink,agent_test,chat}.go
git commit -m "feat(cursor): pin explicit channels and stop retries at the first Agent output"
```

### Task 6: 裁剪协议并实现单渠道目录

**Files:**
- Create: `scripts/packages/cursor_agent_schema.py`，`gateway/cursor/internal/agent/wire/ai/{inference,menu}.proto`，`gateway/cursor/internal/agent/wire/av/classic.proto`，三份同名 `.pb.go`，`gateway/cursor/internal/agent/catalog.go`
- Modify: `gateway/cursor/{go.mod,go.sum}`，`THIRD_PARTY_NOTICES.md`
- Test: `gateway/cursor/internal/agent/catalog_test.go`

**Interfaces:**
- Consumes: 父进程 catalog 回复 `Menu{Revision int64; Control string; Rows []Item}`，`Item{ID,Label string; Auto bool}`。JSON 键为 `revision,control,rows,id,label,auto`。label 使用卡片名与真实模型名，禁止含槽值。
- Produces: `(Menu).choose(id string) (string,[]string,error)`，`(Menu).models() *ai.AvailableModelsResponse`，`ai` 与 `av` 两套消息。原生菜单的 `name` 和 `server_model_name` 始终相同。

- [x] **6.1 写同名模型和过期 ID 用例。**

```go
func TestMenuIsPerChannel(t *testing.T) {
    m:=Menu{Control:"native",Rows:[]Item{{"A","North / m",true},{"B","South / m",true}}}
    got:=m.models().GetModels()
    if len(got)!=2 || got[0].GetServerModelName()!="A" || got[1].GetName()!="B" { t.Fatal("merged channels") }
    for _,c:=range []struct{in,want string}{{"A","A"},{"auto","A,B"},{"removed",""},{"",""},{"default",""}} {
        _,ids,err:=m.choose(c.in)
        if strings.Join(ids,",")!=c.want || (err!=nil)!=(c.want=="") { t.Fatalf("wrong scope %s",c.in) }
    }
}
```

- [x] **6.2 运行** `(cd gateway/cursor && go test ./internal/agent -run TestMenuIsPerChannel)`，预期缺少 Menu。
- [x] **6.3 生成原生推理子集。** 仅取固定源的协议声明，拒绝自动跟随上游 HEAD。`scripts/packages/cursor_agent_schema.py` 内容如下。生成前核对来源声明及对所用字段的分发权，仓库无需保存扩展包、上游原生提示词和账号类型。

```python
import os, re, subprocess
from pathlib import Path

ref = "5c12b1e6a3ce1280e0482959b3bfae1ae927f27c"
text = subprocess.check_output(["git","-C",os.environ["BYOK_SRC"],"show",
                                ref+":proto/aiserver_v1.proto"], text=True)
defs = {m[1]:re.sub(r"(?m)^\s*//.*$", "", m[0]) for m in
        re.finditer(r"^(?:message|enum) (\w+) \{.*?^\}",text,re.M|re.S)}
names = set(("RunInferenceClientMessage RunInferenceServerMessage InferenceStreamRequest "
             "InferenceStreamResponse BidiAppendRequest BidiAppendResponse BidiRequestId "
             "BidiPollRequest BidiPollResponse").split())
while True:
    more = {t for n in names for t in re.findall(r"\b[A-Z][A-Za-z0-9_]*\b",defs[n])
            if t in defs} - names
    if not more:
        break
    names.update(more)
assert len(names) == 108
body = "\n\n".join(defs[n] for n in sorted(names))
body = body.replace("repeated .agent.v1.CursorRule non_file_rules = 6;", "reserved 6;")
assert ".agent.v1." not in body
out = Path("gateway/cursor/internal/agent/wire/ai/inference.proto")
out.parent.mkdir(parents=True, exist_ok=True)
out.write_text('syntax = "proto3";\npackage aiserver.v1;\nimport "google/protobuf/struct.proto";\n'
               'option go_package="github.com/CloudRelay-Code/CR-Switch/gateway/cursor/internal/agent/wire/ai";\n'
               +body+"\n",encoding="utf-8")
```

- [x] **6.4 在 `menu.proto` 中只定义菜单需要的字段。** `GetUsableModelsResponse` 和 `GetDefaultModelResponse` 均使用同一批授权渠道，不回送凭据。`AvailableModelsRequest` 未使用的可选字段由 protobuf 跳过。

```proto
syntax = "proto3";
package aiserver.v1;
option go_package="github.com/CloudRelay-Code/CR-Switch/gateway/cursor/internal/agent/wire/ai";
message AvailableModelsRequest { optional bool use_model_parameters=5; }
message AvailableModelsResponse {
  message AvailableModel {
    string name=1; bool default_on=2; optional bool supports_agent=5;
    optional int32 context_token_limit=15; optional string client_display_name=17;
    optional string server_model_name=18; optional bool supports_non_max_mode=19;
    optional bool is_user_added=23; optional string inputbox_short_model_name=24;
    optional int32 named_model_section_index=38;
  }
  repeated string model_names=1; repeated AvailableModel models=2;
}
message GetUsableModelsRequest {}
message GetUsableModelsResponse { repeated ModelDetails models=1; }
message ModelDetails { optional string model_name=1; reserved 2 to 8; }
message GetDefaultModelRequest {}
message GetDefaultModelResponse { string model=1; }
```

```proto
// wire/av/classic.proto
syntax = "proto3";
package agent.v1;
option go_package="github.com/CloudRelay-Code/CR-Switch/gateway/cursor/internal/agent/wire/av";
message Empty {}
message Pick { string model_id=1; }
message User { string text=1; }
message UserAction { User user_message=1; }
message Action { UserAction user_message_action=1; Empty cancel_action=3; }
message Run { Action action=2; Pick model_details=3; string conversation_id=5; Pick requested_model=9; string run_id=25; }
message Client { Run run_request=1; ExecResult exec_client_message=2; Action conversation_action=4; Empty client_heartbeat=7; Empty prewarm_request=8; }
message Read { string path=1; string tool_call_id=2; }
message Write { string path=1; string file_text=2; string tool_call_id=3; bool confine_to_workspace=8; }
message Exec { uint32 id=1; Write write_args=3; Read read_args=7; string exec_id=15; }
message ReadOK { string path=1; string content=2; bool redacted=11; }
message ReadResult { ReadOK success=1; Empty error=2; Empty rejected=3; Empty permission_denied=5; }
message WriteResult { Empty success=1; Empty permission_denied=3; Empty error=5; Empty rejected=6; }
message ExecResult { uint32 id=1; WriteResult write_result=3; ReadResult read_result=7; string exec_id=15; }
message Text { string text=1; }
message Card { string call_id=1; bytes tool_call=2; string model_call_id=3; }
message Update { Text text_delta=1; Card tool_call_started=2; Card tool_call_completed=3; Empty heartbeat=13; Empty turn_ended=14; }
message Server { Update interaction_update=1; Exec exec_server_message=2; }
```

- [x] **6.5 从根目录生成并固定依赖。** 使用支持 proto3 optional 的 protoc，记录 `protoc --version`。生成文件随仓库提交，构建机不需要用户的另一个仓库。`go mod tidy` 放到导入 Connect 的 Task 7。

```bash
python3 scripts/packages/cursor_agent_schema.py
protoc --version
(cd gateway/cursor && go get connectrpc.com/connect@v1.19.1 google.golang.org/protobuf@v1.36.11 github.com/google/uuid@v1.6.0)
go install google.golang.org/protobuf/cmd/protoc-gen-go@v1.36.11
(cd gateway/cursor && PATH="$(go env GOPATH)/bin:$PATH" protoc -I . --go_out=. --go_opt=paths=source_relative internal/agent/wire/ai/*.proto internal/agent/wire/av/*.proto)
```

- [x] **6.6 实现原生选择。** 已知手选 ID 优先级最高。若原生菜单不可用，只有用户明确指定 CR-Switch 控制来源才可使用单卡或 Auto。对已删除的本地 UUID 不得回退。未证实为客户端默认选择的其他模型一律拒绝。只有实测确认为 Auto 的别名才能在进入 `choose` 前归一成 `auto`。`native` 下空 ID 直接报错。增加手选优先于 `control=auto`、空候选和空 ID 只接受明确的 CR-Switch 控制三组用例。

```go
type Item struct{ ID,Label string; Auto bool }
type Menu struct{ Revision int64; Control string; Rows []Item }
func (m Menu) choose(id string)(string,[]string,error){
    var available []string
    for _,row:=range m.Rows {
        if id==row.ID { return id,[]string{id},nil }
        if row.Auto { available=append(available,row.ID) }
    }
    if id=="" || id=="auto" {
        if m.Control!="native" && m.Control!="auto" {
            for _,row:=range m.Rows { if row.ID==m.Control { return row.ID,[]string{row.ID},nil } }
        } else if len(available)>0 && (id!="" || m.Control=="auto") {
            return "auto",available,nil
        }
    }
    return "",nil,errors.New("selection_unavailable")
}
func (m Menu) models()*ai.AvailableModelsResponse{
    out:=new(ai.AvailableModelsResponse)
    for _,r:=range m.Rows {
        out.ModelNames=append(out.ModelNames,r.ID)
        out.Models=append(out.Models,&ai.AvailableModelsResponse_AvailableModel{
            Name:r.ID,ServerModelName:proto.String(r.ID),ClientDisplayName:proto.String(r.Label),
            InputboxShortModelName:proto.String(r.Label),DefaultOn:true,SupportsAgent:proto.Bool(true),
            SupportsNonMaxMode:proto.Bool(true),IsUserAdded:proto.Bool(true),NamedModelSectionIndex:proto.Int32(1),
        })
    }
    return out
}
```

按固定源 `mocks.go:1085–1217` 对已核实的思考和上下文能力补充 `parameter_definitions=29`、`variants=30`。保持渠道 ID 稳定，解析 variant 时先精确匹配 ID，再仅剥离该菜单实际发出的参数。不能为未知能力标记支持。目录只在 Task 8 的本地处理器返回。
- [x] **6.7 复跑 6.2，核对来源。** 将新增来源、提交、目标路径、裁剪项及 MIT 署名追加到 `THIRD_PARTY_NOTICES.md` 现有 Cursor BYOK 节。保留已有 leookun 及 Oh My Pi 声明，按模块缓存 LICENSE 补 Connect、Protobuf 和 uuid 的分发声明。
- [x] **6.8 提交。**

```bash
git add scripts/packages/cursor_agent_schema.py gateway/cursor/{go.mod,go.sum} gateway/cursor/internal/agent/{wire,catalog.go,catalog_test.go} THIRD_PARTY_NOTICES.md
git commit -m "feat(cursor): expose one native catalog item per approved channel"
```

### Task 7: 接通客户端编排的 InferenceService

**Files:**
- Create: `gateway/cursor/internal/agent/{messages,inference,delta}.go`，`gateway/cursor/internal/model/agent_content.go`
- Modify: `gateway/cursor/internal/externalapi/agent.go` 的调用观察和回传标记，`gateway/cursor/{go.mod,go.sum}` 的依赖分类
- Test: `gateway/cursor/internal/agent/inference_test.go`
- Reference: 固定源 `internal/backend/forwarder/inference_{run,messages,response,model}.go`，`internal/backend/grok_inference_test.go:167–413`

**Interfaces:**
- Consumes: `Menu.choose`、`Ask`、`externalapi.Turn.Invoke`、`ai.InferenceStreamRequest`。
- Produces: `type Service struct { ask Ask; handler *externalapi.Handler }`，`(*Service).serveInference(ctx context.Context,in <-chan *ai.RunInferenceClientMessage,send func(*ai.RunInferenceServerMessage) error) error`，`chatBody(req *ai.InferenceStreamRequest,provider string) (map[string]json.RawMessage,error)`，`(*delta).push(raw json.RawMessage) error` 与 `(*delta).finish() ([]*ai.InferenceToolCall,error)`。

- [x] **7.1 先测试工具参数跨帧、重复工具和结果关联。**

```go
func TestToolFragments(t *testing.T) {
    d:=new(delta)
    for _,s:=range []string{
        `{"choices":[{"delta":{"tool_calls":[{"index":0,"id":"call_1","function":{"name":"ReadFile","arguments":"{\"pa"}}]}}]}`,
        `{"choices":[{"delta":{"tool_calls":[{"index":0,"function":{"arguments":"th\":\"demo.txt\"}"}}]}}]}`,
    } { if err:=d.push([]byte(s)); err!=nil { t.Fatal(err) } }
    calls,err:=d.finish()
    if err!=nil || len(calls)!=1 || calls[0].GetToolCallId()!="call_1" ||
        calls[0].Args.Fields["path"].GetStringValue()!="demo.txt" { t.Fatal("lost tool") }
    if _,err:=d.finish(); err==nil { t.Fatal("second tool dispatch") }
}
func TestToolResult(t *testing.T) {
    m:=&ai.InferenceCoreMessage{Role:ai.InferenceMessageRole_INFERENCE_MESSAGE_ROLE_TOOL,
        Content:&ai.InferenceCoreMessage_ToolContent{ToolContent:&ai.InferenceToolResultContent{
            Parts:[]*ai.InferenceToolResultPart{{ToolCallId:"call_1",ToolName:"ReadFile",Result:structpb.NewStringValue("sentinel")}},
        }}}
    rows,err:=inferenceMessages(m,"openai")
    if err!=nil || len(rows)!=1 || rows[0].ToolCallID!="call_1" || rows[0].Content!="sentinel" { t.Fatal("tool result lost") }
}
```

- [x] **7.2 运行** `(cd gateway/cursor && go test ./internal/agent -run 'TestTool')`，预期缺少 delta 与 inferenceMessages。
- [x] **7.3 仅迁移纯消息转换函数。** 在目标根目录执行。源文件从 `inferenceMessages` 至文件末尾恰好是三个转换函数。两个模块的 Message、ToolCallDescriptor、ContentPart、ImageContent 可直接对应。

```bash
python3 - <<'PY'
import os,subprocess
from pathlib import Path
mod="github.com/CloudRelay-Code/CR-Switch/gateway/cursor/internal/"
src=subprocess.check_output(["git","-C",os.environ["BYOK_SRC"],"show",
    os.environ["BYOK_REF"]+":internal/backend/forwarder/inference_messages.go"],text=True)
s=src[:src.index("// 新版客户端")]+src[src.index("func inferenceMessages("):]
s=s.replace("package forwarder","package agent").replace('"math"','')
s=s.replace("cursor/gen/aiserverv1",mod+"agent/wire/ai").replace("cursor/internal/backend/agent/model",mod+"model")
Path("gateway/cursor/internal/agent/messages.go").write_text(s,encoding="utf-8")
PY
```

```go
// internal/model/agent_content.go
package model
func CollapseTextContentParts(parts []ContentPart) string { return collapseTextContentParts(parts) }
```

- [x] **7.4 构造 Chat 业务体。** 不透传整个客户端 protobuf。把上游表示转换为网关 `internal/model/wire.go:64–194` 接受的字段。`map[string]json.RawMessage` 中仅包含消息、已声明的函数及经验证的模型参数。

```go
func chatBody(req *ai.InferenceStreamRequest,provider string)(map[string]json.RawMessage,error){
    var rows []map[string]any
    for _,msg:=range req.GetMessages(){
        parts,err:=inferenceMessages(msg,provider); if err!=nil { return nil,err }
        for _,m:=range parts {
            data,err:=json.Marshal(m); if err!=nil{return nil,err}
            var row map[string]any
            if err=json.Unmarshal(data,&row);err!=nil{return nil,err}
            delete(row,"content_parts")
            if len(m.ContentParts)>0 {
                var items []any
                for _,p:=range m.ContentParts {
                    if p.Image==nil { items=append(items,map[string]any{"type":"text","text":p.Text}); continue }
                    uri:="data:"+p.Image.MIMEType+";base64,"+base64.StdEncoding.EncodeToString(p.Image.Data)
                    items=append(items,map[string]any{"type":"image_url","image_url":map[string]string{"url":uri}})
                }
                row["content"]=items
            }
            rows=append(rows,row)
        }
    }
    if len(rows)==0 { return nil,errors.New("empty_messages") }
    messages,err:=json.Marshal(rows); if err!=nil{return nil,err}
    body:=map[string]json.RawMessage{"messages":messages}
    var tools []any
    for _,x:=range req.GetTools(){
        if strings.TrimSpace(x.GetName())=="" { return nil,errors.New("empty_tool") }
        p:=x.GetParameters().AsMap()
        if len(p)==0 { p=map[string]any{"type":"object","properties":map[string]any{}} }
        tools=append(tools,map[string]any{"type":"function","function":map[string]any{
            "name":x.Name,"description":x.Description,"parameters":p}})
    }
    if len(tools)>0 { body["tools"],err=json.Marshal(tools) }
    return body,err
}
```

对包含提供商签名的历史消息按当前候选协议调用转换。签名不能跨厂商复用，缺少可重放历史时固定原槽或提示重开。将 `req.GetModelConfig().GetMaxTokens()` 的正值限制到渠道上限。思考档位只接受该渠道目录已声明的枚举。
- [x] **7.5 累加工具与文本。** 每条白名单工具仅在流正常结束且参数是 JSON 对象后生成一次完整调用。收到未声明的工具立即报错。业务增量的文本由 `emit` 当场发送，结果历史由 `text` 累加。

```go
type partial struct{ id,name,args string }
type delta struct{
    tools map[int]*partial
    text strings.Builder
    emit func(string)error
    closed bool
}
func(d *delta)push(raw json.RawMessage)error{
    var e struct{Choices []struct{Delta struct{
        Content string
        Calls []model.ToolCallDescriptor `json:"tool_calls"`
    }}}
    if d.closed || json.Unmarshal(raw,&e)!=nil {return errors.New("bad_delta")}
    if d.tools==nil {d.tools=map[int]*partial{}}
    for _,choice:=range e.Choices {
        if s:=choice.Delta.Content;s!="" {
            d.text.WriteString(s)
            if d.emit!=nil {if err:=d.emit(s);err!=nil{return err}}
        }
        for _,c:=range choice.Delta.Calls {
            if c.Index<0 || c.Index>=128 {return errors.New("tool_index")}
            if d.tools[c.Index]==nil {d.tools[c.Index]=new(partial)}
            v:=d.tools[c.Index]
            if c.ID!="" && v.id!="" && v.id!=c.ID {return errors.New("changed_call_id")}
            if c.ID!="" {v.id=c.ID}
            v.name+=c.Function.Name; v.args+=c.Function.Arguments
            if len(v.args)>1<<20 {return errors.New("tool_limit")}
        }
    }
    return nil
}
func(d *delta)finish()([]*ai.InferenceToolCall,error){
    if d.closed {return nil,errors.New("already_finished")}
    d.closed=true
    var out []*ai.InferenceToolCall
    seen:=map[string]bool{}
    for _,i:=range slices.Sorted(maps.Keys(d.tools)){
        v:=d.tools[i]; p:=new(structpb.Struct)
        if v.args=="" {v.args="{}"}
        if v.id=="" || v.name=="" || seen[v.id] || p.UnmarshalJSON([]byte(v.args))!=nil {
            return nil,errors.New("invalid_tool")
        }
        seen[v.id]=true
        out=append(out,&ai.InferenceToolCall{ToolCallId:v.id,ToolName:v.name,Args:p,RawToolCallArgs:proto.String(v.args)})
    }
    return out,nil
}
```

- [x] **7.6 迁移握手、调用和结束。** 以源 `inference_run.go:141–333` 的 `inferenceEnd`、`inferenceHeartbeat`、`serveInference` 为状态机。将接收者替换为上文 Service，删去规则加载、历史写入和日志参数，保留 30 秒握手、10 秒心跳、16 个活动调用上限、4096 个已完成 ID 上限、取消和重复 ID 抑制。握手仅查询无凭据的目录，首个 InvokeModel 调用 `menu.choose` 和 `externalapi.NewTurn`。按轮次串行执行授权和调用，工具结果继续使用原本的 grant 和 Turn。每次调用前由下方 `snapshot` 方法重新授权，本次 Invoke 返回后即释放密钥快照，只保留选择、版本、随机轮次号和已锁定槽标识。把协议错误映射成 `connect.NewError` 的固定错误码。完成整轮时向父进程发送 endTurn。

```go
type grant struct {
    turn *externalapi.Turn
    revision int64
    selection string
    ids []string
}
func (s *Service) newGrant(menu Menu, requested string)(*grant,error){
    ch,ids,err:=menu.choose(requested)
    if err!=nil || menu.Revision<=0 { return nil,errors.New("selection_unavailable") }
    return &grant{externalapi.NewTurn(s.handler,ch),menu.Revision,ch,ids},nil
}
func (g *grant) snapshot(ctx context.Context,ask Ask)(config.Snapshot,error){
    turn,locked:=g.turn.Scope()
    grantRequest:=map[string]any{"turn":turn,"revision":g.revision,
        "selection":g.selection,"channelIds":g.ids,"locked":locked}
    var snapshot config.Snapshot
    if err:=ask(ctx,"authorize",grantRequest,&snapshot);err!=nil ||
        snapshot.Revision!=g.revision || len(snapshot.Routes)==0 {
        return config.Snapshot{},errors.New("grant_denied")
    }
    return snapshot,nil
}
```

RunReady 里的选项只表示本次请求的渠道或 Auto。真实供应商由调用记录确认。

```go
func ready(id,label string)*ai.RunInferenceServerMessage{
    r:=&ai.RunInferenceRunReady{ResolvedModel:&ai.InferenceRequestedModel{ModelId:id},
        RoutedModelDisplayName:proto.String(label),AcceptsClientHeartbeat:true,AcceptsAbortedFinish:true,
        PromptModelMetadata:&ai.RunInferencePromptModelMetadata{PromptVersion:"latest",
            FeatureFlags:map[string]*ai.RunInferenceFlagValue{
                "dynamicToolProfile":{Value:&ai.RunInferenceFlagValue_StringValue{StringValue:"all-static"}},
            }}}
    return &ai.RunInferenceServerMessage{Message:&ai.RunInferenceServerMessage_RunReady{RunReady:r}}
}
func part(id string,msg *ai.InferenceStreamResponse)*ai.RunInferenceServerMessage{
    return &ai.RunInferenceServerMessage{Message:&ai.RunInferenceServerMessage_InvocationResponse{
        InvocationResponse:&ai.RunInferenceInvocationResponse{InvocationId:id,Response:msg}}}
}
```

按源 `inference_response.go:31–135` 生成 TextPart、ThinkingPart、完整 ToolCallPart、供应商实际报告的 Usage、含完整 assistant 内容与工具 ID 的 ResponseInfo、独立空 TextPart{IsFinal:true}，最后 `InvocationEnd`。失败只发分类错误终态。`Stream` 单独入口按本次实例、会话与 `turn_unit_id` 查找 grant。缺稳定轮次号时，用本轮待回传的 `tool_call_id` 做唯一关联。缺失、重复或歧义时禁止发给新渠道。历史里的闭合工具调用不触发续调。支持思考的渠道在 `delta.push` 中独立解析 `reasoning_content`，只发给相应 ThinkingPart，不能混入正文或持久化。拒答内容通过正文或明确的拒答终态返回。

- [x] **7.7 验证。** 把固定源 `grok_inference_test.go:25–60` 的 nativeFirst、nativeInvoke、nativeFinish、nativeText、nativeQuestion、nativeResponse 放入本包测试。输入运行与心跳后确认供应商次数为 0，再按该文件 `224–303` 依次提交 ReadFile 与同一 call_id 的工具结果，校验成功调用次数为 2。取消按 `325–413` 发 CancelInvocation，并断言上游上下文结束且没有切换。

```bash
(cd gateway/cursor && gofmt -w internal/agent/{messages,inference,delta,inference_test}.go internal/model/agent_content.go && go mod tidy && go test -race -count=1 ./internal/agent ./internal/externalapi)
```

- [x] **7.8 提交。**

```bash
git add gateway/cursor/internal/agent/{messages,inference,delta,inference_test}.go gateway/cursor/internal/model/agent_content.go gateway/cursor/internal/externalapi/agent.go gateway/cursor/{go.mod,go.sum}
git commit -m "feat(cursor): translate native inference turns and tool results"
```

### Task 8: 旧版 AgentService 的工具回传及两类传输

**Files:**
- Create: `gateway/cursor/internal/agent/{classic,transport,legacy_stream,upload}.go`
- Modify: `gateway/cursor/internal/agent/{inference,proxy}.go`，`gateway/cursor/internal/agent/wire/av/classic.proto` 及其生成文件
- Test: `gateway/cursor/internal/agent/{classic,transport}_test.go`

**Interfaces:**
- Consumes: Task 5 的 Turn、Task 6 的 av 和 ai、Task 7 的 delta 和 Service。
- Produces: `(*Service).serveClassic(context.Context,<-chan *av.Client,func(*av.Server) error) error`、`(*Service).routes() http.Handler`、`payload(string,[]byte) ([]byte,error)`，`openTool(id uint32,call *ai.InferenceToolCall) (*av.Exec,error)`。

- [x] **8.1 定义客户端执行及上传一致性测试。**

```go
func TestClassicTool(t *testing.T) {
    call:=&ai.InferenceToolCall{ToolName:"Write",ToolCallId:"w1",
        RawToolCallArgs:proto.String(`{"path":"answer.txt","contents":"written"}`)}
    x,err:=openTool(7,call)
    if err!=nil || x.Id!=7 || x.ExecId=="" || x.WriteArgs.GetToolCallId()!="w1" ||
        !x.WriteArgs.ConfineToWorkspace { t.Fatal("bad write contract") }
    call.ToolName="Shell"
    if _,err:=openTool(8,call);err==nil { t.Fatal("unexpected local tool") }
}
func TestUpload(t *testing.T) {
    for _,c:=range []struct{hex string; bin []byte; ok bool}{
        {"61",nil,true},{"",[]byte("a"),true},{"61",[]byte("a"),true},{"62",[]byte("a"),false},
    } {
        b,err:=payload(c.hex,c.bin)
        if (err==nil)!=c.ok || (c.ok && string(b)!="a") { t.Fatal(c) }
    }
}
```

- [x] **8.2 运行** `(cd gateway/cursor && go test ./internal/agent -run 'TestClassic|TestUpload')`，预期两个函数未定义。
- [x] **8.3 实现只向客户端发请求的桥接。** 按固定源 `internal/backend/agent/bridge/exec/exec_open_fs.go` 的 Read、Write 字段构造请求。本机代理不能拥有本地文件执行器。只注册如下两种工具 schema，参数缺失或不在白名单的工具即拒绝。新版 InferenceService 继续按客户端声明的工具清单校验。

```go
func openTool(id uint32,c *ai.InferenceToolCall)(*av.Exec,error){
    var args struct{Path string `json:"path"`; Contents *string `json:"contents"`}
    if c.GetToolCallId()=="" || json.Unmarshal([]byte(c.GetRawToolCallArgs()),&args)!=nil ||
        !filepath.IsLocal(args.Path) {return nil,errors.New("invalid_tool_args")}
    x:=&av.Exec{Id:id,ExecId:uuid.NewString()}
    switch c.ToolName {
    case "Read":
        x.ReadArgs=&av.Read{Path:args.Path,ToolCallId:c.ToolCallId}
    case "Write":
        if args.Contents==nil{return nil,errors.New("missing_contents")}
        x.WriteArgs=&av.Write{Path:args.Path,FileText:*args.Contents,
            ToolCallId:c.ToolCallId,ConfineToWorkspace:true}
    default: return nil,errors.New("unsupported_tool")
    }
    return x,nil
}
```

```json
[{"type":"function","function":{"name":"Read","parameters":{"type":"object","properties":{"path":{"type":"string"}},"required":["path"]}}},{"type":"function","function":{"name":"Write","parameters":{"type":"object","properties":{"path":{"type":"string"},"contents":{"type":"string"}},"required":["path","contents"]}}}]
```

- [x] **8.4 将客户端事件串到同一轮。** 消息顺序和 protobuf 字段参考上游 `events.go:175–191,227–241`、`exec_build_toolcall.go:216–233`。在 classic.proto 加下列类型，用 Task 6.5 的 protoc 命令重新生成，`proto.Marshal` 的 Tool 放入 `Card.tool_call`。

```proto
message ToolArgs { string path=1; optional string stream_content=6; }
message ToolBody { ToolArgs args=1; bytes result=2; }
message Tool { ToolBody read_tool_call=8; ToolBody edit_tool_call=12; optional string tool_call_id=57; }
```

```text
Prewarm → 仅心跳。Run → 先检查 cancel_action，再读取 requested_model.model_id 或 model_details.model_id
新用户消息 → 按 conversation_id 读取进程内历史 → 加入 user、工具 schema → Turn.Invoke
正文 → Server.interaction_update.text_delta
完整 Read/Write → 记录 (run_id, exec_id, id, tool_call_id) → tool_call_started → exec_server_message
ExecResult → 验证 run、id、exec_id 与工具类型 → 首次消费后删除 pending → tool_call_completed
同批工具全部返回 → 按原顺序追加 assistant.tool_calls 与 role=tool 消息 → 复用原 Turn.Invoke
正常无新工具 → 一个 turn_ended。拒绝、撤权、超时、取消 → 停止当前调用并清除 pending
```

并发同一会话用互斥锁串行化。收到重复或未知结果不调用模型。写入结果只传成败，已脱敏、被拒绝或空的读取绝不尝试自行读取文件。内存会话按启动实例隔离，停止即清理。写工具缺少 Cursor 本身的授权流程或工作区约束时，终止并显示不兼容。

- [x] **8.5 复用原有二进制解码和 SSE 头包装。**

```bash
python3 - <<'PY'
from pathlib import Path
import os, subprocess
def source(p):
    return subprocess.check_output(["git","-C",os.environ["BYOK_SRC"],"show",os.environ["BYOK_REF"]+":"+p],text=True)
d=Path("gateway/cursor/internal/agent")
s=source("internal/backend/agent/protocol/inbound.go")
f=s[s.index("func BidiAppendPayload("):s.index("func DecodeBidiAppendAgentClientMessage(")]
(d/"upload.go").write_text('package agent\nimport ("bytes";"encoding/hex";"fmt";"strings")\n'+f.replace("BidiAppendPayload","payload"))
s=source("internal/backend/forwarder/legacy_stream.go")
s=s.replace("package forwarder","package agent").replace('"cursor/gen/aiserverv1"',
'aiserverv1 "github.com/CloudRelay-Code/CR-Switch/gateway/cursor/internal/agent/wire/ai"')
(d/"legacy_stream.go").write_text(s)
PY
```

- [x] **8.6 挂载本机 Connect 处理器。** 在 `transport.go` 中将两套输入统一为“接收端发送到 channel，单写端返回结果”。用下列函数把 `serveClassic` 和 `serveInference` 分别传给 `connect.NewBidiStreamHandler`。接收错误取消上下文，正常 EOF 允许输出剩余内容。

```go
func bidi[I,O any](serve func(context.Context,<-chan *I,func(*O)error)error) func(context.Context,*connect.BidiStream[I,O])error {
    return func(parent context.Context,s *connect.BidiStream[I,O])error{
        ctx,cancel:=context.WithCancelCause(parent); defer cancel(nil)
        in:=make(chan *I,4)
        go func(){
            defer close(in)
            for {
                m,err:=s.Receive()
                if err!=nil {if !errors.Is(err,io.EOF){cancel(err)};return}
                select {case in<-m: case <-ctx.Done():return}
            }
        }()
        return serve(ctx,in,s.Send)
    }
}
```

| procedure | 绑定与测试 |
| --- | --- |
| `/aiserver.v1.AiService/{AvailableModels,GetUsableModels,GetDefaultModel}` | `connect.NewUnaryHandler` 绑定 Task 6。默认模型字段填 `auto`，避免把首张卡误当手选 |
| `/aiserver.v1.InferenceService/{RunInference,Stream}` | 双向用 `bidi(s.serveInference)`。Stream 用 `connect.NewServerStreamHandler` 传一条完整请求给 Task 7 的调用转换 |
| `/agent.v1.AgentService/Run` | 双向用 `bidi(s.serveClassic)`。非 HTTP/2 不接受双向流 |
| `/aiserver.v1.BidiService/BidiAppend` | `connect.NewUnaryHandler` 调用 payload。按本次启动和 request_id 缓存带序号的原始帧，等待下行方法明确消息类型，不能只看第一个 protobuf 字段 |
| 前两类服务各自的 RunInferenceSSE、RunSSE 或 RunInferencePoll、RunPoll | 对应 `NewLegacyRunSSEHandler` 或 `connect.NewServerStreamHandler`。SSE 保留 Connect 编码。轮询使用十六进制 Data，递增 seqno，终态 eof=true |

上传队列移植源 `inference_http1.go:20–108,144–291`，把 `input` 由具体消息改成有界的 `[]byte` 帧。按下行类型反序列化。任意侧可先到，不允许同一 ID 两个读端或更换协议。保留 128 条会话、32 条乱序窗口、60 秒闲置清理、2 秒轮询和消息去重。监听根上下文停止时主动取消所有会话。
- [x] **8.7 将源测试 `inference_http1_test.go:14–64` 输入序列用于两条路径。** 按下表逐项断言，并用 `httptest.NewUnstartedServer`、`EnableHTTP2=true`、`StartTLS()` 和 `connect.NewClient` 对四条传输做离线测试。

```go
func TestOrderedUpload(t *testing.T) {
    s:=new(uploadQueue)
    for _,n:=range []int64{2,0,0,1,2} {
        if err:=s.append(n,[]byte{byte(n)});err!=nil {t.Fatal(err)}
    }
    if !bytes.Equal(bytes.Join(s.ready,nil),[]byte{0,1,2}) {t.Fatal("wrong sequence")}
    if s.append(70,[]byte{70})==nil {t.Fatal("unbounded gap")}
}
```

```go
// upload.go，调用者在单会话锁内取走 ready 并交给有界输入队列。
type uploadQueue struct{ next int64; pending map[int64][]byte; ready [][]byte }
func(q *uploadQueue)append(n int64,p []byte)error{
    if n<0 || n-q.next>32 || len(p)==0 || len(p)>8<<20{return errors.New("bad_upload")}
    if n<q.next{return nil}
    if q.pending==nil{q.pending=map[int64][]byte{}}
    if v:=q.pending[n];v!=nil && !bytes.Equal(v,p){return errors.New("conflict")}
    q.pending[n]=p
    for q.pending[q.next]!=nil {
        q.ready=append(q.ready,q.pending[q.next]);delete(q.pending,q.next);q.next++
    }
    return nil
}
```

```bash
(cd gateway/cursor && go mod tidy && go test -race -count=1 ./internal/agent/... && go vet ./internal/agent/...)
```

期望重复结果不被执行，错序重排为 0、1、2，断线后等待者结束且不调用下一张卡，双向调用和 SSE/Poll 各有独立通过的用例。
- [x] **8.8 提交。**

```bash
git add gateway/cursor/internal/agent gateway/cursor/{go.mod,go.sum}
git commit -m "feat(cursor): route classic file tools and support ordered desktop streams"
```

### Task 9: 接好 Tauri 启停、授权和本机记录

**Files:**
- Create: `src-tauri/src/services/cursor_agent/{journal,session_tests}.rs`，`src-tauri/src/commands/cursor_agent.rs`
- Modify: `src-tauri/src/services/cursor_agent/mod.rs`，`src-tauri/src/commands/mod.rs:12–16,72–75`，`src-tauri/src/lib.rs:1602–1625,2106–2112,2141–2144,2471–2478`，`gateway/cursor/internal/agent/{pipe,proxy,transport}.go`
- Test: `src-tauri/src/services/cursor_agent/session_tests.rs`，`gateway/cursor/cmd/crs-cursor/agent_test.go`

**Interfaces:**
- Consumes: `helper_binary`、`profile::{save,load,authorize}`、`peer::owns`、`launch::command`、`Service.routes`，Task 2 的 frames。
- Produces: `cursor_agent_load() -> Option<Profile>`、`cursor_agent_save(profile: Profile) -> Profile`、`cursor_agent_start(revision: u64) -> Status`、`cursor_agent_stop() -> ()`、`cursor_agent_status() -> Status`、`cursor_agent_recent() -> Vec<Record>`、`cursor_agent_clear() -> ()`。命令均包装 `Result<T,String>`。内部 `pub(crate) async fn shutdown()` 要求幂等。

- [x] **9.1 先证明非法记录不落盘、正常退出可重复。**

```rust
#[test]
fn journal_refuses_private_fields() {
    let data=serde_json::json!({"channelId":"p","slotId":"primary",
        "result":"failed","durationMs":10,"errorCode":"upstream_auth","body":"SENTINEL-PRIVATE"});
    assert!(serde_json::from_value::<super::journal::Attempt>(data).is_err());
}
#[tokio::test]
async fn stopping_twice_is_safe() {
    super::shutdown().await;
    super::shutdown().await;
    assert_eq!(super::status().phase,"stopped");
}
```

- [x] **9.2 运行** `cargo test --locked --manifest-path src-tauri/Cargo.toml --lib cursor_agent::session_tests`，预期缺少内部 API。
- [x] **9.3 写严格的记录结构。** 不接受自由文本错误。卡名、模型、槽标签从本次已授权的快照匹配，同步改名或删卡不改写已有记录。result 仅允许 `succeeded/failed/interrupted/canceled`。原因只取 `handler.go:332–345` 与本地 `invalid_stream/no_eligible_slot/stream_interrupted/canceled/upstream_timeout` 等固定枚举，其他映射为 `unknown`。

```rust
#[derive(Clone,serde::Deserialize,serde::Serialize)]
#[serde(rename_all="camelCase",deny_unknown_fields)]
pub(crate) struct Attempt {
    pub channel_id:String, pub slot_id:String, pub result:String,
    pub channel_label:Option<String>, pub model:Option<String>, pub slot_label:Option<String>,
    pub duration_ms:u64, pub error_code:Option<String>,
    pub input_tokens:Option<u64>,pub output_tokens:Option<u64>,
}
#[derive(Clone,serde::Deserialize,serde::Serialize)]
#[serde(rename_all="camelCase",deny_unknown_fields)]
pub(crate) struct Record {
    pub turn:String, pub request_id:String, pub at_ms:u64,
    pub result:String, pub error_code:Option<String>, pub attempts:Vec<Attempt>,
}
fn retain_latest(items:&mut Vec<Record>, row:Record) {
    items.push(row);
    let old=items.len().saturating_sub(500);
    items.drain(..old);
}
```

在 `Service` 构造处以 `externalapi.NewHandler(nil, observe)` 取得桌面专用实例。将 Task 5 的 Observation 投影为 `{turn,requestId,atMs,result,errorCode,attempts}`，turn 取随机 SessionHash，atMs 取 TimestampUnixMS。每个 attempt 只发 `{channelId,slotId,result,durationMs,errorCode,inputTokens,outputTokens}`，channelId 取 ProviderID，两个计数取本次 Attempt.Usage，缺失时填 null。不得直接发送 Go 原始 Observation。Rust 拒绝带显示字段或非本轮 ID 的管道记录，按获批清单填入 channelLabel、model、slotLabel。显示名限长，去掉控制字符，匹配凭据特征时替换成通用名称。每个 requestId 只写一次。首次成功的尝试必须在下一次授权前绑定到该轮唯一槽，若未能记录绑定则拒绝继续发送。终态中断、失败或取消时不得在该轮创建新授权。

在单写锁内读取 `crate::config::device_dir().join("cursor-agent-usage.json")`，检查是普通文件且大小不超过 8 MiB，按 UUID 校验 turn 和 requestId，限定每条 0–6 次尝试。在 Rust 装配已确认的卡片、模型和槽显示字段，将 `serde_json::to_vec` 的结果用 `crate::config::atomic_write_private` 写回。清空时只写 `[]`。不要记录原始会话 ID、上游正文或未过滤的 stderr。

- [x] **9.4 打通父子进程。** 在 `mod.rs` 以 `LazyLock<tokio::sync::Mutex<Option<Session>>>` 管唯一会话。Session 保存启动代号、关闭通道和监督任务句柄。先注册 starting，再放锁启动。仅辅助程序设置 `kill_on_drop`。把启动、停止和异常清理都收束到同一监督任务，不跨 await 持有状态锁。

```rust
#[derive(Clone,serde::Serialize)]
#[serde(rename_all="camelCase")]
pub(crate) struct Status {
    pub phase:String, pub protocol:Option<String>, pub code:Option<String>
}
struct Session {
    generation:uuid::Uuid,
    stop:tokio::sync::oneshot::Sender<()>,
    task:tokio::task::JoinHandle<()>,
}
static SESSION:std::sync::LazyLock<tokio::sync::Mutex<Option<Session>>> =
    std::sync::LazyLock::new(||tokio::sync::Mutex::new(None));
pub(crate) async fn shutdown() {
    let active=SESSION.lock().await.take();
    if let Some(mut s)=active {
        let _=s.stop.send(());
        if tokio::time::timeout(std::time::Duration::from_secs(3), &mut s.task).await.is_err() {
            s.task.abort();
            let _=s.task.await;
        }
    }
}
```

```rust
// 监督任务中，exe 由 helper_binary 获取。stdout 用 take(4 MiB + 1) 限制每帧。
let mut cmd=tokio::process::Command::new(exe);
cmd.arg("agent").stdin(std::process::Stdio::piped())
    .stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::null()).kill_on_drop(true);
#[cfg(windows)]
cmd.creation_flags(0x08000000);
let mut child=cmd.spawn().map_err(|_|"cursorHelperUnavailable")?;
let mut tx=child.stdin.take().ok_or("cursorHelperPipe")?;
let rx=child.stdout.take().ok_or("cursorHelperPipe")?;
let mut reader=tokio::io::BufReader::new(rx);
use tokio::io::AsyncWriteExt;
tx.write_all(b"{\"kind\":\"start\"}\n").await.map_err(|_|"cursorHelperPipe")?;
```

父进程按 Task 2 消息表用 `tokio::select!` 同时等 stop、辅助程序 EOF、Cursor 进程退出和下一帧。就绪限时 10 秒。`tempfile::Builder` 在设备私有目录创建临时证书目录，写入公有证书后再调用 launch::command。检查过期回调的 generation，防止旧任务清理新会话。仅当监督任务已清理端口和证书且状态为 stopped 或清理完成的 failed 时才允许下一次启动。状态快照使用独立的 `std::sync::RwLock<Status>`，`status() -> Status` 读克隆。stop 超时只结束本次 Go 辅助程序，绝不杀 Cursor。将 Task 2 的 start 分支连接到 `Service.routes`。不能把 `agent` 加入 `run_helper` 的一次性命令白名单。

- [x] **9.5 接入命令和退出。** `commands/mod.rs` 加 `mod cursor_agent; pub(crate) use cursor_agent::*;`。加载和保存只接收公开 Profile，取钥留在进程监督器。

```rust
use crate::{AppState,services::cursor_agent as agent};
use tauri::{AppHandle,State};
#[tauri::command]
pub(crate) async fn cursor_agent_start(app:AppHandle,state:State<'_,AppState>,revision:u64)
    ->Result<agent::Status,String>{
    agent::start(app,state.inner().clone(),revision).await
}
#[tauri::command]
pub(crate) async fn cursor_agent_stop()->Result<(),String>{
    agent::shutdown().await; Ok(())
}
#[tauri::command]
pub(crate) fn cursor_agent_status()->Result<agent::Status,String>{Ok(agent::status())}
```

`agent::start(AppHandle,AppState,u64) -> Result<Status,String>` 只接受当前已保存 revision。`cursor_agent_load/save` 分别调用 `profile::load/save`，`cursor_agent_recent/clear` 调用 `journal::recent() -> Result<Vec<Record>,String>` 和 `journal::clear() -> Result<(),String>`。在 `lib.rs` 现有 invoke 列表加入下列路径。`mod.rs` 用 `pub(crate) use profile::Profile; pub(crate) use journal::Record;` 暴露命令所需的返回类型。

```rust
commands::cursor_agent_load, commands::cursor_agent_save,
commands::cursor_agent_start, commands::cursor_agent_stop,
commands::cursor_agent_status, commands::cursor_agent_recent, commands::cursor_agent_clear,
```

在 `cleanup_before_exit` 开头 await `services::cursor_agent::shutdown()`，这样系统退出也会清理。Tauri 重启分支和 `restart_process` 在 checkpoint 前同步执行 `tauri::async_runtime::block_on(services::cursor_agent::shutdown())`。普通隐藏窗口维持会话。
- [x] **9.6 验证** 9.2 与下列命令全部通过。给记录测试再加一条控制，去掉 body 后同一条合成 Attempt 可解码，防止因缺字段误通过。模拟辅助进程启动失败、EOF、旧版本号授权、主程序停止和并发两次启动，分别检查无新请求、无孤儿端口、未强退客户端。

```bash
cargo test --locked --manifest-path src-tauri/Cargo.toml --lib cursor_agent
(cd gateway/cursor && go test -race -count=1 ./cmd/crs-cursor ./internal/agent/...)
```

- [x] **9.7 提交。**

```bash
git add src-tauri/src/{services/cursor_agent,commands/cursor_agent.rs,commands/mod.rs,lib.rs} gateway/cursor/internal/agent/{pipe,proxy,transport}.go gateway/cursor/cmd/crs-cursor/agent_test.go
git commit -m "feat(cursor): supervise Agent sessions and store sanitized attempt metadata"
```

### Task 10: 在现有 Cursor 页面增加代理控制和实际用量

**Files:**
- Create: `src/lib/api/cursorAgent.ts`，`src/components/cursor/CursorAgentPanel.tsx`，`src/i18n/cursorAgent.ts`
- Modify: `src/components/cursor/CursorWorkspace.tsx:1–22`
- Test: `tests/components/CursorAgentPanel.test.tsx`，`tests/lib/cursorAgent.test.ts`
- Reuse: `src/components/cursor/cursorGatewayOptions.ts` 的 `gatewayOptions` 和 `cardSlots`、`src/i18n/cursorGateway.ts` 的策略名、`CursorBackupKeys.tsx` 现有备用 Key 管理

**Interfaces:**
- Consumes: Task 9 的七个 IPC。`cursorToolsApi.state(id)` 返回 `CursorToolsState`，`gatewayOptions(providers,states,undefined,primary)` 生成可选项。
- Produces: `CursorAgentPanel({providers}:{providers:Record<string,Provider>})`，`cursorAgentApi`，`validDraft(p:AgentProfile):boolean`。只有显式保存和启动才能改变运行状态。

- [x] **10.1 先写默认关闭、手选说明和 IPC 负载测试。**

```tsx
import {render,screen,waitFor} from "@testing-library/react";
import {expect,it,vi} from "vitest";
import {CursorAgentPanel} from "@/components/cursor/CursorAgentPanel";
const api=vi.hoisted(()=>({
  load:vi.fn(async()=>null),status:vi.fn(async()=>({phase:"stopped"})),
  recent:vi.fn(async()=>[]),start:vi.fn(),stop:vi.fn(),save:vi.fn(),clear:vi.fn(),
}));
vi.mock("@/lib/api/cursorAgent",async(importOriginal)=>({
  ...await importOriginal<typeof import("@/lib/api/cursorAgent")>(),cursorAgentApi:api,
}));
vi.mock("react-i18next",()=>({useTranslation:()=>({i18n:{language:"zh"}})}));
it("没有授权时仅加载状态",async()=>{
  render(<CursorAgentPanel providers={{}}/>);
  await waitFor(()=>expect(api.load).toHaveBeenCalled());
  expect(screen.getByRole("button",{name:"启动代理并打开 Cursor"})).toBeDisabled();
  expect(screen.getByText(/手选只使用该卡/)).toBeVisible();
  expect(api.start).not.toHaveBeenCalled();
  expect(api.save).not.toHaveBeenCalled();
});
```

```ts
import {expect,it,vi} from "vitest";
import {cursorAgentApi,validDraft,type AgentProfile} from "@/lib/api/cursorAgent";
const invoke=vi.hoisted(()=>vi.fn());
vi.mock("@tauri-apps/api/core",()=>({invoke}));
it("仅传已保存版本启动",async()=>{
  const p:AgentProfile={revision:7,strategy:"manual",retries:5,control:"native",
    rows:[{id:"A",providerId:"p",model:"m",auto:true,slotIds:["primary"]}]};
  expect(validDraft(p)).toBe(true);
  expect(validDraft({...p,rows:[p.rows[0],p.rows[0]]})).toBe(false);
  await cursorAgentApi.start(p.revision);
  expect(invoke).toHaveBeenCalledWith("cursor_agent_start",{revision:7});
});
```

- [x] **10.2 运行** `pnpm exec vitest run tests/components/CursorAgentPanel.test.tsx tests/lib/cursorAgent.test.ts`，预期缺少模块。
- [x] **10.3 固定前后端类型。** 新行的空 ID 由后端首次保存时替换为 UUID。类型不包含 Key、凭据引用、证书路径或客户端路径。

```ts
import {invoke} from "@tauri-apps/api/core";
import type {GatewayStrategy} from "./cursorGateway";
export type AgentRow={id:string;providerId:string;model:string;slotIds:string[];auto:boolean};
export type AgentProfile={revision:number;strategy:GatewayStrategy;retries:number;control:string;rows:AgentRow[]};
export type AgentStatus={phase:"stopped"|"starting"|"waiting"|"connected"|"failed";
  protocol?:string|null;code?:string|null};
export type AgentAttempt={channelId:string;slotId:string;result:string;durationMs:number;
  channelLabel:string|null;model:string|null;slotLabel:string|null;
  errorCode:string|null;inputTokens:number|null;outputTokens:number|null};
export type AgentRecord={turn:string;requestId:string;atMs:number;result:string;
  errorCode:string|null;attempts:AgentAttempt[]};
export const cursorAgentApi={
  load:()=>invoke<AgentProfile|null>("cursor_agent_load"),
  save:(profile:AgentProfile)=>invoke<AgentProfile>("cursor_agent_save",{profile}),
  start:(revision:number)=>invoke<AgentStatus>("cursor_agent_start",{revision}),
  stop:()=>invoke<void>("cursor_agent_stop"),
  status:()=>invoke<AgentStatus>("cursor_agent_status"),
  recent:()=>invoke<AgentRecord[]>("cursor_agent_recent"),
  clear:()=>invoke<void>("cursor_agent_clear"),
};
export function validDraft(p:AgentProfile) {
  const pairs=p.rows.map(r=>JSON.stringify([r.providerId,r.model]));
  return Number.isInteger(p.retries)&&p.retries>=0&&p.retries<=5&&p.rows.length<=512
    &&p.rows.length>0&&(p.control!=="auto"||p.rows.some(r=>r.auto))&&new Set(pairs).size===pairs.length
    &&p.rows.every(r=>!!r.model.trim()&&r.slotIds.length>0&&r.slotIds.length<=64
      &&new Set(r.slotIds).size===r.slotIds.length)
    &&(["native","auto"].includes(p.control)||p.rows.some(r=>r.id!==""&&r.id===p.control));
}
```

- [x] **10.4 新增面板并接到 `CursorWorkspace` 的 `CursorHelp` 之后。** 沿用现有 Button、fieldClass、Input 和错误样式。使用 `cursorAgentApi.load/status/recent` 并发首读。以 `Promise.allSettled` 加载卡片状态，只展示已保存的模型。数据不全时禁止覆盖旧配置。下列状态转换位于组件内。

```tsx
const [p,setP]=useState<AgentProfile>({revision:0,strategy:"manual",retries:5,control:"native",rows:[]});
const [status,setStatus]=useState<AgentStatus>({phase:"stopped"});
const [dirty,setDirty]=useState(false);
const [busy,setBusy]=useState(false);
const [problem,setProblem]=useState(false);
function change(rows:AgentRow[]) { setDirty(true);setP(old=>({...old,rows})); }
function move(i:number,step:number) {
  const rows=[...p.rows],j=i+step;
  if (j<0||j>=rows.length) return;
  [rows[i],rows[j]]=[rows[j],rows[i]];change(rows);
}
async function perform(action:"save"|"start"|"stop") {
  if(busy)return;
  setBusy(true);setProblem(false);
  try{
    if(action==="save"){setP(await cursorAgentApi.save(p));setDirty(false);}
    if(action==="start")setStatus(await cursorAgentApi.start(p.revision));
    if(action==="stop"){await cursorAgentApi.stop();setStatus(await cursorAgentApi.status());}
  }catch{setProblem(true);}finally{setBusy(false);}
}
```

```tsx
// text 由 useCursorAgentText() 提供。按下表实现表单行和结果区域。
<>
<p>{text.scope}</p>
<Button disabled={busy||!dirty||!validDraft(p)} onClick={()=>perform("save")}>{text.save}</Button>
<Button disabled={busy||dirty||!p.revision||!validDraft(p)||!["stopped","failed"].includes(status.phase)}
  onClick={()=>perform("start")}>{text.start}</Button>
<Button disabled={busy||status.phase==="stopped"} onClick={()=>perform("stop")}>{text.stop}</Button>
<p role="status">{text[status.phase]}</p>
{problem&&<p role="alert">{text.error}</p>}
</>
```

| 控件 | 动作与约束 |
| --- | --- |
| 授权渠道行 | 按 `providerId + model` 勾选。未加入 Auto 的行仍可手选。每行显示卡名、目标主机、模型、协议、允许使用的槽、是否加入 Auto、上移和下移。槽表只使用 `cardSlots` 返回的 id 和 label |
| 控制来源 | 原生选择、CR-Switch 多卡、某个已保存的具体渠道。具体渠道始终锁卡。Auto 行展示主备次序和最大尝试截断。Auto 为空时禁用多卡控制并提示，失效的手选显示错误。禁止用分组替代原生单渠道 |
| 策略与次数 | 复用 GatewayStrategy 五个值，整数 0–5。改变任何选项都标 dirty。启动前展示跨卡会发送上下文的提示 |
| 状态与记录 | 运行时每 2 秒读取状态和最近记录，卸载取消，旧响应不得覆盖新状态。按 turn → requestId → attempts 展示渠道、实际模型、槽、分类、耗时和用量。`value ?? "未知"` 保留真实 0。清空需要用户单击确认 |
| 停用和失败 | 只显示本地错误文案。明确保存后重开 Cursor 的要求。收到 `cursor-model-tools-changed` 时重新读取可用状态，不自动发布或重启 |

- [x] **10.5 本地化并复用组件。** `src/i18n/cursorAgent.ts` 按 `cursorGateway.ts` 的 `languageFromLocale` 取语言，所有文案键用 `Record<Language,Record<keyof typeof zh,string>>` 约束。表单策略、卡片、主备和授权错误复用既有文案。工作区导入 `CursorAgentPanel` 并在 `<CursorHelp />` 后放 `<CursorAgentPanel providers={providers} />`。

```ts
const zh={
  title:"桌面 Agent 代理",scope:"手选只使用该卡及其已授权的备用 Key。Auto 可能把本轮上下文发给其他勾选的供应商。",
  save:"保存配置",start:"启动代理并打开 Cursor",stop:"停止代理",
  stopped:"已停止",starting:"启动中",waiting:"等待首个 Agent 请求",connected:"已接入",failed:"连接失败",
  error:"请检查授权和客户端状态。",reopen:"请保存工作，完全退出后再重新打开 Cursor。",
  native:"Cursor 原生选择",auto:"CR-Switch 多卡路由",fallback:"原生菜单不可用，请在此选择渠道。",
  clear:"清空本机记录",unknown:"未知",up:"上移",down:"下移",include:"加入 Auto",
};
```

- [x] **10.6 检查交互、类型与构建。**

```bash
pnpm exec vitest run tests/components/CursorAgentPanel.test.tsx tests/lib/cursorAgent.test.ts tests/components/CursorGatewayPanel.test.tsx tests/components/CursorSetupDialog.test.tsx tests/components/CursorUsageSource.test.tsx
pnpm typecheck
pnpm build:renderer
```

预期无可用卡时按钮禁用、保存不启动、启动只提交 revision、错误不显示上游正文。窄窗口 1000 × 650 可滚动到全部控件，切页不产生第二个辅助程序。
- [x] **10.7 提交。**

```bash
git add src/components/cursor/{CursorAgentPanel,CursorWorkspace}.tsx src/lib/api/cursorAgent.ts src/i18n/cursorAgent.ts tests/components/CursorAgentPanel.test.tsx tests/lib/cursorAgent.test.ts
git commit -m "feat(cursor): configure native channels and inspect local Agent attempts"
```

### Task 11: 安装包、来源和真实 Agent 验收

**Files:**
- Modify: `scripts/packages/prepare_cursor_byok.py:96–112`，`THIRD_PARTY_NOTICES.md`
- Create: `docs/superpowers/verification/2026-12-18-cursor-agent-byok.md`，`docs/superpowers/verification/cursor-agent-sources.tsv`，`docs/guides/cursor-agent-byok-zh.md`
- Test: `gateway/cursor/cmd/crs-cursor/agent_test.go`，`scripts/packages/prepare_cursor_byok.py` 的 `check_install`

**Interfaces:**
- Consumes: `crs-cursor agent`、Task 9 的清理入口、Task 10 的可见操作、规格 C1–C7。
- Produces: 可随安装包重复运行的离线检查和两端分列的验收报告。真实密钥只保留在本地凭据库，CI 使用合成凭据。

- [x] **11.1 增加安装后离线检查。** 先对旧程序运行，预期旧版本返回 `unknown command`。将下列逻辑放入 `check_install` 已完成 version、preview 和 probe 检查之后。

```python
private = subprocess.run([exe,"agent"], input=b'{"kind":"check"}\n{"kind":"stop"}\n',
                         capture_output=True, timeout=15)
if private.returncode or b"PRIVATE KEY" in private.stdout or private.stderr:
    raise SystemExit("Cursor Agent offline mode failed")
events = [json.loads(line) for line in private.stdout.splitlines()]
if not events or events[0]["kind"] != "ready" or events[-1]["kind"] != "stopped":
    raise SystemExit("Cursor Agent lifetime mismatch")
if not 0 < events[0]["data"]["port"] <= 65535 or any(e["kind"]=="authorize" for e in events):
    raise SystemExit("Cursor Agent offline mode reached a provider")
```

- [ ] **11.2 运行实际构建和回归。** 本次不修改工作流。单独修改 `scripts/packages/cursor_agent_schema.py` 时需要手动验证协议文件。现有辅助程序构建逻辑继续使用锁定依赖。镜像只启动 `serve`。各平台构建任务在安装后对该平台资源目录执行 `--check-installed`。签名 macOS 安装包需要在实际签名后核对，不对裸 Mach-O 声称签名通过。

```bash
set -eu
(cd gateway/cursor && go test -race -count=1 ./... && go vet ./... && go build -mod=readonly -o /dev/null ./cmd/crs-cursor)
cargo test --locked --manifest-path src-tauri/Cargo.toml --features test-hooks --lib --test integration cursor_
pnpm test:unit
pnpm typecheck
pnpm build:renderer
for target in aarch64-apple-darwin x86_64-apple-darwin x86_64-pc-windows-msvc aarch64-pc-windows-msvc; do
  python3 scripts/packages/prepare_cursor_byok.py --target "$target"
  python3 scripts/packages/prepare_cursor_byok.py --target "$target" --verify
done
python3 scripts/packages/prepare_cursor_byok.py
python3 scripts/packages/prepare_cursor_byok.py --verify
```

在 Linux CI 保留 `python3 scripts/packages/prepare_cursor_byok.py --check-installed src-tauri/target/cursor-byok` 及 `python3 gateway/cursor/tests/compose_https_smoke.py`。Linux 没有桌面启动入口，Go 检查模式不创建 Cursor 进程。交叉构建后最后两行恢复当前宿主架构。

- [x] **11.3 生成源路径对照。** 从项目根目录执行下列脚本，按真实改动复核来源表，标出协议字段裁剪与纯函数移植的差别。保留两项目既有许可和所有新增依赖的版权原文。

```python
import os, subprocess
from pathlib import Path
base = Path("docs/superpowers/verification")
base.mkdir(parents=True,exist_ok=True)
root = "gateway/cursor/internal/agent/"
pairs = {
 "proto/aiserver_v1.proto":["wire/ai/inference.proto","wire/ai/menu.proto"],
 "proto/agent_v1.proto":["wire/av/classic.proto"],
 "internal/backend/server/upstream/mocks.go":["catalog.go"],
 "internal/backend/forwarder/inference_messages.go":["messages.go"],
 "internal/backend/forwarder/inference_run.go":["inference.go"],
 "internal/backend/forwarder/inference_response.go":["delta.go","inference.go"],
 "internal/backend/forwarder/legacy_stream.go":["legacy_stream.go"],
 "internal/backend/forwarder/inference_http1.go":["upload.go","transport.go"],
 "internal/backend/agent/protocol/inbound.go":["upload.go"],
 "internal/backend/agent/bridge/exec/exec_open_fs.go":["classic.go"],
 "internal/mitm/agent_transport.go":["proxy.go"],
 "internal/backend/grok_inference_test.go":["inference_test.go"],
 "internal/backend/grok_inference_transport_test.go":["transport_test.go"],
}
ref = os.environ["BYOK_REF"]
with (base/"cursor-agent-sources.tsv").open("w",encoding="utf-8") as f:
    print("commit","source","blob","destination","use",sep="\t",file=f)
    for src,dests in pairs.items():
        blob=subprocess.check_output(["git","-C",os.environ["BYOK_SRC"],"rev-parse",ref+":"+src],text=True).strip()
        for dest in dests:
            assert Path(root+dest).is_file()
            kind="wire fields" if src.endswith(".proto") else "adapted tests" if src.endswith("_test.go") else "adapted logic"
            print(ref,src,blob,root+dest,kind,sep="\t",file=f)
```

- [ ] **11.4 真实验证只发送合成内容。** 先检查是否有正在进行的任务。在 Windows 测试机上核对安装版本并执行检查。Mac 和 Windows 各在临时目录生成不同随机文件。将测试卡临时绑定到本地凭据库，禁止把密钥写在命令、环境转储、工单、截图或可提交文件中。保留原登录，测试实例只打开临时目录。先确认没有恢复其他工作区或加载真实项目上下文，再发送请求。先用受控故障服务跑 C2–C4，再单独启用真实测试卡，避免将合成故障压到付费接口。

```python
from pathlib import Path
from tempfile import mkdtemp
from secrets import token_hex
import hashlib
d=Path(mkdtemp(prefix="crs-cursor-agent-"))
data=token_hex(12)
(d/"source.txt").write_text(data,encoding="utf-8")
print(d, hashlib.sha256(data.encode()).hexdigest()[:12])
```

在新对话逐条执行下列操作。读写工具必须显示在客户端，执行权限保持原设定。提示词只包含文件名，避免模型从问题中猜到标记。

| 顺序 | 动作 | 判定 |
| --- | --- | --- |
| 1 | 用测试供应商的受支持模型做一次最小直连对照，等用量稳定。记下对应 Key、模型和时间窗的匿名基准 | 对照调用可被供应商识别。之后停止探测和其他并发调用 |
| 2 | 从 CR-Switch 启动，打开临时目录，在原生菜单明确选测试渠道。只打开菜单和预热 | 受控服务测试已证明同名不同卡分开。这里只应出现已授权的测试渠道，供应商推理增量为 0 |
| 3 | 发送“请调用读文件工具读取 source.txt，把原文写入同目录 answer.txt，不要附加换行，只回复已完成。” | 核对读取、写入、结果回传及 answer.txt 摘要。本机尝试记录命中指定卡 |
| 4 | 追问“上一轮写入了什么内容？只给出原文。” | 回答摘要匹配，核对同一会话的后续 Agent 调用。单独记录调用次数，不能把工具产生的多次调用算成一次 |
| 5 | 核对供应商同期的 `/v1/usage` 或该供应商提供的请求明细 | 实际 Key 和实际模型计数增加且与可解释的调用次数一致。只有 UI 回复、只有本地 HTTP 200、用量不变或归属冲突均不通过 |
| 6 | 在受控服务上验证取消、已输出断流、备槽和跨卡，并发开两会话，停止代理后正常重开 | 手选不跨卡、Auto 按序切换、工具不重复、其他进程被拒、原登录和普通启动保持原状 |

用 `hashlib.sha256((d/"answer.txt").read_bytes()).hexdigest()[:12]` 与输入摘要比较。清理这次新建的测试卡、槽、测试临时目录和已停止会话的公有证书，不删除已有凭据和工作区。只有端到端操作进入指定供应商才能标记 C5 成功。没有原生菜单的版本单列 CR-Switch 明选测试结果，原生菜单验收保持未通过。
- [x] **11.5 写报告和用户指南。** 报告每个系统单独一行，逐项填入实际证据和结果。初次生成保持“未执行”，不将模板当作通过记录。指南包含下列最小操作说明。

```markdown
| 系统 | 客户端版本与架构 | 实际 RPC | 原生菜单 | 单卡与 Auto | 工具与取消 | 供应商归属 | 停止恢复 |
| --- | --- | --- | --- | --- | --- | --- | --- |
| macOS | 未执行 | 未执行 | 未执行 | 未执行 | 未执行 | 未执行 | 未执行 |
| Windows | 未执行 | 未执行 | 未执行 | 未执行 | 未执行 | 未执行 | 未执行 |

在「Cursor → 桌面 Agent 代理」勾选渠道和允许使用的 Key，排列 Auto 顺序后保存。保存当前工作并完全退出 Cursor，再点「启动代理并打开 Cursor」。手选只使用该卡和模型。Auto 可以向其他获准的供应商发送本轮上下文。请在本机记录中核对实际使用的卡和模型。停止后保存工作并以普通方式重开 Cursor。
```

- [x] **11.6 核对改动和提交范围。**

```bash
git diff --check
git status --short
git add scripts/packages/prepare_cursor_byok.py THIRD_PARTY_NOTICES.md gateway/cursor/cmd/crs-cursor/agent_test.go docs/superpowers/verification/{cursor-agent-sources.tsv,2026-12-18-cursor-agent-byok.md} docs/guides/cursor-agent-byok-zh.md
git diff --cached --check
git commit -m "test(cursor): verify packaged Agent proxy, attribution and normal startup"
```

## 规格覆盖与交付判断

| 验收项 | 对应任务 | 必须分别核对 |
| --- | --- | --- |
| C1 | 1–3、9、11 | 进程检查、异常退出、重启和普通直启 |
| C2 | 4、6、10、11 | 单渠道 ID、原生选择、失效拒绝、控制来源 |
| C3 | 4、5、7、8、11 | 卡内优先、冷却、输出锁、回传锁、取消 |
| C4 | 5–8 | 两类 RPC、双向或分离传输、四上游协议 |
| C5 | 7–11 | 真实文件摘要和供应商计数，按系统记录 |
| C6 | 1–4、9–11 | 进程归属、凭据最小化、脱敏及清理 |
| C7 | 5、6、10、11 | 旧路径回归、安装包、许可与逐文件记录 |

整个功能通过界面、管道和协议共用一个运行会话，按上述顺序交付。若某个平台只完成编译或模拟测试，就在报告中只认定该层已验证。关闭入口、结束本次辅助程序并正常重开 Cursor 即为用户侧回退步骤。
