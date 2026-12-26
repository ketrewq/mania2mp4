//! Skin asset loader (decodes PNG bytes into RGBA pixmaps, supports @2x fallback).

use std::collections::HashMap;
use std::sync::Arc;

use image::GenericImageView;
use tiny_skia::{Pixmap, PremultipliedColorU8};

use crate::types::SkinBundle;

#[derive(Debug, Clone)]
pub struct DecodedImage {
    pub pixmap: Arc<Pixmap>,
    pub is_hd: bool,
}

#[derive(Debug, Clone)]
pub struct DecodedAnimation {
    pub frames: Arc<Vec<DecodedImage>>,
}

impl DecodedAnimation {
    pub fn frame_clamped(&self, age_ms: f64, frame_length_ms: f64) -> Option<&DecodedImage> {
        if self.frames.is_empty() {
            return None;
        }
        let index = if frame_length_ms > 0.0 {
            (age_ms.max(0.0) / frame_length_ms).floor() as usize
        } else {
            0
        };
        self.frames.get(index.min(self.frames.len() - 1))
    }

    pub fn len(&self) -> usize {
        self.frames.len()
    }

    pub fn frame_looped(&self, time_ms: f64, frame_length_ms: f64) -> Option<&DecodedImage> {
        if self.frames.is_empty() {
            return None;
        }
        let index = if frame_length_ms > 0.0 {
            (time_ms.max(0.0) / frame_length_ms).floor() as usize % self.frames.len()
        } else {
            0
        };
        self.frames.get(index)
    }
}

impl DecodedImage {
    /// logical width in skin-design pixels (pre-@2x).
    pub fn logical_width(&self) -> f32 {
        if self.is_hd {
            self.pixmap.width() as f32 / 2.0
        } else {
            self.pixmap.width() as f32
        }
    }
    pub fn logical_height(&self) -> f32 {
        if self.is_hd {
            self.pixmap.height() as f32 / 2.0
        } else {
            self.pixmap.height() as f32
        }
    }
}

pub fn decode_image(bytes: &[u8]) -> Option<Pixmap> {
    let img = image::load_from_memory(bytes).ok()?;
    let (w, h) = img.dimensions();
    let rgba = img.to_rgba8();
    let mut pix = Pixmap::new(w, h)?;
    let dst = pix.pixels_mut();
    for (i, pixel) in rgba.pixels().enumerate() {
        let [r, g, b, a] = pixel.0;
        let af = a as u32;
        let m = |c: u8| ((c as u32 * af + 127) / 255) as u8;
        dst[i] = PremultipliedColorU8::from_rgba(m(r), m(g), m(b), a)
            .unwrap_or_else(|| PremultipliedColorU8::from_rgba(0, 0, 0, 0).unwrap());
    }
    Some(pix)
}

fn strip_ext(name: &str) -> (&str, Option<&str>) {
    match name.rfind('.') {
        // Dots are legal in skin paths ("v1.2/note"); only image extensions count.
        Some(idx)
            if [".png", ".jpg", ".jpeg"]
                .iter()
                .any(|ext| name[idx..].eq_ignore_ascii_case(ext)) =>
        {
            (&name[..idx], Some(&name[idx..]))
        }
        _ => (name, None),
    }
}

pub fn load_asset(skin: &SkinBundle, name: &str) -> Option<DecodedImage> {
    // osu! treats a numbered sequence as an animation even when a static
    // placeholder exists alongside it. Prefer frame 0 so animated judgements,
    // lights and notes don't resolve to a transparent base image.
    let (stem, ext) = strip_ext(name);
    let candidates: Vec<String> = if ext.is_some() {
        vec![
            format!("{stem}-0@2x{}", ext.unwrap()),
            format!("{stem}-0{}", ext.unwrap()),
            format!("{stem}@2x{}", ext.unwrap()),
            name.to_string(),
        ]
    } else {
        vec![
            format!("{stem}-0@2x.png"),
            format!("{stem}-0.png"),
            format!("{stem}@2x.png"),
            format!("{stem}.png"),
            format!("{stem}-0@2x.jpg"),
            format!("{stem}-0.jpg"),
            format!("{stem}@2x.jpg"),
            format!("{stem}.jpg"),
            format!("{stem}-0@2x.jpeg"),
            format!("{stem}-0.jpeg"),
            format!("{stem}@2x.jpeg"),
            format!("{stem}.jpeg"),
        ]
    };

    for cand in &candidates {
        let key = cand.to_ascii_lowercase().replace('\\', "/");
        if let Some(bytes) = skin.file_map.get(&key) {
            if let Some(pix) = decode_image(bytes) {
                let is_hd = cand.to_ascii_lowercase().contains("@2x");
                return Some(DecodedImage {
                    pixmap: Arc::new(pix),
                    is_hd,
                });
            }
        }
    }
    None
}

