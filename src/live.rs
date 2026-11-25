//! Live dictation: while you talk, the recording is cut at each pause so every
//! phrase can be transcribed and typed right away, instead of all at the end.

use crate::audio::TARGET_RATE;

/// 20 ms frames at 16 kHz.
const FRAME: usize = TARGET_RATE as usize / 50;
/// A pause this long ends a phrase. Once you've talked for a while, shorter
/// pauses do (see `pause_needed`), so little is left to do when you stop.
const PAUSE: usize = TARGET_RATE as usize * 4 / 10;
/// A phrase needs at least this much speech to be worth sending.
const MIN_SPEECH: usize = TARGET_RATE as usize * 4 / 10;
/// Talking without a pause: cut anyway after this long (in a quiet moment).
/// Short, because every partial look transcribes the whole phrase so far.
const MAX_PHRASE: usize = TARGET_RATE as usize * 5;
/// Silence kept on each side of a phrase, so words aren't clipped.
const PAD: usize = TARGET_RATE as usize / 4;

/// Splits a stream of 16 kHz audio into phrases at the pauses.
#[derive(Default)]
pub struct PhraseCutter {
    pending: Vec<f32>,
    /// Samples of `pending` already sorted into speech or quiet.
    scanned: usize,
    /// Speech samples in `pending`.
    speech: usize,
    /// Quiet samples at the end of `pending`.
    quiet_run: usize,
    /// Background noise level (follows the quietest frames).
    noise: Option<f32>,
    /// Speech samples in the last phrase cut off.
    cut_speech: usize,
}

impl PhraseCutter {
    /// Adds fresh audio. Returns a finished phrase when you've just paused.
    pub fn push(&mut self, fresh: &[f32]) -> Option<Vec<f32>> {
        self.pending.extend_from_slice(fresh);
        self.scan();
        if self.paused() {
            // Cut inside the pause, keeping a little of it with the phrase.
            let keep = PAD.min(self.quiet_run / 2);
            let cut = self.scanned - self.quiet_run + keep;
            return Some(self.take(cut));
        }
        if self.pending.len() >= MAX_PHRASE {
            let cut = crate::engine::quiet_cut_point(&self.pending, self.pending.len());
            if self.speech >= MIN_SPEECH {
                return Some(self.take(cut));
            }
            // Nothing said yet: keep only the end, so silence doesn't pile up.
            let keep = self.pending.split_off(self.pending.len() - PAD);
            self.pending = keep;
            self.reset_scan();
        }
        None
    }

    /// The phrase so far, not cut yet.
    pub fn pending(&self) -> &[f32] {
        &self.pending
    }

    /// How much of the phrase so far is speech (in samples).
    pub fn speech(&self) -> usize {
        self.speech
    }

    /// How long it's been quiet at the end of the phrase so far (in samples).
    pub fn quiet_run(&self) -> usize {
        self.quiet_run
    }

    /// How much speech the last phrase cut off had (in samples).
    pub fn cut_speech(&self) -> usize {
        self.cut_speech
    }

    /// Whatever is left when the recording stops (empty if it's only silence).
    pub fn finish(mut self) -> Vec<f32> {
        self.scan();
        if self.speech >= FRAME * 5 {
            std::mem::take(&mut self.pending)
        } else {
            Vec::new()
        }
    }

    /// How long a pause ends the phrase: 0.4 s at first, down to 0.2 s after
    /// 3 s of talking (about a comma's worth).
    fn pause_needed(&self) -> usize {
        let rate = TARGET_RATE as usize;
        if self.speech > rate * 3 {
            rate / 5
        } else if self.speech > rate * 3 / 2 {
            rate * 3 / 10
        } else {
            PAUSE
        }
    }

    fn paused(&self) -> bool {
        self.speech >= MIN_SPEECH && self.quiet_run >= self.pause_needed()
    }

