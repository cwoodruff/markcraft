//! More export formats, matching Typora's File ▸ Export list: EPUB, LaTeX,
//! RTF and Image (the whole document as one tall PNG, laid out like the
//! formatted view).

use crate::docmodel::{self, Block, Span};
use image::RgbaImage;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;

// ─────────────────────────────── shared helpers ───────────────────────────────

fn encode_png(img: &RgbaImage) -> Result<Vec<u8>, String> {
    let mut buf = std::io::Cursor::new(Vec::new());
    img.write_to(&mut buf, image::ImageFormat::Png).map_err(|e| e.to_string())?;
    Ok(buf.into_inner())
}

/// One Mermaid diagram drawn as a picture (at 2x), or `None` if it can't be drawn.
fn mermaid_picture(src: &str) -> Option<RgbaImage> {
    let s = crate::diagram::with_typora_settings(src, false);
    let p = std::panic::catch_unwind(move || crate::diagram::draw(&s)).ok()?.ok()?;
    RgbaImage::from_raw(p.px[0] as u32, p.px[1] as u32, p.rgba)
}

fn fnv(data: &[u8], seed: u64) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325u64 ^ seed.wrapping_mul(0x9e37_79b9_7f4a_7c15);
    for b in data {
        h ^= *b as u64;
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

/// A stable `urn:uuid:` made from a hash of the text.
fn uuid_of(text: &str) -> String {
    let mut b = [0u8; 16];
    b[..8].copy_from_slice(&fnv(text.as_bytes(), 1).to_be_bytes());
    b[8..].copy_from_slice(&fnv(text.as_bytes(), 2).to_be_bytes());
    b[6] = (b[6] & 0x0f) | 0x80; // version 8 (custom, hash based)
    b[8] = (b[8] & 0x3f) | 0x80; // RFC 4122 variant
    let h: String = b.iter().map(|x| format!("{x:02x}")).collect();
    format!("urn:uuid:{}-{}-{}-{}-{}", &h[0..8], &h[8..12], &h[12..16], &h[16..20], &h[20..32])
}

/// The current time as `YYYY-MM-DDThh:mm:ssZ`.
fn utc_now() -> String {
    let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0) as i64;
    let (days, rem) = (secs.div_euclid(86_400), secs.rem_euclid(86_400));
    // Days to civil date (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + if m <= 2 { 1 } else { 0 };
    format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z", rem / 3600, rem % 3600 / 60, rem % 60)
}

fn xml_esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

// ─────────────────────────────────── EPUB ───────────────────────────────────

struct Asset {
    href: String,
    media: &'static str,
    bytes: Vec<u8>,
}

enum ImgFix {
    Src(String),
    Link(String),
    Missing,
}

/// Swaps each ```mermaid block for a picture reference (`markcraft-diagram:N`),
/// following the HTML export's own fence rules. Returns the new text and the PNGs.
fn mermaid_as_images(md: &str) -> (String, Vec<Vec<u8>>) {
    let fence = |l: &str| {
        let t = l.trim_start();
        t.starts_with("```") || t.starts_with("~~~")
    };
    let lines: Vec<&str> = md.lines().collect();
    let mut out = String::new();
    let mut pngs = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        if !fence(lines[i]) {
            out += lines[i];
            out.push('\n');
            i += 1;
            continue;
        }
        let lang = lines[i].trim_start().trim_start_matches(['`', '~']).split_whitespace().next().unwrap_or("");
        let mut j = i + 1;
        while j < lines.len() && !fence(lines[j]) {
            j += 1;
        }
        if crate::diagram::is_mermaid(lang) {
            let src = lines[i + 1..j.min(lines.len())].join("\n");
            if let Some(png) = mermaid_picture(&src).and_then(|p| encode_png(&p).ok()) {
                out += &format!("\n![Diagram](markcraft-diagram:{})\n\n", pngs.len());
                pngs.push(png);
                i = j + 1;
                continue;
            }
        }
        for l in &lines[i..=j.min(lines.len() - 1)] {
            out += l;
            out.push('\n');
        }
        i = j + 1;
    }
    (out, pngs)
}

/// The document as an EPUB 3 book: one XHTML page (from the HTML export), a
/// table of contents from its headings, a stylesheet, and its pictures.
pub fn to_epub(md: &str, title: &str, base_dir: Option<&Path>) -> Result<Vec<u8>, String> {
    let title = if title.trim().is_empty() { "Untitled" } else { title.trim() };
    let mut assets: Vec<Asset> = Vec::new();
    // Mermaid diagrams go in as PNG pictures (e-readers rarely draw SVG with HTML labels).
    let (md2, diagrams) = mermaid_as_images(md);
    let n_diagrams = diagrams.len();
    for (k, png) in diagrams.into_iter().enumerate() {
        assets.push(Asset { href: format!("images/diagram-{k}.png"), media: "image/png", bytes: png });
    }
    let page = crate::export::to_html(&md2, title);
    let start = page.find("<body>").map(|k| k + "<body>".len()).unwrap_or(0);
    let end = page.rfind("</body>").unwrap_or(page.len()).max(start);

    let mut copied: Vec<(PathBuf, String)> = Vec::new();
    let mut on_img = |src: &str| -> ImgFix {
        if let Some(n) = src.strip_prefix("markcraft-diagram:") {
            return match n.parse::<usize>() {
                Ok(k) if k < n_diagrams => ImgFix::Src(format!("images/diagram-{k}.png")),
                _ => ImgFix::Missing,
            };
        }
        if src.starts_with("data:image/") {
            return ImgFix::Src(src.to_string());
        }
        if src.contains("://") && !src.starts_with("file://") {
            // EPUB books can't show pictures from the web.
            return ImgFix::Link(src.to_string());
        }
        let Some(path) = docmodel::resolve(src, base_dir) else { return ImgFix::Missing };
        if let Some((_, href)) = copied.iter().find(|(p, _)| *p == path) {
            return ImgFix::Src(href.clone());
        }
        let Ok(bytes) = std::fs::read(&path) else { return ImgFix::Missing };
        let ext = path.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
        let (ext, media, bytes) = match ext.as_str() {
            "png" => ("png", "image/png", bytes),
            "jpg" | "jpeg" => ("jpg", "image/jpeg", bytes),
            "gif" => ("gif", "image/gif", bytes),
            "svg" => ("svg", "image/svg+xml", bytes),
            "webp" => ("webp", "image/webp", bytes),
            _ => match image::load_from_memory(&bytes).ok().and_then(|i| encode_png(&i.to_rgba8()).ok()) {
                Some(png) => ("png", "image/png", png),
                None => return ImgFix::Missing,
            },
        };
        let href = format!("images/img-{}.{ext}", copied.len());
        copied.push((path, href.clone()));
        assets.push(Asset { href: href.clone(), media, bytes });
        ImgFix::Src(href)
    };
    let (body, heads) = to_xhtml(&page[start..end], &mut on_img);
    let t = xml_esc(title);

    let content = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE html>\n<html xmlns=\"http://www.w3.org/1999/xhtml\" xmlns:epub=\"http://www.idpf.org/2007/ops\" lang=\"en\" xml:lang=\"en\">\n<head>\n<meta charset=\"utf-8\"/>\n<title>{t}</title>\n<link rel=\"stylesheet\" type=\"text/css\" href=\"style.css\"/>\n</head>\n<body>\n{body}\n</body>\n</html>\n"
    );

    let mut toc = String::new();
    if heads.is_empty() {
        toc += &format!("<ol>\n<li><a href=\"content.xhtml\">{t}</a></li>\n</ol>\n");
    } else {
        nav_list(&heads, &mut toc);
    }
    let nav = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE html>\n<html xmlns=\"http://www.w3.org/1999/xhtml\" xmlns:epub=\"http://www.idpf.org/2007/ops\" lang=\"en\" xml:lang=\"en\">\n<head>\n<meta charset=\"utf-8\"/>\n<title>{t}</title>\n<link rel=\"stylesheet\" type=\"text/css\" href=\"style.css\"/>\n</head>\n<body>\n<nav epub:type=\"toc\" id=\"toc\">\n<h1>Contents</h1>\n{toc}</nav>\n</body>\n</html>\n"
    );

    let mut manifest = String::from(
        "    <item id=\"nav\" href=\"nav.xhtml\" media-type=\"application/xhtml+xml\" properties=\"nav\"/>\n    <item id=\"css\" href=\"style.css\" media-type=\"text/css\"/>\n",
    );
    let svg = if content.contains("<svg") { " properties=\"svg\"" } else { "" };
    manifest += &format!("    <item id=\"content\" href=\"content.xhtml\" media-type=\"application/xhtml+xml\"{svg}/>\n");
    for (k, a) in assets.iter().enumerate() {
        manifest += &format!("    <item id=\"img{k}\" href=\"{}\" media-type=\"{}\"/>\n", xml_esc(&a.href), a.media);
    }
    let opf = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<package xmlns=\"http://www.idpf.org/2007/opf\" version=\"3.0\" unique-identifier=\"bookid\" xml:lang=\"en\">\n  <metadata xmlns:dc=\"http://purl.org/dc/elements/1.1/\">\n    <dc:identifier id=\"bookid\">{}</dc:identifier>\n    <dc:title>{t}</dc:title>\n    <dc:language>en</dc:language>\n    <meta property=\"dcterms:modified\">{}</meta>\n  </metadata>\n  <manifest>\n{manifest}  </manifest>\n  <spine>\n    <itemref idref=\"content\"/>\n  </spine>\n</package>\n",
        uuid_of(md),
        utc_now()
    );
    let container = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<container version=\"1.0\" xmlns=\"urn:oasis:names:tc:opendocument:xmlns:container\">\n  <rootfiles>\n    <rootfile full-path=\"OEBPS/content.opf\" media-type=\"application/oebps-package+xml\"/>\n  </rootfiles>\n</container>\n";

    use zip::CompressionMethod::{Deflated, Stored};
    use zip::write::SimpleFileOptions;
    let err = |e: zip::result::ZipError| e.to_string();
    let ioerr = |e: std::io::Error| e.to_string();
    let stored = SimpleFileOptions::default().compression_method(Stored);
    let deflated = SimpleFileOptions::default().compression_method(Deflated);
    let mut z = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    // The mimetype must come first and be stored uncompressed.
    z.start_file("mimetype", stored).map_err(err)?;
    z.write_all(b"application/epub+zip").map_err(ioerr)?;
    for (name, data) in [
        ("META-INF/container.xml", container.as_bytes()),
        ("OEBPS/content.opf", opf.as_bytes()),
        ("OEBPS/nav.xhtml", nav.as_bytes()),
        ("OEBPS/content.xhtml", content.as_bytes()),
        ("OEBPS/style.css", EPUB_CSS.as_bytes()),
    ] {
        z.start_file(name, deflated).map_err(err)?;
        z.write_all(data).map_err(ioerr)?;
    }
    for a in &assets {
        z.start_file(format!("OEBPS/{}", a.href), stored).map_err(err)?;
        z.write_all(&a.bytes).map_err(ioerr)?;
    }
    Ok(z.finish().map_err(err)?.into_inner())
}

/// Nested `<ol>` of headings: each heading holds the deeper ones after it.
fn nav_list(hs: &[(u8, String, String)], out: &mut String) {
    *out += "<ol>\n";
    let mut i = 0;
    while i < hs.len() {
        let lvl = hs[i].0;
        let mut j = i + 1;
        while j < hs.len() && hs[j].0 > lvl {
            j += 1;
        }
        let text = if hs[i].2.trim().is_empty() { "Section" } else { hs[i].2.trim() };
        *out += &format!("<li><a href=\"content.xhtml#{}\">{text}</a>", hs[i].1);
        if j > i + 1 {
            *out += "\n";
            nav_list(&hs[i + 1..j], out);
        }
        *out += "</li>\n";
        i = j;
    }
    *out += "</ol>\n";
}

