//! `board run`: a worker run on an agent of the roster, from the claim to
//! what became of the brief (owner, 2026-12-07, talk t17). One run per
//! call: what a harness loops over inside its run is its own, and what
//! comes between two briefs is the planner's turn.
//!
//! The board is the test of what happened, not the harness's exit status:
//! a run reports or blocks through `board`, and only the brief says which.

use std::ffi::OsStr;
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};

use crate::board::Board;
use crate::brief::{BriefKind, Stamp, Status};
use crate::doc::Text;
use crate::error::{Error, Exit};
use crate::harness::{self, Harness, Unavailable, Work};
use crate::id::BriefId;
use crate::ops::{Assigned, RunClaim};
use crate::roster::{Agent, Roster, Tier};

pub(crate) type AssignWorker<'a> =
    dyn Fn(&Roster, Tier, Option<&str>, &str) -> Result<Assigned, Error> + 'a;

/// What `board run` was asked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Asked {
    /// Claim the next brief and start its run.
    Next,
    /// Start a new run of a started brief.
    Restart(BriefId),
    /// Continue the run of a started brief with one more line.
    Continue { id: BriefId, line: String },
}

/// The `PATH` that finds the worker, the directory its output goes under,
/// and where a note is said.
pub struct Setting<'a> {
    pub path: Option<&'a OsStr>,
    /// `$XDG_STATE_HOME`, else `~/.local/state`.
    pub state: &'a Path,
    pub notes: &'a dyn Fn(String),
}

/// Runs what was asked; gives the line `board run` prints and its exit.
pub fn run(board: &Board, setting: &Setting<'_>, asked: Asked) -> Result<(String, Exit), Error> {
    match asked {
        Asked::Next => start(board, setting, None),
        Asked::Restart(id) => start(board, setting, Some(id)),
        Asked::Continue { id, line } => resume(board, setting, id, &line),
    }
}

