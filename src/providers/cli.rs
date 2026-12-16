//! Running provider CLIs: locating them and running them without blocking the worker.

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

/// Finds `name` in an explicit path, on `PATH`, or in the usual install directories.
/// An app started from Finder or at login gets a minimal `PATH`, so we look further.
pub fn locate(name: &str, explicit: Option<&str>) -> Option<PathBuf> {
    if let Some(p) = explicit.map(PathBuf::from) {
        return p.is_file().then_some(p);
    }
    let path_dirs = std::env::var_os("PATH")
        .map(|p| std::env::split_paths(&p).collect::<Vec<_>>())
        .unwrap_or_default();
    path_dirs
        .into_iter()
        .chain(crate::platform::process::cli_search_dirs())
        .flat_map(|dir| executable_names(name).into_iter().map(move |n| dir.join(n)))
        .find(|candidate| candidate.is_file())
}

fn executable_names(name: &str) -> Vec<String> {
    if cfg!(windows) {
        vec![format!("{name}.exe")]
    } else {
        vec![name.to_owned()]
    }
}

/// Removes ANSI escape sequences (CSI and OSC) and carriage returns.
pub fn strip_ansi(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut chars = input.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\u{1b}' => match chars.peek() {
                Some('[') => {
                    chars.next();
                    // CSI: parameters until a final byte in @..~
                    for c in chars.by_ref() {
                        if ('@'..='~').contains(&c) {
                            break;
                        }
                    }
                }
                Some(']') => {
                    chars.next();
                    // OSC: until BEL or ST (ESC \)
                    while let Some(c) = chars.next() {
                        if c == '\u{7}' {
                            break;
                        }
                        if c == '\u{1b}' && chars.peek() == Some(&'\\') {
                            chars.next();
                            break;
                        }
                    }
                }
                _ => {
                    chars.next();
                }
            },
            '\r' => {}
            _ => out.push(c),
        }
    }
    out
}

/// Outcome of a finished CLI job.
#[derive(Debug)]
pub enum JobResult {
    Finished {
        success: bool,
        stdout: String,
        stderr: String,
    },
    TimedOut,
    Failed(String),
}

/// A CLI process that is polled to completion with a deadline.
///
/// Its stdout and stderr are drained by two threads while it runs. Reading them
/// only after exit deadlocks: a CLI that prints more than the pipe buffer holds
/// (4 KB on Windows; a spinner on stderr is enough) blocks on its write and never
/// exits.
pub struct CliJob {
    child: Child,
    deadline: Instant,
    stdout: Option<std::thread::JoinHandle<Vec<u8>>>,
    stderr: Option<std::thread::JoinHandle<Vec<u8>>>,
}

/// Most output kept per stream; the rest is read and dropped.
const MAX_OUTPUT: usize = 1 << 20;

fn drain(stream: Option<impl std::io::Read + Send + 'static>) -> Option<std::thread::JoinHandle<Vec<u8>>> {
    let mut stream = stream?;
    std::thread::Builder::new()
        .name("cli-output".into())
        .spawn(move || {
            let mut kept = Vec::new();
            let mut buf = [0u8; 8192];
            loop {
                match stream.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        let room = MAX_OUTPUT.saturating_sub(kept.len());
                        kept.extend_from_slice(&buf[..n.min(room)]);
                    }
                }
            }
            kept
        })
        .ok()
}

impl CliJob {
    pub fn spawn(program: &Path, args: &[&str], timeout: Duration) -> std::io::Result<CliJob> {
        Self::spawn_with(program, args, &[], timeout)
    }

    /// As `spawn`, with extra environment variables, run from the temp directory
    /// (so the CLI sees no project files).
    pub fn spawn_with(
        program: &Path,
        args: &[&str],
        env: &[(&str, &str)],
        timeout: Duration,
    ) -> std::io::Result<CliJob> {
        let mut cmd = Command::new(program);
        cmd.current_dir(std::env::temp_dir());
        cmd.envs(env.iter().copied());
        cmd.args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .env("NO_COLOR", "1")
            .env("TERM", "dumb");
        crate::platform::process::configure_background_command(&mut cmd);
        let mut child = cmd.spawn()?;
        let stdout = drain(child.stdout.take());
        let stderr = drain(child.stderr.take());
        Ok(CliJob {
            child,
            deadline: Instant::now() + timeout,
            stdout,
            stderr,
        })
    }

