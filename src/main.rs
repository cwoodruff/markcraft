#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
#![allow(deprecated)]

mod edit;
mod export;
mod agent;
mod agent_panel;
mod default_app;
mod diagram;
mod docmodel;
mod docx_export;
mod files;
mod highlight;
mod live;
#[cfg(target_os = "macos")]
mod macos_open;
mod menu;
mod paste;
mod pdf_export;
mod print;
mod titlecase;

use eframe::egui;
use egui::{Align, Align2, Color32, CornerRadius, FontId, Id, Key, Modifiers, Pos2, Rect, Sense, Shape, Stroke, Vec2};
use live::{Deco, Palette};
use menu::Cmd;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};

const LIVE_ID: &str = "live-editor";
const SOURCE_ID: &str = "source-editor";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Mode {
    Live,
    Source,
    Split,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    Files,
    Outline,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Theme {
    /// Follows the Mac's Light / Dark appearance.
    System,
    Light,
    Paper,
    Dark,
}

fn hex(s: &str) -> Color32 {
    Color32::from_hex(s).unwrap_or(Color32::RED)
}

fn palette(t: Theme) -> Palette {
    match t {
        Theme::System | Theme::Light => Palette {
            bg: hex("#ffffff"),
            sidebar: hex("#f7f7f7"),
            text: hex("#333333"),
            heading: hex("#333333"),
            muted: hex("#777777"),
            faint: hex("#b5b5b5"),
            accent: hex("#4183c4"),
            code_bg: hex("#f3f4f4"),
            code_text: hex("#3a3a3a"),
            border: hex("#e3e3e3"),
            selection: hex("#b5d6fc"),
            selected: hex("#e9e9e9"),
            line: hex("#d3d3d3"),
            dark: false,
        },
        Theme::Paper => Palette {
            bg: hex("#f3f2ee"),
            sidebar: hex("#e9e7e0"),
            text: hex("#3b3a36"),
            heading: hex("#2b2a27"),
            muted: hex("#7d7a70"),
            faint: hex("#b9b5a8"),
            accent: hex("#9b5a2a"),
            code_bg: hex("#e6e3da"),
            code_text: hex("#4a463e"),
            border: hex("#dcd8cc"),
            selection: hex("#e8d9b5"),
            selected: hex("#dfdcd3"),
            line: hex("#cbc6b8"),
            dark: false,
        },
        Theme::Dark => Palette {
            bg: hex("#25272c"),
            sidebar: hex("#1e2024"),
            text: hex("#d3d5d8"),
            heading: hex("#eceef0"),
            muted: hex("#989ca3"),
            faint: hex("#5d6168"),
            accent: hex("#6fa8dc"),
            code_bg: hex("#30333a"),
            code_text: hex("#d8c8a4"),
            border: hex("#383b42"),
            selection: hex("#3d5a80"),
            selected: hex("#2c2f35"),
            line: hex("#4a4e56"),
            dark: true,
        },
    }
}

const WELCOME: &str = "# Welcome to MarkCraft

MarkCraft is a calm place to write in **Markdown**. What you type is *formatted as you go*, and the marks only show up on the line you're editing.

## Every view is editable

- **Formatted view**: type straight into the finished-looking page
- **Source Code Mode**: see and edit every character
- **Side-by-Side View**: edit either side, both stay in step
- **Focus** and **Typewriter** modes keep you in the flow

> Tip: use *File → Open Folder…* to browse a whole folder of notes in the sidebar.

### A short list of things to try

- [x] Write a heading with `#`
- [ ] Add a [link](https://example.com) or some `inline code`
- [ ] Tick this box by clicking it

```
fn hello() {
    println!(\"Hello from a code block\");
}
```

| Shortcut | Does |
| --- | --- |
| Cmd + / | Source Code Mode |
| Cmd + Shift + O | Open Folder |

---

Happy writing.
";

/// One open document (a tab).
#[derive(Clone, Default)]
struct Doc {
    text: String,
    saved_text: String,
    path: Option<PathBuf>,
    cursor: usize,
}

impl Doc {
    fn title(&self) -> String {
        self.path
            .as_ref()
            .and_then(|p| p.file_name())
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| "Untitled".into())
    }
    fn dirty(&self) -> bool {
        self.text != self.saved_text
    }
}

/// Settings kept between launches (last folder, theme, bars).
/// macOS: ~/Library/Application Support/MarkCraft, Windows: %APPDATA%\MarkCraft,
/// Linux: $XDG_CONFIG_HOME/markcraft (or ~/.config/markcraft).
fn state_path() -> Option<PathBuf> {
    let dir = if cfg!(target_os = "macos") {
        PathBuf::from(std::env::var_os("HOME")?).join("Library/Application Support/MarkCraft")
    } else if cfg!(target_os = "windows") {
        PathBuf::from(std::env::var_os("APPDATA")?).join("MarkCraft")
    } else {
        match std::env::var_os("XDG_CONFIG_HOME") {
            Some(x) if !x.is_empty() => PathBuf::from(x).join("markcraft"),
            _ => PathBuf::from(std::env::var_os("HOME")?).join(".config/markcraft"),
        }
    };
    Some(dir.join("state.txt"))
}

struct App {
    text: String,
    saved_text: String,
    path: Option<PathBuf>,
    mode: Mode,
    focus_mode: bool,
    typewriter: bool,
    sidebar: bool,
    toolbar: bool,
    tab: Tab,
    theme: Theme,
    applied_theme: Option<Theme>,
    /// Whether the Mac is in Dark appearance right now.
    system_dark: bool,
    size: f32,
    folder: Option<PathBuf>,
    tree: Option<files::Folder>,
    /// Open documents. The active one lives in `text`/`saved_text`/`path`;
    /// its slot here is refreshed when switching away.
    docs: Vec<Doc>,
    active: usize,
    /// Commands waiting to run (from the menu, buttons or shortcuts).
    cmds: Vec<Cmd>,
    cmd_rx: Receiver<Cmd>,
    #[allow(dead_code)]
    cmd_tx: Sender<Cmd>,
    /// Edit-menu actions turned into keyboard events for the focused editor.
    raw_events: Vec<egui::Event>,
    last_editor: Id,
    /// Scroll the editor so this character is visible.
    scroll_to: Option<(Id, usize, Align)>,
    /// Side-by-side view: where each pane (source, formatted) is scrolled,
    /// so scrolling one keeps the other on the same line.
    panes: [PaneScroll; 2],
    /// Mermaid diagrams, drawn in the background.
    diagrams: diagram::Diagrams,
    /// The AI agent panel on the right.
    agent: agent_panel::Panel,
    /// The link under the pointer when the editor's right-click menu opened.
    menu_link: Option<String>,
    /// The selection a right-click is keeping (egui drops it on any press).
    right_hold: Option<(Id, egui::text::CCursorRange)>,
    /// Frames the --screenshot picture waited for diagrams.
    shot_waits: u32,
    last_cursor: Option<(Id, usize)>,
    allow_close: bool,
    reset_editors: bool,
    restore_cursor: usize,
    /// Selection (editor, start, end) from the last frame the editor had focus.
    last_selection: Option<(Id, usize, usize)>,
    want_new_file: bool,
    idle_frames: u64,
    /// The sidebar lists only the folder itself (a file's folder), not subfolders.
    folder_flat: bool,
    /// Scroll the sidebar to the open file on the next frame.
    scroll_sidebar: bool,
    /// When the blocked sidebar folder was last tried again.
    blocked_retry: f64,
    /// Which title style Capitalize Title uses (index into titlecase::STYLES).
    title_style: u8,
    /// The window title and menu tick marks last sent, so they are only resent on change.
    shown_title: Option<String>,
    shown_ticks: Vec<bool>,
    /// Loaded pictures by file path (None when it could not be read).
    textures: std::collections::HashMap<String, Option<egui::TextureHandle>>,
    /// Which loaded picture each image source in the document uses.
    texture_for_src: std::collections::HashMap<String, String>,
    pending_cursor_carry: bool,
    status: Option<(String, f64)>,
    #[cfg(target_os = "macos")]
    native: Option<menu::native::NativeMenu>,
    shot: Option<PathBuf>,
    frames: u32,
    shot_slot: Arc<Mutex<Option<Arc<egui::ColorImage>>>>,
}

fn setup_fonts(ctx: &egui::Context) -> bool {
    use egui::{FontData, FontDefinitions, FontFamily};
    let mut defs = FontDefinitions::default();
    let fallbacks = defs.families.get(&FontFamily::Proportional).cloned().unwrap_or_default();
    let dir = "/System/Library/Fonts/Supplemental/";
    let read = |f: &str| std::fs::read(format!("{dir}{f}")).ok();
    let files = [
        ("body", read("Arial.ttf")),
        ("body-b", read("Arial Bold.ttf")),
        ("body-i", read("Arial Italic.ttf")),
        ("body-bi", read("Arial Bold Italic.ttf")),
    ];
    let ok = files.iter().all(|(_, d)| d.is_some());
    if ok {
        for (name, data) in files {
            defs.font_data.insert(name.into(), Arc::new(FontData::from_owned(data.unwrap())));
        }
        if let Some(p) = defs.families.get_mut(&FontFamily::Proportional) {
            p.insert(0, "body".into());
        }
    }
    for (fam, key) in [("bold", "body-b"), ("italic", "body-i"), ("bolditalic", "body-bi")] {
        let mut v = Vec::new();
        if ok {
            v.push(key.to_string());
        }
        v.extend(fallbacks.iter().cloned());
        defs.families.insert(FontFamily::Name(fam.into()), v);
    }
    ctx.set_fonts(defs);
    ok
}

impl App {
    fn new(cc: &eframe::CreationContext<'_>, file: Option<PathBuf>, shot: Option<PathBuf>) -> Self {
        let ctx = &cc.egui_ctx;
        let styled = setup_fonts(ctx);
        #[cfg(target_os = "macos")]
        macos_open::set_context(ctx.clone());
        live::STYLED_FONTS.store(styled, std::sync::atomic::Ordering::Relaxed);
        let (tx, rx) = channel();

        #[cfg(target_os = "macos")]
        let native = Some(menu::native::NativeMenu::install(ctx.clone(), tx.clone()));

        let mut app = App {
            text: String::new(),
            saved_text: String::new(),
            path: None,
            mode: Mode::Live,
            focus_mode: false,
            typewriter: false,
            sidebar: true,
            toolbar: true,
            tab: Tab::Files,
            theme: Theme::System,
            system_dark: cc.egui_ctx.system_theme() == Some(egui::Theme::Dark),
            applied_theme: None,
            size: 16.0,
            folder: None,
            tree: None,
            docs: vec![Doc::default()],
            active: 0,
            cmds: Vec::new(),
            cmd_rx: rx,
            cmd_tx: tx,
            raw_events: Vec::new(),
            last_editor: Id::new(LIVE_ID),
            scroll_to: None,
        panes: Default::default(),
        diagrams: Default::default(),
        agent: Default::default(),
        menu_link: None,
        right_hold: None,
        shot_waits: 0,
            last_cursor: None,
            allow_close: false,
            reset_editors: false,
            restore_cursor: 0,
            last_selection: None,
            want_new_file: false,
            idle_frames: 0,
            folder_flat: false,
            scroll_sidebar: false,
            blocked_retry: 0.0,
            title_style: 0,
            shown_title: None,
            shown_ticks: Vec::new(),
            textures: Default::default(),
            texture_for_src: Default::default(),
            pending_cursor_carry: false,
            status: None,
            #[cfg(target_os = "macos")]
            native,
            shot,
            frames: 0,
            shot_slot: Arc::new(Mutex::new(None)),
        };
        app.load_state();
        if let Some(f) = file {
            if f.is_dir() {
                app.set_folder(f);
            } else {
                app.load(&f);
            }
        }
        // Testing aids: start in another view or theme.
        match std::env::var("MW_MODE").as_deref() {
            Ok("source") => app.mode = Mode::Source,
            Ok("split") => app.mode = Mode::Split,
            _ => {}
        }
        match std::env::var("MW_THEME").as_deref() {
            Ok("dark") => app.theme = Theme::Dark,
            Ok("paper") => app.theme = Theme::Paper,
            Ok("light") => app.theme = Theme::Light,
            Ok("system") => app.theme = Theme::System,
            _ => {}
        }
        app
    }

    /// The theme in use: System resolves to Light or Dark like the Mac.
    fn effective_theme(&self) -> Theme {
        match self.theme {
            Theme::System if self.system_dark => Theme::Dark,
            Theme::System => Theme::Light,
            t => t,
        }
    }

    fn pal(&self) -> Palette {
        palette(self.effective_theme())
    }

    fn dirty(&self) -> bool {
        self.text != self.saved_text
    }

    fn title(&self) -> String {
        format!("{}{} — MarkCraft", self.doc_name(), if self.dirty() { " •" } else { "" })
    }

    fn doc_name(&self) -> String {
        let name = self.path.as_ref().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().to_string());
        name.unwrap_or_else(|| "Untitled".into())
    }

    // ------------------------------------------------------------ settings

    fn load_state(&mut self) {
        let Some(p) = state_path() else { return };
        // Settings saved before the app was renamed MarkCraft are picked up too.
        let old = p.parent().and_then(|d| d.parent()).map(|d| d.join("Markwrite/state.txt"));
        let Ok(s) = std::fs::read_to_string(&p).or_else(|e| old.map(std::fs::read_to_string).unwrap_or(Err(e))) else { return };
        for line in s.lines() {
            let Some((k, v)) = line.split_once('=') else { continue };
            match k {
                "folder_flat" => self.folder_flat = v == "1",
                "folder" => {
                    let dir = PathBuf::from(v);
                    if dir.is_dir() {
                        let flat = self.folder_flat;
                        self.set_folder(dir);
                        if flat {
                            self.folder_flat = true;
                            self.rescan();
                        }
                    }
                }
                "theme" => {
                    self.theme = match v {
                        "dark" => Theme::Dark,
                        "paper" => Theme::Paper,
                        "light" => Theme::Light,
                        _ => Theme::System,
                    }
                }
                "sidebar" => self.sidebar = v == "1",
                "toolbar" => self.toolbar = v == "1",
                "title_style" => self.title_style = v.parse().unwrap_or(0).min(titlecase::STYLES.len() as u8 - 1),
                "keep_caps" => titlecase::KEEP_CAPS.store(v != "0", std::sync::atomic::Ordering::Relaxed),
                _ => {}
            }
        }
    }

    fn save_state(&self) {
        if self.shot.is_some() {
            return;
        }
        let Some(p) = state_path() else { return };
        let theme = match self.theme {
            Theme::System => "system",
            Theme::Light => "light",
            Theme::Paper => "paper",
            Theme::Dark => "dark",
        };
        let mut s = format!(
            "theme={theme}\nsidebar={}\ntoolbar={}\ntitle_style={}\nkeep_caps={}\n",
            self.sidebar as u8,
            self.toolbar as u8,
            self.title_style,
            titlecase::KEEP_CAPS.load(std::sync::atomic::Ordering::Relaxed) as u8
        );
        if let Some(f) = &self.folder {
            s += &format!("folder_flat={}\nfolder={}\n", self.folder_flat as u8, f.display());
        }
        if let Some(dir) = p.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::write(p, s);
    }

    // ---------------------------------------------------------------- tabs

    /// Copies the active document back into its tab slot.
    fn stash(&mut self, ctx: &egui::Context) {
        let cursor = self.last_cursor.map(|c| c.1).unwrap_or(0);
        let _ = ctx;
        self.docs[self.active] =
            Doc { text: self.text.clone(), saved_text: self.saved_text.clone(), path: self.path.clone(), cursor };
    }

    fn activate(&mut self, i: usize) {
        let d = self.docs[i].clone();
        self.active = i;
        self.text = d.text;
        self.saved_text = d.saved_text;
        self.path = d.path;
        self.restore_cursor = d.cursor;
        self.reset_editors = true;
        self.last_selection = None;
    }

    fn switch_tab(&mut self, ctx: &egui::Context, i: usize) {
        if i == self.active || i >= self.docs.len() {
            return;
        }
        self.stash(ctx);
        self.activate(i);
    }

    fn new_tab(&mut self, ctx: &egui::Context, doc: Doc) {
        self.stash(ctx);
        self.docs.push(doc);
        let i = self.docs.len() - 1;
        self.activate(i);
    }

    fn close_tab(&mut self, ctx: &egui::Context, i: usize) {
        self.switch_tab(ctx, i);
        if !self.confirm_discard() {
            return;
        }
        self.docs.remove(self.active);
        if self.docs.is_empty() {
            self.docs.push(Doc::default());
        }
        let next = self.active.min(self.docs.len() - 1);
        self.activate(next);
    }

    /// How many open documents have unsaved changes.
    fn unsaved_count(&self) -> usize {
        (0..self.docs.len())
            .filter(|&i| if i == self.active { self.dirty() } else { self.docs[i].dirty() })
            .count()
    }

    /// Saves every open document with changes. Documents that have a file are
    /// written straight away; untitled ones ask where to save. Returns how many
    /// were saved and whether everything is saved now.
    fn save_all(&mut self, ctx: &egui::Context) -> (usize, bool) {
        let mut saved = 0;
        let mut errors: Vec<String> = Vec::new();
        // Tabs in the background that already have a file.
        for i in 0..self.docs.len() {
            if i == self.active || !self.docs[i].dirty() {
                continue;
            }
            if let Some(p) = self.docs[i].path.clone() {
                match std::fs::write(&p, &self.docs[i].text) {
                    Ok(()) => {
                        self.docs[i].saved_text = self.docs[i].text.clone();
                        saved += 1;
                    }
                    Err(e) => errors.push(format!("{}: {e}", p.display())),
                }
            }
        }
        // The tab in front.
        if self.dirty() {
            if let Some(p) = self.path.clone() {
                if self.save_to(p) {
                    saved += 1;
                }
            }
        }
        // Untitled documents: show each one and ask where it goes.
        let original = self.active;
        let untitled: Vec<usize> = (0..self.docs.len())
            .filter(|&i| {
                if i == self.active {
                    self.dirty() && self.path.is_none()
                } else {
                    self.docs[i].dirty() && self.docs[i].path.is_none()
                }
            })
            .collect();
        for i in untitled {
            self.switch_tab(ctx, i);
            if self.save_as() {
                saved += 1;
            } else {
                break; // Cancelled: stop asking.
            }
        }
        self.switch_tab(ctx, original);
        self.rescan();
        if !errors.is_empty() {
            let _ = rfd::MessageDialog::new()
                .set_level(rfd::MessageLevel::Error)
                .set_title("Some documents couldn't be saved")
                .set_description(errors.join("\n"))
                .show();
        }
        (saved, self.unsaved_count() == 0)
    }

    /// Title and edited-state of tab `i`.
    fn tab_info(&self, i: usize) -> (String, bool) {
        let label = self.tab_labels().get(i).cloned();
        if i == self.active {
            (label.unwrap_or_else(|| self.doc_name()), self.dirty())
        } else {
            (label.unwrap_or_else(|| self.docs[i].title()), self.docs[i].dirty())
        }
    }

    fn flash(&mut self, ctx: &egui::Context, msg: impl Into<String>) {
        self.status = Some((msg.into(), ctx.input(|i| i.time) + 3.0));
    }

    // ---------------------------------------------------------------- files

    /// Shows a folder (and its subfolders) in the sidebar: File > Open Folder.
    fn set_folder(&mut self, dir: PathBuf) {
        self.folder_flat = false;
        self.tree = Some(files::scan(&dir));
        self.folder = Some(dir);
        self.sidebar = true;
        self.tab = Tab::Files;
    }

    /// Reads the sidebar's folder again (after saving, creating or refreshing).
    fn rescan(&mut self) {
        if let Some(dir) = self.folder.clone() {
            self.tree = Some(if self.folder_flat { files::scan_flat(&dir) } else { files::scan(&dir) });
        }
    }

    /// After opening a file: if it isn't in the sidebar's list, show its own
    /// folder there instead, with the other Markdown files beside it.
    fn show_folder_of(&mut self, p: &Path) {
        let listed = self.tree.as_ref().is_some_and(|t| t.articles.iter().any(|a| a.path == p));
        if listed {
            return;
        }
        let Some(parent) = p.parent().filter(|d| !d.as_os_str().is_empty()) else { return };
        self.folder = Some(parent.to_path_buf());
        self.folder_flat = true;
        self.tree = Some(files::scan_flat(parent));
        self.sidebar = true;
        self.tab = Tab::Files;
        self.save_state();
    }

    fn load(&mut self, p: &Path) {
        match std::fs::read_to_string(p) {
            Ok(t) => {
                let t = t.replace("\r\n", "\n");
                self.text = t.clone();
                self.saved_text = t;
                self.path = Some(p.to_path_buf());
                self.show_folder_of(p);
                self.scroll_sidebar = true;
                self.reset_editors = true;
                self.last_selection = None;
            }
            Err(e) => {
                let _ = rfd::MessageDialog::new()
                    .set_level(rfd::MessageLevel::Error)
                    .set_title("Couldn't open the file")
                    .set_description(format!("{}\n\n{e}", p.display()))
                    .show();
            }
        }
    }

    fn save_to(&mut self, p: PathBuf) -> bool {
        match std::fs::write(&p, &self.text) {
            Ok(()) => {
                self.saved_text = self.text.clone();
                self.path = Some(p);
                if self.folder.is_some() {
                    self.rescan();
                }
                true
            }
            Err(e) => {
                let _ = rfd::MessageDialog::new()
                    .set_level(rfd::MessageLevel::Error)
                    .set_title("Couldn't save the file")
                    .set_description(format!("{}\n\n{e}", p.display()))
                    .show();
                false
            }
        }
    }

    fn save(&mut self) -> bool {
        match self.path.clone() {
            Some(p) => self.save_to(p),
            None => self.save_as(),
        }
    }

    fn save_as(&mut self) -> bool {
        let mut d = rfd::FileDialog::new().add_filter("Markdown", &["md", "markdown"]).set_file_name("Untitled.md");
        if let Some(dir) = self.path.as_ref().and_then(|p| p.parent()).or(self.folder.as_deref()) {
            d = d.set_directory(dir);
        }
        match d.save_file() {
            Some(p) => self.save_to(p),
            None => false,
        }
    }

    /// Asks to save unsaved changes. Returns false if the person cancelled.
    fn confirm_discard(&mut self) -> bool {
        if !self.dirty() {
            return true;
        }
        let name = self.path.as_ref().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().to_string());
        let r = rfd::MessageDialog::new()
            .set_title("Save changes?")
            .set_description(format!(
                "Do you want to save the changes you made to “{}”?",
                name.unwrap_or_else(|| "Untitled".into())
            ))
            .set_buttons(rfd::MessageButtons::YesNoCancelCustom("Save".into(), "Don't Save".into(), "Cancel".into()))
            .show();
        match r {
            rfd::MessageDialogResult::Yes => self.save(),
            rfd::MessageDialogResult::No => true,
            rfd::MessageDialogResult::Custom(s) if s == "Save" => self.save(),
            rfd::MessageDialogResult::Custom(s) if s == "Don't Save" => true,
            _ => false,
        }
    }

    /// Opens a file: switches to its tab if it's open already, reuses the
    /// current tab when it has no unsaved changes, otherwise opens a new tab.
    /// Opens a file (File ▸ Open, Finder, links): in its own tab, like Typora,
    /// which opens each document in a new window unless the front one is an
    /// empty, unchanged page (`-[DocumentController openDocumentWithContentsOfURL:
    /// display:completionHandler:]` at 0x1000846e0). Files are told apart by
    /// their full location, so same-named files from different folders each
    /// get a tab; a file that's already open is brought forward.
    fn open_file(&mut self, ctx: &egui::Context, p: &Path) {
        if self.focus_open_tab(ctx, p) {
            return;
        }
        let empty_page = self.path.is_none() && self.text.is_empty() && !self.dirty();
        if !empty_page {
            self.new_tab(ctx, Doc::default());
        }
        self.load(p);
    }

    /// Opens a file picked in the sidebar: in the current tab unless it has
    /// unsaved changes (Typora's file list switches the window's document).
    fn open_file_here(&mut self, ctx: &egui::Context, p: &Path) {
        if self.focus_open_tab(ctx, p) {
            return;
        }
        if self.dirty() {
            self.new_tab(ctx, Doc::default());
        }
        self.load(p);
    }

    /// Shows the tab that has `p` open, if one does (comparing full,
    /// resolved locations, never just names).
    fn focus_open_tab(&mut self, ctx: &egui::Context, p: &Path) -> bool {
        if self.path.as_deref().is_some_and(|q| same_file(q, p)) {
            return true;
        }
        if let Some(i) = (0..self.docs.len()).find(|&i| i != self.active && self.docs[i].path.as_deref().is_some_and(|q| same_file(q, p))) {
            self.switch_tab(ctx, i);
            return true;
        }
        false
    }

    /// Each tab's name; when two open files share a name, each also shows as
    /// much of its folder as tells them apart ("README.md — docs").
    fn tab_labels(&self) -> Vec<String> {
        let paths: Vec<Option<PathBuf>> =
            (0..self.docs.len()).map(|i| if i == self.active { self.path.clone() } else { self.docs[i].path.clone() }).collect();
        disambiguate(&paths)
    }

    // ------------------------------------------------------------- commands

    fn run(&mut self, ctx: &egui::Context, cmd: Cmd) {
        match cmd {
            Cmd::New => self.new_tab(ctx, Doc::default()),
            Cmd::NewFile => {
                // Ask where the new document goes, create it there and open it.
                let mut d = rfd::FileDialog::new()
                    .set_title("New Document")
                    .add_filter("Markdown", &["md", "markdown"])
                    .set_file_name("Untitled.md");
                let dir = self
                    .folder
                    .clone()
                    .or_else(|| self.path.as_ref().and_then(|p| p.parent().map(Path::to_path_buf)));
                if let Some(dir) = &dir {
                    d = d.set_directory(dir);
                }
                if let Some(mut p) = d.save_file() {
                    if p.extension().is_none() {
                        p.set_extension("md");
                    }
                    match std::fs::write(&p, "") {
                        Ok(()) => {
                            if let Some(folder) = self.folder.clone() {
                                if p.starts_with(&folder) {
                                    self.rescan();
                                }
                            }
                            // A fresh tab unless the current one is an empty, untitled page.
                            if !(self.path.is_none() && self.text.is_empty()) {
                                self.new_tab(ctx, Doc::default());
                            }
                            self.load(&p);
                            ctx.memory_mut(|m| m.request_focus(self.editor_ids()[0]));
                        }
                        Err(e) => {
                            let _ = rfd::MessageDialog::new()
                                .set_level(rfd::MessageLevel::Error)
                                .set_title("Couldn't create the document")
                                .set_description(format!("{}\n\n{e}", p.display()))
                                .show();
                        }
                    }
                }
            }
            Cmd::CloseTab => self.close_tab(ctx, self.active),
            Cmd::NextTab => self.switch_tab(ctx, (self.active + 1) % self.docs.len()),
            Cmd::PrevTab => self.switch_tab(ctx, (self.active + self.docs.len() - 1) % self.docs.len()),
            Cmd::Welcome => {
                let doc = Doc { text: WELCOME.into(), saved_text: WELCOME.into(), path: None, cursor: 0 };
                if self.docs.len() == 1 && self.text.is_empty() && self.path.is_none() {
                    self.docs[0] = doc;
                    self.activate(0);
                } else {
                    self.new_tab(ctx, doc);
                }
            }
            Cmd::Open => {
                let mut d = rfd::FileDialog::new()
                    .add_filter("Markdown", &["md", "markdown", "mdown", "mkd", "txt"])
                    .add_filter("All files", &["*"]);
                if let Some(dir) = self.folder.as_deref() {
                    d = d.set_directory(dir);
                }
                if let Some(p) = d.pick_file() {
                    self.open_file(ctx, &p);
                }
            }
            Cmd::OpenFolder => {
                let mut d = rfd::FileDialog::new().set_title("Open Folder");
                if let Some(dir) = self.folder.as_deref() {
                    d = d.set_directory(dir);
                }
                if let Some(dir) = d.pick_folder() {
                    self.set_folder(dir);
                }
            }
            Cmd::CloseFolder => {
                self.folder = None;
                self.tree = None;
            }
            Cmd::Save => {
                if self.save() {
                    self.flash(ctx, "Saved");
                }
            }
            Cmd::SaveAs => {
                if self.save_as() {
                    self.flash(ctx, "Saved");
                }
            }
            Cmd::About => {
                let _ = rfd::MessageDialog::new()
                    .set_level(rfd::MessageLevel::Info)
                    .set_title("About MarkCraft")
                    .set_description(format!(
                        "MarkCraft {}\n\nA calm Markdown editor that formats as you write.\n\n© 2026 MarkCraft",
                        env!("CARGO_PKG_VERSION")
                    ))
                    .show();
            }
            Cmd::MakeDefault => {
                let (level, title, text) = match default_app::make_default() {
                    Ok(msg) => (rfd::MessageLevel::Info, "MarkCraft and Markdown files", msg),
                    Err(e) => (rfd::MessageLevel::Warning, "Couldn't make MarkCraft the default", e),
                };
                let _ = rfd::MessageDialog::new().set_level(level).set_title(title).set_description(text).show();
            }
            Cmd::SaveAll => {
                let (saved, _) = self.save_all(ctx);
                let msg = match saved {
                    0 => "Nothing to save".to_string(),
                    1 => "Saved 1 document".to_string(),
                    n => format!("Saved {n} documents"),
                };
                self.flash(ctx, msg);
            }
            Cmd::CopyAsMarkdown | Cmd::CopyAsHtml | Cmd::CopyAsPlain => {
                let md = self.selected_text(ctx);
                if md.is_empty() {
                    return;
                }
                let out = match cmd {
                    Cmd::CopyAsHtml => export::to_html_fragment(&md),
                    Cmd::CopyAsPlain => export::to_plain_text(&md),
                    _ => md,
                };
                match arboard::Clipboard::new().and_then(|mut c| c.set_text(out)) {
                    Ok(()) => self.flash(ctx, match cmd {
                        Cmd::CopyAsHtml => "Copied as HTML",
                        Cmd::CopyAsPlain => "Copied as plain text",
                        _ => "Copied as Markdown",
                    }),
                    Err(e) => self.flash(ctx, format!("Couldn't copy: {e}")),
                }
            }
            Cmd::OpenLink => {
                if let Some(url) = self.menu_link.clone() {
                    self.follow_link(ctx, &url);
                }
            }
            Cmd::CopyLink => {
                if let Some(url) = self.menu_link.clone() {
                    if arboard::Clipboard::new().and_then(|mut c| c.set_text(url)).is_ok() {
                        self.flash(ctx, "Link address copied");
                    }
                }
            }
            Cmd::SearchWeb => {
                let q: String = self.selected_text(ctx).split_whitespace().collect::<Vec<_>>().join(" ");
                if !q.is_empty() {
                    let url = format!("https://www.google.com/search?q={}", url_encode(&q.chars().take(300).collect::<String>()));
                    self.follow_link(ctx, &url);
                }
            }
            Cmd::AskAssistant(k) => self.agent_ask(ctx, k as usize),
            Cmd::Print => {
                // The system print dialog (pages laid out as for PDF export, always light).
                let stem = self.path.as_ref().and_then(|p| p.file_stem()).map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "Untitled".into());
                let base = self.path.as_ref().and_then(|p| p.parent()).map(Path::to_path_buf);
                match print::print(&self.text, &stem, base.as_deref()) {
                    Ok(Some(note)) => self.flash(ctx, note),
                    Ok(None) => {}
                    Err(e) => self.flash(ctx, format!("Printing failed: {e}")),
                }
            }
            Cmd::ExportPdf | Cmd::ExportDocx => {
                let pdf = cmd == Cmd::ExportPdf;
                let stem = self
                    .path
                    .as_ref()
                    .and_then(|p| p.file_stem())
                    .map(|s| s.to_string_lossy().to_string())
                    .unwrap_or_else(|| "Untitled".into());
                let (kind, ext) = if pdf { ("PDF", "pdf") } else { ("Word document", "docx") };
                let mut d = rfd::FileDialog::new().add_filter(kind, &[ext]).set_file_name(format!("{stem}.{ext}"));
                if let Some(dir) = self.path.as_ref().and_then(|p| p.parent()) {
                    d = d.set_directory(dir);
                }
                if let Some(p) = d.save_file() {
                    let base = self.path.as_ref().and_then(|p| p.parent().map(Path::to_path_buf)).or_else(|| self.folder.clone());
                    let r = if pdf {
                        pdf_export::write(&self.text, &stem, base.as_deref(), &p)
                    } else {
                        docx_export::write(&self.text, &stem, base.as_deref(), &p)
                    };
                    match r {
                        Ok(()) => self.flash(ctx, if pdf { "Exported as PDF" } else { "Exported as Word" }),
                        Err(e) => {
                            let _ = rfd::MessageDialog::new()
                                .set_level(rfd::MessageLevel::Error)
                                .set_title("Export failed")
                                .set_description(e)
                                .show();
                        }
                    }
                }
            }
            Cmd::ExportHtml => {
                let stem = self
                    .path
                    .as_ref()
                    .and_then(|p| p.file_stem())
                    .map(|s| s.to_string_lossy().to_string())
                    .unwrap_or_else(|| "Untitled".into());
                if let Some(p) =
                    rfd::FileDialog::new().add_filter("HTML", &["html"]).set_file_name(format!("{stem}.html")).save_file()
                {
                    let html = export::to_html(&self.text, &stem);
                    match std::fs::write(&p, html) {
                        Ok(()) => self.flash(ctx, "Exported as HTML"),
                        Err(e) => self.flash(ctx, format!("Export failed: {e}")),
                    }
                }
            }
            Cmd::Undo | Cmd::Redo | Cmd::SelectAll => {
                let key = if cmd == Cmd::SelectAll { Key::A } else { Key::Z };
                let mut m = Modifiers::COMMAND;
                if cfg!(target_os = "macos") {
                    m.mac_cmd = true;
                }
                if cmd == Cmd::Redo {
                    m.shift = true;
                }
                self.focus_editor(ctx);
                self.raw_events.push(egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: m });
                ctx.request_repaint();
            }
            Cmd::Cut | Cmd::Copy => {
                self.focus_editor(ctx);
                self.raw_events.push(if cmd == Cmd::Cut { egui::Event::Cut } else { egui::Event::Copy });
                ctx.request_repaint();
            }
            Cmd::Paste | Cmd::PastePlain | Cmd::PasteFormatted => {
                // Paste keeps formatting (copied Markdown, or web / Word / rich text
                // turned into Markdown); Paste and Match Style takes plain text.
                let got = match cmd {
                    Cmd::Paste => paste::from_clipboard(),
                    Cmd::PasteFormatted => paste::formatted_from_clipboard(),
                    _ => paste::plain_from_clipboard(),
                };
                if let Some(t) = got {
                    self.focus_editor(ctx);
                    self.raw_events.push(egui::Event::Paste(t));
                    ctx.request_repaint();
                }
            }
            Cmd::ModeLive => self.set_mode(Mode::Live),
            Cmd::ModeSource => self.set_mode(if self.mode == Mode::Source { Mode::Live } else { Mode::Source }),
            Cmd::ModeSplit => self.set_mode(if self.mode == Mode::Split { Mode::Live } else { Mode::Split }),
            Cmd::ToggleFocus => self.focus_mode = !self.focus_mode,
            Cmd::ToggleTypewriter => self.typewriter = !self.typewriter,
            Cmd::ToggleSidebar => self.sidebar = !self.sidebar,
            Cmd::ToggleAgent => self.toggle_agent_panel(),
            Cmd::ToggleToolbar => self.toolbar = !self.toolbar,
            Cmd::ShowFiles => {
                self.sidebar = true;
                self.tab = Tab::Files;
            }
            Cmd::ShowOutline => {
                self.sidebar = true;
                self.tab = Tab::Outline;
            }
            Cmd::ZoomIn => self.size = (self.size + 1.0).min(32.0),
            Cmd::ZoomOut => self.size = (self.size - 1.0).max(10.0),
            Cmd::ZoomReset => self.size = 16.0,
            Cmd::ThemeSystem => self.theme = Theme::System,
            Cmd::ThemeLight => self.theme = Theme::Light,
            Cmd::ThemePaper => self.theme = Theme::Paper,
            Cmd::ThemeDark => self.theme = Theme::Dark,
            Cmd::CapTitle => self.apply_edit(ctx, Cmd::CapTitleAs(self.title_style)),
            Cmd::ToggleKeepCaps => {
                let on = titlecase::KEEP_CAPS.load(std::sync::atomic::Ordering::Relaxed);
                titlecase::KEEP_CAPS.store(!on, std::sync::atomic::Ordering::Relaxed);
                self.save_state();
            }
            Cmd::CapTitleAs(i) => {
                self.title_style = i;
                self.save_state();
                self.apply_edit(ctx, cmd);
            }
            // Everything else changes the text around the cursor.
            _ => self.apply_edit(ctx, cmd),
        }
        if matches!(cmd, Cmd::OpenFolder | Cmd::CloseFolder | Cmd::ThemeSystem | Cmd::ThemeLight | Cmd::ThemePaper | Cmd::ThemeDark | Cmd::ToggleSidebar | Cmd::ToggleToolbar) {
            self.save_state();
        }
    }

    fn set_mode(&mut self, m: Mode) {
        // Keep the cursor where it was when switching views.
        self.mode = m;
        self.pending_cursor_carry = true;
    }

    fn editor_ids(&self) -> Vec<Id> {
        match self.mode {
            Mode::Live => vec![Id::new(LIVE_ID)],
            Mode::Source => vec![Id::new(SOURCE_ID)],
            Mode::Split => vec![Id::new(SOURCE_ID), Id::new(LIVE_ID)],
        }
    }

    /// The editor that commands act on: the focused one, or the last one used.
    fn target_editor(&self, ctx: &egui::Context) -> Id {
        let ids = self.editor_ids();
        if let Some(f) = ctx.memory(|m| m.focused()) {
            if ids.contains(&f) {
                return f;
            }
        }
        if ids.contains(&self.last_editor) { self.last_editor } else { ids[0] }
    }

    fn focus_editor(&mut self, ctx: &egui::Context) {
        let id = self.target_editor(ctx);
        // Put back the selection the editor had before it lost focus.
        if !ctx.memory(|m| m.has_focus(id)) {
            if let Some((sid, a, b)) = self.last_selection.filter(|s| s.0 == id) {
                let n = self.text.chars().count();
                let mut st = egui::text_edit::TextEditState::load(ctx, id).unwrap_or_default();
                let r = egui::text::CCursorRange::two(egui::text::CCursor::new(a.min(n)), egui::text::CCursor::new(b.min(n)));
                st.cursor.set_char_range(Some(r));
                st.store(ctx, sid);
            }
        }
        ctx.memory_mut(|m| m.request_focus(id));
    }

    /// The text selected in the editor commands act on (empty when none).
    fn selected_text(&self, ctx: &egui::Context) -> String {
        let id = self.target_editor(ctx);
        let n = self.text.chars().count();
        let focused = ctx.memory(|m| m.has_focus(id));
        let state = egui::text_edit::TextEditState::load(ctx, id);
        let (a, b) = match (focused, state.and_then(|s| s.cursor.char_range()), self.last_selection) {
            (false, _, Some((sid, a, b))) if sid == id => (a.min(n), b.min(n)),
            (_, Some(r), _) => {
                let (p, s) = (r.primary.index.0.min(n), r.secondary.index.0.min(n));
                (p.min(s), p.max(s))
            }
            _ => (n, n),
        };
        self.text.chars().skip(a).take(b - a).collect()
    }

    fn apply_edit(&mut self, ctx: &egui::Context, cmd: Cmd) {
        let id = self.target_editor(ctx);
        let mut state = egui::text_edit::TextEditState::load(ctx, id).unwrap_or_default();
        let n = self.text.chars().count();
        let focused = ctx.memory(|m| m.has_focus(id));
        let (a, b) = match (focused, state.cursor.char_range(), self.last_selection) {
            // The editor lost focus (e.g. a click on the formatting bar), which
            // shrinks its selection: use the selection it had while focused.
            (false, _, Some((sid, a, b))) if sid == id => (a.min(n), b.min(n)),
            (_, Some(r), _) => {
                let (p, s) = (r.primary.index.0.min(n), r.secondary.index.0.min(n));
                (p.min(s), p.max(s))
            }
            _ => (n, n),
        };
        if let Some((sel_a, sel_b)) = edit::apply(&mut self.text, cmd, a, b) {
            let range = egui::text::CCursorRange::two(egui::text::CCursor::new(sel_a), egui::text::CCursor::new(sel_b));
            state.cursor.set_char_range(Some(range));
            state.store(ctx, id);
            ctx.memory_mut(|m| m.request_focus(id));
            self.last_selection = Some((id, sel_a.min(sel_b), sel_a.max(sel_b)));
        }
    }

    /// Pressing Enter in a list item starts the next item (or ends the list).
    fn handle_enter(&mut self, ctx: &egui::Context, id: Id) {
        if !ctx.memory(|m| m.has_focus(id)) {
            return;
        }
        let Some(mut state) = egui::text_edit::TextEditState::load(ctx, id) else { return };
        let Some(r) = state.cursor.char_range() else { return };
        if r.primary.index != r.secondary.index {
            return;
        }
        let pressed = ctx.input(|i| {
            i.events.iter().any(|e| {
                matches!(e, egui::Event::Key { key: Key::Enter, pressed: true, modifiers, .. } if modifiers.is_none())
            })
        });
        if !pressed {
            return;
        }
        if let Some(c) = edit::list_enter(&mut self.text, r.primary.index.0) {
            ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Enter));
            state.cursor.set_char_range(Some(egui::text::CCursorRange::one(egui::text::CCursor::new(c))));
            state.store(ctx, id);
        }
    }

    fn is_on(&self, cmd: Cmd) -> bool {
        match cmd {
            Cmd::ModeLive => self.mode == Mode::Live,
            Cmd::ModeSource => self.mode == Mode::Source,
            Cmd::ModeSplit => self.mode == Mode::Split,
            Cmd::ToggleFocus => self.focus_mode,
            Cmd::ToggleTypewriter => self.typewriter,
            Cmd::ToggleSidebar => self.sidebar,
            Cmd::ToggleAgent => self.agent.settings.open,
            Cmd::ToggleToolbar => self.toolbar,
            Cmd::ThemeSystem => self.theme == Theme::System,
            Cmd::ThemeLight => self.theme == Theme::Light,
            Cmd::ThemePaper => self.theme == Theme::Paper,
            Cmd::ThemeDark => self.theme == Theme::Dark,
            Cmd::CapTitleAs(i) => self.title_style == i,
            Cmd::ToggleKeepCaps => titlecase::KEEP_CAPS.load(std::sync::atomic::Ordering::Relaxed),
            _ => false,
        }
    }

    fn apply_theme(&mut self, ctx: &egui::Context) {
        // Follow the Mac's appearance as it changes (System theme).
        self.system_dark = ctx.input(|i| i.raw.system_theme) == Some(egui::Theme::Dark);
        let want = self.effective_theme();
        if self.applied_theme == Some(want) {
            return;
        }
        self.applied_theme = Some(want);
        let p = self.pal();
        let mut v = if p.dark { egui::Visuals::dark() } else { egui::Visuals::light() };
        v.panel_fill = p.bg;
        v.window_fill = p.bg;
        v.extreme_bg_color = p.bg;
        v.override_text_color = Some(p.text);
        v.selection.bg_fill = p.selection;
        v.selection.stroke = Stroke::new(1.0, p.text);
        v.hyperlink_color = p.accent;
        v.text_cursor.stroke = Stroke::new(2.0, p.accent);
        v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, p.border);
        v.widgets.inactive.weak_bg_fill = Color32::TRANSPARENT;
        v.widgets.inactive.bg_fill = Color32::TRANSPARENT;
        v.widgets.hovered.weak_bg_fill = p.border;
        v.widgets.active.weak_bg_fill = p.border;
        ctx.set_visuals_of(egui::Theme::Light, v.clone());
        ctx.set_visuals_of(egui::Theme::Dark, v);
        ctx.set_theme(if p.dark { egui::Theme::Dark } else { egui::Theme::Light });
    }

    // ------------------------------------------------------------- drawing

    fn sidebar_ui(&mut self, ui: &mut egui::Ui) {
        let p = self.pal();
        // Section title, centred: the folder's name, or OUTLINE.
        let header = match self.tab {
            Tab::Outline => "OUTLINE".to_string(),
            Tab::Files => self.tree.as_ref().map(|t| t.name.to_uppercase()).unwrap_or_else(|| "FILES".into()),
        };
        let w = ui.available_width();
        let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, 40.0), Sense::click());
        ui.painter().text(rect.center(), Align2::CENTER_CENTER, header, FontId::proportional(13.0), p.text);
        let mut cmd = None;
        resp.on_hover_text("Right-click for folder options").context_menu(|ui| {
            for (label, c) in [
                ("Open Folder…", Cmd::OpenFolder),
                ("Files", Cmd::ShowFiles),
                ("Outline", Cmd::ShowOutline),
                ("Close Folder", Cmd::CloseFolder),
            ] {
                if ui.button(label).clicked() {
                    cmd = Some(c);
                    ui.close();
                }
            }
            if ui.button("New File in Folder").clicked() {
                cmd = Some(Cmd::New);
                self.want_new_file = true;
                ui.close();
            }
            if ui.button("Refresh").clicked() {
                self.rescan();
                ui.close();
            }
        });
        if let Some(c) = cmd {
            if self.want_new_file {
                self.want_new_file = false;
                self.new_file_in_folder(ui.ctx());
            } else {
                self.cmds.push(c);
            }
        }
        match self.tab {
            Tab::Files => self.files_ui(ui),
            Tab::Outline => self.outline_ui(ui),
        }
    }

    fn files_ui(&mut self, ui: &mut egui::Ui) {
        let p = self.pal();
        let Some(folder) = self.tree.clone() else {
            ui.add_space(40.0);
            ui.vertical_centered(|ui| {
                ui.label(egui::RichText::new("No folder open").size(13.0).color(p.muted));
                ui.add_space(10.0);
                if ui.button(egui::RichText::new("Open Folder…").size(13.0)).clicked() {
                    self.cmds.push(Cmd::OpenFolder);
                }
                ui.add_space(6.0);
                ui.label(egui::RichText::new("File › Open Folder…  ⇧⌘O").size(11.5).color(p.faint));
            });
            return;
        };
        let r = ui.available_rect_before_wrap();
        ui.painter().hline(r.x_range(), r.top(), Stroke::new(1.0, p.border));
        let mut folder = folder;
        if folder.blocked {
            // Try again every couple of seconds: permission may be granted in System Settings.
            let now = ui.input(|i| i.time);
            if now - self.blocked_retry > 2.0 {
                self.blocked_retry = now;
                self.rescan();
            }
            ui.ctx().request_repaint_after(std::time::Duration::from_secs(2));
            // macOS lets an app read a file it was asked to open, but listing
            // the rest of a protected folder (OneDrive, iCloud Drive,
            // Documents, Desktop…) needs your permission first.
            ui.add_space(16.0);
            egui::Frame::new()
                .fill(p.bg)
                .stroke(Stroke::new(1.0, p.border))
                .corner_radius(CornerRadius::same(6))
                .inner_margin(egui::Margin::same(12))
                .outer_margin(egui::Margin::symmetric(12, 0))
                .show(ui, |ui| {
                    ui.label(egui::RichText::new("MarkCraft needs your permission to show the other files in this folder.").size(13.0).color(p.text));
                    ui.add_space(6.0);
                    ui.label(
                        egui::RichText::new("Click Allow Access, then click Open in the window that appears.")
                            .size(12.0)
                            .color(p.muted),
                    );
                    ui.add_space(10.0);
                    let allow = egui::Button::new(egui::RichText::new("Allow Access…").size(13.0).color(Color32::WHITE))
                        .fill(p.accent)
                        .corner_radius(CornerRadius::same(5))
                        .min_size(Vec2::new(120.0, 26.0));
                    if ui.add(allow).clicked() {
                        self.allow_folder_access();
                    }
                    #[cfg(target_os = "macos")]
                    {
                        ui.add_space(8.0);
                        let link = egui::RichText::new("Allow it for good in System Settings…").size(11.5).color(p.accent);
                        if ui.add(egui::Button::new(link).frame(false)).on_hover_text("Privacy & Security → Files & Folders → MarkCraft").clicked() {
                            let _ = std::process::Command::new("open")
                                .arg("x-apple.systempreferences:com.apple.preference.security?Privacy_FilesAndFolders")
                                .spawn();
                        }
                    }
                });
            ui.add_space(12.0);
            // The open file itself is readable: list it so the sidebar isn't empty.
            if let Some(cur) = self.path.clone() {
                if self.folder.as_deref() == cur.parent() && folder.articles.is_empty() {
                    folder.articles.extend(files::article_for(&cur));
                }
            }
        }
        if folder.articles.is_empty() {
            ui.add_space(30.0);
            ui.vertical_centered(|ui| ui.label(egui::RichText::new("No Markdown files here").size(13.0).color(p.muted)));
            return;
        }
        let mut clicked = None;
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            clicked = files::articles_ui(ui, &folder, self.path.as_deref(), &p, std::mem::take(&mut self.scroll_sidebar));
        });
        if let Some(f) = clicked {
            self.open_file_here(ui.ctx(), &f);
        }
    }

    /// Asks the person to pick the sidebar's folder in the system's folder
    /// window: choosing it there is how macOS gives an app access to a
    /// protected folder (OneDrive, iCloud Drive, Documents…).
    fn allow_folder_access(&mut self) {
        let Some(dir) = self.folder.clone() else { return };
        let picked = rfd::FileDialog::new()
            .set_title("Allow MarkCraft to show this folder")
            .set_directory(&dir)
            .pick_folder();
        if let Some(chosen) = picked {
            if chosen != dir {
                self.folder = Some(chosen);
            }
            self.rescan();
            self.save_state();
        }
    }

    fn new_file_in_folder(&mut self, ctx: &egui::Context) {
        let Some(dir) = self.folder.clone() else { return };
        let mut n = 1;
        let mut path = dir.join("Untitled.md");
        while path.exists() {
            n += 1;
            path = dir.join(format!("Untitled {n}.md"));
        }
        if std::fs::write(&path, "").is_ok() {
            self.rescan();
            self.open_file_here(ctx, &path);
        }
    }

    fn outline_ui(&mut self, ui: &mut egui::Ui) {
        let p = self.pal();
        let r = ui.available_rect_before_wrap();
        ui.painter().hline(r.x_range(), r.top(), Stroke::new(1.0, p.border));
        ui.add_space(8.0);
        let heads = edit::headings(&self.text);
        if heads.is_empty() {
            ui.add_space(30.0);
            ui.vertical_centered(|ui| ui.label(egui::RichText::new("No headings yet").size(13.0).color(p.muted)));
            return;
        }
        let min = heads.iter().map(|h| h.0).min().unwrap_or(1);
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            for (level, title, at) in heads {
                ui.horizontal(|ui| {
                    ui.add_space(18.0 + (level - min) as f32 * 14.0);
                    let t = egui::RichText::new(title).size(13.5).color(if level == min { p.heading } else { p.text });
                    if ui.add(egui::Button::new(t).frame(false)).clicked() {
                        let id = self.target_editor(ui.ctx());
                        let mut st = egui::text_edit::TextEditState::load(ui.ctx(), id).unwrap_or_default();
                        st.cursor.set_char_range(Some(egui::text::CCursorRange::one(egui::text::CCursor::new(at))));
                        st.store(ui.ctx(), id);
                        ui.ctx().memory_mut(|m| m.request_focus(id));
                        self.scroll_to = Some((id, at, Align::TOP));
                    }
                });
            }
        });
    }

    /// The block style (0 = paragraph, 1-6 = heading) of the line the cursor is on.
    fn current_block(&self, ctx: &egui::Context) -> usize {
        let id = self.target_editor(ctx);
        let at = egui::text_edit::TextEditState::load(ctx, id)
            .and_then(|s| s.cursor.char_range())
            .map(|r| r.primary.index.0)
            .or(self.last_cursor.map(|c| c.1));
        let Some(at) = at else { return 0 };
        let bi = edit::char_to_byte(&self.text, at);
        let ls = self.text[..bi].rfind('\n').map(|i| i + 1).unwrap_or(0);
        let le = self.text[bi..].find('\n').map(|i| bi + i).unwrap_or(self.text.len());
        live::heading_level(&self.text[ls..le]).unwrap_or(0)
    }

    /// Top bar: window buttons' space, the document's name, word count and
    /// the outline / sidebar switches. Dragging it moves the window.
    fn title_bar(&mut self, ui: &mut egui::Ui) {
        let p = self.pal();
        let ctx = ui.ctx().clone();
        let full = ui.max_rect();
        let drag = ui.interact(full, Id::new("titlebar-drag"), Sense::click_and_drag());
        if drag.drag_started() {
            ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag);
        }
        if drag.double_clicked() {
            let max = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
            ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(!max));
        }
        let left = full.left() + if cfg!(target_os = "macos") { 80.0 } else { 10.0 };
        let cy = full.center().y;
        // Little page icon, then the name in bold.
        let page = Rect::from_center_size(Pos2::new(left + 6.0, cy), Vec2::new(10.0, 13.0));
        ui.painter().rect_stroke(page, CornerRadius::same(1), Stroke::new(1.0, p.muted), egui::StrokeKind::Inside);
        ui.painter().hline(page.left() + 2.5..=page.right() - 2.5, page.center().y - 1.5, Stroke::new(1.0, p.faint));
        ui.painter().hline(page.left() + 2.5..=page.right() - 2.5, page.center().y + 1.5, Stroke::new(1.0, p.faint));
        let name_r = ui.painter().text(
            Pos2::new(left + 18.0, cy),
            Align2::LEFT_CENTER,
            self.tab_labels().get(self.active).cloned().unwrap_or_else(|| self.doc_name()),
            FontId::new(13.0, egui::FontFamily::Name("bold".into())),
            p.heading,
        );
        if self.dirty() {
            ui.painter().text(Pos2::new(name_r.right() + 6.0, cy), Align2::LEFT_CENTER, "— Edited", FontId::proportional(12.0), p.muted);
        }

        // Right side, laid out from the right edge.
        let mut x = full.right() - 12.0;
        let icon = |ui: &mut egui::Ui, x: f32, tip: &str| {
            let r = Rect::from_center_size(Pos2::new(x - 9.0, cy), Vec2::new(18.0, 18.0));
            let resp = ui.interact(r, Id::new(("title-icon", tip)), Sense::click()).on_hover_text(tip);
            if resp.hovered() {
                ui.painter().rect_filled(r.expand(2.0), CornerRadius::same(3), p.selected);
            }
            (r, resp)
        };
        // Assistant switch: a window with its right pane filled in.
        let (r, resp) = icon(ui, x, "Show / hide assistant (⌘J)");
        let b = Rect::from_center_size(r.center(), Vec2::new(12.0, 11.0));
        let c = if self.agent.settings.open { p.accent } else { p.text };
        ui.painter().rect_stroke(b, CornerRadius::same(1), Stroke::new(1.2, c), egui::StrokeKind::Inside);
        ui.painter().rect_filled(Rect::from_min_max(Pos2::new(b.right() - 4.5, b.top()), b.max), CornerRadius::ZERO, c);
        if resp.clicked() {
            self.cmds.push(Cmd::ToggleAgent);
        }
        x -= 24.0;
        // Sidebar switch: a window with its left pane filled in.
        let (r, resp) = icon(ui, x, "Show / hide sidebar (⇧⌘L)");
        let b = Rect::from_center_size(r.center(), Vec2::new(12.0, 11.0));
        ui.painter().rect_stroke(b, CornerRadius::same(1), Stroke::new(1.2, p.text), egui::StrokeKind::Inside);
        ui.painter().rect_filled(Rect::from_min_max(b.min, Pos2::new(b.left() + 4.5, b.bottom())), CornerRadius::ZERO, p.text);
        if resp.clicked() {
            self.cmds.push(Cmd::ToggleSidebar);
        }
        x -= 24.0;
        // Outline switch: a little bulleted list.
        let (r, resp) = icon(ui, x, "Outline (⇧⌘1)");
        let on = self.sidebar && self.tab == Tab::Outline;
        let c = if on { p.accent } else { p.text };
        for k in 0..3 {
            let y = r.center().y - 4.0 + k as f32 * 4.0;
            ui.painter().circle_filled(Pos2::new(r.left() + 4.0, y), 1.1, c);
            ui.painter().hline(r.left() + 7.0..=r.right() - 3.0, y, Stroke::new(1.2, c));
        }
        if resp.clicked() {
            if on {
                self.tab = Tab::Files;
            } else {
                self.cmds.push(Cmd::ShowOutline);
            }
        }
        x -= 30.0;
        // Word count, with more counts on click.
        let words = self.text.split_whitespace().filter(|w| w.chars().any(|c| c.is_alphanumeric())).count();
        let label = format!("{words} Words ⇕");
        let font = FontId::proportional(12.0);
        let w = ctx.fonts_mut(|f| label.chars().map(|c| f.glyph_width(&font, c)).sum::<f32>());
        let r = Rect::from_min_max(Pos2::new(x - w - 4.0, cy - 10.0), Pos2::new(x + 2.0, cy + 10.0));
        let resp = ui.interact(r, Id::new("word-count"), Sense::click());
        ui.painter().text(Pos2::new(x, cy), Align2::RIGHT_CENTER, &label, font, if resp.hovered() { p.text } else { p.muted });
        let chars = self.text.chars().count();
        let lines = self.text.lines().count();
        let minutes = (words as f32 / 230.0).ceil() as usize;
        egui::Popup::menu(&resp).show(|ui| {
            ui.set_min_width(170.0);
            for line in [
                format!("{words} Words"),
                format!("{chars} Characters"),
                format!("{lines} Lines"),
                format!("{} min read", minutes.max(1)),
            ] {
                ui.label(egui::RichText::new(line).size(13.0));
            }
        });
        x = r.left() - 14.0;
        let now = ctx.input(|i| i.time);
        if let Some((msg, until)) = &self.status {
            if now < *until {
                ui.painter().text(Pos2::new(x, cy), Align2::RIGHT_CENTER, msg, FontId::proportional(12.0), p.accent);
                ctx.request_repaint_after(std::time::Duration::from_millis(250));
            }
        }
    }

    /// The rounded strip of open documents with a "+" for a new tab.
    fn tab_strip(&mut self, ui: &mut egui::Ui) {
        let p = self.pal();
        let full = ui.max_rect();
        let pill = Rect::from_min_max(Pos2::new(full.left() + 8.0, full.top() + 2.0), Pos2::new(full.right() - 42.0, full.top() + 26.0));
        let painter = ui.painter().clone();
        painter.rect_filled(pill, CornerRadius::same(8), p.bg);
        let n = self.docs.len();
        let tw = pill.width() / n as f32;
        let mut switch = None;
        let mut close = None;
        for i in 0..n {
            let r = Rect::from_min_size(Pos2::new(pill.left() + tw * i as f32, pill.top()), Vec2::new(tw, pill.height()));
            let resp = ui.interact(r, Id::new(("doc-tab", i)), Sense::click());
            let active = i == self.active;
            if n > 1 && !active {
                let fill = if resp.hovered() { p.selected } else { p.sidebar };
                let cr = CornerRadius {
                    nw: if i == 0 { 8 } else { 0 },
                    sw: if i == 0 { 8 } else { 0 },
                    ne: if i + 1 == n { 8 } else { 0 },
                    se: if i + 1 == n { 8 } else { 0 },
                };
                painter.rect_filled(r.shrink(0.5), cr, fill);
            }
            if i > 0 {
                painter.vline(r.left(), r.y_range().shrink(4.0), Stroke::new(1.0, p.border));
            }
            let (title, dirty) = self.tab_info(i);
            let text = if dirty { format!("• {title}") } else { title };
            painter.text(
                r.center(),
                Align2::CENTER_CENTER,
                text,
                FontId::proportional(11.5),
                if active { p.heading } else { p.muted },
            );
            // Close button while the mouse is over the tab (or always on the active
            // tab when several are open). Checked by position: once the mouse is on
            // the ×, the × itself is "hovered", not the tab, so `resp.hovered()` would
            // hide the button just as you reach it.
            let over_tab = ui.rect_contains_pointer(r);
            if over_tab || (active && n > 1) {
                let cr = Rect::from_center_size(Pos2::new(r.left() + 14.0, r.center().y), Vec2::splat(14.0));
                let cresp = ui.interact(cr, Id::new(("doc-tab-close", i)), Sense::click()).on_hover_text("Close tab (⌘W)");
                if cresp.hovered() {
                    painter.circle_filled(cr.center(), 7.0, p.selected);
                }
                painter.text(cr.center(), Align2::CENTER_CENTER, "×", FontId::proportional(13.0), p.muted);
                if cresp.clicked() {
                    close = Some(i);
                }
            }
            if resp.clicked() {
                switch = Some(i);
            }
            if resp.middle_clicked() {
                close = Some(i);
            }
        }
        painter.rect_stroke(pill, CornerRadius::same(8), Stroke::new(1.0, p.line), egui::StrokeKind::Inside);
        // "+" new tab.
        let c = Pos2::new(full.right() - 21.0, pill.center().y);
        let pr = Rect::from_center_size(c, Vec2::splat(22.0));
        let resp = ui.interact(pr, Id::new("new-tab"), Sense::click()).on_hover_text("New tab (⌘T)");
        painter.circle(c, 11.0, if resp.hovered() { p.selected } else { p.bg }, Stroke::new(1.0, p.line));
        painter.hline(c.x - 5.0..=c.x + 5.0, c.y, Stroke::new(1.3, p.text));
        painter.vline(c.x, c.y - 5.0..=c.y + 5.0, Stroke::new(1.3, p.text));
        if resp.clicked() {
            self.cmds.push(Cmd::New);
        }
        let ctx = ui.ctx().clone();
        if let Some(i) = close {
            self.close_tab(&ctx, i);
        } else if let Some(i) = switch {
            self.switch_tab(&ctx, i);
        }
    }

    /// The floating formatting pill at the bottom of the page.
    fn format_bar(&mut self, ctx: &egui::Context, area: Rect) {
        let p = self.pal();
        let block = self.current_block(ctx);
        let names = ["Paragraph", "Heading 1", "Heading 2", "Heading 3", "Heading 4", "Heading 5", "Heading 6"];
        let mut out: Vec<Cmd> = Vec::new();
        egui::Area::new(Id::new("format-bar"))
            .order(egui::Order::Foreground)
            .pivot(Align2::CENTER_BOTTOM)
            .fixed_pos(Pos2::new(area.center().x, area.bottom() - 14.0))
            .show(ctx, |ui| {
                egui::Frame::new()
                    .fill(p.bg)
                    .stroke(Stroke::new(1.0, p.line))
                    .corner_radius(CornerRadius::same(17))
                    .shadow(egui::epaint::Shadow { offset: [0, 2], blur: 10, spread: 0, color: Color32::from_black_alpha(22) })
                    .inner_margin(egui::Margin::symmetric(10, 3))
                    .show(ui, |ui| {
                        ui.horizontal_centered(|ui| {
                            ui.spacing_mut().item_spacing.x = 2.0;
                            ui.spacing_mut().button_padding = Vec2::new(6.0, 3.0);
                            let muted = p.muted;
                            let small = |s: &str| egui::RichText::new(s).size(12.5).color(muted);
                            ui.menu_button(small(&format!("{} ▾", names[block])), |ui| {
                                for (i, n) in names.iter().enumerate() {
                                    let size = [13.0, 18.0, 16.5, 15.0, 14.0, 13.0, 12.5][i];
                                    let t = egui::RichText::new(*n).size(size);
                                    let t = if i == 0 { t } else { t.strong() };
                                    if ui.add(egui::Button::selectable(i == block, t)).clicked() {
                                        if i != block {
                                            out.push(if i == 0 { Cmd::Paragraph } else { Cmd::Heading(i as u8) });
                                        }
                                        ui.close();
                                    }
                                }
                            });
                            ui.separator();
                            let bold = egui::FontFamily::Name("bold".into());
                            let italic = egui::FontFamily::Name("italic".into());
                            let items: [(egui::RichText, &str, Cmd); 4] = [
                                (egui::RichText::new("B").family(bold), "Bold (⌘B)", Cmd::Bold),
                                (egui::RichText::new("I").family(italic), "Italic (⌘I)", Cmd::Italic),
                                (egui::RichText::new("</>").size(11.0), "Inline code (⇧⌘`)", Cmd::InlineCode),
                                (egui::RichText::new("🔗"), "Hyperlink (⌘K)", Cmd::Link),
                            ];
                            for (t, tip, c) in items {
                                let t = t.color(muted);
                                if ui.add(egui::Button::new(t).frame_when_inactive(false).min_size(Vec2::new(26.0, 24.0))).on_hover_text(tip).clicked() {
                                    out.push(c);
                                }
                            }
                            ui.separator();
                            // Image: a drawn picture-frame icon (the emoji one is in colour).
                            let resp = ui
                                .add(egui::Button::new("").frame_when_inactive(false).min_size(Vec2::new(26.0, 24.0)))
                                .on_hover_text("Image (⌃⌘I)");
                            let r = Rect::from_center_size(resp.rect.center(), Vec2::new(13.0, 10.0));
                            let painter = ui.painter();
                            painter.rect_stroke(r, CornerRadius::same(1), Stroke::new(1.2, muted), egui::StrokeKind::Inside);
                            painter.add(Shape::line(
                                vec![
                                    Pos2::new(r.left() + 2.0, r.bottom() - 2.0),
                                    Pos2::new(r.left() + 5.5, r.top() + 4.5),
                                    Pos2::new(r.left() + 8.0, r.bottom() - 4.0),
                                    Pos2::new(r.left() + 9.5, r.bottom() - 5.5),
                                    Pos2::new(r.right() - 2.0, r.bottom() - 2.0),
                                ],
                                Stroke::new(1.1, muted),
                            ));
                            painter.circle_filled(Pos2::new(r.right() - 3.5, r.top() + 3.0), 1.2, muted);
                            if resp.clicked() {
                                out.push(Cmd::Image);
                            }
                            for (t, tip, c) in [("❞", "Quote (⌥⌘Q)", Cmd::Quote)] {
                                let t = egui::RichText::new(t).size(14.0).color(muted);
                                if ui.add(egui::Button::new(t).frame_when_inactive(false).min_size(Vec2::new(26.0, 24.0))).on_hover_text(tip).clicked() {
                                    out.push(c);
                                }
                            }
                            ui.menu_button(egui::RichText::new("☰ ▾").size(12.5).color(muted), |ui| {
                                for (label, c) in [("• Bullet List", Cmd::BulletList), ("1. Numbered List", Cmd::NumberList), ("☐ Task List", Cmd::TaskList)] {
                                    if ui.button(label).clicked() {
                                        out.push(c);
                                        ui.close();
                                    }
                                }
                            });
                            ui.separator();
                            ui.menu_button(egui::RichText::new("···").size(13.0).color(muted), |ui| {
                                for (label, c) in [
                                    ("Strikethrough", Cmd::Strike),
                                    ("Code Block", Cmd::CodeBlock),
                                    ("Table", Cmd::Table),
                                    ("Horizontal Line", Cmd::Rule),
                                    ("Capitalize Title", Cmd::CapTitle),
                                ] {
                                    if ui.button(label).clicked() {
                                        out.push(c);
                                        ui.close();
                                    }
                                }
                                ui.separator();
                                for (label, c, on) in [
                                    ("Formatted View", Cmd::ModeLive, self.mode == Mode::Live),
                                    ("Source Code Mode", Cmd::ModeSource, self.mode == Mode::Source),
                                    ("Side-by-Side View", Cmd::ModeSplit, self.mode == Mode::Split),
                                    ("Focus Mode", Cmd::ToggleFocus, self.focus_mode),
                                    ("Typewriter Mode", Cmd::ToggleTypewriter, self.typewriter),
                                ] {
                                    let l = if on { format!("✔ {label}") } else { format!("    {label}") };
                                    if ui.button(l).clicked() {
                                        out.push(c);
                                        ui.close();
                                    }
                                }
                                ui.separator();
                                if ui.button("Hide Formatting Bar").clicked() {
                                    out.push(Cmd::ToggleToolbar);
                                    ui.close();
                                }
                            });
                        });
                    });
            });
        if !out.is_empty() {
            self.cmds.extend(out);
            ctx.request_repaint();
        }
    }

    /// The formatted view: styled Markdown that is edited in place.
    fn live_editor(&mut self, ui: &mut egui::Ui, id: Id, max_col: f32) {
        let p = self.pal();
        self.handle_enter(ui.ctx(), id);
        let mermaid = live::mermaid_ranges(&self.text);
        self.step_over_diagrams(ui.ctx(), id, &mermaid);
        let focused = ui.ctx().memory(|m| m.has_focus(id));
        let cursor = if focused {
            egui::text_edit::TextEditState::load(ui.ctx(), id)
                .and_then(|s| s.cursor.char_range())
                .map(|r| r.primary.index.0)
        } else {
            None
        };
        let images = self.image_sizes(ui.ctx());
        let textures = self.image_textures();
        // Mermaid diagrams: start drawing new ones, show the finished ones.
        // Each block with Typora's Mermaid settings (dark theme in a dark app theme).
        let blocks: Vec<String> = live::mermaid_blocks(&self.text).iter().map(|b| diagram::with_typora_settings(b, p.dark)).collect();
        self.diagrams.update(ui.ctx(), &blocks);
        let mut diagram_tex: Vec<Option<egui::TextureId>> = Vec::new();
        let views: Vec<live::DiagramView> = blocks
            .iter()
            .enumerate()
            .map(|(k, src)| match self.diagrams.get(k, src) {
                diagram::State::Ready { tex, size } => {
                    diagram_tex.push(Some(tex.id()));
                    live::DiagramView { size: Some(*size), msg: None }
                }
                diagram::State::Drawing => {
                    diagram_tex.push(None);
                    live::DiagramView { size: None, msg: Some("Drawing diagram…".into()) }
                }
                diagram::State::Failed(e) => {
                    diagram_tex.push(None);
                    live::DiagramView { size: None, msg: Some(format!("This Mermaid diagram can't be drawn: {e}")) }
                }
            })
            .collect();
        let opts = live::Opts { cursor, focus: self.focus_mode && focused, size: self.size, pal: p, wrap: 600.0, images, diagrams: Arc::new(views) };
        let decos = std::cell::RefCell::new(Vec::new());
        let mut layouter = |ui: &egui::Ui, buf: &dyn egui::TextBuffer, wrap: f32| {
            ui.ctx().fonts_mut(|f| {
                let (mut job, d) = {
                    let mut measure = |s: &str, font: &FontId| s.chars().map(|c| f.glyph_width(font, c)).sum::<f32>();
                    let mut o = opts.clone();
                    o.wrap = wrap;
                    live::layout(buf.as_str(), &o, &mut measure)
                };
                *decos.borrow_mut() = d;
                job.wrap.max_width = wrap;
                f.layout_job(job)
            })
        };
        let scroll_to = self.scroll_to.filter(|s| s.0 == id);
        let typewriter = self.typewriter;
        // The right-click menu (Copy As, Format, Paragraph, Insert, Ask Assistant…).
        let has_sel = self.last_selection.is_some_and(|s| s.0 == id && s.1 < s.2);
        let mut menu_link = self.menu_link.clone();
        let mut right_hold = self.right_hold;
        let mut menu_pick: Option<Cmd> = None;
        let text = &mut self.text;
        let mut out = None;
        let mut new_cursor = None;
        let mut open_link: Option<String> = None;
        let mut edit_diagram: Option<usize> = None;
        let pane = pane_of(id);
        let mut area = egui::ScrollArea::vertical().id_salt(("scroll", id)).auto_shrink([false, false]);
        if let Some(y) = self.panes[pane].force.take() {
            area = area.vertical_scroll_offset(y);
        }
        let mut line_ys = Vec::new();
        let sa = area.show(ui, |ui| {
            let origin = ui.max_rect().top();
            let avail = ui.available_width();
            let col = (avail * 0.78).min(max_col).min(avail - 32.0).max(200.0);
            let side = ((avail - col) / 2.0).max(0.0);
            ui.add_space(44.0);
            ui.horizontal_top(|ui| {
                ui.add_space(side);
                let bg = ui.painter().add(Shape::Noop);
                let min_h = (ui.clip_rect().height() - 80.0).max(100.0);
                let sel_before = egui::text_edit::TextEditState::load(ui.ctx(), id).and_then(|s| s.cursor.char_range());
                let mut o = egui::TextEdit::multiline(text)
                    .id(id)
                    .frame(egui::Frame::NONE)
                    .desired_width(col)
                    .min_size(Vec2::new(col, min_h))
                    .lock_focus(true)
                    .layouter(&mut layouter)
                    .show(ui);
                let galley_pos = o.galley_pos;
                let rect_of = |c: usize| o.galley.pos_from_cursor(egui::text::CCursor::new(c)).translate(galley_pos.to_vec2());
                // Painted extras: code boxes, quote bars, rules, bullets, boxes.
                let mut under = Vec::new();
                let left = galley_pos.x;
                let right = galley_pos.x + col;
                let mut checks = Vec::new();
                let mut grid_xs: Vec<f32> = Vec::new();
                // Cells of too-wide tables: area, text position, text, source char.
                let mut grid_cells: Vec<(Rect, Pos2, Arc<egui::Galley>, usize)> = Vec::new();
                // Painted on top of the text: language labels, emoji, pictures.
                let mut over: Vec<(Pos2, Align2, String, FontId, Color32)> = Vec::new();
                let mut pictures: Vec<(egui::TextureId, Rect)> = Vec::new();
                // Notes in place of diagrams ("Drawing…", errors), wrapped to fit.
                let mut notes: Vec<(Rect, String, Color32)> = Vec::new();
                let mut diagram_cards: Vec<(Rect, usize)> = Vec::new();
                for d in decos.borrow().iter() {
                    match *d {
                        Deco::Code { start, end } => {
                            let (a, b) = (rect_of(start), rect_of(end));
                            let r = Rect::from_min_max(Pos2::new(left - 10.0, a.top() - 4.0), Pos2::new(right + 10.0, b.bottom() + 4.0));
                            under.push(Shape::rect_filled(r, CornerRadius::same(4), p.code_bg));
                        }
                        Deco::Quote { start, end, depth, dim } => {
                            let (a, b) = (rect_of(start), rect_of(end));
                            let c = if dim { p.border.gamma_multiply(0.4) } else { p.faint };
                            // One bar per nesting level, outermost furthest left.
                            for k in 0..depth.max(1) {
                                let x = a.left() - 16.0 - 12.0 * (depth.max(1) - 1 - k) as f32;
                                let r = Rect::from_min_max(Pos2::new(x, a.top() + 2.0), Pos2::new(x + 4.0, b.bottom() - 2.0));
                                under.push(Shape::rect_filled(r, CornerRadius::ZERO, c));
                            }
                        }
                        Deco::CodeLang { at, ref lang } => {
                            let a = rect_of(at);
                            over.push((Pos2::new(right + 4.0, a.top() + 1.0), Align2::RIGHT_TOP, lang.clone(), FontId::proportional(11.0), p.muted));
                        }
                        Deco::Emoji { at, glyph, size, dim } => {
                            let a = rect_of(at);
                            let c = if dim { p.text.gamma_multiply(0.28) } else { p.text };
                            over.push((Pos2::new(a.left() + 1.0, a.center().y), Align2::LEFT_CENTER, glyph.to_string(), FontId::proportional(size), c));
                        }
                        Deco::Image { at, ref src, size } => {
                            let a = rect_of(at);
                            let r = Rect::from_min_size(Pos2::new(a.left(), a.top() + 6.0), Vec2::new(size[0], size[1]));
                            if let Some(tex) = textures.get(src) {
                                pictures.push((tex.id(), r));
                            }
                        }
                        Deco::Diagram { at, block, size, ref msg, dim } => {
                            let top = rect_of(at).top() + live::DIAGRAM_PAD;
                            let x = left + ((col - size[0]) / 2.0).max(0.0);
                            let r = Rect::from_min_size(Pos2::new(x, top), Vec2::new(size[0], size[1]));
                            let card = r.expand(8.0);
                            diagram_cards.push((card, block));
                            let fade = |c: Color32| if dim { c.gamma_multiply(0.4) } else { c };
                            // Diagrams are drawn on white, like Mermaid's own pages.
                            let [dr, dg, db] = diagram::DARK_BG;
                            let card_bg = if p.dark { Color32::from_rgb(dr, dg, db) } else { Color32::WHITE };
                            under.push(Shape::rect_filled(card, CornerRadius::same(6), fade(card_bg)));
                            under.push(Shape::rect_stroke(card, CornerRadius::same(6), Stroke::new(1.0, fade(p.border)), egui::StrokeKind::Inside));
                            match (diagram_tex.get(block).copied().flatten(), msg) {
                                (Some(tex), None) => pictures.push((tex, r)),
                                (_, m) => notes.push((r, m.clone().unwrap_or_default(), fade(Color32::from_gray(110)))),
                            }
                        }
                        Deco::Rule { at, dim } => {
                            let r = rect_of(at);
                            let c = if dim { p.border.gamma_multiply(0.4) } else { p.line };
                            under.push(Shape::hline(left..=right, r.center().y, Stroke::new(2.0, c)));
                        }
                        Deco::HeadRule { at, dim } => {
                            let r = rect_of(at);
                            let c = if dim { p.border.gamma_multiply(0.4) } else { p.border };
                            under.push(Shape::hline(left..=right, r.bottom() + 1.0, Stroke::new(1.0, c)));
                        }
                        Deco::Bullet { at, depth, dim } => {
                            let r = rect_of(at);
                            let c = if dim { p.text.gamma_multiply(0.28) } else { p.text };
                            let center = Pos2::new(r.left() + 5.0, r.center().y);
                            if depth % 2 == 0 {
                                under.push(Shape::circle_filled(center, 2.6, c));
                            } else {
                                under.push(Shape::circle_stroke(center, 2.6, Stroke::new(1.0, c)));
                            }
                        }
                        Deco::TableRow { start, end, ref pipes, header, stripe, dim } => {
                            if pipes.len() < 2 {
                                continue;
                            }
                            let (a, b) = (rect_of(start), rect_of(end));
                            let mut xs: Vec<f32> = pipes.iter().map(|&c| rect_of(c).left() + 2.0).collect();
                            // Line every row up with the header so the grid stays straight.
                            if header {
                                grid_xs = xs.clone();
                            } else if grid_xs.len() == xs.len() {
                                xs = grid_xs.clone();
                            }
                            let (x0, x1) = (xs[0], *xs.last().unwrap());
                            let row = Rect::from_min_max(Pos2::new(x0, a.top()), Pos2::new(x1, b.bottom()));
                            let line = if dim { p.border.gamma_multiply(0.4) } else { p.line };
                            // Header and every other body row shaded, as in Typora.
                            if header || stripe {
                                under.push(Shape::rect_filled(row, CornerRadius::ZERO, p.sidebar));
                            }
                            under.push(Shape::hline(x0..=x1, row.top(), Stroke::new(1.0, line)));
                            under.push(Shape::hline(x0..=x1, row.bottom(), Stroke::new(1.0, line)));
                            for x in xs {
                                under.push(Shape::vline(x, row.y_range(), Stroke::new(1.0, line)));
                            }
                        }
                        Deco::TableGrid { at, height, ref cols, ref cells, header, stripe, dim } => {
                            if cols.len() < 2 {
                                continue;
                            }
                            let top = rect_of(at).top();
                            let (x0, x1) = (left + cols[0], left + cols[cols.len() - 1]);
                            let row = Rect::from_min_max(Pos2::new(x0, top), Pos2::new(x1, top + height));
                            let line = if dim { p.border.gamma_multiply(0.4) } else { p.line };
                            if header || stripe {
                                under.push(Shape::rect_filled(row, CornerRadius::ZERO, p.sidebar));
                            }
                            under.push(Shape::hline(x0..=x1, row.top(), Stroke::new(1.0, line)));
                            under.push(Shape::hline(x0..=x1, row.bottom(), Stroke::new(1.0, line)));
                            for &x in cols {
                                under.push(Shape::vline(left + x, row.y_range(), Stroke::new(1.0, line)));
                            }
                            for c in cells {
                                let galley = ui.ctx().fonts_mut(|f| f.layout_job(c.job.clone()));
                                let anchor = Pos2::new(left + c.x, top + c.y);
                                let area = Rect::from_min_max(Pos2::new(left + c.x0, top), Pos2::new(left + c.x1, top + height));
                                grid_cells.push((area, anchor, galley, c.src));
                            }
                        }
                        Deco::TableEdit { start, end, width, dim } => {
                            let (a, b) = (rect_of(start), rect_of(end));
                            let r = Rect::from_min_max(Pos2::new(left, a.top()), Pos2::new(left + width, b.bottom()));
                            let line = if dim { p.border.gamma_multiply(0.4) } else { p.accent.gamma_multiply(0.6) };
                            under.push(Shape::rect_stroke(r, CornerRadius::same(2), Stroke::new(1.0, line), egui::StrokeKind::Inside));
                        }
                        Deco::Check { at, bracket, checked, dim } => {
                            let r = rect_of(at);
                            let c = if dim { p.muted.gamma_multiply(0.28) } else { p.muted };
                            let s = (opts.size * 0.85).round();
                            let bx = Rect::from_center_size(Pos2::new(r.left() + s / 2.0 + 1.0, r.center().y), Vec2::splat(s));
                            under.push(Shape::rect_stroke(bx, CornerRadius::same(3), Stroke::new(1.2, c), egui::StrokeKind::Inside));
                            if checked {
                                let a = Pos2::new(bx.left() + s * 0.22, bx.center().y);
                                let m = Pos2::new(bx.left() + s * 0.42, bx.bottom() - s * 0.25);
                                let e = Pos2::new(bx.right() - s * 0.18, bx.top() + s * 0.22);
                                under.push(Shape::line(vec![a, m, e], Stroke::new(1.6, if dim { c } else { p.accent })));
                            }
                            checks.push((bx.expand(3.0), bracket));
                        }
                    }
                }
                ui.painter().set(bg, Shape::Vec(under));
                for (tex, r) in pictures {
                    let uv = Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0));
                    ui.painter().image(tex, r, uv, Color32::WHITE);
                }
                for (r, text, color) in notes {
                    let g = ui.painter().layout(text, FontId::proportional(13.0), color, (r.width() - 24.0).max(40.0));
                    let pos = r.center() - g.rect.size() / 2.0;
                    ui.painter().galley(pos, g, color);
                }
                for (pos, align, text, font, color) in over {
                    ui.painter().text(pos, align, text, font, color);
                }
                for (_, anchor, galley, _) in &grid_cells {
                    ui.painter().galley(*anchor, galley.clone(), p.text);
                }
                // A press in a wrapped table cell puts the cursor on that
                // character (the row then opens up as text to edit).
                let pressed = ui.input(|i| i.pointer.primary_pressed() && !i.modifiers.shift && !i.modifiers.command);
                if pressed && o.response.response.hovered() {
                    if let Some(pos) = ui.input(|i| i.pointer.interact_pos()) {
                        if let Some((_, anchor, galley, src)) = grid_cells.iter().find(|c| c.0.contains(pos)) {
                            let cc = galley.cursor_from_pos(pos - *anchor);
                            let at = src + cc.index.0;
                            let mut st = egui::text_edit::TextEditState::load(ui.ctx(), id).unwrap_or_default();
                            st.cursor.set_char_range(Some(egui::text::CCursorRange::one(egui::text::CCursor::new(at))));
                            st.store(ui.ctx(), id);
                            ui.ctx().request_repaint();
                        }
                    }
                }

                // Double-click a diagram to edit its text side by side; a hint
                // says so while the mouse is over it.
                if let Some(pos) = ui.input(|i| i.pointer.hover_pos()) {
                    if let Some((card, block)) = diagram_cards.iter().find(|c| c.0.contains(pos)) {
                        if o.response.response.double_clicked() {
                            edit_diagram = Some(*block);
                        } else {
                            ui.painter().text(card.right_top() + Vec2::new(-10.0, 8.0), Align2::RIGHT_TOP, "Double-click to edit", FontId::proportional(11.0), Color32::from_gray(150));
                        }
                    }
                }
                // Cmd-click on a link opens it.
                if o.response.response.clicked() && ui.input(|i| i.modifiers.command) {
                    if let Some(r) = o.cursor_range {
                        open_link = live::link_at(text, r.primary.index.0);
                    }
                }

                // Clicking a check box ticks it.
                if o.response.response.clicked() {
                    if let Some(pos) = o.response.response.interact_pointer_pos() {
                        if let Some((_, bracket)) = checks.iter().find(|(r, _)| r.contains(pos)) {
                            let bi = edit::char_to_byte(text, bracket + 1);
                            if let Some(ch) = text[bi..].chars().next() {
                                let rep = if ch == ' ' { "x" } else { " " };
                                text.replace_range(bi..bi + ch.len_utf8(), rep);
                                new_cursor = Some(o.cursor_range.map(|r| r.primary.index.0).unwrap_or(0));
                            }
                        }
                    }
                }
                // Scroll requests (outline clicks, commands, typewriter).
                if let Some((_, at, align)) = scroll_to {
                    ui.scroll_to_rect(rect_of(at).expand(20.0), Some(align));
                } else if typewriter && o.response.response.has_focus() {
                    if let Some(r) = o.cursor_range {
                        let c = r.primary.index.0;
                        ui.scroll_to_rect(rect_of(c), Some(Align::Center));
                    }
                }
                line_ys = line_tops(&o, origin);
                keep_selection_on_right_click(ui.ctx(), id, &mut o, sel_before, &mut right_hold);
                if let Some((_, link)) = right_click_target(&o, text.as_str(), ui.ctx(), id) {
                    menu_link = link;
                }
                o.response.response.context_menu(|ui| menu_pick = editor_context_menu(ui, menu_link.is_some(), has_sel));
                out = Some(o);
            });
            ui.add_space((ui.clip_rect().height() * if typewriter { 0.5 } else { 0.15 }).max(80.0));
        });
        self.panes[pane].record(line_ys, &sa);
        self.menu_link = menu_link;
        self.right_hold = right_hold;
        if let Some(c) = menu_pick {
            self.cmds.push(c);
            ui.ctx().request_repaint();
        }
        if let Some(o) = out {
            self.after_editor(ui.ctx(), id, &o);
        }
        if new_cursor.is_some() {
            ui.ctx().memory_mut(|m| m.surrender_focus(id));
        }
        if let Some(&(_, body, _)) = edit_diagram.and_then(|b| mermaid.get(b)) {
            // Open the diagram's text in the source pane of the side-by-side view.
            self.last_cursor = Some((Id::new(SOURCE_ID), body));
            self.set_mode(Mode::Split);
        }
        if let Some(url) = open_link {
            self.follow_link(ui.ctx(), &url);
        }
    }

    /// Opens a link: web addresses in the browser, local Markdown files here.
    fn follow_link(&mut self, ctx: &egui::Context, url: &str) {
        if url.starts_with('#') {
            return;
        }
        let local = self.resolve(url);
        if let Some(p) = local.filter(|p| p.is_file()) {
            let ext = p.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
            if matches!(ext.as_str(), "md" | "markdown" | "mdown" | "txt") {
                self.open_file(ctx, &p);
                return;
            }
        }
        let target = if url.contains("://") || url.starts_with("mailto:") {
            url.to_string()
        } else if url.contains('@') && !url.contains('/') {
            format!("mailto:{url}")
        } else if url.starts_with("www.") {
            format!("https://{url}")
        } else {
            url.to_string()
        };
        #[cfg(target_os = "macos")]
        let r = std::process::Command::new("open").arg(&target).spawn();
        #[cfg(target_os = "windows")]
        let r = std::process::Command::new("cmd").args(["/C", "start", "", &target]).spawn();
        #[cfg(all(not(target_os = "macos"), not(target_os = "windows")))]
        let r = std::process::Command::new("xdg-open").arg(&target).spawn();
        if r.is_err() {
            self.flash(ctx, "Couldn't open the link");
        }
    }

    /// A link or picture path, relative to the document's folder.
    fn resolve(&self, src: &str) -> Option<PathBuf> {
        if src.contains("://") || src.starts_with("data:") {
            return None;
        }
        let src = src.strip_prefix("file://").unwrap_or(src).replace("%20", " ");
        let p = PathBuf::from(&src);
        if p.is_absolute() {
            return Some(p);
        }
        let base = self.path.as_ref().and_then(|p| p.parent().map(Path::to_path_buf)).or_else(|| self.folder.clone())?;
        Some(base.join(p))
    }

    /// Loads the pictures that sit on their own line; returns their sizes.
    fn image_sizes(&mut self, ctx: &egui::Context) -> Arc<std::collections::HashMap<String, [f32; 2]>> {
        let mut sizes = std::collections::HashMap::new();
        for line in self.text.lines() {
            if !line.contains("![") {
                continue;
            }
            let Some(src) = live::image_only(line) else { continue };
            let Some(path) = self.resolve(&src) else { continue };
            let key = path.to_string_lossy().to_string();
            if !self.textures.contains_key(&key) {
                let tex = image::open(&path).ok().map(|img| {
                    let rgba = img.to_rgba8();
                    let size = [rgba.width() as usize, rgba.height() as usize];
                    let ci = egui::ColorImage::from_rgba_unmultiplied(size, rgba.as_raw());
                    ctx.load_texture(key.clone(), ci, egui::TextureOptions::LINEAR)
                });
                self.textures.insert(key.clone(), tex);
            }
            if let Some(Some(tex)) = self.textures.get(&key) {
                let [w, h] = tex.size();
                sizes.insert(src.clone(), [w as f32, h as f32]);
                self.texture_for_src.insert(src, key);
            }
        }
        Arc::new(sizes)
    }

    /// Picture textures by the source text used in the document.
    fn image_textures(&self) -> std::collections::HashMap<String, egui::TextureHandle> {
        self.texture_for_src
            .iter()
            .filter_map(|(src, key)| self.textures.get(key).and_then(|t| t.clone()).map(|t| (src.clone(), t)))
            .collect()
    }

    /// Source Code Mode: every character, monospace.
    fn source_editor(&mut self, ui: &mut egui::Ui, id: Id, max_col: f32) {
        let p = self.pal();
        self.handle_enter(ui.ctx(), id);
        let size = (self.size * 0.875).round();
        let mut layouter = |ui: &egui::Ui, buf: &dyn egui::TextBuffer, wrap: f32| {
            let mut job = live::source_layout(buf.as_str(), size, &p);
            job.wrap.max_width = wrap;
            ui.ctx().fonts_mut(|f| f.layout_job(job))
        };
        let scroll_to = self.scroll_to.filter(|s| s.0 == id);
        let typewriter = self.typewriter;
        // The right-click menu (Copy As, Format, Paragraph, Insert, Ask Assistant…).
        let has_sel = self.last_selection.is_some_and(|s| s.0 == id && s.1 < s.2);
        let mut menu_link = self.menu_link.clone();
        let mut right_hold = self.right_hold;
        let mut menu_pick: Option<Cmd> = None;
        let text = &mut self.text;
        let mut out = None;
        let pane = pane_of(id);
        let mut area = egui::ScrollArea::vertical().id_salt(("scroll", id)).auto_shrink([false, false]);
        if let Some(y) = self.panes[pane].force.take() {
            area = area.vertical_scroll_offset(y);
        }
        let mut line_ys = Vec::new();
        let sa = area.show(ui, |ui| {
            let origin = ui.max_rect().top();
            let avail = ui.available_width();
            let col = (avail - 48.0).clamp(200.0, max_col);
            let side = ((avail - col) / 2.0).max(0.0);
            ui.add_space(24.0);
            ui.horizontal_top(|ui| {
                ui.add_space(side);
                let min_h = (ui.clip_rect().height() - 60.0).max(100.0);
                let sel_before = egui::text_edit::TextEditState::load(ui.ctx(), id).and_then(|s| s.cursor.char_range());
                let mut o = egui::TextEdit::multiline(text)
                    .id(id)
                    .frame(egui::Frame::NONE)
                    .code_editor()
                    .desired_width(col)
                    .min_size(Vec2::new(col, min_h))
                    .lock_focus(true)
                    .layouter(&mut layouter)
                    .show(ui);
                let gp = o.galley_pos.to_vec2();
                let rect_of = |c: usize| o.galley.pos_from_cursor(egui::text::CCursor::new(c)).translate(gp);
                if let Some((_, at, align)) = scroll_to {
                    ui.scroll_to_rect(rect_of(at).expand(20.0), Some(align));
                } else if typewriter && o.response.response.has_focus() {
                    if let Some(r) = o.cursor_range {
                        ui.scroll_to_rect(rect_of(r.primary.index.0), Some(Align::Center));
                    }
                }
                line_ys = line_tops(&o, origin);
                keep_selection_on_right_click(ui.ctx(), id, &mut o, sel_before, &mut right_hold);
                if let Some((_, link)) = right_click_target(&o, text.as_str(), ui.ctx(), id) {
                    menu_link = link;
                }
                o.response.response.context_menu(|ui| menu_pick = editor_context_menu(ui, menu_link.is_some(), has_sel));
                out = Some(o);
            });
            ui.add_space((ui.clip_rect().height() * if typewriter { 0.5 } else { 0.15 }).max(80.0));
        });
        self.panes[pane].record(line_ys, &sa);
        self.menu_link = menu_link;
        self.right_hold = right_hold;
        if let Some(c) = menu_pick {
            self.cmds.push(c);
            ui.ctx().request_repaint();
        }
        if let Some(o) = out {
            self.after_editor(ui.ctx(), id, &o);
        }
    }

    /// The formatted view shows Mermaid blocks only as diagrams, so the
    /// cursor never stays inside one: it moves on past the block, the way it
    /// was going (clicking a diagram puts it just after).
    fn step_over_diagrams(&mut self, ctx: &egui::Context, id: Id, ranges: &[(usize, usize, usize)]) {
        if !ctx.memory(|m| m.has_focus(id)) {
            return;
        }
        let Some(mut st) = egui::text_edit::TextEditState::load(ctx, id) else { return };
        let Some(r) = st.cursor.char_range() else { return };
        let (c, other) = (r.primary.index.0, r.secondary.index.0);
        if c != other {
            return; // a selection (e.g. Select All) may cover diagrams
        }
        let Some(&(start, _, end)) = ranges.iter().find(|&&(a, _, b)| a <= c && c <= b) else { return };
        let len = self.text.chars().count();
        let prev = self.last_cursor.filter(|l| l.0 == id).map(|l| l.1);
        let going_up = prev.is_some_and(|p| p > end);
        let to = if (going_up && start > 0) || end + 1 > len { start.saturating_sub(1) } else { end + 1 };
        st.cursor.set_char_range(Some(egui::text::CCursorRange::one(egui::text::CCursor::new(to))));
        st.store(ctx, id);
        self.last_cursor = Some((id, to));
    }

    fn after_editor(&mut self, ctx: &egui::Context, id: Id, o: &egui::text_edit::TextEditOutput) {
        if ctx.memory(|m| m.has_focus(id)) {
            self.last_editor = id;
            if let Some(r) = o.cursor_range {
                self.last_cursor = Some((id, r.primary.index.0));
                let (p, s) = (r.primary.index.0, r.secondary.index.0);
                self.last_selection = Some((id, p.min(s), p.max(s)));
            }
        }
        if self.scroll_to.is_some_and(|s| s.0 == id) {
            self.scroll_to = None;
        }
    }

    /// When switching views, put the cursor of the new view where the old one was.
    fn carry_cursor(&mut self, ctx: &egui::Context) {
        if !self.pending_cursor_carry {
            return;
        }
        self.pending_cursor_carry = false;
        let Some((from, at)) = self.last_cursor else { return };
        let ids = self.editor_ids();
        let to = if ids.contains(&from) { from } else { ids[0] };
        let mut st = egui::text_edit::TextEditState::load(ctx, to).unwrap_or_default();
        st.cursor.set_char_range(Some(egui::text::CCursorRange::one(egui::text::CCursor::new(at))));
        st.store(ctx, to);
        ctx.memory_mut(|m| m.request_focus(to));
        self.scroll_to = Some((to, at, Align::Center));
    }

    fn reset_editor_state(&mut self, ctx: &egui::Context) {
        if !self.reset_editors {
            return;
        }
        self.reset_editors = false;
        for id in [Id::new(LIVE_ID), Id::new(SOURCE_ID)] {
            let mut st = egui::text_edit::TextEditState::default();
            let at = self.restore_cursor.min(self.text.chars().count());
            st.cursor.set_char_range(Some(egui::text::CCursorRange::one(egui::text::CCursor::new(at))));
            st.store(ctx, id);
            self.scroll_to = Some((id, 0, Align::TOP));
        }
        let at = self.restore_cursor.min(self.text.chars().count());
        self.scroll_to = Some((self.editor_ids()[0], at, if at == 0 { Align::TOP } else { Align::Center }));
        self.restore_cursor = 0;
    }

    #[cfg_attr(target_os = "macos", allow(dead_code))]
    fn menu_bar_ui(&mut self, ui: &mut egui::Ui) {
        egui::MenuBar::new().ui(ui, |ui| {
            for (title, entries) in menu::layout() {
                ui.menu_button(title, |ui| {
                    for e in entries {
                        match e {
                            menu::Entry::Item(cmd, label, keys) | menu::Entry::Check(cmd, label, keys) => {
                                let mut l = label.to_string();
                                if self.is_on(cmd) {
                                    l = format!("✔ {l}");
                                }
                                let b = egui::Button::new(l).shortcut_text(keys.replace("CmdOrCtrl", "Ctrl"));
                                if ui.add(b).clicked() {
                                    self.cmds.push(cmd);
                                    ui.close();
                                }
                            }
                            menu::Entry::Sub(title, inner) => {
                                ui.menu_button(title, |ui| {
                                    for e in inner {
                                        if let menu::Entry::Item(cmd, label, _) | menu::Entry::Check(cmd, label, _) = e {
                                            let l = if self.is_on(cmd) { format!("✔ {label}") } else { label.to_string() };
                                            if ui.button(l).clicked() {
                                                self.cmds.push(cmd);
                                                ui.close();
                                            }
                                        }
                                    }
                                });
                            }
                            menu::Entry::Sep => {
                                ui.separator();
                            }
                        }
                    }
                });
            }
        });
    }

    #[cfg_attr(target_os = "macos", allow(dead_code))]
    fn shortcuts(&mut self, ctx: &egui::Context) {
        use egui::KeyboardShortcut as K;
        let c = Modifiers::COMMAND;
        let cs = Modifiers::COMMAND | Modifiers::SHIFT;
        let ca = Modifiers::COMMAND | Modifiers::ALT;
        let cas = Modifiers::COMMAND | Modifiers::ALT | Modifiers::SHIFT;
        // Longer combinations first, so Ctrl+Shift+S isn't taken by Ctrl+S.
        let table = [
            (K::new(cas, Key::T), Cmd::CapTitle),
            (K::new(cas, Key::V), Cmd::PastePlain),
            (K::new(ca, Key::S), Cmd::SaveAll),
            (K::new(ca, Key::V), Cmd::PasteFormatted),
            (K::new(cs, Key::E), Cmd::ExportPdf),
            (K::new(c, Key::P), Cmd::Print),
            (K::new(c, Key::N), Cmd::NewFile),
            (K::new(c, Key::T), Cmd::New),
            (K::new(c, Key::W), Cmd::CloseTab),
            (K::new(c, Key::O), Cmd::Open),
            (K::new(cs, Key::O), Cmd::OpenFolder),
            (K::new(cs, Key::S), Cmd::SaveAs),
            (K::new(c, Key::S), Cmd::Save),
            (K::new(c, Key::B), Cmd::Bold),
            (K::new(c, Key::I), Cmd::Italic),
            (K::new(c, Key::K), Cmd::Link),
            (K::new(c, Key::Slash), Cmd::ModeSource),
            (K::new(c, Key::Num1), Cmd::Heading(1)),
            (K::new(c, Key::Num2), Cmd::Heading(2)),
            (K::new(c, Key::Num3), Cmd::Heading(3)),
            (K::new(c, Key::Num0), Cmd::Paragraph),
            (K::new(Modifiers::NONE, Key::F8), Cmd::ToggleFocus),
            (K::new(Modifiers::NONE, Key::F9), Cmd::ToggleTypewriter),
            (K::new(cs, Key::L), Cmd::ToggleSidebar),
            (K::new(c, Key::J), Cmd::ToggleAgent),
            (K::new(c, Key::Backslash), Cmd::ClearFormat),
        ];
        for (k, cmd) in table {
            if ctx.input_mut(|i| i.consume_shortcut(&k)) {
                self.cmds.push(cmd);
            }
        }
    }

    fn screenshot_tick(&mut self, ctx: &egui::Context) {
        let Some(path) = self.shot.clone() else { return };
        self.frames += 1;
        // Testing aid: MW_DEMO_OPEN=file.md opens that file at frame 10 (like File > Open).
        if let (Ok(f), 10) = (std::env::var("MW_DEMO_OPEN"), self.frames) {
            self.open_file(ctx, Path::new(&f));
        }
        // Testing aids: MW_AGENT_OPEN opens the assistant panel; MW_AGENT=name
        // picks an agent; MW_AGENT_SAY=message sends it at frame 40 (the
        // picture then waits for the reply).
        if self.frames == 2 {
            if std::env::var_os("MW_AGENT_OPEN").is_some() {
                self.agent.settings.open = true;
            }
            if let Ok(n) = std::env::var("MW_AGENT_RENAMING") {
                self.agent.start_rename();
                self.agent.renaming = Some(n);
            }
            if std::env::var_os("MW_AGENT_SETTINGS").is_some() {
                self.agent.show_settings = true;
            }
            if std::env::var_os("MW_AGENT_AUTO_EDITS").is_some() {
                self.agent.settings.auto_edits = true;
            }
            if let Ok(name) = std::env::var("MW_AGENT") {
                if let Some(k) = self.agent.settings.agents.iter().position(|a| a.name.eq_ignore_ascii_case(&name)) {
                    self.agent.settings.selected = k;
                }
            }
        }
        if let (Ok(msg), 40) = (std::env::var("MW_AGENT_SAY"), self.frames) {
            self.agent_say(ctx, &msg);
        }
        // Testing aid: MW_DEMO_CLICK2=x,y,frame: a second, left click (e.g. on a menu item).
        if let Some((x, y, f)) = std::env::var("MW_DEMO_CLICK2").ok().and_then(|v| {
            let mut it = v.split(',').map(|p| p.trim().parse::<f32>().ok());
            Some((it.next()??, it.next()??, it.next()?? as u32))
        }) {
            let at = egui::pos2(x, y);
            let press = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
            if self.frames == f {
                self.raw_events.push(egui::Event::PointerMoved(at));
            } else if self.frames == f + 2 {
                self.raw_events.push(press(true));
            } else if self.frames == f + 4 {
                self.raw_events.push(press(false));
            }
        }
        // Testing aid: MW_DEMO_PICK=a,b selects those characters at frame 10.
        if let (Some((a, b)), 10) = (std::env::var("MW_DEMO_PICK").ok().and_then(|v| {
            let (a, b) = v.split_once(',')?;
            Some((a.trim().parse::<usize>().ok()?, b.trim().parse::<usize>().ok()?))
        }), self.frames) {
            let id = self.editor_ids()[0];
            let mut st = egui::text_edit::TextEditState::load(ctx, id).unwrap_or_default();
            st.cursor.set_char_range(Some(egui::text::CCursorRange::two(egui::text::CCursor::new(a), egui::text::CCursor::new(b))));
            st.store(ctx, id);
            ctx.memory_mut(|m| m.request_focus(id));
        }
        // Testing aid: MW_AGENT_WIDTH=w sets the assistant panel's width.
        if let (Some(w), 2) = (std::env::var("MW_AGENT_WIDTH").ok().and_then(|v| v.parse::<f32>().ok()), self.frames) {
            self.agent.settings.width = w;
        }
        // Testing aid: MW_DEMO_SCROLL=y scrolls the source pane there at frame 20.
        if let (Some(y), 20) = (std::env::var("MW_DEMO_SCROLL").ok().and_then(|v| v.parse::<f32>().ok()), self.frames) {
            self.panes[0].force = Some(y);
        }
        // Testing aid: MW_DEMO_CLICK=x,y clicks there (window points) at frame 20.
        // (MW_DEMO_CLICK=x,y,frame clicks at that frame instead.)
        if let Some((x, y, f)) = std::env::var("MW_DEMO_CLICK").ok().and_then(|v| {
            let mut it = v.split(',').map(|p| p.trim().parse::<f32>().ok());
            Some((it.next()??, it.next()??, it.next().flatten().unwrap_or(20.0) as u32))
        }) {
            let at = egui::pos2(x, y);
            // MW_DEMO_RIGHT makes it a right-click.
            let button = if std::env::var_os("MW_DEMO_RIGHT").is_some() { egui::PointerButton::Secondary } else { egui::PointerButton::Primary };
            let press = |pressed| egui::Event::PointerButton { pos: at, button, pressed, modifiers: Modifiers::NONE };
            if self.frames == f {
                self.raw_events.push(egui::Event::PointerMoved(at));
            } else if self.frames == f + 2 {
                self.raw_events.push(press(true));
            } else if self.frames == f + 4 {
                self.raw_events.push(press(false));
            } else if std::env::var_os("MW_DEMO_DOUBLE").is_some() && self.frames == f + 5 {
                // MW_DEMO_DOUBLE makes it a double-click.
                self.raw_events.push(press(true));
            } else if std::env::var_os("MW_DEMO_DOUBLE").is_some() && self.frames == f + 6 {
                self.raw_events.push(press(false));
            }
        }
        // Testing aid: MW_DEMO_MINIMIZE minimizes the window at frame 30.
        if std::env::var_os("MW_DEMO_MINIMIZE").is_some() && self.frames == 30 {
            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
        }
        // Testing aid: MW_DEMO_CLOSETAB=file.md opens that file (as File > Open
        // does), moves the mouse onto the tab's × and clicks it.
        if let Ok(f) = std::env::var("MW_DEMO_CLOSETAB") {
            let at = egui::pos2(22.0, 46.0);
            let press = |pressed| egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: Modifiers::NONE,
            };
            match self.frames {
                10 => self.open_file(ctx, Path::new(&f)),
                20 => self.raw_events.push(egui::Event::PointerMoved(at)),
                24 => self.raw_events.push(press(true)),
                26 => self.raw_events.push(press(false)),
                40 => eprintln!("demo tabs={} open={:?}", self.docs.len(), self.path.as_ref().and_then(|p| p.file_name())),
                _ => {}
            }
        }
        // Testing aid: MW_DEMO_SAVEALL=other.md edits the open document, opens
        // `other.md` in a second tab, edits it too, then runs Save All.
        if let Ok(other) = std::env::var("MW_DEMO_SAVEALL") {
            match self.frames {
                10 => self.text.push_str("\nEdited in tab one.\n"),
                12 => self.open_file(ctx, Path::new(&other)),
                14 => self.text.push_str("\nEdited in tab two.\n"),
                20 => self.cmds.push(Cmd::SaveAll),
                40 => eprintln!("demo tabs={} unsaved={}", self.docs.len(), self.unsaved_count()),
                _ => {}
            }
        }
        // Testing aid: MW_DEMO_PASTE=file.html pastes that HTML (as a web page
        // would put it on the clipboard) into the formatted view.
        if let Ok(f) = std::env::var("MW_DEMO_PASTE") {
            let id = Id::new(LIVE_ID);
            match self.frames {
                10 => ctx.memory_mut(|m| m.request_focus(id)),
                20 => {
                    let html = std::fs::read_to_string(&f).unwrap_or_default();
                    if let Some(md) = paste::choose(None, Some(html)) {
                        self.raw_events.push(egui::Event::Paste(md));
                    }
                }
                40 => {
                    eprintln!("demo pasted:\n{}", self.text);
                    ctx.memory_mut(|m| m.surrender_focus(id));
                }
                _ => {}
            }
        }
        // Testing aid: MW_DEMO_SELECT=start,end selects that text, moves focus
        // away (like clicking the formatting bar), then applies Bold.
        if let Some((a, b)) = std::env::var("MW_DEMO_SELECT")
            .ok()
            .and_then(|v| v.split_once(',').and_then(|(a, b)| Some((a.parse::<usize>().ok()?, b.parse::<usize>().ok()?))))
        {
            let id = Id::new(LIVE_ID);
            match self.frames {
                10 => {
                    let mut st = egui::text_edit::TextEditState::load(ctx, id).unwrap_or_default();
                    st.cursor.set_char_range(Some(egui::text::CCursorRange::two(
                        egui::text::CCursor::new(a),
                        egui::text::CCursor::new(b),
                    )));
                    st.store(ctx, id);
                    ctx.memory_mut(|m| m.request_focus(id));
                }
                20 => ctx.memory_mut(|m| m.surrender_focus(id)),
                30 => self.cmds.push(std::env::var("MW_DEMO_CMD").ok().and_then(|c| Cmd::from_id(&c)).unwrap_or(Cmd::Bold)),
                40 => eprintln!("demo text: {:?}", self.text.lines().find(|l| l.contains("**")).unwrap_or("")),
                _ => {}
            }
        }
        if std::env::var_os("MW_DEBUG").is_some() && self.frames % 20 == 0 { eprintln!("frame {}", self.frames); }
        ctx.request_repaint();
        // Testing aid: MW_SHOT_FRAMES delays the picture (default 120 frames).
        let shot_at = std::env::var("MW_SHOT_FRAMES").ok().and_then(|v| v.parse().ok()).unwrap_or(120);
        #[cfg(target_os = "macos")]
        if self.frames % 50 == 0 {
            macos_open::debug_log(&format!("frame {}", self.frames));
        }
        // Wait (up to about 15 s) for Mermaid diagrams still being drawn.
        if self.frames + 1 == shot_at && (self.diagrams.is_busy() || self.agent_busy()) && self.shot_waits < 9000 {
            self.shot_waits += 1;
            self.frames -= 1;
            std::thread::sleep(std::time::Duration::from_millis(16));
            ctx.request_repaint();
            return;
        }
        if self.frames == shot_at {
            let slot = self.shot_slot.clone();
            ctx.request_screenshot(move |img| {
                *slot.lock().unwrap() = Some(img);
            });
        }
        let img = self.shot_slot.lock().unwrap().take();
        if let Some(img) = img {
            let [w, h] = img.size;
            let bytes: Vec<u8> = img.pixels.iter().flat_map(|c| c.to_array()).collect();
            if let Some(parent) = path.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            match image::RgbaImage::from_raw(w as u32, h as u32, bytes) {
                Some(buf) => {
                    if let Err(e) = buf.save(&path) {
                        eprintln!("could not save screenshot: {e}");
                    }
                }
                None => eprintln!("screenshot had the wrong size"),
            }
            self.allow_close = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        } else if self.frames > 1200 {
            eprintln!("screenshot never arrived");
            std::process::exit(1);
        }
    }
}

