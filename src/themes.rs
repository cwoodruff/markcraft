//! Editor themes: the colours and fonts of the formatted view and of the
//! source view, chosen separately (Themes ▸ Formatted View / Source View).
//!
//! Built in: "Match App Theme" (the app's Light, Paper or Dark), themes after
//! Typora's own (GitHub, Newsprint, Night, Pixyll, Whitey) and well-known code
//! themes (Solarized Light and Dark, Dracula, Monokai). Anyone can add more:
//! a `.json` file in MarkCraft's Themes folder (Themes ▸ Open Themes Folder…)
//! names a theme to start from and changes what it wants (see EXAMPLE).

use crate::live::Palette;
use eframe::egui::Color32;
use std::path::{Path, PathBuf};

/// One editor theme.
#[derive(Clone, Debug)]
pub struct EditorTheme {
    pub name: String,
    pub pal: Palette,
    /// Text fonts to try, best first (family names, e.g. "Georgia"); empty: the app's.
    pub font: Vec<String>,
    /// Code fonts to try, best first; empty: the app's.
    pub mono: Vec<String>,
    /// The file a custom theme came from.
    pub file: Option<PathBuf>,
}

fn hex(s: &str) -> Color32 {
    Color32::from_hex(s).unwrap_or(Color32::RED)
}

/// Syntax colours in highlight::Tok order: plain, keyword, type, string,
/// number, comment, tag, attribute, meta, added, removed.
fn syn(c: [&str; 11]) -> Option<[Color32; 11]> {
    Some(c.map(hex))
}

#[allow(clippy::too_many_arguments)]
fn pal(bg: &str, side: &str, text: &str, heading: &str, muted: &str, faint: &str, accent: &str, code_bg: &str, code_text: &str, border: &str, selection: &str, line: &str, dark: bool) -> Palette {
    let b = hex(bg);
    let t = hex(text);
    // The hover / selected-row tint: a little of the text colour on the background.
    let mix = |a: Color32, b: Color32, k: f32| {
        let m = |x: u8, y: u8| (x as f32 * (1.0 - k) + y as f32 * k).round() as u8;
        Color32::from_rgb(m(a.r(), b.r()), m(a.g(), b.g()), m(a.b(), b.b()))
    };
    Palette {
        bg: b,
        sidebar: hex(side),
        text: t,
        heading: hex(heading),
        muted: hex(muted),
        faint: hex(faint),
        accent: hex(accent),
        code_bg: hex(code_bg),
        code_text: hex(code_text),
        border: hex(border),
        selection: hex(selection),
        selected: mix(b, t, 0.08),
        line: hex(line),
        dark,
        syntax: None,
    }
}

fn theme(name: &str, pal: Palette, font: &[&str], mono: &[&str]) -> EditorTheme {
    EditorTheme { name: name.into(), pal, font: font.iter().map(|s| s.to_string()).collect(), mono: mono.iter().map(|s| s.to_string()).collect(), file: None }
}

