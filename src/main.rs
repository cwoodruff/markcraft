#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
#![allow(deprecated)]

mod edit;
mod export;
mod export_more;
mod extras;
mod find;
mod agent;
mod agent_panel;
mod default_app;
mod diagram;
mod discard_gate;
mod docmodel;
mod docx_export;
mod files;
mod git;
mod highlight;
mod instance;
mod line_endings;
mod live;
mod made_here;
mod math;
mod math_memory;
#[cfg(target_os = "macos")]
mod macos_open;
mod menu;
mod paste;
mod pdf_export;
mod print;
mod question;
mod safe_write;
mod spell;
mod themes;
mod titlecase;
mod trash;

use eframe::egui;
use egui::{Align, Align2, Color32, CornerRadius, FontId, Id, Key, Modifiers, Pos2, Rect, Sense, Shape, Stroke, Vec2};
use live::{Deco, Palette};
use menu::Cmd;
use question::ShowBox;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};

const LIVE_ID: &str = "live-editor";
const SOURCE_ID: &str = "source-editor";
/// Closing or quitting that was put off but that the window never took up (it
/// can't be shown, say) doesn't hold up the next try after this long. The
/// recovery drafts are then offered at the next start.
const GIVE_UP: std::time::Duration = std::time::Duration::from_secs(10);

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
    /// Git: changed files, commit, pull and push.
    Changes,
    /// Search every file in the folder.
    Search,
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
            syntax: None,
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
            syntax: None,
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
            syntax: None,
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
    /// Which draft file keeps this document's unsaved changes (0: none yet).
    draft_id: u64,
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

/// Something that may open a box, waiting until all that was typed before it is
/// in its document (see `App::after_typing`).
enum Later {
    /// The tab whose document has this `draft_id`.
    CloseTab(u64),
    Open(PathBuf),
    AllowFolderAccess,
    PickCloneFolder,
    /// What Auto Save couldn't save, and why.
    AutoSaveFailed(String),
    Agent(agent_panel::Action),
}

/// What's typed but not in the document of `tab` yet (`question::typed_ahead`),
/// and the character it will come before.
struct Ahead {
    tab: usize,
    at: usize,
    text: String,
    /// Whether a draft has it.
    written: bool,
}

/// Input from a mouse press on that came after typing, and what came since:
/// each item is for a frame of its own, as it would have been without the typing.
#[derive(Default)]
struct Held {
    frames: std::collections::VecDeque<Vec<egui::Event>>,
    /// How many events that no frame has drawn yet come before them.
    after: usize,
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
    /// The open folder's git repository: branch and changed files.
    git: git::Watcher,
    /// View ▸ Compare with Last Commit, when open.
    compare: Option<Compare>,
    /// The Changes tab: ticks, message, the action under way.
    git_ui: GitUi,
    /// The selection a right-click is keeping (egui drops it on any press).
    right_hold: Option<(Id, egui::text::CCursorRange)>,
    /// Frames the --screenshot picture waited for diagrams.
    shot_waits: u32,
    last_cursor: Option<(Id, usize)>,
    allow_close: bool,
    /// Since when closing waits for input, or for the window to be shown (see `closing`).
    close_waits: Option<std::time::Instant>,
    /// The time of the input eframe has just handed over, and whether any of it
    /// still has to go into the document (see `close_unseen`).
    last_input: (Option<f64>, bool),
    /// Whether some typing wasn't in the document when this frame began.
    typing_waits: bool,
    ahead: Option<Ahead>,
    held: Held,
    later: Vec<Later>,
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
    /// Edit ▸ Find and Replace, the sidebar's Search, Open Quickly.
    find: extras::FindUi,
    search: extras::SearchUi,
    quick: Option<extras::QuickOpen>,
    /// Select these chars once the document just opened is shown (a search result).
    pending_select: Option<(usize, usize)>,
    /// File ▸ Open Recent.
    recent: extras::Recent,
    /// File ▸ Auto Save, and the drafts kept for recovery.
    auto_save: bool,
    drafts: extras::Drafts,
    /// The active document's draft id (see Doc::draft_id).
    draft_id: u64,
    /// Line endings by draft id (see App::set_endings).
    endings: std::collections::HashMap<u64, line_endings::Endings>,
    /// View ▸ Line Numbers in Code Blocks.
    code_lines: bool,
    /// Edit ▸ Spelling and Grammar ▸ Check Spelling While Typing.
    spell_on: bool,
    /// Editor themes (built-in and from the Themes folder), and the formatted
    /// view's and source view's choice by name ("" follows the app's theme).
    themes: Vec<themes::EditorTheme>,
    ed_theme: String,
    src_theme: String,
    /// The editor fonts set up last (formatted, code, source), to notice a change.
    fonts_for: Option<(Vec<String>, Vec<String>, Vec<String>)>,
    spell: spell::Checker,
    /// Files a later copy of MarkCraft handed over (opened from File Explorer
    /// or a file manager while this one runs): each opens in a new tab.
    handed_over: Option<Receiver<PathBuf>>,
    /// Equations ($…$ and $$ blocks), drawn in the background by MathJax.
    equations: math::Equations,
    /// The misspelled word under the pointer when the right-click menu
    /// opened: its range, the word, and the spelling suggestions.
    menu_word: Option<(usize, usize, String, Vec<String>)>,
}

/// The app's fonts, plus the editors' (from their themes): "ed", "ed-bold",
/// "ed-italic", "ed-bolditalic" and "ed-mono" for the formatted view,
/// "src-mono" for the source view. A theme font this computer doesn't have
/// falls back to the app's.
fn setup_fonts(ctx: &egui::Context, ed: Option<&themes::FontFiles>, ed_mono: Option<&themes::FontFiles>, src_mono: Option<&themes::FontFiles>) -> bool {
    use egui::{FontData, FontDefinitions, FontFamily};
    let mut defs = FontDefinitions::default();
    let fallbacks = defs.families.get(&FontFamily::Proportional).cloned().unwrap_or_default();
    let mono_fallbacks = defs.families.get(&FontFamily::Monospace).cloned().unwrap_or_default();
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
    // The editors' fonts.
    let mut load = |name: &str, path: Option<&PathBuf>| -> Option<String> {
        let data = std::fs::read(path?).ok()?;
        defs.font_data.insert(name.into(), Arc::new(FontData::from_owned(data)));
        Some(name.to_string())
    };
    let ed_files: [Option<String>; 4] = match ed {
        Some(f) => [
            load("ed-r", Some(&f.regular)),
            load("ed-b", f.bold.as_ref()),
            load("ed-i", f.italic.as_ref()),
            load("ed-bi", f.bold_italic.as_ref()),
        ],
        None => [None, None, None, None],
    };
    let edm = ed_mono.and_then(|f| load("edm-r", Some(&f.regular)));
    let srcm = src_mono.and_then(|f| load("srcm-r", Some(&f.regular)));
    for (k, fam) in ["ed", "ed-bold", "ed-italic", "ed-bolditalic"].iter().enumerate() {
        // A missing style uses the theme's regular face, else the app's.
        let own = ed_files[k].clone().or_else(|| ed_files[0].clone());
        let app = if *fam == "ed" { FontFamily::Proportional } else { FontFamily::Name(fam.replace("ed-", "").into()) };
        let mut v: Vec<String> = own.into_iter().collect();
        v.extend(defs.families.get(&app).cloned().unwrap_or_default());
        defs.families.insert(FontFamily::Name((*fam).into()), v);
    }
    for (fam, own) in [("ed-mono", edm), ("src-mono", srcm)] {
        let mut v: Vec<String> = own.into_iter().collect();
        v.extend(mono_fallbacks.iter().cloned());
        defs.families.insert(FontFamily::Name(fam.into()), v);
    }
    ctx.set_fonts(defs);
    ok
}

impl App {
    fn new(cc: &eframe::CreationContext<'_>, file: Option<PathBuf>, shot: Option<PathBuf>) -> Self {
        let ctx = &cc.egui_ctx;
        let styled = setup_fonts(ctx, None, None, None);
        #[cfg(target_os = "macos")]
        macos_open::set_context(ctx.clone());
        #[cfg(windows)]
        question::watch(cc);
        live::STYLED_FONTS.store(styled, std::sync::atomic::Ordering::Relaxed);
        let (tx, rx) = channel();

        #[cfg(target_os = "macos")]
        let native = Some(menu::native::NativeMenu::install(ctx.clone(), tx.clone()));

        let dark = cc.egui_ctx.system_theme() == Some(egui::Theme::Dark);
        let mut app = App::blank((tx, rx), dark, shot);
        #[cfg(target_os = "macos")]
        {
            app.native = native;
        }
        app.load_state();
        app.start(file)
    }

    /// A window with one empty page, before the settings are read.
    fn blank((tx, rx): (Sender<Cmd>, Receiver<Cmd>), system_dark: bool, shot: Option<PathBuf>) -> Self {
        App {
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
            system_dark,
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
        git: Default::default(),
        compare: None,
        git_ui: Default::default(),
        right_hold: None,
        shot_waits: 0,
            last_cursor: None,
            allow_close: false,
            close_waits: None,
            last_input: (None, false),
            typing_waits: false,
            ahead: None,
            held: Held::default(),
            later: Vec::new(),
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
            native: None,
            shot,
            frames: 0,
            shot_slot: Arc::new(Mutex::new(None)),
            find: Default::default(),
            search: Default::default(),
            quick: None,
            pending_select: None,
            recent: Default::default(),
            auto_save: false,
            drafts: Default::default(),
            draft_id: 0,
            endings: Default::default(),
            code_lines: false,
            spell_on: true,
            themes: themes::all().0,
            ed_theme: String::new(),
            src_theme: String::new(),
            fonts_for: None,
            spell: Default::default(),
            handed_over: None,
            equations: Default::default(),
            menu_word: None,
        }
    }