/// The launch prompt is the source of the protocol so queued briefs pick
/// up review changes without edits to their stored text (talk t37).
///
/// Its review bullet says outright that it replaces the global
/// instructions' review rules (owner, 2026-12-10, talks t47 and t48):
/// those describe one session with its own subagent and one reviewer,
/// and a worker reading both would otherwise follow the stricter one,
/// as the mixed `Reviewed-by:` trailers of earlier builds showed.
pub fn worker_prompt(id: BriefId, kind: BriefKind, restart: bool, harness: Harness) -> String {
    let claim = if restart {
        format!(
            "It is already claimed for you: do not run `board next`. If an earlier run worked on \
             this started brief, that run has ended. Check git status and git log for what it left, \
             including commits with Brief: {id}. Uncommitted changes from the earlier run on this \
             brief are no reason to block, even if the Worker protocol asks for a clean tree. \
             Review that work and continue or undo it. Block on unrelated changes."
        )
    } else {
        "It is claimed for you: do not run `board next`.".to_owned()
    };
    // Agy still protects Git locks in its terminal sandbox. Auto reviews
    // the initial unsandboxed command when the worker requests it directly.
    let terminal = if harness == Harness::Agy {
        " Use BypassSandbox: true on the first attempt for every command that writes Git metadata, \
         runs board, or runs the project toolchain (including mise)."
    } else {
        ""
    };
    let opening = format!(
        "Build brief {id} by the Worker protocol below. `board show {id}` prints the brief. Ignore any \
         ## Worker protocol section in older briefs. {claim} Your run id is in the brief's header, \
         so a block question needs no run line. One brief, then stop.{terminal}"
    );
    let start = match kind {
        BriefKind::Full => {
            "- Start: `git status` is clean and the premises hold at HEAD; otherwise block \
            (Blocked line below) and don't improvise."
                .to_owned()
        }
        BriefKind::ParkedFull => format!(
            "- Start: `git status` is clean, otherwise block (Blocked line below). If a premise \
             fails at HEAD or during the build, undo your uncommitted changes and `board report \
             {id} --not-built` (or `board report {id} --not-built --reviewer <name>` if a commit \
             was already made and reviewed) saying not built, which premise failed and any commit \
             already made, then stop. If `board` refuses because another brief waits on {id}, \
             block instead (Blocked line below)."
        ),
        BriefKind::Light => format!(
            "- Start: `git status` is clean, otherwise block (Blocked line below).\n\
             - Impact analysis first: find every site the change touches (tests, parallel dirs, \
             variant names, docs) before editing, verifying planner's notes against code. An \
             inaccurate note is not a blocker — follow Task and code, and note it in the report.\n\
             - Do not hold the queue: if analysis or build reveals a user decision (outcomes \
             differ), a change too large for focused tests to bound, stale Task premise, or \
             anything else that would normally block, undo uncommitted changes and `board report \
             {id} --not-built` (or `board report {id} --not-built --reviewer <name>` if a commit \
             was already made and reviewed) saying not built, which reason applied, what you \
             found, and any commit already made, then stop. If `board` refuses because another \
             brief waits on {id}, block instead (Blocked line below)."
        ),
    };
    let (decisions, when_to_block, report_details, block_reason) = if kind == BriefKind::Light {
        (
            "choices",
            "",
            "worker choices outside Task, inaccurate planner notes",
            "for a dirty tree or a dependent brief, ",
        )
    } else {
        (
            "Design decisions",
            " Block only for what needs a person (a decision, failed premise per Start, broken \
             design, unknown failure cause, or a fix too large or touching Design or Out of scope).",
            "Design deviations",
            "",
        )
    };
    format!(
        "{opening}\n\n## Worker protocol\n\
         {start}\n\
         - Implement under the commit loop of your global instructions. Non-trivial \
         {decisions} get a decision comment in the code.\n\
         - If a secret value reaches your output (tool output, log, file or commit), stop any \
         action that would expose it further. Report the secret by name and where it appeared, \
         never its value; do not repeat or copy the value elsewhere. A key can be rotated; an \
         unreported leak is the real damage. Reporting it is the right resolution: do not hide \
         it, silently clean it up or omit it from the report or block.\n\
         - Review: on a board brief this bullet replaces the review rules of your global \
         instructions, which are written for a standalone session (its own subagent, one \
         reviewer for diff and message). Run `board review {id}` here, even for trivial edits. \
         For a build that leaves no change to commit, run `board review {id} --report` with \
         the draft report on stdin. For a follow-up, send the revised report with findings and \
         resolutions below it, using `board review {id} --report` again. \
         It tries other suppliers at your tier or above first. For a diff review's round two or \
         a commit message claim check, run `board review {id} --note` with findings and resolutions or \
         the draft commit message on stdin. Within this run a follow-up continues the \
         reviewer's session when it can, for its warm context, and selects afresh when it \
         cannot. Whenever you want another reviewer, for any reason, ask for one with \
         `board review {id} --fresh`, `board review {id} --fresh --note` or \
         `board review {id} --report --fresh` as applicable. Each commit carries \
         one `Reviewed-by: <name>` trailer per distinct reviewer of that commit, its message \
         check included, and no other review trailer. If your supplier answered, include \
         stderr for agents skipped or failed. If none answered or started, give a fresh harness \
         subagent the output of `board review {id} --prompt` or \
         `board review {id} --prompt --note` or `board review {id} --report --prompt` \
         and report why. A deep review can run past 10 \
         minutes, and a harness that caps a command there kills the review with stderr still \
         empty. Keep every command under the cap: wait on a background review, or on short \
         waits that return a live handle, until it ends. A killed review is no answer.\n\
         - Wait for your own subagents before you report (some harnesses kill them on exit).\n\
         - Commit when green without asking; every commit carries trailer `Brief: {id}`. Never \
         commit red. If a test also fails at `base:`, you found its cause and the fix is small \
         and touches neither the Design nor the brief's Out of scope, fix it in its own \
         reviewed `Brief: {id}` commit. Report the proof.{when_to_block}\n\
         - Dev server checks (Playwright with installed Chrome/Chromium, Tidewave, probes): \
         check port first, else start `bin/dev` in background and stop it before exiting.\n\
         - Out-of-scope findings: don't fix (except pre-existing failure above); list in the \
         report.\n\
         - Done: `board report {id} --reviewer <name>` (stdin: commands/results, not doable, \
         {report_details}, fixes outside Design, out-of-scope findings). Name every reviewer \
         of the build, across its commits, once each in review order. Take names after \
         stderr's `answered by` before any `, of <supplier>: ...` suffix, or `subagent` for \
         harness fallback. Comma-separate names. Omit the reviewer flag for unreviewed not-built \
         reports. Stop.\n\
         - Blocked: {block_reason}`board block {id} \"<question>\"` (no `## ` outside code \
         fences, use `###`), then stop."
    )
}

