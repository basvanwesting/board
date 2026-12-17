//! Brief and build review packets and answered rounds.

use std::fmt::Write as _;
use std::fs::{self, File};
use std::io::{self, Write as _};
use std::os::unix::fs::OpenOptionsExt as _;
use std::path::{Path, PathBuf};

use crate::board::{BuildReview, ReviewStage};
use crate::brief::{Stamp, TIER};
use crate::error::Error;
use crate::git::Git;
use crate::id::BriefId;
use crate::project::{BriefFile, ProjectName};
use crate::roster::{Asked, Tier};

pub(crate) fn save_round(
    dir: &Path,
    project: &ProjectName,
    id: BriefId,
    stage: ReviewStage<'_>,
    run: Option<&str>,
    answer: &Asked,
) -> io::Result<()> {
    let (stage, note) = match stage {
        ReviewStage::Brief { note, .. } => ("brief", note),
        ReviewStage::Build(BuildReview::Diff(note)) => ("build", note),
        ReviewStage::Build(BuildReview::Report(report)) => ("build", Some(report)),
    };
    let time = Stamp::now()
        .ok_or_else(|| io::Error::other("the clock is outside the years 1970 to 9999"))?;
    let record = serde_json::json!({
        "time": time.to_string(),
        "project": project.to_string(),
        "brief": id.get(),
        "stage": stage,
        "run": run,
        "reviewer": answer.reviewer,
        "continued": answer.continued,
        "elapsed_ms": answer.elapsed.as_millis(),
        "note": note,
        "answer": answer.text,
    });
    fs::create_dir_all(dir)?;
    let stamp = time.for_filename();
    // Keep each answer independently of the replaceable session. Exclusive
    // creation preserves rounds that finish in the same second.
    for suffix in 0..=u64::MAX {
        let path = dir.join(format!("{id}-{stage}-{stamp}-{suffix}.json"));
        let mut file = match File::options()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&path)
        {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        };
        let written = serde_json::to_writer_pretty(&mut file, &record)
            .map_err(io::Error::from)
            .and_then(|()| file.write_all(b"\n"));
        if written.is_err() {
            let _ = fs::remove_file(path);
        }
        return written;
    }
    Err(io::Error::other("review round filename suffix exhausted"))
}

const BUILD_INSTRUCTIONS: &str = concat!(
    "Change no tracked file and commit nothing. Run the project's checks (tests, lint or build) ",
    "when needed to resolve a doubt about the change. Avoid repeating the builder's checks routinely. ",
    "Stop what you start. ",
    "Read what helps you judge this change. Run logs are under $XDG_STATE_HOME/board/runs/ ",
    "(default ~/.local/state/board/runs/) and board files under $BOARD_ROOT (default ~/Work/board-data). ",
    "Report concrete failures or costs, no taste."
);

// Task is the intention in the planner's words, not a copy of the owner's (owner,
// 2026-12-14, talk t61: "it is not the words I care about, it is the
// intention"). The summary is the one place the intention can skew, so the
// fresh read checks it once against Source (rubric kind 4).
const DEFINITIONS: &str = r#"- **Source:** what the owner said or a worker's report found, as board's records below or the planner's note give it, with questions and answers marked by speaker.
- **Task:** the need and its reason in the planner's words, with no design; a light brief's Task is pasted from Source as it is."#;

/// The draft read's packet.
pub(crate) fn draft_prompt(
    draft: &BriefFile,
    path: &Path,
    sources: &str,
    note: Option<&str>,
) -> Result<String, String> {
    // The rubric is for full drafts. Before queue or park records a tier,
    // use standard and let the planner supply a different intended tier.
    let tier = if draft.brief.get(TIER).is_some() {
        draft.brief.tier()?.word().to_owned()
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
         4. `Task` states a need or reason Source lacks, omits one Source states, or contains design.\n\
         5. *(Finding-based parked brief with no design talk)* A choice marked as planner's is actually a user decision (outcomes differ for the user).\n\
         6. The brief asks for a worker tier too low for the work. The requested tier is {tier}.\n\n\
         ## Definitions\n\n{DEFINITIONS}\n\n{sources}## Draft at {}\n\n{}",
        path.display(),
        String::from_utf8_lossy(&draft.brief.to_bytes()),
    );
    if let Some(note) = note {
        write!(
            text,
            "\n\n## Planner's note\n\nChat Source (verbatim, marked by speaker), worker tier, or earlier findings and resolutions.\n\n{note}"
        )
        .expect("writing to a String");
    }
    Ok(text)
}

// A one-off has a fresh context and a single turn, so an inline patch stays
// in view. 200 KB keeps typical patches inline with room for the rest of the
// prompt and review in the smallest context used by the roster.
const INLINE_BYTES: usize = 200_000;

fn inline_limit() -> usize {
    // Let binary integration tests exercise the large-diff branch with small patches.
    #[cfg(debug_assertions)]
    if let Some(limit) = std::env::var("BOARD_TEST_REVIEW_INLINE_BYTES")
        .ok()
        .and_then(|value| value.parse::<usize>().ok())
    {
        return limit.min(INLINE_BYTES);
    }
    INLINE_BYTES
}

pub(crate) struct Checkout {
    pub(crate) root: PathBuf,
}

impl Checkout {
    pub(crate) fn open(cwd: &Path, id: BriefId) -> Result<Self, Error> {
        let git = Git::at(cwd);
        let error = |why| Error::Git(format!("review {id}: {why}"));
        let root = git.toplevel().map_err(error)?;
        Ok(Self { root })
    }

    pub(crate) fn prompt(
        &self,
        project: &ProjectName,
        file: &BriefFile,
        input: BuildReview<'_>,
        preview: bool,
    ) -> Result<String, Error> {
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
        let title = brief
            .title()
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
        match input {
            BuildReview::Diff(Some(note)) => write!(
                text,
                "\n\nBuilder's note (findings and resolutions, or draft commit message)\n\n{note}"
            )
            .expect("writing to a String"),
            BuildReview::Report(report) => {
                write!(text, "\n\n## Draft report\n\n{report}").expect("writing to a String")
            }
            BuildReview::Diff(None) => (),
        }
        if !diff.is_empty() {
            text.push_str("\n\nPending diff against HEAD\n\n");
            if !preview && diff.len() > inline_limit() {
                // Point the reviewer at the checkout instead of writing a temp patch file
                // or requiring a nonce token (brief 145): the reviewer already runs in the
                // checkout with git available, avoiding temp-file cleanup and compliance gates.
                writeln!(
                    text,
                    "The pending diff is large ({} bytes) and is not inlined. Inspect all \
                     pending changes directly in the checkout before judging: `git diff --cached HEAD` \
                     for staged edits, `git diff` for unstaged edits, and the contents of unignored \
                     untracked files from `git status`.",
                    diff.len()
                )
                .expect("writing to a String");
            } else {
                text.push_str(&String::from_utf8_lossy(&diff));
            }
        }
        Ok(text)
    }
}
