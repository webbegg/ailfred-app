//! The user's memory: what Ailfred remembers about their life, in plain Markdown they can read
//! and edit, in `<app data>/memory/` (`docs/memory.md` is the contract):
//! - `MEMORY.md`, the summary every model gets: short facts as bullets under `## <Topic>`
//!   headings, each `- <fact> (<source>, <YYYY-MM-DD>)`;
//! - `topics/<topic>.md`, longer notes on one topic, read on demand.
//!
//! The folder is owner-only (0700), its files too (0600), each written to `<file>.new` and
//! renamed. A file that can't be read (as UTF-8 text) is never rewritten. pi's extension
//! (`src/pi_setup/memory.js`) writes the same format; this side is for the Claude paths, the
//! later memory pane, and the tests the two share.

use std::io;
use std::path::{Path, PathBuf};

#[cfg(test)]
mod tests;

/// The summary every run gets.
pub const SUMMARY: &str = "MEMORY.md";
/// The folder of longer notes, one file per topic.
pub const TOPICS: &str = "topics";
/// How much of `MEMORY.md` goes into a prompt: cut at a line past this.
pub const CAP: usize = 8 * 1024;
/// The source of a fact the user told.
pub const YOU_SAID: &str = "you said";
/// The topics suggested for a start; none is written until it has a fact.
pub const TOPIC_NAMES: [&str; 6] = ["people", "commitments", "dates", "preferences", "work", "family"];
/// The variable naming the memory folder to pi's extension.
pub const ENV: &str = "AILFRED_MEMORY";

/// The memory folder in the app's data folder (`~/Library/Application Support/<app id>`).
pub fn dir(app_dir: &Path) -> PathBuf {
    app_dir.join("memory")
}

/// `text` on one line, its runs of whitespace (line breaks too) one space.
fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// A heading line's topic: `## <Topic>`.
fn heading_of(line: &str) -> Option<&str> {
    line.strip_prefix("## ").map(str::trim)
}

/// A line that starts a section: `# ` or `## ` (a `### ` stays inside one).
fn starts_section(line: &str) -> bool {
    line.starts_with("# ") || line.starts_with("## ")
}

/// A fact's line: a bullet (`- ` or `* `).
fn is_fact(line: &str) -> bool {
    let line = line.trim_start();
    line.starts_with("- ") || line.starts_with("* ")
}

/// A file's text; None when it isn't there. One that can't be read as UTF-8 text is an error.
fn read(path: &Path) -> io::Result<Option<String>> {
    match std::fs::read_to_string(path) {
        Ok(text) => Ok(Some(text)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(io::Error::new(e.kind(), format!("{} can't be read, so it was left as it is: {e}", path.display()))),
    }
}

/// `text`'s lines (no line ends).
fn lines(text: &str) -> Vec<&str> {
    text.lines().collect()
}

/// `lines` as a file's text: each ended by a line break; none, empty.
fn joined(lines: &[impl AsRef<str>]) -> String {
    lines.iter().map(|l| format!("{}\n", l.as_ref())).collect()
}

/// Makes `dir` owner-only (and its parents), closing up one that's open.
fn ensure_private_dir(dir: &Path) -> io::Result<()> {
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
    std::fs::DirBuilder::new().recursive(true).mode(0o700).create(dir)?;
    if std::fs::metadata(dir)?.permissions().mode() & 0o077 != 0 {
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

/// Writes `text` to `path`, readable by the user only: to `<path>.new`, then renamed over it.
fn write_owner_only(path: &Path, text: &str) -> io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let mut next = path.as_os_str().to_owned();
    next.push(".new");
    let next = PathBuf::from(next);
    let _ = std::fs::remove_file(&next);
    let written = (|| {
        let mut file = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&next)?;
        file.write_all(text.as_bytes())?;
        drop(file);
        std::fs::rename(&next, path)
    })();
    if written.is_err() {
        let _ = std::fs::remove_file(&next);
    }
    written
}

/// A fact's line: `- <fact> (<source>, <date>)`, on one line, its source `you said` when none
/// (parentheses taken out of it). None for an empty fact.
pub fn line(fact: &str, source: Option<&str>, date: &str) -> Option<String> {
    let fact = one_line(fact);
    let fact = fact.strip_prefix("- ").or_else(|| fact.strip_prefix("* ")).unwrap_or(&fact).trim();
    if fact.is_empty() {
        return None;
    }
    let source = one_line(&source.unwrap_or_default().replace(['(', ')'], ""));
    let source = if source.is_empty() { YOU_SAID } else { &source };
    Some(format!("- {fact} ({source}, {date})"))
}

/// The heading `topic` gets: on one line, without leading `#`s, its first letter upper case.
/// None for an empty one.
fn heading(topic: &str) -> Option<String> {
    let topic = one_line(topic);
    let topic = topic.trim_start_matches('#').trim();
    let mut chars = topic.chars();
    let first = chars.next()?;
    Some(first.to_uppercase().chain(chars).collect())
}

/// Adds `fact` (from `source`, on `date`) under `topic`'s heading in `MEMORY.md`, after its last
/// fact; a topic not there yet gets its heading at the end. The line written.
pub fn remember(dir: &Path, topic: &str, fact: &str, source: Option<&str>, date: &str) -> io::Result<String> {
    let refused = |what: &str| io::Error::new(io::ErrorKind::InvalidInput, format!("{what} is empty: nothing was remembered"));
    let heading = heading(topic).ok_or_else(|| refused("The topic"))?;
    let line = line(fact, source, date).ok_or_else(|| refused("The fact"))?;
    let path = dir.join(SUMMARY);
    let text = read(&path)?.unwrap_or_default();
    let mut all: Vec<&str> = lines(&text);
    let wanted = heading.to_lowercase();
    let heading = format!("## {heading}");
    match all.iter().position(|l| heading_of(l).is_some_and(|h| h.to_lowercase() == wanted)) {
        Some(at) => {
            let mut end = all[at + 1..].iter().position(|l| starts_section(l)).map_or(all.len(), |n| at + 1 + n);
            while end > at + 1 && all[end - 1].trim().is_empty() {
                end -= 1;
            }
            all.insert(end, &line);
        }
        None => {
            while all.last().is_some_and(|l| l.trim().is_empty()) {
                all.pop();
            }
            if !all.is_empty() {
                all.push("");
            }
            all.extend([heading.as_str(), &line]);
        }
    }
    ensure_private_dir(dir)?;
    write_owner_only(&path, &joined(&all))?;
    Ok(line)
}

/// Takes every fact matching `query` (any case) out of `MEMORY.md` and the topic files, their
/// headings left; the lines taken out, in order. Nothing is written when any of them can't be
/// read. An empty query matches nothing and is refused.
pub fn forget(dir: &Path, query: &str) -> io::Result<Vec<String>> {
    let query = one_line(query).to_lowercase();
    if query.is_empty() {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "The query is empty: nothing was forgotten"));
    }
    let mut files = vec![dir.join(SUMMARY)];
    files.extend(topic_files(dir));
    let mut texts = Vec::new();
    for path in files {
        if let Some(text) = read(&path)? {
            texts.push((path, text));
        }
    }
    let mut removed = Vec::new();
    for (path, text) in &texts {
        let (gone, kept): (Vec<&str>, Vec<&str>) = lines(text).into_iter().partition(|l| is_fact(l) && l.to_lowercase().contains(&query));
        if gone.is_empty() {
            continue;
        }
        ensure_private_dir(dir)?;
        write_owner_only(path, &joined(&kept))?;
        removed.extend(gone.iter().map(|l| l.trim_end().to_owned()));
    }
    Ok(removed)
}

