//! Paste that keeps formatting.
//!
//! * Markdown copied as text (from another editor, a .md file, a chat) is
//!   pasted as it is, with invisible troublemakers cleaned out: Windows line
//!   endings, non-breaking spaces and zero-width characters stop headings,
//!   lists and tables from being recognised.
//! * Formatted text copied from a web page, Word, Google Docs, Mail and so on
//!   arrives as HTML; it is turned into Markdown so headings, bold, italics,
//!   links, lists, quotes, code and tables come through.
//! * On macOS, rich text (RTF) from TextEdit, Notes or Pages is converted to
//!   HTML with the system's `textutil` first.

/// Cleans text so Markdown in it is recognised.
pub fn normalize(s: &str) -> String {
    let s = s.replace("\r\n", "\n").replace('\r', "\n");
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '\u{a0}' | '\u{2007}' | '\u{202f}' => out.push(' '),
            '\u{2028}' | '\u{2029}' => out.push('\n'),
            '\u{200b}' | '\u{200c}' | '\u{200d}' | '\u{feff}' | '\u{2060}' => {}
            _ => out.push(c),
        }
    }
    // Typographic bullets ("•\titem") become Markdown list items.
    let mut lines: Vec<String> = Vec::new();
    for line in out.split('\n') {
        let indent = line.len() - line.trim_start().len();
        let t = line.trim_start();
        let converted = ["• ", "•\t", "◦ ", "◦\t", "▪ ", "▪\t", "– ", "‣ "]
            .iter()
            .find(|p| t.starts_with(**p))
            .map(|p| format!("{}- {}", &line[..indent], t[p.len()..].trim_start()));
        lines.push(converted.unwrap_or_else(|| line.to_string()));
    }
    lines.join("\n")
}

/// Whether plain text already carries Markdown marks.
#[allow(dead_code)]
pub fn looks_like_markdown(t: &str) -> bool {
    let lines = t.lines().take(400);
    for l in lines {
        let s = l.trim_start();
        let hashes = s.chars().take_while(|c| *c == '#').count();
        let heading = (1..=6).contains(&hashes) && s[hashes..].starts_with(' ');
        let list = s.starts_with("- ") || s.starts_with("* ") || s.starts_with("+ ") || {
            let d = s.chars().take_while(|c| c.is_ascii_digit()).count();
            d > 0 && (s[d..].starts_with(". ") || s[d..].starts_with(") "))
        };
        if heading
            || list
            || s.starts_with("> ")
            || s.starts_with("```")
            || s.starts_with("~~~")
            || (s.starts_with('|') && s.ends_with('|'))
            || crate::live::is_hr(l)
        {
            return true;
        }
    }
    let inline = ["**", "__", "~~", "](", "![", "``", "==", "[^"];
    inline.iter().any(|p| t.contains(p)) || t.matches('`').count() >= 2
}

/// Whether HTML carries real formatting (not just coloured spans from a code editor).
pub fn has_formatting(html: &str) -> bool {
    let h = html.to_lowercase();
    [
        "<h1", "<h2", "<h3", "<h4", "<h5", "<h6", "<strong", "<b>", "<b ", "<em>", "<em ", "<i>", "<i ", "<a ", "<ul",
        "<ol", "<li", "<table", "<pre", "<blockquote", "<img", "<code", "<del", "<s>", "<strike", "<mark", "<sup",
        "<sub", "<hr", "font-weight:bold", "font-weight: bold", "font-weight:700", "font-weight: 700",
        "font-style:italic", "font-style: italic",
    ]
    .iter()
    .any(|t| h.contains(t))
}

