//! OS-neutral process model, detection rules, and session counting.

use std::collections::{HashMap, HashSet};

/// A running process, normalized so that provider rules never see OS-specific spellings.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ProcessInfo {
    pub pid: u32,
    pub parent: Option<u32>,
    /// Lower-case executable name without the `.exe` extension.
    pub name: String,
    /// Lower-case executable path using `/` separators, when it can be read.
    pub exe: Option<String>,
    /// For interpreter hosts (node, bun, deno) only: the lower-case script path being run.
    /// Taken only when the argument looks like a file path, so prompts are never captured.
    pub script: Option<String>,
    /// macOS: the enclosing `.app` bundle name (lower-case, e.g. `claude.app`).
    pub bundle: Option<String>,
}

/// Interpreters whose script argument identifies the actual tool.
pub const INTERPRETERS: &[&str] = &["node", "bun", "deno"];

/// Normalizes an executable name: lower-case, without a trailing `.exe`.
pub fn normalize_name(name: &str) -> String {
    let lower = name.trim().to_ascii_lowercase();
    lower.strip_suffix(".exe").map(str::to_owned).unwrap_or(lower)
}

/// Normalizes a path: lower-case, `/` separators.
pub fn normalize_path(path: &str) -> String {
    path.replace('\\', "/").to_ascii_lowercase()
}

/// Extracts the bundle name from a macOS executable path such as
/// `/applications/claude.app/contents/macos/claude`.
pub fn bundle_of(exe: &str) -> Option<String> {
    let idx = exe.find(".app/contents/")?;
    let start = exe[..idx].rfind('/').map(|i| i + 1).unwrap_or(0);
    Some(exe[start..idx + 4].to_owned())
}

/// Picks the script argument of an interpreter command line. Flags are skipped.
/// The value is used only when it looks like a file path. Anything else could be
/// user text (a prompt) and is ignored.
pub fn script_from_args<S: AsRef<str>>(args: &[S]) -> Option<String> {
    let arg = args.iter().skip(1).map(AsRef::as_ref).find(|a| !a.starts_with('-'))?;
    let looks_like_path = arg.contains('/')
        || arg.contains('\\')
        || [".js", ".mjs", ".cjs", ".ts"]
            .iter()
            .any(|ext| arg.to_ascii_lowercase().ends_with(ext));
    looks_like_path.then(|| normalize_path(arg))
}

/// Static detection rules of a provider. User-configured extra names are added at match time.
#[derive(Debug, Clone, Copy)]
pub struct MatchRules {
    /// Exact normalized executable names.
    pub names: &'static [&'static str],
    /// Substrings of the normalized executable path.
    pub exe_contains: &'static [&'static str],
    /// Substrings of the interpreter script path (Node-based CLIs).
    pub script_contains: &'static [&'static str],
    /// Substrings of the exe path that exclude a process (e.g. desktop apps sharing a name).
    pub exclude_exe_contains: &'static [&'static str],
}

impl MatchRules {
    pub fn matches(&self, p: &ProcessInfo, extra_names: &[String]) -> bool {
        let exe = p.exe.as_deref().unwrap_or("");
        if self.exclude_exe_contains.iter().any(|x| exe.contains(x)) {
            return false;
        }
        if self.names.contains(&p.name.as_str()) || extra_names.iter().any(|n| normalize_name(n) == p.name) {
            return true;
        }
        if !exe.is_empty() && self.exe_contains.iter().any(|x| exe.contains(x)) {
            return true;
        }
        match &p.script {
            Some(script) => self.script_contains.iter().any(|x| script.contains(x)),
            None => false,
        }
    }
}

/// A process list with parent lookups.
#[derive(Debug, Default, Clone)]
pub struct ProcessTable {
    pub processes: Vec<ProcessInfo>,
    parent_of: HashMap<u32, u32>,
}

impl ProcessTable {
    pub fn new(processes: Vec<ProcessInfo>) -> ProcessTable {
        let parent_of = processes
            .iter()
            .filter_map(|p| p.parent.map(|pp| (p.pid, pp)))
            .collect();
        ProcessTable { processes, parent_of }
    }

