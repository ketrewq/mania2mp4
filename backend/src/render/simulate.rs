//! Replays the recorded key presses against the beatmap.
//!
//! An `.osr` only stores inputs plus final totals, so every individual
//! judgement has to be recomputed. Two rule sets exist:
//!  - lazer / ScoreV2: hold heads and tails are judged separately
//!    (`DrawableNote`, `DrawableHoldNote`, `DrawableHoldNoteTail`,
//!    `OrderedHitPolicy` in ppy/osu);
//!  - stable ScoreV1: one judgement per hold, from the combined head+tail error.

use crate::render::judgment::{HitWindows, Judgement};
use crate::types::{ManiaBeatmap, ManiaHitObject, OsrReplay};

/// osu!lazer `TailNote.RELEASE_WINDOW_LENIENCE`.
const RELEASE_LENIENCE: f64 = 1.5;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    Tap,
    Head,
    Tail,
    /// A whole hold note, judged once (ScoreV1).
    Hold,
}

#[derive(Debug, Clone, Copy)]
pub struct NoteResult {
    pub note_index: usize,
    pub column: i32,
    pub time_ms: f64,
    pub judgement: Judgement,
    pub part: Part,
}

#[derive(Debug, Clone, Default)]
pub struct HoldState {
    /// Successful press on the head.
    pub head_hit: Option<f64>,
    /// Time the hold was first let go too early.
    pub broken_at: Option<f64>,
    /// Time the hold was completed successfully (it disappears then).
    pub finished_at: Option<f64>,
    /// Periods during which the key was holding this note.
    pub segments: Vec<(f64, f64)>,
}

#[derive(Debug, Clone, Default)]
pub struct Simulation {
    pub results: Vec<NoteResult>,
    /// Indexed like `beatmap.hit_objects`; default for taps.
    pub holds: Vec<HoldState>,
}

struct Obj {
    index: usize,
    start: f64,
    end: f64,
    hold: bool,
    head: Option<Judgement>,
    head_offset: f64,
    done: bool,
    holding_since: Option<f64>,
}

struct Column<'a> {
    objs: Vec<Obj>,
    first: usize,
    column: i32,
    windows: HitWindows,
    separate_tails: bool,
    out: &'a mut Simulation,
}

