//! Tab completion for the `:` command line: command names, and the paths of
//! `:e`, `:argadd`, `:argdelete` and `:cd`. It behaves as vim's
//! `wildmode=longest:full`.
//!
//! [`candidates`] is the pure part: what a path on the line could become,
//! given a [`Lister`]. [`Completer`] is the state beside a [`LineEditor`]. It
//! reads directories on a worker thread, so a stalled mount never blocks the
//! window, and drops an answer that arrives after the line has changed.

pub mod popup;

use super::command::{
    LineContext, LineEditor, PathKind, command_names, line_context, path_argument,
};
use crate::{paths::expand_home, window::TICK_INTERVAL};
use limpid_core::recent::is_openable;
use std::{
    path::{Path, PathBuf, is_separator},
    sync::{
        Arc, LazyLock,
        atomic::{AtomicUsize, Ordering},
        mpsc::{Receiver, TryRecvError, channel},
    },
    time::{Duration, Instant},
};

/// Most entries read from one directory.
pub const ENTRY_LIMIT: usize = 10_000;
/// Most directory reads running at once in the process. A read of a stalled
/// mount may never end, and each holds a thread.
const READER_LIMIT: usize = 4;
/// How long a read may take before the line says it is reading.
const READING_NOTICE_AFTER: Duration = Duration::from_millis(250);
/// A read slower than this is looked for less often, so a stalled mount does
/// not keep the window awake.
const SLOW_READ_AFTER: Duration = Duration::from_secs(2);
const SLOW_READ_PERIOD: Duration = Duration::from_millis(250);

const NO_MATCHES: &str = "no matches";
const NO_MATCHES_READ: &str = "no matches among the entries read";
const READING: &str = "reading the directory…";
const BUSY: &str = "still reading other directories";

/// Where the paths on a line are resolved from, the same way the commands
/// themselves resolve them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PathBase {
    /// The window's working directory.
    pub cwd: PathBuf,
    /// The page shown: `:e` and the argument commands look beside it for what
    /// `cwd` lacks.
    pub beside: Option<PathBuf>,
    pub home: Option<PathBuf>,
}

impl PathBase {
    pub fn new(cwd: &Path, beside: Option<&Path>) -> Self {
        Self {
            cwd: cwd.to_path_buf(),
            beside: beside.map(Path::to_path_buf),
            home: limpid_platform::dirs::home(),
        }
    }

    /// The directories that hold the candidates for `typed`, the path up to
    /// its last separator. A name in an earlier one hides it in a later one.
    fn directories(&self, typed: &str, kind: PathKind) -> Vec<PathBuf> {
        let path = expand_home(typed, self.home.as_deref());
        if path.is_absolute() {
            return vec![path];
        }
        let mut directories = vec![self.cwd.join(&path)];
        let beside = self.beside.as_deref().and_then(Path::parent);
        if let (PathKind::File, Some(beside)) = (kind, beside)
            && beside != self.cwd
        {
            directories.push(beside.join(&path));
        }
        directories
    }
}

/// An entry of a directory, its symlinks followed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub name: String,
    pub is_dir: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Listing {
    pub entries: Vec<Entry>,
    /// The directory holds more entries than were read.
    pub truncated: bool,
}

/// Reads directories. Both calls may block for as long as a mount does.
pub trait Lister: Send + Sync {
    /// The files and directories in `dir` whose names are `wanted`, from its
    /// first `limit` entries. A directory that cannot be read has none.
    fn list(&self, dir: &Path, limit: usize, wanted: &dyn Fn(&str) -> bool) -> Listing;
    fn exists(&self, path: &Path) -> bool;
}

pub struct FsLister;

