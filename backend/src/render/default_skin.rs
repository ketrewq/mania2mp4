//! Built-in theme, drawn in code. Used when no skin is given, and for the
//! elements a skin leaves out (osu! falls back to its own default skin there).

use std::collections::HashMap;
use std::sync::{Arc, OnceLock};

use ab_glyph::{Font, FontVec, PxScale, ScaleFont};
use tiny_skia::{FillRule, Paint, PathBuilder, Pixmap, PremultipliedColorU8, Rect, Transform};

use crate::render::assets::{DecodedAnimation, DecodedImage};
use crate::render::judgment::Judgement;
use crate::types::Rgba;

/// Column flavour, matching osu!'s `mania-note1` / `mania-note2` / `mania-noteS`.
fn colour(kind: &str) -> Rgba {
    match kind {
        "S" => Rgba(255, 204, 64, 255),
        "2" => Rgba(92, 172, 255, 255),
        _ => Rgba(240, 243, 250, 255),
    }
}

fn image(pixmap: Pixmap) -> DecodedImage {
    DecodedImage {
        pixmap: Arc::new(pixmap),
        is_hd: true,
    }
}

fn still(image: DecodedImage) -> DecodedAnimation {
    DecodedAnimation {
        frames: Arc::new(vec![image]),
    }
}

fn rounded(pixmap: &mut Pixmap, x: f32, y: f32, w: f32, h: f32, r: f32, c: Rgba) {
    let mut path = PathBuilder::new();
    path.move_to(x + r, y);
    path.line_to(x + w - r, y);
    path.quad_to(x + w, y, x + w, y + r);
    path.line_to(x + w, y + h - r);
    path.quad_to(x + w, y + h, x + w - r, y + h);
    path.line_to(x + r, y + h);
    path.quad_to(x, y + h, x, y + h - r);
    path.line_to(x, y + r);
    path.quad_to(x, y, x + r, y);
    path.close();
    let mut paint = Paint::default();
    paint.set_color_rgba8(c.0, c.1, c.2, c.3);
    paint.anti_alias = true;
    if let Some(path) = path.finish() {
        pixmap.fill_path(
            &path,
            &paint,
            FillRule::Winding,
            Transform::identity(),
            None,
        );
    }
}

pub fn note(kind: &str) -> DecodedAnimation {
    let c = colour(kind);
    let mut p = Pixmap::new(128, 44).expect("constant size");
    rounded(&mut p, 3.0, 2.0, 122.0, 40.0, 9.0, c);
    rounded(&mut p, 10.0, 8.0, 108.0, 9.0, 4.0, Rgba(255, 255, 255, 130));
    still(image(p))
}

pub fn hold_body(kind: &str) -> DecodedAnimation {
    let c = colour(kind);
    let mut p = Pixmap::new(128, 16).expect("constant size");
    let mut paint = Paint::default();
    paint.set_color_rgba8(c.0, c.1, c.2, 165);
    let rect = Rect::from_xywh(12.0, 0.0, 104.0, 16.0).expect("constant size");
    p.fill_rect(rect, &paint, Transform::identity(), None);
    still(image(p))
}

pub fn key(kind: &str, down: bool) -> DecodedImage {
    let c = colour(kind);
    let mut p = Pixmap::new(128, 125).expect("constant size");
    let base = if down { 72 } else { 30 };
    rounded(
        &mut p,
        2.0,
        0.0,
        124.0,
        135.0,
        8.0,
        Rgba(base, base, base + 8, 255),
    );
    let alpha = if down { 255 } else { 110 };
    rounded(
        &mut p,
        24.0,
        25.0,
        80.0,
        12.0,
        6.0,
        Rgba(c.0, c.1, c.2, alpha),
    );
    image(p)
}

/// Health bar background and filling, in the layout of an old-style skin.
pub fn health_bar() -> (DecodedImage, DecodedAnimation) {
    let mut frame = Pixmap::new(1360, 80).expect("constant size");
    let edge = Rgba(200, 204, 214, 255);
    rounded(&mut frame, 16.0, 16.0, 1336.0, 56.0, 10.0, edge);
    let inside = Rgba(24, 24, 30, 255);
    rounded(&mut frame, 22.0, 22.0, 1324.0, 44.0, 6.0, inside);
    let mut fill = Pixmap::new(1328, 24).expect("constant size");
    let colour = Rgba(240, 243, 250, 255);
    rounded(&mut fill, 22.0, 0.0, 1304.0, 24.0, 4.0, colour);
    (image(frame), still(image(fill)))
}

