//! The files a turn changed, as they were before it: what `/rewind` puts back.
//!
//! A tool that changes one file says so before and after ([`Touched::before_change`], [`Touched::keep`]). What a shell
//! command will change nobody knows beforehand, so the project is looked at before it ([`Touched::before_command`])
//! and again after it ([`Watch`], when dropped: from any thread, also after the turn that ran it). A file Git has
//! unchanged is only noted by its object, and read from Git if the command changed it; any other is copied before
//! the command, once for as long as it stays the same. Git is only read: not its index, its objects nor its refs are
//! written.
//!
//! The look tells what changed while a command ran, not who changed it. An agent in the background, whose turns are
//! not rewound, says what its tools left each file as ([`Others`]): a file that is so when the command ends is that
//! agent's work and no part of the turn; one that both changed is left as it is, and said. What a command of such an
//! agent changes while one of the turn's runs is not told apart from that one's.
//!
//! The copies are in one file with no name in the system's folder for temporary files: it is gone with the program,
//! however that ends.
//!
//! Not looked at: what Git ignores, submodules and other repositories inside the project, `.git` and `.kleene`;
//! outside Git, hidden folders and those of [`NOT_WALKED`]. What was looked at and could not be kept is said.

use crate::gate::reading::is_read_only;
use crate::paths::{control_path, resolve_existing};
use crate::process;
use crate::sandbox::Sandbox;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs::{self, File, Metadata};
use std::hash::{DefaultHasher, Hasher as _};
use std::io::{self, Read as _, Seek as _, SeekFrom, Write as _};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, mpsc};
use std::time::{Duration, Instant, SystemTime};

mod git;
use git::{Git, names, walk};

/// The largest file copied before a command.
const LARGEST: u64 = 10 << 20;
/// The most copied before one command, the smallest files first, and the most copied in all.
const MOST_AT_ONCE: u64 = 256 << 20;
const MOST_IN_ALL: u64 = 1 << 30;
/// With more files than this no command's changes are kept: in a Git repository, and outside one, where each is copied.
const MOST_IN_GIT: usize = 200_000;
const MOST_WALKED: usize = 50_000;
/// Folders of made files, not looked at outside Git, where nothing says what to ignore.
const NOT_WALKED: &[&str] = &["node_modules", "target", "__pycache__"];
/// How much older than the moment it was made a file's time of birth may be (Linux rounds it down to its clock's tick).
const TICK: Duration = Duration::from_millis(20);
/// How long Git may say nothing before it is stopped: a filter it runs may never end.
const PATIENCE: Duration = Duration::from_secs(if cfg!(test) { 5 } else { 30 });
/// The most files named in what is said.
const MOST_NAMED: usize = 10;

/// A lock taken even when a panic poisoned it.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The files the turn at work changes, for the tools of one agent. Keeps nothing until [`Touched::watch`]: an agent
/// whose turns are not rewound pays nothing for it.
#[derive(Clone, Default)]
pub struct Touched(Arc<Mutex<Kept>>);

/// What an agent's tools keep of the files they change.
#[derive(Default)]
enum Kept {
    #[default]
    Nothing,
    /// As they were before each turn, to be put back.
    Turns(Project),
    /// What they were left as, for the turns of the agent it works beside.
    Noted(Others),
}

/// What the agents whose turns are not rewound left files as, and when: the changes that are theirs, whatever
/// command ran meanwhile.
#[derive(Clone, Default)]
pub struct Others(Arc<Mutex<HashMap<PathBuf, (Instant, State)>>>);

impl Others {
    /// Notes what an agent left `path` as, and when.
    fn left(&self, path: PathBuf) {
        let state = State::of(&path);
        lock(&self.0).insert(path, (Instant::now(), state));
    }

    /// The files they changed since `at`, as they left them.
    fn since(&self, at: Instant) -> HashMap<PathBuf, State> {
        let left = lock(&self.0);
        left.iter()
            .filter(|(_, (when, _))| *when >= at)
            .map(|(path, (_, state))| (path.clone(), state.clone()))
            .collect()
    }
}

/// The project looked at, and the turn at work.
#[derive(Clone)]
struct Project {
    /// The folder as it was given (for Git), and with its links resolved (for the files' names).
    git: Git,
    base: PathBuf,
    copies: Arc<Copies>,
    turn: Arc<Turn>,
    /// The agents at work beside this one.
    others: Others,
}

/// The files one turn changed.
#[derive(Default)]
pub struct Turn(Mutex<Record>);

#[derive(Default)]
struct Record {
    files: BTreeMap<PathBuf, Before>,
    /// What the turn left each of them as, and when it was seen so: one that is something else now was changed since.
    left: HashMap<PathBuf, (Instant, State)>,
    /// The commands still running: what they changed so far is looked up when the turn is rewound.
    running: Vec<Arc<(Project, Look)>>,
}

