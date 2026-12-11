//! What each write command does to a project, given the ids it was
//! allocated: no git and no files, so every rule of a command is tested
//! without either. The write loop in `sync.rs` loads the project, runs one of
//! these and commits what it changed.

use std::fmt;
use std::num::NonZeroUsize;
use std::path::PathBuf;

use crate::after;
use crate::brief::{
    AMENDMENTS, BadStatus, Brief, BriefBody, BriefKind, QUESTIONS, SECTIONS, Stamp, Status,
    Transition, TransitionError,
};
use crate::doc::{EntryText, Text};
use crate::error::Error;
use crate::git::Oid;
use crate::id::{BacklogId, BriefId, ChoreId, ItemId, ListId, ListKind, TalkFrom, TalkId};
use crate::item::{self, Body, Item};
use crate::list::{FindError, Line};
use crate::project::{BoardPath, BriefFile, BriefName, Place, Project, Slug};
use crate::roster::{self, Agent, Roster, Tier};
use crate::talk::{Speaker, Talk, TalkFile, TalkMoveError, TalkPlace, TalkStatus, TalkTransition};

/// The sections a brief needs text in before it is queued ([`SECTIONS`]).
fn required_sections() -> impl Iterator<Item = &'static str> {
    SECTIONS.iter().map(|(name, _)| *name)
}

/// Adds brief `number`, marked when `light` ([`Brief::light`]), with the
/// planner's `body` or the scaffold ([`Brief::new`]); gives its path.
pub(crate) fn new_brief(
    project: &mut Project,
    number: BriefId,
    slug: &Slug,
    base: &Oid,
    now: Stamp,
    light: bool,
    body: Option<&BriefBody>,
) -> BoardPath {
    let file = BriefFile {
        name: BriefName::new(number, slug),
        place: Place::Open,
        brief: Brief::new(number, base.as_str(), now, light, body),
    };
    let path = file.path(project.name());
    project.create_brief(file);
    path
}

/// What `queue` is asked besides the brief.
#[derive(Debug, Clone, Copy, Default)]
pub struct Queueing<'a> {
    /// What it waits on (`--after`).
    pub after: Option<ItemId>,
    /// Put it first in the queue (`--first`).
    pub first: bool,
    /// The tier of agent it asks for (`--worker`).
    pub worker: Option<Tier>,
    pub planning: Planning<'a>,
}

/// Attribution supplied when a planner hands off a finished draft.
#[derive(Debug, Clone, Copy, Default)]
pub struct Planning<'a> {
    pub planner: Option<&'a Line>,
    pub default_planner: Option<&'a Line>,
    pub plan_reviewer: Option<&'a [Line]>,
}

impl Planning<'_> {
    fn is_explicit(self) -> bool {
        self.planner.is_some() || self.plan_reviewer.is_some()
    }

    fn record(
        self,
        brief: &mut Brief,
        load_roster: &impl Fn() -> Result<Roster, Error>,
        load_reviewers: &impl Fn() -> Result<Vec<Line>, Error>,
        number: BriefId,
        refused: impl Fn(String) -> Error,
    ) -> Result<(), Error> {
        // The environment fills a missing draft key. Only the flag replaces one.
        let existing = brief.planner();
        let planner = self.planner.or_else(|| {
            if existing.is_some() {
                None
            } else {
                self.default_planner
            }
        });
        let guidance = format!("use a roster name from {} (`board agents`)", roster::FILE);
        let effective = planner
            .map(Line::as_str)
            .or(existing.as_deref())
            .ok_or_else(|| refused(format!("the draft has no planner; {guidance}")))?;
        let roster = load_roster()?;
        if roster.named(effective).is_none() {
            return Err(refused(format!(
                "planner `{effective}` is unknown; {guidance}"
            )));
        }
        if let Some(name) = planner {
            brief.set_planner(name);
        }
        let mut names = load_reviewers()?;
        names.extend_from_slice(self.plan_reviewer.unwrap_or_default());
        if !names.is_empty() {
            brief.set_plan_reviewer(&names);
        } else if !brief.light() {
            return Err(refused(format!(
                "the full brief has no plan reviewer; give it a fresh read with `board review {number} --brief --source <id>`"
            )));
        }
        Ok(())
    }
}

/// Queues a draft whose required sections hold text, writing the requested wait,
/// queue priority and worker tier, or puts a queued brief first.
/// Gives what `queue` prints.
///
/// `--first` on a queued brief stands alone (planner, 2026-11-26): its
/// worker tier was fixed when it was queued, and what it waits on has its own
/// command. Its `queued:` time stays: the counter is what puts it first.
pub(crate) fn queue(
    project: &mut Project,
    number: BriefId,
    asked: Queueing<'_>,
    now: Stamp,
    load_roster: &impl Fn() -> Result<Roster, Error>,
    load_reviewers: &impl Fn() -> Result<Vec<Line>, Error>,
) -> Result<String, Error> {
    let Queueing {
        after,
        first,
        worker,
        planning,
    } = asked;
    let refused = |why: String| Error::Refused(format!("queue {number}: {why}"));
    let file = project
        .find_brief(number)
        .map_err(|why| refused(no_brief(number, why)))?;
    match file.status() {
        Ok(Status::Draft) => {}
        Ok(Status::Queued) if first => {
            if after.is_some() || worker.is_some() || planning.is_explicit() {
                return Err(refused(
                    "it is queued, so --first stands alone: --worker, --planner and \
                     --plan-reviewer are for drafts, and `board after` changes what it waits on"
                        .to_owned(),
                ));
            }
            // First already, alone at the top: no write, so a press of `F`
            // too many is no commit and no push.
            let others = project
                .briefs()
                .iter()
                .filter(|other| other.name.number() != number)
                .filter(|other| other.status() == Ok(Status::Queued))
                .filter_map(BriefFile::first)
                .max();
            if let Some(mine) = file.first()
                && others.is_none_or(|others| others < mine)
            {
                return Ok(format!("{number} first"));
            }
            let counter = next_first(project);
            project
                .brief_mut(number)
                .map_err(|why| refused(no_brief(number, why)))?
                .brief
                .set_first(counter);
            return Ok(format!("{number} first"));
        }
        Ok(Status::Queued) if after.is_some() => {
            return Err(refused(format!(
                "it is queued; `board after {number} <id>` changes what it waits on"
            )));
        }
        Ok(Status::Parked) => {
            if after.is_some() || worker.is_some() || planning.is_explicit() {
                return Err(refused(
                    "it is parked: --after, --worker, --planner and --plan-reviewer belong \
                     on `park`, and `board after` changes what it waits on"
                        .to_owned(),
                ));
            }
            // What `park` asked of it, asked again: a parked brief is edited
            // or placed by hand, and is built with nobody watching.
            written(project, number, None).map_err(refused)?;
            let counter = first.then(|| next_first(project));
            let file = project
                .brief_mut(number)
                .map_err(|why| refused(no_brief(number, why)))?;
            if let Some(counter) = counter {
                file.brief.set_first(counter);
            }
            file.transition(Transition::Queue, now)
                .map_err(|error| refused(not_moved(&error, Status::Parked)))?;
            return Ok(if first {
                format!("queued {number}, first")
            } else {
                format!("queued {number}")
            });
        }
        Ok(status) if first => {
            return Err(refused(format!(
                "it is {status}; --first is for a draft, a parked or a queued brief"
            )));
        }
        Ok(status) => return Err(refused(format!("it is {status}, not draft or parked"))),
        Err(bad) => return Err(refused(bad_status(&bad))),
    }
    written(project, number, after).map_err(refused)?;
    let counter = first.then(|| next_first(project));
    let file = project
        .brief_mut(number)
        .map_err(|why| refused(no_brief(number, why)))?;
    if let Some(tier) = worker {
        file.brief.set_worker(tier);
    }
    if after.is_some() {
        file.brief.set_after(after);
    }
    if let Some(counter) = counter {
        file.brief.set_first(counter);
    }
    planning.record(
        &mut file.brief,
        load_roster,
        load_reviewers,
        number,
        refused,
    )?;
    file.transition(Transition::Queue, now)
        .map_err(|error| refused(not_moved(&error, Status::Draft)))?;
    Ok(if first {
        format!("queued {number}, first")
    } else {
        format!("queued {number}")
    })
}

/// A draft as `queue` and `park` take it: text in every required section,
/// and a valid wait (the given `--after` or the file's existing wait).
fn written(project: &Project, number: BriefId, after: Option<ItemId>) -> Result<(), String> {
    let file = project
        .find_brief(number)
        .map_err(|why| no_brief(number, why))?;
    let empty: Vec<&str> = required_sections()
        .filter(|name| !file.brief.section(name).is_some_and(|s| s.has_text()))
        .collect();
    if !empty.is_empty() {
        return Err(format!(
            "no text under ## {}; every one of {} needs a line",
            empty.join(", ## "),
            required_sections().collect::<Vec<_>>().join(", ")
        ));
    }
    let id = ItemId::Brief(number);
    if let Some(target) = after.or_else(|| after::target_of(project, id))
        && let Some(why) = after::refusal(project, id, target)
    {
        return Err(why);
    }
    Ok(())
}

/// Parks a draft whose required sections hold text: `briefs/parked/`,
/// `status: parked`, with its wait and worker tier, until the owner's word queues it. Gives what `park` prints.
///
/// The refusals of `queue`, as it is the same brief, written whole: a
/// parked brief is built with nobody watching when released.
#[expect(
    clippy::too_many_arguments,
    reason = "matches the draft handoff inputs of queue"
)]
pub(crate) fn park(
    project: &mut Project,
    number: BriefId,
    after: Option<ItemId>,
    worker: Option<Tier>,
    planning: Planning<'_>,
    now: Stamp,
    load_roster: &impl Fn() -> Result<Roster, Error>,
    load_reviewers: &impl Fn() -> Result<Vec<Line>, Error>,
) -> Result<String, Error> {
    let refused = |why: String| Error::Refused(format!("park {number}: {why}"));
    let file = project
        .find_brief(number)
        .map_err(|why| refused(no_brief(number, why)))?;
    match file.status() {
        Ok(Status::Draft) => {}
        Ok(status) => return Err(refused(format!("it is {status}, not draft"))),
        Err(bad) => return Err(refused(bad_status(&bad))),
    }
    written(project, number, after).map_err(refused)?;
    let file = project
        .brief_mut(number)
        .map_err(|why| refused(no_brief(number, why)))?;
    if let Some(tier) = worker {
        file.brief.set_worker(tier);
    }
    if after.is_some() {
        file.brief.set_after(after);
    }
    planning.record(
        &mut file.brief,
        load_roster,
        load_reviewers,
        number,
        refused,
    )?;
    file.transition(Transition::Park, now)
        .map_err(|error| refused(not_moved(&error, Status::Draft)))?;
    Ok(format!("parked {number}"))
}

