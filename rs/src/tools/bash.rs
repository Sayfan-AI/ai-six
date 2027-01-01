//! Run shell commands with `bash -c`.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use serde_json::{Value, json};

use super::{MAX_OUTPUT_BYTES, truncate_middle};
use crate::tool::{Tool, opt_u64, str_arg};

pub const DEFAULT_TIMEOUT_SECS: u64 = 120;
pub const MAX_TIMEOUT_SECS: u64 = 600;
/// How long to keep reading after bash exits, in case a background process holds the pipes.
const PIPE_GRACE: Duration = Duration::from_millis(500);

pub struct Bash {
    cwd: PathBuf,
}

impl Bash {
    pub fn new(cwd: &Path) -> Self {
        Bash {
            cwd: cwd.to_path_buf(),
        }
    }
}

type Buffer = Arc<Mutex<Vec<u8>>>;

fn spawn_reader<R: Read + Send + 'static>(mut reader: R) -> (Buffer, JoinHandle<()>) {
    let buffer: Buffer = Arc::default();
    let sink = buffer.clone();
    let handle = thread::spawn(move || {
        let mut chunk = [0u8; 8192];
        loop {
            match reader.read(&mut chunk) {
                Ok(0) | Err(_) => break,
                Ok(n) => sink.lock().unwrap().extend_from_slice(&chunk[..n]),
            }
        }
    });
    (buffer, handle)
}

/// Wait for a reader to hit EOF until the deadline; if it's still blocked, leave it detached.
fn wait_reader(handle: JoinHandle<()>, deadline: Instant) {
    while !handle.is_finished() && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(5));
    }
    if handle.is_finished() {
        let _ = handle.join();
    }
}

fn kill_process_group(child: &mut Child) {
    #[cfg(unix)]
    unsafe {
        // The child leads its own process group, so this also kills anything it started.
        libc::kill(-(child.id() as libc::pid_t), libc::SIGKILL);
    }
    let _ = child.kill();
}

impl Tool for Bash {
    fn name(&self) -> &str {
        "bash"
    }

    fn description(&self) -> String {
        format!(
            "Run a shell command with `bash -c` in {} and return its stdout, stderr and exit code. \
             Each call starts a fresh shell in that directory, so chain dependent steps with && \
             (for example `cd sub && make`). Output over {MAX_OUTPUT_BYTES} bytes per stream is \
             truncated in the middle. Commands are killed after timeout_seconds (default \
             {DEFAULT_TIMEOUT_SECS}, max {MAX_TIMEOUT_SECS}). Start background processes with \
             their output redirected, for example `server > server.log 2>&1 &`.",
            self.cwd.display()
        )
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "command": {"type": "string", "description": "The bash command to run"},
                "timeout_seconds": {
                    "type": "integer",
                    "description": format!("Seconds before the command is killed (default {DEFAULT_TIMEOUT_SECS}, max {MAX_TIMEOUT_SECS})"),
                },
            },
            "required": ["command"],
        })
    }

    fn run(&self, args: &Value) -> Result<String> {
        let command = str_arg(args, "command")?;
        let timeout = opt_u64(args, "timeout_seconds")?
            .unwrap_or(DEFAULT_TIMEOUT_SECS)
            .clamp(1, MAX_TIMEOUT_SECS);

        let mut cmd = Command::new("bash");
        cmd.arg("-c")
            .arg(command)
            .current_dir(&self.cwd)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            cmd.process_group(0);
        }
        let mut child = cmd
            .spawn()
            .with_context(|| format!("failed to start bash in {}", self.cwd.display()))?;
        let (stdout, stdout_reader) = spawn_reader(child.stdout.take().expect("piped stdout"));
        let (stderr, stderr_reader) = spawn_reader(child.stderr.take().expect("piped stderr"));

        let deadline = Instant::now() + Duration::from_secs(timeout);
        let status = loop {
            if let Some(status) = child.try_wait()? {
                break Some(status);
            }
            if Instant::now() >= deadline {
                kill_process_group(&mut child);
                let _ = child.wait();
                break None;
            }
            thread::sleep(Duration::from_millis(10));
        };
        let grace = Instant::now() + PIPE_GRACE;
        wait_reader(stdout_reader, grace);
        wait_reader(stderr_reader, grace);

        let mut result = truncate_middle(&stdout.lock().unwrap(), MAX_OUTPUT_BYTES);
        let stderr = stderr.lock().unwrap();
        if !stderr.is_empty() {
            if !result.is_empty() && !result.ends_with('\n') {
                result.push('\n');
            }
            result.push_str("[stderr]\n");
            result.push_str(&truncate_middle(&stderr, MAX_OUTPUT_BYTES));
        }
        if !result.is_empty() && !result.ends_with('\n') {
            result.push('\n');
        }
        match status {
            Some(status) => match status.code() {
                Some(code) => result.push_str(&format!("[exit code: {code}]")),
                None => {
                    #[cfg(unix)]
                    {
                        use std::os::unix::process::ExitStatusExt;
                        let signal = status.signal().unwrap_or_default();
                        result.push_str(&format!("[killed by signal {signal}]"));
                    }
                    #[cfg(not(unix))]
                    result.push_str("[terminated]");
                }
            },
            None => result.push_str(&format!(
                "[timed out after {timeout}s; process group killed]"
            )),
        }
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(cwd: &Path, args: Value) -> String {
        Bash::new(cwd).run(&args).unwrap()
    }

    #[test]
    fn reports_stdout_stderr_and_exit_code() {
        let dir = tempfile::tempdir().unwrap();
        let out = run(
            dir.path(),
            json!({"command": "echo hi; echo oops >&2; exit 3"}),
        );
        assert_eq!(out, "hi\n[stderr]\noops\n[exit code: 3]");
    }

    #[test]
    fn runs_in_the_working_directory() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("marker.txt"), "").unwrap();
        let out = run(dir.path(), json!({"command": "ls"}));
        assert_eq!(out, "marker.txt\n[exit code: 0]");
    }

    #[test]
    fn kills_commands_that_time_out() {
        let dir = tempfile::tempdir().unwrap();
        let start = Instant::now();
        let out = run(
            dir.path(),
            json!({"command": "echo start; sleep 30", "timeout_seconds": 1}),
        );
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "took {:?}",
            start.elapsed()
        );
        assert_eq!(out, "start\n[timed out after 1s; process group killed]");
    }

    #[test]
    fn does_not_hang_on_background_processes_holding_pipes() {
        let dir = tempfile::tempdir().unwrap();
        let start = Instant::now();
        let out = run(dir.path(), json!({"command": "sleep 30 & echo started"}));
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "took {:?}",
            start.elapsed()
        );
        assert_eq!(out, "started\n[exit code: 0]");
    }

    #[test]
    fn truncates_large_output() {
        let dir = tempfile::tempdir().unwrap();
        let out = run(
            dir.path(),
            json!({"command": "head -c 100000 /dev/zero | tr '\\0' a"}),
        );
        assert!(out.contains("bytes truncated"));
        assert!(out.len() < MAX_OUTPUT_BYTES + 200);
    }
}
