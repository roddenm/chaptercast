mod gui;

use std::path::PathBuf;
use std::process::ExitCode;

use anyhow::{Context, Result, bail};
use chaptercast::export::{self, Progress};
use chaptercast::markers;
use chaptercast::model::{Channels, Chapter, Project, fmt_time};
use chaptercast::transcribe;

const HELP: &str = r#"chaptercast — podcast audio with chapter markers in, chaptered MP3 out

USAGE
  chaptercast [FILES…]            Open the app (optionally with a project, audio or marker files)
  chaptercast export PROJECT.json [-o OUT.mp3]
  chaptercast quick AUDIO [options] -o OUT.mp3
  chaptercast markers FILE        Print the chapter markers found in a file
  chaptercast inspect FILE.mp3    List the chapters, links and art in an MP3
  chaptercast transcribe AUDIO [--find "news, follow up"] [-o transcript.srt|.vtt|.txt|.json]
                                  Transcribe locally with NVIDIA Parakeet and list where phrases are said
  chaptercast download-model      Fetch the transcription model (~490 MB, once)
  chaptercast bench AUDIO [--seconds 300]
                                  Time transcription on this computer

QUICK OPTIONS
  --markers FILE    Marker file (default: markers embedded in AUDIO)
  --art DIR         Folder of chapter images (01.jpg, 02.png… or named after titles)
  --cover IMG       Episode cover art
  --title T  --show S  --artist A  --episode N  --year Y  --link URL
  --bitrate KBPS    Default 128
  --mono            Encode mono
  --normalise       Loudness-normalise to -16 LUFS
  --auto "news, follow up"  Find chapters by transcribing and looking for these phrases
                    (`phrase = Title` sets the chapter title); used instead of markers
  --save PROJECT    Also save the settings as a project file for the app
"#;

/// Apps started from the Dock or Finder on macOS (or a desktop launcher on Linux) get a minimal
/// PATH without Homebrew, so ffmpeg wouldn't be found. Add the usual install locations.
fn widen_path() {
    let mut paths: Vec<std::path::PathBuf> = std::env::var_os("PATH")
        .map(|p| std::env::split_paths(&p).collect())
        .unwrap_or_default();
    for extra in ["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin", "/bin"] {
        let extra = std::path::PathBuf::from(extra);
        if extra.is_dir() && !paths.contains(&extra) {
            paths.push(extra);
        }
    }
    if let Ok(joined) = std::env::join_paths(paths) {
        // SAFETY: called first thing in main, before any other threads exist.
        unsafe { std::env::set_var("PATH", joined) };
    }
}

