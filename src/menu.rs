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
    ExportEpub,
    ExportLatex,
    ExportRtf,
    ExportImage,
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
    ShowChanges,
    ZoomIn,
    ZoomOut,
    ZoomReset,
    ThemeSystem,
    ThemeLight,
    ThemeDark,
    ThemePaper,
    // The editor's right-click menu (some are in the menu bar too).
    CopyAsMarkdown,
    CopyAsHtml,
    CopyAsPlain,
    ClearFormat,
    InsertDiagram,
    OpenLink,
    CopyLink,
    SearchWeb,
    /// Show the open document's changes since the last git commit.
    CompareWithHead,
    /// The open document's git history.
    FileHistory,
    /// Clone a repository into a folder and open it.
    CloneRepo,
    /// Ask the assistant about the selection: one of [`ASK`].
    AskAssistant(u8),
    // Find and Replace, folder search and Open Quickly.
    Find,
    FindReplace,
    FindNext,
    FindPrev,
    SearchFolder,
    QuickOpen,
    /// File ▸ Open Recent: entry number n of the recent list.
    OpenRecent(u8),
    ClearRecent,
    ToggleAutoSave,
    RecoverDrafts,
    ToggleSpell,
    InsertMath,
    InlineMath,
    InsertToc,
    InsertFrontMatter,
    InsertImageFile,
    ToggleCodeLineNumbers,
    /// Themes ▸ Formatted View / Source View: theme n of the list (0: match the app).
    FormattedTheme(u8),
    SourceTheme(u8),
    OpenThemesFolder,
    ReloadThemes,
    /// File ▸ New Window: another MarkCraft, independent of this one.
    NewWindow,
}

/// How many editor themes the Themes menus can list (with "Match App Theme").
pub const THEME_SLOTS: u8 = 40;

/// How many recent files and folders File ▸ Open Recent can list.
pub const RECENT_SLOTS: u8 = 15;

