//! Turns the user's files into everything the renderer needs.

use std::path::Path;

use crate::error::Result;
use crate::parse::osk::{parse_osk, read_skin_folder};
use crate::parse::osr::parse_osr;
use crate::parse::osz::{parse_osz, read_beatmap_folder};
use crate::render::assets::{decode_image, DecodedImage};
use crate::render::pipeline::{render_to_mp4, RenderOptions};
use crate::render::simulate::{apply_mods, expected_judgements, simulate, total_error};
use crate::types::{RenderProject, SkinBundle};

/// Where a beatmap or skin comes from: an .osz/.osk, or a folder osu! already unpacked.
#[derive(Clone, Copy)]
pub enum Source<'a> {
    Archive(&'a [u8]),
    Folder(&'a Path),
}

/// Without a skin the built-in theme is used.
pub fn load_project(osr: &[u8], map: Source, skin: Option<Source>) -> Result<RenderProject> {
    let replay = parse_osr(osr)?;
    let mut contents = match map {
        Source::Archive(osz) => parse_osz(osz, &replay.beatmap_md5)?,
        Source::Folder(folder) => read_beatmap_folder(folder, &replay.beatmap_md5)?,
    };
    let mut warnings = Vec::new();

    for difficulty in &mut contents.difficulties {
        apply_mods(&mut difficulty.beatmap, &replay);
    }
    let exact = contents.difficulties.iter().position(|d| d.md5_matches);
    let chosen = exact.unwrap_or_else(|| {
        // The map was updated since the play, or it's the wrong map. Take the
        // difficulty whose simulated result is closest to the recorded one.
        let recorded: u32 = replay.counts.iter().sum();
        let error = |i: &usize| {
            let map = &contents.difficulties[*i].beatmap;
            let missing = (expected_judgements(map, &replay) as u32).abs_diff(recorded);
            (missing, total_error(&simulate(map, &replay), &replay))
        };
        (0..contents.difficulties.len())
            .min_by_key(error)
            .unwrap_or(0)
    });
    if exact.is_none() {
        warnings.push(format!(
            "this beatmap is not the exact version the replay was played on; using the closest difficulty: {}",
            contents.difficulties[chosen].filename
        ));
    }
    if !replay.play_mods.unsupported.is_empty() {
        warnings.push(format!(
            "mods not reproduced in the video: {}",
            replay.play_mods.unsupported.join(", ")
        ));
    }

    let beatmap = contents.difficulties[chosen].beatmap.clone();
    let audio = contents.audio(&beatmap);
    if audio.is_none() {
        warnings.push("the beatmap has no audio file; the video will be silent".into());
    }
    let skin = match skin {
        Some(source) => {
            let skin = match source {
                Source::Archive(osk) => parse_osk(osk)?,
                Source::Folder(folder) => read_skin_folder(folder)?,
            };
            if !skin
                .mania_sections
                .iter()
                .any(|s| s.key_count == beatmap.key_count)
            {
                warnings.push(format!(
                    "the skin has no {}K layout; its closest layout or defaults are used",
                    beatmap.key_count
                ));
            }
            skin
        }
        None => SkinBundle::default(),
    };
    Ok(RenderProject {
        background_image: contents.background(&beatmap),
        audio_filename: audio.as_ref().map(|a| a.0.clone()),
        audio: audio.map(|a| a.1),
        beatmap,
        replay,
        skin,
        warnings,
    })
}

impl RenderProject {
    /// "player - artist - title [difficulty]", safe as a Windows file name.
    pub fn suggested_name(&self) -> String {
        let part = |s: &Option<String>| s.clone().unwrap_or_default();
        let name = format!(
            "{} - {} - {} [{}]",
            self.replay.player_name,
            part(&self.beatmap.artist),
            part(&self.beatmap.title),
            part(&self.beatmap.version)
        );
        let cleaned: String = name
            .chars()
            .map(|c| {
                if c.is_control() || r#"<>:"/\|?*"#.contains(c) {
                    '_'
                } else {
                    c
                }
            })
            .take(120)
            .collect();
        cleaned.trim().trim_end_matches('.').to_string()
    }

    /// Renders to `opts.output_path`; the audio is staged in `tmp_dir` for ffmpeg.
    pub fn render(&self, tmp_dir: &Path, mut opts: RenderOptions) -> Result<()> {
        std::fs::create_dir_all(tmp_dir)?;
        let mut staged = None;
        if let (Some(audio), Some(name)) = (&self.audio, &self.audio_filename) {
            let extension = Path::new(name)
                .extension()
                .and_then(|e| e.to_str())
                .filter(|e| e.chars().all(|c| c.is_ascii_alphanumeric()))
                .unwrap_or("mp3");
            let path = tmp_dir.join(format!("{}.{extension}", unique_id()));
            std::fs::write(&path, audio)?;
            opts.audio_path = Some(path.to_string_lossy().into_owned());
            staged = Some(path);
        }
        let background = self.background_image.as_deref().and_then(|bytes| {
            Some(DecodedImage {
                pixmap: std::sync::Arc::new(decode_image(bytes)?),
                is_hd: false,
            })
        });
        let result = render_to_mp4(&self.beatmap, &self.replay, &self.skin, background, &opts);
        if let Some(path) = staged {
            let _ = std::fs::remove_file(path);
        }
        if result.is_err() {
            let _ = std::fs::remove_file(&opts.output_path);
        }
        result
    }
}

