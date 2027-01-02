//! The only channel on which an Agent snapshot (including credentials) can leave Rust.
use super::{journal, peer, profile, Progress};
use crate::{sync_utils::MutexExt, AppState};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    collections::HashSet,
    path::Path,
    process::Stdio,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{
    io::{AsyncBufRead, AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    process::{Child, ChildStdin, ChildStdout, Command},
    task::{spawn_blocking, JoinSet},
    time::{timeout, timeout_at, Instant},
};

const PIPE: &str = "cursorHelperPipe";
const MAX: usize = 4 << 20;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Ready {
    pub port: u16,
    pub cert_pem: String,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Peer {
    client_port: u16,
    proxy_port: u16,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Seen {
    pub protocol: String,
    pub method: String,
}
#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum Rejection {
    Selection,
    History,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Rejected {
    reason: Rejection,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Empty {}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct End {
    turn: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Confirm {
    turn: String,
    candidate: String,
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
pub(super) enum Frame {
    Ready {
        data: Ready,
    },
    Seen {
        data: Seen,
    },
    Rejected {
        data: Rejected,
    },
    Peer {
        id: u64,
        data: Peer,
    },
    Catalog {
        id: u64,
        data: Empty,
    },
    Authorize {
        id: u64,
        data: profile::Authorization,
    },
    Confirm {
        id: u64,
        data: Confirm,
    },
    Observation {
        data: journal::Observation,
    },
    EndTurn {
        data: End,
    },
    Stopped,
}

impl Frame {
    fn id(&self) -> Option<u64> {
        match self {
            Self::Peer { id, .. }
            | Self::Catalog { id, .. }
            | Self::Authorize { id, .. }
            | Self::Confirm { id, .. } => Some(*id),
            _ => None,
        }
    }
}

impl Seen {
    fn protocol(&self) -> Result<&'static str, String> {
        match (self.protocol.as_str(), self.method.as_str()) {
            ("catalog", "AvailableModels" | "GetUsableModels" | "GetDefaultModel") => Ok("catalog"),
            ("classic", "Run" | "RunSSE" | "RunPoll") => Ok("classic"),
            ("inference", "RunInference" | "RunInferenceSSE" | "RunInferencePoll" | "Stream") => {
                Ok("inference")
            }
            ("upload", "BidiAppend") => Ok("upload"),
            _ => Err(PIPE.into()),
        }
    }
}

// read_until is cancellation-safe. Keep a partial line across select! iterations and
// deduct it from the limit, even if a peer reply interrupts the read many times.
pub(super) async fn read_frame(
    input: &mut (impl AsyncBufRead + Unpin),
    buffer: &mut Vec<u8>,
) -> Result<Frame, String> {
    let budget = (MAX + 1).saturating_sub(buffer.len());
    let count = input
        .take(budget as u64)
        .read_until(b'\n', buffer)
        .await
        .map_err(|_| PIPE)?;
    if count == 0 || buffer.len() > MAX || buffer.last() != Some(&b'\n') {
        return Err(PIPE.into());
    }
    let frame = serde_json::from_slice(buffer).map_err(|_| PIPE.to_owned());
    buffer.clear();
    frame
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Mode {
    Start,
    #[cfg(test)]
    CheckCatalog,
    #[cfg(test)]
    CheckAgent,
}

pub(super) struct Helper {
    mode: Mode,
    // These outlive serve() when the user stops the session between frames.
    pub(super) grants: Arc<Mutex<profile::Grants>>,
    observations: JoinSet<Result<profile::Rpc, String>>,
    child: Child,
    tx: ChildStdin,
    rx: BufReader<ChildStdout>,
    buffer: Vec<u8>,
}

impl Helper {
    pub(super) fn spawn(exe: &Path) -> Result<Self, String> {
        let mut cmd = Command::new(exe);
        cmd.arg("agent")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        #[cfg(windows)]
        cmd.creation_flags(0x08000000);
        let mut child = cmd.spawn().map_err(|_| "cursorHelperUnavailable")?;
        let tx = child.stdin.take().ok_or(PIPE)?;
        let rx = BufReader::new(child.stdout.take().ok_or(PIPE)?);
        Ok(Self {
            mode: Mode::Start,
            grants: Arc::default(),
            observations: JoinSet::new(),
            child,
            tx,
            rx,
            buffer: Vec::new(),
        })
    }

    pub(super) async fn next(&mut self) -> Result<Frame, String> {
        let frame = read_frame(&mut self.rx, &mut self.buffer).await?;
        // Check mode has no credential source. A request for a grant, including
        // a queued one read while draining after stop, invalidates the probe.
        if self.mode != Mode::Start
            && !matches!(
                frame,
                Frame::Ready { .. } | Frame::Peer { .. } | Frame::Seen { .. } | Frame::Stopped
            )
        {
            return Err(PIPE.into());
        }
        Ok(frame)
    }

    pub(super) async fn ready(&mut self, mode: Mode) -> Result<Ready, String> {
        self.mode = mode;
        let first = if mode != Mode::Start {
            b"{\"kind\":\"check\"}\n"
        } else {
            b"{\"kind\":\"start\"}\n"
        };
        self.tx.write_all(first).await.map_err(|_| PIPE)?;
        match timeout(Duration::from_secs(10), self.next())
            .await
            .map_err(|_| "cursorHelperTimeout")??
        {
            Frame::Ready { data } if data.port != 0 => Ok(data),
            _ => Err(PIPE.into()),
        }
    }

    async fn reply(&mut self, id: u64, data: Value) -> Result<(), String> {
        let mut bytes =
            serde_json::to_vec(&json!({"kind":"reply","id":id,"data":data})).map_err(|_| PIPE)?;
        if bytes.len() >= MAX {
            return Err(PIPE.into());
        }
        bytes.push(b'\n');
        timeout(Duration::from_secs(4), self.tx.write_all(&bytes))
            .await
            .map_err(|_| PIPE)?
            .map_err(|_| PIPE.into())
    }

    async fn observe(
        &mut self,
        data: journal::Observation,
        path: &Path,
    ) -> Result<profile::Rpc, String> {
        let grants = self.grants.clone();
        let path = path.to_owned();
        self.observations
            .spawn_blocking(move || grants.lock_recover().observe(data, &path));
        self.recorded().await
    }

    async fn recorded(&mut self) -> Result<profile::Rpc, String> {
        self.observations
            .join_next()
            .await
            .ok_or(PIPE)?
            .map_err(|_| PIPE)?
    }

    pub(super) async fn close(&mut self) -> bool {
        self.close_at(&journal::path()).await
    }

    pub(super) async fn close_at(&mut self, path: &Path) -> bool {
        let deadline = Instant::now() + Duration::from_secs(2);
        let graceful = async {
            // A broken stdin can still leave complete observations in stdout.
            // Do not answer any more requests, especially authorize and confirm.
            let _ = self.tx.write_all(b"{\"kind\":\"stop\"}\n").await;
            let _ = self.tx.shutdown().await;
            if !self.observations.is_empty() {
                self.recorded().await.ok()?;
            }
            loop {
                match self.next().await.ok()? {
                    Frame::Observation { data } => {
                        self.observe(data, path).await.ok()?;
                    }
                    Frame::Stopped => break,
                    _ => {}
                }
            }
            self.child.wait().await.ok()?.success().then_some(())
        };
        if matches!(timeout_at(deadline, graceful).await, Ok(Some(()))) {
            return true;
        }
        let _ = self.child.start_kill();
        let _ = timeout_at(deadline, self.child.wait()).await;
        false
    }
}

/// Limit concurrent kernel queries. A cancelled or timed-out check is always a denial.
async fn check_peer(
    root: peer::Root,
    data: Peer,
    port: u16,
    permits: Arc<tokio::sync::Semaphore>,
) -> bool {
    if data.proxy_port != port {
        return false;
    }
    let check = async move {
        let permit = permits.acquire_owned().await.ok()?;
        spawn_blocking(move || {
            let _permit = permit;
            peer::owns(&root, data.client_port, port)
        })
        .await
        .ok()
    };
    matches!(timeout(Duration::from_secs(4), check).await, Ok(Some(true)))
}

pub(super) async fn serve(
    helper: &mut Helper,
    client: &mut Child,
    root: peer::Root,
    port: u16,
    state: Option<&AppState>,
    progress: Option<&Progress>,
) -> Result<Seen, String> {
    if (helper.mode == Mode::Start) != state.is_some() {
        return Err(PIPE.into());
    }
    let grants = helper.grants.clone();
    let mut peers = JoinSet::new();
    let permits = Arc::new(tokio::sync::Semaphore::new(8));
    let mut requests = HashSet::new();
    let mut authorized_peer = false;
    let mut protocols = HashSet::new();
    let mut expiry = tokio::time::interval(Duration::from_secs(60));
    loop {
        let frame = tokio::select! {
            biased;
            _=client.wait()=>return Err("cursorAgentClientExited".into()),
            Some(checked)=peers.join_next()=>{
                let (id,allow)=checked.map_err(|_|PIPE)?;
                #[cfg(test)]
                if allow && !authorized_peer && helper.mode != Mode::Start {
                    eprintln!("Cursor check: verified a loopback connection from this launch");
                }
                authorized_peer|=allow;
                helper.reply(id,json!({"allow":allow})).await?;
                continue;
            }
            _=expiry.tick()=>{grants.lock_recover().expire();continue;}
            next=helper.next()=>next?,
        };
        if let Some(id) = frame.id() {
            if id == 0 || requests.len() >= 1_000_000 || !requests.insert(id) {
                return Err(PIPE.into());
            }
        }
        match frame {
            Frame::Peer { id, data } => {
                if peers.len() >= 64 {
                    helper.reply(id, json!({"allow":false})).await?;
                } else {
                    let root = root.clone();
                    let permits = permits.clone();
                    peers.spawn(async move { (id, check_peer(root, data, port, permits).await) });
                }
            }
            Frame::Seen { data } if authorized_peer => {
                // Validate both strings before reporting any probe evidence.
                let protocol = data.protocol()?;
                let agent = matches!(protocol, "classic" | "inference");
                #[cfg(test)]
                if helper.mode != Mode::Start {
                    eprintln!("Cursor check: observed {protocol} {}", data.method);
                    if (helper.mode == Mode::CheckCatalog && protocol == "catalog")
                        || (helper.mode == Mode::CheckAgent && agent)
                    {
                        return Ok(data);
                    }
                }
                if agent {
                    protocols.insert(protocol);
                } else if protocol == "catalog" && data.method == "AvailableModels" {
                    if let Some(progress) = progress {
                        progress.catalog_requested();
                    }
                }
            }
            Frame::Rejected { data } if authorized_peer && !protocols.is_empty() => {
                if let Some(progress) = progress {
                    progress.rejected(match data.reason {
                        Rejection::Selection => "cursorAgentSelection",
                        Rejection::History => "cursorAgentHistory",
                    });
                }
            }
            Frame::Catalog { id, data: Empty {} } if authorized_peer => {
                let state = state.ok_or(PIPE)?.clone();
                let result = spawn_blocking(move || profile::catalog(&state))
                    .await
                    .map_err(|_| PIPE)?;
                if result.is_err() {
                    if let Some(progress) = progress {
                        progress.binding_error();
                    }
                }
                helper
                    .reply(id, result.unwrap_or_else(|_| json!({"denied":true})))
                    .await?;
            }
            Frame::Authorize { id, data }
                if authorized_peer && protocols.contains(data.protocol.as_str()) =>
            {
                let state = state.ok_or(PIPE)?.clone();
                let grants = grants.clone();
                let result = spawn_blocking(move || grants.lock_recover().authorize(&state, &data))
                    .await
                    .map_err(|_| PIPE)?;
                if result.is_err() {
                    if let Some(progress) = progress {
                        progress.binding_error();
                    }
                }
                helper
                    .reply(id, result.unwrap_or_else(|_| json!({"denied":true})))
                    .await?;
            }
            Frame::Confirm { id, data } if authorized_peer => {
                let state = state.ok_or(PIPE)?.clone();
                let grants = grants.clone();
                let allow = spawn_blocking(move || {
                    grants
                        .lock_recover()
                        .confirm(&state, &data.turn, &data.candidate)
                })
                .await
                .map_err(|_| PIPE)?;
                helper.reply(id, json!(allow)).await?;
            }
            Frame::Observation { data } if state.is_some() => {
                // Different RPCs can be active concurrently. Only a recorded model
                // invocation proves connection, and its own grant identifies the RPC.
                let request_id = data.request_id.clone();
                let protocol = helper.observe(data, &journal::path()).await?;
                if let Some(progress) = progress {
                    progress.update("connected", Some(protocol.as_str()), None, Some(request_id));
                }
            }
            Frame::EndTurn { data } if state.is_some() && journal::uuid(&data.turn) => {
                grants.lock_recover().end(&data.turn);
            }
            _ => return Err(PIPE.into()),
        }
    }
}
