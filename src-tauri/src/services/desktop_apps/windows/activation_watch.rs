//! Adapted from CodexPlusPlus packaged_launch.rs. The ordinary desktop main
//! process may appear after the activation process exits.
use std::time::{Duration, Instant};

const AUMID_ACTIVATION_VERIFY_WINDOW: Duration = Duration::from_secs(15);

const AUMID_ACTIVATION_EXIT_GRACE: Duration = Duration::from_secs(2);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum AumidActivationVerdict {
    Ready,
    Pending,
    RetryShellActivation,
    Inconclusive,
}

#[derive(Debug, Clone)]
pub(super) struct AumidActivationWatch {
    started_at: Instant,
    exited_since: Option<Instant>,
}

impl AumidActivationWatch {
    pub(super) fn new(started_at: Instant) -> Self {
        Self {
            started_at,
            exited_since: None,
        }
    }

    pub(super) fn observe(
        &mut self,
        now: Instant,
        desktop_running: bool,
        process_alive: Option<bool>,
    ) -> AumidActivationVerdict {
        if desktop_running {
            return AumidActivationVerdict::Ready;
        }
        match process_alive {
            Some(false) => {
                let since = *self.exited_since.get_or_insert(now);
                if now.saturating_duration_since(since) >= AUMID_ACTIVATION_EXIT_GRACE {
                    return AumidActivationVerdict::RetryShellActivation;
                }
                return AumidActivationVerdict::Pending;
            }
            Some(true) => self.exited_since = None,
            None => {}
        }
        if now.saturating_duration_since(self.started_at) >= AUMID_ACTIVATION_VERIFY_WINDOW {
            AumidActivationVerdict::Inconclusive
        } else {
            AumidActivationVerdict::Pending
        }
    }
}

pub(super) fn wait_for_visible_pid(
    deadline: Instant,
    mut probe: impl FnMut() -> Result<Option<u32>, String>,
    now: impl Fn() -> Instant,
    sleep: impl Fn(Duration),
) -> Result<u32, String> {
    let until = deadline.min(now() + Duration::from_secs(20));
    while now() < until {
        let pid = probe()?;
        // A process query may have taken the last of the window wait budget.
        let remaining = until.saturating_duration_since(now());
        if remaining.is_zero() {
            break;
        }
        if let Some(pid) = pid {
            return Ok(pid);
        }
        sleep(remaining.min(Duration::from_millis(500)));
    }
    Err("Windows opened the selected desktop but no visible window appeared. Check its tray icon and try again.".into())
}

pub(crate) fn activation_arguments(port: Option<&str>) -> Result<String, String> {
    match port {
        None => Ok(String::new()),
        Some(raw) => raw
            .parse::<u16>()
            .ok()
            .filter(|port| *port >= 1024)
            .map(|port| format!("--remote-debugging-port={port}"))
            .ok_or_else(|| "Invalid local Codex port".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_single_non_privileged_local_port_can_reach_the_helper() {
        assert_eq!(activation_arguments(None).unwrap(), "");
        assert_eq!(
            activation_arguments(Some("23456")).unwrap(),
            "--remote-debugging-port=23456"
        );
        for bad in ["", "0", "80", "65536", "23456 --extra", "a"] {
            assert!(activation_arguments(Some(bad)).is_err());
        }
    }

    #[test]
    fn expired_window_wait_skips_the_probe_and_rejects_a_late_pid() {
        let start = Instant::now();
        assert!(wait_for_visible_pid(
            start,
            || panic!("an expired wait must not start a query"),
            || start,
            |_| panic!("an expired wait must not sleep"),
        )
        .is_err());

        let now = std::cell::Cell::new(start);
        assert!(wait_for_visible_pid(
            start + Duration::from_secs(90),
            || {
                now.set(start + Duration::from_secs(20));
                Ok(Some(123))
            },
            || now.get(),
            |_| panic!("a late result must end the wait"),
        )
        .is_err());
    }

    #[test]
    fn window_wait_honors_the_outer_deadline_and_returns_a_timely_pid() {
        let start = Instant::now();
        let now = std::cell::Cell::new(start);
        let deadline = start + Duration::from_millis(750);
        let mut probes = 0;
        let result = wait_for_visible_pid(
            deadline,
            || {
                probes += 1;
                Ok(None)
            },
            || now.get(),
            |wait| now.set(now.get() + wait),
        );
        assert!(result.is_err());
        assert_eq!(probes, 2);
        assert_eq!(now.get(), deadline);
        assert_eq!(
            wait_for_visible_pid(
                deadline,
                || Ok(Some(456)),
                || start,
                |_| panic!("a visible window must return immediately"),
            ),
            Ok(456)
        );
    }

    #[test]
    fn aumid_watch_reports_ready_as_soon_as_desktop_is_running() {
        let start = Instant::now();
        let mut watch = AumidActivationWatch::new(start);
        assert_eq!(
            watch.observe(start, true, Some(false)),
            AumidActivationVerdict::Ready
        );
    }

    #[test]
    fn aumid_watch_falls_back_after_activation_process_exits_without_desktop() {
        let start = Instant::now();
        let mut watch = AumidActivationWatch::new(start);
        let exited = start + Duration::from_millis(500);
        assert_eq!(
            watch.observe(exited, false, Some(false)),
            AumidActivationVerdict::Pending
        );
        assert_eq!(
            watch.observe(exited + Duration::from_secs(1), false, Some(false)),
            AumidActivationVerdict::Pending
        );
        assert_eq!(
            watch.observe(exited + AUMID_ACTIVATION_EXIT_GRACE, false, Some(false)),
            AumidActivationVerdict::RetryShellActivation
        );
    }

    #[test]
    fn aumid_watch_does_not_fall_back_when_the_desktop_appears_during_exit_grace() {
        let start = Instant::now();
        let mut watch = AumidActivationWatch::new(start);
        assert_eq!(
            watch.observe(start, false, Some(false)),
            AumidActivationVerdict::Pending
        );
        assert_eq!(
            watch.observe(start + Duration::from_secs(1), true, Some(false)),
            AumidActivationVerdict::Ready
        );
    }

    #[test]
    fn aumid_watch_waits_for_the_desktop_when_process_stays_alive() {
        let start = Instant::now();
        let mut watch = AumidActivationWatch::new(start);
        assert_eq!(
            watch.observe(start + Duration::from_secs(5), false, Some(true)),
            AumidActivationVerdict::Pending
        );
        assert_eq!(
            watch.observe(start + AUMID_ACTIVATION_VERIFY_WINDOW, false, Some(true)),
            AumidActivationVerdict::Inconclusive
        );
    }

    #[test]
    fn aumid_watch_never_falls_back_when_liveness_is_unknown() {
        let start = Instant::now();
        let mut watch = AumidActivationWatch::new(start);
        assert_eq!(
            watch.observe(start + Duration::from_secs(1), false, None),
            AumidActivationVerdict::Pending
        );
        assert_eq!(
            watch.observe(start + AUMID_ACTIVATION_VERIFY_WINDOW, false, None),
            AumidActivationVerdict::Inconclusive
        );
    }

    #[test]
    fn aumid_watch_resets_exit_grace_when_process_is_seen_alive_again() {
        let start = Instant::now();
        let mut watch = AumidActivationWatch::new(start);
        watch.observe(start, false, Some(false));
        watch.observe(start + Duration::from_secs(1), false, Some(true));
        assert_eq!(
            watch.observe(start + Duration::from_secs(3), false, Some(false)),
            AumidActivationVerdict::Pending
        );
    }
}
