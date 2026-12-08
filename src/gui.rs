//! The desktop window.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use eframe::egui::{
    self, Align, Align2, Color32, CornerRadius, FontId, Key, KeyboardShortcut, Layout, Margin,
    Modifiers, Pos2, Rect, RichText, Sense, Stroke, StrokeKind, TextEdit, TextureHandle, Vec2,
};

use chaptercast::export::{self, Progress};
use chaptercast::markers;
use chaptercast::model::{Channels, Chapter, Project, fmt_time, parse_time};
use chaptercast::transcribe::{self, Appearance, Settings, Suggestion, Transcript};

// ---------------------------------------------------------------- colours
//
// Two palettes, picked by the Appearance setting (Dark, Light, or follow the system).

static LIGHT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn light() -> bool {
    LIGHT.load(Ordering::Relaxed)
}
fn pick(dark: Color32, light_c: Color32) -> Color32 {
    if light() { light_c } else { dark }
}
fn accent() -> Color32 {
    pick(
        Color32::from_rgb(0xF2, 0xA5, 0x41),
        Color32::from_rgb(0xE0, 0x8A, 0x1E),
    )
}
/// Text on accent-coloured buttons and tags.
fn on_accent() -> Color32 {
    Color32::from_rgb(0x1A, 0x17, 0x14)
}
fn bg() -> Color32 {
    pick(
        Color32::from_rgb(0x17, 0x16, 0x14),
        Color32::from_rgb(0xF3, 0xF0, 0xEA),
    )
}
fn panel() -> Color32 {
    pick(
        Color32::from_rgb(0x1F, 0x1D, 0x1A),
        Color32::from_rgb(0xE9, 0xE5, 0xDD),
    )
}
fn row() -> Color32 {
    pick(
        Color32::from_rgb(0x26, 0x24, 0x20),
        Color32::from_rgb(0xFB, 0xFA, 0xF7),
    )
}
fn row_sel() -> Color32 {
    pick(
        Color32::from_rgb(0x33, 0x2C, 0x22),
        Color32::from_rgb(0xFB, 0xEC, 0xD6),
    )
}
fn muted() -> Color32 {
    pick(
        Color32::from_rgb(0x9A, 0x93, 0x88),
        Color32::from_rgb(0x6E, 0x68, 0x5F),
    )
}
fn warn() -> Color32 {
    pick(
        Color32::from_rgb(0xE8, 0xB9, 0x5A),
        Color32::from_rgb(0xA0, 0x62, 0x00),
    )
}
fn err() -> Color32 {
    pick(
        Color32::from_rgb(0xE5, 0x6B, 0x5D),
        Color32::from_rgb(0xB8, 0x32, 0x27),
    )
}
fn ok() -> Color32 {
    pick(
        Color32::from_rgb(0x8F, 0xC9, 0x7A),
        Color32::from_rgb(0x2F, 0x7D, 0x24),
    )
}
fn fg() -> Color32 {
    pick(
        Color32::from_rgb(0xE8, 0xE3, 0xDA),
        Color32::from_rgb(0x2A, 0x26, 0x21),
    )
}

const AUDIO_EXTS: &[&str] = &[
    "wav", "wave", "bwf", "aif", "aiff", "aifc", "flac", "mp3", "m4a", "aac", "ogg", "opus",
];
const MARKER_EXTS: &[&str] = &["txt", "csv", "tsv", "lbl", "cue", "scraft", "scraftz"];

pub fn run(files: Vec<PathBuf>) -> eframe::Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Chaptercast")
            .with_app_id("chaptercast")
            .with_icon(
                eframe::icon_data::from_png_bytes(include_bytes!("../assets/chaptercast-256.png"))
                    .unwrap_or_default(),
            )
            .with_inner_size([1440.0, 880.0])
            .with_min_inner_size([1000.0, 560.0])
            .with_drag_and_drop(true),
        ..Default::default()
    };
    eframe::run_native(
        "Chaptercast",
        options,
        Box::new(move |cc| {
            style(&cc.egui_ctx);
            apply_theme(&cc.egui_ctx, false);
            let mut app = App::default();
            app.settings = Settings::load();
            app.egui_ctx = cc.egui_ctx.clone();
            app.triggers_text = app.settings.trigger_phrases.join("\n");
            app.new_episode(false);
            for f in files {
                app.open_any(&cc.egui_ctx, &f, None);
            }
            Ok(Box::new(app))
        }),
    )
}

/// Set the palette and egui's widgets to light or dark.
fn apply_theme(ctx: &egui::Context, light_mode: bool) {
    LIGHT.store(light_mode, Ordering::Relaxed);
    let mut v = if light_mode {
        egui::Visuals::light()
    } else {
        egui::Visuals::dark()
    };
    v.panel_fill = panel();
    v.window_fill = panel();
    v.extreme_bg_color = pick(Color32::from_rgb(0x12, 0x11, 0x10), Color32::WHITE);
    v.faint_bg_color = row();
    v.selection.bg_fill = accent().linear_multiply(0.45);
    // Selected text sits on the accent tint: keep it readable in both themes.
    v.selection.stroke = Stroke::new(1.0, if light_mode { fg() } else { accent() });
    v.hyperlink_color = accent();
    v.widgets.hovered.bg_stroke = Stroke::new(1.0, accent().linear_multiply(0.6));
    v.widgets.active.bg_stroke = Stroke::new(1.0, accent());
    v.widgets.noninteractive.fg_stroke = Stroke::new(1.0, fg());
    v.window_corner_radius = CornerRadius::same(8);
    let theme = if light_mode {
        egui::Theme::Light
    } else {
        egui::Theme::Dark
    };
    ctx.set_theme(if light_mode {
        egui::ThemePreference::Light
    } else {
        egui::ThemePreference::Dark
    });
    ctx.set_visuals_of(theme, v);
}

/// Spacing and text sizes, the same in both themes.
fn style(ctx: &egui::Context) {
    ctx.all_styles_mut(|s| {
        s.spacing.item_spacing = Vec2::new(8.0, 7.0);
        s.spacing.button_padding = Vec2::new(10.0, 5.0);
        s.spacing.interact_size.y = 26.0;
        for (ts, size) in [
            (egui::TextStyle::Body, 14.5),
            (egui::TextStyle::Button, 14.5),
            (egui::TextStyle::Small, 12.0),
            (egui::TextStyle::Heading, 19.0),
            (egui::TextStyle::Monospace, 14.0),
        ] {
            if let Some(f) = s.text_styles.get_mut(&ts) {
                f.size = size;
            }
        }
    });
}

struct JobState<T> {
    stage: String,
    fraction: f32,
    done: Option<Result<T, String>>,
}

struct Job<T> {
    state: Arc<Mutex<JobState<T>>>,
    cancel: Arc<AtomicBool>,
    /// Set by the worker thread when it has stopped, whether or not the result was taken.
    finished: Arc<AtomicBool>,
}

impl<T: Send + 'static> Job<T> {
    /// Run `work` on a background thread, reporting progress into the job.
    fn spawn(
        ctx: &egui::Context,
        stage: &str,
        work: impl FnOnce(&GuiProgress<T>) -> anyhow::Result<T> + Send + 'static,
    ) -> Self {
        let state = Arc::new(Mutex::new(JobState {
            stage: stage.into(),
            fraction: 0.0,
            done: None,
        }));
        let cancel = Arc::new(AtomicBool::new(false));
        let progress = GuiProgress {
            state: state.clone(),
            cancel: cancel.clone(),
            ctx: ctx.clone(),
        };
        let finished = Arc::new(AtomicBool::new(false));
        let fin = finished.clone();
        std::thread::spawn(move || {
            let r = work(&progress).map_err(|e| format!("{e:#}"));
            progress.state.lock().unwrap().done = Some(r);
            fin.store(true, Ordering::Relaxed);
            progress.ctx.request_repaint();
        });
        Job {
            state,
            cancel,
            finished,
        }
    }
    fn take_done(&self) -> Option<Result<T, String>> {
        self.state.lock().unwrap().done.take()
    }
    fn status(&self) -> (String, f32) {
        let s = self.state.lock().unwrap();
        (s.stage.clone(), s.fraction)
    }
}

struct GuiProgress<T> {
    state: Arc<Mutex<JobState<T>>>,
    cancel: Arc<AtomicBool>,
    ctx: egui::Context,
}

enum TranscribeDone {
    Transcript(Transcript),
    ModelReady,
}

/// A trigger-phrase hit offered as a chapter.
struct Offer {
    s: Suggestion,
    take: bool,
    title: String,
}

impl<T: Send> Progress for GuiProgress<T> {
    fn stage(&self, label: &str) {
        let mut s = self.state.lock().unwrap();
        s.stage = label.to_string();
        s.fraction = 0.0;
        self.ctx.request_repaint();
    }
    fn fraction(&self, f: f32) {
        self.state.lock().unwrap().fraction = f;
        self.ctx.request_repaint();
    }
    fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }
}

#[derive(Default)]
struct App {
    project: Project,
    project_path: Option<PathBuf>,
    duration_ms: Option<u64>,
    /// Text being edited in each chapter's time box.
    time_text: Vec<String>,
    selected: Option<usize>,
    thumbs: HashMap<PathBuf, Option<TextureHandle>>,
    job: Option<Job<(PathBuf, u64)>>,
    // Transcription
    settings: Settings,
    transcript: Option<Transcript>,
    tjob: Option<Job<TranscribeDone>>,
    search: String,
    triggers_text: String,
    show_triggers: bool,
    offers: Vec<Offer>,
    /// Scroll the transcript to this time on the next frame.
    scroll_to_ms: Option<u64>,
    message: Option<(Color32, String)>,
    reencode_mp3: bool,
    dirty: bool,
    title_shown: String,
    ffmpeg_problem: Option<Option<String>>,
    /// Screen rects of chapter rows and the cover, for dropping images onto them.
    row_rects: Vec<Rect>,
    cover_rect: Option<Rect>,
    /// A file dialog that's open, and what its answer is for.
    pending: Option<(Pick, std::sync::mpsc::Receiver<Option<PathBuf>>)>,
    egui_ctx: egui::Context,
    /// The MP3 being encoded in the background, keyed by audio + MP3 settings.
    bg: Option<(String, Job<PathBuf>)>,
    /// What the background encode was last started for, to notice changes.
    bg_inputs: Option<(Option<PathBuf>, chaptercast::model::ExportSettings, bool)>,
    /// The last exported MP3: path, size in bytes, duration in ms.
    last_export_info: Option<(PathBuf, u64, u64)>,
    /// Which host-info item was just copied, and when (for the "Copied" flash).
    copied: Option<(usize, f64)>,
    /// "New" was clicked with unsaved changes; a second click before this time discards them.
    confirm_new_until: Option<f64>,
    /// Audio playing from a point, to check where a chapter starts.
    player: Option<Player>,
    /// Transcript sentence last scrolled to while following playback.
    following: Option<usize>,
    /// Trigger phrases that weren't found at all on the last Find chapters.
    missing: Vec<String>,
    theme_applied: bool,
    /// Where an image being dragged over the window would go.
    drop_hint: Option<DropTarget>,
}

impl App {
    fn info(&mut self, s: impl Into<String>) {
        self.message = Some((muted(), s.into()));
    }
    fn error(&mut self, s: impl Into<String>) {
        self.message = Some((err(), s.into()));
    }

