//! Local speech-to-text with NVIDIA Parakeet (TDT 0.6B v3, int8) through sherpa-onnx, plus
//! searching the transcript for trigger phrases that suggest chapter starts.
//!
//! Everything runs on this computer. The model is a one-off ~490 MB download.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Instant;

use anyhow::{Context, Result, anyhow, bail};
use serde::{Deserialize, Serialize};

use crate::export::Progress;
use crate::model::{Chapter, fmt_time};

pub const MODEL_NAME: &str = "sherpa-onnx-nemo-parakeet-tdt-0.6b-v3-int8";
pub const MODEL_URL: &str = "https://github.com/k2-fsa/sherpa-onnx/releases/download/asr-models/sherpa-onnx-nemo-parakeet-tdt-0.6b-v3-int8.tar.bz2";
/// Approximate download size, for the progress bar when the server doesn't say.
const MODEL_BYTES: u64 = 487_170_055;

const SR: usize = 16_000;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Word {
    pub start_ms: u64,
    pub end_ms: u64,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Segment {
    pub start_ms: u64,
    pub end_ms: u64,
    pub text: String,
    pub words: Vec<Word>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Transcript {
    pub segments: Vec<Segment>,
    /// Identifies the audio this was made from (path, size, modified time).
    pub source_key: String,
    pub duration_ms: u64,
    /// How long transcription took.
    pub elapsed_ms: u64,
}

// ------------------------------------------------------------------ paths and settings

fn home() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
}

fn xdg(var: &str, fallback: &str) -> PathBuf {
    std::env::var_os(var)
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| home().join(fallback))
}

pub fn data_dir() -> PathBuf {
    xdg("XDG_DATA_HOME", ".local/share").join("chaptercast")
}
pub fn cache_dir() -> PathBuf {
    xdg("XDG_CACHE_HOME", ".cache").join("chaptercast")
}
pub fn config_dir() -> PathBuf {
    xdg("XDG_CONFIG_HOME", ".config").join("chaptercast")
}

/// App-wide settings, kept in ~/.config/chaptercast/settings.json.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// One per entry. `phrase` or `phrase = Chapter title`.
    pub trigger_phrases: Vec<String>,
    /// Use a model somewhere other than the default data folder.
    pub model_dir: Option<PathBuf>,
    /// Name of the last exported MP3 with the episode number replaced by `{episode}`.
    pub export_name: Option<String>,
    /// Where transcription runs.
    pub engine: Engine,
    /// What carries over from one episode to the next.
    pub remembered: crate::remember::Remembered,
    /// Start transcribing as soon as audio is added.
    pub auto_transcribe: bool,
    /// Parallel workers and threads per worker, as measured fastest by `chaptercast bench`.
    pub parallel: Option<(u32, u32)>,
    /// Neural Engine model: "v2" (English, the default) or "v3" (25 languages).
    pub ane_model: String,
    pub appearance: Appearance,
}

/// The app's look.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Appearance {
    #[default]
    Dark,
    Light,
    /// Follow the system's light/dark setting.
    System,
}

impl Appearance {
    pub fn label(self) -> &'static str {
        match self {
            Appearance::Dark => "Dark",
            Appearance::Light => "Light",
            Appearance::System => "System",
        }
    }
}

/// Where the model runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Engine {
    /// ONNX Runtime on the CPU (works everywhere).
    #[default]
    Cpu,
    /// Apple's Neural Engine, through the `chaptercast-ane` helper (macOS only).
    CoreMl,
}

impl Engine {
    pub fn label(self) -> &'static str {
        match self {
            Engine::Cpu => "CPU",
            Engine::CoreMl => "Neural Engine",
        }
    }
    fn provider(self) -> &'static str {
        match self {
            Engine::Cpu => "cpu",
            Engine::CoreMl => "coreml",
        }
    }
}

/// Threads for the CPU engine: the performance cores on Apple silicon (the efficiency cores
/// slow the shared work down), otherwise every core, capped at 12.
pub fn default_threads() -> i32 {
    #[cfg(target_os = "macos")]
    if let Ok(out) = Command::new("sysctl")
        .args(["-n", "hw.perflevel0.physicalcpu"])
        .output()
        && let Ok(n) = String::from_utf8_lossy(&out.stdout).trim().parse::<i32>()
        && n > 0
    {
        return n.min(12);
    }
    std::thread::available_parallelism()
        .map(|n| n.get() as i32)
        .unwrap_or(4)
        .min(12)
}

/// Copies of the model and threads per copy to use until `chaptercast bench` has been run:
/// one copy, with a thread for each physical core. Hyper-threads slow a single copy down
/// (by about a fifth on a 4-core, 8-thread laptop).
pub fn default_layout() -> (u32, u32) {
    let threads = default_threads().max(1) as u32;
    (1, physical_cores().map_or(threads, |p| p.clamp(1, threads)))
}

/// Physical cores, where Linux says which hardware threads share one. None elsewhere.
fn physical_cores() -> Option<u32> {
    let cpus = std::fs::read_dir("/sys/devices/system/cpu").ok()?;
    let siblings = cpus.flatten().filter_map(|e| {
        std::fs::read_to_string(e.path().join("topology/thread_siblings_list")).ok()
    });
    count_cores(siblings)
}

