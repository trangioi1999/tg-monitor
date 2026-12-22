//! Renders every screen of the mockup to PNG with the shared renderer. It needs no window
//! and runs on any OS, which makes it useful for visual review in CI.
//!
//! The data below is a hard-coded DEMO FIXTURE for the screenshot only. It is
//! not part of the application binary.
//!
//! Usage: `cargo run --example render_preview -- <out_dir> [scale]`

use std::time::{Duration, SystemTime};

use tg_monitor::core::config::{Settings, WindowMode};
use tg_monitor::core::state::*;
use tg_monitor::ui::menu::{self, MenuView};
use tg_monitor::ui::scene::{Hit, Scene, SettingsTab};
use tg_monitor::ui::settings::{self, SettingsView};
use tg_monitor::ui::theme::{DARK, LIGHT, Palette};
use tg_monitor::ui::widget::{self, CardSide, WidgetState};
use tg_monitor::ui::{renderer::Renderer, text::TextEngine, view::ViewModel};
use tiny_skia::{Pixmap, PixmapPaint, Transform};

fn demo_snapshot(now: SystemTime) -> Snapshot {
    let win = |label, period, pct: f64, resets_in: u64| UsageWindow {
        label,
        period,
        used: None,
        limit: None,
        percentage: pct,
        resets_at: Some(now + Duration::from_secs(resets_in)),
        reset_label: None,
        source: UsageSource::ClaudeStatusLine,
    };
    let st = |id, name, n, usage| ProviderStatus {
        id,
        display_name: name,
        activity: Activity { active_sessions: n },
        sessions: Vec::new(),
        usage,
        installed: true,
        setup: None,
        last_updated: Some(now),
    };
    let ago = |mins: u64| now.duration_since(SystemTime::UNIX_EPOCH).unwrap().as_secs() - mins * 60;
    let home = tg_monitor::platform::home_dir().unwrap_or_default();
    let session = |pid, mins, dir: &str, host: &str| Session {
        pid,
        start_time: ago(mins),
        cwd: Some(home.join("code").join(dir)),
        host: Some(host.into()),
        stop: StopState::Running,
        name: None,
        context: None,
        activity: None,
    };
    let mut snap = Snapshot {
        providers: vec![
            st(
                ProviderId::Claude,
                "Claude",
                2,
                UsageState::Available {
                    windows: vec![
                        win("5-hour", UsagePeriod::FiveHours, 68.0, 8040),
                        win("Weekly", UsagePeriod::Weekly, 42.0, 300_000),
                    ],
                    as_of: now,
                    plan: None,
                    notes: vec![],
                },
            ),
            st(
                ProviderId::Kiro,
                "Kiro",
                1,
                UsageState::Available {
                    windows: vec![UsageWindow {
                        label: "Credits",
                        period: UsagePeriod::Monthly,
                        used: Some(650.0),
                        limit: Some(1000.0),
                        percentage: 65.0,
                        resets_at: None,
                        reset_label: Some("01/01".into()),
                        source: UsageSource::KiroCli,
                    }],
                    as_of: now,
                    plan: Some("KIRO PRO".into()),
                    notes: vec![],
                },
            ),
            st(
                ProviderId::Antigravity,
                "Antigravity",
                1,
                UsageState::Available {
                    windows: vec![
                        UsageWindow {
                            label: "Week",
                            period: UsagePeriod::Weekly,
                            used: None,
                            limit: None,
                            percentage: 35.0,
                            resets_at: Some(now + Duration::from_secs(4 * 86400)),
                            reset_label: None,
                            source: UsageSource::AntigravityLocal,
                        },
                        UsageWindow {
                            label: "Claude week",
                            period: UsagePeriod::Weekly,
                            used: None,
                            limit: None,
                            percentage: 60.0,
                            resets_at: Some(now + Duration::from_secs(4 * 86400)),
                            reset_label: None,
                            source: UsageSource::AntigravityLocal,
                        },
                    ],
                    as_of: now,
                    plan: None,
                    notes: vec![],
                },
            ),
            st(ProviderId::Codex, "Codex", 0, UsageState::Unavailable("n/a".into())),
            st(
                ProviderId::Gemini,
                "Gemini CLI",
                0,
                UsageState::Unavailable("n/a".into()),
            ),
        ],
        metrics: SelfMetrics {
            memory_bytes: 22 * 1024 * 1024,
            cpu_percent: 0.4,
        },
        machine: MachineMetrics {
            cpu_percent: Some(23.0),
            memory_used: (11.2 * 1_073_741_824.0) as u64,
            memory_total: 16 * 1024 * 1024 * 1024,
        },
        taken_at: now,
        scan_duration: Duration::ZERO,
    };
    snap.providers[0].sessions = vec![
        session(18240, 125, "landing-page", "VS Code"),
        session(20512, 42, "tg-monitor", "Windows Terminal"),
    ];
    // Context, as Claude Code's status line reports it after each reply.
    let ctx = |model: &str, pct: f64, used: u64, window: u64, mins_ago: u64| ContextUsage {
        model: Some(model.into()),
        used_percentage: pct,
        used_tokens: used,
        window_tokens: window,
        updated_at: ago(mins_ago) as i64,
    };
    snap.providers[0].sessions[0].context = Some(ctx("Sonnet", 34.0, 68_000, 200_000, 1));
    snap.providers[0].sessions[1].context = Some(ctx("Opus", 81.0, 322_500, 400_000, 2));
    snap.providers[0].sessions[1].name = Some("Session list and context rings".into());
    // What each is doing, from the tail of its transcript.
    let since = |secs: u64| now.duration_since(SystemTime::UNIX_EPOCH).unwrap().as_secs() as i64 - secs as i64;
    snap.providers[0].sessions[0].activity = Some(SessionActivity {
        step: SessionStep::Waiting(None),
        since: since(180),
    });
    snap.providers[0].sessions[1].activity = Some(SessionActivity {
        step: SessionStep::Tool("Cloning repo, list files, commits and issues".into()),
        since: since(8),
    });
    snap.providers[1].sessions = vec![session(9120, 72, "api-gateway", "PowerShell")];
    // Kiro CLI gives the percentage only.
    snap.providers[1].sessions[0].context = Some(ctx("claude-opus-5.5", 9.0, 0, 0, 1));
    snap.providers[2].sessions = vec![session(7781, 15, "mobile-app", "Antigravity")];
    snap
}

