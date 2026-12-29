//! "Export as PDF": lays the document out on Letter-size pages with headings,
//! lists, tables, quotes, code boxes, pictures and footnotes.

use crate::docmodel::{self, Block, Doc, Span};
use genpdf::elements::{Break, Image, LinearLayout, OrderedList, Paragraph, TableLayout, UnorderedList};
use genpdf::error::Error;
use genpdf::fonts::{FontData, FontFamily};
use genpdf::render::Area;
use genpdf::style::{Color, Style};
use genpdf::{Alignment, Context, Element, Margins, Position, RenderResult, Size};
use std::path::Path;

const GREY_LINE: Color = Color::Rgb(210, 210, 210);
const QUOTE_BAR: Color = Color::Rgb(223, 226, 229);
const MUTED: Color = Color::Rgb(110, 110, 110);
const LINK: Color = Color::Rgb(65, 131, 196);
const CODE: Color = Color::Rgb(60, 60, 60);

/// Loads a font family from the first set of files that exists.
/// With `builtin`, the PDF uses its standard fonts (Helvetica / Courier) and the
/// files only give measurements, which keeps the file small.
fn family(sets: &[[&str; 4]], builtin: Option<[printpdf::BuiltinFont; 4]>) -> Option<FontFamily<FontData>> {
    for set in sets {
        let data: Vec<Option<Vec<u8>>> = set.iter().map(|p| std::fs::read(p).ok()).collect();
        if data.iter().all(Option::is_some) {
            let mut fonts = data.into_iter().enumerate().map(|(k, d)| FontData::new(d.unwrap(), builtin.map(|b| b[k])));
            let (Some(Ok(regular)), Some(Ok(bold)), Some(Ok(italic)), Some(Ok(bold_italic))) =
                (fonts.next(), fonts.next(), fonts.next(), fonts.next())
            else {
                continue;
            };
            return Some(FontFamily { regular, bold, italic, bold_italic });
        }
    }
    None
}

fn body_fonts(builtin: bool) -> Option<FontFamily<FontData>> {
    use printpdf::BuiltinFont::*;
    let b = builtin.then_some([Helvetica, HelveticaBold, HelveticaOblique, HelveticaBoldOblique]);
    family(&[
        [
            "/System/Library/Fonts/Supplemental/Arial.ttf",
            "/System/Library/Fonts/Supplemental/Arial Bold.ttf",
            "/System/Library/Fonts/Supplemental/Arial Italic.ttf",
            "/System/Library/Fonts/Supplemental/Arial Bold Italic.ttf",
        ],
        [
            "C:\\Windows\\Fonts\\arial.ttf",
            "C:\\Windows\\Fonts\\arialbd.ttf",
            "C:\\Windows\\Fonts\\ariali.ttf",
            "C:\\Windows\\Fonts\\arialbi.ttf",
        ],
        [
            "/usr/share/fonts/truetype/liberation/LiberationSans-Regular.ttf",
            "/usr/share/fonts/truetype/liberation/LiberationSans-Bold.ttf",
            "/usr/share/fonts/truetype/liberation/LiberationSans-Italic.ttf",
            "/usr/share/fonts/truetype/liberation/LiberationSans-BoldItalic.ttf",
        ],
    ], b)
}

fn mono_fonts(builtin: bool) -> Option<FontFamily<FontData>> {
    use printpdf::BuiltinFont::*;
    let b = builtin.then_some([Courier, CourierBold, CourierOblique, CourierBoldOblique]);
    family(&[
        [
            "/System/Library/Fonts/Supplemental/Courier New.ttf",
            "/System/Library/Fonts/Supplemental/Courier New Bold.ttf",
            "/System/Library/Fonts/Supplemental/Courier New Italic.ttf",
            "/System/Library/Fonts/Supplemental/Courier New Bold Italic.ttf",
        ],
        [
            "C:\\Windows\\Fonts\\cour.ttf",
            "C:\\Windows\\Fonts\\courbd.ttf",
            "C:\\Windows\\Fonts\\couri.ttf",
            "C:\\Windows\\Fonts\\courbi.ttf",
        ],
        [
            "/usr/share/fonts/truetype/liberation/LiberationMono-Regular.ttf",
            "/usr/share/fonts/truetype/liberation/LiberationMono-Bold.ttf",
            "/usr/share/fonts/truetype/liberation/LiberationMono-Italic.ttf",
            "/usr/share/fonts/truetype/liberation/LiberationMono-BoldItalic.ttf",
        ],
    ], b)
}

