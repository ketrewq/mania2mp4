//! Prepare the scene (layout, skin values, pre-decoded assets) for rendering.
//!
//! We mirror the way osu!stable + lazer treat skin coordinates:
//! the "design space" for mania is 480 px tall (stable) and the stage is centered
//! horizontally at osu's virtual 640x480 resolution.
//! Real-world screen height is the user-requested render height.
//! We compute a skin scale factor from the render height and multiply all skin
//! pixel values by it.

use std::borrow::Cow;
use std::collections::HashMap;

use crate::render::assets::{
    load_animation, load_asset, load_large_animation, load_number_font, tint_animation,
    DecodedAnimation, DecodedImage,
};
use crate::render::default_skin;
use crate::render::judgment::Judgement;
use crate::types::{Rgba, SkinBundle, SkinManiaSection};

/// osu! legacy virtual height used by skin authors for mania.
pub const LEGACY_DESIGN_HEIGHT: f32 = 480.0;
/// osu!'s gameplay HUD and legacy texture sizes use a 1024x768 virtual canvas.
pub const LEGACY_RENDER_HEIGHT: f32 = 768.0;

/// One playfield. Maps above 10 keys are played on two of them side by side.
#[derive(Debug, Clone, Copy)]
pub struct Stage {
    pub x: f32,
    pub width: f32,
    pub first_column: usize,
    pub columns: usize,
}

#[derive(Debug, Clone)]
pub struct ManiaLayout {
    pub key_count: i32,
    pub stages: Vec<Stage>,
    pub column_width: Vec<f32>,
    pub column_x: Vec<f32>,
    pub column_line_width: Vec<f32>,
    pub column_spacing: Vec<f32>,
    pub stage_x: f32,
    pub stage_width: f32,
    pub stage_y: f32,
    pub stage_height: f32,
    pub hit_y: f32,
    pub light_position_y: f32,
    pub light_frame_ms: f64,
    /// Per-column legacy lighting scale derived from LightingNWidth and
    /// LightingLWidth, with the column width as the v2.5+ fallback.
    pub lighting_n_scale: Vec<f32>,
    pub lighting_l_scale: Vec<f32>,
    pub stage_center_x: f32,
    pub scroll_direction_down: bool,
    pub skin_scale: f32,
    pub viewport_scale: f32,

    pub combo_position_y: f32,
    pub score_position_y: f32,
    pub judgement_line_thickness: f32,

    pub barline_height: f32,
    pub colour_barline: Rgba,
    pub keys_under_notes: bool,
    pub judgement_line_enabled: bool,
    pub score_overlap: f32,
    pub combo_overlap: f32,

    pub time_range_ms: f32, // total ms that fits between top of stage and hit line
    pub scroll_length_px: f32,
    pub scroll_speed: f32,

    pub note_image_names: Vec<String>,
    pub note_hold_image_names: Vec<String>,
    pub note_hold_body_names: Vec<String>,
    pub note_hold_tail_names: Vec<String>,
    pub key_image_names: Vec<String>,
    pub key_image_down_names: Vec<String>,

    pub stage_left_name: Option<String>,
    pub stage_right_name: Option<String>,
    pub stage_hint_name: Option<String>,
    pub stage_bottom_name: Option<String>,
    pub lighting_l_name: Option<String>,
    pub lighting_n_name: Option<String>,

    pub hit300g_name: Option<String>,
    pub hit300_name: Option<String>,
    pub hit200_name: Option<String>,
    pub hit100_name: Option<String>,
    pub hit50_name: Option<String>,
    pub hit0_name: Option<String>,

    pub score_font_prefix: String,
    pub combo_font_prefix: String,

    pub colour_light: Vec<Rgba>,
    pub colour_column: Vec<Rgba>,
    pub colour_column_line: Rgba,
    pub colour_judgement_line: Rgba,
    pub width_for_note_height_scale: f32,
    /// Per column: stretch the hold body over the hold instead of repeating it.
    pub stretch_bodies: Vec<bool>,
    /// Per column: whether the hold's end cap is drawn upside down.
    pub flip_tails: Vec<bool>,
}

#[derive(Debug, Clone)]
pub struct PreparedAssets {
    pub note_imgs: Vec<Option<DecodedAnimation>>,
    pub note_hold_heads: Vec<Option<DecodedAnimation>>,
    pub note_hold_bodies: Vec<Option<DecodedAnimation>>,
    pub note_hold_tails: Vec<Option<DecodedAnimation>>,
    pub key_up: Vec<Option<DecodedImage>>,
    pub key_down: Vec<Option<DecodedImage>>,
    pub stage_lights: Vec<Option<DecodedAnimation>>,
    pub stage_left: Option<DecodedImage>,
    pub stage_right: Option<DecodedImage>,
    pub stage_hint: Option<DecodedImage>,
    pub stage_bottom: Option<DecodedAnimation>,
    /// How long each frame of the stage images is shown.
    pub stage_frame_ms: f64,
    pub lighting_n: Option<DecodedAnimation>,
    pub lighting_l: Option<DecodedAnimation>,
    pub hit300g: Option<DecodedAnimation>,
    pub hit300: Option<DecodedAnimation>,
    pub hit200: Option<DecodedAnimation>,
    pub hit100: Option<DecodedAnimation>,
    pub hit50: Option<DecodedAnimation>,
    pub hit0: Option<DecodedAnimation>,
    pub score_font: HashMap<String, DecodedImage>,
    pub combo_font: HashMap<String, DecodedImage>,
    /// ColourHold: the combo counter's colour while a long note is held.
    pub colour_hold: Rgba,
}