fn backdrop(w: u32, h: u32, light: bool) -> Pixmap {
    let mut pm = Pixmap::new(w, h).unwrap();
    for (i, px) in pm.pixels_mut().iter_mut().enumerate() {
        let (x, y) = ((i as u32 % w) as f32 / w as f32, (i as u32 / w) as f32 / h as f32);
        let (r, g, b) = if light {
            (200.0 + 40.0 * x, 215.0 + 25.0 * y, 240.0 + 10.0 * (1.0 - x))
        } else {
            (30.0 + 50.0 * x, 40.0 + 40.0 * y, 80.0 + 60.0 * (1.0 - x))
        };
        *px = tiny_skia::ColorU8::from_rgba(r as u8, g as u8, b as u8, 255).premultiply();
    }
    pm
}

struct Shot {
    name: &'static str,
    light: bool,
    layers: Vec<(Pixmap, f32, f32)>,
}

/// Puts the layers (each at its logical offset) on a backdrop with padding.
fn compose(shot: &Shot, scale: f32) -> Pixmap {
    let pad = 28.0 * scale;
    let w = shot
        .layers
        .iter()
        .map(|(p, x, _)| x * scale + p.width() as f32)
        .fold(0.0f32, f32::max);
    let h = shot
        .layers
        .iter()
        .map(|(p, _, y)| y * scale + p.height() as f32)
        .fold(0.0f32, f32::max);
    let mut canvas = backdrop((w + 2.0 * pad) as u32, (h + 2.0 * pad) as u32, shot.light);
    for (p, x, y) in &shot.layers {
        canvas.draw_pixmap(
            (pad + x * scale) as i32,
            (pad + y * scale) as i32,
            p.as_ref(),
            &PixmapPaint::default(),
            Transform::identity(),
            None,
        );
    }
    canvas
}

