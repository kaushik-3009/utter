//! A tiny Markdown parser, just enough for AI meeting notes: headings,
//! bullets, checkboxes, numbered lists and paragraphs. `ui/markdown.slint`
//! draws the lines.

use super::MdLine;
use crate::storage::md_plain as plain;

pub fn lines(md: &str) -> Vec<MdLine> {
    let mut out = Vec::new();
    for raw in md.lines() {
        let line = raw.trim_end();
        let trimmed = line.trim_start();
        let indent = (line.len() - trimmed.len()) as f32 * 4.0;
        let (kind, marker, text): (i32, String, &str) = if trimmed.is_empty() {
            (0, String::new(), "")
        } else if let Some(h) = trimmed.strip_prefix("### ") {
            (3, String::new(), h)
        } else if let Some(h) = trimmed.strip_prefix("## ") {
            (2, String::new(), h)
        } else if let Some(h) = trimmed.strip_prefix("# ") {
            (1, String::new(), h)
        } else if let Some((done, text)) = checkbox(trimmed) {
            if done {
                (6, String::new(), text)
            } else {
                (5, String::new(), text)
            }
        } else if let Some(text) = trimmed
            .strip_prefix("- ")
            .or_else(|| trimmed.strip_prefix("* "))
        {
            (4, "•".into(), text)
        } else if let Some((num, text)) = numbered(trimmed) {
            (7, format!("{num}."), text)
        } else {
            (8, String::new(), trimmed)
        };
        out.push(MdLine {
            kind,
            marker: marker.into(),
            text: plain(text).into(),
            raw: crate::storage::line_parts(line).1.into(),
            indent,
        });
    }
    out
}

fn checkbox(s: &str) -> Option<(bool, &str)> {
    for (prefix, done) in [
        ("- [ ] ", false),
        ("- [x] ", true),
        ("- [X] ", true),
        ("* [ ] ", false),
    ] {
        if let Some(rest) = s.strip_prefix(prefix) {
            return Some((done, rest));
        }
    }
    None
}

fn numbered(s: &str) -> Option<(&str, &str)> {
    let dot = s.find(". ")?;
    let (num, rest) = s.split_at(dot);
    if !num.is_empty() && num.len() <= 3 && num.chars().all(|c| c.is_ascii_digit()) {
        Some((num, &rest[2..]))
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn parses_list_markers() {
        assert_eq!(super::checkbox("- [ ] Ship it"), Some((false, "Ship it")));
        assert_eq!(super::plain("*Demo:* a **bold** `x`"), "Demo: a bold x");
        assert_eq!(super::plain("2 * 3"), "2 * 3");
        assert_eq!(super::numbered("12. Twelve"), Some(("12", "Twelve")));
        assert_eq!(super::numbered("v1. nope"), None);
        assert_eq!(super::plain("**Bold** and `code`"), "Bold and code");
    }

    #[test]
    fn classifies_lines() {
        let l = super::lines("## Decisions\n- [x] Ship it\n  - detail\n\nPlain");
        let kinds: Vec<i32> = l.iter().map(|l| l.kind).collect();
        assert_eq!(kinds, vec![2, 6, 4, 0, 8]);
        assert_eq!(l[2].indent, 8.0);
        assert_eq!(l[1].text.as_str(), "Ship it");
    }
}
