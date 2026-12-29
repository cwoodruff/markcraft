//! AI agents for the right-hand panel.
//!
//! Two ways in, both running on this computer:
//! - **ACP** (Agent Client Protocol): the app starts an agent program (Claude
//!   Code's ACP adapter, `copilot --acp`) and talks JSON-RPC to it over its
//!   stdin/stdout. The agent signs itself in; the app never holds a key.
//! - **Local model servers** (Ollama, oMLX, MTPLX): their OpenAI-style
//!   `/chat/completions` endpoint, streamed, with a few tools so the model can
//!   read and edit the open document.
//!
//! Each connection runs on its own thread. It reports to the panel with
//! [`Ev`]s; anything that needs the document or the person's OK (reading the
//! document, an edit, a command) is an `Ev` carrying a reply channel.

use serde_json::{Value, json};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, OnceLock};

use crate::discard_gate::{Gate, Known};
use crate::line_endings::{Endings, plain};

// ------------------------------------------------------------------ settings

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    /// An agent program spoken to over ACP.
    Acp,
    /// A local server with an OpenAI-style chat endpoint.
    Local,
}

#[derive(Clone, Debug, PartialEq)]
pub struct AgentDef {
    pub name: String,
    pub kind: Kind,
    /// ACP: the program and its arguments.
    pub command: String,
    pub args: Vec<String>,
    /// Local: the server's address (ending in /v1) and the model ("" = first).
    pub url: String,
    pub model: String,
}

/// The five agents the panel starts with.
pub fn default_agents() -> Vec<AgentDef> {
    let acp = |name: &str, command: &str, args: &[&str]| AgentDef {
        name: name.into(),
        kind: Kind::Acp,
        command: command.into(),
        args: args.iter().map(|s| s.to_string()).collect(),
        url: String::new(),
        model: String::new(),
    };
    let local = |name: &str, url: &str| AgentDef {
        name: name.into(),
        kind: Kind::Local,
        command: String::new(),
        args: Vec::new(),
        url: url.into(),
        model: String::new(),
    };
    vec![
        acp("Claude Code", "npx", &["-y", "@agentclientprotocol/claude-agent-acp"]),
        acp("GitHub Copilot", "copilot", &["--acp"]),
        local("Ollama", "http://localhost:11434/v1"),
        local("oMLX", "http://localhost:8000/v1"),
        local(MTPLX, "http://localhost:8000/v1"),
    ]
}

const MTPLX: &str = "MTPLX";

/// The address a local server's entry starts with, if it's one of ours.
pub fn default_url(name: &str) -> Option<String> {
    default_agents().into_iter().find(|a| a.kind == Kind::Local && a.name.eq_ignore_ascii_case(name)).map(|a| a.url)
}

/// A typed server address as MarkCraft uses it: with http:// and, if it has no
/// path, /v1. Otherwise why it can't be used.
pub fn normalize(typed: &str) -> Result<String, String> {
    let typed = typed.trim();
    let unclear = || "This isn't an address MarkCraft can use. Type it like this: http://localhost:8000/v1".to_string();
    let lower = typed.to_ascii_lowercase();
    if lower.starts_with("https:") {
        return Err("MarkCraft can't use https addresses yet. Use one that starts with http://".into());
    }
    // (Without "://", `localhost:8001` would be read as a scheme. A port alone
    // would be read as an IP address.)
    let full = match typed.contains("://") {
        true => typed.to_string(),
        false if typed.is_empty() || lower.starts_with("http:") || typed.bytes().all(|b| b.is_ascii_digit()) => return Err(unclear()),
        false => format!("http://{typed}"),
    };
    let mut url = url::Url::parse(&full).map_err(|_| unclear())?;
    if url.scheme() != "http" {
        return Err("MarkCraft can only use addresses that start with http://".into());
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err("Leave out the user name and password: MarkCraft can't use them in an address.".into());
    }
    if url.query().is_some() || url.fragment().is_some() {
        return Err("Leave out the part from ? or # on: MarkCraft can't use it in an address.".into());
    }
    let path = url.path().trim_end_matches('/').to_string();
    url.set_path(if path.is_empty() { "/v1" } else { &path });
    Ok(url.to_string())
}

/// True when the address is on another computer, as far as it can be told.
pub fn on_another_computer(address: &str) -> bool {
    match url::Url::parse(address).ok().as_ref().and_then(url::Url::host) {
        Some(url::Host::Domain(d)) => d != "localhost" && !d.ends_with(".localhost"),
        // (0.0.0.0 and :: also reach this computer.)
        Some(url::Host::Ipv4(ip)) => !ip.is_loopback() && !ip.is_unspecified(),
        Some(url::Host::Ipv6(ip)) => !ip.is_loopback() && !ip.is_unspecified(),
        None => false,
    }
}

/// What the panel sends along with a message.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Scope {
    Selection,
    Section,
    Document,
}

#[derive(Clone, Debug)]
pub struct Settings {
    pub agents: Vec<AgentDef>,
    pub selected: usize,
    /// The agent's document edits go straight in (Cmd-Z still undoes them).
    pub auto_edits: bool,
    /// The agent's commands (and other actions) run without asking.
    pub auto_commands: bool,
    pub open: bool,
    pub scope: Scope,
    pub width: f32,
    /// Agents added to a saved list since it was made, so that each is added
    /// once and stays away if it's taken out.
    offered: Vec<String>,
    /// agents.json is there but can't be used: the usual agents are shown
    /// instead, and it's left as it is.
    pub unreadable: Option<PathBuf>,
    /// The names of the file's list when this version first read it: earlier
    /// versions' conversations know their agent only by its position in that.
    earlier_order: Vec<String>,
    /// Why changes aren't saved, for the panel ("" = they are).
    pub trouble: String,
    /// The settings as they were last read from the file or written to it:
    /// only what's different since then is written.
    saved: Value,
}

impl Default for Settings {
    fn default() -> Self {
        let mut s = Settings {
            agents: default_agents(),
            selected: 0,
            auto_edits: false,
            auto_commands: false,
            open: false,
            scope: Scope::Document,
            width: 380.0,
            offered: vec![MTPLX.into()],
            unreadable: None,
            earlier_order: Vec::new(),
            trouble: String::new(),
            saved: Value::Null,
        };
        s.saved = s.json();
        s
    }
}

/// Set while the app runs for a --screenshot check: nothing is saved then.
pub static NO_SAVE: AtomicBool = AtomicBool::new(false);

fn settings_path() -> Option<PathBuf> {
    if NO_SAVE.load(Ordering::Relaxed) {
        return None;
    }
    crate::state_path().map(|p| p.with_file_name("agents.json"))
}

impl Settings {
    pub fn load() -> Settings {
        settings_path().map(|p| Settings::load_from(&p)).unwrap_or_default()
    }

    fn load_from(path: &Path) -> Settings {
        let mut s = Settings::default();
        let mut v = match read_settings(path) {
            Ok(Some(v)) => v,
            Ok(None) => return s,
            Err(why) => {
                s.trouble = format!(
                    "MarkCraft can't use its assistant settings file: {why}. The usual assistants are shown instead, and changes to these settings aren't saved. Repair this file or move it away, then restart MarkCraft: {}",
                    path.display()
                );
                s.unreadable = Some(path.into());
                return s;
            }
        };
        let b = |k: &str, d: bool| v.get(k).and_then(Value::as_bool).unwrap_or(d);
        s.auto_edits = b("auto_edits", false);
        s.auto_commands = b("auto_commands", false);
        s.open = b("open", false);
        s.selected = v.get("selected").and_then(Value::as_u64).unwrap_or(0) as usize;
        s.width = v.get("width").and_then(Value::as_f64).unwrap_or(380.0) as f32;
        s.scope = match v.get("scope").and_then(Value::as_str) {
            Some("selection") => Scope::Selection,
            Some("section") => Scope::Section,
            _ => Scope::Document,
        };
        if let Some(list) = v.get("agents").and_then(Value::as_array) {
            let parsed: Vec<AgentDef> = list
                .iter()
                .map(|a| {
                    let st = |k: &str| a.get(k).and_then(Value::as_str).unwrap_or("").to_string();
                    AgentDef {
                        name: st("name"),
                        kind: if st("kind") == "local" { Kind::Local } else { Kind::Acp },
                        command: st("command"),
                        args: a
                            .get("args")
                            .and_then(Value::as_array)
                            .map(|v| v.iter().filter_map(|x| x.as_str().map(String::from)).collect())
                            .unwrap_or_default(),
                        url: st("url"),
                        model: st("model"),
                    }
                })
                .collect();
            if !parsed.is_empty() {
                s.agents = parsed;
                // Kept before anyone edits the list by hand: afterwards, a
                // position could mean another agent.
                let new_order = v.get(EARLIER_ORDER).is_none();
                s.earlier_order = match v[EARLIER_ORDER].as_array() {
                    Some(o) => o.iter().map(|n| n.as_str().unwrap_or("").to_string()).collect(),
                    None if new_order => s.agents.iter().map(|a| a.name.clone()).collect(),
                    None => Vec::new(),
                };
                if new_order {
                    v[EARLIER_ORDER] = json!(s.earlier_order);
                }
                let offered = v.get("offered").and_then(Value::as_array);
                s.offered = offered.map(|o| o.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default();
                let new_offer = !s.offered.iter().any(|o| o == MTPLX);
                if new_offer {
                    s.offered.push(MTPLX.into());
                    // At the end: older conversations know their agent by its position.
                    let new = default_agents().into_iter().find(|a| a.name == MTPLX);
                    if let Some(new) = new.filter(|_| !s.agents.iter().any(|a| a.name.to_lowercase().contains("mtplx"))) {
                        if let Some(list) = v["agents"].as_array_mut() {
                            list.push(agent_json(&new));
                        }
                        s.agents.push(new);
                    }
                    v["offered"] = json!(s.offered);
                }
                // Only this goes into the file, which is otherwise left as it is.
                if new_offer || new_order {
                    if let Err(e) = crate::safe_write::write_if_changed(path, serde_json::to_string_pretty(&v).unwrap_or_default()) {
                        s.trouble = not_saved(path, &e);
                    }
                }
            }
        }
        s.selected = s.selected.min(s.agents.len().saturating_sub(1));
        s.saved = s.json();
        s
    }

    /// The agent a conversation was with, from its saved position and name.
    /// Otherwise the name it had, if that's known, and the person has to choose:
    /// a guess could send text meant for this computer to a cloud service.
    pub fn whose(&self, at: usize, name: Option<&str>) -> Result<usize, Option<String>> {
        // (An earlier version kept only the position. It may have run before the
        // list was edited or, after going back to it, since then: only a name
        // that's there in both lists counts. Even that isn't quite certain: if
        // the list was edited by hand after 1.2.6 last saved the conversation,
        // `earlier_order` has the edited list, and the position may have meant
        // another assistant.)
        let now = self.agents.get(at).map(|a| a.name.as_str());
        let name = name.or_else(|| self.earlier_order.get(at).map(String::as_str).filter(|n| now == Some(*n)));
        let found = match name {
            Some(n) if self.unreadable.is_none() => match self.agents.get(at) {
                Some(a) if a.name == n => Some(at),
                _ => only(self.agents.iter().map(|a| a.name.as_str()), n),
            },
            _ => None,
        };
        found.ok_or_else(|| name.map(String::from))
    }

    /// The app picked a model itself. That's no change of the person's to save.
    pub fn use_model(&mut self, k: usize, model: String) {
        if let Some(a) = self.saved["agents"].get_mut(k) {
            a["model"] = json!(model);
        }
        self.agents[k].model = model;
    }

    pub fn save(&mut self) {
        if let Some(p) = settings_path() {
            self.save_to(&p);
        }
    }

    /// Puts what the person changed here into the file as it is now, which may
    /// be edited by hand or by another MarkCraft window meanwhile. A file that
    /// can't be understood is left alone.
    fn save_to(&mut self, p: &Path) {
        let now = self.json();
        let mut missing = None;
        let file = match read_settings(p) {
            Ok(None) => {
                let mut new = now.clone();
                new[EARLIER_ORDER] = json!(self.earlier_order);
                new
            }
            _ if self.unreadable.is_some() => return,
            Ok(Some(there)) => {
                let (new, gone) = with_changes(&there, &self.saved, &now);
                missing = gone;
                new
            }
            Err(why) => {
                self.trouble = format!(
                    "MarkCraft can't save its assistant settings: the file was changed, and {why}. It's left as it is. Repair it or move it away; what you changed here is then saved with your next change. The file: {}",
                    p.display()
                );
                return;
            }
        };
        if let Some(d) = p.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        // (Compared as settings: a file laid out by hand stays as it is.)
        let same = matches!(read_settings(p), Ok(Some(there)) if there == file);
        match if same { Ok(()) } else { crate::safe_write::write_if_changed(p, serde_json::to_string_pretty(&file).unwrap_or_default()) } {
            Ok(()) => {
                self.saved = now;
                self.unreadable = None;
                self.trouble = missing.map_or(String::new(), |name| {
                    format!("What you changed for {name} isn't saved: the settings file no longer has it under that name. Restart MarkCraft to see the assistants in the file: {}", p.display())
                });
            }
            Err(e) => self.trouble = not_saved(p, &e),
        }
    }

    fn json(&self) -> Value {
        json!({
            "auto_edits": self.auto_edits,
            "auto_commands": self.auto_commands,
            "open": self.open,
            "selected": self.selected,
            "width": self.width,
            "scope": match self.scope { Scope::Selection => "selection", Scope::Section => "section", Scope::Document => "document" },
            "agents": self.agents.iter().map(agent_json).collect::<Vec<_>>(),
            "offered": self.offered,
        })
    }
}

/// Where agents.json keeps [`Settings::earlier_order`].
const EARLIER_ORDER: &str = "earlier_order";

fn not_saved(p: &Path, e: &std::io::Error) -> String {
    format!("MarkCraft can't save its assistant settings ({e}). The file: {}", p.display())
}

/// agents.json, if it's there and all of it can be used. Otherwise why not: one
/// entry left out would move the others up, and be gone with the next save.
fn read_settings(p: &Path) -> Result<Option<Value>, String> {
    let Some(v) = read_json(p)? else { return Ok(None) };
    let list = |k: &str| match v.get(k) {
        None => Ok(&[][..]),
        Some(Value::Array(a)) => Ok(&a[..]),
        Some(_) => Err(format!("\"{k}\" isn't a list in [ ]")),
    };
    if let Some(k) = list("agents")?.iter().position(|a| a["name"].as_str().is_none_or(str::is_empty)) {
        return Err(format!("assistant number {} in its list has no \"name\"", k + 1));
    }
    if !list("offered")?.iter().all(Value::is_string) {
        return Err("\"offered\" has something other than names in it".into());
    }
    Ok(Some(v))
}

/// A settings file's `{ }`, if it's there. Otherwise why it can't be used.
pub fn read_json(p: &Path) -> Result<Option<Value>, String> {
    let text = match std::fs::read_to_string(p) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) if e.kind() == std::io::ErrorKind::InvalidData => return Err("it isn't plain text".into()),
        Err(e) => return Err(format!("it can't be read ({e})")),
    };
    let v: Value = serde_json::from_str(&text).map_err(|e| format!("it has a mistake at line {}, column {}", e.line(), e.column()))?;
    if !v.is_object() {
        return Err("it isn't a list of settings in { }".into());
    }
    Ok(Some(v))
}