/// Threads on the same core list the same siblings, so each distinct list is one core.
fn count_cores(siblings: impl Iterator<Item = String>) -> Option<u32> {
    let cores: std::collections::HashSet<String> = siblings.map(|s| s.trim().to_string()).collect();
    (!cores.is_empty()).then_some(cores.len() as u32)
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            trigger_phrases: [
                "news",
                "follow up",
                "listener questions",
                "that's all for this week = Wrap-up",
            ]
            .map(String::from)
            .to_vec(),
            model_dir: None,
            export_name: None,
            // Use the Neural Engine wherever the helper is installed.
            engine: if ane_helper().is_some() {
                Engine::CoreMl
            } else {
                Engine::Cpu
            },
            remembered: Default::default(),
            auto_transcribe: true,
            parallel: None,
            ane_model: "v2".into(),
            appearance: Appearance::Dark,
        }
    }
}

impl Settings {
    pub fn load() -> Self {
        std::fs::read_to_string(config_dir().join("settings.json"))
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }
    pub fn save(&self) -> Result<()> {
        std::fs::create_dir_all(config_dir())?;
        std::fs::write(
            config_dir().join("settings.json"),
            serde_json::to_string_pretty(self)?,
        )?;
        Ok(())
    }
    pub fn model_dir(&self) -> PathBuf {
        self.model_dir
            .clone()
            .unwrap_or_else(|| data_dir().join("models").join(MODEL_NAME))
    }
}

// ------------------------------------------------------------------ model files

pub struct ModelFiles {
    pub encoder: PathBuf,
    pub decoder: PathBuf,
    pub joiner: PathBuf,
    pub tokens: PathBuf,
}

/// Find the transducer files in `dir` (int8 or full precision).
pub fn model_files(dir: &Path) -> Option<ModelFiles> {
    let entries: Vec<PathBuf> = std::fs::read_dir(dir)
        .ok()?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .collect();
    let pick = |prefix: &str| {
        let mut c: Vec<&PathBuf> = entries
            .iter()
            .filter(|p| {
                let n = p.file_name().and_then(|s| s.to_str()).unwrap_or("");
                n.starts_with(prefix) && n.ends_with(".onnx")
            })
            .collect();
        // Prefer the int8 build when both are present: same accuracy here, far less memory.
        c.sort_by_key(|p| !p.to_string_lossy().contains("int8"));
        c.first().map(|p| (*p).clone())
    };
    let tokens = dir.join("tokens.txt");
    Some(ModelFiles {
        encoder: pick("encoder")?,
        decoder: pick("decoder")?,
        joiner: pick("joiner")?,
        tokens: tokens.exists().then_some(tokens)?,
    })
}

/// Download and unpack the model into `dir`, using curl and tar (present on every desktop Linux).
pub fn download_model(dir: &Path, progress: &dyn Progress) -> Result<()> {
    let parent = dir.parent().context("bad model folder")?;
    std::fs::create_dir_all(parent)?;
    let part = parent.join(format!("{MODEL_NAME}.tar.bz2.part"));
    progress.stage("Downloading the Parakeet model (about 490 MB, once)");
    let mut child = Command::new("curl")
        .args(["-fL", "--retry", "3", "-C", "-", "-s", "-S", "-o"])
        .arg(&part)
        .arg(MODEL_URL)
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|_| {
            anyhow!(
                "curl isn't installed; install it, or download {MODEL_URL} and unpack it into {}",
                parent.display()
            )
        })?;
    loop {
        if progress.cancelled() {
            let _ = child.kill();
            let _ = child.wait();
            bail!("Download cancelled (it will resume where it left off next time)");
        }
        if let Some(status) = child.try_wait()? {
            if !status.success() {
                let mut err = String::new();
                if let Some(mut e) = child.stderr.take() {
                    let _ = e.read_to_string(&mut err);
                }
                bail!("Model download failed: {}", err.trim());
            }
            break;
        }
        let got = std::fs::metadata(&part).map(|m| m.len()).unwrap_or(0);
        progress.fraction((got as f32 / MODEL_BYTES as f32).min(0.99));
        std::thread::sleep(std::time::Duration::from_millis(250));
    }
    progress.stage("Unpacking the model");
    let status = Command::new("tar")
        .arg("-xjf")
        .arg(&part)
        .arg("-C")
        .arg(parent)
        .status()
        .context("running tar")?;
    if !status.success() {
        let _ = std::fs::remove_file(&part);
        bail!("Couldn't unpack the model (is bzip2 installed?). Try again to re-download.");
    }
    let _ = std::fs::remove_file(&part);
    let unpacked = parent.join(MODEL_NAME);
    if unpacked != dir {
        std::fs::rename(&unpacked, dir).ok();
    }
    let _ = std::fs::remove_dir_all(dir.join("test_wavs"));
    model_files(dir)
        .map(|_| ())
        .ok_or_else(|| anyhow!("The download didn't contain the expected model files"))
}

// ------------------------------------------------------------------ audio

/// Decode any audio ffmpeg understands to 16 kHz mono f32.
pub fn decode_audio(path: &Path) -> Result<Vec<f32>> {
    let out = Command::new("ffmpeg")
        .args(["-hide_banner", "-nostdin", "-v", "error", "-i"])
        .arg(path)
        .args([
            "-map", "0:a:0", "-ac", "1", "-ar", "16000", "-f", "f32le", "pipe:1",
        ])
        .output()
        .context("running ffmpeg")?;
    if !out.status.success() {
        bail!(
            "ffmpeg couldn't read {}: {}",
            path.display(),
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(out
        .stdout
        .chunks_exact(4)
        .map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]))
        .collect())
}

