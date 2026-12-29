//! Find and Replace, the sidebar's folder Search, Open Quickly, File ▸ Open
//! Recent, Auto Save with draft recovery, and pictures added by drag-and-drop
//! or paste.

use crate::line_endings::Endings;
use crate::menu::Cmd;
use crate::question::ShowBox;
use crate::safe_write::{CRLF_NOTE, Holds, LEFT, UNFINISHED};
use crate::{App, Doc, Tab, find};
use eframe::egui;
use egui::{Align, Align2, Color32, FontId, Id, Key, Pos2, Rect, Sense, Shape, Stroke, Vec2};
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::mpsc;

/// A quick fingerprint of a text, to notice changes.
pub fn text_hash(s: &str) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    s.hash(&mut h);
    h.finish()
}

// ------------------------------------------------------------ find & replace

/// The Find and Replace bar (⌘F / ⌥⌘F), like Typora's search panel.
#[derive(Default)]
pub struct FindUi {
    pub open: bool,
    pub replace: bool,
    pub q: find::Query,
    pub with: String,
    /// Matches in the document (char ranges), and which one is selected.
    pub hits: Vec<(usize, usize)>,
    pub current: Option<usize>,
    pub error: Option<String>,
    /// The text and query the matches were found for.
    seen: Option<(u64, find::Query)>,
    /// Put the keyboard in the search box on the next frame.
    focus: bool,
}

/// Typora's colours for matches (`.md-search-hit { background-color: rgba(248,192,116,.3) }`)
/// and for the selected one (its themes' `--search-select-bg-color: #428bca`).
pub fn hit_colors(dark: bool) -> (Color32, Color32) {
    let hit = Color32::from_rgba_unmultiplied(248, 192, 116, if dark { 110 } else { 77 });
    let cur = Color32::from_rgba_unmultiplied(0x42, 0x8b, 0xca, if dark { 150 } else { 110 });
    (hit, cur)
}

/// The rectangles covering chars `a..b` of an editor's text (two when the
/// range wraps onto the next row).
pub fn range_rects(o: &egui::text_edit::TextEditOutput, a: usize, b: usize) -> Vec<Rect> {
    let off = o.galley_pos.to_vec2();
    let ra = o.galley.pos_from_cursor(egui::text::CCursor::new(a)).translate(off);
    let rb = o.galley.pos_from_cursor(egui::text::CCursor::new(b)).translate(off);
    if (ra.top() - rb.top()).abs() < 1.0 {
        return vec![Rect::from_min_max(ra.left_top(), Pos2::new(rb.left().max(ra.left() + 2.0), ra.bottom()))];
    }
    let right = o.galley_pos.x + o.galley.rect.width();
    vec![
        Rect::from_min_max(ra.left_top(), Pos2::new(right, ra.bottom())),
        Rect::from_min_max(Pos2::new(o.galley_pos.x, rb.top()), rb.left_bottom()),
    ]
}

/// Shapes marking find matches (under the text). Only matches near the
/// visible part are drawn.
pub fn hit_shapes(o: &egui::text_edit::TextEditOutput, hits: &[(usize, usize)], current: Option<usize>, clip: Rect, dark: bool) -> Vec<Shape> {
    let (hit, cur) = hit_colors(dark);
    let mut out = Vec::new();
    let off = o.galley_pos.to_vec2();
    let near = clip.expand2(Vec2::new(0.0, 200.0));
    for (k, &(a, b)) in hits.iter().enumerate() {
        let top = o.galley.pos_from_cursor(egui::text::CCursor::new(a)).translate(off);
        if top.bottom() < near.top() {
            continue;
        }
        if top.top() > near.bottom() {
            break;
        }
        for r in range_rects(o, a, b) {
            out.push(Shape::rect_filled(r.expand2(Vec2::new(1.0, -1.0)), 2.0, if Some(k) == current { cur } else { hit }));
        }
    }
    out
}

/// A wavy red line under each misspelled word.
pub fn squiggle_shapes(o: &egui::text_edit::TextEditOutput, ranges: &[(usize, usize)], clip: Rect) -> Vec<Shape> {
    let red = Color32::from_rgb(0xe0, 0x3c, 0x31);
    let mut out = Vec::new();
    let off = o.galley_pos.to_vec2();
    let near = clip.expand2(Vec2::new(0.0, 100.0));
    for &(a, b) in ranges {
        let top = o.galley.pos_from_cursor(egui::text::CCursor::new(a)).translate(off);
        if top.bottom() < near.top() || top.top() > near.bottom() {
            continue;
        }
        for r in range_rects(o, a, b) {
            if r.width() < 3.0 {
                continue;
            }
            let y = r.bottom() - 3.0;
            let mut pts = Vec::new();
            let mut x = r.left();
            let mut up = true;
            while x <= r.right() {
                pts.push(Pos2::new(x, if up { y - 1.2 } else { y + 1.2 }));
                x += 2.5;
                up = !up;
            }
            if pts.len() > 1 {
                out.push(Shape::line(pts, Stroke::new(1.1, red)));
            }
        }
    }
    out
}

impl App {
    /// Finds the matches again when the text or the query changed.
    pub(crate) fn find_refresh(&mut self) {
        if !self.find.open {
            return;
        }
        let key = (text_hash(&self.text), self.find.q.clone());
        if self.find.seen.as_ref() == Some(&key) {
            return;
        }
        self.find.seen = Some(key);
        match find::matches(&self.text, &self.find.q) {
            Ok(h) => {
                self.find.hits = h;
                self.find.error = None;
            }
            Err(e) => {
                self.find.hits.clear();
                self.find.error = Some(e);
            }
        }
        if self.find.hits.is_empty() {
            self.find.current = None;
        } else if let Some(c) = self.find.current {
            self.find.current = Some(c.min(self.find.hits.len() - 1));
        }
    }

    /// Edit ▸ Find… (and Replace…): opens the bar with the selection to look for.
    pub(crate) fn open_find(&mut self, ctx: &egui::Context, replace: bool) {
        let sel = self.selected_text(ctx);
        if !sel.is_empty() && !sel.contains('\n') && sel.chars().count() <= 200 {
            self.find.q.text = sel;
        }
        self.find.replace = replace || (self.find.open && self.find.replace);
        self.find.open = true;
        self.find.focus = true;
        self.find.seen = None;
        self.find_refresh();
        // Start at the match at or after the cursor.
        let at = self.last_selection.map(|s| s.1).or(self.last_cursor.map(|c| c.1)).unwrap_or(0);
        self.find.current = self.find.hits.iter().position(|h| h.0 >= at).or((!self.find.hits.is_empty()).then_some(0));
        if let Some(i) = self.find.current {
            self.select_range(ctx, self.find.hits[i].0, self.find.hits[i].1, false);
        }
    }

    /// Find Next / Find Previous (⌘G / ⇧⌘G, Enter / Shift-Enter in the box).
    pub(crate) fn find_step(&mut self, ctx: &egui::Context, forward: bool) {
        if !self.find.open {
            self.open_find(ctx, false);
            return;
        }
        self.find_refresh();
        let n = self.find.hits.len();
        if n == 0 {
            return;
        }
        let i = match self.find.current {
            Some(c) if forward => (c + 1) % n,
            Some(c) => (c + n - 1) % n,
            None => {
                let at = self.last_cursor.map(|c| c.1).unwrap_or(0);
                if forward {
                    self.find.hits.iter().position(|h| h.0 >= at).unwrap_or(0)
                } else {
                    self.find.hits.iter().rposition(|h| h.0 < at).unwrap_or(n - 1)
                }
            }
        };
        self.find.current = Some(i);
        let (a, b) = self.find.hits[i];
        self.select_range(ctx, a, b, false);
    }

    /// Selects chars `a..b` in the editor and scrolls to them; `focus` also
    /// puts the keyboard there.
    pub(crate) fn select_range(&mut self, ctx: &egui::Context, a: usize, b: usize, focus: bool) {
        let n = self.text.chars().count();
        let (a, b) = (a.min(n), b.min(n));
        for id in self.editor_ids() {
            let mut st = egui::text_edit::TextEditState::load(ctx, id).unwrap_or_default();
            st.cursor.set_char_range(Some(egui::text::CCursorRange::two(egui::text::CCursor::new(a), egui::text::CCursor::new(b))));
            st.store(ctx, id);
        }
        let id = self.target_editor(ctx);
        self.last_selection = Some((id, a, b));
        self.last_cursor = Some((id, b));
        self.scroll_to = Some((id, a, Align::Center));
        if focus {
            ctx.memory_mut(|m| m.request_focus(id));
        }
        ctx.request_repaint();
    }

    /// Replaces the selected match, then moves on to the next one.
    fn replace_one(&mut self, ctx: &egui::Context) {
        self.find_refresh();
        let Some(i) = self.find.current.filter(|&i| i < self.find.hits.len()) else {
            self.find_step(ctx, true);
            return;
        };
        let (a, b) = self.find.hits[i];
        let Some(rep) = find::replacement(&self.text, &self.find.q, a, b, &self.find.with) else { return };
        let (ba, bb) = (find::byte_of(&self.text, a), find::byte_of(&self.text, b));
        let mut t = self.text.clone();
        t.replace_range(ba..bb, &rep);
        self.agent_apply(ctx, t);
        self.find_refresh();
        let after = a + rep.chars().count();
        let next = self.find.hits.iter().position(|h| h.0 >= after).or((!self.find.hits.is_empty()).then_some(0));
        self.find.current = next;
        match next {
            Some(k) => {
                let (x, y) = self.find.hits[k];
                self.select_range(ctx, x, y, false);
            }
            None => self.select_range(ctx, a, after, false),
        }
    }

    /// Replace All, as one change (⌘Z undoes it).
    fn replace_every(&mut self, ctx: &egui::Context) {
        match find::replace_all(&self.text, &self.find.q, &self.find.with) {
            Ok((t, n)) if n > 0 => {
                self.agent_apply(ctx, t);
                self.find.current = None;
                self.find_refresh();
                self.flash(ctx, format!("Replaced {n} match{}", if n == 1 { "" } else { "es" }));
            }
            Ok(_) => self.flash(ctx, "Nothing to replace"),
            Err(e) => self.flash(ctx, e),
        }
    }

    /// Closes the bar and goes back to the text with the match selected.
    fn close_find(&mut self, ctx: &egui::Context) {
        self.find.open = false;
        self.focus_editor(ctx);
    }

    /// The bar above the page: "Search" and "Replace" rows, like Typora's.
    pub(crate) fn find_bar(&mut self, ui: &mut egui::Ui) {
        let p = self.pal();
        let ctx = ui.ctx().clone();
        let mut step: Option<bool> = None;
        let (mut close, mut rep_one, mut rep_all) = (false, false, false);
        let box_id = Id::new("find-box");
        let with_id = Id::new("find-replace-box");
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.add_space(14.0);
            ui.add_sized([62.0, 20.0], egui::Label::new(egui::RichText::new("Search").size(13.0).color(p.muted)));
            let r = ui.add(egui::TextEdit::singleline(&mut self.find.q.text).id(box_id).hint_text("search text").desired_width(250.0));
            if std::mem::take(&mut self.find.focus) {
                r.request_focus();
            }
            if r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                step = Some(!ui.input(|i| i.modifiers.shift));
                r.request_focus();
            }
            let opt = |ui: &mut egui::Ui, on: &mut bool, label: &str, hint: &str| {
                let t = egui::RichText::new(label).monospace().size(12.0);
                if ui.add(egui::Button::selectable(*on, t)).on_hover_text(hint).clicked() {
                    *on = !*on;
                }
            };
            opt(ui, &mut self.find.q.regex, ".*", "Regular Expression");
            opt(ui, &mut self.find.q.case, "Aa", "Case Sensitive");
            opt(ui, &mut self.find.q.word, "W", "Whole Word");
            ui.add_space(6.0);
            let (count, red) = match (&self.find.error, self.find.hits.len(), self.find.current) {
                (Some(e), _, _) => (e.clone(), true),
                (None, 0, _) if self.find.q.text.is_empty() => (String::new(), false),
                (None, 0, _) => ("No results".to_string(), false),
                (None, n, Some(c)) => (format!("{} of {}{}", c + 1, n, if n >= find::MAX_HITS { "+" } else { "" }), false),
                (None, n, None) => (format!("{n} match{}", if n == 1 { "" } else { "es" }), false),
            };
            let c = if red { Color32::from_rgb(0xd0, 0x3a, 0x2f) } else { p.muted };
            ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                ui.add_space(10.0);
                if ui.add(egui::Button::new("×").frame(false)).on_hover_text("Close (Esc)").clicked() {
                    close = true;
                }
                let t = if self.find.replace { "Hide Replace" } else { "Replace…" };
                if ui.add(egui::Button::new(egui::RichText::new(t).size(12.0))).clicked() {
                    self.find.replace = !self.find.replace;
                }
                if ui.add(egui::Button::new("▼").frame(false)).on_hover_text("Find Next (⌘G)").clicked() {
                    step = Some(true);
                }
                if ui.add(egui::Button::new("▲").frame(false)).on_hover_text("Find Previous (⇧⌘G)").clicked() {
                    step = Some(false);
                }
                ui.with_layout(egui::Layout::left_to_right(Align::Center), |ui| {
                    ui.add(egui::Label::new(egui::RichText::new(count).size(12.0).color(c)).truncate());
                });
            });
        });
        if self.find.replace {
            ui.add_space(2.0);
            ui.horizontal(|ui| {
                ui.add_space(14.0);
                ui.add_sized([62.0, 20.0], egui::Label::new(egui::RichText::new("Replace").size(13.0).color(p.muted)));
                let r = ui.add(egui::TextEdit::singleline(&mut self.find.with).id(with_id).hint_text("replace with").desired_width(250.0));
                if r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                    rep_one = true;
                    r.request_focus();
                }
                let any = !self.find.hits.is_empty();
                if ui.add_enabled(any, egui::Button::new("Replace")).on_hover_text("Replace this match and find the next").clicked() {
                    rep_one = true;
                }
                if ui.add_enabled(any, egui::Button::new("All")).on_hover_text("Replace every match").clicked() {
                    rep_all = true;
                }
                if self.find.q.regex {
                    ui.label(egui::RichText::new("$1, $2… put back groups").size(11.0).color(p.faint));
                }
            });
        }
        ui.add_space(6.0);
        let in_bar = ctx.memory(|m| m.has_focus(box_id) || m.has_focus(with_id));
        if in_bar && ui.input(|i| i.key_pressed(Key::Escape)) {
            close = true;
        }
        self.find_refresh();
        if let Some(f) = step {
            self.find_step(&ctx, f);
        }
        if rep_one {
            self.replace_one(&ctx);
        }
        if rep_all {
            self.replace_every(&ctx);
        }
        if close {
            self.close_find(&ctx);
        }
    }
}

// --------------------------------------------------------- folder search

/// The sidebar's Search tab: every Markdown file in the open folder.
#[derive(Default)]
pub struct SearchUi {
    pub q: find::Query,
    pub results: Vec<find::FileHits>,
    pub searched: usize,
    pub error: Option<String>,
    pub focus: bool,
    pending: Option<(find::Query, mpsc::Receiver<SearchDone>)>,
    done_for: Option<(find::Query, Option<PathBuf>)>,
    /// When the query last changed (searching waits until typing pauses).
    changed: f64,
    last_q: find::Query,
}

struct SearchDone {
    results: Vec<find::FileHits>,
    searched: usize,
    error: Option<String>,
}

/// Most files read by one folder search.
const MAX_SEARCH_FILES: usize = 5000;

impl App {
    /// Edit ▸ Search in Folder… (⇧⌘F).
    pub(crate) fn open_search(&mut self, ctx: &egui::Context) {
        let sel = self.selected_text(ctx);
        if !sel.is_empty() && !sel.contains('\n') && sel.chars().count() <= 200 {
            self.search.q.text = sel;
        }
        self.sidebar = true;
        self.tab = Tab::Search;
        self.search.focus = true;
    }

    /// Starts a search when the query settles, collects the results.
    fn search_tick(&mut self, ctx: &egui::Context) {
        let now = ctx.input(|i| i.time);
        if self.search.q != self.search.last_q {
            self.search.last_q = self.search.q.clone();
            self.search.changed = now;
        }
        if let Some((_, rx)) = &self.search.pending {
            if let Ok(d) = rx.try_recv() {
                let (q, _) = self.search.pending.take().unwrap();
                self.search.results = d.results;
                self.search.searched = d.searched;
                self.search.error = d.error;
                self.search.done_for = Some((q, self.folder.clone()));
            }
        }
        let wanted = (self.search.q.clone(), self.folder.clone());
        let fresh = self.search.done_for.as_ref() == Some(&wanted) || self.search.pending.as_ref().is_some_and(|p| p.0 == wanted.0);
        if fresh || now - self.search.changed < 0.25 {
            if !fresh {
                ctx.request_repaint_after(std::time::Duration::from_millis(260));
            }
            return;
        }
        if self.search.q.text.is_empty() {
            self.search.results.clear();
            self.search.error = None;
            self.search.done_for = Some(wanted);
            return;
        }
        let mut files: Vec<PathBuf> = self.tree.as_ref().map(|t| t.articles.iter().map(|a| a.path.clone()).collect()).unwrap_or_default();
        if files.is_empty() {
            files.extend(self.path.clone());
        }
        files.truncate(MAX_SEARCH_FILES);
        // Open documents are searched as they are now, saved or not.
        let mut open: HashMap<PathBuf, String> = HashMap::new();
        for i in 0..self.docs.len() {
            let (path, text) = if i == self.active { (self.path.clone(), self.text.clone()) } else { (self.docs[i].path.clone(), self.docs[i].text.clone()) };
            if let Some(p) = path {
                open.insert(p, text);
            }
        }
        let q = self.search.q.clone();
        let (tx, rx) = mpsc::channel();
        let c = ctx.clone();
        let q2 = q.clone();
        std::thread::spawn(move || {
            let mut results = Vec::new();
            let mut error = None;
            if let Err(e) = find::matches("", &q2) {
                error = Some(e);
            } else {
                for f in &files {
                    let text = match open.get(f) {
                        Some(t) => t.clone(),
                        None => match std::fs::read_to_string(f) {
                            Ok(t) => crate::line_endings::plain(&t).into_owned(),
                            Err(_) => continue,
                        },
                    };
                    if let Some(h) = find::file_hits(f, &text, &q2) {
                        results.push(h);
                    }
                }
            }
            let _ = tx.send(SearchDone { searched: files.len(), results, error });
            c.request_repaint();
        });
        self.search.pending = Some((q, rx));
    }

