//! Text changes behind the Paragraph and Format menus. Positions are in
//! characters (what the editor's cursor uses), converted to bytes here.

use crate::live::{heading_level, list_marker};
use crate::menu::Cmd;

pub fn char_to_byte(s: &str, ci: usize) -> usize {
    s.char_indices().nth(ci).map(|(b, _)| b).unwrap_or(s.len())
}

fn byte_to_char(s: &str, bi: usize) -> usize {
    s[..bi.min(s.len())].chars().count()
}

/// Headings in the document: (level, title, char index of the line).
pub fn headings(text: &str) -> Vec<(usize, String, usize)> {
    let mut out = Vec::new();
    let mut ci = 0;
    let mut in_code = false;
    for raw in text.split_inclusive('\n') {
        let l = raw.trim_end_matches('\n');
        let t = l.trim_start();
        if t.starts_with("```") || t.starts_with("~~~") {
            in_code = !in_code;
        } else if !in_code {
            if let Some(h) = heading_level(l) {
                let title = l[h..].trim().replace(['*', '`', '_'], "");
                if !title.is_empty() {
                    out.push((h, title, ci));
                }
            }
        }
        ci += raw.chars().count();
    }
    out
}

/// Byte range of the whole lines touched by bytes a..b.
fn line_span(s: &str, a: usize, b: usize) -> (usize, usize) {
    let start = s[..a].rfind('\n').map(|i| i + 1).unwrap_or(0);
    let end = s[b..].find('\n').map(|i| b + i).unwrap_or(s.len());
    (start, end)
}

/// Removes a heading, quote or list prefix from a line.
fn strip_block(l: &str) -> &str {
    if let Some(h) = heading_level(l) {
        return l[h..].trim_start();
    }
    let t = l.trim_start();
    if let Some(r) = t.strip_prefix('>') {
        return r.strip_prefix(' ').unwrap_or(r);
    }
    if let Some(m) = list_marker(l) {
        let end = m.task.map(|t| t.1).unwrap_or(m.marker_end);
        return &l[end..];
    }
    l
}

