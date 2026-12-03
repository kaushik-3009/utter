# Contributing to Utter

How to build, run and test Utter, and where things are in the code. What Utter is and does is in the [README](README.md).

## Build and run

### Windows

One-time setup:

```powershell
winget install Git.Git Rustlang.Rustup Kitware.CMake LLVM.LLVM
```

```powershell
winget install Microsoft.VisualStudio.2022.BuildTools --override "--quiet --add Microsoft.VisualStudio.Workload.VCTools --includeRecommended"
```

For the graphics-card speed-up, also install the [Vulkan SDK](https://vulkan.lunarg.com/sdk/home#windows). Then build:

```powershell
powershell -ExecutionPolicy Bypass -File scripts\build-windows.ps1
```

This makes `dist\Utter.exe` (about 4–5 minutes the first time).
- It turns on Vulkan when the SDK is installed. `$env:GPU = "cuda"` uses CUDA instead, and `"none"` builds for the CPU only.
- It includes speaker detection, unless you set `$env:SPEAKERS = "0"`.
- `$env:NO_LOCAL = "1"` builds a cloud-only version with no Whisper, which needs nothing but Rust.

### macOS

```bash
xcode-select --install
```

```bash
brew install cmake
```

```bash
cargo run --release --features metal
```

To make a real app bundle, run `./scripts/bundle-macos.sh`. It writes `dist/Utter.app`, and its `Info.plist` asks for the microphone and system-audio permissions:

| Permission | Where | Why |
|---|---|---|
| Microphone | Asked on the first recording | To hear you |
| Accessibility | System Settings → Privacy & Security → Accessibility | To paste and copy for you in other apps |
| System audio recording | Asked on the first meeting (macOS 14.6+) | To record the other people on a call |

To release, run `./scripts/release.sh` on a Mac and `scripts\release-windows.ps1` on Windows. Both upload to the same GitHub Release. The landing page is in `site/` (plain HTML, no build step).

### API keys

Add keys in Settings → API keys, or put them in a `.env` file. Utter looks for it in the folder it runs from, next to `Utter.exe`, and one folder up.

```env
OPENROUTER_API_KEY=...
OPENAI_API_KEY=...
GROQ_API_KEY=...
HF_TOKEN=...
```

`.env` is git-ignored. A key saved in Settings wins over one from `.env`.

### Try it without recording anything

Demo mode fills its own data folder with sample meetings, dictations, folders and a calendar. AI replies are canned there, and your real data isn't touched:

```powershell
$env:UTTER_DEMO = "1"; .\dist\Utter.exe
```

### Speaker detection models

Telling voices apart needs two small models, about 32 MB, in `<data folder>\models\speakers\`:
- `pyannote-segmentation-3.0.onnx`: the `model.onnx` from [sherpa-onnx-pyannote-segmentation-3-0](https://github.com/k2-fsa/sherpa-onnx/releases/tag/speaker-segmentation-models), renamed.
- [`wespeaker_en_voxceleb_resnet34_LM.onnx`](https://github.com/k2-fsa/sherpa-onnx/releases/download/speaker-recongition-models/wespeaker_en_voxceleb_resnet34_LM.onnx)

Without them, the other side of a call stays labelled "Them".

### Tests

```bash
cargo test --no-default-features
```

That runs the fast logic tests, without the C++ Whisper build.

### Other speech engines

- **Phonon** (Fermion Research, based on NVIDIA Parakeet): install Fermion once, and Utter starts its local server when you pick Phonon in Speech & AI:

  ```bash
  pip install fermion-research torch safetensors soundfile scipy zstandard
  ```

- **Nemotron streaming** (experimental, sherpa-onnx): build with `--features streaming` and put the model's folder in `<data folder>/streaming/`. It's too slow on most laptop CPUs for now.

## Code tour

One engine thread does the work: shortcuts, the tray, the window and the call watcher send it commands through one queue. Slow jobs (transcribing, AI writing, pasting, downloads) get their own threads, so recording never stutters. The window never waits on the engine: every 50 ms it copies a snapshot of the engine's state, and rebuilds lists only when something changed.

| Where | What it does |
|---|---|
| `src/engine.rs` | The engine thread: dictation and voice commands, meetings (two audio tracks), notes, Q&A, downloads |
| `src/audio.rs`, `src/live.rs` | Mic and system-audio capture, levels, 16 kHz resampling; cutting phrases at pauses for live typing |
| `src/transcribe.rs` | Speech to text: whisper.cpp on-device, or a cloud service with your key |
| `src/speakers.rs` | Who said what on a call (sherpa-onnx speaker diarization) |
| `src/llm.rs`, `src/templates.rs` | Prompts for tones, voice commands, meeting notes, titles and Q&A; the notes templates |
| `src/textproc.rs` | Spoken edits, snippets, your words, on-device clean-up |
| `src/app_context.rs` | Which app you're dictating into, and its tone |
| `src/hotkey.rs`, `src/keyhook.rs` | Global shortcuts, including one-key holds like Right Alt |
| `src/output.rs` | Paste, type or copy; grab the selection; sounds and notifications |
| `src/detect.rs`, `src/calendar.rs` | Noticing calls; your calendar from its iCal link |
| `src/storage.rs`, `src/secrets.rs`, `src/config.rs` | History and meetings on disk; keys in the OS password store; settings |
| `src/models.rs`, `src/player.rs`, `src/demo.rs` | Whisper model downloads; meeting playback; demo data |
| `ui/*.slint` | The interface: `theme.slint` holds the colours (light and dark) and widgets, then one file per page |
| `src/ui/` | The Rust side of the interface: copies engine state into the window and handles its buttons |
