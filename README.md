<p align="center"><img src="docs/icon-1024.png" width="96" alt="Utter icon"></p>

<h1 align="center">Utter</h1>

<p align="center"><b>Say it. We'll write it down.</b><br>
Talk instead of type, in any app. Record meetings and get notes that build on your own.</p>

<p align="center"><a href="https://github.com/kaushik-3009/utter/releases/latest">Download for Windows or macOS</a></p>

![Utter's Dictate page](docs/screenshot-dictate.png)

Utter is a desktop app for macOS and Windows, written in Rust with [Slint](https://slint.dev) for the interface. Think Wispr Flow and Granola in one small, private, bring-your-own-key app.

### Dictation (Wispr Flow-style)
- **Works everywhere.** Hold a shortcut (⌥ Space on Mac), speak, and let go. The text is pasted wherever your cursor is: Slack, VS Code, ChatGPT, your terminal.
- **Knows where you are.** With AI polish on, the writing style follows the app: casual in Slack, a proper email in Mail, a structured prompt in ChatGPT or Claude, verbatim in the terminal. You can edit the rules.
- **Voice commands.** Select text anywhere, hold ⌥⇧ Space and say *"make this friendlier"* or *"translate to Spanish"*. With nothing selected, ask it to write something: *"reply saying I'll be 10 minutes late"*.
- **Spoken edits and snippets.** Say "new paragraph" or "scratch that". Say "my calendar link" and your link appears.
- **Paste last** (⌥⇧ V) re-inserts your last dictation. Auto-stop on silence, a length limit, and a warm model so dictation starts instantly.
- **Your stats.** Words today, words this week, words per minute, time saved compared with typing, and your streak.

### Meetings (Granola-style)
- **Records both sides.** Your microphone ("Me") plus your computer's audio ("Them"), with no extra drivers. The transcript appears live.
- **Your notes + AI.** Jot rough notes while you talk. When you stop, the AI writes clean notes that expand your points with details from the transcript.
- **Templates:** general, 1:1, stand-up, customer call, interview, user research, lecture, brainstorm, or your own.
- **Ask your meeting.** Ask anything, or click *"Draft a follow-up email"* or *"What did I commit to?"*.
- **Auto titles, search, pause and resume.** It also notices when a Zoom call starts and offers to take notes.

### Everywhere
- **On-device or bring your own key.** Run Whisper locally with Hugging Face models, or use OpenAI, Groq, OpenRouter, Hugging Face Inference, or any OpenAI-compatible server. For AI, use OpenRouter, OpenAI, Groq, or Ollama (free and local).
- **Lives in the menu bar.** Close the window and your shortcuts keep working. It can also launch at login.
- **Private by default.** Everything stays on your computer. Utter has no servers.

---

## Tonight: build and test

> ⚠️ **None of this code has been compiled yet.** It was written against the exact source of each library version (Slint 1.18, cpal 0.18, whisper-rs 0.16, and so on), but expect a handful of compile errors on the first build. Paste them into Claude; they're usually quick fixes.

### 1. One-time setup (≈5 min)

```bash
xcode-select --install
```

```bash
brew install cmake
```

### 2. Check the logic first (light on RAM)

This skips the C++ Whisper build and uses only 2 CPU cores:

```bash
cargo test --no-default-features -j 2
```

### 3. Run the full app

```bash
cargo run --features metal -j 2
```

- The first build compiles whisper.cpp and around 400 crates: **10–20 minutes, about 3–4 GB peak RAM**. Close other heavy apps first. Later builds take seconds.
- If whisper.cpp fails to build, run the cloud-only version with `cargo run --no-default-features -j 2`.

### 4. Make a real app (optional)

```bash
./scripts/bundle-macos.sh
```

This produces `dist/Utter.app`. Its `Info.plist` contains the microphone and system-audio permission prompts, so macOS gives the permissions to *Utter* rather than your terminal. On Windows, run `scripts\build-windows.ps1`.

Want to save your laptop entirely? Push to GitHub and `.github/workflows/ci.yml` builds and tests on macOS and Windows. Tag a version (`git tag v0.1.0 && git push --tags`) to get downloadable builds.

### 5. Permissions (macOS)

| What | Where | Why |
|---|---|---|
| Microphone | Asked on first recording | To hear you |
| Accessibility | System Settings → Privacy & Security → Accessibility | To press ⌘V / ⌘C for you in other apps |
| System audio recording | Asked on first meeting (macOS 14.6+) | To record the other people on a call |

With `cargo run`, these permissions go to **your terminal app**. Restart the terminal after changing them.

### Phonon: a small local English model (optional)

[Phonon](https://huggingface.co/FermionResearch/Phonon-2) from Fermion Research is a compressed version of NVIDIA's Parakeet, about 160 MB. Its makers call it the most accurate open English speech model under 900 MB. Utter talks to it through Fermion's local server, which runs on the CPU on Windows, macOS and Linux.

One-time setup (Windows: the normal `torch` wheel is already the CPU build):

```bash
pip install fermion-research torch safetensors soundfile scipy zstandard
```

Keep the server running while you use Utter:

```bash
fermion serve phonon-2
```

Then pick **Phonon (local)** on the Models page. The model name must match the one you served: `phonon-2`, `phonon-2.5-en` (more accurate English) or `phonon-2.5` (25 languages). The server listens on `http://127.0.0.1:8000/v1`. Your vocabulary is sent as hotwords. The weights are licensed CC-BY-4.0.

### 6. Test checklist

**Dictation**
- [ ] Models → download **Base (English)** → it shows "In use"
- [ ] Hold **⌥ Space** in Notes, speak, release → the text is pasted there
- [ ] The floating pill appears and **doesn't steal focus**
- [ ] AI polish on + OpenRouter key → dictate into Slack (Clean) vs Mail (Email). History shows the app name
- [ ] Say "first line new line second line" → two lines
- [ ] Add a snippet, say it → the expansion is pasted
- [ ] Select text, hold **⌥⇧ Space**, say "make this shorter" → the selection is replaced
- [ ] **⌥⇧ V** pastes the last dictation again
- [ ] Press-to-start mode + auto-stop → stops after the silence you chose
- [ ] Dictate page shows stats

**Meetings**
- [ ] Start recording, play a YouTube video and talk → "Me" and "Them" lines appear
- [ ] Type in "My notes", then Pause / Resume → Stop & save
- [ ] Notes include your points; the auto-title replaces "Meeting · date"
- [ ] Switch template → Rewrite notes. Ask tab → "Draft a follow-up email"
- [ ] Search finds a meeting by a word from its transcript
- [ ] Join a Zoom call → banner and notification "Take notes?"
- [ ] Re-transcribe after downloading a bigger model

**App**
- [ ] Close the window → Utter stays in the menu bar; the shortcut still works; menu → Open Utter
- [ ] Settings → Open Utter when I log in → `~/Library/LaunchAgents/app.utter.plist` exists
- [ ] Menu → Quit Utter quits (unless a meeting is recording)

### Known unknowns to verify tonight

1. **Overlay focus.** The pill is its own Slint window, created with winit's `with_active(false)` (and no taskbar button on Windows). If pastes land in the wrong window, turn the overlay off and tell Claude.
2. **Key-release on macOS.** "Hold to talk" needs key-up events. If recording never stops, use press-to-start mode.
3. **Tray / menu-bar mode.** Closing the window hides it; the event loop keeps running for the tray icon, the shortcuts and the pill. Check that "Open Utter" brings it back.
4. **System audio.** Uses cpal's loopback: WASAPI on Windows, Core Audio taps on macOS 14.6+. On older macOS it falls back to the mic only and shows a note.
5. **Voice commands** copy your selection by pressing ⌘C. In apps that block that, it behaves as if nothing was selected.
6. **OpenRouter audio** (`input_audio`) and the **Hugging Face router URL** are best guesses. Model names age quickly; you can type any id.

---

## Where your data lives

| | macOS | Windows |
|---|---|---|
| Folder | `~/Library/Application Support/Utter` | `%APPDATA%\Utter` |
| `settings.json` | Settings and API keys (file mode 600) | |
| `history.json` | Last 500 dictations | |
| `utter.log` | Errors, to help debugging (capped at 1 MB) | |
| `models/` | Downloaded Whisper models | |
| `meetings/<date>/` | `meeting.json`, `notes.md`, `audio.wav` (you), `system.wav` (them) | |
| `deleted/` | Deleted meetings (recoverable) | |

## Code tour

| File | What it does |
|---|---|
| `src/main.rs` | Opens the window (`--background` starts it tucked away) |
| `src/engine.rs` | Off-UI-thread work: dictation and command pipelines, meetings (two audio tracks), notes, Q&A, downloads, call detection |
| `src/audio.rs` | Mic and system-audio capture, level meter, 16 kHz resampling, WAV files |
| `src/transcribe.rs` | Speech to text: whisper.cpp on-device, or cloud BYOK |
| `src/llm.rs` | Prompts for polish, voice commands, meeting notes, titles, Q&A |
| `src/templates.rs` | Meeting-notes templates |
| `src/textproc.rs` | Spoken edits ("new line", "scratch that") and snippets |
| `src/app_context.rs` | Which app you're dictating into |
| `src/detect.rs` | Notices Zoom calls |
| `src/output.rs` | Paste, type or copy; grab the selection; sounds; notifications; error log |
| `src/hotkey.rs` | Three global shortcuts |
| `src/autostart.rs` | Launch at login |
| `src/models.rs` | Whisper model catalog and Hugging Face downloads |
| `src/storage.rs` | History and meetings on disk; Markdown export; search |
| `src/config.rs` | Settings, app rules, provider presets |
| `ui/*.slint` | The interface in Slint markup: theme and widgets, the five pages, the floating pill, the tray menu |
| `src/ui/` | The Rust side of the interface: copies engine state into the window and handles its buttons |
| `build.rs` | Compiles the `.slint` files at build time |

## Ideas for next

- Store API keys in the macOS Keychain or Windows Credential Manager
- Calendar integration: meeting titles and attendees, and detection for Meet and Teams too
- Speaker diarization within "Them" (who said what among the other people)
- Streaming transcription while you talk (show words before you let go)
- Personal dictionary learned from your corrections
- Signed, notarized `.dmg` and `.msi`, plus auto-update
