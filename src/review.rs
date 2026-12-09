//! A build review's input and the lifetime of a spilled diff.

use std::fmt::Write as _;
use std::fs::{self, File, OpenOptions};
use std::io::Write as _;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use crate::brief::Brief;
use crate::error::Error;
use crate::git::Git;
use crate::id::BriefId;
use crate::run::run_id;

const INSTRUCTIONS: &str = concat!(
    "Judge the diff against the Task and any Amendments. ",
    "Edit nothing and run nothing that writes. ",
    "Read only inside this checkout. The supplied diff file is also in scope if Git stores it outside the worktree. ",
    "Report concrete failures or costs, no taste. ",
    "If the builder's note is a draft commit message, check each claim against the diff.\n\n"
);

// A one-off has a fresh context and a single turn, so an inline patch stays
// in view. 200 KB keeps typical patches inline with room for the rest of the
// prompt and review in the smallest context used by the roster.
const INLINE_BYTES: usize = 200_000;

fn inline_limit() -> usize {
    // Let binary integration tests exercise spills with small patches.
    #[cfg(debug_assertions)]
    if let Some(limit) = std::env::var("BOARD_TEST_REVIEW_INLINE_BYTES")
        .ok()
        .and_then(|value| value.parse::<usize>().ok())
    {
        return limit.min(INLINE_BYTES);
    }
    INLINE_BYTES
}

const SPILL_PREFIX: &str = "board-review-";
const SPILL_SUFFIX: &str = ".diff";

pub(crate) struct Checkout {
    pub(crate) root: PathBuf,
    git_dir: PathBuf,
}

impl Checkout {
    pub(crate) fn open(cwd: &Path, id: BriefId) -> Result<Self, Error> {
        let git = Git::at(cwd);
        let error = |why| Error::Git(format!("review {id}: {why}"));
        let root = git.toplevel().map_err(error)?;
        let git_dir = git.git_dir().map_err(error)?;
        Ok(Self { root, git_dir })
    }

    pub(crate) fn clear_stale(&self) -> Result<File, Error> {
        let git_dir = &self.git_dir;
        // Lock the directory itself, so no lock file is needed. A
        // concurrent review must not clean up a live review's patch.
        let lock = File::open(git_dir).map_err(|why| Error::io("open", git_dir, why))?;
        lock.lock().map_err(|why| Error::io("lock", git_dir, why))?;
        for entry in fs::read_dir(git_dir).map_err(|why| Error::io("list", git_dir, why))? {
            let entry = entry.map_err(|why| Error::io("list", git_dir, why))?;
            let name = entry.file_name();
            if name
                .to_str()
                .and_then(|name| name.strip_prefix(SPILL_PREFIX)?.strip_suffix(SPILL_SUFFIX))
                .is_some_and(|id| id.parse::<BriefId>().is_ok())
            {
                remove(&entry.path())?;
            }
        }
        Ok(lock)
    }

    pub(crate) fn prompt(
        &self,
        id: BriefId,
        brief: &Brief,
        note: Option<&str>,
        preview: bool,
    ) -> Result<Prompt<'_>, Error> {
        let refused = |why| Error::Refused(format!("review {id}: {why}"));
        let diff = Git::at(&self.root)
            .pending_diff()
            .map_err(|why| Error::Git(format!("review {id}: {why}")))?;
        if diff.is_empty() {
            return Err(refused("no pending diff against HEAD"));
        }
        let task = brief
            .section("Task")
            .filter(|section| section.has_text())
            .ok_or_else(|| refused("the brief has no Task"))?;
        let mut text = INSTRUCTIONS.to_owned();
        text.push_str("## Task\n");
        text.push_str(&String::from_utf8_lossy(task.text));
        if let Some(amendments) = brief
            .section("Amendments")
            .filter(|section| section.has_text())
        {
            text.push_str(
                "\n\nThese later answers and decisions also apply to the build.\n\n## Amendments\n",
            );
            text.push_str(&String::from_utf8_lossy(amendments.text));
        }
        if let Some(note) = note {
            text.push_str(
                "\n\nBuilder's note (findings and resolutions, or draft commit message)\n\n",
            );
            text.push_str(note);
        }
        text.push_str("\n\nPending diff against HEAD\n\n");
        let delivery = if !preview && diff.len() > inline_limit() {
            let path = self
                .git_dir
                .join(format!("{SPILL_PREFIX}{id}{SPILL_SUFFIX}"));
            writeln!(
                text,
                "Read the entire diff file at {} before judging. Give the token \
                 on its last line by itself on the first line of your answer.",
                path.display()
            )
            .expect("writing to a String");
            Delivery::Pending { path, diff }
        } else {
            text.push_str(&String::from_utf8_lossy(&diff));
            Delivery::Inline
        };
        Ok(Prompt {
            text,
            checkout: self,
            delivery,
        })
    }
}

pub(crate) struct Prompt<'a> {
    pub(crate) text: String,
    checkout: &'a Checkout,
    delivery: Delivery,
}

enum Delivery {
    Inline,
    Pending { path: PathBuf, diff: Vec<u8> },
    Cleared,
    Spilled(Spill),
}

impl Prompt<'_> {
    pub(crate) fn diff_file(&self) -> Option<&Path> {
        match &self.delivery {
            Delivery::Pending { path, .. } => Some(path),
            Delivery::Spilled(spill) => Some(&spill.path),
            Delivery::Inline | Delivery::Cleared => None,
        }
    }

    pub(crate) fn prepare(&mut self) -> Result<(), Error> {
        // Prepare only after a reviewer can launch. In a worker sandbox
        // Git metadata can be read-only along with all harness state.
        let lock = self.checkout.clear_stale()?;
        if let Delivery::Pending { path, diff } =
            std::mem::replace(&mut self.delivery, Delivery::Cleared)
        {
            self.delivery = Delivery::Spilled(Spill::write(path, lock, &diff)?);
        }
        Ok(())
    }

    pub(crate) fn verify<'a>(&self, answer: &'a str) -> Option<&'a str> {
        let Delivery::Spilled(spill) = &self.delivery else {
            return Some(answer.trim());
        };
        let (first, rest) = answer.trim().split_once('\n')?;
        (first.trim() == spill.token && !rest.trim().is_empty()).then(|| rest.trim())
    }

    pub(crate) fn clean_up(self) -> Result<(), Error> {
        match self.delivery {
            Delivery::Spilled(spill) => remove(&spill.path),
            Delivery::Inline | Delivery::Pending { .. } => self.checkout.clear_stale().map(drop),
            Delivery::Cleared => Ok(()),
        }
    }
}

struct Spill {
    path: PathBuf,
    token: String,
    _lock: File,
}

impl Spill {
    fn write(path: PathBuf, lock: File, diff: &[u8]) -> Result<Self, Error> {
        let token = run_id()?;
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&path)
            .map_err(|why| Error::io("create", &path, why))?;
        let spill = Self {
            path,
            token,
            _lock: lock,
        };
        file.write_all(diff)
            .and_then(|()| write!(file, "\n{}\n", spill.token))
            .map_err(|why| Error::io("write", &spill.path, why))?;
        Ok(spill)
    }
}

impl Drop for Spill {
    fn drop(&mut self) {
        let _ = remove(&self.path);
    }
}

fn remove(path: &Path) -> Result<(), Error> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(why) if why.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(why) => Err(Error::io("remove", path, why)),
    }
}
