//! Encoding (via ffmpeg) and writing the ID3 chapter tags.

use anyhow::{Context, Result, anyhow, bail};
use id3::frame::{Chapter as Chap, Comment, ExtendedLink, Picture, PictureType, TableOfContents};
use id3::{Frame, Tag, TagLike, Version};
use std::io::{BufRead, BufReader, Cursor, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::model::{Channels, ExportSettings, Project};

/// Progress and cancellation shared with whoever runs the export.
pub trait Progress: Send {
    fn stage(&self, label: &str);
    fn fraction(&self, f: f32);
    fn cancelled(&self) -> bool {
        false
    }
}

pub struct NoProgress;
impl Progress for NoProgress {
    fn stage(&self, _: &str) {}
    fn fraction(&self, _: f32) {}
}

pub fn ffmpeg_status() -> Result<()> {
    let out = Command::new("ffmpeg")
        .args(["-hide_banner", "-encoders"])
        .output()
        .map_err(|_| anyhow!("ffmpeg isn't installed (or isn't on PATH). Install it with your package manager, e.g. `sudo pacman -S ffmpeg`, `sudo dnf install ffmpeg` or `sudo apt install ffmpeg`."))?;
    if !String::from_utf8_lossy(&out.stdout).contains("libmp3lame") {
        bail!("Your ffmpeg was built without the LAME MP3 encoder (libmp3lame).");
    }
    Command::new("ffprobe")
        .arg("-version")
        .output()
        .map_err(|_| anyhow!("ffprobe (part of ffmpeg) isn't on PATH."))?;
    Ok(())
}

/// Audio duration in milliseconds.
pub fn probe_duration(path: &Path) -> Result<u64> {
    let out = Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-show_entries",
            "format=duration",
            "-of",
            "default=nw=1:nk=1",
        ])
        .arg(path)
        .output()
        .context("running ffprobe")?;
    let s = String::from_utf8_lossy(&out.stdout);
    let secs: f64 = s.trim().parse().map_err(|_| {
        anyhow!(
            "Couldn't read the length of {}: {}",
            path.display(),
            String::from_utf8_lossy(&out.stderr).trim()
        )
    })?;
    Ok((secs * 1000.0).round() as u64)
}

pub fn encode(
    input: &Path,
    output: &Path,
    s: &ExportSettings,
    duration_ms: u64,
    progress: &dyn Progress,
) -> Result<()> {
    let mut cmd = Command::new("ffmpeg");
    cmd.args([
        "-hide_banner",
        "-nostdin",
        "-y",
        "-nostats",
        "-progress",
        "pipe:1",
        "-i",
    ])
    .arg(input)
    .args([
        "-map",
        "0:a:0",
        "-map_metadata",
        "-1",
        "-map_chapters",
        "-1",
    ]);
    if s.normalise {
        cmd.args(["-af", "loudnorm=I=-16:TP=-1.5:LRA=11"]);
    }
    cmd.args([
        "-c:a",
        "libmp3lame",
        "-b:a",
        &format!("{}k", s.bitrate_kbps),
    ])
    .args(["-ar", &s.sample_rate.to_string()])
    .args([
        "-ac",
        if s.channels == Channels::Mono {
            "1"
        } else {
            "2"
        },
    ])
    // We write our own tag afterwards; keep ffmpeg's out of the way.
    .args([
        "-id3v2_version",
        "0",
        "-write_id3v1",
        "0",
        "-write_xing",
        "1",
        "-f",
        "mp3",
    ])
    .arg(output)
    .stdout(Stdio::piped())
    .stderr(Stdio::piped());

    let mut child = cmd.spawn().context("starting ffmpeg")?;
    let stderr = child.stderr.take().unwrap();
    let err_thread = std::thread::spawn(move || {
        let mut buf = String::new();
        let _ = BufReader::new(stderr).read_to_string(&mut buf);
        buf
    });
    for line in BufReader::new(child.stdout.take().unwrap()).lines() {
        let line = line.unwrap_or_default();
        if progress.cancelled() {
            let _ = child.kill();
            let _ = child.wait();
            let _ = std::fs::remove_file(output);
            bail!("Export cancelled");
        }
        if let Some(us) = line
            .strip_prefix("out_time_us=")
            .and_then(|v| v.parse::<u64>().ok())
            && duration_ms > 0
        {
            progress.fraction((us as f32 / 1000.0 / duration_ms as f32).clamp(0.0, 1.0));
        }
    }
    let status = child.wait()?;
    let err = err_thread.join().unwrap_or_default();
    if !status.success() {
        let tail: Vec<&str> = err.lines().rev().take(6).collect();
        let tail: Vec<&str> = tail.into_iter().rev().collect();
        bail!("ffmpeg failed:\n{}", tail.join("\n"));
    }
    Ok(())
}