/// Turns styled spans (Google Docs, Word, Pages) into <b>/<i>/<s> tags the
/// converter understands, and drops Google Docs' wrapper "<b style=font-weight:normal>".
fn semantic_spans(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let mut stack: Vec<(&'static str, String)> = Vec::new(); // (tag, closing text)
    let mut rest = html;
    while let Some(lt) = rest.find('<') {
        out.push_str(&rest[..lt]);
        rest = &rest[lt..];
        let Some(gt) = rest.find('>') else { break };
        let tag = &rest[..=gt];
        let lower = tag.to_lowercase().replace(' ', "");
        let name: String = tag.to_lowercase().trim_start_matches(['<', '/']).chars().take_while(|c| c.is_ascii_alphanumeric()).collect();
        let closing = lower.starts_with("</");
        if (name == "span" || name == "b") && !lower.ends_with("/>") {
            if closing {
                if let Some(pos) = stack.iter().rposition(|(t, _)| *t == if name == "b" { "b" } else { "span" }) {
                    let (_, close) = stack.remove(pos);
                    out.push_str(&close);
                } else {
                    out.push_str(tag);
                }
            } else {
                let bold = lower.contains("font-weight:bold")
                    || ["700", "600", "800", "900"].iter().any(|w| lower.contains(&format!("font-weight:{w}")));
                let unbold = lower.contains("font-weight:normal") || lower.contains("font-weight:400");
                let italic = lower.contains("font-style:italic");
                let strike = lower.contains("line-through");
                let mut open = String::new();
                let mut close = String::new();
                if (name == "b" && !unbold) || (name == "span" && bold) {
                    open.push_str("<b>");
                    close.insert_str(0, "</b>");
                }
                if italic {
                    open.push_str("<i>");
                    close.insert_str(0, "</i>");
                }
                if strike {
                    open.push_str("<del>");
                    close.insert_str(0, "</del>");
                }
                out.push_str(&open);
                stack.push((if name == "b" { "b" } else { "span" }, close));
            }
        } else {
            out.push_str(tag);
        }
        rest = &rest[gt + 1..];
    }
    out.push_str(rest);
    out
}

/// Converts formatted HTML to Markdown.
pub fn html_to_markdown(html: &str) -> Option<String> {
    let html = semantic_spans(html);
    let options = htmd::options::Options {
        heading_style: htmd::options::HeadingStyle::Atx,
        hr_style: htmd::options::HrStyle::Dashes,
        bullet_list_marker: htmd::options::BulletListMarker::Dash,
        ul_bullet_spacing: 1,
        ol_number_spacing: 1,
        code_block_style: htmd::options::CodeBlockStyle::Fenced,
        ..Default::default()
    };
    let conv = htmd::HtmlToMarkdown::builder()
        .options(options)
        .skip_tags(vec!["script", "style", "head", "meta", "title", "noscript"])
        .build();
    let md = conv.convert(&html).ok()?;
    // Strikethrough and highlights the converter leaves as plain text.
    let md = md.trim().to_string();
    (!md.is_empty()).then_some(md)
}

/// Picks what to paste from the clipboard's plain text and HTML.
/// Marks that only appear in Markdown source, never in the plain-text copy
/// of formatted writing (which can still have "1. " or "- " list markers).
pub fn is_markdown_source(t: &str) -> bool {
    let heading = t.lines().any(|l| {
        let s = l.trim_start();
        let h = s.chars().take_while(|c| *c == '#').count();
        (1..=6).contains(&h) && s[h..].starts_with(' ')
    });
    let fence = t.lines().any(|l| l.trim_start().starts_with("```") || l.trim_start().starts_with("~~~"));
    let table = t.lines().any(|l| {
        let s = l.trim();
        s.starts_with('|') && s.contains("---")
    });
    heading || fence || table || ["**", "__", "](", "![", "~~", "[^"].iter().any(|p| t.contains(p))
}

pub fn choose(text: Option<String>, html: Option<String>) -> Option<String> {
    // Formatted text (Grammarly, web pages, Word, Docs) is converted from its
    // HTML unless the plain copy is itself Markdown source.
    let source = text.as_deref().is_some_and(is_markdown_source);
    if source {
        return text.map(|t| normalize(&t));
    }
    if let Some(h) = html.filter(|h| has_formatting(h)) {
        if let Some(md) = html_to_markdown(&h) {
            return Some(normalize(&md));
        }
    }
    text.map(|t| normalize(&t))
}

/// Rich text on the macOS clipboard, as HTML (via the system's textutil).
#[cfg(target_os = "macos")]
fn rtf_as_html() -> Option<String> {
    use std::io::Write;
    use std::process::{Command, Stdio};
    let rtf = Command::new("pbpaste").args(["-Prefer", "rtf"]).output().ok()?.stdout;
    if !rtf.starts_with(b"{\\rtf") {
        return None;
    }
    let mut child = Command::new("textutil")
        .args(["-stdin", "-stdout", "-format", "rtf", "-convert", "html"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .ok()?;
    child.stdin.take()?.write_all(&rtf).ok()?;
    let out = child.wait_with_output().ok()?;
    String::from_utf8(out.stdout).ok()
}

/// What Paste should insert: Markdown that keeps the copied formatting.
pub fn from_clipboard() -> Option<String> {
    let mut cb = arboard::Clipboard::new().ok()?;
    let text = cb.get_text().ok();
    let html = cb.get().html().ok();
    #[cfg(target_os = "macos")]
    let html = html.or_else(|| if text.as_deref().is_some_and(is_markdown_source) { None } else { rtf_as_html() });
    choose(text, html)
}

/// Always converts the clipboard's formatted version (HTML or rich text) to
/// Markdown, falling back to plain text when there is none.
pub fn formatted_from_clipboard() -> Option<String> {
    let mut cb = arboard::Clipboard::new().ok()?;
    let text = cb.get_text().ok();
    let html = cb.get().html().ok();
    #[cfg(target_os = "macos")]
    let html = html.or_else(rtf_as_html);
    html.and_then(|h| html_to_markdown(&h)).map(|m| normalize(&m)).or_else(|| text.map(|t| normalize(&t)))
}

/// Plain text from the clipboard, only cleaned (Paste and Match Style).
pub fn plain_from_clipboard() -> Option<String> {
    arboard::Clipboard::new().ok()?.get_text().ok().map(|t| normalize(&t))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn markdown_text_pastes_as_is_but_cleaned() {
        let copied = "# Title\r\n\r\n-\u{a0}one\r\n- two\r\n\r\n| a | b |\r\n| - | - |\r\n";
        let html = "<span style=\"color:red\"># Title</span><br>";
        let got = choose(Some(copied.into()), Some(html.into())).unwrap();
        assert_eq!(got, "# Title\n\n- one\n- two\n\n| a | b |\n| - | - |\n");
    }

    #[test]
    fn formatted_html_becomes_markdown() {
        let html = "<meta charset='utf-8'><h1>Title</h1><p>Some <b>bold</b>, <i>italic</i> and a <a href=\"https://a.b\">link</a>.</p><ul><li>one</li><li>two</li></ul><blockquote><p>quoted</p></blockquote><pre><code>let x = 1;</code></pre><table><tr><th>A</th><th>B</th></tr><tr><td>1</td><td>2</td></tr></table>";
        let got = choose(Some("Title\nSome bold, italic and a link.\none\ntwo".into()), Some(html.into())).unwrap();
        for want in ["# Title", "**bold**", "*italic*", "[link](https://a.b)", "- one", "- two", "> quoted", "```", "let x = 1;", "| A", "| 1"] {
            assert!(got.contains(want), "missing {want:?} in:\n{got}");
        }
    }

    #[test]
    fn google_docs_style_spans_keep_bold_and_italic() {
        let html = "<b style=\"font-weight:normal;\" id=\"docs-internal-guid-1\"><p><span style=\"font-weight:700\">Strong</span> and <span style=\"font-style:italic\">slanted</span> words</p></b>";
        let got = choose(Some("Strong and slanted words".into()), Some(html.into())).unwrap();
        assert!(got.contains("**Strong**"), "{got}");
        assert!(got.contains("*slanted*"), "{got}");
        assert!(!got.starts_with("**Strong and"), "the wrapper must not bold everything: {got}");
    }

    #[test]
    fn code_editor_html_is_ignored_for_plain_text() {
        let html = "<div style=\"color:#000\"><span style=\"color:#00f\">fn</span> main() {}</div>";
        let got = choose(Some("fn main() {}".into()), Some(html.into())).unwrap();
        assert_eq!(got, "fn main() {}");
    }

    #[test]
    fn typographic_bullets_become_list_items() {
        assert_eq!(normalize("•\tone\n  • two"), "- one\n  - two");
    }
}

#[cfg(test)]
mod grammarly_tests {
    use super::*;

    /// Grammarly (like many editors) puts formatted HTML on the clipboard and a
    /// plain copy that still has "1. " numbers but no other marks.
    #[test]
    fn grammarly_style_copy_is_converted_from_html() {
        let plain = "Weekly Update\n\n1. Shipped the editor\n2. Fixed paste\n\nThe release is ready.";
        let html = "<div><h2>Weekly Update</h2><ol><li><p>Shipped the <strong>editor</strong></p></li><li><p>Fixed <em>paste</em></p></li></ol><p>The release is <a href=\"https://x.y\">ready</a>.</p></div>";
        let got = choose(Some(plain.into()), Some(html.into())).unwrap();
        for want in ["## Weekly Update", "1. Shipped the **editor**", "Fixed *paste*", "[ready](https://x.y)"] {
            assert!(got.contains(want), "missing {want:?} in:\n{got}");
        }
    }
}
