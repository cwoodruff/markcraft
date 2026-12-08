//! Mermaid diagrams (flowcharts, sequence, class, state, ER, Gantt, pie,
//! mind maps, C4 Context / Container / Component / Dynamic / Deployment and
//! the rest of https://mermaid.js.org) drawn as pictures, with no browser.
//!
//! The drawing is done by the merman library, off the window's thread: the
//! editor asks [`Diagrams::get`] for a diagram each frame and shows a
//! "Drawing…" placeholder (or the block's previous picture) until it's ready.

use eframe::egui;
use std::collections::HashMap;
use std::sync::mpsc;

/// Pixels per point the diagram is drawn at, so it stays sharp on Retina screens.
const SCALE: f32 = 2.0;
/// Widest and tallest a diagram is drawn (points); bigger ones are shrunk to fit.
const MAX_W: u32 = 1600;
const MAX_H: u32 = 4000;

/// A diagram drawn as an RGBA picture.
pub struct Picture {
    /// Size in pixels.
    pub px: [usize; 2],
    pub rgba: Vec<u8>,
}

impl Picture {
    /// Natural size in points.
    pub fn size(&self) -> [f32; 2] {
        [self.px[0] as f32 / SCALE, self.px[1] as f32 / SCALE]
    }
}

/// Typora's own Mermaid settings (its `mermaidAPI.initialize` options in
/// TypeMark/appsrc/window/frame.js): sans-serif text, flowcharts fitted to
/// the width, sequence diagrams at natural size with 8px margins, Gantt
/// padding 75/20, and the "dark" theme with a dark app theme.
fn typora_init(dark: bool) -> String {
    let theme = if dark { "dark" } else { "default" };
    format!(
        "%%{{init: {{\"theme\": \"{theme}\", \"fontFamily\": \"sans-serif\", \"securityLevel\": \"strict\", \
\"flowchart\": {{\"htmlLabels\": true, \"useMaxWidth\": true}}, \
\"sequence\": {{\"useMaxWidth\": false, \"diagramMarginX\": 8, \"diagramMarginY\": 8, \"boxMargin\": 8}}, \
\"gantt\": {{\"leftPadding\": 75, \"rightPadding\": 20}}}}}}%%\n"
    )
}

/// The background a dark diagram is drawn on (Typora's Night theme, `--bg-color: #363B40`).
pub const DARK_BG: [u8; 3] = [0x36, 0x3b, 0x40];

/// A block's text with Typora's settings in front (the block's own
/// `%%{init}%%`, if it has one, comes after and wins).
pub fn with_typora_settings(source: &str, dark: bool) -> String {
    format!("{}{source}", typora_init(dark))
}

/// Draws one Mermaid diagram (its text, without the ``` fences).
pub fn draw(source: &str) -> Result<Picture, String> {
    let bytes = png(source)?;
    let img = image::load_from_memory(&bytes).map_err(|e| e.to_string())?.to_rgba8();
    let (w, h) = img.dimensions();
    Ok(Picture { px: [w as usize, h as usize], rgba: img.into_raw() })
}

/// A Mermaid diagram as SVG text (for HTML export).
pub fn svg(source: &str) -> Result<String, String> {
    let s = source.to_string();
    std::panic::catch_unwind(move || merman::Renderer::new().render_svg(&s).map(|o| o.svg().to_string()).map_err(|e| tidy_error(&e.to_string())))
        .unwrap_or_else(|_| Err("The diagram couldn't be drawn.".into()))
}

/// Swaps every ```mermaid block for a picture of its diagram (saved as a PNG
/// in `dir`), for PDF and Word export. Blocks that can't be drawn stay code.
pub fn into_pictures(blocks: &mut [crate::docmodel::Block], dir: &std::path::Path, n: &mut usize) {
    use crate::docmodel::Block;
    for b in blocks {
        match b {
            Block::Code { lang, text } if is_mermaid(lang) => {
                let src = text.clone();
                let Ok(Ok(bytes)) = std::panic::catch_unwind(move || png(&with_typora_settings(&src, false))) else { continue };
                let path = dir.join(format!("diagram-{n}.png"));
                if std::fs::create_dir_all(dir).is_ok() && std::fs::write(&path, bytes).is_ok() {
                    *b = Block::Image { src: path.to_string_lossy().into_owned(), alt: "Diagram".into() };
                    *n += 1;
                }
            }
            Block::Quote(inner) | Block::Definition(inner) => into_pictures(inner, dir, n),
            Block::List { items, .. } => {
                for it in items {
                    into_pictures(&mut it.blocks, dir, n);
                }
            }
            _ => {}
        }
    }
}