/// The right-click menu's Ask Assistant actions: (label, what to ask). The
/// request names "the selected text"; with nothing selected it becomes "the
/// current section". The last one only opens the panel to type a question.
pub const ASK: &[(&str, &str)] = &[
    ("Improve Writing", "Improve the writing of the selected text. Keep its meaning, tone and Markdown formatting, and edit it in the document."),
    ("Fix Spelling and Grammar", "Fix the spelling and grammar of the selected text. Change nothing else, and edit it in the document."),
    ("Make Shorter", "Make the selected text shorter and clearer without losing anything important. Edit it in the document."),
    ("Explain", "Explain the selected text in plain words. Don't change the document."),
    ("Summarize", "Summarize the selected text in a few bullet points. Don't change the document."),
    ("Ask About This…", ""),
];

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
    Cmd::ExportEpub,
    Cmd::ExportLatex,
    Cmd::ExportRtf,
    Cmd::ExportImage,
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
    Cmd::ShowChanges,
    Cmd::ZoomIn,
    Cmd::ZoomOut,
    Cmd::ZoomReset,
    Cmd::ThemeSystem,
    Cmd::ThemeLight,
    Cmd::ThemeDark,
    Cmd::ThemePaper,
    Cmd::CopyAsMarkdown,
    Cmd::CopyAsHtml,
    Cmd::CopyAsPlain,
    Cmd::ClearFormat,
    Cmd::InsertDiagram,
    Cmd::OpenLink,
    Cmd::CopyLink,
    Cmd::SearchWeb,
    Cmd::CompareWithHead,
    Cmd::FileHistory,
    Cmd::CloneRepo,
    Cmd::AskAssistant(0),
    Cmd::AskAssistant(1),
    Cmd::AskAssistant(2),
    Cmd::AskAssistant(3),
    Cmd::AskAssistant(4),
    Cmd::AskAssistant(5),
    Cmd::Find,
    Cmd::FindReplace,
    Cmd::FindNext,
    Cmd::FindPrev,
    Cmd::SearchFolder,
    Cmd::QuickOpen,
    Cmd::OpenRecent(0),
    Cmd::OpenRecent(1),
    Cmd::OpenRecent(2),
    Cmd::OpenRecent(3),
    Cmd::OpenRecent(4),
    Cmd::OpenRecent(5),
    Cmd::OpenRecent(6),
    Cmd::OpenRecent(7),
    Cmd::OpenRecent(8),
    Cmd::OpenRecent(9),
    Cmd::OpenRecent(10),
    Cmd::OpenRecent(11),
    Cmd::OpenRecent(12),
    Cmd::OpenRecent(13),
    Cmd::OpenRecent(14),
    Cmd::ClearRecent,
    Cmd::ToggleAutoSave,
    Cmd::RecoverDrafts,
    Cmd::ToggleSpell,
    Cmd::InsertMath,
    Cmd::InlineMath,
    Cmd::InsertToc,
    Cmd::InsertFrontMatter,
    Cmd::InsertImageFile,
    Cmd::ToggleCodeLineNumbers,
    Cmd::FormattedTheme(0),
    Cmd::FormattedTheme(1),
    Cmd::FormattedTheme(2),
    Cmd::FormattedTheme(3),
    Cmd::FormattedTheme(4),
    Cmd::FormattedTheme(5),
    Cmd::FormattedTheme(6),
    Cmd::FormattedTheme(7),
    Cmd::FormattedTheme(8),
    Cmd::FormattedTheme(9),
    Cmd::FormattedTheme(10),
    Cmd::FormattedTheme(11),
    Cmd::FormattedTheme(12),
    Cmd::FormattedTheme(13),
    Cmd::FormattedTheme(14),
    Cmd::FormattedTheme(15),
    Cmd::FormattedTheme(16),
    Cmd::FormattedTheme(17),
    Cmd::FormattedTheme(18),
    Cmd::FormattedTheme(19),
    Cmd::FormattedTheme(20),
    Cmd::FormattedTheme(21),
    Cmd::FormattedTheme(22),
    Cmd::FormattedTheme(23),
    Cmd::FormattedTheme(24),
    Cmd::FormattedTheme(25),
    Cmd::FormattedTheme(26),
    Cmd::FormattedTheme(27),
    Cmd::FormattedTheme(28),
    Cmd::FormattedTheme(29),
    Cmd::FormattedTheme(30),
    Cmd::FormattedTheme(31),
    Cmd::FormattedTheme(32),
    Cmd::FormattedTheme(33),
    Cmd::FormattedTheme(34),
    Cmd::FormattedTheme(35),
    Cmd::FormattedTheme(36),
    Cmd::FormattedTheme(37),
    Cmd::FormattedTheme(38),
    Cmd::FormattedTheme(39),
    Cmd::SourceTheme(0),
    Cmd::SourceTheme(1),
    Cmd::SourceTheme(2),
    Cmd::SourceTheme(3),
    Cmd::SourceTheme(4),
    Cmd::SourceTheme(5),
    Cmd::SourceTheme(6),
    Cmd::SourceTheme(7),
    Cmd::SourceTheme(8),
    Cmd::SourceTheme(9),
    Cmd::SourceTheme(10),
    Cmd::SourceTheme(11),
    Cmd::SourceTheme(12),
    Cmd::SourceTheme(13),
    Cmd::SourceTheme(14),
    Cmd::SourceTheme(15),
    Cmd::SourceTheme(16),
    Cmd::SourceTheme(17),
    Cmd::SourceTheme(18),
    Cmd::SourceTheme(19),
    Cmd::SourceTheme(20),
    Cmd::SourceTheme(21),
    Cmd::SourceTheme(22),
    Cmd::SourceTheme(23),
    Cmd::SourceTheme(24),
    Cmd::SourceTheme(25),
    Cmd::SourceTheme(26),
    Cmd::SourceTheme(27),
    Cmd::SourceTheme(28),
    Cmd::SourceTheme(29),
    Cmd::SourceTheme(30),
    Cmd::SourceTheme(31),
    Cmd::SourceTheme(32),
    Cmd::SourceTheme(33),
    Cmd::SourceTheme(34),
    Cmd::SourceTheme(35),
    Cmd::SourceTheme(36),
    Cmd::SourceTheme(37),
    Cmd::SourceTheme(38),
    Cmd::SourceTheme(39),
    Cmd::OpenThemesFolder,
    Cmd::ReloadThemes,
    Cmd::NewWindow,
];