/// One file before it was changed.
#[derive(Clone)]
struct Before {
    /// When it was so: of two changes the earlier one's counts, in whatever order they ended.
    at: Instant,
    was: Was,
    copies: Arc<Copies>,
    /// A command changed it: its permissions are put back too.
    by_command: bool,
}

#[derive(Clone)]
enum Was {
    Absent,
    /// A folder not there before: removed when nothing is left in it.
    NoFolder,
    File {
        copy: Copy,
        mode: u32,
    },
    Link(PathBuf),
    /// Not kept, and why.
    Unkept(String),
}

/// What a name in the project is at a moment, as far as tells a change of it.
#[derive(Clone, PartialEq)]
pub enum State {
    /// Nothing, or a folder.
    NoFile,
    Link(PathBuf),
    /// Its length, and what its bytes come to.
    File(u64, u64),
    /// Its length and time: too large to read, or it cannot be read.
    Unread(u64, Option<SystemTime>),
}

impl State {
    /// What `path` holds now; a file over `LARGEST` is known by its size and time only.
    fn of(path: &Path) -> State {
        let Ok(meta) = fs::symlink_metadata(path) else { return State::NoFile };
        if meta.is_symlink() {
            return fs::read_link(path).map_or(State::NoFile, State::Link);
        }
        if !meta.is_file() {
            return State::NoFile;
        }
        match (meta.len() <= LARGEST).then(|| fs::read(path)) {
            Some(Ok(bytes)) => State::bytes(&bytes),
            _ => State::Unread(meta.len(), meta.modified().ok()),
        }
    }

    /// A file's content, as its length and hash.
    fn bytes(bytes: &[u8]) -> State {
        let mut hasher = DefaultHasher::new();
        hasher.write(bytes);
        State::File(bytes.len() as u64, hasher.finish())
    }
}

/// Where a file's bytes are among the [`Copies`].
#[derive(Clone, Copy)]
struct Copy {
    at: u64,
    len: u64,
}

/// The bytes of files as they were, for as long as anything refers to them.
#[derive(Default)]
struct Copies {
    /// The file, and where it ends.
    file: Mutex<(Option<File>, u64)>,
    /// The copies made before commands, each good while its file stays the same.
    known: Mutex<HashMap<PathBuf, (Stat, Copy)>>,
    /// One look at a time: a command waits for the first one, begun ahead, instead of copying the same.
    looking: Mutex<()>,
    /// The first look was begun.
    begun: AtomicBool,
    /// The project has too many files: not listed again.
    too_many: AtomicBool,
}

impl Copies {
    /// Keeps a copy of `bytes` in the one temporary file.
    ///
    /// # Errors
    ///
    /// When the copies would take over `MOST_IN_ALL`, or the file cannot be written.
    fn add(&self, bytes: &[u8]) -> io::Result<Copy> {
        let mut kept = lock(&self.file);
        let (at, len) = (kept.1, bytes.len() as u64);
        if at + len > MOST_IN_ALL {
            return Err(io::Error::other("the copies take their most already"));
        }
        if kept.0.is_none() {
            kept.0 = Some(tempfile::tempfile()?);
        }
        let file = kept.0.as_mut().expect("made above");
        file.seek(SeekFrom::Start(at))?;
        file.write_all(bytes)?;
        kept.1 += len;
        Ok(Copy { at, len })
    }

    /// The bytes of a copy kept before.
    ///
    /// # Errors
    ///
    /// When the temporary file cannot be read.
    fn read(&self, copy: Copy) -> io::Result<Vec<u8>> {
        let mut bytes = vec![0; copy.len as usize];
        if let Some(file) = lock(&self.file).0.as_mut() {
            file.seek(SeekFrom::Start(copy.at))?;
            file.read_exact(&mut bytes)?;
        }
        Ok(bytes)
    }
}

/// What tells that a file changed, without reading it.
#[derive(Clone, PartialEq)]
struct Stat {
    link: bool,
    len: u64,
    modified: Option<SystemTime>,
    mode: u32,
    /// The file itself, whatever its name, and when anything of it last changed.
    id: (u64, u64),
    changed: (i64, i64),
}