/// A fresh folder for one export's diagram pictures (delete it afterwards).
pub fn export_dir() -> std::path::PathBuf {
    let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    std::env::temp_dir().join(format!("markcraft-diagrams-{}-{t}", std::process::id()))
}

/// A Mermaid diagram as PNG bytes, drawn at twice its size.
fn png(source: &str) -> Result<Vec<u8>, String> {
    use merman::svg::export::{RasterFitBox, RasterOptions};
    if source.trim().is_empty() {
        return Err("The diagram is empty.".into());
    }
    let mut options = RasterOptions::default()
        .with_scale(SCALE)
        .with_fit_to(RasterFitBox::contain(MAX_W, MAX_H))
        .with_matte(if source.starts_with(&typora_init(true)) { "#363b40" } else { "white" });
    if let Some(fonts) = fonts() {
        options = options.with_font_context(fonts.clone());
    }
    let request = merman::PngRequest { svg: Default::default(), options };
    let out = merman::Renderer::new()
        .render_png_with(source, request, merman::OperationControl::new())
        .map_err(|e| tidy_error(&e.to_string()))?;
    Ok(out.bytes().to_vec())
}

/// The computer's fonts, looked up once (finding them takes a moment).
fn fonts() -> Option<&'static merman::svg::export::NativeFontContext> {
    static FONTS: std::sync::OnceLock<Option<merman::svg::export::NativeFontContext>> = std::sync::OnceLock::new();
    FONTS
        .get_or_init(|| merman::svg::export::NativeFontOptions::default().with_system_fonts(true).load(&merman::OperationControl::new()).ok())
        .as_ref()
}

/// The first line of an error, without the library's internal prefixes.
fn tidy_error(e: &str) -> String {
    let line = e.lines().find(|l| !l.trim().is_empty()).unwrap_or("The diagram couldn't be drawn.");
    let line = line.trim();
    if line.len() > 160 { format!("{}…", &line[..line.floor_char_boundary(160)]) } else { line.to_string() }
}

/// The code-block languages drawn as Mermaid diagrams.
pub fn is_mermaid(lang: &str) -> bool {
    lang.eq_ignore_ascii_case("mermaid") || lang.eq_ignore_ascii_case("mmd")
}

/// What the editor knows about one diagram.
pub enum State {
    Drawing,
    Ready { tex: egui::TextureHandle, size: [f32; 2] },
    Failed(String),
}

/// Diagrams drawn so far, by their text, plus the one being drawn.
#[derive(Default)]
pub struct Diagrams {
    done: HashMap<String, State>,
    /// The diagram being drawn in the background, and where its result arrives.
    busy: Option<(String, mpsc::Receiver<Result<Picture, String>>)>,
    /// Each block's last finished diagram (by block number), shown while an
    /// edited version is drawn so the page doesn't jump.
    last: Vec<String>,
}

