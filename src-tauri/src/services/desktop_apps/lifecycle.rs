//! User-initiated operations on the selected installation's ordinary desktop process.
use super::{codex_installation, operations::acquire_codex_action, platform, CodexInstallation};
use serde::Serialize;
use std::time::{Duration, Instant};

const GRACEFUL_EXIT: Duration = Duration::from_secs(15);
const FORCED_EXIT: Duration = Duration::from_secs(5);
const START_WAIT: Duration = Duration::from_secs(20);
const POLL_INTERVAL: Duration = Duration::from_millis(400);
const ACTION_TIMEOUT: Duration = Duration::from_secs(90);
const STATUS_TIMEOUT: Duration = Duration::from_secs(18);
const AMBIGUOUS: &str =
    "Cannot identify a unique main process for the selected desktop. Refresh its status.";
const TIMED_OUT: &str = "The desktop operation timed out. Refresh its status before trying again.";

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct DesktopProcessKey {
    pub pid: u32,
    pub birth: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum NativeDesktopProbe {
    Stopped,
    Running(DesktopProcessKey),
    Ambiguous,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum NativeDesktopAction {
    Open,
    Restart,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
enum RunningState {
    Running,
    NotRunning,
    Unknown,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct NativeDesktopStatus {
    installation_id: String,
    running: RunningState,
    message: Option<String>,
}

trait DesktopHost {
    fn probe(&mut self) -> Result<NativeDesktopProbe, String>;
    fn open(&mut self) -> Result<(), String>;
    fn close(&mut self, process: &DesktopProcessKey, force: bool) -> Result<(), String>;
}

fn wait_for_exit(
    host: &mut impl DesktopHost,
    original: &DesktopProcessKey,
    wait: Duration,
) -> Result<bool, String> {
    let until = Instant::now() + wait;
    loop {
        match host.probe()? {
            NativeDesktopProbe::Stopped => return Ok(true),
            NativeDesktopProbe::Running(current) if &current == original => {}
            NativeDesktopProbe::Running(_) => {
                return Err(
                    "Another desktop instance appeared during restart. Refresh its status.".into(),
                );
            }
            NativeDesktopProbe::Ambiguous => return Err(AMBIGUOUS.into()),
        }
        let remaining = until.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Ok(false);
        }
        std::thread::sleep(remaining.min(POLL_INTERVAL));
    }
}

fn run_action(
    host: &mut impl DesktopHost,
    action: NativeDesktopAction,
    graceful: Duration,
    force_wait: Duration,
) -> Result<DesktopProcessKey, String> {
    let original = match host.probe()? {
        NativeDesktopProbe::Stopped => None,
        NativeDesktopProbe::Running(process) => Some(process),
        NativeDesktopProbe::Ambiguous => return Err(AMBIGUOUS.into()),
    };
    if let (NativeDesktopAction::Restart, Some(process)) = (action, &original) {
        host.close(process, false)?;
        if !wait_for_exit(host, process, graceful)? {
            host.close(process, true)?;
            if !wait_for_exit(host, process, force_wait)? {
                return Err("The selected desktop is still running after the exit request. Refresh its status.".into());
            }
        }
    }

    host.open()?;
    let until = Instant::now() + START_WAIT;
    loop {
        match host.probe()? {
            NativeDesktopProbe::Running(process) => {
                if action == NativeDesktopAction::Restart && Some(&process) == original.as_ref() {
                    return Err(
                        "The previous desktop instance is still present. Refresh its status."
                            .into(),
                    );
                }
                return Ok(process);
            }
            NativeDesktopProbe::Ambiguous => return Err(AMBIGUOUS.into()),
            NativeDesktopProbe::Stopped => {}
        }
        let remaining = until.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err("The system accepted the launch but no main process appeared for the selected desktop.".into());
        }
        std::thread::sleep(remaining.min(POLL_INTERVAL));
    }
}

struct SelectedDesktop {
    installation: CodexInstallation,
    deadline: Instant,
    request_id: uuid::Uuid,
}

impl SelectedDesktop {
    fn check_deadline(&self) -> Result<(), String> {
        if Instant::now() >= self.deadline {
            return Err(TIMED_OUT.into());
        }
        Ok(())
    }
}

impl DesktopHost for SelectedDesktop {
    fn probe(&mut self) -> Result<NativeDesktopProbe, String> {
        self.check_deadline()?;
        platform::codex_native_probe(&self.installation)
    }
    fn open(&mut self) -> Result<(), String> {
        self.check_deadline()?;
        log::info!(
            "Desktop operation {}: requesting system activation",
            self.request_id
        );
        #[cfg(windows)]
        return platform::codex_native_open(&self.installation, self.deadline);
        #[cfg(not(windows))]
        platform::codex_native_open(&self.installation)
    }
    fn close(&mut self, process: &DesktopProcessKey, force: bool) -> Result<(), String> {
        self.check_deadline()?;
        log::info!(
            "Desktop operation {}: requesting exit of pid {} (force={force})",
            self.request_id,
            process.pid
        );
        #[cfg(windows)]
        return platform::codex_native_close(&self.installation, process, force, self.deadline);
        #[cfg(not(windows))]
        platform::codex_native_close(&self.installation, process, force)
    }
}

pub(crate) fn validate_installation_id(id: &str) -> Result<(), String> {
    if id.trim().is_empty() || id.len() > 4096 || id.chars().any(char::is_control) {
        return Err("Invalid Codex desktop installation ID".into());
    }
    Ok(())
}

pub(crate) async fn native_status(installation_id: String) -> Result<NativeDesktopStatus, String> {
    validate_installation_id(&installation_id)?;
    // A timed-out native call keeps its permit until it exits. Window polling
    // cannot queue unbounded blocking workers if the OS stops responding.
    static PROBE: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(1);
    let selected = installation_id.clone();
    let probe = async move {
        let permit = PROBE.acquire().await.map_err(|e| e.to_string())?;
        tokio::task::spawn_blocking(move || {
            let _permit = permit;
            platform::codex_native_probe(&codex_installation(&selected)?)
        })
        .await
        .map_err(|e| e.to_string())?
    };
    let observed = tokio::time::timeout(STATUS_TIMEOUT, probe)
        .await
        .unwrap_or_else(|_| Err("Checking the desktop process timed out.".into()));
    let (running, message) = match observed {
        Ok(NativeDesktopProbe::Running(_)) => (RunningState::Running, None),
        Ok(NativeDesktopProbe::Stopped) => (RunningState::NotRunning, None),
        Ok(NativeDesktopProbe::Ambiguous) => (RunningState::Unknown, Some(AMBIGUOUS.into())),
        Err(error) => (RunningState::Unknown, Some(error)),
    };
    Ok(NativeDesktopStatus {
        installation_id,
        running,
        message,
    })
}

pub(crate) async fn native_action(
    installation_id: String,
    action: NativeDesktopAction,
) -> Result<NativeDesktopStatus, String> {
    validate_installation_id(&installation_id)?;
    let guard = acquire_codex_action()?;
    let selected = installation_id.clone();
    let started = Instant::now();
    let request_id = uuid::Uuid::new_v4();
    log::info!("Desktop operation {request_id}: {action:?} requested");
    let worker = tokio::task::spawn_blocking(move || {
        let _guard = guard;
        let mut host = SelectedDesktop {
            installation: codex_installation(&selected)?,
            deadline: started + ACTION_TIMEOUT,
            request_id,
        };
        run_action(&mut host, action, GRACEFUL_EXIT, FORCED_EXIT)
    });
    let result = match tokio::time::timeout(ACTION_TIMEOUT, worker).await {
        Ok(Ok(result)) => result,
        Ok(Err(error)) => Err(format!("Could not run the desktop operation: {error}")),
        Err(_) => Err(TIMED_OUT.into()),
    };
    match result {
        Ok(process) => {
            log::info!(
                "Desktop operation {request_id}: verified pid {} after {:?}",
                process.pid,
                started.elapsed()
            );
            Ok(NativeDesktopStatus {
                installation_id,
                running: RunningState::Running,
                message: None,
            })
        }
        Err(error) => {
            log::warn!(
                "Desktop operation {request_id}: failed after {:?}: {error}",
                started.elapsed()
            );
            Err(error)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;

    fn key(birth: &str) -> DesktopProcessKey {
        DesktopProcessKey {
            pid: 27,
            birth: birth.into(),
        }
    }

    struct Fixture {
        observations: VecDeque<NativeDesktopProbe>,
        actions: Vec<&'static str>,
    }

    impl Fixture {
        fn new(states: impl IntoIterator<Item = NativeDesktopProbe>) -> Self {
            Self {
                observations: states.into_iter().collect(),
                actions: Vec::new(),
            }
        }
    }

    impl DesktopHost for Fixture {
        fn probe(&mut self) -> Result<NativeDesktopProbe, String> {
            Ok(self
                .observations
                .pop_front()
                .expect("unexpected extra observation"))
        }
        fn open(&mut self) -> Result<(), String> {
            self.actions.push("open");
            Ok(())
        }
        fn close(&mut self, target: &DesktopProcessKey, force: bool) -> Result<(), String> {
            assert_eq!(target, &key("first"));
            self.actions.push(if force { "force" } else { "quit" });
            Ok(())
        }
    }

    #[test]
    fn restart_does_not_stop_a_replacement_or_open_another_copy() {
        let mut host = Fixture::new([
            NativeDesktopProbe::Running(key("first")),
            NativeDesktopProbe::Running(key("second")),
        ]);
        assert!(run_action(
            &mut host,
            NativeDesktopAction::Restart,
            Duration::ZERO,
            Duration::ZERO
        )
        .is_err());
        assert_eq!(host.actions, ["quit"]);
    }

    #[test]
    fn an_ambiguous_observation_during_shutdown_ends_the_restart() {
        let mut host = Fixture::new([
            NativeDesktopProbe::Running(key("first")),
            NativeDesktopProbe::Ambiguous,
        ]);
        assert!(run_action(
            &mut host,
            NativeDesktopAction::Restart,
            Duration::ZERO,
            Duration::ZERO
        )
        .is_err());
        assert_eq!(host.actions, ["quit"]);
    }

    #[test]
    fn still_running_after_both_waits_does_not_launch_a_second_copy() {
        let mut host = Fixture::new(std::iter::repeat_n(
            NativeDesktopProbe::Running(key("first")),
            3,
        ));
        assert!(run_action(
            &mut host,
            NativeDesktopAction::Restart,
            Duration::ZERO,
            Duration::ZERO
        )
        .is_err());
        assert_eq!(host.actions, ["quit", "force"]);
    }

    #[test]
    fn verified_exit_is_followed_by_a_normal_launch_and_new_observation() {
        let mut host = Fixture::new([
            NativeDesktopProbe::Running(key("first")),
            NativeDesktopProbe::Stopped,
            NativeDesktopProbe::Running(key("second")),
        ]);
        assert_eq!(
            run_action(
                &mut host,
                NativeDesktopAction::Restart,
                Duration::ZERO,
                Duration::ZERO
            )
            .unwrap(),
            key("second")
        );
        assert_eq!(host.actions, ["quit", "open"]);
    }

    #[test]
    fn a_forced_exit_must_be_followed_by_a_verified_new_process() {
        let mut host = Fixture::new([
            NativeDesktopProbe::Running(key("first")),
            NativeDesktopProbe::Running(key("first")),
            NativeDesktopProbe::Stopped,
            NativeDesktopProbe::Running(key("second")),
        ]);
        assert_eq!(
            run_action(
                &mut host,
                NativeDesktopAction::Restart,
                Duration::ZERO,
                Duration::ZERO
            )
            .unwrap(),
            key("second")
        );
        assert_eq!(host.actions, ["quit", "force", "open"]);
    }

    #[test]
    fn a_restart_cannot_use_the_old_generation_as_its_success_result() {
        let mut host = Fixture::new([
            NativeDesktopProbe::Running(key("first")),
            NativeDesktopProbe::Stopped,
            NativeDesktopProbe::Running(key("first")),
        ]);
        assert!(run_action(
            &mut host,
            NativeDesktopAction::Restart,
            Duration::ZERO,
            Duration::ZERO
        )
        .is_err());
        assert_eq!(host.actions, ["quit", "open"]);
    }

    #[test]
    fn a_desktop_closed_since_the_last_status_opens_without_sending_an_exit_request() {
        let mut host = Fixture::new([
            NativeDesktopProbe::Stopped,
            NativeDesktopProbe::Running(key("new")),
        ]);
        assert_eq!(
            run_action(
                &mut host,
                NativeDesktopAction::Restart,
                Duration::ZERO,
                Duration::ZERO
            )
            .unwrap(),
            key("new")
        );
        assert_eq!(host.actions, ["open"]);
    }

    #[test]
    fn normal_open_does_not_close_an_already_running_desktop() {
        let mut host = Fixture::new([
            NativeDesktopProbe::Running(key("first")),
            NativeDesktopProbe::Running(key("first")),
        ]);
        assert_eq!(
            run_action(
                &mut host,
                NativeDesktopAction::Open,
                Duration::ZERO,
                Duration::ZERO
            )
            .unwrap(),
            key("first")
        );
        assert_eq!(host.actions, ["open"]);
    }

    #[test]
    fn ambiguous_input_does_not_change_any_process() {
        let mut host = Fixture::new([NativeDesktopProbe::Ambiguous]);
        assert!(run_action(
            &mut host,
            NativeDesktopAction::Restart,
            Duration::ZERO,
            Duration::ZERO
        )
        .is_err());
        assert!(host.actions.is_empty());
    }
}