/// Split audio into pieces of at most `max_s` seconds, cutting at the quietest 10 ms frame
/// after `min_s`, so cuts land in pauses rather than mid-word.
pub fn chunk_bounds(samples: &[f32], min_s: f32, max_s: f32) -> Vec<(usize, usize)> {
    let frame = SR / 100;
    let energy: Vec<f32> = samples
        .chunks(frame)
        .map(|c| c.iter().map(|x| x * x).sum::<f32>() / c.len() as f32)
        .collect();
    let (min_f, max_f) = ((min_s * 100.0) as usize, (max_s * 100.0) as usize);
    let mut out = Vec::new();
    let mut start = 0usize;
    while start < energy.len() {
        if energy.len() - start <= max_f {
            out.push((start * frame, samples.len()));
            break;
        }
        // Quietest stretch (30 ms smoothing) within the window.
        let (lo, hi) = (start + min_f, start + max_f);
        let cut = (lo..hi)
            .min_by(|&a, &b| {
                let s = |i: usize| {
                    energy[i.saturating_sub(1)..(i + 2).min(energy.len())]
                        .iter()
                        .sum::<f32>()
                };
                s(a).total_cmp(&s(b))
            })
            .unwrap_or(hi);
        out.push((start * frame, cut * frame));
        start = cut;
    }
    out
}

pub fn source_key(path: &Path) -> String {
    let meta = std::fs::metadata(path).ok();
    let size = meta.as_ref().map(|m| m.len()).unwrap_or(0);
    let mtime = meta
        .and_then(|m| m.modified().ok())
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let abs = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    format!("{}|{size}|{mtime}", abs.display())
}

/// FNV-1a: a stable short name from a key, with no extra dependency.
pub fn stable_hash(key: &str) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in key.bytes() {
        h = (h ^ b as u64).wrapping_mul(0x100000001b3);
    }
    h
}

fn cache_path(key: &str) -> PathBuf {
    let h = stable_hash(key);
    cache_dir()
        .join("transcripts")
        .join(format!("{h:016x}.json"))
}

/// A transcript made earlier for exactly this audio file, if there is one.
pub fn cached(path: &Path) -> Option<Transcript> {
    let key = source_key(path);
    let t: Transcript =
        serde_json::from_str(&std::fs::read_to_string(cache_path(&key)).ok()?).ok()?;
    (t.source_key == key).then_some(t)
}

// ------------------------------------------------------------------ transcription

/// Load the Parakeet model for `engine`.
pub fn load_recognizer(model_dir: &Path, engine: Engine) -> Result<sherpa_onnx::OfflineRecognizer> {
    load_recognizer_threads(model_dir, engine, default_threads())
}

pub fn load_recognizer_threads(
    model_dir: &Path,
    engine: Engine,
    threads: i32,
) -> Result<sherpa_onnx::OfflineRecognizer> {
    let files = model_files(model_dir)
        .ok_or_else(|| anyhow!("The transcription model isn't installed yet"))?;
    let mut cfg = sherpa_onnx::OfflineRecognizerConfig::default();
    cfg.model_config.transducer = sherpa_onnx::OfflineTransducerModelConfig {
        encoder: Some(files.encoder.to_string_lossy().into()),
        decoder: Some(files.decoder.to_string_lossy().into()),
        joiner: Some(files.joiner.to_string_lossy().into()),
    };
    cfg.model_config.tokens = Some(files.tokens.to_string_lossy().into());
    cfg.model_config.model_type = Some("nemo_transducer".into());
    cfg.model_config.num_threads = threads.max(1);
    cfg.model_config.provider = Some(engine.provider().into());
    sherpa_onnx::OfflineRecognizer::create(&cfg).ok_or_else(|| {
        anyhow!(
            "Couldn't load the model from {} ({})",
            model_dir.display(),
            engine.label()
        )
    })
}

pub fn transcribe(
    audio: &Path,
    model_dir: &Path,
    engine: Engine,
    progress: &dyn Progress,
) -> Result<Transcript> {
    let t0 = Instant::now();
    progress.stage("Reading audio");
    let samples = decode_audio(audio)?;
    if progress.cancelled() {
        bail!("Transcription cancelled");
    }
    let helper = ane_helper().filter(|_| engine == Engine::CoreMl);
    let on_ane = match helper {
        Some(h) => match transcribe_ane(&h, &samples, progress) {
            Ok(segs) => Some(segs),
            Err(e) if e.to_string().contains("cancelled") => return Err(e),
            // Anything else (no network for the first model download, an older Mac):
            // carry on with the CPU rather than fail.
            Err(_) => None,
        },
        None => None,
    };
    let segments = match on_ane {
        Some(segs) => segs,
        None => {
            let (workers, threads) = Settings::load().parallel.unwrap_or_else(default_layout);
            progress.stage("Loading the Parakeet model");
            transcribe_parallel(
                model_dir,
                &samples,
                workers as usize,
                threads as i32,
                progress,
            )?
        }
    };
    let t = Transcript {
        segments,
        source_key: source_key(audio),
        duration_ms: (samples.len() * 1000 / SR) as u64,
        elapsed_ms: t0.elapsed().as_millis() as u64,
    };
    let cp = cache_path(&t.source_key);
    if let Some(dir) = cp.parent() {
        let _ = std::fs::create_dir_all(dir);
        let _ = std::fs::write(&cp, serde_json::to_string(&t)?);
    }
    Ok(t)
}

