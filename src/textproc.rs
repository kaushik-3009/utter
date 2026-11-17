//! Instant, offline text fixes applied to every dictation:
//! spoken commands ("new line", "scratch that") and snippet expansion.

use crate::config::Snippet;

/// Handles "new paragraph", "new line" and "scratch that".
pub fn apply_voice_commands(text: &str) -> String {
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
    out.trim().to_string()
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

#[cfg(test)]
mod tests {
    use super::*;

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
