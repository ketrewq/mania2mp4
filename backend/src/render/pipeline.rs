//! Main rendering pipeline: orchestrates the scene, runs the replay forward,
//! computes per-note judgements, draws every frame, and writes a finished MP4
//! (via an ffmpeg child process).

use std::cell::RefCell;
use std::collections::HashMap;
use std::io::{BufWriter, Read, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::Arc;
use std::thread;
use std::time::Instant;

use rayon::prelude::*;

thread_local! {
    // worker-local scratch pixmap, reused across frames to avoid reallocating a
    // zeroed 4 MB buffer per frame.
    static SCRATCH_PIXMAP: RefCell<Option<Pixmap>> = const { RefCell::new(None) };
}
use tiny_skia::{BlendMode, Paint, Pixmap, PixmapPaint, PixmapRef, Rect, Transform};

use crate::error::{AppError, Result};
use crate::render::assets::{tint_image, DecodedAnimation, DecodedImage};
use crate::render::hud::{self, Hud, HudLayout};
use crate::render::judgment::{Judgement, ScoreState};
use crate::render::scene::{prepare_scene, PreparedScene, LEGACY_RENDER_HEIGHT};
use crate::render::simulate::{
    combo_with_hold_ticks, hold_tint, holding_changes, key_transitions, simulate, HoldState,
    NoteResult, Part,
};
use crate::render::sv::ScrollTimeline;
use crate::types::{ManiaBeatmap, OsrReplay, PlayMods, Rgba, SkinBundle};

pub struct RenderOptions {
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub scroll_speed: f32,
    pub start_time_ms: Option<f64>,
    pub end_time_ms: Option<f64>,
    pub ffmpeg_path: String,
    pub output_path: String,
    pub audio_path: Option<String>,
    /// Set to true from another thread to abort the render.
    pub cancel: Option<Arc<AtomicBool>>,
    pub progress: Option<Box<dyn Fn(RenderProgress) + Send + Sync>>,
}

#[derive(Debug, Clone)]
pub struct RenderProgress {
    pub frame: u32,
    pub total_frames: u32,
    pub elapsed_secs: f64,
    pub fps: f64,
}

#[derive(Debug, Clone, Copy)]
struct HitExplosionEvent {
    column: i32,
    time_ms: f64,
}

fn replay_accuracy(replay: &OsrReplay) -> f64 {
    let total: u32 = replay.counts.iter().sum();
    if total == 0 {
        return 1.0;
    }
    let score_v2 = uses_305_accuracy(replay);
    let weighted: f64 = Judgement::ALL
        .iter()
        .zip(replay.counts)
        .map(|(j, count)| j.accuracy_value(score_v2) * count as f64)
        .sum();
    weighted / (total as f64 * if score_v2 { 305.0 } else { 300.0 })
}

/// ScoreV2 and lazer count MAX as 305; ScoreV1 counts it like a 300.
fn uses_305_accuracy(replay: &OsrReplay) -> bool {
    replay.play_mods.score_v2 || replay.play_mods.lazer
}

/// Replay frames contain inputs but not a judgement result for each object.
/// When reconstructed object count matches the authoritative .osr totals, keep
/// as many reconstructed judgements as possible and minimally reassign only the
/// surplus classes so the displayed progression ends with the recorded totals.
fn reconcile_judgements_with_replay(results: &mut [NoteResult], replay: &OsrReplay) {
    let mut remaining = replay.counts;
    if remaining.iter().sum::<u32>() as usize != results.len() {
        return;
    }

    let mut surplus = Vec::new();
    for (result_index, result) in results.iter().enumerate() {
        let index = result.judgement.index();
        if remaining[index] > 0 {
            remaining[index] -= 1;
        } else {
            surplus.push(result_index);
        }
    }

    for result_index in surplus {
        let original = results[result_index].judgement.index();
        let replacement = (0..remaining.len())
            .filter(|&index| remaining[index] > 0)
            .min_by_key(|&index| original.abs_diff(index));
        let Some(replacement) = replacement else {
            break;
        };
        results[result_index].judgement = Judgement::ALL[replacement];
        remaining[replacement] -= 1;
    }
}

fn blit(dst: &mut Pixmap, src: &Pixmap, x: f32, y: f32, target_w: f32, target_h: f32, alpha: f32) {
    blit_ref(dst, src.as_ref(), x, y, target_w, target_h, alpha, false);
}

fn blit_ref(
    dst: &mut Pixmap,
    src: PixmapRef<'_>,
    x: f32,
    y: f32,
    target_w: f32,
    target_h: f32,
    alpha: f32,
    flip_y: bool,
) {
    let sw = src.width() as f32;
    let sh = src.height() as f32;
    if sw <= 0.0
        || sh <= 0.0
        || !x.is_finite()
        || !y.is_finite()
        || !target_w.is_finite()
        || !target_h.is_finite()
        || !alpha.is_finite()
        || target_w <= 0.001
        || target_h <= 0.001
        || alpha <= 0.0
    {
        return;
    }
    let sx = target_w / sw;
    let sy = target_h / sh;
    let paint = PixmapPaint {
        opacity: alpha.clamp(0.0, 1.0),
        blend_mode: BlendMode::SourceOver,
        quality: tiny_skia::FilterQuality::Bilinear,
    };
    let transform = if flip_y {
        Transform::from_scale(sx, -sy).post_translate(x, y + target_h)
    } else {
        Transform::from_scale(sx, sy).post_translate(x, y)
    };
    dst.draw_pixmap(0, 0, src, &paint, transform, None);
}

fn blit_flipped_y(
    dst: &mut Pixmap,
    src: &Pixmap,
    x: f32,
    y: f32,
    target_w: f32,
    target_h: f32,
    alpha: f32,
) {
    blit_ref(dst, src.as_ref(), x, y, target_w, target_h, alpha, true);
}

fn blit_vertical_source_slice(
    dst: &mut Pixmap,
    src: &Pixmap,
    source_y: u32,
    source_height: u32,
    x: f32,
    y: f32,
    target_w: f32,
    target_h: f32,
    flip_y: bool,
    alpha: f32,
) {
    if source_height == 0 || source_y >= src.height() {
        return;
    }
    let source_height = source_height.min(src.height() - source_y);
    let row_bytes = src.width() as usize * 4;
    let start = source_y as usize * row_bytes;
    let end = start + source_height as usize * row_bytes;
    let Some(slice) = PixmapRef::from_bytes(&src.data()[start..end], src.width(), source_height)
    else {
        return;
    };
    blit_ref(dst, slice, x, y, target_w, target_h, alpha, flip_y);
}

/// Draws the legacy repeated hold body without allocating a temporary pixmap.
/// Partial tiles use a full-width source-row view, so the final seam is cropped
/// rather than squashed.
fn blit_vertical_tiled(
    dst: &mut Pixmap,
    src: &Pixmap,
    x: f32,
    y: f32,
    target_w: f32,
    target_h: f32,
    flip_y: bool,
    alpha: f32,
) {
    if !x.is_finite()
        || !y.is_finite()
        || !target_h.is_finite()
        || !target_w.is_finite()
        || target_h <= 0.001
        || target_w <= 0.001
        || src.width() == 0
        || src.height() == 0
    {
        return;
    }

    let raw_tile_h = target_w * src.height() as f32 / src.width() as f32;
    if !raw_tile_h.is_finite() || raw_tile_h <= 0.0 {
        return;
    }
    // A malformed skin can provide an extremely wide, one-pixel-high body.
    // Repeating a sub-pixel tile across a lane can otherwise require tens of
    // thousands of draw calls for one hold in one frame. Below one output pixel
    // there is no visible seam to preserve, so one pixel is the safe minimum.
    let tile_h = raw_tile_h.max(1.0);
    let raw_top = y;
    let raw_bottom = y + target_h;
    let visible_top = raw_top.max(0.0);
    let visible_bottom = raw_bottom.min(dst.height() as f32);
    if visible_bottom <= visible_top {
        return;
    }
    let source_h = src.height() as f32;

    for (from, to) in tile_segments(
        raw_top,
        raw_bottom,
        tile_h,
        flip_y,
        visible_top,
        visible_bottom,
    ) {
        // Distance of the segment from the start of its tile, in source rows.
        let (tile_from, tile_to) = if flip_y {
            let index = ((raw_bottom - (from + to) * 0.5) / tile_h).floor();
            let start = raw_bottom - index * tile_h;
            (start - to, start - from)
        } else {
            let index = (((from + to) * 0.5 - raw_top) / tile_h).floor();
            let start = raw_top + index * tile_h;
            (from - start, to - start)
        };
        let source_start = (tile_from / tile_h * source_h).clamp(0.0, source_h - 1.0) as u32;
        let source_end = ((tile_to / tile_h * source_h).ceil() as u32).min(src.height());
        blit_vertical_source_slice(
            dst,
            src,
            source_start,
            source_end.saturating_sub(source_start).max(1),
            x,
            from,
            target_w,
            to - from,
            flip_y,
            alpha,
        );
    }
}

/// Visible pieces of an area filled with tiles from its top (or bottom) edge.
fn tile_segments(
    top: f32,
    bottom: f32,
    tile_h: f32,
    from_bottom: bool,
    visible_top: f32,
    visible_bottom: f32,
) -> Vec<(f32, f32)> {
    let distance = |y: f32| if from_bottom { bottom - y } else { y - top };
    let (near, far) = if from_bottom {
        (distance(visible_bottom), distance(visible_top))
    } else {
        (distance(visible_top), distance(visible_bottom))
    };
    let first = (near / tile_h).floor().max(0.0) as i64;
    let last = (far / tile_h).ceil() as i64;
    (first..last)
        .filter_map(|index| {
            // Edges come from the index, so neighbours share them exactly.
            let start = (index as f32 * tile_h).max(near);
            let end = ((index + 1) as f32 * tile_h).min(far);
            let segment = if from_bottom {
                (bottom - end, bottom - start)
            } else {
                (top + start, top + end)
            };
            (segment.1 - segment.0 > 0.001).then_some(segment)
        })
        .collect()
}

fn blit_additive(
    dst: &mut Pixmap,
    src: &Pixmap,
    x: f32,
    y: f32,
    target_w: f32,
    target_h: f32,
    alpha: f32,
) {
    let sw = src.width() as f32;
    let sh = src.height() as f32;
    if sw <= 0.0
        || sh <= 0.0
        || !x.is_finite()
        || !y.is_finite()
        || !target_w.is_finite()
        || !target_h.is_finite()
        || !alpha.is_finite()
        || target_w <= 0.001
        || target_h <= 0.001
        || alpha <= 0.0
    {
        return;
    }
    let sx = target_w / sw;
    let sy = target_h / sh;
    let paint = PixmapPaint {
        opacity: alpha.clamp(0.0, 1.0),
        blend_mode: BlendMode::Plus,
        quality: tiny_skia::FilterQuality::Bilinear,
    };
    let transform = Transform::from_scale(sx, sy).post_translate(x, y);
    dst.draw_pixmap(0, 0, src.as_ref(), &paint, transform, None);
}

fn fill_rect_rgba(dst: &mut Pixmap, rect: Rect, rgba: Rgba, blend: BlendMode) {
    if !rect.width().is_finite()
        || !rect.height().is_finite()
        || rect.width() <= 0.001
        || rect.height() <= 0.001
        || rgba.3 == 0
    {
        return;
    }
    let mut paint = Paint::default();
    paint.set_color_rgba8(rgba.0, rgba.1, rgba.2, rgba.3);
    paint.blend_mode = blend;
    dst.fill_rect(rect, &paint, Transform::identity(), None);
}

/// Legacy mania pieces are positioned by an edge, not by their centre.
///
/// In downscroll the bottom of a tap/head sprite is the scrolling position. In
/// upscroll its top is the scrolling position. Stable places hold tails the same
/// way (seen in a screen recording), unlike lazer's `LegacyHoldNoteTailPiece`.
fn legacy_piece_top_y(position_y: f32, piece_height: f32, scroll_direction_down: bool) -> f32 {
    if scroll_direction_down {
        position_y - piece_height
    } else {
        position_y
    }
}

fn legacy_doubled_alpha(Rgba(r, g, b, a): Rgba) -> Rgba {
    Rgba(r, g, b, a.saturating_mul(2))
}

fn render_static_layers(pixmap: &mut Pixmap, scene: &PreparedScene) {
    let w = pixmap.width() as f32;
    let h = pixmap.height() as f32;
    let layout = &scene.layout;
    let assets = &scene.assets;

    fill_rect_rgba(
        pixmap,
        Rect::from_xywh(0.0, 0.0, w, h).unwrap(),
        Rgba(0, 0, 0, 255),
        BlendMode::Source,
    );
    if let Some(bg) = &scene.background {
        let source_aspect = bg.pixmap.width() as f32 / bg.pixmap.height().max(1) as f32;
        let target_aspect = w / h.max(1.0);
        let (draw_w, draw_h) = if source_aspect > target_aspect {
            (h * source_aspect, h)
        } else {
            (w, w / source_aspect.max(0.001))
        };
        blit(
            pixmap,
            bg.pixmap.as_ref(),
            (w - draw_w) * 0.5,
            (h - draw_h) * 0.5,
            draw_w,
            draw_h,
            0.25,
        );
        fill_rect_rgba(
            pixmap,
            Rect::from_xywh(0.0, 0.0, w, h).unwrap(),
            Rgba(0, 0, 0, 140),
            BlendMode::SourceOver,
        );
    }

    // Between two playfields there's only room for narrow borders; side artwork
    // would cover the neighbouring columns, so it stays on the outside.
    let gap = match layout.stages.as_slice() {
        [first, second, ..] => second.x - (first.x + first.width),
        _ => 0.0,
    };
    let last_stage = layout.stages.len() - 1;
    for (index, stage) in layout.stages.iter().enumerate() {
        if let Some(left) = &assets.stage_left {
            let target_h = layout.stage_height;
            let target_w = target_h * left.logical_width() / left.logical_height().max(1.0);
            if index == 0 || target_w <= gap {
                blit(
                    pixmap,
                    left.pixmap.as_ref(),
                    stage.x - target_w,
                    layout.stage_y,
                    target_w,
                    target_h,
                    1.0,
                );
            }
        }
        if let Some(right) = &assets.stage_right {
            let target_h = layout.stage_height;
            let target_w = target_h * right.logical_width() / right.logical_height().max(1.0);
            if index == last_stage || target_w <= gap {
                blit(
                    pixmap,
                    right.pixmap.as_ref(),
                    stage.x + stage.width,
                    layout.stage_y,
                    target_w,
                    target_h,
                    1.0,
                );
            }
        }
    }

    for col in 0..layout.key_count as usize {
        if let Some(rect) = Rect::from_xywh(
            layout.column_x[col],
            layout.stage_y,
            layout.column_width[col],
            layout.stage_height,
        ) {
            fill_rect_rgba(
                pixmap,
                rect,
                legacy_doubled_alpha(layout.colour_column[col]),
                BlendMode::SourceOver,
            );
        }
    }
    for (stage, boundary) in layout.stages.iter().flat_map(|stage| {
        (stage.first_column..=stage.first_column + stage.columns).map(move |b| (stage, b))
    }) {
        let line_w = layout.column_line_width[boundary];
        if line_w <= 0.0 {
            continue;
        }
        let x = if boundary == stage.first_column {
            stage.x
        } else if boundary == stage.first_column + stage.columns {
            stage.x + stage.width - line_w
        } else {
            layout.column_x[boundary] - layout.column_spacing[boundary - 1] * 0.5 - line_w * 0.5
        };
        if let Some(rect) = Rect::from_xywh(x, layout.stage_y, line_w, layout.stage_height) {
            fill_rect_rgba(
                pixmap,
                rect,
                legacy_doubled_alpha(layout.colour_column_line),
                BlendMode::SourceOver,
            );
        }
    }
}

/// Animated notes run at 60 frames per second, whatever AnimationFramerate says.
const NOTE_FRAME_MS: f64 = 1000.0 / 60.0;

fn draw_hit_target(pixmap: &mut Pixmap, scene: &PreparedScene) {
    let layout = &scene.layout;
    for stage in &layout.stages {
        if let Some(hint) = &scene.assets.stage_hint {
            const LEGACY_HINT_Y_SCALE: f32 = 0.9 * 1.6025;
            let hint_h = hint.logical_height() * layout.viewport_scale * LEGACY_HINT_Y_SCALE;
            blit(
                pixmap,
                hint.pixmap.as_ref(),
                stage.x,
                layout.hit_y - hint_h * 0.5,
                stage.width,
                hint_h,
                1.0,
            );
        }
        if layout.judgement_line_enabled && layout.judgement_line_thickness > 0.0 {
            let Rgba(r, g, b, a) = layout.colour_judgement_line;
            let line_colour = Rgba(r, g, b, (a as f32 * 0.9).round() as u8);
            if let Some(rect) = Rect::from_xywh(
                stage.x,
                layout.hit_y - layout.judgement_line_thickness * 0.5,
                stage.width,
                layout.judgement_line_thickness,
            ) {
                fill_rect_rgba(pixmap, rect, line_colour, BlendMode::SourceOver);
            }
        }
    }
}

fn number_to_string(value: f64, digits: usize) -> String {
    if digits == 0 {
        format!("{}", value.round() as i64)
    } else {
        format!("{:0>1$}", value.round() as i64, digits)
    }
}

fn measure_number_glyphs(
    font: &HashMap<String, DecodedImage>,
    text: &str,
    target_height: f32,
    overlap: f32,
) -> (f32, f32) {
    let mut width = 0.0_f32;
    let mut max_h = 0.0_f32;
    let mut count = 0usize;
    for c in text.chars() {
        let key = c.to_string();
        if let Some(img) = font.get(&key) {
            let scale = target_height / img.logical_height().max(1.0);
            width += img.logical_width() * scale;
            max_h = max_h.max(img.logical_height() * scale);
            count += 1;
        }
    }
    if count > 1 {
        // overlap is declared in skin-design px; scale it proportionally to the glyph height
        width -= overlap * (count as f32 - 1.0);
    }
    (width.max(0.0), max_h)
}

fn draw_number(
    dst: &mut Pixmap,
    font: &HashMap<String, DecodedImage>,
    text: &str,
    x: f32,
    y: f32,
    target_height: f32,
    overlap: f32,
    alpha: f32,
) -> f32 {
    let mut cursor = x;
    let mut drawn = 0usize;
    for c in text.chars() {
        let key = c.to_string();
        if let Some(img) = font.get(&key) {
            let scale = target_height / img.logical_height().max(1.0);
            let w = img.logical_width() * scale;
            let h = img.logical_height() * scale;
            if drawn > 0 {
                cursor -= overlap;
            }
            blit(dst, img.pixmap.as_ref(), cursor, y, w, h, alpha);
            cursor += w;
            drawn += 1;
        }
    }
    cursor - x
}

fn draw_number_with_vertical_scale(
    dst: &mut Pixmap,
    font: &HashMap<String, DecodedImage>,
    text: &str,
    x: f32,
    centre_y: f32,
    base_height: f32,
    overlap: f32,
    vertical_scale: f32,
    alpha: f32,
) -> f32 {
    let mut cursor = x;
    let mut drawn = 0usize;
    for c in text.chars() {
        if let Some(img) = font.get(&c.to_string()) {
            let base_scale = base_height / img.logical_height().max(1.0);
            let width = img.logical_width() * base_scale;
            let height = base_height * vertical_scale;
            if drawn > 0 {
                cursor -= overlap;
            }
            blit(
                dst,
                img.pixmap.as_ref(),
                cursor,
                centre_y - height * 0.5,
                width,
                height,
                alpha,
            );
            cursor += width;
            drawn += 1;
        }
    }
    cursor - x
}

fn hit_explosion_alpha(age_ms: f64) -> f32 {
    if age_ms < 0.0 || age_ms >= 200.0 {
        0.0
    } else if age_ms < 80.0 {
        (age_ms / 80.0) as f32
    } else {
        (1.0 - (age_ms - 80.0) / 120.0).clamp(0.0, 1.0) as f32
    }
}

fn hit_explosion_frame<'a>(
    animation: &'a DecodedAnimation,
    age_ms: f64,
) -> Option<&'a DecodedImage> {
    let frame_length = (170.0 / animation.len().max(1) as f64).max(1000.0 / 60.0);
    animation.frame_clamped(age_ms, frame_length)
}