impl Column<'_> {
    fn push(&mut self, i: usize, time_ms: f64, judgement: Judgement, part: Part) {
        self.out.results.push(NoteResult {
            note_index: self.objs[i].index,
            column: self.column,
            time_ms,
            judgement,
            part,
        });
    }

    fn stop_holding(&mut self, i: usize, time: f64) {
        if let Some(since) = self.objs[i].holding_since.take() {
            self.out.holds[self.objs[i].index]
                .segments
                .push((since, time));
        }
    }

    fn mark_broken(&mut self, i: usize, time: f64) {
        self.out.holds[self.objs[i].index]
            .broken_at
            .get_or_insert(time);
    }

    fn judge_head(&mut self, i: usize, time: f64, judgement: Judgement) {
        self.objs[i].head = Some(judgement);
        self.objs[i].head_offset = time - self.objs[i].start;
        if judgement != Judgement::Miss {
            let index = self.objs[i].index;
            self.out.holds[index].head_hit = Some(time);
        }
        if self.separate_tails {
            self.push(i, time, judgement, Part::Head);
        }
    }

    fn finish_hold(&mut self, i: usize, time: f64, judgement: Judgement) {
        self.stop_holding(i, time);
        self.objs[i].done = true;
        if judgement == Judgement::Miss {
            self.mark_broken(i, time);
        } else {
            let index = self.objs[i].index;
            self.out.holds[index].finished_at = Some(time);
        }
        let part = if self.separate_tails {
            Part::Tail
        } else {
            Part::Hold
        };
        self.push(i, time, judgement, part);
    }

    fn miss_forcefully(&mut self, i: usize, time: f64) {
        if self.objs[i].hold {
            if self.objs[i].head.is_none() {
                self.judge_head(i, time, Judgement::Miss);
            }
            self.finish_hold(i, time, Judgement::Miss);
        } else {
            self.objs[i].done = true;
            self.push(i, time, Judgement::Miss, Part::Tap);
        }
    }

    fn tail_limit(&self) -> f64 {
        if self.separate_tails {
            self.windows.fifty * RELEASE_LENIENCE
        } else {
            self.windows.one
        }
    }

    /// Applies everything that times out strictly before `time`.
    fn expire(&mut self, time: f64) {
        // Stable has no late 50s: the sample replays only add up if a note is
        // gone once its 100 window has passed.
        let late = if self.separate_tails {
            self.windows.fifty
        } else {
            self.windows.one
        };
        let tail_late = self.tail_limit();
        for i in self.first..self.objs.len() {
            if self.objs[i].start + late >= time {
                break;
            }
            if self.objs[i].done {
                continue;
            }
            let head_deadline = self.objs[i].start + late;
            if !self.objs[i].hold {
                self.miss_forcefully(i, head_deadline);
                continue;
            }
            if self.objs[i].head.is_none() {
                self.judge_head(i, head_deadline, Judgement::Miss);
            }
            let tail_deadline = self.objs[i].end + tail_late;
            if tail_deadline < time {
                // ScoreV1 completes a hold that was never released, counting the
                // tail as a full 50 window late; lazer misses its tail.
                let judgement = if !self.separate_tails && self.objs[i].holding_since.is_some() {
                    self.combined(i, self.windows.fifty)
                } else {
                    Judgement::Miss
                };
                self.finish_hold(i, tail_deadline, judgement);
            }
        }
        while self.first < self.objs.len() && self.objs[self.first].done {
            self.first += 1;
        }
    }

    fn press(&mut self, time: f64) {
        for i in self.first..self.objs.len() {
            let start = self.objs[i].start;
            if time < start - self.windows.miss {
                break;
            }
            if self.objs[i].done {
                continue;
            }
            // OrderedHitPolicy: a note can't be hit once the next one has started.
            if self.separate_tails && self.objs.get(i + 1).is_some_and(|n| time >= n.start) {
                continue;
            }
            if self.objs[i].hold {
                if time > self.objs[i].end + self.windows.fifty {
                    continue;
                }
                self.objs[i].holding_since = Some(time);
                if self.objs[i].head.is_some() {
                    continue;
                }
            }
            let Some(judgement) = self.windows.result_for(time - start) else {
                break;
            };
            if self.objs[i].hold {
                self.judge_head(i, time, judgement);
            } else {
                self.objs[i].done = true;
                self.push(i, time, judgement, Part::Tap);
            }
            if judgement != Judgement::Miss {
                for earlier in self.first..i {
                    if !self.objs[earlier].done && self.objs[earlier].end < start {
                        self.miss_forcefully(earlier, time);
                    }
                }
            }
            break;
        }
    }

    fn release(&mut self, time: f64) {
        for i in self.first..self.objs.len() {
            if self.objs[i].start - self.windows.miss > time {
                break;
            }
            if self.objs[i].done || self.objs[i].holding_since.is_none() {
                continue;
            }
            let offset = time - self.objs[i].end;
            if self.separate_tails {
                match self.windows.result_for(offset / RELEASE_LENIENCE) {
                    Some(judgement) => {
                        let index = self.objs[i].index;
                        let hold = &self.out.holds[index];
                        let combo_break = hold.head_hit.is_none() || hold.broken_at.is_some();
                        let judgement = if combo_break && judgement != Judgement::Miss {
                            Judgement::Fifty
                        } else {
                            judgement
                        };
                        self.finish_hold(i, time, judgement);
                    }
                    None => {
                        self.stop_holding(i, time);
                        self.mark_broken(i, time);
                    }
                }
            } else if offset >= -self.windows.fifty {
                let judgement = self.combined(i, offset);
                self.finish_hold(i, time, judgement);
            } else {
                self.stop_holding(i, time);
                // Letting go before the hold has begun doesn't drop it.
                if time >= self.objs[i].start {
                    self.mark_broken(i, time);
                }
            }
        }
    }

    /// ScoreV1 hold judgement: head error and head+tail error both have limits.
    fn combined(&self, i: usize, tail_offset: f64) -> Judgement {
        let obj = &self.objs[i];
        let hold = &self.out.holds[obj.index];
        if hold.head_hit.is_none() || hold.broken_at.is_some() {
            // A dropped hold only scores if it's picked up and held to the very end.
            return if tail_offset < 0.0 {
                Judgement::Miss
            } else {
                Judgement::Fifty
            };
        }
        let head = obj.head_offset.abs();
        let total = head + tail_offset.abs();
        let w = &self.windows;
        // The whole-millisecond window is scaled, without the half added for lazer.
        let within = |window: f64, k: f64| {
            let limit = (window - 0.5) * k;
            head <= limit && total <= limit * 2.0
        };
        if within(w.max, 1.2) {
            Judgement::Max
        } else if within(w.three, 1.1) {
            Judgement::Three
        } else if within(w.two, 1.0) {
            Judgement::Two
        } else if within(w.one, 1.0) {
            Judgement::One
        } else {
            Judgement::Fifty
        }
    }
}

