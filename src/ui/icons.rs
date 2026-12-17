//! Pixel art for the menu bar and the live Dock tile, drawn at runtime with tiny-skia.
//!
//! The Dock tile works like Activity Monitor's: a ring gauge of disk usage, with the part devblob
//! can free highlighted, the reclaimable amount in seven-segment digits and a spinner while a
//! scan runs.

use tiny_skia::{Color, FillRule, LineCap, Paint, Path, PathBuilder, Pixmap, Rect, Shader, Stroke, Transform};

fn paint(c: Color) -> Paint<'static> {
    let mut p = Paint::default();
    p.set_color(c);
    p.anti_alias = true;
    p
}

fn rgb(r: u8, g: u8, b: u8) -> Color {
    Color::from_rgba8(r, g, b, 255)
}

fn rounded_rect(x: f32, y: f32, w: f32, h: f32, r: f32) -> Path {
    let mut pb = PathBuilder::new();
    pb.move_to(x + r, y);
    pb.line_to(x + w - r, y);
    pb.quad_to(x + w, y, x + w, y + r);
    pb.line_to(x + w, y + h - r);
    pb.quad_to(x + w, y + h, x + w - r, y + h);
    pb.line_to(x + r, y + h);
    pb.quad_to(x, y + h, x, y + h - r);
    pb.line_to(x, y + r);
    pb.quad_to(x, y, x + r, y);
    pb.close();
    pb.finish().unwrap()
}

/// Arc as a polyline; angles in turns (0 = 12 o'clock, clockwise).
fn arc(cx: f32, cy: f32, r: f32, from: f32, to: f32) -> Option<Path> {
    if to - from <= 0.0005 {
        return None;
    }
    let steps = ((to - from) * 240.0).ceil().max(2.0) as usize;
    let mut pb = PathBuilder::new();
    for i in 0..=steps {
        let t = from + (to - from) * i as f32 / steps as f32;
        let a = t * std::f32::consts::TAU - std::f32::consts::FRAC_PI_2;
        let (x, y) = (cx + r * a.cos(), cy + r * a.sin());
        if i == 0 {
            pb.move_to(x, y);
        } else {
            pb.line_to(x, y);
        }
    }
    pb.finish()
}

fn stroke(px: &mut Pixmap, path: &Path, c: Color, width: f32) {
    let s = Stroke { width, line_cap: LineCap::Round, ..Default::default() };
    px.stroke_path(path, &paint(c), &s, Transform::identity(), None);
}

// Seven-segment digits: segments a b c d e f g.
fn segments(ch: char) -> &'static [u8] {
    match ch {
        '0' => b"abcdef",
        '1' => b"bc",
        '2' => b"abged",
        '3' => b"abgcd",
        '4' => b"fgbc",
        '5' => b"afgcd",
        '6' => b"afgedc",
        '7' => b"abc",
        '8' => b"abcdefg",
        '9' => b"abcdfg",
        'G' => b"afedc",
        'T' => b"fged",
        'M' => b"aecb",
        'K' => b"fgebc",
        '-' => b"g",
        _ => b"",
    }
}

