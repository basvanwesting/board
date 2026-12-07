//! What is wrong with a project's files, for the user to fix by hand.
//!
//! The parsers take anything, so a hand edit never stops the tool. Lint is
//! where the edits that leave an item unusable come up: an id that names two
//! things, an item without its group, a brief or a talk no command will
//! move.

use std::collections::BTreeMap;
use std::fmt;

use crate::after;
use crate::brief::BadStatus;
use crate::id::{BriefId, ItemId, ListId, ListKind, TalkId};
use crate::project::{FileOf, Place, Project};
use crate::roster::LineProblem;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finding {
    /// Relative to the board-data root.
    pub file: String,
    /// From 1, when the finding is about one line.
    pub line: Option<usize>,
    pub problem: Problem,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Problem {
    /// A brief number that another file of the project carries too.
    DuplicateBrief { number: BriefId, other: String },
    /// A talk id that another file of the project carries too: one in
    /// `talks/` and one in `talks/done/`.
    DuplicateTalk { id: TalkId, other: String },
    /// A brief outside `briefs/parked/` and `briefs/done/` without a status
    /// a command can move on from.
    Status(BadStatus),
    /// A talk in `talks/` whose status no command can move on from, as
    /// found; a missing one is a [`Problem::MissingKey`].
    TalkStatus(String),
    /// The header's `id:` is not the number in the file name. The file name
    /// is the one the tool goes by.
    HeaderId { found: String, name: BriefId },
    /// A chore's, backlog item's or talk's header `id:` is not the id of
    /// its file name, which is the one the tool goes by.
    ItemHeaderId { found: String, name: ItemId },
    /// An item's file without a key it needs: `id`, `group`, `created`; a
    /// talk's: `id`, `status`, `created`.
    MissingKey(&'static str),
    /// An item's or talk's file without its `# ` title line.
    NoTitle,
    /// An `after:` that is no id, as found: it holds nothing up.
    BadAfter(String),
    /// An `after:` a write would refuse: the item itself, a loop, or a
    /// backlog item the brief closes, none of which would ever be over
    /// (`after::refusal`). The highest id ever given
    /// is not checked: only a write reads history, and an `after:` to an id
    /// never given has no file, so it holds nothing up.
    Wait(String),
    /// An `.md` file below `briefs/`, `chores/`, `backlog/` or `talks/` that is not
    /// named as the board names its files.
    Misnamed,
    /// An open brief's `worker:` that is no tier, as `Brief::worker` says
    /// it: `run` refuses the claim while that brief is first in the queue,
    /// so a typo by hand is said at the next write, not at the next run.
    Worker(String),
    /// The local version of a brief, item, talk or the roster that lost to
    /// the remote's in a merge.
    LocalCopy(FileOf),
    /// A line of the roster that does not parse (`roster.rs`).
    Roster(LineProblem),
}

impl fmt::Display for Finding {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.line {
            Some(line) => write!(f, "{}:{line}: {}", self.file, self.problem),
            None => write!(f, "{}: {}", self.file, self.problem),
        }
    }
}

impl fmt::Display for Problem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Problem::DuplicateBrief { number, other } => write!(
                f,
                "duplicate brief number {number}, also {other}; give one of the two another number"
            ),
            Problem::DuplicateTalk { id, other } => write!(
                f,
                "duplicate talk id {id}, also {other}; delete the one that is not the talk"
            ),
            Problem::TalkStatus(found) => write!(
                f,
                "unknown status `{}`; {OPEN_TALK_STATUSES}",
                found.escape_debug()
            ),
            Problem::Status(BadStatus::Missing) => {
                write!(f, "no `status:` line; {OPEN_STATUSES}")
            }
            Problem::Status(BadStatus::Unknown(found)) => {
                write!(
                    f,
                    "unknown status `{}`; {OPEN_STATUSES}",
                    found.escape_debug()
                )
            }
            Problem::HeaderId { found, name } => write!(
                f,
                "header id `{}` differs from the file name's {name}",
                found.escape_debug()
            ),
            Problem::ItemHeaderId { found, name } => write!(
                f,
                "header id `{}` differs from the file name's {name}",
                found.escape_debug()
            ),
            // The finding a file from before groups on the backlog gives:
            // it names the command that fixes them all at once.
            Problem::MissingKey("group") => f.write_str(
                "no `group:` line, or an empty one; `board migrate` gives it `group: Default`",
            ),
            Problem::MissingKey(key) => write!(f, "no `{key}:` line"),
            Problem::NoTitle => f.write_str("no `# ` title line after the header"),
            Problem::BadAfter(found) => write!(
                f,
                "after `{}` is no id like 128, c12 or b41, so it waits on nothing",
                found.escape_debug()
            ),
            Problem::Wait(why) => write!(f, "after: {why}"),
            Problem::Worker(why) => write!(
                f,
                "{why}; a queued brief with this worker value cannot be claimed by `board run`"
            ),
            Problem::Misnamed => f.write_str(
                "not named as the board names its files (briefs/[parked/|done/]<number>-<slug>.md, \
                 chores/c<id>.md, backlog/b<id>.md, talks/[done/]t<id>.md), so it is not synced",
            ),
            Problem::LocalCopy(of) => write!(
                f,
                "unmerged local version of {of}; merge it by hand, then delete this file"
            ),
            Problem::Roster(problem) => write!(
                f,
                "{problem}; `board agent`, `board agents` and `board review` are refused until it is fixed"
            ),
        }
    }
}