impl Lister for FsLister {
    fn list(&self, dir: &Path, limit: usize, wanted: &dyn Fn(&str) -> bool) -> Listing {
        let mut listing = Listing::default();
        let Ok(entries) = std::fs::read_dir(dir) else {
            return listing;
        };
        for (at, entry) in entries.enumerate() {
            if at >= limit {
                listing.truncated = true;
                break;
            }
            let Ok(entry) = entry else {
                continue;
            };
            let Ok(name) = entry.file_name().into_string() else {
                continue;
            };
            // Asked first: the rest may cost a round trip on a network mount.
            if !wanted(&name) {
                continue;
            }
            let Ok(mut kind) = entry.file_type() else {
                continue;
            };
            if kind.is_symlink() {
                let Ok(target) = std::fs::metadata(entry.path()) else {
                    continue;
                };
                kind = target.file_type();
            }
            // Opening a pipe or a device would hang.
            if kind.is_dir() || kind.is_file() {
                listing.entries.push(Entry {
                    name,
                    is_dir: kind.is_dir(),
                });
            }
        }
        listing
    }

    fn exists(&self, path: &Path) -> bool {
        path.exists()
    }
}

/// What the end of a line could become.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Found {
    /// Replacements for the last component, directories with a `/`.
    pub names: Vec<String>,
    pub truncated: bool,
}

/// A path to complete: everything the worker needs.
#[derive(Debug, Clone, PartialEq, Eq)]
struct PathRequest {
    line: String,
    /// Where the path and its last component start in `line`.
    argument: usize,
    component: usize,
    kind: PathKind,
    base: PathBase,
}

impl PathRequest {
    fn new(line: &str, argument: usize, kind: PathKind, base: &PathBase) -> Self {
        let component = line[argument..]
            .char_indices()
            .rfind(|(_, character)| is_separator(*character))
            .map_or(argument, |(at, character)| {
                argument + at + character.len_utf8()
            });
        Self {
            line: line.to_owned(),
            argument,
            component,
            kind,
            base: base.clone(),
        }
    }

    fn directory_typed(&self) -> &str {
        &self.line[self.argument..self.component]
    }

    fn component_typed(&self) -> &str {
        &self.line[self.component..]
    }

    /// Whether a line can say `name` and mean it: `parse` trims the argument,
    /// reads `#` and `~` specially, and a line holds no control characters.
    fn can_say(&self, name: &str) -> bool {
        let unprintable = |character: char| {
            character.is_control() || matches!(character, '\u{2028}' | '\u{2029}')
        };
        if name.chars().any(unprintable) {
            return false;
        }
        let path = format!("{}{name}", self.directory_typed());
        let line = format!("{}{path}", &self.line[..self.argument]);
        if path_argument(&line) != Some((self.kind, path.clone())) {
            return false;
        }
        // A directory called `~`, typed bare, would be the home directory.
        let names_home = self.directory_typed().is_empty() && path.starts_with("~/");
        !(names_home && self.base.home.is_some())
    }
}

fn folded(text: &str) -> impl Iterator<Item = char> + '_ {
    text.chars().flat_map(char::to_lowercase)
}

/// Whether `name` starts with `prefix`, case aside. Compared folded character
/// by character, as folding can change a name's length.
fn starts_with_folded(name: &str, prefix: &str) -> bool {
    let mut name = folded(name);
    folded(prefix).all(|character| name.next() == Some(character))
}

/// The `names` that start with `prefix`, else those that do case aside.
fn prefer_exact_case<T>(names: Vec<T>, prefix: &str, name: impl Fn(&T) -> &str) -> Vec<T> {
    let exact = |item: &T| name(item).starts_with(prefix);
    if !names.iter().any(exact) {
        return names;
    }
    names.into_iter().filter(exact).collect()
}

fn sort_key(name: &str) -> (bool, String, &str) {
    (!name.ends_with('/'), folded(name).collect(), name)
}