impl Stat {
    /// Of a file or a link; none of anything else, or when it is not there.
    fn of(path: &Path) -> Option<Stat> {
        let meta = fs::symlink_metadata(path).ok()?;
        if !meta.is_file() && !meta.is_symlink() {
            return None;
        }
        let modified = meta.modified().ok();
        #[cfg(unix)]
        let (id, changed) = {
            use std::os::unix::fs::MetadataExt as _;
            ((meta.dev(), meta.ino()), (meta.ctime(), meta.ctime_nsec()))
        };
        // (Elsewhere a file renamed is known by its length and its time, which a new name does not change.)
        #[cfg(not(unix))]
        let (id, changed) = {
            let since = modified.and_then(|m| m.duration_since(SystemTime::UNIX_EPOCH).ok());
            ((meta.len(), since.map_or(0, |d| d.as_nanos() as u64)), (0, 0))
        };
        Some(Stat { link: meta.is_symlink(), len: meta.len(), modified, mode: mode(&meta), id, changed })
    }

    /// Whether its bytes may differ from the other's, by what does not read them.
    fn looks_like(&self, other: &Stat) -> bool {
        (self.link, self.len, self.modified, self.mode) == (other.link, other.len, other.modified, other.mode)
    }
}

/// The permissions, where files have them as Unix does.
fn mode(meta: &Metadata) -> u32 {
    #[cfg(unix)]
    return std::os::unix::fs::PermissionsExt::mode(&meta.permissions()) & 0o7777;
    #[cfg(not(unix))]
    return u32::from(meta.permissions().readonly());
}

/// The project before a command.
struct Look {
    command: String,
    at: Instant,
    began: SystemTime,
    /// Listed by Git, else by walking the folder.
    git: bool,
    /// What Git's settings say of how it writes files.
    filters: Option<Vec<u8>>,
    files: HashMap<PathBuf, (Stat, Source)>,
}

/// Where a file's bytes before the command are.
enum Source {
    /// In Git, under this name.
    Git(Box<str>),
    Copy(Copy),
    Link(PathBuf),
    Unkept(String),
}

impl Touched {
    /// Keeps what the tools change in `root` from now on.
    /// (`sandbox`: that of the commands.)
    pub fn watch(&self, root: &Path, sandbox: Option<Sandbox>) {
        let base = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
        let git = Git { root: root.to_path_buf(), sandbox };
        let project = Project { git, base, copies: Arc::default(), turn: Arc::default(), others: Others::default() };
        // (A person's home folder is not a project, and looking through it has the system ask them about each part.)
        let home = crate::home().and_then(|home| Path::new(&home).canonicalize().ok());
        project.copies.too_many.store(home.as_ref() == Some(&project.base), Ordering::Relaxed);
        *lock(&self.0) = Kept::Turns(project);
    }

    /// The agents at work beside this one, whose files are watched: what they say they changed is no part of its
    /// turns.
    pub fn beside(&self, others: &Others) {
        if let Kept::Turns(project) = &mut *lock(&self.0) {
            project.others = others.clone();
        }
    }

    /// For an agent whose turns are not rewound: what its tools leave each file as is noted in `others`.
    pub fn note_in(&self, others: &Others) {
        *lock(&self.0) = Kept::Noted(others.clone());
    }

    /// Begins the first look at the project on a thread of its own, while the model thinks: outside Git it copies
    /// every file, and the first command would wait for that.
    pub fn look_ahead(&self) {
        if let Some(project) = self.project()
            && !project.copies.begun.swap(true, Ordering::Relaxed)
        {
            std::thread::spawn(move || drop(project.look("")));
        }
    }

    /// The project whose files are kept before each turn, when that is what is kept.
    fn project(&self) -> Option<Project> {
        match &*lock(&self.0) {
            Kept::Turns(project) => Some(project.clone()),
            _ => None,
        }
    }

    /// The files of the turn that ended; what changes from now on is the next one's.
    pub fn take(&self) -> Arc<Turn> {
        match &mut *lock(&self.0) {
            Kept::Turns(project) => std::mem::take(&mut project.turn),
            _ => Arc::default(),
        }
    }

    /// The file at `full` before a tool changes it, for [`Touched::keep`] once it did; none when it cannot be read.
    pub fn before_change(&self, full: &Path) -> Option<Change> {
        let project = match &*lock(&self.0) {
            Kept::Nothing => return None,
            Kept::Noted(others) => {
                let others = others.clone();
                return resolve_existing(full).map(|path| Change(Changes::Theirs { others, path }));
            }
            Kept::Turns(project) => project.clone(),
        };
        // (A change through a link is one of the file it leads to.)
        let path = resolve_existing(full)?;
        // (A pipe or a device is no file to keep: reading one waits for whoever writes it, for ever.)
        if fs::metadata(&path).is_ok_and(|meta| !meta.is_file()) {
            return None;
        }
        let was = match fs::read(&path) {
            Ok(bytes) => match project.copies.add(&bytes) {
                Ok(copy) => Was::File { copy, mode: fs::metadata(&path).map_or(0o644, |m| mode(&m)) },
                Err(e) => Was::Unkept(e.to_string()),
            },
            Err(e) if e.kind() == io::ErrorKind::NotFound => Was::Absent,
            Err(_) => return None,
        };
        let before = Before { at: Instant::now(), was, copies: project.copies, by_command: false };
        Some(Change(Changes::Turn { turn: project.turn, path, before }))
    }