/// Mirrors LegacyBodyPiece's lighting lifecycle: the hold light starts at the
/// actual successful press, fades in for 80ms, and fades out for 120ms after
/// release (or after the hold ends). The animation itself keeps advancing
/// during the fade-out.
fn hold_light_state(started_at: f64, stopped_at: f64, current_time_ms: f64) -> Option<(f64, f32)> {
    if current_time_ms < started_at {
        return None;
    }
    let animation_age = current_time_ms - started_at;
    if current_time_ms < stopped_at {
        return Some((animation_age, (animation_age / 80.0).clamp(0.0, 1.0) as f32));
    }

    let fade_age = current_time_ms - stopped_at;
    if fade_age >= 120.0 {
        return None;
    }

    let alpha_at_stop = ((stopped_at - started_at) / 80.0).clamp(0.0, 1.0);
    let alpha = alpha_at_stop * (1.0 - fade_age / 120.0);
    Some((animation_age, alpha as f32))
}

fn results_missed_head(results: &[NoteResult], cursor: usize, note_index: usize) -> bool {
    results[..cursor.min(results.len())]
        .iter()
        .rev()
        .take(256)
        .any(|r| r.note_index == note_index && r.judgement == Judgement::Miss)
}

/// Hidden / Fade In: part of the playfield where notes can't be seen. The
/// covered area grows with combo (`ManiaModHidden`: 160 + combo/2, up to 400,
/// of 768 units) and has a soft edge.
#[derive(Debug, Clone, Copy)]
struct NoteCover {
    /// Covers the side notes are hit on.
    hidden: bool,
    /// Covers the side notes appear from.
    fade_in: bool,
}

