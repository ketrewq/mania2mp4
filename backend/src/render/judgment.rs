//! Hit windows + V1 mania scoring.
//!
//! Window table sourced from osu.Game.Rulesets.Mania.Scoring.ManiaHitWindows.
//! Scoring formula from the osu! wiki:
//!   base = (max_score * mod_mul * 0.5 / n) * (hit_value / 320)
//!   bonus = (max_score * mod_mul * 0.5 / n) * (hit_bonus_value * sqrt(bonus) / 320)
//!   score += base + bonus
//!   bonus += delta_add - delta_sub / mod_div
//!
//! ScoreV1 accuracy is intentionally separate from score value: MAX contributes
//! 320 to score, but both MAX and 300 contribute 300 to accuracy. ScoreV2 uses
//! 305 for MAX and as its accuracy denominator.

use serde::Serialize;

use crate::types::PlayMods;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
pub enum Judgement {
    Max,
    Three,
    Two,
    One,
    Fifty,
    Miss,
}

impl Judgement {
    pub const ALL: [Judgement; 6] = [
        Judgement::Max,
        Judgement::Three,
        Judgement::Two,
        Judgement::One,
        Judgement::Fifty,
        Judgement::Miss,
    ];

    pub fn index(self) -> usize {
        self as usize
    }

    pub fn score_value(self) -> u32 {
        match self {
            Judgement::Max => 320,
            Judgement::Three => 300,
            Judgement::Two => 200,
            Judgement::One => 100,
            Judgement::Fifty => 50,
            Judgement::Miss => 0,
        }
    }
    pub fn bonus_value(self) -> f64 {
        match self {
            Judgement::Max => 32.0,
            Judgement::Three => 32.0,
            Judgement::Two => 16.0,
            Judgement::One => 8.0,
            Judgement::Fifty => 4.0,
            Judgement::Miss => 0.0,
        }
    }
    pub fn bonus_delta(self) -> (f64, f64) {
        match self {
            Judgement::Max => (2.0, 0.0),
            Judgement::Three => (1.0, 0.0),
            Judgement::Two => (0.0, 8.0),
            Judgement::One => (0.0, 24.0),
            Judgement::Fifty => (0.0, 44.0),
            Judgement::Miss => (0.0, f64::INFINITY),
        }
    }

