//! "Export as Word": writes a .docx with real Word headings, lists, tables,
//! links, pictures, code blocks, quotes and footnotes.

use crate::docmodel::{self, Block, Doc, Span};
use docx_rs::*;
use std::path::Path;

/// One piece of the document body, in order.
enum Child {
    P(Paragraph),
    T(Table),
}

struct W<'a> {
    out: Vec<Child>,
    abstracts: Vec<AbstractNumbering>,
    numberings: Vec<Numbering>,
    next_num: usize,
    base: Option<&'a Path>,
}

const MAX_W_PX: f32 = 600.0;

fn png_of(path: &Path) -> Option<(Vec<u8>, u32, u32)> {
    let img = image::open(path).ok()?;
    let (w, h) = (img.width(), img.height());
    let mut buf = std::io::Cursor::new(Vec::new());
    img.write_to(&mut buf, image::ImageFormat::Png).ok()?;
    Some((buf.into_inner(), w, h))
}

impl W<'_> {
    fn run(&self, s: &Span, quote: bool) -> Run {
        if s.brk {
            return Run::new().add_break(BreakType::TextWrapping);
        }
        if let Some(src) = &s.image {
            if let Some((png, w, h)) = docmodel::resolve(src, self.base).and_then(|p| png_of(&p)) {
                let scale = (MAX_W_PX / w as f32).min(1.0) / docmodel::pixel_scale(src);
                let (dw, dh) = ((w as f32 * scale) as u32, (h as f32 * scale) as u32);
                let pic = Pic::new_with_dimensions(png, w, h).size(dw * 9525, dh * 9525);
                return Run::new().add_image(pic);
            }
            return Run::new().add_text(format!("[{}]", s.text)).italic().color("777777");
        }
        let mut r = Run::new().add_text(s.text.clone());
        if s.bold {
            r = r.bold();
        }
        if s.italic {
            r = r.italic();
        }
        if s.strike {
            r = r.strike();
        }
        if s.underline {
            r = r.underline("single");
        }
        if s.mark {
            r = r.highlight("yellow");
        }
        if s.code {
            r = r
                .fonts(RunFonts::new().ascii("Menlo").hi_ansi("Menlo").cs("Menlo"))
                .size(19)
                .shading(Shading::new().fill("F3F4F4"));
        }
        if s.sup {
            r.run_property = r.run_property.vert_align(VertAlignType::SuperScript);
        } else if s.sub {
            r.run_property = r.run_property.vert_align(VertAlignType::SubScript);
        }
        if quote {
            r = r.color("6A737D");
        }
        r
    }

    fn para(&self, spans: &[Span], quote: bool) -> Paragraph {
        let mut p = Paragraph::new();
        for s in spans {
            let run = self.run(s, quote);
            match &s.link {
                Some(url) if s.image.is_none() => {
                    let run = run.color("4183C4").underline("single");
                    p = p.add_hyperlink(Hyperlink::new(url.clone(), HyperlinkType::External).add_run(run));
                }
                _ => p = p.add_run(run),
            }
        }
        p
    }

    /// A numbering definition for one list (bullets or numbers from `start`).
    fn new_list(&mut self, ordered: bool, start: u64) -> usize {
        let id = self.next_num;
        self.next_num += 1;
        let mut a = AbstractNumbering::new(id);
        for lvl in 0..9usize {
            let indent = Some(540 * (lvl as i32 + 1));
            let level = if ordered {
                Level::new(lvl, Start::new(start as usize), NumberFormat::new("decimal"), LevelText::new(format!("%{}.", lvl + 1)), LevelJc::new("left"))
            } else {
                let bullet = ["•", "◦", "▪"][lvl % 3];
                Level::new(lvl, Start::new(1), NumberFormat::new("bullet"), LevelText::new(bullet), LevelJc::new("left"))
            };
            a = a.add_level(level.indent(indent, Some(SpecialIndentType::Hanging(300)), None, None));
        }
        self.abstracts.push(a);
        self.numberings.push(Numbering::new(id, id));
        id
    }

    fn blocks(&mut self, blocks: &[Block], indent: i32, quote: bool, list: Option<(usize, usize)>) {
        for (k, b) in blocks.iter().enumerate() {
            // Only the first paragraph of a list item gets the bullet / number.
            let numbered = if k == 0 { list } else { None };
            self.block(b, indent, quote, numbered);
        }
    }

    fn finish(&self, mut p: Paragraph, indent: i32, quote: bool, list: Option<(usize, usize)>) -> Paragraph {
        if let Some((id, level)) = list {
            p = p.numbering(NumberingId::new(id), IndentLevel::new(level));
        } else if indent > 0 {
            p = p.indent(Some(indent), None, None, None);
        }
        if quote {
            p.property = p.property.set_border(
                ParagraphBorder::new(ParagraphBorderPosition::Left).val(BorderType::Single).size(18).space(8).color("DFE2E5"),
            );
        }
        p
    }

    fn block(&mut self, b: &Block, indent: i32, quote: bool, list: Option<(usize, usize)>) {
        match b {
            Block::Heading(h, spans) => {
                let mut p = self.para(spans, false).style(&format!("Heading{h}"));
                if *h <= 2 {
                    p.property = p.property.set_border(
                        ParagraphBorder::new(ParagraphBorderPosition::Bottom).val(BorderType::Single).size(6).space(4).color("EEEEEE"),
                    );
                }
                self.out.push(Child::P(p));
            }
            Block::Para(spans) => {
                let p = self.para(spans, quote);
                let p = self.finish(p, indent, quote, list);
                self.out.push(Child::P(p));
            }
            Block::Image { src, alt } => {
                let span = Span { image: Some(src.clone()), text: alt.clone(), ..Default::default() };
                let p = self.para(&[span], false).align(AlignmentType::Center);
                self.out.push(Child::P(self.finish(p, indent, quote, list)));
            }
            Block::Quote(inner) => self.blocks(inner, indent + 360, true, list),
            Block::List { start, items } => {
                let level = list.map(|l| l.1 + 1).unwrap_or((indent / 540).max(0) as usize).min(8);
                let id = self.new_list(start.is_some(), start.unwrap_or(1));
                for item in items {
                    let mut blocks = item.blocks.clone();
                    if let Some(done) = item.task {
                        let mark = Span { text: if done { "☑ ".into() } else { "☐ ".into() }, ..Default::default() };
                        match blocks.first_mut() {
                            Some(Block::Para(spans)) => spans.insert(0, mark),
                            _ => blocks.insert(0, Block::Para(vec![mark])),
                        }
                    }
                    if blocks.is_empty() {
                        blocks.push(Block::Para(vec![Span::default()]));
                    }
                    // Paragraphs after the first in an item line up with its text.
                    for (k, ib) in blocks.iter().enumerate() {
                        match ib {
                            Block::List { .. } => self.block(ib, indent + 540, quote, Some((id, level))),
                            _ if k == 0 => self.block(ib, indent, quote, Some((id, level))),
                            _ => self.block(ib, 540 * (level as i32 + 1), quote, None),
                        }
                    }
                }
            }
            Block::Code { text, .. } => {
                let lines: Vec<&str> = text.split('\n').collect();
                let last = lines.len().saturating_sub(1);
                for (k, line) in lines.iter().enumerate() {
                    let run = Run::new()
                        .add_text(if line.is_empty() { " ".to_string() } else { line.to_string() })
                        .fonts(RunFonts::new().ascii("Menlo").hi_ansi("Menlo").cs("Menlo"))
                        .size(19);
                    let mut p = Paragraph::new().add_run(run);
                    p.property = p.property.shading(Shading::new().fill("F6F8FA"));
                    let spacing = LineSpacing::new().before(if k == 0 { 120 } else { 0 }).after(if k == last { 120 } else { 0 });
                    p = p.line_spacing(spacing);
                    self.out.push(Child::P(self.finish(p, indent, quote, if k == 0 { list } else { None })));
                }
            }
            Block::Rule => {
                let mut p = Paragraph::new();
                p.property = p.property.set_border(
                    ParagraphBorder::new(ParagraphBorderPosition::Bottom).val(BorderType::Single).size(8).space(1).color("CCCCCC"),
                );
                self.out.push(Child::P(p));
            }
            Block::Table { aligns, head, rows } => {
                let align = |k: usize| match aligns.get(k).copied().unwrap_or(0) {
                    1 => AlignmentType::Center,
                    2 => AlignmentType::Right,
                    _ => AlignmentType::Left,
                };
                let mut trs = Vec::new();
                let mut all: Vec<(bool, &Vec<Vec<Span>>)> = vec![(true, head)];
                all.extend(rows.iter().map(|r| (false, r)));
                for (header, cells) in all {
                    if cells.is_empty() {
                        continue;
                    }
                    let tcs = cells
                        .iter()
                        .enumerate()
                        .map(|(k, spans)| {
                            let spans: Vec<Span> = spans.iter().map(|s| Span { bold: s.bold || header, ..s.clone() }).collect();
                            let mut cell = TableCell::new().add_paragraph(self.para(&spans, false).align(align(k)));
                            if header {
                                cell = cell.shading(Shading::new().fill("F6F8FA"));
                            }
                            cell
                        })
                        .collect();
                    trs.push(TableRow::new(tcs));
                }
                self.out.push(Child::T(Table::new(trs)));
                self.out.push(Child::P(Paragraph::new()));
            }
            Block::Term(spans) => {
                let spans: Vec<Span> = spans.iter().map(|s| Span { bold: true, ..s.clone() }).collect();
                let p = self.para(&spans, quote);
                self.out.push(Child::P(self.finish(p, indent, quote, list)));
            }
            Block::Definition(inner) => self.blocks(inner, indent + 540, quote, None),
        }
    }
}