    /// The Search tab.
    pub(crate) fn search_ui(&mut self, ui: &mut egui::Ui) {
        let p = self.pal();
        let ctx = ui.ctx().clone();
        let r = ui.available_rect_before_wrap();
        ui.painter().hline(r.x_range(), r.top(), Stroke::new(1.0, p.border));
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            ui.add_space(12.0);
            let w = (ui.available_width() - 12.0).max(80.0);
            let resp = ui.add(egui::TextEdit::singleline(&mut self.search.q.text).id(Id::new("folder-search")).hint_text("Search in folder").desired_width(w));
            if std::mem::take(&mut self.search.focus) {
                resp.request_focus();
            }
        });
        ui.horizontal(|ui| {
            ui.add_space(12.0);
            let opt = |ui: &mut egui::Ui, on: &mut bool, label: &str, hint: &str| {
                if ui.add(egui::Button::selectable(*on, egui::RichText::new(label).monospace().size(12.0))).on_hover_text(hint).clicked() {
                    *on = !*on;
                }
            };
            opt(ui, &mut self.search.q.regex, ".*", "Regular Expression");
            opt(ui, &mut self.search.q.case, "Aa", "Case Sensitive");
            opt(ui, &mut self.search.q.word, "W", "Whole Word");
        });
        self.search_tick(&ctx);
        ui.add_space(4.0);
        let status = if self.folder.is_none() && self.path.is_none() {
            Some("Open a folder to search its files.".to_string())
        } else if let Some(e) = &self.search.error {
            Some(e.clone())
        } else if self.search.pending.is_some() {
            Some("Searching…".into())
        } else if self.search.q.text.is_empty() {
            None
        } else {
            let n: usize = self.search.results.iter().map(|f| f.total).sum();
            let files = self.search.results.len();
            Some(if n == 0 {
                format!("No results in {} file{}", self.search.searched, if self.search.searched == 1 { "" } else { "s" })
            } else {
                format!("{n} result{} in {files} file{}", if n == 1 { "" } else { "s" }, if files == 1 { "" } else { "s" })
            })
        };
        if let Some(s) = status {
            ui.horizontal(|ui| {
                ui.add_space(14.0);
                ui.add(egui::Label::new(egui::RichText::new(s).size(12.0).color(p.muted)).wrap());
            });
        }
        ui.add_space(4.0);
        let (hit_bg, _) = hit_colors(p.dark);
        let mut open: Option<(PathBuf, (usize, usize))> = None;
        egui::ScrollArea::vertical().id_salt("search-results").auto_shrink([false, false]).show(ui, |ui| {
            for f in &self.search.results {
                let name = f.path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                let rel = self
                    .folder
                    .as_ref()
                    .and_then(|d| f.path.parent()?.strip_prefix(d).ok())
                    .map(|r| r.display().to_string())
                    .filter(|r| !r.is_empty());
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    ui.add_space(12.0);
                    let t = egui::RichText::new(&name).strong().size(13.0).color(p.heading);
                    if ui.add(egui::Label::new(t).sense(Sense::click())).on_hover_text(f.path.display().to_string()).clicked() {
                        open = Some((f.path.clone(), f.hits.first().map(|h| h.at).unwrap_or((0, 0))));
                    }
                    if let Some(r) = &rel {
                        ui.add(egui::Label::new(egui::RichText::new(r).size(11.0).color(p.faint)).truncate());
                    }
                    ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                        ui.add_space(12.0);
                        ui.label(egui::RichText::new(f.total.to_string()).size(11.0).color(p.muted));
                    });
                });
                for h in &f.hits {
                    let mut job = egui::text::LayoutJob::default();
                    let chars: Vec<char> = h.text.chars().collect();
                    let (a, b) = (h.span.0.min(chars.len()), h.span.1.min(chars.len()));
                    let fmt = |bg: Color32, c: Color32| egui::TextFormat { font_id: FontId::proportional(12.5), color: c, background: bg, ..Default::default() };
                    job.append(&chars[..a].iter().collect::<String>(), 0.0, fmt(Color32::TRANSPARENT, p.text));
                    job.append(&chars[a..b].iter().collect::<String>(), 0.0, fmt(hit_bg, p.heading));
                    job.append(&chars[b..].iter().collect::<String>(), 0.0, fmt(Color32::TRANSPARENT, p.text));
                    job.wrap.max_rows = 2;
                    let fr = egui::Frame::new().inner_margin(egui::Margin { left: 24, right: 12, top: 3, bottom: 3 }).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.add(egui::Label::new(job).wrap());
                    });
                    let resp = ui.interact(fr.response.rect, Id::new(("search-hit", &f.path, h.line)), Sense::click());
                    if resp.hovered() {
                        ui.painter().rect_filled(fr.response.rect, 3.0, p.selected.gamma_multiply(0.5));
                    }
                    if resp.on_hover_text(format!("Line {}", h.line)).clicked() {
                        open = Some((f.path.clone(), h.at));
                    }
                }
                if f.total > f.hits.len() && f.hits.len() >= find::LINES_PER_FILE {
                    ui.horizontal(|ui| {
                        ui.add_space(24.0);
                        ui.label(egui::RichText::new(format!("and more in this file…")).size(11.0).color(p.faint));
                    });
                }
            }
        });
        if let Some((path, at)) = open {
            self.open_file_here(&ctx, &path);
            self.pending_select = Some(at);
        }
    }
}

// ------------------------------------------------------------ open quickly

/// File ▸ Open Quickly…: type part of a file's name.
#[derive(Default)]
pub struct QuickOpen {
    pub typed: String,
    pub sel: usize,
    focus: bool,
    files: Vec<PathBuf>,
}

impl App {
    pub(crate) fn open_quickly(&mut self) {
        // Recent files first, then the folder's; each file once, however
        // its folder is spelled (/var and /private/var are the same place).
        let mut files: Vec<PathBuf> = Vec::new();
        let mut seen = std::collections::HashSet::new();
        let tree: Vec<PathBuf> = self.tree.as_ref().map(|t| t.articles.iter().map(|a| a.path.clone()).collect()).unwrap_or_default();
        for f in self.recent.files.iter().filter(|f| f.is_file()).chain(tree.iter()) {
            if seen.insert(f.canonicalize().unwrap_or_else(|_| f.clone())) {
                files.push(f.clone());
            }
        }
        self.quick = Some(QuickOpen { typed: String::new(), sel: 0, focus: true, files });
    }

    pub(crate) fn quick_open_window(&mut self, ctx: &egui::Context) {
        if self.quick.is_none() {
            return;
        }
        let p = self.pal();
        let folder = self.folder.clone();
        let q = self.quick.as_mut().unwrap();
        // Best matches first; with nothing typed, recent files then the folder's.
        let mut ranked: Vec<(i32, usize)> = q
            .files
            .iter()
            .enumerate()
            .filter_map(|(i, f)| {
                let name = f.file_name()?.to_string_lossy().to_string();
                let s = find::fuzzy_score(&name, &q.typed).or_else(|| {
                    let rel = folder.as_ref().and_then(|d| f.strip_prefix(d).ok()).map(|r| r.display().to_string())?;
                    find::fuzzy_score(&rel, &q.typed).map(|s| s - 30)
                })?;
                Some((s, i))
            })
            .collect();
        if !q.typed.is_empty() {
            ranked.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
        }
        ranked.truncate(40);
        q.sel = q.sel.min(ranked.len().saturating_sub(1));
        let mut pick: Option<PathBuf> = None;
        let (down, up, enter, esc) =
            ctx.input(|i| (i.key_pressed(Key::ArrowDown), i.key_pressed(Key::ArrowUp), i.key_pressed(Key::Enter), i.key_pressed(Key::Escape)));
        if down && q.sel + 1 < ranked.len() {
            q.sel += 1;
        }
        if up {
            q.sel = q.sel.saturating_sub(1);
        }
        egui::Window::new("Open Quickly")
            .id(Id::new("quick-open"))
            .title_bar(false)
            .collapsible(false)
            .resizable(false)
            .anchor(Align2::CENTER_TOP, Vec2::new(0.0, 90.0))
            .default_width(560.0)
            .show(ctx, |ui| {
                ui.set_width(560.0);
                let r = ui.add(
                    egui::TextEdit::singleline(&mut q.typed)
                        .id(Id::new("quick-open-box"))
                        .hint_text("Open Quickly: type part of a file name")
                        .font(FontId::proportional(16.0))
                        .desired_width(f32::INFINITY),
                );
                if std::mem::take(&mut q.focus) {
                    r.request_focus();
                }
                if r.changed() {
                    q.sel = 0;
                }
                ui.add_space(6.0);
                if ranked.is_empty() {
                    let msg = if q.files.is_empty() { "No recent files, and no folder is open." } else { "No files match." };
                    ui.label(egui::RichText::new(msg).size(12.0).color(p.muted));
                }
                egui::ScrollArea::vertical().max_height(360.0).show(ui, |ui| {
                    for (row, &(_, i)) in ranked.iter().enumerate() {
                        let f = &q.files[i];
                        let name = f.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                        let place = f.parent().map(tilde).unwrap_or_default();
                        let on = row == q.sel;
                        let fr = egui::Frame::new()
                            .fill(if on { p.selected } else { Color32::TRANSPARENT })
                            .corner_radius(4)
                            .inner_margin(egui::Margin::symmetric(8, 4))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.horizontal(|ui| {
                                    ui.label(egui::RichText::new(&name).size(14.0).color(p.heading));
                                    ui.add(egui::Label::new(egui::RichText::new(&place).size(11.5).color(p.faint)).truncate());
                                });
                            });
                        if on && (down || up) {
                            fr.response.scroll_to_me(None);
                        }
                        if ui.interact(fr.response.rect, Id::new(("quick-row", i)), Sense::click()).clicked() {
                            pick = Some(f.clone());
                        }
                    }
                });
            });
        if enter {
            if let Some(&(_, i)) = ranked.get(q.sel) {
                pick = Some(q.files[i].clone());
            }
        }
        if let Some(f) = pick {
            self.quick = None;
            self.open_file(ctx, &f);
        } else if esc {
            self.quick = None;
        }
    }
}

/// A folder as people read it: the home folder as "~".
pub fn tilde(p: &Path) -> String {
    if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
        if let Ok(rest) = p.strip_prefix(&home) {
            return if rest.as_os_str().is_empty() { "~".into() } else { format!("~/{}", rest.display()) };
        }
    }
    p.display().to_string()
}

// ------------------------------------------------------------ open recent

/// Recently opened files and folders, newest first (File ▸ Open Recent).
#[derive(Default, Clone, PartialEq)]
pub struct Recent {
    pub files: Vec<PathBuf>,
    pub folders: Vec<PathBuf>,
}

/// How many of each File ▸ Open Recent lists.
pub const RECENT_FILES: usize = 10;
pub const RECENT_FOLDERS: usize = 5;

impl Recent {
    pub fn note_file(&mut self, p: &Path) {
        let p = p.canonicalize().unwrap_or_else(|_| p.to_path_buf());
        self.files.retain(|f| *f != p);
        self.files.insert(0, p);
        self.files.truncate(RECENT_FILES);
    }
    pub fn note_folder(&mut self, p: &Path) {
        let p = p.canonicalize().unwrap_or_else(|_| p.to_path_buf());
        self.folders.retain(|f| *f != p);
        self.folders.insert(0, p);
        self.folders.truncate(RECENT_FOLDERS);
    }
    /// Files, then folders: what Cmd::OpenRecent(n) numbers.
    pub fn entries(&self) -> Vec<PathBuf> {
        self.files.iter().chain(self.folders.iter()).cloned().collect()
    }
    /// "notes.md — ~/Documents".
    pub fn label(p: &Path) -> String {
        let name = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| p.display().to_string());
        match p.parent() {
            Some(d) => format!("{name} — {}", tilde(d)),
            None => name,
        }
    }
}

impl App {
    pub(crate) fn open_recent(&mut self, ctx: &egui::Context, n: usize) {
        let Some(p) = self.recent.entries().get(n).cloned() else { return };
        if p.is_dir() {
            self.set_folder(p.clone());
            self.recent.note_folder(&p);
            self.save_state();
        } else if p.is_file() {
            self.open_file(ctx, &p);
        } else {
            self.recent.files.retain(|f| *f != p);
            self.recent.folders.retain(|f| *f != p);
            self.save_state();
            let name = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
            self.flash(ctx, format!("“{name}” isn't there any more"));
        }
    }

    /// Keeps File ▸ Open Recent up to date.
    pub(crate) fn sync_recent_menu(&mut self) {
        #[cfg(target_os = "macos")]
        if let Some(n) = &self.native {
            let files: Vec<String> = self.recent.files.iter().map(|p| Recent::label(p)).collect();
            let folders: Vec<String> = self.recent.folders.iter().map(|p| Recent::label(p)).collect();
            n.set_recent(&files, &folders);
        }
    }

    /// The in-window menu's Open Recent (Windows and Linux).
    #[cfg_attr(target_os = "macos", allow(dead_code))]
    pub(crate) fn recent_menu_ui(&mut self, ui: &mut egui::Ui) {
        ui.menu_button("Open Recent", |ui| {
            let entries = self.recent.entries();
            if entries.is_empty() {
                ui.add_enabled(false, egui::Button::new("No Recent Files"));
            }
            for (n, p) in entries.iter().enumerate() {
                if n == self.recent.files.len() && n > 0 {
                    ui.separator();
                }
                if ui.button(Recent::label(p)).clicked() {
                    self.cmds.push(Cmd::OpenRecent(n as u8));
                    ui.close();
                }
            }
            ui.separator();
            if ui.add_enabled(!entries.is_empty(), egui::Button::new("Clear Items")).clicked() {
                self.cmds.push(Cmd::ClearRecent);
                ui.close();
            }
        });
    }
}

// --------------------------------------------------- auto save and drafts

/// Unsaved work kept on disk so it survives a crash: every few seconds each
/// document with unsaved changes is copied to MarkCraft's Drafts folder, and
/// the copy is removed once the document is saved (or its changes undone).
#[derive(Default)]
pub struct Drafts {
    /// What was last written for each draft id, and if an assistant could
    /// change (or had changed) its file then.
    written: HashMap<u64, (u64, bool)>,
    pub last_tick: f64,
    /// Documents that were closed while an assistant was at work on their file,
    /// with the file's text from before. Until its turn is over and no change
    /// of it waits, they keep their draft, and closing MarkCraft asks about them.
    pub closed: Vec<crate::Doc>,
    /// Those that came back without their file, which has something else by
    /// now: their draft id, and the file's name.
    apart: Vec<(u64, String)>,
    /// The text's fingerprint last frame and when it last changed (Auto Save waits for a pause).
    last_hash: u64,
    pub last_edit: f64,
    /// The recovery window's list, when it's open.
    pub window: Option<Vec<DraftInfo>>,
    /// Why the last draft chosen there couldn't be opened.
    problem: Option<String>,
    /// The drafts that have been in view since the window opened.
    shown: std::collections::HashSet<PathBuf>,
    /// Delete All was clicked and waits for an answer.
    delete_all: bool,
    /// The last session ended without closing properly.
    pub crashed: bool,
    started: bool,
    /// This window's session file, locked while it runs (see drafts_start).
    lock: Option<(PathBuf, std::fs::File)>,
    /// Documents (by draft id) that couldn't be saved: their file and text's
    /// fingerprint then, and why. Auto Save leaves that text alone until it
    /// changes or is saved.
    failed: HashMap<u64, (PathBuf, u64, String)>,
    /// The Drafts folder for a test, which otherwise keeps no drafts.
    #[cfg(test)]
    pub dir: Option<PathBuf>,
    /// A test's answer to "Save changes?", and the questions it got.
    #[cfg(test)]
    pub answer: Option<crate::Answer>,
    #[cfg(test)]
    pub asked: Vec<String>,
    /// A test's answer to where an untitled document is saved.
    #[cfg(test)]
    pub save_as: Option<PathBuf>,
    /// When each document's folder was last looked through for text that an
    /// interrupted save left there, and how many were found (see clear_leftovers).
    cleared: HashMap<PathBuf, std::time::Instant>,
    found: std::sync::Arc<std::sync::atomic::AtomicUsize>,
}

#[derive(Clone, Debug)]
pub struct DraftInfo {
    pub file: PathBuf,
    pub title: String,
    pub path: Option<PathBuf>,
    pub when: std::time::SystemTime,
    pub preview: String,
    /// The MarkCraft (process id) whose draft it is; None for drafts written before windows had their own.
    pub owner: Option<u32>,
    /// Text from an interrupted save, not a draft, and if its note says so
    /// the folder it was in and when it was written.
    pub unfinished: bool,
    pub left_in: Option<PathBuf>,
    pub written: Option<std::time::SystemTime>,
    /// When such text was last seen in the recovery window.
    pub shown: Option<std::time::SystemTime>,
    /// Such text whose lines all ended with `\r\n` in its file.
    pub crlf: bool,
    /// For a draft kept because of an assistant's work on its file: what the
    /// file has now.
    pub assistant: Option<FileNow>,
}

/// The file of a draft that was kept because of an assistant's work on it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum FileNow {
    /// The same text as the draft.
    Same,
    /// Other text, written after the draft.
    Changed,
    /// Other text, which may be the assistant's or just older than the draft.
    Differs,
}

impl FileNow {
    fn of(draft: &Path, file: &Path) -> Option<FileNow> {
        let text = |p: &Path| std::fs::read_to_string(p).ok();
        let time = |p: &Path| std::fs::metadata(p).and_then(|m| m.modified()).ok();
        let (kept, now) = (text(draft)?, text(file)?);
        Some(if crate::line_endings::plain(&kept) == crate::line_endings::plain(&now) {
            FileNow::Same
        } else if time(file)? > time(draft)? {
            FileNow::Changed
        } else {
            FileNow::Differs
        })
    }

    /// What the recovery window says about it.
    fn note(self) -> Option<&'static str> {
        match self {
            FileNow::Same => None,
            FileNow::Changed => Some("The assistant changed this file after this copy was made. Recover, then save, to undo its change. Delete keeps its version."),
            FileNow::Differs => Some("An assistant was at work on this file and may have changed it. This copy has your text: Recover, then save, to put it in the file. Delete keeps the file as it is."),
        }
    }
}

/// How often drafts are written (seconds), and how long Auto Save waits
/// after the last change (Typora's `autoSaveTimer` default of 3).
pub const DRAFT_EVERY: f64 = 5.0;
pub const AUTO_SAVE_AFTER: f64 = 3.0;
/// Drafts older than this many days are cleared away at start-up.
pub const DRAFT_DAYS: u64 = 14;