fn main() {
    let mut args = std::env::args().skip(1);
    let out = std::path::PathBuf::from(args.next().unwrap_or_else(|| ".".into()));
    let scale: f32 = args.next().and_then(|s| s.parse().ok()).unwrap_or(2.0);
    std::fs::create_dir_all(&out).unwrap();
    let mut text = TextEngine::load(&tg_monitor::platform::system::font_specs());
    let now = SystemTime::now();
    let settings = Settings {
        pill_providers: vec!["claude".into(), "kiro".into(), "antigravity".into()],
        ..Settings::default()
    };
    let snap = demo_snapshot(now);
    let vm = ViewModel::build(&snap, &settings, now, 0);
    let mut renderer = Renderer::new();
    let mut render = |scene: &Scene, text: &mut TextEngine| renderer.render(scene, scale, text).clone();
    let state = |mode, hover, card| WidgetState {
        hover,
        card,
        ..WidgetState::new(mode)
    };
    let widget_with =
        |pal: &Palette, st: &WidgetState, vm: &ViewModel, text: &TextEngine| widget::build(vm, st, pal, text);

    let mut shots = Vec::new();

    // Main and Light: the expanded panel.
    let s = widget_with(&DARK, &state(WindowMode::Expanded, None, None), &vm, &text);
    shots.push(Shot {
        name: "main",
        light: false,
        layers: vec![(render(&s, &mut text), 0.0, 0.0)],
    });
    let s = widget_with(&LIGHT, &state(WindowMode::Expanded, None, None), &vm, &text);
    shots.push(Shot {
        name: "light",
        light: true,
        layers: vec![(render(&s, &mut text), 0.0, 0.0)],
    });

    // Compact: the pill alone and with its hover card.
    let pill = widget_with(&DARK, &state(WindowMode::Compact, None, None), &vm, &text);
    let card = widget_with(
        &DARK,
        &state(WindowMode::Compact, Some(Hit::Expand), Some(CardSide::Below)),
        &vm,
        &text,
    );
    let (dx, _) = widget::card_geometry(&vm, CardSide::Below, &text);
    shots.push(Shot {
        name: "compact",
        light: false,
        layers: vec![
            (render(&pill, &mut text), dx, 0.0),
            (render(&card, &mut text), card.width + 24.0, 0.0),
        ],
    });

    // Sessions: Claude's list open, a line hovered; then asking before a stop,
    // with a session that is stopping and one that could not be stopped.
    let mut open = state(WindowMode::Expanded, Some(Hit::SessionRow(20512)), None);
    open.toggle_sessions(ProviderId::Claude);
    let s = widget_with(&DARK, &open, &vm, &text);
    shots.push(Shot {
        name: "sessions",
        light: false,
        layers: vec![(render(&s, &mut text), 0.0, 0.0)],
    });
    let mut states = demo_snapshot(now);
    states.providers[0].activity.active_sessions = 3;
    let extra = states.providers[0].sessions[1].clone();
    states.providers[0].sessions.push(extra);
    states.providers[0].sessions[2].pid = 30001;
    states.providers[0].sessions[1].stop = StopState::Stopping;
    states.providers[0].sessions[2].stop = StopState::Failed("No permission. Close it in its own window.".into());
    let vm_states = ViewModel::build(&states, &settings, now, 0);
    let mut confirm = state(WindowMode::Expanded, Some(Hit::SessionConfirm(18240)), None);
    confirm.toggle_sessions(ProviderId::Claude);
    confirm.confirm = Some(18240);
    let s = widget_with(&DARK, &confirm, &vm_states, &text);
    let l = widget_with(&LIGHT, &confirm, &vm_states, &text);
    shots.push(Shot {
        name: "sessions-stop",
        light: false,
        layers: vec![
            (render(&s, &mut text), 0.0, 0.0),
            (render(&l, &mut text), s.width + 24.0, 0.0),
        ],
    });

    // Context: the card of a hovered ring (dark, light), and a session that has
    // not replied yet (dashed ring).
    let mut ctx_snap = demo_snapshot(now);
    ctx_snap.providers[0].activity.active_sessions = 3;
    let mut fresh = ctx_snap.providers[0].sessions[1].clone();
    fresh.pid = 23007;
    fresh.cwd = fresh.cwd.map(|c| c.with_file_name("docs-site"));
    fresh.host = Some("iTerm".into());
    fresh.start_time += 41 * 60;
    fresh.context = None;
    ctx_snap.providers[0].sessions.push(fresh);
    let vm_ctx = ViewModel::build(&ctx_snap, &settings, now, 0);
    let mut hover = state(WindowMode::Expanded, Some(Hit::SessionContext(20512)), None);
    hover.toggle_sessions(ProviderId::Claude);
    let s = widget_with(&DARK, &hover, &vm_ctx, &text);
    let l = widget_with(&LIGHT, &hover, &vm_ctx, &text);
    shots.push(Shot {
        name: "context",
        light: false,
        layers: vec![
            (render(&s, &mut text), 0.0, 0.0),
            (render(&l, &mut text), s.width + 24.0, 0.0),
        ],
    });
    let mut waiting = state(WindowMode::Expanded, Some(Hit::SessionContext(23007)), None);
    waiting.toggle_sessions(ProviderId::Claude);
    let s = widget_with(&DARK, &waiting, &vm_ctx, &text);
    shots.push(Shot {
        name: "context-waiting",
        light: false,
        layers: vec![(render(&s, &mut text), 0.0, 0.0)],
    });

    // First run: before Claude and Kiro are connected.
    let mut first_run = demo_snapshot(now);
    first_run.providers[0].usage = UsageState::Unavailable("Not connected. Click Connect.".into());
    first_run.providers[0].setup = Some(SetupAction::ConnectClaude);
    first_run.providers[1].usage = UsageState::Unavailable("Not signed in to Kiro CLI.".into());
    first_run.providers[1].setup = Some(SetupAction::SignInKiro);
    for p in &mut first_run.providers {
        p.activity.active_sessions = 0;
    }
    let vm2 = ViewModel::build(&first_run, &settings, now, 0);
    let s = widget_with(
        &DARK,
        &state(WindowMode::Expanded, Some(Hit::Setup(ProviderId::Claude)), None),
        &vm2,
        &text,
    );
    shots.push(Shot {
        name: "first-run",
        light: false,
        layers: vec![(render(&s, &mut text), 0.0, 0.0)],
    });

    // Gear menu: open under the gear button, over the panel.
    let panel = widget_with(
        &DARK,
        &state(WindowMode::Expanded, Some(Hit::Settings), None),
        &vm,
        &text,
    );
    let menu_scene = menu::build(
        &MenuView {
            size_index: 1,
            topmost: true,
        },
        &DARK,
        &text,
        Some(Hit::OpenSettings),
    );
    let gear = panel.hit_rect(Hit::Settings).unwrap();
    // Both scenes carry the same shadow margin, so their right edges line up.
    let mx = panel.width - menu_scene.width;
    let my = gear.bottom() + 6.0 - tg_monitor::ui::scene::shadow_margin();
    shots.push(Shot {
        name: "gear-menu",
        light: false,
        layers: vec![
            (render(&panel, &mut text), 0.0, 0.0),
            (render(&menu_scene, &mut text), mx, my),
        ],
    });

    // Settings: both tabs.
    let mut kiro_found = snap.clone();
    kiro_found.providers[3].installed = false;
    let agents = settings::agent_infos(
        &kiro_found,
        &settings,
        true,
        Some("~\\.local\\bin\\kiro-cli.exe".into()),
    );
    for (name, tab) in [
        ("settings-general", SettingsTab::General),
        ("settings-agents", SettingsTab::Agents),
    ] {
        let v = SettingsView::new(tab, &settings, &snap, agents.clone());
        let s = settings::build(&v, &DARK, &text, None);
        shots.push(Shot {
            name,
            light: false,
            layers: vec![(render(&s, &mut text), 0.0, 0.0)],
        });
    }

    for shot in &shots {
        compose(shot, scale)
            .save_png(out.join(format!("{}.png", shot.name)))
            .unwrap();
    }
    println!("wrote {} screens to {}", shots.len(), out.display());
}
