//! OSR replay parser.
//!
//! Ports the legacy replay decode rules from osu!lazer:
//! osu.Game/Scoring/Legacy/LegacyScoreDecoder.readLegacyReplay.

use crate::error::{AppError, Result};
use crate::parse::binary::BinaryReader;
use crate::types::{OsrReplay, PlayMods, ReplayFrame};

/// `LegacyScoreEncoder.FIRST_LAZER_VERSION`.
const FIRST_LAZER_VERSION: u32 = 30_000_000;

/// Mods that change nothing this renderer would need to reproduce.
const COSMETIC_MODS: [&str; 9] = ["NF", "SD", "PF", "CL", "AC", "NR", "MU", "TD", "SV2"];

fn decompress_lzma(input: &[u8]) -> Result<Vec<u8>> {
    // osu! replays use LZMA1 (alone) stream with explicit uncompressed size in header.
    let mut reader = std::io::Cursor::new(input);
    let mut out = Vec::new();
    lzma_rs::lzma_decompress(&mut reader, &mut out)
        .map_err(|e| AppError::Parse(format!("lzma decompress failed: {e}")))?;
    Ok(out)
}

struct LegacyFrame {
    time: f64,
    x: f64,
    y: f64,
    buttons: i64,
}

fn decode_mania_frames(replay_text: &str, is_mania: bool) -> Vec<ReplayFrame> {
    let mut legacy: Vec<LegacyFrame> = Vec::new();
    let mut last_time: f64 = 0.0;

    for chunk in replay_text.split(',') {
        let trimmed = chunk.trim();
        if trimmed.is_empty() {
            continue;
        }
        let parts: Vec<&str> = trimmed.split('|').collect();
        if parts.len() < 4 {
            continue;
        }
        // seed frame: skip without advancing time
        if parts[0] == "-12345" {
            continue;
        }

        // delta: prefer integer, fall back to rounded float
        let diff = parts[0]
            .parse::<i64>()
            .map(|v| v as f64)
            .or_else(|_| parts[0].parse::<f64>().map(f64::round));
        let diff = match diff {
            Ok(v) if v.is_finite() => v,
            _ => continue,
        };

        let x: f64 = parts[1].parse().unwrap_or(0.0);
        let y: f64 = parts[2].parse().unwrap_or(0.0);
        let buttons: i64 = parts[3].parse().unwrap_or(0);

        last_time += diff;
        legacy.push(LegacyFrame {
            time: last_time,
            x: if x.is_finite() { x } else { 0.0 },
            y: if y.is_finite() { y } else { 0.0 },
            buttons,
        });
    }

    // osu!stable ReplayWatcher.cs fix-ups for leading frames
    if legacy.len() >= 2 && legacy[1].time < legacy[0].time {
        let t0 = legacy[0].time;
        legacy[1].time = t0;
        legacy[0].time = 0.0;
    }
    if legacy.len() >= 3 && legacy[0].time > legacy[2].time {
        let t2 = legacy[2].time;
        legacy[0].time = t2;
        legacy[1].time = t2;
    }

    // remove the SkipBoundary markers (x=256, y=-500)
    let is_skip = |f: &LegacyFrame| (f.x - 256.0).abs() < 0.5 && (f.y + 500.0).abs() < 0.5;
    if legacy.len() >= 2 && is_skip(&legacy[1]) {
        legacy.remove(1);
    }
    if !legacy.is_empty() && is_skip(&legacy[0]) {
        legacy.remove(0);
    }

    let mut out: Vec<ReplayFrame> = Vec::with_capacity(legacy.len());
    let mut current_time = f64::NEG_INFINITY;
    for f in legacy {
        // never travel backwards in time
        if f.time < current_time {
            continue;
        }
        current_time = f.time;
        let key_mask = if is_mania {
            (f.x.round() as i64) as u32 & 0x000F_FFFF
        } else {
            f.buttons as u32 & 0xFFFF
        };
        out.push(ReplayFrame {
            time_ms: f.time,
            key_mask,
        });
    }
    out
}

fn mods_from_legacy(bits: u32) -> PlayMods {
    let has = |bit: u32| bits & (1 << bit) != 0;
    let mut mods = PlayMods {
        score_v2: has(29),
        ..Default::default()
    };
    let known = [
        (0, "NF"),
        (1, "EZ"),
        (3, "HD"),
        (4, "HR"),
        (5, "SD"),
        (9, "NC"),
        (8, "HT"),
        (10, "FL"),
        (14, "PF"),
        (20, "FI"),
        (21, "RD"),
        (29, "SV2"),
        (30, "MR"),
    ];
    let mut acronyms: Vec<&str> = known.iter().filter(|k| has(k.0)).map(|k| k.1).collect();
    if has(6) && !has(9) {
        acronyms.push("DT");
    }
    for acronym in acronyms {
        apply_mod(&mut mods, acronym, &serde_json::Value::Null);
    }
    mods
}

