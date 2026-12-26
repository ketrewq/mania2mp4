//! Health bar, timing bar and song progress circle, laid out like stable osu!.
//! Sizes come from osu!'s `LegacyHealthDisplay`, `LegacyBarHitErrorMeter` and
//! `LegacySongProgress`; positions were measured in a screen recording of stable.

use std::sync::Arc;

use tiny_skia::{
    BlendMode, Color, FillRule, Paint, PathBuilder, Pixmap, PixmapPaint, Rect, Stroke, Transform,
};

use crate::render::assets::{has_file, load_animation, load_asset, DecodedAnimation, DecodedImage};
use crate::render::default_skin;
use crate::render::judgment::{HitWindows, Judgement};
use crate::render::scene::animation_frame_rate;
use crate::render::simulate::{HoldState, NoteResult};
use crate::types::{ManiaBeatmap, OsrReplay, Rgba, SkinBundle};

/// The bar is drawn sideways at 70% of its size on the 1024x768 canvas.
const HEALTH_SCALE: f32 = 0.7;
const METER_FADE_MS: f64 = 10_000.0;
const METER_LINE_ALPHA: f32 = 0.4;
const ARROW_MOVE_MS: f64 = 800.0;

// ---------------------------------------------------------------- health values

/// Health change of one judgement (`ManiaHealthProcessor`). `recovery` is
/// `HpMultiplierNormal`, which osu! derives from the map.
fn health_change(judgement: Judgement, drain: f64, recovery: f64) -> f64 {
    match judgement {
        Judgement::Max => recovery * (0.0055 - drain * 0.0005),
        Judgement::Three => recovery * (0.005 - drain * 0.0005),
        Judgement::Two => recovery * (0.004 - drain * 0.0004),
        Judgement::One => 0.0,
        Judgement::Fifty => -(drain + 1.0) * 0.0016,
        Judgement::Miss => -(drain + 1.0) * 0.0075,
    }
}

fn simulate_health(results: &[NoteResult], drain: f64, recovery: f64) -> Vec<(f64, f64)> {
    let mut health = 1.0f64;
    results
        .iter()
        .map(|result| {
            health = (health + health_change(result.judgement, drain, recovery)).clamp(0.0, 1.0);
            (result.time_ms, health)
        })
        .collect()
}

fn value_at<T: Copy>(timeline: &[(f64, T)], time: f64) -> Option<T> {
    let next = timeline.partition_point(|(at, _)| *at <= time);
    next.checked_sub(1).map(|index| timeline[index].1)
}

/// Health after every judgement. The recovery factor is the one that agrees best
/// with the graph osu! stored in the replay ("time|health," about every 2 s).
fn health_timeline(
    beatmap: &ManiaBeatmap,
    replay: &OsrReplay,
    results: &[NoteResult],
) -> Vec<(f64, f64)> {
    let graph: Vec<(f64, f64)> = replay
        .life_bar_graph
        .split(',')
        .filter_map(|point| {
            let (time, health) = point.split_once('|')?;
            Some((time.trim().parse().ok()?, health.trim().parse().ok()?))
        })
        .collect();
    let drain = beatmap.hp_drain_rate;
    // What osu! arrives at for most maps, for replays without a graph.
    const USUAL_RECOVERY: f64 = 5.6;
    let error = |recovery: f64| -> f64 {
        let health = simulate_health(results, drain, recovery);
        graph
            .iter()
            .map(|(time, recorded)| (value_at(&health, *time).unwrap_or(1.0) - recorded).powi(2))
            .sum()
    };
    let recovery = (0..80)
        .map(|step| 1.04f64.powi(step))
        .map(|recovery| (error(recovery), recovery))
        .chain([(error(USUAL_RECOVERY), USUAL_RECOVERY)])
        // Of equally good factors, the usual one.
        .min_by(|a, b| {
            a.0.total_cmp(&b.0).then(
                (a.1 - USUAL_RECOVERY)
                    .abs()
                    .total_cmp(&(b.1 - USUAL_RECOVERY).abs()),
            )
        })
        .map_or(USUAL_RECOVERY, |(_, recovery)| recovery);
    simulate_health(results, drain, recovery)
}

// ---------------------------------------------------------------- images