    /// `None` while the job is still running.
    pub fn poll(&mut self) -> Option<JobResult> {
        match self.child.try_wait() {
            Ok(Some(status)) => {
                // The streams close when the process exits, unless a grandchild
                // kept them open; then join would wait for it too, so only join a
                // reader that has finished.
                let take = |h: &mut Option<std::thread::JoinHandle<Vec<u8>>>| {
                    let deadline = Instant::now() + Duration::from_millis(500);
                    while h.as_ref().is_some_and(|h| !h.is_finished()) && Instant::now() < deadline {
                        std::thread::sleep(Duration::from_millis(10));
                    }
                    match h.take() {
                        Some(h) if h.is_finished() => h.join().unwrap_or_default(),
                        _ => Vec::new(),
                    }
                };
                let stdout = take(&mut self.stdout);
                let stderr = take(&mut self.stderr);
                Some(JobResult::Finished {
                    success: status.success(),
                    stdout: String::from_utf8_lossy(&stdout).into_owned(),
                    stderr: String::from_utf8_lossy(&stderr).into_owned(),
                })
            }
            Ok(None) if Instant::now() >= self.deadline => {
                self.kill();
                Some(JobResult::TimedOut)
            }
            Ok(None) => None,
            Err(e) => Some(JobResult::Failed(e.to_string())),
        }
    }

    /// Waits for the job (for use on a background thread).
    pub fn wait(mut self) -> JobResult {
        loop {
            if let Some(r) = self.poll() {
                return r;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    pub fn kill(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Drop for CliJob {
    fn drop(&mut self) {
        if let Ok(None) = self.child.try_wait() {
            self.kill();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_ansi_sequences() {
        let s = "\u{1b}[1m\u{1b}[38;5;141mKIRO PRO\u{1b}[0m\r\n\u{1b}]8;;https://x\u{7}link\u{1b}]8;;\u{1b}\\ ok";
        assert_eq!(strip_ansi(s), "KIRO PRO\nlink ok");
    }

    #[test]
    fn missing_explicit_path_is_not_found() {
        assert!(locate("definitely-not-a-real-cli-xyz", None).is_none());
        assert!(locate("x", Some("/definitely/not/here")).is_none());
    }

    fn wait(mut job: CliJob) -> JobResult {
        loop {
            if let Some(r) = job.poll() {
                break r;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// A CLI that writes more than a pipe buffer holds must still finish: its
    /// output is drained while it runs (kiro-cli's MCP spinner on stderr hung).
    #[test]
    fn large_output_does_not_block_the_cli() {
        #[cfg(unix)]
        let job = CliJob::spawn(
            Path::new("/bin/sh"),
            &["-c", "head -c 300000 /dev/zero | tr '\\0' x >&2; echo done"],
            Duration::from_secs(20),
        );
        #[cfg(windows)]
        let job = CliJob::spawn(
            Path::new("powershell"),
            &["-NoProfile", "-Command", "[Console]::Error.Write('x' * 300000); 'done'"],
            Duration::from_secs(60),
        );
        let res = wait(job.unwrap());
        match res {
            JobResult::Finished { stdout, stderr, .. } => {
                assert_eq!(stdout.trim(), "done");
                assert_eq!(stderr.len(), 300000);
            }
            other => panic!("expected the job to finish, got {other:?}"),
        }
    }

    #[cfg(unix)]
    #[test]
    fn job_runs_and_times_out() {
        let mut ok = CliJob::spawn(Path::new("/bin/sh"), &["-c", "echo hi"], Duration::from_secs(5)).unwrap();
        let res = loop {
            if let Some(r) = ok.poll() {
                break r;
            }
            std::thread::sleep(Duration::from_millis(10));
        };
        assert!(matches!(res, JobResult::Finished { success: true, ref stdout, .. } if stdout.trim() == "hi"));

        let mut slow = CliJob::spawn(Path::new("/bin/sh"), &["-c", "sleep 5"], Duration::from_millis(100)).unwrap();
        let res = loop {
            if let Some(r) = slow.poll() {
                break r;
            }
            std::thread::sleep(Duration::from_millis(20));
        };
        assert!(matches!(res, JobResult::TimedOut));
    }
}
