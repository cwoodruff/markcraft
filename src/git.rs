//! Git, read-only: the branch of the open folder's repository, which files
//! have changed, and a file's text in the last commit.
//!
//! MarkCraft runs the `git` program already on the computer (so the
//! person's own settings, ignore files and sign-in apply) and never changes
//! the repository. Status is read in the background and refreshed every few
//! seconds, after a save, and when the folder or document changes.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

use crate::line_endings::plain;

/// How a file differs from the last commit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mark {
    /// Changed since the last commit.
    Modified,
    /// Not in the last commit yet (untracked, or added but not committed).
    New,
    /// Has merge conflicts.
    Conflict,
}

impl Mark {
    /// The letter shown beside the file (as in other editors).
    pub fn letter(self) -> &'static str {
        match self {
            Mark::Modified => "M",
            Mark::New => "U",
            Mark::Conflict => "!",
        }
    }

    pub fn describe(self) -> &'static str {
        match self {
            Mark::Modified => "Modified since the last commit",
            Mark::New => "New: not in the last commit yet",
            Mark::Conflict => "Has merge conflicts",
        }
    }
}

/// One repository's state.
#[derive(Clone, Debug, Default)]
pub struct Repo {
    pub root: PathBuf,
    /// The branch name, or a short commit id when no branch is checked out.
    pub branch: String,
    /// Changed files by full path.
    pub marks: HashMap<PathBuf, Mark>,
    /// Every changed file (deleted ones too), in path order.
    pub changes: Vec<Change>,
    /// Commits not yet pushed and not yet pulled, when the branch tracks one
    /// on a remote (as of the last fetch).
    pub ahead_behind: Option<(usize, usize)>,
    /// Whether the repository has a remote to pull from and push to.
    pub has_remote: bool,
    /// Whether HEAD is a branch (not detached, and has commits).
    pub on_branch: bool,
    /// Local branches, and branches only on a remote (without the remote's
    /// name), each sorted.
    pub branches: Vec<String>,
    pub remote_branches: Vec<String>,
}

/// What happened to a changed file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Modified,
    /// Untracked, or added but not committed.
    New,
    Deleted,
    Renamed,
    Conflict,
}

impl Kind {
    pub fn letter(self) -> &'static str {
        match self {
            Kind::Modified => "M",
            Kind::New => "U",
            Kind::Deleted => "D",
            Kind::Renamed => "R",
            Kind::Conflict => "!",
        }
    }

    pub fn describe(self) -> &'static str {
        match self {
            Kind::Modified => "Modified",
            Kind::New => "New",
            Kind::Deleted => "Deleted",
            Kind::Renamed => "Renamed",
            Kind::Conflict => "Merge conflict",
        }
    }
}

/// One changed file.
#[derive(Clone, Debug, PartialEq)]
pub struct Change {
    /// Full path (its new path for a rename).
    pub path: PathBuf,
    /// Path within the repository, with forward slashes.
    pub rel: String,
    /// A rename's old path within the repository.
    pub from: Option<String>,
    pub kind: Kind,
}

/// The git program, if one is installed. On a Mac, /usr/bin/git is only a
/// stand-in until the command-line tools are installed (running it then opens
/// an installer), so it counts only when the tools are there.
pub fn program() -> Option<&'static PathBuf> {
    static GIT: OnceLock<Option<PathBuf>> = OnceLock::new();
    GIT.get_or_init(|| {
        let found = crate::agent::find_program("git")?;
        if cfg!(target_os = "macos") && found == Path::new("/usr/bin/git") {
            let tools = Command::new("/usr/bin/xcode-select").arg("-p").stdin(Stdio::null()).stderr(Stdio::null()).output().ok()?;
            if !tools.status.success() {
                return None;
            }
        }
        Some(found)
    })
    .as_ref()
}

/// Git without a window. In a partial clone (`git clone --filter=…`) even
/// reading may fetch missing text, and ssh would then wait unseen for a
/// password. So it may not use any way to reach a remote: it fails instead.
/// (`GIT_NO_LAZY_FETCH` does this too, but only since Git 2.45.)
fn unseen(program: &Path) -> Command {
    let mut c = crate::agent::quiet(program);
    c.env("GIT_ALLOW_PROTOCOL", "none");
    c
}

/// Why git couldn't read something, when `root` is a partial clone; `get` is
/// the git command that fetches it.
fn not_fetched(root: &Path, get: &str) -> Option<String> {
    git(root, &["rev-parse", "--verify", "-q", "HEAD"])?; // no commits, nothing to fetch
    git(root, &["config", "--get-regexp", r"^(remote\..*\.promisor|extensions\.partialclone)$"])?;
    Some(format!(
        "This repository is a partial clone, and the text needed here isn't on this computer yet. MarkCraft doesn't fetch it. Run this once in Terminal, in the repository's folder, then try again:\n  git {get}"
    ))
}

/// Reads something from git. This also runs by itself every few seconds while
/// a document is open.
fn git(dir: &Path, args: &[&str]) -> Option<Vec<u8>> {
    let out = unseen(program()?)
        .arg("-C")
        .arg(dir)
        .args(["-c", "core.quotepath=off", "--no-optional-locks"])
        .args(args)
        .env("PATH", crate::agent::shell_path())
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    out.status.success().then_some(out.stdout)
}

/// The repository holding `path` (a folder or a file), if any.
pub fn root_of(path: &Path) -> Option<PathBuf> {
    let dir = if path.is_dir() { path } else { path.parent()? };
    let out = git(dir, &["rev-parse", "--show-toplevel"])?;
    let root = String::from_utf8_lossy(&out).trim().to_string();
    (!root.is_empty()).then(|| PathBuf::from(root))
}

/// Reads a repository's branch and changed files.
pub fn read(root: &Path) -> Option<Repo> {
    let branch = match git(root, &["symbolic-ref", "--short", "-q", "HEAD"]) {
        Some(b) if !b.is_empty() => String::from_utf8_lossy(&b).trim().to_string(),
        _ => {
            // Detached HEAD, or a repository with no commits yet.
            git(root, &["rev-parse", "--short", "HEAD"])
                .map(|b| format!("detached at {}", String::from_utf8_lossy(&b).trim()))
                .unwrap_or_else(|| "no commits yet".into())
        }
    };
    let status = ["status", "--porcelain=v1", "-z", "--untracked-files=all"];
    // Finding renames may need text a partial clone doesn't have.
    let status = git(root, &status).or_else(|| git(root, &[&["-c", "status.renames=false", "-c", "diff.renames=false"], &status[..]].concat()))?;
    let on_branch = git(root, &["symbolic-ref", "-q", "HEAD"]).is_some() && git(root, &["rev-parse", "--verify", "-q", "HEAD"]).is_some();
    let ahead_behind = git(root, &["rev-list", "--left-right", "--count", "HEAD...@{upstream}"]).and_then(|o| {
        let t = String::from_utf8_lossy(&o).to_string();
        let mut it = t.split_whitespace().map(|n| n.parse::<usize>().ok());
        Some((it.next()??, it.next()??))
    });
    let has_remote = git(root, &["remote"]).is_some_and(|o| !o.trim_ascii().is_empty());
    let list = |args: &[&str]| -> Vec<String> {
        git(root, args)
            .map(|o| String::from_utf8_lossy(&o).lines().map(|l| l.trim().to_string()).filter(|l| !l.is_empty()).collect())
            .unwrap_or_default()
    };
    let mut branches = list(&["branch", "--format=%(refname:short)"]);
    branches.sort_by_key(|b| b.to_lowercase());
    let mut remote_branches: Vec<String> = list(&["branch", "-r", "--format=%(refname:short)"])
        .into_iter()
        .filter(|b| !b.ends_with("/HEAD") && b.contains('/'))
        .map(|b| b.split_once('/').map(|x| x.1.to_string()).unwrap_or(b))
        .filter(|b| !branches.contains(b))
        .collect();
    remote_branches.sort_by_key(|b| b.to_lowercase());
    remote_branches.dedup();
    Some(Repo {
        branches,
        remote_branches,
        branch,
        marks: parse_status(root, &status),
        changes: parse_changes(root, &status),
        ahead_behind,
        has_remote,
        on_branch,
        root: root.to_path_buf(),
    })
}

