//! Reading chapter markers from wherever they were made.
//!
//! * WAV (`cue ` + `LIST/adtl/labl`) and AIFF (`MARK`) files with embedded markers,
//!   as bounced by Logic Pro, Reaper, Adobe Audition and others
//! * Audacity label exports (`start<TAB>end<TAB>label`)
//! * Reaper/DAW marker CSVs with `Name` and `Start` columns
//! * Plain lists, one per line: `00:12:30 Title`, `12:30 - Title`, YouTube-style
//! * MP3s that already have chapters (to re-edit an earlier export)
//! * SoundCraft (ArtCraft) sessions, `.scraft` and `.scraftz` bundles: their point markers
//!
//! A title may carry a link: `Title | https://…` or `Title https://…`.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};

use crate::model::{Chapter, parse_time};

const IMAGE_EXTS: &[&str] = &["jpg", "jpeg", "png"];

pub fn import(path: &Path) -> Result<Vec<Chapter>> {
    let ext = ext_of(path);
    let mut chapters = match ext.as_str() {
        "wav" | "wave" | "bwf" => {
            from_wav(&std::fs::read(path).with_context(|| format!("reading {}", path.display()))?)?
        }
        "aif" | "aiff" | "aifc" => {
            from_aiff(&std::fs::read(path).with_context(|| format!("reading {}", path.display()))?)?
        }
        "mp3" => from_mp3(path)?,
        "scraft" => from_soundcraft(
            &std::fs::read_to_string(path)
                .with_context(|| format!("reading {}", path.display()))?,
        )?,
        "scraftz" => from_soundcraft(&soundcraft_bundle_session(path)?)?,
        _ => {
            let bytes =
                std::fs::read(path).with_context(|| format!("reading {}", path.display()))?;
            from_text(&decode_text(&bytes))?
        }
    };
    chapters.sort_by_key(|c| c.start_ms);
    if chapters.is_empty() {
        bail!("No chapter markers found in {}", path.display());
    }
    Ok(chapters)
}

/// True when the file is audio we could also take markers from.
pub fn audio_may_hold_markers(path: &Path) -> bool {
    matches!(
        ext_of(path).as_str(),
        "wav" | "wave" | "bwf" | "aif" | "aiff" | "aifc" | "mp3"
    )
}

pub fn is_image(path: &Path) -> bool {
    IMAGE_EXTS.contains(&ext_of(path).as_str())
}

pub fn ext_of(path: &Path) -> String {
    path.extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase()
}

fn decode_text(bytes: &[u8]) -> String {
    // UTF-16 with BOM (some Windows tools), else UTF-8, else Latin-1.
    if bytes.starts_with(&[0xFF, 0xFE]) || bytes.starts_with(&[0xFE, 0xFF]) {
        let le = bytes[0] == 0xFF;
        let units: Vec<u16> = bytes[2..]
            .chunks_exact(2)
            .map(|c| {
                if le {
                    u16::from_le_bytes([c[0], c[1]])
                } else {
                    u16::from_be_bytes([c[0], c[1]])
                }
            })
            .collect();
        return String::from_utf16_lossy(&units);
    }
    let bytes = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
    match std::str::from_utf8(bytes) {
        Ok(s) => s.to_string(),
        Err(_) => bytes.iter().map(|&b| b as char).collect(),
    }
}

fn clean_label(raw: &[u8]) -> String {
    let end = raw.iter().position(|&b| b == 0).unwrap_or(raw.len());
    decode_text(&raw[..end]).trim().to_string()
}

/// Split "Title | https://…" or "Title https://…" into (title, url).
pub fn split_title_url(s: &str) -> (String, String) {
    let s = s.trim();
    if let Some(pos) = s.rfind("http://").or_else(|| s.rfind("https://")) {
        let url = &s[pos..];
        let before = s[..pos].trim_end();
        if !url.contains(char::is_whitespace)
            && (before.is_empty()
                || s[..pos].ends_with(char::is_whitespace)
                || before.ends_with('|'))
        {
            let title = before.trim_end_matches(['|', '-', '–', '—']).trim();
            return (title.to_string(), url.to_string());
        }
    }
    (s.to_string(), String::new())
}

fn chapter(start_ms: u64, label: &str) -> Chapter {
    let (title, url) = split_title_url(label);
    Chapter {
        start_ms,
        title,
        url,
        image: None,
    }
}

