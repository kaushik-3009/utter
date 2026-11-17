# Utter — Handoff

*Last updated 2026-11-17. Read this before picking up the work on another machine or in a new Claude session.*

## Tomorrow: build and test (written 2026-11-17)

GitHub Actions is blocked by a billing / spending-limit problem on the account, so nothing after the v0.1.4 tag has been compiled. Rust (stable, MSVC) is installed on the Windows PC in `~/.cargo/bin`, and the MSVC Build Tools were already there. **CMake** (needed by whisper.cpp) is installed in `C:\Program Files\CMake\bin`; open a new terminal so it's on the PATH.

Never compiled yet:
- Commit `e5ca443`: shortcut fallback (the old one keeps working if a new one fails), modifier keys released before paste/copy, warnings written to `utter.log`, per-app tone hint grouped by style, cream title bar, app icon (`winresource` build dependency, `ui/icons/app.ico`, `.icns` made in `scripts/bundle-macos.sh`).
- Uncommitted:
  - Start / stop / error chimes on Windows (`src/output.rs`, `PlaySoundW` from winmm).
  - Call detection for Teams, Meet (any browser), Slack, Discord and Webex through the Windows microphone-privacy registry (`src/detect.rs`, `src/engine.rs`).
  - API keys stored in Windows Credential Manager / macOS Keychain (`src/secrets.rs`, `src/config.rs`, the `keyring` crate). Keys already in `settings.json` move over on first start.

Run these in a terminal opened after the installs:

```powershell
cargo fmt --check
```

```powershell
cargo test --no-default-features
```

```powershell
cargo clippy --no-default-features -- -D warnings -A clippy::too_many_arguments
```

```powershell
cargo run --release
```

Then check by hand:
- The window, taskbar and `Utter.exe` show the new "u." icon.
- With the sound setting on, the start and stop chimes play.
- Join a Teams or Google Meet call: within a few seconds Utter offers to take notes.
- Add a key in Settings: it shows in Credential Manager (Windows Credentials, "Utter") and is blank in `%APPDATA%` → `Utter` → `settings.json`.
- Set a shortcut another app already owns: the error says the old shortcut still works, and it does.

## Where things stand

- **What it is:** Utter is a cross-platform (macOS and Windows) desktop app written in Rust. The interface is built with **Slint 1.18** (it was egui until 2026-11-17). It combines Wispr Flow-style dictation with Granola-style meeting notes. See the [README](../README.md) for the feature list and the code tour.
- **State:** about 8k lines of Rust plus about 2k lines of Slint markup in `ui/`. **The code is written but has never been compiled on a real machine.** It was written against the exact source of each library version, and `cargo fmt` passes, but expect a first round of compile errors.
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
   - Fix errors file by file. Expect API mismatches in the Slint 1.18 markup and glue (`ui/*.slint`, `src/ui/`), cpal 0.18 and whisper-rs 0.16 code. Slint markup errors show up as a panic in `build.rs` with the file and line.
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
| 1 | The overlay pill steals focus | Pastes land in the target app, not in Utter. The pill is a second Slint window; a winit attributes hook gives it `with_active(false)` | Turn the overlay off in Settings |
| 2 | Hold-to-talk key release | Recording stops when the key is released | Use press-to-start mode |
| 3 | Background mode (window hides; `run_event_loop_until_quit` keeps running) | Closing the window keeps shortcuts working, and tray → Open brings the window back | See `wire_window` and `wire_tray` in `src/ui/mod.rs` |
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
  - the UI: layout in `ui/*.slint` (one file per page, plus `theme.slint` for colours and widgets and `state.slint` for the data the pages share), Rust glue in `src/ui/`. A 50 ms timer copies `Shared` into the window; lists are rebuilt only when the engine signals a change.
- **Feature flags:**
  - `local-whisper` (on by default) needs CMake.
  - `metal` adds GPU acceleration on Apple silicon.
  - `--no-default-features` builds the cloud-only version.

## Working agreements

- **"Build" means compile and test.** Only do it when the user asks.
- **On the 8 GB Mac,** never start heavy compiles without being asked. Prefer CI or the Windows laptop.
- **The user is new to Rust.** Explain fixes briefly in plain terms.

## Ideas after it works

- Calendar integration. (Keys in the Keychain / Credential Manager and Meet/Teams call detection are written; see "Tomorrow" above.)
- Call detection for Meet and Teams on macOS (Windows only for now).
- Speaker diarization.
- Streaming transcription.
- A personal dictionary.
- A signed `.dmg` and `.msi`, with auto-update.