/// A thin line across the page (rules, heading underlines).
struct HRule {
    gap: f64,
}

impl Element for HRule {
    fn render(&mut self, _: &Context, area: Area<'_>, _: Style) -> Result<RenderResult, Error> {
        let w = area.size().width;
        area.draw_line(vec![Position::new(0.0, self.gap), Position::new(w, self.gap)], Style::new().with_color(GREY_LINE));
        let mut r = RenderResult::default();
        r.size = Size::new(w, self.gap * 2.0);
        Ok(r)
    }
}

/// A grey bar down the left of a quote.
struct QuoteBar {
    inner: LinearLayout,
}

impl Element for QuoteBar {
    fn render(&mut self, ctx: &Context, area: Area<'_>, style: Style) -> Result<RenderResult, Error> {
        let mut inner = area.clone();
        inner.add_margins(Margins::trbl(0.0, 0.0, 0.0, 6.0));
        let r = self.inner.render(ctx, inner, style.and(Style::new().with_color(MUTED)))?;
        let h = r.size.height;
        area.draw_line(vec![Position::new(1.5, 0.0), Position::new(1.5, h)], Style::new().with_color(QUOTE_BAR));
        area.draw_line(vec![Position::new(2.0, 0.0), Position::new(2.0, h)], Style::new().with_color(QUOTE_BAR));
        let mut out = RenderResult::default();
        out.size = Size::new(area.size().width, h);
        out.has_more = r.has_more;
        Ok(out)
    }
}

/// A light box around a code block.
struct CodeBox {
    inner: LinearLayout,
}

impl Element for CodeBox {
    fn render(&mut self, ctx: &Context, area: Area<'_>, style: Style) -> Result<RenderResult, Error> {
        let mut inner = area.clone();
        inner.add_margins(Margins::all(2.5));
        let r = self.inner.render(ctx, inner, style)?;
        let w = area.size().width;
        let h = r.size.height + genpdf::Mm::from(5.0);
        let pts = vec![
            Position::new(0.0, 0.0),
            Position::new(w, 0.0),
            Position::new(w, h),
            Position::new(0.0, h),
            Position::new(0.0, 0.0),
        ];
        area.draw_line(pts, Style::new().with_color(GREY_LINE));
        let mut out = RenderResult::default();
        out.size = Size::new(w, h);
        out.has_more = r.has_more;
        Ok(out)
    }
}

struct P<'a> {
    mono: genpdf::fonts::FontFamily<genpdf::fonts::Font>,
    base: Option<&'a Path>,
}

