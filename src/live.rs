//! Turns Markdown text into a styled layout that stays fully editable.
//!
//! Every character of the source is kept (so the cursor, selection and undo
//! work exactly like plain text), but syntax marks are faded on the line the
//! cursor is on and hidden everywhere else. Things a font can't draw (bullets,
//! check boxes, rules, code-block backgrounds, quote bars, images, emoji) are
//! returned as [`Deco`]s and painted around the text by the app.
//!
//! Supported: everything in the Markdown Guide's basic and extended syntax —
//! ATX and Setext headings (with {#ids}), paragraphs and line breaks, bold,
//! italic, bold-italic, block quotes (nested, with other elements inside),
//! ordered / unordered / nested lists, inline code, indented and fenced code
//! blocks with syntax highlighting, horizontal rules, links (inline, titled,
//! reference-style, <autolinks>, bare URLs and e-mail), images, escapes,
//! inline HTML, tables with alignment, footnotes, definition lists,
//! strikethrough, task lists, emoji shortcodes, ==highlight==, ~sub~ and ^sup^.

use crate::highlight::{self, Tok};
use eframe::egui;
use egui::text::LayoutJob;
use egui::{Align, Color32, FontFamily, FontId, Stroke, TextFormat};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// True when real bold / italic font files were loaded.
pub static STYLED_FONTS: AtomicBool = AtomicBool::new(false);

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Palette {
    pub bg: Color32,
    pub sidebar: Color32,
    pub text: Color32,
    pub heading: Color32,
    pub muted: Color32,
    pub faint: Color32,
    pub accent: Color32,
    pub code_bg: Color32,
    pub code_text: Color32,
    pub border: Color32,
    pub selection: Color32,
    pub selected: Color32,
    /// Visible outlines (tab strip, tables, rules).
    pub line: Color32,
    pub dark: bool,
    /// An editor theme's own colours for highlighted code (highlight::Tok order);
    /// None: the light or dark defaults below.
    pub syntax: Option<[Color32; 11]>,
}

impl Palette {
    /// Colour of a highlighted piece of code.
    pub fn code(&self, t: Tok) -> Color32 {
        if let Some(s) = &self.syntax {
            return s[t as usize];
        }
        let h = |s: &str| Color32::from_hex(s).unwrap_or(self.code_text);
        if self.dark {
            match t {
                Tok::Plain => self.code_text,
                Tok::Keyword => h("#ff7b72"),
                Tok::Type => h("#ffa657"),
                Tok::Str => h("#a5d6ff"),
                Tok::Number => h("#79c0ff"),
                Tok::Comment => h("#8b949e"),
                Tok::Tag => h("#7ee787"),
                Tok::Attr => h("#d2a8ff"),
                Tok::Meta => h("#ffa657"),
                Tok::Added => h("#7ee787"),
                Tok::Removed => h("#ffa198"),
            }
        } else {
            match t {
                Tok::Plain => self.code_text,
                Tok::Keyword => h("#a626a4"),
                Tok::Type => h("#c18401"),
                Tok::Str => h("#50a14f"),
                Tok::Number => h("#986801"),
                Tok::Comment => h("#a0a1a7"),
                Tok::Tag => h("#e45649"),
                Tok::Attr => h("#4078f2"),
                Tok::Meta => h("#0184bc"),
                Tok::Added => h("#22863a"),
                Tok::Removed => h("#b31d28"),
            }
        }
    }

    fn highlight_bg(&self) -> Color32 {
        if self.dark { Color32::from_rgb(0x6b, 0x5a, 0x1e) } else { Color32::from_rgb(0xff, 0xf1, 0x9c) }
    }
}

#[derive(Clone)]
pub struct Opts {
    /// Character index of the text cursor, when the editor has focus.
    pub cursor: Option<usize>,
    /// Fade everything except the paragraph being written.
    pub focus: bool,
    /// Body font size in points.
    pub size: f32,
    pub pal: Palette,
    /// Width available for text (for sizing images).
    pub wrap: f32,
    /// Natural sizes of images that could be loaded, by their source text.
    pub images: Arc<HashMap<String, [f32; 2]>>,
    /// Each ```mermaid block's diagram, in document order.
    pub diagrams: Arc<Vec<DiagramView>>,
    /// Show line numbers beside code blocks (View ▸ Line Numbers in Code Blocks).
    pub code_lines: bool,
    /// Drawn equations by their TeX and whether they're a $$ block (missing:
    /// still being drawn, so the TeX shows instead).
    pub math: Arc<HashMap<(String, bool), MathView>>,
}

/// What the formatted view knows about one equation.
#[derive(Clone, Debug, Default)]
pub struct MathView {
    /// Its natural size in points, and how far it reaches below the text's baseline.
    pub size: Option<[f32; 2]>,
    pub depth: f32,
    /// Why it couldn't be drawn.
    pub msg: Option<String>,
}

/// What the formatted view shows for one Mermaid block.
#[derive(Clone, Debug, Default)]
pub struct DiagramView {
    /// The drawn diagram's natural size in points, once it's ready.
    pub size: Option<[f32; 2]>,
    /// A note shown instead ("Drawing diagram…" or what's wrong with it).
    pub msg: Option<String>,
}

/// Space above and below a diagram.
pub const DIAGRAM_PAD: f32 = 14.0;

#[derive(Clone, Debug)]
pub enum Deco {
    /// Grey box behind a code block (char indices of its first and last line).
    Code { start: usize, end: usize },
    /// The language name shown in a code block's corner.
    CodeLang { at: usize, lang: String },
    /// Bars on the left of a quote line, one per nesting level.
    Quote { start: usize, end: usize, depth: usize, dim: bool },
    /// A horizontal rule drawn across the line starting at `at`.
    Rule { at: usize, dim: bool },
    /// Thin line under a big heading; `at` is the end of the heading line.
    HeadRule { at: usize, dim: bool },
    /// A list bullet at char `at`.
    Bullet { at: usize, depth: usize, dim: bool },
    /// A task check box at char `at`; `bracket` is the char index of `[`.
    Check { at: usize, bracket: usize, checked: bool, dim: bool },
    /// One table row: line start/end and the char index of every `|`.
    /// `stripe`: an even body row, shaded like Typora's (tr:nth-child(2n)).
    TableRow { start: usize, end: usize, pipes: Vec<usize>, header: bool, stripe: bool, dim: bool },
    /// A row of a table too wide for the page, drawn as a grid whose cells
    /// wrap inside their columns. The row's own text is hidden on a line
    /// `height` tall starting at char `at`; `cols` are the x offsets of the
    /// column borders from the text's left edge.
    TableGrid { at: usize, height: f32, cols: Vec<f32>, cells: Vec<GridCell>, header: bool, stripe: bool, dim: bool },
    /// The row being edited in a too-wide table: its cells flow as text, and
    /// a box `width` wide marks it.
    TableEdit { start: usize, end: usize, width: f32, dim: bool },
    /// A Mermaid diagram (block number `block`) drawn on the line starting at
    /// `at`, `size` points big, or `msg` in its place.
    Diagram { at: usize, block: usize, size: [f32; 2], msg: Option<String>, dim: bool },
    /// A picture shown on its own line (the line's first char is `at`).
    Image { at: usize, src: String, size: [f32; 2] },
    /// An emoji drawn where its :shortcode: is.
    Emoji { at: usize, glyph: &'static str, size: f32, dim: bool },
    /// A [toc] line shown as the document's table of contents: each heading's
    /// level, title and char index, one per `row` points, starting `top`
    /// points below the line's top.
    Toc { at: usize, entries: Vec<(usize, String, usize)>, top: f32, row: f32, size: f32, dim: bool },
    /// A code line's number, drawn in the gutter left of char `at`.
    LineNo { at: usize, n: usize, size: f32, dim: bool },
    /// An equation drawn where its TeX is: inline in the room left at char
    /// `at`, or a $$ block centred on the line starting at `at`, `pad`
    /// points below its top.
    Math { at: usize, tex: String, display: bool, size: [f32; 2], depth: f32, pad: f32, dim: bool },
}

/// Typora's table of contents (base.css `.md-toc { font-size: .9rem }`,
/// each level indented 2em more, `.md-toc-h1` bold; github theme
/// `.md-toc { margin-top: 20px; padding-bottom: 20px }`).
pub const TOC_SCALE: f32 = 0.9;
pub const TOC_MARGIN: f32 = 20.0;

/// True for Typora's table-of-contents line: `[toc]` alone (any case).
pub fn is_toc(l: &str) -> bool {
    l.trim().eq_ignore_ascii_case("[toc]")
}

/// The last line (index) of YAML front matter at the top, if the document
/// starts with `---` and has a closing `---` (or `...`) line.
pub fn front_matter_end(lines: &[&str]) -> Option<usize> {
    if lines.first().is_none_or(|l| l.trim_end() != "---") {
        return None;
    }
    (1..lines.len()).find(|&i| matches!(lines[i].trim_end(), "---" | "..."))
}

/// The document without its YAML front matter (for exports, which leave it
/// out like Typora's).
pub fn strip_front_matter(md: &str) -> &str {
    let lines: Vec<&str> = md.split('\n').collect();
    match front_matter_end(&lines) {
        Some(end) => {
            let skip: usize = lines[..=end].iter().map(|l| l.len() + 1).sum();
            md.get(skip.min(md.len())..).unwrap_or("").trim_start_matches('\n')
        }
        None => md,
    }
}

/// One cell of a [`Deco::TableGrid`] row.
#[derive(Clone, Debug)]
pub struct GridCell {
    /// The cell's styled text (marks hidden), wrapped at its column's width.
    pub job: LayoutJob,
    /// Where the text goes: x offset from the text's left edge (already moved
    /// for centred / right alignment), and y offset from the row's top.
    pub x: f32,
    pub y: f32,
    /// The cell's area: x offsets of its column's left and right borders.
    pub x0: f32,
    pub x1: f32,
    /// Char index (in the document) of the cell text's first character.
    pub src: usize,
}

/// Measures how wide a piece of text is in a given font.
pub type Measure<'a> = dyn FnMut(&str, &FontId) -> f32 + 'a;

/// Table cell padding, from Typora's github theme (`th, td { padding: 6px 13px }`).
const CELL_PAD: f32 = 13.0;
const CELL_PAD_Y: f32 = 6.0;
/// Narrowest column (`table.md-table td { min-width: 32px }` in Typora's base.css).
const MIN_COL: f32 = 32.0;

#[derive(Clone, Copy)]
struct Sty {
    size: f32,
    bold: bool,
    italic: bool,
    strike: bool,
    underline: bool,
    mono: bool,
    color: Color32,
    bg: Color32,
    line_h: f32,
    dim: bool,
    /// 1 = superscript, -1 = subscript.
    script: i8,
}

/// The formatted view's fonts: the editor theme's ("ed", set up in main.rs's
/// setup_fonts), in the style asked for.
fn family(bold: bool, italic: bool) -> (FontFamily, bool) {
    if STYLED_FONTS.load(Ordering::Relaxed) {
        let fam = match (bold, italic) {
            (false, false) => "ed",
            (true, false) => "ed-bold",
            (false, true) => "ed-italic",
            (true, true) => "ed-bolditalic",
        };
        (FontFamily::Name(fam.into()), false)
    } else {
        (FontFamily::Name("ed".into()), italic)
    }
}

/// Code in the formatted view, and all of the source view.
pub fn code_family() -> FontFamily {
    FontFamily::Name("ed-mono".into())
}
pub fn source_family() -> FontFamily {
    FontFamily::Name("src-mono".into())
}

fn tf(s: &Sty) -> TextFormat {
    let (fam, synth_italic) = if s.mono { (code_family(), s.italic) } else { family(s.bold, s.italic) };
    let fade = |c: Color32| if s.dim { c.gamma_multiply(0.28) } else { c };
    let color = fade(s.color);
    let size = if s.script != 0 { (s.size * 0.72).round().max(1.0) } else { s.size };
    let mut f = TextFormat {
        font_id: FontId::new(size, fam),
        color,
        background: fade(s.bg),
        italics: synth_italic,
        line_height: if s.script != 0 { None } else { Some(s.line_h) },
        ..Default::default()
    };
    if s.script > 0 {
        f.valign = Align::TOP;
    } else if s.script < 0 {
        f.valign = Align::BOTTOM;
    }
    if s.strike {
        f.strikethrough = Stroke::new(1.0, color);
    }
    if s.underline {
        f.underline = Stroke::new(1.0, color);
    }
    f
}

pub(crate) struct Line<'a> {
    pub start: usize, // char index
    pub text: &'a str,
    pub nl: bool,
}

