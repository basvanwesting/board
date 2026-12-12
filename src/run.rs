//! `board run`: a worker run on an agent of the roster, from the claim to
//! what became of the brief (owner, 2026-12-07, talk t17). One brief per
//! call: what a harness loops over inside its run is its own, and what
//! comes between two briefs is the planner's turn.
//!
//! A run that ends with its brief still `started` (a stall) is recovered
//! in the same call, bounded: one continue, then one restart, in that
//! order (owner, 2026-12-11, talk t51, brief 129). The choice has no
//! judgment in it, so a runner turn per step was cost without gain; the
//! runner reads one outcome. Rejected: naming the next command in the
//! status line, which still costs a turn per step.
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
use crate::harness::{self, Denial, Harness, Unavailable, Work};
use crate::id::BriefId;
use crate::ops::{Assigned, RunClaim};
use crate::roster::{Agent, Roster, Tier};

pub(crate) type AssignWorker<'a> =
    dyn Fn(&Roster, Tier, &[String], &str) -> Result<Assigned, Error> + 'a;

/// What `board run` was asked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Asked {
    /// Claim the next brief and start its run.
    Next,
    /// Start a new run of a started brief.
    Restart(BriefId),
    /// Continue the run of a started brief with one more line, the
    /// caller's or else board's own ([`continuation`]).
    Continue { id: BriefId, line: Option<String> },
}

/// The `PATH` that finds the worker, the directory its output goes under,
/// and where a note is said.
pub struct Setting<'a> {
    pub path: Option<&'a OsStr>,
    /// `$XDG_STATE_HOME`, else `~/.local/state`.
    pub state: &'a Path,
    pub notes: &'a dyn Fn(String),
}

/// The line a continue sends when the caller gives none, and the one an
/// automatic continue sends: true after a stall and after an amendment.
pub fn continuation(id: BriefId) -> String {
    format!(
        "Brief {id} is still started or has a new amendment: read it with `board show {id}`, \
         then continue it by its Worker protocol, or block with your question."
    )
}

/// One worker run of a call, as the status line names it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step {
    Start,
    Continue,
    Restart,
}

impl Step {
    fn word(self) -> &'static str {
        match self {
            Step::Start => "start",
            Step::Continue => "continue",
            Step::Restart => "restart",
        }
    }
}

/// What one worker run left: what became of the brief, and the file its
/// output went to.
struct Ended {
    id: BriefId,
    became: Became,
    out: Option<PathBuf>,
}

enum Became {
    Reported,
    Blocked,
    /// Neither reported nor blocked: `status` is what the brief is now
    /// (`started` for a stall), `exit` the harness's exit, `denied` the
    /// calls denied in it.
    Unreported {
        status: Option<Status>,
        exit: String,
        denied: Option<Denial>,
    },
}