// ---------------------------------------------------------------- WAV

fn le_u32(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?))
}

fn riff_chunks(data: &[u8]) -> Vec<(&[u8], &[u8])> {
    let mut out = Vec::new();
    let mut at = 0;
    while at + 8 <= data.len() {
        let id = &data[at..at + 4];
        let size = le_u32(data, at + 4).unwrap() as usize;
        let start = at + 8;
        let end = start.saturating_add(size).min(data.len());
        out.push((id, &data[start..end]));
        at = start.saturating_add(size).saturating_add(size & 1);
    }
    out
}

pub fn from_wav(data: &[u8]) -> Result<Vec<Chapter>> {
    if data.len() < 12
        || !(&data[0..4] == b"RIFF" || &data[0..4] == b"RF64")
        || &data[8..12] != b"WAVE"
    {
        bail!("Not a WAV file");
    }
    let mut sample_rate = 0u32;
    let mut cues: Vec<(u32, u32)> = Vec::new(); // (id, sample offset)
    let mut labels: HashMap<u32, String> = HashMap::new();
    let mut notes: HashMap<u32, String> = HashMap::new();
    for (id, body) in riff_chunks(&data[12..]) {
        match id {
            b"fmt " => sample_rate = le_u32(body, 4).unwrap_or(0),
            b"cue " => {
                let n = le_u32(body, 0).unwrap_or(0) as usize;
                for i in 0..n {
                    let at = 4 + i * 24;
                    let (Some(cid), Some(pos), Some(off)) = (
                        le_u32(body, at),
                        le_u32(body, at + 4),
                        le_u32(body, at + 20),
                    ) else {
                        break;
                    };
                    // dwSampleOffset is the standard field; some writers only fill dwPosition.
                    cues.push((cid, if off == 0 { pos } else { off }));
                }
            }
            b"LIST" if body.len() >= 4 && &body[0..4] == b"adtl" => {
                for (sid, sbody) in riff_chunks(&body[4..]) {
                    if let Some(cid) = le_u32(sbody, 0) {
                        match sid {
                            b"labl" => {
                                labels.insert(cid, clean_label(&sbody[4..]));
                            }
                            b"note" => {
                                notes.insert(cid, clean_label(&sbody[4..]));
                            }
                            _ => {}
                        }
                    }
                }
            }
            _ => {}
        }
    }
    if cues.is_empty() {
        return Ok(Vec::new());
    }
    if sample_rate == 0 {
        bail!("WAV has markers but no readable sample rate");
    }
    cues.sort_by_key(|&(_, off)| off);
    Ok(cues
        .iter()
        .enumerate()
        .map(|(i, (cid, off))| {
            let label = labels
                .get(cid)
                .or_else(|| notes.get(cid))
                .filter(|s| !s.is_empty())
                .cloned()
                .unwrap_or_else(|| format!("Chapter {}", i + 1));
            chapter(
                (*off as u64 * 1000 + sample_rate as u64 / 2) / sample_rate as u64,
                &label,
            )
        })
        .collect())
}

// ---------------------------------------------------------------- AIFF

fn be_u16(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_be_bytes(b.get(at..at + 2)?.try_into().ok()?))
}
fn be_u32(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(b.get(at..at + 4)?.try_into().ok()?))
}

/// IEEE 754 80-bit extended, as used for the AIFF sample rate.
fn f80_to_f64(b: &[u8]) -> f64 {
    let exp = (u16::from_be_bytes([b[0], b[1]]) & 0x7FFF) as i32;
    let mant = u64::from_be_bytes(b[2..10].try_into().unwrap());
    if exp == 0 && mant == 0 {
        return 0.0;
    }
    let sign = if b[0] & 0x80 != 0 { -1.0 } else { 1.0 };
    sign * (mant as f64) * 2f64.powi(exp - 16383 - 63)
}

