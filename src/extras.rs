//! Find and Replace, the sidebar's folder Search, Open Quickly, File ▸ Open
//! Recent, Auto Save with draft recovery, and pictures added by drag-and-drop
//! or paste.

use crate::menu::Cmd;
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
    /// What was last written for each draft id.
    written: HashMap<u64, u64>,
    last_tick: f64,
    /// The text's fingerprint last frame and when it last changed (Auto Save waits for a pause).
    last_hash: u64,
    pub last_edit: f64,
    /// The recovery window's list, when it's open.
    pub window: Option<Vec<DraftInfo>>,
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
pub fn list_drafts() -> Vec<DraftInfo> {
    let Some(dir) = drafts_dir() else { return Vec::new() };
    let Ok(rd) = std::fs::read_dir(&dir) else { return Vec::new() };
    let mut out = Vec::new();
    for e in rd.flatten() {
        let f = e.path();
        if f.extension().is_none_or(|x| x != "md") {
            continue;
        }
        let meta = std::fs::read_to_string(f.with_extension("info")).unwrap_or_default();
        let mut path = None;
        let mut owner = None;
        let mut title = String::from("Untitled");
        for l in meta.lines() {
            if let Some(v) = l.strip_prefix("path=") {
                path = Some(PathBuf::from(v));
            } else if let Some(v) = l.strip_prefix("title=") {
                title = v.to_string();
            } else if let Some(v) = l.strip_prefix("owner=") {
                owner = v.trim().parse().ok();
            }
        }
        let text = std::fs::read_to_string(&f).unwrap_or_default();
        let preview: String = text.lines().map(str::trim).filter(|l| !l.is_empty()).take(2).collect::<Vec<_>>().join(" ").chars().take(120).collect();
        let when = e.metadata().and_then(|m| m.modified()).unwrap_or(std::time::UNIX_EPOCH);
        out.push(DraftInfo { file: f, title, path, when, preview, owner });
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

/// Drafts that belong to no running window (shown for recovery).
pub fn orphan_drafts(dir: &Path) -> Vec<DraftInfo> {
    let (live, _) = sessions(dir);
    list_drafts().into_iter().filter(|d| d.owner.is_none_or(|o| !live.contains(&o) || o == std::process::id())).collect()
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
    /// Start-up: notice an unfinished last session and tidy old drafts.
    fn drafts_start(&mut self) {
        self.drafts.started = true;
        if drafts_off(self) {
            return;
        }
        let Some(dir) = drafts_dir() else { return };
        let _ = std::fs::create_dir_all(&dir);
        let old = std::time::Duration::from_secs(DRAFT_DAYS * 86_400);
        for d in list_drafts() {
            if std::time::SystemTime::now().duration_since(d.when).is_ok_and(|age| age > old) {
                remove_draft(&d.file);
            }
        }
        // Another MarkCraft window may be running: only a window that stopped
        // without closing properly leaves drafts to recover.
        let (_, ended) = sessions(&dir);
        let drafts: Vec<DraftInfo> = list_drafts()
            .into_iter()
            .filter(|d| match d.owner {
                Some(o) => ended.contains(&o),
                None => ended.contains(&0),
            })
            .collect();
        self.drafts.crashed = !drafts.is_empty();
        if self.drafts.crashed {
            self.drafts.window = Some(drafts);
        }
        // This window's own session file, held locked while it runs.
        let lock = dir.join(format!("session-{}.lock", std::process::id()));
        if let Ok(f) = std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(&lock) {
            if f.try_lock().is_ok() {
                self.drafts.lock = Some((lock, f));
            }
        }
    }

    /// A clean exit: the next start won't offer recovery.
    pub(crate) fn drafts_end(&mut self) {
        if drafts_off(self) {
            return;
        }
        // What was saved on the way out needs no draft any more.
        if let Some(dir) = drafts_dir() {
            for i in 0..self.docs.len() {
                self.draft_done(i, &dir);
            }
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
        let mut failed = Vec::new();
        for i in 0..self.docs.len() {
            let front = i == self.active;
            let (path, dirty) = if front { (self.path.clone(), self.dirty()) } else { (self.docs[i].path.clone(), self.docs[i].dirty()) };
            let Some(p) = path else { continue };
            if !dirty {
                self.save_worked(i);
                continue;
            }
            if self.save_problem(i).is_some() || self.agent_holds(i) {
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
    /// couldn't be saved, and why.
    pub(crate) fn save_problems(&self, of: std::ops::Range<usize>) -> String {
        let list: Vec<String> = of
            .filter(|&i| if i == self.active { self.dirty() } else { self.docs[i].dirty() })
            .filter_map(|i| self.save_problem(i))
            .collect();
        if list.is_empty() { String::new() } else { format!("\n\nCouldn't be saved so far:\n{}", list.join("\n")) }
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
        let h = text_hash(&self.text);
        if h != self.drafts.last_hash {
            self.drafts.last_hash = h;
            self.drafts.last_edit = now;
        }
        if drafts_off(self) {
            return;
        }
        // Auto Save: documents that have a file are saved shortly after typing stops.
        if self.auto_save && now - self.drafts.last_edit >= AUTO_SAVE_AFTER {
            let failed = self.auto_save_now();
            if !failed.is_empty() {
                let _ = rfd::MessageDialog::new()
                    .set_level(rfd::MessageLevel::Error)
                    .set_title("Auto Save couldn't save")
                    .set_description(format!("{}\n\nAuto Save tries again when the text changes. You can also save it yourself.", failed.join("\n\n")))
                    .show();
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

    /// Removes tab `i`'s draft if it has no unsaved changes. True when it hasn't.
    fn draft_done(&mut self, i: usize, dir: &Path) -> bool {
        let (dirty, id) = if i == self.active { (self.dirty(), self.draft_id) } else { (self.docs[i].dirty(), self.docs[i].draft_id) };
        if !dirty && id != 0 && self.drafts.written.remove(&id).is_some() {
            remove_draft(&dir.join(format!("{id:016x}.md")));
        }
        !dirty
    }

    /// Copies every document with unsaved changes to its draft now.
    pub(crate) fn write_drafts(&mut self) {
        let dir = if drafts_off(self) { None } else { drafts_dir() };
        #[cfg(test)]
        let dir = self.drafts.dir.clone().or(dir);
        let Some(dir) = dir else { return };
        let file = |id: u64| dir.join(format!("{id:016x}.md"));
        for i in 0..self.docs.len() {
            if self.draft_done(i, &dir) {
                continue;
            }
            let active = i == self.active;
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
            let th = text_hash(text);
            if self.drafts.written.get(&id) == Some(&th) {
                continue;
            }
            let _ = std::fs::create_dir_all(&dir);
            let title = path.as_ref().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "Untitled".into());
            let mut info = format!("title={title}\nowner={}\n", std::process::id());
            if let Some(p) = path {
                info += &format!("path={}\n", p.display());
            }
            if crate::safe_write::write(&file(id), &*self.with_endings(i)).is_ok() && crate::safe_write::write(&file(id).with_extension("info"), info).is_ok() {
                self.drafts.written.insert(id, th);
            }
        }
    }

    /// File ▸ Recover Unsaved Drafts…
    pub(crate) fn open_drafts(&mut self) {
        self.drafts.crashed = false;
        self.drafts.window = Some(drafts_dir().map(|d| orphan_drafts(&d)).unwrap_or_default());
    }

    pub(crate) fn drafts_window(&mut self, ctx: &egui::Context) {
        let Some(list) = self.drafts.window.clone() else { return };
        let p = self.pal();
        let mut open = true;
        let mut recover: Option<DraftInfo> = None;
        let mut delete: Option<PathBuf> = None;
        let mut delete_all = false;
        let mut close = false;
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
                } else {
                    "MarkCraft keeps a copy of each document with unsaved changes. Recover one to open it with those changes."
                };
                ui.add(egui::Label::new(egui::RichText::new(intro).color(p.text)).wrap());
                ui.add_space(8.0);
                if list.is_empty() {
                    ui.label(egui::RichText::new("There are no unsaved drafts.").color(p.muted));
                }
                egui::ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
                    for d in &list {
                        egui::Frame::new().fill(p.sidebar).corner_radius(6).inner_margin(egui::Margin::symmetric(10, 8)).show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal(|ui| {
                                ui.label(egui::RichText::new(&d.title).strong().size(14.0).color(p.heading));
                                ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                                    if ui.button("Delete").clicked() {
                                        delete = Some(d.file.clone());
                                    }
                                    if ui.add(crate::agent_panel::primary("Recover", &p)).clicked() {
                                        recover = Some(d.clone());
                                    }
                                });
                            });
                            let place = d.path.as_ref().and_then(|x| x.parent()).map(tilde).unwrap_or_else(|| "never saved".into());
                            ui.add(egui::Label::new(egui::RichText::new(format!("{} · {place}", ago(d.when))).size(11.5).color(p.faint)).truncate());
                            if !d.preview.is_empty() {
                                ui.add(egui::Label::new(egui::RichText::new(&d.preview).size(12.0).color(p.muted)).truncate());
                            }
                        });
                        ui.add_space(6.0);
                    }
                });
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if ui.add_enabled(!list.is_empty(), egui::Button::new("Delete All")).clicked() {
                        delete_all = true;
                    }
                    ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                        if ui.button("Close").clicked() {
                            close = true;
                        }
                    });
                });
            });
        if let Some(d) = recover {
            let draft = std::fs::read_to_string(&d.file).unwrap_or_default();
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
                self.set_endings(self.active, crate::line_endings::Endings::of(if draft.contains("\r\n") { &draft } else { &on_disk }));
            }
            remove_draft(&d.file);
            let left = drafts_dir().map(|d| orphan_drafts(&d)).unwrap_or_default();
            self.drafts.window = (!left.is_empty()).then_some(left);
            self.flash(ctx, "Recovered the draft: save it to keep it");
        }
        if let Some(f) = delete {
            remove_draft(&f);
            self.drafts.window = Some(drafts_dir().map(|d| orphan_drafts(&d)).unwrap_or_default());
        }
        if delete_all {
            for d in &list {
                remove_draft(&d.file);
            }
            self.drafts.window = None;
        }
        if !open || close {
            self.drafts.window = None;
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
                self.open_file(ctx, &f);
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