fn main() -> ExitCode {
    widen_path();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args.first().map(String::as_str) {
        Some("-h" | "--help" | "help") => {
            print!("{HELP}");
            Ok(())
        }
        Some("-V" | "--version") => {
            println!("chaptercast {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        Some("export") => cmd_export(&args[1..]),
        Some("quick") => cmd_quick(&args[1..]),
        Some("markers") => cmd_markers(&args[1..]),
        Some("inspect") => cmd_inspect(&args[1..]),
        Some("transcribe") => cmd_transcribe(&args[1..]),
        Some("bench") => cmd_bench(&args[1..]),
        Some("download-model") => {
            let s = transcribe::Settings::load();
            transcribe::download_model(&s.model_dir(), &Term)
                .map(|_| println!("Model ready in {}", s.model_dir().display()))
        }
        _ => gui::run(
            args.into_iter()
                .filter(|a| !a.is_empty())
                .map(PathBuf::from)
                .collect(),
        )
        .map_err(|e| anyhow::anyhow!("{e}")),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e:#}");
            ExitCode::FAILURE
        }
    }
}

struct Term;
impl Progress for Term {
    fn stage(&self, label: &str) {
        // Clear any progress percentage left on the line.
        eprintln!("\r\x1b[K{label}…");
    }
    fn fraction(&self, f: f32) {
        use std::io::Write;
        eprint!("\r  {:>3}%", (f * 100.0) as u32);
        if f >= 1.0 {
            eprintln!();
        }
        let _ = std::io::stderr().flush();
    }
}

fn take_opt(args: &mut Vec<String>, names: &[&str]) -> Result<Option<String>> {
    if let Some(i) = args.iter().position(|a| names.contains(&a.as_str())) {
        if i + 1 >= args.len() {
            bail!("{} needs a value", args[i]);
        }
        let v = args.remove(i + 1);
        args.remove(i);
        return Ok(Some(v));
    }
    Ok(None)
}

fn take_flag(args: &mut Vec<String>, name: &str) -> bool {
    match args.iter().position(|a| a == name) {
        Some(i) => {
            args.remove(i);
            true
        }
        None => false,
    }
}

fn finish(project: &Project, out: &std::path::Path, reencode: bool) -> Result<()> {
    let d = project
        .audio
        .as_deref()
        .and_then(|a| export::probe_duration(a).ok());
    for w in project.warnings(d) {
        eprintln!("warning: {w}");
    }
    let ms = export::export(project, out, reencode, &Term)?;
    println!(
        "{} ({}, {} chapters)",
        out.display(),
        fmt_time(ms / 1000 * 1000),
        project.chapters.len()
    );
    Ok(())
}

fn cmd_export(args: &[String]) -> Result<()> {
    let mut args = args.to_vec();
    let out = take_opt(&mut args, &["-o", "--output"])?;
    let reencode = take_flag(&mut args, "--reencode");
    let [path] = args.as_slice() else {
        bail!("usage: chaptercast export PROJECT.json [-o OUT.mp3]")
    };
    let project = Project::load(path.as_ref())?;
    let out = out.map(PathBuf::from).unwrap_or_else(|| {
        let p = PathBuf::from(path);
        let name = p
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("episode")
            .trim_end_matches(".json")
            .trim_end_matches(".chaptercast");
        p.with_file_name(format!("{name}.mp3"))
    });
    finish(&project, &out, reencode)
}

fn cmd_quick(args: &[String]) -> Result<()> {
    let mut a = args.to_vec();
    let out = take_opt(&mut a, &["-o", "--output"])?.context("quick needs -o OUT.mp3")?;
    let marker_file = take_opt(&mut a, &["--markers"])?;
    let auto = take_opt(&mut a, &["--auto"])?;
    let art = take_opt(&mut a, &["--art"])?;
    let save = take_opt(&mut a, &["--save"])?;
    let mut p = Project::default();
    p.episode.cover = take_opt(&mut a, &["--cover"])?.map(PathBuf::from);
    p.episode.title = take_opt(&mut a, &["--title"])?.unwrap_or_default();
    p.episode.show = take_opt(&mut a, &["--show"])?.unwrap_or_default();
    p.episode.artist = take_opt(&mut a, &["--artist"])?.unwrap_or_default();
    p.episode.link = take_opt(&mut a, &["--link"])?.unwrap_or_default();
    p.episode.episode_number = take_opt(&mut a, &["--episode"])?
        .map(|s| s.parse())
        .transpose()
        .context("--episode")?;
    p.episode.year = take_opt(&mut a, &["--year"])?
        .map(|s| s.parse())
        .transpose()
        .context("--year")?;
    if let Some(b) = take_opt(&mut a, &["--bitrate"])? {
        p.settings.bitrate_kbps = b.parse().context("--bitrate")?;
    }
    if take_flag(&mut a, "--mono") {
        p.settings.channels = Channels::Mono;
    }
    p.settings.normalise = take_flag(&mut a, "--normalise") || take_flag(&mut a, "--normalize");
    let reencode = take_flag(&mut a, "--reencode");
    let [audio] = a.as_slice() else {
        bail!("usage: chaptercast quick AUDIO [options] -o OUT.mp3 (see --help)")
    };
    let audio = PathBuf::from(audio);
    let from = marker_file
        .map(PathBuf::from)
        .unwrap_or_else(|| audio.clone());
    p.chapters = match auto {
        Some(phrases) => {
            let t = transcript_for(&audio)?;
            let triggers: Vec<String> = phrases
                .split(',')
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect();
            let mut ch = vec![Chapter {
                start_ms: 0,
                title: "Introduction".into(),
                ..Default::default()
            }];
            for s in transcribe::find_triggers(&t, &triggers, &[])
                .into_iter()
                .filter(|s| s.first)
            {
                eprintln!(
                    "  {}  {}  — \"{}\"",
                    fmt_time(s.start_ms),
                    s.title,
                    s.context
                );
                ch.push(Chapter {
                    start_ms: s.start_ms,
                    title: s.title,
                    ..Default::default()
                });
            }
            ch
        }
        None => markers::import(&from)?,
    };
    if let Some(dir) = art {
        let n = markers::assign_art_from_dir(&mut p.chapters, dir.as_ref())?;
        eprintln!("Matched art for {n} of {} chapters", p.chapters.len());
    }
    if p.episode.title.is_empty() {
        p.episode.title = audio
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or_default()
            .to_string();
    }
    p.audio = Some(audio);
    if let Some(s) = save {
        p.save(s.as_ref())?;
    }
    finish(&p, &PathBuf::from(out), reencode)
}

fn cmd_markers(args: &[String]) -> Result<()> {
    let [path] = args else {
        bail!("usage: chaptercast markers FILE")
    };
    for c in markers::import(path.as_ref())? {
        let url = if c.url.is_empty() {
            String::new()
        } else {
            format!(" | {}", c.url)
        };
        println!("{:>12}  {}{url}", fmt_time(c.start_ms), c.title);
    }
    Ok(())
}

fn cmd_inspect(args: &[String]) -> Result<()> {
    let [path] = args else {
        bail!("usage: chaptercast inspect FILE.mp3")
    };
    let tag = id3::Tag::read_from_path(path)?;
    use id3::TagLike;
    println!("ID3 {:?}", tag.version());
    for (k, v) in [
        ("Title", tag.title()),
        ("Artist", tag.artist()),
        ("Album", tag.album()),
        ("Genre", tag.genre_parsed().as_deref()),
    ] {
        if let Some(v) = v {
            println!("{k:>8}: {v}");
        }
    }
    for p in tag.pictures() {
        println!("   Cover: {} ({} KB)", p.mime_type, p.data.len() / 1024);
    }
    let toc: Vec<_> = tag.tables_of_contents().collect();
    println!(
        "Table of contents: {}",
        if toc.is_empty() {
            "none".into()
        } else {
            format!("{} entries", toc[0].elements.len())
        }
    );
    for ch in tag.chapters() {
        let mut title = String::new();
        let mut extra = Vec::new();
        for f in &ch.frames {
            match f.content() {
                id3::Content::Text(t) if f.id() == "TIT2" => title = t.clone(),
                id3::Content::ExtendedLink(l) => extra.push(l.link.clone()),
                id3::Content::Picture(p) => {
                    extra.push(format!("[{} {} KB]", p.mime_type, p.data.len() / 1024))
                }
                _ => {}
            }
        }
        println!(
            "{:>12} – {:<12} {title}  {}",
            fmt_time(ch.start_time as u64),
            fmt_time(ch.end_time as u64),
            extra.join(" ")
        );
    }
    Ok(())
}

fn transcript_for(audio: &std::path::Path) -> Result<transcribe::Transcript> {
    if let Some(t) = transcribe::cached(audio) {
        eprintln!("Using the saved transcript of {}", audio.display());
        return Ok(t);
    }
    let settings = transcribe::Settings::load();
    let dir = settings.model_dir();
    if transcribe::model_files(&dir).is_none() {
        transcribe::download_model(&dir, &Term)?;
    }
    let t = transcribe::transcribe(audio, &dir, settings.engine, &Term)?;
    eprintln!(
        "Transcribed {} in {:.1} s ({:.0}× real time)",
        fmt_time(t.duration_ms / 1000 * 1000),
        t.elapsed_ms as f64 / 1000.0,
        t.duration_ms as f64 / t.elapsed_ms.max(1) as f64
    );
    Ok(t)
}

fn cmd_transcribe(args: &[String]) -> Result<()> {
    let mut a = args.to_vec();
    let out = take_opt(&mut a, &["-o", "--output"])?;
    let find = take_opt(&mut a, &["--find"])?;
    let [audio] = a.as_slice() else {
        bail!("usage: chaptercast transcribe AUDIO [--find \"news, follow up\"] [-o OUT.srt]")
    };
    let t = transcript_for(audio.as_ref())?;
    match &out {
        Some(o) => {
            t.write(o.as_ref())?;
            eprintln!("Wrote {o}");
        }
        None if find.is_none() => print!("{}", t.to_text()),
        None => {}
    }
    if let Some(f) = find {
        let triggers: Vec<String> = f
            .split(',')
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
        for s in transcribe::find_triggers(&t, &triggers, &[]) {
            println!(
                "{:>10}  {:<20} {}",
                fmt_time(s.start_ms),
                s.title,
                s.context
            );
        }
    }
    Ok(())
}

/// The layout with the fewest workers (so the least memory) within 5% of the fastest: smaller
/// differences than that come and go between runs.
fn pick_layout(results: &[((u32, u32), f64)]) -> Option<((u32, u32), f64)> {
    let top = results.iter().map(|r| r.1).fold(0.0, f64::max);
    results
        .iter()
        .filter(|r| r.1 >= top * 0.95)
        .min_by(|a, b| a.0.0.cmp(&b.0.0).then(b.1.total_cmp(&a.1)))
        .copied()
}

/// Time transcription layouts on the start of a file and save the fastest for the app.
fn cmd_bench(args: &[String]) -> Result<()> {
    let mut a = args.to_vec();
    let secs: usize = take_opt(&mut a, &["--seconds"])?
        .map(|s| s.parse())
        .transpose()
        .context("--seconds")?
        .unwrap_or(300);
    let [audio] = a.as_slice() else {
        bail!("usage: chaptercast bench AUDIO [--seconds 300]")
    };
    let mut settings = transcribe::Settings::load();
    let dir = settings.model_dir();
    if transcribe::model_files(&dir).is_none() {
        transcribe::download_model(&dir, &Term)?;
    }
    let mut samples = transcribe::decode_audio(audio.as_ref())?;
    samples.truncate(secs * 16_000);
    let audio_s = samples.len() as f64 / 16_000.0;
    let cores = transcribe::default_threads().max(1) as u32;
    // One worker with every core, then a few smaller workers side by side.
    let mut layouts: Vec<(u32, u32)> = vec![(1, cores)];
    // With hyper-threading, also try one worker with a thread per physical core (the default).
    let default = transcribe::default_layout();
    if !layouts.contains(&default) {
        layouts.push(default);
    }
    for w in [2u32, 3, 4] {
        if cores / w >= 2 {
            layouts.push((w, cores / w));
        }
    }
    eprintln!(
        "Benchmarking {} setups, twice each, on the first {audio_s:.0} s ({cores} threads). Model loading isn't counted.",
        layouts.len()
    );
    // The second round runs in reverse, so a computer that slows down as it warms up
    // doesn't favour whichever setup went first.
    let order = (0..layouts.len()).chain((0..layouts.len()).rev());
    let mut taken = vec![0.0f64; layouts.len()];
    let mut first_words: Option<usize> = None;
    for i in order {
        let (w, t) = layouts[i];
        let (segs, took) = transcribe::transcribe_parallel_timed(
            &dir,
            &samples,
            w as usize,
            t as i32,
            &export::NoProgress,
        )?;
        let secs_taken = took.as_secs_f64();
        taken[i] += secs_taken;
        let words: usize = segs.iter().map(|s| s.text.split_whitespace().count()).sum();
        let first = *first_words.get_or_insert(words);
        let check = if words == first {
            String::new()
        } else {
            format!(", {words} words vs {first}")
        };
        println!(
            "{w} worker(s) x {t} threads   {:>5.1}x real time  ({secs_taken:.1} s{check})",
            audio_s / secs_taken.max(0.001)
        );
    }
    let results: Vec<((u32, u32), f64)> = layouts
        .iter()
        .zip(&taken)
        .map(|(&l, &s)| (l, 2.0 * audio_s / s.max(0.001)))
        .collect();
    println!("Average of both runs:");
    for ((w, t), speed) in &results {
        println!("{w} worker(s) x {t} threads   {speed:>5.1}x real time");
    }
    let best = pick_layout(&results);
    if let Some(helper) = transcribe::ane_helper() {
        let t0 = std::time::Instant::now();
        match transcribe::transcribe_ane(&helper, &samples, &export::NoProgress) {
            Ok(segs) => {
                let secs_taken = t0.elapsed().as_secs_f64();
                let words: usize = segs.iter().map(|s| s.text.split_whitespace().count()).sum();
                println!(
                    "Neural Engine            {:>5.1}x real time  ({secs_taken:.1} s incl. loading, {words} words)",
                    audio_s / secs_taken.max(0.001)
                );
                println!("(Run it twice: the first run also downloads and prepares the model.)");
            }
            Err(e) => println!("Neural Engine            failed: {e:#}"),
        }
    }
    if let Some(((w, t), speed)) = best {
        settings.parallel = Some((w, t));
        settings.save()?;
        println!(
            "Saved {w} x {t} for the app's CPU engine: about {} for an hour of audio.",
            fmt_time((3_600_000.0 / speed) as u64 / 1000 * 1000)
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_fewer_workers_when_close() {
        let r = [((1, 8), 6.5), ((2, 4), 8.1), ((3, 2), 7.4), ((4, 2), 8.2)];
        assert_eq!(pick_layout(&r), Some(((2, 4), 8.1)));
        let r = [((1, 8), 6.0), ((2, 4), 7.0), ((4, 2), 9.0)];
        assert_eq!(pick_layout(&r), Some(((4, 2), 9.0)));
        assert_eq!(pick_layout(&[]), None);
    }
}