/// Where `name` is in `names`, if it's there once.
fn only<'a>(names: impl Iterator<Item = &'a str>, name: &str) -> Option<usize> {
    let mut at = names.enumerate().filter(|(_, n)| *n == name).map(|(k, _)| k);
    at.next().filter(|_| at.next().is_none())
}

/// The settings file `there` with what changed from `was` to `now`. The rest of
/// it stays, also what MarkCraft doesn't know. And the name of a changed agent
/// that isn't there any more.
fn with_changes(there: &Value, was: &Value, now: &Value) -> (Value, Option<String>) {
    fn names(v: &Value) -> Vec<&str> {
        v["agents"].as_array().map(|l| l.iter().map(|a| a["name"].as_str().unwrap_or("")).collect()).unwrap_or_default()
    }
    let mut new = there.clone();
    for k in ["auto_edits", "auto_commands", "open", "width", "scope", "offered"] {
        if now[k] != was[k] {
            new[k] = now[k].clone();
        }
    }
    let mine = names(now);
    let whole = names(there).is_empty() || (names(was) != mine && names(was) == names(there));
    if whole && now["agents"] != was["agents"] {
        new["agents"] = now["agents"].clone();
        new["offered"] = now["offered"].clone();
        if names(there).is_empty() {
            new[EARLIER_ORDER] = json!([]); // no position was one in this list
        }
    }
    // Agents may have been added, moved or taken out in the file: one that's no
    // longer there (or not clearly the same) doesn't come back.
    let file = new.clone();
    let place = |k: usize| match names(&file) == mine {
        true => Some(k),
        false => only(mine.iter().copied(), mine[k]).and_then(|_| only(names(&file).into_iter(), mine[k])),
    };
    let mut missing = None;
    for k in 0..mine.len() {
        for f in ["command", "args", "url", "model"] {
            if names(was) == mine && now["agents"][k][f] != was["agents"][k][f] {
                match place(k) {
                    Some(at) => new["agents"][at][f] = now["agents"][k][f].clone(),
                    None => missing = Some(mine[k].to_string()),
                }
            }
        }
    }
    if now["selected"] != was["selected"] {
        if let Some(at) = now["selected"].as_u64().map(|k| k as usize).filter(|k| *k < mine.len()).and_then(place) {
            new["selected"] = json!(at);
        }
    }
    (new, missing)
}

fn agent_json(a: &AgentDef) -> Value {
    json!({
        "name": a.name,
        "kind": if a.kind == Kind::Local { "local" } else { "acp" },
        "command": a.command, "args": a.args, "url": a.url, "model": a.model,
    })
}

// ------------------------------------------------------------------ events

/// One option of a permission question (ACP's `PermissionOption`).
#[derive(Clone, Debug)]
pub struct Choice {
    pub id: String,
    pub name: String,
    /// allow_once, allow_always, reject_once or reject_always.
    pub kind: String,
}

/// What an agent tells the panel.
pub enum Ev {
    /// Connection state, shown under the agent menu.
    Status { connected: bool, note: String },
    /// Models a local server offers.
    Models(Vec<String>),
    /// Part of the agent's reply.
    Text(String),
    /// Part of its thinking (shown faint).
    Thought(String),
    /// A step it takes (a tool call), new or updated.
    Step { id: String, title: String, status: String },
    /// Its plan: (step, status) pairs.
    Plan(Vec<(String, String)>),
    /// It wants to do something that may need the person's OK. `files`: what an
    /// edit is to, as far as it says. `outdated`: a file's changes were
    /// discarded since it read that.
    Ask { title: String, edit: bool, files: Vec<PathBuf>, outdated: bool, diff: Option<(String, String)>, choices: Vec<Choice>, reply: Sender<Option<String>> },
    /// It reads the document (gets the live text, saved or not).
    ReadDoc { reply: Sender<String> },
    /// The same, but the agent gets only part of it, or nothing.
    ReadPart { reply: Sender<String> },
    /// It writes the document (whole new text). `approved`: it already had
    /// the person's OK for this edit.
    WriteDoc { text: String, approved: bool, reply: Sender<Result<(), String>> },
    /// It replaces one passage: `text` is the live text `base` with only that changed.
    EditDoc { base: String, text: String, reply: Sender<Result<(), String>> },
    /// A local model's own tools: save the document, open a file.
    Action { what: String, arg: String, reply: Sender<Result<String, String>> },
    /// The turn finished.
    Done(String),
    Error(String),
}

/// What the panel tells an agent.
pub enum Cmd {
    /// A message (already including the document context).
    Prompt(String),
    /// Change the local model.
    Model(String),
    Stop,
}

/// A running connection.
pub struct Conn {
    pub tx: Sender<Cmd>,
    pub rx: Receiver<Ev>,
    pub cancel: Arc<AtomicBool>,
    /// Which agent definition (and document folder) it was started for.
    pub def: AgentDef,
    pub cwd: PathBuf,
}

impl Conn {
    /// Asks the agent to stop the current turn.
    pub fn stop(&self) {
        self.cancel.store(true, Ordering::Relaxed);
        let _ = self.tx.send(Cmd::Stop);
    }
}

impl Drop for Conn {
    fn drop(&mut self) {
        // Closing the channel ends the connection's thread (and the agent program).
        self.cancel.store(true, Ordering::Relaxed);
    }
}

/// Where the document lives, as the agent sees it.
#[derive(Clone)]
pub struct DocInfo {
    pub path: PathBuf,
}

/// `gate`: what keeps it from writing files that are being discarded.
pub fn connect(def: &AgentDef, cwd: PathBuf, doc: DocInfo, ctx: eframe::egui::Context, gate: Arc<Gate>) -> Conn {
    let (tx, crx) = mpsc::channel();
    let (etx, rx) = mpsc::channel();
    let cancel = Arc::new(AtomicBool::new(false));
    let d = def.clone();
    let c = cancel.clone();
    let wd = cwd.clone();
    let waker = Waker { tx: etx, ctx };
    std::thread::spawn(move || match d.kind {
        Kind::Acp => acp_run(d, wd, doc, crx, waker, c, gate),
        Kind::Local => local_run(d, crx, waker, c),
    });
    Conn { tx, rx, cancel, def: def.clone(), cwd }
}

/// Sends events and wakes the window.
#[derive(Clone)]
struct Waker {
    tx: Sender<Ev>,
    ctx: eframe::egui::Context,
}

impl Waker {
    fn send(&self, e: Ev) -> bool {
        let ok = self.tx.send(e).is_ok();
        self.ctx.request_repaint();
        ok
    }
    fn status(&self, connected: bool, note: impl Into<String>) {
        self.send(Ev::Status { connected, note: note.into() });
    }
}

// ------------------------------------------------------------------ PATH

/// The PATH a Terminal would have. Apps opened from Finder get a short PATH
/// without Homebrew or npm, so agent programs wouldn't be found otherwise.
pub fn shell_path() -> &'static str {
    static P: OnceLock<String> = OnceLock::new();
    P.get_or_init(|| {
        let base = std::env::var("PATH").unwrap_or_default();
        let mut parts: Vec<String> = Vec::new();
        #[cfg(unix)]
        {
            let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/zsh".into());
            if let Ok(out) = Command::new(&shell).args(["-l", "-c", "printf %s \"$PATH\""]).stdin(Stdio::null()).stderr(Stdio::null()).output() {
                parts.extend(String::from_utf8_lossy(&out.stdout).split(':').map(String::from));
            }
            let home = std::env::var("HOME").unwrap_or_default();
            for extra in ["/opt/homebrew/bin", "/usr/local/bin", &format!("{home}/.local/bin"), &format!("{home}/.npm-global/bin"), &format!("{home}/.cargo/bin")] {
                parts.push(extra.to_string());
            }
        }
        parts.extend(base.split(if cfg!(windows) { ';' } else { ':' }).map(String::from));
        let mut seen = std::collections::HashSet::new();
        parts.retain(|p| !p.is_empty() && seen.insert(p.clone()));
        parts.join(if cfg!(windows) { ";" } else { ":" })
    })
}

/// A program that works out of sight. Windows would otherwise give a
/// command-line program a console window of its own, and that window takes the
/// letters being typed until the program ends. A question the program asks in
/// its console can't be seen.
pub fn quiet(program: &std::path::Path) -> Command {
    #[allow(unused_mut)]
    let mut c = Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        c.creation_flags(CREATE_NO_WINDOW);
    }
    c
}

/// The full path of a program, looked up on [`shell_path`].
pub fn find_program(name: &str) -> Option<PathBuf> {
    let p = PathBuf::from(name);
    if p.is_absolute() {
        return p.is_file().then_some(p);
    }
    for dir in shell_path().split(if cfg!(windows) { ';' } else { ':' }) {
        for ext in if cfg!(windows) { &["", ".exe", ".cmd"][..] } else { &[""][..] } {
            let c = PathBuf::from(dir).join(format!("{name}{ext}"));
            if c.is_file() {
                return Some(c);
            }
        }
    }
    None
}

// ------------------------------------------------------------------ ACP

/// Runs one ACP agent: starts it, opens a session, then serves prompts.
fn acp_run(def: AgentDef, cwd: PathBuf, doc: DocInfo, rx: Receiver<Cmd>, w: Waker, cancel: Arc<AtomicBool>, gate: Arc<Gate>) {
    let Some(prog) = find_program(&def.command) else {
        w.status(false, format!("{} isn't installed (couldn't find the program \"{}\").", def.name, def.command));
        return;
    };
    w.status(false, format!("Starting {}…", def.name));
    let mut child = match quiet(&prog)
        .args(&def.args)
        .current_dir(&cwd)
        .env("PATH", shell_path())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
    {
        Ok(c) => c,
        Err(e) => {
            w.status(false, format!("Couldn't start {}: {e}", def.name));
            return;
        }
    };
    let rpc = Rpc::new(&mut child, w.clone(), doc, cancel.clone(), gate);
    let init = rpc.call(
        "initialize",
        json!({
            "protocolVersion": 1,
            "clientCapabilities": {
                "fs": { "readTextFile": true, "writeTextFile": true },
                "terminal": false,
                // Copilot: a person is driving this session.
                "_meta": { "github.com/copilot": { "interactive": true } }
            },
            "clientInfo": { "name": "markcraft", "title": "MarkCraft", "version": env!("CARGO_PKG_VERSION") }
        }),
    );
    if let Err(e) = init {
        w.status(false, format!("{} didn't start: {e}", def.name));
        let _ = child.kill();
        return;
    }
    let session = match rpc.call("session/new", json!({ "cwd": cwd.to_string_lossy(), "mcpServers": [] })) {
        Ok(v) => v.get("sessionId").and_then(Value::as_str).unwrap_or("").to_string(),
        Err(e) => {
            let hint = if e.to_lowercase().contains("auth") || e.contains("-32000") || e.to_lowercase().contains("sign") || e.to_lowercase().contains("login") {
                format!(" Sign in first: open Terminal and run `{}`.", if def.command.contains("copilot") { "copilot login" } else { "claude" })
            } else {
                String::new()
            };
            w.status(false, format!("{} couldn't open a session: {e}.{hint}", def.name));
            let _ = child.kill();
            return;
        }
    };
    w.status(true, format!("Connected to {}", def.name));
    let rpc = Arc::new(rpc);
    // Until the panel lets go of the connection.
    while let Ok(cmd) = rx.recv() {
        match cmd {
            Cmd::Prompt(text) => {
                cancel.store(false, Ordering::Relaxed);
                // The reply comes when the whole turn is over; meanwhile Stop
                // must still get through, so the call waits on its own thread.
                let (r, w2, sid) = (rpc.clone(), w.clone(), session.clone());
                std::thread::spawn(move || {
                    match r.call("session/prompt", json!({ "sessionId": sid, "prompt": [{ "type": "text", "text": text }] })) {
                        Ok(v) => w2.send(Ev::Done(v.get("stopReason").and_then(Value::as_str).unwrap_or("end_turn").to_string())),
                        Err(e) => w2.send(Ev::Error(e)),
                    };
                });
            }
            Cmd::Stop => rpc.notify("session/cancel", json!({ "sessionId": session })),
            Cmd::Model(_) => {}
        }
        if !rpc.alive() {
            w.status(false, format!("{} stopped.", def.name));
            break;
        }
    }
    let _ = child.kill();
}

/// JSON-RPC over the agent's stdin/stdout, one message per line.
struct Rpc {
    stdin: Arc<Mutex<ChildStdin>>,
    next: AtomicU64,
    pending: Arc<Mutex<HashMap<u64, Sender<Result<Value, String>>>>>,
    alive: Arc<AtomicBool>,
    busy: AtomicBool,
}

