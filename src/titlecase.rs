//! Title capitalization in the common style guides (the ones offered by
//! capitalizemytitle.com): APA, AP, Chicago, MLA, AMA, Bluebook, New York
//! Times, and Wikipedia-style sentence case.
//!
//! Shared behaviour: the first word and the first word after a colon, dash
//! or end punctuation are capitalized; the style's "minor words" (articles,
//! short conjunctions, prepositions) are lower-cased elsewhere; hyphenated
//! words follow the rule per part; acronyms (NASA), mixed-case words
//! (iPhone, McDonald), web addresses and words with digits keep their case.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Style {
    Apa,
    Ap,
    Chicago,
    Mla,
    Ama,
    Bluebook,
    Nyt,
    Sentence,
}

/// Styles in menu order, with their names.
pub const STYLES: [(Style, &str); 8] = [
    (Style::Apa, "APA"),
    (Style::Ap, "AP (Associated Press)"),
    (Style::Chicago, "Chicago"),
    (Style::Mla, "MLA"),
    (Style::Ama, "AMA"),
    (Style::Bluebook, "Bluebook"),
    (Style::Nyt, "New York Times"),
    (Style::Sentence, "Sentence case (Wikipedia)"),
];

const ARTICLES: &[&str] = &["a", "an", "the"];
const COORD: &[&str] = &["and", "but", "for", "nor", "or", "so", "yet"];
const SHORT_PREPS: &[&str] = &["as", "at", "by", "for", "in", "of", "off", "on", "out", "per", "to", "up", "via"];
/// Prepositions of any length (Chicago, MLA).
const ALL_PREPS: &[&str] = &[
    "aboard", "about", "above", "across", "after", "against", "along", "amid", "among", "around", "as", "at",
    "atop", "before", "behind", "below", "beneath", "beside", "besides", "between", "beyond", "by", "concerning",
    "despite", "down", "during", "except", "for", "from", "in", "inside", "into", "like", "near", "of", "off", "on",
    "onto", "opposite", "out", "outside", "over", "past", "per", "plus", "regarding", "round", "since", "than",
    "through", "throughout", "till", "to", "toward", "towards", "under", "underneath", "unlike", "until", "unto",
    "up", "upon", "versus", "via", "with", "within", "without", "vs", "v",
];
/// Prepositions of four letters or fewer (Bluebook).
const BLUEBOOK_PREPS: &[&str] = &[
    "as", "at", "by", "for", "from", "in", "into", "like", "near", "of", "off", "on", "onto", "out", "over", "past",
    "per", "to", "till", "up", "upon", "via", "with", "amid", "atop", "down", "plus", "than", "unto", "vs", "v",
];
const APA_CONJ: &[&str] = &["and", "as", "but", "for", "if", "nor", "or", "so", "yet"];
const NYT_MINOR: &[&str] = &[
    "a", "and", "as", "at", "but", "by", "en", "for", "if", "in", "of", "on", "or", "the", "to", "v", "via", "vs",
];

fn minor(style: Style, w: &str) -> bool {
    let has = |list: &[&str]| list.contains(&w);
    match style {
        Style::Apa => has(ARTICLES) || has(APA_CONJ) || has(SHORT_PREPS),
        Style::Ap | Style::Ama => has(ARTICLES) || has(COORD) || has(SHORT_PREPS),
        Style::Chicago | Style::Mla => has(ARTICLES) || has(COORD) || has(ALL_PREPS),
        Style::Bluebook => has(ARTICLES) || has(COORD) || has(BLUEBOOK_PREPS),
        Style::Nyt => has(NYT_MINOR),
        Style::Sentence => true,
    }
}

/// Whether the style always capitalizes the last word.
fn caps_last(style: Style) -> bool {
    matches!(style, Style::Ap | Style::Chicago | Style::Mla | Style::Ama | Style::Nyt)
}