impl eframe::App for App {
    /// Runs even while the window is minimized, hidden or covered (when its
    /// drawing code doesn't), so files sent by Finder open straight away.
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        #[cfg(target_os = "macos")]
        {
            let files = macos_open::take();
            if !files.is_empty() {
                for p in files {
                    macos_open::debug_log(&format!("opening {}", p.display()));
                    self.open_file(ctx, &p);
                }
                // Bring the window back and to the front.
                ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
                ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
                ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                ctx.request_repaint();
            }
        }
        let _ = ctx;
    }

    fn raw_input_hook(&mut self, _ctx: &egui::Context, raw: &mut egui::RawInput) {
        while let Ok(cmd) = self.cmd_rx.try_recv() {
            self.cmds.push(cmd);
        }
        // Pastes egui picks up by itself get the same clean-up.
        for e in raw.events.iter_mut() {
            if let egui::Event::Paste(t) = e {
                *t = paste::normalize(t);
            }
        }
        raw.events.append(&mut self.raw_events);
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.apply_theme(&ctx);

        // Run queued commands (menu clicks arrive here).
        for cmd in std::mem::take(&mut self.cmds) {
            self.run(&ctx, cmd);
        }
        #[cfg(not(target_os = "macos"))]
        self.shortcuts(&ctx);
        self.reset_editor_state(&ctx);
        self.carry_cursor(&ctx);

        // Closing with unsaved changes asks first.
        if ctx.input(|i| i.viewport().close_requested()) && !self.allow_close {
            let unsaved = self.unsaved_count();
            if unsaved == 1 && self.dirty() {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                if self.confirm_discard() {
                    self.allow_close = true;
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            } else if unsaved > 0 {
                // Several tabs have changes: offer to save them all.
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                let r = rfd::MessageDialog::new()
                    .set_title("Save changes?")
                    .set_description(format!("{unsaved} documents have unsaved changes. Do you want to save them before closing?"))
                    .set_buttons(rfd::MessageButtons::YesNoCancelCustom(
                        "Save All".into(),
                        "Don't Save".into(),
                        "Cancel".into(),
                    ))
                    .show();
                let close = match r {
                    rfd::MessageDialogResult::Yes => self.save_all(&ctx).1,
                    rfd::MessageDialogResult::Custom(s) if s == "Save All" => self.save_all(&ctx).1,
                    rfd::MessageDialogResult::No => true,
                    rfd::MessageDialogResult::Custom(s) if s == "Don't Save" => true,
                    _ => false,
                };
                if close {
                    self.allow_close = true;
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            }
        }

        // Only tell the window about a new title when it changes: sending it
        // every frame kept the app redrawing non-stop and made macOS refresh
        // its menus, which closed open menu-bar dropdowns.
        let title = self.title();
        if self.shown_title.as_deref() != Some(title.as_str()) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
            self.shown_title = Some(title);
        }
        // Testing aid: MW_IDLE_SECS=n counts how often the window redraws while idle.
        if let Some(secs) = std::env::var("MW_IDLE_SECS").ok().and_then(|v| v.parse::<f64>().ok()) {
            self.idle_frames += 1;
            let now = ctx.input(|i| i.time);
            if now > secs {
                eprintln!("idle frames in {secs}s: {}", self.idle_frames);
                self.allow_close = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            } else {
                ctx.request_repaint_after(std::time::Duration::from_secs_f64(secs - now + 0.05));
            }
        }
        #[cfg(target_os = "macos")]
        if let Some(n) = &self.native {
            // Likewise, only touch the menu's tick marks when they change.
            let ticks: Vec<bool> = menu::ALL.iter().map(|&c| self.is_on(c)).collect();
            if self.shown_ticks != ticks {
                n.sync(|c| self.is_on(c));
                self.shown_ticks = ticks;
            }
        }

        let p = self.pal();

        egui::Panel::top("titlebar")
            .show_separator_line(false)
            .exact_size(32.0)
            .frame(egui::Frame::new().fill(p.bg))
            .show(ui, |ui| self.title_bar(ui));

        egui::Panel::top("tabs")
            .show_separator_line(false)
            .exact_size(32.0)
            .frame(egui::Frame::new().fill(p.bg).stroke(Stroke::NONE))
            .show(ui, |ui| self.tab_strip(ui));

        #[cfg(not(target_os = "macos"))]
        egui::Panel::top("menubar")
            .frame(egui::Frame::new().fill(p.sidebar).inner_margin(egui::Margin::symmetric(6, 3)))
            .show(ui, |ui| self.menu_bar_ui(ui));

        if self.sidebar {
            egui::Panel::left("sidebar")
                .resizable(true)
                .default_size(300.0)
                .size_range(200.0..=460.0)
                .frame(egui::Frame::new().fill(p.sidebar).stroke(Stroke::new(1.0, p.border)))
                .show(ui, |ui| self.sidebar_ui(ui));
        }

        self.agent_poll(&ctx);
        if self.agent.settings.open {
            let r = egui::Panel::right("agent")
                .resizable(true)
                .default_size(self.agent.settings.width)
                .size_range(300.0..=640.0)
                .frame(egui::Frame::new().fill(p.bg).stroke(Stroke::new(1.0, p.border)).inner_margin(egui::Margin::symmetric(8, 0)))
                .show(ui, |ui| self.agent_panel_ui(ui));
            let w = r.response.rect.width();
            if (w - self.agent.settings.width).abs() > 1.0 && !ctx.input(|i| i.pointer.any_down()) {
                self.agent.settings.width = w;
                self.agent.settings.save();
            }
        }

        let mut page = Rect::NOTHING;
        egui::CentralPanel::no_frame().frame(egui::Frame::new().fill(p.bg)).show(ui, |ui| {
            page = ui.max_rect();
            match self.mode {
                Mode::Live => self.live_editor(ui, Id::new(LIVE_ID), 1140.0),
                Mode::Source => self.source_editor(ui, Id::new(SOURCE_ID), 1000.0),
                Mode::Split => {
                    let full = ui.available_rect_before_wrap();
                    let half = full.width() / 2.0;
                    let left = Rect::from_min_size(full.min, Vec2::new(half, full.height()));
                    let right = Rect::from_min_max(Pos2::new(full.min.x + half, full.min.y), full.max);
                    ui.painter().vline(full.min.x + half, full.y_range(), Stroke::new(1.0, p.border));
                    let mut l = ui.new_child(egui::UiBuilder::new().max_rect(left.shrink2(Vec2::new(4.0, 0.0))));
                    l.set_clip_rect(left);
                    self.source_editor(&mut l, Id::new(SOURCE_ID), 700.0);
                    let mut r = ui.new_child(egui::UiBuilder::new().max_rect(right.shrink2(Vec2::new(4.0, 0.0))));
                    r.set_clip_rect(right);
                    self.live_editor(&mut r, Id::new(LIVE_ID), 700.0);
                    ui.advance_cursor_after_rect(full);
                    let hover = ctx.pointer_hover_pos().map(|pos| usize::from(right.contains(pos)));
                    if sync_panes(&mut self.panes, hover) {
                        ctx.request_repaint();
                    }
                }
            }
        });
        if self.toolbar && page.is_positive() {
            self.format_bar(&ctx, page);
        }

        self.screenshot_tick(&ctx);
    }
}