    fn sync_times(&mut self) {
        self.time_text = self
            .project
            .chapters
            .iter()
            .map(|c| fmt_time(c.start_ms))
            .collect();
    }

    /// Replace the chapters, giving any without art the artwork their segment had last time.
    /// Returns how many got art that way.
    fn set_chapters(&mut self, chapters: Vec<Chapter>) -> usize {
        self.project.chapters = chapters;
        let n = self
            .settings
            .remembered
            .fill_art(&mut self.project.chapters);
        self.project.sort_chapters();
        self.selected = None;
        self.sync_times();
        self.dirty = true;
        n
    }

    fn art_note(n: usize) -> String {
        match n {
            0 => String::new(),
            1 => " · art for 1 chapter from earlier episodes".into(),
            n => format!(" · art for {n} chapters from earlier episodes"),
        }
    }

    /// Start a new episode with the podcast's usual details filled in.
    fn new_episode(&mut self, announce: bool) {
        let (p, filled) = self.settings.remembered.new_project();
        self.project = p;
        self.project_path = None;
        self.transcript = None;
        self.offers.clear();
        self.selected = None;
        self.last_export_info = None;
        self.sync_times();
        self.dirty = false;
        self.confirm_new_until = None;
        if announce || !filled.is_empty() {
            let msg = if filled.is_empty() {
                "New episode.".to_string()
            } else {
                format!(
                    "New episode: {} carried over from last time.",
                    join_list(&filled)
                )
            };
            self.info(msg);
        }
    }

    /// Note this episode's details for next time.
    fn remember(&mut self) {
        self.settings.remembered.learn(&self.project);
        let _ = self.settings.save();
    }

    // ------------------------------------------------------------ opening things

    /// Route a dropped or command-line file to the right place.
    fn open_any(&mut self, ctx: &egui::Context, path: &Path, drop_pos: Option<Pos2>) {
        if path.is_dir() {
            self.art_from_dir(path);
            return;
        }
        let ext = markers::ext_of(path);
        if ext == "json" {
            self.open_project(path);
        } else if markers::is_image(path) {
            match self.image_drop_target(drop_pos) {
                DropTarget::Cover => {
                    self.project.episode.cover = Some(path.to_path_buf());
                    self.info("Cover art set.");
                }
                DropTarget::Chapter(i) => {
                    if let Some(c) = self.project.chapters.get_mut(i) {
                        c.image = Some(path.to_path_buf());
                        self.selected = Some(i);
                        let title = c.title.clone();
                        self.info(format!("Art set for chapter {}: {title}", i + 1));
                    }
                }
            }
            self.dirty = true;
        } else if AUDIO_EXTS.contains(&ext.as_str()) {
            self.set_audio(path);
        } else if MARKER_EXTS.contains(&ext.as_str()) || ext.is_empty() {
            self.import_markers(path);
        } else {
            self.error(format!("Don't know what to do with {}", file_name(path)));
        }
        ctx.request_repaint();
    }

    fn set_audio(&mut self, path: &Path) {
        // A fresh episode can take its details from the file name (myshow_ep_250 → episode 250).
        let fresh = self.project_path.is_none()
            && self.project.chapters.is_empty()
            && self.project.episode.title.trim().is_empty();
        let from_name = if fresh {
            self.settings
                .remembered
                .apply_audio_name(&mut self.project, path)
        } else {
            None
        };
        self.project.audio = Some(path.to_path_buf());
        self.dirty = true;
        self.transcript = transcribe::cached(path);
        self.offers.clear();
        self.missing.clear();
        self.duration_ms = export::probe_duration(path).ok();
        let mut note = format!("Audio: {}", file_name(path));
        if let Some(f) = from_name {
            note.push_str(&format!(" · from the file name: {f}"));
        }
        if markers::audio_may_hold_markers(path) && self.project.chapters.is_empty() {
            match markers::import(path) {
                Ok(mut ch) => {
                    let n = ch.len();
                    if markers::ext_of(path) == "mp3" {
                        let dir = std::env::temp_dir().join("chaptercast-art").join(
                            path.file_stem()
                                .and_then(|s| s.to_str())
                                .unwrap_or("episode"),
                        );
                        if let Ok(art) = markers::extract_mp3_chapter_art(path, &dir) {
                            for (c, a) in ch.iter_mut().zip(art) {
                                c.image = a;
                            }
                        }
                        self.reencode_mp3 = false;
                    }
                    let filled = self.set_chapters(ch);
                    note.push_str(&format!(
                        " · {n} markers found in it{}",
                        Self::art_note(filled)
                    ));
                }
                Err(_) if self.transcript.is_some() => {
                    note.push_str(" · transcript ready: use Find chapters, or click a line")
                }
                Err(_) if self.settings.auto_transcribe && self.model_ready() => {
                    note.push_str(" · transcribing in the background to find chapters")
                }
                Err(_) => note.push_str(
                    " · no markers inside; import a marker file, or transcribe it to find chapters",
                ),
            }
        }
        self.info(note);
        // Start transcribing straight away, like the background encode, so suggestions are
        // waiting by the time you get to them.
        if self.settings.auto_transcribe
            && self.transcript.is_none()
            && self.tjob.is_none()
            && self.model_ready()
        {
            let ctx = self.egui_ctx.clone();
            self.start_transcribe(&ctx);
        }
    }

    fn import_markers(&mut self, path: &Path) {
        match markers::import(path) {
            Ok(ch) => {
                let n = ch.len();
                // Keep art already assigned to chapters at the same times.
                let old = std::mem::take(&mut self.project.chapters);
                let mut ch = ch;
                for c in &mut ch {
                    if c.image.is_none() {
                        c.image = old
                            .iter()
                            .find(|o| o.start_ms == c.start_ms)
                            .and_then(|o| o.image.clone());
                    }
                    if let Some(img) = &c.image
                        && img.is_relative()
                    {
                        c.image = Some(path.parent().unwrap_or(Path::new(".")).join(img));
                    }
                }
                let filled = self.set_chapters(ch);
                self.info(format!(
                    "Imported {n} chapters from {}{}",
                    file_name(path),
                    Self::art_note(filled)
                ));
            }
            Err(e) => self.error(format!("{e:#}")),
        }
    }

    fn art_from_dir(&mut self, dir: &Path) {
        match markers::assign_art_from_dir(&mut self.project.chapters, dir) {
            Ok(n) => {
                self.dirty = true;
                self.info(format!(
                    "Matched art for {n} of {} chapters (by number, e.g. 01.jpg, or by title).",
                    self.project.chapters.len()
                ))
            }
            Err(e) => self.error(format!("{e:#}")),
        }
    }

    fn open_project(&mut self, path: &Path) {
        match Project::load(path) {
            Ok(p) => {
                self.duration_ms = p
                    .audio
                    .as_deref()
                    .and_then(|a| export::probe_duration(a).ok());
                self.transcript = p.audio.as_deref().and_then(transcribe::cached);
                self.offers.clear();
                self.last_export_info = p.last_export.as_deref().and_then(|m| {
                    let bytes = std::fs::metadata(m).ok()?.len();
                    Some((m.to_path_buf(), bytes, export::probe_duration(m).ok()?))
                });
                self.project = p;
                self.project_path = Some(path.to_path_buf());
                // An earlier episode you open is as good a source as one you save.
                self.remember();
                self.selected = None;
                self.sync_times();
                self.dirty = false;
                self.info(format!("Opened {}", file_name(path)));
            }
            Err(e) => self.error(format!("{e:#}")),
        }
    }

    fn save_project(&mut self, save_as: bool) {
        match (&self.project_path, save_as) {
            (Some(p), false) => {
                let p = p.clone();
                self.save_project_to(p);
            }
            _ => {
                let mut d = rfd::AsyncFileDialog::new()
                    .add_filter("Chaptercast project", &["json"])
                    .set_file_name(format!("{}.chaptercast.json", self.base_name()));
                if let Some(dir) = self.default_dir() {
                    d = d.set_directory(dir);
                }
                self.ask(Pick::SaveProject, d, DialogKind::Save);
            }
        }
    }

    fn save_project_to(&mut self, path: PathBuf) {
        match self.project.save(&path) {
            Ok(()) => {
                self.project_path = Some(path.clone());
                self.dirty = false;
                self.remember();
                self.info(format!("Saved {}", file_name(&path)));
            }
            Err(e) => self.error(format!("{e:#}")),
        }
    }

    /// A default file name: the audio's own name (the episode title is for listeners, and is
    /// often long or punctuated).
    fn base_name(&self) -> String {
        let from = self
            .project
            .audio
            .as_deref()
            .and_then(|a| a.file_stem())
            .and_then(|s| s.to_str())
            .unwrap_or("episode");
        sanitise(from)
    }

    /// The default MP3 name: the pattern of the last export with this episode's number swapped
    /// in ("myshow_ep_249" last time → "myshow_ep_250"), else the audio's name.
    fn export_name(&self) -> String {
        match (
            &self.settings.export_name,
            self.project.episode.episode_number,
        ) {
            (Some(t), Some(n)) if t.contains("{episode}") => {
                sanitise(&t.replace("{episode}", &n.to_string()))
            }
            _ => self.base_name(),
        }
    }

    fn default_dir(&self) -> Option<PathBuf> {
        self.project_path
            .as_deref()
            .or(self.project.audio.as_deref())
            .and_then(Path::parent)
            .map(Path::to_path_buf)
    }

    // ------------------------------------------------------------ export

    fn start_export(&mut self, _ctx: &egui::Context) {
        if self.job.is_some() {
            return;
        }
        if self.project.audio.is_none() {
            self.error("Choose an audio file first.");
            return;
        }
        if let Some(Some(problem)) = &self.ffmpeg_problem {
            let p = problem.clone();
            self.error(p);
            return;
        }
        let mut d = rfd::AsyncFileDialog::new()
            .add_filter("MP3 audio", &["mp3"])
            .set_file_name(format!("{}.mp3", self.export_name()));
        if let Some(dir) = self.default_dir() {
            d = d.set_directory(dir);
        }
        self.ask(Pick::Export, d, DialogKind::Save);
    }

    fn export_to(&mut self, mut out: PathBuf) {
        let ctx = self.egui_ctx.clone();
        let ctx = &ctx;
        if out.extension().is_none() {
            out.set_extension("mp3");
        }
        self.project.sort_chapters();
        self.sync_times();
        let project = self.project.clone();
        let reencode = self.reencode_mp3;
        // If the background encode for these exact settings is still running, wait for it
        // rather than encoding the same audio twice.
        let wait = self.bg.as_ref().and_then(|(key, job)| {
            let current = project
                .audio
                .as_deref()
                .map(|a| export::encode_key(a, &project.settings));
            (current.as_deref() == Some(key.as_str()))
                .then(|| (job.state.clone(), job.finished.clone()))
        });
        self.job = Some(Job::spawn(ctx, "Starting", move |p| {
            if let Some((state, finished)) = wait {
                p.stage("Finishing the background encode");
                while !finished.load(Ordering::Relaxed) {
                    if p.cancelled() {
                        anyhow::bail!("Export cancelled");
                    }
                    let f = state.lock().unwrap().fraction;
                    p.fraction(f);
                    std::thread::sleep(std::time::Duration::from_millis(200));
                }
            }
            export::export(&project, &out, reencode, p).map(|d| (out, d))
        }));
        self.message = None;
    }

