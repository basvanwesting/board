//! The reviewer session a review stage keeps for its follow-ups (owner,
//! 2026-12-10, talks t47 and t48): a second round or a changed message
//! prefers the reviewer that answered before, for its warm context.
//!
//! A record on this machine, not on the board: a harness session lives in
//! the harness's own state here, and a board write from `board review`
//! would take the board-data lock and push mid-run (SPEC.md, Commands,
//! Review sessions). One file per project, brief and stage under the state
//! directory, beside the run output; it names the checkout and, for a
//! build, the worker run it belongs to. A record of another checkout or run is not
//! this scope's, so the read is fresh and its answer replaces the record.
//!
//! Reuse is a preference, never a requirement: a record that is missing,
//! unreadable or of another scope reads as none, and one that cannot be
//! written costs a note and the next call's warm context, not the review.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use crate::id::BriefId;
use crate::project::ProjectName;

/// The two reviews of a brief: of its draft, and of a worker run's build.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Stage<'a> {
    Brief,
    /// `run` is the worker run's id, the brief's `run:`.
    Build {
        run: &'a str,
    },
}

/// What a kept session belongs to, and where its record is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Scope {
    file: PathBuf,
    checkout: String,
    run: Option<String>,
}

/// The reviewer that answered and its harness session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Kept {
    pub(crate) agent: String,
    pub(crate) session: String,
}

fn review_dir(state: &Path, project: &ProjectName) -> PathBuf {
    state
        .join("board")
        .join("reviews")
        .join(project.to_string())
}

impl Scope {
    /// `state` is `$XDG_STATE_HOME`, else `~/.local/state`; `checkout` the
    /// directory the reviewer runs in, which is where a harness looks a
    /// session up.
    pub(crate) fn new(
        state: &Path,
        project: &ProjectName,
        brief: BriefId,
        stage: Stage<'_>,
        checkout: &Path,
    ) -> Self {
        let (name, run) = match stage {
            Stage::Brief => ("brief", None),
            Stage::Build { run } => ("build", Some(run.to_owned())),
        };
        Self {
            file: review_dir(state, project).join(format!("{brief}-{name}")),
            checkout: checkout.display().to_string(),
            run,
        }
    }

    /// The session kept for this scope, if the record is this scope's.
    pub(crate) fn kept(&self) -> Option<Kept> {
        let text = fs::read_to_string(&self.file).ok()?;
        let value = |key: &str| {
            text.lines()
                .find_map(|line| line.strip_prefix(key)?.strip_prefix(": "))
        };
        if value("checkout") != Some(self.checkout.as_str()) || value("run") != self.run.as_deref()
        {
            return None;
        }
        let kept = Kept {
            agent: value("agent")?.to_owned(),
            session: value("session")?.to_owned(),
        };
        // The id becomes an argument of the harness: never an option.
        usable(&kept.session).then_some(kept)
    }

    pub(crate) fn keep(&self, kept: &Kept) -> io::Result<()> {
        if !usable(&kept.session) {
            return self.forget();
        }
        let mut text = format!(
            "agent: {}\nsession: {}\ncheckout: {}\n",
            kept.agent, kept.session, self.checkout
        );
        if let Some(run) = &self.run {
            text.push_str(&format!("run: {run}\n"));
        }
        if let Some(dir) = self.file.parent() {
            fs::create_dir_all(dir)?;
        }
        fs::write(&self.file, text)
    }

    /// Drops the record: the reviewer that answered last kept no session,
    /// so a follow-up must not continue an earlier reviewer's.
    pub(crate) fn forget(&self) -> io::Result<()> {
        match fs::remove_file(&self.file) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
            _ => Ok(()),
        }
    }
}