/// The Neural Engine helper, if this is the Mac app and it was built with it.
pub fn ane_helper() -> Option<PathBuf> {
    if !cfg!(target_os = "macos") {
        return None;
    }
    let exe = std::env::current_exe().ok()?;
    let helper = exe.parent()?.join("chaptercast-ane");
    helper.is_file().then_some(helper)
}

/// Transcribe on the Neural Engine via the helper. The helper downloads its CoreML model on
/// first use (into ~/Library/Application Support/FluidAudio).
pub fn transcribe_ane(
    helper: &Path,
    samples: &[f32],
    progress: &dyn Progress,
) -> Result<Vec<Segment>> {
    use std::io::{BufRead, BufReader, Write};
    let dir = cache_dir().join("ane");
    std::fs::create_dir_all(&dir)?;
    let input = dir.join(format!("samples-{}.f32", std::process::id()));
    {
        let mut f = std::io::BufWriter::new(std::fs::File::create(&input)?);
        for s in samples {
            f.write_all(&s.to_le_bytes())?;
        }
        f.flush()?;
    }
    let model = Settings::load().ane_model;
    let mut child = Command::new(helper)
        .arg("transcribe")
        .arg(&input)
        .args(["--model", if model == "v3" { "v3" } else { "v2" }])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .context("starting the Neural Engine helper")?;
    let result = (|| -> Result<Vec<Segment>> {
        let out = child.stdout.take().context("no output from the helper")?;
        for line in BufReader::new(out).lines() {
            let line = line?;
            if progress.cancelled() {
                let _ = child.kill();
                bail!("Transcription cancelled");
            }
            let Ok(v) = serde_json::from_str::<serde_json::Value>(&line) else {
                continue;
            };
            match v["event"].as_str() {
                Some("stage") => progress.stage(v["text"].as_str().unwrap_or("")),
                Some("download") => {
                    progress.stage("Downloading the Neural Engine model (once)");
                    progress.fraction(v["value"].as_f64().unwrap_or(0.0) as f32);
                }
                Some("progress") => progress.fraction(v["value"].as_f64().unwrap_or(0.0) as f32),
                Some("error") => bail!(
                    "{}",
                    v["message"]
                        .as_str()
                        .unwrap_or("Neural Engine helper failed")
                ),
                Some("result") => {
                    let toks = v["tokens"].as_array().cloned().unwrap_or_default();
                    let tokens: Vec<String> = toks
                        .iter()
                        .map(|t| t["t"].as_str().unwrap_or("").to_string())
                        .collect();
                    let times: Vec<f32> = toks
                        .iter()
                        .map(|t| t["s"].as_f64().unwrap_or(0.0) as f32)
                        .collect();
                    let total_ms = (samples.len() * 1000 / SR) as u64;
                    progress.fraction(1.0);
                    return Ok(sentences(words_from_tokens(&tokens, &times, 0, total_ms)));
                }
                _ => {}
            }
        }
        bail!("The Neural Engine helper stopped without a result")
    })();
    let _ = child.wait();
    let _ = std::fs::remove_file(&input);
    result
}

/// Transcribe with `workers` copies of the model side by side, each on its own run of the
/// audio with `threads` threads. One worker with all the cores leaves some idle between steps;
/// a few smaller workers can keep them all busy. Each worker holds its own copy of the model
/// (~0.7 GB), so the count is capped.
pub fn transcribe_parallel(
    model_dir: &Path,
    samples: &[f32],
    workers: usize,
    threads: i32,
    progress: &dyn Progress,
) -> Result<Vec<Segment>> {
    transcribe_parallel_timed(model_dir, samples, workers, threads, progress).map(|(s, _)| s)
}

