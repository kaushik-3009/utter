# Testing Utter by hand

The unit tests (`cargo test --no-default-features`) cover the logic. This checklist covers what only a real computer can: shortcuts, pasting into other apps, audio and permissions. Shortcuts are written Windows first, then Mac.

Tip: `UTTER_DEMO=1` opens Utter on sample data, so you can check every screen without recording anything.

## Dictation
- [ ] Speech & AI → download **Base (English)** → it shows "In use"
- [ ] Hold **Right Alt** / **⌥ Space** in Notepad or Notes, speak, let go → the text appears there
- [ ] Double-tap the shortcut → it keeps listening until you tap again
- [ ] The floating "Listening" pill appears and **doesn't take focus** from the app you're typing in
- [ ] "Type as you speak" on → each phrase appears when you pause
- [ ] AI polish on, with a key → dictate into Slack (Clean) and into Outlook or Mail (Email). History shows the app and tone
- [ ] No AI key, Clean tone → "um" and repeated words are dropped on this computer
- [ ] Say "first line new line second line" → two lines
- [ ] Add a snippet, say it → the expansion is pasted
- [ ] *Fix a word* "prio -> Priya", then dictate "prio" → it comes out as Priya
- [ ] Select text, hold **Ctrl+Alt+Space** / **⌥⇧ Space**, say "make this shorter" → the selection is replaced
- [ ] **Ctrl+Alt+V** / **⌥⇧ V** pastes the last dictation again
- [ ] Press-to-start mode with auto-stop → it stops after the silence you chose

## Meetings
- [ ] Start recording, play a video and talk → "Me" and "Them" lines appear
- [ ] Type in "My notes", pause and resume, then stop → notes include your points, and the auto-title replaces the date
- [ ] A call with two other people → "Them" becomes Speaker 1 and Speaker 2; rename one
- [ ] Switch template, then Rewrite. If you edited the notes, it asks first
- [ ] Ask tab: "Draft a follow-up email". Ask all meetings: answers name their meetings
- [ ] Search finds a meeting by a word from its transcript
- [ ] Join a Zoom, Teams or Meet call → a banner and a notification offer to take notes
- [ ] Add an iCal link → Coming up lists your next meetings
- [ ] Re-transcribe after downloading a bigger model

## App
- [ ] Close the window → Utter stays in the tray / menu bar, the shortcut still works, and Open brings it back
- [ ] Settings → App → Appearance: Light, Dark and Match Windows; the title bar follows
- [ ] Open Utter when I log in → on Windows it's in the Run key; on Mac, `~/Library/LaunchAgents/app.utter.plist` exists
- [ ] Quit from the tray quits (unless a meeting is recording)

## Known unknowns to watch

1. **Overlay focus.** The pill is its own window, created without taking focus. If pastes land in the wrong window, turn the pill off in Settings.
2. **Key release.** Hold-to-talk needs key-up events. If recording never stops, use press-to-start mode.
3. **System audio.** WASAPI loopback on Windows; Core Audio taps on macOS 14.6+. On older macOS, Utter falls back to the mic only and says so.
4. **Voice commands** copy your selection by pressing Ctrl+C / ⌘C. In apps that block that, they behave as if nothing was selected.
5. **Key remappers** like PowerToys: Utter marks its own key presses so they're left alone. If a paste turns into something else, check the remapper.