impl NoteCover {
    fn is_active(self) -> bool {
        self.hidden || self.fade_in
    }

    fn apply(
        self,
        pixmap: &mut Pixmap,
        before: &[u8],
        layout: &crate::render::scene::ManiaLayout,
        combo: u32,
    ) {
        let coverage = (160.0 + combo as f32 * 0.5).min(400.0) / LEGACY_RENDER_HEIGHT;
        let distance = layout.scroll_length_px.max(1.0);
        let row_bytes = pixmap.width() as usize * 4;
        let rows = pixmap.data_mut().chunks_exact_mut(row_bytes);
        for (y, (row, old)) in rows.zip(before.chunks_exact(row_bytes)).enumerate() {
            // 0 at the hit target, 1 where notes appear.
            let from_target = (layout.hit_y - y as f32).abs() / distance;
            let past_target = (y as f32 > layout.hit_y) == layout.scroll_direction_down;
            let edge = |position: f32| ((position - coverage) / 0.25).clamp(0.0, 1.0);
            let mut visible: f32 = 1.0;
            if self.hidden {
                visible = visible.min(if past_target { 0.0 } else { edge(from_target) });
            }
            if self.fade_in && !past_target {
                visible = visible.min(edge(1.0 - from_target));
            }
            if visible < 1.0 {
                for (new, &old) in row.iter_mut().zip(old) {
                    *new = (old as f32 + (*new as f32 - old as f32) * visible) as u8;
                }
            }
        }
    }
}

#[derive(Clone, Copy)]
struct ComboView {
    /// Time since the counter last changed.
    age_ms: f64,
    /// 0 is the font's own colour, 1 the skin's ColourHold.
    hold_tint: f32,
}

/// How long a key still looks pressed after its release, and how long the light
/// above it takes to fade. Both measured in a screen recording of stable.
const KEY_RELEASE_MS: f64 = 80.0;
const LIGHT_FADE_MS: f64 = 125.0;

/// The counter on screen runs after the real score: osu! closes a quarter of the
/// gap every 1/60 s (measured in a screen recording).
fn rolling_scores(scores: impl Iterator<Item = f64>, fps: u32) -> Vec<f64> {
    let keep = 0.75f64.powf(60.0 / f64::from(fps));
    let mut shown: Option<f64> = None;
    scores
        .map(|score| {
            let gap = score - shown.unwrap_or(score);
            let next = if gap.abs() < 1.0 {
                score
            } else {
                score - gap * keep
            };
            *shown.insert(next)
        })
        .collect()
}

/// Left edge, top, digit height and overlap of the accuracy text.
fn accuracy_position(scene: &PreparedScene, w: f32, text: &str) -> (f32, f32, f32, f32) {
    let (layout, font) = (&scene.layout, &scene.assets.score_font);
    let digit = reference_glyph_height(font, 40.0) * 0.96 * layout.viewport_scale;
    let height = digit * 0.6;
    let overlap = layout.score_overlap * (0.6 * 0.96) * layout.viewport_scale;
    let (width, _) = measure_number_glyphs(font, text, height, overlap);
    let x = w - 10.0 * layout.viewport_scale - width;
    (x, digit + 4.7 * layout.viewport_scale, height, overlap)
}