/// The built-in themes (after "Match App Theme", which isn't one of these).
/// Typora's are from its theme files as published (github.css, newsprint.css,
/// night.css, pixyll.css, whitey.css): their background, text, heading, link,
/// code and quote colours and their fonts, using fonts this computer has.
pub fn builtins() -> Vec<EditorTheme> {
    let mono = ["Menlo", "SF Mono", "Consolas", "DejaVu Sans Mono", "Liberation Mono", "Courier New"];
    let one_light = syn(["#383a42", "#a626a4", "#c18401", "#50a14f", "#986801", "#a0a1a7", "#e45649", "#4078f2", "#0184bc", "#22863a", "#b31d28"]);
    let mut v = vec![
        // github.css: "Open Sans" / Helvetica Neue, #333 on white, links #4183C4, code #f8f8f8.
        theme(
            "GitHub",
            Palette { syntax: one_light, ..pal("#ffffff", "#fafafa", "#333333", "#333333", "#777777", "#b5b5b5", "#4183c4", "#f8f8f8", "#333333", "#e7eaed", "#b5d6fc", "#dfe2e5", false) },
            &["Open Sans", "Helvetica Neue", "Helvetica", "Arial", "Liberation Sans", "DejaVu Sans"],
            &mono,
        ),
        // newsprint.css: "PT Serif" / Times, #1f0909 on #f3f2ee, links #065588.
        theme(
            "Newsprint",
            Palette { syntax: one_light, ..pal("#f3f2ee", "#ebe9e3", "#1f0909", "#1f0909", "#6a5f55", "#aaa49a", "#065588", "#dadada", "#1f0909", "#d7d3c9", "#d4cfc0", "#c4c0b6", false) },
            &["PT Serif", "Georgia", "Times New Roman", "Times", "Liberation Serif", "DejaVu Serif"],
            &["PT Mono", "Menlo", "Consolas", "Courier New", "DejaVu Sans Mono"],
        ),
        // night.css: --bg-color #363B40, --text-color #b8bfc6, headings #dedede, links #e0e0e0.
        theme(
            "Night",
            Palette {
                syntax: syn(["#b8bfc6", "#c792ea", "#ffcb6b", "#c3e88d", "#f78c6c", "#7a8691", "#f07178", "#ffcb6b", "#89ddff", "#a5d6a7", "#ef9a9a"]),
                ..pal("#363b40", "#2e3033", "#b8bfc6", "#dedede", "#9da2a6", "#6c7177", "#e0e0e0", "#333333", "#b8bfc6", "#474d54", "#4a89dc", "#5a6066", true)
            },
            &["Helvetica Neue", "Helvetica", "Arial", "Liberation Sans", "DejaVu Sans"],
            &mono,
        ),
        // pixyll.css: Merriweather (serif) text, #333 on white, links #463f5c.
        theme(
            "Pixyll",
            Palette { syntax: one_light, ..pal("#ffffff", "#fafafa", "#333333", "#222222", "#7a7a7a", "#b5b5b5", "#463f5c", "#f9f9f9", "#333333", "#e5e5e5", "#cce2ff", "#dddddd", false) },
            &["Merriweather", "Georgia", "Times New Roman", "Liberation Serif", "DejaVu Serif"],
            &mono,
        ),
        // whitey.css: Vollkorn / Palatino, #333 on white.
        theme(
            "Whitey",
            Palette { syntax: one_light, ..pal("#ffffff", "#fafafa", "#333333", "#111111", "#777777", "#b5b5b5", "#0d6efd", "#f5f5f5", "#333333", "#e8e8e8", "#c2dbff", "#dddddd", false) },
            &["Vollkorn", "Palatino", "Palatino Linotype", "Book Antiqua", "Georgia", "Liberation Serif", "DejaVu Serif"],
            &mono,
        ),
        // Solarized (Ethan Schoonover's published palette).
        theme(
            "Solarized Light",
            Palette {
                syntax: syn(["#657b83", "#859900", "#b58900", "#2aa198", "#d33682", "#93a1a1", "#268bd2", "#b58900", "#cb4b16", "#859900", "#dc322f"]),
                ..pal("#fdf6e3", "#eee8d5", "#657b83", "#586e75", "#839496", "#93a1a1", "#268bd2", "#eee8d5", "#586e75", "#e4ddc8", "#d9d2bf", "#d6cfba", false)
            },
            &[],
            &mono,
        ),
        theme(
            "Solarized Dark",
            Palette {
                syntax: syn(["#839496", "#859900", "#b58900", "#2aa198", "#d33682", "#586e75", "#268bd2", "#b58900", "#cb4b16", "#859900", "#dc322f"]),
                ..pal("#002b36", "#00222b", "#839496", "#93a1a1", "#657b83", "#4d6670", "#268bd2", "#073642", "#93a1a1", "#0b3c48", "#204e5a", "#1d4a55", true)
            },
            &[],
            &mono,
        ),
        // Dracula (draculatheme.com's palette).
        theme(
            "Dracula",
            Palette {
                syntax: syn(["#f8f8f2", "#ff79c6", "#8be9fd", "#f1fa8c", "#bd93f9", "#6272a4", "#ff79c6", "#50fa7b", "#ffb86c", "#50fa7b", "#ff5555"]),
                ..pal("#282a36", "#21222c", "#f8f8f2", "#bd93f9", "#a4a8bf", "#6272a4", "#8be9fd", "#343746", "#f8f8f2", "#3a3c4e", "#44475a", "#44475a", true)
            },
            &[],
            &mono,
        ),
        // Monokai (Wimer Hazenberg's palette).
        theme(
            "Monokai",
            Palette {
                syntax: syn(["#f8f8f2", "#f92672", "#66d9ef", "#e6db74", "#ae81ff", "#75715e", "#f92672", "#a6e22e", "#fd971f", "#a6e22e", "#f92672"]),
                ..pal("#272822", "#1f201b", "#f8f8f2", "#a6e22e", "#a59f85", "#75715e", "#66d9ef", "#3e3d32", "#e6db74", "#3e3d32", "#49483e", "#49483e", true)
            },
            &[],
            &mono,
        ),
    ];
    v
}