#[derive(Debug, Clone)]
pub struct PreparedScene {
    pub width: u32,
    pub height: u32,
    pub layout: ManiaLayout,
    pub assets: PreparedAssets,
    pub background: Option<DecodedImage>,
}

fn pick_mania_section<'a>(
    sections: &'a [SkinManiaSection],
    key_count: i32,
) -> Option<&'a SkinManiaSection> {
    sections.iter().find(|s| s.key_count == key_count)
}

/// Keys whose value is a comma-separated list with one entry per column.
const PER_COLUMN_LISTS: [&str; 3] = ["ColumnWidth", "LightingNWidth", "LightingLWidth"];

/// Column of a `from`-key layout that plays the same role as `column` in a
/// `to`-key one: same hand, same distance from the edge (or at least the same
/// place in the alternating colour pattern).
fn matching_column(column: i32, to: i32, from: i32) -> i32 {
    if to % 2 == 1 && column == to / 2 && from % 2 == 1 {
        return from / 2;
    }
    let distance = column.min(to - 1 - column);
    let available = (from / 2).max(1);
    let distance = if distance < available {
        distance
    } else {
        available
            - 1
            - (distance - (available - 1))
                .rem_euclid(2)
                .min(available - 1)
    };
    if column < to - column {
        distance
    } else {
        from - 1 - distance
    }
}

/// Lays out a key mode the skin doesn't define, in the style of its closest one.
fn adapt_section(donor: &SkinManiaSection, key_count: i32, stage_columns: i32) -> SkinManiaSection {
    let from = donor.key_count.max(1);
    let mut raw = HashMap::new();
    for (key, value) in &donor.raw {
        let per_column = key.starts_with(|c: char| c.is_ascii_uppercase())
            && key.contains(|c: char| c.is_ascii_digit())
            && ["NoteImage", "KeyImage", "Colour", "NoteFlip", "KeyFlip"]
                .iter()
                .any(|prefix| key.starts_with(prefix));
        let positional =
            ["Keys", "ColumnStart", "ColumnRight", "SplitStages"].contains(&key.as_str());
        if !per_column && !positional && !PER_COLUMN_LISTS.contains(&key.as_str()) {
            raw.insert(key.clone(), value.clone());
        }
    }
    for key in ["ColumnSpacing", "ColumnLineWidth"] {
        if let Some(first) = donor.raw.get(key).and_then(|v| v.split(',').next()) {
            raw.insert(
                key.into(),
                vec![first.trim(); key_count as usize + 1].join(","),
            );
        }
    }
    let sources: Vec<i32> = (0..key_count)
        .map(|column| matching_column(column % stage_columns, stage_columns, from))
        .collect();
    for key in PER_COLUMN_LISTS {
        if let Some(list) = donor.raw.get(key) {
            let values: Vec<&str> = list.split(',').map(str::trim).collect();
            let picked: Vec<&str> = sources
                .iter()
                .map(|&s| values.get(s as usize).copied().unwrap_or("30"))
                .collect();
            raw.insert(key.into(), picked.join(","));
        }
    }
    for (column, &source) in sources.iter().enumerate() {
        for (prefix, suffix, base) in [
            ("NoteImage", "", 0),
            ("NoteImage", "H", 0),
            ("NoteImage", "L", 0),
            ("NoteImage", "T", 0),
            ("KeyImage", "", 0),
            ("KeyImage", "D", 0),
            ("Colour", "", 1),
            ("ColourLight", "", 1),
        ] {
            if let Some(value) = donor.raw.get(&format!("{prefix}{}{suffix}", source + base)) {
                raw.insert(
                    format!("{prefix}{}{suffix}", column + base as usize),
                    value.clone(),
                );
            }
        }
    }
    SkinManiaSection { key_count, raw }
}

/// The skin's own section, else (when the skin also lacks osu!'s default
/// `mania-note1` images) one adapted from its closest key mode.
fn section_for(
    skin: &SkinBundle,
    key_count: i32,
    stage_columns: i32,
) -> Option<Cow<'_, SkinManiaSection>> {
    if let Some(section) = pick_mania_section(&skin.mania_sections, key_count) {
        return Some(Cow::Borrowed(section));
    }
    if load_asset(skin, "mania-note1").is_some() {
        return None;
    }
    skin.mania_sections
        .iter()
        .filter(|s| s.key_count > 0)
        .min_by_key(|s| ((s.key_count - stage_columns).abs(), -s.key_count))
        .map(|donor| Cow::Owned(adapt_section(donor, key_count, stage_columns)))
}

