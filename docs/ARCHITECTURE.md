# Rust AI Monitor: Architecture and Plan

A lightweight native desktop widget that monitors AI coding agents (Claude Code,
Kiro CLI, Codex CLI, Gemini CLI), their account usage, and its own resource
consumption. Targets: **Windows 10/11 x64** and **macOS 12+ (x64 and Apple silicon)**.

## 1. Research findings

### Claude Code usage

- Anthropic documents no public subscription-quota API, so we do not call a private
  HTTP endpoint and we do not read OAuth tokens.
- Claude Code itself **officially documents** the quota data it passes to
  user-configured `statusLine` commands
  ([docs](https://code.claude.com/docs/en/statusline)):

  ```json
  "rate_limits": {
    "five_hour":  { "used_percentage": 23.5, "resets_at": 1738425600 },
    "seven_day":  { "used_percentage": 41.2, "resets_at": 1738857600 },
    "spend_limit": { "used_percentage": 62.8, "resets_at": 1740787200,
                     "used_usd": 314.12, "limit_usd": 500, "period": "monthly" }
  }
  ```

  - `used_percentage` is 0–100, `resets_at` is Unix epoch seconds.
  - It is present only for Pro/Max/Ultra subscribers (or behind a gateway with a
    spend limit), and only after the first API response. Each window can be absent.
  - The statusLine command receives `session_id`, `transcript_path`, and `cwd` too.
- **Plan (Phase 3):** ship a `rust-ai-monitor statusline` sub-command. The user
  opts in by pointing `statusLine.command` at it; we never edit
  `~/.claude/settings.json` ourselves. The sub-command writes the
  `rate_limits` block and a timestamp to
  `<data dir>/claude-usage.json` (atomic write). It can also run the user's
  existing statusline command and pass its output through. The widget reads
  that file. With no file, or a stale file, usage shows **Unavailable** or
  **Stale (n min ago)**. We never estimate it.

### Kiro CLI usage

- In a chat, the official way to see usage is the `/usage` command. A
  non-interactive form, `kiro-cli chat --no-interactive "/usage"`, works in
  practice, and community tools use it. Kiro does not document it for
  non-interactive use, so we treat it as best-effort.
- Output contains the plan name, `Monthly credits: … X% (resets on MM/DD)`,
  `(a of b covered in plan)` and optional `Bonus credits: a/b credits used`.
- The private `GetUsageLimits` CodeWhisperer API (read with the CLI's stored token)
  is **not** used. It is undocumented, and the spec forbids reading private
  endpoints and credentials.
- **Plan (Phase 3):** run the CLI at most every 5 minutes, with a timeout, no
  console window, and ANSI stripped. Then parse it into normalized usage. A
  failure or an unknown format gives `Unavailable(reason)`.

### Codex / Gemini

Phase 2 detects their processes only. Usage stays `Unavailable` until an official
source is identified.

## 2. Key design decisions

| Decision | Choice | Why |
|---|---|---|
| UI rendering | **Software rasterizer** (`tiny-skia` + `ab_glyph`) into a premultiplied RGBA buffer, then presented natively | GDI has no anti-aliasing or per-pixel alpha, so rounded translucent corners would look jagged. One renderer gives the same look on Windows and macOS and can be snapshot-tested headless on Linux CI. Buffer at most ~0.5 MB. |
| Windows presentation | `WS_EX_LAYERED` + `UpdateLayeredWindow` (per-pixel alpha), raw Win32 via `windows-rs` | True translucency and rounded corners, no DWM tricks, no redraw on move. |
| macOS presentation | Borderless, non-opaque `NSWindow` + custom `NSView` whose layer shows an `NSBitmapImageRep` (objc2) | Native, no WebView, Retina via `backingScaleFactor`. |
| Fonts | System fonts loaded at runtime (Segoe UI / SF / Helvetica), parsed lazily by `ab_glyph` | Nothing bundled. Only the glyphs used get rasterized, and a glyph cache stays small. |
| Threads | UI thread (native event loop) + **one** monitor worker thread | The worker sleeps between ticks. Updates reach the UI through `PostMessage` (Win) or the main dispatch queue (mac), so the UI never polls. |
| Async/HTTP | **No tokio or reqwest** for now | Neither usage source needs HTTP. Adding an async runtime would cost RAM for nothing. If a later provider needs HTTP, it gets them then. |
| Settings | JSON file (`serde_json`), atomic write | SQLite is reserved for usage history (Phase 3). |
| Redraw policy | Re-render only when the *displayed* values change (diff the view model) | Idle CPU stays close to zero. |
| Single window | Expanded and Compact are two layouts of one window, which is only resized | Required by the spec. Mode switches keep the state. |

## 3. Module layout

```
src/
├── main.rs              CLI args, logging, platform dispatch
├── app.rs               Platform-agnostic controller: input → commands, mode, hover
├── core/
│   ├── state.rs         Normalized model: ProviderStatus, Usage, Activity, Snapshot
│   ├── config.rs        Settings struct + defaults + validation
│   ├── scheduler.rs     Monitor worker thread (ticks, change detection, shutdown)
│   └── metrics.rs       Own-process RAM/CPU
├── providers/
│   ├── mod.rs           Provider trait + registry (adding one = one new module)
│   └── claude|kiro|codex|gemini/
├── ui/
│   ├── theme.rs         Colors, sizes
│   ├── layout.rs        Pure geometry and hit-testing (unit-tested)
│   ├── text.rs          Font discovery, glyph raster + cache
│   ├── icons.rs         Vector provider/control icons
│   └── renderer.rs      Snapshot + view → pixels
├── storage/
│   └── settings.rs      Load/save settings atomically
└── platform/
    ├── mod.rs           Shared: data dir, tray menu, hotkey
    ├── windows/         Win32 window, DPI, tooltip, message loop
    └── macos/           AppKit window, view, run loop
```

### Provider interface (normalized)

```rust
trait Provider: Send {
    fn descriptor(&self) -> &ProviderDescriptor;              // id, name, accent
    fn detect(&self, procs: &ProcessTable) -> Activity;       // Phase 2
    fn refresh_usage(&mut self) -> UsageResult;               // Phase 3
}
```

`ProviderStatus { id, display_name, activity, usage: UsageState, last_updated, error }`,
where `UsageState` is `NotChecked | Unavailable(reason) | Available(Vec<UsageWindow>)`
and `UsageWindow { label, used, limit, percentage, resets_at, period, source }`.
Process activity and account usage are separate fields and never derived from each other.

## 4. Phases

1. **Native window (this phase).** Covers the layered translucent widget, the
   expanded and compact modes, drag, click versus drag, always-on-top,
   click-through, tray menu, global hotkey (`Ctrl+Alt+M` / `⌃⌥M`), and
   tooltip. It also handles per-monitor DPI and multiple monitors, persists
   position and mode, and shows real self RAM and CPU in the footer. Provider
   rows show **Not monitored** and usage shows **Unavailable** until Phase 2/3
   provide real data.
2. **Process monitor.** `sysinfo` scan every 3 s, limited to process
   names/exe/parent PIDs (no command-line contents of prompts are stored). Configurable
   per-provider match rules. A session is the top-most matching process in a
   chain of matching parents, so children and helper processes are not double-counted.
3. **Usage providers.** Claude statusline bridge, Kiro `/usage` parser,
   scheduler with per-provider intervals (2–5 min), caching, timeouts,
   stale/unavailable states, SQLite usage history.
4. **Optimization.** Measure Release builds on Windows and macOS (CI runners and real
   machines), reduce wakeups, test multi-monitor and long-running behavior.

## 5. Verification approach

- Linux container: `cargo fmt/clippy/test` (shared code), `cargo check/clippy`
  for `x86_64-pc-windows-msvc`, `x86_64-apple-darwin`, and `aarch64-apple-darwin`,
  a full release cross-build for `x86_64-pc-windows-gnu` (mingw), and headless
  PNG renders of both modes (`--render-preview`).
- GitHub Actions on `windows-latest` and `macos-latest` build Release natively,
  run the tests, and run `--bench 20`. That launches the real window,
  runs for 20 s, and prints measured RAM/CPU.
