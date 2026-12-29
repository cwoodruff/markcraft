//! Line endings: the editor's own text has `\n` for every `\r\n` of the file; a
//! document is saved with the ones its file had. (A file's `\r\r\n` is `\r\n` in
//! the editor: a lone `\r`, and the line's end. It's saved as it was.)
//!
//! Known limits in files with some lines of each kind, for the endings only:
//! - A line that was deleted and saved comes back with the most common ending.
//! - Lines with the same text (blank ones) can swap endings when one is moved,
//!   or when edits in one save are thousands of lines apart.

use crate::App;
use crate::agent::{DiffLine, diff};
use std::borrow::Cow;
use std::collections::HashMap;
use std::path::Path;

/// `raw` as the editor has it: `\n` for every `\r\n`. A lone `\r` stays.
pub fn plain(raw: &str) -> Cow<'_, str> {
    if raw.contains("\r\n") { raw.replace("\r\n", "\n").into() } else { raw.into() }
}

/// How the lines of a file end.
#[derive(Clone, Default, Debug, PartialEq)]
pub enum Endings {
    #[default]
    Lf,
    Crlf,
    /// Some of each: the file's text, to tell which line has which.
    Mixed(String),
}

impl Endings {
    pub fn of(raw: &str) -> Endings {
        match raw.matches("\r\n").count() {
            0 => Endings::Lf,
            n if n == raw.matches('\n').count() => Endings::Crlf,
            _ => Endings::Mixed(raw.into()),
        }
    }

    /// The editor's `text` as the file gets it. In a mixed file each line
    /// that was there keeps its ending; the others get the most common one.
    pub fn apply<'a>(&self, text: &'a str) -> Cow<'a, str> {
        let raw = match self {
            Endings::Lf => return text.into(),
            Endings::Crlf => return text.replace('\n', "\r\n").into(),
            Endings::Mixed(raw) => raw,
        };
        let old: Vec<Option<bool>> = raw.split_inclusive('\n').map(|l| l.ends_with('\n').then(|| l.ends_with("\r\n"))).collect();
        let crlf = old.iter().flatten().filter(|crlf| **crlf).count() * 2 >= old.iter().flatten().count();
        // The ending each line of `text` had, in order.
        let (mut had, mut at) = (Vec::new(), 0);
        let mut removed: HashMap<String, Vec<Option<bool>>> = HashMap::new();
        let mut added = Vec::new();
        for l in diff(&plain(raw), text) {
            let same = match l {
                DiffLine::Same(_) => 1,
                DiffLine::Gap(n) => n,
                DiffLine::Removed(l) => {
                    removed.entry(l).or_default().push(old[at]);
                    at += 1;
                    0
                }
                DiffLine::Added(l) => {
                    added.push((had.len(), l));
                    had.push(None);
                    0
                }
            };
            had.extend_from_slice(&old[at..at + same]);
            at += same;
        }
        // Lines that moved, or that `diff` didn't compare (it gives up on
        // very long changes), are found by their text.
        for (_, list) in &mut removed {
            list.reverse();
        }
        for (k, l) in added {
            had[k] = removed.get_mut(&l).and_then(Vec::pop).flatten();
        }
        let mut out = String::with_capacity(raw.len() + text.len());
        for (l, had) in text.split_inclusive('\n').zip(had) {
            match l.strip_suffix('\n') {
                Some(l) if had.unwrap_or(crlf) => out.extend([l, "\r\n"]),
                _ => out.push_str(l),
            }
        }
        out.into()
    }
}

