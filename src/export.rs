//! A small Markdown-to-HTML converter for "Export as HTML".

use crate::live::{heading_level, is_hr, list_marker};

fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

fn inline(s: &str) -> String {
    let s = esc(s);
    let mut out = String::new();
    let mut rest = s.as_str();
    while !rest.is_empty() {
        if let Some(r) = rest.strip_prefix('`') {
            if let Some(j) = r.find('`') {
                out += &format!("<code>{}</code>", &r[..j]);
                rest = &r[j + 1..];
                continue;
            }
        }
        // <https://autolinks> (already escaped)
        if let Some(r) = rest.strip_prefix("&lt;") {
            if let Some(j) = r.find("&gt;") {
                let inner = &r[..j];
                if inner.contains("://") || (inner.contains('@') && !inner.contains(' ')) {
                    let href = if inner.contains('@') && !inner.contains("://") { format!("mailto:{inner}") } else { inner.to_string() };
                    out += &format!("<a href=\"{href}\">{inner}</a>");
                    rest = &r[j + 4..];
                    continue;
                }
            }
        }
        // Footnote references [^id]
        if let Some(r) = rest.strip_prefix("[^") {
            if let Some(j) = r.find(']') {
                let id = &r[..j];
                if !id.is_empty() && !id.contains(' ') {
                    out += &format!("<sup><a href=\"#fn-{id}\" id=\"ref-{id}\">{id}</a></sup>");
                    rest = &r[j + 1..];
                    continue;
                }
            }
        }
        // :emoji:
        if let Some(r) = rest.strip_prefix(':') {
            if let Some(j) = r.find(':') {
                if let Some(g) = crate::live::emoji(&r[..j]) {
                    out += g;
                    rest = &r[j + 1..];
                    continue;
                }
            }
        }
        let mut done = false;
        for (pat, tag) in [
            ("***", "strong><em"),
            ("___", "strong><em"),
            ("**", "strong"),
            ("__", "strong"),
            ("~~", "del"),
            ("==", "mark"),
            ("*", "em"),
            ("_", "em"),
            ("~", "sub"),
            ("^", "sup"),
        ] {
            if let Some(r) = rest.strip_prefix(pat) {
                if let Some(j) = r.find(pat) {
                    if j > 0 && !((pat == "~" || pat == "^") && r[..j].contains(' ')) {
                        let close = if tag == "strong><em" { "em></strong".to_string() } else { tag.to_string() };
                        out += &format!("<{tag}>{}</{close}>", inline_raw(&r[..j]));
                        rest = &r[j + pat.len()..];
                        done = true;
                        break;
                    }
                }
            }
        }
        if done {
            continue;
        }
        let img = rest.starts_with("![");
        if img || rest.starts_with('[') {
            let open = if img { 2 } else { 1 };
            if let Some(c) = rest[open..].find("](") {
                let label = &rest[open..open + c];
                let after = &rest[open + c + 2..];
                if let Some(p) = after.find(')') {
                    let url = &after[..p];
                    if img {
                        out += &format!("<img src=\"{url}\" alt=\"{label}\">");
                    } else {
                        out += &format!("<a href=\"{url}\">{}</a>", inline_raw(label));
                    }
                    rest = &after[p + 1..];
                    continue;
                }
            }
        }
        let ch = rest.chars().next().unwrap();
        out.push(ch);
        rest = &rest[ch.len_utf8()..];
    }
    out
}

/// `inline` on text that is already escaped.
fn inline_raw(s: &str) -> String {
    inline(&s.replace("&lt;", "<").replace("&gt;", ">").replace("&amp;", "&"))
}

/// Just the HTML of `md` (no page around it), for "Copy as HTML Code".
pub fn to_html_fragment(md: &str) -> String {
    let page = to_html(md, "");
    let start = page.find("<body>\n").map(|k| k + "<body>\n".len()).unwrap_or(0);
    let end = page.rfind("</body>").unwrap_or(page.len());
    page[start..end.max(start)].trim_end().to_string()
}

