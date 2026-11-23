# Utter — Handoff

*Last updated 2026-11-23. Read this before picking up the work on another machine or in a new Claude session.*

## Next: the Mac port (start here)

Everything up to commit `2905cd8` was built, tested and used on Windows (60 tests pass, Clippy clean). **None of it has been compiled on macOS.** CI is blocked by GitHub billing, so the last Mac build anyone made was v0.1.4. Expect a round of compile errors.

- **Build:** `cargo build --release --features metal -j 2`. The Mac has 8 GB RAM: keep `-j 2`, run one build at a time, and run it in the background. Leave out `vulkan` (Windows/Linux GPU) and `speakers` (sherpa-onnx; its prebuilt libs and DLL loading are only set up for Windows so far).
- **Fast first check:** `cargo check --no-default-features` finds most Rust and Slint errors without building whisper.cpp.
- **Windows-only code to gate or port:** `keyhook.rs` (one-key shortcuts such as Right Alt; macOS uses Alt+Space via `hotkey.rs`), `paint_frame` in `src/ui/mod.rs` (DWM title bar), `calendar::pick_file`, call detection in `detect.rs`, the Phonon job object, `PlaySoundW` chimes. Files with `cfg` gates already: app_context, audio, autostart, calendar, config, detect, hotkey, keyhook, output, phonon, secrets, speakers, transcribe, ui/dictate, ui/mod. Keep Windows behaviour unchanged.
- **Run on sample data:** `UTTER_DEMO=1 ./target/release/utter` (data goes to `~/Library/Application Support/Utter-demo`, or wherever `config::data_dir` puts it on macOS). Check every page in light and dark.
- **App bundle:** `scripts/bundle-macos.sh` makes an ad-hoc signed `dist/Utter.app`. The signature changes on every rebuild, so macOS asks for Microphone, Accessibility and Input Monitoring again each time.
- **Permissions:** the user grants them; don't click through them. Record which ones each feature needs.
- **Keys:** `.env` is git-ignored, so the Mac has none. Copy it over by hand or add keys in Settings (they go to the Keychain). Never print them.
- **Then test by hand** with `docs/TESTING.md` (Mac shortcuts: ⌥ Space, ⌥⇧ Space, ⌥⇧ V).
- **Git:** work on a `mac-port` branch; commit and push only when the user says so.

## Building on Windows (verified 2026-11-17)