/// One entry of a menu: a command, a separator, or a check item.
pub enum Entry {
    Item(Cmd, &'static str, &'static str),
    Check(Cmd, &'static str, &'static str),
    /// A submenu.
    Sub(&'static str, Vec<Entry>),
    /// File ▸ Open Recent, filled in with the recent files and folders.
    Recent,
    /// Themes ▸ Formatted View (false) or Source View (true): the editor themes.
    ThemeList(bool),
    Sep,
}

/// The editor's right-click menu (formatted view and source mode), modelled
/// on Typora's (`#context-menu` in TypeMark/index.html and its
/// "Copy / Paste As…" submenu in appsrc/window/frame.js): the link under the
/// pointer, the clipboard, Copy / Paste As, Format, Paragraph and Insert
/// submenus, then what MarkCraft adds (Ask Assistant, Capitalize Title), a
/// web search for the selection, and Select All.
pub fn context_layout(on_link: bool) -> Vec<Entry> {
    use Entry::*;
    let mut v = Vec::new();
    if on_link {
        v.extend([Item(Cmd::OpenLink, "Open Link", ""), Item(Cmd::CopyLink, "Copy Link Address", ""), Sep]);
    }
    v.extend([
        Item(Cmd::Cut, "Cut", "CmdOrCtrl+X"),
        Item(Cmd::Copy, "Copy", "CmdOrCtrl+C"),
        Item(Cmd::Paste, "Paste", "CmdOrCtrl+V"),
        Sub(
            "Copy / Paste As",
            vec![
                Item(Cmd::CopyAsMarkdown, "Copy as Markdown", ""),
                Item(Cmd::CopyAsHtml, "Copy as HTML Code", ""),
                Item(Cmd::CopyAsPlain, "Copy as Plain Text", ""),
                Sep,
                Item(Cmd::PastePlain, "Paste as Plain Text", "CmdOrCtrl+Alt+Shift+V"),
            ],
        ),
        Sep,
        Sub(
            "Format",
            vec![
                Item(Cmd::Bold, "Bold", "CmdOrCtrl+B"),
                Item(Cmd::Italic, "Italic", "CmdOrCtrl+I"),
                Item(Cmd::Strike, "Strikethrough", "CmdOrCtrl+Shift+X"),
                Item(Cmd::InlineCode, "Code", "CmdOrCtrl+Shift+Backquote"),
                Item(Cmd::Link, "Hyperlink", "CmdOrCtrl+K"),
                Sep,
                Item(Cmd::ClearFormat, "Clear Format", "CmdOrCtrl+Backslash"),
            ],
        ),
        Sub(
            "Paragraph",
            vec![
                Item(Cmd::Heading(1), "Heading 1", "CmdOrCtrl+1"),
                Item(Cmd::Heading(2), "Heading 2", "CmdOrCtrl+2"),
                Item(Cmd::Heading(3), "Heading 3", "CmdOrCtrl+3"),
                Item(Cmd::Heading(4), "Heading 4", "CmdOrCtrl+4"),
                Item(Cmd::Paragraph, "Paragraph", "CmdOrCtrl+0"),
                Sep,
                Item(Cmd::Quote, "Quote", "CmdOrCtrl+Alt+Q"),
                Item(Cmd::BulletList, "Bullet List", "CmdOrCtrl+Alt+U"),
                Item(Cmd::NumberList, "Numbered List", "CmdOrCtrl+Alt+O"),
                Item(Cmd::TaskList, "Task List", "CmdOrCtrl+Alt+X"),
            ],
        ),
        Sub(
            "Insert",
            vec![
                Item(Cmd::Table, "Table", "CmdOrCtrl+Alt+T"),
                Item(Cmd::Image, "Image", "CmdOrCtrl+Control+I"),
                Item(Cmd::CodeBlock, "Code Block", "CmdOrCtrl+Alt+C"),
                Item(Cmd::InsertDiagram, "Mermaid Diagram", ""),
                Item(Cmd::InsertMath, "Math Block", "CmdOrCtrl+Alt+B"),
                Item(Cmd::InsertToc, "Table of Contents", ""),
                Item(Cmd::Rule, "Horizontal Line", "CmdOrCtrl+Alt+Minus"),
            ],
        ),
        Sep,
        Sub("Ask Assistant", ASK.iter().enumerate().map(|(i, (label, _))| Item(Cmd::AskAssistant(i as u8), label, "")).collect()),
        Item(Cmd::CapTitle, "Capitalize Title", "CmdOrCtrl+Alt+Shift+T"),
        Item(Cmd::CompareWithHead, "Compare with Last Commit", "CmdOrCtrl+Alt+D"),
        Item(Cmd::FileHistory, "File History…", "CmdOrCtrl+Alt+H"),
        Item(Cmd::SearchWeb, "Search with Google", ""),
        Sep,
        Item(Cmd::SelectAll, "Select All", "CmdOrCtrl+A"),
    ]);
    v
}

/// Commands that act on selected text (greyed out without a selection).
pub fn needs_selection(cmd: Cmd) -> bool {
    matches!(cmd, Cmd::Cut | Cmd::Copy | Cmd::CopyAsMarkdown | Cmd::CopyAsHtml | Cmd::CopyAsPlain | Cmd::ClearFormat | Cmd::SearchWeb)
}

/// A menu shortcut as it works on this computer. On Windows and Linux ⌘ and
/// ⌃ are both Ctrl, so the Mac's ⌃⌘I (Image) would be Ctrl+I, which is Italic:
/// there it's Ctrl+Shift+I, as in Typora for Windows.
pub fn platform_keys(keys: &str) -> &str {
    if cfg!(target_os = "macos") {
        return keys;
    }
    match keys {
        "CmdOrCtrl+Control+I" => "CmdOrCtrl+Shift+I",
        k => k,
    }
}

/// The key of a menu shortcut ("CmdOrCtrl+Shift+Backquote" and the like).
fn key_of(name: &str) -> Option<eframe::egui::Key> {
    use eframe::egui::Key;
    Some(match name {
        "Backquote" => Key::Backtick,
        "Backslash" => Key::Backslash,
        "Minus" => Key::Minus,
        "Equal" => Key::Equals,
        "Slash" => Key::Slash,
        "BracketLeft" => Key::OpenBracket,
        "BracketRight" => Key::CloseBracket,
        "Comma" => Key::Comma,
        "Period" => Key::Period,
        "0" => Key::Num0,
        "1" => Key::Num1,
        "2" => Key::Num2,
        "3" => Key::Num3,
        "4" => Key::Num4,
        "5" => Key::Num5,
        "6" => Key::Num6,
        "7" => Key::Num7,
        "8" => Key::Num8,
        "9" => Key::Num9,
        other => Key::from_name(other)?,
    })
}

/// A menu shortcut as egui reads keys on Windows and Linux (Cmd and
/// Control both mean Ctrl there).
pub fn parse_keys(keys: &str) -> Option<eframe::egui::KeyboardShortcut> {
    use eframe::egui::Modifiers;
    let parts: Vec<&str> = platform_keys(keys).split('+').collect();
    let (mods, key) = parts.split_at(parts.len().checked_sub(1)?);
    let mut m = Modifiers::NONE;
    for p in mods {
        m = m | match *p {
            "CmdOrCtrl" => Modifiers::COMMAND,
            "Control" => Modifiers::CTRL,
            "Alt" => Modifiers::ALT,
            "Shift" => Modifiers::SHIFT,
            _ => return None,
        };
    }
    Some(eframe::egui::KeyboardShortcut::new(m, key_of(key[0])?))
}

/// Commands text boxes handle themselves (undo, the clipboard, select all):
/// their keys are left to the box that has the keyboard.
pub fn text_box_handles(cmd: Cmd) -> bool {
    matches!(cmd, Cmd::Undo | Cmd::Redo | Cmd::Cut | Cmd::Copy | Cmd::Paste | Cmd::SelectAll)
}

/// Every menu shortcut and its command (menu bar and right-click menu), for
/// the keyboard on Windows and Linux; the Mac's menu bar handles its own.
pub fn all_shortcuts() -> Vec<(&'static str, Cmd)> {
    fn walk(list: Vec<Entry>, out: &mut Vec<(&'static str, Cmd)>) {
        for e in list {
            match e {
                Entry::Item(cmd, _, keys) | Entry::Check(cmd, _, keys) if !keys.is_empty() => {
                    if !out.iter().any(|(_, c)| *c == cmd) {
                        out.push((keys, cmd));
                    }
                }
                Entry::Sub(_, inner) => walk(inner, out),
                _ => {}
            }
        }
    }
    let mut out = Vec::new();
    for (_, entries) in layout() {
        walk(entries, &mut out);
    }
    walk(context_layout(true), &mut out);
    out
}

/// A shortcut as the menus show it: "⌘⇧X" on a Mac, "Ctrl+Shift+X" elsewhere.
pub fn shortcut_label(keys: &str) -> String {
    let keys = platform_keys(keys);
    if keys.is_empty() {
        return String::new();
    }
    let parts: Vec<&str> = keys.split('+').collect();
    let (mods, key) = parts.split_at(parts.len() - 1);
    let key = match key[0] {
        "Backquote" => "`",
        "Backslash" => "\\",
        "Minus" => "-",
        "Slash" => "/",
        "Equal" => "=",
        "BracketLeft" => "[",
        "BracketRight" => "]",
        k => k,
    };
    if cfg!(target_os = "macos") {
        let order = [("Control", "⌃"), ("Alt", "⌥"), ("Shift", "⇧"), ("CmdOrCtrl", "⌘")];
        let mut out: String = order.iter().filter(|(m, _)| mods.contains(m)).map(|(_, s)| *s).collect();
        out.push_str(key);
        out
    } else {
        let mut out: Vec<String> = mods.iter().map(|m| if *m == "CmdOrCtrl" || *m == "Control" { "Ctrl".into() } else { m.to_string() }).collect();
        out.push(key.to_string());
        out.join("+")
    }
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
                Item(Cmd::NewWindow, "New Window", "CmdOrCtrl+Shift+N"),
                Item(Cmd::Open, "Open…", "CmdOrCtrl+O"),
                Item(Cmd::QuickOpen, "Open Quickly…", "CmdOrCtrl+Shift+P"),
                Recent,
                Item(Cmd::OpenFolder, "Open Folder…", "CmdOrCtrl+Shift+O"),
                Item(Cmd::CloneRepo, "Clone Repository…", ""),
                Item(Cmd::CloseFolder, "Close Folder", ""),
                Sep,
                Item(Cmd::Save, "Save", "CmdOrCtrl+S"),
                Item(Cmd::SaveAs, "Save As…", "CmdOrCtrl+Shift+S"),
                Item(Cmd::SaveAll, "Save All", "CmdOrCtrl+Alt+S"),
                Check(Cmd::ToggleAutoSave, "Auto Save", ""),
                Item(Cmd::RecoverDrafts, "Recover Unsaved Drafts…", ""),
                Sep,
                Item(Cmd::ExportPdf, "Export as PDF…", "CmdOrCtrl+Shift+E"),
                Item(Cmd::ExportDocx, "Export as Word (.docx)…", ""),
                Item(Cmd::ExportHtml, "Export as HTML…", ""),
                Item(Cmd::ExportEpub, "Export as EPUB…", ""),
                Item(Cmd::ExportLatex, "Export as LaTeX…", ""),
                Item(Cmd::ExportRtf, "Export as RTF…", ""),
                Item(Cmd::ExportImage, "Export as Image…", ""),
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
                Sub(
                    "Copy As",
                    vec![
                        Item(Cmd::CopyAsMarkdown, "Copy as Markdown", ""),
                        Item(Cmd::CopyAsHtml, "Copy as HTML Code", ""),
                        Item(Cmd::CopyAsPlain, "Copy as Plain Text", ""),
                    ],
                ),
                Item(Cmd::SelectAll, "Select All", "CmdOrCtrl+A"),
                Sep,
                Sub(
                    "Find and Replace",
                    vec![
                        Item(Cmd::Find, "Find…", "CmdOrCtrl+F"),
                        Item(Cmd::FindNext, "Find Next", "CmdOrCtrl+G"),
                        Item(Cmd::FindPrev, "Find Previous", "CmdOrCtrl+Shift+G"),
                        Sep,
                        Item(Cmd::FindReplace, "Replace…", "CmdOrCtrl+Alt+F"),
                    ],
                ),
                Item(Cmd::SearchFolder, "Search in Folder…", "CmdOrCtrl+Shift+F"),
                Sep,
                Sub("Spelling and Grammar", vec![Check(Cmd::ToggleSpell, "Check Spelling While Typing", "")]),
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
                Item(Cmd::InsertMath, "Math Block", "CmdOrCtrl+Alt+B"),
                Item(Cmd::InsertDiagram, "Mermaid Diagram", ""),
                Item(Cmd::Quote, "Quote", "CmdOrCtrl+Alt+Q"),
                Sep,
                Item(Cmd::NumberList, "Numbered List", "CmdOrCtrl+Alt+O"),
                Item(Cmd::BulletList, "Bullet List", "CmdOrCtrl+Alt+U"),
                Item(Cmd::TaskList, "Task List", "CmdOrCtrl+Alt+X"),
                Sep,
                Item(Cmd::Rule, "Horizontal Line", "CmdOrCtrl+Alt+Minus"),
                Item(Cmd::InsertToc, "Table of Contents", ""),
                Item(Cmd::InsertFrontMatter, "YAML Front Matter", ""),
            ],
        ),
        (
            "Format",
            vec![
                Item(Cmd::Bold, "Bold", "CmdOrCtrl+B"),
                Item(Cmd::Italic, "Italic", "CmdOrCtrl+I"),
                Item(Cmd::InlineCode, "Code", "CmdOrCtrl+Shift+Backquote"),
                Item(Cmd::Strike, "Strikethrough", "CmdOrCtrl+Shift+X"),
                Item(Cmd::InlineMath, "Inline Math", "Control+M"),
                Item(Cmd::ClearFormat, "Clear Format", "CmdOrCtrl+Backslash"),
                Sep,
                Item(Cmd::Link, "Hyperlink", "CmdOrCtrl+K"),
                Item(Cmd::Image, "Image", "CmdOrCtrl+Control+I"),
                Item(Cmd::InsertImageFile, "Insert Local Image…", ""),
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
                Item(Cmd::CompareWithHead, "Compare with Last Commit", "CmdOrCtrl+Alt+D"),
                Item(Cmd::FileHistory, "File History…", "CmdOrCtrl+Alt+H"),
                Sep,
                Check(Cmd::ToggleFocus, "Focus Mode", "F8"),
                Check(Cmd::ToggleTypewriter, "Typewriter Mode", "F9"),
                Check(Cmd::ToggleCodeLineNumbers, "Line Numbers in Code Blocks", ""),
                Sep,
                Check(Cmd::ToggleToolbar, "Show Formatting Bar", "CmdOrCtrl+Shift+B"),
                Check(Cmd::ToggleSidebar, "Show Sidebar", "CmdOrCtrl+Shift+L"),
                Check(Cmd::ToggleAgent, "Show Assistant", "CmdOrCtrl+J"),
                Item(Cmd::ShowFiles, "Files", "CmdOrCtrl+Shift+3"),
                Item(Cmd::ShowOutline, "Outline", "CmdOrCtrl+Shift+1"),
                Item(Cmd::ShowChanges, "Changes", "CmdOrCtrl+Shift+2"),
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
                Sep,
                ThemeList(false),
                ThemeList(true),
                Sep,
                Item(Cmd::OpenThemesFolder, "Open Themes Folder…", ""),
                Item(Cmd::ReloadThemes, "Reload Themes", ""),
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

    thread_local! {
        /// The Themes ▸ Formatted View and Source View submenus, while the menu is built.
        static THEME_MENUS: std::cell::RefCell<[Option<Submenu>; 2]> = const { std::cell::RefCell::new([None, None]) };
    }

    pub struct NativeMenu {
        _menu: Menu,
        checks: Vec<(Cmd, CheckMenuItem)>,
        /// File ▸ Open Recent, and what it shows now.
        recent: Option<Submenu>,
        shown_recent: std::cell::RefCell<Option<(Vec<String>, Vec<String>)>>,
        /// Themes ▸ Formatted View / Source View, and what they show now.
        themes: [Option<Submenu>; 2],
        shown_themes: std::cell::RefCell<[Option<(Vec<String>, usize)>; 2]>,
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
            fn add(sub: &Submenu, entries: Vec<Entry>, checks: &mut Vec<(Cmd, CheckMenuItem)>, recent: &mut Option<Submenu>) {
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
                            add(&child, inner, checks, recent);
                            let _ = sub.append(&child);
                        }
                        Entry::Recent => {
                            let child = Submenu::new("Open Recent", true);
                            let _ = sub.append(&child);
                            *recent = Some(child);
                        }
                        Entry::ThemeList(source) => {
                            let child = Submenu::new(if source { "Source View" } else { "Formatted View" }, true);
                            let _ = sub.append(&child);
                            THEME_MENUS.with(|t| t.borrow_mut()[source as usize] = Some(child));
                        }
                        Entry::Sep => {
                            let _ = sub.append(&PredefinedMenuItem::separator());
                        }
                    }
                }
            }
            let mut recent = None;
            for (title, entries) in super::layout() {
                let sub = Submenu::new(title, true);
                add(&sub, entries, &mut checks, &mut recent);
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

            let themes = THEME_MENUS.with(|t| std::mem::take(&mut *t.borrow_mut()));
            let me = NativeMenu { _menu: menu, checks, recent, shown_recent: std::cell::RefCell::new(None), themes, shown_themes: Default::default() };
            me.set_recent(&[], &[]);
            me
        }

