//! The AI agent panel on the right of the window: pick an agent (Claude
//! Code, GitHub Copilot, Ollama, oMLX, MTPLX), chat about the open document, and
//! accept or reject its edits and commands, or let them through on their own
//! with the two auto-accept settings.

use crate::agent::{self, Choice, DiffLine, Ev, Kind, Scope};
use crate::discard_gate::{DISCARDING, Gate};
use crate::App;
use crate::line_endings::{Endings, plain};
use eframe::egui::{self, Align, Color32, CornerRadius, FontId, Key, Layout, RichText, Stroke, Vec2};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant, SystemTime};

/// Everything the panel keeps between frames.
pub struct Panel {
    pub settings: agent::Settings,
    conn: Option<agent::Conn>,
    connected: bool,
    status: String,
    models: Vec<String>,
    items: Vec<Item>,
    input: String,
    busy: bool,
    pub(crate) show_settings: bool,
    /// Asking before turning on auto-accept for commands.
    confirm_commands: bool,
    /// Agents that write the file themselves (not through the app): the file
    /// as it was when the turn began, to notice their changes.
    watch: Option<Watch>,
    /// Line endings to decide, in any session.
    due: Vec<Due>,
    /// The command / server address being edited in the settings.
    edit_line: Option<(usize, String)>,
    /// Why the typed server address of an agent can't be used.
    address_no: Option<(usize, String)>,
    /// Try connecting again then (after starting Ollama).
    retry_at: Option<Instant>,
    /// The shown session's agent isn't known (see [`agent::Settings::whose`]):
    /// nothing is sent until the person chooses one.
    lost: Option<Lost>,
    /// Why conversations aren't saved, for the panel ("" = they are).
    sessions_trouble: String,
    /// agent-sessions.json couldn't be used at the start, so the conversations
    /// in it aren't here: it's left as it is, also once it's repaired.
    sessions_unread: bool,
    /// The session shown (its fields are the ones above) and its name.
    name: String,
    active: usize,
    /// Every session, in order; the shown one's slot is empty while shown.
    sessions: Vec<Session>,
    /// Asking before deleting the shown session.
    confirm_delete: bool,
    /// The last look before deleting it found a change nobody knew of yet.
    delete_found: bool,
    /// The new name being typed for the shown session.
    pub(crate) renaming: Option<String>,
    /// What the next message sends instead of the Send choice (set by the
    /// editor's right-click Ask Assistant).
    scope_once: Option<Scope>,
    /// The next message's full text (sent instead of the typed words plus
    /// the document), for requests the app writes itself.
    prompt_once: Option<String>,
    /// The turn under way is drafting a commit message for the Changes tab.
    pub(crate) drafting_commit: bool,
    /// The name box just opened (focus it and select the name).
    rename_fresh: bool,
    /// The documents the shown session works on.
    aim: Aim,
    /// Texts the assistant replaced in background tabs (by draft id), so that
    /// the change can be undone once the tab is in front.
    pub(crate) undo: Vec<(u64, String)>,
    /// Keeps every connection from writing files that are being discarded.
    pub(crate) gate: std::sync::Arc<Gate>,
}

/// Which documents a session's changes are for. A document is known by its
/// draft id, which stays with it when its tab moves, when it's saved under
/// another name, and before it has a file. Ids aren't used again, so one that
/// no tab has any more was closed.
#[derive(Default)]
struct Aim {
    /// The document the last message was about.
    turn: u64,
    /// The one an ACP connection reads and writes through the app: the path
    /// it was given, and the document.
    conn: (PathBuf, u64),
    /// Each document's text as the agent last saw or changed it.
    seen: HashMap<u64, String>,
    /// Each document's text as this connection's agent has it for certain
    /// (see [`drops_words`]): what the file had when it was asked, a text it
    /// was given in full, or the text it last put in itself.
    knows: HashMap<u64, String>,
    /// What `knows` had before the last message, until the agent reads or
    /// writes the whole text (see [`from_earlier`]).
    knew: HashMap<u64, String>,
    /// The proposed changes, by their place in `items`.
    edits: HashMap<usize, Made>,
}

/// What a proposed change was made for.
#[derive(Clone, Default)]
struct Made {
    /// The document.
    doc: u64,
    /// Its text the change was compared with.
    base: String,
    /// The change drops words of the person's (see [`drops_words`]).
    drops: bool,
    /// It changes one passage of the live text (see [`Ev::EditDoc`]).
    passage: bool,
    /// The document was saved since: the file no longer has this change.
    saved_since: bool,
    /// Reject couldn't put the file back.
    failed: bool,
}

/// Whether putting in `new` could drop words the person wrote that the agent
/// hasn't seen. `known` is the text the agent has for certain, `now` the
/// document's. When the person only added something in one place since, and
/// it's still in `new` at the same place (see [`kept_in_place`]), nothing is
/// lost. When unsure, yes.
///
/// Known limits:
/// - MarkCraft can't see an agent read the file on disk. One that was given
///   the whole text here and then works from an older file anyway isn't noticed.
/// - Words added in several places always ask, even when all are kept.
fn drops_words(known: Option<&str>, now: &str, new: &str) -> bool {
    let (now, new) = (&*plain(now), &*plain(new));
    if now == new {
        return false;
    }
    let Some(known) = known.map(plain) else { return true };
    let known = &*known;
    if known == now {
        return false;
    }
    // What was added: all that's between the parts both texts have.
    let from: usize = now.chars().zip(known.chars()).take_while(|(a, b)| a == b).map(|(a, _)| a.len_utf8()).sum();
    let after: usize = now[from..].chars().rev().zip(known[from..].chars().rev()).take_while(|(a, b)| a == b).map(|(a, _)| a.len_utf8()).sum();
    let added = &now[from..now.len() - after];
    if from + after < known.len() {
        return true;
    }
    if added.trim().is_empty() {
        // Blank lines, or a space at the end of a line, are no words. Other
        // spaces can matter: indentation, or two that break a line.
        let lines = |t: &str| -> Vec<String> {
            let line = |l: &str| l.strip_suffix(' ').filter(|l| !l.ends_with(' ')).unwrap_or(l).to_string();
            t.lines().filter(|l| !l.trim().is_empty()).map(line).collect()
        };
        return lines(known) != lines(now);
    }
    let start = from + added.len() - added.trim_start().len();
    let end = from + added.trim_end().len();
    !kept_in_place(now, start..end, new)
}

/// More comparisons than this take too long: then [`drops_words`] asks.
const MOST_COMPARED: usize = 4_000_000;

/// Whether `new` still has the words `added` of `now` where they were: beside
/// the same word, with both texts lined up word by word. The same words
/// elsewhere are others, and so are they when `new` fits `now` as well without.
fn kept_in_place(now: &str, added: std::ops::Range<usize>, new: &str) -> bool {
    // Words, and each other sign by itself, as numbers that are quick to compare.
    let mut numbers = HashMap::new();
    let mut parts = |t| -> (Vec<usize>, Vec<std::ops::Range<usize>>) {
        words_and_signs(t)
            .into_iter()
            .map(|r| {
                let n = numbers.len();
                (*numbers.entry(t[r.clone()].to_string()).or_insert(n), r)
            })
            .unzip()
    };
    let ((a, at_a), (b, at_b)) = (parts(now), parts(new));
    // (A letter added counts as its whole word.)
    let (s, e) = (at_a.partition_point(|r| r.end <= added.start), at_a.partition_point(|r| r.start < added.end));
    // What both texts begin and end with.
    let first = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let last = a[first..].iter().rev().zip(b[first..].iter().rev()).take_while(|(x, y)| x == y).count();
    if e <= first && (s > 0 || e < first) || s >= a.len() - last && (e < a.len() || s > a.len() - last) {
        return true;
    }
    // The rest is lined up, with the added words and their neighbours in it.
    let (first, last) = (first.min(s.saturating_sub(1)), last.min((a.len() - e).saturating_sub(1)));
    let (at_a, at_b) = (&at_a[first..a.len() - last], &at_b[first..b.len() - last]);
    let (a, b) = (&a[first..a.len() - last], &b[first..b.len() - last]);
    let (s, e, k) = (s - first, e - first, e - s);
    if a.len().saturating_mul(b.len()) > MOST_COMPARED {
        return false;
    }
    // How many words the first `i` of `a` and the first `j` of `b` have in
    // common, in order; and the same from `i` and `j` on.
    let mut row = vec![0; b.len() + 1];
    let (mut to_neighbour, mut to_added) = (Vec::new(), row.clone());
    for (i, x) in a.iter().enumerate() {
        if i + 1 == s {
            to_neighbour = row.clone();
        }
        let mut corner = 0;
        for (j, y) in b.iter().enumerate() {
            let up = row[j + 1];
            row[j + 1] = if x == y { corner + 1 } else { up.max(row[j]) };
            corner = up;
        }
        if i + 1 == s {
            to_added = row.clone();
        }
    }
    let most = row[b.len()];
    let mut from_added = vec![0; b.len() + 1];
    let mut from_neighbour = Vec::new();
    for i in (e..a.len()).rev() {
        if i == e {
            from_neighbour = from_added.clone();
        }
        let mut corner = 0;
        for j in (0..b.len()).rev() {
            let down = from_added[j];
            from_added[j] = if a[i] == b[j] { corner + 1 } else { down.max(from_added[j + 1]) };
            corner = down;
        }
    }
    if (0..=b.len()).any(|j| to_added[j] + from_added[j] == most) {
        return false;
    }
    // Where a text begins or ends there is no word: whole lines there count.
    let lines = |t: &str| -> Vec<String> { t.lines().map(str::trim).filter(|l| !l.is_empty()).map(String::from).collect() };
    let whole = |t: &str, r: std::ops::Range<usize>| {
        let blank = |t: &str| t.trim_matches([' ', '\t']).to_string();
        let (before, after) = (blank(&t[..r.start]), blank(&t[r.end..]));
        (before.is_empty() || before.ends_with('\n')) && (after.is_empty() || after.starts_with('\n'))
    };
    let same_lines = |j: usize| {
        let (x, y) = (at_a[s].start..at_a[e - 1].end, at_b[j].start..at_b[j + k - 1].end);
        whole(now, x.clone()) && whole(new, y.clone()) && lines(&now[x]) == lines(&new[y])
    };
    (0..(b.len() + 1).saturating_sub(k)).filter(|&j| a[s..e] == b[j..j + k]).any(|j| {
        let next = j + k;
        s > 0 && j > 0 && a[s - 1] == b[j - 1] && to_neighbour[j - 1] + 1 + k + from_added[next] == most
            || e < a.len() && next < b.len() && a[e] == b[next] && to_added[j] + k + 1 + from_neighbour[next + 1] == most
            || s == 0 && j == 0 && k + from_added[next] == most && same_lines(j)
            || e == a.len() && next == b.len() && to_added[j] + k == most && same_lines(j)
    })
}

/// Where the words of `t` are, and every other sign that isn't a space.
fn words_and_signs(t: &str) -> Vec<std::ops::Range<usize>> {
    let mut list: Vec<std::ops::Range<usize>> = Vec::new();
    let mut in_word = false;
    for (i, c) in t.char_indices().filter(|(_, c)| !c.is_whitespace()) {
        let end = i + c.len_utf8();
        match list.last_mut().filter(|r| in_word && c.is_alphanumeric() && r.end == i) {
            Some(r) => r.end = end,
            None => list.push(i..end),
        }
        in_word = c.is_alphanumeric();
    }
    list
}

/// Whether `new` looks made from what the agent remembers of an earlier
/// message (`knew`) rather than from `now`: it has none of the words added
/// since, and every line taken out since is back. (It looks the same when the
/// person asked for just that, so then the change waits too.)
fn from_earlier(knew: &str, now: &str, new: &str) -> bool {
    fn count<'a>(parts: impl Iterator<Item = &'a str>) -> HashMap<&'a str, usize> {
        let mut n = HashMap::new();
        for p in parts.filter(|p| !p.is_empty()) {
            *n.entry(p).or_default() += 1;
        }
        n
    }
    let words = |t| count(str::split(t, |c: char| !c.is_alphanumeric()));
    let lines = |t| count(str::lines(t).map(str::trim));
    let of = |n: &HashMap<&str, usize>, p: &str| n.get(p).copied().unwrap_or(0);
    let (w0, w1, w2) = (words(knew), words(now), words(new));
    let (l0, l1, l2) = (lines(knew), lines(now), lines(new));
    let mut added = w1.iter().filter(|(w, n)| **n > of(&w0, w)).peekable();
    let mut gone = l0.iter().filter(|(l, n)| **n > of(&l1, l)).peekable();
    now != new && (added.peek().is_some() || gone.peek().is_some()) && added.all(|(w, _)| of(&w2, w) <= of(&w0, w)) && gone.all(|(l, n)| of(&l2, l) >= *n)
}

/// Something a local model asked MarkCraft to do (see `App::agent_act_later`).
pub(crate) struct Action {
    /// Its connection's `cancel`, which tells which conversation asked.
    by: std::sync::Arc<std::sync::atomic::AtomicBool>,
    what: String,
    arg: String,
    reply: Sender<Result<String, String>>,
}

/// What's saved of a conversation whose agent isn't known here. It's saved
/// again as it was, so that nothing is lost before the person chooses.
#[derive(Clone, Debug, Default, PartialEq)]
struct Lost {
    at: usize,
    /// `None`: only the position is known. "": it never had an agent.
    name: Option<String>,
}

impl Lost {
    fn name(&self) -> &str {
        self.name.as_deref().unwrap_or("")
    }

    fn never_chosen() -> Lost {
        Lost { at: 0, name: Some(String::new()) }
    }
}

/// One conversation with an agent, kept while another is shown. Sessions in
/// the background keep running (their agent can finish its turn).
#[derive(Default)]
struct Session {
    name: String,
    /// Which agent (index into the settings' agents).
    agent: usize,
    lost: Option<Lost>,
    conn: Option<agent::Conn>,
    connected: bool,
    status: String,
    models: Vec<String>,
    items: Vec<Item>,
    input: String,
    busy: bool,
    watch: Option<Watch>,
    retry_at: Option<Instant>,
    aim: Aim,
}

const NEW_SESSION: &str = "New session";

impl Panel {
    /// Takes the shown session's fields out of the panel.
    fn take_shown(&mut self) -> Session {
        Session {
            name: std::mem::take(&mut self.name),
            agent: self.settings.selected,
            lost: self.lost.take(),
            conn: self.conn.take(),
            connected: std::mem::take(&mut self.connected),
            status: std::mem::take(&mut self.status),
            models: std::mem::take(&mut self.models),
            items: std::mem::take(&mut self.items),
            input: std::mem::take(&mut self.input),
            busy: std::mem::take(&mut self.busy),
            watch: self.watch.take(),
            retry_at: self.retry_at.take(),
            aim: std::mem::take(&mut self.aim),
        }
    }

    /// Makes `s` the shown session.
    fn show(&mut self, s: Session) {
        self.name = s.name;
        self.settings.selected = s.agent.min(self.settings.agents.len().saturating_sub(1));
        self.lost = s.lost;
        self.conn = s.conn;
        self.connected = s.connected;
        self.status = s.status;
        self.models = s.models;
        self.items = s.items;
        self.input = s.input;
        self.busy = s.busy;
        self.watch = s.watch;
        self.retry_at = s.retry_at;
        self.aim = s.aim;
    }

    fn due_at(&mut self, path: &Path) -> Option<&mut Due> {
        self.due.iter_mut().find(|d| agent::same_file(&d.path, path))
    }

    /// Whether an agent changed a file whose line endings aren't settled.
    pub(crate) fn endings_due(&self) -> bool {
        self.due.iter().any(|d| d.last != d.start)
    }

    /// Whether closing has line endings to put back: an agent changed a file's
    /// text, and its line endings too. Nothing else about it holds up a quit,
    /// nor does a change that still waits as a card: that's not put back.
    pub(crate) fn endings_to_put_back(&self) -> bool {
        let shown = (&self.items, &self.aim);
        let waits = |path: &Path| self.sessions.iter().map(|s| (&s.items, &s.aim)).chain([shown]).any(|(items, aim)| change_waits(items, aim, path));
        self.due.iter().any(|d| d.last != d.with_endings(&d.last) && (d.text || plain(&d.last) != plain(&d.start)) && !waits(&d.path))
    }

    /// The window closes: no agent is at work any more.
    fn stop_all(&self) {
        self.sessions.iter().map(|s| &s.conn).chain([&self.conn]).flatten().for_each(agent::Conn::stop);
    }

    /// MarkCraft saved a document: `path` has `raw` now. That's what a later
    /// Reject puts back, and what an agent's own change is told apart from.
    pub(crate) fn saved(&mut self, path: &Path, raw: &str) {
        if let Some(d) = self.due_at(path) {
            (d.start, d.last) = (raw.into(), raw.into());
        }
        self.wrote(path, raw);
        for (items, aim) in self.sessions.iter_mut().map(|s| (&s.items, &mut s.aim)).chain([(&self.items, &mut self.aim)]) {
            for (k, m) in &mut aim.edits {
                if matches!(items.get(*k), Some(Item::Edit(Edit { disk_before: Some((p, _)), .. })) if agent::same_file(p, path)) {
                    m.saved_since = true;
                }
            }
        }
    }

    /// MarkCraft wrote `raw` to `path`, which is no change of an agent's.
    fn wrote(&mut self, path: &Path, raw: &str) {
        for w in self.sessions.iter_mut().map(|s| &mut s.watch).chain([&mut self.watch]).flatten().filter(|w| agent::same_file(&w.path, path)) {
            w.text = raw.to_string();
            w.modified = None; // look again: the agent may write right after
        }
    }

    /// Shows session `k` (keeping the current one in its slot).
    fn switch_to(&mut self, k: usize) {
        if k == self.active || k >= self.sessions.len() {
            return;
        }
        self.renaming = None;
        let cur = self.take_shown();
        self.sessions[self.active] = cur;
        let next = std::mem::take(&mut self.sessions[k]);
        self.active = k;
        self.show(next);
    }

    /// The person chose an agent for the shown session.
    pub(crate) fn choose(&mut self, k: usize) {
        self.settings.selected = k;
        self.lost = None;
    }

    /// Takes a typed server address for agent `k`. True if it's a new one;
    /// one that can't be used stays in the box, with the reason.
    fn set_address(&mut self, k: usize, typed: &str) -> bool {
        match agent::normalize(typed) {
            Ok(url) => {
                (self.edit_line, self.address_no) = (None, None);
                let new = self.settings.agents[k].url != url;
                self.settings.agents[k].url = url;
                new
            }
            Err(why) => {
                self.address_no = Some((k, why));
                false
            }
        }
    }

    /// Names the shown session (an empty name leaves it as it was). A session
    /// the person named keeps its name when the first message is sent.
    ///
    /// Typora's rule (`bindRename`, TypeMark/appsrc/window/frame.js): control
    /// characters are removed and the ends trimmed; an empty or unchanged
    /// name changes nothing. (It also removes `/` and `\`, which only matter
    /// for file names, so they're kept here.)
    fn rename_session(&mut self, name: &str) {
        let name: String = name.chars().filter(|c| !c.is_control()).collect();
        let name = name.trim();
        if !name.is_empty() && name != self.name {
            self.name = name.to_string();
        }
    }

    /// Opens the name box for the shown session, its name selected.
    pub(crate) fn start_rename(&mut self) {
        self.renaming = Some(self.name.clone());
        self.rename_fresh = true;
    }

    /// Starts a new, empty session with the current agent and shows it.
    fn new_session(&mut self) {
        let (agent, lost) = (self.settings.selected, self.lost.clone());
        self.sessions.push(Session { name: NEW_SESSION.into(), agent, lost, ..Default::default() });
        self.switch_to(self.sessions.len() - 1);
    }

    /// Deletes the shown session (stopping its agent) and shows a neighbour.
    fn delete_session(&mut self) {
        let gone = self.take_shown();
        let lost = gone.lost.clone();
        drop(gone); // ends its agent program
        self.sessions.remove(self.active);
        if self.sessions.is_empty() {
            self.sessions.push(Session { name: NEW_SESSION.into(), agent: self.settings.selected, lost, ..Default::default() });
        }
        self.active = self.active.min(self.sessions.len() - 1);
        let next = std::mem::take(&mut self.sessions[self.active]);
        self.show(next);
    }

    fn agent_name(&self, k: usize) -> String {
        self.settings.agents.get(k).map(|a| a.name.clone()).unwrap_or_default()
    }

    /// Each session's name and agent, and whether it's working.
    fn session_list(&self) -> Vec<(String, String, bool)> {
        let agent_name = |k: usize, lost: &Option<Lost>| match lost {
            Some(l) if l.name().is_empty() => "no assistant chosen".into(),
            Some(l) => l.name().to_string(),
            None => self.agent_name(k),
        };
        self.sessions
            .iter()
            .enumerate()
            .map(|(k, s)| {
                if k == self.active {
                    (self.name.clone(), agent_name(self.settings.selected, &self.lost), self.busy)
                } else {
                    (s.name.clone(), agent_name(s.agent, &s.lost), s.busy)
                }
            })
            .collect()
    }

    /// Saves every session's conversation (its words; cards become notes).
    fn save_sessions(&mut self) {
        let Some(path) = sessions_path() else { return };
        match read_sessions(&path) {
            Ok(None) => self.sessions_unread = false,
            _ if self.sessions_unread => return,
            Ok(Some(_)) => {}
            Err(why) => {
                self.sessions_trouble = format!("MarkCraft can't save your conversations: their file was changed, and {why}. It's left as it is. Repair it or move it away; they're then saved with the next message. The file: {}", path.display());
                return;
            }
        }
        self.sessions_trouble.clear();
        let item_json = |i: &Item| -> Option<serde_json::Value> {
            let (role, text) = match i {
                Item::User(t) => ("user", t.clone()),
                Item::Agent(t) => ("agent", t.clone()),
                Item::Note(t) => ("note", t.clone()),
                Item::Error(t) => ("error", t.clone()),
                Item::Step { title, .. } => ("note", format!("• {title}")),
                Item::Edit(e) => ("note", match e.state {
                    EditState::Accepted => "Change accepted".into(),
                    EditState::Rejected => "Change rejected".into(),
                    EditState::Waiting => "A change was waiting for Accept or Reject".into(),
                }),
                Item::Ask(a) => ("note", format!("{} → {}", a.title, a.answer.clone().unwrap_or_else(|| "not answered".into()))),
                _ => return None,
            };
            Some(serde_json::json!({ "role": role, "text": text }))
        };
        let list: Vec<serde_json::Value> = self
            .sessions
            .iter()
            .enumerate()
            .map(|(k, s)| {
                let (name, agent, lost, items) = if k == self.active { (&self.name, self.settings.selected, &self.lost, &self.items) } else { (&s.name, s.agent, &s.lost, &s.items) };
                // (The name too: the list may be another one next time.)
                let Lost { at: agent, name: agent_name } = lost.clone().unwrap_or_else(|| Lost { at: agent, name: Some(self.agent_name(agent)) });
                serde_json::json!({ "name": name, "agent": agent, "agent_name": agent_name, "items": items.iter().filter_map(item_json).collect::<Vec<_>>() })
            })
            .collect();
        let v = serde_json::json!({ "active": self.active, "sessions": list });
        if let Some(d) = path.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        let _ = crate::safe_write::write_if_changed(&path, serde_json::to_string_pretty(&v).unwrap_or_default());
    }

    /// The sessions saved last time (their agents start fresh).
    fn load_sessions(&mut self) {
        let saved = sessions_path().and_then(|p| {
            read_sessions(&p).unwrap_or_else(|why| {
                self.sessions_unread = true;
                self.sessions_trouble = format!("MarkCraft can't use the file with your earlier conversations: {why}. It's left as it is, and new conversations aren't saved. Repair this file or move it away, then restart MarkCraft: {}", p.display());
                None
            })
        });
        let mut named_now = false;
        let mut list: Vec<Session> = saved
            .as_ref()
            .and_then(|v| v["sessions"].as_array())
            .map(|a| {
                a.iter()
                    .map(|s| {
                        let mut items: Vec<Item> = s["items"]
                            .as_array()
                            .map(|it| {
                                it.iter()
                                    .filter_map(|i| {
                                        let t = i["text"].as_str()?.to_string();
                                        Some(match i["role"].as_str()? {
                                            "user" => Item::User(t),
                                            "agent" => Item::Agent(t),
                                            "error" => Item::Error(t),
                                            _ => Item::Note(t),
                                        })
                                    })
                                    .collect()
                            })
                            .unwrap_or_default();
                        if !items.is_empty() && !matches!(items.last(), Some(Item::Note(n)) if n == RESUMED) {
                            items.push(Item::Note(RESUMED.into()));
                        }
                        let (at, name) = (s["agent"].as_u64().unwrap_or(0) as usize, s["agent_name"].as_str());
                        let whose = self.settings.whose(at, name);
                        named_now |= name.is_none() && whose.is_ok();
                        Session {
                            name: s["name"].as_str().unwrap_or(NEW_SESSION).to_string(),
                            agent: *whose.as_ref().unwrap_or(&0),
                            lost: whose.err().map(|name| Lost { at, name }),
                            items,
                            ..Default::default()
                        }
                    })
                    .collect()
            })
            .unwrap_or_default();
        if list.is_empty() {
            let lost = self.settings.unreadable.as_ref().map(|_| Lost::never_chosen());
            list.push(Session { name: NEW_SESSION.into(), agent: self.settings.selected, lost, ..Default::default() });
        }
        let active = saved.as_ref().and_then(|v| v["active"].as_u64()).unwrap_or(0) as usize;
        self.sessions = list;
        self.active = active.min(self.sessions.len() - 1);
        let shown = std::mem::take(&mut self.sessions[self.active]);
        self.show(shown);
        // The settings file couldn't take what the earlier version's positions
        // mean, so the names have to be in this one before the list changes.
        if named_now && !self.settings.trouble.is_empty() {
            self.save_sessions();
        }
    }
}

/// agent-sessions.json, if it's there and all of it can be used. Otherwise why
/// not: what's left out would be gone with the next save.
fn read_sessions(p: &Path) -> Result<Option<serde_json::Value>, String> {
    let Some(v) = agent::read_json(p)? else { return Ok(None) };
    let item = |i: &serde_json::Value| i["role"].is_string() && i["text"].is_string();
    let session = |s: &serde_json::Value| s["name"].is_string() && s["agent"].is_u64() && s["items"].as_array().is_some_and(|l| l.iter().all(item));
    match v["sessions"].as_array() {
        None => Err("it has no list of \"sessions\"".into()),
        Some(l) => match l.iter().position(|s| !session(s)) {
            Some(k) => Err(format!("conversation number {} in it isn't complete", k + 1)),
            None => Ok(Some(v)),
        },
    }
}

/// Shown under a conversation brought back from last time.
const RESUMED: &str = "Earlier conversation. The agent starts fresh from here and doesn't remember it.";

fn sessions_path() -> Option<PathBuf> {
    if agent::NO_SAVE.load(std::sync::atomic::Ordering::Relaxed) {
        return None;
    }
    crate::state_path().map(|p| p.with_file_name("agent-sessions.json"))
}

struct Watch {
    path: PathBuf,
    /// The document it belongs to (see [`Aim`]).
    doc: u64,
    modified: Option<SystemTime>,
    text: String,
    checked: Instant,
    /// The person (or auto-accept) already approved the agent's edit, so
    /// the change on disk goes straight in.
    trusted: bool,
}

/// A file an agent may write itself, from the start of its turn until its line
/// endings are settled: no agent is at work on it (its turn ended, it was
/// stopped or lost, its session deleted, or the document closed) and none of
/// its changes to the file waits, or MarkCraft ends unasked. Then, if a text change was kept, the file
/// gets the line endings of `start` back; if only the line endings changed,
/// the document takes them over. This is about what the agent changed, so the
/// document's own (which may differ) count only when it's saved. What can't be
/// done then stays due (see [`App::agent_settle`]).
struct Due {
    path: PathBuf,
    doc: u64,
    /// The file when the turn began, or as last saved.
    start: String,
    /// The file as an agent (or MarkCraft) was last seen to write it.
    last: String,
    /// A text change was put in the document.
    text: bool,
    /// Looked at since the last news.
    tried: bool,
    /// The person was told it failed.
    said: bool,
}

impl Due {
    fn new(path: PathBuf, doc: u64, raw: String) -> Due {
        Due { path, doc, last: raw.clone(), start: raw, text: false, tried: false, said: false }
    }

    /// The file's text `raw` with the line endings it had at the start (as it
    /// is, if it had no lines then).
    fn with_endings(&self, raw: &str) -> String {
        if self.start.contains('\n') {
            Endings::of(&self.start).apply(&plain(raw)).into_owned()
        } else {
            raw.into()
        }
    }
}

/// Whether a session's change to this file waits as a card.
fn change_waits(items: &[Item], aim: &Aim, path: &Path) -> bool {
    items.iter().enumerate().any(|(k, i)| matches!(i, Item::Edit(e) if waits_at(k, e, aim, path)))
}

/// Whether change `k` is one to this file, and waits.
fn waits_at(k: usize, e: &Edit, aim: &Aim, path: &Path) -> bool {
    e.state == EditState::Waiting && e.disk_before.as_ref().is_some_and(|(p, _)| agent::same_file(p, path)) && !aim.edits.get(&k).is_some_and(|m| m.saved_since)
}

/// A conversation, shown or not, for what's about all of them.
struct Talk<'a> {
    name: &'a str,
    /// Its assistant is in the middle of a turn. (One that was stopped or lost
    /// isn't, or it could be in the way of something for good.)
    working: bool,
    acp: bool,
    watch: &'a Option<Watch>,
    items: &'a [Item],
    aim: &'a Aim,
}

/// Whether a session's agent can still be working. After Stop, or when the
/// connection was lost, the end of the turn may never be heard.
fn at_work(conn: &Option<agent::Conn>, connected: bool, status: &str) -> bool {
    conn.as_ref().is_some_and(|c| !c.cancel.load(std::sync::atomic::Ordering::Relaxed)) && (connected || status.starts_with("Starting"))
}

enum Item {
    User(String),
    Agent(String),
    Thought(String),
    Step { id: String, title: String, status: String },
    Plan(Vec<(String, String)>),
    Ask(Ask),
    Edit(Edit),
    Note(String),
    Error(String),
}

/// A question waiting for the person: run a command, make an edit…
struct Ask {
    title: String,
    edit: bool,
    /// The files an edit is to, as far as the agent said.
    files: Vec<PathBuf>,
    diff: Option<Vec<DiffLine>>,
    choices: Vec<Choice>,
    answer: Option<String>,
    reply: Option<Reply>,
}

enum Reply {
    Agent(Sender<Option<String>>),
    Action { what: String, arg: String, reply: Sender<Result<String, String>> },
}

/// A proposed change to the open document.
struct Edit {
    lines: Vec<DiffLine>,
    text: String,
    state: EditState,
    reply: Option<Sender<Result<(), String>>>,
    /// The agent changed the file on disk itself: what to put back on Reject.
    disk_before: Option<(PathBuf, String)>,
}

#[derive(PartialEq)]
enum EditState {
    Waiting,
    Accepted,
    Rejected,
}

impl Default for Panel {
    fn default() -> Self {
        let mut p = Panel {
            settings: agent::Settings::load(),
            conn: None,
            connected: false,
            status: String::new(),
            models: Vec::new(),
            items: Vec::new(),
            input: String::new(),
            busy: false,
            show_settings: false,
            confirm_commands: false,
            watch: None,
            due: Vec::new(),
            edit_line: None,
            address_no: None,
            retry_at: None,
            lost: None,
            sessions_trouble: String::new(),
            sessions_unread: false,
            name: NEW_SESSION.into(),
            active: 0,
            sessions: Vec::new(),
            confirm_delete: false,
            delete_found: false,
            renaming: None,
            scope_once: None,
            prompt_once: None,
            drafting_commit: false,
            rename_fresh: false,
            aim: Aim::default(),
            undo: Vec::new(),
            gate: Default::default(),
        };
        p.load_sessions();
        p
    }
}

const REJECTED: &str = "The person rejected this change.";
const STOPPED: &str = "The person stopped this before the change was accepted, so nothing was changed.";
const ACCEPT_REPLACES: &str = "Accept replaces your text with the assistant's version. Reject keeps your text.";

impl App {
    /// Shows or hides the panel.
    pub(crate) fn toggle_agent_panel(&mut self) {
        self.agent.settings.open = !self.agent.settings.open;
        self.agent.settings.save();
    }

    /// Where the agent sees the document: its file, or (not saved yet) a
    /// working copy of its own in the temporary folder.
    fn agent_doc_path(&mut self) -> PathBuf {
        let id = self.agent_front_id();
        let copy = || std::env::temp_dir().join("MarkCraft").join(format!("{id:016x}")).join(format!("{}.md", self.doc_name().trim_end_matches(".md")));
        self.path.clone().unwrap_or_else(copy)
    }

    /// The draft id of the document in front (see [`Aim`]).
    pub(crate) fn agent_front_id(&mut self) -> u64 {
        if self.draft_id == 0 {
            self.draft_id = crate::extras::new_draft_id();
        }
        self.draft_id
    }

    /// The tab of document `id`, if it's still open.
    pub(crate) fn agent_tab(&self, id: u64) -> Option<usize> {
        (0..self.docs.len()).find(|&i| id != 0 && id == if i == self.active { self.draft_id } else { self.docs[i].draft_id })
    }

    /// Document `id`'s text and file, if it's still open.
    fn agent_doc(&self, id: u64) -> Option<(&str, Option<&Path>)> {
        self.agent_tab(id).map(|i| if i == self.active { (self.text.as_str(), self.path.as_deref()) } else { (self.docs[i].text.as_str(), self.docs[i].path.as_deref()) })
    }

    /// The document the agent's requests to read or write are about.
    fn agent_aim(&self) -> u64 {
        match &self.agent.conn {
            Some(c) if c.def.kind == Kind::Acp => self.agent.aim.conn.1,
            _ => self.agent.aim.turn,
        }
    }

    /// Changes document `id`, wherever its tab is, if it still has one of the
    /// texts the change was made from. Otherwise nothing changes, and the
    /// answer says why. `passage`: see [`Ev::EditDoc`].
    fn agent_change(&mut self, ctx: &egui::Context, id: u64, from: &[&str], text: &str, passage: bool) -> Result<(), String> {
        let Some(i) = self.agent_tab(id) else {
            return Err("The document this change was made for has been closed, so nothing was changed.".into());
        };
        // Every text of an assistant's that gets into a tab comes through here.
        if self.agent_file(i).is_some_and(|p| self.being_discarded(i, p)) {
            return Err(DISCARDING.into());
        }
        let now = if i == self.active { &self.text } else { &self.docs[i].text };
        if now != text && !from.contains(&now.as_str()) {
            let name = if i == self.active { self.doc_name() } else { self.docs[i].title() };
            return Err(format!("“{name}” has been edited since the assistant read it, so this change no longer fits and nothing was changed."));
        }
        // The agent has the new text only if it had the rest of the old one.
        let now = now.clone();
        self.agent.due.iter_mut().filter(|d| d.doc == id).for_each(|d| d.text = true);
        let aim = &mut self.agent.aim;
        for had in [&mut aim.seen, &mut aim.knows] {
            if !passage || had.get(&id) == Some(&now) {
                had.insert(id, text.to_string());
            }
        }
        if !passage {
            aim.knew.remove(&id);
        }
        self.change_tab(ctx, i, text.to_string());
        Ok(())
    }

    /// Whether `text` could drop words the person wrote in document `id`.
    fn agent_drops(&self, id: u64, text: &str) -> bool {
        let aim = &self.agent.aim;
        self.agent_doc(id).map(|d| d.0).or_else(|| self.closed_text(id)).is_some_and(|now| {
            drops_words(aim.knows.get(&id).map(String::as_str), now, text) || aim.knew.get(&id).is_some_and(|knew| from_earlier(knew, now, text))
        })
    }

    /// A message about document `id` goes out, and the agent can be counted on
    /// to have `text` of it.
    fn agent_told(&mut self, id: u64, text: String) {
        let aim = &mut self.agent.aim;
        if let Some(old) = aim.knows.insert(id, text).filter(|old| *old != aim.knows[&id]) {
            aim.knew.insert(id, old);
        }
    }

    /// What's said when an automatic change waits as a card after all.
    fn agent_held_back(&self, id: u64) -> String {
        let Some(i) = self.agent_tab(id) else {
            return "The document was closed with changes the assistant may not have seen, so its change waits. The file has the assistant's version. Reject puts your text back.".into();
        };
        let unsaved = if i == self.active { self.dirty() } else { self.docs[i].dirty() };
        format!(
            "“{}” has {} the assistant may not have seen, so its change wasn't put in automatically.",
            self.tab_info(i).0,
            if unsaved { "unsaved changes" } else { "changes" }
        )
    }

    /// Replaces the text of tab `i`, in front or not; it can be undone there.
    pub(crate) fn change_tab(&mut self, ctx: &egui::Context, i: usize, text: String) {
        let front = i == self.active;
        let (before, id) = if front { (self.text.clone(), self.draft_id) } else { (self.docs[i].text.clone(), self.docs[i].draft_id) };
        if text == before {
            return;
        }
        if !front {
            self.docs[i].text = text;
            self.agent.undo.push((id, before));
            return;
        }
        if self.reset_editors {
            // Just brought to the front: its text boxes are made afresh.
            self.agent.undo.push((id, before.clone()));
        }
        // The text box notes its text for undo only now and then: make sure
        // the last words typed are there.
        for id in self.editor_ids() {
            if let Some(mut st) = egui::text_edit::TextEditState::load(ctx, id) {
                let mut undo = st.undoer();
                undo.add_undo(&(st.cursor.char_range().unwrap_or_default(), before.clone()));
                st.set_undoer(undo);
                st.store(ctx, id);
            }
        }
        self.agent_apply(ctx, text);
    }

