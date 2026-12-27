use super::catalog::{catalog_context, CatalogBinding, CatalogSchedule};
use super::identity::{verified_socket, Instance};
use crate::services::desktop_apps::CodexInstallation;
use futures::{stream::FuturesUnordered, SinkExt, StreamExt};
use reqwest::Url;
use serde::Deserialize;
use serde_json::{json, Value};
use std::{collections::VecDeque, time::Duration};
use tokio::net::TcpStream;
use tokio::sync::mpsc;
use tokio_tungstenite::{
    client_async_with_config,
    tungstenite::{protocol::WebSocketConfig, Message},
    WebSocketStream,
};

const TIMEOUT: Duration = Duration::from_secs(4);
const WORLD: &str = "CR-Switch desktop management";
const BINDING: &str = "__crsDesktopCall";
const MAX_REQUEST: usize = 1024 * 1024;
const MAX_EVENTS: usize = 96;
const SETTLE: &str = "function(id,ok,value){ return window.__crsDesktopSettle(id,ok,value); }";

/// Runs in an isolated world on the verified local application document. The binding can
/// transmit only a route and its JSON payload. Replies are structured CDP arguments.
const INIT: &str = r#"
(() => {
  const u = new URL(location.href);
  if (self !== top || u.protocol !== 'app:' || u.host !== '-' || u.pathname !== '/index.html'
      || u.username || u.password || [...u.searchParams].some(([k,v]) => !((k === 'initialRoute' && v === '/') || (k === 'restoreLastRoute' && v === '1') || (k === 'hostId' && v === 'local')))) return false;
  window.__crsDesktopReleaseBridge?.();
  const pending = new Map();
  let nextId = 0;
  window.__crsDesktopRequest = (route, payload = {}) => new Promise((resolve, reject) => {
    if (pending.size >= 32) { reject(new Error("Too many pending CR-Switch requests")); return; }
    const id = ++nextId;
    const timer = setTimeout(() => { pending.delete(id); reject(new Error("CR-Switch did not respond")); }, 60000);
    pending.set(id, {resolve, reject, timer});
    try { window.__crsDesktopCall(JSON.stringify({id, route, payload})); }
    catch (error) { pending.delete(id); clearTimeout(timer); reject(error); }
  });
  window.__crsDesktopSettle = (id, ok, value) => {
    const p = pending.get(id);
    if (!p) return false;
    pending.delete(id);
    clearTimeout(p.timer);
    if (ok) p.resolve(value); else p.reject(new Error(String(value)));
    return true;
  };
  window.__crsDesktopReleaseBridge = () => {
    for (const p of pending.values()) { clearTimeout(p.timer); p.reject(new Error("CR-Switch reconnected")); }
    pending.clear();
  };
  return true;
})()
"#;

#[derive(Debug, Deserialize)]
struct Target {
    id: String,
    #[serde(rename = "type")]
    kind: String,
    url: String,
    #[serde(rename = "webSocketDebuggerUrl")]
    websocket: Option<String>,
}

fn is_codex_app_main_page(raw: &str) -> bool {
    let Ok(url) = Url::parse(raw.trim()) else {
        return false;
    };
    url.scheme() == "app"
        && url.host_str() == Some("-")
        && url.path() == "/index.html"
        && url.username().is_empty()
        && url.password().is_none()
        && url.port().is_none()
        && url.query_pairs().all(|(key, value)| {
            (key == "initialRoute" && value == "/")
                || (key == "restoreLastRoute" && value == "1")
                || (key == "hostId" && value == "local")
        })
}

fn websocket_path<'a>(endpoint: &'a str, port: u16, prefix: &str) -> Option<&'a str> {
    let url = Url::parse(endpoint).ok()?;
    if url.scheme() != "ws"
        || url.host_str() != Some("127.0.0.1")
        || url.port() != Some(port)
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return None;
    }
    let canonical = format!("ws://127.0.0.1:{port}{prefix}");
    endpoint.strip_prefix(&canonical).filter(|id| {
        !id.is_empty()
            && id.len() <= 128
            && id
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
    })
}