impl P<'_> {
    fn style(&self, s: &Span, base: Style) -> Style {
        let mut st = base;
        if s.bold {
            st = st.bold();
        }
        if s.italic {
            st = st.italic();
        }
        if s.code {
            st = st.with_font_family(self.mono).with_color(CODE);
        }
        if s.link.is_some() {
            st = st.with_color(LINK);
        }
        if s.sup || s.sub {
            st = st.with_font_size(8);
        }
        st
    }

    /// Paragraph(s) for some spans; line breaks start a new line.
    fn paras(&self, spans: &[Span], base: Style, align: Alignment) -> LinearLayout {
        let mut out = LinearLayout::vertical();
        let mut p = Paragraph::new("").aligned(align);
        let mut empty = true;
        for s in spans {
            if s.brk {
                out.push(p);
                p = Paragraph::new("").aligned(align);
                empty = true;
                continue;
            }
            if let Some(src) = &s.image {
                // The PDF library can't put pictures inside a line: an equation shows its TeX.
                if docmodel::is_math_picture(src) {
                    p.push_styled(s.text.clone(), base.italic());
                    empty = false;
                    continue;
                }
                p.push_styled(format!("[{}]", s.text), base.with_color(MUTED).italic());
                empty = false;
                continue;
            }
            let text = s.text.clone();
            if !text.is_empty() {
                p.push_styled(text, self.style(s, base));
                empty = false;
            }
        }
        if !empty {
            out.push(p);
        }
        out
    }

    fn picture(&self, src: &str, alt: &str) -> LinearLayout {
        let mut out = LinearLayout::vertical();
        if let Some(path) = docmodel::resolve(src, self.base) {
            // The PDF library can't take see-through pictures: flatten onto white.
            let flat = image::open(&path).ok().and_then(|img| {
                // Print size is plenty: at most 1200 pixels wide.
                let img = if img.width() > 1200 { img.resize(1200, u32::MAX, image::imageops::FilterType::Triangle) } else { img };
                let rgba = img.to_rgba8();
                let mut rgb = image::RgbImage::new(rgba.width(), rgba.height());
                for (x, y, p) in rgba.enumerate_pixels() {
                    let a = p[3] as u32;
                    let mix = |c: u8| ((c as u32 * a + 255 * (255 - a)) / 255) as u8;
                    rgb.put_pixel(x, y, image::Rgb([mix(p[0]), mix(p[1]), mix(p[2])]));
                }
                let mut buf = std::io::Cursor::new(Vec::new());
                image::DynamicImage::ImageRgb8(rgb).write_to(&mut buf, image::ImageFormat::Png).ok()?;
                buf.set_position(0);
                Image::from_reader(buf).ok()
            });
            if let (Some(img), Ok((w, _))) = (flat, image::image_dimensions(&path)) {
                // Show at screen size (96 dpi), shrunk to fit the page width.
                let dpi = (w as f64 * 25.4 / 170.0).max(96.0 * docmodel::pixel_scale(src) as f64);
                out.push(img.with_dpi(dpi).with_alignment(Alignment::Center));
                return out;
            }
        }
        out.push(Paragraph::new("").styled_string(format!("[{alt}]"), Style::new().with_color(MUTED).italic()));
        out
    }

    fn blocks(&self, blocks: &[Block], base: Style) -> LinearLayout {
        let mut out = LinearLayout::vertical();
        for (k, b) in blocks.iter().enumerate() {
            if k > 0 {
                out.push(Break::new(0.6));
            }
            self.block(&mut out, b, base);
        }
        out
    }

    fn block(&self, out: &mut LinearLayout, b: &Block, base: Style) {
        match b {
            Block::Heading(h, spans) => {
                let size = [22u8, 18, 15, 13, 12, 11][(*h as usize).clamp(1, 6) - 1];
                // Wrapped heading lines get a little air: the font's own line
                // height × HEADING_LINE_SPACING (they were set solid).
                let st = base
                    .bold()
                    .with_font_size(size)
                    .with_line_spacing(HEADING_LINE_SPACING)
                    .with_color(if *h == 6 { MUTED } else { Color::Rgb(34, 34, 34) });
                out.push(Break::new(0.4));
                // The paragraph takes its line height from the style it's
                // given, not its words: give it the heading's (otherwise
                // wrapped heading lines were spaced like 11 pt body text).
                out.push(self.paras(spans, st, Alignment::Left).styled(st));
                if *h <= 2 {
                    out.push(HRule { gap: 1.5 });
                }
            }
            Block::Para(spans) => out.push(self.paras(spans, base, Alignment::Left)),
            Block::Image { src, alt } => out.push(self.picture(src, alt)),
            Block::Quote(inner) => out.push(QuoteBar { inner: self.blocks(inner, base) }),
            Block::List { start, items } => {
                let item_layout = |item: &docmodel::Item| {
                    let mut blocks = item.blocks.clone();
                    if let Some(done) = item.task {
                        let mark = Span { text: if done { "[x] ".into() } else { "[ ] ".into() }, ..Default::default() };
                        match blocks.first_mut() {
                            Some(Block::Para(spans)) => spans.insert(0, mark),
                            _ => blocks.insert(0, Block::Para(vec![mark])),
                        }
                    }
                    self.blocks(&blocks, base)
                };
                match start {
                    Some(n) => {
                        let mut l = OrderedList::with_start(*n as usize);
                        for item in items {
                            l.push(item_layout(item));
                        }
                        out.push(l);
                    }
                    None => {
                        let mut l = UnorderedList::new();
                        for item in items {
                            l.push(item_layout(item));
                        }
                        out.push(l);
                    }
                }
            }
            Block::Code { text, .. } => {
                let mut lines = LinearLayout::vertical();
                let st = base.with_font_family(self.mono).with_font_size(9).with_color(CODE);
                // Fixed lines keep the indentation; long ones wrap at the box edge.
                const COLS: usize = 86;
                for line in text.split('\n') {
                    let chars: Vec<char> = line.replace('\t', "    ").chars().collect();
                    if chars.is_empty() {
                        lines.push(genpdf::elements::Text::new(genpdf::style::StyledString::new(" ", st)));
                        continue;
                    }
                    for chunk in chars.chunks(COLS) {
                        let t: String = chunk.iter().collect();
                        lines.push(genpdf::elements::Text::new(genpdf::style::StyledString::new(t, st)));
                    }
                }
                out.push(CodeBox { inner: lines });
            }
            Block::Rule => out.push(HRule { gap: 3.0 }),
            Block::Table { aligns, head, rows } => {
                let n = head.len().max(rows.iter().map(Vec::len).max().unwrap_or(0)).max(1);
                let mut table = TableLayout::new(vec![1; n]);
                table.set_cell_decorator(genpdf::elements::FrameCellDecorator::new(true, true, false));
                let mut all: Vec<(bool, &Vec<Vec<Span>>)> = vec![(true, head)];
                all.extend(rows.iter().map(|r| (false, r)));
                for (header, cells) in all {
                    if cells.is_empty() {
                        continue;
                    }
                    let mut row = table.row();
                    for k in 0..n {
                        let spans = cells.get(k).cloned().unwrap_or_default();
                        let align = match aligns.get(k).copied().unwrap_or(0) {
                            1 => Alignment::Center,
                            2 => Alignment::Right,
                            _ => Alignment::Left,
                        };
                        let st = if header { base.bold() } else { base };
                        row.push_element(self.paras(&spans, st, align).padded(Margins::all(1.5)));
                    }
                    let _ = row.push();
                }
                out.push(table);
            }
            Block::Term(spans) => out.push(self.paras(spans, base.bold(), Alignment::Left)),
            Block::Definition(inner) => out.push(self.blocks(inner, base).padded(Margins::trbl(0.0, 0.0, 0.0, 8.0))),
        }
    }
}