    fn agent_cwd(&self) -> PathBuf {
        self.path
            .as_ref()
            .and_then(|p| p.parent().map(PathBuf::from))
            .or_else(|| self.folder.clone())
            .or_else(|| std::env::var_os("HOME").map(PathBuf::from))
            .unwrap_or_else(std::env::temp_dir)
    }

    /// Starts (or restarts) the connection the panel needs right now.
    fn agent_connect(&mut self, ctx: &egui::Context) {
        if self.agent.lost.is_some() {
            return;
        }
        let Some(def) = self.agent.settings.agents.get(self.agent.settings.selected).cloned() else { return };
        let cwd = self.agent_cwd();
        let fresh = match &self.agent.conn {
            None => true,
            // Local models don't care which document is open; ACP sessions do.
            Some(c) => c.def != def || (def.kind == Kind::Acp && c.cwd != cwd),
        };
        if !fresh || self.agent.busy {
            return;
        }
        self.agent.conn = None;
        self.agent_close_waiting();
        self.agent.aim.knows.clear();
        self.agent.aim.knew.clear();
        self.agent.models.clear();
        self.agent.connected = false;
        self.agent.status = format!("Starting {}…", def.name);
        let doc = agent::DocInfo { path: self.agent_doc_path() };
        self.agent.aim.conn = (doc.path.clone(), self.agent_front_id());
        self.agent.conn = Some(agent::connect(&def, cwd, doc, ctx.clone(), self.agent.gate.clone()));
    }

    /// The part of the document sent with a message.
    fn agent_context(&self) -> (String, String) {
        let n = self.text.chars().count();
        let sel = self.last_selection.filter(|s| s.1 < s.2).map(|s| (s.1.min(n), s.2.min(n)));
        let slice = |a: usize, b: usize| self.text.chars().skip(a).take(b - a).collect::<String>();
        match self.agent.scope_once.unwrap_or(self.agent.settings.scope) {
            Scope::Selection => match sel {
                Some((a, b)) => ("The selected text".into(), slice(a, b)),
                None => ("The whole document (nothing is selected)".into(), self.text.clone()),
            },
            Scope::Section => {
                let at = self.last_cursor.map(|c| c.1).unwrap_or(0).min(n);
                let (a, b) = section_around(&self.text, at);
                ("The section around the cursor".into(), slice(a, b))
            }
            Scope::Document => ("The whole document".into(), self.text.clone()),
        }
    }

    /// The editor's right-click Ask Assistant item `k` (see `menu::ASK`):
    /// opens the panel and sends the request about the selection (or, with
    /// nothing selected, the section around the cursor). The last item only
    /// opens the panel with the message box ready.
    pub(crate) fn agent_ask(&mut self, ctx: &egui::Context, k: usize) {
        let Some(&(_, request)) = crate::menu::ASK.get(k) else { return };
        let has_sel = self.last_selection.is_some_and(|s| s.1 < s.2);
        if !self.agent.settings.open {
            self.agent.settings.open = true;
            self.agent.settings.save();
        }
        self.agent.scope_once = Some(if has_sel { Scope::Selection } else { Scope::Section });
        let what = if has_sel { "the selected text" } else { "the current section" };
        if request.is_empty() || self.agent.busy {
            if request.is_empty() {
                self.agent.input = format!("About {what}: ");
            } else {
                self.agent.input = request.replace("the selected text", what);
                self.flash(ctx, "The assistant is still working: your request is waiting in its message box");
            }
            ctx.memory_mut(|m| m.request_focus(egui::Id::new("agent-input")));
            return;
        }
        let msg = request.replace("the selected text", what);
        self.agent_say(ctx, &msg);
    }

    /// The Changes tab's Write message: asks the assistant for a commit
    /// message for `diff` and puts its reply in the message box.
    pub(crate) fn agent_draft_commit(&mut self, ctx: &egui::Context, diff: &str, files: usize) {
        if self.agent.busy {
            self.flash(ctx, "The assistant is still working on something else");
            return;
        }
        if !self.agent.settings.open {
            self.agent.settings.open = true;
            self.agent.settings.save();
        }
        if self.agent.lost.is_some() {
            self.flash(ctx, "Choose an assistant in the panel first");
            return;
        }
        self.agent.prompt_once = Some(format!(
            "Write a git commit message for the changes below. Reply with only the message, nothing else: \
a summary line of at most 60 characters in the imperative mood (\"Add…\", \"Fix…\"), then, if it helps, a blank line \
and up to four short bullet points. Don't run commands, don't edit files, and don't use code fences.\n\n\
~~~~~diff\n{diff}\n~~~~~\n"
        ));
        self.agent.drafting_commit = true;
        let what = if files == 1 { "1 file".to_string() } else { format!("{files} files") };
        self.agent_say(ctx, &format!("Write a commit message for the changes to {what}."));
        if !self.agent.busy {
            // Not sent (no agent): don't leave the request waiting.
            self.agent.prompt_once = None;
            self.agent.drafting_commit = false;
        }
    }

    /// Testing aid: sends a message as if typed.
    pub(crate) fn agent_say(&mut self, ctx: &egui::Context, msg: &str) {
        self.agent.input = msg.to_string();
        self.agent_send(ctx);
    }

    /// A reply (or the connection) is still on its way.
    pub(crate) fn agent_busy(&self) -> bool {
        let waiting_on_person = self.agent.items.iter().any(|i| match i {
            Item::Edit(e) => e.state == EditState::Waiting,
            Item::Ask(a) => a.answer.is_none(),
            _ => false,
        });
        !waiting_on_person && (self.agent.busy || (self.agent.conn.is_some() && !self.agent.connected && self.agent.status.starts_with("Starting")))
    }

    fn agent_send(&mut self, ctx: &egui::Context) {
        let msg = self.agent.input.trim().to_string();
        if msg.is_empty() || self.agent.busy || self.agent.lost.is_some() {
            return;
        }
        // Its turn would begin with a file that's about to change.
        if self.path.as_ref().is_some_and(|p| self.discard_touches(p)) {
            self.flash(ctx, "This file's changes are being discarded. Send your message when that's done");
            return;
        }
        self.agent_connect(ctx);
        self.agent.watch = None; // that of a turn that never ended
        self.agent_settle(true);
        let path = self.agent_doc_path();
        let acp = self.agent.conn.as_ref().is_some_and(|c| c.def.kind == Kind::Acp);
        if acp && self.path.is_none() {
            // Not saved yet: give the agent a working copy to read.
            if let Some(d) = path.parent() {
                let _ = std::fs::create_dir_all(d);
            }
            let _ = std::fs::write(&path, &self.text);
        }
        let (what, part) = self.agent_context();
        self.agent.scope_once = None;
        let own_prompt = self.agent.prompt_once.take();
        let whole = own_prompt.is_none() && what.starts_with("The whole document");
        let mut prompt = format!("{msg}\n\n---\nFrom MarkCraft: the open document is \"{}\" at {}.", self.doc_name(), path.display());
        if acp {
            prompt += " To change it, edit that file; MarkCraft shows the person your changes (it may have unsaved changes, so read it rather than relying on the copy on disk).";
        }
        prompt += &format!("\n{what}:\n~~~~~markdown\n{part}\n~~~~~\n");
        if let Some(p) = own_prompt {
            prompt = p;
        }
        if self.agent.name == NEW_SESSION || self.agent.name.is_empty() {
            let one: String = msg.split_whitespace().collect::<Vec<_>>().join(" ");
            self.agent.name = if one.chars().count() > 40 { format!("{}…", one.chars().take(40).collect::<String>().trim_end()) } else { one };
        }
        self.agent.items.push(Item::User(msg));
        self.agent.input.clear();
        self.agent.save_sessions();
        // What the agent changes from here on is for this document.
        let doc = self.agent_front_id();
        let aim = &mut self.agent.aim;
        aim.turn = doc;
        if agent::same_file(&aim.conn.0, &path) {
            aim.conn.1 = doc;
        }
        aim.seen.insert(doc, self.text.clone());
        if acp && aim.knows.get(&doc) != Some(&self.text) {
            // It works from the file (or the working copy).
            match std::fs::read_to_string(&path) {
                Ok(t) => self.agent_told(doc, plain(&t).into_owned()),
                Err(_) => drop(aim.knows.remove(&doc)),
            }
        } else if !acp && whole {
            // A local model can't read files: it has only what it's given.
            self.agent_told(doc, self.text.clone());
        }
        // Agents that write the file directly: notice what they change.
        self.agent.watch = acp.then(|| {
            let text = std::fs::read_to_string(&path).unwrap_or_default();
            let others = self.agent.sessions.iter().filter_map(|s| s.watch.as_ref()).any(|w| agent::same_file(&w.path, &path));
            if let Some(d) = self.agent.due_at(&path).filter(|d| others || d.last == text) {
                // Still due, or another session is at work on it.
                d.doc = doc;
            } else if self.path.as_ref() == Some(&path) {
                // Another program may have changed the line endings since.
                if !self.dirty() && plain(&text) == self.text {
                    self.set_endings(self.active, Endings::of(&text));
                }
                self.agent.due.retain(|d| !agent::same_file(&d.path, &path));
                self.agent.due.push(Due::new(path.clone(), doc, text.clone()));
            }
            Watch { modified: std::fs::metadata(&path).and_then(|m| m.modified()).ok(), path: path.clone(), doc, text, checked: Instant::now(), trusted: false }
        });
        // The agent may write the file from here on: the text as it is now is kept.
        self.write_drafts();
        if let Some(c) = &self.agent.conn {
            if c.tx.send(agent::Cmd::Prompt(prompt)).is_ok() {
                self.agent.busy = true;
            }
        }
    }

    /// Puts the agent's version of the document in the editor (undoable with Cmd-Z).
    pub(crate) fn agent_apply(&mut self, ctx: &egui::Context, text: String) {
        if text == self.text {
            return;
        }
        self.text = text;
        let n = self.text.chars().count();
        for id in self.editor_ids() {
            if let Some(mut st) = egui::text_edit::TextEditState::load(ctx, id) {
                if let Some(r) = st.cursor.char_range() {
                    let c = r.primary.index.0.min(n);
                    st.cursor.set_char_range(Some(egui::text::CCursorRange::one(egui::text::CCursor::new(c))));
                    st.store(ctx, id);
                }
            }
        }
        if let Some((id, a, b)) = self.last_selection {
            self.last_selection = Some((id, a.min(n), b.min(n)));
        }
        ctx.request_repaint();
    }

    /// Puts off an app action until this frame's letters are in their document:
    /// it may open a box, or bring another document to the front.
    fn agent_act_later(&mut self, what: String, arg: String, reply: Sender<Result<String, String>>) {
        if let Some(c) = &self.agent.conn {
            self.later.push(crate::Later::Agent(Action { by: c.cancel.clone(), what, arg, reply }));
        }
    }

    /// Runs it, unless its assistant was stopped or its conversation deleted.
    pub(crate) fn agent_act(&mut self, ctx: &egui::Context, a: Action) {
        let asked = |c: &Option<agent::Conn>| c.as_ref().is_some_and(|c| std::sync::Arc::ptr_eq(&c.cancel, &a.by));
        let shown = self.agent.active;
        let k = if asked(&self.agent.conn) { Some(shown) } else { self.agent.sessions.iter().position(|s| asked(&s.conn)) };
        let Some(k) = k.filter(|_| !a.by.load(std::sync::atomic::Ordering::Relaxed)) else { return };
        self.agent.switch_to(k);
        let r = self.agent_action(ctx, &a.what, &a.arg);
        self.agent.switch_to(shown);
        let _ = a.reply.send(r);
    }

    /// Runs one of a local model's app actions.
    fn agent_action(&mut self, ctx: &egui::Context, what: &str, arg: &str) -> Result<String, String> {
        match what {
            "save_document" => {
                let Some(i) = self.agent_tab(self.agent_aim()) else {
                    return Err("The document has been closed.".into());
                };
                let front = i == self.active;
                if if front { self.path.is_none() } else { self.docs[i].path.is_none() } {
                    return Err("The document hasn't been saved yet; the person has to choose where.".into());
                }
                // (Said to the assistant only: the person didn't save.)
                if self.agent_file(i).is_some_and(|p| self.being_discarded(i, p)) {
                    return Err("The person is discarding this file's changes right now, so it wasn't saved. Try again when that's done.".into());
                }
                if front {
                    return if self.save() { Ok("Saved.".into()) } else { Err("Saving failed.".into()) };
                }
                self.write_tab(i).map(|_| "Saved.".into()).map_err(|e| {
                    self.save_failed(i, &e);
                    format!("Saving failed: {e}")
                })
            }
            "open_file" => {
                let p = PathBuf::from(arg);
                if !p.is_file() {
                    return Err(format!("There's no file at {arg}."));
                }
                self.open_file(ctx, &p);
                // The agent goes on with the document it opened.
                if self.path.as_ref().is_some_and(|q| agent::same_file(q, &p)) {
                    self.agent.aim.turn = self.agent_front_id();
                    self.agent.aim.seen.insert(self.agent.aim.turn, self.text.clone());
                }
                Ok(format!("Opened {arg}."))
            }
            _ => Err(format!("Unknown action {what}.")),
        }
    }

    /// Handles what the agent sent since the last frame.
    pub(crate) fn agent_poll(&mut self, ctx: &egui::Context) {
        // Sessions in the background: let each one handle its agent's news.
        let shown = self.agent.active;
        for k in 0..self.agent.sessions.len() {
            if k != shown && self.agent.sessions[k].conn.is_some() {
                self.agent.switch_to(k);
                self.agent_poll_shown(ctx);
                self.agent.switch_to(shown);
            }
        }
        self.agent_poll_shown(ctx);
        self.agent_settle(false);
    }

    fn agent_poll_shown(&mut self, ctx: &egui::Context) {
        let mut evs = Vec::new();
        if let Some(c) = &self.agent.conn {
            while let Ok(e) = c.rx.try_recv() {
                evs.push(e);
            }
        }
        for e in evs {
            self.agent_event(ctx, e);
        }
        self.agent_watch(ctx);
    }

    fn agent_event(&mut self, ctx: &egui::Context, e: Ev) {
        let auto_edits = self.agent.settings.auto_edits;
        let auto_commands = self.agent.settings.auto_commands;
        // Step and question titles name files by their full path; show them
        // relative to the document's folder, and the home folder as ~.
        let tidy = {
            let folder = self.agent_cwd();
            let home = std::env::var("HOME").unwrap_or_default();
            move |t: String| tidy_paths(&t, &folder, &home)
        };
        let e = match e {
            Ev::Step { id, title, status } => Ev::Step { id, title: tidy(title), status },
            Ev::Ask { title, edit, files, outdated, diff, choices, reply } => Ev::Ask { title: tidy(title), edit, files, outdated, diff, choices, reply },
            other => other,
        };
        let stopped = self.agent.conn.as_ref().is_some_and(|c| c.cancel.load(std::sync::atomic::Ordering::Relaxed));
        let items = &mut self.agent.items;
        match e {
            Ev::Status { connected, note } => {
                self.agent.connected = connected;
                self.agent.status = note;
            }
            Ev::Models(m) => {
                let k = self.agent.settings.selected;
                let model = &self.agent.settings.agents[k].model;
                if model.is_empty() || !m.contains(model) {
                    self.agent.settings.use_model(k, m.first().cloned().unwrap_or_default());
                }
                self.agent.models = m;
            }
            Ev::Text(t) => match items.last_mut() {
                Some(Item::Agent(s)) => s.push_str(&t),
                _ => {
                    if !t.trim().is_empty() {
                        items.push(Item::Agent(t.trim_start().to_string()));
                    }
                }
            },
            Ev::Thought(t) => match items.last_mut() {
                Some(Item::Thought(s)) => s.push_str(&t),
                _ => {
                    if !t.trim().is_empty() {
                        items.push(Item::Thought(t.trim_start().to_string()));
                    }
                }
            },
            Ev::Step { id, title, status } => {
                let found = items.iter_mut().rev().find_map(|i| match i {
                    Item::Step { id: sid, title: t, status: s } if *sid == id => Some((t, s)),
                    _ => None,
                });
                match found {
                    Some((t, s)) => {
                        if !title.is_empty() {
                            *t = title;
                        }
                        if !status.is_empty() {
                            *s = status;
                        }
                    }
                    None => items.push(Item::Step { id, title: if title.is_empty() { "Working…".into() } else { title }, status }),
                }
            }
            Ev::Plan(p) => match items.last_mut() {
                Some(Item::Plan(old)) => *old = p,
                _ => items.push(Item::Plan(p)),
            },
            Ev::Ask { title, edit, files, outdated, diff, choices, reply } => {
                if stopped {
                    let _ = reply.send(None); // nobody is asked any more
                    return;
                }
                if edit && files.iter().any(|f| self.discard_touches(f)) {
                    let _ = reply.send(choices.iter().find(|c| c.kind == "reject_once").map(|c| c.id.clone()));
                    self.agent_refused(&files[0]);
                    return;
                }
                // (The turn's own document was sent along with the message.)
                let outdated = outdated && files.iter().any(|f| !self.agent.watch.as_ref().is_some_and(|w| agent::same_file(&w.path, f)));
                // If it doesn't say which file, it may be one that's being discarded.
                let held = outdated || edit && files.is_empty() && self.discarding();
                let auto = if edit { auto_edits && !held } else { auto_commands };
                let items = &mut self.agent.items;
                if outdated {
                    items.push(Item::Note("This file's changes were discarded after the assistant read it. Its version may have them, so it waits for your answer.".into()));
                }
                if let (true, Some(w)) = (edit, self.agent.watch.as_mut()) {
                    w.trusted = auto;
                }
                let allow = choices.iter().find(|c| c.kind == "allow_once").or_else(|| choices.iter().find(|c| c.kind.starts_with("allow")));
                if let (true, Some(c)) = (auto, allow) {
                    let _ = reply.send(Some(c.id.clone()));
                    if !edit {
                        items.push(Item::Note(format!("Allowed automatically: {title}")));
                    }
                } else {
                    let diff = diff.map(|(a, b)| agent::diff(&a, &b));
                    items.push(Item::Ask(Ask { title, edit, files, diff, choices, answer: None, reply: Some(Reply::Agent(reply)) }));
                }
            }
            Ev::ReadDoc { .. } | Ev::ReadPart { .. } => {
                let whole = matches!(e, Ev::ReadDoc { .. });
                let (Ev::ReadDoc { reply } | Ev::ReadPart { reply }) = e else { return };
                let id = self.agent_aim();
                if let Some(text) = self.agent_doc(id).map(|d| d.0.to_string()) {
                    if whole {
                        self.agent.aim.seen.insert(id, text.clone());
                        self.agent.aim.knows.insert(id, text.clone());
                        self.agent.aim.knew.remove(&id);
                    }
                    let _ = reply.send(text);
                } else if let Some(text) = std::fs::read_to_string(&self.agent.aim.conn.0).ok().filter(|_| id == self.agent.aim.conn.1) {
                    // Closed: what its file has.
                    let _ = reply.send(plain(&text).into_owned());
                } else {
                    self.agent.items.push(Item::Error("The assistant wanted to read a document that has been closed.".into()));
                }
            }
            Ev::WriteDoc { .. } | Ev::EditDoc { .. } => {
                let (text, approved, passage, reply) = match e {
                    Ev::WriteDoc { text, approved, reply } => (plain(&text).into_owned(), approved, None, reply),
                    Ev::EditDoc { base, text, reply } => (text, false, Some(base), reply),
                    _ => return,
                };
                if stopped {
                    // Nobody is asked any more, and nothing goes in unasked.
                    let _ = reply.send(Err(STOPPED.into()));
                    return;
                }
                let id = self.agent_aim();
                let file = self.agent_tab(id).and_then(|i| self.agent_file(i).filter(|p| self.being_discarded(i, p)));
                if let Some(file) = file.map(Path::to_path_buf) {
                    let _ = reply.send(Err(DISCARDING.into()));
                    self.agent_refused(&file);
                    return;
                }
                let open = self.agent_doc(id).map(|d| d.0.to_string());
                // The text it was made from. One passage of the live text
                // keeps all the rest, whatever the agent has seen of it.
                let drops = passage.is_none() && self.agent_drops(id, &text);
                let passage_only = passage.is_some();
                let seen = passage.or_else(|| self.agent.aim.seen.get(&id).cloned()).unwrap_or_default();
                let auto = approved || auto_edits;
                if let Some(base) = open.filter(|now| !auto || (drops && *now == seen)) {
                    if auto {
                        let say = format!("{} {ACCEPT_REPLACES}", self.agent_held_back(id));
                        self.agent.items.push(Item::Error(say));
                    }
                    let lines = agent::diff(&base, &text);
                    self.agent.aim.edits.insert(self.agent.items.len(), Made { doc: id, base, drops, passage: passage_only, saved_since: false, failed: false });
                    self.agent.items.push(Item::Edit(Edit { lines, text, state: EditState::Waiting, reply: Some(reply), disk_before: None }));
                } else {
                    let r = self.agent_change(ctx, id, &[&seen], &text, passage_only);
                    if let Err(why) = &r {
                        self.agent.items.push(Item::Error(why.clone()));
                    }
                    let _ = reply.send(r);
                }
            }
            Ev::Action { what, arg, reply } => {
                if auto_commands {
                    self.agent_act_later(what, arg, reply);
                } else {
                    let title = match what.as_str() {
                        "save_document" => "Save the document".to_string(),
                        _ => format!("Open {arg}"),
                    };
                    let choices = vec![
                        Choice { id: "allow".into(), name: "Allow".into(), kind: "allow_once".into() },
                        Choice { id: "reject".into(), name: "Don't allow".into(), kind: "reject_once".into() },
                    ];
                    items.push(Item::Ask(Ask { title, edit: false, files: Vec::new(), diff: None, choices, answer: None, reply: Some(Reply::Action { what, arg, reply }) }));
                }
            }
            Ev::Done(reason) => {
                self.agent.busy = false;
                if reason == "cancelled" {
                    items.push(Item::Note("Stopped.".into()));
                } else if reason == "refusal" {
                    items.push(Item::Note("The agent declined.".into()));
                } else if reason == "max_tokens" {
                    items.push(Item::Note("The answer was cut off: the model reached its length limit.".into()));
                }
                if reason == "cancelled" {
                    self.agent_forgets(false);
                }
                self.agent_watch_end(ctx);
                self.agent_close_waiting();
                self.agent.save_sessions();
                if std::mem::take(&mut self.agent.drafting_commit) && reason != "cancelled" {
                    let reply = self.agent.items.iter().rev().find_map(|i| if let Item::Agent(t) = i { Some(t.clone()) } else { None });
                    if let Some(m) = reply.map(|r| clean_commit_message(&r)).filter(|m| !m.is_empty()) {
                        self.git_ui.message = m;
                        self.flash(ctx, "The assistant wrote a commit message: check it, then Commit");
                    }
                }
            }
            Ev::Error(e) => {
                self.agent.busy = false;
                self.agent.drafting_commit = false;
                items.push(Item::Error(e));
                self.agent_watch_end(ctx);
                self.agent_close_waiting();
                // The message may not have reached the agent.
                self.agent_forgets(true);
            }
        }
    }

    /// A local model no longer has what was said in a turn that failed or was
    /// stopped (see `local_run`). It still has the turns before. Of another
    /// agent that isn't known, so after a failure it's taken to have nothing.
    fn agent_forgets(&mut self, failed: bool) {
        let local = self.agent.conn.as_ref().is_some_and(|c| c.def.kind == Kind::Local);
        let aim = &mut self.agent.aim;
        if local {
            for (id, text) in aim.knows.drain() {
                aim.knew.entry(id).or_insert(text);
            }
        } else if failed {
            aim.knows.clear();
            aim.knew.clear();
        }
    }

    /// Stops the turn. The agent may be waiting for an answer: it gets one.
    fn agent_stop(&mut self) {
        if let Some(c) = &self.agent.conn {
            c.stop();
        }
        self.agent_close_waiting();
        self.agent_settle(true);
    }

    /// When a turn ends, questions it left open can't be answered any more.
    fn agent_close_waiting(&mut self) {
        for i in &mut self.agent.items {
            if let Item::Edit(e) = i {
                if let Some(r) = e.reply.take() {
                    e.state = EditState::Rejected;
                    let _ = r.send(Err(STOPPED.into()));
                }
            }
            if let Item::Ask(a) = i {
                if a.reply.is_some() && a.answer.is_none() {
                    a.reply = None;
                    a.answer = Some("No longer needed".into());
                }
            }
        }
    }

    /// Notices the agent changing the document's file on disk by itself.
    fn agent_watch(&mut self, ctx: &egui::Context) {
        let due = self.agent.watch.as_ref().is_some_and(|w| w.checked.elapsed() > Duration::from_millis(400));
        if due {
            self.agent_watch_now(ctx);
        }
        if self.agent.watch.is_some() {
            ctx.request_repaint_after(Duration::from_millis(400));
        }
    }

    /// The turn is over: the last look at the file.
    fn agent_watch_end(&mut self, ctx: &egui::Context) {
        self.agent_watch_now(ctx);
        self.agent.watch = None;
        self.agent_settle(true);
    }

    /// Deletes the shown session, after a last look at what its agent did. A
    /// change found only now first has to be known about: then nothing is
    /// deleted yet, and the question says so. Whether it's deleted.
    fn agent_delete_session(&mut self, ctx: &egui::Context) -> bool {
        if let Some(c) = &self.agent.conn {
            c.stop();
        }
        self.agent_close_waiting();
        let known = self.agent_waiting_files().len();
        if let Some(w) = self.agent.watch.as_mut() {
            w.modified = None;
        }
        self.agent_watch_now(ctx);
        let found = self.agent_waiting_files().len() > known;
        self.agent.confirm_delete = found;
        self.agent.delete_found = found;
        if found {
            return false;
        }
        self.agent.watch = None;
        self.agent.delete_session();
        // (Now, so that its note is in a session that stays.)
        self.agent_settle(true);
        self.agent.save_sessions();
        true
    }

    /// The shown session's changes to files that wait: each one's document
    /// and file.
    fn agent_waiting_files(&self) -> Vec<(u64, &Path)> {
        let a = &self.agent;
        let mut list = Vec::new();
        for (k, i) in a.items.iter().enumerate() {
            let Item::Edit(Edit { state: EditState::Waiting, disk_before: Some((p, _)), .. }) = i else { continue };
            if let Some(m) = a.aim.edits.get(&k).filter(|m| !m.saved_since) {
                list.push((m.doc, p.as_path()));
            }
        }
        list
    }

    /// What deleting the shown session leaves behind: the assistant's version
    /// in the files of changes that wait.
    fn agent_delete_leaves(&self) -> String {
        let mut said: Vec<String> = Vec::new();
        for (id, path) in self.agent_waiting_files() {
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            let open = self.agent_doc(id).and_then(|d| d.1).is_some_and(|p| agent::same_file(p, path));
            let line = if open { format!("“{name}” keeps the assistant's version {}.", self.agent_until_saved(id)) } else { format!("“{name}” keeps the assistant's version.") };
            if !said.contains(&line) {
                said.push(line);
            }
        }
        if self.agent.delete_found && !said.is_empty() {
            said.insert(0, "The assistant changed the file just before it was stopped. Cancel to look at the change first.".into());
        }
        said.join("\n")
    }

