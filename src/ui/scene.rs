//! Layout: turns a view model into a display list plus hit regions, in logical pixels.
//! It is pure and deterministic, so layout and hit-testing are unit-tested without a window.

use super::theme::{self, Rgba};
use super::view::{RowStatus, ViewModel};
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
    Close,
    ChevronDown,
    ChevronRight,
    Chip,
    Pulse,
    Clock,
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
    Close,
    Expand,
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

const PAD: f32 = 20.0;
const TEXT_X: f32 = 76.0;

fn build_expanded(vm: &ViewModel, hover: Option<Hit>, m: &dyn Measure) -> Scene {
    let w = theme::EXPANDED_WIDTH;
    let mut items = Vec::with_capacity(64);
    let mut hits = Vec::with_capacity(4);

    // Header
    items.push(Item::Icon {
        kind: IconKind::AppLogo,
        rect: Rect::new(PAD, 17.0, 22.0, 22.0),
        color: theme::LOGO,
    });
    items.push(text(
        52.0,
        34.0,
        17.0,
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
    let ax = 52.0 + m.width("AI Monitor", 17.0, Weight::Semibold) + 16.0;
    items.push(Item::Dot {
        cx: ax + 4.0,
        cy: 28.5,
        r: 4.0,
        color: active_color,
    });
    items.push(Item::Text {
        x: ax + 13.0,
        baseline: 33.0,
        size: 13.0,
        weight: Weight::Semibold,
        color: active_color,
        text: format!("{} Active", vm.active_total),
        align: Align::Left,
        max_width: Some((w - 120.0 - ax - 13.0).max(0.0)),
    });
    button(
        &mut items,
        &mut hits,
        Rect::new(w - 112.0, 14.0, 28.0, 28.0),
        IconKind::Gear,
        Hit::Settings,
        hover,
    );
    button(
        &mut items,
        &mut hits,
        Rect::new(w - 78.0, 14.0, 28.0, 28.0),
        IconKind::Minus,
        Hit::Minimize,
        hover,
    );
    button(
        &mut items,
        &mut hits,
        Rect::new(w - 44.0, 14.0, 28.0, 28.0),
        IconKind::Close,
        Hit::Close,
        hover,
    );
    let mut y = 56.0;
    items.push(Item::Line {
        x0: 16.0,
        y0: y,
        x1: w - 16.0,
        y1: y,
        width: 1.0,
        color: theme::DIVIDER,
    });

    // Provider rows
    for (i, row) in vm.rows.iter().enumerate() {
        if i > 0 {
            items.push(Item::Line {
                x0: 16.0,
                y0: y,
                x1: w - 16.0,
                y1: y,
                width: 1.0,
                color: theme::DIVIDER,
            });
        }
        let accent = accent_of(row.id);
        items.push(Item::Icon {
            kind: IconKind::Provider(row.id),
            rect: Rect::new(PAD + 2.0, y + 16.0, 38.0, 38.0),
            color: accent,
        });
        items.push(text(
            TEXT_X,
            y + 33.0,
            17.0,
            Weight::Semibold,
            theme::TEXT,
            row.name.clone(),
            Align::Left,
        ));
        let (dot, status) = match row.status {
            RowStatus::Running(1) => (theme::ACTIVE, "Running (1 session)".to_string()),
            RowStatus::Running(n) => (theme::ACTIVE, format!("Running ({n} sessions)")),
            RowStatus::Idle => (theme::IDLE, "Idle".to_string()),
        };
        items.push(Item::Dot {
            cx: TEXT_X + 4.0,
            cy: y + 49.5,
            r: 4.0,
            color: dot,
        });
        let status_color = if dot == theme::ACTIVE {
            theme::ACTIVE
        } else {
            theme::TEXT_DIM
        };
        items.push(text(
            TEXT_X + 14.0,
            y + 54.0,
            13.0,
            Weight::Regular,
            status_color,
            status,
            Align::Left,
        ));
        let headline_color = if row.headline == "—" {
            theme::TEXT_DIM
        } else {
            theme::TEXT
        };
        items.push(text(
            w - PAD,
            y + 35.0,
            22.0,
            Weight::Semibold,
            headline_color,
            row.headline.clone(),
            Align::Right,
        ));
        items.push(text(
            w - PAD,
            y + 54.0,
            12.0,
            Weight::Regular,
            theme::TEXT_DIM,
            row.caption.clone(),
            Align::Right,
        ));
        y += 66.0;

        let single = row.bars.len() == 1;
        let label_w = row
            .bars
            .iter()
            .map(|b| m.width(&b.label, 12.0, Weight::Regular))
            .fold(0.0, f32::max)
            + 12.0;
        let value_w = row
            .bars
            .iter()
            .map(|b| m.width(&b.value, 12.0, Weight::Regular))
            .fold(0.0, f32::max)
            + 12.0;
        for b in &row.bars {
            let color = theme::bar_color(accent, b.percentage);
            if single {
                bar(
                    &mut items,
                    Rect::new(TEXT_X, y + 4.0, w - TEXT_X - PAD, 7.0),
                    b.fraction,
                    color,
                );
                y += 18.0;
            } else {
                items.push(text(
                    TEXT_X,
                    y + 13.0,
                    12.0,
                    Weight::Regular,
                    theme::TEXT_DIM,
                    b.label.clone(),
                    Align::Left,
                ));
                let bx = TEXT_X + label_w;
                bar(
                    &mut items,
                    Rect::new(bx, y + 5.0, (w - PAD - value_w - bx).max(20.0), 6.0),
                    b.fraction,
                    color,
                );
                items.push(text(
                    w - PAD,
                    y + 13.0,
                    12.0,
                    Weight::Regular,
                    theme::TEXT,
                    b.value.clone(),
                    Align::Right,
                ));
                y += 22.0;
            }
        }
        if let Some(note) = &row.note {
            items.push(Item::Text {
                x: TEXT_X,
                baseline: y + 12.0,
                size: 11.5,
                weight: Weight::Regular,
                color: theme::TEXT_FAINT,
                text: note.clone(),
                align: Align::Left,
                max_width: Some(w - TEXT_X - PAD),
            });
            y += 18.0;
        }
        y += 12.0;
    }

    // Idle group
    if let Some(group) = &vm.idle_group {
        items.push(Item::Line {
            x0: 16.0,
            y0: y,
            x1: w - 16.0,
            y1: y,
            width: 1.0,
            color: theme::DIVIDER,
        });
        let n = group.ids.len().min(2);
        for (k, id) in group.ids.iter().take(2).enumerate() {
            let size = if n == 1 { 34.0 } else { 26.0 };
            let off = k as f32 * 14.0;
            items.push(Item::Icon {
                kind: IconKind::Provider(*id),
                rect: Rect::new(PAD + 4.0 + off, y + 12.0 + off * 0.6, size, size),
                color: accent_of(*id),
            });
        }
        items.push(Item::Text {
            x: TEXT_X,
            baseline: y + 27.0,
            size: 15.0,
            weight: Weight::Regular,
            color: theme::TEXT,
            text: group.names.clone(),
            align: Align::Left,
            max_width: Some(w - TEXT_X - PAD - 64.0),
        });
        items.push(Item::Dot {
            cx: TEXT_X + 4.0,
            cy: y + 42.5,
            r: 4.0,
            color: theme::IDLE,
        });
        items.push(text(
            TEXT_X + 14.0,
            y + 47.0,
            13.0,
            Weight::Regular,
            theme::TEXT_DIM,
            "Idle",
            Align::Left,
        ));
        let chip = Rect::new(w - PAD - 52.0, y + 17.0, 52.0, 26.0);
        items.push(Item::Fill {
            rect: chip,
            radius: 13.0,
            color: theme::CHIP,
        });
        items.push(text(
            chip.x + chip.w / 2.0,
            chip.y + 17.5,
            13.0,
            Weight::Regular,
            theme::TEXT,
            "Idle",
            Align::Center,
        ));
        y += 60.0;
    }

    // Footer
    items.push(Item::Line {
        x0: 16.0,
        y0: y,
        x1: w - 16.0,
        y1: y,
        width: 1.0,
        color: theme::DIVIDER,
    });
    let fy = y + 28.0;
    let mut x = PAD;
    items.push(Item::Icon {
        kind: IconKind::Chip,
        rect: Rect::new(x, y + 13.0, 18.0, 18.0),
        color: theme::TEXT_DIM,
    });
    x += 25.0;
    items.push(text(x, fy, 13.0, Weight::Regular, theme::TEXT_DIM, "RAM", Align::Left));
    x += m.width("RAM", 13.0, Weight::Regular) + 6.0;
    items.push(text(
        x,
        fy,
        13.0,
        Weight::Semibold,
        theme::TEXT,
        vm.memory.clone(),
        Align::Left,
    ));
    x += m.width(&vm.memory, 13.0, Weight::Semibold) + 14.0;
    items.push(Item::Line {
        x0: x,
        y0: y + 14.0,
        x1: x,
        y1: y + 30.0,
        width: 1.0,
        color: theme::DIVIDER,
    });
    x += 14.0;
    items.push(Item::Icon {
        kind: IconKind::Pulse,
        rect: Rect::new(x, y + 13.0, 18.0, 18.0),
        color: theme::TEXT_DIM,
    });
    x += 25.0;
    items.push(text(x, fy, 13.0, Weight::Regular, theme::TEXT_DIM, "CPU", Align::Left));
    x += m.width("CPU", 13.0, Weight::Regular) + 6.0;
    items.push(text(
        x,
        fy,
        13.0,
        Weight::Semibold,
        theme::TEXT,
        vm.cpu.clone(),
        Align::Left,
    ));
    let updated_w = m.width(&vm.updated, 12.0, Weight::Regular);
    items.push(text(
        w - PAD,
        fy,
        12.0,
        Weight::Regular,
        theme::TEXT_FAINT,
        vm.updated.clone(),
        Align::Right,
    ));
    items.push(Item::Icon {
        kind: IconKind::Clock,
        rect: Rect::new(w - PAD - updated_w - 21.0, y + 14.5, 15.0, 15.0),
        color: theme::TEXT_FAINT,
    });
    y += 44.0;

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
    let mut items = Vec::with_capacity(16);
    items.push(Item::Icon {
        kind: IconKind::Provider(c.provider),
        rect: Rect::new(15.0, 11.0, 24.0, 24.0),
        color: accent_of(c.provider),
    });
    let mut x = 50.0;
    let active_color = if c.active > 0 { theme::ACTIVE } else { theme::IDLE };
    items.push(Item::Dot {
        cx: x + 4.0,
        cy: 23.0,
        r: 4.0,
        color: active_color,
    });
    x += 12.0;
    let count = c.active.to_string();
    items.push(text(
        x,
        28.5,
        15.0,
        Weight::Semibold,
        active_color,
        count.clone(),
        Align::Left,
    ));
    x += m.width(&count, 15.0, Weight::Semibold) + 12.0;
    items.push(Item::Line {
        x0: x,
        y0: 13.0,
        x1: x,
        y1: 33.0,
        width: 1.0,
        color: theme::DIVIDER,
    });
    x += 12.0;
    let pct = c.percentage.clone().unwrap_or_else(|| "—".into());
    let pw = m.width(&pct, 15.0, Weight::Semibold).max(30.0);
    let pct_baseline = if c.fraction.is_some() { 26.0 } else { 28.5 };
    items.push(text(
        x,
        pct_baseline,
        15.0,
        Weight::Semibold,
        theme::TEXT,
        pct,
        Align::Left,
    ));
    if let Some(f) = c.fraction {
        bar(
            &mut items,
            Rect::new(x, 31.5, pw, 3.5),
            f,
            theme::bar_color(accent_of(c.provider), c.bar_percentage),
        );
    }
    x += pw + 12.0;
    items.push(Item::Line {
        x0: x,
        y0: 13.0,
        x1: x,
        y1: 33.0,
        width: 1.0,
        color: theme::DIVIDER,
    });
    x += 11.0;
    items.push(Item::Icon {
        kind: IconKind::Chip,
        rect: Rect::new(x, 14.0, 18.0, 18.0),
        color: theme::TEXT_DIM,
    });
    x += 24.0;
    items.push(text(
        x,
        28.5,
        14.0,
        Weight::Semibold,
        theme::TEXT,
        c.memory.clone(),
        Align::Left,
    ));
    x += m.width(&c.memory, 14.0, Weight::Semibold) + 6.0;
    let mut hits = Vec::new();
    button(
        &mut items,
        &mut hits,
        Rect::new(x, 9.0, 28.0, 28.0),
        IconKind::ChevronDown,
        Hit::Expand,
        hover,
    );
    let w = (x + 28.0 + 12.0).max(theme::COMPACT_MIN_WIDTH);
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
        assert!(s.height > 200.0 && s.height < 500.0, "height {}", s.height);
        assert_eq!(s.hit_test(s.width - 30.0, 28.0), Some(Hit::Close));
        assert_eq!(s.hit_test(s.width - 64.0, 28.0), Some(Hit::Minimize));
        assert_eq!(s.hit_test(s.width - 98.0, 28.0), Some(Hit::Settings));
        assert_eq!(s.hit_test(100.0, 28.0), None, "title area drags");
        assert_eq!(s.hit_test(200.0, s.height - 10.0), None);
    }

    #[test]
    fn compact_hit_regions() {
        let s = build(WindowMode::Compact, &vm(), None, &ApproxMeasure);
        assert!(
            s.width >= theme::COMPACT_MIN_WIDTH && s.width < 320.0,
            "width {}",
            s.width
        );
        assert_eq!(s.height, theme::COMPACT_HEIGHT);
        assert_eq!(s.hit_test(s.width - 28.0, 23.0), Some(Hit::Expand));
        assert_eq!(s.hit_test(30.0, 23.0), None);
    }

    #[test]
    fn hover_adds_highlight_only() {
        let a = build(WindowMode::Expanded, &vm(), None, &ApproxMeasure);
        let b = build(WindowMode::Expanded, &vm(), Some(Hit::Close), &ApproxMeasure);
        assert_eq!(b.items.len(), a.items.len() + 1);
        assert_eq!(a.hits, b.hits);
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