/// As `transcribe_parallel`, also returning how long the transcribing took once every worker
/// had loaded its model.
pub fn transcribe_parallel_timed(
    model_dir: &Path,
    samples: &[f32],
    workers: usize,
    threads: i32,
    progress: &dyn Progress,
) -> Result<(Vec<Segment>, std::time::Duration)> {
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    let bounds = chunk_bounds(samples, 12.0, 28.0);
    let workers = workers.clamp(1, 4).min(bounds.len().max(1));
    // Contiguous runs of chunks with about the same amount of audio each.
    let total: usize = bounds.iter().map(|(a, b)| b - a).sum();
    let mut groups: Vec<Vec<(usize, usize)>> = vec![Vec::new(); workers];
    let mut acc = 0;
    for &(a, b) in &bounds {
        let g = (acc * workers / total.max(1)).min(workers - 1);
        groups[g].push((a, b));
        acc += b - a;
    }
    let done = AtomicUsize::new(0);
    let stop = AtomicBool::new(false);
    let n_chunks = bounds.len();
    // Everyone starts together, when the last model has loaded.
    let ready = std::sync::Barrier::new(workers);
    let started = std::sync::OnceLock::new();
    let results: Vec<Result<Vec<Segment>>> = std::thread::scope(|scope| {
        let handles: Vec<_> = groups
            .iter()
            .map(|group| {
                let (done, stop, ready, started) = (&done, &stop, &ready, &started);
                scope.spawn(move || -> Result<Vec<Segment>> {
                    let rec = load_recognizer_threads(model_dir, Engine::Cpu, threads);
                    // Wait before checking for an error, or the other workers would hang.
                    ready.wait();
                    started.get_or_init(Instant::now);
                    let rec = rec?;
                    let mut out = Vec::new();
                    for &(a, b) in group {
                        if stop.load(Ordering::Relaxed) {
                            bail!("Transcription cancelled");
                        }
                        let stream = rec.create_stream();
                        stream.accept_waveform(SR as i32, &samples[a..b]);
                        rec.decode(&stream);
                        if let Some(r) = stream.get_result() {
                            let words = words_from_tokens(
                                &r.tokens,
                                r.timestamps.as_deref().unwrap_or(&[]),
                                (a * 1000 / SR) as u64,
                                ((b - a) * 1000 / SR) as u64,
                            );
                            out.extend(sentences(words));
                        }
                        done.fetch_add(1, Ordering::Relaxed);
                    }
                    Ok(out)
                })
            })
            .collect();
        // Report progress and pass on Cancel while the workers run.
        let mut staged = false;
        while handles.iter().any(|h| !h.is_finished()) {
            let d = done.load(Ordering::Relaxed);
            if d > 0 && !staged {
                progress.stage("Transcribing");
                staged = true;
            }
            if staged {
                progress.fraction(d as f32 / n_chunks.max(1) as f32);
            }
            if progress.cancelled() {
                stop.store(true, Ordering::Relaxed);
            }
            std::thread::sleep(std::time::Duration::from_millis(150));
        }
        handles
            .into_iter()
            .map(|h| {
                h.join()
                    .unwrap_or_else(|_| Err(anyhow!("transcription worker crashed")))
            })
            .collect()
    });
    let took = started.get().map(Instant::elapsed).unwrap_or_default();
    let mut segments = Vec::new();
    for r in results {
        segments.extend(r?);
    }
    progress.fraction(1.0);
    Ok((segments, took))
}

/// Transcribe 16 kHz mono samples with a loaded model.
pub fn transcribe_samples(
    recognizer: &sherpa_onnx::OfflineRecognizer,
    samples: &[f32],
    progress: &dyn Progress,
) -> Result<Vec<Segment>> {
    progress.stage("Transcribing");
    let bounds = chunk_bounds(&samples, 12.0, 28.0);
    let mut segments = Vec::new();
    for (i, &(a, b)) in bounds.iter().enumerate() {
        if progress.cancelled() {
            bail!("Transcription cancelled");
        }
        let stream = recognizer.create_stream();
        stream.accept_waveform(SR as i32, &samples[a..b]);
        recognizer.decode(&stream);
        if let Some(r) = stream.get_result() {
            let offset = (a * 1000 / SR) as u64;
            let words = words_from_tokens(
                &r.tokens,
                r.timestamps.as_deref().unwrap_or(&[]),
                offset,
                ((b - a) * 1000 / SR) as u64,
            );
            segments.extend(sentences(words));
        }
        progress.fraction((i + 1) as f32 / bounds.len() as f32);
    }
    Ok(segments)
}

fn is_punct(s: &str) -> bool {
    !s.is_empty() && s.chars().all(|c| !c.is_alphanumeric())
}

/// Sub-word tokens (" H", "ello", ",") into words with times. A leading space starts a word;
/// punctuation tokens stick to the word before.
pub fn words_from_tokens(
    tokens: &[String],
    times: &[f32],
    offset_ms: u64,
    chunk_ms: u64,
) -> Vec<Word> {
    let mut words: Vec<Word> = Vec::new();
    for (i, tok) in tokens.iter().enumerate() {
        if tok == "<blank>" || tok == "<pad>" || tok.starts_with("<|") {
            continue;
        }
        let tok = tok.replace('▁', " ");
        let at = offset_ms + (times.get(i).copied().unwrap_or(0.0).max(0.0) * 1000.0) as u64;
        let starts_word = tok.starts_with(' ') || words.is_empty();
        let piece = tok.trim();
        if piece.is_empty() {
            continue;
        }
        if starts_word && !(is_punct(piece) && !words.is_empty()) {
            words.push(Word {
                start_ms: at,
                end_ms: at,
                text: piece.to_string(),
            });
        } else if let Some(w) = words.last_mut() {
            w.text.push_str(piece);
        }
        if let Some(w) = words.last_mut() {
            w.end_ms = at + 80;
        }
    }
    // A word lasts until the next one starts (capped), which reads better than token ends.
    let end = offset_ms + chunk_ms;
    for i in 0..words.len() {
        let next = words.get(i + 1).map(|w| w.start_ms).unwrap_or(end);
        words[i].end_ms = words[i].end_ms.max(next.min(words[i].start_ms + 1500));
    }
    words
}

/// Group words into sentence-sized segments for display and searching.
pub fn sentences(words: Vec<Word>) -> Vec<Segment> {
    let mut out = Vec::new();
    let mut cur: Vec<Word> = Vec::new();
    let flush = |cur: &mut Vec<Word>, out: &mut Vec<Segment>| {
        if cur.is_empty() {
            return;
        }
        let text = cur
            .iter()
            .map(|w| w.text.as_str())
            .collect::<Vec<_>>()
            .join(" ");
        out.push(Segment {
            start_ms: cur[0].start_ms,
            end_ms: cur.last().unwrap().end_ms,
            text,
            words: std::mem::take(cur),
        });
    };
    for w in words {
        if let Some(prev) = cur.last()
            && w.start_ms.saturating_sub(prev.end_ms) > 1500
        {
            flush(&mut cur, &mut out);
        }
        let ends = w.text.ends_with(['.', '?', '!']);
        cur.push(w);
        if ends || cur.len() >= 40 {
            flush(&mut cur, &mut out);
        }
    }
    flush(&mut cur, &mut out);
    out
}