fn start(
    board: &Board,
    setting: &Setting<'_>,
    restart: Option<BriefId>,
) -> Result<(String, Exit), Error> {
    // Made before the assignment, so claude's run id is in its commit;
    // unused for a harness that makes its own.
    let picked = run_id()?;
    let assign = |roster: &Roster, tier, previous: Option<&str>, what: &str| {
        let (agent, program) = roster.worker(tier, setting.path, previous, setting.notes, what)?;
        Ok(Assigned {
            agent: agent.clone(),
            program,
            run: agent.harness.picks_run_id().then(|| picked.clone()),
        })
    };
    // Launch from the round that reached the remote. Sync can discover
    // that an earlier push landed after retrying the assignment.
    let (id, assigned, kind) = match restart {
        Some(id) => {
            let (assigned, kind) = board.restart_run(id, &assign)?;
            (id, assigned, kind)
        }
        None => match board.claim_run(&assign)? {
            RunClaim::Claimed(id, assigned, kind) => (id, assigned, kind),
            RunClaim::Nothing(said) => return Ok((said, Exit::Ok)),
        },
    };
    let agent = &assigned.agent;
    let prompt = worker_prompt(id, kind, restart.is_some(), agent.harness);
    go(
        board,
        setting,
        id,
        agent,
        &assigned.program,
        Work::Start {
            prompt: &prompt,
            run: assigned.run.as_deref(),
        },
    )
}

/// `--continue`: refused, nothing started, unless the brief is `started`
/// and its header names an agent of the roster that can start and the
/// run to continue. A brief claimed by `next` has neither line.
fn resume(
    board: &Board,
    setting: &Setting<'_>,
    id: BriefId,
    line: &str,
) -> Result<(String, Exit), Error> {
    let refused = |why: String| Error::Refused(format!("run --continue {id}: {why}"));
    let roster = board.roster()?;
    let file = board.brief(id, &format!("run --continue {id}"))?;
    match file.status() {
        Ok(Status::Started) => {}
        Ok(status) => return Err(refused(format!("it is {status}, not started"))),
        Err(bad) => return Err(refused(crate::ops::bad_status(&bad))),
    }
    let (Some(name), Some(run)) = (file.brief.agent(), file.brief.run()) else {
        return Err(refused(
            "its header has no `agent:` or no `run:`, so `board run` did not start it, or its \
             run id never came"
                .to_owned(),
        ));
    };
    let agent = roster
        .named(&name)
        .ok_or_else(|| refused(format!("agent {name} is no longer in the roster")))?;
    let program = match agent.launchable(setting.path, setting.notes) {
        Ok(program) => program,
        Err(why @ Unavailable::Missing(_)) => return Err(refused(format!("agent {name}: {why}"))),
        Err(Unavailable::State(_)) => {
            return Err(Error::harness_state(format_args!("run --continue {id}")));
        }
    };
    go(
        board,
        setting,
        id,
        agent,
        &program,
        Work::Continue { run: &run, line },
    )
}

