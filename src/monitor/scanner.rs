//! Periodic process scanning with `sysinfo`, which uses the native process APIs of
//! each OS (Toolhelp/NtQuery on Windows, libproc/sysctl on macOS).
//!
//! Costs are kept low:
//! * Each scan refreshes only names, parents, and (once per process) the exe path.
//! * Command lines are read **only for interpreter hosts** (node/bun/deno), and only
//!   once per process. Then only the script path is kept (see `script_from_args`).
//! * Our own process gets memory/CPU refreshed for the footer.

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
                }
            })
            .collect();
        self.last_scan = start.elapsed();
        ProcessTable::new(list)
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
}