// ------------------------------------------------------------------ outputs

fn ts(ms: u64, sep: char) -> String {
    format!(
        "{:02}:{:02}:{:02}{sep}{:03}",
        ms / 3_600_000,
        ms / 60_000 % 60,
        ms / 1000 % 60,
        ms % 1000
    )
}

impl Transcript {
    pub fn to_srt(&self) -> String {
        let mut s = String::new();
        for (i, seg) in self.segments.iter().enumerate() {
            s += &format!(
                "{}\n{} --> {}\n{}\n\n",
                i + 1,
                ts(seg.start_ms, ','),
                ts(seg.end_ms, ','),
                seg.text
            );
        }
        s
    }
    pub fn to_vtt(&self) -> String {
        let mut s = String::from("WEBVTT\n\n");
        for seg in &self.segments {
            s += &format!(
                "{} --> {}\n{}\n\n",
                ts(seg.start_ms, '.'),
                ts(seg.end_ms, '.'),
                seg.text
            );
        }
        s
    }
    pub fn to_text(&self) -> String {
        self.segments
            .iter()
            .map(|s| format!("[{}] {}\n", fmt_time(s.start_ms / 1000 * 1000), s.text))
            .collect()
    }
    pub fn write(&self, path: &Path) -> Result<()> {
        let body = match crate::markers::ext_of(path).as_str() {
            "srt" => self.to_srt(),
            "vtt" => self.to_vtt(),
            "json" => serde_json::to_string_pretty(self)?,
            _ => self.to_text(),
        };
        std::fs::write(path, body).with_context(|| format!("writing {}", path.display()))
    }
}

// ------------------------------------------------------------------ trigger phrases

/// Lower-case alphanumeric pieces; "Follow-up," → ["follow", "up"].
pub fn norm_words(s: &str) -> Vec<String> {
    s.split(|c: char| !(c.is_alphanumeric() || c == '\''))
        .map(|w| w.trim_matches('\'').to_lowercase())
        .filter(|w| !w.is_empty())
        .collect()
}

#[derive(Debug, Clone, PartialEq)]
pub struct Suggestion {
    pub start_ms: u64,
    pub title: String,
    pub phrase: String,
    /// The sentence the phrase was found in.
    pub context: String,
    /// Index of that sentence in the transcript.
    pub segment: usize,
    /// First time this phrase turns up (these are ticked by default).
    pub first: bool,
    /// Within a few seconds of an existing chapter.
    pub near_existing: bool,
    /// Not the exact phrase, but enough of it (e.g. "of the week" for "App of the Week").
    pub close: bool,
}

/// Parse "phrase" or "phrase = Title".
pub fn parse_trigger(line: &str) -> Option<(Vec<String>, String)> {
    let (phrase, title) = match line.split_once('=') {
        Some((p, t)) => (p.trim(), t.trim().to_string()),
        None => (line.trim(), String::new()),
    };
    let words = norm_words(phrase);
    if words.is_empty() {
        return None;
    }
    let title = if title.is_empty() {
        let mut c = phrase.chars();
        c.next()
            .map(|f| f.to_uppercase().collect::<String>() + c.as_str())
            .unwrap_or_default()
    } else {
        title
    };
    Some((words, title))
}

