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
use crate::brief::{Stamp, Status};
use crate::doc::Text;
use crate::error::{Error, Exit};
use crate::harness::{self, Work};
use crate::id::BriefId;
use crate::ops::{Assigned, RunClaim};
use crate::roster::{Agent, Roster};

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

/// Where a run is: the roster and the `PATH` that pick and find its agent,
/// the directory its output goes under, and where a note is said.
pub struct Setting<'a> {
    pub roster: &'a Roster,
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

/// The prompt line of a run `board run` starts. Only the tool knows the
/// id it claimed. Telling the worker how it was claimed and where to find
/// the run id also covers queued or parked briefs whose older Worker
/// protocol assumes a claim by `board next` and a run id in the prompt.
fn prompt(id: BriefId) -> String {
    format!(
        "Build brief {id} by its Worker protocol: \"board show {id}\" prints it. It is claimed \
         for you: do not run \"board next\". Your run id is in the brief's header, so a block \
         question needs no run line. One brief, then stop."
    )
}

fn restart_prompt(id: BriefId) -> String {
    format!(
        "Build brief {id} by its Worker protocol: \"board show {id}\" prints it. It is already \
         claimed for you: do not run \"board next\". If an earlier run worked on this started \
         brief, that run has ended. \
         Check git status and git log for what it left, including commits with Brief: {id}. \
         Uncommitted changes from the earlier run on this brief are no reason to block, even if \
         the Worker protocol asks for a clean tree. Review that work and continue or undo it. \
         Block on unrelated changes. Your run id is in the brief's header, so a block question \
         needs no run line. One brief, then stop."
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
    let assign = |tier, previous: Option<&str>| {
        let Some(agent) = setting.roster.worker(tier, setting.path, previous) else {
            return Err(format!(
                "it asks for a {tier} agent, and the roster has none installed of that tier or above"
            ));
        };
        Ok(Assigned {
            agent: agent.name.clone(),
            run: agent.harness.picks_run_id().then(|| picked.clone()),
        })
    };
    // Launch from the round that reached the remote. Sync can discover
    // that an earlier push landed after retrying the assignment.
    let (id, assigned, prompt) = match restart {
        Some(id) => (id, board.restart_run(id, &assign)?, restart_prompt(id)),
        None => match board.claim_run(&assign)? {
            RunClaim::Claimed(id, assigned) => (id, assigned, prompt(id)),
            RunClaim::Nothing(said) => return Ok((said, Exit::Ok)),
        },
    };
    let agent = setting
        .roster
        .named(&assigned.agent)
        .expect("agent from this roster");
    go(
        board,
        setting,
        id,
        agent,
        Work::Start {
            prompt: &prompt,
            run: assigned.run.as_deref(),
        },
    )
}

/// `--continue`: refused, nothing started, unless the brief is `started`
/// and its header names an agent of the roster that is installed and the
/// run to continue. A brief claimed by `next` has neither line.
fn resume(
    board: &Board,
    setting: &Setting<'_>,
    id: BriefId,
    line: &str,
) -> Result<(String, Exit), Error> {
    let refused = |why: String| Error::Refused(format!("run --continue {id}: {why}"));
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
    let agent = setting
        .roster
        .named(&name)
        .ok_or_else(|| refused(format!("agent {name} is no longer in the roster")))?;
    if !agent.installed(setting.path) {
        return Err(refused(format!(
            "agent {name}: {} is not installed",
            agent.harness.command()
        )));
    }
    go(
        board,
        setting,
        id,
        agent,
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
    let out = dir.join(format!("{id}-{}.out", file_stamp()?));
    let err = out.with_extension("err");
    let files = fs::create_dir_all(&dir)
        .and_then(|()| Ok((File::create(&out)?, File::create(&err)?)))
        .map_err(|source| format!("cannot make {}: {source}", out.display()));
    let program = harness::find(agent.harness.command(), setting.path)
        .ok_or_else(|| format!("{} is not installed", agent.harness.command()));
    let ended = files.and_then(|(out, err)| {
        let program = program?;
        if let Some(run) = known {
            (setting.notes)(format!("run {id}: {run}"));
        }
        let args = agent
            .harness
            .work(&agent.model, agent.effort.as_deref(), work, board.root())?;
        harness::work(&program, &args, board.cwd(), out, err, &|line| {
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
                    out.display()
                ));
            }
            status
        }
        Err(why) => {
            let question = format!("board run: could not start {}: {why}", agent.name);
            let question = Text::new(question.as_bytes()).expect("a question with text");
            board.block(id, &question)?;
            return Ok((said(id, "blocked", &out), Exit::Ok));
        }
    };
    let file = board.brief(id, "run")?;
    Ok(match file.status() {
        Ok(Status::Reported) => (said(id, "reported", &out), Exit::Ok),
        Ok(Status::Blocked) => (said(id, "blocked", &out), Exit::Ok),
        other => {
            let exit = match status.code() {
                Some(code) => format!("exit {code}"),
                None => "killed".to_owned(),
            };
            let word = other.map_or_else(|_| "unreadable".to_owned(), |s| s.as_str().to_owned());
            (
                said(
                    id,
                    &format!("{word}: the run ended without a report ({exit})"),
                    &out,
                ),
                Exit::Refused,
            )
        }
    })
}

/// The line `board run` prints: what became of the brief, then the
/// result file's path.
fn said(id: BriefId, what: &str, out: &Path) -> String {
    format!("{id} {what}  {}", out.display())
}

/// The start time as a file name takes it: `20261207T105635Z`.
fn file_stamp() -> Result<String, Error> {
    let now = Stamp::now()
        .ok_or_else(|| Error::Setup("the clock is outside the years 1970 to 9999".to_owned()))?;
    Ok(now.to_string().replace(['-', ':'], ""))
}

/// A new run id, as `uuidgen` makes one (version 4): the form claude's
/// `--session-id` takes. From `/dev/urandom`, on Linux and macOS alike.
fn run_id() -> Result<String, Error> {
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
            prompt(BriefId::new(66)),
            "Build brief 66 by its Worker protocol: \"board show 66\" prints it. It is claimed \
             for you: do not run \"board next\". Your run id is in the brief's header, so a \
             block question needs no run line. One brief, then stop."
        );
    }
}
