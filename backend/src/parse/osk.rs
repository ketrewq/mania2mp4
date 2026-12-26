use std::collections::HashMap;
use std::io::Read;
use std::path::Path;

use bytes::Bytes;

use crate::error::Result;
use crate::parse::osz::{entry_name, read_folder};
use crate::types::{SkinBundle, SkinManiaSection};

fn normalize_key(name: &str) -> String {
    // store lower-case, forward-slash-only file names so lookups are consistent.
    name.trim().replace('\\', "/").to_ascii_lowercase()
}

pub fn parse_osk(input: &[u8]) -> Result<SkinBundle> {
    let reader = std::io::Cursor::new(input);
    let mut archive = zip::ZipArchive::new(reader)?;
    let mut files: HashMap<String, Bytes> = HashMap::new();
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
    from_files(files)
}

/// A skin folder inside osu!'s Skins directory.
pub fn read_skin_folder(folder: &Path) -> Result<SkinBundle> {
    from_files(read_folder(folder, &["ini", "png", "jpg", "jpeg"])?)
}

fn from_files(files: HashMap<String, Bytes>) -> Result<SkinBundle> {
    let mut file_map: HashMap<String, Bytes> = HashMap::new();
    // (path, content); the shallowest skin.ini wins and its folder is the skin root.
    let mut ini: Option<(String, Bytes)> = None;

    for (name, buf) in files {
        let key = normalize_key(&name);
        if key.rsplit('/').next() == Some("skin.ini") {
            let depth = |path: &str| path.matches('/').count();
            if ini.as_ref().is_none_or(|(old, _)| depth(&key) < depth(old)) {
                ini = Some((key.clone(), buf.clone()));
            }
        }
        file_map.insert(key, buf);
    }

    // Skins zipped together with their folder: look files up relative to skin.ini.
    if let Some(root) = ini
        .as_ref()
        .and_then(|(path, _)| path.strip_suffix("skin.ini"))
    {
        if !root.is_empty() {
            file_map = file_map
                .into_iter()
                .map(|(key, data)| match key.strip_prefix(root) {
                    Some(relative) => (relative.to_string(), data),
                    None => (key, data),
                })
                .collect();
        }
    }
    let ini_bytes = ini.map(|(_, bytes)| bytes);

    let mut skin_name: Option<String> = None;
    let mut mania_sections: Vec<SkinManiaSection> = Vec::new();
    let mut general: HashMap<String, String> = HashMap::new();
    let mut fonts: HashMap<String, String> = HashMap::new();

    let has_skin_ini = ini_bytes.is_some();
    if let Some(bytes) = ini_bytes {
        let (cow, _, _) = encoding_rs::UTF_8.decode(&bytes);
        let text = cow.into_owned();
        let mut current_section = String::new();
        let mut current_mania: Option<SkinManiaSection> = None;

        for raw_line in text.lines() {
            let line = raw_line.split("//").next().unwrap_or("").trim();
            if line.is_empty() {
                continue;
            }
            if let Some(rest) = line.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
                if let Some(section) = current_mania.take() {
                    mania_sections.push(section);
                }
                current_section = rest.to_string();
                if current_section == "Mania" {
                    current_mania = Some(SkinManiaSection {
                        key_count: 0,
                        raw: HashMap::new(),
                    });
                }
                continue;
            }

            let (key, value) = match line.split_once(':') {
                Some((k, v)) => (k.trim().to_string(), v.trim().to_string()),
                None => continue,
            };
            match current_section.as_str() {
                "General" => {
                    if key == "Name" {
                        skin_name = Some(value.clone());
                    }
                    general.insert(key, value);
                }
                "Fonts" => {
                    fonts.insert(key, value);
                }
                "Mania" => {
                    if let Some(section) = current_mania.as_mut() {
                        if key.eq_ignore_ascii_case("Keys") {
                            section.key_count = value.parse::<f64>().unwrap_or(0.0) as i32;
                        }
                        section.raw.insert(key, value);
                    }
                }
                _ => {}
            }
        }
        if let Some(section) = current_mania.take() {
            mania_sections.push(section);
        }
    }

    Ok(SkinBundle {
        skin_name,
        has_skin_ini,
        file_map,
        mania_sections,
        general,
        fonts,
    })
}