/// Line spacing of headings in PDFs and print: the font's own line height
/// (about 1.15 × its size in Helvetica/Arial) × this, so about 1.3 × the size
/// (person's request: "a touch more space between wrapped lines of headers";
/// Typora's github theme sets h1 1.2, h2 1.225, h3 1.43, h4 1.4).
const HEADING_LINE_SPACING: f64 = 1.15;

/// A page: paper size and margins, in millimetres.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Page {
    pub width: f64,
    pub height: f64,
    pub top: f64,
    pub right: f64,
    pub bottom: f64,
    pub left: f64,
}

impl Page {
    /// Export as PDF: US Letter with 20 mm margins.
    pub const EXPORT: Page = Page { width: 215.9, height: 279.4, top: 20.0, right: 20.0, bottom: 20.0, left: 20.0 };

    /// Printing, with Typora's default print margins (`+[TyExport marginFor:in:]`
    /// at 0x10002e138, when `paper.margin` isn't "custom"):
    /// `paper.marginLeft` and `paper.marginRight` 36 pt (NSNumber at
    /// 0x1000e1170), top and bottom 45.33 pt = 16 mm (NSNumber at 0x1000e1180),
    /// on the paper the print settings name. Points become millimetres with
    /// Typora's ratio, 595 pt = 210 mm (doubles at 0x1000a0970).
    pub fn for_print(width_mm: f64, height_mm: f64) -> Page {
        let mm = |pt: f64| pt * 210.0 / 595.0;
        let side = mm(36.0);
        let top = mm(45.333_333_333_333_336);
        Page { width: width_mm, height: height_mm, top, right: side, bottom: top, left: side }
    }
}

/// Writes `md` as a PDF to `path`. `base` is the document's folder (for pictures).
pub fn write(md: &str, title: &str, base: Option<&Path>, path: &Path) -> Result<(), String> {
    write_page(md, title, base, path, Page::EXPORT)
}

/// Like [`write`], on a given page.
pub fn write_page(md: &str, title: &str, base: Option<&Path>, path: &Path, page: Page) -> Result<(), String> {
    // Standard PDF fonts keep files small; text outside Western European
    // characters needs the real fonts embedded instead.
    let mut out = Vec::new();
    match render_page(md, title, base, true, &mut out, page) {
        Ok(()) => {}
        Err(e) => {
            if std::env::var_os("MW_DEBUG").is_some() {
                eprintln!("standard fonts not usable: {e}");
            }
            out.clear();
            render_page(md, title, base, false, &mut out, page)?;
        }
    }
    crate::safe_write::write(path, out).map_err(|e| e.to_string())
}

#[cfg(test)]
fn render(md: &str, title: &str, base: Option<&Path>, builtin: bool, out: &mut Vec<u8>) -> Result<(), String> {
    render_page(md, title, base, builtin, out, Page::EXPORT)
}