/// An id as the three harnesses make them: a UUID's characters.
fn usable(session: &str) -> bool {
    !session.is_empty()
        && !session.starts_with('-')
        && session
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scope(state: &Path, project: &str, brief: u32, stage: Stage<'_>, checkout: &str) -> Scope {
        Scope::new(
            state,
            &ProjectName::parse(project).unwrap(),
            BriefId::new(brief),
            stage,
            Path::new(checkout),
        )
    }

    fn kept(session: &str) -> Kept {
        Kept {
            agent: "codex-deep".to_owned(),
            session: session.to_owned(),
        }
    }

    #[test]
    fn a_session_is_kept_for_its_project_brief_stage_checkout_and_run_alone() {
        let dir = tempfile::tempdir().unwrap();
        let state = dir.path();
        let build = Stage::Build { run: "r1" };
        let own = scope(state, "shop", 7, build, "/work/shop");
        assert_eq!(own.kept(), None);
        own.keep(&kept("s-1")).unwrap();
        assert_eq!(own.kept(), Some(kept("s-1")));
        // Each differs from `own` in one part of the scope.
        for other in [
            scope(state, "store", 7, build, "/work/shop"),
            scope(state, "shop", 8, build, "/work/shop"),
            scope(state, "shop", 7, Stage::Brief, "/work/shop"),
            scope(state, "shop", 7, build, "/work/other"),
            scope(state, "shop", 7, Stage::Build { run: "r2" }, "/work/shop"),
        ] {
            assert_eq!(other.kept(), None, "{other:?}");
        }
        // A new run's reviewer replaces the old run's record.
        let next = scope(state, "shop", 7, Stage::Build { run: "r2" }, "/work/shop");
        next.keep(&kept("s-2")).unwrap();
        assert_eq!(next.kept(), Some(kept("s-2")));
        assert_eq!(own.kept(), None);
        next.forget().unwrap();
        next.forget().unwrap();
        assert_eq!(next.kept(), None);
    }

    #[test]
    fn a_brief_stage_record_is_no_build_stage_record_with_a_run_line_added() {
        let dir = tempfile::tempdir().unwrap();
        let brief = scope(dir.path(), "shop", 7, Stage::Brief, "/work/shop");
        brief.keep(&kept("s-1")).unwrap();
        fs::write(
            &brief.file,
            "agent: a\nsession: s-1\ncheckout: /work/shop\nrun: r1\n",
        )
        .unwrap();
        assert_eq!(brief.kept(), None);
    }

    #[test]
    fn an_id_that_would_read_as_an_option_is_never_kept_or_continued() {
        let dir = tempfile::tempdir().unwrap();
        let scope = scope(dir.path(), "shop", 7, Stage::Brief, "/work/shop");
        scope.keep(&kept("s-1")).unwrap();
        scope.keep(&kept("--dangerous")).unwrap();
        assert!(!scope.file.exists());
        for text in [
            "agent: a\nsession: --dangerous\ncheckout: /work/shop\n",
            "agent: a\nsession: two words\ncheckout: /work/shop\n",
            "agent: a\nsession: \ncheckout: /work/shop\n",
            "session: s-1\ncheckout: /work/shop\n",
            "",
        ] {
            fs::write(&scope.file, text).unwrap();
            assert_eq!(scope.kept(), None, "{text:?}");
        }
    }

    #[test]
    fn a_legacy_digest_line_is_ignored_when_reading_and_not_written_back() {
        let dir = tempfile::tempdir().unwrap();
        let scope = scope(
            dir.path(),
            "shop",
            7,
            Stage::Build { run: "r1" },
            "/work/shop",
        );
        fs::create_dir_all(scope.file.parent().unwrap()).unwrap();
        fs::write(
            &scope.file,
            "agent: codex-deep\nsession: s-1\ncheckout: /work/shop\nrun: r1\ndigest: deadbeef\n",
        )
        .unwrap();
        assert_eq!(scope.kept(), Some(kept("s-1")));
        scope.keep(&kept("s-1")).unwrap();
        assert!(!fs::read_to_string(&scope.file).unwrap().contains("digest:"));
    }
}
