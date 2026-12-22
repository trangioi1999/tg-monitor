//! How full each Kiro CLI session's context is, from the session files Kiro CLI
//! keeps on this machine. Kiro CLI has no status line command like Claude Code's
//! (kirodotdev/Kiro#9383), but it saves the percentage its own prompt line shows.
//!
//! Two layouts, both under `$KIRO_HOME/sessions` (else `~/.kiro/sessions`):
//! - `cli/<id>.json`: `cwd`, and one `user_turn_metadatas` entry per turn with
//!   `context_usage_percentage`; the window's size is in `rts_model_state`;
//! - `<workspace>/sess_<id>/`: `session.json` (`workspacePaths`, `modelId`) and
//!   `messages.jsonl`, where `contextUsage` lines carry `usagePercentage`.
//!
//! Neither is documented by Kiro. A file that does not have these fields gives no
//! context, never a guess. A file is read only when it changed, only the fields
//! above are kept, in memory, and nothing is written. No tokens are used.

use std::collections::HashMap;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::Value;

use crate::core::state::ContextUsage;
use crate::providers::http::parse_time;

/// Read at most this much from the end of a `messages.jsonl`.
const TAIL: u64 = 1024 * 1024;
/// A session's JSON file larger than this is not read.
const MAX_JSON: u64 = 32 * 1024 * 1024;

/// What the widget shows of one Kiro session.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Record {
    pub name: Option<String>,
    pub context: Option<ContextUsage>,
}

#[derive(Default)]
struct Entry {
    /// Size and modification time of the file when it was last read.
    stamp: Option<(u64, SystemTime)>,
    folders: Vec<PathBuf>,
    record: Record,
}

/// A session's files, found in one of the two layouts.
struct Found {
    /// The file that changes with every reply.
    file: PathBuf,
    /// `session.json`, in the `sess_<id>` layout.
    meta: Option<PathBuf>,
    len: u64,
    modified: SystemTime,
}

/// The session files of running Kiro CLI sessions, kept between scans.
pub struct Sessions {
    root: Option<PathBuf>,
    entries: HashMap<PathBuf, Entry>,
}

impl Default for Sessions {
    fn default() -> Self {
        let home = std::env::var_os("KIRO_HOME")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .or_else(|| crate::platform::home_dir().map(|h| h.join(".kiro")));
        Sessions {
            root: home.map(|h| h.join("sessions")),
            entries: HashMap::new(),
        }
    }
}

impl Sessions {
    /// The records of the given sessions (working folder, start time in Unix
    /// seconds), in the same order. The files do not name their process, so a
    /// session is the newest file of its folder written since it started, and two
    /// sessions in one folder, which cannot be told apart, get none.
    pub fn records(&mut self, sessions: &[(Option<PathBuf>, u64)]) -> Vec<Option<Record>> {
        let Some(oldest) = sessions.iter().filter(|(c, _)| c.is_some()).map(|(_, s)| *s).min() else {
            self.entries.clear();
            return vec![None; sessions.len()];
        };
        let mut found = self.find(since(oldest));
        found.sort_by_key(|f| std::cmp::Reverse(f.modified));
        self.entries.retain(|p, _| found.iter().any(|f| f.file == *p));
        for f in &found {
            let entry = self.entries.entry(f.file.clone()).or_default();
            if entry.stamp != Some((f.len, f.modified)) {
                entry.read(f);
            }
        }
        sessions
            .iter()
            .map(|(cwd, start)| {
                let cwd = cwd.as_deref()?;
                let here = |c: &&(Option<PathBuf>, u64)| c.0.as_deref().is_some_and(|c| same_folder(c, cwd));
                if sessions.iter().filter(here).count() > 1 {
                    return None;
                }
                found
                    .iter()
                    .filter(|f| f.modified >= since(*start))
                    .filter_map(|f| self.entries.get(&f.file))
                    .find(|e| e.folders.iter().any(|w| same_folder(w, cwd)))
                    .map(|e| e.record.clone())
            })
            .collect()
    }

    /// Session files written since `since`.
    fn find(&self, since: SystemTime) -> Vec<Found> {
        let mut out = Vec::new();
        let mut add = |file: PathBuf, meta: Option<PathBuf>| {
            if let Ok(m) = std::fs::metadata(&file)
                && let Ok(modified) = m.modified()
                && modified >= since
            {
                out.push(Found {
                    file,
                    meta,
                    len: m.len(),
                    modified,
                });
            }
        };
        let list = |dir: &Path| std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path());
        let Some(root) = &self.root else { return out };
        for dir in list(root) {
            if dir.file_name().is_some_and(|n| n == "cli") {
                list(&dir)
                    .filter(|p| p.extension().is_some_and(|x| x == "json"))
                    .for_each(|p| add(p, None));
                continue;
            }
            for session in list(&dir) {
                if session
                    .file_name()
                    .is_some_and(|n| n.to_string_lossy().starts_with("sess_"))
                {
                    add(session.join("messages.jsonl"), Some(session.join("session.json")));
                }
            }
        }
        out
    }
}