/// One commit in a file's history.
#[derive(Clone, Debug, PartialEq)]
pub struct Commit {
    pub hash: String,
    pub short: String,
    pub author: String,
    pub date: String,
    pub subject: String,
    /// The file's path in this commit (it may have been renamed since).
    pub path: String,
}

/// The commits that changed a file, newest first (following renames), with
/// its repository's folder.
pub fn file_history(path: &Path) -> Result<(PathBuf, Vec<Commit>), String> {
    if program().is_none() {
        return Err("Git isn't installed on this computer.".into());
    }
    let root = root_of(path).ok_or("This file isn't in a git repository.")?;
    let rel = relative(&root, path).ok_or("This file isn't in a git repository.")?;
    let log = run(
        &root,
        &["log", "--follow", "-n", "500", "--format=%x1e%H%x1f%h%x1f%an%x1f%ad%x1f%s", "--date=format:%Y-%m-%d %H:%M", "--name-only", "--", &rel],
    );
    if log.is_err() {
        if let Some(why) = not_fetched(&root, &format!("log --follow -- \"{rel}\"")) {
            return Err(why);
        }
    }
    let out = log.unwrap_or_default();
    Ok((root, parse_log(&out, &rel)))
}

/// Parses `git log --format=%x1e%H%x1f%h%x1f%an%x1f%ad%x1f%s --name-only`.
pub fn parse_log(out: &str, current: &str) -> Vec<Commit> {
    out.split('\u{1e}')
        .filter_map(|rec| {
            let mut lines = rec.lines();
            let head = lines.next()?;
            let f: Vec<&str> = head.split('\u{1f}').collect();
            if f.len() < 5 {
                return None;
            }
            let path = lines.map(str::trim).find(|l| !l.is_empty()).unwrap_or(current).to_string();
            Some(Commit { hash: f[0].into(), short: f[1].into(), author: f[2].into(), date: f[3].into(), subject: f[4].into(), path })
        })
        .collect()
}

/// A file's text in a commit.
pub fn text_at(root: &Path, commit: &Commit) -> Result<String, String> {
    let spec = format!("{}:{}", commit.hash, commit.path);
    git(root, &["show", &spec])
        .map(|b| plain(&String::from_utf8_lossy(&b)).into_owned())
        .ok_or_else(|| not_fetched(root, &format!("show \"{spec}\"")).unwrap_or_else(|| format!("Git couldn't read the version from {}.", commit.date)))
}

/// Switches to a branch (a remote-only branch becomes a local one that tracks
/// it). Git refuses when uncommitted changes would be lost.
pub fn switch(root: &Path, branch: &str) -> Result<String, String> {
    run(root, &["switch", branch]).map(|_| format!("Switched to {branch}.")).map_err(|e| {
        if e.contains("would be overwritten") {
            format!("Commit or discard your changes first: switching would overwrite them.\n\n{e}")
        } else {
            e
        }
    })
}

/// Makes a new branch from the current commit and switches to it (changes not
/// yet committed come along).
pub fn create_branch(root: &Path, name: &str) -> Result<String, String> {
    let name = name.trim();
    if name.is_empty() {
        return Err("Type a name for the branch.".into());
    }
    run(root, &["check-ref-format", "--branch", name]).map_err(|_| format!("“{name}” can't be a branch name (no spaces, and no ~ ^ : ? * [ or \\)."))?;
    run(root, &["switch", "-c", name]).map(|_| format!("Created and switched to {name}."))
}

/// Turns a folder into a repository.
pub fn init(dir: &Path) -> Result<String, String> {
    // New repositories start on "main", as GitHub's do, unless git is set up otherwise.
    let configured = git(dir, &["config", "--get", "init.defaultBranch"]).is_some_and(|o| !o.trim_ascii().is_empty());
    let args: &[&str] = if configured { &["init"] } else { &["init", "-b", "main"] };
    run(dir, args).map(|_| "This folder is now a git repository. Commit its files to start its history.".to_string())
}

/// The folder a clone of `url` gets: its last part without ".git".
pub fn clone_name(url: &str) -> Option<String> {
    let last = url.trim().trim_end_matches('/').rsplit(['/', ':']).next()?;
    let name = last.strip_suffix(".git").unwrap_or(last);
    (!name.is_empty() && name != "." && name != "..").then(|| name.to_string())
}

/// Clones `url` into a new folder inside `parent`; returns that folder.
pub fn clone(url: &str, parent: &Path) -> Result<PathBuf, String> {
    let url = url.trim();
    let name = clone_name(url).ok_or("That doesn't look like a repository's address.")?;
    let dest = parent.join(&name);
    if dest.exists() {
        return Err(format!("There's already a folder called “{name}” in {}.", parent.display()));
    }
    run(parent, &["clone", "--", url, &name]).map_err(explain_remote)?;
    Ok(dest)
}

/// Parses `git status --porcelain=v1 -z` output into the list of changes.
pub fn parse_changes(root: &Path, out: &[u8]) -> Vec<Change> {
    let mut list = Vec::new();
    let mut parts = out.split(|&b| b == 0).filter(|p| p.len() > 3);
    while let Some(entry) = parts.next() {
        let (x, y) = (entry[0], entry[1]);
        let rel = String::from_utf8_lossy(&entry[3..]).to_string();
        let from = if [x, y].iter().any(|c| b"RC".contains(c)) { parts.next().map(|p| String::from_utf8_lossy(p).to_string()) } else { None };
        let kind = match (x, y) {
            (b'U', _) | (_, b'U') | (b'A', b'A') | (b'D', b'D') => Kind::Conflict,
            // (An A or R in second place: `git add -N`.)
            (b'?', b'?') | (b'A' | b'C', _) | (_, b'A' | b'C') => Kind::New,
            (b'R', _) | (_, b'R') => Kind::Renamed,
            (_, b'D') | (b'D', _) => Kind::Deleted,
            _ => Kind::Modified,
        };
        list.push(Change { path: root.join(&rel), rel, from, kind });
    }
    list.sort_by(|a, b| a.rel.to_lowercase().cmp(&b.rel.to_lowercase()));
    list
}

