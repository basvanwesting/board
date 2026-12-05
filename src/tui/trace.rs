//! Random event traces through the TUI's state (SPEC.md, TUI, Tests).
//!
//! A trace is what the runtime can send: keys, resizes, the clock, file
//! changes, loads of files that change between them, a load that fails, a
//! write's note, and the answers of the worker and the editor, each to a
//! command that was given, in the order given, as the runtime answers only
//! those. A quit ends the TUI, and the trace starts it again. After every
//! step:
//!
//! - T1 every list's cursor is on an item the list shows, or on nothing when
//!   it shows none;
//! - T2 each panel's cursor row is drawn: at its offset or below, above the
//!   panel's bottom;
//! - T3 a cursor stays on its item while the item is shown, whatever came
//!   (a reload, a filter, a resize, a tab), unless a key moved it;
//!   one that moved lands where its key says;
//! - T4 every command comes from the event that gives it, Esc gives none,
//!   navigation none, `J`/`K` none (no key of the TUI's since items lost
//!   their order), and a file change is one load;
//! - T5 Esc does one thing (stops a filter being typed, or drops `a`'s
//!   line, or answers no, or closes help, or leaves the preview, or clears
//!   the focused panel's filter) and nothing else;
//! - T6 a fetch is asked for only with none out and a minute after the
//!   last, and always when one is due; the answer of a write that went
//!   out makes one due;
//! - T7 the preview shows the focused panel's item, and its scroll stays
//!   inside the text;
//! - T8 the state draws at its size without a panic;
//! - T9 `d`/`x` never run unconfirmed: a done or a drop is run only by `y`
//!   to a question, which only `d` (on a chore) or `x` (on a backlog item)
//!   asks, about the item under the cursor, by the id the CLI reads on
//!   its line;
//! - T10 the state knows the writes out, in order; quit waits for them
//!   (a second quit does not), and comes when the last one has answered;
//! - T11 the editor never opens while a write is out, and on the item `e`
//!   was pressed on; one waited for opens at the load after the last
//!   write, unless its item is gone, and any key but Esc calls it off
//!   (only `e` asks again);
//! - T12 a click lands where the screen drew what it hit: it focuses the
//!   pane drawn under it and selects the item drawn on its row; the wheel
//!   moves as `j`/`k`; either is an unrelated key first (it calls off an
//!   edit waited for, clears a pending `g` or `y`), and does
//!   nothing at all while the filter or `a`'s line is typed, a question
//!   is asked, help
//!   is open or a quit waits. A click on a tab's label in the Talks or the
//!   Briefs title (as drawn, a cut one by what is drawn of it; the filter
//!   text is none) shows that tab as the panel's key and `[`/`]` would, and
//!   leaves the other panel's tab; anywhere else on a panel it changes no
//!   tab. Where a click lands comes from the frame
//!   drawn before it (the panes' boxes found by their `[n]` titles and
//!   corners, the labels read off the title row), not from the state's own
//!   hit test;
//! - T13 `queue --first` is sent only by `F` on the queued brief under
//!   the cursor, alone; `F` on another brief sends nothing and says why,
//!   on a list item or a talk nothing at all;
//! - T14 with a talk under the focused panel's cursor no key or click
//!   writes that talk or any item, or asks: the writes are the sync (`r`)
//!   and the add (T19), and `e` opens the talk's file, `y` yanks its id,
//!   `Y` its `ls` line, `yy` its file;
//! - T15 a done or a drop is sent to stay on the clone, every other write
//!   to go out; the answer of one kept on the clone asks for the count,
//!   and makes no fetch due (T6);
//! - T16 the TUI sends a sync by itself only at a tick, when a `d` or `x`
//!   was confirmed since the last sync sent, [`SYNC_AFTER`] seconds or more
//!   after the last of them, with no write out and no question asked; and
//!   always then. A quit (`q`, ctrl-c, the end of the input) with such a
//!   sync owed sends it and waits for it (T10);
//! - T18 a chore whose done, or a backlog item whose drop, is out is in
//!   none of its panel's rows, filtered or not, nor counted, nor under the
//!   cursor, and no key or click writes, edits or yanks it; nothing else
//!   is hidden; a write's error brings it back, the error on the bottom
//!   line; no heading stands without an item under it;
//! - T19 an add is sent only by Enter in `a`'s prompt, alone, with the
//!   trimmed line, not empty, as a write that goes out; while the prompt
//!   is typed no other key sends anything or moves a cursor, the focus or
//!   opens a question; `a` opens it where a key acts as itself (the
//!   preview too), with the line of the last failed add, empty when none
//!   is kept; the failed adds' lines are kept, in order, until `a` takes
//!   them back; the line typed ends only by Esc, Enter or a quit, and a
//!   key typed into it clears no message;
//! - T17 what a sync the TUI sent by itself answered as its error, and
//!   its notes of what was left, are on the bottom line after every step,
//!   keys and clicks too, until the next sync's answer (behind `a`'s
//!   prompt while it is typed);
//! - T20 a paste sends no command, in any state; outside the prompt and the
//!   filter's typing it changes nothing (a question stays asked, no
//!   message is cleared); in either, the line is the line before plus the
//!   pasted text with each run of line breaks and control characters
//!   inside it one space and none at its start or end, and the typing goes
//!   on; no line typed ever holds a control character.

use std::cell::RefCell;
use std::collections::VecDeque;

use proptest::prelude::*;
use proptest::test_runner::{
    Config, FileFailurePersistence, RngAlgorithm, TestCaseError, TestError, TestRng, TestRunner,
};
use ratatui::Terminal;
use ratatui::backend::TestBackend;

use super::super::data::{BriefItem, Data, ListEntry, ListLine, TalkItem};
use super::super::layout::inner_height;
use super::super::view;
use super::*;
use crate::board::{BriefRow, ListRow, TalkRow};
use crate::project::ProjectName;

#[derive(Debug, Clone)]
struct Files {
    /// Id, status (0 discussing, 1 asked, 2 filed, 3 unknown), and how
    /// long ago it was asked, in minutes. An id given twice is one talk.
    talks: Vec<(u32, u8, u16)>,
    /// Number, status, lines of text past the header.
    open: Vec<(u32, Option<Status>, u8)>,
    /// Number, lines: briefs in `briefs/parked/`.
    parked: Vec<(u32, u8)>,
    filed: Vec<(u32, u8)>,
    /// Group, id, and a variant of the text: the same item edited (2: no
    /// check). An id given twice is one item, the first.
    chores: Vec<(u8, u32, u8)>,
    /// Group, id, and a variant of the text. An id given twice is one item.
    backlog: Vec<(u8, u32, u8)>,
}

#[derive(Debug, Clone)]
enum Step {
    Key(Key),
    /// A bracketed paste, with its text.
    Paste(String),
    Mouse(Mouse),
    Resize(u16, u16),
    /// The clock, this many seconds on.
    Tick(u64),
    FilesChanged,
    Load(Files),
    /// The files as the last load had them: what a write that changed
    /// another project's files, or nothing, gives.
    LoadSame,
    LoadFailed,
    /// The answer to `Command::Unpushed` that is out: these briefs have
    /// unpushed commits, which puts the filed ones among them in the
    /// Briefs tab; `None` when git could not tell. Skipped when none is
    /// out.
    Unpushed(Option<Vec<u32>>),
    /// The worker's answer to the fetch that is out; skipped when none is.
    Answer(Answer),
    /// The worker's answer to the oldest write out, a success or not;
    /// skipped when none is.
    Wrote(bool),
    /// The editor's answer to an edit that is out; skipped when none is.
    Edited(u8),
    Note,
    /// A note that says something is left: commits not pushed.
    Left,
    /// The worker's answer to a count that is out; skipped when none is.
    Counted(Option<(u8, u8)>),
    InputGone,
    /// A click on the top border of a panel, where its title and tabs are,
    /// at this column: on the row the layout puts it now, which moves with
    /// the panels' heights.
    TitleClick {
        panel: Panel,
        column: u16,
    },
    /// A click on a row inside a panel's box, this many rows below its top
    /// border: aimed as `TitleClick` is, as a random click seldom lands on
    /// another item than the one under the cursor.
    RowClick {
        panel: Panel,
        line: u16,
        column: u16,
    },
}

#[derive(Debug, Clone)]
enum Answer {
    Busy,
    Ran { ok: bool, counts: Option<(u8, u8)> },
}

fn status() -> impl Strategy<Value = Option<Status>> {
    prop::sample::select(vec![
        Some(Status::Draft),
        Some(Status::Queued),
        Some(Status::Started),
        Some(Status::Blocked),
        Some(Status::Reported),
        None,
    ])
}

/// Few numbers and ids, so that a reload keeps some items, drops some and
/// adds some, and a brief number on two files comes up.
fn files() -> impl Strategy<Value = Files> {
    (
        prop::collection::vec((1u32..10, status(), 0u8..60), 0..8),
        prop::collection::vec((1u32..10, 0u8..10), 0..3),
        prop::collection::vec((1u32..10, 0u8..10), 0..4),
        prop::collection::vec((0u8..3, 1u32..12, 0u8..3), 0..14),
        prop::collection::vec((0u8..3, 1u32..14, 0u8..2), 0..30),
        prop::collection::vec((1u32..10, 0u8..4, 0u16..600), 0..8),
    )
        .prop_map(|(open, parked, filed, chores, backlog, talks)| Files {
            talks,
            open,
            parked,
            filed,
            chores,
            backlog,
        })
}

fn key() -> impl Strategy<Value = Key> {
    use Key::{BackTab, Backspace, Char, Ctrl, Down, Enter, Esc, Tab, Up};
    prop::sample::select(vec![
        Char('j'),
        Char('j'),
        Char('j'),
        Char('k'),
        Char('k'),
        Char('g'),
        Char('g'),
        Char('G'),
        Ctrl('d'),
        Ctrl('u'),
        Char('1'),
        Char('1'),
        Char('2'),
        Char('2'),
        Char('3'),
        Char('3'),
        Char('4'),
        Char('4'),
        Char('h'),
        Char('l'),
        Tab,
        BackTab,
        Char('['),
        Char(']'),
        Char('0'),
        Enter,
        Enter,
        Esc,
        Esc,
        Esc,
        Char('/'),
        Char('?'),
        Char('q'),
        Backspace,
        Up,
        Down,
        // Filter text: matches many rows, some, or none.
        Char('c'),
        Char('s'),
        Char('z'),
        // The actions.
        Char('d'),
        Char('x'),
        Char('y'),
        Char('y'),
        Char('n'),
        Char('J'),
        Char('J'),
        Char('K'),
        Char('K'),
        Char('e'),
        Char('r'),
        Char('Y'),
        Char('F'),
        Char('F'),
        Char('Q'),
        Char('Q'),
        Char('a'),
        Char(' '),
        Ctrl('c'),
    ])
}

/// `a`, a line, and Enter or Esc, at times from the preview, at times
/// twice before any answer, at times with the answers after: random keys
/// seldom type a line and send it, and an add failed and reopened needs
/// all of that in order.
fn added() -> impl Strategy<Value = Vec<Step>> {
    use Key::{Backspace, Char, Enter, Esc};
    let line = prop::collection::vec(
        prop::sample::select(vec![
            Char('w'),
            Char('q'),
            Char('d'),
            Char('y'),
            Char('?'),
            Char(' '),
            Backspace,
        ]),
        0..5,
    );
    (
        any::<bool>(),
        prop::collection::vec(
            (line, prop::sample::select(vec![Enter, Enter, Enter, Esc])),
            1..3,
        ),
        prop::collection::vec(any::<bool>(), 0..3),
        any::<bool>(),
    )
        .prop_map(|(preview, lines, answers, again)| {
            let mut steps = Vec::new();
            if preview {
                steps.extend([Step::Key(Char('3')), Step::Key(Key::Enter)]);
            }
            for (keys, end) in lines {
                steps.push(Step::Key(Char('a')));
                steps.extend(keys.into_iter().map(Step::Key));
                steps.push(Step::Key(end));
            }
            steps.extend(answers.into_iter().map(Step::Wrote));
            if again {
                steps.push(Step::Key(Char('a')));
            }
            steps
        })
}

fn answer() -> impl Strategy<Value = Answer> {
    prop_oneof![
        1 => Just(Answer::Busy),
        3 => (any::<bool>(), prop::option::weighted(0.8, (0u8..4, 0u8..4)))
            .prop_map(|(ok, counts)| Answer::Ran { ok, counts }),
    ]
}

fn step() -> impl Strategy<Value = Step> {
    prop_oneof![
        60 => key().prop_map(Step::Key),
        8 => files().prop_map(Step::Load),
        3 => Just(Step::LoadSame),
        10 => (0u64..90).prop_map(Step::Tick),
        4 => Just(Step::FilesChanged),
        8 => answer().prop_map(Step::Answer),
        8 => any::<bool>().prop_map(Step::Wrote),
        3 => (0u8..3).prop_map(Step::Edited),
        2 => Just(Step::Note),
        2 => Just(Step::Left),
        4 => prop::option::weighted(0.8, (0u8..4, 0u8..4)).prop_map(Step::Counted),
        3 => (60u16..=200, 10u16..=50).prop_map(|(w, h)| Step::Resize(w, h)),
        1 => (0u16..60, 0u16..10).prop_map(|(w, h)| Step::Resize(w, h)),
        2 => Just(Step::LoadFailed),
        4 => prop::option::weighted(0.9, prop::collection::vec(1u32..10, 0..4)).prop_map(Step::Unpushed),
        1 => Just(Step::InputGone),
        3 => paste_text().prop_map(Step::Paste),
        // Anywhere, off the screen too: the sizes go up to 200 x 50.
        6 => prop_oneof![
            4 => (0u16..220, 0u16..56).prop_map(|(column, row)| Mouse::Click { column, row }),
            // The Talks title's row, where its tabs are: a random click
            // over the screen rarely meets a label (`TitleClick` aims at
            // the Briefs title, which has no fixed row).
            2 => (0u16..120).prop_map(|column| Mouse::Click { column, row: 0 }),
            1 => Just(Mouse::WheelUp),
            1 => Just(Mouse::WheelDown),
        ]
        .prop_map(Step::Mouse),
        2 => (0usize..4, 1u16..6, 1u16..40).prop_map(|(panel, line, column)| Step::RowClick {
            panel: Panel::ALL[panel],
            line,
            column,
        }),
        2 => (any::<bool>(), 0u16..60).prop_map(|(briefs, column)| Step::TitleClick {
            panel: if briefs { Panel::Briefs } else { Panel::Talks },
            column,
        }),
    ]
}