pub(crate) fn split_lines(text: &str) -> Vec<Line<'_>> {
    let mut out = Vec::new();
    let mut cs = 0;
    for raw in text.split_inclusive('\n') {
        let (l, nl) = match raw.strip_suffix('\n') {
            Some(l) => (l, true),
            None => (raw, false),
        };
        out.push(Line { start: cs, text: l, nl });
        cs += l.chars().count() + nl as usize;
    }
    out
}

pub fn is_hr(t: &str) -> bool {
    let lead = t.len() - t.trim_start().len();
    if lead > 3 {
        return false;
    }
    let t = t.trim();
    let mut ch = None;
    let mut n = 0;
    for c in t.chars() {
        if c == ' ' {
            continue;
        }
        if !matches!(c, '-' | '*' | '_') || ch.is_some_and(|x| x != c) {
            return false;
        }
        ch = Some(c);
        n += 1;
    }
    n >= 3
}

pub fn heading_level(l: &str) -> Option<usize> {
    let lead = l.len() - l.trim_start_matches(' ').len();
    if lead > 3 {
        return None;
    }
    let t = &l[lead..];
    let h = t.chars().take_while(|c| *c == '#').count();
    if (1..=6).contains(&h) && (t.len() == h || matches!(t.as_bytes()[h], b' ' | b'\t')) { Some(h) } else { None }
}

pub struct ListMarker {
    pub indent: usize,     // bytes of leading white space
    pub marker_end: usize, // byte index just after "- " or "1. "
    pub ordered: bool,
    pub task: Option<(bool, usize)>, // checked, byte index after "[ ] "
}

pub fn list_marker(l: &str) -> Option<ListMarker> {
    let indent = l.len() - l.trim_start_matches([' ', '\t']).len();
    let rest = &l[indent..];
    let b = rest.as_bytes();
    let (marker_len, ordered) = if b.len() >= 2 && matches!(b[0], b'-' | b'*' | b'+') && b[1] == b' ' {
        (2, false)
    } else {
        let d = rest.chars().take_while(|c| c.is_ascii_digit()).count();
        if d > 0 && d < 10 && b.len() > d + 1 && matches!(b[d], b'.' | b')') && b[d + 1] == b' ' {
            (d + 2, true)
        } else {
            return None;
        }
    };
    let marker_end = indent + marker_len;
    let after = &l[marker_end..];
    let task = if after.starts_with("[ ] ") || after == "[ ]" {
        Some((false, (marker_end + 4).min(l.len())))
    } else if after.starts_with("[x] ") || after.starts_with("[X] ") || after == "[x]" || after == "[X]" {
        Some((true, (marker_end + 4).min(l.len())))
    } else {
        None
    };
    Some(ListMarker { indent, marker_end, ordered, task })
}

/// Length of a quote's `> > ` prefix and how deep it nests.
fn quote_marker(l: &str) -> Option<(usize, usize)> {
    let indent = l.len() - l.trim_start_matches(' ').len();
    if indent > 3 || !l[indent..].starts_with('>') {
        return None;
    }
    let b = l.as_bytes();
    let mut i = indent;
    let mut depth = 0;
    while i < b.len() && (b[i] == b'>' || b[i] == b' ') {
        if b[i] == b'>' {
            depth += 1;
        }
        i += 1;
    }
    Some((i, depth))
}

fn is_table_sep(l: &str) -> bool {
    let t = l.trim();
    t.contains('-') && t.contains('|') && t.chars().all(|c| matches!(c, '|' | '-' | ':' | ' '))
}

/// Byte positions of the unescaped `|` in a table line (not inside `code`).
fn pipe_positions(l: &str) -> Vec<usize> {
    let b = l.as_bytes();
    let mut out = Vec::new();
    let mut in_code = false;
    for i in 0..b.len() {
        match b[i] {
            b'`' => in_code = !in_code,
            b'|' if !in_code && (i == 0 || b[i - 1] != b'\\') => out.push(i),
            _ => {}
        }
    }
    out
}

/// Column alignment from a |:---|:--:|---:| line: 0 left, 1 centre, 2 right.
fn alignments(sep: &str) -> Vec<u8> {
    let p = pipe_positions(sep);
    p.windows(2)
        .map(|w| {
            let c = sep[w[0] + 1..w[1]].trim();
            match (c.starts_with(':'), c.ends_with(':')) {
                (true, true) => 1,
                (false, true) => 2,
                _ => 0,
            }
        })
        .collect()
}

fn is_setext_underline(l: &str) -> Option<u8> {
    let lead = l.len() - l.trim_start().len();
    let t = l.trim();
    if lead > 3 || t.len() < 2 {
        return None;
    }
    if t.chars().all(|c| c == '=') {
        Some(1)
    } else if t.chars().all(|c| c == '-') {
        Some(2)
    } else {
        None
    }
}

/// Fenced-code opener: (fence char, length, info string).
fn fence_open(l: &str) -> Option<(char, usize, String)> {
    let t = l.trim_start();
    if l.len() - t.len() > 3 {
        return None;
    }
    let c = t.chars().next()?;
    if c != '`' && c != '~' {
        return None;
    }
    let n = t.chars().take_while(|&x| x == c).count();
    if n < 3 || (c == '`' && t[n..].contains('`')) {
        return None;
    }
    Some((c, n, t[n..].trim().to_string()))
}

/// `[id]: url "title"` reference definition → the id.
fn ref_def(l: &str) -> Option<String> {
    let t = l.trim_start();
    if l.len() - t.len() > 3 || !t.starts_with('[') || t.starts_with("[^") {
        return None;
    }
    let j = t.find("]:")?;
    let id = &t[1..j];
    (!id.is_empty()).then(|| id.to_lowercase())
}

/// The emoji for a :shortcode: (the common GitHub / Slack names).
pub fn emoji(name: &str) -> Option<&'static str> {
    Some(match name {
        "smile" => "😄", "smiley" => "😃", "grinning" => "😀", "joy" => "😂", "rofl" => "🤣", "laughing" => "😆",
        "wink" => "😉", "blush" => "😊", "heart_eyes" => "😍", "kissing_heart" => "😘", "yum" => "😋",
        "sunglasses" => "😎", "thinking" => "🤔", "neutral_face" => "😐", "expressionless" => "😑",
        "unamused" => "😒", "sweat_smile" => "😅", "sweat" => "😓", "pensive" => "😔", "confused" => "😕",
        "upside_down_face" => "🙃", "relieved" => "😌", "sleepy" => "😪", "sleeping" => "😴", "mask" => "😷",
        "nerd_face" => "🤓", "worried" => "😟", "cry" => "😢", "sob" => "😭", "scream" => "😱", "angry" => "😠",
        "rage" => "😡", "triumph" => "😤", "flushed" => "😳", "astonished" => "😲", "open_mouth" => "😮",
        "hushed" => "😯", "zipper_mouth_face" => "🤐", "innocent" => "😇", "smirk" => "😏", "star_struck" => "🤩",
        "partying_face" => "🥳", "slightly_smiling_face" => "🙂", "hugs" => "🤗", "shushing_face" => "🤫",
        "skull" => "💀", "ghost" => "👻", "alien" => "👽", "robot" => "🤖", "poop" | "hankey" => "💩",
        "clown_face" => "🤡", "see_no_evil" => "🙈", "hear_no_evil" => "🙉", "speak_no_evil" => "🙊",
        "heart" => "❤️", "orange_heart" => "🧡", "yellow_heart" => "💛", "green_heart" => "💚",
        "blue_heart" => "💙", "purple_heart" => "💜", "black_heart" => "🖤", "broken_heart" => "💔",
        "two_hearts" => "💕", "sparkling_heart" => "💖", "100" => "💯", "boom" => "💥", "sparkles" => "✨",
        "star" => "⭐", "star2" => "🌟", "dizzy" => "💫", "zap" => "⚡", "fire" => "🔥", "snowflake" => "❄️",
        "sunny" => "☀️", "cloud" => "☁️", "umbrella" => "☔", "rainbow" => "🌈", "ocean" => "🌊",
        "+1" | "thumbsup" => "👍", "-1" | "thumbsdown" => "👎", "ok_hand" => "👌", "clap" => "👏",
        "wave" => "👋", "raised_hands" => "🙌", "pray" => "🙏", "muscle" => "💪", "point_right" => "👉",
        "point_left" => "👈", "point_up" => "☝️", "point_down" => "👇", "v" => "✌️", "crossed_fingers" => "🤞",
        "metal" => "🤘", "fist" => "✊", "handshake" => "🤝", "eyes" => "👀", "brain" => "🧠",
        "tada" => "🎉", "confetti_ball" => "🎊", "gift" => "🎁", "balloon" => "🎈", "trophy" => "🏆",
        "medal_sports" => "🏅", "rocket" => "🚀", "airplane" => "✈️", "car" => "🚗", "bike" => "🚲",
        "house" => "🏠", "office" => "🏢", "hospital" => "🏥", "school" => "🏫", "earth_americas" => "🌎",
        "coffee" => "☕", "tea" => "🍵", "beer" => "🍺", "wine_glass" => "🍷", "pizza" => "🍕",
        "hamburger" => "🍔", "fries" => "🍟", "cake" => "🍰", "cookie" => "🍪", "apple" => "🍎",
        "banana" => "🍌", "cherries" => "🍒", "strawberry" => "🍓", "watermelon" => "🍉", "lemon" => "🍋",
        "dog" => "🐶", "cat" => "🐱", "mouse" => "🐭", "rabbit" => "🐰", "fox_face" => "🦊", "bear" => "🐻",
        "panda_face" => "🐼", "koala" => "🐨", "tiger" => "🐯", "lion" => "🦁", "cow" => "🐮", "pig" => "🐷",
        "frog" => "🐸", "monkey" => "🐒", "chicken" => "🐔", "penguin" => "🐧", "bird" => "🐦", "bug" => "🐛",
        "bee" | "honeybee" => "🐝", "butterfly" => "🦋", "snail" => "🐌", "turtle" => "🐢", "snake" => "🐍",
        "octopus" => "🐙", "fish" => "🐟", "whale" => "🐳", "dolphin" => "🐬", "unicorn" => "🦄",
        "seedling" => "🌱", "evergreen_tree" => "🌲", "deciduous_tree" => "🌳", "palm_tree" => "🌴",
        "cactus" => "🌵", "tulip" => "🌷", "rose" => "🌹", "sunflower" => "🌻", "cherry_blossom" => "🌸",
        "four_leaf_clover" => "🍀", "maple_leaf" => "🍁", "fallen_leaf" => "🍂", "mushroom" => "🍄",
        "moon" => "🌙", "earth_africa" => "🌍", "globe_with_meridians" => "🌐", "warning" => "⚠️",
        "x" => "❌", "heavy_check_mark" => "✔️", "white_check_mark" => "✅", "ballot_box_with_check" => "☑️",
        "heavy_plus_sign" => "➕", "heavy_minus_sign" => "➖", "question" => "❓", "exclamation" => "❗",
        "bangbang" => "‼️", "no_entry" => "⛔", "stop_sign" => "🛑", "construction" => "🚧", "bulb" => "💡",
        "memo" | "pencil" => "📝", "pencil2" => "✏️", "book" => "📖", "books" => "📚", "bookmark" => "🔖",
        "notebook" => "📓", "clipboard" => "📋", "pushpin" => "📌", "paperclip" => "📎", "scissors" => "✂️",
        "lock" => "🔒", "unlock" => "🔓", "key" => "🔑", "hammer" => "🔨", "wrench" => "🔧", "gear" => "⚙️",
        "link" => "🔗", "mag" => "🔍", "bell" => "🔔", "mega" => "📣", "loudspeaker" => "📢",
        "email" | "envelope" => "✉️", "inbox_tray" => "📥", "outbox_tray" => "📤", "package" => "📦",
        "calendar" => "📆", "date" => "📅", "chart_with_upwards_trend" => "📈",
        "chart_with_downwards_trend" => "📉", "bar_chart" => "📊", "computer" => "💻", "keyboard" => "⌨️",
        "iphone" => "📱", "phone" | "telephone" => "☎️", "camera" => "📷", "tv" => "📺", "watch" => "⌚",
        "hourglass" => "⌛", "alarm_clock" => "⏰", "stopwatch" => "⏱️", "moneybag" => "💰",
        "dollar" => "💵", "credit_card" => "💳", "gem" => "💎", "musical_note" => "🎵", "notes" => "🎶",
        "art" => "🎨", "video_game" => "🎮", "dart" => "🎯", "game_die" => "🎲", "soccer" => "⚽",
        "basketball" => "🏀", "football" => "🏈", "tennis" => "🎾", "checkered_flag" => "🏁",
        "triangular_flag_on_post" => "🚩", "white_flag" => "🏳️", "rotating_light" => "🚨",
        "arrow_right" => "➡️", "arrow_left" => "⬅️", "arrow_up" => "⬆️", "arrow_down" => "⬇️",
        "recycle" => "♻️", "copyright" => "©️", "registered" => "®️", "tm" => "™️", "information_source" => "ℹ️",
        "zzz" => "💤", "sweat_drops" => "💦", "droplet" => "💧", "dash" => "💨", "bomb" => "💣",
        "speech_balloon" => "💬", "thought_balloon" => "💭", "hourglass_flowing_sand" => "⏳",
        _ => return None,
    })
}

