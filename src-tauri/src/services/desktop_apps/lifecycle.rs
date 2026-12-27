//! User-initiated operations on the selected installation's ordinary desktop process.
use super::{codex_installation, platform, CodexInstallation};
use serde::Serialize;
use std::time::{Duration, Instant};

const GRACEFUL_EXIT: Duration = if cfg!(windows) {
    Duration::from_millis(1500)
} else {
    Duration::from_secs(15)
};
const FORCED_EXIT: Duration = Duration::from_secs(5);
const START_WAIT: Duration = Duration::from_secs(20);
const POLL_INTERVAL: Duration = Duration::from_millis(if cfg!(windows) { 100 } else { 400 });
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
    instance: Option<String>,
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

fn instance_id(id: &str, process: &DesktopProcessKey) -> String {
    use sha2::{Digest, Sha256};
    let bytes = format!("{id}\0{}\0{}", process.pid, process.birth);
    format!("{:x}", Sha256::digest(bytes))
}

fn request_exit(
    host: &mut impl DesktopHost,
    process: &DesktopProcessKey,
    graceful: Duration,
    force_wait: Duration,
) -> Result<(), String> {
    host.close(process, false)?;
    if !wait_for_exit(host, process, graceful)? {
        host.close(process, true)?;
        if !wait_for_exit(host, process, force_wait)? {
            return Err(
                "The selected desktop is still running after the exit request. Refresh its status."
                    .into(),
            );
        }
    }
    Ok(())
}

fn stop_confirmed(
    host: &mut impl DesktopHost,
    id: &str,
    expected: Option<&str>,
) -> Result<Option<DesktopProcessKey>, String> {
    match (host.probe()?, expected) {
        (NativeDesktopProbe::Stopped, None) => Ok(None),
        (NativeDesktopProbe::Running(key), Some(proof)) if instance_id(id, &key) == proof => {
            request_exit(host, &key, GRACEFUL_EXIT, FORCED_EXIT)?;
            Ok(Some(key))
        }
        (NativeDesktopProbe::Ambiguous, _) => Err(AMBIGUOUS.into()),
        _ => Err("The selected desktop changed. Refresh and confirm again.".into()),
    }
}