    fn poll_job(&mut self) {
        let done = self.job.as_ref().and_then(|j| j.take_done());
        if let Some(r) = done {
            self.job = None;
            match r {
                Ok((path, ms)) => {
                    self.project.last_export = Some(path.clone());
                    self.remember();
                    self.last_export_info = Some((
                        path.clone(),
                        std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0),
                        ms,
                    ));
                    self.dirty = true;
                    // Remember the naming pattern for next time.
                    if let (Some(stem), Some(n)) = (
                        path.file_stem().and_then(|s| s.to_str()),
                        self.project.episode.episode_number,
                    ) {
                        let n = n.to_string();
                        if stem.contains(&n) {
                            self.settings.export_name = Some(stem.replacen(&n, "{episode}", 1));
                            let _ = self.settings.save();
                        }
                    }
                    let size = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
                    if self.project.settings.save_transcript
                        && let Some(t) = &self.transcript
                        && let Err(e) = t.write(&path.with_extension("srt"))
                    {
                        self.error(format!("Exported, but couldn't save the transcript: {e:#}"));
                        return;
                    }
                    self.message = Some((
                        ok(),
                        format!(
                            "Exported {} · {} · {:.1} MB · {} chapters",
                            file_name(&path),
                            fmt_time(ms / 1000 * 1000),
                            size as f64 / 1_048_576.0,
                            self.project.chapters.len()
                        ),
                    ));
                }
                Err(e) => self.error(e),
            }
        }
    }

    // ------------------------------------------------------------ thumbnails

    fn thumb(&mut self, ctx: &egui::Context, path: &Path) -> Option<TextureHandle> {
        if let Some(t) = self.thumbs.get(path) {
            return t.clone();
        }
        let tex = image::open(path).ok().map(|img| {
            let img = img.thumbnail(256, 256).into_rgba8();
            let size = [img.width() as usize, img.height() as usize];
            ctx.load_texture(
                path.display().to_string(),
                egui::ColorImage::from_rgba_unmultiplied(size, img.as_raw()),
                egui::TextureOptions::LINEAR,
            )
        });
        self.thumbs.insert(path.to_path_buf(), tex.clone());
        tex
    }

    /// An art well: the image if there is one, otherwise a dashed "+" box. Returns the response.
    fn art_well(
        &mut self,
        ui: &mut egui::Ui,
        path: Option<PathBuf>,
        size: f32,
        hint: &str,
    ) -> egui::Response {
        let (rect, resp) = ui.allocate_exact_size(Vec2::splat(size), Sense::click());
        let radius = CornerRadius::same(if size > 100.0 { 8 } else { 5 });
        let p = ui.painter_at(rect);
        let tex = path.as_deref().and_then(|pp| self.thumb(ui.ctx(), pp));
        match (tex, path.is_some()) {
            (Some(t), _) => {
                // Cover-fit the square.
                let [w, h] = t.size().map(|v| v as f32);
                let s = (w.min(h)) / w.max(h);
                let uv = if w > h {
                    Rect::from_min_max(
                        Pos2::new((1.0 - s) / 2.0, 0.0),
                        Pos2::new((1.0 + s) / 2.0, 1.0),
                    )
                } else {
                    Rect::from_min_max(
                        Pos2::new(0.0, (1.0 - s) / 2.0),
                        Pos2::new(1.0, (1.0 + s) / 2.0),
                    )
                };
                p.add(
                    egui::epaint::RectShape::filled(rect, radius, Color32::WHITE)
                        .with_texture(t.id(), uv),
                );
            }
            (None, true) => {
                p.rect_filled(rect, radius, err().linear_multiply(0.25));
                p.text(
                    rect.center(),
                    Align2::CENTER_CENTER,
                    "missing",
                    FontId::proportional(11.0),
                    err(),
                );
            }
            (None, false) => {
                p.rect_filled(rect, radius, bg());
                p.rect_stroke(
                    rect,
                    radius,
                    Stroke::new(1.0, muted().linear_multiply(0.5)),
                    StrokeKind::Inside,
                );
                p.text(
                    rect.center(),
                    Align2::CENTER_CENTER,
                    hint,
                    FontId::proportional(if size > 100.0 { 13.0 } else { 18.0 }),
                    muted(),
                );
            }
        }
        if resp.hovered() {
            p.rect_stroke(rect, radius, Stroke::new(1.5, accent()), StrokeKind::Inside);
        }
        resp
    }

    // ------------------------------------------------------------ panels

    fn top_bar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.label(RichText::new("◉").color(accent()).size(20.0));
            ui.label(RichText::new("Chaptercast").strong().size(17.0));
            ui.add_space(14.0);
            if ui
                .button("New")
                .on_hover_text(format!("{}: a new episode, with the podcast's usual details filled in", shortcut("N")))
                .clicked()
            {
                self.ask_new_episode();
            }
            if ui.button("Open project…").on_hover_text(shortcut("O")).clicked() {
                self.open_project_dialog();
            }
            if ui.button("Save").on_hover_text(shortcut("S")).clicked() {
                self.save_project(false);
            }
            ui.separator();
            if ui.button("Audio…").on_hover_text("WAV/AIFF with markers, or FLAC, MP3, M4A…").clicked()
            {
                self.ask(Pick::Audio, rfd::AsyncFileDialog::new().add_filter("Audio", AUDIO_EXTS), DialogKind::Open);
            }
            if ui
                .button("Import markers…")
                .on_hover_text("WAV/AIFF markers, a SoundCraft session, Audacity labels, Reaper CSV, a timestamp list, or a chaptered MP3")
                .clicked()
            {
                let d = rfd::AsyncFileDialog::new()
                    .add_filter("Markers", &["wav", "aif", "aiff", "txt", "csv", "tsv", "mp3", "scraft", "scraftz"])
                    .add_filter("All files", &["*"]);
                self.ask(Pick::Markers, d, DialogKind::Open);
            }
            if ui
                .add_enabled(!self.project.chapters.is_empty(), egui::Button::new("Art from folder…"))
                .on_hover_text("Match images to chapters by number (01.jpg, 2.png…) or by title")
                .clicked()
                {
                self.ask(Pick::ArtFolder, rfd::AsyncFileDialog::new(), DialogKind::Folder);
            }

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let busy = self.job.is_some();
                let btn = egui::Button::new(RichText::new("Export MP3").strong().color(on_accent()))
                    .fill(if busy { muted() } else { accent() })
                    .min_size(Vec2::new(120.0, 30.0));
                if ui.add_enabled(!busy, btn).on_hover_text(shortcut("E")).clicked() {
                    let ctx = ui.ctx().clone();
                    self.start_export(&ctx);
                }
                ui.add_space(6.0);
                let before = self.settings.appearance;
                egui::ComboBox::from_id_salt("appearance")
                    .selected_text(before.label())
                    .width(80.0)
                    .show_ui(ui, |ui| {
                        for a in [Appearance::Dark, Appearance::Light, Appearance::System] {
                            ui.selectable_value(&mut self.settings.appearance, a, a.label());
                        }
                    })
                    .response
                    .on_hover_text("Appearance: dark, light, or follow the system");
                if self.settings.appearance != before {
                    let _ = self.settings.save();
                }
            });
        });
    }

    fn open_project_dialog(&mut self) {
        let d = rfd::AsyncFileDialog::new().add_filter("Chaptercast project", &["json"]);
        self.ask(Pick::OpenProject, d, DialogKind::Open);
    }

    fn episode_panel(&mut self, ui: &mut egui::Ui) {
        egui::ScrollArea::vertical().show(ui, |ui| {
            ui.add_space(4.0);
            ui.label(RichText::new("EPISODE").small().color(muted()));
            ui.add_space(2.0);
            ui.horizontal(|ui| {
                let cover = self.project.episode.cover.clone();
                let r = self.art_well(ui, cover.clone(), 132.0, "+ cover art");
                self.cover_rect = Some(r.rect);
                if r.clicked() {
                    self.ask(Pick::Cover, image_dialog(), DialogKind::Open);
                }
                let r = r.on_hover_text("Click or drop an image. Square, 1400–3000 px.");
                r.context_menu(|ui| {
                    if ui.button("Remove cover").clicked() {
                        self.project.episode.cover = None;
                        self.dirty = true;
                    }
                });
                ui.vertical(|ui| {
                    if let Some(a) = &self.project.audio {
                        ui.label(RichText::new(file_name(a)).strong());
                        if let Some(d) = self.duration_ms {
                            ui.label(RichText::new(fmt_time(d / 1000 * 1000)).color(muted()));
                        }
                    } else {
                        ui.label(RichText::new("No audio yet").color(muted()));
                    }
                    ui.label(
                        RichText::new(format!("{} chapters", self.project.chapters.len())).color(muted()),
                    );
                    if let Some(line) = self.bg_status() {
                        ui.label(RichText::new(line).small().color(muted()));
                    }
                });
            });
            ui.add_space(8.0);

            let ep = &mut self.project.episode;
            let mut changed = false;
            let w = ui.available_width();
            changed |= field(ui, "Podcast title", &mut ep.show, w);
            changed |= field(ui, "Episode title", &mut ep.title, w);
            changed |= field(ui, "Host / author", &mut ep.artist, w);
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.label(RichText::new("Episode #").small().color(muted()));
                    changed |= num_field(ui, &mut ep.episode_number, 70.0);
                });
                ui.vertical(|ui| {
                    ui.label(RichText::new("Season").small().color(muted()));
                    changed |= num_field(ui, &mut ep.season, 60.0);
                });
                ui.vertical(|ui| {
                    ui.label(RichText::new("Year").small().color(muted()));
                    changed |= num_field(ui, &mut ep.year, 70.0);
                });
            });
            changed |= field(ui, "Episode link", &mut ep.link, w);
            ui.label(RichText::new("Summary").small().color(muted()));
            changed |= ui
                .add(TextEdit::multiline(&mut ep.description).desired_rows(5).desired_width(w))
                .changed();
            self.dirty |= changed;

            ui.add_space(12.0);
            ui.label(RichText::new("MP3 SETTINGS").small().color(muted()));
            let s = &mut self.project.settings;
            let before = s.clone();
            egui::Grid::new("settings").num_columns(2).spacing([12.0, 8.0]).show(ui, |ui| {
                ui.label("Bitrate");
                egui::ComboBox::from_id_salt("bitrate").selected_text(format!("{} kbps", s.bitrate_kbps)).show_ui(
                    ui,
                    |ui| {
                        for b in [64, 96, 128, 160, 192, 256] {
                            ui.selectable_value(&mut s.bitrate_kbps, b, format!("{b} kbps"));
                        }
                    },
                );
                ui.end_row();
                ui.label("Channels");
                ui.horizontal(|ui| {
                    ui.selectable_value(&mut s.channels, Channels::Mono, "Mono");
                    ui.selectable_value(&mut s.channels, Channels::Stereo, "Stereo");
                });
                ui.end_row();
                ui.label("Sample rate");
                egui::ComboBox::from_id_salt("sr").selected_text(format!("{:.1} kHz", s.sample_rate as f32 / 1000.0)).show_ui(
                    ui,
                    |ui| {
                        ui.selectable_value(&mut s.sample_rate, 44_100, "44.1 kHz");
                        ui.selectable_value(&mut s.sample_rate, 48_000, "48 kHz");
                    },
                );
                ui.end_row();
                ui.label("Chapter art");
                egui::ComboBox::from_id_salt("art").selected_text(format!("max {} px", s.max_art_px)).show_ui(ui, |ui| {
                    for px in [600, 1000, 1400, 2048, 3000] {
                        ui.selectable_value(&mut s.max_art_px, px, format!("max {px} px"));
                    }
                });
                ui.end_row();
            });
            ui.add_enabled(
                self.transcript.is_some(),
                egui::Checkbox::new(&mut s.save_transcript, "Save transcript (.srt) beside the MP3"),
            )
            .on_hover_text("Podcast hosts and apps can show it as captions/transcript.")
            .on_disabled_hover_text("Transcribe the episode first.");
            ui.checkbox(&mut s.normalise, "Normalise loudness (−16 LUFS)")
                .on_hover_text("One-pass ffmpeg loudnorm. Skip it if you already master to a target.");
            let is_mp3 = self.project.audio.as_deref().is_some_and(|a| markers::ext_of(a) == "mp3");
            if is_mp3 {
                ui.checkbox(&mut self.reencode_mp3, "Re-encode the MP3")
                    .on_hover_text("Off: keep the existing audio untouched and only rewrite the chapters and tags.");
            }
            if *s != before {
                self.dirty = true;
            }
            ui.add_space(12.0);
            self.host_panel(ui);
        });
    }

    fn chapters_panel(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.heading("Chapters");
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.button("+ Add chapter").clicked() {
                    self.add_chapter();
                }
                if !self.project.chapters.is_empty() && ui.button("Clear").clicked() {
                    let _ = self.set_chapters(Vec::new());
                }
            });
        });
        ui.add_space(4.0);

        if self.project.chapters.is_empty() {
            self.row_rects.clear();
            empty_state(ui);
            return;
        }

        if self.time_text.len() != self.project.chapters.len() {
            self.sync_times();
        }
        let mut remove = None;
        let mut chapter_play: Option<u64> = None;
        let mut resort = false;
        let mut rects = Vec::with_capacity(self.project.chapters.len());
        let n = self.project.chapters.len();
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                for i in 0..n {
                    let selected = self.selected == Some(i);
                    let frame = egui::Frame::new()
                        .fill(if selected { row_sel() } else { row() })
                        .corner_radius(CornerRadius::same(6))
                        .stroke(if selected {
                            Stroke::new(1.0, accent().linear_multiply(0.7))
                        } else {
                            Stroke::NONE
                        })
                        .inner_margin(Margin::symmetric(8, 6));
                    let resp = frame.show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            let img = self.project.chapters[i].image.clone();
                            let art = self.art_well(ui, img.clone(), 56.0, "+");
                            let art = art.on_hover_text(match &img {
                                Some(p) => format!(
                                    "{}\nClick to change · right-click for more",
                                    p.display()
                                ),
                                None => "Click or drop an image for this chapter".into(),
                            });
                            if art.clicked() {
                                self.ask(Pick::ChapterArt(i), image_dialog(), DialogKind::Open);
                            }
                            art.context_menu(|ui| {
                                if ui.button("Remove art").clicked() {
                                    self.project.chapters[i].image = None;
                                    self.dirty = true;
                                }
                                if ui
                                    .add_enabled(
                                        img.is_some(),
                                        egui::Button::new("Use for following chapters without art"),
                                    )
                                    .clicked()
                                {
                                    for c in self.project.chapters[i + 1..].iter_mut() {
                                        if c.image.is_some() {
                                            break;
                                        }
                                        c.image = img.clone();
                                    }
                                    self.dirty = true;
                                }
                            });

                            ui.vertical(|ui| {
                                ui.horizontal(|ui| {
                                    ui.label(
                                        RichText::new(format!("{:>2}", i + 1))
                                            .monospace()
                                            .color(muted()),
                                    );
                                    let start = self.project.chapters[i].start_ms;
                                    let playing =
                                        self.player.as_ref().is_some_and(|p| p.from_ms == start);
                                    if play_button(ui, playing)
                                        .on_hover_text("Listen from this chapter's start")
                                        .clicked()
                                    {
                                        chapter_play = Some(start);
                                    }
                                    let t = ui.add(
                                        TextEdit::singleline(&mut self.time_text[i])
                                            .font(egui::TextStyle::Monospace)
                                            .desired_width(112.0)
                                            .align(Align2::RIGHT_CENTER),
                                    );
                                    if t.lost_focus() {
                                        match parse_time(&self.time_text[i]) {
                                            Some(ms) => {
                                                if ms != self.project.chapters[i].start_ms {
                                                    self.project.chapters[i].start_ms = ms;
                                                    self.dirty = true;
                                                    resort = true;
                                                }
                                                self.time_text[i] = fmt_time(ms);
                                            }
                                            None => {
                                                self.time_text[i] =
                                                    fmt_time(self.project.chapters[i].start_ms)
                                            }
                                        }
                                    }
                                    if t.gained_focus() {
                                        self.selected = Some(i);
                                    }
                                    let title = ui.add(
                                        TextEdit::singleline(&mut self.project.chapters[i].title)
                                            .hint_text("Chapter title")
                                            .desired_width(ui.available_width() - 40.0),
                                    );
                                    self.dirty |= title.changed();
                                    if title.lost_focus() {
                                        let ch =
                                            std::slice::from_mut(&mut self.project.chapters[i]);
                                        if self.settings.remembered.fill_art(ch) > 0 {
                                            let t = ch[0].title.trim().to_string();
                                            self.info(format!(
                                                "Art for \"{t}\" from earlier episodes."
                                            ));
                                        }
                                    }
                                    if title.gained_focus() {
                                        self.selected = Some(i);
                                    }
                                    if ui
                                        .add(
                                            egui::Button::new(
                                                RichText::new("×").size(18.0).color(muted()),
                                            )
                                            .frame(false),
                                        )
                                        .on_hover_text("Delete chapter")
                                        .clicked()
                                    {
                                        remove = Some(i);
                                    }
                                });
                                ui.horizontal(|ui| {
                                    ui.add_space(26.0);
                                    let next = self
                                        .project
                                        .chapters
                                        .get(i + 1)
                                        .map(|c| c.start_ms)
                                        .or(self.duration_ms);
                                    let len = next.map(|e| {
                                        e.saturating_sub(self.project.chapters[i].start_ms)
                                    });
                                    ui.add_sized(
                                        [112.0, 22.0],
                                        egui::Label::new(
                                            RichText::new(
                                                len.map(|l| {
                                                    format!("{} long", fmt_time(l / 1000 * 1000))
                                                })
                                                .unwrap_or_default(),
                                            )
                                            .small()
                                            .color(muted()),
                                        ),
                                    );
                                    let url = ui.add(
                                        TextEdit::singleline(&mut self.project.chapters[i].url)
                                            .hint_text("Link (optional)")
                                            .desired_width(ui.available_width() - 40.0),
                                    );
                                    self.dirty |= url.changed();
                                    if url.gained_focus() {
                                        self.selected = Some(i);
                                    }
                                });
                            });
                        });
                    });
                    // Select the row on any click inside it. Watching the pointer rather than
                    // adding a click-sensing area over the row keeps it from swallowing clicks
                    // meant for the delete button and art well inside.
                    let r = resp.response;
                    if r.contains_pointer() && ui.input(|inp| inp.pointer.primary_clicked()) {
                        self.selected = Some(i);
                        self.scroll_to_ms = Some(self.project.chapters[i].start_ms);
                    }
                    rects.push(r.rect.intersect(ui.clip_rect()));
                    ui.add_space(2.0);
                }
            });
        self.row_rects = rects;
        if let Some(ms) = chapter_play {
            self.toggle_play(ms);
        }
        if let Some(i) = remove {
            self.project.chapters.remove(i);
            self.time_text.remove(i);
            self.selected = None;
            self.dirty = true;
        }
        if resort {
            let sel = self.selected.map(|i| self.project.chapters[i].clone());
            self.project.sort_chapters();
            self.sync_times();
            self.selected = sel.and_then(|c| self.project.chapters.iter().position(|x| *x == c));
        }
    }

    fn add_chapter(&mut self) {
        let start = match self.selected.and_then(|i| self.project.chapters.get(i)) {
            Some(c) => {
                // Halfway to the next chapter (or the end).
                let i = self.selected.unwrap();
                let end = self
                    .project
                    .chapters
                    .get(i + 1)
                    .map(|n| n.start_ms)
                    .or(self.duration_ms);
                end.map(|e| c.start_ms + (e.saturating_sub(c.start_ms)) / 2 / 1000 * 1000)
                    .unwrap_or(c.start_ms + 60_000)
            }
            None => self
                .project
                .chapters
                .last()
                .map(|c| c.start_ms + 60_000)
                .unwrap_or(0),
        };
        let n = self.project.chapters.len() + 1;
        self.project.chapters.push(Chapter {
            start_ms: start,
            title: format!("Chapter {n}"),
            ..Default::default()
        });
        self.project.sort_chapters();
        self.sync_times();
        self.selected = self
            .project
            .chapters
            .iter()
            .position(|c| c.start_ms == start);
        self.dirty = true;
    }

    fn status_bar(&mut self, ui: &mut egui::Ui) {
        ui.add_space(4.0);
        if let Some(job) = &self.job {
            let (stage, frac) = {
                let s = job.state.lock().unwrap();
                (s.stage.clone(), s.fraction)
            };
            ui.horizontal(|ui| {
                ui.label(stage);
                ui.add(
                    egui::ProgressBar::new(frac)
                        .show_percentage()
                        .desired_width(ui.available_width() - 90.0)
                        .fill(accent()),
                );
                if ui.button("Cancel").clicked() {
                    job.cancel.store(true, Ordering::Relaxed);
                }
            });
        } else {
            let warnings = self.project.warnings(self.duration_ms);
            ui.horizontal_wrapped(|ui| {
                if let Some((c, m)) = &self.message {
                    ui.label(RichText::new(m).color(*c));
                } else if warnings.is_empty() && !self.project.chapters.is_empty() {
                    ui.label(RichText::new("Ready to export.").color(muted()));
                }
                if let Some(Some(p)) = &self.ffmpeg_problem {
                    ui.label(RichText::new(p).color(err()));
                }
            });
            let started = self.project.audio.is_some() || !self.project.chapters.is_empty();
            for w in warnings.iter().filter(|_| started).take(4) {
                ui.label(RichText::new(format!("• {w}")).small().color(warn()));
            }
        }
        ui.add_space(4.0);
    }
}