/// Load an image and make it fit for embedding: JPEG/PNG within `max_px` pass through,
/// anything bigger is scaled down and re-encoded as JPEG.
pub fn prepare_image(path: &Path, max_px: u32) -> Result<(String, Vec<u8>)> {
    let bytes = std::fs::read(path).with_context(|| format!("reading {}", path.display()))?;
    let fmt = image::guess_format(&bytes)
        .with_context(|| format!("{} isn't a JPEG or PNG", path.display()))?;
    let (w, h) = image::ImageReader::with_format(Cursor::new(&bytes), fmt)
        .into_dimensions()
        .with_context(|| format!("reading {}", path.display()))?;
    let mime = match fmt {
        image::ImageFormat::Jpeg => "image/jpeg",
        image::ImageFormat::Png => "image/png",
        _ => bail!("{} isn't a JPEG or PNG", path.display()),
    };
    if w.max(h) <= max_px {
        return Ok((mime.into(), bytes));
    }
    let img = image::load_from_memory_with_format(&bytes, fmt)?
        .resize(max_px, max_px, image::imageops::FilterType::Lanczos3)
        .into_rgb8();
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 88).encode_image(&img)?;
    Ok(("image/jpeg".into(), out))
}

/// Write the episode and chapter tags to an MP3 (replacing any existing ID3v2 tag).
/// ID3v2.3 is used because it has the widest player support (Apple Podcasts, Overcast,
/// Pocket Casts, Castro, VLC…).
pub fn write_tags(mp3: &Path, project: &Project, duration_ms: u64) -> Result<()> {
    let ep = &project.episode;
    let max_px = project.settings.max_art_px.max(64);
    let mut tag = Tag::new();
    if !ep.title.is_empty() {
        tag.set_title(&ep.title);
    }
    if !ep.artist.is_empty() {
        tag.set_artist(&ep.artist);
    }
    if !ep.show.is_empty() {
        tag.set_album(&ep.show);
        tag.set_album_artist(if ep.artist.is_empty() {
            &ep.show
        } else {
            &ep.artist
        });
    }
    tag.set_genre("Podcast");
    if let Some(y) = ep.year {
        tag.set_year(y);
    }
    if let Some(n) = ep.episode_number {
        tag.set_track(n);
    }
    if let Some(n) = ep.season {
        // No standard ID3 season frame; TXXX:SEASON is what most taggers use.
        tag.add_frame(id3::frame::ExtendedText {
            description: "SEASON".into(),
            value: n.to_string(),
        });
    }
    if !ep.description.is_empty() {
        tag.add_frame(Comment {
            lang: "eng".into(),
            description: String::new(),
            text: ep.description.clone(),
        });
    }
    if !ep.link.is_empty() {
        tag.add_frame(ExtendedLink {
            description: String::new(),
            link: ep.link.clone(),
        });
    }
    if let Some(cover) = &ep.cover {
        let (mime, data) = prepare_image(cover, 3000)?;
        tag.add_frame(Picture {
            mime_type: mime,
            picture_type: PictureType::CoverFront,
            description: String::new(),
            data,
        });
    }

    let mut chapters = project.chapters.clone();
    chapters.sort_by_key(|c| c.start_ms);
    chapters.retain(|c| c.start_ms < duration_ms);
    // Chapters must cover the whole episode. A first chapter within a second of the start is
    // nudged to 0:00; a later one keeps its time and an "Introduction" (with the episode art)
    // fills the gap before it.
    match chapters.first_mut() {
        Some(first) if first.start_ms < 1000 => first.start_ms = 0,
        Some(_) => chapters.insert(
            0,
            crate::model::Chapter {
                start_ms: 0,
                title: "Introduction".into(),
                url: String::new(),
                image: ep.cover.clone(),
            },
        ),
        None => {}
    }
    // Images used by several chapters are only encoded once.
    let mut cache: Vec<(PathBuf, (String, Vec<u8>))> = Vec::new();
    let mut ids = Vec::new();
    for (i, c) in chapters.iter().enumerate() {
        let end = chapters
            .get(i + 1)
            .map(|n| n.start_ms)
            .unwrap_or(duration_ms);
        let id = format!("chp{i}");
        let mut frames = vec![Frame::text("TIT2", c.title.trim())];
        if !c.url.trim().is_empty() {
            frames.push(
                ExtendedLink {
                    description: String::new(),
                    link: c.url.trim().to_string(),
                }
                .into(),
            );
        }
        if let Some(img) = &c.image {
            let (mime, data) = match cache.iter().find(|(p, _)| p == img) {
                Some((_, v)) => v.clone(),
                None => {
                    let v = prepare_image(img, max_px)?;
                    cache.push((img.clone(), v.clone()));
                    v
                }
            };
            frames.push(
                Picture {
                    mime_type: mime,
                    picture_type: PictureType::Other,
                    description: c.title.clone(),
                    data,
                }
                .into(),
            );
        }
        tag.add_frame(Chap {
            element_id: id.clone(),
            start_time: c.start_ms as u32,
            end_time: end as u32,
            start_offset: u32::MAX,
            end_offset: u32::MAX,
            frames,
        });
        ids.push(id);
    }
    if !ids.is_empty() {
        tag.add_frame(TableOfContents {
            element_id: "toc".into(),
            top_level: true,
            ordered: true,
            elements: ids,
            frames: vec![Frame::text("TIT2", "Chapters")],
        });
    }
    tag.write_to_path(mp3, Version::Id3v23)
        .with_context(|| format!("writing tags to {}", mp3.display()))
}