/// MarkCraft's Drafts folder (beside its settings). Testing aid:
/// MW_DRAFTS_DIR uses another folder, and drafts are kept even in a
/// --screenshot run (written every 0.2 s).
pub fn drafts_dir() -> Option<PathBuf> {
    if let Some(d) = test_drafts_dir() {
        return Some(d);
    }
    Some(crate::state_path()?.parent()?.join("Drafts"))
}

fn test_drafts_dir() -> Option<PathBuf> {
    std::env::var_os("MW_DRAFTS_DIR").map(PathBuf::from)
}

/// Where this computer's sessions are noted (see made_here.rs).
fn sessions_dir() -> Option<PathBuf> {
    match test_drafts_dir() {
        Some(d) => Some(d.join("Sessions")),
        None => Some(crate::state_path()?.parent()?.join("Sessions")),
    }
}

/// Drafts aren't kept in a --screenshot run (unless a test folder is given).
fn drafts_off(app: &App) -> bool {
    app.shot.is_some() && test_drafts_dir().is_none()
}

/// A new draft id.
pub fn new_draft_id() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(0);
    let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(0);
    (t ^ (N.fetch_add(1, Ordering::Relaxed) << 48)) | 1
}

/// The drafts on disk, newest first.
pub fn list_drafts(dir: &Path) -> Vec<DraftInfo> {
    let Ok(rd) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut out = Vec::new();
    for e in rd.flatten() {
        let f = e.path();
        if f.extension().is_none_or(|x| x != "md") {
            continue;
        }
        let meta = std::fs::read_to_string(f.with_extension("info")).unwrap_or_default();
        let mut path = None;
        let mut owner = None;
        let (mut left_in, mut written, mut shown) = (None, None, None);
        let mut flagged = false;
        let time = |v: &str| v.parse().ok().and_then(|s| std::time::UNIX_EPOCH.checked_add(std::time::Duration::from_secs(s)));
        let named = f.file_name().is_some_and(|n| n.to_string_lossy().starts_with(LEFT));
        let unfinished = named || meta.lines().any(|l| l.starts_with("from="));
        // A line that was cut off says nothing for certain.
        let meta = if unfinished { &meta[..meta.rfind('\n').map_or(0, |i| i + 1)] } else { &meta[..] };
        let mut title = String::from(if unfinished { UNFINISHED } else { "Untitled" });
        for l in meta.lines() {
            if let Some(v) = l.strip_prefix("path=") {
                path = Some(PathBuf::from(v));
            } else if let Some(v) = l.strip_prefix("title=") {
                title = v.to_string();
            } else if let Some(v) = l.strip_prefix("owner=") {
                owner = v.trim().parse().ok();
            } else if let Some(v) = l.strip_prefix("from=") {
                left_in = Some(PathBuf::from(v)).filter(|_| !v.is_empty());
            } else if let Some(v) = l.strip_prefix("written=") {
                written = time(v);
            } else if let Some(v) = l.strip_prefix("shown=") {
                shown = time(v);
            } else if l == "assistant=1" {
                flagged = true;
            }
        }
        let crlf = unfinished && meta.contains(&format!("\n{CRLF_NOTE}"));
        let text = std::fs::read_to_string(&f).unwrap_or_default();
        let preview: String = text.lines().map(str::trim).filter(|l| !l.is_empty()).take(2).collect::<Vec<_>>().join(" ").chars().take(120).collect();
        let when = e.metadata().and_then(|m| m.modified()).unwrap_or(std::time::UNIX_EPOCH);
        let assistant = path.as_ref().filter(|_| flagged).and_then(|p| FileNow::of(&f, p));
        out.push(DraftInfo { file: f, title, path, when, preview, owner, unfinished, left_in, written, shown, crlf, assistant });
    }
    out.sort_by(|a, b| b.when.cmp(&a.when));
    out
}

/// The MarkCraft windows running now, by process id: each holds a lock on its
/// own "session-<id>.lock" in the Drafts folder. A session file nobody holds
/// is left over from one that stopped without closing properly: it's
/// removed, and its id returned in the second list.
pub fn sessions(dir: &Path) -> (Vec<u32>, Vec<u32>) {
    let (mut live, mut ended) = (Vec::new(), Vec::new());
    let Ok(rd) = std::fs::read_dir(dir) else { return (live, ended) };
    for e in rd.flatten() {
        let p = e.path();
        let name = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        let Some(id) = name.strip_prefix("session-").and_then(|n| n.strip_suffix(".lock")).and_then(|n| n.parse::<u32>().ok()) else {
            // The single session file of earlier versions.
            if name == "session.lock" {
                let _ = std::fs::remove_file(&p);
                ended.push(0);
            }
            continue;
        };
        if id == std::process::id() {
            live.push(id);
            continue;
        }
        let held = std::fs::OpenOptions::new().write(true).open(&p).map(|f| f.try_lock().is_err()).unwrap_or(false);
        if held {
            live.push(id);
        } else {
            let _ = std::fs::remove_file(&p);
            ended.push(id);
        }
    }
    (live, ended)
}

/// Makes a window's session file and locks it. It gets its name once it's
/// locked: a window starting at the same moment would remove one nobody holds.
fn hold_session(dir: &Path, id: u32) -> Option<(PathBuf, std::fs::File)> {
    let open = |p: &Path| std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(p);
    let (lock, new) = (dir.join(format!("session-{id}.lock")), dir.join(format!("session-{id}.new")));
    let mut f = open(&new).ok()?;
    let mut held = f.try_lock().is_ok();
    if std::fs::rename(&new, &lock).is_err() {
        let _ = std::fs::remove_file(&new);
        f = open(&lock).ok()?;
        held = f.try_lock().is_ok();
    }
    held.then_some((lock, f))
}

/// Whether a MarkCraft is running: the one with this process id, or with None
/// any but this one. Unlike `sessions` it leaves the session files alone.
fn is_running(dir: &Path, id: Option<u32>) -> bool {
    let me = std::process::id();
    let held = |id: u32| match std::fs::OpenOptions::new().write(true).open(dir.join(format!("session-{id}.lock"))) {
        Ok(f) => f.try_lock().is_err(),
        Err(e) => e.kind() != std::io::ErrorKind::NotFound,
    };
    if let Some(id) = id {
        return id == me || held(id);
    }
    let Ok(rd) = std::fs::read_dir(dir) else { return false };
    rd.flatten()
        .filter_map(|e| e.file_name().to_str()?.strip_prefix("session-")?.strip_suffix(".lock")?.parse().ok())
        .any(|id: u32| id != me && held(id))
}

/// Drafts that belong to no other running window (shown for recovery, without
/// those open in this one: see `App::recoverable`).
pub fn orphan_drafts(dir: &Path) -> Vec<DraftInfo> {
    // In this order: a window has its session file before its first draft.
    let drafts = list_drafts(dir);
    let (live, _) = sessions(dir);
    drafts.into_iter().filter(|d| d.owner.is_none_or(|o| !live.contains(&o) || o == std::process::id())).collect()
}

/// Whether a draft has been kept long enough. The time of text from an
/// interrupted save only starts once it has been seen: nobody knows of it before.
fn is_expired(d: &DraftInfo) -> bool {
    let day = std::time::Duration::from_secs(86_400);
    let since = match (d.unfinished, d.shown) {
        (true, None) => return false,
        // Seen long before it was put here: a clock was wrong.
        (true, Some(shown)) if shown.checked_add(day).is_some_and(|t| t < d.when) => return false,
        (true, Some(shown)) => shown,
        // A note that can't be read could say that it's such text.
        _ if std::fs::read_to_string(d.file.with_extension("info")).is_err_and(|e| e.kind() != std::io::ErrorKind::NotFound) => return false,
        _ => d.when,
    };
    std::time::SystemTime::now().duration_since(since).is_ok_and(|age| age > day * DRAFT_DAYS as u32)
}

/// Notes that text from an interrupted save was seen in the recovery window.
/// If it can't be noted, the text is just kept longer.
fn note_shown(d: &DraftInfo) {
    let info = d.file.with_extension("info");
    // (Another window can have deleted it. A note that's there but can't be read now is left alone.)
    if !d.file.exists() || std::fs::read(&info).is_err_and(|e| e.kind() != std::io::ErrorKind::NotFound) {
        return;
    }
    let secs = |t: std::time::SystemTime| t.duration_since(std::time::UNIX_EPOCH).map(|t| t.as_secs()).unwrap_or(0);
    let from = d.left_in.as_ref().map(|p| p.to_string_lossy().to_string()).unwrap_or_default();
    let (written, now) = (secs(d.written.unwrap_or(d.when)), secs(std::time::SystemTime::now()));
    let _ = crate::safe_write::write_private(&info, format!("title={UNFINISHED}\nfrom={from}\nwritten={written}\nshown={now}\n{}", if d.crlf { CRLF_NOTE } else { "" }).as_bytes());
}

fn remove_draft(file: &Path) {
    let _ = std::fs::remove_file(file);
    let _ = std::fs::remove_file(file.with_extension("info"));
}

/// "2 min ago", "yesterday", or how many days.
pub fn ago(t: std::time::SystemTime) -> String {
    let secs = std::time::SystemTime::now().duration_since(t).map(|d| d.as_secs()).unwrap_or(0);
    match secs {
        0..=59 => "just now".into(),
        60..=3599 => format!("{} min ago", secs / 60),
        3600..=86_399 => format!("{} h ago", secs / 3600),
        86_400..=172_799 => "yesterday".into(),
        _ => format!("{} days ago", secs / 86_400),
    }
}

impl App {
    /// Notes this session, so that what it might leave behind is known to be
    /// ours. It has to be done before anything is saved.
    pub(crate) fn note_session(&self) {
        if let Some(dir) = sessions_dir().filter(|_| !drafts_off(self)) {
            crate::made_here::note_session(&dir);
        }
    }

    /// Start-up: notice an unfinished last session and tidy old drafts.
    fn drafts_start(&mut self) {
        self.drafts.started = true;
        self.note_session();
        if drafts_off(self) {
            return;
        }
        let Some(dir) = drafts_dir() else { return };
        let _ = std::fs::create_dir_all(&dir);
        for d in list_drafts(&dir) {
            if is_expired(&d) {
                remove_draft(&d.file);
            }
        }
        // Another MarkCraft window may be running: only a window that stopped
        // without closing properly leaves drafts to recover. Text from
        // interrupted saves is offered each time MarkCraft starts, but not in
        // every new window, until it's recovered or deleted.
        let first = !is_running(&dir, None);
        let (_, ended) = sessions(&dir);
        let drafts: Vec<DraftInfo> = list_drafts(&dir)
            .into_iter()
            .filter(|d| match d.owner {
                _ if d.unfinished => first,
                Some(o) => ended.contains(&o),
                None => ended.contains(&0),
            })
            .filter(|d| {
                // An assistant was at work, and nothing came of it (or nothing that's still there).
                let same = !d.unfinished && d.assistant == Some(FileNow::Same);
                if same {
                    remove_draft(&d.file);
                }
                !same
            })
            .collect();
        self.drafts.crashed = drafts.iter().any(|d| !d.unfinished);
        if !drafts.is_empty() {
            self.drafts.window = Some(drafts);
        }
        // This window's own session file, held locked while it runs.
        self.drafts.lock = hold_session(&dir, std::process::id());
        let settings = crate::state_path().and_then(|p| Some((p.parent()?.to_path_buf(), Holds::Settings)));
        self.clear_leftovers(settings.into_iter().chain([(dir, Holds::Drafts)]).collect());
    }

    /// Clears these folders of what interrupted saves left there, in the
    /// background: a folder can be big, or on a slow network.
    fn clear_leftovers(&self, folders: Vec<(PathBuf, Holds)>) {
        let Some(drafts) = drafts_dir() else { return };
        let (found, sessions) = (self.drafts.found.clone(), sessions_dir());
        std::thread::spawn(move || {
            for (folder, holds) in folders {
                let running = |id| is_running(&drafts, id);
                let made_here = |session| sessions.as_ref().is_some_and(|d| crate::made_here::is_ours(d, session));
                let n = match holds {
                    // Shared with others, perhaps.
                    Holds::Documents => crate::safe_write::clear_made_here(&folder, &drafts, running, made_here),
                    _ => crate::safe_write::clear_leftovers(&folder, holds, &drafts, running),
                };
                found.fetch_add(n, std::sync::atomic::Ordering::Relaxed);
            }
        });
    }

    /// A document was saved here: its folder is cleared too, at most once an hour.
    pub(crate) fn saved_in_folder_of(&mut self, p: &Path) {
        if drafts_off(self) {
            return;
        }
        let Some(folder) = crate::safe_write::real_folder(p) else { return };
        // MarkCraft's own folders are done at start-up.
        let own = [crate::state_path().and_then(|p| Some(p.parent()?.to_path_buf())), drafts_dir()];
        if own.contains(&Some(folder.clone())) || self.drafts.cleared.get(&folder).is_some_and(|t| t.elapsed().as_secs() < 3600) {
            return;
        }
        self.drafts.cleared.insert(folder.clone(), std::time::Instant::now());
        self.clear_leftovers(vec![(folder, Holds::Documents)]);
    }

    /// A clean exit: the next start won't offer recovery. Only for when
    /// closing is certain and the person had their say.
    pub(crate) fn drafts_end(&mut self) {
        // What was saved on the way out needs no draft any more, nor does
        // what the person chose not to save.
        for i in 0..self.docs.len() {
            let dirty = if i == self.active { self.dirty() } else { self.docs[i].dirty() };
            if self.allow_close || !dirty {
                self.draft_gone(i);
            }
        }
        for d in std::mem::take(&mut self.drafts.closed) {
            self.draft_remove(d.draft_id);
        }
        if drafts_off(self) {
            return;
        }
        // Let go of the session file first: Windows won't delete a file that's open.
        if let Some((path, file)) = self.drafts.lock.take() {
            let _ = file.unlock();
            drop(file);
            let _ = std::fs::remove_file(path);
        }
    }

    /// Saves every changed document that has a file, in front or not. Returns
    /// what couldn't be saved, which isn't tried (or returned) again until
    /// its text changes or the person saves it.
    pub(crate) fn auto_save_now(&mut self) -> Vec<String> {
        self.auto_save_docs(false)
    }

    /// The same. `closing`: not those whose file has an assistant's change
    /// that nobody decided on, which are asked about.
    pub(crate) fn auto_save_docs(&mut self, closing: bool) -> Vec<String> {
        let mut failed = Vec::new();
        for i in 0..self.docs.len() {
            let front = i == self.active;
            let (path, dirty) = if front { (self.path.clone(), self.dirty()) } else { (self.docs[i].path.clone(), self.docs[i].dirty()) };
            let Some(p) = path else { continue };
            if !dirty {
                self.save_worked(i);
                continue;
            }
            // (What's typed while its changes are discarded is saved after that.)
            if self.being_discarded(i, &p) {
                continue;
            }
            if self.save_problem(i).is_some() || self.agent_holds(i) || closing && self.agent_undecided(i) {
                continue;
            }
            if let Err(e) = if front { self.write_to(&p) } else { self.write_tab(i) } {
                self.save_failed(i, &e);
                failed.push(format!("{}\n{e}", p.display()));
            }
        }
        failed
    }

    /// Notes that tab `i` couldn't be saved with the text it has now.
    pub(crate) fn save_failed(&mut self, i: usize, e: &std::io::Error) {
        // That's over in a moment, and then Auto Save should try.
        if self.agent_file(i).is_some_and(|p| self.being_discarded(i, p)) {
            return;
        }
        let (path, text, id) = if i == self.active {
            (&self.path, &self.text, &mut self.draft_id)
        } else {
            let d = &mut self.docs[i];
            (&d.path, &d.text, &mut d.draft_id)
        };
        if let Some(p) = path {
            if *id == 0 {
                *id = new_draft_id();
            }
            self.drafts.failed.insert(*id, (p.clone(), text_hash(text), e.to_string()));
        }
    }

    /// Why tab `i` couldn't be saved, when its text is still the same.
    pub(crate) fn save_problem(&self, i: usize) -> Option<String> {
        let (path, text, id) = if i == self.active { (&self.path, &self.text, self.draft_id) } else { (&self.docs[i].path, &self.docs[i].text, self.docs[i].draft_id) };
        let (p, h, e) = self.drafts.failed.get(&id)?;
        (path.as_ref() == Some(p) && *h == text_hash(text)).then(|| format!("{}\n{e}", p.display()))
    }

    /// Added to a question about unsaved changes: which of the tabs `of`
    /// couldn't be saved, and why, and which came back without their file.
    pub(crate) fn save_problems(&self, of: std::ops::Range<usize>) -> String {
        let unsaved: Vec<usize> = of.filter(|&i| if i == self.active { self.dirty() } else { self.docs[i].dirty() }).collect();
        let mut said = String::new();
        for &i in &unsaved {
            let (id, untitled) = if i == self.active { (self.draft_id, self.path.is_none()) } else { (self.docs[i].draft_id, self.docs[i].path.is_none()) };
            if let Some((_, name)) = self.drafts.apart.iter().find(|a| untitled && a.0 == id) {
                said += &format!("\n\n“{name}” was changed again or removed after the assistant changed it. Your text from before is open as an untitled document. Saving that asks where to put it.");
            }
        }
        let list: Vec<String> = unsaved.into_iter().filter_map(|i| self.save_problem(i)).collect();
        if !list.is_empty() {
            said += &format!("\n\nCouldn't be saved so far:\n{}", list.join("\n"));
        }
        said
    }

    /// Tab `i` keeps its text, unsaved, but not its file, which was discarded:
    /// Auto Save would make that again.
    pub(crate) fn untitle(&mut self, i: usize) {
        let front = i == self.active;
        let (path, saved, id) = if front {
            (&mut self.path, &mut self.saved_text, self.draft_id)
        } else {
            let d = &mut self.docs[i];
            (&mut d.path, &mut d.saved_text, d.draft_id)
        };
        (*path, *saved) = (None, String::new());
        // Its draft still names the file.
        self.drafts.written.remove(&id);
    }

    /// Tab `i` is saved: Auto Save starts afresh with it.
    pub(crate) fn save_worked(&mut self, i: usize) {
        let id = if i == self.active { self.draft_id } else { self.docs[i].draft_id };
        self.drafts.failed.remove(&id);
    }