impl eframe::App for App {
    fn on_exit(&mut self) {
        // Stop any playback when the window closes.
        self.player = None;
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let want_light = match self.settings.appearance {
            Appearance::Dark => false,
            Appearance::Light => true,
            Appearance::System => ctx.system_theme() == Some(egui::Theme::Light),
        };
        if want_light != light() || !self.theme_applied {
            apply_theme(&ctx, want_light);
            self.theme_applied = true;
        }
        if self.ffmpeg_problem.is_none() {
            self.ffmpeg_problem = Some(export::ffmpeg_status().err().map(|e| e.to_string()));
        }
        self.poll_job();
        self.poll_tjob();
        self.poll_pick();
        if let Some(p) = &mut self.player {
            if p.finished() {
                self.player = None;
            } else {
                ctx.request_repaint_after(std::time::Duration::from_millis(200));
            }
        }
        self.update_background_encode();

        // Keyboard shortcuts.
        if ctx.input_mut(|i| i.consume_shortcut(&KeyboardShortcut::new(Modifiers::COMMAND, Key::N)))
        {
            self.ask_new_episode();
        }
        let (save, open, exp) = ctx.input_mut(|i| {
            (
                i.consume_shortcut(&KeyboardShortcut::new(Modifiers::COMMAND, Key::S)),
                i.consume_shortcut(&KeyboardShortcut::new(Modifiers::COMMAND, Key::O)),
                i.consume_shortcut(&KeyboardShortcut::new(Modifiers::COMMAND, Key::E)),
            )
        });
        if save {
            self.save_project(false);
        }
        if open {
            self.open_project_dialog();
        }
        if exp {
            self.start_export(&ctx);
        }

        // Dropped files go where they land.
        let (dropped, hovered) =
            ctx.input(|i| (i.raw.dropped_files.clone(), i.raw.hovered_files.clone()));
        let hovering = !hovered.is_empty();
        let pos = if hovering || !dropped.is_empty() {
            drag_pointer(&ctx)
        } else {
            None
        };
        let dragging_image = hovered
            .iter()
            .any(|h| h.path.as_deref().is_some_and(markers::is_image));
        self.drop_hint = if dragging_image {
            Some(self.image_drop_target(pos))
        } else {
            None
        };
        if hovering {
            // Keep polling the pointer while something is dragged over the window.
            ctx.request_repaint();
        }
        for f in dropped {
            let p = f.path().to_path_buf();
            self.open_any(&ctx, &p, pos);
        }

        let title = format!(
            "{}{} — Chaptercast",
            if self.dirty { "• " } else { "" },
            self.project_path
                .as_deref()
                .map(file_name)
                .unwrap_or_else(|| "Untitled".into())
        );
        if title != self.title_shown {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
            self.title_shown = title;
        }

        egui::Panel::top("top")
            .frame(
                egui::Frame::new()
                    .fill(bg())
                    .inner_margin(Margin::symmetric(14, 10)),
            )
            .show(ui, |ui| self.top_bar(ui));
        egui::Panel::bottom("status")
            .frame(
                egui::Frame::new()
                    .fill(bg())
                    .inner_margin(Margin::symmetric(14, 4)),
            )
            .show(ui, |ui| self.status_bar(ui));
        egui::Panel::left("episode")
            .default_size(330.0)
            .min_size(270.0)
            .resizable(true)
            .frame(
                egui::Frame::new()
                    .fill(panel())
                    .inner_margin(Margin::same(14)),
            )
            .show(ui, |ui| self.episode_panel(ui));
        egui::Panel::right("transcript")
            .default_size(440.0)
            .max_size((ui.available_width() * 0.45).max(320.0))
            .min_size(320.0)
            .resizable(true)
            .frame(
                egui::Frame::new()
                    .fill(panel())
                    .inner_margin(Margin::same(14)),
            )
            .show(ui, |ui| self.transcript_panel(ui));
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(bg()).inner_margin(Margin::same(14)))
            .show(ui, |ui| self.chapters_panel(ui));