The app now builds and runs on the Windows laptop: `cargo test --no-default-features` (26 pass), Clippy clean, `cargo build --release` works. Besides Rust and the MSVC Build Tools it needs **CMake** and **LLVM** (whisper.cpp's bindings need `libclang`), both installed with winget. Before building, in a new terminal:

```powershell
$env:LIBCLANG_PATH = "C:\Program Files\LLVM\bin"
```

**Use `scripts\build-windows.ps1` for release builds.** With MSVC, the `cmake` crate replaces CMake's Release flags and drops `/O2`, so whisper.cpp builds unoptimized and dictation is about 20× slower. The script sets `CMAKE_C_FLAGS_RELEASE` / `CMAKE_CXX_FLAGS_RELEASE` with `/O2`. If you change them, run `cargo clean --release -p whisper-rs-sys` first, because cargo won't notice. The v0.1.4 Windows build likely has this slowdown. With the fix, plus `audio_ctx` sized to the clip (`src/transcribe.rs`), a 10 s clip on base.en takes about 0.7 s on the i5-10300H.

**Live typing** (Settings → Dictation → "Type as you speak", on by default): while you talk, `src/live.rs` cuts the audio at each pause of about 0.5 s, and a typing thread in `engine.rs` (`type_phrases`) transcribes each phrase and pastes it right away (or types it, if Output is set to Type: Windows 11 Notepad scrambles fast typed text, so pasting is the default). In hold-to-talk mode, `output::deliver_live` lets go of the shortcut's modifier keys while typing and presses them again while the shortcut is still down. Voice commands and Copy-only output still work on the whole recording. Test it on a WAV: `cargo test --release live_on_wav -- --ignored --nocapture` with `UTTER_BENCH_WAV` and `UTTER_BENCH_MODEL`.

**Words while you talk (2026-11-18):** besides cutting at pauses, the engine sends the phrase so far for a "look" every 0.25 s of new audio, and at once when there's a 0.12 s gap between words (`LiveRun::look` in `engine.rs`). A look in a word gap types every word it heard; other looks type all but the last two (or what the previous look agreed on). Words Whisper marks as cut off ("ch-", "Let's...") wait. A look that loops or has more words than the audio could hold is ignored (`live::implausible`). When a phrase ends right after a gap look, that look's text is reused instead of transcribing again. Nothing typed is ever deleted. Whisper's window stays at least 256 frames: 128 was ~100 ms faster but made it loop on short clips. Each look costs ~0.3–0.45 s on base.en (~0.13 s on Phonon), and that sets the pace.

**Keep the CPU free while dictating:** Slint's `animation-tick()` redraws at full frame rate, and the recording pill, level bars and record button used it: Utter took ~97% of a core during dictation, which slowed Phonon's checks. They now read `Clock.t` (`ui/theme.slint`), which the 50 ms UI timer advances only while something is moving (34% of a core in the same test). Don't bring back `animation-tick()`.

**One-key shortcuts** (Windows): a shortcut can be one key held on its own, like `RightAlt` (the new Windows default), `RightCtrl`, `CapsLock` or `F13`–`F24`. These use a low-level keyboard hook (`src/keyhook.rs`), because `RegisterHotKey` needs a modifier plus a key. The key is hidden from other apps while it's a shortcut, so a lone Alt can't open menus. `UTTER_TIMING=1` logs how long each live phrase spends in speech-to-text, polish and paste.

**Speed tuning (2026-11-18):**
- **On-device Whisper** (`src/transcribe.rs`, `local`):
  - It keeps both the model and its working memory loaded between dictations, with flash attention on.
  - It uses one thread per physical core. With every hyper-thread, a 10 s clip on base.en swung between 0.85 and 2.3 s; with 4 threads it held at about 0.8 s. `UTTER_WHISPER_THREADS` overrides the count.
  - Clips under 20 s skip timestamps.
  - Whether a model is English-only is read from the model itself, so custom files with any name work.
  - A downloaded custom file must start with the GGML magic number, or it's deleted and the user is told why.
- **Phonon:**
  - HTTP clients are shared, so connections stay open (`net::client`), which also helps the cloud providers and polish.
  - The "is the server up?" check is skipped while it keeps answering. A connection error re-checks and retries once.
  - The server runs at normal priority: above normal, it starved the mic thread (buffer overruns). The mic callback thread is time-critical instead (`audio.rs`).
  - Fermion's own thread default (8 here) beat `--threads 4`, so it's left alone.

**Whisper on the graphics card (2026-11-18):** `scripts\build-windows.ps1` builds with `--features vulkan` when the Vulkan SDK is installed (`winget install KhronosGroup.VulkanSDK`; it puts `VULKAN_SDK` in the machine environment). `$env:GPU = "cuda"` or `"none"` picks otherwise. On the GTX 1650 Ti, base.en takes ~115 ms for the 10 s clip (CUDA: ~210 ms, CPU: ~1 s), and each live look 25–80 ms (CUDA: 67–148 ms, CPU: 250–650 ms). Vulkan wins and also runs on AMD and Intel cards, so it is the default. CUDA 13 also needs `bind` on PATH at run time (`cudart64_13.dll`).
- Vulkan lists the Intel UHD chip first, and on it Whisper is no faster than the CPU. `local::pick_gpu` in `src/transcribe.rs` prefers a dedicated NVIDIA/AMD/Arc card (then the most memory). `UTTER_GPU=off` runs on the CPU, `UTTER_GPU=<n>` picks a device. The sidebar label ends in "· GPU" when it's on one.
- GPU builds go in `<drive>:\utter-build`: MSBuild fails on paths over 260 characters ("FTK1011") inside `target\…\ggml-vulkan`.
- CUDA builds need `CUDA_PATH_V13_5` (set by the installer, but only in new terminals) and `CUDAARCHS=75` keeps the build to this card.
- The Vulkan build needs `vulkan-1.dll` at run time, which every GPU driver installs; a PC without one (some VMs) won't start this build.

**True streaming (tried 2026-11-18, parked):** `src/streaming.rs` (feature `streaming`, off by default) runs NVIDIA's Nemotron Speech Streaming 0.6B (int8, 160 ms chunks) through sherpa-onnx 2.0.1 (`shared` feature: its static libs are /MT and clash with whisper.cpp's /MD). It types word by word, but needs ~1 s of CPU per 1 s of speech on the i5-10300H, so it can't keep up. Its DLLs must sit next to the exe or Windows loads an old system `onnxruntime.dll` (1.17) and it crashes.