    /// The change was made.
    pub fn keep(&self, change: Option<Change>) {
        match change {
            Some(Change(Changes::Turn { turn, path, before })) => {
                let left = (Instant::now(), State::of(&path));
                lock(&turn.0).add(path, before, left);
            }
            Some(Change(Changes::Theirs { others, path })) => others.left(path),
            None => {}
        }
    }

    /// Runs the person's hooks after a change or a turn: what they make of the files the turn changed is the turn's.
    pub fn with_hooks<T>(&self, hooks: impl FnOnce() -> T) -> T {
        let Some(project) = self.project() else { return hooks() };
        // (Not of one that was something else before them: someone changed it.)
        let left: Vec<_> =
            lock(&project.turn.0).left.iter().map(|(path, (_, left))| (path.clone(), left.clone())).collect();
        let as_left = in_parallel(&left, |(path, left)| State::of(path) == *left);
        let done = hooks();
        let at = Instant::now();
        let now = in_parallel(&left, |(path, _)| State::of(path));
        let mut record = lock(&project.turn.0);
        for (((path, _), now), _) in left.into_iter().zip(now).zip(as_left).filter(|(_, as_left)| *as_left) {
            record.leave(path, (at, now));
        }
        done
    }

    /// The project before `command` runs; none for one that only reads. Drop it when the command has ended.
    pub fn before_command(&self, command: &str) -> Option<Watch> {
        if is_read_only(command) {
            return None;
        }
        let project = self.project()?;
        let Some(look) = project.look(command) else {
            let why = format!(
                "what commands changed here: kleene keeps that in folders of up to {MOST_IN_GIT} files, \
                 {MOST_WALKED} outside Git, and not in your home folder"
            );
            let now = Instant::now();
            lock(&project.turn.0).add(
                project.base.clone(),
                project.before(now, Was::Unkept(why)),
                (now, State::NoFile),
            );
            return None;
        };
        let watch = Arc::new((project, look));
        lock(&watch.0.turn.0).running.push(Arc::clone(&watch));
        Some(Watch(watch))
    }
}

/// A change about to be made to one file.
pub struct Change(Changes);

enum Changes {
    /// A turn that can be rewound: the file as it was.
    Turn { turn: Arc<Turn>, path: PathBuf, before: Before },
    /// An agent whose turns are not: only that it changes the file.
    Theirs { others: Others, path: PathBuf },
}

/// A command at work. Dropped when it has ended, what it changed is added to the turn it was started in.
pub struct Watch(Arc<(Project, Look)>);

impl Drop for Watch {
    fn drop(&mut self) {
        let turn = Arc::clone(&self.0.0.turn);
        turn.settle(&self.0);
        lock(&turn.0).running.retain(|watch| !Arc::ptr_eq(watch, &self.0));
    }
}

impl Record {
    /// Notes a file changed: what it was left as, and what it was before, the earliest look kept.
    fn add(&mut self, path: PathBuf, before: Before, left: (Instant, State)) {
        self.leave(path.clone(), left);
        if self.files.get(&path).is_none_or(|known| before.at < known.at) {
            self.files.insert(path, before);
        }
    }

    /// Of two looks at a file the later one counts.
    fn leave(&mut self, path: PathBuf, left: (Instant, State)) {
        if self.left.get(&path).is_none_or(|known| known.0 <= left.0) {
            self.left.insert(path, left);
        }
    }
}

impl Project {
    /// What a file was before a command changed it, seen at `at`.
    fn before(&self, at: Instant, was: Was) -> Before {
        Before { at, was, copies: Arc::clone(&self.copies), by_command: true }
    }