        if let Some(target) = self.drop_hint {
            let rect = match target {
                DropTarget::Cover => self.cover_rect,
                DropTarget::Chapter(i) => self.row_rects.get(i).copied(),
            };
            let label = match target {
                DropTarget::Cover => "Cover art".to_string(),
                DropTarget::Chapter(i) => format!("Art for chapter {}", i + 1),
            };
            if let Some(r) = rect {
                let p = ctx.layer_painter(egui::LayerId::new(
                    egui::Order::Foreground,
                    egui::Id::unique("drop-target"),
                ));
                p.rect_filled(r, 6.0, accent().linear_multiply(0.12));
                p.rect_stroke(r, 6.0, Stroke::new(2.5, accent()), StrokeKind::Inside);
                let galley = p.layout_no_wrap(label, FontId::proportional(14.0), on_accent());
                let tag = Rect::from_min_size(
                    r.right_top() + Vec2::new(-galley.size().x - 22.0, 6.0),
                    galley.size() + Vec2::new(14.0, 6.0),
                );
                p.rect_filled(tag, 4.0, accent());
                p.galley(tag.min + Vec2::new(7.0, 3.0), galley, on_accent());
            }
        }
        if hovering {
            let screen = ctx.content_rect();
            let p = ctx.layer_painter(egui::LayerId::new(
                egui::Order::Foreground,
                egui::Id::unique("drop"),
            ));
            p.rect_stroke(
                screen.shrink(6.0),
                10.0,
                Stroke::new(2.0, accent()),
                StrokeKind::Inside,
            );
        }
    }
}

fn field(ui: &mut egui::Ui, label: &str, value: &mut String, w: f32) -> bool {
    ui.label(RichText::new(label).small().color(muted()));
    ui.add(TextEdit::singleline(value).desired_width(w))
        .changed()
}

fn num_field<T: std::str::FromStr + std::fmt::Display + Copy>(
    ui: &mut egui::Ui,
    v: &mut Option<T>,
    w: f32,
) -> bool {
    let id = ui.next_auto_id();
    let mut text: String = ui
        .data(|d| d.get_temp::<String>(id))
        .unwrap_or_else(|| v.map(|x| x.to_string()).unwrap_or_default());
    let r = ui.add(TextEdit::singleline(&mut text).desired_width(w));
    let mut changed = false;
    if r.changed() {
        let t = text.trim();
        let new = if t.is_empty() { None } else { t.parse().ok() };
        if t.is_empty() || new.is_some() {
            *v = new;
            changed = true;
        }
    }
    if r.has_focus() {
        ui.data_mut(|d| d.insert_temp(id, text));
    } else {
        ui.data_mut(|d| d.remove::<String>(id));
    }
    changed
}

fn empty_state(ui: &mut egui::Ui) {
    let rect = ui.available_rect_before_wrap().shrink(4.0);
    let p = ui.painter();
    p.rect_stroke(
        rect,
        10.0,
        Stroke::new(1.0, muted().linear_multiply(0.4)),
        StrokeKind::Inside,
    );
    let c = rect.center();
    p.text(
        c - Vec2::new(0.0, 46.0),
        Align2::CENTER_CENTER,
        "Drop your episode here",
        FontId::proportional(22.0),
        fg(),
    );
    for (k, line) in [
        "A WAV or AIFF bounced with markers (Logic, Reaper, Audition…)",
        "or audio plus an Audacity label file, Reaper marker CSV or timestamp list",
        "or a chaptered MP3 to re-edit",
        "Then drop images onto chapters, or a folder of 01.jpg, 02.jpg…",
    ]
    .iter()
    .enumerate()
    {
        p.text(
            c + Vec2::new(0.0, -8.0 + k as f32 * 24.0),
            Align2::CENTER_CENTER,
            line,
            FontId::proportional(14.5),
            if k == 3 { accent() } else { muted() },
        );
    }
    ui.allocate_rect(rect, Sense::hover());
}

fn image_dialog() -> rfd::AsyncFileDialog {
    rfd::AsyncFileDialog::new().add_filter("Images", &["jpg", "jpeg", "png"])
}

fn file_name(p: &Path) -> String {
    p.file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| p.display().to_string())
}

// ---------------------------------------------------------------- transcript

impl App {
    fn model_ready(&self) -> bool {
        transcribe::model_files(&self.settings.model_dir()).is_some()
    }

    fn start_download(&mut self, ctx: &egui::Context) {
        let dir = self.settings.model_dir();
        self.tjob = Some(Job::spawn(ctx, "Starting download", move |p| {
            transcribe::download_model(&dir, p).map(|_| TranscribeDone::ModelReady)
        }));
    }

    fn start_transcribe(&mut self, ctx: &egui::Context) {
        let Some(audio) = self.project.audio.clone() else {
            self.error("Choose an audio file first.");
            return;
        };
        let dir = self.settings.model_dir();
        let engine = self.settings.engine;
        self.offers.clear();
        self.tjob = Some(Job::spawn(ctx, "Starting", move |p| {
            transcribe::transcribe(&audio, &dir, engine, p).map(TranscribeDone::Transcript)
        }));
    }

    fn poll_tjob(&mut self) {
        let Some(done) = self.tjob.as_ref().and_then(|j| j.take_done()) else {
            return;
        };
        self.tjob = None;
        match done {
            Ok(TranscribeDone::ModelReady) => self.info("Transcription model installed."),
            Ok(TranscribeDone::Transcript(t)) => {
                self.info(format!(
                    "Transcribed {} in {:.0} s ({:.0}× real time).",
                    fmt_time(t.duration_ms / 1000 * 1000),
                    t.elapsed_ms as f64 / 1000.0,
                    t.duration_ms as f64 / t.elapsed_ms.max(1) as f64
                ));
                self.transcript = Some(t);
                self.find_offers();
            }
            Err(e) => self.error(e),
        }
    }

    fn save_triggers(&mut self) {
        let lines: Vec<String> = self
            .triggers_text
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .map(String::from)
            .collect();
        if lines != self.settings.trigger_phrases {
            self.settings.trigger_phrases = lines;
            if let Err(e) = self.settings.save() {
                self.error(format!("Couldn't save trigger phrases: {e:#}"));
            }
        }
    }

    fn find_offers(&mut self) {
        self.save_triggers();
        let Some(t) = &self.transcript else { return };
        self.offers =
            transcribe::find_triggers(t, &self.settings.trigger_phrases, &self.project.chapters)
                .into_iter()
                .map(|s| Offer {
                    take: s.first && !s.near_existing,
                    title: s.title.clone(),
                    s,
                })
                .collect();
        self.missing = self
            .settings
            .trigger_phrases
            .iter()
            .filter_map(|l| {
                let phrase = l.split('=').next().unwrap_or("").trim();
                (!phrase.is_empty() && !self.offers.iter().any(|o| o.s.phrase == phrase))
                    .then(|| phrase.to_string())
            })
            .collect();
        if self.offers.is_empty() {
            self.info("None of the trigger phrases were found in the transcript.");
        }
    }

    fn add_offers(&mut self) {
        let mut chapters = std::mem::take(&mut self.project.chapters);
        let taken: Vec<&Offer> = self.offers.iter().filter(|o| o.take).collect();
        let n = taken.len();
        for o in taken {
            chapters.push(Chapter {
                start_ms: o.s.start_ms,
                title: o.title.trim().to_string(),
                ..Default::default()
            });
        }
        // Chapters must cover the whole episode; without this the first one found would be
        // stretched back to 0:00 on export.
        if !chapters.iter().any(|c| c.start_ms < 1000) {
            chapters.push(Chapter {
                start_ms: 0,
                title: "Introduction".into(),
                ..Default::default()
            });
        }
        let filled = self.set_chapters(chapters);
        self.offers.clear();
        self.missing.clear();
        self.info(format!(
            "Added {n} chapters from the transcript{}.",
            Self::art_note(filled)
        ));
    }

