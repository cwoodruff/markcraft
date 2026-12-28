//! The AI agent panel on the right of the window: pick an agent (Claude
//! Code, GitHub Copilot, Ollama, oMLX), chat about the open document, and
//! accept or reject its edits and commands, or let them through on their own
//! with the two auto-accept settings.

use crate::agent::{self, Choice, DiffLine, Ev, Kind, Scope};
use crate::App;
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
    /// The command / server address being edited in the settings.
    edit_line: Option<(usize, String)>,
    /// Try connecting again then (after starting Ollama).
    retry_at: Option<Instant>,
    /// The session shown (its fields are the ones above) and its name.
    name: String,
    active: usize,
    /// Every session, in order; the shown one's slot is empty while shown.
    sessions: Vec<Session>,
    /// Asking before deleting the shown session.
    confirm_delete: bool,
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
}

/// Whether putting in `new` could drop words the person wrote that the agent
/// hasn't seen. `known` is the text the agent has for certain, `now` the
/// document's. When the person only added something in one place since, and
/// it's still in `new` next to the same word, nothing is lost. When unsure, yes.
///
/// Known limits:
/// - MarkCraft can't see an agent read the file on disk. One that was given
///   the whole text here and then works from an older file anyway isn't noticed.
/// - A short word can be mistaken for the same word elsewhere, when the word
///   next to it is the same too.
/// - Words added in several places always ask, even when all are kept.
fn drops_words(known: Option<&str>, now: &str, new: &str) -> bool {
    let plain = |t: &str| t.replace("\r\n", "\n");
    let (now, new) = (plain(now), plain(new));
    if now == new {
        return false;
    }
    let Some(known) = known.map(plain) else { return true };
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
        return lines(&known) != lines(&now);
    }
    // In whole words, and with the word before or after.
    let word_start = |t: &str| t.rfind(char::is_whitespace).map_or(0, |i| i + t[i..].chars().next().map_or(0, char::len_utf8));
    let word_end = |t: &str| t.find(char::is_whitespace).unwrap_or(t.len());
    let start = word_start(&now[..from + added.len() - added.trim_start().len()]);
    let end = from + added.trim_end().len();
    let end = end + word_end(&now[end..]);
    let (before, rest) = (now[..start].trim_end(), now[end..].trim_start());
    // Where a text has these words (not as part of longer ones).
    let places = |t: &str, words: &str| -> Vec<usize> {
        let alone = |a: Option<char>, b: Option<char>| !(a.is_some_and(char::is_alphanumeric) && b.is_some_and(char::is_alphanumeric));
        t.match_indices(words)
            .map(|(i, _)| i)
            .filter(|&i| alone(t[..i].chars().next_back(), words.chars().next()) && alone(words.chars().next_back(), t[i + words.len()..].chars().next()))
            .collect()
    };
    let kept = |words: &str| places(&new, words).len() >= places(&now, words).len();
    let words = &now[start..end];
    let with_before = if before.is_empty() { places(new.trim_start(), words).first() == Some(&0) } else { kept(&now[word_start(before)..end]) };
    let with_after = if rest.is_empty() {
        let t = new.trim_end();
        places(t, words).last().is_some_and(|i| i + words.len() == t.len())
    } else {
        kept(&now[start..now.len() - rest.len() + word_end(rest)])
    };
    !(with_before || with_after)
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

/// One conversation with an agent, kept while another is shown. Sessions in
/// the background keep running (their agent can finish its turn).
#[derive(Default)]
struct Session {
    name: String,
    /// Which agent (index into the settings' agents).
    agent: usize,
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

