//! Writes a synthetic map and a matching replay, for trying key modes and mods
//! without a real play: `cargo run --example make_sample -- <keys> <mods> <folder>`
//! (mods is the legacy bit field: 0 none, 64 DT, 8 HD, 1073741824 MR).
//! Every note has a click in the audio, so sync can be checked by ear.

use std::io::Write;

fn osu_string(out: &mut Vec<u8>, text: &str) {
    out.push(0x0b);
    out.push(text.len() as u8);
    out.extend(text.as_bytes());
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let keys: usize = args[0].parse().expect("keys");
    let mods: u32 = args[1].parse().expect("mods");
    let folder = std::path::Path::new(&args[2]);

    // A staircase with a hold on every 5th note; double BPM from 6 s on.
    let notes: Vec<(usize, i32, i32)> = (0..56)
        .map(|i| {
            let start = 1000 + i * 200;
            (
                i as usize % keys,
                start,
                if i % 5 == 4 { start + 600 } else { start },
            )
        })
        .collect();

    let mut osu = format!(
        "osu file format v14\n\n[General]\nAudioFilename: click.wav\nMode: 3\n\n[Metadata]\nTitle:Sample\nArtist:Test\nVersion:{keys}K\n\n[Difficulty]\nCircleSize:{keys}\nOverallDifficulty:5\nSliderMultiplier:1.4\n\n[TimingPoints]\n0,400,4,1,0,100,1,0\n6000,200,4,1,0,100,1,0\n9000,400,4,1,0,100,1,0\n\n[HitObjects]\n"
    );
    for &(column, start, end) in &notes {
        let x = (column * 512 + 256) / keys;
        osu += &if end > start {
            format!("{x},192,{start},128,0,{end}:0:0:0:0:\n")
        } else {
            format!("{x},192,{start},1,0,0:0:0:0:\n")
        };
    }

    let rate = 22050;
    let mut samples = vec![0i16; rate * 13];
    for &(_, start, _) in &notes {
        let at = start as usize * rate / 1000;
        for i in 0..rate / 50 {
            samples[at + i] = if (i / 11) % 2 == 0 { 12000 } else { -12000 };
        }
    }
    let data: Vec<u8> = samples.iter().flat_map(|s| s.to_le_bytes()).collect();
    let mut wav = b"RIFF".to_vec();
    wav.extend((36 + data.len() as u32).to_le_bytes());
    wav.extend(b"WAVEfmt \x10\0\0\0\x01\0\x01\0");
    wav.extend((rate as u32).to_le_bytes());
    wav.extend((rate as u32 * 2).to_le_bytes());
    wav.extend(b"\x02\0\x10\0data");
    wav.extend((data.len() as u32).to_le_bytes());
    wav.extend(data);

    let file = std::fs::File::create(folder.join(format!("{keys}k.osz"))).expect("osz");
    let mut zip = zip::ZipWriter::new(file);
    let options = zip::write::SimpleFileOptions::default();
    for (name, content) in [("map.osu", osu.as_bytes()), ("click.wav", &wav)] {
        zip.start_file(name, options).expect("zip entry");
        zip.write_all(content).expect("zip data");
    }
    zip.finish().expect("zip");

    // Perfect presses, except that every 11th note is skipped.
    let mirror = mods & (1 << 30) != 0;
    let mut edges: Vec<(i32, usize, bool)> = Vec::new();
    for (i, &(column, start, end)) in notes.iter().enumerate() {
        if i % 11 != 10 {
            let key = if mirror { keys - 1 - column } else { column };
            edges.push((start, key, true));
            edges.push((end.max(start + 70), key, false));
        }
    }
    edges.sort();
    let (mut mask, mut last, mut frames) = (0u32, 0, String::new());
    for (time, key, down) in edges {
        mask = if down {
            mask | 1 << key
        } else {
            mask & !(1 << key)
        };
        frames += &format!("{}|{mask}|0|0,", time - last);
        last = time;
    }
    let mut packed = Vec::new();
    lzma_rs::lzma_compress_with_options(
        &mut frames.as_bytes(),
        &mut packed,
        &lzma_rs::compress::Options {
            unpacked_size: lzma_rs::compress::UnpackedSize::WriteToHeader(
                Some(frames.len() as u64),
            ),
        },
    )
    .expect("lzma");

    let missed = notes
        .iter()
        .enumerate()
        .filter(|(i, _)| i % 11 == 10)
        .count() as u16;
    let hit = notes.len() as u16 - missed;
    let mut osr = vec![3u8];
    osr.extend(20_250_101u32.to_le_bytes());
    osu_string(&mut osr, "00000000000000000000000000000000");
    osu_string(&mut osr, "sample");
    osu_string(&mut osr, "00000000000000000000000000000000");
    for count in [0, 0, 0, hit, 0, missed] {
        osr.extend(count.to_le_bytes());
    }
    osr.extend(900_000u32.to_le_bytes());
    osr.extend(10u16.to_le_bytes());
    osr.push(0);
    osr.extend(mods.to_le_bytes());
    osu_string(&mut osr, "");
    osr.extend(0u64.to_le_bytes());
    osr.extend((packed.len() as u32).to_le_bytes());
    osr.extend(packed);
    osr.extend(0u64.to_le_bytes());
    std::fs::write(folder.join(format!("{keys}k-{mods}.osr")), osr).expect("osr");
}