/// MarkCraft's Themes folder (beside its settings).
pub fn themes_dir() -> Option<PathBuf> {
    Some(crate::state_path()?.parent()?.join("Themes"))
}

/// A starter theme written into an empty Themes folder, to copy and change.
pub const EXAMPLE: &str = r##"{
  "_about": "A MarkCraft editor theme. Copy this file, change the name and any colours or fonts, save it in this folder, then choose Themes > Reload Themes. Anything left out comes from the 'base' theme.",
  "name": "My Theme",
  "base": "GitHub",
  "dark": false,
  "background": "#fffdf7",
  "text": "#2d2a26",
  "heading": "#1b1916",
  "muted": "#7a746b",
  "faint": "#b9b3a8",
  "link": "#b0562c",
  "code_background": "#f4efe4",
  "code_text": "#3d3830",
  "border": "#e6e0d3",
  "selection": "#f2dfb8",
  "lines": "#d8d1c2",
  "font": ["Georgia", "Times New Roman"],
  "code_font": ["Menlo", "Consolas"],
  "syntax": {
    "keyword": "#a626a4",
    "type": "#c18401",
    "string": "#50a14f",
    "number": "#986801",
    "comment": "#a0a1a7",
    "tag": "#e45649",
    "attribute": "#4078f2",
    "meta": "#0184bc"
  }
}
"##;

/// Reads one custom theme file on top of the built-ins (its "base" theme,
/// GitHub when it names none or one that doesn't exist).
pub fn parse(text: &str, file: &Path, builtins: &[EditorTheme]) -> Result<EditorTheme, String> {
    let v: serde_json::Value = serde_json::from_str(text).map_err(|e| format!("{}: not valid JSON ({e})", file.display()))?;
    let o = v.as_object().ok_or_else(|| format!("{}: should be a JSON object {{…}}", file.display()))?;
    let base_name = o.get("base").and_then(|b| b.as_str()).unwrap_or("GitHub");
    let mut t = builtins.iter().find(|b| b.name.eq_ignore_ascii_case(base_name)).or(builtins.first()).cloned().ok_or("no built-in themes")?;
    t.name = o.get("name").and_then(|n| n.as_str()).map(str::to_string).unwrap_or_else(|| file.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default());
    t.file = Some(file.to_path_buf());
    let colour = |key: &str| -> Result<Option<Color32>, String> {
        match o.get(key).and_then(|c| c.as_str()) {
            None => Ok(None),
            Some(s) => Color32::from_hex(s.trim()).map(Some).map_err(|_| format!("{}: \"{key}\" should be a colour like \"#336699\", not \"{s}\"", file.display())),
        }
    };
    let p = &mut t.pal;
    for (key, slot) in [
        ("background", &mut p.bg),
        ("sidebar", &mut p.sidebar),
        ("text", &mut p.text),
        ("heading", &mut p.heading),
        ("muted", &mut p.muted),
        ("faint", &mut p.faint),
        ("link", &mut p.accent),
        ("code_background", &mut p.code_bg),
        ("code_text", &mut p.code_text),
        ("border", &mut p.border),
        ("selection", &mut p.selection),
        ("lines", &mut p.line),
    ] {
        if let Some(c) = colour(key)? {
            *slot = c;
        }
    }
    if let Some(d) = o.get("dark").and_then(|d| d.as_bool()) {
        p.dark = d;
    }
    if let Some(s) = o.get("syntax").and_then(|s| s.as_object()) {
        let mut cols = p.syntax.unwrap_or([p.code_text; 11]);
        for (k, name) in ["plain", "keyword", "type", "string", "number", "comment", "tag", "attribute", "meta", "added", "removed"].iter().enumerate() {
            if let Some(c) = s.get(*name).and_then(|c| c.as_str()) {
                cols[k] = Color32::from_hex(c.trim()).map_err(|_| format!("{}: syntax \"{name}\" should be a colour like \"#336699\"", file.display()))?;
            }
        }
        p.syntax = Some(cols);
    }
    let fonts = |key: &str| -> Option<Vec<String>> {
        match o.get(key)? {
            serde_json::Value::String(s) => Some(vec![s.clone()]),
            serde_json::Value::Array(a) => Some(a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect()),
            _ => None,
        }
    };
    if let Some(f) = fonts("font") {
        t.font = f;
    }
    if let Some(f) = fonts("code_font") {
        t.mono = f;
    }
    Ok(t)
}

