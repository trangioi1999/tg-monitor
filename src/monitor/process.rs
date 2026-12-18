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
    /// Start time in seconds since the Unix epoch (0 when unknown). With the PID it
    /// identifies the process, so a reused PID is never mistaken for it.
    pub start_time: u64,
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
    index_of: HashMap<u32, usize>,
}

impl ProcessTable {
    pub fn new(processes: Vec<ProcessInfo>) -> ProcessTable {
        let parent_of = processes
            .iter()
            .filter_map(|p| p.parent.map(|pp| (p.pid, pp)))
            .collect();
        let index_of = processes.iter().enumerate().map(|(i, p)| (p.pid, i)).collect();
        ProcessTable {
            processes,
            parent_of,
            index_of,
        }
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

    /// Counts sessions. See [`ProcessTable::session_roots`].
    pub fn count_sessions<F: Fn(&ProcessInfo) -> bool>(&self, is_match: F, exclude_root: Option<u32>) -> u32 {
        self.session_roots(is_match, exclude_root).len() as u32
    }

    /// The process of each session, sorted by PID. Matching processes are grouped
    /// into trees, and only the top-most matching process of each tree is a session.
    /// A CLI that spawns helper or child processes of itself therefore counts once,
    /// and separate terminals count separately. Processes started by `exclude_root`
    /// (this app, e.g. its own `kiro-cli /usage` query) are ignored.
    pub fn session_roots<F: Fn(&ProcessInfo) -> bool>(&self, is_match: F, exclude_root: Option<u32>) -> Vec<u32> {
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
        let mut roots: Vec<u32> = matched.iter().copied().filter(|&pid| is_root(pid)).collect();
        roots.sort_unstable();
        roots
    }

    pub fn get(&self, pid: u32) -> Option<&ProcessInfo> {
        self.index_of.get(&pid).map(|&i| &self.processes[i])
    }

    /// Every process started by `pid`, at any depth.
    pub fn descendants(&self, pid: u32) -> Vec<u32> {
        self.processes
            .iter()
            .filter(|p| p.pid != pid && self.is_descendant_of(p.pid, pid))
            .map(|p| p.pid)
            .collect()
    }

    /// The app a session runs in: the nearest ancestor that is a known terminal or
    /// editor ("Windows Terminal", "VS Code"), else the shell it was started from.
    pub fn host_of(&self, pid: u32) -> Option<String> {
        let mut shell = None;
        for a in self.ancestors(pid) {
            let Some(p) = self.get(a) else { break };
            if let Some(name) = p
                .bundle
                .as_deref()
                .and_then(host_of_bundle)
                .or_else(|| host_of_name(&p.name))
            {
                return Some(name.to_owned());
            }
            if shell.is_none() {
                shell = shell_name(&p.name);
            }
            if STOP_AT.contains(&p.name.as_str()) {
                break;
            }
        }
        shell.map(str::to_owned)
    }
}

/// Session managers above which no host is looked for.
const STOP_AT: &[&str] = &["explorer", "launchd", "systemd", "init", "services", "wininit"];

/// Terminals and editors, by normalized executable name.
fn host_of_name(name: &str) -> Option<&'static str> {
    Some(match name {
        "windowsterminal" | "wt" | "openconsole" => "Windows Terminal",
        "code" | "code - insiders" | "code-insiders" | "codium" => "VS Code",
        "cursor" => "Cursor",
        "windsurf" => "Windsurf",
        "kiro" => "Kiro",
        "antigravity" => "Antigravity",
        "zed" => "Zed",
        "idea" | "idea64" => "IntelliJ IDEA",
        "pycharm" | "pycharm64" => "PyCharm",
        "webstorm" | "webstorm64" => "WebStorm",
        "goland" | "goland64" => "GoLand",
        "rider" | "rider64" => "Rider",
        "clion" | "clion64" => "CLion",
        "phpstorm" | "phpstorm64" => "PhpStorm",
        "rustrover" | "rustrover64" => "RustRover",
        "studio" | "studio64" => "Android Studio",
        "iterm2" => "iTerm",
        "terminal" => "Terminal",
        "warp" => "Warp",
        "ghostty" => "Ghostty",
        "wezterm-gui" | "wezterm" => "WezTerm",
        "alacritty" => "Alacritty",
        "kitty" => "kitty",
        "hyper" => "Hyper",
        "tabby" => "Tabby",
        "conemu64" | "conemu" => "ConEmu",
        "mintty" => "Git Bash",
        "tmux" | "tmux: server" => "tmux",
        _ => return None,
    })
}