pub struct HudAssets {
    health_background: DecodedImage,
    health_fill: Option<DecodedAnimation>,
    fill_frame_ms: f64,
    /// Skins with a `scorebar-marker` have the filling in another place.
    new_style: bool,
}

/// Turns an image a quarter to the left, so that its left end is at the bottom.
fn rotate_left(image: &DecodedImage) -> DecodedImage {
    let source = &image.pixmap;
    let (w, h) = (source.width() as usize, source.height() as usize);
    let mut turned = Pixmap::new(h as u32, w as u32).expect("source image dimensions are valid");
    let pixels = turned.pixels_mut();
    for (index, pixel) in source.pixels().iter().enumerate() {
        let (x, y) = (index % w, index / w);
        pixels[(w - 1 - x) * h + y] = *pixel;
    }
    DecodedImage {
        pixmap: Arc::new(turned),
        is_hd: image.is_hd,
    }
}

pub fn load_assets(skin: &SkinBundle) -> HudAssets {
    let from_skin = load_asset(skin, "scorebar-bg").map(|background| {
        let fill = load_animation(skin, "scorebar-colour");
        let new_style = ["scorebar-marker.png", "scorebar-marker@2x.png"]
            .iter()
            .any(|name| has_file(skin, name));
        (background, fill, new_style)
    });
    let (background, fill, new_style) = from_skin.unwrap_or_else(|| {
        let (background, fill) = default_skin::health_bar();
        (background, Some(fill), false)
    });
    let fill = fill.map(|animation| DecodedAnimation {
        frames: Arc::new(animation.frames.iter().map(rotate_left).collect()),
    });
    let frames = fill.as_ref().map_or(1, DecodedAnimation::len).max(1);
    HudAssets {
        health_background: rotate_left(&background),
        health_fill: fill,
        fill_frame_ms: 1000.0 / animation_frame_rate(skin).unwrap_or(frames as f64),
        new_style,
    }
}

/// Left edge of the health bar images.
fn health_x(layout: &HudLayout) -> f32 {
    (layout.stage_right + 1.5 * layout.unit).round()
}

impl HudAssets {
    /// The unchanging part, for the static background.
    pub fn draw_health_background(&self, pixmap: &mut Pixmap, layout: &HudLayout) {
        let bottom = pixmap.height() as f32;
        let image = &self.health_background;
        draw_rotated(pixmap, image, health_x(layout), bottom, 1.0, layout.unit);
    }
}

// ---------------------------------------------------------------- per replay

struct ErrorMark {
    time: f64,
    /// Late is positive; relative to the widest window, -1 to 1.
    position: f32,
    colour: Rgba,
    /// The arrow glides from one place to the other from this moment on.
    arrow: (f32, f32),
}

pub struct Hud {
    assets: HudAssets,
    /// Shown health (0 to 1) for every video frame.
    health: Vec<f32>,
    marks: Vec<ErrorMark>,
    /// Half widths in ms of the blue, green and orange parts.
    windows: [f32; 3],
    first_note: f64,
    last_note: f64,
    rate: f64,
}

/// Where things go in the current video size.
pub struct HudLayout {
    /// Size of one pixel of the 1024x768 canvas.
    pub unit: f32,
    /// Right edge of the last playfield.
    pub stage_right: f32,
    /// Left edge of the accuracy text at "100.00%", and its vertical centre.
    pub accuracy_left: f32,
    pub accuracy_centre: f32,
}

fn ease_out(progress: f64) -> f32 {
    let left = 1.0 - progress.clamp(0.0, 1.0);
    (1.0 - left * left) as f32
}

fn arrow_at(mark: &ErrorMark, time: f64, rate: f64) -> f32 {
    let (from, to) = mark.arrow;
    from + (to - from) * ease_out((time - mark.time) / rate / ARROW_MOVE_MS)
}