/// Stable adds one combo for every full 100 ms a hold is held, up to its end.
/// Fitted to the max combos recorded in real replays.
const HOLD_TICK_MS: f64 = 100.0;

/// `(time, combo from then on)` for a stable ScoreV1 play: taps and finished
/// holds add one, held holds tick, and a miss or an early release resets.
pub fn combo_with_hold_ticks(
    beatmap: &ManiaBeatmap,
    results: &[NoteResult],
    holds: &[HoldState],
) -> Vec<(f64, u32)> {
    let mut events: Vec<(f64, bool)> = Vec::new();
    for result in results {
        events.push((result.time_ms, result.judgement != Judgement::Miss));
        if result.part != Part::Hold {
            continue;
        }
        let hold = &holds[result.note_index];
        let end = beatmap.hit_objects[result.note_index].end_time_ms;
        for &(from, to) in &hold.segments {
            let ticks = ((to.min(end) - from) / HOLD_TICK_MS).floor().max(0.0) as u32;
            events.extend((1..=ticks).map(|n| (from + f64::from(n) * HOLD_TICK_MS, true)));
            // Any early release resets the combo, even one just before the hold
            // starts, which doesn't count against its judgement.
            if to < result.time_ms {
                events.push((to, false));
            }
        }
    }
    events.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut combo = 0;
    events
        .into_iter()
        .map(|(time, hit)| {
            combo = if hit { combo + 1 } else { 0 };
            (time, combo)
        })
        .collect()
}

/// How long the combo counter takes to change colour around a hold.
const HOLD_FADE_MS: f64 = 300.0;

/// Times at which the first hold starts being held (true) or the last one stops.
pub fn holding_changes(holds: &[HoldState]) -> Vec<(f64, bool)> {
    let mut edges: Vec<(f64, i32)> = holds
        .iter()
        .flat_map(|hold| &hold.segments)
        .flat_map(|&(from, to)| [(from, 1), (to, -1)])
        .collect();
    edges.sort_by(|a, b| a.0.total_cmp(&b.0));
    let (mut held, mut changes) = (0, Vec::new());
    for (time, step) in edges {
        let before = held > 0;
        held += step;
        if before != (held > 0) {
            changes.push((time, held > 0));
        }
    }
    changes
}

/// How far the combo counter is towards the skin's hold colour, 0 to 1. Every
/// change starts a fade, and stable lets an unfinished fade end before it shows
/// the next one (seen in a screen recording).
pub fn hold_tint(changes: &[(f64, bool)], time: f64) -> f32 {
    let started = changes.partition_point(|(at, _)| *at <= time);
    let running = changes[..started].partition_point(|(at, _)| at + HOLD_FADE_MS <= time);
    let (progress, holding) = match changes[..started].get(running) {
        Some((at, holding)) => ((time - at) / HOLD_FADE_MS, *holding),
        None => match started.checked_sub(1) {
            Some(last) => (1.0, changes[last].1),
            None => return 0.0,
        },
    };
    (if holding { progress } else { 1.0 - progress }) as f32
}