const OPEN_STATUSES: &str = "a brief outside briefs/parked/ and briefs/done/ is draft, queued, \
                             started, blocked or reported";

const OPEN_TALK_STATUSES: &str = "a talk outside talks/done/ is discussing or asked";

/// Every finding of the project, in a fixed order: the chores and the
/// backlog items by id, the briefs by number, the talks by id, the misnamed
/// files, then the conflict copies.
///
/// A conflict copy is reported on every lint, and so after every write in its
/// project, until it is deleted: the merge says so once, and a local version
/// nobody merges is lost work that nothing else points at.
///
/// A chore without a check is no finding (owner, 2026-11-25: a check is
/// optional, "and then we also don't warn"), nor is a key the tool does not
/// know.
pub fn lint(project: &Project) -> Vec<Finding> {
    let mut findings = Vec::new();
    for kind in ListKind::ALL {
        items(project, kind, &mut findings);
    }
    briefs(project, &mut findings);
    talks(project, &mut findings);
    findings.extend(project.misnamed.iter().map(|file| Finding {
        file: file.clone(),
        line: None,
        problem: Problem::Misnamed,
    }));
    findings.extend(project.copies.iter().map(|(file, of)| Finding {
        file: file.clone(),
        line: None,
        problem: Problem::LocalCopy(*of),
    }));
    findings
}

fn items(project: &Project, kind: ListKind, findings: &mut Vec<Finding>) {
    let items = project.list(kind);
    for number in items.numbers() {
        let item = items.get(number).expect("listed");
        let id = list_id(kind, number);
        let file = project.item_path(id).to_string();
        let mut finding = |problem| {
            findings.push(Finding {
                file: file.clone(),
                line: None,
                problem,
            });
        };
        // An item without a group is a finding, not a refusal: it is listed
        // under the empty name, so it is seen, and every command works on
        // it. Rejected: refusing commands until `migrate`, as a list file
        // is refused; that refusal is for a board that would look empty and
        // a write landing beside items the tool cannot see, and neither
        // holds here. An old order key is no finding either: a key the tool
        // does not know.
        for key in ["id", "group", "created"] {
            let missing = match key {
                // An empty value lists as a missing one does.
                "group" => item.group().is_none(),
                _ => item.get(key).is_none(),
            };
            if missing {
                finding(Problem::MissingKey(key));
            }
        }
        if let Some(found) = item.get("id")
            && found != id.to_string().as_bytes()
        {
            finding(Problem::ItemHeaderId {
                found: String::from_utf8_lossy(found).into_owned(),
                name: ItemId::from(id),
            });
        }
        if item.title().is_none() {
            finding(Problem::NoTitle);
        }
        if let Some(problem) = wait(project, ItemId::from(id), item.get(after::KEY)) {
            finding(problem);
        }
    }
}