/// Queues every parked brief of the project, in one commit, all with one
/// `queued:` time, so `next` takes them by number; refused, none released,
/// when one has an empty required section or a wait a write would refuse. Gives what `queue
/// --parked` prints: `queued 31, 32`, or `nothing parked` with no change.
pub(crate) fn queue_parked(project: &mut Project, now: Stamp) -> Result<String, Error> {
    let numbers: Vec<BriefId> = project
        .briefs()
        .iter()
        .filter(|file| file.status() == Ok(Status::Parked))
        .map(|file| file.name.number())
        .collect();
    if numbers.is_empty() {
        return Ok("nothing parked".to_owned());
    }
    // All or none, as `done` and `drop` are: one that `park` would refuse
    // now (edited or placed by hand) is named, and none is released.
    for number in &numbers {
        written(project, *number, None)
            .map_err(|why| Error::Refused(format!("queue --parked: {number}: {why}")))?;
    }
    for number in &numbers {
        let refused = |why: String| Error::Refused(format!("queue --parked: {number}: {why}"));
        project
            .brief_mut(*number)
            .map_err(|why| refused(no_brief(*number, why)))?
            .transition(Transition::Queue, now)
            .map_err(|error| refused(not_moved(&error, Status::Parked)))?;
    }
    let numbers: Vec<String> = numbers.iter().map(BriefId::to_string).collect();
    Ok(format!("queued {}", numbers.join(", ")))
}

/// The `first:` a brief put first now gets: one above the highest among
/// the queued briefs, 1 when there is none. The latest `--first` wins.
fn next_first(project: &Project) -> u64 {
    project
        .briefs()
        .iter()
        .filter(|file| file.status() == Ok(Status::Queued))
        .filter_map(BriefFile::first)
        .max()
        .map_or(1, |highest| highest.saturating_add(1))
}

/// What `next` found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Claim {
    /// The brief it claimed, at its path.
    Claimed(BriefId, BoardPath),
    /// Nothing queued.
    Empty,
    /// Briefs queued, each waiting on an unsatisfied target: how many, and
    /// the targets, each once, in the queue order of their briefs.
    Waiting(usize, Vec<ItemId>),
}

impl fmt::Display for Claim {
    /// What `next` prints when it claims nothing; a claim prints its path.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Claim::Claimed(number, _) => write!(f, "started {number}"),
            Claim::Empty => f.write_str("queue empty"),
            Claim::Waiting(count, targets) => {
                let targets: Vec<String> = targets.iter().map(ItemId::to_string).collect();
                write!(f, "queue empty, {count} waiting on {}", targets.join(", "))
            }
        }
    }
}

/// Claims the first brief of the queue ([`QueuePlace`]: those put first,
/// then the earliest `queued:` time, then the lowest number) that waits on
/// nothing unsatisfied (`after:`). A waiting brief holds up only itself
/// and what is chained to it.
///
/// A queued brief without a readable `queued:` time (one queued by hand)
/// comes after those with one: it has no place in the order, and the rest
/// keep theirs.
///
/// The one place `after:` is enforced (owner, 2026-11-26): so no order of
/// the queue, `--first` included, can break a dependency, and a queue of
/// waiting briefs says so rather than read as done.
///
/// Refused while a brief is `started` or `blocked` (owner, 2026-12-03),
/// naming the lowest such number, and with an empty queue too: one rule.
/// Premise: one checkout per project, shared by every run, so a second run
/// would build in the first one's tree. A second session handed the worker's
/// prompt by mistake does not know of the first one's run; this refusal is
/// what it meets. Deliberately this one check and nothing more ("don't
/// overdo it"): no lock, no record of which run holds the checkout. A
/// project that builds in worktrees (the owner: possible, "not leaning
/// towards that") reopens it. The check reads the project the claim
/// applies to (after the fetch), as the claim does, and the status the
/// place decides: a filed brief whose header says `started` holds nothing.
/// A refusal, not a third answer beside `queue empty`: a run that reads
/// a line on stdout with exit 0 could take it for a claim.
pub(crate) fn next(project: &mut Project, now: Stamp) -> Result<Claim, Error> {
    claim(project, now, "next")
}

/// [`next`], its refusals said as `what`'s.
fn claim(project: &mut Project, now: Stamp, what: &str) -> Result<Claim, Error> {
    let refused = |why: String| Error::Refused(format!("{what}: {why}"));
    if let Some((number, status)) = project
        .briefs()
        .iter()
        .filter_map(|file| match file.status() {
            Ok(status @ (Status::Started | Status::Blocked)) => Some((file.name.number(), status)),
            _ => None,
        })
        .min_by_key(|(number, _)| *number)
    {
        return Err(refused(format!(
            "brief {number} is {}: one run at a time in a checkout",
            status.as_str()
        )));
    }
    let mut queued: Vec<&BriefFile> = project
        .briefs()
        .iter()
        .filter(|file| file.status() == Ok(Status::Queued))
        .collect();
    queued.sort_by_key(|file| (file.queue_place(), file.name.number()));
    let waits = |file: &&BriefFile| after::waits_on(project, ItemId::Brief(file.name.number()));
    let Some(number) = queued
        .iter()
        .find(|file| waits(file).is_none())
        .map(|file| file.name.number())
    else {
        if queued.is_empty() {
            return Ok(Claim::Empty);
        }
        let mut targets: Vec<ItemId> = Vec::new();
        for target in queued.iter().filter_map(waits) {
            if !targets.contains(&target) {
                targets.push(target);
            }
        }
        return Ok(Claim::Waiting(queued.len(), targets));
    };
    let name = project.name().clone();
    let file = project
        .brief_mut(number)
        .map_err(|why| refused(no_brief(number, why)))?;
    file.transition(Transition::Claim, now)
        .map_err(|error| refused(not_moved(&error, Status::Queued)))?;
    Ok(Claim::Claimed(number, file.path(&name)))
}

/// The entry picked in the round that published the claim, with the run id
/// when `board` picks it (claude's).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Assigned {
    pub(crate) agent: Agent,
    pub(crate) program: PathBuf,
    pub(crate) run: Option<String>,
}

/// Picks the agent for a tier, given the agents tried before
/// ([`crate::roster::Roster::worker`]).
pub(crate) type Assign<'a> = dyn Fn(Tier, &[String], &str) -> Result<Assigned, Error> + 'a;

pub(crate) enum RunClaim {
    Claimed(BriefId, Assigned, BriefKind),
    Nothing(String),
}

/// `board run`'s claim: [`next`]'s, every refusal and answer of it
/// included, and in the same write the agent `assign` picks for the tier
/// the brief asks for ([`Brief::worker`]), as `agent:`, with `run:` when
/// the run id is known before the start. Refused, nothing claimed, when
/// `assign` finds none (its reason) or the brief's `worker:` is no tier:
/// a brief claimed with no agent to run it would wait as `started` with
/// nobody on it.
pub(crate) fn claim_run(
    project: &mut Project,
    now: Stamp,
    assign: &Assign<'_>,
) -> Result<(RunClaim, String), Error> {
    let claim = claim(project, now, "run")?;
    let Claim::Claimed(number, _) = &claim else {
        return Ok((RunClaim::Nothing(claim.to_string()), String::new()));
    };
    let what = format!("run: brief {number}");
    let refused = |why: String| Error::Refused(format!("{what}: {why}"));
    let file = project
        .brief_mut(*number)
        .map_err(|why| refused(no_brief(*number, why)))?;
    let assigned = assign_run(file, &[], &what, assign)?;
    Ok((
        RunClaim::Claimed(*number, assigned, file.brief.kind()),
        claim.to_string(),
    ))
}

pub(crate) fn restart_run(
    project: &mut Project,
    number: BriefId,
    assign: &Assign<'_>,
) -> Result<((Assigned, BriefKind), String), Error> {
    let what = format!("run --restart {number}");
    let refused = |why: String| Error::Refused(format!("{what}: {why}"));
    // An answer to a block moves the brief to Started before a new run
    // can take over. Liveness belongs to the planner that ran the worker.
    let file = started(project, number).map_err(refused)?;
    // The agent that ran before moves to the end of `tried:`, so the
    // line stays least recently tried first (brief 129).
    let mut tried = file.brief.tried();
    if let Some(previous) = file.brief.agent() {
        tried.retain(|name| *name != previous);
        tried.push(previous);
    }
    let assigned = assign_run(file, &tried, &what, assign)?;
    if !tried.is_empty() {
        file.brief.set_tried(&tried);
    }
    Ok(((assigned, file.brief.kind()), format!("restarted {number}")))
}

fn assign_run(
    file: &mut BriefFile,
    tried: &[String],
    what: &str,
    assign: &Assign<'_>,
) -> Result<Assigned, Error> {
    let tier = file
        .brief
        .worker()
        .map_err(|why| Error::Refused(format!("{what}: {why}")))?;
    let assigned = assign(tier, tried, what)?;
    file.brief.set_agent(&assigned.agent.name);
    match assigned.run.as_deref() {
        Some(run) => file.brief.set_run(run),
        // Until the harness sends a new id there is nothing to continue.
        // Publish this with the new agent so no continuation sees a stale id.
        None => file.brief.clear_run(),
    }
    Ok(assigned)
}

/// Writes the harness's run id into a brief `board run` started, once the
/// harness has said it. Any status from `started` on: the run may have
/// blocked or reported before the id was written, and the id is still
/// what continues it.
pub(crate) fn set_run(project: &mut Project, number: BriefId, run: &str) -> Result<String, Error> {
    let refused = |why: String| Error::Refused(format!("run {number}: {why}"));
    let file = project
        .find_brief(number)
        .map_err(|why| refused(no_brief(number, why)))?;
    match file.status() {
        Ok(Status::Started | Status::Blocked | Status::Reported) => {}
        Ok(status) => return Err(refused(format!("it is {status}, not started"))),
        Err(bad) => return Err(refused(bad_status(&bad))),
    }
    project
        .brief_mut(number)
        .map_err(|why| refused(no_brief(number, why)))?
        .brief
        .set_run(run);
    Ok(format!("run {number}: {run}"))
}