    /// Every frame: keep drafts current, and Auto Save when it's on.
    pub(crate) fn drafts_tick(&mut self, ctx: &egui::Context) {
        if !self.drafts.started {
            self.drafts_start();
        }
        let now = ctx.input(|i| i.time);
        // An assistant's change that starts to wait, or its turn that ends,
        // counts as an edit: when MarkCraft only notices because it's about to
        // close, Auto Save mustn't write over the change before that's asked.
        let assistants: Vec<(bool, bool)> = (0..self.docs.len()).map(|i| (self.agent_undecided(i), self.agent_at_file(i))).collect();
        let h = text_hash(&format!("{:x}{assistants:?}", text_hash(&self.text)));
        if h != self.drafts.last_hash {
            self.drafts.last_hash = h;
            self.drafts.last_edit = now;
        }
        // (Without a folder for drafts, Auto Save still runs.)
        let off = drafts_off(self);
        #[cfg(test)]
        let off = off && self.drafts.dir.is_none();
        if off {
            return;
        }
        if self.drafts.found.swap(0, std::sync::atomic::Ordering::Relaxed) > 0 {
            self.flash(ctx, "Found text from an interrupted save: see File, Recover Unsaved Drafts");
        }
        // Auto Save: documents that have a file are saved shortly after typing stops.
        if self.auto_save && now - self.drafts.last_edit >= AUTO_SAVE_AFTER {
            // About to close: a change nobody decided on is asked about first.
            let failed = if self.about_to_close(ctx) { self.auto_save_docs(true) } else { self.auto_save_now() };
            if !failed.is_empty() {
                // This frame's letters aren't in the document yet: see `after_typing`.
                let what = format!("{}\n\nAuto Save tries again when the text changes. You can also save it yourself.", failed.join("\n\n"));
                self.later.push(crate::Later::AutoSaveFailed(what));
            }
        } else if self.auto_save && self.dirty() && self.path.is_some() {
            ctx.request_repaint_after(std::time::Duration::from_secs_f64((AUTO_SAVE_AFTER - (now - self.drafts.last_edit)).max(0.0) + 0.05));
        }
        let every = if test_drafts_dir().is_some() { 0.2 } else { DRAFT_EVERY };
        if now - self.drafts.last_tick < every && self.drafts.last_tick > 0.0 {
            if self.unsaved_count() > 0 {
                ctx.request_repaint_after(std::time::Duration::from_secs_f64(every));
            }
            return;
        }
        self.drafts.last_tick = now;
        self.write_drafts();
    }

    /// Where this window's drafts are kept, if they are.
    fn drafts_kept_in(&self) -> Option<PathBuf> {
        #[cfg(test)]
        if self.drafts.dir.is_some() {
            return self.drafts.dir.clone();
        }
        drafts_dir().filter(|_| !drafts_off(self))
    }

    /// Tab `i`'s text needs no draft any more: it's saved, or was given up.
    /// (The id is this document's own: no other window's draft has it.)
    pub(crate) fn draft_gone(&mut self, i: usize) {
        self.draft_remove(if i == self.active { self.draft_id } else { self.docs[i].draft_id });
    }

    fn draft_remove(&mut self, id: u64) {
        self.drafts.written.remove(&id);
        if let Some(dir) = self.drafts_kept_in().filter(|_| id != 0) {
            remove_draft(&dir.join(format!("{id:016x}.md")));
        }
    }

    /// Tab `i` was saved. While an assistant is at work on its file, the
    /// draft stays, with the text just saved: that may be changed next.
    pub(crate) fn draft_saved(&mut self, i: usize) {
        // (It was closed and opened again: this text is what counts now.)
        if let Some(k) = self.agent_file(i).and_then(|p| self.closed_at(p)) {
            self.drafts.closed[k].text = if i == self.active { self.text.clone() } else { self.docs[i].text.clone() };
        }
        if self.agent_at_file(i) {
            self.write_drafts();
        } else {
            self.draft_gone(i);
        }
    }

    /// These files were discarded: the texts kept from documents of theirs that
    /// were closed during a turn (what the files had then) went with that.
    pub(crate) fn closed_discarded(&mut self, hit: &dyn Fn(&Path) -> bool) {
        let (gone, stay) = std::mem::take(&mut self.drafts.closed).into_iter().partition(|d| d.path.as_ref().is_some_and(|p| hit(p)));
        self.drafts.closed = stay;
        let gone: Vec<crate::Doc> = gone;
        gone.iter().for_each(|d| self.draft_remove(d.draft_id));
    }

    fn closed_at(&self, path: &Path) -> Option<usize> {
        self.drafts.closed.iter().position(|d| d.path.as_ref().is_some_and(|p| crate::same_file(p, path)))
    }

    /// Tab `i` goes, or gets another document, and the person had their say.
    /// While an assistant is at work on its file, the text it has now stays in
    /// a draft: closing the document doesn't stop the turn.
    pub(crate) fn draft_leaves(&mut self, i: usize) {
        let front = i == self.active;
        let undecided = self.agent_undecided(i);
        let declined = undecided && if front { self.dirty() } else { self.docs[i].dirty() };
        let before = self.agent_file(i).and_then(|p| self.closed_at(p));
        // Closed before, and its change still waits: the text from then counts.
        if let Some(k) = before.filter(|_| declined || !undecided) {
            let d = self.drafts.closed.remove(k);
            self.draft_remove(d.draft_id);
        } else if before.is_some() {
            return self.draft_gone(i);
        }
        if declined || !self.agent_at_file(i) {
            return self.draft_gone(i);
        }
        // What was declined isn't in the file, and isn't kept.
        let doc = if front {
            self.text = self.saved_text.clone();
            self.write_drafts();
            crate::Doc { text: self.text.clone(), saved_text: self.text.clone(), path: self.path.clone(), cursor: 0, draft_id: self.draft_id }
        } else {
            self.docs[i].text = self.docs[i].saved_text.clone();
            self.write_drafts();
            self.docs[i].clone()
        };
        self.drafts.closed.push(doc);
    }

    /// The text of document `id`, if it was closed in the middle of a turn.
    pub(crate) fn closed_text(&self, id: u64) -> Option<&str> {
        self.drafts.closed.iter().find(|d| id != 0 && d.draft_id == id).map(|d| d.text.as_str())
    }

    /// The document in front is now saved as `to`. While an assistant is at
    /// work on the file it had, or its change to that waits, the text from
    /// before is kept as if a document with that file had been closed.
    pub(crate) fn draft_left_behind(&mut self, to: &Path) {
        let Some(old) = self.path.clone().filter(|p| !crate::same_file(p, to) && self.closed_at(p).is_none()) else { return };
        let text = match self.agent_text_before(&old) {
            Some(before) => before,
            None if self.agent_works_on(&old) => self.saved_text.clone(),
            None => return,
        };
        let id = new_draft_id();
        if let Some(endings) = self.endings.get(&self.draft_id).cloned() {
            self.endings.insert(id, endings);
        }
        // (A tab for a moment, as that's what gets a draft.)
        self.docs.push(crate::Doc { text: text.clone(), saved_text: text, path: Some(old), cursor: 0, draft_id: id });
        self.write_drafts();
        self.drafts.closed.extend(self.docs.pop());
    }

    /// The id for a document opened from `path` with `text`: its earlier one if
    /// it was closed in the middle of a turn that hasn't changed it.
    pub(crate) fn draft_id_again(&mut self, path: &Path, text: &str) -> u64 {
        // (Not if the turn's document has another file now: see draft_left_behind.)
        match self.closed_at(path).filter(|&k| self.drafts.closed[k].text == text && self.agent_turn_is_for(self.drafts.closed[k].draft_id)) {
            Some(k) => self.drafts.closed.remove(k).draft_id,
            None => 0,
        }
    }

    /// Before closing asks anything: looks at what assistants changed, and
    /// opens the documents again that were closed before a change to their
    /// file that still waits. They're asked about like any other. When the file
    /// no longer has the assistant's version, someone else's work may be in it:
    /// then the document comes back untitled, so that nothing writes it there.
    pub(crate) fn closed_come_back(&mut self, ctx: &egui::Context) {
        self.agent_notice(ctx);
        for mut d in std::mem::take(&mut self.drafts.closed) {
            let path = d.path.clone().unwrap_or_default();
            let now = std::fs::read_to_string(&path).map(|raw| crate::line_endings::plain(&raw).into_owned());
            let theirs = now.as_ref().is_ok_and(|now| self.agent_version(&path, now));
            d.saved_text = now.unwrap_or_default();
            let open = (0..self.docs.len()).find(|&i| self.agent_file(i).is_some_and(|p| crate::same_file(p, &path)));
            let edited = open.is_some_and(|i| if i == self.active { self.dirty() } else { self.docs[i].dirty() });
            if !d.dirty() || edited || !self.agent_change_waits(&path) {
                self.drafts.closed.push(d);
            } else if !theirs {
                self.drafts.apart.push((d.draft_id, path.file_name().unwrap_or_default().to_string_lossy().into()));
                (d.path, d.saved_text) = (None, String::new());
                self.docs.push(d);
            } else if let Some(i) = open {
                // Opened again since, and it shows the assistant's version.
                self.draft_gone(i);
                self.docs[i] = d;
                if i == self.active {
                    self.activate(i);
                }
            } else {
                self.docs.push(d);
            }
        }
    }

    /// Whether the window was asked to close, or MarkCraft to quit, and
    /// `closing` comes next.
    fn about_to_close(&self, ctx: &egui::Context) -> bool {
        #[cfg(target_os = "macos")]
        if crate::macos_open::quit_waits() {
            return true;
        }
        self.close_waits.is_some() || ctx.input(|i| i.viewport().close_requested())
    }

    /// Whether an assistant may change the file of tab `i`, or did and that
    /// still waits for an answer. The draft has the text from before.
    fn draft_for_assistant(&self, i: usize) -> bool {
        self.agent_at_file(i) || self.agent_undecided(i)
    }

    /// Removes tab `i`'s draft if it needs none: it has no unsaved changes,
    /// and no assistant is at work on it. True when it needs none.
    fn draft_done(&mut self, i: usize, dir: &Path) -> bool {
        let (dirty, id) = if i == self.active { (self.dirty(), self.draft_id) } else { (self.docs[i].dirty(), self.docs[i].draft_id) };
        let done = !dirty && !self.draft_for_assistant(i);
        if done && id != 0 && self.drafts.written.remove(&id).is_some() {
            remove_draft(&dir.join(format!("{id:016x}.md")));
        }
        done
    }

    /// Copies every document with unsaved changes, or with an assistant at
    /// work on its file, to its draft now. Not once closing was agreed to:
    /// what's still unsaved then was given up.
    ///
    /// While someone signs out of Windows in the middle of a key, the draft also
    /// has what's typed but still on its way (`ahead`). The document doesn't, or
    /// it would come twice; a draft that has it stays until it has come.
    pub(crate) fn write_drafts(&mut self) {
        let Some(ahead) = self.ahead.as_mut().filter(|a| a.tab == self.active) else { return self.write_drafts_now() };
        if self.typing_waits {
            // What comes first isn't in the document yet.
            if !ahead.written {
                self.write_drafts_now();
            }
            return;
        }
        ahead.written = true;
        let at = self.text.char_indices().nth(ahead.at).map_or(self.text.len(), |(i, _)| i);
        let with = [&self.text[..at], &ahead.text, &self.text[at..]].concat();
        let text = std::mem::replace(&mut self.text, with);
        self.write_drafts_now();
        self.text = text;
    }

    fn write_drafts_now(&mut self) {
        if self.allow_close {
            return;
        }
        for d in std::mem::take(&mut self.drafts.closed) {
            // (An agent that was lost may have left a change nobody noticed yet.)
            let differs = |p: &Path| std::fs::read_to_string(p).map_or(true, |raw| crate::line_endings::plain(&raw) != d.text);
            if d.path.as_ref().is_some_and(|p| self.agent_works_on(p) || self.agent_change_waits(p) || self.agent_watches(p) && differs(p)) {
                self.drafts.closed.push(d);
            } else {
                self.draft_remove(d.draft_id);
            }
        }
        let Some(dir) = self.drafts_kept_in() else { return };
        let file = |id: u64| dir.join(format!("{id:016x}.md"));
        for i in 0..self.docs.len() {
            if self.draft_done(i, &dir) {
                continue;
            }
            let active = i == self.active;
            let assistant = self.draft_for_assistant(i);
            let id = if active { self.draft_id } else { self.docs[i].draft_id };
            let id = if id != 0 {
                id
            } else {
                let n = new_draft_id();
                if active {
                    self.draft_id = n;
                } else {
                    self.docs[i].draft_id = n;
                }
                n
            };
            let (text, path) = if active { (&self.text, &self.path) } else { (&self.docs[i].text, &self.docs[i].path) };
            let th = (text_hash(text), assistant);
            if self.drafts.written.get(&id) == Some(&th) {
                continue;
            }
            let _ = std::fs::create_dir_all(&dir);
            let title = path.as_ref().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "Untitled".into());
            let mut info = format!("title={title}\nowner={}\n", std::process::id());
            if let Some(p) = path {
                info += &format!("path={}\n", p.display());
            }
            if assistant {
                info += "assistant=1\n"; // the last line: see safe_write::is_our_own_data
            }
            // The note first: another window would offer text that has no owner.
            // (The text is kept even when its note can't be.)
            let noted = crate::safe_write::write(&file(id).with_extension("info"), info).is_ok();
            if crate::safe_write::write(&file(id), &*self.with_endings(i)).is_ok() && noted {
                self.drafts.written.insert(id, th);
            }
        }
    }

    /// The drafts to list for recovery: not those of text that's still open,
    /// here or in another window. Deleting one would leave that text without
    /// its copy until it's changed again.
    fn recoverable(&self) -> Vec<DraftInfo> {
        let mut list = drafts_dir().map(|d| orphan_drafts(&d)).unwrap_or_default();
        let open: Vec<String> = (0..self.docs.len()).map(|i| if i == self.active { self.draft_id } else { self.docs[i].draft_id }).map(|id| format!("{id:016x}.md")).collect();
        list.retain(|d| !d.file.file_name().is_some_and(|n| open.iter().any(|o| n == o.as_str())));
        list
    }

    /// File ▸ Recover Unsaved Drafts…
    pub(crate) fn open_drafts(&mut self) {
        self.drafts.crashed = false;
        self.drafts.problem = None;
        self.drafts.shown.clear();
        self.drafts.delete_all = false;
        self.drafts.window = Some(self.recoverable());
    }

    pub(crate) fn drafts_window(&mut self, ctx: &egui::Context) {
        let Some(list) = self.drafts.window.clone() else { return };
        let p = self.pal();
        let mut open = true;
        let mut recover: Option<DraftInfo> = None;
        let mut delete: Option<PathBuf> = None;
        let mut delete_all = false;
        let mut close = false;
        // Once a draft goes, the next one's buttons come under the pointer. They
        // wait, so that a double-click takes one draft and not two: until the
        // pointer has moved to another (a hand isn't quite still), or 2 seconds.
        let clicked = Id::new("drafts-window-clicked");
        let wait = ctx.data(|d| d.get_temp::<(Pos2, f64)>(clicked)).is_some_and(|(at, time)| {
            let (now, pointer) = ctx.input(|i| (i.time - time, i.pointer.latest_pos()));
            now < 0.6 || now < 2.0 && pointer.is_none_or(|p| p.distance(at) <= 12.0)
        });
        if wait {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }
        // The rest of the window needs at most 242 points, with a problem and the question.
        let list_height = (ctx.content_rect().height() - 268.0).clamp(64.0, 320.0);
        egui::Window::new("Recover Unsaved Drafts")
            .id(Id::new("drafts-window"))
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
            .show(ctx, |ui| {
                ui.set_width(520.0);
                let intro = if self.drafts.crashed {
                    "MarkCraft didn't close properly last time. These documents had unsaved changes:"
                } else if !list.is_empty() && list.iter().all(|d| d.unfinished) {
                    "This text is from saves that were interrupted, by a crash or a power cut for example. Recover it to open it as a new document, or delete it if you don't need it."
                } else {
                    "MarkCraft keeps a copy of each document with unsaved changes. Recover one to open it with those changes."
                };
                ui.add(egui::Label::new(egui::RichText::new(intro).color(p.text)).wrap());
                if let Some(e) = &self.drafts.problem {
                    ui.add_space(4.0);
                    // (It has a path in it, which can be long.)
                    egui::ScrollArea::vertical().id_salt("problem").max_height(64.0).show(ui, |ui| {
                        ui.add(egui::Label::new(egui::RichText::new(e).color(ui.visuals().error_fg_color)).wrap());
                    });
                }
                ui.add_space(8.0);
                if list.is_empty() {
                    ui.label(egui::RichText::new("There are no unsaved drafts.").color(p.muted));
                }
                egui::ScrollArea::vertical().max_height(list_height).show(ui, |ui| {
                    for d in &list {
                        let row = egui::Frame::new().fill(p.sidebar).corner_radius(6).inner_margin(egui::Margin::symmetric(10, 8)).show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal(|ui| {
                                ui.label(egui::RichText::new(&d.title).strong().size(14.0).color(p.heading));
                                ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                                    if ui.add_enabled(!wait, egui::Button::new("Delete")).clicked() {
                                        delete = Some(d.file.clone());
                                    }
                                    if ui.add_enabled(!wait, crate::agent_panel::primary("Recover", &p)).clicked() {
                                        recover = Some(d.clone());
                                    }
                                });
                            });
                            let place = d.path.as_ref().and_then(|x| x.parent()).or(d.left_in.as_deref()).map(tilde).unwrap_or_else(|| if d.unfinished { "folder not known" } else { "never saved" }.into());
                            ui.add(egui::Label::new(egui::RichText::new(format!("{} · {place}", ago(d.written.unwrap_or(d.when)))).size(11.5).color(p.faint)).truncate());
                            if !d.preview.is_empty() {
                                ui.add(egui::Label::new(egui::RichText::new(&d.preview).size(12.0).color(p.muted)).truncate());
                            }
                            if let Some(note) = d.assistant.and_then(FileNow::note) {
                                ui.add(egui::Label::new(egui::RichText::new(note).size(12.0).color(p.text)).wrap());
                            }
                        });
                        // Seen, not further down the list. (The first frame of a window is only measured.)
                        if ui.is_visible() && ui.clip_rect().contains(row.response.rect.center()) && self.drafts.shown.insert(d.file.clone()) && d.unfinished {
                            note_shown(d);
                        }
                        ui.add_space(6.0);
                    }
                });
                let kept = match (list.iter().any(|d| d.unfinished), list.iter().any(|d| !d.unfinished)) {
                    (true, true) => format!("Drafts are kept for {DRAFT_DAYS} days, and text from an interrupted save for {DRAFT_DAYS} days after it was last shown here."),
                    (true, false) => format!("This text is kept for {DRAFT_DAYS} days after it was last shown here."),
                    _ => format!("Drafts are kept for {DRAFT_DAYS} days."),
                };
                ui.add(egui::Label::new(egui::RichText::new(kept).size(11.5).color(p.faint)).wrap());
                ui.add_space(6.0);
                if self.drafts.delete_all && !list.is_empty() {
                    let n = list.len();
                    let unseen = list.iter().filter(|d| d.shown.is_none() && !self.drafts.shown.contains(&d.file)).count();
                    let mut ask = if n == 1 { "Delete this draft?".to_string() } else { format!("Delete all {n} drafts?") };
                    if unseen > 0 {
                        ask += &format!(" {unseen} of them {} been shown here yet: scroll down to see the rest.", if unseen == 1 { "hasn't" } else { "haven't" });
                    }
                    ask += " This can't be undone.";
                    ui.add(egui::Label::new(egui::RichText::new(ask).color(p.text)).wrap());
                    ui.add_space(4.0);
                    // Nothing that deletes may be near where Delete All was, for a
                    // double-click there. The window grows and moves up or down, never
                    // sideways, so what deletes stays at the right.
                    ui.horizontal(|ui| {
                        if ui.button("Cancel").clicked() {
                            self.drafts.delete_all = false;
                        }
                        ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                            if ui.button(if n == 1 { "Delete Draft".to_string() } else { format!("Delete {n} Drafts") }).clicked() {
                                delete_all = true;
                            }
                        });
                    });
                    return;
                }
                ui.horizontal(|ui| {
                    if ui.add_enabled(!list.is_empty(), egui::Button::new("Delete All")).clicked() {
                        self.drafts.delete_all = true;
                    }
                    ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                        if ui.button("Close").clicked() {
                            close = true;
                        }
                    });
                });
            });
        if recover.is_some() || delete.is_some() {
            // The question was about another list.
            self.drafts.delete_all = false;
        }
        // (Not after the keyboard, which leaves the pointer out of it.)
        let wait_for_pointer = || {
            if let Some(at) = ctx.input(|i| i.pointer.interact_pos().filter(|_| i.pointer.any_click())) {
                let time = ctx.input(|i| i.time);
                ctx.data_mut(|d| d.insert_temp(clicked, (at, time)));
            }
        };
        let recover = recover.and_then(|d| match std::fs::read_to_string(&d.file) {
            Ok(draft) => Some((d, draft)),
            Err(e) => {
                self.drafts.problem = Some(format!("Couldn't open “{}”, so it was left as it is:\n{}\n{e}", d.title, d.file.display()));
                // (Saying so moves the rows too.)
                wait_for_pointer();
                None
            }
        });
        if let Some((d, draft)) = recover {
            self.drafts.problem = None;
            let text = crate::line_endings::plain(&draft).into_owned();
            // Back in its own file when that's still there (shown as changed),
            // otherwise as a new, untitled document.
            let path = d.path.filter(|x| x.is_file());
            let on_disk = path.as_ref().and_then(|x| std::fs::read_to_string(x).ok()).unwrap_or_default();
            let saved = crate::line_endings::plain(&on_disk).into_owned();
            if let Some(x) = &path {
                if let Some(i) = (0..self.docs.len()).find(|&i| i != self.active && self.docs[i].path.as_deref() == Some(x.as_path())) {
                    self.switch_tab(ctx, i);
                }
            }
            if path.is_some() && self.path == path {
                let t = text;
                self.agent_apply(ctx, t);
            } else {
                self.new_tab(ctx, Doc { text, saved_text: saved, path, cursor: 0, draft_id: 0 });
                // A draft has its document's line endings. One without \r\n
                // may be from an earlier version, which didn't keep them.
                let endings = if d.crlf { Endings::Crlf } else { Endings::of(if draft.contains("\r\n") { &draft } else { &on_disk }) };
                self.set_endings(self.active, endings);
            }
            remove_draft(&d.file);
            wait_for_pointer();
            let left = self.recoverable();
            self.drafts.window = (!left.is_empty()).then_some(left);
            self.flash(ctx, "Recovered the draft: save it to keep it");
        }
        if let Some(f) = delete {
            remove_draft(&f);
            wait_for_pointer();
            self.drafts.window = Some(self.recoverable());
        }
        if delete_all {
            self.drafts.delete_all = false;
            for d in &list {
                remove_draft(&d.file);
            }
            self.drafts.window = None;
        }
        if !open || close {
            self.drafts.window = None;
            self.drafts.problem = None;
            self.drafts.delete_all = false;
            self.drafts.crashed = false;
        }
    }
}