/// Builds one layout job; holds what every helper needs.
struct L<'a, 'm> {
    job: LayoutJob,
    decos: Vec<Deco>,
    pal: Palette,
    measure: &'a mut Measure<'m>,
    refs: &'a HashSet<String>,
    /// Space to leave before the next piece of text (room for painted
    /// boxes, emoji and table padding).
    pending: f32,
    /// Drawn equations (see Opts::math).
    math: &'a HashMap<(String, bool), MathView>,
}

/// Index just past the `]` matching the `[` at s[0] (nesting allowed).
fn bracket_end(s: &str) -> Option<usize> {
    let mut depth = 0i32;
    let mut esc = false;
    for (i, c) in s.char_indices() {
        if esc {
            esc = false;
            continue;
        }
        match c {
            '\\' => esc = true,
            '[' => depth += 1,
            ']' => {
                depth -= 1;
                if depth == 0 {
                    return Some(i + 1);
                }
            }
            _ => {}
        }
    }
    None
}

/// Index just past the `)` matching the `(` at s[0].
fn paren_end(s: &str) -> Option<usize> {
    let mut depth = 0i32;
    for (i, c) in s.char_indices() {
        match c {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    return Some(i + 1);
                }
            }
            _ => {}
        }
    }
    None
}

/// Find `pat` in `s`, not escaped, not right after a space, with text before it.
fn find_close(s: &str, pat: &str) -> Option<usize> {
    let mut from = 0;
    while let Some(j) = s[from..].find(pat) {
        let j = from + j;
        if j > 0 && !s[..j].ends_with('\\') && !s[..j].ends_with(' ') {
            return Some(j);
        }
        from = j + pat.len();
    }
    None
}

fn is_autolink(inner: &str) -> bool {
    let url = ["http://", "https://", "ftp://", "mailto:"].iter().any(|p| inner.starts_with(p));
    let mail = inner.contains('@') && !inner.contains(' ') && inner.contains('.');
    (url || mail) && !inner.contains(' ')
}

/// An HTML tag at the start of `s`: (lower-case name, is closing tag, byte length).
fn html_tag(s: &str) -> Option<(String, bool, usize)> {
    let b = s.as_bytes();
    if b.first() != Some(&b'<') {
        return None;
    }
    let closing = b.get(1) == Some(&b'/');
    let start = if closing { 2 } else { 1 };
    let name_len = s[start..].find(|c: char| !c.is_ascii_alphanumeric()).unwrap_or(s.len() - start);
    if name_len == 0 || !s[start..].starts_with(|c: char| c.is_ascii_alphabetic()) {
        return None;
    }
    let end = s.find('>')? + 1;
    Some((s[start..start + name_len].to_lowercase(), closing, end))
}

const VOID_TAGS: &[&str] = &["br", "hr", "img", "wbr", "input", "meta", "link", "source"];

impl L<'_, '_> {
    fn push(&mut self, s: &str, sty: &Sty) {
        if !s.is_empty() {
            let lead = std::mem::take(&mut self.pending);
            self.job.append(s, lead, tf(sty));
        }
    }

    /// Syntax marks: faded on the active line, hidden elsewhere.
    /// With `keep_width` the hidden mark still takes its space.
    fn mark(&mut self, s: &str, sty: &Sty, active: bool, keep_width: bool) {
        if s.is_empty() {
            return;
        }
        let mut m = Sty { bold: false, italic: false, strike: false, underline: false, bg: Color32::TRANSPARENT, script: 0, ..*sty };
        if active {
            m.color = self.pal.faint;
        } else {
            m.color = Color32::TRANSPARENT;
            if !keep_width {
                m.size = 0.1;
            }
        }
        self.push(s, &m);
    }

    /// A hidden mark that leaves `room` points of space (bullets, boxes,
    /// definition indents); shown faded when the cursor is on the line.
    fn mark_room(&mut self, s: &str, sty: &Sty, active: bool, room: f32) {
        if active || s.is_empty() {
            self.mark(s, sty, active, true);
            return;
        }
        let m = Sty { bold: false, italic: false, strike: false, underline: false, script: 0, color: Color32::TRANSPARENT, size: 0.1, bg: Color32::TRANSPARENT, ..*sty };
        self.push(s, &m);
        self.pending += room;
    }