impl Diagrams {
    /// Collects a finished diagram and starts the next one the document needs.
    pub fn update(&mut self, ctx: &egui::Context, wanted: &[String]) {
        if let Some((src, rx)) = &self.busy {
            match rx.try_recv() {
                Ok(r) => {
                    let st = match r {
                        Ok(p) => {
                            let img = egui::ColorImage::from_rgba_unmultiplied(p.px, &p.rgba);
                            let tex = ctx.load_texture(format!("mermaid-{}", self.done.len()), img, egui::TextureOptions::LINEAR);
                            State::Ready { tex, size: p.size() }
                        }
                        Err(e) => State::Failed(e),
                    };
                    self.done.insert(src.clone(), st);
                    self.busy = None;
                }
                Err(mpsc::TryRecvError::Empty) => {}
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.done.insert(src.clone(), State::Failed("The diagram couldn't be drawn.".into()));
                    self.busy = None;
                }
            }
        }
        // Remember each block's latest finished diagram.
        self.last.resize(wanted.len(), String::new());
        for (k, w) in wanted.iter().enumerate() {
            if matches!(self.done.get(w), Some(State::Ready { .. } | State::Failed(_))) {
                self.last[k] = w.clone();
            }
        }
        if self.busy.is_none() {
            if let Some(src) = wanted.iter().find(|w| !self.done.contains_key(*w)) {
                let (tx, rx) = mpsc::channel();
                let s = src.clone();
                let c = ctx.clone();
                std::thread::spawn(move || {
                    // A broken diagram must never take the editor down with it.
                    let r = std::panic::catch_unwind(|| draw(&s)).unwrap_or_else(|_| Err("The diagram couldn't be drawn.".into()));
                    let _ = tx.send(r);
                    c.request_repaint();
                });
                self.busy = Some((src.clone(), rx));
            }
        }
        // Forget diagrams no longer in the document (keeping a few for undo).
        if self.done.len() > wanted.len() + 24 {
            let keep: std::collections::HashSet<&String> = wanted.iter().chain(self.last.iter()).collect();
            self.done.retain(|k, _| keep.contains(k));
        }
    }

    /// What to show for block number `k`, whose text is `src`: its diagram,
    /// or the block's previous one while the new one is drawn.
    pub fn get(&self, k: usize, src: &str) -> &State {
        static DRAWING: State = State::Drawing;
        match self.done.get(src) {
            Some(s) => s,
            None => self.last.get(k).and_then(|l| self.done.get(l)).filter(|s| matches!(s, State::Ready { .. })).unwrap_or(&DRAWING),
        }
    }

    pub fn is_busy(&self) -> bool {
        self.busy.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exports_include_diagrams() {
        let md = "# T\n\n```mermaid\nflowchart LR\n  A --> B\n```\n\n> ```mermaid\n> C4Context\n>   Person(p, \"P\")\n> ```\n";
        let html = crate::export::to_html(md, "T");
        assert!(html.contains("<figure class=\"mermaid\"><svg"), "HTML gets the diagram as SVG");
        let mut doc = crate::docmodel::parse(md, false);
        let dir = export_dir();
        let mut n = 0;
        into_pictures(&mut doc.blocks, &dir, &mut n);
        assert_eq!(n, 2, "both diagrams, the one in a quote too");
        assert!(matches!(&doc.blocks[1], crate::docmodel::Block::Image { src, .. } if std::path::Path::new(src).is_file()));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn typora_settings_apply_and_dark_draws_dark() {
        let src = "flowchart LR\n  Write --> Share";
        let light = draw(&with_typora_settings(src, false)).expect("light");
        let dark = draw(&with_typora_settings(src, true)).expect("dark");
        let mean = |p: &Picture| p.rgba.chunks(4).map(|c| c[0] as u64 + c[1] as u64 + c[2] as u64).sum::<u64>() / (p.rgba.len() as u64 / 4);
        assert!(mean(&dark) + 200 < mean(&light), "dark {} light {}", mean(&dark), mean(&light));
        // A block's own settings still win.
        assert!(draw(&with_typora_settings("%%{init: {\"theme\": \"forest\"}}%%\nflowchart LR\n  A --> B", false)).is_ok());
    }

    #[test]
    fn finds_mermaid_blocks() {
        let doc = "# T\n\n```mermaid\ngraph TD\n  A-->B\n```\n\n```rust\nfn x() {}\n```\n\n~~~~ Mermaid\nC4Context\n  title X\n~~~~\n";
        assert_eq!(crate::live::mermaid_blocks(doc), vec!["graph TD\n  A-->B".to_string(), "C4Context\n  title X".to_string()]);
    }

    #[test]
    fn draws_flowcharts_and_c4() {
        let flow = draw("flowchart LR\n  Write --> Preview --> Share").expect("flowchart");
        assert!(flow.px[0] > 100 && flow.px[1] > 20);
        let c4 = "C4Context\n  title Online shop\n  Person(customer, \"Customer\", \"Buys things\")\n  System(shop, \"Shop\", \"Sells things\")\n  System_Ext(pay, \"Payments\", \"Takes the money\")\n  Rel(customer, shop, \"Orders from\")\n  Rel(shop, pay, \"Charges with\", \"HTTPS\")\n";
        let p = draw(c4).expect("C4 context");
        assert!(p.px[0] > 200 && p.px[1] > 200, "{:?}", p.px);
        // Not a blank picture: some pixels aren't white.
        assert!(p.rgba.chunks(4).any(|c| c[0] < 200));
        let c = draw("C4Container\n  title Shop\n  Container(web, \"Web app\", \"Rust\", \"Pages\")\n  ContainerDb(db, \"Database\", \"SQL\")\n  Rel(web, db, \"Reads\")\n").expect("C4 container");
        assert!(c.px[1] > 100);
        let t = std::time::Instant::now();
        draw("flowchart TD\n  X --> Y").unwrap();
        eprintln!("one more diagram took {:?}", t.elapsed());
        assert!(draw("flowchart LR\n  A -->").is_err() || draw("not a diagram at all").is_err());
    }
}
