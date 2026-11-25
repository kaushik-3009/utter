//! Instant, offline text fixes applied to every dictation:
//! spoken commands ("new line", "scratch that") and snippet expansion.

use crate::config::Snippet;

/// Handles "new paragraph", "new line" and "scratch that".
pub fn apply_voice_commands(text: &str) -> String {
    commands(text).trim().to_string()
}

/// The same for a piece of live typing: a line break at either end stays
/// (the piece may be just "new line"), only spaces are trimmed.
pub fn apply_voice_commands_live(text: &str) -> String {
    commands(text).trim_matches([' ', '\t']).to_string()
}

fn commands(text: &str) -> String {
    let mut out = text.to_string();
    out = replace_command(&out, "new paragraph", "\n\n");
    out = replace_command(&out, "new line", "\n");
    out = scratch_that(&out);
    tidy(&out)
}

/// Replaces a spoken command (ASCII, any case) with `with`, eating the
/// punctuation and spaces Whisper puts around it: "there. New line. How" → "there.\nHow".
fn replace_command(text: &str, phrase: &str, with: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(pos) = find_ci(rest, phrase) {
        let before = rest[..pos].trim_end_matches([' ', ',']);
        out.push_str(before);
        out.push_str(with);
        let after = &rest[pos + phrase.len()..];
        rest = after.trim_start_matches(['.', ',', '!', '?', ':', ';', ' ']);
    }
    out.push_str(rest);
    out
}

/// "I'll be there at five. Scratch that. I'll be there at six." → "I'll be there at six."
fn scratch_that(text: &str) -> String {
    let mut s = text.to_string();
    while let Some(pos) = find_ci(&s, "scratch that") {
        let head = s[..pos].trim_end_matches([' ', ',', '.']);
        // Start of the sentence we're deleting.
        let cut = head
            .rfind(['.', '!', '?', '\n'])
            .map(|i| i + 1)
            .unwrap_or(0);
        let tail = s[pos + "scratch that".len()..].trim_start_matches(['.', ',', '!', '?', ' ']);
        let mut joined = s[..cut].trim_end_matches(' ').to_string();
        if !joined.is_empty() && !joined.ends_with('\n') && !tail.is_empty() {
            joined.push(' ');
        }
        joined.push_str(tail);
        s = joined;
    }
    s
}

/// Case-insensitive ASCII search that only matches whole words.
fn find_ci(hay: &str, needle: &str) -> Option<usize> {
    let h = hay.as_bytes();
    let n = needle.as_bytes();
    if n.is_empty() || h.len() < n.len() {
        return None;
    }
    (0..=h.len() - n.len()).find(|&i| {
        h[i..i + n.len()].eq_ignore_ascii_case(n)
            && (i == 0 || !h[i - 1].is_ascii_alphanumeric())
            && (i + n.len() == h.len() || !h[i + n.len()].is_ascii_alphanumeric())
            // the match must start and end on character boundaries
            && hay.is_char_boundary(i)
            && hay.is_char_boundary(i + n.len())
    })
}

fn tidy(s: &str) -> String {
    // Capitalise the first letter of each new line.
    let mut out = String::with_capacity(s.len());
    let mut cap_next = false;
    for ch in s.chars() {
        if cap_next && ch.is_alphabetic() {
            out.extend(ch.to_uppercase());
            cap_next = false;
            continue;
        }
        if ch == '\n' {
            cap_next = true;
        } else if !ch.is_whitespace() {
            cap_next = false;
        }
        out.push(ch);
    }
    out
}

/// Lowercase letters and digits only: "My  e-mail!" → "my email".
pub fn normalize(s: &str) -> String {
    let cleaned: String = s
        .chars()
        .map(|c| {
            if c.is_alphanumeric() {
                c.to_ascii_lowercase()
            } else if c.is_whitespace() {
                ' '
            } else {
                '\0'
            }
        })
        .filter(|&c| c != '\0')
        .collect();
    cleaned.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// If the whole dictation is just a snippet's trigger, return its text.
pub fn whole_snippet<'a>(text: &str, snippets: &'a [Snippet]) -> Option<&'a str> {
    let said = normalize(text);
    if said.is_empty() {
        return None;
    }
    snippets
        .iter()
        .find(|s| !s.trigger.trim().is_empty() && normalize(&s.trigger) == said)
        .map(|s| s.text.as_str())
}

