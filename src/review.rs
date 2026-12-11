//! Brief and build review packets, and the lifetime of a spilled diff.

use std::fmt::Write as _;
use std::fs::{self, File, OpenOptions, TryLockError};
use std::io::{ErrorKind, Read as _, Write as _};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

use crate::board::BuildReview;
use crate::brief::WORKER;
use crate::error::Error;
use crate::git::Git;
use crate::id::BriefId;
use crate::list::Line;
use crate::project::{BriefFile, ProjectName};
use crate::raw;
use crate::roster::Tier;
use crate::run::run_id;

#[derive(Clone, Copy)]
pub(crate) enum Attribution {
    Draft,
    Build,
}

pub(crate) struct Reviewers(PathBuf);

impl Reviewers {
    pub(crate) fn new(dir: &Path, id: BriefId, stage: Attribution) -> Self {
        let stage = match stage {
            Attribution::Draft => "brief",
            Attribution::Build => "build",
        };
        // Attribution survives a restart and counts answers without a
        // resumable session. Keep it alongside the session, with its own lifetime.
        Self(dir.join(format!("{id}-{stage}.reviewers")))
    }

    pub(crate) fn record(&self, name: &str) -> Result<(), Error> {
        let dir = self.0.parent().expect("review directory");
        fs::create_dir_all(dir).map_err(|why| Error::io("create", dir, why))?;
        let mut file = OpenOptions::new()
            .read(true)
            .append(true)
            .create(true)
            .mode(0o600)
            .open(&self.0)
            .map_err(|why| Error::io("open", &self.0, why))?;
        // Serialize the read and append so overlapping reviews keep one
        // entry per reviewer. Readers take the same lock in shared mode.
        file.lock().map_err(|why| Error::io("lock", &self.0, why))?;
        if !self.read(&mut file)?.lines().any(|line| line == name) {
            file.write_all(format!("{name}\n").as_bytes())
                .map_err(|why| Error::io("append", &self.0, why))?;
        }
        Ok(())
    }

    pub(crate) fn names(&self) -> Result<Vec<Line>, Error> {
        let mut file = match File::open(&self.0) {
            Ok(file) => file,
            Err(why) if why.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
            Err(why) => return Err(Error::io("open", &self.0, why)),
        };
        file.lock_shared()
            .map_err(|why| Error::io("lock", &self.0, why))?;
        Ok(self
            .read(&mut file)?
            .lines()
            .filter_map(|line| Line::new(line).ok())
            .collect())
    }

    fn read(&self, file: &mut File) -> Result<String, Error> {
        let mut text = String::new();
        file.read_to_string(&mut text)
            .map_err(|why| Error::io("read", &self.0, why))?;
        Ok(text)
    }
}

const BUILD_INSTRUCTIONS: &str = concat!(
    "Change no tracked file and commit nothing. Run the project's checks (tests, lint or build) ",
    "when needed to resolve a doubt about the change. Avoid repeating the builder's checks routinely. ",
    "Stop what you start. ",
    "Read what helps you judge this change. Run logs are under $XDG_STATE_HOME/board/runs/ ",
    "(default ~/.local/state/board/runs/) and board files under $BOARD_ROOT (default ~/Work/board-data). ",
    "Report concrete failures or costs, no taste."
);

const DEFINITIONS: &str = r#"- **Prompt:** the user's verbatim words stating the need (original request, words on a finding, or an answer adding a need not stated earlier). Bare option picks (`"1"`, `"OK"`, `"brief it"`) are **not** prompts — they are decisions for `Design`.
- **Finding:** a worker's verbatim words as the board records them (`board show <id>` of the brief: report finding/deviation or block question under `Questions`), never a planner-written backlog title.
- **Task:** holds **only** Prompt(s) and/or Finding(s), each preceded by one attribution line (e.g. `owner, 2026-12-01, talk t7:` or `a worker's finding in the report of brief 5 (backlog b3):`; for an answer that states a need, quote the question in the attribution line). Zero planner prose, context, or summaries — the worker's reviewer judges the diff against `Task` alone.
- **Source:** what `Fresh read` checks the brief against: the Prompt with every question and answer marked by speaker, or the Finding with any user response. For talks include the source records below through the end of the chain. Exclude side remarks, blanket approval and planner summaries."#;

#[test]
fn draft_definitions_match_the_planner_skill() {
    let skill = include_str!("../skill/my-plan.SKILL.md");
    let (_, section) = skill
        .split_once("## Prompt, Finding, Source, and Task\n")
        .unwrap();
    let (_, definitions) = section.split_once("\n- **Prompt:**").unwrap();
    let (definitions, _) = definitions.split_once("\n\n").unwrap();
    assert_eq!(format!("- **Prompt:**{definitions}"), DEFINITIONS);
}

/// What a follow-up in a kept session sends in place of the whole packet
/// when the reviewer's last turn had the same content (brief 133).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Resend {
    /// Of the packet but its note: for a build the brief's sections sent
    /// and the pending diff, for a draft read the draft and the Source
    /// records. Never of a spill's path or token, which differ per call.
    pub(crate) digest: String,
    /// The note's part of the packet, its heading included, always sent:
    /// the builder's or planner's note, or a report under review. Empty
    /// without one.
    pub(crate) note: String,
}