    /// A chapter start for transcript sentence `i`: just before it, but not into the one before.
    fn start_for_segment(t: &Transcript, i: usize) -> u64 {
        let seg = &t.segments[i];
        let prev_end = i.checked_sub(1).map(|j| t.segments[j].end_ms).unwrap_or(0);
        seg.start_ms
            .saturating_sub(250)
            .max(prev_end.min(seg.start_ms))
    }

    fn add_chapter_at(&mut self, ms: u64, title: String) {
        let mut c = vec![Chapter {
            start_ms: ms,
            title,
            ..Default::default()
        }];
        self.settings.remembered.fill_art(&mut c);
        self.project.chapters.extend(c);
        self.project.sort_chapters();
        self.sync_times();
        self.selected = self.project.chapters.iter().position(|c| c.start_ms == ms);
        self.dirty = true;
    }

    fn transcript_panel(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        ui.horizontal(|ui| {
            ui.heading("Transcript");
            if transcribe::ane_helper().is_some() {
                let before = self.settings.engine;
                egui::ComboBox::from_id_salt("engine")
                    .selected_text(before.label())
                    .show_ui(ui, |ui| {
                        for e in [transcribe::Engine::CoreMl, transcribe::Engine::Cpu] {
                            ui.selectable_value(&mut self.settings.engine, e, e.label());
                        }
                    })
                    .response
                    .on_hover_text(
                        "Where transcription runs. Applies to the next Transcribe or Redo.",
                    );
                if self.settings.engine != before {
                    let _ = self.settings.save();
                }
            }
            if let Some(t) = &self.transcript {
                ui.label(RichText::new(format!("{} sentences", t.segments.len())).color(muted()));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui
                        .add_enabled(self.tjob.is_none(), egui::Button::new("Redo"))
                        .on_hover_text("Transcribe again")
                        .clicked()
                    {
                        self.start_transcribe(&ctx);
                    }
                    if ui
                        .button("Save…")
                        .on_hover_text("Save as .srt, .vtt or .txt")
                        .clicked()
                    {
                        let name = format!("{}.srt", self.base_name());
                        let mut d = rfd::AsyncFileDialog::new()
                            .add_filter("Subtitles (SRT)", &["srt"])
                            .add_filter("WebVTT", &["vtt"])
                            .add_filter("Text", &["txt"])
                            .set_file_name(name);
                        if let Some(dir) = self.default_dir() {
                            d = d.set_directory(dir);
                        }
                        self.ask(Pick::SaveTranscript, d, DialogKind::Save);
                    }
                });
            }
        });
        ui.add_space(4.0);

        // A job running: progress and nothing else.
        if let Some(job) = &self.tjob {
            let (stage, frac) = job.status();
            egui::Frame::new()
                .fill(row())
                .corner_radius(CornerRadius::same(6))
                .inner_margin(Margin::same(12))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(&stage);
                    ui.horizontal(|ui| {
                        let bar = egui::ProgressBar::new(frac)
                            .desired_width(ui.available_width() - 80.0)
                            .fill(accent());
                        ui.add(if frac > 0.0 {
                            bar.show_percentage()
                        } else {
                            bar.animate(true)
                        });
                        if ui.button("Cancel").clicked() {
                            job.cancel.store(true, Ordering::Relaxed);
                        }
                    });
                });
            return;
        }

        if !self.model_ready() {
            egui::Frame::new().fill(row()).corner_radius(CornerRadius::same(6)).inner_margin(Margin::same(14)).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(RichText::new("Find chapters by what was said").strong());
                ui.label(
                    RichText::new(
                        "Chaptercast can transcribe the episode on this computer with NVIDIA Parakeet, \
                         then find where you say things like \u{201c}news\u{201d} or \u{201c}follow up\u{201d}. \
                         Nothing is uploaded. The model is a one-off download of about 490 MB.",
                    )
                    .color(muted()),
                );
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if ui.add(egui::Button::new(RichText::new("Download model").color(on_accent())).fill(accent())).clicked() {
                        self.start_download(&ctx);
                    }
                    if ui.button("Use a model folder…").on_hover_text("If you already have sherpa-onnx's Parakeet TDT model unpacked somewhere").clicked()
                    {
                        self.ask(Pick::ModelFolder, rfd::AsyncFileDialog::new(), DialogKind::Folder);
                    }
                });
            });
            return;
        }

        let Some(t) = self.transcript.clone() else {
            egui::Frame::new().fill(row()).corner_radius(CornerRadius::same(6)).inner_margin(Margin::same(14)).show(ui, |ui| {
                ui.set_width(ui.available_width());
                if self.project.audio.is_none() {
                    ui.label(RichText::new("Add the episode audio, then transcribe it here to find chapters by what was said.").color(muted()));
                } else {
                    ui.label(RichText::new("Transcribe the episode to search it and find chapters from your trigger phrases.").color(muted()));
                    ui.add_space(6.0);
                    if ui.add(egui::Button::new(RichText::new("Transcribe").strong().color(on_accent())).fill(accent())).clicked() {
                        self.start_transcribe(&ctx);
                    }
                }
            });
            ui.add_space(8.0);
            self.triggers_editor(ui, false);
            return;
        };

        self.triggers_editor(ui, true);
        if !self.offers.is_empty() || !self.missing.is_empty() {
            self.offers_box(ui);
        }
        self.player_bar(ui);

        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.add(
                TextEdit::singleline(&mut self.search)
                    .hint_text("Search the transcript")
                    .desired_width(ui.available_width() - 30.0),
            );
            if !self.search.is_empty() && ui.add(egui::Button::new("×").frame(false)).clicked() {
                self.search.clear();
            }
        });
        let query = self.search.trim().to_string();
        ui.add_space(4.0);

        // Which chapter starts in each sentence, for the margin markers.
        let starts: Vec<Option<String>> = (0..t.segments.len())
            .map(|i| {
                let lo = if i == 0 {
                    0
                } else {
                    Self::start_for_segment(&t, i)
                };
                let hi = t
                    .segments
                    .get(i + 1)
                    .map(|_| Self::start_for_segment(&t, i + 1))
                    .unwrap_or(u64::MAX);
                let names: Vec<&str> = self
                    .project
                    .chapters
                    .iter()
                    .filter(|c| c.start_ms >= lo && c.start_ms < hi)
                    .map(|c| c.title.as_str())
                    .collect();
                (!names.is_empty()).then(|| names.join(" · "))
            })
            .collect();
        let scroll_target = self
            .scroll_to_ms
            .take()
            .and_then(|ms| t.segments.iter().rposition(|s| s.start_ms <= ms + 300));

        let mut add_at: Option<(u64, String)> = None;
        let mut move_selected_to: Option<u64> = None;
        let mut matches = 0;
        let mut play: Option<u64> = None;
        let mut stop_playing = false;
        let mut follow_to: Option<usize> = None;
        let playing_seg = self.player.as_ref().and_then(|p| {
            t.segments
                .iter()
                .rposition(|s| s.start_ms <= p.position_ms() + 250)
        });
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                for (i, seg) in t.segments.iter().enumerate() {
                    let Some(ranges) = transcribe::search_match(&seg.text, &query) else {
                        continue;
                    };
                    matches += 1;
                    if let Some(names) = &starts[i] {
                        ui.label(
                            RichText::new(format!("▸ {names}"))
                                .small()
                                .strong()
                                .color(accent()),
                        );
                    }
                    let at_play = Self::start_for_segment(&t, i);
                    let now_playing = playing_seg == Some(i);
                    let row = ui.horizontal_top(|ui| {
                        if play_button(ui, now_playing).on_hover_text(if now_playing { "Stop" } else { "Listen from here" }).clicked() {
                            if now_playing {
                                stop_playing = true;
                            } else {
                                play = Some(at_play);
                            }
                        }
                        let time = ui
                            .add(
                                egui::Label::new(
                                    RichText::new(format!(
                                        "{:>7}",
                                        fmt_time(seg.start_ms / 1000 * 1000)
                                    ))
                                    .monospace()
                                    .color(muted()),
                                )
                                .sense(Sense::click()),
                            )
                            .on_hover_text("Add a chapter here (or double-click the text; click the text to listen)");
                        let text = ui.add(
                            egui::Label::new(highlight(&seg.text, &ranges, ui.available_width()))
                                .wrap()
                                .sense(Sense::click()),
                        );
                        (time, text)
                    });
                    let (time, text) = row.inner;
                    let at = Self::start_for_segment(&t, i);
                    if time.clicked() || text.double_clicked() {
                        add_at = Some((at, first_words(&seg.text)));
                    } else if text.clicked() {
                        play = Some(at);
                    }
                    if now_playing {
                        ui.painter().rect_filled(row.response.rect.expand(2.0), 4.0, accent().linear_multiply(0.14));
                    }
                    let r = row.response.union(time.clone()).union(text.clone());
                    if r.hovered() {
                        ui.painter().rect_filled(
                            row.response.rect.expand(2.0),
                            4.0,
                            accent().linear_multiply(0.06),
                        );
                    }
                    text.context_menu(|ui| {
                        if ui.button("Add chapter here").clicked() {
                            add_at = Some((at, first_words(&seg.text)));
                        }
                        if let Some(sel) = self.selected.and_then(|j| self.project.chapters.get(j))
                            && ui
                                .button(format!("Move \u{201c}{}\u{201d} here", sel.title))
                                .clicked()
                        {
                            move_selected_to = Some(at);
                        }
                        if ui.button("Copy text").clicked() {
                            ui.ctx().copy_text(seg.text.clone());
                        }
                    });
                    if scroll_target == Some(i) || (now_playing && self.following != Some(i)) {
                        ui.scroll_to_rect(row.response.rect, Some(Align::Center));
                        if now_playing {
                            follow_to = Some(i);
                        }
                    }
                }
                if matches == 0 {
                    ui.label(RichText::new("No matches.").color(muted()));
                }
            });
        if let Some((ms, title)) = add_at {
            self.add_chapter_at(ms, title);
        }
        if follow_to.is_some() {
            self.following = follow_to;
        }
        if stop_playing {
            self.player = None;
        } else if let Some(ms) = play {
            self.toggle_play(ms);
        }
        if let (Some(ms), Some(i)) = (move_selected_to, self.selected) {
            self.project.chapters[i].start_ms = ms;
            let c = self.project.chapters[i].clone();
            self.project.sort_chapters();
            self.sync_times();
            self.selected = self.project.chapters.iter().position(|x| *x == c);
            self.dirty = true;
        }
    }

    fn triggers_editor(&mut self, ui: &mut egui::Ui, can_find: bool) {
        ui.horizontal(|ui| {
            let label = if self.show_triggers {
                "▾ Trigger phrases"
            } else {
                "▸ Trigger phrases"
            };
            if ui
                .add(egui::Button::new(RichText::new(label).strong()).frame(false))
                .clicked()
            {
                self.show_triggers = !self.show_triggers;
            }
            if !self.show_triggers {
                let n = self
                    .triggers_text
                    .lines()
                    .filter(|l| !l.trim().is_empty())
                    .count();
                ui.label(RichText::new(format!("{n}")).color(muted()));
            }
            if can_find {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui
                        .add(
                            egui::Button::new(RichText::new("Find chapters").color(on_accent()))
                                .fill(accent()),
                        )
                        .on_hover_text("Suggest a chapter wherever a trigger phrase is said")
                        .clicked()
                    {
                        self.find_offers();
                    }
                });
            }
        });
        if self.show_triggers {
            ui.label(
                RichText::new("One per line. Add \u{201c}= Title\u{201d} to name the chapter, e.g. \u{201c}that's all for this week = Wrap-up\u{201d}.")
                    .small()
                    .color(muted()),
            );
            let r = ui.add(
                TextEdit::multiline(&mut self.triggers_text)
                    .desired_rows(4)
                    .desired_width(f32::INFINITY),
            );
            if r.lost_focus() {
                self.save_triggers();
            }
            if ui
                .checkbox(
                    &mut self.settings.auto_transcribe,
                    "Transcribe as soon as audio is added",
                )
                .changed()
            {
                let _ = self.settings.save();
            }
        }
    }

    fn offers_box(&mut self, ui: &mut egui::Ui) {
        ui.add_space(6.0);
        egui::Frame::new()
            .fill(row_sel())
            .stroke(Stroke::new(1.0, accent().linear_multiply(0.5)))
            .corner_radius(CornerRadius::same(6))
            .inner_margin(Margin::same(10))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                let n = self.offers.iter().filter(|o| o.take).count();
                ui.horizontal(|ui| {
                    let heading = match self.offers.len() {
                        0 => "No places found".to_string(),
                        1 => "1 place found".to_string(),
                        n => format!("{n} places found"),
                    };
                    ui.label(RichText::new(heading).strong());
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui.button("Dismiss").clicked() {
                            self.offers.clear();
                            self.missing.clear();
                        }
                        if ui
                            .add_enabled(n > 0, egui::Button::new(RichText::new(format!("Add {n}")).color(on_accent())).fill(accent()))
                            .clicked()
                        {
                            self.add_offers();
                        }
                    });
                });
                ui.label(
                    RichText::new(
                        "The first time each phrase is said is ticked. \u{201c}Close\u{201d} rows contain most of a \
                         phrase that wasn't said exactly; the best one is ticked when it falls where that segment \
                         usually comes. Press play to listen before adding.",
                    )
                    .small()
                    .color(muted()),
                );
                let mut jump = None;
                let mut play = None;
                let playing_at = self.player.as_ref().map(|p| p.from_ms);
                egui::ScrollArea::vertical().max_height(260.0).id_salt("offers").show(ui, |ui| {
                    for o in &mut self.offers {
                        ui.horizontal(|ui| {
                            ui.checkbox(&mut o.take, "");
                            if play_button(ui, playing_at == Some(o.s.start_ms)).on_hover_text("Listen from here").clicked() {
                                play = Some(o.s.start_ms);
                            }
                            if ui
                                .add(egui::Label::new(RichText::new(format!("{:>7}", fmt_time(o.s.start_ms / 1000 * 1000))).monospace().color(muted())).sense(Sense::click()))
                                .on_hover_text("Show in transcript and listen")
                                .clicked()
                            {
                                jump = Some(o.s.start_ms);
                                play = Some(o.s.start_ms);
                            }
                            if o.s.close {
                                ui.label(RichText::new("close").small().color(warn()))
                                    .on_hover_text(format!("Contains part of \u{201c}{}\u{201d}", o.s.phrase));
                            }
                            ui.add(TextEdit::singleline(&mut o.title).desired_width(130.0));
                            let mut ctx_text = RichText::new(&o.s.context).small().color(muted());
                            if o.s.near_existing {
                                ctx_text = RichText::new(format!("(near a chapter) {}", o.s.context)).small().color(muted()).italics();
                            }
                            ui.add(egui::Label::new(ctx_text).truncate());
                        });
                    }
                });
                let mut search_for = None;
                for phrase in &self.missing {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(format!("Not found: {phrase}")).small().color(warn()));
                        if ui.small_button("Search").on_hover_text("Search the transcript with a looser pattern").clicked() {
                            search_for = Some(loose_query(phrase));
                        }
                    });
                }
                if let Some(q) = search_for {
                    self.search = q;
                }
                if jump.is_some() {
                    self.scroll_to_ms = jump;
                }
                if let Some(ms) = play {
                    self.toggle_play(ms);
                }
            });
    }
}