/// `md` as plain text (marks removed, one blank line between blocks), for
/// "Copy as Plain Text".
pub fn to_plain_text(md: &str) -> String {
    use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};
    let mut out = String::new();
    let mut list: Vec<Option<u64>> = Vec::new();
    for ev in Parser::new_ext(md, Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS) {
        match ev {
            Event::Text(t) | Event::Code(t) => out.push_str(&t),
            Event::SoftBreak => out.push(' '),
            Event::HardBreak => out.push('\n'),
            Event::Start(Tag::List(start)) => list.push(start),
            Event::End(TagEnd::List(_)) => {
                list.pop();
                if list.is_empty() {
                    out.push('\n');
                }
            }
            Event::Start(Tag::Item) => {
                out.push_str(&"  ".repeat(list.len().saturating_sub(1)));
                match list.last_mut() {
                    Some(Some(n)) => {
                        out.push_str(&format!("{n}. "));
                        *n += 1;
                    }
                    _ => out.push_str("• "),
                }
            }
            Event::TaskListMarker(done) => out.push_str(if done { "[x] " } else { "[ ] " }),
            Event::End(TagEnd::Item) => {
                if !out.ends_with('\n') {
                    out.push('\n');
                }
            }
            Event::End(TagEnd::TableCell) => out.push('\t'),
            Event::End(TagEnd::TableRow | TagEnd::TableHead) => {
                if out.ends_with('\t') {
                    out.pop();
                }
                out.push('\n');
            }
            Event::End(TagEnd::Paragraph | TagEnd::Heading(_) | TagEnd::CodeBlock | TagEnd::BlockQuote(_) | TagEnd::Table) => {
                if list.is_empty() {
                    while out.ends_with('\n') {
                        out.pop();
                    }
                    out.push_str("\n\n");
                } else if !out.ends_with('\n') {
                    out.push('\n');
                }
            }
            _ => {}
        }
    }
    out.trim_end().to_string()
}