/// Applies a command. Returns the new selection (chars) if the text changed.
pub fn apply(text: &mut String, cmd: Cmd, a: usize, b: usize) -> Option<(usize, usize)> {
    let ba = char_to_byte(text, a);
    let bb = char_to_byte(text, b);
    match cmd {
        Cmd::Bold => Some(wrap(text, ba, bb, "**")),
        Cmd::Italic => Some(wrap(text, ba, bb, "*")),
        Cmd::InlineCode => Some(wrap(text, ba, bb, "`")),
        // Format ▸ Inline Math (⌃M): $…$ around the selection.
        Cmd::InlineMath => Some(wrap(text, ba, bb, "$")),
        Cmd::Strike => Some(wrap(text, ba, bb, "~~")),
        Cmd::Link | Cmd::Image => {
            let sel = text[ba..bb].to_string();
            let (open, label) = if cmd == Cmd::Image { ("![", "image") } else { ("[", "link text") };
            let label = if sel.is_empty() { label.to_string() } else { sel };
            let url = if cmd == Cmd::Image { "image.png" } else { "https://" };
            let ins = format!("{open}{label}]({url})");
            text.replace_range(ba..bb, &ins);
            let url_start = byte_to_char(text, ba) + open.chars().count() + label.chars().count() + 2;
            Some((url_start, url_start + url.chars().count()))
        }
        Cmd::Heading(_) | Cmd::Paragraph | Cmd::Quote | Cmd::BulletList | Cmd::NumberList | Cmd::TaskList => {
            let (ls, le) = line_span(text, ba, bb);
            let lines: Vec<&str> = text[ls..le].split('\n').collect();
            let has = |l: &str| match cmd {
                Cmd::Heading(n) => heading_level(l) == Some(n as usize),
                Cmd::Quote => l.trim_start().starts_with('>'),
                Cmd::BulletList => list_marker(l).is_some_and(|m| !m.ordered && m.task.is_none()),
                Cmd::NumberList => list_marker(l).is_some_and(|m| m.ordered),
                Cmd::TaskList => list_marker(l).is_some_and(|m| m.task.is_some()),
                _ => false,
            };
            let all_have = lines.iter().all(|l| has(l));
            let mut out = Vec::new();
            let mut n = 0;
            for l in &lines {
                let body = strip_block(l);
                if all_have || cmd == Cmd::Paragraph || (l.trim().is_empty() && lines.len() > 1) {
                    out.push(body.to_string());
                    continue;
                }
                n += 1;
                let prefix = match cmd {
                    Cmd::Heading(h) => format!("{} ", "#".repeat(h as usize)),
                    Cmd::Quote => "> ".into(),
                    Cmd::BulletList => "- ".into(),
                    Cmd::NumberList => format!("{n}. "),
                    Cmd::TaskList => "- [ ] ".into(),
                    _ => String::new(),
                };
                out.push(format!("{prefix}{body}"));
            }
            let new = out.join("\n");
            text.replace_range(ls..le, &new);
            let end = byte_to_char(text, ls + new.len());
            Some((end, end))
        }
        Cmd::CapTitleAs(i) => {
            let style = crate::titlecase::STYLES.get(i as usize).map(|s| s.0).unwrap_or(crate::titlecase::Style::Apa);
            if ba < bb {
                // The selection.
                let new = crate::titlecase::title_case(&text[ba..bb], style);
                text.replace_range(ba..bb, &new);
                let a2 = byte_to_char(text, ba);
                return Some((a2, a2 + new.chars().count()));
            }
            // No selection: the line the cursor is on, without its heading /
            // list / quote marks, closing #'s or {#id}.
            let (ls, le) = line_span(text, ba, ba);
            let line = &text[ls..le];
            let body = strip_block(line);
            let start = ls + (line.len() - body.len());
            let mut body_end = body.trim_end().len();
            if body[..body_end].ends_with('}') {
                if let Some(k) = body[..body_end].rfind("{#") {
                    body_end = body[..k].trim_end().len();
                }
            }
            if heading_level(line).is_some() {
                let without = body[..body_end].trim_end_matches('#');
                if without.len() < body_end && (without.is_empty() || without.ends_with(' ')) {
                    body_end = without.trim_end().len();
                }
            }
            let end = start + body_end;
            let new = crate::titlecase::title_case(&text[start..end], style);
            if new == text[start..end] {
                return None;
            }
            text.replace_range(start..end, &new);
            Some((a, a))
        }
        Cmd::CodeBlock => {
            let (ls, le) = line_span(text, ba, bb);
            let inner = text[ls..le].to_string();
            let new = format!("```\n{inner}\n```");
            text.replace_range(ls..le, &new);
            let c = byte_to_char(text, ls) + 4 + inner.chars().count();
            Some((c, c))
        }
        Cmd::Table => {
            let (_, le) = line_span(text, bb, bb);
            let lead = if text[..le].trim().is_empty() || text[..le].ends_with("\n\n") { "" } else { "\n\n" };
            let t = format!("{lead}| Column 1 | Column 2 | Column 3 |\n| --- | --- | --- |\n|  |  |  |\n");
            text.insert_str(le, &t);
            let c = byte_to_char(text, le) + lead.chars().count() + 2;
            Some((c, c + 8))
        }
        Cmd::ClearFormat => {
            // The selection, widened over marks that wrap it exactly
            // ("**bold**" when only "bold" is selected).
            if ba >= bb {
                return None;
            }
            let (mut ba, mut bb) = (ba, bb);
            loop {
                let m = INLINE_MARKS.iter().find(|m| text[..ba].ends_with(*m) && text[bb..].starts_with(*m));
                match m {
                    Some(m) => {
                        ba -= m.len();
                        bb += m.len();
                    }
                    None => break,
                }
            }
            let new = clear_inline(&text[ba..bb]);
            if new == text[ba..bb] {
                return None;
            }
            text.replace_range(ba..bb, &new);
            let a2 = byte_to_char(text, ba);
            Some((a2, a2 + new.chars().count()))
        }
        Cmd::InsertDiagram => {
            // A starter Mermaid diagram on its own lines after the cursor's line.
            let (_, le) = line_span(text, bb, bb);
            let lead = if text[..le].trim().is_empty() { "" } else if text[..le].ends_with("\n\n") { "" } else { "\n\n" };
            let body = "flowchart LR\n  A[Start] --> B[Next step]\n  B --> C[Done]";
            let t = format!("{lead}```mermaid\n{body}\n```\n");
            text.insert_str(le, &t);
            let c = byte_to_char(text, le) + lead.chars().count() + "```mermaid\n".len();
            Some((c, c + body.chars().count()))
        }
        Cmd::InsertMath => {
            // Paragraph ▸ Math Block (⌥⌘B): a $$ block after the cursor's line,
            // holding the selection if there was one.
            let sel = text[ba..bb].trim().to_string();
            if !sel.is_empty() {
                let t = format!("$$\n{sel}\n$$");
                text.replace_range(ba..bb, &t);
                let c = byte_to_char(text, ba) + 3;
                return Some((c, c + sel.chars().count()));
            }
            let (_, le) = line_span(text, bb, bb);
            let lead = if text[..le].trim().is_empty() || text[..le].ends_with("\n\n") { "" } else { "\n\n" };
            text.insert_str(le, &format!("{lead}$$\n\n$$\n"));
            let c = byte_to_char(text, le) + lead.chars().count() + 3;
            Some((c, c))
        }
        Cmd::InsertToc => {
            // Paragraph ▸ Table of Contents: Typora's [toc] on its own line.
            let (_, le) = line_span(text, bb, bb);
            let lead = if text[..le].trim().is_empty() || text[..le].ends_with("\n\n") { "" } else { "\n\n" };
            let t = format!("{lead}[toc]\n");
            text.insert_str(le, &t);
            let c = byte_to_char(text, le + t.len());
            Some((c, c))
        }
        Cmd::InsertFrontMatter => {
            // Paragraph ▸ YAML Front Matter: a --- block at the very top.
            if text.starts_with("---\n") || text.starts_with("---\r\n") {
                return Some((4, 4));
            }
            let title = headings(text).first().map(|h| h.1.clone()).unwrap_or_default();
            let body = format!("title: {title}");
            text.insert_str(0, &format!("---\n{body}\n---\n\n"));
            Some((4 + 7, 4 + body.chars().count()))
        }
        Cmd::Rule => {
            let (_, le) = line_span(text, bb, bb);
            let ins = "\n\n---\n";
            text.insert_str(le, ins);
            let c = byte_to_char(text, le + ins.len());
            Some((c, c))
        }
        _ => None,
    }
}