pub fn has_file(skin: &SkinBundle, name: &str) -> bool {
    let key = name.to_ascii_lowercase().replace('\\', "/");
    skin.file_map.contains_key(&key)
}

fn load_exact(skin: &SkinBundle, candidate: &str) -> Option<DecodedImage> {
    let key = candidate.to_ascii_lowercase().replace('\\', "/");
    let bytes = skin.file_map.get(&key)?;
    let pixmap = decode_image(bytes)?;
    Some(DecodedImage {
        pixmap: Arc::new(pixmap),
        is_hd: candidate.to_ascii_lowercase().contains("@2x"),
    })
}

/// Loads all consecutively numbered frames, preferring a complete @2x sequence.
/// Falls back to the static texture when no numbered animation exists.
pub fn load_animation(skin: &SkinBundle, name: &str) -> Option<DecodedAnimation> {
    load_animation_with(skin, name, &[true, false])
}

/// For images as large as the screen: long animations use the normal-size
/// frames, because hundreds of @2x ones take more than a gigabyte.
pub fn load_large_animation(skin: &SkinBundle, name: &str) -> Option<DecodedAnimation> {
    let (stem, _) = strip_ext(name);
    let long = [format!("{stem}-30.png"), format!("{stem}-30.jpg")]
        .iter()
        .any(|frame| has_file(skin, frame));
    let sizes = if long { [false, true] } else { [true, false] };
    load_animation_with(skin, name, &sizes)
}

fn load_animation_with(skin: &SkinBundle, name: &str, sizes: &[bool]) -> Option<DecodedAnimation> {
    let (stem, explicit_ext) = strip_ext(name);
    let extensions: Vec<&str> = explicit_ext
        .map(|ext| vec![ext])
        .unwrap_or_else(|| vec![".png", ".jpg", ".jpeg"]);

    for &hd in sizes {
        for ext in &extensions {
            let mut frames = Vec::new();
            for index in 0usize.. {
                let candidate = if hd {
                    format!("{stem}-{index}@2x{ext}")
                } else {
                    format!("{stem}-{index}{ext}")
                };
                match load_exact(skin, &candidate) {
                    Some(frame) => frames.push(frame),
                    None => break,
                }
            }
            if !frames.is_empty() {
                return Some(DecodedAnimation {
                    frames: Arc::new(frames),
                });
            }
        }
    }

    load_asset(skin, name).map(|image| DecodedAnimation {
        frames: Arc::new(vec![image]),
    })
}

pub fn tint_image(image: &DecodedImage, colour: crate::types::Rgba) -> DecodedImage {
    let mut tinted = Pixmap::new(image.pixmap.width(), image.pixmap.height())
        .expect("source image dimensions are valid");
    for (dst, src) in tinted.pixels_mut().iter_mut().zip(image.pixmap.pixels()) {
        let opacity = colour.3 as u32;
        let scaled = |value: u8, by: u8| (value as u32 * by as u32 * opacity / (255 * 255)) as u8;
        *dst = PremultipliedColorU8::from_rgba(
            scaled(src.red(), colour.0),
            scaled(src.green(), colour.1),
            scaled(src.blue(), colour.2),
            scaled(src.alpha(), 255),
        )
        .unwrap_or_else(|| PremultipliedColorU8::from_rgba(0, 0, 0, 0).unwrap());
    }
    DecodedImage {
        pixmap: Arc::new(tinted),
        is_hd: image.is_hd,
    }
}

pub fn tint_animation(
    animation: &DecodedAnimation,
    colour: crate::types::Rgba,
) -> DecodedAnimation {
    let frames = animation
        .frames
        .iter()
        .map(|image| tint_image(image, colour))
        .collect();
    DecodedAnimation {
        frames: Arc::new(frames),
    }
}

/// Load digit-font glyphs for a score/combo/accuracy font prefix.
/// Filters out malformed percent/dot glyphs (seen in real skins: a 1102×40 "score-percent"
/// was breaking layout until we started rejecting glyphs wider than 2.5x the digit width).
pub fn load_number_font(skin: &SkinBundle, prefix: &str) -> HashMap<String, DecodedImage> {
    let mut map: HashMap<String, DecodedImage> = HashMap::new();
    for d in 0..10 {
        if let Some(img) = load_asset(skin, &format!("{prefix}-{d}")) {
            map.insert(d.to_string(), img);
        }
    }
    let base_w = map.get("0").map(|g| g.logical_width()).unwrap_or(40.0);
    let accept = |img: &DecodedImage| img.logical_width() <= base_w * 2.5;

    let mut try_load = |name: &str, key: &str| {
        if let Some(img) = load_asset(skin, &format!("{prefix}-{name}")) {
            if accept(&img) {
                map.insert(key.to_string(), img);
            }
        }
    };
    try_load("comma", ",");
    try_load("dot", ".");
    try_load("percent", "%");
    try_load("x", "x");
    map
}
