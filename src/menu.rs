//! The app's commands, and the native macOS menu bar that triggers them.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cmd {
    New,
    NewFile,
    CloseTab,
    NextTab,
    PrevTab,
    Welcome,
    About,
    Open,
    OpenFolder,
    CloseFolder,
    Save,
    SaveAs,
    SaveAll,
    MakeDefault,
    ExportHtml,
    ExportPdf,
    Print,
    ExportDocx,
    Undo,
    Redo,
    Cut,
    Copy,
    Paste,
    PastePlain,
    PasteFormatted,
    SelectAll,
    Heading(u8),
    Paragraph,
    Quote,
    CodeBlock,
    Table,
    Rule,
    BulletList,
    NumberList,
    TaskList,
    Bold,
    Italic,
    InlineCode,
    Strike,
    Link,
    Image,
    CapTitle,
    CapTitleAs(u8),
    ToggleKeepCaps,
    ModeLive,
    ModeSource,
    ModeSplit,
    ToggleFocus,
    ToggleTypewriter,
    ToggleSidebar,
    ToggleAgent,
    ToggleToolbar,
    ShowFiles,
    ShowOutline,
    ZoomIn,
    ZoomOut,
    ZoomReset,
    ThemeSystem,
    ThemeLight,
    ThemeDark,
    ThemePaper,
}

impl Cmd {
    pub fn id(self) -> String {
        format!("{self:?}")
    }

    pub fn from_id(id: &str) -> Option<Cmd> {
        ALL.iter().copied().find(|c| c.id() == id)
    }
}

pub const ALL: &[Cmd] = &[
    Cmd::New,
    Cmd::NewFile,
    Cmd::CloseTab,
    Cmd::NextTab,
    Cmd::PrevTab,
    Cmd::Welcome,
    Cmd::About,
    Cmd::Open,
    Cmd::OpenFolder,
    Cmd::CloseFolder,
    Cmd::Save,
    Cmd::SaveAs,
    Cmd::SaveAll,
    Cmd::MakeDefault,
    Cmd::ExportHtml,
    Cmd::ExportPdf,
    Cmd::Print,
    Cmd::ExportDocx,
    Cmd::Undo,
    Cmd::Redo,
    Cmd::Cut,
    Cmd::Copy,
    Cmd::Paste,
    Cmd::PastePlain,
    Cmd::PasteFormatted,
    Cmd::SelectAll,
    Cmd::Heading(1),
    Cmd::Heading(2),
    Cmd::Heading(3),
    Cmd::Heading(4),
    Cmd::Heading(5),
    Cmd::Heading(6),
    Cmd::Paragraph,
    Cmd::Quote,
    Cmd::CodeBlock,
    Cmd::Table,
    Cmd::Rule,
    Cmd::BulletList,
    Cmd::NumberList,
    Cmd::TaskList,
    Cmd::Bold,
    Cmd::Italic,
    Cmd::InlineCode,
    Cmd::Strike,
    Cmd::Link,
    Cmd::Image,
    Cmd::CapTitle,
    Cmd::ToggleKeepCaps,
    Cmd::CapTitleAs(0),
    Cmd::CapTitleAs(1),
    Cmd::CapTitleAs(2),
    Cmd::CapTitleAs(3),
    Cmd::CapTitleAs(4),
    Cmd::CapTitleAs(5),
    Cmd::CapTitleAs(6),
    Cmd::CapTitleAs(7),
    Cmd::ModeLive,
    Cmd::ModeSource,
    Cmd::ModeSplit,
    Cmd::ToggleFocus,
    Cmd::ToggleTypewriter,
    Cmd::ToggleSidebar,
    Cmd::ToggleAgent,
    Cmd::ToggleToolbar,
    Cmd::ShowFiles,
    Cmd::ShowOutline,
    Cmd::ZoomIn,
    Cmd::ZoomOut,
    Cmd::ZoomReset,
    Cmd::ThemeSystem,
    Cmd::ThemeLight,
    Cmd::ThemeDark,
    Cmd::ThemePaper,
];