/// A filter typed whole and kept: `/`, a short text, Enter, and at times
/// the preview opened over it and left by Esc. Typed key by key from
/// [`key`], a filter takes in every navigation key that follows `/` and
/// hardly ever still matches, so what comes after a kept filter would not
/// come up.
fn filter_typed() -> impl Strategy<Value = Vec<Step>> {
    (
        prop::sample::select(vec!["1", "2", "3", "v0", "v1", "s", "e", "b", "c", "zz"]),
        any::<bool>(),
    )
        .prop_map(|(text, preview)| {
            let mut steps = vec![Step::Key(Key::Char('/'))];
            steps.extend(text.chars().map(|c| Step::Key(Key::Char(c))));
            steps.push(Step::Key(Key::Enter));
            if preview {
                steps.extend([Step::Key(Key::Enter), Step::Key(Key::Esc)]);
            }
            steps
        })
}

/// `d` or `x` in its panel, on some item, and an answer: random keys
/// rarely ask in the right panel and then answer.
fn asked() -> impl Strategy<Value = Vec<Step>> {
    use Key::{Char, Esc};
    (
        prop::sample::select(vec![
            ('3', 'd'),
            ('4', 'x'),
            ('3', 'x'),
            ('2', 'd'),
            ('1', 'd'),
            ('1', 'x'),
        ]),
        0usize..4,
        prop::sample::select(vec![
            Char('y'),
            Char('y'),
            Char('n'),
            Esc,
            Char('j'),
            Char('d'),
        ]),
    )
        .prop_map(|((panel, ask), down, answer)| {
            let mut steps = vec![Step::Key(Char(panel))];
            steps.extend((0..down).map(|_| Step::Key(Char('j'))));
            steps.extend([Step::Key(Char(ask)), Step::Key(answer)]);
            steps
        })
}

/// Chores checked off in a row, each answered, with ticks between that
/// may or may not reach the quiet, and at times a failed answer to what
/// is out after: random steps seldom confirm, answer and then stay quiet
/// for [`SYNC_AFTER`] seconds. At times the quiet after, with a note of
/// what the sync it sends left, its answer and a key: a note seldom comes
/// while that sync is out.
fn burst() -> impl Strategy<Value = Vec<Step>> {
    use Key::Char;
    (
        prop::sample::select(vec!['3', '4']),
        prop::collection::vec((0usize..3, 0u64..14, any::<bool>()), 1..4),
        any::<bool>(),
        prop::option::of(any::<bool>()),
    )
        .prop_map(|(panel, checks, fail, left)| {
            let ask = if panel == '3' { 'd' } else { 'x' };
            let mut steps = vec![Step::Key(Char(panel))];
            for (down, wait, answered) in checks {
                steps.extend((0..down).map(|_| Step::Key(Char('j'))));
                steps.extend([Step::Key(Char(ask)), Step::Key(Char('y'))]);
                if answered {
                    steps.push(Step::Wrote(true));
                }
                steps.push(Step::Tick(wait));
            }
            steps.push(Step::Wrote(!fail));
            steps.push(Step::Key(Char('j')));
            if let Some(ok) = left {
                steps.extend([
                    Step::Tick(SYNC_AFTER),
                    Step::Left,
                    Step::Wrote(ok),
                    Step::Key(Char('j')),
                ]);
            }
            steps
        })
}

/// `Q` on the Parked tab, on some brief, and an answer: random keys seldom
/// reach that tab and then ask there.
fn released() -> impl Strategy<Value = Vec<Step>> {
    use Key::{Char, Esc};
    (
        0usize..3,
        prop::sample::select(vec![Char('y'), Char('y'), Char('n'), Esc, Char('Q')]),
    )
        .prop_map(|(down, answer)| {
            // From any tab: `[` twice reaches Briefs, `]` then Parked.
            let mut steps: Vec<Step> = ['2', '[', '[', ']'].map(|c| Step::Key(Char(c))).into();
            steps.extend((0..down).map(|_| Step::Key(Char('j'))));
            steps.extend([Step::Key(Char('Q')), Step::Key(answer)]);
            steps
        })
}

/// `F` on some brief of the Briefs tab: random keys seldom land it on a
/// queued one.
fn put_first() -> impl Strategy<Value = Vec<Step>> {
    use Key::Char;
    (0usize..5).prop_map(|down| {
        let mut steps: Vec<Step> = ['2', '[', '['].map(|c| Step::Key(Char(c))).into();
        steps.extend((0..down).map(|_| Step::Key(Char('j'))));
        steps.push(Step::Key(Char('F')));
        steps
    })
}

/// A click on the Briefs or the Talks title of a narrow screen, where its
/// last labels are cut, from the first tab: random clicks seldom meet a
/// cut label.
fn cut_tab_click() -> impl Strategy<Value = Vec<Step>> {
    (60u16..80, 20u16..40, 0u16..40, any::<bool>()).prop_map(|(width, height, column, briefs)| {
        let panel = if briefs { Panel::Briefs } else { Panel::Talks };
        let key = panel.key().chars().next().expect("a key");
        vec![
            Step::Resize(width, height),
            Step::Key(Key::Char(key)),
            Step::Key(Key::Char('[')),
            Step::Key(Key::Char('[')),
            Step::TitleClick { panel, column },
        ]
    })
}

/// The Talks pane, its Filed tab and back, at times with the keys that
/// write elsewhere (`d`, `x`, `F`, `Q`, an answer) and the ones that act on
/// a talk (`e`, `y`, `Y`, `yy`): random keys seldom focus Talks and then
/// press one with a talk under the cursor.
/// The Briefs pane's Filed tab, and down it: random keys seldom focus
/// Briefs and then step two tabs on.
fn filed_briefs() -> impl Strategy<Value = Vec<Step>> {
    use Key::Char;
    (0usize..3, any::<bool>()).prop_map(|(down, yank)| {
        let mut steps: Vec<Step> = ['2', ']', ']'].map(|c| Step::Key(Char(c))).into();
        steps.extend((0..down).map(|_| Step::Key(Char('j'))));
        if yank {
            steps.push(Step::Key(Char('y')));
        }
        steps
    })
}

fn talked() -> impl Strategy<Value = Vec<Step>> {
    use Key::Char;
    (
        any::<bool>(),
        0usize..3,
        prop::collection::vec(
            prop::sample::select(vec![
                vec![Char('d'), Char('y')],
                vec![Char('x'), Char('y')],
                vec![Char('F')],
                vec![Char('Q'), Char('y')],
                vec![Char('e')],
                vec![Char('y'), Char('y')],
                vec![Char('Y')],
                vec![Char('y')],
                vec![Char('r')],
            ]),
            1..3,
        ),
    )
        .prop_map(|(filed, down, presses)| {
            let mut steps = vec![Step::Key(Char('1')), Step::Key(Char('['))];
            if filed {
                steps.push(Step::Key(Char(']')));
            }
            steps.extend((0..down).map(|_| Step::Key(Char('j'))));
            steps.extend(presses.into_iter().flatten().map(Step::Key));
            steps
        })
}

/// `e` while a write is out: the editor waits for its answer and the load
/// after it, which may give the item an id. Random steps rarely bring the
/// three in that order.
fn edit_waits() -> impl Strategy<Value = Vec<Step>> {
    (
        prop::sample::select(vec!['1', '2', '3', '4']),
        0usize..4,
        any::<bool>(),
        Just(Step::LoadSame),
        0u8..3,
    )
        .prop_map(|(panel, down, ok, load, how)| {
            let mut steps = vec![Step::Key(Key::Char(panel))];
            steps.extend((0..down).map(|_| Step::Key(Key::Char('j'))));
            steps.extend([
                Step::Key(Key::Char('r')),
                Step::Key(Key::Char('e')),
                Step::Wrote(ok),
                load,
                Step::Edited(how),
            ]);
            steps
        })
}

/// Into the preview, scrolled, at times help over it, and out by Esc: with
/// the action keys among them, random keys seldom stay in the preview.
fn previewed() -> impl Strategy<Value = Vec<Step>> {
    use Key::{Char, Ctrl, Enter, Esc};
    (
        prop::sample::select(vec!['1', '2', '3', '4']),
        prop::collection::vec(
            prop::sample::select(vec![Char('j'), Ctrl('d'), Char('G'), Char('k')]),
            0..4,
        ),
        any::<bool>(),
    )
        .prop_map(|(panel, scrolls, help)| {
            let mut steps = vec![Step::Key(Char(panel)), Step::Key(Enter)];
            steps.extend(scrolls.into_iter().map(Step::Key));
            if help {
                steps.extend([Step::Key(Char('?')), Step::Key(Esc)]);
            }
            steps.push(Step::Key(Esc));
            steps
        })
}

/// `yy` on some item of a panel: a `y` from [`key`] is seldom followed by
/// another with nothing between.
fn yanked_whole() -> impl Strategy<Value = Vec<Step>> {
    use Key::Char;
    (prop::sample::select(vec!['1', '2', '3', '4']), 0usize..4).prop_map(|(panel, down)| {
        let mut steps = vec![Step::Key(Char(panel))];
        steps.extend((0..down).map(|_| Step::Key(Char('j'))));
        steps.extend([Step::Key(Char('y')), Step::Key(Char('y'))]);
        steps
    })
}

/// A paste's text: line breaks as a terminal sends them (`\r`) and as a
/// file has them, a tab and an ESC, at its start, inside and at its end,
/// and the keys that act on the lists.
fn paste_text() -> impl Strategy<Value = String> {
    prop::collection::vec(
        prop::sample::select(vec![
            "\r", "\r", "\n", "\r\n", "\t", "\x1b", "\r\r", "d", "y", "x", "q", "a", "r", "F", "Q",
            "e", "foo", " ", "é",
        ]),
        0..8,
    )
    .prop_map(|pieces| pieces.concat())
}

/// A paste where it matters: into `a`'s prompt or the filter while typed,
/// on the Chores list with a chore under the cursor, or while `d` asks,
/// then a key that ends or answers: random steps seldom paste there.
fn pasted() -> impl Strategy<Value = Vec<Step>> {
    use Key::{Char, Enter, Esc};
    (
        0u8..4,
        0usize..3,
        paste_text(),
        prop::sample::select(vec![Enter, Esc, Char('y'), Char('j')]),
    )
        .prop_map(|(place, down, text, after)| {
            let mut steps = match place {
                0 => vec![Step::Key(Char('a')), Step::Key(Char('w'))],
                1 => vec![Step::Key(Char('/'))],
                _ => vec![Step::Key(Char('3'))],
            };
            steps.extend((0..down).map(|_| Step::Key(Char('j'))));
            if place == 3 {
                steps.push(Step::Key(Char('d')));
            }
            steps.extend([Step::Paste(text), Step::Key(after)]);
            steps
        })
}

fn trace() -> impl Strategy<Value = (Files, Vec<Step>)> {
    let steps = prop_oneof![
        30 => step().prop_map(|step| vec![step]),
        1 => filter_typed(),
        3 => asked(),
        1 => released(),
        1 => put_first(),
        1 => cut_tab_click(),
        1 => edit_waits(),
        1 => previewed(),
        1 => yanked_whole(),
        2 => talked(),
        1 => filed_briefs(),
        2 => burst(),
        3 => added(),
        2 => pasted(),
    ];
    (
        files(),
        prop::collection::vec(steps, 1..120).prop_map(|steps| steps.concat()),
    )
}

fn shop() -> ProjectName {
    ProjectName::parse("shop").unwrap()
}

fn stamp(seconds: u64) -> Stamp {
    Stamp::from_unix(seconds).unwrap()
}

/// The data a load of these files gives.
fn data(files: &Files) -> Data {
    let brief = |number: u32, status: Option<Status>, lines: u8| {
        let row = BriefRow {
            number: BriefId::new(number),
            status,
            slug: format!("s{number}"),
            unpushed: false,
            queue: Default::default(),
            // Some briefs wait, for rows with the dim `  after <id>`.
            waits: number.is_multiple_of(3).then(|| "c1".parse().unwrap()),
            // Some are light, alone and with a wait, for rows with `  (light)`.
            light: number.is_multiple_of(2),
        };
        let mut text = format!(
            "id: {number}\nstatus: {}\n\n# Brief {number}\n## Task\n",
            row.status_word()
        );
        for line in 0..lines {
            text.push_str(&format!(
                "line {line} of a brief that runs on long enough to wrap in a narrow preview\n"
            ));
        }
        BriefItem::sample(
            &shop(),
            row,
            matches!(status, Some(Status::Started | Status::Blocked)).then(|| stamp(900_000)),
            text.into_bytes(),
        )
    };
    let talks = unique(&files.talks, |(id, _, _)| *id)
        .into_iter()
        .map(|(id, status, ago)| {
            let status = match status {
                0 => Some(TalkStatus::Discussing),
                1 => Some(TalkStatus::Asked),
                2 => Some(TalkStatus::Filed),
                _ => None,
            };
            let row = TalkRow {
                id: TalkId::new(id).expect("an id past 0"),
                status,
                title: format!("talk {id} ü").into_bytes(),
                asked: (status == Some(TalkStatus::Asked))
                    .then(|| stamp(1_000_000 - u64::from(ago) * 60)),
                from: None,
            };
            let text = format!(
                "id: t{id}\nstatus: {}\n\n# talk {id} ü\n\n## Talk\n\n### x owner\n\nwords\n",
                row.status_word()
            );
            TalkItem::sample(&shop(), row, text.into_bytes())
        });
    let (talks, filed_talks) = crate::board::arrange_talks(talks, |talk| &talk.row);
    Data {
        project: shop(),
        talks,
        filed_talks,
        open: files
            .open
            .iter()
            .map(|(number, status, lines)| brief(*number, *status, *lines))
            .collect(),
        parked: files
            .parked
            .iter()
            .map(|(number, lines)| brief(*number, Some(Status::Parked), *lines))
            .collect(),
        filed: files
            .filed
            .iter()
            .map(|(number, lines)| brief(*number, Some(Status::Filed), *lines))
            .collect(),
        chores: waiting(ListLine::numbered(
            ListKind::Chores,
            chore_rows(&files.chores),
        )),
        backlog: waiting(ListLine::numbered(
            ListKind::Backlog,
            backlog_rows(&files.backlog),
        )),
    }
}

/// Some items waiting, so the rows that end with `  after <id>` (a text
/// longer than its line, drawn dim) go through every invariant: those of a
/// variant 1 (chores) or an even id (backlog), on c1.
fn waiting(mut lines: Vec<ListLine>) -> Vec<ListLine> {
    for line in &mut lines {
        if let ListEntry::Item {
            id, text, waits, ..
        } = &mut line.entry
            && (text.ends_with(b"v1. Check: it is done")
                || (text.starts_with(b"b") && *id % 2 == 0))
        {
            *waits = Some("c1".parse().unwrap());
        }
    }
    lines
}

