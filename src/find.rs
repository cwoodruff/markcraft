//! Find and Replace, and searching every file in a folder.
//!
//! Modelled on Typora's search panel (`#md-searchpanel` in TypeMark/index.html):
//! a "search text" box with Regular Expression, Case Sensitive and Whole Word
//! options, a "replace with" box, Replace and Replace All. Matches are given as
//! character ranges (not bytes), which is what the editor's cursor uses.

use std::path::{Path, PathBuf};

/// What to look for.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Query {
    pub text: String,
    pub case: bool,
    pub word: bool,
    pub regex: bool,
}

/// Most matches reported in one document (more are counted as "10,000+").
pub const MAX_HITS: usize = 10_000;

impl Query {
    /// The query as a regular expression, or why it isn't one.
    fn compile(&self) -> Result<Option<regex::Regex>, String> {
        if self.text.is_empty() {
            return Ok(None);
        }
        let mut pat = if self.regex { self.text.clone() } else { regex::escape(&self.text) };
        if self.word {
            pat = format!(r"\b(?:{pat})\b");
        }
        regex::RegexBuilder::new(&pat)
            .case_insensitive(!self.case)
            .multi_line(true)
            .size_limit(1 << 22)
            .build()
            .map(Some)
            .map_err(|e| {
                let first = e.to_string();
                let last = first.lines().last().unwrap_or("").trim().trim_start_matches("error: ").to_string();
                if last.is_empty() { "That isn't a valid regular expression.".into() } else { format!("Not a valid regular expression: {last}") }
            })
    }
}

/// Byte offsets → char offsets for a sorted list of byte positions.
fn chars_of(hay: &str, bytes: &[usize]) -> Vec<usize> {
    let mut out = Vec::with_capacity(bytes.len());
    let mut it = bytes.iter().peekable();
    let mut ci = 0;
    for (bi, _) in hay.char_indices() {
        while let Some(&&b) = it.peek() {
            if b <= bi {
                out.push(ci);
                it.next();
            } else {
                break;
            }
        }
        ci += 1;
    }
    for _ in it {
        out.push(ci);
    }
    out
}

/// Every match of `q` in `hay` as (start, end) character ranges, in order.
pub fn matches(hay: &str, q: &Query) -> Result<Vec<(usize, usize)>, String> {
    let Some(re) = q.compile()? else { return Ok(Vec::new()) };
    let mut bytes = Vec::new();
    for m in re.find_iter(hay) {
        if m.start() == m.end() {
            continue; // an empty match (e.g. `^`) finds nothing to show
        }
        bytes.push(m.start());
        bytes.push(m.end());
        if bytes.len() / 2 >= MAX_HITS {
            break;
        }
    }
    // Starts and ends interleave but stay sorted, so one pass converts them.
    let cs = chars_of(hay, &bytes);
    Ok(cs.chunks(2).map(|c| (c[0], c[1])).collect())
}

/// The replacement text for the match at `start..end` (chars), with $1-style
/// groups filled in for a regular expression; `with` as it is otherwise.
pub fn replacement(hay: &str, q: &Query, start: usize, end: usize, with: &str) -> Option<String> {
    let re = q.compile().ok()??;
    let (bs, be) = (byte_of(hay, start), byte_of(hay, end));
    let caps = re.captures_at(hay, bs).filter(|c| c.get(0).is_some_and(|m| m.start() == bs && m.end() == be))?;
    if !q.regex {
        return Some(with.to_string());
    }
    let mut out = String::new();
    caps.expand(with, &mut out);
    Some(out)
}

/// Replaces every match; returns the new text and how many were replaced.
pub fn replace_all(hay: &str, q: &Query, with: &str) -> Result<(String, usize), String> {
    let Some(re) = q.compile()? else { return Ok((hay.to_string(), 0)) };
    let mut n = 0;
    let out = if q.regex {
        re.replace_all(hay, |c: &regex::Captures| {
            n += 1;
            let mut s = String::new();
            c.expand(with, &mut s);
            s
        })
    } else {
        re.replace_all(hay, |_: &regex::Captures| {
            n += 1;
            with.to_string()
        })
    };
    Ok((out.into_owned(), n))
}

/// The byte offset of char `c` (the end of the text if past it).
pub fn byte_of(s: &str, c: usize) -> usize {
    s.char_indices().nth(c).map(|(b, _)| b).unwrap_or(s.len())
}

/// One matching line in a folder search.
#[derive(Clone, Debug)]
pub struct LineHit {
    /// Line number, from 1.
    pub line: usize,
    /// The line's text (cut around the match when it's long).
    pub text: String,
    /// The match inside `text`, in chars.
    pub span: (usize, usize),
    /// The match in the whole file, in chars.
    pub at: (usize, usize),
}

/// The matches in one file.
#[derive(Clone, Debug)]
pub struct FileHits {
    pub path: PathBuf,
    pub hits: Vec<LineHit>,
    /// All matches in the file (the list keeps the first few lines).
    pub total: usize,
}

/// Most lines listed per file in folder search.
pub const LINES_PER_FILE: usize = 50;