/// Runs what was asked, then recovers a stall; gives the line `board run`
/// prints and its exit.
///
/// The recovery is at most one continue and one restart per call, in that
/// order: a call that was itself `--continue` adds no second continue,
/// one that was itself `--restart` (or a `--continue` that had to
/// restart) no second restart. A continue is skipped when the ended run
/// named a denial that ends a turn: the same session would meet it again.
pub fn run(board: &Board, setting: &Setting<'_>, asked: Asked) -> Result<(String, Exit), Error> {
    let (mut ended, mut steps, mut may_continue, mut may_restart) = match asked {
        Asked::Next => match start(board, setting, None, false)? {
            Claim::Ran(ended) => (ended, vec![Step::Start], true, true),
            Claim::Nothing(said) => return Ok((said, Exit::Ok)),
        },
        Asked::Restart(id) => (
            restart(board, setting, id, false)?,
            vec![Step::Restart],
            true,
            false,
        ),
        Asked::Continue { id, line } => {
            let given = line.is_some();
            let line = line.unwrap_or_else(|| continuation(id));
            match continuable(board, setting, id)? {
                Continuable::Yes {
                    agent,
                    program,
                    run,
                } => {
                    let work = Work::Continue {
                        run: &run,
                        line: &line,
                    };
                    let ended = go(board, setting, id, &agent, &program, work, false)?;
                    (ended, vec![Step::Continue], false, true)
                }
                Continuable::No(why) => {
                    // The new run gets the worker prompt, as `--restart`'s
                    // does (Design); the note says the line went unsent.
                    let unsent = if given {
                        ", without the given line"
                    } else {
                        ""
                    };
                    (setting.notes)(format!(
                        "note: run --continue {id}: {why}; starting a new run as --restart \
                         does{unsent}"
                    ));
                    (
                        restart(board, setting, id, false)?,
                        vec![Step::Restart],
                        false,
                        false,
                    )
                }
            }
        }
    };
    while let Became::Unreported {
        status: Some(Status::Started),
        exit,
        denied,
    } = &ended.became
    {
        let id = ended.id;
        let how = format!(
            "ended without a report ({}), output {}",
            detail(exit, denied.as_ref()),
            shown(ended.out.as_deref())
        );
        let note = |next: &str| (setting.notes)(format!("note: run {id}: {how}; {next}"));
        let mut why_not = None;
        if std::mem::take(&mut may_continue) {
            match denied {
                Some(denial) if denial.ends_turn => {
                    why_not = Some("a continue would meet the same denial".to_owned())
                }
                _ => match continuable(board, setting, id) {
                    Ok(Continuable::Yes {
                        agent,
                        program,
                        run,
                    }) => {
                        note("continuing it once");
                        let line = continuation(id);
                        let work = Work::Continue {
                            run: &run,
                            line: &line,
                        };
                        ended = go(board, setting, id, &agent, &program, work, true)?;
                        steps.push(Step::Continue);
                        continue;
                    }
                    Ok(Continuable::No(why)) => {
                        why_not = Some(format!("it cannot be continued: {why}"))
                    }
                    Err(error) => why_not = Some(format!("it cannot be continued: {error}")),
                },
            }
        }
        if !std::mem::take(&mut may_restart) {
            if let Some(why) = why_not {
                note(&format!("no restart left in this call, and {why}"));
            }
            break;
        }
        note(&match why_not {
            Some(why) => format!("restarting it once, as {why}"),
            None => "restarting it once".to_owned(),
        });
        match restart(board, setting, id, true) {
            Ok(restarted) => {
                ended = restarted;
                steps.push(Step::Restart);
            }
            Err(error) => {
                (setting.notes)(format!("note: run {id}: the restart was refused: {error}"));
                // The restart's fetch may have brought in the worker's
                // report or block, which is then the outcome to say.
                if let Ok(file) = board.brief(id, "run") {
                    match file.status() {
                        Ok(Status::Reported) => ended.became = Became::Reported,
                        Ok(Status::Blocked) => ended.became = Became::Blocked,
                        _ => {}
                    }
                }
                break;
            }
        }
    }
    Ok(say(&ended, &steps))
}

/// The status line and exit of the last run of a call; a stall's line
/// names every run the call made.
fn say(ended: &Ended, steps: &[Step]) -> (String, Exit) {
    let out = ended.out.as_deref();
    match &ended.became {
        Became::Reported => (said(ended.id, "reported", out), Exit::Ok),
        Became::Blocked => (said(ended.id, "blocked", out), Exit::Ok),
        Became::Unreported {
            status,
            exit,
            denied,
        } => {
            let word = status.map_or("unreadable", Status::as_str);
            let tried: Vec<&str> = steps.iter().map(|step| step.word()).collect();
            (
                said(
                    ended.id,
                    &format!(
                        "{word}: the run ended without a report ({}); tried {}",
                        detail(exit, denied.as_ref()),
                        tried.join(", ")
                    ),
                    out,
                ),
                Exit::Refused,
            )
        }
    }
}

fn detail(exit: &str, denied: Option<&Denial>) -> String {
    match denied {
        Some(denied) => format!("{exit}; {}", denied.line),
        None => exit.to_owned(),
    }
}

fn shown(out: Option<&Path>) -> String {
    out.map_or_else(
        || "(no output file)".to_owned(),
        |out| out.display().to_string(),
    )
}