    /// The project as it is now; none when it has too many files.
    fn look(&self, command: &str) -> Option<Look> {
        let _one = lock(&self.copies.looking);
        if self.copies.too_many.load(Ordering::Relaxed) {
            return None;
        }
        let (at, began) = (Instant::now(), SystemTime::now());
        // (Git's settings are asked for beside its files: one after the other, each command waited a Git more.)
        let (listed, filters) = std::thread::scope(|scope| {
            let filters = scope.spawn(|| self.git.filters());
            let listed = match self.git.files() {
                Some(files) => (files.len() <= MOST_IN_GIT).then_some((true, files)),
                None => walk(&self.git.root).map(|files| (false, files.into_iter().map(|path| (path, None)).collect())),
            };
            (listed, filters.join().ok().flatten())
        });
        let Some((git, listed)) = listed else {
            self.copies.too_many.store(true, Ordering::Relaxed);
            return None;
        };
        let stats = in_parallel(&listed, |(path, _)| Stat::of(&self.base.join(path)));
        let (mut files, mut to_copy) = (HashMap::with_capacity(listed.len()), Vec::new());
        let known = lock(&self.copies.known);
        for ((path, object), stat) in listed.into_iter().zip(stats) {
            let Some(stat) = stat else { continue };
            let source = match (object, known.get(&path)) {
                _ if stat.link => match fs::read_link(self.base.join(&path)) {
                    Ok(target) => Source::Link(target),
                    Err(e) => Source::Unkept(e.to_string()),
                },
                (Some(object), _) => Source::Git(object),
                (None, Some((same, copy))) if *same == stat => Source::Copy(*copy),
                (None, _) if stat.len > LARGEST => Source::Unkept(format!("larger than {} MB", LARGEST >> 20)),
                (None, _) => {
                    to_copy.push((path, stat));
                    continue;
                }
            };
            files.insert(path, (stat, source));
        }
        drop(known);
        to_copy.sort_by_key(|(_, stat)| stat.len);
        let fits = fitting(to_copy.iter().map(|(_, stat)| stat.len), MOST_AT_ONCE);
        let copied = in_parallel(&to_copy[..fits], |(path, _)| {
            fs::read(self.base.join(path)).and_then(|bytes| self.copies.add(&bytes)).map_err(|e| e.to_string())
        });
        let too_much = || Err(format!("more than {} MB to copy before one command", MOST_AT_ONCE >> 20));
        let mut known = lock(&self.copies.known);
        for ((path, stat), copied) in
            to_copy.into_iter().zip(copied.into_iter().chain(std::iter::repeat_with(too_much)))
        {
            let source = match copied {
                Ok(copy) => {
                    known.insert(path.clone(), (stat.clone(), copy));
                    Source::Copy(copy)
                }
                Err(why) => Source::Unkept(why),
            };
            files.insert(path, (stat, source));
        }
        let filters = filters.filter(|_| git);
        Some(Look { command: command.to_string(), at, began, git, filters, files })
    }