    pub fn accuracy_value(self, score_v2: bool) -> f64 {
        match self {
            Judgement::Max if score_v2 => 305.0,
            Judgement::Max | Judgement::Three => 300.0,
            Judgement::Two => 200.0,
            Judgement::One => 100.0,
            Judgement::Fifty => 50.0,
            Judgement::Miss => 0.0,
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct HitWindows {
    pub max: f64,
    pub three: f64,
    pub two: f64,
    pub one: f64,
    pub fifty: f64,
    pub miss: f64,
}

impl HitWindows {
    /// Port of `ManiaHitWindows.updateWindows` (mania-specific beatmaps).
    pub fn for_play(od: f64, mods: &PlayMods) -> Self {
        let multiplier = mods.rate / mods.difficulty_multiplier;
        let window = |ms: f64| (ms * multiplier).floor() + 0.5;
        let easier = 3.0 * (10.0 - od).clamp(0.0, 10.0);
        let max = if mods.classic && !mods.score_v2 {
            16.0
        } else if od > 5.0 {
            19.4 + (13.9 - 19.4) * (od - 5.0) / 5.0
        } else {
            19.4 + (19.4 - 22.4) * (od - 5.0) / 5.0
        };
        // The remaining ranges are linear in OD: (64,49,34), (97,82,67), ...
        Self {
            max: window(max),
            three: window(34.0 + easier),
            two: window(67.0 + easier),
            one: window(97.0 + easier),
            fifty: window(121.0 + easier),
            miss: window(158.0 + easier),
        }
    }

    /// `HitWindows.ResultFor`: None means the input was outside every window.
    pub fn result_for(&self, offset_ms: f64) -> Option<Judgement> {
        let offset = offset_ms.abs();
        [
            self.max, self.three, self.two, self.one, self.fifty, self.miss,
        ]
        .iter()
        .position(|&window| offset <= window)
        .map(|index| Judgement::ALL[index])
    }
}

const MAX_SCORE: f64 = 1_000_000.0;
// Mod multipliers are not needed: the progression is rescaled to the recorded score.
const MOD_MULTIPLIER: f64 = 1.0;
const MOD_DIVIDER: f64 = 1.0; // Bonus divisor for mod_multiplier influence on bonus decay.

#[derive(Debug, Clone, Serialize)]
pub struct ScoreState {
    pub score: f64,
    pub combo: u32,
    pub max_combo: u32,
    pub bonus: f64,
    pub judgements: std::collections::HashMap<String, u32>,
    pub judged_count: u32,
    pub acc_weighted_sum: f64,
    pub accuracy: f64,
    #[serde(skip)]
    score_v2: bool,
}

impl ScoreState {
    pub fn new(score_v2: bool) -> Self {
        let mut judgements = std::collections::HashMap::new();
        for j in ["MAX", "300", "200", "100", "50", "MISS"] {
            judgements.insert(j.to_string(), 0);
        }
        Self {
            score: 0.0,
            combo: 0,
            max_combo: 0,
            bonus: 100.0,
            judgements,
            judged_count: 0,
            acc_weighted_sum: 0.0,
            accuracy: 1.0,
            score_v2,
        }
    }

    /// Replaces the ScoreV1 estimate with lazer's standardised formula
    /// (`ManiaScoreProcessor.ComputeTotalScore`), before the mod multiplier.
    pub fn standardised_scores(judgements: &[Judgement]) -> Vec<f64> {
        let combo_weight =
            |combo: u32| (combo.max(1) as f64).log(4.0).max(0.5).min(400f64.log(4.0));
        let total = judgements.len().max(1) as f64;
        let maximum: f64 = (1..=judgements.len() as u32)
            .map(|combo| 300.0 * combo_weight(combo))
            .sum();
        let (mut combo, mut portion, mut base) = (0u32, 0.0, 0.0);
        let mut scores = vec![0.0];
        for (index, &judgement) in judgements.iter().enumerate() {
            combo = if judgement == Judgement::Miss {
                0
            } else {
                combo + 1
            };
            portion += judgement.accuracy_value(false) * combo_weight(combo);
            base += judgement.accuracy_value(true);
            let judged = (index + 1) as f64;
            let accuracy: f64 = base / (judged * 305.0);
            scores.push(
                150_000.0 * portion / maximum
                    + 850_000.0 * accuracy.powf(2.0 + 2.0 * accuracy) * judged / total,
            );
        }
        scores
    }

    pub fn apply(&mut self, j: Judgement, total_notes: u32) {
        let key = match j {
            Judgement::Max => "MAX",
            Judgement::Three => "300",
            Judgement::Two => "200",
            Judgement::One => "100",
            Judgement::Fifty => "50",
            Judgement::Miss => "MISS",
        };
        *self.judgements.entry(key.into()).or_insert(0) += 1;

        match j {
            Judgement::Miss => {
                self.combo = 0;
            }
            _ => {
                self.combo += 1;
                self.max_combo = self.max_combo.max(self.combo);
            }
        }

        let (add, sub) = j.bonus_delta();
        self.bonus = (self.bonus + add - sub / MOD_DIVIDER).clamp(0.0, 100.0);

        let n = total_notes.max(1) as f64;
        let per = MAX_SCORE * MOD_MULTIPLIER * 0.5 / n;
        let base = per * (j.score_value() as f64 / 320.0);
        let bonus_score = per * (j.bonus_value() * self.bonus.sqrt() / 320.0);
        self.score += base + bonus_score;

        self.judged_count += 1;
        self.acc_weighted_sum += j.accuracy_value(self.score_v2);
        let maximum = if self.score_v2 { 305.0 } else { 300.0 };
        let denom = (self.judged_count as f64) * maximum;
        self.accuracy = if denom > 0.0 {
            self.acc_weighted_sum / denom
        } else {
            1.0
        };
    }
}