    /// Sorts new frames into speech or quiet, stopping early at a pause long
    /// enough to cut (one can start and end inside the same chunk of audio).
    fn scan(&mut self) {
        while self.scanned + FRAME <= self.pending.len() && !self.paused() {
            let frame = &self.pending[self.scanned..self.scanned + FRAME];
            let rms = (frame.iter().map(|s| s * s).sum::<f32>() / FRAME as f32).sqrt();
            let noise = match self.noise {
                Some(n) if rms < n => rms,
                // Rises slowly, so speech doesn't count as noise.
                Some(n) => n * 0.9995 + rms * 0.0005,
                // Start low: you may already be talking when recording starts.
                None => rms.min(0.005),
            };
            self.noise = Some(noise);
            if rms > (noise * 3.0).max(0.004) {
                self.speech += FRAME;
                self.quiet_run = 0;
            } else {
                self.quiet_run += FRAME;
            }
            self.scanned += FRAME;
        }
    }

    /// Takes the audio before `cut` as a phrase and keeps the rest.
    fn take(&mut self, cut: usize) -> Vec<f32> {
        let cut = cut.min(self.pending.len());
        let rest = self.pending.split_off(cut);
        let phrase = std::mem::replace(&mut self.pending, rest);
        self.cut_speech = self.speech;
        self.reset_scan();
        self.scan();
        phrase
    }

    fn reset_scan(&mut self) {
        self.scanned = 0;
        self.speech = 0;
        self.quiet_run = 0;
    }
}

/// Splits off a phrase's final period: ("Let's ship it", true). Ellipses and
/// other endings stay as they are.
pub fn hold_period(text: &str) -> (String, bool) {
    let t = text.trim_end_matches([' ', '\t']);
    match t.strip_suffix('.') {
        Some(rest) if !rest.ends_with('.') => (rest.to_string(), true),
        _ => (t.to_string(), false),
    }
}

/// A word as compared between looks: lower case, without punctuation.
fn norm(word: &str) -> String {
    word.chars()
        .filter(|c| c.is_alphanumeric() || *c == '\'')
        .flat_map(char::to_lowercase)
        .collect()
}

/// Takes out runs of 2–8 words said again straight away, Whisper's usual
/// loop on short or cut-off audio ("Let's ship. Let's ship. Let's ship.").
pub fn collapse_loops(text: &str) -> String {
    let words: Vec<&str> = text.split_whitespace().collect();
    let mut out: Vec<&str> = Vec::new();
    let mut i = 0;
    'next: while i < words.len() {
        for k in (2..=8).rev() {
            if out.len() >= k
                && i + k <= words.len()
                && (0..k).all(|j| norm(out[out.len() - k + j]) == norm(words[i + j]))
            {
                i += k;
                continue 'next;
            }
        }
        out.push(words[i]);
        i += 1;
    }
    out.join(" ")
}

/// Whether a look at `secs` of audio heard more words than anyone says in
/// that time, or looped: then it's made up and nothing of it is typed.
pub fn implausible(text: &str, secs: f32) -> bool {
    let n = text.split_whitespace().count();
    n as f32 > secs * 4.5 + 2.0 || collapse_loops(text).split_whitespace().count() < n
}

/// Whisper sometimes hears a short phrase twice ("Send it. Send it."): keep
/// one copy. Only exact repeats of three words or more count.
pub fn drop_repeat(text: &str) -> String {
    let words: Vec<&str> = text.split_whitespace().collect();
    let n = words.len();
    if n >= 6 && n.is_multiple_of(2) {
        let (a, b) = words.split_at(n / 2);
        if a.iter().zip(b).all(|(x, y)| norm(x) == norm(y)) {
            return b.join(" ");
        }
    }
    text.to_string()
}

/// Whether Whisper marked a word as cut off ("ch-", "Let's...").
pub fn unfinished(word: &str) -> bool {
    word.ends_with('-') || word.ends_with("...") || word.ends_with('\u{2026}')
}

/// How many words two looks at the same phrase agree on, from the start.
/// Words both looks have heard the same way are safe to type.
pub fn agreed(a: &[String], b: &[String]) -> usize {
    a.iter()
        .zip(b)
        .take_while(|(x, y)| norm(x) == norm(y))
        .count()
}