fn list_id(kind: ListKind, number: u32) -> ListId {
    match kind {
        ListKind::Chores => {
            ListId::Chore(crate::id::ChoreId::new(number).expect("an item's id is past 0"))
        }
        ListKind::Backlog => {
            ListId::Backlog(crate::id::BacklogId::new(number).expect("an item's id is past 0"))
        }
    }
}

/// What is wrong with the `after:` value of `id`, if anything.
fn wait(project: &Project, id: ItemId, value: Option<&[u8]>) -> Option<Problem> {
    let value = value?;
    match after::parse(value) {
        None => Some(Problem::BadAfter(
            String::from_utf8_lossy(value).into_owned(),
        )),
        Some(target) => after::refusal(project, id, target, None).map(Problem::Wait),
    }
}

fn briefs(project: &Project, findings: &mut Vec<Finding>) {
    let mut first_files: BTreeMap<BriefId, String> = BTreeMap::new();
    for file in &project.briefs {
        let number = file.name.number();
        let path = file.path(&project.name).to_string();
        let mut finding = |problem| {
            findings.push(Finding {
                file: path.clone(),
                line: None,
                problem,
            });
        };
        let first_file = first_files.entry(number).or_insert_with(|| path.clone());
        if *first_file != path {
            finding(Problem::DuplicateBrief {
                number,
                other: first_file.clone(),
            });
        }
        if let Err(bad) = file.status() {
            finding(Problem::Status(bad));
        }
        if let Some(problem) = wait(project, ItemId::Brief(number), file.brief.get(after::KEY)) {
            finding(problem);
        }
        if file.place != Place::Done
            && let Err(why) = file.brief.worker()
        {
            finding(Problem::Worker(why));
        }
        // A brief without an `id:` line is fine: the file name has the
        // number, and an archived brief has no header at all.
        if let Some(found) = file.brief.get("id")
            && BriefId::parse(found) != Some(number)
        {
            finding(Problem::HeaderId {
                found: String::from_utf8_lossy(found).into_owned(),
                name: number,
            });
        }
    }
}