/// Press/release edges per column, in time order.
pub fn key_transitions(replay: &OsrReplay, key_count: usize) -> Vec<Vec<(f64, bool)>> {
    let mut out = vec![Vec::new(); key_count];
    let mut previous = 0u32;
    for frame in &replay.frames {
        let changed = previous ^ frame.key_mask;
        for (column, events) in out.iter_mut().enumerate() {
            let bit = 1u32 << column;
            if changed & bit != 0 {
                events.push((frame.time_ms, frame.key_mask & bit != 0));
            }
        }
        previous = frame.key_mask;
    }
    out
}

pub fn simulate(beatmap: &ManiaBeatmap, replay: &OsrReplay) -> Simulation {
    let mods = &replay.play_mods;
    let windows = HitWindows::for_play(
        mods.overall_difficulty
            .unwrap_or(beatmap.overall_difficulty),
        mods,
    );
    let key_count = beatmap.key_count.max(1) as usize;
    let mut sim = Simulation {
        results: Vec::with_capacity(beatmap.hit_objects.len()),
        holds: vec![HoldState::default(); beatmap.hit_objects.len()],
    };

    let mut columns: Vec<Vec<Obj>> = (0..key_count).map(|_| Vec::new()).collect();
    for (index, object) in beatmap.hit_objects.iter().enumerate() {
        if let Some(column) = columns.get_mut(object.column.max(0) as usize) {
            column.push(Obj {
                index,
                start: object.start_time_ms,
                end: object.end_time_ms,
                hold: object.is_hold,
                head: None,
                head_offset: 0.0,
                done: false,
                holding_since: None,
            });
        }
    }

    for (number, (objs, events)) in columns
        .into_iter()
        .zip(key_transitions(replay, key_count))
        .enumerate()
    {
        let mut column = Column {
            objs,
            first: 0,
            column: number as i32,
            windows,
            separate_tails: mods.separate_tails(),
            out: &mut sim,
        };
        for (time, pressed) in events {
            column.expire(time);
            if pressed {
                column.press(time);
            } else {
                column.release(time);
            }
        }
        column.expire(f64::INFINITY);
    }

    sim.results.sort_by(|a, b| a.time_ms.total_cmp(&b.time_ms));
    sim
}

/// Number of judgements a complete play of this map produces.
pub fn expected_judgements(beatmap: &ManiaBeatmap, replay: &OsrReplay) -> usize {
    let holds = beatmap.hit_objects.iter().filter(|o| o.is_hold).count();
    beatmap.hit_objects.len()
        + if replay.play_mods.separate_tails() {
            holds
        } else {
            0
        }
}

/// How far the simulated totals are from the recorded ones (0 = exact).
pub fn total_error(sim: &Simulation, replay: &OsrReplay) -> u32 {
    let mut counts = [0u32; 6];
    for result in &sim.results {
        counts[result.judgement.index()] += 1;
    }
    counts
        .iter()
        .zip(replay.counts)
        .map(|(&a, b)| a.abs_diff(b))
        .sum()
}

/// Applies the mods that change where or what the notes are.
pub fn apply_mods(beatmap: &mut ManiaBeatmap, replay: &OsrReplay) {
    let mods = &replay.play_mods;
    let key_count = beatmap.key_count;
    if mods.hold_off {
        for object in &mut beatmap.hit_objects {
            object.is_hold = false;
            object.end_time_ms = object.start_time_ms;
        }
    }
    if mods.invert {
        beatmap.hit_objects = invert(beatmap);
    }
    if mods.mirror {
        for object in &mut beatmap.hit_objects {
            object.column = key_count - 1 - object.column;
        }
    }
    if mods.random {
        let order = infer_random_columns(beatmap, replay);
        for object in &mut beatmap.hit_objects {
            object.column = order[object.column as usize] as i32;
        }
    }
}