/// Runs git for an action; the error is git's own message.
fn run(root: &Path, args: &[&str]) -> Result<String, String> {
    let prog = program().ok_or("Git isn't installed on this computer.")?;
    // These may reach a remote or sign a commit, and then ask for a password in
    // their console window (ssh does): without one they would wait unseen.
    let may_ask = matches!(args.first(), Some(&("clone" | "commit" | "pull" | "push" | "restore" | "switch")));
    let mut cmd = if may_ask { Command::new(prog) } else { unseen(prog) };
    let out = cmd
        .arg("-C")
        .arg(root)
        .args(["-c", "core.quotepath=off"])
        .args(args)
        .env("PATH", crate::agent::shell_path())
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("Couldn't run git: {e}"))?;
    let text = |b: &[u8]| String::from_utf8_lossy(b).trim().to_string();
    if out.status.success() {
        Ok(text(&out.stdout))
    } else {
        let err = text(&out.stderr);
        Err(if err.is_empty() { text(&out.stdout) } else { err })
    }
}

/// The repository paths a change touches (both names of a rename).
fn paths_of(changes: &[Change]) -> Vec<String> {
    let mut v: Vec<String> = Vec::new();
    for c in changes {
        v.push(c.rel.clone());
        if let Some(f) = &c.from {
            v.push(f.clone());
        }
    }
    v
}

/// Commits just these changes with `message`; returns git's summary line.
pub fn commit(root: &Path, changes: &[Change], message: &str) -> Result<String, String> {
    if changes.is_empty() {
        return Err("Tick at least one file to commit.".into());
    }
    if message.trim().is_empty() {
        return Err("Write a commit message first.".into());
    }
    let paths = paths_of(changes);
    let mut add = vec!["add", "-A", "--"];
    add.extend(paths.iter().map(String::as_str));
    run(root, &add)?;
    let mut ci = vec!["commit", "-m", message.trim(), "--"];
    ci.extend(paths.iter().map(String::as_str));
    match run(root, &ci) {
        Ok(out) => Ok(out.lines().next().unwrap_or("Committed.").to_string()),
        Err(e) if e.contains("user.email") || e.contains("Please tell me who you are") => Err(
            "Git doesn't know your name and e-mail yet. Set them once in Terminal:\n  git config --global user.name \"Your Name\"\n  git config --global user.email \"you@example.com\"".into(),
        ),
        Err(e) => Err(e),
    }
}

/// Pulls from the branch's remote, only when it can fast-forward (never a
/// surprise merge).
pub fn pull(root: &Path) -> Result<String, String> {
    run(root, &["pull", "--ff-only"]).map(|o| o.lines().last().unwrap_or("Up to date.").to_string()).map_err(explain_remote)
}

/// Pushes the branch (setting its upstream on the first push).
pub fn push(root: &Path, branch: &str, has_upstream: bool) -> Result<String, String> {
    let r = if has_upstream { run(root, &["push"]) } else { run(root, &["push", "-u", "origin", branch]) };
    r.map(|_| "Pushed.".to_string()).map_err(explain_remote)
}

fn explain_remote(e: String) -> String {
    let low = e.to_lowercase();
    if low.contains("terminal prompts disabled") || low.contains("authentication failed") || low.contains("could not read username") {
        format!("Git couldn't sign in to the remote. Sign in once in Terminal (or with GitHub Desktop), then try again.\n\n{e}")
    } else if low.contains("not possible to fast-forward") || low.contains("diverging branches") {
        format!("Your branch and the remote have both changed, so this needs a merge, which MarkCraft doesn't do yet. Use Terminal or GitHub Desktop.\n\n{e}")
    } else if low.contains("rejected") && low.contains("fetch first") {
        format!("The remote has commits you don't have yet: Pull first, then Push.\n\n{e}")
    } else {
        e
    }
}

/// What the question before a discard says about files that go to the Trash,
/// which is called `bin` here.
pub fn to_trash(changes: &[Change], bin: &str) -> Vec<String> {
    // (Git still lists one that was added and then deleted.)
    let count = |kind, there| changes.iter().filter(|c| c.kind == kind && c.path.symlink_metadata().is_ok() == there).count();
    let new = match count(Kind::New, true) {
        0 => None,
        1 => Some(format!("The new file goes to the {bin}.")),
        n => Some(format!("The {n} new files go to the {bin}.")),
    };
    let renamed = match count(Kind::Renamed, true) {
        0 => None,
        1 => Some(format!("The renamed file goes to the {bin}, and the file comes back under its old name.")),
        n => Some(format!("The {n} renamed files go to the {bin}, and the files come back under their old names.")),
    };
    let gone = match count(Kind::Renamed, false) {
        0 => None,
        1 => Some("The renamed file is gone already. It comes back under its old name.".into()),
        n => Some(format!("{n} renamed files are gone already. They come back under their old names.")),
    };
    [new, renamed, gone].into_iter().flatten().collect()
}

/// A discard that didn't work for every file.
#[derive(Debug)]
pub struct NotDiscarded {
    /// The changed files left as they were, or that are gone but may not be in
    /// the Trash: then an open copy's text may be all there is.
    pub kept: Vec<PathBuf>,
    pub why: String,
}

/// Throws away the changes to these files: tracked files go back to the last
/// commit; new files, and the new copies of renamed ones, go to the Trash. A
/// file that can't be discarded stays as it is, and the others still are.
pub fn discard(root: &Path, changes: &[Change]) -> Result<(), NotDiscarded> {
    discard_to(root, changes, &crate::trash::put)
}