/// `text` with the byte `ranges` highlighted (from `transcribe::search_match`).
fn highlight(text: &str, ranges: &[(usize, usize)], width: f32) -> egui::text::LayoutJob {
    use egui::text::{LayoutJob, TextFormat};
    let base = TextFormat {
        font_id: FontId::proportional(14.5),
        color: fg(),
        ..Default::default()
    };
    let hl = TextFormat {
        background: accent().linear_multiply(0.45),
        color: fg(),
        ..base.clone()
    };
    let mut job = LayoutJob {
        wrap: egui::text::TextWrapping {
            max_width: width,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut at = 0;
    for &(s, e) in ranges {
        if s < at || e > text.len() || !text.is_char_boundary(s) || !text.is_char_boundary(e) {
            continue;
        }
        job.append(&text[at..s], 0.0, base.clone());
        job.append(&text[s..e], 0.0, hl.clone());
        at = e;
    }
    job.append(&text[at..], 0.0, base);
    job
}

/// A starting title for a chapter added from the transcript: its first few words.
fn first_words(text: &str) -> String {
    let words: Vec<&str> = text.split_whitespace().take(5).collect();
    let mut s = words.join(" ");
    s = s
        .trim_end_matches([',', '.', '?', '!', ';', ':'])
        .to_string();
    if text.split_whitespace().count() > 5 {
        s.push('…');
    }
    s
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum DropTarget {
    Cover,
    Chapter(usize),
}

impl App {
    /// Which chapter (or the cover) an image dropped at `pos` belongs to. Off any row it goes to
    /// the selected chapter, or the cover when nothing is selected.
    fn image_drop_target(&self, pos: Option<Pos2>) -> DropTarget {
        if let Some(p) = pos {
            if self.cover_rect.is_some_and(|r| r.contains(p)) {
                return DropTarget::Cover;
            }
            if let Some(i) = self.row_rects.iter().position(|r| r.contains(p)) {
                return DropTarget::Chapter(i);
            }
        }
        match self.selected {
            Some(i) if i < self.project.chapters.len() => DropTarget::Chapter(i),
            _ => DropTarget::Cover,
        }
    }
}

/// The mouse position in window coordinates during a file drag.
///
/// macOS sends the window no mouse-move events while something is dragged in from Finder, so
/// egui's own pointer position is wherever the mouse last was before the drag. Ask the OS.
fn drag_pointer(ctx: &egui::Context) -> Option<Pos2> {
    #[cfg(target_os = "macos")]
    {
        use core_graphics::event::CGEvent;
        use core_graphics::event_source::{CGEventSource, CGEventSourceStateID};
        let screen = CGEventSource::new(CGEventSourceStateID::CombinedSessionState)
            .ok()
            .and_then(|src| CGEvent::new(src).ok())
            .map(|e| e.location());
        let inner = ctx.input(|i| i.viewport().inner_rect);
        if let (Some(at), Some(inner)) = (screen, inner) {
            let zoom = ctx.zoom_factor();
            return Some(Pos2::new(
                (at.x as f32 - inner.min.x) / zoom,
                (at.y as f32 - inner.min.y) / zoom,
            ));
        }
    }
    ctx.input(|i| i.pointer.latest_pos())
}

fn sanitise(name: &str) -> String {
    name.chars()
        .map(|c| if r#"/\:*?"<>|"#.contains(c) { '-' } else { c })
        .collect()
}

// ---------------------------------------------------------------- file dialogs

/// What an open file dialog is choosing.
#[derive(Debug, Clone, Copy)]
enum Pick {
    OpenProject,
    SaveProject,
    Export,
    Audio,
    Markers,
    ArtFolder,
    Cover,
    ChapterArt(usize),
    SaveTranscript,
    ModelFolder,
    ChaptersJson,
}

enum DialogKind {
    Open,
    Save,
    Folder,
}

impl App {
    /// Show a file dialog without blocking the window.
    ///
    /// A blocking dialog runs its own event loop inside our frame; on macOS, resizing the main
    /// window then re-enters the windowing library mid-frame and the app aborts. The async
    /// dialog is a sheet on the window instead, and its answer arrives on a later frame.
    fn ask(&mut self, what: Pick, dialog: rfd::AsyncFileDialog, kind: DialogKind) {
        if self.pending.is_some() {
            return;
        }
        type Fut =
            std::pin::Pin<Box<dyn std::future::Future<Output = Option<rfd::FileHandle>> + Send>>;
        let future: Fut = match kind {
            DialogKind::Open => Box::pin(dialog.pick_file()),
            DialogKind::Save => Box::pin(dialog.save_file()),
            DialogKind::Folder => Box::pin(dialog.pick_folder()),
        };
        let (tx, rx) = std::sync::mpsc::channel();
        let ctx = self.egui_ctx.clone();
        std::thread::spawn(move || {
            let picked = pollster::block_on(future).map(|h| h.path().to_path_buf());
            let _ = tx.send(picked);
            ctx.request_repaint();
        });
        self.pending = Some((what, rx));
    }

    fn poll_pick(&mut self) {
        let Some((what, rx)) = &self.pending else {
            return;
        };
        let what = *what;
        let picked = match rx.try_recv() {
            Ok(p) => p,
            Err(std::sync::mpsc::TryRecvError::Empty) => return,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => None,
        };
        self.pending = None;
        let Some(path) = picked else { return };
        match what {
            Pick::OpenProject => self.open_project(&path),
            Pick::SaveProject => self.save_project_to(path),
            Pick::Export => self.export_to(path),
            Pick::Audio => self.set_audio(&path),
            Pick::Markers => self.import_markers(&path),
            Pick::ArtFolder => self.art_from_dir(&path),
            Pick::Cover => {
                self.project.episode.cover = Some(path);
                self.dirty = true;
            }
            Pick::ChapterArt(i) => {
                if let Some(c) = self.project.chapters.get_mut(i) {
                    c.image = Some(path);
                    self.dirty = true;
                }
            }
            Pick::SaveTranscript => {
                if let Some(t) = &self.transcript {
                    match t.write(&path) {
                        Ok(()) => self.info(format!("Saved {}", file_name(&path))),
                        Err(e) => self.error(format!("{e:#}")),
                    }
                }
            }
            Pick::ChaptersJson => {
                let ch = chaptercast::hostinfo::exported_chapters(&self.project);
                match std::fs::write(
                    &path,
                    chaptercast::hostinfo::chapters_json(&ch, &self.project),
                ) {
                    Ok(()) => self.info(format!("Saved {}", file_name(&path))),
                    Err(e) => self.error(format!("Couldn't save {}: {e}", file_name(&path))),
                }
            }
            Pick::ModelFolder => {
                if transcribe::model_files(&path).is_some() {
                    self.settings.model_dir = Some(path);
                    let _ = self.settings.save();
                } else {
                    self.error("That folder doesn't hold encoder/decoder/joiner .onnx files and tokens.txt.");
                }
            }
        }
    }
}

/// A shortcut label in the platform's style: "Cmd+S" on macOS, "Ctrl+S" elsewhere.
fn shortcut(key: &str) -> String {
    if cfg!(target_os = "macos") {
        format!("Cmd+{key}")
    } else {
        format!("Ctrl+{key}")
    }
}

// ---------------------------------------------------------------- background encode

impl App {
    /// Start (or restart) encoding the MP3 as soon as the audio or MP3 settings change, so that
    /// Export only has to write the tags.
    fn update_background_encode(&mut self) {
        let inputs = (
            self.project.audio.clone(),
            self.project.settings.clone(),
            self.reencode_mp3,
        );
        if self.bg_inputs.as_ref() == Some(&inputs) {
            // Same inputs: just notice when the encode ends.
            if let Some((_, job)) = &self.bg
                && let Some(Err(e)) = job.take_done()
                && !e.contains("cancelled")
            {
                self.error(format!("Background encode failed: {e}"));
            }
            return;
        }
        // Wait until ffmpeg has been checked, and do nothing if it's missing.
        if !matches!(self.ffmpeg_problem, Some(None)) {
            return;
        }
        // Let transcription have the processor first; the encode starts when it's done.
        if self.tjob.is_some() {
            return;
        }
        self.bg_inputs = Some(inputs);
        if let Some((_, job)) = self.bg.take() {
            job.cancel.store(true, Ordering::Relaxed);
        }
        if !export::needs_encode(&self.project, self.reencode_mp3) {
            return;
        }
        let Some(audio) = self.project.audio.clone().filter(|a| a.exists()) else {
            return;
        };
        let settings = self.project.settings.clone();
        let key = export::encode_key(&audio, &settings);
        let job = Job::spawn(&self.egui_ctx, "Encoding MP3 in the background", move |p| {
            export::pre_encode(&audio, &settings, p)
        });
        self.bg = Some((key, job));
    }

    fn bg_status(&self) -> Option<String> {
        if self.bg.is_none() && self.tjob.is_some() && self.project.audio.is_some() {
            return Some("MP3 encode waits for transcription".into());
        }
        let (key, job) = self.bg.as_ref()?;
        if export::encoded_cache_path(key).exists() {
            return Some("MP3 ready: export will be quick".into());
        }
        if job.finished.load(Ordering::Relaxed) {
            return None;
        }
        let (_, f) = job.status();
        Some(format!("Encoding MP3 {:.0}%", f * 100.0))
    }
}

// ---------------------------------------------------------------- host info

impl App {
    /// Values to paste into a podcast host's episode form, each with a Copy button.
    fn host_panel(&mut self, ui: &mut egui::Ui) {
        // Forget an export whose file has since gone.
        if self
            .last_export_info
            .as_ref()
            .is_some_and(|(p, _, _)| !p.exists())
        {
            self.last_export_info = None;
        }
        let exported = self.last_export_info.clone();
        let mp3 = exported.as_ref().map(|(p, b, d)| (p.as_path(), *b, *d));
        let items = chaptercast::hostinfo::items(&self.project, mp3, self.duration_ms);
        egui::CollapsingHeader::new(
            RichText::new("FOR YOUR PODCAST HOST")
                .small()
                .color(muted()),
        )
        .default_open(true)
        .show(ui, |ui| {
            if mp3.is_none() {
                ui.label(
                    RichText::new("Export the MP3 to add its exact duration, file size and name.")
                        .small()
                        .color(muted()),
                );
            }
            if items.is_empty() {
                ui.label(
                    RichText::new("Fill in the episode details to see them here.")
                        .small()
                        .color(muted()),
                );
                return;
            }
            let now = ui.input(|i| i.time);
            for (i, item) in items.iter().enumerate() {
                ui.horizontal(|ui| {
                    ui.allocate_ui_with_layout(
                        Vec2::new(92.0, 20.0),
                        Layout::left_to_right(Align::Center),
                        |ui| {
                            ui.set_min_width(92.0);
                            ui.add(
                                egui::Label::new(RichText::new(item.label).small().color(muted()))
                                    .truncate(),
                            );
                        },
                    );
                    let just = self.copied.is_some_and(|(j, t)| j == i && now - t < 1.5);
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.add_space(6.0);
                        let label = if just { "Copied" } else { "Copy" };
                        if ui
                            .add(
                                egui::Button::new(RichText::new(label).small())
                                    .min_size(Vec2::new(54.0, 0.0)),
                            )
                            .clicked()
                        {
                            ui.ctx().copy_text(item.copy.clone());
                            self.copied = Some((i, now));
                            ui.ctx()
                                .request_repaint_after(std::time::Duration::from_millis(1600));
                        }
                        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                            ui.add(egui::Label::new(&item.shown).truncate())
                                .on_hover_text(&item.copy);
                        });
                    });
                });
            }
            if let Some((path, _, _)) = &exported {
                ui.add_space(4.0);
                if ui
                    .button("Save chapters JSON…")
                    .on_hover_text("A Podcasting 2.0 chapters file, for hosts that take one")
                    .clicked()
                {
                    let d = rfd::AsyncFileDialog::new()
                        .add_filter("Chapters JSON", &["json"])
                        .set_file_name(format!(
                            "{}.chapters.json",
                            path.file_stem()
                                .and_then(|s| s.to_str())
                                .unwrap_or("episode")
                        ))
                        .set_directory(path.parent().unwrap_or(Path::new(".")));
                    self.ask(Pick::ChaptersJson, d, DialogKind::Save);
                }
            }
        });
    }
}