    /// Opens what the app was started with.
    fn start(mut self, file: Option<PathBuf>) -> Self {
        let app = &mut self;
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
        // Testing aids: MW_ED_THEME / MW_SRC_THEME pick the editors' themes by name.
        if let Ok(t) = std::env::var("MW_ED_THEME") {
            app.ed_theme = t;
        }
        if let Ok(t) = std::env::var("MW_SRC_THEME") {
            app.src_theme = t;
        }
        if std::env::var_os("MW_CODE_LINES").is_some() {
            app.code_lines = true;
        }
        match std::env::var("MW_THEME").as_deref() {
            Ok("dark") => app.theme = Theme::Dark,
            Ok("paper") => app.theme = Theme::Paper,
            Ok("light") => app.theme = Theme::Light,
            Ok("system") => app.theme = Theme::System,
            _ => {}
        }
        self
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

    /// The editor theme chosen for the formatted view (`source`: the source view), if any.
    fn editor_theme(&self, source: bool) -> Option<&themes::EditorTheme> {
        let name = if source { &self.src_theme } else { &self.ed_theme };
        if name.is_empty() {
            return None;
        }
        self.themes.iter().find(|t| t.name == *name)
    }

    /// An editor's colours: its theme's, or the app's.
    fn ed_pal(&self, source: bool) -> Palette {
        self.editor_theme(source).map(|t| t.pal).unwrap_or_else(|| self.pal())
    }

    /// Sets up the editors' fonts again when their themes ask for others.
    fn refresh_editor_fonts(&mut self, ctx: &egui::Context) {
        let ed = self.editor_theme(false).map(|t| (t.font.clone(), t.mono.clone())).unwrap_or_default();
        let src = self.editor_theme(true).map(|t| t.mono.clone()).unwrap_or_default();
        let want = (ed.0, ed.1, src);
        if self.fonts_for.as_ref() == Some(&want) {
            return;
        }
        let (f, m, s) = (themes::find_font(&want.0), themes::find_font(&want.1), themes::find_font(&want.2));
        let styled = setup_fonts(ctx, f.as_ref(), m.as_ref(), s.as_ref());
        live::STYLED_FONTS.store(styled, std::sync::atomic::Ordering::Relaxed);
        self.fonts_for = Some(want);
    }

    /// The names the Themes ▸ Formatted View / Source View menus list, and the chosen one.
    fn theme_menu(&self, source: bool) -> (Vec<String>, usize) {
        let mut names = vec!["Match App Theme".to_string()];
        names.extend(self.themes.iter().map(|t| t.name.clone()));
        let chosen = if source { &self.src_theme } else { &self.ed_theme };
        let at = if chosen.is_empty() { 0 } else { names.iter().position(|n| n == chosen).unwrap_or(0) };
        (names, at)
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
                "auto_save" => self.auto_save = v == "1",
                "code_lines" => self.code_lines = v == "1",
                "spell" => self.spell_on = v != "0",
                "editor_theme" => self.ed_theme = v.to_string(),
                "source_theme" => self.src_theme = v.to_string(),
                "recent_file" => self.recent.files.push(PathBuf::from(v)),
                "recent_folder" => self.recent.folders.push(PathBuf::from(v)),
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
        s += &format!("auto_save={}\ncode_lines={}\nspell={}\n", self.auto_save as u8, self.code_lines as u8, self.spell_on as u8);
        s += &format!("editor_theme={}\nsource_theme={}\n", self.ed_theme, self.src_theme);
        // Other MarkCraft windows keep their own recent lists: keep theirs too
        // (this window's first).
        let mut files = self.recent.files.clone();
        let mut folders = self.recent.folders.clone();
        if let Ok(old) = std::fs::read_to_string(&p) {
            for l in old.lines() {
                if let Some(v) = l.strip_prefix("recent_file=").map(PathBuf::from).filter(|v| !files.contains(v)) {
                    files.push(v);
                } else if let Some(v) = l.strip_prefix("recent_folder=").map(PathBuf::from).filter(|v| !folders.contains(v)) {
                    folders.push(v);
                }
            }
        }
        files.truncate(extras::RECENT_FILES);
        folders.truncate(extras::RECENT_FOLDERS);
        for f in &files {
            s += &format!("recent_file={}\n", f.display());
        }
        for f in &folders {
            s += &format!("recent_folder={}\n", f.display());
        }
        if let Some(f) = &self.folder {
            s += &format!("folder_flat={}\nfolder={}\n", self.folder_flat as u8, f.display());
        }
        if let Some(dir) = p.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = safe_write::write_if_changed(&p, s);
    }

    // ---------------------------------------------------------------- tabs

    /// Copies the active document back into its tab slot.
    fn stash(&mut self, ctx: &egui::Context) {
        let cursor = self.last_cursor.map(|c| c.1).unwrap_or(0);
        let _ = ctx;
        self.docs[self.active] =
            Doc { text: self.text.clone(), saved_text: self.saved_text.clone(), path: self.path.clone(), cursor, draft_id: self.draft_id };
    }

    fn activate(&mut self, i: usize) {
        let d = self.docs[i].clone();
        self.active = i;
        self.text = d.text;
        self.saved_text = d.saved_text;
        self.path = d.path;
        self.draft_id = d.draft_id;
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
        self.agent_notice(ctx);
        if !self.confirm_discard() {
            return;
        }
        self.draft_leaves(self.active);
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

    /// Whether closing has to ask first. Any other reason to ask belongs here
    /// too, with its question in `closing`.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    fn asks_before_closing(&self) -> bool {
        !self.allow_close && (self.unsaved_count() > 0 || self.discarding() || self.agent.endings_to_put_back())
    }

    /// Closing the window, and quitting on the Mac. This comes after the editor
    /// in `ui`, and waits for input that needs another frame: all that was typed,
    /// pasted or chosen before goes into the document before anything is asked,
    /// saved or closed.
    fn closing(&mut self, ctx: &egui::Context) {
        while let Ok(cmd) = self.cmd_rx.try_recv() {
            self.cmds.push(cmd);
        }
        self.tell_quit(&[]);
        let asked = ctx.input(|i| i.viewport().close_requested()) && !self.allow_close;
        if self.input_waiting(&[]) {
            if asked {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                self.close_waits.get_or_insert_with(std::time::Instant::now);
            }
            ctx.request_repaint();
            return;
        }
        let since = self.close_waits.take();
        let waited = since.is_some();
        // On the Mac, a quit that was put off closes the window too.
        #[cfg(target_os = "macos")]
        let quit = macos_open::take_quit();
        #[cfg(not(target_os = "macos"))]
        let quit = false;
        let closing = (asked || waited || quit) && !self.allow_close;
        // A discard ends first (unless git hangs): it would stop halfway, and
        // what it's about can't be saved until then.
        if closing && self.discarding() && since.is_none_or(|t| t.elapsed() < GIVE_UP) {
            if asked {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            }
            self.close_waits = since.or_else(|| Some(std::time::Instant::now()));
            ctx.request_repaint_after(std::time::Duration::from_millis(50));
            return;
        }
        if closing {
            // What assistants changed since the last check is asked about too.
            self.closed_come_back(ctx);
        }
        // Auto Save: documents that have a file are saved, not asked about.
        // One that can't be is asked about below, with the reason, and so is
        // one whose file has an assistant's change that nobody decided on.
        if closing && self.auto_save {
            self.auto_save_docs(true);
        }
        // Closing with unsaved changes asks first.
        if closing {
            let unsaved = self.unsaved_count();
            if unsaved > 0 {
                // MarkCraft can be ended while it asks.
                self.write_drafts();
            }
            if unsaved == 1 && self.dirty() {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                if self.confirm_discard() {
                    self.allow_close = true;
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            } else if unsaved > 0 {
                // Several tabs have changes: offer to save them all.
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                let question = format!(
                    "{} unsaved changes. Do you want to save before closing?{}{}",
                    if unsaved == 1 { "1 document has".to_string() } else { format!("{unsaved} documents have") },
                    undecided_question(&self.undecided_names(), "Save All"),
                    self.save_problems(0..self.docs.len())
                );
                let close = match self.ask_to_save(question, "Save All") {
                    Answer::Save => self.save_all(ctx).1,
                    Answer::DontSave => true,
                    Answer::Cancel => false,
                };
                if close {
                    self.allow_close = true;
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            } else if quit || waited {
                // Nothing to ask (any more: Auto Save may just have saved everything).
                self.allow_close = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            #[cfg(target_os = "macos")]
            if !self.allow_close && unsaved > 0 {
                macos_open::stayed();
            }
            // The title and the tabs may have changed since they were drawn.
            ctx.request_repaint();
        }
        // Leaving normally: the next start won't offer to recover drafts.
        if self.allow_close || asked && self.unsaved_count() == 0 {
            self.drafts_end();
            self.agent_closing();
        }
    }

    /// Notes, in every frame, what `write_drafts` has to add. It goes where the
    /// cursor is, if the editor has the keyboard.
    fn note_typed_ahead(&mut self, ctx: &egui::Context) {
        let text = question::typed_ahead();
        if !text.is_empty() {
            let written = self.ahead.take().is_some_and(|a| a.written);
            let editor = self.last_cursor.filter(|c| ctx.memory(|m| m.has_focus(c.0)));
            self.ahead = editor.map(|(_, at)| Ahead { tab: self.active, at, text, written });
        } else if !self.typing_waits {
            self.ahead = None; // it has come
        }
    }

    /// Whether the window is being drawn. When it isn't, eframe runs only
    /// `logic`, and egui still has the time of the last frame.
    fn drawn(&self, ctx: &egui::Context) -> bool {
        ctx.input(|i| i.raw.time) == self.last_input.0
    }

    /// A quit on the Mac, before it's answered. An agent may have changed its
    /// file since the last check. With nothing else to do, a window that isn't
    /// drawn puts the line endings back here, and stays where it is. So does
    /// one that never came to ask, when the quit goes through all the same.
    #[cfg(target_os = "macos")]
    fn quit_asked(&mut self, ctx: &egui::Context) {
        if macos_open::take_forced() {
            self.write_drafts();
            self.agent_closing_unasked();
            return;
        }
        self.closed_come_back(ctx);
        self.write_drafts();
        if !self.drawn(ctx) && !self.last_input.1 && self.unsaved_count() == 0 && !self.discarding() && self.agent.endings_to_put_back() {
            self.agent_closing();
            // Also when they couldn't be: that never holds up a quit.
            if self.native.is_some() {
                macos_open::set_ask_first(false, false);
            }
        } else {
            self.tell_quit(&[]);
        }
    }

    /// Closing the window while it isn't drawn (minimized, say): eframe then runs
    /// only `logic`, and closes unless told not to. True when the window has to
    /// be shown first, so that `closing` can ask or save.
    fn close_unseen(&mut self, ctx: &egui::Context) -> bool {
        let waiting = self.last_input.1;
        if self.drawn(ctx) || !ctx.input(|i| i.viewport().close_requested()) {
            return false;
        }
        self.closed_come_back(ctx);
        if self.allow_close || !waiting && self.unsaved_count() == 0 && !self.discarding() {
            self.drafts_end();
            self.agent_closing();
            return false;
        }
        self.write_drafts();
        if self.close_waits.get_or_insert_with(std::time::Instant::now).elapsed() >= GIVE_UP {
            self.agent_closing_unasked();
            return false;
        }
        ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
        true
    }

    /// Whether some input isn't in the document yet: of `events`, which the
    /// editor hasn't had, or queued for the next frame.
    fn input_waiting(&self, events: &[egui::Event]) -> bool {
        !self.cmds.is_empty() || !self.raw_events.is_empty() || self.held.frames.iter().flatten().any(|e| is_typing(e) || is_button(e)) || events.iter().any(is_typing)
    }

    /// Holds back a mouse press that comes after typing, with all that follows
    /// it, and gives it the next frame: a press takes the keyboard from the
    /// editor before the editor has seen that frame's letters, so in one frame
    /// they'd be lost. What comes meanwhile waits its turn. It only joins what
    /// waits when neither has a mouse button: what a press or a release does
    /// depends on where the mouse is, and on the keys held, when its frame ends.
    fn hold_presses(&mut self, events: &mut Vec<egui::Event>) {
        let frames = &mut self.held.frames;
        if !frames.is_empty() {
            // (What wasn't drawn comes again, in front of what's new.)
            let new = events.split_off(self.held.after.min(events.len()));
            if !events.is_empty() {
                frames.push_front(std::mem::take(events));
            }
            match frames.back_mut() {
                Some(last) if !last.iter().chain(&new).any(is_button) => last.extend(new),
                _ if new.is_empty() => {}
                _ => frames.push_back(new),
            }
            *events = frames.pop_front().unwrap_or_default();
        }
        let mut typed = false;
        let press = events.iter().position(|e| {
            typed |= is_typing(e);
            typed && matches!(e, egui::Event::PointerButton { pressed: true, .. })
        });
        if let Some(i) = press {
            frames.push_front(events.split_off(i));
        }
        self.held.after = events.len();
    }

    /// Does what may open a box, once all that was typed before is in its own
    /// document: nothing goes in while a box is open, and Windows may end
    /// MarkCraft then. Like `closing`, this comes after the editor in `ui`, and
    /// waits for input that needs another frame. Not while signing out.
    fn after_typing(&mut self, ctx: &egui::Context) {
        if self.later.is_empty() || question::sign_out() != question::SignOut::No {
            return;
        }
        ctx.request_repaint();
        if self.input_waiting(&[]) {
            return;
        }
        for what in std::mem::take(&mut self.later) {
            match what {
                Later::CloseTab(id) => {
                    if let Some(i) = self.agent_tab(id) {
                        self.close_tab(ctx, i);
                    }
                }
                Later::Open(p) => self.open_file(ctx, &p),
                Later::AllowFolderAccess => self.allow_folder_access(),
                Later::PickCloneFolder => self.pick_clone_folder(),
                Later::Agent(a) => self.agent_act(ctx, a),
                Later::AutoSaveFailed(what) => {
                    let _ = self
                        .message_box()
                        .set_level(rfd::MessageLevel::Error)
                        .set_title("Auto Save couldn't save")
                        .set_description(what)
                        .show_box();
                }
            }
        }
    }

    /// Closes tab `i` after all that was typed before is in its document.
    fn close_tab_later(&mut self, i: usize) {
        let id = if i == self.active { &mut self.draft_id } else { &mut self.docs[i].draft_id };
        if *id == 0 {
            *id = extras::new_draft_id();
        }
        self.later.push(Later::CloseTab(*id));
    }

    /// Opens a file that came from outside: straight away, unless some typing
    /// still has to go into the document in front.
    pub(crate) fn open_when_typed(&mut self, ctx: &egui::Context, p: &Path) {
        if self.last_input.1 || !self.later.is_empty() {
            self.later.push(Later::Open(p.to_path_buf()));
            ctx.request_repaint();
        } else {
            self.open_file(ctx, p);
        }
    }

    /// Tells a quit on the Mac whether it can go ahead.
    fn tell_quit(&self, events: &[egui::Event]) {
        #[cfg(target_os = "macos")]
        if self.native.is_some() {
            macos_open::set_ask_first(self.asks_before_closing(), !self.allow_close && self.input_waiting(events));
        }
        #[cfg(not(target_os = "macos"))]
        let _ = events;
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
                match self.write_tab(i) {
                    Ok(()) => saved += 1,
                    Err(e) => {
                        self.save_failed(i, &e);
                        errors.push(format!("{}: {e}", p.display()));
                    }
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
            let _ = self.message_box()
                .set_level(rfd::MessageLevel::Error)
                .set_title("Some documents couldn't be saved")
                .set_description(errors.join("\n"))
                .show_box();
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
            Ok(raw) => {
                let t = line_endings::plain(&raw).into_owned();
                self.draft_leaves(self.active);
                self.draft_id = self.draft_id_again(p, &t);
                self.text = t.clone();
                self.saved_text = t;
                self.path = Some(p.to_path_buf());
                self.endings_of_file(self.active, p, &raw);
                self.recent.note_file(p);
                self.save_state();
                self.show_folder_of(p);
                self.scroll_sidebar = true;
                self.reset_editors = true;
                self.last_selection = None;
            }
            Err(e) => {
                let _ = self.message_box()
                    .set_level(rfd::MessageLevel::Error)
                    .set_title("Couldn't open the file")
                    .set_description(format!("{}\n\n{e}", p.display()))
                    .show_box();
            }
        }
    }

    /// Writes the document in front to this file, which becomes its own.
    fn write_to(&mut self, p: &Path) -> std::io::Result<()> {
        self.write_doc(self.active, p)?;
        self.draft_left_behind(p);
        self.saved_text = self.text.clone();
        self.save_worked(self.active);
        self.saved_in_folder_of(p);
        self.recent.note_file(p);
        self.path = Some(p.to_path_buf());
        if self.folder.is_some() {
            self.rescan();
        }
        self.git.refresh();
        self.draft_saved(self.active);
        Ok(())
    }

    /// Writes the document in tab `i` (not the one in front) to its file.
    fn write_tab(&mut self, i: usize) -> std::io::Result<()> {
        if let Some(p) = self.docs[i].path.clone() {
            self.write_doc(i, &p)?;
            self.docs[i].saved_text = self.docs[i].text.clone();
            self.save_worked(i);
            self.saved_in_folder_of(&p);
            self.draft_saved(i);
        }
        Ok(())
    }

    fn save_to(&mut self, p: PathBuf) -> bool {
        match self.write_to(&p) {
            Ok(()) => true,
            Err(e) => {
                if self.path.as_ref() == Some(&p) {
                    self.save_failed(self.active, &e);
                }
                let _ = self.message_box()
                    .set_level(rfd::MessageLevel::Error)
                    .set_title("Couldn't save the file")
                    .set_description(format!("{}\n\n{e}", p.display()))
                    .show_box();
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
        let mut d = self.file_dialog().add_filter("Markdown", &["md", "markdown"]).set_file_name("Untitled.md");
        if let Some(dir) = self.path.as_ref().and_then(|p| p.parent()).or(self.folder.as_deref()) {
            d = d.set_directory(dir);
        }
        #[cfg(test)]
        if self.drafts.answer.is_some() {
            return self.drafts.save_as.clone().is_some_and(|p| self.save_to(p));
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
        let question = format!(
            "Do you want to save the changes you made to “{}”?{}{}",
            name.unwrap_or_else(|| "Untitled".into()),
            undecided_question(&vec![String::new(); usize::from(self.agent_undecided(self.active))], "Save"),
            self.save_problems(self.active..self.active + 1)
        );
        match self.ask_to_save(question, "Save") {
            Answer::Save => self.save(),
            Answer::DontSave => true,
            Answer::Cancel => false,
        }
    }

    /// The unsaved documents whose file has an assistant's change that nobody decided on.
    fn undecided_names(&self) -> Vec<String> {
        (0..self.docs.len()).filter(|&i| self.agent_undecided(i)).map(|i| self.tab_info(i)).filter(|t| t.1).map(|t| t.0).collect()
    }

    /// A message box to fill in and show, with the drafts brought up to date:
    /// nothing can be written while it's open, and Windows may end MarkCraft
    /// then (signing out). Every box and dialog that a queued command didn't
    /// open starts here or in `file_dialog`; `ui` does the same before a command.
    pub(crate) fn message_box(&mut self) -> rfd::MessageDialog {
        self.write_drafts();
        rfd::MessageDialog::new()
    }

    /// The same for a window that asks for a file or a folder.
    fn file_dialog(&mut self) -> rfd::FileDialog {
        self.write_drafts();
        rfd::FileDialog::new()
    }

    /// The "Save changes?" question; `save` is the label of its first button.
    fn ask_to_save(&mut self, question: String, save: &str) -> Answer {
        let dialog = self.message_box();
        #[cfg(test)]
        if let Some(answer) = self.drafts.answer {
            self.drafts.asked.push(question);
            return answer;
        }
        let r = dialog
            .set_title("Save changes?")
            .set_description(question)
            .set_buttons(rfd::MessageButtons::YesNoCancelCustom(save.into(), "Don't Save".into(), "Cancel".into()))
            .show_box();
        match r {
            rfd::MessageDialogResult::Yes => Answer::Save,
            rfd::MessageDialogResult::No => Answer::DontSave,
            rfd::MessageDialogResult::Custom(s) if s == save => Answer::Save,
            rfd::MessageDialogResult::Custom(s) if s == "Don't Save" => Answer::DontSave,
            _ => Answer::Cancel,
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
        self.agent_notice(ctx);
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
                if let Some(chosen) = d.save_file() {
                    let (p, made) = make_document(chosen);
                    match made {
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
                            let why = if e.kind() == std::io::ErrorKind::AlreadyExists {
                                "A file with this name already exists, and it hasn't been changed. Choose another name, or open that file instead.".to_string()
                            } else {
                                e.to_string()
                            };
                            let _ = rfd::MessageDialog::new()
                                .set_level(rfd::MessageLevel::Error)
                                .set_title("Couldn't create the document")
                                .set_description(format!("{}\n\n{why}", p.display()))
                                .show_box();
                        }
                    }
                }
            }
            Cmd::CloseTab => self.close_tab(ctx, self.active),
            Cmd::NextTab => self.switch_tab(ctx, (self.active + 1) % self.docs.len()),
            Cmd::PrevTab => self.switch_tab(ctx, (self.active + self.docs.len() - 1) % self.docs.len()),
            Cmd::Welcome => {
                let doc = Doc { text: WELCOME.into(), saved_text: WELCOME.into(), path: None, cursor: 0, draft_id: 0 };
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
                    self.recent.note_folder(&dir);
                    self.set_folder(dir);
                }
            }
            Cmd::CloseFolder => self.close_folder(ctx),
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
                    .show_box();
            }
            Cmd::MakeDefault => {
                let (level, title, text) = match default_app::make_default() {
                    Ok(msg) => (rfd::MessageLevel::Info, "MarkCraft and Markdown files", msg),
                    Err(e) => (rfd::MessageLevel::Warning, "Couldn't make MarkCraft the default", e),
                };
                let _ = rfd::MessageDialog::new().set_level(level).set_title(title).set_description(text).show_box();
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
            Cmd::CompareWithHead => self.open_compare(),
            Cmd::FileHistory => self.open_history(),
            Cmd::CloneRepo => {
                let parent = self
                    .folder
                    .as_ref()
                    .and_then(|f| f.parent().map(Path::to_path_buf))
                    .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join("Documents")))
                    .unwrap_or_default();
                self.git_ui.clone = Some(CloneUi { url: String::new(), parent });
            }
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
                                .show_box();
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
                    match safe_write::write(&p, html) {
                        Ok(()) => self.flash(ctx, "Exported as HTML"),
                        Err(e) => self.flash(ctx, format!("Export failed: {e}")),
                    }
                }
            }
            // ── Export as EPUB / LaTeX / RTF / Image (src/export_more.rs) ──
            Cmd::ExportEpub | Cmd::ExportLatex | Cmd::ExportRtf | Cmd::ExportImage => {
                let stem = self
                    .path
                    .as_ref()
                    .and_then(|p| p.file_stem())
                    .map(|s| s.to_string_lossy().to_string())
                    .unwrap_or_else(|| "Untitled".into());
                let (kind, ext) = match cmd {
                    Cmd::ExportEpub => ("EPUB", "epub"),
                    Cmd::ExportLatex => ("LaTeX", "tex"),
                    Cmd::ExportRtf => ("RTF", "rtf"),
                    _ => ("Image", "png"),
                };
                let mut d = rfd::FileDialog::new().add_filter(kind, &[ext]).set_file_name(format!("{stem}.{ext}"));
                if let Some(dir) = self.path.as_ref().and_then(|p| p.parent()) {
                    d = d.set_directory(dir);
                }
                if let Some(p) = d.save_file() {
                    let base = self.path.as_ref().and_then(|p| p.parent().map(Path::to_path_buf)).or_else(|| self.folder.clone());
                    let bytes = match cmd {
                        Cmd::ExportEpub => export_more::to_epub(&self.text, &stem, base.as_deref()),
                        Cmd::ExportLatex => Ok(export_more::to_latex(&self.text, &stem).into_bytes()),
                        Cmd::ExportRtf => Ok(export_more::to_rtf(&self.text, base.as_deref()).into_bytes()),
                        _ => export_more::to_png(&self.text, base.as_deref()),
                    };
                    match bytes.and_then(|b| safe_write::write(&p, b).map_err(|e| e.to_string())) {
                        Ok(()) => self.flash(ctx, format!("Exported as {kind}")),
                        Err(e) => {
                            let _ = rfd::MessageDialog::new()
                                .set_level(rfd::MessageLevel::Error)
                                .set_title("Export failed")
                                .set_description(e)
                                .show_box();
                        }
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
                if !self.other_field_focused(ctx) {
                    self.focus_editor(ctx);
                }
                self.raw_events.push(egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: m });
                ctx.request_repaint();
            }
            Cmd::Cut | Cmd::Copy => {
                if !self.other_field_focused(ctx) {
                    self.focus_editor(ctx);
                }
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
                // A search box or message field takes plain text.
                if self.other_field_focused(ctx) {
                    if let Some(t) = paste::plain_from_clipboard() {
                        self.raw_events.push(egui::Event::Paste(t));
                        ctx.request_repaint();
                    }
                    return;
                }
                if let Some(t) = got {
                    self.focus_editor(ctx);
                    self.raw_events.push(egui::Event::Paste(t));
                    ctx.request_repaint();
                } else if cmd != Cmd::PastePlain && self.paste_picture(ctx) {
                    // A screenshot or picture file went in beside the document.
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
            Cmd::ShowChanges => {
                self.sidebar = true;
                self.tab = Tab::Changes;
                self.git.refresh();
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
            Cmd::Find => self.open_find(ctx, false),
            Cmd::FindReplace => self.open_find(ctx, true),
            Cmd::FindNext => self.find_step(ctx, true),
            Cmd::FindPrev => self.find_step(ctx, false),
            Cmd::SearchFolder => self.open_search(ctx),
            Cmd::QuickOpen => self.open_quickly(),
            Cmd::OpenRecent(n) => self.open_recent(ctx, n as usize),
            Cmd::ClearRecent => {
                self.recent = Default::default();
                // Clear the saved list too, so other windows' entries don't come back.
                if let Some(p) = state_path().filter(|_| self.shot.is_none()) {
                    if let Ok(old) = std::fs::read_to_string(&p) {
                        let kept: String = old.lines().filter(|l| !l.starts_with("recent_")).map(|l| format!("{l}\n")).collect();
                        let _ = safe_write::write_if_changed(&p, kept);
                    }
                }
                self.save_state();
            }
            Cmd::ToggleAutoSave => {
                self.auto_save = !self.auto_save;
                self.save_state();
                self.flash(ctx, if self.auto_save { "Auto Save is on: documents save a few seconds after you stop typing" } else { "Auto Save is off" });
            }
            Cmd::RecoverDrafts => self.open_drafts(),
            Cmd::ToggleSpell => {
                self.spell_on = !self.spell_on;
                self.save_state();
            }
            Cmd::ToggleCodeLineNumbers => {
                self.code_lines = !self.code_lines;
                self.save_state();
            }
            Cmd::InsertImageFile => self.pick_picture(ctx),
            Cmd::FormattedTheme(i) | Cmd::SourceTheme(i) => {
                let source = matches!(cmd, Cmd::SourceTheme(_));
                let name = if i == 0 { String::new() } else { self.themes.get(i as usize - 1).map(|t| t.name.clone()).unwrap_or_default() };
                if source {
                    self.src_theme = name;
                } else {
                    self.ed_theme = name;
                }
                self.save_state();
                #[cfg(target_os = "macos")]
                if let Some(n) = &self.native {
                    n.refresh_themes();
                }
            }
            Cmd::OpenThemesFolder => {
                if let Some(dir) = themes::themes_dir() {
                    let _ = std::fs::create_dir_all(&dir);
                    let has_any = std::fs::read_dir(&dir).map(|rd| rd.flatten().any(|e| e.path().extension().is_some_and(|x| x == "json"))).unwrap_or(false);
                    if !has_any {
                        let _ = std::fs::write(dir.join("My Theme.json"), themes::EXAMPLE);
                    }
                    open_in_file_manager(&dir);
                    self.flash(ctx, "Add or change a theme's .json file there, then choose Themes ▸ Reload Themes");
                }
            }
            Cmd::ReloadThemes => {
                let (list, problems) = themes::all();
                self.themes = list;
                self.fonts_for = None;
                #[cfg(target_os = "macos")]
                if let Some(n) = &self.native {
                    n.refresh_themes();
                }
                if problems.is_empty() {
                    self.flash(ctx, format!("{} editor themes", self.themes.len()));
                } else {
                    let _ = rfd::MessageDialog::new()
                        .set_level(rfd::MessageLevel::Warning)
                        .set_title("Some themes couldn't be read")
                        .set_description(problems.join("\n\n"))
                        .show_box();
                }
            }
            Cmd::NewWindow => {
                // Another MarkCraft, on its own: it doesn't take files meant for this one.
                let r = std::env::current_exe().and_then(|exe| std::process::Command::new(exe).arg("--new-window").spawn());
                if let Err(e) = r {
                    self.flash(ctx, format!("Couldn't open a new window: {e}"));
                }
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

    /// File ▸ Close Folder: closes the folder's open documents too (asking
    /// about unsaved changes; Cancel keeps the folder and the rest open).
    fn close_folder(&mut self, ctx: &egui::Context) {
        if let Some(dir) = self.folder.clone() {
            let dir = dir.canonicalize().unwrap_or(dir);
            let inside = |p: &Option<PathBuf>| p.as_ref().is_some_and(|p| p.canonicalize().unwrap_or_else(|_| p.clone()).starts_with(&dir));
            let original = self.path.clone();
            let mut i = self.docs.len();
            while i > 0 {
                i -= 1;
                let path = if i == self.active { self.path.clone() } else { self.docs[i].path.clone() };
                if !inside(&path) {
                    continue;
                }
                self.switch_tab(ctx, i);
                self.agent_notice(ctx);
                if !self.confirm_discard() {
                    return;
                }
                self.draft_leaves(self.active);
                self.docs.remove(self.active);
                if self.docs.is_empty() {
                    self.docs.push(Doc::default());
                }
                let next = self.active.min(self.docs.len() - 1);
                self.activate(next);
            }
            // Back to the tab that was in front, if it's still open.
            if let Some(k) = (0..self.docs.len()).find(|&k| self.docs[k].path == original && original.is_some()) {
                self.switch_tab(ctx, k);
            }
        }
        self.folder = None;
        self.tree = None;
    }

    /// A text box other than the editor has the keyboard (a search box, the
    /// commit message…), so Edit-menu actions go there.
    fn other_field_focused(&self, ctx: &egui::Context) -> bool {
        let ids = [Id::new(LIVE_ID), Id::new(SOURCE_ID)];
        ctx.memory(|m| m.focused()).is_some_and(|f| !ids.contains(&f))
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
            Cmd::ToggleAutoSave => self.auto_save,
            Cmd::ToggleSpell => self.spell_on,
            Cmd::ToggleCodeLineNumbers => self.code_lines,
            _ => false,
        }
    }

    fn apply_theme(&mut self, ctx: &egui::Context) {
        self.refresh_editor_fonts(ctx);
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
            Tab::Changes => "CHANGES".to_string(),
            Tab::Search => "SEARCH".to_string(),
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
                ("Changes", Cmd::ShowChanges),
                ("Search", Cmd::SearchFolder),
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
            Tab::Changes => self.changes_ui(ui),
            Tab::Search => self.search_ui(ui),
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
                        self.later.push(Later::AllowFolderAccess);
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
            let git = &self.git;
            let mark = |path: &Path| {
                git.mark(path).map(|m| {
                    let color = match m {
                        git::Mark::Modified => Color32::from_rgb(0xc2, 0x7c, 0x0e),
                        git::Mark::New => Color32::from_rgb(0x2f, 0x9e, 0x44),
                        git::Mark::Conflict => Color32::from_rgb(0xd0, 0x3a, 0x2f),
                    };
                    (m.letter(), color, m.describe())
                })
            };
            clicked = files::articles_ui(ui, &folder, self.path.as_deref(), &p, std::mem::take(&mut self.scroll_sidebar), &mark);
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
        let picked = self
            .file_dialog()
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
        if std::fs::File::create_new(&path).is_ok() {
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
        let mut after_name = name_r.right();
        if self.dirty() {
            let r = ui.painter().text(Pos2::new(name_r.right() + 6.0, cy), Align2::LEFT_CENTER, "— Edited", FontId::proportional(12.0), p.muted);
            after_name = r.right();
        }
        // The git branch of the open folder: a small branch sign and its name.
        if let Some(repo) = self.git.repo.as_ref() {
            let x0 = after_name + 16.0;
            let c = p.muted;
            let st = Stroke::new(1.2, c);
            let (top, bot, side) = (Pos2::new(x0 + 3.0, cy - 5.0), Pos2::new(x0 + 3.0, cy + 5.0), Pos2::new(x0 + 10.0, cy - 3.0));
            ui.painter().line_segment([top, bot], st);
            ui.painter().line_segment([side, Pos2::new(x0 + 3.0, cy + 2.5)], st);
            for pt in [top, bot, side] {
                ui.painter().circle_filled(pt, 2.0, c);
            }
            let tr = ui.painter().text(Pos2::new(x0 + 16.0, cy), Align2::LEFT_CENTER, &repo.branch, FontId::proportional(12.0), c);
            let hit = Rect::from_min_max(Pos2::new(x0 - 2.0, cy - 9.0), Pos2::new(tr.right() + 2.0, cy + 9.0));
            let changed = repo.marks.len();
            let tip = format!(
                "Git branch of {}\n{}\nClick to see the changes",
                repo.root.display(),
                match changed {
                    0 => "No changes since the last commit".to_string(),
                    1 => "1 changed file".to_string(),
                    n => format!("{n} changed files"),
                }
            );
            if ui.interact(hit, Id::new("git-branch"), Sense::click()).on_hover_text(tip).clicked() {
                self.cmds.push(if self.sidebar && self.tab == Tab::Changes { Cmd::ShowFiles } else { Cmd::ShowChanges });
            }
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
            self.close_tab_later(i);
        } else if let Some(i) = switch {
            self.switch_tab(&ctx, i);
        }
    }

    /// The floating formatting pill at the bottom of the page.
    fn format_bar(&mut self, ctx: &egui::Context, area: Rect) {
        // It floats above everything, so it hides while a git window is open over the page.
        if self.git_ui.history.is_some() || self.git_ui.clone.is_some() {
            return;
        }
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
        let p = self.ed_pal(false);
        paint_editor_ground(ui, &p, self.pal().bg);
        self.handle_enter(ui.ctx(), id);
        let mermaid = live::mermaid_ranges(&self.text);
        self.step_over_diagrams(ui.ctx(), id, &mermaid);
        let focused = ui.ctx().memory(|m| m.has_focus(id));
        // The line whose Markdown marks show. While text is selected it stays
        // the line the selection started on: following the moving end made
        // each line it crossed open and close, so the page jumped about.
        let cursor = if focused {
            egui::text_edit::TextEditState::load(ui.ctx(), id)
                .and_then(|s| s.cursor.char_range())
                .map(|r| if r.primary.index != r.secondary.index { r.secondary.index.0 } else { r.primary.index.0 })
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
        // Equations: start drawing new ones, show the finished ones.
        let wanted = live::math_items(&self.text);
        self.equations.update(ui.ctx(), &wanted, self.size, [p.text.r(), p.text.g(), p.text.b()]);
        let mut math_views = std::collections::HashMap::new();
        let mut math_tex: std::collections::HashMap<(String, bool), egui::TextureId> = std::collections::HashMap::new();
        for (tex, display) in &wanted {
            let v = match self.equations.get(tex, *display) {
                math::State::Ready { tex: t, size, depth } => {
                    math_tex.insert((tex.clone(), *display), t.id());
                    live::MathView { size: Some(*size), depth: *depth, msg: None }
                }
                math::State::Drawing => continue,
                math::State::Failed(e) => live::MathView { size: None, depth: 0.0, msg: Some(e.clone()) },
            };
            math_views.insert((tex.clone(), *display), v);
        }
        let opts = live::Opts {
            cursor,
            focus: self.focus_mode && focused,
            size: self.size,
            pal: p,
            wrap: 600.0,
            images,
            diagrams: Arc::new(views),
            code_lines: self.code_lines,
            math: Arc::new(math_views),
        };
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
        let find_hits: Vec<(usize, usize)> = if self.find.open { self.find.hits.clone() } else { Vec::new() };
        let find_cur = self.find.current;
        let typing_at = if ui.ctx().memory(|m| m.has_focus(id)) { self.last_cursor.filter(|c| c.0 == id).map(|c| c.1) } else { None };
        // Misspelled words, except the one being typed.
        let squiggles: Vec<(usize, usize)> = if self.spell_on && spell::available() {
            self.spell.ranges().iter().copied().filter(|&(a, b)| typing_at.is_none_or(|c| c < a || c > b)).collect()
        } else {
            Vec::new()
        };
        let mut menu_word = self.menu_word.clone();
        let mut spell_pick: Option<SpellPick> = None;
        let spell_on = self.spell_on && spell::available();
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
        let mut toc_jump: Option<usize> = None;
        let pane = pane_of(id);
        let mut area = egui::ScrollArea::vertical().id_salt(("scroll", id)).auto_shrink([false, false]);
        if let Some(y) = self.panes[pane].force.take() {
            area = area.vertical_scroll_offset(y);
        }
        let mut line_ys = Vec::new();
        let mut auto_step = 0.0;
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
                auto_step = autoscroll_while_selecting(ui, &o);
                if std::env::var_os("MW_DEBUG_DRAG").is_some() {
                    let r = o.cursor_range.map(|r| (r.secondary.index.0, r.primary.index.0));
                    eprintln!("page height {:.0} selection {r:?} dragged {}", o.galley.rect.height(), o.response.response.dragged());
                }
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
                // Table-of-contents entries: where each is, and its heading's char.
                let mut toc_links: Vec<(Rect, usize)> = Vec::new();
                let mut math_pics: Vec<(egui::TextureId, Rect, Color32)> = Vec::new();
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
                        Deco::Toc { at, ref entries, top, row, size, dim } => {
                            let y0 = rect_of(at).top() + top;
                            let c = if dim { p.accent.gamma_multiply(0.4) } else { p.accent };
                            if entries.is_empty() {
                                over.push((Pos2::new(left, y0), Align2::LEFT_TOP, "Table of contents: add headings to fill it".into(), FontId::proportional(size), p.faint));
                            }
                            let min = entries.iter().map(|e| e.0).min().unwrap_or(1);
                            for (k, (level, title, head)) in entries.iter().enumerate() {
                                // Typora indents each level by 2em and bolds the top one.
                                let x = left + (level - min) as f32 * 2.0 * size;
                                let y = y0 + k as f32 * row + (row - size) / 2.0;
                                let font = if *level == min && live::STYLED_FONTS.load(std::sync::atomic::Ordering::Relaxed) {
                                    FontId::new(size, egui::FontFamily::Name("bold".into()))
                                } else {
                                    FontId::proportional(size)
                                };
                                let g = ui.painter().layout_no_wrap(title.clone(), font.clone(), c);
                                toc_links.push((Rect::from_min_size(Pos2::new(x, y - 2.0), Vec2::new(g.size().x, size + 4.0)), *head));
                                over.push((Pos2::new(x, y), Align2::LEFT_TOP, title.clone(), font, c));
                            }
                        }
                        Deco::Math { at, ref tex, display, size, depth, pad, dim } => {
                            if let Some(t) = math_tex.get(&(tex.clone(), display)) {
                                let r = rect_of(at);
                                let rect = if display {
                                    Rect::from_min_size(Pos2::new(left + ((col - size[0]) / 2.0).max(0.0), r.top() + pad), Vec2::new(size[0], size[1]))
                                } else {
                                    // Sit the equation on the text's baseline.
                                    let base = r.center().y + opts.size * 0.36;
                                    Rect::from_min_size(Pos2::new(r.left() + 1.0, base + depth - size[1]), Vec2::new(size[0], size[1]))
                                };
                                let tint = if dim { Color32::from_white_alpha(70) } else { Color32::WHITE };
                                math_pics.push((*t, rect, tint));
                            }
                        }
                        Deco::LineNo { at, n, size, dim } => {
                            // CodeMirror's gutter: `.CodeMirror-linenumber { color: #999; text-align: right }`.
                            let r = rect_of(at);
                            let c = Color32::from_gray(if p.dark { 110 } else { 153 });
                            let c = if dim { c.gamma_multiply(0.4) } else { c };
                            let fs = (size * 0.9).round();
                            over.push((Pos2::new(r.left() - 10.0, r.center().y), Align2::RIGHT_CENTER, n.to_string(), FontId::monospace(fs), c));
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
                if !find_hits.is_empty() {
                    under.extend(extras::hit_shapes(&o, &find_hits, find_cur, ui.clip_rect(), p.dark));
                }
                ui.painter().set(bg, Shape::Vec(under));
                for (tex, r) in pictures {
                    let uv = Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0));
                    ui.painter().image(tex, r, uv, Color32::WHITE);
                }
                for (tex, r, tint) in math_pics {
                    ui.painter().image(tex, r, Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), tint);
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
                // A click on a table-of-contents entry goes to that heading.
                if let Some(pos) = ui.input(|i| i.pointer.hover_pos()) {
                    if let Some(&(_, head)) = toc_links.iter().find(|t| t.0.contains(pos)) {
                        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                        if o.response.response.clicked() {
                            toc_jump = Some(head);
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
                if let Some((at, link)) = right_click_target(&o, text.as_str(), ui.ctx(), id) {
                    menu_link = link;
                    menu_word = if spell_on { self.spell.word_at(text.as_str(), at).map(|(a, b, w)| (a, b, w.clone(), spell::suggestions(&w))) } else { None };
                }
                if !squiggles.is_empty() {
                    ui.painter().extend(extras::squiggle_shapes(&o, &squiggles, ui.clip_rect()));
                }
                o.response.response.context_menu(|ui| {
                    if let Some(w) = &menu_word {
                        spell_pick = spelling_menu(ui, w);
                    }
                    menu_pick = editor_context_menu(ui, menu_link.is_some(), has_sel);
                });
                out = Some(o);
            });
            ui.add_space((ui.clip_rect().height() * if typewriter { 0.5 } else { 0.15 }).max(80.0));
        });
        self.panes[pane].record(line_ys, &sa);
        if auto_step != 0.0 {
            let max = (sa.content_size.y - sa.inner_rect.height()).max(0.0);
            self.panes[pane].force = Some((sa.state.offset().y + auto_step).clamp(0.0, max));
        }
        self.menu_link = menu_link;
        self.menu_word = menu_word;
        if let Some(pick) = spell_pick {
            self.spell_apply(ui.ctx(), pick);
        }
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
        if let Some(at) = toc_jump {
            self.select_range(ui.ctx(), at, at, true);
            self.scroll_to = Some((id, at, Align::TOP));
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
        let p = self.ed_pal(true);
        paint_editor_ground(ui, &p, self.pal().bg);
        self.handle_enter(ui.ctx(), id);
        let size = (self.size * 0.875).round();
        let mut layouter = |ui: &egui::Ui, buf: &dyn egui::TextBuffer, wrap: f32| {
            let mut job = live::source_layout(buf.as_str(), size, &p);
            job.wrap.max_width = wrap;
            ui.ctx().fonts_mut(|f| f.layout_job(job))
        };
        let scroll_to = self.scroll_to.filter(|s| s.0 == id);
        let typewriter = self.typewriter;
        let find_hits: Vec<(usize, usize)> = if self.find.open { self.find.hits.clone() } else { Vec::new() };
        let find_cur = self.find.current;
        let typing_at = if ui.ctx().memory(|m| m.has_focus(id)) { self.last_cursor.filter(|c| c.0 == id).map(|c| c.1) } else { None };
        // Misspelled words, except the one being typed.
        let squiggles: Vec<(usize, usize)> = if self.spell_on && spell::available() {
            self.spell.ranges().iter().copied().filter(|&(a, b)| typing_at.is_none_or(|c| c < a || c > b)).collect()
        } else {
            Vec::new()
        };
        let mut menu_word = self.menu_word.clone();
        let mut spell_pick: Option<SpellPick> = None;
        let spell_on = self.spell_on && spell::available();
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
        let mut auto_step = 0.0;
        let sa = area.show(ui, |ui| {
            let origin = ui.max_rect().top();
            let avail = ui.available_width();
            let col = (avail - 48.0).clamp(200.0, max_col);
            let side = ((avail - col) / 2.0).max(0.0);
            ui.add_space(24.0);
            ui.horizontal_top(|ui| {
                ui.add_space(side);
                let min_h = (ui.clip_rect().height() - 60.0).max(100.0);
                let bg = ui.painter().add(Shape::Noop);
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
                auto_step = autoscroll_while_selecting(ui, &o);
                if std::env::var_os("MW_DEBUG_DRAG").is_some() {
                    let r = o.cursor_range.map(|r| (r.secondary.index.0, r.primary.index.0));
                    eprintln!("page height {:.0} selection {r:?} dragged {}", o.galley.rect.height(), o.response.response.dragged());
                }
                let gp = o.galley_pos.to_vec2();
                let rect_of = |c: usize| o.galley.pos_from_cursor(egui::text::CCursor::new(c)).translate(gp);
                if !find_hits.is_empty() {
                    ui.painter().set(bg, Shape::Vec(extras::hit_shapes(&o, &find_hits, find_cur, ui.clip_rect(), p.dark)));
                }
                if let Some((_, at, align)) = scroll_to {
                    ui.scroll_to_rect(rect_of(at).expand(20.0), Some(align));
                } else if typewriter && o.response.response.has_focus() {
                    if let Some(r) = o.cursor_range {
                        ui.scroll_to_rect(rect_of(r.primary.index.0), Some(Align::Center));
                    }
                }
                line_ys = line_tops(&o, origin);
                keep_selection_on_right_click(ui.ctx(), id, &mut o, sel_before, &mut right_hold);
                if let Some((at, link)) = right_click_target(&o, text.as_str(), ui.ctx(), id) {
                    menu_link = link;
                    menu_word = if spell_on { self.spell.word_at(text.as_str(), at).map(|(a, b, w)| (a, b, w.clone(), spell::suggestions(&w))) } else { None };
                }
                if !squiggles.is_empty() {
                    ui.painter().extend(extras::squiggle_shapes(&o, &squiggles, ui.clip_rect()));
                }
                o.response.response.context_menu(|ui| {
                    if let Some(w) = &menu_word {
                        spell_pick = spelling_menu(ui, w);
                    }
                    menu_pick = editor_context_menu(ui, menu_link.is_some(), has_sel);
                });
                out = Some(o);
            });
            ui.add_space((ui.clip_rect().height() * if typewriter { 0.5 } else { 0.15 }).max(80.0));
        });
        self.panes[pane].record(line_ys, &sa);
        if auto_step != 0.0 {
            let max = (sa.content_size.y - sa.inner_rect.height()).max(0.0);
            self.panes[pane].force = Some((sa.state.offset().y + auto_step).clamp(0.0, max));
        }
        self.menu_link = menu_link;
        self.menu_word = menu_word;
        if let Some(pick) = spell_pick {
            self.spell_apply(ui.ctx(), pick);
        }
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
            let range = egui::text::CCursorRange::one(egui::text::CCursor::new(at));
            st.cursor.set_char_range(Some(range));
            // What the assistant changed while this tab was in the background
            // can be undone here.
            let mut undo = st.undoer();
            for (_, before) in self.agent.undo.iter().filter(|u| u.0 == self.draft_id) {
                undo.add_undo(&(range, before.clone()));
            }
            st.set_undoer(undo);
            st.store(ctx, id);
            self.scroll_to = Some((id, 0, Align::TOP));
        }
        let front = self.draft_id;
        self.agent.undo.retain(|u| u.0 != front);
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
                                let b = egui::Button::new(l).shortcut_text(menu::shortcut_label(keys));
                                if ui.add(b).clicked() {
                                    self.cmds.push(cmd);
                                    ui.close();
                                }
                            }
                            menu::Entry::Sub(title, inner) => {
                                ui.menu_button(title, |ui| {
                                    for e in inner {
                                        if let menu::Entry::Item(cmd, label, keys) | menu::Entry::Check(cmd, label, keys) = e {
                                            let l = if self.is_on(cmd) { format!("✔ {label}") } else { label.to_string() };
                                            if ui.add(egui::Button::new(l).shortcut_text(menu::shortcut_label(keys))).clicked() {
                                                self.cmds.push(cmd);
                                                ui.close();
                                            }
                                        }
                                    }
                                });
                            }
                            menu::Entry::Recent => self.recent_menu_ui(ui),
                            menu::Entry::ThemeList(source) => {
                                let (names, at) = self.theme_menu(source);
                                ui.menu_button(if source { "Source View" } else { "Formatted View" }, |ui| {
                                    for (i, n) in names.iter().enumerate() {
                                        let l = if i == at { format!("✔ {n}") } else { n.clone() };
                                        if ui.button(l).clicked() {
                                            self.cmds.push(if source { Cmd::SourceTheme(i as u8) } else { Cmd::FormattedTheme(i as u8) });
                                            ui.close();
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
        // Every shortcut shown in the menus (the Mac's menu bar handles its
        // own); longer combinations first, so Ctrl+Shift+S isn't taken by Ctrl+S.
        let mut table: Vec<(egui::KeyboardShortcut, Cmd)> =
            menu::all_shortcuts().into_iter().filter(|(_, c)| !menu::text_box_handles(*c)).filter_map(|(k, c)| Some((menu::parse_keys(k)?, c))).collect();
        let count = |m: Modifiers| m.command as u8 + m.ctrl as u8 + m.alt as u8 + m.shift as u8;
        table.sort_by_key(|(k, _)| std::cmp::Reverse(count(k.modifiers)));
        // On many keyboards (German, French…) AltGr types characters and
        // arrives as Ctrl+Alt: a key that typed text isn't a shortcut.
        let typed = ctx.input(|i| i.events.iter().any(|e| matches!(e, egui::Event::Text(_))));
        for (k, cmd) in table {
            if typed && k.modifiers.alt && !k.modifiers.shift {
                continue;
            }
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
                    self.agent.choose(k);
                }
            }
        }
        if let (Ok(msg), 40) = (std::env::var("MW_AGENT_SAY"), self.frames) {
            self.agent_say(ctx, &msg);
        }
        // Testing aid: MW_DEMO_DRAG=x1,y1,x2,y2,frame: press at (x1,y1), drag to
        // (x2,y2) over 20 frames, hold there 60 frames, then let go.
        if let Some(v) = std::env::var("MW_DEMO_DRAG").ok().and_then(|v| v.split(',').map(|p| p.trim().parse::<f32>().ok()).collect::<Option<Vec<f32>>>()) {
            if v.len() == 5 {
                let (a, b, f) = (egui::pos2(v[0], v[1]), egui::pos2(v[2], v[3]), v[4] as u32);
                let btn = |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
                let n = self.frames;
                if n == f {
                    self.raw_events.push(egui::Event::PointerMoved(a));
                } else if n == f + 1 {
                    self.raw_events.push(btn(a, true));
                } else if n > f + 1 && n <= f + 21 {
                    let t = (n - f - 1) as f32 / 20.0;
                    let p = a + (b - a) * t;
                    // Leaving the window, it says so first (as the windowing system does).
                    let inside = ctx.content_rect().contains(p);
                    let was = ctx.content_rect().contains(a + (b - a) * ((n - f - 2) as f32 / 20.0));
                    if was && !inside {
                        self.raw_events.push(egui::Event::PointerGone);
                    }
                    self.raw_events.push(egui::Event::PointerMoved(p));
                } else if n == f + 81 {
                    self.raw_events.push(btn(b, false));
                }
            }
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
        // Testing aid: MW_DEMO_GIT_MSG=text fills the commit message at frame 40, and
        // MW_DEMO_GIT=commit|push|pull|write|discard|restore presses that button once the repository has loaded (frame 100 or later).
        if let (Ok(m), 40) = (std::env::var("MW_DEMO_GIT_MSG"), self.frames) {
            self.git_ui.message = m;
        }
        static GIT_DEMO_DONE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        let git_demo = std::env::var("MW_DEMO_GIT").ok().filter(|_| self.frames >= 100 && self.git.repo.is_some());
        if let Some(a) = git_demo.filter(|_| !GIT_DEMO_DONE.swap(true, std::sync::atomic::Ordering::Relaxed)) {
            match a.as_str() {
                "commit" => self.git_commit(ctx),
                "push" => self.git_push(ctx),
                "pull" => self.git_pull(ctx),
                "write" => self.git_write_message(ctx),
                "discard" => self.git_ui.confirm_discard = Some(ToDiscard::new(self.ticked_changes())),
                // The second-newest version of the open file, restored as the window's Restore button does.
                "restore" => {
                    self.open_history();
                    if let Some(h) = self.git_ui.history.as_mut().filter(|h| h.commits.len() > 1) {
                        h.selected = 1;
                        h.text = Some(git::text_at(&h.root, &h.commits[1]));
                        if let Some(Ok(t)) = h.text.clone() {
                            let date = h.commits[1].date.clone();
                            self.git_ui.history = None;
                            self.agent_apply(ctx, t);
                            self.flash(ctx, format!("Restored the version from {date}: save to keep it, or ⌘Z to undo"));
                        }
                    }
                }
                _ => {}
            }
        }
        // Testing aid: MW_DEMO_CLONE=address|folder opens Clone Repository filled in, at frame 30.
        if let (Some((url, parent)), 30) = (std::env::var("MW_DEMO_CLONE").ok().and_then(|v| v.split_once('|').map(|(a, b)| (a.to_string(), PathBuf::from(b)))), self.frames) {
            self.git_ui.clone = Some(CloneUi { url, parent });
        }
        // Testing aid: MW_DEMO_PICTURE=file adds that picture at frame 30, as dropping it would.
        if let (Ok(f), 30) = (std::env::var("MW_DEMO_PICTURE"), self.frames) {
            self.add_picture_file(ctx, Path::new(&f));
        }
        // Testing aid: MW_DEMO_RUN=<command id> runs that command at frame 30.
        if let (Some(cmd), 30) = (std::env::var("MW_DEMO_RUN").ok().and_then(|c| Cmd::from_id(&c)), self.frames) {
            self.cmds.push(cmd);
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
        if std::env::var_os("MW_DEBUG").is_some() && self.frames % 20 == 0 { eprintln!("{:?} frame {}", std::time::SystemTime::now(), self.frames); }
        ctx.request_repaint();
        // Testing aid: MW_SHOT_FRAMES delays the picture (default 120 frames).
        let shot_at = std::env::var("MW_SHOT_FRAMES").ok().and_then(|v| v.parse().ok()).unwrap_or(120);
        #[cfg(target_os = "macos")]
        if self.frames % 50 == 0 {
            macos_open::debug_log(&format!("frame {}", self.frames));
        }
        // Wait (up to about 15 s) for Mermaid diagrams still being drawn, the assistant, and git.
        if self.frames + 1 == shot_at && (self.diagrams.is_busy() || self.equations.is_busy() || self.agent_busy() || self.git_ui.busy.is_some() || self.git.reading()) && self.shot_waits < 9000 {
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

/// Added to "Save changes?" when an assistant changed the files of these
/// documents and nobody decided on it. An empty name: the question is about
/// that document alone. `save` is the label of the button that saves.
fn undecided_question(names: &[String], save: &str) -> String {
    match names {
        [] => String::new(),
        [one] => {
            let file = if one.is_empty() { "this file".to_string() } else { format!("“{one}”") };
            format!("\n\nThe assistant changed {file} and you haven't accepted or rejected it. {save} replaces its version with your text. Don't Save keeps its version.")
        }
        _ => format!("\n\nThe assistant changed these files and you haven't accepted or rejected the changes:\n{}\n{save} replaces its versions with your text. Don't Save keeps its versions.", names.join("\n")),
    }
}

/// Whether this input can put something into the document (or take it out).
fn is_typing(e: &egui::Event) -> bool {
    use egui::Event as E;
    use egui::Key as K;
    match e {
        // Shift and the like do nothing by themselves.
        E::Key { key: K::ShiftLeft | K::ShiftRight | K::ControlLeft | K::ControlRight | K::AltLeft | K::AltRight | K::SuperLeft | K::SuperRight, .. } => false,
        _ => matches!(e, E::Text(_) | E::Paste(_) | E::PasteImage(_) | E::Cut | E::Key { pressed: true, .. } | E::Ime(egui::ImeEvent::Commit(_))),
    }
}

fn is_button(e: &egui::Event) -> bool {
    matches!(e, egui::Event::PointerButton { .. })
}

/// What the person chose when asked to save.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Answer {
    Save,
    DontSave,
    Cancel,
}

impl eframe::App for App {
    /// Runs even while the window is minimized, hidden or covered (when its
    /// drawing code doesn't), so files sent by Finder open straight away.
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        #[cfg(target_os = "macos")]
        let _running = macos_open::running();
        #[cfg(windows)]
        let _running = question::Running::new(ctx);
        // Quitting: the unsaved text is kept, also when the window can't be shown to ask.
        #[cfg(target_os = "macos")]
        if macos_open::take_keep_drafts() {
            self.quit_asked(ctx);
        }
        // Files opened while MarkCraft runs (File Explorer, a file manager):
        // each in its own tab, and the window comes to the front.
        let handed: Vec<PathBuf> = self.handed_over.as_ref().map(|rx| rx.try_iter().collect()).unwrap_or_default();
        if !handed.is_empty() {
            for p in handed {
                self.open_when_typed(ctx, &p);
                #[cfg(target_os = "macos")]
                macos_open::debug_log(&format!("handed over {}: tabs now {}", p.display(), self.docs.len()));
            }
            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
            ctx.send_viewport_cmd(egui::ViewportCommand::RequestUserAttention(egui::UserAttentionType::Informational));
            ctx.request_repaint();
        }
        #[cfg(target_os = "macos")]
        {
            let files = macos_open::take();
            if !files.is_empty() {
                for p in files {
                    macos_open::debug_log(&format!("opening {}", p.display()));
                    self.open_when_typed(ctx, &p);
                    macos_open::debug_log(&format!("tabs now: {} (front: {:?})", self.docs.len(), self.path));
                }
                // Bring the window back and to the front.
                ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
                ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
                ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                ctx.request_repaint();
            }
        }
        // Signing out of Windows: nothing is asked or saved, and the drafts have all of it.
        question::set_waiting(self.last_input.1);
        self.note_typed_ahead(ctx);
        if question::sign_out() != question::SignOut::No {
            self.agent_notice(ctx);
            self.write_drafts();
            if question::sign_out() == question::SignOut::Certain {
                self.agent_closing_unasked();
            }
        }
        // Closing or quitting with unsaved changes: the window has to be seen to ask.
        let show = self.close_unseen(ctx);
        #[cfg(target_os = "macos")]
        let show = macos_open::take_show() || show;
        if show {
            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
            // Where a program may not do that (Wayland), it can only call for attention.
            #[cfg(not(target_os = "macos"))]
            ctx.send_viewport_cmd(egui::ViewportCommand::RequestUserAttention(egui::UserAttentionType::Informational));
            ctx.request_repaint();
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
        self.hold_presses(&mut raw.events);
        self.last_input = (raw.time, self.input_waiting(&raw.events));
        self.typing_waits = raw.events.iter().chain(self.held.frames.iter().flatten()).any(is_typing);
        self.tell_quit(&raw.events);
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        #[cfg(target_os = "macos")]
        let _running = macos_open::running();
        let ctx = ui.ctx().clone();
        #[cfg(windows)]
        let _running = question::Running::new(&ctx);
        self.apply_theme(&ctx);

        // Run queued commands (menu clicks arrive here).
        // Not while signing out of Windows: one could open a dialog.
        let signing_out = question::sign_out() != question::SignOut::No;
        for _ in 0..if signing_out { 0 } else { self.cmds.len() } {
            let cmd = self.cmds.remove(0);
            // It may show a dialog, and nothing can be written while that's open.
            #[cfg(windows)]
            self.write_drafts();
            // It may show a dialog, and a quit may arrive meanwhile.
            self.tell_quit(&ctx.input(|i| i.events.clone()));
            self.run(&ctx, cmd);
        }
        self.tell_quit(&ctx.input(|i| i.events.clone()));
        #[cfg(not(target_os = "macos"))]
        self.shortcuts(&ctx);
        self.reset_editor_state(&ctx);
        if let Some((a, b)) = self.pending_select.take() {
            self.select_range(&ctx, a, b, true);
        }
        self.carry_cursor(&ctx);
        if !signing_out {
            self.drafts_tick(&ctx); // (Auto Save, which may show an error)
        }
        self.take_dropped(&ctx);
        if self.spell_on && spell::available() && self.shot.is_none() || std::env::var_os("MW_SPELL").is_some() {
            self.spell.update(&ctx, &self.text);
        }
        self.sync_recent_menu();
        #[cfg(target_os = "macos")]
        if let Some(n) = &self.native {
            let (names, at) = self.theme_menu(false);
            n.set_themes(false, &names, at);
            let (names, at) = self.theme_menu(true);
            n.set_themes(true, &names, at);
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
        self.tell_quit(&ctx.input(|i| i.events.clone()));
        // Git: the open folder's repository (or the document's, without one).
        let git_target = self.folder.clone().or_else(|| self.path.clone());
        self.git.update(&ctx, git_target.as_deref());
        self.compare_window(&ctx);
        self.git_poll(&ctx);
        self.discard_window(&ctx);
        self.history_window(&ctx);
        self.clone_window(&ctx);
        self.quick_open_window(&ctx);
        self.drafts_window(&ctx);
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

        if self.find.open {
            egui::Panel::top("findbar")
                .show_separator_line(true)
                .frame(egui::Frame::new().fill(p.sidebar).stroke(Stroke::new(1.0, p.border)))
                .show(ui, |ui| self.find_bar(ui));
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

        self.held.after = 0;
        self.after_typing(&ctx);
        self.closing(&ctx);
        if !self.held.frames.is_empty() {
            ctx.request_repaint();
        }
        self.screenshot_tick(&ctx);
        self.tell_quit(&[]);
    }
}

/// The Changes tab's state.
#[derive(Default)]
struct GitUi {
    /// Files left out of the next commit (everything else is ticked).
    excluded: std::collections::HashSet<PathBuf>,
    message: String,
    /// The action under way ("Committing…") and where its result arrives.
    busy: Option<(String, GitJob, std::sync::mpsc::Receiver<Result<String, String>>)>,
    /// The last action's result: (text, is it an error).
    status: Option<(String, bool)>,
    /// Discard Changes waiting for the person's OK.
    confirm_discard: Option<ToDiscard>,
    /// The name being typed for a new branch.
    new_branch: Option<String>,
    /// File ▸ Clone Repository…, when open.
    clone: Option<CloneUi>,
    /// File History, when open.
    history: Option<History>,
}

struct CloneUi {
    url: String,
    /// The folder the clone goes in (as a new folder named after it).
    parent: PathBuf,
}

/// A document's history.
struct History {
    /// The document's draft id: it may not be the one in front any more.
    doc: u64,
    title: String,
    root: PathBuf,
    commits: Vec<git::Commit>,
    selected: usize,
    /// The selected version's text (or why it couldn't be read).
    text: Option<Result<String, String>>,
    /// Show the whole version instead of how it differs from now.
    full: bool,
    /// Restore was clicked: waiting for the OK.
    confirm: bool,
    note: Option<String>,
}

#[derive(Clone)]
enum GitJob {
    Commit,
    Pull,
    Push,
    Discard(Arc<Discard>),
    /// Switching or creating a branch (files may change on disk).
    Switch,
    Init,
    /// The result is the new folder's path.
    Clone,
}

/// What a discard does to a file.
#[derive(Clone, Copy, PartialEq)]
enum Fate {
    /// It goes to the Trash.
    Leaves,
    /// It goes back to the last commit.
    Reset,
    /// It comes back under the name it had before it was renamed. Nothing that
    /// was there is discarded.
    Returns,
}

/// A file that a discard touches.
#[derive(Clone)]
struct Touched {
    /// The path of its change.
    change: PathBuf,
    /// Where it really is.
    place: PathBuf,
    fate: Fate,
    /// A whole folder: a repository inside this one.
    folder: bool,
}

/// The changes a discard is about, and the files it touches. Where these are is
/// looked up beforehand: a path through a linked folder can't be recognized
/// any more once its file is gone.
#[derive(Clone)]
struct ToDiscard {
    changes: Vec<git::Change>,
    files: Vec<Touched>,
}

impl ToDiscard {
    fn new(changes: Vec<git::Change>) -> Self {
        let mut files = Vec::new();
        for c in &changes {
            let leaves = matches!(c.kind, git::Kind::New | git::Kind::Renamed);
            let fate = if leaves { Fate::Leaves } else { Fate::Reset };
            files.push(Touched { change: c.path.clone(), place: real_place(&c.path), fate, folder: c.rel.ends_with('/') });
        }
        for c in &changes {
            // `rel` is the end of `path`, so this is the repository's folder.
            let root = c.path.ancestors().nth(Path::new(&c.rel).components().count());
            if let (git::Kind::Renamed, Some(from), Some(root)) = (c.kind, &c.from, root) {
                files.push(Touched { change: c.path.clone(), place: real_place(&root.join(from)), fate: Fate::Returns, folder: false });
            }
        }
        ToDiscard { changes, files }
    }

    /// Which of its files a document's path `p` is, however it leads there. (Not
    /// the file a discarded link leads to: only the link goes.)
    fn file_at(&self, p: &Path) -> Option<&Touched> {
        let place = Place::of(p);
        self.files.iter().find(|f| f.is(&place))
    }
}

/// Where a path is, and what it leads to if it's a link.
struct Place(PathBuf, Option<PathBuf>);

impl Place {
    fn of(p: &Path) -> Place {
        Place(real_place(p), p.canonicalize().ok())
    }
}

impl Touched {
    fn is(&self, p: &Place) -> bool {
        self.has(&p.0) || p.1.as_ref() == Some(&self.place)
    }

    /// Whether that's what is at `place`.
    fn has(&self, place: &Path) -> bool {
        self.place == place || self.folder && place.starts_with(&self.place)
    }

    /// Its name in the repository.
    fn name(&self, changes: &[git::Change]) -> String {
        let c = changes.iter().find(|c| c.path == self.change);
        let rel = c.and_then(|c| if self.fate == Fate::Returns { c.from.as_ref() } else { Some(&c.rel) });
        rel.cloned().unwrap_or_else(|| self.place.display().to_string())
    }

    /// Changes when something writes, makes or removes the file.
    fn stamp(&self) -> Option<(Option<std::time::SystemTime>, u64)> {
        let m = self.place.symlink_metadata().ok()?;
        // (A folder's own time says little about what's in it.)
        Some(if self.folder { (None, 0) } else { (m.modified().ok(), m.len()) })
    }
}

/// A discard under way.
struct Discard {
    what: ToDiscard,
    /// The open documents of its files when the person agreed: draft id and
    /// path, the file, the text, and whether that was unsaved: then they agreed
    /// to throw it away.
    open: Vec<(u64, PathBuf, Touched, String, bool)>,
    /// The changes that were discarded, once it's done (not those it left alone).
    done: Mutex<Vec<PathBuf>>,
    /// What each of `what.files` was like right after that, and whether it
    /// wasn't as git left it even then.
    after: Mutex<Vec<Look>>,
}

type Look = (Option<(Option<std::time::SystemTime>, u64)>, bool);

impl Discard {
    fn done(&self) -> Vec<PathBuf> {
        self.done.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// Looks at the files right after git and the Trash are done with them.
    /// `all`: nothing went wrong. (Otherwise that's said already, and an old
    /// name that couldn't come back isn't someone else's doing.)
    fn look(&self, all: bool) {
        let files = &self.what.files;
        let stamps: Vec<_> = files.iter().map(Touched::stamp).collect();
        // `rel` is the end of `path`, so this is the repository's folder.
        let root = self.what.changes.first().and_then(|c| c.path.ancestors().nth(Path::new(&c.rel).components().count()));
        let changed: Vec<PathBuf> = root.and_then(git::read).map(|r| r.changes.iter().map(|c| real_place(&c.path)).collect()).unwrap_or_default();
        let look = |(f, stamp): (&Touched, _)| (stamp, (all || f.fate != Fate::Returns) && changed.iter().any(|p| f.has(p)));
        *self.after.lock().unwrap_or_else(|e| e.into_inner()) = files.iter().zip(stamps).map(look).collect();
    }

    /// The discarded files that aren't as git left them any more: what a
    /// program writes by itself can't be kept from it.
    fn written_again(&self) -> Vec<&Touched> {
        let (done, after) = (self.done(), self.after.lock().unwrap_or_else(|e| e.into_inner()));
        let again = |f: &Touched, (stamp, changed): &Look| {
            let now = f.stamp();
            (*changed || now != *stamp) && (now.is_some() || f.fate != Fate::Leaves)
        };
        self.what.files.iter().zip(after.iter()).filter(|(f, look)| done.contains(&f.change) && again(f, look)).map(|(f, _)| f).collect()
    }
}

/// What's said when these changes were discarded. (Of those whose file was
/// written again, something else is.)
fn discarded(changes: &[git::Change], again: &[&Touched]) -> String {
    match changes.iter().filter(|c| !again.iter().any(|f| f.change == c.path)).count() {
        0 => String::new(),
        1 if changes.len() == 1 => "Changes discarded.".into(),
        1 => "Changes to 1 file discarded.".into(),
        n => format!("Changes to {n} files discarded."),
    }
}

/// Where `p` is, without links in the folders before it. It may be a link
/// itself, or be gone.
fn real_place(p: &Path) -> PathBuf {
    let link = p.symlink_metadata().is_ok_and(|m| m.file_type().is_symlink());
    let whole = if link { None } else { p.canonicalize().ok() };
    let inside = || p.ancestors().skip(1).find_map(|a| Some(a.canonicalize().ok()?.join(p.strip_prefix(a).ok()?)));
    whole.or_else(inside).unwrap_or_else(|| p.into())
}

impl App {
    /// The changed files that are ticked.
    fn ticked_changes(&self) -> Vec<git::Change> {
        self.git.repo.as_ref().map(|r| r.changes.iter().filter(|c| !self.git_ui.excluded.contains(&c.path)).cloned().collect()).unwrap_or_default()
    }

    /// Runs a git action in the background.
    fn git_start(&mut self, ctx: &egui::Context, label: &str, job: GitJob, work: impl FnOnce() -> Result<String, String> + Send + 'static) {
        if self.git_ui.busy.is_some() {
            return;
        }
        let (tx, rx) = std::sync::mpsc::channel();
        let c = ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(work());
            c.request_repaint();
        });
        self.git_ui.status = None;
        self.git_ui.busy = Some((label.to_string(), job, rx));
    }

    /// Waits until the git action under way has its result, which `git_poll`
    /// still finds afterwards.
    #[cfg(test)]
    pub(crate) fn wait_for_git(&mut self) {
        let Some((_, _, rx)) = &mut self.git_ui.busy else { return };
        let (tx, again) = std::sync::mpsc::channel();
        tx.send(rx.recv().unwrap()).unwrap();
        *rx = again;
    }

    /// Picks up a finished git action.
    fn git_poll(&mut self, ctx: &egui::Context) {
        let Some((_, job, rx)) = &self.git_ui.busy else { return };
        let result = match rx.try_recv() {
            Ok(result) => result,
            Err(std::sync::mpsc::TryRecvError::Empty) => {
                ctx.request_repaint_after(std::time::Duration::from_millis(200));
                return;
            }
            // Its thread ended without a result.
            Err(_) => Err("Something went wrong in MarkCraft, so this may not be finished.".into()),
        };
        let job = job.clone();
        self.git_ui.busy = None;
        self.git.refresh();
        if let GitJob::Discard(d) = &job {
            self.agent.gate.end(&d.done());
            self.agent_discarded(d);
        }
        // Also after an error: it may be about some of the files only.
        let mut kept = if let GitJob::Discard(d) = &job { self.reload_from_disk(Some(d)) } else { Vec::new() };
        // (After reading them: what's written later is noticed as usual.)
        let again = if let GitJob::Discard(d) = &job { d.written_again() } else { Vec::new() };
        let result = match (&job, result) {
            (GitJob::Discard(d), Ok(_)) => Ok(discarded(&d.what.changes, &again)),
            (_, result) => result,
        };
        if let (GitJob::Discard(d), false) = (&job, again.is_empty()) {
            let mut lines: Vec<String> = again.iter().take(5).map(|f| {
                let name = f.name(&d.what.changes);
                match f.fate {
                    Fate::Leaves => format!("“{name}” is there again: an assistant or another program made it after it was discarded. Choose Discard again if you don't want it."),
                    _ => format!("“{name}” may not be as it was in the last commit: an assistant or another program wrote it during the discard, or git's line-ending settings make it show as changed. Look at it before you choose Discard again."),
                }
            }).collect();
            if again.len() > 5 {
                lines.push(format!("…and {} more", again.len() - 5));
            }
            kept.splice(0..0, lines);
        }
        match result {
            Ok(text) => {
                match &job {
                    GitJob::Commit => {
                        self.git_ui.message.clear();
                        self.git_ui.excluded.clear();
                    }
                    GitJob::Pull => drop(self.reload_from_disk(None)),
                    GitJob::Switch => {
                        self.git_ui.excluded.clear();
                        self.git.reload();
                        self.reload_from_disk(None);
                    }
                    GitJob::Init => self.git.reload(),
                    GitJob::Push | GitJob::Discard(_) => {}
                    GitJob::Clone => {
                        let dir = PathBuf::from(&text);
                        self.set_folder(dir.clone());
                        self.save_state();
                        self.tab = Tab::Files;
                        self.sidebar = true;
                        self.git_ui.status = Some((format!("Cloned into {}.", dir.display()), false));
                        return;
                    }
                }
                self.git_ui.status = Some((text, !again.is_empty()));
            }
            Err(e) => self.git_ui.status = Some((e, true)),
        }
        if let Some((said, _)) = &mut self.git_ui.status {
            for line in kept {
                if !said.is_empty() {
                    *said += "\n";
                }
                *said += &line;
            }
        }
    }

    /// Reads open documents again after git changed their files: every one
    /// without unsaved changes, or after `discard` those of its files. Of these
    /// it also drops unsaved text, but only what the person agreed to: what was
    /// typed since stays, and what this returns says where.
    fn reload_from_disk(&mut self, discard: Option<&Discard>) -> Vec<String> {
        let done = discard.map(Discard::done).unwrap_or_default();
        let (names, mut kept) = (self.tab_labels(), Vec::new());
        for i in 0..self.docs.len() {
            let Some(p) = self.agent_file(i).map(Path::to_path_buf) else { continue };
            let front = i == self.active;
            let (dirty, id) = if front { (self.dirty(), self.draft_id) } else { (self.docs[i].dirty(), self.docs[i].draft_id) };
            let (mut agreed, mut fate, mut before) = (!dirty, None, None);
            if let Some(d) = discard {
                let open = d.open.iter().find(|o| o.0 == id && o.1 == p);
                let Some(f) = open.map(|o| &o.2).or_else(|| d.what.file_at(&p)) else { continue };
                if f.fate != Fate::Returns {
                    if !done.contains(&f.change) {
                        continue;
                    }
                    let text = if front { &self.text } else { &self.docs[i].text };
                    agreed |= open.is_some_and(|o| o.4 && o.3 == *text);
                }
                (fate, before) = (Some(f.fate), open.map(|o| o.3.clone()));
            } else if dirty {
                continue;
            }
            let now = std::fs::read_to_string(&p).ok();
            if !agreed && (fate == Some(Fate::Leaves) || fate == Some(Fate::Reset) && now.is_none()) {
                // Saving would make the file again, or write over what's there now.
                self.untitle(i);
                kept.push(format!("What was typed in “{}” meanwhile is kept in an untitled document.", names[i]));
                continue;
            }
            if let Some(raw) = &now {
                self.endings_of_file(i, &p, raw);
            }
            let (text, saved) = if front {
                (&mut self.text, &mut self.saved_text)
            } else {
                let d = &mut self.docs[i];
                (&mut d.text, &mut d.saved_text)
            };
            // (Opened since: what its file had then.)
            let before = before.unwrap_or_else(|| saved.clone());
            if let Some(raw) = now {
                *saved = line_endings::plain(&raw).into_owned();
            }
            if agreed {
                // (A new file that's gone keeps its last saved text.)
                if front && (dirty || text != saved) {
                    self.reset_editors = true;
                }
                text.clone_from(saved);
            } else if text != saved && fate == Some(Fate::Reset) {
                let and = match self.auto_save {
                    // Not in the tab: a deleted file has come back, say.
                    _ if before == *saved => "keeps that text.",
                    true => "may still have the discarded changes too. Auto Save writes what the tab has to the file.",
                    false => "may still have the discarded changes too. Saving it writes what the tab has to the file.",
                };
                kept.push(format!("“{}” was changed meanwhile, so its tab {and}", names[i]));
            }
        }
        if self.folder.is_some() {
            self.rescan();
        }
        kept
    }

    /// The tabs whose unsaved text goes when these changes are discarded.
    fn unsaved_in(&self, what: &ToDiscard) -> Vec<usize> {
        let goes = |p: &Path| what.file_at(p).is_some_and(|f| f.fate != Fate::Returns);
        (0..self.docs.len()).filter(|&i| if i == self.active { self.dirty() } else { self.docs[i].dirty() }).filter(|&i| self.agent_file(i).is_some_and(goes)).collect()
    }

    fn discarding(&self) -> bool {
        matches!(self.git_ui.busy, Some((_, GitJob::Discard(_), _)))
    }

    /// Whether a discard under way touches tab `i` or the file `p`. Neither is
    /// saved until it's done: that would bring a file back that just went to
    /// the Trash, or be overwritten by the last commit.
    pub(crate) fn being_discarded(&self, i: usize, p: &Path) -> bool {
        let Some((_, GitJob::Discard(d), _)) = &self.git_ui.busy else { return false };
        let id = if i == self.active { self.draft_id } else { self.docs[i].draft_id };
        d.open.iter().any(|o| o.0 == id && o.1 == p) || d.what.file_at(p).is_some()
    }

    /// Whether a discard under way touches the file `p`, open or not.
    pub(crate) fn discard_touches(&self, p: &Path) -> bool {
        matches!(&self.git_ui.busy, Some((_, GitJob::Discard(d), _)) if d.what.file_at(p).is_some())
    }

    /// Discards these changes in the background, as `work` does it. The person
    /// agreed to that with the text the documents have now. False if it doesn't
    /// start: something else is under way, or an assistant is writing one of
    /// the files at this moment.
    fn discard_start(&mut self, ctx: &egui::Context, what: ToDiscard, work: impl FnOnce(&[git::Change]) -> Result<(), git::NotDiscarded> + Send + 'static) -> bool {
        if self.git_ui.busy.is_some() || !self.agent.gate.begin(&what) {
            return false;
        }
        let mut open = Vec::new();
        for i in 0..self.docs.len() {
            let Some(p) = self.agent_file(i).map(Path::to_path_buf) else { continue };
            let Some(file) = what.file_at(&p).cloned() else { continue };
            let (text, dirty) = if i == self.active { (&self.text, self.dirty()) } else { (&self.docs[i].text, self.docs[i].dirty()) };
            let text = text.clone();
            let id = if i == self.active { &mut self.draft_id } else { &mut self.docs[i].draft_id };
            if *id == 0 {
                *id = extras::new_draft_id();
            }
            open.push((*id, p, file, text, dirty));
        }
        let job = Arc::new(Discard { what, open, done: Mutex::default(), after: Mutex::default() });
        self.git_start(ctx, "Discarding…", GitJob::Discard(Arc::clone(&job)), move || {
            let list = &job.what.changes;
            let result = work(list);
            let kept = result.as_ref().map_or_else(|e| &e.kept[..], |_| &[]);
            *job.done.lock().unwrap() = list.iter().map(|c| c.path.clone()).filter(|p| !kept.contains(p)).collect();
            job.look(result.is_ok());
            result.map(|_| String::new()).map_err(|e| e.why) // (see `discarded`)
        });
        true
    }

    /// Saves open documents that have unsaved changes in these files (so the
    /// commit includes what's on screen). The error lists the documents that
    /// couldn't be saved and why.
    fn save_before_commit(&mut self, changes: &[git::Change]) -> Result<(), String> {
        let hit = |p: &Path| changes.iter().any(|c| c.path == p || same_file(&c.path, p));
        let mut errors: Vec<String> = Vec::new();
        if let Some(p) = self.path.clone().filter(|p| self.dirty() && hit(p)) {
            if let Err(e) = self.write_to(&p) {
                self.save_failed(self.active, &e);
                errors.push(format!("{}: {e}", p.display()));
            }
        }
        for i in 0..self.docs.len() {
            if i == self.active || !self.docs[i].dirty() {
                continue;
            }
            if let Some(p) = self.docs[i].path.clone().filter(|p| hit(p)) {
                if let Err(e) = self.write_tab(i) {
                    self.save_failed(i, &e);
                    errors.push(format!("{}: {e}", p.display()));
                }
            }
        }
        // Some may have been saved all the same.
        self.git.refresh();
        if errors.is_empty() { Ok(()) } else { Err(errors.join("\n")) }
    }

    fn git_commit(&mut self, ctx: &egui::Context) {
        let Some(root) = self.git.repo.as_ref().map(|r| r.root.clone()) else { return };
        let changes = self.ticked_changes();
        if let Err(e) = self.save_before_commit(&changes) {
            self.git_ui.status = Some((format!("Nothing was committed, because these changes couldn't be saved:\n{e}"), true));
            return;
        }
        let msg = self.git_ui.message.clone();
        self.git_start(ctx, "Committing…", GitJob::Commit, move || git::commit(&root, &changes, &msg));
    }

    fn git_pull(&mut self, ctx: &egui::Context) {
        let Some(root) = self.git.repo.as_ref().map(|r| r.root.clone()) else { return };
        self.git_start(ctx, "Pulling…", GitJob::Pull, move || git::pull(&root));
    }

    fn git_push(&mut self, ctx: &egui::Context) {
        let Some(r) = self.git.repo.as_ref() else { return };
        let (root, branch, upstream) = (r.root.clone(), r.branch.clone(), r.ahead_behind.is_some());
        self.git_start(ctx, "Pushing…", GitJob::Push, move || git::push(&root, &branch, upstream));
    }

    fn git_write_message(&mut self, ctx: &egui::Context) {
        let Some(root) = self.git.repo.as_ref().map(|r| r.root.clone()) else { return };
        let changes = self.ticked_changes();
        if changes.is_empty() {
            self.git_ui.status = Some(("Tick at least one file for the assistant to describe.".into(), true));
            return;
        }
        if let Err(e) = self.save_before_commit(&changes) {
            self.git_ui.status = Some((format!("The assistant can't describe the changes, because these couldn't be saved:\n{e}"), true));
            return;
        }
        let diff = git::diff_text(&root, &changes, 12_000);
        self.agent_draft_commit(ctx, &diff, changes.len());
    }

    /// The sidebar's Changes tab.
    fn changes_ui(&mut self, ui: &mut egui::Ui) {
        let p = self.pal();
        let ctx = ui.ctx().clone();
        let Some(repo) = self.git.repo.clone() else {
            ui.add_space(40.0);
            let busy = self.git_ui.busy.is_some();
            ui.vertical_centered(|ui| {
                if git::program().is_none() {
                    ui.label(egui::RichText::new("Git isn't installed.\nOn a Mac, install it by running\n`xcode-select --install` in Terminal.").size(13.0).color(p.muted));
                    return;
                }
                if !self.git.checked && (self.folder.is_some() || self.path.is_some()) {
                    ui.spinner();
                    return;
                }
                match self.folder.clone() {
                    Some(dir) => {
                        ui.label(egui::RichText::new("This folder isn't a git repository.").size(13.0).color(p.muted));
                        ui.add_space(10.0);
                        if ui.add_enabled(!busy, agent_panel::primary("Make It a Repository", &p)).on_hover_text("Start tracking this folder's history with git").clicked() {
                            self.git_start(&ctx, "Setting up…", GitJob::Init, move || git::init(&dir));
                        }
                    }
                    None => {
                        ui.label(egui::RichText::new("Open a folder that's a git repository\nto see its changes.").size(13.0).color(p.muted));
                        ui.add_space(10.0);
                        if ui.add(agent_panel::secondary("Open Folder…", &p)).clicked() {
                            self.cmds.push(Cmd::OpenFolder);
                        }
                    }
                }
                ui.add_space(6.0);
                if ui.add_enabled(!busy, agent_panel::secondary("Clone Repository…", &p)).on_hover_text("Copy a repository from GitHub (or anywhere) to this computer").clicked() {
                    self.cmds.push(Cmd::CloneRepo);
                }
                ui.add_space(8.0);
                if let Some((label, _, _)) = &self.git_ui.busy {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label(egui::RichText::new(label).size(12.0).color(p.muted));
                    });
                } else if let Some((text, err)) = &self.git_ui.status {
                    let c = if *err { Color32::from_rgb(0xd0, 0x3a, 0x2f) } else { Color32::from_rgb(0x2f, 0x9e, 0x44) };
                    ui.add(egui::Label::new(egui::RichText::new(text).size(12.0).color(c)).wrap());
                }
            });
            return;
        };
        let green = Color32::from_rgb(0x2f, 0x9e, 0x44);
        let red = Color32::from_rgb(0xd0, 0x3a, 0x2f);
        let busy = self.git_ui.busy.is_some();
        // Branch, and commits to push / pull.
        let mut switch_to: Option<String> = None;
        ui.horizontal(|ui| {
            ui.add_space(12.0);
            egui::ComboBox::from_id_salt("git-branch-pick")
                .selected_text(egui::RichText::new(&repo.branch).strong().color(p.heading))
                .width(150.0)
                .show_ui(ui, |ui| {
                    ui.set_min_width(200.0);
                    for b in &repo.branches {
                        if ui.selectable_label(*b == repo.branch, b).clicked() && *b != repo.branch {
                            switch_to = Some(b.clone());
                        }
                    }
                    if !repo.remote_branches.is_empty() {
                        ui.separator();
                        ui.label(egui::RichText::new("On the remote").size(11.0).color(p.muted));
                        for b in &repo.remote_branches {
                            if ui.selectable_label(false, b).on_hover_text("Get this branch and switch to it").clicked() {
                                switch_to = Some(b.clone());
                            }
                        }
                    }
                    ui.separator();
                    if ui.selectable_label(false, "New Branch…").clicked() {
                        self.git_ui.new_branch = Some(String::new());
                    }
                })
                .response
                .on_hover_text("Switch branches, or make a new one");
            if let Some((ahead, behind)) = repo.ahead_behind {
                if ahead > 0 {
                    ui.label(egui::RichText::new(format!("↑{ahead}")).color(p.muted)).on_hover_text(format!("{ahead} commit(s) not pushed yet"));
                }
                if behind > 0 {
                    ui.label(egui::RichText::new(format!("↓{behind}")).color(p.muted)).on_hover_text(format!("{behind} commit(s) to pull"));
                }
            }
        });
        // A new branch's name.
        let mut create: Option<String> = None;
        let mut cancel_new = false;
        if let Some(name) = self.git_ui.new_branch.as_mut() {
            ui.horizontal(|ui| {
                ui.add_space(12.0);
                let r = ui.add(egui::TextEdit::singleline(name).hint_text("New branch name").desired_width((ui.available_width() - 150.0).max(80.0)));
                if !r.has_focus() && name.is_empty() {
                    r.request_focus();
                }
                let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                if ui.add_enabled(!busy && !name.trim().is_empty(), agent_panel::primary("Create", &p)).clicked() || (enter && !name.trim().is_empty()) {
                    create = Some(name.trim().to_string());
                }
                if ui.add(agent_panel::secondary("Cancel", &p)).clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                    cancel_new = true;
                }
            });
        }
        if cancel_new {
            self.git_ui.new_branch = None;
        }
        if let Some(name) = create {
            self.git_ui.new_branch = None;
            let root = repo.root.clone();
            self.git_start(&ctx, "Creating the branch…", GitJob::Switch, move || git::create_branch(&root, &name));
        }
        if let Some(b) = switch_to {
            let unsaved = self.dirty() || self.docs.iter().enumerate().any(|(i, d)| i != self.active && d.dirty());
            if unsaved {
                self.git_ui.status = Some(("Save your documents before switching branches (switching changes the files on disk).".into(), true));
            } else {
                let root = repo.root.clone();
                self.git_start(&ctx, &format!("Switching to {b}…"), GitJob::Switch, move || git::switch(&root, &b));
            }
        }
        ui.add_space(4.0);
        let total = repo.changes.len();
        let ticked = repo.changes.iter().filter(|c| !self.git_ui.excluded.contains(&c.path)).count();
        let bottom_h = 196.0;
        let mut open: Option<PathBuf> = None;
        let mut discard_one: Option<git::Change> = None;
        let mut compare_one: Option<PathBuf> = None;
        let mut history_one: Option<PathBuf> = None;
        if total == 0 {
            ui.add_space(24.0);
            ui.vertical_centered(|ui| ui.label(egui::RichText::new("No changes since the last commit").size(13.0).color(p.muted)));
        } else {
            // Tick all / none.
            ui.horizontal(|ui| {
                ui.add_space(12.0);
                let mut all = ticked == total;
                let label = format!("{total} changed file{}", if total == 1 { "" } else { "s" });
                if ui.checkbox(&mut all, egui::RichText::new(label).size(12.0).color(p.muted)).changed() {
                    if all {
                        self.git_ui.excluded.clear();
                    } else {
                        self.git_ui.excluded = repo.changes.iter().map(|c| c.path.clone()).collect();
                    }
                }
            });
            egui::ScrollArea::vertical().id_salt("git-changes").max_height((ui.available_height() - bottom_h).max(80.0)).auto_shrink([false, true]).show(ui, |ui| {
                for c in &repo.changes {
                    let row = ui.horizontal(|ui| {
                        ui.add_space(12.0);
                        let mut on = !self.git_ui.excluded.contains(&c.path);
                        if ui.checkbox(&mut on, "").on_hover_text("Include in the next commit").changed() {
                            if on {
                                self.git_ui.excluded.remove(&c.path);
                            } else {
                                self.git_ui.excluded.insert(c.path.clone());
                            }
                        }
                        let color = match c.kind {
                            git::Kind::New => green,
                            git::Kind::Deleted | git::Kind::Conflict => red,
                            _ => Color32::from_rgb(0xc2, 0x7c, 0x0e),
                        };
                        ui.label(egui::RichText::new(c.kind.letter()).strong().color(color)).on_hover_text(c.kind.describe());
                        let (dir, name) = match c.rel.rsplit_once('/') {
                            Some((d, n)) => (d.to_string(), n.to_string()),
                            None => (String::new(), c.rel.clone()),
                        };
                        let mut text = egui::text::LayoutJob::default();
                        let strike = if c.kind == git::Kind::Deleted { Stroke::new(1.0, p.text) } else { Stroke::NONE };
                        text.append(&name, 0.0, egui::TextFormat { font_id: FontId::proportional(13.0), color: p.text, strikethrough: strike, ..Default::default() });
                        if !dir.is_empty() {
                            text.append(&format!("  {dir}"), 0.0, egui::TextFormat { font_id: FontId::proportional(11.5), color: p.faint, ..Default::default() });
                        }
                        let r = ui.add(egui::Label::new(text).truncate().sense(Sense::click()));
                        let tip = match &c.from {
                            Some(f) => format!("{} (was {f})", c.rel),
                            None => c.rel.clone(),
                        };
                        let r = r.on_hover_text(format!("{tip}\nClick to open · right-click for more"));
                        let openable = c.kind != git::Kind::Deleted && c.path.is_file();
                        if r.clicked() && openable {
                            open = Some(c.path.clone());
                        }
                        r.context_menu(|ui| {
                            if ui.add_enabled(openable, egui::Button::new("Open")).clicked() {
                                open = Some(c.path.clone());
                                ui.close();
                            }
                            if ui.add_enabled(openable, egui::Button::new("Compare with Last Commit")).clicked() {
                                compare_one = Some(c.path.clone());
                                ui.close();
                            }
                            if ui.add_enabled(openable && c.kind != git::Kind::New, egui::Button::new("File History…")).clicked() {
                                history_one = Some(c.path.clone());
                                ui.close();
                            }
                            ui.separator();
                            if ui.add_enabled(!busy, egui::Button::new("Discard Changes…")).clicked() {
                                discard_one = Some(c.clone());
                                ui.close();
                            }
                        });
                    });
                    let _ = row;
                }
            });
        }
        // Message, Commit, Write message, Pull / Push, Discard.
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            ui.add_space(12.0);
            egui::Frame::new()
                .fill(if p.dark { p.code_bg } else { Color32::WHITE })
                .stroke(Stroke::new(1.0, p.border))
                .corner_radius(CornerRadius::same(6))
                .inner_margin(egui::Margin::symmetric(8, 6))
                .show(ui, |ui| {
                    ui.add(
                        egui::TextEdit::multiline(&mut self.git_ui.message)
                            .id(Id::new("git-message"))
                            .frame(egui::Frame::NONE)
                            .hint_text("Commit message")
                            .desired_rows(3)
                            .desired_width(ui.available_width() - 14.0),
                    );
                });
        });
        ui.add_space(6.0);
        let blue = Color32::from_rgb(0x2f, 0x7d, 0xd1);
        ui.horizontal(|ui| {
            ui.add_space(12.0);
            let can_commit = !busy && ticked > 0 && !self.git_ui.message.trim().is_empty();
            let _ = blue;
            let commit = agent_panel::primary(&match ticked { 0 => "Commit".to_string(), 1 => "Commit 1 File".to_string(), n => format!("Commit {n} Files") }, &p);
            if ui.add_enabled(can_commit, commit).on_hover_text("Commit the ticked files with this message").clicked() {
                self.git_commit(&ctx);
            }
            let drafting = self.agent.drafting_commit;
            let wm = ui
                .add_enabled(!busy && ticked > 0 && !drafting, agent_panel::secondary(if drafting { "Writing…" } else { "✨ Write Message" }, &p))
                .on_hover_text("Have the assistant draft the message from the ticked changes");
            if wm.clicked() {
                self.git_write_message(&ctx);
            }
        });
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.add_space(12.0);
            let remote_ok = repo.has_remote && repo.on_branch && !busy;
            let (ahead, behind) = repo.ahead_behind.unwrap_or((0, 0));
            let pull = if behind > 0 { format!("Pull ↓{behind}") } else { "Pull".to_string() };
            let push = if ahead > 0 { format!("Push ↑{ahead}") } else { "Push".to_string() };
            let tip = if repo.has_remote { "" } else { "This repository has no remote to pull from or push to" };
            if ui.add_enabled(remote_ok, agent_panel::secondary(&pull, &p).min_size(Vec2::new(56.0, 24.0))).on_hover_text(if tip.is_empty() { "Get new commits from the remote (only when no merge is needed)" } else { tip }).clicked() {
                self.git_pull(&ctx);
            }
            if ui.add_enabled(remote_ok, agent_panel::secondary(&push, &p).min_size(Vec2::new(56.0, 24.0))).on_hover_text(if tip.is_empty() { "Send your commits to the remote" } else { tip }).clicked() {
                self.git_push(&ctx);
            }
            let to_discard = self.ticked_changes();
            if ui
                .add_enabled(
                    !busy && !to_discard.is_empty(),
                    egui::Button::new(egui::RichText::new("Discard…").color(red).size(12.5))
                        .fill(p.sidebar)
                        .stroke(Stroke::new(1.0, p.border))
                        .corner_radius(CornerRadius::same(5))
                        .min_size(Vec2::new(64.0, 24.0)),
                )
                .on_hover_text("Throw away the changes to the ticked files")
                .clicked()
            {
                self.git_ui.confirm_discard = Some(ToDiscard::new(to_discard));
            }
        });
        ui.add_space(6.0);
        egui::Frame::new().inner_margin(egui::Margin { left: 12, right: 12, top: 0, bottom: 0 }).show(ui, |ui| ui.horizontal_wrapped(|ui| {
            if let Some((label, _, _)) = &self.git_ui.busy {
                ui.spinner();
                ui.label(egui::RichText::new(label).size(12.0).color(p.muted));
            } else if let Some((text, err)) = &self.git_ui.status {
                ui.add(egui::Label::new(egui::RichText::new(text).size(12.0).color(if *err { red } else { green })).wrap());
            }
        }));
        if let Some(p) = open {
            self.open_file_here(&ctx, &p);
        }
        if let Some(p) = compare_one {
            self.open_file_here(&ctx, &p);
            self.cmds.push(Cmd::CompareWithHead);
        }
        if let Some(c) = discard_one {
            self.git_ui.confirm_discard = Some(ToDiscard::new(vec![c]));
        }
        if let Some(p) = history_one {
            self.open_file_here(&ctx, &p);
            self.cmds.push(Cmd::FileHistory);
        }
    }

    /// Opens File History for the open document.
    fn open_history(&mut self) {
        let title = self.tab_labels().get(self.active).cloned().unwrap_or_else(|| self.doc_name());
        let mut h = History { doc: self.agent_front_id(), title, root: PathBuf::new(), commits: Vec::new(), selected: 0, text: None, full: false, confirm: false, note: None };
        match self.path.clone() {
            None => h.note = Some("Save the document in a git repository to see its history.".into()),
            Some(p) => match git::file_history(&p) {
                Err(e) => h.note = Some(e),
                Ok((root, commits)) => {
                    if commits.is_empty() {
                        h.note = Some("This file hasn't been committed yet, so it has no history.".into());
                    }
                    h.root = root;
                    h.commits = commits;
                    h.text = h.commits.first().map(|c| git::text_at(&h.root, c));
                }
            },
        }
        self.git_ui.history = Some(h);
    }

    fn history_window(&mut self, ctx: &egui::Context) {
        if self.git_ui.history.is_none() {
            return;
        }
        let p = self.pal();
        let auto_save = self.auto_save;
        let doc = self.git_ui.history.as_ref().map_or(0, |h| h.doc);
        let tab = self.agent_tab(doc);
        let current = tab.map(|i| if i == self.active { self.text.clone() } else { self.docs[i].text.clone() });
        let name = tab.map(|i| self.tab_info(i).0).unwrap_or_default();
        let h = self.git_ui.history.as_mut().unwrap();
        let mut open = true;
        let mut pick: Option<usize> = None;
        let mut restore = false;
        let mut copy = false;
        let mut close = false;
        egui::Window::new("File History")
            .id(Id::new("file-history-window"))
            .open(&mut open)
            .collapsible(false)
            .resizable([true, false])
            .default_width(780.0)
            .min_width(480.0)
            .default_pos(ctx.content_rect().center() - Vec2::new(390.0, 260.0))
            .show(ctx, |ui| {
                ui.label(egui::RichText::new(&h.title).strong().color(p.heading));
                if let Some(n) = &h.note {
                    ui.label(egui::RichText::new(n).size(12.0).color(p.muted));
                }
                if current.is_none() {
                    ui.label(egui::RichText::new("This document has been closed. To compare or restore a version, open the document, then its history again.").size(12.0).color(p.muted));
                }
                if h.commits.is_empty() {
                    ui.add_space(8.0);
                    if ui.button("Close").clicked() {
                        close = true;
                    }
                    return;
                }
                ui.add_space(4.0);
                let height = (ctx.content_rect().height() * 0.62 - 90.0).clamp(220.0, 560.0);
                ui.horizontal_top(|ui| {
                    // The commits, newest first.
                    ui.allocate_ui_with_layout(Vec2::new(250.0, height), egui::Layout::top_down(egui::Align::Min), |ui| {
                        egui::ScrollArea::vertical().id_salt("history-list").auto_shrink([false, false]).show(ui, |ui| {
                            for (i, c) in h.commits.iter().enumerate() {
                                let on = i == h.selected;
                                let fr = egui::Frame::new()
                                    .fill(if on { p.selected } else { Color32::TRANSPARENT })
                                    .corner_radius(CornerRadius::same(4))
                                    .inner_margin(egui::Margin::symmetric(8, 5))
                                    .show(ui, |ui| {
                                        ui.set_width(ui.available_width());
                                        ui.add(egui::Label::new(egui::RichText::new(&c.subject).color(p.text)).truncate());
                                        let mut meta = format!("{} · {} · {}", c.date, c.author, c.short);
                                        if i == 0 {
                                            meta = format!("Latest · {meta}");
                                        }
                                        ui.label(egui::RichText::new(meta).size(11.0).color(p.muted));
                                    });
                                let r = ui.interact(fr.response.rect, Id::new(("history-row", i)), Sense::click());
                                if r.clicked() {
                                    pick = Some(i);
                                }
                                r.on_hover_text(format!("{}\n{}", c.subject, c.hash));
                            }
                        });
                    });
                    // A divider as tall as the lists (a separator would stretch the window).
                    let (line, _) = ui.allocate_exact_size(Vec2::new(9.0, height), Sense::hover());
                    ui.painter().vline(line.center().x, line.y_range(), egui::Stroke::new(1.0, p.border));
                    // The selected version.
                    ui.allocate_ui_with_layout(Vec2::new(ui.available_width(), height), egui::Layout::top_down(egui::Align::Min), |ui| {
                        let c = &h.commits[h.selected];
                        ui.horizontal(|ui| {
                            ui.label(egui::RichText::new(format!("Version from {}", c.date)).color(p.heading));
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                ui.selectable_value(&mut h.full, true, "Whole Version");
                                ui.selectable_value(&mut h.full, false, "Changes Since");
                            });
                        });
                        match &h.text {
                            Some(Ok(old)) => {
                                egui::ScrollArea::vertical().id_salt("history-text").auto_shrink([false, false]).show(ui, |ui| {
                                    if h.full {
                                        ui.add(egui::Label::new(egui::RichText::new(old).monospace().size(12.0).color(p.text)).wrap());
                                    } else if let Some(current) = &current {
                                        let lines = agent::diff(old, current);
                                        if lines.iter().all(|l| matches!(l, agent::DiffLine::Same(_) | agent::DiffLine::Gap(_))) {
                                            ui.label(egui::RichText::new("Same as the document now.").size(12.0).color(p.muted));
                                        } else {
                                            ui.label(egui::RichText::new("Red: in this version, not now. Green: added since.").size(11.0).color(p.muted));
                                            agent_panel::diff_view_max(ui, &lines, &p, usize::MAX);
                                        }
                                    }
                                });
                            }
                            Some(Err(e)) => {
                                ui.label(egui::RichText::new(e).color(Color32::from_rgb(0xd0, 0x3a, 0x2f)));
                            }
                            None => {}
                        }
                    });
                });
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    let ok = matches!(h.text, Some(Ok(_)));
                    if h.confirm && current.is_some() {
                        let ask = format!("Replace the text of “{name}” with this version?{}", if auto_save { "" } else { " It isn't saved until you save." });
                        ui.label(egui::RichText::new(ask).size(12.0).color(p.text));
                        if ui.add(agent_panel::primary("Restore", &p)).clicked() {
                            restore = true;
                        }
                        if ui.add(agent_panel::secondary("Cancel", &p)).clicked() {
                            h.confirm = false;
                        }
                    } else {
                        if ui.add_enabled(ok && current.is_some(), agent_panel::primary("Restore This Version…", &p)).on_hover_text("Put this version's text in the document").clicked() {
                            h.confirm = true;
                        }
                        if ui.add_enabled(ok, agent_panel::secondary("Copy Text", &p)).clicked() {
                            copy = true;
                        }
                        if ui.add(agent_panel::secondary("Close", &p)).clicked() {
                            close = true;
                        }
                    }
                });
            });
        if let Some(i) = pick {
            h.selected = i;
            h.confirm = false;
            h.text = Some(git::text_at(&h.root, &h.commits[i]));
        }
        let old = match &h.text {
            Some(Ok(t)) => Some(t.clone()),
            _ => None,
        };
        let date = h.commits.get(h.selected).map(|c| c.date.clone()).unwrap_or_default();
        if restore {
            h.confirm = false;
        }
        if !open || close {
            self.git_ui.history = None;
        }
        if copy {
            if let Some(t) = &old {
                if arboard::Clipboard::new().and_then(|mut c| c.set_text(t.clone())).is_ok() {
                    self.flash(ctx, "Copied that version's text");
                }
            }
        }
        if restore {
            match (old, self.agent_tab(doc)) {
                (Some(t), Some(i)) => {
                    self.change_tab(ctx, i, t);
                    let next = if i == self.active { "save to keep it, or ⌘Z to undo".to_string() } else { format!("it's in the tab “{name}”, where you can save or undo it") };
                    self.flash(ctx, format!("Restored the version from {date}: {next}"));
                }
                (Some(_), None) => self.flash(ctx, "The document has been closed, so nothing was restored"),
                _ => {}
            }
        }
    }

    /// File ▸ Clone Repository…
    fn clone_window(&mut self, ctx: &egui::Context) {
        if self.git_ui.clone.is_none() {
            return;
        }
        let p = self.pal();
        let busy = self.git_ui.busy.is_some();
        let c = self.git_ui.clone.as_mut().unwrap();
        let mut open = true;
        let mut go = false;
        let mut pick = false;
        let mut cancel = false;
        egui::Window::new("Clone Repository")
            .id(Id::new("clone-window"))
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
            .show(ctx, |ui| {
                ui.set_width(440.0);
                ui.set_max_width(440.0);
                ui.label("Copy a repository from GitHub (or any git server) to this computer and open it.");
                ui.add_space(8.0);
                ui.label(egui::RichText::new("Repository address").size(12.0).color(p.muted));
                ui.add(egui::TextEdit::singleline(&mut c.url).hint_text("https://github.com/owner/name.git").desired_width(440.0));
                ui.add_space(6.0);
                ui.label(egui::RichText::new("Put it in").size(12.0).color(p.muted));
                ui.horizontal(|ui| {
                    ui.add_sized([360.0, 20.0], egui::Label::new(egui::RichText::new(c.parent.display().to_string()).monospace().size(12.0)).truncate());
                    if ui.button("Choose…").clicked() {
                        pick = true;
                    }
                });
                if let Some(name) = git::clone_name(&c.url) {
                    ui.label(egui::RichText::new(format!("as the new folder “{name}”")).size(12.0).color(p.muted));
                }
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    let ok = !busy && git::clone_name(&c.url).is_some();
                    if ui.add_enabled(ok, agent_panel::primary("Clone", &p)).clicked() {
                        go = true;
                    }
                    if ui.add(agent_panel::secondary("Cancel", &p)).clicked() {
                        cancel = true;
                    }
                });
                ui.label(egui::RichText::new("Private repositories use the sign-in git already has on this computer.").size(11.0).color(p.faint));
            });
        let (url, parent) = (c.url.clone(), c.parent.clone());
        if pick {
            self.later.push(Later::PickCloneFolder);
        }
        if go {
            self.git_ui.clone = None;
            self.sidebar = true;
            self.tab = Tab::Changes;
            self.git_start(ctx, "Cloning…", GitJob::Clone, move || git::clone(&url, &parent).map(|d| d.to_string_lossy().to_string()));
        } else if !open || cancel {
            self.git_ui.clone = None;
        }
    }