/// Expands snippet triggers that appear inside a longer dictation.
pub fn expand_snippets(text: &str, snippets: &[Snippet]) -> String {
    let mut out = text.to_string();
    for sn in snippets {
        let trigger = sn.trigger.trim();
        if trigger.is_empty() || !trigger.is_ascii() {
            continue;
        }
        let mut result = String::with_capacity(out.len());
        let mut rest = out.as_str();
        while let Some(pos) = find_ci(rest, trigger) {
            result.push_str(&rest[..pos]);
            result.push_str(&sn.text);
            rest = &rest[pos + trigger.len()..];
        }
        result.push_str(rest);
        out = result;
    }
    out
}

/// Counts words the way people do.
pub fn word_count(s: &str) -> usize {
    s.split_whitespace().count()
}

// ---------------------------------------------------------------------------
// Your words: a personal dictionary
// ---------------------------------------------------------------------------

/// One entry of "Your words": a term to spell right, or a fix for something
/// the engine keeps mishearing ("prio -> Priya").
#[derive(Debug, PartialEq)]
struct Entry {
    heard: Option<String>,
    term: String,
}

fn parse_vocabulary(vocab: &str) -> Vec<Entry> {
    vocab
        .split([',', '\n', ';'])
        .filter_map(|item| {
            let item = item.trim();
            if item.is_empty() {
                return None;
            }
            for arrow in ["->", "=>", "→"] {
                if let Some((a, b)) = item.split_once(arrow) {
                    let (a, b) = (a.trim(), b.trim());
                    return (!a.is_empty() && !b.is_empty()).then(|| Entry {
                        heard: Some(a.to_string()),
                        term: b.to_string(),
                    });
                }
            }
            Some(Entry {
                heard: None,
                term: item.to_string(),
            })
        })
        .collect()
}

/// Everyday words that are never "corrected" to a term that sounds like them
/// ("shop" stays "shop" even if "Shopify" is in your words).
const COMMON: &[&str] = &[
    "about", "after", "again", "also", "back", "because", "been", "before", "being", "best",
    "better", "both", "call", "came", "come", "could", "data", "days", "does", "done", "down",
    "each", "even", "every", "find", "first", "from", "give", "going", "good", "great", "have",
    "help", "here", "high", "into", "just", "keep", "kind", "know", "last", "later", "like",
    "line", "little", "long", "look", "made", "make", "many", "more", "most", "much", "must",
    "name", "need", "never", "next", "nice", "note", "notes", "only", "open", "other", "over",
    "part", "people", "place", "plan", "point", "pretty", "price", "pro", "put", "really", "right",
    "said", "same", "send", "should", "show", "ship", "shop", "side", "since", "some", "sound",
    "start", "still", "such", "sure", "take", "team", "tell", "than", "that", "their", "them",
    "then", "there", "these", "they", "thing", "think", "this", "those", "time", "today", "told",
    "very", "want", "week", "well", "were", "what", "when", "where", "which", "while", "will",
    "with", "work", "would", "write", "year", "your", "prior", "price", "pride",
];

/// Edit distance where swapping one vowel for another costs half: names are
/// mostly misheard in their vowels ("Prio" for "Priya").
fn sound_distance(a: &str, b: &str) -> f32 {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    let vowel = |c: char| "aeiouy".contains(c);
    let mut prev: Vec<f32> = (0..=b.len()).map(|j| j as f32).collect();
    for i in 1..=a.len() {
        let mut cur = vec![i as f32; b.len() + 1];
        for j in 1..=b.len() {
            let sub = if a[i - 1] == b[j - 1] {
                0.0
            } else if vowel(a[i - 1]) && vowel(b[j - 1]) {
                0.5
            } else {
                1.0
            };
            cur[j] = (prev[j - 1] + sub).min(prev[j] + 1.0).min(cur[j - 1] + 1.0);
        }
        prev = cur;
    }
    prev[b.len()]
}

/// Whether `heard` (lowercase letters) is close enough to `term` to be a
/// mishearing of it.
fn sounds_like(heard: &str, term: &str) -> bool {
    if heard == term || heard.len() < 3 || term.len() < 4 {
        return false;
    }
    // The first sound is almost never misheard.
    if heard.chars().next() != term.chars().next() || COMMON.contains(&heard) {
        return false;
    }
    let n = term.chars().count() as f32;
    let allowed: f32 = if n <= 4.0 {
        1.0
    } else if n <= 7.0 {
        1.5
    } else {
        2.5
    };
    sound_distance(heard, term) <= allowed.min(n * 0.4)
}