/// Inline style marks, longest first.
const INLINE_MARKS: &[&str] = &["***", "___", "**", "__", "~~", "==", "*", "_", "`", "~", "^"];

/// `s` without inline styling: emphasis, strikethrough, highlight, code and
/// sub/superscript marks, links (their text kept) and simple HTML tags such as
/// `<u>` and `<mark>`. Underscores and asterisks inside words, and anything
/// escaped with `\`, stay.
pub fn clear_inline(s: &str) -> String {
    let c: Vec<char> = s.chars().collect();
    let n = c.len();
    let word = |i: usize| i < n && c[i].is_alphanumeric();
    let mut out = String::new();
    let mut i = 0;
    while i < n {
        let ch = c[i];
        if ch == '\\' && i + 1 < n {
            out.push(ch);
            out.push(c[i + 1]);
            i += 2;
            continue;
        }
        // [text](url) and ![alt](url) → text
        if ch == '[' || (ch == '!' && i + 1 < n && c[i + 1] == '[') {
            let open = if ch == '!' { i + 1 } else { i };
            if let Some(close) = (open + 1..n).find(|&j| c[j] == ']') {
                if close + 1 < n && c[close + 1] == '(' {
                    if let Some(end) = (close + 2..n).find(|&j| c[j] == ')') {
                        out.extend(&c[open + 1..close]);
                        i = end + 1;
                        continue;
                    }
                }
            }
        }
        // <u>, </mark>, <sub> … (not <https://…> autolinks)
        if ch == '<' {
            if let Some(end) = (i + 1..n.min(i + 12)).find(|&j| c[j] == '>') {
                let tag: String = c[i + 1..end].iter().collect();
                let name = tag.trim_start_matches('/');
                if !name.is_empty() && name.chars().all(|x| x.is_ascii_alphabetic()) {
                    i = end + 1;
                    continue;
                }
            }
        }
        if matches!(ch, '*' | '~' | '=' | '`' | '^') {
            let run = (i..n).take_while(|&j| c[j] == ch).count();
            // A lone = or ~ or ^ between words is text (a = b, 2^3).
            let lone_text = run == 1 && matches!(ch, '=' | '~' | '^') && (i == 0 || c[i - 1] == ' ') && (i + 1 >= n || c[i + 1] == ' ');
            if !lone_text && !(ch == '=' && run == 1) {
                i += run;
                continue;
            }
        }
        if ch == '_' {
            let run = (i..n).take_while(|&j| c[j] == '_').count();
            // Only at a word's edge: snake_case stays.
            if !(i > 0 && word(i - 1) && word(i + run)) {
                i += run;
                continue;
            }
        }
        out.push(ch);
        i += 1;
    }
    out
}