    /// Ancestors from the nearest to the farthest. Depth is bounded and cycles are cut.
    pub fn ancestors(&self, pid: u32) -> impl Iterator<Item = u32> + '_ {
        let mut seen = HashSet::new();
        seen.insert(pid);
        let mut cur = pid;
        std::iter::from_fn(move || {
            let parent = *self.parent_of.get(&cur)?;
            if parent == 0 || !seen.insert(parent) || seen.len() > 64 {
                return None;
            }
            cur = parent;
            Some(parent)
        })
    }

    pub fn is_descendant_of(&self, pid: u32, ancestor: u32) -> bool {
        self.ancestors(pid).any(|a| a == ancestor)
    }

    /// Counts sessions. Matching processes are grouped into trees, and only the
    /// top-most matching process of each tree counts. A CLI that spawns helper
    /// or child processes of itself therefore counts once, and separate terminals
    /// count separately. Processes started by `exclude_root` (this app, e.g.
    /// its own `kiro-cli /usage` query) are ignored.
    pub fn count_sessions<F: Fn(&ProcessInfo) -> bool>(&self, is_match: F, exclude_root: Option<u32>) -> u32 {
        let matched: HashSet<u32> = self
            .processes
            .iter()
            .filter(|p| exclude_root.is_none_or(|root| p.pid != root && !self.is_descendant_of(p.pid, root)))
            .filter(|p| is_match(p))
            .map(|p| p.pid)
            .collect();
        let is_root = |pid: u32| {
            !self.ancestors(pid).any(|a| {
                // A parent cycle can only come from PID reuse. Keep its smallest PID as
                // the root so the session is still counted once.
                matched.contains(&a) && !(pid < a && self.is_descendant_of(a, pid))
            })
        };
        matched.iter().filter(|&&pid| is_root(pid)).count() as u32
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RULES: MatchRules = MatchRules {
        names: &["claude"],
        exe_contains: &["/claude/versions/"],
        script_contains: &["@anthropic-ai/claude-code"],
        exclude_exe_contains: &["claude.app/", "/anthropicclaude/"],
    };

    fn p(pid: u32, parent: u32, name: &str) -> ProcessInfo {
        ProcessInfo {
            pid,
            parent: Some(parent),
            name: normalize_name(name),
            ..Default::default()
        }
    }

    #[test]
    fn name_normalization() {
        assert_eq!(normalize_name("Claude.EXE"), "claude");
        assert_eq!(normalize_name("kiro-cli"), "kiro-cli");
        assert_eq!(
            normalize_path(r"C:\Users\A\AppData\Local\AnthropicClaude\claude.exe"),
            "c:/users/a/appdata/local/anthropicclaude/claude.exe"
        );
    }

    #[test]
    fn bundle_extraction() {
        assert_eq!(
            bundle_of("/applications/claude.app/contents/macos/claude").as_deref(),
            Some("claude.app")
        );
        assert_eq!(bundle_of("/usr/local/bin/claude"), None);
    }

    #[test]
    fn script_only_from_path_like_args() {
        assert_eq!(
            script_from_args(&[
                "node",
                "--no-warnings",
                "/usr/lib/node_modules/@anthropic-ai/claude-code/cli.js",
                "-p",
                "fix bug"
            ])
            .as_deref(),
            Some("/usr/lib/node_modules/@anthropic-ai/claude-code/cli.js")
        );
        // Free text (a possible prompt) is never captured.
        assert_eq!(script_from_args(&["node", "please refactor this"]), None);
        assert_eq!(script_from_args(&["node"]), None);
        assert_eq!(script_from_args(&["bun", "Index.TS"]).as_deref(), Some("index.ts"));
    }

    #[test]
    fn rules_match_cli_variants_and_exclude_desktop_apps() {
        let cli = p(10, 1, "claude.exe");
        assert!(RULES.matches(&cli, &[]));

        let native = ProcessInfo {
            name: "2.1.90".into(),
            exe: Some("/home/u/.local/share/claude/versions/2.1.90".into()),
            ..p(11, 1, "x")
        };
        assert!(RULES.matches(&native, &[]));

        let node = ProcessInfo {
            script: Some("/opt/homebrew/lib/node_modules/@anthropic-ai/claude-code/cli.js".into()),
            ..p(12, 1, "node")
        };
        assert!(RULES.matches(&node, &[]));

        let desktop_mac = ProcessInfo {
            exe: Some("/applications/claude.app/contents/macos/claude".into()),
            ..p(13, 1, "Claude")
        };
        assert!(!RULES.matches(&desktop_mac, &[]));
        let desktop_win = ProcessInfo {
            exe: Some("c:/users/a/appdata/local/anthropicclaude/app-1/claude.exe".into()),
            ..p(14, 1, "claude.exe")
        };
        assert!(!RULES.matches(&desktop_win, &[]));

        let other = p(15, 1, "node");
        assert!(!RULES.matches(&other, &[]));
        assert!(RULES.matches(&p(16, 1, "my-claude-wrapper"), &["My-Claude-Wrapper.exe".to_string()]));
    }

    #[test]
    fn sessions_dedupe_child_processes() {
        // terminal(1) -> claude(10) -> claude(11) child; terminal(2) -> claude(20); unrelated node(30)
        let table = ProcessTable::new(vec![
            p(1, 0, "wt"),
            p(2, 0, "zsh"),
            p(10, 1, "claude"),
            p(11, 10, "claude"),
            p(12, 11, "rg"),
            p(20, 2, "claude"),
            p(30, 2, "node"),
        ]);
        assert_eq!(table.count_sessions(|p| RULES.matches(p, &[]), None), 2);
    }

    #[test]
    fn sessions_ignore_processes_spawned_by_this_app() {
        let table = ProcessTable::new(vec![
            p(100, 1, "ai-monitor"),
            p(101, 100, "kiro-cli"),
            p(102, 101, "kiro-cli-chat"),
            p(200, 1, "kiro-cli"),
        ]);
        let is_kiro = |p: &ProcessInfo| p.name.starts_with("kiro-cli");
        assert_eq!(table.count_sessions(is_kiro, Some(100)), 1);
        assert_eq!(table.count_sessions(is_kiro, None), 2);
    }

    #[test]
    fn ancestry_survives_cycles_and_missing_parents() {
        let table = ProcessTable::new(vec![p(5, 6, "a"), p(6, 5, "b"), p(7, 999, "c")]);
        assert_eq!(table.ancestors(5).collect::<Vec<_>>(), vec![6]);
        assert_eq!(table.ancestors(7).collect::<Vec<_>>(), vec![999]);
        // The 5 <-> 6 cycle (a PID-reuse artefact) counts once, 7 counts once.
        assert_eq!(table.count_sessions(|_| true, None), 2);
    }
}