const EPUB_CSS: &str = r#"body { font-family: "Open Sans", "Clear Sans", "Helvetica Neue", Helvetica, Arial, sans-serif; color: #333; line-height: 1.6; margin: 0 4%; }
h1, h2, h3, h4, h5, h6 { font-weight: bold; line-height: 1.4; margin: 1em 0; }
h1 { font-size: 2.25em; line-height: 1.2; border-bottom: 1px solid #eee; padding-bottom: .3em; }
h2 { font-size: 1.75em; line-height: 1.225; border-bottom: 1px solid #eee; padding-bottom: .3em; }
h3 { font-size: 1.5em; line-height: 1.43; }
h4 { font-size: 1.25em; }
h5 { font-size: 1em; }
h6 { font-size: 1em; color: #777; }
p, blockquote, ul, ol, dl, table, pre, figure { margin: 0.8em 0; }
a { color: #4183c4; text-decoration: none; }
ul, ol { padding-left: 30px; }
li > ol, li > ul { margin: 0; }
blockquote { border-left: 4px solid #dfe2e5; padding: 0 15px; color: #777; margin-left: 0; margin-right: 0; }
hr { height: 2px; padding: 0; margin: 16px 0; background-color: #e7e7e7; border: 0 none; }
code, tt { font-family: Menlo, Consolas, "Liberation Mono", Courier, monospace; font-size: .9em; background-color: #f3f4f4; padding: 0 2px; border-radius: 3px; }
pre { background-color: #f8f8f8; border: 1px solid #e7eaed; border-radius: 3px; padding: 8px 8px 6px; white-space: pre-wrap; word-wrap: break-word; }
pre code { background: none; padding: 0; }
table { border-collapse: collapse; }
table tr { border: 1px solid #dfe2e5; }
table tr:nth-child(2n) { background-color: #f8f8f8; }
th { font-weight: bold; background-color: #f8f8f8; }
th, td { border: 1px solid #dfe2e5; padding: 6px 13px; }
img { max-width: 100%; }
figure.mermaid { text-align: center; }
figure.mermaid svg { max-width: 100%; height: auto; }
mark { background-color: #fff19c; color: inherit; }
dt { font-weight: bold; }
dd { margin-left: 28px; }
.footnotes { font-size: .9em; color: #666; }
nav ol { list-style: none; padding-left: 1.2em; }
"#;

/// Elements that never have content.
const VOID: [&str; 13] = ["area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "source", "track", "wbr"];

struct RawTag {
    name: String,
    close: bool,
    self_close: bool,
    attrs: Vec<(String, Option<String>)>,
}

/// Reads one tag at the start of `s`. `None`: not a tag (a literal `<`);
/// `Some((None, n))`: a comment / doctype to drop.
fn parse_tag(s: &str) -> Option<(Option<RawTag>, usize)> {
    if let Some(r) = s.strip_prefix("<!--") {
        let e = r.find("-->")?;
        return Some((None, 4 + e + 3));
    }
    if s.starts_with("<!") || s.starts_with("<?") {
        let e = s.find('>')?;
        return Some((None, e + 1));
    }
    let b = s.as_bytes();
    let close = b.get(1) == Some(&b'/');
    let mut i = if close { 2 } else { 1 };
    let ns = i;
    while i < b.len() && (b[i].is_ascii_alphanumeric() || matches!(b[i], b'-' | b':' | b'_' | b'.')) {
        i += 1;
    }
    if i == ns || !b[ns].is_ascii_alphabetic() {
        return None;
    }
    let name = s[ns..i].to_string();
    let mut attrs = Vec::new();
    let mut self_close = false;
    loop {
        while i < b.len() && b[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= b.len() {
            return None;
        }
        match b[i] {
            b'>' => {
                i += 1;
                break;
            }
            b'/' => {
                if b.get(i + 1) == Some(&b'>') {
                    self_close = true;
                    i += 2;
                    break;
                }
                i += 1;
                continue;
            }
            _ => {}
        }
        let a0 = i;
        while i < b.len() && !b[i].is_ascii_whitespace() && !matches!(b[i], b'=' | b'>' | b'/') {
            i += 1;
        }
        let an = s[a0..i].to_string();
        while i < b.len() && b[i].is_ascii_whitespace() {
            i += 1;
        }
        let mut val = None;
        if b.get(i) == Some(&b'=') {
            i += 1;
            while i < b.len() && b[i].is_ascii_whitespace() {
                i += 1;
            }
            match b.get(i) {
                Some(&q) if q == b'"' || q == b'\'' => {
                    let e = s[i + 1..].find(q as char)?;
                    val = Some(s[i + 1..i + 1 + e].to_string());
                    i += e + 2;
                }
                Some(_) => {
                    let v0 = i;
                    while i < b.len() && !b[i].is_ascii_whitespace() && b[i] != b'>' {
                        i += 1;
                    }
                    val = Some(s[v0..i].to_string());
                }
                None => return None,
            }
        }
        if an.is_empty() {
            i += 1;
        } else {
            attrs.push((an, val));
        }
    }
    Some((Some(RawTag { name, close, self_close, attrs }), i))
}

/// Text made safe for XML: bare `&` escaped, HTML-only entities made numeric,
/// characters XML forbids dropped.
fn fix_text(s: &str) -> String {
    const NAMED: [(&str, u32); 20] = [
        ("nbsp", 160),
        ("copy", 169),
        ("reg", 174),
        ("trade", 8482),
        ("mdash", 8212),
        ("ndash", 8211),
        ("hellip", 8230),
        ("laquo", 171),
        ("raquo", 187),
        ("lsquo", 8216),
        ("rsquo", 8217),
        ("ldquo", 8220),
        ("rdquo", 8221),
        ("times", 215),
        ("middot", 183),
        ("bull", 8226),
        ("deg", 176),
        ("larr", 8592),
        ("rarr", 8594),
        ("hookleftarrow", 8617),
    ];
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(c) = rest.chars().next() {
        if c == '&' {
            let after = &rest[1..];
            let end = after.find(';').filter(|&e| e > 0 && e < 32);
            if let Some(e) = end {
                let ent = &after[..e];
                let ok_num = ent.strip_prefix('#').is_some_and(|n| {
                    n.strip_prefix(['x', 'X']).map_or(!n.is_empty() && n.chars().all(|d| d.is_ascii_digit()), |h| {
                        !h.is_empty() && h.chars().all(|d| d.is_ascii_hexdigit())
                    })
                });
                if ok_num || matches!(ent, "amp" | "lt" | "gt" | "quot" | "apos") {
                    out.push('&');
                    out.push_str(ent);
                    out.push(';');
                    rest = &after[e + 1..];
                    continue;
                }
                if let Some((_, n)) = NAMED.iter().find(|(k, _)| *k == ent) {
                    out += &format!("&#{n};");
                    rest = &after[e + 1..];
                    continue;
                }
            }
            out.push_str("&amp;");
            rest = after;
            continue;
        }
        match c {
            '<' => out.push_str("&lt;"),
            '\t' | '\n' | '\r' => out.push(c),
            c if (c as u32) < 0x20 || c == '\u{FFFE}' || c == '\u{FFFF}' => {}
            c => out.push(c),
        }
        rest = &rest[c.len_utf8()..];
    }
    out
}

fn unescape(s: &str) -> String {
    s.replace("&quot;", "\"").replace("&#39;", "'").replace("&lt;", "<").replace("&gt;", ">").replace("&amp;", "&")
}

fn valid_attr_name(n: &str) -> bool {
    let mut cs = n.chars();
    cs.next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_' || c == ':')
        && cs.all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | ':' | '.'))
}

/// HTML → well-formed XHTML: void tags self-closed, attributes quoted,
/// entities fixed, tags balanced, ids on every heading, pictures swapped by
/// `on_img`. Returns the XHTML and the headings (level, id, text).
fn to_xhtml(html: &str, on_img: &mut dyn FnMut(&str) -> ImgFix) -> (String, Vec<(u8, String, String)>) {
    let mut out = String::with_capacity(html.len() + 256);
    let mut stack: Vec<String> = Vec::new();
    let mut heads: Vec<(u8, String, String)> = Vec::new();
    // The heading being read: level, id, text, stack depth.
    let mut cur: Option<(u8, String, String, usize)> = None;
    let mut ids: Vec<String> = Vec::new();
    let mut i = 0;
    while i < html.len() {
        let rest = &html[i..];
        if rest.starts_with('<') {
            match parse_tag(rest) {
                Some((None, n)) => {
                    i += n;
                    continue;
                }
                Some((Some(t), n)) => {
                    i += n;
                    let in_svg = stack.iter().any(|s| s == "svg");
                    let lname = t.name.to_ascii_lowercase();
                    let name = if in_svg || lname == "svg" { t.name.clone() } else { lname.clone() };
                    let void = VOID.contains(&lname.as_str());
                    if t.close {
                        if void {
                            continue;
                        }
                        if let Some(pos) = stack.iter().rposition(|s| *s == name) {
                            while stack.len() > pos {
                                let s = stack.pop().unwrap();
                                out += &format!("</{s}>");
                            }
                            if cur.as_ref().is_some_and(|c| stack.len() <= c.3) {
                                let (l, id, text, _) = cur.take().unwrap();
                                heads.push((l, id, text));
                            }
                        }
                        continue;
                    }
                    // Attributes: valid names, no duplicates, always quoted.
                    let mut attrs: Vec<(String, String)> = Vec::new();
                    for (k, v) in t.attrs {
                        if !valid_attr_name(&k) || attrs.iter().any(|(a, _)| a.eq_ignore_ascii_case(&k)) {
                            continue;
                        }
                        let k = if in_svg || lname == "svg" { k } else { k.to_ascii_lowercase() };
                        let v = match v {
                            Some(v) => fix_text(&v).replace('"', "&quot;"),
                            None => k.clone(),
                        };
                        attrs.push((k, v));
                    }
                    let get = |attrs: &[(String, String)], k: &str| attrs.iter().find(|(a, _)| a == k).map(|(_, v)| v.clone());
                    if !in_svg && lname == "img" {
                        let src = unescape(&get(&attrs, "src").unwrap_or_default());
                        let alt = get(&attrs, "alt").unwrap_or_default();
                        match on_img(&src) {
                            ImgFix::Src(s) => {
                                attrs.retain(|(a, _)| a != "src" && a != "alt");
                                attrs.insert(0, ("alt".into(), alt));
                                attrs.insert(0, ("src".into(), xml_esc(&s)));
                            }
                            ImgFix::Link(url) => {
                                let label = if alt.trim().is_empty() { xml_esc(&url) } else { alt };
                                out += &format!("<a href=\"{}\">{label}</a>", xml_esc(&url));
                                continue;
                            }
                            ImgFix::Missing => {
                                out += &format!("<em>[{alt}]</em>");
                                continue;
                            }
                        }
                    }
                    let level = (!in_svg && lname.len() == 2 && lname.starts_with('h'))
                        .then(|| lname[1..].parse::<u8>().ok().filter(|l| (1..=6).contains(l)))
                        .flatten();
                    if let Some(l) = level {
                        let mut id = get(&attrs, "id").unwrap_or_default();
                        if id.is_empty() || ids.contains(&id) {
                            id = format!("h-{}", heads.len() + 1);
                            let mut k = 1;
                            while ids.contains(&id) {
                                id = format!("h-{}-{k}", heads.len() + 1);
                                k += 1;
                            }
                            attrs.retain(|(a, _)| a != "id");
                            attrs.push(("id".into(), id.clone()));
                        }
                        ids.push(id.clone());
                        if let Some((l0, id0, text0, _)) = cur.take() {
                            heads.push((l0, id0, text0));
                        }
                        cur = Some((l, id, String::new(), stack.len()));
                    }
                    out.push('<');
                    out += &name;
                    for (k, v) in &attrs {
                        out += &format!(" {k}=\"{v}\"");
                    }
                    if void || t.self_close {
                        out += "/>";
                    } else {
                        out.push('>');
                        stack.push(name);
                    }
                    continue;
                }
                None => {
                    out += "&lt;";
                    if let Some(c) = cur.as_mut() {
                        c.2 += "&lt;";
                    }
                    i += 1;
                    continue;
                }
            }
        }
        let j = rest.find('<').unwrap_or(rest.len());
        let t = fix_text(&rest[..j]);
        if let Some(c) = cur.as_mut() {
            c.2 += &t;
        }
        out += &t;
        i += j;
    }
    while let Some(s) = stack.pop() {
        out += &format!("</{s}>");
    }
    if let Some((l, id, text, _)) = cur.take() {
        heads.push((l, id, text));
    }
    (out.trim().to_string(), heads)
}

// ─────────────────────────────────── LaTeX ───────────────────────────────────

const PH_OPEN: char = '\u{E000}';
const PH_CLOSE: char = '\u{E001}';

fn placeholder(maths: &mut Vec<String>, m: String) -> String {
    maths.push(m);
    format!("{PH_OPEN}{}{PH_CLOSE}", maths.len() - 1)
}

/// Swaps `$…$` and `$$…$$` math (outside code) for placeholders, so it reaches
/// the LaTeX untouched. Returns the new text and the math, in order.
fn protect_math(md: &str) -> (String, Vec<String>) {
    let mut maths = Vec::new();
    let mut out = String::with_capacity(md.len());
    let lines: Vec<&str> = md.split('\n').collect();
    let mut in_fence = false;
    let mut i = 0;
    while i < lines.len() {
        let l = lines[i];
        let nl = if i + 1 < lines.len() { "\n" } else { "" };
        let t = l.trim_start();
        if t.starts_with("```") || t.starts_with("~~~") {
            in_fence = !in_fence;
            out += l;
            out += nl;
            i += 1;
            continue;
        }
        if in_fence || l.starts_with("    ") || l.starts_with('\t') {
            out += l;
            out += nl;
            i += 1;
            continue;
        }
        // A $$ … $$ block over several lines.
        let tt = t.trim_end();
        if tt.starts_with("$$") && !(tt.len() > 4 && tt.ends_with("$$")) {
            if let Some(j) = (i + 1..lines.len()).find(|&j| lines[j].trim_end().ends_with("$$")) {
                let lead = &l[..l.len() - t.len()];
                let mut m = String::from(t);
                for x in &lines[i + 1..=j] {
                    m.push('\n');
                    m += x;
                }
                let m = m.trim_end().to_string();
                out += lead;
                out += &placeholder(&mut maths, m);
                out += if j + 1 < lines.len() { "\n" } else { "" };
                i = j + 1;
                continue;
            }
        }
        out += &inline_math(l, &mut maths);
        out += nl;
        i += 1;
    }
    (out, maths)
}

fn inline_math(l: &str, maths: &mut Vec<String>) -> String {
    let cs: Vec<char> = l.chars().collect();
    let mut out = String::with_capacity(l.len());
    let mut i = 0;
    while i < cs.len() {
        let c = cs[i];
        if c == '\\' && i + 1 < cs.len() {
            out.push(c);
            out.push(cs[i + 1]);
            i += 2;
            continue;
        }
        if c == '`' {
            let n = cs[i..].iter().take_while(|&&x| x == '`').count();
            let mut j = i + n;
            let mut close = None;
            while j < cs.len() {
                if cs[j] == '`' {
                    let m = cs[j..].iter().take_while(|&&x| x == '`').count();
                    if m == n {
                        close = Some(j + m);
                        break;
                    }
                    j += m;
                } else {
                    j += 1;
                }
            }
            let end = close.unwrap_or(i + n);
            out.extend(&cs[i..end]);
            i = end;
            continue;
        }
        if c == '$' {
            if cs.get(i + 1) == Some(&'$') {
                if let Some(j) = (i + 2..cs.len().saturating_sub(1)).find(|&j| cs[j] == '$' && cs[j + 1] == '$') {
                    if j > i + 2 {
                        let m: String = cs[i..j + 2].iter().collect();
                        out += &placeholder(maths, m);
                        i = j + 2;
                        continue;
                    }
                }
                out += "$$";
                i += 2;
                continue;
            }
            if cs.get(i + 1).is_some_and(|n| !n.is_whitespace()) {
                let mut j = i + 1;
                let mut found = None;
                while j < cs.len() {
                    if cs[j] == '\\' {
                        j += 2;
                        continue;
                    }
                    if cs[j] == '$' {
                        if !cs[j - 1].is_whitespace() && !cs.get(j + 1).is_some_and(|d| d.is_ascii_digit()) {
                            found = Some(j);
                        }
                        break;
                    }
                    j += 1;
                }
                if let Some(j) = found {
                    let m: String = cs[i..=j].iter().collect();
                    out += &placeholder(maths, m);
                    i = j + 1;
                    continue;
                }
            }
        }
        out.push(c);
        i += 1;
    }
    out
}

fn restore_math(s: &str, maths: &[String]) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(a) = rest.find(PH_OPEN) {
        out += &rest[..a];
        let after = &rest[a + PH_OPEN.len_utf8()..];
        match after.find(PH_CLOSE).and_then(|b| after[..b].parse::<usize>().ok().map(|n| (b, n))) {
            Some((b, n)) if n < maths.len() => {
                out += &maths[n];
                rest = &after[b + PH_CLOSE.len_utf8()..];
            }
            _ => rest = after,
        }
    }
    out + rest
}

fn tex_esc(s: &str) -> String {
    let mut o = String::with_capacity(s.len() + 8);
    for c in s.chars() {
        match c {
            '\\' => o += "\\textbackslash{}",
            '{' => o += "\\{",
            '}' => o += "\\}",
            '#' => o += "\\#",
            '$' => o += "\\$",
            '%' => o += "\\%",
            '&' => o += "\\&",
            '_' => o += "\\_",
            '~' => o += "\\textasciitilde{}",
            '^' => o += "\\textasciicircum{}",
            '\n' | '\r' => o.push(' '),
            c => o.push(c),
        }
    }
    o
}

fn tex_url(u: &str) -> String {
    u.replace('\\', "/").replace('%', "\\%").replace('#', "\\#").replace('{', "\\%7B").replace('}', "\\%7D")
}

fn tex_image(src: &str, alt: &str) -> String {
    if src.contains("://") && !src.starts_with("file://") {
        let label = if alt.trim().is_empty() { tex_esc(src) } else { tex_esc(alt) };
        return format!("\\href{{{}}}{{{label}}}", tex_url(src));
    }
    let path = src.strip_prefix("file://").unwrap_or(src).replace("%20", " ");
    format!("\\includegraphics{{{path}}}")
}

struct Tex<'a> {
    notes: &'a [(String, Vec<Block>)],
    depth: usize,
    in_note: bool,
}

impl Tex<'_> {
    fn inline(&mut self, spans: &[Span]) -> String {
        let mut out = String::new();
        for s in spans {
            if s.brk {
                if !out.trim().is_empty() {
                    out += "\\newline\n";
                }
                continue;
            }
            if let Some(src) = &s.image {
                let mut t = tex_image(src, &s.text);
                if let Some(url) = &s.link {
                    t = format!("\\href{{{}}}{{{t}}}", tex_url(url));
                }
                out += &t;
                continue;
            }
            let plain_sup = s.sup && !s.bold && !s.italic && !s.code && s.link.is_none();
            if plain_sup && !self.in_note {
                if let Some((_, blocks)) = self.notes.iter().find(|(l, _)| *l == s.text) {
                    self.in_note = true;
                    let mut body = String::new();
                    self.blocks(blocks, &mut body);
                    self.in_note = false;
                    out += &format!("\\footnote{{{}}}", body.trim().replace("\n\n", "\\par "));
                    continue;
                }
            }
            let mut t = tex_esc(&s.text);
            if s.code {
                t = format!("\\texttt{{{t}}}");
            }
            if s.bold {
                t = format!("\\textbf{{{t}}}");
            }
            if s.italic {
                t = format!("\\emph{{{t}}}");
            }
            if s.strike {
                t = format!("\\sout{{{t}}}");
            }
            if s.underline {
                t = format!("\\uline{{{t}}}");
            }
            if s.mark {
                t = format!("\\colorbox{{mcmark}}{{{t}}}");
            }
            if s.sup {
                t = format!("\\textsuperscript{{{t}}}");
            } else if s.sub {
                t = format!("\\textsubscript{{{t}}}");
            }
            if let Some(url) = &s.link {
                t = format!("\\href{{{}}}{{{t}}}", tex_url(url));
            }
            out += &t;
        }
        out
    }

    fn blocks(&mut self, bs: &[Block], out: &mut String) {
        let mut in_desc = false;
        for b in bs {
            match b {
                Block::Term(spans) => {
                    if !in_desc {
                        *out += "\\begin{description}\n";
                        in_desc = true;
                    }
                    let t = self.inline(spans);
                    *out += &format!("\\item[{{{t}}}] ");
                }
                Block::Definition(inner) => {
                    if !in_desc {
                        *out += "\\begin{description}\n\\item[] ";
                        in_desc = true;
                    }
                    self.blocks(inner, out);
                }
                _ => {
                    if in_desc {
                        *out += "\\end{description}\n\n";
                        in_desc = false;
                    }
                    self.block(b, out);
                }
            }
        }
        if in_desc {
            *out += "\\end{description}\n\n";
        }
    }

    fn block(&mut self, b: &Block, out: &mut String) {
        match b {
            Block::Heading(h, spans) => {
                let cmd = ["section", "subsection", "subsubsection", "paragraph", "subparagraph", "subparagraph"]
                    [(*h as usize).clamp(1, 6) - 1];
                let t = self.inline(spans);
                *out += &format!("\\{cmd}{{{t}}}\n\n");
            }
            Block::Para(spans) => {
                let t = self.inline(spans);
                *out += &t;
                *out += "\n\n";
            }
            Block::Quote(inner) => {
                *out += "\\begin{quote}\n";
                self.blocks(inner, out);
                *out += "\\end{quote}\n\n";
            }
            Block::List { start, items } => {
                // LaTeX nests lists 4 deep; deeper ones continue the 4th level.
                let open = self.depth < 4;
                let env = if start.is_some() { "enumerate" } else { "itemize" };
                if open {
                    *out += &format!("\\begin{{{env}}}\n");
                    if let Some(n) = start.filter(|n| *n != 1) {
                        let counter = ["enumi", "enumii", "enumiii", "enumiv"][self.depth];
                        *out += &format!("\\setcounter{{{counter}}}{{{}}}\n", n.saturating_sub(1));
                    }
                    self.depth += 1;
                }
                for item in items {
                    *out += "\\item";
                    match item.task {
                        Some(true) => *out += "[$\\boxtimes$]",
                        Some(false) => *out += "[$\\square$]",
                        None => {}
                    }
                    *out += "{} ";
                    let mut body = String::new();
                    self.blocks(&item.blocks, &mut body);
                    *out += body.trim_end();
                    *out += "\n";
                }
                if open {
                    self.depth -= 1;
                    *out += &format!("\\end{{{env}}}\n\n");
                }
            }
            Block::Code { text, .. } => {
                if text.is_ascii() && !text.contains("\\end{lstlisting}") {
                    *out += &format!("\\begin{{lstlisting}}\n{text}\n\\end{{lstlisting}}\n\n");
                } else {
                    *out += &format!("\\begin{{verbatim}}\n{}\n\\end{{verbatim}}\n\n", text.replace("\\end{verbatim}", "\\end {verbatim}"));
                }
            }
            Block::Rule => *out += "\\begin{center}\\rule{0.5\\linewidth}{0.5pt}\\end{center}\n\n",
            Block::Table { aligns, head, rows } => {
                let n = rows.iter().map(Vec::len).chain([head.len()]).max().unwrap_or(0);
                if n == 0 {
                    return;
                }
                let spec: String = (0..n)
                    .map(|k| match aligns.get(k).copied().unwrap_or(0) {
                        1 => "c|",
                        2 => "r|",
                        _ => "l|",
                    })
                    .collect();
                *out += &format!("\\begin{{center}}\n\\begin{{tabular}}{{|{spec}}}\n\\hline\n");
                let row = |cells: &[Vec<Span>], bold: bool, out: &mut String, me: &mut Self| {
                    let cols: Vec<String> = (0..n)
                        .map(|k| {
                            let t = cells.get(k).map(|c| me.inline(c)).unwrap_or_default().replace("\\newline\n", " ");
                            if bold && !t.trim().is_empty() { format!("\\textbf{{{t}}}") } else { t }
                        })
                        .collect();
                    *out += &cols.join(" & ");
                    *out += " \\\\\n\\hline\n";
                };
                if !head.is_empty() {
                    row(head, true, out, self);
                }
                for r in rows {
                    row(r, false, out, self);
                }
                *out += "\\end{tabular}\n\\end{center}\n\n";
            }
            Block::Image { src, alt } => {
                *out += &format!("\\begin{{center}}\n{}\n\\end{{center}}\n\n", tex_image(src, alt));
            }
            Block::Term(spans) => {
                let t = self.inline(spans);
                *out += &format!("\\textbf{{{t}}}\n\n");
            }
            Block::Definition(inner) => {
                *out += "\\begin{quote}\n";
                self.blocks(inner, out);
                *out += "\\end{quote}\n\n";
            }
        }
    }
}

fn plain_text(spans: &[Span]) -> String {
    spans.iter().filter(|s| s.image.is_none()).map(|s| if s.brk { " " } else { s.text.as_str() }).collect()
}

/// The document as a complete LaTeX file (works with pdfLaTeX, XeLaTeX and LuaLaTeX).
pub fn to_latex(md: &str, title: &str) -> String {
    let (text, maths) = protect_math(md);
    let doc = docmodel::parse(&text, false);
    let mut blocks: &[Block] = &doc.blocks;
    let mut heading_title = None;
    if let Some(Block::Heading(1, spans)) = blocks.first() {
        heading_title = Some(spans.clone());
        blocks = &blocks[1..];
    }
    let mut tex = Tex { notes: &doc.notes, depth: 0, in_note: false };
    let mut body = String::new();
    tex.blocks(blocks, &mut body);
    let (title_tex, pdf_title) = match &heading_title {
        Some(spans) => (tex.inline(spans), plain_text(spans)),
        None => (tex_esc(title), title.to_string()),
    };
    let mut out = String::from(
        r"\documentclass[11pt]{article}
\usepackage{iftex}
\ifPDFTeX
  \usepackage[utf8]{inputenc}
  \usepackage[T1]{fontenc}
  \usepackage{lmodern}
\else
  \usepackage{fontspec}
\fi
\usepackage{amsmath,amssymb}
\usepackage{graphicx}
\usepackage{xcolor}
\usepackage{listings}
\usepackage[normalem]{ulem}
\usepackage{hyperref}
\definecolor{mclink}{HTML}{4183C4}
\definecolor{mcmark}{HTML}{FFF19C}
\definecolor{mccode}{HTML}{F8F8F8}
\definecolor{mcrule}{HTML}{E7EAED}
\lstset{basicstyle=\ttfamily\small,breaklines=true,columns=fullflexible,keepspaces=true,frame=single,backgroundcolor=\color{mccode},rulecolor=\color{mcrule}}
\makeatletter
\def\maxwidth{\ifdim\Gin@nat@width>\linewidth\linewidth\else\Gin@nat@width\fi}
\makeatother
\setkeys{Gin}{width=\maxwidth,keepaspectratio}
\setcounter{secnumdepth}{0}
\setlength{\parindent}{0pt}
\setlength{\parskip}{6pt plus 2pt minus 1pt}
",
    );
    out += &format!("\\hypersetup{{colorlinks=true,linkcolor=mclink,urlcolor=mclink,pdftitle={{{}}}}}\n", tex_esc(&pdf_title));
    out += &format!("\\title{{{title_tex}}}\n\\author{{}}\n\\date{{}}\n\n\\begin{{document}}\n");
    if heading_title.is_some() {
        out += "\\maketitle\n";
    }
    out += "\n";
    out += body.trim_end();
    out += "\n\n\\end{document}\n";
    restore_math(&out, &maths)
}

// ──────────────────────────────────── RTF ────────────────────────────────────

fn rtf_esc(s: &str) -> String {
    let mut o = String::with_capacity(s.len() + 8);
    for c in s.chars() {
        match c {
            '\\' => o += "\\\\",
            '{' => o += "\\{",
            '}' => o += "\\}",
            '\t' => o += "\\tab ",
            '\n' | '\r' => o.push(' '),
            c if (c as u32) < 0x20 => {}
            c if c.is_ascii() => o.push(c),
            c => {
                let mut buf = [0u16; 2];
                for u in c.encode_utf16(&mut buf) {
                    o += &format!("\\u{}?", *u as i16);
                }
            }
        }
    }
    o
}

/// A picture file as PNG bytes and its size in pixels.
fn png_file(p: &Path) -> Option<(Vec<u8>, u32, u32)> {
    let bytes = std::fs::read(p).ok()?;
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        let (w, h) = image::ImageReader::new(std::io::Cursor::new(&bytes)).with_guessed_format().ok()?.into_dimensions().ok()?;
        return Some((bytes, w, h));
    }
    let img = image::load_from_memory(&bytes).ok()?.to_rgba8();
    let (w, h) = img.dimensions();
    Some((encode_png(&img).ok()?, w, h))
}

/// Text width of the page (US Letter, 1-inch margins), in twips.
const RTF_TEXT_W: i32 = 9360;

struct Rtf<'a> {
    base: Option<&'a Path>,
    out: String,
}

impl Rtf<'_> {
    fn pict(&self, src: &str, alt: &str, max_tw: i32) -> String {
        let Some((png, w, h)) = docmodel::resolve(src, self.base).and_then(|p| png_file(&p)) else {
            return format!("{{\\i\\cf3 [{}]}}", rtf_esc(alt));
        };
        let k = docmodel::pixel_scale(src) as i64;
        let (mut gw, mut gh) = (w as i64 * 15 / k, h as i64 * 15 / k);
        let max = max_tw.max(720) as i64;
        if gw > max {
            gh = gh * max / gw.max(1);
            gw = max;
        }
        let mut hex = String::with_capacity(png.len() * 2 + png.len() / 64 + 8);
        for (k, b) in png.iter().enumerate() {
            if k % 64 == 0 {
                hex.push('\n');
            }
            hex += &format!("{b:02x}");
        }
        format!("{{\\pict\\pngblip\\picw{w}\\pich{h}\\picwgoal{gw}\\pichgoal{gh}{hex}\n}}")
    }

    fn runs(&self, spans: &[Span], quote: bool, max_tw: i32) -> String {
        let mut out = String::new();
        for s in spans {
            if s.brk {
                out += "\\line ";
                continue;
            }
            if let Some(src) = &s.image {
                out += &self.pict(src, &s.text, max_tw);
                continue;
            }
            let mut ctl = String::new();
            if s.bold {
                ctl += "\\b";
            }
            if s.italic {
                ctl += "\\i";
            }
            if s.strike {
                ctl += "\\strike";
            }
            if s.underline {
                ctl += "\\ul";
            }
            if s.code {
                ctl += "\\f1\\fs20\\cb4\\chshdng0\\chcbpat4";
            }
            if s.mark {
                ctl += "\\cb7\\highlight7";
            }
            if s.sup {
                ctl += "\\super";
            } else if s.sub {
                ctl += "\\sub";
            }
            if quote {
                ctl += "\\cf3";
            }
            let sep = if ctl.is_empty() { "" } else { " " };
            let body = format!("{{{ctl}{sep}{}}}", rtf_esc(&s.text));
            match &s.link {
                Some(url) => {
                    out += &format!(
                        "{{\\field{{\\*\\fldinst{{HYPERLINK \"{}\"}}}}{{\\fldrslt{{\\cf2\\ul {body}}}}}}}",
                        rtf_esc(&url.replace('"', "%22"))
                    )
                }
                None => out += &body,
            }
        }
        out
    }

    /// One paragraph: `fmt` is extra paragraph formatting, `content` its runs.
    fn par(&mut self, fmt: &str, content: &str) {
        self.out += &format!("{{\\pard\\plain\\f0\\fs22\\cf1\\sa160\\sl312\\slmult1{fmt} {content}\\par}}\n");
    }

    fn indent_fmt(indent: i32, quote: bool) -> String {
        let mut f = format!("\\li{indent}");
        if quote {
            f += "\\brdrl\\brdrs\\brdrw30\\brdrcf6\\brsp160";
        }
        f
    }

    fn blocks(&mut self, bs: &[Block], indent: i32, quote: bool, depth: usize) {
        for b in bs {
            self.block(b, indent, quote, depth);
        }
    }

    fn block(&mut self, b: &Block, indent: i32, quote: bool, depth: usize) {
        let room = RTF_TEXT_W - indent;
        match b {
            Block::Heading(h, spans) => {
                let h = (*h as usize).clamp(1, 6);
                // Typora (github theme) sizes on an 11pt body, in half-points.
                let size = [50, 38, 33, 28, 22, 22][h - 1];
                let mut fmt = format!("\\sb240\\sa120\\keepn\\outlinelevel{}\\li{indent}", h - 1);
                if h <= 2 {
                    fmt += "\\brdrb\\brdrs\\brdrw10\\brdrcf9\\brsp40";
                }
                fmt += &format!("\\b\\fs{size}");
                if h == 6 {
                    fmt += "\\cf3";
                }
                let c = self.runs(spans, false, room);
                self.par(&fmt, &c);
            }
            Block::Para(spans) => {
                let c = self.runs(spans, quote, room);
                self.par(&Self::indent_fmt(indent, quote), &c);
            }
            Block::Quote(inner) => self.blocks(inner, indent + 360, true, depth),
            Block::List { start, items } => {
                let li = indent + 540;
                for (k, item) in items.iter().enumerate() {
                    let marker = match (item.task, start) {
                        (Some(true), _) => "\u{2611}".to_string(),
                        (Some(false), _) => "\u{2610}".to_string(),
                        (None, Some(n)) => format!("{}.", n + k as u64),
                        (None, None) => ["\u{2022}", "\u{25E6}", "\u{25AA}"][depth % 3].to_string(),
                    };
                    let fmt = format!("{}\\fi-360\\tx{li}\\sa60", Self::indent_fmt(li, quote));
                    let mut rest: &[Block] = &item.blocks;
                    match item.blocks.first() {
                        Some(Block::Para(spans)) => {
                            let c = format!("{}\\tab {}", rtf_esc(&marker), self.runs(spans, quote, RTF_TEXT_W - li));
                            self.par(&fmt, &c);
                            rest = &item.blocks[1..];
                        }
                        _ => self.par(&fmt, &format!("{}\\tab ", rtf_esc(&marker))),
                    }
                    for ib in rest {
                        match ib {
                            Block::List { .. } => self.block(ib, li, quote, depth + 1),
                            _ => self.block(ib, li, quote, depth),
                        }
                    }
                }
            }
            Block::Code { text, .. } => {
                let lines: Vec<String> = text.split('\n').map(rtf_esc).collect();
                let c = format!("{{\\f1\\fs19\\cb5\\chshdng0\\chcbpat5 {}}}", lines.join("\\line "));
                let fmt = format!("\\li{}\\ri120\\sb120\\sa200\\sl0\\cbpat5", indent + 120);
                self.par(&fmt, &c);
            }
            Block::Rule => self.par(&format!("\\li{indent}\\sb60\\sa200\\brdrb\\brdrs\\brdrw15\\brdrcf10"), ""),
            Block::Table { aligns, head, rows } => {
                let n = rows.iter().map(Vec::len).chain([head.len()]).max().unwrap_or(0);
                if n == 0 {
                    return;
                }
                let cw = (room / n as i32).max(400);
                let border = "\\brdrs\\brdrw10\\brdrcf6";
                let mut all: Vec<(bool, &Vec<Vec<Span>>)> = Vec::new();
                if !head.is_empty() {
                    all.push((true, head));
                }
                all.extend(rows.iter().map(|r| (false, r)));
                for (header, cells) in all {
                    self.out += &format!("\\trowd\\trgaph108\\trleft{indent}\\trpaddl108\\trpaddr108\\trpaddfl3\\trpaddfr3");
                    if header {
                        self.out += "\\trhdr";
                    }
                    for k in 0..n {
                        self.out += &format!("\\clbrdrt{border}\\clbrdrl{border}\\clbrdrb{border}\\clbrdrr{border}");
                        if header {
                            self.out += "\\clcbpat8";
                        }
                        self.out += &format!("\\cellx{}", indent + cw * (k as i32 + 1));
                    }
                    self.out += "\n";
                    for k in 0..n {
                        let q = match aligns.get(k).copied().unwrap_or(0) {
                            1 => "\\qc",
                            2 => "\\qr",
                            _ => "\\ql",
                        };
                        let spans = cells.get(k).cloned().unwrap_or_default();
                        let mut c = self.runs(&spans, false, cw - 216);
                        if header {
                            c = format!("{{\\b {c}}}");
                        }
                        self.out += &format!("\\pard\\plain\\intbl{q}\\f0\\fs22\\cf1 {c}\\cell\n");
                    }
                    self.out += "\\row\n";
                }
                self.par("\\sa120", "");
            }
            Block::Image { src, alt } => {
                let c = self.pict(src, alt, room);
                self.par(&format!("{}\\qc", Self::indent_fmt(indent, quote)), &c);
            }
            Block::Term(spans) => {
                let c = self.runs(spans, quote, room);
                self.par(&format!("{}\\sa60\\keepn\\b", Self::indent_fmt(indent, quote)), &c);
            }
            Block::Definition(inner) => self.blocks(inner, indent + 720, quote, depth),
        }
    }
}

/// The document as RTF (opens in TextEdit, Word, Pages and LibreOffice).
pub fn to_rtf(md: &str, base_dir: Option<&Path>) -> String {
    let mut doc = docmodel::parse(md, true);
    // Mermaid diagrams go in as pictures.
    let diagrams = crate::diagram::export_dir();
    crate::diagram::into_pictures(&mut doc.blocks, &diagrams, &mut 0);
    let mut r = Rtf { base: base_dir, out: String::new() };
    r.blocks(&doc.blocks, 0, false, 0);
    if !doc.notes.is_empty() {
        r.block(&Block::Rule, 0, false, 0);
        for (label, blocks) in &doc.notes {
            for (k, b) in blocks.iter().enumerate() {
                let b = match (k, b) {
                    (0, Block::Para(spans)) => {
                        let mut s = vec![Span { text: format!("{label}. "), bold: true, ..Default::default() }];
                        s.extend(spans.iter().cloned());
                        Block::Para(s)
                    }
                    _ => b.clone(),
                };
                r.block(&b, 0, false, 0);
            }
        }
    }
    let _ = std::fs::remove_dir_all(&diagrams);
    let mut out = String::from("{\\rtf1\\ansi\\ansicpg1252\\deff0\\uc1\n");
    out += "{\\fonttbl{\\f0\\fswiss\\fcharset0 Helvetica{\\*\\falt Arial};}{\\f1\\fmodern\\fcharset0 Menlo{\\*\\falt Courier New};}{\\f2\\fswiss\\fcharset0 Arial;}{\\f3\\fmodern\\fcharset0 Courier New;}}\n";
    // 1 text, 2 link, 3 grey, 4 inline code, 5 code block, 6 border, 7 mark,
    // 8 table header, 9 heading rule, 10 horizontal rule.
    out += "{\\colortbl;\\red51\\green51\\blue51;\\red65\\green131\\blue196;\\red119\\green119\\blue119;\\red243\\green244\\blue244;\\red248\\green248\\blue248;\\red223\\green226\\blue229;\\red255\\green241\\blue156;\\red246\\green248\\blue250;\\red238\\green238\\blue238;\\red231\\green231\\blue231;}\n";
    out += "\\paperw12240\\paperh15840\\margl1440\\margr1440\\margt1440\\margb1440\\widowctrl\n";
    out += &r.out;
    out += "}\n";
    out
}

// ─────────────────────────────── Image (PNG) ───────────────────────────────

use ab_glyph::{Font, FontVec, GlyphId, PxScale, ScaleFont, point};

/// Pixels per CSS pixel.
const S: f32 = 2.0;
/// Content width and page margin, in CSS pixels.
const PAGE_W: f32 = 800.0;
const MARGIN: f32 = 40.0;
/// Tallest picture made, in pixels.
const MAX_H: u32 = 32_000;
const TEXT: [u8; 3] = [0x33, 0x33, 0x33];
const GREY: [u8; 3] = [0x77, 0x77, 0x77];
const LINK: [u8; 3] = [0x41, 0x83, 0xc4];
const BORDER: [u8; 3] = [0xdf, 0xe2, 0xe5];
const BODY_PX: f32 = 16.0 * S;
const PARA_GAP: f32 = 0.8 * BODY_PX;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Face {
    Reg,
    Bold,
    Ital,
    BoldItal,
    Mono,
    MonoBold,
}

struct Fonts {
    reg: FontVec,
    bold: Option<FontVec>,
    ital: Option<FontVec>,
    bold_ital: Option<FontVec>,
    mono: Option<FontVec>,
    mono_bold: Option<FontVec>,
}

/// Folders searched for fonts when the usual files aren't there.
fn font_dirs() -> Vec<PathBuf> {
    let mut d: Vec<PathBuf> = ["/System/Library/Fonts", "/Library/Fonts", "/usr/share/fonts", "/usr/local/share/fonts"]
        .iter()
        .map(PathBuf::from)
        .collect();
    if let Some(h) = std::env::var_os("HOME") {
        let h = PathBuf::from(h);
        d.extend([h.join("Library/Fonts"), h.join(".fonts"), h.join(".local/share/fonts")]);
    }
    let win = std::env::var_os("WINDIR").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("C:\\Windows"));
    d.push(win.join("Fonts"));
    d
}

fn find_font_file(dir: &Path, names: &[&str], depth: usize) -> Option<PathBuf> {
    let entries: Vec<_> = std::fs::read_dir(dir).ok()?.flatten().collect();
    for name in names {
        if let Some(e) = entries.iter().find(|e| e.file_name().to_string_lossy().eq_ignore_ascii_case(name)) {
            return Some(e.path());
        }
    }
    if depth == 0 {
        return None;
    }
    entries.iter().filter(|e| e.path().is_dir()).find_map(|e| find_font_file(&e.path(), names, depth - 1))
}

/// The first font that loads: `paths` (a `#n` suffix picks a face in a
/// collection, `%WINDIR%` is the Windows folder), then files called one of
/// `names` in the usual font folders.
fn load_font(paths: &[&str], names: &[&str]) -> Option<FontVec> {
    let open = |p: &str| {
        let (file, idx) = match p.rsplit_once('#') {
            Some((f, i)) if i.chars().all(|c| c.is_ascii_digit()) => (f, i.parse().unwrap_or(0)),
            _ => (p, 0),
        };
        FontVec::try_from_vec_and_index(std::fs::read(file).ok()?, idx).ok()
    };
    let win = std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".into());
    for p in paths {
        if let Some(f) = open(&p.replace("%WINDIR%", &win)) {
            return Some(f);
        }
    }
    if names.is_empty() {
        return None;
    }
    for d in font_dirs() {
        if let Some(p) = find_font_file(&d, names, 3) {
            if let Some(f) = open(&p.to_string_lossy()) {
                return Some(f);
            }
        }
    }
    None
}

fn load_fonts() -> Result<Fonts, String> {
    const SUP: &str = "/System/Library/Fonts/Supplemental/";
    const LIB: &str = "/usr/share/fonts/truetype/liberation/";
    const DV: &str = "/usr/share/fonts/truetype/dejavu/";
    let p = |a: &str, b: &str| format!("{a}{b}");
    let reg = load_font(
        &[
            &p(SUP, "Arial.ttf"),
            "/Library/Fonts/Arial.ttf",
            "%WINDIR%\\Fonts\\arial.ttf",
            &p(LIB, "LiberationSans-Regular.ttf"),
            &p(DV, "DejaVuSans.ttf"),
            "/System/Library/Fonts/Helvetica.ttc#0",
        ],
        &["Arial.ttf", "arial.ttf", "LiberationSans-Regular.ttf", "DejaVuSans.ttf", "NotoSans-Regular.ttf", "FreeSans.ttf", "Roboto-Regular.ttf"],
    )
    .ok_or("No font was found to draw the picture with (looked for Arial, Liberation Sans, DejaVu Sans and Noto Sans in the system font folders).")?;
    let bold = load_font(
        &[&p(SUP, "Arial Bold.ttf"), "/Library/Fonts/Arial Bold.ttf", "%WINDIR%\\Fonts\\arialbd.ttf", &p(LIB, "LiberationSans-Bold.ttf"), &p(DV, "DejaVuSans-Bold.ttf")],
        &["Arial Bold.ttf", "arialbd.ttf", "LiberationSans-Bold.ttf", "DejaVuSans-Bold.ttf", "NotoSans-Bold.ttf", "FreeSansBold.ttf", "Roboto-Bold.ttf"],
    );
    let ital = load_font(
        &[&p(SUP, "Arial Italic.ttf"), "/Library/Fonts/Arial Italic.ttf", "%WINDIR%\\Fonts\\ariali.ttf", &p(LIB, "LiberationSans-Italic.ttf"), &p(DV, "DejaVuSans-Oblique.ttf")],
        &["Arial Italic.ttf", "ariali.ttf", "LiberationSans-Italic.ttf", "DejaVuSans-Oblique.ttf", "NotoSans-Italic.ttf", "FreeSansOblique.ttf", "Roboto-Italic.ttf"],
    );
    let bold_ital = load_font(
        &[
            &p(SUP, "Arial Bold Italic.ttf"),
            "/Library/Fonts/Arial Bold Italic.ttf",
            "%WINDIR%\\Fonts\\arialbi.ttf",
            &p(LIB, "LiberationSans-BoldItalic.ttf"),
            &p(DV, "DejaVuSans-BoldOblique.ttf"),
        ],
        &["Arial Bold Italic.ttf", "arialbi.ttf", "LiberationSans-BoldItalic.ttf", "DejaVuSans-BoldOblique.ttf", "NotoSans-BoldItalic.ttf", "Roboto-BoldItalic.ttf"],
    );
    let mono = load_font(
        &[
            "/System/Library/Fonts/Menlo.ttc#0",
            &p(SUP, "Courier New.ttf"),
            "%WINDIR%\\Fonts\\consola.ttf",
            "%WINDIR%\\Fonts\\cour.ttf",
            &p(LIB, "LiberationMono-Regular.ttf"),
            &p(DV, "DejaVuSansMono.ttf"),
        ],
        &["Menlo.ttc", "consola.ttf", "cour.ttf", "Courier New.ttf", "LiberationMono-Regular.ttf", "DejaVuSansMono.ttf", "NotoSansMono-Regular.ttf", "FreeMono.ttf"],
    );
    let mono_bold = load_font(
        &[
            "/System/Library/Fonts/Menlo.ttc#1",
            &p(SUP, "Courier New Bold.ttf"),
            "%WINDIR%\\Fonts\\consolab.ttf",
            "%WINDIR%\\Fonts\\courbd.ttf",
            &p(LIB, "LiberationMono-Bold.ttf"),
            &p(DV, "DejaVuSansMono-Bold.ttf"),
        ],
        &["consolab.ttf", "courbd.ttf", "Courier New Bold.ttf", "LiberationMono-Bold.ttf", "DejaVuSansMono-Bold.ttf"],
    );
    Ok(Fonts { reg, bold, ital, bold_ital, mono, mono_bold })
}

fn fonts() -> Result<&'static Fonts, String> {
    static F: std::sync::OnceLock<Result<Fonts, String>> = std::sync::OnceLock::new();
    F.get_or_init(load_fonts).as_ref().map_err(Clone::clone)
}

/// Fonts for characters the main fonts lack (symbols, CJK, …), loaded on first need.
fn fallback_fonts() -> &'static [FontVec] {
    static F: std::sync::OnceLock<Vec<FontVec>> = std::sync::OnceLock::new();
    F.get_or_init(|| {
        [
            "/System/Library/Fonts/Supplemental/Arial Unicode.ttf",
            "/Library/Fonts/Arial Unicode.ttf",
            "/System/Library/Fonts/Apple Symbols.ttf",
            "/System/Library/Fonts/Hiragino Sans GB.ttc#0",
            "%WINDIR%\\Fonts\\seguisym.ttf",
            "%WINDIR%\\Fonts\\msyh.ttc#0",
            "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
            "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc#0",
            "/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc#0",
        ]
        .iter()
        .filter_map(|p| load_font(&[p], &[]))
        .collect()
    })
}

/// The scale that makes `px` the font's em size (as CSS `font-size` does).
fn em_scale(f: &FontVec, px: f32) -> PxScale {
    PxScale::from(px * f.height_unscaled() / f.units_per_em().unwrap_or(1000.0))
}

impl Fonts {
    /// The font for a face, and whether to embolden it by drawing twice.
    fn face(&self, k: Face) -> (&FontVec, bool) {
        let mono = self.mono.as_ref().unwrap_or(&self.reg);
        match k {
            Face::Reg => (&self.reg, false),
            Face::Bold => self.bold.as_ref().map_or((&self.reg, true), |f| (f, false)),
            Face::Ital => (self.ital.as_ref().unwrap_or(&self.reg), false),
            Face::BoldItal => self.bold_ital.as_ref().or(self.bold.as_ref()).map_or((&self.reg, true), |f| (f, false)),
            Face::Mono => (mono, false),
            Face::MonoBold => self.mono_bold.as_ref().map_or((mono, true), |f| (f, false)),
        }
    }

    /// The font that draws `c` in face `k`.
    fn for_char(&self, k: Face, c: char) -> (&FontVec, bool) {
        let (f, fake) = self.face(k);
        if c.is_whitespace() || f.glyph_id(c).0 != 0 {
            return (f, fake);
        }
        if self.reg.glyph_id(c).0 != 0 {
            return (&self.reg, fake);
        }
        fallback_fonts().iter().find(|fb| fb.glyph_id(c).0 != 0).map_or((f, fake), |fb| (fb, fake))
    }

    /// Runs `each(font, fake_bold, glyph, pen_x, scale)` for every character, returning the width.
    fn walk(&self, k: Face, px: f32, s: &str, mut each: impl FnMut(&FontVec, bool, GlyphId, f32, PxScale)) -> f32 {
        let mut x = 0.0;
        let mut prev: Option<(GlyphId, *const FontVec)> = None;
        for c in s.chars() {
            let (f, fake) = self.for_char(k, c);
            let scale = em_scale(f, px);
            let sf = f.as_scaled(scale);
            let id = f.glyph_id(c);
            if let Some((p, pf)) = prev {
                if std::ptr::eq(pf, f) {
                    x += sf.kern(p, id);
                }
            }
            if !c.is_whitespace() {
                each(f, fake, id, x, scale);
            }
            x += sf.h_advance(id);
            prev = Some((id, f as *const FontVec));
        }
        x
    }

    fn measure(&self, k: Face, px: f32, s: &str) -> f32 {
        self.walk(k, px, s, |_, _, _, _, _| {})
    }

    /// Ascent and descent (negative) of a face at `px`.
    fn metrics(&self, k: Face, px: f32) -> (f32, f32) {
        let (f, _) = self.face(k);
        let sf = f.as_scaled(em_scale(f, px));
        (sf.ascent(), sf.descent())
    }

    fn draw(&self, img: &mut RgbaImage, k: Face, px: f32, x: f32, base: f32, color: [u8; 3], s: &str) {
        self.walk(k, px, s, |f, fake, id, gx, scale| {
            let passes: &[f32] = if fake { &[0.0, px / 24.0] } else { &[0.0] };
            for dx in passes {
                if let Some(o) = f.outline_glyph(id.with_scale_and_position(scale, point(x + gx + dx, base))) {
                    let b = o.px_bounds();
                    o.draw(|ox, oy, cov| blend(img, b.min.x as i64 + ox as i64, b.min.y as i64 + oy as i64, color, cov));
                }
            }
        });
    }
}

fn blend(img: &mut RgbaImage, x: i64, y: i64, c: [u8; 3], a: f32) {
    if x < 0 || y < 0 || x >= img.width() as i64 || y >= img.height() as i64 || a <= 0.0 {
        return;
    }
    let a = a.min(1.0);
    let p = img.get_pixel_mut(x as u32, y as u32);
    for k in 0..3 {
        p.0[k] = (p.0[k] as f32 * (1.0 - a) + c[k] as f32 * a).round() as u8;
    }
}

#[derive(Clone, Copy, Debug)]
struct St {
    face: Face,
    px: f32,
    color: [u8; 3],
    under: bool,
    strike: bool,
    bg: Option<[u8; 3]>,
    /// How far the baseline is raised (superscript) or lowered (negative).
    rise: f32,
}

impl St {
    fn new(face: Face, px: f32, color: [u8; 3]) -> St {
        St { face, px, color, under: false, strike: false, bg: None, rise: 0.0 }
    }
}

#[derive(Clone)]
enum AK {
    Word(String),
    Space,
    Br,
    /// A picture and its height (its width is the atom's).
    Pic(Arc<RgbaImage>, f32),
}

#[derive(Clone)]
struct Atom {
    k: AK,
    st: St,
    w: f32,
    /// Padding on the left / right (inline code).
    pl: f32,
    pr: f32,
}

struct Line {
    items: Vec<(f32, Atom)>,
    w: f32,
    h: f32,
    /// Baseline, from the line's top.
    base: f32,
}

enum Op {
    Rect(f32, f32, f32, f32, [u8; 3]),
    Text { x: f32, y: f32, face: Face, px: f32, color: [u8; 3], s: String },
    Pic(f32, f32, f32, f32, Arc<RgbaImage>),
    Dot { cx: f32, cy: f32, r: f32, color: [u8; 3], ring: bool },
    Stroke(f32, f32, f32, f32, f32, [u8; 3]),
}

/// Characters a line may break after (CJK and other wide scripts, emoji).
fn is_wide(c: char) -> bool {
    (c as u32) >= 0x2E80
}

fn load_picture(src: &str, base: Option<&Path>) -> Option<Arc<RgbaImage>> {
    let p = docmodel::resolve(src, base)?;
    Some(Arc::new(image::open(&p).ok()?.to_rgba8()))
}

/// Lays the document out as drawing operations, top to bottom.
struct Lay<'a> {
    f: &'a Fonts,
    base: Option<&'a Path>,
    ops: Vec<Op>,
    y: f32,
    /// Collapsed margin waiting to be added before the next block.
    pending: f32,
    /// At the top of the page or of a container: the next top margin is dropped.
    at_top: bool,
    /// Baseline of the first line placed since it was cleared (for list markers).
    first_base: Option<f32>,
    /// Inside a list item: paragraphs have no margins.
    tight: bool,
    list_depth: usize,
    /// Footnotes: smaller grey text.
    small: bool,
}

impl Lay<'_> {
    fn gap(&mut self, m: f32) {
        if !self.at_top {
            self.pending = self.pending.max(m);
        }
    }

    fn begin(&mut self) {
        self.y += self.pending;
        self.pending = 0.0;
        self.at_top = false;
    }

    fn body(&self, q: bool) -> St {
        if self.small {
            St::new(Face::Reg, BODY_PX * 0.9, GREY)
        } else {
            St::new(Face::Reg, BODY_PX, if q { GREY } else { TEXT })
        }
    }

    fn push_word(&self, v: &mut Vec<Atom>, word: &mut String, st: St) {
        if !word.is_empty() {
            let w = self.f.measure(st.face, st.px, word);
            v.push(Atom { k: AK::Word(std::mem::take(word)), st, w, pl: 0.0, pr: 0.0 });
        }
    }

    fn atoms(&self, spans: &[Span], base: St) -> Vec<Atom> {
        let mut v: Vec<Atom> = Vec::new();
        for s in spans {
            if s.brk {
                v.push(Atom { k: AK::Br, st: base, w: 0.0, pl: 0.0, pr: 0.0 });
                continue;
            }
            if let Some(src) = &s.image {
                match load_picture(src, self.base) {
                    Some(img) => {
                        let k = docmodel::pixel_scale(src);
                        let (w, h) = (img.width() as f32 * S / k, img.height() as f32 * S / k);
                        v.push(Atom { k: AK::Pic(img, h), st: base, w, pl: 0.0, pr: 0.0 });
                    }
                    None => {
                        let st = St { face: Face::Ital, color: GREY, ..base };
                        let mut word = format!("[{}]", s.text);
                        self.push_word(&mut v, &mut word, st);
                    }
                }
                continue;
            }
            let mut st = base;
            let bold = s.bold || matches!(base.face, Face::Bold | Face::BoldItal | Face::MonoBold);
            let ital = s.italic || matches!(base.face, Face::Ital | Face::BoldItal);
            st.face = match (s.code, bold, ital) {
                (true, true, _) => Face::MonoBold,
                (true, false, _) => Face::Mono,
                (false, true, true) => Face::BoldItal,
                (false, true, false) => Face::Bold,
                (false, false, true) => Face::Ital,
                (false, false, false) => Face::Reg,
            };
            if s.code {
                st.px = base.px * 0.9;
                st.bg = Some([0xf3, 0xf4, 0xf4]);
            }
            if s.mark {
                st.bg = Some([0xff, 0xf1, 0x9c]);
            }
            if s.link.is_some() {
                st.color = LINK;
            }
            st.strike |= s.strike;
            st.under |= s.underline;
            if s.sup {
                st.px *= 0.75;
                st.rise = base.px * 0.35;
            } else if s.sub {
                st.px *= 0.75;
                st.rise = -base.px * 0.15;
            }
            let first = v.len();
            let mut word = String::new();
            for c in s.text.chars() {
                if c.is_whitespace() {
                    self.push_word(&mut v, &mut word, st);
                    if !matches!(v.last(), Some(Atom { k: AK::Space, .. })) {
                        let w = self.f.measure(st.face, st.px, " ");
                        v.push(Atom { k: AK::Space, st, w, pl: 0.0, pr: 0.0 });
                    }
                } else if is_wide(c) {
                    self.push_word(&mut v, &mut word, st);
                    let mut one = c.to_string();
                    self.push_word(&mut v, &mut one, st);
                } else {
                    word.push(c);
                }
            }
            self.push_word(&mut v, &mut word, st);
            if s.code && v.len() > first {
                let pad = 2.0 * S;
                v[first].pl = pad;
                v[first].w += pad;
                let last = v.len() - 1;
                v[last].pr = pad;
                v[last].w += pad;
            }
        }
        v
    }

    /// Breaks atoms into lines at most `max_w` wide (line height `lh`).
    fn lay(&self, atoms: Vec<Atom>, max_w: f32, st: St, lh: f32) -> Vec<Line> {
        let (asc, desc) = self.f.metrics(st.face, st.px);
        let below = (lh - (asc - desc)) / 2.0 - desc;
        let mut lines = Vec::new();
        let mut cur: Vec<(f32, Atom)> = Vec::new();
        let mut x = 0.0f32;
        let mut tall = 0.0f32;
        let mut space: Option<Atom> = None;
        let finish = |cur: &mut Vec<(f32, Atom)>, x: &mut f32, tall: &mut f32, lines: &mut Vec<Line>| {
            let h = lh.max(*tall + below);
            lines.push(Line { items: std::mem::take(cur), w: *x, h, base: h - below });
            *x = 0.0;
            *tall = 0.0;
        };
        for mut a in atoms {
            match &a.k {
                AK::Br => {
                    finish(&mut cur, &mut x, &mut tall, &mut lines);
                    space = None;
                }
                AK::Space => {
                    if !cur.is_empty() {
                        space = Some(a);
                    }
                }
                AK::Word(_) | AK::Pic(..) => {
                    if let AK::Pic(img, h) = &a.k {
                        if a.w > max_w {
                            let k = max_w / a.w;
                            a = Atom { k: AK::Pic(img.clone(), h * k), w: max_w, ..a };
                        }
                    }
                    let sw = space.as_ref().map_or(0.0, |s| s.w);
                    if !cur.is_empty() && x + sw + a.w > max_w {
                        finish(&mut cur, &mut x, &mut tall, &mut lines);
                    } else if let Some(s) = space.take() {
                        cur.push((x, s));
                        x += sw;
                    }
                    space = None;
                    match &a.k {
                        AK::Word(text) if a.w > max_w => {
                            // A word wider than the line: break it anywhere.
                            let mut chunk = String::new();
                            for c in text.chars() {
                                let mut next = chunk.clone();
                                next.push(c);
                                let w = self.f.measure(a.st.face, a.st.px, &next);
                                if x + w > max_w && !chunk.is_empty() {
                                    let cw = self.f.measure(a.st.face, a.st.px, &chunk);
                                    cur.push((x, Atom { k: AK::Word(std::mem::take(&mut chunk)), w: cw, pl: 0.0, pr: 0.0, ..a.clone() }));
                                    x += cw;
                                    finish(&mut cur, &mut x, &mut tall, &mut lines);
                                    chunk.push(c);
                                } else {
                                    chunk = next;
                                }
                            }
                            if !chunk.is_empty() {
                                let cw = self.f.measure(a.st.face, a.st.px, &chunk);
                                cur.push((x, Atom { k: AK::Word(chunk), w: cw, pl: 0.0, pr: 0.0, ..a.clone() }));
                                x += cw;
                            }
                        }
                        AK::Pic(_, h) => {
                            tall = tall.max(*h);
                            let w = a.w;
                            cur.push((x, a));
                            x += w;
                        }
                        _ => {
                            let w = a.w;
                            cur.push((x, a));
                            x += w;
                        }
                    }
                }
            }
        }
        if !cur.is_empty() || lines.is_empty() {
            finish(&mut cur, &mut x, &mut tall, &mut lines);
        }
        lines
    }

    /// Places lines at the current y (aligned left / centre / right in `w`).
    fn emit(&mut self, lines: &[Line], x: f32, w: f32, align: u8) {
        for line in lines {
            let off = match align {
                1 => ((w - line.w) / 2.0).max(0.0),
                2 => (w - line.w).max(0.0),
                _ => 0.0,
            };
            let base = self.y + line.base;
            self.first_base.get_or_insert(base);
            for (ax, a) in &line.items {
                let x0 = x + off + ax;
                let st = a.st;
                let b = base - st.rise;
                match &a.k {
                    AK::Pic(img, h) => self.ops.push(Op::Pic(x0, base - h, a.w, *h, img.clone())),
                    AK::Word(_) | AK::Space => {
                        if let Some(bg) = st.bg {
                            self.ops.push(Op::Rect(x0, b - st.px * 0.95, a.w, st.px * 1.25, bg));
                        }
                        if let AK::Word(s) = &a.k {
                            self.ops.push(Op::Text { x: x0 + a.pl, y: b, face: st.face, px: st.px, color: st.color, s: s.clone() });
                        }
                        let thick = (st.px / 16.0).max(1.0);
                        let tw = a.w - a.pl - a.pr;
                        if st.under {
                            self.ops.push(Op::Rect(x0 + a.pl, b + st.px * 0.12, tw, thick, st.color));
                        }
                        if st.strike {
                            self.ops.push(Op::Rect(x0 + a.pl, b - st.px * 0.3, tw, thick, st.color));
                        }
                    }
                    AK::Br => {}
                }
            }
            self.y += line.h;
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn para(&mut self, spans: &[Span], x: f32, w: f32, st: St, lh_mult: f32, mt: f32, mb: f32) {
        self.gap(mt);
        self.begin();
        let atoms = self.atoms(spans, st);
        let lines = self.lay(atoms, w, st, st.px * lh_mult);
        self.emit(&lines, x, w, 0);
        self.gap(mb);
    }

    /// A picture on its own, centred and shrunk to fit the width.
    fn picture_block(&mut self, img: Arc<RgbaImage>, natural_w: f32, natural_h: f32, x: f32, w: f32) {
        let k = (w / natural_w.max(1.0)).min(1.0);
        let (dw, dh) = (natural_w * k, natural_h * k);
        self.first_base.get_or_insert(self.y + dh.min(BODY_PX));
        self.ops.push(Op::Pic(x + (w - dw) / 2.0, self.y, dw, dh, img));
        self.y += dh;
    }

    fn blocks(&mut self, bs: &[Block], x: f32, w: f32, q: bool) {
        for b in bs {
            self.block(b, x, w, q);
        }
    }

    fn block(&mut self, b: &Block, x: f32, w: f32, q: bool) {
        let para_gap = if self.tight { 0.0 } else { PARA_GAP };
        match b {
            Block::Heading(h, spans) => {
                let h = (*h as usize).clamp(1, 6);
                let em = [2.25, 1.75, 1.5, 1.25, 1.0, 1.0][h - 1];
                let lhm = [1.2, 1.225, 1.43, 1.4, 1.4, 1.4][h - 1];
                let color = if h == 6 || q { GREY } else { TEXT };
                let st = St::new(Face::Bold, BODY_PX * em, color);
                self.gap(BODY_PX);
                self.begin();
                let atoms = self.atoms(spans, st);
                let lines = self.lay(atoms, w, st, st.px * lhm);
                self.emit(&lines, x, w, 0);
                if h <= 2 {
                    self.y += st.px * 0.3;
                    self.ops.push(Op::Rect(x, self.y, w, S, [0xee, 0xee, 0xee]));
                    self.y += S;
                }
                self.gap(BODY_PX);
            }
            Block::Para(spans) => {
                let st = self.body(q);
                self.para(spans, x, w, st, 1.6, para_gap, para_gap);
            }
            Block::Image { src, alt } => match load_picture(src, self.base) {
                Some(img) => {
                    self.gap(para_gap);
                    self.begin();
                    let k = docmodel::pixel_scale(src);
                    let (nw, nh) = (img.width() as f32 * S / k, img.height() as f32 * S / k);
                    self.picture_block(img, nw, nh, x, w);
                    self.gap(para_gap);
                }
                None => {
                    let st = St { face: Face::Ital, ..self.body(true) };
                    let span = Span { text: format!("[{alt}]"), ..Default::default() };
                    self.para(&[span], x, w, st, 1.6, para_gap, para_gap);
                }
            },
            Block::Code { lang, text } => {
                self.gap(15.0 * S);
                self.begin();
                match crate::diagram::is_mermaid(lang).then(|| mermaid_picture(text)).flatten() {
                    // Diagrams are drawn at 2x already: one picture pixel per page pixel.
                    Some(p) => {
                        let (nw, nh) = (p.width() as f32, p.height() as f32);
                        self.picture_block(Arc::new(p), nw, nh, x, w);
                    }
                    None => self.code_block(lang, text, x, w),
                }
                self.gap(15.0 * S);
            }
            Block::Rule => {
                self.gap(16.0 * S);
                self.begin();
                self.ops.push(Op::Rect(x, self.y, w, 2.0 * S, [0xe7, 0xe7, 0xe7]));
                self.y += 2.0 * S;
                self.gap(16.0 * S);
            }
            Block::Quote(inner) => {
                self.gap(para_gap);
                self.begin();
                self.at_top = true;
                let top = self.y;
                let pad = 19.0 * S;
                self.blocks(inner, x + pad, w - pad, true);
                self.ops.push(Op::Rect(x, top, 4.0 * S, self.y - top, BORDER));
                self.at_top = false;
                self.gap(para_gap);
            }
            Block::List { start, items } => self.list(*start, items, x, w, q),
            Block::Table { aligns, head, rows } => self.table(aligns, head, rows, x, w, q),
            Block::Term(spans) => {
                let st = St { face: Face::Bold, ..self.body(q) };
                self.para(spans, x, w, st, 1.6, para_gap, 0.0);
            }
            Block::Definition(inner) => {
                let saved = self.tight;
                self.tight = true;
                self.blocks(inner, x + 40.0 * S, w - 40.0 * S, q);
                self.tight = saved;
                self.gap(para_gap);
            }
        }
    }

    fn list(&mut self, start: Option<u64>, items: &[docmodel::Item], x: f32, w: f32, q: bool) {
        let nested = self.list_depth > 0;
        let outer_gap = if nested || self.tight { 0.0 } else { PARA_GAP };
        self.gap(outer_gap);
        let indent = 30.0 * S;
        let (cx, cw) = (x + indent, w - indent);
        let st = self.body(q);
        let px = st.px;
        let (saved_tight, depth) = (self.tight, self.list_depth);
        for (k, item) in items.iter().enumerate() {
            self.begin();
            self.at_top = true;
            self.tight = true;
            self.list_depth = depth + 1;
            let top = self.y;
            self.first_base = None;
            let mut fb = None;
            for (j, ib) in item.blocks.iter().enumerate() {
                self.block(ib, cx, cw, q);
                if j == 0 {
                    fb = self.first_base;
                }
            }
            if item.blocks.is_empty() {
                self.y += px * 1.6;
            }
            self.at_top = false;
            self.tight = saved_tight;
            self.list_depth = depth;
            let fb = fb.unwrap_or(top + px * 1.6 * 0.72);
            match (item.task, start) {
                (Some(done), _) => {
                    let size = 13.0 * S;
                    let (bx, by) = (cx - 20.0 * S, fb - px * 0.8);
                    if done {
                        self.ops.push(Op::Rect(bx, by, size, size, LINK));
                        self.ops.push(Op::Stroke(bx + size * 0.22, by + size * 0.52, bx + size * 0.42, by + size * 0.72, 1.8 * S, [255; 3]));
                        self.ops.push(Op::Stroke(bx + size * 0.42, by + size * 0.72, bx + size * 0.8, by + size * 0.28, 1.8 * S, [255; 3]));
                    } else {
                        for (rx, ry, rw, rh) in [(bx, by, size, S), (bx, by + size - S, size, S), (bx, by, S, size), (bx + size - S, by, S, size)] {
                            self.ops.push(Op::Rect(rx, ry, rw, rh, [0x99; 3]));
                        }
                    }
                }
                (None, Some(n)) => {
                    let label = format!("{}.", n + k as u64);
                    let tw = self.f.measure(Face::Reg, px, &label);
                    self.ops.push(Op::Text { x: cx - 6.0 * S - tw, y: fb, face: Face::Reg, px, color: st.color, s: label });
                }
                (None, None) => {
                    let (bx, by) = (cx - 14.0 * S, fb - px * 0.3);
                    match depth % 3 {
                        0 => self.ops.push(Op::Dot { cx: bx, cy: by, r: 2.8 * S, color: st.color, ring: false }),
                        1 => self.ops.push(Op::Dot { cx: bx, cy: by, r: 2.6 * S, color: st.color, ring: true }),
                        _ => self.ops.push(Op::Rect(bx - 2.5 * S, by - 2.5 * S, 5.0 * S, 5.0 * S, st.color)),
                    }
                }
            }
        }
        self.gap(outer_gap);
    }

    fn code_block(&mut self, lang: &str, text: &str, x: f32, w: f32) {
        use crate::highlight::{self, Tok};
        let px = BODY_PX * 0.9;
        let lh = px * 1.5;
        let (pad_x, pad_y) = (8.0 * S, 8.0 * S);
        let inner = w - 2.0 * pad_x;
        let spec = highlight::spec(lang);
        let mut state = highlight::State::default();
        // Typora's light code colours (as in the editor).
        let color = |t: Tok| -> [u8; 3] {
            match t {
                Tok::Plain => TEXT,
                Tok::Keyword => [0xa6, 0x26, 0xa4],
                Tok::Type => [0xc1, 0x84, 0x01],
                Tok::Str => [0x50, 0xa1, 0x4f],
                Tok::Number => [0x98, 0x68, 0x01],
                Tok::Comment => [0xa0, 0xa1, 0xa7],
                Tok::Tag => [0xe4, 0x56, 0x49],
                Tok::Attr => [0x40, 0x78, 0xf2],
                Tok::Meta => [0x01, 0x84, 0xbc],
                Tok::Added => [0x22, 0x86, 0x3a],
                Tok::Removed => [0xb3, 0x1d, 0x28],
            }
        };
        // Visual lines of (x, text, colour) pieces; long lines wrap.
        let mut vis: Vec<Vec<(f32, String, [u8; 3])>> = Vec::new();
        for src in text.split('\n') {
            let line = src.replace('\t', "    ");
            let segs: Vec<(String, [u8; 3])> = match &spec {
                Some(sp) => highlight::line(sp, &line, &mut state).into_iter().map(|(r, t)| (line[r].to_string(), color(t))).collect(),
                None => vec![(line.clone(), TEXT)],
            };
            let mut cur: Vec<(f32, String, [u8; 3])> = Vec::new();
            let mut cx = 0.0;
            for (s, c) in segs {
                let mut piece = String::new();
                let mut x0 = cx;
                for ch in s.chars() {
                    let cw = self.f.measure(Face::Mono, px, ch.encode_utf8(&mut [0; 4]));
                    if cx + cw > inner && cx > 0.0 {
                        if !piece.is_empty() {
                            cur.push((x0, std::mem::take(&mut piece), c));
                        }
                        vis.push(std::mem::take(&mut cur));
                        cx = 0.0;
                        x0 = 0.0;
                    }
                    piece.push(ch);
                    cx += cw;
                }
                if !piece.is_empty() {
                    cur.push((x0, piece, c));
                }
            }
            vis.push(cur);
        }
        let h = 2.0 * pad_y + vis.len() as f32 * lh;
        self.ops.push(Op::Rect(x, self.y, w, h, [0xf8, 0xf8, 0xf8]));
        let bc = [0xe7, 0xea, 0xed];
        for (rx, ry, rw, rh) in [(x, self.y, w, S), (x, self.y + h - S, w, S), (x, self.y, S, h), (x + w - S, self.y, S, h)] {
            self.ops.push(Op::Rect(rx, ry, rw, rh, bc));
        }
        let (asc, desc) = self.f.metrics(Face::Mono, px);
        let base_off = (lh - (asc - desc)) / 2.0 + asc;
        for (k, line) in vis.into_iter().enumerate() {
            let base = self.y + pad_y + k as f32 * lh + base_off;
            self.first_base.get_or_insert(base);
            for (ox, s, c) in line {
                if !s.trim().is_empty() {
                    self.ops.push(Op::Text { x: x + pad_x + ox, y: base, face: Face::Mono, px, color: c, s });
                }
            }
        }
        self.y += h;
    }

    fn table(&mut self, aligns: &[u8], head: &[Vec<Span>], rows: &[Vec<Vec<Span>>], x: f32, w: f32, q: bool) {
        let n = rows.iter().map(Vec::len).chain([head.len()]).max().unwrap_or(0);
        if n == 0 {
            return;
        }
        let (pad_x, pad_y) = (13.0 * S, 6.0 * S);
        let body = self.body(q);
        let mut all: Vec<(bool, &[Vec<Span>])> = Vec::new();
        if !head.is_empty() {
            all.push((true, head));
        }
        all.extend(rows.iter().map(|r| (false, r.as_slice())));
        let empty: Vec<Span> = Vec::new();
        let cells: Vec<(bool, Vec<Vec<Atom>>)> = all
            .iter()
            .map(|(header, r)| {
                let st = if *header { St { face: Face::Bold, ..body } } else { body };
                (*header, (0..n).map(|k| self.atoms(r.get(k).unwrap_or(&empty), st)).collect())
            })
            .collect();
        // Column widths: natural if they fit, else shared out above each column's widest word.
        let mut natural = vec![0.0f32; n];
        let mut minw = vec![0.0f32; n];
        for (_, r) in &cells {
            for (k, atoms) in r.iter().enumerate() {
                let total: f32 = atoms.iter().map(|a| a.w).sum();
                let widest = atoms.iter().map(|a| a.w).fold(0.0, f32::max);
                natural[k] = natural[k].max(total + 2.0 * pad_x);
                minw[k] = minw[k].max(widest.min(w / n as f32) + 2.0 * pad_x);
            }
        }
        let widths: Vec<f32> = if natural.iter().sum::<f32>() <= w {
            natural.clone()
        } else {
            let tmin: f32 = minw.iter().sum();
            if tmin >= w {
                minw.iter().map(|m| m * w / tmin).collect()
            } else {
                let spare: f32 = natural.iter().zip(&minw).map(|(a, b)| a - b).sum::<f32>().max(1.0);
                minw.iter().zip(&natural).map(|(m, a)| m + (a - m) * (w - tmin) / spare).collect()
            }
        };
        let tw: f32 = widths.iter().sum();
        let outer_gap = if self.tight { 0.0 } else { PARA_GAP };
        self.gap(outer_gap);
        self.begin();
        let top = self.y;
        let mut row_lines = vec![top];
        for (r, (header, rcells)) in cells.into_iter().enumerate() {
            let st = if header { St { face: Face::Bold, ..body } } else { body };
            let laid: Vec<Vec<Line>> = rcells
                .into_iter()
                .enumerate()
                .map(|(k, atoms)| self.lay(atoms, (widths[k] - 2.0 * pad_x).max(S), st, st.px * 1.6))
                .collect();
            let rh = laid.iter().map(|ls| ls.iter().map(|l| l.h).sum::<f32>()).fold(0.0, f32::max) + 2.0 * pad_y;
            // The header and every second body row are shaded (striped rows).
            let body_row = if head.is_empty() { r + 1 } else { r };
            if header || body_row % 2 == 0 {
                self.ops.push(Op::Rect(x, self.y, tw, rh, [0xf8, 0xf8, 0xf8]));
            }
            let row_y = self.y;
            let mut cx = x;
            for (k, lines) in laid.iter().enumerate() {
                self.y = row_y + pad_y;
                self.emit(lines, cx + pad_x, widths[k] - 2.0 * pad_x, aligns.get(k).copied().unwrap_or(0));
                cx += widths[k];
            }
            self.y = row_y + rh;
            row_lines.push(self.y);
        }
        let bottom = self.y;
        for ry in &row_lines {
            self.ops.push(Op::Rect(x, ry - S / 2.0, tw, S, BORDER));
        }
        let mut cx = x;
        self.ops.push(Op::Rect(cx - S / 2.0, top, S, bottom - top, BORDER));
        for cw in &widths {
            cx += cw;
            self.ops.push(Op::Rect(cx - S / 2.0, top, S, bottom - top, BORDER));
        }
        self.gap(outer_gap);
    }
}

fn fill_rect(img: &mut RgbaImage, x: f32, y: f32, w: f32, h: f32, c: [u8; 3]) {
    let (x0, y0) = (x.round().max(0.0) as i64, y.round().max(0.0) as i64);
    let (x1, y1) = (((x + w).round() as i64).min(img.width() as i64), ((y + h).round() as i64).min(img.height() as i64));
    for yy in y0..y1 {
        for xx in x0..x1 {
            img.put_pixel(xx as u32, yy as u32, image::Rgba([c[0], c[1], c[2], 255]));
        }
    }
}

fn draw_op(img: &mut RgbaImage, f: &Fonts, op: &Op) {
    match op {
        Op::Rect(x, y, w, h, c) => fill_rect(img, *x, *y, *w, *h, *c),
        Op::Text { x, y, face, px, color, s } => f.draw(img, *face, *px, *x, *y, *color, s),
        Op::Pic(x, y, w, h, pic) => {
            if *y > img.height() as f32 {
                return;
            }
            let (tw, th) = (w.round().max(1.0) as u32, h.round().max(1.0) as u32);
            let scaled;
            let src: &RgbaImage = if pic.dimensions() == (tw, th) {
                pic
            } else {
                scaled = image::imageops::resize(pic.as_ref(), tw, th, image::imageops::FilterType::Triangle);
                &scaled
            };
            let (ox, oy) = (x.round() as i64, y.round() as i64);
            for (px, py, p) in src.enumerate_pixels() {
                blend(img, ox + px as i64, oy + py as i64, [p.0[0], p.0[1], p.0[2]], p.0[3] as f32 / 255.0);
            }
        }
        Op::Dot { cx, cy, r, color, ring } => {
            let lw = S;
            let ext = r + lw + 1.0;
            for yy in (cy - ext).floor() as i64..=(cy + ext).ceil() as i64 {
                for xx in (cx - ext).floor() as i64..=(cx + ext).ceil() as i64 {
                    let d = ((xx as f32 + 0.5 - cx).powi(2) + (yy as f32 + 0.5 - cy).powi(2)).sqrt();
                    let cov = if *ring { lw / 2.0 - (d - r).abs() + 0.5 } else { r - d + 0.5 };
                    blend(img, xx, yy, *color, cov.clamp(0.0, 1.0));
                }
            }
        }
        Op::Stroke(x0, y0, x1, y1, lw, c) => {
            let (dx, dy) = (x1 - x0, y1 - y0);
            let len2 = (dx * dx + dy * dy).max(1e-6);
            for yy in (y0.min(*y1) - lw).floor() as i64..=(y0.max(*y1) + lw).ceil() as i64 {
                for xx in (x0.min(*x1) - lw).floor() as i64..=(x0.max(*x1) + lw).ceil() as i64 {
                    let (px, py) = (xx as f32 + 0.5, yy as f32 + 0.5);
                    let t = (((px - x0) * dx + (py - y0) * dy) / len2).clamp(0.0, 1.0);
                    let d = ((px - x0 - t * dx).powi(2) + (py - y0 - t * dy).powi(2)).sqrt();
                    blend(img, xx, yy, *c, (lw / 2.0 - d + 0.5).clamp(0.0, 1.0));
                }
            }
        }
    }
}

/// The whole document as one tall PNG, laid out like the formatted view
/// (Typora's "Export as Image"): 800 px of content with 40 px margins, drawn
/// at 2x (1760 px wide). Pictures taller than 32,000 pixels are cut there,
/// with a note at the bottom saying so.
pub fn to_png(md: &str, base_dir: Option<&Path>) -> Result<Vec<u8>, String> {
    let f = fonts()?;
    let doc = docmodel::parse(md, true);
    let m = MARGIN * S;
    let w = PAGE_W * S;
    let mut lay = Lay { f, base: base_dir, ops: Vec::new(), y: m, pending: 0.0, at_top: true, first_base: None, tight: false, list_depth: 0, small: false };
    lay.blocks(&doc.blocks, m, w, false);
    if !doc.notes.is_empty() {
        lay.block(&Block::Rule, m, w, false);
        lay.small = true;
        for (label, blocks) in &doc.notes {
            for (k, b) in blocks.iter().enumerate() {
                let b = match (k, b) {
                    (0, Block::Para(spans)) => {
                        let mut s = vec![Span { text: format!("{label}. "), bold: true, ..Default::default() }];
                        s.extend(spans.iter().cloned());
                        Block::Para(s)
                    }
                    _ => b.clone(),
                };
                lay.block(&b, m, w, false);
            }
        }
        lay.small = false;
    }
    let width = ((PAGE_W + 2.0 * MARGIN) * S) as u32;
    let total = (lay.y + m).ceil().max(1.0) as u64;
    let cut = total > MAX_H as u64;
    let height = if cut { MAX_H } else { total as u32 };
    let mut img = RgbaImage::from_pixel(width, height, image::Rgba([255, 255, 255, 255]));
    for op in &lay.ops {
        draw_op(&mut img, f, op);
    }
    if cut {
        // Say where (and why) the picture stops.
        let band = 64.0 * S;
        let top = height as f32 - band;
        fill_rect(&mut img, 0.0, top, width as f32, band, [255; 3]);
        fill_rect(&mut img, m, top + 8.0 * S, w, S, BORDER);
        let note = "The picture stops here: an exported image can be at most 32,000 pixels tall.";
        f.draw(&mut img, Face::Ital, 14.0 * S, m, top + 36.0 * S, GREY, note);
    }
    let rgb = image::DynamicImage::ImageRgba8(img).to_rgb8();
    let mut buf = std::io::Cursor::new(Vec::new());
    rgb.write_to(&mut buf, image::ImageFormat::Png).map_err(|e| e.to_string())?;
    Ok(buf.into_inner())
}

// ─────────────────────────────────── tests ───────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;

    /// Every kind of block the editor shows.
    const SAMPLE: &str = "# Title\n\nSome **bold**, *it*, ~~gone~~, `code`, ==mark==, H~2~O, X^2^ and a [link](https://a.b) note[^1].\n\n## Second\n\n### Third\n\n#### Fourth\n\n##### Fifth\n\n###### Sixth\n\n> A quote, café ☕\n\n- one\n  - nested\n- [x] task\n\n3. three\n4. four\n\n```rust\nfn x() { let a = 1; }\n```\n\n```mermaid\nflowchart LR\n  A --> B\n```\n\n---\n\n| a | b | c |\n|:-|:-:|-:|\n| 1 | 2 | 3 |\n| x | y | z |\n\n![pic](pic.png)\n\n![old](pic.bmp)\n\nTerm\n: Def\n\nCosts 50% & $5_x here.\n\nMath $x_1$ stays.\n\n$$\na^2 + b^2 = c^2\n$$\n\n[^1]: Footnote text.\n";

    /// A folder with the sample's pictures: a PNG and a BMP (half red, half blue).
    fn fixture() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("markcraft-export-more-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let img = RgbaImage::from_fn(40, 30, |x, _| if x < 20 { image::Rgba([200, 30, 30, 255]) } else { image::Rgba([30, 30, 200, 255]) });
        img.save(dir.join("pic.png")).unwrap();
        image::DynamicImage::ImageRgba8(img).to_rgb8().save(dir.join("pic.bmp")).unwrap();
        dir
    }

    /// A small XML well-formedness check: properly nested tags, quoted
    /// attributes and only XML's own entities.
    fn well_formed(s: &str) -> Result<(), String> {
        let check_text = |t: &str| -> Result<(), String> {
            let mut rest = t;
            while let Some(a) = rest.find('&') {
                let after = &rest[a + 1..];
                let e = after.find(';').ok_or_else(|| format!("bare & near {:?}", &after[..after.len().min(20)]))?;
                let ent = &after[..e];
                let ok = matches!(ent, "amp" | "lt" | "gt" | "quot" | "apos")
                    || ent.strip_prefix("#x").is_some_and(|h| !h.is_empty() && h.chars().all(|c| c.is_ascii_hexdigit()))
                    || ent.strip_prefix('#').is_some_and(|d| !d.is_empty() && d.chars().all(|c| c.is_ascii_digit()));
                if !ok {
                    return Err(format!("unknown entity &{ent};"));
                }
                rest = &after[e + 1..];
            }
            if t.contains('<') {
                return Err("bare <".into());
            }
            Ok(())
        };
        let mut stack: Vec<String> = Vec::new();
        let mut i = 0;
        while i < s.len() {
            let rest = &s[i..];
            if !rest.starts_with('<') {
                let j = rest.find('<').unwrap_or(rest.len());
                check_text(&rest[..j])?;
                i += j;
                continue;
            }
            for (open, close) in [("<?", "?>"), ("<!--", "-->"), ("<!", ">")] {
                if rest.starts_with(open) {
                    i += rest.find(close).ok_or("unclosed markup")? + close.len();
                    break;
                }
            }
            if i != s.len() - rest.len() {
                continue;
            }
            let end = rest.find('>').ok_or("unclosed tag")?;
            let inner = &rest[1..end];
            if let Some(name) = inner.strip_prefix('/') {
                let top = stack.pop().ok_or_else(|| format!("stray </{name}>"))?;
                if top != name.trim() {
                    return Err(format!("</{name}> closes <{top}>"));
                }
            } else {
                let self_closed = inner.ends_with('/');
                let inner = inner.trim_end_matches('/');
                let name = inner.split_whitespace().next().unwrap_or("").to_string();
                let mut attrs = inner[name.len()..].trim();
                while !attrs.is_empty() {
                    let eq = attrs.find("=\"").ok_or_else(|| format!("unquoted attribute in <{inner}>"))?;
                    let close = attrs[eq + 2..].find('"').ok_or("unclosed attribute")?;
                    check_text(&attrs[eq + 2..eq + 2 + close])?;
                    attrs = attrs[eq + 3 + close..].trim_start();
                }
                if !self_closed {
                    stack.push(name);
                }
            }
            i += end + 1;
        }
        if stack.is_empty() { Ok(()) } else { Err(format!("unclosed {stack:?}")) }
    }

    fn read(z: &mut zip::ZipArchive<std::io::Cursor<Vec<u8>>>, name: &str) -> String {
        let mut s = String::new();
        z.by_name(name).unwrap_or_else(|_| panic!("{name} missing")).read_to_string(&mut s).unwrap();
        s
    }

    fn balanced(s: &str) -> bool {
        let mut depth = 0i64;
        let mut esc = false;
        for c in s.chars() {
            match (esc, c) {
                (true, _) => esc = false,
                (false, '\\') => esc = true,
                (false, '{') => depth += 1,
                (false, '}') => depth -= 1,
                _ => {}
            }
            if depth < 0 {
                return false;
            }
        }
        depth == 0
    }

    #[test]
    fn epub_is_a_valid_book() {
        let dir = fixture();
        let bytes = to_epub(SAMPLE, "My Book", Some(&dir)).expect("epub");
        // The mimetype comes first, stored, with no extra field, so readers can sniff it.
        assert_eq!(&bytes[0..4], b"PK\x03\x04");
        assert_eq!(u16::from_le_bytes([bytes[8], bytes[9]]), 0, "stored");
        assert_eq!(u16::from_le_bytes([bytes[28], bytes[29]]), 0, "no extra field");
        assert_eq!(&bytes[30..38], b"mimetype");
        assert_eq!(&bytes[38..58], b"application/epub+zip");
        let mut z = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
        {
            let first = z.by_index(0).unwrap();
            assert_eq!(first.name().unwrap(), "mimetype");
            assert_eq!(first.compression(), zip::CompressionMethod::Stored);
        }
        let container = read(&mut z, "META-INF/container.xml");
        let opf = read(&mut z, "OEBPS/content.opf");
        let nav = read(&mut z, "OEBPS/nav.xhtml");
        let content = read(&mut z, "OEBPS/content.xhtml");
        let css = read(&mut z, "OEBPS/style.css");
        for (name, x) in [("container", &container), ("opf", &opf), ("nav", &nav), ("content", &content)] {
            well_formed(x).unwrap_or_else(|e| panic!("{name} is not well-formed: {e}\n{x}"));
        }
        assert!(container.contains("OEBPS/content.opf"));
        for want in ["<dc:title>My Book</dc:title>", "urn:uuid:", "<dc:language>en</dc:language>", "property=\"dcterms:modified\"", "properties=\"nav\"", "image/png"] {
            assert!(opf.contains(want), "OPF lacks {want}:\n{opf}");
        }
        let id = |o: &str| o.split("urn:uuid:").nth(1).unwrap()[..36].to_string();
        let mut z2 = zip::ZipArchive::new(std::io::Cursor::new(to_epub(SAMPLE, "My Book", Some(&dir)).unwrap())).unwrap();
        assert_eq!(id(&opf), id(&read(&mut z2, "OEBPS/content.opf")), "the identifier comes from the text");
        for want in ["epub:type=\"toc\"", ">Title</a>", ">Second</a>", ">Third</a>", ">Sixth</a>", "href=\"content.xhtml#h-1\""] {
            assert!(nav.contains(want), "nav lacks {want}:\n{nav}");
        }
        for want in [
            "<h1 id=\"h-1\">Title</h1>",
            "<strong>bold</strong>",
            "<hr/>",
            "<table>",
            "<blockquote>",
            "<pre><code",
            "src=\"images/img-0.png\"",
            "src=\"images/img-1.png\"",
            "src=\"images/diagram-0.png\"",
        ] {
            assert!(content.contains(want), "content lacks {want}:\n{content}");
        }
        assert!(css.contains("border-left: 4px solid #dfe2e5"));
        // The pictures are in the book, as PNGs (the BMP was converted).
        for name in ["OEBPS/images/img-0.png", "OEBPS/images/img-1.png", "OEBPS/images/diagram-0.png"] {
            let mut data = Vec::new();
            z.by_name(name).unwrap_or_else(|_| panic!("{name} missing")).read_to_end(&mut data).unwrap();
            assert!(image::load_from_memory_with_format(&data, image::ImageFormat::Png).is_ok(), "{name} is a PNG");
        }
    }

    #[test]
    fn xhtml_fixes_html() {
        let (x, heads) = to_xhtml(
            "<h2>A &amp; B &nbsp;</h2><p>x & y <br> <img src=\"gone.png\" alt=\"g\"> <input type=checkbox disabled checked> <b>open</p>",
            &mut |_| ImgFix::Missing,
        );
        well_formed(&x).unwrap_or_else(|e| panic!("{e}: {x}"));
        for want in ["<br/>", "disabled=\"disabled\"", "type=\"checkbox\"", "&#160;", "<em>[g]</em>", "<b>open</b></p>", "x &amp; y"] {
            assert!(x.contains(want), "missing {want} in {x}");
        }
        assert_eq!(heads, vec![(2, "h-1".to_string(), "A &amp; B &#160;".to_string())]);
    }

    #[test]
    fn latex_escapes_text_but_not_math() {
        let tex = to_latex(SAMPLE, "t");
        for want in [
            "\\documentclass",
            "\\begin{document}",
            "\\end{document}",
            "\\title{Title}",
            "\\maketitle",
            "\\subsection{Second}",
            "\\subparagraph{Sixth}",
            "50\\% \\& \\$5\\_x",
            "Math $x_1$ stays.",
            "$$\na^2 + b^2 = c^2\n$$",
            "\\textbf{bold}",
            "\\emph{it}",
            "\\sout{gone}",
            "\\texttt{code}",
            "\\textsubscript{2}",
            "\\textsuperscript{2}",
            "\\href{https://a.b}{link}",
            "\\footnote{Footnote text.}",
            "\\begin{quote}",
            "\\item[$\\boxtimes$]",
            "\\begin{enumerate}\n\\setcounter{enumi}{2}",
            "\\begin{lstlisting}\nfn x() { let a = 1; }\n\\end{lstlisting}",
            "\\begin{tabular}{|l|c|r|}",
            "\\textbf{a} & \\textbf{b} & \\textbf{c} \\\\",
            "\\includegraphics{pic.png}",
            "\\begin{description}\n\\item[{Term}] Def",
        ] {
            assert!(tex.contains(want), "missing {want:?} in:\n{tex}");
        }
        assert_eq!(tex.matches("\\begin{itemize}").count(), 2, "nested list");
        assert!(!tex.contains(PH_OPEN), "every placeholder restored");
        assert!(balanced(&tex), "braces balance");
        // Every special character, and math-like text inside code stays text.
        let t = to_latex("a # b ~ c ^ d \\ e { f } g\n\n`$x$` and $y$\n", "");
        assert!(t.contains("a \\# b \\textasciitilde{} c \\textasciicircum{} d \\textbackslash{} e \\{ f \\} g"), "{t}");
        assert!(t.contains("\\texttt{\\$x\\$} and $y$"), "{t}");
    }

    #[test]
    fn rtf_has_every_part() {
        let dir = fixture();
        let rtf = to_rtf(SAMPLE, Some(&dir));
        assert!(rtf.starts_with("{\\rtf1"));
        assert!(balanced(&rtf), "braces balance");
        assert!(rtf.is_ascii(), "non-ASCII is escaped");
        for want in [
            "{\\fonttbl",
            "{\\colortbl",
            "\\b\\fs50 {Title}",
            "{\\b bold}",
            "{\\i it}",
            "{\\strike gone}",
            "\\f1\\fs20",
            "HYPERLINK \"https://a.b\"",
            "\\u8226?\\tab {one}",
            "\\u9702?\\tab {nested}",
            "3.\\tab {three}",
            "\\u9745?",
            "caf\\u233?",
            "\\u9749?",
            "\\trowd",
            "\\cellx",
            "\\row",
            "\\pngblip",
            "\\brdrl",
            "{Footnote text.}",
        ] {
            assert!(rtf.contains(want), "missing {want:?}");
        }
        assert!(rtf.matches("\\pngblip").count() >= 3, "two pictures and the diagram");
    }

    #[test]
    fn png_is_the_formatted_page() {
        let dir = fixture();
        let short = image::load_from_memory(&to_png("# Hi\n\nHello.", None).expect("png")).unwrap().to_rgb8();
        let long = image::load_from_memory(&to_png(SAMPLE, Some(&dir)).expect("png")).unwrap().to_rgb8();
        assert_eq!(short.width(), 1760);
        assert_eq!(long.width(), 1760);
        assert!(long.height() > short.height() + 1000, "{} vs {}", long.height(), short.height());
        let dark = |img: &image::RgbImage| img.pixels().filter(|p| p.0.iter().all(|&c| c < 128)).count();
        assert!(dark(&short) > 500, "the text is drawn");
        assert!(dark(&long) > dark(&short) * 5);
        // The picture is in there, scaled 2x (40x30 → 80x60, half of it red).
        let red = long.pixels().filter(|p| p.0 == [200, 30, 30]).count();
        assert!(red > 1500, "picture drawn ({red} red pixels)");
        // The margins stay white.
        assert!((0..short.height()).all(|y| short.get_pixel(10, y).0 == [255, 255, 255]));
    }

    #[test]
    fn png_is_cut_at_32000_pixels() {
        let md = "A line of text.\n\n".repeat(600);
        let img = image::load_from_memory(&to_png(&md, None).unwrap()).unwrap().to_rgb8();
        assert_eq!(img.height(), MAX_H);
        // The note at the bottom is drawn.
        assert!((MAX_H - 120..MAX_H).any(|y| (80..800).any(|x| img.get_pixel(x, y).0[0] < 200)));
    }
}