pub fn to_html(md: &str, title: &str) -> String {
    // YAML front matter is the document's details, not its text: left out.
    let md = crate::live::strip_front_matter(md);
    // Equations are set aside (as plain words the converter leaves alone)
    // and put back as SVG at the end, like Typora's MathJax output.
    let mut maths: Vec<(String, bool)> = Vec::new();
    let md = &crate::live::map_math(md, &mut |tex, display| {
        maths.push((tex.to_string(), display));
        format!("MCMATH{}Z", maths.len() - 1)
    });
    // Turn reference-style links [text][id] into inline ones first.
    let mut md = md.to_string();
    let defs: Vec<(String, String)> = md
        .lines()
        .filter_map(|l| {
            let t = l.trim_start();
            if !t.starts_with('[') || t.starts_with("[^") {
                return None;
            }
            let (id, rest) = t[1..].split_once("]:")?;
            let url = rest.trim().trim_start_matches('<').split(['>', ' ']).next()?.to_string();
            Some((id.to_string(), url))
        })
        .collect();
    for (id, url) in &defs {
        md = md.replace(&format!("][{id}]"), &format!("]({url})")).replace(&format!("] [{id}]"), &format!("]({url})"));
    }
    let md = md.as_str();
    let mut notes: Vec<String> = Vec::new();
    let mut body = String::new();
    let lines: Vec<&str> = md.lines().collect();
    let mut i = 0;
    let mut para: Vec<&str> = Vec::new();
    let flush = |para: &mut Vec<&str>, body: &mut String| {
        if !para.is_empty() {
            *body += &format!("<p>{}</p>\n", inline(&para.join(" ")));
            para.clear();
        }
    };
    while i < lines.len() {
        let l = lines[i];
        let t = l.trim_start();
        if t.starts_with("```") || t.starts_with("~~~") {
            flush(&mut para, &mut body);
            let lang = t[3..].trim();
            let mut code = Vec::new();
            i += 1;
            while i < lines.len() && !(lines[i].trim_start().starts_with("```") || lines[i].trim_start().starts_with("~~~")) {
                code.push(lines[i]);
                i += 1;
            }
            let first = lang.split_whitespace().next().unwrap_or("");
            match crate::diagram::is_mermaid(first).then(|| crate::diagram::svg(&crate::diagram::with_typora_settings(&code.join("\n"), false))) {
                // Mermaid diagrams go in as pictures (crisp at any size).
                Some(Ok(svg)) => body += &format!("<figure class=\"mermaid\">{svg}</figure>\n"),
                _ => body += &format!("<pre><code class=\"language-{lang}\">{}</code></pre>\n", esc(&code.join("\n"))),
            }
            i += 1;
            continue;
        }
        let next = lines.get(i + 1).copied().unwrap_or("");
        let setext = {
            let n = next.trim();
            if n.len() >= 2 && n.chars().all(|c| c == '=') {
                Some(1)
            } else if n.len() >= 2 && n.chars().all(|c| c == '-') && para.is_empty() {
                Some(2)
            } else {
                None
            }
        };
        if l.trim().is_empty() {
            flush(&mut para, &mut body);
        } else if let (Some(h), true) = (setext, heading_level(l).is_none() && list_marker(l).is_none() && !t.starts_with('>')) {
            flush(&mut para, &mut body);
            body += &format!("<h{h}>{}</h{h}>\n", inline(l.trim()));
            i += 2;
            continue;
        } else if let Some(h) = heading_level(l) {
            flush(&mut para, &mut body);
            let mut text = l.trim_start()[h..].trim().trim_end_matches('#').trim().to_string();
            let mut id = String::new();
            if text.ends_with('}') {
                if let Some(k) = text.rfind("{#") {
                    id = format!(" id=\"{}\"", esc(&text[k + 2..text.len() - 1]));
                    text = text[..k].trim().to_string();
                }
            }
            body += &format!("<h{h}{id}>{}</h{h}>\n", inline(&text));
        } else if let Some(def) = t.strip_prefix("[^").and_then(|r| r.split_once("]:")) {
            flush(&mut para, &mut body);
            notes.push(format!("<li id=\"fn-{}\">{} <a href=\"#ref-{}\">↩</a></li>", esc(def.0), inline(def.1.trim()), esc(def.0)));
        } else if t.starts_with('[') && t.contains("]:") && !t.starts_with("[^") {
            // Reference definitions are used by the links, not shown.
        } else if next.starts_with(": ") {
            flush(&mut para, &mut body);
            body += &format!("<dl>\n<dt>{}</dt>\n", inline(l.trim()));
            i += 1;
            while i < lines.len() && lines[i].starts_with(": ") {
                body += &format!("<dd>{}</dd>\n", inline(&lines[i][2..]));
                i += 1;
            }
            body += "</dl>\n";
            continue;
        } else if is_hr(l) {
            flush(&mut para, &mut body);
            body += "<hr>\n";
        } else if t.starts_with('>') {
            flush(&mut para, &mut body);
            let mut q = Vec::new();
            while i < lines.len() && lines[i].trim_start().starts_with('>') {
                q.push(lines[i].trim_start().trim_start_matches('>').trim());
                i += 1;
            }
            body += &format!("<blockquote><p>{}</p></blockquote>\n", inline(&q.join(" ")));
            continue;
        } else if let Some(m) = list_marker(l) {
            flush(&mut para, &mut body);
            let tag = if m.ordered { "ol" } else { "ul" };
            body += &format!("<{tag}>\n");
            while i < lines.len() {
                let Some(m) = list_marker(lines[i]) else { break };
                let li = lines[i];
                let item = match m.task {
                    Some((c, end)) => format!(
                        "<input type=\"checkbox\" disabled{}> {}",
                        if c { " checked" } else { "" },
                        inline(&li[end..])
                    ),
                    None => inline(&li[m.marker_end..]),
                };
                body += &format!("<li>{item}</li>\n");
                i += 1;
            }
            body += &format!("</{tag}>\n");
            continue;
        } else if t.starts_with('|') {
            flush(&mut para, &mut body);
            body += "<table>\n";
            let mut row = 0;
            while i < lines.len() && lines[i].trim_start().starts_with('|') {
                let r = lines[i].trim();
                if r.chars().all(|c| matches!(c, '|' | '-' | ':' | ' ')) {
                    i += 1;
                    continue;
                }
                let cell = if row == 0 { "th" } else { "td" };
                body += "<tr>";
                for c in r.trim_matches('|').split('|') {
                    body += &format!("<{cell}>{}</{cell}>", inline(c.trim()));
                }
                body += "</tr>\n";
                row += 1;
                i += 1;
            }
            body += "</table>\n";
            continue;
        } else {
            para.push(l.trim());
        }
        i += 1;
    }
    flush(&mut para, &mut body);
    if !notes.is_empty() {
        body += &format!("<hr>\n<ol class=\"footnotes\">\n{}\n</ol>\n", notes.join("\n"));
    }
    let mut body = body;
    for (k, (tex, display)) in maths.iter().enumerate().rev() {
        let token = format!("MCMATH{k}Z");
        let svg = crate::math::svg(tex, *display).map(|s| s.replace('\n', " "));
        let (block, inline) = match svg {
            Ok(s) => (format!("<div class=\"math-block\">{s}</div>"), format!("<span class=\"math\">{s}</span>")),
            Err(_) => {
                let t = esc(tex);
                (format!("<pre class=\"math-block\">$$\n{t}\n$$</pre>"), format!("<code>${t}$</code>"))
            }
        };
        body = body.replace(&format!("<p>{token}</p>"), &block).replace(&token, &inline);
    }
    format!(
        "<!doctype html>\n<html><head><meta charset=\"utf-8\"><title>{}</title>\n<style>\nbody{{font-family:-apple-system,Helvetica,Arial,sans-serif;max-width:820px;margin:40px auto;padding:0 30px;color:#333;line-height:1.65;font-size:16px}}\nh1,h2{{border-bottom:1px solid #eee;padding-bottom:.3em}}\ncode{{background:#f3f4f4;padding:2px 4px;border-radius:3px;font-family:Menlo,monospace;font-size:.9em}}\npre{{background:#f6f8fa;padding:12px;border-radius:4px;overflow:auto}}pre code{{background:none;padding:0}}\nblockquote{{border-left:4px solid #dfe2e5;margin:0;padding:0 15px;color:#777}}\ntable{{border-collapse:collapse}}th,td{{border:1px solid #dfe2e5;padding:6px 13px}}\na{{color:#4183c4}}img{{max-width:100%}}figure.mermaid{{margin:1em 0;text-align:center}}figure.mermaid svg{{max-width:100%;height:auto}}mark{{background:#fff19c}}dt{{font-weight:bold}}dd{{margin-left:28px}}.footnotes{{font-size:.9em;color:#666}}.math-block{{margin:.8em 0;text-align:center;overflow-x:auto}}\n</style></head><body>\n{}</body></html>\n",
        esc(title),
        body
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copies_as_html_and_plain_text() {
        let md = "# Title\n\nSome **bold** and [a link](https://x.y).\n\n- one\n- two\n";
        let html = to_html_fragment(md);
        assert!(html.starts_with("<h1") && html.contains("<strong>bold</strong>") && !html.contains("<body"), "{html}");
        assert_eq!(to_plain_text(md), "Title\n\nSome bold and a link.\n\n• one\n• two");
    }

    #[test]
    fn exports_extended_syntax() {
        let md = "Title\n=====\n\n## Sub {#sub-id}\n\n***both*** ==mark== H~2~O X^2^ :tada: <https://a.b> [r][1] note[^n]\n\nTerm\n: Def\n\n[1]: https://r.s\n[^n]: The note.\n";
        let html = to_html(md, "t");
        for want in [
            "<h1>Title</h1>",
            "<h2 id=\"sub-id\">Sub</h2>",
            "<strong><em>both</em></strong>",
            "<mark>mark</mark>",
            "<sub>2</sub>",
            "<sup>2</sup>",
            "🎉",
            "<a href=\"https://a.b\">",
            "<a href=\"https://r.s\">r</a>",
            "<dt>Term</dt>",
            "<dd>Def</dd>",
            "id=\"fn-n\"",
        ] {
            assert!(html.contains(want), "missing {want} in {html}");
        }
    }
}
