//! What the TUI shows of a project, read from its files at each reload.

use std::collections::BTreeSet;

use crate::board::{BriefRow, TalkRow, arrange, arrange_talks, item_waits};
use crate::brief::Stamp;
use crate::id::{BriefId, ItemId, ListKind};
use crate::item::Row;
use crate::project::{BoardPath, BriefFile, Place, Project, ProjectName};
use crate::talk::TalkFile;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Data {
    pub project: ProjectName,
    /// The open talks in the order of `board ls talks`: asked first, the
    /// longest asked first (`board::arrange_talks`).
    pub talks: Vec<TalkItem>,
    /// In `talks/done/`, by id from the highest.
    pub filed_talks: Vec<TalkItem>,
    /// In the board's order: in flight first (SPEC.md, TUI).
    pub open: Vec<BriefItem>,
    /// In `briefs/parked/`, by number.
    pub parked: Vec<BriefItem>,
    pub filed: Vec<BriefItem>,
    pub chores: Vec<ListLine>,
    pub backlog: Vec<ListLine>,
}

/// A brief with what its row and its preview show.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BriefItem {
    pub row: BriefRow,
    /// Where the file is: what `e` opens.
    pub path: BoardPath,
    /// The `started:` stamp: in flight since, for a started or blocked
    /// brief. A resume keeps the first start (see `Transition::stamps`).
    pub started: Option<Stamp>,
    /// The whole file, as the preview shows it.
    pub text: Vec<u8>,
}

/// A talk with what its row and its preview show.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TalkItem {
    pub row: TalkRow,
    /// Where the file is: what `e` opens.
    pub path: BoardPath,
    /// The whole file, as the preview shows it.
    pub text: Vec<u8>,
}

impl TalkItem {
    fn of(project: &Project, file: &TalkFile) -> TalkItem {
        TalkItem {
            row: TalkRow::of(file),
            path: file.path(project.name()),
            text: file.talk.to_bytes(),
        }
    }
}

/// A row `ls` shows of a kind (`board::ListRow`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListLine {
    pub entry: ListEntry,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ListEntry {
    /// A chores' group, as its name.
    Group(Vec<u8>),
    /// An item: its id (its file's name), its line as `ls` prints it, and
    /// its file as stored, which `show` prints, the preview shows and `yy`
    /// yanks, as for a brief.
    Item {
        id: u32,
        text: Vec<u8>,
        file: Vec<u8>,
        /// What it still waits on: its row ends with `  after <id>`.
        waits: Option<ItemId>,
    },
}

impl BriefItem {
    /// Its row, and where its file is.
    fn row_place(&mut self) -> (&mut BriefRow, Place) {
        let place = match self.path {
            BoardPath::Brief { place, .. } => place,
            BoardPath::Item { .. } | BoardPath::Talk { .. } | BoardPath::Roster => {
                unreachable!("a brief's path")
            }
        };
        (&mut self.row, place)
    }

    fn of(project: &Project, file: &BriefFile) -> BriefItem {
        BriefItem {
            row: BriefRow::of(project, file),
            path: file.path(project.name()),
            started: file
                .brief
                .get("started")
                .and_then(|value| str::from_utf8(value).ok())
                .and_then(|value| value.parse().ok()),
            text: file.brief.to_bytes(),
        }
    }
}

impl Data {
    /// The files as read; no brief is `unpushed` until [`Data::label`]
    /// is given the set, which comes from git and not from the files.
    pub fn of(project: &Project) -> Data {
        let name = project.name();
        let briefs = project
            .briefs()
            .iter()
            .map(|file| BriefItem::of(project, file));
        let arranged = arrange(briefs, &BTreeSet::new(), BriefItem::row_place);
        let talks = project
            .talks()
            .iter()
            .map(|file| TalkItem::of(project, file));
        let (talks, filed_talks) = arrange_talks(talks, |talk| &talk.row);
        Data {
            project: name.clone(),
            talks,
            filed_talks,
            open: arranged.open,
            parked: arranged.parked,
            filed: arranged.filed,
            chores: list_lines(project, ListKind::Chores),
            backlog: list_lines(project, ListKind::Backlog),
        }
    }

