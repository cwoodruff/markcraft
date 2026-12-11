//! The folder opened with File > Open Folder, shown in the sidebar as a list
//! of articles: each file's title with a short preview of its text.

use crate::live::Palette;
use eframe::egui;
use egui::{Align2, CornerRadius, FontFamily, FontId, Pos2, Sense, Stroke, Vec2};
use std::path::{Path, PathBuf};

#[derive(Clone)]
pub struct Article {
    /// File name without the extension.
    pub title: String,
    /// The extension, e.g. ".md", shown faintly after the title.
    pub ext: String,
    pub path: PathBuf,
    /// The first words of the file, without Markdown marks.
    pub preview: String,
}

#[derive(Clone)]
pub struct Folder {
    pub name: String,
    pub articles: Vec<Article>,
    /// The folder couldn't be read: usually macOS privacy protection (OneDrive,
    /// iCloud, Documents…) when the app hasn't been given access yet.
    pub blocked: bool,
}

const EXTS: &[&str] = &["md", "markdown", "mdown", "mkd", "mdx", "txt"];
const SKIP: &[&str] = &["node_modules", "target", "build", "dist"];

pub fn scan(dir: &Path) -> Folder {
    scan_depth(dir, 6)
}

/// Only the Markdown files directly in `dir` (not its subfolders).
pub fn scan_flat(dir: &Path) -> Folder {
    scan_depth(dir, 0)
}

fn scan_depth(dir: &Path, max_depth: usize) -> Folder {
    let mut articles = Vec::new();
    let mut budget = 5000;
    let blocked = match std::fs::read_dir(dir) {
        Ok(_) => false,
        Err(e) => {
            debug_log(&format!("can't list {}: {e}", dir.display()));
            true
        }
    };
    walk(dir, 0, max_depth, &mut budget, &mut articles);
    articles.sort_by(|a, b| natural_key(&a.title).cmp(&natural_key(&b.title)));
    let name = dir.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| dir.display().to_string());
    Folder { name, articles, blocked }
}

/// An entry for one file (used when its folder can't be listed).
pub fn article_for(path: &Path) -> Option<Article> {
    let ext = path.extension()?.to_string_lossy().to_lowercase();
    let title = path.file_stem()?.to_string_lossy().to_string();
    Some(Article { title, ext: format!(".{ext}"), preview: preview_of(path), path: path.to_path_buf() })
}

/// Testing aid: with MW_LOG=/path/file, appends a line to that file.
fn debug_log(msg: &str) {
    if let Some(p) = std::env::var_os("MW_LOG") {
        use std::io::Write;
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(p) {
            let _ = writeln!(f, "{msg}");
        }
    }
}

/// Sorts "2 x" before "10 x".
fn natural_key(s: &str) -> (u64, String) {
    let digits: String = s.trim_start().chars().take_while(|c| c.is_ascii_digit()).collect();
    (digits.parse().unwrap_or(u64::MAX), s.to_lowercase())
}

fn walk(dir: &Path, depth: usize, max_depth: usize, budget: &mut usize, out: &mut Vec<Article>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        if *budget == 0 {
            return;
        }
        *budget -= 1;
        let name = e.file_name().to_string_lossy().to_string();
        if name.starts_with('.') {
            continue;
        }
        let path = e.path();
        if e.file_type().map(|t| t.is_dir()).unwrap_or(false) {
            if depth < max_depth && !SKIP.contains(&name.as_str()) {
                walk(&path, depth + 1, max_depth, budget, out);
            }
            continue;
        }
        let ext = path.extension().map(|x| x.to_string_lossy().to_lowercase()).unwrap_or_default();
        if !EXTS.contains(&ext.as_str()) {
            continue;
        }
        let title = path.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or(name);
        out.push(Article { title, ext: format!(".{ext}"), preview: preview_of(&path), path });
    }
}

/// The first ~200 characters of a file with Markdown marks removed.
pub fn preview_of(path: &Path) -> String {
    use std::io::Read;
    let mut buf = vec![0u8; 2400];
    let n = std::fs::File::open(path).and_then(|mut f| f.read(&mut buf)).unwrap_or(0);
    buf.truncate(n);
    let text = String::from_utf8_lossy(&buf);
    // Front matter and a [toc] line aren't the article's text.
    let text = crate::live::strip_front_matter(&text);
    // Equations aren't readable as a preview: $$ blocks are left out and
    // inline $…$ shows as "…".
    let text = crate::live::map_math(text, &mut |_, display| if display { String::new() } else { "…".into() });
    let mut out = String::new();
    for line in text.lines() {
        let l = line.trim().trim_start_matches(['#', '>', '-', '*', '+', '|']).trim();
        if l.is_empty() || l.starts_with("```") || crate::live::is_hr(line) || crate::live::is_toc(line) {
            continue;
        }
        let cleaned: String = l.chars().filter(|c| !matches!(c, '*' | '_' | '`' | '[' | ']' | '|')).collect();
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(cleaned.trim());
        if out.chars().count() > 200 {
            break;
        }
    }
    out
}