/// `put` moves a file to the Trash.
fn discard_to(root: &Path, changes: &[Change], put: &dyn Fn(&Path) -> Result<(), String>) -> Result<(), NotDiscarded> {
    // Names, not patterns: "[ab].md" isn't a.md. And not too many at once for a command line.
    let git = |args: &[&str], rels: &[&str]| {
        let names: Vec<String> = rels.iter().map(|r| format!(":(literal){r}")).collect();
        run(root, &[args, &names.iter().map(String::as_str).collect::<Vec<_>>()].concat())
    };
    let (mut kept, mut why) = (Vec::new(), Vec::new());
    // The files first: if one can't go, git still has it as it was. Putting a
    // file back could also overwrite a new one that hasn't gone yet.
    let (mut gone, mut back) = (Vec::new(), Vec::new());
    for c in changes {
        if matches!(c.kind, Kind::New | Kind::Renamed) {
            if c.path.symlink_metadata().is_ok() {
                if let Err(e) = put(&c.path) {
                    kept.push(c.path.clone());
                    why.push(e);
                    continue;
                }
            }
            // (A repository inside this one is a folder, which git's list never has.)
            if !c.rel.ends_with('/') {
                gone.push(c.rel.as_str());
            }
        }
        match (c.kind, &c.from) {
            (Kind::New, _) => {}
            (Kind::Renamed, Some(from)) => back.push((c, from.as_str())),
            _ => back.push((c, c.rel.as_str())),
        }
    }
    let mut git_failed = false;
    for rels in gone.chunks(100) {
        // Not `git rm --cached`: even a literal "d" there also means the files of
        // a folder d that was there before. This takes names only, listed or not.
        if let Err(e) = run(root, &[&["update-index", "--force-remove", "--"], rels].concat()) {
            git_failed = true;
            why.push(format!("Git couldn't take the new files off its list:\n{e}"));
        }
    }
    back.retain(|(c, rel)| {
        let free = !matches!(c.kind, Kind::Deleted | Kind::Renamed) || !in_the_way(root, &root.join(rel));
        if !free {
            why.push(format!("“{rel}” wasn't put back, because something new has its name. Move or discard that first."));
            if c.kind == Kind::Deleted {
                kept.push(c.path.clone());
            }
        }
        free
    });
    let restore = ["restore", "--source=HEAD", "--staged", "--worktree", "--"];
    for some in back.chunks(100) {
        if git(&restore, &some.iter().map(|b| b.1).collect::<Vec<_>>()).is_ok() {
            continue;
        }
        // One it can't do keeps git from doing the others.
        for (c, rel) in some {
            if let Err(e) = git(&restore, &[rel]) {
                why.push(format!("“{rel}” couldn't be put back:\n{e}"));
                if c.kind != Kind::Renamed {
                    kept.push(c.path.clone());
                }
            }
        }
    }
    if why.is_empty() {
        return Ok(());
    }
    let others = !git_failed && why.len() < changes.len();
    let more = why.len().saturating_sub(5);
    why.truncate(5);
    if more > 0 {
        why.push(format!("…and {more} more"));
    }
    if others {
        why.push("The other changes were discarded.".into());
    }
    Err(NotDiscarded { kept, why: why.join("\n") })
}

/// Whether git would delete something to put a missing file back at `path`: a
/// file or a folder with files there, or a file where its folder was.
fn in_the_way(root: &Path, path: &Path) -> bool {
    fn holds(path: &Path) -> bool {
        match std::fs::read_dir(path) {
            Ok(mut list) if !path.is_symlink() => list.any(|e| e.map_or(true, |e| holds(&e.path()))),
            _ => path.symlink_metadata().is_ok(),
        }
    }
    holds(path) || path.ancestors().skip(1).take_while(|p| *p != root).any(|p| p.symlink_metadata().is_ok_and(|m| !m.is_dir()))
}

/// The changes as a unified diff (new files in full), at most `max` bytes,
/// for the assistant to write a commit message from.
pub fn diff_text(root: &Path, changes: &[Change], max: usize) -> String {
    let mut out = String::new();
    let tracked: Vec<String> = changes.iter().filter(|c| c.kind != Kind::New).flat_map(|c| paths_of(std::slice::from_ref(c))).collect();
    if !tracked.is_empty() {
        let mut args = vec!["diff", "HEAD", "--no-color", "--ignore-cr-at-eol", "-M", "--"];
        args.extend(tracked.iter().map(String::as_str));
        match run(root, &args) {
            Ok(d) => {
                out.push_str(&plain(if d.is_empty() { "(only line endings changed)" } else { &d }));
                out.push('\n');
            }
            Err(_) if not_fetched(root, "diff HEAD").is_some() => {
                out.push_str(&format!("(changed, but the old text isn't on this computer: {})\n", tracked.join(", ")));
            }
            Err(_) => {}
        }
    }
    for c in changes.iter().filter(|c| c.kind == Kind::New) {
        let body = std::fs::read_to_string(&c.path).unwrap_or_else(|_| "(not text)".into());
        out.push_str(&format!("new file {}\n", c.rel));
        for l in body.lines() {
            out.push('+');
            out.push_str(l);
            out.push('\n');
        }
    }
    if out.len() > max {
        let cut = (0..=max).rev().find(|&i| out.is_char_boundary(i)).unwrap_or(0);
        out.truncate(cut);
        out.push_str("\n… (cut short)\n");
    }
    out
}

/// Parses `git status --porcelain=v1 -z` output into marks by full path.
pub fn parse_status(root: &Path, out: &[u8]) -> HashMap<PathBuf, Mark> {
    let mut marks = HashMap::new();
    let mut parts = out.split(|&b| b == 0).filter(|p| p.len() > 3);
    while let Some(entry) = parts.next() {
        let (x, y) = (entry[0], entry[1]);
        let rel = String::from_utf8_lossy(&entry[3..]).to_string();
        // A rename or copy is followed by the old path.
        if [x, y].iter().any(|c| b"RC".contains(c)) {
            parts.next();
        }
        let mark = match (x, y) {
            (b'U', _) | (_, b'U') | (b'A', b'A') | (b'D', b'D') => Mark::Conflict,
            (b'?', b'?') | (b'A' | b'C', _) | (_, b'A' | b'C') => Mark::New,
            (_, b'D') | (b'D', _) => continue, // deleted files aren't on the sidebar
            _ => Mark::Modified,
        };
        marks.insert(root.join(rel), mark);
    }
    marks
}

/// A file's text in the last commit: `Ok(None)` when it isn't in it.
pub fn head_text(path: &Path) -> Result<Option<String>, String> {
    if program().is_none() {
        return Err("Git isn't installed on this computer.".into());
    }
    let root = root_of(path).ok_or("This file isn't in a git repository.")?;
    let rel = relative(&root, path).ok_or("This file isn't in a git repository.")?;
    if git(&root, &["rev-parse", "--verify", "-q", "HEAD"]).is_none() {
        return Ok(None); // no commits yet
    }
    let spec = format!("HEAD:{rel}");
    match git(&root, &["cat-file", "-e", &spec]) {
        // Not in the commit, or in a partial clone perhaps only not here.
        None => match not_fetched(&root, &format!("show \"{spec}\"")) {
            Some(why) if git(&root, &["ls-tree", "HEAD", "--", &rel]).is_none_or(|o| !o.is_empty()) => Err(why),
            _ => Ok(None),
        },
        Some(_) => git(&root, &["show", &spec])
            .map(|b| Some(plain(&String::from_utf8_lossy(&b)).into_owned()))
            .ok_or_else(|| "Git couldn't read the last commit.".into()),
    }
}

/// `path` relative to `root`, with forward slashes (resolving links).
fn relative(root: &Path, path: &Path) -> Option<String> {
    let root = root.canonicalize().ok()?;
    let path = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    let rel = path.strip_prefix(&root).ok()?;
    Some(rel.components().map(|c| c.as_os_str().to_string_lossy().to_string()).collect::<Vec<_>>().join("/"))
}

/// Keeps the open folder's repository state, read in the background.
#[derive(Default)]
pub struct Watcher {
    /// What it was asked to look at (the folder, else the document).
    target: Option<PathBuf>,
    pub repo: Option<Repo>,
    pending: Option<Receiver<Option<Repo>>>,
    /// A read for the current target has finished (so `repo: None` means it
    /// isn't a repository, not that it's still loading).
    pub checked: bool,
    last: Option<Instant>,
    /// Read again as soon as possible.
    dirty: bool,
}

