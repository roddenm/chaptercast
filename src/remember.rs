//! Carrying the things that stay the same from one episode to the next: the podcast's name,
//! host, cover, season, MP3 settings, and the artwork each regular segment uses.

use std::collections::BTreeMap;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::model::{Chapter, ExportSettings, Project};

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Remembered {
    pub show: String,
    pub artist: String,
    pub cover: Option<PathBuf>,
    pub season: Option<u32>,
    /// The highest episode number exported so far.
    pub last_episode: Option<u32>,
    pub settings: Option<ExportSettings>,
    /// Chapter artwork by segment name ("news" → news.png), from earlier episodes.
    pub art: BTreeMap<String, PathBuf>,
    /// Per-podcast details, keyed by how its audio files are named ("myshow" for myshow_ep_250.aif),
    /// for anyone making more than one show.
    pub shows: BTreeMap<String, ShowMemory>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ShowMemory {
    pub show: String,
    pub artist: String,
    pub cover: Option<PathBuf>,
    pub season: Option<u32>,
    pub last_episode: Option<u32>,
    pub settings: Option<ExportSettings>,
}

/// What an audio file's name says: "myshow_ep_250.aif" → show key "myshow", episode 250.
/// The key is the name's first word; the episode is its last number.
pub fn parse_audio_name(path: &std::path::Path) -> (Option<String>, Option<u32>) {
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("");
    let words: Vec<&str> = stem
        .split(|c: char| c == '_' || c == '-' || c == ' ' || c == '.')
        .filter(|w| !w.is_empty())
        .collect();
    let number = words
        .iter()
        .rev()
        .find_map(|w| {
            let digits: String = w
                .chars()
                .skip_while(|c| !c.is_ascii_digit())
                .take_while(char::is_ascii_digit)
                .collect();
            digits.parse::<u32>().ok()
        })
        .filter(|&n| n > 0 && n < 100_000 && !(1900..2100).contains(&n));
    let key = words
        .first()
        .filter(|w| words.len() > 1 && w.chars().any(|c| c.is_alphabetic()))
        .map(|w| w.to_lowercase());
    (key, number)
}

/// "App of the Week!" and "app of the week" are the same segment.
pub fn segment_key(title: &str) -> String {
    title
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_lowercase)
        .collect::<Vec<_>>()
        .join(" ")
}

impl Remembered {
    /// Note what this episode used, so the next one can start from it.
    pub fn learn(&mut self, p: &Project) {
        let ep = &p.episode;
        if !ep.show.trim().is_empty() {
            self.show = ep.show.trim().to_string();
        }
        if !ep.artist.trim().is_empty() {
            self.artist = ep.artist.trim().to_string();
        }
        if let Some(c) = ep.cover.as_ref().filter(|c| c.exists()) {
            self.cover = Some(absolute(c));
        }
        if ep.season.is_some() {
            self.season = ep.season;
        }
        if let Some(n) = ep.episode_number {
            self.last_episode = Some(self.last_episode.map_or(n, |m| m.max(n)));
        }
        self.settings = Some(p.settings.clone());
        if let (Some(key), _) = p.audio.as_deref().map(parse_audio_name).unwrap_or_default() {
            let m = self.shows.entry(key).or_default();
            if !ep.show.trim().is_empty() {
                m.show = ep.show.trim().to_string();
            }
            if !ep.artist.trim().is_empty() {
                m.artist = ep.artist.trim().to_string();
            }
            if let Some(c) = ep.cover.as_ref().filter(|c| c.exists()) {
                m.cover = Some(absolute(c));
            }
            if ep.season.is_some() {
                m.season = ep.season;
            }
            if let Some(n) = ep.episode_number {
                m.last_episode = Some(m.last_episode.map_or(n, |x| x.max(n)));
            }
            m.settings = Some(p.settings.clone());
        }
        for c in &p.chapters {
            let key = segment_key(&c.title);
            if let Some(img) = c.image.as_ref().filter(|i| i.exists())
                && !key.is_empty()
            {
                self.art.insert(key, absolute(img));
            }
        }
    }

    /// A new, empty episode with the podcast's usual details filled in. Returns what was filled.
    pub fn new_project(&self) -> (Project, Vec<&'static str>) {
        let mut p = Project::default();
        let mut filled = Vec::new();
        let ep = &mut p.episode;
        if !self.show.is_empty() {
            ep.show = self.show.clone();
            filled.push("podcast title");
        }
        if !self.artist.is_empty() {
            ep.artist = self.artist.clone();
            filled.push("host");
        }
        if let Some(c) = self.cover.as_ref().filter(|c| c.exists()) {
            ep.cover = Some(c.clone());
            filled.push("cover");
        }
        if self.season.is_some() {
            ep.season = self.season;
            filled.push("season");
        }
        if let Some(n) = self.last_episode {
            ep.episode_number = Some(n + 1);
            filled.push("episode number");
        }
        ep.year = Some(current_year());
        if let Some(s) = &self.settings {
            p.settings = s.clone();
        }
        (p, filled)
    }

