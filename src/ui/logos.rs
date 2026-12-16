//! Provider logos, drawn from SVG path data in a 24×24 view box.
//!
//! The path data comes from LobeHub Icons (MIT licence, see THIRD_PARTY_NOTICES.md).
//! The logos are trademarks of their owners and are shown only to identify each tool.

use std::sync::OnceLock;

use tiny_skia::{
    Color, FillRule, GradientStop, LinearGradient, Paint, Path, Pixmap, Point, Shader, SpreadMode, Transform,
};

use super::scene::Rect;
use super::svgpath;
use super::theme::Rgba;
use crate::core::state::ProviderId;

#[derive(Clone, Copy)]
enum Fill {
    Solid(Rgba),
    /// Linear gradient in view-box coordinates: (x1, y1, x2, y2) and (offset, colour) stops.
    Linear((f32, f32, f32, f32), &'static [(f32, Rgba)]),
}

struct Layer {
    d: &'static str,
    fill: Fill,
}

const CLAUDE: &[Layer] = &[Layer {
    d: "M4.709 15.955l4.72-2.647.08-.23-.08-.128H9.2l-.79-.048-2.698-.073-2.339-.097-2.266-.122-.571-.121L0 11.784l.055-.352.48-.321.686.06 1.52.103 2.278.158 1.652.097 2.449.255h.389l.055-.157-.134-.098-.103-.097-2.358-1.596-2.552-1.688-1.336-.972-.724-.491-.364-.462-.158-1.008.656-.722.881.06.225.061.893.686 1.908 1.476 2.491 1.833.365.304.145-.103.019-.073-.164-.274-1.355-2.446-1.446-2.49-.644-1.032-.17-.619a2.97 2.97 0 01-.104-.729L6.283.134 6.696 0l.996.134.42.364.62 1.414 1.002 2.229 1.555 3.03.456.898.243.832.091.255h.158V9.01l.128-1.706.237-2.095.23-2.695.08-.76.376-.91.747-.492.584.28.48.685-.067.444-.286 1.851-.559 2.903-.364 1.942h.212l.243-.242.985-1.306 1.652-2.064.73-.82.85-.904.547-.431h1.033l.76 1.129-.34 1.166-1.064 1.347-.881 1.142-1.264 1.7-.79 1.36.073.11.188-.02 2.856-.606 1.543-.28 1.841-.315.833.388.091.395-.328.807-1.969.486-2.309.462-3.439.813-.042.03.049.061 1.549.146.662.036h1.622l3.02.225.79.522.474.638-.079.485-1.215.62-1.64-.389-3.829-.91-1.312-.329h-.182v.11l1.093 1.068 2.006 1.81 2.509 2.33.127.578-.322.455-.34-.049-2.205-1.657-.851-.747-1.926-1.62h-.128v.17l.444.649 2.345 3.521.122 1.08-.17.353-.608.213-.668-.122-1.374-1.925-1.415-2.167-1.143-1.943-.14.08-.674 7.254-.316.37-.729.28-.607-.461-.322-.747.322-1.476.389-1.924.315-1.53.286-1.9.17-.632-.012-.042-.14.018-1.434 1.967-2.18 2.945-1.726 1.845-.414.164-.717-.37.067-.662.401-.589 2.388-3.036 1.44-1.882.93-1.086-.006-.158h-.055L4.132 18.56l-1.13.146-.487-.456.061-.746.231-.243 1.908-1.312-.006.006z",
    fill: Fill::Solid(Rgba::rgb(0xD9, 0x77, 0x57)),
}];

const KIRO: &[Layer] = &[
    Layer {
        d: "M18.8 0H5.2A5.2 5.2 0 000 5.2v13.6A5.2 5.2 0 005.2 24h13.6a5.2 5.2 0 005.2-5.2V5.2A5.2 5.2 0 0018.8 0z",
        fill: Fill::Solid(Rgba::rgb(0x90, 0x46, 0xFF)),
    },
    Layer {
        d: "M7.97 16.376c-1.644 3.642 1.86 4.556 4.443 2.424.76 2.39 3.608.607 4.631-1.247 2.251-4.084 1.342-8.249 1.108-9.108-1.6-5.859-9.6-5.869-10.976.03-.323 1.033-.328 2.206-.507 3.423-.09.617-.16 1.009-.393 1.655-.139.373-.323.7-.62 1.257-.458.865-.264 2.53 2.101 1.665l.224-.1h-.01l-.001.001z",
        fill: Fill::Solid(Rgba::rgb(0xFF, 0xFF, 0xFF)),
    },
    Layer {
        d: "M12.722 10.985c-.656 0-.755-.785-.755-1.252 0-.423.074-.756.218-.97a.61.61 0 01.537-.283c.229 0 .428.095.567.289.159.218.243.55.243.964 0 .785-.303 1.252-.805 1.252h-.005zm2.703 0c-.656 0-.755-.785-.755-1.252 0-.423.074-.756.219-.97a.61.61 0 01.536-.283c.229 0 .428.095.567.289.159.218.243.55.243.964 0 .785-.303 1.252-.805 1.252h-.005z",
        fill: Fill::Solid(Rgba::rgb(0, 0, 0)),
    },
];

const CODEX_STOPS: &[(f32, Rgba)] = &[
    (0.0, Rgba::rgb(0xB1, 0xA7, 0xFF)),
    (0.5, Rgba::rgb(0x7A, 0x9D, 0xFF)),
    (1.0, Rgba::rgb(0x39, 0x41, 0xFF)),
];

const CODEX: &[Layer] = &[
    Layer {
        d: "M19.503 0H4.496A4.496 4.496 0 000 4.496v15.007A4.496 4.496 0 004.496 24h15.007A4.496 4.496 0 0024 19.503V4.496A4.496 4.496 0 0019.503 0z",
        fill: Fill::Solid(Rgba::rgb(0xFF, 0xFF, 0xFF)),
    },
    Layer {
        d: "M9.064 3.344a4.578 4.578 0 012.285-.312c1 .115 1.891.54 2.673 1.275.01.01.024.017.037.021a.09.09 0 00.043 0 4.55 4.55 0 013.046.275l.047.022.116.057a4.581 4.581 0 012.188 2.399c.209.51.313 1.041.315 1.595a4.24 4.24 0 01-.134 1.223.123.123 0 00.03.115c.594.607.988 1.33 1.183 2.17.289 1.425-.007 2.71-.887 3.854l-.136.166a4.548 4.548 0 01-2.201 1.388.123.123 0 00-.081.076c-.191.551-.383 1.023-.74 1.494-.9 1.187-2.222 1.846-3.711 1.838-1.187-.006-2.239-.44-3.157-1.302a.107.107 0 00-.105-.024c-.388.125-.78.143-1.204.138a4.441 4.441 0 01-1.945-.466 4.544 4.544 0 01-1.61-1.335c-.152-.202-.303-.392-.414-.617a5.81 5.81 0 01-.37-.961 4.582 4.582 0 01-.014-2.298.124.124 0 00.006-.056.085.085 0 00-.027-.048 4.467 4.467 0 01-1.034-1.651 3.896 3.896 0 01-.251-1.192 5.189 5.189 0 01.141-1.6c.337-1.112.982-1.985 1.933-2.618.212-.141.413-.251.601-.33.215-.089.43-.164.646-.227a.098.098 0 00.065-.066 4.51 4.51 0 01.829-1.615 4.535 4.535 0 011.837-1.388zm3.482 10.565a.637.637 0 000 1.272h3.636a.637.637 0 100-1.272h-3.636zM8.462 9.23a.637.637 0 00-1.106.631l1.272 2.224-1.266 2.136a.636.636 0 101.095.649l1.454-2.455a.636.636 0 00.005-.64L8.462 9.23z",
        fill: Fill::Linear((12.0, 3.0, 12.0, 21.0), CODEX_STOPS),
    },
];

const GEMINI_D: &str = "M20.616 10.835a14.147 14.147 0 01-4.45-3.001 14.111 14.111 0 01-3.678-6.452.503.503 0 00-.975 0 14.134 14.134 0 01-3.679 6.452 14.155 14.155 0 01-4.45 3.001c-.65.28-1.318.505-2.002.678a.502.502 0 000 .975c.684.172 1.35.397 2.002.677a14.147 14.147 0 014.45 3.001 14.112 14.112 0 013.679 6.453.502.502 0 00.975 0c.172-.685.397-1.351.677-2.003a14.145 14.145 0 013.001-4.45 14.113 14.113 0 016.453-3.678.503.503 0 000-.975 13.245 13.245 0 01-2.003-.678z";

const GEMINI: &[Layer] = &[
    Layer {
        d: GEMINI_D,
        fill: Fill::Solid(Rgba::rgb(0x31, 0x86, 0xFF)),
    },
    Layer {
        d: GEMINI_D,
        fill: Fill::Linear(
            (7.0, 15.5, 11.0, 12.0),
            &[(0.0, Rgba::rgb(0x08, 0xB9, 0x62)), (1.0, Rgba(0x08, 0xB9, 0x62, 0))],
        ),
    },
    Layer {
        d: GEMINI_D,
        fill: Fill::Linear(
            (8.0, 5.5, 11.5, 11.0),
            &[(0.0, Rgba::rgb(0xF9, 0x45, 0x43)), (1.0, Rgba(0xF9, 0x45, 0x43, 0))],
        ),
    },
    Layer {
        d: GEMINI_D,
        fill: Fill::Linear(
            (3.5, 13.5, 17.5, 12.0),
            &[(0.0, Rgba::rgb(0xFA, 0xBC, 0x12)), (0.46, Rgba(0xFA, 0xBC, 0x12, 0))],
        ),
    },
];

/// Antigravity's arch, filled with a gradient of its logo colours.
const ANTIGRAVITY: &[Layer] = &[Layer {
    d: "M21.751 22.607c1.34 1.005 3.35.335 1.508-1.508C17.73 15.74 18.904 1 12.037 1 5.17 1 6.342 15.74.815 21.1c-2.01 2.009.167 2.511 1.507 1.506 5.192-3.517 4.857-9.714 9.715-9.714 4.857 0 4.522 6.197 9.714 9.715z",
    fill: Fill::Linear(
        (2.0, 20.0, 22.0, 4.0),
        &[
            (0.0, Rgba::rgb(0x31, 0x86, 0xFF)),
            (0.35, Rgba::rgb(0x00, 0xB9, 0x5C)),
            (0.7, Rgba::rgb(0xFB, 0xBC, 0x04)),
            (1.0, Rgba::rgb(0xFC, 0x41, 0x3D)),
        ],
    ),
}];

fn layers(id: ProviderId) -> &'static [Layer] {
    match id {
        ProviderId::Claude => CLAUDE,
        ProviderId::Kiro => KIRO,
        ProviderId::Codex => CODEX,
        ProviderId::Gemini => GEMINI,
        ProviderId::Antigravity => ANTIGRAVITY,
    }
}

