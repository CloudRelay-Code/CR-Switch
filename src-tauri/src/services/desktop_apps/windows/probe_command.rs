//! PowerShell registration and process queries must release their worker on timeout.
use std::ffi::c_void;
use std::io::{self, Read};
use std::os::windows::io::AsRawHandle;
use std::process::{Child, Command, Output, Stdio};
use std::time::{Duration, Instant};

#[link(name = "kernel32")]
extern "system" {
    fn PeekNamedPipe(
        pipe: *mut c_void,
        buffer: *mut c_void,
        buffer_size: u32,
        bytes_read: *mut u32,
        available: *mut u32,
        remaining: *mut u32,
    ) -> i32;
}

// Read only bytes already in the pipe. An inherited writer can otherwise keep
// a reader blocked even after the direct PowerShell process has exited.
fn drain(
    pipe: &mut (impl Read + AsRawHandle),
    bytes: &mut Vec<u8>,
    max: usize,
) -> Result<(), String> {
    let mut available = 0;
    let peeked = unsafe {
        PeekNamedPipe(
            pipe.as_raw_handle(),
            std::ptr::null_mut(),
            0,
            std::ptr::null_mut(),
            &mut available,
            std::ptr::null_mut(),
        )
    };
    if peeked == 0 {
        let err = io::Error::last_os_error();
        if err.kind() == io::ErrorKind::BrokenPipe {
            return Ok(());
        }
        return Err(format!(
            "Cannot inspect Windows desktop query output: {err}"
        ));
    }
    let count = available as usize;
    if count > max.saturating_sub(bytes.len()) {
        return Err("Windows desktop query exceeded its output limit.".into());
    }
    let start = bytes.len();
    bytes.resize(start + count, 0);
    pipe.read_exact(&mut bytes[start..])
        .map_err(|e| format!("Cannot read Windows desktop query output: {e}"))
}

fn collect(child: &mut Child, deadline: Instant) -> Result<Output, String> {
    let mut out = child
        .stdout
        .take()
        .ok_or("Windows desktop query has no output pipe")?;
    let mut err = child
        .stderr
        .take()
        .ok_or("Windows desktop query has no error pipe")?;
    let (mut stdout, mut stderr) = (Vec::new(), Vec::new());
    loop {
        // Sample exit first so a last write between two polls is collected.
        let exited = child.try_wait().map_err(|e| e.to_string())?;
        drain(&mut out, &mut stdout, 1024 * 1024)?;
        drain(&mut err, &mut stderr, 64 * 1024)?;
        if let Some(status) = exited {
            return Ok(Output {
                status,
                stdout,
                stderr,
            });
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err("Windows desktop query timed out. Refresh its status.".into());
        }
        std::thread::sleep(remaining.min(Duration::from_millis(15)));
    }
}

pub(super) fn output(command: &mut Command, wait: Duration) -> Result<Output, String> {
    let deadline = Instant::now() + wait;
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("Cannot start Windows desktop query: {e}"))?;
    let result = collect(&mut child, deadline);
    if result.is_err() && child.kill().is_ok() {
        // Windows termination is asynchronous. Release the process handle even
        // if Windows takes longer than the cleanup grace to finish pending I/O.
        let cleanup = Instant::now() + Duration::from_secs(1);
        while Instant::now() < cleanup && matches!(child.try_wait(), Ok(None)) {
            std::thread::sleep(Duration::from_millis(10));
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;
    use std::time::{Duration, Instant};

    fn shell(script: &str) -> Command {
        let mut command = Command::new("powershell.exe");
        command.args(["-NoProfile", "-NonInteractive", "-Command", script]);
        command
    }

    #[test]
    fn an_expired_query_is_reaped_and_another_query_can_run() {
        let start = Instant::now();
        let error = output(
            &mut shell("Start-Sleep -Seconds 15"),
            Duration::from_millis(200),
        )
        .unwrap_err();
        assert!(error.contains("timed out"), "{error}");
        assert!(start.elapsed() < Duration::from_secs(5));
        let result = output(
            &mut shell("[Console]::Write('next')"),
            Duration::from_secs(8),
        )
        .unwrap();
        assert!(result.status.success());
        assert_eq!(result.stdout, b"next");
    }

    #[test]
    fn drains_both_pipes_while_the_query_is_running() {
        let result = output(
            &mut shell("[Console]::Write('a' * 100000); [Console]::Error.Write('b' * 36000)"),
            Duration::from_secs(8),
        )
        .unwrap();
        assert!(result.status.success());
        assert_eq!(result.stdout, vec![b'a'; 100000]);
        assert_eq!(result.stderr, vec![b'b'; 36000]);
    }

    #[test]
    fn oversized_output_terminates_the_query() {
        let error = output(
            &mut shell("[Console]::Error.Write('x' * 90000); Start-Sleep -Seconds 15"),
            Duration::from_secs(8),
        )
        .unwrap_err();
        assert!(error.contains("output limit"), "{error}");
    }
}