/// Cuts `s` so it fits in `width`, adding "…" when shortened.
fn fit(ui: &egui::Ui, s: &str, font: &FontId, width: f32) -> String {
    let w = |t: &str| ui.ctx().fonts_mut(|f| t.chars().map(|c| f.glyph_width(font, c)).sum::<f32>());
    if w(s) <= width {
        return s.to_string();
    }
    let mut out: String = s.to_string();
    while !out.is_empty() && w(&format!("{out}…")) > width {
        out.pop();
    }
    format!("{}…", out.trim_end())
}

/// Splits `s` into at most `max` lines that fit `width`.
fn wrap_lines(ui: &egui::Ui, s: &str, font: &FontId, width: f32, max: usize) -> Vec<String> {
    let w = |t: &str| ui.ctx().fonts_mut(|f| t.chars().map(|c| f.glyph_width(font, c)).sum::<f32>());
    let mut lines: Vec<String> = Vec::new();
    let mut cur = String::new();
    for word in s.split_whitespace() {
        let next = if cur.is_empty() { word.to_string() } else { format!("{cur} {word}") };
        if w(&next) <= width || cur.is_empty() {
            cur = next;
        } else {
            lines.push(std::mem::take(&mut cur));
            cur = word.to_string();
            if lines.len() == max {
                return lines;
            }
        }
    }
    if !cur.is_empty() && lines.len() < max {
        lines.push(cur);
    }
    lines
}

/// The article list. Returns the file that was clicked.
/// With `scroll_to_current`, the open file is scrolled into view.
/// `mark(path)` gives a file's git mark (a letter, its colour and what it
/// means), shown at the right of its title.
pub fn articles_ui(
    ui: &mut egui::Ui,
    folder: &Folder,
    current: Option<&Path>,
    p: &Palette,
    scroll_to_current: bool,
    mark: &dyn Fn(&Path) -> Option<(&'static str, egui::Color32, &'static str)>,
) -> Option<PathBuf> {
    let mut clicked = None;
    let title_font = FontId::new(14.0, FontFamily::Name("bold".into()));
    let ext_font = FontId::new(13.0, FontFamily::Proportional);
    let body_font = FontId::new(12.5, FontFamily::Proportional);
    let width = ui.available_width();
    for a in &folder.articles {
        let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, 88.0), Sense::click());
        let on = current == Some(a.path.as_path());
        if on && scroll_to_current {
            ui.scroll_to_rect(rect, Some(egui::Align::Center));
        }
        let painter = ui.painter_at(rect);
        if on {
            painter.rect_filled(rect, CornerRadius::ZERO, p.selected);
        } else if resp.hovered() {
            painter.rect_filled(rect, CornerRadius::ZERO, p.selected.gamma_multiply(0.5));
        }
        painter.hline(rect.x_range(), rect.bottom() - 0.5, Stroke::new(1.0, p.border));
        let x = rect.left() + 24.0;
        let m = mark(&a.path);
        let inner = rect.width() - 24.0 - if m.is_some() { 30.0 } else { 12.0 };
        let mut tip = a.path.display().to_string();
        if let Some((letter, color, what)) = m {
            painter.text(Pos2::new(rect.right() - 16.0, rect.top() + 24.0), Align2::RIGHT_CENTER, letter, FontId::new(12.0, FontFamily::Name("bold".into())), color);
            tip = format!("{tip}\n{what}");
        }
        let ext_w = ui.ctx().fonts_mut(|f| a.ext.chars().map(|c| f.glyph_width(&ext_font, c)).sum::<f32>());
        let title = fit(ui, &a.title, &title_font, inner - ext_w - 2.0);
        let tr = painter.text(Pos2::new(x, rect.top() + 24.0), Align2::LEFT_CENTER, &title, title_font.clone(), p.heading);
        if !title.ends_with('…') {
            painter.text(Pos2::new(tr.right() + 1.0, rect.top() + 24.0), Align2::LEFT_CENTER, &a.ext, ext_font.clone(), p.faint);
        }
        let lines = wrap_lines(ui, &a.preview, &body_font, inner, 2);
        for (i, l) in lines.iter().enumerate() {
            let text = if i == 1 { fit(ui, l, &body_font, inner) } else { l.clone() };
            painter.text(
                Pos2::new(x, rect.top() + 47.0 + i as f32 * 18.0),
                Align2::LEFT_CENTER,
                text,
                body_font.clone(),
                p.muted,
            );
        }
        if resp.on_hover_text(tip).clicked() {
            clicked = Some(a.path.clone());
        }
    }
    clicked
}