/// `s` made safe for a web address's query.
fn url_encode(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => (b as char).to_string(),
            b' ' => "+".into(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

/// The editor's right-click menu; returns the command picked. Items that need
/// selected text are greyed out without one.
fn editor_context_menu(ui: &mut egui::Ui, on_link: bool, has_sel: bool) -> Option<Cmd> {
    fn entries(ui: &mut egui::Ui, list: Vec<menu::Entry>, has_sel: bool, picked: &mut Option<Cmd>) {
        for e in list {
            match e {
                menu::Entry::Item(cmd, label, keys) | menu::Entry::Check(cmd, label, keys) => {
                    let b = egui::Button::new(label).shortcut_text(menu::shortcut_label(keys));
                    if ui.add_enabled(has_sel || !menu::needs_selection(cmd), b).clicked() {
                        *picked = Some(cmd);
                        ui.close();
                    }
                }
                menu::Entry::Sub(title, inner) => {
                    ui.menu_button(title, |ui| entries(ui, inner, has_sel, picked));
                }
                menu::Entry::Sep => {
                    ui.separator();
                }
            }
        }
    }
    ui.set_min_width(220.0);
    let mut picked = None;
    entries(ui, menu::context_layout(on_link), has_sel, &mut picked);
    picked
}

/// Keeps the selection when the right mouse button goes down on it, so the
/// right-click menu can act on it (the text box would otherwise replace it
/// with a cursor where the button was pressed). `before` is the selection
/// before this frame's input.
fn keep_selection_on_right_click(
    ctx: &egui::Context,
    id: Id,
    o: &mut egui::text_edit::TextEditOutput,
    before: Option<egui::text::CCursorRange>,
    hold: &mut Option<(Id, egui::text::CCursorRange)>,
) {
    use egui::PointerButton::Secondary;
    let (pressed, down, primary) = ctx.input(|i| (i.pointer.button_pressed(Secondary), i.pointer.button_down(Secondary), i.pointer.primary_down()));
    if pressed && o.response.response.hovered() {
        *hold = before.filter(|r| r.primary.index != r.secondary.index).map(|r| (id, r));
    }
    if std::env::var_os("MW_DEBUG").is_some() && (pressed || down || hold.is_some()) {
        eprintln!("right: pressed={pressed} down={down} hovered={} before={:?} hold={:?} now={:?} focus={}", o.response.response.hovered(), before.map(|r| (r.secondary.index.0, r.primary.index.0)), hold.map(|h| (h.1.secondary.index.0, h.1.primary.index.0)), o.cursor_range.map(|r| (r.secondary.index.0, r.primary.index.0)), ctx.memory(|m| m.has_focus(id)));
    }
    if let Some((hid, r)) = *hold {
        if hid == id && !primary {
            let mut st = egui::text_edit::TextEditState::load(ctx, id).unwrap_or_default();
            st.cursor.set_char_range(Some(r));
            st.store(ctx, id);
            o.cursor_range = Some(r);
        }
    }
    if !down && !pressed {
        *hold = None;
    }
}

/// On a right-click in an editor: the char under the pointer, so the menu
/// acts there when it's outside the selection (as on macOS), and the link
/// there, if any.
fn right_click_target(o: &egui::text_edit::TextEditOutput, text: &str, ctx: &egui::Context, id: Id) -> Option<(usize, Option<String>)> {
    if !o.response.response.secondary_clicked() {
        return None;
    }
    let pos = o.response.response.interact_pointer_pos()?;
    let at = o.galley.cursor_from_pos(pos - o.galley_pos).index.0;
    let mut st = egui::text_edit::TextEditState::load(ctx, id).unwrap_or_default();
    let inside = st.cursor.char_range().is_some_and(|r| {
        let (a, b) = (r.primary.index.0.min(r.secondary.index.0), r.primary.index.0.max(r.secondary.index.0));
        a < b && a <= at && at <= b
    });
    if !inside {
        st.cursor.set_char_range(Some(egui::text::CCursorRange::one(egui::text::CCursor::new(at))));
        st.store(ctx, id);
    }
    ctx.memory_mut(|m| m.request_focus(id));
    if std::env::var_os("MW_DEBUG").is_some() { eprintln!("right-click at char {at}: {:?}", live::link_at(text, at)); }
    Some((at, live::link_at(text, at)))
}

/// True when two paths name the same file (resolving links and `..`).
fn same_file(a: &Path, b: &Path) -> bool {
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(x), Ok(y)) => x == y,
        _ => a == b,
    }
}