/// Draw `text` centred at (cx, cy) with digit height `h`.
fn seven_seg(px: &mut Pixmap, text: &str, cx: f32, cy: f32, h: f32, c: Color) {
    let w = h * 0.5;
    let gap = h * 0.22;
    let dot_w = h * 0.18;
    let width: f32 = text.chars().map(|ch| if ch == '.' { dot_w } else { w + gap }).sum::<f32>() - gap;
    let mut x = cx - width / 2.0;
    let y = cy - h / 2.0;
    let t = h * 0.13;
    for ch in text.chars() {
        if ch == '.' {
            if let Some(p) = PathBuilder::from_circle(x + dot_w * 0.3, y + h, t * 0.62) {
                px.fill_path(&p, &paint(c), FillRule::Winding, Transform::identity(), None);
            }
            x += dot_w;
            continue;
        }
        let m = y + h / 2.0;
        for s in segments(ch) {
            let (x0, y0, x1, y1) = match s {
                b'a' => (x, y, x + w, y),
                b'b' => (x + w, y, x + w, m),
                b'c' => (x + w, m, x + w, y + h),
                b'd' => (x, y + h, x + w, y + h),
                b'e' => (x, m, x, y + h),
                b'f' => (x, y, x, m),
                b'g' => (x, m, x + w, m),
                _ => continue,
            };
            let mut pb = PathBuilder::new();
            // Shrink a little so segments don't touch, like a real display.
            let (dx, dy) = ((x1 - x0) * 0.12, (y1 - y0) * 0.12);
            pb.move_to(x0 + dx, y0 + dy);
            pb.line_to(x1 - dx, y1 - dy);
            if let Some(p) = pb.finish() {
                stroke(px, &p, c, t);
            }
        }
        x += w + gap;
    }
}

/// `91.5G`, `1.2T`, `850M` — short enough for the tile.
pub fn tile_number(bytes: u64) -> String {
    let gb = bytes as f64 / 1e9;
    if gb >= 1000.0 {
        format!("{:.1}T", gb / 1000.0)
    } else if gb >= 100.0 {
        format!("{gb:.0}G")
    } else if gb >= 1.0 {
        format!("{gb:.1}G")
    } else {
        format!("{:.0}M", bytes as f64 / 1e6)
    }
}

pub struct TileState {
    pub disk_total: u64,
    pub disk_free: u64,
    pub reclaimable: u64,
    /// Category shares of the reclaimable total, largest first (fraction, colour index).
    pub shares: Vec<f32>,
    pub scanning: bool,
    /// Animation phase 0..1 while scanning.
    pub phase: f32,
}

pub const PALETTE: [(u8, u8, u8); 6] = [(94, 234, 212), (129, 140, 248), (251, 191, 36), (244, 114, 182), (96, 165, 250), (163, 230, 53)];