/// The items whose id has not come before: one file per id.
fn unique<T: Copy>(items: &[T], id: impl Fn(&T) -> u32) -> Vec<T> {
    let mut seen = Vec::new();
    items
        .iter()
        .filter(|item| {
            let first = !seen.contains(&id(item));
            seen.push(id(item));
            first
        })
        .copied()
        .collect()
}

/// A kind's items as `ls` lists them: a group by name, its items by id, a
/// group only while an item names it.
fn grouped_rows(items: &[(u8, u32, u8)], line: impl Fn(u32, u8) -> String) -> Vec<ListRow> {
    let mut items = unique(items, |(_, id, _)| *id);
    items.sort_by_key(|(group, id, _)| (*group, *id));
    let mut rows = Vec::new();
    let mut last = None;
    for (group, id, variant) in items {
        if last != Some(group) {
            rows.push(ListRow::Group(format!("group {group}").into_bytes()));
            last = Some(group);
        }
        rows.push(ListRow::Item(line(id, variant).into_bytes()));
    }
    rows
}

fn chore_rows(chores: &[(u8, u32, u8)]) -> Vec<ListRow> {
    grouped_rows(chores, |id, variant| match variant {
        2 => format!("c{id} chore v2"),
        _ => format!("c{id} chore v{variant}. Check: it is done"),
    })
}

fn backlog_rows(backlog: &[(u8, u32, u8)]) -> Vec<ListRow> {
    grouped_rows(backlog, |id, variant| {
        format!("b{id} backlog item ü v{variant}")
    })
}

fn fetched(answer: &Answer) -> Fetched {
    match answer {
        Answer::Busy => Fetched::Busy,
        Answer::Ran { ok, counts } => Fetched::Ran {
            fetched: if *ok {
                Ok(())
            } else {
                Err("could not resolve host".to_owned())
            },
            counts: counts.map(|(unpushed, behind)| Counts {
                unpushed: usize::from(unpushed),
                behind: usize::from(behind),
            }),
        },
    }
}

/// Counts of what the traces went through, for the depth check.
#[derive(Debug, Default, Clone, Copy)]
struct Depth {
    steps: u32,
    /// A reload kept a cursor on its item, at another place in the list.
    kept_on_moved_item: u32,
    /// A reload took a cursor's item away, and the cursor went to another.
    item_gone: u32,
    /// A new set of unpushed briefs moved a brief between the tabs.
    relabelled: u32,
    /// A cursor on the second row of one ident.
    on_duplicate: u32,
    esc_typing: u32,
    esc_question: u32,
    esc_help: u32,
    esc_preview: u32,
    /// Esc left the preview over a filtered panel: the filter stays.
    esc_preview_filtered: u32,
    /// Esc closed help over the preview: the preview stays.
    esc_help_over_preview: u32,
    esc_filter: u32,
    esc_nothing: u32,
    /// A filter hid rows of a list with a cursor.
    filtered: u32,
    fetches: u32,
    busy: u32,
    fetch_failed: u32,
    preview_scrolled: u32,
    panel_scrolled: u32,
    filed_tab: u32,
    quits: u32,
    asked: u32,
    confirmed: u32,
    /// A question answered no by a key that is not Esc.
    declined: u32,
    edits: u32,
    /// An edit that waited for the writes out.
    edits_waited: u32,
    /// A key but Esc or `e` called off an edit waited for.
    edit_called_off: u32,
    yanks: u32,
    /// `yy`: the whole item yanked.
    whole_yanks: u32,
    syncs: u32,
    wrote_ok: u32,
    wrote_failed: u32,
    /// A quit that waited for writes, and the quit that came after them.
    quit_waited: u32,
    quit_after_writes: u32,
    quit_forced: u32,
    /// A click that moved the focus to another pane.
    click_focused: u32,
    /// A click that put a cursor on another item.
    click_selected: u32,
    /// A click into the preview.
    click_previewed: u32,
    /// A click on a Briefs tab's label, drawn whole, that showed another tab.
    tab_clicked: u32,
    /// The same on a label cut by the panel's width.
    tab_clicked_cut: u32,
    /// A click or the wheel while a key is waited for: nothing.
    mouse_waited: u32,
    wheeled: u32,
    /// `J` or `K` on a list item, which does nothing.
    upper_jk: u32,
    /// `F` on a queued brief: one `queue --first`.
    firsts: u32,
    /// `F` on a brief that is not queued: a note, nothing sent.
    first_refused: u32,
    /// A parked brief released by `y` to the question `Q` asked.
    released: u32,
    /// A state focused on the Talks tab with a talk under the cursor, and
    /// on its Filed tab with one.
    on_talk: u32,
    on_filed_talk: u32,
    /// A click on a label of the Talks title that showed another tab.
    talk_tab_clicked: u32,
    /// A key or click with a talk under the cursor of the focused panel:
    /// none of them writes.
    on_talk_no_write: u32,
    /// `e` on a talk, its file opened; `y`, `Y`, `yy` on one.
    talk_edits: u32,
    talk_yanks: u32,
    /// `d`, `x`, `F` or `Q` pressed with a talk under the cursor: what T14
    /// is about, apart from the keys that read.
    write_key_on_talk: u32,
    /// An edit waited for on a talk, opened on its file once filed.
    talk_followed: u32,
    /// A sync the TUI sent by itself, after the quiet.
    self_syncs: u32,
    /// One sent by a quit, for a sync owed.
    quit_synced: u32,
    /// A tick past the quiet with a sync owed, held back by a write out
    /// or a question asked.
    self_sync_held: u32,
    /// The error of a sync sent by itself, still shown after a key.
    kept_through_key: u32,
    /// The count asked after a write kept on the clone.
    counts_asked: u32,
    /// A note of what a sync sent by itself left, still shown after a key.
    kept_note_through_key: u32,
    /// A step with an item hidden while another job held the worker: a
    /// fetch, or a write ahead of its own.
    hidden_while_busy: u32,
    /// An error answer that brought a hidden row back.
    unhidden_by_error: u32,
    /// Adds sent by Enter in `a`'s prompt.
    adds: u32,
    /// `a` opened the prompt with the line of an add that failed.
    add_reopened: u32,
    /// An add answered ok, and one answered with an error, while another
    /// add was out.
    add_ok_beside_add: u32,
    add_failed_beside_add: u32,
    /// An add answered with an error while the prompt was typed.
    add_failed_while_typing: u32,
    esc_prompt: u32,
    /// Pastes while `a`'s prompt is typed, while the filter is typed, on
    /// the lists with a chore under the cursor, and while a question is
    /// asked.
    paste_prompt: u32,
    paste_filter: u32,
    paste_on_chore: u32,
    paste_question: u32,
}

impl Depth {
    fn add(&mut self, other: Depth) {
        macro_rules! sum {
            ($($field:ident),*) => { $(self.$field += other.$field;)* };
        }
        sum!(
            steps,
            kept_on_moved_item,
            item_gone,
            relabelled,
            on_duplicate,
            esc_typing,
            esc_question,
            esc_help,
            esc_preview,
            esc_preview_filtered,
            esc_help_over_preview,
            esc_filter,
            esc_nothing,
            filtered,
            fetches,
            busy,
            fetch_failed,
            preview_scrolled,
            panel_scrolled,
            filed_tab,
            quits,
            asked,
            confirmed,
            declined,
            edits,
            edits_waited,
            edit_called_off,
            yanks,
            whole_yanks,
            syncs,
            wrote_ok,
            wrote_failed,
            quit_waited,
            quit_after_writes,
            quit_forced,
            click_focused,
            click_selected,
            click_previewed,
            tab_clicked,
            tab_clicked_cut,
            mouse_waited,
            wheeled,
            upper_jk,
            firsts,
            first_refused,
            released,
            on_talk,
            on_filed_talk,
            talk_tab_clicked,
            on_talk_no_write,
            talk_edits,
            talk_yanks,
            write_key_on_talk,
            talk_followed,
            self_syncs,
            quit_synced,
            self_sync_held,
            kept_through_key,
            counts_asked,
            kept_note_through_key,
            hidden_while_busy,
            unhidden_by_error,
            adds,
            add_reopened,
            add_ok_beside_add,
            add_failed_beside_add,
            add_failed_while_typing,
            esc_prompt,
            paste_prompt,
            paste_filter,
            paste_on_chore,
            paste_question
        );
    }
}

/// The oracle's own account of what is out, apart from the state's.
struct Oracle {
    /// A fetch was asked for and has not answered.
    fetch_out: bool,
    /// When the last fetch was asked for; `None` after a write's answer.
    fetch_last: Option<u64>,
    /// The writes sent and not answered, in the order sent.
    writes: VecDeque<Action>,
    /// Edits asked for and not answered.
    edits: usize,
    /// The item the last key, a `y`, yanked the id of.
    y_armed: Option<ItemKey>,
    /// Which briefs are unpushed was asked and has not answered.
    unpushed_out: bool,
    /// When it was last asked.
    unpushed_last: u64,
    /// When the last `d` or `x` was confirmed, while no sync was sent
    /// after it.
    owed: Option<u64>,
    /// A sync sent by the TUI itself has not answered.
    self_sync_out: bool,
    /// What a sync sent by itself said that stays: its error and its notes
    /// of what was left, from its answer until the next sync's.
    kept: Vec<String>,
    /// Its notes of what was left, while it is out.
    kept_out: Vec<String>,
    /// Notes of what was left so far, so each has its own text.
    lefts: u32,
    /// Counts asked for and not answered.
    counts_out: usize,
    /// The lines of adds answered with an error and not yet reopened, in
    /// the order answered.
    failed_adds: Vec<String>,
    /// The line in `a`'s prompt, as the keys typed it.
    prompt: Option<String>,
}

impl Oracle {
    /// A TUI just started: its first fetch is out.
    fn new(now: u64) -> Oracle {
        Oracle {
            fetch_out: true,
            fetch_last: Some(now),
            writes: VecDeque::new(),
            edits: 0,
            y_armed: None,
            unpushed_out: true,
            unpushed_last: now,
            owed: None,
            self_sync_out: false,
            kept: Vec::new(),
            kept_out: Vec::new(),
            lefts: 0,
            counts_out: 0,
            failed_adds: Vec::new(),
            prompt: None,
        }
    }
}

/// A TUI started at `now` on these files.
fn start(files: &Files, now: u64) -> Result<(State, Oracle), TestCaseError> {
    let (state, commands) = State::new(Data::empty(shop()), 160, 40, stamp(now));
    prop_assert_eq!(
        commands,
        vec![Command::Load, Command::Unpushed, Command::Fetch]
    );
    let (state, commands) = state.step(Event::Loaded(Box::new(data(files))));
    prop_assert!(commands.is_empty());
    Ok((state, Oracle::new(now)))
}

fn run_trace(first: &Files, steps: &[Step]) -> Result<Depth, TestCaseError> {
    let mut depth = Depth::default();
    let mut now = 1_000_000;
    let mut last = first.clone();
    let (mut state, mut oracle) = start(first, now)?;
    check(&state, &mut depth)?;
    for step in steps {
        let event = match step {
            Step::Key(key) => Event::Key(*key),
            Step::Paste(text) => Event::Paste(text.clone()),
            Step::Mouse(mouse) => Event::Mouse(*mouse),
            Step::Resize(width, height) => Event::Resize {
                width: *width,
                height: *height,
            },
            Step::Tick(by) => {
                now += by;
                Event::Tick(stamp(now))
            }
            Step::FilesChanged => Event::FilesChanged,
            Step::Load(files) => {
                last = files.clone();
                Event::Loaded(Box::new(data(files)))
            }
            Step::LoadSame => Event::Loaded(Box::new(data(&last))),
            Step::LoadFailed => Event::LoadFailed("cannot read shop/chores/c1.md".to_owned()),
            Step::Unpushed(numbers) => {
                if !oracle.unpushed_out {
                    continue;
                }
                oracle.unpushed_out = false;
                Event::Unpushed(match numbers {
                    Some(numbers) => Ok(numbers.iter().copied().map(BriefId::new).collect()),
                    None => Err("cannot read the unpushed commits".to_owned()),
                })
            }
            Step::Answer(answer) => {
                if !oracle.fetch_out {
                    continue;
                }
                oracle.fetch_out = false;
                match answer {
                    Answer::Busy => depth.busy += 1,
                    Answer::Ran { ok: false, .. } => depth.fetch_failed += 1,
                    Answer::Ran { ok: true, .. } => {}
                }
                Event::Fetched(fetched(answer))
            }
            Step::Wrote(ok) => {
                let Some(action) = oracle.writes.pop_front() else {
                    continue;
                };
                // T15: only a write that went out fetched.
                if !matches!(action, Action::Done(_) | Action::Drop(_)) {
                    oracle.fetch_last = None;
                }
                // Each error its own text, so the one kept is told apart.
                let refused = format!("refused by the test, {}", depth.wrote_failed);
                if let Action::AddTalk(line) = &action {
                    let beside = oracle
                        .writes
                        .iter()
                        .any(|out| matches!(out, Action::AddTalk(_)));
                    if *ok {
                        depth.add_ok_beside_add += u32::from(beside);
                    } else {
                        oracle.failed_adds.push(line.clone());
                        depth.add_failed_beside_add += u32::from(beside);
                        depth.add_failed_while_typing += u32::from(state.prompt.is_some());
                    }
                }
                if action == Action::Sync {
                    let own = std::mem::take(&mut oracle.self_sync_out);
                    oracle.kept = if own {
                        std::mem::take(&mut oracle.kept_out)
                    } else {
                        Vec::new()
                    };
                    if own && !*ok {
                        oracle.kept.push(refused.clone());
                    }
                }
                if *ok {
                    depth.wrote_ok += 1;
                    Event::Ran(action.clone(), Ok(action.to_string()))
                } else {
                    depth.wrote_failed += 1;
                    Event::Ran(action, Err(refused))
                }
            }
            Step::Counted(counts) => {
                if oracle.counts_out == 0 {
                    continue;
                }
                oracle.counts_out -= 1;
                Event::Counted(counts.map(|(unpushed, behind)| Counts {
                    unpushed: usize::from(unpushed),
                    behind: usize::from(behind),
                }))
            }
            Step::Edited(how) => {
                if oracle.edits == 0 {
                    continue;
                }
                oracle.edits -= 1;
                Event::Edited(match how {
                    0 => Edited::Closed,
                    1 => Edited::Failed("the editor (vi) exited with 1".to_owned()),
                    _ => Edited::NotStarted("EDITOR is not set".to_owned()),
                })
            }
            Step::Note => Event::Note("waiting for lock".to_owned()),
            Step::Left => {
                oracle.lefts += 1;
                let note = format!(
                    "not pushed: {} commit (could not resolve host)",
                    oracle.lefts
                );
                if oracle.self_sync_out {
                    oracle.kept_out.push(note.clone());
                }
                Event::Left(note)
            }
            Step::InputGone => Event::InputGone,
            Step::TitleClick { panel, column } => Event::Mouse(Mouse::Click {
                column: *column,
                row: state.areas().panel(*panel).y,
            }),
            Step::RowClick {
                panel,
                line,
                column,
            } => Event::Mouse(Mouse::Click {
                column: *column,
                row: state.areas().panel(*panel).y.saturating_add(*line),
            }),
        };
        let before = state.clone();
        let (after, commands) = state.step(event.clone());
        if matches!(event, Event::Unpushed(_))
            && before.items(Source::OpenBriefs) != after.items(Source::OpenBriefs)
        {
            depth.relabelled += 1;
        }
        judge(
            &before,
            &event,
            &after,
            &commands,
            &mut oracle,
            now,
            &mut depth,
        )?;
        depth.steps += 1;
        if commands.contains(&Command::Quit) {
            // The TUI has ended, before it draws this state again; the user
            // starts it again.
            depth.quits += 1;
            (state, oracle) = start(&last, now)?;
        } else {
            state = after;
            // T17
            // A kept message gives way only to another kept one, so all of
            // them show while they fit.
            let kept = oracle.kept.iter().chain(&oracle.kept_out);
            if oracle.kept.len() + oracle.kept_out.len() <= MESSAGES {
                for text in kept {
                    prop_assert!(
                        state.messages.iter().any(|m| &m.text == text),
                        "{text:?} gone after {event:?}: {:?}",
                        state.messages
                    );
                }
            }
            if !oracle.kept.is_empty() && matches!(event, Event::Key(_) | Event::Mouse(_)) {
                depth.kept_through_key += 1;
                if oracle
                    .kept
                    .iter()
                    .any(|text| text.starts_with("not pushed"))
                {
                    depth.kept_note_through_key += 1;
                }
            }
        }
        check(&state, &mut depth)?;
        // The tabs are the files of the last load, labelled by the last set
        // of unpushed briefs, after every step: a load keeps the label, and
        // a set relabels.
        let mut want = data(&last);
        want.label(&state.unpushed);
        let tabs = |data: &Data| -> [Vec<String>; 2] {
            [&data.open, &data.filed]
                .map(|briefs| briefs.iter().map(|brief| brief.row.ls_line()).collect())
        };
        prop_assert_eq!(tabs(&state.data), tabs(&want));
        let talks = |data: &Data| -> [Vec<Vec<u8>>; 2] {
            [&data.talks, &data.filed_talks]
                .map(|talks| talks.iter().map(|talk| talk.row.ls_line()).collect())
        };
        prop_assert_eq!(talks(&state.data), talks(&want));
    }
    Ok(depth)
}