    /// The briefs labelled anew by the set of briefs with unpushed commits,
    /// in the tabs and the order that gives: an unpushed brief is in the
    /// Briefs tab, the other filed ones in Filed.
    pub fn label(&mut self, unpushed: &BTreeSet<BriefId>) {
        let briefs = std::mem::take(&mut self.open)
            .into_iter()
            .chain(std::mem::take(&mut self.parked))
            .chain(std::mem::take(&mut self.filed));
        let arranged = arrange(briefs, unpushed, BriefItem::row_place);
        (self.open, self.parked, self.filed) = (arranged.open, arranged.parked, arranged.filed);
    }

    /// The board before its first load.
    pub fn empty(project: ProjectName) -> Data {
        Data::of(&Project::empty(project))
    }

    pub fn list(&self, kind: ListKind) -> &[ListLine] {
        match kind {
            ListKind::Chores => &self.chores,
            ListKind::Backlog => &self.backlog,
        }
    }
}

/// The rows `ls` shows of a kind (`board::list_rows`).
fn list_lines(project: &Project, kind: ListKind) -> Vec<ListLine> {
    let items = project.list(kind);
    items
        .rows()
        .into_iter()
        .map(|row| ListLine {
            entry: match row {
                Row::Group(name) => ListEntry::Group(name.to_vec()),
                Row::Item(listed) => ListEntry::Item {
                    id: listed.number,
                    text: listed.item.line(items.kind(), listed.number),
                    file: listed.item.to_bytes(),
                    waits: item_waits(project, kind, listed.number),
                },
            },
        })
        .collect()
}

/// The data of the state's and the view's tests, without files.
#[cfg(test)]
impl TalkItem {
    /// At its path in `project`, in `talks/done/` when its status says
    /// filed.
    pub fn sample(project: &ProjectName, row: TalkRow, text: Vec<u8>) -> TalkItem {
        TalkItem {
            path: BoardPath::Talk {
                project: project.clone(),
                id: row.id,
                place: match row.status {
                    Some(crate::talk::TalkStatus::Filed) => crate::talk::TalkPlace::Done,
                    _ => crate::talk::TalkPlace::Open,
                },
            },
            row,
            text,
        }
    }
}

#[cfg(test)]
impl BriefItem {
    /// At its path in `project`, from its number and slug; filed when its
    /// status says so.
    pub fn sample(
        project: &ProjectName,
        row: BriefRow,
        started: Option<Stamp>,
        text: Vec<u8>,
    ) -> BriefItem {
        let name = crate::project::BriefName::parse(&format!("{}-{}.md", row.number, row.slug))
            .expect("a brief's file name");
        BriefItem {
            path: BoardPath::Brief {
                project: project.clone(),
                name,
                place: match row.status {
                    Some(crate::brief::Status::Filed) => Place::Done,
                    Some(crate::brief::Status::Parked) => Place::Parked,
                    _ => Place::Open,
                },
            },
            row,
            started,
            text,
        }
    }
}