fn letters(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(|c| c.to_lowercase())
        .collect()
}

/// Splits a word into its leading punctuation, core and trailing punctuation.
fn split_punct(w: &str) -> (&str, &str, &str) {
    let start = w.find(|c: char| c.is_alphanumeric()).unwrap_or(w.len());
    let end = w
        .rfind(|c: char| c.is_alphanumeric())
        .map(|i| i + w[i..].chars().next().map_or(1, char::len_utf8))
        .unwrap_or(start);
    (&w[..start], &w[start..end], &w[end..])
}

/// Spells your words right: fixes their capitals ("kubernetes" →
/// "Kubernetes"), applies your "heard -> meant" fixes, and replaces words
/// that sound like one of your terms ("Prio" → "Priya").
pub fn fix_vocabulary(text: &str, vocab: &str) -> String {
    let entries = parse_vocabulary(vocab);
    if entries.is_empty() || text.trim().is_empty() {
        return text.to_string();
    }
    let mut entries = entries;
    // Longest terms first, so "Acme Cloud" wins over "Acme".
    entries.sort_by_key(|e| std::cmp::Reverse(e.heard.as_deref().unwrap_or(&e.term).len()));
    let mut words: Vec<String> = text.split_whitespace().map(str::to_string).collect();
    let mut i = 0;
    'word: while i < words.len() {
        for entry in entries.iter() {
            let pattern = entry.heard.as_deref().unwrap_or(&entry.term);
            let target = letters(pattern);
            if target.is_empty() {
                continue;
            }
            let kw = pattern.split_whitespace().count().max(1);
            // A term may also be said as one word more ("postgres sql").
            let spans: &[usize] = if entry.heard.is_none() {
                &[kw + 1, kw]
            } else {
                &[kw]
            };
            for &k in spans {
                if i + k > words.len() {
                    continue;
                }
                let window: String = words[i..i + k].iter().map(|w| letters(w)).collect();
                if window.is_empty() {
                    continue;
                }
                let hit = if window == target {
                    true
                } else if entry.heard.is_some() {
                    false
                } else if k == 1 {
                    sounds_like(&window, &target)
                } else {
                    window.len() >= 6
                        && window.chars().next() == target.chars().next()
                        && sound_distance(&window, &target)
                            <= (target.chars().count() as f32 * 0.15).max(1.0)
                };
                if !hit {
                    continue;
                }
                let (lead, _, _) = split_punct(&words[i]);
                let (_, _, trail) = split_punct(&words[i + k - 1]);
                let fixed = format!("{lead}{}{trail}", entry.term);
                words.splice(i..i + k, std::iter::once(fixed));
                i += 1;
                continue 'word;
            }
        }
        i += 1;
    }
    words.join(" ")
}

// ---------------------------------------------------------------------------
// On-device clean-up: what the Clean tone does when no AI service is set up.
// ---------------------------------------------------------------------------

/// Sounds people make while thinking, never meant to be written down.
const FILLERS: &[&str] = &[
    "um", "umm", "uh", "uhh", "uhm", "er", "erm", "ah", "hmm", "mm", "mhm",
];

/// Drops filler sounds ("um", "uh") and stutters ("the the"), word by word, so
/// it also works on words typed while you're still talking.
pub fn drop_fillers(text: &str) -> String {
    let mut out: Vec<String> = Vec::new();
    for w in text.split_whitespace() {
        let core = w
            .trim_matches(|c: char| !c.is_alphanumeric())
            .to_lowercase();
        if FILLERS.contains(&core.as_str()) {
            // "…we ship um." keeps the full stop on the word before.
            if let Some(end) = w.chars().last().filter(|c| matches!(c, '.' | '?' | '!'))
                && let Some(prev) = out.last_mut()
                && !prev.ends_with(['.', '?', '!', ',', ';', ':'])
            {
                prev.push(end);
            }
            continue;
        }
        // "I I think" → "I think"; "that that" and "had had" can be meant.
        if let Some(prev) = out.last() {
            let prev_core = prev
                .trim_matches(|c: char| !c.is_alphanumeric())
                .to_lowercase();
            let prev_open = !prev.ends_with(|c: char| !c.is_alphanumeric());
            if prev_open
                && prev_core == core
                && !core.is_empty()
                && core.chars().all(char::is_alphabetic)
                && !matches!(core.as_str(), "that" | "had")
            {
                out.pop();
            }
        }
        out.push(w.to_string());
    }
    out.join(" ")
}

