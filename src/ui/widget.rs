//! The widget's layouts, measured from the mockup: the expanded panel, and the
//! compact pill with its hover card.

use super::scene::{Align, Canvas, Hit, IconKind, Measure, Rect, Scene, Weight, shadow_margin};
use super::theme::{CARD_WIDTH, EXPANDED_WIDTH, PILL_HEIGHT, Palette, RADIUS};
use super::view::{FooterView, MeterView, PillPin, RowStatus, RowView, ViewModel};
use crate::core::config::WindowMode;

/// Where the pill's hover card opens: below the pill, or above it near the screen bottom.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CardSide {
    Below,
    Above,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WidgetState {
    pub mode: WindowMode,
    pub hover: Option<Hit>,
    /// The pill's hover card, when shown.
    pub card: Option<CardSide>,
    /// A usage refresh is running: the header's refresh button is dimmed.
    pub refreshing: bool,
}

impl WidgetState {
    pub fn new(mode: WindowMode) -> WidgetState {
        WidgetState {
            mode,
            hover: None,
            card: None,
            refreshing: false,
        }
    }
}

pub fn build(vm: &ViewModel, st: &WidgetState, pal: &Palette, m: &dyn Measure) -> Scene {
    match st.mode {
        WindowMode::Expanded => expanded(vm, st, pal, m),
        WindowMode::Compact => compact(vm, st, pal, m),
    }
}

const PAD_X: f32 = 14.0;
const HEADER_H: f32 = 48.0;
const FOOTER_H: f32 = 30.0;
/// Text column of a row: right of the 28 px logo and a 12 px gap.
const TEXT_X: f32 = PAD_X + 28.0 + 12.0;

fn sessions_running(n: u32) -> String {
    match n {
        1 => "1 session running".into(),
        n => format!("{n} sessions running"),
    }
}

/// The meter grid: label, bar, percentage, reset. Returns the y below it.
fn meter_grid(c: &mut Canvas, meters: &[MeterView], accent: super::theme::Rgba, x: f32, right: f32, mut y: f32) -> f32 {
    let size = 11.0;
    // The mockup's grid: 44 px label, flexible bar, 32 px percentage, 46 px reset,
    // 8 px gaps. A column grows only if its text would not fit.
    let label_w = meters
        .iter()
        .map(|mv| c.width(&mv.label, size, Weight::Regular))
        .fold(44.0f32, f32::max);
    let pct_w = meters
        .iter()
        .map(|mv| c.width(&mv.value, size, Weight::Semibold))
        .fold(32.0f32, f32::max);
    let reset_w = meters
        .iter()
        .map(|mv| c.width(&mv.reset, size, Weight::Regular))
        .fold(46.0f32, f32::max);
    let bar_x = x + label_w + 8.0;
    let pct_right = right - reset_w - 8.0;
    let bar_right = pct_right - pct_w - 8.0;
    for (i, mv) in meters.iter().enumerate() {
        if i > 0 {
            y += 6.0;
        }
        let pal = c.pal;
        let color = pal.level(accent, mv.percentage);
        c.text_fit(x, y + 10.5, size, Weight::Regular, pal.sub, mv.label.clone(), label_w);
        c.bar(
            Rect::new(bar_x, y + 5.0, (bar_right - bar_x).max(12.0), 4.0),
            mv.fraction,
            color,
        );
        c.text(
            pct_right,
            y + 10.5,
            size,
            Weight::Semibold,
            pal.text,
            mv.value.clone(),
            Align::Right,
        );
        c.text(
            right,
            y + 10.5,
            size,
            Weight::Regular,
            pal.faint,
            mv.reset.clone(),
            Align::Right,
        );
        y += 14.0;
    }
    y
}

