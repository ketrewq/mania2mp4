//! Sequential scroll (osu!mania stable/lazer) timeline.
//!
//! We want `position_at(t)` such that the vertical gap between a note and the
//! hit line is `(position_at(note_time) - position_at(current_time)) / time_range * scroll_length`.
//!
//! `multiplier(t)` is piecewise-constant, as in lazer's DrawableManiaRuleset:
//! scroll velocity (reset to 1 by every red line, set by green lines) times
//! `most common beat length / current beat length`.
//!
//! `position_at(t)` is the integral of `multiplier` from 0 to t.

use crate::types::TimingPoint;

#[derive(Debug, Clone)]
struct Segment {
    start_time: f64,
    multiplier: f64,
    cum_at_start: f64,
}

#[derive(Debug, Clone)]
pub struct ScrollTimeline {
    segments: Vec<Segment>,
}

/// `Beatmap.GetMostCommonBeatLength`.
fn most_common_beat_length(red: &[&TimingPoint], last_object_time: f64) -> f64 {
    let mut totals: Vec<(f64, f64)> = Vec::new();
    for (i, point) in red.iter().enumerate() {
        let start = if i == 0 { 0.0 } else { point.time_ms };
        let end = red.get(i + 1).map_or(last_object_time, |next| next.time_ms);
        let duration = if point.time_ms > last_object_time {
            0.0
        } else {
            end - start
        };
        let key = (point.beat_length * 1000.0).round() / 1000.0;
        match totals.iter_mut().find(|t| t.0 == key) {
            Some(total) => total.1 += duration,
            None => totals.push((key, duration)),
        }
    }
    totals
        .into_iter()
        .reduce(|best, t| if t.1 > best.1 { t } else { best })
        .map_or(1000.0, |t| t.0)
}

impl ScrollTimeline {
    pub fn constant() -> Self {
        Self {
            segments: Vec::new(),
        }
    }

    pub fn build(timing_points: &[TimingPoint], last_object_time: f64) -> Self {
        let mut points: Vec<&TimingPoint> = timing_points
            .iter()
            .filter(|p| p.inherited || (p.beat_length.is_finite() && p.beat_length > 0.0))
            .collect();
        // Red lines first at equal times, so a green line on the same beat wins.
        points.sort_by(|a, b| {
            a.time_ms
                .total_cmp(&b.time_ms)
                .then_with(|| a.inherited.cmp(&b.inherited))
        });
        let red: Vec<&TimingPoint> = points.iter().filter(|p| !p.inherited).copied().collect();
        let base = most_common_beat_length(&red, last_object_time);

        // Green lines before the first red line use lazer's default 60 BPM.
        let mut beat_length = 1000.0;
        let mut segments: Vec<Segment> = Vec::new();
        for point in points {
            let velocity = if point.inherited {
                if point.beat_length < 0.0 {
                    (-100.0 / point.beat_length).clamp(0.01, 10.0)
                } else {
                    1.0
                }
            } else {
                beat_length = point.beat_length;
                1.0
            };
            let multiplier = velocity * base / beat_length;
            match segments.last_mut() {
                Some(last) if last.start_time == point.time_ms => last.multiplier = multiplier,
                Some(last) => {
                    let cum_at_start =
                        last.cum_at_start + last.multiplier * (point.time_ms - last.start_time);
                    segments.push(Segment {
                        start_time: point.time_ms,
                        multiplier,
                        cum_at_start,
                    });
                }
                None => segments.push(Segment {
                    start_time: point.time_ms,
                    multiplier,
                    cum_at_start: 0.0,
                }),
            }
        }
        Self { segments }
    }

    pub fn position_at(&self, time: f64) -> f64 {
        let index = self.segments.partition_point(|s| s.start_time <= time);
        // The first control point also applies to everything before it.
        match self.segments.get(index.saturating_sub(1)) {
            Some(s) => s.cum_at_start + s.multiplier * (time - s.start_time),
            None => time,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn point(time_ms: f64, beat_length: f64, inherited: bool) -> TimingPoint {
        TimingPoint {
            time_ms,
            beat_length,
            meter: 4,
            inherited,
        }
    }

    #[test]
    fn bpm_changes_and_green_lines_scale_the_scroll() {
        let timeline = ScrollTimeline::build(
            &[
                point(0.0, 500.0, false),
                point(10_000.0, 250.0, false), // double BPM
                point(11_000.0, -200.0, true), // half SV
                point(12_000.0, 500.0, false), // back, SV reset
            ],
            60_000.0,
        );
        let speed = |t: f64| timeline.position_at(t + 1.0) - timeline.position_at(t);
        assert!((speed(-500.0) - 1.0).abs() < 1e-9);
        assert!((speed(5_000.0) - 1.0).abs() < 1e-9);
        assert!((speed(10_500.0) - 2.0).abs() < 1e-9);
        assert!((speed(11_500.0) - 1.0).abs() < 1e-9);
        assert!((speed(13_000.0) - 1.0).abs() < 1e-9);
    }
}
