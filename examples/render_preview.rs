//! Renders both widget modes to PNG with the shared renderer. It needs no window
//! and runs on any OS, which makes it useful for visual review in CI.
//!
//! The data below is a hard-coded DEMO FIXTURE for the screenshot only. It is
//! not part of the application binary.
//!
//! Usage: `cargo run --example render_preview -- <out_dir> [scale]`

use std::time::{Duration, SystemTime};

use ai_monitor::core::config::{Settings, WindowMode};
use ai_monitor::core::state::*;
use ai_monitor::ui::{renderer::Renderer, scene, text::TextEngine, view::ViewModel};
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
        usage,
        installed: true,
        setup: None,
        last_updated: Some(now),
    };
    Snapshot {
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
        taken_at: now,
        scan_duration: Duration::ZERO,
    }
}

fn backdrop(w: u32, h: u32) -> Pixmap {
    let mut pm = Pixmap::new(w, h).unwrap();
    for (i, px) in pm.pixels_mut().iter_mut().enumerate() {
        let (x, y) = ((i as u32 % w) as f32 / w as f32, (i as u32 / w) as f32 / h as f32);
        let r = (70.0 + 120.0 * x) as u8;
        let g = (110.0 + 60.0 * y) as u8;
        let b = (200.0 + 50.0 * (1.0 - x)) as u8;
        *px = tiny_skia::ColorU8::from_rgba(r, g, b, 255).premultiply();
    }
    pm
}

fn main() {
    let mut args = std::env::args().skip(1);
    let out = std::path::PathBuf::from(args.next().unwrap_or_else(|| ".".into()));
    let scale: f32 = args.next().and_then(|s| s.parse().ok()).unwrap_or(2.0);
    std::fs::create_dir_all(&out).unwrap();
    let (reg, semi) = ai_monitor::platform::system::font_specs();
    let mut text = TextEngine::load(&reg, &semi);
    let now = SystemTime::now();
    let settings = Settings::default();
    let vm = ViewModel::build(&demo_snapshot(now), &settings, now, 0);
    let mut renderer = Renderer::new();
    let s_exp = scene::build(WindowMode::Expanded, &vm, Some(scene::Hit::Settings), &text);
    let exp = renderer.render(&s_exp, scale, &mut text).clone();
    let s_comp = scene::build(WindowMode::Compact, &vm, None, &text);
    let comp = renderer.render(&s_comp, scale, &mut text).clone();

    // Second panel: first run, before Claude and Kiro are connected.
    let mut first_run = demo_snapshot(now);
    first_run.providers[0].usage = UsageState::Unavailable("Not connected. Click Connect.".into());
    first_run.providers[0].setup = Some(SetupAction::ConnectClaude);
    first_run.providers[1].usage = UsageState::Unavailable("Not signed in to Kiro CLI.".into());
    first_run.providers[1].setup = Some(SetupAction::SignInKiro);
    first_run.providers[3].installed = false;
    let vm2 = ViewModel::build(&first_run, &settings, now, 0);
    let s_setup = scene::build(
        WindowMode::Expanded,
        &vm2,
        Some(scene::Hit::Setup(ProviderId::Claude)),
        &text,
    );
    let setup = renderer.render(&s_setup, scale, &mut text).clone();

    let pad = (40.0 * scale) as i32;
    let w = exp.width() + setup.width() + comp.width() + 4 * pad as u32;
    let h = exp.height().max(setup.height()) + 2 * pad as u32;
    let mut canvas = backdrop(w, h);
    canvas.draw_pixmap(
        pad,
        pad,
        exp.as_ref(),
        &PixmapPaint::default(),
        Transform::identity(),
        None,
    );
    canvas.draw_pixmap(
        2 * pad + exp.width() as i32,
        pad,
        setup.as_ref(),
        &PixmapPaint::default(),
        Transform::identity(),
        None,
    );
    canvas.draw_pixmap(
        3 * pad + (exp.width() + setup.width()) as i32,
        pad,
        comp.as_ref(),
        &PixmapPaint::default(),
        Transform::identity(),
        None,
    );
    canvas.save_png(out.join("preview.png")).unwrap();
    exp.save_png(out.join("expanded.png")).unwrap();
    comp.save_png(out.join("compact.png")).unwrap();
    setup.save_png(out.join("setup.png")).unwrap();
    println!("wrote {}", out.display());
}
