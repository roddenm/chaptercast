# Chaptercast

[![CI](https://github.com/roddenm/chaptercast/actions/workflows/ci.yml/badge.svg)](https://github.com/roddenm/chaptercast/actions/workflows/ci.yml)

**Chaptered podcast MP3s, made on your own computer.** Drop in an episode recording, and Chaptercast gives you an MP3 with chapter titles, links and artwork for each chapter. It can find the chapters for you by transcribing the episode locally and listening for the phrases you use to start each segment. Nothing is uploaded anywhere.

It runs on **macOS** and **Linux**, and is written in Rust.

![Chaptercast with an episode loaded: episode details on the left, chapters with artwork in the middle, and the transcript with suggested chapters on the right](docs/screenshot.png)

> **Status:** a hobby project, in active use for a weekly podcast. It's tested on Apple silicon Macs and on Arch Linux (CachyOS); the command line has also been tested on Fedora 45. Expect rough edges, and please [open an issue](https://github.com/roddenm/chaptercast/issues) when you hit one.

## What it does

- **Reads chapter markers** from wherever you made them: WAV/AIFF bounces with markers (Logic Pro, Reaper, Audition…), SoundCraft sessions, Audacity labels, CSV files, a plain list of timestamps, or an existing chaptered MP3.
- **Finds chapters by what was said.** It transcribes the episode on your machine with NVIDIA's Parakeet model, then suggests a chapter wherever you say a cue like "news" or "listener questions". You can play each suggestion to check it before adding it.
- **Remembers your show.** The podcast name, host, cover, season and each segment's artwork carry over to the next episode. It also reads the episode number from the file name (`myshow_ep_250.wav` → episode 250).
- **Exports quickly.** The MP3 is encoded in the background while you work, so **Export** only has to write the tags.
- **Has the details your podcast host asks for**: duration, file size in bytes, a show-notes chapter list and a Podcasting 2.0 chapters file, each with a Copy button.
- **Writes standard tags**: ID3v2.3 `CHAP`/`CTOC` chapter frames with a title, link and image for each chapter. Apple Podcasts, Overcast, Pocket Casts and most other players show them.

## Download

Ready-built versions are on the [Releases page](https://github.com/roddenm/chaptercast/releases/latest). Either way you also need **ffmpeg**.

**macOS (Apple silicon):** download `Chaptercast-…-macos-arm64.zip`, unzip it, and move **Chaptercast** to Applications. The app isn't notarised by Apple, so macOS will refuse to open it at first. Run this once in Terminal to allow it:

```bash
xattr -dr com.apple.quarantine /Applications/Chaptercast.app
brew install ffmpeg            # if you don't have it
```

**Linux (x86_64):** download `chaptercast-…-linux-x86_64.tar.gz`, unpack it, and run `./install.sh` inside the folder. That installs `chaptercast` into `~/.local/bin` and adds it to your app launcher. Install ffmpeg from your package manager.

## Build from source

You'll need:

- [Rust](https://rustup.rs) 1.88 or newer;
- **ffmpeg** with the LAME MP3 encoder (most distributions' and Homebrew's ffmpeg include it). `ffplay`, which comes with ffmpeg, is used for listening to chapters;
- **curl**, **tar** and **bzip2**, for the one-off model download.

The first build also downloads sherpa-onnx's prebuilt speech-recognition library (about 22 MB) from its GitHub releases. It's linked into the program, so there's nothing else to install.

### macOS

```bash
xcode-select --install                 # compiler, linker and Swift
brew install rustup ffmpeg
echo 'export PATH="/opt/homebrew/opt/rustup/bin:$HOME/.cargo/bin:$PATH"' >> ~/.zshrc && source ~/.zshrc
rustup default stable

git clone https://github.com/roddenm/chaptercast
cd chaptercast
./make-mac-app.sh                      # builds and installs /Applications/Chaptercast.app
```

`make-mac-app.sh` also builds a small Swift helper that transcribes on the Neural Engine (see [Transcription speed](#transcription-speed)). The first build fetches its dependencies and takes a few minutes. If Swift isn't installed, or the helper doesn't build, the app is still installed and transcribes on the CPU.

To update: `git pull && ./make-mac-app.sh`.

On Intel Macs, build from source as above. The Neural Engine helper needs Apple silicon, so transcription runs on the CPU there.

### Linux

On Arch / CachyOS:

```bash
sudo pacman -S --needed git rustup ffmpeg xdg-desktop-portal base-devel
rustup default stable

git clone https://github.com/roddenm/chaptercast
cd chaptercast
./install-linux.sh
```

On Fedora, install `git rustup ffmpeg` (ffmpeg from RPM Fusion) and run `rustup-init`. On Debian/Ubuntu, install `git ffmpeg build-essential curl bzip2` and Rust from [rustup.rs](https://rustup.rs).

`install-linux.sh` builds Chaptercast into `~/.cargo/bin` and adds it, with an icon, to your app launcher. To update: `git pull && ./install-linux.sh`.

To use `chaptercast` in a terminal, put `~/.cargo/bin` on your PATH (`fish_add_path ~/.cargo/bin` in fish, or add `export PATH="$HOME/.cargo/bin:$PATH"` to `~/.bashrc`).

File dialogs go through the desktop portal. If Open and Save don't appear, install your desktop's portal backend (`xdg-desktop-portal-gnome` or `xdg-desktop-portal-kde`), then log out and back in.

## Quick start

1. **Drop your episode audio** onto the window. If it was bounced with markers, they become chapters straight away.
2. **Or let it find the chapters.** The first time, click **Download model** in the Transcript panel (about 490 MB, once). After that, transcription starts by itself whenever you add audio. Set your **trigger phrases**, click **Find chapters**, listen to the suggestions, and click **Add**.
3. **Add artwork.** Drag an image onto a chapter (the target lights up as you drag), or use **Art from folder…** with files named `01.jpg`, `02.png`… or after the chapter titles. Next episode, each segment gets its artwork back automatically.
4. **Fill in the episode details** and click **Export MP3**.
5. **Copy what your host needs** from the **For your podcast host** panel.

**Save** keeps everything in a `.chaptercast.json` project file beside your audio, with paths stored relative to it so the folder can move.

## Chapter markers

| Markers from | How |
|---|---|
| WAV / AIFF with embedded markers | Bounced from Logic Pro, Reaper, Audition and others (`cue `/`labl` and `MARK` chunks) |
| SoundCraft | The session file itself (`.scraft`, or a `.scraftz` bundle). Point markers become chapters; a link in a marker's comments becomes the chapter's link |
| Audacity | *File → Export → Export Labels…* (`.txt`) |
| Reaper / spreadsheets | CSV with `Name` and `Start` columns (optional `URL`, `Image`) |
| A plain list | One per line: `00:00 Intro`, `12:30 - News`, `[1:02:03] Outro` |
| An MP3 with chapters | To re-edit an earlier export. Its art comes too, and the audio can be kept as it is |

To give a chapter a link, put it after the title: `News | https://example.com`.

Marker times are measured from the start of the file, so bounce from the very start of your project.

## Finding chapters by what was said

Chaptercast transcribes with NVIDIA's **Parakeet TDT 0.6B** speech-recognition model, on your own computer.

**Trigger phrases** are what you say to start each segment, one per line, in running order:

```
news
follow up
listener questions
app of the week
that's all for this week = Wrap-up
```

- `= Title` names the chapter something other than the phrase.
- Matching ignores case and punctuation, and treats "follow-up", "follow up" and "followup" as the same.
- **Find chapters** lists every place each phrase was said. The first time each one comes up is ticked.
- If a phrase wasn't said exactly, rows marked **close** show where most of it was (for example "of the week" for "App of the Week"). The close match that falls between the phrases before and after it in your list is ticked, which is why the order matters.
- Phrases with no match are listed as **Not found**, with a **Search** button that tries a looser pattern (`app * week`).
- Each chapter starts just before the sentence containing the phrase. If nothing starts at 0:00, an "Introduction" chapter fills the gap.

**In the transcript:**

- Click a line, or its play button, to listen from there. The line being played is highlighted, and the transcript follows along.
- Click a line's time, or double-click its text, to add a chapter there.
- Right-click a line to move the selected chapter to it.
- While audio plays, **−5 s** / **+5 s** nudge the playback, and **Set chapter here** moves the selected chapter to what you're hearing.
- The search box finds anything that was said. `*` matches anything.
- **Save…** writes the transcript as `.srt`, `.vtt` or `.txt`, and you can also have an `.srt` saved beside every export.

### Transcription speed

**On a Mac**, transcription runs on the **Neural Engine** through a small Swift helper built on [FluidAudio](https://github.com/FluidInference/FluidAudio), which runs Parakeet with Apple's CoreML. The helper downloads its own copy of the model on first use, into `~/Library/Application Support/FluidAudio`. The **Engine** menu next to "Transcript" switches between the Neural Engine and the CPU. If the helper fails, for example with no internet for that first download, Chaptercast uses the CPU instead. It's fast: on Apple silicon it has run at over 300× real time, so an hour-long episode transcribes in about 15 seconds.

The Neural Engine uses Parakeet **v2** (English). For other languages, set `"ane_model": "v3"` in `~/.config/chaptercast/settings.json`.

**On the CPU** (Linux, or a Mac without the helper), Chaptercast uses Parakeet **v3**, which also covers 24 other European languages. On an Apple M4 Pro it runs at about 30× real time, so an hour-long episode takes around two minutes. A 2019-era Intel laptop on battery manages about 11× (see [below](#on-an-older-laptop)). The background MP3 encode waits until transcription has finished, so the two don't compete. To find the fastest setup for your computer, run this once:

```bash
chaptercast bench episode.wav --seconds 300
```

It tries one copy of the model, then two to four copies side by side, each setup twice, and saves the fastest for the app. If setups are within 5% of each other, it picks the one with fewer copies: each extra copy uses about 0.7 GB of memory. Until you run it, Chaptercast uses one copy with a thread for each physical core. For the most reliable answer, use a longer clip (`--seconds 600`) and close other programs.

#### On an older laptop

Measured on a ThinkPad X1 Carbon (7th gen: Core i7-8665U, 4 cores / 8 threads, 16 GB of memory, no dedicated GPU) running Fedora 45. The episode was a 58:39 speech recording, as a 44.1 kHz stereo WAV:

| Task | Power | Time | Speed |
|---|---|---|---|
| Transcribe, 4 copies × 2 threads | battery | 5 min 21 s | 11× real time |
| Transcribe, 4 copies × 2 threads | mains | 5 min 37 s | 10× |
| Transcribe, 1 copy × 4 threads (the default) | mains | 5 min 55 s | 10× |
| Transcribe, 2 copies × 4 threads | mains | 6 min 30 s | 9× |
| Export MP3 (128 kbps stereo) | battery | 52 s | 68× |
| Export MP3 with loudness normalisation | battery | 3 min 45 s | 16× |

Transcribing on battery used about 4% of the charge (2.2 Wh). Mains power made no real difference: after a short burst the processor settled at about 1.7 to 2.3 GHz either way.

`chaptercast bench --seconds 600`, on mains power with the laptop already warm:

| Copies × threads | First run | Second run | Average |
|---|---|---|---|
| 1 × 8 (the default in v0.1.0) | 7.3× | 8.5× | 7.8× |
| 1 × 4 (the default since v0.1.1) | 9.5× | 10.3× | 9.9× |
| 2 × 4 | 9.1× | 10.2× | 9.6× |
| 3 × 2 | 9.7× | 10.3× | 10.0× |
| 4 × 2 | 10.9× | 11.2× | 11.0× |

Speeds vary by 10% or more between runs, and short clips can pick the wrong winner. To choose a setup yourself, set `"parallel": [4, 2]` (copies, threads) in `~/.config/chaptercast/settings.json`.

## Carrying things over between episodes

When you start a new episode (**New**, or opening the app):

- the podcast title, host, cover, season and MP3 settings come from the last episode you opened, saved or exported;
- the episode number is the last one plus one, and the year is this year;
- chapters get the artwork their segment had last time, matched by name ("News", "App of the Week").

The audio file's name helps too. From `myshow_ep_250.wav`, Chaptercast takes **episode 250** (the last number in the name), and recognises the show from the first word (`myshow`). If you make more than one podcast, each keeps its own details. The suggested name for the exported MP3 follows the pattern of your last export, with the new episode number.

The episode title, summary, link and chapter times always start empty.

## For your podcast host

The **For your podcast host** panel lists what a host's episode form usually asks for, each with a **Copy** button:

- title, episode number and season;
- duration as `HH:MM:SS` and in seconds;
- file size in bytes, and the file name;
- the summary;
- the chapters as a timestamped list for show notes (with links);
- the chapters as a [Podcasting 2.0](https://github.com/Podcastindex-org/podcast-namespace/blob/main/chapters/jsonChapters.md) JSON file, which **Save chapters JSON…** writes beside the MP3.

Your host takes the episode's title and description from its own web form, not from the MP3. The chapters and their artwork come from the file.

## Output

- **Audio:** MP3 via ffmpeg/LAME, constant bitrate from 64 to 256 kbps, mono or stereo, 44.1 or 48 kHz, with optional loudness normalisation to −16 LUFS.
- **Tags:** ID3v2.3. Episode title, podcast title (as the album), host (as the artist), episode number, season (`TXXX:SEASON`), year, summary (as the comment), link and cover. Chapters are `CHAP` frames listed in a `CTOC` table of contents, each with a `TIT2` title, `WXXX` link and `APIC` image.
- **Artwork:** chapter art larger than the chosen maximum (1400 px by default) is scaled down and saved as JPEG. The cover is kept at up to 3000 px. An image used by several chapters is stored once.
- **Safety:** the export writes to a temporary file and renames it at the end, so a failed or cancelled export never leaves a broken MP3 behind.

To check an export:

```bash
chaptercast inspect episode.mp3                            # chapters, links and art
ffprobe -v error -show_chapters -of compact episode.mp3    # an independent check
```

## Command line

Everything the app does is also available from the command line:

```bash
chaptercast                                   # open the app
chaptercast episode.wav                       # open the app with this audio loaded
chaptercast markers episode.wav               # list the markers found in a file
chaptercast quick episode.wav --art art/ --cover cover.jpg \
    --title "Episode 12" --show "My Show" --artist "Alex" -o ep12.mp3
chaptercast export ep12.chaptercast.json -o ep12.mp3
chaptercast inspect ep12.mp3

chaptercast download-model                    # fetch the transcription model
chaptercast transcribe episode.wav --find "news, follow up" -o episode.srt
chaptercast quick episode.wav --auto "news, follow up, listener questions" -o ep12.mp3
chaptercast bench episode.wav --seconds 300   # transcription speed test
```

`chaptercast --help` lists every option. On a Mac, the command-line tool is inside the app: `/Applications/Chaptercast.app/Contents/MacOS/chaptercast`.

## Where things are kept

| What | Where |
|---|---|
| Transcription model (CPU) | `~/.local/share/chaptercast/models` |
| Transcription model (Neural Engine) | `~/Library/Application Support/FluidAudio` |
| Settings, trigger phrases and remembered show details | `~/.config/chaptercast/settings.json` |
| Saved transcripts | `~/.cache/chaptercast/transcripts` |
| Background MP3 encodes (the last three) | `~/.cache/chaptercast/encoded` |

Anything under `~/.cache/chaptercast` is safe to delete: it's rebuilt when needed.

## Building and contributing

```bash
cargo build
cargo test
```

| Path | What |
|---|---|
| `src/model.rs` | the project, chapters, settings and time parsing |
| `src/markers.rs` | marker import (WAV, AIFF, SoundCraft, Audacity, CSV, text, MP3) and matching art to chapters |
| `src/export.rs` | ffmpeg encoding, background encodes and ID3 chapter tags |
| `src/transcribe.rs` | transcription, the model download, trigger-phrase matching and SRT/VTT |
| `src/remember.rs` | what carries over between episodes |
| `src/hostinfo.rs` | values for the podcast host panel |
| `src/gui.rs` | the window ([egui](https://github.com/emilk/egui)) |
| `src/main.rs` | the command line |
| `macos-helper/` | the Swift Neural Engine helper |
| `make-mac-app.sh`, `install-linux.sh` | build and install scripts |

Bug reports, ideas and pull requests are welcome. For anything larger than a fix, please open an issue first so we can talk it through.

## Credits

Chaptercast is built on:

- [sherpa-onnx](https://github.com/k2-fsa/sherpa-onnx) (Apache-2.0), which runs speech recognition on the CPU;
- [FluidAudio](https://github.com/FluidInference/FluidAudio) (Apache-2.0), which runs it on the Neural Engine;
- NVIDIA's [Parakeet TDT 0.6B](https://huggingface.co/nvidia/parakeet-tdt-0.6b-v3) models, released under CC-BY-4.0. They're downloaded on first use, not distributed with Chaptercast;
- [egui](https://github.com/emilk/egui), [id3](https://github.com/polyfloyd/rust-id3) and other Rust crates listed in `Cargo.toml`;
- [ffmpeg](https://ffmpeg.org), which you install separately.

## Licence

MIT. See [LICENSE](LICENSE).