/// What the path of `request` could become.
fn candidates(request: &PathRequest, lister: &dyn Lister) -> Found {
    let component = request.component_typed();
    let wanted = |name: &str| {
        starts_with_folded(name, component)
            && (component.starts_with('.') || !name.starts_with('.'))
    };
    let mut found = Found::default();
    let directories = request
        .base
        .directories(request.directory_typed(), request.kind);
    for (at, directory) in directories.iter().enumerate() {
        let listing = lister.list(directory, ENTRY_LIMIT, &wanted);
        found.truncated |= listing.truncated;
        for entry in listing.entries {
            let usable = match request.kind {
                PathKind::Directory => entry.is_dir,
                PathKind::File => entry.is_dir || is_openable(Path::new(&entry.name)),
            };
            let name = if entry.is_dir {
                format!("{}/", entry.name)
            } else {
                entry.name.clone()
            };
            if !usable || !wanted(&entry.name) || !request.can_say(&name) {
                continue;
            }
            let hidden = directories[..at]
                .iter()
                .any(|earlier| lister.exists(&earlier.join(&entry.name)));
            if !hidden {
                found.names.push(name);
            }
        }
    }
    // Directory listings leave it out.
    if component == ".." {
        found.names.push("../".to_owned());
    }
    found.names = prefer_exact_case(found.names, component, |name| name.as_str());
    found.names.sort_by(|a, b| sort_key(a).cmp(&sort_key(b)));
    found.names.dedup();
    found
}