fn open_new(
    host: &mut impl DesktopHost,
    previous: Option<&DesktopProcessKey>,
) -> Result<DesktopProcessKey, String> {
    host.open()?;
    let until = Instant::now() + START_WAIT;
    loop {
        match host.probe()? {
            NativeDesktopProbe::Running(process) => {
                if Some(&process) == previous {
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

pub(crate) struct SelectedDesktop {
    pub installation: CodexInstallation,
    previous: Option<DesktopProcessKey>,
    deadline: Instant,
    request_id: uuid::Uuid,
}

impl SelectedDesktop {
    pub(crate) fn verify_stopped(&mut self, id: &str) -> Result<(), String> {
        if codex_installation(id)? != self.installation
            || self.probe()? != NativeDesktopProbe::Stopped
        {
            return Err("The desktop or selected installation changed. Refresh its status.".into());
        }
        Ok(())
    }

    pub(crate) fn open_ordinary(&mut self) -> Result<(), String> {
        let previous = self.previous.clone();
        open_new(self, previous.as_ref()).map(|_| ())
    }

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

pub(crate) fn prepare_selected(
    id: &str,
    expected: Option<&str>,
) -> Result<SelectedDesktop, String> {
    validate_installation_id(id)?;
    let mut host = SelectedDesktop {
        installation: codex_installation(id)?,
        previous: None,
        deadline: Instant::now() + ACTION_TIMEOUT,
        request_id: uuid::Uuid::new_v4(),
    };
    host.previous = stop_confirmed(&mut host, id, expected)?;
    Ok(host)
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
    let instance = match &observed {
        Ok(NativeDesktopProbe::Running(key)) => Some(instance_id(&installation_id, key)),
        _ => None,
    };
    let (running, message) = match observed {
        Ok(NativeDesktopProbe::Running(_)) => (RunningState::Running, None),
        Ok(NativeDesktopProbe::Stopped) => (RunningState::NotRunning, None),
        Ok(NativeDesktopProbe::Ambiguous) => (RunningState::Unknown, Some(AMBIGUOUS.into())),
        Err(error) => (RunningState::Unknown, Some(error)),
    };
    Ok(NativeDesktopStatus {
        installation_id,
        running,
        instance,
        message,
    })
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
    fn a_start_or_stale_restart_cannot_stop_a_new_generation() {
        let proof = instance_id("one", &key("first"));
        for expected in [None, Some(proof.as_str())] {
            let mut host = Fixture::new([NativeDesktopProbe::Running(key("second"))]);
            assert!(stop_confirmed(&mut host, "one", expected).is_err());
            assert!(host.actions.is_empty());
        }
        let mut host = Fixture::new([NativeDesktopProbe::Running(key("first"))]);
        assert!(stop_confirmed(&mut host, "two", Some(&proof)).is_err());
        assert!(host.actions.is_empty());
    }

    #[test]
    fn a_verified_restart_only_stops_before_the_launch_branch_is_chosen() {
        let proof = instance_id("one", &key("first"));
        let mut host = Fixture::new([
            NativeDesktopProbe::Running(key("first")),
            NativeDesktopProbe::Stopped,
        ]);
        stop_confirmed(&mut host, "one", Some(&proof)).unwrap();
        assert_eq!(host.actions, ["quit"]);
        let mut stopped = Fixture::new([NativeDesktopProbe::Stopped]);
        stop_confirmed(&mut stopped, "one", None).unwrap();
        assert!(stopped.actions.is_empty());
    }

    #[test]
    fn restart_does_not_stop_a_replacement_or_open_another_copy() {
        let proof = instance_id("one", &key("first"));
        let mut host = Fixture::new([
            NativeDesktopProbe::Running(key("first")),
            NativeDesktopProbe::Running(key("second")),
        ]);
        assert!(stop_confirmed(&mut host, "one", Some(&proof)).is_err());
        assert_eq!(host.actions, ["quit"]);
    }

    #[test]
    fn an_ambiguous_observation_during_shutdown_ends_the_restart() {
        let proof = instance_id("one", &key("first"));
        let mut host = Fixture::new([
            NativeDesktopProbe::Running(key("first")),
            NativeDesktopProbe::Ambiguous,
        ]);
        assert!(stop_confirmed(&mut host, "one", Some(&proof)).is_err());
        assert_eq!(host.actions, ["quit"]);
    }

    #[test]
    fn still_running_after_both_waits_does_not_launch_a_second_copy() {
        let mut host = Fixture::new(std::iter::repeat_n(
            NativeDesktopProbe::Running(key("first")),
            2,
        ));
        assert!(request_exit(&mut host, &key("first"), Duration::ZERO, Duration::ZERO).is_err());
        assert_eq!(host.actions, ["quit", "force"]);
    }

    #[test]
    fn verified_exit_is_followed_by_a_normal_launch_and_new_observation() {
        let proof = instance_id("one", &key("first"));
        let mut host = Fixture::new([
            NativeDesktopProbe::Running(key("first")),
            NativeDesktopProbe::Stopped,
            NativeDesktopProbe::Running(key("second")),
        ]);
        let previous = stop_confirmed(&mut host, "one", Some(&proof)).unwrap();
        assert_eq!(
            open_new(&mut host, previous.as_ref()).unwrap(),
            key("second")
        );
        assert_eq!(host.actions, ["quit", "open"]);
    }

    #[test]
    fn a_forced_exit_must_be_followed_by_a_verified_new_process() {
        let mut host = Fixture::new([
            NativeDesktopProbe::Running(key("first")),
            NativeDesktopProbe::Stopped,
            NativeDesktopProbe::Running(key("second")),
        ]);
        let original = key("first");
        request_exit(&mut host, &original, Duration::ZERO, Duration::ZERO).unwrap();
        assert_eq!(open_new(&mut host, Some(&original)).unwrap(), key("second"));
        assert_eq!(host.actions, ["quit", "force", "open"]);
    }

    #[test]
    fn a_restart_cannot_use_the_old_generation_as_its_success_result() {
        let proof = instance_id("one", &key("first"));
        let mut host = Fixture::new([
            NativeDesktopProbe::Running(key("first")),
            NativeDesktopProbe::Stopped,
            NativeDesktopProbe::Running(key("first")),
        ]);
        let previous = stop_confirmed(&mut host, "one", Some(&proof)).unwrap();
        assert!(open_new(&mut host, previous.as_ref()).is_err());
        assert_eq!(host.actions, ["quit", "open"]);
    }

    #[test]
    fn a_desktop_closed_since_confirmation_rejects_the_stale_restart() {
        let proof = instance_id("one", &key("first"));
        let mut host = Fixture::new([NativeDesktopProbe::Stopped]);
        assert!(stop_confirmed(&mut host, "one", Some(&proof)).is_err());
        assert!(host.actions.is_empty());
    }

    #[test]
    fn a_start_opens_a_stopped_desktop_once_without_sending_an_exit_request() {
        let mut host = Fixture::new([
            NativeDesktopProbe::Stopped,
            NativeDesktopProbe::Running(key("new")),
        ]);
        let previous = stop_confirmed(&mut host, "one", None).unwrap();
        assert_eq!(open_new(&mut host, previous.as_ref()).unwrap(), key("new"));
        assert_eq!(host.actions, ["open"]);
    }

    #[test]
    fn ambiguous_input_does_not_change_any_process() {
        let proof = instance_id("one", &key("first"));
        for expected in [None, Some(proof.as_str())] {
            let mut host = Fixture::new([NativeDesktopProbe::Ambiguous]);
            assert!(stop_confirmed(&mut host, "one", expected).is_err());
            assert!(host.actions.is_empty());
        }
    }
}