/// Every place a trigger phrase is spoken, as a suggested chapter starting at the beginning of
/// the sentence it's in (a quarter-second early, so the chapter doesn't clip the first word).
pub fn find_triggers(t: &Transcript, triggers: &[String], existing: &[Chapter]) -> Vec<Suggestion> {
    let parsed: Vec<(Vec<String>, String, &str)> = triggers
        .iter()
        .filter_map(|l| parse_trigger(l).map(|(w, title)| (w, title, l.as_str())))
        .collect();
    let mut out: Vec<Suggestion> = Vec::new();
    for (si, seg) in t.segments.iter().enumerate() {
        let words = norm_words(&seg.text);
        for (pw, title, raw) in &parsed {
            let hit = words.windows(pw.len()).any(|w| w == pw.as_slice())
                // "followup" spoken as one word, or the phrase written as one word
                || (pw.len() > 1 && words.iter().any(|w| *w == pw.concat()))
                || (pw.len() == 1 && words.windows(2).any(|w| w.concat() == pw[0]));
            if !hit {
                continue;
            }
            let prev_end = si.checked_sub(1).map(|i| t.segments[i].end_ms).unwrap_or(0);
            let start = seg
                .start_ms
                .saturating_sub(250)
                .max(prev_end.min(seg.start_ms));
            let phrase = raw.split('=').next().unwrap_or("").trim().to_string();
            let first = !out.iter().any(|s| s.phrase == phrase);
            let near_existing = existing.iter().any(|c| c.start_ms.abs_diff(start) < 5_000);
            out.push(Suggestion {
                start_ms: start,
                title: title.clone(),
                phrase,
                context: seg.text.clone(),
                segment: si,
                first,
                near_existing,
                close: false,
            });
        }
    }
    // Phrases that weren't said exactly: look for most of them instead.
    for (pi, (pw, title, raw)) in parsed.iter().enumerate() {
        let phrase = raw.split('=').next().unwrap_or("").trim().to_string();
        if out.iter().any(|s| s.phrase == phrase) {
            continue;
        }
        // Segments run in show order, so the missing one should fall between the nearest
        // phrases before and after it in the list that were found.
        let found_at = |p: &(Vec<String>, String, &str)| {
            let ph = p.2.split('=').next().unwrap_or("").trim();
            out.iter()
                .filter(|s| s.phrase == ph && !s.close)
                .map(|s| s.start_ms)
                .min()
        };
        let lo = parsed[..pi].iter().rev().find_map(found_at).unwrap_or(0);
        let hi = parsed[pi + 1..]
            .iter()
            .find_map(found_at)
            .unwrap_or(u64::MAX);
        let mut cands: Vec<(usize, bool, usize)> = Vec::new(); // (matched words, in window, segment)
        for (si, seg) in t.segments.iter().enumerate() {
            let k = longest_run(&norm_words(&seg.text), pw);
            if k > 0 {
                let inside = seg.start_ms > lo && seg.start_ms < hi;
                cands.push((k, inside, si));
            }
        }
        // Best: most words matched, then inside the expected window, then earliest.
        cands.sort_by(|a, b| b.0.cmp(&a.0).then(b.1.cmp(&a.1)).then(a.2.cmp(&b.2)));
        for (rank, &(_, inside, si)) in cands.iter().take(4).enumerate() {
            let seg = &t.segments[si];
            let prev_end = si.checked_sub(1).map(|i| t.segments[i].end_ms).unwrap_or(0);
            let start = seg
                .start_ms
                .saturating_sub(250)
                .max(prev_end.min(seg.start_ms));
            out.push(Suggestion {
                start_ms: start,
                title: title.clone(),
                phrase: phrase.clone(),
                context: seg.text.clone(),
                segment: si,
                // Tick the best guess only when it sits where the segment is expected.
                first: rank == 0 && inside,
                near_existing: existing.iter().any(|c| c.start_ms.abs_diff(start) < 5_000),
                close: true,
            });
        }
    }
    out.sort_by_key(|s| s.start_ms);
    out
}

const STOPWORDS: &[&str] = &[
    "a", "an", "the", "of", "and", "to", "in", "on", "for", "is", "it", "at", "with", "this",
    "that",
];

/// The longest run of the phrase's words that appears, in order, in `words`, counting only runs
/// of at least two words with at least one that isn't a stopword ("of the week" counts; "of
/// the" doesn't). Single-word phrases have no partial match.
fn longest_run(words: &[String], phrase: &[String]) -> usize {
    if phrase.len() < 2 {
        return 0;
    }
    let mut best = 0;
    for len in (2..phrase.len()).rev() {
        for part in phrase.windows(len) {
            if part.iter().all(|w| STOPWORDS.contains(&w.as_str())) {
                continue;
            }
            if words.windows(len).any(|w| w == part) {
                best = len;
                break;
            }
        }
        if best > 0 {
            break;
        }
    }
    best
}