    /// Asks where to put a clone, while its window is open.
    fn pick_clone_folder(&mut self) {
        let Some(parent) = self.git_ui.clone.as_ref().map(|c| c.parent.clone()) else { return };
        let picked = self.file_dialog().set_title("Clone Into").set_directory(&parent).pick_folder();
        if let (Some(dir), Some(c)) = (picked, &mut self.git_ui.clone) {
            c.parent = dir;
        }
    }

    /// "Discard changes to …?"
    fn discard_window(&mut self, ctx: &egui::Context) {
        let Some(what) = self.git_ui.confirm_discard.clone() else { return };
        let list = &what.changes;
        let mut choice = None;
        let mut also = git::to_trash(list, trash::NAME);
        let (tabs, names) = (self.unsaved_in(&what), self.tab_labels());
        let names: Vec<String> = tabs.iter().map(|&i| format!("“{}”", names[i])).collect();
        if let Some((last, first)) = names.split_last() {
            let names = if first.is_empty() { last.clone() } else { format!("{} and {last}", first.join(", ")) };
            also.push(format!("Unsaved changes to {names} are thrown away too."));
        }
        let in_the_way = self.agent_in_the_way(&what);
        // The list scrolls when it's long, so that the title and the buttons
        // are always in the window.
        let most = (ctx.content_rect().height() - 190.0).max(60.0);
        let orange = |line: &str| egui::RichText::new(line).size(12.0).color(Color32::from_rgb(0xc2, 0x5b, 0x12));
        egui::Window::new("Discard Changes?")
            .id(Id::new("discard-window"))
            .collapsible(false)
            .resizable(false)
            .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
            .show(ctx, |ui| {
                ui.set_max_width(380.0);
                egui::ScrollArea::vertical().id_salt("discard-list").max_height(most).show(ui, |ui| {
                    let what = if list.len() == 1 { format!("“{}”", list[0].rel) } else { format!("{} files", list.len()) };
                    ui.label(format!("The changes to {what} since the last commit will be thrown away. This can't be undone."));
                    for line in &in_the_way {
                        ui.label(orange(line));
                    }
                    for line in also {
                        ui.label(egui::RichText::new(line).size(12.0));
                    }
                    if list.len() > 1 {
                        for c in list.iter().take(8) {
                            ui.label(egui::RichText::new(format!("  {}  {}", c.kind.letter(), c.rel)).size(12.0).monospace());
                        }
                        if list.len() > 8 {
                            ui.label(egui::RichText::new(format!("  …and {} more", list.len() - 8)).size(12.0));
                        }
                    }
                });
                if !in_the_way.is_empty() && list.len() > 1 {
                    ui.label(orange("To discard only the others, choose Cancel and untick what's named here."));
                }
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    let b = egui::Button::new(egui::RichText::new("Discard").color(Color32::WHITE)).fill(Color32::from_rgb(0xc0, 0x39, 0x2b));
                    if ui.add_enabled(self.git_ui.busy.is_none() && in_the_way.is_empty(), b).clicked() {
                        choice = Some(true);
                    }
                    if ui.button("Cancel").clicked() {
                        choice = Some(false);
                    }
                });
            });
        if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
            choice = Some(false);
        }
        if choice == Some(true) {
            // An assistant may have changed a file since the last check. Then
            // the question stays, and says so.
            self.agent_notice(ctx);
            if !self.agent_in_the_way(&what).is_empty() {
                ctx.request_repaint();
                return;
            }
        }
        if let Some(yes) = choice {
            self.git_ui.confirm_discard = None;
            if yes {
                if let Some(root) = self.git.repo.as_ref().map(|r| r.root.clone()) {
                    if !self.discard_start(ctx, what.clone(), move |list| git::discard(&root, list)) {
                        // An assistant began to write just now: the question says so.
                        self.git_ui.confirm_discard = Some(what);
                    }
                }
            }
        }
    }
}