    /// How long the file of document `id` has the assistant's version.
    fn agent_until_saved(&self, id: u64) -> &'static str {
        // (Auto Save doesn't try a text again that it couldn't save.)
        let auto_save = self.auto_save && self.agent_tab(id).is_some_and(|i| self.save_problem(i).is_none());
        if auto_save { "until Auto Save writes your text to it" } else { "until you save yours" }
    }

    /// The window closes: puts back what line endings still can be. What
    /// can't be written stays as it is.
    pub(crate) fn agent_closing(&mut self) {
        self.agent_ends(false);
    }

    /// The same when MarkCraft ends without having asked (a forced quit or
    /// close, or signing out of Windows). A change that waits as a card doesn't
    /// hold that up: nobody had their say, and nobody can any more.
    pub(crate) fn agent_closing_unasked(&mut self) {
        self.agent_ends(true);
    }

    fn agent_ends(&mut self, unasked: bool) {
        self.agent_look();
        if self.agent.endings_due() {
            self.agent.stop_all();
            let mut due = std::mem::take(&mut self.agent.due);
            due.retain_mut(|d| self.agent_settle_file(d, unasked));
            self.agent.due = due;
        }
    }

    /// Notes what agents did to their files since the last check, for the line
    /// endings only. (While the window isn't drawn, nothing is checked.)
    fn agent_look(&mut self) {
        let a = &mut self.agent;
        let watches: Vec<_> = a.sessions.iter().map(|s| &s.watch).chain([&a.watch]).flatten().collect();
        for d in a.due.iter_mut().filter(|d| watches.iter().any(|w| agent::same_file(&w.path, &d.path))) {
            if let Ok(raw) = std::fs::read_to_string(&d.path) {
                if raw != d.last {
                    d.last = raw;
                    d.tried = false;
                }
            }
        }
    }

    /// Decides the line endings of files agents wrote themselves, once that's
    /// settled (see [`Due`]). `again`: also those that couldn't be before.
    pub(crate) fn agent_settle(&mut self, again: bool) {
        let mut due = std::mem::take(&mut self.agent.due);
        due.retain_mut(|d| (d.tried && !again) || self.agent_settle_file(d, false));
        self.agent.due = due;
    }

    /// Whether `d` is still needed afterwards. `unasked`: see
    /// `agent_closing_unasked`.
    fn agent_settle_file(&mut self, d: &mut Due, unasked: bool) -> bool {
        // What git puts back keeps its line endings (see `agent_discarded`).
        if self.discard_touches(&d.path) {
            return true;
        }
        let open = self.agent_doc(d.doc).and_then(|o| o.1).is_some_and(|p| agent::same_file(p, &d.path));
        let a = &self.agent;
        let shown = (&a.conn, a.connected, &a.status, &a.watch, &a.items, &a.aim);
        let mut watched = false;
        for (conn, connected, status, watch, items, aim) in a.sessions.iter().map(|s| (&s.conn, s.connected, &s.status, &s.watch, &s.items, &s.aim)).chain([shown]) {
            let here = watch.as_ref().is_some_and(|w| agent::same_file(&w.path, &d.path));
            watched |= here;
            if (here && open && at_work(conn, connected, status)) || !unasked && change_waits(items, aim, &d.path) {
                return true;
            }
        }
        d.tried = true;
        let raw = match std::fs::read_to_string(&d.path) {
            Ok(raw) => raw,
            Err(e) => return watched || e.kind() != std::io::ErrorKind::NotFound,
        };
        // As it should be, or changed by someone else since: nothing to put back.
        let kept = Endings::of(&d.start);
        if raw == d.start || !d.start.contains('\n') || raw == kept.apply(&plain(&raw)) || raw != d.last {
            return watched;
        }
        if !d.text && plain(&raw) == plain(&d.start) {
            // Nothing but the line endings changed: that's what was wanted.
            for i in 0..self.docs.len() {
                let p = if i == self.active { &self.path } else { &self.docs[i].path };
                if p.as_ref().is_some_and(|p| agent::same_file(p, &d.path)) {
                    self.set_endings(i, Endings::of(&raw));
                }
            }
            if open {
                d.start = raw;
            }
            return watched;
        }
        let bytes = kept.apply(&plain(&raw)).into_owned();
        if let Err(e) = crate::safe_write::write(&d.path, &bytes) {
            if !std::mem::replace(&mut d.said, true) {
                self.agent.items.push(Item::Error(format!("The assistant changed the file's line endings, and they couldn't be put back yet:\n{}\n{e}", d.path.display())));
            }
            return true;
        }
        // (Not `saved`: it still has the assistant's text, and a change that waits goes on waiting.)
        self.agent.wrote(&d.path, &bytes);
        if self.endings.get(&d.doc) == Some(&kept) {
            self.endings_saved(d.doc, &bytes);
        }
        (d.start, d.last) = (bytes.clone(), bytes);
        self.agent.items.push(Item::Note("The assistant's version had other line endings. The file keeps the ones it had.".into()));
        watched
    }

    /// Tab `i` has its document from `path`, which has `raw`: notes its line
    /// endings. What an agent did to them isn't taken over here; what someone
    /// else (git, say) made of the file is.
    pub(crate) fn endings_of_file(&mut self, i: usize, path: &Path, raw: &str) {
        let mut endings = Endings::of(raw);
        if let Some(d) = self.agent.due_at(path) {
            if d.last != raw {
                *d = Due::new(d.path.clone(), d.doc, raw.into());
            } else if d.start.contains('\n') {
                endings = Endings::of(&d.start);
            }
        }
        self.set_endings(i, endings);
    }

    /// Says that an assistant wanted to change a file that's being discarded.
    fn agent_refused(&mut self, file: &Path) {
        let name = file.file_name().unwrap_or_default().to_string_lossy();
        self.agent.items.push(Item::Note(format!("The assistant wanted to change “{name}” while its changes were being discarded, so that was refused.")));
    }

    fn agent_talks(&self) -> Vec<Talk<'_>> {
        let a = &self.agent;
        let talk = |name, busy: bool, conn: &Option<agent::Conn>, connected, status: &str, watch, items, aim| {
            let acp = conn.as_ref().is_some_and(|c| c.def.kind == Kind::Acp);
            Talk { name, working: busy && at_work(conn, connected, status), acp, watch, items, aim }
        };
        // (The shown one's slot is empty.)
        let mut all: Vec<Talk> = a.sessions.iter().map(|s| talk(&s.name, s.busy, &s.conn, s.connected, &s.status, &s.watch, &s.items, &s.aim)).collect();
        let shown = talk(&a.name, a.busy, &a.conn, a.connected, &a.status, &a.watch, &a.items, &a.aim);
        match all.get_mut(a.active) {
            Some(slot) => *slot = shown,
            None => all.push(shown),
        }
        all
    }

    /// The files that answering card `k` of a conversation can write, now or
    /// with the next save. `None`: it doesn't wait. An edit that doesn't say
    /// which file it's to has none.
    fn agent_card_files<'a>(&'a self, talk: &Talk<'a>, k: usize) -> Option<Vec<&'a Path>> {
        match &talk.items[k] {
            Item::Edit(e) if e.state == EditState::Waiting => {
                // Reject writes the file it was made in; Accept the document,
                // which may have another file by now.
                let doc = talk.aim.edits.get(&k).and_then(|m| self.agent_doc(m.doc)?.1);
                Some(e.disk_before.as_ref().map(|d| d.0.as_path()).into_iter().chain(doc).collect())
            }
            Item::Ask(a) if a.edit && a.answer.is_none() => Some(a.files.iter().map(PathBuf::as_path).collect()),
            _ => None,
        }
    }

    /// Why these changes can't be discarded yet, a line for each reason: an
    /// assistant is at work on one of the files and may write it, in any
    /// conversation, or something about it waits for the person's answer.
    pub(crate) fn agent_in_the_way(&self, what: &crate::ToDiscard) -> Vec<String> {
        let name = |p: &Path| p.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let hit = |p: &Path| what.file_at(p).is_some();
        let mut said: Vec<String> = Vec::new();
        for p in self.agent.gate.writing().iter().filter(|p| hit(p)) {
            said.push(format!("An assistant is writing “{}” at this moment.", name(p)));
        }
        for t in self.agent_talks() {
            let talk = t.name;
            if t.working {
                // (A local model has no watch: it's given the document.)
                let doc = |id| self.agent_tab(id).and_then(|i| self.agent_file(i));
                let now: Vec<&Path> = t.watch.as_ref().map(|w| w.path.as_path()).into_iter().chain(doc(t.aim.turn)).filter(|p| hit(p)).collect();
                // The document an ACP connection was opened for stays its own.
                let first = [Some(t.aim.conn.0.as_path()), doc(t.aim.conn.1)].into_iter().flatten().filter(|p| t.acp && hit(p));
                for p in &now {
                    said.push(format!("An assistant is working on “{}” (conversation “{talk}”). Wait until it's done, or choose Stop in the assistant panel.", name(p)));
                }
                for p in first.filter(|p| !now.iter().any(|n| agent::same_file(n, p))) {
                    said.push(format!("An assistant is working, and can also change “{}”, which its conversation “{talk}” began with. Wait until it's done, or choose Stop in the assistant panel.", name(p)));
                }
            }
            for k in 0..t.items.len() {
                let Some(files) = self.agent_card_files(&t, k) else { continue };
                if matches!(t.items[k], Item::Ask(_)) && files.is_empty() {
                    said.push(format!("An assistant wants to edit a file and doesn't say which (conversation “{talk}”), so nothing can be discarded yet. Answer it in the assistant panel first."));
                }
                for p in files.into_iter().filter(|p| hit(p)) {
                    let mut line = format!("An assistant's change to “{}” waits for your answer (conversation “{talk}”). Choose Accept or Reject in the assistant panel first.", name(p));
                    let failed = t.aim.edits.get(&k).is_some_and(|m| m.failed);
                    if matches!(t.items[k], Item::Edit(_)) && (failed || p.metadata().is_ok_and(|m| m.permissions().readonly())) {
                        line += " The file can't be written right now. If neither works, delete the conversation.";
                    }
                    said.push(line);
                }
            }
        }
        let mut once = std::collections::HashSet::new();
        said.retain(|line| once.insert(line.clone()));
        said
    }

    /// Files were discarded: what was noted about them before counts no more.
    /// What git put back is no change of an assistant's, and nothing is put
    /// back in its place, nor where a new file was. (What connections still
    /// have of them: see [`crate::discard_gate`].)
    pub(crate) fn agent_discarded(&mut self, discard: &crate::Discard) {
        let done = discard.done();
        let hit = |p: &Path| discard.what.file_at(p).is_some_and(|f| done.contains(&f.change));
        // (Nothing should wait: it doesn't begin then, and what comes meanwhile is refused.)
        let mut old: Vec<(usize, usize)> = Vec::new();
        for (n, t) in self.agent_talks().iter().enumerate() {
            old.extend((0..t.items.len()).filter(|&k| self.agent_card_files(t, k).is_some_and(|f| f.iter().any(|p| hit(p)))).map(|k| (n, k)));
        }
        let a = &mut self.agent;
        for (n, k) in old {
            let items = if n == a.active { &mut a.items } else { &mut a.sessions[n].items };
            match &mut items[k] {
                Item::Edit(e) => {
                    e.state = EditState::Rejected;
                    if let Some(r) = e.reply.take() {
                        let _ = r.send(Err(DISCARDING.into()));
                    }
                }
                Item::Ask(q) => {
                    q.reply = None;
                    q.answer = Some("No longer needed".into());
                }
                _ => {}
            }
        }
        a.due.retain_mut(|d| {
            if !hit(&d.path) {
                return true;
            }
            let now = std::fs::read_to_string(&d.path).ok();
            now.map(|raw| *d = Due::new(d.path.clone(), d.doc, raw)).is_some()
        });
        for watch in a.sessions.iter_mut().map(|s| &mut s.watch).chain([&mut a.watch]) {
            // (An assistant that was stopped may still write.)
            if let Some(w) = watch.as_mut().filter(|w| hit(&w.path)) {
                match std::fs::read_to_string(&w.path) {
                    Ok(raw) => (w.text, w.modified) = (raw, None),
                    Err(_) => *watch = None,
                }
            }
        }
        self.closed_discarded(&hit);
    }

    fn agent_watch_now(&mut self, ctx: &egui::Context) {
        // Git is changing the file, not the assistant.
        if self.agent.watch.as_ref().is_some_and(|w| self.discard_touches(&w.path)) {
            return;
        }
        let Some(w) = self.agent.watch.as_mut() else { return };
        w.checked = Instant::now();
        let modified = std::fs::metadata(&w.path).and_then(|m| m.modified()).ok();
        if modified == w.modified {
            return;
        }
        w.modified = modified;
        let Ok(raw) = std::fs::read_to_string(&w.path) else { return };
        let now = plain(&raw).into_owned();
        let before = std::mem::replace(&mut w.text, raw.clone());
        let (path, id, trusted) = (w.path.clone(), w.doc, w.trusted);
        let open = self.agent_doc(id).map(|d| d.0.to_string());
        if let Some(d) = self.agent.due_at(&path).filter(|d| d.last != raw) {
            d.last = raw;
            d.tried = false;
        }
        // (A change of nothing but line endings is decided later: see `Due`.)
        if now == plain(&before) || open.as_ref() == Some(&now) {
            return;
        }
        // Its version may lack what the document has besides, saved or not.
        let drops = self.agent_drops(id, &now);
        let mut say = self.agent_held_back(id);
        // Until it's in the document, the document shows as unsaved.
        self.agent_on_disk(id, &path, &now);
        if (self.agent.settings.auto_edits || trusted) && open.is_none() && drops {
            self.agent.items.push(Item::Error(say));
        } else if self.agent.settings.auto_edits || trusted {
            let Some(text) = &open else {
                self.agent.items.push(Item::Error(format!(
                    "The document this change was made for has been closed, so nothing was changed.\nThe assistant's version is in the file on disk:\n{}",
                    path.display()
                )));
                return;
            };
            if !drops {
                let _ = self.agent_change(ctx, id, &[text], &now, false);
                return;
            }
            if self.agent_doc(id).and_then(|d| d.1).is_some_and(|p| agent::same_file(p, &path)) {
                say += &format!(" The file has the assistant's version {}.", self.agent_until_saved(id));
            }
            self.agent.items.push(Item::Error(format!("{say} {ACCEPT_REPLACES}")));
        }
        // (Its document closed: Reject can still put the file back.)
        let base = open.unwrap_or_else(|| plain(&before).into_owned());
        let lines = agent::diff(&base, &now);
        // What Reject puts back doesn't have line endings from a step before.
        let before = self.agent.due_at(&path).map_or_else(|| before.clone(), |d| d.with_endings(&before));
        self.agent.aim.edits.insert(self.agent.items.len(), Made { doc: id, base, drops, passage: false, saved_since: false, failed: false });
        self.agent.items.push(Item::Edit(Edit { lines, text: now, state: EditState::Waiting, reply: None, disk_before: Some((path, before)) }));
        self.write_drafts();
    }

    /// Looks at the files of all sessions' agents now, without waiting for the
    /// next check. For when leaving has to know what they changed.
    pub(crate) fn agent_notice(&mut self, ctx: &egui::Context) {
        let shown = self.agent.active;
        for k in (0..self.agent.sessions.len()).filter(|&k| k != shown).chain([shown]) {
            // (The shown session's slot is empty.)
            if k != shown && self.agent.sessions[k].watch.is_none() {
                continue;
            }
            self.agent.switch_to(k);
            if let Some(w) = self.agent.watch.as_mut() {
                w.modified = None; // two writes can have the same time
            }
            self.agent_watch_now(ctx);
            self.agent.switch_to(shown);
        }
    }

    /// Whether an assistant's change to the file of tab `i` still waits for an
    /// answer, and the file hasn't been saved over since.
    pub(crate) fn agent_undecided(&self, i: usize) -> bool {
        self.agent_file(i).is_some_and(|p| self.agent_change_waits(p))
    }

    /// The same for a file, whether it's open or not.
    pub(crate) fn agent_change_waits(&self, path: &Path) -> bool {
        self.agent_waiting(path).next().is_some()
    }

    /// Whether this file hasn't had its last look yet: an agent is at work on
    /// it, or was lost in the middle of its turn.
    pub(crate) fn agent_watches(&self, path: &Path) -> bool {
        let a = &self.agent;
        a.sessions.iter().map(|s| &s.watch).chain([&a.watch]).flatten().any(|w| agent::same_file(&w.path, path))
    }

    /// Whether an assistant is at work on the file of tab `i`, and may write it.
    pub(crate) fn agent_at_file(&self, i: usize) -> bool {
        self.agent_file(i).is_some_and(|p| self.agent_works_on(p))
    }

    /// The same for a file, whether it's open or not. An agent that was
    /// stopped can still write it, until the end of its turn is heard.
    pub(crate) fn agent_works_on(&self, path: &Path) -> bool {
        let a = &self.agent;
        let shown = (&a.conn, a.connected, &a.status, &a.watch);
        let there = |conn: &Option<agent::Conn>, connected, status: &str| conn.is_some() && (connected || status.starts_with("Starting"));
        a.sessions
            .iter()
            .map(|s| (&s.conn, s.connected, &s.status, &s.watch))
            .chain([shown])
            .any(|(conn, connected, status, watch)| there(conn, connected, status) && watch.as_ref().is_some_and(|w| agent::same_file(&w.path, path)))
    }

    /// Whether `text` is an assistant's version of this file that still waits.
    pub(crate) fn agent_version(&self, path: &Path, text: &str) -> bool {
        self.agent_waiting(path).any(|e| *plain(&e.text) == *text)
    }

    /// The text this file had before the first change to it that still waits.
    pub(crate) fn agent_text_before(&self, path: &Path) -> Option<String> {
        self.agent_waiting(path).find_map(|e| Some(plain(&e.disk_before.as_ref()?.1).into_owned()))
    }

    fn agent_waiting<'a>(&'a self, path: &'a Path) -> impl Iterator<Item = &'a Edit> {
        let a = &self.agent;
        let all = a.sessions.iter().map(|s| (&s.items, &s.aim)).chain([(&a.items, &a.aim)]);
        all.flat_map(|(items, aim)| items.iter().enumerate().map(move |(k, i)| (k, i, aim))).filter_map(move |(k, i, aim)| match i {
            Item::Edit(e) if waits_at(k, e, aim, path) => Some(e),
            _ => None,
        })
    }

    /// Whether an agent's turn is about document `id`, and may change its file.
    pub(crate) fn agent_turn_is_for(&self, id: u64) -> bool {
        self.agent.sessions.iter().map(|s| &s.watch).chain([&self.agent.watch]).flatten().any(|w| w.doc == id)
    }

    /// The file of tab `i`.
    pub(crate) fn agent_file(&self, i: usize) -> Option<&Path> {
        if i == self.active { self.path.as_deref() } else { self.docs.get(i)?.path.as_deref() }
    }

    /// Whether Auto Save leaves the file of tab `i` alone for now: an agent is
    /// at work on it, and its change waits as a card. Saving would undo that
    /// change under the agent's hands. Only during its turn (a card nobody
    /// decides mustn't turn Auto Save off), only while the document has the
    /// text from before the change, and never when the person's words are at
    /// stake.
    pub(crate) fn agent_holds(&self, i: usize) -> bool {
        let (id, text) = if i == self.active { (self.draft_id, &self.text) } else { (self.docs[i].draft_id, &self.docs[i].text) };
        let Some(path) = self.agent_doc(id).and_then(|d| d.1) else { return false };
        let a = &self.agent;
        let shown = (&a.conn, a.connected, &a.status, &a.watch, &a.items, &a.aim);
        let mut held = false;
        for (conn, connected, status, watch, items, aim) in a.sessions.iter().map(|s| (&s.conn, s.connected, &s.status, &s.watch, &s.items, &s.aim)).chain([shown]) {
            // The watch goes when the turn ends.
            let at_work = at_work(conn, connected, status) && watch.as_ref().is_some_and(|w| w.doc == id && agent::same_file(&w.path, path));
            for (k, m) in aim.edits.iter().filter(|(_, m)| m.doc == id && !m.saved_since) {
                let Some(Item::Edit(Edit { state: EditState::Waiting, disk_before: Some((_, before)), .. })) = items.get(*k) else { continue };
                if m.drops {
                    return false;
                }
                // (`before`: an earlier change was accepted.)
                held |= at_work && (m.base == *text || plain(before) == *text);
            }
        }
        held
    }

    /// The label of change `k`'s Accept button, and what to say above it.
    fn agent_accept_label(&self, k: usize) -> (&'static str, Option<&'static str>) {
        if self.agent.aim.edits.get(&k).is_some_and(|m| m.drops) {
            ("Accept and Replace", Some("The document has changes (unsaved, or saved while the assistant worked) that the assistant's version may not have. Accepting replaces them; you can undo that until you leave the document's tab."))
        } else {
            ("Accept", None)
        }
    }

    fn agent_edit_decide(&mut self, ctx: &egui::Context, k: usize, accept: bool) {
        let Some(Item::Edit(e)) = self.agent.items.get_mut(k) else { return };
        if e.state != EditState::Waiting {
            return;
        }
        let (proposed, disk) = (e.text.clone(), e.disk_before.clone());
        // (It no longer counts once that's done.)
        if let Some((path, _)) = disk.as_ref().filter(|d| self.discard_touches(&d.0)) {
            self.agent_refused(path);
            return;
        }
        let made = self.agent.aim.edits.get(&k).cloned().unwrap_or_default();
        let saved_since = made.saved_since;
        // Accept: only in the document it was made for. If that can't be
        // done, the change isn't accepted and can still be rejected.
        if accept {
            let Made { doc: id, base, passage, .. } = made;
            let before = disk.as_ref().map(|d| plain(&d.1));
            let mut from = vec![base.as_str()];
            from.extend(before.as_deref());
            if let Err(why) = self.agent_change(ctx, id, &from, &proposed, passage) {
                let next = if disk.is_some() && !saved_since { "Choose Reject to put the file back as it was." } else { "Choose Reject to dismiss it." };
                self.agent.items.push(Item::Error(format!("{why} {next}")));
                return;
            }
            if let Some((path, _)) = &disk {
                let now = std::fs::read_to_string(path).unwrap_or_else(|_| proposed.clone());
                self.agent_on_disk(id, path, &now);
            }
        }
        // Reject: put the file back as it was. Until that works, the change
        // isn't rejected and can be decided again.
        let mut put_back = disk.filter(|_| !accept);
        // The file has something newer (or had, if it was saved since): that
        // isn't overwritten.
        if let Some((path, before)) = put_back.clone() {
            let (now, before) = (std::fs::read_to_string(&path).ok().map(|t| plain(&t).into_owned()), plain(&before));
            let newer = self.agent.items[k + 1..].iter().any(|i| matches!(i, Item::Edit(e) if e.state == EditState::Waiting && e.disk_before.as_ref().is_some_and(|d| d.0 == path)));
            if newer && !saved_since && now.as_deref() != Some(&*before) {
                self.agent.items.push(Item::Error("The assistant changed the file again after this change. Reject the newer change first.".into()));
                return;
            }
            if saved_since || now.as_ref().is_some_and(|now| *now != proposed && *now != *before) {
                // (Nothing to say when it has the document's own text.)
                if now.as_deref() != self.agent_doc(made.doc).map(|d| d.0) {
                    self.agent.items.push(Item::Error(format!("The file has been changed since, so it was left as it is:\n{}", path.display())));
                }
                put_back = None;
            }
        }
        if let Some((path, before)) = put_back {
            let put_back = crate::safe_write::write(&path, &before);
            let on_disk = if put_back.is_ok() { before.clone() } else { std::fs::read_to_string(&path).unwrap_or(proposed) };
            self.agent_file_has(&path, &on_disk);
            if let Err(err) = put_back {
                if let Some(m) = self.agent.aim.edits.get_mut(&k) {
                    m.failed = true;
                }
                // Said here, so Auto Save doesn't try and say it again.
                for i in 0..self.docs.len() {
                    let p = if i == self.active { &self.path } else { &self.docs[i].path };
                    if p.as_ref().is_some_and(|p| agent::same_file(p, &path)) {
                        self.save_failed(i, &err);
                    }
                }
                self.agent.items.push(Item::Error(format!(
                    "Couldn't put the file back as it was, so the change isn't rejected yet:\n{}\n{err}\nYou can choose Reject again, or Accept to keep the change.",
                    path.display()
                )));
                return;
            }
            if let Some(d) = self.agent.due_at(&path) {
                (d.start, d.last) = (before.clone(), before.clone());
            }
            if let Some(w) = self.agent.watch.as_mut().filter(|w| agent::same_file(&w.path, &path)) {
                w.text = before;
                w.modified = std::fs::metadata(&path).and_then(|m| m.modified()).ok();
            }
        }
        let Some(Item::Edit(e)) = self.agent.items.get_mut(k) else { return };
        e.state = if accept { EditState::Accepted } else { EditState::Rejected };
        if let Some(r) = e.reply.take() {
            let _ = r.send(if accept { Ok(()) } else { Err(REJECTED.into()) });
        }
        self.agent_settle(true);
    }

    /// Notes that document `id`'s file has `text`, if `path` is its file.
    fn agent_on_disk(&mut self, id: u64, path: &Path, text: &str) {
        let Some(i) = self.agent_tab(id) else { return };
        let text = plain(text);
        if self.agent_doc(id).and_then(|d| d.1).is_some_and(|p| agent::same_file(p, path)) {
            if i == self.active {
                self.saved_text = text.to_string();
            } else {
                self.docs[i].saved_text = text.to_string();
            }
        }
    }

    /// Notes what a file has on disk now, so that the open document (in front
    /// or in another tab) shows whether it has unsaved changes.
    fn agent_file_has(&mut self, path: &Path, text: &str) {
        let text = plain(text).into_owned();
        if self.path.as_ref().is_some_and(|p| agent::same_file(p, path)) {
            self.saved_text = text.clone();
        }
        for (i, d) in self.docs.iter_mut().enumerate() {
            if i != self.active && d.path.as_ref().is_some_and(|p| agent::same_file(p, path)) {
                d.saved_text = text.clone();
            }
        }
    }

    fn agent_ask_decide(&mut self, k: usize, choice: &Choice) {
        let Some(Item::Ask(a)) = self.agent.items.get_mut(k) else { return };
        let Some(reply) = a.reply.take() else { return };
        a.answer = Some(choice.name.clone());
        let allow = choice.kind.starts_with("allow");
        if let (true, Some(w)) = (a.edit, self.agent.watch.as_mut()) {
            w.trusted = allow;
        }
        match reply {
            Reply::Agent(tx) => {
                let _ = tx.send(Some(choice.id.clone()));
            }
            Reply::Action { what, arg, reply } => {
                if allow {
                    self.agent_act_later(what, arg, reply);
                } else {
                    let _ = reply.send(Err("The person didn't allow it.".into()));
                }
            }
        }
    }

    /// The turn ends as it should, after a last look at the file.
    #[cfg(test)]
    pub(crate) fn turn_done(&mut self, ctx: &egui::Context) {
        self.agent_notice(ctx);
        self.agent_event(ctx, Ev::Done("end_turn".into()));
    }

    #[cfg(test)]
    pub(crate) fn turn_stopped(&mut self) {
        self.agent_stop();
    }

    /// Draws the panel (when it's open).
    pub(crate) fn agent_panel_ui(&mut self, ui: &mut egui::Ui) {
        let p = self.pal();
        let ctx = ui.ctx().clone();
        self.agent_connect(&ctx);
        let mut decide_edit: Option<(usize, bool)> = None;
        let mut decide_ask: Option<(usize, Choice)> = None;
        let mut send = false;
        let mut stop = false;
        let mut reconnect = false;
        let mut save = false;
        ui.add_space(10.0);
        // ---- header: title, agent menu, settings button
        ui.horizontal(|ui| {
            ui.add_space(4.0);
            ui.label(RichText::new("Assistant").font(FontId::new(13.0, egui::FontFamily::Name("bold".into()))).color(p.heading));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let gear = ui.add(egui::Button::new(RichText::new("⚙").size(14.0)).frame(false)).on_hover_text("Assistant settings");
                if gear.clicked() {
                    self.agent.show_settings = !self.agent.show_settings;
                }
                let names: Vec<String> = self.agent.settings.agents.iter().map(|a| a.name.clone()).collect();
                let now = self.agent.lost.is_none().then_some(self.agent.settings.selected);
                let mut sel = now;
                let shown = now.map_or("Choose…", |k| names.get(k).map_or("", String::as_str));
                egui::ComboBox::from_id_salt("agent-pick").selected_text(shown).width(150.0).show_ui(ui, |ui| {
                    for (k, n) in names.iter().enumerate() {
                        ui.selectable_value(&mut sel, Some(k), n);
                    }
                });
                if let Some(k) = sel.filter(|_| sel != now && !self.agent.busy) {
                    self.agent.choose(k);
                    self.agent.save_sessions();
                    save = true;
                }
            });
        });
        // ---- sessions: pick one, start a new one, delete this one
        let mut pick_session: Option<usize> = None;
        let mut new_session = false;
        let mut rename_done: Option<bool> = None; // Some(keep the new name?)
        if let Some(name) = self.agent.renaming.as_mut() {
            ui.horizontal(|ui| {
                ui.add_space(4.0);
                let id = egui::Id::new("agent-session-name");
                let w = (ui.available_width() - 148.0).max(60.0);
                let r = egui::Frame::new()
                    .fill(if p.dark { p.code_bg } else { Color32::WHITE })
                    .stroke(Stroke::new(1.0, Color32::from_rgb(0x2f, 0x7d, 0xd1)))
                    .corner_radius(CornerRadius::same(5))
                    .inner_margin(egui::Margin::symmetric(6, 3))
                    .show(ui, |ui| {
                        ui.add(egui::TextEdit::singleline(name).id(id).frame(egui::Frame::NONE).hint_text("Session name").desired_width(w))
                    })
                    .inner;
                // Like Typora's inline rename (bindRename): the box opens
                // focused with the name selected.
                if std::mem::take(&mut self.agent.rename_fresh) {
                    r.request_focus();
                    let mut st = egui::text_edit::TextEditState::load(ui.ctx(), id).unwrap_or_default();
                    let n = name.chars().count();
                    st.cursor.set_char_range(Some(egui::text::CCursorRange::two(egui::text::CCursor::new(0), egui::text::CCursor::new(n))));
                    st.store(ui.ctx(), id);
                }
                let save = ui.add(primary("Save", &p).min_size(Vec2::new(54.0, 22.0))).clicked();
                let cancel = ui.add(secondary("Cancel", &p).min_size(Vec2::new(60.0, 22.0))).clicked();
                // Escape (or Cancel) keeps the old name; Enter, Save or
                // clicking elsewhere keeps the new one.
                if cancel || ui.input(|i| i.key_pressed(Key::Escape)) {
                    rename_done = Some(false);
                } else if save || r.lost_focus() {
                    rename_done = Some(true);
                }
            });
        } else {
        ui.horizontal(|ui| {
            ui.add_space(4.0);
            let list = self.agent.session_list();
            let shown = self.agent.active;
            egui::ComboBox::from_id_salt("agent-session")
                .selected_text(RichText::new(&self.agent.name).size(12.0))
                .truncate()
                .width((ui.available_width() - 196.0).max(60.0))
                .show_ui(ui, |ui| {
                    for (k, (name, agent_name, busy)) in list.iter().enumerate() {
                        let label = format!("{}{name} · {agent_name}", if *busy { "● " } else { "" });
                        if ui.selectable_label(k == shown, label).clicked() {
                            pick_session = Some(k);
                        }
                    }
                });
            if ui.add(secondary("Rename", &p).min_size(Vec2::new(60.0, 22.0))).on_hover_text("Name this session").clicked() {
                self.agent.start_rename();
            }
            if ui.add(secondary("New", &p).min_size(Vec2::new(46.0, 22.0))).on_hover_text("Start a new session").clicked() {
                new_session = true;
            }
            if ui.add(secondary("Delete", &p).min_size(Vec2::new(54.0, 22.0))).on_hover_text("Delete this session").clicked() {
                if self.agent.items.is_empty() {
                    self.agent_delete_session(&ctx);
                } else {
                    self.agent.delete_found = false;
                    self.agent.confirm_delete = true;
                }
            }
        });
        }
        if let Some(keep) = rename_done {
            if let Some(name) = self.agent.renaming.take() {
                if keep {
                    self.agent.rename_session(&name);
                    self.agent.save_sessions();
                }
            }
        }
        if let Some(k) = pick_session {
            self.agent.switch_to(k);
            self.agent.save_sessions();
        }
        if new_session {
            self.agent.new_session();
            self.agent.save_sessions();
        }
        // ---- connection status
        ui.horizontal_wrapped(|ui| {
            ui.add_space(4.0);
            let dot = if self.agent.connected { Color32::from_rgb(0x3f, 0xb9, 0x50) } else { Color32::from_gray(160) };
            let (r, _) = ui.allocate_exact_size(Vec2::splat(10.0), egui::Sense::hover());
            ui.painter().circle_filled(r.center(), 4.0, dot);
            ui.label(RichText::new(&self.agent.status).size(11.5).color(p.muted));
        });
        let choose = self.agent.lost.as_ref().map(|l| {
            let name = l.name();
            let was = if name.is_empty() { String::new() } else { format!(" This conversation was with {name}.") };
            format!("Choose an assistant at the top of this panel. Nothing is sent before that.{was}")
        });
        for text in [&self.agent.settings.trouble, &self.agent.sessions_trouble].into_iter().filter(|t| !t.is_empty()).chain(&choose) {
            ui.label(RichText::new(text).size(11.0).color(Color32::from_rgb(0xc2, 0x5b, 0x12)));
        }
        // Ollama installed but not running: offer to start it.
        let cur = &self.agent.settings.agents[self.agent.settings.selected];
        if cur.kind == Kind::Local && !self.agent.connected && cur.name.to_lowercase().contains("ollama") && self.agent.status.contains("isn't running") {
            if let Some(prog) = agent::find_program("ollama") {
                ui.horizontal(|ui| {
                    ui.add_space(18.0);
                    if ui.add(secondary("Start Ollama", &p)).clicked() {
                        let _ = agent::quiet(&prog)
                            .arg("serve")
                            .env("PATH", agent::shell_path())
                            .stdin(std::process::Stdio::null())
                            .stdout(std::process::Stdio::null())
                            .stderr(std::process::Stdio::null())
                            .spawn();
                        self.agent.status = "Starting Ollama…".into();
                        self.agent.retry_at = Some(Instant::now() + Duration::from_millis(2500));
                    }
                });
            }
        }
        if self.agent.retry_at.is_some_and(|t| Instant::now() >= t) && !self.agent.busy {
            self.agent.retry_at = None;
            reconnect = true;
        } else if self.agent.retry_at.is_some() {
            ctx.request_repaint_after(Duration::from_millis(300));
        }
        // ---- local model picker
        let sel = self.agent.settings.selected;
        if self.agent.settings.agents[sel].kind == Kind::Local && !self.agent.models.is_empty() {
            ui.horizontal(|ui| {
                ui.add_space(4.0);
                ui.label(RichText::new("Model").size(12.0).color(p.muted));
                let mut m = self.agent.settings.agents[sel].model.clone();
                egui::ComboBox::from_id_salt("agent-model").selected_text(&m).width(200.0).show_ui(ui, |ui| {
                    for name in &self.agent.models {
                        ui.selectable_value(&mut m, name.clone(), name);
                    }
                });
                if m != self.agent.settings.agents[sel].model {
                    self.agent.settings.agents[sel].model = m.clone();
                    if let Some(c) = &self.agent.conn {
                        let _ = c.tx.send(agent::Cmd::Model(m));
                    }
                    save = true;
                }
            });
        }
        // ---- settings
        if self.agent.show_settings {
            egui::Frame::new().fill(p.sidebar).corner_radius(CornerRadius::same(6)).inner_margin(10.0).outer_margin(egui::Margin::symmetric(4, 6)).show(ui, |ui| {
                ui.set_width(ui.available_width());
                let mut edits = self.agent.settings.auto_edits;
                if switch(ui, &mut edits, "Auto-accept document edits", &p).changed() {
                    self.agent.settings.auto_edits = edits;
                    save = true;
                }
                ui.label(RichText::new("Changes go straight into the document; ⌘Z undoes them. Off: each change waits for Accept or Reject.").size(11.0).color(p.muted));
                ui.add_space(6.0);
                let mut cmds = self.agent.settings.auto_commands;
                if switch(ui, &mut cmds, "Auto-accept commands", &p).changed() {
                    if cmds {
                        self.agent.confirm_commands = true;
                    } else {
                        self.agent.settings.auto_commands = false;
                        save = true;
                    }
                }
                if self.agent.settings.auto_commands {
                    ui.label(RichText::new("On: the agent can run commands and change files on your Mac without asking.").size(11.0).color(Color32::from_rgb(0xc2, 0x5b, 0x12)));
                } else {
                    ui.label(RichText::new("Off: the agent asks before it runs a command or does anything besides editing.").size(11.0).color(p.muted));
                }
                ui.add_space(8.0);
                let def = self.agent.settings.agents[sel].clone();
                let (label, current) = match def.kind {
                    Kind::Acp => ("Command that starts it", std::iter::once(def.command.clone()).chain(def.args.iter().cloned()).collect::<Vec<_>>().join(" ")),
                    Kind::Local => ("Server address", def.url.clone()),
                };
                ui.label(RichText::new(format!("{} — {label}", def.name)).size(11.5).color(p.text));
                let mut line = match &self.agent.edit_line {
                    Some((k, l)) if *k == sel => l.clone(),
                    _ => current.clone(),
                };
                let r = ui.add(egui::TextEdit::singleline(&mut line).desired_width(f32::INFINITY).font(egui::TextStyle::Monospace));
                if r.changed() {
                    self.agent.edit_line = Some((sel, line.clone()));
                }
                if r.changed() {
                    self.agent.address_no = None;
                }
                let entered = (r.lost_focus() || ui.input(|i| i.key_pressed(Key::Enter))) && line.trim() != current;
                if entered && def.kind == Kind::Local {
                    if self.agent.set_address(sel, &line) {
                        reconnect = true;
                        save = true;
                    }
                } else if entered && !line.trim().is_empty() {
                    let a = &mut self.agent.settings.agents[sel];
                    let mut parts = line.split_whitespace().map(String::from);
                    a.command = parts.next().unwrap_or_default();
                    a.args = parts.collect();
                    self.agent.edit_line = None;
                    reconnect = true;
                    save = true;
                }
                ui.horizontal(|ui| {
                    if ui.small_button("Reconnect").clicked() {
                        reconnect = true;
                    }
                    if let Some(url) = agent::default_url(&def.name).filter(|_| def.kind == Kind::Local) {
                        let there = def.url == url && self.agent.edit_line.as_ref().is_none_or(|(k, _)| *k != sel);
                        if ui.add_enabled(!there, egui::Button::new("Use default").small()).on_hover_text(&url).clicked() && self.agent.set_address(sel, &url) {
                            reconnect = true;
                            save = true;
                        }
                    }
                });
                // (Below the buttons, so they don't move away from a click.)
                let orange = Color32::from_rgb(0xc2, 0x5b, 0x12);
                if let Some((_, why)) = self.agent.address_no.as_ref().filter(|(k, _)| *k == sel) {
                    ui.label(RichText::new(why).size(11.0).color(orange));
                } else if def.kind == Kind::Local && agent::on_another_computer(&def.url) {
                    ui.label(RichText::new("This address is on another computer. What you send, your document too, goes there without encryption.").size(11.0).color(orange));
                }
            });
        }
        ui.add_space(4.0);
        ui.painter().hline(ui.max_rect().x_range(), ui.cursor().top(), Stroke::new(1.0, p.border));
        ui.add_space(2.0);

        // ---- bottom: the message box, what to send, Send / Stop
        egui::Panel::bottom("agent-compose").frame(egui::Frame::new()).show_separator_line(false).show_inside(ui, |ui| {
            ui.add_space(4.0);
            let id = egui::Id::new("agent-input");
            // Enter sends; Shift-Enter starts a new line.
            if ui.memory(|m| m.has_focus(id)) && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Enter)) {
                send = true;
            }
            egui::Frame::new()
                .fill(if p.dark { p.code_bg } else { Color32::WHITE })
                .stroke(Stroke::new(1.0, p.border))
                .corner_radius(CornerRadius::same(8))
                .inner_margin(egui::Margin::symmetric(8, 6))
                .outer_margin(egui::Margin::symmetric(4, 0))
                .show(ui, |ui| {
                    ui.add(
                        egui::TextEdit::multiline(&mut self.agent.input)
                            .id(id)
                            .frame(egui::Frame::NONE)
                            .hint_text(if self.agent.lost.is_some() { "Choose an assistant first".into() } else { format!("Message {}…", self.agent.settings.agents[sel].name) })
                            .desired_rows(3)
                            .desired_width(f32::INFINITY),
                    );
                });
            ui.add_space(6.0);
            // What to send on the left (wrapping onto a second line when the
            // panel is narrow), the Send / Stop button kept clear on the right.
            ui.horizontal_top(|ui| {
                ui.add_space(4.0);
                let button_w = 72.0;
                let left_w = (ui.available_width() - button_w - 8.0).max(60.0);
                ui.allocate_ui_with_layout(Vec2::new(left_w, 0.0), Layout::left_to_right(Align::Center).with_main_wrap(true), |ui| {
                    ui.set_max_width(left_w);
                    let scope = &mut self.agent.settings.scope;
                    let before = *scope;
                    ui.label(RichText::new("Send").size(11.5).color(p.muted));
                    ui.selectable_value(scope, Scope::Selection, RichText::new("Selection").size(11.5));
                    ui.selectable_value(scope, Scope::Section, RichText::new("Section").size(11.5));
                    ui.selectable_value(scope, Scope::Document, RichText::new("Document").size(11.5));
                    if *scope != before {
                        save = true;
                    }
                });
                ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
                    ui.add_space(4.0);
                    if self.agent.busy {
                        if ui.add(secondary("Stop", &p)).clicked() {
                            stop = true;
                        }
                    } else if ui.add_enabled(!self.agent.input.trim().is_empty() && self.agent.lost.is_none(), primary("Send", &p)).clicked() {
                        send = true;
                    }
                });
            });
            ui.add_space(10.0);
        });

        egui::ScrollArea::vertical().id_salt("agent-chat").stick_to_bottom(true).auto_shrink([false, false]).show(ui, |ui| {
            ui.set_width(ui.available_width() - 6.0);
            if self.agent.items.is_empty() {
                ui.add_space(20.0);
                ui.vertical_centered(|ui| {
                    ui.label(RichText::new("Ask the agent about this document,\nor to change it.").color(p.muted).size(12.5));
                });
            }
            for (k, item) in self.agent.items.iter().enumerate() {
                ui.add_space(6.0);
                match item {
                    Item::User(t) => {
                        ui.with_layout(Layout::top_down(Align::Max), |ui| {
                            egui::Frame::new().fill(p.selected).corner_radius(CornerRadius::same(8)).inner_margin(egui::Margin::symmetric(10, 7)).show(ui, |ui| {
                                ui.set_max_width(ui.available_width() * 0.85);
                                ui.label(RichText::new(t).color(p.text));
                            });
                        });
                    }
                    Item::Agent(t) => {
                        ui.add(egui::Label::new(RichText::new(t.trim_end()).color(p.text)).wrap());
                    }
                    Item::Thought(t) => {
                        // Folded away: open it to read the agent's thinking.
                        egui::CollapsingHeader::new(RichText::new("Thinking").size(11.5).color(p.faint)).id_salt(("thought", k)).default_open(false).show(ui, |ui| {
                            ui.add(egui::Label::new(RichText::new(t.trim()).italics().size(11.5).color(p.muted)).wrap());
                        });
                    }
                    Item::Step { title, status, .. } => {
                        let (mark, c) = match status.as_str() {
                            "completed" => ("✓", Color32::from_rgb(0x3f, 0xb9, 0x50)),
                            "failed" => ("×", Color32::from_rgb(0xd0, 0x4a, 0x3a)),
                            _ => ("•", p.muted),
                        };
                        ui.horizontal_wrapped(|ui| {
                            ui.label(RichText::new(mark).color(c).size(12.0));
                            ui.label(RichText::new(title).size(12.0).color(p.muted));
                        });
                    }
                    Item::Plan(entries) => {
                        egui::Frame::new().stroke(Stroke::new(1.0, p.border)).corner_radius(CornerRadius::same(6)).inner_margin(8.0).show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.label(RichText::new("Plan").size(11.5).strong().color(p.muted));
                            for (step, st) in entries {
                                let mark = match st.as_str() {
                                    "completed" => "✓",
                                    "in_progress" => "→",
                                    _ => "•",
                                };
                                ui.label(RichText::new(format!("{mark} {step}")).size(12.0).color(p.text));
                            }
                        });
                    }
                    Item::Note(t) => {
                        ui.label(RichText::new(t).size(11.5).color(p.faint));
                    }
                    Item::Error(t) => {
                        ui.add(egui::Label::new(RichText::new(t).size(12.0).color(Color32::from_rgb(0xd0, 0x4a, 0x3a))).wrap());
                    }
                    Item::Edit(e) => {
                        card(ui, &p, |ui| {
                            let head = match e.state {
                                EditState::Waiting => "Proposed change to the document",
                                EditState::Accepted => "Change accepted",
                                EditState::Rejected => "Change rejected",
                            };
                            ui.label(RichText::new(head).size(12.0).strong().color(p.heading));
                            diff_view(ui, &e.lines, &p);
                            if e.state == EditState::Waiting {
                                let (accept, warning) = self.agent_accept_label(k);
                                if let Some(w) = warning {
                                    ui.add(egui::Label::new(RichText::new(w).size(12.0).color(p.text)).wrap());
                                }
                                ui.horizontal(|ui| {
                                    if ui.add(primary(accept, &p)).clicked() {
                                        decide_edit = Some((k, true));
                                    }
                                    if ui.add(secondary("Reject", &p)).clicked() {
                                        decide_edit = Some((k, false));
                                    }
                                });
                            }
                        });
                    }
                    Item::Ask(a) => {
                        card(ui, &p, |ui| {
                            let head = if a.edit { "The agent wants to edit" } else { "The agent wants to" };
                            ui.label(RichText::new(head).size(11.5).color(p.muted));
                            ui.add(egui::Label::new(RichText::new(&a.title).size(12.5).color(p.heading)).wrap());
                            if let Some(lines) = &a.diff {
                                diff_view(ui, lines, &p);
                            }
                            match &a.answer {
                                Some(ans) => {
                                    ui.label(RichText::new(format!("→ {ans}")).size(11.5).color(p.muted));
                                }
                                None => {
                                    ui.horizontal_wrapped(|ui| {
                                        for c in &a.choices {
                                            let label = if a.edit && c.kind == "allow_once" {
                                                "Accept".to_string()
                                            } else if a.edit && c.kind == "reject_once" {
                                                "Reject".to_string()
                                            } else {
                                                c.name.clone()
                                            };
                                            let b = if c.kind == "allow_once" { primary(&label, &p) } else { secondary(&label, &p) };
                                            if ui.add(b).clicked() {
                                                decide_ask = Some((k, c.clone()));
                                            }
                                        }
                                    });
                                }
                            }
                        });
                    }
                }
            }
            if self.agent.busy {
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(RichText::new("Working…").size(11.5).color(p.muted));
                });
            }
            ui.add_space(8.0);
        });

        // ---- act on what was clicked
        if let Some((k, accept)) = decide_edit {
            self.agent_edit_decide(&ctx, k, accept);
        }
        if let Some((k, c)) = decide_ask {
            self.agent_ask_decide(k, &c);
        }
        if stop {
            self.agent_stop();
        }
        if send {
            self.agent_send(&ctx);
        }
        if reconnect && !self.agent.busy {
            self.agent.conn = None;
            self.agent_connect(&ctx);
        }
        if save {
            self.agent.settings.save();
        }
        self.agent_confirm_window(&ctx);
        self.agent_confirm_delete(&ctx);
    }

    /// "Delete this session?"
    fn agent_confirm_delete(&mut self, ctx: &egui::Context) {
        if !self.agent.confirm_delete {
            return;
        }
        let mut choice = None;
        egui::Window::new("Delete this session?")
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
            .show(ctx, |ui| {
                ui.set_max_width(320.0);
                ui.label(format!("“{}” and its conversation will be removed{}.", self.agent.name, if self.agent.busy { ", and its agent stopped" } else { "" }));
                let leaves = self.agent_delete_leaves();
                if !leaves.is_empty() {
                    ui.add_space(6.0);
                    ui.label(leaves);
                }
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if ui.button("Delete").clicked() {
                        choice = Some(true);
                    }
                    if ui.button("Cancel").clicked() {
                        choice = Some(false);
                    }
                });
            });
        if let Some(yes) = choice {
            self.agent.confirm_delete = false;
            if yes {
                self.agent_delete_session(ctx);
            }
        }
    }

    /// "Turn on auto-accept for commands?"
    fn agent_confirm_window(&mut self, ctx: &egui::Context) {
        if !self.agent.confirm_commands {
            return;
        }
        let mut choice = None;
        egui::Window::new("Auto-accept commands?")
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
            .show(ctx, |ui| {
                ui.set_max_width(340.0);
                ui.label("The agent will run commands and change files on your Mac without asking you first, including files outside this document.");
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if ui.button("Turn On").clicked() {
                        choice = Some(true);
                    }
                    if ui.button("Cancel").clicked() {
                        choice = Some(false);
                    }
                });
            });
        if let Some(on) = choice {
            self.agent.confirm_commands = false;
            self.agent.settings.auto_commands = on;
            self.agent.settings.save();
        }
    }
}

