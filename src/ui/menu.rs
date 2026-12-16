//! The gear menu: a small popup panel under the widget's gear button.

use super::scene::{Align, Canvas, Hit, IconKind, Measure, Rect, Scene, Weight, shadow_margin};
use super::theme::{MENU_WIDTH, Palette, RADIUS};
use crate::core::config::SIZES;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MenuView {
    pub size_index: usize,
    pub topmost: bool,
}

enum Right<'a> {
    None,
    Hint(&'a str),
    Switch(bool),
}

const ROW_H: f32 = 32.0;
const PAD: f32 = 6.0;

#[allow(clippy::too_many_arguments)]
fn item(c: &mut Canvas, x: f32, y: f32, w: f32, icon: IconKind, label: &str, right: Right, danger: bool, hit: Hit) {
    let pal = c.pal;
    let r = Rect::new(x, y, w, ROW_H);
    if c.hovered(hit) {
        c.fill(r, 7.0, pal.hover);
    }
    let color = if danger { pal.red } else { pal.text };
    let icon_color = if danger { pal.red } else { pal.sub };
    c.icon(icon, Rect::new(x + 10.0 + 1.0, y + 9.0, 14.0, 14.0), icon_color);
    c.text(
        x + 10.0 + 16.0 + 10.0,
        y + 20.5,
        12.5,
        Weight::Regular,
        color,
        label,
        Align::Left,
    );
    match right {
        Right::None => {}
        Right::Hint(h) => c.text(
            x + w - 10.0,
            y + 20.0,
            11.0,
            Weight::Regular,
            pal.faint,
            h,
            Align::Right,
        ),
        Right::Switch(on) => {
            c.switch(x + w - 10.0 - 34.0, y + 6.0, on, true, None);
        }
    }
    c.hit(r, hit);
}

fn separator(c: &mut Canvas, x: f32, w: f32, y: f32) -> f32 {
    c.rule(x + 6.0, x + w - 6.0, y + 4.0);
    y + 9.0
}

pub fn build(v: &MenuView, pal: &Palette, m: &dyn Measure, hover: Option<Hit>) -> Scene {
    let mg = shadow_margin();
    let w = MENU_WIDTH;
    let mut c = Canvas::new(pal, m, hover);
    let x = mg + PAD;
    let iw = w - 2.0 * PAD;
    let mut y = mg + PAD;

    c.text(x + 10.0, y + 17.0, 11.0, Weight::Regular, pal.sub, "Size", Align::Left);
    y += 28.0;
    let options: Vec<(&str, Hit)> = SIZES
        .iter()
        .enumerate()
        .map(|(i, (label, _))| (*label, Hit::Size(i as u8)))
        .collect();
    let seg_w = c.segmented_width(&options, v.size_index);
    c.segmented(x + 8.0 + seg_w, y + 14.0, &options, v.size_index);
    y += 28.0 + 8.0;
    y = separator(&mut c, x, iw, y);

    let restore = if cfg!(target_os = "macos") {
        "Restore from menu bar"
    } else {
        "Restore from tray"
    };
    let rows: [(IconKind, &str, Right, Hit); 3] = [
        (IconKind::Pill, "Collapse to pill", Right::Hint("Ctrl+M"), Hit::Collapse),
        (
            IconKind::Check,
            "Always on top",
            Right::Switch(v.topmost),
            Hit::ToggleTopmost,
        ),
        (IconKind::Refresh, "Refresh now", Right::None, Hit::Refresh),
    ];
    for (icon, label, right, hit) in rows {
        item(&mut c, x, y, iw, icon, label, right, false, hit);
        y += ROW_H;
    }
    y = separator(&mut c, x, iw, y);
    let rows: [(IconKind, &str, Right, Hit); 3] = [
        (IconKind::Sliders, "Settings…", Right::None, Hit::OpenSettings),
        (IconKind::Folder, "Open data folder", Right::None, Hit::OpenDataFolder),
        (IconKind::EyeOff, "Hide widget", Right::Hint(restore), Hit::HideWidget),
    ];
    for (icon, label, right, hit) in rows {
        item(&mut c, x, y, iw, icon, label, right, false, hit);
        y += ROW_H;
    }
    y = separator(&mut c, x, iw, y);
    item(
        &mut c,
        x,
        y,
        iw,
        IconKind::Power,
        "Quit TG Monitor",
        Right::None,
        true,
        Hit::Quit,
    );
    y += ROW_H + PAD;

    let h = y - mg;
    let mut frame = Canvas::new(pal, m, hover);
    frame.panel(Rect::new(mg, mg, w, h), RADIUS);
    frame.items.append(&mut c.items);
    frame.hits = c.hits;
    frame.finish(w + 2.0 * mg, h + 2.0 * mg)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::scene::ApproxMeasure;
    use crate::ui::theme::DARK;

    #[test]
    fn every_entry_is_clickable() {
        let s = build(
            &MenuView {
                size_index: 1,
                topmost: true,
            },
            &DARK,
            &ApproxMeasure,
            None,
        );
        for hit in [
            Hit::Size(0),
            Hit::Size(2),
            Hit::Collapse,
            Hit::ToggleTopmost,
            Hit::Refresh,
            Hit::OpenSettings,
            Hit::OpenDataFolder,
            Hit::HideWidget,
            Hit::Quit,
        ] {
            let r = s.hit_rect(hit).unwrap_or_else(|| panic!("{hit:?} missing"));
            let (cx, cy) = r.center();
            assert_eq!(s.hit_test(cx, cy), Some(hit));
        }
        assert!(s.height > 300.0 && s.height < 400.0, "height {}", s.height);
        assert!(s.texts().any(|t| t == "Quit TG Monitor"));
    }
}