impl Watcher {
    /// Looks at `target`; reads again when it changes, after `refresh`, and
    /// every few seconds.
    pub fn update(&mut self, ctx: &eframe::egui::Context, target: Option<&Path>) {
        if let Some(rx) = &self.pending {
            if let Ok(r) = rx.try_recv() {
                self.repo = r;
                self.pending = None;
                self.checked = true;
            }
        }
        if self.target.as_deref() != target {
            self.target = target.map(Path::to_path_buf);
            self.repo = None;
            self.checked = false;
            self.dirty = true;
            // A read for the old target may still arrive: ignore it.
            self.pending = None;
        }
        let Some(t) = self.target.clone() else { return };
        let due = self.dirty || self.last.is_none_or(|l| l.elapsed() > Duration::from_secs(4));
        if due && self.pending.is_none() && program().is_some() {
            self.dirty = false;
            self.last = Some(Instant::now());
            let (tx, rx) = mpsc::channel();
            let c = ctx.clone();
            std::thread::spawn(move || {
                let r = root_of(&t).and_then(|root| read(&root)).map(|mut repo| {
                    // Git names files by their real path; the sidebar by the
                    // folder as it was opened (which may go through a link).
                    let folder = if t.is_dir() { t.clone() } else { t.parent().map(Path::to_path_buf).unwrap_or_default() };
                    if let Ok(real) = folder.canonicalize() {
                        if real != folder {
                            let extra: Vec<(PathBuf, Mark)> = repo
                                .marks
                                .iter()
                                .filter_map(|(p, m)| p.strip_prefix(&real).ok().map(|rest| (folder.join(rest), *m)))
                                .collect();
                            repo.marks.extend(extra);
                        }
                    }
                    repo
                });
                let _ = tx.send(r);
                c.request_repaint();
            });
            self.pending = Some(rx);
        }
        ctx.request_repaint_after(Duration::from_secs(4));
    }

    /// Read again soon (after a save, for example).
    pub fn refresh(&mut self) {
        self.dirty = true;
    }

    /// A read is under way or about to start.
    pub fn reading(&self) -> bool {
        self.pending.is_some() || (self.dirty && self.target.is_some())
    }

    /// Read again now, ignoring a read already under way (after switching
    /// branches, which that read may have missed).
    pub fn reload(&mut self) {
        self.pending = None;
        self.dirty = true;
    }