/// An on/off switch with its label.
fn switch(ui: &mut egui::Ui, on: &mut bool, label: &str, p: &crate::live::Palette) -> egui::Response {
    ui.horizontal(|ui| {
        let (r, mut resp) = ui.allocate_exact_size(Vec2::new(30.0, 17.0), egui::Sense::click());
        if resp.clicked() {
            *on = !*on;
            resp.mark_changed();
        }
        let t = ui.ctx().animate_bool(resp.id, *on);
        let track = if *on { Color32::from_rgb(0x2f, 0x7d, 0xd1) } else { Color32::from_gray(if p.dark { 90 } else { 190 }) };
        ui.painter().rect_filled(r, CornerRadius::same(9), track);
        let x = egui::lerp(r.left() + 8.5..=r.right() - 8.5, t);
        ui.painter().circle_filled(egui::pos2(x, r.center().y), 6.5, Color32::WHITE);
        let text = ui.add(egui::Label::new(RichText::new(label).size(12.5).color(p.text)).sense(egui::Sense::click()));
        if text.clicked() {
            *on = !*on;
            resp.mark_changed();
        }
        resp
    })
    .inner
}

/// The button for the main choice (Accept, Allow, Send).
pub(crate) fn primary<'a>(label: &str, p: &crate::live::Palette) -> egui::Button<'a> {
    let _ = p;
    egui::Button::new(RichText::new(label).color(Color32::WHITE).size(12.5))
        .fill(Color32::from_rgb(0x2f, 0x7d, 0xd1))
        .corner_radius(CornerRadius::same(5))
        .min_size(Vec2::new(64.0, 24.0))
}

/// The button for the other choices (Reject, Stop).
pub(crate) fn secondary<'a>(label: &str, p: &crate::live::Palette) -> egui::Button<'a> {
    egui::Button::new(RichText::new(label).color(p.text).size(12.5))
        .fill(p.sidebar)
        .stroke(Stroke::new(1.0, p.border))
        .corner_radius(CornerRadius::same(5))
        .min_size(Vec2::new(64.0, 24.0))
}

fn card(ui: &mut egui::Ui, p: &crate::live::Palette, add: impl FnOnce(&mut egui::Ui)) {
    egui::Frame::new()
        .fill(if p.dark { p.code_bg } else { Color32::WHITE })
        .stroke(Stroke::new(1.0, p.border))
        .corner_radius(CornerRadius::same(6))
        .inner_margin(8.0)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui);
        });
}

/// A before-and-after: removed lines in red, added in green (at most 40 lines).
fn diff_view(ui: &mut egui::Ui, lines: &[DiffLine], p: &crate::live::Palette) {
    diff_view_max(ui, lines, p, 40);
}

/// [`diff_view`] showing at most `max` lines (File ▸ Compare with Last Commit
/// shows them all).
pub(crate) fn diff_view_max(ui: &mut egui::Ui, lines: &[DiffLine], p: &crate::live::Palette, max: usize) {
    let font = FontId::monospace(11.0);
    let (red, green) = if p.dark {
        (Color32::from_rgb(0x5a, 0x24, 0x24), Color32::from_rgb(0x1f, 0x45, 0x2a))
    } else {
        (Color32::from_rgb(0xff, 0xe4, 0xe0), Color32::from_rgb(0xdd, 0xf6, 0xe0))
    };
    let shown = lines.len().min(max);
    for d in &lines[..shown] {
        let (text, bg) = match d {
            DiffLine::Same(t) => (format!("  {t}"), Color32::TRANSPARENT),
            DiffLine::Removed(t) => (format!("− {t}"), red),
            DiffLine::Added(t) => (format!("+ {t}"), green),
            DiffLine::Gap(n) => (format!("  ⋯ {n} unchanged line{}", if *n == 1 { "" } else { "s" }), Color32::TRANSPARENT),
        };
        egui::Frame::new().fill(bg).inner_margin(egui::Margin::symmetric(4, 1)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.add(egui::Label::new(RichText::new(text).font(font.clone()).color(p.text)).wrap());
        });
    }
    if lines.len() > shown {
        ui.label(RichText::new(format!("…and {} more lines", lines.len() - shown)).size(11.0).color(p.muted));
    }
}

/// `text` with the document's folder taken off file paths (so they read as
/// "notes.md" or "sub/notes.md") and the home folder written as `~`.
fn tidy_paths(text: &str, folder: &std::path::Path, home: &str) -> String {
    let mut out = text.to_string();
    let mut prefixes: Vec<String> = Vec::new();
    for f in [Some(folder.to_path_buf()), folder.canonicalize().ok()].into_iter().flatten() {
        let s = f.to_string_lossy().trim_end_matches('/').to_string();
        if s.len() > 1 {
            prefixes.push(format!("{s}/"));
        }
    }
    prefixes.sort_by_key(|p| std::cmp::Reverse(p.len()));
    for p in prefixes {
        out = out.replace(&p, "");
    }
    if home.len() > 1 {
        out = out.replace(&format!("{}/", home.trim_end_matches('/')), "~/");
    }
    out
}

/// An assistant's reply made into a commit message: no code fences, labels
/// or surrounding quotes, and no thinking.
pub(crate) fn clean_commit_message(reply: &str) -> String {
    let mut t = reply.trim().to_string();
    if let (Some(a), Some(b)) = (t.find("<think>"), t.find("</think>")) {
        if a < b {
            t.replace_range(a..b + "</think>".len(), "");
        }
    }
    let lines: Vec<&str> = t.lines().filter(|l| !l.trim_start().starts_with("```") && !l.trim_start().starts_with("~~~")).collect();
    let mut t = lines.join("\n").trim().to_string();
    for label in ["Commit message:", "commit message:", "Message:"] {
        if let Some(rest) = t.strip_prefix(label) {
            t = rest.trim().to_string();
        }
    }
    let t = t.trim_matches(|c| c == '"' || c == '`' || c == '\'').trim().to_string();
    t
}