fn pick_main(targets: &[Target], port: u16) -> Option<&str> {
    let mut candidates = targets
        .iter()
        .filter(|target| target.kind == "page" && is_codex_app_main_page(&target.url));
    let target = candidates.next()?;
    if candidates.next().is_some() {
        return None;
    }
    let endpoint = target.websocket.as_deref()?;
    (websocket_path(endpoint, port, "/devtools/page/")? == target.id).then_some(endpoint)
}

async fn metadata(client: &reqwest::Client, port: u16, path: &str) -> Result<Value, String> {
    let mut response = client
        .get(format!("http://127.0.0.1:{port}{path}"))
        .send()
        .await
        .map_err(|e| e.to_string())?
        .error_for_status()
        .map_err(|e| e.to_string())?;
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|e| e.to_string())? {
        if body.len() + chunk.len() > MAX_REQUEST {
            return Err("Codex desktop target metadata is too large".into());
        }
        body.extend_from_slice(&chunk);
    }
    serde_json::from_slice(&body).map_err(|e| e.to_string())
}

pub(super) struct Renderer {
    pub(super) target_id: String,
    installation: CodexInstallation,
    instance: Instance,
    socket: WebSocketStream<TcpStream>,
    next_id: u64,
    events: VecDeque<Value>,
}

impl Renderer {
    async fn packet(&mut self) -> Result<Value, String> {
        loop {
            match self.socket.next().await {
                Some(Ok(Message::Text(data))) => {
                    return serde_json::from_str(data.as_str()).map_err(|e| e.to_string())
                }
                Some(Ok(Message::Close(_))) | None => {
                    return Err("The selected Codex window closed".into())
                }
                Some(Err(error)) => return Err(error.to_string()),
                _ => continue,
            }
        }
    }

    // Only the fixed host operations below can call this method.
    pub(super) async fn command(
        &mut self,
        method: &'static str,
        params: Value,
    ) -> Result<Value, String> {
        self.next_id += 1;
        let id = self.next_id;
        tokio::time::timeout(TIMEOUT, async {
            self.socket
                .send(Message::Text(
                    json!({"id": id, "method": method, "params": params})
                        .to_string()
                        .into(),
                ))
                .await
                .map_err(|e| e.to_string())?;
            loop {
                let packet = self.packet().await?;
                if packet["id"] == id {
                    if packet.get("error").is_some() {
                        return Err(format!("Codex declined the {method} operation"));
                    }
                    return Ok(packet["result"].clone());
                }
                if relevant(&packet) {
                    if self.events.len() >= MAX_EVENTS {
                        return Err("Codex desktop changed contexts too quickly".into());
                    }
                    self.events.push_back(packet);
                }
            }
        })
        .await
        .map_err(|_| format!("Codex timed out during {method}"))?
    }

    async fn next_event(&mut self) -> Result<Value, String> {
        if let Some(event) = self.events.pop_front() {
            return Ok(event);
        }
        self.packet().await
    }
}

fn relevant(packet: &Value) -> bool {
    matches!(
        packet["method"].as_str(),
        Some(
            "Runtime.bindingCalled"
                | "Runtime.executionContextCreated"
                | "Runtime.executionContextDestroyed"
                | "Runtime.executionContextsCleared"
                | "Page.frameNavigated"
                | "Inspector.detached"
        )
    )
}