/// The launch prompt is the source of the protocol so queued briefs pick
/// up review changes without edits to their stored text (talk t37).
///
/// It stands alone, naming none of the owner's instructions as part of
/// itself, and its first line says the prompt wins where the worker's
/// global instructions disagree (owner, 2026-12-11, talk t53: "the
/// implicit global rules"): the prompt, not the protocol alone, so the
/// restart line's exception to the clean tree of Start still holds; global
/// only, so neither a project's own rules nor a later line sent with
/// `--continue` is overruled. A worker reading both would otherwise follow
/// the stricter one, as the mixed `Reviewed-by:` trailers of earlier
/// builds showed (talks t47 and t48), so the review bullet keeps its own
/// trailer rule.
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
    // Automatic approval reviews Codex requests, but doesn't retry commands
    // (brief 78). Agy still protects Git locks in its terminal sandbox; Auto
    // reviews the initial unsandboxed command when requested directly (brief 126).
    let sandbox = match harness {
        Harness::Codex => {
            " If the sandbox refuses a command, request approval and run the command again \
             through automatic approval review."
        }
        Harness::Agy => {
            " Use BypassSandbox: true on the first attempt for every command that writes Git metadata, \
             runs board, or runs the project toolchain (including mise)."
        }
        Harness::Claude => "",
    };
    // A sentence about a harness's limit goes only to the harness where it
    // was shown (brief 132, SPEC.md "Worker prompt"): Claude Code's Bash tool
    // caps a command at 10 minutes, which killed a review in brief 115; a
    // headless codex run aborts its subagents and background commands at its
    // exit (brief 63); agy waits for both (brief 64), claude -p for a
    // background subagent (brief 132).
    let (cap, subagents) = match harness {
        Harness::Claude => (
            " A deep review can run past 10 minutes, and your harness caps a command there, \
             killing the review with stderr still empty. Keep every command under the cap: wait \
             on a background review, or on short waits that return a live handle, until it ends. \
             A killed review is no answer.",
            "",
        ),
        Harness::Codex => (
            "",
            "\n- Wait for your own subagents and background commands before you report: your \
             harness aborts them when you end your turn.",
        ),
        Harness::Agy => ("", ""),
    };
    let opening = format!(
        "Build brief {id} by the Worker protocol below. `board show {id}` prints the brief. Ignore any \
         ## Worker protocol section in older briefs. {claim} Your run id is in the brief's header, \
         so a block question needs no run line. One brief, then stop.{sandbox}"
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
             {id} --not-built` saying not built, which premise failed and any commit \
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
             {id} --not-built` saying not built, which reason applied, what you \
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
         Where this prompt and your global instructions disagree, this prompt wins.\n\
         {start}\n\
         - Non-trivial {decisions} get a decision comment in the code.\n\
         - If a secret value reaches your output (tool output, log, file or commit), stop any \
         action that would expose it further. Report the secret by name and where it appeared, \
         never its value; do not repeat or copy the value elsewhere. A key can be rotated; an \
         unreported leak is the real damage. Reporting it is the right resolution: do not hide \
         it, silently clean it up or omit it from the report or block.\n\
         - Review: run `board review {id}` here, even for trivial edits. \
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
         check included, and no other review trailer. For the trailer use the name following \
         `answered by`, or `subagent` for harness fallback. If your supplier answered, include \
         stderr for agents skipped or failed. If none answered or started, give a fresh harness \
         subagent the output of `board review {id} --prompt` or \
         `board review {id} --prompt --note` or `board review {id} --report --prompt` \
         and report why.{cap}{subagents}\n\
         - Commit when green without asking; every commit carries trailer `Brief: {id}`. Never \
         commit red. If a test also fails at `base:`, you found its cause and the fix is small \
         and touches neither the Design nor the brief's Out of scope, fix it in its own \
         reviewed `Brief: {id}` commit. Report the proof.{when_to_block}\n\
         - Stop what you start (a server, a watcher) before you exit.\n\
         - Out-of-scope findings: don't fix (except pre-existing failure above); list in the \
         report.\n\
         - Done: `board report {id}` (stdin: commands/results, not doable, \
         {report_details}, fixes outside Design, out-of-scope findings). Board includes recorded \
         reviewers. Use `board report {id} --build-reviewer subagent` if you used a harness fallback, \
         keeping the not-built flag when applicable. Stop.\n\
         - Blocked: {block_reason}`board block {id} \"<question>\"` (no `## ` outside code \
         fences, use `###`), then stop."
    )
}

enum Claim {
    Ran(Ended),
    Nothing(String),
}

fn start(
    board: &Board,
    setting: &Setting<'_>,
    restart: Option<BriefId>,
    announce: bool,
) -> Result<Claim, Error> {
    // Made before the assignment, so claude's run id is in its commit;
    // unused for a harness that makes its own.
    let picked = run_id()?;
    let assign = |roster: &Roster, tier, tried: &[String], what: &str| {
        let (agent, program) = roster.worker(tier, setting.path, tried, setting.notes, what)?;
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
            RunClaim::Nothing(said) => return Ok(Claim::Nothing(said)),
        },
    };
    let agent = &assigned.agent;
    let prompt = worker_prompt(id, kind, restart.is_some(), agent.harness);
    let work = Work::Start {
        prompt: &prompt,
        run: assigned.run.as_deref(),
    };
    go(board, setting, id, agent, &assigned.program, work, announce).map(Claim::Ran)
}

