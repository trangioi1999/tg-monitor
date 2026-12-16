//! A small parser for SVG path data (`d` attribute) into tiny-skia paths.
//!
//! It supports every path command (M L H V C S Q T A Z, absolute and relative).
//! Arcs are converted to cubic Béziers. Used for the provider logos, whose
//! path data is embedded as constants.

use tiny_skia::{Path, PathBuilder};

struct Lexer<'a> {
    s: &'a [u8],
    i: usize,
}

impl<'a> Lexer<'a> {
    fn skip_separators(&mut self) {
        while self.i < self.s.len() && matches!(self.s[self.i], b' ' | b',' | b'\n' | b'\r' | b'\t') {
            self.i += 1;
        }
    }

    fn command(&mut self) -> Option<u8> {
        self.skip_separators();
        let c = *self.s.get(self.i)?;
        if c.is_ascii_alphabetic() {
            self.i += 1;
            Some(c)
        } else {
            None
        }
    }

    fn at_number(&mut self) -> bool {
        self.skip_separators();
        self.s
            .get(self.i)
            .is_some_and(|c| c.is_ascii_digit() || matches!(c, b'-' | b'+' | b'.'))
    }

    fn number(&mut self) -> Option<f32> {
        self.skip_separators();
        let start = self.i;
        let s = self.s;
        if matches!(s.get(self.i), Some(b'-' | b'+')) {
            self.i += 1;
        }
        let mut dot = false;
        while let Some(&c) = s.get(self.i) {
            if c.is_ascii_digit() {
                self.i += 1;
            } else if c == b'.' && !dot {
                dot = true;
                self.i += 1;
            } else {
                break;
            }
        }
        if matches!(s.get(self.i), Some(b'e' | b'E')) {
            self.i += 1;
            if matches!(s.get(self.i), Some(b'-' | b'+')) {
                self.i += 1;
            }
            while s.get(self.i).is_some_and(u8::is_ascii_digit) {
                self.i += 1;
            }
        }
        std::str::from_utf8(&s[start..self.i]).ok()?.parse().ok()
    }

    /// Arc flags are single characters and may be written without separators ("a1 1 0 011 1").
    fn flag(&mut self) -> Option<bool> {
        self.skip_separators();
        let c = *self.s.get(self.i)?;
        self.i += 1;
        match c {
            b'0' => Some(false),
            b'1' => Some(true),
            _ => None,
        }
    }
}

