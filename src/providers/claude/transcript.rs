//! What a Claude Code session is doing right now, from the tail of its transcript
//! (`~/.claude/projects/<folder>/<session id>.jsonl`, which Claude Code appends to
//! as it works).
//!
//! Cheap by design: a transcript is read once from its last [`FIRST_READ`] bytes,
//! then only the bytes added since the previous scan, and not at all while its
//! size is unchanged. Nothing read here is stored: the step's label lives in
//! memory for the widget and is dropped with the session. No tokens are used.

use std::collections::HashMap;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, UNIX_EPOCH};

use serde::Deserialize;
use serde_json::Value;

use crate::core::state::{SessionActivity, SessionStep};

/// Read from the end of a transcript the first time it is seen. Large enough to
/// hold whole lines: request records can reach about 1 MB.
const FIRST_READ: u64 = 1024 * 1024;
/// More than this added between two scans: start over from the tail instead.
const MAX_STEP: u64 = 8 * 1024 * 1024;
/// How long a transcript that was not found is not searched for again.
const RETRY_MISSING: Duration = Duration::from_secs(30);
/// Longest label shown.
const MAX_LABEL: usize = 60;

/// `$CLAUDE_CONFIG_DIR/projects`, else `~/.claude/projects`.
fn projects_dir() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("CLAUDE_CONFIG_DIR").filter(|v| !v.is_empty()) {
        return Some(PathBuf::from(dir).join("projects"));
    }
    crate::platform::home_dir().map(|h| h.join(".claude").join("projects"))
}

/// The folder name Claude Code gives a working directory: every character other
/// than an ASCII letter or digit becomes `-` (`/Users/me/app` → `-Users-me-app`).
pub fn project_folder(cwd: &Path) -> String {
    cwd.to_string_lossy()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect()
}

/// Tails of the transcripts of running sessions, kept between scans.
#[derive(Default)]
pub struct Transcripts {
    root: Option<PathBuf>,
    tails: HashMap<PathBuf, Tail>,
    /// Session ID → its transcript, or when it was last looked for in vain.
    found: HashMap<String, Result<PathBuf, Instant>>,
    /// Paths read during the current scan; the others are dropped by [`Transcripts::finish_scan`].
    seen: Vec<PathBuf>,
}

impl Transcripts {
    pub fn new() -> Transcripts {
        Transcripts {
            root: projects_dir(),
            ..Default::default()
        }
    }

    #[cfg(test)]
    fn with_root(root: PathBuf) -> Transcripts {
        Transcripts {
            root: Some(root),
            ..Default::default()
        }
    }

    /// The activity of one session. `session_id` comes from its status line
    /// record. Without one, the newest transcript of `cwd` that was written after
    /// the session started is used (also when the ID's transcript is not found),
    /// when the caller knows no other Claude session works in that folder.
    pub fn activity(
        &mut self,
        session_id: Option<&str>,
        cwd: Option<&Path>,
        start_time: u64,
        now: Instant,
    ) -> Option<SessionActivity> {
        let by_id = session_id.and_then(|id| self.by_id(id, now));
        let path = match by_id {
            Some(p) => p,
            None => self.newest_in(cwd?, start_time)?,
        };
        let tail = self.tails.entry(path.clone()).or_default();
        if let Err(e) = tail.poll(&path) {
            tracing::debug!("transcript {}: {e}", path.display());
        }
        let out = tail.parser.state.clone();
        self.seen.push(path);
        out
    }

    /// Forgets transcripts no running session used in this scan.
    pub fn finish_scan(&mut self) {
        let seen = std::mem::take(&mut self.seen);
        self.tails.retain(|p, _| seen.contains(p));
    }

