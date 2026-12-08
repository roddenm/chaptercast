//! Values to copy into a podcast host's episode form after exporting.

use std::path::Path;

use crate::model::{Chapter, Project};

/// One value to copy: a label, what's shown, and what goes on the clipboard.
pub struct Item {
    pub label: &'static str,
    pub shown: String,
    pub copy: String,
}

/// `HH:MM:SS`, the form podcast hosts and RSS `itunes:duration` use.
pub fn duration_hms(ms: u64) -> String {
    let s = (ms + 500) / 1000;
    format!("{:02}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
}

/// A chapter time for show notes: `MM:SS`, or `H:MM:SS` once the episode passes an hour.
fn notes_time(ms: u64, long: bool) -> String {
    let s = ms / 1000;
    if long {
        format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
    } else {
        format!("{:02}:{:02}", s / 60, s % 60)
    }
}

/// The chapters as they'll be in the MP3: sorted, with an Introduction at 0:00 if needed.
pub fn exported_chapters(project: &Project) -> Vec<Chapter> {
    let mut ch = project.chapters.clone();
    ch.sort_by_key(|c| c.start_ms);
    match ch.first_mut() {
        Some(f) if f.start_ms < 1000 => f.start_ms = 0,
        Some(_) => ch.insert(
            0,
            Chapter {
                start_ms: 0,
                title: "Introduction".into(),
                ..Default::default()
            },
        ),
        None => {}
    }
    ch
}

/// Timestamped chapter list for show notes (most hosts and apps turn these into links).
pub fn chapters_text(chapters: &[Chapter], duration_ms: u64) -> String {
    let long = duration_ms >= 3_600_000;
    chapters
        .iter()
        .map(|c| {
            let line = format!("{} {}", notes_time(c.start_ms, long), c.title.trim());
            if c.url.trim().is_empty() {
                line
            } else {
                format!("{line} {}", c.url.trim())
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Podcasting 2.0 JSON chapters (for hosts that take a chapters file).
pub fn chapters_json(chapters: &[Chapter], project: &Project) -> String {
    let list: Vec<serde_json::Value> = chapters
        .iter()
        .map(|c| {
            let mut o = serde_json::json!({ "startTime": c.start_ms as f64 / 1000.0, "title": c.title.trim() });
            if !c.url.trim().is_empty() {
                o["url"] = c.url.trim().into();
            }
            o
        })
        .collect();
    let mut doc = serde_json::json!({ "version": "1.2.0", "chapters": list });
    if !project.episode.show.trim().is_empty() {
        doc["podcastName"] = project.episode.show.trim().into();
    }
    if !project.episode.title.trim().is_empty() {
        doc["title"] = project.episode.title.trim().into();
    }
    serde_json::to_string_pretty(&doc).unwrap_or_default()
}

fn human_size(bytes: u64) -> String {
    format!("{:.1} MB", bytes as f64 / 1_000_000.0)
}

/// Everything worth copying. `mp3` is the exported file and its length, if there is one;
/// otherwise duration comes from the source audio and the file-only values are left out.
pub fn items(
    project: &Project,
    mp3: Option<(&Path, u64, u64)>,
    audio_ms: Option<u64>,
) -> Vec<Item> {
    let ep = &project.episode;
    let mut out = Vec::new();
    let mut push = |label, shown: String, copy: String| {
        if !copy.trim().is_empty() {
            out.push(Item { label, shown, copy });
        }
    };
    push("Title", ep.title.clone(), ep.title.trim().to_string());
    push(
        "Episode #",
        ep.episode_number.map(|n| n.to_string()).unwrap_or_default(),
        ep.episode_number.map(|n| n.to_string()).unwrap_or_default(),
    );
    push(
        "Season",
        ep.season.map(|n| n.to_string()).unwrap_or_default(),
        ep.season.map(|n| n.to_string()).unwrap_or_default(),
    );
    let duration = mp3.map(|m| m.2).or(audio_ms);
    if let Some(ms) = duration {
        push("Duration", duration_hms(ms), duration_hms(ms));
        push(
            "Seconds",
            ((ms + 500) / 1000).to_string(),
            ((ms + 500) / 1000).to_string(),
        );
    }
    if let Some((path, bytes, _)) = mp3 {
        push(
            "File size",
            format!("{bytes} bytes ({})", human_size(bytes)),
            bytes.to_string(),
        );
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        push("File", name.clone(), name);
    }
    push(
        "Summary",
        first_line(&ep.description),
        ep.description.trim().to_string(),
    );
    let chapters = exported_chapters(project);
    if !chapters.is_empty() {
        let text = chapters_text(&chapters, duration.unwrap_or(0));
        push("Chapters", format!("{} chapters", chapters.len()), text);
        push(
            "Chapters JSON",
            "Podcasting 2.0 file".into(),
            chapters_json(&chapters, project),
        );
    }
    out
}

fn first_line(s: &str) -> String {
    let line = s.trim().lines().next().unwrap_or("").trim();
    let mut short: String = line.chars().take(60).collect();
    if line.chars().count() > 60 || s.trim().lines().count() > 1 {
        short.push('…');
    }
    short
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn durations_and_chapter_lists() {
        assert_eq!(duration_hms(3_848_264), "01:04:08");
        assert_eq!(duration_hms(59_600), "00:01:00");
        let mut p = Project::default();
        p.chapters = vec![
            Chapter {
                start_ms: 179_360,
                title: "Follow up".into(),
                ..Default::default()
            },
            Chapter {
                start_ms: 3_650_220,
                title: "App of the Week".into(),
                url: "https://x.app".into(),
                ..Default::default()
            },
        ];
        let ch = exported_chapters(&p);
        assert_eq!(ch[0].title, "Introduction");
        assert_eq!(
            chapters_text(&ch, 3_848_264),
            "0:00:00 Introduction\n0:02:59 Follow up\n1:00:50 App of the Week https://x.app"
        );
        assert_eq!(
            chapters_text(&ch[..2], 600_000),
            "00:00 Introduction\n02:59 Follow up"
        );
        let j: serde_json::Value = serde_json::from_str(&chapters_json(&ch, &p)).unwrap();
        assert_eq!(j["chapters"][1]["startTime"], 179.36);
        assert_eq!(j["chapters"][2]["url"], "https://x.app");
    }
}