fn error_marks(
    beatmap: &ManiaBeatmap,
    results: &[NoteResult],
    holds: &[HoldState],
    windows: [f32; 3],
    give_up_ms: f64,
    rate: f64,
) -> Vec<ErrorMark> {
    // Every judged press counts, as does the release of a long note. Notes that
    // the game gave up on by itself, `give_up_ms` late, leave no mark.
    let mut hits: Vec<(f64, f64)> = results
        .iter()
        .filter_map(|result| {
            let object = &beatmap.hit_objects[result.note_index];
            // Same as the start time for plain notes.
            let offset = result.time_ms - object.end_time_ms;
            (offset < give_up_ms).then_some((result.time_ms, offset))
        })
        .collect();
    for (object, hold) in beatmap.hit_objects.iter().zip(holds) {
        if let Some(head) = hold.head_hit {
            hits.push((head, head - object.start_time_ms));
        }
    }
    hits.sort_by(|a, b| a.0.total_cmp(&b.0));

    let mut average = 0.0f32;
    let mut marks: Vec<ErrorMark> = Vec::with_capacity(hits.len());
    for (time, offset) in hits {
        let offset = offset as f32;
        let position = (offset / windows[2]).clamp(-1.0, 1.0);
        let colour = if offset.abs() <= windows[0] {
            BLUE
        } else if offset.abs() <= windows[1] {
            GREEN
        } else {
            ORANGE
        };
        let from = marks.last().map_or(0.0, |last| arrow_at(last, time, rate));
        average = average * 0.8 + position * 0.2;
        marks.push(ErrorMark {
            time,
            position,
            colour,
            arrow: (from, average),
        });
    }
    marks
}

const BLUE: Rgba = Rgba(50, 188, 231, 255);
const GREEN: Rgba = Rgba(87, 227, 19, 255);
const ORANGE: Rgba = Rgba(218, 174, 70, 255);

