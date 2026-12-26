use std::collections::HashMap;
use std::io::Read;
use std::path::Path;

use bytes::Bytes;

use crate::error::{AppError, Result};
use crate::parse::osu_file::parse_osu_beatmap;
use crate::types::ManiaBeatmap;

fn decode_text(bytes: &[u8]) -> String {
    let (cow, _encoding, had_errors) = encoding_rs::UTF_8.decode(bytes);
    if !had_errors {
        cow.into_owned()
    } else {
        // fall back to shift-jis (common for old JP maps)
        let (cow2, _, _) = encoding_rs::SHIFT_JIS.decode(bytes);
        cow2.into_owned()
    }
}

fn md5_bytes(data: &[u8]) -> String {
    // minimal dependency-free md5 (we have no md5 crate). Use the tiny `md5` re-impl.
    // To keep deps small, we shell out to a pure-rust implementation inline.
    // This is only used as a hint; if the calculation is wrong we just fall back to heuristics.
    let digest = md5_simple(data);
    let mut s = String::with_capacity(32);
    for b in digest {
        s.push_str(&format!("{b:02x}"));
    }
    s
}

/// Tiny pure-rust md5. (Public-domain reference implementation style.)
fn md5_simple(input: &[u8]) -> [u8; 16] {
    const K: [u32; 64] = [
        0xd76aa478, 0xe8c7b756, 0x242070db, 0xc1bdceee, 0xf57c0faf, 0x4787c62a, 0xa8304613,
        0xfd469501, 0x698098d8, 0x8b44f7af, 0xffff5bb1, 0x895cd7be, 0x6b901122, 0xfd987193,
        0xa679438e, 0x49b40821, 0xf61e2562, 0xc040b340, 0x265e5a51, 0xe9b6c7aa, 0xd62f105d,
        0x02441453, 0xd8a1e681, 0xe7d3fbc8, 0x21e1cde6, 0xc33707d6, 0xf4d50d87, 0x455a14ed,
        0xa9e3e905, 0xfcefa3f8, 0x676f02d9, 0x8d2a4c8a, 0xfffa3942, 0x8771f681, 0x6d9d6122,
        0xfde5380c, 0xa4beea44, 0x4bdecfa9, 0xf6bb4b60, 0xbebfbc70, 0x289b7ec6, 0xeaa127fa,
        0xd4ef3085, 0x04881d05, 0xd9d4d039, 0xe6db99e5, 0x1fa27cf8, 0xc4ac5665, 0xf4292244,
        0x432aff97, 0xab9423a7, 0xfc93a039, 0x655b59c3, 0x8f0ccc92, 0xffeff47d, 0x85845dd1,
        0x6fa87e4f, 0xfe2ce6e0, 0xa3014314, 0x4e0811a1, 0xf7537e82, 0xbd3af235, 0x2ad7d2bb,
        0xeb86d391,
    ];
    const R: [u32; 64] = [
        7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 5, 9, 14, 20, 5, 9, 14, 20, 5,
        9, 14, 20, 5, 9, 14, 20, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 6, 10,
        15, 21, 6, 10, 15, 21, 6, 10, 15, 21, 6, 10, 15, 21,
    ];
    let mut a0: u32 = 0x67452301;
    let mut b0: u32 = 0xefcdab89;
    let mut c0: u32 = 0x98badcfe;
    let mut d0: u32 = 0x10325476;

    let orig_len = input.len() as u64;
    let bit_len = orig_len.wrapping_mul(8);

    let mut msg = Vec::with_capacity(input.len() + 72);
    msg.extend_from_slice(input);
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_le_bytes());

    for chunk in msg.chunks(64) {
        let mut m = [0u32; 16];
        for (i, slot) in m.iter_mut().enumerate() {
            *slot = u32::from_le_bytes(chunk[i * 4..i * 4 + 4].try_into().unwrap());
        }
        let (mut a, mut b, mut c, mut d) = (a0, b0, c0, d0);
        for i in 0..64 {
            let (f, g) = if i < 16 {
                ((b & c) | (!b & d), i)
            } else if i < 32 {
                ((d & b) | (!d & c), (5 * i + 1) % 16)
            } else if i < 48 {
                (b ^ c ^ d, (3 * i + 5) % 16)
            } else {
                (c ^ (b | !d), (7 * i) % 16)
            };
            let temp = d;
            d = c;
            c = b;
            b = b.wrapping_add(
                a.wrapping_add(f)
                    .wrapping_add(K[i])
                    .wrapping_add(m[g])
                    .rotate_left(R[i]),
            );
            a = temp;
        }
        a0 = a0.wrapping_add(a);
        b0 = b0.wrapping_add(b);
        c0 = c0.wrapping_add(c);
        d0 = d0.wrapping_add(d);
    }
    let mut out = [0u8; 16];
    out[0..4].copy_from_slice(&a0.to_le_bytes());
    out[4..8].copy_from_slice(&b0.to_le_bytes());
    out[8..12].copy_from_slice(&c0.to_le_bytes());
    out[12..16].copy_from_slice(&d0.to_le_bytes());
    out
}