/// Wrapped paragraph. Returns the y below it.
#[allow(clippy::too_many_arguments)]
fn paragraph(
    c: &mut Canvas,
    text: &str,
    size: f32,
    color: super::theme::Rgba,
    x: f32,
    width: f32,
    y: f32,
    line_h: f32,
) -> f32 {
    let lines = c.m.wrap(text, size, Weight::Regular, width);
    for (i, line) in lines.iter().enumerate() {
        c.text(
            x,
            y + line_h * i as f32 + size + (line_h - size) / 2.0 - 1.5,
            size,
            Weight::Regular,
            color,
            line.clone(),
            Align::Left,
        );
    }
    y + line_h * lines.len() as f32
}

/// A status line: dot and text. `x` is the dot's left edge, `baseline` the text baseline.
fn status_line(c: &mut Canvas, x: f32, baseline: f32, size: f32, text: &str, active: bool, max_w: f32) {
    let pal = c.pal;
    let (dot, color) = if active {
        (pal.green_dot, pal.green)
    } else {
        (pal.idle, pal.sub)
    };
    c.dot(x + 3.0, baseline - size * 0.36, 3.0, dot);
    c.text_fit(
        x + 11.0,
        baseline,
        size,
        Weight::Regular,
        color,
        text.to_owned(),
        max_w - 11.0,
    );
}

fn row(c: &mut Canvas, r: &RowView, x0: f32, y: f32, w: f32) -> f32 {
    let pal = c.pal;
    let brand = pal.brand(r.id);
    let ct = y + 12.0;
    let tx = x0 + TEXT_X;
    let right = x0 + w - PAD_X;
    c.icon(
        IconKind::Provider(r.id),
        Rect::new(x0 + PAD_X, ct + 1.0, 28.0, 28.0),
        brand.accent,
    );

    // Right side: the ring, or the setup button.
    let mut name_right = right;
    if let Some(ring) = &r.ring {
        let (cx, cy) = (right - 22.0, ct + 22.0);
        c.ring(
            cx,
            cy,
            18.0,
            4.0,
            ring.fraction,
            pal.level(brand.accent, ring.percentage),
        );
        c.text(
            cx,
            cy + 4.1,
            11.5,
            Weight::Bold,
            pal.text,
            ring.label.clone(),
            Align::Center,
        );
        name_right = right - 44.0 - 8.0;
    }
    if let Some(s) = &r.setup {
        let trailing = s.external.then_some(IconKind::ArrowUpRight);
        let b = c.text_button(right, ct + 4.0, s.button, trailing, s.primary, Hit::Setup(r.id));
        name_right = b.x - 8.0;
    }

    // Name, plan tag, status.
    let name_w = c.width(&r.name, 13.5, Weight::Semibold).min(name_right - tx);
    c.text_fit(
        tx,
        ct + 13.5,
        13.5,
        Weight::Semibold,
        pal.text,
        r.name.clone(),
        name_right - tx,
    );
    if let Some(tag) = &r.tag {
        c.tag(tx + name_w + 6.0, ct + 9.0, tag, brand.tag_bg, brand.tag_fg, 10.0);
    }
    let (status, active) = match (&r.setup, &r.status) {
        (Some(s), _) => (s.status.to_owned(), false),
        (None, RowStatus::Running(n)) => (sessions_running(*n), true),
        (None, RowStatus::Idle) => ("Idle".to_owned(), false),
    };
    status_line(c, tx, ct + 32.0, 11.5, &status, active, name_right - tx);

    let mut yy = ct + if r.ring.is_some() { 44.0 } else { 36.0 };
    if !r.meters.is_empty() {
        yy = meter_grid(c, &r.meters, brand.accent, tx, right, yy + 10.0);
    }
    if let Some(cr) = &r.credits {
        yy += 8.0;
        let base = yy + 10.5;
        c.text(tx, base, 11.0, Weight::Semibold, pal.text, cr.used.clone(), Align::Left);
        let uw = c.width(&cr.used, 11.0, Weight::Semibold);
        c.text(
            tx + uw,
            base,
            11.0,
            Weight::Regular,
            pal.sub,
            format!(" / {} {}", cr.limit, cr.unit),
            Align::Left,
        );
        if let Some(reset) = &cr.reset {
            c.text(
                right,
                base,
                11.0,
                Weight::Regular,
                pal.faint,
                reset.clone(),
                Align::Right,
            );
        }
        yy += 14.0;
    }
    if let Some(s) = &r.setup {
        yy += 8.0;
        match s.hint_code {
            Some(code) => {
                // "Opens a terminal with `kiro-cli login`." on one line.
                let base = yy + 12.0;
                let lead = format!("{} ", s.hint);
                c.text(tx, base, 11.0, Weight::Regular, pal.sub, lead.clone(), Align::Left);
                let mut x = tx + c.width(&lead, 11.0, Weight::Regular);
                c.text(x, base, 10.5, Weight::Mono, pal.sub, code, Align::Left);
                x += c.width(code, 10.5, Weight::Mono);
                c.text(x, base, 11.0, Weight::Regular, pal.sub, ".", Align::Left);
                yy += 16.0;
            }
            None => yy = paragraph(c, s.hint, 11.0, pal.sub, tx, right - tx, yy, 16.0),
        }
    }
    if let Some(note) = &r.note {
        yy = paragraph(c, note, 11.0, pal.faint, tx, right - tx, yy + 6.0, 16.0);
    }
    yy + 12.0
}