/// Parses SVG path data. Returns `None` for malformed data.
pub fn parse(d: &str) -> Option<Path> {
    let mut lx = Lexer { s: d.as_bytes(), i: 0 };
    let mut pb = PathBuilder::new();
    let (mut cx, mut cy) = (0.0f32, 0.0f32);
    let (mut sx, mut sy) = (0.0f32, 0.0f32);
    // Reflection point for S/T.
    let mut last_ctrl: Option<(f32, f32)> = None;
    let mut last_cmd = b' ';
    let mut cmd = lx.command()?;
    loop {
        let rel = cmd.is_ascii_lowercase();
        let (ox, oy) = if rel { (cx, cy) } else { (0.0, 0.0) };
        match cmd.to_ascii_uppercase() {
            b'M' => {
                let (x, y) = (lx.number()? + ox, lx.number()? + oy);
                pb.move_to(x, y);
                (cx, cy, sx, sy) = (x, y, x, y);
                last_ctrl = None;
                // Extra coordinate pairs after M are implicit line-tos.
                cmd = if rel { b'l' } else { b'L' };
                last_cmd = b'M';
                if lx.at_number() {
                    continue;
                }
            }
            b'L' => {
                let (x, y) = (lx.number()? + ox, lx.number()? + oy);
                pb.line_to(x, y);
                (cx, cy) = (x, y);
                last_ctrl = None;
            }
            b'H' => {
                cx = lx.number()? + ox;
                pb.line_to(cx, cy);
                last_ctrl = None;
            }
            b'V' => {
                cy = lx.number()? + oy;
                pb.line_to(cx, cy);
                last_ctrl = None;
            }
            b'C' => {
                let (x1, y1) = (lx.number()? + ox, lx.number()? + oy);
                let (x2, y2) = (lx.number()? + ox, lx.number()? + oy);
                let (x, y) = (lx.number()? + ox, lx.number()? + oy);
                pb.cubic_to(x1, y1, x2, y2, x, y);
                last_ctrl = Some((x2, y2));
                (cx, cy) = (x, y);
            }
            b'S' => {
                let (x1, y1) = match (last_ctrl, last_cmd.to_ascii_uppercase()) {
                    (Some((px, py)), b'C' | b'S') => (2.0 * cx - px, 2.0 * cy - py),
                    _ => (cx, cy),
                };
                let (x2, y2) = (lx.number()? + ox, lx.number()? + oy);
                let (x, y) = (lx.number()? + ox, lx.number()? + oy);
                pb.cubic_to(x1, y1, x2, y2, x, y);
                last_ctrl = Some((x2, y2));
                (cx, cy) = (x, y);
            }
            b'Q' => {
                let (x1, y1) = (lx.number()? + ox, lx.number()? + oy);
                let (x, y) = (lx.number()? + ox, lx.number()? + oy);
                pb.quad_to(x1, y1, x, y);
                last_ctrl = Some((x1, y1));
                (cx, cy) = (x, y);
            }
            b'T' => {
                let (x1, y1) = match (last_ctrl, last_cmd.to_ascii_uppercase()) {
                    (Some((px, py)), b'Q' | b'T') => (2.0 * cx - px, 2.0 * cy - py),
                    _ => (cx, cy),
                };
                let (x, y) = (lx.number()? + ox, lx.number()? + oy);
                pb.quad_to(x1, y1, x, y);
                last_ctrl = Some((x1, y1));
                (cx, cy) = (x, y);
            }
            b'A' => {
                let (rx, ry, rot) = (lx.number()?, lx.number()?, lx.number()?);
                let (large, sweep) = (lx.flag()?, lx.flag()?);
                let (x, y) = (lx.number()? + ox, lx.number()? + oy);
                arc_to(&mut pb, (cx, cy), rx, ry, rot, large, sweep, (x, y));
                (cx, cy) = (x, y);
                last_ctrl = None;
            }
            b'Z' => {
                pb.close();
                (cx, cy) = (sx, sy);
                last_ctrl = None;
            }
            _ => return None,
        }
        last_cmd = cmd;
        // A command letter repeats implicitly while numbers follow (except Z).
        if !cmd.eq_ignore_ascii_case(&b'Z') && lx.at_number() {
            continue;
        }
        match lx.command() {
            Some(c) => cmd = c,
            None => break,
        }
    }
    pb.finish()
}