/// One entry of a menu: a command, a separator, or a check item.
pub enum Entry {
    Item(Cmd, &'static str, &'static str),
    Check(Cmd, &'static str, &'static str),
    /// A submenu.
    Sub(&'static str, Vec<Entry>),
    Sep,
}

/// The menus, shared by the native macOS bar and the in-window bar elsewhere.
pub fn layout() -> Vec<(&'static str, Vec<Entry>)> {
    use Entry::*;
    vec![
        (
            "File",
            vec![
                Item(Cmd::NewFile, "New…", "CmdOrCtrl+N"),
                Item(Cmd::New, "New Tab", "CmdOrCtrl+T"),
                Item(Cmd::Open, "Open…", "CmdOrCtrl+O"),
                Item(Cmd::OpenFolder, "Open Folder…", "CmdOrCtrl+Shift+O"),
                Item(Cmd::CloseFolder, "Close Folder", ""),
                Sep,
                Item(Cmd::Save, "Save", "CmdOrCtrl+S"),
                Item(Cmd::SaveAs, "Save As…", "CmdOrCtrl+Shift+S"),
                Item(Cmd::SaveAll, "Save All", "CmdOrCtrl+Alt+S"),
                Sep,
                Item(Cmd::ExportPdf, "Export as PDF…", "CmdOrCtrl+Shift+E"),
                Item(Cmd::ExportDocx, "Export as Word (.docx)…", ""),
                Item(Cmd::ExportHtml, "Export as HTML…", ""),
                Sep,
                Item(Cmd::Print, "Print…", "CmdOrCtrl+P"),
                Sep,
                Item(Cmd::CloseTab, "Close Tab", "CmdOrCtrl+W"),
                Sep,
                Item(Cmd::MakeDefault, "Make MarkCraft the Default for Markdown…", ""),
            ],
        ),
        (
            "Edit",
            vec![
                Item(Cmd::Undo, "Undo", "CmdOrCtrl+Z"),
                Item(Cmd::Redo, "Redo", "CmdOrCtrl+Shift+Z"),
                Sep,
                Item(Cmd::Cut, "Cut", "CmdOrCtrl+X"),
                Item(Cmd::Copy, "Copy", "CmdOrCtrl+C"),
                Item(Cmd::Paste, "Paste", "CmdOrCtrl+V"),
                Item(Cmd::PastePlain, "Paste and Match Style", "CmdOrCtrl+Alt+Shift+V"),
                Item(Cmd::PasteFormatted, "Paste Formatted Text as Markdown", "CmdOrCtrl+Alt+V"),
                Item(Cmd::SelectAll, "Select All", "CmdOrCtrl+A"),
            ],
        ),
        (
            "Paragraph",
            vec![
                Item(Cmd::Heading(1), "Heading 1", "CmdOrCtrl+1"),
                Item(Cmd::Heading(2), "Heading 2", "CmdOrCtrl+2"),
                Item(Cmd::Heading(3), "Heading 3", "CmdOrCtrl+3"),
                Item(Cmd::Heading(4), "Heading 4", "CmdOrCtrl+4"),
                Item(Cmd::Heading(5), "Heading 5", "CmdOrCtrl+5"),
                Item(Cmd::Heading(6), "Heading 6", "CmdOrCtrl+6"),
                Item(Cmd::Paragraph, "Paragraph", "CmdOrCtrl+0"),
                Sep,
                Item(Cmd::Table, "Table", "CmdOrCtrl+Alt+T"),
                Item(Cmd::CodeBlock, "Code Block", "CmdOrCtrl+Alt+C"),
                Item(Cmd::Quote, "Quote", "CmdOrCtrl+Alt+Q"),
                Sep,
                Item(Cmd::NumberList, "Numbered List", "CmdOrCtrl+Alt+O"),
                Item(Cmd::BulletList, "Bullet List", "CmdOrCtrl+Alt+U"),
                Item(Cmd::TaskList, "Task List", "CmdOrCtrl+Alt+X"),
                Sep,
                Item(Cmd::Rule, "Horizontal Line", "CmdOrCtrl+Alt+Minus"),
            ],
        ),
        (
            "Format",
            vec![
                Item(Cmd::Bold, "Bold", "CmdOrCtrl+B"),
                Item(Cmd::Italic, "Italic", "CmdOrCtrl+I"),
                Item(Cmd::InlineCode, "Code", "CmdOrCtrl+Shift+Backquote"),
                Item(Cmd::Strike, "Strikethrough", "CmdOrCtrl+Shift+X"),
                Sep,
                Item(Cmd::Link, "Hyperlink", "CmdOrCtrl+K"),
                Item(Cmd::Image, "Image", "CmdOrCtrl+Control+I"),
                Sep,
                Item(Cmd::CapTitle, "Capitalize Title", "CmdOrCtrl+Alt+Shift+T"),
                Sub(
                    "Capitalize Title As",
                    crate::titlecase::STYLES
                        .iter()
                        .enumerate()
                        .map(|(i, s)| Check(Cmd::CapTitleAs(i as u8), s.1, ""))
                        .chain([Sep, Check(Cmd::ToggleKeepCaps, "Keep My Capitals", "")])
                        .collect(),
                ),
            ],
        ),
        (
            "View",
            vec![
                Check(Cmd::ModeLive, "Formatted View", "CmdOrCtrl+Alt+1"),
                Check(Cmd::ModeSource, "Source Code Mode", "CmdOrCtrl+Slash"),
                Check(Cmd::ModeSplit, "Side-by-Side View", "CmdOrCtrl+Alt+Slash"),
                Sep,
                Check(Cmd::ToggleFocus, "Focus Mode", "F8"),
                Check(Cmd::ToggleTypewriter, "Typewriter Mode", "F9"),
                Sep,
                Check(Cmd::ToggleToolbar, "Show Formatting Bar", "CmdOrCtrl+Shift+B"),
                Check(Cmd::ToggleSidebar, "Show Sidebar", "CmdOrCtrl+Shift+L"),
                Check(Cmd::ToggleAgent, "Show Assistant", "CmdOrCtrl+J"),
                Item(Cmd::ShowFiles, "Files", "CmdOrCtrl+Shift+3"),
                Item(Cmd::ShowOutline, "Outline", "CmdOrCtrl+Shift+1"),
                Sep,
                Item(Cmd::ZoomIn, "Zoom In", "CmdOrCtrl+Equal"),
                Item(Cmd::ZoomOut, "Zoom Out", "CmdOrCtrl+Minus"),
                Item(Cmd::ZoomReset, "Actual Size", "CmdOrCtrl+Shift+0"),
            ],
        ),
        (
            "Themes",
            vec![
                Check(Cmd::ThemeSystem, "System (Match Mac)", ""),
                Sep,
                Check(Cmd::ThemeLight, "Light", ""),
                Check(Cmd::ThemePaper, "Paper", ""),
                Check(Cmd::ThemeDark, "Dark", ""),
            ],
        ),
        (
            "Tabs",
            vec![
                Item(Cmd::NextTab, "Show Next Tab", "CmdOrCtrl+Shift+BracketRight"),
                Item(Cmd::PrevTab, "Show Previous Tab", "CmdOrCtrl+Shift+BracketLeft"),
            ],
        ),
        (
            "Help",
            vec![
                Item(Cmd::Welcome, "Welcome Guide", ""),
                // On macOS, About lives in the app menu (the system About panel).
                #[cfg(not(target_os = "macos"))]
                Sep,
                #[cfg(not(target_os = "macos"))]
                Item(Cmd::About, "About MarkCraft", ""),
            ],
        ),
    ]
}

#[cfg(target_os = "macos")]
pub mod native {
    use super::{Cmd, Entry};
    use eframe::egui;
    use muda::accelerator::Accelerator;
    use muda::{CheckMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem, Submenu};
    use std::sync::mpsc::Sender;