fn render_page(md: &str, title: &str, base: Option<&Path>, builtin: bool, out: &mut Vec<u8>, page: Page) -> Result<(), String> {
    let body = body_fonts(builtin).ok_or("Couldn't find the Arial font needed for PDF export.")?;
    let mono = mono_fonts(builtin).ok_or("Couldn't find the Courier New font needed for PDF export.")?;
    let mut doc: Doc = docmodel::parse(md, false);
    // Mermaid diagrams go in as pictures.
    let diagrams = crate::diagram::export_dir();
    crate::diagram::into_pictures(&mut doc.blocks, &diagrams, &mut 0);
    let r = render_doc(&doc, title, base, body, mono, out, page);
    let _ = std::fs::remove_dir_all(&diagrams);
    r
}

fn render_doc(
    doc: &Doc,
    title: &str,
    base: Option<&Path>,
    body: genpdf::fonts::FontFamily<genpdf::fonts::FontData>,
    mono: genpdf::fonts::FontFamily<genpdf::fonts::FontData>,
    out: &mut Vec<u8>,
    page: Page,
) -> Result<(), String> {
    let mut pdf = genpdf::Document::new(body);
    let mono = pdf.add_font_family(mono);
    pdf.set_title(title);
    pdf.set_minimal_conformance();
    pdf.set_paper_size(Size::new(page.width, page.height));
    pdf.set_font_size(11);
    pdf.set_line_spacing(1.35);
    let mut deco = genpdf::SimplePageDecorator::new();
    deco.set_margins(genpdf::Margins::trbl(page.top, page.right, page.bottom, page.left));
    pdf.set_page_decorator(deco);

    let p = P { mono, base };
    pdf.push(p.blocks(&doc.blocks, Style::new()));
    if !doc.notes.is_empty() {
        pdf.push(Break::new(1.0));
        pdf.push(HRule { gap: 2.0 });
        for (label, blocks) in &doc.notes {
            let mut blocks = blocks.clone();
            let mark = Span { text: format!("{label}. "), bold: true, ..Default::default() };
            match blocks.first_mut() {
                Some(Block::Para(spans)) => spans.insert(0, mark),
                _ => blocks.insert(0, Block::Para(vec![mark])),
            }
            pdf.push(p.blocks(&blocks, Style::new().with_font_size(9).with_color(MUTED)));
        }
    }
    pdf.render(out).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    #[test]
    fn print_page_uses_typoras_default_margins() {
        let p = super::Page::for_print(210.0, 297.0);
        assert!((p.left - 12.705).abs() < 0.01 && (p.right - p.left).abs() < 1e-9, "36 pt at the sides");
        assert!((p.top - 16.0).abs() < 0.01 && (p.bottom - 16.0).abs() < 0.01, "16 mm above and below");
    }

    #[test]
    fn builtin_font_text_uses_single_byte_winansi() {
        let mut bytes = Vec::new();
        super::render("Café €", "test", None, true, &mut bytes).expect("renders");
        let pdf = lopdf::Document::load_mem(&bytes).expect("valid PDF");
        let page = *pdf.get_pages().values().next().expect("page");
        let content = pdf.get_page_content(page).expect("page content");
        let content = lopdf::content::Content::decode(&content).expect("valid content");
        let text: Vec<u8> = content.operations.iter()
            .filter(|op| op.operator == "Tj")
            .flat_map(|op| op.operands.iter().filter_map(|operand| operand.as_str().ok()))
            .flatten()
            .copied()
            .collect();
        assert!(text.windows(6).any(|window| window == b"Caf\xe9 \x80"));
    }

    #[test]
    fn unsupported_builtin_text_falls_back_to_embedded_fonts() {
        let mut bytes = Vec::new();
        assert!(super::render("Привет", "test", None, true, &mut bytes).is_err());
        bytes.clear();
        super::render("Привет", "test", None, false, &mut bytes).expect("renders with embedded fonts");
        let pdf = lopdf::Document::load_mem(&bytes).expect("valid PDF");
        assert!(pdf.objects.values().any(|object| {
            object.as_dict().ok().is_some_and(|dict| dict.get(b"FontFile2").is_ok())
        }));
        assert!(pdf.extract_text(&[1]).expect("extract text").contains("Привет"));
    }

    #[test]
    fn pdf_keeps_embedded_images() {
        let mut bytes = Vec::new();
        let base = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        super::render("![icon](assets/icon.png)", "test", Some(base), true, &mut bytes).expect("renders");
        let pdf = lopdf::Document::load_mem(&bytes).expect("valid PDF");
        assert!(pdf.objects.values().any(|object| {
            object.as_stream().ok().is_some_and(|stream| {
                stream.dict.get(b"Subtype").and_then(|subtype| subtype.as_name())
                    .is_ok_and(|name| name == b"Image")
            })
        }));
    }

    #[test]
    fn writes_a_pdf_file() {
        let md = "# Title\n\nSome **bold**, *it*, `code`, ==mark==, H~2~O and a [link](https://a.b).\n\n- one\n  - nested\n- [x] task\n\n1. first\n2. second\n\n> quote\n\n```rust\nfn x() {\n    1\n}\n```\n\n| a | b |\n|:-:|--:|\n| 1 | 2 |\n\n---\n\nTerm\n: Def\n\nNote[^1].\n\n[^1]: Footnote.\n";
        let dir = std::env::temp_dir().join("markcraft-pdf-test");
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("out.pdf");
        super::write(md, "t", None, &path).expect("writes");
        let bytes = std::fs::read(&path).unwrap();
        assert!(bytes.starts_with(b"%PDF"));
    }

    /// Exports PDF and Word over files that are there, where the saving fails
    /// only once it has begun. (A read-only file would prove nothing: that
    /// fails before anything is changed, however the export is written.)
    #[test]
    fn a_failed_export_leaves_the_old_file() {
        use std::path::{Path, PathBuf};
        type Export = fn(&str, &str, Option<&Path>, &Path) -> Result<(), String>;
        const EXPORTS: [(&str, Export); 2] = [("old.pdf", super::write), ("old.docx", crate::docx_export::write)];
        const OLD: &[u8] = b"the export from last week";
        let md: String = (0..2000).map(|i| format!("Paragraph {i}, about {}.\n\n", i * 7919 % 10_007)).collect();
        let names = |dir: &Path| {
            let mut n: Vec<_> = std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
            n.sort();
            n
        };

        // Mac and Linux: a process of its own that can't write files over 4 KB,
        // which is like a disk that fills up.
        #[cfg(unix)]
        const CHILD: &str = "MARKCRAFT_TEST_FAILED_EXPORT";
        #[cfg(unix)]
        if let Some(dir) = std::env::var_os(CHILD).map(PathBuf::from) {
            assert!(std::fs::write(dir.join("too-long"), [b'x'; 10_000]).is_err(), "the limit works");
            std::fs::remove_file(dir.join("too-long")).unwrap();
            for (name, export) in EXPORTS {
                assert!(export(&md, "t", None, &dir.join(name)).is_err(), "{name}");
            }
            return;
        }

        let dir: PathBuf = std::env::temp_dir().join(format!("markcraft-failed-export-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        for (name, export) in EXPORTS {
            // Without the obstacle it works, and is too long for the limit.
            let p = dir.join(name);
            export(&md, "t", None, &p).unwrap();
            assert!(std::fs::metadata(&p).unwrap().len() > 8192, "{name}");
            std::fs::write(&p, OLD).unwrap();
        }

        #[cfg(unix)]
        {
            let out = std::process::Command::new("/bin/sh")
                .args(["-c", "trap '' XFSZ; ulimit -f 8; exec \"$0\" --exact pdf_export::tests::a_failed_export_leaves_the_old_file"])
                .arg(std::env::current_exe().unwrap())
                .env(CHILD, &dir)
                .output()
                .unwrap();
            let said = String::from_utf8_lossy(&out.stdout);
            assert!(out.status.success() && said.contains("1 passed"), "{said}{}", String::from_utf8_lossy(&out.stderr));
        }
        // Windows: another program has the file open and its contents locked. It
        // can be opened for writing, but not written to or replaced.
        #[cfg(windows)]
        for (name, export) in EXPORTS {
            use std::io::Write;
            use std::os::windows::fs::OpenOptionsExt;
            const SHARE_READ_AND_WRITE: u32 = 3;
            let p = dir.join(name);
            let open = || std::fs::OpenOptions::new().read(true).write(true).share_mode(SHARE_READ_AND_WRITE).open(&p).unwrap();
            let holder = open();
            holder.lock().unwrap();
            assert!(open().write_all(b"x").is_err(), "the lock works");
            assert!(export(&md, "t", None, &p).is_err(), "{name}");
            holder.unlock().unwrap();
        }

        for (name, _) in EXPORTS {
            assert_eq!(std::fs::read(dir.join(name)).unwrap(), OLD, "{name}");
        }
        assert_eq!(names(&dir), ["old.docx", "old.pdf"], "no temporary file is left");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