/// Wraps (or unwraps) the selection with a mark like `**`.
fn wrap(text: &mut String, ba: usize, bb: usize, m: &str) -> (usize, usize) {
    let ml = m.len();
    // Already wrapped just outside the selection? Remove the marks.
    if ba >= ml && text[..ba].ends_with(m) && text[bb..].starts_with(m) {
        text.replace_range(bb..bb + ml, "");
        text.replace_range(ba - ml..ba, "");
        let a = byte_to_char(text, ba - ml);
        let b = byte_to_char(text, bb - ml);
        return (a, b);
    }
    // Selection includes the marks? Remove them.
    let sel = &text[ba..bb];
    if sel.len() >= 2 * ml && sel.starts_with(m) && sel.ends_with(m) {
        let inner = sel[ml..sel.len() - ml].to_string();
        text.replace_range(ba..bb, &inner);
        let a = byte_to_char(text, ba);
        return (a, a + inner.chars().count());
    }
    text.insert_str(bb, m);
    text.insert_str(ba, m);
    let a = byte_to_char(text, ba + ml);
    let b = byte_to_char(text, bb + ml);
    (a, b)
}

/// Enter inside a list item: continue the list, or end it on an empty item.
/// Returns the new cursor (chars) when it handled the key.
pub fn list_enter(text: &mut String, cursor: usize) -> Option<usize> {
    let bi = char_to_byte(text, cursor);
    let ls = text[..bi].rfind('\n').map(|i| i + 1).unwrap_or(0);
    let le = text[bi..].find('\n').map(|i| bi + i).unwrap_or(text.len());
    let line = &text[ls..le];
    let m = list_marker(line)?;
    let marker_end = m.task.map(|t| t.1).unwrap_or(m.marker_end);
    if bi < ls + marker_end {
        return None;
    }
    if line[marker_end..].trim().is_empty() {
        // Empty item: end the list.
        text.replace_range(ls..le, "");
        return Some(byte_to_char(text, ls));
    }
    let indent = &line[..m.indent];
    let marker = &line[m.indent..m.marker_end];
    let next_marker = if m.ordered {
        let digits: String = marker.chars().take_while(|c| c.is_ascii_digit()).collect();
        let n: usize = digits.parse().unwrap_or(1);
        let sep = marker.chars().nth(digits.len()).unwrap_or('.');
        format!("{}{} ", n + 1, sep)
    } else {
        marker.to_string()
    };
    let task = if m.task.is_some() { "[ ] " } else { "" };
    let ins = format!("\n{indent}{next_marker}{task}");
    text.insert_str(bi, &ins);
    Some(cursor + ins.chars().count())
}

#[cfg(test)]
mod tests {

