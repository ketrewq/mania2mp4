//! The osu! (stable) installation on this computer: skins, settings, songs.
//! Everything here only reads.

use std::path::{Path, PathBuf};

use crate::error::Result;
use crate::parse::binary::BinaryReader;

#[derive(Debug, Clone)]
pub struct OsuInstall {
    pub root: PathBuf,
}

impl OsuInstall {
    /// `OSU_DIR`, then where Windows says osu! is, then its default folder.
    pub fn find() -> Option<Self> {
        let mut candidates: Vec<PathBuf> = Vec::new();
        candidates.extend(std::env::var_os("OSU_DIR").map(PathBuf::from));
        #[cfg(windows)]
        candidates.extend(registered_folders());
        candidates
            .extend(std::env::var_os("LOCALAPPDATA").map(|local| Path::new(&local).join("osu!")));
        candidates.into_iter().find_map(Self::at)
    }

    pub fn at(root: PathBuf) -> Option<Self> {
        // lazer has an osu!.exe too, but no Skins folder.
        root.join("Skins").is_dir().then_some(Self { root })
    }

    /// Names of the installed skins, sorted the way osu! lists them.
    pub fn skins(&self) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(self.root.join("Skins"))
            .into_iter()
            .flatten()
            .flatten()
            .filter(|entry| entry.path().is_dir())
            .filter_map(|entry| entry.file_name().into_string().ok())
            .collect();
        names.sort_by_key(|name| name.to_lowercase());
        names
    }

    /// Folder of an installed skin; `name` must be one of `skins()`.
    pub fn skin_folder(&self, name: &str) -> Option<PathBuf> {
        self.skins()
            .iter()
            .any(|skin| skin == name)
            .then(|| self.root.join("Skins").join(name))
    }

    /// One value from `osu!.<user>.cfg`. That file also holds login data, so
    /// nothing but the requested key is ever returned.
    fn setting(&self, key: &str) -> Option<String> {
        let user = std::env::var("USERNAME").ok()?;
        let text = std::fs::read_to_string(self.root.join(format!("osu!.{user}.cfg"))).ok()?;
        text.lines()
            .filter_map(|line| line.split_once('='))
            .find(|(name, _)| name.trim() == key)
            .map(|(_, value)| value.trim().to_string())
    }

    pub fn current_skin(&self) -> Option<String> {
        let skin = self.setting("Skin")?;
        self.skin_folder(&skin).map(|_| skin)
    }

    pub fn mania_speed(&self) -> Option<f32> {
        let speed = self.setting("ManiaSpeed")?.parse().ok()?;
        (1.0..=100.0).contains(&speed).then_some(speed)
    }

    pub fn songs(&self) -> PathBuf {
        // `join` keeps an absolute BeatmapDirectory as it is.
        self.root.join(
            self.setting("BeatmapDirectory")
                .unwrap_or_else(|| "Songs".into()),
        )
    }

    /// Folder of the map with this .osu hash, from osu!'s own database.
    pub fn beatmap_folder(&self, md5: &str) -> Option<PathBuf> {
        if md5.len() != 32 || !md5.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        let database = std::fs::read(self.root.join("osu!.db")).ok()?;
        let version = u32::from_le_bytes(database.get(..4)?.try_into().ok()?);
        let needle = md5.to_ascii_lowercase();
        let at = database
            .windows(needle.len())
            .position(|window| window == needle.as_bytes())?;
        let folder = folder_after_hash(&database[at + needle.len()..], version).ok()?;
        let path = self.songs().join(folder.trim());
        path.is_dir().then_some(path)
    }
}

/// Reads the rest of an osu!.db beatmap entry, from just behind its MD5, up to
/// the folder name. Layout: https://github.com/ppy/osu/wiki/Legacy-database-file-structure
fn folder_after_hash(data: &[u8], version: u32) -> Result<String> {
    let mut r = BinaryReader::new(data);
    r.read_osu_string()?; // .osu file name
    r.read_bytes(1 + 3 * 2 + 8)?; // status, object counts, modification time
    if version < 20_140_609 {
        r.read_bytes(4)?;
    } else {
        r.read_bytes(4 * 4)?;
    }
    r.read_bytes(8)?; // slider velocity
    if version >= 20_140_609 {
        // Star ratings: int + double pairs, int + float since 2025.
        let pair = if version >= 20_250_107 { 10 } else { 14 };
        for _ in 0..4 {
            let pairs = r.read_u32()? as usize;
            r.read_bytes(pairs.saturating_mul(pair))?;
        }
    }
    r.read_bytes(3 * 4)?; // drain time, total time, preview time
    let timing_points = r.read_u32()? as usize;
    r.read_bytes(timing_points.saturating_mul(17))?;
    r.read_bytes(3 * 4 + 4 + 2 + 4 + 1)?; // ids, grades, offset, stacking, mode
    r.read_osu_string()?; // source
    r.read_osu_string()?; // tags
    r.read_bytes(2)?; // online offset
    r.read_osu_string()?; // title font
    r.read_bytes(1 + 8 + 1)?; // unplayed, last played, osz2
    r.read_osu_string()
}

#[cfg(windows)]
fn registered_folders() -> Vec<PathBuf> {
    use winreg::enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};
    use winreg::RegKey;
    let keys = [
        r"SOFTWARE\Classes\osustable.File.osk\Shell\Open\Command",
        r"SOFTWARE\Classes\osu!\shell\open\command",
        r"SOFTWARE\Classes\osu\shell\open\command",
    ];
    [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE]
        .into_iter()
        .flat_map(|root| keys.map(|key| (root, key)))
        .filter_map(|(root, key)| {
            let command: String = RegKey::predef(root)
                .open_subkey(key)
                .ok()?
                .get_value("")
                .ok()?;
            // "D:\osu!\osu!.exe" "%1"
            let exe = command
                .trim_start_matches('"')
                .split('"')
                .next()?
                .to_string();
            Path::new(&exe).parent().map(Path::to_path_buf)
        })
        .collect()
}