/// View ▸ Compare with Last Commit: the open document against its last commit.
struct Compare {
    /// The document's tab name.
    title: String,
    /// The branch, when known.
    branch: Option<String>,
    lines: Vec<agent::DiffLine>,
    added: usize,
    removed: usize,
    /// Shown instead of (or above) the lines.
    note: Option<String>,
}

impl App {
    /// Builds the comparison of the current text (unsaved changes included)
    /// with the file in the last commit.
    fn open_compare(&mut self) {
        let title = self.tab_labels().get(self.active).cloned().unwrap_or_else(|| self.doc_name());
        let branch = self.git.repo.as_ref().map(|r| r.branch.clone());
        let mut c = Compare { title, branch, lines: Vec::new(), added: 0, removed: 0, note: None };
        match self.path.clone() {
            None => c.note = Some("Save the document in a git repository to compare it with the last commit.".into()),
            Some(p) => match git::head_text(&p) {
                Err(e) => c.note = Some(e),
                Ok(old) => {
                    let new_file = old.is_none();
                    c.lines = agent::diff(old.as_deref().unwrap_or(""), &self.text);
                    for l in &c.lines {
                        match l {
                            agent::DiffLine::Added(_) => c.added += 1,
                            agent::DiffLine::Removed(_) => c.removed += 1,
                            _ => {}
                        }
                    }
                    let mut notes = Vec::new();
                    if new_file {
                        notes.push("This file is new: it isn't in the last commit yet.");
                    } else if c.added + c.removed == 0 {
                        notes.push("No changes since the last commit.");
                        c.lines.clear();
                    }
                    if self.dirty() {
                        notes.push("Includes changes you haven't saved.");
                    }
                    c.note = (!notes.is_empty()).then(|| notes.join(" "));
                }
            },
        }
        self.compare = Some(c);
    }