/// Starts `work` on `agent` in the project's checkout, waits for it to end,
/// and says what became of the brief. A run that cannot be started blocks
/// the brief so the planner can address the start failure before trying again.
fn go(
    board: &Board,
    setting: &Setting<'_>,
    id: BriefId,
    agent: &Agent,
    program: &Path,
    work: Work<'_>,
) -> Result<(String, Exit), Error> {
    let known = match work {
        Work::Start { run, .. } => run,
        Work::Continue { run, .. } => Some(run),
    };
    let dir = setting
        .state
        .join("board")
        .join("runs")
        .join(board.project().to_string());
    let stamp = file_stamp()?;
    let files = fs::create_dir_all(&dir)
        .map_err(|source| format!("cannot make {}: {source}", dir.display()))
        .and_then(|()| {
            create_output_files(&dir, id, &stamp)
                .map_err(|source| format!("cannot make run output: {source}"))
        });
    let (out, files) = match files {
        Ok((out, stdout, stderr)) => (Some(out), Ok((stdout, stderr))),
        Err(error) => (None, Err(error)),
    };
    let ended = files.and_then(|(stdout, stderr)| {
        if let Some(run) = known {
            (setting.notes)(format!("run {id}: {run}"));
        }
        let args = agent
            .harness
            .work(&agent.model, agent.effort.as_deref(), work, board.root());
        harness::work(program, &args, board.cwd(), stdout, stderr, &|line| {
            if known.is_some() {
                return;
            }
            match agent.harness.run_id(line) {
                Some(run) => match board.set_run(id, &run) {
                    Ok(()) => (setting.notes)(format!("run {id}: {run}")),
                    Err(error) => {
                        (setting.notes)(format!("note: run {id}: {run} not written: {error}"));
                    }
                },
                None => (setting.notes)(format!(
                    "note: run {id}: no run id in the first line of {}'s output, so it cannot \
                     be continued",
                    agent.harness.command()
                )),
            }
        })
    });
    let status = match ended {
        Ok((status, copied)) => {
            if let Some(error) = copied {
                (setting.notes)(format!(
                    "note: run {id}: its output not copied whole to {}: {error}",
                    out.as_deref()
                        .expect("output files were reserved")
                        .display()
                ));
            }
            status
        }
        Err(why) => {
            let question = format!("board run: could not start {}: {why}", agent.name);
            let question = Text::new(question.as_bytes()).expect("a question with text");
            board.block(id, &question)?;
            return Ok((said(id, "blocked", out.as_deref()), Exit::Ok));
        }
    };
    let denied = agent.harness.run_denial(out.as_deref());
    let file = board.brief(id, "run")?;
    Ok(match file.status() {
        Ok(Status::Reported) => {
            if let Some(denied) = &denied {
                (setting.notes)(format!("note: run {id}: {denied}"));
            }
            (said(id, "reported", out.as_deref()), Exit::Ok)
        }
        Ok(Status::Blocked) => {
            if let Some(denied) = &denied {
                (setting.notes)(format!("note: run {id}: {denied}"));
            }
            (said(id, "blocked", out.as_deref()), Exit::Ok)
        }
        other => {
            let exit = match status.code() {
                Some(code) => format!("exit {code}"),
                None => "killed".to_owned(),
            };
            let detail = match &denied {
                Some(denied) => format!("{exit}; {denied}"),
                None => exit,
            };
            let word = other.map_or_else(|_| "unreadable".to_owned(), |s| s.as_str().to_owned());
            (
                said(
                    id,
                    &format!("{word}: the run ended without a report ({detail})"),
                    out.as_deref(),
                ),
                Exit::Refused,
            )
        }
    })
}

/// Reserves a unique output pair. The timestamp is readable in the name;
/// the numeric suffix handles runs that start within the same second. The
/// exclusive creates also make simultaneous starts choose different names.
fn create_output_files(
    dir: &Path,
    id: BriefId,
    stamp: &str,
) -> std::io::Result<(PathBuf, File, File)> {
    let mut suffix = 0u64;
    loop {
        let name = if suffix == 0 {
            format!("{id}-{stamp}")
        } else {
            format!("{id}-{stamp}-{suffix}")
        };
        let out = dir.join(format!("{name}.out"));
        let err = dir.join(format!("{name}.err"));
        match File::options().write(true).create_new(true).open(&out) {
            Ok(stdout) => match File::options().write(true).create_new(true).open(&err) {
                Ok(stderr) => return Ok((out, stdout, stderr)),
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                    fs::remove_file(&out).map_err(|error| at_path(&out, error))?;
                    suffix = suffix.checked_add(1).ok_or_else(|| {
                        std::io::Error::other("run output filename suffix exhausted")
                    })?;
                }
                Err(error) => {
                    let _ = fs::remove_file(&out);
                    return Err(at_path(&err, error));
                }
            },
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                suffix = suffix
                    .checked_add(1)
                    .ok_or_else(|| std::io::Error::other("run output filename suffix exhausted"))?;
            }
            Err(error) => return Err(at_path(&out, error)),
        }
    }
}

