//! Periodic process scanning with `sysinfo`, which uses the native process APIs of
//! each OS (Toolhelp/NtQuery on Windows, libproc/sysctl on macOS).
//!
//! Costs are kept low:
//! * Each scan refreshes only names, parents, and (once per process) the exe path.
//! * Command lines are read **only for interpreter hosts** (node/bun/deno), and only
//!   once per process. Then only the script path is kept (see `script_from_args`).
//! * The working folder is read only for session processes, once per process.
//! * Our own process gets memory/CPU refreshed for the footer.

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};

use super::process::{
    INTERPRETERS, ProcessInfo, ProcessTable, bundle_of, normalize_name, normalize_path, script_from_args,
};
use crate::core::state::{MachineMetrics, SelfMetrics};

pub struct ProcessScanner {
    sys: System,
    self_pid: Pid,
    cores: f32,
    /// Interpreter PIDs whose command line has already been read.
    cmd_loaded: std::collections::HashSet<Pid>,
    /// Working folders of session processes, by (PID, start time).
    cwds: HashMap<(u32, u64), Option<PathBuf>>,
    /// Previous whole-machine (busy, total) CPU times.
    cpu_prev: Option<(u64, u64)>,
    pub last_scan: Duration,
}

impl ProcessScanner {
    pub fn new() -> Option<ProcessScanner> {
        let sys = System::new().ok()?;
        let self_pid = sysinfo::get_current_pid().ok()?;
        let cores = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1) as f32;
        Some(ProcessScanner {
            sys,
            self_pid,
            cores,
            cmd_loaded: Default::default(),
            cwds: Default::default(),
            cpu_prev: None,
            last_scan: Duration::ZERO,
        })
    }

    pub fn self_pid(&self) -> u32 {
        self.self_pid.as_u32()
    }

    pub fn scan(&mut self) -> ProcessTable {
        let start = Instant::now();
        self.sys.refresh_processes_specifics(
            ProcessesToUpdate::All,
            true,
            ProcessRefreshKind::nothing().with_exe(UpdateKind::OnlyIfNotSet),
        );

        // Second, targeted pass: command lines of new interpreter processes only.
        let processes = self.sys.processes();
        self.cmd_loaded.retain(|pid| processes.contains_key(pid));
        let need_cmd: Vec<Pid> = processes
            .iter()
            .filter(|(pid, p)| {
                !self.cmd_loaded.contains(pid)
                    && INTERPRETERS.contains(&normalize_name(&p.name().to_string_lossy()).as_str())
            })
            .map(|(pid, _)| *pid)
            .collect();
        if !need_cmd.is_empty() {
            self.sys.refresh_processes_specifics(
                ProcessesToUpdate::Some(&need_cmd),
                false,
                ProcessRefreshKind::nothing().with_cmd(UpdateKind::OnlyIfNotSet),
            );
            self.cmd_loaded.extend(need_cmd);
        }

        let list = self
            .sys
            .processes()
            .iter()
            // Linux lists threads as tasks; they are not separate processes.
            .filter(|(_, p)| p.thread_kind().is_none())
            .map(|(pid, p)| {
                let name = normalize_name(&p.name().to_string_lossy());
                let exe = p.exe().map(|e| normalize_path(&e.to_string_lossy()));
                let script = if INTERPRETERS.contains(&name.as_str()) {
                    let args: Vec<String> = p
                        .cmd()
                        .iter()
                        .take(8)
                        .map(|a| a.to_string_lossy().into_owned())
                        .collect();
                    script_from_args(&args)
                } else {
                    None
                };
                let bundle = exe.as_deref().and_then(bundle_of);
                ProcessInfo {
                    pid: pid.as_u32(),
                    parent: p.parent().map(Pid::as_u32),
                    name,
                    exe,
                    script,
                    bundle,
                    start_time: p.start_time(),
                }
            })
            .collect();
        self.last_scan = start.elapsed();
        ProcessTable::new(list)
    }

    /// The working folder of each session process. Read once per process: a
    /// process's folder rarely changes, and reading it costs a system call per process.
    pub fn working_dirs(&mut self, sessions: &[(u32, u64)]) -> HashMap<u32, PathBuf> {
        self.cwds.retain(|key, _| sessions.contains(key));
        let missing: Vec<Pid> = sessions
            .iter()
            .filter(|key| !self.cwds.contains_key(key))
            .map(|(pid, _)| Pid::from_u32(*pid))
            .collect();
        if !missing.is_empty() {
            self.sys.refresh_processes_specifics(
                ProcessesToUpdate::Some(&missing),
                false,
                ProcessRefreshKind::nothing().with_cwd(UpdateKind::OnlyIfNotSet),
            );
            for &(pid, start) in sessions {
                if self.cwds.contains_key(&(pid, start)) {
                    continue;
                }
                let cwd = self
                    .sys
                    .process(Pid::from_u32(pid))
                    .and_then(|p| p.cwd())
                    .filter(|c| !c.as_os_str().is_empty())
                    .map(PathBuf::from);
                self.cwds.insert((pid, start), cwd);
            }
        }
        sessions
            .iter()
            .filter_map(|key| Some((key.0, self.cwds.get(key)?.clone()?)))
            .collect()
    }

    /// The whole machine's CPU since the previous call, and its memory now.
    pub fn machine_metrics(&mut self) -> MachineMetrics {
        self.sys.refresh_memory();
        let now = crate::platform::system::cpu_times();
        let cpu_percent = match (self.cpu_prev, now) {
            (Some((b0, t0)), Some((b1, t1))) if t1 > t0 => {
                Some((b1.saturating_sub(b0) as f64 / (t1 - t0) as f64 * 100.0).clamp(0.0, 100.0) as f32)
            }
            _ => None,
        };
        self.cpu_prev = now;
        MachineMetrics {
            cpu_percent,
            memory_used: self.sys.used_memory(),
            memory_total: self.sys.total_memory(),
        }
    }

    /// Memory and CPU of this process since the previous call.
    pub fn self_metrics(&mut self) -> SelfMetrics {
        self.sys.refresh_processes_specifics(
            ProcessesToUpdate::Some(&[self.self_pid]),
            false,
            ProcessRefreshKind::nothing().with_memory().with_cpu(),
        );
        let Some(p) = self.sys.process(self.self_pid) else {
            return SelfMetrics::default();
        };
        let memory_bytes = crate::platform::system::self_memory_bytes().unwrap_or_else(|| p.memory());
        SelfMetrics {
            memory_bytes,
            cpu_percent: p.cpu_usage() / self.cores,
        }
    }
}

