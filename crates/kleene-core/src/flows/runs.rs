//! Where the runs of flows that wait are kept: one folder, a file `<id>.json` for each run ([`Run`]).
//!
//! Only this module reads, writes and renames those files. A run is written aside and renamed into place, so a
//! reader never sees half of one. Going on with a run takes its file by renaming it ([`Runs::take`]): of two
//! programs that go on with one run at once, one does.

use super::Run;
use std::fs;
use std::path::PathBuf;

/// The folder of the runs that wait.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Runs {
    dir: PathBuf,
}

impl Runs {
    /// The runs kept in `dir`; the folder is made when the first run is kept.
    pub fn new(dir: PathBuf) -> Runs {
        Runs { dir }
    }

    /// The file of the waiting run `id`.
    pub(super) fn file(&self, id: &str) -> PathBuf {
        self.dir.join(format!("{id}.json"))
    }

    /// Whether a run `id` waits here.
    pub fn has(&self, id: &str) -> bool {
        self.file(id).is_file()
    }

    /// The waiting run `id`, as it is kept; none when it is not there or is not a run.
    pub(super) fn read(&self, id: &str) -> Option<Run> {
        serde_json::from_str(&fs::read_to_string(self.file(id)).ok()?).ok()
    }

    /// The runs that wait, oldest first.
    pub fn waiting(&self) -> Vec<Run> {
        let Ok(entries) = fs::read_dir(&self.dir) else { return Vec::new() };
        let mut runs: Vec<(std::time::SystemTime, Run)> = entries
            .flatten()
            .filter(|e| e.path().extension().is_some_and(|x| x == "json"))
            .filter_map(|e| {
                let run = serde_json::from_str(&fs::read_to_string(e.path()).ok()?).ok()?;
                Some((e.metadata().and_then(|m| m.modified()).ok()?, run))
            })
            .collect();
        runs.sort_by_key(|(at, _)| *at);
        runs.into_iter().map(|(_, run)| run).collect()
    }

    /// Keeps `run`, which waits.
    ///
    /// # Errors
    /// The folder cannot be made, or the file cannot be written.
    pub(super) fn keep(&self, run: &Run) -> std::io::Result<()> {
        fs::create_dir_all(&self.dir)?;
        let text = serde_json::to_string_pretty(run).map_err(std::io::Error::other)?;
        // (Written aside and renamed: one that goes on with it never reads half of it.)
        let aside = self.dir.join(format!("{}.writing", run.id));
        fs::write(&aside, text)?;
        fs::rename(&aside, self.file(&run.id))
    }

    /// Takes the waiting run `id` for this program alone, to go on with it.
    ///
    /// # Errors
    /// No such run waits, or another program took it first.
    pub(super) fn take(&self, id: &str) -> std::io::Result<Taken> {
        // (Taken by renaming its file: of two that go on with one run at once, one does.)
        let taken = Taken { file: self.file(id), aside: self.dir.join(format!("{id}.taken-{}", std::process::id())) };
        fs::rename(&taken.file, &taken.aside)?;
        Ok(taken)
    }
}

/// A waiting run taken by this program: nobody else goes on with it until it is put back.
pub(super) struct Taken {
    file: PathBuf,
    aside: PathBuf,
}

impl Taken {
    /// The run that was taken; none when its file is not a run.
    pub(super) fn run(&self) -> Option<Run> {
        serde_json::from_str(&fs::read_to_string(&self.aside).ok()?).ok()
    }

    /// Puts the run back as it was: it waits again.
    ///
    /// # Errors
    /// The file cannot be renamed back.
    pub(super) fn put_back(&self) -> std::io::Result<()> {
        fs::rename(&self.aside, &self.file)
    }

    /// The run goes on: its waiting file is removed.
    pub(super) fn gone(&self) {
        let _ = fs::remove_file(&self.aside);
    }
}
