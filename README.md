<p align="left">
  <img src="assets/icon.png" alt="TG Monitor" width="72" height="72" />
</p>

# TG Monitor

A small floating desktop widget, written in Rust, that shows which AI coding agents
are running and how much of your plan you have used. It covers Claude Code, Kiro CLI,
Codex CLI and Gemini CLI.

- Native on **Windows 10/11 x64**, **macOS Apple silicon** and **macOS Intel**, from a single codebase.
- No Electron, WebView, Node or browser engine. winit handles the window, tiny-skia draws it,
  and a thin native presenter per OS shows the result.
- One window with two modes: an **expanded panel** and a **compact pill**.
- About **13–16 MB of RAM** and about **0.2 % CPU** when idle (measured; see [Resource use](#resource-use)).

| Expanded panel | Compact pill and its hover card |
|---|---|
| ![Expanded panel](docs/screenshots/main.png) | ![Compact pill](docs/screenshots/compact.png) |
| **First run: connect usage** | **Light theme** |
| ![First run](docs/screenshots/first-run.png) | ![Light theme](docs/screenshots/light.png) |
| **Gear menu** | **Settings: General** |
| ![Gear menu](docs/screenshots/gear-menu.png) | ![Settings, General tab](docs/screenshots/settings-general.png) |
| **Settings: Agents** | **Sessions of an agent** |
| ![Settings, Agents tab](docs/screenshots/settings-agents.png) | ![Session list](docs/screenshots/sessions.png) |
| **Stopping a session** | **Context of a Claude session** |
| ![Stop a session: confirm, stopping, could not stop](docs/screenshots/sessions-stop.png) | ![Context card, dark and light](docs/screenshots/context.png) |

The screenshots were drawn by the app's own renderer (`cargo run --example render_preview`),
from demo data, on Windows (Segoe UI through DirectWrite); the session and context screenshots were
drawn on Linux. The numbers, folders and sessions in them are not real.

## What it shows

| Provider | Activity (local processes) | Account usage |
|---|---|---|
| Claude Code | sessions running | 5-hour and weekly limits (and spend limit) from Claude Code's documented status line data |
| Kiro (CLI or IDE) | sessions running | monthly credits from `kiro-cli chat --no-interactive /usage` |
| Codex CLI | sessions running | Unavailable: no supported usage source |
| Gemini CLI | sessions running | Unavailable: no supported usage source |

Only tools found on the machine are shown: installed (on PATH, or as an app such as
`Kiro.app` / `Programs\Kiro`), used before (`~/.claude.json`, `~/.kiro`, `~/.codex`,
`~/.gemini`), or running now.

Process activity and account usage are kept separate. Usage figures always come
from the provider's own data. When that data cannot be read, the widget says
**Unavailable** and gives the reason. It never estimates a percentage.

## Install

Download the artifact for your OS from the latest CI run (workflow `ci`):

- `tg-monitor-windows-x64.exe`: a single executable with no runtime to install.
- `tg-monitor-macos-arm64.app.zip` / `tg-monitor-macos-x64.app.zip`: unzip the app.

Start it from where you downloaded it. On its first start it offers to **install itself**
(also in the tray menu as **Install on this computer…**):

| | Installed to | Also |
|---|---|---|
| Windows | `%LOCALAPPDATA%\Programs\TG Monitor\tg-monitor.exe` | Start menu shortcut, entry in Settings › Apps |
| macOS | `/Applications/TG Monitor.app` (`~/Applications` if `/Applications` is not writable) | quarantine flag removed from the copy |

The installed copy then starts at once and **starts when you sign in** from then on. Your
settings, history and Claude usage connection carry over. You can delete the download.
If you moved the app to Applications yourself, it asks once whether to start at login.
To update, start the new download and choose **Install on this computer…** again.

To uninstall on Windows, quit TG Monitor and remove it in Settings › Apps (this runs
`tg-monitor --uninstall`, which also restores Claude's status line). On macOS, quit it,
turn off **Launch at login**, and move the app to the Trash. The data folder is kept.

- The macOS builds are signed ad hoc, not notarized. On first launch, right-click the app and
  choose **Open**, or run:

```bash
xattr -dr com.apple.quarantine "/Applications/tg-monitor-macos-arm64.app"
```

To build from source (Rust stable):

```bash
cargo build --release
```

```bash
packaging/macos/bundle.sh target/release/tg-monitor dist/TG-Monitor.app
```

## Using it

- **Click** the pill to expand it. Click **–** in the panel header (or press **Ctrl+M**) to collapse it again.
- **Hover** the pill to see a small card with the limits of every agent.
- Click **N sessions running ›** on an agent's row to list its sessions: the session's name
  (Claude Code: set with `--name` or `/rename`, or its own title), else the project folder,
  the terminal or editor it runs in (Windows Terminal, VS Code, iTerm…), its folder and how
  long it has run. Hover a session for **Open folder** and **Stop**.
  - **Stop** asks first, in the same line. Windows ends the session and every process it
    started; macOS asks it to exit, and ends it after 3 seconds if it has not. Unfinished work
    in that session is lost.
  - A session that runs as administrator (or as another user) cannot be stopped from here.
    The line says so; close it in its own window.
  - Each Claude Code session has a ring on the left: how full its context window is
    (green, amber from 60%, red over 85%). Hover it, or click it to keep it open, for the
    model, the tokens used and free, and when it was updated. The numbers come from Claude
    Code's status line after each reply, so reading them uses no tokens. The ring is dashed
    until the session's first reply, or when Claude usage is not connected.
  - Kiro CLI sessions get the same ring: the percentage Kiro shows above its prompt, read from
    the session files Kiro CLI keeps in `~/.kiro/sessions` (or `$KIRO_HOME/sessions`). There is
    nothing to connect. It appears after the session's next reply. Two Kiro CLI sessions in the
    same folder cannot be told apart, so they show none. Kiro does not document these files; if
    their format changes, the ring is left out.
- **Drag** to move the widget. Its position is remembered. If that display is gone, the widget moves back on screen.
- The **↻** button in the header refreshes usage now.
- The **gear** button (or a right-click on the widget) opens the menu: size, collapse to pill,
  always on top, refresh now, Settings…, open data folder, hide widget, quit.
- **Settings…** has two tabs:
  - **General**: theme (Auto / Dark / Light; Auto follows the OS), size, what the bottom bar
    shows, which agent the pill shows, always on top, click-through, launch at login, and how
    often to look for agents and update usage.
  - **Agents**: each agent found on the machine, with its usage connection (Connect /
    Disconnect, Sign in) and a switch that hides it from the widget.
- The tray / menu bar icon has the same commands. **Ctrl+Alt+M** shows or hides the widget,
  even while it is click-through.
- The bottom bar shows **this PC's** CPU and RAM use. In Settings you can switch it to
  TG Monitor's own use instead.

### Claude usage: Connect

Claude Code passes rate-limit data only to its
[status line command](https://code.claude.com/docs/en/statusline), and only for Pro/Max plans,
after the first reply of a session. Click **Connect** on the Claude row (or
**Connect Claude usage…** in the tray menu). After you confirm, TG Monitor makes these changes:

- it saves a backup to `~/.claude/settings.json.tg-monitor-backup`;
- it sets only the `statusLine` command in `~/.claude/settings.json` to its bridge
  (`"<path to tg-monitor>" statusline`);
- if you already had a status line, its command is saved and the bridge keeps running it,
  so your status line looks the same.

Your limits appear after your next reply in Claude Code. **Disconnect** (Settings → Agents, or
**Disconnect Claude usage…** in the tray menu) restores your previous status line. If the settings file is not plain JSON,
nothing is changed and the manual steps are shown instead.

TG Monitor never reads Claude credentials. It stores only the percentages and reset times,
in `claude-usage.json` in its data folder.

### Kiro usage

Credits come from Kiro CLI. If Kiro is on the machine but the CLI is not, the row shows
**Get CLI**, which opens the install guide. If the CLI is not signed in, **Sign in** opens
`kiro-cli login` in a terminal. TG Monitor runs
`kiro-cli chat --no-interactive /usage`:
- every 5 minutes while a Kiro session is running;
- at most every 30 minutes otherwise.

It does not read or change your AWS/Kiro credentials or configuration.
Kiro does not document `/usage` for non-interactive use. If the output format changes,
the widget shows Unavailable instead of guessing.

## Privacy

- No network requests of its own. It sends nothing to any third party.
- Process detection reads the executable path, and for each session the folder it runs in.
  Sessions are stopped only when you click Stop and confirm. For `node`/`bun`/`deno` it also keeps
  path-like script arguments, so it can tell `@anthropic-ai/claude-code` from other scripts.
  It never captures prompts or other arguments, and never reads source files.
- No passwords or tokens are stored or logged.
- For each Claude session the status line bridge keeps only its name, the context numbers
  (tokens used, window size, percentage), the model name and the process IDs above it, in
  `claude-sessions/` in the app data folder. Files older than 7 days are deleted.
- For running Kiro CLI sessions it reads Kiro's session files on this machine, and keeps only the
  title, folder, model and context percentage, in memory. Hiding Kiro in Settings stops this.

## Troubleshooting

`tg-monitor --scan` prints the agent processes it detects as JSON: the sessions per
provider (each with its pid and the terminal or editor it runs in), plus each matched
process's pid, parent, name and executable path. Use it to
check detection on your machine. If an agent is installed somewhere unusual, add its process name to
`extra_process_names` for that provider in `settings.json`.

## Data folder

| OS | Path |
|---|---|
| Windows | `%APPDATA%\TGMonitor\` |
| macOS | `~/Library/Application Support/TGMonitor/` |

The folder holds:
- `settings.json`
- `claude-usage.json`
- `history.db`: usage samples, kept for 90 days; can be disabled in settings
- `tg-monitor.log`

Set `TG_MONITOR_DATA_DIR` to use a different folder.

## Resource use

Measured on GitHub-hosted runners with `tg-monitor --bench 25`. The window was visible, the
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