/// Parsed paths per provider, in `ProviderId::ALL` order, parsed once.
fn paths(id: ProviderId) -> &'static [Option<Path>] {
    static CACHE: OnceLock<Vec<Vec<Option<Path>>>> = OnceLock::new();
    let all = CACHE.get_or_init(|| {
        ProviderId::ALL
            .iter()
            .map(|&p| layers(p).iter().map(|l| svgpath::parse(l.d)).collect())
            .collect()
    });
    let i = ProviderId::ALL.iter().position(|&p| p == id).unwrap_or(0);
    &all[i]
}

fn color(c: Rgba) -> Color {
    Color::from_rgba8(c.0, c.1, c.2, c.3)
}

fn shader(fill: Fill) -> Option<Shader<'static>> {
    match fill {
        Fill::Solid(c) => Some(Shader::SolidColor(color(c))),
        Fill::Linear((x1, y1, x2, y2), stops) => LinearGradient::new(
            Point::from_xy(x1, y1),
            Point::from_xy(x2, y2),
            stops.iter().map(|&(o, c)| GradientStop::new(o, color(c))).collect(),
            SpreadMode::Pad,
            Transform::identity(),
        ),
    }
}

/// Draws the provider's logo in its own colours, fitted to `rect`.
pub fn draw(pm: &mut Pixmap, id: ProviderId, rect: Rect) {
    let ts = Transform::from_row(rect.w / 24.0, 0.0, 0.0, rect.h / 24.0, rect.x, rect.y);
    for (layer, path) in layers(id).iter().zip(paths(id)) {
        let (Some(path), Some(shader)) = (path, shader(layer.fill)) else {
            continue;
        };
        let paint = Paint {
            shader,
            anti_alias: true,
            ..Paint::default()
        };
        pm.fill_path(path, &paint, FillRule::Winding, ts, None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_logo_parses() {
        for id in ProviderId::ALL {
            for (k, p) in paths(id).iter().enumerate() {
                assert!(p.is_some(), "{id:?} layer {k} does not parse");
            }
        }
    }

    #[test]
    fn kiro_logo_is_purple_with_white_ghost() {
        let mut pm = Pixmap::new(48, 48).unwrap();
        draw(&mut pm, ProviderId::Kiro, Rect::new(0.0, 0.0, 48.0, 48.0));
        let px = |x: u32, y: u32| pm.pixel(x, y).unwrap().demultiply();
        let corner_bg = px(4, 40);
        assert_eq!(
            (corner_bg.red(), corner_bg.green(), corner_bg.blue()),
            (0x90, 0x46, 0xFF)
        );
        let body = px(24, 30);
        assert_eq!((body.red(), body.green(), body.blue()), (255, 255, 255));
    }
}