/// The outcome of asking a session to stop.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StopRequest {
    /// The process was asked to exit (Unix: SIGTERM) or was ended (Windows).
    Sent,
    /// The OS refused: the process belongs to another user or runs elevated.
    Denied,
    /// The process had already exited.
    Gone,
}

/// Stops a session: the process `pid` and every process it started (`tree`).
///
/// `start_time` must match, so a PID the OS has since reused is never touched.
/// On Windows the whole tree is ended at once (`taskkill /T /F`): console programs
/// have no gentle "please exit" signal that works from outside their console.
/// On Unix `force == false` sends SIGTERM to the session process only, so the agent
/// can shut down its own helpers; `force == true` sends SIGKILL to the whole tree.
pub fn stop_session(pid: u32, start_time: u64, tree: &[u32], force: bool) -> StopRequest {
    let mut sys = match System::new() {
        Ok(s) => s,
        Err(_) => return StopRequest::Denied,
    };
    let target = Pid::from_u32(pid);
    sys.refresh_processes_specifics(ProcessesToUpdate::Some(&[target]), true, ProcessRefreshKind::nothing());
    match sys.process(target) {
        Some(p) if start_time == 0 || p.start_time() == start_time => {}
        _ => return StopRequest::Gone,
    }
    platform_stop(&mut sys, target, tree, force)
}

