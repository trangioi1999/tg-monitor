# Rust AI Monitor

A small floating desktop widget, written in Rust, that shows which AI coding agents
are running and how much of your plan you have used. It covers Claude Code, Kiro CLI,
Codex CLI and Gemini CLI.

- Native on **Windows 10/11 x64**, **macOS Apple silicon** and **macOS Intel**, from a single codebase.
- No Electron, WebView, Node or browser engine. winit handles the window, tiny-skia draws it,
  and a thin native presenter per OS shows the result.
- One window with two modes: an **expanded panel** and a **compact pill**.
- About **13–16 MB of RAM** and about **0.2 % CPU** when idle (measured; see [Resource use](#resource-use)).

## What it shows

| Provider | Activity (local processes) | Account usage |
|---|---|---|
| Claude Code | sessions running | 5-hour and weekly limits (and spend limit) from Claude Code's documented status line data |
| Kiro CLI | sessions running | monthly credits from `kiro-cli chat --no-interactive /usage` |
| Codex CLI | sessions running | Unavailable: no supported usage source |
| Gemini CLI | sessions running | Unavailable: no supported usage source |

Process activity and account usage are kept separate. Usage figures always come
from the provider's own data. When that data cannot be read, the widget says
**Unavailable** and gives the reason. It never estimates a percentage.

## Install

Download the artifact for your OS from the latest CI run (workflow `ci`):

- `ai-monitor-windows-x64.exe`: a single executable with no installer and no runtime to install.
- `ai-monitor-macos-arm64.app.zip` / `ai-monitor-macos-x64.app.zip`: unzip, then move the app
  to `/Applications`.
  - These builds are signed ad hoc, not notarized. On first launch, right-click the app and
    choose **Open**, or run:

```bash
xattr -dr com.apple.quarantine "/Applications/ai-monitor-macos-arm64.app"
```

To build from source (Rust stable):

```bash
cargo build --release
```

```bash
packaging/macos/bundle.sh target/release/ai-monitor dist/AI-Monitor.app
```

## Using it

- **Click** the pill to expand it. Click **–** in the panel header to collapse it again.
- **Drag** to move the widget. Its position is remembered. If that display is gone, the widget moves back on screen.
- **Right-click** the widget, click the gear, or use the tray / menu bar icon for these settings:
  - show/hide
  - compact mode
  - always on top
  - click-through
  - launch at login
  - size
  - refresh now
  - Claude usage setup
  - open data folder
  - quit
- **Ctrl+Alt+M** shows or hides the widget.
- **✕** hides the widget. Quit from the tray / menu bar.

### Claude usage setup

Claude Code passes rate-limit data to its
[status line command](https://code.claude.com/docs/en/statusline), but only for Pro/Max plans, after the first response of a session.
AI Monitor includes a small bridge that records the data. Add this to
`~/.claude/settings.json`, merging it with your existing settings:

```json
{ "statusLine": { "type": "command", "command": "/Applications/ai-monitor-macos-arm64.app/Contents/MacOS/ai-monitor statusline" } }
```

On Windows, use the path to `ai-monitor-windows-x64.exe`. The tray item
**Set up Claude usage…** writes this snippet with the correct path for your machine.

Already have a status line? Keep it and add `--chain "<your previous command>"`.
AI Monitor never edits Claude's settings, never reads Claude credentials, and stores only
the percentages and reset times in `claude-usage.json` in its data folder.

### Kiro usage

Install Kiro CLI and sign in (`kiro-cli login`). AI Monitor runs
`kiro-cli chat --no-interactive /usage`:
- every 5 minutes while a Kiro session is running;
- at most every 30 minutes otherwise.

It does not read or change your AWS/Kiro credentials or configuration.
Kiro does not document `/usage` for non-interactive use. If the output format changes,
the widget shows Unavailable instead of guessing.

## Privacy

- No network requests of its own. It sends nothing to any third party.
- Process detection reads the executable path. For `node`/`bun`/`deno` it also keeps
  path-like script arguments, so it can tell `@anthropic-ai/claude-code` from other scripts.
  It never captures prompts or other arguments, and never reads source files.
- No passwords or tokens are stored or logged.

## Troubleshooting

`ai-monitor --scan` prints the agent processes it detects as JSON: the session count per
provider, plus each matched process's pid, parent, name and executable path. Use it to
check detection on your machine. If an agent is installed somewhere unusual, add its process name to
`extra_process_names` for that provider in `settings.json`.

## Data folder

| OS | Path |
|---|---|
| Windows | `%APPDATA%\RustAIMonitor\` |
| macOS | `~/Library/Application Support/RustAIMonitor/` |

The folder holds:
- `settings.json`
- `claude-usage.json`
- `history.db`: usage samples, kept for 90 days; can be disabled in settings
- `ai-monitor.log`

Set `AI_MONITOR_DATA_DIR` to use a different folder.

## Resource use

Measured on GitHub-hosted runners with `ai-monitor --bench 25`. The window was visible, the
process scan ran every 3 s, and CPU was averaged after a 6 s warm-up.

| | Windows 11 x64 | macOS arm64 | macOS x64 |
|---|---|---|---|
| RAM, expanded | 20.5 MB | 15.8 MB | 11.9 MB |
| RAM, compact | 18.6 MB | 13.0 MB | 8.8 MB |
| CPU, average (expanded / compact) | 0.22 % / 0.16 % | 0.16 % / 0.19 % | 0.20 % / 0.18 % |
| CPU, highest 3 s sample | 0.52 % | 0.40 % | 0.51 % |
| Process scan | ~3 ms | 5–17 ms | 8–13 ms |
| Redraws | one per change (about every 3 s while RAM/CPU figures change) | same | same |
| Binary size | 3.5 MB | 3.6 MB | 3.8 MB |

CI also starts a real Claude Code process (`claude mcp serve`) and checks that
the widget counts it as exactly **1** session. This check passed on all three platforms.

RAM is the working set on Windows, and on macOS it is the physical footprint
(the figure Activity Monitor shows). These are CI virtual machines, so treat the numbers as
indicative. Interactive behaviour (dragging, multiple displays, Retina, Spaces) is not
covered by CI.

## Development

```bash
cargo test
```

```bash
cargo run --example render_preview -- /tmp/preview 2
```

The second command renders the UI to PNG with a demo fixture. The fixture is in the
example only, not in the app.

Architecture, research notes and the stack-validation results are in
[docs/ARCHITECTURE.md](docs/ARCHITECTURE.md).