fn header(c: &mut Canvas, vm: &ViewModel, st: &WidgetState, x0: f32, y0: f32, w: f32) {
    let pal = c.pal;
    let cy = y0 + HEADER_H / 2.0;
    c.icon(IconKind::AppLogo, Rect::new(x0 + PAD_X, cy - 8.0, 16.0, 16.0), pal.text);
    let title_x = x0 + PAD_X + 16.0 + 8.0;
    c.text(
        title_x,
        cy + 4.6,
        13.0,
        Weight::Semibold,
        pal.text,
        "TG Monitor",
        Align::Left,
    );

    let minus = Rect::new(x0 + w - 8.0 - 28.0, y0 + 10.0, 28.0, 28.0);
    let gear = Rect::new(minus.x - 8.0 - 28.0, minus.y, 28.0, 28.0);
    let refresh = Rect::new(gear.x - 8.0 - 28.0, minus.y, 28.0, 28.0);

    if vm.active_total > 0 {
        let label = format!("{} active", vm.active_total);
        let x = title_x + c.width("TG Monitor", 13.0, Weight::Semibold) + 12.0;
        let tw = c.width(&label, 11.0, Weight::Semibold);
        let chip = Rect::new(x, cy - 9.0, 8.0 + 6.0 + 5.0 + tw + 8.0, 18.0);
        if chip.right() < refresh.x - 4.0 {
            c.fill(chip, 9.0, pal.green_bg);
            c.dot(chip.x + 11.0, cy, 3.0, pal.green_dot);
            c.text(
                chip.x + 19.0,
                cy + 4.0,
                11.0,
                Weight::Semibold,
                pal.green,
                label,
                Align::Left,
            );
        }
    }
    let refresh_color = if st.refreshing {
        pal.gear.with_alpha(110)
    } else {
        pal.gear
    };
    c.icon_button(refresh, IconKind::Refresh, 14.0, refresh_color, false, Hit::Refresh);
    c.icon_button(gear, IconKind::Gear, 15.0, pal.gear, false, Hit::Settings);
    c.icon_button(minus, IconKind::Minus, 14.0, pal.btn_fg, true, Hit::Minimize);
    c.rule(x0, x0 + w, y0 + HEADER_H);
}