    /// Each file that is not as `look` saw it, with what it was then.
    fn changed_since(&self, look: &Look) -> Vec<(PathBuf, Before)> {
        let before: Vec<_> = look.files.iter().collect();
        let (listed, now, filters) = std::thread::scope(|scope| {
            // (Asked beside the look, as before the command: needed once a file Git has was changed.)
            let filters = scope.spawn(|| look.git.then(|| self.git.filters()).flatten());
            let listed = scope.spawn(|| {
                if look.git {
                    self.git
                        .said(&["ls-files", "-z", "--cached", "--others", "--exclude-standard"])
                        .map(|out| names(&out).filter(|path| looked_at(path)).collect())
                } else {
                    walk(&self.git.root)
                }
            });
            let now = in_parallel(&before, |(path, _)| Stat::of(&self.base.join(path)));
            (listed.join().unwrap_or_default(), now, filters.join().ok().flatten())
        });
        let mut found = Vec::new();
        let mut add = |path: &Path, was| found.push((self.base.join(path), self.before(look.at, was)));
        let mut from_git = Vec::new();
        let says_how = |path: &Path| path.file_name().is_some_and(|name| name == ".gitattributes");
        let mut attributes_changed = false;
        for ((path, (stat, source)), now) in before.into_iter().zip(now) {
            if now.as_ref() == Some(stat) {
                continue;
            }
            attributes_changed |= says_how(path);
            match source {
                Source::Git(object) => from_git.push((path.as_path(), stat, now, object.as_ref())),
                Source::Copy(copy) => {
                    if !self.copies.read(*copy).is_ok_and(|bytes| self.still(path, stat, now.as_ref(), &bytes)) {
                        add(path, Was::File { copy: *copy, mode: stat.mode });
                    }
                }
                Source::Link(target) => {
                    if fs::read_link(self.base.join(path)).ok().as_ref() != Some(target) {
                        add(path, Was::Link(target.clone()));
                    }
                }
                Source::Unkept(why) => {
                    if !now.is_some_and(|now| now.looks_like(stat)) {
                        add(path, Was::Unkept(why.clone()));
                    }
                }
            }
        }
        // (The files there is no copy of after all.)
        let mut lost = HashSet::new();
        // (Git gives a file back as it would write it now: not as it was, once the command changed how.)
        let refiltered = !from_git.is_empty()
            && (attributes_changed
                || listed.iter().flatten().any(|path| says_how(path) && !look.files.contains_key(path))
                || filters != look.filters);
        let wanted: Vec<_> = from_git.iter().map(|(path, stat, _, object)| (*path, *object, stat.len)).collect();
        self.git.objects(&wanted, |i, bytes| {
            let (path, stat, now, _) = &from_git[i];
            let was = match bytes
                .filter(|_| !refiltered)
                .map(|bytes| (self.still(path, stat, now.as_ref(), &bytes), self.copies.add(&bytes)))
            {
                Some((true, _)) => return,
                Some((false, Ok(copy))) => Was::File { copy, mode: stat.mode },
                Some((false, Err(e))) => Was::Unkept(e.to_string()),
                None if refiltered => Was::Unkept("the command changed how Git writes files".into()),
                None => Was::Unkept("Git does not give it back as it was".into()),
            };
            if matches!(was, Was::Unkept(_)) {
                lost.insert(stat.id);
            }
            add(path, was);
        });
        let Some(listed) = listed else {
            add(Path::new(""), Was::Unkept("the files a command made here: they could not be listed after it".into()));
            return found;
        };
        let new: Vec<PathBuf> = listed.into_iter().filter(|path| !look.files.contains_key(path)).collect();
        if new.is_empty() {
            return found;
        }
        // (Only a file made since, or one kept under another name, is removed on rewind: any other may be the only
        // copy there is, moved here from outside the project or not ignored any more.
        // One there before, with no copy of it, is never: under its new name too it may be the only one.)
        let (lost, kept): (Vec<_>, Vec<_>) = look
            .files
            .values()
            .partition(|(stat, source)| matches!(source, Source::Unkept(_)) || lost.contains(&stat.id));
        let ids = |files: Vec<&(Stat, Source)>| files.into_iter().map(|(stat, _)| stat.id).collect::<HashSet<_>>();
        let (lost, kept) = (ids(lost), ids(kept));
        let made = |path: &Path| {
            let born = fs::symlink_metadata(path).and_then(|meta| meta.created());
            born.is_ok_and(|born| born + TICK >= look.began)
        };
        // (Moved from another disk, a file is born anew and keeps its time.)
        let written = |stat: &Stat| stat.modified.is_some_and(|at| at + TICK >= look.began);
        let folders: HashSet<&Path> = look.files.keys().flat_map(|path| path.ancestors().skip(1)).collect();
        let mut new_folders = HashSet::new();
        for path in &new {
            let full = self.base.join(path);
            let Some(stat) = Stat::of(&full) else { continue };
            if lost.contains(&stat.id) || !(kept.contains(&stat.id) || made(&full) && written(&stat)) {
                add(
                    path,
                    Was::Unkept(
                        "perhaps not made by the command: older than it and moved here, or ignored before it; left \
                         as it is"
                            .into(),
                    ),
                );
                continue;
            }
            add(path, Was::Absent);
            new_folders.extend(path.ancestors().skip(1).filter(|folder| !folders.contains(folder)));
        }
        for folder in new_folders.into_iter().filter(|folder| made(&self.base.join(folder))) {
            add(folder, Was::NoFolder);
        }
        found
    }

    /// Whether the file is as it was after all (only touched): read, when nothing else tells.
    fn still(&self, path: &Path, before: &Stat, now: Option<&Stat>, bytes: &[u8]) -> bool {
        now.is_some_and(|now| (now.link, now.len, now.mode) == (before.link, before.len, before.mode))
            && fs::read(self.base.join(path)).is_ok_and(|now| now == bytes)
    }
}

/// Whether a file of the project is one to look at: not of the folders no tool writes.
fn looked_at(path: &Path) -> bool {
    !control_path(&path.to_string_lossy())
}

/// How many of the first of `sizes` come to no more than `most`.
fn fitting(sizes: impl Iterator<Item = u64>, most: u64) -> usize {
    let mut size = 0;
    sizes
        .take_while(|len| {
            size += len;
            size <= most
        })
        .count()
}

/// `work` with what the group of processes `group` says, which sends a word at each sign of life: after
/// [`PATIENCE`] without one the group is stopped, and whether it was is told too.
fn attended<T>(group: u32, work: impl FnOnce(&mpsc::Sender<()>) -> T) -> (T, bool) {
    let _at_work = process::AtWork::new(group);
    let (alive, signs) = mpsc::channel();
    std::thread::scope(|scope| {
        let watch = scope.spawn(move || {
            loop {
                match signs.recv_timeout(PATIENCE) {
                    Ok(()) => {}
                    Err(mpsc::RecvTimeoutError::Disconnected) => return false,
                    Err(mpsc::RecvTimeoutError::Timeout) => {
                        process::signal_group(group, "KILL");
                        return true;
                    }
                }
            }
        });
        let done = work(&alive);
        drop(alive);
        (done, watch.join().unwrap_or(true))
    })
}