/// Every theme: the built-ins, then the Themes folder's (by name). Problems
/// with custom files are returned to show the person.
pub fn all() -> (Vec<EditorTheme>, Vec<String>) {
    let mut v = builtins();
    let mut problems = Vec::new();
    let Some(dir) = themes_dir() else { return (v, problems) };
    let Ok(rd) = std::fs::read_dir(&dir) else { return (v, problems) };
    let mut files: Vec<PathBuf> = rd.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("json"))).collect();
    files.sort();
    let base = v.clone();
    for f in files {
        match std::fs::read_to_string(&f).map_err(|e| e.to_string()).and_then(|t| parse(&t, &f, &base)) {
            Ok(t) => {
                // A custom theme with a built-in's name replaces it.
                v.retain(|b| !b.name.eq_ignore_ascii_case(&t.name));
                v.push(t);
            }
            Err(e) => problems.push(e),
        }
    }
    v.truncate(crate::menu::THEME_SLOTS as usize - 1);
    (v, problems)
}

// ---------------------------------------------------------------- fonts

/// Folders where this computer keeps fonts.
fn font_dirs() -> Vec<PathBuf> {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let mut v: Vec<PathBuf> = Vec::new();
    if cfg!(target_os = "macos") {
        v.extend(["/System/Library/Fonts", "/System/Library/Fonts/Supplemental", "/Library/Fonts"].map(PathBuf::from));
        v.extend(home.map(|h| h.join("Library/Fonts")));
    } else if cfg!(target_os = "windows") {
        let win = std::env::var_os("WINDIR").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("C:\\Windows"));
        v.push(win.join("Fonts"));
        if let Some(l) = std::env::var_os("LOCALAPPDATA") {
            v.push(PathBuf::from(l).join("Microsoft\\Windows\\Fonts"));
        }
    } else {
        v.extend(["/usr/share/fonts", "/usr/local/share/fonts"].map(PathBuf::from));
        if let Some(h) = home {
            v.push(h.join(".local/share/fonts"));
            v.push(h.join(".fonts"));
        }
    }
    v
}

/// Every font file under the font folders (two levels deep on Linux), by
/// lower-case file stem with spaces, dashes and underscores removed.
fn font_files() -> &'static Vec<(String, PathBuf)> {
    static FILES: std::sync::OnceLock<Vec<(String, PathBuf)>> = std::sync::OnceLock::new();
    FILES.get_or_init(|| {
        let mut out = Vec::new();
        let mut stack: Vec<(PathBuf, u8)> = font_dirs().into_iter().map(|d| (d, 0)).collect();
        while let Some((dir, depth)) = stack.pop() {
            let Ok(rd) = std::fs::read_dir(&dir) else { continue };
            for e in rd.flatten() {
                let p = e.path();
                if p.is_dir() {
                    if depth < 3 {
                        stack.push((p, depth + 1));
                    }
                    continue;
                }
                let ext = p.extension().map(|x| x.to_string_lossy().to_lowercase()).unwrap_or_default();
                if matches!(ext.as_str(), "ttf" | "otf") {
                    let stem = p.file_stem().map(|s| key(&s.to_string_lossy())).unwrap_or_default();
                    out.push((stem, p));
                }
            }
        }
        out
    })
}