impl Hud {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        assets: HudAssets,
        beatmap: &ManiaBeatmap,
        replay: &OsrReplay,
        results: &[NoteResult],
        holds: &[HoldState],
        frame_times: impl Iterator<Item = f64>,
        fps: u32,
    ) -> Self {
        let mods = &replay.play_mods;
        let hit = HitWindows::for_play(
            mods.overall_difficulty
                .unwrap_or(beatmap.overall_difficulty),
            mods,
        );
        let windows = [hit.three, hit.one, hit.fifty].map(|window| window.floor() as f32);
        let timeline = health_timeline(beatmap, replay, results);
        // The bar glides: 200 ms towards the real value, restarted every frame.
        let step = 1.0 - (1.0 - (1.0 / 60.0) / 0.2f64).powi(5);
        let keep = (1.0 - step).powf(60.0 / f64::from(fps));
        let mut shown: Option<f64> = None;
        let health = frame_times
            .map(|time| {
                let target = value_at(&timeline, time).unwrap_or(1.0);
                let next = target + (shown.unwrap_or(target) - target) * keep;
                *shown.insert(next) as f32
            })
            .collect();
        Self {
            assets,
            health,
            marks: error_marks(beatmap, results, holds, windows, hit.one, mods.rate),
            windows,
            first_note: beatmap
                .hit_objects
                .first()
                .map_or(0.0, |object| object.start_time_ms),
            last_note: beatmap
                .hit_objects
                .iter()
                .map(|object| object.end_time_ms)
                .fold(0.0, f64::max),
            rate: mods.rate,
        }
    }

    pub fn draw_health(&self, pixmap: &mut Pixmap, layout: &HudLayout, frame: usize, time: f64) {
        let Some(image) = self
            .assets
            .health_fill
            .as_ref()
            .and_then(|fill| fill.frame_looped(time, self.assets.fill_frame_ms))
        else {
            return;
        };
        let health = self.health.get(frame).copied().unwrap_or(1.0);
        let (along, across) = if self.assets.new_style {
            (12.0, 12.48)
        } else {
            (4.8, 16.0)
        };
        let scale = HEALTH_SCALE * layout.unit;
        draw_rotated(
            pixmap,
            image,
            health_x(layout) + across * scale,
            pixmap.height() as f32 - along * scale,
            health,
            layout.unit,
        );
    }

    pub fn draw_error_meter(&self, pixmap: &mut Pixmap, layout: &HudLayout, time: f64) {
        let unit = layout.unit;
        let shown = self.marks.partition_point(|mark| mark.time <= time);
        let Some(first) = self.marks[..shown].first() else {
            return;
        };
        let appear = ((time - first.time) / self.rate / 200.0).clamp(0.0, 1.0) as f32;
        // Heights are in units of 3 pixels on the 640x480 canvas.
        let part = 3.0 * 1.6 * unit;
        let per_ms = 0.8 * unit;
        let bottom = pixmap.height() as f32;
        let centre = pixmap.width() as f32 * 0.5 + 0.64 * unit;
        let top = bottom - part * 4.0;
        let half = self.windows[2] * per_ms;
        let mut fill = |x: f32, y: f32, w: f32, h: f32, colour: Rgba, alpha: f32, mode| {
            let Some(rect) = Rect::from_xywh(x, y, w, h) else {
                return;
            };
            let mut paint = paint(colour, alpha * appear);
            paint.blend_mode = mode;
            pixmap.fill_rect(rect, &paint, Transform::identity(), None);
        };
        let over = BlendMode::SourceOver;
        let black = Rgba(0, 0, 0, 255);
        fill(centre - half, top, half * 2.0, part * 4.0, black, 0.6, over);
        for (window, colour) in self.windows.iter().zip([BLUE, GREEN, ORANGE]).rev() {
            let half = window * per_ms;
            fill(
                centre - half,
                top + part * 1.5,
                half * 2.0,
                part,
                colour,
                1.0,
                over,
            );
        }
        let white = Rgba(255, 255, 255, 255);
        let line = 1.5 * 1.6 * unit;
        fill(centre - line * 0.5, top, line, part * 4.0, white, 1.0, over);

        let oldest = time - METER_FADE_MS * self.rate;
        let from = self.marks.partition_point(|mark| mark.time < oldest);
        let width = 3.0 * unit;
        for mark in &self.marks[from..shown] {
            let age = ((time - mark.time) / self.rate / METER_FADE_MS) as f32;
            fill(
                centre + mark.position * half - width * 0.5,
                top,
                width,
                part * 4.0,
                mark.colour,
                METER_LINE_ALPHA * (1.0 - age),
                BlendMode::Plus,
            );
        }

        let x = centre + arrow_at(&self.marks[shown - 1], time, self.rate) * half;
        let (half_width, height) = (17.0 * 0.6 * 0.5 * unit, 8.0 * 0.6 * unit);
        let mut path = PathBuilder::new();
        path.move_to(x - half_width, top);
        path.line_to(x + half_width, top);
        path.line_to(x, top + height);
        path.close();
        if let Some(path) = path.finish() {
            let paint = paint(white, appear);
            pixmap.fill_path(
                &path,
                &paint,
                FillRule::Winding,
                Transform::identity(),
                None,
            );
        }
    }

    pub fn draw_progress(&self, pixmap: &mut Pixmap, layout: &HudLayout, time: f64, start: f64) {
        let radius = 16.5 * layout.unit;
        let x = layout.accuracy_left - 6.5 * layout.unit - radius;
        let y = layout.accuracy_centre;
        // Before the first note a yellow-green pie runs out, then a white one fills.
        let (from, share, colour) = if time < self.first_note {
            let left = (self.first_note - time) / (self.first_note - start).max(1.0);
            (-left, left, Rgba(199, 255, 47, 153))
        } else {
            let length = (self.last_note - self.first_note).max(1.0);
            let done = ((time - self.first_note) / length).min(1.0);
            (0.0, done, Rgba(255, 255, 255, 153))
        };
        if let Some(path) = pie(x, y, radius * 0.92, from as f32, share as f32) {
            let paint = paint(colour, 1.0);
            pixmap.fill_path(
                &path,
                &paint,
                FillRule::Winding,
                Transform::identity(),
                None,
            );
        }
        let white = paint(Rgba(255, 255, 255, 255), 1.0);
        let border = 2.0 * layout.unit;
        if let Some(ring) = PathBuilder::from_circle(x, y, radius - border * 0.5) {
            let stroke = Stroke {
                width: border,
                ..Default::default()
            };
            pixmap.stroke_path(&ring, &white, &stroke, Transform::identity(), None);
        }
        if let Some(dot) = PathBuilder::from_circle(x, y, 2.0 * layout.unit) {
            pixmap.fill_path(&dot, &white, FillRule::Winding, Transform::identity(), None);
        }
    }
}