#[cfg(windows)]
fn platform_stop(_sys: &mut System, pid: Pid, _tree: &[u32], _force: bool) -> StopRequest {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let system_root = std::env::var_os("SystemRoot")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
    let out = std::process::Command::new(system_root.join("System32").join("taskkill.exe"))
        .args(["/PID", &pid.as_u32().to_string(), "/T", "/F"])
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(std::process::Stdio::null())
        .output();
    match out {
        Ok(o) if o.status.success() => StopRequest::Sent,
        Ok(o) => {
            tracing::warn!("taskkill {pid} failed: {}", String::from_utf8_lossy(&o.stderr).trim());
            StopRequest::Denied
        }
        Err(e) => {
            tracing::warn!("cannot run taskkill: {e}");
            StopRequest::Denied
        }
    }
}

#[cfg(not(windows))]
fn platform_stop(sys: &mut System, pid: Pid, tree: &[u32], force: bool) -> StopRequest {
    use sysinfo::Signal;
    if !force {
        return match sys.process(pid).and_then(|p| p.kill_with(Signal::Term)) {
            Some(true) => StopRequest::Sent,
            _ => StopRequest::Denied,
        };
    }
    let pids: Vec<Pid> = tree.iter().map(|p| Pid::from_u32(*p)).collect();
    sys.refresh_processes_specifics(ProcessesToUpdate::Some(&pids), false, ProcessRefreshKind::nothing());
    let root_ok = sys
        .process(pid)
        .is_some_and(|p| p.kill_with(Signal::Kill) == Some(true));
    for child in &pids {
        if let Some(p) = sys.process(*child) {
            let _ = p.kill_with(Signal::Kill);
        }
    }
    if root_ok {
        StopRequest::Sent
    } else {
        StopRequest::Denied
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scan_finds_this_test_process() {
        let mut s = ProcessScanner::new().expect("scanner");
        let table = s.scan();
        assert!(table.processes.len() > 1);
        let me = table
            .processes
            .iter()
            .find(|p| p.pid == s.self_pid())
            .expect("self in table");
        assert!(!me.name.is_empty());
        assert!(!me.name.ends_with(".exe"));
        let m = s.self_metrics();
        assert!(m.memory_bytes > 0);
        let first = s.machine_metrics();
        assert!(first.memory_total > 0 && first.memory_used <= first.memory_total);
        std::thread::sleep(std::time::Duration::from_millis(50));
        let second = s.machine_metrics();
        if let Some(cpu) = second.cpu_percent {
            assert!((0.0..=100.0).contains(&cpu));
        }
    }

    #[test]
    fn working_dir_of_this_process() {
        let mut s = ScannerHarness::new();
        let me = s.0.self_pid();
        let table = s.0.scan();
        let start = table.get(me).expect("self").start_time;
        let dirs = s.0.working_dirs(&[(me, start)]);
        let expected = std::env::current_dir().unwrap();
        assert_eq!(
            dirs.get(&me).map(|d| d.canonicalize().unwrap()),
            Some(expected.canonicalize().unwrap())
        );
    }

    #[cfg(unix)]
    #[test]
    fn stop_session_ends_a_child_and_ignores_a_reused_pid() {
        let mut child = std::process::Command::new("sleep").arg("30").spawn().expect("sleep");
        let pid = child.id();
        let mut s = ScannerHarness::new();
        let table = s.0.scan();
        let start = table.get(pid).expect("child in table").start_time;
        assert_eq!(
            stop_session(pid, start + 1000, &[], false),
            StopRequest::Gone,
            "wrong start time"
        );
        assert_eq!(stop_session(pid, start, &[], false), StopRequest::Sent);
        let status = child.wait().expect("wait");
        assert!(!status.success());
        assert_eq!(stop_session(pid, start, &[], false), StopRequest::Gone);
    }

    struct ScannerHarness(ProcessScanner);

    impl ScannerHarness {
        fn new() -> ScannerHarness {
            ScannerHarness(ProcessScanner::new().expect("scanner"))
        }
    }
}
