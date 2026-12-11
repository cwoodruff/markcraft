//! Reads a Markdown document into simple blocks and styled spans, shared by
//! the PDF and Word exporters. Uses pulldown-cmark with every extension the
//! editor shows (tables, footnotes, task lists, strikethrough, heading ids,
//! definition lists, superscript, subscript) plus ==highlight== and :emoji:.

use pulldown_cmark::{Alignment, CodeBlockKind, Event, Options, Parser, Tag, TagEnd};

#[derive(Clone, Default, Debug, PartialEq)]
pub struct Span {
    pub text: String,
    pub bold: bool,
    pub italic: bool,
    pub strike: bool,
    pub underline: bool,
    pub code: bool,
    pub mark: bool,
    pub sup: bool,
    pub sub: bool,
    pub link: Option<String>,
    /// A picture: `text` is its description.
    pub image: Option<String>,
    /// A line break.
    pub brk: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Block {
    Heading(u8, Vec<Span>),
    Para(Vec<Span>),
    Quote(Vec<Block>),
    List { start: Option<u64>, items: Vec<Item> },
    Code { lang: String, text: String },
    Rule,
    /// aligns: 0 left, 1 centre, 2 right.
    Table { aligns: Vec<u8>, head: Vec<Vec<Span>>, rows: Vec<Vec<Vec<Span>>> },
    Image { src: String, alt: String },
    Term(Vec<Span>),
    Definition(Vec<Block>),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub task: Option<bool>,
    pub blocks: Vec<Block>,
}

#[derive(Clone, Debug, Default)]
pub struct Doc {
    pub blocks: Vec<Block>,
    /// Footnotes in the order they're defined: (label, text).
    pub notes: Vec<(String, Vec<Block>)>,
}

#[derive(Default)]
struct Frame {
    blocks: Vec<Block>,
    items: Vec<Item>,
    task: Option<bool>,
    start: Option<u64>,
    label: String,
}

#[derive(Default)]
struct TableState {
    aligns: Vec<u8>,
    head: Vec<Vec<Span>>,
    rows: Vec<Vec<Vec<Span>>>,
    row: Vec<Vec<Span>>,
}

/// `==text==` → `<mark>text</mark>`, and `:emoji:` → the emoji (when `emoji`
/// is set), outside code.
fn preprocess(md: &str, emoji: bool) -> String {
    let mut out = String::with_capacity(md.len());
    let mut in_fence = false;
    for raw in md.split_inclusive('\n') {
        let t = raw.trim_start();
        if t.starts_with("```") || t.starts_with("~~~") {
            in_fence = !in_fence;
            out.push_str(raw);
            continue;
        }
        if in_fence || raw.starts_with("    ") || raw.starts_with('\t') {
            out.push_str(raw);
            continue;
        }
        // Outside `code` spans only.
        for (k, part) in raw.split('`').enumerate() {
            if k > 0 {
                out.push('`');
            }
            if k % 2 == 1 {
                out.push_str(part);
                continue;
            }
            let mut s = part.to_string();
            let mut from = 0;
            while let Some(a) = s[from..].find("==").map(|a| a + from) {
                let Some(b) = s[a + 2..].find("==") else { break };
                let inner = s[a + 2..a + 2 + b].to_string();
                if b == 0 || inner.starts_with(' ') {
                    from = a + 2;
                    continue;
                }
                let rep = format!("<mark>{inner}</mark>");
                s.replace_range(a..a + 2 + b + 2, &rep);
                from = a + rep.len();
            }
            s = scripts(&s);
            if emoji {
                let mut res = String::new();
                let mut rest = s.as_str();
                while let Some(a) = rest.find(':') {
                    res.push_str(&rest[..a]);
                    let after = &rest[a + 1..];
                    match after.find(':').and_then(|b| crate::live::emoji(&after[..b]).map(|g| (b, g))) {
                        Some((b, g)) => {
                            res.push_str(g);
                            rest = &after[b + 1..];
                        }
                        None => {
                            res.push(':');
                            rest = after;
                        }
                    }
                }
                res.push_str(rest);
                s = res;
            }
            out.push_str(&s);
        }
    }
    out
}

/// `~x~` → `<sub>x</sub>` and `^x^` → `<sup>x</sup>` (single marks, no spaces).
fn scripts(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    while i < s.len() {
        let rest = &s[i..];
        let c = rest.chars().next().unwrap();
        if (c == '~' || c == '^') && !rest[1..].starts_with(c) && !s[..i].ends_with(c) {
            if let Some(j) = rest[1..].find(c) {
                let inner = &rest[1..1 + j];
                let doubled = rest[1 + j + 1..].starts_with(c);
                if j > 0 && !inner.contains(char::is_whitespace) && !doubled {
                    let tag = if c == '~' { "sub" } else { "sup" };
                    out.push_str(&format!("<{tag}>{inner}</{tag}>"));
                    i += j + 2;
                    continue;
                }
            }
        }
        out.push(c);
        i += c.len_utf8();
    }
    out
}

fn flush(stack: &mut [Frame], spans: &mut Vec<Span>) {
    let visible: Vec<&Span> = spans.iter().filter(|s| !s.text.trim().is_empty() || s.image.is_some()).collect();
    if !visible.is_empty() {
        let block = if visible.len() == 1 && visible[0].image.is_some() {
            Block::Image { src: visible[0].image.clone().unwrap(), alt: visible[0].text.clone() }
        } else {
            Block::Para(std::mem::take(spans))
        };
        stack.last_mut().unwrap().blocks.push(block);
    }
    spans.clear();
}

pub fn parse(md: &str, emoji: bool) -> Doc {
    // Equations become pictures (drawn by MathJax) for the exporters.
    let md = crate::math::into_pictures(crate::live::strip_front_matter(md));
    let text = preprocess(&md, emoji);
    let opts = Options::ENABLE_TABLES
        | Options::ENABLE_FOOTNOTES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_HEADING_ATTRIBUTES
        | Options::ENABLE_DEFINITION_LIST
        | Options::ENABLE_SUPERSCRIPT
        | Options::ENABLE_SUBSCRIPT;
    let mut doc = Doc::default();
    let mut stack: Vec<Frame> = vec![Frame::default()];
    let mut spans: Vec<Span> = Vec::new();
    let mut fmt = Span::default();
    let (mut bold, mut italic, mut strike, mut sup, mut sub) = (0i32, 0i32, 0i32, 0i32, 0i32);
    let mut code: Option<(String, String)> = None;
    let mut image: Option<(String, String)> = None;
    let mut table: Option<TableState> = None;
    let mut in_meta = false;

    for ev in Parser::new_ext(&text, opts) {
        fmt.bold = bold > 0;
        fmt.italic = italic > 0;
        fmt.strike = strike > 0;
        fmt.sup = sup > 0;
        fmt.sub = sub > 0;
        match ev {
            Event::Start(tag) => match tag {
                Tag::Paragraph | Tag::Heading { .. } | Tag::DefinitionListTitle => flush(&mut stack, &mut spans),
                Tag::BlockQuote(_) | Tag::DefinitionListDefinition => {
                    flush(&mut stack, &mut spans);
                    stack.push(Frame::default());
                }
                Tag::List(start) => {
                    flush(&mut stack, &mut spans);
                    stack.push(Frame { start, ..Default::default() });
                }
                Tag::Item => stack.push(Frame::default()),
                Tag::FootnoteDefinition(label) => {
                    flush(&mut stack, &mut spans);
                    stack.push(Frame { label: label.to_string(), ..Default::default() });
                }
                Tag::CodeBlock(kind) => {
                    flush(&mut stack, &mut spans);
                    let lang = match kind {
                        CodeBlockKind::Fenced(l) => l.split_whitespace().next().unwrap_or("").to_string(),
                        CodeBlockKind::Indented => String::new(),
                    };
                    code = Some((lang, String::new()));
                }
                Tag::Table(aligns) => {
                    flush(&mut stack, &mut spans);
                    let aligns = aligns
                        .iter()
                        .map(|a| match a {
                            Alignment::Center => 1,
                            Alignment::Right => 2,
                            _ => 0,
                        })
                        .collect();
                    table = Some(TableState { aligns, ..Default::default() });
                }
                Tag::Emphasis => italic += 1,
                Tag::Strong => bold += 1,
                Tag::Strikethrough => strike += 1,
                Tag::Superscript => sup += 1,
                Tag::Subscript => sub += 1,
                Tag::Link { dest_url, .. } => fmt.link = Some(dest_url.to_string()),
                Tag::Image { dest_url, .. } => image = Some((dest_url.to_string(), String::new())),
                Tag::MetadataBlock(_) => in_meta = true,
                _ => {}
            },
            Event::End(tag) => match tag {
                TagEnd::Paragraph => flush(&mut stack, &mut spans),
                TagEnd::Heading(level) => {
                    let s = std::mem::take(&mut spans);
                    stack.last_mut().unwrap().blocks.push(Block::Heading(level as u8, s));
                }
                TagEnd::BlockQuote(_) => {
                    flush(&mut stack, &mut spans);
                    let f = stack.pop().unwrap_or_default();
                    stack.last_mut().unwrap().blocks.push(Block::Quote(f.blocks));
                }
                TagEnd::DefinitionListDefinition => {
                    flush(&mut stack, &mut spans);
                    let f = stack.pop().unwrap_or_default();
                    stack.last_mut().unwrap().blocks.push(Block::Definition(f.blocks));
                }
                TagEnd::DefinitionListTitle => {
                    let s = std::mem::take(&mut spans);
                    stack.last_mut().unwrap().blocks.push(Block::Term(s));
                }
                TagEnd::Item => {
                    flush(&mut stack, &mut spans);
                    let f = stack.pop().unwrap_or_default();
                    stack.last_mut().unwrap().items.push(Item { task: f.task, blocks: f.blocks });
                }
                TagEnd::List(_) => {
                    flush(&mut stack, &mut spans);
                    let f = stack.pop().unwrap_or_default();
                    stack.last_mut().unwrap().blocks.push(Block::List { start: f.start, items: f.items });
                }
                TagEnd::FootnoteDefinition => {
                    flush(&mut stack, &mut spans);
                    let f = stack.pop().unwrap_or_default();
                    doc.notes.push((f.label, f.blocks));
                }
                TagEnd::CodeBlock => {
                    if let Some((lang, mut text)) = code.take() {
                        if text.ends_with('\n') {
                            text.pop();
                        }
                        stack.last_mut().unwrap().blocks.push(Block::Code { lang, text });
                    }
                }
                TagEnd::TableCell => {
                    if let Some(t) = table.as_mut() {
                        t.row.push(std::mem::take(&mut spans));
                    }
                }
                TagEnd::TableHead => {
                    if let Some(t) = table.as_mut() {
                        t.head = std::mem::take(&mut t.row);
                    }
                }
                TagEnd::TableRow => {
                    if let Some(t) = table.as_mut() {
                        let r = std::mem::take(&mut t.row);
                        t.rows.push(r);
                    }
                }
                TagEnd::Table => {
                    if let Some(t) = table.take() {
                        stack.last_mut().unwrap().blocks.push(Block::Table { aligns: t.aligns, head: t.head, rows: t.rows });
                    }
                }
                TagEnd::Emphasis => italic -= 1,
                TagEnd::Strong => bold -= 1,
                TagEnd::Strikethrough => strike -= 1,
                TagEnd::Superscript => sup -= 1,
                TagEnd::Subscript => sub -= 1,
                TagEnd::Link => fmt.link = None,
                TagEnd::Image => {
                    if let Some((src, alt)) = image.take() {
                        spans.push(Span { text: alt, image: Some(src), link: fmt.link.clone(), ..Default::default() });
                    }
                }
                TagEnd::MetadataBlock(_) => in_meta = false,
                _ => {}
            },
            Event::Text(t) | Event::InlineMath(t) | Event::DisplayMath(t) => {
                if in_meta {
                    continue;
                }
                if let Some((_, buf)) = code.as_mut() {
                    buf.push_str(&t);
                } else if let Some((_, alt)) = image.as_mut() {
                    alt.push_str(&t);
                } else {
                    spans.push(Span { text: t.to_string(), ..fmt.clone() });
                }
            }
            Event::Code(t) => spans.push(Span { text: t.to_string(), code: true, ..fmt.clone() }),
            Event::SoftBreak => spans.push(Span { text: " ".into(), ..fmt.clone() }),
            Event::HardBreak => spans.push(Span { brk: true, ..Default::default() }),
            Event::Rule => {
                flush(&mut stack, &mut spans);
                stack.last_mut().unwrap().blocks.push(Block::Rule);
            }
            Event::TaskListMarker(done) => stack.last_mut().unwrap().task = Some(done),
            Event::FootnoteReference(label) => {
                spans.push(Span { text: label.to_string(), sup: true, ..Default::default() });
            }
            Event::Html(h) | Event::InlineHtml(h) => {
                let tag = h.trim().to_lowercase();
                match tag.as_str() {
                    "<mark>" => fmt.mark = true,
                    "</mark>" => fmt.mark = false,
                    "<u>" | "<ins>" => fmt.underline = true,
                    "</u>" | "</ins>" => fmt.underline = false,
                    "<b>" | "<strong>" => bold += 1,
                    "</b>" | "</strong>" => bold -= 1,
                    "<i>" | "<em>" => italic += 1,
                    "</i>" | "</em>" => italic -= 1,
                    "<s>" | "<del>" | "<strike>" => strike += 1,
                    "</s>" | "</del>" | "</strike>" => strike -= 1,
                    "<sup>" => sup += 1,
                    "</sup>" => sup -= 1,
                    "<sub>" => sub += 1,
                    "</sub>" => sub -= 1,
                    "<kbd>" | "<code>" | "<samp>" => fmt.code = true,
                    "</kbd>" | "</code>" | "</samp>" => fmt.code = false,
                    "<br>" | "<br/>" | "<br />" => spans.push(Span { brk: true, ..Default::default() }),
                    _ => {}
                }
            }
        }
    }
    flush(&mut stack, &mut spans);
    doc.blocks = stack.into_iter().next().map(|f| f.blocks).unwrap_or_default();
    doc
}

/// Resolves a picture path relative to the document's folder.
/// How many of a picture's pixels make one screen pixel: 2 for pictures drawn
/// at double size for sharp printing (equations, named "…@2x.png").
pub fn pixel_scale(src: &str) -> f32 {
    if src.contains("@2x.") { 2.0 } else { 1.0 }
}

/// Whether a picture is an equation (its description is then its TeX).
pub fn is_math_picture(src: &str) -> bool {
    src.contains(crate::math::PICTURE_MARK)
}

pub fn resolve(src: &str, base: Option<&std::path::Path>) -> Option<std::path::PathBuf> {
    if src.contains("://") || src.starts_with("data:") {
        return None;
    }
    let src = src.strip_prefix("file://").unwrap_or(src).replace("%20", " ");
    let p = std::path::PathBuf::from(&src);
    if p.is_absolute() {
        return Some(p);
    }
    base.map(|b| b.join(p))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_every_kind_of_block() {
        let md = "# Title\n\nSome **bold** ==mark== H~2~O X^2^ :tada: [l](https://a.b) note[^1].\n\n> quote\n\n1. one\n2. two\n\n- [x] done\n\n```rust\nfn x() {}\n```\n\n---\n\n| a | b |\n|:-:|--:|\n| 1 | 2 |\n\n![pic](p.png)\n\nTerm\n: Def\n\n[^1]: Note.\n";
        let d = parse(md, true);
        let kinds: Vec<&str> = d
            .blocks
            .iter()
            .map(|b| match b {
                Block::Heading(..) => "h",
                Block::Para(_) => "p",
                Block::Quote(_) => "q",
                Block::List { .. } => "l",
                Block::Code { .. } => "c",
                Block::Rule => "r",
                Block::Table { .. } => "t",
                Block::Image { .. } => "i",
                Block::Term(_) => "dt",
                Block::Definition(_) => "dd",
            })
            .collect();
        assert_eq!(kinds, ["h", "p", "q", "l", "l", "c", "r", "t", "i", "dt", "dd"]);
        let Block::Para(spans) = &d.blocks[1] else { panic!() };
        assert!(spans.iter().any(|s| s.bold && s.text == "bold"));
        assert!(spans.iter().any(|s| s.mark && s.text == "mark"));
        assert!(spans.iter().any(|s| s.sub && s.text == "2"));
        assert!(spans.iter().any(|s| s.sup && s.text == "2"));
        assert!(spans.iter().any(|s| s.text.contains('🎉')));
        assert!(spans.iter().any(|s| s.link.as_deref() == Some("https://a.b")));
        let Block::List { items, .. } = &d.blocks[4] else { panic!() };
        assert_eq!(items[0].task, Some(true));
        let Block::Table { aligns, .. } = &d.blocks[7] else { panic!() };
        assert_eq!(aligns, &vec![1, 2]);
        assert_eq!(d.notes.len(), 1);
    }
}