    /// The mark for a file, if it has changed.
    pub fn mark(&self, path: &Path) -> Option<Mark> {
        self.repo.as_ref()?.marks.get(path).copied()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_lines_become_marks() {
        let root = Path::new("/r");
        let out = b" M notes.md\0?? new.md\0A  added.md\0R  renamed.md\0old.md\0 D gone.md\0UU clash.md\0AA both.md\0";
        let m = parse_status(root, out);
        assert_eq!(m.get(Path::new("/r/notes.md")), Some(&Mark::Modified));
        assert_eq!(m.get(Path::new("/r/new.md")), Some(&Mark::New));
        assert_eq!(m.get(Path::new("/r/added.md")), Some(&Mark::New));
        assert_eq!(m.get(Path::new("/r/renamed.md")), Some(&Mark::Modified));
        assert_eq!(m.get(Path::new("/r/old.md")), None, "a rename's old name is skipped");
        assert_eq!(m.get(Path::new("/r/gone.md")), None);
        assert_eq!(m.get(Path::new("/r/clash.md")), Some(&Mark::Conflict));
        assert_eq!(m.get(Path::new("/r/both.md")), Some(&Mark::Conflict), "added on both sides is a conflict");
    }

    #[test]
    fn log_records_and_clone_names() {
        let out = "\u{1e}aaa\u{1f}a1\u{1f}Sam\u{1f}2026-12-01 10:00\u{1f}Second\n\nnew.md\n\u{1e}bbb\u{1f}b2\u{1f}Sam\u{1f}2026-11-30 09:00\u{1f}First\n\nold.md\n";
        let c = parse_log(out, "new.md");
        assert_eq!(c.len(), 2);
        assert_eq!((c[0].short.as_str(), c[0].subject.as_str(), c[0].path.as_str()), ("a1", "Second", "new.md"));
        assert_eq!(c[1].path, "old.md", "a rename's older path");
        assert_eq!(clone_name("https://github.com/cwoodruff/markcraft.git").as_deref(), Some("markcraft"));
        assert_eq!(clone_name("git@github.com:me/notes").as_deref(), Some("notes"));
        assert_eq!(clone_name("https://github.com/me/site/").as_deref(), Some("site"));
    }

    #[test]
    fn reads_a_new_repository() {
        if program().is_none() {
            return;
        }
        // `init` follows this computer's init.defaultBranch, so the test runs again in a process of
        // its own where git has no settings (setting that here would affect the other tests).
        if std::env::var_os("MARKCRAFT_TEST_PLAIN_GIT").is_none() {
            let config = std::env::temp_dir().join(format!("markcraft-git-new-{}.config", std::process::id()));
            std::fs::write(&config, "").unwrap();
            let out = Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "git::tests::reads_a_new_repository"])
                .env("MARKCRAFT_TEST_PLAIN_GIT", "1")
                .env("GIT_CONFIG_GLOBAL", &config)
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .output()
                .unwrap();
            let _ = std::fs::remove_file(&config);
            let said = String::from_utf8_lossy(&out.stdout);
            assert!(out.status.success() && said.contains("1 passed"), "{said}{}", String::from_utf8_lossy(&out.stderr));
            return;
        }
        let dir = std::env::temp_dir().join(format!("markcraft-git-new-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("hello.md"), "# Hello\n").unwrap();
        assert!(root_of(&dir.join("hello.md")).is_none(), "not a repository yet");
        init(&dir).unwrap();
        let root = root_of(&dir.join("hello.md")).expect("a repository now");
        let repo = read(&root).expect("a repository with no commits can be read");
        assert_eq!(repo.branch, "main");
        assert_eq!(repo.changes.len(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A console window would take the letters being typed. MarkCraft has no
    /// console of its own, and neither has this test's second process; the
    /// third one, which git starts, says whether git was given a window.
    /// Fetching from a remote keeps its window: ssh asks for a password there.
    #[cfg(windows)]
    #[test]
    fn only_git_that_may_ask_has_a_window() {
        use std::os::windows::process::CommandExt;
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn GetConsoleWindow() -> *mut std::ffi::c_void;
        }
        #[link(name = "user32")]
        unsafe extern "system" {
            fn IsWindowVisible(window: *mut std::ffi::c_void) -> i32;
        }
        const DETACHED_PROCESS: u32 = 0x8;
        const STEP: &str = "MARKCRAFT_TEST_GIT_WINDOW";
        let me = std::env::current_exe().unwrap();
        let args = ["--exact", "git::tests::only_git_that_may_ask_has_a_window", "--nocapture"];
        match std::env::var(STEP).as_deref() {
            Err(_) => {
                if program().is_none() {
                    assert!(std::env::var_os("CI").is_none(), "git is needed for this test");
                    eprintln!("NOT TESTED: git isn't installed");
                    return;
                }
                let out = Command::new(&me).args(args).env(STEP, "app").env("GIT_SSH_VARIANT", "simple").creation_flags(DETACHED_PROCESS).output().unwrap();
                let said = String::from_utf8_lossy(&out.stdout);
                assert!(said.contains("console window: "), "git didn't run the check: {said}{}", String::from_utf8_lossy(&out.stderr));
                assert!(said.contains("reading: console window: hidden"), "git opened a window: {said}");
                assert!(said.contains("cloning: console window: shown"), "ssh couldn't ask for a password: {said}");
            }
            Ok("app") => {
                let probe = format!("{STEP}=git '{}' {}", me.display().to_string().replace('\\', "/"), args.join(" "));
                let alias = format!("alias.probe=!{probe}");
                let out = git(&std::env::temp_dir(), &["-c", &alias, "probe"]).expect("git runs the check");
                let line = |s: &str| s.lines().find_map(|l| l.find("console window: ").map(|i| l[i..].to_string())).unwrap_or_else(|| s.to_string());
                println!("reading: {}", line(&String::from_utf8_lossy(&out)));
                // Its "ssh" is the check, so this clone always fails.
                let to = std::env::temp_dir().join(format!("markcraft-window-{}", std::process::id()));
                std::fs::create_dir_all(&to).unwrap();
                // SAFETY: this process runs only this test.
                unsafe { std::env::set_var("GIT_SSH_COMMAND", &probe) };
                let e = clone("ssh://example.invalid/a.git", &to).unwrap_err();
                let _ = std::fs::remove_dir_all(&to);
                println!("cloning: {}", line(&e));
            }
            Ok(_) => {
                // SAFETY: both take no pointers but the window just returned, which may be null.
                let shown = unsafe { IsWindowVisible(GetConsoleWindow()) } != 0;
                let said = format!("console window: {}", if shown { "shown" } else { "hidden" });
                println!("{said}");
                eprintln!("{said}");
            }
        }
    }

    /// Its "ssh" only notes that it was called: a real one could wait unseen
    /// for a password. (It's set for a second process, as in the test above.)
    #[test]
    fn a_partial_clone_is_read_without_fetching() {
        if program().is_none() {
            assert!(std::env::var_os("CI").is_none(), "git is needed for this test");
            eprintln!("NOT TESTED: git isn't installed");
            return;
        }
        const CALLED: &str = "MARKCRAFT_TEST_SSH_CALLED";
        let slashes = |p: &Path| p.display().to_string().replace('\\', "/");
        let Some(called) = std::env::var_os(CALLED).map(PathBuf::from) else {
            let dir = std::env::temp_dir().join(format!("markcraft-git-partial-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join("ssh.sh"), format!("echo called >> \"${CALLED}\"\nexit 1\n")).unwrap();
            let out = Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "git::tests::a_partial_clone_is_read_without_fetching"])
                .env(CALLED, slashes(&dir.join("called")))
                .env("GIT_SSH_COMMAND", format!("sh '{}'", slashes(&dir.join("ssh.sh"))))
                .output()
                .unwrap();
            let _ = std::fs::remove_dir_all(&dir);
            let said = String::from_utf8_lossy(&out.stdout);
            assert!(out.status.success() && said.contains("1 passed"), "{said}{}", String::from_utf8_lossy(&out.stderr));
            return;
        };
        let dir = called.parent().unwrap().to_path_buf();
        let source = dir.join("source");
        std::fs::create_dir_all(source.join("d")).unwrap();
        let try_git = |at: &Path, args: &[&str]| {
            Command::new(program().unwrap())
                .arg("-C")
                .arg(at)
                .args(["-c", "user.name=Test", "-c", "user.email=test@example.com", "-c", "commit.gpgsign=false", "-c", "core.autocrlf=false"])
                .args(args)
                .output()
                .unwrap()
        };
        let git_ok = |at: &Path, args: &[&str]| {
            let out = try_git(at, args);
            assert!(out.status.success(), "{args:?}: {}", String::from_utf8_lossy(&out.stderr));
            String::from_utf8_lossy(&out.stdout).trim().to_string()
        };
        let lines = |n: usize| (1..=n).map(|i| format!("line {i}\n")).collect::<String>();
        git_ok(&source, &["init", "-q", "-b", "main"]);
        git_ok(&source, &["config", "uploadpack.allowFilter", "true"]);
        git_ok(&source, &["config", "uploadpack.allowAnySHA1InWant", "true"]);
        std::fs::write(source.join("d/old.md"), lines(40)).unwrap();
        git_ok(&source, &["add", "."]);
        git_ok(&source, &["commit", "-q", "-m", "first"]);
        git_ok(&source, &["mv", "d/old.md", "d/new.md"]);
        std::fs::write(source.join("d/new.md"), lines(42)).unwrap();
        git_ok(&source, &["commit", "-q", "-a", "-m", "renamed"]);
        let first = git_ok(&source, &["rev-parse", "HEAD~1"]);
        let url = format!("file://{}{}", if cfg!(windows) { "/" } else { "" }, slashes(&source));
        for filter in ["blob:none", "tree:0"] {
            let repo = dir.join(filter.replace(':', "-"));
            git_ok(&dir, &["clone", "-q", "--no-checkout", &format!("--filter={filter}"), &url, &slashes(&repo)]);
            git_ok(&repo, &["reset", "-q"]); // the names, still without the text
            git_ok(&repo, &["remote", "set-url", "origin", "ssh://example.invalid/source"]);
            // A staged rename, which needs the old text to be recognised.
            std::fs::create_dir_all(repo.join("d")).unwrap();
            std::fs::write(repo.join("d/newer.md"), lines(43)).unwrap();
            git_ok(&repo, &["add", "d/newer.md"]);
            git_ok(&repo, &["rm", "-q", "--cached", "d/new.md"]);

            let changes = read(&repo).expect("still a repository").changes;
            let changes: Vec<(&str, Kind)> = changes.iter().map(|c| (c.rel.as_str(), c.kind)).collect();
            assert_eq!(changes, [("d/new.md", Kind::Deleted), ("d/newer.md", Kind::New)], "{filter}");
            std::fs::write(repo.join("d/new.md"), "mine\n").unwrap();
            let partial = |e: String| assert!(e.contains("partial clone"), "{filter}: {e}");
            partial(file_history(&repo.join("d/new.md")).unwrap_err());
            let old = Commit { hash: first.clone(), short: String::new(), author: String::new(), date: String::new(), subject: String::new(), path: "d/old.md".into() };
            partial(text_at(&repo, &old).unwrap_err());
            partial(head_text(&repo.join("d/new.md")).unwrap_err());
            assert_eq!(head_text(&repo.join("d/newer.md")), Ok(None), "{filter}: it isn't in the commit");
            let changed = [Change { path: repo.join("d/new.md"), rel: "d/new.md".into(), from: None, kind: Kind::Modified }];
            let diff = diff_text(&repo, &changed, 10_000);
            assert!(diff.contains("isn't on this computer: d/new.md"), "{filter}: {diff}");
            assert!(!called.exists(), "{filter}: git tried to fetch");
            // Without the guard it does.
            assert!(!try_git(&repo, &["show", &format!("{first}:d/old.md")]).status.success());
            assert!(called.exists(), "{filter}: the check doesn't work");
            std::fs::remove_file(&called).unwrap();
        }
    }

    #[test]
    fn status_lines_become_changes() {
        let root = Path::new("/r");
        let out = b" M b.md\0?? a.md\0R  new.md\0old.md\0 D gone.md\0";
        let c = parse_changes(root, out);
        let v: Vec<(&str, Kind, Option<&str>)> = c.iter().map(|c| (c.rel.as_str(), c.kind, c.from.as_deref())).collect();
        assert_eq!(v, [("a.md", Kind::New, None), ("b.md", Kind::Modified, None), ("gone.md", Kind::Deleted, None), ("new.md", Kind::Renamed, Some("old.md"))]);
    }

    #[test]
    fn reads_a_real_repository() {
        if program().is_none() {
            return;
        }
        let dir = std::env::temp_dir().join(format!("markcraft-git-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let run = |args: &[&str]| {
            Command::new(program().unwrap()).arg("-C").arg(&dir).args(args).stdout(Stdio::null()).stderr(Stdio::null()).status().unwrap()
        };
        run(&["init", "-q", "-b", "main"]);
        // Git for Windows usually turns line endings into CRLF; here files come back as committed.
        run(&["config", "core.autocrlf", "false"]);
        std::fs::write(dir.join("a.md"), "one\ntwo\n").unwrap();
        run(&["add", "a.md"]);
        run(&["-c", "user.name=Test", "-c", "user.email=test@example.com", "commit", "-q", "-m", "first"]);
        std::fs::write(dir.join("a.md"), "one\nTWO\n").unwrap();
        std::fs::write(dir.join("b.md"), "new\n").unwrap();
        let repo = read(&root_of(&dir).unwrap()).unwrap();
        assert_eq!(repo.branch, "main");
        let mark = |n: &str| repo.marks.iter().find(|(p, _)| p.ends_with(n)).map(|(_, m)| *m);
        assert_eq!((mark("a.md"), mark("b.md")), (Some(Mark::Modified), Some(Mark::New)));
        assert_eq!(head_text(&dir.join("a.md")).unwrap().as_deref(), Some("one\ntwo\n"));
        assert_eq!(head_text(&dir.join("b.md")).unwrap(), None);
        assert!(diff_text(&repo.root, &repo.changes, 10_000).contains("+TWO"));
        // Commit only a.md, then discard nothing else: b.md stays new.
        let only_a: Vec<Change> = repo.changes.iter().filter(|c| c.rel == "a.md").cloned().collect();
        let msg = commit(&repo.root, &only_a, "Change a");
        if msg.as_ref().is_err_and(|e| e.contains("name and e-mail")) {
            let _ = std::fs::remove_dir_all(&dir);
            return; // this computer has no git identity set
        }
        msg.unwrap();
        let after = read(&repo.root).unwrap();
        assert_eq!(after.changes.iter().map(|c| c.rel.as_str()).collect::<Vec<_>>(), ["b.md"]);
        // History, an older version, branches.
        let (_, hist) = file_history(&dir.join("a.md")).unwrap();
        assert_eq!(hist.iter().map(|c| c.subject.as_str()).collect::<Vec<_>>(), ["Change a", "first"]);
        assert_eq!(text_at(&repo.root, &hist[1]).unwrap(), "one\ntwo\n");
        create_branch(&repo.root, "idea").unwrap();
        assert!(create_branch(&repo.root, "bad name").is_err());
        let r2 = read(&repo.root).unwrap();
        assert_eq!((r2.branch.as_str(), r2.branches.clone()), ("idea", vec!["idea".to_string(), "main".to_string()]));
        switch(&repo.root, "main").unwrap();
        // Discarding a modified file brings back the committed text.
        std::fs::write(dir.join("a.md"), "scribble\n").unwrap();
        let a = read(&repo.root).unwrap().changes.into_iter().filter(|c| c.rel == "a.md").collect::<Vec<_>>();
        discard(&repo.root, &a).unwrap();
        assert_eq!(std::fs::read_to_string(dir.join("a.md")).unwrap(), "one\nTWO\n");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A repository with a.md, b.md and c.md committed.
    fn three_files(name: &str) -> Option<PathBuf> {
        program()?;
        let dir = std::env::temp_dir().join(format!("markcraft-discard-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        for args in [&["init", "-q", "-b", "main"][..], &["config", "core.autocrlf", "false"]] {
            run(&dir, args).unwrap();
        }
        for f in ["a.md", "b.md", "c.md"] {
            std::fs::write(dir.join(f), format!("{f}\n2\n3\n4\n5\n6\n")).unwrap();
        }
        run(&dir, &["add", "."]).unwrap();
        run(&dir, &["-c", "user.name=Test", "-c", "user.email=test@example.com", "commit", "-q", "-m", "first"]).unwrap();
        root_of(&dir)
    }

    fn changes(root: &Path) -> Vec<Change> {
        read(root).unwrap().changes
    }

    #[test]
    fn discarded_new_files_go_to_the_trash_and_the_rest_comes_back() {
        let Some(root) = three_files("all") else { return };
        let trashed = std::cell::RefCell::new(Vec::new());
        let put = |p: &Path| {
            let text = std::fs::read_to_string(p).unwrap();
            trashed.borrow_mut().push((p.strip_prefix(&root).unwrap().to_string_lossy().replace('\\', "/"), text));
            std::fs::remove_file(p).map_err(|e| e.to_string())
        };
        let write = |f: &str, text: &str| {
            std::fs::create_dir_all(root.join(f).parent().unwrap()).unwrap();
            std::fs::write(root.join(f), text).unwrap();
        };
        let git = |args: &[&str]| run(&root, args).unwrap();
        // Renamed and then edited (RM), added and then edited (AM), added,
        // `git add -N`, untracked in a folder, deleted, and a new folder and
        // file with the name of an old one.
        git(&["mv", "a.md", "moved.md"]);
        write("moved.md", "a.md\n2\n3\n4\n5\n6\nmine\n");
        for f in ["am.md", "staged.md", "[bc].md"] {
            write(f, "first");
            git(&["add", "--", &format!(":(literal){f}")]);
        }
        write("am.md", "edited");
        write("later.md", "later");
        git(&["add", "-N", "later.md"]);
        write("folder/x.md", "x");
        write("folder/y.md", "y");
        std::fs::remove_file(root.join("b.md")).unwrap();
        write("b.md/new.md", "new");
        let list = changes(&root);
        assert_eq!(to_trash(&list, "Bin"), ["The 7 new files go to the Bin.", "The renamed file goes to the Bin, and the file comes back under its old name."]);
        discard_to(&root, &list, &put).unwrap();
        assert_eq!(changes(&root), []);
        for f in ["a.md", "b.md", "c.md"] {
            assert_eq!(std::fs::read_to_string(root.join(f)).unwrap(), format!("{f}\n2\n3\n4\n5\n6\n"));
        }
        let mut trashed = trashed.into_inner();
        trashed.sort();
        let want = [
            ("[bc].md", "first"),
            ("am.md", "edited"),
            ("b.md/new.md", "new"),
            ("folder/x.md", "x"),
            ("folder/y.md", "y"),
            ("later.md", "later"),
            ("moved.md", "a.md\n2\n3\n4\n5\n6\nmine\n"),
            ("staged.md", "first"),
        ];
        assert_eq!(trashed.iter().map(|(f, t)| (f.as_str(), t.as_str())).collect::<Vec<_>>(), want);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn what_cant_go_to_the_trash_stays_and_the_others_are_discarded() {
        let Some(root) = three_files("fails") else { return };
        let write = |f: &str, text: &str| std::fs::write(root.join(f), text).unwrap();
        run(&root, &["mv", "a.md", "moved.md"]).unwrap();
        write("moved.md", "a.md\n2\n3\n4\n5\n6\nmine\n");
        write("am.md", "first");
        run(&root, &["add", "am.md"]).unwrap();
        write("am.md", "edited");
        // A new folder where a deleted file was: putting that back would delete it.
        std::fs::remove_file(root.join("b.md")).unwrap();
        std::fs::create_dir(root.join("b.md")).unwrap();
        write("b.md/new.md", "new");
        write("c.md", "scribble");
        let before = changes(&root);
        let status = || run(&root, &["status", "--porcelain", "-uall"]).unwrap();
        let was = status();
        let e = discard_to(&root, &before, &|p| Err(format!("no {}", p.file_name().unwrap().to_string_lossy()))).unwrap_err();
        assert_eq!(status(), was.replace("\n M c.md", ""), "c.md alone is discarded");
        assert_eq!(std::fs::read_to_string(root.join("c.md")).unwrap(), "c.md\n2\n3\n4\n5\n6\n");
        for (f, text) in [("am.md", "edited"), ("b.md/new.md", "new"), ("moved.md", "a.md\n2\n3\n4\n5\n6\nmine\n")] {
            assert_eq!(std::fs::read_to_string(root.join(f)).unwrap(), text);
        }
        let mut kept = e.kept.clone();
        kept.sort();
        assert_eq!(kept, ["am.md", "b.md", "b.md/new.md", "moved.md"].map(|f| root.join(f)));
        for said in ["no am.md", "no new.md", "no moved.md", "“b.md” wasn't put back", "The other changes were discarded."] {
            assert!(e.why.contains(said), "{said}: {}", e.why);
        }

        // A new file with a renamed one's old name isn't overwritten either.
        write("a.md", "another");
        let moved: Vec<Change> = changes(&root).into_iter().filter(|c| c.rel == "moved.md").collect();
        let e = discard_to(&root, &moved, &|p| std::fs::remove_file(p).map_err(|e| e.to_string())).unwrap_err();
        assert!(e.why.contains("“a.md” wasn't put back") && e.kept.is_empty(), "{e:?}");
        assert_eq!(std::fs::read_to_string(root.join("a.md")).unwrap(), "another");

        // Git's own error is told.
        write(".git/index.lock", "");
        let e = discard_to(&root, &[Change { path: root.join("am.md"), rel: "am.md".into(), from: None, kind: Kind::New }], &|_| Ok(())).unwrap_err();
        assert!(e.why.contains("index.lock"), "{e:?}");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Git's "d" is also the files of a folder d.
    #[test]
    fn a_new_file_with_the_name_of_a_deleted_folder_is_discarded_alone() {
        let Some(root) = three_files("folder") else { return };
        let write = |f: &str, text: &str| std::fs::write(root.join(f), text).unwrap();
        let commit = ["-c", "user.name=Test", "-c", "user.email=test@example.com", "commit", "-q", "-m", "more"];
        std::fs::create_dir(root.join("d")).unwrap();
        write("d/x.md", "x");
        run(&root, &["add", "."]).unwrap();
        run(&root, &commit).unwrap();
        let put = |p: &Path| std::fs::remove_file(p).map_err(|e| e.to_string());
        for staged in [false, true] {
            std::fs::remove_dir_all(root.join("d")).unwrap();
            write("d", "a file now");
            write("s.md", "staged");
            run(&root, &["add", "s.md"]).unwrap();
            if staged {
                run(&root, &["add", "-A"]).unwrap();
            }
            // Without the folder's own file, which stays deleted.
            let some: Vec<Change> = changes(&root).into_iter().filter(|c| c.rel != "d/x.md").collect();
            assert_eq!(some.iter().map(|c| c.rel.as_str()).collect::<Vec<_>>(), ["d", "s.md"]);
            discard_to(&root, &some, &put).unwrap();
            let left = changes(&root);
            assert_eq!(left.iter().map(|c| (c.rel.as_str(), c.kind)).collect::<Vec<_>>(), [("d/x.md", Kind::Deleted)]);
            // And all of it.
            write("d", "a file now");
            discard_to(&root, &changes(&root), &put).unwrap();
            assert_eq!(changes(&root), []);
            assert_eq!(std::fs::read_to_string(root.join("d/x.md")).unwrap(), "x");
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn files_that_are_gone_already_arent_said_to_go_to_the_trash() {
        let Some(root) = three_files("gone") else { return };
        for f in ["n1.md", "n2.md"] {
            std::fs::write(root.join(f), f).unwrap();
        }
        run(&root, &["add", "."]).unwrap();
        run(&root, &["mv", "a.md", "moved.md"]).unwrap();
        std::fs::remove_file(root.join("n1.md")).unwrap();
        std::fs::remove_file(root.join("moved.md")).unwrap();
        let list = changes(&root);
        assert_eq!(list.len(), 3, "{list:?}");
        assert_eq!(to_trash(&list, "Bin"), ["The new file goes to the Bin.", "The renamed file is gone already. It comes back under its old name."]);
        discard_to(&root, &list, &|p| std::fs::remove_file(p).map_err(|e| e.to_string())).unwrap();
        assert_eq!(changes(&root), []);
        // A repository inside this one goes whole.
        std::fs::create_dir(root.join("inner")).unwrap();
        run(&root.join("inner"), &["init", "-q"]).unwrap();
        std::fs::write(root.join("inner/x.md"), "x").unwrap();
        discard_to(&root, &changes(&root), &|p| std::fs::remove_dir_all(p).map_err(|e| e.to_string())).unwrap();
        assert_eq!(changes(&root), []);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_rename_git_was_only_told_about_has_its_old_name() {
        let out = b" R new.md\0old.md\0 A n.md\0";
        let v: Vec<_> = parse_changes(Path::new("/r"), out).into_iter().map(|c| (c.rel, c.kind, c.from)).collect();
        assert_eq!(v, [("n.md".into(), Kind::New, None), ("new.md".into(), Kind::Renamed, Some("old.md".into()))]);
        assert_eq!(parse_status(Path::new("/r"), out).len(), 2);
    }
}