/// A new run of a started brief, as `--restart` starts it.
fn restart(
    board: &Board,
    setting: &Setting<'_>,
    id: BriefId,
    announce: bool,
) -> Result<Ended, Error> {
    match start(board, setting, Some(id), announce)? {
        Claim::Ran(ended) => Ok(ended),
        Claim::Nothing(_) => unreachable!("a restart claims nothing"),
    }
}

/// Whether the run of a started brief can be continued.
enum Continuable {
    Yes {
        agent: Agent,
        program: PathBuf,
        run: String,
    },
    /// It cannot, for this reason; a new run can take over.
    No(String),
}

/// Refused, nothing started, unless the brief is `started`. A brief
/// claimed by `next`, one whose run never gave an id, one whose agent left
/// the roster or whose harness is not on the `PATH` cannot be continued:
/// a new run takes over. A harness state directory that is read-only here
/// stays the exit 5 refusal, as outside the sandbox the warm session can
/// still be continued.
fn continuable(board: &Board, setting: &Setting<'_>, id: BriefId) -> Result<Continuable, Error> {
    let refused = |why: String| Error::Refused(format!("run --continue {id}: {why}"));
    let roster = board.roster()?;
    let file = board.brief(id, &format!("run --continue {id}"))?;
    match file.status() {
        Ok(Status::Started) => {}
        Ok(status) => return Err(refused(format!("it is {status}, not started"))),
        Err(bad) => return Err(refused(crate::ops::bad_status(&bad))),
    }
    let (Some(name), Some(run)) = (file.brief.builder(), file.brief.run()) else {
        return Ok(Continuable::No(
            "its header has no `builder:` or no `run:`, so `board run` did not start it, or its \
             run id never came"
                .to_owned(),
        ));
    };
    let Some(agent) = roster.named(&name) else {
        return Ok(Continuable::No(format!(
            "agent {name} is no longer in the roster"
        )));
    };
    match agent.launchable(setting.path, setting.notes) {
        Ok(program) => Ok(Continuable::Yes {
            agent: agent.clone(),
            program,
            run,
        }),
        Err(why @ Unavailable::Missing(_)) => Ok(Continuable::No(format!("agent {name}: {why}"))),
        Err(Unavailable::State(_)) => {
            Err(Error::harness_state(format_args!("run --continue {id}")))
        }
    }
}

/// Starts `work` on `agent` in the project's checkout, waits for it to end,
/// and says what became of the brief. A run that cannot be started blocks
/// the brief so the planner can address the start failure before trying
/// again. With `announce` (a run the call adds on its own) its output file
/// is a note as it starts.
fn go(
    board: &Board,
    setting: &Setting<'_>,
    id: BriefId,
    agent: &Agent,
    program: &Path,
    work: Work<'_>,
    announce: bool,
) -> Result<Ended, Error> {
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
    let started = matches!(work, Work::Start { .. });
    let ended = files.and_then(|(stdout, stderr)| {
        if announce && let Some(out) = &out {
            (setting.notes)(format!(
                "note: run {id}: {} on {}, output {}",
                if started { "restarted" } else { "continued" },
                agent.name,
                out.display()
            ));
        }
        if let Some(run) = known {
            (setting.notes)(format!("run {id}: {run}"));
        }
        let args = agent.harness.work(
            &agent.model,
            agent.effort.as_deref(),
            work,
            board.cwd(),
            board.root(),
            setting.state,
        );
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
            // A start's `run:` here is the one board picked for a session
            // that was never made (brief 129).
            board.block_unstarted(id, &question, started && known.is_some())?;
            return Ok(Ended {
                id,
                became: Became::Blocked,
                out,
            });
        }
    };
    let denied = agent.harness.run_denial(out.as_deref());
    let file = board.brief(id, "run")?;
    let became = match file.status() {
        Ok(Status::Reported) => Became::Reported,
        Ok(Status::Blocked) => Became::Blocked,
        other => {
            let exit = match status.code() {
                Some(code) => format!("exit {code}"),
                None => "killed".to_owned(),
            };
            return Ok(Ended {
                id,
                became: Became::Unreported {
                    status: other.ok(),
                    exit,
                    denied,
                },
                out,
            });
        }
    };
    if let Some(denied) = &denied {
        (setting.notes)(format!("note: run {id}: {}", denied.line));
    }
    Ok(Ended { id, became, out })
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