/// Makes `id` wait on `target`, or on nothing (`None`); gives what `after`
/// prints, as `c3 after c9`. Any chore or backlog item; a brief only while
/// it is draft, parked or queued, as a started brief no longer waits for
/// anything; never a talk, which waits on nothing (it is the owner's and the
/// planner's to keep going, and nothing claims it).
/// Refused for the item itself and a loop ([`after::refusal`]); a target
/// that is satisfied already is accepted and holds nothing up.
pub(crate) fn set_after(
    project: &mut Project,
    id: ItemId,
    target: Option<ItemId>,
) -> Result<String, Error> {
    let refused = |why: String| Error::Refused(format!("after {id}: {why}"));
    match id {
        ItemId::Brief(number) => {
            let file = project
                .find_brief(number)
                .map_err(|why| refused(no_brief(number, why)))?;
            match file.status() {
                Ok(Status::Draft | Status::Parked | Status::Queued) => {}
                Ok(status) => {
                    return Err(refused(format!(
                        "it is {status}; only a draft, a parked or a queued brief waits, as a \
                         started one no longer waits for anything"
                    )));
                }
                Err(bad) => return Err(refused(bad_status(&bad))),
            }
        }
        ItemId::Chore(_) | ItemId::Backlog(_) => {
            let list = list_id(id);
            project
                .list(list.kind())
                .find(list.get())
                .map_err(|why| refused(not_one(list.kind(), list.get(), why)))?;
        }
        ItemId::Talk(_) => {
            return Err(refused(
                "a talk waits on nothing; a brief, a chore or a backlog item may wait on it"
                    .to_owned(),
            ));
        }
    }
    if let Some(target) = target
        && let Some(why) = after::refusal(project, id, target)
    {
        return Err(refused(why));
    }
    match id {
        ItemId::Brief(number) => project
            .brief_mut(number)
            .map_err(|why| refused(no_brief(number, why)))?
            .brief
            .set_after(target),
        ItemId::Chore(_) | ItemId::Backlog(_) => project
            .item_mut(list_id(id))
            .expect("found above")
            .set_wait(target),
        ItemId::Talk(_) => unreachable!("refused above"),
    }
    Ok(match target {
        Some(target) => format!("{id} after {target}"),
        None => format!("{id} after nothing"),
    })
}

/// A chore's or backlog item's id as the lists take it.
fn list_id(id: ItemId) -> ListId {
    match id {
        ItemId::Chore(chore) => ListId::Chore(chore),
        ItemId::Backlog(backlog) => ListId::Backlog(backlog),
        ItemId::Brief(_) | ItemId::Talk(_) => unreachable!("a list item's id"),
    }
}

/// Blocks a started brief on a question, appended under `## Questions`.
pub(crate) fn block(
    project: &mut Project,
    number: BriefId,
    question: &EntryText,
    now: Stamp,
) -> Result<String, Error> {
    let refused = |why: String| Error::Refused(format!("block {number}: {why}"));
    let file = started(project, number).map_err(refused)?;
    file.brief.append_entry(QUESTIONS, now, question);
    file.transition(Transition::Block, now)
        .map_err(|error| refused(not_moved(&error, Status::Started)))?;
    Ok(format!("blocked {number}"))
}

/// Blocks a started brief whose run could not be started, as [`block`]
/// does. With `clear_run`, the `run:` the claim or restart wrote for a
/// harness whose id `board` picks goes too: that session was never made,
/// so the brief is restarted after the answer, never continued (brief 129).
pub(crate) fn block_unstarted(
    project: &mut Project,
    number: BriefId,
    question: &EntryText,
    now: Stamp,
    clear_run: bool,
) -> Result<String, Error> {
    let blocked = block(project, number, question, now)?;
    if clear_run {
        project
            .brief_mut(number)
            .map_err(|why| Error::Refused(format!("block {number}: {}", no_brief(number, why))))?
            .brief
            .clear_run();
    }
    Ok(blocked)
}

/// Appends an amendment under `## Amendments` to a brief the worker has or
/// will have; a blocked brief resumes, as the amendment is the answer it
/// waits for. Gives what `amend` prints.
///
/// A draft is still the planner's to edit, and a reported brief is done:
/// what is decided after a report is the next brief's.
pub(crate) fn amend(
    project: &mut Project,
    number: BriefId,
    text: &EntryText,
    now: Stamp,
) -> Result<String, Error> {
    let refused = |why: String| Error::Refused(format!("amend {number}: {why}"));
    let file = project
        .find_brief(number)
        .map_err(|why| refused(no_brief(number, why)))?;
    let resume = match file.status() {
        Ok(Status::Queued | Status::Started) => false,
        Ok(Status::Blocked) => true,
        Ok(status @ (Status::Draft | Status::Parked | Status::Reported | Status::Filed)) => {
            return Err(refused(format!(
                "it is {status}, not queued, started or blocked"
            )));
        }
        Err(bad) => return Err(refused(bad_status(&bad))),
    };
    let file = project
        .brief_mut(number)
        .map_err(|why| refused(no_brief(number, why)))?;
    file.brief.append_entry(AMENDMENTS, now, text);
    if resume {
        file.transition(Transition::Resume, now)
            .map_err(|error| refused(not_moved(&error, Status::Blocked)))?;
        Ok(format!("amended {number}, resumed"))
    } else {
        Ok(format!("amended {number}"))
    }
}

/// Makes `body` the whole of a draft's or a parked brief's file under its
/// header (`amend --replace`): both are still the planner's to edit. A
/// queued or later brief is refused, as its amendments are a record of
/// what was decided when.
pub(crate) fn replace_brief(
    project: &mut Project,
    number: BriefId,
    body: &BriefBody,
) -> Result<String, Error> {
    let refused = |why: String| Error::Refused(format!("amend {number} --replace: {why}"));
    let file = project
        .find_brief(number)
        .map_err(|why| refused(no_brief(number, why)))?;
    planners(
        file,
        "is rewritten whole; a queued or later brief's amendments are a record",
    )
    .map_err(refused)?;
    project
        .brief_mut(number)
        .map_err(|why| refused(no_brief(number, why)))?
        .brief
        .set_body(body);
    Ok(format!("amended {number}"))
}

/// A brief that is still the planner's: a draft or a parked brief. Why not
/// for any other, with what only those two get (`what`).
fn planners(file: &BriefFile, what: &str) -> Result<(), String> {
    match file.status() {
        Ok(Status::Draft | Status::Parked) => Ok(()),
        Ok(status) => Err(format!(
            "it is {status}; only a draft or a parked brief {what}"
        )),
        Err(bad) => Err(bad_status(&bad)),
    }
}

/// Makes the text the started brief's `## Report` and reports it.
///
/// With `not_built`, refuses while a draft, queued or parked brief waits on
/// this brief (`after:`): reporting would release it onto work never built, so
/// the worker blocks instead. Records nothing in the brief: the report text
/// says not built, and `board file <id> --not-built` stays the runner's
/// (rejected: a header mark that keeps a wait unsatisfied after a not-built
/// report, which would leave the dependent waiting on a filed brief until
/// retargeted).
pub(crate) fn report(
    project: &mut Project,
    number: BriefId,
    text: &Text,
    reviewers: &[Line],
    not_built: bool,
    now: Stamp,
) -> Result<String, Error> {
    let refused = |why: String| Error::Refused(format!("report {number}: {why}"));
    ensure_started(project, number).map_err(refused)?;
    if not_built {
        let waiting = after::waiting_briefs(project, ItemId::Brief(number));
        if !waiting.is_empty() {
            let ids: Vec<String> = waiting.iter().map(BriefId::to_string).collect();
            let (noun, verb) = if waiting.len() == 1 {
                ("brief", "waits")
            } else {
                ("briefs", "wait")
            };
            return Err(refused(format!(
                "{noun} {} {verb} on it; block instead (`board block {number} \"<question>\"`)",
                ids.join(", ")
            )));
        }
    }
    let file = project
        .brief_mut(number)
        .map_err(|why| refused(no_brief(number, why)))?;
    file.brief.set_report(text);
    // Record attribution with the report so review itself needs no board-data write.
    if !reviewers.is_empty() {
        file.brief.set_reviewer(reviewers);
    }
    file.transition(Transition::Report, now)
        .map_err(|error| refused(not_moved(&error, Status::Started)))?;
    Ok(format!("reported {number}"))
}

/// What `file` knows of a brief's commits in the project repository,
/// counted before the write.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Commits {
    /// `--no-commits`: the brief changed nothing in the repository.
    Skipped,
    /// `--not-built`: the brief built nothing, as a premise failed.
    NotBuilt,
    /// The commits reachable from `HEAD` of `repository` that carry the
    /// brief's trailer.
    Counted { count: usize, repository: PathBuf },
    /// The command runs at `at`, in no repository: git's reason. Told only
    /// after the brief's status, by `file`.
    NoRepository { at: PathBuf, said: String },
}

/// What `file` did; prints as `filed 128 (3 commits)`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Filed {
    pub number: BriefId,
    /// Counted commits, or `None` when the commit check was waived.
    pub commits: Option<NonZeroUsize>,
    /// Filed with `--not-built`.
    pub not_built: bool,
}

impl fmt::Display for Filed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "filed {} (", self.number)?;
        match self.commits {
            None if self.not_built => f.write_str("not built")?,
            None => f.write_str("no commits")?,
            Some(n) if n.get() == 1 => f.write_str("1 commit")?,
            Some(n) => write!(f, "{n} commits")?,
        }
        f.write_str(")")
    }
}

/// Files a reported brief: stamps it filed and moves it to `briefs/done/`, all in one commit.
///
/// The commits are checked after the status, so a brief that is not
/// reported says so rather than that it has no commits.
pub(crate) fn file(
    project: &mut Project,
    number: BriefId,
    commits: &Commits,
    now: Stamp,
) -> Result<Filed, Error> {
    let refused = |why: String| Error::Refused(format!("file {number}: {why}"));
    let file = project
        .find_brief(number)
        .map_err(|why| refused(no_brief(number, why)))?;
    match file.status() {
        Ok(Status::Reported) => {}
        Ok(status) => return Err(refused(format!("it is {status}, not reported"))),
        Err(bad) => return Err(refused(bad_status(&bad))),
    }
    let not_built = *commits == Commits::NotBuilt;
    let commits = match commits {
        Commits::Skipped | Commits::NotBuilt => None,
        Commits::Counted { count, repository } => {
            Some(NonZeroUsize::new(*count).ok_or_else(|| {
                refused(format!(
                    "no commit reachable from HEAD in {} has the trailer `Brief: {number}`; \
                     the worker puts it on every commit of the brief \
                     (--no-commits files a brief that changed nothing there)",
                    repository.display()
                ))
            })?)
        }
        Commits::NoRepository { at, said } => {
            return Err(Error::Usage(format!(
                "file {number}: no repository at {} to count the brief's commits in ({said}); \
                 run it in the project's checkout, or file with --no-commits",
                at.display()
            )));
        }
    };
    // A backlog item can span several briefs, so the planner drops it once
    // all covering briefs are queued or parked. Filing only changes the brief.
    let file = project
        .brief_mut(number)
        .map_err(|why| refused(no_brief(number, why)))?;
    file.transition(Transition::File, now)
        .map_err(|error| refused(not_moved(&error, Status::Reported)))?;
    Ok(Filed {
        number,
        commits,
        not_built,
    })
}

/// Whether the brief exists and is started; else why not.
fn ensure_started(project: &Project, number: BriefId) -> Result<(), String> {
    let file = project
        .find_brief(number)
        .map_err(|why| no_brief(number, why))?;
    match file.status() {
        Ok(Status::Started) => Ok(()),
        Ok(status) => Err(not_moved(
            &TransitionError::NotFrom(status),
            Status::Started,
        )),
        Err(bad) => Err(bad_status(&bad)),
    }
}