/// `work` on each item, on as many threads as help, the results in order.
fn in_parallel<T: Sync, R: Send>(items: &[T], work: impl Fn(&T) -> R + Sync) -> Vec<R> {
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get().min(8)).min(items.len() / 64 + 1);
    let work = &work;
    std::thread::scope(|scope| {
        let parts: Vec<_> = items
            .chunks(items.len().div_ceil(threads).max(1))
            .map(|part| scope.spawn(move || part.iter().map(work).collect::<Vec<R>>()))
            .collect();
        parts.into_iter().flat_map(|part| part.join().expect("a file is looked at without a panic")).collect()
    })
}

/// What putting files back came to.
#[derive(Default)]
pub struct PutBack {
    /// How many files are as they were.
    pub files: usize,
    /// What went wrong, to be tried again.
    pub failed: Vec<String>,
    /// What there is no copy of, and the commands still running: nothing to try again.
    pub unkept: Vec<String>,
}

impl Turn {
    /// Whether the turn changed no file.
    pub fn is_empty(&self) -> bool {
        lock(&self.0).files.is_empty()
    }

    /// Adds what a command changed up to now.
    fn settle(&self, (project, look): &(Project, Look)) {
        let changed = project.changed_since(look);
        let at = Instant::now();
        // (Also of one this command's look has no copy of: an earlier change of the turn may have one.)
        let left = in_parallel(&changed, |(path, _)| State::of(path));
        let theirs = project.others.since(look.at);
        let mut record = lock(&self.0);
        for ((path, mut before), left) in changed.into_iter().zip(left) {
            match theirs.get(&path) {
                // (As an agent in the background left it: that agent's change, and no part of this turn.)
                Some(theirs) if *theirs == left => continue,
                // (Put back as it was before the command, it would lose what the agent did to it.)
                Some(_) => {
                    let why = "an agent in the background changed it too while the command ran; left as it is";
                    before.was = Was::Unkept(why.into());
                }
                None => {}
            }
            record.add(path, before, (at, left));
        }
    }
}

/// The files putting these turns back would overwrite or remove though they were changed after the turns did, and what
/// they are now.
pub fn changed_after(turns: &[Arc<Turn>]) -> Vec<(PathBuf, State)> {
    let mut files: BTreeMap<PathBuf, (Before, (Instant, State))> = BTreeMap::new();
    for turn in turns {
        let running = lock(&turn.0).running.clone();
        for watch in running {
            turn.settle(&watch);
        }
        let record = lock(&turn.0);
        for (path, before) in &record.files {
            let Some(left) = record.left.get(path) else { continue };
            match files.get_mut(path) {
                Some((_, last)) if last.0 <= left.0 => *last = left.clone(),
                Some(_) => {}
                None => drop(files.insert(path.clone(), (before.clone(), left.clone()))),
            }
        }
    }
    let files: Vec<_> = files.into_iter().collect();
    let now = in_parallel(&files, |(path, _)| State::of(path));
    let changed = files.into_iter().zip(now).filter(|((_, (before, (_, left))), now)| {
        // (With no file there now, nothing is lost.)
        now != left && *now != State::NoFile && !before.is(now)
    });
    changed.map(|((path, _), now)| (path, now)).collect()
}

/// The files of these turns, the earliest first, as they were before the first that changed them.
pub fn put_back(turns: &[Arc<Turn>]) -> PutBack {
    let (mut done, mut earliest) = (PutBack::default(), BTreeMap::new());
    for turn in turns {
        let running = lock(&turn.0).running.clone();
        for watch in running {
            turn.settle(&watch);
            done.unkept.push(format!("what `{}`, still running, changes from now on", watch.1.command));
        }
        for (path, before) in &lock(&turn.0).files {
            earliest.entry(path.clone()).or_insert_with(|| before.clone());
        }
    }
    // (What was not there goes first, a folder after what is in it: a file may have to take its place.)
    let mut restored = HashSet::new();
    let absent = |before: &Before| matches!(before.was, Was::Absent | Was::NoFolder);
    let removed = earliest.iter().rev().filter(|(_, before)| absent(before));
    for (path, before) in removed.chain(earliest.iter().filter(|(_, before)| !absent(before))) {
        match before.restore(path) {
            Ok(()) => {
                done.files += usize::from(!matches!(before.was, Was::NoFolder | Was::Unkept(_)));
                restored.insert(path.clone());
            }
            Err(e) => done.failed.push(format!("{}: {e}", path.display())),
        }
    }
    let unkept = earliest.iter().filter_map(|(path, before)| match &before.was {
        Was::Unkept(why) => Some(format!("{} ({why})", path.display())),
        _ => None,
    });
    done.unkept.extend(unkept);
    // (What could not be put back stays in every turn, to be tried again; and what has no copy, to be said again.)
    for turn in turns {
        lock(&turn.0).files.retain(|path, before| {
            !restored.contains(path) || (!done.failed.is_empty() && matches!(before.was, Was::Unkept(_)))
        });
    }
    done
}