/// Words whose own capitals should be kept: acronyms, iPhone, McDonald, URLs, v2.0.
fn keep_case(core: &str, all_caps_title: bool) -> bool {
    if core.contains("://") || core.contains('@') || core.contains(['/', '\\', '_']) {
        return true;
    }
    if core.chars().any(|c| c.is_ascii_digit()) {
        return true;
    }
    // Web addresses and file names: a dot followed by more letters (example.com).
    let b = core.as_bytes();
    if (1..b.len().saturating_sub(1)).any(|i| b[i] == b'.' && b[i + 1].is_ascii_alphanumeric() && b[i - 1].is_ascii_alphanumeric()) && core.len() > 4 {
        return true;
    }
    let letters: Vec<char> = core.chars().filter(|c| c.is_alphabetic()).collect();
    if letters.len() < 2 {
        return false;
    }
    let upper_after_first = letters[1..].iter().any(|c| c.is_uppercase());
    let lower_any = letters.iter().any(|c| c.is_lowercase());
    // NASA (but not when the whole title is shouted), iPhone, McDonald, eBay.
    (!lower_any && !all_caps_title) || (upper_after_first && lower_any) || letters[0].is_lowercase() && upper_after_first
}

/// Upper-cases the first letter and leaves the rest as typed.
fn raise_first(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut done = false;
    for c in s.chars() {
        if !done && c.is_alphabetic() {
            out.extend(c.to_uppercase());
            done = true;
        } else {
            out.push(c);
        }
    }
    out
}

fn cap_first(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut done = false;
    for c in s.chars() {
        if !done && c.is_alphabetic() {
            out.extend(c.to_uppercase());
            done = true;
        } else {
            out.extend(c.to_lowercase());
        }
    }
    out
}

/// One word (no spaces): punctuation around it is kept as it is.
fn word(raw: &str, style: Style, first: bool, last: bool, all_caps_title: bool, keep_caps: bool) -> String {
    let start = raw.find(|c: char| c.is_alphanumeric()).unwrap_or(raw.len());
    let end = raw.rfind(|c: char| c.is_alphanumeric()).map(|i| i + raw[i..].chars().next().unwrap().len_utf8()).unwrap_or(start);
    if start >= end {
        return raw.to_string();
    }
    let (lead, core, trail) = (&raw[..start], &raw[start..end], &raw[end..]);
    if keep_case(core, all_caps_title) {
        return raw.to_string();
    }
    // Hyphenated words: each part follows the rules; the first part counts as
    // "first" when the word does.
    let parts: Vec<&str> = core.split('-').collect();
    let n = parts.len();
    let mut out = Vec::with_capacity(n);
    for (k, part) in parts.iter().enumerate() {
        let lower = part.to_lowercase();
        let lower_trim = lower.trim_end_matches('.');
        let is_first = first && k == 0;
        let is_last = last && k + 1 == n;
        let cap = match style {
            Style::Sentence => is_first,
            // Chicago lowercases minor words after a hyphen (e.g. "Out-of-Date"
            // keeps "of" low); others treat every part like a word.
            _ => is_first || (is_last && caps_last(style)) || !minor(style, lower_trim),
        };
        // APA capitalizes both parts of a hyphenated major word, including short ones.
        let cap = cap || (style == Style::Apa && k > 0 && part.chars().count() >= 4);
        // "Keep my capitals": a word the writer already capitalized stays as
        // written, and capitalizing only raises the first letter.
        let already_capital = part.chars().find(|c| c.is_alphabetic()).is_some_and(char::is_uppercase);
        if keep_caps && !all_caps_title {
            if already_capital {
                out.push(part.to_string());
            } else if cap {
                out.push(raise_first(part));
            } else {
                out.push(part.to_string());
            }
            continue;
        }
        out.push(if cap { cap_first(part) } else { lower.clone() });
    }
    format!("{lead}{}{trail}", out.join("-"))
}

/// Capitalizes a title in the given style. Spacing is kept exactly.
/// Whether Capitalize Title leaves words the writer capitalized alone (on by default).
pub static KEEP_CAPS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

/// Capitalizes a title in the given style, honouring the Keep My Capitals setting.
pub fn title_case(s: &str, style: Style) -> String {
    title_case_with(s, style, KEEP_CAPS.load(std::sync::atomic::Ordering::Relaxed))
}