/// The Dock tile, 512×512 PNG.
pub fn dock_tile(st: &TileState) -> Vec<u8> {
    let n = 512.0;
    let mut px = Pixmap::new(512, 512).unwrap();
    // Body: dark rounded square with a soft vertical gradient.
    let body = rounded_rect(36.0, 36.0, n - 72.0, n - 72.0, 96.0);
    let grad = tiny_skia::LinearGradient::new(
        tiny_skia::Point::from_xy(0.0, 36.0),
        tiny_skia::Point::from_xy(0.0, n - 36.0),
        vec![tiny_skia::GradientStop::new(0.0, rgb(40, 46, 64)), tiny_skia::GradientStop::new(1.0, rgb(14, 16, 24))],
        tiny_skia::SpreadMode::Pad,
        Transform::identity(),
    )
    .unwrap_or(Shader::SolidColor(rgb(20, 22, 30)));
    let mut bp = Paint { shader: grad, anti_alias: true, ..Default::default() };
    bp.anti_alias = true;
    px.fill_path(&body, &bp, FillRule::Winding, Transform::identity(), None);
    stroke(&mut px, &body, Color::from_rgba8(255, 255, 255, 28), 3.0);

    let (cx, cy, r) = (256.0, 238.0, 150.0);
    let used = if st.disk_total > 0 { 1.0 - st.disk_free as f32 / st.disk_total as f32 } else { 0.0 };
    let recl = if st.disk_total > 0 { (st.reclaimable as f32 / st.disk_total as f32).min(used) } else { 0.0 };
    let used_col = if used > 0.95 {
        rgb(248, 113, 113)
    } else if used > 0.85 {
        rgb(251, 191, 36)
    } else {
        rgb(74, 222, 128)
    };
    // Track
    if let Some(p) = arc(cx, cy, r, 0.0, 1.0) {
        stroke(&mut px, &p, Color::from_rgba8(255, 255, 255, 30), 34.0);
    }
    // Used part that devblob cannot free, then the reclaimable part on top of it.
    if let Some(p) = arc(cx, cy, r, 0.0, (used - recl).max(0.0)) {
        stroke(&mut px, &p, used_col, 34.0);
    }
    if let Some(p) = arc(cx, cy, r, (used - recl).max(0.0) + 0.004, used) {
        stroke(&mut px, &p, rgb(94, 234, 212), 34.0);
    }
    // Scan spinner on an outer orbit.
    if st.scanning {
        let a = st.phase;
        if let Some(p) = arc(cx, cy, r + 34.0, a, a + 0.18) {
            stroke(&mut px, &p, Color::from_rgba8(255, 255, 255, 200), 10.0);
        }
    }
    // Reclaimable amount.
    seven_seg(&mut px, &tile_number(st.reclaimable), cx, cy - 8.0, 86.0, rgb(240, 244, 255));
    // Category mini bars below the number.
    let bw = 150.0;
    let mut x = cx - bw / 2.0;
    for (i, s) in st.shares.iter().take(6).enumerate() {
        let w = (bw * s).max(4.0);
        if let Some(rect) = Rect::from_xywh(x, cy + 62.0, w - 3.0, 14.0) {
            let (r8, g8, b8) = PALETTE[i % PALETTE.len()];
            px.fill_path(
                &rounded_rect(rect.x(), rect.y(), rect.width(), rect.height(), 5.0),
                &paint(rgb(r8, g8, b8)),
                FillRule::Winding,
                Transform::identity(),
                None,
            );
        }
        x += w;
    }
    // Free space bar along the bottom.
    let (bx, by, bwid) = (120.0, 420.0, 272.0);
    px.fill_path(
        &rounded_rect(bx, by, bwid, 18.0, 9.0),
        &paint(Color::from_rgba8(255, 255, 255, 36)),
        FillRule::Winding,
        Transform::identity(),
        None,
    );
    let fw = (bwid * used).clamp(18.0, bwid);
    px.fill_path(&rounded_rect(bx, by, fw, 18.0, 9.0), &paint(used_col), FillRule::Winding, Transform::identity(), None);
    px.encode_png().unwrap_or_default()
}

/// Monochrome template icon for the menu bar (stacked disks with a sweep), 44×44 for @2x.
pub fn tray_icon_rgba(scanning: bool, phase: f32) -> (Vec<u8>, u32, u32) {
    let s = 44u32;
    let mut px = Pixmap::new(s, s).unwrap();
    let black = Color::from_rgba8(0, 0, 0, 255);
    // Three stacked platters.
    for (i, y) in [9.0f32, 19.0, 29.0].iter().enumerate() {
        let p = rounded_rect(7.0, *y, 30.0, 7.0, 3.5);
        if i == 0 {
            px.fill_path(&p, &paint(black), FillRule::Winding, Transform::identity(), None);
        } else {
            stroke(&mut px, &p, black, 2.6);
        }
    }
    if scanning {
        let x = 9.0 + 26.0 * phase;
        if let Some(p) = PathBuilder::from_circle(x, 22.5, 2.6) {
            px.fill_path(&p, &paint(black), FillRule::Winding, Transform::identity(), None);
        }
        if let Some(p) = PathBuilder::from_circle(37.0 - 26.0 * phase, 32.5, 2.6) {
            px.fill_path(&p, &paint(black), FillRule::Winding, Transform::identity(), None);
        }
    }
    (px.data().to_vec(), s, s)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_png() {
        let png = dock_tile(&TileState {
            disk_total: 500,
            disk_free: 20,
            reclaimable: 90,
            shares: vec![0.5, 0.3, 0.2],
            scanning: true,
            phase: 0.3,
        });
        assert!(png.starts_with(&[0x89, b'P', b'N', b'G']));
        assert_eq!(tile_number(91_500_000_000), "91.5G");
        assert_eq!(tile_number(1_200_000_000_000), "1.2T");
        assert_eq!(tile_number(850_000_000), "850M");
    }
}
