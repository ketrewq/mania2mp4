use crate::types::{ManiaBeatmap, ManiaHitObject, TimingPoint};

fn to_column(x: f64, key_count: i32) -> i32 {
    let kc = key_count.max(1);
    let c = (x * kc as f64 / 512.0).floor() as i32;
    c.clamp(0, kc - 1)
}

pub fn parse_osu_beatmap(text: &str) -> ManiaBeatmap {
    let mut format_version = 0_i32;
    let mut mode = 0_i32;
    let mut key_count = 4_i32;
    let mut overall_difficulty = 8.0_f64;
    let mut hp_drain_rate = 5.0_f64;
    let mut title: Option<String> = None;
    let mut artist: Option<String> = None;
    let mut creator: Option<String> = None;
    let mut version: Option<String> = None;
    let mut audio_filename: Option<String> = None;
    let mut background_filename: Option<String> = None;
    let mut hit_objects: Vec<ManiaHitObject> = Vec::new();
    let mut timing_points: Vec<TimingPoint> = Vec::new();
    let mut current_section = String::new();

    for raw_line in text.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with("//") {
            continue;
        }

        if let Some(rest) = line.strip_prefix("osu file format v") {
            format_version = rest.trim().parse::<i32>().unwrap_or(0);
            continue;
        }

        if let Some(stripped) = line.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            current_section = stripped.to_string();
            continue;
        }

        match current_section.as_str() {
            "General" | "Metadata" | "Difficulty" => {
                if let Some((k, v)) = line.split_once(':') {
                    let key = k.trim();
                    let value = v.trim().to_string();
                    match key {
                        "Mode" => mode = value.parse().unwrap_or(0),
                        "CircleSize" => {
                            key_count = (value.parse::<f64>().unwrap_or(4.0).round_ties_even()
                                as i32)
                                .max(1)
                        }
                        "OverallDifficulty" => overall_difficulty = value.parse().unwrap_or(8.0),
                        "HPDrainRate" => hp_drain_rate = value.parse().unwrap_or(5.0),
                        "Title" => title = Some(value),
                        "Artist" => artist = Some(value),
                        "Creator" => creator = Some(value),
                        "Version" => version = Some(value),
                        "AudioFilename" => audio_filename = Some(value),
                        _ => {}
                    }
                }
            }
            "Events" => {
                // "0,0,\"bg.jpg\",0,0"  (background line)
                let parts: Vec<&str> = line.split(',').collect();
                if parts.len() >= 3 && parts[0] == "0" && parts[1] == "0" {
                    let raw = parts[2].trim().trim_matches('"');
                    background_filename = Some(raw.to_string());
                }
            }
            "TimingPoints" => {
                let parts: Vec<&str> = line.split(',').collect();
                if parts.len() >= 2 {
                    let time_ms: f64 = parts[0].trim().parse().unwrap_or(0.0);
                    let beat_length: f64 = parts[1].trim().parse().unwrap_or(0.0);
                    let meter: i32 = parts.get(2).and_then(|s| s.parse().ok()).unwrap_or(4);
                    let inherited_flag: i32 = parts
                        .get(6)
                        .and_then(|s| s.trim().parse().ok())
                        .unwrap_or(1);
                    // in .osu format: inherited==0 means "inherited" (SV only),
                    // inherited==1 means a fresh timing point.
                    let inherited = inherited_flag == 0;
                    timing_points.push(TimingPoint {
                        time_ms,
                        beat_length,
                        meter,
                        inherited,
                    });
                }
            }
            "HitObjects" => {
                let parts: Vec<&str> = line.split(',').collect();
                if parts.len() >= 5 {
                    let x: f64 = parts[0].parse().unwrap_or(0.0);
                    let start: f64 = parts[2].parse().unwrap_or(0.0);
                    let obj_type: i32 = parts[3].parse().unwrap_or(0);
                    // mania hold notes encode end time in parts[5] as "endTime:hitsample".
                    let is_hold = (obj_type & 128) != 0;
                    let end = if is_hold {
                        parts
                            .get(5)
                            .and_then(|s| s.split(':').next())
                            .and_then(|s| s.parse::<f64>().ok())
                            .unwrap_or(start)
                            .max(start)
                    } else {
                        start
                    };
                    hit_objects.push(ManiaHitObject {
                        column: to_column(x, key_count),
                        start_time_ms: start,
                        end_time_ms: end,
                        is_hold,
                    });
                }
            }
            _ => {}
        }
    }

    timing_points.sort_by(|a, b| {
        a.time_ms
            .partial_cmp(&b.time_ms)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    hit_objects.sort_by(|a, b| {
        a.start_time_ms
            .partial_cmp(&b.start_time_ms)
            .unwrap_or(std::cmp::Ordering::Equal)
    });

    ManiaBeatmap {
        format_version,
        mode,
        key_count,
        overall_difficulty,
        hp_drain_rate,
        title,
        artist,
        creator,
        version,
        audio_filename,
        background_filename,
        hit_objects,
        timing_points,
    }
}