/// The Clean tone without AI: fillers and stutters out, and each sentence
/// starts with a capital (a dropped "Um," can leave "so we…" at the start).
pub fn clean_up(text: &str) -> String {
    let dropped = drop_fillers(text);
    let mut out = String::with_capacity(dropped.len());
    let mut cap_next = true;
    for ch in dropped.chars() {
        if cap_next && ch.is_alphabetic() {
            out.extend(ch.to_uppercase());
            cap_next = false;
            continue;
        }
        if matches!(ch, '.' | '?' | '!' | '\n') {
            cap_next = true;
        } else if !ch.is_whitespace() {
            cap_next = false;
        }
        out.push(ch);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn live_pieces_keep_their_line_breaks() {
        assert_eq!(apply_voice_commands_live("new line,"), "\n");
        assert_eq!(
            apply_voice_commands_live("Wednesday, new line"),
            "Wednesday\n"
        );
        assert_eq!(
            apply_voice_commands_live("new line please send"),
            "\nPlease send"
        );
        assert_eq!(apply_voice_commands("Wednesday, new line"), "Wednesday");
    }

    #[test]
    fn new_line_and_paragraph() {
        assert_eq!(
            apply_voice_commands("Hello there. New line. How are you?"),
            "Hello there.\nHow are you?"
        );
        assert_eq!(
            apply_voice_commands("Point one, new paragraph, point two."),
            "Point one\n\nPoint two."
        );
    }

    #[test]
    fn scratch_that_removes_previous_sentence() {
        assert_eq!(
            apply_voice_commands("Let's meet at five. Scratch that. Let's meet at six."),
            "Let's meet at six."
        );
        assert_eq!(
            apply_voice_commands("Hello. Wrong thing scratch that"),
            "Hello."
        );
    }

    #[test]
    fn leaves_normal_text_alone() {
        let t = "The newline character is tricky.";
        assert_eq!(apply_voice_commands(t), t);
        assert_eq!(
            apply_voice_commands("Café. New line. Ça va"),
            "Café.\nÇa va"
        );
    }

    #[test]
    fn your_words() {
        let v = "Priya, Acme Cloud, Kubernetes\nship it -> Shipit, PostgreSQL";
        assert_eq!(
            fix_vocabulary("Do a quick review with Prio before that.", v),
            "Do a quick review with Priya before that."
        );
        assert_eq!(fix_vocabulary("ask prya, please", v), "ask Priya, please");
        assert_eq!(
            fix_vocabulary("we run kubernetes on acme cloud.", v),
            "we run Kubernetes on Acme Cloud."
        );
        assert_eq!(
            fix_vocabulary("Let's ship it today", v),
            "Let's Shipit today"
        );
        assert_eq!(
            fix_vocabulary("move to postgres sql", v),
            "move to PostgreSQL"
        );
        // Everyday words and different first sounds stay as they are.
        assert_eq!(
            fix_vocabulary("print the prior price", v),
            "print the prior price"
        );
        assert_eq!(fix_vocabulary("Bria said hi", v), "Bria said hi");
        assert_eq!(fix_vocabulary("anything", ""), "anything");
    }

    #[test]
    fn snippets() {
        let sn = vec![Snippet {
            trigger: "my email".into(),
            text: "me@example.com".into(),
        }];
        assert_eq!(whole_snippet("My email.", &sn), Some("me@example.com"));
        assert_eq!(whole_snippet("send my email", &sn), None);
        assert_eq!(
            expand_snippets("Reach me at my email, thanks", &sn),
            "Reach me at me@example.com, thanks"
        );
    }
}

#[cfg(test)]
mod clean_tests {
    use super::{clean_up, drop_fillers};

    #[test]
    fn drops_fillers_and_stutters() {
        assert_eq!(
            clean_up("Um, so we ship on Thursday."),
            "So we ship on Thursday."
        );
        assert_eq!(
            clean_up("I I think the the demo is uh fine."),
            "I think the demo is fine."
        );
        assert_eq!(clean_up("We ship Friday um."), "We ship Friday.");
        assert_eq!(
            drop_fillers("I know that that is right"),
            "I know that that is right"
        );
        assert_eq!(
            clean_up("Done. Uh, next is pricing."),
            "Done. Next is pricing."
        );
        assert_eq!(clean_up("Plain text stays."), "Plain text stays.");
    }
}
