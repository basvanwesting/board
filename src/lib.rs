//! board: a file-based board for a planner/worker pair of coding agents and
//! their user. See SPEC.md.

mod after;
pub mod board;
pub mod brief;
mod doc;
pub mod error;
mod git;
pub mod harness;
mod header;
pub mod id;
pub mod item;
pub mod lint;
pub mod list;
mod merge;
mod migrate;
mod ops;
pub mod project;
mod raw;
mod review;
pub mod roster;
pub mod run;
mod session;
mod sync;
pub mod talk;
pub mod tui;

pub use board::{
    Board, BriefRow, CommitCheck, Fetcher, ListRow, Next, Shown, Snapshot, TalkRow, UnknownShown,
};
pub use brief::{BadStatus, Brief, Stamp, Status, Transition, TransitionError};
pub use doc::{EmptyText, EntryText, Section, SplitsSection, Text};
pub use error::{Error, Exit};
pub use id::{BacklogId, BriefId, ChoreId, InvalidId, ItemId, ListId, ListKind, TalkFrom, TalkId};
pub use item::{Body, DEFAULT_GROUP, Item, Items, Listed, Row};
pub use lint::{Finding, Problem, lint};
pub use list::{Entry, FindError, IdsExhausted, Line};
pub use ops::{CheckChange, Commits, Filed, NewBacklog, NewChore, Planning, Queueing};
pub use project::{
    BoardPath, BriefFile, BriefName, Env, FileOf, InvalidSlug, Project, ProjectName, Slug,
};
pub use sync::{Counts, Fetched, Note};
