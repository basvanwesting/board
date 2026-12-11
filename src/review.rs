//! A build review's input and the lifetime of a spilled diff.

use std::fmt::Write as _;
use std::fs::{self, File, OpenOptions, TryLockError};
use std::io::{ErrorKind, Write as _};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

use crate::brief::Brief;
use crate::error::Error;
use crate::git::Git;
use crate::id::BriefId;
use crate::run::run_id;

const INSTRUCTIONS: &str = concat!(
    "Judge the diff against the Task and any Amendments. ",
    "Edit nothing and run nothing that writes. ",
    "Read only inside this checkout and, when supplied, the diff file named below. ",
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

const PATCH: &str = "patch.diff";

pub(crate) struct Checkout {
    pub(crate) root: PathBuf,
    reviews: PathBuf,
}

impl Checkout {
    pub(crate) fn open(cwd: &Path, id: BriefId, reviews: PathBuf) -> Result<Self, Error> {
        let git = Git::at(cwd);
        let error = |why| Error::Git(format!("review {id}: {why}"));
        let root = git.toplevel().map_err(error)?;
        Ok(Self { root, reviews })
    }

    pub(crate) fn clear_stale(&self) -> Result<File, Error> {
        // Hold the project lock through mkdir and locking the new directory,
        // so no cleaner can mistake a starting review for a killed one.
        let lock = lock_dir(&self.reviews)?;
        let entries =
            fs::read_dir(&self.reviews).map_err(|why| Error::io("list", &self.reviews, why))?;
        for entry in entries {
            let entry = entry.map_err(|why| Error::io("list", &self.reviews, why))?;
            let spill = entry
                .file_name()
                .to_str()
                .and_then(|name| name.strip_prefix("patch-")?.split_once('-'))
                .is_some_and(|(id, nonce)| {
                    id.parse::<BriefId>().is_ok()
                        && nonce.split('-').map(str::len).eq([8, 4, 4, 4, 12])
                        && nonce.bytes().all(|b| b == b'-' || b.is_ascii_hexdigit())
                });
            if !spill {
                continue;
            }
            let dir = entry.path();
            // Its reviewer can finish between the listing and the open.
            let file = match entry.file_type().and_then(|kind| {
                if kind.is_dir() {
                    File::open(&dir).map(Some)
                } else {
                    Ok(None)
                }
            }) {
                Ok(Some(file)) => file,
                Ok(None) => continue,
                Err(why) if why.kind() == ErrorKind::NotFound => continue,
                Err(why) => return Err(Error::io("open", &dir, why)),
            };
            match file.try_lock() {
                Ok(()) => remove_spill(&dir.join(PATCH))?,
                Err(TryLockError::WouldBlock) => (),
                Err(TryLockError::Error(why)) => return Err(Error::io("lock", &dir, why)),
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
                .reviews
                .join(format!("patch-{id}-{}", run_id()?))
                .join(PATCH);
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
        // Defer writes until a reviewer can launch in the current sandbox.
        if let Delivery::Pending { path, diff } =
            std::mem::replace(&mut self.delivery, Delivery::Cleared)
        {
            let reviews = &self.checkout.reviews;
            fs::create_dir_all(reviews).map_err(|why| Error::io("create", reviews, why))?;
            let project_lock = self.checkout.clear_stale()?;
            self.delivery = Delivery::Spilled(Spill::write(path, project_lock, &diff)?);
        } else {
            let _ = self.checkout.clear_stale();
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
            Delivery::Spilled(spill) => remove_spill(&spill.path),
            Delivery::Inline | Delivery::Pending { .. } => {
                let _ = self.checkout.clear_stale();
                Ok(())
            }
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
    fn write(path: PathBuf, project_lock: File, diff: &[u8]) -> Result<Self, Error> {
        let token = run_id()?;
        let dir = path.parent().expect("patch directory");
        // Claude grants access to a directory. Create it exclusively so
        // settings, instructions and other reviews can never accompany the patch.
        fs::DirBuilder::new()
            .mode(0o700)
            .create(dir)
            .map_err(|why| Error::io("create", dir, why))?;
        let lock = lock_dir(dir)?;
        drop(project_lock); // Only this spill stays locked through the review.
        let spill = Self {
            path,
            token,
            _lock: lock,
        };
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&spill.path)
            .map_err(|why| Error::io("create", &spill.path, why))?;
        file.write_all(diff)
            .and_then(|()| write!(file, "\n{}\n", spill.token))
            .map_err(|why| Error::io("write", &spill.path, why))?;
        Ok(spill)
    }
}

impl Drop for Spill {
    fn drop(&mut self) {
        let _ = remove_spill(&self.path);
    }
}

fn remove_spill(path: &Path) -> Result<(), Error> {
    match fs::remove_file(path) {
        Ok(()) => (),
        Err(why) if why.kind() == ErrorKind::NotFound => (),
        Err(why) => return Err(Error::io("remove", path, why)),
    }
    let dir = path.parent().expect("patch directory");
    match fs::remove_dir(dir) {
        Ok(()) => Ok(()),
        // A foreign file beside a stale patch is its owner's to remove.
        Err(why)
            if matches!(
                why.kind(),
                ErrorKind::NotFound | ErrorKind::DirectoryNotEmpty
            ) =>
        {
            Ok(())
        }
        Err(why) => Err(Error::io("remove", dir, why)),
    }
}

fn lock_dir(dir: &Path) -> Result<File, Error> {
    let file = File::open(dir).map_err(|why| Error::io("open", dir, why))?;
    file.lock().map_err(|why| Error::io("lock", dir, why))?;
    Ok(file)
}