/// Capitalizes a title; with `keep_caps`, words already capitalized are never lowered.
pub fn title_case_with(s: &str, style: Style, keep_caps: bool) -> String {
    let all_caps_title = s.chars().any(|c| c.is_alphabetic()) && !s.chars().any(|c| c.is_lowercase());
    // Split into words, keeping the white space between them.
    let mut pieces: Vec<(bool, &str)> = Vec::new(); // (is_word, text)
    let mut start = 0;
    let mut in_word = false;
    for (i, c) in s.char_indices() {
        let ws = c.is_whitespace();
        if i == 0 {
            in_word = !ws;
        } else if ws == in_word {
            pieces.push((in_word, &s[start..i]));
            start = i;
            in_word = !ws;
        }
    }
    if start < s.len() {
        pieces.push((in_word, &s[start..]));
    }
    let word_idx: Vec<usize> = pieces.iter().enumerate().filter(|(_, p)| p.0).map(|(i, _)| i).collect();
    let last_word = word_idx.last().copied();
    let mut out = String::with_capacity(s.len());
    let mut after_break = true; // start of title or after ": " / " — " / "? "
    for (i, (is_word, text)) in pieces.iter().enumerate() {
        if !is_word {
            out.push_str(text);
            continue;
        }
        let standalone_dash = matches!(*text, "-" | "–" | "—" | ":");
        if standalone_dash {
            out.push_str(text);
            after_break = true;
            continue;
        }
        out.push_str(&word(text, style, after_break, Some(i) == last_word, all_caps_title, keep_caps));
        after_break = text.ends_with([':', '?', '!', '—', '–']) || (text.ends_with('.') && text.chars().count() > 2 && style != Style::Nyt);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn apa() {
        assert_eq!(
            title_case_with("the effects of sleep on memory: a review of the evidence", Style::Apa, false),
            "The Effects of Sleep on Memory: A Review of the Evidence"
        );
        assert_eq!(title_case_with("what is it like to be a bat", Style::Apa, false), "What Is It Like to Be a Bat");
        assert_eq!(title_case_with("self-report measures in research", Style::Apa, false), "Self-Report Measures in Research");
    }

    #[test]
    fn chicago_and_mla_lowercase_long_prepositions() {
        assert_eq!(title_case_with("a walk through the woods without a map", Style::Chicago, false), "A Walk through the Woods without a Map");
        assert_eq!(title_case_with("where are you going to", Style::Mla, false), "Where Are You Going To");
    }

    #[test]
    fn ap_and_ama_capitalize_long_prepositions() {
        assert_eq!(title_case_with("a walk through the woods without a map", Style::Ap, false), "A Walk Through the Woods Without a Map");
        assert_eq!(title_case_with("living with diabetes in rural areas", Style::Ama, false), "Living With Diabetes in Rural Areas");
    }

    #[test]
    fn bluebook_and_nyt() {
        assert_eq!(title_case_with("the law of torts from start to finish", Style::Bluebook, false), "The Law of Torts from Start to Finish");
        assert_eq!(title_case_with("why the market is up and down", Style::Nyt, false), "Why the Market Is Up and Down");
    }

    #[test]
    fn sentence_case_keeps_acronyms_and_brands() {
        assert_eq!(title_case_with("How NASA Uses The iPhone In Space", Style::Sentence, false), "How NASA uses the iPhone in space");
    }

    #[test]
    fn keeps_spacing_punctuation_and_shouted_titles() {
        assert_eq!(title_case_with("  “the best of times”  ", Style::Ap, false), "  “The Best of Times”  ");
        assert_eq!(title_case_with("THE GREAT GATSBY", Style::Chicago, false), "The Great Gatsby");
        assert_eq!(title_case_with("Version 2.0 of www.example.com", Style::Apa, false), "Version 2.0 of www.example.com");
    }

    #[test]
    fn keep_my_capitals_never_lowers_a_capitalized_word() {
        // Capitalized words stay; lower-case words get the style's capitals.
        assert_eq!(
            title_case_with("Getting Started With the Rust API in Visual Studio Code", Style::Apa, true),
            "Getting Started With the Rust API in Visual Studio Code"
        );
        assert_eq!(
            title_case_with("a guide to The Hague for new visitors", Style::Chicago, true),
            "A Guide to The Hague for New Visitors"
        );
        assert_eq!(title_case_with("why iOS and macOS matter", Style::Ap, true), "Why iOS and macOS Matter");
        // Shouted titles are still tidied.
        assert_eq!(title_case_with("THE GREAT GATSBY", Style::Chicago, true), "The Great Gatsby");
    }
}