/// The brief to edit, when it is started; else why not. Nothing is changed
/// before it is known to be started.
fn started(project: &mut Project, number: BriefId) -> Result<&mut BriefFile, String> {
    ensure_started(project, number)?;
    project
        .brief_mut(number)
        .map_err(|why| no_brief(number, why))
}

/// Why a brief number names no single brief, as every command that takes one
/// says it.
pub(crate) fn no_brief(number: BriefId, why: FindError) -> String {
    match why {
        FindError::Missing => "no such brief".to_owned(),
        FindError::Duplicate(files) => {
            format!("{number} is on {files} files; fix the duplicate first")
        }
    }
}

/// Why a brief cannot make a move that needs it to be `wanted`.
fn not_moved(error: &TransitionError, wanted: Status) -> String {
    match error {
        TransitionError::NotFrom(status) => format!("it is {status}, not {wanted}"),
        TransitionError::BadStatus(bad) => bad_status(bad),
    }
}

pub(crate) fn bad_status(bad: &BadStatus) -> String {
    match bad {
        BadStatus::Missing => "it has no `status:` line".to_owned(),
        BadStatus::Unknown(found) => format!("its status `{}` is unknown", found.escape_debug()),
    }
}

/// Adds talk `id`: `talks/<id>.md`, discussing with the owner's words its
/// first entry, or, `from` a brief or backlog item, asked with the
/// planner's question about it ([`Talk::new`]).
pub(crate) fn add_talk(
    project: &mut Project,
    id: TalkId,
    title: &Line,
    words: &EntryText,
    from: Option<TalkFrom>,
    now: Stamp,
) {
    project.create_talk(TalkFile {
        id,
        place: TalkPlace::Open,
        talk: Talk::new(id, now, title, words, from),
    });
}

/// Appends the planner's question to a talk, which then waits on the
/// owner (`asked`); gives what `ask` prints.
pub(crate) fn ask(
    project: &mut Project,
    id: TalkId,
    question: &EntryText,
    now: Stamp,
) -> Result<String, Error> {
    let refused = |why: String| Error::Refused(format!("ask {id}: {why}"));
    let file = open_talk(project, id).map_err(refused)?;
    file.talk.append(Speaker::Planner, now, question);
    file.transition(TalkTransition::Ask, now)
        .map_err(|error| refused(talk_not_moved(&error)))?;
    Ok(format!("asked {id}"))
}

/// Appends the owner's words to a talk; an asked one resumes, as they are
/// the answer it waits for. Gives what `amend` prints.
pub(crate) fn amend_talk(
    project: &mut Project,
    id: TalkId,
    text: &EntryText,
    now: Stamp,
) -> Result<String, Error> {
    let refused = |why: String| Error::Refused(format!("amend {id}: {why}"));
    let file = open_talk(project, id).map_err(refused)?;
    let resume = file.status() == Ok(TalkStatus::Asked);
    file.talk.append(Speaker::Owner, now, text);
    file.transition(TalkTransition::Answer, now)
        .map_err(|error| refused(talk_not_moved(&error)))?;
    Ok(if resume {
        format!("amended {id}, resumed")
    } else {
        format!("amended {id}")
    })
}

/// Files a talk with what became of it (the briefs it yielded, the backlog
/// item it was set aside as, or that it was dropped) as its last entry,
/// and moves it to `talks/done/`. No commit is looked for: a talk is
/// concluded by the planner, and what it yielded carries the work.
pub(crate) fn file_talk(
    project: &mut Project,
    id: TalkId,
    outcome: &EntryText,
    now: Stamp,
) -> Result<String, Error> {
    let refused = |why: String| Error::Refused(format!("file {id}: {why}"));
    let waiting = after::waiting_briefs(project, ItemId::Talk(id));
    let file = open_talk(project, id).map_err(refused)?;
    file.talk.append(Speaker::Filed, now, outcome);
    file.transition(TalkTransition::File, now)
        .map_err(|error| refused(talk_not_moved(&error)))?;
    let freed = freed(project, &waiting);
    Ok(format!("filed {id}{freed}"))
}

/// Changes an open talk's title: the talk's title follows the talk, and
/// its file, named by its id, stays.
pub(crate) fn retitle_talk(
    project: &mut Project,
    id: TalkId,
    title: &Line,
) -> Result<String, Error> {
    let refused = |why: String| Error::Refused(format!("retitle {id}: {why}"));
    open_talk(project, id)
        .map_err(refused)?
        .talk
        .set_title(title);
    Ok(format!("retitled {id}"))
}

/// The talk to edit, when it is open (discussing or asked); else why not.
/// A filed talk is a closed record: nothing is appended to it, and its
/// title stays. Nothing is changed before it is known to be open.
fn open_talk(project: &mut Project, id: TalkId) -> Result<&mut TalkFile, String> {
    let file = project.find_talk(id).map_err(|why| no_talk(id, why))?;
    match file.status() {
        Ok(TalkStatus::Discussing | TalkStatus::Asked) => {}
        Ok(TalkStatus::Filed) => {
            return Err("it is filed, a closed record; a new talk takes it up again".to_owned());
        }
        Err(bad) => return Err(bad_status(&bad)),
    }
    project.talk_mut(id).map_err(|why| no_talk(id, why))
}

/// Why a talk id names no single talk, as every command that takes one
/// says it.
pub(crate) fn no_talk(id: TalkId, why: FindError) -> String {
    match why {
        FindError::Missing => "no such talk".to_owned(),
        FindError::Duplicate(files) => {
            format!("{id} is on {files} files; fix the duplicate first")
        }
    }
}

fn talk_not_moved(error: &TalkMoveError) -> String {
    match error {
        TalkMoveError::NotFrom(status) => format!("it is {status}"),
        TalkMoveError::BadStatus(bad) => bad_status(bad),
    }
}

/// A chore as `add chore` is given it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewChore {
    pub text: Line,
    pub group: Line,
    /// How to see it is done; optional (owner, 2026-11-25: "some chores are
    /// just that, simple actions. A check would repeat it").
    pub check: Option<Line>,
    /// What it waits on (`--after`), shown, never enforced.
    pub after: Option<ItemId>,
    pub from: Option<ItemId>,
    /// Empty for none.
    pub body: Body,
}

/// A backlog item as `add backlog` is given it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewBacklog {
    pub text: Line,
    pub group: Line,
    /// What it waits on (`--after`), shown, never enforced.
    pub after: Option<ItemId>,
    pub from: Option<ItemId>,
    /// Empty for none.
    pub body: Body,
}

/// What `retitle --check` asks of a chore's check.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CheckChange {
    Set(Line),
    /// `--check ""`: the chore has none after.
    Remove,
}

/// Adds chore `id` in its group.
pub(crate) fn add_chore(project: &mut Project, id: ChoreId, new: &NewChore, now: Stamp) {
    let items = project.list_mut(ListKind::Chores);
    let item = Item::new(item::New {
        id: ItemId::Chore(id),
        group: &new.group,
        check: new.check.as_ref(),
        after: new.after,
        from: new.from,
        created: now,
        title: &new.text,
        body: &new.body,
    });
    items.insert(id.get(), item);
    project.touched(ListId::Chore(id));
}

/// Adds backlog item `id` in its group.
pub(crate) fn add_backlog(project: &mut Project, id: BacklogId, new: &NewBacklog, now: Stamp) {
    let items = project.list_mut(ListKind::Backlog);
    let item = Item::new(item::New {
        id: ItemId::Backlog(id),
        group: &new.group,
        check: None,
        after: new.after,
        from: new.from,
        created: now,
        title: &new.text,
        body: &new.body,
    });
    items.insert(id.get(), item);
    project.touched(ListId::Backlog(id));
}

/// Changes a chore's or backlog item's title, or a chore's check (set or
/// removed), keeping its id, group, reference, body and every other key;
/// gives what `retitle` prints, as `retitled c12`. Without it the planner,
/// which changes single items only through `board`, could change a title
/// only by drop and add: a new id, and the item's history cut.
pub(crate) fn retitle(
    project: &mut Project,
    id: ListId,
    text: Option<&Line>,
    check: Option<&CheckChange>,
) -> Result<String, Error> {
    let kind = id.kind();
    let item = project.item_mut(id).ok_or_else(|| {
        Error::Refused(format!(
            "retitle {id}: {}",
            not_one(kind, id.get(), FindError::Missing)
        ))
    })?;
    if let Some(text) = text {
        item.set_title(text);
    }
    match check {
        Some(CheckChange::Set(check)) => item.set("check", check.as_str()),
        Some(CheckChange::Remove) => item.remove("check"),
        None => {}
    }
    Ok(format!("retitled {id}"))
}

/// Writes a chore's or backlog item's body: appended after one blank line,
/// or in place of the one it has (`--replace`; empty, it removes the body).
/// A replace is there because the planner changes single items only
/// through `board`, and append-only bodies collect text that is no longer
/// true. Appending is the default: it cannot lose text.
pub(crate) fn amend_item(
    project: &mut Project,
    id: ListId,
    body: &Body,
    replace: bool,
) -> Result<String, Error> {
    let kind = id.kind();
    let item = project.item_mut(id).ok_or_else(|| {
        Error::Refused(format!(
            "amend {id}: {}",
            not_one(kind, id.get(), FindError::Missing)
        ))
    })?;
    if replace {
        item.set_body(body);
    } else {
        item.append_body(body);
    }
    Ok(format!("amended {id}"))
}

/// Deletes the chores' files, all or none; gives what `done` prints, with
/// the briefs that no longer wait ([`freed`]).
/// A chore done is what a brief waits for, so waiting briefs do not hold `done`.
pub(crate) fn done(project: &mut Project, ids: &[ChoreId]) -> Result<String, Error> {
    let ids: Vec<ListId> = ids.iter().copied().map(ListId::Chore).collect();
    let unique = unique_list_ids(&ids);
    find_all(project, &unique, "done")?;
    let waiting = waiting_on(project, unique.iter().map(|id| ItemId::from(*id)));
    let done = delete_all(project, &unique, "done");
    Ok(done + &freed(project, &waiting))
}

/// The draft, queued and parked briefs that wait on one of `targets`
/// ([`after::waiting_briefs`]), each once, by number: asked before the
/// command that satisfies the targets.
fn waiting_on(project: &Project, targets: impl Iterator<Item = ItemId>) -> Vec<BriefId> {
    let mut briefs: Vec<BriefId> = targets
        .flat_map(|target| after::waiting_briefs(project, target))
        .collect();
    briefs.sort_unstable();
    briefs.dedup();
    briefs
}