/// Endpoint-parameterised elliptical arc (SVG 1.1 F.6.5) as cubic Béziers.
#[allow(clippy::too_many_arguments)]
fn arc_to(
    pb: &mut PathBuilder,
    (x1, y1): (f32, f32),
    rx: f32,
    ry: f32,
    rot_deg: f32,
    large: bool,
    sweep: bool,
    (x2, y2): (f32, f32),
) {
    if (x1 - x2).abs() < 1e-6 && (y1 - y2).abs() < 1e-6 {
        return;
    }
    let (mut rx, mut ry) = (rx.abs() as f64, ry.abs() as f64);
    if rx < 1e-9 || ry < 1e-9 {
        pb.line_to(x2, y2);
        return;
    }
    let phi = (rot_deg as f64).to_radians();
    let (sin_p, cos_p) = phi.sin_cos();
    let (x1d, y1d, x2d, y2d) = (x1 as f64, y1 as f64, x2 as f64, y2 as f64);
    let dx = (x1d - x2d) / 2.0;
    let dy = (y1d - y2d) / 2.0;
    let x1p = cos_p * dx + sin_p * dy;
    let y1p = -sin_p * dx + cos_p * dy;
    let lambda = (x1p * x1p) / (rx * rx) + (y1p * y1p) / (ry * ry);
    if lambda > 1.0 {
        let s = lambda.sqrt();
        rx *= s;
        ry *= s;
    }
    let num = rx * rx * ry * ry - rx * rx * y1p * y1p - ry * ry * x1p * x1p;
    let den = rx * rx * y1p * y1p + ry * ry * x1p * x1p;
    let mut coef = (num / den).max(0.0).sqrt();
    if large == sweep {
        coef = -coef;
    }
    let cxp = coef * rx * y1p / ry;
    let cyp = -coef * ry * x1p / rx;
    let cx = cos_p * cxp - sin_p * cyp + (x1d + x2d) / 2.0;
    let cy = sin_p * cxp + cos_p * cyp + (y1d + y2d) / 2.0;
    let angle = |ux: f64, uy: f64, vx: f64, vy: f64| (ux * vy - uy * vx).atan2(ux * vx + uy * vy);
    let ux = (x1p - cxp) / rx;
    let uy = (y1p - cyp) / ry;
    let vx = (-x1p - cxp) / rx;
    let vy = (-y1p - cyp) / ry;
    let theta1 = angle(1.0, 0.0, ux, uy);
    let mut dtheta = angle(ux, uy, vx, vy);
    if !sweep && dtheta > 0.0 {
        dtheta -= std::f64::consts::TAU;
    } else if sweep && dtheta < 0.0 {
        dtheta += std::f64::consts::TAU;
    }
    let segments = (dtheta.abs() / std::f64::consts::FRAC_PI_2).ceil().max(1.0) as usize;
    let step = dtheta / segments as f64;
    let k = 4.0 / 3.0 * (step / 4.0).tan();
    let point = |t: f64| {
        let (s, c) = t.sin_cos();
        let x = cx + rx * c * cos_p - ry * s * sin_p;
        let y = cy + rx * c * sin_p + ry * s * cos_p;
        (x, y)
    };
    let deriv = |t: f64| {
        let (s, c) = t.sin_cos();
        (-rx * s * cos_p - ry * c * sin_p, -rx * s * sin_p + ry * c * cos_p)
    };
    let mut t = theta1;
    for _ in 0..segments {
        let t2 = t + step;
        let (p1x, p1y) = point(t);
        let (d1x, d1y) = deriv(t);
        let (p2x, p2y) = point(t2);
        let (d2x, d2y) = deriv(t2);
        pb.cubic_to(
            (p1x + k * d1x) as f32,
            (p1y + k * d1y) as f32,
            (p2x - k * d2x) as f32,
            (p2y - k * d2y) as f32,
            p2x as f32,
            p2y as f32,
        );
        t = t2;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bounds(d: &str) -> (f32, f32, f32, f32) {
        let b = parse(d).expect("parses").bounds();
        (b.left(), b.top(), b.right(), b.bottom())
    }

    #[test]
    fn compact_numbers_and_implicit_commands() {
        // "-.5.5" is two numbers; numbers after a command repeat it.
        let (l, t, r, b) = bounds("M1 1l2 0 0 2-.5.5z");
        assert_eq!((l, t), (1.0, 1.0));
        assert_eq!((r, b), (3.0, 3.5));
    }

    #[test]
    fn arc_with_packed_flags_is_a_circle_quarter() {
        // From (0,5) a 5-radius arc to (5,0), written with packed flags "005".
        let (l, t, r, b) = bounds("M0 5a5 5 0 005-5");
        assert!(l.abs() < 0.01 && t.abs() < 0.01, "{l} {t}");
        assert!((r - 5.0).abs() < 0.01 && (b - 5.0).abs() < 0.01, "{r} {b}");
    }

    #[test]
    fn rounded_square_from_kiro_logo() {
        let (l, t, r, b) = bounds(
            "M18.8 0H5.2A5.2 5.2 0 000 5.2v13.6A5.2 5.2 0 005.2 24h13.6a5.2 5.2 0 005.2-5.2V5.2A5.2 5.2 0 0018.8 0z",
        );
        assert!(l.abs() < 0.01 && t.abs() < 0.01);
        assert!((r - 24.0).abs() < 0.01 && (b - 24.0).abs() < 0.01);
    }

    #[test]
    fn smooth_and_quadratic_commands() {
        assert!(parse("M0 0C1 1 2 1 3 0S5 -1 6 0Q7 1 8 0T10 0Z").is_some());
    }

    #[test]
    fn malformed_is_none() {
        assert!(parse("M0 0 L x").is_none());
        assert!(parse("").is_none());
    }
}