pub fn from_aiff(data: &[u8]) -> Result<Vec<Chapter>> {
    if data.len() < 12
        || &data[0..4] != b"FORM"
        || !(&data[8..12] == b"AIFF" || &data[8..12] == b"AIFC")
    {
        bail!("Not an AIFF file");
    }
    let mut sample_rate = 0.0f64;
    let mut marks: Vec<(u32, String)> = Vec::new();
    let mut at = 12;
    while at + 8 <= data.len() {
        let id = &data[at..at + 4];
        let size = be_u32(data, at + 4).unwrap() as usize;
        let body = &data[at + 8..(at + 8).saturating_add(size).min(data.len())];
        match id {
            b"COMM" if body.len() >= 18 => sample_rate = f80_to_f64(&body[8..18]),
            b"MARK" => {
                let n = be_u16(body, 0).unwrap_or(0);
                let mut p = 2;
                for _ in 0..n {
                    let (Some(pos), Some(&len)) = (be_u32(body, p + 2), body.get(p + 6)) else {
                        break;
                    };
                    let name = body
                        .get(p + 7..p + 7 + len as usize)
                        .map(clean_label)
                        .unwrap_or_default();
                    marks.push((pos, name));
                    // pstring: count byte + chars, padded to an even length
                    let pstr = 1 + len as usize;
                    p += 6 + pstr + (pstr & 1);
                }
            }
            _ => {}
        }
        at += 8 + size + (size & 1);
    }
    if marks.is_empty() {
        return Ok(Vec::new());
    }
    if sample_rate <= 0.0 {
        bail!("AIFF has markers but no readable sample rate");
    }
    marks.sort_by_key(|m| m.0);
    Ok(marks
        .iter()
        .enumerate()
        .map(|(i, (pos, name))| {
            let label = if name.is_empty() {
                format!("Chapter {}", i + 1)
            } else {
                name.clone()
            };
            chapter((*pos as f64 * 1000.0 / sample_rate).round() as u64, &label)
        })
        .collect())
}

// ---------------------------------------------------------------- MP3

pub fn from_mp3(path: &Path) -> Result<Vec<Chapter>> {
    let tag = match id3::Tag::read_from_path(path) {
        Ok(t) => t,
        Err(e) if matches!(e.kind, id3::ErrorKind::NoTag) => return Ok(Vec::new()),
        Err(e) => return Err(e).with_context(|| format!("reading tags from {}", path.display())),
    };
    let mut out = Vec::new();
    for (i, ch) in tag.chapters().enumerate() {
        let mut c = Chapter {
            start_ms: ch.start_time as u64,
            ..Default::default()
        };
        for f in &ch.frames {
            match f.content() {
                id3::Content::Text(t) if f.id() == "TIT2" => c.title = t.clone(),
                id3::Content::ExtendedLink(l) => c.url = l.link.clone(),
                id3::Content::Link(l) => c.url = l.clone(),
                _ => {}
            }
        }
        if c.title.is_empty() {
            c.title = format!("Chapter {}", i + 1);
        }
        out.push(c);
    }
    Ok(out)
}

/// Pull embedded chapter images out of an MP3 into `dir`, returning the path for each chapter
/// in the same order as [`from_mp3`]. Used when re-editing an earlier export.
pub fn extract_mp3_chapter_art(path: &Path, dir: &Path) -> Result<Vec<Option<PathBuf>>> {
    let tag = id3::Tag::read_from_path(path)?;
    std::fs::create_dir_all(dir)?;
    let mut out = Vec::new();
    for (i, ch) in tag.chapters().enumerate() {
        let mut found = None;
        for f in &ch.frames {
            if let id3::Content::Picture(p) = f.content() {
                let ext = if p.mime_type.contains("png") {
                    "png"
                } else {
                    "jpg"
                };
                let file = dir.join(format!("{:02}.{ext}", i + 1));
                std::fs::write(&file, &p.data)?;
                found = Some(file);
                break;
            }
        }
        out.push(found);
    }
    Ok(out)
}

// ---------------------------------------------------------------- SoundCraft

/// SoundCraft sessions are JSON. Point markers (Memory Locations of kind `Marker`) become
/// chapters; selection and view-only locations are skipped. A link in a marker's comments
/// becomes the chapter link. Times are from the session start (sample 0).
pub fn from_soundcraft(json: &str) -> Result<Vec<Chapter>> {
    let v: serde_json::Value = serde_json::from_str(json).context("not a SoundCraft session")?;
    let rate = v["sample_rate"]
        .as_u64()
        .filter(|&r| r > 0)
        .context("SoundCraft session has no sample rate")?;
    let Some(list) = v["markers"].as_array() else {
        bail!("SoundCraft session has no markers list")
    };
    let mut out = Vec::new();
    for m in list {
        let kind = m["kind"].as_str().unwrap_or("Marker");
        if !kind.eq_ignore_ascii_case("marker") {
            continue;
        }
        let Some(start) = m["start"].as_i64() else {
            continue;
        };
        let name = m["name"].as_str().unwrap_or("").trim();
        let label = if name.is_empty() {
            format!("Marker {}", m["number"].as_u64().unwrap_or(0))
        } else {
            name.to_string()
        };
        let mut c = chapter((start.max(0) as u64 * 1000 + rate / 2) / rate, &label);
        if c.url.is_empty() {
            let comments = m["comments"].as_str().unwrap_or("");
            if let Some(url) = comments
                .split_whitespace()
                .find(|w| w.starts_with("http://") || w.starts_with("https://"))
            {
                c.url = url.to_string();
            }
        }
        out.push(c);
    }
    out.sort_by_key(|c| c.start_ms);
    Ok(out)
}