/// Column glow while a key is held; the renderer tints it.
pub fn stage_light() -> DecodedAnimation {
    let (w, h) = (16u32, 480u32);
    let mut p = Pixmap::new(w, h).expect("constant size");
    for (i, pixel) in p.pixels_mut().iter_mut().enumerate() {
        let t = (i as u32 / w) as f32 / h as f32;
        let a = (t * t * 110.0) as u8;
        *pixel = PremultipliedColorU8::from_rgba(a, a, a, a).expect("premultiplied grey");
    }
    still(image(p))
}

/// Radial flash for hits (additive).
pub fn hit_light() -> DecodedAnimation {
    let size = 160u32;
    let mut p = Pixmap::new(size, size).expect("constant size");
    for (i, pixel) in p.pixels_mut().iter_mut().enumerate() {
        let centre = size as f32 / 2.0;
        let x = (i as u32 % size) as f32 + 0.5 - centre;
        let y = (i as u32 / size) as f32 + 0.5 - centre;
        let falloff = (1.0 - (x * x + y * y).sqrt() / centre).max(0.0);
        let a = (falloff * falloff * 230.0) as u8;
        let r = (a as f32 * 0.8) as u8;
        *pixel = PremultipliedColorU8::from_rgba(r, a, a, a).expect("premultiplied tint");
    }
    still(image(p))
}

fn font() -> Option<&'static FontVec> {
    static FONT: OnceLock<Option<FontVec>> = OnceLock::new();
    FONT.get_or_init(|| {
        let root = std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".into());
        [
            "segoeuib.ttf",
            "arialbd.ttf",
            "tahomabd.ttf",
            "malgunbd.ttf",
        ]
        .iter()
        .filter_map(|file| std::fs::read(format!("{root}\\Fonts\\{file}")).ok())
        .find_map(|bytes| FontVec::try_from_vec(bytes).ok())
    })
    .as_ref()
}

fn text(value: &str, height: f32, c: Rgba) -> Option<DecodedImage> {
    let font = font()?.as_scaled(PxScale::from(height));
    let mut glyphs = Vec::new();
    let mut x = 2.0;
    for ch in value.chars() {
        let id = font.glyph_id(ch);
        glyphs.push(id.with_scale_and_position(height, ab_glyph::point(x, font.ascent() + 2.0)));
        x += font.h_advance(id);
    }
    let (w, h) = (x.ceil() as u32 + 2, (font.height() + 4.0).ceil() as u32);
    let mut p = Pixmap::new(w, h)?;
    for glyph in glyphs {
        let Some(outline) = font.outline_glyph(glyph) else {
            continue;
        };
        let bounds = outline.px_bounds();
        outline.draw(|gx, gy, coverage| {
            let px = gx as i32 + bounds.min.x as i32;
            let py = gy as i32 + bounds.min.y as i32;
            if px < 0 || py < 0 || px >= w as i32 || py >= h as i32 {
                return;
            }
            let a = coverage.clamp(0.0, 1.0);
            let scaled = |v: u8| (v as f32 * a) as u8;
            let index = (py as u32 * w + px as u32) as usize;
            if let Some(pixel) = PremultipliedColorU8::from_rgba(
                scaled(c.0),
                scaled(c.1),
                scaled(c.2),
                (255.0 * a) as u8,
            ) {
                if pixel.alpha() > p.pixels()[index].alpha() {
                    p.pixels_mut()[index] = pixel;
                }
            }
        });
    }
    Some(image(p))
}

pub fn judgement(judgement: Judgement) -> Option<DecodedAnimation> {
    let (label, c) = match judgement {
        Judgement::Max => ("MAX", Rgba(255, 236, 140, 255)),
        Judgement::Three => ("300", Rgba(255, 196, 60, 255)),
        Judgement::Two => ("200", Rgba(110, 224, 120, 255)),
        Judgement::One => ("100", Rgba(90, 170, 255, 255)),
        Judgement::Fifty => ("50", Rgba(190, 150, 210, 255)),
        Judgement::Miss => ("MISS", Rgba(255, 82, 82, 255)),
    };
    text(label, 110.0, c).map(still)
}

pub fn number_font() -> HashMap<String, DecodedImage> {
    "0123456789.,%x"
        .chars()
        .filter_map(|c| Some((c.to_string(), text(&c.to_string(), 90.0, Rgba::WHITE)?)))
        .collect()
}