// ------------------------------------------------------------------ pictures

/// Picture files the editor takes by drag-and-drop or paste.
pub fn is_picture(p: &Path) -> bool {
    p.extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .is_some_and(|e| matches!(e.as_str(), "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "svg" | "tif" | "tiff" | "heic" | "ico"))
}

/// Typora's name for a pasted picture: "image-" and the time to the
/// millisecond (`dateToNumberString` in TypeMark/appsrc/window/frame.js).
pub fn pasted_name(now: &stamp::Stamp) -> String {
    format!("image-{}.png", now.number_string())
}

/// A small local-time stamp without another library: yyyyMMddHHmmssSSS.
pub mod stamp {
    pub struct Stamp {
        pub y: i64,
        pub mo: u32,
        pub d: u32,
        pub h: u32,
        pub mi: u32,
        pub s: u32,
        pub ms: u32,
    }
    impl Stamp {
        pub fn now() -> Stamp {
            let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
            let secs = t.as_secs() as i64 + local_offset_secs();
            let days = secs.div_euclid(86_400);
            let rem = secs.rem_euclid(86_400);
            // The calendar date from days since 1970-01-01 (Howard Hinnant's method).
            let z = days + 719_468;
            let era = z.div_euclid(146_097);
            let doe = z.rem_euclid(146_097);
            let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
            let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
            let mp = (5 * doy + 2) / 153;
            let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
            let mo = (if mp < 10 { mp + 3 } else { mp - 9 }) as u32;
            let y = yoe + era * 400 + i64::from(mo <= 2);
            Stamp { y, mo, d, h: (rem / 3600) as u32, mi: (rem % 3600 / 60) as u32, s: (rem % 60) as u32, ms: t.subsec_millis() }
        }
        pub fn number_string(&self) -> String {
            format!("{:04}{:02}{:02}{:02}{:02}{:02}{:03}", self.y, self.mo, self.d, self.h, self.mi, self.s, self.ms)
        }
    }
    /// The computer's offset from UTC in seconds (from `date +%z`; 0 if unknown).
    fn local_offset_secs() -> i64 {
        static OFF: std::sync::OnceLock<i64> = std::sync::OnceLock::new();
        *OFF.get_or_init(|| {
            #[cfg(unix)]
            if let Ok(o) = std::process::Command::new("date").arg("+%z").output() {
                let s = String::from_utf8_lossy(&o.stdout).trim().to_string();
                if s.len() == 5 {
                    let sign = if s.starts_with('-') { -1 } else { 1 };
                    let h: i64 = s[1..3].parse().unwrap_or(0);
                    let m: i64 = s[3..5].parse().unwrap_or(0);
                    return sign * (h * 3600 + m * 60);
                }
            }
            0
        })
    }
}

/// A name in `dir` that isn't taken yet ("photo.png", "photo-1.png", …).
fn free_name(dir: &Path, name: &str) -> String {
    if !dir.join(name).exists() {
        return name.to_string();
    }
    let p = Path::new(name);
    let stem = p.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "image".into());
    let ext = p.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
    (1..).map(|n| format!("{stem}-{n}{ext}")).find(|n| !dir.join(n).exists()).unwrap()
}

/// Spaces and brackets written so Markdown keeps the path in one piece.
fn md_path(s: &str) -> String {
    s.replace(' ', "%20").replace('(', "%28").replace(')', "%29")
}

impl App {
    /// Where pictures for this document go: a "<name>.assets" folder beside it
    /// (Typora's "Copy image to ./${filename}.assets"), and how the document
    /// refers to that folder. Untitled documents use MarkCraft's own Pictures folder.
    fn picture_home(&self) -> Option<(PathBuf, Option<String>)> {
        match &self.path {
            Some(doc) => {
                let stem = doc.file_stem()?.to_string_lossy().to_string();
                let dir = doc.parent()?.join(format!("{stem}.assets"));
                Some((dir, Some(format!("{stem}.assets"))))
            }
            None => Some((crate::state_path()?.parent()?.join("Pictures"), None)),
        }
    }

    /// Puts `![alt](src)` at the cursor, on its own line.
    fn insert_picture_link(&mut self, ctx: &egui::Context, alt: &str, src: &str) {
        let n = self.text.chars().count();
        let at = self.last_cursor.map(|c| c.1).unwrap_or(n).min(n);
        let bi = find::byte_of(&self.text, at);
        let before_nl = bi == 0 || self.text[..bi].ends_with('\n');
        let after_nl = bi >= self.text.len() || self.text[bi..].starts_with('\n');
        let mut ins = String::new();
        if !before_nl {
            ins.push('\n');
        }
        ins += &format!("![{alt}]({src})");
        if !after_nl {
            ins.push('\n');
        }
        let mut t = self.text.clone();
        t.insert_str(bi, &ins);
        self.agent_apply(ctx, t);
        let end = at + ins.chars().count();
        self.select_range(ctx, end, end, true);
    }

    /// Copies a picture file in beside the document and links it.
    pub(crate) fn add_picture_file(&mut self, ctx: &egui::Context, file: &Path) {
        let alt = file.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
        let Some((dir, rel)) = self.picture_home() else { return };
        // A picture already in the document's folder is linked where it is.
        if let Some(doc_dir) = self.path.as_ref().and_then(|p| p.parent()) {
            if let Ok(inside) = file.strip_prefix(doc_dir) {
                let s = md_path(&inside.to_string_lossy());
                self.insert_picture_link(ctx, &alt, &s);
                return;
            }
        }
        let name = file.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "image.png".into());
        let name = free_name(&dir, &name);
        if let Err(e) = std::fs::create_dir_all(&dir).and_then(|_| std::fs::copy(file, dir.join(&name)).map(|_| ())) {
            self.flash(ctx, format!("Couldn't copy the picture: {e}"));
            return;
        }
        let src = match rel {
            Some(r) => format!("{r}/{name}"),
            None => dir.join(&name).to_string_lossy().to_string(),
        };
        self.insert_picture_link(ctx, &alt, &md_path(&src));
        if self.path.is_none() {
            self.flash(ctx, "Picture added; save the document to keep its pictures beside it");
        }
    }

    /// Pastes a picture from the clipboard (a screenshot, say). Returns false
    /// when the clipboard holds no picture.
    pub(crate) fn paste_picture(&mut self, ctx: &egui::Context) -> bool {
        let Ok(mut cb) = arboard::Clipboard::new() else { return false };
        // A copied picture file (Finder's Copy) comes as a file list.
        if let Ok(files) = cb.get().file_list() {
            let pics: Vec<PathBuf> = files.into_iter().filter(|f| is_picture(f)).collect();
            if !pics.is_empty() {
                for f in pics {
                    self.add_picture_file(ctx, &f);
                }
                return true;
            }
        }
        let Ok(img) = cb.get_image() else { return false };
        let Some(buf) = image::RgbaImage::from_raw(img.width as u32, img.height as u32, img.bytes.into_owned()) else { return false };
        let Some((dir, rel)) = self.picture_home() else { return false };
        let name = free_name(&dir, &pasted_name(&stamp::Stamp::now()));
        if let Err(e) = std::fs::create_dir_all(&dir).map_err(|e| e.to_string()).and_then(|_| buf.save(dir.join(&name)).map_err(|e| e.to_string())) {
            self.flash(ctx, format!("Couldn't save the picture: {e}"));
            return true;
        }
        let src = match rel {
            Some(r) => format!("{r}/{name}"),
            None => dir.join(&name).to_string_lossy().to_string(),
        };
        self.insert_picture_link(ctx, "image", &md_path(&src));
        true
    }

    /// Files dropped on the window: pictures go into the document, Markdown files open.
    pub(crate) fn take_dropped(&mut self, ctx: &egui::Context) {
        let dropped: Vec<PathBuf> = ctx.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).filter(|p| !p.as_os_str().is_empty()).collect());
        for f in dropped {
            if is_picture(&f) {
                self.add_picture_file(ctx, &f);
            } else if f.is_dir() {
                self.set_folder(f.clone());
                self.recent.note_folder(&f);
                self.save_state();
            } else if f.is_file() {
                self.open_when_typed(ctx, &f);
            }
        }
        // A hint while a picture is dragged over the window.
        let hovering = ctx.input(|i| i.raw.hovered_files.iter().any(|f| f.path.as_deref().is_some_and(is_picture)));
        if hovering {
            let screen = ctx.content_rect();
            let painter = ctx.layer_painter(egui::LayerId::new(egui::Order::Foreground, Id::new("drop-hint")));
            painter.rect_filled(screen, 0.0, Color32::from_black_alpha(40));
            painter.text(screen.center(), Align2::CENTER_CENTER, "Drop to add the picture", FontId::proportional(20.0), Color32::WHITE);
        }
    }

    /// Format ▸ Insert Local Image…
    pub(crate) fn pick_picture(&mut self, ctx: &egui::Context) {
        let mut d = rfd::FileDialog::new()
            .set_title("Insert Local Image")
            .add_filter("Pictures", &["png", "jpg", "jpeg", "gif", "webp", "bmp", "svg", "tif", "tiff"]);
        if let Some(dir) = self.path.as_ref().and_then(|p| p.parent()) {
            d = d.set_directory(dir);
        }
        if let Some(files) = d.pick_files() {
            for f in files {
                self.add_picture_file(ctx, &f);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stamps_and_names() {
        let s = stamp::Stamp { y: 2026, mo: 3, d: 4, h: 5, mi: 6, s: 7, ms: 8 };
        assert_eq!(s.number_string(), "20260304050607008");
        assert_eq!(pasted_name(&s), "image-20260304050607008.png");
        let now = stamp::Stamp::now();
        assert!(now.y >= 2025 && (1..=12).contains(&now.mo) && (1..=31).contains(&now.d));
        let dir = std::env::temp_dir().join(format!("mc-free-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.png"), b"x").unwrap();
        assert_eq!(free_name(&dir, "a.png"), "a-1.png");
        assert_eq!(free_name(&dir, "b.png"), "b.png");
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(md_path("My Pics (1).png"), "My%20Pics%20%281%29.png");
        assert!(is_picture(Path::new("x.JPG")) && !is_picture(Path::new("x.md")));
    }

    #[test]
    fn folder_search_finds_the_same_in_a_windows_file() {
        let dir = std::env::temp_dir().join(format!("markcraft-search-endings-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("lf.md"), "one\ntwo\nmore\n").unwrap();
        std::fs::write(dir.join("crlf.md"), "one\r\ntwo\r\nmore\r\n").unwrap();
        let ctx = egui::Context::default();
        let mut app = App::for_test();
        app.set_folder(dir.clone());
        app.search.q.text = "one$|two\\nmore".into();
        app.search.q.regex = true;
        let started = std::time::Instant::now();
        let mut time = 0.0;
        while app.search.done_for.is_none() {
            assert!(started.elapsed().as_secs() < 30, "no answer");
            time += 1.0;
            let mut out = ctx.run_ui(egui::RawInput { time: Some(time), ..Default::default() }, |ui| app.search_tick(&ui.ctx().clone()));
            out.textures_delta.clear();
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let mut found: Vec<_> = app.search.results.iter().map(|r| (r.path.file_name().unwrap().to_string_lossy().to_string(), r.total)).collect();
        found.sort();
        assert_eq!(found, [("crlf.md".to_string(), 2), ("lf.md".to_string(), 2)]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn text_from_an_interrupted_save_can_be_recovered() {
        let dir = std::env::temp_dir().join(format!("markcraft-left-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (docs, drafts) = (dir.join("docs"), dir.join("drafts"));
        std::fs::create_dir_all(&docs).unwrap();
        std::fs::create_dir_all(&drafts).unwrap();
        let three_days_ago = std::time::SystemTime::now() - std::time::Duration::from_secs(3 * 86_400);
        // Left by a MarkCraft that's still running, and by one that isn't.
        let leave = |id: u32| {
            let t = three_days_ago.duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
            let p = docs.join(format!("{}markcraft-{id}-{t:x}-0.tmp", if cfg!(windows) { '~' } else { '.' }));
            std::fs::write(&p, "# Lost and found\n").unwrap();
            std::fs::OpenOptions::new().write(true).open(&p).unwrap().set_modified(three_days_ago).unwrap();
            p
        };
        let (busy, left) = (leave(4_000_000_001), leave(4_000_000_002));
        let session = drafts.join("session-4000000001.lock");
        let lock = std::fs::File::create(&session).unwrap();
        lock.try_lock().unwrap();
        std::fs::write(drafts.join("session-4000000002.lock"), "").unwrap();
        assert!(is_running(&drafts, Some(4_000_000_001)) && is_running(&drafts, None) && is_running(&drafts, Some(std::process::id())));
        let clear = || crate::safe_write::clear_leftovers(&docs, Holds::Documents, &drafts, |id| is_running(&drafts, id));
        assert_eq!(clear(), 1);
        assert!(busy.exists() && !left.exists());
        // What a start-up looks at to offer a crashed window's drafts is still there.
        assert!(drafts.join("session-4000000002.lock").exists());
        // File, Recover Unsaved Drafts lists it, with where it was and its age.
        let list = orphan_drafts(&drafts);
        assert_eq!(list.len(), 1);
        assert_eq!((list[0].title.as_str(), list[0].preview.as_str()), ("Unfinished save", "# Lost and found"));
        assert_eq!((list[0].left_in.as_deref(), &list[0].path), (Some(docs.as_path()), &None));
        assert_eq!(ago(list[0].written.unwrap()), "3 days ago");
        // It has its full time in Drafts, however old it is.
        assert_eq!(ago(list[0].when), "just now");
        // (Let go of outright: a program another test is just starting can have the file open too.)
        lock.unlock().unwrap();
        assert!(!is_running(&drafts, Some(4_000_000_001)) && !is_running(&drafts, None));
        assert_eq!(clear(), 1);
        assert!(!busy.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The whole way through the app: what start-up clears, and what a save does.
    #[test]
    fn interrupted_saves_are_cleared_at_start_up_and_after_a_save() {
        // In a process of its own, whose settings folder is a temporary one.
        const HOME: &str = "MARKCRAFT_TEST_CLEARING";
        let Some(dir) = std::env::var_os(HOME).map(PathBuf::from) else {
            let dir = std::env::temp_dir().join(format!("markcraft-clearing-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            let out = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "extras::tests::interrupted_saves_are_cleared_at_start_up_and_after_a_save"])
                .envs([HOME, "HOME", "APPDATA", "XDG_CONFIG_HOME"].map(|v| (v, &dir)))
                .env_remove("MW_DRAFTS_DIR")
                .output()
                .unwrap();
            let _ = std::fs::remove_dir_all(&dir);
            let said = String::from_utf8_lossy(&out.stdout);
            assert!(out.status.success() && said.contains("1 passed"), "{said}{}", String::from_utf8_lossy(&out.stderr));
            return;
        };
        let state = crate::state_path().unwrap();
        let (settings, drafts) = (state.parent().unwrap(), drafts_dir().unwrap());
        assert!(settings.starts_with(&dir) && drafts.starts_with(&dir), "never the person's own folders");
        let docs = ["front", "tab"].map(|n| dir.join(n));
        for d in docs.iter().map(|d| d.join("inside")).chain([settings.join("themes"), drafts.clone()]) {
            std::fs::create_dir_all(d).unwrap();
        }
        let leave = |folder: &Path, text: &str| {
            static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
            let t = std::time::SystemTime::now() - std::time::Duration::from_secs(3 * 86_400);
            let (nanos, n) = (t.duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos(), N.fetch_add(1, std::sync::atomic::Ordering::Relaxed));
            let p = folder.join(format!("{}markcraft-4000000002-{nanos:x}-{n}.tmp", if cfg!(windows) { '~' } else { '.' }));
            std::fs::write(&p, text).unwrap();
            std::fs::OpenOptions::new().write(true).open(&p).unwrap().set_modified(t).unwrap();
            p
        };
        let gone = |files: &[PathBuf]| {
            let start = std::time::Instant::now();
            while files.iter().any(|f| f.exists()) {
                assert!(start.elapsed().as_secs() < 20, "still there: {files:?}");
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
        };
        let texts = || {
            let mut v: Vec<String> = list_drafts(&drafts).iter().map(|d| std::fs::read_to_string(&d.file).unwrap()).collect();
            v.sort();
            v
        };
        let ctx = egui::Context::default();
        let window = || {
            let mut app = App::for_test();
            // Settings are saved here (they're in the temporary folder).
            app.shot = None;
            crate::agent::NO_SAVE.store(false, std::sync::atomic::Ordering::Relaxed);
            app
        };

        // One window writes its real settings and a draft...
        let mut app = window();
        app.save_state();
        app.agent.settings.save();
        app.text = "a draft".into();
        app.path = Some(docs[0].join("a.md"));
        app.drafts_tick(&ctx);
        app.drafts_end();
        let note = std::fs::read_dir(&drafts).unwrap().flatten().map(|e| e.path()).find(|p| p.extension().is_some_and(|x| x == "info")).unwrap();
        // ...and each of those was also interrupted once.
        let [state, agents, note] = [state.clone(), state.with_file_name("agents.json"), note].map(|p| std::fs::read_to_string(p).unwrap());
        let known = [leave(settings, &state), leave(settings, &agents), leave(&drafts, &note), leave(&drafts, "a newer draft")];
        let inside = [leave(&settings.join("themes"), "x"), leave(&docs[0].join("inside"), "x"), leave(&docs[1].join("inside"), "x")];
        crate::made_here::note_for_test(&sessions_dir().unwrap(), 9, true);
        let left = [leave_from(&docs[0], "left in front", Some(9)), leave_from(&docs[1], "left in a tab", Some(9))];
        let theirs = leave_from(&docs[0], "a colleague's", Some(8));

        // The next one deletes the settings and notes, and keeps the draft's text.
        let mut app = window();
        app.drafts_start();
        gone(&known);
        assert_eq!(texts(), ["a draft", "a newer draft"]);
        assert!(left.iter().all(|p| p.exists()), "a document's folder waits for a save there");

        // Saving clears the document's folder, whichever tab it's in.
        app.text = "saved".into();
        app.write_to(&docs[0].join("a.md")).unwrap();
        gone(&left[..1]);
        assert!(left[1].exists());
        app.docs.push(Doc { text: "saved".into(), saved_text: String::new(), path: Some(docs[1].join("b.md")), cursor: 0, draft_id: 0 });
        app.write_tab(app.docs.len() - 1).unwrap();
        gone(&left[1..]);
        assert_eq!(texts(), ["a draft", "a newer draft", "left in a tab", "left in front"]);
        // Again within the hour: not looked at.
        let later = leave(&docs[0], "later");
        app.write_to(&docs[0].join("a.md")).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(300));
        assert!(later.exists());
        assert!(inside.iter().all(|p| p.exists()), "never the folders inside");
        assert!(theirs.exists(), "only what this computer's MarkCraft made");
        // And it says so, once the count (added just after the last move) is in.
        let start = std::time::Instant::now();
        while !app.status.as_ref().is_some_and(|(s, _)| s.contains("interrupted save")) {
            assert!(start.elapsed().as_secs() < 20, "nothing was said");
            std::thread::sleep(std::time::Duration::from_millis(5));
            app.drafts_tick(&ctx);
        }
        app.drafts_end();
    }

    /// Runs a test in a process of its own, whose home is a temporary folder:
    /// the folder there, and None in the process that started it.
    fn in_own_home(test: &str) -> Option<PathBuf> {
        const HOME: &str = "MARKCRAFT_TEST_HOME";
        if let Some(dir) = std::env::var_os(HOME).map(PathBuf::from) {
            assert!(drafts_dir().unwrap().starts_with(&dir), "never the person's own folder");
            std::fs::create_dir_all(drafts_dir().unwrap()).unwrap();
            return Some(dir);
        }
        let dir = std::env::temp_dir().join(format!("markcraft-{test}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", &format!("extras::tests::{test}")])
            .envs([HOME, "HOME", "APPDATA", "XDG_CONFIG_HOME"].map(|v| (v, &dir)))
            .env_remove("MW_DRAFTS_DIR")
            .output()
            .unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        let said = String::from_utf8_lossy(&out.stdout);
        assert!(out.status.success() && said.contains("1 passed"), "{said}{}", String::from_utf8_lossy(&out.stderr));
        None
    }

    #[test]
    fn signing_out_keeps_the_text_as_a_draft_and_the_session_open() {
        use crate::question::{SignOut, sign_out_for_test};
        let Some(home) = in_own_home("signing_out_keeps_the_text_as_a_draft_and_the_session_open") else { return };
        let file = home.join("a.md");
        std::fs::write(&file, "one\n").unwrap();
        let (mut app, _) = start();
        app.auto_save = true;
        app.spell_on = false;
        app.agent.settings.open = false;
        (app.path, app.saved_text, app.text) = (Some(file.clone()), "one\n".into(), "one\n".into());
        let ctx = egui::Context::default();
        crate::setup_fonts(&ctx, None, None, None);
        let mut window = eframe::Frame::_new_kittest();
        let mut frame = |app: &mut App, time: f64| {
            let mut raw = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1000.0, 800.0))), time: Some(time), ..Default::default() };
            eframe::App::raw_input_hook(app, &ctx, &mut raw);
            let mut out = ctx.run_ui(raw, |ui| {
                eframe::App::logic(app, &ui.ctx().clone(), &mut window);
                eframe::App::ui(app, ui, &mut window);
            });
            out.textures_delta.clear();
        };
        frame(&mut app, 1.0);
        // Each time long after typing stopped: Auto Save would be due.
        for (how, time) in [(SignOut::Asked, 100.0), (SignOut::Certain, 200.0)] {
            sign_out_for_test(how);
            app.text.push_str("typed\n");
            app.cmds.push(crate::Cmd::Save);
            frame(&mut app, time);
            let draft = drafts_dir().unwrap().join(format!("{:016x}.md", app.draft_id));
            assert_eq!(std::fs::read_to_string(draft).unwrap(), app.text, "{how:?}");
            assert_eq!(std::fs::read_to_string(&file).unwrap(), "one\n", "{how:?}: the document isn't saved");
            assert!(app.drafts.lock.as_ref().is_some_and(|(p, _)| p.exists()) && !app.allow_close, "{how:?}");
            // Nor once Auto Save would have waited long enough.
            frame(&mut app, time + 10.0);
            assert_eq!(std::fs::read_to_string(&file).unwrap(), "one\n", "{how:?}: Auto Save waits too");
        }
        // Cancelled: what waited goes on.
        sign_out_for_test(SignOut::No);
        frame(&mut app, 211.0);
        assert_eq!((std::fs::read_to_string(&file).unwrap(), app.cmds.len()), (app.text.clone(), 0));
        // Or Windows ends it there: the next start (as another process) offers the text.
        sign_out_for_test(SignOut::Certain);
        app.text.push_str("more\n");
        frame(&mut app, 300.0);
        let (lock, held) = app.drafts.lock.take().unwrap();
        drop(held);
        std::fs::rename(&lock, lock.with_file_name("session-4000000001.lock")).unwrap();
        let id = format!("{:016x}", app.draft_id);
        let note = drafts_dir().unwrap().join(format!("{id}.info"));
        let said = std::fs::read_to_string(&note).unwrap().replace(&format!("owner={}\n", std::process::id()), "owner=4000000001\n");
        std::fs::write(&note, said).unwrap();
        let (mut next, offered) = start();
        assert_eq!(offered, [id]);
        next.drafts_end();
    }

    #[test]
    fn signing_out_while_an_assistants_change_waits_keeps_the_text_from_before() {
        use crate::question::{SignOut, sign_out_for_test};
        let Some(home) = in_own_home("signing_out_while_an_assistants_change_waits_keeps_the_text_from_before") else { return };
        let file = home.join("a.md");
        std::fs::write(&file, "mine\n").unwrap();
        let (mut app, _) = start();
        app.load(&file);
        let s = &mut app.agent.settings;
        (s.selected, s.auto_edits) = (0, false);
        s.agents[0].kind = crate::agent::Kind::Acp;
        s.agents[0].command = "markcraft-no-such-agent".into();
        let ctx = egui::Context::default();
        app.agent_say(&ctx, "Improve this");
        std::thread::sleep(std::time::Duration::from_millis(30));
        std::fs::write(&file, "the assistant's\n").unwrap();
        let mut window = eframe::Frame::_new_kittest();
        for how in [SignOut::Asked, SignOut::Certain] {
            sign_out_for_test(how);
            let _ = ctx.run_logic(&Default::default(), |ctx| eframe::App::logic(&mut app, ctx, &mut window));
            assert!(app.agent_undecided(app.active) && !app.allow_close, "{how:?}");
            assert!(app.drafts.lock.as_ref().is_some_and(|(p, _)| p.exists()), "{how:?}: the session stays open");
        }
        // Windows ends it. The next start is another process.
        let (lock, held) = app.drafts.lock.take().unwrap();
        drop(held);
        std::fs::rename(&lock, lock.with_file_name("session-4000000001.lock")).unwrap();
        let note = drafts_dir().unwrap().join(format!("{:016x}.info", app.draft_id));
        let said = std::fs::read_to_string(&note).unwrap();
        assert!(said.ends_with("\nassistant=1\n"), "{said}");
        std::fs::write(&note, said.replace(&format!("owner={}\n", std::process::id()), "owner=4000000001\n")).unwrap();
        sign_out_for_test(SignOut::No);
        let (mut next, offered) = start();
        assert_eq!(offered, [format!("{:016x}", app.draft_id)]);
        assert_eq!(std::fs::read_to_string(note.with_extension("md")).unwrap(), "mine\n");
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "the assistant's\n");
        next.drafts_end();
    }

    fn days_ago(n: u64) -> std::time::SystemTime {
        std::time::SystemTime::now() - std::time::Duration::from_secs(n * 86_400)
    }

    /// In a process without a home folder.
    #[test]
    fn auto_save_works_without_a_settings_folder() {
        const FILE: &str = "MARKCRAFT_TEST_NO_SETTINGS";
        let Some(file) = std::env::var_os(FILE).map(PathBuf::from) else {
            let file = std::env::temp_dir().join(format!("markcraft-no-settings-{}.md", std::process::id()));
            std::fs::write(&file, "one\n").unwrap();
            let mut test = std::process::Command::new(std::env::current_exe().unwrap());
            for v in ["HOME", "APPDATA", "XDG_CONFIG_HOME", "MW_DRAFTS_DIR"] {
                test.env_remove(v);
            }
            let out = test.args(["--exact", "extras::tests::auto_save_works_without_a_settings_folder"]).env(FILE, &file).output().unwrap();
            let _ = std::fs::remove_file(&file);
            let said = String::from_utf8_lossy(&out.stdout);
            assert!(out.status.success() && said.contains("1 passed"), "{said}{}", String::from_utf8_lossy(&out.stderr));
            return;
        };
        assert_eq!(drafts_dir(), None);
        let (mut app, _) = start();
        app.load(&file);
        app.auto_save = true;
        app.text.push_str("two\n");
        let ctx = egui::Context::default();
        for time in [1.0, 10.0] {
            let raw = egui::RawInput { time: Some(time), ..Default::default() };
            ctx.run_ui(raw, |ui| app.drafts_tick(&ui.ctx().clone())).textures_delta.clear();
        }
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "one\ntwo\n");
    }

    /// A draft last written so many days ago, with this note.
    fn old_draft(name: &str, text: &[u8], note: &str, days: u64) -> PathBuf {
        let p = drafts_dir().unwrap().join(format!("{name}.md"));
        std::fs::write(&p, text).unwrap();
        std::fs::write(p.with_extension("info"), note).unwrap();
        std::fs::OpenOptions::new().write(true).open(&p).unwrap().set_modified(days_ago(days)).unwrap();
        p
    }

    /// A start of MarkCraft: which drafts it offers.
    fn start() -> (App, Vec<String>) {
        let mut app = App::for_test();
        app.shot = None;
        app.drafts_start();
        let mut names: Vec<String> = app.drafts.window.iter().flatten().map(|d| d.file.file_stem().unwrap().to_string_lossy().to_string()).collect();
        names.sort();
        (app, names)
    }

    /// Draws the recovery window a few times, clicking the button with this
    /// text (the first one), and returns all the text in it.
    fn draw(app: &mut App, click: Option<&str>) -> String {
        let ctx = egui::Context::default();
        crate::setup_fonts(&ctx, None, None, None);
        let mut said = String::new();
        let mut events = Vec::new();
        for frame in 0..8 {
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1000.0, 800.0))),
                events: std::mem::take(&mut events),
                ..Default::default()
            };
            let mut out = ctx.run_ui(input, |ui| app.drafts_window(&ui.ctx().clone()));
            out.textures_delta.clear();
            let texts: Vec<(String, Pos2)> = out
                .shapes
                .iter()
                .filter_map(|s| if let Shape::Text(t) = &s.shape { Some((t.galley.text().to_string(), t.visual_bounding_rect().center())) } else { None })
                .collect();
            said = texts.iter().map(|t| t.0.as_str()).collect::<Vec<_>>().join("\n");
            if let (3 | 4, Some(what)) = (frame, click) {
                let at = texts.iter().find(|t| t.0 == what).unwrap_or_else(|| panic!("no {what} in: {said}")).1;
                events = vec![egui::Event::PointerMoved(at), egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed: frame == 3, modifiers: Default::default() }];
            }
        }
        said
    }

    #[test]
    fn text_from_interrupted_saves_is_offered_until_its_seen_and_decided() {
        if in_own_home("text_from_interrupted_saves_is_offered_until_its_seen_and_decided").is_none() {
            return;
        }
        let left = old_draft("left", b"my words", "title=Unfinished save\nfrom=/x\nwritten=1700000000\n", 40);
        let ordinary = old_draft("ordinary", b"a draft", "title=a.md\nowner=4000000001\n", 2);
        let expired = old_draft("expired", b"an old draft", "title=b.md\nowner=4000000001\n", 15);
        let info = || std::fs::read_to_string(left.with_extension("info")).unwrap();
        // Never seen: it's there however old it is, and offered at every start.
        for _ in 0..3 {
            let (mut app, offered) = start();
            assert_eq!(offered, ["left"], "and ordinary drafts only after a crash");
            assert!(left.exists() && ordinary.exists() && !expired.exists());
            assert!(!app.drafts.crashed);
            app.drafts_end();
        }
        assert!(!info().contains("shown="));
        // Seen, but not decided: offered again, and its 14 days have started.
        let (mut app, _) = start();
        let said = draw(&mut app, None);
        assert!(said.contains("Unfinished save") && said.contains("interrupted") && !said.contains("didn't close properly"), "{said}");
        app.drafts_end();
        assert_eq!(info().matches("\nshown=").count(), 1, "{}", info());
        assert!(info().starts_with("title=Unfinished save\nfrom=/x\nwritten=1700000000\n"));
        let seen = |days: u64| {
            let t = days_ago(days).duration_since(std::time::UNIX_EPOCH).unwrap().as_secs();
            std::fs::write(left.with_extension("info"), format!("title=Unfinished save\nfrom=/x\nwritten=1700000000\nshown={t}\n")).unwrap();
        };
        seen(13);
        let (mut app, offered) = start();
        assert_eq!(offered, ["left"]);
        // Closing the window doesn't decide either.
        draw(&mut app, Some("Close"));
        assert!(app.drafts.window.is_none());
        app.drafts_end();
        // (Seen again just now, so it has another 14 days.)
        assert_eq!(list_drafts(&drafts_dir().unwrap()).iter().find(|d| d.file == left).map(|d| ago(d.shown.unwrap())).as_deref(), Some("just now"));
        seen(15);
        let (mut app, offered) = start();
        app.drafts_end();
        assert!(offered.is_empty() && !left.exists());
        // Deleted: not offered again.
        let left = old_draft("left", b"my words", "title=Unfinished save\nfrom=/x\nwritten=1700000000\n", 40);
        let (mut app, _) = start();
        draw(&mut app, Some("Delete"));
        app.drafts_end();
        assert!(!left.exists());
        let (mut app, offered) = start();
        app.drafts_end();
        assert!(offered.is_empty());
    }

    #[test]
    fn only_text_in_view_counts_as_shown() {
        if in_own_home("only_text_in_view_counts_as_shown").is_none() {
            return;
        }
        for i in 0..30 {
            old_draft(&format!("{i:02}"), b"my words", "title=Unfinished save\nfrom=/x\nwritten=1700000000\n", i);
        }
        let (mut app, offered) = start();
        assert_eq!(offered.len(), 30);
        draw(&mut app, None);
        app.drafts_end();
        let mut drafts = list_drafts(&drafts_dir().unwrap());
        drafts.sort_by(|a, b| a.file.cmp(&b.file));
        let shown = drafts.iter().take_while(|d| d.shown.is_some()).count();
        assert!((2..10).contains(&shown), "{shown}");
        assert!(drafts[shown..].iter().all(|d| d.shown.is_none()));
    }

    #[test]
    fn a_draft_that_cant_be_read_is_kept() {
        if in_own_home("a_draft_that_cant_be_read_is_kept").is_none() {
            return;
        }
        let p = old_draft("left", b"my words \xff", "title=Unfinished save\nfrom=/x\nwritten=1700000000\n", 1);
        let (mut app, _) = start();
        let (tabs, text) = (app.docs.len(), app.text.clone());
        let said = draw(&mut app, Some("Recover"));
        assert!(said.contains("Couldn't open") && said.contains(&*p.to_string_lossy()), "{said}");
        assert_eq!(std::fs::read(&p).unwrap(), b"my words \xff");
        assert!(p.with_extension("info").exists());
        assert_eq!((app.docs.len(), &app.text), (tabs, &text));
        // Once it can be read it opens, and then it goes.
        std::fs::write(&p, "my words").unwrap();
        draw(&mut app, Some("Recover"));
        app.drafts_end();
        assert_eq!(app.text, "my words");
        assert!(app.drafts.problem.is_none() && !p.exists());
    }

    const NOTE: &str = "title=Unfinished save\nfrom=/x\nwritten=1700000000\n";

    #[test]
    fn delete_all_asks_first_and_says_how_many() {
        if in_own_home("delete_all_asks_first_and_says_how_many").is_none() {
            return;
        }
        for i in 0..30 {
            old_draft(&format!("{i:02}"), b"my words", NOTE, i);
        }
        let dir = drafts_dir().unwrap();
        let (mut app, _) = start();
        let said = draw(&mut app, Some("Delete All"));
        let drafts = list_drafts(&dir);
        assert_eq!(drafts.len(), 30, "nothing goes before the answer");
        let unseen = drafts.iter().filter(|d| d.shown.is_none()).count();
        assert!(said.contains("Delete all 30 drafts?") && said.contains(&format!("{unseen} of them haven't been shown")), "{unseen}: {said}");
        let said = draw(&mut app, Some("Cancel"));
        assert!(!said.contains("Delete all 30") && said.contains("Delete All"), "{said}");
        assert_eq!(list_drafts(&dir).len(), 30);
        draw(&mut app, Some("Delete All"));
        draw(&mut app, Some("Delete 30 Drafts"));
        app.drafts_end();
        assert!(list_drafts(&dir).is_empty() && app.drafts.window.is_none());
        // One that's in view.
        old_draft("one", b"my words", NOTE, 1);
        let (mut app, _) = start();
        let said = draw(&mut app, Some("Delete All"));
        app.drafts_end();
        assert!(said.contains("Delete this draft?") && !said.contains("haven't been shown"), "{said}");
        assert_eq!(list_drafts(&dir).len(), 1);
    }

    #[test]
    fn recovered_text_is_offered_whatever_happened_to_its_note() {
        let Some(home) = in_own_home("recovered_text_is_offered_whatever_happened_to_its_note") else { return };
        let (docs, dir) = (home.join("docs"), drafts_dir().unwrap());
        std::fs::create_dir_all(&docs).unwrap();
        let t = days_ago(3);
        let nanos = t.duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let p = docs.join(format!("{}markcraft-4000000002-{nanos:x}-0.tmp", if cfg!(windows) { '~' } else { '.' }));
        std::fs::write(&p, "my words").unwrap();
        std::fs::OpenOptions::new().write(true).open(&p).unwrap().set_modified(t).unwrap();
        assert_eq!(crate::safe_write::clear_leftovers(&docs, Holds::Documents, &dir, |_| false), 1);
        let draft = list_drafts(&dir).remove(0).file;
        let info = draft.with_extension("info");
        let whole = std::fs::read_to_string(&info).unwrap();
        // Cut off anywhere, empty, and missing.
        for cut in (0..=whole.len()).filter(|&n| whole.is_char_boundary(n)).map(Some).chain([None]) {
            match cut {
                Some(n) => std::fs::write(&info, &whole[..n]).unwrap(),
                None => std::fs::remove_file(&info).unwrap(),
            }
            std::fs::OpenOptions::new().write(true).open(&draft).unwrap().set_modified(days_ago(40)).unwrap();
            let (mut app, offered) = start();
            app.drafts_end();
            assert!(draft.exists(), "expired unseen: {cut:?}");
            assert_eq!(offered.len(), 1, "not offered: {cut:?}");
            assert_eq!(app.drafts.window.as_ref().unwrap()[0].title, "Unfinished save");
        }
        // Its days still start when it's seen, and end.
        let (mut app, _) = start();
        draw(&mut app, None);
        app.drafts_end();
        let shown = list_drafts(&dir)[0].shown;
        assert_eq!(shown.map(ago).as_deref(), Some("just now"));
        let secs = |t: std::time::SystemTime| t.duration_since(std::time::UNIX_EPOCH).unwrap().as_secs();
        let note = std::fs::read_to_string(&info).unwrap().replace(&format!("shown={}", secs(shown.unwrap())), &format!("shown={}", secs(days_ago(15))));
        std::fs::write(&info, note).unwrap();
        let (mut app, _) = start();
        app.drafts_end();
        assert!(!draft.exists());
    }

    #[test]
    fn recovered_text_is_offered_once_while_markcraft_runs() {
        if in_own_home("recovered_text_is_offered_once_while_markcraft_runs").is_none() {
            return;
        }
        old_draft("left", b"my words", NOTE, 1);
        old_draft("crashed", b"a draft", "title=a.md\nowner=4000000003\n", 1);
        // Another window is open: this is New Window.
        let first = std::fs::File::create(drafts_dir().unwrap().join("session-4000000001.lock")).unwrap();
        first.try_lock().unwrap();
        std::fs::write(drafts_dir().unwrap().join("session-4000000003.lock"), "").unwrap();
        let (mut app, offered) = start();
        // (What a crashed window left is offered as before.)
        assert_eq!(offered, ["crashed"]);
        // File, Recover Unsaved Drafts still lists it.
        app.open_drafts();
        assert_eq!(app.drafts.window.as_ref().unwrap().len(), 2);
        app.drafts_end();
        first.unlock().unwrap();
        let (mut app, offered) = start();
        assert_eq!(offered, ["left"]);
        let said = draw(&mut app, None);
        app.drafts_end();
        assert!(said.contains("14 days"), "{said}");
    }

    #[test]
    fn a_wrong_clock_doesnt_expire_recovered_text() {
        if in_own_home("a_wrong_clock_doesnt_expire_recovered_text").is_none() {
            return;
        }
        // Seen in 2020, long before it was written.
        let p = old_draft("left", b"my words", &format!("{NOTE}shown=1580000000\n"), 2);
        let (mut app, offered) = start();
        app.drafts_end();
        assert_eq!(offered, ["left"]);
        assert!(p.exists());
    }

    /// The recovery window with a real double-click where Delete All is: true
    /// if the first click asked. `aside` is how far from its middle, `gap` how
    /// many frames pass before the second click.
    fn double_click_delete_all(app: &mut App, size: Vec2, aside: Vec2, gap: usize) -> bool {
        let ctx = egui::Context::default();
        crate::setup_fonts(&ctx, None, None, None);
        let mut at = Pos2::ZERO;
        let mut asked = false;
        for frame in 0..gap + 12 {
            let press = |pressed| vec![egui::Event::PointerMoved(at), egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() }];
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
                time: Some(frame as f64 * 0.02),
                events: match frame {
                    5 => press(true),
                    6 => press(false),
                    f if f == 6 + gap => press(true),
                    f if f == 7 + gap => press(false),
                    _ => Vec::new(),
                },
                ..Default::default()
            };
            let mut out = ctx.run_ui(input, |ui| app.drafts_window(&ui.ctx().clone()));
            out.textures_delta.clear();
            asked |= app.drafts.delete_all;
            if frame == 4 {
                let button = out.shapes.iter().find_map(|s| if let Shape::Text(t) = &s.shape { (t.galley.text() == "Delete All").then(|| t.visual_bounding_rect()) } else { None });
                at = button.unwrap().center() + aside;
            }
        }
        asked
    }

    #[test]
    fn a_double_click_on_delete_all_deletes_nothing() {
        if in_own_home("a_double_click_on_delete_all_deletes_nothing").is_none() {
            return;
        }
        let dir = drafts_dir().unwrap();
        let mut deleted = Vec::new();
        for n in [1, 2, 3, 5, 8, 30] {
            // (The smallest MarkCraft's window can be, or where the button is still in view.)
            for size in [Vec2::new(560.0, if n <= 3 { 380.0 } else { 440.0 }), Vec2::new(1000.0, 800.0), Vec2::new(2560.0, 1440.0)] {
                for (x, y, gap) in [(0.0, 0.0, 1), (0.0, 0.0, 12), (0.0, 8.0, 1), (0.0, 8.0, 4), (0.0, -8.0, 4), (-30.0, 8.0, 4), (30.0, 8.0, 4), (30.0, -8.0, 4)] {
                    let aside = Vec2::new(x, y);
                    for i in 0..n {
                        old_draft(&format!("{i:02}"), b"my words", NOTE, i);
                    }
                    let (mut app, _) = start();
                    assert!(double_click_delete_all(&mut app, size, aside, gap), "{n}: Delete All wasn't clicked");
                    app.drafts_end();
                    let left = list_drafts(&dir).len() as u64;
                    if left != n {
                        deleted.push(format!("{} of {n} at {size:?}, {aside:?} aside, after {gap} frames", n - left));
                    }
                }
            }
        }
        assert!(deleted.is_empty(), "{}", deleted.join("\n"));
    }

    #[test]
    fn a_date_too_large_to_add_to_keeps_the_text() {
        if in_own_home("a_date_too_large_to_add_to_keeps_the_text").is_none() {
            return;
        }
        // Up to the last date there is, and past it. (Windows' is much earlier.)
        for secs in (0..64).map(|b| u64::MAX >> b).chain((0..90_000).step_by(43_200).map(|n| i64::MAX as u64 - n)).filter(|&s| s > 100_000_000_000) {
            let p = old_draft("left", b"my words", &format!("{NOTE}shown={secs}\n"), 40);
            let (mut app, offered) = start();
            assert_eq!(offered, ["left"], "{secs}");
            draw(&mut app, None);
            app.drafts_end();
            assert!(p.exists(), "{secs}");
            // Seen: its note is right again.
            assert_eq!(list_drafts(&drafts_dir().unwrap())[0].shown.map(ago).as_deref(), Some("just now"), "{secs}");
        }
    }

    #[test]
    fn windows_that_start_together_keep_their_session_files() {
        let dir = std::env::temp_dir().join(format!("markcraft-together-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        for round in 0..40u32 {
            let ready = std::sync::Barrier::new(8);
            let done = std::sync::atomic::AtomicBool::new(false);
            let held: Vec<_> = std::thread::scope(|s| {
                // (More that look for ended ones all the time.)
                for _ in 0..4 {
                    s.spawn(|| {
                        while !done.load(std::sync::atomic::Ordering::Relaxed) {
                            sessions(&dir);
                        }
                    });
                }
                let starts: Vec<_> = (0..8)
                    .map(|i| {
                        let (dir, ready) = (&dir, &ready);
                        s.spawn(move || {
                            let id = 4_000_000_001 + round * 8 + i;
                            ready.wait();
                            sessions(dir);
                            let held = hold_session(dir, id);
                            sessions(dir);
                            (id, held)
                        })
                    })
                    .collect();
                let held = starts.into_iter().map(|t| t.join()).collect::<Vec<_>>();
                done.store(true, std::sync::atomic::Ordering::Relaxed);
                held.into_iter().map(|h| h.unwrap()).collect()
            });
            for (id, held) in &held {
                assert!(held.is_some(), "round {round}: {id} has no session file");
                assert!(is_running(&dir, Some(*id)), "round {round}: {id} isn't known to be running");
            }
            let live = sessions(&dir).0;
            assert_eq!(live.len(), 8, "round {round}: {live:?}");
            for (path, file) in held.into_iter().filter_map(|h| h.1) {
                file.unlock().unwrap();
                drop(file);
                std::fs::remove_file(path).unwrap();
            }
        }
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0, "nothing else is left");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn text_thats_open_isnt_in_the_recovery_list() {
        if in_own_home("text_thats_open_isnt_in_the_recovery_list").is_none() {
            return;
        }
        let dir = drafts_dir().unwrap();
        let (mut app, _) = start();
        let ctx = egui::Context::default();
        let tick = |app: &mut App, time: f64| {
            let mut out = ctx.run_ui(egui::RawInput { time: Some(time), ..Default::default() }, |ui| app.drafts_tick(&ui.ctx().clone()));
            out.textures_delta.clear();
        };
        // Unsaved text here in front and in another tab, and in another window.
        app.text = "in front".into();
        app.new_tab(&egui::Context::default(), Doc { text: "in a tab".into(), saved_text: String::new(), path: None, cursor: 0, draft_id: 0 });
        tick(&mut app, 100.0);
        assert_eq!(list_drafts(&dir).len(), 2);
        old_draft("other", b"another window's", "title=a.md\nowner=4000000001\n", 0);
        let other = std::fs::File::create(dir.join("session-4000000001.lock")).unwrap();
        other.try_lock().unwrap();
        app.open_drafts();
        assert!(app.drafts.window.as_ref().unwrap().is_empty(), "{:?}", app.drafts.window);
        // What isn't open anywhere is listed, even if its process had this one's number.
        old_draft("crashed", b"a crashed window's", &format!("title=b.md\nowner={}\n", std::process::id()), 1);
        old_draft("left", b"my words", NOTE, 1);
        let titles = |app: &App| app.drafts.window.iter().flatten().map(|d| d.title.clone()).collect::<Vec<_>>();
        app.open_drafts();
        let mut both = titles(&app);
        both.sort();
        assert_eq!(both, ["Unfinished save", "b.md"]);
        // Neither deleting one nor recovering one brings the open ones in.
        draw(&mut app, Some("Delete"));
        assert_eq!(app.drafts.window.as_ref().unwrap().len(), 1);
        draw(&mut app, Some("Recover"));
        assert!(app.drafts.window.is_none(), "{:?}", app.drafts.window);
        app.drafts_end();
        other.unlock().unwrap();
        let mut kept: Vec<String> = list_drafts(&dir).iter().map(|d| std::fs::read_to_string(&d.file).unwrap()).collect();
        kept.sort();
        assert_eq!(kept, ["another window's", "in a tab", "in front"]);
    }

    /// The recovery window drawn 20 times a second until `end`, with a click
    /// at each of these times, where the first button with this text was
    /// before them, plus how far from it. Returns the last frame's texts and
    /// where they are, only those that can be seen.
    fn clicks(app: &mut App, size: Vec2, what: &str, at: &[(f64, Vec2)], end: f64) -> Vec<(String, Rect)> {
        let ctx = egui::Context::default();
        crate::setup_fonts(&ctx, None, None, None);
        let screen = Rect::from_min_size(Pos2::ZERO, size);
        let (mut texts, mut button) = (Vec::<(String, Rect)>::new(), None);
        for frame in 0..(end * 20.0) as usize {
            let mut events = Vec::new();
            for (t, aside) in at {
                let first = (t * 20.0).round() as usize;
                if (first..first + 2).contains(&frame) {
                    let near = button.get_or_insert_with(|| texts.iter().find(|t| t.0 == what).unwrap_or_else(|| panic!("no {what} in {texts:?}")).1.center());
                    let pos = *near + *aside;
                    events.push(egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed: frame == first, modifiers: Default::default() });
                } else if frame + 1 == first {
                    // The pointer gets there just before.
                    let near = button.unwrap_or_else(|| texts.iter().find(|t| t.0 == what).unwrap().1.center());
                    events.push(egui::Event::PointerMoved(near + *aside));
                }
            }
            let input = egui::RawInput { screen_rect: Some(screen), time: Some(frame as f64 / 20.0), events, ..Default::default() };
            let mut out = ctx.run_ui(input, |ui| app.drafts_window(&ui.ctx().clone()));
            out.textures_delta.clear();
            texts = seen(&out.shapes, screen);
        }
        texts
    }

    /// The texts that are wholly in view, and where.
    fn seen(shapes: &[egui::epaint::ClippedShape], screen: Rect) -> Vec<(String, Rect)> {
        shapes
            .iter()
            .filter_map(|s| if let Shape::Text(t) = &s.shape { Some((t.galley.text().to_string(), t.visual_bounding_rect(), s.clip_rect)) } else { None })
            .filter(|(_, r, clip)| clip.intersect(screen).expand(0.5).contains_rect(*r))
            .map(|(t, r, _)| (t, r))
            .collect()
    }

    #[test]
    fn a_double_click_takes_one_draft() {
        if in_own_home("a_double_click_takes_one_draft").is_none() {
            return;
        }
        let dir = drafts_dir().unwrap();
        let mut wrong = Vec::new();
        for what in ["Delete", "Recover"] {
            for n in [1, 2, 3, 5, 8, 30] {
                for size in [Vec2::new(560.0, 380.0), Vec2::new(1000.0, 800.0)] {
                    // Quick, slow, and with a hand that isn't still.
                    for (gap, x, y) in [(0.1, 0.0, 0.0), (0.1, 0.0, 7.0), (0.1, 0.0, -7.0), (0.3, 6.0, 8.0), (0.3, 14.0, 8.0), (0.9, 3.0, 3.0), (1.5, 0.0, 0.0)] {
                        for d in list_drafts(&dir) {
                            remove_draft(&d.file);
                        }
                        for i in 0..n {
                            // (Only some have a second line, so the rows aren't all as high.)
                            old_draft(&format!("{i:02}"), if i % 3 == 1 { b"" } else { b"my words" }, NOTE, i);
                        }
                        let (mut app, _) = start();
                        let tabs = app.docs.len();
                        clicks(&mut app, size, what, &[(0.4, Vec2::ZERO), (0.4 + gap, Vec2::new(x, y))], gap + 1.0);
                        app.drafts_end();
                        let gone = n - list_drafts(&dir).len() as u64;
                        let opened = app.docs.len() - tabs;
                        if gone != 1 || dir.join("00.md").exists() || opened > 1 {
                            wrong.push(format!("{what}: {gone} of {n} gone, {opened} opened at {size:?}, {gap} s, {x} {y} aside"));
                        }
                    }
                }
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    #[test]
    fn a_double_click_on_a_draft_that_cant_be_read_takes_no_other() {
        if in_own_home("a_double_click_on_a_draft_that_cant_be_read_takes_no_other").is_none() {
            return;
        }
        let dir = drafts_dir().unwrap();
        let mut wrong = Vec::new();
        for size in [Vec2::new(560.0, 380.0), Vec2::new(1000.0, 800.0)] {
            for n in [2, 3, 5, 8] {
                for bad in 0..n {
                    // The rows move down by about half a row, so a hand that slips up is at the one before.
                    for (gap, x, y) in [(0.1, 0.0, 0.0), (0.1, 0.0, -18.0), (0.3, 4.0, -18.0), (0.3, 0.0, -26.0), (0.5, 0.0, 7.0), (0.9, 3.0, 3.0), (1.5, 0.0, 0.0)] {
                        for d in list_drafts(&dir) {
                            remove_draft(&d.file);
                        }
                        for i in 0..n {
                            // (Without a second line the rows are low: another one's buttons are near.)
                            old_draft(&format!("{i:02}"), if i == bad { b"\xff" } else { b"" }, NOTE, i);
                        }
                        let (mut app, _) = start();
                        let tabs = app.docs.len();
                        let rows: Vec<f32> = clicks(&mut app, size, "", &[], 0.5).iter().filter(|t| t.0 == "Recover").map(|t| t.1.center().y).collect();
                        // Further down the list, not in view.
                        let Some(row) = rows.get(bad as usize) else { continue };
                        let down = row - rows[0];
                        clicks(&mut app, size, "Recover", &[(0.4, Vec2::new(0.0, down)), (0.4 + gap, Vec2::new(x, down + y))], gap + 1.0);
                        app.drafts_end();
                        let (left, opened) = (list_drafts(&dir).len() as u64, app.docs.len() - tabs);
                        if left != n || opened != 0 || app.drafts.problem.is_none() {
                            wrong.push(format!("number {bad} of {n}: {left} left, {opened} opened at {size:?}, {gap} s, {x} {y} aside"));
                        }
                    }
                }
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    #[test]
    fn a_draft_is_never_seen_without_its_owner() {
        if in_own_home("a_draft_is_never_seen_without_its_owner").is_none() {
            return;
        }
        let dir = drafts_dir().unwrap();
        let (mut app, _) = start();
        let ctx = egui::Context::default();
        let mut time = 100.0;
        let mut tick = |app: &mut App| {
            time += 100.0;
            let mut out = ctx.run_ui(egui::RawInput { time: Some(time), ..Default::default() }, |ui| app.drafts_tick(&ui.ctx().clone()));
            out.textures_delta.clear();
        };
        // Another window looks all the time while new drafts are written.
        let done = std::sync::atomic::AtomicBool::new(false);
        let (looks, without) = std::thread::scope(|s| {
            let other = s.spawn(|| {
                let (mut looks, mut without) = (0, 0);
                while !done.load(std::sync::atomic::Ordering::Relaxed) {
                    looks += 1;
                    without += list_drafts(&dir).iter().filter(|d| d.owner.is_none()).count();
                }
                (looks, without)
            });
            for i in 0..40 {
                app.draft_id = 0;
                app.text = format!("text {i}");
                tick(&mut app);
            }
            done.store(true, std::sync::atomic::Ordering::Relaxed);
            other.join().unwrap()
        });
        assert_eq!(list_drafts(&dir).len(), 40);
        assert!(looks > 40 && without == 0, "{without} without in {looks} looks");
        for d in list_drafts(&dir) {
            remove_draft(&d.file);
        }

        // Stopped between the two, there's a note without its text: nothing to offer.
        let files = || std::fs::read_dir(&dir).unwrap().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "md" || x == "info")).count();
        let note = dir.join(format!("{:016x}.info", app.draft_id));
        std::fs::write(&note, "title=Untitled\nowner=4000000001\n").unwrap();
        std::fs::write(dir.join("session-4000000001.lock"), "").unwrap();
        let (mut next, offered) = start();
        next.open_drafts();
        assert!(offered.is_empty() && !next.drafts.crashed && next.drafts.window.as_ref().unwrap().is_empty());
        // It isn't in the way of the text, and goes with it once that's saved.
        app.text = "more".into();
        tick(&mut app);
        assert_eq!((files(), list_drafts(&dir)[0].owner), (2, Some(std::process::id())));
        app.saved_text = app.text.clone();
        tick(&mut app);
        assert_eq!(files(), 0);
        app.drafts_end();
    }

    #[test]
    fn drafts_can_be_deleted_one_after_another() {
        if in_own_home("drafts_can_be_deleted_one_after_another").is_none() {
            return;
        }
        let dir = drafts_dir().unwrap();
        // With the pointer left where it is, and going to the next one down each time.
        for (gap, next) in [(2.5, false), (0.7, true)] {
            for i in 0..8 {
                old_draft(&format!("{i:02}"), b"my words", NOTE, i);
            }
            let (mut app, _) = start();
            let rows: Vec<f32> = clicks(&mut app, Vec2::new(1000.0, 800.0), "", &[], 0.5).iter().filter(|t| t.0 == "Delete").map(|t| t.1.center().y).collect();
            let down = if next { rows[1] - rows[0] } else { 0.0 };
            let at: Vec<(f64, Vec2)> = (0..4).map(|i| (0.4 + gap * f64::from(i), Vec2::new(0.0, down * i as f32))).collect();
            clicks(&mut app, Vec2::new(1000.0, 800.0), "Delete", &at, 0.4 + gap * 4.0);
            app.drafts_end();
            assert_eq!(list_drafts(&dir).len(), 4, "{gap} {down}");
        }
    }

    #[test]
    fn the_recovery_window_fits_the_smallest_window() {
        if in_own_home("the_recovery_window_fits_the_smallest_window").is_none() {
            return;
        }
        let small = Vec2::new(560.0, 380.0);
        let screen = Rect::from_min_size(Pos2::ZERO, small);
        for n in [0, 1, 3, 5, 8, 30] {
            // From interrupted saves, ordinary ones, and both (which says the most).
            for kind in 0..3 {
                for problem in [None, Some("It couldn't be opened. ".repeat(4)), Some(format!("/{}", "a long folder/".repeat(70)))] {
                    let dir = drafts_dir().unwrap();
                    for d in list_drafts(&dir) {
                        remove_draft(&d.file);
                    }
                    for i in 0..n {
                        let from = if kind == 0 || kind == 2 && i % 2 == 0 { "from=/x\n" } else { "" };
                        old_draft(&format!("{i:02}"), b"my words", &format!("title=number {i}\n{from}"), i % 10);
                    }
                    let said = format!("{n} {kind} {}", problem.as_ref().map_or(0, |p| p.len()));
                    let mut app = App::for_test();
                    app.shot = None;
                    app.open_drafts();
                    app.drafts.problem = problem;
                    assert_eq!(app.drafts.window.as_ref().unwrap().len() as u64, n);
                    let ctx = egui::Context::default();
                    crate::setup_fonts(&ctx, None, None, None);
                    let draw = |app: &mut App, frames: usize, wheel: f32| {
                        let mut texts = Vec::new();
                        for _ in 0..frames {
                            let mut events = vec![egui::Event::PointerMoved(screen.center())];
                            if wheel != 0.0 {
                                events.push(egui::Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta: Vec2::new(0.0, wheel), phase: egui::TouchPhase::Move, source: egui::MouseWheelSource::Wheel, modifiers: Default::default() });
                            }
                            let mut out = ctx.run_ui(egui::RawInput { screen_rect: Some(screen), events, ..Default::default() }, |ui| app.drafts_window(&ui.ctx().clone()));
                            out.textures_delta.clear();
                            texts = seen(&out.shapes, screen);
                        }
                        let window = ctx.memory(|m| m.area_rect(Id::new("drafts-window"))).unwrap();
                        assert!(screen.contains_rect(window), "{said}: {window:?}");
                        texts.into_iter().map(|t| t.0).collect::<Vec<_>>()
                    };
                    let has = |texts: &[String], what: &str| assert!(texts.iter().any(|t| t == what), "{said}: no {what} in {texts:?}");
                    let texts = draw(&mut app, 8, 0.0);
                    for what in ["Recover Unsaved Drafts", "Delete All", "Close"] {
                        has(&texts, what);
                    }
                    if n == 0 {
                        continue;
                    }
                    let first = app.drafts.window.as_ref().unwrap()[0].title.clone();
                    let last = app.drafts.window.as_ref().unwrap()[n as usize - 1].title.clone();
                    has(&texts, &first);
                    for ask in [false, true] {
                        app.drafts.delete_all = ask;
                        draw(&mut app, 8, 0.0);
                        // To the last one, and its buttons, by scrolling.
                        let texts = draw(&mut app, 60, -200.0);
                        has(&texts, &last);
                        has(&texts, "Delete");
                        has(&texts, "Recover");
                        for what in if ask { vec!["Cancel".to_string(), if n == 1 { "Delete Draft".into() } else { format!("Delete {n} Drafts") }] } else { vec!["Delete All".into(), "Close".into()] } {
                            has(&texts, &what);
                        }
                    }
                }
            }
        }
    }

    /// Leaves a temporary file from three days ago; no session is a 1.2.4 name.
    fn leave_from(folder: &Path, text: &str, session: Option<u64>) -> PathBuf {
        static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let (t, n) = (days_ago(3), N.fetch_add(1, std::sync::atomic::Ordering::Relaxed));
        let nanos = t.duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let session = session.map(|s| format!("-{s:016x}")).unwrap_or_default();
        let p = folder.join(format!("{}markcraft-4000000002-{nanos:x}-{n}{session}.tmp", if cfg!(windows) { '~' } else { '.' }));
        std::fs::write(&p, text).unwrap();
        std::fs::OpenOptions::new().write(true).open(&p).unwrap().set_modified(t).unwrap();
        p
    }

    /// Saves a document in a folder and waits until that has been cleared: the texts in Drafts then.
    fn save_and_clear(app: &mut App, folder: &Path) -> Vec<String> {
        let drafts = drafts_dir().unwrap();
        // One of ours, made last, shows when it's done with the others: it's
        // in a folder of its own, cleared by the same thread after this one.
        let last = folder.with_extension("last");
        std::fs::create_dir_all(&last).unwrap();
        let known = 0xffff_0000_0000_0000 | app.docs.len() as u64;
        let sign = leave_from(&last, "the last one", Some(known));
        let _ = std::fs::remove_file(sessions_dir().unwrap().join(format!("{known:016x}")));
        crate::made_here::note_for_test(&sessions_dir().unwrap(), known, true);
        app.text = "saved".into();
        app.write_to(&folder.join("a.md")).unwrap();
        assert!(app.drafts.cleared.contains_key(folder), "a save looks at the folder");
        app.clear_leftovers(vec![(folder.to_path_buf(), Holds::Documents), (last, Holds::Documents)]);
        let start = std::time::Instant::now();
        while sign.exists() {
            assert!(start.elapsed().as_secs() < 20, "never cleared");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let mut v: Vec<String> = list_drafts(&drafts).iter().map(|d| std::fs::read_to_string(&d.file).unwrap()).filter(|t| t != "the last one").collect();
        v.sort();
        v.dedup();
        v
    }

    #[test]
    fn only_what_this_computer_left_in_a_shared_folder_is_moved() {
        let Some(home) = in_own_home("only_what_this_computer_left_in_a_shared_folder_is_moved") else { return };
        let docs = home.join("docs");
        std::fs::create_dir_all(&docs).unwrap();
        let sessions = sessions_dir().unwrap();
        let (mut app, _) = start();
        // Three windows of this computer, one of another computer whose
        // settings are synced with ours, and one whose note is damaged.
        for s in [1, 2, 3, 5] {
            crate::made_here::note_for_test(&sessions, s, true);
        }
        crate::made_here::note_for_test(&sessions, 4, false);
        let damaged = sessions.join(format!("{:016x}", 5));
        let whole = std::fs::read_to_string(&damaged).unwrap();
        std::fs::write(&damaged, &whole[..40]).unwrap();
        let ours = [1, 2, 3].map(|s| leave_from(&docs, &format!("window {s}"), Some(s)));
        let others = [
            leave_from(&docs, "another computer", Some(4)),
            leave_from(&docs, "a damaged note", Some(5)),
            leave_from(&docs, "a colleague", Some(6)),
            leave_from(&docs, "MarkCraft 1.2.4", None),
        ];
        assert_eq!(save_and_clear(&mut app, &docs), ["window 1", "window 2", "window 3"]);
        assert!(ours.iter().all(|p| !p.exists()) && others.iter().all(|p| p.exists()));
        app.drafts_end();
        // In MarkCraft's own folders the names of before are still cleared.
        let own = leave_from(&drafts_dir().unwrap(), "a draft from 1.2.4", None);
        let (app, _) = start();
        let begun = std::time::Instant::now();
        while own.exists() {
            assert!(begun.elapsed().as_secs() < 20, "never cleared");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        drop(app);
    }

    /// With files this computer surely made, so that nothing else keeps them where they are.
    #[test]
    fn a_folder_is_looked_at_once_an_hour_and_never_the_ones_inside() {
        let Some(home) = in_own_home("a_folder_is_looked_at_once_an_hour_and_never_the_ones_inside") else { return };
        let (drafts, docs, other) = (drafts_dir().unwrap(), home.join("docs"), home.join("other"));
        let settings = crate::state_path().unwrap().parent().unwrap().to_path_buf();
        let folders_inside = [docs.join("inside"), settings.join("themes"), drafts.join("inside")];
        for d in folders_inside.iter().chain([&other]) {
            std::fs::create_dir_all(d).unwrap();
        }
        crate::made_here::note_for_test(&sessions_dir().unwrap(), 7, true);
        let leave = |folder: &Path, text: &str| leave_from(folder, text, Some(7));
        let gone = |p: &Path| {
            let begun = std::time::Instant::now();
            while p.exists() {
                assert!(begun.elapsed().as_secs() < 20, "never cleared: {}", p.display());
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
        };
        let inside: Vec<PathBuf> = folders_inside.iter().map(|d| leave(d, "inside")).collect();
        let own = [leave(&settings, "in the settings"), leave(&drafts, "in Drafts")];
        let (mut app, _) = start();
        own.iter().for_each(|p| gone(p));
        let save = |app: &mut App, folder: &Path| {
            app.text = "saved".into();
            app.write_to(&folder.join("a.md")).unwrap();
        };
        let first = leave(&docs, "first");
        save(&mut app, &docs);
        gone(&first);
        // Again within the hour: only another folder is looked at.
        let (later, elsewhere) = (leave(&docs, "later"), leave(&other, "elsewhere"));
        save(&mut app, &docs);
        save(&mut app, &other);
        gone(&elsewhere);
        std::thread::sleep(std::time::Duration::from_millis(300));
        assert!(later.exists(), "looked at again within the hour");
        assert!(inside.iter().all(|p| p.exists()), "looked in the folders inside");
        // Those rules were all that kept them: an hour later, and after a save
        // in the folder inside, they're moved.
        match std::time::Instant::now().checked_sub(std::time::Duration::from_secs(3601)) {
            Some(t) => *app.drafts.cleared.get_mut(&docs).unwrap() = t,
            // (A computer that was started less than an hour ago can't say that.)
            None => app.drafts.cleared.clear(),
        }
        save(&mut app, &docs);
        gone(&later);
        assert!(inside[0].exists());
        save(&mut app, &folders_inside[0]);
        gone(&inside[0]);
        app.drafts_end();
    }

    #[test]
    fn a_session_that_cant_be_noted_changes_nothing_else() {
        let Some(home) = in_own_home("a_session_that_cant_be_noted_changes_nothing_else") else { return };
        let docs = home.join("docs");
        std::fs::create_dir_all(&docs).unwrap();
        // Something else has the folder's name.
        std::fs::write(sessions_dir().unwrap(), "in the way").unwrap();
        let (mut app, _) = start();
        let p = leave_from(&docs, "my words", Some(crate::made_here::session()));
        app.text = "saved".into();
        app.write_to(&docs.join("a.md")).unwrap();
        assert_eq!(std::fs::read_to_string(docs.join("a.md")).unwrap(), "saved");
        app.drafts_end();
        let running = |id| is_running(&drafts_dir().unwrap(), id);
        let made_here = |s| crate::made_here::is_ours(&sessions_dir().unwrap(), s);
        assert_eq!(crate::safe_write::clear_made_here(&docs, &drafts_dir().unwrap(), running, made_here), 0);
        assert!(p.exists());
    }

    #[test]
    fn what_a_crash_right_after_the_start_leaves_is_known_as_ours() {
        const CRASH: &str = "MARKCRAFT_TEST_CRASH";
        if let Some(p) = std::env::var_os(CRASH).map(PathBuf::from) {
            // The very first thing after the start.
            let mut app = App::for_test();
            app.shot = None;
            app.note_session();
            crate::safe_write::tests::save_and_crash(&p, "my words");
        }
        let Some(home) = in_own_home("what_a_crash_right_after_the_start_leaves_is_known_as_ours") else { return };
        let docs = home.join("docs");
        std::fs::create_dir_all(&docs).unwrap();
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "extras::tests::what_a_crash_right_after_the_start_leaves_is_known_as_ours"])
            .env(CRASH, docs.join("a.md"))
            .output()
            .unwrap();
        assert!(!out.status.success());
        let left: Vec<PathBuf> = std::fs::read_dir(&docs).unwrap().flatten().map(|e| e.path()).collect();
        assert_eq!(left.len(), 1, "{left:?}\n{}", String::from_utf8_lossy(&out.stderr));
        // Three days later: the same file with an older time.
        let name = left[0].file_name().unwrap().to_str().unwrap().to_string();
        let mut parts: Vec<String> = name.split('-').map(str::to_string).collect();
        parts[2] = format!("{:x}", days_ago(3).duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos());
        let aged = docs.join(parts.join("-"));
        std::fs::rename(&left[0], &aged).unwrap();
        std::fs::OpenOptions::new().write(true).open(&aged).unwrap().set_modified(days_ago(3)).unwrap();
        let (mut app, _) = start();
        assert_eq!(save_and_clear(&mut app, &docs), ["my words"]);
        app.drafts_end();
        assert!(!aged.exists());
    }

    #[test]
    fn recent_lists() {
        let mut r = Recent::default();
        for i in 0..12 {
            r.note_file(Path::new(&format!("/nowhere/f{i}.md")));
        }
        assert_eq!(r.files.len(), RECENT_FILES);
        assert_eq!(r.files[0], Path::new("/nowhere/f11.md"));
        r.note_file(Path::new("/nowhere/f5.md"));
        assert_eq!(r.files[0], Path::new("/nowhere/f5.md"));
        assert_eq!(r.files.iter().filter(|f| f.ends_with("f5.md")).count(), 1);
        r.note_folder(Path::new("/nowhere/dir"));
        assert_eq!(r.entries().last().unwrap(), Path::new("/nowhere/dir"));
        assert_eq!(Recent::label(Path::new("/nowhere/a.md")), "a.md — /nowhere");
    }
}