    #[test]
    fn inserts_math_toc_and_front_matter() {
        let mut d = String::from("# Notes\nSome text");
        apply(&mut d, Cmd::InsertMath, 17, 17);
        assert!(d.ends_with("Some text\n\n$$\n\n$$\n"), "{d:?}");
        let mut d = String::from("E=mc^2");
        let r = apply(&mut d, Cmd::InlineMath, 0, 6);
        assert_eq!(d, "$E=mc^2$");
        assert_eq!(r, Some((1, 7)));
        let mut d = String::from("# Title\n\nBody");
        apply(&mut d, Cmd::InsertToc, 0, 0);
        assert!(d.starts_with("# Title\n\n[toc]\n"), "{d:?}");
        let mut d = String::from("# My Trip\n\nBody");
        apply(&mut d, Cmd::InsertFrontMatter, 5, 5);
        assert!(d.starts_with("---\ntitle: My Trip\n---\n\n# My Trip"), "{d:?}");
        assert_eq!(apply(&mut d, Cmd::InsertFrontMatter, 0, 0), Some((4, 4)), "only one front matter");
        assert_eq!(crate::live::strip_front_matter(&d), "# My Trip\n\nBody");
    }

    #[test]
    fn clear_format_removes_inline_styles() {
        assert_eq!(clear_inline("**bold**, *it*, ~~gone~~, ==mark==, `code`, H~2~O and [a link](https://x.y)"), "bold, it, gone, mark, code, H2O and a link");
        assert_eq!(clear_inline("snake_case and a = b and 2 ^ 3 and \\*kept\\*"), "snake_case and a = b and 2 ^ 3 and \\*kept\\*");
        assert_eq!(clear_inline("<u>under</u> <https://x.y>"), "under <https://x.y>");
        let mut t = "Some **bold** text".to_string();
        let r = apply(&mut t, Cmd::ClearFormat, 7, 11);
        assert_eq!((t.as_str(), r), ("Some bold text", Some((5, 9))), "marks just outside the selection go too");
        let mut d = "Intro".to_string();
        apply(&mut d, Cmd::InsertDiagram, 0, 0);
        assert!(d.starts_with("Intro\n\n```mermaid\nflowchart LR") && d.ends_with("```\n"), "{d}");
    }

    use super::*;

    #[test]
    fn bold_wraps_and_unwraps() {
        let mut t = "hello world".to_string();
        let r = apply(&mut t, Cmd::Bold, 0, 5).unwrap();
        assert_eq!(t, "**hello** world");
        apply(&mut t, Cmd::Bold, r.0, r.1).unwrap();
        assert_eq!(t, "hello world");
    }

    #[test]
    fn heading_toggles() {
        let mut t = "a\nTitle\nb".to_string();
        apply(&mut t, Cmd::Heading(2), 3, 3);
        assert_eq!(t, "a\n## Title\nb");
        apply(&mut t, Cmd::Heading(2), 4, 4);
        assert_eq!(t, "a\nTitle\nb");
    }

    #[test]
    fn enter_continues_lists() {
        let mut t = "- one".to_string();
        let c = list_enter(&mut t, 5).unwrap();
        assert_eq!(t, "- one\n- ");
        let c2 = list_enter(&mut t, c).unwrap();
        assert_eq!(t, "- one\n");
        assert_eq!(c2, 6);
        let mut t = "1. a".to_string();
        list_enter(&mut t, 4);
        assert_eq!(t, "1. a\n2. ");
    }
}

#[cfg(test)]
mod title_tests {
    use super::*;

    #[test]
    fn capitalizes_the_heading_under_the_cursor() {
        let mut t = "intro\n## the art of war: a guide for beginners {#art}\nend".to_string();
        apply(&mut t, Cmd::CapTitleAs(0), 10, 10);
        assert_eq!(t, "intro\n## The Art of War: A Guide for Beginners {#art}\nend");
    }

    #[test]
    fn capitalizes_a_selection() {
        let mut t = "x a tale of two cities y".to_string();
        let r = apply(&mut t, Cmd::CapTitleAs(2), 2, 22).unwrap();
        assert_eq!(t, "x A Tale of Two Cities y");
        assert_eq!(r, (2, 22));
    }
}