fn talks(project: &Project, findings: &mut Vec<Finding>) {
    let mut first_files: BTreeMap<TalkId, String> = BTreeMap::new();
    for file in project.talks() {
        let path = file.path(&project.name).to_string();
        let mut finding = |problem| {
            findings.push(Finding {
                file: path.clone(),
                line: None,
                problem,
            });
        };
        let first_file = first_files.entry(file.id).or_insert_with(|| path.clone());
        if *first_file != path {
            finding(Problem::DuplicateTalk {
                id: file.id,
                other: first_file.clone(),
            });
        }
        // A missing status is a missing key, said once; one that is there
        // and wrong is said below. A talk in `talks/done/` is filed by its
        // place, but its header still says so, as the tool writes it.
        for key in ["id", "status", "created"] {
            if file.talk.get(key).is_none() {
                finding(Problem::MissingKey(key));
            }
        }
        if let Err(BadStatus::Unknown(found)) = file.status() {
            finding(Problem::TalkStatus(found));
        }
        if let Some(found) = file.talk.get("id")
            && found != file.id.to_string().as_bytes()
        {
            finding(Problem::ItemHeaderId {
                found: String::from_utf8_lossy(found).into_owned(),
                name: ItemId::Talk(file.id),
            });
        }
        if file.talk.title().is_none() {
            finding(Problem::NoTitle);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::brief::Brief;
    use crate::id::{BacklogId, ChoreId};
    use crate::item::Item;
    use crate::project::{BoardPath, BriefFile, ProjectName};

    fn shop() -> Project {
        Project::empty(ProjectName::parse("shop").unwrap())
    }

    fn brief(path: &str, text: &str) -> BriefFile {
        match BoardPath::parse(&format!("shop/{path}")) {
            Some(BoardPath::Brief { name, place, .. }) => BriefFile {
                name,
                place,
                brief: Brief::parse(text.as_bytes()),
            },
            _ => panic!("{path} is no brief path"),
        }
    }

    fn with_briefs(briefs: Vec<BriefFile>) -> Project {
        Project { briefs, ..shop() }
    }

    fn lines(project: &Project) -> Vec<String> {
        lint(project).iter().map(Finding::to_string).collect()
    }

    #[test]
    fn an_empty_project_has_no_findings() {
        assert_eq!(lint(&shop()), []);
    }

    #[test]
    fn an_open_brief_needs_a_status_a_command_can_move_on_from() {
        let project = with_briefs(vec![
            brief("briefs/1-a.md", "id: 1\nstatus: started\n"),
            brief("briefs/2-b.md", "# No header\n"),
            brief("briefs/3-c.md", "id: 3\nstatus: strated\n"),
            brief("briefs/4-d.md", "id: 4\nstatus: filed\n"),
            brief("briefs/5-e.md", "id: 5\nstatus:\n"),
        ]);
        assert_eq!(
            lines(&project),
            [
                "shop/briefs/2-b.md: no `status:` line; \
                 a brief outside briefs/parked/ and briefs/done/ is draft, queued, started, blocked or reported",
                "shop/briefs/3-c.md: unknown status `strated`; \
                 a brief outside briefs/parked/ and briefs/done/ is draft, queued, started, blocked or reported",
                "shop/briefs/4-d.md: unknown status `filed`; \
                 a brief outside briefs/parked/ and briefs/done/ is draft, queued, started, blocked or reported",
                "shop/briefs/5-e.md: unknown status ``; \
                 a brief outside briefs/parked/ and briefs/done/ is draft, queued, started, blocked or reported",
            ]
        );
    }

    #[test]
    fn a_filed_brief_needs_no_header() {
        let project = with_briefs(vec![
            brief(
                "briefs/done/1-archived.md",
                "# An old brief\n\nNo header.\n",
            ),
            brief("briefs/done/2-moved-by-hand.md", "id: 2\nstatus: started\n"),
            brief("briefs/done/3-filed.md", "id: 3\nstatus: filed\n"),
        ]);
        assert_eq!(lint(&project), []);
    }

    #[test]
    fn the_header_id_is_the_number_of_the_file_name() {
        let project = with_briefs(vec![
            brief("briefs/007-a.md", "id: 7\nstatus: draft\n"),
            brief("briefs/8-b.md", "id: 9\nstatus: draft\n"),
            brief("briefs/9-c.md", "id: nine\nstatus: draft\n"),
            brief("briefs/done/10-d.md", "id: 11\n"),
            brief("briefs/done/12-e.md", "status: filed\n"),
        ]);
        assert_eq!(
            lines(&project),
            [
                "shop/briefs/8-b.md: header id `9` differs from the file name's 8",
                "shop/briefs/9-c.md: header id `nine` differs from the file name's 9",
                "shop/briefs/done/10-d.md: header id `11` differs from the file name's 10",
            ]
        );
    }

    #[test]
    fn a_brief_number_is_on_one_file_open_or_filed() {
        let project = with_briefs(vec![
            brief("briefs/1-a.md", "id: 1\nstatus: draft\n"),
            brief("briefs/2-a.md", "id: 2\nstatus: draft\n"),
            brief("briefs/2-b.md", "id: 2\nstatus: draft\n"),
            brief("briefs/done/002-c.md", ""),
            brief("briefs/done/3-a.md", ""),
        ]);
        assert_eq!(
            lines(&project),
            [
                "shop/briefs/2-b.md: duplicate brief number 2, also shop/briefs/2-a.md; \
                 give one of the two another number",
                "shop/briefs/done/002-c.md: duplicate brief number 2, also shop/briefs/2-a.md; \
                 give one of the two another number",
            ]
        );
    }

    #[test]
    fn a_misnamed_file_is_named() {
        let project = Project {
            misnamed: vec!["shop/briefs/notes.md".to_owned()],
            ..shop()
        };
        assert_eq!(
            lines(&project),
            [
                "shop/briefs/notes.md: not named as the board names its files \
                 (briefs/[parked/|done/]<number>-<slug>.md, chores/c<id>.md, backlog/b<id>.md, talks/[done/]t<id>.md), \
                 so it is not synced"
            ]
        );
    }

    #[test]
    fn a_conflict_copy_is_named() {
        let project = Project {
            copies: vec![
                (
                    "shop/briefs/done/128-x.md.local2".to_owned(),
                    FileOf::Item(ItemId::Brief(BriefId::new(128))),
                ),
                (
                    "shop/chores/c3.md.local".to_owned(),
                    FileOf::Item(ItemId::Chore(ChoreId::new(3).unwrap())),
                ),
            ],
            ..shop()
        };
        assert_eq!(
            lines(&project),
            [
                "shop/briefs/done/128-x.md.local2: unmerged local version of brief 128; \
                 merge it by hand, then delete this file",
                "shop/chores/c3.md.local: unmerged local version of c3; \
                 merge it by hand, then delete this file",
            ]
        );
    }

    fn with_items(chores: &[(u32, &str)], backlog: &[(u32, &str)]) -> Project {
        let mut project = shop();
        for (kind, items) in [(ListKind::Chores, chores), (ListKind::Backlog, backlog)] {
            for (number, text) in items {
                project
                    .list_mut(kind)
                    .insert(*number, Item::parse(text.as_bytes()));
            }
        }
        project
    }

    #[test]
    fn a_well_formed_item_has_no_findings_with_or_without_a_check() {
        let project = with_items(
            &[
                (1, "id: c1\ngroup: Home\ncreated: x\n\n# Do it\n"),
                // No check, an empty check, a key the tool does not know.
                (
                    2,
                    "id: c2\ngroup: Home\ncheck:\nowner: me\ncreated: x\n\n# Do it\n",
                ),
            ],
            &[
                (1, "id: b1\ncreated: x\ngroup: kept\n\n# Later\n\nbody\n"),
                // An order key left from before is a key the tool does not
                // know, a number or not.
                (2, "id: b2\ngroup: g\norder: x\ncreated: x\n\n# Later\n"),
            ],
        );
        assert_eq!(lint(&project), []);
    }

    #[test]
    fn an_item_needs_its_keys() {
        let project = with_items(
            &[(1, "id: c1\n\n# Do it\n")],
            &[
                (1, "from: 126\n\n# Later\n"),
                // An empty group lists as a missing one does.
                (2, "id: b2\ngroup: \ncreated: x\n\n# Later\n"),
            ],
        );
        assert_eq!(
            lines(&project),
            [
                "shop/chores/c1.md: no `group:` line, or an empty one; `board migrate` gives it `group: Default`",
                "shop/chores/c1.md: no `created:` line",
                "shop/backlog/b1.md: no `id:` line",
                "shop/backlog/b1.md: no `group:` line, or an empty one; `board migrate` gives it `group: Default`",
                "shop/backlog/b1.md: no `created:` line",
                "shop/backlog/b2.md: no `group:` line, or an empty one; `board migrate` gives it \
                 `group: Default`",
            ]
        );
    }

    #[test]
    fn an_item_s_header_id_is_its_file_name_s() {
        let project = with_items(
            &[(1, "id: c2\ngroup: g\ncreated: x\n\n# Do it\n")],
            &[(4, "id: c4\ngroup: g\ncreated: x\n\n# Later\n")],
        );
        assert_eq!(
            lines(&project),
            [
                "shop/chores/c1.md: header id `c2` differs from the file name's c1",
                "shop/backlog/b4.md: header id `c4` differs from the file name's b4",
            ]
        );
    }

    #[test]
    fn an_item_has_a_title_line() {
        let project = with_items(
            &[],
            &[(1, "id: b1\ngroup: g\ncreated: x\n\nNo title here\n")],
        );
        assert_eq!(
            lines(&project),
            ["shop/backlog/b1.md: no `# ` title line after the header"]
        );
        let _ = BacklogId::new(1);
    }

    // ---- talks ----

    fn with_talks(talks: &[(&str, &str)]) -> Project {
        let mut project = shop();
        for (path, text) in talks {
            match BoardPath::parse(&format!("shop/{path}")) {
                Some(BoardPath::Talk { id, place, .. }) => {
                    project.talks.push(crate::talk::TalkFile {
                        id,
                        place,
                        talk: crate::talk::Talk::parse(text.as_bytes()),
                    });
                }
                _ => panic!("{path} is no talk path"),
            }
        }
        project
    }

    const TALK: &str = "status: discussing\ncreated: x\n\n# T\n\n## Talk\n";

    #[test]
    fn a_written_talk_has_no_findings_open_or_filed() {
        let project = with_talks(&[
            ("talks/t1.md", &format!("id: t1\n{TALK}")),
            (
                "talks/t2.md",
                &format!("id: t2\n{TALK}").replace("discussing", "asked"),
            ),
            (
                "talks/done/t3.md",
                &format!("id: t3\n{TALK}").replace("discussing", "filed"),
            ),
        ]);
        assert_eq!(lint(&project), []);
    }

    #[test]
    fn a_talk_s_header_id_is_its_file_name_s() {
        let project = with_talks(&[("talks/t1.md", &format!("id: t2\n{TALK}"))]);
        assert_eq!(
            lines(&project),
            ["shop/talks/t1.md: header id `t2` differs from the file name's t1"]
        );
    }

    #[test]
    fn a_talk_needs_its_id_status_and_created() {
        let project = with_talks(&[("talks/t1.md", "note: kept\n\n# T\n\n## Talk\n")]);
        assert_eq!(
            lines(&project),
            [
                "shop/talks/t1.md: no `id:` line",
                "shop/talks/t1.md: no `status:` line",
                "shop/talks/t1.md: no `created:` line",
            ]
        );
    }

    #[test]
    fn a_talk_has_a_title_line() {
        let project = with_talks(&[(
            "talks/t1.md",
            "id: t1\nstatus: asked\ncreated: x\n\n## Talk\n# Not before the talk\n",
        )]);
        assert_eq!(
            lines(&project),
            ["shop/talks/t1.md: no `# ` title line after the header"]
        );
    }

    #[test]
    fn an_open_talk_needs_a_status_a_command_can_move_on_from() {
        let project = with_talks(&[
            (
                "talks/t1.md",
                &format!("id: t1\n{TALK}").replace("discussing", "queued"),
            ),
            (
                "talks/t2.md",
                &format!("id: t2\n{TALK}").replace("discussing", "filed"),
            ),
            // In `talks/done/` the place decides.
            (
                "talks/done/t3.md",
                &format!("id: t3\n{TALK}").replace("discussing", "asked"),
            ),
        ]);
        assert_eq!(
            lines(&project),
            [
                "shop/talks/t1.md: unknown status `queued`; \
                 a talk outside talks/done/ is discussing or asked",
                "shop/talks/t2.md: unknown status `filed`; \
                 a talk outside talks/done/ is discussing or asked",
            ]
        );
    }

    #[test]
    fn a_talk_id_is_on_one_file_open_or_filed() {
        let project = with_talks(&[
            ("talks/t1.md", &format!("id: t1\n{TALK}")),
            (
                "talks/done/t1.md",
                &format!("id: t1\n{TALK}").replace("discussing", "filed"),
            ),
        ]);
        assert_eq!(
            lines(&project),
            [
                "shop/talks/done/t1.md: duplicate talk id t1, also shop/talks/t1.md; \
              delete the one that is not the talk"
            ]
        );
    }

    #[test]
    fn a_misnamed_file_below_talks_is_named() {
        let project = Project {
            misnamed: vec!["shop/talks/t07.md".to_owned()],
            ..shop()
        };
        assert_eq!(
            lines(&project),
            ["shop/talks/t07.md: not named as the board names its files \
              (briefs/[parked/|done/]<number>-<slug>.md, chores/c<id>.md, backlog/b<id>.md, \
              talks/[done/]t<id>.md), so it is not synced"]
        );
    }
}