/// Which default image set a column uses. `special` is the scratch lane that
/// SpecialStyle adds next to the regular lanes of a stage.
fn fallback_column_name(column: i32, key_count: i32, special: Option<i32>) -> String {
    let column = column % key_count;
    if let Some(special) = special {
        if column == special {
            return "S".to_string();
        }
        let lane = if special < column { column - 1 } else { column };
        return if lane % 2 == 0 { "1" } else { "2" }.to_string();
    }
    if key_count % 2 == 1 && column == key_count / 2 {
        return "S".to_string();
    }
    let distance_to_edge = column.min((key_count - 1) - column);
    if distance_to_edge % 2 == 0 { "1" } else { "2" }.to_string()
}

fn get_f(section: Option<&SkinManiaSection>, key: &str, default: f32) -> f32 {
    section
        .and_then(|s| {
            s.raw
                .get(key)
                .or_else(|| s.raw.get(&key.to_ascii_lowercase()))
        })
        .and_then(|v| v.trim().parse::<f32>().ok())
        .filter(|v| v.is_finite())
        .unwrap_or(default)
}

fn get_s(section: Option<&SkinManiaSection>, key: &str) -> Option<String> {
    section
        .and_then(|s| s.raw.get(key).cloned())
        .map(|v| v.trim().to_string())
        .filter(|s| !s.is_empty())
}

fn split_comma_floats(s: &str) -> Vec<f32> {
    s.split(',')
        // osu! reads malformed entries as zero, keeping the rest in place.
        .map(|v| {
            v.trim()
                .parse::<f32>()
                .ok()
                .filter(|v| v.is_finite())
                .unwrap_or(0.0)
        })
        .collect()
}

fn skin_version(skin: &SkinBundle) -> f32 {
    let value = skin
        .general
        .iter()
        .find(|(key, _)| key.eq_ignore_ascii_case("Version"))
        .map(|(_, value)| value.trim());

    match value {
        Some(value) if value.eq_ignore_ascii_case("latest") => f32::INFINITY,
        Some(value) => value.parse().unwrap_or(1.0),
        None if skin.has_skin_ini => 1.0,
        None => f32::INFINITY,
    }
}

fn parse_colour(value: &str) -> Option<Rgba> {
    let parts: Vec<_> = value
        .split(',')
        .filter_map(|v| v.trim().parse::<i32>().ok())
        .collect();
    if parts.len() >= 3 {
        let r = parts[0].clamp(0, 255) as u8;
        let g = parts[1].clamp(0, 255) as u8;
        let b = parts[2].clamp(0, 255) as u8;
        let a = if parts.len() >= 4 {
            parts[3].clamp(0, 255) as u8
        } else {
            255
        };
        return Some(Rgba(r, g, b, a));
    }
    None
}

/// AnimationFramerate; without it an animation takes one second in total.
pub fn animation_frame_rate(skin: &SkinBundle) -> Option<f64> {
    skin.general
        .iter()
        .find(|(key, _)| key.eq_ignore_ascii_case("AnimationFramerate"))
        .and_then(|(_, value)| value.trim().parse::<f64>().ok())
        .filter(|rate| *rate > 0.0)
}