/// The command names `word` could become; `extra` are the surface's own.
fn command_candidates(word: &str, extra: &[&'static str]) -> Found {
    let names = command_names()
        .chain(extra.iter().copied())
        .filter(|name| starts_with_folded(name, word))
        .collect();
    let mut names = prefer_exact_case(names, word, |name| name);
    names.sort_by(|a, b| sort_key(a).cmp(&sort_key(b)));
    Found {
        names: names.into_iter().map(str::to_owned).collect(),
        truncated: false,
    }
}

/// The longest text every name starts with.
fn common_prefix(names: &[String]) -> &str {
    let Some((first, rest)) = names.split_first() else {
        return "";
    };
    rest.iter().fold(first.as_str(), |prefix, name| {
        let end = prefix
            .char_indices()
            .zip(name.chars())
            .find(|((_, left), right)| left != right)
            .map_or(prefix.len().min(name.len()), |((at, _), _)| at);
        &prefix[..end]
    })
}

/// A bound on the directory reads running at once, each on its own thread.
#[derive(Clone)]
struct Readers {
    running: Arc<AtomicUsize>,
    limit: usize,
}

/// One running read; dropped when its thread ends, even by a panic.
struct Permit(Arc<AtomicUsize>);

impl Drop for Permit {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

impl Readers {
    fn with_limit(limit: usize) -> Self {
        Self {
            running: Arc::new(AtomicUsize::new(0)),
            limit,
        }
    }

    /// The whole process's, so closing and reopening a picker does not let
    /// more threads pile up.
    fn shared() -> Self {
        static SHARED: LazyLock<Readers> = LazyLock::new(|| Readers::with_limit(READER_LIMIT));
        SHARED.clone()
    }

    /// Answer `request` on a thread, or `None` when too many are running.
    fn start(&self, request: PathRequest, lister: Arc<dyn Lister>) -> Option<Receiver<Found>> {
        self.running
            .fetch_update(Ordering::SeqCst, Ordering::SeqCst, |running| {
                (running < self.limit).then_some(running + 1)
            })
            .ok()?;
        let permit = Permit(self.running.clone());
        let (sender, receiver) = channel();
        std::thread::Builder::new()
            .name("limpid-complete".into())
            .spawn(move || {
                let found = candidates(&request, lister.as_ref());
                drop(permit);
                let _ = sender.send(found);
            })
            .ok()?;
        Some(receiver)
    }
}

struct Reading {
    line: String,
    /// Where the component to replace starts.
    start: usize,
    backward: bool,
    receiver: Receiver<Found>,
    since: Instant,
    /// The line says it is reading.
    told: bool,
}

struct Menu {
    /// The line as completion left it.
    line: String,
    /// The line before the first Tab.
    typed: String,
    start: usize,
    found: Found,
    /// The name on the line; `None` while it is what was typed.
    at: Option<usize>,
    /// Whether Tab put the directory that ends `typed` there.
    typed_placed: bool,
}

impl Menu {
    /// The next name, or the one before. Past either end is what was typed.
    fn step(&mut self, backward: bool) {
        let last = self.found.names.len() - 1;
        self.at = match (self.at, backward) {
            (None, false) => Some(0),
            (None, true) => Some(last),
            (Some(at), false) => (at < last).then_some(at + 1),
            (Some(at), true) => at.checked_sub(1),
        };
        self.line = match self.at {
            Some(at) => format!("{}{}", &self.typed[..self.start], self.found.names[at]),
            None => self.typed.clone(),
        };
    }

    /// Whether the line ends with a directory Tab put there.
    fn placed(&self) -> bool {
        match self.at {
            Some(at) => self.found.names[at].ends_with('/'),
            None => self.typed_placed && self.line == self.typed,
        }
    }

    /// Extend what was typed as far as every name agrees. False when that adds
    /// nothing, or when the names are not all there are.
    fn extend(&mut self) -> bool {
        if self.found.truncated {
            return false;
        }
        let component = &self.typed[self.start..];
        let prefix = common_prefix(&self.found.names);
        // Names that differ in case can agree on less than was typed.
        if prefix == component || !starts_with_folded(prefix, component) {
            return false;
        }
        self.line = format!("{}{prefix}", &self.typed[..self.start]);
        true
    }
}

enum State {
    Idle,
    Reading(Reading),
    Menu(Menu),
    /// A message about `line`, shown until it changes.
    Notice {
        line: String,
        text: &'static str,
    },
}

/// What the popup shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Popup<'a> {
    Notice(&'a str),
    Names {
        names: &'a [String],
        selected: Option<usize>,
        truncated: bool,
    },
}

/// The completion of one command line.
pub struct Completer {
    base: PathBase,
    /// Command names only this line has.
    extra_names: &'static [&'static str],
    lister: Arc<dyn Lister>,
    readers: Readers,
    state: State,
    /// The line, while its last directory's `/` came from Tab rather than
    /// from the user. Outlives the menu, so `/` is accepted after it too.
    placed: Option<String>,
}

impl Default for Completer {
    fn default() -> Self {
        Self {
            base: PathBase::default(),
            extra_names: &[],
            lister: Arc::new(FsLister),
            readers: Readers::shared(),
            state: State::Idle,
            placed: None,
        }
    }
}

impl Completer {
    pub fn with_extra_names(mut self, names: &'static [&'static str]) -> Self {
        self.extra_names = names;
        self
    }

    /// Read directories through `lister` instead of the file system, on
    /// threads of its own.
    #[cfg(test)]
    pub fn with_lister(mut self, lister: Arc<dyn Lister>) -> Self {
        self.lister = lister;
        self.readers = Readers::with_limit(READER_LIMIT);
        self
    }

    pub fn set_base(&mut self, base: PathBase) {
        if self.base != base {
            self.base = base;
            self.reset();
        }
    }

    #[cfg(test)]
    pub fn base(&self) -> &PathBase {
        &self.base
    }

    /// Forget any completion under way, as when the line closes.
    pub fn reset(&mut self) {
        self.state = State::Idle;
        self.placed = None;
    }

    /// Type `text` on `line`. A separator right after a directory Tab put
    /// there accepts the directory, which already ends in one.
    pub fn insert(&mut self, line: &mut LineEditor, text: &str) {
        let mut typed = text.chars();
        let separator = typed.next().is_some_and(is_separator) && typed.next().is_none();
        if separator && self.placed.as_deref() == Some(line.text()) {
            self.reset();
            return;
        }
        line.insert(text);
        self.line_changed(line.text());
    }

    /// The line after a key that was not Tab: an edit ends the completion.
    pub fn line_changed(&mut self, line: &str) {
        if self.line().is_some_and(|own| own != line) {
            self.state = State::Idle;
        }
        if self.placed.as_deref() != Some(line) {
            self.placed = None;
        }
    }

    /// The line the state is about.
    fn line(&self) -> Option<&str> {
        match &self.state {
            State::Idle => None,
            State::Reading(Reading { line, .. })
            | State::Menu(Menu { line, .. })
            | State::Notice { line, .. } => Some(line),
        }
    }

    /// Tab, or Shift-Tab when `backward`.
    pub fn tab(&mut self, line: &mut LineEditor, backward: bool) {
        self.line_changed(line.text());
        match &mut self.state {
            // The answer to the first Tab is on its way.
            State::Reading(reading) => reading.backward = backward,
            State::Menu(menu) => {
                menu.step(backward);
                line.set_text(&menu.line);
                self.placed = menu.placed().then(|| menu.line.clone());
            }
            State::Idle | State::Notice { .. } => self.begin(line, backward),
        }
    }

    fn begin(&mut self, line: &mut LineEditor, backward: bool) {
        self.state = State::Idle;
        let (argument, kind) = match line_context(line.text()) {
            LineContext::Other => return,
            LineContext::Name { start } => {
                let found = command_candidates(&line.text()[start..], self.extra_names);
                return self.settle(line, start, found, backward);
            }
            LineContext::Path { start, kind } => (start, kind),
        };
        if &line.text()[argument..] == "~" && self.base.home.is_some() {
            line.insert("/");
            self.placed = Some(line.text().to_owned());
            return;
        }
        let request = PathRequest::new(line.text(), argument, kind, &self.base);
        let start = request.component;
        self.state = match self.readers.start(request, self.lister.clone()) {
            Some(receiver) => State::Reading(Reading {
                line: line.text().to_owned(),
                start,
                backward,
                receiver,
                since: Instant::now(),
                told: false,
            }),
            None => State::Notice {
                line: line.text().to_owned(),
                text: BUSY,
            },
        };
    }

    /// Put what was found to use on `line`, which has not changed since.
    fn settle(&mut self, line: &mut LineEditor, start: usize, found: Found, backward: bool) {
        let typed = line.text().to_owned();
        self.state = State::Idle;
        if found.names.is_empty() {
            let text = if found.truncated {
                NO_MATCHES_READ
            } else {
                NO_MATCHES
            };
            self.state = State::Notice { line: typed, text };
            return;
        }
        // Not known to be the only one when entries were left unread.
        if let ([only], false) = (found.names.as_slice(), found.truncated) {
            line.set_text(&format!("{}{only}", &typed[..start]));
            self.placed = only.ends_with('/').then(|| line.text().to_owned());
            return;
        }
        let mut menu = Menu {
            typed_placed: self.placed.as_deref() == Some(typed.as_str()),
            line: typed.clone(),
            typed,
            start,
            found,
            at: None,
        };
        if backward || !menu.extend() {
            menu.step(backward);
        }
        line.set_text(&menu.line);
        self.placed = menu.placed().then(|| menu.line.clone());
        self.state = State::Menu(menu);
    }

    /// How long to wait before the next [`Completer::tick`]; `None` while
    /// there is nothing to wait for.
    pub fn tick_period(&self) -> Option<Duration> {
        let State::Reading(reading) = &self.state else {
            return None;
        };
        if reading.since.elapsed() < SLOW_READ_AFTER {
            return Some(TICK_INTERVAL);
        }
        Some(SLOW_READ_PERIOD)
    }

    /// Take the answer of a read that has ended. Returns whether anything
    /// shown changed.
    pub fn tick(&mut self, line: &mut LineEditor) -> bool {
        let State::Reading(reading) = &mut self.state else {
            return false;
        };
        let answer = reading.receiver.try_recv();
        if reading.line != line.text() {
            self.reset();
            return true;
        }
        let (start, backward) = (reading.start, reading.backward);
        match answer {
            Ok(found) => self.settle(line, start, found, backward),
            Err(TryRecvError::Disconnected) => {
                self.settle(line, start, Found::default(), backward);
            }
            Err(TryRecvError::Empty) => {
                let tell = !reading.told && reading.since.elapsed() >= READING_NOTICE_AFTER;
                reading.told |= tell;
                return tell;
            }
        }
        true
    }

    /// What to show above `line`.
    pub fn popup(&self, line: &str) -> Option<Popup<'_>> {
        if self.line() != Some(line) {
            return None;
        }
        match &self.state {
            State::Idle => None,
            State::Reading(reading) => reading.told.then_some(Popup::Notice(READING)),
            State::Notice { text, .. } => Some(Popup::Notice(text)),
            State::Menu(menu) => Some(Popup::Names {
                names: &menu.found.names,
                selected: menu.at,
                truncated: menu.found.truncated,
            }),
        }
    }
}

#[cfg(test)]
mod tests;