impl App {
    /// Notes the line endings of the document in tab `i`. They're kept by its draft id, which stays with it when it's
    /// saved under another name; a document without any noted has `\n`.
    pub(crate) fn set_endings(&mut self, i: usize, endings: Endings) {
        let id = if i == self.active { &mut self.draft_id } else { &mut self.docs[i].draft_id };
        if *id == 0 && endings != Endings::Lf {
            *id = crate::extras::new_draft_id();
        }
        self.endings.insert(*id, endings);
        // Those of documents that have been closed aren't needed any more
        // (but for those that may come back: see `closed_come_back`).
        let (active, front) = (self.active, self.draft_id);
        let open: Vec<u64> = self.docs.iter().enumerate().map(|(i, d)| if i == active { front } else { d.draft_id }).chain(self.drafts.closed.iter().map(|d| d.draft_id)).collect();
        self.endings.retain(|id, e| *e != Endings::Lf && open.contains(id));
    }

    /// The text of tab `i` as its file gets it.
    pub(crate) fn with_endings(&self, i: usize) -> Cow<'_, str> {
        let (id, text) = if i == self.active { (self.draft_id, &self.text) } else { (self.docs[i].draft_id, &self.docs[i].text) };
        self.endings.get(&id).unwrap_or(&Endings::Lf).apply(text)
    }

    /// Writes the document in tab `i` to `p` with its own line endings.
    pub(crate) fn write_doc(&mut self, i: usize, p: &Path) -> std::io::Result<()> {
        if self.being_discarded(i, p) {
            return Err(std::io::Error::other("Its changes are being discarded right now. Try again when that's done."));
        }
        let raw = self.with_endings(i).into_owned();
        crate::safe_write::write(p, &raw)?;
        let id = if i == self.active { self.draft_id } else { self.docs[i].draft_id };
        self.endings_saved(id, &raw);
        self.agent.saved(p, &raw);
        self.agent_settle(true);
        Ok(())
    }

    /// Document `id`'s file has `raw` now, with its own line endings.
    pub(crate) fn endings_saved(&mut self, id: u64, raw: &str) {
        if let Some(Endings::Mixed(old)) = self.endings.get_mut(&id).filter(|_| raw.contains('\n')) {
            *old = raw.into();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_text_goes_back_as_it_was() {
        for raw in ["", "a", "\r", "\n", "\r\n", "a\r\n", "a\nb", "a\r\nb", "a\r\nb\n", "\n\r\n\n\r\n", "a\r\r\nb\n\r\n", "\u{feff}a\r\nb\rc\n", "a\n\ra\r\n"] {
            assert_eq!(Endings::of(raw).apply(&plain(raw)), raw, "{raw:?}");
        }
    }

    #[test]
    fn only_edited_lines_of_a_mixed_file_can_change() {
        for (raw, text, want) in [
            // Edited in several places, with the same lines more than once.
            ("a\n\r\nb\r\n\nc\r\n\r\nd\n", "a\nnew\n\nb\n\nc\n\nD\n", "a\nnew\r\n\r\nb\r\n\nc\r\n\r\nD\r\n"),
            // A line moved.
            ("a\nb\r\nc\r\nd\r\n", "b\nc\nd\na\n", "b\r\nc\r\nd\r\na\n"),
            // The last line gets an ending, or loses its own.
            ("a\nb\nc\r\nd", "a\nb\nc\nd\n", "a\nb\nc\r\nd\n"),
            ("a\nb\nc\r\n", "a\nb\nc", "a\nb\nc"),
            ("a\nb\r\n", "", ""),
        ] {
            assert_eq!(Endings::of(raw).apply(text), want, "{raw:?} {text:?}");
        }
        // Edited at both ends of a file too long to compare line by line.
        let line = |i: usize| format!("line {i}{}", if i % 3 == 0 { "\n" } else { "\r\n" });
        let raw: String = (0..9000).map(line).collect();
        let want = format!("first\r\n{}last\r\n", (1..8999).map(line).collect::<String>());
        assert_eq!(Endings::of(&raw).apply(&plain(&want)), want);
    }

    #[test]
    fn as_many_of_each_gives_new_lines_crlf_and_moved_lines_keep_their_order() {
        assert_eq!(Endings::of("a\r\nb\n").apply("a\nb\nc\n"), "a\r\nb\nc\r\n");
        assert_eq!(Endings::of("x\r\nx\na\nb\nc\nd\n").apply("a\nb\nc\nd\nx\nx\n"), "a\nb\nc\nd\nx\r\nx\n");
    }

    /// The same numbers in every run.
    struct Numbers(u64);

    impl Numbers {
        fn below(&mut self, n: usize) -> usize {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            (self.0 % n as u64) as usize
        }
    }

    #[test]
    fn any_text_goes_back_as_it_was_and_any_edit_keeps_its_words() {
        for seed in 1..50_000u64 {
            let mut r = Numbers(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
            let mut text = |parts: &[&str]| (0..r.below(14)).map(|_| parts[r.below(parts.len())]).collect::<String>();
            let raw = text(&["\n", "\r\n", "\r", "a", "b", "\u{feff}", "é"]);
            let edited = text(&["\n", "\n", "a", "b", "\u{feff}", "é"]);
            assert_eq!(Endings::of(&raw).apply(&plain(&raw)), raw, "{raw:?}");
            let out = Endings::of(&raw).apply(&edited).into_owned();
            assert_eq!(plain(&out), edited, "{raw:?} {edited:?}");
            match Endings::of(&raw) {
                Endings::Lf => assert_eq!(out, edited),
                Endings::Crlf => assert_eq!(out, edited.replace('\n', "\r\n")),
                Endings::Mixed(_) => {}
            }
        }
    }

    #[test]
    fn one_edit_in_a_mixed_file_changes_no_other_line() {
        type Line = (String, bool);
        let file = |lines: &[Line]| lines.iter().map(|(l, crlf)| format!("{l}{}", if *crlf { "\r\n" } else { "\n" })).collect::<String>();
        for edit in ["change", "delete a line", "delete a paragraph", "join", "insert", "duplicate"] {
            let mut tried = 0;
            for seed in 1..400u64 {
                let mut r = Numbers(seed * 7919);
                // Paragraphs with an empty line after each.
                let mut lines: Vec<Line> = (0..2 * (3 + r.below(15))).map(|i| (if i % 2 == 0 { format!("para {i}") } else { String::new() }, r.below(3) == 0)).collect();
                let raw = file(&lines);
                let crlf = lines.iter().filter(|l| l.1).count() * 2;
                if !matches!(Endings::of(&raw), Endings::Mixed(_)) || crlf == lines.len() {
                    continue;
                }
                tried += 1;
                let most = crlf > lines.len();
                let at = r.below(lines.len() / 2) * 2;
                match edit {
                    "change" => lines[at] = (format!("{}!", lines[at].0), most),
                    "delete a line" => drop(lines.remove(at)),
                    "delete a paragraph" => drop(lines.drain(at..at + 2)),
                    "join" => drop(lines.remove(at + 1)),
                    _ => {
                        let l = if edit == "insert" { "new".to_string() } else { lines[at].0.clone() };
                        lines.splice(at + 2..at + 2, [(l, most), (String::new(), most)]);
                    }
                }
                let want = file(&lines);
                assert_eq!(Endings::of(&raw).apply(&plain(&want)), want, "{edit} at line {at} of {raw:?}");
            }
            assert!(tried > 200, "{tried}");
        }
    }
}

/// Every way a document gets to disk, on real files.
#[cfg(test)]
mod routes {
    use crate::{App, egui};
    use std::path::{Path, PathBuf};

    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("markcraft-endings-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn bytes(p: &Path) -> String {
        String::from_utf8(std::fs::read(p).unwrap()).unwrap()
    }

    /// `front.md` in front and `back.md` in another tab, both with `raw`.
    fn two_open(dir: &Path, raw: &str) -> (egui::Context, App) {
        let ctx = egui::Context::default();
        let mut app = App::for_test();
        for f in ["back.md", "front.md"] {
            std::fs::write(dir.join(f), raw).unwrap();
            app.open_file(&ctx, &dir.join(f));
        }
        assert_eq!((app.docs.len(), app.active), (2, 1));
        (ctx, app)
    }

    #[test]
    fn a_file_is_saved_with_the_line_endings_it_was_opened_with() {
        for (raw, typed, want) in [
            ("one\r\ntwo\r\n", "one\nTWO\nthree\n", "one\r\nTWO\r\nthree\r\n"),
            ("one\ntwo\n", "one\nTWO\nthree\n", "one\nTWO\nthree\n"),
            // No newline at the end, a BOM, and a lone \r.
            ("\u{feff}one\r\nt\rwo", "\u{feff}one\nt\rwo!", "\u{feff}one\r\nt\rwo!"),
        ] {
            for how in ["save", "save as", "save all", "auto save", "before a commit"] {
                println!("{how} {raw:?}");
                let dir = folder("routes");
                let (ctx, mut app) = two_open(&dir, raw);
                assert_eq!(app.text, raw.replace("\r\n", "\n"), "the editor's text");
                assert_eq!(app.unsaved_count(), 0);
                app.text = typed.into();
                app.docs[0].text = typed.into();
                let (front, back) = (dir.join("front.md"), dir.join("back.md"));
                match how {
                    "save" => assert!(app.save()),
                    "save as" => {
                        app.write_to(&dir.join("other.md")).unwrap();
                        assert_eq!(bytes(&dir.join("other.md")), want);
                        assert_eq!(bytes(&front), raw);
                        // And the next save, from another tab.
                        app.text.push('!');
                        app.switch_tab(&ctx, 0);
                        app.write_tab(1).unwrap();
                        assert_eq!(bytes(&dir.join("other.md")), format!("{want}!"));
                    }
                    "save all" => assert_eq!(app.save_all(&ctx), (2, true)),
                    "auto save" => assert!(app.auto_save_now().is_empty()),
                    _ => {
                        let change = |p: &PathBuf| crate::git::Change { path: p.clone(), rel: String::new(), from: None, kind: crate::git::Kind::Modified };
                        app.save_before_commit(&[change(&front), change(&back)]).unwrap();
                    }
                }
                if how != "save as" {
                    assert_eq!(bytes(&front), want);
                }
                if !how.starts_with("save") || how == "save all" {
                    assert_eq!(bytes(&back), want);
                }
                let _ = std::fs::remove_dir_all(&dir);
            }
        }
    }

    #[test]
    fn saving_a_file_with_mixed_line_endings_changes_only_what_was_edited() {
        let raw = "a\r\n\r\nb\n\nc\r\n\nd\r\r\ne\r\nlast";
        let dir = folder("mixed");
        let (ctx, mut app) = two_open(&dir, raw);
        let front = dir.join("front.md");
        assert!(app.save());
        assert_eq!(bytes(&front), raw, "nothing edited");
        app.text = app.text.replace("b\n", "B\n").replace("last", "last\nmore");
        app.switch_tab(&ctx, 0);
        app.write_tab(1).unwrap();
        assert_eq!(bytes(&front), "a\r\n\r\nB\r\n\nc\r\n\nd\r\r\ne\r\nlast\r\nmore");
        // Again: compared with what was saved, not with what was opened.
        app.docs[1].text = app.docs[1].text.replace("e\n", "");
        app.write_tab(1).unwrap();
        assert_eq!(bytes(&front), "a\r\n\r\nB\r\n\nc\r\n\nd\r\r\nlast\r\nmore");
        // An empty line added by the first save keeps its ending in the next.
        std::fs::write(&front, "\na\r\nb\r\n").unwrap();
        app.discarded_for_test(&[front.clone()]);
        for (text, want) in [("\n\na\nb\n", "\n\r\na\r\nb\r\n"), ("new\n\n\na\nb\n", "new\r\n\n\r\na\r\nb\r\n")] {
            app.docs[1].text = text.into();
            app.write_tab(1).unwrap();
            assert_eq!(bytes(&front), want);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_file_read_again_has_the_line_endings_it_has_now() {
        let dir = folder("reload");
        let (_, mut app) = two_open(&dir, "one\ntwo\n");
        for (raw, want) in [("one\r\ntwo\r\n", "one\r\ntwo\r\n!"), ("one\ntwo\n", "one\ntwo\n!")] {
            // Only the line endings changed; then git's Discard with unsaved text.
            for only in [None, Some(vec![dir.join("front.md"), dir.join("back.md")])] {
                for f in ["front.md", "back.md"] {
                    std::fs::write(dir.join(f), raw).unwrap();
                }
                match &only {
                    None => drop(app.reload_from_disk(None)),
                    Some(list) => app.discarded_for_test(list),
                }
                assert_eq!((app.text.as_str(), app.unsaved_count()), ("one\ntwo\n", 0));
                app.text.push('!');
                app.docs[0].text.push('!');
                assert_eq!(app.unsaved_count(), 2);
                app.auto_save_now();
                assert_eq!((bytes(&dir.join("front.md")).as_str(), bytes(&dir.join("back.md")).as_str()), (want, want));
            }
        }
        // Opened in place of another document: nothing of that one is left.
        std::fs::write(dir.join("front.md"), "x\r\ny\r\n").unwrap();
        app.load(&dir.join("front.md"));
        std::fs::write(dir.join("plain.md"), "x\n").unwrap();
        app.load(&dir.join("plain.md"));
        app.text.push_str("y\n");
        assert!(app.save());
        assert_eq!(bytes(&dir.join("plain.md")), "x\ny\n");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_save_that_fails_loses_no_line_endings() {
        for raw in ["one\r\ntwo\r\n", "one\r\ntwo\nthree\r\n"] {
            let dir = folder("fails");
            let (ctx, mut app) = two_open(&dir, raw);
            let front = dir.join("front.md");
            app.text = app.text.replacen("one\n", "", 1);
            crate::lock_file(&front, true);
            let failed = app.write_to(&front);
            crate::lock_file(&front, false);
            assert!(failed.is_err());
            assert_eq!(bytes(&front), raw);
            assert!(app.dirty());
            // What was deleted is put back, and then it can be saved.
            app.text.insert_str(0, "one\n");
            app.switch_tab(&ctx, 0);
            app.write_tab(1).unwrap();
            assert_eq!(bytes(&front), raw);
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    #[test]
    fn a_mixed_file_emptied_and_saved_can_still_be_undone() {
        let raw = "one\r\ntwo\nthree\r\n";
        let dir = folder("emptied");
        let (_, mut app) = two_open(&dir, raw);
        for left in ["", "x"] {
            let text = std::mem::replace(&mut app.text, left.into());
            assert!(app.save());
            assert_eq!(bytes(&dir.join("front.md")), left);
            app.text = text;
            assert!(app.save());
            assert_eq!(bytes(&dir.join("front.md")), raw);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A new file takes the old one's place, so a crash can't leave half of it.
    #[cfg(unix)]
    #[test]
    fn documents_are_saved_by_replacing_the_file() {
        use std::os::unix::fs::MetadataExt;
        let dir = folder("replaced");
        let (_, mut app) = two_open(&dir, "one\r\n");
        let ino = |f: &str| std::fs::metadata(dir.join(f)).unwrap().ino();
        let before = (ino("front.md"), ino("back.md"));
        assert!(app.save());
        app.write_tab(0).unwrap();
        assert!(ino("front.md") != before.0 && ino("back.md") != before.1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn each_tab_keeps_its_own_line_endings_and_closed_ones_leave_none() {
        let dir = folder("own");
        let (ctx, mut app) = two_open(&dir, "one\r\ntwo\r\n");
        let (front, plain) = (dir.join("front.md"), dir.join("plain.md"));
        std::fs::write(&plain, "x\ny\n").unwrap();
        app.open_file(&ctx, &plain);
        assert_eq!((app.active, app.endings.len()), (2, 2));
        // Saved as a file that's open in another tab: each keeps its own.
        app.write_to(&front).unwrap();
        assert_eq!(bytes(&front), "x\ny\n");
        app.write_tab(1).unwrap();
        assert_eq!(bytes(&front), "one\r\ntwo\r\n");
        app.text.push_str("z\n");
        app.write_to(&front).unwrap();
        assert_eq!(bytes(&front), "x\ny\nz\n");
        // Everything deleted and saved, then typed again.
        app.switch_tab(&ctx, 0);
        app.text.clear();
        assert!(app.save());
        app.text = "new\ntext\n".into();
        assert!(app.save());
        assert_eq!(bytes(&dir.join("back.md")), "new\r\ntext\r\n");
        // Those of closed documents aren't kept (one may wait for the next open).
        for i in 0..20 {
            let f = dir.join(format!("{i}.md"));
            std::fs::write(&f, "x\r\ny\n").unwrap();
            app.open_file(&ctx, &f);
            app.close_tab(&ctx, app.active);
        }
        assert_eq!(app.docs.len(), 3);
        assert!(app.endings.len() <= 3, "{}", app.endings.len());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Clicks Recover in the drafts window.
    fn recover(ctx: &egui::Context, app: &mut App) {
        fn find(s: &egui::Shape, out: &mut Option<egui::Pos2>) {
            match s {
                egui::Shape::Text(t) if t.galley.text() == "Recover" => *out = Some(t.visual_bounding_rect().center()),
                egui::Shape::Vec(v) => v.iter().for_each(|s| find(s, out)),
                _ => {}
            }
        }
        let mut frame = |events: Vec<egui::Event>| {
            let screen_rect = Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::Vec2::new(1200.0, 900.0)));
            let mut all = ctx.run_ui(egui::RawInput { screen_rect, events, ..Default::default() }, |ui| app.drafts_window(&ui.ctx().clone()));
            all.textures_delta.clear();
            let mut at = None;
            all.shapes.iter().for_each(|c| find(&c.shape, &mut at));
            at
        };
        frame(Vec::new());
        let at = frame(Vec::new()).expect("a Recover button");
        let press = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
        for e in [egui::Event::PointerMoved(at), press(true), press(false)] {
            frame(vec![e]);
        }
    }

    #[test]
    fn a_recovered_draft_keeps_its_line_endings() {
        // Never in the person's own Drafts folder: again, in a process with another.
        if std::env::var_os("MW_DRAFTS_DIR").is_none() {
            let drafts = folder("drafts");
            let out = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "line_endings::routes::a_recovered_draft_keeps_its_line_endings", "--nocapture"])
                .env("MW_DRAFTS_DIR", &drafts)
                .output()
                .unwrap();
            let _ = std::fs::remove_dir_all(&drafts);
            let said = String::from_utf8_lossy(&out.stdout);
            assert!(out.status.success() && said.contains("1 passed"), "{said}{}", String::from_utf8_lossy(&out.stderr));
            return;
        }
        for (raw, want) in [("one\r\ntwo\r\n", "one\r\nTWO\r\n"), ("one\r\ntwo\nx\r\n", "one\r\nTWO\r\nx\r\n"), ("one\ntwo\n", "one\nTWO\n")] {
            for how in ["its file is there", "its file is gone", "an older draft"] {
                println!("{how} {raw:?}");
                let dir = folder("recover");
                let ctx = egui::Context::default();
                let file = dir.join("a.md");
                std::fs::write(&file, raw).unwrap();
                let mut app = App::for_test();
                app.load(&file);
                app.text = app.text.replace("two", "TWO");
                let mut out = ctx.run_ui(Default::default(), |ui| app.drafts_tick(&ui.ctx().clone()));
                out.textures_delta.clear();
                let drafts = crate::extras::list_drafts(&crate::extras::drafts_dir().unwrap());
                assert_eq!(drafts.len(), 1);
                if how == "an older draft" {
                    // 1.2.4 and before kept drafts with \n only.
                    std::fs::write(&drafts[0].file, &app.text).unwrap();
                } else if how == "its file is gone" {
                    std::fs::remove_file(&file).unwrap();
                }
                let mut app = App::for_test();
                app.drafts.window = Some(drafts);
                recover(&ctx, &mut app);
                assert_eq!((app.text.as_str(), app.dirty(), app.path.is_some()), (&*want.replace("\r\n", "\n"), true, how != "its file is gone"));
                app.write_to(&file).unwrap();
                assert_eq!(bytes(&file), want);
                assert!(crate::extras::list_drafts(&crate::extras::drafts_dir().unwrap()).is_empty());
                let _ = std::fs::remove_dir_all(&dir);
            }
        }
    }
    #[test]
    fn text_from_an_interrupted_save_keeps_its_line_endings() {
        const HOME: &str = "MARKCRAFT_TEST_LEFT_ENDINGS";
        let Some(dir) = std::env::var_os(HOME).map(PathBuf::from) else {
            let dir = folder("left");
            let out = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "line_endings::routes::text_from_an_interrupted_save_keeps_its_line_endings", "--nocapture"])
                .env(HOME, &dir)
                .env("MW_DRAFTS_DIR", dir.join("drafts"))
                .output()
                .unwrap();
            let _ = std::fs::remove_dir_all(&dir);
            let said = String::from_utf8_lossy(&out.stdout);
            assert!(out.status.success() && said.contains("1 passed"), "{said}{}", String::from_utf8_lossy(&out.stderr));
            return;
        };
        let (docs, drafts) = (dir.join("docs"), dir.join("drafts"));
        std::fs::create_dir_all(&docs).unwrap();
        std::fs::create_dir_all(&drafts).unwrap();
        let old = std::time::SystemTime::now() - std::time::Duration::from_secs(3 * 86_400);
        let nanos = old.duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        for (n, raw) in ["one\r\ntwo\r\n", "one\r\ntwo\nx\r\n", "one\ntwo\n"].into_iter().enumerate() {
            let left = docs.join(format!("{}markcraft-4000000002-{nanos:x}-{n}.tmp", if cfg!(windows) { '~' } else { '.' }));
            std::fs::write(&left, raw).unwrap();
            std::fs::OpenOptions::new().write(true).open(&left).unwrap().set_modified(old).unwrap();
            assert_eq!(crate::safe_write::clear_leftovers(&docs, crate::safe_write::Holds::Documents, &drafts, |_| false), 1);
            // Seen in the recovery window first, which writes its note again.
            let ctx = egui::Context::default();
            let mut app = App::for_test();
            app.drafts.window = Some(crate::extras::list_drafts(&drafts));
            for _ in 0..3 {
                let screen_rect = Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::Vec2::new(1200.0, 900.0)));
                ctx.run_ui(egui::RawInput { screen_rect, ..Default::default() }, |ui| app.drafts_window(&ui.ctx().clone())).textures_delta.clear();
            }
            let list = crate::extras::list_drafts(&drafts);
            assert!(list.len() == 1 && list[0].shown.is_some(), "{list:?}");
            let mut app = App::for_test();
            app.drafts.window = Some(list);
            recover(&egui::Context::default(), &mut app);
            assert_eq!(app.text, raw.replace("\r\n", "\n"));
            let file = docs.join("a.md");
            app.write_to(&file).unwrap();
            assert_eq!(bytes(&file), raw);
        }
    }
}