fn hud_layout(scene: &PreparedScene, width: f32) -> HudLayout {
    let (accuracy_left, top, height, _) = accuracy_position(scene, width, "100.00%");
    let stage = scene.layout.stages.last();
    HudLayout {
        unit: scene.layout.viewport_scale,
        stage_right: stage.map_or(width * 0.5, |stage| stage.x + stage.width),
        accuracy_left,
        accuracy_centre: top + height * 0.5,
    }
}

/// Render a full frame into the pixmap.
fn render_frame(
    pixmap: &mut Pixmap,
    static_layers: &[u8],
    scene: &PreparedScene,
    timeline: &ScrollTimeline,
    beatmap: &ManiaBeatmap,
    results: &[NoteResult],
    hit_explosions: &[HitExplosionEvent],
    key_transitions: &[Vec<(f64, bool)>],
    consumed_times: &[f64],
    holds: &[HoldState],
    note_cover: NoteCover,
    current_time_ms: f64,
    result_cursor: usize,
    score_state: &ScoreState,
    combo_view: ComboView,
    hud: &Hud,
    hud_layout: &HudLayout,
    frame: usize,
) {
    pixmap.data_mut().copy_from_slice(static_layers);
    hud.draw_health(pixmap, hud_layout, frame, current_time_ms);
    let w = pixmap.width() as f32;
    let layout = &scene.layout;
    let assets = &scene.assets;

    // Held-column light. On release stable fades and vertically collapses it
    // into the configured LightPosition.
    for col in 0..layout.key_count.max(0) as usize {
        let Some(animation) = assets.stage_lights.get(col).and_then(Option::as_ref) else {
            continue;
        };
        let Some(transitions) = key_transitions.get(col) else {
            continue;
        };
        let transition_index = transitions.partition_point(|(time, _)| *time <= current_time_ms);
        let Some(&(changed_at, pressed)) = transition_index
            .checked_sub(1)
            .and_then(|index| transitions.get(index))
        else {
            continue;
        };
        let (alpha, vertical_scale) = if pressed {
            (1.0, 1.0)
        } else {
            let age = current_time_ms - changed_at;
            if !(0.0..LIGHT_FADE_MS).contains(&age) {
                continue;
            }
            let remaining = (1.0 - age / LIGHT_FADE_MS) as f32;
            (remaining, remaining)
        };
        let Some(frame) = animation.frame_looped(current_time_ms, layout.light_frame_ms) else {
            continue;
        };
        let width = layout.column_width[col];
        let height = frame.logical_height() * layout.viewport_scale * vertical_scale;
        let y = if layout.scroll_direction_down {
            layout.light_position_y - height
        } else {
            layout.light_position_y
        };
        blit(
            pixmap,
            frame.pixmap.as_ref(),
            layout.column_x[col],
            y,
            width,
            height,
            alpha,
        );
    }

    // The target is above column lights, but below barlines, keys and notes.
    draw_hit_target(pixmap, scene);

    // ---- 1. Barlines
    let cur_pos = timeline.position_at(current_time_ms);
    let time_range = layout.time_range_ms as f64;
    let scroll_len = layout.scroll_length_px as f64;
    if layout.barline_height <= 0.0 {
        // skin disabled barlines entirely — skip the loop
    } else {
        for tp in &beatmap.timing_points {
            if tp.inherited {
                continue;
            }
            // barline at each measure (every `meter` beats)
            let beat_len = tp.beat_length;
            if beat_len <= 0.0 || !beat_len.is_finite() {
                continue;
            }
            let bar_len = beat_len * tp.meter.max(1) as f64;
            let window_earliest = current_time_ms - 500.0;
            let window_latest = current_time_ms + time_range * 1.1;
            // start at tp.time_ms + k*bar_len such that it's within the window
            let start_k = ((window_earliest - tp.time_ms) / bar_len).floor() as i64;
            let end_k = ((window_latest - tp.time_ms) / bar_len).ceil() as i64;
            for k in start_k.max(0)..=end_k {
                let t = tp.time_ms + k as f64 * bar_len;
                if t < 0.0 {
                    continue;
                }
                // stop if a later non-inherited timing point already started
                if let Some(next) = beatmap
                    .timing_points
                    .iter()
                    .filter(|p| !p.inherited && p.time_ms > tp.time_ms)
                    .find(|p| t >= p.time_ms)
                {
                    if t >= next.time_ms {
                        break;
                    }
                }
                let pos = timeline.position_at(t);
                let delta = pos - cur_pos;
                let direction = if layout.scroll_direction_down {
                    -1.0
                } else {
                    1.0
                };
                let y = layout.hit_y + direction * (delta / time_range) as f32 * scroll_len as f32;
                if y < layout.stage_y || y > layout.stage_y + layout.stage_height {
                    continue;
                }
                let bar_h = layout.barline_height.max(1.0);
                for stage in &layout.stages {
                    if let Some(rect) = Rect::from_xywh(stage.x, y, stage.width, bar_h) {
                        fill_rect_rgba(pixmap, rect, layout.colour_barline, BlendMode::SourceOver);
                    }
                }
            }
        }
    }

    // Helper to draw the key area in the skin-selected layer.
    let draw_keys = |pixmap: &mut Pixmap| {
        for i in 0..layout.key_count {
            let col = i as usize;
            let col_x = layout.column_x[col];
            let col_w = layout.column_width[col];
            let is_down = key_transitions.get(i as usize).is_some_and(|transitions| {
                let next = transitions.partition_point(|(time, _)| *time <= current_time_ms);
                next.checked_sub(1).is_some_and(|last| {
                    let (changed_at, pressed) = transitions[last];
                    pressed || current_time_ms - changed_at < KEY_RELEASE_MS
                })
            });
            let img = if is_down {
                assets.key_down[col]
                    .as_ref()
                    .or(assets.key_up[col].as_ref())
            } else {
                assets.key_up[col].as_ref()
            };
            if let Some(img) = img {
                // Only the width follows the column. Scaling the height along with it
                // would put the line drawn in many key images at a different height
                // in every column (LegacyKeyArea: RelativeSizeAxes = X).
                let key_h = img.logical_height() * layout.viewport_scale;
                // LegacyKeyArea is anchored to the edge of the full column.
                // It is intentionally *not* inside HitTargetInsetContainer:
                // only notes, the hit target and hit explosions are inset to
                // HitPosition. Transparent padding in many legacy key images
                // positions the visible receptor relative to the stage edge.
                let key_y = if layout.scroll_direction_down {
                    layout.stage_y + layout.stage_height - key_h
                } else {
                    layout.stage_y
                };
                blit(pixmap, img.pixmap.as_ref(), col_x, key_y, col_w, key_h, 1.0);
            }
        }
    };

    // Keys UNDER notes (drawn before note layer) — skin config driven.
    if layout.keys_under_notes {
        draw_keys(pixmap);
    }

    // ---- 4. Notes
    let ms_per_pos_unit = time_range / scroll_len; // pixels per pos-unit
    let _ = ms_per_pos_unit;
    let under_notes = note_cover.is_active().then(|| pixmap.data().to_vec());
    for (ni, obj) in beatmap.hit_objects.iter().enumerate() {
        // skip notes that are fully in the past (judged and gone)
        // tap: skip once current_time > judgement_time + small grace (and past start)
        // hold: skip once current_time > end_time_ms
        let consumed_at = consumed_times
            .get(ni)
            .copied()
            .unwrap_or(obj.start_time_ms + 200.0);
        if obj.is_hold {
            // Completed holds vanish; dropped or missed ones scroll away.
            if holds[ni].finished_at.is_some_and(|t| current_time_ms >= t) {
                continue;
            }
        } else {
            if current_time_ms >= consumed_at {
                continue;
            }
        }

        // early-out if far in the future (more than time_range ahead at current multiplier)
        let head_pos = timeline.position_at(obj.start_time_ms);
        if head_pos - cur_pos > time_range * 1.5 {
            continue;
        }

        let direction = if layout.scroll_direction_down {
            -1.0
        } else {
            1.0
        };
        let y_at = |pos: f64| {
            layout.hit_y + direction * ((pos - cur_pos) / time_range) as f32 * scroll_len as f32
        };
        let head_y = y_at(head_pos);
        let col = obj.column.max(0) as usize;
        if col >= layout.column_x.len() {
            continue;
        }
        let col_x = layout.column_x[col];
        let col_w = layout.column_width[col];

        // Gone past the bottom (or top) of the screen for good.
        let last_y = y_at(timeline.position_at(obj.end_time_ms));
        let margin = layout.stage_height * 0.25;
        if last_y < -margin && !layout.scroll_direction_down
            || last_y > layout.stage_height + margin && layout.scroll_direction_down
        {
            continue;
        }

        if obj.is_hold {
            let tail_y = last_y;
            // While held, the head stays on the target and the body shrinks into
            // it. Once dropped, the note is cut where it was let go and scrolls
            // on, dimmed (DrawableHoldNote.sizingContainer / missingStartTime).
            let hold = &holds[ni];
            let broken = hold.broken_at.filter(|&t| current_time_ms >= t);
            let held_until = match (hold.head_hit, broken) {
                (Some(_), Some(t)) => Some(t),
                (Some(hit), None) if current_time_ms >= hit => Some(current_time_ms),
                _ => None,
            };
            let drawn_head_y = match held_until {
                Some(t) if t >= obj.start_time_ms => {
                    y_at(timeline.position_at(t.min(obj.end_time_ms)))
                }
                _ => head_y,
            };
            let head_missed =
                hold.head_hit.is_none() && results_missed_head(results, result_cursor, ni);
            // Colour4.DarkGray in ppy/osu.
            let opacity = if broken.is_some() || head_missed {
                0.66
            } else {
                1.0
            };
            let holding_since = hold
                .segments
                .iter()
                .find(|(from, to)| (*from..*to).contains(&current_time_ms))
                .map(|segment| segment.0);

            let frame = |animation: &'_ Option<DecodedAnimation>| {
                animation
                    .as_ref()
                    .and_then(|a| a.frame_looped(current_time_ms, NOTE_FRAME_MS).cloned())
            };
            let head_img = frame(&assets.note_hold_heads[col]);
            let head_img = head_img.as_ref();
            let body_img = assets.note_hold_bodies[col].as_ref().and_then(|animation| {
                if let Some(since) = holding_since {
                    animation.frame_looped(current_time_ms - since, 30.0)
                } else {
                    animation.frames.first()
                }
            });
            let tail_img = frame(&assets.note_hold_tails[col]);
            let tail_img = tail_img.as_ref();

            // body: spans from tail_y (top) up to drawn_head_y (bottom)
            // osu! positions the body half-way underneath both cap sprites.
            // Drawing the caps over that overlap produces the seamless
            // half-note/body/half-note appearance used by legacy mania skins.
            let head_geometry = head_img.map(|head| {
                let height = layout.width_for_note_height_scale * head.logical_height()
                    / head.logical_width().max(1.0);
                let top = legacy_piece_top_y(drawn_head_y, height, layout.scroll_direction_down);
                (top, height, top + height * 0.5)
            });
            let tail_geometry = tail_img.map(|tail| {
                let height = layout.width_for_note_height_scale * tail.logical_height()
                    / tail.logical_width().max(1.0);
                let top = legacy_piece_top_y(tail_y, height, layout.scroll_direction_down);
                (top, height, top + height * 0.5)
            });

            if let Some(body) = body_img {
                let head_centre = head_geometry.map(|g| g.2).unwrap_or(drawn_head_y);
                let tail_centre = tail_geometry.map(|g| g.2).unwrap_or(tail_y);
                let body_top = tail_centre.min(head_centre);
                let body_bottom = tail_centre.max(head_centre);
                let body_h = body_bottom - body_top;
                if body_h > 0.0 {
                    if layout.stretch_bodies[col] {
                        if layout.scroll_direction_down {
                            blit(
                                pixmap,
                                body.pixmap.as_ref(),
                                col_x,
                                body_top,
                                col_w,
                                body_h,
                                opacity,
                            );
                        } else {
                            blit_flipped_y(
                                pixmap,
                                body.pixmap.as_ref(),
                                col_x,
                                body_top,
                                col_w,
                                body_h,
                                opacity,
                            );
                        }
                    } else {
                        blit_vertical_tiled(
                            pixmap,
                            body.pixmap.as_ref(),
                            col_x,
                            body_top,
                            col_w,
                            body_h,
                            !layout.scroll_direction_down,
                            opacity,
                        );
                    }
                }
            }

            if let (Some(tail), Some((tail_top, tail_h, _))) = (tail_img, tail_geometry) {
                if layout.scroll_direction_down == layout.flip_tails[col] {
                    blit_flipped_y(
                        pixmap,
                        tail.pixmap.as_ref(),
                        col_x,
                        tail_top,
                        col_w,
                        tail_h,
                        opacity,
                    );
                } else {
                    blit(
                        pixmap,
                        tail.pixmap.as_ref(),
                        col_x,
                        tail_top,
                        col_w,
                        tail_h,
                        opacity,
                    );
                }
            }
            if let (Some(head), Some((head_top, head_h, _))) = (head_img, head_geometry) {
                if layout.scroll_direction_down {
                    blit(
                        pixmap,
                        head.pixmap.as_ref(),
                        col_x,
                        head_top,
                        col_w,
                        head_h,
                        opacity,
                    );
                } else {
                    blit_flipped_y(
                        pixmap,
                        head.pixmap.as_ref(),
                        col_x,
                        head_top,
                        col_w,
                        head_h,
                        opacity,
                    );
                }
            }
        } else {
            if let Some(img) = assets.note_imgs[col]
                .as_ref()
                .and_then(|a| a.frame_looped(current_time_ms, NOTE_FRAME_MS))
            {
                let lw = img.logical_width().max(1.0);
                let lh = img.logical_height().max(1.0);
                let note_h = layout.width_for_note_height_scale * lh / lw;
                let note_top = legacy_piece_top_y(head_y, note_h, layout.scroll_direction_down);
                if layout.scroll_direction_down {
                    blit(
                        pixmap,
                        img.pixmap.as_ref(),
                        col_x,
                        note_top,
                        col_w,
                        note_h,
                        1.0,
                    );
                } else {
                    blit_flipped_y(
                        pixmap,
                        img.pixmap.as_ref(),
                        col_x,
                        note_top,
                        col_w,
                        note_h,
                        1.0,
                    );
                }
            }
        }
    }

    if let Some(before) = under_notes {
        note_cover.apply(pixmap, &before, layout, score_state.combo);
    }

    // ---- 5. Keys (only if they were not already drawn under the notes)
    if !layout.keys_under_notes {
        draw_keys(pixmap);
    }

    // The bottom sprite is a foreground element in osu!, rendered at native
    // legacy scale and centred on the stage (never stretched to stage width).
    if let Some(bottom) = assets
        .stage_bottom
        .as_ref()
        .and_then(|a| a.frame_looped(current_time_ms, assets.stage_frame_ms))
    {
        let bw = bottom.logical_width() * layout.skin_scale;
        let bh = bottom.logical_height() * layout.skin_scale;
        let by = if layout.scroll_direction_down {
            layout.stage_y + layout.stage_height - bh
        } else {
            layout.stage_y
        };
        for stage in &layout.stages {
            blit(
                pixmap,
                bottom.pixmap.as_ref(),
                stage.x + stage.width * 0.5 - bw * 0.5,
                by,
                bw,
                bh,
                1.0,
            );
        }
    }

    // Long-note lighting belongs to the same hit-target inset layer as normal
    // hit explosions. Its geometric centre is always the exact intersection
    // of the lane centre and HitPosition; LightPosition only applies to the
    // separate mania-stage-light column background.
    if let Some(animation) = assets.lighting_l.as_ref() {
        let frame_length = (170.0 / animation.len().max(1) as f64).max(1000.0 / 60.0);
        for (note_index, object) in beatmap.hit_objects.iter().enumerate() {
            let column = object.column.max(0) as usize;
            if column >= layout.column_x.len() {
                continue;
            }
            let Some((animation_age, alpha)) = holds[note_index]
                .segments
                .iter()
                .rev()
                .find_map(|&(from, to)| hold_light_state(from, to, current_time_ms))
            else {
                continue;
            };
            let Some(frame) = animation.frame_looped(animation_age, frame_length) else {
                continue;
            };

            let scale = layout.lighting_l_scale.get(column).copied().unwrap_or(1.0);
            let width = frame.logical_width() * layout.viewport_scale * scale;
            let height = frame.logical_height() * layout.viewport_scale * scale;
            let centre_x = layout.column_x[column] + layout.column_width[column] * 0.5;
            blit_additive(
                pixmap,
                frame.pixmap.as_ref(),
                centre_x - width * 0.5,
                layout.hit_y - height * 0.5,
                width,
                height,
                alpha,
            );
        }
    }

    // Per-column legacy hit explosions restart on each successful hit. They
    // are not a key-held light and must continue their 200ms animation after
    // the key is released.
    if let Some(animation) = assets.lighting_n.as_ref() {
        let end = hit_explosions.partition_point(|event| event.time_ms <= current_time_ms);
        let mut drawn_columns = 0u32;
        for event in hit_explosions[..end].iter().rev() {
            let age_ms = current_time_ms - event.time_ms;
            if age_ms >= 200.0 {
                break;
            }
            let bit = 1u32.checked_shl(event.column.max(0) as u32).unwrap_or(0);
            if bit == 0 || drawn_columns & bit != 0 {
                continue;
            }
            let col = event.column.max(0) as usize;
            if col >= layout.column_x.len() {
                continue;
            }
            if let Some(frame) = hit_explosion_frame(animation, age_ms) {
                let scale = layout.lighting_n_scale.get(col).copied().unwrap_or(1.0);
                let width = frame.logical_width() * layout.viewport_scale * scale;
                let height = frame.logical_height() * layout.viewport_scale * scale;
                let centre_x = layout.column_x[col] + layout.column_width[col] * 0.5;
                blit_additive(
                    pixmap,
                    frame.pixmap.as_ref(),
                    centre_x - width * 0.5,
                    layout.hit_y - height * 0.5,
                    width,
                    height,
                    hit_explosion_alpha(age_ms),
                );
                drawn_columns |= bit;
            }
        }
    }

    // ---- 6. Hit bursts (most recent judgement)
    if result_cursor > 0 {
        let last = &results[result_cursor - 1];
        let age_ms = current_time_ms - last.time_ms;
        if let Some((motion_scale, alpha)) = legacy_judgement_motion(last.judgement, age_ms) {
            let animation = match last.judgement {
                Judgement::Max => assets.hit300g.as_ref().or(assets.hit300.as_ref()),
                Judgement::Three => assets.hit300.as_ref(),
                Judgement::Two => assets.hit200.as_ref(),
                Judgement::One => assets.hit100.as_ref(),
                Judgement::Fifty => assets.hit50.as_ref(),
                Judgement::Miss => assets.hit0.as_ref(),
            };
            if let Some(img) = animation.and_then(|a| a.frame_clamped(age_ms, 1000.0 / 20.0)) {
                let h = img.logical_height() * layout.viewport_scale * motion_scale;
                let aspect = img.logical_width() / img.logical_height().max(1.0);
                let width = h * aspect;
                // ScorePosition is the y center for bursts in skin space
                let y = layout.score_position_y;
                blit(
                    pixmap,
                    img.pixmap.as_ref(),
                    layout.stage_center_x - width * 0.5,
                    y - h * 0.5,
                    width,
                    h,
                    alpha,
                );
            }
        }
    }

    hud.draw_error_meter(pixmap, hud_layout, current_time_ms);

    // ---- 7. HUD (native legacy texture size on the 1024x768 HUD canvas)
    let score_text = number_to_string(score_state.score, 8);
    let score_digit_h =
        reference_glyph_height(&assets.score_font, 40.0) * 0.96 * layout.viewport_scale;
    let score_overlap = layout.score_overlap * 0.96 * layout.viewport_scale;
    let (score_w, _) = measure_number_glyphs(
        &assets.score_font,
        &score_text,
        score_digit_h,
        score_overlap,
    );
    let score_x = w - 10.0 * layout.viewport_scale - score_w;
    let score_y = 0.0;
    draw_number(
        pixmap,
        &assets.score_font,
        &score_text,
        score_x,
        score_y,
        score_digit_h,
        score_overlap,
        1.0,
    );

    let acc_pct = score_state.accuracy * 100.0;
    let acc_text = format!("{:.2}%", acc_pct);
    let (acc_x, acc_y, acc_h, acc_overlap) = accuracy_position(scene, w, &acc_text);
    draw_number(
        pixmap,
        &assets.score_font,
        &acc_text,
        acc_x,
        acc_y,
        acc_h,
        acc_overlap,
        1.0,
    );

    // combo centred at stage_center_x, combo_position_y
    if score_state.combo > 0 {
        let combo_text = score_state.combo.to_string();
        let combo_h = reference_glyph_height(&assets.combo_font, 40.0) * layout.viewport_scale;
        let combo_overlap = layout.combo_overlap * layout.viewport_scale;
        let (combo_w, _) =
            measure_number_glyphs(&assets.combo_font, &combo_text, combo_h, combo_overlap);
        let combo_x = layout.stage_center_x - combo_w * 0.5;
        let combo_age = combo_view.age_ms;
        let vertical_scale = if (0.0..300.0).contains(&combo_age) {
            let remaining = 1.0 - combo_age / 300.0;
            (1.0 + 0.4 * remaining * remaining) as f32
        } else {
            1.0
        };
        let tinted = (combo_view.hold_tint > 0.0).then(|| {
            let fade = |channel: u8| {
                (255.0 - (255.0 - f32::from(channel)) * combo_view.hold_tint).round() as u8
            };
            let Rgba(r, g, b, a) = assets.colour_hold;
            let colour = Rgba(fade(r), fade(g), fade(b), a);
            assets
                .combo_font
                .iter()
                .map(|(name, image)| (name.clone(), tint_image(image, colour)))
                .collect()
        });
        draw_number_with_vertical_scale(
            pixmap,
            tinted.as_ref().unwrap_or(&assets.combo_font),
            &combo_text,
            combo_x,
            layout.combo_position_y,
            combo_h,
            combo_overlap,
            vertical_scale,
            1.0,
        );
    }
}

