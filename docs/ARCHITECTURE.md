# Rust AI Monitor: Architecture and Plan

A lightweight native desktop widget that monitors AI coding agents (Claude Code,
Kiro CLI, Codex CLI, Gemini CLI), their account usage, and its own resource use.
**One Rust codebase, two native apps:**

| Target | Artifact |
|---|---|
| Windows 10/11 x64 | `ai-monitor-windows-x64.exe` |
| macOS Apple silicon | `ai-monitor-macos-arm64.app` |
| macOS Intel | `ai-monitor-macos-x64.app` |

## 1. Stack validation (done before any app code)

`examples/stack_probe.rs` runs on real machines in GitHub Actions
(`.github/workflows/stack-probe.yml`: `windows-latest`, `macos-latest` (arm64),
`macos-15-intel`). It opens an opaque magenta backdrop and places a
translucent (85% alpha), rounded widget window over it, drawn with tiny-skia.
Then it captures the screen and checks pixels:

- **corner**: inside the widget's window rect, outside the rounded shape. It
  must show the backdrop.
- **center**: inside the card. It must be the *blend* of card and backdrop,
  not the opaque card colour.

It also records RSS and idle CPU after the window settles.

Two presenters are compared. Both use **winit** for window management:

1. `softbuffer`: winit + softbuffer, as the spec prefers.
2. `native`: a winit window plus a ~60-line native presenter. On Windows that is
   `WS_EX_LAYERED` + `UpdateLayeredWindow` with a premultiplied BGRA DIB. On
   macOS it is a layer-backed `NSView` whose layer shows an `NSBitmapImageRep`
   (premultiplied RGBA).

**Source-level finding before running:** softbuffer 0.4.8 documents its pixel
format as `00000000RRRRRRRRGGGGGGGGBBBBBBBB` (alpha must be 0), and its macOS
backend builds the `CGImage` with `CGImageAlphaInfo::NoneSkipFirst`, which
discards alpha. softbuffer therefore cannot show translucency or anti-aliased
rounded corners on macOS. On Windows it `BitBlt`s into a DWM blur-behind window,
where alpha handling is unspecified.

### Measured results