pub fn prepare_scene(
    skin: &SkinBundle,
    key_count: i32,
    width: u32,
    height: u32,
    scroll_speed: f32,
    background: Option<DecodedImage>,
) -> PreparedScene {
    // osu! splits even layouts above 10 keys into two playfields.
    let own_section = pick_mania_section(&skin.mania_sections, key_count);
    let split = key_count % 2 == 0
        && match own_section.and_then(|s| s.raw.get("SplitStages")) {
            Some(value) => value == "1",
            None => key_count > 10,
        };
    let stage_columns = if split { key_count / 2 } else { key_count };
    let adapted = section_for(skin, key_count, stage_columns);
    let section = adapted.as_deref();
    let scale = height as f32 / LEGACY_DESIGN_HEIGHT;
    let viewport_scale = height as f32 / LEGACY_RENDER_HEIGHT;

    let scroll_direction_down = section
        .and_then(|s| s.raw.get("UpsideDown"))
        .map(|v| !matches!(v.as_str(), "1" | "true" | "True"))
        .unwrap_or(true);

    // column widths / spacing (fallback to a reasonable default)
    let default_col_w = 30.0_f32;
    let raw_widths = section
        .and_then(|s| s.raw.get("ColumnWidth"))
        .map(|v| split_comma_floats(v))
        .unwrap_or_default();
    let mut column_width: Vec<f32> = (0..key_count)
        .map(|i| {
            let v = raw_widths.get(i as usize).copied().unwrap_or(default_col_w);
            v * scale
        })
        .collect();
    let raw_spacing = section
        .and_then(|s| s.raw.get("ColumnSpacing"))
        .map(|v| split_comma_floats(v))
        .unwrap_or_default();
    let mut column_spacing: Vec<f32> = (0..(key_count.saturating_sub(1)))
        .map(|i| raw_spacing.get(i as usize).copied().unwrap_or(0.0) * scale)
        .collect();
    let raw_line_widths = section
        .and_then(|s| s.raw.get("ColumnLineWidth"))
        .map(|v| split_comma_floats(v))
        .unwrap_or_default();
    if split {
        column_spacing[stage_columns as usize - 1] =
            get_f(section, "StageSeparation", 40.0).max(5.0) * scale;
    }
    // Wide layouts (16K, 18K, or skins with fat columns) must stay on screen.
    let natural_width: f32 = column_width.iter().chain(&column_spacing).sum();
    let fit = (width as f32 * 0.96 / natural_width.max(1.0)).min(1.0);
    column_width
        .iter_mut()
        .chain(&mut column_spacing)
        .for_each(|v| *v *= fit);
    // LegacyManiaSkinDecoder deliberately does not apply the 480->768 scale
    // factor to separator widths.
    let column_line_width: Vec<f32> = (0..=key_count)
        .map(|i| raw_line_widths.get(i as usize).copied().unwrap_or(2.0))
        .collect();

    let stage_width: f32 = column_width.iter().sum::<f32>() + column_spacing.iter().sum::<f32>();
    // ColumnStart is the X position of the stage left edge in skin-design units.
    // when explicitly provided we honour it (skin may want an off-centre stage);
    // otherwise default to horizontally centering.
    let column_start_raw = section.and_then(|s| s.raw.get("ColumnStart"));
    let stage_x: f32 = match column_start_raw {
        Some(v) => v.parse::<f32>().unwrap_or(136.0) * scale,
        None => (width as f32 - stage_width) / 2.0,
    };
    let stage_x = if stage_x < 0.0 || stage_x + stage_width > width as f32 {
        (width as f32 - stage_width) / 2.0
    } else {
        stage_x
    };

    // LegacyManiaSkinDecoder clamps HitPosition before converting it from the
    // 480-high skin coordinate system.
    let hit_position = get_f(section, "HitPosition", 402.0).clamp(240.0, 480.0);
    let down_hit_y = hit_position * scale;
    let hit_y = if scroll_direction_down {
        down_hit_y
    } else {
        height as f32 - down_hit_y
    };
    let light_position_y = if scroll_direction_down {
        get_f(section, "LightPosition", 413.0) * scale
    } else {
        height as f32 - get_f(section, "LightPosition", 413.0) * scale
    };
    let configured_light_fps = get_f(section, "LightFramePerSecond", 60.0);
    let light_fps = if configured_light_fps > 0.0 {
        configured_light_fps
    } else {
        24.0
    };
    let light_frame_ms = 1000.0 / light_fps as f64;

    let raw_lighting_n_widths = section
        .and_then(|s| s.raw.get("LightingNWidth"))
        .map(|value| split_comma_floats(value))
        .unwrap_or_default();
    let raw_lighting_l_widths = section
        .and_then(|s| s.raw.get("LightingLWidth"))
        .map(|value| split_comma_floats(value))
        .unwrap_or_default();
    let version = skin_version(skin);
    let lighting_scale = |column: usize, configured: &[f32]| {
        if version < 2.5 {
            return 1.0;
        }

        let configured_width = configured.get(column).copied().unwrap_or(0.0);
        let effective_width = if configured_width != 0.0 {
            configured_width
        } else {
            raw_widths.get(column).copied().unwrap_or(default_col_w)
        };

        // ppy/osu divides the scaled configured width by its scaled default
        // 30px column size, which reduces to this ratio in skin coordinates.
        effective_width / default_col_w
    };
    let lighting_n_scale = (0..key_count as usize)
        .map(|column| lighting_scale(column, &raw_lighting_n_widths))
        .collect();
    let lighting_l_scale = (0..key_count as usize)
        .map(|column| lighting_scale(column, &raw_lighting_l_widths))
        .collect();

    let stage_y = 0.0_f32;
    let stage_height = height as f32;

    // Column lines are overlays and do not participate in flow geometry.
    let mut column_x: Vec<f32> = Vec::with_capacity(key_count as usize);
    let mut cursor = 0.0_f32;
    for i in 0..key_count {
        column_x.push(stage_x + cursor);
        cursor += column_width[i as usize];
        if i < key_count - 1 {
            cursor += column_spacing[i as usize];
        }
    }

    let stages: Vec<Stage> = (0..key_count as usize)
        .step_by(stage_columns as usize)
        .map(|first_column| {
            let last = first_column + stage_columns as usize - 1;
            Stage {
                x: column_x[first_column],
                width: column_x[last] + column_width[last] - column_x[first_column],
                first_column,
                columns: stage_columns as usize,
            }
        })
        .collect();

    // HUD Y positions, also in 480-design space.
    let combo_position_y = get_f(section, "ComboPosition", 111.0) * scale;
    let score_position_y = get_f(section, "ScorePosition", 300.0) * scale;

    // The optional extra line is one pixel on osu!'s 768-high gameplay canvas.
    let judgement_line_thickness = viewport_scale;
    let barline_height = get_f(section, "BarlineHeight", 1.2) * scale;

    let colour_barline = section
        .and_then(|s| s.raw.get("ColourBarline"))
        .and_then(|v| parse_colour(v))
        .unwrap_or(Rgba(255, 255, 255, 220));
    let colour_column_line = section
        .and_then(|s| s.raw.get("ColourColumnLine"))
        .and_then(|v| parse_colour(v))
        .unwrap_or(Rgba(255, 255, 255, 255));
    let colour_judgement_line = section
        .and_then(|s| s.raw.get("ColourJudgementLine"))
        .and_then(|v| parse_colour(v))
        .unwrap_or(Rgba(255, 255, 255, 255));

    let mut colour_light: Vec<Rgba> = Vec::with_capacity(key_count as usize);
    let mut colour_column: Vec<Rgba> = Vec::with_capacity(key_count as usize);
    for i in 0..key_count {
        let light_key = format!("ColourLight{}", i + 1);
        let column_key = format!("Colour{}", i + 1);
        colour_light.push(
            section
                .and_then(|s| s.raw.get(&light_key))
                .and_then(|v| parse_colour(v))
                .unwrap_or(Rgba(255, 255, 255, 180)),
        );
        colour_column.push(
            section
                .and_then(|s| s.raw.get(&column_key))
                .and_then(|v| parse_colour(v))
                .unwrap_or(Rgba(0, 0, 0, 255)),
        );
    }

    let width_for_note_height_scale = get_f(
        section,
        "WidthForNoteHeightScale",
        raw_widths
            .iter()
            .copied()
            .reduce(f32::min)
            .unwrap_or(default_col_w),
    ) * scale
        * fit;
    // Skins older than version 2.5 stretch the body. The wiki also says their end
    // cap is not flipped, but stable does flip it (compared with the real game).
    let column_setting = |common: &str, own: String| {
        section
            .and_then(|s| s.raw.get(&own).or_else(|| s.raw.get(common)))
            .and_then(|value| value.trim().parse::<i32>().ok())
    };
    let has_skin = section.is_some() || skin.has_skin_ini;
    let stretch_bodies = (0..key_count)
        .map(|i| {
            column_setting("NoteBodyStyle", format!("NoteBodyStyle{i}"))
                .map_or(has_skin && version < 2.5, |style| style == 0)
        })
        .collect();
    let flip_tails = (0..key_count)
        .map(|i| {
            column_setting(
                "NoteFlipWhenUpsideDownT",
                format!("NoteFlipWhenUpsideDown{i}T"),
            ) != Some(0)
        })
        .collect();

    // For even key counts above four. With two stages 1 is the outer lane of
    // each and 2 the inner one.
    let special_style = get_f(section, "SpecialStyle", 0.0) as i32;
    let column_name = |i: i32| {
        let left = (special_style == 1) == (i < stage_columns);
        let special =
            (stage_columns % 2 == 0 && stage_columns > 4 && matches!(special_style, 1 | 2))
                .then_some(if left { 0 } else { stage_columns - 1 });
        fallback_column_name(i, stage_columns, special)
    };

    let note_image_names: Vec<String> = (0..key_count)
        .map(|i| {
            get_s(section, &format!("NoteImage{}", i))
                .unwrap_or_else(|| format!("mania-note{}", column_name(i)))
        })
        .collect();
    let note_hold_image_names: Vec<String> = (0..key_count)
        .map(|i| {
            get_s(section, &format!("NoteImage{}H", i))
                .unwrap_or_else(|| format!("mania-note{}H", column_name(i)))
        })
        .collect();
    let note_hold_body_names: Vec<String> = (0..key_count)
        .map(|i| {
            get_s(section, &format!("NoteImage{}L", i))
                .unwrap_or_else(|| format!("mania-note{}L", column_name(i)))
        })
        .collect();
    let note_hold_tail_names: Vec<String> = (0..key_count)
        .map(|i| {
            get_s(section, &format!("NoteImage{}T", i))
                .unwrap_or_else(|| format!("mania-note{}T", column_name(i)))
        })
        .collect();
    let key_image_names: Vec<String> = (0..key_count)
        .map(|i| {
            get_s(section, &format!("KeyImage{}", i))
                .unwrap_or_else(|| format!("mania-key{}", column_name(i)))
        })
        .collect();
    let key_image_down_names: Vec<String> = (0..key_count)
        .map(|i| {
            get_s(section, &format!("KeyImage{}D", i))
                .unwrap_or_else(|| format!("mania-key{}D", column_name(i)))
        })
        .collect();

    let score_font_prefix = skin
        .fonts
        .get("ScorePrefix")
        .cloned()
        .unwrap_or_else(|| "score".to_string());
    let combo_font_prefix = skin
        .fonts
        .get("ComboPrefix")
        .cloned()
        .unwrap_or_else(|| "score".to_string());
    let score_overlap: f32 = skin
        .fonts
        .get("ScoreOverlap")
        .and_then(|v| v.parse().ok())
        .unwrap_or(0.0);
    let combo_overlap: f32 = skin
        .fonts
        .get("ComboOverlap")
        .and_then(|v| v.parse().ok())
        .unwrap_or(0.0);
    let keys_under_notes = section
        .and_then(|s| s.raw.get("KeysUnderNotes"))
        .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
        .unwrap_or(false);
    let judgement_line_enabled = section
        .and_then(|s| s.raw.get("JudgementLine"))
        .map(|v| v == "1")
        .unwrap_or(true);

    // Per element: an image the skin names but doesn't ship is deliberately
    // blank in many skins, so only notes are always replaced when missing.
    let configured = |key: &str| get_s(section, key).is_some();
    let kinds: Vec<String> = (0..key_count).map(column_name).collect();

    // decode actual assets
    let note_imgs: Vec<Option<DecodedAnimation>> = note_image_names
        .iter()
        .enumerate()
        .map(|(i, n)| load_animation(skin, n).or_else(|| Some(default_skin::note(&kinds[i]))))
        .collect();
    // LegacyHoldNoteHeadPiece falls back to the normal note when `H` is absent.
    let note_hold_heads: Vec<Option<DecodedAnimation>> = note_hold_image_names
        .iter()
        .enumerate()
        .map(|(i, n)| load_animation(skin, n).or_else(|| note_imgs[i].clone()))
        .collect();
    // LegacyBodyPiece advances body animations at a fixed 30ms per frame and
    // holds frame zero while the long note is not actively being held.
    let note_hold_bodies: Vec<Option<DecodedAnimation>> = note_hold_body_names
        .iter()
        .enumerate()
        .map(|(i, name)| {
            load_animation(skin, name).or_else(|| Some(default_skin::hold_body(&kinds[i])))
        })
        .collect();
    // This is the exact LegacyHoldNoteTailPiece fallback chain: T -> H -> note.
    let note_hold_tails: Vec<Option<DecodedAnimation>> = note_hold_tail_names
        .iter()
        .enumerate()
        .map(|(i, n)| {
            load_animation(skin, n)
                .or_else(|| note_hold_heads[i].clone())
                .or_else(|| note_imgs[i].clone())
        })
        .collect();
    let load_key = |i: usize, name: &str, suffix: &str| {
        load_asset(skin, name).or_else(|| {
            (!configured(&format!("KeyImage{i}{suffix}")))
                .then(|| default_skin::key(&kinds[i], suffix == "D"))
        })
    };
    let key_up: Vec<Option<DecodedImage>> = key_image_names
        .iter()
        .enumerate()
        .map(|(i, n)| load_key(i, n, ""))
        .collect();
    let key_down: Vec<Option<DecodedImage>> = key_image_down_names
        .iter()
        .enumerate()
        .map(|(i, n)| match load_asset(skin, n) {
            None if load_asset(skin, &key_image_names[i]).is_some() => key_up[i].clone(),
            image => image.or_else(|| load_key(i, n, "D")),
        })
        .collect();

    let stage_left_name = get_s(section, "StageLeft").or_else(|| Some("mania-stage-left".into()));
    let stage_right_name =
        get_s(section, "StageRight").or_else(|| Some("mania-stage-right".into()));
    let stage_hint_name = get_s(section, "StageHint").or_else(|| Some("mania-stage-hint".into()));
    let stage_bottom_name =
        get_s(section, "StageBottom").or_else(|| Some("mania-stage-bottom".into()));
    let lighting_n_name = get_s(section, "LightingN").or_else(|| Some("lightingN".into()));
    let lighting_l_name = get_s(section, "LightingL").or_else(|| Some("lightingL".into()));
    let stage_light_name =
        get_s(section, "StageLight").unwrap_or_else(|| "mania-stage-light".into());

    let stage_left = stage_left_name.as_ref().and_then(|n| load_asset(skin, n));
    let stage_right = stage_right_name.as_ref().and_then(|n| load_asset(skin, n));
    let stage_hint = stage_hint_name.as_ref().and_then(|n| load_asset(skin, n));
    let stage_bottom = stage_bottom_name
        .as_ref()
        .and_then(|n| load_large_animation(skin, n));
    let frame_rate = animation_frame_rate(skin);
    let stage_frames = stage_bottom.as_ref().map_or(1, DecodedAnimation::len);
    let stage_frame_ms = 1000.0 / frame_rate.unwrap_or(stage_frames.max(1) as f64);
    let hit_light = |key: &str| (!configured(key)).then(default_skin::hit_light);
    let lighting_n = lighting_n_name
        .as_ref()
        .and_then(|n| load_animation(skin, n))
        .or_else(|| hit_light("LightingN"));
    let lighting_l = lighting_l_name
        .as_ref()
        .and_then(|n| load_animation(skin, n))
        .or_else(|| hit_light("LightingL"));
    let stage_light = load_animation(skin, &stage_light_name)
        .or_else(|| (!configured("StageLight")).then(default_skin::stage_light));
    let stage_lights: Vec<Option<DecodedAnimation>> = colour_light
        .iter()
        .map(|&colour| {
            stage_light
                .as_ref()
                .map(|animation| tint_animation(animation, colour))
        })
        .collect();

    let hit300g_name = get_s(section, "Hit300g").or_else(|| Some("mania-hit300g".into()));
    let hit300_name = get_s(section, "Hit300").or_else(|| Some("mania-hit300".into()));
    let hit200_name = get_s(section, "Hit200").or_else(|| Some("mania-hit200".into()));
    let hit100_name = get_s(section, "Hit100").or_else(|| Some("mania-hit100".into()));
    let hit50_name = get_s(section, "Hit50").or_else(|| Some("mania-hit50".into()));
    let hit0_name = get_s(section, "Hit0").or_else(|| Some("mania-hit0".into()));

    let load_judgement = |name: &Option<String>, key: &str, judgement: Judgement| {
        name.as_ref()
            .and_then(|n| load_animation(skin, n))
            .or_else(|| {
                (!configured(key))
                    .then(|| default_skin::judgement(judgement))
                    .flatten()
            })
    };
    let hit300g = load_judgement(&hit300g_name, "Hit300g", Judgement::Max);
    let hit300 = load_judgement(&hit300_name, "Hit300", Judgement::Three);
    let hit200 = load_judgement(&hit200_name, "Hit200", Judgement::Two);
    let hit100 = load_judgement(&hit100_name, "Hit100", Judgement::One);
    let hit50 = load_judgement(&hit50_name, "Hit50", Judgement::Fifty);
    let hit0 = load_judgement(&hit0_name, "Hit0", Judgement::Miss);

    let load_font = |prefix: &str| {
        let font = load_number_font(skin, prefix);
        if (0..10).all(|digit| font.contains_key(&digit.to_string())) {
            font
        } else {
            default_skin::number_font()
        }
    };
    let score_font = load_font(&score_font_prefix);
    let combo_font = load_font(&combo_font_prefix);
    let colour_hold = section
        .and_then(|s| s.raw.get("ColourHold"))
        .and_then(|value| parse_colour(value))
        .unwrap_or(Rgba(255, 191, 51, 255));

    let stage_center_x = stage_x + stage_width * 0.5;

    let scroll_length_px = (hit_position * scale).max(1.0);
    // DrawableManiaRuleset scales TimeRange with the distance to the target so
    // changing HitPosition does not change the apparent pixels-per-ms speed.
    let time_range_ms = (11485.0 / scroll_speed) * (hit_position / 402.0);

    let assets = PreparedAssets {
        note_imgs,
        note_hold_heads,
        note_hold_bodies,
        note_hold_tails,
        key_up,
        key_down,
        stage_lights,
        stage_left,
        stage_right,
        stage_hint,
        stage_bottom,
        stage_frame_ms,
        lighting_n,
        lighting_l,
        hit300g,
        hit300,
        hit200,
        hit100,
        hit50,
        hit0,
        score_font,
        combo_font,
        colour_hold,
    };

    let layout = ManiaLayout {
        key_count,
        stages,
        column_width,
        column_x,
        column_line_width,
        column_spacing,
        stage_x,
        stage_width,
        stage_y,
        stage_height,
        hit_y,
        light_position_y,
        light_frame_ms,
        lighting_n_scale,
        lighting_l_scale,
        stage_center_x,
        scroll_direction_down,
        skin_scale: scale,
        viewport_scale,
        combo_position_y,
        score_position_y,
        judgement_line_thickness,
        barline_height,
        colour_barline,
        keys_under_notes,
        judgement_line_enabled,
        score_overlap,
        combo_overlap,
        time_range_ms,
        scroll_length_px,
        scroll_speed,
        note_image_names,
        note_hold_image_names,
        note_hold_body_names,
        note_hold_tail_names,
        key_image_names,
        key_image_down_names,
        stage_left_name,
        stage_right_name,
        stage_hint_name,
        stage_bottom_name,
        lighting_l_name,
        lighting_n_name,
        hit300g_name,
        hit300_name,
        hit200_name,
        hit100_name,
        hit50_name,
        hit0_name,
        score_font_prefix,
        combo_font_prefix,
        colour_light,
        colour_column,
        colour_column_line,
        colour_judgement_line,
        width_for_note_height_scale,
        stretch_bodies,
        flip_tails,
    };

    PreparedScene {
        width,
        height,
        layout,
        assets,
        background,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse::osk::parse_osk;

    #[test]
    fn special_style_adds_a_scratch_lane() {
        let row = |special| -> String {
            (0..8)
                .map(|i| fallback_column_name(i, 8, special))
                .collect()
        };
        assert_eq!(row(Some(0)), "S1212121");
        assert_eq!(row(Some(7)), "1212121S");
        assert_eq!(row(None), "12122121");
    }

    /// The sample skins live next to the repository, not in it.
    fn example_skin(name: &str) -> Option<SkinBundle> {
        let folder = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../example-resources/example-skins/"
        );
        match std::fs::read(format!("{folder}{name}")) {
            Ok(bytes) => Some(parse_osk(&bytes).unwrap()),
            Err(_) => {
                eprintln!("skipped: {name} is not available");
                None
            }
        }
    }

    #[test]
    fn shared_legacy_assets_cover_every_7k_column() {
        let Some(skin) = example_skin("Axarious 80.osk") else {
            return;
        };
        let scene = prepare_scene(&skin, 7, 1366, 768, 25.0, None);

        assert!(scene.assets.note_imgs.iter().all(Option::is_some));
        assert!(scene.assets.note_hold_heads.iter().all(Option::is_some));
        assert!(scene.assets.note_hold_bodies.iter().all(Option::is_some));
        assert!(scene.assets.key_up.iter().all(Option::is_some));
        assert!(scene.assets.key_down.iter().all(Option::is_some));
        assert!(scene.assets.lighting_n.is_some());
    }

    #[test]
    fn column_lines_do_not_change_flow_width_and_hit_position_preserves_speed() {
        let Some(skin) = example_skin("- KortX-Dynyz-ARROWS.osk") else {
            return;
        };
        let scene = prepare_scene(&skin, 4, 1366, 768, 25.0, None);

        let expected_stage_width = (64.0 * 4.0 + 5.0 * 3.0) * 1.6;
        assert!((scene.layout.stage_width - expected_stage_width).abs() < 0.01);
        let expected_time_range = (11485.0 / 25.0) * (460.0 / 402.0);
        assert!((scene.layout.time_range_ms - expected_time_range).abs() < 0.01);
    }

    #[test]
    fn numbered_judgements_are_resolved_as_animations() {
        let Some(skin) = example_skin("Jibaku Shounen Hanako Kun v1.1.osk") else {
            return;
        };
        let scene = prepare_scene(&skin, 10, 1366, 768, 25.0, None);

        assert!(scene.assets.hit300.is_some());
        assert!(scene.assets.hit0.is_some());
        assert!(scene.assets.note_imgs.iter().all(Option::is_some));
        assert!(scene.assets.key_up.iter().all(Option::is_some));
    }

    fn assert_playable(scene: &PreparedScene, keys: i32) {
        let layout = &scene.layout;
        assert_eq!(layout.column_x.len(), keys as usize);
        let last = keys as usize - 1;
        assert!(layout.column_x[0] >= 0.0, "{keys}K starts off screen");
        assert!(
            layout.column_x[last] + layout.column_width[last] <= scene.width as f32,
            "{keys}K ends off screen"
        );
        assert!(
            layout.column_width.iter().all(|&w| w > 5.0),
            "{keys}K widths"
        );
        assert!(scene.assets.note_imgs.iter().all(Option::is_some));
        assert!(scene.assets.note_hold_bodies.iter().all(Option::is_some));
        assert_eq!(
            layout.stages.len(),
            if keys > 10 && keys % 2 == 0 { 2 } else { 1 }
        );
    }

    #[test]
    fn every_key_mode_fits_without_a_skin() {
        for keys in 1..=18 {
            let scene = prepare_scene(&SkinBundle::default(), keys, 1280, 720, 25.0, None);
            assert_playable(&scene, keys);
        }
    }

    #[test]
    fn a_4k_only_skin_is_adapted_to_12k() {
        let Some(skin) = example_skin("- KortX-Dynyz-ARROWS.osk") else {
            return;
        };
        let scene = prepare_scene(&skin, 12, 1920, 1080, 25.0, None);
        assert_playable(&scene, 12);
        let own = prepare_scene(&skin, 4, 1920, 1080, 25.0, None);
        assert_eq!(
            scene.layout.note_image_names[0],
            own.layout.note_image_names[0]
        );
        assert_eq!(
            scene.layout.note_image_names[11],
            own.layout.note_image_names[3]
        );
        assert_eq!(scene.layout.hit_y, own.layout.hit_y);
    }

    #[test]
    fn matching_columns_keep_hand_and_edge() {
        let map = |to, from| {
            (0..to)
                .map(|c| matching_column(c, to, from))
                .collect::<Vec<_>>()
        };
        assert_eq!(map(4, 4), [0, 1, 2, 3]);
        assert_eq!(map(6, 4), [0, 1, 0, 3, 2, 3]);
        assert_eq!(map(5, 7), [0, 1, 3, 5, 6]);
        assert_eq!(map(4, 1), [0, 0, 0, 0]);
    }
}