impl Rpc {
    fn new(child: &mut Child, w: Waker, doc: DocInfo, cancel: Arc<AtomicBool>, gate: Arc<Gate>) -> Rpc {
        let stdin = Arc::new(Mutex::new(child.stdin.take().expect("stdin")));
        let stdout = child.stdout.take().expect("stdout");
        let pending: Arc<Mutex<HashMap<u64, Sender<Result<Value, String>>>>> = Arc::default();
        let alive = Arc::new(AtomicBool::new(true));
        // Keep the last lines the agent printed as errors, for messages.
        if let Some(err) = child.stderr.take() {
            std::thread::spawn(move || for _ in BufReader::new(err).lines() {});
        }
        let (p, a, out) = (pending.clone(), alive.clone(), stdin.clone());
        std::thread::spawn(move || {
            let mut served = Served { w, doc, out, cancel, approved_edits: 0, proposed: HashMap::new(), known: Known::new(gate) };
            for line in BufReader::new(stdout).lines() {
                let Ok(line) = line else { break };
                let Ok(msg) = serde_json::from_str::<Value>(&line) else { continue };
                let id = msg.get("id").cloned();
                match (msg.get("method").and_then(Value::as_str), id) {
                    // A reply to one of our calls.
                    (None, Some(id)) => {
                        if let Some(tx) = id.as_u64().and_then(|i| p.lock().ok()?.remove(&i)) {
                            let r = match msg.get("error") {
                                Some(e) => Err(e.get("message").and_then(Value::as_str).map(String::from).unwrap_or_else(|| e.to_string())),
                                None => Ok(msg.get("result").cloned().unwrap_or(Value::Null)),
                            };
                            let _ = tx.send(r);
                        }
                    }
                    // The agent asks us something.
                    (Some(m), Some(id)) => {
                        let m = m.to_string();
                        let params = msg.get("params").cloned().unwrap_or(Value::Null);
                        let reply = served.request(&m, &params);
                        let out = match reply {
                            Ok(v) => json!({ "jsonrpc": "2.0", "id": id, "result": v }),
                            Err(e) => json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32603, "message": e } }),
                        };
                        served.write(&out);
                    }
                    // A notification (session/update).
                    (Some(m), None) => {
                        if m == "session/update" {
                            served.update(msg.get("params").and_then(|p| p.get("update")).unwrap_or(&Value::Null));
                        }
                    }
                    _ => {}
                }
            }
            a.store(false, Ordering::Relaxed);
            // Wake every waiting call.
            if let Ok(mut map) = p.lock() {
                for (_, tx) in map.drain() {
                    let _ = tx.send(Err("the agent stopped".into()));
                }
            }
        });
        Rpc { stdin, next: AtomicU64::new(1), pending, alive, busy: AtomicBool::new(false) }
    }

    fn alive(&self) -> bool {
        self.alive.load(Ordering::Relaxed)
    }

    fn busy(&self) -> bool {
        self.busy.load(Ordering::Relaxed)
    }

    fn call(&self, method: &str, params: Value) -> Result<Value, String> {
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = mpsc::channel();
        self.pending.lock().map_err(|e| e.to_string())?.insert(id, tx);
        let msg = json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params });
        if !write_line(&self.stdin, &msg) {
            return Err("the agent isn't running".into());
        }
        self.busy.store(true, Ordering::Relaxed);
        let r = rx.recv().unwrap_or_else(|_| Err("the agent stopped".into()));
        self.busy.store(false, Ordering::Relaxed);
        r
    }

    fn notify(&self, method: &str, params: Value) {
        write_line(&self.stdin, &json!({ "jsonrpc": "2.0", "method": method, "params": params }));
    }
}

fn write_line(out: &Mutex<ChildStdin>, v: &Value) -> bool {
    let Ok(mut o) = out.lock() else { return false };
    writeln!(o, "{v}").and_then(|_| o.flush()).is_ok()
}

/// Answers what an ACP agent asks of the app.
struct Served {
    w: Waker,
    doc: DocInfo,
    out: Arc<Mutex<ChildStdin>>,
    cancel: Arc<AtomicBool>,
    /// Edits the person (or auto-accept) approved that haven't been written yet.
    approved_edits: u32,
    /// The change each step proposes (old, new) and the files it's to, when it
    /// said, by step id: some agents leave them out of the question that follows.
    proposed: HashMap<String, (Option<(String, String)>, Vec<PathBuf>)>,
    /// Which files it read before their changes were discarded.
    known: Known,
}

/// The first (old, new) diff in an ACP content list.
fn diff_in(content: &Value) -> Option<(String, String)> {
    content.as_array()?.iter().find(|c| c["type"] == "diff").map(|c| {
        (c["oldText"].as_str().unwrap_or("").to_string(), c["newText"].as_str().unwrap_or("").to_string())
    })
}

/// The files a step or question of an agent is about, as far as it says.
fn files_in(tool: &Value) -> Vec<PathBuf> {
    let list = |v: &Value| v.as_array().cloned().unwrap_or_default();
    let mut named: Vec<Value> = list(&tool["locations"]).iter().map(|l| l["path"].clone()).collect();
    named.extend(list(&tool["content"]).iter().filter(|c| c["type"] == "diff").map(|c| c["path"].clone()));
    named.extend(["file_path", "path", "abs_path", "filePath", "notebook_path"].map(|k| tool["rawInput"][k].clone()));
    let mut files: Vec<PathBuf> = named.iter().filter_map(Value::as_str).filter(|p| !p.is_empty()).map(PathBuf::from).collect();
    files.sort();
    files.dedup();
    files
}

impl Served {
    fn write(&self, v: &Value) {
        write_line(&self.out, v);
    }

    fn is_doc(&self, path: &str) -> bool {
        same_file(&PathBuf::from(path), &self.doc.path)
    }