Run [49715976715](https://github.com/trangioi1999/tg-monitor/actions/runs/49715976715),
Release builds, scale factor 1.0 on all runners. Expected blend = 85% card
`(20,26,46)` over magenta = `(55,22,77)`.

| Runner | Presenter | corner px | center px | Rounded/transparent | Translucent | RSS | Idle CPU (10 s) |
|---|---|---|---|---|---|---|---|
| Windows x64 | softbuffer | (255,0,255) | (56,22,78) | ✅ | ✅ | 19.7 MB | 0 ms |
| Windows x64 | **native** | (255,0,255) | (56,22,78) | ✅ | ✅ | 19.5 MB | 0 ms |
| macOS arm64 | softbuffer | **(0,0,0)** | **(17,22,39)** | ❌ black corners | ❌ opaque | 79.4 MB* | 39 ms |
| macOS arm64 | **native** | (255,0,255) | (56,22,78) | ✅ | ✅ | 77.3 MB* | 28 ms |
| macOS x64 | softbuffer | **(0,0,0)** | **(17,22,39)** | ❌ black corners | ❌ opaque | 40.7 MB* | 30 ms |
| macOS x64 | **native** | (255,2,255) | (56,22,78) | ✅ | ✅ | 40.7 MB* | 67 ms |

\* The macOS figures are process **RSS**, which counts resident pages of shared
system frameworks (AppKit, CoreAnimation). Activity Monitor shows
`phys_footprint` instead, and Phase 1 will report that (`task_info(TASK_VM_INFO)`)
next to a bare-AppKit baseline. The 15–30 MB target cannot be judged on macOS
from RSS. The probe also keeps an extra backdrop window open.

**Verdict:**

- **winit + softbuffer is rejected.** It works on Windows but fails on both macOS
  architectures: corners render black and the body is opaque, as the source
  predicted.
- **Adopted: winit (windows, events, DPI, monitors) + tiny-skia (drawing) + a
  thin native presenter per OS.** That means `UpdateLayeredWindow` on Windows
  and a layer-backed `NSView` on macOS. It passes every check on all three
  targets. Idle CPU stays near zero with no animation loop (3–6 presents in
  total, none while idle).
- On Windows the native presenter is also used instead of softbuffer, so there is
  one presenting path per OS. It does not rely on winit's DWM blur-behind
  transparency hack, which winit itself marks as fragile (`FIXME:
  WM_DWMCOMPOSITIONCHANGED`).
- winit 0.30 has no API for macOS collection behaviour (Spaces, full-screen),
  non-activating panels, or Windows `WS_EX_NOACTIVATE`. These get small
  per-OS calls on the raw handles in `platform/*/window.rs`.

## 2. Research findings: usage sources

### Claude Code

- Anthropic has no public subscription-quota API. We do not call private
  endpoints and do not read OAuth tokens or the macOS Keychain.
- Claude Code **officially documents** quota data for `statusLine` commands
  ([docs](https://code.claude.com/docs/en/statusline)):
  `rate_limits.five_hour` / `seven_day` carry `used_percentage` (0–100) and
  `resets_at` (Unix seconds). `spend_limit` adds `used_usd`, `limit_usd`, and
  `period`. The data is present only for Pro/Max/Ultra (or a gateway spend
  limit) after the first API response, and each window can be absent.
- **Plan:** `ai-monitor statusline` sub-command. The user opts in by setting it
  as `statusLine.command`. We never edit `~/.claude/settings.json`. It can
  chain the user's previous statusline command. It writes the
  `rate_limits` block and a timestamp atomically to the app data dir. The
  widget shows the data with "updated n min ago", or **Unavailable**. It
  never estimates.

### Kiro CLI

- Official: `/usage` inside a Kiro CLI chat. Best-effort non-interactive form:
  `kiro-cli chat --no-interactive "/usage"`. Community tools use it, but Kiro
  does not document it for non-interactive use. Output: plan name,
  `Monthly credits … X% (resets on MM/DD)`, `(a of b covered in plan)`,
  optional `Bonus credits: a/b`.
- We do **not** call the private `GetUsageLimits` API, and we do not read the
  CLI's stored AWS tokens.
- **Plan:** run at most every 5 min with a timeout and no console window
  (`CREATE_NO_WINDOW` on Windows), strip ANSI, and parse. Anything unexpected
  becomes `Unavailable(reason)`. Kiro CLI officially supports macOS and Linux.
  Windows support is version-dependent, so we probe `kiro-cli` on PATH and
  report "not installed" honestly.

### Codex / Gemini CLI

Process detection only. Usage stays `Unavailable` until an official source exists.

## 3. Architecture

```
src/
├── main.rs                 args (`statusline`, `--bench`), logging, platform dispatch
├── app.rs                  platform-agnostic controller: input → commands, mode, hover
├── core/                   state model, settings, scheduler (worker thread), event types
├── monitor/                shared process model: ProcessInfo {pid, ppid, name, exe, kind}
│                           session counting (dedupe parent/child chains)
├── providers/              Provider trait + claude/ kiro/ codex/ gemini/ (OS-independent)
├── storage/                settings (JSON, atomic), usage history (SQLite, phase 3)
├── ui/                     theme, layout + hit-testing, text, icons, renderer (tiny-skia)
└── platform/
    ├── mod.rs              trait surface the core uses; compile-time selection
    ├── windows/            window.rs, process.rs, tray.rs, system.rs (autostart, paths, DPI)
    └── macos/              window.rs, process.rs, tray.rs, system.rs (login item, paths, Spaces)
```

Rules:

- `core`, `monitor`, `providers`, `storage`, and `ui` contain **no** `cfg(target_os)`
  and no OS API calls. They are unit-tested on any host.
- Platform modules only translate the OS into the shared model. Window events
  become `app` input, and native processes become `ProcessInfo`.
- Providers match on the normalized `ProcessInfo`, with rules per OS where needed
  (e.g. `claude.exe` vs `claude`, a Node-hosted `cli.js`, `.app` bundles). The
  process layer never assumes Windows names or paths.
- Threads: the UI thread runs the native event loop. **One** monitor worker
  thread handles the 3 s process scan and the 2–5 min usage refresh. The worker
  wakes the UI only when the *displayed* view-model changes (winit
  `EventLoopProxy`). There is no animation loop.
- No tokio or reqwest unless a provider needs HTTP. The current usage sources
  are a file and a CLI.

### Provider interface

```rust
trait Provider: Send {
    fn descriptor(&self) -> &ProviderDescriptor;     // id, name, accent colour, icon
    fn match_process(&self, p: &ProcessInfo) -> bool; // OS-neutral matching rules
    fn refresh_usage(&mut self) -> UsageState;        // may be slow; runs on worker
}
enum UsageState { NotChecked, Unavailable(String), Available(Vec<UsageWindow>) }
struct UsageWindow { label, used: Option<f64>, limit: Option<f64>, percentage: f64,
                     resets_at: Option<SystemTime>, period, source }
```

Process activity (`is_running`, `active_sessions`) and account usage are
separate fields. One is never derived from the other.

## 4. UI (per the macOS and Windows mockups)

- **Expanded:** header (logo, "AI Monitor", active count, settings, minimize,
  close). Claude row: status, sessions, headline % ("5h limit"), plus *5-hour*
  and *Weekly* bars with reset countdowns. Kiro row: status, credits % and a
  bar. Idle providers fold into one row ("Codex · Gemini CLI · Idle" chip).
  Footer: RAM | CPU | Updated hh:mm:ss.
- **Compact pill:** provider icon, ● active count, headline %, chip icon + RAM, chevron.
- One window. Switching modes resizes it and keeps the state.
- Colours: navy translucent background, green = active, gray = idle,
  orange = Claude, blue = Kiro.

### Platform behaviour

| | Windows | macOS |
|---|---|---|
| Window | frameless, `WS_EX_LAYERED` + `WS_EX_TOOLWINDOW` (no taskbar), topmost | borderless, non-opaque, floating level; the shadow follows the alpha shape |
| Focus | normal activation on click (the popup menu needs the foreground) | `Accessory` activation policy (no Dock icon, `LSUIElement`) |
| Spaces / full-screen | n/a | `canJoinAllSpaces \| fullScreenAuxiliary \| stationary` |
| Tray | notification area icon + menu | `NSStatusItem` menu bar extra |
| DPI | per-monitor v2, `WM_DPICHANGED` | `backingScaleFactor`, display changes |
| Autostart | `HKCU\…\Run` value | LaunchAgent plist (`~/Library/LaunchAgents/com.rustaimonitor.widget.plist`); `SMAppService` needs a Developer ID build |
| Config | `%APPDATA%\RustAIMonitor\` | `~/Library/Application Support/RustAIMonitor/` |
| Click-through | winit cursor hit-test off (`WS_EX_TRANSPARENT`) | winit cursor hit-test off (`ignoresMouseEvents`) |

## 5. Distribution

- **Windows:** a single static-CRT exe (`x86_64-pc-windows-msvc`) with an embedded
  manifest (per-monitor DPI, Common Controls v6). Unsigned builds trigger
  SmartScreen. Authenticode signing is optional.
- **macOS:** one `.app` per arch (`Contents/MacOS/ai-monitor`, `Info.plist` with
  `LSUIElement=true`). A universal binary through `lipo` is also possible.
  Gatekeeper requirements:
  - arm64 binaries must be at least **ad-hoc signed**. The Rust linker does this
    automatically.
  - Distribution outside the App Store without warnings needs an Apple Developer
    ID certificate (paid program). Then `codesign --options runtime --timestamp`
    on the bundle, `xcrun notarytool submit --wait`, and `xcrun stapler staple`.
  - Unsigned or ad-hoc builds downloaded from the internet are quarantined.
    Users must right-click and choose Open, or run `xattr -dr com.apple.quarantine`.
  - CI can do this once the secrets (`DEVELOPER_ID` cert + notary API key) are configured.

## 6. Phases

Status: phases 0–4 are implemented. Measured results are in the README (CI run 49725089841). CI (`.github/workflows/ci.yml`) builds, tests,
packages and benchmarks on all three targets. Not done: Developer ID signing and
notarization (needs an Apple account), Authenticode signing.

0. **Stack validation**: done (see §1).
1. **Native window:** shared renderer + both platform adapters, both modes,
   drag, always-on-top, click-through, tray/menu bar, hotkey, DPI, position
   persistence, real self RAM/CPU.
2. **Process monitor:** platform `process.rs` (Windows/macOS) → shared model,
   session counting, per-OS detection rules.
3. **Usage providers:** Claude statusline bridge, Kiro `/usage` parser,
   scheduler, cache, stale/unavailable states, SQLite history.
4. **Optimization and distribution:** per-OS benchmarks, multi-monitor tests,
   autostart, `.app` bundling, signing/notarization pipeline.

Each phase runs `cargo fmt`, `check`, `clippy`, and `test` for every target,
builds Release on CI for Windows and both macOS arches, and runs real-machine
measurements.