/// T1, T2, T7, T8, and what T9 and T10 need of every state.
fn check(state: &State, depth: &mut Depth) -> Result<(), TestCaseError> {
    for source in Source::ALL {
        let items = state.items(source);
        let cursor = state.cursor(source);
        if items.is_empty() {
            prop_assert!(cursor.key.is_none(), "{source:?}: {cursor:?} on no item");
        } else {
            prop_assert!(cursor.at < items.len(), "{source:?}: {cursor:?}");
            prop_assert_eq!(cursor.key.as_ref(), Some(&items[cursor.at]), "{:?}", source);
            if cursor.key.as_ref().is_some_and(|key| key.nth > 0) {
                depth.on_duplicate += 1;
            }
            if all_rows(&state.data, source).len() > state.rows(source).len() {
                depth.filtered += 1;
            }
        }
    }
    let areas = state.areas();
    for panel in Panel::ALL {
        let source = state.source_of(panel);
        let height = inner_height(areas.panel(panel));
        let offset = state.offset(source);
        if let (Some(row), true) = (state.cursor_row(source), height > 0) {
            prop_assert!(
                offset <= row && row < offset + height,
                "{panel:?}: row {row} not drawn from {offset} in {height}"
            );
        }
        if offset > 0 {
            depth.panel_scrolled += 1;
        }
    }
    let source = state.source();
    prop_assert_eq!(
        &state.preview.shown,
        &state.cursor(source).key.clone().map(|key| (source, key))
    );
    let max = state
        .preview_content()
        .map_or(0, |preview| preview.max_scroll(areas.preview));
    prop_assert!(
        state.preview.scroll <= max,
        "scroll {} past {max}",
        state.preview.scroll
    );
    if state.preview.scroll > 0 {
        depth.preview_scrolled += 1;
    }
    prop_assert!(!state.in_preview || state.preview.shown.is_some());
    if state.source_of(Panel::Briefs) == Source::FiledBriefs
        && state.cursor(Source::FiledBriefs).key.is_some()
    {
        depth.filed_tab += 1;
    }
    if state.focus == Panel::Talks {
        match state.source() {
            Source::OpenTalks if state.cursor(Source::OpenTalks).key.is_some() => {
                depth.on_talk += 1;
            }
            Source::FiledTalks if state.cursor(Source::FiledTalks).key.is_some() => {
                depth.on_filed_talk += 1;
            }
            _ => {}
        }
    }
    // A question waits alone.
    if state.question.is_some() {
        prop_assert!(!state.typing && !state.help && !state.quitting);
    }
    // T10: quitting waits for something.
    prop_assert!(!state.quitting || !state.writes.is_empty());
    // T20: no line typed holds a control character.
    for line in state.filters.iter().flatten().chain(&state.prompt) {
        prop_assert!(!line.chars().any(char::is_control), "{line:?}");
    }
    let mut terminal = Terminal::new(TestBackend::new(state.width, state.height)).unwrap();
    terminal.draw(|frame| view::draw(frame, state)).unwrap();
    Ok(())
}

/// A key that moves the focused list's cursor, or scrolls the preview.
fn navigates(key: Key) -> bool {
    matches!(
        key,
        Key::Char('j' | 'k' | 'g' | 'G') | Key::Up | Key::Down | Key::Ctrl('d' | 'u')
    )
}

/// Where a navigation key puts the cursor that was at `at` among `items`.
fn landing(before: &State, key: Key, at: usize, items: usize) -> usize {
    let last = items - 1;
    let half = (before.page() / 2).max(1);
    match key {
        Key::Char('j') | Key::Down => (at + 1).min(last),
        Key::Char('k') | Key::Up => at.saturating_sub(1),
        Key::Ctrl('d') => (at + half).min(last),
        Key::Ctrl('u') => at.saturating_sub(half),
        Key::Char('G') => last,
        Key::Char('g') if before.pending_g => 0,
        _ => at,
    }
}

/// The parts of the state Esc may not touch but the one it is for.
fn untouched(state: &State) -> impl PartialEq + std::fmt::Debug {
    (
        (state.focus, state.in_preview, state.tabs, state.help),
        (state.filters.clone(), state.typing, state.question.clone()),
        (state.prompt.clone(), state.failed_adds.clone()),
        (state.width, state.height, state.now),
        (
            state.data.clone(),
            state.sync.clone(),
            state.load_error.clone(),
        ),
        (
            state.writes.clone(),
            state.quitting,
            state.edit_wanted.clone(),
            state.messages.clone(),
        ),
    )
}

/// The keys of rows, in order: what a list shows of its order.
fn keys(rows: &[Row]) -> Vec<Option<ItemKey>> {
    rows.iter().map(|row| row.key.clone()).collect()
}

/// The id the CLI reads on a list row's line.
fn cli_id(kind: ListKind, row: &Row) -> Option<u32> {
    match crate::list::parse_line(kind, format!("- {}", row.text).as_bytes()) {
        crate::list::Entry::Item { id, .. } => id,
        _ => None,
    }
}

/// The file a brief's or a talk's row is of, read off the data by the row;
/// `None` for a list item, which the editor finds by its id.
fn file_of(state: &State, source: Source, row: &Row) -> Option<BoardPath> {
    let data = &state.data;
    match source {
        Source::OpenTalks => Some(data.talks[row.at].path.clone()),
        Source::FiledTalks => Some(data.filed_talks[row.at].path.clone()),
        Source::OpenBriefs => Some(data.open[row.at].path.clone()),
        Source::ParkedBriefs => Some(data.parked[row.at].path.clone()),
        Source::FiledBriefs => Some(data.filed[row.at].path.clone()),
        Source::Chores | Source::Backlog => None,
    }
}

/// The oracle's account of an item after a reload: its own key, when the
/// reload kept it. `None` when it is gone.
fn followed(source: Source, after: &State, key: &ItemKey) -> Option<ItemKey> {
    all_rows(&after.data, source)
        .iter()
        .any(|row| row.key.as_ref() == Some(key))
        .then(|| key.clone())
}