/// What's left of a finished phrase `text` once `typed` (its first words,
/// typed early) is taken off. Punctuation the early words were typed without
/// comes first, like the "." in "...Thursday" → "...Thursday. And...".
pub fn rest_after(text: &str, typed: &[String]) -> String {
    let words: Vec<&str> = text.split_whitespace().collect();
    let n = typed.len();
    if n == 0 {
        return words.join(" ");
    }
    let k = typed_through(&words, typed);
    let mut out = String::new();
    if k >= 1 {
        // The heard word's trailing punctuation that wasn't typed with it.
        let marks = ['.', ',', '?', '!', ';', ':'];
        let heard = words[k - 1];
        let punct = &heard[heard.trim_end_matches(marks).len()..];
        let typed_punct = {
            let t = typed[n - 1].as_str();
            &t[t.trim_end_matches(marks).len()..]
        };
        if typed_punct.is_empty() {
            out.push_str(punct);
        }
    }
    let rest = words[k..].join(" ");
    if !rest.is_empty() {
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(&rest);
    }
    out
}

/// Where the words already `typed` end in a newer look at the same phrase
/// (`words`): the index of the first word not typed yet. Usually just the
/// count, but a later look can hear an earlier word differently, add one
/// ("um") or drop one, so line up on the last typed word, near where it
/// should be. Counting alone typed "to to" when a word was added.
pub fn typed_through<S: AsRef<str>>(words: &[S], typed: &[String]) -> usize {
    let n = typed.len();
    if n == 0 {
        return 0;
    }
    let same = |i: usize, j: usize| norm(words[i].as_ref()) == norm(&typed[j]);
    if words.len() >= n && (0..n).all(|i| same(i, i)) {
        return n;
    }
    (n.saturating_sub(2)..=n + 2)
        .filter(|&k| k >= 1 && k <= words.len() && same(k - 1, n - 1))
        .min_by_key(|&k| k.abs_diff(n))
        .unwrap_or(n.min(words.len()))
}

/// Words typed early, from looks, can run past where the phrase was cut: a
/// long phrase is cut at its quietest point, which may come early. Splits
/// `typed` into this phrase's words (`text`) and the ones that belong to the
/// next phrase, lining up on this phrase's last word near where it should be.
pub fn split_typed(text: &str, mut typed: Vec<String>) -> (Vec<String>, Vec<String>) {
    let words: Vec<&str> = text.split_whitespace().collect();
    let r = words.len();
    if r == 0 {
        return (Vec::new(), typed);
    }
    if typed.len() <= r {
        return (typed, Vec::new());
    }
    let j = (r.saturating_sub(2)..=r + 2)
        .filter(|&j| j >= 1 && j <= typed.len() && norm(&typed[j - 1]) == norm(words[r - 1]))
        .min_by_key(|&j| j.abs_diff(r))
        .unwrap_or(r);
    let next = typed.split_off(j);
    (typed, next)
}

/// Whether a phrase carries on the previous sentence: it starts in lower
/// case ("and then…") or with a comma.
pub fn continues(text: &str) -> bool {
    text.trim_start()
        .chars()
        .next()
        .is_some_and(|c| c.is_lowercase() || ",;:".contains(c))
}

/// Whisper's placeholders for non-speech, like "[BLANK_AUDIO]" or "(music)".
/// Whether the words typed early for a phrase are how its final
/// transcription starts (ignoring case and punctuation). If not, they were a
/// wrong guess and the phrase is typed again.
pub fn typed_matches<S: AsRef<str>>(typed: &[S], text: &str) -> bool {
    let words: Vec<&str> = text.split_whitespace().collect();
    typed.len() <= words.len()
        && typed
            .iter()
            .zip(&words)
            .all(|(a, b)| norm(a.as_ref()) == norm(b))
}

/// Bits Whisper sometimes hears in half a phrase, like "[3" or "[BLANK".
pub fn is_junk_word(word: &str) -> bool {
    word.contains(['[', ']'])
}

