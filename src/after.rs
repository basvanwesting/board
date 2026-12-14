//! `after:`: a brief, a chore or a backlog item that waits on one other
//! item of its board (owner, 2026-11-26: "they might have a dependency to
//! another item (brief/chore/backlog) more as a linked list").
//!
//! One predecessor, as a chain says a sequence and a row can show one ID;
//! a brief that needs two goes after the later one. Enforced on briefs by
//! `run`'s claim (skips a brief whose target is unsatisfied), `report
//! --not-built` (refuses while a draft, queued or parked brief waits on the
//! brief) and `drop` (refuses while a draft, queued or parked brief waits on
//! the backlog item); on chores and backlog items it is shown, never
//! enforced. So no order of the queue can break a dependency, and `queue
//! --first` needs no check of its own.
//!
//! A talk can be waited on (a brief that needs a decision still being
//! talked over) and waits on nothing itself: a talk is the owner's and the
//! planner's to keep going, and nothing claims it.

use crate::brief::Status;
use crate::id::{BriefId, ItemId, ListId};
use crate::project::Project;
use crate::talk::TalkStatus;

/// The header key.
pub(crate) const KEY: &str = "after";

/// The target an `after:` value names; `None` for a value that is no id,
/// which lint reports and which holds nothing up.
pub(crate) fn parse(value: &[u8]) -> Option<ItemId> {
    str::from_utf8(value).ok()?.trim().parse().ok()
}

/// The raw `after:` value of an item or brief of the project, when it is
/// there and has one.
fn value_of(project: &Project, id: ItemId) -> Option<&[u8]> {
    match id {
        ItemId::Brief(number) => project
            .briefs()
            .iter()
            .find(|file| file.name.number() == number)?
            .brief
            .get(KEY),
        ItemId::Chore(_) | ItemId::Backlog(_) => {
            let list = list_id(id)?;
            project.list(list.kind()).get(list.get())?.get(KEY)
        }
        // A talk waits on nothing: an `after:` typed into one is not read.
        ItemId::Talk(_) => None,
    }
}

/// What the item or brief `id` waits on, as its file says, satisfied or not.
pub(crate) fn target_of(project: &Project, id: ItemId) -> Option<ItemId> {
    value_of(project, id).and_then(parse)
}

/// Whether a wait on `target` is over: a brief that is reported or filed, a
/// talk that is filed, or no file with that id on the board (a chore done,
/// a backlog item, brief or talk deleted by hand, or an id never given: a
/// hand-written `after:` the write-time check never saw, which so holds
/// nothing up). `drop` refuses while a brief waits on a backlog item, while
/// this rule stays for hand-deleted files. One rule for every kind of target.
pub(crate) fn satisfied(project: &Project, target: ItemId) -> bool {
    match target {
        ItemId::Brief(number) => project
            .briefs()
            .iter()
            .filter(|file| file.name.number() == number)
            .all(|file| matches!(file.status(), Ok(Status::Reported | Status::Filed))),
        ItemId::Chore(_) | ItemId::Backlog(_) => {
            let Some(list) = list_id(target) else {
                return true;
            };
            project.list(list.kind()).get(list.get()).is_none()
        }
        ItemId::Talk(id) => project
            .talks()
            .iter()
            .filter(|file| file.id == id)
            .all(|file| file.status() == Ok(TalkStatus::Filed)),
    }
}

/// What `id` still waits on: its target while that is unsatisfied; `None`
/// when it waits on nothing. What `ls` and the rows show (`  after <id>`),
/// and what holds a brief back from `run`'s claim.
pub(crate) fn waits_on(project: &Project, id: ItemId) -> Option<ItemId> {
    target_of(project, id).filter(|target| !satisfied(project, *target))
}

/// The draft, queued or parked briefs of `project` whose `after:` names
/// `target`, in ascending number order.
///
/// Only briefs in these statuses still wait on `target`: a started or blocked
/// brief is already in flight, and a reported or filed brief is done. Chores
/// and backlog items are left out: their `after:` is display only.
pub(crate) fn waiting_briefs(project: &Project, target: ItemId) -> Vec<BriefId> {
    let mut briefs: Vec<BriefId> = project
        .briefs()
        .iter()
        .filter(|file| {
            matches!(
                file.status(),
                Ok(Status::Draft | Status::Queued | Status::Parked)
            )
        })
        .filter(|file| file.brief.get(KEY).and_then(parse) == Some(target))
        .map(|file| file.name.number())
        .collect();
    briefs.sort_unstable();
    briefs.dedup();
    briefs
}

/// Why `id` may not wait on `target`, the file aside: itself, or a target
/// whose own chain of `after:` leads back to `id`, which would never be
/// claimed. `None` when it may.
pub(crate) fn refusal(project: &Project, id: ItemId, target: ItemId) -> Option<String> {
    if target == id {
        return Some(format!("{id} cannot wait on itself"));
    }
    let mut seen = vec![target];
    let mut at = target;
    while let Some(next) = target_of(project, at) {
        if next == id {
            let chain: Vec<String> = seen.iter().map(ItemId::to_string).collect();
            return Some(format!(
                "a loop: {id} → {} → {id}, which would wait for ever",
                chain.join(" → ")
            ));
        }
        if seen.contains(&next) {
            // A loop that does not pass `id`: lint's to report, not this
            // write's to refuse.
            return None;
        }
        seen.push(next);
        at = next;
    }
    None
}

/// A chore's or backlog item's id as the lists take it.
fn list_id(id: ItemId) -> Option<ListId> {
    match id {
        ItemId::Brief(_) | ItemId::Talk(_) => None,
        ItemId::Chore(chore) => Some(ListId::Chore(chore)),
        ItemId::Backlog(backlog) => Some(ListId::Backlog(backlog)),
    }
}