/// Looks for `q` in `text`, giving matching lines for the folder search.
pub fn file_hits(path: &Path, text: &str, q: &Query) -> Option<FileHits> {
    let ms = matches(text, q).ok()?;
    if ms.is_empty() {
        return None;
    }
    // Line starts in chars.
    let mut starts = vec![0usize];
    for (i, c) in text.chars().enumerate() {
        if c == '\n' {
            starts.push(i + 1);
        }
    }
    let chars: Vec<char> = text.chars().collect();
    let mut hits = Vec::new();
    let mut last_line = usize::MAX;
    for &(a, b) in &ms {
        let li = starts.partition_point(|&s| s <= a) - 1;
        if li == last_line {
            continue; // one entry per line
        }
        last_line = li;
        if hits.len() >= LINES_PER_FILE {
            break;
        }
        let ls = starts[li];
        let le = starts.get(li + 1).map(|&s| s - 1).unwrap_or(chars.len());
        // Show up to 40 chars before the match and the rest of the line, cut at 160.
        let from = a.saturating_sub(40).max(ls);
        let to = (from + 160).min(le).max(b.min(le));
        let mut line: String = chars[from..to].iter().collect();
        let mut off = a - from;
        if from > ls {
            line.insert(0, '…');
            off += 1;
        }
        let lead = line.len() - line.trim_start().len();
        let lead_chars = line[..lead].chars().count();
        let line = line.trim().to_string();
        let start = off.saturating_sub(lead_chars);
        let span = (start, (start + (b.min(le) - a)).min(line.chars().count()));
        hits.push(LineHit { line: li + 1, text: line, span, at: (a, b) });
    }
    Some(FileHits { path: path.to_path_buf(), hits, total: ms.len() })
}

/// How well `name` matches what was typed in Open Quickly: every typed
/// character in order (any case); earlier, consecutive and word-start
/// matches score higher. None when it doesn't match.
pub fn fuzzy_score(name: &str, typed: &str) -> Option<i32> {
    if typed.is_empty() {
        return Some(0);
    }
    let lower: Vec<char> = name.to_lowercase().chars().collect();
    let orig: Vec<char> = name.chars().collect();
    let mut score = 0i32;
    let mut pos = 0usize;
    let mut prev: Option<usize> = None;
    for t in typed.to_lowercase().chars().filter(|c| !c.is_whitespace()) {
        let k = (pos..lower.len()).find(|&k| lower[k] == t)?;
        score += 10;
        if prev.is_some_and(|p| p + 1 == k) {
            score += 15;
        }
        let at_word = k == 0 || !orig[k - 1].is_alphanumeric() || (orig[k].is_uppercase() && orig[k - 1].is_lowercase());
        if at_word {
            score += 12;
        }
        score -= (k as i32 - pos as i32).min(20);
        prev = Some(k);
        pos = k + 1;
    }
    if lower.iter().collect::<String>().starts_with(&typed.to_lowercase()) {
        score += 40;
    }
    Some(score - (lower.len() as i32 / 8))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn q(t: &str) -> Query {
        Query { text: t.into(), ..Default::default() }
    }

    #[test]
    fn finds_words_as_char_ranges() {
        let hay = "Café café CAFÉ cafés";
        assert_eq!(matches(hay, &q("café")).unwrap(), vec![(0, 4), (5, 9), (10, 14), (15, 19)]);
        let case = Query { case: true, ..q("café") };
        assert_eq!(matches(hay, &case).unwrap(), vec![(5, 9), (15, 19)]);
        let word = Query { word: true, ..q("café") };
        assert_eq!(matches(hay, &word).unwrap().len(), 3, "cafés isn't the whole word");
        // Special characters are literal unless it's a regular expression.
        assert_eq!(matches("a.b axb", &q("a.b")).unwrap(), vec![(0, 3)]);
        let re = Query { regex: true, ..q("a.b") };
        assert_eq!(matches("a.b axb", &re).unwrap().len(), 2);
        assert!(matches("x", &Query { regex: true, ..q("(") }).is_err());
        assert!(matches("x", &q("")).unwrap().is_empty());
    }

    #[test]
    fn replaces_one_and_all() {
        let hay = "one fish two fish";
        let (t, n) = replace_all(hay, &q("fish"), "cat").unwrap();
        assert_eq!((t.as_str(), n), ("one cat two cat", 2));
        // Literal replacements don't expand $1.
        let (t, _) = replace_all("a b", &q("a"), "$1").unwrap();
        assert_eq!(t, "$1 b");
        let re = Query { regex: true, ..q(r"(\w+)@(\w+)") };
        let (t, n) = replace_all("me@home you@work", &re, "$2:$1").unwrap();
        assert_eq!((t.as_str(), n), ("home:me work:you", 2));
        assert_eq!(replacement("me@home", &re, 0, 7, "$2").as_deref(), Some("home"));
        assert_eq!(replacement("one fish", &q("fish"), 4, 8, "cat").as_deref(), Some("cat"));
        assert_eq!(replacement("one fish", &q("fish"), 0, 3, "cat"), None, "not a match there");
    }

    #[test]
    fn folder_search_lines() {
        let text = "# Title\n\nSome text about apples.\n    indented apples and apples\nno match";
        let h = file_hits(Path::new("/x/a.md"), text, &q("apples")).unwrap();
        assert_eq!(h.total, 3);
        assert_eq!(h.hits.len(), 2, "one entry per line");
        assert_eq!(h.hits[0].line, 3);
        let l = &h.hits[1];
        assert_eq!(l.line, 4);
        let shown: String = l.text.chars().skip(l.span.0).take(l.span.1 - l.span.0).collect();
        assert_eq!(shown, "apples");
        let at: String = text.chars().skip(l.at.0).take(l.at.1 - l.at.0).collect();
        assert_eq!(at, "apples");
        assert!(file_hits(Path::new("/x"), text, &q("pears")).is_none());
    }

    #[test]
    fn quick_open_ranking() {
        assert!(fuzzy_score("Book_Promotion_Campaign.md", "bpc").is_some());
        assert!(fuzzy_score("notes.md", "xyz").is_none());
        let a = fuzzy_score("README.md", "read").unwrap();
        let b = fuzzy_score("thread-notes.md", "read").unwrap();
        assert!(a > b, "a name starting with it ranks first ({a} vs {b})");
    }
}
