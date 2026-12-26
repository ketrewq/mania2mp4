//! Compares recomputed judgements with the recorded totals for every mania
//! replay of the installed osu!: `cargo run --release --example check_replays`

use mania2mp4::osu_install::OsuInstall;
use mania2mp4::project::{load_project, Source};
use mania2mp4::render::simulate::{
    combo_with_hold_ticks, expected_judgements, simulate, total_error,
};

fn main() {
    let osu = OsuInstall::find().expect("no osu! installation found");
    println!(
        "{} | skin {:?} | speed {:?}",
        osu.root.display(),
        osu.current_skin(),
        osu.mania_speed()
    );
    let (mut exact, mut checked, mut skipped) = (0, 0, 0);
    for folder in ["Data/r", "Replays"] {
        for entry in std::fs::read_dir(osu.root.join(folder))
            .into_iter()
            .flatten()
            .flatten()
        {
            let path = entry.path();
            if path.extension().is_none_or(|e| e != "osr") {
                continue;
            }
            let bytes = std::fs::read(&path).expect("readable replay");
            let Ok(replay) = mania2mp4::parse::osr::parse_osr(&bytes) else {
                skipped += 1;
                continue;
            };
            let Some(map) = osu.beatmap_folder(&replay.beatmap_md5) else {
                skipped += 1;
                continue;
            };
            let project = match load_project(&bytes, Source::Folder(&map), None) {
                Ok(project) => project,
                Err(error) => {
                    println!("failed: {error}: {}", map.display());
                    continue;
                }
            };
            let sim = simulate(&project.beatmap, &project.replay);
            let error = total_error(&sim, &project.replay);
            let combo = combo_with_hold_ticks(&project.beatmap, &sim.results, &sim.holds)
                .iter()
                .map(|(_, combo)| *combo)
                .max()
                .unwrap_or(0) as i64
                - project.replay.max_combo as i64;
            checked += 1;
            exact += u32::from(error == 0);
            let mut counts = [0u32; 6];
            sim.results
                .iter()
                .for_each(|r| counts[r.judgement.index()] += 1);
            println!(
                "{:>4} off of {:>5} | combo {combo:+} | {}K od{} holds {} {:?} | rec {:?} sim {counts:?} | {}",
                error,
                expected_judgements(&project.beatmap, &project.replay),
                project.beatmap.key_count,
                project.beatmap.overall_difficulty,
                project
                    .beatmap
                    .hit_objects
                    .iter()
                    .filter(|o| o.is_hold)
                    .count(),
                project.replay.play_mods.acronyms,
                project.replay.counts,
                project.beatmap.title.as_deref().unwrap_or(""),
            );
        }
    }
    println!("exact {exact} of {checked}, skipped {skipped}");
}