**Your words (2026-11-18):** `textproc::fix_vocabulary` runs on every transcript (all engines, live looks included). It fixes the capitals of your terms, applies `heard -> meant` fixes, and replaces words that sound like a term (same first letter, vowel-tolerant edit distance; ≤1.5 for names up to 7 letters). Common words never change. History → "Teach a word" adds a fix from any dictation.

**Meetings (2026-11-18):**
- **Ask all meetings** (top of the meeting list): `storage::context_for_question` picks the 8 meetings that best match the question (title words count triple, plus a little for being recent) and sends their notes and transcripts, up to 60k characters. Answers name the meeting each point came from.
- **Folders:** More → "Move to a folder…" files a meeting (`Meeting::folder`); folder pills above the list filter it. "Open folder" in that menu is now "Show its files".
- **Calendar:** Settings → Meetings → "Your calendar" takes a secret iCal link (Google, Outlook, iCloud). `src/calendar.rs` parses it (daily and weekly repeats, EXDATE, moved instances, cancelled events; TZID times are read as local time). It's refreshed every 5 minutes. The start screen lists what's coming up with "Take notes". When an event starts, a banner and notification offer notes. A meeting started then is named after the event and keeps its invitees, who are passed to the AI for notes and Ask. A path to an exported `.ics` file works too.
- **Ask all, more:** it keeps to the folder pill you picked ("Ask all of Acme"). Answers show a "From" row of the meetings they name, as pills that open them. Click the row again to go back to the start page.
- **Tasks:** checkboxes in AI notes can be ticked; that edits `notes` (`storage::toggle_task`) and saves.
- **Edit notes:** the AI notes can be edited by hand (Notes tab → "Edit notes", `Cmd::SetNotes`). The start page (no meeting selected) is the Meetings home, with "Coming up".

**Hands-free (2026-11-18):** in hold-to-talk mode, double-tap the shortcut (two presses within 0.45 s, the first under 0.35 s) and it keeps listening without holding, ignoring silence, until you press it once more (`State::tap`, `Active::locked` in `engine.rs`). A single short tap still just stops. Verified end to end with `e2e_handsfree.ps1` (scratchpad): the whole clip typed live on the GPU.
- **Template:** with no notes yet, the template picker sits under "Write notes"; after, it says which one was used.

**Demo mode (2026-11-18):** start Utter with `UTTER_DEMO=1` and it uses `%APPDATA%\Utter-demo` instead of `%APPDATA%\Utter` (models are still shared). The first start fills it with sample meetings (folders Acme, Hiring and Team; notes, my notes, Me/Them transcripts, chats), dictation history, Your words, and a calendar file whose events are rewritten on every start, one starting in a minute so the banner shows (`src/demo.rs`). AI replies are canned, so Write notes, Ask and Ask all work without a key. The sidebar says "Demo data". Delete `Utter-demo` to start fresh. Used for UI walkthroughs: `uishot.ps1` in the session scratchpad clicks and screenshots the window and refuses if a person used the PC in the last minute.

