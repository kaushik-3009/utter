<p align="center"><img src="docs/icon-1024.png" width="96" alt="Utter icon"></p>

<h1 align="center">Utter</h1>

<p align="center"><b>Say it. We'll write it down.</b><br>
Talk instead of typing, in any app. Record meetings and get notes that build on your own.</p>

<p align="center">
  <a href="https://github.com/kaushik-3009/utter/actions/workflows/ci.yml"><img src="https://github.com/kaushik-3009/utter/actions/workflows/ci.yml/badge.svg" alt="CI"></a>
  <img src="https://img.shields.io/badge/Windows-10%20%7C%2011-3f6b4f" alt="Windows 10 and 11">
  <img src="https://img.shields.io/badge/macOS-Apple%20silicon-3f6b4f" alt="macOS on Apple silicon">
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-2b2722" alt="MIT license"></a>
  <img src="https://img.shields.io/badge/Rust-2024-2b2722" alt="Rust 2024">
  <img src="https://img.shields.io/badge/UI-Slint%201.18-2b2722" alt="Slint 1.18">
</p>

<p align="center"><a href="https://utter-seven.vercel.app">Website</a> · <a href="https://utter-seven.vercel.app/#download">Download</a> · <a href="CONTRIBUTING.md">Contributing</a></p>

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/images/dictate-dark.png">
    <img src="docs/images/dictate-light.png" alt="Utter's Dictate page: hold a key, talk, and the text lands where your cursor is" width="820">
  </picture>
</p>

Utter is a desktop app for Windows and macOS, written in Rust with [Slint](https://slint.dev) for the interface. It does what Wispr Flow (dictation) and Granola (meeting notes) do, in one app. Speech runs on your own computer (on the graphics card if you have one), and the AI services are ones you pick, with your own key. Utter has no servers of its own.

| At a glance | |
|---|---|
| Download | 15 MB for Mac, 11 MB for Windows |
| Installed | 34 MB (Mac app) |
| Memory while idle | about 170 MB, with the Tiny Whisper model loaded |
| CPU while idle | about 0.3% |
| Works offline | dictation, with on-device Whisper |

<sub>Measured on an 8 GB MacBook Air (Apple silicon), Utter 0.2.0, using `footprint` and `ps` after the app had loaded its model.</sub>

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
    - **Phonon** 2 and 2.5 from Fermion Research, based on NVIDIA Parakeet (about 160 MB, very fast English; 2.5 also comes multilingual). Utter starts its local server when you pick it; Fermion is installed once.
    - Experimental: NVIDIA Nemotron streaming through sherpa-onnx, which types words as you speak. It's a build option, and too slow on most laptop CPUs for now.
  - Speech to text in the cloud: OpenAI, Groq, OpenRouter or Hugging Face with your own key, or any OpenAI-style server you run (a Parakeet or faster-whisper server, for example).
  - AI writing: OpenRouter (a free model is the default), OpenAI, Groq or Ollama (free and local).
- **Keys stay safe.** They're kept in Windows Credential Manager or the macOS Keychain, or read from a `.env` file. Each key is sent only to the service it belongs to.
- **Light on your computer.** A native Rust app with no web view, developed on an 8 GB MacBook Air (numbers above).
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

## Status and what's next

Utter runs on Windows and on Apple silicon Macs. The Mac build is signed locally, not yet by Apple, so the first launch needs "Open Anyway". Next up:
- **Parakeet inside Utter.** Run NVIDIA's Parakeet with sherpa-onnx (which Utter already uses), so it works without Fermion or a separate server.
- **Signed installers and auto-update** (`.msi`, and a notarized `.dmg`).
- **Exporting notes** to Notion, Google Docs or a folder of your choice.
- **Keyboard navigation and screen-reader support** in the custom controls.

Building, testing and releasing: see [CONTRIBUTING.md](CONTRIBUTING.md) and [docs/RELEASING.md](docs/RELEASING.md).

## License

[MIT](LICENSE)