pub(super) async fn attach(
    app: &CodexInstallation,
    instance: &mut Instance,
) -> Result<Renderer, String> {
    if !verified_socket(app, instance, None).await? {
        return Err(
            "Waiting for the selected Codex process to open its own local management session"
                .into(),
        );
    }
    let client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(2))
        .build()
        .map_err(|e| e.to_string())?;
    let version = metadata(&client, instance.port, "/json/version").await?;
    let browser_id = version["webSocketDebuggerUrl"]
        .as_str()
        .and_then(|url| websocket_path(url, instance.port, "/devtools/browser/"))
        .filter(|id| uuid::Uuid::parse_str(id).is_ok())
        .ok_or("Cannot verify the selected Codex browser session")?;
    if !instance.browser_id.is_empty() && instance.browser_id != browser_id {
        return Err("The selected Codex browser session was replaced".into());
    }
    let targets: Vec<Target> =
        serde_json::from_value(metadata(&client, instance.port, "/json/list").await?)
            .map_err(|e| e.to_string())?;
    let endpoint = pick_main(&targets, instance.port)
        .ok_or("Waiting for one identifiable native Codex main window")?;
    let socket = TcpStream::connect((std::net::Ipv4Addr::LOCALHOST, instance.port))
        .await
        .map_err(|e| e.to_string())?;
    let peer = socket.local_addr().map_err(|e| e.to_string())?.port();
    let config = WebSocketConfig::default()
        .max_message_size(Some(4 * MAX_REQUEST))
        .max_frame_size(Some(4 * MAX_REQUEST));
    let (socket, _) = tokio::time::timeout(
        TIMEOUT,
        client_async_with_config(endpoint, socket, Some(config)),
    )
    .await
    .map_err(|_| "Codex desktop handshake timed out")?
    .map_err(|e| e.to_string())?;
    if !verified_socket(app, instance, Some(peer)).await? {
        return Err("The desktop management connection belongs to a different process".into());
    }
    instance.browser_id = browser_id.to_owned();
    Ok(Renderer {
        installation: app.clone(),
        instance: instance.clone(),
        target_id: websocket_path(endpoint, instance.port, "/devtools/page/")
            .expect("validated Codex main target")
            .to_owned(),
        socket,
        next_id: 0,
        events: VecDeque::new(),
    })
}

struct World {
    catalog: Option<CatalogBinding>,
    frame: String,
    id: i64,
    unique: String,
}

impl World {
    async fn open(renderer: &mut Renderer, source: &str) -> Result<Self, String> {
        renderer.command("Page.enable", json!({})).await?;
        renderer.command("Runtime.enable", json!({})).await?;
        let tree = renderer.command("Page.getFrameTree", json!({})).await?;
        let frame = &tree["frameTree"]["frame"];
        if !frame["url"].as_str().is_some_and(is_codex_app_main_page) {
            return Err("The selected window left the native Codex main document".into());
        }
        let frame = frame["id"]
            .as_str()
            .ok_or("Cannot identify the Codex window's main frame")?
            .to_owned();
        // A reattach may reuse the previous isolated world. Keep its Chromium unique ID.
        renderer
            .events
            .retain(|packet| packet["method"] == "Runtime.executionContextCreated");
        let result = renderer
            .command(
                "Page.createIsolatedWorld",
                json!({"frameId":frame,"worldName":WORLD}),
            )
            .await?;
        let id = result["executionContextId"]
            .as_i64()
            .ok_or("Codex declined the management context")?;
        renderer
            .command(
                "Runtime.addBinding",
                json!({"name":BINDING,"executionContextName":WORLD}),
            )
            .await?;
        let unique = renderer
            .events
            .iter()
            .find_map(|e| {
                let ctx = &e["params"]["context"];
                (e["method"] == "Runtime.executionContextCreated"
                    && ctx["id"] == id
                    && ctx["name"] == WORLD
                    && ctx["auxData"]["frameId"] == frame
                    && ctx["auxData"]["isDefault"] == false)
                    .then(|| ctx["uniqueId"].as_str())
                    .flatten()
            })
            .ok_or("Codex did not attest the isolated main-frame context")?
            .to_string();
        let catalog = catalog_context(&renderer.events, &frame).map(|uid| {
            CatalogBinding::new(
                renderer.installation.clone(),
                renderer.instance.clone(),
                renderer.target_id.clone(),
                uid,
            )
        });
        renderer
            .events
            .retain(|packet| packet["method"] != "Runtime.executionContextCreated");
        // JS also checks location before touching the DOM. The reply binds to this particular
        // document for its entire lifetime, including across unrelated iframe navigations.
        let expression =
            format!("(() => {{ if (!({INIT})) return false;\n{source}\nreturn true; }})()");
        let result = renderer.command("Runtime.evaluate", json!({
            "expression":expression, "uniqueContextId":unique, "returnByValue":true, "allowUnsafeEvalBlockedByCSP":false,
        })).await?;
        if result.get("exceptionDetails").is_some() || result["result"]["value"] != true {
            return Err("Codex could not load the management page in its native document".into());
        }
        Ok(Self {
            frame,
            id,
            unique,
            catalog,
        })
    }