/// File times can be a little coarser than process start times.
fn since(start_time: u64) -> SystemTime {
    UNIX_EPOCH + Duration::from_secs(start_time.saturating_sub(5))
}

impl Entry {
    fn read(&mut self, f: &Found) {
        let result = match &f.meta {
            None => self.read_cli(f),
            Some(meta) => self.read_messages(f, meta),
        };
        match result {
            Ok(()) => self.stamp = Some((f.len, f.modified)),
            // Perhaps caught while Kiro was writing it: keep what is known, try again.
            Err(e) => tracing::debug!("kiro session {}: {e}", f.file.display()),
        }
    }

    fn read_cli(&mut self, f: &Found) -> std::io::Result<()> {
        let v = read_json(&f.file)?;
        if v["session_created_reason"] == "subagent" {
            *self = Entry::default();
            return Ok(());
        }
        self.folders = folders([&v["cwd"]]);
        self.record = Record {
            name: name_of(&v),
            context: cli_context(&v, f.modified),
        };
        Ok(())
    }

    fn read_messages(&mut self, f: &Found, meta: &Path) -> std::io::Result<()> {
        let v = read_json(meta)?;
        self.folders = folders(v["workspacePaths"].as_array().into_iter().flatten());
        self.record.name = name_of(&v);
        let mut file = File::open(&f.file)?;
        file.seek(SeekFrom::Start(f.len.saturating_sub(TAIL)))?;
        let mut buf = Vec::new();
        file.take(TAIL).read_to_end(&mut buf)?;
        // None in the tail (one very long step): the last known value still holds.
        if let Some((pct, at)) = last_context(&buf) {
            self.record.context = Some(ContextUsage {
                model: None,
                used_percentage: pct,
                used_tokens: 0,
                window_tokens: 0,
                updated_at: at.unwrap_or_else(|| unix(f.modified)),
            });
        }
        if let Some(c) = &mut self.record.context {
            c.model = text(&v["modelId"]);
        }
        Ok(())
    }
}

fn read_json(path: &Path) -> std::io::Result<Value> {
    let mut buf = Vec::new();
    File::open(path)?.take(MAX_JSON).read_to_end(&mut buf)?;
    Ok(serde_json::from_slice(&buf)?)
}

fn unix(t: SystemTime) -> i64 {
    t.duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

fn text(v: &Value) -> Option<String> {
    v.as_str().filter(|s| !s.trim().is_empty()).map(str::to_owned)
}

fn percentage(v: &Value) -> Option<f64> {
    v.as_f64().filter(|p| p.is_finite() && *p >= 0.0).map(|p| p.min(100.0))
}

fn name_of(v: &Value) -> Option<String> {
    let name = v["title"].as_str()?.split_whitespace().collect::<Vec<_>>().join(" ");
    (!name.is_empty()).then(|| name.chars().take(80).collect())
}

fn folders<'a>(values: impl IntoIterator<Item = &'a Value>) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for path in values.into_iter().filter_map(Value::as_str).filter(|s| !s.is_empty()) {
        let path = PathBuf::from(path);
        // A process reports its folder with links resolved (macOS: /tmp is /private/tmp).
        out.extend(std::fs::canonicalize(&path).ok().filter(|c| *c != path));
        out.push(path);
    }
    out
}

/// `cli/<id>.json`: the last turn that has a percentage.
fn cli_context(v: &Value, modified: SystemTime) -> Option<ContextUsage> {
    let state = &v["session_state"];
    let (turn, pct) = state["conversation_metadata"]["user_turn_metadatas"]
        .as_array()?
        .iter()
        .rev()
        .find_map(|t| Some((t, percentage(&t["context_usage_percentage"])?)))?;
    let model = &state["rts_model_state"]["model_info"];
    Some(ContextUsage {
        model: text(&model["model_id"]),
        used_percentage: pct,
        used_tokens: 0,
        window_tokens: model["context_window_tokens"].as_u64().unwrap_or(0),
        updated_at: parse_time(&turn["end_timestamp"]).map_or_else(|| unix(modified), unix),
    })
}

/// The last `contextUsage` line of `messages.jsonl`: percentage and Unix time.
fn last_context(buf: &[u8]) -> Option<(f64, Option<i64>)> {
    const KEY: &[u8] = b"\"contextUsage\"";
    buf.split(|b| *b == b'\n')
        .rev()
        .filter(|l| l.windows(KEY.len()).any(|w| w == KEY))
        .find_map(|l| {
            let v: Value = serde_json::from_slice(l).ok()?;
            let p = &v["payload"];
            if p["type"] != "session_metadata" || p["key"] != "contextUsage" {
                return None;
            }
            let pct = percentage(&p["value"]["usagePercentage"])?;
            Some((pct, parse_time(&v["timestamp"]).map(unix)))
        })
}

/// Whether two paths name the same folder. Windows paths differ in case,
/// separators and the `\\?\` prefix depending on who wrote them.
fn same_folder(a: &Path, b: &Path) -> bool {
    if !cfg!(windows) {
        return a == b;
    }
    windows_key(&a.to_string_lossy()) == windows_key(&b.to_string_lossy())
}

