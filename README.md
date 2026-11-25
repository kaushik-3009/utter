<p align="center"><img src="docs/icon-1024.png" width="96" alt="Utter icon"></p>

<h1 align="center">Utter</h1>

<p align="center"><b>Say it. We'll write it down.</b><br>
Talk instead of type, in any app. Record meetings and get notes that build on your own.</p>

<p align="center">
  <a href="https://github.com/kaushik-3009/utter/actions/workflows/ci.yml"><img src="https://github.com/kaushik-3009/utter/actions/workflows/ci.yml/badge.svg" alt="CI"></a>
  <img src="https://img.shields.io/badge/Windows-tested-3f6b4f" alt="Windows: tested">
  <img src="https://img.shields.io/badge/macOS-in%20progress-7d7468" alt="macOS: in progress">
  <img src="https://img.shields.io/badge/Rust-2024-2b2722" alt="Rust 2024">
  <img src="https://img.shields.io/badge/UI-Slint%201.18-2b2722" alt="Slint 1.18">
</p>

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/images/dictate-dark.png">
    <img src="docs/images/dictate-light.png" alt="Utter's Dictate page: hold a key, talk, and the text lands where your cursor is" width="860">
  </picture>
</p>

Utter is a desktop app for Windows and macOS, written in Rust with [Slint](https://slint.dev) for the interface. Think Wispr Flow and Granola in one small app that is private by default. Speech runs on your own computer (on the graphics card if you have one), and the AI services are ones you pick, with your own key. Utter has no servers of its own.

## What it does

### Dictation
- **Works in every app.** Hold **Right Alt** (Windows) or **⌥ Space** (Mac), talk, and let go. The text appears where your cursor is: Slack, VS Code, ChatGPT, a terminal. Double-tap to keep it listening hands-free.
- **Type as you speak.** Each phrase is typed when you pause, so you don't wait for the end.
- **Writes in the right tone for each app.** A tidy *Clean* tone in Slack, a proper *Email* in Outlook or Mail, a structured *AI prompt* in ChatGPT or Claude, a *Commit msg* in your editor. You can change the rule for any app. With no AI key, Utter still drops the ums and fixes capitals on your computer.
- **Voice commands.** Select text and hold **Ctrl+Alt+Space** (⌥⇧ Space on Mac), then say *"make this friendlier"* or *"translate to Spanish"*. With nothing selected, ask it to write something: *"reply saying I'll be ten minutes late"*.
- **Spoken edits, snippets and your words.** Say "new paragraph" or "scratch that". Say "my calendar link" to paste your link. Teach it names it gets wrong ("prio → Priya") with *Fix a word*.
- **History** keeps every dictation with the app and tone it was written in. You can search it, copy from it, and see the original wording.

### Meetings
- **Records both sides.** Your microphone is "Me" and your computer's audio is "Them", with no extra drivers. The transcript appears live.
- **Tells the other people apart.** After the call, an on-device speaker model splits "Them" into Speaker 1, Speaker 2, and so on. You can rename each one.
- **Your notes, plus AI.** Jot rough points while you talk. When you stop, Utter writes clean notes that expand your points with detail from the transcript. Click any line to edit it.
- **Templates:** general, 1:1, standup, customer call, interview, user research, lecture and brainstorm.
- **Ask a meeting, or all of them.** For example *"What did I promise John?"*. Answers say which meeting each point came from.
- **Upcoming & to-dos.** Add your calendar's private iCal link (no sign-in needed) to see what's next. Every open action item from your meetings is listed in one place.
- **Notices calls** in Zoom, Teams, Slack, Discord, Webex and Google Meet, and offers to take notes.
- Folders, search, playback from any line, re-transcribing with a better model, Markdown and Slack export.

<table>
  <tr>
    <td width="50%"><img src="docs/images/meeting-light.png" alt="Meeting notes written from your own notes and the transcript"></td>
    <td width="50%"><img src="docs/images/home-light.png" alt="The Meetings start page: coming up, and open to-dos from every meeting"></td>
  </tr>
  <tr>
    <td align="center"><sub>Notes that build on yours</sub></td>
    <td align="center"><sub>Coming up and open to-dos</sub></td>
  </tr>
  <tr>
    <td width="50%"><img src="docs/images/history-light.png" alt="History: every dictation, searchable"></td>
    <td width="50%"><img src="docs/images/meeting-dark.png" alt="Meeting notes in the dark theme"></td>
  </tr>
  <tr>
    <td align="center"><sub>Everything you've said, searchable</sub></td>
    <td align="center"><sub>Light, dark, or match the system</sub></td>
  </tr>
</table>

### Everywhere
- **On your computer, or with your own key.**
  - Speech to text on your computer:
    - **Whisper** (whisper.cpp) with GPU speed-ups (Apple Metal, Vulkan on any recent graphics card, CUDA): Tiny, Base, Small and Large v3 Turbo (full or compressed), in English-only and multilingual versions. Any other ggml Whisper model works too: paste a Hugging Face repo and file name, or a download link.
    - **Phonon** 2 and 2.5 from Fermion Research, based on NVIDIA Parakeet (about 160 MB, very fast English; 2.5 also comes multilingual). Install Fermion once (`pip install fermion-research torch safetensors soundfile scipy zstandard`) and Utter starts its local server when you pick Phonon.
    - Experimental: NVIDIA Nemotron streaming through sherpa-onnx, which types words as you speak (`--features streaming`; too slow on most laptop CPUs for now).
  - Speech to text in the cloud: OpenAI, Groq, OpenRouter or Hugging Face with your own key, or any OpenAI-style server you run (a Parakeet or faster-whisper server, for example).
  - AI writing: OpenRouter (a free model is the default), OpenAI, Groq or Ollama (free and local).
- **Keys stay safe.** They're kept in Windows Credential Manager or the macOS Keychain, or read from a `.env` file. Each key is sent only to the service it belongs to.
- **Light on your computer.** Written in Rust with a native interface. Idle with the Tiny model loaded, it uses about 170 MB of memory and next to no CPU. It's developed on an 8 GB MacBook Air.
- **Lives in the tray / menu bar.** Close the window and your shortcuts keep working. It can also start when you log in.

## How it works

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/images/architecture-dark.svg">
    <img src="docs/images/architecture-light.svg" alt="How Utter is put together: shortcuts, the tray, the window and the call watcher send commands to one engine thread, which runs a dictation pipeline and a meeting pipeline, saves to your data folder, and runs speech and AI on this computer or with your own key" width="900">
  </picture>
</p>

- **One engine thread** does the work. Shortcuts, the tray, the window and the call watcher all send it commands through one queue.
- **Slow jobs get their own threads:** transcribing, AI writing, pasting, downloads. That way recording never stutters.
- **The window never waits on the engine.** Every 50 ms it copies a snapshot of the engine's state, and lists are rebuilt only when something changed.

**One dictation, start to finish:**

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/images/dictation-dark.svg">
    <img src="docs/images/dictation-light.svg" alt="One dictation: hold the key, record, speech to text, spoken edits, tone for the app, then paste and save. With Type as you speak, steps 3 to 6 run at every pause" width="900">
  </picture>
</p>

## Shortcuts

| | Windows | macOS |
|---|---|---|
| Dictate (hold, or double-tap for hands-free) | Right Alt | ⌥ Space |
| Voice command on the selection | Ctrl + Alt + Space | ⌥ ⇧ Space |
| Paste the last dictation again | Ctrl + Alt + V | ⌥ ⇧ V |

You can change them in Settings → Shortcuts. If another app already uses a shortcut, Utter says so and suggests one that's free.

## Build and run

### Windows (the tested platform)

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

Downloads for both platforms come from one GitHub Release per version: see [docs/RELEASING.md](docs/RELEASING.md). The landing page is in `site/` (plain HTML, no build step).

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

That runs the fast logic tests, without the C++ Whisper build. CI runs them on Windows and macOS for every push, along with `cargo fmt` and `clippy`, and tagging a version (`git tag v0.2.0`) builds downloadable apps. For testing by hand, see the checklist in [docs/TESTING.md](docs/TESTING.md).

## Where your data lives

| | Windows | macOS |
|---|---|---|
| Folder | `%APPDATA%\Utter` | `~/Library/Application Support/Utter` |

- **`settings.json`:** your settings. API keys go to Credential Manager or the Keychain, not this file.
- **`history.json`:** your recent dictations.
- **`models\`:** downloaded Whisper models, plus `speakers\`.
- **`meetings\<date>\`:**
  - `meeting.json`: the transcript, your notes, the AI notes and the chat;
  - `notes.md`;
  - `audio.wav` (you) and `system.wav` (them).
- **`deleted\`:** deleted meetings, which you can recover.
- **`utter.log`:** errors, to help with debugging (capped at 1 MB).

## Code tour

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

## Status and what's next

Utter runs on Windows and on Apple silicon Macs. The Mac build is signed locally, not yet by Apple, so the first launch needs "Open Anyway". Next up:
- **Parakeet inside Utter.** Run NVIDIA's Parakeet with sherpa-onnx (which Utter already uses), so it works without Fermion or a separate server.
- **Signed installers and auto-update** (`.msi`, and a notarized `.dmg`).
- **Exporting notes** to Notion, Google Docs or a folder of your choice.
- **Keyboard navigation and screen-reader support** in the custom controls.