fn footer(c: &mut Canvas, f: &FooterView, x0: f32, y: f32, w: f32) {
    let pal = c.pal;
    c.fill_corners(Rect::new(x0, y, w, FOOTER_H), [0.0, 0.0, RADIUS, RADIUS], pal.footer);
    c.rule(x0, x0 + w, y);
    let base = y + 19.0;
    let size = 10.5;
    match f {
        FooterView::Machine {
            cpu,
            cpu_fraction,
            ram,
            ram_fraction,
        } => {
            c.text(
                x0 + PAD_X,
                base,
                size,
                Weight::Semibold,
                pal.faint,
                "This PC",
                Align::Left,
            );
            // Right to left: RAM group, then CPU group.
            let mut right = x0 + w - PAD_X;
            for (label, value, fraction, color) in [
                ("RAM", ram, *ram_fraction, pal.ram),
                ("CPU", cpu, *cpu_fraction, pal.cpu),
            ] {
                let vw = c.width(value, size, Weight::Semibold);
                c.text(
                    right,
                    base,
                    size,
                    Weight::Semibold,
                    pal.muted,
                    value.clone(),
                    Align::Right,
                );
                let bar_right = right - vw - 6.0;
                c.bar(Rect::new(bar_right - 34.0, base - 5.5, 34.0, 4.0), fraction, color);
                c.text(
                    bar_right - 34.0 - 6.0,
                    base,
                    size,
                    Weight::Regular,
                    pal.faint,
                    label,
                    Align::Right,
                );
                right = bar_right - 34.0 - 6.0 - c.width(label, size, Weight::Regular) - 12.0;
            }
        }
        FooterView::App { memory, cpu, updated } => {
            let parts = [
                ("TG Monitor uses ", Weight::Regular, pal.faint),
                (memory.as_str(), Weight::Semibold, pal.muted),
                (" · ", Weight::Regular, pal.faint),
                (cpu.as_str(), Weight::Semibold, pal.muted),
                (" CPU", Weight::Regular, pal.faint),
            ];
            let mut x = x0 + PAD_X;
            for (t, wt, col) in parts {
                c.text(x, base, size, wt, col, t, Align::Left);
                x += c.width(t, size, wt);
            }
            if let Some(u) = updated {
                c.text(
                    x0 + w - PAD_X,
                    base,
                    size,
                    Weight::Regular,
                    pal.faint,
                    format!("Updated {u}"),
                    Align::Right,
                );
            }
        }
    }
}

fn expanded(vm: &ViewModel, st: &WidgetState, pal: &Palette, m: &dyn Measure) -> Scene {
    let mg = shadow_margin();
    let w = EXPANDED_WIDTH;
    let (x0, y0) = (mg, mg);
    let mut c = Canvas::new(pal, m, st.hover);
    header(&mut c, vm, st, x0, y0, w);
    let mut y = y0 + HEADER_H;

    for (i, r) in vm.rows.iter().enumerate() {
        if i > 0 {
            c.rule(x0 + PAD_X, x0 + w - PAD_X, y);
        }
        y = row(&mut c, r, x0, y, w);
    }

    if let Some(g) = &vm.idle_group {
        if !vm.rows.is_empty() {
            c.rule(x0 + PAD_X, x0 + w - PAD_X, y);
        }
        let ids: Vec<_> = g.ids.iter().take(2).collect();
        for (k, id) in ids.iter().enumerate() {
            let off = k as f32 * 10.0;
            let r = Rect::new(x0 + PAD_X + off, y + 10.0 + off * 0.6, 18.0, 18.0);
            c.icon(IconKind::Provider(**id), r, pal.brand(**id).accent);
        }
        let right = x0 + w - PAD_X;
        let base = y + 26.5;
        let idle_w = c.width("Idle", 11.0, Weight::Regular);
        c.text(right, base, 11.0, Weight::Regular, pal.sub, "Idle", Align::Right);
        c.dot(right - idle_w - 8.0, base - 4.0, 3.0, pal.idle);
        let tx = x0 + TEXT_X;
        c.text_fit(
            tx,
            base,
            12.5,
            Weight::Regular,
            pal.muted,
            g.names.clone(),
            right - idle_w - 20.0 - tx,
        );
        y += 44.0;
    }

    if vm.rows.is_empty() && vm.idle_group.is_none() {
        c.text(
            x0 + w / 2.0,
            y + 28.0,
            12.0,
            Weight::Regular,
            pal.sub,
            "No AI coding agents found on this machine",
            Align::Center,
        );
        y += 48.0;
    }

    footer(&mut c, &vm.footer, x0, y, w);
    y += FOOTER_H;

    let h = y - y0;
    let mut frame = Canvas::new(pal, m, st.hover);
    frame.panel(Rect::new(x0, y0, w, h), RADIUS);
    frame.items.append(&mut c.items);
    frame.hits = c.hits;
    frame.finish(w + 2.0 * mg, h + 2.0 * mg)
}