/// What `done` and `file` of a talk add to their line: the briefs that
/// waited on what the command satisfied, each with its status, so the
/// planner sees what the next `run` may claim (a queued one) without a look
/// at `ls` (brief 131). Empty when none. A brief waits on one item
/// (`after.rs`), so each of them waits on nothing now.
fn freed(project: &Project, waiting: &[BriefId]) -> String {
    if waiting.is_empty() {
        return String::new();
    }
    // By the files `waiting_briefs` read: a number on two files (lint's
    // finding) is named with the status of each.
    let briefs: Vec<String> = waiting
        .iter()
        .flat_map(|number| {
            project
                .briefs()
                .iter()
                .filter(move |file| file.name.number() == *number)
                .filter_map(|file| file.status().ok())
                .map(move |status| format!("{number} {status}"))
        })
        .collect();
    format!("; no longer waiting: {}", briefs.join(", "))
}

/// Deletes the files of backlog items and of draft or parked briefs, all
/// or none; gives what `drop` prints, as `dropped b41 128`.
///
/// A brief is dropped only while it is the planner's (draft or parked): a
/// queued one may be claimed at any moment, and a later one is a record.
/// Refused while a draft, queued or parked brief waits on one of the given
/// items (`after:`): `after::satisfied` treats a missing item as satisfied for
/// hand-deleted files, so dropping an item here would release waiting briefs
/// onto work never built. Only brief waits count; a chore's or backlog item's
/// `after:` is display only.
pub(crate) fn drop_items(project: &mut Project, ids: &[ItemId]) -> Result<String, Error> {
    let mut unique: Vec<ItemId> = Vec::with_capacity(ids.len());
    for id in ids {
        if !unique.contains(id) {
            unique.push(*id);
        }
    }
    let mut items = Vec::new();
    let mut briefs = Vec::new();
    for id in &unique {
        let refused = |why: String| Error::Refused(format!("drop {id}: {why}"));
        match *id {
            ItemId::Backlog(backlog) => items.push(ListId::Backlog(backlog)),
            ItemId::Brief(number) => {
                let file = project
                    .find_brief(number)
                    .map_err(|why| refused(no_brief(number, why)))?;
                planners(file, "is dropped").map_err(refused)?;
                briefs.push(number);
            }
            // The command line says so first, as a usage error; here for
            // any other caller of `Board::drop_items`.
            ItemId::Chore(_) | ItemId::Talk(_) => {
                return Err(refused(
                    "drop is for a backlog item or a draft or parked brief".to_owned(),
                ));
            }
        }
    }
    find_all(project, &items, "drop")?;
    // A brief dropped in the same command waits on nothing any more.
    let blocked: Vec<(ItemId, Vec<BriefId>)> = unique
        .iter()
        .filter_map(|id| {
            let mut waiting = after::waiting_briefs(project, *id);
            waiting.retain(|number| !briefs.contains(number));
            (!waiting.is_empty()).then_some((*id, waiting))
        })
        .collect();
    if let [(id, waiting)] = blocked.as_slice() {
        let brief_ids: Vec<String> = waiting.iter().map(BriefId::to_string).collect();
        let (noun, verb, target) = match waiting.as_slice() {
            [only] => ("brief", "waits", only.to_string()),
            _ => ("briefs", "wait", "<brief>".to_owned()),
        };
        return Err(Error::Refused(format!(
            "drop {id}: {noun} {} {verb} on it; `board after {target} <id>` or \
             `board after {target} --none` comes first",
            brief_ids.join(", ")
        )));
    }
    if !blocked.is_empty() {
        let ids: Vec<String> = blocked.iter().map(|(id, _)| id.to_string()).collect();
        let details: Vec<String> = blocked
            .iter()
            .map(|(id, waiting)| {
                let brief_ids: Vec<String> = waiting.iter().map(BriefId::to_string).collect();
                let noun = if waiting.len() == 1 {
                    "brief"
                } else {
                    "briefs"
                };
                format!("{id} ({noun} {})", brief_ids.join(", "))
            })
            .collect();
        return Err(Error::Refused(format!(
            "drop {}: {} have waiting briefs; `board after <brief> <id>` or \
             `board after <brief> --none` comes first",
            ids.join(" "),
            details.join(", ")
        )));
    }
    for id in &items {
        project.list_mut(id.kind()).remove(id.get());
        project.touched(*id);
    }
    for number in briefs {
        project.remove_brief(number);
    }
    let ids: Vec<String> = unique.iter().map(ItemId::to_string).collect();
    Ok(format!("dropped {}", ids.join(" ")))
}

/// Puts chores and backlog items, mixed, into group `to`; gives what
/// `group` prints, as `grouped c1 b4 under Home`. All or none: an id that
/// names no item refuses the whole command. An item in `to` already is no
/// change and is left out of the print; when that is every item, nothing
/// is written and the write makes no commit.
///
/// Many ids in one write, so renaming or merging a group is one commit,
/// not a burst of writes (SPEC.md, Data). The name goes behind `--to`
/// rather than in a last position: a call that forgot it would read the
/// last id as the name.
pub(crate) fn group(project: &mut Project, ids: &[ListId], to: &Line) -> Result<String, Error> {
    let unique = unique_list_ids(ids);
    find_all(project, &unique, "group")?;
    let moved: Vec<ListId> = unique
        .into_iter()
        .filter(|id| {
            let item = project.list(id.kind()).get(id.get()).expect("found above");
            item.group() != Some(to.as_str().as_bytes())
        })
        .collect();
    if moved.is_empty() {
        return Ok(format!("nothing to group: all are under {to} already"));
    }
    for id in &moved {
        project.item_mut(*id).expect("found above").set_group(to);
    }
    let ids: Vec<String> = moved.iter().map(ListId::to_string).collect();
    Ok(format!("grouped {} under {to}", ids.join(" ")))
}

/// An id given twice is one file to touch and one word of the output.
fn unique_list_ids(ids: &[ListId]) -> Vec<ListId> {
    let mut unique: Vec<ListId> = Vec::with_capacity(ids.len());
    for id in ids {
        if !unique.contains(id) {
            unique.push(*id);
        }
    }
    unique
}

fn find_all(project: &Project, ids: &[ListId], command: &str) -> Result<(), Error> {
    for id in ids {
        project.list(id.kind()).find(id.get()).map_err(|why| {
            Error::Refused(format!(
                "{command} {id}: {}",
                not_one(id.kind(), id.get(), why)
            ))
        })?;
    }
    Ok(())
}

fn delete_all(project: &mut Project, ids: &[ListId], past: &str) -> String {
    for id in ids {
        project.list_mut(id.kind()).remove(id.get());
        project.touched(*id);
    }
    let ids: Vec<String> = ids.iter().map(ListId::to_string).collect();
    format!("{past} {}", ids.join(" "))
}