    fn by_id(&mut self, id: &str, now: Instant) -> Option<PathBuf> {
        if id.is_empty() || !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
            return None;
        }
        match self.found.get(id) {
            Some(Ok(p)) if p.is_file() => return Some(p.clone()),
            Some(Err(at)) if now.duration_since(*at) < RETRY_MISSING => return None,
            _ => {}
        }
        let file = format!("{id}.jsonl");
        let hit = std::fs::read_dir(self.root.as_ref()?)
            .ok()?
            .flatten()
            .map(|e| e.path().join(&file))
            .find(|p| p.is_file());
        self.found.insert(id.to_owned(), hit.clone().ok_or(now));
        hit
    }

    fn newest_in(&self, cwd: &Path, start_time: u64) -> Option<PathBuf> {
        let dir = self.root.as_ref()?.join(project_folder(cwd));
        let since = UNIX_EPOCH + Duration::from_secs(start_time.saturating_sub(5));
        std::fs::read_dir(dir)
            .ok()?
            .flatten()
            .filter(|e| e.path().extension().is_some_and(|x| x == "jsonl"))
            .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
            .filter(|(m, _)| *m >= since)
            .max_by_key(|(m, _)| *m)
            .map(|(_, p)| p)
    }
}

/// Where reading of one transcript stopped, and what it showed so far.
#[derive(Default)]
struct Tail {
    /// Byte after the last whole line read.
    offset: u64,
    parser: Parser,
}

impl Tail {
    fn poll(&mut self, path: &Path) -> std::io::Result<()> {
        let len = std::fs::metadata(path)?.len();
        if len < self.offset {
            // Rewritten: read it again from its tail.
            *self = Tail::default();
        }
        if len == self.offset {
            return Ok(());
        }
        let fresh = self.offset == 0 || len - self.offset > MAX_STEP;
        let mut start = self.offset;
        if fresh {
            start = len.saturating_sub(FIRST_READ);
            self.parser = Parser::default();
        }
        let mut f = File::open(path)?;
        f.seek(SeekFrom::Start(start))?;
        let mut buf = Vec::with_capacity((len - start) as usize);
        f.take(len - start).read_to_end(&mut buf)?;
        let mut body: &[u8] = &buf;
        if fresh && start > 0 {
            // Started inside a line: skip to the next one.
            let Some(nl) = body.iter().position(|b| *b == b'\n') else {
                return Ok(());
            };
            body = &body[nl + 1..];
            start += nl as u64 + 1;
        }
        // Only whole lines: the last one may still be being written.
        let Some(end) = body.iter().rposition(|b| *b == b'\n') else {
            self.offset = start;
            return Ok(());
        };
        for line in body[..end].split(|b| *b == b'\n') {
            self.parser.line(line);
        }
        self.offset = start + end as u64 + 1;
        Ok(())
    }
}

#[derive(Deserialize)]
struct Entry {
    #[serde(rename = "type")]
    kind: String,
    timestamp: Option<String>,
    #[serde(default, rename = "isMeta")]
    is_meta: bool,
    #[serde(default, rename = "isSidechain")]
    sidechain: bool,
    message: Option<Message>,
}

#[derive(Deserialize)]
struct Message {
    content: Option<Value>,
    stop_reason: Option<String>,
}

/// Follows a transcript line by line.
#[derive(Default)]
struct Parser {
    /// Tools asked for and not answered yet: (tool_use id, step).
    pending: Vec<(String, SessionStep)>,
    state: Option<SessionActivity>,
}