fn apply_mod(mods: &mut PlayMods, acronym: &str, settings: &serde_json::Value) {
    let number = |key: &str| settings.get(key).and_then(|v| v.as_f64());
    let rate = number("speed_change").filter(|r| (0.1..=10.0).contains(r));
    match acronym {
        "DT" => mods.rate = rate.unwrap_or(1.5),
        "NC" => mods.rate = rate.unwrap_or(1.5),
        "HT" | "DC" => mods.rate = rate.unwrap_or(0.75),
        "HR" => mods.difficulty_multiplier = 1.4,
        "EZ" => mods.difficulty_multiplier = 1.0 / 1.4,
        "DA" => mods.overall_difficulty = number("overall_difficulty"),
        "CL" => mods.classic = true,
        "MR" => mods.mirror = true,
        "RD" => mods.random = true,
        "HO" => mods.hold_off = true,
        "IN" => mods.invert = true,
        "CS" => mods.constant_speed = true,
        "HD" => mods.hidden = true,
        "FI" => mods.fade_in = true,
        "SV2" => mods.score_v2 = true,
        other if COSMETIC_MODS.contains(&other) => {}
        other => mods.unsupported.push(other.to_string()),
    }
    if matches!(acronym, "NC" | "DC") {
        mods.adjust_pitch = true;
    }
    if settings.get("adjust_pitch").and_then(|v| v.as_bool()) == Some(true) {
        mods.adjust_pitch = true;
    }
    mods.acronyms.push(acronym.to_string());
}

/// lazer appends its real mods and statistics as LZMA-compressed JSON.
fn apply_lazer_info(info: &serde_json::Value, mods: &mut PlayMods, counts: &mut [u32; 6]) {
    if let Some(list) = info.get("mods").and_then(|v| v.as_array()) {
        *mods = PlayMods::default();
        for entry in list {
            if let Some(acronym) = entry.get("acronym").and_then(|v| v.as_str()) {
                let settings = entry.get("settings").unwrap_or(&serde_json::Value::Null);
                apply_mod(mods, acronym, settings);
            }
        }
    }
    if let Some(statistics) = info.get("statistics").and_then(|v| v.as_object()) {
        let names = ["perfect", "great", "good", "ok", "meh", "miss"];
        for (slot, name) in counts.iter_mut().zip(names) {
            *slot = statistics.get(name).and_then(|v| v.as_u64()).unwrap_or(0) as u32;
        }
    }
}

pub fn parse_osr(input: &[u8]) -> Result<OsrReplay> {
    let mut r = BinaryReader::new(input);
    let mode = r.read_u8()?;
    let version = r.read_u32()?;
    let beatmap_md5 = r.read_osu_string()?;
    let player_name = r.read_osu_string()?;
    let replay_md5 = r.read_osu_string()?;
    let count_300 = r.read_u16()?;
    let count_100 = r.read_u16()?;
    let count_50 = r.read_u16()?;
    let count_geki = r.read_u16()?;
    let count_katu = r.read_u16()?;
    let count_miss = r.read_u16()?;
    let total_score = r.read_u32()?;
    let max_combo = r.read_u16()?;
    let perfect_combo = r.read_u8()? == 1;
    let mods = r.read_u32()?;
    if mode != 3 {
        return Err(AppError::Parse(
            "this replay is not an osu!mania replay".into(),
        ));
    }
    let life_bar_graph = r.read_osu_string()?;
    let timestamp_ticks = r.read_u64()?;

    let replay_len = r.read_u32()? as usize;
    let replay_data = r.read_bytes(replay_len)?;

    let decompressed = decompress_lzma(replay_data)?;
    let text = String::from_utf8_lossy(&decompressed);
    let frames = decode_mania_frames(&text, mode == 3);
    if frames.is_empty() {
        return Err(AppError::Parse(
            "this replay file contains no key presses (score-only export)".into(),
        ));
    }

    let mut play_mods = mods_from_legacy(mods);
    let mut counts = [
        count_geki, count_300, count_katu, count_100, count_50, count_miss,
    ]
    .map(u32::from);
    let lazer = version >= FIRST_LAZER_VERSION;
    if version > FIRST_LAZER_VERSION {
        r.read_u64()?; // legacy online id
        let len = r.read_u32()? as usize;
        // osu! writes -1 for a null array.
        if len > 0 && len != u32::MAX as usize {
            let json = decompress_lzma(r.read_bytes(len)?)?;
            let info = serde_json::from_slice(&json)
                .map_err(|e| AppError::Parse(format!("lazer score info: {e}")))?;
            apply_lazer_info(&info, &mut play_mods, &mut counts);
        }
    }
    play_mods.lazer = lazer;
    play_mods.classic |= !lazer;

    Ok(OsrReplay {
        mode,
        version,
        beatmap_md5,
        player_name,
        replay_md5,
        count_300,
        count_100,
        count_50,
        count_geki,
        count_katu,
        count_miss,
        total_score,
        max_combo,
        perfect_combo,
        mods,
        life_bar_graph,
        timestamp_ticks,
        frames,
        play_mods,
        counts,
    })
}