/// Tab names for these documents: the file name, plus the end of its folder
/// path when another open file has the same name — as many folders as it
/// takes to tell them apart.
fn disambiguate(paths: &[Option<PathBuf>]) -> Vec<String> {
    let name = |p: &Option<PathBuf>| {
        p.as_ref().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "Untitled".into())
    };
    let folders = |p: &PathBuf| -> Vec<String> {
        p.parent().map(|d| d.components().rev().map(|c| c.as_os_str().to_string_lossy().to_string()).collect()).unwrap_or_default()
    };
    paths
        .iter()
        .enumerate()
        .map(|(i, p)| {
            let n = name(p);
            let Some(me) = p else { return n };
            let twins: Vec<&PathBuf> = paths
                .iter()
                .enumerate()
                .filter(|(j, q)| *j != i && name(q).eq_ignore_ascii_case(&n))
                .filter_map(|(_, q)| q.as_ref())
                .filter(|q| *q != me)
                .collect();
            if twins.is_empty() {
                return n;
            }
            let mine = folders(me);
            let others: Vec<Vec<String>> = twins.iter().map(|q| folders(q)).collect();
            // The fewest trailing folders that differ from every twin's.
            let mut k = 1;
            while k < mine.len() && others.iter().any(|o| o.len() >= k && o[..k] == mine[..k]) {
                k += 1;
            }
            let shown: Vec<&str> = mine[..k.min(mine.len())].iter().rev().map(|s| s.trim_start_matches('/')).filter(|s| !s.is_empty()).collect();
            if shown.is_empty() { n } else { format!("{n} — {}", shown.join("/")) }
        })
        .collect()
}