/// One mania difficulty found in the archive.
pub struct Difficulty {
    pub filename: String,
    pub beatmap: ManiaBeatmap,
    pub md5_matches: bool,
}

pub struct OszContents {
    pub difficulties: Vec<Difficulty>,
    pub files: HashMap<String, Bytes>,
}

impl OszContents {
    /// Finds a file the way Windows would: case-insensitively, either slash.
    fn find(&self, name: &str) -> Option<&Bytes> {
        let wanted = name.replace('\\', "/").to_lowercase();
        self.files
            .iter()
            .find(|(path, _)| path.replace('\\', "/").to_lowercase() == wanted)
            .map(|(_, data)| data)
    }

    pub fn audio(&self, beatmap: &ManiaBeatmap) -> Option<(String, Bytes)> {
        let name = beatmap.audio_filename.as_ref()?;
        self.find(name).map(|data| (name.clone(), data.clone()))
    }

    pub fn background(&self, beatmap: &ManiaBeatmap) -> Option<Bytes> {
        self.find(beatmap.background_filename.as_ref()?).cloned()
    }
}

pub fn parse_osz(input: &[u8], beatmap_md5: &str) -> Result<OszContents> {
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(input))?;
    let mut files = HashMap::new();

    for i in 0..archive.len() {
        let mut f = archive.by_index(i)?;
        if !f.is_file() {
            continue;
        }
        let name = entry_name(&f);
        let mut buf = Vec::with_capacity(f.size() as usize);
        f.read_to_end(&mut buf)?;
        files.insert(name, Bytes::from(buf));
    }
    from_files(files, beatmap_md5)
}

/// A map's folder inside osu!'s Songs directory.
pub fn read_beatmap_folder(folder: &Path, beatmap_md5: &str) -> Result<OszContents> {
    const NEEDED: [&str; 9] = [
        "osu", "mp3", "ogg", "wav", "m4a", "flac", "png", "jpg", "jpeg",
    ];
    from_files(read_folder(folder, &NEEDED)?, beatmap_md5)
}

/// Files with these extensions, keyed by their path relative to `folder`.
pub fn read_folder(folder: &Path, extensions: &[&str]) -> Result<HashMap<String, Bytes>> {
    let mut files = HashMap::new();
    let mut pending = vec![folder.to_path_buf()];
    while let Some(current) = pending.pop() {
        for entry in std::fs::read_dir(current)? {
            let entry = entry?;
            let path = entry.path();
            let kind = entry.file_type()?;
            if kind.is_dir() {
                pending.push(path);
                continue;
            }
            let wanted = path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| extensions.iter().any(|x| e.eq_ignore_ascii_case(x)));
            if kind.is_file() && wanted {
                if let Ok(relative) = path.strip_prefix(folder) {
                    let name = relative.to_string_lossy().replace('\\', "/");
                    files.insert(name, Bytes::from(std::fs::read(&path)?));
                }
            }
        }
    }
    Ok(files)
}

fn from_files(files: HashMap<String, Bytes>, beatmap_md5: &str) -> Result<OszContents> {
    let mut difficulties = Vec::new();
    let mut other_modes = 0;
    for (name, buf) in &files {
        if name.to_lowercase().ends_with(".osu") {
            let text = decode_text(buf);
            let beatmap = parse_osu_beatmap(&text);
            if beatmap.mode == 3 {
                let matches = |data: &[u8]| md5_bytes(data).eq_ignore_ascii_case(beatmap_md5);
                difficulties.push(Difficulty {
                    filename: name.clone(),
                    beatmap,
                    md5_matches: matches(buf) || matches(text.replace("\r\n", "\n").as_bytes()),
                });
            } else {
                other_modes += 1;
            }
        }
    }
    difficulties.sort_by(|a: &Difficulty, b| a.filename.cmp(&b.filename));

    if difficulties.is_empty() {
        return Err(AppError::Parse(if other_modes > 0 {
            "this beatmap has no osu!mania difficulty (converted osu!standard maps are not supported)"
                .into()
        } else {
            "no .osu difficulty in this .osz".into()
        }));
    }
    Ok(OszContents {
        difficulties,
        files,
    })
}

/// Many archives store UTF-8 names without setting the zip flag for it.
pub fn entry_name(f: &zip::read::ZipFile<'_>) -> String {
    match std::str::from_utf8(f.name_raw()) {
        Ok(name) => name.to_string(),
        Err(_) => f.name().to_string(),
    }
}
