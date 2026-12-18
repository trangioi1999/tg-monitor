//! The Settings window: General (look, window, refresh) and Agents tabs.

use super::scene::{Align, Canvas, Hit, IconKind, Measure, Rect, Scene, SettingsTab, Weight, shadow_margin};
use super::theme::{Palette, RADIUS, Rgba, SETTINGS_WIDTH};
use crate::core::config::{CollapseTo, FooterMode, SIZES, Settings, ThemePref, size_index};
use crate::core::state::{ProviderId, SetupAction, Snapshot, UsageState};

/// Process scan interval choices, in seconds.
pub const SCAN_CHOICES: [u64; 5] = [1, 2, 3, 5, 10];
/// Usage refresh interval choices, in seconds.
pub const USAGE_CHOICES: [u64; 7] = [60, 120, 300, 600, 900, 1800, 3600];

pub fn scan_label(secs: u64) -> String {
    format!("Every {secs} s")
}

pub fn usage_label(secs: u64) -> String {
    if secs >= 3600 && secs.is_multiple_of(3600) {
        format!("Every {} h", secs / 3600)
    } else {
        format!("Every {} min", (secs / 60).max(1))
    }
}

/// One agent on the Agents tab.
#[derive(Debug, Clone, PartialEq)]
pub struct AgentInfo {
    pub id: ProviderId,
    pub name: &'static str,
    /// Installed, used before, or running on this machine.
    pub found: bool,
    pub status: String,
    /// Green status (connected, signed in).
    pub ok: bool,
    /// Label of the action button, if any (Connect, Disconnect, Sign in, …).
    pub action: Option<&'static str>,
    /// A path worth showing (the Kiro CLI in use), already shortened.
    pub path: Option<String>,
    /// Shown in the widget (not hidden by the user).
    pub shown: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SettingsView {
    pub tab: SettingsTab,
    pub theme: ThemePref,
    pub size_index: usize,
    pub footer: FooterMode,
    pub collapse: CollapseTo,
    pub pill: ProviderId,
    pub pill_name: String,
    pub topmost: bool,
    pub click_through: bool,
    pub login: bool,
    pub scan_secs: u64,
    pub usage_secs: u64,
    pub agents: Vec<AgentInfo>,
}

/// Shortens a path for display: the home folder becomes `~`.
pub fn short_path(path: &std::path::Path, home: Option<&std::path::Path>) -> String {
    if let Some(rest) = home.and_then(|h| path.strip_prefix(h).ok()) {
        let sep = std::path::MAIN_SEPARATOR;
        return format!("~{sep}{}", rest.display());
    }
    path.display().to_string()
}

/// The Agents tab rows, from what the monitor found. `kiro_cli` is the CLI in use.
pub fn agent_infos(
    snapshot: &Snapshot,
    settings: &Settings,
    claude_connected: bool,
    kiro_cli: Option<String>,
) -> Vec<AgentInfo> {
    let mut out: Vec<AgentInfo> = snapshot
        .providers
        .iter()
        .map(|p| {
            let found = p.installed || p.activity.active_sessions > 0;
            let (status, ok, action, path): (String, bool, Option<&'static str>, Option<String>) = if !found {
                ("Not installed".into(), false, None, None)
            } else {
                match p.id {
                    ProviderId::Claude
                        if matches!(&p.usage, UsageState::Available { windows, .. }
                            if windows.iter().any(|w| w.source == crate::core::state::UsageSource::ClaudeAccount)) =>
                    {
                        ("Usage from your Claude account".into(), true, None, None)
                    }
                    ProviderId::Claude if claude_connected => {
                        ("Usage connected".into(), true, Some("Disconnect"), None)
                    }
                    ProviderId::Claude => ("Usage not connected".into(), false, Some("Connect"), None),
                    ProviderId::Kiro => match (p.setup, &p.usage) {
                        (Some(SetupAction::InstallKiroCli), _) => {
                            ("Kiro CLI not installed".into(), false, Some("Get CLI"), None)
                        }
                        (Some(SetupAction::SignInKiro), _) => {
                            ("Not signed in".into(), false, Some("Sign in"), kiro_cli.clone())
                        }
                        (_, UsageState::Available { windows, .. })
                            if windows
                                .iter()
                                .any(|w| w.source == crate::core::state::UsageSource::KiroAccount) =>
                        {
                            ("Credits from your Kiro account".into(), true, None, None)
                        }
                        (_, UsageState::Available { .. }) => (
                            "Signed in · credits from kiro-cli".into(),
                            true,
                            Some("Sign in again"),
                            kiro_cli.clone(),
                        ),
                        (_, UsageState::Unavailable(why)) => {
                            (why.clone(), false, Some("Sign in again"), kiro_cli.clone())
                        }
                        (_, UsageState::NotChecked) => ("Checking credits…".into(), false, None, kiro_cli.clone()),
                    },
                    ProviderId::Antigravity => match &p.usage {
                        UsageState::Available { .. } => ("Quota from the Antigravity app".into(), true, None, None),
                        UsageState::Unavailable(why) => (why.clone(), false, None, None),
                        UsageState::NotChecked => ("Checking quota…".into(), false, None, None),
                    },
                    ProviderId::Codex | ProviderId::Gemini => ("Sessions only, no usage API".into(), false, None, None),
                }
            };
            AgentInfo {
                id: p.id,
                name: match p.id {
                    ProviderId::Claude => "Claude Code",
                    ProviderId::Codex => "Codex CLI",
                    _ => p.display_name,
                },
                found,
                status,
                ok,
                action,
                path,
                shown: !settings.provider(p.id).disabled,
            }
        })
        .collect();
    // Found agents keep the registry order; missing ones go last.
    out.sort_by_key(|a| !a.found);
    out
}

impl SettingsView {
    pub fn new(tab: SettingsTab, settings: &Settings, snapshot: &Snapshot, agents: Vec<AgentInfo>) -> SettingsView {
        let pins = settings.pill_ids();
        let pill = pins.first().copied().unwrap_or(ProviderId::Claude);
        let name = |id: ProviderId| {
            snapshot
                .provider(id)
                .map(|p| p.display_name.to_owned())
                .unwrap_or_else(|| id.key().to_owned())
        };
        // "Claude", "Claude + Kiro", "Claude +2".
        let pill_name = match pins.len() {
            0 | 1 => name(pill),
            2 => format!("{} + {}", name(pins[0]), name(pins[1])),
            n => format!("{} +{}", name(pill), n - 1),
        };
        SettingsView {
            tab,
            theme: settings.theme,
            size_index: size_index(settings.ui_scale),
            footer: settings.footer,
            collapse: settings.collapse_to,
            pill,
            pill_name,
            topmost: settings.always_on_top,
            click_through: settings.click_through,
            login: settings.launch_at_login,
            scan_secs: settings.process_scan_secs,
            usage_secs: settings.usage_refresh_secs,
            agents,
        }
    }
}

enum Control {
    Seg(Vec<(&'static str, Hit)>, usize),
    Select(String, Option<IconKind>, Hit),
    Switch(bool, Hit),
}

struct RowSpec {
    title: &'static str,
    new: bool,
    hint: Option<&'static str>,
    control: Control,
}

const PAD: f32 = 16.0;
const HINT_LH: f32 = 15.5;

fn control_size(c: &Canvas, ctl: &Control) -> (f32, f32) {
    match ctl {
        Control::Seg(opts, sel) => (c.segmented_width(opts, *sel), 28.0),
        Control::Select(v, icon, _) => (c.select_width(v, icon.is_some()), 28.0),
        Control::Switch(..) => (34.0, 20.0),
    }
}

fn row_layout(c: &Canvas, r: &RowSpec, inner_w: f32) -> (f32, Vec<String>, f32) {
    let (cw, ch) = control_size(c, &r.control);
    let text_w = inner_w - 28.0 - cw - 14.0;
    let hint_lines = r
        .hint
        .map(|h| c.m.wrap(h, 11.0, Weight::Regular, text_w))
        .unwrap_or_default();
    let tb = 17.0
        + if hint_lines.is_empty() {
            0.0
        } else {
            2.0 + HINT_LH * hint_lines.len() as f32
        };
    let content = tb.max(ch);
    (20.0 + content, hint_lines, tb)
}

/// A titled group box. Returns the y below it.
fn group_title(c: &mut Canvas, x: f32, y: f32, title: &str) -> f32 {
    let sub = c.pal.sub;
    c.text(x + 4.0, y + 11.0, 11.0, Weight::Semibold, sub, title, Align::Left);
    y + 14.0 + 6.0
}

fn group_box(c: &mut Canvas, rect: Rect) {
    let pal = c.pal;
    c.fill(rect, 10.0, pal.btn);
    c.stroke(rect, 10.0, pal.rule, 1.0);
}

fn setting_rows(c: &mut Canvas, x: f32, w: f32, mut y: f32, rows: &[RowSpec]) -> f32 {
    let layouts: Vec<_> = rows.iter().map(|r| row_layout(c, r, w)).collect();
    let total: f32 = layouts.iter().map(|l| l.0).sum::<f32>() + (rows.len() as f32 - 1.0).max(0.0);
    group_box(c, Rect::new(x, y, w, total));
    for (i, (r, (h, hint_lines, tb))) in rows.iter().zip(layouts).enumerate() {
        if i > 0 {
            c.rule(x + 14.0, x + w - 14.0, y);
            y += 1.0;
        }
        let pal = c.pal;
        let content = h - 20.0;
        let top = y + 10.0 + (content - tb) / 2.0;
        c.text(
            x + 14.0,
            top + 13.0,
            12.5,
            Weight::Regular,
            pal.text,
            r.title,
            Align::Left,
        );
        if r.new {
            let tx = x + 14.0 + c.width(r.title, 12.5, Weight::Regular) + 8.0;
            c.tag(tx, top + 8.5, "NEW", pal.new_bg, pal.new_fg, 9.5);
        }
        for (k, line) in hint_lines.iter().enumerate() {
            c.text(
                x + 14.0,
                top + 19.0 + 11.5 + HINT_LH * k as f32,
                11.0,
                Weight::Regular,
                pal.sub,
                line.clone(),
                Align::Left,
            );
        }
        let cy = y + 10.0 + content / 2.0;
        let right = x + w - 14.0;
        match &r.control {
            Control::Seg(opts, sel) => {
                c.segmented(right, cy, opts, *sel);
            }
            Control::Select(v, icon, hit) => {
                c.select(right, cy, v, *icon, *hit);
            }
            Control::Switch(on, hit) => {
                c.switch(right - 34.0, cy - 10.0, *on, true, Some(*hit));
            }
        }
        y += h;
    }
    y
}

fn agent_height(a: &AgentInfo) -> f32 {
    22.0 + 17.0 + 17.0 + if a.path.is_some() { 17.0 } else { 0.0 }
}

fn agent_rows(c: &mut Canvas, x: f32, w: f32, mut y: f32, agents: &[&AgentInfo]) -> f32 {
    let total: f32 = agents.iter().map(|a| agent_height(a)).sum::<f32>() + (agents.len() as f32 - 1.0).max(0.0);
    group_box(c, Rect::new(x, y, w, total));
    for (i, a) in agents.iter().enumerate() {
        if i > 0 {
            c.rule(x + 14.0, x + w - 14.0, y);
            y += 1.0;
        }
        let pal = c.pal;
        let h = agent_height(a);
        let cy = y + h / 2.0;
        c.icon(
            IconKind::Provider(a.id),
            Rect::new(x + 14.0, cy - 12.0, 24.0, 24.0),
            pal.brand(a.id).accent,
        );
        let right = x + w - 14.0;
        let sw = c.switch(
            right - 34.0,
            cy - 10.0,
            a.shown && a.found,
            a.found,
            a.found.then_some(Hit::AgentShow(a.id)),
        );
        let mut text_right = sw.x - 12.0;
        if let Some(label) = a.action {
            let b = c.text_button(sw.x - 12.0, cy - 14.0, label, None, false, Hit::AgentAction(a.id));
            text_right = b.x - 10.0;
        }
        let tx = x + 14.0 + 24.0 + 12.0;
        let top = y + 11.0;
        c.text_fit(
            tx,
            top + 13.0,
            12.5,
            Weight::Semibold,
            pal.text,
            a.name,
            text_right - tx,
        );
        let (dot, color): (Rgba, Rgba) = if a.ok {
            (pal.green_dot, pal.sub)
        } else {
            (pal.idle, pal.sub)
        };
        c.dot(tx + 3.0, top + 27.0, 3.0, dot);
        c.text_fit(
            tx + 11.0,
            top + 31.0,
            11.0,
            Weight::Regular,
            color,
            a.status.clone(),
            text_right - tx - 11.0,
        );
        if let Some(path) = &a.path {
            c.text_fit(
                tx,
                top + 47.0,
                10.5,
                Weight::Mono,
                pal.faint,
                path.clone(),
                text_right - tx,
            );
        }
        y += h;
    }
    y
}

fn general(c: &mut Canvas, v: &SettingsView, x: f32, w: f32, y: f32) -> f32 {
    let look = [
        RowSpec {
            title: "Theme",
            new: true,
            hint: Some(if cfg!(target_os = "macos") {
                "Auto follows macOS."
            } else {
                "Auto follows Windows or macOS."
            }),
            control: Control::Seg(
                vec![
                    ("Auto", Hit::Theme(ThemePref::Auto)),
                    ("Dark", Hit::Theme(ThemePref::Dark)),
                    ("Light", Hit::Theme(ThemePref::Light)),
                ],
                match v.theme {
                    ThemePref::Auto => 0,
                    ThemePref::Dark => 1,
                    ThemePref::Light => 2,
                },
            ),
        },
        RowSpec {
            title: "Size",
            new: false,
            hint: None,
            control: Control::Seg(
                SIZES
                    .iter()
                    .enumerate()
                    .map(|(i, (l, _))| (*l, Hit::Size(i as u8)))
                    .collect(),
                v.size_index,
            ),
        },
        RowSpec {
            title: "Bottom bar shows",
            new: true,
            hint: Some("Whole machine CPU and RAM, or only this app's own use."),
            control: Control::Seg(
                vec![
                    ("This PC", Hit::Footer(FooterMode::Machine)),
                    ("TG Monitor", Hit::Footer(FooterMode::App)),
                ],
                match v.footer {
                    FooterMode::Machine => 0,
                    FooterMode::App => 1,
                },
            ),
        },
        RowSpec {
            title: "Pill shows",
            new: false,
            hint: Some("Agents whose % appears when collapsed. Pick several."),
            control: Control::Select(v.pill_name.clone(), Some(IconKind::Provider(v.pill)), Hit::PillProvider),
        },
    ];
    let mut window = Vec::new();
    if cfg!(target_os = "macos") {
        window.push(RowSpec {
            title: "When collapsed",
            new: true,
            hint: Some("The menu bar shows the pinned agents' %. Click it to open the panel."),
            control: Control::Seg(
                vec![
                    ("Menu bar", Hit::CollapseTo(CollapseTo::MenuBar)),
                    ("Floating pill", Hit::CollapseTo(CollapseTo::Pill)),
                ],
                match v.collapse {
                    CollapseTo::MenuBar => 0,
                    CollapseTo::Pill => 1,
                },
            ),
        });
    }
    window.extend([
        RowSpec {
            title: "Always on top",
            new: false,
            hint: None,
            control: Control::Switch(v.topmost, Hit::ToggleTopmost),
        },
        RowSpec {
            title: "Click-through",
            new: false,
            hint: Some(if cfg!(target_os = "macos") {
                "Clicks go to the app behind. Turn it off from the menu bar icon."
            } else {
                "Clicks go to the app behind. Turn it off from the tray icon."
            }),
            control: Control::Switch(v.click_through, Hit::ToggleClickThrough),
        },
        RowSpec {
            title: if cfg!(target_os = "macos") {
                "Launch at login"
            } else {
                "Start with Windows"
            },
            new: false,
            hint: None,
            control: Control::Switch(v.login, Hit::ToggleLaunchAtLogin),
        },
    ]);
    let refresh = [
        RowSpec {
            title: "Look for running agents",
            new: false,
            hint: None,
            control: Control::Select(scan_label(v.scan_secs), None, Hit::ScanInterval),
        },
        RowSpec {
            title: "Update usage",
            new: false,
            hint: Some("Kiro credits come from kiro-cli. Claude updates on each reply."),
            control: Control::Select(usage_label(v.usage_secs), None, Hit::UsageInterval),
        },
    ];
    let mut y = group_title(c, x, y, "LOOK");
    y = setting_rows(c, x, w, y, &look) + 16.0;
    y = group_title(c, x, y, "WINDOW");
    y = setting_rows(c, x, w, y, &window) + 16.0;
    y = group_title(c, x, y, "REFRESH");
    setting_rows(c, x, w, y, &refresh)
}

fn agents(c: &mut Canvas, v: &SettingsView, x: f32, w: f32, y: f32) -> f32 {
    let found: Vec<&AgentInfo> = v.agents.iter().filter(|a| a.found).collect();
    let missing: Vec<&AgentInfo> = v.agents.iter().filter(|a| !a.found).collect();
    let mut y = group_title(c, x, y, "FOUND ON THIS MACHINE");
    if found.is_empty() {
        group_box(c, Rect::new(x, y, w, 44.0));
        let sub = c.pal.sub;
        c.text(
            x + 14.0,
            y + 26.0,
            12.0,
            Weight::Regular,
            sub,
            "No AI coding agents found yet.",
            Align::Left,
        );
        y += 44.0;
    } else {
        y = agent_rows(c, x, w, y, &found);
    }
    if !missing.is_empty() {
        y = group_title(c, x, y + 16.0, "NOT FOUND");
        y = agent_rows(c, x, w, y, &missing);
    }
    let sub = c.pal.sub;
    let note = "The switch hides an agent from the widget. Nothing on that agent is changed. Agents not found are hidden until they are installed.";
    let lines = c.m.wrap(note, 11.0, Weight::Regular, w - 8.0);
    y += 16.0;
    for (i, line) in lines.iter().enumerate() {
        c.text(
            x + 4.0,
            y + 12.0 + 16.5 * i as f32,
            11.0,
            Weight::Regular,
            sub,
            line.clone(),
            Align::Left,
        );
    }
    y + 16.5 * lines.len() as f32
}

pub fn build(v: &SettingsView, pal: &Palette, m: &dyn Measure, hover: Option<Hit>) -> Scene {
    let mg = shadow_margin();
    let w = SETTINGS_WIDTH;
    let (x0, y0) = (mg, mg);
    let mut c = Canvas::new(pal, m, hover);

    // Title bar and tabs
    c.icon(IconKind::AppLogo, Rect::new(x0 + PAD, y0 + 16.0, 16.0, 16.0), pal.text);
    c.text(
        x0 + PAD + 24.0,
        y0 + 28.6,
        13.0,
        Weight::Semibold,
        pal.text,
        "Settings",
        Align::Left,
    );
    c.icon_button(
        Rect::new(x0 + w - 10.0 - 28.0, y0 + 10.0, 28.0, 28.0),
        IconKind::Close,
        13.0,
        pal.gear,
        false,
        Hit::Close,
    );
    let tabs_top = y0 + 38.0;
    let mut tx = x0 + PAD;
    for (label, tab) in [("General", SettingsTab::General), ("Agents", SettingsTab::Agents)] {
        let on = v.tab == tab;
        let weight = if on { Weight::Semibold } else { Weight::Regular };
        let tw = c.width(label, 12.5, weight) + 8.0;
        let color = if on { pal.text } else { pal.sub };
        c.text(tx + 4.0, tabs_top + 22.5, 12.5, weight, color, label, Align::Left);
        if on {
            c.fill(Rect::new(tx, tabs_top + 34.0, tw, 2.0), 1.0, pal.blue);
        }
        c.hit(Rect::new(tx, tabs_top, tw, 36.0), Hit::Tab(tab));
        tx += tw + 18.0;
    }
    c.rule(x0, x0 + w, tabs_top + 36.0);

    let x = x0 + PAD;
    let iw = w - 2.0 * PAD;
    let y = tabs_top + 37.0 + PAD;
    let bottom = match v.tab {
        SettingsTab::General => general(&mut c, v, x, iw, y),
        SettingsTab::Agents => agents(&mut c, v, x, iw, y),
    } + PAD;

    let h = bottom - y0;
    let mut frame = Canvas::new(pal, m, hover);
    frame.panel(Rect::new(x0, y0, w, h), RADIUS);
    frame.items.append(&mut c.items);
    frame.hits = c.hits;
    frame.finish(w + 2.0 * mg, h + 2.0 * mg)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::scene::ApproxMeasure;
    use crate::ui::theme::DARK;

    fn view(tab: SettingsTab) -> SettingsView {
        let agent = |id, name, found| AgentInfo {
            id,
            name,
            found,
            status: if found {
                "Usage connected".into()
            } else {
                "Not installed".into()
            },
            ok: found,
            action: found.then_some("Disconnect"),
            path: None,
            shown: true,
        };
        SettingsView {
            tab,
            theme: ThemePref::Auto,
            size_index: 1,
            footer: FooterMode::Machine,
            collapse: CollapseTo::MenuBar,
            pill: ProviderId::Claude,
            pill_name: "Claude".into(),
            topmost: true,
            click_through: false,
            login: true,
            scan_secs: 3,
            usage_secs: 300,
            agents: vec![
                agent(ProviderId::Claude, "Claude Code", true),
                agent(ProviderId::Gemini, "Gemini CLI", false),
            ],
        }
    }

    fn assert_clickable(s: &Scene, hit: Hit) {
        let r = s.hit_rect(hit).unwrap_or_else(|| panic!("{hit:?} missing"));
        let (cx, cy) = r.center();
        assert_eq!(s.hit_test(cx, cy), Some(hit));
    }

    #[test]
    fn general_tab_controls() {
        let s = build(&view(SettingsTab::General), &DARK, &ApproxMeasure, None);
        for hit in [
            Hit::Close,
            Hit::Tab(SettingsTab::Agents),
            Hit::Theme(ThemePref::Light),
            Hit::Size(2),
            Hit::Footer(FooterMode::App),
            Hit::PillProvider,
            Hit::ToggleTopmost,
            Hit::ToggleClickThrough,
            Hit::ToggleLaunchAtLogin,
            Hit::ScanInterval,
            Hit::UsageInterval,
        ] {
            assert_clickable(&s, hit);
        }
        assert!(s.texts().any(|t| t == "Every 5 min"));
        assert!(s.height < 820.0, "height {}", s.height);
    }

    #[test]
    fn agents_tab_lists_found_and_missing() {
        let s = build(&view(SettingsTab::Agents), &DARK, &ApproxMeasure, None);
        assert_clickable(&s, Hit::AgentAction(ProviderId::Claude));
        assert_clickable(&s, Hit::AgentShow(ProviderId::Claude));
        assert!(
            s.hit_rect(Hit::AgentShow(ProviderId::Gemini)).is_none(),
            "not found: no switch"
        );
        assert!(s.texts().any(|t| t == "NOT FOUND"));
    }

    #[test]
    fn agents_from_snapshot() {
        use crate::core::state::{Activity, ProviderStatus};
        let mk = |id, name, installed, setup, usage| ProviderStatus {
            id,
            display_name: name,
            activity: Activity { active_sessions: 0 },
            sessions: Vec::new(),
            usage,
            installed,
            setup,
            last_updated: None,
        };
        let snap = Snapshot::empty(vec![
            mk(ProviderId::Claude, "Claude", true, None, UsageState::NotChecked),
            mk(
                ProviderId::Kiro,
                "Kiro",
                true,
                Some(SetupAction::SignInKiro),
                UsageState::Unavailable("x".into()),
            ),
            mk(ProviderId::Codex, "Codex", true, None, UsageState::NotChecked),
            mk(ProviderId::Gemini, "Gemini CLI", false, None, UsageState::NotChecked),
        ]);
        let mut settings = Settings::default();
        settings.codex.disabled = true;
        let a = agent_infos(&snap, &settings, false, Some("~/bin/kiro-cli".into()));
        assert_eq!(a[0].name, "Claude Code");
        assert_eq!(
            (a[0].status.as_str(), a[0].action),
            ("Usage not connected", Some("Connect"))
        );
        assert_eq!((a[1].status.as_str(), a[1].action), ("Not signed in", Some("Sign in")));
        assert_eq!(a[1].path.as_deref(), Some("~/bin/kiro-cli"));
        assert_eq!(a[2].name, "Codex CLI");
        assert!(!a[2].shown, "hidden by the user");
        assert!(!a[3].found && a[3].status == "Not installed");
        let connected = agent_infos(&snap, &settings, true, None);
        assert!(connected[0].ok && connected[0].action == Some("Disconnect"));
    }

    #[test]
    fn short_paths_use_tilde() {
        let home = std::path::Path::new("/home/me");
        let p = home.join("bin").join("kiro-cli");
        assert_eq!(
            short_path(&p, Some(home)),
            format!("~{}bin{}kiro-cli", std::path::MAIN_SEPARATOR, std::path::MAIN_SEPARATOR)
        );
        assert_eq!(short_path(std::path::Path::new("/opt/x"), Some(home)), "/opt/x");
    }

    #[test]
    fn interval_labels() {
        assert_eq!(scan_label(2), "Every 2 s");
        assert_eq!(usage_label(300), "Every 5 min");
        assert_eq!(usage_label(3600), "Every 1 h");
    }
}