/// Search the transcript text. `*` matches anything, so "app * week" finds "App of the Week"
/// and "apple of the week". Returns the byte ranges to highlight, or None for no match.
pub fn search_match(text: &str, query: &str) -> Option<Vec<(usize, usize)>> {
    let lower = text.to_lowercase();
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return Some(Vec::new());
    }
    // Byte offsets only line up when lower-casing kept the length.
    let same_len = lower.len() == text.len();
    let parts: Vec<&str> = q
        .split('*')
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .collect();
    if parts.is_empty() {
        return Some(Vec::new());
    }
    let mut ranges = Vec::new();
    let mut at = 0;
    for p in parts {
        let pos = lower[at..].find(p)? + at;
        ranges.push((pos, pos + p.len()));
        at = pos + p.len();
    }
    Some(if same_len { ranges } else { Vec::new() })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn toks(v: &[(&str, f32)]) -> (Vec<String>, Vec<f32>) {
        (
            v.iter().map(|x| x.0.to_string()).collect(),
            v.iter().map(|x| x.1).collect(),
        )
    }

    #[test]
    fn counts_physical_cores() {
        let list = |v: &[&str]| count_cores(v.iter().map(|s| s.to_string()));
        // Four cores with two threads each.
        let ht = [
            "0,4\n", "1,5\n", "2,6\n", "3,7\n", "0,4\n", "1,5\n", "2,6\n", "3,7\n",
        ];
        assert_eq!(list(&ht), Some(4));
        // No hyper-threading.
        assert_eq!(list(&["0\n", "1\n"]), Some(2));
        assert_eq!(list(&[]), None);
        let (copies, threads) = default_layout();
        assert_eq!(copies, 1);
        assert!(threads >= 1 && threads <= default_threads().max(1) as u32);
    }

    #[test]
    fn tokens_to_words_and_sentences() {
        let (t, ts) = toks(&[
            (" H", 0.0),
            ("ello", 0.24),
            (".", 0.5),
            (" Time", 1.0),
            (" for", 1.2),
            (" follow", 1.4),
            ("-", 1.6),
            ("up", 1.7),
            (".", 1.9),
        ]);
        let w = words_from_tokens(&t, &ts, 10_000, 3_000);
        assert_eq!(
            w.iter().map(|w| w.text.as_str()).collect::<Vec<_>>(),
            ["Hello.", "Time", "for", "follow-up."]
        );
        assert_eq!(w[1].start_ms, 11_000);
        let s = sentences(w);
        assert_eq!(s.len(), 2);
        assert_eq!(s[1].text, "Time for follow-up.");
        assert_eq!(s[1].start_ms, 11_000);
    }

    #[test]
    fn triggers() {
        let seg = |ms, text: &str| Segment {
            start_ms: ms,
            end_ms: ms + 2000,
            text: text.into(),
            words: vec![],
        };
        let t = Transcript {
            segments: vec![
                seg(0, "Welcome."),
                seg(5_000, "Time for some follow-up."),
                seg(9_000, "Followup again!"),
                seg(20_000, "In the news today."),
            ],
            ..Default::default()
        };
        let existing = vec![Chapter {
            start_ms: 21_000,
            ..Default::default()
        }];
        let s = find_triggers(
            &t,
            &["follow up".into(), "news = The News".into()],
            &existing,
        );
        assert_eq!(s.len(), 3);
        assert_eq!(
            (s[0].start_ms, s[0].title.as_str(), s[0].first),
            (4_750, "Follow up", true)
        );
        assert!(!s[1].first);
        assert_eq!(
            (s[2].title.as_str(), s[2].near_existing),
            ("The News", true)
        );
    }

    #[test]
    fn close_matches_for_missing_phrases() {
        let seg = |ms, text: &str| Segment {
            start_ms: ms,
            end_ms: ms + 2000,
            text: text.into(),
            words: vec![],
        };
        let t = Transcript {
            segments: vec![
                seg(0, "Welcome."),
                seg(10_000, "Every week there's something new."),
                seg(60_000, "Time for the apple of the week."),
                seg(90_000, "And now thing of the week."),
                seg(
                    120_000,
                    "Another app of the year mention, and one more of the week.",
                ),
            ],
            ..Default::default()
        };
        let s = find_triggers(
            &t,
            &["app of the week".into(), "thing of the week".into()],
            &[],
        );
        let close: Vec<_> = s.iter().filter(|x| x.close).collect();
        assert!(!close.is_empty());
        // Best guess is the one before "thing of the week", and it's ticked.
        let ticked: Vec<_> = close.iter().filter(|x| x.first).collect();
        assert_eq!(ticked.len(), 1);
        assert_eq!(ticked[0].segment, 2);
        // "of the" alone isn't enough.
        assert_eq!(
            longest_run(
                &norm_words("one of the best"),
                &norm_words("app of the week")
            ),
            0
        );
    }

    #[test]
    fn wildcard_search() {
        assert_eq!(
            search_match("App of the Week", "app * week"),
            Some(vec![(0, 3), (11, 15)])
        );
        assert!(search_match("Thing of the week", "app * week").is_none());
        assert_eq!(search_match("anything", ""), Some(vec![]));
    }

    #[cfg(unix)]
    #[test]
    fn talks_to_the_neural_engine_helper() {
        // A stand-in helper that answers like the real one.
        let dir = tempfile::tempdir().unwrap();
        let helper = dir.path().join("chaptercast-ane");
        std::fs::write(
            &helper,
            "#!/bin/sh\n\
             echo '{\"event\":\"stage\",\"text\":\"Transcribing\"}'\n\
             echo '{\"event\":\"progress\",\"value\":0.5}'\n\
             echo '{\"event\":\"result\",\"tokens\":[{\"t\":\"\u{2581}Hel\",\"s\":0.0,\"e\":0.2},{\"t\":\"lo\",\"s\":0.2,\"e\":0.4},{\"t\":\".\",\"s\":0.4,\"e\":0.5},{\"t\":\"<blank>\",\"s\":0.6,\"e\":0.6},{\"t\":\"\u{2581}News\",\"s\":3.0,\"e\":3.4},{\"t\":\"!\",\"s\":3.4,\"e\":3.5}],\"seconds\":0.1}'\n",
        )
        .unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&helper, std::fs::Permissions::from_mode(0o755)).unwrap();
        let segs =
            transcribe_ane(&helper, &vec![0.0; 16_000 * 5], &crate::export::NoProgress).unwrap();
        assert_eq!(
            segs.iter().map(|s| s.text.as_str()).collect::<Vec<_>>(),
            ["Hello.", "News!"]
        );
        assert_eq!(segs[1].start_ms, 3000);

        std::fs::write(
            &helper,
            "#!/bin/sh\necho '{\"event\":\"error\",\"message\":\"no network\"}'\nexit 1\n",
        )
        .unwrap();
        let err = transcribe_ane(&helper, &[0.0; 16_000], &crate::export::NoProgress).unwrap_err();
        assert!(err.to_string().contains("no network"));
    }

    #[test]
    fn chunking_cuts_in_silence() {
        // 20 s of noise, 1 s of silence, 20 s of noise.
        let mut x: Vec<f32> = (0..SR * 20)
            .map(|i| ((i * 7919) % 200) as f32 / 200.0 - 0.5)
            .collect();
        x.extend(std::iter::repeat_n(0.0, SR));
        x.extend((0..SR * 20).map(|i| ((i * 104729) % 200) as f32 / 200.0 - 0.5));
        let b = chunk_bounds(&x, 12.0, 28.0);
        assert_eq!(b.len(), 2);
        let cut = b[0].1 as f32 / SR as f32;
        assert!((20.0..21.0).contains(&cut), "cut at {cut}");
        assert_eq!(b[1].1, x.len());
    }
}