/// Why a list id names no item, as every command that takes one says it.
pub(crate) fn not_one(kind: ListKind, number: u32, why: FindError) -> String {
    match why {
        FindError::Missing => match kind {
            ListKind::Chores => "no such chore".to_owned(),
            ListKind::Backlog => "no such backlog item".to_owned(),
        },
        FindError::Duplicate(lines) => format!(
            "{}{number} is on {lines} lines; fix the duplicate first",
            kind.prefix()
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::project::{BoardPath, ProjectName};

    const CREATED: &str = "2026-11-25T10:00:00Z";

    /// A project with these item files, as `(id, text)`.
    fn project(chores: &[(u32, &str)], backlog: &[(u32, &str)]) -> Project {
        let mut project = Project::empty(ProjectName::parse("shop").unwrap());
        for (kind, items) in [(ListKind::Chores, chores), (ListKind::Backlog, backlog)] {
            for (number, text) in items {
                project
                    .list_mut(kind)
                    .insert(*number, Item::parse(text.as_bytes()));
            }
        }
        project
    }

    fn chore_file(id: u32, group: &str, title: &str) -> String {
        format!("id: c{id}\ngroup: {group}\ncreated: {CREATED}\n\n# {title}\n")
    }

    fn backlog_file(id: u32, title: &str) -> String {
        format!("id: b{id}\ngroup: Default\ncreated: {CREATED}\n\n# {title}\n")
    }

    /// The file of item `id` (`c1`) as the project has it now; `None` once
    /// deleted.
    fn file_text(project: &Project, id: &str) -> Option<String> {
        let path = project.item_path(id.parse().unwrap());
        project
            .bytes(&path)
            .map(|bytes| String::from_utf8(bytes).unwrap())
    }

    fn chore(number: u32) -> ChoreId {
        ChoreId::new(number).unwrap()
    }

    fn backlog(number: u32) -> BacklogId {
        BacklogId::new(number).unwrap()
    }

    fn line(text: &str) -> Line {
        Line::new(text).unwrap()
    }

    fn now() -> Stamp {
        "2026-11-25T14:08:18Z".parse().unwrap()
    }

    fn changed(project: &Project) -> Vec<String> {
        project.changed.iter().map(BoardPath::to_string).collect()
    }

    fn refusal(result: Result<String, Error>) -> String {
        match result {
            Err(Error::Refused(why)) => why,
            other => panic!("not a refusal: {other:?}"),
        }
    }

    #[test]
    fn add_writes_an_item_s_file_in_its_group_without_an_order() {
        let home = chore_file(1, "Home", "Old");
        let mut shop = project(&[(1, &home)], &[]);
        let new = |text: &str, group: &str, check: Option<&str>, body: &[u8]| NewChore {
            text: line(text),
            group: line(group),
            check: check.map(line),
            after: None,
            from: None,
            body: Body::new(body),
        };
        add_chore(
            &mut shop,
            chore(4),
            &new("Rotate the key", "Home", Some("login works"), b""),
            now(),
        );
        add_chore(
            &mut shop,
            chore(5),
            &new(
                "Water the plants",
                "Away",
                None,
                b"first\n\n## step\n```sql\nselect 1;\n```",
            ),
            now(),
        );
        assert_eq!(
            file_text(&shop, "c4").unwrap(),
            "id: c4\ngroup: Home\ncheck: login works\n\
             created: 2026-11-25T14:08:18Z\n\n# Rotate the key\n"
        );
        assert_eq!(
            file_text(&shop, "c5").unwrap(),
            "id: c5\ngroup: Away\ncreated: 2026-11-25T14:08:18Z\n\n\
             # Water the plants\n\nfirst\n\n## step\n```sql\nselect 1;\n```\n"
        );
        let from = Some(ItemId::Brief(BriefId::new(126)));
        let new = NewBacklog {
            text: line("Dark mode"),
            group: line("Later"),
            after: None,
            from,
            body: Body::new(b""),
        };
        add_backlog(&mut shop, backlog(7), &new, now());
        assert_eq!(
            file_text(&shop, "b7").unwrap(),
            "id: b7\ngroup: Later\nfrom: 126\ncreated: 2026-11-25T14:08:18Z\n\n# Dark mode\n"
        );
        assert_eq!(
            changed(&shop),
            [
                "shop/chores/c4.md",
                "shop/chores/c5.md",
                "shop/backlog/b7.md"
            ]
        );
        assert_eq!(file_text(&shop, "c1").unwrap(), home);
    }

    #[test]
    fn amend_appends_after_one_blank_line_and_replace_takes_the_body_s_place() {
        let bare = backlog_file(1, "Later");
        let with_body = format!("{}\nfirst\n\n\n", backlog_file(2, "Body"));
        let mut shop = project(&[], &[(1, &bare), (2, &with_body)]);
        let body = |text: &str| Body::new(text.as_bytes());
        assert_eq!(
            amend_item(&mut shop, "b1".parse().unwrap(), &body("one"), false).unwrap(),
            "amended b1"
        );
        assert_eq!(file_text(&shop, "b1").unwrap(), format!("{bare}\none\n"));
        amend_item(&mut shop, "b1".parse().unwrap(), &body("two\n"), false).unwrap();
        assert_eq!(
            file_text(&shop, "b1").unwrap(),
            format!("{bare}\none\n\ntwo\n")
        );
        amend_item(&mut shop, "b2".parse().unwrap(), &body("more"), false).unwrap();
        assert_eq!(
            file_text(&shop, "b2").unwrap(),
            format!("{}\nfirst\n\nmore\n", backlog_file(2, "Body"))
        );
        amend_item(
            &mut shop,
            "b2".parse().unwrap(),
            &body("new\n\nwhole"),
            true,
        )
        .unwrap();
        assert_eq!(
            file_text(&shop, "b2").unwrap(),
            format!("{}\nnew\n\nwhole\n", backlog_file(2, "Body"))
        );
        // Empty stdin with `--replace`: the file ends at its title.
        amend_item(&mut shop, "b2".parse().unwrap(), &body(""), true).unwrap();
        assert_eq!(file_text(&shop, "b2").unwrap(), backlog_file(2, "Body"));
        assert_eq!(
            refusal(amend_item(
                &mut shop,
                "c9".parse().unwrap(),
                &body("x"),
                false
            )),
            "amend c9: no such chore"
        );
        // A key the tool does not know stays as it is.
        let text = "id: b3\ngroup: Default\nowner: me\ncreated: x\n\n# T\n";
        let mut shop = project(&[], &[(3, text)]);
        amend_item(&mut shop, "b3".parse().unwrap(), &body("more"), false).unwrap();
        assert_eq!(file_text(&shop, "b3").unwrap(), format!("{text}\nmore\n"));
    }

    #[test]
    fn retitle_changes_the_title_or_the_check_and_keeps_every_other_byte() {
        let text = "id: c1\ngroup: Home\nowner: me\ncheck: old\n\
                    created: 2026-11-25T10:00:00Z\n\n# Old title\n\nthe body\n";
        let plain = chore_file(2, "Home", "No check");
        let mut shop = project(&[(1, text), (2, &plain)], &[]);
        assert_eq!(
            retitle(
                &mut shop,
                "c1".parse().unwrap(),
                Some(&line("New title")),
                None
            )
            .unwrap(),
            "retitled c1"
        );
        assert_eq!(
            file_text(&shop, "c1").unwrap(),
            text.replace("# Old title", "# New title")
        );
        let set = CheckChange::Set(line("select 1"));
        retitle(&mut shop, "c1".parse().unwrap(), None, Some(&set)).unwrap();
        assert_eq!(
            file_text(&shop, "c1").unwrap(),
            text.replace("# Old title", "# New title")
                .replace("check: old", "check: select 1")
        );
        retitle(
            &mut shop,
            "c1".parse().unwrap(),
            None,
            Some(&CheckChange::Remove),
        )
        .unwrap();
        assert_eq!(
            file_text(&shop, "c1").unwrap(),
            text.replace("# Old title", "# New title")
                .replace("check: old\n", "")
        );
        // A chore without a check is retitled, and given one.
        retitle(
            &mut shop,
            "c2".parse().unwrap(),
            Some(&line("Still none")),
            None,
        )
        .unwrap();
        assert_eq!(
            file_text(&shop, "c2").unwrap(),
            chore_file(2, "Home", "Still none")
        );
        retitle(&mut shop, "c2".parse().unwrap(), None, Some(&set)).unwrap();
        assert_eq!(
            file_text(&shop, "c2").unwrap(),
            chore_file(2, "Home", "Still none")
                .replace("\n\n# Still none", "\ncheck: select 1\n\n# Still none")
        );
        assert_eq!(
            refusal(retitle(
                &mut shop,
                "b3".parse().unwrap(),
                Some(&line("x")),
                None
            )),
            "retitle b3: no such backlog item"
        );
    }

    #[test]
    fn done_and_drop_delete_the_files_and_name_each_id_once() {
        let files: Vec<String> = (1..=3).map(|n| chore_file(n, "Home", "x")).collect();
        let mut shop = project(
            &[(1, &files[0]), (2, &files[1]), (3, &files[2])],
            &[(1, &backlog_file(1, "b"))],
        );
        assert_eq!(
            refusal(done(&mut shop, &[chore(1), chore(9)])),
            "done c9: no such chore"
        );
        assert_eq!(changed(&shop), Vec::<String>::new());
        assert_eq!(
            done(&mut shop, &[chore(3), chore(1), chore(3)]).unwrap(),
            "done c3 c1"
        );
        assert_eq!(
            (file_text(&shop, "c1"), file_text(&shop, "c3")),
            (None, None)
        );
        assert_eq!(file_text(&shop, "c2").unwrap(), files[1]);
        assert_eq!(changed(&shop), ["shop/chores/c1.md", "shop/chores/c3.md"]);
        assert_eq!(
            refusal(drop_items(&mut shop, &[ItemId::Backlog(backlog(4))])),
            "drop b4: no such backlog item"
        );
        assert_eq!(
            drop_items(&mut shop, &[ItemId::Backlog(backlog(1))]).unwrap(),
            "dropped b1"
        );
        assert_eq!(file_text(&shop, "b1"), None);
    }

    /// Home: c1, c2; Work: b1; b2 has no group line.
    fn grouped() -> Project {
        let (c1, c2) = (chore_file(1, "Home", "x"), chore_file(2, "Home", "y"));
        let b1 = format!("id: b1\ngroup: Work\nowner: me\ncreated: {CREATED}\n\n# z\n\nbody\n");
        let b2 = format!("id: b2\nfrom: 126\ncreated: {CREATED}\n\n# none\n");
        project(&[(1, &c1), (2, &c2)], &[(1, &b1), (2, &b2)])
    }

    #[test]
    fn group_writes_the_group_line_of_each_item_and_nothing_else() {
        let mut shop = grouped();
        let before = ["c1", "c2", "b1", "b2"].map(|id| file_text(&shop, id).unwrap());
        let ids: Vec<ListId> = ["c2", "b1", "b2", "c2"]
            .map(|id| id.parse().unwrap())
            .into();
        assert_eq!(
            group(&mut shop, &ids, &line("Later")).unwrap(),
            "grouped c2 b1 b2 under Later"
        );
        assert_eq!(
            changed(&shop),
            [
                "shop/chores/c2.md",
                "shop/backlog/b1.md",
                "shop/backlog/b2.md"
            ]
        );
        assert_eq!(file_text(&shop, "c1").unwrap(), before[0]);
        assert_eq!(
            file_text(&shop, "c2").unwrap(),
            before[1].replace("group: Home", "group: Later")
        );
        assert_eq!(
            file_text(&shop, "b1").unwrap(),
            before[2].replace("group: Work", "group: Later")
        );
        // Without a group line: it lands right after `id:`.
        assert_eq!(
            file_text(&shop, "b2").unwrap(),
            before[3].replace("id: b2\n", "id: b2\ngroup: Later\n")
        );
    }

    #[test]
    fn group_leaves_out_what_is_there_already_and_refuses_an_unknown_id() {
        let mut shop = grouped();
        let ids: Vec<ListId> = ["c1", "c2", "b1"].map(|id| id.parse().unwrap()).into();
        assert_eq!(
            group(&mut shop, &ids, &line("Home")).unwrap(),
            "grouped b1 under Home"
        );
        assert_eq!(changed(&shop), ["shop/backlog/b1.md"]);
        let mut shop = grouped();
        let ids: Vec<ListId> = ["c1", "c2"].map(|id| id.parse().unwrap()).into();
        assert_eq!(
            group(&mut shop, &ids, &line("Home")).unwrap(),
            "nothing to group: all are under Home already"
        );
        assert_eq!(changed(&shop), Vec::<String>::new());
        let ids: Vec<ListId> = ["c1", "b9"].map(|id| id.parse().unwrap()).into();
        assert_eq!(
            refusal(group(&mut shop, &ids, &line("Away"))),
            "group b9: no such backlog item"
        );
        assert_eq!(changed(&shop), Vec::<String>::new());
    }

    /// An item without a `group:` line is no reason to refuse it: it is
    /// listed, so every item command works on it.
    #[test]
    fn an_item_without_a_group_takes_every_item_command() {
        let mut shop = grouped();
        let b2: ListId = "b2".parse().unwrap();
        retitle(&mut shop, b2, Some(&line("Named")), None).unwrap();
        amend_item(&mut shop, b2, &Body::new(b"more"), false).unwrap();
        let c3 = "id: c3\ncreated: x\n\n# no group\n";
        let mut chores = project(&[(3, c3)], &[]);
        let c3_id: ListId = "c3".parse().unwrap();
        retitle(&mut chores, c3_id, Some(&line("Named")), None).unwrap();
        amend_item(&mut chores, c3_id, &Body::new(b"more"), false).unwrap();
        assert_eq!(done(&mut chores, &[chore(3)]).unwrap(), "done c3");
        assert_eq!(
            drop_items(&mut shop, &[ItemId::Backlog(backlog(2))]).unwrap(),
            "dropped b2"
        );
        let mut chores = project(&[(3, c3)], &[]);
        group(&mut chores, &[c3_id], &line("G")).unwrap();
        assert_eq!(
            file_text(&chores, "c3").unwrap(),
            "id: c3\ngroup: G\ncreated: x\n\n# no group\n"
        );
    }

    // ---- briefs ----

    const SECTIONS: &str = "# Title\n## Task\nt\n## Design\nd\n## Premises\np\n## Out of scope\no\n\
                            ## Verification\nv\n## Not doable by the worker\nn\n";

    fn at(text: &str) -> Stamp {
        text.parse().unwrap()
    }

    /// The briefs, and backlog items with these ids.
    fn with_briefs(files: &[(&str, &str)], backlog: &[u32]) -> Project {
        let items: Vec<(u32, String)> = backlog
            .iter()
            .map(|n| (*n, backlog_file(*n, "x")))
            .collect();
        let items: Vec<(u32, &str)> = items.iter().map(|(n, t)| (*n, t.as_str())).collect();
        let mut project = project(&[], &items);
        for (path, text) in files {
            match BoardPath::parse(&format!("shop/{path}")) {
                Some(BoardPath::Brief { name, place, .. }) => project.briefs.push(BriefFile {
                    name,
                    place,
                    brief: Brief::parse(text.as_bytes()),
                }),
                _ => panic!("{path} is no brief path"),
            }
        }
        project
    }

    fn text_of(project: &Project, path: &str) -> String {
        let path = BoardPath::parse(&format!("shop/{path}")).unwrap();
        String::from_utf8(project.bytes(&path).unwrap()).unwrap()
    }

    fn refused<T: std::fmt::Debug>(result: Result<T, Error>) -> String {
        match result {
            Err(Error::Refused(why)) => why,
            other => panic!("not a refusal: {other:?}"),
        }
    }

    #[test]
    fn a_new_brief_is_a_draft_header() {
        let mut shop = project(&[], &[]);
        let base = Oid::parse(b"86743aa86743aa86743aa86743aa86743aa86743\n").unwrap();
        let path = new_brief(
            &mut shop,
            BriefId::new(129),
            &"fix-login".parse().unwrap(),
            &base,
            at("2026-11-20T16:31:07Z"),
            false,
            None,
        );
        assert_eq!(path.to_string(), "shop/briefs/129-fix-login.md");
        assert_eq!(changed(&shop), ["shop/briefs/129-fix-login.md"]);
        assert!(text_of(&shop, "briefs/129-fix-login.md").starts_with(
            "id: 129\nstatus: draft\nbase: 86743aa86743aa86743aa86743aa86743aa86743\n\
                 created: 2026-11-20T16:31:07Z\n\n# \n\n## Task\n"
        ));
    }

    #[test]
    fn queue_stamps_a_draft_with_text_in_every_required_section() {
        let draft = format!("id: 1\nstatus: draft\nplanner: planner\n\n{SECTIONS}");
        let mut shop = with_briefs(&[("briefs/1-a.md", &draft)], &[41, 52]);
        assert_eq!(
            queue(
                &mut shop,
                BriefId::new(1),
                Queueing::default(),
                at("2026-11-20T16:40:12Z"),
                &|| Ok(Roster::parse("planner claude m - deep x review")),
                &|| Ok(vec!["reader".parse().unwrap()]),
            )
            .unwrap(),
            "queued 1"
        );
        assert_eq!(
            text_of(&shop, "briefs/1-a.md"),
            format!(
                "id: 1\nstatus: queued\nplanner: planner\nplan-reviewer: reader\nqueued: 2026-11-20T16:40:12Z\n\n{SECTIONS}"
            )
        );
        assert_eq!(changed(&shop), ["shop/briefs/1-a.md"]);
    }

    #[test]
    fn queue_names_every_section_without_text() {
        // Case does not matter; a heading in a fence and blank lines are no
        // text; Report runs to the end, so what follows it is no section.
        let draft = "id: 1\nstatus: draft\n\n## TASK\nt\n## design\n \n\
                     ## Premises\n```\n## Out of scope\n```\n## Verification\nv\n\
                     ## Report\n## Not doable by the worker\nn\n## Worker protocol\nw\n";
        let mut shop = with_briefs(&[("briefs/1-a.md", draft)], &[]);
        assert_eq!(
            refused(queue(
                &mut shop,
                BriefId::new(1),
                Queueing::default(),
                at("2026-11-20T16:40:12Z"),
                &|| panic!("an incomplete draft needs no roster"),
                &|| panic!("an incomplete draft needs no review"),
            )),
            "queue 1: no text under ## Design, ## Out of scope, ## Not doable by the worker; \
             every one of Task, Design, Premises, Out of scope, Verification, \
             Not doable by the worker needs a line"
        );
        assert_eq!(text_of(&shop, "briefs/1-a.md"), draft);
    }

    #[test]
    fn queue_refuses_a_brief_that_is_not_one_draft() {
        let full = |status: &str| format!("status: {status}\n\n{SECTIONS}");
        let mut shop = with_briefs(
            &[
                ("briefs/1-a.md", &full("queued")),
                ("briefs/2-a.md", &full("draft")),
                ("briefs/2-b.md", &full("draft")),
                ("briefs/done/3-a.md", &full("draft")),
                ("briefs/4-a.md", SECTIONS),
                ("briefs/5-a.md", &full("wip")),
            ],
            &[1],
        );
        let now = at("2026-11-20T16:40:12Z");
        let mut queue_one = |number: u32| {
            refused(queue(
                &mut shop,
                BriefId::new(number),
                Queueing::default(),
                now,
                &|| panic!("an ineligible brief needs no roster"),
                &|| panic!("an ineligible brief needs no review"),
            ))
        };
        assert_eq!(queue_one(1), "queue 1: it is queued, not draft or parked");
        assert_eq!(
            queue_one(2),
            "queue 2: 2 is on 2 files; fix the duplicate first"
        );
        assert_eq!(queue_one(3), "queue 3: it is filed, not draft or parked");
        assert_eq!(queue_one(4), "queue 4: it has no `status:` line");
        assert_eq!(queue_one(5), "queue 5: its status `wip` is unknown");
        assert_eq!(queue_one(7), "queue 7: no such brief");
        assert_eq!(changed(&shop), Vec::<String>::new());
    }

    #[test]
    fn next_claims_the_brief_queued_longest() {
        let queued = |stamp: &str| format!("status: queued\nqueued: {stamp}\n");
        let mut shop = with_briefs(
            &[
                ("briefs/1-draft.md", "status: draft\n"),
                ("briefs/2-later.md", &queued("2026-11-20T16:40:13Z")),
                ("briefs/3-by-hand.md", "status: queued\n"),
                ("briefs/4-first.md", &queued("2026-11-20T16:40:12Z")),
                ("briefs/5-tie.md", &queued("2026-11-20T16:40:12Z")),
                ("briefs/done/6-filed.md", &queued("2000-01-01T00:00:00Z")),
                ("briefs/7-reported.md", "status: reported\n"),
            ],
            &[],
        );
        let now = at("2026-11-20T17:00:00Z");
        let mut order = Vec::new();
        while let Claim::Claimed(number, path) = next(&mut shop, now).unwrap() {
            order.push((number.get(), path.to_string()));
            if number.get() == 4 {
                // The claim as it stands, before the report moves it on.
                assert_eq!(
                    text_of(&shop, "briefs/4-first.md"),
                    "status: started\nqueued: 2026-11-20T16:40:12Z\nstarted: 2026-11-20T17:00:00Z\n"
                );
            }
            report(&mut shop, number, &"r".parse().unwrap(), &[], false, now).unwrap();
        }
        assert_eq!(
            order,
            [
                (4, "shop/briefs/4-first.md".to_owned()),
                (5, "shop/briefs/5-tie.md".to_owned()),
                (2, "shop/briefs/2-later.md".to_owned()),
                (3, "shop/briefs/3-by-hand.md".to_owned()),
            ]
        );
    }

    #[test]
    fn next_is_refused_while_a_brief_is_in_flight_naming_it() {
        for status in ["started", "blocked"] {
            for queue in [true, false] {
                let mut files = vec![
                    ("briefs/2-flight.md", format!("status: {status}\n")),
                    ("briefs/5-flight.md", "status: started\n".to_owned()),
                ];
                if queue {
                    files.push(("briefs/3-queued.md", "status: queued\n".to_owned()));
                }
                let files: Vec<(&str, &str)> =
                    files.iter().map(|(p, t)| (*p, t.as_str())).collect();
                let mut shop = with_briefs(&files, &[]);
                assert_eq!(
                    refused(next(&mut shop, at("2026-11-20T17:00:00Z"))),
                    format!("next: brief 2 is {status}: one run at a time in a checkout"),
                    "{status}, queue: {queue}"
                );
                assert_eq!(changed(&shop), Vec::<String>::new());
                if queue {
                    assert_eq!(text_of(&shop, "briefs/3-queued.md"), "status: queued\n");
                }
            }
        }
    }

    #[test]
    fn next_is_held_up_by_no_other_status_nor_by_a_filed_brief_s_header() {
        let mut shop = with_briefs(
            &[
                ("briefs/1-draft.md", "status: draft\n"),
                ("briefs/parked/2-parked.md", "status: parked\n"),
                ("briefs/3-reported.md", "status: reported\n"),
                ("briefs/done/4-filed.md", "status: started\n"),
                ("briefs/done/5-filed.md", "status: blocked\n"),
                ("briefs/6-queued.md", "status: queued\n"),
            ],
            &[],
        );
        assert_eq!(
            next(&mut shop, at("2026-11-20T17:00:00Z")).unwrap(),
            Claim::Claimed(
                BriefId::new(6),
                BoardPath::parse("shop/briefs/6-queued.md").unwrap()
            )
        );
    }

    #[test]
    fn a_claim_holds_up_the_next_until_it_is_reported() {
        let mut shop = with_briefs(
            &[
                ("briefs/1-a.md", "status: queued\n"),
                ("briefs/2-b.md", "status: queued\n"),
            ],
            &[],
        );
        let now = at("2026-11-20T17:00:00Z");
        assert!(matches!(next(&mut shop, now).unwrap(), Claim::Claimed(n, _) if n.get() == 1));
        let before = text_of(&shop, "briefs/2-b.md");
        assert_eq!(
            refused(next(&mut shop, now)),
            "next: brief 1 is started: one run at a time in a checkout"
        );
        assert_eq!(text_of(&shop, "briefs/2-b.md"), before);
        report(
            &mut shop,
            BriefId::new(1),
            &"r".parse().unwrap(),
            &[],
            false,
            now,
        )
        .unwrap();
        assert!(matches!(next(&mut shop, now).unwrap(), Claim::Claimed(n, _) if n.get() == 2));
    }

    #[test]
    fn next_on_an_empty_queue_changes_nothing() {
        let mut shop = with_briefs(&[("briefs/1-a.md", "status: draft\n")], &[]);
        assert_eq!(
            next(&mut shop, at("2026-11-20T17:00:00Z")).unwrap(),
            Claim::Empty
        );
        assert_eq!(changed(&shop), Vec::<String>::new());
    }

    #[test]
    fn next_refuses_a_number_on_two_files() {
        let mut shop = with_briefs(
            &[
                ("briefs/1-a.md", "status: queued\n"),
                ("briefs/done/1-b.md", ""),
            ],
            &[],
        );
        assert_eq!(
            refused(next(&mut shop, at("2026-11-20T17:00:00Z"))),
            "next: 1 is on 2 files; fix the duplicate first"
        );
    }

    fn entry(text: &str) -> EntryText {
        EntryText::new(text.parse().unwrap()).unwrap()
    }

    const T: &str = "2026-11-20T17:10:00Z";

    #[test]
    fn block_puts_the_question_under_questions_and_stamps_blocked() {
        let mut shop = with_briefs(
            &[(
                "briefs/1-a.md",
                "status: started\nstarted: 2026-11-20T17:00:00Z\n\n## Task\nt\n",
            )],
            &[],
        );
        assert_eq!(
            block(&mut shop, BriefId::new(1), &entry("Which db?"), at(T)).unwrap(),
            "blocked 1"
        );
        assert_eq!(
            text_of(&shop, "briefs/1-a.md"),
            format!(
                "status: blocked\nstarted: 2026-11-20T17:00:00Z\nblocked: {T}\n\n\
                 ## Task\nt\n## Questions\n\n### {T}\n\nWhich db?\n"
            )
        );
        assert_eq!(changed(&shop), ["shop/briefs/1-a.md"]);
    }

    #[test]
    fn amend_resumes_a_blocked_brief_and_keeps_the_status_of_others() {
        let mut shop = with_briefs(
            &[
                ("briefs/1-a.md", "status: blocked\n\n## Questions\nq\n"),
                ("briefs/2-a.md", "status: queued\n"),
                ("briefs/3-a.md", "status: started\nstarted: x\n"),
            ],
            &[],
        );
        let mut amend_one = |number: u32| {
            amend(
                &mut shop,
                BriefId::new(number),
                &entry("Use sqlite."),
                at(T),
            )
        };
        assert_eq!(amend_one(1).unwrap(), "amended 1, resumed");
        assert_eq!(amend_one(2).unwrap(), "amended 2");
        assert_eq!(amend_one(3).unwrap(), "amended 3");
        assert_eq!(
            text_of(&shop, "briefs/1-a.md"),
            format!(
                "status: started\n\n## Questions\nq\n## Amendments\n\n### {T}\n\nUse sqlite.\n"
            )
        );
        // A resume is no new start.
        assert_eq!(
            text_of(&shop, "briefs/3-a.md"),
            format!("status: started\nstarted: x\n## Amendments\n\n### {T}\n\nUse sqlite.\n")
        );
        assert!(text_of(&shop, "briefs/2-a.md").starts_with("status: queued\n## Amendments\n"));
    }

    #[test]
    fn report_makes_the_report_and_stamps_reported() {
        let mut shop = with_briefs(&[("briefs/1-a.md", "status: started\n\n## Task\nt\n")], &[]);
        let text: Text = "Ran:\n## Checks\nall green\n".parse().unwrap();
        assert_eq!(
            report(&mut shop, BriefId::new(1), &text, &[], false, at(T)).unwrap(),
            "reported 1"
        );
        assert_eq!(
            text_of(&shop, "briefs/1-a.md"),
            format!(
                "status: reported\nreported: {T}\n\n## Task\nt\n## Report\nRan:\n## Checks\nall green\n"
            )
        );
    }

    #[test]
    fn report_not_built_checks_status_first_and_only_counts_draft_queued_or_parked_briefs() {
        let mut shop = with_briefs(
            &[
                ("briefs/1-a.md", "status: queued\n"),
                ("briefs/2-wait.md", "status: queued\nafter: 1\n"),
            ],
            &[],
        );
        let text: Text = "Not built.\n".parse().unwrap();
        assert_eq!(
            refusal(report(&mut shop, BriefId::new(1), &text, &[], true, at(T))),
            "report 1: it is queued, not started"
        );

        let mut shop = with_briefs(
            &[
                ("briefs/1-a.md", "status: started\n"),
                ("briefs/2-started.md", "status: started\nafter: 1\n"),
                ("briefs/3-blocked.md", "status: blocked\nafter: 1\n"),
                ("briefs/4-reported.md", "status: reported\nafter: 1\n"),
                ("briefs/done/5-filed.md", "status: filed\nafter: 1\n"),
            ],
            &[],
        );
        assert_eq!(
            report(&mut shop, BriefId::new(1), &text, &[], true, at(T)).unwrap(),
            "reported 1"
        );
    }

    #[test]
    fn drop_checks_existence_first_and_only_counts_draft_queued_or_parked_briefs() {
        let mut shop = with_briefs(&[("briefs/1-wait.md", "status: queued\nafter: b1\n")], &[1]);
        assert_eq!(
            refusal(drop_items(
                &mut shop,
                &[ItemId::Backlog(backlog(1)), ItemId::Backlog(backlog(9))]
            )),
            "drop b9: no such backlog item"
        );
        assert_eq!(
            refusal(drop_items(
                &mut shop,
                &[ItemId::Backlog(backlog(1)), ItemId::Backlog(backlog(1))]
            )),
            "drop b1: brief 1 waits on it; `board after 1 <id>` or `board after 1 --none` comes first"
        );

        let mut shop = with_briefs(
            &[
                ("briefs/1-started.md", "status: started\nafter: b1\n"),
                ("briefs/2-blocked.md", "status: blocked\nafter: b1\n"),
                ("briefs/3-reported.md", "status: reported\nafter: b1\n"),
                ("briefs/done/4-filed.md", "status: filed\nafter: b1\n"),
            ],
            &[1],
        );
        assert_eq!(
            drop_items(&mut shop, &[ItemId::Backlog(backlog(1))]).unwrap(),
            "dropped b1"
        );
    }

    /// Each command from every status it does not take, and on a number that
    /// names no single brief: refused, nothing changed.
    #[test]
    fn block_amend_and_report_refuse_a_brief_in_the_wrong_status() {
        let files: Vec<(String, String)> = ["draft", "queued", "started", "blocked", "reported"]
            .iter()
            .enumerate()
            .map(|(n, status)| {
                (
                    format!("briefs/{}-{status}.md", n + 1),
                    format!("status: {status}\n"),
                )
            })
            .chain([
                ("briefs/done/6-filed.md".to_owned(), String::new()),
                ("briefs/7-none.md".to_owned(), "# no header\n".to_owned()),
                ("briefs/8-a.md".to_owned(), "status: started\n".to_owned()),
                ("briefs/done/8-b.md".to_owned(), String::new()),
            ])
            .collect();
        let files: Vec<(&str, &str)> = files.iter().map(|(p, t)| (&p[..], &t[..])).collect();
        let text: Text = "x".parse().unwrap();
        let mut refusals = Vec::new();
        for number in 1..=9 {
            let id = BriefId::new(number);
            for command in 0..3 {
                // Each on the files as they are: one that goes through
                // changes the status the next one sees.
                let mut shop = with_briefs(&files, &[]);
                let result = match command {
                    0 => block(&mut shop, id, &entry("x"), at(T)),
                    1 => amend(&mut shop, id, &entry("x"), at(T)),
                    _ => report(&mut shop, id, &text, &[], false, at(T)),
                };
                if let Err(Error::Refused(why)) = result {
                    refusals.push(why);
                }
            }
        }
        assert_eq!(
            refusals,
            [
                "block 1: it is draft, not started",
                "amend 1: it is draft, not queued, started or blocked",
                "report 1: it is draft, not started",
                "block 2: it is queued, not started",
                "report 2: it is queued, not started",
                "block 4: it is blocked, not started",
                "report 4: it is blocked, not started",
                "block 5: it is reported, not started",
                "amend 5: it is reported, not queued, started or blocked",
                "report 5: it is reported, not started",
                "block 6: it is filed, not started",
                "amend 6: it is filed, not queued, started or blocked",
                "report 6: it is filed, not started",
                "block 7: it has no `status:` line",
                "amend 7: it has no `status:` line",
                "report 7: it has no `status:` line",
                "block 8: 8 is on 2 files; fix the duplicate first",
                "amend 8: 8 is on 2 files; fix the duplicate first",
                "report 8: 8 is on 2 files; fix the duplicate first",
                "block 9: no such brief",
                "amend 9: no such brief",
                "report 9: no such brief",
            ]
        );
        let mut shop = with_briefs(&files, &[]);
        for number in [1, 5, 6, 7, 8, 9] {
            let id = BriefId::new(number);
            let _ = block(&mut shop, id, &entry("x"), at(T));
            let _ = amend(&mut shop, id, &entry("x"), at(T));
            let _ = report(&mut shop, id, &text, &[], false, at(T));
        }
        assert_eq!(changed(&shop), Vec::<String>::new());
    }

    fn counted(count: usize) -> Commits {
        Commits::Counted {
            count,
            repository: PathBuf::from("/w/shop"),
        }
    }

    fn paths(project: &Project) -> Vec<String> {
        project
            .changed_paths()
            .iter()
            .map(BoardPath::to_string)
            .collect()
    }

    #[test]
    fn file_prints_the_commit_count_and_moves_the_brief() {
        let mut shop = with_briefs(&[("briefs/1-a.md", "status: reported\n")], &[]);
        let filed = file(&mut shop, BriefId::new(1), &Commits::Skipped, at(T)).unwrap();
        assert_eq!(filed.to_string(), "filed 1 (no commits)");
        assert_eq!(
            paths(&shop),
            ["shop/briefs/1-a.md", "shop/briefs/done/1-a.md"]
        );

        let mut shop = with_briefs(&[("briefs/2-a.md", "status: reported\n")], &[]);
        let filed = file(&mut shop, BriefId::new(2), &counted(1), at(T)).unwrap();
        assert_eq!(filed.to_string(), "filed 2 (1 commit)");
    }

    #[test]
    fn file_refuses_what_it_cannot_file_and_changes_nothing() {
        let files = [
            ("briefs/1-a.md", "status: started\n"),
            ("briefs/2-a.md", "status: reported\n"),
            ("briefs/done/5-a.md", "status: filed\n"),
            ("briefs/6-a.md", "status: reported\n"),
            ("briefs/done/6-b.md", ""),
            ("briefs/7-a.md", "# no header\n"),
        ];
        let backlog = &[1, 2];
        let refusals: Vec<String> = [
            (1, counted(2)),
            (2, counted(0)),
            (5, counted(1)),
            (6, counted(1)),
            (7, counted(1)),
            (8, counted(1)),
        ]
        .into_iter()
        .map(|(number, commits)| {
            let mut shop = with_briefs(&files, backlog);
            let result = file(&mut shop, BriefId::new(number), &commits, at(T));
            assert_eq!(paths(&shop), Vec::<String>::new(), "{number}");
            refused(result)
        })
        .collect();
        assert_eq!(
            refusals,
            [
                "file 1: it is started, not reported",
                "file 2: no commit reachable from HEAD in /w/shop has the trailer `Brief: 2`; \
                 the worker puts it on every commit of the brief (--no-commits files a brief \
                 that changed nothing there)",
                "file 5: it is filed, not reported",
                "file 6: 6 is on 2 files; fix the duplicate first",
                "file 7: it has no `status:` line",
                "file 8: no such brief",
            ]
        );

        // No repository to count in: told after the status, as usage.
        let nowhere = || Commits::NoRepository {
            at: PathBuf::from("/w"),
            said: "not a git repository".to_owned(),
        };
        let mut shop = with_briefs(&files, backlog);
        assert_eq!(
            refused(file(&mut shop, BriefId::new(1), &nowhere(), at(T))),
            "file 1: it is started, not reported"
        );
        match file(&mut shop, BriefId::new(2), &nowhere(), at(T)) {
            Err(Error::Usage(why)) => assert_eq!(
                why,
                "file 2: no repository at /w to count the brief's commits in \
                 (not a git repository); run it in the project's checkout, or file with \
                 --no-commits"
            ),
            other => panic!("not a usage error: {other:?}"),
        }
        assert_eq!(paths(&shop), Vec::<String>::new());
    }
}