    fn update(&mut self, u: &Value) {
        let s = |k: &str| u.get(k).and_then(Value::as_str).unwrap_or("").to_string();
        let text_of = |c: &Value| c.get("text").and_then(Value::as_str).unwrap_or("").to_string();
        match s("sessionUpdate").as_str() {
            "agent_message_chunk" => {
                self.w.send(Ev::Text(text_of(&u["content"])));
            }
            "agent_thought_chunk" => {
                self.w.send(Ev::Thought(text_of(&u["content"])));
            }
            "tool_call" | "tool_call_update" => {
                let (diff, files) = (diff_in(&u["content"]), files_in(u));
                if diff.is_some() || !files.is_empty() {
                    let was = self.proposed.entry(s("toolCallId")).or_default();
                    if diff.is_some() {
                        was.0 = diff;
                    }
                    if !files.is_empty() {
                        was.1 = files;
                    }
                }
                let title = s("title");
                self.w.send(Ev::Step { id: s("toolCallId"), title, status: s("status") });
            }
            "plan" => {
                let entries = u["entries"]
                    .as_array()
                    .map(|a| {
                        a.iter()
                            .map(|e| {
                                (e["content"].as_str().unwrap_or("").to_string(), e["status"].as_str().unwrap_or("pending").to_string())
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                self.w.send(Ev::Plan(entries));
            }
            _ => {}
        }
    }

    fn request(&mut self, method: &str, p: &Value) -> Result<Value, String> {
        match method {
            "fs/read_text_file" => {
                let path = p["path"].as_str().unwrap_or("");
                let line = p["line"].as_u64().map(|l| l.max(1) as usize);
                let limit = p["limit"].as_u64().map(|l| l as usize);
                let now = self.known.now();
                self.known.knows(Path::new(path), now);
                let text = if self.is_doc(path) {
                    let (tx, rx) = mpsc::channel();
                    self.w.send(if line.is_some() || limit.is_some() { Ev::ReadPart { reply: tx } } else { Ev::ReadDoc { reply: tx } });
                    rx.recv().map_err(|_| "the app closed".to_string())?
                } else {
                    plain(&std::fs::read_to_string(path).map_err(|e| e.to_string())?).into_owned()
                };
                let text = if line.is_some() || limit.is_some() {
                    let from = line.unwrap_or(1) - 1;
                    let lines: Vec<&str> = text.split_inclusive('\n').skip(from).take(limit.unwrap_or(usize::MAX)).collect();
                    lines.concat()
                } else {
                    text
                };
                Ok(json!({ "content": text }))
            }
            "fs/write_text_file" => {
                let path = p["path"].as_str().unwrap_or("").to_string();
                let content = p["content"].as_str().unwrap_or("").to_string();
                let approved = self.approved_edits > 0;
                self.approved_edits = self.approved_edits.saturating_sub(1);
                if self.is_doc(&path) {
                    let (tx, rx) = mpsc::channel();
                    self.w.send(Ev::WriteDoc { text: content, approved, reply: tx });
                    rx.recv().map_err(|_| "the app closed".to_string())??;
                    Ok(Value::Null)
                } else {
                    // Another file: written to disk, with the same OK as edits.
                    // (An OK from before its changes were discarded doesn't count.)
                    let file = PathBuf::from(&path);
                    if let Some(why) = self.known.refused(&file, &self.cancel) {
                        return Err(why);
                    }
                    let outdated = self.known.outdated(&file);
                    let now = self.known.now();
                    let old = std::fs::read_to_string(&path).unwrap_or_default();
                    // (A file without lines has no line endings to keep.)
                    let content = if old.contains('\n') { Endings::of(&old).apply(&plain(&content)).into_owned() } else { content };
                    if !approved || outdated {
                        let (tx, rx) = mpsc::channel();
                        let choices = vec![
                            Choice { id: "allow".into(), name: "Accept".into(), kind: "allow_once".into() },
                            Choice { id: "reject".into(), name: "Reject".into(), kind: "reject_once".into() },
                        ];
                        self.w.send(Ev::Ask { title: format!("Write {path}"), edit: true, files: vec![file.clone()], outdated, diff: Some((old, content.clone())), choices, reply: tx });
                        if rx.recv().ok().flatten().as_deref() != Some("allow") {
                            return Err("The person rejected this change.".into());
                        }
                        self.known.knows(&file, now);
                    }
                    let _writing = self.known.write(&file, &self.cancel)?;
                    if let Some(d) = file.parent() {
                        let _ = std::fs::create_dir_all(d);
                    }
                    crate::safe_write::write(&file, content).map_err(|e| e.to_string())?;
                    Ok(Value::Null)
                }
            }
            "session/request_permission" => {
                let tc = &p["toolCall"];
                let title = tc["title"].as_str().unwrap_or("The agent wants to do something").to_string();
                let earlier = tc["toolCallId"].as_str().and_then(|id| self.proposed.get(id));
                let diff = diff_in(&tc["content"]).or_else(|| earlier?.0.clone());
                let mut files = files_in(tc);
                if let Some(e) = earlier.filter(|_| files.is_empty()) {
                    files.clone_from(&e.1);
                }
                // (Relative to where the agent runs: its document's folder.)
                let folder = self.doc.path.parent().unwrap_or(Path::new("")).to_path_buf();
                files.iter_mut().for_each(|f| *f = folder.join(&*f));
                let edit = tc["kind"] == "edit" || diff.is_some();
                let choices: Vec<Choice> = p["options"]
                    .as_array()
                    .map(|a| {
                        a.iter()
                            .map(|o| Choice {
                                id: o["optionId"].as_str().unwrap_or("").to_string(),
                                name: o["name"].as_str().unwrap_or("").to_string(),
                                kind: o["kind"].as_str().unwrap_or("").to_string(),
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                if self.cancel.load(Ordering::Relaxed) {
                    return Ok(json!({ "outcome": { "outcome": "cancelled" } }));
                }
                let (tx, rx) = mpsc::channel();
                let outdated = edit && files.iter().any(|f| self.known.outdated(f));
                let now = self.known.now();
                self.w.send(Ev::Ask { title, edit, files: files.clone(), outdated, diff, choices: choices.clone(), reply: tx });
                match rx.recv().ok().flatten() {
                    Some(id) => {
                        if edit && choices.iter().any(|c| c.id == id && c.kind.starts_with("allow")) {
                            self.approved_edits += 1;
                            files.iter().for_each(|f| self.known.knows(f, now));
                        }
                        Ok(json!({ "outcome": { "outcome": "selected", "optionId": id } }))
                    }
                    None => Ok(json!({ "outcome": { "outcome": "cancelled" } })),
                }
            }
            _ => Err(format!("MarkCraft doesn't support {method}")),
        }
    }
}

/// True when two paths name the same file (even if one doesn't exist yet).
pub fn same_file(a: &std::path::Path, b: &std::path::Path) -> bool {
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(x), Ok(y)) => x == y,
        _ => a == b,
    }
}

// ------------------------------------------------------------------ local models

/// What a local model is told about its job and its tools.
const LOCAL_SYSTEM: &str = "You are an assistant inside MarkCraft, a Markdown editor. The person's open document is given with each message. \
When they ask you to change the document, use the tools: edit_document to replace an exact passage, or replace_document to rewrite all of it. \
Keep Markdown formatting. Answer briefly in plain words; don't repeat the whole document back unless asked.";

fn local_tools() -> Value {
    let f = |name: &str, desc: &str, props: Value, req: &[&str]| {
        json!({ "type": "function", "function": { "name": name, "description": desc,
            "parameters": { "type": "object", "properties": props, "required": req } } })
    };
    json!([
        f("read_document", "Read the whole open document as it is now.", json!({}), &[]),
        f("edit_document", "Replace one exact passage of the document with new text.",
            json!({ "old_text": { "type": "string", "description": "The exact text to replace (must appear once)." },
                    "new_text": { "type": "string", "description": "What replaces it." } }), &["old_text", "new_text"]),
        f("replace_document", "Replace the whole document with new Markdown.", json!({ "text": { "type": "string" } }), &["text"]),
        f("save_document", "Save the open document to its file.", json!({}), &[]),
        f("open_file", "Open a Markdown file in a new tab.", json!({ "path": { "type": "string", "description": "Absolute path." } }), &["path"]),
    ])
}

fn http_agent() -> ureq::Agent {
    ureq::AgentBuilder::new().timeout_connect(std::time::Duration::from_secs(3)).build()
}

/// Why a local server gave no list of models.
enum Trouble {
    /// Nothing answers there.
    Down,
    /// Something answers, but not with a list of models.
    Odd(String),
    /// It wants an API key. With the product it says it is, if it does.
    Key(Option<&'static str>),
}

/// The models a local server offers, and the product it says it is. (That's a
/// hint for the person, not proof: any server can say so.)
fn local_models(url: &str) -> Result<(Vec<String>, Option<&'static str>), Trouble> {
    let r = match http_agent().get(&format!("{url}/models")).call() {
        Ok(r) => r,
        Err(ureq::Error::Status(401 | 403, r)) => {
            let mtplx = r.header("X-MTPLX-Server").is_some() || r.header("WWW-Authenticate").is_some_and(|h| h.contains("realm=\"mtplx\""));
            return Err(Trouble::Key(if mtplx { Some(MTPLX) } else { omlx_health(url) }));
        }
        Err(ureq::Error::Status(code, _)) => return Err(Trouble::Odd(format!("error {code}"))),
        Err(_) => return Err(Trouble::Down),
    };
    let v: Value = serde_json::from_reader(r.into_reader()).map_err(|_| Trouble::Odd("no list of models".into()))?;
    let Some(list) = v["data"].as_array() else { return Err(Trouble::Odd("no list of models".into())) };
    let by = list.iter().find_map(|m| match m["owned_by"].as_str() {
        Some("mtplx") => Some(MTPLX),
        Some("omlx") => Some("oMLX"),
        _ => None,
    });
    Ok((list.iter().filter_map(|m| m["id"].as_str().map(String::from)).collect(), by))
}

/// oMLX's `/health` answers without a key.
fn omlx_health(url: &str) -> Option<&'static str> {
    let health = url::Url::parse(url).ok()?.join("/health").ok()?;
    let r = http_agent().get(health.as_str()).timeout(std::time::Duration::from_secs(3)).call().ok()?;
    let v: Value = serde_json::from_reader(r.into_reader().take(1 << 20)).ok()?;
    v.get("engine_pool").map(|_| "oMLX")
}

/// Says that another product answers than the one `name` stands for.
fn other_answers(name: &str, url: &str, by: Option<&str>) -> Option<String> {
    let (name_low, by) = (name.to_lowercase(), by?);
    let known = ["mtplx", "omlx", "ollama"].iter().any(|k| name_low.contains(k));
    (known && !name_low.contains(&by.to_lowercase())).then(|| format!("{by} is answering at {url}, not {name}."))
}

/// Asks a local server for its models and picks one, if `model` isn't there.
/// Gives what to say when another product answers, or what went wrong.
fn look_for(name: &str, url: &str, model: &mut String, w: &Waker) -> Result<Option<String>, String> {
    match local_models(url) {
        Ok((models, by)) if !models.is_empty() => {
            if !models.contains(model) {
                *model = models[0].clone();
            }
            let other = other_answers(name, url, by);
            w.send(Ev::Models(models));
            w.status(true, connected_note(name, model, &other));
            Ok(other)
        }
        Ok(_) => Err(format!("{name} is running at {url} but has no models. Download one first.")),
        Err(Trouble::Key(by)) => Err(match other_answers(name, url, by) {
            Some(other) => format!("{other} It requires an API key, and MarkCraft can't send one yet."),
            None => format!("{name} at {url} requires an API key, and MarkCraft can't send one yet."),
        }),
        Err(Trouble::Odd(what)) => Err(format!("The server at {url} didn't answer as {name} should ({what}). Check the address.")),
        Err(Trouble::Down) => {
            let hint = if name.to_lowercase().contains("ollama") { "Start it with the Ollama app or `ollama serve`." } else { "Start its server first." };
            Err(format!("{name} isn't running at {url}. {hint}{}", local_network_hint(url)))
        }
    }
}

/// What else can be wrong when a server in the person's own network doesn't
/// answer: macOS (from 15 on) asks before an app may connect to one, and
/// connections just fail until that's allowed. "" for other addresses and systems.
fn local_network_hint(url: &str) -> &'static str {
    let near = match url::Url::parse(url).ok().as_ref().and_then(url::Url::host) {
        Some(url::Host::Domain(d)) => d.ends_with(".local") || (d != "localhost" && !d.contains('.')),
        Some(url::Host::Ipv4(ip)) => ip.is_private() || ip.is_link_local(),
        // (fc00::/7 and fe80::/10.)
        Some(url::Host::Ipv6(ip)) => ip.segments()[0] & 0xfe00 == 0xfc00 || ip.segments()[0] & 0xffc0 == 0xfe80,
        None => false,
    };
    if cfg!(target_os = "macos") && near { " If it is running and this Mac has macOS 15 or later, allow MarkCraft in System Settings > Privacy & Security > Local Network, then try again." } else { "" }
}

fn connected_note(name: &str, model: &str, other: &Option<String>) -> String {
    match other {
        Some(other) => format!("{other} Connected · {model}"),
        None => format!("Connected to {name} · {model}"),
    }
}

fn local_run(def: AgentDef, rx: Receiver<Cmd>, w: Waker, cancel: Arc<AtomicBool>) {
    // A saved http:// address is used as it is.
    let saved = def.url.trim();
    let url = if saved.to_ascii_lowercase().starts_with("http://") { Ok(saved.trim_end_matches('/').to_string()) } else { normalize(saved) };
    let url = match url {
        Ok(url) => url,
        Err(why) => {
            let why = format!("Change the server address of {} in the panel's settings. {why}", def.name);
            w.status(false, why.clone());
            while let Ok(cmd) = rx.recv() {
                if let Cmd::Prompt(_) = cmd {
                    w.send(Ev::Error(why.clone()));
                }
            }
            return;
        }
    };
    w.status(false, format!("Looking for {} at {url}…", def.name));
    let mut model = def.model.clone();
    let mut other = None;
    match look_for(&def.name, &url, &mut model, &w) {
        Ok(o) => other = o,
        Err(why) => w.status(false, why),
    }
    let mut history: Vec<Value> = vec![json!({ "role": "system", "content": LOCAL_SYSTEM })];
    let mut tools_ok = true;
    while let Ok(cmd) = rx.recv() {
        match cmd {
            Cmd::Model(m) => {
                model = m;
                w.status(true, connected_note(&def.name, &model, &other));
            }
            // (Stop sets `cancel`, which the running turn watches.)
            Cmd::Stop => {}
            Cmd::Prompt(text) => {
                cancel.store(false, Ordering::Relaxed);
                if model.is_empty() {
                    match look_for(&def.name, &url, &mut model, &w) {
                        Ok(o) => other = o,
                        Err(why) => {
                            w.send(Ev::Error(why));
                            continue;
                        }
                    }
                }
                let before = history.len();
                history.push(json!({ "role": "user", "content": text }));
                let mut r = local_turn(&url, &model, &mut history, &mut tools_ok, &w, &cancel);
                if r.is_err() && cancel.load(Ordering::Relaxed) {
                    r = Ok("cancelled".into());
                }
                // A message without its answer isn't sent again with the next
                // one. All of the turn goes, so that no tool call is left
                // without its result.
                if !matches!(&r, Ok(reason) if reason != "cancelled") {
                    history.truncate(before);
                }
                match r {
                    Ok(reason) => w.send(Ev::Done(reason)),
                    Err(e) => w.send(Ev::Error(e)),
                };
            }
        }
    }
}

/// One turn with a local model: stream its reply, run the tools it calls,
/// and go round again until it answers without tools.
fn local_turn(url: &str, model: &str, history: &mut Vec<Value>, tools_ok: &mut bool, w: &Waker, cancel: &AtomicBool) -> Result<String, String> {
    // What was said before this turn (without the system message), in bytes.
    let earlier: usize = history.iter().rev().skip(1).filter(|m| m["role"] != "system").map(|m| m.to_string().len()).sum();
    for _round in 0..10 {
        // Stopped, or MarkCraft closed, while a tool waited for the person.
        if cancel.load(Ordering::Relaxed) {
            return Ok("cancelled".into());
        }
        let mut body = json!({ "model": model, "messages": history, "stream": true });
        if *tools_ok {
            body["tools"] = local_tools();
        }
        let body = body.to_string();
        let resp = http_agent().post(&format!("{url}/chat/completions")).set("Content-Type", "application/json").send_string(&body);
        let resp = match resp {
            Ok(r) => r,
            Err(ureq::Error::Status(401 | 403, _)) => return Err(format!("The server at {url} requires an API key, and MarkCraft can't send one yet.")),
            Err(ureq::Error::Status(code, r)) => {
                let msg = r.into_string().unwrap_or_default();
                if *tools_ok && too_long(&msg).is_none() && msg.to_lowercase().contains("tool") {
                    // This model can't use tools: answer-only from now on.
                    *tools_ok = false;
                    w.send(Ev::Thought("This model can't use tools, so it can answer but can't edit the document.\n".into()));
                    continue;
                }
                return Err(refusal(url, Some(code), &msg, earlier, body.len()));
            }
            Err(e) => return Err(format!("Couldn't reach the model at {url}: {}.{}", e.kind(), local_network_hint(url))),
        };
        let mut content = String::new();
        let mut think = ThinkSplit::default();
        // Tool calls arrive in pieces, by index.
        let mut calls: Vec<(String, String, String)> = Vec::new();
        // Why it ended, once it says so ("length": it was cut off).
        let mut finish = String::new();
        for line in BufReader::new(resp.into_reader()).lines() {
            if cancel.load(Ordering::Relaxed) {
                return Ok("cancelled".into());
            }
            let line = match line {
                Ok(line) => line,
                Err(_) if !finish.is_empty() => break,
                Err(_) => return Err(format!("The connection to the model at {url} broke off before its answer was complete. Send your message again.")),
            };
            let Some(data) = line.strip_prefix("data:") else { continue };
            let data = data.trim();
            if data == "[DONE]" {
                break;
            }
            let Ok(v) = serde_json::from_str::<Value>(data) else { continue };
            if !v["error"].is_null() {
                return Err(refusal(url, None, data, earlier, body.len()));
            }
            if let Some(why) = v["choices"][0]["finish_reason"].as_str() {
                finish = why.into();
            }
            let delta = &v["choices"][0]["delta"];
            for key in ["reasoning_content", "reasoning"] {
                if let Some(t) = delta[key].as_str() {
                    w.send(Ev::Thought(t.to_string()));
                }
            }
            if let Some(t) = delta["content"].as_str() {
                content.push_str(t);
                for (thought, piece) in think.feed(t) {
                    w.send(if thought { Ev::Thought(piece) } else { Ev::Text(piece) });
                }
            }
            if let Some(tc) = delta["tool_calls"].as_array() {
                for c in tc {
                    let i = c["index"].as_u64().unwrap_or(calls.len() as u64) as usize;
                    while calls.len() <= i {
                        calls.push(Default::default());
                    }
                    if let Some(id) = c["id"].as_str() {
                        calls[i].0 = id.to_string();
                    }
                    if let Some(n) = c["function"]["name"].as_str() {
                        calls[i].1.push_str(n);
                    }
                    if let Some(a) = c["function"]["arguments"].as_str() {
                        calls[i].2.push_str(a);
                    }
                }
            }
        }
        // (A tool call that was cut off isn't run: its text may be missing.)
        if calls.is_empty() || finish == "length" {
            history.push(json!({ "role": "assistant", "content": content }));
            return Ok(if finish == "length" { "max_tokens" } else { "end_turn" }.into());
        }
        let read: Vec<Result<Value, String>> = calls.iter().map(|(_, name, args)| tool_arguments(name, args)).collect();
        let tool_calls: Vec<Value> = calls
            .iter()
            .enumerate()
            .map(|(k, (id, name, args))| {
                let id = if id.is_empty() { format!("call_{k}") } else { id.clone() };
                // (Some servers refuse a history with arguments they can't read.)
                let args = if read[k].is_ok() && !args.trim().is_empty() { args.as_str() } else { "{}" };
                json!({ "id": id, "type": "function", "function": { "name": name, "arguments": args } })
            })
            .collect();
        history.push(json!({ "role": "assistant", "content": content, "tool_calls": tool_calls }));
        for (k, (_, name, _)) in calls.iter().enumerate() {
            if cancel.load(Ordering::Relaxed) {
                return Ok("cancelled".into());
            }
            let id = tool_calls[k]["id"].as_str().unwrap_or("").to_string();
            let title = tool_title(name, read[k].as_ref().unwrap_or(&Value::Null));
            let step = format!("t{}-{k}", history.len());
            w.send(Ev::Step { id: step.clone(), title: title.clone(), status: "in_progress".into() });
            let result = read[k].clone().and_then(|a| run_local_tool(name, &a, w));
            let ok = result.is_ok();
            w.send(Ev::Step { id: step, title, status: if ok { "completed".into() } else { "failed".into() } });
            history.push(json!({ "role": "tool", "tool_call_id": id, "content": result.unwrap_or_else(|e| format!("Error: {e}")) }));
        }
    }
    Ok("max_turn_requests".into())
}

/// What to say when a local server refuses a request. `earlier` and `whole`:
/// the bytes of the conversation before this turn, and of the whole request.
fn refusal(url: &str, code: Option<u16>, body: &str, earlier: usize, whole: usize) -> String {
    let Some((limit, size)) = too_long(body) else {
        return match (server_says(body), code) {
            (Some(why), _) => format!("The model at {url} refused: {why}"),
            (None, Some(code)) => format!("The model at {url} refused the request (error {code})."),
            (None, None) => format!("The model at {url} refused the request."),
        };
    };
    // Would the message fit without the conversation before it?
    let own = whole.saturating_sub(earlier);
    let new_session = match (limit, size) {
        (Some(limit), Some(size)) => earlier > 0 && size as u128 * (own as u128) < limit as u128 * whole as u128,
        _ => earlier > own,
    };
    let numbers = match (limit, size) {
        (Some(l), Some(s)) => format!(": {} tokens, and it takes at most {} (1,000 tokens are about 750 words)", thousands(s), thousands(l)),
        (Some(l), None) => format!(": it takes at most {} tokens (about {} words)", thousands(l), thousands(l / 4 * 3)),
        _ => String::new(),
    };
    if new_session {
        format!("This conversation has grown too long for this model{numbers}. Start a new session with New at the top of the panel, and send your message again there.")
    } else {
        format!("The document and conversation are too long for this model{numbers}. Select some text, then choose Selection under the message box, or choose Section there. Or use a model with a larger limit.")
    }
}

/// Whether a server refused a request for its length, with the model's limit
/// and the request's size in tokens if it says them.
fn too_long(body: &str) -> Option<(Option<u64>, Option<u64>)> {
    const SIGNS: [&str; 10] = [
        "maximum context", "context length", "context_length", "context window", "context size", "context_size", "n_ctx", "prompt is too long", "prompt too long", "too many tokens",
    ];
    let low = body.to_lowercase();
    SIGNS.iter().find(|s| low.contains(**s))?;
    let v: Value = serde_json::from_str(body).unwrap_or_default();
    if let Some(limit) = v["error"]["n_ctx"].as_u64() {
        return Some((Some(limit), v["error"]["n_prompt_tokens"].as_u64()));
    }
    let text = server_says(body).unwrap_or_default().to_lowercase();
    let number = |w: &str| w.trim_matches(|c: char| !c.is_alphanumeric()).replace(',', "").parse::<u64>().ok();
    let numbers = |t: &str| t.split_whitespace().filter_map(number).collect::<Vec<_>>();
    // "31204 tokens > 24576 maximum"
    if let Some((a, b)) = text.split_once(" > ") {
        if let (Some(size), Some(limit)) = (numbers(a).pop(), numbers(b).first()) {
            return Some((Some(*limit), Some(size)));
        }
    }
    let limit = SIGNS.iter().find_map(|s| numbers(text.split_once(s)?.1).first().copied());
    // (Longer numbers are a date or an id.)
    let size = limit.and_then(|l| numbers(&text).into_iter().find(|n| *n > l && *n < 100_000_000));
    Some((limit, size))
}

/// The message in a server's refusal, as text: from the usual JSON forms, or
/// the reply itself unless that's a web page or other JSON.
fn server_says(body: &str) -> Option<String> {
    let text = match serde_json::from_str::<Value>(body) {
        Ok(Value::String(t)) => t,
        Ok(v) => [&v["error"]["message"], &v["error"], &v["message"], &v["detail"], &v["detail"][0]["msg"]].into_iter().find_map(Value::as_str)?.to_string(),
        Err(_) if body.trim_start().starts_with(['<', '{', '[']) => return None,
        Err(_) => body.to_string(),
    };
    let one = text.split(|c: char| c.is_whitespace() || c.is_control()).filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" ");
    match one.chars().count() {
        0 => None,
        n if n > 300 => Some(format!("{}…", one.chars().take(300).collect::<String>())),
        _ => Some(one),
    }
}

/// 24576 as "24,576".
fn thousands(n: u64) -> String {
    let d = n.to_string();
    d.char_indices().map(|(i, c)| if i > 0 && (d.len() - i) % 3 == 0 { format!(",{c}") } else { c.to_string() }).collect()
}

/// The arguments of a local model's tool call, or what to tell the model when
/// they can't be read: it may have broken off in the middle.
fn tool_arguments(name: &str, args: &str) -> Result<Value, String> {
    // (Some servers send nothing for a tool that takes nothing.)
    let args = if args.trim().is_empty() { "{}" } else { args };
    let why = match serde_json::from_str::<Value>(args) {
        Ok(a) if a.is_object() => return Ok(a),
        Ok(_) => "aren't a JSON object".to_string(),
        Err(e) => format!("aren't complete, valid JSON ({e})"),
    };
    Err(format!("{name} wasn't run, because its arguments {why}. Call it again with all its arguments in one JSON object."))
}

fn tool_title(name: &str, a: &Value) -> String {
    match name {
        "read_document" => "Read the document".into(),
        "edit_document" => format!("Edit: “{}”", short(a["old_text"].as_str().unwrap_or(""))),
        "replace_document" => "Rewrite the document".into(),
        "save_document" => "Save the document".into(),
        "open_file" => format!("Open {}", a["path"].as_str().unwrap_or("a file")),
        n => n.to_string(),
    }
}

fn short(s: &str) -> String {
    let one = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if one.chars().count() > 60 { format!("{}…", one.chars().take(60).collect::<String>()) } else { one }
}

fn run_local_tool(name: &str, a: &Value, w: &Waker) -> Result<String, String> {
    // An argument it can't do without. (It can be "", but only if the model says so.)
    let text = |key: &str| {
        let why = if a[key].is_null() { "is missing" } else { "isn't a string" };
        a[key].as_str().ok_or_else(|| format!("{name} wasn't run, because \"{key}\" {why}. Call it again with \"{key}\" as a string."))
    };
    let ask = |ev: fn(Sender<String>) -> Ev| {
        let (tx, rx) = mpsc::channel();
        w.send(ev(tx));
        rx.recv().map_err(|_| "the app closed".to_string())
    };
    let write = |ev: &dyn Fn(Sender<Result<(), String>>) -> Ev| {
        let (tx, rx) = mpsc::channel();
        w.send(ev(tx));
        rx.recv().map_err(|_| "the app closed".to_string())?
    };
    match name {
        "read_document" => ask(|reply| Ev::ReadDoc { reply }),
        "edit_document" => {
            let (old, new) = (&*plain(text("old_text")?), &*plain(text("new_text")?));
            // (The model isn't shown this text.)
            let doc = ask(|reply| Ev::ReadPart { reply })?;
            let n = if old.is_empty() { 0 } else { doc.matches(old).count() };
            match n {
                0 => Err("old_text isn't in the document; read it again and copy the passage exactly.".into()),
                1 => write(&|reply| Ev::EditDoc { base: doc.clone(), text: doc.replacen(old, new, 1), reply }).map(|_| "Done.".into()),
                _ => Err("old_text appears more than once; include more of the passage.".into()),
            }
        }
        "replace_document" => {
            let new = text("text")?;
            write(&|reply| Ev::WriteDoc { text: new.to_string(), approved: false, reply }).map(|_| "Done.".into())
        }
        "save_document" | "open_file" => {
            let arg = if name == "open_file" { text("path")?.to_string() } else { String::new() };
            let (tx, rx) = mpsc::channel();
            w.send(Ev::Action { what: name.to_string(), arg, reply: tx });
            rx.recv().map_err(|_| "the app closed".to_string())?
        }
        _ => Err(format!("There's no tool called {name}.")),
    }
}

/// Splits streamed text into thinking (inside `<think>…</think>`, as Qwen and
/// DeepSeek models write it) and the answer.
#[derive(Default)]
pub struct ThinkSplit {
    inside: bool,
    held: String,
}

impl ThinkSplit {
    pub fn feed(&mut self, piece: &str) -> Vec<(bool, String)> {
        self.held.push_str(piece);
        let mut out = Vec::new();
        loop {
            let tag = if self.inside { "</think>" } else { "<think>" };
            if let Some(k) = self.held.find(tag) {
                let before: String = self.held[..k].to_string();
                if !before.is_empty() {
                    out.push((self.inside, before));
                }
                self.held = self.held[k + tag.len()..].to_string();
                self.inside = !self.inside;
                continue;
            }
            // Keep back what might be the start of a tag.
            let keep = (1..tag.len()).rev().find(|&n| self.held.len() >= n && self.held.is_char_boundary(self.held.len() - n) && tag.starts_with(&self.held[self.held.len() - n..])).unwrap_or(0);
            let cut = self.held.len() - keep;
            if cut > 0 {
                out.push((self.inside, self.held[..cut].to_string()));
                self.held = self.held[cut..].to_string();
            }
            break;
        }
        out
    }
}

// ------------------------------------------------------------------ diffs

/// A line of a before-and-after view.
#[derive(Clone, Debug, PartialEq)]
pub enum DiffLine {
    Same(String),
    Removed(String),
    Added(String),
    /// Unchanged lines left out.
    Gap(usize),
}

/// The changed lines of `old` → `new`, with one line of context around each
/// change and long unchanged runs folded into a [`DiffLine::Gap`].
pub fn diff(old: &str, new: &str) -> Vec<DiffLine> {
    let a: Vec<&str> = old.lines().collect();
    let b: Vec<&str> = new.lines().collect();
    // Trim the common start and end, then a plain LCS on what's left.
    let mut pre = 0;
    while pre < a.len() && pre < b.len() && a[pre] == b[pre] {
        pre += 1;
    }
    let mut suf = 0;
    while suf < a.len() - pre && suf < b.len() - pre && a[a.len() - 1 - suf] == b[b.len() - 1 - suf] {
        suf += 1;
    }
    let (ma, mb) = (&a[pre..a.len() - suf], &b[pre..b.len() - suf]);
    let mut core: Vec<DiffLine> = Vec::new();
    if ma.len() * mb.len() <= 4_000_000 {
        let mut dp = vec![vec![0u32; mb.len() + 1]; ma.len() + 1];
        for i in (0..ma.len()).rev() {
            for j in (0..mb.len()).rev() {
                dp[i][j] = if ma[i] == mb[j] { dp[i + 1][j + 1] + 1 } else { dp[i + 1][j].max(dp[i][j + 1]) };
            }
        }
        let (mut i, mut j) = (0, 0);
        while i < ma.len() || j < mb.len() {
            if i < ma.len() && j < mb.len() && ma[i] == mb[j] {
                core.push(DiffLine::Same(ma[i].into()));
                i += 1;
                j += 1;
            } else if i < ma.len() && (j == mb.len() || dp[i + 1][j] >= dp[i][j + 1]) {
                core.push(DiffLine::Removed(ma[i].into()));
                i += 1;
            } else {
                core.push(DiffLine::Added(mb[j].into()));
                j += 1;
            }
        }
    } else {
        core.extend(ma.iter().map(|l| DiffLine::Removed(l.to_string())));
        core.extend(mb.iter().map(|l| DiffLine::Added(l.to_string())));
    }
    let mut all: Vec<DiffLine> = a[..pre].iter().map(|l| DiffLine::Same(l.to_string())).collect();
    all.extend(core);
    all.extend(a[a.len() - suf..].iter().map(|l| DiffLine::Same(l.to_string())));
    // Fold unchanged runs, keeping one line next to each change.
    let changed: Vec<bool> = all.iter().map(|d| !matches!(d, DiffLine::Same(_))).collect();
    let near = |k: usize| changed[k] || (k > 0 && changed[k - 1]) || changed.get(k + 1).copied().unwrap_or(false);
    let mut out = Vec::new();
    let mut gap = 0;
    for (k, d) in all.into_iter().enumerate() {
        if near(k) {
            if gap > 0 {
                out.push(DiffLine::Gap(gap));
                gap = 0;
            }
            out.push(d);
        } else {
            gap += 1;
        }
    }
    if gap > 0 {
        out.push(DiffLine::Gap(gap));
    }
    out
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    #[test]
    fn diff_shows_changes_with_context() {
        let d = diff("a\nb\nc\nd\ne\nf", "a\nb\nC\nd\ne\nf\ng");
        assert_eq!(
            d,
            vec![
                DiffLine::Gap(1),
                DiffLine::Same("b".into()),
                DiffLine::Removed("c".into()),
                DiffLine::Added("C".into()),
                DiffLine::Same("d".into()),
                DiffLine::Gap(1),
                DiffLine::Same("f".into()),
                DiffLine::Added("g".into()),
            ]
        );
    }

    #[test]
    fn thinking_is_split_from_the_answer() {
        let mut t = ThinkSplit::default();
        let mut got = Vec::new();
        for p in ["<thi", "nk>hmm</th", "ink>Hello", " there"] {
            got.extend(t.feed(p));
        }
        let thought: String = got.iter().filter(|g| g.0).map(|g| g.1.as_str()).collect();
        let said: String = got.iter().filter(|g| !g.0).map(|g| g.1.as_str()).collect();
        assert_eq!((thought.as_str(), said.as_str()), ("hmm", "Hello there"));
    }

    #[test]
    fn another_file_keeps_its_line_endings() {
        let dir = std::env::temp_dir().join(format!("markcraft-other-file-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // (Any program will do: nothing is sent to it.)
        let mut child = Command::new(std::env::current_exe().unwrap()).arg("--list").stdin(Stdio::piped()).stdout(Stdio::null()).spawn().unwrap();
        let (tx, _rx) = mpsc::channel();
        let mut served = Served {
            w: Waker { tx, ctx: Default::default() },
            doc: DocInfo { path: dir.join("doc.md") },
            out: Arc::new(Mutex::new(child.stdin.take().unwrap())),
            cancel: Default::default(),
            approved_edits: 0,
            proposed: HashMap::new(),
            known: Known::default(),
        };
        let path = dir.join("other.md");
        for (raw, sent, want) in [
            (Some("a\r\nb\r\n"), "a\nbetter\n", "a\r\nbetter\r\n"),
            (Some("a\r\nb\r\n"), "a\r\nbetter\r\n", "a\r\nbetter\r\n"),
            (Some("a\nb\n"), "a\r\nbetter\r\n", "a\nbetter\n"),
            (Some("a\r\nb\nc\n"), "a\nb\nbetter\n", "a\r\nb\nbetter\n"),
            // Nothing to go by: as the agent has it.
            (None, "a\r\nb\r\n", "a\r\nb\r\n"),
            (Some(""), "a\r\nb\r\n", "a\r\nb\r\n"),
        ] {
            println!("{raw:?} {sent:?}");
            let _ = std::fs::remove_file(&path);
            if let Some(raw) = raw {
                std::fs::write(&path, raw).unwrap();
                let got = served.request("fs/read_text_file", &json!({ "path": path })).unwrap();
                assert_eq!(got["content"], raw.replace("\r\n", "\n"));
            }
            served.approved_edits = 1;
            served.request("fs/write_text_file", &json!({ "path": path, "content": sent })).unwrap();
            assert_eq!(std::fs::read_to_string(&path).unwrap(), want);
        }
        let _ = child.wait();
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A connection writes other files on its own thread. It doesn't while
    /// they're discarded, and what was agreed to before that doesn't count
    /// after it: it's asked again, and says that it's from before.
    #[test]
    fn a_connection_doesnt_write_back_a_discarded_file() {
        let dir = std::env::temp_dir().join(format!("markcraft-write-discarded-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // (Any program will do: nothing is sent to it.)
        let mut child = Command::new(std::env::current_exe().unwrap()).arg("--list").stdin(Stdio::piped()).stdout(Stdio::null()).spawn().unwrap();
        let (tx, rx) = mpsc::channel();
        let (gate, cancel) = (Arc::<Gate>::default(), Arc::<AtomicBool>::default());
        let mut served = Served {
            w: Waker { tx, ctx: Default::default() },
            doc: DocInfo { path: dir.join("doc.md") },
            out: Arc::new(Mutex::new(child.stdin.take().unwrap())),
            cancel: cancel.clone(),
            approved_edits: 0,
            proposed: HashMap::new(),
            known: Known::new(gate.clone()),
        };
        let c = dir.join("c.md");
        let has = || std::fs::read_to_string(&c).unwrap();
        let what = crate::ToDiscard::new(vec![crate::tests::change(&c, crate::git::Kind::Modified)]);
        let discard = |during: &mut dyn FnMut()| {
            assert!(gate.begin(&what));
            std::fs::write(&c, "committed").unwrap();
            during();
            gate.end(std::slice::from_ref(&c));
        };
        let write = json!({ "path": c, "content": "theirs" });
        // Answers the next question after `first`; whether it was from before.
        let answer = |rx: Receiver<Ev>, yes: bool, first: Box<dyn FnOnce() + Send>| {
            std::thread::spawn(move || {
                let Ok(Ev::Ask { reply, files, outdated, edit, .. }) = rx.recv_timeout(std::time::Duration::from_secs(20)) else { panic!("it asks") };
                assert!(edit && files.len() == 1);
                first();
                let _ = reply.send(Some(if yes { "allow" } else { "reject" }.into()));
                (outdated, rx)
            })
        };
        std::fs::write(&c, "edited").unwrap();

        // During the discard: refused, whatever was approved, and nobody is asked.
        discard(&mut || {
            served.approved_edits = 1;
            assert!(served.request("fs/write_text_file", &write).unwrap_err().contains("discarding"));
        });
        assert!(rx.try_recv().is_err());
        assert_eq!(has(), "committed");

        // After it, an OK from before doesn't count. Nor does a No make the next one count.
        let mut rx = rx;
        for yes in [false, true] {
            served.approved_edits = 1;
            let person = answer(rx, yes, Box::new(|| {}));
            assert_eq!(served.request("fs/write_text_file", &write).is_ok(), yes);
            let outdated;
            (outdated, rx) = person.join().unwrap();
            assert!(outdated);
            assert_eq!(has(), if yes { "theirs" } else { "committed" });
        }
        served.approved_edits = 1;
        served.request("fs/write_text_file", &write).unwrap();

        // The same goes for a question of its own, which names the file by its step.
        discard(&mut || {});
        served.update(&json!({ "sessionUpdate": "tool_call", "toolCallId": "1", "title": "Edit", "locations": [{ "path": c }] }));
        assert!(matches!(rx.recv(), Ok(Ev::Step { .. })));
        let permission = json!({ "toolCall": { "toolCallId": "1", "title": "Edit", "kind": "edit" }, "options": [{ "optionId": "allow", "name": "Yes", "kind": "allow_once" }] });
        let person = answer(rx, true, Box::new(|| {}));
        served.request("session/request_permission", &permission).unwrap();
        let (outdated, rx) = person.join().unwrap();
        assert!(outdated);

        // It has read it again: then it counts.
        discard(&mut || {});
        served.request("fs/read_text_file", &json!({ "path": c })).unwrap();
        served.request("fs/write_text_file", &write).unwrap();
        assert_eq!(has(), "theirs");

        // A discard between the question and the answer.
        let (g, w, f) = (gate.clone(), what.clone(), c.clone());
        let person = answer(rx, true, Box::new(move || {
            assert!(g.begin(&w));
            std::fs::write(&f, "committed").unwrap();
            g.end(&[f]);
        }));
        assert!(served.request("fs/write_text_file", &write).unwrap_err().contains("discarded"));
        let (_, rx) = person.join().unwrap();
        assert_eq!(has(), "committed");

        // Nor does one begin in the middle of a write.
        let writing = served.known.write(&dir.join("c.md"), &AtomicBool::new(false));
        assert!(writing.is_err(), "it doesn't know what's there now");
        served.request("fs/read_text_file", &json!({ "path": c })).unwrap();
        let writing = served.known.write(&c, &AtomicBool::new(false)).unwrap();
        assert!(!gate.begin(&what) && gate.writing() == [c.clone()]);
        drop(writing);
        assert!(gate.begin(&what));
        gate.end(&[]);

        // Stopped: nothing is written any more, and nobody is asked.
        cancel.store(true, Ordering::Relaxed);
        served.approved_edits = 1;
        assert!(served.request("fs/write_text_file", &write).unwrap_err().contains("stopped"));
        assert!(rx.try_recv().is_err());
        assert_eq!(has(), "committed");
        let _ = child.wait();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_local_models_passage_is_found_and_put_in_without_carriage_returns() {
        let (tx, rx) = mpsc::channel();
        let app = std::thread::spawn(move || {
            let mut got = None;
            for e in rx {
                match e {
                    Ev::ReadPart { reply } => drop(reply.send("a\nb\nc\n".into())),
                    Ev::EditDoc { text, reply, .. } => {
                        got = Some(text);
                        let _ = reply.send(Ok(()));
                    }
                    _ => {}
                }
            }
            got
        });
        let edit = json!({ "old_text": "a\r\nb", "new_text": "a\r\nbetter" });
        assert!(run_local_tool("edit_document", &edit, &Waker { tx, ctx: Default::default() }).is_ok());
        assert_eq!(app.join().unwrap().as_deref(), Some("a\nbetter\nc\n"));
    }

    #[test]
    fn settings_start_with_the_five_agents_and_both_switches_off() {
        let s = Settings::default();
        let names: Vec<&str> = s.agents.iter().map(|a| a.name.as_str()).collect();
        assert_eq!(names, ["Claude Code", "GitHub Copilot", "Ollama", "oMLX", "MTPLX"]);
        assert!(!s.auto_edits && !s.auto_commands);
        assert_eq!(s.agents[1].args, ["--acp"]);
        assert_eq!(s.agents[4].url, "http://localhost:8000/v1");
    }

    /// An agents.json in a folder of its own.
    fn settings_file(name: &str, text: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("markcraft-agents-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("agents.json"), text).unwrap();
        dir.join("agents.json")
    }

    fn names(s: &Settings) -> Vec<&str> {
        s.agents.iter().map(|a| a.name.as_str()).collect()
    }

    #[test]
    fn mtplx_is_added_once_at_the_end_of_a_saved_list() {
        let old = json!({ "selected": 2, "auto_edits": true, "agents": [
            { "name": "Mine", "kind": "local", "url": "http://10.0.0.5:9/v1", "model": "m", "note": "kept" },
            { "name": "Claude Code", "kind": "acp", "command": "npx", "args": ["-y", "x"] },
            { "name": "oMLX", "kind": "local", "url": "http://localhost:8010/v1", "model": "" },
        ] });
        let p = settings_file("once", &old.to_string());
        let s = Settings::load_from(&p);
        assert_eq!(names(&s), ["Mine", "Claude Code", "oMLX", "MTPLX"]);
        assert_eq!((s.selected, s.auto_edits, s.agents[2].url.as_str()), (2, true, "http://localhost:8010/v1"));
        // It's in the file at once, and nothing else there changed.
        let mut file: Value = serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
        assert_eq!(file["agents"].as_array_mut().unwrap().pop().unwrap()["name"], "MTPLX");
        assert_eq!(file.as_object_mut().unwrap().remove("offered"), Some(json!(["MTPLX"])));
        assert_eq!(file.as_object_mut().unwrap().remove("earlier_order"), Some(json!(["Mine", "Claude Code", "oMLX"])));
        assert_eq!(file, old);
        assert_eq!(names(&Settings::load_from(&p)), ["Mine", "Claude Code", "oMLX", "MTPLX"]);

        // Taken out, it stays out, also after MarkCraft saves its settings.
        let mut s = Settings::load_from(&p);
        s.agents.pop();
        s.save_to(&p);
        let mut s = Settings::load_from(&p);
        s.save_to(&p);
        assert_eq!(names(&Settings::load_from(&p)), ["Mine", "Claude Code", "oMLX"]);
        let _ = std::fs::remove_dir_all(p.parent().unwrap());
    }

    #[test]
    fn an_mtplx_of_the_persons_own_is_enough() {
        let p = settings_file("own", r#"{"agents":[{"name":"My mtplx box","kind":"local","url":"http://10.0.0.5:8000/v1"}]}"#);
        assert_eq!(names(&Settings::load_from(&p)), ["My mtplx box"]);
        let _ = std::fs::remove_dir_all(p.parent().unwrap());
    }

    #[test]
    fn a_damaged_settings_file_is_left_alone() {
        for text in ["{\"agents\": [", "", "[]", "{\"agents\": {}}", "{\"agents\": [{\"nme\": \"x\"}]}"] {
            let p = settings_file("damaged", text);
            let mut s = Settings::load_from(&p);
            assert_eq!(s.unreadable.as_deref(), Some(&*p), "{text}");
            assert_eq!(s.agents, default_agents());
            s.save_to(&p);
            assert_eq!(std::fs::read_to_string(&p).unwrap(), text);
            // Once it's out of the way, settings are saved again.
            std::fs::remove_file(&p).unwrap();
            s.save_to(&p);
            assert!(Settings::load_from(&p).unreadable.is_none());
        }
        let p = settings_file("damaged", "");
        std::fs::write(&p, b"\xff\xfe").unwrap();
        Settings::load_from(&p).save_to(&p);
        assert_eq!(std::fs::read(&p).unwrap(), b"\xff\xfe");
        let _ = std::fs::remove_dir_all(p.parent().unwrap());
    }

    #[test]
    fn one_entry_that_cant_be_used_leaves_the_whole_file_alone() {
        let text = r#"{"agents":[{"name":"Claude Code","kind":"acp","command":"npx"},{"nme":"My box","kind":"local","url":"http://10.0.0.5:9/v1"},{"name":"oMLX","kind":"local"}]}"#;
        for (text, why) in [(text, "number 2"), (r#"{"offered":"MTPLX","agents":[{"name":"oMLX"}]}"#, "offered")] {
            let p = settings_file("one-bad", text);
            let mut s = Settings::load_from(&p);
            s.open = true;
            s.save_to(&p);
            assert_eq!(std::fs::read_to_string(&p).unwrap(), text);
            assert_eq!(s.agents, default_agents());
            // It says which file, what's wrong with it and what to do.
            for say in [&*p.to_string_lossy(), why, "Repair"] {
                assert!(s.trouble.contains(say), "{say}: {}", s.trouble);
            }
            let _ = std::fs::remove_dir_all(p.parent().unwrap());
        }
    }

    #[test]
    fn a_settings_file_damaged_while_markcraft_runs_is_left_alone() {
        let p = settings_file("damaged-later", &json!({ "agents": [{ "name": "My box", "kind": "local", "url": "http://10.0.0.5:9/v1" }] }).to_string());
        let good = std::fs::read_to_string(&p).unwrap();
        for bad in ["{\"agents\": [{\"name\": \"My box\"", "", "{\"agents\": [{\"name\": \"My box\"}, {\"nme\": \"Other\"}]}"] {
            std::fs::write(&p, &good).unwrap();
            let mut s = Settings::load_from(&p);
            std::fs::write(&p, bad).unwrap();
            s.auto_edits = true;
            s.save_to(&p);
            assert_eq!(std::fs::read_to_string(&p).unwrap(), bad);
            assert!(s.trouble.contains(&*p.to_string_lossy()) && s.trouble.contains("Repair"), "{}", s.trouble);
            // Repaired, it gets the change that waited with the next one.
            std::fs::write(&p, &good).unwrap();
            s.open = true;
            s.save_to(&p);
            assert_eq!(s.trouble, "");
            let s = Settings::load_from(&p);
            assert!(s.auto_edits && s.open && s.agents[0].name == "My box");
        }
        let _ = std::fs::remove_dir_all(p.parent().unwrap());
    }

    #[test]
    fn an_edit_by_hand_while_markcraft_runs_is_kept() {
        let p = settings_file("by-hand", "");
        std::fs::remove_file(&p).unwrap();
        let mut s = Settings::load_from(&p);
        s.save_to(&p);
        // MTPLX and Claude Code are taken out, one is added, and notes are made.
        let mut v: Value = serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
        let list = v["agents"].as_array_mut().unwrap();
        list.pop();
        list.remove(0);
        list.insert(0, json!({ "name": "My box", "kind": "local", "url": "http://10.0.0.5:9/v1", "note": "mine" }));
        v["note"] = json!("also mine");
        let by_hand = v.to_string();
        std::fs::write(&p, &by_hand).unwrap();
        // With nothing changed here, the file isn't written at all.
        s.save_to(&p);
        assert_eq!(std::fs::read_to_string(&p).unwrap(), by_hand);
        // What's changed here goes to the same assistant, wherever it is now.
        s.open = true;
        s.selected = 3;
        s.agents[3].url = "http://localhost:8010/v1".into();
        s.agents[4].url = "http://localhost:8011/v1".into(); // MTPLX: it stays out
        s.save_to(&p);
        v["open"] = json!(true);
        v["selected"] = json!(3);
        v["agents"][3]["url"] = json!("http://localhost:8010/v1");
        assert_eq!(v["agents"][3]["name"], "oMLX");
        assert_eq!(serde_json::from_str::<Value>(&std::fs::read_to_string(&p).unwrap()).unwrap(), v);
        assert_eq!(names(&Settings::load_from(&p)), ["My box", "GitHub Copilot", "Ollama", "oMLX"]);
        let _ = std::fs::remove_dir_all(p.parent().unwrap());
    }

    #[test]
    fn two_windows_keep_each_others_settings() {
        let p = settings_file("two-windows", "");
        std::fs::remove_file(&p).unwrap();
        let (mut a, mut b) = (Settings::load_from(&p), Settings::load_from(&p));
        a.width = 500.0;
        a.agents[2].url = "http://localhost:1/v1".into();
        a.save_to(&p);
        b.auto_edits = true;
        b.agents[2].model = "q".into();
        b.agents[3].url = "http://localhost:2/v1".into();
        b.save_to(&p);
        a.open = true;
        a.save_to(&p);
        b.scope = Scope::Section;
        b.save_to(&p);
        // Neither is held up, and both changes are there.
        assert_eq!((&*a.trouble, &*b.trouble), ("", ""));
        let s = Settings::load_from(&p);
        assert!((s.width, s.auto_edits, s.open, s.scope) == (500.0, true, true, Scope::Section));
        assert_eq!((&*s.agents[2].url, &*s.agents[2].model, &*s.agents[3].url), ("http://localhost:1/v1", "q", "http://localhost:2/v1"));
        // Of the same setting, the last change counts.
        a.width = 400.0;
        a.save_to(&p);
        b.width = 450.0;
        b.save_to(&p);
        assert_eq!(Settings::load_from(&p).width, 450.0);
        let _ = std::fs::remove_dir_all(p.parent().unwrap());
    }

    #[test]
    fn a_change_that_isnt_stored_is_said() {
        let p = settings_file("not-stored", r#"{"agents":[{"name":"My box","kind":"local","url":"http://10.0.0.5:9/v1"},{"name":"oMLX","kind":"local"}]}"#);
        let mut s = Settings::load_from(&p);
        crate::lock_file(&p, true);
        s.auto_edits = true;
        s.save_to(&p);
        let said = s.trouble.clone();
        crate::lock_file(&p, false);
        assert!(said.contains("can't save") && said.contains(&*p.to_string_lossy()), "{said}");
        s.save_to(&p);
        assert_eq!(s.trouble, "");
        assert!(Settings::load_from(&p).auto_edits);
        // Renamed by hand meanwhile.
        let by_hand = std::fs::read_to_string(&p).unwrap().replace("My box", "My other box");
        std::fs::write(&p, &by_hand).unwrap();
        s.agents[0].url = "http://10.0.0.6:9/v1".into();
        s.save_to(&p);
        assert!(s.trouble.contains("My box") && s.trouble.contains("Restart"), "{}", s.trouble);
        assert_eq!(std::fs::read_to_string(&p).unwrap(), by_hand);
        let _ = std::fs::remove_dir_all(p.parent().unwrap());
    }

    #[test]
    fn a_model_the_app_picked_doesnt_replace_one_set_by_hand() {
        let p = settings_file("picked", r#"{"agents":[{"name":"MTPLX","kind":"local","model":""}]}"#);
        let mut s = Settings::load_from(&p);
        s.use_model(0, "first".into());
        std::fs::write(&p, r#"{"agents":[{"name":"MTPLX","kind":"local","model":"mine"}]}"#).unwrap();
        s.open = true;
        s.save_to(&p);
        assert_eq!(Settings::load_from(&p).agents[0].model, "mine");
        // One the person picks is saved.
        s.agents[0].model = "second".into();
        s.save_to(&p);
        assert_eq!(Settings::load_from(&p).agents[0].model, "second");
        let _ = std::fs::remove_dir_all(p.parent().unwrap());
    }

    #[test]
    fn typed_addresses_are_completed_or_refused() {
        for (typed, want) in [
            ("localhost:8001", "http://localhost:8001/v1"),
            (" http://localhost:8001/ ", "http://localhost:8001/v1"),
            ("HTTP://LocalHost:8001/v1//", "http://localhost:8001/v1"),
            ("localhost:8001/api/v2/", "http://localhost:8001/api/v2"),
            ("192.168.1.20:8000", "http://192.168.1.20:8000/v1"),
            ("studio.local", "http://studio.local/v1"),
            ("[::1]:8000", "http://[::1]:8000/v1"),
            ("http://[fe80::1]:8000/v1", "http://[fe80::1]:8000/v1"),
        ] {
            assert_eq!(normalize(typed).as_deref(), Ok(want), "{typed}");
        }
        for (typed, why) in [
            ("https://localhost:8000/v1", "https"),
            ("HTTPS://example.com", "https"),
            ("https:localhost", "https"),
            ("ftp://localhost/v1", "http://"),
            ("file:///v1", "http://"),
            ("http://me:secret@localhost:8000/v1", "password"),
            ("me@localhost:8000", "password"),
            ("localhost:8000/v1?key=secret", "?"),
            ("localhost:8000/v1#top", "#"),
            ("", "Type it"),
            ("8001", "Type it"),
            ("http:/localhost", "Type it"),
            ("http://", "Type it"),
            ("::1", "Type it"),
            ("localhost:99999", "Type it"),
            ("local host:8000", "Type it"),
        ] {
            let e = normalize(typed).expect_err(typed);
            assert!(e.contains(why) && !e.contains("secret"), "{typed}: {e}");
        }
        for (address, other) in [
            ("http://localhost:1/v1", false),
            ("http://127.0.0.2/v1", false),
            ("http://[::1]:8000/v1", false),
            ("http://192.168.1.20/v1", true),
            ("http://localhost.example.com/v1", true),
        ] {
            assert_eq!(on_another_computer(address), other, "{address}");
        }
    }

    /// A server on this computer that answers each path with a status line and
    /// the rest of the reply, 404 otherwise. Gives its address.
    fn server(replies: &'static [(&'static str, &'static str, &'static str, &'static str)]) -> String {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/v1", l.local_addr().unwrap());
        std::thread::spawn(move || {
            for s in l.incoming() {
                let mut s = s.unwrap();
                let mut r = BufReader::new(s.try_clone().unwrap());
                let mut lines = r.by_ref().lines().map_while(Result::ok);
                let first = lines.next().unwrap_or_default();
                // (All of the request is read, or closing would cut the reply off.)
                let head: Vec<String> = lines.by_ref().take_while(|l| !l.is_empty()).collect();
                let len = head.iter().find_map(|l| l.to_lowercase().strip_prefix("content-length:").map(|n| n.trim().parse::<usize>().unwrap()));
                let _ = r.read_exact(&mut vec![0; len.unwrap_or(0)]);
                let path = first.split(' ').nth(1).unwrap_or("");
                let (_, status, headers, body) = replies.iter().find(|r| r.0 == path).copied().unwrap_or(("", "404 Not Found", "", ""));
                let _ = write!(s, "HTTP/1.1 {status}\r\n{headers}Content-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
            }
        });
        url
    }

    /// What the panel says after connecting to `url` as `name`.
    fn said(name: &str, url: &str) -> (bool, String) {
        let def = AgentDef { name: name.into(), url: url.into(), ..default_agents().pop().unwrap() };
        let conn = connect(&def, PathBuf::new(), DocInfo { path: PathBuf::new() }, Default::default(), Default::default());
        loop {
            match conn.rx.recv_timeout(std::time::Duration::from_secs(20)).unwrap() {
                Ev::Status { note, .. } if note.starts_with("Looking") => assert!(note.contains(url), "{note}"),
                Ev::Status { connected, note } => return (connected, note),
                _ => {}
            }
        }
    }

    #[test]
    fn the_product_that_answers_is_named_only_if_it_says_so() {
        let mtplx = server(&[("/v1/models", "200 OK", "", r#"{"data":[{"id":"q","owned_by":"mtplx"}]}"#)]);
        let omlx = server(&[("/v1/models", "200 OK", "", r#"{"data":[{"id":"q","owned_by":"omlx"}]}"#)]);
        let plain = server(&[("/v1/models", "200 OK", "", r#"{"data":[{"id":"q","owned_by":"library"}]}"#)]);
        assert_eq!(said("MTPLX", &mtplx), (true, "Connected to MTPLX · q".into()));
        assert_eq!(said("oMLX", &omlx), (true, "Connected to oMLX · q".into()));
        assert_eq!(said("MTPLX", &omlx), (true, format!("oMLX is answering at {omlx}, not MTPLX. Connected · q")));
        assert_eq!(said("oMLX", &mtplx), (true, format!("MTPLX is answering at {mtplx}, not oMLX. Connected · q")));
        for name in ["MTPLX", "oMLX", "Ollama"] {
            assert_eq!(said(name, &plain), (true, format!("Connected to {name} · q")));
        }
        // A server of the person's own naming can be any product.
        assert_eq!(said("Mine", &omlx), (true, "Connected to Mine · q".into()));
    }

    #[test]
    fn a_server_that_wants_a_key_is_said_plainly() {
        const NO: &str = "401 Unauthorized";
        let header = server(&[("/v1/models", NO, "X-MTPLX-Server: 1\r\n", "SECRET")]);
        let realm = server(&[("/v1/models", NO, "WWW-Authenticate: Bearer realm=\"mtplx\"\r\n", "SECRET")]);
        let omlx = server(&[("/v1/models", NO, "", "SECRET"), ("/health", "200 OK", "", r#"{"engine_pool":{}}"#)]);
        let plain = server(&[("/v1/models", "403 Forbidden", "", "SECRET"), ("/health", "200 OK", "", r#"{"status":"ok"}"#)]);
        let key = "requires an API key, and MarkCraft can't send one yet.";
        for url in [&header, &realm] {
            assert_eq!(said("MTPLX", url), (false, format!("MTPLX at {url} {key}")));
            assert_eq!(said("oMLX", url), (false, format!("MTPLX is answering at {url}, not oMLX. It {key}")));
        }
        assert_eq!(said("MTPLX", &omlx), (false, format!("oMLX is answering at {omlx}, not MTPLX. It {key}")));
        assert_eq!(said("oMLX", &omlx), (false, format!("oMLX at {omlx} {key}")));
        assert_eq!(said("MTPLX", &plain), (false, format!("MTPLX at {plain} {key}")));
    }

    #[test]
    fn a_refusal_is_said_in_plain_words() {
        let say = |body: &str| refusal("U", Some(400), body, 0, 1000);
        let less = "Select some text, then choose Selection under the message box, or choose Section there. Or use a model with a larger limit.";
        let both = format!("The document and conversation are too long for this model: 31,204 tokens, and it takes at most 24,576 (1,000 tokens are about 750 words). {less}");
        for body in [
            r#"{"error":{"message":"This model's maximum context length is 24576 tokens. However, you requested 31204 tokens (30180 in the messages, 1024 in the tools).","code":"context_length_exceeded"}}"#,
            r#"{"error":{"message":"This model's maximum context length is 24,576 tokens. However, your request has 31,204 input tokens."}}"#,
            r#"{"error":{"code":400,"message":"the request exceeds the available context size, try increasing it","n_prompt_tokens":31204,"n_ctx":24576}}"#,
            r#"{"error":"request (31204 tokens) exceeds the available context size (24576 tokens)"}"#,
            r#"{"detail":"Prompt too long: 31204 tokens exceeds max context window of 24576 tokens"}"#,
            "prompt is too long: 31204 tokens > 24576 maximum",
        ] {
            assert_eq!(say(body), both, "{body}");
        }
        assert_eq!(say(r#"{"error":{"message":"This model's maximum context length is 24576 tokens."}}"#), format!("The document and conversation are too long for this model: it takes at most 24,576 tokens (about 18,432 words). {less}"));
        assert_eq!(say(r#"{"error":{"message":"Too long","code":"context_length_exceeded"}}"#), format!("The document and conversation are too long for this model. {less}"));
        // When the earlier conversation is what makes it too long.
        let new = "Start a new session with New at the top of the panel, and send your message again there.";
        let long = r#"{"error":{"message":"maximum context length is 24576 tokens, you requested 31204 tokens"}}"#;
        assert!(refusal("U", None, long, 500, 1000).ends_with(new));
        assert!(refusal("U", None, long, 100, 1000).ends_with(less), "it wouldn't fit there either");
        assert!(refusal("U", None, "context_length_exceeded", 600, 1000).ends_with(new));
        for (body, want) in [
            (r#"{"error":{"message":"Model \"q\" isn't\nloaded."}}"#, r#"The model at U refused: Model "q" isn't loaded."#),
            (r#"{"error":"model requires more system memory"}"#, "The model at U refused: model requires more system memory"),
            (r#"{"object":"error","message":"no"}"#, "The model at U refused: no"),
            (r#"{"detail":[{"msg":"Field required"}]}"#, "The model at U refused: Field required"),
            ("Bad Request", "The model at U refused: Bad Request"),
            ("<html>x</html>", "The model at U refused the request (error 400)."),
            (r#"{"status":7}"#, "The model at U refused the request (error 400)."),
            ("", "The model at U refused the request (error 400)."),
        ] {
            assert_eq!(say(body), want, "{body}");
        }
    }

    #[test]
    fn the_local_network_setting_is_only_mentioned_where_it_matters() {
        let mac = cfg!(target_os = "macos");
        for (host, near) in [
            ("192.168.1.20:8000", mac), ("10.0.0.5", mac), ("169.254.3.4", mac), ("studio.local", mac), ("studio", mac), ("[fe80::1]", mac), ("[fd12::1]", mac),
            ("localhost:8000", false), ("127.0.0.1", false), ("[::1]", false), ("8.8.8.8", false), ("example.com", false), ("[2001:db8::1]", false),
        ] {
            assert_eq!(local_network_hint(&format!("http://{host}/v1")).contains("Local Network"), near, "{host}");
        }
    }

    /// A model server that gives each chat request the next of `replies` (a
    /// status line and a body; "CUT" in the body breaks the connection there;
    /// without a status line there's no answer), and sends on what it was asked.
    pub(crate) fn chat_server(replies: &'static [(&'static str, &'static str)]) -> (String, Receiver<Value>) {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/v1", l.local_addr().unwrap());
        let (tx, asked) = mpsc::channel();
        std::thread::spawn(move || {
            let mut replies = replies.iter();
            for s in l.incoming() {
                let mut s = s.unwrap();
                let mut r = BufReader::new(s.try_clone().unwrap());
                let head: Vec<String> = r.by_ref().lines().map_while(Result::ok).take_while(|l| !l.is_empty()).collect();
                let len = head.iter().find_map(|l| l.to_lowercase().strip_prefix("content-length:").map(|n| n.trim().parse::<usize>().unwrap()));
                let mut body = vec![0; len.unwrap_or(0)];
                let _ = r.read_exact(&mut body);
                let (status, reply) = if head[0].contains("/models") {
                    ("200 OK", r#"{"data":[{"id":"q"}]}"#)
                } else {
                    let _ = tx.send(serde_json::from_slice(&body).unwrap());
                    *replies.next().unwrap_or(&("500 No more replies", ""))
                };
                if status.is_empty() {
                    continue;
                }
                let _ = write!(s, "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", reply.len(), reply.split("CUT").next().unwrap());
            }
        });
        (url, asked)
    }

    const OK: &str = "200 OK";
    const HELLO: &str = "data: {\"choices\":[{\"delta\":{\"content\":\"Hello\"}}]}\n\ndata: [DONE]\n\n";
    const TWO_CALLS: &str = "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"a\",\"function\":{\"name\":\"read_document\",\"arguments\":\"{}\"}},{\"index\":1,\"id\":\"b\",\"function\":{\"name\":\"save_document\",\"arguments\":\"{}\"}}]}}]}\n\ndata: [DONE]\n\n";
    const TOO_LONG: (&str, &str) = ("400 Bad Request", r#"{"error":{"message":"This model's maximum context length is 24576 tokens. However, you requested 31204 tokens (1024 in the tools)."}}"#);

    fn chat_with(url: &str) -> Conn {
        let def = AgentDef { url: url.into(), model: "q".into(), ..default_agents().pop().unwrap() };
        connect(&def, PathBuf::new(), DocInfo { path: PathBuf::new() }, Default::default(), Default::default())
    }

    /// Sends a message, answers the tools, and gives how the turn ended.
    /// `stop`: the person stops it when it asks to save.
    fn say(conn: &Conn, text: &str, stop: bool) -> Result<String, String> {
        conn.tx.send(Cmd::Prompt(text.into())).unwrap();
        loop {
            match conn.rx.recv_timeout(std::time::Duration::from_secs(20)).unwrap() {
                Ev::ReadDoc { reply } => drop(reply.send("the document".into())),
                Ev::Action { reply, .. } => {
                    if stop {
                        conn.stop();
                    }
                    drop(reply.send(Ok("Saved.".into())));
                }
                Ev::Done(r) => return Ok(r),
                Ev::Error(e) => return Err(e),
                _ => {}
            }
        }
    }

    /// Each message of a request: who said it, and what.
    fn messages(asked: &Receiver<Value>) -> Vec<String> {
        let v = asked.recv_timeout(std::time::Duration::from_secs(20)).unwrap();
        v["messages"].as_array().unwrap()[1..].iter().map(|m| format!("{}: {}", m["role"].as_str().unwrap(), m["content"].as_str().unwrap())).collect()
    }

    #[test]
    fn what_was_never_answered_isnt_sent_again() {
        // (the replies to the turn that fails, how it ends, whether it's stopped)
        let cases: [(&'static [(&str, &str)], &str, bool); 9] = [
            (&[(OK, HELLO), ("", ""), (OK, HELLO)], "Couldn't reach the model", false),
            (&[(OK, HELLO), (OK, TWO_CALLS), ("", ""), (OK, HELLO)], "Couldn't reach the model", false),
            (&[(OK, HELLO), TOO_LONG, (OK, HELLO)], "31,204", false),
            (&[(OK, HELLO), (OK, TWO_CALLS), TOO_LONG, (OK, HELLO)], "24,576", false),
            (&[(OK, HELLO), (OK, "data: {\"error\":{\"message\":\"out of memory\"}}\n\n"), (OK, HELLO)], "refused: out of memory", false),
            (&[(OK, HELLO), (OK, "data: {\"choices\":[{\"delta\":{\"content\":\"Hel\"}}]}\n\nCUTlo"), (OK, HELLO)], "broke off", false),
            (&[(OK, HELLO), (OK, "CUTx"), (OK, HELLO)], "broke off", false),
            (&[(OK, HELLO), ("401 Unauthorized", "SECRET"), (OK, HELLO)], "requires an API key", false),
            (&[(OK, HELLO), (OK, TWO_CALLS), (OK, HELLO)], "cancelled", true),
        ];
        for (replies, how, stop) in cases {
            let (url, asked) = chat_server(replies);
            let conn = chat_with(&url);
            assert_eq!(say(&conn, "first", false), Ok("end_turn".into()));
            messages(&asked);
            let end = say(&conn, "LONG", stop);
            assert_eq!(end.is_ok(), stop, "{how}: {end:?}");
            let end = end.unwrap_or_else(|e| e);
            assert!(end.contains(how) && !end.contains("SECRET") && !end.contains('{'), "{how}: {end}");
            for _ in 0..replies.len() - 2 {
                messages(&asked);
            }
            assert_eq!(say(&conn, "short", false), Ok("end_turn".into()), "{how}");
            assert_eq!(messages(&asked), ["user: first", "assistant: Hello", "user: short"], "{how}");
        }
    }

    #[test]
    fn a_refusal_for_length_that_mentions_tools_doesnt_turn_them_off() {
        let (url, asked) = chat_server(&[TOO_LONG, (OK, HELLO)]);
        let conn = chat_with(&url);
        assert!(say(&conn, "LONG", false).is_err());
        assert!(say(&conn, "short", false).is_ok());
        for _ in 0..2 {
            assert!(asked.recv().unwrap()["tools"].is_array());
        }
    }

    #[test]
    fn nothing_is_sent_after_markcraft_closed() {
        let (url, asked) = chat_server(&[(OK, TWO_CALLS), (OK, HELLO)]);
        let conn = chat_with(&url);
        conn.tx.send(Cmd::Prompt("x".into())).unwrap();
        let reply = loop {
            match conn.rx.recv_timeout(std::time::Duration::from_secs(20)).unwrap() {
                Ev::ReadDoc { reply } => drop(reply.send("the document".into())),
                Ev::Action { reply, .. } => break reply,
                _ => {}
            }
        };
        messages(&asked);
        // The app's own order: the connection goes, then the open card.
        drop(conn);
        drop(reply);
        assert!(asked.recv_timeout(std::time::Duration::from_secs(1)).is_err(), "one more request");
    }

    #[test]
    fn a_tool_call_that_was_cut_off_isnt_run() {
        const CUT: &str = "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"a\",\"function\":{\"name\":\"replace_document\",\"arguments\":\"{\\\"text\\\": \\\"# On\"}}]},\"finish_reason\":\"length\"}]}\n\ndata: [DONE]\n\n";
        let (url, _asked) = chat_server(&[(OK, CUT)]);
        let conn = chat_with(&url);
        conn.tx.send(Cmd::Prompt("x".into())).unwrap();
        loop {
            match conn.rx.recv_timeout(std::time::Duration::from_secs(20)).unwrap() {
                Ev::WriteDoc { text, .. } => panic!("it would put in {text:?}"),
                Ev::Done(r) => break assert_eq!(r, "max_tokens"),
                Ev::Error(e) => panic!("{e}"),
                _ => {}
            }
        }
    }

    /// A reply that calls a tool with these arguments, and ends with `end`.
    fn call(name: &str, args: &str, end: &str) -> (&'static str, &'static str) {
        let v = json!({ "choices": [{ "delta": { "tool_calls": [{ "index": 0, "id": "a", "function": { "name": name, "arguments": args } }] } }] });
        (OK, format!("data: {v}\n\n{end}").leak())
    }
    const FINISHED: &str = "data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"tool_calls\"}]}\n\ndata: [DONE]\n\n";

    /// Sends a message, lets every tool do what it asks, and gives what they
    /// asked for (reading aside), the steps that failed and how the turn ended.
    fn let_it(conn: &Conn) -> (Vec<String>, usize, String) {
        let (mut did, mut failed) = (Vec::new(), 0);
        conn.tx.send(Cmd::Prompt("x".into())).unwrap();
        loop {
            match conn.rx.recv_timeout(std::time::Duration::from_secs(20)).unwrap() {
                Ev::ReadDoc { reply } | Ev::ReadPart { reply } => drop(reply.send("one two".into())),
                Ev::WriteDoc { text, reply, .. } | Ev::EditDoc { text, reply, .. } => {
                    did.push(text);
                    let _ = reply.send(Ok(()));
                }
                Ev::Action { what, arg, reply } => {
                    did.push(format!("{what} {arg}"));
                    let _ = reply.send(Ok("Done.".into()));
                }
                Ev::Step { status, .. } => failed += usize::from(status == "failed"),
                Ev::Done(r) => return (did, failed, r),
                Ev::Error(e) => panic!("{e}"),
                _ => {}
            }
        }
    }

    #[test]
    fn a_tool_call_that_cant_be_read_isnt_run_and_the_model_is_told() {
        let json = "aren't complete, valid JSON";
        for (name, args, end, told) in [
            // The connection closed in the middle, without a finish_reason.
            ("replace_document", r##"{"text": "# Onl"##, "", json),
            ("replace_document", r##"{"text": "# Only" "x"##, FINISHED, json),
            ("replace_document", r##"{"content": "# New text"}"##, FINISHED, "\"text\" is missing"),
            ("edit_document", r#"{"old_text": "one"}"#, FINISHED, "\"new_text\" is missing"),
            ("edit_document", r#"{"new_text": "three"}"#, FINISHED, "\"old_text\" is missing"),
            ("edit_document", r#"{"old_text": "one", "new_text": null}"#, FINISHED, "\"new_text\" is missing"),
            ("edit_document", r#"{"old_text": "one", "new_text": 3}"#, FINISHED, "\"new_text\" isn't a string"),
            ("edit_document", r#"{"old_text": ["one"], "new_text": ""}"#, FINISHED, "\"old_text\" isn't a string"),
            ("replace_document", r#"{"text": {"a": "b"}}"#, FINISHED, "\"text\" isn't a string"),
            ("replace_document", r#""new""#, FINISHED, "aren't a JSON object"),
            ("replace_document", "", FINISHED, "\"text\" is missing"),
            ("open_file", "{}", FINISHED, "\"path\" is missing"),
            ("open_file", r#"{"path": 1}"#, FINISHED, "\"path\" isn't a string"),
            ("open_file", r#"{"path": "/a"#, "", json),
            ("save_document", "{", "", json),
            ("read_document", "[]", FINISHED, "aren't a JSON object"),
        ] {
            let (url, asked) = chat_server(vec![call(name, args, end), (OK, HELLO)].leak());
            assert_eq!(let_it(&chat_with(&url)), (vec![], 1, "end_turn".into()), "{name} {args}");
            asked.recv().unwrap();
            let sent = asked.recv().unwrap();
            let [.., tried, result] = &sent["messages"].as_array().unwrap()[..] else { panic!() };
            let result_text = result["content"].as_str().unwrap();
            assert!(result_text.starts_with(&format!("Error: {name} wasn't run, because")) && result_text.contains(told), "{args}: {result_text}");
            // The call stays, with its result and arguments any server can read.
            assert_eq!((&tried["tool_calls"][0]["id"], &result["tool_call_id"]), (&json!("a"), &json!("a")));
            let kept = tried["tool_calls"][0]["function"]["arguments"].as_str().unwrap();
            assert!(serde_json::from_str::<Value>(kept).unwrap().is_object(), "{args}: {kept}");
        }
    }

    #[test]
    fn a_tool_call_that_says_empty_is_run() {
        for (name, args, want) in [
            ("replace_document", r#"{"text": ""}"#, &[""][..]),
            ("edit_document", r#"{"old_text": "one ", "new_text": ""}"#, &["two"]),
            ("save_document", "", &["save_document "]),
            ("open_file", r#"{"path": "/a.md"}"#, &["open_file /a.md"]),
            ("read_document", "", &[]),
        ] {
            let (url, _asked) = chat_server(vec![call(name, args, FINISHED), (OK, HELLO)].leak());
            let (did, failed, end) = let_it(&chat_with(&url));
            assert_eq!((&did[..], failed, &*end), (&want.iter().map(|s| s.to_string()).collect::<Vec<_>>()[..], 0, "end_turn"), "{name} {args}");
        }
    }

    #[test]
    fn a_model_that_keeps_calling_wrongly_is_stopped() {
        let (url, asked) = chat_server(vec![call("replace_document", "{", FINISHED); 50].leak());
        assert_eq!(let_it(&chat_with(&url)), (vec![], 10, "max_turn_requests".into()));
        assert_eq!(asked.try_iter().count(), 10);
    }

    #[test]
    fn errors_name_the_address_that_was_tried() {
        let none = server(&[("/v1/models", "200 OK", "", r#"{"data":[]}"#)]);
        let page = server(&[("/v1/models", "200 OK", "", "<html>")]);
        let missing = server(&[]);
        // (Nothing listens there once the listener is gone.)
        let down = format!("http://{}/v1", std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap());
        for (url, what) in [(&none, "has no models"), (&page, "no list of models"), (&missing, "error 404"), (&down, "isn't running")] {
            let (connected, note) = said("MTPLX", url);
            assert!(!connected && note.contains(url.as_str()) && note.contains(what), "{note}");
        }
        for url in [&missing, &down] {
            let (tx, _rx) = mpsc::channel();
            let e = local_turn(url, "q", &mut Vec::new(), &mut false, &Waker { tx, ctx: Default::default() }, &AtomicBool::new(false)).unwrap_err();
            assert!(e.contains(url.as_str()), "{e}");
        }
        // A saved address MarkCraft can't use says why.
        let def = AgentDef { url: "https://localhost:8000/v1".into(), ..default_agents().pop().unwrap() };
        let conn = connect(&def, PathBuf::new(), DocInfo { path: PathBuf::new() }, Default::default(), Default::default());
        assert!(matches!(conn.rx.recv().unwrap(), Ev::Status { connected: false, note } if note.contains("https")));
        conn.tx.send(Cmd::Prompt("x".into())).unwrap();
        assert!(matches!(conn.rx.recv().unwrap(), Ev::Error(e) if e.contains("https")));
    }
}

/// Testing aid (`--agent-test "<agent name>" "<message>"`): runs one turn
/// with an agent without the window, on a small sample document, accepting
/// everything, and prints what happens.
pub fn cli_test(name: &str, message: &str) -> i32 {
    let s = Settings::load();
    let Some(def) = s.agents.iter().find(|a| a.name.eq_ignore_ascii_case(name)).cloned() else {
        eprintln!("no agent called {name}");
        return 2;
    };
    let dir = std::env::temp_dir().join("markcraft-agent-test");
    let _ = std::fs::create_dir_all(&dir);
    let path = dir.join("Notes.md");
    let mut doc = "# Notes\n\nTeh quick brown fox jumpd over the lazy dog.\n".to_string();
    let _ = std::fs::write(&path, &doc);
    let conn = connect(&def, dir.clone(), DocInfo { path: path.clone() }, eframe::egui::Context::default(), Default::default());
    let prompt = format!("{message}\n\n---\nFrom MarkCraft: the open document is \"Notes.md\" at {}. To change it, edit that file.\nThe whole document:\n~~~~~markdown\n{doc}~~~~~\n", path.display());
    let mut sent = false;
    let started = std::time::Instant::now();
    loop {
        match conn.rx.recv_timeout(std::time::Duration::from_secs(240)) {
            Ok(Ev::Status { connected, note }) => {
                println!("[status] {note}");
                if connected && !sent {
                    sent = true;
                    let _ = conn.tx.send(Cmd::Prompt(prompt.clone()));
                } else if !connected && note.contains("n't") {
                    return 1;
                }
            }
            Ok(Ev::Models(m)) => println!("[models] {m:?}"),
            Ok(Ev::Text(t)) => print!("{t}"),
            Ok(Ev::Thought(_)) => {}
            Ok(Ev::Step { title, status, .. }) => println!("\n[step] {title} ({status})"),
            Ok(Ev::Plan(p)) => println!("\n[plan] {p:?}"),
            Ok(Ev::Ask { title, choices, reply, .. }) => {
                println!("\n[ask] {title} -> allow");
                let c = choices.iter().find(|c| c.kind.starts_with("allow")).map(|c| c.id.clone());
                let _ = reply.send(c);
            }
            Ok(Ev::ReadDoc { reply } | Ev::ReadPart { reply }) => {
                println!("\n[read document]");
                let _ = reply.send(doc.clone());
            }
            Ok(Ev::WriteDoc { text, reply, .. } | Ev::EditDoc { text, reply, .. }) => {
                println!("\n[write document]\n{text}");
                doc = text;
                let _ = reply.send(Ok(()));
            }
            Ok(Ev::Action { what, reply, .. }) => {
                println!("\n[action] {what}");
                let _ = reply.send(Ok("Done.".into()));
            }
            Ok(Ev::Done(r)) => {
                let disk = std::fs::read_to_string(&path).unwrap_or_default();
                println!("\n[done] {r} after {:?}\n[document now]\n{doc}\n[file on disk]\n{disk}", started.elapsed());
                return 0;
            }
            Ok(Ev::Error(e)) => {
                println!("\n[error] {e}");
                return 1;
            }
            Err(_) => {
                println!("\n[timed out]");
                return 1;
            }
        }
    }
}