pub fn unique_id() -> String {
    use std::sync::atomic::{AtomicU32, Ordering};
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let millis = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();
    format!(
        "{}-{millis}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    /// Sample files live next to the repository, not in it.
    fn example(path: &str) -> Option<Vec<u8>> {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../example-resources");
        std::fs::read(root.join(path)).ok()
    }

    fn simulated_error(replay: &str, map: &str) -> Option<(RenderProject, u32)> {
        let osr = example(&format!("replays/{replay}"))?;
        let osz = example(&format!("corresponding-maps/{map}"))?;
        let project = load_project(&osr, Source::Archive(&osz), None).unwrap();
        let sim = simulate(&project.beatmap, &project.replay);
        let mut counts = [0u32; 6];
        sim.results
            .iter()
            .for_each(|r| counts[r.judgement.index()] += 1);
        println!(
            "{replay}\n  {}K v{} {:?} -> {:?}\n  recorded  {:?}\n  simulated {counts:?}\n  {:?}",
            project.beatmap.key_count,
            project.replay.version,
            project.replay.play_mods.acronyms,
            project.beatmap.version,
            project.replay.counts,
            project.warnings,
        );
        let error = total_error(&sim, &project.replay);
        Some((project, error))
    }

    #[test]
    fn sample_replays_reproduce_their_recorded_judgements() {
        for (replay, map) in [
            (
                "ketrewq - TAG - Astral Stranger [Beginner] (2026-05-18) OsuMania.osr",
                "2202586 TAG - Astral Stranger.osz",
            ),
            (
                "ketrewq - ZXKAI, slxughter - NO BATIDAO [HYPER] (2026-04-22) OsuMania.osr",
                "2524611 ZXKAI_ slxughter - NO BATIDAO.osz",
            ),
            (
                "ketrewq - easynam - silly 300bpm thing [Normal] (2026-04-22) OsuMania.osr",
                "1975192 easynam - silly 300bpm thing.osz",
            ),
            (
                "ketrewq playing penoreri - Everlasting Message (ATing) [ADVANCED] (2026-02-09_20-57).osr",
                "penoreri - Everlasting Message (ATing).osz",
            ),
        ] {
            if let Some((_, error)) = simulated_error(replay, map) {
                println!("  difference {error}");
                assert!(error <= 2, "{replay}: off by {error}");
            }
        }
    }
}