/// Width of one pinned provider's percentage column.
fn pin_col_w(pin: &PillPin, m: &dyn Measure) -> f32 {
    m.width(pin.percentage.as_deref().unwrap_or("—"), 12.0, Weight::Bold)
        .max(34.0)
}

/// Width of the pill for this view model: each pin (icon and percentage), a
/// rule, the active-session count, then the expand chevron.
fn pill_width(vm: &ViewModel, m: &dyn Measure) -> f32 {
    let cv = &vm.compact;
    let pins: f32 = cv.pins.iter().map(|p| 18.0 + 7.0 + pin_col_w(p, m) + 10.0).sum();
    let count_w = m.width(&cv.active.to_string(), 11.5, Weight::Semibold);
    9.0 + pins + 1.0 + 9.0 + 10.0 + count_w + 9.0 + 12.0 + 10.0
}

fn card_height(vm: &ViewModel) -> f32 {
    let cv = &vm.compact;
    let mut h = 10.0 + 16.0 + 8.0;
    if !cv.card_meters.is_empty() {
        h += cv.card_meters.len() as f32 * 20.0 - 6.0;
    } else if cv.card_line.is_some() {
        h += 16.0;
    } else {
        h -= 8.0;
    }
    if !cv.others.is_empty() {
        h += 10.0 + 8.0 + cv.others.len() as f32 * 22.0 - 6.0;
    }
    h + 10.0
}

/// The logical size the hover card adds to the pill window, and the pill's offset
/// inside the grown window. The shell moves the window by the offset so the pill
/// stays where it was.
pub fn card_geometry(vm: &ViewModel, side: CardSide, m: &dyn Measure) -> (f32, f32) {
    let pw = pill_width(vm, m);
    let dx = ((CARD_WIDTH - pw) / 2.0).max(0.0);
    let dy = match side {
        CardSide::Below => 0.0,
        CardSide::Above => card_height(vm) + 8.0,
    };
    (dx, dy)
}