/// A content digest, so a session record knows an unchanged packet
/// without keeping it. Two keyed passes of std's SipHash (`DefaultHasher`
/// has fixed keys) give 128 bits without a dependency: a collision would
/// hide a change from a reviewer, and is out of reach at that width. std
/// does not promise the algorithm across releases; a new toolchain then
/// costs one whole packet, never a missed change.
fn digest(parts: &[&[u8]]) -> String {
    use std::hash::{DefaultHasher, Hasher};
    let pass = |key: u8| {
        let mut hasher = DefaultHasher::new();
        hasher.write_u8(key);
        for part in parts {
            hasher.write_usize(part.len());
            hasher.write(part);
        }
        hasher.finish()
    };
    format!("{:016x}{:016x}", pass(0), pass(1))
}

/// The draft read's packet, and its [`Resend`].
pub(crate) fn draft_prompt(
    draft: &BriefFile,
    path: &Path,
    sources: &str,
    note: Option<&str>,
) -> Result<(String, Resend), String> {
    // The rubric is for full drafts. Before queue or park records a tier,
    // use standard and let the planner supply a different intended tier.
    let tier = if draft.brief.get(WORKER).is_some() {
        draft.brief.worker()?.word().to_owned()
    } else if note.is_some() {
        format!(
            "{} unless the planner's note names another tier",
            Tier::Standard.word()
        )
    } else {
        Tier::Standard.word().to_owned()
    };
    let mut text = format!(
        "Give the stored draft a fresh read against Source and committed code. \
         Edit nothing. Run nothing writing worker state (no tests, builds, migrations or dev server). \
         Read `git show HEAD:<path>` if the tree is dirty. Report only concrete findings of these six kinds:\n\n\
         1. Design adds beyond or contradicts Source without marking it as planner's choice.\n\
         2. A Premise fails at HEAD (verified in code).\n\
         3. Verification would pass with the change wrong.\n\
         4. `Task` contains anything other than Prompt/Finding + attribution lines, or omits a need stated in Source.\n\
         5. *(Finding-based parked brief with no design talk)* A choice marked as planner's is actually a user decision (outcomes differ for the user).\n\
         6. The brief asks for a worker tier too low for the work. The requested tier is {tier}.\n\n\
         ## Definitions\n\n{DEFINITIONS}\n\n{sources}## Draft at {}\n\n{}",
        path.display(),
        String::from_utf8_lossy(&draft.brief.to_bytes()),
    );
    let digest = digest(&[text.as_bytes()]);
    let note = note.map_or_else(String::new, |note| {
        format!(
            "\n\n## Planner's note\n\nChat Source (verbatim, marked by speaker), worker tier, or earlier findings and resolutions.\n\n{note}"
        )
    });
    text.push_str(&note);
    Ok((text, Resend { digest, note }))
}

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
        project: &ProjectName,
        file: &BriefFile,
        input: BuildReview<'_>,
        preview: bool,
    ) -> Result<Prompt<'_>, Error> {
        let id = file.name.number();
        let brief = &file.brief;
        let refused = |why| Error::Refused(format!("review {id}: {why}"));
        let diff = Git::at(&self.root)
            .pending_diff()
            .map_err(|why| Error::Git(format!("review {id}: {why}")))?;
        if diff.is_empty() && matches!(input, BuildReview::Diff(_)) {
            return Err(refused("no pending diff against HEAD"));
        }
        let task = brief
            .section("Task")
            .filter(|section| section.has_text())
            .ok_or_else(|| refused("the brief has no Task"))?;
        let title = raw::lines(brief.body())
            .find(|line| !line.trim_ascii().is_empty())
            .and_then(|line| line.strip_prefix(b"# "))
            .map(<[u8]>::trim_ascii)
            .filter(|title| !title.is_empty())
            .map_or_else(|| file.name.slug().into(), String::from_utf8_lossy);
        // The Task and later amendments govern build review. Linking the
        // brief lets a reviewer consult Design without making it the rubric.
        let mut text = format!(
            "Project {project}, brief {id}: {title}. `board show {id}` prints the whole brief, including its Design.\n\n"
        );
        match input {
            BuildReview::Diff(_) => text.push_str("Judge the diff against the Task and any Amendments. "),
            BuildReview::Report(_) => text.push_str(
                "Review the draft report against the Task and any Amendments. Check whether its claims are borne out by the evidence it cites (files, commands and logs) and whether it answers the Task. ",
            ),
        }
        text.push_str(BUILD_INSTRUCTIONS);
        if matches!(input, BuildReview::Diff(_)) {
            text.push_str(" If the builder's note is a draft commit message, check each claim against the diff.");
        }
        text.push_str("\n\n");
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
        let limits = ["Out of scope", "Not doable by the worker"]
            .into_iter()
            .filter_map(|name| {
                brief
                    .section(name)
                    .filter(|section| section.has_text())
                    .map(|section| (name, section))
            });
        for (index, (name, section)) in limits.enumerate() {
            if index == 0 {
                text.push_str(
                    "\n\nA change left out for either of the following reasons is no finding.",
                );
            }
            write!(
                text,
                "\n\n## {name}\n{}",
                String::from_utf8_lossy(section.text)
            )
            .expect("writing to a String");
        }
        let digest = digest(&[text.as_bytes(), &diff]);
        let note = match input {
            BuildReview::Diff(Some(note)) => format!(
                "\n\nBuilder's note (findings and resolutions, or draft commit message)\n\n{note}"
            ),
            BuildReview::Report(report) => format!("\n\n## Draft report\n\n{report}"),
            BuildReview::Diff(None) => String::new(),
        };
        text.push_str(&note);
        if !diff.is_empty() {
            text.push_str("\n\nPending diff against HEAD\n\n");
        }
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
            resend: Resend { digest, note },
            checkout: self,
            delivery,
        })
    }
}

pub(crate) struct Prompt<'a> {
    pub(crate) text: String,
    pub(crate) resend: Resend,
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
        // Each live review locks its own directory until it finishes.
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