fn windows_key(path: &str) -> String {
    let p = path.replace('/', "\\").to_lowercase();
    p.strip_prefix(r"\\?\").unwrap_or(&p).trim_end_matches('\\').to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Home(PathBuf);
    impl Home {
        fn new(name: &str) -> Home {
            let dir = std::env::temp_dir().join(format!("tgm-kiro-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(dir.join("cli")).unwrap();
            Home(dir)
        }
        fn sessions(&self) -> Sessions {
            Sessions {
                root: Some(self.0.clone()),
                entries: HashMap::new(),
            }
        }
        fn write(&self, file: &str, text: &str) {
            let p = self.0.join(file);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, text).unwrap();
        }
    }
    impl Drop for Home {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn at(cwd: &str, start: u64) -> (Option<PathBuf>, u64) {
        (Some(cwd.into()), start)
    }

    fn cli_file(cwd: &str, pct: f64) -> String {
        serde_json::json!({
            "session_id": "a", "cwd": cwd,
            "session_state": {
                "rts_model_state": { "model_info": { "model_id": "auto", "context_window_tokens": 200000 } },
                "conversation_metadata": { "user_turn_metadatas": [
                    { "context_usage_percentage": 50.0, "end_timestamp": "2026-09-12T08:00:00Z" },
                    { "context_usage_percentage": pct, "end_timestamp": "2026-09-12T08:27:42.225Z" },
                    { "context_usage_percentage": null }
                ] }
            }
        })
        .to_string()
    }

    // The line Kiro writes, as posted in xiufengsun/TokenTracker#698.
    fn line(pct: f64) -> String {
        format!(
            r#"{{"id":"e","timestamp":"2026-09-12T08:27:42.225Z","payload":{{"type":"session_metadata","key":"contextUsage","value":{{"usagePercentage":{pct}}},"executionId":"x"}}}}"#
        )
    }

    #[test]
    fn reads_the_cli_layout() {
        let h = Home::new("cli");
        h.write("cli/a.json", &cli_file("/w/app", 9.4));
        let got = h.sessions().records(&[at("/w/app", 0), at("/w/other", 0)]);
        let c = got[0].clone().unwrap().context.unwrap();
        // The last turn, not the highest: the figure drops after /compact.
        assert_eq!((c.used_percentage, c.window_tokens), (9.4, 200_000));
        assert_eq!(c.model.as_deref(), Some("auto"));
        assert_eq!(c.updated_at, 1_789_201_662);
        assert_eq!(got[1], None);
    }

    #[test]
    fn follows_the_messages_layout() {
        let h = Home::new("v3");
        h.write(
            "0123456789abcdef/sess_1/session.json",
            r#"{"id":"1","title":" Fix  login ","modelId":"claude-opus-5.5","workspacePaths":["/w/app"]}"#,
        );
        let msgs = "0123456789abcdef/sess_1/messages.jsonl";
        // A message that only mentions the key is not a reading.
        let chat = r#"{"payload":{"type":"user","content":"what is \"contextUsage\"?","key":"contextUsage"}}"#;
        h.write(msgs, &format!("{}\n{chat}\n", line(3.914299964904785)));
        let mut s = h.sessions();
        let r = s.records(&[at("/w/app", 0)])[0].clone().unwrap();
        assert_eq!(r.name.as_deref(), Some("Fix login"));
        let c = r.context.unwrap();
        assert_eq!((c.used_percentage, c.window_tokens), (3.914299964904785, 0));
        assert_eq!(c.model.as_deref(), Some("claude-opus-5.5"));
        assert_eq!(c.updated_at, 1_789_201_662);

        // It grew; the last line is still being written.
        h.write(msgs, &format!("{}\n{}\n{{\"payl", line(3.9), line(9.0)));
        let r = s.records(&[at("/w/app", 0)])[0].clone().unwrap();
        assert_eq!(r.context.unwrap().used_percentage, 9.0);
    }

    #[test]
    fn never_shows_another_sessions_context() {
        let h = Home::new("match");
        h.write("cli/a.json", &cli_file("/w/app", 9.0));
        let mut s = h.sessions();
        // Written before this session started: an earlier session's file.
        let later = crate::providers::claude::statusline::now_secs() as u64 + 1000;
        assert_eq!(s.records(&[at("/w/app", later)]), [None]);
        // Two sessions in one folder cannot be told apart.
        assert_eq!(s.records(&[at("/w/app", 0), at("/w/app", 0)]), [None, None]);
        assert_eq!(s.records(&[(None, 0)]), [None]);
    }

    #[test]
    fn unknown_contents_give_no_context() {
        let h = Home::new("bad");
        h.write("cli/a.json", r#"{"cwd":"/w/app","something":1}"#);
        h.write("cli/b.json", "{");
        let got = h.sessions().records(&[at("/w/app", 0)]);
        assert!(got[0].as_ref().is_none_or(|r| r.context.is_none()));
    }

    #[test]
    fn windows_paths_compare_loosely() {
        assert_eq!(windows_key(r"\\?\C:\Work\App"), windows_key("c:/work/app/"));
        assert_ne!(windows_key(r"C:\Work\App"), windows_key(r"C:\Work\App2"));
    }
}