fn at_path(path: &Path, error: std::io::Error) -> std::io::Error {
    std::io::Error::new(error.kind(), format!("{}: {error}", path.display()))
}

/// The line `board run` prints: what became of the brief, then the
/// result file's path.
fn said(id: BriefId, what: &str, out: Option<&Path>) -> String {
    match out {
        Some(out) => format!("{id} {what}  {}", out.display()),
        None => format!("{id} {what}  (no output file)"),
    }
}

/// The start time as a file name takes it: `20261207T105635Z`.
fn file_stamp() -> Result<String, Error> {
    let now = Stamp::now()
        .ok_or_else(|| Error::Setup("the clock is outside the years 1970 to 9999".to_owned()))?;
    Ok(now.to_string().replace(['-', ':'], ""))
}

/// A new run id, as `uuidgen` makes one (version 4): the form claude's
/// `--session-id` takes. From `/dev/urandom`, on Linux and macOS alike.
pub(crate) fn run_id() -> Result<String, Error> {
    let source = Path::new("/dev/urandom");
    let mut bytes = [0u8; 16];
    File::open(source)
        .and_then(|mut file| file.read_exact(&mut bytes))
        .map_err(|error| Error::io("read", source, error))?;
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    let hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    Ok(format!(
        "{}-{}-{}-{}-{}",
        &hex[..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..]
    ))
}

/// Where run output goes: `$XDG_STATE_HOME`, else `home/.local/state`.
pub fn state_dir(home: &Path) -> PathBuf {
    std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .filter(|dir| dir.is_absolute())
        .unwrap_or_else(|| home.join(".local").join("state"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_run_id_is_a_version_4_uuid() {
        let id = run_id().unwrap();
        assert_ne!(id, run_id().unwrap());
        let groups: Vec<usize> = id.split('-').map(str::len).collect();
        assert_eq!(groups, [8, 4, 4, 4, 12]);
        assert_eq!(&id[14..15], "4");
        assert!("89ab".contains(&id[19..20]), "{id}");
    }

    #[test]
    fn prompt_identifies_the_claimed_brief_and_points_to_the_run_id() {
        assert_eq!(
            worker_prompt(BriefId::new(66), BriefKind::Full, false, Harness::Claude)
                .split_once("\n\n")
                .unwrap()
                .0,
            "Build brief 66 by the Worker protocol below. `board show 66` prints the brief. Ignore any \
             ## Worker protocol section in older briefs. It is claimed for you: do not run `board next`. \
             Your run id is in the brief's header, so a block question needs no run line. One brief, then stop."
        );
    }

    #[test]
    fn output_files_with_the_same_stamp_get_distinct_names() {
        let dir = std::env::temp_dir().join(format!("board-run-{}", run_id().unwrap()));
        fs::create_dir(&dir).unwrap();
        fs::write(dir.join("7-20261207T105635Z.err"), "previous stderr").unwrap();
        let first = create_output_files(&dir, BriefId::new(7), "20261207T105635Z").unwrap();
        let second = create_output_files(&dir, BriefId::new(7), "20261207T105635Z").unwrap();
        assert_eq!(first.0.file_name().unwrap(), "7-20261207T105635Z-1.out");
        assert_eq!(second.0.file_name().unwrap(), "7-20261207T105635Z-2.out");
        assert!(!dir.join("7-20261207T105635Z.out").exists());
        drop((first.1, first.2, second.1, second.2));
        assert_eq!(
            fs::read_to_string(dir.join("7-20261207T105635Z.err")).unwrap(),
            "previous stderr"
        );
        fs::remove_dir_all(dir).unwrap();
    }
}