#[cfg(test)]
impl ListLine {
    /// The rows as given, an item's id read off its first word (`c12`),
    /// its file a stand-in of its line: what a load gives of files that
    /// list so.
    pub fn numbered(kind: ListKind, rows: Vec<crate::board::ListRow>) -> Vec<ListLine> {
        use crate::board::ListRow;
        rows.into_iter()
            .map(|row| ListLine {
                entry: match row {
                    ListRow::Group(name) => ListEntry::Group(name),
                    ListRow::Item(text) => {
                        let word = text.split(|b| *b == b' ').next().unwrap_or(&text);
                        let id = kind.parse_id(word).expect("a test row starts with its id");
                        let file = [text.as_slice(), b"\n"].concat();
                        ListEntry::Item {
                            id,
                            text,
                            file,
                            waits: None,
                        }
                    }
                },
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::board::{ListRow, Snapshot, TalkRow};
    use crate::item::Item;

    #[test]
    fn a_kind_s_rows_are_ls_s_with_the_files_as_stored() {
        let mut project = Project::empty(ProjectName::parse("shop").unwrap());
        for (number, text) in [
            (1, "id: c1\ngroup: home\n\n# one\n\nmore of c1\n"),
            (2, "id: c2\ngroup: away\ncheck: z\n\n# two\n"),
        ] {
            project
                .list_mut(ListKind::Chores)
                .insert(number, Item::parse(text.as_bytes()));
        }
        let data = Data::of(&project);
        let rows: Vec<ListRow> = data
            .chores
            .iter()
            .map(|line| match &line.entry {
                ListEntry::Group(name) => ListRow::Group(name.clone()),
                ListEntry::Item { text, .. } => ListRow::Item(text.clone()),
            })
            .collect();
        assert_eq!(rows, Snapshot::of(&project, &BTreeSet::new()).chores);
        let files: Vec<(u32, &[u8])> = data
            .chores
            .iter()
            .filter_map(|line| match &line.entry {
                ListEntry::Item { id, file, .. } => Some((*id, file.as_slice())),
                ListEntry::Group(_) => None,
            })
            .collect();
        assert_eq!(
            files,
            [
                (2, &b"id: c2\ngroup: away\ncheck: z\n\n# two\n"[..]),
                (1, &b"id: c1\ngroup: home\n\n# one\n\nmore of c1\n"[..]),
            ]
        );
    }

    /// The talks as `ls talks` lists them, each with its file as stored and
    /// its path: what the preview, `yy` and `e` take.
    #[test]
    fn the_talks_are_ls_s_with_their_files_and_paths() {
        use crate::project::BoardPath;
        let mut project = Project::empty(ProjectName::parse("shop").unwrap());
        for (path, text) in [
            ("talks/t1.md", "id: t1\nstatus: discussing\n\n# one\n"),
            (
                "talks/t2.md",
                "id: t2\nstatus: asked\nasked: 2026-12-01T10:00:00Z\n\n# two\n",
            ),
            ("talks/done/t3.md", "id: t3\nstatus: filed\n\n# three\n"),
        ] {
            let Some(BoardPath::Talk { id, place, .. }) = BoardPath::parse(&format!("shop/{path}"))
            else {
                panic!("{path} is no talk path");
            };
            project.talks.push(crate::talk::TalkFile {
                id,
                place,
                talk: crate::talk::Talk::parse(text.as_bytes()),
            });
        }
        let data = Data::of(&project);
        let snapshot = Snapshot::of(&project, &BTreeSet::new());
        let lines = |talks: &[TalkItem]| -> Vec<Vec<u8>> {
            talks.iter().map(|talk| talk.row.ls_line()).collect()
        };
        let want =
            |rows: &[TalkRow]| -> Vec<Vec<u8>> { rows.iter().map(TalkRow::ls_line).collect() };
        assert_eq!(lines(&data.talks), want(&snapshot.talks));
        assert_eq!(lines(&data.filed_talks), want(&snapshot.filed_talks));
        let files: Vec<(String, Vec<u8>)> = data
            .talks
            .iter()
            .chain(&data.filed_talks)
            .map(|talk| (talk.path.to_string(), talk.text.clone()))
            .collect();
        let stored: Vec<(String, Vec<u8>)> = ["t2", "t1", "t3"]
            .iter()
            .map(|id| {
                let file = project.find_talk(id.parse().unwrap()).unwrap();
                (file.path(project.name()).to_string(), file.talk.to_bytes())
            })
            .collect();
        assert_eq!(files, stored);
        assert_eq!(files[2].0, "shop/talks/done/t3.md");
    }
}