/// The topic files (`topics/*.md`), by name, with absolute paths.
pub fn topic_files(dir: &Path) -> Vec<PathBuf> {
    let dir = std::path::absolute(dir).unwrap_or_else(|_| dir.to_owned()).join(TOPICS);
    let mut files: Vec<PathBuf> = std::fs::read_dir(&dir)
        .map(|entries| entries.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "md") && p.is_file()).collect())
        .unwrap_or_default();
    files.sort();
    files
}

/// `text` within [`CAP`] bytes, cut after a whole line; whether it was cut.
fn capped(text: &str) -> (&str, bool) {
    if text.len() <= CAP {
        return (text, false);
    }
    let mut end = 0;
    for line in text.split_inclusive('\n') {
        if end + line.len() > CAP {
            break;
        }
        end += line.len();
    }
    (&text[..end], true)
}

/// What a model gets of the memory in `dir`: `MEMORY.md` (within [`CAP`], with a note when cut)
/// and the topic files by absolute path. Empty when there's neither.
pub fn contents(dir: &Path) -> String {
    let summary_path = std::path::absolute(dir).unwrap_or_else(|_| dir.to_owned()).join(SUMMARY);
    let summary = read(&summary_path).ok().flatten().unwrap_or_default();
    let (kept, cut) = capped(&summary);
    let kept = kept.trim_end();
    let topics = topic_files(dir);
    let mut parts = Vec::new();
    if !kept.is_empty() || cut {
        parts.push(format!("{SUMMARY} ({}):\n{kept}", summary_path.display()));
    }
    if cut {
        parts.push(format!("[{SUMMARY} is longer than 8 KiB and was cut here: read it whole for the rest, and keep longer notes in topic files.]"));
    }
    if !topics.is_empty() {
        let list: Vec<String> = topics.iter().map(|p| format!("- {}", p.display())).collect();
        parts.push(format!("Topic files (read one when it may help):\n{}", list.join("\n")));
    }
    parts.join("\n\n")
}

/// Today's local date, `YYYY-MM-DD`.
pub fn today() -> String {
    // SAFETY: `time` with a null pointer only returns the time; `localtime_r` writes into the
    // `tm` it is given, which lives for the call.
    let tm = unsafe {
        let now = libc::time(std::ptr::null_mut());
        let mut tm: libc::tm = std::mem::zeroed();
        libc::localtime_r(&now, &mut tm);
        tm
    };
    format!("{:04}-{:02}-{:02}", tm.tm_year + 1900, tm.tm_mon + 1, tm.tm_mday)
}