fn compact(vm: &ViewModel, st: &WidgetState, pal: &Palette, m: &dyn Measure) -> Scene {
    let pad = shadow_margin().max(4.0);
    let cv = &vm.compact;
    let pw = pill_width(vm, m);
    let card_h = card_height(vm);
    let total_w = if st.card.is_some() { pw.max(CARD_WIDTH) } else { pw };
    let px = pad + (total_w - pw) / 2.0;
    let py = match st.card {
        Some(CardSide::Above) => pad + card_h + 8.0,
        _ => pad,
    };
    let mut c = Canvas::new(pal, m, st.hover);
    let brand = pal.brand(cv.provider);

    // Pill
    let pill = Rect::new(px, py, pw, PILL_HEIGHT);
    c.panel(pill, PILL_HEIGHT / 2.0);
    if st.card.is_some() {
        c.stroke(pill.inset(-2.5), PILL_HEIGHT / 2.0 + 2.5, brand.accent, 2.0);
    }
    let cy = py + PILL_HEIGHT / 2.0;
    let mut x = px + 9.0;
    for pin in &cv.pins {
        let accent = pal.brand(pin.provider).accent;
        c.icon(
            IconKind::Provider(pin.provider),
            Rect::new(x, cy - 9.0, 18.0, 18.0),
            accent,
        );
        x += 18.0 + 7.0;
        let pct = pin.percentage.clone().unwrap_or_else(|| "—".into());
        let col_w = pin_col_w(pin, m);
        match pin.fraction {
            Some(f) => {
                c.text(x, cy + 0.5, 12.0, Weight::Bold, pal.text, pct, Align::Left);
                c.bar(
                    Rect::new(x, cy + 4.0, 34.0, 3.0),
                    f,
                    pal.level(accent, pin.bar_percentage),
                );
            }
            None => c.text(x, cy + 4.3, 12.0, Weight::Bold, pal.sub, pct, Align::Left),
        }
        x += col_w + 10.0;
    }
    c.vline(x + 0.5, cy - 7.0, cy + 7.0, pal.rule);
    x += 1.0 + 9.0;
    let (dot, fg) = if cv.active > 0 {
        (pal.green_dot, pal.green)
    } else {
        (pal.idle, pal.sub)
    };
    c.dot(x + 3.0, cy, 3.0, dot);
    let count = cv.active.to_string();
    c.text(
        x + 10.0,
        cy + 4.2,
        11.5,
        Weight::Semibold,
        fg,
        count.clone(),
        Align::Left,
    );
    x += 10.0 + c.width(&count, 11.5, Weight::Semibold) + 9.0;
    c.icon(IconKind::ChevronDown, Rect::new(x, cy - 6.0, 12.0, 12.0), pal.sub);
    c.hit(Rect::new(x - 6.0, py, px + pw - x + 6.0, PILL_HEIGHT), Hit::Expand);

    // Hover card
    let mut height = PILL_HEIGHT;
    if let Some(side) = st.card {
        let cx0 = pad + (total_w - CARD_WIDTH) / 2.0;
        let cy0 = match side {
            CardSide::Below => py + PILL_HEIGHT + 8.0,
            CardSide::Above => pad,
        };
        let card = Rect::new(cx0, cy0, CARD_WIDTH, card_h);
        c.panel(card, RADIUS);
        let ix = cx0 + 12.0;
        let right = cx0 + CARD_WIDTH - 12.0;
        c.icon(
            IconKind::Provider(cv.provider),
            Rect::new(ix, cy0 + 10.0, 16.0, 16.0),
            brand.accent,
        );
        c.text_fit(
            ix + 24.0,
            cy0 + 22.5,
            12.0,
            Weight::Semibold,
            pal.text,
            cv.card_title.clone(),
            right - ix - 24.0,
        );
        let mut y = cy0 + 10.0 + 16.0 + 8.0;
        if !cv.card_meters.is_empty() {
            y = meter_grid(&mut c, &cv.card_meters, brand.accent, ix, right, y);
        } else if let Some(line) = &cv.card_line {
            c.text_fit(ix, y + 11.5, 11.0, Weight::Regular, pal.sub, line.clone(), right - ix);
            y += 16.0;
        } else {
            y -= 8.0;
        }
        if !cv.others.is_empty() {
            y += 10.0;
            c.rule(ix, right, y);
            y += 8.0;
            for (i, o) in cv.others.iter().enumerate() {
                if i > 0 {
                    y += 6.0;
                }
                c.icon(
                    IconKind::Provider(o.id),
                    Rect::new(ix, y, 16.0, 16.0),
                    pal.brand(o.id).accent,
                );
                let vw = c.width(&o.value, 11.0, Weight::Semibold);
                c.text(
                    right,
                    y + 12.0,
                    11.0,
                    Weight::Semibold,
                    pal.text,
                    o.value.clone(),
                    Align::Right,
                );
                c.text_fit(
                    ix + 24.0,
                    y + 12.0,
                    11.0,
                    Weight::Regular,
                    pal.text,
                    o.title.clone(),
                    right - vw - 8.0 - ix - 24.0,
                );
                y += 16.0;
            }
        }
        height += card_h + 8.0;
    }
    c.finish(total_w + 2.0 * pad, height + 2.0 * pad)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::config::Settings;
    use crate::core::state::{Activity, ProviderId, ProviderStatus, SetupAction, Snapshot, UsageState};
    use crate::ui::scene::{ApproxMeasure, Item};
    use crate::ui::theme::DARK;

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

    fn scene(mode: WindowMode, v: &ViewModel, card: Option<CardSide>) -> Scene {
        let st = WidgetState {
            card,
            ..WidgetState::new(mode)
        };
        build(v, &st, &DARK, &ApproxMeasure)
    }

    #[test]
    fn expanded_header_buttons() {
        let s = scene(WindowMode::Expanded, &vm(), None);
        let mg = shadow_margin();
        assert_eq!(s.width, EXPANDED_WIDTH + 2.0 * mg);
        let right = mg + EXPANDED_WIDTH;
        assert_eq!(s.hit_test(right - 22.0, mg + 24.0), Some(Hit::Minimize));
        assert_eq!(s.hit_test(right - 58.0, mg + 24.0), Some(Hit::Settings));
        assert_eq!(s.hit_test(right - 94.0, mg + 24.0), Some(Hit::Refresh));
        assert_eq!(s.hit_test(mg + 100.0, mg + 24.0), None, "title area drags");
        assert!(s.texts().any(|t| t == "TG Monitor"));
        assert!(s.texts().any(|t| t == "2 active"));
        assert!(s.texts().any(|t| t == "This PC"));
    }

    #[test]
    fn setup_button_is_clickable() {
        let mut v = vm();
        v.rows[0].setup = Some(crate::ui::view::SetupView::of(SetupAction::ConnectClaude));
        let s = scene(WindowMode::Expanded, &v, None);
        let r = s.hit_rect(Hit::Setup(ProviderId::Claude)).expect("setup button");
        let (cx, cy) = r.center();
        assert_eq!(s.hit_test(cx, cy), Some(Hit::Setup(ProviderId::Claude)));
        assert!(s.texts().any(|t| t.starts_with("Adds a status line")));
    }

    #[test]
    fn pill_and_card() {
        let v = vm();
        let pill = scene(WindowMode::Compact, &v, None);
        let pad = shadow_margin().max(4.0);
        assert_eq!(pill.height, PILL_HEIGHT + 2.0 * pad);
        assert!(pill.width < 200.0);
        let r = pill.hit_rect(Hit::Expand).unwrap();
        assert!(r.right() <= pill.width - pad + 0.01);

        let below = scene(WindowMode::Compact, &v, Some(CardSide::Below));
        assert!(below.width >= CARD_WIDTH + 2.0 * pad);
        assert!(below.height > pill.height + 40.0);
        assert!(below.texts().any(|t| t == "Claude · 2 sessions"));
        let above = scene(WindowMode::Compact, &v, Some(CardSide::Above));
        assert_eq!(above.height, below.height);
        let (dx, dy) = card_geometry(&v, CardSide::Above, &ApproxMeasure);
        let pill_hit_above = above.hit_rect(Hit::Expand).unwrap();
        let pill_hit = pill.hit_rect(Hit::Expand).unwrap();
        assert!((pill_hit_above.y - pill_hit.y - dy).abs() < 0.01);
        assert!((pill_hit_above.x - pill_hit.x - dx).abs() < 0.01);
    }

    #[test]
    fn empty_state_when_nothing_is_installed() {
        let v = ViewModel::build(
            &Snapshot::empty(vec![]),
            &Settings::default(),
            std::time::SystemTime::now(),
            0,
        );
        let s = scene(WindowMode::Expanded, &v, None);
        assert!(s.texts().any(|t| t.contains("No AI coding agents")));
    }

    #[test]
    fn every_item_is_inside_the_window() {
        for (mode, card) in [
            (WindowMode::Expanded, None),
            (WindowMode::Compact, None),
            (WindowMode::Compact, Some(CardSide::Below)),
            (WindowMode::Compact, Some(CardSide::Above)),
        ] {
            let s = scene(mode, &vm(), card);
            for item in &s.items {
                let r = match item {
                    Item::Fill { rect, .. } | Item::Stroke { rect, .. } | Item::Icon { rect, .. } => *rect,
                    _ => continue,
                };
                assert!(
                    r.x >= -0.01 && r.y >= -0.01 && r.right() <= s.width + 0.01 && r.bottom() <= s.height + 0.01,
                    "{mode:?} {card:?} {item:?}"
                );
            }
        }
    }
}