fn paint(Rgba(r, g, b, a): Rgba, alpha: f32) -> Paint<'static> {
    let mut paint = Paint {
        anti_alias: true,
        ..Default::default()
    };
    let alpha = (f32::from(a) / 255.0 * alpha).clamp(0.0, 1.0);
    paint.set_color(
        Color::from_rgba(
            f32::from(r) / 255.0,
            f32::from(g) / 255.0,
            f32::from(b) / 255.0,
            alpha,
        )
        .unwrap_or(Color::TRANSPARENT),
    );
    paint
}

/// A slice of a circle, clockwise from the top; both angles in turns.
fn pie(x: f32, y: f32, radius: f32, from: f32, share: f32) -> Option<tiny_skia::Path> {
    if share <= 0.0 {
        return None;
    }
    if share >= 1.0 {
        return PathBuilder::from_circle(x, y, radius);
    }
    let steps = (share * 90.0).ceil().max(1.0) as usize;
    let mut path = PathBuilder::new();
    path.move_to(x, y);
    for step in 0..=steps {
        let turn = from + share * step as f32 / steps as f32;
        let (sin, cos) = (turn * std::f32::consts::TAU).sin_cos();
        path.line_to(x + sin * radius, y - cos * radius);
    }
    path.close();
    path.finish()
}

/// Draws the lower `share` of an already turned bar image from `bottom` upwards.
fn draw_rotated(
    pixmap: &mut Pixmap,
    image: &DecodedImage,
    x: f32,
    bottom: f32,
    share: f32,
    unit: f32,
) {
    let source = &image.pixmap;
    let scale = HEALTH_SCALE * unit * if image.is_hd { 0.5 } else { 1.0 };
    let hidden = ((1.0 - share.clamp(0.0, 1.0)) * source.height() as f32).round() as u32;
    let rows = source.height() - hidden.min(source.height());
    if rows == 0 {
        return;
    }
    let skip = hidden as usize * source.width() as usize * 4;
    let Some(part) = tiny_skia::PixmapRef::from_bytes(&source.data()[skip..], source.width(), rows)
    else {
        return;
    };
    let transform = Transform::from_row(scale, 0.0, 0.0, scale, x, bottom - rows as f32 * scale);
    let paint = PixmapPaint {
        quality: tiny_skia::FilterQuality::Bilinear,
        ..Default::default()
    };
    // The game draws the bar twice, which shows in see-through skins.
    for _ in 0..2 {
        pixmap.draw_pixmap(0, 0, part, &paint, transform, None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::simulate::Part;

    fn results(judgements: &[Judgement]) -> Vec<NoteResult> {
        judgements
            .iter()
            .enumerate()
            .map(|(index, &judgement)| NoteResult {
                note_index: index,
                column: 0,
                time_ms: 1000.0 * (index + 1) as f64,
                judgement,
                part: Part::Tap,
            })
            .collect()
    }

    #[test]
    fn health_follows_the_recorded_graph() {
        let mut judgements = vec![Judgement::Miss; 4];
        judgements.extend([Judgement::Max; 6]);
        let results = results(&judgements);
        let recorded = simulate_health(&results, 8.0, 7.0);
        let replay = OsrReplay {
            life_bar_graph: recorded
                .iter()
                .map(|(time, health)| format!("{time}|{health:.2},"))
                .collect(),
            ..Default::default()
        };
        let beatmap = ManiaBeatmap {
            hp_drain_rate: 8.0,
            ..Default::default()
        };
        let health = health_timeline(&beatmap, &replay, &results);
        for (a, b) in health.iter().zip(&recorded) {
            assert!((a.1 - b.1).abs() < 0.006, "{a:?} {b:?}");
        }
    }

    #[test]
    fn turned_images_have_their_left_end_at_the_bottom() {
        let mut pixmap = Pixmap::new(3, 2).unwrap();
        pixmap.pixels_mut()[0] = tiny_skia::PremultipliedColorU8::from_rgba(9, 0, 0, 255).unwrap();
        let turned = rotate_left(&DecodedImage {
            pixmap: Arc::new(pixmap),
            is_hd: false,
        });
        assert_eq!((turned.pixmap.width(), turned.pixmap.height()), (2, 3));
        assert_eq!(turned.pixmap.pixel(0, 2).unwrap().red(), 9);
    }
}