/// How one pane of the side-by-side view is scrolled.
#[derive(Default)]
struct PaneScroll {
    /// Top of every line of the document, in the pane's scrolled content.
    lines: Vec<f32>,
    offset: f32,
    /// Furthest it can scroll.
    max: f32,
    /// The offset last seen or set; a different one means the person scrolled.
    seen: f32,
    /// Scroll here on the next frame (to follow the other pane).
    force: Option<f32>,
}

impl PaneScroll {
    fn record<R>(&mut self, lines: Vec<f32>, sa: &egui::scroll_area::ScrollAreaOutput<R>) {
        self.lines = lines;
        self.offset = sa.state.offset().y;
        self.max = (sa.content_size.y - sa.inner_rect.height()).max(0.0);
    }
}

fn pane_of(id: Id) -> usize {
    usize::from(id == Id::new(LIVE_ID))
}

/// Top of each line of the text (not each wrapped row), measured from `origin`.
fn line_tops(o: &egui::text_edit::TextEditOutput, origin: f32) -> Vec<f32> {
    let top = o.galley_pos.y - origin;
    let mut ys = Vec::new();
    let mut new_line = true;
    for r in &o.galley.rows {
        if new_line {
            ys.push(top + r.min_y());
        }
        new_line = r.ends_with_newline;
    }
    ys
}