impl Parser {
    fn line(&mut self, raw: &[u8]) {
        // Most lines are request records and file snapshots: skip them unparsed.
        if !contains(raw, b"\"assistant\"") && !contains(raw, b"\"user\"") {
            return;
        }
        let Ok(e) = serde_json::from_slice::<Entry>(raw) else {
            return;
        };
        if e.sidechain || e.is_meta || !matches!(e.kind.as_str(), "assistant" | "user") {
            return;
        }
        let Some(at) = e
            .timestamp
            .as_deref()
            .and_then(crate::providers::http::parse_rfc3339)
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_secs() as i64)
        else {
            return;
        };
        let Some(msg) = e.message else { return };
        let blocks: &[Value] = match &msg.content {
            Some(Value::Array(b)) => b,
            _ => &[],
        };
        if e.kind == "assistant" {
            let uses: Vec<_> = blocks
                .iter()
                .filter(|b| b["type"] == "tool_use")
                .filter_map(|b| Some((b["id"].as_str()?.to_owned(), step_of(b["name"].as_str()?, &b["input"]))))
                .collect();
            if let Some((_, step)) = uses.last() {
                self.set(step.clone(), at);
                self.pending.extend(uses);
            } else if msg.stop_reason.as_deref() == Some("end_turn") {
                self.pending.clear();
                self.set(SessionStep::Waiting(None), at);
            } else if self.pending.is_empty() {
                self.set(SessionStep::Thinking, at);
            }
            return;
        }
        // A user line: a prompt, tool results, or an interruption.
        let text = match &msg.content {
            Some(Value::String(s)) => Some(s.as_str()),
            _ => blocks
                .iter()
                .find(|b| b["type"] == "text")
                .and_then(|b| b["text"].as_str()),
        };
        if text.is_some_and(|t| t.starts_with("[Request interrupted")) {
            self.pending.clear();
            self.set(SessionStep::Waiting(None), at);
            return;
        }
        let answered: Vec<&str> = blocks
            .iter()
            .filter(|b| b["type"] == "tool_result")
            .filter_map(|b| b["tool_use_id"].as_str())
            .collect();
        if answered.is_empty() {
            if text.is_some() {
                // A new prompt.
                self.pending.clear();
                self.set(SessionStep::Thinking, at);
            }
            return;
        }
        self.pending.retain(|(id, _)| !answered.contains(&id.as_str()));
        match self.pending.last() {
            Some((_, step)) => {
                let step = step.clone();
                self.set(step, at);
            }
            None => self.set(SessionStep::Thinking, at),
        }
    }

    /// Moves to `step`, keeping the start of a step that did not change.
    fn set(&mut self, step: SessionStep, at: i64) {
        if self.state.as_ref().is_some_and(|s| s.step == step) {
            return;
        }
        self.state = Some(SessionActivity { step, since: at });
    }
}

fn contains(hay: &[u8], needle: &[u8]) -> bool {
    hay.windows(needle.len()).any(|w| w == needle)
}

/// What a tool call is doing, in a few words.
fn step_of(name: &str, input: &Value) -> SessionStep {
    let file = |key: &str| {
        input[key]
            .as_str()
            .map(|p| p.rsplit(['/', '\\']).next().unwrap_or(p).to_owned())
            .filter(|f| !f.is_empty())
    };
    let described = || {
        input["description"]
            .as_str()
            .map(str::to_owned)
            .filter(|d| !d.trim().is_empty())
    };
    let label = match name {
        "AskUserQuestion" => return SessionStep::Waiting(Some("Asked you a question".into())),
        "ExitPlanMode" => return SessionStep::Waiting(Some("Plan ready for review".into())),
        "Bash" | "PowerShell" => described().unwrap_or_else(|| match input["command"].as_str() {
            Some(c) => format!("Running {c}"),
            None => "Running a command".into(),
        }),
        "Read" => file("file_path").map_or("Reading a file".into(), |f| format!("Reading {f}")),
        "Edit" | "MultiEdit" | "Write" => file("file_path").map_or("Editing a file".into(), |f| format!("Editing {f}")),
        "NotebookEdit" => file("notebook_path").map_or("Editing a notebook".into(), |f| format!("Editing {f}")),
        "Grep" | "Glob" | "LSP" => "Searching the code".into(),
        "WebSearch" => "Searching the web".into(),
        "WebFetch" => match input["url"].as_str().and_then(host_of) {
            Some(h) => format!("Reading {h}"),
            None => "Reading a web page".into(),
        },
        "Agent" | "Task" => described().unwrap_or_else(|| "Running a subagent".into()),
        "TodoWrite" => "Updating the plan".into(),
        n if n.starts_with("mcp__") => format!("Using {}", n.rsplit("__").next().unwrap_or(n).replace('_', " ")),
        n => n.to_owned(),
    };
    SessionStep::Tool(clean(&label))
}