/// The whole job: encode (or copy, when the source is already an MP3 and `reencode` is false),
/// then tag. Writes to a temporary file next to `output` and renames at the end, so a failed
/// export never leaves a half-written MP3 behind.
pub fn export(
    project: &Project,
    output: &Path,
    reencode_mp3: bool,
    progress: &dyn Progress,
) -> Result<u64> {
    let audio = project
        .audio
        .as_deref()
        .ok_or_else(|| anyhow!("Choose an audio file first"))?;
    if !audio.exists() {
        bail!("Audio file not found: {}", audio.display());
    }
    ffmpeg_status()?;
    let tmp = output.with_extension("mp3.part");
    let copy_only =
        !reencode_mp3 && crate::markers::ext_of(audio) == "mp3" && !same_file(audio, output);
    let result = (|| {
        let src_ms = probe_duration(audio)?;
        let pre = encoded_cache_path(&encode_key(audio, &project.settings));
        if copy_only {
            progress.stage("Copying audio");
            strip_id3(audio, &tmp)?;
        } else if pre.exists() {
            // Already encoded in the background: only the tags are left to write.
            progress.stage("Using the MP3 encoded in the background");
            std::fs::copy(&pre, &tmp).context("copying the background encode")?;
        } else {
            progress.stage("Encoding MP3");
            encode(audio, &tmp, &project.settings, src_ms, progress)?;
        }
        progress.fraction(1.0);
        let duration = probe_duration(&tmp).unwrap_or(src_ms);
        progress.stage("Adding chapters and artwork");
        write_tags(&tmp, project, duration)?;
        std::fs::rename(&tmp, output).with_context(|| format!("saving {}", output.display()))?;
        Ok(duration)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

// ---------------------------------------------------------------- background encoding
//
// The app encodes the MP3 as soon as the audio is chosen, while chapters and art
// are still being worked on. The encode depends only on the audio and the MP3 settings, so it is
// cached under that key; Export then just copies it and writes the tags.

/// Identifies one encoding of one audio file at one set of MP3 settings.
pub fn encode_key(audio: &Path, s: &ExportSettings) -> String {
    format!(
        "{}|{}k|{:?}|{}|{}",
        crate::transcribe::source_key(audio),
        s.bitrate_kbps,
        s.channels,
        s.sample_rate,
        s.normalise
    )
}

pub fn encoded_cache_path(key: &str) -> PathBuf {
    crate::transcribe::cache_dir()
        .join("encoded")
        .join(format!("{:016x}.mp3", crate::transcribe::stable_hash(key)))
}

/// Whether exporting this project needs an encode at all (an MP3 source is copied as it is
/// unless re-encoding was asked for).
pub fn needs_encode(project: &Project, reencode_mp3: bool) -> bool {
    project
        .audio
        .as_deref()
        .is_some_and(|a| reencode_mp3 || crate::markers::ext_of(a) != "mp3")
}

/// Encode into the cache ahead of export. Returns the cached file.
pub fn pre_encode(
    audio: &Path,
    settings: &ExportSettings,
    progress: &dyn Progress,
) -> Result<PathBuf> {
    let out = encoded_cache_path(&encode_key(audio, settings));
    if out.exists() {
        return Ok(out);
    }
    ffmpeg_status()?;
    let dir = out.parent().context("bad cache folder")?;
    std::fs::create_dir_all(dir)?;
    let tmp = out.with_extension("mp3.part");
    progress.stage("Encoding MP3 in the background");
    let ms = probe_duration(audio)?;
    if let Err(e) = encode(audio, &tmp, settings, ms, progress) {
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }
    std::fs::rename(&tmp, &out)?;
    prune_encoded(dir, &out, 3);
    Ok(out)
}

/// Keep only the `keep` most recent encodes (each is tens of MB).
fn prune_encoded(dir: &Path, just_made: &Path, keep: usize) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    let mut files: Vec<(std::time::SystemTime, PathBuf)> = rd
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "mp3") && p != just_made)
        .filter_map(|p| Some((std::fs::metadata(&p).ok()?.modified().ok()?, p)))
        .collect();
    files.sort_by(|a, b| b.0.cmp(&a.0));
    for (_, p) in files.into_iter().skip(keep.saturating_sub(1)) {
        let _ = std::fs::remove_file(p);
    }
}

fn same_file(a: &Path, b: &Path) -> bool {
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(x), Ok(y)) => x == y,
        _ => false,
    }
}

/// Copy MP3 audio frames without any leading ID3v2 or trailing ID3v1 tag.
fn strip_id3(src: &Path, dst: &Path) -> Result<()> {
    let data = std::fs::read(src)?;
    let mut start = 0;
    while data.len() >= start + 10 && &data[start..start + 3] == b"ID3" {
        let sz = data[start + 6..start + 10]
            .iter()
            .fold(0usize, |a, &b| (a << 7) | (b & 0x7F) as usize);
        let footer = if data[start + 5] & 0x10 != 0 { 10 } else { 0 };
        start += 10 + sz + footer;
    }
    let mut end = data.len();
    if end >= start + 128 && &data[end - 128..end - 125] == b"TAG" {
        end -= 128;
    }
    std::fs::write(dst, &data[start.min(end)..end])?;
    Ok(())
}