    /// MarkCraft saved a document: `path` has `text` now. That's what a later
    /// Reject puts back, and what an agent's own change is told apart from.
    pub(crate) fn saved(&mut self, path: &Path, text: &str) {
        let shown = (&mut self.watch, &self.items, &mut self.aim);
        for (watch, items, aim) in self.sessions.iter_mut().map(|s| (&mut s.watch, &s.items, &mut s.aim)).chain([shown]) {
            if let Some(w) = watch.as_mut().filter(|w| agent::same_file(&w.path, path)) {
                w.text = text.to_string();
                w.modified = None; // look again: the agent may write right after
            }
            for (k, m) in &mut aim.edits {
                if matches!(items.get(*k), Some(Item::Edit(Edit { disk_before: Some((p, _)), .. })) if agent::same_file(p, path)) {
                    m.saved_since = true;
                }
            }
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
        let agent = self.settings.selected;
        self.sessions.push(Session { name: NEW_SESSION.into(), agent, ..Default::default() });
        self.switch_to(self.sessions.len() - 1);
    }

    /// Deletes the shown session (stopping its agent) and shows a neighbour.
    fn delete_session(&mut self) {
        let gone = self.take_shown();
        drop(gone); // ends its agent program
        self.sessions.remove(self.active);
        if self.sessions.is_empty() {
            self.sessions.push(Session { name: NEW_SESSION.into(), agent: self.settings.selected, ..Default::default() });
        }
        self.active = self.active.min(self.sessions.len() - 1);
        let next = std::mem::take(&mut self.sessions[self.active]);
        self.show(next);
    }

    /// Each session's name and agent, and whether it's working.
    fn session_list(&self) -> Vec<(String, String, bool)> {
        let agent_name = |k: usize| self.settings.agents.get(k).map(|a| a.name.clone()).unwrap_or_default();
        self.sessions
            .iter()
            .enumerate()
            .map(|(k, s)| {
                if k == self.active {
                    (self.name.clone(), agent_name(self.settings.selected), self.busy)
                } else {
                    (s.name.clone(), agent_name(s.agent), s.busy)
                }
            })
            .collect()
    }

    /// Saves every session's conversation (its words; cards become notes).
    fn save_sessions(&self) {
        let Some(path) = sessions_path() else { return };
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
                let (name, agent, items) = if k == self.active { (&self.name, self.settings.selected, &self.items) } else { (&s.name, s.agent, &s.items) };
                serde_json::json!({ "name": name, "agent": agent, "items": items.iter().filter_map(item_json).collect::<Vec<_>>() })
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
        let saved = sessions_path().and_then(|p| std::fs::read_to_string(p).ok()).and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok());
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
                        Session {
                            name: s["name"].as_str().unwrap_or(NEW_SESSION).to_string(),
                            agent: s["agent"].as_u64().unwrap_or(0) as usize,
                            items,
                            ..Default::default()
                        }
                    })
                    .collect()
            })
            .unwrap_or_default();
        if list.is_empty() {
            list.push(Session { name: NEW_SESSION.into(), agent: self.settings.selected, ..Default::default() });
        }
        let active = saved.as_ref().and_then(|v| v["active"].as_u64()).unwrap_or(0) as usize;
        self.sessions = list;
        self.active = active.min(self.sessions.len() - 1);
        let shown = std::mem::take(&mut self.sessions[self.active]);
        self.show(shown);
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
            edit_line: None,
            retry_at: None,
            name: NEW_SESSION.into(),
            active: 0,
            sessions: Vec::new(),
            confirm_delete: false,
            renaming: None,
            scope_once: None,
            prompt_once: None,
            drafting_commit: false,
            rename_fresh: false,
            aim: Aim::default(),
            undo: Vec::new(),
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
        let now = if i == self.active { &self.text } else { &self.docs[i].text };
        if now != text && !from.contains(&now.as_str()) {
            let name = if i == self.active { self.doc_name() } else { self.docs[i].title() };
            return Err(format!("“{name}” has been edited since the assistant read it, so this change no longer fits and nothing was changed."));
        }
        // The agent has the new text only if it had the rest of the old one.
        let now = now.clone();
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
        self.agent_doc(id).is_some_and(|(now, _)| {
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
        let Some(i) = self.agent_tab(id) else { return String::new() };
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
        self.agent.conn = Some(agent::connect(&def, cwd, doc, ctx.clone()));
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
        if msg.is_empty() || self.agent.busy {
            return;
        }
        self.agent_connect(ctx);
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
                Ok(t) => self.agent_told(doc, t.replace("\r\n", "\n")),
                Err(_) => drop(aim.knows.remove(&doc)),
            }
        } else if !acp && whole {
            // A local model can't read files: it has only what it's given.
            self.agent_told(doc, self.text.clone());
        }
        // Agents that write the file directly: notice what they change.
        self.agent.watch = acp.then(|| {
            let text = std::fs::read_to_string(&path).unwrap_or_default();
            Watch { modified: std::fs::metadata(&path).and_then(|m| m.modified()).ok(), path: path.clone(), doc, text, checked: Instant::now(), trusted: false }
        });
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
            Ev::Ask { title, edit, diff, choices, reply } => Ev::Ask { title: tidy(title), edit, diff, choices, reply },
            other => other,
        };
        let items = &mut self.agent.items;
        match e {
            Ev::Status { connected, note } => {
                self.agent.connected = connected;
                self.agent.status = note;
            }
            Ev::Models(m) => {
                let def = &mut self.agent.settings.agents[self.agent.settings.selected];
                if def.model.is_empty() || !m.contains(&def.model) {
                    def.model = m.first().cloned().unwrap_or_default();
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
            Ev::Ask { title, edit, diff, choices, reply } => {
                let auto = if edit { auto_edits } else { auto_commands };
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
                    items.push(Item::Ask(Ask { title, edit, diff, choices, answer: None, reply: Some(Reply::Agent(reply)) }));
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
                    let _ = reply.send(text);
                } else {
                    self.agent.items.push(Item::Error("The assistant wanted to read a document that has been closed.".into()));
                }
            }
            Ev::WriteDoc { .. } | Ev::EditDoc { .. } => {
                let (text, approved, passage, reply) = match e {
                    Ev::WriteDoc { text, approved, reply } => (text, approved, None, reply),
                    Ev::EditDoc { base, text, reply } => (text, false, Some(base), reply),
                    _ => return,
                };
                let id = self.agent_aim();
                let open = self.agent_doc(id).map(|d| d.0.to_string());
                // The text it was made from. One passage of the live text
                // keeps all the rest, whatever the agent has seen of it.
                let drops = passage.is_none() && self.agent_drops(id, &text);
                let passage_only = passage.is_some();
                let seen = passage.or_else(|| self.agent.aim.seen.get(&id).cloned()).unwrap_or_default();
                let auto = approved || auto_edits;
                if let Some(base) = open.filter(|now| !auto || (drops && *now == seen)) {
                    if self.agent.conn.as_ref().is_some_and(|c| c.cancel.load(std::sync::atomic::Ordering::Relaxed)) {
                        // Stopped: nobody is asked any more.
                        let _ = reply.send(Err(STOPPED.into()));
                        return;
                    }
                    if auto {
                        let say = format!("{} {ACCEPT_REPLACES}", self.agent_held_back(id));
                        self.agent.items.push(Item::Error(say));
                    }
                    let lines = agent::diff(&base, &text);
                    self.agent.aim.edits.insert(self.agent.items.len(), Made { doc: id, base, drops, passage: passage_only, saved_since: false });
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
                    let r = self.agent_action(ctx, &what, &arg);
                    let _ = reply.send(r);
                } else {
                    let title = match what.as_str() {
                        "save_document" => "Save the document".to_string(),
                        _ => format!("Open {arg}"),
                    };
                    let choices = vec![
                        Choice { id: "allow".into(), name: "Allow".into(), kind: "allow_once".into() },
                        Choice { id: "reject".into(), name: "Don't allow".into(), kind: "reject_once".into() },
                    ];
                    items.push(Item::Ask(Ask { title, edit: false, diff: None, choices, answer: None, reply: Some(Reply::Action { what, arg, reply }) }));
                }
            }
            Ev::Done(reason) => {
                self.agent.busy = false;
                if reason == "cancelled" {
                    items.push(Item::Note("Stopped.".into()));
                } else if reason == "refusal" {
                    items.push(Item::Note("The agent declined.".into()));
                }
                self.agent_watch_now(ctx);
                self.agent.watch = None;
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
                self.agent_watch_now(ctx);
                self.agent.watch = None;
                self.agent_close_waiting();
                // The message may not have reached the agent.
                self.agent.aim.knows.clear();
                self.agent.aim.knew.clear();
            }
        }
    }

    /// Stops the turn. The agent may be waiting for an answer: it gets one.
    fn agent_stop(&mut self) {
        if let Some(c) = &self.agent.conn {
            c.stop();
        }
        self.agent_close_waiting();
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

    fn agent_watch_now(&mut self, ctx: &egui::Context) {
        let Some(w) = self.agent.watch.as_mut() else { return };
        w.checked = Instant::now();
        let modified = std::fs::metadata(&w.path).and_then(|m| m.modified()).ok();
        if modified == w.modified {
            return;
        }
        w.modified = modified;
        let Ok(now) = std::fs::read_to_string(&w.path) else { return };
        let before = std::mem::replace(&mut w.text, now.clone());
        let (path, id, trusted) = (w.path.clone(), w.doc, w.trusted);
        let open = self.agent_doc(id).map(|d| d.0.to_string());
        if now == before || open.as_ref() == Some(&now) {
            return;
        }
        // Its version may lack what the document has besides, saved or not.
        let drops = self.agent_drops(id, &now);
        let mut say = self.agent_held_back(id);
        // Until it's in the document, the document shows as unsaved.
        self.agent_on_disk(id, &path, &now);
        if self.agent.settings.auto_edits || trusted {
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
                // (Auto Save doesn't try a text again that it couldn't save.)
                let auto_save = self.auto_save && self.agent_tab(id).is_some_and(|i| self.save_problem(i).is_none());
                say += if auto_save { " The file has the assistant's version until Auto Save writes your text to it." } else { " The file has the assistant's version until you save yours." };
            }
            self.agent.items.push(Item::Error(format!("{say} {ACCEPT_REPLACES}")));
        }
        // (Its document closed: Reject can still put the file back.)
        let base = open.unwrap_or_else(|| before.clone());
        let lines = agent::diff(&base, &now);
        self.agent.aim.edits.insert(self.agent.items.len(), Made { doc: id, base, drops, passage: false, saved_since: false });
        self.agent.items.push(Item::Edit(Edit { lines, text: now, state: EditState::Waiting, reply: None, disk_before: Some((path, before)) }));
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
            // The watch goes when the turn ends. After Stop, or when the
            // connection was lost, that may never be heard.
            let at_work = conn.as_ref().is_some_and(|c| !c.cancel.load(std::sync::atomic::Ordering::Relaxed))
                && (connected || status.starts_with("Starting"))
                && watch.as_ref().is_some_and(|w| w.doc == id && agent::same_file(&w.path, path));
            for (k, m) in aim.edits.iter().filter(|(_, m)| m.doc == id && !m.saved_since) {
                let Some(Item::Edit(Edit { state: EditState::Waiting, disk_before: Some((_, before)), .. })) = items.get(*k) else { continue };
                if m.drops {
                    return false;
                }
                // (`before`: an earlier change was accepted.)
                held |= at_work && (m.base == *text || before == text);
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
        let made = self.agent.aim.edits.get(&k).cloned().unwrap_or_default();
        let saved_since = made.saved_since;
        // Accept: only in the document it was made for. If that can't be
        // done, the change isn't accepted and can still be rejected.
        if accept {
            let Made { doc: id, base, passage, .. } = made;
            let mut from = vec![base.as_str()];
            from.extend(disk.as_ref().map(|d| d.1.as_str()));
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
            let now = std::fs::read_to_string(&path).ok();
            let newer = self.agent.items[k + 1..].iter().any(|i| matches!(i, Item::Edit(e) if e.state == EditState::Waiting && e.disk_before.as_ref().is_some_and(|d| d.0 == path)));
            if newer && !saved_since && now.as_ref() != Some(&before) {
                self.agent.items.push(Item::Error("The assistant changed the file again after this change. Reject the newer change first.".into()));
                return;
            }
            if saved_since || now.as_ref().is_some_and(|now| *now != proposed && *now != before) {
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
    }

    /// Notes that document `id`'s file has `text`, if `path` is its file.
    fn agent_on_disk(&mut self, id: u64, path: &Path, text: &str) {
        let Some(i) = self.agent_tab(id) else { return };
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
        let text = text.replace("\r\n", "\n");
        if self.path.as_ref().is_some_and(|p| agent::same_file(p, path)) {
            self.saved_text = text.clone();
        }
        for (i, d) in self.docs.iter_mut().enumerate() {
            if i != self.active && d.path.as_ref().is_some_and(|p| agent::same_file(p, path)) {
                d.saved_text = text.clone();
            }
        }
    }

    fn agent_ask_decide(&mut self, ctx: &egui::Context, k: usize, choice: &Choice) {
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
                let r = if allow { self.agent_action(ctx, &what, &arg) } else { Err("The person didn't allow it.".into()) };
                let _ = reply.send(r);
            }
        }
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
                let mut sel = self.agent.settings.selected;
                egui::ComboBox::from_id_salt("agent-pick").selected_text(names.get(sel).cloned().unwrap_or_default()).width(150.0).show_ui(ui, |ui| {
                    for (k, n) in names.iter().enumerate() {
                        ui.selectable_value(&mut sel, k, n);
                    }
                });
                if sel != self.agent.settings.selected && !self.agent.busy {
                    self.agent.settings.selected = sel;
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
                    self.agent.delete_session();
                    self.agent.save_sessions();
                } else {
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
        // Ollama installed but not running: offer to start it.
        let cur = &self.agent.settings.agents[self.agent.settings.selected];
        if cur.kind == Kind::Local && !self.agent.connected && cur.name.to_lowercase().contains("ollama") && self.agent.status.contains("isn't running") {
            if let Some(prog) = agent::find_program("ollama") {
                ui.horizontal(|ui| {
                    ui.add_space(18.0);
                    if ui.add(secondary("Start Ollama", &p)).clicked() {
                        let _ = std::process::Command::new(prog)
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
                if (r.lost_focus() || ui.input(|i| i.key_pressed(Key::Enter))) && line.trim() != current && !line.trim().is_empty() {
                    let a = &mut self.agent.settings.agents[sel];
                    match a.kind {
                        Kind::Acp => {
                            let mut parts = line.split_whitespace().map(String::from);
                            a.command = parts.next().unwrap_or_default();
                            a.args = parts.collect();
                        }
                        Kind::Local => a.url = line.trim().to_string(),
                    }
                    self.agent.edit_line = None;
                    reconnect = true;
                    save = true;
                }
                if ui.small_button("Reconnect").clicked() {
                    reconnect = true;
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
                            .hint_text(format!("Message {}…", self.agent.settings.agents[sel].name))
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
                    } else if ui.add_enabled(!self.agent.input.trim().is_empty(), primary("Send", &p)).clicked() {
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
            self.agent_ask_decide(&ctx, k, &c);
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
                self.agent.delete_session();
                self.agent.save_sessions();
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
        let dir = std::env::temp_dir().join(format!("markcraft-aim-{name}-{}", std::process::id()));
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
}