/// Where the other pane should be scrolled to show the same line at its top
/// as `off` shows in this one: the line at the top, and how far into it.
fn follow_offset(off: f32, max: f32, from: &[f32], to: &[f32], to_max: f32) -> f32 {
    if max > 0.0 && off >= max - 0.5 {
        return to_max;
    }
    if from.is_empty() || from.len() != to.len() {
        return if max > 0.0 { off / max * to_max } else { 0.0 };
    }
    let i = from.partition_point(|&y| y <= off);
    let y = if i == 0 {
        // Above the first line (the page's top margin).
        off / from[0].max(1.0) * to[0]
    } else if i == from.len() {
        to[i - 1] + (off - from[i - 1])
    } else {
        let frac = (off - from[i - 1]) / (from[i] - from[i - 1]).max(1.0);
        to[i - 1] + frac * (to[i] - to[i - 1])
    };
    y.clamp(0.0, to_max)
}

/// Keeps the two panes of the side-by-side view on the same line: the one the
/// person scrolled leads, the other follows. True when the follower moves.
fn sync_panes(panes: &mut [PaneScroll; 2], hover: Option<usize>) -> bool {
    let moved = |p: &PaneScroll| (p.offset - p.seen).abs() > 0.5;
    let lead = match (moved(&panes[0]), moved(&panes[1])) {
        (true, false) => 0,
        (false, true) => 1,
        (true, true) => hover.unwrap_or(0),
        (false, false) => return false,
    };
    let [a, b] = panes;
    let (l, f) = if lead == 0 { (a, b) } else { (b, a) };
    l.seen = l.offset;
    let y = follow_offset(l.offset, l.max, &l.lines, &f.lines, f.max);
    f.seen = y;
    if (y - f.offset).abs() > 0.5 {
        f.force = Some(y);
        true
    } else {
        false
    }
}