/// macOS apps, by bundle name (helpers run inside their app's bundle).
fn host_of_bundle(bundle: &str) -> Option<&'static str> {
    Some(match bundle {
        "visual studio code.app" | "visual studio code - insiders.app" | "vscodium.app" => "VS Code",
        "terminal.app" => "Terminal",
        "iterm.app" => "iTerm",
        "warp.app" => "Warp",
        "ghostty.app" => "Ghostty",
        "wezterm.app" => "WezTerm",
        "alacritty.app" => "Alacritty",
        "kitty.app" => "kitty",
        "hyper.app" => "Hyper",
        "tabby.app" => "Tabby",
        "cursor.app" => "Cursor",
        "windsurf.app" => "Windsurf",
        "kiro.app" => "Kiro",
        "antigravity.app" => "Antigravity",
        "zed.app" => "Zed",
        "intellij idea.app" | "intellij idea ce.app" => "IntelliJ IDEA",
        "pycharm.app" | "pycharm ce.app" => "PyCharm",
        "webstorm.app" => "WebStorm",
        "goland.app" => "GoLand",
        "android studio.app" => "Android Studio",
        _ => return None,
    })
}

fn shell_name(name: &str) -> Option<&'static str> {
    Some(match name {
        "powershell" | "pwsh" => "PowerShell",
        "cmd" => "Command Prompt",
        "bash" => "bash",
        "zsh" => "zsh",
        "fish" => "fish",
        "nu" => "Nushell",
        _ => return None,
    })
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
            p(100, 1, "tg-monitor"),
            p(101, 100, "kiro-cli"),
            p(102, 101, "kiro-cli-chat"),
            p(200, 1, "kiro-cli"),
        ]);
        let is_kiro = |p: &ProcessInfo| p.name.starts_with("kiro-cli");
        assert_eq!(table.count_sessions(is_kiro, Some(100)), 1);
        assert_eq!(table.count_sessions(is_kiro, None), 2);
    }

    #[test]
    fn session_roots_and_descendants() {
        let table = ProcessTable::new(vec![
            p(1, 0, "wt"),
            p(10, 1, "claude"),
            p(11, 10, "claude"),
            p(12, 11, "rg"),
            p(20, 1, "claude"),
        ]);
        assert_eq!(table.session_roots(|p| RULES.matches(p, &[]), None), vec![10, 20]);
        let mut d = table.descendants(10);
        d.sort_unstable();
        assert_eq!(d, vec![11, 12]);
        assert!(table.descendants(20).is_empty());
    }

    #[test]
    fn host_is_the_nearest_terminal_or_editor() {
        let mac_code = ProcessInfo {
            bundle: Some("visual studio code.app".into()),
            ..p(3, 1, "Code Helper (Plugin)")
        };
        let table = ProcessTable::new(vec![
            p(1, 0, "explorer"),
            p(2, 1, "WindowsTerminal.exe"),
            p(5, 2, "pwsh.exe"),
            p(10, 5, "claude.exe"),
            p(20, 1, "powershell.exe"),
            p(21, 20, "claude.exe"),
            mac_code,
            p(30, 3, "zsh"),
            p(31, 30, "claude"),
            p(40, 99, "claude"),
        ]);
        assert_eq!(table.host_of(10).as_deref(), Some("Windows Terminal"));
        // A console window started from Explorer: only the shell is known.
        assert_eq!(table.host_of(21).as_deref(), Some("PowerShell"));
        assert_eq!(table.host_of(31).as_deref(), Some("VS Code"));
        assert_eq!(table.host_of(40), None);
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