/// T3 to T6, T9 to T12: what holds of every step, and that `J`/`K` do
/// nothing.
fn judge(
    before: &State,
    event: &Event,
    after: &State,
    commands: &[Command],
    oracle: &mut Oracle,
    now: u64,
    depth: &mut Depth,
) -> Result<(), TestCaseError> {
    let key = match event {
        Event::Key(key) => Some(*key),
        _ => None,
    };
    let mouse = match event {
        Event::Mouse(mouse) => Some(*mouse),
        _ => None,
    };
    // T12: a mouse event while a key is waited for does nothing at all.
    let waited = before.quitting
        || before.typing
        || before.prompt.is_some()
        || before.question.is_some()
        || before.help;
    let acts = mouse.is_some() && !waited;
    if mouse.is_some() && waited {
        prop_assert!(commands.is_empty(), "{commands:?} after {event:?}");
        prop_assert_eq!(untouched(after), untouched(before));
        prop_assert_eq!(&after.cursors, &before.cursors);
        prop_assert_eq!(
            (after.pending_g, &after.pending_y),
            (before.pending_g, &before.pending_y)
        );
        depth.mouse_waited += 1;
    }
    // Where the frame drawn before it shows the click.
    let drawn = match mouse {
        Some(Mouse::Click { column, row }) if acts => drawn_hit(before, column, row),
        _ => Drawn::Unknown,
    };
    let quit_key = matches!(key, Some(Key::Ctrl('c')))
        || (key == Some(Key::Char('q'))
            && (before.quitting
                || (!before.typing && before.prompt.is_none() && before.question.is_none())));
    // A key acts as itself: nothing before it takes it.
    let plain = key.is_some()
        && !quit_key
        && !before.quitting
        && !before.typing
        && before.prompt.is_none()
        && before.question.is_none()
        && !before.help;
    // `yy`, by the keys this trace sent, not by the state's own reading: a
    // `y` right after a `y` on the same item, with no key between.
    let cursor_key = before.cursor_item().and_then(|(_, row)| row.key);
    let whole = plain
        && key == Some(Key::Char('y'))
        && oracle.y_armed.is_some()
        && oracle.y_armed == cursor_key;
    if key.is_some() {
        oracle.y_armed = (plain && key == Some(Key::Char('y')) && !whole)
            .then(|| cursor_key.clone())
            .flatten();
    }
    if acts {
        oracle.y_armed = None;
    }

    // T3
    let moved = match (key, mouse) {
        (Some(key), _) if navigates(key) && plain && !before.in_preview => {
            Some((before.source(), key))
        }
        // The wheel is `k` and `j`.
        (_, Some(Mouse::WheelUp)) if acts && !before.in_preview => {
            Some((before.source(), Key::Char('k')))
        }
        (_, Some(Mouse::WheelDown)) if acts && !before.in_preview => {
            Some((before.source(), Key::Char('j')))
        }
        _ => None,
    };
    if acts && matches!(mouse, Some(Mouse::WheelUp | Mouse::WheelDown)) {
        depth.wheeled += 1;
    }
    // T12: the click's item, drawn on the row clicked, gets its panel's
    // cursor; the rest of T3 holds for every other list.
    let clicked = match &drawn {
        Drawn::Panel(panel, Some(item)) => Some((before.source_of(*panel), item.clone())),
        _ => None,
    };
    for source in Source::ALL {
        let Some(item) = before.cursor(source).key.clone() else {
            continue;
        };
        let item = &item;
        let items = after.items(source);
        if let Some((on, clicked)) = &clicked
            && *on == source
            && items.contains(clicked)
        {
            prop_assert_eq!(
                after.cursor(source).key.as_ref(),
                Some(clicked),
                "{:?}",
                source
            );
            if clicked != item {
                depth.click_selected += 1;
            }
            continue;
        }
        match moved {
            Some((moved, navigation)) if moved == source => {
                let at = before.cursor(source).at;
                let want = landing(before, navigation, at, items.len());
                prop_assert_eq!(
                    after.cursor(source).at,
                    want,
                    "{:?} after {:?}",
                    source,
                    navigation
                );
            }
            _ => match items.iter().position(|shown| shown == item) {
                Some(at) => {
                    prop_assert_eq!(
                        after.cursor(source).key.as_ref(),
                        Some(item),
                        "{:?}",
                        source
                    );
                    if matches!(event, Event::Loaded(_) | Event::Unpushed(_))
                        && at != before.cursor(source).at
                    {
                        depth.kept_on_moved_item += 1;
                    }
                }
                None => {
                    if matches!(event, Event::Loaded(_) | Event::Unpushed(_))
                        && after.cursor(source).key.is_some()
                    {
                        depth.item_gone += 1;
                    }
                }
            },
        }
    }

    // T4: each command from its event.
    let pressed = |c: char| plain && key == Some(Key::Char(c));
    for command in commands {
        match command {
            Command::Load => {
                prop_assert!(matches!(event, Event::FilesChanged | Event::Ran(..)));
            }
            Command::Fetch => prop_assert!(matches!(event, Event::Tick(_))),
            // At each load and about once a minute: below, with its timing.
            Command::Unpushed => {}
            Command::Quit => {
                prop_assert!(
                    quit_key || matches!(event, Event::InputGone | Event::Ran(..)),
                    "quit after {event:?}"
                );
            }
            // By the TUI itself at a tick, or by a quit: T16, below.
            Command::Run(Action::Sync, _) => {
                prop_assert!(
                    pressed('r')
                        || quit_key
                        || matches!(
                            event,
                            Event::Edited(Edited::Closed | Edited::Failed(_))
                                | Event::Tick(_)
                                | Event::InputGone
                        ),
                    "sync after {event:?}"
                );
                depth.syncs += 1;
            }
            // T9 and T13, below.
            Command::Run(
                Action::Done(_) | Action::Drop(_) | Action::First(_) | Action::Queue(_),
                _,
            ) => {}
            // T15, below.
            Command::Count => {}
            // T19, below.
            Command::Run(Action::AddTalk(_), _) => {}
            Command::Edit { .. } => {
                prop_assert!(pressed('e') || matches!(event, Event::Loaded(_)));
            }
            Command::Yank(text) => {
                prop_assert!(pressed('y') || pressed('Y'), "yank after {event:?}");
                if before
                    .cursor_item()
                    .is_some_and(|(source, _)| source.talks())
                {
                    depth.talk_yanks += 1;
                }
                // `yy`: the whole item, its file; the trace's stand-in file
                // is the line, without what it waits on. From the row, not
                // from the data the state reads, so a stale `row.at` shows.
                if pressed('y')
                    && whole
                    && let Some((source, row)) = before.cursor_item()
                {
                    let want = match source.list() {
                        Some(_) => format!("{}\n", &row.text[..row.dim_from]),
                        None if source.talks() => {
                            String::from_utf8_lossy(&before.talk(source, &row).text).into_owned()
                        }
                        None => {
                            String::from_utf8_lossy(&before.brief(source, &row).text).into_owned()
                        }
                    };
                    prop_assert_eq!(text, &want);
                    depth.whole_yanks += 1;
                } else if pressed('y')
                    && let Some((source, row)) = before.cursor_item()
                    && let Some(kind) = source.list()
                {
                    // The id the CLI reads on the line, as the line has it.
                    prop_assert_eq!(kind.parse_id(text.as_bytes()), cli_id(kind, &row));
                    prop_assert!(cli_id(kind, &row).is_some());
                    prop_assert!(row.text.starts_with(&format!("{text} ")), "{:?}", row);
                } else if pressed('y')
                    && let Some((source, row)) = before.cursor_item()
                    && source.talks()
                {
                    // A talk's id, as the CLI spells it.
                    prop_assert_eq!(text, &before.talk(source, &row).row.id.to_string());
                    prop_assert!(row.text.starts_with(&format!("{text} ")), "{:?}", row);
                } else if pressed('y')
                    && let Some((source, row)) = before.cursor_item()
                {
                    // A brief's id: its number.
                    prop_assert_eq!(text, &before.brief(source, &row).row.number.to_string());
                } else if pressed('Y')
                    && let Some((source, row)) = before.cursor_item()
                    && source.talks()
                {
                    // Its line as `board ls talks` prints it, without the age.
                    let line = before.talk(source, &row).row.ls_line();
                    prop_assert_eq!(text.as_bytes(), line.as_slice());
                }
                depth.yanks += 1;
            }
        }
    }
    // No key or click writes a talk: with one under the focused panel's
    // cursor, the only write is the sync (`r`), and yank, edit and quit
    // are no writes. A question waiting was asked about another row.
    if matches!(event, Event::Key(_) | Event::Mouse(_))
        && before.question.is_none()
        && before
            .cursor_item()
            .is_some_and(|(source, _)| source.talks())
    {
        for command in commands {
            if let Command::Run(action, _) = command {
                prop_assert!(
                    matches!(action, Action::Sync | Action::AddTalk(_)),
                    "a write on a talk after {event:?}: {action:?}"
                );
            }
        }
        prop_assert!(
            after.question.is_none(),
            "a question on a talk after {event:?}"
        );
        depth.on_talk_no_write += 1;
        if matches!(key, Some(Key::Char('d' | 'x' | 'F' | 'Q'))) && plain {
            depth.write_key_on_talk += 1;
        }
    }
    match event {
        Event::Key(Key::Esc) => prop_assert!(commands.is_empty(), "{commands:?} after Esc"),
        Event::Key(key) if navigates(*key) => {
            prop_assert!(commands.is_empty(), "{commands:?} after {key:?}");
        }
        Event::Key(Key::Char('J' | 'K')) => {
            prop_assert!(commands.is_empty(), "{commands:?} after {event:?}");
        }
        // A click or the wheel gives no command.
        Event::Mouse(_) => {
            prop_assert!(commands.is_empty(), "{commands:?} after {event:?}");
        }
        // The question of what is unpushed goes with it, unless one is out.
        Event::FilesChanged => {
            let ask: &[Command] = if before.unpushed_out {
                &[]
            } else {
                &[Command::Unpushed]
            };
            let want = [&[Command::Load][..], ask].concat();
            prop_assert_eq!(commands, want.as_slice());
        }
        // A write's answer reads the files at once.
        Event::Ran(..) => prop_assert_eq!(commands.first(), Some(&Command::Load)),
        // What the editor saved is committed by a sync, if one ran.
        Event::Edited(Edited::Closed | Edited::Failed(_)) => {
            prop_assert_eq!(
                commands,
                [Command::Run(Action::Sync, Reach::Remote)].as_slice()
            );
        }
        Event::Edited(Edited::NotStarted(_)) => prop_assert!(commands.is_empty()),
        Event::InputGone => prop_assert!(after.quitting || commands.contains(&Command::Quit)),
        Event::Resize { .. }
        | Event::LoadFailed(_)
        | Event::Fetched(_)
        | Event::Note(_)
        | Event::Left(_)
        | Event::Counted(_) => {
            prop_assert!(commands.is_empty(), "{commands:?} after {event:?}");
        }
        _ => {}
    }
    // `J`/`K`: no key of the TUI's. Pressed as a key, they change what any
    // unrelated key changes (the messages, a pending `g` or `y`, an edit
    // waited for) and nothing of the lists: the rows and the cursors stay.
    if plain && matches!(key, Some(Key::Char('J' | 'K'))) {
        for source in Source::ALL {
            prop_assert_eq!(keys(&after.rows(source)), keys(&before.rows(source)));
        }
        prop_assert_eq!(&after.cursors, &before.cursors);
        prop_assert_eq!(after.writes.len(), before.writes.len());
        if before
            .cursor_item()
            .is_some_and(|(source, _)| source.list().is_some())
        {
            depth.upper_jk += 1;
        }
    }

    // T5
    if let Event::Key(Key::Esc) = event {
        let mut want = before.clone();
        let focus = before.focus as usize;
        if before.quitting {
            // Waiting for the writes: no key but quit does anything.
            depth.esc_nothing += 1;
        } else if before.typing {
            want.typing = false;
            want.filters[focus] = None;
            depth.esc_typing += 1;
        } else if before.prompt.is_some() {
            want.prompt = None;
            depth.esc_prompt += 1;
        } else if before.question.is_some() {
            want.question = None;
            depth.esc_question += 1;
        } else if before.help {
            want.help = false;
            depth.esc_help += 1;
            if before.in_preview {
                depth.esc_help_over_preview += 1;
            }
        } else if before.in_preview {
            want.in_preview = false;
            depth.esc_preview += 1;
            if before.filters[focus].is_some() {
                depth.esc_preview_filtered += 1;
            }
        } else if before.filters[focus].is_some() {
            want.filters[focus] = None;
            depth.esc_filter += 1;
        } else {
            depth.esc_nothing += 1;
        }
        prop_assert_eq!(untouched(after), untouched(&want));
    }

    // T6
    let fetch = commands
        .iter()
        .filter(|command| **command == Command::Fetch)
        .count();
    if let Event::Tick(_) = event {
        let due = !oracle.fetch_out
            && oracle
                .fetch_last
                .is_none_or(|last| now - last >= FETCH_EVERY);
        prop_assert_eq!(
            fetch,
            usize::from(due),
            "out {}, last {:?}, now {}",
            oracle.fetch_out,
            oracle.fetch_last,
            now
        );
        if due {
            oracle.fetch_out = true;
            oracle.fetch_last = Some(now);
            depth.fetches += 1;
        }
    }

    // The question of what is unpushed: one at a time, at a load and
    // about once a minute, apart from the fetch.
    let asked = commands
        .iter()
        .filter(|command| **command == Command::Unpushed)
        .count();
    prop_assert!(asked <= 1, "{commands:?}");
    if asked == 1 {
        prop_assert!(!oracle.unpushed_out, "asked again while out: {event:?}");
        prop_assert!(matches!(
            event,
            Event::FilesChanged | Event::Ran(..) | Event::Tick(_)
        ));
        oracle.unpushed_out = true;
        oracle.unpushed_last = now;
    } else if let Event::Tick(_) = event {
        prop_assert!(
            oracle.unpushed_out || now - oracle.unpushed_last < FETCH_EVERY,
            "not asked at {now}"
        );
    }

    // T9: a done, a drop or the release of a parked brief only by `y`, to
    // the question that asked it: no key releases a parked brief
    // unconfirmed.
    for command in commands {
        if let Command::Run(action @ (Action::Done(_) | Action::Drop(_) | Action::Queue(_)), _) =
            command
        {
            prop_assert!(
                key == Some(Key::Char('y'))
                    && !before.quitting
                    && before.question.as_ref().map(|asked| &asked.action) == Some(action),
                "{action:?} after {event:?}, asked {:?}",
                before.question
            );
            prop_assert_eq!(commands.len(), 1);
            depth.confirmed += 1;
            if matches!(action, Action::Queue(_)) {
                depth.released += 1;
            }
        }
    }
    if let Some(question) = &after.question
        && before.question.as_ref() != Some(question)
    {
        let (source, row) = before.cursor_item().expect("asked about an item");
        match question.action {
            Action::Done(id) => {
                prop_assert!(pressed('d'), "asked {question:?} after {event:?}");
                prop_assert_eq!(source.list(), Some(ListKind::Chores));
                // The id the CLI reads on the line: the command names this item.
                prop_assert_eq!(cli_id(ListKind::Chores, &row), Some(id.get()), "{:?}", row);
            }
            Action::Drop(id) => {
                prop_assert!(pressed('x'), "asked {question:?} after {event:?}");
                prop_assert_eq!(source.list(), Some(ListKind::Backlog));
                prop_assert_eq!(cli_id(ListKind::Backlog, &row), Some(id.get()), "{:?}", row);
            }
            // `Q`, on a brief of the Parked tab, by its number.
            Action::Queue(id) => {
                prop_assert!(pressed('Q'), "asked {question:?} after {event:?}");
                prop_assert_eq!(source, Source::ParkedBriefs);
                prop_assert_eq!(before.brief(source, &row).row.number, id);
            }
            Action::First(_) | Action::Sync | Action::AddTalk(_) => panic!("asked {question:?}"),
        }
        depth.asked += 1;
    }
    // T13: `queue --first` only by `F`, on the queued brief under the
    // cursor, and alone; `F` on anything else sends nothing, and says why
    // on a brief.
    let firsts: Vec<BriefId> = commands
        .iter()
        .filter_map(|command| match command {
            Command::Run(Action::First(id), _) => Some(*id),
            _ => None,
        })
        .collect();
    if pressed('F') {
        let under = before.cursor_item();
        // A brief's row; a talk's, as a list item's, takes no `F`.
        let queued = under.as_ref().and_then(|(source, row)| {
            (source.list().is_none() && !source.talks())
                .then(|| before.brief(*source, row).row.clone())
        });
        match queued {
            Some(brief) if brief.status == Some(Status::Queued) && !brief.unpushed => {
                prop_assert_eq!(&firsts, &vec![brief.number]);
                prop_assert_eq!(commands.len(), 1);
                depth.firsts += 1;
            }
            Some(brief) => {
                prop_assert!(commands.is_empty(), "{commands:?} for {brief:?}");
                prop_assert!(
                    after
                        .messages
                        .iter()
                        .any(|m| m.error && m.text.starts_with("F puts a queued brief first")),
                    "no note after F on {brief:?}"
                );
                depth.first_refused += 1;
            }
            None => prop_assert!(commands.is_empty(), "{commands:?} after F"),
        }
    } else {
        prop_assert!(firsts.is_empty(), "{firsts:?} after {event:?}");
    }
    if before.question.is_some()
        && after.question.is_none()
        && !matches!(key, Some(Key::Char('y') | Key::Esc))
        && !quit_key
    {
        depth.declined += 1;
    }

    // T15: a done or a drop stays on the clone, every other write goes
    // out; the answer of one that stayed asks for the count.
    for command in commands {
        if let Command::Run(action, reach) = command {
            let want = match action {
                Action::Done(_) | Action::Drop(_) => Reach::Clone,
                Action::First(_) | Action::Queue(_) | Action::Sync | Action::AddTalk(_) => {
                    Reach::Remote
                }
            };
            prop_assert_eq!(*reach, want, "{:?}", action);
        }
    }
    let counts = commands
        .iter()
        .filter(|command| **command == Command::Count)
        .count();
    let kept_on_clone = matches!(event, Event::Ran(Action::Done(_) | Action::Drop(_), _));
    prop_assert_eq!(counts, usize::from(kept_on_clone), "{:?}", event);
    oracle.counts_out += counts;
    depth.counts_asked += u32::try_from(counts).unwrap();

    // T16: the sync the TUI sends by itself, and the one a quit sends.
    let syncs = commands
        .iter()
        .filter(|command| matches!(command, Command::Run(Action::Sync, _)))
        .count();
    if let Event::Tick(_) = event {
        let quiet = oracle.owed.is_some_and(|at| now - at >= SYNC_AFTER);
        let free = oracle.writes.is_empty() && before.question.is_none();
        prop_assert_eq!(
            syncs,
            usize::from(quiet && free),
            "owed {:?} at {}, out {:?}, asked {:?}",
            oracle.owed,
            now,
            oracle.writes,
            before.question
        );
        if quiet && free {
            oracle.self_sync_out = true;
            depth.self_syncs += 1;
        } else if quiet {
            depth.self_sync_held += 1;
        }
    }
    let quits = quit_key || matches!(event, Event::InputGone);
    if quits && !before.quitting && oracle.owed.is_some() {
        prop_assert_eq!(syncs, 1, "a quit with a sync owed: {:?}", commands);
        prop_assert!(!commands.contains(&Command::Quit));
        depth.quit_synced += 1;
    }
    if syncs > 0 {
        oracle.owed = None;
    }
    for command in commands {
        if let Command::Run(Action::Done(_) | Action::Drop(_), _) = command {
            oracle.owed = Some(now);
        }
    }

    // T10: the state knows what is out, as the worker does.
    for command in commands {
        match command {
            Command::Run(action, _) => oracle.writes.push_back(action.clone()),
            Command::Edit { .. } => oracle.edits += 1,
            _ => {}
        }
    }
    prop_assert_eq!(&after.writes, &oracle.writes);
    if commands.contains(&Command::Quit) {
        if oracle.writes.is_empty() {
            if before.quitting {
                depth.quit_after_writes += 1;
            }
        } else {
            prop_assert!(
                before.quitting && quit_key,
                "quit with {:?} out",
                oracle.writes
            );
            depth.quit_forced += 1;
        }
    }
    if before.quitting && matches!(event, Event::Ran(..)) && after.writes.is_empty() {
        prop_assert!(commands.contains(&Command::Quit));
    }
    if after.quitting && !before.quitting {
        depth.quit_waited += 1;
    }

    // T11: the editor, on what `e` was pressed on, with no write out; an
    // edit waited for opens at the load after the last write, unless its
    // item is gone (or a filter hides it).
    if let (Event::Loaded(_), Some((source, item, path))) = (event, &before.edit_wanted)
        && after.writes.is_empty()
    {
        let there = match path {
            // A brief: its file, in any tab (an unpushed one moves to Filed
            // when pushed), never another file with its number. A talk: by
            // its id, as filing moves its file to `talks/done/`.
            Some(path) => source.panel().tabs().iter().any(|source| {
                after.rows(*source).iter().any(|row| {
                    row.key.is_some()
                        && file_of(after, *source, row).is_some_and(|file| match (path, &file) {
                            (BoardPath::Talk { id, .. }, BoardPath::Talk { id: other, .. }) => {
                                id == other
                            }
                            _ => *path == file,
                        })
                })
            }),
            None => followed(*source, after, item).is_some_and(|found| {
                after
                    .rows(*source)
                    .iter()
                    .any(|row| row.key == Some(found.clone()))
            }),
        };
        let opened = commands
            .iter()
            .any(|command| matches!(command, Command::Edit { .. }));
        prop_assert_eq!(opened, there, "edit of {:?} waited for", item);
    }
    // T11: a key but Esc calls a wait off; only `e` asks for a new one, on
    // the item under the cursor.
    if let Some(key) = key
        && key != Key::Esc
        && let Some((source, item, path)) = &after.edit_wanted
    {
        prop_assert!(pressed('e'), "{:?} kept the wait for {:?}", key, item);
        let (on, row) = before.cursor_item().expect("e on an item");
        prop_assert_eq!((on, row.key.as_ref()), (*source, Some(item)));
        // The file of the brief or talk it was pressed on.
        prop_assert_eq!(path, &file_of(before, on, &row));
    }
    if acts {
        prop_assert!(after.edit_wanted.is_none(), "{event:?} kept the wait");
    }
    if before.edit_wanted.is_some()
        && (acts || key.is_some_and(|key| key != Key::Esc && !pressed('e')))
    {
        depth.edit_called_off += 1;
    }
    for command in commands {
        if let Command::Edit { path, line } = command {
            prop_assert!(
                oracle.writes.is_empty(),
                "edit with {:?} out",
                oracle.writes
            );
            let (source, item, file) = if pressed('e') {
                let (source, row) = before.cursor_item().expect("e on an item");
                let file = file_of(before, source, &row);
                (source, row.key.expect("an item"), file)
            } else {
                depth.edits_waited += 1;
                before.edit_wanted.clone().expect("an edit was waited for")
            };
            prop_assert_eq!(*line, None);
            match (source.list(), file) {
                // The file `e` was pressed on.
                // The file `e` was pressed on; a talk's where filing moved
                // it, the one talk of that id there.
                (None, Some(file)) => {
                    // Its own file while that is there.
                    let there = source.panel().tabs().iter().any(|source| {
                        after.rows(*source).iter().any(|row| {
                            row.key.is_some()
                                && file_of(after, *source, row).as_ref() == Some(&file)
                        })
                    });
                    if let (BoardPath::Talk { id, .. }, BoardPath::Talk { id: was, .. }) =
                        (path, &file)
                        && !there
                    {
                        prop_assert_eq!(id, was);
                        depth.talk_followed += 1;
                    } else {
                        prop_assert_eq!(path, &file);
                    }
                    if source.talks() {
                        depth.talk_edits += 1;
                    }
                }
                (None, None) => prop_assert!(false, "a brief's or talk's edit without its file"),
                // The item's own file, by the id on its row.
                (Some(kind), _) => {
                    let row = after
                        .rows(source)
                        .into_iter()
                        .find(|row| row.key.as_ref() == Some(&item))
                        .expect("the item is there");
                    let id = cli_id(kind, &row).expect("a row with an id");
                    prop_assert_eq!(
                        path.to_string(),
                        format!("shop/{}/{}{id}.md", kind.dir_name(), kind.prefix())
                    );
                }
            }
            depth.edits += 1;
        }
    }

    hidden(before, event, after, commands, oracle, depth)?;
    pasted_in(before, event, after, commands, oracle, depth)?;
    prompted(before, key, after, commands, oracle, depth)?;

    // T12: the focus goes where the frame drew the click.
    if acts {
        prop_assert!(!after.pending_g && after.pending_y.is_none());
        match &drawn {
            Drawn::Tab { tab, cut } => {
                // As `1` and the `[`/`]` presses to it, from the same state,
                // but for the messages: the keys clear a note of an edit
                // called off with their second press.
                let panel = tab.panel();
                let jump = panel.key().chars().next().expect("a key");
                let mut keys = before.clone().step(Event::Key(Key::Char(jump))).0;
                let at = |source: Source| panel.tabs().iter().position(|t| *t == source);
                while keys.source_of(panel) != *tab {
                    let step = if at(keys.source_of(panel)) < at(*tab) {
                        ']'
                    } else {
                        '['
                    };
                    keys = keys.step(Event::Key(Key::Char(step))).0;
                }
                keys.messages = after.messages.clone();
                prop_assert_eq!(untouched(after), untouched(&keys));
                prop_assert_eq!(&after.cursors, &keys.cursors);
                prop_assert_eq!(after.preview.scroll, keys.preview.scroll);
                // Only the clicked panel's tab: the other panel's stays.
                for other in Panel::ALL.into_iter().filter(|other| *other != panel) {
                    prop_assert_eq!(after.source_of(other), before.source_of(other));
                }
                if before.source_of(panel) != *tab {
                    match (panel, *cut) {
                        (Panel::Talks, _) => depth.talk_tab_clicked += 1,
                        (_, true) => depth.tab_clicked_cut += 1,
                        (_, false) => depth.tab_clicked += 1,
                    }
                }
            }
            Drawn::Panel(panel, _) => {
                prop_assert_eq!((after.focus, after.in_preview), (*panel, false));
                prop_assert_eq!(after.tabs, before.tabs);
                if *panel != before.focus || before.in_preview {
                    depth.click_focused += 1;
                }
            }
            Drawn::Preview => {
                // As `0`: with an item under the cursor, in the preview;
                // without, the focus stays.
                let item = after.cursor(after.source()).key.is_some();
                prop_assert_eq!(after.focus, before.focus);
                prop_assert_eq!(after.in_preview, before.in_preview || item);
                if item && !before.in_preview {
                    depth.click_previewed += 1;
                }
            }
            Drawn::Nothing => {
                prop_assert_eq!(
                    (after.focus, after.in_preview),
                    (before.focus, before.in_preview)
                );
            }
            Drawn::Unknown if matches!(mouse, Some(Mouse::Click { .. })) => {}
            Drawn::Unknown => {
                // The wheel: the focus stays.
                prop_assert_eq!(
                    (after.focus, after.in_preview),
                    (before.focus, before.in_preview)
                );
            }
        }
    }
    Ok(())
}