pub fn is_noise_tag(text: &str) -> bool {
    let t = text.trim();
    t.is_empty()
        || (t.starts_with('[') && t.ends_with(']'))
        || (t.starts_with('(') && t.ends_with(')'))
}

/// The text to type for the next phrase: a space in between unless the
/// phrase starts with punctuation or the last one ended in whitespace.
pub fn join_piece(before: &str, text: &str) -> String {
    let text = text.trim_end_matches([' ', '\t']);
    if before.is_empty()
        || before.ends_with(char::is_whitespace)
        || text.starts_with(|c: char| c.is_whitespace() || ",.;:!?".contains(c))
    {
        text.to_string()
    } else {
        format!(" {text}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typed_matches_ignores_case_and_punctuation() {
        let w = |s: &str| s.split_whitespace().map(str::to_string).collect::<Vec<_>>();
        assert!(typed_matches(
            &w("please send the"),
            "Please send the slides."
        ));
        assert!(!typed_matches(
            &w("please send before"),
            "Please send the slides."
        ));
        assert!(!typed_matches(&w("one two three"), "One two."));
        assert!(is_junk_word("[3"));
        assert!(!is_junk_word("hello,"));
    }

    #[test]
    fn split_typed_keeps_words_past_the_cut_for_the_next_phrase() {
        let w = |s: &str| s.split_whitespace().map(str::to_string).collect::<Vec<_>>();
        // Cut early (after "Hi team, um"), but looks typed further.
        let (mine, next) = split_typed("Hi team, Umm", w("Hi team, I'm, the demo moves to"));
        assert_eq!(mine, w("Hi team, I'm,"));
        assert_eq!(next, w("the demo moves to"));
        // Lines up on the last word when the counts differ a little.
        let (mine, next) = split_typed(
            "The demo moves to Wednesday.",
            w("demo moves to Wednesday new line"),
        );
        assert_eq!(mine, w("demo moves to Wednesday"));
        assert_eq!(next, w("new line"));
        // Nothing typed past the phrase: nothing carried.
        let (mine, next) = split_typed("Send it now.", w("Send it"));
        assert_eq!((mine, next.len()), (w("Send it"), 0));
    }

    #[test]
    fn typed_through_lines_up_on_last_typed_word() {
        let w = |s: &str| s.split_whitespace().map(str::to_string).collect::<Vec<_>>();
        // Same start: just the count.
        assert_eq!(typed_through(&w("the demo moves to"), &w("the demo")), 2);
        // A later look heard an extra word earlier on: don't type "to" twice.
        let typed = w("Hi team, the demo to");
        let look = w("Hi team, um, the demo moves to Wednesday");
        assert_eq!(typed_through(&look, &typed), 7);
        // ...or dropped one.
        assert_eq!(
            typed_through(&w("Hi the demo to Wednesday"), &w("Hi team the demo to")),
            4
        );
        assert_eq!(typed_through(&w("anything"), &[]), 0);
    }

    fn tone(secs: f32) -> Vec<f32> {
        (0..(secs * TARGET_RATE as f32) as usize)
            .map(|i| (i as f32 * 0.07).sin() * 0.2)
            .collect()
    }

    fn hush(secs: f32) -> Vec<f32> {
        (0..(secs * TARGET_RATE as f32) as usize)
            .map(|i| ((i * 7919) % 13) as f32 * 0.0001)
            .collect()
    }

    /// Feeds audio the way the engine does: about 120 ms at a time.
    fn stream(audio: &[f32]) -> (Vec<Vec<f32>>, Vec<f32>) {
        let mut c = PhraseCutter::default();
        let mut phrases = Vec::new();
        for piece in audio.chunks(1920) {
            if let Some(p) = c.push(piece) {
                phrases.push(p);
            }
        }
        (phrases, c.finish())
    }

    #[test]
    fn cuts_at_pauses() {
        let audio = [hush(0.5), tone(1.5), hush(0.8), tone(2.0), hush(0.2)].concat();
        let (phrases, rest) = stream(&audio);
        assert_eq!(phrases.len(), 1, "one pause → one phrase before the end");
        let secs = phrases[0].len() as f32 / TARGET_RATE as f32;
        assert!((1.9..2.6).contains(&secs), "first phrase is {secs}s");
        assert!(!rest.is_empty(), "the second phrase comes out at the end");
    }

    #[test]
    fn short_breaths_dont_split() {
        let audio = [tone(1.0), hush(0.15), tone(1.0), hush(0.15), tone(1.0)].concat();
        let (phrases, rest) = stream(&audio);
        assert!(phrases.is_empty());
        assert!(rest.len() > TARGET_RATE as usize * 3);
    }

    #[test]
    fn silence_alone_sends_nothing() {
        let (phrases, rest) = stream(&hush(25.0));
        assert!(phrases.is_empty());
        assert!(rest.is_empty());
    }

    #[test]
    fn shorter_pauses_after_talking_a_while() {
        // 0.25 s isn't enough at first, but is after 3+ s of talking.
        let audio = [
            tone(1.0),
            hush(0.25),
            tone(3.5),
            hush(0.25),
            tone(1.0),
            hush(0.1),
        ]
        .concat();
        let (phrases, _) = stream(&audio);
        assert_eq!(phrases.len(), 1);
        let secs = phrases[0].len() as f32 / TARGET_RATE as f32;
        assert!(secs > 4.5, "cut after the long stretch, at {secs}s");
    }

    #[test]
    fn long_talk_is_cut_anyway() {
        // Syllables with only tiny gaps: never a real pause.
        let talk: Vec<f32> = (0..100)
            .flat_map(|_| [tone(0.2), hush(0.06)].concat())
            .collect();
        let (phrases, _) = stream(&talk);
        assert!(phrases.len() >= 2);
    }

    fn words(s: &str) -> Vec<String> {
        s.split_whitespace().map(str::to_string).collect()
    }

    #[test]
    fn loops_are_spotted() {
        assert_eq!(
            collapse_loops("Let's ship. Let's ship. Let's ship. Let's and do"),
            "Let's ship. Let's and do"
        );
        assert_eq!(collapse_loops("no no no"), "no no no");
        assert!(implausible("I'll send a note. I'll send a note.", 3.0));
        assert!(implausible(
            "one two three four five six seven eight nine",
            1.0
        ));
        assert!(!implausible("Sounds good. Let's ship the", 2.0));
    }

    #[test]
    fn repeats_are_dropped() {
        assert_eq!(
            drop_repeat("I'll send the notes. I'll send the notes."),
            "I'll send the notes."
        );
        assert_eq!(drop_repeat("No no no no"), "No no no no");
        assert_eq!(
            drop_repeat("very very very good good good"),
            "very very very good good good"
        );
    }

    #[test]
    fn looks_agree_word_by_word() {
        let a = words("Sounds good. Let's ship the on");
        let b = words("Sounds good, let's ship the onboarding");
        assert_eq!(agreed(&a, &b), 5);
        assert_eq!(agreed(&[], &b), 0);
    }

    #[test]
    fn rest_of_a_phrase_after_early_words() {
        let typed = words("Sounds good. Let's ship");
        assert_eq!(
            rest_after("Sounds good. Let's ship the changes.", &typed),
            "the changes."
        );
        // Typed without its comma: the comma comes first.
        let typed = words("on Thursday");
        assert_eq!(rest_after("On Thursday, and then", &typed), ", and then");
        // All of it was typed early, all but the period.
        assert_eq!(rest_after("on Thursday.", &typed), ".");
        // A word heard differently in the full look: line up on the last one.
        let typed = words("Let's chip the");
        assert_eq!(
            rest_after("Let's ship the onboarding.", &typed),
            "onboarding."
        );
        let typed = words("U.S");
        assert_eq!(rest_after("U.S. office", &typed), ". office");
    }

    #[test]
    fn spacing_between_phrases() {
        assert_eq!(join_piece("", "Hello."), "Hello.");
        assert_eq!(join_piece("Hello.", "How are you?"), " How are you?");
        assert_eq!(join_piece("Hello", ", friend"), ", friend");
        assert_eq!(join_piece("Line\n", "Next"), "Next");
        assert!(is_noise_tag(" [BLANK_AUDIO] "));
        assert_eq!(hold_period("Ship it."), ("Ship it".to_string(), true));
        assert_eq!(hold_period("Wait..."), ("Wait...".to_string(), false));
        assert_eq!(hold_period("Really?"), ("Really?".to_string(), false));
        assert!(continues("and do a review"));
        assert!(continues(", then"));
        assert!(!continues("I'll send it"));
        assert!(!is_noise_tag("Hi (there)"));
    }

    /// Streams a WAV through the cutter and on-device Whisper, printing when
    /// each phrase would be typed. Run with:
    /// UTTER_BENCH_WAV=clip.wav UTTER_BENCH_MODEL=path\to\ggml-base.en.bin
    ///   cargo test --release live_on_wav -- --ignored --nocapture
    #[cfg(feature = "local-whisper")]
    #[test]
    #[ignore]
    fn live_on_wav() {
        let Ok(path) = std::env::var("UTTER_BENCH_WAV") else {
            return;
        };
        let mut reader = hound::WavReader::open(path).expect("wav");
        let audio: Vec<f32> = reader
            .samples::<i16>()
            .map(|s| s.unwrap_or(0) as f32 / 32768.0)
            .collect();
        let model = std::env::var("UTTER_BENCH_MODEL").unwrap_or("ggml-base.en.bin".into());
        crate::transcribe::local::preload(&model);
        let mut c = PhraseCutter::default();
        let mut typed = String::new();
        let run = |phrase: Vec<f32>, at: f32, typed: &mut String| {
            let t = std::time::Instant::now();
            let mut p = phrase;
            crate::audio::normalize(&mut p);
            let out = crate::transcribe::local::transcribe(&model, &p, "en", "").expect("whisper");
            let piece = join_piece(typed, out.text.trim());
            println!(
                "at {at:.2}s spoken: +{:.2}s → {:?}",
                t.elapsed().as_secs_f32(),
                piece
            );
            typed.push_str(&piece);
        };
        for (i, piece) in audio.chunks(1920).enumerate() {
            if let Some(p) = c.push(piece) {
                run(p, (i + 1) as f32 * 0.12, &mut typed);
            }
        }
        let rest = c.finish();
        if !rest.is_empty() {
            run(rest, audio.len() as f32 / 16000.0, &mut typed);
        }
        println!("typed: {typed}");
        crate::transcribe::local::unload();
    }
}

#[cfg(test)]
mod replay {
    use super::*;

    /// Prints where the cutter splits a WAV when fed like the app feeds it.
    /// UTTER_BENCH_WAV=clip.wav cargo test --no-default-features replay_cuts -- --ignored --nocapture
    #[test]
    #[ignore]
    fn replay_cuts() {
        let Ok(path) = std::env::var("UTTER_BENCH_WAV") else {
            return;
        };
        let mut reader = hound::WavReader::open(path).expect("wav");
        let mut audio: Vec<f32> = reader
            .samples::<i16>()
            .map(|s| s.unwrap_or(0) as f32 / 32768.0)
            .collect();
        audio.extend(std::iter::repeat_n(0.0, 16_000 * 2));
        let mut rs = crate::audio::Resampler::new(16_000, 16_000);
        let mut c = PhraseCutter::default();
        for (i, piece) in audio.chunks(1920).enumerate() {
            let fresh = rs.process(piece);
            if let Some(p) = c.push(&fresh) {
                println!(
                    "at {:.2}s: phrase {:.2}s (speech {} quiet_run {} pending {})",
                    (i + 1) as f32 * 0.12,
                    p.len() as f32 / 16000.0,
                    c.speech,
                    c.quiet_run,
                    c.pending.len()
                );
            }
        }
        println!(
            "end: speech {} quiet_run {} pending {} noise {:?}",
            c.speech,
            c.quiet_run,
            c.pending.len(),
            c.noise
        );
        println!("rest {:.2}s", c.finish().len() as f32 / 16000.0);
    }
}
