use serde::Serialize;

#[derive(Debug, Clone, Copy, Serialize)]
pub struct Rgba(pub u8, pub u8, pub u8, pub u8);

impl Rgba {
    pub const WHITE: Rgba = Rgba(255, 255, 255, 255);
    pub const BLACK_OPAQUE: Rgba = Rgba(0, 0, 0, 255);

    pub fn to_array(self) -> [u8; 4] {
        [self.0, self.1, self.2, self.3]
    }

    pub fn premultiplied(self) -> tiny_skia::PremultipliedColorU8 {
        let a = self.3 as u32;
        let mul = |c: u8| -> u8 { ((c as u32 * a + 127) / 255) as u8 };
        tiny_skia::PremultipliedColorU8::from_rgba(mul(self.0), mul(self.1), mul(self.2), self.3)
            .unwrap_or_else(|| tiny_skia::PremultipliedColorU8::from_rgba(0, 0, 0, 0).unwrap())
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct ManiaHitObject {
    pub column: i32,
    pub start_time_ms: f64,
    pub end_time_ms: f64,
    pub is_hold: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct TimingPoint {
    pub time_ms: f64,
    pub beat_length: f64,
    pub meter: i32,
    pub inherited: bool,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct ManiaBeatmap {
    pub format_version: i32,
    pub mode: i32,
    pub key_count: i32,
    pub overall_difficulty: f64,
    pub hp_drain_rate: f64,
    pub title: Option<String>,
    pub artist: Option<String>,
    pub creator: Option<String>,
    pub version: Option<String>,
    pub audio_filename: Option<String>,
    pub background_filename: Option<String>,
    pub hit_objects: Vec<ManiaHitObject>,
    pub timing_points: Vec<TimingPoint>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ReplayFrame {
    pub time_ms: f64,
    pub key_mask: u32,
}

/// Gameplay-affecting mods, from the legacy bit field or lazer's score info.
#[derive(Debug, Clone, Serialize)]
pub struct PlayMods {
    pub acronyms: Vec<String>,
    /// Playback rate (DT/NC 1.5, HT/DC 0.75, or lazer's custom value).
    pub rate: f64,
    /// Whether the rate change also shifts pitch (NC/DC).
    pub adjust_pitch: bool,
    /// Stable hit windows and combined hold judgements.
    pub classic: bool,
    pub score_v2: bool,
    /// Recorded by lazer (hold tails are separate results even with Classic).
    pub lazer: bool,
    /// HR 1.4, EZ 1/1.4.
    pub difficulty_multiplier: f64,
    pub overall_difficulty: Option<f64>,
    pub mirror: bool,
    pub random: bool,
    pub hold_off: bool,
    pub invert: bool,
    pub constant_speed: bool,
    pub hidden: bool,
    pub fade_in: bool,
    /// Mods whose visual or timing effect is not reproduced.
    pub unsupported: Vec<String>,
}

impl Default for PlayMods {
    fn default() -> Self {
        Self {
            acronyms: Vec::new(),
            rate: 1.0,
            adjust_pitch: false,
            classic: false,
            score_v2: false,
            lazer: false,
            difficulty_multiplier: 1.0,
            overall_difficulty: None,
            mirror: false,
            random: false,
            hold_off: false,
            invert: false,
            constant_speed: false,
            hidden: false,
            fade_in: false,
            unsupported: Vec::new(),
        }
    }
}

impl PlayMods {
    pub fn separate_tails(&self) -> bool {
        self.lazer || self.score_v2 || !self.classic
    }
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct OsrReplay {
    pub mode: u8,
    pub version: u32,
    pub beatmap_md5: String,
    pub player_name: String,
    pub replay_md5: String,
    pub count_300: u16,
    pub count_100: u16,
    pub count_50: u16,
    pub count_geki: u16,
    pub count_katu: u16,
    pub count_miss: u16,
    pub total_score: u32,
    pub max_combo: u16,
    pub perfect_combo: bool,
    pub mods: u32,
    pub life_bar_graph: String,
    pub timestamp_ticks: u64,
    pub frames: Vec<ReplayFrame>,
    pub play_mods: PlayMods,
    /// MAX, 300, 200, 100, 50, MISS.
    pub counts: [u32; 6],
}

#[derive(Debug, Clone)]
pub struct SkinManiaSection {
    pub key_count: i32,
    pub raw: std::collections::HashMap<String, String>,
}

#[derive(Debug, Clone, Default)]
pub struct SkinBundle {
    pub skin_name: Option<String>,
    pub has_skin_ini: bool,
    pub file_map: std::collections::HashMap<String, bytes::Bytes>,
    pub mania_sections: Vec<SkinManiaSection>,
    pub general: std::collections::HashMap<String, String>,
    pub fonts: std::collections::HashMap<String, String>,
}

#[derive(Debug, Clone)]
pub struct RenderProject {
    pub beatmap: ManiaBeatmap,
    pub replay: OsrReplay,
    pub skin: SkinBundle,
    pub audio: Option<bytes::Bytes>,
    pub audio_filename: Option<String>,
    pub background_image: Option<bytes::Bytes>,
    /// Things the user should know about how this was interpreted.
    pub warnings: Vec<String>,
}