impl App {
    fn ask_new_episode(&mut self) {
        let now = self.egui_ctx.input(|i| i.time);
        let confirmed = self.confirm_new_until.is_some_and(|t| now < t);
        if self.dirty && !confirmed {
            self.confirm_new_until = Some(now + 4.0);
            self.message = Some((
                warn(),
                "This episode has unsaved changes. Click New again to discard them, or Save first."
                    .into(),
            ));
            return;
        }
        self.new_episode(true);
    }
}

/// "a, b and c".
fn join_list(items: &[&str]) -> String {
    match items {
        [] => String::new(),
        [one] => (*one).to_string(),
        [rest @ .., last] => {
            let mut s = rest.join(", ");
            s.push_str(" and ");
            s.push_str(last);
            s[..1].to_uppercase() + &s[1..]
        }
    }
}

// ---------------------------------------------------------------- playback

/// Audio playing from a point through ffplay (installed with ffmpeg), so a chapter start can be
/// checked by ear. Stopped when dropped.
struct Player {
    child: std::process::Child,
    from_ms: u64,
    started: std::time::Instant,
}

impl Player {
    fn start(audio: &Path, from_ms: u64) -> std::io::Result<Self> {
        let child = std::process::Command::new("ffplay")
            .args([
                "-nodisp",
                "-autoexit",
                "-hide_banner",
                "-loglevel",
                "error",
                "-ss",
            ])
            .arg(format!("{:.3}", from_ms as f64 / 1000.0))
            .arg(audio)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()?;
        Ok(Self {
            child,
            from_ms,
            started: std::time::Instant::now(),
        })
    }
    fn position_ms(&self) -> u64 {
        self.from_ms + self.started.elapsed().as_millis() as u64
    }
    fn finished(&mut self) -> bool {
        !matches!(self.child.try_wait(), Ok(None))
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl App {
    /// Play from `ms`, or stop if that's what's already playing.
    fn toggle_play(&mut self, ms: u64) {
        if self.player.as_ref().is_some_and(|p| p.from_ms == ms) {
            self.player = None;
            return;
        }
        self.play_from(ms);
    }

    fn play_from(&mut self, ms: u64) {
        self.player = None;
        let Some(audio) = self.project.audio.clone() else {
            self.error("Choose an audio file first.");
            return;
        };
        let ms = ms.min(self.duration_ms.unwrap_or(u64::MAX).saturating_sub(500));
        match Player::start(&audio, ms) {
            Ok(p) => {
                self.player = Some(p);
                self.following = None;
            }
            Err(_) => {
                self.error("Playback needs ffplay, which comes with ffmpeg (it isn't on PATH).")
            }
        }
    }

    /// Shown while audio is playing: where it is, nudge back or forward, stop.
    fn player_bar(&mut self, ui: &mut egui::Ui) {
        let Some(pos) = self.player.as_ref().map(|p| p.position_ms()) else {
            return;
        };
        ui.add_space(6.0);
        let mut action: Option<i64> = None;
        let mut stop = false;
        egui::Frame::new()
            .fill(row())
            .corner_radius(CornerRadius::same(6))
            .inner_margin(Margin::symmetric(10, 6))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    if play_button(ui, true).on_hover_text("Stop").clicked() {
                        stop = true;
                    }
                    ui.label(
                        RichText::new(format!("Playing  {}", fmt_time(pos / 1000 * 1000)))
                            .monospace(),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui.small_button("+5 s").clicked() {
                            action = Some(5_000);
                        }
                        if ui.small_button("\u{2212}5 s").clicked() {
                            action = Some(-5_000);
                        }
                        if let Some(i) = self.selected
                            && let Some(c) = self.project.chapters.get(i)
                            && ui
                                .small_button("Set chapter here")
                                .on_hover_text(format!(
                                    "Move \u{201c}{}\u{201d} to {}",
                                    c.title,
                                    fmt_time(pos / 1000 * 1000)
                                ))
                                .clicked()
                        {
                            action = Some(i64::MIN);
                        }
                    });
                });
            });
        if stop {
            self.player = None;
        } else if action == Some(i64::MIN) {
            if let Some(i) = self.selected {
                // A beat early, so the chapter doesn't clip the first word you just heard.
                let at = pos.saturating_sub(600);
                self.project.chapters[i].start_ms = at;
                let c = self.project.chapters[i].clone();
                self.project.sort_chapters();
                self.sync_times();
                self.selected = self.project.chapters.iter().position(|x| *x == c);
                self.dirty = true;
                self.info(format!(
                    "Moved \u{201c}{}\u{201d} to {}",
                    c.title,
                    fmt_time(at)
                ));
            }
        } else if let Some(d) = action {
            self.play_from((pos as i64 + d).max(0) as u64);
        }
    }
}

/// A round play/stop button, drawn rather than taken from a font (macOS fonts lack the glyphs).
fn play_button(ui: &mut egui::Ui, playing: bool) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(22.0), Sense::click());
    let p = ui.painter();
    let c = rect.center();
    let col = if playing || resp.hovered() {
        accent()
    } else {
        muted()
    };
    p.circle_stroke(c, 10.0, Stroke::new(1.2, col));
    if playing {
        p.rect_filled(Rect::from_center_size(c, Vec2::splat(7.0)), 1.0, col);
    } else {
        p.add(egui::Shape::convex_polygon(
            vec![
                c + Vec2::new(-3.0, -5.0),
                c + Vec2::new(5.0, 0.0),
                c + Vec2::new(-3.0, 5.0),
            ],
            col,
            Stroke::NONE,
        ));
    }
    resp
}

/// A looser search for a phrase that wasn't found: first and last real words with a wildcard
/// between ("app of the week" → "app * week"), which also catches mishearings like "apple".
fn loose_query(phrase: &str) -> String {
    const STOP: &[&str] = &["a", "an", "the", "of", "and", "to", "in", "on", "for"];
    let words: Vec<String> = transcribe::norm_words(phrase)
        .into_iter()
        .filter(|w| !STOP.contains(&w.as_str()))
        .collect();
    match words.as_slice() {
        [] => phrase.trim().to_string(),
        [one] => one.clone(),
        [first, .., last] => format!("{first} * {last}"),
    }
}