    fn compare_window(&mut self, ctx: &egui::Context) {
        let Some(c) = self.compare.as_ref() else { return };
        let p = self.pal();
        let mut open = true;
        let mut refresh = false;
        let mut close = false;
        egui::Window::new("Changes Since Last Commit")
            .id(Id::new("compare-window"))
            .open(&mut open)
            .collapsible(false)
            .default_size([620.0, 460.0])
            .min_width(360.0)
            .default_pos(ctx.content_rect().center() - Vec2::new(310.0, 240.0))
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new(&c.title).strong().color(p.heading));
                    if let Some(b) = &c.branch {
                        ui.label(egui::RichText::new(format!("· {b}")).color(p.muted));
                    }
                    if c.added + c.removed > 0 {
                        ui.label(egui::RichText::new(format!("+{}", c.added)).color(Color32::from_rgb(0x2f, 0x9e, 0x44)));
                        ui.label(egui::RichText::new(format!("−{}", c.removed)).color(Color32::from_rgb(0xd0, 0x3a, 0x2f)));
                    }
                });
                if let Some(n) = &c.note {
                    ui.label(egui::RichText::new(n).size(12.0).color(p.muted));
                }
                ui.add_space(4.0);
                if !c.lines.is_empty() {
                    egui::ScrollArea::vertical().auto_shrink([false, true]).max_height(ui.available_height() - 36.0).show(ui, |ui| {
                        agent_panel::diff_view_max(ui, &c.lines, &p, usize::MAX);
                    });
                }
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if ui.button("Refresh").clicked() {
                        refresh = true;
                    }
                    if ui.button("Close").clicked() {
                        close = true;
                    }
                });
            });
        if !open || close {
            self.compare = None;
        } else if refresh {
            self.open_compare();
        }
    }
}

/// `s` made safe for a web address's query.
/// Shows a folder in Finder, File Explorer or the file manager.
fn open_in_file_manager(dir: &Path) {
    #[cfg(target_os = "macos")]
    let _ = std::process::Command::new("open").arg(dir).spawn();
    #[cfg(target_os = "windows")]
    let _ = std::process::Command::new("explorer").arg(dir).spawn();
    #[cfg(all(not(target_os = "macos"), not(target_os = "windows")))]
    let _ = std::process::Command::new("xdg-open").arg(dir).spawn();
}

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
                menu::Entry::Recent | menu::Entry::ThemeList(_) => {}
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

/// Dragging a selection near or past the top or bottom of the page scrolls
/// it, so the selection goes on into text that isn't in view yet; the
/// further, the faster. Returns how far to scroll (points, down positive);
/// the caller moves the page by exactly that much, without egui's scroll
/// animation, which restarted every frame and barely moved.
fn autoscroll_while_selecting(ui: &mut egui::Ui, o: &egui::text_edit::TextEditOutput) -> f32 {
    let r = &o.response.response;
    if !r.dragged_by(egui::PointerButton::Primary) {
        return 0.0;
    }
    let Some(pos) = ui.input(|i| i.pointer.latest_pos()) else { return 0.0 };
    let view = ui.clip_rect();
    // Scrolling starts in a band along the edge (a full-screen window leaves
    // no room below it for the mouse), then speeds up the deeper the pointer
    // goes into the band and beyond it.
    let band = (view.height() * 0.08).clamp(24.0, 48.0);
    let past = if pos.y > view.bottom() - band {
        pos.y - (view.bottom() - band)
    } else if pos.y < view.top() + band {
        pos.y - (view.top() + band)
    } else {
        return 0.0;
    };
    // Points a frame: about 2 at the band's edge, 12 at the window's edge, up to 50 well past it.
    let step = (2.0 + past.abs() * 0.4).min(50.0) * past.signum();
    if std::env::var_os("MW_DEBUG_DRAG").is_some() {
        eprintln!("autoscroll view {:?} pointer {:?} step {step:.1}", view.y_range(), pos.y);
    }
    ui.ctx().request_repaint();
    step
}

/// An editor's own background, selection and caret colours (its theme's).
fn paint_editor_ground(ui: &mut egui::Ui, p: &Palette, app_bg: Color32) {
    // The whole pane (in side by side, up to the divider).
    ui.painter().rect_filled(ui.clip_rect(), 0.0, p.bg);
    let v = ui.visuals_mut();
    v.selection.bg_fill = p.selection;
    v.text_cursor.stroke.color = p.text;
    v.extreme_bg_color = p.bg;
    v.panel_fill = p.bg;
    v.window_fill = p.bg;
    // egui fades the page's edges in the panel's (the app's) colour: off on another background.
    if p.bg != app_bg {
        ui.spacing_mut().scroll.fade.strength = 0.0;
    }
}

/// What the right-click menu's spelling part chose.
enum SpellPick {
    Replace(usize, usize, String),
    Learn(String),
    Ignore(String),
}

/// Spelling suggestions for the misspelled word under the pointer, then
/// Learn Spelling and Ignore Spelling, as in Typora's (and macOS's) menu.
fn spelling_menu(ui: &mut egui::Ui, w: &(usize, usize, String, Vec<String>)) -> Option<SpellPick> {
    let (a, b, word, sugg) = w;
    let mut pick = None;
    ui.set_min_width(220.0);
    if sugg.is_empty() {
        ui.add_enabled(false, egui::Button::new("No Guesses Found"));
    }
    for s in sugg {
        if ui.add(egui::Button::new(egui::RichText::new(s).strong())).clicked() {
            pick = Some(SpellPick::Replace(*a, *b, s.clone()));
            ui.close();
        }
    }
    ui.separator();
    if ui.button("Learn Spelling").clicked() {
        pick = Some(SpellPick::Learn(word.clone()));
        ui.close();
    }
    if ui.button("Ignore Spelling").clicked() {
        pick = Some(SpellPick::Ignore(word.clone()));
        ui.close();
    }
    ui.separator();
    pick
}