    pub struct NativeMenu {
        _menu: Menu,
        checks: Vec<(Cmd, CheckMenuItem)>,
    }

    /// What the macOS About panel shows: name, version (from Cargo.toml), icon.
    fn about_metadata() -> muda::AboutMetadata {
        let icon = image::load_from_memory(include_bytes!("../assets/icons/256.png")).ok().and_then(|img| {
            let rgba = img.to_rgba8();
            let (w, h) = rgba.dimensions();
            muda::Icon::from_rgba(rgba.into_raw(), w, h).ok()
        });
        muda::AboutMetadata {
            name: Some("MarkCraft".into()),
            version: Some(env!("CARGO_PKG_VERSION").into()),
            short_version: Some(env!("CARGO_PKG_VERSION").into()),
            comments: Some("A calm Markdown editor that formats as you write.".into()),
            copyright: Some("© 2026 MarkCraft".into()),
            icon,
            ..Default::default()
        }
    }

    fn accel(s: &str) -> Option<Accelerator> {
        if s.is_empty() { None } else { s.parse().ok() }
    }

    impl NativeMenu {
        /// Builds the menu bar, installs it for the app and forwards clicks to `tx`.
        pub fn install(ctx: egui::Context, tx: Sender<Cmd>) -> Self {
            let menu = Menu::new();
            let app = Submenu::with_items(
                "MarkCraft",
                true,
                &[
                    &PredefinedMenuItem::about(Some("About MarkCraft"), Some(about_metadata())),
                    &PredefinedMenuItem::separator(),
                    &PredefinedMenuItem::services(None),
                    &PredefinedMenuItem::separator(),
                    &PredefinedMenuItem::hide(None),
                    &PredefinedMenuItem::hide_others(None),
                    &PredefinedMenuItem::show_all(None),
                    &PredefinedMenuItem::separator(),
                    &PredefinedMenuItem::quit(Some("Quit MarkCraft")),
                ],
            )
            .expect("app menu");
            let _ = menu.append(&app);

            let mut checks = Vec::new();
            fn add(sub: &Submenu, entries: Vec<Entry>, checks: &mut Vec<(Cmd, CheckMenuItem)>) {
                for e in entries {
                    match e {
                        Entry::Item(cmd, label, keys) => {
                            let _ = sub.append(&MenuItem::with_id(cmd.id(), label, true, accel(keys)));
                        }
                        Entry::Check(cmd, label, keys) => {
                            let item = CheckMenuItem::with_id(cmd.id(), label, true, false, accel(keys));
                            let _ = sub.append(&item);
                            checks.push((cmd, item));
                        }
                        Entry::Sub(title, inner) => {
                            let child = Submenu::new(title, true);
                            add(&child, inner, checks);
                            let _ = sub.append(&child);
                        }
                        Entry::Sep => {
                            let _ = sub.append(&PredefinedMenuItem::separator());
                        }
                    }
                }
            }
            for (title, entries) in super::layout() {
                let sub = Submenu::new(title, true);
                add(&sub, entries, &mut checks);
                let _ = menu.append(&sub);
            }
            let window = Submenu::with_items(
                "Window",
                true,
                &[
                    &PredefinedMenuItem::minimize(None),
                    &PredefinedMenuItem::maximize(Some("Zoom")),
                    &PredefinedMenuItem::separator(),
                    &PredefinedMenuItem::fullscreen(None),
                ],
            )
            .expect("window menu");
            let _ = menu.append(&window);
            window.set_as_windows_menu_for_nsapp();

            menu.init_for_nsapp();

            MenuEvent::set_event_handler(Some(std::sync::Arc::new(move |event: MenuEvent| {
                if let Some(cmd) = Cmd::from_id(event.id().as_ref()) {
                    let _ = tx.send(cmd);
                    ctx.request_repaint();
                }
            })));

            NativeMenu { _menu: menu, checks }
        }

        /// Ticks the check items that match the app's current state.
        pub fn sync(&self, is_on: impl Fn(Cmd) -> bool) {
            for (cmd, item) in &self.checks {
                let on = is_on(*cmd);
                if item.is_checked() != on {
                    item.set_checked(on);
                }
            }
        }
    }
}
