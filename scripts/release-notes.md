## Download

- **Mac (Apple silicon, macOS 12 or later):** `Utter-macos-arm64.dmg`. Open it and drag Utter to Applications.
- **Windows:** the 0.2.0 Windows build isn't ready yet. Use [v0.1.4](https://github.com/kaushik-3009/utter/releases/tag/v0.1.4) for now.

## First run

**Mac:** this build isn't notarized by Apple yet. The first time you open Utter, macOS says it can't check the app: open System Settings → Privacy & Security and choose **Open Anyway**. Then allow the microphone, and turn Utter on under Accessibility so it can type for you. Hold **⌥ Space** in any app and talk.

**Windows:** if SmartScreen warns about an unknown publisher, choose **More info**, then **Run anyway**.

## What's new in 0.2.0

**Mac**
- Utter runs on Apple silicon Macs, with Whisper on the graphics card through Metal.
- A menu-bar icon that follows the menu bar's colour, and the window reopens from the Dock.
- Call detection: Utter notices Zoom, Teams, Meet and other calls and offers to take notes.
- An option to hold Right ⌘ on its own to dictate, a calendar file picker for `.ics` files, and the window remembers where you left it.

**Everywhere**
- Live typing: each phrase is typed as soon as you pause.
- Meetings tell the other people on a call apart by voice, and you can rename each speaker.
- A redesigned interface with a dark theme.
- On-device clean-up, so Utter drops the ums and fixes capitals even without an AI key.
- API keys are kept in the Keychain or Windows Credential Manager, or read from a `.env` file. A free OpenRouter model is the default for polishing.
- Speech engines besides Whisper: Fermion's Parakeet-based Phonon models on your computer, or any OpenAI-style server.
- Windows: sounds when dictation starts and stops, and Teams and Meet call detection.
- MIT licensed.