    fn inline(&mut self, s: &str, sty: Sty, active: bool, at: usize) {
        let pal = self.pal;
        let mut i = 0;
        let mut plain = 0;
        while i < s.len() {
            let rest = &s[i..];
            let c = rest.chars().next().unwrap();
            let prev = s[..i].chars().next_back();
            let flush = |me: &mut Self, from: usize, upto: usize| {
                if from < upto {
                    me.push(&s[from..upto], &sty);
                }
            };
            let char_at = |b: usize| at + s[..b].chars().count();

            // Backslash escapes, and a trailing backslash line break.
            if c == '\\' {
                if rest.len() == 1 {
                    flush(self, plain, i);
                    self.mark("\\", &sty, active, false);
                    i += 1;
                    plain = i;
                    continue;
                }
                let n = rest[1..].chars().next().unwrap();
                if n.is_ascii_punctuation() {
                    flush(self, plain, i);
                    self.mark("\\", &sty, active, false);
                    plain = i + 1;
                    i += 1 + n.len_utf8();
                    continue;
                }
            }
            // `code` (any number of backticks).
            if c == '`' {
                let ticks = rest.chars().take_while(|c| *c == '`').count();
                let pat = &rest[..ticks];
                if let Some(j) = rest[ticks..].find(pat) {
                    flush(self, plain, i);
                    self.mark(pat, &sty, active, false);
                    let code = Sty {
                        mono: true,
                        size: (sty.size * 0.88).round(),
                        color: pal.code_text,
                        bg: pal.code_bg,
                        bold: false,
                        italic: false,
                        script: 0,
                        ..sty
                    };
                    self.push(&rest[ticks..ticks + j], &code);
                    self.mark(pat, &sty, active, false);
                    i += ticks + j + ticks;
                    plain = i;
                    continue;
                }
            }
            if c == '<' {
                // <!-- comments -->
                if rest.starts_with("<!--") {
                    if let Some(j) = rest.find("-->") {
                        flush(self, plain, i);
                        let end = j + 3;
                        if active {
                            self.push(&rest[..end], &Sty { color: pal.faint, italic: true, ..sty });
                        } else {
                            self.mark(&rest[..end], &sty, false, false);
                        }
                        i += end;
                        plain = i;
                        continue;
                    }
                }
                // <https://autolinks> and <mail@addresses>
                if let Some(j) = rest.find('>') {
                    if is_autolink(&rest[1..j]) {
                        flush(self, plain, i);
                        self.mark("<", &sty, active, false);
                        self.push(&rest[1..j], &Sty { color: pal.accent, ..sty });
                        self.mark(">", &sty, active, false);
                        i += j + 1;
                        plain = i;
                        continue;
                    }
                }
                // Inline HTML tags.
                if let Some((name, closing, len)) = html_tag(rest) {
                    flush(self, plain, i);
                    let tag = &rest[..len];
                    if closing || VOID_TAGS.contains(&name.as_str()) || tag.ends_with("/>") {
                        self.mark(tag, &sty, active, false);
                        i += len;
                        plain = i;
                        continue;
                    }
                    let close = format!("</{name}>");
                    let lower = rest[len..].to_lowercase();
                    if let Some(j) = lower.find(&close) {
                        let inner = &rest[len..len + j];
                        let st = match name.as_str() {
                            "b" | "strong" => Sty { bold: true, ..sty },
                            "i" | "em" | "cite" | "var" | "dfn" => Sty { italic: true, ..sty },
                            "u" | "ins" => Sty { underline: true, ..sty },
                            "s" | "del" | "strike" => Sty { strike: true, ..sty },
                            "mark" => Sty { bg: pal.highlight_bg(), ..sty },
                            "sub" => Sty { script: -1, ..sty },
                            "sup" => Sty { script: 1, ..sty },
                            "small" => Sty { size: (sty.size * 0.85).round(), ..sty },
                            "code" | "kbd" | "samp" | "tt" => Sty {
                                mono: true,
                                size: (sty.size * 0.88).round(),
                                bg: pal.code_bg,
                                color: pal.code_text,
                                ..sty
                            },
                            "a" => Sty { color: pal.accent, ..sty },
                            "abbr" => Sty { underline: true, ..sty },
                            _ => sty,
                        };
                        self.mark(tag, &sty, active, false);
                        self.inline(inner, st, active, char_at(i + len));
                        self.mark(&rest[len + j..len + j + close.len()], &sty, active, false);
                        i += len + j + close.len();
                        plain = i;
                        continue;
                    }
                    self.mark(tag, &sty, active, false);
                    i += len;
                    plain = i;
                    continue;
                }
            }
            // $inline math$: the drawn equation, or its TeX on the line being edited.
            if c == '$' && !rest.starts_with("$$") {
                if let Some(end) = crate::math::closing_dollar(rest.as_bytes(), 1) {
                    flush(self, plain, i);
                    let tex = &rest[1..end];
                    let view = self.math.get(&(tex.to_string(), false)).filter(|_| !active).and_then(|v| v.size.map(|s| (s, v.depth)));
                    match view {
                        Some(([w, h], depth)) => {
                            // The equation's room, and a line tall enough for it.
                            let tall = Sty { line_h: sty.line_h.max(h + 6.0), ..sty };
                            self.mark_room(&rest[..end + 1], &tall, false, w);
                            self.decos.push(Deco::Math { at: char_at(i), tex: tex.to_string(), display: false, size: [w, h], depth, pad: 0.0, dim: sty.dim });
                        }
                        None => {
                            self.mark("$", &sty, active, false);
                            let m = Sty { mono: true, size: (sty.size * 0.88).round(), color: pal.code_text, bold: false, italic: false, script: 0, ..sty };
                            self.push(tex, &m);
                            self.mark("$", &sty, active, false);
                        }
                    }
                    i += end + 1;
                    plain = i;
                    continue;
                }
            }
            // ***bold italic*** / ___bold italic___
            if (rest.starts_with("***") || rest.starts_with("___")) && !rest[3..].starts_with([' ', '*', '_']) {
                let pat = &rest[..3];
                if let Some(j) = find_close(&rest[3..], pat) {
                    flush(self, plain, i);
                    self.mark(pat, &sty, active, false);
                    self.inline(&rest[3..3 + j], Sty { bold: true, italic: true, ..sty }, active, char_at(i + 3));
                    self.mark(pat, &sty, active, false);
                    i += 3 + j + 3;
                    plain = i;
                    continue;
                }
            }
            // **bold** __bold__ ~~strike~~ ==highlight==
            let mut matched = false;
            for pat in ["**", "__", "~~", "=="] {
                if !rest.starts_with(pat) || rest[2..].starts_with(' ') {
                    continue;
                }
                if pat == "__" && prev.is_some_and(|p| p.is_alphanumeric()) {
                    continue;
                }
                if let Some(j) = find_close(&rest[2..], pat) {
                    flush(self, plain, i);
                    self.mark(pat, &sty, active, false);
                    let inner = match pat {
                        "~~" => Sty { strike: true, ..sty },
                        "==" => Sty { bg: pal.highlight_bg(), ..sty },
                        _ => Sty { bold: true, ..sty },
                    };
                    self.inline(&rest[2..2 + j], inner, active, char_at(i + 2));
                    self.mark(pat, &sty, active, false);
                    i += 2 + j + 2;
                    plain = i;
                    matched = true;
                    break;
                }
            }
            if matched {
                continue;
            }
            // *italic* / _italic_
            if (c == '*' || c == '_') && rest.len() > 1 && !rest[1..].starts_with([' ', c]) {
                let ok_prev = c == '*' || !prev.is_some_and(|p| p.is_alphanumeric());
                let pat = &rest[..1];
                if let (true, Some(j)) = (ok_prev, find_close(&rest[1..], pat)) {
                    let after = rest[1 + j + 1..].chars().next();
                    if !(c == '_' && after.is_some_and(|a| a.is_alphanumeric())) {
                        flush(self, plain, i);
                        self.mark(pat, &sty, active, false);
                        self.inline(&rest[1..1 + j], Sty { italic: true, ..sty }, active, char_at(i + 1));
                        self.mark(pat, &sty, active, false);
                        i += 1 + j + 1;
                        plain = i;
                        continue;
                    }
                }
            }
            // ~subscript~ and ^superscript^
            if (c == '~' || c == '^') && rest.len() > 2 {
                if let Some(j) = rest[1..].find(c) {
                    let inner = &rest[1..1 + j];
                    if j > 0 && !inner.contains(char::is_whitespace) {
                        flush(self, plain, i);
                        let pat = &rest[..1];
                        self.mark(pat, &sty, active, false);
                        self.inline(inner, Sty { script: if c == '^' { 1 } else { -1 }, ..sty }, active, char_at(i + 1));
                        self.mark(pat, &sty, active, false);
                        i += j + 2;
                        plain = i;
                        continue;
                    }
                }
            }
            // Footnote reference [^id]
            if rest.starts_with("[^") {
                if let Some(j) = rest.find(']') {
                    let id = &rest[2..j];
                    if !id.is_empty() && !id.contains(char::is_whitespace) && !rest[j + 1..].starts_with(':') {
                        flush(self, plain, i);
                        self.mark("[^", &sty, active, false);
                        self.push(id, &Sty { script: 1, color: pal.accent, bold: false, ..sty });
                        self.mark("]", &sty, active, false);
                        i += j + 1;
                        plain = i;
                        continue;
                    }
                }
            }
            // Images ![alt](src "title") / ![alt][id] and links [text](url) / [text][id]
            let img = rest.starts_with("![");
            if img || c == '[' {
                let open = if img { 1 } else { 0 };
                if let Some(be) = bracket_end(&rest[open..]) {
                    let label_end = open + be; // just past ']'
                    let after = &rest[label_end..];
                    let tail = if after.starts_with('(') {
                        paren_end(after)
                    } else if after.starts_with('[') {
                        bracket_end(after)
                    } else if after.starts_with(" [") {
                        bracket_end(&after[1..]).map(|e| e + 1)
                    } else {
                        let label = rest[open + 1..label_end - 1].to_lowercase();
                        (self.refs.contains(&label) && !img).then_some(0)
                    };
                    if let Some(t) = tail {
                        let end = label_end + t;
                        flush(self, plain, i);
                        self.mark(&rest[..open + 1], &sty, active, false);
                        let ls = if img { Sty { color: pal.muted, italic: true, ..sty } } else { Sty { color: pal.accent, ..sty } };
                        self.inline(&rest[open + 1..label_end - 1], ls, active, char_at(i + open + 1));
                        self.mark(&rest[label_end - 1..end], &sty, active, false);
                        i += end;
                        plain = i;
                        continue;
                    }
                }
            }
            // :emoji:
            if c == ':' && !prev.is_some_and(|p| p.is_alphanumeric()) {
                if let Some(j) = rest[1..].find(':') {
                    if let Some(glyph) = emoji(&rest[1..1 + j]) {
                        flush(self, plain, i);
                        let code = &rest[..j + 2];
                        if active {
                            self.push(code, &sty);
                        } else {
                            let room = (sty.size * 1.25).round();
                            self.mark_room(code, &sty, false, room);
                            self.decos.push(Deco::Emoji { at: char_at(i), glyph, size: sty.size, dim: sty.dim });
                        }
                        i += j + 2;
                        plain = i;
                        continue;
                    }
                }
            }
            // Bare web addresses and e-mail.
            let starts_url = rest.starts_with("https://") || rest.starts_with("http://") || rest.starts_with("www.");
            if starts_url && !prev.is_some_and(|p| p.is_alphanumeric() || p == '(' || p == '<' || p == '/') {
                let len = rest.find(|ch: char| ch.is_whitespace() || ch == '<').unwrap_or(rest.len());
                let len = rest[..len].trim_end_matches(['.', ',', ';', ':', ')', '!', '?']).len();
                flush(self, plain, i);
                self.push(&rest[..len], &Sty { color: pal.accent, underline: true, ..sty });
                i += len;
                plain = i;
                continue;
            }
            if c == '@' && prev.is_some_and(|p| p.is_alphanumeric()) {
                let word_start = s[..i].rfind(|ch: char| ch.is_whitespace() || ch == '(' || ch == '<').map(|k| k + 1).unwrap_or(0);
                let word_end = i + rest.find(|ch: char| ch.is_whitespace() || ch == ')' || ch == '>').unwrap_or(rest.len());
                let word_end = word_start.max(i) + s[word_start.max(i)..word_end].trim_end_matches(['.', ',', ';', ':', '!', '?']).len();
                let word = &s[word_start..word_end];
                let domain = &s[i + 1..word_end];
                if word_start >= plain && domain.contains('.') && !domain.ends_with('.') && !word.contains(['*', '`', '[']) {
                    flush(self, plain, word_start);
                    self.push(word, &Sty { color: pal.accent, underline: true, ..sty });
                    i = word_end;
                    plain = i;
                    continue;
                }
            }
            i += c.len_utf8();
        }
        if plain < s.len() {
            self.push(&s[plain..], &sty);
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Normal,
    FenceOpen,
    FenceClose,
    Code,
    IndentCode,
    Setext(u8),
    SetextLine,
    /// A line of a ```mermaid block shown as its diagram.
    Diagram,
    /// A line of the YAML front matter at the top (its fences included).
    Front,
    /// A line of a $$ math block.
    Math,
}

/// The $$ math blocks: first and last line (indices) and the TeX between.
/// `$$` alone on a line opens one that a line ending in `$$` closes; a line
/// like `$$ x^2 $$` is a block by itself.
fn math_blocks(lines: &[Line<'_>], kind: &[Kind]) -> Vec<(usize, usize, String)> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        let t = lines[i].text.trim();
        if kind[i] != Kind::Normal || !t.starts_with("$$") {
            i += 1;
            continue;
        }
        if t.len() > 4 && t.ends_with("$$") {
            out.push((i, i, t[2..t.len() - 2].trim().to_string()));
            i += 1;
            continue;
        }
        let first = t[2..].trim();
        let close = (i + 1..lines.len()).take_while(|&j| kind[j] == Kind::Normal).find(|&j| lines[j].text.trim_end().ends_with("$$"));
        match close {
            Some(j) => {
                let mut body: Vec<&str> = Vec::new();
                if !first.is_empty() {
                    body.push(first);
                }
                for l in &lines[i + 1..j] {
                    body.push(l.text);
                }
                let last = lines[j].text.trim_end();
                let last = last[..last.len() - 2].trim();
                if !last.is_empty() {
                    body.push(last);
                }
                out.push((i, j, body.join("\n")));
                i = j + 1;
            }
            None => i += 1,
        }
    }
    out
}

/// The parts of a line outside `code` spans (byte offset and text).
fn outside_code(l: &str) -> Vec<(usize, &str)> {
    let mut out = Vec::new();
    let mut i = 0;
    let mut from = 0;
    let b = l.as_bytes();
    while i < b.len() {
        if b[i] == b'\\' {
            i += 2;
            continue;
        }
        if b[i] == b'`' {
            let ticks = l[i..].chars().take_while(|c| *c == '`').count();
            let pat = &l[i..i + ticks];
            if let Some(j) = l[i + ticks..].find(pat) {
                out.push((from, &l[from..i]));
                i += ticks + j + ticks;
                from = i;
                continue;
            }
            i += ticks;
            continue;
        }
        i += 1;
    }
    out.push((from, &l[from.min(l.len())..]));
    out
}

/// Every equation in the document, in order: its TeX and whether it's a $$ block.
pub fn math_items(text: &str) -> Vec<(String, bool)> {
    let lines = split_lines(text);
    let (kind, _) = classify_fences(&lines);
    let blocks = math_blocks(&lines, &kind);
    let mut out = Vec::new();
    let mut b = 0;
    for (i, l) in lines.iter().enumerate() {
        if let Some(&(b0, b1, ref tex)) = blocks.get(b) {
            if i == b0 {
                out.push((tex.clone(), true));
            }
            if (b0..=b1).contains(&i) {
                if i == b1 {
                    b += 1;
                }
                continue;
            }
        }
        if kind[i] != Kind::Normal || !l.text.contains('$') {
            continue;
        }
        for (_, part) in outside_code(l.text) {
            for (is_math, t) in crate::math::split_inline(part) {
                if is_math {
                    out.push((t, false));
                }
            }
        }
    }
    out
}

/// The document with each equation swapped for what `f` makes of it (TeX,
/// $$ block or not), outside code; for exports.
pub fn map_math(text: &str, f: &mut dyn FnMut(&str, bool) -> String) -> String {
    let lines = split_lines(text);
    let (kind, _) = classify_fences(&lines);
    let blocks = math_blocks(&lines, &kind);
    let mut out = String::with_capacity(text.len());
    let mut b = 0;
    for (i, l) in lines.iter().enumerate() {
        if let Some(&(b0, b1, ref tex)) = blocks.get(b) {
            if (b0..=b1).contains(&i) {
                if i == b0 {
                    out.push_str(&f(tex, true));
                }
                if i == b1 {
                    b += 1;
                    if l.nl {
                        out.push('\n');
                    }
                }
                continue;
            }
        }
        if kind[i] != Kind::Normal || !l.text.contains('$') {
            out.push_str(l.text);
        } else {
            // Code spans sit between the parts and are kept as they were.
            let parts = outside_code(l.text);
            let mut pos = 0;
            for (off, part) in parts {
                out.push_str(&l.text[pos..off]);
                // split_inline turns \$ into $; keep escapes as written outside math.
                let mut k = 0;
                while k < part.len() {
                    let rest = &part[k..];
                    let pb = rest.as_bytes();
                    if pb[0] == b'\\' {
                        let n = rest.chars().nth(1).map_or(1, |c| 1 + c.len_utf8());
                        out.push_str(&rest[..n.min(rest.len())]);
                        k += n.min(rest.len());
                        continue;
                    }
                    if pb[0] == b'$' && pb.get(1) != Some(&b'$') {
                        if let Some(end) = crate::math::closing_dollar(pb, 1) {
                            out.push_str(&f(&rest[1..end], false));
                            k += end + 1;
                            continue;
                        }
                    }
                    if pb[0] == b'$' {
                        let run = rest.bytes().take_while(|c| *c == b'$').count();
                        out.push_str(&rest[..run]);
                        k += run;
                        continue;
                    }
                    let c = rest.chars().next().unwrap();
                    out.push(c);
                    k += c.len_utf8();
                }
                pos = off + part.len();
            }
            out.push_str(&l.text[pos..]);
        }
        if l.nl {
            out.push('\n');
        }
    }
    out
}

/// The picture source when a line holds nothing but an image
/// (`![alt](src "title")`, possibly wrapped in a link).
pub fn image_only(l: &str) -> Option<String> {
    let t = l.trim();
    let t = if t.starts_with("[![") {
        let be = bracket_end(t)?;
        let after = &t[be..];
        if !(after.starts_with('(') && paren_end(after) == Some(after.len())) {
            return None;
        }
        &t[1..be - 1]
    } else {
        t
    };
    let rest = t.strip_prefix('!')?;
    let be = bracket_end(rest)?;
    let after = &rest[be..];
    if !after.starts_with('(') || paren_end(after) != Some(after.len()) {
        return None;
    }
    let inner = after[1..after.len() - 1].trim();
    let src = if let Some(s) = inner.strip_prefix('<') {
        s.split('>').next().unwrap_or("")
    } else {
        inner.split_whitespace().next().unwrap_or("")
    };
    (!src.is_empty()).then(|| src.to_string())
}

impl L<'_, '_> {
    /// Adds `extra` points of space after the last character laid out so far.
    fn pad_last(&mut self, extra: f32) {
        self.pending += extra;
    }

    /// Width of a table cell's text as it will look (marks hidden).
    fn cell_width(&mut self, cell: &str, sty: Sty) -> f32 {
        let saved_job = std::mem::take(&mut self.job);
        let saved_decos = self.decos.len();
        let saved_pending = std::mem::take(&mut self.pending);
        self.inline(cell.trim(), sty, false, 0);
        let job = std::mem::replace(&mut self.job, saved_job);
        self.decos.truncate(saved_decos);
        let mut w = std::mem::replace(&mut self.pending, saved_pending);
        for s in &job.sections {
            let t = &job.text[s.byte_range.start.0..s.byte_range.end.0];
            w += s.leading_space + (self.measure)(t, &s.format.font_id);
        }
        w
    }

    /// A table cell's text as its own layout job (marks hidden).
    fn cell_job(&mut self, cell: &str, sty: Sty, at: usize) -> LayoutJob {
        let saved_job = std::mem::take(&mut self.job);
        let saved_decos = self.decos.len();
        let saved_pending = std::mem::take(&mut self.pending);
        self.inline(cell, sty, false, at);
        let job = std::mem::replace(&mut self.job, saved_job);
        self.decos.truncate(saved_decos);
        self.pending = saved_pending;
        job
    }

    /// Height of a job wrapped at `width`, found by breaking it into lines
    /// the way the text engine does (at spaces, inside a word only when the
    /// word is longer than a line). It errs towards one line more, never less.
    fn job_height(&mut self, job: &LayoutJob, width: f32) -> f32 {
        let width = (width - 4.0).max(8.0);
        let mut lines = 1;
        let mut line_h: f32 = 0.0;
        let mut x = 0.0;
        // Width of the line up to just after its last space, and from there on.
        let mut since_space: Option<f32> = None;
        let mut buf = [0u8; 4];
        for s in &job.sections {
            let t = &job.text[s.byte_range.start.0..s.byte_range.end.0];
            let font = &s.format.font_id;
            line_h = line_h.max(s.format.line_height.unwrap_or(font.size * 1.3));
            let mut lead = s.leading_space;
            for c in t.chars() {
                let cw = lead + (self.measure)(c.encode_utf8(&mut buf), font);
                lead = 0.0;
                if c == '\n' {
                    lines += 1;
                    x = 0.0;
                    since_space = None;
                    continue;
                }
                if c == ' ' {
                    x += cw;
                    since_space = Some(0.0);
                    continue;
                }
                if x + cw > width && x > 0.0 {
                    lines += 1;
                    x = match since_space {
                        Some(w) if w + cw <= width => w,
                        _ => 0.0,
                    };
                    since_space = None;
                }
                x += cw;
                if let Some(w) = since_space.as_mut() {
                    *w += cw;
                }
            }
        }
        lines as f32 * line_h
    }

    /// Headings, rules, quotes, lists, footnotes, definitions and paragraphs.
    /// Returns the style the line's newline should use.
    fn block_line(&mut self, l: &str, start: usize, base: Sty, active: bool, next: Option<&str>, size: f32) -> Sty {
        let pal = self.pal;
        let nchars = l.chars().count();
        let chars = |s: &str| s.chars().count();

        if let Some(h) = heading_level(l) {
            let scale = [2.25, 1.75, 1.5, 1.25, 1.0, 1.0][h - 1];
            let hs = Sty {
                size: (size * scale).round(),
                bold: true,
                color: if h == 6 { pal.muted } else { pal.heading },
                line_h: (size * scale * 1.5).round(),
                ..base
            };
            let lead = l.len() - l.trim_start_matches(' ').len();
            let mlen = (lead + h + 1).min(l.len());
            let content = &l[mlen..];
            // Optional {#custom-id} and closing #'s are marks too.
            let mut body_end = content.trim_end().len();
            if content[..body_end].ends_with('}') {
                if let Some(k) = content[..body_end].rfind("{#") {
                    body_end = content[..k].trim_end().len();
                }
            }
            let without_hashes = content[..body_end].trim_end_matches('#');
            if without_hashes.len() < body_end && (without_hashes.is_empty() || without_hashes.ends_with(' ')) {
                body_end = without_hashes.trim_end().len();
            }
            self.mark(&l[..mlen], &hs, active, false);
            self.inline(&content[..body_end], hs, active, start + chars(&l[..mlen]));
            self.mark(&content[body_end..], &hs, active, false);
            if h <= 2 {
                self.decos.push(Deco::HeadRule { at: start + nchars, dim: base.dim });
            }
            return hs;
        }
        if is_hr(l) {
            let s = Sty { color: if active { pal.faint } else { Color32::TRANSPARENT }, ..base };
            self.push(l, &s);
            if !active {
                self.decos.push(Deco::Rule { at: start, dim: base.dim });
            }
            return base;
        }
        if let Some((q, depth)) = quote_marker(l) {
            let qs = Sty { color: pal.muted, ..base };
            self.mark(&l[..q], &qs, active, false);
            self.decos.push(Deco::Quote { start, end: start + nchars, depth, dim: base.dim });
            return self.block_line(&l[q..], start + chars(&l[..q]), qs, active, None, size);
        }
        if let Some(m) = list_marker(l) {
            self.push(&l[..m.indent], &base);
            let at = start + chars(&l[..m.indent]);
            let depth = l[..m.indent].replace('\t', "    ").len() / 2;
            let room = (size * 0.6).round();
            if let Some((checked, end)) = m.task {
                // "- " folds away; "[ ] " keeps room for the painted box.
                self.mark(&l[m.indent..m.marker_end], &base, active, false);
                self.mark_room(&l[m.marker_end..end], &base, active, (size * 1.45).round());
                if !active {
                    let bracket = at + chars(&l[m.indent..m.marker_end]);
                    self.decos.push(Deco::Check { at: bracket, bracket, checked, dim: base.dim });
                }
                let ts = if checked { Sty { color: pal.muted, ..base } } else { base };
                self.inline(&l[end..], ts, active, start + chars(&l[..end]));
            } else if m.ordered {
                let ns = Sty { color: if active { pal.faint } else { pal.muted }, ..base };
                self.push(&l[m.indent..m.marker_end], &ns);
                self.inline(&l[m.marker_end..], base, active, start + chars(&l[..m.marker_end]));
            } else {
                self.mark_room(&l[m.indent..m.marker_end], &base, active, room + 8.0);
                if !active {
                    self.decos.push(Deco::Bullet { at, depth, dim: base.dim });
                }
                self.inline(&l[m.marker_end..], base, active, start + chars(&l[..m.marker_end]));
            }
            return base;
        }
        // Footnote definition: [^id]: text
        if let Some(rest) = l.strip_prefix("[^") {
            if let Some(j) = rest.find("]:") {
                let id = &rest[..j];
                let small = Sty { size: (size * 0.9).round(), color: pal.muted, ..base };
                self.mark("[^", &small, active, false);
                self.push(id, &Sty { color: pal.accent, ..small });
                self.mark_room(&rest[j..j + 2], &small, active, 8.0);
                let text_start = 2 + j + 2;
                self.inline(&l[text_start..], small, active, start + chars(&l[..text_start]));
                return small;
            }
        }
        // Reference definition: [id]: https://… "Title"
        if ref_def(l).is_some() {
            let s = Sty { size: (size * 0.85).round(), color: if active { pal.muted } else { pal.faint }, ..base };
            self.push(l, &s);
            return s;
        }
        // Definition list: a term, then ": definition" lines.
        if let Some(rest) = l.strip_prefix(": ") {
            self.mark_room(": ", &base, active, 28.0);
            self.inline(rest, base, active, start + 2);
            return base;
        }
        if next.is_some_and(|n| n.starts_with(": ")) && !l.trim().is_empty() {
            self.inline(l, Sty { bold: true, ..base }, active, start);
            return base;
        }
        self.inline(l, base, active, start);
        base
    }
}

/// Lay out the document for the formatted (live) view.
/// What a table's first row works out for all its rows.
#[derive(Clone, Default)]
struct Table {
    /// Index of the table's last line.
    last: usize,
    /// Natural width of each column's widest cell.
    widths: Vec<f32>,
    aligns: Vec<u8>,
    /// Text width of each column when the table is too wide for the page.
    grid: Option<Vec<f32>>,
}

/// Column widths for a table whose cells don't fit on one line each, or None
/// when they do. Like a browser: every column first gets its widest word
/// (`words`), and the room left goes to the columns in proportion to how
/// much more their longest text (`widths`) would need.
fn fit_columns(widths: &[f32], words: &[f32], wrap: f32) -> Option<Vec<f32>> {
    let n = widths.len();
    if n == 0 {
        return None;
    }
    let pads = n as f32 * 2.0 * CELL_PAD;
    if widths.iter().sum::<f32>() + pads <= wrap - 4.0 {
        return None;
    }
    let room = (wrap - pads - 4.0).max(n as f32 * 24.0);
    // A very long word (a web address) may break rather than hog the row.
    let min: Vec<f32> = words.iter().zip(widths).map(|(w, mx)| (w + 6.0).min(mx + 6.0).min(room * 0.35).max(MIN_COL)).collect();
    let min_sum: f32 = min.iter().sum();
    if min_sum >= room {
        return Some(min.iter().map(|m| m * room / min_sum).collect());
    }
    let extra = room - min_sum;
    let want: Vec<f32> = widths.iter().zip(&min).map(|(mx, m)| (mx - m).max(0.0)).collect();
    let want_sum: f32 = want.iter().sum();
    Some(
        min.iter()
            .zip(&want)
            .map(|(m, w)| if want_sum > 0.0 { m + extra * w / want_sum } else { m + extra / n as f32 })
            .collect(),
    )
}

/// Which lines open, close or sit inside fenced code blocks, and each
/// block line's language.
fn classify_fences(lines: &[Line<'_>]) -> (Vec<Kind>, Vec<String>) {
    let n = lines.len();
    let mut kind = vec![Kind::Normal; n];
    let mut langs: Vec<String> = vec![String::new(); n];
    let mut fence: Option<(char, usize, String)> = None;
    for i in 0..n {
        let t = lines[i].text;
        if let Some((fc, cnt, lang)) = &fence {
            let tt = t.trim_start();
            let run = tt.chars().take_while(|c| c == fc).count();
            langs[i] = lang.clone();
            if t.len() - tt.len() < 4 && run >= *cnt && tt[run * fc.len_utf8()..].trim().is_empty() {
                kind[i] = Kind::FenceClose;
                fence = None;
            } else {
                kind[i] = Kind::Code;
            }
            continue;
        }
        if let Some((fc, cnt, lang)) = fence_open(t) {
            kind[i] = Kind::FenceOpen;
            langs[i] = lang.clone();
            fence = Some((fc, cnt, lang));
        }
    }
    (kind, langs)
}

/// The text of every ```mermaid block (without its fences), in the order
/// the formatted view numbers them.
pub fn mermaid_blocks(text: &str) -> Vec<String> {
    let lines = split_lines(text);
    let (kind, langs) = classify_fences(&lines);
    let mut out = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        if kind[i] == Kind::FenceOpen && crate::diagram::is_mermaid(&langs[i]) {
            let mut j = i + 1;
            let mut body: Vec<&str> = Vec::new();
            while j < lines.len() && kind[j] != Kind::FenceClose {
                body.push(lines[j].text);
                j += 1;
            }
            out.push(body.join("\n"));
            i = j + 1;
        } else {
            i += 1;
        }
    }
    out
}

/// Where each ```mermaid block sits, in chars: the start of its opening
/// line, the start of its first line of diagram text, and the end of its
/// last line (before the newline).
pub fn mermaid_ranges(text: &str) -> Vec<(usize, usize, usize)> {
    let lines = split_lines(text);
    let (kind, langs) = classify_fences(&lines);
    let n = lines.len();
    let mut out = Vec::new();
    let mut i = 0;
    while i < n {
        if kind[i] == Kind::FenceOpen && crate::diagram::is_mermaid(&langs[i]) {
            let mut j = i + 1;
            while j < n && kind[j] != Kind::FenceClose {
                j += 1;
            }
            let last = j.min(n - 1);
            let end = lines[last].start + lines[last].text.chars().count();
            let body = lines.get(i + 1).map_or(end, |l| l.start);
            out.push((lines[i].start, body, end));
            i = last + 1;
        } else {
            i += 1;
        }
    }
    out
}

pub fn layout(text: &str, o: &Opts, measure: &mut Measure<'_>) -> (LayoutJob, Vec<Deco>) {
    let pal = o.pal;
    let lines = split_lines(text);
    let body = Sty {
        size: o.size,
        bold: false,
        italic: false,
        strike: false,
        underline: false,
        mono: false,
        color: pal.text,
        bg: Color32::TRANSPARENT,
        line_h: (o.size * 1.65).round(),
        dim: false,
        script: 0,
    };
    let refs: HashSet<String> = lines.iter().filter_map(|l| ref_def(l.text)).collect();
    let mut lo = L { job: LayoutJob::default(), decos: Vec::new(), pal, measure, refs: &refs, pending: 0.0, math: &o.math };
    if lines.is_empty() {
        lo.job.append("", 0.0, tf(&body));
        return (lo.job, lo.decos);
    }
    let n = lines.len();
    let blank = |i: usize| lines[i].text.trim().is_empty();

    let cur_line = o.cursor.map(|c| lines.iter().rposition(|l| l.start <= c).unwrap_or(0));
    // The paragraph around the cursor, for focus mode.
    let (flo, fhi) = match (o.focus, cur_line) {
        (true, Some(cl)) => {
            let mut lo_ = cl;
            while lo_ > 0 && !blank(lo_ - 1) && !blank(cl) {
                lo_ -= 1;
            }
            let mut hi = cl;
            while hi + 1 < n && !blank(hi + 1) && !blank(cl) {
                hi += 1;
            }
            (lo_, hi)
        }
        _ => (0, usize::MAX),
    };

    // Sort lines into code fences, code, Setext headings and the rest.
    let (mut kind, langs) = classify_fences(&lines);
    for i in 0..n {
        if kind[i] != Kind::Normal || blank(i) {
            continue;
        }
        let t = lines[i].text;
        if t.starts_with("    ") || t.starts_with('\t') {
            let prev_code = i > 0 && kind[i - 1] == Kind::IndentCode;
            let after_blank = i == 0 || blank(i - 1);
            let mut in_list = false;
            let mut j = i;
            while j > 0 {
                j -= 1;
                if blank(j) {
                    continue;
                }
                let lt = lines[j].text;
                in_list = kind[j] == Kind::Normal && (list_marker(lt).is_some() || lt.starts_with([' ', '\t']));
                break;
            }
            if prev_code || (after_blank && !in_list) {
                kind[i] = Kind::IndentCode;
                continue;
            }
        }
        if i + 1 < n && kind[i + 1] == Kind::Normal {
            if let Some(level) = is_setext_underline(lines[i + 1].text) {
                let tt = t.trim_start();
                let paragraphish = heading_level(t).is_none()
                    && list_marker(t).is_none()
                    && quote_marker(t).is_none()
                    && !tt.starts_with('|')
                    && !tt.starts_with('<')
                    && !is_hr(t)
                    && t.len() - tt.len() < 4;
                if paragraphish {
                    kind[i] = Kind::Setext(level);
                    kind[i + 1] = Kind::SetextLine;
                }
            }
        }
    }

    // $$ math blocks.
    let mblocks = math_blocks(&lines, &kind);
    let mut math_of: Vec<Option<usize>> = vec![None; n];
    for (k, &(b0, b1, _)) in mblocks.iter().enumerate() {
        for i in b0..=b1 {
            kind[i] = Kind::Math;
            math_of[i] = Some(k);
        }
    }
    // YAML front matter at the very top: a grey box of monospace text.
    let texts: Vec<&str> = lines.iter().map(|l| l.text).collect();
    let front_end = front_matter_end(&texts);
    if let Some(end) = front_end {
        for k in kind.iter_mut().take(end + 1) {
            *k = Kind::Front;
        }
    }
    let mut code_line = 0usize;
    let gutter = if o.code_lines { (lo.measure)("000", &FontId::new((o.size * 0.875).round(), code_family())) + 14.0 } else { 0.0 };

    // Mermaid blocks show only their diagram (their text is edited in the
    // source or side-by-side view).
    let mut diagram_at: Vec<Option<usize>> = vec![None; n];
    {
        let mut block = 0;
        let mut i = 0;
        while i < n {
            if kind[i] == Kind::FenceOpen && crate::diagram::is_mermaid(&langs[i]) {
                let mut j = i + 1;
                while j < n && kind[j] != Kind::FenceClose {
                    j += 1;
                }
                let last = j.min(n - 1);
                for k in kind.iter_mut().take(last + 1).skip(i) {
                    *k = Kind::Diagram;
                }
                diagram_at[i] = Some(block);
                block += 1;
                i = last + 1;
            } else {
                i += 1;
            }
        }
    }

    let mut hl_state = highlight::State::default();
    let mut code_start: Option<usize> = None;
    let mut indent_start: Option<usize> = None;
    let mut table: Option<Table> = None;
    let mut body_row = 0usize;
    let cell_sty = |header: bool, dim: bool| Sty {
        bold: header,
        color: if header { pal.heading } else { pal.text },
        // Typora (github theme): cells 6px above and below, line height 1.6.
        line_h: (o.size * 1.6 + 2.0 * CELL_PAD_Y).round(),
        dim,
        ..body
    };

    for (i, line) in lines.iter().enumerate() {
        let l = line.text;
        let start = line.start;
        let active = cur_line == Some(i);
        let dim = !(flo <= i && i <= fhi);
        let base = Sty { dim, ..body };
        let code = Sty {
            mono: true,
            size: (o.size * 0.875).round(),
            color: pal.code_text,
            line_h: (o.size * 1.5).round(),
            ..base
        };
        let fence_sty = if active {
            Sty { color: pal.muted, ..code }
        } else {
            // Fence lines fold into a little padding at the box's edge.
            Sty { color: Color32::TRANSPARENT, size: 0.1, line_h: 10.0, ..code }
        };
        if kind[i] != Kind::IndentCode {
            if let Some(s0) = indent_start.take() {
                lo.decos.push(Deco::Code { start: s0, end: lines[i - 1].start });
            }
        }

        let mut nl_sty = base;
        match kind[i] {
            Kind::Math => {
                let (b0, b1, ref tex) = mblocks[math_of[i].unwrap_or(0)];
                let editing = cur_line.is_some_and(|c| b0 <= c && c <= b1);
                let view = o.math.get(&(tex.clone(), true)).cloned().unwrap_or_default();
                match (editing, view.size) {
                    (false, Some([w, h])) => {
                        // The equation, centred, with Typora's .8em above it (MathJax_Display).
                        let s = if i == b0 {
                            let (w2, h2) = if w > o.wrap { (o.wrap, h * o.wrap / w) } else { (w, h) };
                            let pad = (o.size * crate::math::DISPLAY_MARGIN_TOP).round();
                            lo.decos.push(Deco::Math { at: start, tex: tex.clone(), display: true, size: [w2, h2], depth: view.depth, pad, dim });
                            Sty { color: Color32::TRANSPARENT, size: 0.1, line_h: h2 + 2.0 * pad, ..base }
                        } else {
                            Sty { color: Color32::TRANSPARENT, size: 0.1, line_h: 1.0, ..base }
                        };
                        lo.push(l, &s);
                        nl_sty = s;
                    }
                    _ => {
                        // Being edited (or still being drawn): its TeX, in a code box.
                        if i == b0 {
                            lo.decos.push(Deco::Code { start, end: lines[b1].start });
                            let note = match (&view.msg, editing) {
                                (Some(m), _) => format!("Math: {m}"),
                                (None, true) => "Math".into(),
                                (None, false) => "Drawing…".into(),
                            };
                            lo.decos.push(Deco::CodeLang { at: start, lang: note });
                        }
                        lo.push(l, &code);
                        nl_sty = code;
                    }
                }
            }
            Kind::Front => {
                // Typora's github theme: `pre.md-meta-block { font-size: 85%;
                // line-height: 1.45; background: #f7f7f7; color: #777 }`.
                let meta = Sty { mono: true, size: (o.size * 0.85).round(), color: pal.muted, line_h: (o.size * 0.85 * 1.45).round(), ..base };
                let fence = i == 0 || Some(i) == front_end;
                if fence {
                    let fs = if active { Sty { color: pal.faint, ..meta } } else { Sty { color: Color32::TRANSPARENT, size: 0.1, line_h: 12.0, ..meta } };
                    lo.push(l, &fs);
                    nl_sty = fs;
                    if i == 0 {
                        code_start = Some(start);
                    } else {
                        lo.decos.push(Deco::Code { start: code_start.take().unwrap_or(0), end: start });
                    }
                } else {
                    lo.push(l, &meta);
                    nl_sty = meta;
                }
            }
            Kind::FenceOpen => {
                hl_state = highlight::State::default();
                code_line = 0;
                code_start = Some(start);
                if !langs[i].is_empty() {
                    lo.decos.push(Deco::CodeLang { at: start, lang: langs[i].clone() });
                }
                lo.push(l, &fence_sty);
                nl_sty = fence_sty;
            }
            Kind::FenceClose => {
                lo.decos.push(Deco::Code { start: code_start.take().unwrap_or(start), end: start });
                lo.push(l, &fence_sty);
                nl_sty = fence_sty;
            }
            Kind::Diagram => {
                let s = match diagram_at[i] {
                    Some(block) => {
                        let v = o.diagrams.get(block).cloned().unwrap_or_default();
                        let room = (o.wrap - 2.0 * DIAGRAM_PAD).max(40.0);
                        let size = match v.size {
                            Some([w, h]) if w > room => [room, h * room / w],
                            Some(sz) => sz,
                            None => {
                                // Room for the note, wrapped (about 7 points a letter).
                                let len = v.msg.as_deref().map_or(0, |m| m.chars().count()) as f32;
                                let rows = (len * 7.0 / (room - 24.0).max(40.0)).ceil().max(1.0);
                                [room, (rows * 18.0 + 30.0).max(56.0)]
                            }
                        };
                        // The block being edited: its code box ends here.
                        if let Some(s0) = code_start.take() {
                            lo.decos.push(Deco::Code { start: s0, end: start });
                        }
                        lo.decos.push(Deco::Diagram { at: start, block, size, msg: if v.size.is_some() { None } else { v.msg.clone() }, dim });
                        Sty { color: Color32::TRANSPARENT, size: 0.1, line_h: size[1] + 2.0 * DIAGRAM_PAD, ..base }
                    }
                    None => Sty { color: Color32::TRANSPARENT, size: 0.1, line_h: 1.0, ..base },
                };
                lo.push(l, &s);
                nl_sty = s;
            }
            Kind::Code => {
                if o.code_lines {
                    code_line += 1;
                    lo.decos.push(Deco::LineNo { at: start, n: code_line, size: code.size, dim });
                    lo.pad_last(gutter);
                }
                match highlight::spec(&langs[i]) {
                    Some(sp) => {
                        for (r, tok) in highlight::line(&sp, l, &mut hl_state) {
                            let s = Sty { color: pal.code(tok), italic: tok == Tok::Comment, ..code };
                            lo.push(&l[r], &s);
                        }
                    }
                    None => lo.push(l, &code),
                }
                nl_sty = code;
            }
            Kind::IndentCode => {
                indent_start.get_or_insert(start);
                // The 4-space (or tab) indent only marks the block; tuck it away.
                let ind = if l.starts_with('\t') { 1 } else { 4 };
                lo.mark(&l[..ind], &code, active, false);
                lo.push(&l[ind..], &code);
                nl_sty = code;
            }
            Kind::Setext(level) => {
                let scale = if level == 1 { 2.25 } else { 1.75 };
                let hs = Sty {
                    size: (o.size * scale).round(),
                    bold: true,
                    color: pal.heading,
                    line_h: (o.size * scale * 1.5).round(),
                    ..base
                };
                lo.inline(l, hs, active, start);
                nl_sty = hs;
            }
            Kind::SetextLine => {
                let s = if active {
                    Sty { color: pal.faint, ..base }
                } else {
                    Sty { color: Color32::TRANSPARENT, size: 0.1, line_h: 6.0, ..base }
                };
                lo.push(l, &s);
                if !active {
                    lo.decos.push(Deco::HeadRule { at: lines[i - 1].start + lines[i - 1].text.chars().count(), dim });
                }
                nl_sty = s;
            }
            Kind::Normal if l.trim_start().starts_with('|') => {
                // ---- table row: cells lined up in a drawn grid -------------
                if table.as_ref().is_none_or(|t| t.last < i) {
                    let mut last = i;
                    while last + 1 < n && kind[last + 1] == Kind::Normal && lines[last + 1].text.trim_start().starts_with('|') {
                        last += 1;
                    }
                    let aligns = (i..=last).find(|&j| is_table_sep(lines[j].text)).map(|j| alignments(lines[j].text)).unwrap_or_default();
                    let mut widths: Vec<f32> = Vec::new();
                    // Widest single word per column: narrower than that, words break.
                    let mut words: Vec<f32> = Vec::new();
                    for j in i..=last {
                        let lt = lines[j].text;
                        if is_table_sep(lt) {
                            continue;
                        }
                        let header = lines.get(j + 1).is_some_and(|nx| is_table_sep(nx.text));
                        let font = tf(&cell_sty(header, false)).font_id;
                        let p = pipe_positions(lt);
                        for (k, w) in p.windows(2).enumerate() {
                            let cell = &lt[w[0] + 1..w[1]];
                            let cw = lo.cell_width(cell, cell_sty(header, false));
                            if widths.len() <= k {
                                widths.push(0.0);
                                words.push(0.0);
                            }
                            widths[k] = widths[k].max(cw);
                            for word in cell.split_whitespace() {
                                words[k] = words[k].max((lo.measure)(word, &font));
                            }
                        }
                    }
                    let grid = fit_columns(&widths, &words, o.wrap);
                    if grid.is_none() {
                        // Like Typora's `table { width: 100% }`: a table that fits
                        // still spans the page, its columns sharing the room left
                        // in proportion to their width (a little is kept spare so
                        // the row never wraps).
                        let n = widths.len() as f32;
                        let used: f32 = widths.iter().map(|w| w.max(MIN_COL)).sum::<f32>() + n * 2.0 * CELL_PAD;
                        let room = o.wrap - 8.0 - (n + 1.0) * 6.0 - used;
                        let total: f32 = widths.iter().map(|w| w.max(MIN_COL)).sum();
                        for w in widths.iter_mut() {
                            *w = w.max(MIN_COL);
                            if room > 0.0 && total > 0.0 {
                                *w += room * *w / total;
                            }
                        }
                    }
                    body_row = 0;
                    table = Some(Table { last, widths, aligns, grid });
                }
                let Table { widths, aligns, grid, .. } = table.clone().unwrap_or_default();
                let header = lines.get(i + 1).is_some_and(|nx| is_table_sep(nx.text));
                let ts = cell_sty(header, dim);
                let pipes = pipe_positions(l);
                let stripe = !header && !is_table_sep(l) && {
                    body_row += 1;
                    body_row % 2 == 0
                };
                if is_table_sep(l) {
                    let s = if active {
                        Sty { color: pal.faint, line_h: (o.size * 1.5).round(), ..base }
                    } else {
                        Sty { color: Color32::TRANSPARENT, size: 0.1, line_h: 1.0, ..base }
                    };
                    lo.push(l, &s);
                    nl_sty = s;
                } else if let (Some(fit), false) = (&grid, active) {
                    // ---- a too-wide table: each cell wraps in its column -----
                    let mut cols = vec![0.0];
                    for w in fit {
                        cols.push(cols.last().copied().unwrap_or(0.0) + w + 2.0 * CELL_PAD);
                    }
                    let pad_y = CELL_PAD_Y;
                    let text_sty = Sty { line_h: (o.size * 1.6).round(), ..ts };
                    let mut cells = Vec::new();
                    let mut tallest: f32 = text_sty.line_h;
                    for (k, w) in pipes.windows(2).enumerate().take(fit.len()) {
                        let seg = &l[w[0] + 1..w[1]];
                        let content = seg.trim();
                        if content.is_empty() {
                            continue;
                        }
                        let lead = seg.len() - seg.trim_start().len();
                        let src = start + l[..w[0] + 1 + lead].chars().count();
                        let mut job = lo.cell_job(content, text_sty, src);
                        tallest = tallest.max(lo.job_height(&job, fit[k]));
                        job.wrap.max_width = fit[k];
                        let x0 = cols[k] + CELL_PAD;
                        let x = match aligns.get(k).copied().unwrap_or(0) {
                            1 => {
                                job.halign = Align::Center;
                                x0 + fit[k] / 2.0
                            }
                            2 => {
                                job.halign = Align::RIGHT;
                                x0 + fit[k]
                            }
                            _ => x0,
                        };
                        cells.push(GridCell { job, x, y: pad_y, x0: cols[k], x1: cols[k + 1], src });
                    }
                    let height = tallest + 2.0 * pad_y;
                    let hid = Sty { color: Color32::TRANSPARENT, size: 0.1, line_h: height, ..ts };
                    lo.push(l, &hid);
                    lo.decos.push(Deco::TableGrid { at: start, height, cols, cells, header, stripe, dim });
                    nl_sty = hid;
                } else {
                    // When the table is too wide, the row being edited flows as
                    // text (with its pipes showing) instead of being padded.
                    let flowing = grid.is_some();
                    let ts = if flowing { Sty { line_h: (o.size * 1.65).round(), ..ts } } else { ts };
                    let pipe_sty = Sty { bold: false, color: if active { pal.faint } else { Color32::TRANSPARENT }, ..ts };
                    let ws_sty = Sty { color: Color32::TRANSPARENT, size: 0.1, ..ts };
                    let mut pos = 0;
                    for (pi, &p) in pipes.iter().enumerate() {
                        if pi > 0 {
                            // The cell between the previous pipe and this one.
                            let k = pi - 1;
                            let seg = &l[pos..p];
                            let content = seg.trim();
                            let lead = &seg[..seg.len() - seg.trim_start().len()];
                            let trail = &seg[lead.len() + content.len()..];
                            let cw = if flowing { 0.0 } else { lo.cell_width(content, ts) };
                            let extra = if flowing { 0.0 } else { (widths.get(k).copied().unwrap_or(cw) - cw).max(0.0) };
                            let (left, right) = match aligns.get(k).copied().unwrap_or(0) {
                                1 => (extra / 2.0, extra / 2.0),
                                2 => (extra, 0.0),
                                _ => (0.0, extra),
                            };
                            lo.pad_last(left);
                            lo.push(lead, &ws_sty);
                            lo.inline(content, ts, active, start + l[..pos + lead.len()].chars().count());
                            lo.push(trail, &ws_sty);
                            lo.pad_last(right + CELL_PAD);
                        } else {
                            lo.push(&l[..p], &base);
                        }
                        lo.push("|", &pipe_sty);
                        if pi + 1 < pipes.len() {
                            lo.pad_last(CELL_PAD);
                        }
                        pos = p + 1;
                    }
                    lo.push(&l[pos..], &ts);
                    let end = start + l.chars().count();
                    if let Some(fit) = &grid {
                        let width = fit.iter().map(|w| w + 2.0 * CELL_PAD).sum();
                        lo.decos.push(Deco::TableEdit { start, end, width, dim });
                    } else {
                        let pipe_chars = pipes.iter().map(|&p| start + l[..p].chars().count()).collect();
                        lo.decos.push(Deco::TableRow { start, end, pipes: pipe_chars, header, stripe, dim });
                    }
                    nl_sty = ts;
                }
            }
            Kind::Normal if is_toc(l) && !active => {
                // [toc]: the headings, listed in the space of this line.
                let entries = crate::edit::headings(text);
                let ts = (o.size * TOC_SCALE).round();
                let row = (ts * 1.6).round();
                let height = TOC_MARGIN + row * entries.len().max(1) as f32 + TOC_MARGIN;
                let s = Sty { color: Color32::TRANSPARENT, size: 0.1, line_h: height, ..base };
                lo.push(l, &s);
                lo.decos.push(Deco::Toc { at: start, entries, top: TOC_MARGIN, row, size: ts, dim });
                nl_sty = s;
            }
            Kind::Normal => {
                let picture = if active { None } else { image_only(l).and_then(|src| o.images.get(&src).map(|sz| (src, *sz))) };
                if let Some((src, [w, h])) = picture {
                    // A picture on its own line: the line grows to the picture's height.
                    let dw = w.min(o.wrap.max(50.0));
                    let dh = h * dw / w.max(1.0);
                    let s = Sty { color: Color32::TRANSPARENT, size: 0.1, line_h: dh + 12.0, ..base };
                    lo.push(l, &s);
                    lo.decos.push(Deco::Image { at: start, src, size: [dw, dh] });
                } else {
                    let next = lines.get(i + 1).map(|nx| nx.text);
                    nl_sty = lo.block_line(l, start, base, active, next, o.size);
                }
            }
        }

        if l.trim().is_empty() && !active && kind[i] == Kind::Normal {
            // Blank lines between paragraphs give a smaller gap.
            nl_sty = Sty { line_h: (o.size * 0.75).round(), ..nl_sty };
        }
        if line.nl {
            lo.push("\n", &Sty { color: Color32::TRANSPARENT, ..nl_sty });
        } else if l.is_empty() {
            lo.job.append("", 0.0, tf(&nl_sty));
        }
    }
    if let Some(s0) = code_start {
        lo.decos.push(Deco::Code { start: s0, end: lines[n - 1].start });
    }
    if let Some(s0) = indent_start {
        lo.decos.push(Deco::Code { start: s0, end: lines[n - 1].start });
    }
    (lo.job, lo.decos)
}

/// The web address of the link (or bare URL) under char `at`, for Cmd-click.
pub fn link_at(text: &str, at: usize) -> Option<String> {
    let bi = text.char_indices().nth(at).map(|(b, _)| b).unwrap_or(text.len());
    let ls = text[..bi].rfind('\n').map(|k| k + 1).unwrap_or(0);
    let le = text[bi..].find('\n').map(|k| bi + k).unwrap_or(text.len());
    let line = &text[ls..le];
    let pos = bi - ls;
    // [text](url) or ![alt](src)
    let mut from = 0;
    while let Some(k) = line[from..].find('[') {
        let s = from + k;
        if let Some(be) = bracket_end(&line[s..]) {
            let after = &line[s + be..];
            if after.starts_with('(') {
                if let Some(pe) = paren_end(after) {
                    let end = s + be + pe;
                    if pos >= s && pos <= end {
                        let inner = after[1..pe - 1].trim();
                        let url = inner.trim_start_matches('<').split(['>', ' ']).next().unwrap_or("");
                        return (!url.is_empty()).then(|| url.to_string());
                    }
                }
            }
        }
        from = s + 1;
    }
    // Bare or <angle> URLs.
    for (k, _) in line.match_indices("http") {
        let end = line[k..].find(|c: char| c.is_whitespace() || c == '>' || c == ')').map(|e| k + e).unwrap_or(line.len());
        if pos >= k && pos <= end {
            return Some(line[k..end].trim_end_matches(['.', ',']).to_string());
        }
    }
    None
}

/// Lay out the document for the plain-text (source) view: monospace with
/// gentle colours, every character visible, code blocks highlighted.
pub fn source_layout(text: &str, size: f32, pal: &Palette) -> LayoutJob {
    let mut job = LayoutJob::default();
    let fmt = |color: Color32| TextFormat {
        font_id: FontId::new(size, source_family()),
        color,
        line_height: Some((size * 1.55).round()),
        ..Default::default()
    };
    let mut fence: Option<(char, usize, String)> = None;
    let mut st = highlight::State::default();
    for raw in text.split_inclusive('\n') {
        let l = raw.trim_end_matches('\n');
        let nl = &raw[l.len()..];
        if let Some((fc, cnt, lang)) = &fence {
            let tt = l.trim_start();
            let run = tt.chars().take_while(|c| c == fc).count();
            if run >= *cnt && tt[run * fc.len_utf8()..].trim().is_empty() {
                job.append(raw, 0.0, fmt(pal.faint));
                fence = None;
                continue;
            }
            match highlight::spec(lang) {
                Some(sp) => {
                    for (r, tok) in highlight::line(&sp, l, &mut st) {
                        job.append(&l[r], 0.0, fmt(pal.code(tok)));
                    }
                    job.append(nl, 0.0, fmt(pal.code_text));
                }
                None => job.append(raw, 0.0, fmt(pal.code_text)),
            }
            continue;
        }
        if let Some(f) = fence_open(l) {
            job.append(raw, 0.0, fmt(pal.faint));
            st = highlight::State::default();
            fence = Some(f);
            continue;
        }
        let t = l.trim_start();
        if heading_level(l).is_some() {
            job.append(raw, 0.0, fmt(pal.accent));
        } else if t.starts_with('>') {
            job.append(raw, 0.0, fmt(pal.muted));
        } else if is_hr(l) || ref_def(l).is_some() {
            job.append(raw, 0.0, fmt(pal.faint));
        } else if let Some(m) = list_marker(l) {
            let end = m.task.map(|t| t.1).unwrap_or(m.marker_end);
            job.append(&raw[..end], 0.0, fmt(pal.accent));
            job.append(&raw[end..], 0.0, fmt(pal.text));
        } else {
            // Colour `code` spans and syntax marks.
            let mut run_start = 0;
            let mut in_tick = false;
            for (bi, ch) in raw.char_indices() {
                if ch == '`' {
                    job.append(&raw[run_start..bi], 0.0, fmt(if in_tick { pal.code_text } else { pal.text }));
                    job.append("`", 0.0, fmt(pal.faint));
                    run_start = bi + 1;
                    in_tick = !in_tick;
                } else if !in_tick && matches!(ch, '*' | '_' | '~' | '[' | ']' | '(' | ')' | '!' | '|' | '=' | '^' | '<' | '>') {
                    job.append(&raw[run_start..bi], 0.0, fmt(pal.text));
                    job.append(&raw[bi..bi + 1], 0.0, fmt(pal.faint));
                    run_start = bi + 1;
                }
            }
            job.append(&raw[run_start..], 0.0, fmt(if in_tick { pal.code_text } else { pal.text }));
        }
    }
    if text.is_empty() || text.ends_with('\n') {
        job.append("", 0.0, fmt(pal.text));
    }
    job
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pal() -> Palette {
        let c = Color32::GRAY;
        Palette {
            bg: c,
            sidebar: c,
            text: c,
            heading: c,
            muted: c,
            faint: c,
            accent: c,
            code_bg: c,
            code_text: c,
            border: c,
            selection: c,
            selected: c,
            line: c,
            dark: false,
            syntax: None,
        }
    }

    fn opts(cursor: Option<usize>, focus: bool) -> Opts {
        let mut images = HashMap::new();
        images.insert("pic.png".to_string(), [200.0, 100.0]);
        Opts {
            cursor,
            focus,
            size: 16.0,
            pal: pal(),
            wrap: 600.0,
            images: Arc::new(images),
            diagrams: Arc::new(vec![DiagramView { size: Some([300.0, 200.0]), msg: None }]),
            code_lines: false,
            math: Default::default(),
        }
    }

    const SAMPLE: &str = "Heading One\n===========\n\nHeading Two\n---\n\n# Title {#custom-id}\n## Closed ##\n\n\
Some **bold**, *italic*, ***both***, __b__, _i_, ___bi___, ~~gone~~, ==marked==, H~2~O, X^2^, `code`, ``a ` b``.\n\
Line break here  \nand a backslash\\\nbreak.\n\n> quote with **bold**\n>\n>> nested\n> - list in quote\n> #### heading in quote\n\n\
1. one\n2. two\n    - nested\n- [ ] task\n- [x] done\n\nPara.\n\n    indented code\n    more\n\n```python\ndef f():\n    return 'x'  # c\n```\n\n\
~~~\nplain fence\n~~~\n\n---\n***\n___\n\n[link](https://example.com \"Title\") and <https://auto.link> and <me@example.com>\n\
[ref link][1] and [another] [id]\n\n[1]: https://example.com\n[id]: <https://x.y> 'T'\n\n![alt](pic.png \"t\")\n\n[![alt](pic.png)](https://x.y)\n\n\
\\*escaped\\* and <b>html</b> <br> <!-- comment --> <kbd>Ctrl</kbd>\n\n| Left | Center | Right |\n|:---|:---:|---:|\n| a | **b** | `c` |\n\n\
Footnote[^1] here.\n\n[^1]: The note.\n\nTerm\n: Definition\n\n:joy: :tada: :not_an_emoji: www.example.com a@b.co ünï 中文 😀";

    #[test]
    fn layout_keeps_every_character() {
        let docs = ["", "\n", "x", SAMPLE, "```\nunclosed", "| a |\n", "- \n", "#\n", "[^x]:", "``", "<b>", "![](", "~~a"];
        for d in docs {
            for cursor in [None, Some(0), Some(3), Some(d.chars().count() / 2)] {
                for focus in [false, true] {
                    let o = opts(cursor, focus);
                    let (job, _) = layout(d, &o, &mut |s: &str, _: &FontId| s.len() as f32 * 8.0);
                    assert_eq!(job.text, d, "live layout changed text");
                    let mut at = 0;
                    for s in &job.sections {
                        assert_eq!(s.byte_range.start.0, at, "sections must be contiguous");
                        at = s.byte_range.end.0;
                    }
                    assert_eq!(at, d.len());
                }
            }
            let job = source_layout(d, 14.0, &pal());
            assert_eq!(job.text, d, "source layout changed text");
        }
    }

    #[test]
    fn recognises_blocks() {
        let o = opts(None, false);
        let (_, decos) = layout(SAMPLE, &o, &mut |s: &str, _: &FontId| s.len() as f32 * 8.0);
        let has = |f: &dyn Fn(&Deco) -> bool| decos.iter().any(f);
        assert!(has(&|d| matches!(d, Deco::CodeLang { lang, .. } if lang == "python")));
        assert!(has(&|d| matches!(d, Deco::Quote { depth: 2, .. })));
        assert!(has(&|d| matches!(d, Deco::Image { .. })));
        assert!(has(&|d| matches!(d, Deco::Emoji { .. })));
        assert!(has(&|d| matches!(d, Deco::TableRow { header: true, .. })));
        assert!(has(&|d| matches!(d, Deco::Check { checked: true, .. })));
        assert!(decos.iter().filter(|d| matches!(d, Deco::Code { .. })).count() >= 3, "fenced ×2 and indented");
        assert!(decos.iter().filter(|d| matches!(d, Deco::HeadRule { .. })).count() >= 3, "setext and h1");
    }

    #[test]
    fn fence_lines_are_hidden_when_not_editing_them() {
        let doc = "```rust\nfn x() {}\n```\n";
        let (job, _) = layout(doc, &opts(None, false), &mut |s: &str, _: &FontId| s.len() as f32 * 8.0);
        for s in &job.sections {
            let t = &job.text[s.byte_range.start.0..s.byte_range.end.0];
            if t.contains("```") {
                assert_eq!(s.format.color, Color32::TRANSPARENT, "fence {t:?} should be hidden");
            }
        }
        // With the cursor on the opening fence it is shown so the language can be edited.
        let (job, _) = layout(doc, &opts(Some(1), false), &mut |s: &str, _: &FontId| s.len() as f32 * 8.0);
        let first = &job.sections[0];
        assert_ne!(first.format.color, Color32::TRANSPARENT);
    }

    #[test]
    fn finds_pictures_and_links() {
        assert_eq!(image_only("![a](pic.png \"t\")").as_deref(), Some("pic.png"));
        assert_eq!(image_only("[![a](x.jpg)](https://y)").as_deref(), Some("x.jpg"));
        assert_eq!(image_only("text ![a](x.jpg)"), None);
        assert_eq!(link_at("see [here](https://a.b) ok", 6).as_deref(), Some("https://a.b"));
        assert_eq!(link_at("go https://c.d now", 5).as_deref(), Some("https://c.d"));
    }

    #[test]
    fn mermaid_blocks_show_only_their_diagram() {
        let doc = "Intro\n\n```mermaid\nflowchart LR\n  A --> B\n```\nAfter\n";
        assert_eq!(mermaid_ranges(doc), vec![(7, 18, 44)]);
        // Even with the cursor inside, the text stays hidden: one diagram, no code box.
        for cursor in [None, Some(20)] {
            let (job, decos) = layout(doc, &opts(cursor, false), &mut |s: &str, _: &FontId| s.len() as f32 * 8.0);
            assert_eq!(job.text, doc);
            assert_eq!(decos.iter().filter(|d| matches!(d, Deco::Diagram { .. })).count(), 1);
            assert!(!decos.iter().any(|d| matches!(d, Deco::Code { .. })));
        }
    }

    #[test]
    fn wide_tables_wrap_inside_their_columns() {
        let long = "a long sentence that will never fit on one line of the page at all";
        let doc = format!("| A | B | C |\n| --- | :---: | ---: |\n| 1 | {long} | {long} |\n| 2 | x | y |\n\n| a | b |\n|---|---|\n| 1 | 2 |\n");
        let row3 = doc.lines().take(2).map(|l| l.chars().count() + 1).sum::<usize>();
        for cursor in [None, Some(row3 + 3)] {
            let (job, decos) = layout(&doc, &opts(cursor, false), &mut |s: &str, _: &FontId| s.chars().count() as f32 * 8.0);
            assert_eq!(job.text, doc, "every character kept");
            let grids: Vec<_> = decos.iter().filter_map(|d| if let Deco::TableGrid { height, cols, cells, .. } = d { Some((*height, cols, cells)) } else { None }).collect();
            let edits = decos.iter().filter(|d| matches!(d, Deco::TableEdit { .. })).count();
            // The short table still uses the one-line grid.
            assert_eq!(decos.iter().filter(|d| matches!(d, Deco::TableRow { .. })).count(), 2);
            if cursor.is_none() {
                assert_eq!((grids.len(), edits), (3, 0));
            } else {
                assert_eq!((grids.len(), edits), (2, 1), "the row being edited flows as text");
            }
            for (height, cols, cells) in grids {
                assert!(*cols.last().unwrap() <= 600.0, "fits the page");
                assert!(height >= 24.0);
                for c in cells {
                    // Each cell points at its text in the document.
                    let src: String = doc.chars().skip(c.src).take(c.job.text.chars().count()).collect();
                    assert_eq!(src, c.job.text);
                }
            }
        }
        let fit = fit_columns(&[30.0, 900.0, 300.0], &[30.0, 80.0, 60.0], 600.0).unwrap();
        assert!((fit.iter().sum::<f32>() + 6.0 * CELL_PAD - 596.0).abs() < 0.5);
        assert!(fit[0] >= 30.0 && fit[1] > fit[2]);
        assert!(fit_columns(&[30.0, 40.0], &[30.0, 40.0], 600.0).is_none());
    }
}
