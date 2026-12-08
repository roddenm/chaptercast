//! The project: one episode, its audio, its chapters and the export settings.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Chapter {
    /// Chapter start, in milliseconds from the start of the audio.
    pub start_ms: u64,
    pub title: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image: Option<PathBuf>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Episode {
    pub title: String,
    /// Host(s) or author, written as the artist.
    pub artist: String,
    /// Podcast/show name, written as the album.
    pub show: String,
    pub episode_number: Option<u32>,
    pub season: Option<u32>,
    pub year: Option<i32>,
    pub link: String,
    pub description: String,
    pub cover: Option<PathBuf>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Channels {
    Mono,
    Stereo,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ExportSettings {
    /// Constant bitrate in kbps.
    pub bitrate_kbps: u32,
    pub channels: Channels,
    pub sample_rate: u32,
    /// Apply a one-pass loudness normalisation to -16 LUFS.
    pub normalise: bool,
    /// Longest edge, in pixels, for embedded artwork; larger images are scaled down.
    pub max_art_px: u32,
    /// Write the transcript as an .srt next to the exported MP3.
    pub save_transcript: bool,
}

impl Default for ExportSettings {
    fn default() -> Self {
        Self {
            bitrate_kbps: 128,
            channels: Channels::Stereo,
            sample_rate: 44_100,
            normalise: false,
            max_art_px: 1400,
            save_transcript: false,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Project {
    pub audio: Option<PathBuf>,
    pub episode: Episode,
    pub chapters: Vec<Chapter>,
    pub settings: ExportSettings,
    /// The MP3 this project was last exported to, for the host-info panel.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_export: Option<PathBuf>,
}

impl Project {
    pub fn load(path: &Path) -> Result<Self> {
        let text =
            std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
        let mut p: Project = serde_json::from_str(&text)
            .with_context(|| format!("{} is not a chaptercast project", path.display()))?;
        // Paths in a project file are stored relative to it, so the folder can move.
        let base = parent_dir(path);
        p.map_paths(|q| {
            if q.is_relative() {
                base.join(q)
            } else {
                q.to_path_buf()
            }
        });
        Ok(p)
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        let mut p = self.clone();
        let base = parent_dir(path).to_path_buf();
        let base = base.canonicalize().unwrap_or(base);
        p.map_paths(|q| {
            match q
                .canonicalize()
                .ok()
                .as_deref()
                .unwrap_or(q)
                .strip_prefix(&base)
            {
                Ok(rel) => rel.to_path_buf(),
                Err(_) => q.to_path_buf(),
            }
        });
        std::fs::write(path, serde_json::to_string_pretty(&p)?)
            .with_context(|| format!("writing {}", path.display()))
    }

    fn map_paths(&mut self, f: impl Fn(&Path) -> PathBuf) {
        for p in self
            .audio
            .iter_mut()
            .chain(self.episode.cover.iter_mut())
            .chain(self.last_export.iter_mut())
            .chain(self.chapters.iter_mut().filter_map(|c| c.image.as_mut()))
        {
            *p = f(p);
        }
    }

    pub fn sort_chapters(&mut self) {
        self.chapters.sort_by_key(|c| c.start_ms);
    }

    /// Problems worth showing before export. `duration_ms` is the audio length if known.
    pub fn warnings(&self, duration_ms: Option<u64>) -> Vec<String> {
        let mut w = Vec::new();
        if self.audio.is_none() {
            w.push("No audio file chosen.".into());
        }
        if self.episode.title.trim().is_empty() {
            w.push("Episode has no title.".into());
        }
        if let Some(first) = self.chapters.first()
            && first.start_ms >= 1000
        {
            w.push(format!(
                "Nothing starts at 0:00, so the MP3 will get an \"Introduction\" chapter from 0:00 to {}. Add your own at 0:00 to name it.",
                fmt_time(first.start_ms)
            ));
        }
        for pair in self.chapters.windows(2) {
            if pair[1].start_ms <= pair[0].start_ms {
                w.push(format!(
                    "\"{}\" doesn't start after \"{}\".",
                    pair[1].title, pair[0].title
                ));
            }
        }
        if let Some(d) = duration_ms {
            for c in &self.chapters {
                if c.start_ms >= d {
                    w.push(format!("\"{}\" starts after the audio ends.", c.title));
                }
            }
        }
        for c in &self.chapters {
            if c.title.trim().is_empty() {
                w.push(format!("Chapter at {} has no title.", fmt_time(c.start_ms)));
            }
            if let Some(img) = &c.image
                && !img.exists()
            {
                w.push(format!(
                    "Art for \"{}\" not found: {}",
                    c.title,
                    img.display()
                ));
            }
        }
        w
    }
}

/// The folder a file is in; `.` for a bare file name.
fn parent_dir(path: &Path) -> &Path {
    match path.parent() {
        Some(p) if !p.as_os_str().is_empty() => p,
        _ => Path::new("."),
    }
}

/// `h:mm:ss.mmm`, dropping the hour when zero and the millis when zero.
pub fn fmt_time(ms: u64) -> String {
    let (h, m, s, frac) = (ms / 3_600_000, ms / 60_000 % 60, ms / 1000 % 60, ms % 1000);
    let base = if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    };
    if frac > 0 {
        format!("{base}.{frac:03}")
    } else {
        base
    }
}

/// Accepts `h:mm:ss(.fff)`, `mm:ss(.fff)` or plain seconds; a comma works as the decimal mark.
pub fn parse_time(s: &str) -> Option<u64> {
    let s = s.trim().replace(',', ".");
    if s.is_empty() || s.starts_with('-') {
        return None;
    }
    let parts: Vec<&str> = s.split(':').collect();
    if parts.len() > 3 {
        return None;
    }
    let mut total = 0.0f64;
    for (i, p) in parts.iter().enumerate() {
        let last = i == parts.len() - 1;
        let v: f64 = if last {
            p.parse().ok()?
        } else {
            if p.is_empty() || !p.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            p.parse().ok()?
        };
        if !v.is_finite() || (i > 0 && v >= 60.0) {
            return None;
        }
        total = total * 60.0 + v;
    }
    Some((total * 1000.0).round() as u64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_round_trip() {
        for (s, ms) in [
            ("0", 0),
            ("1:05", 65_000),
            ("1:02:03.5", 3_723_500),
            ("00:00:10,250", 10_250),
            ("12.345", 12_345),
        ] {
            assert_eq!(parse_time(s), Some(ms), "{s}");
        }
        assert_eq!(fmt_time(3_723_500), "1:02:03.500");
        assert_eq!(fmt_time(65_000), "1:05");
        assert_eq!(parse_time(&fmt_time(3_723_500)), Some(3_723_500));
        assert_eq!(parse_time("1:75"), None);
        assert_eq!(parse_time("intro"), None);
        assert_eq!(parse_time("-3"), None);
    }
}