/// Writes `md` as a Word document to `path`. `base` is the document's folder (for pictures).
pub fn write(md: &str, title: &str, base: Option<&Path>, path: &Path) -> Result<(), String> {
    let mut doc: Doc = docmodel::parse(md, true);
    // Mermaid diagrams go in as pictures.
    let diagrams = crate::diagram::export_dir();
    crate::diagram::into_pictures(&mut doc.blocks, &diagrams, &mut 0);
    let r = write_doc(&doc, title, base, path);
    let _ = std::fs::remove_dir_all(&diagrams);
    r
}

fn write_doc(doc: &Doc, title: &str, base: Option<&Path>, path: &Path) -> Result<(), String> {
    let mut w = W { out: Vec::new(), abstracts: Vec::new(), numberings: Vec::new(), next_num: 2, base };
    w.blocks(&doc.blocks, 0, false, None);
    if !doc.notes.is_empty() {
        w.block(&Block::Rule, 0, false, None);
        for (label, blocks) in &doc.notes {
            for (k, b) in blocks.iter().enumerate() {
                let b = match (k, b) {
                    (0, Block::Para(spans)) => {
                        let mut s = vec![Span { text: format!("{label}. "), sup: false, bold: true, ..Default::default() }];
                        s.extend(spans.iter().cloned());
                        Block::Para(s)
                    }
                    _ => b.clone(),
                };
                w.block(&b, 0, false, None);
            }
        }
    }

    let sizes = [0usize, 48, 36, 30, 26, 24, 22];
    let mut docx = Docx::new()
        .default_fonts(RunFonts::new().ascii("Helvetica Neue").hi_ansi("Helvetica Neue").cs("Arial"))
        .default_size(22);
    for h in 1..=6 {
        let style = Style::new(format!("Heading{h}"), StyleType::Paragraph)
            .name(format!("heading {h}"))
            .based_on("Normal")
            .next("Normal")
            .size(sizes[h])
            .color(if h == 6 { "777777" } else { "222222" })
            .bold();
        docx = docx.add_style(style);
    }
    for a in w.abstracts {
        docx = docx.add_abstract_numbering(a);
    }
    for n in w.numberings {
        docx = docx.add_numbering(n);
    }
    for c in w.out {
        docx = match c {
            Child::P(p) => docx.add_paragraph(p),
            Child::T(t) => docx.add_table(t),
        };
    }
    let _ = title;
    // Built in memory first: a file that's already there stays until this one is complete.
    let mut out = std::io::Cursor::new(Vec::new());
    docx.build().pack(&mut out).map_err(|e| e.to_string())?;
    crate::safe_write::write(path, out.into_inner()).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    #[test]
    fn writes_a_word_file() {
        use std::io::Read;

        let md = "# Title\n\nSome **bold**, *it*, ==mark==, H~2~O and a [link](https://a.b).\n\n- one\n  - nested\n- [x] task\n\n1. first\n2. second\n\n> quote\n\n```rust\nfn x() {}\n```\n\n| a | b |\n|:-:|--:|\n| 1 | 2 |\n\n---\n\nTerm\n: Def\n\nNote[^1].\n\n[^1]: Footnote.\n";
        let dir = std::env::temp_dir().join("markcraft-docx-test");
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("out.docx");
        super::write(md, "t", None, &path).expect("writes");
        let bytes = std::fs::read(&path).unwrap();
        assert!(bytes.starts_with(b"PK"), "a .docx is a zip file");
        assert!(bytes.len() > 2000);
        let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes)).expect("valid DOCX archive");
        let mut document = String::new();
        archive.by_name("word/document.xml").expect("document XML")
            .read_to_string(&mut document).expect("read document XML");
        assert!(document.contains("Title"));
        assert!(document.contains("Footnote"));
    }
}