impl App {
    fn spell_apply(&mut self, ctx: &egui::Context, pick: SpellPick) {
        match pick {
            SpellPick::Replace(a, b, with) => {
                let (ba, bb) = (find::byte_of(&self.text, a), find::byte_of(&self.text, b));
                if ba <= bb && bb <= self.text.len() {
                    let mut t = self.text.clone();
                    t.replace_range(ba..bb, &with);
                    self.agent_apply(ctx, t);
                    let end = a + with.chars().count();
                    self.select_range(ctx, end, end, true);
                }
            }
            SpellPick::Learn(w) => {
                spell::learn(&w);
                self.spell.refresh();
            }
            SpellPick::Ignore(w) => {
                spell::ignore(&w);
                self.spell.refresh();
            }
        }
    }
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

/// Makes the empty document chosen in File ▸ New File's save window, with
/// ".md" added to a name without an ending. Only a file with exactly the name
/// chosen is replaced: the save window has asked about that one, not about
/// the name with ".md".
fn make_document(chosen: PathBuf) -> (PathBuf, std::io::Result<()>) {
    if chosen.extension().is_some() && chosen.exists() {
        let made = std::fs::write(&chosen, "");
        return (chosen, made);
    }
    let mut p = chosen;
    if p.extension().is_none() {
        p.set_extension("md");
    }
    let made = std::fs::File::create_new(&p).map(|_| ());
    (p, made)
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
    // File ▸ New Window starts a copy with --new-window: it runs on its own
    // instead of handing over to (or taking files for) the first one.
    let mut new_window = false;
    while let Some(a) = args.next() {
        if a == "--screenshot" {
            shot = args.next().map(PathBuf::from);
        } else if a == "--new-window" {
            new_window = true;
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
    // One MarkCraft at a time: a file opened while it runs goes to that window.
    let ctx_slot: Arc<std::sync::OnceLock<egui::Context>> = Arc::new(std::sync::OnceLock::new());
    let mut handed_over = None;
    if shot.is_none() && !new_window {
        let (handed_on, rx) = instance::start(&file.iter().cloned().collect::<Vec<_>>(), ctx_slot.clone());
        if handed_on {
            return Ok(());
        }
        handed_over = rx;
    }
    eframe::run_native(
        "MarkCraft",
        options,
        Box::new(move |cc| {
            let _ = ctx_slot.set(cc.egui_ctx.clone());
            let mut app = App::new(cc, file, shot);
            app.handed_over = handed_over;
            app.note_session();
            Ok(Box::new(app))
        }),
    )
}

#[cfg(test)]
impl App {
    /// A window for tests, without the person's settings, which it never saves
    /// either (as in a --screenshot run).
    /// Discards the changes to these files, which already happened on disk.
    pub(crate) fn discarded_for_test(&mut self, files: &[PathBuf]) {
        let ctx = egui::Context::default();
        let change = |p: &PathBuf| git::Change { path: p.clone(), rel: p.file_name().unwrap().to_string_lossy().into(), from: None, kind: git::Kind::Modified };
        self.discard_start(&ctx, ToDiscard::new(files.iter().map(change).collect()), |_| Ok(()));
        while self.discarding() {
            self.git_poll(&ctx);
        }
    }

    pub(crate) fn for_test() -> App {
        agent::NO_SAVE.store(true, std::sync::atomic::Ordering::Relaxed);
        App::blank(channel(), false, Some(PathBuf::new()))
    }
}

/// Makes a file read-only, so that saving it fails, or writable again.
#[cfg(test)]
pub(crate) fn lock_file(p: &Path, locked: bool) {
    let mut m = std::fs::metadata(p).unwrap().permissions();
    #[cfg(unix)]
    std::os::unix::fs::PermissionsExt::set_mode(&mut m, if locked { 0o444 } else { 0o644 });
    #[cfg(not(unix))]
    m.set_readonly(locked);
    std::fs::set_permissions(p, m).unwrap();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_document_never_empties_a_file_nobody_agreed_to_replace() {
        let dir = std::env::temp_dir().join(format!("markcraft-new-document-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let notes = dir.join("Notes.md");
        std::fs::write(&notes, "months of work").unwrap();
        // "Notes" was typed: the save window saw no such file and didn't ask.
        let (p, made) = make_document(dir.join("Notes"));
        assert_eq!(p, notes);
        assert_eq!(made.unwrap_err().kind(), std::io::ErrorKind::AlreadyExists);
        assert_eq!(std::fs::read_to_string(&notes).unwrap(), "months of work");
        // Replacing a file called "Notes" doesn't mean "Notes.md" either.
        std::fs::write(dir.join("Notes"), "plain").unwrap();
        assert!(make_document(dir.join("Notes")).1.is_err());
        assert_eq!(std::fs::read_to_string(&notes).unwrap(), "months of work");
        assert_eq!(std::fs::read_to_string(dir.join("Notes")).unwrap(), "plain");
        // A free name is made, with ".md" only when it has no ending.
        for (typed, name) in [("Plan", "Plan.md"), ("Diary.markdown", "Diary.markdown")] {
            let (p, made) = make_document(dir.join(typed));
            made.unwrap();
            assert_eq!((p.clone(), std::fs::read_to_string(&p).unwrap()), (dir.join(name), String::new()));
        }
        // "Notes.md" itself was chosen, and the save window asked.
        make_document(notes.clone()).1.unwrap();
        assert_eq!(std::fs::read_to_string(&notes).unwrap(), "");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn closing_asks_about_unsaved_changes_in_any_tab() {
        let mut app = App::for_test();
        assert!(!app.asks_before_closing());
        app.text = "new".into();
        assert!(app.asks_before_closing(), "in front");
        app.saved_text = "new".into();
        app.docs.push(Doc { text: "new".into(), ..Default::default() });
        assert!(app.asks_before_closing(), "in the background");
        // Once answered, it's closing: a second quit isn't held up.
        app.allow_close = true;
        assert!(!app.asks_before_closing());
    }

    /// Runs frames of the whole window as eframe does, with `events` and the
    /// close button (or on the Mac also a quit) in the first, until it closes.
    fn close_with(app: &mut App, ctx: &egui::Context, events: Vec<egui::Event>, quit: bool) {
        let mut frame = eframe::Frame::_new_kittest();
        let mut close = !quit;
        #[cfg(target_os = "macos")]
        if quit {
            macos_open::put_off_for_test();
        }
        let mut events = Some(events);
        for _ in 0..10 {
            let mut raw = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1200.0, 900.0))),
                events: events.take().unwrap_or_default(),
                focused: true,
                ..Default::default()
            };
            if close {
                raw.viewports.entry(egui::ViewportId::ROOT).or_default().events.push(egui::ViewportEvent::Close);
            }
            eframe::App::raw_input_hook(app, ctx, &mut raw);
            let mut out = ctx.run_ui(raw, |ui| eframe::App::ui(app, ui, &mut frame));
            out.textures_delta.clear();
            let sent = &out.viewport_output[&egui::ViewportId::ROOT].commands;
            if close && !sent.contains(&egui::ViewportCommand::CancelClose) {
                return;
            }
            close = sent.contains(&egui::ViewportCommand::Close);
        }
        panic!("the window never closed");
    }

    #[test]
    fn input_that_came_before_closing_is_saved() {
        let dir = std::env::temp_dir().join(format!("markcraft-close-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("a.md");
        let mut wrong = Vec::new();
        for quit in if cfg!(target_os = "macos") { &[false, true][..] } else { &[false][..] } {
            for unsaved in [false, true] {
                // The menu's Paste and Cut take a frame more than ⌘V's or a key's own event.
                for how in ["nothing", "key", "paste", "menu paste", "menu cut"] {
                    std::fs::write(&file, "one\n").unwrap();
                    let ctx = egui::Context::default();
                    setup_fonts(&ctx, None, None, None);
                    let mut app = App::for_test();
                    app.auto_save = true;
                    app.spell_on = false;
                    app.path = Some(file.clone());
                    app.saved_text = "one\n".into();
                    app.text = if unsaved { "one\nA" } else { "one\n" }.into();
                    let end = app.text.chars().count();
                    let mut frame = eframe::Frame::_new_kittest();
                    for _ in 0..3 {
                        app.select_range(&ctx, if how == "menu cut" { end - 1 } else { end }, end, true);
                        ctx.run_ui(Default::default(), |ui| eframe::App::ui(&mut app, ui, &mut frame)).textures_delta.clear();
                    }
                    let start = app.text.clone();
                    let mut events = Vec::new();
                    match how {
                        "key" => events.push(egui::Event::Text("B".into())),
                        "paste" => events.push(egui::Event::Paste("B".into())),
                        "menu paste" => app.raw_events.push(egui::Event::Paste("B".into())),
                        "menu cut" => app.cmd_tx.send(Cmd::Cut).unwrap(),
                        _ => {}
                    }
                    let want = match how {
                        "nothing" => start,
                        "menu cut" => start[..start.len() - 1].to_string(),
                        _ => start + "B",
                    };
                    close_with(&mut app, &ctx, events, *quit);
                    let got = std::fs::read_to_string(&file).unwrap();
                    if got != want || app.text != want {
                        wrong.push(format!("quit {quit}, unsaved {unsaved}, {how}: file {got:?}, editor {:?}, wanted {want:?}", app.text));
                    }
                }
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
        assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
    }

    /// What eframe does with the close button while the window isn't drawn:
    /// `logic` only, and it closes unless the commands say `CancelClose`.
    fn close_undrawn(app: &mut App, ctx: &egui::Context, time: f64, events: &[egui::Event]) -> Vec<egui::ViewportCommand> {
        let mut frame = eframe::Frame::_new_kittest();
        let mut raw = egui::RawInput { time: Some(time), events: events.to_vec(), ..Default::default() };
        raw.viewports.entry(egui::ViewportId::ROOT).or_default().events.push(egui::ViewportEvent::Close);
        eframe::App::raw_input_hook(app, ctx, &mut raw);
        let mut out = ctx.run_logic(&raw, |ctx| eframe::App::logic(app, ctx, &mut frame));
        out.viewport_commands.remove(&egui::ViewportId::ROOT).unwrap_or_default()
    }

    /// Runs a frame of the visible window as eframe does. Returns whether it
    /// closes, and whether it asks to be closed next.
    fn draw_frame(app: &mut App, ctx: &egui::Context, time: f64, events: Vec<egui::Event>, close: bool) -> (bool, bool) {
        let out = frame_output(app, ctx, time, events, close);
        let sent = &out.viewport_output[&egui::ViewportId::ROOT].commands;
        (close && !sent.contains(&egui::ViewportCommand::CancelClose), sent.contains(&egui::ViewportCommand::Close))
    }

    /// Where the editor draws the place before character `at` of its text. (Not
    /// the same everywhere: Windows and Linux have the menu bar above it.)
    fn place_in_text(app: &mut App, ctx: &egui::Context, time: f64, at: usize) -> Pos2 {
        let out = frame_output(app, ctx, time, vec![], false);
        let found = out.shapes.iter().find_map(|s| match &s.shape {
            egui::Shape::Text(t) if t.galley.text() == app.text => Some(t.pos + t.galley.pos_from_cursor(egui::text::CCursor::new(at)).center().to_vec2()),
            _ => None,
        });
        found.expect("the text is drawn")
    }

    pub(crate) fn frame_output(app: &mut App, ctx: &egui::Context, time: f64, events: Vec<egui::Event>, close: bool) -> egui::FullOutput {
        frame_sized(app, ctx, Vec2::new(1200.0, 900.0), time, events, close)
    }

    pub(crate) fn frame_sized(app: &mut App, ctx: &egui::Context, size: Vec2, time: f64, events: Vec<egui::Event>, close: bool) -> egui::FullOutput {
        let mut frame = eframe::Frame::_new_kittest();
        let mut raw = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
            time: Some(time),
            events,
            focused: true,
            ..Default::default()
        };
        if close {
            raw.viewports.entry(egui::ViewportId::ROOT).or_default().events.push(egui::ViewportEvent::Close);
        }
        eframe::App::raw_input_hook(app, ctx, &mut raw);
        let mut out = ctx.run_ui(raw, |ui| {
            eframe::App::logic(app, &ui.ctx().clone(), &mut frame);
            eframe::App::ui(app, ui, &mut frame);
        });
        out.textures_delta.clear();
        out
    }

    #[test]
    fn closing_a_window_that_isnt_drawn_never_loses_text() {
        let dir = std::env::temp_dir().join(format!("markcraft-close-undrawn-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let drafts = dir.join("Drafts");
        std::fs::create_dir_all(&drafts).unwrap();
        let file = dir.join("a.md");
        let mut wrong = Vec::new();
        for auto_save in [false, true] {
            for (unsaved, typed, menu) in [(false, false, false), (true, false, false), (false, true, false), (true, true, false), (false, false, true)] {
                let what = format!("auto save {auto_save}, unsaved {unsaved}, typed {typed}, menu {menu}");
                std::fs::write(&file, "one\n").unwrap();
                let ctx = egui::Context::default();
                setup_fonts(&ctx, None, None, None);
                let mut app = App::for_test();
                app.auto_save = auto_save;
                app.spell_on = false;
                app.drafts.dir = Some(drafts.clone());
                app.path = Some(file.clone());
                app.saved_text = "one\n".into();
                app.text = if unsaved { "one\nA" } else { "one\n" }.into();
                let end = app.text.chars().count();
                for i in 0..3 {
                    app.select_range(&ctx, end, end, true);
                    draw_frame(&mut app, &ctx, i as f64 / 60.0, vec![], false);
                }
                let mut want = app.text.clone();
                let mut events = Vec::new();
                if typed {
                    events.push(egui::Event::Text("B".into()));
                    want.push('B');
                }
                if menu {
                    app.cmd_tx.send(Cmd::Cut).unwrap();
                }

                use egui::ViewportCommand as V;
                let sent = close_undrawn(&mut app, &ctx, 1.0, &events);
                let stays = sent.contains(&V::CancelClose);
                if stays != (unsaved || typed || menu) {
                    wrong.push(format!("{what}: stays open: {stays}"));
                    continue;
                }
                if !stays {
                    continue;
                }
                if !sent.contains(&V::Minimized(false)) || !sent.contains(&V::Focus) {
                    wrong.push(format!("{what}: not brought back: {sent:?}"));
                }
                let kept = std::fs::read_dir(&drafts).unwrap().flatten().filter(|e| e.path().extension().is_some_and(|x| x == "md"));
                let kept: Vec<String> = kept.map(|e| std::fs::read_to_string(e.path()).unwrap()).collect();
                if kept != if unsaved { vec!["one\nA".to_string()] } else { vec![] } {
                    wrong.push(format!("{what}: drafts {kept:?}"));
                }
                // Back on screen it takes in the input, saves and closes. (With
                // Auto Save off it asks, which a test can't answer.)
                if auto_save {
                    let (mut close, mut closed) = (false, false);
                    for i in 0..6 {
                        let (gone, again) = draw_frame(&mut app, &ctx, 1.1 + i as f64 / 60.0, std::mem::take(&mut events), close);
                        closed |= gone;
                        close = again;
                    }
                    let got = std::fs::read_to_string(&file).unwrap();
                    if !closed || got != want {
                        wrong.push(format!("{what}: closed {closed}, file {got:?}, wanted {want:?}"));
                    }
                }
                let _ = std::fs::remove_dir_all(&drafts);
                std::fs::create_dir_all(&drafts).unwrap();
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
        assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
    }

    #[test]
    fn a_window_that_cant_be_shown_closes_in_the_end() {
        use egui::ViewportCommand::CancelClose;
        let dir = std::env::temp_dir().join(format!("markcraft-close-unshown-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let ctx = egui::Context::default();
        let mut app = App::for_test();
        app.drafts.dir = Some(dir.clone());
        app.text = "new".into();
        assert!(close_undrawn(&mut app, &ctx, 1.0, &[]).contains(&CancelClose));
        assert!(close_undrawn(&mut app, &ctx, 2.0, &[]).contains(&CancelClose), "too soon");
        let since = app.close_waits.unwrap();
        app.close_waits = since.checked_sub(GIVE_UP);
        app.text = "newer".into();
        assert!(!close_undrawn(&mut app, &ctx, 12.0, &[]).contains(&CancelClose));
        let kept = std::fs::read_dir(&dir).unwrap().flatten().find(|e| e.path().extension().is_some_and(|x| x == "md")).unwrap();
        assert_eq!(std::fs::read_to_string(kept.path()).unwrap(), "newer");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The texts of the drafts in `dir`, sorted.
    fn drafts_in(dir: &Path) -> Vec<String> {
        let files = std::fs::read_dir(dir).map(|rd| rd.flatten().map(|e| e.path()).collect::<Vec<_>>()).unwrap_or_default();
        let mut all: Vec<String> = files.iter().filter(|p| p.extension().is_some_and(|x| x == "md")).map(|p| std::fs::read_to_string(p).unwrap()).collect();
        all.sort();
        all
    }

    #[test]
    fn saving_just_before_quitting_leaves_no_draft() {
        let dir = std::env::temp_dir().join(format!("markcraft-save-quit-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let ctx = egui::Context::default();
        setup_fonts(&ctx, None, None, None);
        let mut app = App::for_test();
        app.spell_on = false;
        app.drafts.dir = Some(dir.join("Drafts"));
        app.path = Some(dir.join("a.md"));
        app.text = "front".into();
        app.docs.push(Doc { text: "behind".into(), path: Some(dir.join("b.md")), ..Default::default() });
        // The quit writes the drafts, then the frame saves, and MarkCraft is gone.
        #[cfg(target_os = "macos")]
        app.quit_asked(&ctx);
        #[cfg(not(target_os = "macos"))]
        app.write_drafts();
        assert_eq!(drafts_in(&dir.join("Drafts")), ["behind", "front"]);
        app.cmds.push(Cmd::SaveAll);
        // The check every few seconds was just done, and doesn't clean up.
        app.drafts.last_tick = 1.0;
        draw_frame(&mut app, &ctx, 1.0, vec![], false);
        assert_eq!(std::fs::read_to_string(dir.join("a.md")).unwrap(), "front");
        assert!(!app.asks_before_closing());
        assert_eq!(std::fs::read_dir(dir.join("Drafts")).unwrap().count(), 0, "drafts and their notes");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn only_text_that_was_declined_loses_its_draft() {
        let root = std::env::temp_dir().join(format!("markcraft-declined-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        // How it's closed, the answer, and the drafts left ("other" is another window's).
        for (how, answer, left) in [
            ("tab", Some(Answer::DontSave), &["behind", "other"][..]),
            ("tab", Some(Answer::Cancel), &["behind", "front", "other"]),
            ("folder", Some(Answer::DontSave), &["other"]),
            ("folder", Some(Answer::Cancel), &["behind", "front", "other"]),
            ("window", Some(Answer::DontSave), &["other"]),
            ("window", Some(Answer::Cancel), &["behind", "front", "other"]),
            ("forced", None, &["behind", "front", "other"]),
        ] {
            let what = format!("{how}, {answer:?}");
            let dir = root.join("Drafts");
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join("0000000000000001.md"), "other").unwrap();
            std::fs::write(root.join("a.md"), "").unwrap();
            std::fs::write(root.join("b.md"), "").unwrap();
            let ctx = egui::Context::default();
            setup_fonts(&ctx, None, None, None);
            let mut app = App::for_test();
            app.spell_on = false;
            app.drafts.dir = Some(dir.clone());
            app.drafts.answer = answer;
            (app.folder, app.path) = (Some(root.clone()), Some(root.join("a.md")));
            app.text = "front".into();
            app.docs.push(Doc { text: "behind".into(), path: Some(root.join("b.md")), ..Default::default() });
            app.write_drafts();
            assert_eq!(drafts_in(&dir), ["behind", "front", "other"], "{what}");
            match how {
                "tab" => app.close_tab(&ctx, 0),
                "folder" => app.close_folder(&ctx),
                "window" => {
                    let (_, close) = draw_frame(&mut app, &ctx, 1.0, vec![], true);
                    assert_eq!(close, answer == Some(Answer::DontSave), "{what}");
                    // The frame it closes in writes nothing again.
                    draw_frame(&mut app, &ctx, 20.0, vec![], close);
                }
                _ => {
                    app.close_waits = std::time::Instant::now().checked_sub(GIVE_UP);
                    assert!(!close_undrawn(&mut app, &ctx, 1.0, &[]).contains(&egui::ViewportCommand::CancelClose), "{what}");
                }
            }
            assert_eq!(app.drafts.asked.len(), usize::from(answer.is_some()) * if (how, answer) == ("folder", Some(Answer::DontSave)) { 2 } else { 1 }, "{what}");
            if how != "forced" {
                app.write_drafts();
            }
            assert_eq!(drafts_in(&dir), left, "{what}");
            let _ = std::fs::remove_dir_all(&root);
        }
    }

    /// An assistant that isn't there is asked about `file`, which is in front.
    fn ask_assistant(ctx: &egui::Context, file: &Path) -> App {
        let mut app = App::for_test();
        app.spell_on = false;
        app.load(file);
        let s = &mut app.agent.settings;
        (s.selected, s.auto_edits) = (0, false);
        s.agents[0].kind = agent::Kind::Acp;
        s.agents[0].command = "markcraft-no-such-agent".into();
        app.agent_say(ctx, "Improve this");
        app
    }

    #[test]
    fn the_question_says_what_happens_to_an_assistants_change() {
        assert_eq!(undecided_question(&[], "Save"), "");
        assert_eq!(
            undecided_question(&[String::new()], "Save"),
            "\n\nThe assistant changed this file and you haven't accepted or rejected it. Save replaces its version with your text. Don't Save keeps its version."
        );
        assert!(undecided_question(&["a.md".into()], "Save All").contains("changed “a.md” and"));
        assert!(undecided_question(&["a.md".into(), "b.md".into()], "Save All").contains(":\na.md\nb.md\nSave All replaces"));
    }

    #[test]
    fn closing_asks_about_an_assistants_change_and_auto_save_leaves_it() {
        let dir = std::env::temp_dir().join(format!("markcraft-undecided-{}", std::process::id()));
        // `noticed`: before the frame, as for a window that isn't drawn; the turn ends meanwhile.
        // `away`: how long the window is hidden then, before it's shown to ask.
        for (how, noticed, away) in
            [("tab", false, 0.01), ("window", false, 0.01), ("window", true, 0.01), ("window", true, 60.0), ("hidden", true, 60.0), ("quit", false, 0.01), ("quit", true, 0.01), ("quit", true, 60.0)]
        {
            for answer in [Answer::Cancel, Answer::DontSave, Answer::Save] {
                if how == "quit" && !cfg!(target_os = "macos") {
                    continue;
                }
                let what = format!("{how}, noticed {noticed}, away {away}, {answer:?}");
                let _ = std::fs::remove_dir_all(&dir);
                std::fs::create_dir_all(&dir).unwrap();
                let (file, drafts) = (dir.join("a.md"), dir.join("Drafts"));
                std::fs::write(&file, "mine\n").unwrap();
                let ctx = egui::Context::default();
                setup_fonts(&ctx, None, None, None);
                let mut app = ask_assistant(&ctx, &file);
                app.auto_save = true;
                app.drafts.dir = Some(drafts.clone());
                app.drafts.answer = Some(answer);
                // The last edit was long ago, so Auto Save doesn't wait.
                let long_ago = egui::RawInput { time: Some(1.0), ..Default::default() };
                ctx.run_ui(long_ago, |ui| app.drafts_tick(&ui.ctx().clone())).textures_delta.clear();
                std::fs::write(&file, "the assistant's\n").unwrap();
                let mut time = 100.0;
                if noticed {
                    app.agent_notice(&ctx);
                    assert_eq!(drafts_in(&drafts), ["mine\n"], "{what}");
                    for _ in 0..500 {
                        time += 0.001;
                        draw_frame(&mut app, &ctx, time, vec![], false);
                        if !app.agent_at_file(0) {
                            break;
                        }
                        std::thread::sleep(std::time::Duration::from_millis(5));
                    }
                    assert!(!app.agent_at_file(0), "{what}: the turn has ended");
                    if away > 1.0 {
                        // It's seen a little longer: Auto Save's wait starts, and isn't over.
                        time += 1.0;
                        draw_frame(&mut app, &ctx, time, vec![], false);
                        assert_eq!(std::fs::read_to_string(&file).unwrap(), "the assistant's\n", "{what}");
                    }
                }
                if how == "tab" {
                    app.close_tab(&ctx, 0);
                } else {
                    #[cfg(target_os = "macos")]
                    if how == "quit" {
                        app.quit_asked(&ctx);
                        macos_open::put_off_for_test();
                    }
                    if how == "hidden" {
                        assert!(close_undrawn(&mut app, &ctx, time + away - 0.01, &[]).contains(&egui::ViewportCommand::CancelClose), "{what}");
                    }
                    let (_, close) = draw_frame(&mut app, &ctx, time + away, vec![], how == "window");
                    assert_eq!(close, answer != Answer::Cancel, "{what}");
                }
                assert_eq!(app.drafts.asked.len(), 1, "{what}");
                assert!(app.drafts.asked[0].ends_with(&undecided_question(&[String::new()], "Save")), "{what}: {:?}", app.drafts.asked);
                let want = if answer == Answer::Save { "mine\n" } else { "the assistant's\n" };
                assert_eq!(std::fs::read_to_string(&file).unwrap(), want, "{what}");
                if answer == Answer::Cancel {
                    app.write_drafts();
                }
                // (A closed tab's assistant is still at work, and can change what was just saved.)
                let kept = answer == Answer::Cancel || how == "tab" && answer == Answer::Save;
                assert_eq!(drafts_in(&drafts), if kept { &["mine\n"][..] } else { &[] }, "{what}");
                if how == "tab" && answer == Answer::Save {
                    turn_ends(&mut app, &ctx, &file, 200.0);
                    app.write_drafts();
                    assert!(drafts_in(&drafts).is_empty(), "{what}: the turn is over");
                }
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_window_that_isnt_drawn_looks_for_an_assistants_change_before_it_closes() {
        let dir = std::env::temp_dir().join(format!("markcraft-undrawn-change-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("a.md");
        std::fs::write(&file, "mine\n").unwrap();
        let ctx = egui::Context::default();
        let mut app = ask_assistant(&ctx, &file);
        app.drafts.dir = Some(dir.join("Drafts"));
        std::fs::write(&file, "the assistant's\n").unwrap();
        assert_eq!(app.unsaved_count(), 0, "nobody knows yet");
        let sent = close_undrawn(&mut app, &ctx, 1.0, &[]);
        assert!(sent.contains(&egui::ViewportCommand::CancelClose) && sent.contains(&egui::ViewportCommand::Minimized(false)), "{sent:?}");
        assert_eq!((drafts_in(&dir.join("Drafts")), app.agent_undecided(0)), (vec!["mine\n".to_string()], true));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Windows can end MarkCraft while a box is open, and nothing is written then.
    #[test]
    fn the_drafts_are_current_when_a_box_opens_that_no_command_asked_for() {
        let all = std::env::temp_dir().join(format!("markcraft-box-drafts-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&all);
        for how in ["tab button", "auto save", "opening", "saving"] {
            let dir = all.join(how); // (see `asked_about_a` in agent_panel.rs)
            std::fs::create_dir_all(&dir).unwrap();
            let (file, drafts) = (dir.join("a.md"), dir.join("Drafts"));
            std::fs::write(&file, "one\n").unwrap();
            let ctx = egui::Context::default();
            setup_fonts(&ctx, None, None, None);
            let mut app = App::for_test();
            app.spell_on = false;
            app.load(&file);
            app.sidebar = false;
            app.drafts.dir = Some(drafts.clone());
            app.drafts.answer = Some(Answer::Cancel);
            question::count_boxes();
            // The drafts are written now, and next at 6 s.
            draw_frame(&mut app, &ctx, 1.0, vec![], false);
            app.text.push_str("typed\n");
            draw_frame(&mut app, &ctx, 1.5, vec![], false);
            assert!(drafts_in(&drafts).is_empty(), "{how}: not yet");
            match how {
                "tab button" => {
                    // The × of the only tab, once the pointer is over it.
                    let at = Pos2::new(22.0, 47.0);
                    let button = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
                    for (i, events) in [vec![egui::Event::PointerMoved(at)], vec![], vec![button(true)], vec![button(false)]].into_iter().enumerate() {
                        draw_frame(&mut app, &ctx, 1.6 + i as f64 / 60.0, events, false);
                    }
                    assert_eq!(app.drafts.asked.len(), 1, "{how}");
                }
                "auto save" => {
                    app.auto_save = true;
                    // A folder in its place can't be written to, on any system.
                    std::fs::remove_file(&file).unwrap();
                    std::fs::create_dir(&file).unwrap();
                    draw_frame(&mut app, &ctx, 5.0, vec![], false);
                    assert_eq!(question::count_boxes(), 1, "{how}");
                }
                "opening" => {
                    app.open_file(&ctx, &dir.join("gone.md"));
                    assert_eq!(question::count_boxes(), 1, "{how}");
                }
                _ => {
                    assert!(!app.save_to(dir.clone()));
                    assert_eq!(question::count_boxes(), 1, "{how}");
                }
            }
            assert_eq!(drafts_in(&drafts), ["one\ntyped\n"], "{how}");
        }
        let _ = std::fs::remove_dir_all(&all);
    }

    /// Letters in the same frame as what opens a box: they're in their own
    /// document, and in its draft, when the box opens.
    #[test]
    fn letters_that_come_with_a_box_are_in_the_draft_before_it_opens() {
        let all = std::env::temp_dir().join(format!("markcraft-box-letters-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&all);
        let mut wrong = Vec::new();
        for how in ["tab button", "other tab's button", "middle click", "press and release apart", "auto save", "handed over", "handed over, undrawn", "handed over behind a press"] {
            let dir = all.join(how); // (see `asked_about_a` in agent_panel.rs)
            std::fs::create_dir_all(&dir).unwrap();
            let (file, drafts) = (dir.join("a.md"), dir.join("Drafts"));
            std::fs::write(&file, "one\n").unwrap();
            let ctx = egui::Context::default();
            setup_fonts(&ctx, None, None, None);
            let mut app = App::for_test();
            app.spell_on = false;
            app.load(&file);
            app.sidebar = false;
            app.drafts.dir = Some(drafts.clone());
            app.drafts.answer = Some(Answer::Cancel);
            if how == "other tab's button" {
                app.docs.push(Doc { text: "other".into(), ..Default::default() });
            }
            question::count_boxes();
            // The editor has the keyboard. The drafts are written now, and next at 6 s.
            for i in 0..3 {
                app.select_range(&ctx, 4, 4, true);
                draw_frame(&mut app, &ctx, 1.0 + f64::from(i) / 60.0, vec![], false);
            }
            let letters = || ["Q", "R"].map(|t| egui::Event::Text(t.into())).to_vec();
            // (The × only takes the main button; the rest of the tab takes the middle one.)
            let mut at = Pos2::new(match how { "other tab's button" => 602.0, "middle click" => 200.0, _ => 22.0 }, 47.0);
            if how == "handed over behind a press" {
                // To the right of the last line's end.
                at = place_in_text(&mut app, &ctx, 1.05, 4) + Vec2::new(200.0, 0.0);
            }
            let button = |button, pressed| egui::Event::PointerButton { pos: at, button, pressed, modifiers: Modifiers::NONE };
            use egui::PointerButton::{Middle, Primary};
            for i in 0..2 {
                draw_frame(&mut app, &ctx, 1.1 + f64::from(i) / 60.0, vec![egui::Event::PointerMoved(at)], false);
            }
            let mut frames = vec![letters()];
            let (tx, rx) = channel();
            app.handed_over = Some(rx);
            let mut time = 1.2;
            match how {
                "middle click" => frames[0].extend([button(Middle, true), button(Middle, false)]),
                "press and release apart" => {
                    frames[0].push(button(Primary, true));
                    frames.push(vec![button(Primary, false)]);
                }
                "auto save" => {
                    // Text from before, and a folder where the file was.
                    app.text.push_str("two\n");
                    app.auto_save = true;
                    std::fs::remove_file(&file).unwrap();
                    std::fs::create_dir(&file).unwrap();
                    draw_frame(&mut app, &ctx, time, vec![], false);
                    assert_eq!(question::count_boxes(), 0, "{how}: not yet");
                    time = 5.0;
                }
                "handed over" | "handed over, undrawn" => tx.send(dir.join("gone.md")).unwrap(),
                // The press is still held when the file comes, and so is the second letter then.
                "handed over behind a press" => {
                    let r = frames[0].pop().unwrap();
                    draw_frame(&mut app, &ctx, time, vec![frames[0].remove(0), button(Primary, true)], false);
                    frames[0] = vec![button(Primary, false), r];
                    time += 1.0 / 60.0;
                    tx.send(dir.join("gone.md")).unwrap();
                }
                _ => frames[0].extend([button(Primary, true), button(Primary, false)]),
            }
            if how == "handed over, undrawn" {
                // eframe keeps what `logic` alone had for the next frame that's drawn.
                let mut frame = eframe::Frame::_new_kittest();
                let mut raw = egui::RawInput { time: Some(time), events: frames.remove(0), ..Default::default() };
                eframe::App::raw_input_hook(&mut app, &ctx, &mut raw);
                let out = ctx.run_logic(&raw, |ctx| eframe::App::logic(&mut app, ctx, &mut frame));
                let shown = &out.viewport_commands[&egui::ViewportId::ROOT];
                assert!(shown.contains(&egui::ViewportCommand::Minimized(false)), "{how}: the window comes to take it in");
                frames.push(raw.events);
            }
            let mut opened = 0;
            let mut frames = frames.into_iter();
            for i in 0..6 {
                draw_frame(&mut app, &ctx, time + f64::from(i) / 60.0, frames.next().unwrap_or_default(), false);
                opened = question::count_boxes() + app.drafts.asked.len();
                if opened > 0 {
                    break;
                }
            }
            assert_eq!(opened, 1, "{how}: one box");
            let want = if how == "auto save" { "one\nQRtwo\n" } else { "one\nQR" };
            let kept = drafts_in(&drafts);
            let texts: Vec<_> = (0..app.docs.len()).map(|i| if i == app.active { app.text.clone() } else { app.docs[i].text.clone() }).collect();
            let expect = match how {
                "other tab's button" => vec![want, "other"],
                "handed over" | "handed over, undrawn" | "handed over behind a press" => vec![want, ""],
                _ => vec![want],
            };
            if !kept.iter().any(|t| t == want) || texts != expect {
                wrong.push(format!("{how}: drafts {kept:?}, documents {texts:?}"));
            }
        }
        let _ = std::fs::remove_dir_all(&all);
        assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
    }

    /// The buttons that open a system window, which tests can't answer: here
    /// someone signs out of Windows in that frame, so nothing opens yet.
    #[test]
    fn a_button_that_opens_a_box_waits_for_the_letters_and_for_signing_out() {
        use question::{SignOut, sign_out_for_test};
        let dir = std::env::temp_dir().join(format!("markcraft-button-letters-{}", std::process::id()));
        for how in ["×", "Allow Access…", "Choose…"] {
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            let (file, drafts) = (dir.join("a.md"), dir.join("Drafts"));
            std::fs::write(&file, "one\n").unwrap();
            let ctx = egui::Context::default();
            setup_fonts(&ctx, None, None, None);
            let mut app = App::for_test();
            app.spell_on = false;
            app.load(&file);
            app.sidebar = how == "Allow Access…";
            app.drafts.dir = Some(drafts.clone());
            app.drafts.answer = Some(Answer::Cancel);
            match how {
                "Allow Access…" => {
                    app.tab = Tab::Files;
                    app.folder = Some(dir.clone());
                    app.tree = Some(files::Folder { name: String::new(), articles: Vec::new(), blocked: true });
                    app.blocked_retry = f64::MAX; // (Looking again would find that it isn't.)
                }
                "Choose…" => app.git_ui.clone = Some(CloneUi { url: String::new(), parent: dir.clone() }),
                _ => app.docs.push(Doc::default()),
            }
            let mut frame = |app: &mut App, i: u32, events: Vec<egui::Event>| {
                let mut window = eframe::Frame::_new_kittest();
                let mut raw = egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1200.0, 900.0))),
                    time: Some(1.0 + f64::from(i) / 60.0),
                    events,
                    focused: true,
                    ..Default::default()
                };
                eframe::App::raw_input_hook(app, &ctx, &mut raw);
                let mut out = ctx.run_ui(raw, |ui| {
                    eframe::App::logic(app, &ui.ctx().clone(), &mut window);
                    eframe::App::ui(app, ui, &mut window);
                });
                out.textures_delta.clear();
                out.shapes.iter().find_map(|s| match &s.shape {
                    egui::Shape::Text(t) if t.galley.text() == how => Some(t.visual_bounding_rect().center()),
                    _ => None,
                })
            };
            let mut at = None;
            for i in 0..4 {
                app.select_range(&ctx, 4, 4, true);
                at = frame(&mut app, i, vec![]);
            }
            let at = at.unwrap_or_else(|| panic!("no {how}"));
            for i in 4..6 {
                frame(&mut app, i, vec![egui::Event::PointerMoved(at)]);
            }
            let press = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
            sign_out_for_test(SignOut::Asked);
            frame(&mut app, 6, vec![egui::Event::Text("Q".into()), press(true), press(false)]);
            assert!(app.later.is_empty(), "{how}: the letter goes first");
            frame(&mut app, 7, vec![]);
            assert_eq!((app.text.as_str(), drafts_in(&drafts)), ("one\nQ", vec!["one\nQ".to_string()]), "{how}");
            frame(&mut app, 8, vec![]);
            assert!(app.drafts.asked.is_empty(), "{how}: nothing is asked while signing out");
            match (how, app.later.as_slice()) {
                ("Allow Access…", [Later::AllowFolderAccess]) | ("Choose…", [Later::PickCloneFolder]) => app.later.clear(),
                ("×", [Later::CloseTab(_)]) => {}
                _ => panic!("{how}: {} waiting", app.later.len()),
            }
            // Cancelled: the tab button's question comes now.
            sign_out_for_test(SignOut::No);
            frame(&mut app, 9, vec![]);
            assert_eq!((app.drafts.asked.len(), app.later.len()), (usize::from(how == "×"), 0), "{how}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Signing out in the middle of a key: its letter is in the draft at once,
    /// and in the document only when it comes.
    #[test]
    fn the_letter_of_an_unfinished_key_is_in_the_draft_and_comes_once() {
        use question::{SignOut, sign_out_for_test, typed_ahead_for_test};
        let dir = std::env::temp_dir().join(format!("markcraft-unfinished-key-{}", std::process::id()));
        // (The first has no changes yet.)
        for (before, key, after) in [("one\ntwo\n", "z", "onez\ntwo\n"), ("oné\ntwo\n", "z", "onéz\ntwo\n"), ("one\ntwo\n", "\r", "one\n\ntwo\n"), ("one\ntwo\n", "\u{8}", "one\ntwo\n")] {
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            let (file, drafts) = (dir.join("a.md"), dir.join("Drafts"));
            std::fs::write(&file, "one\ntwo\n").unwrap();
            let ctx = egui::Context::default();
            setup_fonts(&ctx, None, None, None);
            let mut app = App::for_test();
            app.spell_on = false;
            app.load(&file);
            app.text = before.into();
            app.drafts.dir = Some(drafts.clone());
            for i in 0..3 {
                app.select_range(&ctx, 3, 3, true);
                draw_frame(&mut app, &ctx, 1.0 + f64::from(i) / 60.0, vec![], false);
            }
            sign_out_for_test(SignOut::Asked);
            typed_ahead_for_test(key);
            draw_frame(&mut app, &ctx, 1.1, vec![], false);
            let changed = |text: &str| if text == "one\ntwo\n" { vec![] } else { vec![text.to_string()] };
            assert_eq!((app.text.as_str(), drafts_in(&drafts)), (before, changed(after)), "{key:?}: unfinished");
            typed_ahead_for_test("");
            if key == "z" {
                draw_frame(&mut app, &ctx, 1.2, vec![egui::Event::Text(key.into())], false);
                draw_frame(&mut app, &ctx, 1.3, vec![], false);
                assert_eq!((app.text.as_str(), drafts_in(&drafts)), (after, changed(after)), "{key:?}: finished");
            }
            sign_out_for_test(SignOut::No);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// From the moment a draft has letters that are still on their way, every
    /// later one has them, once: Windows can end MarkCraft after any frame.
    #[test]
    fn letters_on_their_way_never_leave_the_draft() {
        use question::{SignOut, sign_out_for_test, typed_ahead_for_test};
        let dir = std::env::temp_dir().join(format!("markcraft-letters-stay-{}", std::process::id()));
        let mut wrong = Vec::new();
        for how in ["together", "one by one", "with a press between", "in two parts", "Save waits", "cancelled", "another field", "two documents"] {
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            let (file, drafts) = (dir.join("a.md"), dir.join("Drafts"));
            std::fs::write(&file, "one\ntwo\n").unwrap();
            let ctx = egui::Context::default();
            setup_fonts(&ctx, None, None, None);
            let mut app = App::for_test();
            app.spell_on = false;
            app.load(&file);
            app.sidebar = false;
            app.drafts.dir = Some(drafts.clone());
            if how == "two documents" {
                app.docs.push(Doc { text: "other".into(), ..Default::default() });
            }
            for i in 0..3 {
                app.select_range(&ctx, 3, 3, true);
                draw_frame(&mut app, &ctx, 1.0 + f64::from(i) / 60.0, vec![], false);
            }
            // To the right of the first line's end.
            let pos = place_in_text(&mut app, &ctx, 1.05, 3) + Vec2::new(200.0, 0.0);
            let field = Id::new("another field");
            if how == "another field" {
                ctx.memory_mut(|m| m.request_focus(field));
            }
            let text = |t: &str| egui::Event::Text(t.into());
            let press = |pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
            let xyz = || ["x", "y", "z"].map(text).to_vec();
            // For each frame: what winit hasn't passed on, and what comes.
            let mut frames = vec![("xyz", vec![]), ("xyz", vec![])];
            match how {
                "one by one" => frames.extend([("yz", vec![text("x")]), ("yz", vec![]), ("z", vec![text("y")]), ("z", vec![]), ("", vec![text("z")])]),
                "with a press between" => frames.push(("", vec![text("x"), press(true), press(false), text("y"), press(true), press(false), text("z")])),
                "in two parts" => frames.extend([("z", vec![text("x"), text("y")]), ("", vec![text("z")])]),
                "Save waits" => {
                    app.cmds.push(menu::Cmd::Save);
                    frames.push(("", xyz()));
                }
                "another field" => frames.push(("", vec![])),
                _ => frames.push(("", xyz())),
            }
            frames.extend(vec![("", vec![]); 5]);
            sign_out_for_test(SignOut::Asked);
            let whole = "onexyz\ntwo\n";
            for (i, (ahead, events)) in frames.into_iter().enumerate() {
                if how == "cancelled" && i == 2 {
                    sign_out_for_test(SignOut::No);
                }
                typed_ahead_for_test(ahead);
                draw_frame(&mut app, &ctx, 1.1 + i as f64 / 60.0, events, false);
                let expect: &[&str] = match how {
                    "another field" => &[],
                    "two documents" => &[whole, "other"],
                    _ => &[whole],
                };
                let mut kept = drafts_in(&drafts);
                kept.sort();
                if kept != expect {
                    wrong.push(format!("{how}, frame {}: drafts {kept:?}", i + 1));
                }
            }
            if app.text != if how == "another field" { "one\ntwo\n" } else { whole } {
                wrong.push(format!("{how}: the document has {:?}", app.text));
            }
            if how == "cancelled" {
                // Typing goes on, and the drafts are written as always.
                draw_frame(&mut app, &ctx, 2.0, vec![text("w")], false);
                draw_frame(&mut app, &ctx, 9.0, vec![], false);
                let kept = drafts_in(&drafts);
                if app.text != "onexyzw\ntwo\n" || kept != [app.text.as_str()] {
                    wrong.push(format!("{how}, typing on: {:?}, drafts {kept:?}", app.text));
                }
            }
            sign_out_for_test(SignOut::No);
            typed_ahead_for_test("");
        }
        let _ = std::fs::remove_dir_all(&dir);
        assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
    }

    /// Input that's held back keeps its place, also while the window isn't drawn.
    #[test]
    fn a_press_after_typing_waits_a_frame_and_keeps_its_place() {
        let press = |pressed| egui::Event::PointerButton { pos: Pos2::ZERO, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
        let text = |t: &str| egui::Event::Text(t.into());
        let next = |app: &mut App, mut events: Vec<egui::Event>| {
            app.hold_presses(&mut events);
            events
        };
        let mut app = App::for_test();
        // Without typing before it, nothing waits.
        assert_eq!(next(&mut app, vec![press(true), press(false), text("a")]).len(), 3);
        assert!(app.held.frames.is_empty());
        app.held.after = 0;
        // Nor does Shift alone hold a press.
        let shift = egui::Event::Key { key: egui::Key::ShiftLeft, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE };
        assert_eq!(next(&mut app, vec![shift, press(true)]).len(), 2);
        assert!(app.held.frames.is_empty());
        app.held.after = 0;
        // Twice not drawn: eframe hands over the same events again, with new ones.
        let mut events = next(&mut app, vec![text("a"), press(true), press(false), text("b")]);
        assert_eq!(events, [text("a")]);
        assert!(app.input_waiting(&[]));
        events.push(text("c"));
        assert_eq!(next(&mut app, events), [text("a")]);
        // Drawn: the rest follows in order, the press with only what came with it.
        app.held.after = 0;
        assert_eq!(next(&mut app, vec![text("d")]), [press(true), press(false), text("b")]);
        app.held.after = 0;
        assert_eq!(next(&mut app, vec![]), [text("c"), text("d")]);
        assert!(!app.input_waiting(&[]));
        // A click that's held is waited for: it may change the text. A mouse that
        // only moves isn't.
        app.held.after = 0;
        next(&mut app, vec![text("a"), press(true)]);
        app.held.after = 0;
        assert!(app.input_waiting(&[]));
        assert_eq!(next(&mut app, vec![egui::Event::PointerMoved(Pos2::ZERO)]), [press(true)]);
        assert!(!app.input_waiting(&[]) && !app.held.frames.is_empty());
    }

    /// A press in the same frame as typing does what it does a frame after it.
    #[test]
    fn a_press_that_waits_does_what_it_would_have_done() {
        use egui::Event as E;
        let open = || {
            let ctx = egui::Context::default();
            setup_fonts(&ctx, None, None, None);
            let mut app = App::for_test();
            (app.spell_on, app.sidebar) = (false, false);
            app.text = "alpha beta gamma delta\n".into();
            (ctx, app)
        };
        let (ctx, mut app) = open();
        for i in 0..3 {
            draw_frame(&mut app, &ctx, f64::from(i) / 60.0, vec![], false);
        }
        let [from, to] = [2, 13].map(|at| place_in_text(&mut app, &ctx, 0.1, at));
        let shift = |down| {
            let key = E::Key { key: egui::Key::ShiftLeft, physical_key: None, pressed: down, repeat: false, modifiers: Modifiers::NONE };
            [key, E::ModifiersChanged(if down { Modifiers::SHIFT } else { Modifiers::NONE })]
        };
        let press = |pos, pressed| E::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
        let q = || E::Text("Q".into());
        // What comes before the press, then each frame's input from the press on.
        let click_and_letter = vec![vec![press(to, true)], vec![press(to, false), E::Text("R".into())]];
        let drag = vec![vec![press(from, true)], vec![E::PointerMoved(to)], vec![press(to, false)]];
        let extend = vec![vec![press(to, true)], [vec![press(to, false)], shift(false).to_vec()].concat()];
        let with_q = [vec![q()], shift(true).to_vec()].concat();
        let mut wrong = Vec::new();
        for (what, before, rest) in [
            ("letter after the release", vec![q()], click_and_letter),
            ("drag", vec![q()], drag),
            ("Shift", shift(true).to_vec(), extend.clone()),
            ("letter and Shift", with_q, extend),
        ] {
            let run = |together: bool| {
                let (ctx, mut app) = open();
                let mut frames = rest.clone();
                if together {
                    frames[0].splice(0..0, before.clone());
                } else {
                    frames.insert(0, before.clone());
                }
                let start = if what == "drag" { from } else { to };
                let mut time = 1.0;
                let mut draw = |app: &mut App, events| {
                    time += 1.0 / 60.0;
                    draw_frame(app, &ctx, time, events, false);
                };
                for _ in 0..3 {
                    app.select_range(&ctx, 0, 0, true);
                    draw(&mut app, vec![E::PointerMoved(start)]);
                }
                for f in frames.into_iter().chain(std::iter::repeat_n(vec![], 4)) {
                    draw(&mut app, f);
                }
                assert!(app.held.frames.is_empty(), "{what}");
                let r = egui::text_edit::TextEditState::load(&ctx, app.editor_ids()[0]).unwrap().cursor.char_range().unwrap();
                (app.text, r.secondary.index.0, r.primary.index.0)
            };
            let (apart, together) = (run(false), run(true));
            if together != apart {
                wrong.push(format!("{what}: {together:?} instead of {apart:?}"));
            }
            if what == "letter after the release" {
                assert!(apart.0.starts_with("Qalpha") && apart.0.contains('R'), "{what}: {apart:?}");
            } else {
                assert_ne!(apart.1, apart.2, "{what}: something is selected");
            }
        }
        assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
    }

    /// Otherwise a click would wait until something else happens.
    #[test]
    fn a_held_press_and_what_follows_ask_for_the_next_frame() {
        let ctx = egui::Context::default();
        setup_fonts(&ctx, None, None, None);
        let mut app = App::for_test();
        app.spell_on = false;
        let mut time = 1.0;
        // Whether MarkCraft asked for another frame in the frame before this
        // one. (In tests, the screenshot always does, as the only one.)
        let mut asked = |app: &mut App, events| {
            time += 1.0;
            draw_frame(app, &ctx, time, events, false);
            ctx.repaint_causes().iter().filter(|c| c.file.ends_with("main.rs")).count() > 1
        };
        for _ in 0..5 {
            asked(&mut app, vec![]);
        }
        // (A key that does nothing here, so that nothing else asks.)
        let key = egui::Event::Key { key: egui::Key::F20, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE };
        let press = egui::Event::PointerButton { pos: Pos2::ZERO, button: egui::PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE };
        asked(&mut app, vec![key.clone()]);
        assert!(!asked(&mut app, vec![key, press]), "not for the key");
        assert!(asked(&mut app, vec![egui::Event::PointerMoved(Pos2::ZERO)]), "for the press");
        assert!(asked(&mut app, vec![]), "for the move after it");
        assert!(!asked(&mut app, vec![]), "nothing is left");
    }

    /// In a process of its own, for its own Drafts folder.
    #[test]
    fn a_crash_during_an_assistants_turn_offers_the_text_from_before() {
        const DIR: &str = "MARKCRAFT_TEST_TURN_CRASH";
        let Some(dir) = std::env::var_os(DIR).map(PathBuf::from) else {
            let dir = std::env::temp_dir().join(format!("markcraft-turn-crash-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(dir.join("drafts")).unwrap();
            let out = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "tests::a_crash_during_an_assistants_turn_offers_the_text_from_before", "--nocapture"])
                .env(DIR, &dir)
                .env("MW_DRAFTS_DIR", dir.join("drafts"))
                .output()
                .unwrap();
            let _ = std::fs::remove_dir_all(&dir);
            let said = String::from_utf8_lossy(&out.stdout);
            assert!(out.status.success() && said.contains("1 passed"), "{said}{}", String::from_utf8_lossy(&out.stderr));
            return;
        };
        let (file, drafts) = (dir.join("a.md"), dir.join("drafts"));
        for changed in [true, false] {
            std::fs::write(&file, "mine\n").unwrap();
            let ctx = egui::Context::default();
            // No frame is drawn: the window is hidden, and the draft is there already.
            let app = ask_assistant(&ctx, &file);
            assert_eq!(drafts_in(&drafts), ["mine\n"]);
            std::thread::sleep(std::time::Duration::from_millis(30));
            if changed {
                std::fs::write(&file, "the assistant's\n").unwrap();
            }
            drop(app);
            // It crashed: another process had them, and is gone.
            let note = extras::list_drafts(&drafts)[0].file.with_extension("info");
            let owned = std::fs::read_to_string(&note).unwrap();
            assert!(owned.ends_with("\nassistant=1\n"), "{owned}");
            std::fs::write(&note, owned.replace(&format!("owner={}\n", std::process::id()), "owner=4000000001\n")).unwrap();
            std::fs::write(drafts.join("session-4000000001.lock"), "").unwrap();
            let mut app = App::for_test();
            ctx.run_ui(Default::default(), |ui| app.drafts_tick(&ui.ctx().clone())).textures_delta.clear();
            let offered = app.drafts.window.take().unwrap_or_default();
            if changed {
                assert_eq!(offered.len(), 1);
                assert_eq!(offered[0].assistant, Some(extras::FileNow::Changed));
                assert_eq!(drafts_in(&drafts), ["mine\n"]);
                std::fs::remove_file(&offered[0].file).unwrap();
            } else {
                assert!(offered.is_empty(), "{offered:?}");
                assert!(drafts_in(&drafts).is_empty());
            }
            app.drafts_end();
        }
    }

    /// A folder with a.md, which an assistant is asked about, and b.md.
    fn asked_beside_b(name: &str, text: &str) -> (PathBuf, egui::Context, App) {
        let dir = std::env::temp_dir().join(format!("markcraft-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.md"), text).unwrap();
        std::fs::write(dir.join("b.md"), "b\n").unwrap();
        let ctx = egui::Context::default();
        setup_fonts(&ctx, None, None, None);
        let mut app = ask_assistant(&ctx, &dir.join("a.md"));
        app.folder = Some(dir.clone());
        app.drafts.dir = Some(dir.join("Drafts"));
        (dir, ctx, app)
    }

    /// Leaves a.md, which is in front.
    fn leave(app: &mut App, ctx: &egui::Context, dir: &Path, how: &str) {
        match how {
            "tab" => app.close_tab(ctx, app.active),
            "folder" => app.close_folder(ctx),
            _ => app.open_file_here(ctx, &dir.join("b.md")),
        }
        assert!(app.path != Some(dir.join("a.md")), "{how}");
    }

    /// Draws frames from `time` on until the assistant's turn is over.
    fn turn_ends(app: &mut App, ctx: &egui::Context, file: &Path, time: f64) {
        for i in 0..500 {
            draw_frame(app, ctx, time + f64::from(i) / 1000.0, vec![], false);
            if !app.agent_works_on(file) {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        panic!("the turn never ended");
    }

    #[test]
    fn a_document_left_in_the_middle_of_a_turn_keeps_its_text_and_is_asked_about() {
        for how in ["tab", "folder", "sidebar"] {
            for (end, answer) in [
                ("window", Answer::Cancel),
                ("window", Answer::DontSave),
                ("window", Answer::Save),
                ("hidden", Answer::Save),
                ("quit", Answer::DontSave),
            ] {
                if end == "quit" && !cfg!(target_os = "macos") {
                    continue;
                }
                let what = format!("{how}, {end}, {answer:?}");
                let (dir, ctx, mut app) = asked_beside_b("left-changed", "mine\r\n");
                let (file, drafts) = (dir.join("a.md"), dir.join("Drafts"));
                app.auto_save = true;
                app.drafts.answer = Some(answer);
                leave(&mut app, &ctx, &dir, how);
                assert_eq!((app.drafts.asked.len(), drafts_in(&drafts)), (0, vec!["mine\r\n".to_string()]), "{what}");
                std::thread::sleep(std::time::Duration::from_millis(30));
                std::fs::write(&file, "the assistant's\r\n").unwrap();
                turn_ends(&mut app, &ctx, &file, 1.0);
                // Still there well after the turn, for after a crash.
                draw_frame(&mut app, &ctx, 60.0, vec![], false);
                let kept = extras::list_drafts(&drafts);
                assert_eq!(kept.iter().map(|d| d.assistant).collect::<Vec<_>>(), [Some(extras::FileNow::Changed)], "{what}");
                assert_eq!((drafts_in(&drafts), app.unsaved_count()), (vec!["mine\r\n".to_string()], 0), "{what}");
                #[cfg(target_os = "macos")]
                if end == "quit" {
                    app.quit_asked(&ctx);
                    assert!(app.asks_before_closing(), "{what}");
                    macos_open::put_off_for_test();
                }
                if end == "hidden" {
                    assert!(close_undrawn(&mut app, &ctx, 119.0, &[]).contains(&egui::ViewportCommand::CancelClose), "{what}");
                }
                let (_, close) = draw_frame(&mut app, &ctx, 120.0, vec![], end == "window");
                assert_eq!(close, answer != Answer::Cancel, "{what}");
                assert_eq!(app.drafts.asked.len(), 1, "{what}");
                assert!(app.drafts.asked[0].contains(&undecided_question(&["a.md".into()], "Save All")), "{what}: {:?}", app.drafts.asked);
                let want = if answer == Answer::Save { "mine\r\n" } else { "the assistant's\r\n" };
                assert_eq!(std::fs::read_to_string(&file).unwrap(), want, "{what}");
                assert_eq!(drafts_in(&drafts), if answer == Answer::Cancel { &["mine\r\n"][..] } else { &[] }, "{what}");
                let _ = std::fs::remove_dir_all(&dir);
            }
        }
    }

    #[test]
    fn a_document_left_in_a_turn_that_changes_nothing_leaves_no_draft_and_no_question() {
        // Also when it closes in the middle of the turn.
        for ended in [true, false] {
            let (dir, ctx, mut app) = asked_beside_b("left-unchanged", "mine\n");
            app.drafts.answer = Some(Answer::Cancel);
            leave(&mut app, &ctx, &dir, "tab");
            assert_eq!(drafts_in(&dir.join("Drafts")), ["mine\n"]);
            if ended {
                turn_ends(&mut app, &ctx, &dir.join("a.md"), 1.0);
                app.write_drafts();
                assert!(drafts_in(&dir.join("Drafts")).is_empty());
            }
            assert!(!close_undrawn(&mut app, &ctx, 60.0, &[]).contains(&egui::ViewportCommand::CancelClose));
            assert!(app.drafts.asked.is_empty() && drafts_in(&dir.join("Drafts")).is_empty(), "ended {ended}");
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    #[test]
    fn a_document_left_and_opened_again_is_asked_about_once() {
        for how in ["before the change", "after it", "after it, and edited", "after it, and saved, then changed again"] {
            let (dir, ctx, mut app) = asked_beside_b("left-again", "mine\n");
            let file = dir.join("a.md");
            app.drafts.answer = Some(Answer::Save);
            leave(&mut app, &ctx, &dir, "sidebar");
            let change = |app: &mut App, text: &str| {
                std::fs::write(&file, text).unwrap();
                app.agent_notice(&ctx);
            };
            let mut want = "mine\n";
            if how == "before the change" {
                app.open_file_here(&ctx, &file);
                change(&mut app, "the assistant's\n");
                assert!(app.dirty(), "the change is this document's");
            } else {
                change(&mut app, "the assistant's\n");
                app.open_file_here(&ctx, &file);
                assert_eq!((app.text.as_str(), app.dirty()), ("the assistant's\n", false), "{how}");
                if how != "after it" {
                    app.text = "mine, later\n".into();
                    want = "mine, later\n";
                }
                if how.ends_with("again") {
                    assert!(app.save());
                    change(&mut app, "the assistant's second\n");
                }
            }
            draw_frame(&mut app, &ctx, 1.0, vec![], true);
            assert_eq!((app.drafts.asked.len(), app.docs.len()), (1, 1), "{how}: {:?}", app.drafts.asked);
            assert_eq!(std::fs::read_to_string(&file).unwrap(), want, "{how}");
            assert!(drafts_in(&dir.join("Drafts")).is_empty(), "{how}");
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    /// The window is asked to close: whether it does, and what was asked.
    fn close_window(app: &mut App, ctx: &egui::Context, time: f64) -> (bool, String) {
        app.drafts.asked.clear();
        let (closed, next) = draw_frame(app, ctx, time, vec![], true);
        assert!(app.drafts.asked.len() < 2, "{:?}", app.drafts.asked);
        (closed || next, app.drafts.asked.concat())
    }

    #[test]
    fn a_change_that_waits_after_the_turn_keeps_a_closed_documents_draft() {
        let (dir, ctx, mut app) = asked_beside_b("left-done", "mine\n");
        let (file, drafts) = (dir.join("a.md"), dir.join("Drafts"));
        app.drafts.answer = Some(Answer::Save);
        leave(&mut app, &ctx, &dir, "tab");
        std::fs::write(&file, "the assistant's\n").unwrap();
        app.turn_done(&ctx);
        assert!(!app.agent_watches(&file), "the turn ended properly");
        for time in [1.0, 60.0] {
            draw_frame(&mut app, &ctx, time, vec![], false);
            app.write_drafts();
            assert_eq!(drafts_in(&drafts), ["mine\n"]);
        }
        let (closes, asked) = close_window(&mut app, &ctx, 120.0);
        assert!(closes && asked.contains(&undecided_question(&["a.md".into()], "Save All")), "{asked}");
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "mine\n");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_change_still_waits_after_its_line_endings_were_put_back_unasked() {
        use question::{SignOut, sign_out_for_test};
        let mut wrong = Vec::new();
        for end in ["signing out", "forced quit"] {
            if end == "forced quit" && !cfg!(target_os = "macos") {
                continue;
            }
            for how in ["open", "tab", "folder", "sidebar", "save as"] {
                let what = format!("{end}, {how}");
                let (dir, ctx, mut app) = asked_beside_b("unasked", "mine\r\n");
                let (file, drafts) = (dir.join("a.md"), dir.join("Drafts"));
                app.drafts.answer = Some(Answer::Cancel);
                match how {
                    "open" => {}
                    "save as" => assert!(app.save_to(dir.join("c.md"))),
                    _ => leave(&mut app, &ctx, &dir, how),
                }
                std::fs::write(&file, "the assistant's\n").unwrap();
                app.turn_done(&ctx);
                if end == "signing out" {
                    sign_out_for_test(SignOut::Asked);
                    draw_frame(&mut app, &ctx, 1.0, vec![], false);
                    assert_eq!(std::fs::read_to_string(&file).unwrap(), "the assistant's\n", "{what}: not certain yet");
                    sign_out_for_test(SignOut::Certain);
                } else {
                    #[cfg(target_os = "macos")]
                    {
                        macos_open::forced_for_test();
                        app.quit_asked(&ctx);
                    }
                }
                for time in [10.0, 20.0, 30.0] {
                    draw_frame(&mut app, &ctx, time, vec![], false);
                    assert_eq!(std::fs::read_to_string(&file).unwrap(), "the assistant's\r\n", "{what}: put back");
                    let marked: Vec<_> = extras::list_drafts(&drafts).iter().map(|d| std::fs::read_to_string(d.file.with_extension("info")).unwrap().ends_with("\nassistant=1\n")).collect();
                    let got = (app.agent_change_waits(&file), drafts_in(&drafts), marked);
                    if got != (true, vec!["mine\r\n".to_string()], vec![true]) {
                        wrong.push(format!("{what} at {time}: waits, drafts, assistant=1: {got:?}"));
                    }
                }
                sign_out_for_test(SignOut::No);
                assert!(app.drafts.asked.is_empty(), "{what}");
                let _ = std::fs::remove_dir_all(&dir);
            }
        }
        assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
    }

    #[test]
    fn a_closed_document_never_goes_over_what_someone_else_wrote_in_its_file() {
        for now in [Some("someone else's\n"), None] {
            for (answer, to) in [(Answer::Cancel, None), (Answer::Save, None), (Answer::Save, Some("mine.md")), (Answer::DontSave, None)] {
                for opened in [false, true] {
                    if opened && now.is_none() {
                        continue;
                    }
                    let what = format!("{now:?}, {answer:?} {to:?}, opened again {opened}");
                    let (dir, ctx, mut app) = asked_beside_b("left-foreign", "mine\r\n");
                    let (file, drafts) = (dir.join("a.md"), dir.join("Drafts"));
                    app.auto_save = true;
                    app.drafts.answer = Some(answer);
                    app.drafts.save_as = to.map(|f| dir.join(f));
                    leave(&mut app, &ctx, &dir, "tab");
                    std::fs::write(&file, "the assistant's\r\n").unwrap();
                    app.turn_done(&ctx);
                    match now {
                        Some(text) => std::fs::write(&file, text).unwrap(),
                        None => std::fs::remove_file(&file).unwrap(),
                    }
                    if opened {
                        app.open_file(&ctx, &file);
                    }
                    let left = |time: &str| assert_eq!(std::fs::read_to_string(&file).ok().as_deref(), now, "{what}: {time}");
                    let (closes, asked) = close_window(&mut app, &ctx, 100.0);
                    left("asked");
                    assert!(asked.contains("“a.md” was changed again or removed after the assistant changed it."), "{what}: {asked}");
                    assert!(!asked.contains("replaces its version"), "{what}: {asked}");
                    assert_eq!(closes, answer == Answer::DontSave || to.is_some(), "{what}");
                    if let Some(to) = to {
                        assert_eq!(std::fs::read_to_string(dir.join(to)).unwrap(), "mine\r\n", "{what}");
                    }
                    if !closes {
                        // Auto Save, also once it's edited; its text is safe in the draft.
                        for time in [200.0, 220.0, 240.0] {
                            // (It waits for a pause after the last change.)
                            draw_frame(&mut app, &ctx, time, vec![], false);
                            draw_frame(&mut app, &ctx, time + 10.0, vec![], false);
                            left("Auto Save");
                            assert!(drafts_in(&drafts).iter().any(|t| t.starts_with("mine\r\n")), "{what}");
                            let i = (0..app.docs.len()).find(|&i| app.tab_info(i).1).unwrap();
                            app.switch_tab(&ctx, i);
                            app.text.push_str("more\n");
                        }
                        let (_, asked) = close_window(&mut app, &ctx, 300.0);
                        left("asked again");
                        assert!(asked.contains("“a.md” was changed again"), "{what}: {asked}");
                    }
                    let _ = std::fs::remove_dir_all(&dir);
                }
            }
        }
    }

    #[test]
    fn an_automatic_change_without_words_saved_before_closing_waits() {
        for (answer, want) in [(Answer::Cancel, "the assistant's\n"), (Answer::DontSave, "the assistant's\n"), (Answer::Save, "mine, and new words\n")] {
            let (dir, ctx, mut app) = asked_beside_b("left-auto", "mine\n");
            let (file, drafts) = (dir.join("a.md"), dir.join("Drafts"));
            app.agent.settings.auto_edits = true;
            app.drafts.answer = Some(answer);
            app.text = "mine, and new words\n".into();
            assert!(app.save());
            leave(&mut app, &ctx, &dir, "tab");
            std::fs::write(&file, "the assistant's\n").unwrap();
            app.turn_done(&ctx);
            assert!(app.agent_change_waits(&file), "{answer:?}");
            app.write_drafts();
            assert_eq!(drafts_in(&drafts), ["mine, and new words\n"], "{answer:?}");
            let (closes, asked) = close_window(&mut app, &ctx, 100.0);
            assert_eq!(closes, answer != Answer::Cancel);
            assert!(asked.contains(&undecided_question(&["a.md".into()], "Save All")), "{answer:?}: {asked}");
            assert_eq!(std::fs::read_to_string(&file).unwrap(), want, "{answer:?}");
            assert_eq!(drafts_in(&drafts).len(), usize::from(answer == Answer::Cancel));
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    #[test]
    fn the_file_a_document_had_before_save_as_is_asked_about_like_a_closed_one() {
        for how in ["before the change", "after it", "opened again before the change"] {
            for answer in [Answer::Cancel, Answer::DontSave, Answer::Save] {
                let what = format!("{how}, {answer:?}");
                let (dir, ctx, mut app) = asked_beside_b("save-as", "original\r\n");
                let (file, drafts) = (dir.join("a.md"), dir.join("Drafts"));
                app.drafts.answer = Some(answer);
                app.text = "edited\n".into();
                let change = |app: &mut App| {
                    std::fs::write(&file, "the assistant's\r\n").unwrap();
                    app.turn_done(&ctx);
                };
                if how == "after it" {
                    change(&mut app);
                }
                assert!(app.save_to(dir.join("c.md")));
                assert_eq!(drafts_in(&drafts), ["original\r\n"], "{what}");
                if how == "opened again before the change" {
                    app.open_file(&ctx, &file);
                }
                if how != "after it" {
                    change(&mut app);
                }
                let (closes, asked) = close_window(&mut app, &ctx, 100.0);
                assert_eq!(closes, answer != Answer::Cancel, "{what}");
                assert!(asked.contains("The assistant changed "), "{what}: {asked}");
                let want = if answer == Answer::Save { "original\r\n" } else { "the assistant's\r\n" };
                assert_eq!(std::fs::read_to_string(&file).unwrap(), want, "{what}");
                assert_eq!(std::fs::read_to_string(dir.join("c.md")).unwrap(), "edited\r\n", "{what}");
                assert_eq!(drafts_in(&drafts), if answer == Answer::Cancel { &["original\r\n"][..] } else { &[] }, "{what}");
                let _ = std::fs::remove_dir_all(&dir);
            }
        }
        // A turn that changes nothing leaves nothing.
        let (dir, ctx, mut app) = asked_beside_b("save-as-same", "original\n");
        app.drafts.answer = Some(Answer::Cancel);
        assert!(app.save_to(dir.join("c.md")));
        app.turn_done(&ctx);
        app.write_drafts();
        assert_eq!((close_window(&mut app, &ctx, 100.0), drafts_in(&dir.join("Drafts")).len()), ((true, String::new()), 0));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_stopped_assistants_last_write_to_a_closed_document_is_asked_about() {
        for stopped_first in [false, true] {
            let (dir, ctx, mut app) = asked_beside_b("left-stopped", "mine\n");
            let (file, drafts) = (dir.join("a.md"), dir.join("Drafts"));
            app.drafts.answer = Some(Answer::Save);
            if stopped_first {
                app.turn_stopped();
            }
            leave(&mut app, &ctx, &dir, "tab");
            app.turn_stopped();
            app.write_drafts();
            assert_eq!(drafts_in(&drafts), ["mine\n"], "{stopped_first}");
            std::fs::write(&file, "the assistant's\n").unwrap();
            app.turn_done(&ctx);
            app.write_drafts();
            assert_eq!(drafts_in(&drafts), ["mine\n"], "{stopped_first}");
            let (closes, asked) = close_window(&mut app, &ctx, 100.0);
            assert!(closes && asked.contains(&undecided_question(&["a.md".into()], "Save All")), "{asked}");
            assert_eq!(std::fs::read_to_string(&file).unwrap(), "mine\n");
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    #[test]
    fn text_declined_in_the_middle_of_a_turn_isnt_kept_but_the_files_is() {
        let (dir, ctx, mut app) = asked_beside_b("left-declined", "mine\n");
        app.drafts.answer = Some(Answer::DontSave);
        app.text = "declined\n".into();
        app.write_drafts();
        assert_eq!(drafts_in(&dir.join("Drafts")), ["declined\n"]);
        leave(&mut app, &ctx, &dir, "tab");
        assert_eq!((app.drafts.asked.len(), drafts_in(&dir.join("Drafts"))), (1, vec!["mine\n".to_string()]));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_save_in_the_middle_of_a_turn_keeps_the_draft_with_the_saved_text() {
        let (dir, _ctx, mut app) = asked_beside_b("saved-in-turn", "mine\n");
        app.text = "mine, saved\n".into();
        assert!(app.save());
        assert_eq!(drafts_in(&dir.join("Drafts")), ["mine, saved\n"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn closing_the_folder_asks_about_a_change_nobody_noticed_yet() {
        let (dir, ctx, mut app) = asked_beside_b("folder-notice", "mine\n");
        app.drafts.answer = Some(Answer::Save);
        std::fs::write(dir.join("a.md"), "the assistant's\n").unwrap();
        app.close_folder(&ctx);
        assert_eq!(app.drafts.asked.len(), 1);
        assert_eq!(std::fs::read_to_string(dir.join("a.md")).unwrap(), "mine\n");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn opening_another_file_keeps_a_changed_document_nobody_noticed_yet() {
        let (dir, ctx, mut app) = asked_beside_b("sidebar-notice", "mine\n");
        std::fs::write(dir.join("a.md"), "the assistant's\n").unwrap();
        app.open_file_here(&ctx, &dir.join("b.md"));
        assert_eq!((app.docs.len(), app.docs[0].text.as_str(), app.docs[0].dirty(), app.text.as_str()), (2, "mine\n", true, "b\n"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn opening_another_file_in_its_place_removes_a_documents_draft() {
        let dir = std::env::temp_dir().join(format!("markcraft-load-draft-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.md"), "a\n").unwrap();
        std::fs::write(dir.join("b.md"), "b\n").unwrap();
        let mut app = App::for_test();
        app.drafts.dir = Some(dir.join("Drafts"));
        app.load(&dir.join("a.md"));
        app.text = "typed\n".into();
        app.write_drafts();
        assert_eq!(drafts_in(&dir.join("Drafts")), ["typed\n"]);
        app.text = "a\n".into(); // undone, and no check since
        app.open_file_here(&egui::Context::default(), &dir.join("b.md"));
        assert_eq!((app.text.as_str(), std::fs::read_dir(dir.join("Drafts")).unwrap().count()), ("b\n", 0));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn input_the_editor_hasnt_had_holds_up_a_quit() {
        let ctx = egui::Context::default();
        let key = |pressed| egui::Event::Key { key: Key::Enter, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE };
        for (event, waits) in [
            (egui::Event::Text("B".into()), true),
            (egui::Event::Paste("B".into()), true),
            (egui::Event::Cut, true),
            (key(true), true),
            (key(false), false),
            (egui::Event::PointerMoved(Pos2::ZERO), false),
        ] {
            assert_eq!(App::for_test().input_waiting(std::slice::from_ref(&event)), waits, "{event:?}");
        }
        // A menu command, once eframe asks for input, and what it leads to.
        let mut app = App::for_test();
        assert!(!app.input_waiting(&[]));
        app.cmd_tx.send(Cmd::Cut).unwrap();
        eframe::App::raw_input_hook(&mut app, &ctx, &mut Default::default());
        assert!(app.input_waiting(&[]));
        app.cmds.clear();
        app.raw_events.push(egui::Event::Cut);
        assert!(app.input_waiting(&[]));
    }

    /// On the Mac, quitting only: `logic` runs while the window is minimized
    /// or covered, `ui` doesn't.
    #[cfg(target_os = "macos")]
    #[test]
    fn quitting_keeps_every_draft_without_drawing_the_window() {
        let dir = std::env::temp_dir().join(format!("markcraft-quit-drafts-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let ctx = egui::Context::default();
        let mut frame = eframe::Frame::_new_kittest();
        let mut app = App::for_test();
        app.drafts.dir = Some(dir.clone());
        app.text = "in front, newer".into();
        app.docs.push(Doc { text: "behind, newer".into(), saved_text: "behind".into(), path: Some(dir.join("b.md")), ..Default::default() });
        app.docs.push(Doc { text: "saved".into(), saved_text: "saved".into(), ..Default::default() });
        let drafts = || {
            let mut all: Vec<String> = std::fs::read_dir(&dir)
                .map(|rd| rd.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "md")).map(|p| std::fs::read_to_string(p).unwrap()).collect())
                .unwrap_or_default();
            all.sort();
            all
        };
        eframe::App::logic(&mut app, &ctx, &mut frame);
        assert!(drafts().is_empty(), "only for a quit");
        macos_open::keep_drafts_for_test();
        eframe::App::logic(&mut app, &ctx, &mut frame);
        assert_eq!(drafts(), ["behind, newer", "in front, newer"]);
        // The next quit has what was typed since; a saved document needs none.
        app.text += " still";
        app.docs[1].saved_text = app.docs[1].text.clone();
        macos_open::keep_drafts_for_test();
        eframe::App::logic(&mut app, &ctx, &mut frame);
        assert_eq!(drafts(), ["in front, newer still"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn nothing_is_committed_when_a_document_cant_be_saved() {
        let Some(git) = git::program() else {
            // A failure on the build server, elsewhere a note the test runner doesn't hide.
            assert!(std::env::var_os("CI").is_none(), "NOT TESTED: committing needs git");
            let _ = std::io::Write::write_all(&mut std::io::stderr(), b"\nNOT TESTED: committing needs git\n");
            return;
        };
        let dir = std::env::temp_dir().join(format!("markcraft-commit-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let run = |args: &[&str]| {
            let o = std::process::Command::new(&git).arg("-C").arg(&dir).args(args).output().unwrap();
            assert!(o.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&o.stderr));
            String::from_utf8_lossy(&o.stdout).trim().to_string()
        };
        run(&["init", "-q", "-b", "main"]);
        for (k, v) in [("user.name", "Test"), ("user.email", "test@example.com"), ("core.autocrlf", "false"), ("commit.gpgsign", "false")] {
            run(&["config", k, v]);
        }
        let (front, back) = (dir.join("front.md"), dir.join("back.md"));
        for p in [&front, &back] {
            std::fs::write(p, "one\n").unwrap();
        }
        run(&["add", "-A"]);
        run(&["commit", "-q", "-m", "first"]);
        for p in [&front, &back] {
            std::fs::write(p, "two\n").unwrap();
        }
        let ctx = egui::Context::default();
        let mut app = App::for_test();
        app.text = "three\n".into();
        app.saved_text = "two\n".into();
        app.path = Some(front.clone());
        app.docs.push(Doc { text: "three\n".into(), saved_text: "two\n".into(), path: Some(back.clone()), cursor: 0, draft_id: 0 });
        app.git.repo = git::read(&git::root_of(&dir).unwrap());
        assert_eq!(app.ticked_changes().len(), 2);
        app.git_ui.message = "My message".into();
        // The tab in front, then one in the background.
        for (locked, name) in [(&front, "front.md"), (&back, "back.md")] {
            app.saved_text = "two\n".into();
            app.docs[1].saved_text = "two\n".into();
            lock_file(locked, true);
            app.git_commit(&ctx);
            lock_file(locked, false);
            assert!(app.git_ui.busy.is_none(), "{name}: nothing was started");
            let (text, error) = app.git_ui.status.take().unwrap();
            assert!(error && text.contains(name) && text.starts_with("Nothing was committed"), "{text}");
            assert_eq!(app.git_ui.message, "My message");
            assert_eq!(run(&["rev-list", "--count", "HEAD"]), "1");
        }
        assert_eq!((app.dirty(), app.docs[1].dirty()), (false, true), "what could be saved is; the rest stays unsaved");
        // The assistant isn't asked to describe the old text.
        lock_file(&back, true);
        app.git_write_message(&ctx);
        lock_file(&back, false);
        assert!(app.git_ui.status.take().is_some_and(|(t, error)| error && t.contains("back.md")));
        // Once both can be saved, both are committed as they are on screen.
        app.git_commit(&ctx);
        let (_, _, result) = app.git_ui.busy.take().unwrap();
        result.recv_timeout(std::time::Duration::from_secs(30)).unwrap().unwrap();
        for f in ["HEAD:front.md", "HEAD:back.md"] {
            assert_eq!(run(&["show", f]), "three");
        }
        assert_eq!(run(&["log", "-1", "--format=%s"]), "My message");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Shows File History for a frame: every text in it and where it is.
    fn history_frame(ctx: &egui::Context, app: &mut App, events: Vec<egui::Event>) -> Vec<(String, Rect)> {
        fn texts(s: &egui::Shape, out: &mut Vec<(String, Rect)>) {
            match s {
                egui::Shape::Text(t) => out.push((t.galley.text().to_string(), t.visual_bounding_rect())),
                egui::Shape::Vec(v) => v.iter().for_each(|s| texts(s, out)),
                _ => {}
            }
        }
        let screen_rect = Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1200.0, 900.0)));
        let mut all = ctx.run_ui(egui::RawInput { screen_rect, events, ..Default::default() }, |ui| app.history_window(&ui.ctx().clone()));
        all.textures_delta.clear();
        let mut out = Vec::new();
        all.shapes.iter().for_each(|c| texts(&c.shape, &mut out));
        out
    }

    /// Clicks the button `label` in File History, if it's there.
    fn history_click(ctx: &egui::Context, app: &mut App, label: &str) -> bool {
        history_frame(ctx, app, Vec::new());
        let Some(at) = history_frame(ctx, app, Vec::new()).iter().rev().find(|t| t.0 == label).map(|t| t.1.center()) else { return false };
        let press = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
        for e in [egui::Event::PointerMoved(at), press(true), press(false)] {
            history_frame(ctx, app, vec![e]);
        }
        true
    }

    #[test]
    fn file_history_stays_with_the_document_it_was_opened_for() {
        let Some(git) = git::program() else {
            assert!(std::env::var_os("CI").is_none(), "NOT TESTED: File History needs git");
            let _ = std::io::Write::write_all(&mut std::io::stderr(), b"\nNOT TESTED: File History needs git\n");
            return;
        };
        for how in ["in front", "switched", "saved as", "closed"] {
            println!("{how}");
            let dir = std::env::temp_dir().join(format!("markcraft-history-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            let run = |args: &[&str]| assert!(std::process::Command::new(&git).arg("-C").arg(&dir).args(args).output().unwrap().status.success(), "git {args:?}");
            run(&["init", "-q", "-b", "main"]);
            for (k, v) in [("user.name", "Test"), ("user.email", "test@example.com"), ("core.autocrlf", "false"), ("commit.gpgsign", "false")] {
                run(&["config", k, v]);
            }
            std::fs::write(dir.join("a.md"), "old\n").unwrap();
            run(&["add", "-A"]);
            run(&["commit", "-q", "-m", "first"]);
            let doc = |f: &str, text: &str| {
                std::fs::write(dir.join(f), text).unwrap();
                Doc { text: text.into(), saved_text: text.into(), path: Some(dir.join(f)), cursor: 0, draft_id: 0 }
            };
            let ctx = egui::Context::default();
            let mut app = App::for_test();
            app.docs = vec![doc("a.md", "a now\n"), doc("b.md", "bee\n")];
            app.activate(0);
            app.open_history();
            match how {
                "saved as" => app.write_to(&dir.join("c.md")).unwrap(),
                "closed" => app.close_tab(&ctx, 0),
                _ => {}
            }
            if how == "switched" || how == "saved as" {
                app.switch_tab(&ctx, 1);
            }
            app.reset_editor_state(&ctx);
            // Changes Since: against A, never B.
            history_frame(&ctx, &mut app, Vec::new());
            let shown: Vec<String> = history_frame(&ctx, &mut app, Vec::new()).into_iter().map(|t| t.0).collect();
            assert!(!shown.iter().any(|t| t.ends_with(" bee")), "{shown:?}");
            assert_eq!(shown.iter().any(|t| t.contains("a now")), how != "closed", "{shown:?}");
            assert_eq!(shown.iter().any(|t| t.contains("has been closed")), how == "closed", "{shown:?}");
            history_click(&ctx, &mut app, "Restore This Version…");
            assert_eq!(history_click(&ctx, &mut app, "Restore"), how != "closed");
            if how != "in front" {
                assert_eq!((app.text.as_str(), app.dirty()), ("bee\n", false), "B is as it was");
            }
            app.auto_save_now();
            assert_eq!(std::fs::read_to_string(dir.join("b.md")).unwrap(), "bee\n");
            let file = if how == "saved as" { "c.md" } else { "a.md" };
            assert_eq!(std::fs::read_to_string(dir.join(file)).unwrap(), if how == "closed" { "a now\n" } else { "old\n" });
            if how != "closed" {
                assert!(app.status.as_ref().is_some_and(|s| s.0.starts_with("Restored the version from")));
                // Undone in A.
                app.switch_tab(&ctx, 0);
                app.reset_editor_state(&ctx);
                assert_eq!(app.text, "old\n");
                let st = egui::text_edit::TextEditState::load(&ctx, app.editor_ids()[0]).unwrap();
                let now = (st.cursor.char_range().unwrap(), app.text.clone());
                assert_eq!(st.undoer().undo(&now).map(|s| s.1.as_str()), Some("a now\n"));
            }
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    #[test]
    fn a_restored_version_is_saved_with_the_documents_line_endings() {
        let Some(git) = git::program() else {
            assert!(std::env::var_os("CI").is_none(), "NOT TESTED: File History needs git");
            let _ = std::io::Write::write_all(&mut std::io::stderr(), b"\nNOT TESTED: File History needs git\n");
            return;
        };
        // What the commit has, and the file: git may keep other line endings.
        for (commit, file, want) in [("old\r\ntext\r\n", "new\r\ntext\r\n", "old\r\ntext\r\n"), ("old\ntext\n", "new\r\ntext\r\n", "old\r\ntext\r\n"), ("old\r\ntext\r\n", "new\ntext\n", "old\ntext\n")] {
            let dir = std::env::temp_dir().join(format!("markcraft-history-endings-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            let run = |args: &[&str]| assert!(std::process::Command::new(&git).arg("-C").arg(&dir).args(args).output().unwrap().status.success(), "git {args:?}");
            run(&["init", "-q", "-b", "main"]);
            for (k, v) in [("user.name", "Test"), ("user.email", "test@example.com"), ("core.autocrlf", "false"), ("commit.gpgsign", "false")] {
                run(&["config", k, v]);
            }
            let a = dir.join("a.md");
            std::fs::write(&a, commit).unwrap();
            run(&["add", "-A"]);
            run(&["commit", "-q", "-m", "first"]);
            std::fs::write(&a, file).unwrap();
            // What the assistant is told changed: one line, without \r.
            let repo = git::read(&git::root_of(&a).unwrap()).unwrap();
            let diff = git::diff_text(&repo.root, &repo.changes, 10_000);
            assert!(diff.contains("-old\n+new\n text"), "{diff:?}");
            assert!(!diff.contains('\r'), "{diff:?}");
            // Nothing but the line endings.
            std::fs::write(&a, if commit.contains('\r') { "old\ntext\n" } else { "old\r\ntext\r\n" }).unwrap();
            assert!(git::diff_text(&repo.root, &repo.changes, 10_000).contains("line endings"));
            std::fs::write(&a, file).unwrap();
            let ctx = egui::Context::default();
            let mut app = App::for_test();
            app.load(&a);
            app.open_history();
            app.reset_editor_state(&ctx);
            history_click(&ctx, &mut app, "Restore This Version…");
            assert!(history_click(&ctx, &mut app, "Restore"));
            assert_eq!((app.text.as_str(), app.dirty()), ("old\ntext\n", true));
            assert!(app.save());
            assert_eq!(std::fs::read_to_string(&a).unwrap(), want);
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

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

    pub(crate) fn change(p: &Path, kind: git::Kind) -> git::Change {
        git::Change { path: p.into(), rel: p.file_name().unwrap().to_string_lossy().into(), from: None, kind }
    }

    /// Starts a discard that stops halfway: `halfway` has been done to the files
    /// by the time this returns. `git_poll` takes up its end after `finish`.
    pub(crate) fn half_discarded(app: &mut App, ctx: &egui::Context, list: Vec<git::Change>, halfway: impl FnOnce() + Send + 'static, kept: Vec<PathBuf>) -> std::sync::mpsc::Sender<()> {
        let ((there, is_there), (go_on, wait)) = (channel(), channel());
        let started = app.discard_start(ctx, ToDiscard::new(list), move |_| {
            halfway();
            there.send(()).unwrap();
            let _ = wait.recv();
            if kept.is_empty() { Ok(()) } else { Err(git::NotDiscarded { kept, why: "some stay".into() }) }
        });
        assert!(started);
        is_there.recv().unwrap();
        go_on
    }

    pub(crate) fn finish(app: &mut App, ctx: &egui::Context, go_on: std::sync::mpsc::Sender<()>) {
        go_on.send(()).unwrap();
        while app.discarding() {
            app.git_poll(ctx);
        }
    }

    /// Unsaved text the person agreed to throw away goes, or Auto Save would
    /// make a new file again. What's typed after that stays, whatever was open.
    /// Nothing is saved to the files meanwhile.
    #[test]
    fn a_discard_drops_only_the_text_that_was_agreed_to() {
        let dir = std::env::temp_dir().join(format!("markcraft-discard-open-{}", std::process::id()));
        let mut wrong = Vec::new();
        for case in 0..128 {
            let is = |bit: i32| case & 1 << bit != 0;
            let (new, front, before, after, auto, linked, stays) = (is(0), is(1), is(2), is(3), is(4), is(5), is(6));
            if linked && cfg!(windows) {
                continue; // (Making a link takes extra rights there.)
            }
            let what = format!("new {new}, in front {front}, typed before {before}, after {after}, Auto Save {auto}, linked {linked}, not discarded {stays}");
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(dir.join("real")).unwrap();
            let file = dir.join("real/a.md");
            std::fs::write(&file, "edited").unwrap();
            std::fs::write(dir.join("other.md"), "other").unwrap();
            let mut open = file.clone();
            #[cfg(unix)]
            if linked {
                std::os::unix::fs::symlink(dir.join("real"), dir.join("link")).unwrap();
                open = dir.join("link/a.md");
            }
            let ctx = egui::Context::default();
            let mut app = App::for_test();
            app.open_file(&ctx, &open);
            app.open_file(&ctx, &dir.join("other.md"));
            if front {
                app.switch_tab(&ctx, 0);
            }
            fn text(app: &mut App, front: bool) -> &mut String {
                if front { &mut app.text } else { &mut app.docs[0].text }
            }
            if before {
                text(&mut app, front).push_str(" before");
            }
            let list = vec![change(&file, if new { git::Kind::New } else { git::Kind::Modified })];
            assert_eq!(app.unsaved_in(&ToDiscard::new(list.clone())), if before { vec![0] } else { vec![] }, "{what}");
            let f = file.clone();
            let halfway = move || match (stays, new) {
                (true, _) => {}
                (_, true) => std::fs::remove_file(f).unwrap(),
                (_, false) => std::fs::write(f, "committed").unwrap(),
            };
            let go_on = half_discarded(&mut app, &ctx, list, halfway, if stays { vec![file.clone()] } else { vec![] });
            if after {
                text(&mut app, front).push_str(" after");
            }
            let typed = text(&mut app, front).clone();
            let on_disk = || std::fs::read_to_string(&file).ok();
            let halfway = on_disk();
            // By hand, and by Auto Save (which says nothing).
            if before || after {
                assert!(if front { app.write_to(&open) } else { app.write_tab(0) }.is_err(), "{what}");
                assert!(app.auto_save_now().is_empty(), "{what}");
            }
            if on_disk() != halfway {
                wrong.push(format!("{what}: saved meanwhile"));
            }
            app.auto_save = auto;
            finish(&mut app, &ctx, go_on);
            if auto {
                assert!(app.auto_save_now().is_empty(), "{what}");
            }
            let path = app.agent_file(0).map(Path::to_path_buf);
            let dirty = if front { app.dirty() } else { app.docs[0].dirty() };
            let got = (text(&mut app, front).clone(), path.is_some(), dirty, on_disk());
            let some = |s: &str| Some(s.to_string());
            let want = match (stays, after, new) {
                (true, ..) => (typed.clone(), true, (before || after) && !auto, if auto { Some(typed) } else { some("edited") }),
                (_, true, true) => (typed, false, true, None),
                (_, true, false) => (typed.clone(), true, !auto, if auto { Some(typed) } else { some("committed") }),
                (_, false, true) => ("edited".into(), true, false, None),
                (_, false, false) => ("committed".into(), true, false, some("committed")),
            };
            if got != want {
                wrong.push(format!("{what}: {got:?}, wanted {want:?}"));
            }
            let said = match (stays, after, new, auto) {
                (true, ..) => "some stay",
                (_, false, ..) => "Changes discarded.",
                (_, _, true, _) => "Changes discarded.\nWhat was typed in “a.md” meanwhile is kept in an untitled document.",
                (.., true) => "Changes discarded.\n“a.md” was changed meanwhile, so its tab may still have the discarded changes too. Auto Save writes what the tab has to the file.",
                (.., false) => "Changes discarded.\n“a.md” was changed meanwhile, so its tab may still have the discarded changes too. Saving it writes what the tab has to the file.",
            };
            assert_eq!(app.git_ui.status.as_ref().unwrap().0, said, "{what}");
        }
        let _ = std::fs::remove_dir_all(&dir);
        assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
    }

    /// Each file typed in meanwhile gets its own line, which says that the
    /// discarded changes are in its tab only if they are.
    #[test]
    fn a_discard_says_which_tabs_still_have_the_discarded_changes() {
        let dir = std::env::temp_dir().join(format!("markcraft-discard-says-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let ctx = egui::Context::default();
        let mut app = App::for_test();
        let files = ["a.md", "b.md", "quiet.md", "deleted.md"].map(|f| dir.join(f));
        for (f, text) in files.iter().zip(["edited", "edited", "edited", "committed"]) {
            std::fs::write(f, text).unwrap();
            app.open_file(&ctx, f);
        }
        std::fs::remove_file(&files[3]).unwrap();
        let mut list: Vec<_> = files.iter().map(|f| change(f, git::Kind::Modified)).collect();
        list[3].kind = git::Kind::Deleted;
        let all = files.clone();
        let go_on = half_discarded(&mut app, &ctx, list, move || all.iter().for_each(|f| std::fs::write(f, "committed").unwrap()), vec![]);
        app.docs[0].text.push('!');
        app.docs[1].text.push('!');
        app.text.push('!'); // deleted.md, in front
        finish(&mut app, &ctx, go_on);
        assert_eq!(
            app.git_ui.status.as_ref().unwrap().0,
            "Changes to 4 files discarded.\n\
             “a.md” was changed meanwhile, so its tab may still have the discarded changes too. Saving it writes what the tab has to the file.\n\
             “b.md” was changed meanwhile, so its tab may still have the discarded changes too. Saving it writes what the tab has to the file.\n\
             “deleted.md” was changed meanwhile, so its tab keeps that text."
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The other files a discard touches or doesn't: the old name of a renamed
    /// one, a repository inside this one, and what a discarded link leads to.
    #[test]
    fn a_discard_knows_which_open_documents_are_its_own() {
        let dir = std::env::temp_dir().join(format!("markcraft-discard-own-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("inner")).unwrap();
        let ctx = egui::Context::default();
        let mut app = App::for_test();
        for f in ["old.md", "inner/x.md", "d/x.md", "other.md"] {
            std::fs::create_dir_all(dir.join(f).parent().unwrap()).unwrap();
            std::fs::write(dir.join(f), f).unwrap();
            app.open_file(&ctx, &dir.join(f));
        }
        app.switch_tab(&ctx, 3);
        for i in 0..3 {
            app.docs[i].text.push_str(" typed");
        }
        // A file d where the folder was.
        std::fs::remove_dir_all(dir.join("d")).unwrap();
        std::fs::write(dir.join("d"), "d").unwrap();
        let renamed = git::Change { from: Some("old.md".into()), ..change(&dir.join("new.md"), git::Kind::Renamed) };
        let inner = git::Change { path: dir.join("inner/"), rel: "inner/".into(), from: None, kind: git::Kind::New };
        let list = vec![renamed, inner, change(&dir.join("d"), git::Kind::New)];
        assert_eq!(app.unsaved_in(&ToDiscard::new(list.clone())), [1]);
        let (old, inside) = (dir.join("old.md"), dir.join("inner"));
        let go_on = half_discarded(&mut app, &ctx, list, move || {
            std::fs::write(old, "committed").unwrap();
            std::fs::remove_dir_all(inside).unwrap();
        }, vec![]);
        assert!(app.auto_save_now().iter().all(|e| e.contains("x.md") && !e.contains("inner")));
        assert_eq!(std::fs::read_to_string(dir.join("old.md")).unwrap(), "committed");
        finish(&mut app, &ctx, go_on);
        assert_eq!([0, 1, 2].map(|i| app.docs[i].text.as_str()), ["old.md typed", "inner/x.md", "d/x.md typed"]);
        app.auto_save_now();
        assert!(!dir.join("inner").exists());

        // Only the link goes, not the text of the file it leads to.
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(dir.join("other.md"), dir.join("link.md")).unwrap();
            app.text.push_str(" typed");
            assert_eq!(app.unsaved_in(&ToDiscard::new(vec![change(&dir.join("link.md"), git::Kind::New)])), [0; 0]);
            // Through a link to the file itself it's the same document.
            app.path = Some(dir.join("link.md"));
            assert_eq!(app.unsaved_in(&ToDiscard::new(vec![change(&dir.join("other.md"), git::Kind::Modified)])), [3]);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_discard_question_names_every_document_whose_text_goes() {
        let dir = std::env::temp_dir().join(format!("markcraft-discard-asks-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let ctx = egui::Context::default();
        setup_fonts(&ctx, None, None, None);
        let mut app = App::for_test();
        app.spell_on = false;
        app.agent.settings.open = false;
        let files: Vec<PathBuf> = (0..10).map(|i| dir.join(format!("f{i}.md"))).collect();
        for f in &files {
            std::fs::write(f, "saved").unwrap();
            app.open_file(&ctx, f);
        }
        let said = |app: &mut App, files: &[PathBuf]| {
            app.git_ui.confirm_discard = Some(ToDiscard::new(files.iter().map(|f| change(f, git::Kind::New)).collect()));
            let mut said = String::new();
            for time in [1.0, 2.0] {
                said = frame_output(app, &ctx, time, vec![], false).shapes.iter().filter_map(|s| match &s.shape {
                    Shape::Text(t) => Some(t.galley.text().to_string() + "\n"),
                    _ => None,
                }).collect();
            }
            said
        };
        assert!(!said(&mut app, &files).contains("Unsaved"));
        app.text.push('!'); // f9.md, in front
        app.docs[2].text.push('!');
        app.docs[8].text.push('!');
        let all = said(&mut app, &files);
        assert!(all.contains("…and 2 more"), "{all}");
        assert!(all.contains("Unsaved changes to “f2.md”, “f8.md” and “f9.md” are thrown away too."), "{all}");
        assert!(said(&mut app, &files[2..4]).contains("Unsaved changes to “f2.md” are thrown away too."));
        assert!(!said(&mut app, &files[3..5]).contains("Unsaved"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Closing waits for a discard. Then the text that was agreed to isn't asked
    /// about, and has no draft any more; what was typed since is and has.
    #[test]
    fn closing_waits_until_a_discard_is_done() {
        let dir = std::env::temp_dir().join(format!("markcraft-discard-quit-{}", std::process::id()));
        for (typed, auto, drawn) in [(false, false, true), (true, false, true), (false, true, true), (true, true, true), (false, false, false)] {
            let what = format!("typed {typed}, Auto Save {auto}, drawn {drawn}");
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            let (file, drafts) = (dir.join("a.md"), dir.join("Drafts"));
            std::fs::write(&file, "saved").unwrap();
            let ctx = egui::Context::default();
            setup_fonts(&ctx, None, None, None);
            let mut app = App::for_test();
            (app.spell_on, app.auto_save, app.agent.settings.open) = (false, false, false);
            app.drafts.dir = Some(drafts.clone());
            app.drafts.answer = Some(Answer::Cancel);
            app.open_file(&ctx, &file);
            if drawn {
                app.text.push_str(" agreed");
            }
            app.write_drafts();
            let f = file.clone();
            let go_on = half_discarded(&mut app, &ctx, vec![change(&file, git::Kind::New)], move || std::fs::remove_file(f).unwrap(), vec![]);
            app.auto_save = auto;
            if typed {
                app.text.push_str(" typed");
            }
            if !drawn {
                assert!(close_undrawn(&mut app, &ctx, 1.0, &[]).contains(&egui::ViewportCommand::CancelClose), "{what}");
                finish(&mut app, &ctx, go_on);
                assert!(!close_undrawn(&mut app, &ctx, 2.0, &[]).contains(&egui::ViewportCommand::CancelClose), "{what}");
                continue;
            }
            assert!(app.asks_before_closing());
            assert_eq!(draw_frame(&mut app, &ctx, 10.0, vec![], true), (false, false), "{what}");
            assert_eq!(draw_frame(&mut app, &ctx, 20.0, vec![], false), (false, false), "{what}");
            assert!(app.drafts.asked.is_empty() && !file.exists(), "{what}");
            go_on.send(()).unwrap();
            let mut closes = false;
            for i in 0..500 {
                closes |= draw_frame(&mut app, &ctx, 30.0 + f64::from(i), vec![], false).1;
                if closes || !app.drafts.asked.is_empty() {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            assert_eq!((closes, app.drafts.asked.len()), (!typed, usize::from(typed)), "{what}");
            assert!(!file.exists(), "{what}");
            assert_eq!(drafts_in(&drafts), if typed { vec!["saved agreed typed"] } else { vec![] }, "{what}");
            if typed {
                // The draft's note doesn't lead back to the discarded file.
                let notes: Vec<_> = std::fs::read_dir(&drafts).unwrap().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "info")).collect();
                assert_eq!(notes.len(), 1);
                assert!(!std::fs::read_to_string(&notes[0]).unwrap().contains("a.md"), "{what}");
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Saving works again after a discard whose thread ended without a result.
    #[test]
    fn a_discard_that_breaks_off_doesnt_keep_documents_from_being_saved() {
        let dir = std::env::temp_dir().join(format!("markcraft-discard-broken-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("a.md");
        std::fs::write(&file, "saved").unwrap();
        let ctx = egui::Context::default();
        let mut app = App::for_test();
        app.open_file(&ctx, &file);
        app.text.push('!');
        let (go_on, wait) = channel::<()>();
        app.discard_start(&ctx, ToDiscard::new(vec![change(&file, git::Kind::Modified)]), move |_| {
            wait.recv().unwrap(); // (panics)
            Ok(())
        });
        assert!(app.write_to(&file).is_err());
        drop(go_on);
        while app.discarding() {
            app.git_poll(&ctx);
        }
        assert!(app.git_ui.status.as_ref().unwrap().1);
        assert_eq!(app.text, "saved!");
        app.write_to(&file).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }
}