/// The heading section around char `at`: from its heading to the next heading
/// of the same or a higher level (or the whole document without headings).
fn section_around(text: &str, at: usize) -> (usize, usize) {
    let mut starts = Vec::new(); // (char index, level)
    let mut pos = 0;
    let mut fence = false;
    for line in text.split_inclusive('\n') {
        let t = line.trim_start();
        if t.starts_with("```") || t.starts_with("~~~") {
            fence = !fence;
        }
        if !fence {
            let level = t.chars().take_while(|&c| c == '#').count();
            if (1..=6).contains(&level) && t[level..].starts_with([' ', '\t', '\n']) {
                starts.push((pos, level));
            }
        }
        pos += line.chars().count();
    }
    let n = pos;
    let Some(&(start, level)) = starts.iter().rev().find(|s| s.0 <= at) else {
        return (0, starts.first().map_or(n, |s| s.0));
    };
    let end = starts.iter().find(|s| s.0 > start && s.1 <= level).map_or(n, |s| s.0);
    (start, end)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reject_that_cant_put_the_file_back_can_be_tried_again() {
        let dir = std::env::temp_dir().join(format!("markcraft-reject-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let ctx = egui::Context::default();
        // The document is in front, then in another tab.
        for in_front in [true, false] {
            let path = dir.join(format!("{in_front}.md"));
            // The agent changed the file; the document still shows the old text.
            std::fs::write(&path, "theirs\n").unwrap();
            let mut app = App::for_test();
            let doc = crate::Doc { text: "mine\n".into(), saved_text: "mine\n".into(), path: Some(path.clone()), cursor: 0, draft_id: 0 };
            if in_front {
                (app.text, app.saved_text, app.path) = (doc.text, doc.saved_text, doc.path);
            } else {
                app.docs.push(doc);
            }
            let unsaved = |app: &App| if in_front { app.dirty() } else { app.docs[1].dirty() };
            app.agent.items = vec![Item::Edit(Edit {
                lines: Vec::new(),
                text: "theirs\n".into(),
                state: EditState::Waiting,
                reply: None,
                disk_before: Some((path.clone(), "mine\n".into())),
            })];
            let waiting = |app: &App| matches!(&app.agent.items[0], Item::Edit(e) if e.state == EditState::Waiting);
            crate::lock_file(&path, true);
            app.agent_edit_decide(&ctx, 0, false);
            crate::lock_file(&path, false);
            assert!(waiting(&app), "not shown as rejected");
            assert!(matches!(app.agent.items.last(), Some(Item::Error(t)) if t.contains(&*path.to_string_lossy())));
            assert_eq!(std::fs::read_to_string(&path).unwrap(), "theirs\n");
            assert!(unsaved(&app), "the file doesn't have the document's text");
            // Tried again, it works.
            app.agent_edit_decide(&ctx, 0, false);
            assert!(matches!(&app.agent.items[0], Item::Edit(e) if e.state == EditState::Rejected));
            assert_eq!(std::fs::read_to_string(&path).unwrap(), "mine\n");
            assert!(!unsaved(&app));
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Two documents with files, A in front and B in the other tab, and the
    /// assistant asked about A. `acp`: an agent that writes A's file itself.
    fn asked_about_a(name: &str, acp: bool, auto: bool) -> (PathBuf, egui::Context, App) {
        // A folder of its own each time: on Windows the last one can't be cleared
        // while git, which MarkCraft runs in the background, is still in it.
        static CALLS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let call = CALLS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("markcraft-aim-{name}-{}-{call}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let doc = |f: &str, text: &str| {
            std::fs::write(dir.join(f), text).unwrap();
            crate::Doc { text: text.into(), saved_text: text.into(), path: Some(dir.join(f)), cursor: 0, draft_id: 0 }
        };
        let ctx = egui::Context::default();
        let mut app = App::for_test();
        app.docs = vec![doc("a.md", "a\n"), doc("b.md", "bee\n")];
        app.activate(0);
        app.auto_save = true;
        ask(&ctx, &mut app, acp, auto);
        (dir, ctx, app)
    }

    /// Asks an assistant that isn't there about the document in front: the
    /// tests answer for it.
    fn ask(ctx: &egui::Context, app: &mut App, acp: bool, auto: bool) {
        let s = &mut app.agent.settings;
        s.auto_edits = auto;
        s.selected = 0;
        s.agents[0].kind = if acp { Kind::Acp } else { Kind::Local };
        s.agents[0].command = "markcraft-no-such-agent".into();
        s.agents[0].url = "http://127.0.0.1:9".into();
        app.agent.busy = false;
        app.agent_say(ctx, "Improve this");
    }

    /// B comes to the front with a selection and something to undo.
    fn to_b(ctx: &egui::Context, app: &mut App) {
        app.switch_tab(ctx, 1);
        app.reset_editor_state(ctx);
        for id in app.editor_ids() {
            let mut st = egui::text_edit::TextEditState::load(ctx, id).unwrap();
            let r = egui::text::CCursorRange::one(egui::text::CCursor::new(2));
            st.cursor.set_char_range(Some(r));
            let mut u = st.undoer();
            u.add_undo(&(r, "be\n".into()));
            st.set_undoer(u);
            st.store(ctx, id);
        }
    }

    /// B is in front, untouched: text, file, cursor, undo.
    fn b_is_untouched(ctx: &egui::Context, app: &App, dir: &Path) {
        assert_eq!((app.text.as_str(), app.saved_text.as_str()), ("bee\n", "bee\n"));
        assert_eq!(std::fs::read_to_string(dir.join("b.md")).unwrap(), "bee\n");
        for id in app.editor_ids() {
            let st = egui::text_edit::TextEditState::load(ctx, id).unwrap();
            let r = st.cursor.char_range().unwrap();
            assert_eq!(r.primary.index.0, 2);
            assert_eq!(st.undoer().undo(&(r, "bee\n".into())).map(|s| s.1.as_str()), Some("be\n"));
        }
    }

    /// Auto Save over a few frames; how many errors it gave.
    fn auto_save(app: &mut App) -> usize {
        (0..5).map(|_| app.auto_save_now().len()).sum()
    }

    fn a_tab<'a>(app: &'a App, dir: &Path) -> &'a crate::Doc {
        app.docs.iter().enumerate().find(|(i, d)| *i != app.active && d.path.as_deref() == Some(&dir.join("a.md"))).unwrap().1
    }

    fn propose(ctx: &egui::Context, app: &mut App, text: &str) -> std::sync::mpsc::Receiver<Result<(), String>> {
        let (tx, rx) = std::sync::mpsc::channel();
        app.agent_event(ctx, Ev::WriteDoc { text: text.into(), approved: false, reply: tx });
        rx
    }

    /// The agent writes the file itself, and MarkCraft notices.
    fn write_file(ctx: &egui::Context, app: &mut App, path: &Path, text: &str) {
        std::fs::write(path, text).unwrap();
        app.agent.watch.as_mut().unwrap().modified = None;
        app.agent_watch_now(ctx);
    }

    fn last_change(app: &App) -> usize {
        app.agent.items.iter().rposition(|i| matches!(i, Item::Edit(_))).unwrap()
    }

    fn state(app: &App, k: usize) -> &EditState {
        match &app.agent.items[k] {
            Item::Edit(e) => &e.state,
            _ => panic!("not a change"),
        }
    }

    fn errors(app: &App) -> usize {
        app.agent.items.iter().filter(|i| matches!(i, Item::Error(_))).count()
    }

    #[test]
    fn a_change_goes_to_its_own_document_after_switching_and_reordering_tabs() {
        for reordered in [false, true] {
            for (itself, how) in [(false, "accept"), (false, "reject"), (false, "auto"), (true, "accept"), (true, "reject"), (true, "auto")] {
                let case = format!("reordered {reordered}, writes the file itself {itself}, {how}");
                println!("{case}");
                let (dir, ctx, mut app) = asked_about_a("switch", itself, how == "auto");
                let a = dir.join("a.md");
                to_b(&ctx, &mut app);
                if reordered {
                    app.stash(&ctx);
                    app.docs.reverse();
                    app.active = 0;
                }
                let reply = if itself {
                    write_file(&ctx, &mut app, &a, "better\n");
                    None
                } else {
                    Some(propose(&ctx, &mut app, "better\n"))
                };
                if how != "auto" {
                    let k = last_change(&app);
                    app.agent_edit_decide(&ctx, k, how == "accept");
                    assert!(*state(&app, k) == if how == "accept" { EditState::Accepted } else { EditState::Rejected });
                }
                let want = if how == "reject" { "a\n" } else { "better\n" };
                assert_eq!(a_tab(&app, &dir).text, want, "{case}");
                // Unsaved until Auto Save, unless the agent wrote the file.
                assert_eq!(a_tab(&app, &dir).dirty(), !itself && how != "reject", "{case}");
                if let Some(r) = reply {
                    assert_eq!(r.try_recv().unwrap().is_ok(), how != "reject");
                }
                b_is_untouched(&ctx, &app, &dir);
                assert_eq!(auto_save(&mut app), 0);
                b_is_untouched(&ctx, &app, &dir);
                assert_eq!(std::fs::read_to_string(&a).unwrap(), want, "{case}");
                assert!(!a_tab(&app, &dir).dirty());
                assert_eq!(errors(&app), 0);
                let _ = std::fs::remove_dir_all(&dir);
            }
        }
    }

    #[test]
    fn a_reject_leaves_the_document_asked_about_since_alone() {
        for how in ["switched", "reordered", "closed"] {
            println!("{how}");
            let (dir, ctx, mut app) = asked_about_a("reject", true, false);
            let (a, b) = (dir.join("a.md"), dir.join("b.md"));
            write_file(&ctx, &mut app, &a, "better\n");
            let first = last_change(&app);
            if how == "closed" {
                app.saved_text = app.text.clone(); // stands in for Don't Save
                app.close_tab(&ctx, 0);
                app.docs.push(crate::Doc::default());
            } else {
                to_b(&ctx, &mut app);
            }
            if how == "reordered" {
                app.stash(&ctx);
                app.docs.reverse();
                app.active = 0;
            }
            // The next message is about B; then A's change is rejected.
            ask(&ctx, &mut app, true, false);
            app.agent_edit_decide(&ctx, first, false);
            assert_eq!(std::fs::read_to_string(&a).unwrap(), "a\n");
            // B's own change, rejected, puts B's text back (not A's).
            write_file(&ctx, &mut app, &b, "bees\n");
            let second = last_change(&app);
            app.agent_edit_decide(&ctx, second, false);
            assert!(*state(&app, second) == EditState::Rejected);
            assert_eq!(std::fs::read_to_string(&b).unwrap(), "bee\n", "{how}");
            assert_eq!(auto_save(&mut app), 0);
            assert_eq!(std::fs::read_to_string(&b).unwrap(), "bee\n");
            assert_eq!((app.text.as_str(), app.dirty()), ("bee\n", false));
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    #[test]
    fn a_change_whose_document_was_closed_changes_nothing() {
        for (itself, how) in [(false, "accept"), (false, "reject"), (false, "auto"), (true, "accept"), (true, "reject"), (true, "auto")] {
            println!("writes the file itself {itself}, {how}");
            let (dir, ctx, mut app) = asked_about_a("closed", itself, how == "auto");
            let a = dir.join("a.md");
            let write = |app: &mut App| {
                if itself {
                    write_file(&ctx, app, &a, "better\n");
                    None
                } else {
                    Some(propose(&ctx, app, "better\n"))
                }
            };
            // An automatic change comes after the tab was closed.
            let mut reply = if how == "auto" { None } else { write(&mut app) };
            app.saved_text = app.text.clone(); // stands in for Don't Save
            app.close_tab(&ctx, 0);
            app.docs.insert(0, crate::Doc::default());
            app.active = 1; // B's tab, behind an empty one
            app.switch_tab(&ctx, 0);
            to_b(&ctx, &mut app);
            if how == "auto" {
                reply = write(&mut app);
                assert_eq!(errors(&app), 1, "it's said");
            } else {
                let k = last_change(&app);
                app.agent_edit_decide(&ctx, k, how == "accept");
                if how == "accept" {
                    assert!(*state(&app, k) == EditState::Waiting, "not shown as accepted");
                    assert_eq!(errors(&app), 1, "it's said");
                } else {
                    assert!(*state(&app, k) == EditState::Rejected);
                }
            }
            assert_eq!(auto_save(&mut app), 0);
            b_is_untouched(&ctx, &app, &dir);
            assert!(app.docs[0].text.is_empty(), "nothing else changed");
            // The file has what the agent wrote there itself, unless rejected.
            assert_eq!(std::fs::read_to_string(&a).unwrap(), if itself && how != "reject" { "better\n" } else { "a\n" });
            if let Some(r) = reply {
                match how {
                    "accept" => assert!(r.try_recv().is_err(), "still to be decided"),
                    _ => assert!(r.try_recv().unwrap().is_err()),
                }
            }
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    #[test]
    fn a_change_that_no_longer_fits_its_document_changes_nothing() {
        for itself in [false, true] {
            for auto in [false, true] {
                println!("writes the file itself {itself}, auto {auto}");
                let (dir, ctx, mut app) = asked_about_a("edited", itself, auto);
                let a = dir.join("a.md");
                let write = |app: &mut App| {
                    if itself {
                        write_file(&ctx, app, &a, "better\n");
                    } else {
                        propose(&ctx, app, "better\n");
                    }
                };
                if !auto {
                    write(&mut app);
                }
                app.text = "a, and more\n".into();
                to_b(&ctx, &mut app);
                if auto {
                    write(&mut app);
                } else {
                    let k = last_change(&app);
                    app.agent_edit_decide(&ctx, k, true);
                    assert!(*state(&app, k) == EditState::Waiting, "not shown as accepted");
                }
                assert_eq!(errors(&app), 1, "it's said");
                assert_eq!(a_tab(&app, &dir).text, "a, and more\n");
                assert!(a_tab(&app, &dir).dirty());
                b_is_untouched(&ctx, &app, &dir);
                // What the person wrote is what's saved.
                assert_eq!(auto_save(&mut app), 0);
                assert_eq!(std::fs::read_to_string(&a).unwrap(), "a, and more\n");
                // Rejecting then leaves the newer file alone.
                if !auto {
                    let k = last_change(&app);
                    app.agent_edit_decide(&ctx, k, false);
                    assert!(*state(&app, k) == EditState::Rejected);
                    assert_eq!(std::fs::read_to_string(&a).unwrap(), "a, and more\n");
                }
                b_is_untouched(&ctx, &app, &dir);
                let _ = std::fs::remove_dir_all(&dir);
            }
        }
    }

    #[test]
    fn a_change_made_in_another_tab_can_be_undone_there() {
        let (dir, ctx, mut app) = asked_about_a("undo", false, false);
        to_b(&ctx, &mut app);
        propose(&ctx, &mut app, "better\n");
        let k = last_change(&app);
        app.agent_edit_decide(&ctx, k, true);
        app.switch_tab(&ctx, 0);
        app.reset_editor_state(&ctx);
        assert_eq!(app.text, "better\n");
        // Undo pressed in the tab's own text box, as shown on screen.
        let id = app.editor_ids()[0];
        for press in [false, true] {
            let mut input = egui::RawInput::default();
            if press {
                input.events.push(egui::Event::Key { key: Key::Z, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::COMMAND });
            }
            let mut out = ctx.run_ui(input, |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    ui.memory_mut(|m| m.request_focus(id));
                    egui::TextEdit::multiline(&mut app.text).id(id).show(ui);
                });
            });
            out.textures_delta.clear();
        }
        assert_eq!(app.text, "a\n");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_change_finds_untitled_and_renamed_documents() {
        for renamed in [false, true] {
            let (dir, ctx, mut app) = asked_about_a("untitled", false, false);
            // Two untitled documents: asked about the first.
            app.new_tab(&ctx, crate::Doc { text: "one\n".into(), ..Default::default() });
            ask(&ctx, &mut app, false, false);
            propose(&ctx, &mut app, "one, better\n");
            if renamed {
                app.write_to(&dir.join("c.md")).unwrap();
            }
            app.new_tab(&ctx, crate::Doc { text: "two\n".into(), ..Default::default() });
            let k = last_change(&app);
            app.agent_edit_decide(&ctx, k, true);
            assert_eq!((app.text.as_str(), app.docs[2].text.as_str()), ("two\n", "one, better\n"));
            assert_eq!(auto_save(&mut app), 0);
            if renamed {
                assert_eq!(std::fs::read_to_string(dir.join("c.md")).unwrap(), "one, better\n");
            }
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    #[test]
    fn reading_and_saving_are_about_the_document_asked_about() {
        let (dir, ctx, mut app) = asked_about_a("read", false, true);
        to_b(&ctx, &mut app);
        app.text = "bee, unsaved\n".into();
        let (tx, rx) = std::sync::mpsc::channel();
        app.agent_event(&ctx, Ev::ReadDoc { reply: tx });
        assert_eq!(rx.try_recv().unwrap(), "a\n");
        propose(&ctx, &mut app, "better\n");
        app.agent_action(&ctx, "save_document", "").unwrap();
        assert_eq!(std::fs::read_to_string(dir.join("a.md")).unwrap(), "better\n");
        assert_eq!(std::fs::read_to_string(dir.join("b.md")).unwrap(), "bee\n", "the one in front isn't saved");
        // A file the agent opens is the one it goes on with.
        std::fs::write(dir.join("c.md"), "sea\n").unwrap();
        app.agent_action(&ctx, "open_file", &dir.join("c.md").to_string_lossy()).unwrap();
        read(&ctx, &mut app, true);
        propose(&ctx, &mut app, "ocean\n");
        assert_eq!(app.text, "ocean\n");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_connection_writes_the_document_it_was_opened_for() {
        // The connection was made with A; the message is about B (same folder).
        let (dir, ctx, mut app) = asked_about_a("connection", true, true);
        app.agent.watch = None;
        to_b(&ctx, &mut app);
        ask(&ctx, &mut app, true, true);
        propose(&ctx, &mut app, "better\n"); // sent for A's path (agent::Served::is_doc)
        assert_eq!(a_tab(&app, &dir).text, "better\n");
        b_is_untouched(&ctx, &app, &dir);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn of_two_changes_to_a_file_the_newer_is_rejected_first() {
        let (dir, ctx, mut app) = asked_about_a("two", true, false);
        let a = dir.join("a.md");
        write_file(&ctx, &mut app, &a, "one\n");
        let first = last_change(&app);
        write_file(&ctx, &mut app, &a, "two\n");
        let second = last_change(&app);
        app.agent_edit_decide(&ctx, first, false);
        assert!(*state(&app, first) == EditState::Waiting);
        assert_eq!(std::fs::read_to_string(&a).unwrap(), "two\n");
        for k in [second, first] {
            app.agent_edit_decide(&ctx, k, false);
            assert!(*state(&app, k) == EditState::Rejected);
        }
        assert_eq!(std::fs::read_to_string(&a).unwrap(), "a\n");
        assert_eq!(app.text, "a\n");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_failed_reject_with_auto_save_on_is_said_once() {
        for in_front in [true, false] {
            let (dir, ctx, mut app) = asked_about_a("reject-auto", true, false);
            let a = dir.join("a.md");
            write_file(&ctx, &mut app, &a, "better\n");
            let k = last_change(&app);
            if !in_front {
                to_b(&ctx, &mut app);
            }
            let unsaved = |app: &App| if in_front { app.dirty() } else { app.docs[0].dirty() };
            crate::lock_file(&a, true);
            app.agent_edit_decide(&ctx, k, false);
            let said = errors(&app) + auto_save(&mut app);
            crate::lock_file(&a, false);
            assert_eq!(said, 1);
            assert!(unsaved(&app));
            assert!(*state(&app, k) == EditState::Waiting);
            // Reject can still be used.
            app.agent_edit_decide(&ctx, k, false);
            assert!(*state(&app, k) == EditState::Rejected);
            assert_eq!(std::fs::read_to_string(&a).unwrap(), "a\n");
            assert!(!unsaved(&app));
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    #[test]
    fn auto_save_tries_a_failed_file_again_only_when_its_text_changes() {
        for in_front in [true, false] {
            let (dir, ctx, mut app) = asked_about_a("auto-save", false, false);
            let a = dir.join("a.md");
            app.text = "typed\n".into();
            if !in_front {
                to_b(&ctx, &mut app);
            }
            let set = |app: &mut App, t: &str| if in_front { app.text = t.into() } else { app.docs[0].text = t.into() };
            crate::lock_file(&a, true);
            let said = app.auto_save_now();
            let again = auto_save(&mut app);
            set(&mut app, "typed more\n");
            let changed = auto_save(&mut app);
            crate::lock_file(&a, false);
            assert_eq!(said.len(), 1);
            assert!(said[0].contains(&*a.to_string_lossy()), "it names the file");
            assert_eq!((again, changed), (0, 1));
            // Closing asks, with the reason, rather than losing the text.
            assert_eq!(app.unsaved_count(), 1);
            assert!(app.save_problems(0..2).contains(&*a.to_string_lossy()));
            assert_eq!(std::fs::read_to_string(&a).unwrap(), "a\n");
            // Not tried again by itself; saved when the person says so.
            assert_eq!(auto_save(&mut app), 0);
            assert_eq!(app.unsaved_count(), 1);
            app.save_all(&ctx);
            assert_eq!(std::fs::read_to_string(&a).unwrap(), "typed more\n");
            assert!(app.save_problems(0..2).is_empty());
            set(&mut app, "typed again\n");
            assert_eq!(auto_save(&mut app), 0);
            assert_eq!(std::fs::read_to_string(&a).unwrap(), "typed again\n");
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    #[test]
    fn a_typed_address_is_used_only_if_it_can_be() {
        agent::NO_SAVE.store(true, std::sync::atomic::Ordering::Relaxed);
        let mut p = Panel::default();
        let url = |p: &Panel| p.settings.agents[4].url.clone();
        assert!(p.set_address(4, "localhost:8001"));
        assert_eq!((url(&p).as_str(), &p.edit_line), ("http://localhost:8001/v1", &None));
        // Refused: the old one stays in use, and what was typed can be corrected.
        p.edit_line = Some((4, "https://localhost".into()));
        assert!(!p.set_address(4, "https://localhost"));
        assert_eq!(url(&p), "http://localhost:8001/v1");
        assert!(p.edit_line.is_some() && p.address_no.as_ref().is_some_and(|(k, why)| *k == 4 && why.contains("https")));
        // The same address again changes nothing.
        assert!(!p.set_address(4, "localhost:8001/"));
        assert!(p.edit_line.is_none() && p.address_no.is_none());
        assert!(p.set_address(4, &agent::default_url("MTPLX").unwrap()));
        assert_eq!(url(&p), "http://localhost:8000/v1");
        assert_eq!(p.settings.agents[3].url, "http://localhost:8000/v1");
    }

    /// Runs `test` in a process of its own, whose settings folder is a
    /// temporary one, and gives it agents.json and agent-sessions.json there.
    fn in_own_home(name: &str, test: impl Fn(&Path, &Path)) {
        const HOME: &str = "MARKCRAFT_TEST_PANEL_HOME";
        let Some(dir) = std::env::var_os(HOME).map(PathBuf::from) else {
            let dir = std::env::temp_dir().join(format!("markcraft-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            let out = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", &format!("agent_panel::tests::{name}")])
                .envs([HOME, "HOME", "APPDATA", "XDG_CONFIG_HOME"].map(|v| (v, &dir)))
                .output()
                .unwrap();
            let _ = std::fs::remove_dir_all(&dir);
            let said = String::from_utf8_lossy(&out.stdout);
            assert!(out.status.success() && said.contains("1 passed"), "{said}{}", String::from_utf8_lossy(&out.stderr));
            return;
        };
        agent::NO_SAVE.store(false, std::sync::atomic::Ordering::Relaxed);
        let sessions = sessions_path().unwrap();
        let agents = sessions.with_file_name("agents.json");
        assert!(agents.starts_with(&dir), "never the person's own folder");
        std::fs::create_dir_all(agents.parent().unwrap()).unwrap();
        test(&agents, &sessions);
    }

    /// Each conversation's assistant, as the panel's list names it.
    fn with(p: &Panel) -> Vec<String> {
        p.session_list().into_iter().map(|l| l.1).collect()
    }

    /// An app with MarkCraft's settings as a new start finds them.
    fn started() -> App {
        let mut app = App::for_test();
        agent::NO_SAVE.store(false, std::sync::atomic::Ordering::Relaxed);
        app.agent = Panel::default();
        app
    }

    /// The words the panel shows.
    fn shown_words(app: &mut App) -> String {
        fn words(s: &egui::Shape, all: &mut String) {
            match s {
                egui::Shape::Text(t) => *all += &format!("{}\n", t.galley.text()),
                egui::Shape::Vec(v) => v.iter().for_each(|s| words(s, all)),
                _ => {}
            }
        }
        let ctx = egui::Context::default();
        crate::setup_fonts(&ctx, None, None, None);
        let mut out = ctx.run_ui(Default::default(), |ui| app.agent_panel_ui(ui));
        out.textures_delta.clear();
        let mut all = String::new();
        out.shapes.iter().for_each(|s| words(&s.shape, &mut all));
        all
    }

    fn read_value(p: &Path) -> serde_json::Value {
        serde_json::from_str(&std::fs::read_to_string(p).unwrap()).unwrap()
    }

    /// Takes the assistant `name` out of agents.json, as a person would by hand.
    fn take_out(agents: &Path, name: &str) {
        let mut v = read_value(agents);
        v["agents"].as_array_mut().unwrap().retain(|a| a["name"] != name);
        std::fs::write(agents, v.to_string()).unwrap();
    }

    /// What 1.2.6 saved: a list without `offered`, and conversations that know
    /// only the position of their assistant in it.
    const LIST_126: &str = r#"{"selected":0,"agents":[{"name":"My box","kind":"local","url":"http://127.0.0.1:9/v1"},{"name":"Claude Code","command":"markcraft-no-such-program"}]}"#;
    const TALKS_126: &str = r#"{"active":0,"sessions":[{"name":"A","agent":0,"items":[{"role":"user","text":"hi"}]},{"name":"B","agent":1,"items":[]}]}"#;

    #[test]
    fn an_earlier_versions_conversations_keep_their_assistant_when_the_list_is_edited() {
        in_own_home("an_earlier_versions_conversations_keep_their_assistant_when_the_list_is_edited", |agents, sessions| {
            for locked in [false, true] {
                std::fs::write(agents, LIST_126).unwrap();
                std::fs::write(sessions, TALKS_126).unwrap();
                // Started and quit, without a word. (Once with a settings file
                // that can't be written.)
                crate::lock_file(agents, locked);
                assert_eq!(with(&Panel::default()), ["My box", "Claude Code"]);
                crate::lock_file(agents, false);
                take_out(agents, "My box");
                for _ in 0..2 {
                    let mut app = started();
                    // (The names are in the conversations' file only if the
                    // settings file couldn't be written.)
                    let (want, name) = if locked { (["My box", "Claude Code"], "My box".into()) } else { (["no assistant chosen"; 2], serde_json::Value::Null) };
                    assert_eq!(with(&app.agent), want, "locked: {locked}");
                    assert!(app.agent.lost.is_some());
                    app.agent_say(&egui::Context::default(), "for my own computer");
                    assert!(app.agent.conn.is_none() && !app.agent.busy, "it doesn't go to Claude Code");
                    app.agent.save_sessions();
                    let saved = read_value(sessions);
                    assert_eq!((&saved["sessions"][0]["agent"], &saved["sessions"][0]["agent_name"]), (&0.into(), &name));
                }
                // Once the person chooses, that's what is saved.
                let mut p = Panel::default();
                p.choose(0);
                p.save_sessions();
                assert_eq!(with(&Panel::default())[0], "Claude Code");
                assert!(Panel::default().lost.is_none());
            }
        });
    }

    #[test]
    fn a_position_saved_after_going_back_to_an_earlier_version_isnt_taken_for_another_assistant() {
        in_own_home("a_position_saved_after_going_back_to_an_earlier_version_isnt_taken_for_another_assistant", |agents, sessions| {
            let list = r#"{"agents":[{"name":"Claude Code","command":"markcraft-no-such-program"},{"name":"GitHub Copilot","command":"markcraft-no-such-program"},{"name":"Ollama","kind":"local","url":"http://127.0.0.1:9/v1"},{"name":"oMLX","kind":"local","url":"http://127.0.0.1:9/v1"}]}"#;
            let talk = |at: usize| format!(r#"{{"active":0,"sessions":[{{"name":"A","agent":{at},"items":[{{"role":"user","text":"hi"}}]}}]}}"#);
            std::fs::write(agents, list).unwrap();
            std::fs::write(sessions, talk(2)).unwrap();
            assert_eq!(with(&Panel::default()), ["Ollama"]);
            // The list is edited, and 1.2.6 saves the conversation with Ollama
            // by its position in the list as it is now.
            take_out(agents, "Claude Code");
            std::fs::write(sessions, talk(1)).unwrap();
            for _ in 0..2 {
                let mut app = started();
                assert_eq!(app.agent.settings.agents[1].name, "Ollama");
                assert_eq!(with(&app.agent), ["no assistant chosen"]);
                app.agent_say(&egui::Context::default(), "for my own computer");
                assert!(app.agent.conn.is_none() && !app.agent.busy, "it doesn't go to GitHub Copilot");
                app.agent.save_sessions();
                let saved = read_value(sessions);
                assert_eq!((&saved["sessions"][0]["agent"], &saved["sessions"][0]["agent_name"]), (&1.into(), &serde_json::Value::Null));
            }
            // Asked once: what the person chooses is kept.
            let mut p = Panel::default();
            p.choose(1);
            p.save_sessions();
            let p = Panel::default();
            assert!(p.lost.is_none() && with(&p) == ["Ollama"]);
        });
    }

    #[test]
    fn a_conversations_position_is_kept_until_the_person_chooses() {
        in_own_home("a_conversations_position_is_kept_until_the_person_chooses", |agents, sessions| {
            // The first start finds a damaged list. It's repaired later.
            let damaged = LIST_126.replacen("\"name\"", "\"nme\"", 1);
            std::fs::write(agents, &damaged).unwrap();
            std::fs::write(sessions, TALKS_126).unwrap();
            for _ in 0..2 {
                let mut p = Panel::default();
                assert_eq!(with(&p), ["no assistant chosen"; 2]);
                p.switch_to(1);
                p.save_sessions();
                let saved = read_value(sessions);
                assert_eq!((&saved["sessions"][0]["agent"], &saved["sessions"][1]["agent"]), (&0.into(), &1.into()));
            }
            std::fs::write(agents, LIST_126).unwrap();
            assert_eq!(with(&Panel::default()), ["My box", "Claude Code"]);

            // A named one's position too: an earlier version goes by it.
            std::fs::write(sessions, TALKS_126.replace("\"agent\":1", "\"agent\":3,\"agent_name\":\"Gone\"")).unwrap();
            let mut p = Panel::default();
            p.save_sessions();
            let saved = read_value(sessions);
            assert_eq!((&saved["sessions"][1]["agent"], &saved["sessions"][1]["agent_name"]), (&3.into(), &"Gone".into()));

            // The damaged file is moved away instead, so MarkCraft makes a new
            // one: its list isn't the one the positions are from.
            for running in [true, false] {
                std::fs::write(agents, &damaged).unwrap();
                std::fs::write(sessions, TALKS_126).unwrap();
                let mut p = Panel::default();
                std::fs::remove_file(agents).unwrap();
                if !running {
                    p = Panel::default();
                }
                p.settings.open = true;
                p.settings.save();
                p.save_sessions();
                assert!(agents.exists());
                assert_eq!(with(&Panel::default()), ["no assistant chosen"; 2]);
                // The repaired file put back is.
                std::fs::write(agents, LIST_126).unwrap();
                assert_eq!(with(&Panel::default()), ["My box", "Claude Code"]);
            }

            // So with a file that had no list until MarkCraft put its own in.
            std::fs::write(agents, r#"{"open":true}"#).unwrap();
            let mut p = Panel::default();
            p.settings.agents[2].url = "http://127.0.0.1:9/v1".into();
            p.settings.save();
            assert!(read_value(agents)["agents"].is_array());
            assert_eq!(with(&Panel::default()), ["no assistant chosen"; 2]);

            // A conversation begun without the list never had an assistant.
            std::fs::write(agents, &damaged).unwrap();
            std::fs::remove_file(sessions).unwrap();
            Panel::default().save_sessions();
            std::fs::write(agents, LIST_126).unwrap();
            assert_eq!(with(&Panel::default()), ["no assistant chosen"]);
        });
    }

    #[test]
    fn a_damaged_conversations_file_is_left_alone() {
        in_own_home("a_damaged_conversations_file_is_left_alone", |agents, sessions| {
            std::fs::write(agents, LIST_126).unwrap();
            let one_bad = TALKS_126.replace("\"text\"", "\"txt\"");
            for bad in [&b"{\"sessions\": ["[..], b"", b"[]", b"{\"sessions\": {}}", b"\xff\xfe", one_bad.as_bytes()] {
                std::fs::write(sessions, bad).unwrap();
                let mut app = started();
                app.agent.new_session();
                app.agent.save_sessions();
                assert_eq!(std::fs::read(sessions).unwrap(), bad);
                let words = shown_words(&mut app);
                assert!(words.contains("earlier conversations") && words.contains(&*sessions.to_string_lossy()), "{words}");
                // Repaired, its conversations aren't in this window: still left.
                std::fs::write(sessions, TALKS_126).unwrap();
                app.agent.save_sessions();
                assert_eq!(std::fs::read_to_string(sessions).unwrap(), TALKS_126);
                let mut app = started();
                assert_eq!(with(&app.agent), ["My box", "Claude Code"]);

                // Damaged while MarkCraft runs: left, and saved once repaired.
                std::fs::write(sessions, bad).unwrap();
                app.agent.save_sessions();
                assert_eq!(std::fs::read(sessions).unwrap(), bad);
                assert!(shown_words(&mut app).contains("can't save your conversations"));
                std::fs::write(sessions, TALKS_126).unwrap();
                app.agent.rename_session("Mine");
                app.agent.save_sessions();
                assert_eq!(read_value(sessions)["sessions"][0]["name"], "Mine");
                assert!(!shown_words(&mut app).contains("can't save your conversations"));

                // Moved away, a new one is made.
                std::fs::write(sessions, bad).unwrap();
                let mut p = Panel::default();
                std::fs::remove_file(sessions).unwrap();
                p.save_sessions();
                assert_eq!(read_value(sessions)["sessions"].as_array().unwrap().len(), 1);
            }
            // Repaired after the list was edited, each waits for a choice.
            std::fs::write(agents, LIST_126).unwrap();
            std::fs::write(sessions, "{").unwrap();
            drop(Panel::default());
            take_out(agents, "My box");
            std::fs::write(sessions, TALKS_126).unwrap();
            assert_eq!(with(&Panel::default()), ["no assistant chosen"; 2]);
        });
    }

    #[test]
    fn several_windows_keep_each_conversations_assistant() {
        in_own_home("several_windows_keep_each_conversations_assistant", |agents, sessions| {
            // One window has been open since the list was damaged.
            std::fs::write(agents, LIST_126.replacen("\"name\"", "\"nme\"", 1)).unwrap();
            std::fs::write(sessions, TALKS_126).unwrap();
            let mut early = Panel::default();
            // Repaired, two are started together, and one of them is used.
            std::fs::write(agents, LIST_126).unwrap();
            let all: Vec<Panel> = std::thread::scope(|s| [(); 2].map(|_| s.spawn(Panel::default)).into_iter().map(|t| t.join().unwrap()).collect());
            assert!(all.iter().all(|p| with(p) == ["My box", "Claude Code"]));
            let [mut one, _two] = <[Panel; 2]>::try_from(all).ok().unwrap();
            one.items.push(Item::User("from another window".into()));
            one.save_sessions();
            // Starting one more changes nothing in the others' conversations.
            let before = std::fs::read(sessions).unwrap();
            drop(Panel::default());
            assert_eq!(std::fs::read(sessions).unwrap(), before);
            // The early window knows only positions. The list was edited since.
            early.save_sessions();
            take_out(agents, "My box");
            let p = Panel::default();
            assert_eq!(with(&p), ["no assistant chosen"; 2]);
            assert!(p.lost.is_some());
        });
    }

    #[test]
    fn a_conversation_whose_assistant_isnt_known_waits_for_a_choice() {
        in_own_home("a_conversation_whose_assistant_isnt_known_waits_for_a_choice", assistant_not_known);
    }

    fn assistant_not_known(agents: &Path, sessions: &Path) {
        let mut app = App::for_test();
        agent::NO_SAVE.store(false, std::sync::atomic::Ordering::Relaxed);
        let list = |second: &str| format!(r#"{{"offered":["MTPLX"],"agents":[{{"name":"Claude Code","command":"npx"}},{{"{second}":"My box","kind":"local","url":"http://10.0.0.5:9/v1"}},{{"name":"oMLX","kind":"local"}}]}}"#);
        let write = |sessions_text: &str, agents_text: &str| {
            std::fs::write(sessions, sessions_text).unwrap();
            std::fs::write(agents, agents_text).unwrap();
        };
        // One is from an earlier version, which kept only the position.
        let talks = r#"{"active":0,"sessions":[{"name":"A","agent":1,"agent_name":"My box","items":[{"role":"user","text":"hi"}]},{"name":"B","agent":1,"items":[]},{"name":"C","agent":2,"agent_name":"oMLX","items":[]}]}"#;

        // Position 1 is GitHub Copilot in the usual list.
        write(talks, &list("nme"));
        app.agent = Panel::default();
        assert_eq!(with(&app.agent), ["My box", "no assistant chosen", "oMLX"]);
        let ctx = egui::Context::default();
        crate::setup_fonts(&ctx, None, None, None);
        for k in 0..3 {
            app.agent.switch_to(k);
            let before = app.agent.items.len();
            app.agent_say(&ctx, "for my own computer");
            assert!(app.agent.conn.is_none() && !app.agent.busy && app.agent.items.len() == before);
            assert_eq!(app.agent.input, "for my own computer", "the words stay");
        }
        app.agent.switch_to(0);
        app.agent.new_session();
        app.agent_draft_commit(&ctx, "a diff", 1);
        assert!(app.agent.conn.is_none() && app.agent.input.is_empty() && app.agent.prompt_once.is_none());
        app.agent.delete_session();
        app.agent.switch_to(0);
        // The panel says so, and names the settings file.
        let all = shown_words(&mut app);
        for say in ["Choose…", "Nothing is sent before that. This conversation was with My box.", "assistant number 2 in its list has no \"name\"", &*agents.to_string_lossy()] {
            assert!(all.contains(say), "{say}: {all}");
        }
        assert!(app.agent.conn.is_none(), "drawing it starts no assistant");
        app.agent.settings.save();
        assert_eq!(std::fs::read_to_string(agents).unwrap(), list("nme"));

        // Repaired, each has its own again, also the earlier version's.
        app.agent.save_sessions();
        std::fs::write(agents, list("name")).unwrap();
        app.agent = Panel::default();
        assert_eq!(with(&app.agent), ["My box", "My box", "oMLX"]);
        assert!(app.agent.lost.is_none() && app.agent.settings.selected == 1);
        // A list that's fine is enough for the earlier version's.
        write(talks, &list("name"));
        assert_eq!(with(&Panel::default()), ["My box", "My box", "oMLX"]);
        // With one taken out by hand, the others keep theirs.
        write(talks, r#"{"agents":[{"name":"oMLX","kind":"local"},{"name":"Claude Code","command":"npx"}]}"#);
        let p = Panel::default();
        assert!(p.sessions[2].agent == 0 && p.sessions[2].lost.is_none());
        assert!(p.lost.is_some() && with(&p)[0] == "My box");
        // A file that's gone doesn't say whose the earlier version's was.
        std::fs::remove_file(agents).unwrap();
        let p = Panel::default();
        assert!(p.sessions[1].lost.is_some() && with(&p)[1] == "no assistant chosen");

        // Once the person chooses, it's sent. (To a program that isn't there.)
        app.agent = Panel::default();
        app.agent.settings.agents[0].command = "markcraft-no-such-program".into();
        app.agent.choose(0);
        app.agent_say(&ctx, "go");
        assert!(app.agent.conn.is_some() && app.agent.input.is_empty());
        assert!(matches!(app.agent.items.last(), Some(Item::User(t)) if t == "go"));
        assert_eq!(with(&app.agent)[0], "Claude Code");
    }

    #[test]
    fn sessions_can_be_made_switched_and_deleted() {
        agent::NO_SAVE.store(true, std::sync::atomic::Ordering::Relaxed);
        let mut p = Panel::default();
        assert_eq!(p.session_list().len(), 1);
        p.name = "Spelling".into();
        p.items.push(Item::User("Fix the spelling".into()));
        p.settings.selected = 3; // oMLX
        p.new_session();
        assert_eq!((p.active, p.name.as_str(), p.items.len()), (1, NEW_SESSION, 0));
        assert_eq!(p.settings.selected, 3, "a new session starts with the same agent");
        p.settings.selected = 0;
        p.name = "Diagram".into();
        let list = p.session_list();
        assert_eq!(list.iter().map(|l| (l.0.as_str(), l.1.as_str())).collect::<Vec<_>>(), [("Spelling", "oMLX"), ("Diagram", "Claude Code")]);
        p.switch_to(0);
        assert_eq!((p.name.as_str(), p.items.len(), p.settings.selected), ("Spelling", 1, 3), "its own conversation and agent");
        p.rename_session("  Trip diary\tfixes\n ");
        assert_eq!(p.name, "Trip diaryfixes", "control characters go, ends are trimmed");
        p.rename_session("Trip  diary fixes");
        assert_eq!(p.name, "Trip  diary fixes", "inner spaces are kept, as in Typora");
        p.rename_session("   ");
        assert_eq!(p.name, "Trip  diary fixes", "an empty name changes nothing");
        p.delete_session();
        assert_eq!((p.session_list().len(), p.name.as_str(), p.settings.selected), (1, "Diagram", 0));
        p.delete_session();
        assert_eq!((p.session_list().len(), p.name.as_str()), (1, NEW_SESSION), "there's always one session");
    }

    #[test]
    fn replies_become_clean_commit_messages() {
        assert_eq!(clean_commit_message("```\nAdd chapter three\n\n- New draft\n```"), "Add chapter three\n\n- New draft");
        assert_eq!(clean_commit_message("Commit message: \"Fix typos\""), "Fix typos");
        assert_eq!(clean_commit_message("<think>hmm</think>\nUpdate notes"), "Update notes");
    }

    #[test]
    fn step_titles_show_short_paths() {
        let f = std::path::Path::new("/Users/sam/Docs/Notes");
        assert_eq!(tidy_paths("Editing /Users/sam/Docs/Notes/Launch.md", f, "/Users/sam"), "Editing Launch.md");
        assert_eq!(tidy_paths("Read /Users/sam/Other/x.md", f, "/Users/sam"), "Read ~/Other/x.md");
        assert_eq!(tidy_paths("cd \"/Users/sam/Docs/Notes\" && ls", f, "/Users/sam"), "cd \"~/Docs/Notes\" && ls");
    }

    #[test]
    fn section_runs_to_the_next_heading_at_its_level() {
        let doc = "Intro\n# A\none\n## A.1\ntwo\n# B\nthree\n";
        let s = |a: usize, b: usize| doc.chars().skip(a).take(b - a).collect::<String>();
        let at = doc.find("two").unwrap();
        let (a, b) = section_around(doc, at);
        assert_eq!(s(a, b), "## A.1\ntwo\n");
        let (a, b) = section_around(doc, doc.find("one").unwrap());
        assert_eq!(s(a, b), "# A\none\n## A.1\ntwo\n");
        let (a, b) = section_around(doc, 1);
        assert_eq!(s(a, b), "Intro\n");
    }

    #[test]
    fn a_file_opened_again_or_in_the_same_tab_is_another_document() {
        for auto in [false, true] {
            for (tab, file) in [("same", "c.md"), ("same", "a.md"), ("new", "a.md")] {
                println!("auto {auto}, {tab} tab, {file}");
                let (dir, ctx, mut app) = asked_about_a("identity", false, auto);
                // The same text, so only the document tells them apart.
                std::fs::write(dir.join("c.md"), "a\n").unwrap();
                let early = (!auto).then(|| propose(&ctx, &mut app, "better\n"));
                if tab == "same" {
                    if file == "a.md" {
                        app.open_file_here(&ctx, &dir.join("c.md"));
                    }
                    app.open_file_here(&ctx, &dir.join(file));
                } else {
                    app.close_tab(&ctx, 0);
                    app.open_file(&ctx, &dir.join(file));
                }
                if early.is_some() {
                    let k = last_change(&app);
                    app.agent_edit_decide(&ctx, k, true);
                    assert!(*state(&app, k) == EditState::Waiting, "not shown as accepted");
                } else {
                    assert!(propose(&ctx, &mut app, "better\n").try_recv().unwrap().is_err());
                }
                assert_eq!(errors(&app), 1, "it's said");
                assert_eq!((app.text.as_str(), app.dirty(), app.path.clone()), ("a\n", false, Some(dir.join(file))));
                assert!(app.docs.iter().enumerate().all(|(i, d)| i == app.active || d.text == "bee\n"));
                let _ = std::fs::remove_dir_all(&dir);
            }
        }
    }

    #[test]
    fn a_connection_goes_on_with_a_document_that_was_opened_again() {
        let (dir, ctx, mut app) = asked_about_a("reopened", true, true);
        app.close_tab(&ctx, 0);
        app.open_file(&ctx, &dir.join("a.md"));
        ask(&ctx, &mut app, true, true);
        propose(&ctx, &mut app, "better\n");
        assert_eq!((app.text.as_str(), errors(&app)), ("better\n", 0));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn changes_to_several_documents_are_decided_in_any_order() {
        let (dir, ctx, mut app) = asked_about_a("order", false, false);
        propose(&ctx, &mut app, "a, better\n");
        let a = last_change(&app);
        app.switch_tab(&ctx, 1);
        ask(&ctx, &mut app, false, false);
        propose(&ctx, &mut app, "bee one\n");
        let b1 = last_change(&app);
        propose(&ctx, &mut app, "bee two\n");
        let b2 = last_change(&app);
        for k in [b2, a, b1] {
            app.agent_edit_decide(&ctx, k, true);
        }
        assert_eq!((app.text.as_str(), a_tab(&app, &dir).text.as_str()), ("bee two\n", "a, better\n"));
        assert!(*state(&app, a) == EditState::Accepted && *state(&app, b2) == EditState::Accepted);
        assert!(*state(&app, b1) == EditState::Waiting, "made from a text that's gone");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_change_made_from_the_file_as_it_was_just_saved_fits() {
        // Typed and saved during the turn; then the agent changes that file.
        let (dir, ctx, mut app) = asked_about_a("saved-since", true, true);
        let a = dir.join("a.md");
        app.text = "a, typed\n".into();
        assert_eq!(auto_save(&mut app), 0);
        app.agent.watch.as_mut().unwrap().modified = None;
        app.agent_watch_now(&ctx);
        write_file(&ctx, &mut app, &a, "a, typed, better\n");
        assert_eq!((app.text.as_str(), app.dirty(), errors(&app)), ("a, typed, better\n", false, 0));
        let _ = std::fs::remove_dir_all(&dir);
        // Two changes to the file, accepted one after the other.
        let (dir, ctx, mut app) = asked_about_a("saved-since", true, false);
        let a = dir.join("a.md");
        write_file(&ctx, &mut app, &a, "one\n");
        let first = last_change(&app);
        write_file(&ctx, &mut app, &a, "two\n");
        let second = last_change(&app);
        for k in [first, second] {
            app.agent_edit_decide(&ctx, k, true);
            assert!(*state(&app, k) == EditState::Accepted);
        }
        assert_eq!((app.text.as_str(), app.dirty()), ("two\n", false));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn untitled_documents_have_their_own_working_copies() {
        let (dir, ctx, mut app) = asked_about_a("copies", false, true);
        app.new_tab(&ctx, crate::Doc { text: "one\n".into(), ..Default::default() });
        let one = app.agent_doc_path();
        app.new_tab(&ctx, crate::Doc { text: "two\n".into(), ..Default::default() });
        let two = app.agent_doc_path();
        assert_ne!(one, two);
        assert_eq!(two, app.agent_doc_path(), "the same one each time");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn undo_offers_only_the_documents_own_text_and_once() {
        let (dir, ctx, mut app) = asked_about_a("own-undo", false, true);
        app.switch_tab(&ctx, 1);
        propose(&ctx, &mut app, "better\n");
        let offered = |app: &mut App| {
            app.reset_editor_state(&ctx);
            let st = egui::text_edit::TextEditState::load(&ctx, app.editor_ids()[0]).unwrap();
            let now = (st.cursor.char_range().unwrap(), app.text.clone());
            st.undoer().undo(&now).map(|s| s.1.clone())
        };
        assert_eq!(offered(&mut app), None, "B wasn't changed");
        app.switch_tab(&ctx, 0);
        assert_eq!(offered(&mut app).as_deref(), Some("a\n"));
        app.text = "typed since\n".into();
        app.switch_tab(&ctx, 1);
        app.switch_tab(&ctx, 0);
        assert_eq!(offered(&mut app), None, "not an old text over what was typed since");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn auto_save_after_several_failures_undo_and_save_as() {
        let (dir, ctx, mut app) = asked_about_a("auto-save-more", false, false);
        let (a, b) = (dir.join("a.md"), dir.join("b.md"));
        // Both in the background, behind an untitled one.
        app.new_tab(&ctx, crate::Doc::default());
        for d in &mut app.docs[..2] {
            d.text = "typed\n".into();
        }
        for p in [&a, &b] {
            crate::lock_file(p, true);
        }
        let said = app.auto_save_now();
        let again = auto_save(&mut app);
        for p in [&a, &b] {
            crate::lock_file(p, false);
        }
        assert_eq!((said.len(), again), (2, 0));
        assert!(said[0].contains("a.md") && said[1].contains("b.md"));
        // Undone, then typed again: a new change, so it's saved.
        app.docs[0].text = "a\n".into();
        assert_eq!(auto_save(&mut app), 0);
        app.docs[0].text = "typed\n".into();
        assert_eq!(auto_save(&mut app), 0);
        assert_eq!(std::fs::read_to_string(&a).unwrap(), "typed\n");
        // Saved under another name: Auto Save goes on there, and leaves the old file.
        app.switch_tab(&ctx, 1);
        app.write_to(&dir.join("c.md")).unwrap();
        app.text = "typed more\n".into();
        assert_eq!(auto_save(&mut app), 0);
        assert_eq!(std::fs::read_to_string(dir.join("c.md")).unwrap(), "typed more\n");
        assert_eq!(std::fs::read_to_string(&b).unwrap(), "bee\n");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Shows the document in front in its text box for a frame, with Undo pressed or not.
    fn show(ctx: &egui::Context, app: &mut App, undo: bool) {
        app.reset_editor_state(ctx);
        let id = app.editor_ids()[0];
        let mut input = egui::RawInput::default();
        if undo {
            input.events.push(egui::Event::Key { key: Key::Z, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::COMMAND });
        }
        let mut out = ctx.run_ui(input, |ui| {
            egui::CentralPanel::default().show(ui, |ui| {
                ui.memory_mut(|m| m.request_focus(id));
                egui::TextEdit::multiline(&mut app.text).id(id).show(ui);
            });
        });
        out.textures_delta.clear();
    }

    #[test]
    fn unsaved_text_is_never_replaced_without_asking() {
        // A has an unsaved line when the assistant is asked, and the agent
        // starts from the file, which doesn't have it.
        for auto_saved in [false, true] {
            for (in_front, how) in [(true, "auto"), (false, "auto"), (true, "allowed"), (true, "asks")] {
                let case = format!("auto save {auto_saved}, in front {in_front}, {how}");
                println!("{case}");
                let (dir, ctx, mut app) = asked_about_a("unsaved", true, how == "auto");
                let a = dir.join("a.md");
                app.auto_save = auto_saved;
                show(&ctx, &mut app, false);
                app.text = "a\nmine\n".into();
                show(&ctx, &mut app, false);
                ask(&ctx, &mut app, true, how == "auto");
                app.agent.watch.as_mut().unwrap().trusted = how == "allowed";
                if !in_front {
                    to_b(&ctx, &mut app);
                }
                write_file(&ctx, &mut app, &a, "a better\n");
                let a_now = |app: &App| if in_front { (app.text.clone(), app.dirty()) } else { (app.docs[0].text.clone(), app.docs[0].dirty()) };
                assert_eq!(a_now(&app), ("a\nmine\n".into(), true), "{case}: kept, and shown as unsaved");
                let k = last_change(&app);
                assert!(*state(&app, k) == EditState::Waiting);
                let (label, warning) = app.agent_accept_label(k);
                assert!(label == "Accept and Replace" && warning.is_some_and(|w| w.contains("unsaved")));
                // What's said is what happens to the file.
                let said = app.agent.items.iter().rev().find_map(|i| if let Item::Error(t) = i { Some(t.clone()) } else { None });
                assert_eq!(said.is_some(), how != "asks");
                if let Some(t) = said {
                    assert!(t.contains("“a.md” has unsaved changes"), "{t}");
                    assert_eq!((t.contains("until Auto Save writes your text"), t.contains("until you save yours")), (auto_saved, !auto_saved), "{t}");
                }
                assert_eq!(std::fs::read_to_string(&a).unwrap(), "a better\n");
                if auto_saved {
                    assert_eq!(auto_save(&mut app), 0);
                    assert_eq!(std::fs::read_to_string(&a).unwrap(), "a\nmine\n", "the person's text wins");
                }
                // The assistant's version can still be accepted, and undone.
                app.agent_edit_decide(&ctx, k, true);
                assert!(*state(&app, k) == EditState::Accepted);
                assert_eq!(a_now(&app), ("a better\n".into(), auto_saved), "{case}: unsaved if the file has the other text");
                if !in_front {
                    b_is_untouched(&ctx, &app, &dir);
                    app.switch_tab(&ctx, 0);
                }
                show(&ctx, &mut app, false);
                show(&ctx, &mut app, true);
                assert_eq!((app.text.as_str(), app.dirty()), ("a\nmine\n", !auto_saved), "{case}: undone");
                let _ = std::fs::remove_dir_all(&dir);
            }
        }
    }

    #[test]
    fn rejecting_a_change_keeps_unsaved_text() {
        let (dir, ctx, mut app) = asked_about_a("unsaved-reject", true, true);
        let a = dir.join("a.md");
        app.auto_save = false;
        app.text = "a\nmine\n".into();
        ask(&ctx, &mut app, true, true);
        write_file(&ctx, &mut app, &a, "a better\n");
        let k = last_change(&app);
        app.agent_edit_decide(&ctx, k, false);
        assert!(*state(&app, k) == EditState::Rejected);
        assert_eq!(std::fs::read_to_string(&a).unwrap(), "a\n");
        assert_eq!((app.text.as_str(), app.dirty()), ("a\nmine\n", true));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_file_with_windows_line_endings_still_takes_automatic_changes() {
        let (dir, ctx, mut app) = asked_about_a("crlf", true, true);
        let a = dir.join("a.md");
        std::fs::write(&a, "a\r\n").unwrap();
        ask(&ctx, &mut app, true, true);
        write_file(&ctx, &mut app, &a, "better\r\n");
        assert_eq!((app.text.trim_end(), app.dirty(), errors(&app)), ("better", false, 0));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn one_file_in_two_tabs_is_said_once_for_each() {
        for front in [0, 2] {
            let (dir, ctx, mut app) = asked_about_a("two-tabs", false, false);
            let a = dir.join("a.md");
            // The same file again, with other text; then a clean one of it.
            for text in ["other\n", "a\n"] {
                app.docs.push(crate::Doc { text: text.into(), saved_text: "a\n".into(), path: Some(a.clone()), cursor: 0, draft_id: 0 });
            }
            app.text = "typed\n".into();
            app.switch_tab(&ctx, front);
            crate::lock_file(&a, true);
            let said = app.auto_save_now().len();
            let again = auto_save(&mut app);
            app.switch_tab(&ctx, 1);
            let elsewhere = auto_save(&mut app);
            app.docs[0].text = "typed more\n".into();
            let changed = auto_save(&mut app);
            crate::lock_file(&a, false);
            assert_eq!((said, again, elsewhere, changed), (2, 0, 0, 1));
            assert_eq!(app.unsaved_count(), 2);
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    /// Text of A and whether it has unsaved changes, in front or not.
    fn a_has(app: &App, in_front: bool) -> (String, bool) {
        if in_front { (app.text.clone(), app.dirty()) } else { (app.docs[0].text.clone(), app.docs[0].dirty()) }
    }

    #[test]
    fn text_saved_during_a_turn_isnt_replaced_without_asking() {
        // The person's words reach the file during the turn; the agent then
        // writes a version made from the file as it was before.
        for in_front in [true, false] {
            for (noticed, earlier) in [(true, false), (true, true), (false, false), (false, true)] {
                let case = format!("in front {in_front}, save noticed {noticed}, after another change {earlier}");
                let (dir, ctx, mut app) = asked_about_a("saved-in-turn", true, true);
                let a = dir.join("a.md");
                app.text = "a\nmine\n".into();
                if !in_front {
                    to_b(&ctx, &mut app);
                }
                if earlier {
                    write_file(&ctx, &mut app, &a, "a better\n");
                    assert_eq!(a_has(&app, in_front), ("a\nmine\n".into(), true), "{case}");
                }
                assert_eq!(auto_save(&mut app), 0);
                assert_eq!(std::fs::read_to_string(&a).unwrap(), "a\nmine\n");
                if noticed {
                    app.agent.watch.as_mut().unwrap().modified = None;
                    app.agent_watch_now(&ctx);
                }
                write_file(&ctx, &mut app, &a, "a best\n");
                assert_eq!(a_has(&app, in_front), ("a\nmine\n".into(), true), "{case}: kept, and shown as unsaved");
                let k = last_change(&app);
                assert_eq!(app.agent_accept_label(k).0, "Accept and Replace", "{case}");
                app.agent_edit_decide(&ctx, k, false);
                assert_eq!(std::fs::read_to_string(&a).unwrap(), "a\nmine\n", "{case}: what the person had saved");
                let _ = std::fs::remove_dir_all(&dir);
            }
        }
    }

    #[test]
    fn a_change_sent_from_the_file_doesnt_replace_unsaved_text() {
        // The agent read the file itself (not through MarkCraft), so its
        // version lacks the unsaved line, and sends it through MarkCraft.
        for (in_front, approved) in [(true, false), (false, false), (true, true)] {
            let (dir, ctx, mut app) = asked_about_a("sent-stale", true, !approved);
            app.text = "a\nmine\n".into();
            ask(&ctx, &mut app, true, !approved);
            if !in_front {
                to_b(&ctx, &mut app);
            }
            let (tx, rx) = std::sync::mpsc::channel();
            app.agent_event(&ctx, Ev::WriteDoc { text: "a better\n".into(), approved, reply: tx });
            assert_eq!(a_has(&app, in_front), ("a\nmine\n".into(), true), "in front {in_front}, approved {approved}");
            assert!(!matches!(rx.try_recv(), Ok(Ok(()))), "the agent isn't told it's done");
            // One that read it through MarkCraft still goes straight in.
            let (tx, read) = std::sync::mpsc::channel();
            app.agent_event(&ctx, Ev::ReadDoc { reply: tx });
            assert_eq!(read.try_recv().unwrap(), "a\nmine\n");
            let (tx, rx) = std::sync::mpsc::channel();
            app.agent_event(&ctx, Ev::WriteDoc { text: "a better\nmine\n".into(), approved, reply: tx });
            assert!(rx.try_recv().unwrap().is_ok());
            assert_eq!(a_has(&app, in_front).0, "a better\nmine\n");
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    /// The answer to a change the agent sends: `None` while it waits.
    fn send(ctx: &egui::Context, app: &mut App, ev: impl FnOnce(Sender<Result<(), String>>) -> Ev) -> (Option<bool>, std::sync::mpsc::Receiver<Result<(), String>>) {
        let (tx, rx) = std::sync::mpsc::channel();
        app.agent_event(ctx, ev(tx));
        (rx.try_recv().ok().map(|r| r.is_ok()), rx)
    }

    fn write(text: &str, approved: bool) -> impl FnOnce(Sender<Result<(), String>>) -> Ev {
        let text = text.to_string();
        move |reply| Ev::WriteDoc { text, approved, reply }
    }

    fn edit(base: &str, text: &str) -> impl FnOnce(Sender<Result<(), String>>) -> Ev {
        let (base, text) = (base.to_string(), text.to_string());
        move |reply| Ev::EditDoc { base, text, reply }
    }

    fn read(ctx: &egui::Context, app: &mut App, whole: bool) -> String {
        let (reply, rx) = std::sync::mpsc::channel();
        app.agent_event(ctx, if whole { Ev::ReadDoc { reply } } else { Ev::ReadPart { reply } });
        rx.try_recv().unwrap()
    }

    #[test]
    fn an_agent_that_wasnt_given_the_whole_text_doesnt_replace_it() {
        for how in ["automatic", "approved", "partial read", "local section", "local edit first", "local message lost", "new connection"] {
            println!("{how}");
            let (dir, ctx, mut app) = asked_about_a("not-given", true, how != "approved");
            let local = how.starts_with("local");
            app.auto_save = false;
            app.text = "# One\nmine\n# Two\nlast\n".into();
            app.last_cursor = None;
            app.agent.settings.scope = if how == "local message lost" { Scope::Document } else { Scope::Section };
            ask(&ctx, &mut app, !local, how != "approved");
            let mut mine = app.text.clone();
            match how {
                "partial read" => assert_eq!(read(&ctx, &mut app, false), mine),
                "local edit first" => {
                    // The passage changed isn't the whole text either.
                    let better = mine.replace("last", "end");
                    assert_eq!(send(&ctx, &mut app, edit(&mine, &better)).0, Some(true));
                    mine = better;
                }
                "local message lost" => {
                    app.agent_event(&ctx, Ev::Error("It isn't running.".into()));
                    app.agent.settings.scope = Scope::Section;
                    ask(&ctx, &mut app, false, true);
                }
                "new connection" => {
                    read(&ctx, &mut app, true);
                    app.agent.conn = None;
                    app.agent.busy = false;
                    app.agent_connect(&ctx);
                }
                _ => {}
            }
            let (answer, reply) = send(&ctx, &mut app, write("# One\nbetter\n", how == "approved"));
            assert_eq!((app.text.as_str(), answer), (mine.as_str(), None), "kept, and the agent waits");
            let k = last_change(&app);
            assert_eq!(app.agent_accept_label(k).0, "Accept and Replace");
            assert!(matches!(&app.agent.items[k - 1], Item::Error(t) if t.contains("“a.md” has unsaved changes")), "it's said why");
            app.agent_edit_decide(&ctx, k, true);
            assert_eq!((app.text.as_str(), reply.try_recv().unwrap().is_ok()), ("# One\nbetter\n", true));
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    #[test]
    fn text_typed_after_a_partial_read_is_kept() {
        let (dir, ctx, mut app) = asked_about_a("part-typed", true, true);
        app.text = "a\ntyped\n".into();
        read(&ctx, &mut app, false);
        assert_eq!(send(&ctx, &mut app, write("better\n", false)).0, Some(false));
        assert_eq!((app.text.as_str(), errors(&app)), ("a\ntyped\n", 1));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_agent_that_has_the_text_changes_it_without_a_card() {
        for how in ["saved", "read", "twice", "local whole", "local edit", "windows line endings", "untitled"] {
            println!("{how}");
            let (dir, ctx, mut app) = asked_about_a("given", true, true);
            app.auto_save = false;
            if how == "windows line endings" {
                std::fs::write(dir.join("a.md"), "a\r\n").unwrap();
            } else if how == "untitled" {
                app.new_tab(&ctx, crate::Doc { text: "one\n".into(), ..Default::default() });
                app.agent.conn = None; // a connection of its own
            } else if how != "saved" && how != "twice" {
                app.text = "a\nmine\n".into();
            }
            app.agent.settings.scope = if how == "local whole" { Scope::Document } else { Scope::Section };
            ask(&ctx, &mut app, !how.starts_with("local"), true);
            match how {
                "read" => assert_eq!(read(&ctx, &mut app, true), "a\nmine\n"),
                "twice" => {
                    assert_eq!(send(&ctx, &mut app, write("first\n", false)).0, Some(true));
                    // Also in the next turn.
                    ask(&ctx, &mut app, true, true);
                }
                _ => {}
            }
            let ev = if how == "local edit" { send(&ctx, &mut app, edit("a\nmine\n", "better\nmine\n")) } else { send(&ctx, &mut app, write("better\nmine\n", false)) };
            assert_eq!((app.text.as_str(), ev.0, errors(&app)), ("better\nmine\n", Some(true), 0));
            assert!(!app.agent.items.iter().any(|i| matches!(i, Item::Edit(_))));
            if how == "untitled" {
                let _ = std::fs::remove_dir_all(app.agent_doc_path().parent().unwrap());
            }
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    #[test]
    fn a_change_that_waits_is_answered_when_the_turn_is_stopped() {
        for how in ["stopped", "closed, then stopped", "new connection"] {
            println!("{how}");
            let (dir, ctx, mut app) = asked_about_a("stopped", true, false);
            let (answer, reply) = send(&ctx, &mut app, write("better\n", false));
            assert_eq!(answer, None);
            let k = last_change(&app);
            if how.starts_with("closed") {
                app.close_tab(&ctx, 0);
            }
            if how == "new connection" {
                app.agent.conn = None;
                app.agent.busy = false;
                app.agent_connect(&ctx);
            } else {
                app.agent_stop();
                // Another one before the agent has stopped isn't asked about.
                if how == "stopped" {
                    assert_eq!(send(&ctx, &mut app, write("best\n", false)).0, Some(false));
                }
            }
            assert!(reply.try_recv().unwrap().is_err());
            assert!(*state(&app, k) == EditState::Rejected && last_change(&app) == k);
            if how != "closed, then stopped" {
                assert_eq!(app.text, "a\n");
            }
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    #[test]
    fn a_reject_never_puts_back_a_text_older_than_the_last_save() {
        let (dir, ctx, mut app) = asked_about_a("older", true, true);
        let a = dir.join("a.md");
        app.text = "a\nmine\n".into();
        write_file(&ctx, &mut app, &a, "better\n");
        let first = last_change(&app);
        assert_eq!(auto_save(&mut app), 0);
        // The same change again, over what was saved.
        write_file(&ctx, &mut app, &a, "better\n");
        let second = last_change(&app);
        assert_ne!(first, second);
        app.agent_edit_decide(&ctx, first, false);
        assert_eq!(std::fs::read_to_string(&a).unwrap(), "better\n", "not the oldest text");
        app.agent_edit_decide(&ctx, second, false);
        assert_eq!(std::fs::read_to_string(&a).unwrap(), "a\nmine\n");
        assert_eq!((app.text.as_str(), app.dirty()), ("a\nmine\n", false));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn what_a_card_says_is_true() {
        // Auto Save already failed on this text, so it won't write it.
        let (dir, ctx, mut app) = asked_about_a("true", true, true);
        let a = dir.join("a.md");
        app.text = "a\nmine\n".into();
        crate::lock_file(&a, true);
        assert_eq!(auto_save(&mut app), 1);
        crate::lock_file(&a, false);
        write_file(&ctx, &mut app, &a, "better\n");
        let k = last_change(&app);
        assert!(matches!(&app.agent.items[k - 1], Item::Error(t) if t.contains("until you save yours")));
        // Typed and saved since: Reject has no file to put back.
        app.text = "a\nmine, more\n".into();
        assert_eq!(auto_save(&mut app), 0);
        app.agent_edit_decide(&ctx, k, true);
        assert!(matches!(app.agent.items.last(), Some(Item::Error(t)) if t.ends_with("Choose Reject to dismiss it.")));
        app.agent_edit_decide(&ctx, k, false);
        assert_eq!(std::fs::read_to_string(&a).unwrap(), "a\nmine, more\n");
        let _ = std::fs::remove_dir_all(&dir);
        // Automatic edits off: the card warns too.
        let (dir, ctx, mut app) = asked_about_a("true", true, false);
        app.text = "a\nmine\n".into();
        ask(&ctx, &mut app, true, false);
        send(&ctx, &mut app, write("better\n", false));
        assert_eq!(app.agent_accept_label(last_change(&app)).0, "Accept and Replace");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn dropped_words_are_noticed() {
        for (known, now, new, drops) in [
            ("a\n", "a\n", "b\n", false),
            ("a\n", "b\n", "b\n", false),
            ("a\n", "a\nmine\n", "a best\n", true),
            ("a\n", "a\nmine\n", "a best\nmine\n", false),
            ("a\n", "a\nmine\n", "a best\nmines\n", true),
            ("a b\n", "a new b\n", "a new c\n", false),
            // The same word elsewhere isn't the person's.
            ("one two\n", "one the two\n", "one two the end\n", true),
            ("the cats. x the cat\n", "the cats. x the cats\n", "the cats. y\n", true),
            // A letter added counts as the whole word.
            ("a cat\n", "a cats\n", "a cat, its\n", true),
            // Words taken out or replaced: can't tell, so ask.
            ("a b c\n", "a c\n", "a b c d\n", true),
            ("a b c\n", "a x c\n", "a x c d\n", true),
            ("", "mine\n", "other\n", true),
            ("héé\n", "héé ünd\n", "héé ünd é\n", false),
            ("a\r\n", "a\n", "b\r\n", false),
            // The same two words, but added elsewhere.
            ("it is here. it is there\n", "it is not here. it is there\n", "it is here. it is not there\n", true),
            // The word added is the one next to it once more.
            ("very good\n", "very very good\n", "very good, very\n", true),
            // At the end of a sentence that is another now.
            ("a cat sat\n", "a cat sat down\n", "a cat fell down\n", true),
            // Still where it was, among other changes.
            ("it is here. it is there\n", "it is not here. it is there\n", "it is not here. It was not there\n", false),
        ] {
            assert_eq!(drops_words(Some(known), now, new), drops, "{known:?} {now:?} {new:?}");
        }
        assert!(drops_words(None, "a\n", "b\n"));
    }

    /// A small program that speaks to MarkCraft as a real agent does.
    #[cfg(unix)]
    #[test]
    fn a_real_connection_doesnt_hang_while_a_change_waits() {
        for (how, then) in [("answers", "while read -r l; do case \"$l\" in *'\"id\":101'*) printf '%s\n' \"$l\" > \"$2\"; printf '%s\n' '{\"id\":3,\"result\":{\"stopReason\":\"cancelled\"}}';; esac; done"), ("dies", "exit 0")] {
            println!("{how}");
            let (dir, ctx, mut app) = asked_about_a("real", true, true);
            let (script, log) = (dir.join("agent.sh"), dir.join("log"));
            std::fs::write(
                &script,
                format!(
                    r#"read -r l; printf '%s\n' '{{"id":1,"result":{{}}}}'
read -r l; printf '%s\n' '{{"id":2,"result":{{"sessionId":"s"}}}}'
read -r l; printf '%s\n' '{{"id":100,"method":"fs/read_text_file","params":{{"path":"'"$1"'","line":1,"limit":1}}}}'
read -r l; printf '%s\n' '{{"id":101,"method":"fs/write_text_file","params":{{"path":"'"$1"'","content":"better\n"}}}}'
{then}
"#
                ),
            )
            .unwrap();
            app.auto_save = false;
            app.text = "a\nmine\n".into();
            let def = &mut app.agent.settings.agents[0];
            def.command = "/bin/sh".into();
            def.args = [&script, &dir.join("a.md"), &log].map(|p| p.to_string_lossy().into_owned()).to_vec();
            app.agent.conn = None;
            app.agent.busy = false;
            app.agent_say(&ctx, "Improve this");
            let until = |app: &mut App, done: &dyn Fn(&App) -> bool| {
                let start = Instant::now();
                while !done(app) {
                    assert!(start.elapsed() < Duration::from_secs(30), "{how}: it hangs");
                    app.agent_poll(&ctx);
                    std::thread::sleep(Duration::from_millis(5));
                }
            };
            until(&mut app, &|app| app.agent.items.iter().any(|i| matches!(i, Item::Edit(_))));
            assert_eq!(app.text, "a\nmine\n");
            app.agent_stop();
            until(&mut app, &|app| !app.agent.busy);
            assert_eq!(app.text, "a\nmine\n");
            if how == "answers" {
                assert!(std::fs::read_to_string(&log).unwrap().contains("nothing was changed"), "the agent is told");
            }
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    #[test]
    fn a_local_model_given_only_a_part_doesnt_replace_a_saved_document() {
        // It can't read the file by itself: a saved text isn't one it has.
        for scope in [Scope::Selection, Scope::Section] {
            let (dir, ctx, mut app) = asked_about_a("part-saved", false, true);
            let all = "# One\nfirst words\n# Two\nlast words\n";
            app.text = all.into();
            assert_eq!(auto_save(&mut app), 0);
            app.agent.aim.knows.clear(); // a new session
            app.last_selection = Some((app.editor_ids()[0], 0, 17));
            app.last_cursor = None;
            app.agent.settings.scope = scope;
            ask(&ctx, &mut app, false, true);
            let (answer, _reply) = send(&ctx, &mut app, write("# One\nbetter words\n", false));
            assert_eq!((app.text.as_str(), answer), (all, None));
            // Once it has read all of it, it goes straight in.
            read(&ctx, &mut app, true);
            let better = "# One\nbetter words\n# Two\nlast words\n";
            assert_eq!(send(&ctx, &mut app, write(better, false)).0, Some(true));
            assert_eq!(app.text, better);
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    #[test]
    fn a_local_model_doesnt_know_a_text_from_a_turn_that_failed_or_was_stopped() {
        for end in [Ev::Done("cancelled".into()), Ev::Error("refused".into())] {
            let (dir, ctx, mut app) = asked_about_a("forgets", false, true);
            let all = "first words\nlast words\n";
            app.text = all.into();
            app.agent_event(&ctx, Ev::Done("end_turn".into()));
            ask(&ctx, &mut app, false, true);
            app.agent_event(&ctx, end);
            // The next message has only a part: a whole new text has to ask.
            app.last_selection = Some((app.editor_ids()[0], 0, 5));
            app.agent.settings.scope = Scope::Selection;
            ask(&ctx, &mut app, false, true);
            let (answer, _reply) = send(&ctx, &mut app, write("better\n", false));
            assert_eq!((app.text.as_str(), answer), (all, None));
            assert!(app.agent.items.iter().any(|i| matches!(i, Item::User(_))), "what the person wrote stays");
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    #[test]
    fn a_conversation_that_was_refused_goes_on_after_a_restart() {
        in_own_home("a_conversation_that_was_refused_goes_on_after_a_restart", |agents, sessions| {
            const HELLO: &str = "data: {\"choices\":[{\"delta\":{\"content\":\"Hello\"}}]}\n\ndata: [DONE]\n\n";
            const NO: (&str, &str) = ("400 Bad Request", r#"{"error":{"message":"maximum context length is 24576 tokens, you requested 31204 tokens"}}"#);
            let (url, asked) = agent::tests::chat_server(&[NO, ("200 OK", HELLO), ("200 OK", HELLO)]);
            let list = serde_json::json!({ "offered": ["MTPLX"], "agents": [{ "name": "My box", "kind": "local", "url": url, "model": "q" }] });
            std::fs::write(agents, list.to_string()).unwrap();
            let ctx = egui::Context::default();
            let say = |app: &mut App, text: &str| {
                app.agent_say(&ctx, text);
                let start = Instant::now();
                while app.agent.busy {
                    assert!(start.elapsed() < Duration::from_secs(30));
                    app.agent_poll(&ctx);
                    std::thread::sleep(Duration::from_millis(5));
                }
                asked.recv().unwrap()["messages"].to_string()
            };
            let mut app = started();
            assert!(say(&mut app, "LONG").contains("LONG"));
            assert!(shown_words(&mut app).contains("too long for this model"));
            // In the same run, and after a restart.
            for app in [&mut app, &mut started()] {
                assert!(shown_words(app).contains("LONG"), "the person still sees it");
                let sent = say(app, "short");
                assert!(sent.contains("short") && !sent.contains("LONG"), "{sent}");
                assert!(matches!(app.agent.items.last(), Some(Item::Agent(t)) if t == "Hello"));
            }
            assert!(std::fs::read_to_string(sessions).unwrap().contains("LONG"));
        });
    }

    #[test]
    fn a_saved_document_is_unsaved_while_a_change_to_its_file_waits() {
        // Automatic edits off: the file has the agent's version already.
        for accept in [true, false] {
            let (dir, ctx, mut app) = asked_about_a("asks-mark", true, false);
            let a = dir.join("a.md");
            write_file(&ctx, &mut app, &a, "better\n");
            assert_eq!((app.text.as_str(), app.dirty()), ("a\n", true));
            let k = last_change(&app);
            app.agent_edit_decide(&ctx, k, accept);
            let text = if accept { "better\n" } else { "a\n" };
            assert_eq!((app.text.as_str(), app.dirty()), (text, false));
            assert_eq!(std::fs::read_to_string(&a).unwrap(), text);
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    #[test]
    fn a_change_to_the_file_just_before_the_agent_fails_is_noticed() {
        let (dir, ctx, mut app) = asked_about_a("fails", true, true);
        let a = dir.join("a.md");
        app.text = "a\nmine\n".into();
        assert_eq!(auto_save(&mut app), 0);
        std::fs::write(&a, "better\n").unwrap();
        app.agent_event(&ctx, Ev::Error("The agent stopped.".into()));
        assert_eq!((app.text.as_str(), app.dirty()), ("a\nmine\n", true));
        let k = last_change(&app);
        app.agent_edit_decide(&ctx, k, false);
        assert_eq!(std::fs::read_to_string(&a).unwrap(), "a\nmine\n");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_answer_made_from_an_earlier_message_is_noticed() {
        // (name, the file now, the agent's version, whether it asks)
        for (case, now, new, asks) in [
            ("older copy", "a\nmine words\n", "a better\n", true),
            ("polished", "a\nmine words\n", "a\nmy own words\n", false),
            ("kept", "a\nmine words\n", "a better\nmine words\n", false),
            ("line changed, older copy", "b\n", "a\nmore\n", true),
            ("line changed, polished", "b\n", "c\n", false),
        ] {
            for direct in [true, false] {
                let (dir, ctx, mut app) = asked_about_a("earlier", true, true);
                app.agent_event(&ctx, Ev::Done("end_turn".into()));
                app.text = now.into();
                assert_eq!(auto_save(&mut app), 0);
                ask(&ctx, &mut app, true, true);
                if direct {
                    write_file(&ctx, &mut app, &dir.join("a.md"), new);
                } else {
                    send(&ctx, &mut app, write(new, false));
                }
                assert_eq!(app.text, if asks { now } else { new }, "{case}, directly {direct}");
                let _ = std::fs::remove_dir_all(&dir);
            }
        }
    }

    #[test]
    fn whitespace_alone_asks_only_where_it_can_matter() {
        for (known, now, asks) in [
            ("a\nb\n", "a\nb\n\n", false),
            ("a\nb\n", "a\n\nb\n", false),
            ("a\nb\n", "\n\na\nb\n", false),
            ("a\nb", "a\nb\n", false),
            ("a\nb\n", "a \nb\n", false),
            // A line break, indentation (code, or a list's level), a split line.
            ("a\nb\n", "a  \nb\n", true),
            ("a \nb\n", "a  \nb\n", true),
            ("a\nb\n", "a\n    b\n", true),
            ("a\nb\n", "a\n\tb\n", true),
            ("ab\n", "a\nb\n", true),
            ("ab\n", "a b\n", true),
        ] {
            assert_eq!(drops_words(Some(known), now, "better\n"), asks, "{known:?} {now:?}");
        }
        // Enter pressed at the end while the agent works.
        let (dir, ctx, mut app) = asked_about_a("blank", true, true);
        app.text = "a\n\n".into();
        assert_eq!(auto_save(&mut app), 0);
        write_file(&ctx, &mut app, &dir.join("a.md"), "better\n");
        assert_eq!((app.text.as_str(), app.dirty(), errors(&app)), ("better\n", false, 0));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn auto_save_leaves_a_file_alone_while_the_agent_works_on_it() {
        // The agent writes the file itself, three times, each from the last;
        // Auto Save runs in between (typing stopped long ago).
        for (accept, in_front) in [(true, true), (true, false), (false, true), (false, false)] {
            println!("accept {accept}, in front {in_front}");
            let (dir, ctx, mut app) = asked_about_a("held", true, false);
            let a = dir.join("a.md");
            if !in_front {
                to_b(&ctx, &mut app);
            }
            let mut cards = Vec::new();
            for add in ["one\n", "two\n", "three\n"] {
                let text = std::fs::read_to_string(&a).unwrap() + add;
                write_file(&ctx, &mut app, &a, &text);
                cards.push(last_change(&app));
                assert_eq!(auto_save(&mut app), 0);
                assert_eq!(std::fs::read_to_string(&a).unwrap(), text, "the agent's next change builds on it");
            }
            assert_eq!(a_has(&app, in_front), ("a\n".into(), true));
            // The turn is over: the document is saved again as usual.
            app.agent_event(&ctx, Ev::Done("end_turn".into()));
            assert_eq!(auto_save(&mut app), 0);
            assert_eq!(std::fs::read_to_string(&a).unwrap(), "a\n");
            for k in cards {
                app.agent_edit_decide(&ctx, k, accept);
                assert_eq!(auto_save(&mut app), 0);
                assert!(*state(&app, k) != EditState::Waiting);
            }
            let text = if accept { "a\none\ntwo\nthree\n" } else { "a\n" };
            assert_eq!(a_has(&app, in_front), (text.into(), false));
            assert_eq!(std::fs::read_to_string(&a).unwrap(), text);
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    #[test]
    fn words_typed_while_a_change_waits_are_still_auto_saved() {
        let (dir, ctx, mut app) = asked_about_a("held-typed", true, false);
        let a = dir.join("a.md");
        write_file(&ctx, &mut app, &a, "a\none\n");
        app.text = "a\nmine\n".into();
        assert_eq!(auto_save(&mut app), 0);
        assert_eq!(std::fs::read_to_string(&a).unwrap(), "a\nmine\n");
        assert!(!app.dirty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_file_the_agent_opened_is_changed_only_once_it_has_read_it() {
        let (dir, ctx, mut app) = asked_about_a("opened", false, true);
        std::fs::write(dir.join("c.md"), "sea\n").unwrap();
        app.agent_action(&ctx, "open_file", &dir.join("c.md").to_string_lossy()).unwrap();
        // Not read yet: it waits for an answer, about the file just opened.
        let (answer, _reply) = send(&ctx, &mut app, write("lake\n", false));
        assert_eq!((app.text.as_str(), answer), ("sea\n", None));
        assert_eq!(app.agent_accept_label(last_change(&app)).0, "Accept and Replace");
        assert_eq!(read(&ctx, &mut app, true), "sea\n");
        assert_eq!(send(&ctx, &mut app, write("ocean\n", false)).0, Some(true));
        assert_eq!(app.text, "ocean\n");
        assert_eq!(std::fs::read_to_string(dir.join("a.md")).unwrap(), "a\n");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn auto_save_goes_on_when_the_agent_is_no_longer_at_work() {
        for shown in [true, false] {
            for how in ["stopped", "failed", "connection lost", "another connection", "session deleted"] {
                println!("session shown {shown}, {how}");
                let (dir, ctx, mut app) = asked_about_a("held-until", true, false);
                let a = dir.join("a.md");
                write_file(&ctx, &mut app, &a, "a\none\n");
                let k = last_change(&app);
                if !shown {
                    app.agent.new_session();
                }
                assert_eq!(auto_save(&mut app), 0);
                assert_eq!(std::fs::read_to_string(&a).unwrap(), "a\none\n", "left alone during the turn");
                app.agent.switch_to(0);
                match how {
                    "stopped" => app.agent_stop(), // and the agent never answers
                    "failed" => app.agent_event(&ctx, Ev::Error("The agent stopped.".into())),
                    "connection lost" => app.agent_event(&ctx, Ev::Status { connected: false, note: "Claude Code stopped.".into() }),
                    "another connection" => app.agent.conn = None,
                    _ => app.agent.delete_session(),
                }
                if !shown && how != "session deleted" {
                    app.agent.switch_to(1);
                }
                assert_eq!(auto_save(&mut app), 0);
                assert_eq!(std::fs::read_to_string(&a).unwrap(), "a\n");
                assert!(!app.dirty());
                // The card can still be decided.
                if how != "session deleted" {
                    app.agent.switch_to(0);
                    app.agent_edit_decide(&ctx, k, true);
                    assert_eq!(auto_save(&mut app), 0);
                    assert_eq!(std::fs::read_to_string(&a).unwrap(), "a\none\n");
                }
                let _ = std::fs::remove_dir_all(&dir);
            }
        }
    }

    #[test]
    fn accepting_during_the_turn_leaves_the_agents_next_change_in_the_file() {
        let (dir, ctx, mut app) = asked_about_a("held-accept", true, false);
        let a = dir.join("a.md");
        write_file(&ctx, &mut app, &a, "a\none\n");
        let first = last_change(&app);
        write_file(&ctx, &mut app, &a, "a\none\ntwo\n");
        let second = last_change(&app);
        app.agent_edit_decide(&ctx, first, true);
        assert_eq!(auto_save(&mut app), 0);
        assert_eq!((app.text.as_str(), std::fs::read_to_string(&a).unwrap().as_str()), ("a\none\n", "a\none\ntwo\n"));
        app.agent_edit_decide(&ctx, second, true);
        assert_eq!((app.text.as_str(), app.dirty()), ("a\none\ntwo\n", false));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_card_that_says_auto_save_writes_your_text_is_true_during_the_turn() {
        // A change that keeps the person's words waits; then auto-accept is
        // turned on, and the next change drops them.
        let (dir, ctx, mut app) = asked_about_a("held-true", true, false);
        let a = dir.join("a.md");
        app.text = "a\nmine\n".into();
        write_file(&ctx, &mut app, &a, "a best\nmine\n");
        app.agent.settings.auto_edits = true;
        write_file(&ctx, &mut app, &a, "a better\n");
        let k = last_change(&app);
        assert!(matches!(&app.agent.items[k - 1], Item::Error(t) if t.contains("until Auto Save writes your text to it")));
        assert_eq!(auto_save(&mut app), 0);
        assert_eq!(std::fs::read_to_string(&a).unwrap(), "a\nmine\n");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// As [`asked_about_a`], with a file (and so a document) that has `raw`.
    fn asked_about(name: &str, raw: &str, auto: bool) -> (PathBuf, egui::Context, App) {
        let (dir, ctx, mut app) = asked_about_a(name, true, auto);
        let a = dir.join("a.md");
        std::fs::write(&a, raw).unwrap();
        app.load(&a);
        ask(&ctx, &mut app, true, auto);
        (dir, ctx, app)
    }

    fn done(ctx: &egui::Context, app: &mut App) {
        app.agent_event(ctx, Ev::Done("end_turn".into()));
    }

    fn notes(app: &App) -> usize {
        app.agent.items.iter().filter(|i| matches!(i, Item::Note(_))).count()
    }

    #[test]
    fn what_an_assistant_sends_is_saved_with_the_documents_line_endings() {
        for (raw, sent, want) in [
            ("a\r\nb\r\n", "a\r\nbetter\r\n", "a\r\nbetter\r\n"),
            ("a\r\nb\r\n", "a\nbetter\n", "a\r\nbetter\r\n"),
            ("a\nb\n", "a\r\nbetter\r\n", "a\nbetter\n"),
            ("a\r\nb\nc\r\n", "a\nb\nbetter\n", "a\r\nb\nbetter\r\n"),
        ] {
            for auto in [true, false] {
                println!("{raw:?} {sent:?} {auto}");
                let (dir, ctx, mut app) = asked_about("sent-endings", raw, auto);
                let a = dir.join("a.md");
                assert_eq!((read(&ctx, &mut app, true), read(&ctx, &mut app, false)), (raw.replace("\r\n", "\n"), raw.replace("\r\n", "\n")));
                let (answer, _reply) = send(&ctx, &mut app, write(sent, false));
                assert_eq!(answer, auto.then_some(true));
                if !auto {
                    let k = last_change(&app);
                    app.agent_edit_decide(&ctx, k, true);
                }
                assert_eq!((app.text.as_str(), app.dirty()), (&*want.replace("\r\n", "\n"), true));
                assert_eq!(app.agent_action(&ctx, "save_document", "").unwrap(), "Saved.");
                assert_eq!(std::fs::read_to_string(&a).unwrap(), want);
                assert!(!app.dirty());
                let _ = std::fs::remove_dir_all(&dir);
            }
        }
        // The document was closed: read from its file, the same way.
        let (dir, ctx, mut app) = asked_about("sent-closed", "a\r\nb\r\n", true);
        app.agent.aim.conn = (dir.join("a.md"), app.draft_id);
        app.close_tab(&ctx, 0);
        assert_eq!(read(&ctx, &mut app, true), "a\nb\n");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_assistant_that_writes_the_file_never_puts_a_carriage_return_in_the_document() {
        for (raw, theirs, want) in [
            // It keeps the line endings, changes all of them, or only some.
            ("a\r\nb\r\nc\r\n", "a\r\nbetter\r\nc\r\n", "a\r\nbetter\r\nc\r\n"),
            ("a\r\nb\r\nc\r\n", "a\nbetter\nc\n", "a\r\nbetter\r\nc\r\n"),
            ("a\r\nb\r\nc\r\n", "a\r\nbetter\nc\r\n", "a\r\nbetter\r\nc\r\n"),
            ("a\nb\nc\n", "a\r\nbetter\r\nc\r\n", "a\nbetter\nc\n"),
        ] {
            for how in ["automatic", "accepted during the turn", "accepted later", "rejected", "rejected later", "in another tab"] {
                println!("{raw:?} {theirs:?} {how}");
                let auto = how == "automatic" || how == "in another tab";
                let (dir, ctx, mut app) = asked_about("wrote-endings", raw, auto);
                let a = dir.join("a.md");
                if how == "in another tab" {
                    app.switch_tab(&ctx, 1);
                }
                write_file(&ctx, &mut app, &a, theirs);
                assert_eq!(errors(&app), 0);
                assert_eq!(std::fs::read_to_string(&a).unwrap(), theirs, "left alone while the agent works");
                if how.ends_with("later") {
                    done(&ctx, &mut app);
                }
                if !auto {
                    let k = last_change(&app);
                    let Item::Edit(e) = &app.agent.items[k] else { unreachable!() };
                    let changed = |l: &&agent::DiffLine| !matches!(l, agent::DiffLine::Same(_) | agent::DiffLine::Gap(_));
                    assert_eq!(e.lines.iter().filter(changed).count(), 2, "one line changed: {:?}", e.lines);
                    app.agent_edit_decide(&ctx, k, how.starts_with("accepted"));
                }
                if !how.ends_with("later") {
                    done(&ctx, &mut app);
                }
                app.switch_tab(&ctx, 0);
                let want = if how.starts_with("rejected") { raw } else { want };
                assert_eq!((app.text.as_str(), app.dirty(), errors(&app)), (&*want.replace("\r\n", "\n"), false, 0));
                assert_eq!(std::fs::read_to_string(&a).unwrap(), want);
                // It's said when MarkCraft put them back.
                assert_eq!(notes(&app), usize::from(!how.starts_with("rejected") && theirs != want));
                app.text.push_str("mine\n");
                assert!(app.save());
                let end = if raw.contains('\r') { "mine\r\n" } else { "mine\n" };
                assert_eq!(std::fs::read_to_string(&a).unwrap(), format!("{want}{end}"));
                let _ = std::fs::remove_dir_all(&dir);
            }
        }
    }

    #[test]
    fn a_reject_puts_back_every_byte() {
        for raw in ["a\r\nb\r\n", "a\r\nb\nc\r\nd", "\u{feff}a\rb\r\nc"] {
            println!("{raw:?}");
            let (dir, ctx, mut app) = asked_about("reject-endings", raw, false);
            let a = dir.join("a.md");
            write_file(&ctx, &mut app, &a, "better\n");
            app.agent_edit_decide(&ctx, last_change(&app), false);
            assert_eq!(std::fs::read_to_string(&a).unwrap(), raw);
            // Saved during the turn: that's what is put back.
            app.text.insert_str(0, "mine\n");
            assert_eq!(auto_save(&mut app), 0);
            let saved = std::fs::read_to_string(&a).unwrap();
            assert_eq!(saved, format!("mine\r\n{raw}"));
            write_file(&ctx, &mut app, &a, "mine\nbetter\n");
            app.agent_edit_decide(&ctx, last_change(&app), false);
            assert_eq!(std::fs::read_to_string(&a).unwrap(), saved);
            assert_eq!((app.dirty(), errors(&app)), (false, 0));
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    #[test]
    fn unsaved_words_are_kept_when_the_line_endings_change_too() {
        let (dir, ctx, mut app) = asked_about("unsaved-endings", "a\r\nb\r\n", true);
        let a = dir.join("a.md");
        app.auto_save = false;
        app.text = "a\nb\nmine\n".into();
        // It has these words, so it goes straight in.
        write_file(&ctx, &mut app, &a, "a\r\nbetter\r\nmine\r\n");
        assert_eq!((app.text.as_str(), app.dirty(), errors(&app)), ("a\nbetter\nmine\n", false, 0));
        app.text.push_str("more\n");
        write_file(&ctx, &mut app, &a, "a\nbest\nmine\n");
        assert_eq!((app.text.as_str(), app.dirty(), errors(&app)), ("a\nbetter\nmine\nmore\n", true, 1));
        done(&ctx, &mut app);
        assert_eq!(std::fs::read_to_string(&a).unwrap(), "a\nbest\nmine\n", "undecided: the file is left alone");
        app.agent_edit_decide(&ctx, last_change(&app), true);
        assert_eq!((app.text.as_str(), app.dirty()), ("a\nbest\nmine\n", false));
        assert_eq!(std::fs::read_to_string(&a).unwrap(), "a\r\nbest\r\nmine\r\n");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn line_endings_changed_before_the_assistant_was_asked_arent_changed_back() {
        let (dir, ctx, mut app) = asked_about("before-endings", "a\nb\n", true);
        let a = dir.join("a.md");
        done(&ctx, &mut app);
        std::fs::write(&a, "a\r\nb\r\n").unwrap();
        ask(&ctx, &mut app, true, true);
        write_file(&ctx, &mut app, &a, "a\r\nbetter\r\n");
        done(&ctx, &mut app);
        assert_eq!((app.text.as_str(), app.dirty(), notes(&app)), ("a\nbetter\n", false, 0));
        assert_eq!(std::fs::read_to_string(&a).unwrap(), "a\r\nbetter\r\n");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_assistant_that_changes_only_the_line_endings_keeps_its_change() {
        for (raw, theirs) in [("a\r\nb\r\n", "a\nb\n"), ("a\nb\n", "a\r\nb\r\n"), ("a\r\nb\n", "a\r\nb\r\n")] {
            let (dir, ctx, mut app) = asked_about("only-endings", raw, false);
            let a = dir.join("a.md");
            write_file(&ctx, &mut app, &a, theirs);
            assert!(!app.agent.items.iter().any(|i| matches!(i, Item::Edit(_))), "nothing to decide");
            done(&ctx, &mut app);
            assert_eq!((app.text.as_str(), app.dirty(), errors(&app)), ("a\nb\n", false, 0));
            assert_eq!(std::fs::read_to_string(&a).unwrap(), theirs);
            app.text.push_str("c\n");
            assert!(app.save());
            assert_eq!(std::fs::read_to_string(&a).unwrap(), if theirs.contains('\r') { "a\r\nb\r\nc\r\n" } else { "a\nb\nc\n" });
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    #[test]
    fn putting_line_endings_back_never_replaces_newer_text() {
        for how in ["typed", "file changed since", "saved under another name"] {
            println!("{how}");
            let (dir, ctx, mut app) = asked_about("newer-endings", "a\r\nb\r\n", true);
            let a = dir.join("a.md");
            app.auto_save = false;
            write_file(&ctx, &mut app, &a, "a\nbetter\n");
            match how {
                "typed" => app.text.push_str("mine\n"),
                // (Not noticed yet: it's the same moment for the clock.)
                "file changed since" => {
                    std::fs::write(&a, "a\nbest\n").unwrap();
                    app.agent.watch.as_mut().unwrap().modified = std::fs::metadata(&a).and_then(|m| m.modified()).ok();
                }
                _ => app.write_to(&dir.join("c.md")).unwrap(),
            }
            done(&ctx, &mut app);
            // (Its line endings may be put back, but not its text.)
            assert_eq!(plain(&std::fs::read_to_string(&a).unwrap()), if how == "file changed since" { "a\nbest\n" } else { "a\nbetter\n" });
            assert_eq!(errors(&app), 0);
            if how == "typed" {
                assert!(app.dirty());
                assert!(app.save());
                assert_eq!(std::fs::read_to_string(&a).unwrap(), "a\r\nbetter\r\nmine\r\n");
            } else if how == "saved under another name" {
                assert_eq!(std::fs::read_to_string(dir.join("c.md")).unwrap(), "a\r\nbetter\r\n");
            }
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    #[test]
    fn line_endings_wait_for_the_last_agent_at_work_on_the_file() {
        let (dir, ctx, mut app) = asked_about("two-agents", "a\r\nb\r\n", true);
        let a = dir.join("a.md");
        app.agent.new_session();
        ask(&ctx, &mut app, true, true);
        app.agent.switch_to(0);
        write_file(&ctx, &mut app, &a, "a\nbetter\n");
        done(&ctx, &mut app);
        assert_eq!(std::fs::read_to_string(&a).unwrap(), "a\nbetter\n", "the other one is at work");
        app.agent.switch_to(1);
        done(&ctx, &mut app);
        assert_eq!(std::fs::read_to_string(&a).unwrap(), "a\r\nbetter\r\n");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_document_saved_under_another_name_keeps_its_line_endings_when_the_old_file_changes() {
        let (dir, ctx, mut app) = asked_about("renamed-endings", "a\r\nb\r\n", true);
        app.write_to(&dir.join("c.md")).unwrap();
        write_file(&ctx, &mut app, &dir.join("a.md"), "a\nb\n");
        done(&ctx, &mut app);
        assert!(app.save());
        assert_eq!(std::fs::read_to_string(dir.join("c.md")).unwrap(), "a\r\nb\r\n");
        assert_eq!(std::fs::read_to_string(dir.join("a.md")).unwrap(), "a\nb\n");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn two_changes_to_a_windows_file_can_be_accepted_one_after_the_other() {
        let (dir, ctx, mut app) = asked_about("two-changes", "a\r\nb\r\n", false);
        let a = dir.join("a.md");
        write_file(&ctx, &mut app, &a, "a\r\nbetter\r\n");
        let first = last_change(&app);
        write_file(&ctx, &mut app, &a, "a\r\nbest\r\n");
        let second = last_change(&app);
        app.agent_edit_decide(&ctx, first, true);
        assert_eq!(app.text, "a\nbetter\n");
        // Auto Save leaves the agent's second change alone.
        assert_eq!(auto_save(&mut app), 0);
        assert_eq!(std::fs::read_to_string(&a).unwrap(), "a\r\nbest\r\n");
        app.agent_edit_decide(&ctx, second, true);
        done(&ctx, &mut app);
        assert_eq!((app.text.as_str(), app.dirty(), errors(&app)), ("a\nbest\n", false, 0));
        assert_eq!(std::fs::read_to_string(&a).unwrap(), "a\r\nbest\r\n");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn line_endings_are_put_back_however_the_turn_ends() {
        for how in ["stopped", "the agent quit", "in a session behind", "the file can't be written"] {
            println!("{how}");
            let (dir, ctx, mut app) = asked_about("ended-endings", "a\r\nb\r\n", true);
            let a = dir.join("a.md");
            write_file(&ctx, &mut app, &a, "a\nbetter\n");
            let before = errors(&app);
            match how {
                "stopped" => {
                    app.agent_stop();
                    app.agent_event(&ctx, Ev::Done("cancelled".into()));
                }
                "the agent quit" => app.agent_event(&ctx, Ev::Error("the agent stopped".into())),
                "in a session behind" => {
                    app.agent.new_session();
                    app.agent.switch_to(0);
                    done(&ctx, &mut app);
                }
                _ => {
                    crate::lock_file(&a, true);
                    done(&ctx, &mut app);
                    crate::lock_file(&a, false);
                    // Said once, and the document still has its own.
                    assert_eq!((errors(&app), notes(&app)), (before + 1, 0));
                    assert_eq!(std::fs::read_to_string(&a).unwrap(), "a\nbetter\n");
                    assert!(app.save());
                }
            }
            assert_eq!(std::fs::read_to_string(&a).unwrap(), "a\r\nbetter\r\n");
            assert_eq!((app.text.as_str(), app.dirty()), ("a\nbetter\n", false));
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    /// An edit, and then a formatter run on the file (or the other way round).
    #[test]
    fn a_reject_puts_back_the_line_endings_an_assistant_changed_in_a_step_of_their_own() {
        let raw = "a\r\nb\r\n";
        for (first, then) in [("a\r\nbetter\r\n", "a\nbetter\n"), ("a\nb\n", "a\nbetter\n")] {
            for during in [true, false] {
                println!("{first:?} {then:?}, during the turn {during}");
                let (dir, ctx, mut app) = asked_about("reject-steps", raw, false);
                let a = dir.join("a.md");
                write_file(&ctx, &mut app, &a, first);
                write_file(&ctx, &mut app, &a, then);
                if !during {
                    done(&ctx, &mut app);
                }
                while let Some(k) = app.agent.items.iter().rposition(|i| matches!(i, Item::Edit(e) if e.state == EditState::Waiting)) {
                    app.agent_edit_decide(&ctx, k, false);
                }
                if during {
                    done(&ctx, &mut app);
                }
                assert_eq!(std::fs::read_to_string(&a).unwrap(), raw, "what was last saved");
                app.text.push_str("c\n");
                assert!(app.save());
                assert_eq!(std::fs::read_to_string(&a).unwrap(), "a\r\nb\r\nc\r\n");
                let _ = std::fs::remove_dir_all(&dir);
            }
        }
    }

    #[test]
    fn line_endings_changed_in_a_step_of_their_own_are_put_back_when_the_text_changed_too() {
        for (first, then) in [("a\r\nbetter\r\n", "a\nbetter\n"), ("a\nb\n", "a\nbetter\n")] {
            println!("{first:?} {then:?}");
            let (dir, ctx, mut app) = asked_about("steps", "a\r\nb\r\n", true);
            let a = dir.join("a.md");
            write_file(&ctx, &mut app, &a, first);
            write_file(&ctx, &mut app, &a, then);
            done(&ctx, &mut app);
            assert_eq!((app.text.as_str(), app.dirty()), ("a\nbetter\n", false));
            assert_eq!(std::fs::read_to_string(&a).unwrap(), "a\r\nbetter\r\n");
            assert_eq!(notes(&app), 1);
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    fn has(p: &Path) -> String {
        std::fs::read_to_string(p).unwrap()
    }

    #[test]
    fn line_endings_are_put_back_when_a_turn_is_cut_short() {
        for how in ["tab closed", "tab reused", "session deleted", "deleted at once", "stopped, no answer", "connection lost", "quit"] {
            println!("{how}");
            let (dir, ctx, mut app) = asked_about("cut-short", "a\r\nb\r\n", true);
            let a = dir.join("a.md");
            write_file(&ctx, &mut app, &a, "a\nbetter\n");
            app.agent_settle(true);
            assert_eq!(has(&a), "a\nbetter\n", "the agent is at work");
            let first = app.agent.items.len();
            match how {
                "tab closed" => app.close_tab(&ctx, 0),
                "tab reused" => {
                    std::fs::write(dir.join("c.md"), "c\n").unwrap();
                    app.load(&dir.join("c.md"));
                }
                "session deleted" => {
                    app.agent.delete_session();
                    app.agent_poll(&ctx);
                }
                "deleted at once" => {
                    // Before its last write is noticed.
                    std::fs::write(&a, "a\nat last, better\n").unwrap();
                    assert!(app.agent_delete_session(&ctx));
                    assert_eq!((app.text.as_str(), app.unsaved_count()), ("a\nat last, better\n", 0));
                    assert_eq!(has(&a), "a\r\nat last, better\r\n");
                }
                "stopped, no answer" => app.agent_stop(),
                "connection lost" => app.agent_event(&ctx, Ev::Status { connected: false, note: "Claude Code stopped.".into() }),
                _ => app.agent.stop_all(),
            }
            // (The others are seen to on the next frame.)
            let deleted = how == "session deleted" || how == "deleted at once";
            if how != "stopped, no answer" && !deleted {
                app.agent_settle(false);
            }
            if how != "deleted at once" {
                assert_eq!(has(&a), "a\r\nbetter\r\n");
            }
            assert_eq!(app.agent.items.iter().skip(if deleted { 0 } else { first }).filter(|i| matches!(i, Item::Note(_))).count(), 1);
            if how == "stopped, no answer" {
                // It writes once more all the same, then says it has stopped.
                write_file(&ctx, &mut app, &a, "a\nbest\n");
                app.agent_settle(false);
                assert_eq!(has(&a), "a\r\nbest\r\n");
                app.agent_event(&ctx, Ev::Done("cancelled".into()));
            }
            if how != "tab closed" && how != "tab reused" {
                app.text.push_str("mine\n");
                assert!(app.save());
                assert!(has(&a).ends_with("t\r\nmine\r\n") || has(&a).ends_with("r\r\nmine\r\n"));
            }
            if deleted || how == "stopped, no answer" {
                assert!(app.agent.due.is_empty(), "nothing left to do");
            }
            let _ = std::fs::remove_dir_all(&dir);
        }
        // A last write that has to be decided is said first. The person's text
        // isn't written, and the file gets its line endings back all the same.
        let (dir, ctx, mut app) = asked_about("cut-short", "a\r\nb\r\n", false);
        let a = dir.join("a.md");
        app.text.push_str("mine\n");
        std::fs::write(&a, "a\nbetter\n").unwrap();
        assert!(!app.agent_delete_session(&ctx));
        assert!(app.agent.confirm_delete && app.agent_undecided(0));
        let said = app.agent_delete_leaves();
        assert!(said.contains("just before it was stopped") && said.contains("“a.md” keeps the assistant's version until"), "{said}");
        assert!(app.agent_delete_session(&ctx));
        assert!(!app.agent.confirm_delete && !app.agent_undecided(0));
        assert_eq!((has(&a).as_str(), app.text.as_str(), app.unsaved_count()), ("a\r\nbetter\r\n", "a\nb\nmine\n", 1));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn typing_during_the_turn_doesnt_keep_line_endings_from_being_put_back() {
        for how in ["undone", "not saved"] {
            let (dir, ctx, mut app) = asked_about("typed-endings", "a\r\nb\r\n", true);
            let a = dir.join("a.md");
            app.auto_save = false;
            write_file(&ctx, &mut app, &a, "a\nbetter\n");
            app.text.push_str("mine\n");
            done(&ctx, &mut app);
            assert_eq!((has(&a).as_str(), app.dirty()), ("a\r\nbetter\r\n", true), "only the file's own text is written");
            if how == "undone" {
                app.text = "a\nbetter\n".into();
                assert!(!app.dirty());
            } else {
                app.saved_text = app.text.clone(); // stands in for Don't Save
                app.close_tab(&ctx, 0);
                app.open_file(&ctx, &a);
                assert_eq!(app.text, "a\nbetter\n");
            }
            ask(&ctx, &mut app, true, true);
            done(&ctx, &mut app);
            assert_eq!(has(&a), "a\r\nbetter\r\n");
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    #[test]
    fn the_next_question_doesnt_take_over_line_endings_still_to_be_put_back() {
        for then in ["asked", "asked while locked", "another saved", "opened again"] {
            println!("{then}");
            let (dir, ctx, mut app) = asked_about("next-question", "a\r\nb\r\n", true);
            let a = dir.join("a.md");
            write_file(&ctx, &mut app, &a, "a\nbetter\n");
            crate::lock_file(&a, true);
            done(&ctx, &mut app);
            app.agent_settle(false);
            assert_eq!((has(&a).as_str(), errors(&app), notes(&app)), ("a\nbetter\n", 1, 0), "said once, and not as done");
            match then {
                "asked while locked" => {
                    ask(&ctx, &mut app, true, true);
                    assert_eq!((errors(&app), notes(&app)), (1, 0));
                    crate::lock_file(&a, false);
                    done(&ctx, &mut app);
                }
                _ => crate::lock_file(&a, false),
            }
            match then {
                "asked" => ask(&ctx, &mut app, true, true),
                "another saved" => app.write_tab(1).unwrap(),
                "opened again" => {
                    app.close_tab(&ctx, 0);
                    app.open_file(&ctx, &a);
                    assert!(app.save());
                }
                _ => {}
            }
            assert_eq!(has(&a), "a\r\nbetter\r\n");
            assert_eq!(notes(&app), usize::from(then != "opened again"), "an ordinary save needs no note");
            let _ = std::fs::remove_dir_all(&dir);
        }
        // From a second session, while the first is at work.
        let (dir, ctx, mut app) = asked_about("next-session", "a\r\nb\r\n", true);
        let a = dir.join("a.md");
        write_file(&ctx, &mut app, &a, "a\nbetter\n");
        app.agent.new_session();
        ask(&ctx, &mut app, true, true);
        done(&ctx, &mut app);
        assert_eq!(has(&a), "a\nbetter\n");
        app.agent.switch_to(0);
        done(&ctx, &mut app);
        assert_eq!(has(&a), "a\r\nbetter\r\n");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn line_endings_still_to_be_put_back_leave_newer_text_alone() {
        let (dir, ctx, mut app) = asked_about("newer-text", "a\r\nb\r\n", true);
        let a = dir.join("a.md");
        write_file(&ctx, &mut app, &a, "a\nbetter\n");
        crate::lock_file(&a, true);
        done(&ctx, &mut app);
        crate::lock_file(&a, false);
        std::fs::write(&a, "someone else's\n").unwrap();
        app.write_tab(1).unwrap();
        ask(&ctx, &mut app, true, true);
        assert_eq!((has(&a).as_str(), notes(&app)), ("someone else's\n", 0));
        done(&ctx, &mut app);
        assert!(app.save());
        assert_eq!(has(&a), "a\r\nbetter\r\n");
        assert!(app.agent.due.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn rejecting_two_changes_one_after_the_other_restores_what_was_saved() {
        let (dir, ctx, mut app) = asked_about("reject-two", "a\r\nb\nc\r\n", false);
        let a = dir.join("a.md");
        write_file(&ctx, &mut app, &a, "a\nb\nbetter\n");
        let first = last_change(&app);
        write_file(&ctx, &mut app, &a, "a\nb\nbest\n");
        done(&ctx, &mut app);
        assert_eq!(has(&a), "a\nb\nbest\n", "undecided");
        app.agent_edit_decide(&ctx, last_change(&app), false);
        assert_eq!(has(&a), "a\r\nb\nbetter\r\n");
        app.agent_edit_decide(&ctx, first, false);
        assert_eq!((has(&a).as_str(), app.dirty(), notes(&app)), ("a\r\nb\nc\r\n", false, 0));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn line_endings_changed_after_a_change_was_saved_are_put_back() {
        let (dir, ctx, mut app) = asked_about("saved-then-endings", "a\r\nb\r\n", true);
        let a = dir.join("a.md");
        write_file(&ctx, &mut app, &a, "a\r\nbetter\r\n");
        app.text.push_str("mine\n");
        assert_eq!(auto_save(&mut app), 0);
        write_file(&ctx, &mut app, &a, "a\nbetter\nmine\n");
        done(&ctx, &mut app);
        assert_eq!((has(&a).as_str(), notes(&app)), ("a\r\nbetter\r\nmine\r\n", 1));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_file_git_changed_during_the_turn_has_gits_line_endings() {
        for (git, want) in [(None, "a\r\nbetter\r\nmine\r\n"), (Some("git\n"), "git\nmine\n")] {
            let (dir, ctx, mut app) = asked_about("git-turn", "a\r\nb\r\n", true);
            let a = dir.join("a.md");
            write_file(&ctx, &mut app, &a, "a\nbetter\n");
            if let Some(raw) = git {
                std::fs::write(&a, raw).unwrap();
            }
            app.reload_from_disk(None);
            app.text.push_str("mine\n");
            assert!(app.save());
            assert_eq!(has(&a), want);
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    #[test]
    fn what_a_question_notes_about_the_file_has_no_carriage_returns() {
        // Unsaved text, and another program converted the file: the
        // document keeps its own line endings.
        let (dir, ctx, mut app) = asked_about("notes-endings", "a\r\nb\r\n", false);
        let a = dir.join("a.md");
        done(&ctx, &mut app);
        app.auto_save = false;
        app.text.push_str("mine\n");
        ask(&ctx, &mut app, true, false);
        assert_eq!(app.agent.aim.knows[&app.draft_id], "a\nb\n", "what the agent read");
        done(&ctx, &mut app);
        std::fs::write(&a, "a\nb\n").unwrap();
        ask(&ctx, &mut app, true, false);
        done(&ctx, &mut app);
        assert_eq!(has(&a), "a\nb\n", "the agent did nothing");
        assert!(app.save());
        assert_eq!(has(&a), "a\r\nb\r\nmine\r\n");
        // Clean, but the file has other text: also its own.
        std::fs::write(&a, "other\n").unwrap();
        ask(&ctx, &mut app, true, false);
        done(&ctx, &mut app);
        assert!(app.save());
        assert_eq!(has(&a), "a\r\nb\r\nmine\r\n");
        // The document closed: its change is compared without them too.
        ask(&ctx, &mut app, true, false);
        app.close_tab(&ctx, 0);
        write_file(&ctx, &mut app, &a, "a\r\nbetter\r\nmine\r\n");
        let k = last_change(&app);
        assert_eq!(app.agent.aim.edits[&k].base, "a\nb\nmine\n");
        app.agent_edit_decide(&ctx, k, false);
        assert_eq!(has(&a), "a\r\nb\r\nmine\r\n");
        // Not saved yet: its working copy isn't its file.
        app.new_tab(&ctx, crate::Doc { text: "one\ntwo\n".into(), ..Default::default() });
        app.agent.busy = false;
        ask(&ctx, &mut app, true, false);
        let copy = app.agent_doc_path();
        assert_eq!(has(&copy), "one\ntwo\n");
        write_file(&ctx, &mut app, &copy, "one\r\ntwo\r\n");
        assert!(app.agent.due_at(&copy).is_none());
        done(&ctx, &mut app);
        app.write_to(&dir.join("new.md")).unwrap();
        assert_eq!(has(&dir.join("new.md")), "one\ntwo\n");
        let _ = std::fs::remove_dir_all(copy.parent().unwrap());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Random turns: what the assistant and the person do, in any order. After
    /// each step the file, the document and the panel are compared with what
    /// the steps should have led to.
    #[test]
    fn random_turns_lose_no_words_and_leave_the_right_line_endings() {
        const RUNS: u64 = 150;
        let mut seen = std::collections::BTreeMap::new();
        for seed in 1..=RUNS {
            random_turn(seed, &mut seen);
        }
        // Every kind of step has to have been tried.
        for what in [
            "changed the text", "changed line endings", "typed", "saved", "auto save", "accepted", "rejected", "back to what was saved", "stopped", "done", "error",
            "another tab", "asked again", "second session", "session deleted", "closed", "saved as", "locked", "put back", "taken over",
        ] {
            assert!(seen.get(what).is_some_and(|n| *n >= 3), "{what}: {seen:?}");
        }
    }

    fn random_turn(seed: u64, seen: &mut std::collections::BTreeMap<&'static str, usize>) {
        use crate::line_endings::Endings;
        let mut n = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
        let mut below = move |end: usize| {
            n ^= n << 13;
            n ^= n >> 7;
            n ^= n << 17;
            ((n >> 11) % end as u64) as usize
        };
        let raw = ["a\r\nb\r\nc\r\nd\r\n", "a\r\nb\nc\r\nd\r\n", "a\nb\nc\r\nd\n", "a\nb\nc\nd\n"][below(4)];
        let auto = below(2) == 0;
        let (dir, ctx, mut app) = asked_about("random", raw, auto);
        let a = dir.join("a.md");
        app.auto_save = below(2) == 0;
        let id = app.draft_id;
        let mut log = vec![format!("seed {seed}, {raw:?}, auto edits {auto}, auto save {}", app.auto_save)];
        // The file as last saved, whether text the assistant changed since was
        // taken, and what the assistant last wrote.
        let (mut base, mut kept, mut theirs) = (raw.to_string(), false, raw.to_string());
        let mut typed: Vec<String> = Vec::new();
        let mut locked = false;
        let waiting = |app: &App| -> Vec<(usize, usize)> {
            let shown = app.agent.active;
            let mut all = Vec::new();
            for (s, items) in app.agent.sessions.iter().map(|s| &s.items).enumerate() {
                let items = if s == shown { &app.agent.items } else { items };
                let edits = if s == shown { &app.agent.aim.edits } else { &app.agent.sessions[s].aim.edits };
                all.extend(items.iter().enumerate().filter(|(k, i)| matches!(i, Item::Edit(e) if e.state == EditState::Waiting) && !edits.get(k).is_some_and(|m| m.saved_since)).map(|(k, _)| (s, k)));
            }
            all
        };
        let working = |app: &App| {
            let shown = app.agent.active;
            (0..app.agent.sessions.len()).any(|s| if s == shown { app.agent.watch.is_some() && at_work(&app.agent.conn, app.agent.connected, &app.agent.status) } else {
                let x = &app.agent.sessions[s];
                x.watch.is_some() && at_work(&x.conn, x.connected, &x.status)
            })
        };
        let count = |app: &App| {
            let all = app.agent.sessions.iter().flat_map(|s| &s.items).chain(&app.agent.items);
            all.filter(|i| matches!(i, Item::Note(t) if t.contains("The file keeps the ones it had"))).count()
        };
        for step in 0..14 {
            let before = has(&a);
            let notes = count(&app);
            let mut to_text: Option<String> = None; // what the step should make of the file's text
            let mut gone = false; // its document isn't open any more
            let mut lost_notes = false;
            let i = app.agent_tab(id).unwrap();
            let text = app.agent_doc(id).unwrap().0.to_string();
            let what = match below(17) {
                0..=2 if app.agent.watch.is_some() => {
                    let from = if below(3) == 0 { text.clone() } else { plain(&before).into_owned() };
                    let mut lines: Vec<String> = from.lines().map(String::from).collect();
                    let at = below(lines.len());
                    if below(2) == 0 { lines.insert(at, format!("their{step}")) } else { lines[at] += &format!(" their{step}") }
                    theirs = lines.iter().map(|l| format!("{l}{}", if below(2) == 0 { "\n" } else { "\r\n" })).collect();
                    if below(3) > 0 { theirs = theirs.replace("\r\n", "\n") }
                    to_text = Some(plain(&theirs).into_owned());
                    "changed the text"
                }
                3 | 4 if app.agent.watch.is_some() => {
                    theirs = plain(&before).into_owned();
                    if below(3) == 0 { theirs = theirs.replace('\n', "\r\n") }
                    "changed line endings"
                }
                5 | 6 => {
                    let w = format!("mine{step}");
                    let t = if i == app.active { &mut app.text } else { &mut app.docs[i].text };
                    t.push_str(&format!("{w}\n"));
                    typed.push(w);
                    "typed"
                }
                7 if !locked => {
                    if i == app.active { app.write_to(&a).unwrap() } else { app.write_tab(i).unwrap() }
                    to_text = Some(text.clone());
                    "saved"
                }
                8 if !locked => {
                    let dirty = if i == app.active { app.dirty() } else { app.docs[i].dirty() };
                    if app.auto_save && dirty && !app.agent_holds(i) { to_text = Some(text.clone()) }
                    if app.auto_save { assert!(app.auto_save_now().is_empty(), "{log:#?}") }
                    "auto save"
                }
                9 | 10 if !waiting(&app).is_empty() => {
                    let all = waiting(&app);
                    let (s, k) = if below(3) == 0 { all[below(all.len())] } else { all[all.len() - 1] };
                    app.agent.switch_to(s);
                    let accept = below(2) == 0;
                    let Item::Edit(e) = &app.agent.items[k] else { unreachable!() };
                    let (proposed, was) = (e.text.clone(), plain(&e.disk_before.as_ref().unwrap().1).into_owned());
                    let drops = app.agent.aim.edits[&k].drops;
                    app.agent_edit_decide(&ctx, k, accept);
                    let decided = *state(&app, k) != EditState::Waiting;
                    if accept && decided {
                        kept = true;
                        if drops { typed.retain(|w| proposed.contains(w.as_str())) }
                    }
                    if !accept && decided && plain(&before) == proposed {
                        to_text = Some(was.clone());
                        if was == plain(&base) {
                            assert_eq!(has(&a), base, "Reject puts back what was saved, {log:#?}");
                            *seen.entry("back to what was saved").or_default() += 1;
                        }
                    }
                    if accept { "accepted" } else { "rejected" }
                }
                11 if app.agent.watch.is_some() => {
                    app.agent_stop();
                    if below(2) == 0 { app.agent_event(&ctx, Ev::Done("cancelled".into())) }
                    "stopped"
                }
                12 if app.agent.watch.is_some() => {
                    if below(2) == 0 { done(&ctx, &mut app); "done" } else { app.agent_event(&ctx, Ev::Error("the agent stopped".into())); "error" }
                }
                13 => {
                    if below(2) == 0 && app.agent.sessions.len() > 1 {
                        let next = (app.agent.active + 1) % app.agent.sessions.len();
                        app.agent.switch_to(next);
                    }
                    app.switch_tab(&ctx, 1 - app.active);
                    "another tab"
                }
                14 if app.active == i && (app.agent.watch.is_none() || app.agent.sessions.len() == 1) => {
                    let second = app.agent.watch.is_some();
                    if second { app.agent.new_session() }
                    if app.agent.conn.as_ref().is_some_and(|c| c.cancel.load(std::sync::atomic::Ordering::Relaxed)) { app.agent.conn = None }
                    ask(&ctx, &mut app, true, auto);
                    if second { "second session" } else { "asked again" }
                }
                15 => match below(6) {
                    0 => {
                        lost_notes = true;
                        app.agent.delete_session();
                        "session deleted"
                    }
                    1 => {
                        if app.active != i { app.switch_tab(&ctx, i) }
                        app.saved_text = app.text.clone(); // stands in for Don't Save
                        app.close_tab(&ctx, i);
                        gone = true;
                        "closed"
                    }
                    2 if app.active == i => {
                        app.write_to(&dir.join("c.md")).unwrap();
                        assert_eq!(plain(&has(&dir.join("c.md"))), text, "{log:#?}");
                        gone = true;
                        "saved as"
                    }
                    _ => {
                        locked = !locked;
                        crate::lock_file(&a, locked);
                        if !locked { app.agent_settle(true) }
                        "locked"
                    }
                },
                _ => continue,
            };
            *seen.entry(what).or_default() += 1;
            if what.starts_with("changed") {
                if locked { crate::lock_file(&a, false) }
                std::fs::write(&a, &theirs).unwrap();
                if locked { crate::lock_file(&a, true) }
                // Each session looks at the file.
                let shown = app.agent.active;
                for s in 0..app.agent.sessions.len() {
                    app.agent.switch_to(s);
                    if let Some(w) = app.agent.watch.as_mut() { w.modified = None; app.agent_watch_now(&ctx) }
                }
                app.agent.switch_to(shown);
                if what == "changed the text" && app.agent_doc(id).unwrap().0 == plain(&theirs) { kept = true }
            }
            log.push(format!("{what}: {:?} -> {:?}, doc {:?}", before, has(&a), app.agent_doc(id).map(|d| d.0)));
            // The next frame.
            let frame = has(&a);
            app.agent_settle(false);
            let now = has(&a);
            if now != frame { log.push(format!("   next frame: {now:?}")) }
            let say = || format!("{log:#?}");
            // The file's text is only ever what the step was meant to put there.
            assert_eq!(plain(&now), to_text.as_deref().unwrap_or(&plain(&before)), "the file's text, {}", say());
            if let Some((t, _)) = app.agent_doc(id) {
                assert!(typed.iter().all(|w| t.contains(w.as_str())), "typed words, {}", say());
                assert!(!t.contains("\r"), "{}", say());
                let j = app.agent_tab(id).unwrap();
                let saved = if j == app.active { &app.saved_text } else { &app.docs[j].saved_text };
                if app.agent_doc(id).unwrap().1 == Some(&*a) {
                    assert_eq!(*saved, plain(&now), "the unsaved mark, {}", say());
                }
            }
            let right = Endings::of(&base).apply(&plain(&now)).into_owned();
            // It's said when, and only when, it was done.
            let put_back = count(&app).saturating_sub(notes);
            if put_back > 0 {
                *seen.entry("put back").or_default() += 1;
                assert!(put_back == 1 && now == right, "{put_back} notes, {right:?} {}", say());
            } else if !lost_notes && now != frame {
                panic!("changed without a word, {}", say());
            }
            if what == "saved" || what == "auto save" && to_text.is_some() {
                assert_eq!(now, right, "{}", say());
                (base, kept) = (now.clone(), false);
            }
            if !locked && waiting(&app).is_empty() && (gone || !working(&app)) {
                let only_endings = plain(&now) == plain(&base) && now == theirs;
                if now != base && now != right {
                    // (Text that was changed and then changed back may be either.)
                    assert!(only_endings && !kept, "settled, wanted {right:?} or {base:?} {}", say());
                    *seen.entry("taken over").or_default() += 1;
                }
                (base, kept) = (now.clone(), false);
            }
            if gone { break }
        }
        crate::lock_file(&a, false);
        // The turns end. Opened again, it's saved as it is.
        for s in 0..app.agent.sessions.len() {
            app.agent.switch_to(s);
            done(&ctx, &mut app);
        }
        if app.agent_doc(id).is_none_or(|d| d.1 != Some(&*a)) {
            app.agent_settle(true);
            let now = has(&a);
            app.open_file(&ctx, &a);
            assert_eq!(app.text, plain(&now));
            app.write_to(&a).unwrap();
            let right = Endings::of(&base).apply(&plain(&now)).into_owned();
            assert!(has(&a) == now || has(&a) == right, "{log:#?}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// What a file has now is never replaced with what was noted about it.
    #[test]
    fn a_file_that_was_moved_deleted_or_replaced_is_left_alone() {
        for how in ["deleted", "moved", "replaced"] {
            for locked in [false, true] {
                println!("{how}, {locked}");
                let (dir, ctx, mut app) = asked_about("moved", "a\r\nb\r\n", true);
                let (a, x) = (dir.join("a.md"), dir.join("x.md"));
                write_file(&ctx, &mut app, &a, "a\nbetter\n");
                if locked {
                    // Its line endings are still to be put back then.
                    crate::lock_file(&a, true);
                    done(&ctx, &mut app);
                    crate::lock_file(&a, false);
                }
                match how {
                    "deleted" => std::fs::remove_file(&a).unwrap(),
                    _ => std::fs::rename(&a, &x).unwrap(),
                }
                if how == "replaced" {
                    std::fs::write(&a, "someone else's\n").unwrap();
                    if let Some(w) = app.agent.watch.as_mut() {
                        w.modified = std::fs::metadata(&a).and_then(|m| m.modified()).ok(); // not noticed yet
                    }
                }
                if !locked {
                    done(&ctx, &mut app);
                }
                app.write_tab(1).unwrap(); // settles what is still due
                assert_eq!(std::fs::read_to_string(&a).ok().as_deref(), (how == "replaced").then_some("someone else's\n"));
                assert_eq!(std::fs::read_to_string(&x).ok().as_deref(), (how != "deleted").then_some("a\nbetter\n"));
                assert_eq!(notes(&app), 0);
                let _ = std::fs::remove_dir_all(&dir);
            }
        }
    }

    /// Another program converted the file (and git, say, changed its text)
    /// before the question. The assistant keeps the line endings it found.
    #[test]
    fn an_assistant_that_kept_the_line_endings_isnt_said_to_have_changed_them() {
        for unsaved in [true, false] {
            let (dir, ctx, mut app) = asked_about("kept-endings", "a\r\nb\r\n", true);
            let a = dir.join("a.md");
            done(&ctx, &mut app);
            app.auto_save = false;
            if unsaved {
                app.text.push_str("mine\n");
            }
            std::fs::write(&a, if unsaved { "a\nb\n" } else { "a\nb\nc\n" }).unwrap();
            ask(&ctx, &mut app, true, true);
            write_file(&ctx, &mut app, &a, if unsaved { "a\nbetter\nmine\n" } else { "a\nbetter\nc\n" });
            done(&ctx, &mut app);
            assert_eq!(notes(&app), 0, "the file had \\n, the assistant kept it, and the file has {:?} now", has(&a));
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    /// Something is still noted about the file when the next question is asked.
    #[test]
    fn a_reject_puts_back_what_another_program_wrote_before_the_question() {
        let (dir, ctx, mut app) = asked_about("others-bytes", "a\r\nb\r\n", false);
        let a = dir.join("a.md");
        write_file(&ctx, &mut app, &a, "a\nbetter\n");
        done(&ctx, &mut app);
        std::fs::write(&a, "a\nother\n").unwrap();
        app.agent_edit_decide(&ctx, last_change(&app), false);
        assert_eq!(has(&a), "a\nother\n", "changed since, so left as it is");
        ask(&ctx, &mut app, true, false);
        write_file(&ctx, &mut app, &a, "a\nother, better\n");
        done(&ctx, &mut app);
        app.agent_edit_decide(&ctx, last_change(&app), false);
        assert_eq!(has(&a), "a\nother\n");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Letters in the frame in which an assistant's action (`what`) opens a box.
    fn letters_with_an_assistants_box(what: &str) {
        for how in ["shown", "in the background", "stopped", "deleted"] {
            println!("{how}");
            let (dir, _, mut app) = asked_about_a(&format!("letters-{what}"), false, false);
            let ctx = egui::Context::default();
            crate::setup_fonts(&ctx, None, None, None);
            (app.spell_on, app.auto_save, app.sidebar) = (false, false, false);
            app.agent.settings.open = false;
            app.agent.settings.auto_commands = true;
            app.drafts.dir = Some(dir.join("Drafts"));
            let mut window = eframe::Frame::_new_kittest();
            let mut frame = |app: &mut App, i: u32, events| {
                let screen_rect = Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(1200.0, 900.0)));
                let mut raw = egui::RawInput { screen_rect, time: Some(1.0 + f64::from(i) / 60.0), events, focused: true, ..Default::default() };
                eframe::App::raw_input_hook(app, &ctx, &mut raw);
                ctx.run_ui(raw, |ui| eframe::App::ui(app, ui, &mut window)).textures_delta.clear();
            };
            for i in 0..3 {
                app.select_range(&ctx, 2, 2, true);
                frame(&mut app, i, vec![]);
            }
            // Neither can be done: a folder is where the file was, and this isn't text.
            std::fs::remove_file(dir.join("a.md")).unwrap();
            std::fs::create_dir(dir.join("a.md")).unwrap();
            std::fs::write(dir.join("c.md"), [0xff, 0xfe, 0xff]).unwrap();
            let (tx, _rx) = std::sync::mpsc::channel();
            let (ev, rx) = std::sync::mpsc::channel();
            let def = app.agent.settings.agents[0].clone();
            app.agent.conn = Some(agent::Conn { tx, rx, cancel: Default::default(), def, cwd: dir.clone() });
            if how == "in the background" {
                app.agent.new_session();
            }
            let (reply, answer) = std::sync::mpsc::channel();
            ev.send(Ev::Action { what: what.into(), arg: dir.join("c.md").to_string_lossy().into(), reply }).unwrap();
            crate::question::count_boxes();
            if matches!(how, "stopped" | "deleted") {
                // After it asked, and before it's done.
                app.agent_poll(&ctx);
                if how == "stopped" { app.agent.stop_all() } else { app.agent.delete_session() }
            }
            frame(&mut app, 3, vec![egui::Event::Text("Q".into())]);
            let runs = matches!(how, "shown" | "in the background");
            assert_eq!(crate::question::count_boxes(), usize::from(runs));
            assert_eq!(app.agent.active, usize::from(how == "in the background"));
            assert_eq!(answer.try_recv().map(|r| r.is_ok()).ok(), runs.then_some(what == "open_file"));
            if runs {
                let drafts = crate::extras::list_drafts(&dir.join("Drafts"));
                assert_eq!(drafts.iter().map(|d| has(&d.file)).collect::<Vec<_>>(), ["a\nQ"]);
                let front = if what == "open_file" { "" } else { "a\nQ" };
                assert_eq!(app.text, front);
                assert!(front == "a\nQ" || app.docs[0].text == "a\nQ", "in its own document");
            }
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    #[test]
    fn letters_are_in_the_draft_before_an_assistants_save_shows_an_error() {
        letters_with_an_assistants_box("save_document");
    }

    #[test]
    fn letters_are_in_the_draft_before_a_file_an_assistant_opens_shows_an_error() {
        letters_with_an_assistants_box("open_file");
    }

    /// The window's close button, through the whole window.
    #[test]
    fn closing_the_window_puts_line_endings_back_and_is_never_held_up() {
        for how in ["during the turn", "typed", "locked", "nothing"] {
            println!("{how}");
            let (dir, _, mut app) = asked_about("closing", "a\r\nb\r\n", true);
            let a = dir.join("a.md");
            let ctx = egui::Context::default();
            crate::setup_fonts(&ctx, None, None, None);
            app.spell_on = false;
            app.agent.settings.open = false;
            let mut window = eframe::Frame::_new_kittest();
            let mut frame = |app: &mut App, close: bool| {
                let mut raw = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(1200.0, 900.0))), ..Default::default() };
                if close {
                    raw.viewports.entry(egui::ViewportId::ROOT).or_default().events.push(egui::ViewportEvent::Close);
                }
                let mut out = ctx.run_ui(raw, |ui| eframe::App::ui(app, ui, &mut window));
                out.textures_delta.clear();
                out.viewport_output[&egui::ViewportId::ROOT].commands.contains(&egui::ViewportCommand::CancelClose)
            };
            // (The agent isn't there: once that's heard, it's made to seem so.)
            app.agent.connected = true;
            let (tx, _rx) = std::sync::mpsc::channel();
            let (_tx, rx) = std::sync::mpsc::channel();
            let def = app.agent.settings.agents[0].clone();
            app.agent.conn = Some(agent::Conn { tx, rx, cancel: Default::default(), def, cwd: dir.clone() });
            if how != "nothing" {
                write_file(&ctx, &mut app, &a, "a\nbetter\n");
            }
            frame(&mut app, false);
            assert_eq!(has(&a), if how == "nothing" { "a\r\nb\r\n" } else { "a\nbetter\n" }, "the agent is at work");
            if how == "typed" {
                app.text.push_str("mine\n"); // (Auto Save is on.)
            }
            crate::lock_file(&a, how == "locked");
            let held_up = frame(&mut app, true);
            crate::lock_file(&a, false);
            assert!(!held_up);
            let want = match how {
                "during the turn" => "a\r\nbetter\r\n",
                "typed" => "a\r\nbetter\r\nmine\r\n",
                "locked" => "a\nbetter\n",
                _ => "a\r\nb\r\n",
            };
            assert_eq!(has(&a), want);
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    /// An agent at work on a CRLF file, which it writes with `\n`: `seen` by
    /// the watch, or just now. The window isn't drawn if `minimized`.
    fn leaving(name: &str, seen: bool, minimized: bool) -> (PathBuf, egui::Context, App, egui::RawInput) {
        let (dir, ctx, mut app) = asked_about(name, "a\r\nb\r\n", true);
        app.drafts.dir = Some(dir.join("Drafts"));
        let a = dir.join("a.md");
        if seen {
            write_file(&ctx, &mut app, &a, "a\nbetter\n");
        } else {
            std::fs::write(&a, "a\nbetter\n").unwrap();
        }
        assert_eq!((app.agent.endings_due(), app.unsaved_count()), (seen, 0));
        let mut raw = egui::RawInput { time: Some(1.0), ..Default::default() };
        eframe::App::raw_input_hook(&mut app, &ctx, &mut raw);
        if !minimized {
            ctx.run_ui(raw.clone(), |_| {}).textures_delta.clear();
        }
        assert_eq!(app.drawn(&ctx), !minimized);
        (dir, ctx, app, raw)
    }

    #[test]
    fn closing_a_minimized_window_puts_line_endings_back_where_it_is() {
        for locked in [false, true] {
            for seen in [true, false] {
                for given_up in [false, true] {
                    println!("locked {locked}, seen {seen}, given up {given_up}");
                    let (dir, ctx, mut app, mut raw) = leaving("close-minimized", seen, true);
                    let a = dir.join("a.md");
                    if given_up {
                        // Another document is unsaved, and the window never came back to ask.
                        app.docs[1].text.push_str("mine\n");
                        app.close_waits = Instant::now().checked_sub(crate::GIVE_UP);
                    }
                    raw.viewports.entry(egui::ViewportId::ROOT).or_default().events.push(egui::ViewportEvent::Close);
                    crate::lock_file(&a, locked);
                    let mut show = true;
                    let mut out = ctx.run_logic(&raw, |ctx| show = app.close_unseen(ctx));
                    crate::lock_file(&a, false);
                    let sent = out.viewport_commands.remove(&egui::ViewportId::ROOT).unwrap_or_default();
                    assert!(!show && !sent.contains(&egui::ViewportCommand::CancelClose), "it closes, and isn't brought back");
                    assert_eq!(has(&a), if locked { "a\nbetter\n" } else { "a\r\nbetter\r\n" });
                    let _ = std::fs::remove_dir_all(&dir);
                }
            }
        }
    }

    /// A forced close or quit is certain, so a change that waits as a card
    /// can't be decided any more. The person's own text isn't written.
    #[test]
    fn a_forced_end_puts_line_endings_back_though_a_change_waits() {
        for auto in [true, false] {
            for quit in if cfg!(target_os = "macos") { &[false, true][..] } else { &[false] } {
                println!("automatic edits {auto}, quit {quit}");
                let (dir, ctx, mut app) = asked_about("forced-card", "a\r\nb\r\n", auto);
                app.drafts.dir = Some(dir.join("Drafts"));
                let a = dir.join("a.md");
                app.text.push_str("mine\n");
                write_file(&ctx, &mut app, &a, "a\nbetter\n");
                assert!(app.agent_undecided(0) && app.text == "a\nb\nmine\n", "it waits");
                let mut raw = egui::RawInput { time: Some(1.0), ..Default::default() };
                if *quit {
                    #[cfg(target_os = "macos")]
                    {
                        crate::macos_open::forced_for_test();
                        crate::macos_open::keep_drafts_for_test();
                    }
                } else {
                    app.close_waits = Instant::now().checked_sub(crate::GIVE_UP);
                    raw.viewports.entry(egui::ViewportId::ROOT).or_default().events.push(egui::ViewportEvent::Close);
                }
                eframe::App::raw_input_hook(&mut app, &ctx, &mut raw);
                let mut window = eframe::Frame::_new_kittest();
                let _ = ctx.run_logic(&raw, |ctx| eframe::App::logic(&mut app, ctx, &mut window));
                assert_eq!(has(&a), "a\r\nbetter\r\n");
                assert_eq!(app.text, "a\nb\nmine\n");
                let drafts = crate::extras::list_drafts(&dir.join("Drafts"));
                assert_eq!(drafts.iter().map(|d| plain(&has(&d.file)).into_owned()).collect::<Vec<_>>(), ["a\nb\nmine\n"]);
                let _ = std::fs::remove_dir_all(&dir);
            }
        }
    }

    #[test]
    fn a_change_can_still_be_decided_after_its_line_endings_were_put_back_unasked() {
        for how in ["accept", "reject", "delete the session"] {
            let (dir, ctx, mut app) = asked_about("unasked-decide", "a\r\nb\r\n", false);
            let a = dir.join("a.md");
            write_file(&ctx, &mut app, &a, "a\nbetter\n");
            done(&ctx, &mut app);
            app.agent_closing_unasked();
            assert_eq!(has(&a), "a\r\nbetter\r\n", "{how}");
            let k = last_change(&app);
            assert!(app.agent_undecided(0) && !app.agent.endings_to_put_back(), "{how}");
            match how {
                "accept" => app.agent_edit_decide(&ctx, k, true),
                "reject" => app.agent_edit_decide(&ctx, k, false),
                _ => {
                    assert!(app.agent_delete_leaves().contains("keeps the assistant's version"));
                    assert!(app.agent_delete_session(&ctx));
                }
            }
            let (text, file) = match how {
                "accept" => ("a\nbetter\n", "a\r\nbetter\r\n"),
                "reject" => ("a\nb\n", "a\r\nb\r\n"),
                _ => ("a\nb\n", "a\r\nbetter\r\n"),
            };
            assert_eq!((app.text.as_str(), has(&a).as_str()), (text, file), "{how}");
            assert!(!app.agent_undecided(0) && errors(&app) == 0, "{how}");
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    #[test]
    fn signing_out_notices_a_change_and_puts_line_endings_back_once_its_certain() {
        use crate::question::{SignOut, sign_out_for_test};
        // The change is accepted by itself, or waits.
        for auto in [true, false] {
            let (dir, ctx, mut app) = asked_about("sign-out", "a\r\nb\r\n", auto);
            let a = dir.join("a.md");
            std::fs::write(&a, "a\nbetter\n").unwrap();
            // (`logic` only: nothing else looks at the file.)
            let mut window = eframe::Frame::_new_kittest();
            let mut logic = |app: &mut App, how| {
                sign_out_for_test(how);
                let raw = egui::RawInput { time: Some(1.0), ..Default::default() };
                let _ = ctx.run_logic(&raw, |ctx| eframe::App::logic(app, ctx, &mut window));
            };
            logic(&mut app, SignOut::Asked);
            assert_eq!((app.text.as_str(), app.agent_undecided(0)), if auto { ("a\nbetter\n", false) } else { ("a\nb\n", true) }, "noticed");
            assert_eq!(has(&a), "a\nbetter\n", "it can still be cancelled");
            logic(&mut app, SignOut::Certain);
            assert_eq!(has(&a), "a\r\nbetter\r\n");
            sign_out_for_test(SignOut::No);
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    #[test]
    fn a_minimized_window_that_has_to_ask_leaves_the_agent_at_work() {
        let (dir, ctx, mut app, mut raw) = leaving("close-asks", true, true);
        app.docs[1].text.push_str("mine\n");
        raw.viewports.entry(egui::ViewportId::ROOT).or_default().events.push(egui::ViewportEvent::Close);
        let mut show = false;
        let _ = ctx.run_logic(&raw, |ctx| show = app.close_unseen(ctx));
        assert!(show && app.agent.endings_due());
        assert_eq!(has(&dir.join("a.md")), "a\nbetter\n", "the person may still choose Cancel");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn quitting_puts_line_endings_back_first() {
        for minimized in [false, true] {
            for locked in [false, true] {
                for seen in [true, false] {
                    println!("minimized {minimized}, locked {locked}, seen {seen}");
                    let (dir, ctx, mut app, raw) = leaving("quit-endings", seen, minimized);
                    let a = dir.join("a.md");
                    crate::lock_file(&a, locked);
                    if minimized {
                        // All of it happens before the quit is answered.
                        let _ = ctx.run_logic(&raw, |ctx| app.quit_asked(ctx));
                        assert_eq!(app.asks_before_closing(), locked);
                    } else {
                        app.quit_asked(&ctx);
                        assert!(app.asks_before_closing(), "put off, for the window to do it");
                        assert_eq!(has(&a), "a\nbetter\n");
                        crate::macos_open::put_off_for_test();
                        app.closing(&ctx);
                        assert!(app.allow_close && !app.asks_before_closing(), "it closes, locked or not");
                    }
                    crate::lock_file(&a, false);
                    assert_eq!(has(&a), if locked { "a\nbetter\n" } else { "a\r\nbetter\r\n" });
                    let _ = std::fs::remove_dir_all(&dir);
                }
            }
        }
        // With unsaved text that the window never came to ask about: 10 s
        // later the quit goes through.
        for seen in [true, false] {
            let (dir, ctx, mut app, raw) = leaving("quit-forced", seen, true);
            let a = dir.join("a.md");
            app.text.push_str("mine\n");
            let text = app.text.clone();
            crate::macos_open::forced_for_test();
            crate::macos_open::keep_drafts_for_test();
            let mut window = eframe::Frame::_new_kittest();
            let _ = ctx.run_logic(&raw, |ctx| eframe::App::logic(&mut app, ctx, &mut window));
            assert_eq!(has(&a), "a\r\nbetter\r\n", "seen {seen}");
            let drafts: Vec<PathBuf> = std::fs::read_dir(dir.join("Drafts")).unwrap().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "md")).collect();
            assert_eq!(drafts.iter().map(|p| plain(&has(p)).into_owned()).collect::<Vec<_>>(), [text], "kept, and not in the file");
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    #[test]
    fn leaving_knows_of_a_change_just_made_in_any_session() {
        for background in [false, true] {
            let (dir, ctx, mut app) = asked_about("notice", "a\nb\n", false);
            let a = dir.join("a.md");
            if background {
                app.agent.new_session();
            }
            let shown = app.agent.active;
            assert_eq!([0, 1].map(|i| app.agent_at_file(i)), [true, false]);
            std::fs::write(&a, "a\nbetter\n").unwrap();
            assert!(!app.agent_undecided(0));
            app.agent_notice(&ctx);
            app.agent_notice(&ctx);
            assert_eq!(app.agent.active, shown);
            assert_eq!([0, 1].map(|i| app.agent_undecided(i)), [true, false]);
            assert_eq!((app.text.as_str(), app.unsaved_count()), ("a\nb\n", 1));
            app.agent.switch_to(0);
            assert_eq!(app.agent.items.iter().filter(|i| matches!(i, Item::Edit(_))).count(), 1, "one card");
            done(&ctx, &mut app);
            assert!(app.agent_undecided(0) && !app.agent_at_file(0), "it still waits after the turn");
            // Saved over: the file no longer has it.
            assert!(app.save());
            assert!(!app.agent_undecided(0));
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    #[test]
    fn line_endings_an_assistant_was_asked_to_change_count_in_every_tab_of_the_file() {
        let raw = "a\r\nb\r\n";
        let (dir, ctx, mut app) = asked_about("both-tabs", raw, true);
        let a = dir.join("a.md");
        app.docs[1] = crate::Doc { text: "a\nb\n".into(), saved_text: "a\nb\n".into(), path: Some(a.clone()), ..Default::default() };
        app.endings_of_file(1, &a, raw);
        write_file(&ctx, &mut app, &a, "a\nb\n");
        done(&ctx, &mut app);
        app.docs[1].text.push_str("c\n");
        app.write_tab(1).unwrap();
        assert_eq!((has(&a).as_str(), notes(&app)), ("a\nb\nc\n", 0));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_file_decides_what_is_put_back_and_the_document_what_is_saved() {
        // The document has \r\n and unsaved text; another program made the
        // file \n. What the agent did to that is undone, and no more.
        for (theirs, noted) in [("a\nbetter\nmine\n", 0), ("a\r\nbetter\r\nmine\r\n", 1)] {
            for then in ["saved", "asked, then saved"] {
                println!("{theirs:?} {then}");
                let (dir, ctx, mut app) = asked_about("two-kinds", "a\r\nb\r\n", true);
                let a = dir.join("a.md");
                done(&ctx, &mut app);
                app.auto_save = false;
                app.text.push_str("mine\n");
                std::fs::write(&a, "a\nb\n").unwrap();
                ask(&ctx, &mut app, true, true);
                write_file(&ctx, &mut app, &a, theirs);
                assert!(app.agent.endings_due());
                done(&ctx, &mut app);
                assert!(!app.agent.endings_due());
                assert_eq!((has(&a).as_str(), app.dirty(), notes(&app)), ("a\nbetter\nmine\n", false, noted));
                if then != "saved" {
                    // The same text in both: the document takes the file's.
                    ask(&ctx, &mut app, true, true);
                    done(&ctx, &mut app);
                }
                app.text.push_str("more\n");
                assert!(app.save());
                assert_eq!(has(&a), if then == "saved" { "a\r\nbetter\r\nmine\r\nmore\r\n" } else { "a\nbetter\nmine\nmore\n" });
                let _ = std::fs::remove_dir_all(&dir);
            }
        }
        // A file without lines had no line endings to put back.
        let (dir, ctx, mut app) = asked_about("no-lines", "a", true);
        let a = dir.join("a.md");
        write_file(&ctx, &mut app, &a, "a\r\nb\r\n");
        done(&ctx, &mut app);
        assert_eq!((has(&a).as_str(), notes(&app)), ("a\r\nb\r\n", 0));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_mixed_document_keeps_its_own_when_the_file_has_others() {
        let (dir, ctx, mut app) = asked_about("mixed-own", "a\r\nb\nc\r\n", true);
        let a = dir.join("a.md");
        done(&ctx, &mut app);
        app.auto_save = false;
        app.text.push_str("mine\n");
        std::fs::write(&a, "a\nb\nc\n").unwrap();
        ask(&ctx, &mut app, true, true);
        write_file(&ctx, &mut app, &a, "a\r\nb\r\nc\r\nmine\r\nmore\r\n");
        done(&ctx, &mut app);
        assert_eq!(has(&a), "a\nb\nc\nmine\nmore\n");
        assert!(app.save());
        assert_eq!(has(&a), "a\r\nb\nc\r\nmine\r\nmore\r\n");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_new_turn_starts_from_the_file_as_it_is_while_an_older_change_waits() {
        let (dir, ctx, mut app) = asked_about("waits-on", "a\r\nb\r\n", false);
        let a = dir.join("a.md");
        write_file(&ctx, &mut app, &a, "a\nbetter\n");
        let first = last_change(&app);
        done(&ctx, &mut app);
        std::fs::write(&a, "a\nother\n").unwrap();
        ask(&ctx, &mut app, true, false);
        write_file(&ctx, &mut app, &a, "a\r\nother, better\r\n");
        done(&ctx, &mut app);
        app.agent_edit_decide(&ctx, last_change(&app), false);
        assert_eq!(has(&a), "a\nother\n");
        app.agent_edit_decide(&ctx, first, false);
        assert_eq!(has(&a), "a\nother\n", "not the agent's, so left as it is");
        assert!(app.agent.due.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_turn_counts_from_what_was_saved_during_it_and_not_from_an_older_turn() {
        // Saved during the turn, with the document's own line endings.
        let (dir, ctx, mut app) = asked_about("saved-count", "a\r\nb\r\n", true);
        let a = dir.join("a.md");
        done(&ctx, &mut app);
        app.auto_save = false;
        app.text.push_str("mine\n");
        std::fs::write(&a, "a\nb\n").unwrap();
        ask(&ctx, &mut app, true, true);
        assert!(app.save());
        write_file(&ctx, &mut app, &a, "a\r\nbetter\r\nmine\r\n");
        done(&ctx, &mut app);
        assert_eq!((has(&a).as_str(), notes(&app)), ("a\r\nbetter\r\nmine\r\n", 0));
        // The connection is lost, and the end of the turn is never heard.
        ask(&ctx, &mut app, true, true);
        write_file(&ctx, &mut app, &a, "a\r\nbest\r\nmine\r\n");
        app.agent.conn = None;
        ask(&ctx, &mut app, true, true);
        write_file(&ctx, &mut app, &a, "a\nbest\nmine\n");
        done(&ctx, &mut app);
        assert_eq!((has(&a).as_str(), notes(&app)), ("a\nbest\nmine\n", 0), "only the line endings, this turn");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_second_session_doesnt_start_from_a_change_not_noticed_yet() {
        let (dir, ctx, mut app) = asked_about("not-noticed", "a\r\nb\r\n", true);
        let a = dir.join("a.md");
        std::fs::write(&a, "a\nbetter\n").unwrap();
        app.agent.new_session();
        ask(&ctx, &mut app, true, true);
        app.agent.switch_to(0);
        write_file(&ctx, &mut app, &a, "a\nbetter\n");
        done(&ctx, &mut app);
        app.agent.switch_to(1);
        done(&ctx, &mut app);
        assert_eq!((app.text.as_str(), has(&a).as_str(), notes(&app)), ("a\nbetter\n", "a\r\nbetter\r\n", 1));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A change waits as a card, and its turn is over. Someone else then gives
    /// the file other line endings: the assistant didn't, so they stay.
    #[test]
    fn line_endings_another_program_changed_while_a_card_waits_stay() {
        for (raw, theirs, others) in [("a\nb\n", "a\nbetter\n", "a\r\nbetter\r\n"), ("a\r\nb\r\n", "a\r\nbetter\r\n", "a\nbetter\n")] {
            let (dir, ctx, mut app) = asked_about("card-others", raw, false);
            let a = dir.join("a.md");
            write_file(&ctx, &mut app, &a, theirs);
            done(&ctx, &mut app);
            std::fs::write(&a, others).unwrap();
            app.agent_edit_decide(&ctx, last_change(&app), true);
            assert_eq!((has(&a).as_str(), notes(&app)), (others, 0), "{raw:?}: the assistant kept the line endings");
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    /// The same, and another question is asked before the card is rejected.
    #[test]
    fn a_card_rejected_during_the_next_turn_puts_back_the_bytes_that_were_saved() {
        let raw = "a\nb\n";
        let (dir, ctx, mut app) = asked_about("card-next-turn", raw, false);
        let a = dir.join("a.md");
        write_file(&ctx, &mut app, &a, "a\nbetter\n");
        done(&ctx, &mut app);
        std::fs::write(&a, "a\r\nbetter\r\n").unwrap();
        ask(&ctx, &mut app, true, false);
        app.agent_edit_decide(&ctx, last_change(&app), false);
        assert_eq!(has(&a), raw);
        done(&ctx, &mut app);
        assert_eq!((has(&a).as_str(), notes(&app)), (raw, 0));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Or a quit is put off, and a logout cancelled, for nothing.
    #[test]
    fn an_assistant_that_kept_the_line_endings_doesnt_hold_up_a_quit() {
        for (raw, theirs) in [("a\nb\n", "a\nbetter\n"), ("a\r\nb\r\n", "a\r\nbetter\r\n")] {
            let (dir, ctx, mut app) = asked_about("kept-quit", raw, true);
            write_file(&ctx, &mut app, &dir.join("a.md"), theirs);
            assert_eq!(app.unsaved_count(), 0);
            assert!(!app.asks_before_closing(), "{raw:?}: nothing to save, ask or put back");
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    /// Nothing is put back then: the document takes them over.
    #[test]
    fn an_assistant_that_changed_only_the_line_endings_doesnt_hold_up_a_quit() {
        let (dir, ctx, mut app) = asked_about("only-quit", "a\r\nb\r\n", true);
        let a = dir.join("a.md");
        write_file(&ctx, &mut app, &a, "a\nb\n");
        assert!(!app.asks_before_closing());
        app.agent_closing();
        assert_eq!(has(&a), "a\nb\n");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Its document is closed without saving, or saved under another name,
    /// while a change waits as a card: those line endings aren't put back, so
    /// they don't hold up a quit either.
    #[test]
    fn a_change_that_still_waits_as_a_card_doesnt_hold_up_a_quit() {
        for save_as in [false, true] {
            let (dir, ctx, mut app) = asked_about("card-quit", "a\r\nb\r\n", false);
            let a = dir.join("a.md");
            write_file(&ctx, &mut app, &a, "a\nbetter\n");
            done(&ctx, &mut app);
            app.text.push_str("mine\n");
            if save_as {
                app.write_to(&dir.join("c.md")).unwrap();
            } else {
                // Don't Save.
                app.saved_text = app.text.clone();
                app.close_tab(&ctx, 0);
            }
            assert_eq!(app.unsaved_count(), 0);
            assert!(!app.asks_before_closing(), "save as: {save_as}");
            app.agent_closing();
            assert_eq!(has(&a), "a\nbetter\n", "nothing was to be put back");
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    /// The assistant asked stays connected and at work, but does nothing.
    fn stays_at_work(app: &mut App) -> (std::sync::mpsc::Receiver<agent::Cmd>, Sender<Ev>) {
        let ((tx, cmds), (ev, rx)) = (std::sync::mpsc::channel(), std::sync::mpsc::channel());
        let old = app.agent.conn.take().unwrap();
        app.agent.conn = Some(agent::Conn { tx, rx, cancel: Default::default(), def: old.def.clone(), cwd: old.cwd.clone() });
        (app.agent.connected, app.agent.busy) = (true, true);
        (cmds, ev)
    }

    /// Clicks Discard in the question about these files. Whether it goes ahead
    /// (without a repository here, so nothing happens), and what's said.
    fn click_discard(app: &mut App, ctx: &egui::Context, time: &mut f64, files: &[PathBuf]) -> (bool, String) {
        app.git_ui.confirm_discard = Some(crate::ToDiscard::new(files.iter().map(|f| crate::tests::change(f, crate::git::Kind::Modified)).collect()));
        let mut frame = |app: &mut App, events| {
            *time += 0.1; // (Longer, and the press is no click.)
            let out = crate::tests::frame_output(app, ctx, *time, events, false);
            out.shapes.into_iter().filter_map(|s| if let egui::Shape::Text(t) = s.shape { Some((t.galley.text().to_string(), t.pos + t.galley.rect.center().to_vec2())) } else { None }).collect::<Vec<_>>()
        };
        frame(app, vec![]);
        frame(app, vec![]);
        let at = frame(app, vec![]).iter().find(|t| t.0 == "Discard").unwrap().1;
        let button = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
        frame(app, vec![egui::Event::PointerMoved(at)]);
        frame(app, vec![button(true)]);
        frame(app, vec![button(false)]);
        let goes = app.git_ui.confirm_discard.is_none();
        let said = frame(app, vec![]).into_iter().map(|t| t.0 + "\n").collect();
        app.git_ui.confirm_discard = None;
        (goes, said)
    }

    /// A discard doesn't begin while an assistant is at work on one of its
    /// files, or has a change there that waits. Stop, Accept and Reject always
    /// end that, and so does a lost connection.
    #[test]
    fn a_discard_waits_for_an_assistant_at_one_of_its_files() {
        for how in ["at work", "a local model", "in the background", "through a link", "waits", "waits in the background", "not noticed yet", "lost"] {
            if how == "through a link" && cfg!(windows) {
                continue; // (Making a link takes extra rights there.)
            }
            println!("{how}");
            let (dir, _, mut app) = asked_about_a("discard-waits", how != "a local model", false);
            let ctx = egui::Context::default();
            crate::setup_fonts(&ctx, None, None, None);
            (app.spell_on, app.auto_save, app.sidebar, app.agent.settings.open) = (false, false, false, false);
            app.agent.name = "Tidy up".into();
            let _keep = stays_at_work(&mut app);
            let (a, b) = (dir.join("a.md"), dir.join("b.md"));
            let mut there = a.clone();
            #[cfg(unix)]
            if how == "through a link" {
                std::os::unix::fs::symlink(&dir, dir.join("link")).unwrap();
                there = dir.join("link/a.md");
            }
            let waits = how.starts_with("waits") || how == "not noticed yet";
            if how.starts_with("waits") {
                write_file(&ctx, &mut app, &a, "a\nbetter\n");
                app.agent_stop();
            } else if how == "not noticed yet" {
                app.agent_stop();
                app.agent.watch.as_mut().unwrap().checked = Instant::now() + Duration::from_secs(600);
                std::fs::write(&a, "a\nbetter\n").unwrap();
            } else if how == "lost" {
                app.agent.connected = false;
                app.agent.status = "Claude Code stopped.".into();
            }
            if how.ends_with("in the background") {
                app.agent.new_session();
            }
            let mut time = 0.0;
            assert!(click_discard(&mut app, &ctx, &mut time, &[b.clone()]).0, "another file");
            if how != "lost" {
                let (goes, said) = click_discard(&mut app, &ctx, &mut time, &[there.clone(), b.clone()]);
                assert!(!goes, "{said}");
                let why = if waits { "waits for your answer (conversation “Tidy up”). Choose Accept or Reject" } else { "is working on “a.md” (conversation “Tidy up”). Wait until it's done, or choose Stop" };
                assert!(said.contains(why) && said.contains("untick"), "{said}");
                app.agent.switch_to(0);
                if waits {
                    let k = last_change(&app);
                    app.agent_edit_decide(&ctx, k, false);
                } else {
                    app.agent_stop(); // and it never answers
                }
            }
            let (goes, said) = click_discard(&mut app, &ctx, &mut time, &[there, b]);
            assert!(goes, "{said}");
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    /// The file is looked at before the end of the discard is: what git put
    /// back is no change of the assistant's. What that writes later is.
    #[test]
    fn what_a_discard_puts_back_isnt_taken_for_an_assistants_change() {
        use crate::{git::Kind::{Modified, New}, tests::{change, finish, half_discarded}};
        for new in [false, true] {
            for shown in [true, false] {
                println!("new {new}, session shown {shown}");
                let (dir, ctx, mut app) = asked_about_a("discard-watch", true, false);
                let a = dir.join("a.md");
                app.agent_stop(); // its last word may still come
                if !shown {
                    app.agent.new_session();
                }
                let f = a.clone();
                let halfway = move || if new { std::fs::remove_file(f).unwrap() } else { std::fs::write(f, "committed\n").unwrap() };
                let go_on = half_discarded(&mut app, &ctx, vec![change(&a, if new { New } else { Modified })], halfway, vec![]);
                app.agent_notice(&ctx);
                finish(&mut app, &ctx, go_on);
                app.agent_notice(&ctx);
                app.auto_save_now();
                app.agent.switch_to(0);
                assert!(!app.agent.items.iter().any(|i| matches!(i, Item::Edit(_))), "no card");
                assert_eq!((app.text.as_str(), app.dirty()), (if new { "a\n" } else { "committed\n" }, false));
                assert_eq!(std::fs::read_to_string(&a).ok().as_deref(), (!new).then_some("committed\n"));
                if !new {
                    write_file(&ctx, &mut app, &a, "late\n");
                    let k = last_change(&app);
                    app.agent_edit_decide(&ctx, k, false);
                    assert_eq!(has(&a), "committed\n");
                }
                let _ = std::fs::remove_dir_all(&dir);
            }
        }
    }

    #[test]
    fn a_card_from_before_a_discard_doesnt_bring_the_file_back() {
        use crate::{git::Kind::New, tests::{change, finish, half_discarded}};
        let (dir, ctx, mut app) = asked_about_a("discard-card", true, false);
        let a = dir.join("a.md");
        write_file(&ctx, &mut app, &a, "a\nbetter\n");
        let k = last_change(&app);
        done(&ctx, &mut app);
        let f = a.clone();
        let go_on = half_discarded(&mut app, &ctx, vec![change(&a, New)], move || std::fs::remove_file(f).unwrap(), vec![]);
        finish(&mut app, &ctx, go_on);
        app.agent_edit_decide(&ctx, k, false);
        assert!(!a.exists() && !app.agent_undecided(0));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A quit that goes through in the middle of a discard, or after it.
    #[test]
    fn a_forced_end_leaves_the_line_endings_of_a_discarded_file() {
        use crate::{git::Kind::Modified, tests::{change, finish, half_discarded}};
        let (dir, ctx, mut app) = asked_about("discard-forced", "a\r\nb\r\n", true);
        let a = dir.join("a.md");
        app.agent_stop();
        let f = a.clone();
        let go_on = half_discarded(&mut app, &ctx, vec![change(&a, Modified)], move || std::fs::write(f, "a\nold\n").unwrap(), vec![]);
        app.agent_closing_unasked();
        assert_eq!(has(&a), "a\nold\n");
        finish(&mut app, &ctx, go_on);
        app.agent_closing_unasked();
        assert_eq!((has(&a).as_str(), app.text.as_str()), ("a\nold\n", "a\nold\n"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The window isn't drawn, nothing is unsaved, and line endings are still
    /// to be put back: the quit waits for the discard all the same.
    #[cfg(target_os = "macos")]
    #[test]
    fn a_quit_of_a_hidden_window_waits_for_a_discard() {
        use crate::{git::Kind::Modified, tests::{change, finish, half_discarded}};
        let (dir, ctx, mut app, raw) = leaving("discard-quit", true, true);
        let go_on = half_discarded(&mut app, &ctx, vec![change(&dir.join("b.md"), Modified)], || {}, vec![]);
        let _ = ctx.run_logic(&raw, |ctx| app.quit_asked(ctx));
        assert!(app.asks_before_closing());
        assert_eq!(has(&dir.join("a.md")), "a\nbetter\n", "not on its way out yet");
        finish(&mut app, &ctx, go_on);
        let _ = ctx.run_logic(&raw, |ctx| app.quit_asked(ctx));
        assert!(!app.asks_before_closing());
        assert_eq!(has(&dir.join("a.md")), "a\r\nbetter\r\n");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Its own save says why it can't be, to the assistant only. And no turn
    /// about the file begins before the discard is done.
    #[test]
    fn an_assistant_is_told_that_a_file_is_being_discarded() {
        use crate::{git::Kind::Modified, tests::{change, finish, half_discarded}};
        for front in [true, false] {
            let (dir, ctx, mut app) = asked_about_a("discard-save", false, false);
            let a = dir.join("a.md");
            app.agent.busy = false;
            let go_on = half_discarded(&mut app, &ctx, vec![change(&a, Modified)], || {}, vec![]);
            app.agent_say(&ctx, "Go on");
            assert_eq!((app.agent.busy, app.agent.input.as_str()), (false, "Go on"), "it stays in the box");
            if !front {
                app.switch_tab(&ctx, 1);
            }
            crate::question::count_boxes();
            let said = app.agent_action(&ctx, "save_document", "").unwrap_err();
            assert_eq!(crate::question::count_boxes(), 0);
            assert!(said.contains("is discarding this file's changes right now"), "{said}");
            finish(&mut app, &ctx, go_on);
            assert_eq!(app.agent_action(&ctx, "save_document", ""), Ok("Saved.".into()));
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    /// a.md has text in it that isn't committed, and the assistant was asked
    /// about it. It's connected, and does nothing by itself.
    fn asked_about_edited(name: &str, auto: bool) -> (PathBuf, egui::Context, App, (std::sync::mpsc::Receiver<agent::Cmd>, Sender<Ev>)) {
        let (dir, ctx, mut app) = asked_about_a(name, true, auto);
        std::fs::write(dir.join("a.md"), EDITED).unwrap();
        app.load(&dir.join("a.md"));
        ask(&ctx, &mut app, true, auto);
        crate::setup_fonts(&ctx, None, None, None);
        (app.spell_on, app.sidebar, app.agent.settings.open, app.agent.name) = (false, false, false, "Tidy up".into());
        let keep = stays_at_work(&mut app);
        (dir, ctx, app, keep)
    }

    const EDITED: &str = "committed\nDISCARDED\n";
    const THEIRS: &str = "committed\nDISCARDED\nassistant\n";

    /// Discards the changes to `file`, and `meanwhile` happens before the end.
    fn discard_while(app: &mut App, ctx: &egui::Context, file: &Path, meanwhile: impl FnOnce(&mut App)) {
        use crate::{git::Kind::Modified, tests::{change, finish, half_discarded}};
        let f = file.to_path_buf();
        let go_on = half_discarded(app, ctx, vec![change(file, Modified)], move || std::fs::write(f, "committed\n").unwrap(), vec![]);
        meanwhile(app);
        finish(app, ctx, go_on);
    }

    /// The assistant asks to edit these files.
    fn wants_to_edit(ctx: &egui::Context, app: &mut App, files: &[PathBuf], outdated: bool) -> std::sync::mpsc::Receiver<Option<String>> {
        let (reply, answer) = std::sync::mpsc::channel();
        let choice = |id: &str, kind: &str| Choice { id: id.into(), name: id.into(), kind: kind.into() };
        app.agent_event(ctx, Ev::Ask { title: "Write it".into(), edit: true, files: files.to_vec(), outdated, diff: None, choices: vec![choice("yes", "allow_once"), choice("no", "reject_once")], reply });
        answer
    }

    /// Whatever waits about a file is in the way of its discard: a question
    /// about a file that isn't the conversation's, a change that's only
    /// proposed, and a question that doesn't say which file. Any answer ends
    /// that, and so does Stop.
    #[test]
    fn a_discard_waits_for_every_answer_about_its_files() {
        for (what, how) in ["another file", "proposed", "no file named"].into_iter().flat_map(|w| ["no", "stop"].map(|h| (w, h))) {
            println!("{what}, {how}");
            let (dir, ctx, mut app, _keep) = asked_about_edited("waits-any", false);
            let c = dir.join("c.md");
            std::fs::write(&c, EDITED).unwrap();
            let about = if what == "proposed" { dir.join("a.md") } else { c.clone() };
            let mut time = 0.0;
            assert!(click_discard(&mut app, &ctx, &mut time, &[c.clone()]).0);
            let answer = match what {
                "proposed" => {
                    let _ = send(&ctx, &mut app, write(THEIRS, false));
                    // Its turn is over, or the connection was lost, but the card is there.
                    app.agent.busy = false;
                    None
                }
                _ => Some(wants_to_edit(&ctx, &mut app, if what == "another file" { std::slice::from_ref(&c) } else { &[] }, false)),
            };
            let (goes, said) = click_discard(&mut app, &ctx, &mut time, &[about.clone()]);
            assert!(!goes, "{said}");
            assert!(said.contains(if what == "no file named" { "doesn't say which (conversation “Tidy up”)" } else { "waits for your answer (conversation “Tidy up”)" }), "{said}");
            let k = app.agent.items.len() - 1;
            match (how, &answer) {
                ("stop", _) => app.agent_stop(),
                (_, Some(answer)) => {
                    app.agent_ask_decide(k, &Choice { id: "no".into(), name: "Reject".into(), kind: "reject_once".into() });
                    assert_eq!(answer.recv(), Ok(Some("no".into())));
                }
                _ => app.agent_edit_decide(&ctx, k, false),
            }
            let (goes, said) = click_discard(&mut app, &ctx, &mut time, &[about]);
            assert!(goes, "{said}");
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    /// A conversation that began with a.md is about b.md now. Its connection
    /// still writes a.md, so that isn't discarded while it works.
    #[test]
    fn a_discard_waits_for_the_document_a_connection_began_with() {
        let (dir, ctx, mut app, _keep) = asked_about_edited("began-with", true);
        let a = dir.join("a.md");
        done(&ctx, &mut app);
        to_b(&ctx, &mut app);
        app.agent_say(&ctx, "And this one");
        let _keep = stays_at_work(&mut app);
        assert!(app.agent.aim.turn == app.draft_id && app.agent.aim.conn.0 == a);
        let mut time = 0.0;
        let (goes, said) = click_discard(&mut app, &ctx, &mut time, &[a.clone()]);
        assert!(!goes && said.contains("can also change “a.md”"), "{said}");
        // Also if it had begun: nothing gets in, and nothing comes back.
        discard_while(&mut app, &ctx, &a, |app| {
            let (_, answer) = send(&ctx, app, write(THEIRS, false));
            assert_eq!(answer.try_recv(), Err(std::sync::mpsc::TryRecvError::Disconnected));
        });
        let said = &app.agent.items;
        assert!(said.iter().any(|i| matches!(i, Item::Note(n) if n.contains("“a.md” while its changes were being discarded"))));
        app.auto_save_now();
        assert_eq!((a_tab(&app, &dir).text.as_str(), has(&a).as_str()), ("committed\n", "committed\n"));
        app.agent_stop();
        assert!(click_discard(&mut app, &ctx, &mut time, &[a]).0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// After Stop nothing goes in any more, whatever was turned on or approved,
    /// and nobody is asked: not during a discard, and not after it.
    #[test]
    fn a_stopped_assistant_changes_nothing_through_markcraft() {
        for auto in [true, false] {
            for approved in [true, false] {
                println!("auto {auto}, approved {approved}");
                let (dir, ctx, mut app, _keep) = asked_about_edited("stopped", auto);
                let a = dir.join("a.md");
                app.agent_stop();
                let late = |app: &mut App| {
                    let n = app.agent.items.len();
                    assert_eq!(send(&ctx, app, write(THEIRS, approved)).0, Some(false));
                    assert_eq!(wants_to_edit(&ctx, app, &[a.clone()], false).recv(), Ok(None));
                    assert_eq!(app.agent.items.len(), n, "nothing is asked or said");
                };
                late(&mut app);
                assert_eq!(app.text, EDITED);
                discard_while(&mut app, &ctx, &a, late);
                late(&mut app);
                app.auto_save_now();
                assert_eq!((app.text.as_str(), has(&a).as_str()), ("committed\n", "committed\n"));
                let _ = std::fs::remove_dir_all(&dir);
            }
        }
    }

    /// What an assistant asks about a file during its discard is refused. An
    /// edit made from what it had before that is never let through unasked.
    #[test]
    fn an_edit_from_before_a_discard_isnt_accepted_automatically() {
        let (dir, ctx, mut app, _keep) = asked_about_edited("outdated", true);
        let c = dir.join("c.md");
        let waits = |app: &App| matches!(app.agent.items.last(), Some(Item::Ask(a)) if a.answer.is_none());
        assert_eq!(wants_to_edit(&ctx, &mut app, &[c.clone()], false).recv(), Ok(Some("yes".into())));
        discard_while(&mut app, &ctx, &c, |app| {
            assert_eq!(wants_to_edit(&ctx, app, &[c.clone()], false).recv(), Ok(Some("no".into())));
            assert_eq!(wants_to_edit(&ctx, app, &[dir.join("d.md")], false).recv(), Ok(Some("yes".into())), "another file");
            assert!(!waits(app));
            let _answer = wants_to_edit(&ctx, app, &[], false);
            assert!(waits(app), "it may be that file");
        });
        let _answer = wants_to_edit(&ctx, &mut app, &[c.clone()], true);
        assert!(waits(&app));
        // The document of the turn was sent with the message.
        assert_eq!(wants_to_edit(&ctx, &mut app, &[dir.join("a.md")], true).recv(), Ok(Some("yes".into())));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A program that writes the file by itself can't be kept from it. Then
    /// it's said, instead of that the changes were discarded.
    #[test]
    fn a_file_written_again_during_a_discard_is_named() {
        for (new, when) in [false, true].into_iter().flat_map(|n| ["before git's last look", "after it", "never"].map(|w| (n, w))) {
            println!("new {new}, written {when}");
            let (dir, ctx, mut app, _keep) = asked_about_edited("again", false);
            let git = |args: &[&str]| assert!(std::process::Command::new("git").arg("-C").arg(&dir).args(args).output().unwrap().status.success());
            let a = dir.join("a.md");
            git(&["init", "-q"]);
            git(&["config", "core.autocrlf", "false"]);
            std::fs::write(&a, "committed\n").unwrap();
            git(&["add", if new { "b.md" } else { "." }]);
            git(&["-c", "user.name=Test", "-c", "user.email=test@example.invalid", "commit", "-qm", "x"]);
            std::fs::write(&a, EDITED).unwrap();
            app.agent_stop();
            let list = vec![crate::tests::change(&a, if new { crate::git::Kind::New } else { crate::git::Kind::Modified })];
            let (root, f) = (dir.clone(), a.clone());
            app.discard_start(&ctx, crate::ToDiscard::new(list), move |list| {
                // (Not into the person's Trash.)
                if new { std::fs::remove_file(&f).unwrap() } else { crate::git::discard(&root, list).unwrap() }
                if when.starts_with("before") {
                    std::fs::write(&f, THEIRS).unwrap();
                }
                Ok(())
            });
            app.wait_for_git();
            if when.starts_with("after") {
                std::fs::write(&a, THEIRS).unwrap();
            }
            while app.discarding() {
                app.git_poll(&ctx);
            }
            let (said, bad) = app.git_ui.status.clone().unwrap();
            if when == "never" {
                assert_eq!((said.as_str(), bad), ("Changes discarded.", false));
                assert_eq!(app.text, if new { EDITED } else { "committed\n" });
            } else {
                assert!(bad && !said.contains("Changes discarded"), "{said}");
                assert!(said.contains(if new { "“a.md” is there again" } else { "“a.md” may not be as it was in the last commit" }), "{said}");
                assert_eq!((app.text.as_str(), has(&a).as_str()), (THEIRS, THEIRS), "the tab shows what the file has");
            }
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    /// However much is in the way, the title and the buttons stay in the
    /// smallest window, and Escape is Cancel.
    #[test]
    fn the_discard_question_fits_the_smallest_window() {
        for n in [1, 3, 14] {
            println!("{n}");
            let (dir, ctx, mut app, _keep) = asked_about_edited("fits", false);
            app.agent_stop();
            app.agent.name = "A conversation with a long name, as they often have".into();
            let files: Vec<PathBuf> = (0..n).map(|i| dir.join(format!("chapter-{i}-with-a-long-name.md"))).collect();
            for f in &files {
                std::fs::write(f, "x\n").unwrap();
                app.agent.items.push(Item::Edit(Edit { lines: vec![], text: "x\n".into(), state: EditState::Waiting, reply: None, disk_before: Some((f.clone(), "y\n".into())) }));
            }
            app.git_ui.confirm_discard = Some(crate::ToDiscard::new(files.iter().map(|f| crate::tests::change(f, crate::git::Kind::Modified)).collect()));
            let size = Vec2::new(560.0, 380.0);
            let mut time = 0.0;
            let mut frame = |app: &mut App, events| {
                time += 0.1;
                crate::tests::frame_sized(app, &ctx, size, time, events, false)
            };
            for _ in 0..5 {
                frame(&mut app, vec![]);
            }
            let out = frame(&mut app, vec![]);
            let inside = egui::Rect::from_min_size(egui::Pos2::ZERO, size);
            for want in ["Discard Changes?", "Discard", "Cancel"] {
                let seen = out.shapes.iter().any(|s| matches!(&s.shape, egui::Shape::Text(t) if t.galley.text() == want && {
                    let r = t.galley.rect.translate(t.pos.to_vec2());
                    inside.contains_rect(r) && s.clip_rect.contains_rect(r)
                }));
                assert!(seen, "{want}");
            }
            let first = out.shapes.iter().find_map(|s| match &s.shape {
                egui::Shape::Text(t) if t.galley.text().contains("chapter-0-with-a-long-name.md” waits") => Some((t.pos.y, s.clip_rect)),
                _ => None,
            });
            assert!(first.is_some_and(|(y, clip)| clip.y_range().contains(y + 10.0)), "the first reason is seen: {first:?}");
            let key = |pressed| egui::Event::Key { key: Key::Escape, physical_key: None, pressed, repeat: false, modifiers: Default::default() };
            frame(&mut app, vec![key(true), key(false)]);
            assert!(app.git_ui.confirm_discard.is_none() && !app.discarding(), "Escape");
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    /// Accept and Reject can both be impossible: the document was edited, and
    /// its file can't be written. The question says the way out, and it works.
    #[test]
    fn a_change_that_cant_be_decided_doesnt_keep_a_file_from_being_discarded() {
        let (dir, ctx, mut app, _keep) = asked_about_edited("undecidable", false);
        let a = dir.join("a.md");
        write_file(&ctx, &mut app, &a, "better\n");
        done(&ctx, &mut app);
        app.text.push_str("mine\n");
        let k = last_change(&app);
        let mut time = 0.0;
        assert!(!click_discard(&mut app, &ctx, &mut time, &[a.clone()]).1.contains("delete the conversation"));
        let mut rights = std::fs::metadata(&a).unwrap().permissions();
        rights.set_readonly(true);
        std::fs::set_permissions(&a, rights).unwrap();
        app.agent_edit_decide(&ctx, k, true);
        app.agent_edit_decide(&ctx, k, false);
        assert!(*state(&app, k) == EditState::Waiting);
        let (goes, said) = click_discard(&mut app, &ctx, &mut time, &[a.clone()]);
        assert!(!goes && said.contains("If neither works, delete the conversation"), "{said}");
        assert!(app.agent_delete_session(&ctx));
        assert!(click_discard(&mut app, &ctx, &mut time, &[a.clone()]).0);
        #[allow(clippy::permissions_set_readonly_false)]
        {
            let mut rights = std::fs::metadata(&a).unwrap().permissions();
            rights.set_readonly(false); // (or Windows won't delete it)
            std::fs::set_permissions(&a, rights).unwrap();
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A document closed during a turn keeps its text for when the change is
    /// decided. If the file is discarded first, that text went with it.
    #[test]
    fn a_closed_documents_discarded_text_doesnt_come_back() {
        let (dir, ctx, mut app, _keep) = asked_about_edited("closed", false);
        let a = dir.join("a.md");
        app.close_tab(&ctx, 0);
        assert_eq!(app.drafts.closed.len(), 1);
        app.agent_stop();
        discard_while(&mut app, &ctx, &a, |_| {});
        write_file(&ctx, &mut app, &a, "late\n");
        app.closed_come_back(&ctx);
        assert_eq!((app.docs.len(), app.drafts.closed.len()), (1, 0));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