/// The ids of the chores (or backlog items) whose done (drop) is in
/// `writes`.
fn out_ids(writes: &VecDeque<Action>, kind: ListKind) -> Vec<u32> {
    writes
        .iter()
        .filter_map(|action| match (action, kind) {
            (Action::Done(id), ListKind::Chores) => Some(id.get()),
            (Action::Drop(id), ListKind::Backlog) => Some(id.get()),
            _ => None,
        })
        .collect()
}

/// T18, after T10 has brought the oracle's writes up to this step.
fn hidden(
    before: &State,
    event: &Event,
    after: &State,
    commands: &[Command],
    oracle: &Oracle,
    depth: &mut Depth,
) -> Result<(), TestCaseError> {
    let item_id = |row: &Row| row.key.as_ref().and_then(ItemKey::id);
    let items = |rows: &[Row]| rows.iter().filter(|row| row.key.is_some()).count();
    for source in Source::ALL {
        let all = all_rows(&after.data, source);
        let rows = after.rows(source);
        // No heading without an item under it.
        for (at, row) in rows.iter().enumerate() {
            if row.key.is_none() {
                prop_assert!(
                    rows.get(at + 1).is_some_and(|next| next.key.is_some()),
                    "{source:?}: a heading alone at {at}: {rows:?}"
                );
            }
        }
        let out = source
            .list()
            .map_or_else(Vec::new, |kind| out_ids(&oracle.writes, kind));
        // Hidden: exactly the items a done or drop out names.
        let listed: Vec<Option<ItemKey>> = all
            .iter()
            .filter(|row| row.key.is_some())
            .filter(|row| item_id(row).is_none_or(|id| !out.contains(&id)))
            .map(|row| row.key.clone())
            .collect();
        let shown: Vec<Option<ItemKey>> = rows
            .iter()
            .filter(|row| row.key.is_some())
            .map(|row| row.key.clone())
            .collect();
        // What the filter shows is among what is listed, in its order.
        let mut rest = listed.iter();
        for key in &shown {
            prop_assert!(
                rest.any(|listed| listed == key),
                "{source:?}: {key:?} shown, not listed"
            );
        }
        let filtered = after.filters[source.panel() as usize]
            .as_deref()
            .is_some_and(|filter| !filter.is_empty());
        if !filtered {
            prop_assert_eq!(&shown, &listed, "{:?}", source);
        }
        prop_assert_eq!(
            after.count(source),
            (items(&rows), filtered.then_some(listed.len())),
            "{:?}",
            source
        );
        if let Some(id) = after.cursor(source).key.as_ref().and_then(ItemKey::id) {
            prop_assert!(!out.contains(&id), "{source:?}: the cursor on hidden {id}");
        }
        let busy = oracle.fetch_out
            || oracle
                .writes
                .iter()
                .skip(1)
                .any(|action| matches!(action, Action::Done(_) | Action::Drop(_)));
        if busy
            && all
                .iter()
                .any(|row| item_id(row).is_some_and(|id| out.contains(&id)))
        {
            depth.hidden_while_busy += 1;
        }
    }
    // No second write, no edit, no yank of a hidden item.
    for command in commands {
        match command {
            Command::Run(Action::Done(id), _) => {
                prop_assert!(!out_ids(&before.writes, ListKind::Chores).contains(&id.get()));
            }
            Command::Run(Action::Drop(id), _) => {
                prop_assert!(!out_ids(&before.writes, ListKind::Backlog).contains(&id.get()));
            }
            Command::Edit { .. } | Command::Yank(_) => {
                if let Some((source, row)) = before.cursor_item()
                    && let Some(kind) = source.list()
                    && let Some(id) = item_id(&row)
                {
                    prop_assert!(!out_ids(&before.writes, kind).contains(&id));
                }
            }
            _ => {}
        }
    }
    // An error brings the item back, with the error on the bottom line.
    if let Event::Ran(action @ (Action::Done(_) | Action::Drop(_)), Err(why)) = event {
        let (source, id) = match action {
            Action::Done(id) => (Source::Chores, id.get()),
            Action::Drop(id) => (Source::Backlog, id.get()),
            _ => unreachable!(),
        };
        let kind = source.list().expect("a list");
        let held = all_rows(&after.data, source)
            .iter()
            .any(|row| item_id(row) == Some(id));
        if held && !out_ids(&after.writes, kind).contains(&id) {
            prop_assert!(
                after
                    .listed(source)
                    .iter()
                    .any(|row| item_id(row) == Some(id)),
                "{id} not back after {why}"
            );
            prop_assert!(after.messages.iter().any(|m| m.error && &m.text == why));
            depth.unhidden_by_error += 1;
        }
    }
    Ok(())
}

/// T19: `a`'s prompt and the adds it sends.
fn prompted(
    before: &State,
    key: Option<Key>,
    after: &State,
    commands: &[Command],
    oracle: &mut Oracle,
    depth: &mut Depth,
) -> Result<(), TestCaseError> {
    let adds: Vec<&Action> = commands
        .iter()
        .filter_map(|command| match command {
            Command::Run(action @ Action::AddTalk(_), reach) => {
                assert_eq!(*reach, Reach::Remote);
                Some(action)
            }
            _ => None,
        })
        .collect();
    let typed = before.prompt.as_deref().map(str::trim);
    let sends =
        key == Some(Key::Enter) && !before.quitting && typed.is_some_and(|line| !line.is_empty());
    if sends {
        let line = typed.expect("typed").to_owned();
        prop_assert_eq!(
            commands,
            [Command::Run(Action::AddTalk(line), Reach::Remote)]
        );
        depth.adds += 1;
    } else {
        prop_assert!(
            adds.is_empty(),
            "{adds:?} after {key:?} on {:?}",
            before.prompt
        );
    }
    // While the prompt is typed, a key sends nothing else and moves
    // nothing: ctrl-c quits, as everywhere.
    if before.prompt.is_some() && !before.quitting && key.is_some_and(|key| key != Key::Ctrl('c')) {
        prop_assert!(sends || commands.is_empty(), "{commands:?} after {key:?}");
        prop_assert_eq!(&after.cursors, &before.cursors);
        prop_assert_eq!(
            (after.focus, after.in_preview),
            (before.focus, before.in_preview)
        );
        prop_assert!(after.question.is_none() && !after.help && !after.typing);
    }
    // `a` opens the prompt where a key acts as itself, the preview too,
    // with the line kept last; nowhere else.
    let opens = key == Some(Key::Char('a'))
        && !before.quitting
        && !before.typing
        && before.prompt.is_none()
        && before.question.is_none()
        && !before.help;
    // The line as the keys typed it: only Esc, Enter and a quit end it,
    // whatever else comes (a reload, an answer, the clock, a click).
    let quits = key == Some(Key::Ctrl('c'))
        || (before.prompt.is_none() && key == Some(Key::Char('q')))
        || (after.quitting && !before.quitting)
        || commands.contains(&Command::Quit);
    if opens {
        let want = oracle.failed_adds.pop().unwrap_or_default();
        if !want.is_empty() {
            depth.add_reopened += 1;
        }
        oracle.prompt = Some(want);
    } else if let Some(line) = oracle.prompt.as_mut() {
        match key {
            _ if quits => oracle.prompt = None,
            Some(Key::Esc | Key::Enter) => oracle.prompt = None,
            Some(Key::Backspace) => {
                line.pop();
            }
            Some(Key::Char(c)) => line.push(c),
            _ => {}
        }
    }
    prop_assert_eq!(&after.prompt, &oracle.prompt, "after {:?}", key);
    // Typed into the prompt, a key clears no message: it hides them.
    if key.is_some()
        && before.prompt.is_some()
        && after.prompt.is_some()
        && before.messages.len() < MESSAGES
    {
        for message in &before.messages {
            prop_assert!(after.messages.contains(message), "{message:?} cleared");
        }
    }
    // No failed line is lost but by Esc or a quit.
    prop_assert_eq!(&after.failed_adds, &oracle.failed_adds);
    Ok(())
}