/// The first of `what`, and how many more there are.
pub fn listed(what: &[String]) -> String {
    let more = what.len().saturating_sub(MOST_NAMED);
    let mut said = what[..what.len() - more].join("; ");
    if more > 0 {
        said.push_str(&format!("; and {more} more"));
    }
    said
}

impl Before {
    /// Whether a file that is `now` needs no putting back, or is never put back.
    fn is(&self, now: &State) -> bool {
        match &self.was {
            Was::Unkept(_) | Was::NoFolder => true,
            Was::Absent => *now == State::NoFile,
            Was::Link(target) => matches!(now, State::Link(to) if to == target),
            Was::File { copy, .. } => self.copies.read(*copy).is_ok_and(|bytes| State::bytes(&bytes) == *now),
        }
    }

    /// Puts `path` back as it was.
    ///
    /// # Errors
    ///
    /// When its folder is a link to another place now, or the file cannot be written or removed.
    fn restore(&self, path: &Path) -> io::Result<()> {
        // (Kept with its links resolved: a folder of it that is a link now leads elsewhere, out of the project
        // maybe, and what is there is not the file that was changed.)
        if let Some(dir) = path.parent()
            && let Ok(real) = dir.canonicalize()
            && path.is_absolute()
            && real != dir
        {
            return Err(io::Error::other("its folder is a link to another place now"));
        }
        let gone = |done: io::Result<()>| match done {
            Err(e) if matches!(e.kind(), io::ErrorKind::NotFound | io::ErrorKind::NotADirectory) => Ok(()),
            done => done,
        };
        match &self.was {
            Was::Absent => gone(fs::remove_file(path)),
            Was::NoFolder => {
                // (Not empty: something else is in it now.)
                let _ = fs::remove_dir(path);
                Ok(())
            }
            Was::Unkept(_) => Ok(()),
            Was::Link(target) => {
                if fs::read_link(path).is_ok_and(|now| now == *target) {
                    return Ok(());
                }
                make_way(path)?;
                gone(fs::remove_file(path))?;
                link(target, path)
            }
            Was::File { copy, mode } => self.write(path, &self.copies.read(*copy)?, *mode),
        }
    }

    /// All or nothing: written beside it, then given its name.
    fn write(&self, path: &Path, bytes: &[u8], mode: u32) -> io::Result<()> {
        let now = fs::symlink_metadata(path).ok().filter(Metadata::is_file);
        let mode = match &now {
            // (A file this process may not write is refused, as an edit of it is.)
            Some(meta) if !self.by_command => {
                drop(fs::OpenOptions::new().write(true).open(path)?);
                self::mode(meta)
            }
            _ => mode,
        };
        let dir = make_way(path)?;
        let mut staged = tempfile::Builder::new().prefix(".kleene-").suffix(".tmp").tempfile_in(dir)?;
        staged.write_all(bytes)?;
        staged.flush()?;
        let mut permissions = fs::metadata(staged.path())?.permissions();
        #[cfg(unix)]
        std::os::unix::fs::PermissionsExt::set_mode(&mut permissions, mode);
        #[cfg(not(unix))]
        permissions.set_readonly(mode != 0);
        fs::set_permissions(staged.path(), permissions)?;
        staged.persist(path).map(drop).map_err(|e| e.error)
    }
}

/// The folder `path` is to be in, made if it is gone; an empty folder in the place of `path` itself is removed.
fn make_way(path: &Path) -> io::Result<&Path> {
    let dir = path.parent().unwrap_or(Path::new("."));
    fs::create_dir_all(dir)?;
    if fs::symlink_metadata(path).is_ok_and(|meta| meta.is_dir()) {
        fs::remove_dir(path)?;
    }
    Ok(dir)
}

/// Makes `path` a link to `target`.
///
/// # Errors
///
/// When the link cannot be made.
fn link(target: &Path, path: &Path) -> io::Result<()> {
    #[cfg(unix)]
    return std::os::unix::fs::symlink(target, path);
    #[cfg(windows)]
    return std::os::windows::fs::symlink_file(target, path);
}

#[cfg(test)]
mod tests;