fn build_ffmpeg_cmd(opts: &RenderOptions, mods: &PlayMods, start_ms: f64, seconds: f64) -> Command {
    let mut cmd = Command::new(&opts.ffmpeg_path);
    cmd.args(["-hide_banner", "-loglevel", "error", "-y"]);
    cmd.args(["-f", "rawvideo", "-pix_fmt", "rgba"]);
    cmd.args(["-s", &format!("{}x{}", opts.width, opts.height)]);
    cmd.args(["-r", &opts.fps.to_string(), "-i", "-"]);
    if let Some(audio) = &opts.audio_path {
        cmd.args(["-ss", &format!("{:.3}", start_ms / 1000.0), "-i", audio]);
        // -map keeps cover art embedded in the audio file out of the video.
        cmd.args(["-map", "0:v", "-map", "1:a:0"]);
        // Songs are often shorter than the replay: pad instead of cutting the video.
        let mut filter = String::from("aresample=48000,");
        if mods.rate != 1.0 {
            if mods.adjust_pitch {
                filter += &format!(
                    "asetrate={},aresample=48000,",
                    (48000.0 * mods.rate).round()
                );
            } else {
                filter += &format!("atempo={},", mods.rate);
            }
        }
        filter += "apad";
        cmd.args(["-af", &filter, "-c:a", "aac", "-b:a", "192k"]);
    }
    cmd.args(["-t", &format!("{seconds:.3}")]);
    cmd.args(["-vf", "scale=out_color_matrix=bt709:out_range=tv"]);
    cmd.args([
        "-colorspace",
        "bt709",
        "-color_primaries",
        "bt709",
        "-color_trc",
        "bt709",
    ]);
    // `-threads 0` can create hundreds of x264 workers on high-core systems,
    // starving the raw-video pipe consumer and blocking the renderer.
    cmd.args([
        "-c:v", "libx264", "-preset", "veryfast", "-crf", "20", "-threads", "8",
    ]);
    cmd.args([
        "-pix_fmt",
        "yuv420p",
        "-movflags",
        "+faststart",
        &opts.output_path,
    ]);
    cmd.stdin(Stdio::piped());
    cmd.stdout(Stdio::null());
    cmd.stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

pub fn render_to_mp4(
    beatmap: &ManiaBeatmap,
    replay: &OsrReplay,
    skin: &SkinBundle,
    background: Option<DecodedImage>,
    opts: &RenderOptions,
) -> Result<()> {
    if !(1..=18).contains(&beatmap.key_count) {
        return Err(AppError::Render(format!(
            "beatmap has an invalid osu!mania key count: {}",
            beatmap.key_count
        )));
    }

    if opts.width == 0 || opts.height == 0 || opts.width % 2 != 0 || opts.height % 2 != 0 {
        return Err(AppError::Render(
            "video width and height must be even".into(),
        ));
    }
    if !(1..=240).contains(&opts.fps) || !(1.0..=100.0).contains(&opts.scroll_speed) {
        return Err(AppError::Render("fps or scroll speed out of range".into()));
    }
    let mods = &replay.play_mods;

    let mut scene = prepare_scene(
        skin,
        beatmap.key_count,
        opts.width,
        opts.height,
        opts.scroll_speed,
        background,
    );
    // lazer keeps the visual scroll speed independent of the playback rate.
    scene.layout.time_range_ms *= mods.rate as f32;
    let mut static_pixmap = Pixmap::new(opts.width, opts.height)
        .ok_or_else(|| AppError::Render("static frame allocation failed".into()))?;
    render_static_layers(&mut static_pixmap, &scene);
    let hud_assets = hud::load_assets(skin);
    let hud_layout = hud_layout(&scene, opts.width as f32);
    hud_assets.draw_health_background(&mut static_pixmap, &hud_layout);
    let static_layers = static_pixmap.data().to_vec();
    let last_object_time = beatmap
        .hit_objects
        .iter()
        .map(|o| o.end_time_ms)
        .fold(0.0, f64::max);
    let timeline = if mods.constant_speed {
        ScrollTimeline::constant()
    } else {
        ScrollTimeline::build(&beatmap.timing_points, last_object_time)
    };
    let simulation = simulate(beatmap, replay);
    let (mut results, holds) = (simulation.results, simulation.holds);
    // A failed or aborted play stops being judged when the player stopped.
    let recorded: usize = replay.counts.iter().sum::<u32>() as usize;
    if recorded > 0 && recorded < results.len() {
        results.truncate(recorded);
    }
    reconcile_judgements_with_replay(&mut results, replay);
    let mut hit_explosions: Vec<HitExplosionEvent> = Vec::with_capacity(results.len());
    for result in &results {
        if result.judgement == Judgement::Miss {
            continue;
        }
        if result.part == Part::Hold {
            if let Some(head) = holds[result.note_index].head_hit {
                hit_explosions.push(HitExplosionEvent {
                    column: result.column,
                    time_ms: head,
                });
            }
        }
        hit_explosions.push(HitExplosionEvent {
            column: result.column,
            time_ms: result.time_ms,
        });
    }
    hit_explosions.sort_by(|a, b| {
        a.time_ms
            .partial_cmp(&b.time_ms)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    let key_transitions = key_transitions(replay, beatmap.key_count as usize);
    let mut consumed_times = vec![f64::INFINITY; beatmap.hit_objects.len()];
    for result in &results {
        if let Some(time) = consumed_times.get_mut(result.note_index) {
            *time = result.time_ms;
        }
    }
    let total_notes = results.len().max(1) as u32;

    // determine time window
    let replay_start = replay.frames.first().map(|f| f.time_ms).unwrap_or(0.0);
    let replay_end = replay
        .frames
        .last()
        .map(|f| f.time_ms)
        .unwrap_or(replay_start + 10_000.0);
    // Always leave time to see the first note coming.
    let first_note = beatmap
        .hit_objects
        .first()
        .map_or(replay_start, |o| o.start_time_ms);
    let effective_start = opts
        .start_time_ms
        .unwrap_or(replay_start.min(first_note - 1500.0 * mods.rate))
        .max(0.0);
    let effective_end = opts
        .end_time_ms
        // A moment past the last input and note, so nothing is cut off mid-air.
        .unwrap_or_else(|| {
            let last_result = results.last().map_or(replay_end, |r| r.time_ms);
            replay_end.max(last_result) + 1000.0 * mods.rate
        })
        .max(effective_start + 100.0);

    let total_frames =
        (((effective_end - effective_start) / 1000.0 / mods.rate) * opts.fps as f64).ceil() as u32;
    // Map time that passes per video frame.
    let frame_dur_ms = 1000.0 / opts.fps as f64 * mods.rate;

    // spawn ffmpeg
    let mut cmd = build_ffmpeg_cmd(
        opts,
        mods,
        effective_start,
        total_frames as f64 / opts.fps as f64,
    );
    let mut child: Child = cmd
        .spawn()
        .map_err(|e| AppError::Render(format!("ffmpeg spawn: {e}")))?;
    let raw_stdin: ChildStdin = child
        .stdin
        .take()
        .ok_or_else(|| AppError::Render("ffmpeg stdin unavailable".into()))?;
    let mut raw_stderr = child
        .stderr
        .take()
        .ok_or_else(|| AppError::Render("ffmpeg stderr unavailable".into()))?;
    // ffmpeg writes progress to stderr. Drain it concurrently: waiting until the
    // final frame can fill the OS pipe buffer and deadlock stdin writes.
    let stderr_handle = thread::spawn(move || -> Result<Vec<u8>> {
        let mut stderr = Vec::new();
        raw_stderr
            .read_to_end(&mut stderr)
            .map_err(|e| AppError::Render(format!("ffmpeg stderr read: {e}")))?;
        Ok(stderr)
    });

    let started = Instant::now();

    // ---- pre-compute per-frame context so the render loop can go parallel.

    // (1) score snapshots indexed by "number of results already applied".
    //     snapshot[k] = state after applying the first k results.
    let mut snapshots: Vec<ScoreState> = Vec::with_capacity(results.len() + 1);
    let score_v2 = uses_305_accuracy(replay);
    snapshots.push(ScoreState::new(score_v2));
    {
        let mut state = ScoreState::new(score_v2);
        for r in &results {
            state.apply(r.judgement, total_notes);
            snapshots.push(state.clone());
        }
    }
    if mods.lazer {
        let judgements: Vec<Judgement> = results.iter().map(|r| r.judgement).collect();
        for (snapshot, score) in snapshots
            .iter_mut()
            .zip(ScoreState::standardised_scores(&judgements))
        {
            snapshot.score = score;
        }
    }

    // .osr stores the exact final score and judgement totals, while its frame
    // stream stores inputs only. Preserve the reconstructed per-hit progression
    // and only apply the mod multiplier to it (powers of two in ScoreV1). When the
    // result is not close, scale it to the recorded score. Force the final accuracy
    // to the value computed from the recorded result counts.
    let recorded_score = replay.total_score as f64;
    let reconstructed_final_score = snapshots.last().map(|state| state.score).unwrap_or(0.0);
    if reconstructed_final_score > 0.0 {
        let scale = recorded_score / reconstructed_final_score;
        let multiplier = 2f64.powf(scale.log2().round());
        let scale = if !mods.lazer && (scale / multiplier - 1.0).abs() < 0.03 {
            multiplier
        } else {
            scale
        };
        for snapshot in &mut snapshots {
            snapshot.score *= scale;
        }
    } else if !results.is_empty() {
        let result_count = results.len() as f64;
        for (index, snapshot) in snapshots.iter_mut().enumerate() {
            snapshot.score = recorded_score * index as f64 / result_count;
        }
    }
    if let Some(final_snapshot) = snapshots.last_mut() {
        final_snapshot.score = recorded_score;
        final_snapshot.accuracy = replay_accuracy(replay);
    }

    // Stable ScoreV1 also counts combo while a long note is held.
    let combos: Vec<(f64, u32)> = if mods.separate_tails() {
        results
            .iter()
            .zip(&snapshots[1..])
            .map(|(result, state)| (result.time_ms, state.combo))
            .collect()
    } else {
        let mut combos = combo_with_hold_ticks(beatmap, &results, &holds);
        // Nothing counts any more once a failed play has stopped.
        let last = results.last().map_or(0.0, |r| r.time_ms);
        combos.retain(|(time, _)| *time <= last);
        combos
    };

    let holding = holding_changes(&holds);

    // (2) per-frame (time, result_cursor).
    let frame_contexts: Vec<(f64, usize)> = (0..total_frames)
        .map(|i| {
            let t = effective_start + i as f64 * frame_dur_ms;
            // results fully applied by t
            let cursor = results.partition_point(|r| r.time_ms <= t);
            (t, cursor)
        })
        .collect();

    let displayed_scores = rolling_scores(
        frame_contexts
            .iter()
            .map(|&(_, cursor)| snapshots[cursor.min(snapshots.len() - 1)].score),
        opts.fps,
    );

    let hud = Hud::new(
        hud_assets,
        beatmap,
        replay,
        &results,
        &holds,
        frame_contexts.iter().map(|(t, _)| *t),
        opts.fps,
    );

    let note_cover = NoteCover {
        hidden: mods.hidden,
        fade_in: mods.fade_in,
    };

    // ---- parallel render: one chunk at a time, writer thread consumes in order.
    let frame_bytes = (opts.width as usize) * (opts.height as usize) * 4;
    let threads = rayon::current_num_threads().max(1);
    let chunk_size = threads.clamp(8, 32);

    // bounded channel so memory stays bounded to ~2 chunks in flight.
    let (tx, rx) = mpsc::sync_channel::<Vec<Vec<u8>>>(1);

    // writer thread: owns ffmpeg stdin and pipes frames in order.
    let writer_buf_cap = frame_bytes * 4;
    let writer_handle = thread::spawn(move || -> Result<()> {
        let mut stdin = BufWriter::with_capacity(writer_buf_cap, raw_stdin);
        while let Ok(chunk) = rx.recv() {
            for data in chunk {
                stdin
                    .write_all(&data)
                    .map_err(|e| AppError::Render(format!("ffmpeg write: {e}")))?;
            }
        }
        stdin
            .flush()
            .map_err(|e| AppError::Render(format!("ffmpeg flush: {e}")))?;
        Ok(())
    });

    let cancelled = || {
        opts.cancel
            .as_ref()
            .is_some_and(|c| c.load(Ordering::Relaxed))
    };
    for chunk_start in (0..total_frames).step_by(chunk_size) {
        if cancelled() {
            let _ = child.kill();
            break;
        }
        let chunk_end = (chunk_start + chunk_size as u32).min(total_frames);
        let range = chunk_start..chunk_end;

        let rendered: Vec<Vec<u8>> = range
            .into_par_iter()
            .map(|frame_i| {
                let (t, cursor) = frame_contexts[frame_i as usize];
                let mut snap = snapshots[cursor.min(snapshots.len() - 1)].clone();
                let changed = combos.partition_point(|(time, _)| *time <= t);
                snap.score = displayed_scores[frame_i as usize];
                let mut combo_view = ComboView {
                    age_ms: f64::INFINITY,
                    hold_tint: hold_tint(&holding, t),
                };
                if let Some((time, combo)) = changed.checked_sub(1).and_then(|i| combos.get(i)) {
                    snap.combo = *combo;
                    combo_view.age_ms = t - time;
                }
                SCRATCH_PIXMAP.with(|slot| {
                    let mut slot = slot.borrow_mut();
                    let needs_new = match slot.as_ref() {
                        Some(p) => p.width() != opts.width || p.height() != opts.height,
                        None => true,
                    };
                    if needs_new {
                        *slot = Pixmap::new(opts.width, opts.height);
                    }
                    let pix = match slot.as_mut() {
                        Some(p) => p,
                        None => return vec![0u8; frame_bytes],
                    };
                    render_frame(
                        pix,
                        &static_layers,
                        &scene,
                        &timeline,
                        beatmap,
                        &results,
                        &hit_explosions,
                        &key_transitions,
                        &consumed_times,
                        &holds,
                        note_cover,
                        t,
                        cursor,
                        &snap,
                        combo_view,
                        &hud,
                        &hud_layout,
                        frame_i as usize,
                    );
                    hud.draw_progress(pix, &hud_layout, t, effective_start);
                    pix.data().to_vec()
                })
            })
            .collect();

        // send-and-block when writer is still draining the previous chunk; this
        // keeps the renderer only one step ahead of the encoder, bounding memory.
        if tx.send(rendered).is_err() {
            break;
        }

        if let Some(cb) = &opts.progress {
            let elapsed = started.elapsed().as_secs_f64();
            cb(RenderProgress {
                frame: chunk_end,
                total_frames,
                elapsed_secs: elapsed,
                fps: if elapsed > 0.0 {
                    chunk_end as f64 / elapsed
                } else {
                    0.0
                },
            });
        }
    }

    drop(tx);
    let written = writer_handle
        .join()
        .map_err(|_| AppError::Render("writer thread panicked".into()))?;
    let status = child
        .wait()
        .map_err(|e| AppError::Render(format!("ffmpeg wait: {e}")))?;
    let stderr = stderr_handle
        .join()
        .map_err(|_| AppError::Render("ffmpeg stderr thread panicked".into()))??;
    if cancelled() {
        return Err(AppError::Render("cancelled".into()));
    }
    if !status.success() {
        let stderr = String::from_utf8_lossy(&stderr);
        return Err(AppError::Render(format!(
            "ffmpeg exited {}: {}",
            status,
            stderr.trim()
        )));
    }
    // Checked last: when ffmpeg dies, its own message explains the broken pipe.
    written
}

#[cfg(test)]
mod tests {
    use super::{legacy_piece_top_y, rolling_scores, tile_segments};

    #[test]
    fn hold_bodies_are_tiled_without_gaps() {
        // Tile heights and offsets that used to stop the loop after one tile.
        for from_bottom in [false, true] {
            for step in 0..4000 {
                let tile = 7.0 + step as f32 * 0.0137;
                let top = -3000.0 + step as f32 * 0.731;
                let bottom = 640.0 + step as f32 * 0.01;
                let visible = (top.max(0.0), bottom.min(768.0));
                let mut parts = tile_segments(top, bottom, tile, from_bottom, visible.0, visible.1);
                parts.sort_by(|a, b| a.0.total_cmp(&b.0));
                assert!((parts[0].0 - visible.0).abs() < 0.01);
                assert!((parts[parts.len() - 1].1 - visible.1).abs() < 0.01);
                assert!(parts.windows(2).all(|p| (p[0].1 - p[1].0).abs() < 0.01));
            }
        }
    }

    #[test]
    fn displayed_score_closes_a_quarter_of_the_gap() {
        let shown = rolling_scores([1000.0, 2000.0, 2000.0].into_iter(), 60);
        assert_eq!(shown, [1000.0, 1250.0, 1437.5]);
        let shown = rolling_scores([1000.0, 2000.0].into_iter(), 30);
        assert!((shown[1] - 1437.5).abs() < 0.001);
    }

    #[test]
    fn legacy_note_pieces_anchor_to_the_correct_target_edge() {
        let target = 699.2;
        let circle_height = 105.6;

        // Downscroll tap/head: the complete circle remains above the target.
        assert!((legacy_piece_top_y(target, circle_height, true) - 593.6).abs() < 0.001);
        // Upscroll tap/head: the complete circle remains below the target.
        assert!((legacy_piece_top_y(target, circle_height, false) - target).abs() < 0.001);
    }
}

fn reference_glyph_height(font: &HashMap<String, DecodedImage>, fallback: f32) -> f32 {
    font.get("5")
        .or_else(|| font.get("0"))
        .map(DecodedImage::logical_height)
        .unwrap_or(fallback)
        .max(1.0)
}

/// Stable-compatible scale/fade sequence used by legacy mania judgements.
fn legacy_judgement_motion(judgement: Judgement, age_ms: f64) -> Option<(f32, f32)> {
    if !(0.0..220.0).contains(&age_ms) {
        return None;
    }

    let alpha = if age_ms < 20.0 {
        (age_ms / 20.0) as f32
    } else if age_ms < 180.0 {
        1.0
    } else {
        (1.0 - (age_ms - 180.0) / 40.0).clamp(0.0, 1.0) as f32
    };

    let scale = if judgement == Judgement::Miss {
        if age_ms < 100.0 {
            (1.2 - 0.2 * age_ms / 100.0) as f32
        } else {
            1.0
        }
    } else if age_ms < 40.0 {
        (0.8 + 0.2 * age_ms / 40.0) as f32
    } else if age_ms < 80.0 {
        (0.85 - 0.15 * (age_ms - 40.0) / 40.0) as f32
    } else if age_ms < 180.0 {
        0.7
    } else {
        (0.7 - 0.3 * (age_ms - 180.0) / 40.0) as f32
    };

    Some((scale, alpha))
}