/// T20. Before [`prompted`], which holds the state's line to the
/// oracle's: a paste into the prompt extends the oracle's here.
fn pasted_in(
    before: &State,
    event: &Event,
    after: &State,
    commands: &[Command],
    oracle: &mut Oracle,
    depth: &mut Depth,
) -> Result<(), TestCaseError> {
    let Event::Paste(text) = event else {
        return Ok(());
    };
    prop_assert!(commands.is_empty(), "{commands:?} after {event:?}");
    // The oracle's own reading: the pieces between line breaks and control
    // characters, the empty ones gone, joined by one space.
    let line = text
        .split(|c: char| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}'))
        .filter(|piece| !piece.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    let mut want = before.clone();
    if before.quitting {
    } else if before.typing {
        depth.paste_filter += 1;
        want.clear_messages();
        let filter = &mut want.filters[before.focus as usize];
        if !line.is_empty() {
            filter.get_or_insert_with(String::new).push_str(&line);
        }
    } else if let Some(typed) = want.prompt.as_mut() {
        depth.paste_prompt += 1;
        typed.push_str(&line);
        if let Some(typed) = oracle.prompt.as_mut() {
            typed.push_str(&line);
        }
    }
    prop_assert_eq!(untouched(after), untouched(&want), "after {:?}", event);
    prop_assert_eq!(
        (after.pending_g, &after.pending_y),
        (want.pending_g, &want.pending_y)
    );
    // Only a filter changed moves a cursor: to stay on its item, or off
    // one it hides (T3).
    if !before.typing {
        prop_assert_eq!(&after.cursors, &before.cursors);
        prop_assert_eq!(&after.preview, &before.preview);
        if before.question.is_some() {
            depth.paste_question += 1;
        } else if before.prompt.is_none()
            && !before.quitting
            && before
                .cursor_item()
                .is_some_and(|(source, _)| source == Source::Chores)
        {
            depth.paste_on_chore += 1;
        }
    }
    Ok(())
}

/// Where a click lands, read off the frame the state drew.
#[derive(Debug)]
enum Drawn {
    /// A list panel's box, and the item on the row clicked inside it.
    Panel(Panel, Option<ItemKey>),
    /// A tab's label in the Talks or the Briefs title, and whether it is
    /// cut.
    Tab {
        tab: Source,
        cut: bool,
    },
    Preview,
    /// Outside every box, with all four found.
    Nothing,
    /// A box was not found whole (a screen too small for it): not judged.
    Unknown,
}

/// The pane drawn under a click, by the boxes in the frame: each found by
/// its title (`╭─[1]`, the jump key the view writes) and its corners, not
/// by the state's areas. The row inside a list panel's box is the drawn
/// line: the panel's rows from its offset, as the view draws them.
fn drawn_hit(state: &State, column: u16, row: u16) -> Drawn {
    let mut terminal = Terminal::new(TestBackend::new(state.width, state.height)).unwrap();
    terminal.draw(|frame| view::draw(frame, state)).unwrap();
    let buffer = terminal.backend().buffer();
    let (width, height) = (state.width, state.height);
    let cell = |x: u16, y: u16| buffer[(x, y)].symbol().to_owned();
    // The box titled `[key]`: its top-left and bottom-right corners.
    let find = |key: char| -> Option<(u16, u16, u16, u16)> {
        let title = ["╭", "─", "[", &key.to_string(), "]"];
        for y in 0..height {
            for x in 0..width.saturating_sub(4) {
                if (0..5).all(|i| cell(x + i, y) == title[usize::from(i)]) {
                    let right = (x + 1..width).find(|&x| cell(x, y) == "╮")?;
                    // Its own bottom corner, the next corner down the
                    // column; when that is another box's top, this box is
                    // one row, cut to its top border (a screen too low for
                    // more), and ends on its own row.
                    let below = (y + 1..height).find(|&y| matches!(cell(x, y).as_str(), "╰" | "╭"));
                    let bottom = match below {
                        Some(below) if cell(x, below) == "╰" => below,
                        Some(_) => y,
                        None => return None,
                    };
                    return Some((x, y, right, bottom));
                }
            }
        }
        None
    };
    let boxes = ['1', '2', '3', '4', '0'].map(find);
    // The labels of a title with tabs (Talks, Briefs), read off its top
    // border: after `╭─[n]─`, up to the run of `─` before the corner or to
    // the filter's `  /`, parted by ` - `; each the whole label or a prefix
    // of it, which a cut title leaves.
    let titled: [(usize, &[(Source, &str)]); 2] = [
        (
            0,
            &[
                (Source::OpenTalks, "Talks ("),
                (Source::FiledTalks, "Filed"),
            ],
        ),
        (
            1,
            &[
                (Source::OpenBriefs, "Briefs ("),
                (Source::ParkedBriefs, "Parked ("),
                (Source::FiledBriefs, "Filed"),
            ],
        ),
    ];
    for (at, labels) in titled {
        let Some((left, top, right, _)) = boxes[at] else {
            continue;
        };
        if row != top || column <= left || column >= right {
            continue;
        }
        let cells: Vec<String> = (left + 6..right).map(|x| cell(x, top)).collect();
        let mut text: String = cells.concat();
        if let Some(filter) = text.find("  /") {
            text.truncate(filter);
        }
        let text = text.trim_end_matches('─');
        let mut x = left + 6;
        for (at, part) in text.split(" - ").enumerate() {
            let width = u16::try_from(part.chars().count()).unwrap();
            // The label in the part: up to its count's `)` or to `Filed`'s
            // end, or all of it when the cut falls inside; what follows (a
            // cut separator's ` -`, the filter's spaces) is none.
            let (label, whole) = match part.find(')') {
                Some(close) => (&part[..=close], true),
                None if part.starts_with("Filed") => ("Filed", true),
                None => (part, false),
            };
            let label_width = u16::try_from(label.chars().count()).unwrap();
            if let Some((tab, name)) = labels.get(at)
                && !label.is_empty()
                && (label.starts_with(name) || name.starts_with(label))
                && (x..x + label_width).contains(&column)
            {
                return Drawn::Tab {
                    tab: *tab,
                    cut: !whole,
                };
            }
            x += width + 3;
        }
    }
    let inside = |(left, top, right, bottom): (u16, u16, u16, u16)| {
        (left..=right).contains(&column) && (top..=bottom).contains(&row)
    };
    for (panel, found) in Panel::ALL.into_iter().zip(boxes) {
        if let Some(found @ (left, top, right, bottom)) = found
            && inside(found)
        {
            let item = (column > left && column < right && row > top && row < bottom)
                .then(|| {
                    let source = state.source_of(panel);
                    let line = state.offset(source) + usize::from(row - top - 1);
                    state.rows(source).into_iter().nth(line)?.key
                })
                .flatten();
            return Drawn::Panel(panel, item);
        }
    }
    match boxes[4] {
        Some(found) if inside(found) => Drawn::Preview,
        _ if boxes.iter().all(Option::is_some) => Drawn::Nothing,
        _ => Drawn::Unknown,
    }
}

fn config(cases: u32) -> Config {
    // `PROPTEST_CASES` wins, as it does for `proptest!` tests.
    let cases = if std::env::var_os("PROPTEST_CASES").is_some() {
        Config::default().cases
    } else {
        cases
    };
    Config {
        cases,
        max_shrink_iters: 1024,
        source_file: Some(file!()),
        failure_persistence: Some(Box::new(FileFailurePersistence::Direct(
            "proptest-regressions/tui.txt",
        ))),
        ..Config::default()
    }
}

fn report(result: Result<(), TestError<(Files, Vec<Step>)>>) {
    if let Err(error) = result {
        panic!("{error}");
    }
}

// Both property runs below take well over the 5 s the owner set for the
// plain `cargo test` (2026-12-03), so they are ignored there and run by
// `--include-ignored`, before a push (CLAUDE.md). Fewer cases
// instead would read as checked and prove little.
#[test]
#[ignore = "slow: runs before a push, see CLAUDE.md"]
fn every_trace_keeps_the_invariants() {
    let mut runner = TestRunner::new(config(256));
    report(runner.run(&trace(), |(first, steps)| {
        run_trace(&first, &steps).map(drop)
    }));
}

/// A trace that never reaches a mechanism proves nothing about it: a fixed
/// seed, and every mechanism has to come up.
#[test]
#[ignore = "slow: runs before a push, see CLAUDE.md"]
fn the_traces_get_deep() {
    let depth = RefCell::new(Depth::default());
    let mut runner = TestRunner::new_with_rng(
        Config {
            failure_persistence: None,
            ..config(64)
        },
        TestRng::deterministic_rng(RngAlgorithm::ChaCha),
    );
    report(runner.run(&trace(), |(first, steps)| {
        depth.borrow_mut().add(run_trace(&first, &steps)?);
        Ok(())
    }));
    let depth = depth.into_inner();
    let reached = [
        ("steps", depth.steps > 64 * 30),
        ("kept_on_moved_item", depth.kept_on_moved_item > 0),
        ("item_gone", depth.item_gone > 0),
        ("relabelled", depth.relabelled > 0),
        ("on_duplicate", depth.on_duplicate > 0),
        ("esc_typing", depth.esc_typing > 0),
        ("esc_question", depth.esc_question > 0),
        ("esc_help", depth.esc_help > 0),
        ("esc_preview", depth.esc_preview > 0),
        ("esc_preview_filtered", depth.esc_preview_filtered > 0),
        ("esc_help_over_preview", depth.esc_help_over_preview > 0),
        ("esc_filter", depth.esc_filter > 0),
        ("esc_nothing", depth.esc_nothing > 0),
        ("filtered", depth.filtered > 0),
        ("fetches", depth.fetches > 0),
        ("busy", depth.busy > 0),
        ("fetch_failed", depth.fetch_failed > 0),
        ("preview_scrolled", depth.preview_scrolled > 0),
        ("panel_scrolled", depth.panel_scrolled > 0),
        ("filed_tab", depth.filed_tab > 0),
        ("quits", depth.quits > 0),
        ("asked", depth.asked > 0),
        ("confirmed", depth.confirmed > 0),
        ("declined", depth.declined > 0),
        ("edits", depth.edits > 0),
        ("edits_waited", depth.edits_waited > 0),
        ("edit_called_off", depth.edit_called_off > 0),
        ("yanks", depth.yanks > 0),
        ("whole_yanks", depth.whole_yanks > 0),
        ("syncs", depth.syncs > 0),
        ("wrote_ok", depth.wrote_ok > 0),
        ("wrote_failed", depth.wrote_failed > 0),
        ("quit_waited", depth.quit_waited > 0),
        ("quit_after_writes", depth.quit_after_writes > 0),
        ("quit_forced", depth.quit_forced > 0),
        ("click_focused", depth.click_focused > 0),
        ("click_selected", depth.click_selected > 0),
        ("click_previewed", depth.click_previewed > 0),
        ("tab_clicked", depth.tab_clicked > 0),
        ("tab_clicked_cut", depth.tab_clicked_cut > 0),
        ("mouse_waited", depth.mouse_waited > 0),
        ("wheeled", depth.wheeled > 0),
        ("upper_jk", depth.upper_jk > 0),
        ("firsts", depth.firsts > 0),
        ("first_refused", depth.first_refused > 0),
        ("released", depth.released > 0),
        ("on_talk", depth.on_talk > 0),
        ("on_filed_talk", depth.on_filed_talk > 0),
        ("talk_tab_clicked", depth.talk_tab_clicked > 0),
        ("on_talk_no_write", depth.on_talk_no_write > 0),
        ("talk_edits", depth.talk_edits > 0),
        ("talk_yanks", depth.talk_yanks > 0),
        ("write_key_on_talk", depth.write_key_on_talk > 0),
        ("self_syncs", depth.self_syncs > 0),
        ("quit_synced", depth.quit_synced > 0),
        ("self_sync_held", depth.self_sync_held > 0),
        ("kept_through_key", depth.kept_through_key > 0),
        ("counts_asked", depth.counts_asked > 0),
        ("kept_note_through_key", depth.kept_note_through_key > 0),
        ("hidden_while_busy", depth.hidden_while_busy > 0),
        ("unhidden_by_error", depth.unhidden_by_error > 0),
        ("adds", depth.adds > 0),
        ("add_reopened", depth.add_reopened > 0),
        ("add_ok_beside_add", depth.add_ok_beside_add > 0),
        ("add_failed_beside_add", depth.add_failed_beside_add > 0),
        ("add_failed_while_typing", depth.add_failed_while_typing > 0),
        ("esc_prompt", depth.esc_prompt > 0),
        ("paste_prompt", depth.paste_prompt > 0),
        ("paste_filter", depth.paste_filter > 0),
        ("paste_on_chore", depth.paste_on_chore > 0),
        ("paste_question", depth.paste_question > 0),
    ];
    let missed: Vec<&str> = reached
        .iter()
        .filter(|(_, reached)| !reached)
        .map(|(name, _)| *name)
        .collect();
    assert!(missed.is_empty(), "not reached: {missed:?} in {depth:?}");
}

/// Where the focus is after each key, and whether in the preview.
fn focus_along(keys: &[Key]) -> Vec<(Panel, bool)> {
    focus_along_in(
        &Files {
            talks: Vec::new(),
            open: vec![(1, None, 1)],
            parked: Vec::new(),
            filed: Vec::new(),
            chores: vec![(0, 1, 0)],
            backlog: vec![(0, 1, 0)],
        },
        keys,
    )
}

fn focus_along_in(files: &Files, keys: &[Key]) -> Vec<(Panel, bool)> {
    let (mut state, _) = start(files, 1_000_000).unwrap();
    let mut seen = Vec::new();
    for key in keys {
        state = state.step(Event::Key(*key)).0;
        seen.push((state.focus(), state.in_preview()));
    }
    seen
}

#[test]
fn shift_tab_walks_the_panels_backwards() {
    assert_eq!(
        focus_along(&[Key::BackTab, Key::BackTab, Key::BackTab, Key::BackTab]),
        [
            (Panel::Backlog, false),
            (Panel::Chores, false),
            (Panel::Briefs, false),
            (Panel::Talks, false),
        ]
    );
}

/// Unlike `h`, which only leaves the preview, Shift-Tab goes on: it mirrors
/// Tab.
#[test]
fn shift_tab_leaves_the_preview_for_the_previous_panel() {
    assert_eq!(
        focus_along(&[Key::Char('3'), Key::Enter, Key::BackTab]),
        [
            (Panel::Chores, false),
            (Panel::Chores, true),
            (Panel::Briefs, false),
        ]
    );
}

/// `0` is Enter's twin: into the preview from each panel, with an item
/// under the cursor.
#[test]
fn zero_enters_the_preview_from_each_panel() {
    use Key::Char;
    assert_eq!(
        focus_along(&[
            Char('2'),
            Char('0'),
            Char('3'),
            Char('0'),
            Char('4'),
            Char('0')
        ]),
        [
            (Panel::Briefs, false),
            (Panel::Briefs, true),
            (Panel::Chores, false),
            (Panel::Chores, true),
            (Panel::Backlog, false),
            (Panel::Backlog, true),
        ]
    );
}

/// Without an item under the cursor `0` does nothing, as Enter: an empty
/// panel. In the preview it does nothing either.
#[test]
fn zero_needs_an_item_and_does_nothing_in_the_preview() {
    use Key::Char;
    let files = Files {
        talks: Vec::new(),
        open: vec![(1, None, 1)],
        parked: Vec::new(),
        filed: Vec::new(),
        chores: Vec::new(),
        backlog: Vec::new(),
    };
    assert_eq!(
        focus_along_in(&files, &[Char('3'), Char('0'), Char('4'), Char('0')]),
        [
            (Panel::Chores, false),
            (Panel::Chores, false),
            (Panel::Backlog, false),
            (Panel::Backlog, false),
        ]
    );
    // Talks, where it starts, is empty here.
    assert_eq!(
        focus_along(&[Char('0'), Char('2'), Char('0'), Char('0')]),
        [
            (Panel::Talks, false),
            (Panel::Briefs, false),
            (Panel::Briefs, true),
            (Panel::Briefs, true)
        ]
    );
}

/// While a filter is typed, `0` is filter text.
#[test]
fn zero_typed_into_a_filter_is_filter_text() {
    let files = Files {
        talks: Vec::new(),
        open: vec![(1, None, 1)],
        parked: Vec::new(),
        filed: Vec::new(),
        chores: Vec::new(),
        backlog: Vec::new(),
    };
    let (state, _) = start(&files, 1_000_000).unwrap();
    // On Briefs, with an item under the cursor, where `0` would enter the
    // preview if it were not filter text.
    let state = [
        Key::Char('2'),
        Key::Char('/'),
        Key::Char('1'),
        Key::Char('0'),
    ]
    .into_iter()
    .fold(state, |state, key| state.step(Event::Key(key)).0);
    assert_eq!(state.filter(Panel::Briefs), Some("10"));
    assert!(!state.in_preview());
}

/// The yanks each key gives, on a board with brief 1 and two chores: c1,
/// and c2 without a check; from the Briefs focus (`2`).
fn yanks_along(keys: &[Key]) -> Vec<Vec<String>> {
    let files = Files {
        talks: Vec::new(),
        open: vec![(1, Some(Status::Queued), 0)],
        parked: Vec::new(),
        filed: Vec::new(),
        chores: vec![(0, 1, 0), (0, 2, 2)],
        backlog: Vec::new(),
    };
    let (state, _) = start(&files, 1_000_000).unwrap();
    let mut state = state.step(Event::Key(Key::Char('2'))).0;
    let mut seen = Vec::new();
    for key in keys {
        let commands;
        (state, commands) = state.step(Event::Key(*key));
        seen.push(
            commands
                .into_iter()
                .filter_map(|command| match command {
                    Command::Yank(text) => Some(text),
                    _ => None,
                })
                .collect(),
        );
    }
    seen
}

/// `y` the id at once; a `y` as the very next key the whole item, a third
/// the id again; any key between starts over.
#[test]
fn yy_yanks_the_whole_item_and_y_still_the_id() {
    use Key::Char;
    let whole = "id: 1\nstatus: queued\n\n# Brief 1\n## Task\n".to_owned();
    let id = "1".to_owned();
    assert_eq!(
        yanks_along(&[Char('y'), Char('y'), Char('y')]),
        [vec![id.clone()], vec![whole.clone()], vec![id.clone()]]
    );
    assert_eq!(
        yanks_along(&[Char('y'), Char('j'), Char('y')]),
        [vec![id.clone()], vec![], vec![id.clone()]]
    );
    assert_eq!(
        yanks_along(&[Char('y'), Key::Esc, Char('y'), Char('Y'), Char('y')]),
        [
            vec![id.clone()],
            vec![],
            vec![id.clone()],
            vec!["1 queued s1".to_owned()],
            vec![id]
        ]
    );
    // A chore: its id, then what `show` prints.
    assert_eq!(
        yanks_along(&[
            Char('3'),
            Char('y'),
            Char('y'),
            Char('j'),
            Char('y'),
            Char('y')
        ]),
        [
            vec![],
            vec!["c1".to_owned()],
            vec!["c1 chore v0. Check: it is done\n".to_owned()],
            vec![],
            vec!["c2".to_owned()],
            vec!["c2 chore v2\n".to_owned()],
        ]
    );
}

/// The shrunk case of a random trace: an edit waited for on a filed brief
/// whose number an open brief has too (lint reports it), and the load
/// after the write has the filed file gone. T11: the editor does not open
/// on the other file of that number.
#[test]
fn a_waited_edit_of_a_filed_brief_does_not_open_its_namesake() {
    use Key::Char;
    let files = Files {
        talks: Vec::new(),
        open: vec![(1, Some(Status::Queued), 0)],
        parked: Vec::new(),
        filed: vec![(1, 0)],
        chores: Vec::new(),
        backlog: Vec::new(),
    };
    let key = |c| Step::Key(Char(c));
    let mut steps = vec![
        key('2'),
        key('r'),
        key('e'),
        Step::Wrote(false),
        Step::LoadSame,
        Step::Edited(0),
    ];
    // `l` from Backlog wraps to Talks, then to Briefs.
    steps.extend(['3', 'j', '4', 'l', 'l', '[', '2', 'r', 'e'].map(key));
    steps.extend([
        Step::Wrote(false),
        Step::LoadSame,
        Step::Edited(0),
        Step::Wrote(false),
        Step::Load(Files {
            talks: Vec::new(),
            open: vec![(1, Some(Status::Draft), 0)],
            parked: Vec::new(),
            filed: Vec::new(),
            chores: Vec::new(),
            backlog: Vec::new(),
        }),
    ]);
    if let Err(error) = run_trace(&files, &steps) {
        panic!("{error}");
    }
}

/// An unpushed brief whose number an open brief has too: `e` on it while a
/// write is out, then it is pushed and moves to Filed, renumbered there
/// (`nth` 0). The editor still opens on its file.
#[test]
fn a_waited_edit_follows_its_brief_s_file_into_the_other_tab() {
    use Key::Char;
    let files = Files {
        talks: Vec::new(),
        open: vec![(1, Some(Status::Started), 0)],
        parked: Vec::new(),
        filed: vec![(1, 0)],
        chores: Vec::new(),
        backlog: Vec::new(),
    };
    let steps = [
        Step::Unpushed(Some(vec![1])),
        Step::Key(Char('2')),
        Step::Key(Char('j')),
        Step::Key(Char('r')),
        Step::Key(Char('e')),
        Step::Tick(61),
        Step::Unpushed(Some(Vec::new())),
        Step::Wrote(true),
        Step::LoadSame,
    ];
    let depth = match run_trace(&files, &steps) {
        Ok(depth) => depth,
        Err(error) => panic!("{error}"),
    };
    assert_eq!((depth.edits_waited, depth.edits), (1, 1), "{depth:?}");
}

/// The shrunk case of a random trace: on a screen so low that Briefs is
/// one row, only its top border is drawn, and a click on Chores' top edge
/// is Chores', not Briefs' read off the corner of the box below.
#[test]
fn a_click_below_a_box_cut_to_one_row_is_the_next_box_s() {
    let empty = Files {
        talks: Vec::new(),
        open: Vec::new(),
        parked: Vec::new(),
        filed: Vec::new(),
        chores: Vec::new(),
        backlog: Vec::new(),
    };
    let steps = [
        Step::Resize(20, 8),
        Step::Load(Files {
            talks: Vec::new(),
            chores: vec![(0, 1, 0)],
            backlog: vec![(0, 1, 0)],
            ..empty.clone()
        }),
        Step::Mouse(Mouse::Click { column: 0, row: 1 }),
    ];
    let depth = match run_trace(&empty, &steps) {
        Ok(depth) => depth,
        Err(error) => panic!("{error}"),
    };
    // Judged, from Briefs to Chores: not left unknown.
    assert_eq!(depth.click_focused, 1, "{depth:?}");
}

/// `e` on an open talk while a write is out; the planner files it
/// meanwhile, so the load after the write has it in `talks/done/`. The
/// editor opens on that file: the talk `e` was pressed on, by its id.
#[test]
fn a_waited_edit_follows_its_talk_into_filed() {
    use Key::Char;
    let files = Files {
        talks: vec![(7, 1, 30)],
        open: Vec::new(),
        parked: Vec::new(),
        filed: Vec::new(),
        chores: Vec::new(),
        backlog: Vec::new(),
    };
    let steps = [
        Step::Key(Char('1')),
        Step::Key(Char('r')),
        Step::Key(Char('e')),
        Step::Wrote(true),
        Step::Load(Files {
            talks: vec![(7, 2, 0)],
            ..files.clone()
        }),
    ];
    let depth = match run_trace(&files, &steps) {
        Ok(depth) => depth,
        Err(error) => panic!("{error}"),
    };
    assert_eq!(
        (depth.edits_waited, depth.talk_followed),
        (1, 1),
        "{depth:?}"
    );
}

/// The TUI opens with the focus on Talks (owner, 2026-12-01: "yes focus
/// on Talks"), with talks open and without any.
#[test]
fn the_focus_starts_on_talks() {
    let none = Files {
        talks: Vec::new(),
        open: vec![(1, Some(Status::Queued), 0)],
        parked: Vec::new(),
        filed: Vec::new(),
        chores: Vec::new(),
        backlog: Vec::new(),
    };
    let some = Files {
        talks: vec![(7, 1, 30)],
        ..none.clone()
    };
    for files in [&none, &some] {
        let (state, _) = start(files, 1_000_000).unwrap();
        assert_eq!((state.focus(), state.in_preview()), (Panel::Talks, false));
        assert_eq!(state.source(), Source::OpenTalks);
    }
    let (state, _) = State::new(Data::empty(shop()), 160, 40, stamp(1_000_000));
    assert_eq!(state.focus(), Panel::Talks);
}

/// Chores on the Chores panel, `c1` to `c3`, for the owed sync's cases.
fn three_chores() -> Files {
    Files {
        talks: Vec::new(),
        open: Vec::new(),
        parked: Vec::new(),
        filed: Vec::new(),
        chores: vec![(0, 1, 0), (0, 2, 0), (0, 3, 0)],
        backlog: Vec::new(),
    }
}

/// A `d`, its answer, and then only ticks: exactly one sync, sent by the
/// TUI itself once the quiet has passed; no fetch before the minute.
#[test]
fn a_done_then_quiet_sends_one_sync() {
    use Key::Char;
    let mut steps = vec![
        Step::Answer(Answer::Ran {
            ok: true,
            counts: None,
        }),
        Step::Key(Char('3')),
        Step::Key(Char('d')),
        Step::Key(Char('y')),
        Step::Wrote(true),
    ];
    steps.extend((0..40).map(|_| Step::Tick(1)));
    let depth = match run_trace(&three_chores(), &steps) {
        Ok(depth) => depth,
        Err(error) => panic!("{error}"),
    };
    assert_eq!((depth.self_syncs, depth.fetches), (1, 0), "{depth:?}");
}

/// Three chores checked off less than the quiet apart: one sync, after the
/// last of them, by the times the ticks carry.
#[test]
fn a_burst_sends_one_sync_after_the_last() {
    let (mut state, _) = start(&three_chores(), 1_000_000).unwrap();
    let mut now = 1_000_000;
    let mut sent = Vec::new();
    let step = |state: State, event: Event, now: u64, sent: &mut Vec<u64>| {
        let (state, commands) = state.step(event);
        for command in &commands {
            if let Command::Run(Action::Sync, _) = command {
                sent.push(now);
            }
        }
        (state, commands)
    };
    state = step(state, Event::Key(Key::Char('3')), now, &mut sent).0;
    let mut last = now;
    for chore in 0..3 {
        if chore > 0 {
            state = step(state, Event::Key(Key::Char('j')), now, &mut sent).0;
        }
        state = step(state, Event::Key(Key::Char('d')), now, &mut sent).0;
        let (after, commands) = step(state, Event::Key(Key::Char('y')), now, &mut sent);
        let Some(Command::Run(action, Reach::Clone)) = commands.first().cloned() else {
            panic!("{commands:?}");
        };
        last = now;
        state = step(after, Event::Ran(action, Ok(String::new())), now, &mut sent).0;
        for _ in 0..SYNC_AFTER - 3 {
            now += 1;
            state = step(state, Event::Tick(stamp(now)), now, &mut sent).0;
        }
    }
    for _ in 0..20 {
        now += 1;
        state = step(state, Event::Tick(stamp(now)), now, &mut sent).0;
    }
    assert_eq!(sent, [last + SYNC_AFTER]);
}

/// A sync the TUI sent by itself fails; its error stays through keys and
/// a click, and goes with the next sync's answer (here `r`'s), at the key
/// after it.
#[test]
fn a_self_sent_sync_s_error_stays_until_the_next_sync() {
    use Key::Char;
    let (state, _) = start(&three_chores(), 1_000_000).unwrap();
    let mut state = state;
    for key in ['3', 'd', 'y'] {
        state = state.step(Event::Key(Key::Char(key))).0;
    }
    let done = Action::Done(ChoreId::new(1).unwrap());
    state = state.step(Event::Ran(done, Ok(String::new()))).0;
    let (state, commands) = state.step(Event::Tick(stamp(1_000_000 + SYNC_AFTER)));
    assert!(commands.contains(&Command::Run(Action::Sync, Reach::Remote)));
    let (mut state, _) = state.step(Event::Ran(Action::Sync, Err("no remote".to_owned())));
    let shown = |state: &State| state.messages().iter().any(|m| m.text == "no remote");
    for event in [
        Event::Key(Char('j')),
        Event::Mouse(Mouse::WheelDown),
        Event::Key(Char('k')),
    ] {
        state = state.step(event).0;
        assert!(shown(&state));
    }
    state = state.step(Event::Key(Char('r'))).0;
    assert!(shown(&state));
    state = state
        .step(Event::Ran(Action::Sync, Ok("synced".to_owned())))
        .0;
    assert!(shown(&state));
    state = state.step(Event::Key(Char('j'))).0;
    assert!(!shown(&state));
}