fn host_of(url: &str) -> Option<String> {
    let rest = url.split_once("://")?.1;
    let host = rest.split(['/', '?', '#']).next()?;
    (!host.is_empty()).then(|| host.trim_start_matches("www.").to_owned())
}

/// One line, at most [`MAX_LABEL`] characters.
fn clean(s: &str) -> String {
    let one: String = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if one.chars().count() <= MAX_LABEL {
        return one;
    }
    let mut out: String = one.chars().take(MAX_LABEL - 1).collect();
    out.push('…');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(lines: &[&str]) -> Option<SessionActivity> {
        let mut p = Parser::default();
        for l in lines {
            p.line(l.as_bytes());
        }
        p.state
    }

    const T0: &str = "2026-12-18T17:06:17.000Z";
    const T0S: i64 = 1_797_613_577;

    fn bash(id: &str, desc: &str, t: &str) -> String {
        format!(
            r#"{{"type":"assistant","timestamp":"{t}","message":{{"stop_reason":"tool_use","content":[{{"type":"tool_use","id":"{id}","name":"Bash","input":{{"command":"git clone x","description":"{desc}"}}}}]}}}}"#
        )
    }
    fn result(id: &str, t: &str) -> String {
        format!(
            r#"{{"type":"user","timestamp":"{t}","message":{{"content":[{{"type":"tool_result","tool_use_id":"{id}","content":"ok"}}]}}}}"#
        )
    }

    #[test]
    fn a_running_tool_then_thinking_then_waiting() {
        let use1 = bash("a", "Cloning repo, list files", T0);
        let s = run(&[&use1]).unwrap();
        assert_eq!(s.step, SessionStep::Tool("Cloning repo, list files".into()));
        assert_eq!(s.since, T0S);

        let res = result("a", "2026-12-18T17:06:20.000Z");
        let think = r#"{"type":"assistant","timestamp":"2026-12-18T17:06:25.000Z","message":{"stop_reason":"tool_use","content":[{"type":"thinking","thinking":"…"}]}}"#;
        let s = run(&[&use1, &res, think]).unwrap();
        assert_eq!(s.step, SessionStep::Thinking);
        assert_eq!(s.since, T0S + 3, "thinking since the result, not the later chunk");

        let end = r#"{"type":"assistant","timestamp":"2026-12-18T17:06:40.000Z","message":{"stop_reason":"end_turn","content":[{"type":"text","text":"Done"}]}}"#;
        let s = run(&[&use1, &res, think, end]).unwrap();
        assert_eq!((s.step, s.since), (SessionStep::Waiting(None), T0S + 23));
    }

    #[test]
    fn prompts_interruptions_and_questions() {
        let prompt = format!(r#"{{"type":"user","timestamp":"{T0}","message":{{"content":"fix the bug"}}}}"#);
        assert_eq!(run(&[&prompt]).unwrap().step, SessionStep::Thinking);
        let stop = format!(
            r#"{{"type":"user","timestamp":"{T0}","message":{{"content":[{{"type":"text","text":"[Request interrupted by user]"}}]}}}}"#
        );
        let use1 = bash("a", "Run tests", T0);
        assert_eq!(run(&[&use1, &stop]).unwrap().step, SessionStep::Waiting(None));
        let ask = format!(
            r#"{{"type":"assistant","timestamp":"{T0}","message":{{"content":[{{"type":"tool_use","id":"q","name":"AskUserQuestion","input":{{}}}}]}}}}"#
        );
        assert_eq!(
            run(&[&ask]).unwrap().step,
            SessionStep::Waiting(Some("Asked you a question".into()))
        );
        // Meta lines, subagent lines and other records change nothing.
        let meta = format!(r#"{{"type":"user","isMeta":true,"timestamp":"{T0}","message":{{"content":"x"}}}}"#);
        let side = bash("s", "Subagent work", T0)
            .replace(r#""type":"assistant","#, r#""type":"assistant","isSidechain":true,"#);
        let s = run(&[
            &use1,
            &meta,
            &side,
            r#"{"type":"api-request-blob","data":"user"}"#,
            "not json",
        ])
        .unwrap();
        assert_eq!(s.step, SessionStep::Tool("Run tests".into()));
    }

    #[test]
    fn parallel_tools_wait_for_every_result() {
        let both = format!(
            r#"{{"type":"assistant","timestamp":"{T0}","message":{{"content":[{{"type":"tool_use","id":"r","name":"Read","input":{{"file_path":"/a/src/main.rs"}}}},{{"type":"tool_use","id":"g","name":"Grep","input":{{}}}}]}}}}"#
        );
        assert_eq!(
            run(&[&both]).unwrap().step,
            SessionStep::Tool("Searching the code".into())
        );
        let first = result("g", "2026-12-18T17:06:18.000Z");
        assert_eq!(
            run(&[&both, &first]).unwrap().step,
            SessionStep::Tool("Reading main.rs".into())
        );
    }

    #[test]
    fn labels() {
        let v = |s: &str| serde_json::from_str::<Value>(s).unwrap();
        assert_eq!(
            step_of("Bash", &v(r#"{"command":"cargo   test\n--all"}"#)),
            SessionStep::Tool("Running cargo test --all".into())
        );
        assert_eq!(
            step_of("WebFetch", &v(r#"{"url":"https://www.example.com/a?b"}"#)),
            SessionStep::Tool("Reading example.com".into())
        );
        assert_eq!(
            step_of("mcp__github__create_pull_request", &v("{}")),
            SessionStep::Tool("Using create pull request".into())
        );
        let long = step_of("Agent", &v(&format!(r#"{{"description":"{}"}}"#, "x".repeat(90))));
        assert!(matches!(long, SessionStep::Tool(l) if l.chars().count() == MAX_LABEL && l.ends_with('…')));
    }

    #[test]
    fn folder_names() {
        assert_eq!(
            project_folder(Path::new("/Users/me/vibe-code/tg_monitor.app")),
            "-Users-me-vibe-code-tg-monitor-app"
        );
    }

    #[test]
    fn reads_only_whole_new_lines() {
        let dir = std::env::temp_dir().join(format!("tgm-transcript-{}", std::process::id()));
        let proj = dir.join("-x");
        std::fs::create_dir_all(&proj).unwrap();
        let path = proj.join("abc.jsonl");
        // A big unrelated record first, so the first read starts inside it.
        let filler = format!(
            "{{\"type\":\"api-request-blob\",\"data\":\"{}\"}}\n",
            "z".repeat(FIRST_READ as usize)
        );
        std::fs::write(&path, format!("{filler}{}\n", bash("a", "Build", T0))).unwrap();
        let mut t = Transcripts::with_root(dir.clone());
        let now = Instant::now();
        let s = t.activity(Some("abc"), None, 0, now).unwrap();
        assert_eq!(s.step, SessionStep::Tool("Build".into()));

        // Half a line: not read yet.
        let res = result("a", "2026-12-18T17:06:20.000Z");
        let (head, rest) = res.split_at(20);
        let mut f = std::fs::OpenOptions::new().append(true).open(&path).unwrap();
        std::io::Write::write_all(&mut f, head.as_bytes()).unwrap();
        assert_eq!(
            t.activity(Some("abc"), None, 0, now).unwrap().step,
            SessionStep::Tool("Build".into())
        );
        std::io::Write::write_all(&mut f, format!("{rest}\n").as_bytes()).unwrap();
        assert_eq!(
            t.activity(Some("abc"), None, 0, now).unwrap().step,
            SessionStep::Thinking
        );

        // Found by folder when there is no session ID.
        assert!(t.activity(None, Some(Path::new("/x")), 0, now).is_some());
        // Unused tails are dropped; unknown or unsafe IDs are not looked for.
        t.finish_scan();
        t.finish_scan();
        assert!(t.tails.is_empty());
        assert!(t.activity(Some("../etc"), None, 0, now).is_none());
        std::fs::remove_dir_all(dir).ok();
    }
}