/// The `.scraft` session inside a `.scraftz` bundle (a zip).
fn soundcraft_bundle_session(path: &Path) -> Result<String> {
    let file = std::fs::File::open(path).with_context(|| format!("reading {}", path.display()))?;
    let mut zip = zip::ZipArchive::new(file).context("not a SoundCraft bundle")?;
    for i in 0..zip.len() {
        let mut f = zip.by_index(i)?;
        let name = f.name()?.to_string();
        if !name.contains('/') && name.to_ascii_lowercase().ends_with(".scraft") {
            let mut s = String::new();
            std::io::Read::read_to_string(&mut f, &mut s)?;
            return Ok(s);
        }
    }
    bail!("No .scraft session inside {}", path.display())
}

// ---------------------------------------------------------------- text

pub fn from_text(text: &str) -> Result<Vec<Chapter>> {
    let lines: Vec<&str> = text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();

    // A CSV with a header naming the columns (Reaper's marker export, spreadsheets).
    if let Some(header) = lines.first() {
        let delim = if header.contains('\t') { '\t' } else { ',' };
        let cols: Vec<String> = split_csv(header, delim)
            .iter()
            .map(|c| c.trim().to_ascii_lowercase())
            .collect();
        let find = |names: &[&str]| cols.iter().position(|c| names.contains(&c.as_str()));
        if let (Some(ti), Some(si)) = (
            find(&["name", "title", "label", "chapter"]),
            find(&["start", "time", "timestamp", "position", "start time"]),
        ) {
            let ui = find(&["url", "link"]);
            let ii = find(&["image", "art", "artwork"]);
            let mut out = Vec::new();
            for line in &lines[1..] {
                let f = split_csv(line, delim);
                let Some(ms) = f.get(si).and_then(|s| parse_time(s)) else {
                    continue;
                };
                let mut c = chapter(ms, f.get(ti).map(String::as_str).unwrap_or(""));
                if let Some(u) = ui.and_then(|i| f.get(i)).filter(|u| !u.trim().is_empty()) {
                    c.url = u.trim().to_string();
                }
                if let Some(img) = ii.and_then(|i| f.get(i)).filter(|s| !s.trim().is_empty()) {
                    c.image = Some(PathBuf::from(img.trim()));
                }
                out.push(c);
            }
            return Ok(out);
        }
    }

    let mut out = Vec::new();
    for line in lines {
        if line.starts_with('#') || line.starts_with("//") {
            continue;
        }
        // Audacity: start \t end \t label   (also start \t label)
        let tabs: Vec<&str> = line.split('\t').collect();
        if tabs.len() >= 2
            && let Some(ms) = parse_time(tabs[0])
        {
            let label = if tabs.len() >= 3 && parse_time(tabs[1]).is_some() {
                tabs[2..].join(" ")
            } else {
                tabs[1..].join(" ")
            };
            out.push(chapter(ms, &label));
            continue;
        }
        // "00:12:30 Title", "12:30 - Title", "[12:30] Title", "750.5,Title"
        let stripped = line.trim_start_matches(['[', '(']);
        let end = stripped
            .find(|c: char| !(c.is_ascii_digit() || c == ':' || c == '.'))
            .unwrap_or(stripped.len());
        let (time, rest) = stripped.split_at(end);
        if let Some(ms) = parse_time(time) {
            let label =
                rest.trim_start_matches([']', ')', ',', ';', '-', '–', '—', '|', ' ', '\t']);
            out.push(chapter(ms, label));
        }
    }
    Ok(out)
}

