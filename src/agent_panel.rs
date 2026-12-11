//! The AI agent panel on the right of the window: pick an agent (Claude
//! Code, GitHub Copilot, Ollama, oMLX), chat about the open document, and
//! accept or reject its edits and commands, or let them through on their own
//! with the two auto-accept settings.

use crate::agent::{self, Choice, DiffLine, Ev, Kind, Scope};
use crate::App;
use eframe::egui::{self, Align, Color32, CornerRadius, FontId, Key, Layout, RichText, Stroke, Vec2};
use std::path::PathBuf;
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
        let _ = std::fs::write(path, serde_json::to_string_pretty(&v).unwrap_or_default());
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
        };
        p.load_sessions();
        p
    }
}

const REJECTED: &str = "The person rejected this change.";

impl App {
    /// Shows or hides the panel.
    pub(crate) fn toggle_agent_panel(&mut self) {
        self.agent.settings.open = !self.agent.settings.open;
        self.agent.settings.save();
    }

    /// Where the agent sees the document: its file, or (not saved yet) a
    /// working copy in the temporary folder.
    fn agent_doc_path(&self) -> PathBuf {
        self.path.clone().unwrap_or_else(|| std::env::temp_dir().join("MarkCraft").join(format!("{}.md", self.doc_name().trim_end_matches(".md"))))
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
        self.agent.models.clear();
        self.agent.connected = false;
        self.agent.status = format!("Starting {}…", def.name);
        let doc = agent::DocInfo { path: self.agent_doc_path() };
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
        // Agents that write the file directly: notice what they change.
        self.agent.watch = acp.then(|| {
            let text = std::fs::read_to_string(&path).unwrap_or_default();
            Watch { modified: std::fs::metadata(&path).and_then(|m| m.modified()).ok(), path: path.clone(), text, checked: Instant::now(), trusted: false }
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
                if self.path.is_none() {
                    return Err("The document hasn't been saved yet; the person has to choose where.".into());
                }
                if self.save() { Ok("Saved.".into()) } else { Err("Saving failed.".into()) }
            }
            "open_file" => {
                let p = PathBuf::from(arg);
                if !p.is_file() {
                    return Err(format!("There's no file at {arg}."));
                }
                self.open_file(ctx, &p);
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
            Ev::ReadDoc { reply } => {
                let _ = reply.send(self.text.clone());
            }
            Ev::WriteDoc { text, approved, reply } => {
                if approved || auto_edits {
                    self.agent_apply(ctx, text);
                    let _ = reply.send(Ok(()));
                } else {
                    let lines = agent::diff(&self.text, &text);
                    self.agent.items.push(Item::Edit(Edit { lines, text, state: EditState::Waiting, reply: Some(reply), disk_before: None }));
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
                self.agent.watch = None;
                self.agent_close_waiting();
            }
        }
    }

    /// When a turn ends, questions it left open can't be answered any more.
    fn agent_close_waiting(&mut self) {
        for i in &mut self.agent.items {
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
        if now == w.text || now == self.text {
            w.text = now;
            return;
        }
        let before = std::mem::replace(&mut w.text, now.clone());
        let path = w.path.clone();
        let saved_file = self.path.as_ref().is_some_and(|p| agent::same_file(p, &path));
        if self.agent.settings.auto_edits || w.trusted {
            self.agent_apply(ctx, now.clone());
            if saved_file {
                self.saved_text = now;
            }
        } else {
            let lines = agent::diff(&self.text, &now);
            self.agent.items.push(Item::Edit(Edit { lines, text: now, state: EditState::Waiting, reply: None, disk_before: Some((path, before)) }));
        }
    }

    fn agent_edit_decide(&mut self, ctx: &egui::Context, k: usize, accept: bool) {
        let Some(Item::Edit(e)) = self.agent.items.get_mut(k) else { return };
        if e.state != EditState::Waiting {
            return;
        }
        e.state = if accept { EditState::Accepted } else { EditState::Rejected };
        let reply = e.reply.take();
        let text = e.text.clone();
        let disk = e.disk_before.clone();
        if let Some(r) = reply {
            let _ = r.send(if accept { Ok(()) } else { Err(REJECTED.into()) });
        }
        match (accept, disk) {
            (true, Some((path, _))) => {
                self.agent_apply(ctx, text.clone());
                if self.path.as_ref().is_some_and(|p| agent::same_file(p, &path)) {
                    self.saved_text = text;
                }
            }
            (true, None) => self.agent_apply(ctx, text),
            // Put the file back as it was.
            (false, Some((path, before))) => {
                let _ = std::fs::write(&path, &before);
                if let Some(w) = self.agent.watch.as_mut() {
                    w.text = before;
                    w.modified = std::fs::metadata(&path).and_then(|m| m.modified()).ok();
                }
            }
            (false, None) => {}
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
                                ui.horizontal(|ui| {
                                    if ui.add(primary("Accept", &p)).clicked() {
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
            if let Some(c) = &self.agent.conn {
                c.stop();
            }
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
}