/// ManiaModInvert: gaps between notes become holds.
fn invert(beatmap: &ManiaBeatmap) -> Vec<ManiaHitObject> {
    let mut out = Vec::new();
    for column in 0..beatmap.key_count {
        let starts: Vec<f64> = beatmap
            .hit_objects
            .iter()
            .filter(|o| o.column == column)
            .map(|o| o.start_time_ms)
            .collect();
        for pair in starts.windows(2) {
            let mut red_lines = beatmap.timing_points.iter().filter(|p| !p.inherited);
            let first = red_lines.next();
            let beat_length = red_lines
                .take_while(|p| p.time_ms <= pair[1])
                .last()
                .or(first)
                .map_or(1000.0, |p| p.beat_length);
            let gap = pair[1] - pair[0];
            out.push(ManiaHitObject {
                column,
                start_time_ms: pair[0],
                end_time_ms: pair[0] + (gap / 2.0).max(gap - beat_length / 4.0),
                is_hold: true,
            });
        }
    }
    out.sort_by(|a, b| a.start_time_ms.total_cmp(&b.start_time_ms));
    out
}

/// The Random mod's seed isn't reliably stored (stable never writes a usable
/// one), but the player's own presses reveal which key each column went to.
fn infer_random_columns(beatmap: &ManiaBeatmap, replay: &OsrReplay) -> Vec<usize> {
    let n = beatmap.key_count.max(1) as usize;
    let presses: Vec<Vec<f64>> = key_transitions(replay, n)
        .into_iter()
        .map(|events| events.iter().filter(|e| e.1).map(|e| e.0).collect())
        .collect();
    let mut score = vec![vec![0i64; n]; n];
    for object in &beatmap.hit_objects {
        for (key, times) in presses.iter().enumerate() {
            let at = times.partition_point(|&t| t < object.start_time_ms);
            let nearest = [at.checked_sub(1), Some(at)]
                .into_iter()
                .flatten()
                .filter_map(|i| times.get(i))
                .map(|t| (t - object.start_time_ms).abs())
                .fold(f64::INFINITY, f64::min);
            if nearest <= 60.0 {
                score[object.column as usize][key] += (61.0 - nearest) as i64;
            }
        }
    }
    let mut order: Vec<usize> = (0..n).collect();
    // Pairwise swaps to a fixed point; n <= 18, so this is effectively free.
    let mut improved = true;
    while improved {
        improved = false;
        for a in 0..n {
            for b in a + 1..n {
                let now = score[a][order[a]] + score[b][order[b]];
                let swapped = score[a][order[b]] + score[b][order[a]];
                if swapped > now {
                    order.swap(a, b);
                    improved = true;
                }
            }
        }
    }
    order
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::{PlayMods, ReplayFrame};

    fn map(key_count: i32, objects: &[(i32, f64, f64)]) -> ManiaBeatmap {
        ManiaBeatmap {
            key_count,
            overall_difficulty: 5.0,
            hit_objects: objects
                .iter()
                .map(|&(column, start, end)| ManiaHitObject {
                    column,
                    start_time_ms: start,
                    end_time_ms: end,
                    is_hold: end > start,
                })
                .collect(),
            ..Default::default()
        }
    }

    fn replay(classic: bool, frames: &[(f64, u32)]) -> OsrReplay {
        OsrReplay {
            play_mods: PlayMods {
                classic,
                ..Default::default()
            },
            frames: frames
                .iter()
                .map(|&(time_ms, key_mask)| ReplayFrame { time_ms, key_mask })
                .collect(),
            ..Default::default()
        }
    }

    fn judgements(sim: &Simulation) -> Vec<Judgement> {
        sim.results.iter().map(|r| r.judgement).collect()
    }

    #[test]
    fn every_key_mode_registers_its_own_columns() {
        for keys in 1..=18 {
            let objects: Vec<_> = (0..keys)
                .map(|c| (c, 1000.0 + c as f64 * 500.0, 0.0))
                .map(|(c, s, _)| (c, s, s))
                .collect();
            let frames: Vec<_> = objects
                .iter()
                .flat_map(|&(c, s, _)| [(s, 1u32 << c), (s + 50.0, 0)])
                .collect();
            let sim = simulate(&map(keys, &objects), &replay(false, &frames));
            assert_eq!(
                judgements(&sim),
                vec![Judgement::Max; keys as usize],
                "{keys}K"
            );
        }
    }

    #[test]
    fn lazer_judges_head_and_tail_separately() {
        let m = map(4, &[(1, 1000.0, 2000.0)]);
        let sim = simulate(&m, &replay(false, &[(1000.0, 2), (2000.0, 0)]));
        assert_eq!(judgements(&sim), [Judgement::Max, Judgement::Max]);
        assert_eq!(sim.holds[0].segments, [(1000.0, 2000.0)]);

        // dropped, picked up again: tail is capped at 50.
        let dropped = replay(false, &[(1000.0, 2), (1300.0, 0), (1500.0, 2), (2000.0, 0)]);
        let sim = simulate(&m, &dropped);
        assert_eq!(judgements(&sim), [Judgement::Max, Judgement::Fifty]);
        assert_eq!(sim.holds[0].broken_at, Some(1300.0));
    }

    #[test]
    fn stable_judges_a_hold_once() {
        let m = map(4, &[(1, 1000.0, 2000.0)]);
        let sim = simulate(&m, &replay(true, &[(1000.0, 2), (2000.0, 0)]));
        assert_eq!(judgements(&sim), [Judgement::Max]);
        let sim = simulate(&m, &replay(true, &[(1000.0, 2), (1300.0, 0)]));
        assert_eq!(judgements(&sim), [Judgement::Miss]);
    }

    #[test]
    fn letting_go_before_a_hold_starts_does_not_drop_it() {
        let m = map(1, &[(0, 1000.0, 1200.0)]);
        let frames = [(940.0, 1), (999.0, 0), (1040.0, 1), (1210.0, 0)];
        let sim = simulate(&m, &replay(true, &frames));
        assert_eq!(sim.holds[0].broken_at, None);
        assert!(judgements(&sim)[0].index() < Judgement::Fifty.index());
    }

    #[test]
    fn holding_adds_combo_every_100_ms() {
        let beatmap = map(1, &[(0, 1000.0, 1350.0), (0, 2000.0, 2500.0)]);
        // The first is held to its end, the second let go far too early.
        let replay = replay(
            true,
            &[
                (1000.0, 1),
                (1352.0, 0),
                (2000.0, 1),
                (2150.0, 0),
                (3000.0, 0),
            ],
        );
        let sim = simulate(&beatmap, &replay);
        let combos = combo_with_hold_ticks(&beatmap, &sim.results, &sim.holds);
        assert_eq!(
            combos[..6],
            [
                (1100.0, 1),
                (1200.0, 2),
                (1300.0, 3),
                (1352.0, 4),
                (2100.0, 5),
                (2150.0, 0)
            ]
        );
    }

    #[test]
    fn combo_colour_fades_one_after_another() {
        let changes = [(1000.0, true), (1200.0, false)];
        assert_eq!(hold_tint(&changes, 900.0), 0.0);
        assert_eq!(hold_tint(&changes, 1150.0), 0.5);
        assert!(hold_tint(&changes, 1290.0) > 0.9);
        assert_eq!(hold_tint(&changes, 1350.0), 0.5);
        assert_eq!(hold_tint(&changes, 1600.0), 0.0);
    }

    #[test]
    fn unpressed_notes_are_missed() {
        let sim = simulate(&map(7, &[(6, 1000.0, 1000.0)]), &replay(false, &[(0.0, 0)]));
        assert_eq!(judgements(&sim), [Judgement::Miss]);
    }

    #[test]
    fn random_columns_are_recovered_from_the_presses() {
        let mut m = map(
            4,
            &[
                (0, 1000.0, 1000.0),
                (1, 1500.0, 1500.0),
                (2, 2000.0, 2000.0),
                (3, 2500.0, 2500.0),
            ],
        );
        // 0->2, 1->0, 2->3, 3->1
        let mut r = replay(
            false,
            &[
                (1000.0, 4),
                (1050.0, 0),
                (1500.0, 1),
                (1550.0, 0),
                (2000.0, 8),
                (2050.0, 0),
                (2500.0, 2),
                (2550.0, 0),
            ],
        );
        r.play_mods.random = true;
        apply_mods(&mut m, &r);
        let columns: Vec<_> = m.hit_objects.iter().map(|o| o.column).collect();
        assert_eq!(columns, [2, 0, 3, 1]);
    }
}