fn split_csv(line: &str, delim: char) -> Vec<String> {
    let mut out = vec![String::new()];
    let mut quoted = false;
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' if quoted && chars.peek() == Some(&'"') => {
                chars.next();
                out.last_mut().unwrap().push('"');
            }
            '"' => quoted = !quoted,
            c if c == delim && !quoted => out.push(String::new()),
            c => out.last_mut().unwrap().push(c),
        }
    }
    out
}

// ---------------------------------------------------------------- artwork

fn slug(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

/// Match images in `dir` to chapters by number (`1.png`, `01 Intro.jpg`, `chapter-03.png`)
/// or by title (`Listener Questions.png`). Returns how many chapters were given art.
pub fn assign_art_from_dir(chapters: &mut [Chapter], dir: &Path) -> Result<usize> {
    let mut images: Vec<PathBuf> = std::fs::read_dir(dir)
        .with_context(|| format!("reading {}", dir.display()))?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.is_file() && is_image(p))
        .collect();
    images.sort();
    let mut n = 0;
    for (i, ch) in chapters.iter_mut().enumerate() {
        let want_num = i + 1;
        let want_slug = slug(&ch.title);
        let hit = images
            .iter()
            .find(|p| {
                let stem = p.file_stem().and_then(|s| s.to_str()).unwrap_or("");
                !want_slug.is_empty() && slug(stem) == want_slug
            })
            .or_else(|| {
                images.iter().find(|p| {
                    let stem = p
                        .file_stem()
                        .and_then(|s| s.to_str())
                        .unwrap_or("")
                        .to_ascii_lowercase();
                    let stem = stem.trim_start_matches(|c: char| {
                        c.is_alphabetic() || c == '-' || c == '_' || c == ' '
                    });
                    let digits: String = stem.chars().take_while(char::is_ascii_digit).collect();
                    digits.parse::<usize>().ok() == Some(want_num)
                })
            });
        if let Some(p) = hit {
            ch.image = Some(p.clone());
            n += 1;
        }
    }
    Ok(n)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn audacity_labels() {
        let c =
            from_text("0.000000\t0.000000\tIntro\n125.5\t125.5\tNews | https://example.com/news\n")
                .unwrap();
        assert_eq!(c.len(), 2);
        assert_eq!(c[1].start_ms, 125_500);
        assert_eq!(c[1].title, "News");
        assert_eq!(c[1].url, "https://example.com/news");
    }

    #[test]
    fn plain_lists() {
        let c = from_text(
            "# my show\n00:00 Intro\n12:30 - Main topic\n[1:02:03] Outro https://x.org\n",
        )
        .unwrap();
        assert_eq!(
            c.iter().map(|c| c.start_ms).collect::<Vec<_>>(),
            [0, 750_000, 3_723_000]
        );
        assert_eq!(c[1].title, "Main topic");
        assert_eq!(
            (c[2].title.as_str(), c[2].url.as_str()),
            ("Outro", "https://x.org")
        );
    }

    #[test]
    fn reaper_csv() {
        let c = from_text(
            "#,Name,Start,End,Length\nM1,Intro,0:00.000,,\nM2,\"Q&A, part 2\",1:30.250,,\n",
        )
        .unwrap();
        assert_eq!(c.len(), 2);
        assert_eq!(c[1].title, "Q&A, part 2");
        assert_eq!(c[1].start_ms, 90_250);
    }

    #[test]
    fn soundcraft_session() {
        let json = r#"{"format_version": 3, "sample_rate": 48000, "markers": [
            {"id": 9, "number": 2, "name": "Interview", "kind": "Marker", "start": 1440000, "end": 1440000, "comments": "see https://example.com/guest"},
            {"id": 7, "number": 1, "name": "Intro", "kind": "Marker", "start": 0, "end": 0},
            {"id": 8, "number": 3, "name": "Chorus loop", "kind": "Selection", "start": 96000, "end": 192000}
        ]}"#;
        let c = from_soundcraft(json).unwrap();
        assert_eq!(c.len(), 2);
        assert_eq!(
            (c[1].title.as_str(), c[1].start_ms, c[1].url.as_str()),
            ("Interview", 30_000, "https://example.com/guest")
        );
    }

    #[test]
    fn url_only_at_end() {
        assert_eq!(split_title_url("Read https://a.b then more").1, "");
        assert_eq!(
            split_title_url("https://a.b"),
            (String::new(), "https://a.b".into())
        );
    }
}