**Playback, speakers, picking several (2026-11-18):**
- **Playback:** in a meeting's Transcript tab, each line's time is a "▶" link. It plays the recording from that line, with the mic and computer-audio tracks mixed (`src/player.rs`, cpal output, linear resampling to the speakers' rate). While it plays, a bar shows "Playing mm:ss / mm:ss" with Stop, and the line being played turns green. Opening another meeting stops it.
- **Speaker names:** the "Speakers" row renames a speaker in that meeting ("Them" → "Priya"). The name is stored in `Meeting::speaker_names`; segments keep the recorded label. Copy, Markdown and the AI all see the name.
- **Picking several in History:** "Select" next to the search box adds tick boxes to each dictation. You can then copy the ticked ones together (oldest first) or delete them after a confirmation (`Cmd::DeleteDictations`).
- **Demo audio:** demo meetings get a quiet placeholder `audio.wav` (soft tones where people speak), so playback can be tried.
- **Editing notes in place:** click any line of the AI notes or My notes to change it right there. Its bullet, task box, number or heading stays (`storage::line_parts`, `set_line`). Enter saves and opens a "new point" field below, shaped like the line above (`insert_line`: a task gives an open task, a numbered item the next number). An empty Enter stops, and saving a line empty removes it. "+ Add a line" adds at the end, and "Edit all as text" keeps the whole-Markdown editor. The field shows plain text, and `storage::keep_emphasis` puts the bold, italic and code back on the words that are still there. Clicking another line, or "+ Add a line", saves what was open (`commit` in `ui/markdown.slint`), and switching meetings closes it. Command: `Cmd::EditNoteLine`.
- **Upcoming & to-dos:** a row at the top of the meeting list (and clicking Meetings in the sidebar again) opens the start page. Under Coming up, it lists every open action item from all meetings' notes, newest first, with the meeting it came from. Tick one there, or click the meeting to open it (`TodoRow`, built in `meetings::refresh`). The meeting header now shows folder · date · length · "With <people>" instead of the word count and model.
- **Sharing a meeting (More menu):** "Copy for Slack" copies the notes in Slack's format (*bold* headings, • bullets, ☐/☑ tasks; `Meeting::to_slack`). "Email the notes…" opens a draft in your default mail app, addressed to any invited people with email addresses. Nothing is sent. If the notes are too long for a `mailto:` link, they go to the clipboard instead (`Meeting::to_email`, `storage::url_encode`).
- **One page width:** every page now uses `Theme.column` (660px).
- **Ask cites moments:** the per-meeting Ask prompt asks the AI to cite transcript times like [12:34]. `storage::cited_times` turns them into "Hear it" chips under the answer. Clicking one opens the Transcript tab and plays from that moment, with the line lit up. In demo mode, the canned answer quotes the meeting's own transcript lines with their times.
- **First run:** on the Welcome, steps 2 and 3 mark themselves done after the first dictation (`AppState.has-last`). Step 3 has a practice box that shows your real shortcut. To see the Welcome again in demo mode, set `"onboarded": false` in `%APPDATA%\Utter-demo\settings.json`.
- **Shorter Settings and Speech & AI:** Per app shows 5 apps and a "Show all N apps" link (`AppState.all-rules`, trimmed in `settings_page::refresh`; adding an app shows them all). Hearing shows on-device Whisper, OpenAI and Groq, and a "More services" link reveals the rest (with "Show fewer" to fold them again). A selected service from the rest keeps them all visible. Per app also has "Show fewer".
- **To-dos you can undo:** ticking an item on the Meetings start page keeps it listed (filled box, greyed) so a wrong tick can be unticked. `UiState.todos_done` remembers them until you open a meeting. Counts use `AppState.todos-open`. The call banner now sits inside the start page column and scrolls with it.
- **1:1 names, tone, Play recording:** in a meeting with exactly one invited person (not an email), "Them" shows as that name (`Meeting::speaker_name`; a rename still wins). On Dictate, with AI polish off the Verbatim tone shows as picked; picking another tone turns polish on, and picking Verbatim turns it off. The Transcript tab has a fixed-width "Play recording" slot beside search, which becomes the playing indicator, so the search box never resizes.
- **Start page leads with what matters:** with meetings coming up or to-dos waiting, the New meeting form folds to "Start recording" plus a "Title, template and who to record" link (`StartView.compact`). Ticked boxes in notes and to-dos now draw a white check. The tone hint keeps two lines of room so switching tone doesn't make the page jump.
- **Tidier rows:** History actions (Copy, Teach a word, Delete) sit on the meta line; Delete asks "Delete it / Keep" inline. Per app shows proper names (`dictate::title_case`, e.g. "VS Code") as text; the rule key stays as typed, so change one by removing and adding. Your words is a bordered box. A shortcut conflict shows in amber with a "Use … instead" button. API key status and slider values are right-aligned.
- **Plainer setup:** History uses the same app names as Per app (`title_case`, which knows code → VS Code, msedge → Edge, winword → Word). Delete and Remove links are muted, not faint. With no calendar set, Settings shows "Find my Google link" and "Find my Outlook link" buttons that open those settings pages. The "Other Whisper models" form hides behind "Use another Whisper model" until you have one.
- **Sidebar icons:** `NavItem` takes an `icon` (an SVG path in a 24-unit box, drawn as a 1.6px line) and puts a soft pill behind the page you are on.
- **Defaults and demo:** the Windows voice command default stays Ctrl+Alt+Space (you chose to keep it; on keyboards where Ctrl+Alt is AltGr, the conflict check suggests another). The pinned Settings section bar marks the section you are in. Weekly team sync demo data has a fuller transcript and notes. Demo data reseeds only into an empty `meetings` folder, so move it aside to pick up seed changes.
- **Notes and names:** with no notes of your own, My notes opens as a writing area (Save appears once you type; opening another meeting saves what you typed). Renaming a speaker offers the invited people's first names and "Everyone else" in a row under the speakers (`AppState.attendee-names`, `meetings::attendee_names`). The page keeps one name field open at a time (`naming-speaker`).
- **Clean without a key:** when a tone other than Verbatim applies and no AI service is set up, `textproc::clean_up` runs on this computer: filler sounds (um, uh…) and stutters ("the the", but not "that that" / "had had") go, and sentences start with a capital. Words typed early while you talk get `drop_fillers`. History marks these Clean. AI polish is on by default for new installs. Not yet checked end to end with a real dictation, only by unit tests.
- **Consistency pass:** times are zero-padded 24-hour everywhere (`%H:%M`). Model sizes over 1000 MB show in GB. Wording is aligned ("Got a word wrong?", "Show in folder", "Server URL"). A divider sits above Delete in the More menu. The meeting list is clipped and leaves room for its scrollbar. The Settings section highlight switches 160px below the top, and History's Done uses the link colour.
- **Steadier layout:** tabs and tone pills are as wide as their bold label, so picking one doesn't nudge the others. Ask's suggested questions are centred under the empty state. Your words is split into "Words to spell right" and "Phrases that expand". Value labels beside sliders share one width. The re-transcribe hint is short enough for one line.
- **Calendar from a file:** with no calendar set, Settings also shows "Use a file (.ics)". On Windows it opens the system Open dialog (`calendar::pick_file`, a direct `GetOpenFileNameW` call, so no new crate) and saves the chosen path. Cancel leaves the field as it was. Tested end to end on Windows (open, cancel, pick). On macOS and Linux the button is hidden (`AppState.can-pick-files`); paste a path instead.
- **Walkthrough fixes (wt18, rated 7/10 vs Wispr Flow, 7.5/10 vs Granola):** a meeting with no notes shows one "Write notes" button (the header link only appears once there are notes, or on other tabs), and the re-transcribe hint only shows under notes, with room above the Ask bar. "Add one in Settings" on Speech & AI opens Settings at API keys (`AppState.settings-section`, applied by a short `Timer` once the page is laid out).
- **Clearer states:** the open meeting in the list has a sage bar on its left, and rows are inset to line up with "Upcoming & to-dos". Model suggestions on Speech & AI are one per line. In the demo, the Writing key line says "The demo uses sample answers." instead of an amber warning (`AppState.demo`, `KeyStatus.sample`, Writing only). The Dictate page already shows live level bars while recording.
- **Calmer lists:** History's row actions (Show original, Copy, Fix a word) are grey and turn green on hover; "Got a word wrong?" is now "Fix a word" here and on Dictate. "Clear all history" turns red on hover. The meeting list fades softly at the top and bottom edges where rows scroll out of sight.
- **Walkthrough wt19 (7/10 vs Wispr Flow, 6.5/10 vs Granola) fixes:** "Start a meeting" in the list is now an outline, so the start page's "Start recording" is the one main button. "Play recording" has a drawn play triangle (a font ▶ renders as a blue emoji). The meeting header names a group by first names ("With Priya, Marco and Lee", `meetings::short_people`); Coming up keeps full names. The re-transcribe hint reads "Wrong words? More › Re-transcribe". Ask all meetings no longer repeats its title in the empty state. The Settings memory note points to the RAM figure on Speech & AI.
- **Tidier Dictate and Settings:** "Change per app" sits on the Tone row beside the AI polish switch and opens Settings at Dictation, just above Per app. Settings > Dictation has a "Recording" subheading over the pause, length and keep-ready rows.
- **Testing with a separate data folder:** `UTTER_DATA_DIR=folder` makes Utter keep settings and history there (`config::data_dir`), so cleanup and other non-demo paths can be tried without touching real history. An attempt to check on-device cleanup end to end (offline Windows speech voice clip + `UTTER_FAKE_MIC`, click to start) got as far as recording; stopping it was blocked because an admin window (Task Manager) had focus, so that UI run never finished. Instead, an ignored test `transcribe::tests::clean_end_to_end` (`UTTER_CLEAN_WAV=clip.wav`) runs on-device Whisper on a clip and then the same steps a dictation uses without AI (sound tags, voice commands, `clean_up`). On a synthetic "Um, so I think we should, uh, ship the the release…" clip, base.en already dropped the ums and the repeat itself, and the result came out clean with no "[BLANK_AUDIO]". The tidy-up mostly matters for bigger models or real speech that keeps fillers. That run also fixed "Add a OpenRouter key" (now "an") and the recording hint, which now says "Let go of the keys, or click the button, to finish".
- **Who said what on a call (2026-11-19):** after a meeting (and on Re-transcribe), `src/speakers.rs` runs speaker diarization on the computer-audio track. It uses sherpa-onnx (`speakers` cargo feature): the pyannote segmentation 3.0 model finds the voice stretches, and WeSpeaker ResNet34 voiceprints are grouped by similarity. The two models, about 32 MB, live in `<models>\speakers\`. Each "Them" line takes the voice it overlaps most, as "Speaker 1", "Speaker 2"… in order of first words. One voice leaves "Them" as it was, so 1:1 naming still works. The usual rename row names them. The sherpa DLLs are delay-loaded and loaded only from Utter's own folder, because Windows 11 ships an older `onnxruntime.dll` (1.17) in System32 that crashes sherpa (API 28). Without the DLLs or models, nothing changes. `UTTER_SPEAKER_THRESHOLD` tunes the grouping (default 0.5). On a 42 s two-voice synthetic call (`diarize_wav`, `UTTER_SPEAKERS_WAV`), it found 2 voices that alternate correctly, in 5.7 s on the CPU. `scripts/build-windows.ps1` builds with `speakers` and copies the DLLs to `dist` (`SPEAKERS=0` turns this off).
- **Walkthrough wt20: deep UI scan and functional run (2026-11-19):**
  - **Dropdowns** (`controls.slint` ComboBox): each list is sized to its longest item, measured by a hidden sizer inside the popup (outside it, the sizer widened the trigger). Lists are right-aligned to their trigger (`popup-left` for lists that sit after a label), and long lists scroll at 312px.
  - **Meetings:** fades under the tabs and at the top of the meeting list replace the hard cut-off. A selected row keeps its title weight. Ask suggestions sit one per line before the first question. Empty-state text is capped at 480px. Bullets and task text line up.
  - **Rename:** the title field takes focus on a timer after the More menu closes.
  - **To-dos:** clicking anywhere on a to-do row opens its meeting.
  - **Rewrite:** after you edit AI notes (`Meeting::notes_edited`), Rewrite asks before replacing them.
  - **Buttons:** quiet `Btn`s are no longer height-capped, so "Cancel"/"Keep" centre beside 32px pills.
  - **Dictate:** the tone hints no longer get squeezed under the divider when "Fix a word" opens. A fixed min-height on their layout caused it. Teaching a word shows "Got it…".
  - **Settings:** "Change per app" opens Settings at Per app (section 6). The section links track the section under them, and the last one wins at the bottom. Key fields filled from `.env` say "Set in your .env file" (`AppState.env-keys`, `config::env_has`).
  - **Speech & AI:** model folders (`speakers`) no longer show as Whisper models.
  - **Writing service:** switching services remembers each one's model (`Settings::llm_models`). OpenRouter's default model is the free `baidu/ernie-5.5-flash-preview:free`.
  - **Demo:** the demo's weekly sync shows split speakers (Priya, Speaker 2).
  - **Not covered:** dictation and live meetings, because the screenshot helper can't follow the recording pill.
- **Redesign: controls, dark theme, motion (2026-11-19):**
  - **Theme:** every colour is a token in `Theme` (`theme.slint`), with a dark value for each. Settings → App → Appearance offers Match Windows, Light or Dark (`Settings::appearance`). `apply_theme` in `src/ui/mod.rs` checks every 2 s and also colours the Windows title bar (`paint_frame`, see Frame below).
  - **Fields:** `LineEdit` is a soft box with a focus ring. `bare: true` keeps the hairline for in-place editing (note lines, the title rename), and `search: true` adds a magnifier.
  - **Dropdowns:** `ComboBox` is a boxed trigger with a chevron. Its list fades in, and the selected row is tinted and ticked.
  - **Buttons:** `Link` is now a button. Kind 0 is soft and tinted, kind 1 is a ghost, kind 2 is plain inline text. The "·" separators are gone. Suggested questions are `Suggestion` chips. "AI polish" on Dictate is a switch.
  - **Alignment:** `Btn`, `Link`, `Suggestion` and `ComboBox` fill their row's height and draw their box centred. A height cap had pinned them to the top of taller rows. `LineEdit` sets `preferred-height` to its minimum so rows don't grow.
  - **Motion:** pages fade and settle in (`PageIn` in `app.slint`). The sidebar's selection pill slides between items. Tab underlines grow from the middle, toasts and menus fade in, and hover colours ease.
  - **Frame:** `paint_frame` (`src/ui/mod.rs`) sets DWM dark mode plus the caption, border and title-text colours to the theme's own, then forces a frame redraw (`SWP_FRAMECHANGED`). Without the redraw the title bar stayed light.
  - **Second pass:**
    - The Tone picker is a `Segmented` control, and its explanation sits in a `Hint` panel.
    - Model ids use `ModelField`: an editable box with a chevron that opens the suggested models.
    - Button and box text gets a 2px lift: the font sits low when centred on its line box.
    - Key caps are bigger (26px) with 6px gaps.
    - Settings lines and card gaps are roomier.

**Key remappers:** this PC runs PowerToys Keyboard Manager (left Ctrl ↔ left Alt swapped). It also remaps keys that other apps send, so Utter's Ctrl+V became Alt+V (Notepad's View menu). Utter now marks its own key presses (`EVENT_MARK` in `src/output.rs`, lowest bit set), and PowerToys leaves those alone. It also only lets go of modifier keys that are really down: a stray Alt release counts as tapping Alt.

**End-to-end test without speaking:** start Utter with `UTTER_FAKE_MIC=path\to\clip.wav` (16 kHz mono), and it plays that file in real time instead of the mic. Hold the shortcut in Notepad (or send it with `keybd_event`, extra info 1 so PowerToys doesn't swap it) and the phrases appear as the clip plays.

**Phonon:** Utter now starts `fermion serve <model>` by itself when Phonon is picked and nothing answers at the URL (`src/phonon.rs`). It looks for Fermion in `%APPDATA%\Utter\phonon\Scripts\` first, then on PATH. The server and its Python children run in a Windows job object, so they end when Utter does. Speed test: `cargo test --no-default-features bench_provider -- --ignored --nocapture` with `UTTER_BENCH_WAV`, `UTTER_BENCH_PROVIDER=Phonon` and `UTTER_BENCH_MODEL=phonon-2.5-en`.

The UI was reworked to match the B mockups page by page: cream text fields, dropdowns and sliders in `ui/controls.slint` replace the Fluent ones; Meetings has a list column; Settings and Speech & AI use label-left, value-right lines. `ui/preview.slint` renders every page with sample data (`slint-viewer --component PreviewLive` etc.).

## Original checklist (written 2026-11-17)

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
- **State (2026-11-23):** builds, tests and runs on Windows with on-device Whisper on Vulkan and speaker diarization. Not yet compiled on macOS (see "Next: the Mac port" at the top). The "Original checklist" and "Next steps, in order" below are from 2026-11-17 and are kept for history; steps 1–5 are done on Windows.
- **Repo:** https://github.com/kaushik-3009/utter. It is private, and `main` is the only branch.
- **Machines:**
  - **Mac:** 8 GB RAM, used for writing code only. Don't compile there unless you've planned for it: use `-j 2` and close other apps.
  - **Windows laptop:** the new machine for compiling, running and experiments.
- **CI:** `.github/workflows/ci.yml` runs fmt, `cargo test --no-default-features` and clippy on macOS and Windows on every push to `main`. **Blocked since 2026-11-17:** GitHub says the account's payments failed or its spending limit is too low. Fix that in GitHub billing to get Mac builds from CI again.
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
| 7 | Tray → Toggle meeting | Stopping from the tray keeps the notes typed during the meeting (fixed 2026-11-18) | — |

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

- Calendar (iCal link), Keychain / Credential Manager keys, a personal dictionary ("Your words") and speaker diarization: done. Real calls may need the speaker threshold tuned.
- Call detection for Meet and Teams on macOS (Windows only for now).
- Faster live words: try Parakeet TDT v3 through sherpa-onnx, and transcribe while the key is still held (the approach Hex uses). Nemotron streaming was too slow on the laptop CPU.
- A signed `.dmg` and `.msi`, with auto-update.

**API keys from `.env`:** Utter reads `OPENROUTER_API_KEY`, `OPENAI_API_KEY`, `GROQ_API_KEY` and `HF_TOKEN` from the environment or from a `.env` file (working folder, next to the exe, or one folder up, so the checkout's `.env` works for `dist\Utter.exe`). A key saved in Settings wins. Keys found this way are only read, never written to Credential Manager (`config::or_env`). `.env` is git-ignored. The OpenRouter suggestions start with a free model, `baidu/ernie-5.5-flash-preview:free` (rate-limited). `llm::tests::polish_with_openrouter` (ignored) polishes a sample in Clean, Email and Bullets with that key: `cargo test --release polish_with_openrouter -- --ignored --nocapture` (`UTTER_TEST_MODEL` picks another model).