fn key(s: &str) -> String {
    s.chars().filter(|c| c.is_alphanumeric()).collect::<String>().to_lowercase()
}

/// A font's four styles, as files: regular, bold, italic, bold italic
/// (each style falls back to the regular file when it's missing).
#[derive(Clone, Debug, PartialEq)]
pub struct FontFiles {
    pub regular: PathBuf,
    pub bold: Option<PathBuf>,
    pub italic: Option<PathBuf>,
    pub bold_italic: Option<PathBuf>,
}

/// Finds the first of `names` this computer has (as .ttf/.otf files).
pub fn find_font(names: &[String]) -> Option<FontFiles> {
    let files = font_files();
    let get = |stem: &str| files.iter().find(|(k, _)| k == stem).map(|(_, p)| p.clone());
    for name in names {
        let base = key(name);
        if base.is_empty() {
            continue;
        }
        // "Georgia.ttf" / "Georgia-Regular.ttf"; Windows' short names ("georgia",
        // "georgiab", "georgiai", "georgiaz") are covered by the same patterns.
        let Some(regular) = get(&base).or_else(|| get(&format!("{base}regular"))).or_else(|| get(&format!("{base}roman"))) else { continue };
        let pick = |suffixes: &[&str]| suffixes.iter().find_map(|s| get(&format!("{base}{s}")));
        return Some(FontFiles {
            regular,
            bold: pick(&["bold", "b", "bd"]),
            italic: pick(&["italic", "i", "it"]),
            bold_italic: pick(&["bolditalic", "z", "bi", "boldit"]),
        });
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn built_in_themes_and_custom_files() {
        let b = builtins();
        let names: Vec<&str> = b.iter().map(|t| t.name.as_str()).collect();
        for want in ["GitHub", "Newsprint", "Night", "Pixyll", "Whitey", "Solarized Light", "Solarized Dark", "Dracula", "Monokai"] {
            assert!(names.contains(&want), "{want}");
        }
        assert!(b.iter().find(|t| t.name == "Night").unwrap().pal.dark);
        // The example file reads, on top of its base.
        let t = parse(EXAMPLE, Path::new("/x/My Theme.json"), &b).unwrap();
        assert_eq!(t.name, "My Theme");
        assert_eq!(t.pal.bg, Color32::from_hex("#fffdf7").unwrap());
        assert_eq!(t.pal.accent, Color32::from_hex("#b0562c").unwrap());
        assert_eq!(t.font[0], "Georgia");
        assert_eq!(t.pal.syntax.unwrap()[1], Color32::from_hex("#a626a4").unwrap());
        // Only some colours: the rest come from the base.
        let t = parse(r##"{"name": "Dim", "base": "Dracula", "text": "#cccccc"}"##, Path::new("/x/d.json"), &b).unwrap();
        assert_eq!(t.pal.bg, b.iter().find(|t| t.name == "Dracula").unwrap().pal.bg);
        assert!(t.pal.dark);
        // Mistakes are explained.
        assert!(parse("{", Path::new("/x/bad.json"), &b).unwrap_err().contains("not valid JSON"));
        assert!(parse(r#"{"text": "blue"}"#, Path::new("/x/bad.json"), &b).unwrap_err().contains("\"text\" should be a colour"));
    }

    #[test]
    fn finds_system_fonts() {
        if cfg!(target_os = "macos") {
            let f = find_font(&["Not A Font".into(), "Georgia".into()]).expect("Georgia comes with macOS");
            assert!(f.regular.to_string_lossy().contains("Georgia"));
            assert!(f.bold.is_some() && f.italic.is_some());
        }
        assert!(find_font(&["Not A Font At All".into()]).is_none());
    }
}