fn main() -> eframe::Result {
    // Exports without opening a window: --export-pdf|--export-docx IN.md OUT
    let all: Vec<String> = std::env::args().collect();
    if let Some(k) = all.iter().position(|a| a == "--export-pdf" || a == "--export-docx") {
        let (Some(input), Some(output)) = (all.get(k + 1), all.get(k + 2)) else {
            eprintln!("usage: markcraft {} IN.md OUT", all[k]);
            std::process::exit(2);
        };
        let input = PathBuf::from(input);
        let md = std::fs::read_to_string(&input).unwrap_or_default();
        let stem = input.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
        let r = if all[k] == "--export-pdf" {
            pdf_export::write(&md, &stem, input.parent(), Path::new(output))
        } else {
            docx_export::write(&md, &stem, input.parent(), Path::new(output))
        };
        if let Err(e) = r {
            eprintln!("export failed: {e}");
            std::process::exit(1);
        }
        return Ok(());
    }
    // Testing aid: --print-test IN.md
    if let Some(k) = all.iter().position(|a| a == "--print-test") {
        std::process::exit(print::cli_test(Path::new(all.get(k + 1).map_or("", |s| s.as_str()))));
    }
    // Testing aid: --agent-test "<agent name>" "<message>"
    if let Some(k) = all.iter().position(|a| a == "--agent-test") {
        let code = agent::cli_test(all.get(k + 1).map_or("", |s| s.as_str()), all.get(k + 2).map_or("Hello", |s| s.as_str()));
        std::process::exit(code);
    }
    let mut args = std::env::args().skip(1);
    let mut shot = None;
    let mut file = None;
    while let Some(a) = args.next() {
        if a == "--screenshot" {
            shot = args.next().map(PathBuf::from);
        } else if a == "--test-env" {
            // Testing aid: --test-env NAME=VALUE (for launches where the
            // environment can't be set, e.g. through Launch Services).
            if let Some((k, v)) = args.next().as_deref().and_then(|kv| kv.split_once('=')) {
                unsafe { std::env::set_var(k, v) };
            }
        } else if !a.starts_with('-') {
            file = Some(PathBuf::from(a));
        }
    }

    // A screenshot check mustn't touch the person's saved assistant sessions.
    agent::NO_SAVE.store(shot.is_some(), std::sync::atomic::Ordering::Relaxed);
    let mut vp = egui::ViewportBuilder::default()
        .with_title("MarkCraft")
        .with_app_id("markcraft")
        .with_inner_size([1120.0, 740.0])
        .with_min_inner_size([560.0, 380.0]);
    // Window / taskbar icon (Windows and Linux; macOS uses the app bundle's icon).
    if let Ok(img) = image::load_from_memory(include_bytes!("../assets/icons/256.png")) {
        let rgba = img.to_rgba8();
        let (width, height) = rgba.dimensions();
        vp = vp.with_icon(Arc::new(egui::IconData { rgba: rgba.into_raw(), width, height }));
    }
    #[cfg(target_os = "macos")]
    {
        // The app draws its own title bar; the window buttons float over it.
        vp = vp.with_fullsize_content_view(true).with_titlebar_shown(false).with_title_shown(false);
    }
    if shot.is_some() || std::env::var_os("MW_IDLE_SECS").is_some() {
        vp = vp.with_active(false);
        #[cfg(target_os = "windows")]
        {
            vp = vp.with_window_level(egui::WindowLevel::AlwaysOnBottom);
        }
    }
    #[allow(unused_mut)]
    let mut options = eframe::NativeOptions { viewport: vp, ..Default::default() };
    #[cfg(target_os = "macos")]
    {
        let quiet = shot.is_some();
        options.event_loop_builder = Some(Box::new(move |b| {
            use winit::platform::macos::EventLoopBuilderExtMacOS;
            b.with_default_menu(false);
            if quiet {
                b.with_activate_ignoring_other_apps(false);
            }
        }));
    }
    // Files double-clicked in Finder arrive as a message, not on the command line.
    #[cfg(target_os = "macos")]
    macos_open::install();
    eframe::run_native("MarkCraft", options, Box::new(move |cc| Ok(Box::new(App::new(cc, file, shot)))))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Shows a text box for one frame and returns its selection afterwards.
    fn frame(ctx: &egui::Context, text: &mut String, id: Id) -> Option<(usize, usize)> {
        let mut out = ctx.run_ui(Default::default(), |ui| {
            egui::CentralPanel::default().show(ui, |ui| {
                egui::TextEdit::multiline(text).id(id).show(ui);
            });
        });
        out.textures_delta.clear();
        egui::text_edit::TextEditState::load(ctx, id)
            .and_then(|s| s.cursor.char_range())
            .map(|r| (r.secondary.index.0, r.primary.index.0))
    }

    #[test]
    fn same_named_files_in_different_folders_get_told_apart() {
        let p = |s: &str| Some(PathBuf::from(s));
        let labels = disambiguate(&[p("/a/docs/README.md"), p("/b/docs/README.md"), p("/a/notes.md"), None, p("/c/site/README.md")]);
        assert_eq!(labels, ["README.md — a/docs", "README.md — b/docs", "notes.md", "Untitled", "README.md — site"]);
        assert_eq!(disambiguate(&[p("/x/one.md"), p("/y/one.md")]), ["one.md — x", "one.md — y"]);
        assert_eq!(disambiguate(&[p("/x/solo.md")]), ["solo.md"]);
    }

    #[test]
    fn side_by_side_panes_follow_each_other_by_line() {
        // Source lines are 20 apart; formatted lines are taller and uneven.
        let src: Vec<f32> = (0..5).map(|i| 24.0 + 20.0 * i as f32).collect();
        let live = vec![44.0, 120.0, 150.0, 300.0, 330.0];
        // Halfway into source line 1 shows halfway into formatted line 1.
        assert_eq!(follow_offset(54.0, 500.0, &src, &live, 800.0), 135.0);
        // ...and back the other way.
        assert_eq!(follow_offset(135.0, 800.0, &live, &src, 500.0), 54.0);
        // At the very bottom both are at the bottom.
        assert_eq!(follow_offset(500.0, 500.0, &src, &live, 800.0), 800.0);
        let mut panes: [PaneScroll; 2] = Default::default();
        panes[0].lines = src;
        panes[1].lines = live;
        panes[0].max = 500.0;
        panes[1].max = 800.0;
        assert!(!sync_panes(&mut panes, None), "nothing scrolled");
        panes[1].offset = 135.0;
        assert!(sync_panes(&mut panes, Some(1)));
        assert_eq!(panes[0].force, Some(54.0), "source follows the formatted pane");
        panes[0].offset = panes[0].force.take().unwrap();
        assert!(!sync_panes(&mut panes, None), "the follower's own move isn't a new scroll");
    }

    #[test]
    fn selection_shrinks_when_focus_leaves_so_we_remember_it() {
        let ctx = egui::Context::default();
        let id = Id::new("t");
        let mut text = "hello world".to_string();
        frame(&ctx, &mut text, id);
        let mut st = egui::text_edit::TextEditState::load(&ctx, id).unwrap_or_default();
        st.cursor.set_char_range(Some(egui::text::CCursorRange::two(
            egui::text::CCursor::new(0),
            egui::text::CCursor::new(5),
        )));
        st.store(&ctx, id);
        ctx.memory_mut(|m| m.request_focus(id));
        let focused = frame(&ctx, &mut text, id);
        assert_eq!(focused, Some((0, 5)), "selection kept while focused");
        // A click on the formatting bar takes focus away...
        ctx.memory_mut(|m| m.surrender_focus(id));
        let after = frame(&ctx, &mut text, id);
        // ...and egui shrinks the selection to its end, which is why the
        // app applies formats to the selection remembered while focused.
        assert_eq!(after, Some((5, 5)));
        let (a, b) = focused.unwrap();
        edit::apply(&mut text, Cmd::Bold, a, b);
        assert_eq!(text, "**hello** world");
    }
}