        /// Fills Themes ▸ Formatted View (or Source View) with the theme names,
        /// ticking the chosen one.
        pub fn set_themes(&self, source: bool, names: &[String], chosen: usize) {
            let k = source as usize;
            let Some(sub) = &self.themes[k] else { return };
            let key = (names.to_vec(), chosen);
            if self.shown_themes.borrow()[k].as_ref() == Some(&key) {
                return;
            }
            while sub.remove_at(0).is_some() {}
            for (i, name) in names.iter().enumerate().take(super::THEME_SLOTS as usize) {
                let cmd = if source { Cmd::SourceTheme(i as u8) } else { Cmd::FormattedTheme(i as u8) };
                let _ = sub.append(&CheckMenuItem::with_id(cmd.id(), name, true, i == chosen, None));
                if i == 0 {
                    let _ = sub.append(&PredefinedMenuItem::separator());
                }
            }
            self.shown_themes.borrow_mut()[k] = Some(key);
        }

        /// Clicking a tick item flips it by itself: rebuild the theme lists next time.
        pub fn refresh_themes(&self) {
            *self.shown_themes.borrow_mut() = Default::default();
        }

        /// Fills File ▸ Open Recent: files, then folders, then Clear Items.
        /// Each entry's label is its name and where it is.
        pub fn set_recent(&self, files: &[String], folders: &[String]) {
            let Some(sub) = &self.recent else { return };
            let key = (files.to_vec(), folders.to_vec());
            if self.shown_recent.borrow().as_ref() == Some(&key) {
                return;
            }
            while sub.remove_at(0).is_some() {}
            if files.is_empty() && folders.is_empty() {
                let _ = sub.append(&MenuItem::new("No Recent Files", false, None));
            }
            let mut n = 0u8;
            for label in files.iter().chain(folders.iter()) {
                if n == files.len() as u8 && n > 0 {
                    let _ = sub.append(&PredefinedMenuItem::separator());
                }
                if n >= super::RECENT_SLOTS {
                    break;
                }
                let _ = sub.append(&MenuItem::with_id(Cmd::OpenRecent(n).id(), label, true, None));
                n += 1;
            }
            let _ = sub.append(&PredefinedMenuItem::separator());
            let _ = sub.append(&MenuItem::with_id(Cmd::ClearRecent.id(), "Clear Items", !(files.is_empty() && folders.is_empty()), None));
            *self.shown_recent.borrow_mut() = Some(key);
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

#[cfg(test)]
mod tests {
    use super::*;

    /// Every shortcut in the menus works on Windows and Linux, and no two
    /// commands share one there.
    #[test]
    fn every_menu_shortcut_works_everywhere() {
        let all = all_shortcuts();
        assert!(all.len() > 60, "{}", all.len());
        let mut seen: Vec<(String, Cmd)> = Vec::new();
        for (keys, cmd) in &all {
            // As Windows and Linux read it.
            let parts: Vec<&str> = keys.split('+').collect();
            let mut win: Vec<&str> = parts.iter().map(|p| if *p == "Control" { "CmdOrCtrl" } else { p }).collect();
            if *keys == "CmdOrCtrl+Control+I" {
                win = vec!["CmdOrCtrl", "Shift", "I"];
            }
            let mut mods: Vec<&str> = win[..win.len() - 1].to_vec();
            mods.sort();
            mods.dedup();
            let id = format!("{}+{}", mods.join("+"), win[win.len() - 1]);
            assert!(parse_keys(keys).is_some(), "{keys} doesn't parse");
            if let Some((_, other)) = seen.iter().find(|(k, _)| *k == id) {
                panic!("{id} is both {other:?} and {cmd:?} on Windows and Linux");
            }
            seen.push((id, *cmd));
        }
    }
}