    /// Fill in a fresh episode from its audio file's name: the episode number it contains, and,
    /// if earlier episodes had files named the same way, that podcast's details. Returns a short
    /// description of what was filled, if anything.
    pub fn apply_audio_name(&self, p: &mut Project, audio: &std::path::Path) -> Option<String> {
        let (key, number) = parse_audio_name(audio);
        let mut said = Vec::new();
        if let Some(m) = key.as_ref().and_then(|k| self.shows.get(k)) {
            let ep = &mut p.episode;
            if !m.show.is_empty() {
                ep.show = m.show.clone();
            }
            if !m.artist.is_empty() {
                ep.artist = m.artist.clone();
            }
            if let Some(c) = m.cover.as_ref().filter(|c| c.exists()) {
                ep.cover = Some(c.clone());
            }
            if m.season.is_some() {
                ep.season = m.season;
            }
            if let Some(s) = &m.settings {
                p.settings = s.clone();
            }
            if number.is_none() {
                ep.episode_number = m.last_episode.map(|n| n + 1);
            }
            if !m.show.is_empty() {
                said.push(m.show.clone());
            }
        }
        if let Some(n) = number {
            p.episode.episode_number = Some(n);
            said.push(format!("episode {n}"));
        }
        (!said.is_empty()).then(|| said.join(", "))
    }

    /// Give chapters without art the artwork their segment had last time. Returns how many.
    pub fn fill_art(&self, chapters: &mut [Chapter]) -> usize {
        let mut n = 0;
        for c in chapters.iter_mut().filter(|c| c.image.is_none()) {
            if let Some(img) = self.art.get(&segment_key(&c.title)).filter(|i| i.exists()) {
                c.image = Some(img.clone());
                n += 1;
            }
        }
        n
    }
}

fn absolute(p: &std::path::Path) -> PathBuf {
    p.canonicalize().unwrap_or_else(|_| p.to_path_buf())
}

/// The current year (UTC), without a date library.
pub fn current_year() -> i32 {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    // Days since 1970-01-01 to a civil year (Howard Hinnant's algorithm).
    let z = secs.div_euclid(86_400) + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + i64::from(month <= 2)) as i32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn carries_details_and_art_forward() {
        let dir = tempfile::tempdir().unwrap();
        let news = dir.path().join("news.png");
        let cover = dir.path().join("cover.jpg");
        std::fs::write(&news, b"x").unwrap();
        std::fs::write(&cover, b"x").unwrap();

        let mut p = Project::default();
        p.episode.show = "The Example Show".into();
        p.episode.artist = "Alex & Sam".into();
        p.episode.cover = Some(cover.clone());
        p.episode.episode_number = Some(249);
        p.episode.season = Some(3);
        p.settings.bitrate_kbps = 96;
        p.chapters = vec![
            Chapter {
                title: "News".into(),
                image: Some(news.clone()),
                ..Default::default()
            },
            Chapter {
                title: "Main Show".into(),
                ..Default::default()
            },
        ];
        let mut r = Remembered::default();
        r.learn(&p);

        let (next, filled) = r.new_project();
        assert_eq!(next.episode.show, "The Example Show");
        assert_eq!(next.episode.artist, "Alex & Sam");
        assert_eq!(next.episode.episode_number, Some(250));
        assert_eq!(next.episode.season, Some(3));
        assert_eq!(next.settings.bitrate_kbps, 96);
        assert!(next.episode.title.is_empty() && next.episode.description.is_empty());
        assert!(filled.contains(&"cover"));

        let mut ch = vec![
            Chapter {
                title: "news".into(),
                ..Default::default()
            },
            Chapter {
                title: "Car corner".into(),
                ..Default::default()
            },
        ];
        assert_eq!(r.fill_art(&mut ch), 1);
        assert_eq!(
            ch[0].image.as_deref(),
            Some(news.canonicalize().unwrap().as_path())
        );
        assert!(ch[1].image.is_none());
    }

    #[test]
    fn reads_audio_names() {
        let p = |s: &str| parse_audio_name(std::path::Path::new(s));
        assert_eq!(p("myshow_ep_250.aif"), (Some("myshow".into()), Some(250)));
        assert_eq!(p("myshow_raw_249.aif"), (Some("myshow".into()), Some(249)));
        assert_eq!(
            p("My Show - Episode 12 (final).wav"),
            (Some("my".into()), Some(12))
        );
        assert_eq!(p("ep250.wav"), (None, Some(250)));
        assert_eq!(p("interview_2026.wav"), (Some("interview".into()), None));
        assert_eq!(p("mix.wav"), (None, None));

        let mut r = Remembered::default();
        let mut prev = Project::default();
        prev.audio = Some("/x/myshow_raw_249.aif".into());
        prev.episode.show = "The Example Show".into();
        prev.episode.artist = "Alex & Sam".into();
        prev.episode.episode_number = Some(249);
        r.learn(&prev);
        let mut next = Project::default();
        let said = r.apply_audio_name(&mut next, std::path::Path::new("/y/myshow_ep_250.aif"));
        assert_eq!(said.as_deref(), Some("The Example Show, episode 250"));
        assert_eq!(next.episode.show, "The Example Show");
        assert_eq!(next.episode.episode_number, Some(250));
    }

    #[test]
    fn year_is_sane() {
        let y = current_year();
        assert!((2024..2100).contains(&y), "{y}");
        assert_eq!(segment_key("App of the Week!"), "app of the week");
    }
}
