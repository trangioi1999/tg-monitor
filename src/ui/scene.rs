//! Layout: turns a view model into a display list plus hit regions, in logical pixels.
//! It is pure and deterministic, so layout and hit-testing are unit-tested without a window.

use super::theme::{self, Rgba};
use super::view::{RowStatus, RowView, ViewModel};
use crate::core::config::WindowMode;
use crate::core::state::ProviderId;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Rect {
        Rect { x, y, w, h }
    }
    pub fn contains(&self, px: f32, py: f32) -> bool {
        px >= self.x && py >= self.y && px < self.x + self.w && py < self.y + self.h
    }
    pub fn center(&self) -> (f32, f32) {
        (self.x + self.w / 2.0, self.y + self.h / 2.0)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Weight {
    Regular,
    Semibold,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Align {
    Left,
    Right,
    Center,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IconKind {
    AppLogo,
    Provider(ProviderId),
    Gear,
    Minus,
    ChevronDown,
    Chip,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Item {
    Fill {
        rect: Rect,
        radius: f32,
        color: Rgba,
    },
    Stroke {
        rect: Rect,
        radius: f32,
        color: Rgba,
        width: f32,
    },
    Line {
        x0: f32,
        y0: f32,
        x1: f32,
        y1: f32,
        width: f32,
        color: Rgba,
    },
    Dot {
        cx: f32,
        cy: f32,
        r: f32,
        color: Rgba,
    },
    Text {
        x: f32,
        baseline: f32,
        size: f32,
        weight: Weight,
        color: Rgba,
        text: String,
        align: Align,
        max_width: Option<f32>,
    },
    Icon {
        kind: IconKind,
        rect: Rect,
        color: Rgba,
    },
}

/// Interactive regions. Anything else in the window is a drag handle.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hit {
    Settings,
    Minimize,
    Expand,
    /// The setup button on a provider's row (Connect, Sign in, …).
    Setup(ProviderId),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Scene {
    pub width: f32,
    pub height: f32,
    pub items: Vec<Item>,
    pub hits: Vec<(Rect, Hit)>,
}

impl Scene {
    pub fn hit_test(&self, x: f32, y: f32) -> Option<Hit> {
        self.hits.iter().find(|(r, _)| r.contains(x, y)).map(|(_, h)| *h)
    }
}

pub fn accent_of(id: ProviderId) -> Rgba {
    match id {
        ProviderId::Claude => theme::CLAUDE,
        ProviderId::Kiro => theme::KIRO,
        ProviderId::Codex => theme::CODEX,
        ProviderId::Gemini => theme::GEMINI,
    }
}

fn text(x: f32, baseline: f32, size: f32, weight: Weight, color: Rgba, s: impl Into<String>, align: Align) -> Item {
    Item::Text {
        x,
        baseline,
        size,
        weight,
        color,
        text: s.into(),
        align,
        max_width: None,
    }
}

fn button(
    items: &mut Vec<Item>,
    hits: &mut Vec<(Rect, Hit)>,
    rect: Rect,
    icon: IconKind,
    hit: Hit,
    hover: Option<Hit>,
) {
    if hover == Some(hit) {
        let (cx, cy) = rect.center();
        items.push(Item::Dot {
            cx,
            cy,
            r: rect.w / 2.0,
            color: theme::HOVER,
        });
    }
    let pad = rect.w * 0.22;
    items.push(Item::Icon {
        kind: icon,
        rect: Rect::new(rect.x + pad, rect.y + pad, rect.w - 2.0 * pad, rect.h - 2.0 * pad),
        color: theme::TEXT,
    });
    hits.push((rect, hit));
}

fn bar(items: &mut Vec<Item>, rect: Rect, fraction: f32, color: Rgba) {
    let r = rect.h / 2.0;
    items.push(Item::Fill {
        rect,
        radius: r,
        color: theme::TRACK,
    });
    if fraction > 0.0 {
        let w = (rect.w * fraction).max(rect.h);
        items.push(Item::Fill {
            rect: Rect { w, ..rect },
            radius: r,
            color,
        });
    }
}

/// Text width in logical pixels. Layout measures text so that it adapts to
/// whichever system font is in use (Segoe UI, SF Pro, Helvetica, …).
pub trait Measure {
    fn width(&self, text: &str, size: f32, weight: Weight) -> f32;
}

/// A font-independent estimate, used in tests and when no font could be loaded.
pub struct ApproxMeasure;

impl Measure for ApproxMeasure {
    fn width(&self, text: &str, size: f32, weight: Weight) -> f32 {
        let k = if weight == Weight::Semibold { 0.6 } else { 0.56 };
        text.chars().count() as f32 * size * k
    }
}

pub fn build(mode: WindowMode, vm: &ViewModel, hover: Option<Hit>, m: &dyn Measure) -> Scene {
    match mode {
        WindowMode::Expanded => build_expanded(vm, hover, m),
        WindowMode::Compact => build_compact(vm, hover, m),
    }
}

const PAD: f32 = 12.0;
/// Left edge of row text, right of the provider logo.
const TEXT_X: f32 = 44.0;

fn divider(items: &mut Vec<Item>, w: f32, y: f32) {
    items.push(Item::Line {
        x0: PAD,
        y0: y,
        x1: w - PAD,
        y1: y,
        width: 1.0,
        color: theme::DIVIDER,
    });
}

/// A pill-shaped text button (a row's setup action). Returns its rectangle.
#[allow(clippy::too_many_arguments)]
fn chip_button(
    items: &mut Vec<Item>,
    hits: &mut Vec<(Rect, Hit)>,
    right: f32,
    y: f32,
    label: &str,
    accent: Rgba,
    hit: Hit,
    hover: Option<Hit>,
    m: &dyn Measure,
) {
    let size = 10.5;
    let w = m.width(label, size, Weight::Semibold) + 20.0;
    let rect = Rect::new(right - w, y, w, 20.0);
    let alpha = if hover == Some(hit) { 120 } else { 70 };
    items.push(Item::Fill {
        rect,
        radius: 10.0,
        color: accent.with_alpha(alpha),
    });
    items.push(text(
        rect.x + w / 2.0,
        y + 14.0,
        size,
        Weight::Semibold,
        theme::TEXT,
        label,
        Align::Center,
    ));
    hits.push((rect, hit));
}

fn row_items(
    items: &mut Vec<Item>,
    hits: &mut Vec<(Rect, Hit)>,
    row: &RowView,
    w: f32,
    mut y: f32,
    hover: Option<Hit>,
    m: &dyn Measure,
) -> f32 {
    let accent = accent_of(row.id);
    items.push(Item::Icon {
        kind: IconKind::Provider(row.id),
        rect: Rect::new(PAD, y + 9.0, 22.0, 22.0),
        color: accent,
    });
    let right_w = match row.setup {
        Some(_) => 80.0,
        None => {
            m.width(&row.headline, 14.0, Weight::Semibold)
                .max(m.width(&row.caption, 9.5, Weight::Regular))
                + 8.0
        }
    };
    items.push(Item::Text {
        x: TEXT_X,
        baseline: y + 19.0,
        size: 12.5,
        weight: Weight::Semibold,
        color: theme::TEXT,
        text: row.name.clone(),
        align: Align::Left,
        max_width: Some(w - TEXT_X - PAD - right_w),
    });
    let (dot, status) = match row.status {
        RowStatus::Running(1) => (theme::ACTIVE, "Running · 1 session".to_string()),
        RowStatus::Running(n) => (theme::ACTIVE, format!("Running · {n} sessions")),
        RowStatus::Idle => (theme::IDLE, "Idle".to_string()),
    };
    items.push(Item::Dot {
        cx: TEXT_X + 2.5,
        cy: y + 29.5,
        r: 2.5,
        color: dot,
    });
    items.push(text(
        TEXT_X + 9.0,
        y + 33.0,
        10.5,
        Weight::Regular,
        if dot == theme::ACTIVE {
            theme::ACTIVE
        } else {
            theme::TEXT_DIM
        },
        status,
        Align::Left,
    ));
    match row.setup {
        Some(action) => chip_button(
            items,
            hits,
            w - PAD,
            y + 11.0,
            action.label(),
            accent,
            Hit::Setup(row.id),
            hover,
            m,
        ),
        None => {
            let headline_color = if row.headline == "—" {
                theme::TEXT_DIM
            } else {
                theme::TEXT
            };
            items.push(text(
                w - PAD,
                y + 20.0,
                14.0,
                Weight::Semibold,
                headline_color,
                row.headline.clone(),
                Align::Right,
            ));
            items.push(text(
                w - PAD,
                y + 33.0,
                9.5,
                Weight::Regular,
                theme::TEXT_DIM,
                row.caption.clone(),
                Align::Right,
            ));
        }
    }
    y += 40.0;

    let single = row.bars.len() == 1;
    let label_w = row
        .bars
        .iter()
        .map(|b| m.width(&b.label, 10.0, Weight::Regular))
        .fold(0.0, f32::max)
        + 8.0;
    let value_w = row
        .bars
        .iter()
        .map(|b| m.width(&b.value, 10.0, Weight::Regular))
        .fold(0.0, f32::max)
        + 8.0;
    for b in &row.bars {
        let color = theme::bar_color(accent, b.percentage);
        if single {
            bar(
                items,
                Rect::new(TEXT_X, y + 2.0, w - TEXT_X - PAD, 4.0),
                b.fraction,
                color,
            );
            y += 10.0;
        } else {
            items.push(text(
                TEXT_X,
                y + 9.0,
                10.0,
                Weight::Regular,
                theme::TEXT_DIM,
                b.label.clone(),
                Align::Left,
            ));
            let bx = TEXT_X + label_w;
            bar(
                items,
                Rect::new(bx, y + 4.5, (w - PAD - value_w - bx).max(20.0), 4.0),
                b.fraction,
                color,
            );
            items.push(text(
                w - PAD,
                y + 9.0,
                10.0,
                Weight::Regular,
                theme::TEXT,
                b.value.clone(),
                Align::Right,
            ));
            y += 14.0;
        }
    }
    if let Some(note) = &row.note {
        items.push(Item::Text {
            x: TEXT_X,
            baseline: y + 9.0,
            size: 9.5,
            weight: Weight::Regular,
            color: theme::TEXT_FAINT,
            text: note.clone(),
            align: Align::Left,
            max_width: Some(w - TEXT_X - PAD),
        });
        y += 13.0;
    }
    y + 6.0
}

fn build_expanded(vm: &ViewModel, hover: Option<Hit>, m: &dyn Measure) -> Scene {
    let w = theme::EXPANDED_WIDTH;
    let mut items = Vec::with_capacity(64);
    let mut hits = Vec::with_capacity(6);

    // Header
    items.push(Item::Icon {
        kind: IconKind::AppLogo,
        rect: Rect::new(PAD, 11.0, 14.0, 14.0),
        color: theme::LOGO,
    });
    items.push(text(
        32.0,
        23.0,
        12.5,
        Weight::Semibold,
        theme::TEXT,
        "AI Monitor",
        Align::Left,
    ));
    let active_color = if vm.active_total > 0 {
        theme::ACTIVE
    } else {
        theme::IDLE
    };
    let ax = 32.0 + m.width("AI Monitor", 12.5, Weight::Semibold) + 10.0;
    items.push(Item::Dot {
        cx: ax + 3.0,
        cy: 19.0,
        r: 3.0,
        color: active_color,
    });
    items.push(Item::Text {
        x: ax + 10.0,
        baseline: 22.5,
        size: 10.5,
        weight: Weight::Semibold,
        color: active_color,
        text: format!("{} active", vm.active_total),
        align: Align::Left,
        max_width: Some((w - 64.0 - ax - 10.0).max(0.0)),
    });
    button(
        &mut items,
        &mut hits,
        Rect::new(w - 58.0, 7.0, 22.0, 22.0),
        IconKind::Gear,
        Hit::Settings,
        hover,
    );
    button(
        &mut items,
        &mut hits,
        Rect::new(w - 32.0, 7.0, 22.0, 22.0),
        IconKind::Minus,
        Hit::Minimize,
        hover,
    );
    let mut y = 36.0;
    divider(&mut items, w, y);

    // Provider rows: only tools found on this machine.
    for (i, row) in vm.rows.iter().enumerate() {
        if i > 0 {
            divider(&mut items, w, y);
        }
        y = row_items(&mut items, &mut hits, row, w, y, hover, m);
    }

    // Installed tools that are idle and have no usage source.
    if let Some(group) = &vm.idle_group {
        if !vm.rows.is_empty() {
            divider(&mut items, w, y);
        }
        for (k, id) in group.ids.iter().take(2).enumerate() {
            let off = k as f32 * 8.0;
            items.push(Item::Icon {
                kind: IconKind::Provider(*id),
                rect: Rect::new(PAD + off, y + 9.0 + off * 0.5, 16.0, 16.0),
                color: accent_of(*id),
            });
        }
        items.push(Item::Text {
            x: TEXT_X,
            baseline: y + 17.0,
            size: 11.5,
            weight: Weight::Regular,
            color: theme::TEXT,
            text: group.names.clone(),
            align: Align::Left,
            max_width: Some(w - TEXT_X - PAD),
        });
        items.push(Item::Dot {
            cx: TEXT_X + 2.5,
            cy: y + 26.5,
            r: 2.5,
            color: theme::IDLE,
        });
        items.push(text(
            TEXT_X + 9.0,
            y + 30.0,
            10.5,
            Weight::Regular,
            theme::TEXT_DIM,
            "Idle",
            Align::Left,
        ));
        y += 38.0;
    }

    if vm.rows.is_empty() && vm.idle_group.is_none() {
        items.push(text(
            w / 2.0,
            y + 21.0,
            11.0,
            Weight::Regular,
            theme::TEXT_DIM,
            "No AI coding agents found on this machine",
            Align::Center,
        ));
        y += 34.0;
    }

    // Footer: this app's own resource use, and the last usage sync.
    divider(&mut items, w, y);
    let fy = y + 17.0;
    let mut x = PAD;
    items.push(Item::Icon {
        kind: IconKind::Chip,
        rect: Rect::new(x, y + 7.5, 11.0, 11.0),
        color: theme::TEXT_DIM,
    });
    x += 15.0;
    // Labelled as the app's own figures, so they are not read as whole-machine numbers.
    items.push(text(x, fy, 10.0, Weight::Semibold, theme::TEXT_DIM, "App", Align::Left));
    x += m.width("App", 10.0, Weight::Semibold) + 8.0;
    for (label, value) in [("RAM", &vm.memory), ("CPU", &vm.cpu)] {
        items.push(text(
            x,
            fy,
            10.0,
            Weight::Regular,
            theme::TEXT_FAINT,
            label,
            Align::Left,
        ));
        x += m.width(label, 10.0, Weight::Regular) + 4.0;
        items.push(text(
            x,
            fy,
            10.0,
            Weight::Semibold,
            theme::TEXT,
            value.clone(),
            Align::Left,
        ));
        x += m.width(value, 10.0, Weight::Semibold) + 10.0;
    }
    // The last usage sync time is in the tooltip; the footer stays uncluttered.
    y += 26.0;

    let mut all = Vec::with_capacity(items.len() + 2);
    let frame = Rect::new(0.0, 0.0, w, y);
    all.push(Item::Fill {
        rect: frame,
        radius: theme::RADIUS,
        color: theme::BACKGROUND,
    });
    all.push(Item::Stroke {
        rect: frame,
        radius: theme::RADIUS,
        color: theme::BORDER,
        width: 1.0,
    });
    all.extend(items);
    Scene {
        width: w,
        height: y,
        items: all,
        hits,
    }
}

fn build_compact(vm: &ViewModel, hover: Option<Hit>, m: &dyn Measure) -> Scene {
    let h = theme::COMPACT_HEIGHT;
    let c = &vm.compact;
    let mut items = Vec::with_capacity(12);
    items.push(Item::Icon {
        kind: IconKind::Provider(c.provider),
        rect: Rect::new(8.0, 7.0, 18.0, 18.0),
        color: accent_of(c.provider),
    });
    let mut x = 33.0;
    let active_color = if c.active > 0 { theme::ACTIVE } else { theme::IDLE };
    items.push(Item::Dot {
        cx: x + 3.0,
        cy: 16.0,
        r: 3.0,
        color: active_color,
    });
    x += 9.0;
    let count = c.active.to_string();
    items.push(text(
        x,
        20.5,
        12.0,
        Weight::Semibold,
        active_color,
        count.clone(),
        Align::Left,
    ));
    x += m.width(&count, 12.0, Weight::Semibold) + 8.0;
    items.push(Item::Line {
        x0: x,
        y0: 9.0,
        x1: x,
        y1: 23.0,
        width: 1.0,
        color: theme::DIVIDER,
    });
    x += 8.0;
    let pct = c.percentage.clone().unwrap_or_else(|| "—".into());
    let pw = m.width(&pct, 12.0, Weight::Semibold).max(22.0);
    let baseline = if c.fraction.is_some() { 18.5 } else { 20.5 };
    items.push(text(x, baseline, 12.0, Weight::Semibold, theme::TEXT, pct, Align::Left));
    if let Some(f) = c.fraction {
        bar(
            &mut items,
            Rect::new(x, 22.0, pw, 2.5),
            f,
            theme::bar_color(accent_of(c.provider), c.bar_percentage),
        );
    }
    x += pw + 2.0;
    let mut hits = Vec::new();
    button(
        &mut items,
        &mut hits,
        Rect::new(x, 6.0, 20.0, 20.0),
        IconKind::ChevronDown,
        Hit::Expand,
        hover,
    );
    let w = (x + 20.0 + 6.0).max(theme::COMPACT_MIN_WIDTH);
    let frame = Rect::new(0.0, 0.0, w, h);
    let mut all = Vec::with_capacity(items.len() + 2);
    all.push(Item::Fill {
        rect: frame,
        radius: h / 2.0,
        color: theme::BACKGROUND,
    });
    all.push(Item::Stroke {
        rect: frame,
        radius: h / 2.0,
        color: theme::BORDER,
        width: 1.0,
    });
    all.extend(items);
    Scene {
        width: w,
        height: h,
        items: all,
        hits,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::config::Settings;
    use crate::core::state::{Activity, ProviderStatus, Snapshot, UsageState};

    fn vm() -> ViewModel {
        let mk = |id, name, n| ProviderStatus {
            id,
            display_name: name,
            activity: Activity { active_sessions: n },
            usage: UsageState::Unavailable("n/a".into()),
            installed: true,
            setup: None,
            last_updated: None,
        };
        let snap = Snapshot::empty(vec![
            mk(ProviderId::Claude, "Claude", 2),
            mk(ProviderId::Kiro, "Kiro", 0),
            mk(ProviderId::Codex, "Codex", 0),
            mk(ProviderId::Gemini, "Gemini CLI", 0),
        ]);
        ViewModel::build(&snap, &Settings::default(), std::time::SystemTime::now(), 0)
    }

    #[test]
    fn expanded_hit_regions() {
        let s = build(WindowMode::Expanded, &vm(), None, &ApproxMeasure);
        assert_eq!(s.width, theme::EXPANDED_WIDTH);
        assert!(s.height > 120.0 && s.height < 320.0, "height {}", s.height);
        assert_eq!(s.hit_test(s.width - 21.0, 18.0), Some(Hit::Minimize));
        assert_eq!(s.hit_test(s.width - 47.0, 18.0), Some(Hit::Settings));
        assert_eq!(s.hit_test(s.width - 6.0, 18.0), None, "no close button");
        assert_eq!(s.hit_test(100.0, 18.0), None, "title area drags");
        assert_eq!(s.hit_test(200.0, s.height - 10.0), None);
    }

    #[test]
    fn compact_hit_regions() {
        let s = build(WindowMode::Compact, &vm(), None, &ApproxMeasure);
        assert!(
            s.width >= theme::COMPACT_MIN_WIDTH && s.width < 200.0,
            "width {}",
            s.width
        );
        assert_eq!(s.height, theme::COMPACT_HEIGHT);
        assert_eq!(s.hit_test(s.width - 16.0, 16.0), Some(Hit::Expand));
        assert_eq!(s.hit_test(20.0, 16.0), None);
    }

    #[test]
    fn hover_adds_highlight_only() {
        let a = build(WindowMode::Expanded, &vm(), None, &ApproxMeasure);
        let b = build(WindowMode::Expanded, &vm(), Some(Hit::Minimize), &ApproxMeasure);
        assert_eq!(b.items.len(), a.items.len() + 1);
        assert_eq!(a.hits, b.hits);
    }

    #[test]
    fn setup_button_is_clickable() {
        let mut v = vm();
        v.rows[0].setup = Some(crate::core::state::SetupAction::ConnectClaude);
        let s = build(WindowMode::Expanded, &v, None, &ApproxMeasure);
        let (rect, _) = s
            .hits
            .iter()
            .find(|(_, h)| *h == Hit::Setup(ProviderId::Claude))
            .expect("setup button");
        let (cx, cy) = rect.center();
        assert_eq!(s.hit_test(cx, cy), Some(Hit::Setup(ProviderId::Claude)));
    }

    #[test]
    fn empty_state_when_nothing_is_installed() {
        let snap = Snapshot::empty(vec![]);
        let v = ViewModel::build(&snap, &Settings::default(), std::time::SystemTime::now(), 0);
        let s = build(WindowMode::Expanded, &v, None, &ApproxMeasure);
        assert!(
            s.items
                .iter()
                .any(|i| matches!(i, Item::Text { text, .. } if text.contains("No AI coding agents")))
        );
    }

    #[test]
    fn every_item_is_inside_the_window() {
        for mode in [WindowMode::Expanded, WindowMode::Compact] {
            let s = build(mode, &vm(), None, &ApproxMeasure);
            for item in &s.items {
                let r = match item {
                    Item::Fill { rect, .. } | Item::Stroke { rect, .. } | Item::Icon { rect, .. } => *rect,
                    _ => continue,
                };
                assert!(
                    r.x >= 0.0 && r.y >= 0.0 && r.x + r.w <= s.width + 0.01 && r.y + r.h <= s.height + 0.01,
                    "{item:?}"
                );
            }
        }
    }
}