    fn exited(&self, packet: &Value) -> bool {
        match packet["method"].as_str() {
            Some("Runtime.executionContextsCleared" | "Inspector.detached") => true,
            Some("Runtime.executionContextDestroyed") => {
                packet["params"]["executionContextId"] == self.id
                    || packet["params"]["executionContextUniqueId"] == self.unique
            }
            Some("Page.frameNavigated") => {
                let frame = &packet["params"]["frame"];
                frame["id"] == self.frame || frame.get("parentId").is_none()
            }
            _ => false,
        }
    }

    fn request(&self, event: &Value) -> Option<Request> {
        let params = &event["params"];
        if event["method"] != "Runtime.bindingCalled"
            || params["name"] != BINDING
            || params["executionContextId"] != self.id
        {
            return None;
        }
        let body = params["payload"].as_str()?;
        if body.len() > MAX_REQUEST {
            return None;
        }
        let request: Request = serde_json::from_str(body).ok()?;
        (request.id > 0
            && request.route.len() <= 128
            && request.route.starts_with('/')
            && request.payload.is_object())
        .then_some(request)
    }

    async fn release(&self, renderer: &mut Renderer) {
        // CRS is shutting down, but the native task/window continues. This fixed cleanup only
        // removes our DOM, subscriptions and pending requests in the exact previous document.
        let _ = renderer.command("Runtime.callFunctionOn", json!({
            "functionDeclaration":"function(){ window.__crsDesktopDisposeNavigation?.(); window.__crsDesktopReleaseBridge?.(); }",
            "uniqueContextId": self.unique, "returnByValue":true,
        })).await;
    }

