# Utter — Handoff

*Last updated 2026-11-16. Read this before picking up the work on another machine or in a new Claude session.*

## Where things stand

- **What it is:** Utter is a cross-platform (macOS and Windows) desktop app written in Rust with egui. It combines Wispr Flow-style dictation with Granola-style meeting notes. See the [README](../README.md) for the feature list and the code tour.
- **State:** about 8.2k lines across 30 source files. **The code is written but has never been compiled on a real machine.** It was written against the exact source of each library version, and `cargo fmt` passes, but expect a first round of compile errors.
- **Repo:** https://github.com/kaushik-3009/utter. It is private, and `main` is the only branch.
- **Machines:**
  - **Mac:** 8 GB RAM, used for writing code only. Don't compile there unless you've planned for it: use `-j 2` and close other apps.
  - **Windows laptop:** the new machine for compiling, running and experiments.
- **CI:** `.github/workflows/ci.yml` runs fmt, `cargo test --no-default-features` and clippy on macOS and Windows on every push to `main`.
  - **This is the cheapest way to find compile errors.** It uses no local RAM.
  - The first run's macOS job failed straight away because the `macos-14` runner image is retired. The workflow now uses `macos-latest`.
  - The Windows job from that first run was still in progress when this doc was written. Check it with `gh run list`.
  - Each run uses about 150–300 free Actions minutes, because macOS minutes count 10×.

## Next steps, in order

1. **Get it compiling.**
   - Read the CI logs: `gh run view --log-failed`.
   - Otherwise run `cargo check --no-default-features` on Windows.
   - Fix errors file by file. Expect API mismatches in the egui 0.37, cpal 0.18, tray-icon 0.26 and whisper-rs 0.16 code.
2. **Make `cargo test --no-default-features` pass.** These tests check pure logic: textproc, templates, storage, config.
3. **Run the cloud-only build on Windows.**
   - Command: `cargo run --no-default-features`.
   - Add an OpenAI, Groq or OpenRouter key in Settings and test dictation.
4. **Build on-device Whisper:** `cargo run`. This needs CMake and the MSVC C++ build tools.
5. **Go through the test checklist in the README**, paying particular attention to the "known unknowns" below.
6. **Back on the Mac (planned, `-j 2`):** `cargo run --features metal`, and test the macOS-only behaviour (permissions, the menu-bar icon, LaunchAgent).

## Windows laptop setup

```powershell
winget install Git.Git Rustlang.Rustup Kitware.CMake GitHub.cli
```

```powershell
winget install Microsoft.VisualStudio.2022.BuildTools --override "--quiet --add Microsoft.VisualStudio.Workload.VCTools --includeRecommended"
```

```powershell
gh auth login
```

```powershell
gh repo clone kaushik-3009/utter
```

```powershell
cd utter
```

```powershell
cargo test --no-default-features
```

```powershell
cargo run --no-default-features
```

- Release build: `scripts\build-windows.ps1`. Set `NO_LOCAL=1` to build without Whisper.
- Data folder: `%APPDATA%\Utter`, which holds `settings.json`, `history.json`, `utter.log`, `models\` and `meetings\`.

## Known unknowns (verify first)

| # | Risk | What to check | Fallback |
|---|---|---|---|
| 1 | The overlay pill steals focus | Pastes land in the target app, not in Utter | Turn the overlay off in Settings |
| 2 | Hold-to-talk key release | Recording stops when the key is released | Use press-to-start mode |
| 3 | Background mode (window minimises instead of hiding) | Closing the window keeps shortcuts working, and tray → Open brings the window back | Rethink this in `ui/mod.rs` `handle_close` |
| 4 | System audio (cpal loopback) | WASAPI on Windows; Core Audio taps on macOS 14.6+ | Falls back to the mic only and shows a note |
| 5 | Voice commands grab the selection with Ctrl/⌘C | The selected text is replaced | Behaves as if nothing was selected |
| 6 | OpenRouter `input_audio` and the Hugging Face router URL | Cloud transcription works | Model IDs are free text, so any ID can be typed |
| 7 | Tray → Toggle meeting | Stopping from the tray loses the UI's unsaved live notes | Minor gap; known |

## Architecture in 60 seconds

```
hotkeys / tray / UI ──Cmd──► engine thread (recv_timeout 120 ms tick)
                                 ├─ worker threads: transcribe, llm, output, downloads
                                 ├─ meeting: two Tracks (mic "Me", system "Them") → chunked transcription
                                 └─ call detector (polls every 6 s)
UI ◄── Arc<Mutex<Shared>>  (status, history, meetings, toasts, levels)
```

- **Locking rule:** never hold two `Shared` locks at once. A statement like `x.lock().a = x.lock().b` deadlocks. This bug has already been caught once.
- **Where things live:**
  - dictation pipeline: `engine.rs`;
  - prompts: `llm.rs`;
  - per-app writing style: `app_context.rs` and `config.rs`;
  - spoken edits and snippets: `textproc.rs`;
  - the UI: `src/ui/`.
- **Feature flags:**
  - `local-whisper` (on by default) needs CMake.
  - `metal` adds GPU acceleration on Apple silicon.
  - `--no-default-features` builds the cloud-only version.

## Working agreements

- **"Build" means compile and test.** Only do it when the user asks.
- **On the 8 GB Mac,** never start heavy compiles without being asked. Prefer CI or the Windows laptop.
- **The user is new to Rust.** Explain fixes briefly in plain terms.

## Ideas after it works

- Store keys in the Keychain or Windows Credential Manager.
- Calendar integration, and call detection for Meet and Teams.
- Speaker diarization.
- Streaming transcription.
- A personal dictionary.
- A signed `.dmg` and `.msi`, with auto-update.