    async fn reply(
        &self,
        renderer: &mut Renderer,
        id: u64,
        result: Result<Value, String>,
    ) -> Result<bool, String> {
        let (ok, value) = match result {
            Ok(value) => (true, value),
            Err(error) => (false, Value::String(error)),
        };
        let response = renderer.command("Runtime.callFunctionOn", json!({
            "functionDeclaration": SETTLE, "uniqueContextId": self.unique, "returnByValue":true,
            "arguments":[{"value":id},{"value":ok},{"value":value}]
        })).await?;
        if response.get("exceptionDetails").is_some() {
            return Err("Codex could not receive the management response".into());
        }
        Ok(response["result"]["value"] == true)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    id: u64,
    route: String,
    payload: Value,
}

pub(super) async fn serve<F: std::future::Future<Output = Result<Value, String>>>(
    mut renderer: Renderer,
    source: &str,
    focus: &mut mpsc::Receiver<()>,
    dispatch: impl Fn(String, Value) -> F,
    mut connected: impl FnMut() -> Result<(), String>,
) -> Result<(), String> {
    let world = World::open(&mut renderer, source).await?;
    let mut calls = FuturesUnordered::new();
    let mut catalog = FuturesUnordered::new();
    let mut installed_native = false;
    let mut catalog_schedule = CatalogSchedule::default();
    let mut ready = false;
    let initial = tokio::time::sleep(Duration::from_secs(12));
    tokio::pin!(initial);
    loop {
        tokio::select! {
            _ = &mut initial, if !ready => return Err("The Codex window did not confirm a round trip to CR-Switch".into()),
            front = focus.recv() => {
                if front.is_none() {
                    world.release(&mut renderer).await;
                    return Ok(());
                }
                renderer.command("Page.bringToFront", json!({})).await?;
            }
            Some(installed) = catalog.next(), if !catalog.is_empty() => {
                installed_native = installed;
            }
            Some(result) = calls.next(), if !calls.is_empty() => {
                let (id, heartbeat, result): (u64, bool, Result<Value, String>) = result;
                let revision = result.as_ref().ok().and_then(|r| r["weixinDesktopSyncRevision"].as_str())
                    .filter(|s| !s.is_empty() && s.len() <= 128).map(str::to_owned);
                let accepted = world.reply(&mut renderer, id, result).await?;
                if !ready && accepted && heartbeat {
                    // Any frames received while awaiting the reply precede this next idle period.
                    // A document replacement must revoke the binding before devices can see it.
                    if renderer.events.iter().any(|event| world.exited(event)) {
                        return Err("The native Codex document changed during its management handshake".into());
                    }
                    connected()?;
                    ready = true;
                }
                if accepted && heartbeat && catalog.is_empty() {
                    if let Some(binding) = &world.catalog {
                        let key = revision.as_deref().unwrap_or("");
                        if (!installed_native || revision.is_some()) && catalog_schedule.due(key) {
                            let snapshot = revision.map(|_| dispatch("/weixin-desktop-sync".into(), json!({})));
                            let install = !installed_native;
                            catalog.push(async move {
                                let entries = match snapshot {
                                    Some(call) => call.await.ok().and_then(|mut result| result.as_object_mut()
                                        .and_then(|o| o.remove("weixinDesktopSync")).filter(Value::is_array)),
                                    None => None,
                                };
                                match binding.refresh(install, entries).await {
                                    Ok(()) => true,
                                    Err(_) => !install, // Presentation failure leaves the management session running.
                                }
                            });
                        }
                    }
                }
            }
            event = renderer.next_event() => {
                let event = event?;
                if world.exited(&event) { return Err("The native Codex document was replaced or closed".into()); }
                if let Some(request) = world.request(&event) {
                    if calls.len() >= 32 {
                        world.reply(&mut renderer, request.id, Err("Too many pending CR-Switch requests".into())).await?;
                        continue;
                    }
                    let health = request.route == "/backend/status";
                    let call = dispatch(request.route, request.payload);
                    calls.push(async move {
                        let result = call.await;
                        let heartbeat = health && result.as_ref().is_ok_and(|r| r["status"] == "ok");
                        (request.id, heartbeat, result)
                    });
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn target(id: &str, url: &str) -> Target {
        Target {
            id: id.into(),
            kind: "page".into(),
            url: url.into(),
            websocket: Some(format!("ws://127.0.0.1:9227/devtools/page/{id}")),
        }
    }

    #[test]
    fn local_host_does_not_authorize_a_popout_or_an_external_site() {
        assert!(is_codex_app_main_page("app://-/index.html?hostId=local"));
        assert!(is_codex_app_main_page(
            "app://-/index.html?restoreLastRoute=1&hostId=local&initialRoute=%2F"
        ));
        for url in [
            "app://-/index.html?hostId=other",
            "app://-/index.html?hostId=local&initialRoute=%2Favatar-overlay",
            "app://-/index.html?hostId=local&hostId=remote",
            "app://-/index.html?hostId=local&unknown=1",
            "app://user@-/index.html?hostId=local",
            "https://-/index.html?hostId=local",
        ] {
            assert!(!is_codex_app_main_page(url), "{url}");
        }
    }

    #[test]
    fn main_window_excludes_popouts_external_sites_and_ambiguous_instances() {
        let mut pages = vec![
            target(
                "avatar",
                "app://-/index.html?initialRoute=%2Favatar-overlay",
            ),
            target(
                "quick",
                "app://-/index.html?initialRoute=%2Fchatgpt%2Fquick-chat-prewarm",
            ),
            target(
                "overlay",
                "app://-/index.html?restoreLastRoute=1&initialRoute=%2Favatar-overlay",
            ),
            target("unknown", "app://-/index.html?restoreLastRoute=redirect"),
            target("web", "https://chatgpt.com/"),
            target("settings", "http://127.0.0.1:1420/"),
        ];
        assert!(pick_main(&pages, 9227).is_none());
        pages.push(target("main", "app://-/index.html?restoreLastRoute=1"));
        assert_eq!(
            pick_main(&pages, 9227),
            Some("ws://127.0.0.1:9227/devtools/page/main")
        );
        pages.push(target("second", "app://-/index.html#thread"));
        assert!(pick_main(&pages, 9227).is_none());
    }

    #[test]
    fn endpoint_checks_the_exact_host_port_and_target_id() {
        for bad in [
            "ws://u@127.0.0.1:9227/devtools/page/main",
            "ws://127.0.0.2:9227/devtools/page/main",
            "ws://127.0.0.1:9228/devtools/page/main",
            "ws://127.0.0.1:9227/devtools/page/main?token=1",
            "ws://127.0.0.1:9227/devtools/page/other",
        ] {
            let mut page = target("main", "app://-/index.html");
            page.websocket = Some(bad.into());
            assert!(pick_main(&[page], 9227).is_none());
        }
    }

    #[test]
    fn bindings_accept_only_the_attested_execution_context_and_a_structured_request() {
        let world = World {
            catalog: None,
            frame: "main".into(),
            id: 9,
            unique: "document-9".into(),
        };
        let mut event = json!({"method":"Runtime.bindingCalled","params":{"executionContextId":9,"name":BINDING,
            "payload":r#"{"id":1,"route":"/backend/status","payload":{}}"#}});
        assert_eq!(world.request(&event).unwrap().route, "/backend/status");
        event["params"]["executionContextId"] = json!(10);
        assert!(world.request(&event).is_none());
        event["params"]["executionContextId"] = json!(9);
        event["params"]["payload"] = json!(
            r#"{"id":1,"method":"Runtime.evaluate","expression":"x","route":"/backend/status","payload":{}}"#
        );
        assert!(world.request(&event).is_none());
        assert!(world.exited(
            &json!({"method":"Runtime.executionContextDestroyed","params":{"executionContextId":9}})
        ));
        assert!(!world.exited(&json!({"method":"Page.frameNavigated","params":{"frame":{"id":"other","parentId":"main"}}})));
    }

    // A real local listening process and TCP/WebSocket pair exercise the complete host path.
    // The double serves only the Electron protocol responses used by the native renderer.
    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn selected_process_and_main_window_complete_a_real_local_round_trip() {
        use std::sync::{
            atomic::{AtomicUsize, Ordering},
            Arc,
        };
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
        use tokio::net::TcpListener;
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = tokio::spawn(async move {
            for path in ["/json/version", "/json/list"] {
                let (client, _) = listener.accept().await.unwrap();
                let mut stream = BufReader::new(client);
                let mut line = String::new();
                stream.read_line(&mut line).await.unwrap();
                assert!(line.starts_with(&format!("GET {path} ")));
                loop {
                    line.clear();
                    stream.read_line(&mut line).await.unwrap();
                    if line == "\r\n" {
                        break;
                    }
                }
                let metadata = if path == "/json/version" {
                    json!({"webSocketDebuggerUrl":format!("ws://127.0.0.1:{port}/devtools/browser/22222222-0000-4000-8000-777777777777")})
                } else {
                    json!([{"id":"main","type":"page","url":"app://-/index.html","webSocketDebuggerUrl":format!("ws://127.0.0.1:{port}/devtools/page/main")},
                        {"id":"quick","type":"page","url":"app://-/index.html?initialRoute=%2Fchatgpt%2Fquick-chat","webSocketDebuggerUrl":format!("ws://127.0.0.1:{port}/devtools/page/quick")}])
                }.to_string();
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{metadata}",
                    metadata.len()
                );
                stream
                    .get_mut()
                    .write_all(response.as_bytes())
                    .await
                    .unwrap();
            }
            let (client, _) = listener.accept().await.unwrap();
            let mut socket = tokio_tungstenite::accept_async(client).await.unwrap();
            while let Some(Ok(Message::Text(text))) = socket.next().await {
                let packet: Value = serde_json::from_str(&text).unwrap();
                let method = packet["method"].as_str().unwrap();
                let result = match method {
                    "Page.enable" | "Runtime.enable" | "Runtime.addBinding" => json!({}),
                    "Page.getFrameTree" => {
                        json!({"frameTree":{"frame":{"id":"frame","url":"app://-/index.html"}}})
                    }
                    "Page.createIsolatedWorld" => {
                        assert!(packet["params"].get("grantUniveralAccess").is_none());
                        socket.send(Message::Text(json!({"method":"Runtime.executionContextCreated","params":{"context":{
                            "id":8,"name":WORLD,"uniqueId":"unique-8","auxData":{"frameId":"frame","isDefault":false}
                        }}}).to_string().into())).await.unwrap();
                        json!({"executionContextId":8})
                    }
                    "Runtime.evaluate" => {
                        assert_eq!(packet["params"]["uniqueContextId"], "unique-8");
                        assert_eq!(packet["params"]["allowUnsafeEvalBlockedByCSP"], false);
                        for context in [1, 8] {
                            socket.send(Message::Text(json!({"method":"Runtime.bindingCalled","params":{
                                "name":BINDING, "executionContextId":context,
                                "payload":json!({"id":6,"route":"/backend/status","payload":{}}).to_string()
                            }}).to_string().into())).await.unwrap();
                        }
                        json!({"result":{"value":true}})
                    }
                    "Runtime.callFunctionOn" => {
                        assert_eq!(packet["params"]["uniqueContextId"], "unique-8");
                        assert_eq!(packet["params"]["functionDeclaration"], SETTLE);
                        assert_eq!(packet["params"]["arguments"][2]["value"]["status"], "ok");
                        json!({"result":{"value":true}})
                    }
                    other => panic!("unexpected host method {other}"),
                };
                socket
                    .send(Message::Text(
                        json!({"id":packet["id"],"result":result})
                            .to_string()
                            .into(),
                    ))
                    .await
                    .unwrap();
                if method == "Runtime.callFunctionOn" {
                    socket.close(None).await.unwrap();
                    break;
                }
            }
        });
        let executable = std::env::current_exe().unwrap().canonicalize().unwrap();
        let installed = CodexInstallation {
            app_dir: executable.parent().unwrap().into(),
            executable,
        };
        let mut instance = Instance {
            installation_id: "fixture".into(),
            pid: std::process::id(),
            port,
            browser_id: String::new(),
        };
        let renderer = attach(&installed, &mut instance).await.unwrap();
        assert_eq!(instance.browser_id, "22222222-0000-4000-8000-777777777777");
        let (_sender, mut focus) = mpsc::channel(1);
        let authorized_calls = Arc::new(AtomicUsize::new(0));
        let mut connected = 0;
        let result = serve(
            renderer,
            "",
            &mut focus,
            |route, payload| {
                let calls = Arc::clone(&authorized_calls);
                async move {
                    assert_eq!((route.as_str(), payload), ("/backend/status", json!({})));
                    calls.fetch_add(1, Ordering::Relaxed);
                    Ok(json!({"status":"ok"}))
                }
            },
            || {
                connected += 1;
                Ok(())
            },
        )
        .await;
        assert!(result.is_err());
        assert_eq!(connected, 1);
        assert_eq!(authorized_calls.load(Ordering::Relaxed), 1);
        server.await.unwrap();
    }
}

#[cfg(test)]
mod native_catalog_tests {
    use super::*;

    #[test]
    fn catalog_refresh_only_accepts_the_trusted_main_frames_default_world() {
        let ctx = |frame: &str, native: bool, origin: &str, uid: &str| {
            json!({
                "method":"Runtime.executionContextCreated",
                "params":{"context":{"uniqueId":uid,"origin":origin,"auxData":{"isDefault":native,"frameId":frame}}}
            })
        };
        let mut events = VecDeque::from([
            ctx("other", true, "app://-", "other"),
            ctx("main", false, "app://-", "isolated"),
            ctx("main", true, "https://example.invalid", "foreign"),
        ]);
        assert!(catalog_context(&events, "main").is_none());
        events.push_back(ctx("main", true, "app://-", "primary"));
        assert_eq!(catalog_context(&events, "main"), Some("primary".into()));
        events.push_back(ctx("main", true, "app://-", "ambiguous"));
        assert!(catalog_context(&events, "main").is_none());
    }

    #[tokio::test(start_paused = true)]
    async fn unchanged_catalog_can_retry_after_thirty_seconds_and_new_content_runs_immediately() {
        let mut last = CatalogSchedule::default();
        assert!(last.due("one"));
        assert!(!last.due("one"));
        assert!(last.due("two"));
        tokio::time::advance(Duration::from_secs(29)).await;
        assert!(!last.due("two"));
        tokio::time::advance(Duration::from_secs(1)).await;
        assert!(last.due("two"));
    }
}

#[cfg(test)]
mod catalog_failure_tests {
    #[cfg(target_os = "linux")]
    use super::*;

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn missing_native_catalog_does_not_interrupt_a_verified_management_connection() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let peer = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let mut socket = tokio_tungstenite::accept_async(stream).await.unwrap();
            let mut replies = 0;
            while let Some(Ok(Message::Text(raw))) = socket.next().await {
                let p: Value = serde_json::from_str(&raw).unwrap();
                let method = p["method"].as_str().unwrap();
                let result = match method {
                    "Page.getFrameTree" => {
                        json!({"frameTree":{"frame":{"id":"main","url":"app://-/index.html"}}})
                    }
                    "Runtime.enable" | "Page.createIsolatedWorld" => {
                        let (id, name, uid, default) = if method == "Runtime.enable" {
                            (1, "", "native-unique", true)
                        } else {
                            (9, WORLD, "isolated-unique", false)
                        };
                        let context = json!({"method":"Runtime.executionContextCreated","params":{"context":{
                            "id":id,"name":name,"uniqueId":uid,"origin":"app://-","auxData":{"frameId":"main","isDefault":default}
                        }}});
                        socket
                            .send(Message::Text(context.to_string().into()))
                            .await
                            .unwrap();
                        json!({"executionContextId":9})
                    }
                    "Runtime.evaluate" => json!({"result":{"value":true}}),
                    "Runtime.callFunctionOn" => {
                        replies += 1;
                        json!({"result":{"value":true}})
                    }
                    _ => json!({}),
                };
                socket
                    .send(Message::Text(
                        json!({"id":p["id"],"result":result}).to_string().into(),
                    ))
                    .await
                    .unwrap();
                if method == "Runtime.evaluate"
                    || (method == "Runtime.callFunctionOn" && replies == 1)
                {
                    if replies == 1 {
                        tokio::time::sleep(Duration::from_millis(70)).await;
                    }
                    let event = json!({"method":"Runtime.bindingCalled","params":{"executionContextId":9,"name":BINDING,
                        "payload":json!({"id":replies+1,"route":"/backend/status","payload":{}}).to_string()}});
                    socket
                        .send(Message::Text(event.to_string().into()))
                        .await
                        .unwrap();
                }
                if replies == 2 {
                    socket.close(None).await.unwrap();
                    break;
                }
            }
            replies
        });
        let stream = TcpStream::connect(address).await.unwrap();
        let (socket, _) =
            client_async_with_config(format!("ws://{address}/devtools/page/main"), stream, None)
                .await
                .unwrap();
        let fake_path = std::path::PathBuf::from("/unavailable/selected-codex-fixture");
        let renderer = Renderer {
            socket,
            target_id: "main".into(),
            installation: CodexInstallation {
                app_dir: fake_path.parent().unwrap().into(),
                executable: fake_path,
            },
            instance: Instance {
                installation_id: "fixture".into(),
                pid: std::process::id(),
                port: address.port(),
                browser_id: String::new(),
            },
            next_id: 0,
            events: VecDeque::new(),
        };
        let (_sender, mut focus) = mpsc::channel(1);
        let snapshots = std::sync::atomic::AtomicUsize::new(0);
        let mut ready = 0;
        let result = serve(
            renderer,
            "",
            &mut focus,
            |route, _| {
                let response = match route.as_str() {
                    "/backend/status" => json!({"status":"ok","weixinDesktopSyncRevision":"one"}),
                    "/weixin-desktop-sync" => {
                        snapshots.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        json!({"weixinDesktopSync":[]})
                    }
                    _ => unreachable!(),
                };
                async move { Ok(response) }
            },
            || {
                ready += 1;
                Ok(())
            },
        )
        .await;
        assert!(result.is_err()); // The managed window closes after its second successful heartbeat.
        assert_eq!(ready, 1);
        assert_eq!(snapshots.load(std::sync::atomic::Ordering::Relaxed), 1);
        assert_eq!(peer.await.unwrap(), 2);
    }
}
