//! The state, drawn. Reads the state only: what is where is decided in
//! `layout.rs`, with the state.

use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Clear, Paragraph};

use super::layout::{self, inner_height};
use super::state::{Panel, Row, RowStatus, Source, State};
use crate::board::Shown;
use crate::brief::Status;
use crate::talk::TalkStatus;

const HELP: [(&str, &str); 23] = [
    ("j k", "down, up"),
    ("wheel", "down, up, as j k"),
    ("gg G", "first, last"),
    ("ctrl-d ctrl-u", "half a page down, up"),
    ("1 2 3 4", "Talks, Briefs, Chores, Backlog"),
    ("h l S-Tab Tab", "previous, next panel"),
    ("click", "focus the pane, select the row or the tab clicked"),
    ("[ ]", "the tabs: Talks, Filed; Briefs, Parked, Filed"),
    ("0 Enter", "into the preview, to scroll; h back"),
    ("/", "filter the panel: Enter keeps it, Esc clears it"),
    ("d", "done: delete the chore, asked first (y/n)"),
    ("x", "drop: delete the backlog item, asked first (y/n)"),
    ("F", "put the queued brief first in the queue"),
    ("Q", "queue the parked brief, asked first (y/n)"),
    ("e", "edit the talk, the brief or the item in $EDITOR"),
    ("r", "sync: commit hand edits, fetch, push"),
    ("a", "add a talk: a line, Enter; Esc drops it"),
    ("y Y yy", "yank the id, the line, the whole item"),
    (
        "Esc",
        "leave the preview, close help, answer no, clear the filter, drop the talk typed",
    ),
    ("?", "help"),
    ("q", "quit, once the writes are done; q again: now"),
    ("", "The board redraws when its files change."),
    ("", "A write runs in the background, one at a time."),
];

pub(crate) fn draw(frame: &mut Frame, state: &State) {
    let screen = frame.area();
    let areas = state.areas();
    for panel in Panel::ALL {
        draw_panel(frame, state, panel, areas.panel(panel).intersection(screen));
    }
    draw_preview(frame, state, areas.preview.intersection(screen));
    draw_status(frame, state, areas.status.intersection(screen));
    if state.help() {
        let body = Rect::new(0, 0, screen.width, areas.status.y).intersection(screen);
        draw_help(frame, body);
    }
}

fn border(focused: bool) -> Style {
    if focused {
        Style::new().fg(Color::Green)
    } else {
        Style::new()
    }
}

/// Every block's frame: rounded, as LazyGit draws its panels.
fn block(focused: bool) -> Block<'static> {
    Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(border(focused))
}

// Colours are the terminal's 16 named ones only, never RGB or indexed: the
// user's terminal theme decides what they look like, so the board reads on
// a light and a dark theme alike (SPEC.md, TUI).

/// An item's id, in its panel and in the preview's title. Green is focus,
/// yellow the filter, red an error.
pub(super) fn id_style() -> Style {
    Style::new().fg(Color::Cyan)
}

/// A brief's or a talk's status, by what it asks of the user: blocked is
/// the worker idle on a question; unpushed waits for the owner's push and
/// an asked talk for the owner's answer, the rows that ask something of
/// them, both yellow. Reported asks nothing of the owner: it waits for the
/// planner's read, which files it (SPEC.md, TUI).
fn status_style(status: RowStatus) -> Style {
    match status {
        RowStatus::Brief(Shown::Status(Status::Blocked)) => Style::new().fg(Color::Red),
        RowStatus::Brief(Shown::Status(Status::Started)) => Style::new().fg(Color::Green),
        RowStatus::Brief(Shown::Unpushed) | RowStatus::Talk(TalkStatus::Asked) => {
            Style::new().fg(Color::Yellow)
        }
        RowStatus::Brief(Shown::Status(Status::Draft)) => Style::new().add_modifier(Modifier::DIM),
        RowStatus::Brief(Shown::Status(
            Status::Reported | Status::Queued | Status::Filed | Status::Parked,
        ))
        | RowStatus::Talk(TalkStatus::Discussing | TalkStatus::Filed) => Style::new(),
    }
}

/// The `─[1]─` a title starts with: the key that gives the block the keys,
/// green when it has them. One function for the panels and the preview, so
/// the four cannot drift.
fn key_span(key: &str, focused: bool) -> Span<'static> {
    Span::styled(layout::key_text(key), border(focused))
}

/// A panel's title as LazyGit draws it: `─[1]─Briefs (3) - Parked (2) -
/// Filed`, the jump key in brackets, then the tabs, each with the number of
/// items it lists (`(3/10)` under a filter: matches of all); the panel's
/// name is its first tab. The tab shown is bold, and green with the border
/// when the panel has the focus, its count with it.
///
/// Filed has no count (owner, 2026-11-26: "Maybe skip Filed as it isn't
/// really actionable"). Matches of all rather than the matches alone: a
/// bare `(3)` would read as three left.
fn panel_title(state: &State, panel: Panel, focused: bool) -> Line<'static> {
    // The block draws its title in the border's style; plain is said
    // outright, or a focused panel's whole title would be green.
    let plain = Style::new().fg(Color::Reset);
    let mut title = vec![key_span(panel.key(), focused)];
    for (at, (text, tab)) in state.title_tabs(panel).into_iter().enumerate() {
        if at > 0 {
            title.push(Span::styled(layout::TAB_SEPARATOR, plain));
        }
        let shown = tab.is_none_or(|tab| state.source_of(panel) == tab);
        title.push(if shown {
            Span::styled(
                text,
                plain.patch(border(focused)).add_modifier(Modifier::BOLD),
            )
        } else {
            Span::styled(text, plain)
        });
    }
    if let Some(filter) = state.filter(panel) {
        let typing = state.typing() && state.focus() == panel;
        title.push(Span::styled(
            format!("  /{filter}{}", if typing { "▏" } else { "" }),
            Style::new().fg(Color::Yellow),
        ));
    }
    Line::from(title)
}

/// A row's text in spans: its id cyan, and an open brief's or talk's
/// status in its colour. Both are found from what the row knows (its key,
/// its status), not read off the text; a filed one's status stays plain.
fn row_spans(row: &Row, source: Source) -> Vec<Span<'static>> {
    // What the row still waits on, dim: it says why a brief is not taken,
    // and is not what the eye looks up.
    let waits = &row.text[row.dim_from..];
    let mut spans = line_spans(row, source, &row.text[..row.dim_from]);
    if !waits.is_empty() {
        spans.push(Span::styled(
            waits.to_owned(),
            Style::new().add_modifier(Modifier::DIM),
        ));
    }
    spans
}

/// The row's text before its `  after <id>`: its id cyan, and an open
/// brief's status in its colour.
fn line_spans(row: &Row, source: Source, text: &str) -> Vec<Span<'static>> {
    let lead = text.len() - text.trim_start_matches(' ').len();
    let Some(id) = row.id_text(source).filter(|id| {
        text[lead..]
            .strip_prefix(id.as_str())
            .is_some_and(|after| after.is_empty() || after.starts_with(' '))
    }) else {
        return vec![Span::raw(text.to_owned())];
    };
    let mut rest = &text[lead + id.len()..];
    let mut spans = vec![
        Span::raw(text[..lead].to_owned()),
        Span::styled(id, id_style()),
    ];
    if let Some(status) = row
        .status
        .filter(|_| matches!(source, Source::OpenBriefs | Source::OpenTalks))
        && let Some(after) = rest
            .strip_prefix(' ')
            .and_then(|after| after.strip_prefix(status.as_str()))
    {
        spans.push(Span::raw(" "));
        spans.push(Span::styled(status.as_str(), status_style(status)));
        rest = after;
    }
    spans.push(Span::raw(rest.to_owned()));
    spans
}

fn draw_panel(frame: &mut Frame, state: &State, panel: Panel, area: Rect) {
    let focused = state.focus() == panel && !state.in_preview();
    let source = state.source_of(panel);
    let block = block(focused).title(panel_title(state, panel, focused));
    let width = usize::from(layout::inner_width(area));
    let rows = state.rows(source);
    let cursor = state.cursor_row(source);
    let now = state.now();
    let lines: Vec<Line> = if rows.is_empty() {
        let empty = match (source, state.filter(panel)) {
            (_, Some(filter)) if !filter.is_empty() => "nothing matches",
            (Source::OpenTalks, _) => "no open talks",
            (Source::FiledTalks, _) => "no filed talks",
            (Source::OpenBriefs, _) => "no open briefs",
            (Source::ParkedBriefs, _) => "no parked briefs",
            (Source::FiledBriefs, _) => "no filed briefs",
            (Source::Chores, _) => "no chores",
            (Source::Backlog, _) => "no backlog items",
        };
        vec![Line::styled(
            format!(" {empty}"),
            Style::new().add_modifier(Modifier::DIM),
        )]
    } else {
        rows.iter()
            .enumerate()
            .skip(state.offset(source))
            .take(inner_height(area))
            .map(|(at, row)| {
                let marker = if cursor == Some(at) { "▶" } else { " " };
                let mut spans = vec![Span::raw(marker)];
                spans.extend(row_spans(row, source));
                if let Some(since) = row.since {
                    let age = age(now.unix().saturating_sub(since.unix()));
                    let used = Line::from(spans.clone()).width() + age.chars().count();
                    spans.push(Span::raw(" ".repeat(width.saturating_sub(used).max(2))));
                    spans.push(Span::styled(age, Style::new().add_modifier(Modifier::DIM)));
                }
                // On the cursor's row the id and status keep their colour
                // inside the reverse video, as LazyGit's selected line does.
                let style = if row.key.is_none() {
                    Style::new().add_modifier(Modifier::BOLD)
                } else if cursor == Some(at) && focused {
                    Style::new().add_modifier(Modifier::REVERSED)
                } else {
                    Style::new()
                };
                Line::from(spans).style(style)
            })
            .collect()
    };
    frame.render_widget(Paragraph::new(lines).block(block), area);
}

fn draw_preview(frame: &mut Frame, state: &State, area: Rect) {
    // The number names the pane, not its content: it shows with nothing to
    // preview too.
    let focused = state.in_preview();
    let block = block(focused);
    let Some(preview) = state.preview_content() else {
        frame.render_widget(block.title(key_span("0", focused)), area);
        return;
    };
    let scroll = u16::try_from(state.preview_scroll()).unwrap_or(u16::MAX);
    let paragraph = preview.paragraph().scroll((scroll, 0));
    let mut title = preview.title;
    title.spans.insert(0, key_span("0", focused));
    frame.render_widget(paragraph.block(block.title(title)), area);
}

/// How long, the way the status line says it: `<1m`, `42m`, `5h`, `3d`.
pub(crate) fn age(seconds: u64) -> String {
    match seconds {
        0..60 => "<1m".to_owned(),
        60..3_600 => format!("{}m", seconds / 60),
        3_600..86_400 => format!("{}h", seconds / 3_600),
        _ => format!("{}d", seconds / 86_400),
    }
}

fn draw_status(frame: &mut Frame, state: &State, area: Rect) {
    if let Some(line) = state.prompt() {
        draw_prompt(frame, line, area);
        return;
    }
    let now = state.now().unix();
    let sync = state.sync();
    let dot = || Span::raw(" · ");
    let mut left = vec![
        Span::raw(" "),
        Span::styled(
            state.data().project.to_string(),
            Style::new().add_modifier(Modifier::BOLD),
        ),
        dot(),
        Span::raw(match sync.fetched {
            Some(at) => format!("fetched {} ago", age(now.saturating_sub(at.unix()))),
            None => "not fetched yet".to_owned(),
        }),
    ];
    if let Some(counts) = sync.counts {
        if counts.unpushed > 0 {
            // `unsynced`, not `unpushed`: that word is the label of a brief
            // whose project commits wait for the owner's push; this is the
            // board-data clone, which `r` syncs.
            left.extend([dot(), Span::raw(format!("{} unsynced", counts.unpushed))]);
        }
        if counts.behind > 0 {
            left.extend([dot(), Span::raw(format!("{} behind", counts.behind))]);
        }
    }
    if let Some(brief) = state.in_flight() {
        let mut flight = format!("{} {}", brief.row.number, brief.row.status_word());
        if let Some(started) = brief.started {
            flight.push(' ');
            flight.push_str(&age(now.saturating_sub(started.unix())));
        }
        left.extend([dot(), Span::raw(flight)]);
    }
    let error = Style::new().fg(Color::Red);
    if let Some(why) = &sync.error {
        left.extend([dot(), Span::styled(format!("fetch failed: {why}"), error)]);
    }
    if let Some(why) = state.load_error() {
        left.extend([dot(), Span::styled(format!("cannot read: {why}"), error)]);
    }
    let writes = state.writes();
    if let Some(running) = writes.front() {
        let more = match writes.len() {
            1 => String::new(),
            n => format!(" (+{})", n - 1),
        };
        left.extend([dot(), Span::raw(format!("{running}…{more}"))]);
    }
    if state.quitting() {
        left.extend([
            dot(),
            Span::styled("quitting once the writes are done; q: now", error),
        ]);
    }
    for message in state.messages() {
        let style = if message.error {
            error
        } else {
            Style::new().fg(Color::Yellow)
        };
        left.extend([dot(), Span::styled(message.text.clone(), style)]);
    }
    if let Some(question) = state.question() {
        // The question goes where the hints were, so it is not cut for
        // what the line says before it.
        let ask = Line::styled(
            format!(" {} ", question.prompt()),
            Style::new().fg(Color::Yellow).add_modifier(Modifier::BOLD),
        );
        let width = ask.width().min(usize::from(area.width));
        let [left_area, ask_area] = Layout::horizontal([
            Constraint::Fill(1),
            Constraint::Length(u16::try_from(width).unwrap_or(u16::MAX)),
        ])
        .areas(area);
        frame.render_widget(Paragraph::new(Line::from(left)), left_area);
        frame.render_widget(Paragraph::new(ask), ask_area);
        return;
    }
    let hints = if state.typing() {
        "Enter keep  Esc clear "
    } else if state.help() {
        "Esc close  q quit "
    } else if state.in_preview() {
        "j/k scroll  h back  ? help "
    } else {
        match state.focus() {
            Panel::Talks | Panel::Briefs => "e edit  y yank  / filter  ? help ",
            Panel::Chores => "d done  e edit  y yank  ? help ",
            Panel::Backlog => "x drop  e edit  y yank  ? help ",
        }
    };
    let left = Line::from(left);
    // What the line says comes before the hints: an error is not cut for
    // them.
    let hints = Line::raw(hints);
    let hints_width = if left.width() + hints.width() <= usize::from(area.width) {
        hints.width()
    } else {
        0
    };
    let [left_area, hints_area] = Layout::horizontal([
        Constraint::Fill(1),
        Constraint::Length(u16::try_from(hints_width).unwrap_or(u16::MAX)),
    ])
    .areas(area);
    frame.render_widget(Paragraph::new(left), left_area);
    frame.render_widget(
        Paragraph::new(hints.style(Style::new().add_modifier(Modifier::DIM))),
        hints_area,
    );
}

/// `a`'s prompt, in place of the whole bottom line while it is typed: the
/// filter is typed in its panel's title, and there is no room there for a
/// talk's title. A line wider than the screen shows its end, so what is
/// being typed stays in sight.
fn draw_prompt(frame: &mut Frame, line: &str, area: Rect) {
    let label = " talk: ";
    let hints = "  Enter add  Esc drop ";
    let room = usize::from(area.width).saturating_sub(label.len() + 1);
    // By the cells drawn, not the chars: a wide char takes two.
    let mut shown = line;
    while Span::raw(shown).width() > room {
        let mut chars = shown.chars();
        chars.next();
        shown = chars.as_str();
    }
    let mut spans = vec![
        Span::styled(
            label,
            Style::new().fg(Color::Yellow).add_modifier(Modifier::BOLD),
        ),
        Span::raw(shown.to_owned()),
        Span::raw("▏"),
    ];
    if Line::from(spans.clone()).width() + hints.len() <= usize::from(area.width) {
        spans.push(Span::styled(
            hints,
            Style::new().add_modifier(Modifier::DIM),
        ));
    }
    frame.render_widget(Paragraph::new(Line::from(spans)), area);
}

fn draw_help(frame: &mut Frame, body: Rect) {
    let keys = HELP.iter().map(|(keys, _)| keys.len()).max().unwrap_or(0);
    let lines: Vec<Line> = HELP
        .iter()
        .map(|(key, what)| Line::raw(format!(" {key:<keys$}  {what}")))
        .collect();
    let width = lines.iter().map(Line::width).max().unwrap_or(0) + 3;
    let [area] = Layout::horizontal([Constraint::Length(u16::try_from(width).unwrap_or(u16::MAX))])
        .flex(ratatui::layout::Flex::Center)
        .areas(body);
    let [area] = Layout::vertical([Constraint::Length(
        u16::try_from(lines.len() + 2).unwrap_or(u16::MAX),
    )])
    .flex(ratatui::layout::Flex::Center)
    .areas(area);
    frame.render_widget(Clear, area);
    frame.render_widget(Paragraph::new(lines).block(block(true).title("Help")), area);
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use ratatui::Terminal;
    use ratatui::backend::TestBackend;

    use super::super::data::{BriefItem, Data, ListLine, TalkItem};
    use super::super::state::{Action, Command, Event, Key, Mouse, Question, Reach};
    use super::*;
    use crate::board::{BriefRow, ListRow, TalkRow};
    use crate::brief::{Stamp, Status};
    use crate::id::BriefId;
    use crate::id::TalkId;
    use crate::id::{ChoreId, ListKind};
    use crate::project::ProjectName;
    use crate::sync::{Counts, Fetched};

    const NOW: u64 = 1_800_000_000;

    fn brief(
        number: u32,
        status: Status,
        slug: &str,
        started: Option<u64>,
        body: &str,
    ) -> BriefItem {
        BriefItem::sample(
            &ProjectName::parse("shop").unwrap(),
            BriefRow {
                number: BriefId::new(number),
                status: Some(status),
                slug: slug.to_owned(),
                unpushed: false,
                queue: Default::default(),
                waits: None,
                light: false,
            },
            started.map(|at| Stamp::from_unix(at).unwrap()),
            format!("id: {number}\nstatus: {status}\n\n{body}").into_bytes(),
        )
    }

    /// A talk: asked `asked` minutes before NOW when given.
    fn talk(id: u32, status: TalkStatus, title: &str, asked: Option<u64>) -> TalkItem {
        let row = TalkRow {
            id: TalkId::new(id).unwrap(),
            status: Some(status),
            title: title.as_bytes().to_vec(),
            asked: asked.map(|minutes| Stamp::from_unix(NOW - minutes * 60).unwrap()),
            from: None,
        };
        TalkItem::sample(
            &ProjectName::parse("shop").unwrap(),
            row,
            format!(
                "id: t{id}\nstatus: {status}\n\n# {title}\n\n## Talk\n\n### x owner\n\nwords\n"
            )
            .into_bytes(),
        )
    }

    /// [`data`] with talks, in the order `board ls talks` gives.
    fn with_talks(talks: Vec<TalkItem>) -> Data {
        let (talks, filed_talks) = crate::board::arrange_talks(talks, |talk| &talk.row);
        Data {
            talks,
            filed_talks,
            ..data()
        }
    }

    /// The state of [`state`] on other data.
    fn state_of(data: Data, width: u16, height: u16) -> State {
        state(width, height).step(Event::Loaded(Box::new(data))).0
    }

    fn data() -> Data {
        Data {
            project: ProjectName::parse("shop").unwrap(),
            talks: Vec::new(),
            filed_talks: Vec::new(),
            open: vec![
                brief(
                    128,
                    Status::Started,
                    "some-slug",
                    Some(NOW - 42 * 60),
                    "# Title\n## Task\nThe task.\n## Report\n",
                ),
                brief(127, Status::Reported, "other-slug", None, "# Other\n"),
            ],
            parked: Vec::new(),
            filed: vec![brief(100, Status::Filed, "old", None, "# Old\n")],
            chores: ListLine::numbered(
                ListKind::Chores,
                vec![
                    ListRow::Group(b"deploy".to_vec()),
                    ListRow::Item(b"c12 Rotate the key. Check: the old one fails  (126)".to_vec()),
                ],
            ),
            backlog: ListLine::numbered(
                ListKind::Backlog,
                vec![
                    ListRow::Group(b"Default".to_vec()),
                    ListRow::Item(b"b41 Cache the prices  (from 126)".to_vec()),
                ],
            ),
        }
    }

    /// The state after the files are read and a fetch a minute ago found two
    /// commits to push, focused on Briefs (`2`): the board most tests here
    /// look at. The TUI itself starts on Talks.
    fn state(width: u16, height: u16) -> State {
        let now = |at| Event::Tick(Stamp::from_unix(at).unwrap());
        let (state, _) = State::new(data(), width, height, Stamp::from_unix(NOW - 60).unwrap());
        let events = [
            Event::Loaded(Box::new(data())),
            Event::Fetched(Fetched::Ran {
                fetched: Ok(()),
                counts: Some(Counts {
                    unpushed: 2,
                    behind: 0,
                }),
            }),
            now(NOW),
            Event::Key(Key::Char('2')),
        ];
        events
            .into_iter()
            .fold(state, |state, event| state.step(event).0)
    }

    fn press(state: State, keys: &str) -> State {
        keys.chars().fold(state, |state, key| {
            let (state, commands) = state.step(Event::Key(Key::Char(key)));
            assert_eq!(commands, Vec::<Command>::new());
            state
        })
    }

    fn screen(state: &State) -> Vec<String> {
        let (width, height) = (state.areas().status.width, state.areas().status.y + 1);
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        terminal.draw(|frame| draw(frame, state)).unwrap();
        let buffer = terminal.backend().buffer();
        (0..height)
            .map(|y| {
                (0..width)
                    .map(|x| buffer[(x, y)].symbol())
                    .collect::<String>()
                    .trim_end()
                    .to_owned()
            })
            .collect()
    }

    /// The rows drawn in the box titled `[key]`, without the cursor's
    /// blank ones.
    fn rows_of(lines: &[String], key: char) -> Vec<String> {
        let top = lines
            .iter()
            .position(|line| line.starts_with(&format!("╭─[{key}]")))
            .expect("the box is drawn");
        lines[top + 1..]
            .iter()
            .take_while(|line| !line.starts_with('╰'))
            .map(|line| line.split('│').nth(1).unwrap().trim_end().to_owned())
            .filter(|row| !row.trim().is_empty())
            .collect()
    }

    #[test]
    fn the_board_draws_as_the_spec_shows_it() {
        let data = with_talks(vec![talk(7, TalkStatus::Asked, "Dark mode", Some(125))]);
        assert_eq!(
            screen(&state_of(data, 100, 16)),
            [
                "╭─[1]─Talks (1) - Filed─────────────────────╮╭─[0]─128 some-slug───────────────────────────────────╮",
                "│▶t7 asked Dark mode                      2h││id: 128                                              │",
                "╰───────────────────────────────────────────╯│status: started                                      │",
                "╭─[2]─Briefs (2) - Parked (0) - Filed───────╮│                                                     │",
                "│▶128 started   some-slug                42m││# Title                                              │",
                "│ 127 reported  other-slug                  ││## Task                                              │",
                "│                                           ││The task.                                            │",
                "│                                           ││## Report                                            │",
                "╰───────────────────────────────────────────╯│                                                     │",
                "╭─[3]─Chores (1)────────────────────────────╮│                                                     │",
                "│▶c12 Rotate the key. Check: the old one fai││                                                     │",
                "╰───────────────────────────────────────────╯│                                                     │",
                "╭─[4]─Backlog (1)───────────────────────────╮│                                                     │",
                "│▶b41 Cache the prices  (from 126)          ││                                                     │",
                "╰───────────────────────────────────────────╯╰─────────────────────────────────────────────────────╯",
                " shop · fetched 1m ago · 2 unsynced · 128 started 42m              e edit  y yank  / filter  ? help",
            ]
        );
    }

    /// The board of the talk tests: two asked talks, the longer asked one
    /// with the higher id, one discussing with the lowest, two filed.
    fn talks() -> Data {
        with_talks(vec![
            talk(1, TalkStatus::Discussing, "Search", None),
            talk(2, TalkStatus::Asked, "Export", Some(30)),
            talk(5, TalkStatus::Asked, "Dark mode", Some(180)),
            talk(3, TalkStatus::Filed, "Login", None),
            talk(9, TalkStatus::Filed, "Prices", None),
        ])
    }

    #[test]
    fn talks_come_asked_first_the_longest_asked_first_yellow_with_their_age() {
        let state = press(state_of(talks(), 100, 24), "1");
        let lines = screen(&state);
        let rows = rows_of(&lines, '1');
        assert_eq!(rows.len(), 3, "{rows:?}");
        assert!(
            rows[0].starts_with("▶t5 asked Dark mode ") && rows[0].ends_with(" 3h"),
            "{rows:?}"
        );
        assert!(
            rows[1].starts_with(" t2 asked Export ") && rows[1].ends_with(" 30m"),
            "{rows:?}"
        );
        assert_eq!(rows[2], " t1 discussing Search");
        let buffer = cells(&state);
        let (x, y) = find(&buffer, "t5 asked ");
        assert!((x..x + 2).all(|x| buffer[(x, y)].fg == Color::Cyan));
        assert!((x + 3..x + 8).all(|x| buffer[(x, y)].fg == Color::Yellow));
        let (x, y) = find(&buffer, "3h");
        assert!(buffer[(x, y)].modifier.contains(Modifier::DIM));
        let (x, y) = find(&buffer, "t1 discussing");
        assert!((x + 3..x + 13).all(|x| buffer[(x, y)].fg == Color::Reset));
    }

    /// A talk opened by the planner's question shows what it asks about,
    /// on both tabs, as a backlog item shows where it came from.
    #[test]
    fn a_talk_shows_what_it_comes_from() {
        let from = |mut item: TalkItem, from: &str| {
            item.row.from = Some(from.as_bytes().to_vec());
            item
        };
        let data = with_talks(vec![
            from(
                talk(4, TalkStatus::Asked, "Keep the clock", Some(10)),
                "126",
            ),
            talk(5, TalkStatus::Discussing, "Search", None),
            from(talk(6, TalkStatus::Filed, "Cache", None), "b41"),
        ]);
        let open = rows_of(&screen(&press(state_of(data.clone(), 100, 24), "1")), '1');
        assert!(
            open[0].starts_with("▶t4 asked Keep the clock  (from 126) ")
                && open[0].ends_with(" 10m"),
            "{open:?}"
        );
        assert_eq!(open[1], " t5 discussing Search");
        assert_eq!(
            rows_of(&screen(&press(state_of(data, 100, 24), "1]")), '1'),
            ["▶t6 filed Cache  (from b41)"]
        );
    }

    #[test]
    fn the_talks_filed_tab_lists_the_highest_id_first() {
        let lines = screen(&press(state_of(talks(), 100, 24), "1]"));
        assert_eq!(
            rows_of(&lines, '1'),
            ["▶t9 filed Prices", " t3 filed Login"]
        );
        let buffer = cells(&press(state_of(talks(), 100, 24), "1]"));
        assert_eq!(styles(&buffer, "Filed"), all("Filed", (Color::Green, true)));
        assert_eq!(
            styles(&buffer, "Talks (3)"),
            all("Talks (3)", (Color::Reset, false))
        );
    }

    #[test]
    fn a_filter_counts_the_talks_it_matches_of_all() {
        let filtered = press(state_of(talks(), 120, 30), "1/dark");
        assert_eq!(titles(&filtered)[0], "Talks (1/3) - Filed");
        assert_eq!(rows_of(&screen(&filtered), '1').len(), 1);
    }

    #[test]
    fn an_empty_talks_pane_keeps_its_title_and_borders() {
        let lines = screen(&state(100, 14));
        assert!(
            lines[0].starts_with("╭─[1]─Talks (0) - Filed──"),
            "{}",
            lines[0]
        );
        assert!(lines[1].starts_with("╰──"), "{}", lines[1]);
        assert_eq!(
            rows_of(&screen(&press(state(100, 14), "1")), '1'),
            [" no open talks"]
        );
        assert_eq!(
            rows_of(&screen(&press(state(100, 14), "1]")), '1'),
            [" no filed talks"]
        );
    }

    #[test]
    fn a_talk_s_preview_is_its_file_titled_by_its_id_and_title() {
        let state = press(state_of(talks(), 100, 24), "1");
        let lines = screen(&state);
        assert!(lines[0].contains("╭─[0]─t5 Dark mode──"), "{}", lines[0]);
        let right: Vec<String> = lines[1..6]
            .iter()
            .map(|line| {
                line.split('│')
                    .nth(3)
                    .unwrap_or_default()
                    .trim_end()
                    .to_owned()
            })
            .collect();
        assert_eq!(right, ["id: t5", "status: asked", "", "# Dark mode", ""]);
        let buffer = cells(&state);
        let (x, y) = find(&buffer, "╭─[0]─t5");
        assert_eq!(buffer[(x + 6, y)].fg, Color::Cyan);
    }

    #[test]
    fn help_names_the_four_panes_and_the_tabs_of_both() {
        let lines = screen(&press(state(100, 30), "?")).join("\n");
        assert!(
            lines.contains("1 2 3 4        Talks, Briefs, Chores, Backlog"),
            "{lines}"
        );
        assert!(
            lines.contains("the tabs: Talks, Filed; Briefs, Parked, Filed"),
            "{lines}"
        );
    }

    /// On a talk, open or filed: `e` its file, `y` its id, `Y` its line as
    /// `ls talks` prints it (no age), `yy` its file; `d`, `x`, `F`, `Q`
    /// write nothing and ask nothing.
    #[test]
    fn a_talk_row_takes_the_reading_keys_and_no_write() {
        let open = press(state_of(talks(), 100, 24), "1");
        let filed = press(open.clone(), "]");
        let step = |state: &State, key: char| state.clone().step(Event::Key(Key::Char(key)));
        for (state, id, path, line) in [
            (&open, "t5", "shop/talks/t5.md", "t5 asked Dark mode"),
            (&filed, "t9", "shop/talks/done/t9.md", "t9 filed Prices"),
        ] {
            let (_, edit) = step(state, 'e');
            assert!(
                matches!(&edit[..], [Command::Edit { path: at, line: None }] if at.to_string() == path),
                "{edit:?}"
            );
            let (after_y, yank) = step(state, 'y');
            assert_eq!(yank, [Command::Yank(id.to_owned())]);
            let (_, whole) = step(&after_y, 'y');
            let file = match &whole[..] {
                [Command::Yank(file)] => file.clone(),
                other => panic!("{other:?}"),
            };
            assert!(file.starts_with(&format!("id: {id}\n")), "{file}");
            assert_eq!(step(state, 'Y').1, [Command::Yank(line.to_owned())]);
            for (key, note) in [
                ('d', Some("d is done, for a chore")),
                ('x', Some("x is drop, for a backlog item")),
                ('F', None),
                ('Q', None),
            ] {
                let (after, commands) = step(state, key);
                assert_eq!(commands, Vec::<Command>::new(), "{key}");
                assert!(after.question().is_none(), "{key}");
                let said: Vec<&str> = after.messages().iter().map(|m| m.text.as_str()).collect();
                assert_eq!(said, note.into_iter().collect::<Vec<_>>(), "{key}");
            }
        }
    }

    #[test]
    fn a_line_cut_in_its_panel_is_whole_in_the_preview() {
        let lines = screen(&press(state(80, 14), "3"));
        // The focused panel takes the spare height, so its heading shows.
        assert_eq!(
            lines[1],
            "╰──────────────────────────────────╯│c12 Rotate the key. Check: the old one    │"
        );
        assert_eq!(
            lines[2],
            "╭─[2]─Briefs (2) - Parked (0) - Fil╮│fails  (126)                              │"
        );
        assert_eq!(
            lines[6],
            "│ ## deploy                        ││                                          │"
        );
        assert_eq!(
            lines[7],
            "│▶c12 Rotate the key. Check: the ol││                                          │"
        );
    }

    #[test]
    fn the_filed_tab_shows_the_filed_briefs() {
        let lines = screen(&press(state(100, 14), "]]"));
        assert!(
            lines[2].starts_with("╭─[2]─Briefs (2) - Parked (0) - Filed──"),
            "{}",
            lines[2]
        );
        assert!(lines[0].contains("╭─[0]─100 old──"), "{}", lines[0]);
        assert!(
            lines[3].starts_with("│▶100 filed     old  "),
            "{}",
            lines[3]
        );
    }

    #[test]
    fn a_filter_shows_in_the_title_and_says_when_nothing_matches() {
        let lines = screen(&press(state(100, 14), "4/zz"));
        let backlog = lines
            .iter()
            .position(|line| line.contains("[4]─Backlog"))
            .unwrap();
        assert!(
            lines[backlog].starts_with("╭─[4]─Backlog (0/1)  /zz▏──"),
            "{}",
            lines[backlog]
        );
        assert!(
            lines[backlog + 1].starts_with("│ nothing matches  "),
            "{}",
            lines[backlog + 1]
        );
        assert!(
            lines[13].ends_with("Enter keep  Esc clear"),
            "{}",
            lines[13]
        );
    }

    #[test]
    fn help_shows_over_the_board() {
        let lines = screen(&press(state(100, 20), "?"));
        assert!(
            lines.iter().any(|line| line.contains("╭Help")),
            "{lines:#?}"
        );
        assert!(
            lines
                .iter()
                .any(|line| line.contains("│ gg G           first, last")),
            "{lines:#?}"
        );
        assert!(lines[19].ends_with("Esc close  q quit"), "{}", lines[19]);
    }

    #[test]
    fn the_status_line_says_what_the_fetch_found() {
        let (state, _) = state(100, 14).step(Event::Fetched(Fetched::Ran {
            fetched: Err("could not resolve host".to_owned()),
            counts: Some(Counts {
                unpushed: 0,
                behind: 3,
            }),
        }));
        assert_eq!(
            screen(&state)[13],
            " shop · fetched 1m ago · 3 behind · 128 started 42m · fetch failed: could not resolve host"
        );
    }

    #[test]
    fn d_asks_on_the_bottom_line_and_the_write_says_there_how_it_went() {
        let asked = press(state(160, 14), "3d");
        let line = &screen(&asked)[13];
        assert!(line.starts_with(" shop · fetched 1m ago"), "{line}");
        assert!(
            line.ends_with(" done c12 Rotate the key. Check: the old one fails  (126)? y/n"),
            "{line}"
        );
        let (running, commands) = asked.step(Event::Key(Key::Char('y')));
        let done = Action::Done(ChoreId::new(12).unwrap());
        assert_eq!(commands, [Command::Run(done.clone(), Reach::Clone)]);
        assert!(screen(&running)[13].contains(" · done c12… "));
        let (ran, _) = running.step(Event::Ran(done, Err("done c12: no chore c12".to_owned())));
        let line = &screen(&ran)[13];
        assert!(line.contains(" · done c12: no chore c12"), "{line}");
        assert!(!line.contains('…'), "{line}");
    }

    /// `a`'s prompt takes the bottom line with what is typed; on a narrow
    /// screen a longer line shows its end and the mark. Help lists `a`.
    #[test]
    fn the_add_prompt_is_drawn_on_the_bottom_line() {
        let typed = press(state(160, 14), "aWash the windows");
        let line = &screen(&typed)[13];
        assert!(line.starts_with(" talk: Wash the windows▏"), "{line}");
        assert!(line.contains("Enter add  Esc drop"), "{line}");
        let long = "a".to_owned() + &"x".repeat(50) + "the end";
        let narrow = press(state(40, 14), &long);
        let line = &screen(&narrow)[13];
        assert!(line.starts_with(" talk: x"), "{line}");
        assert!(line.trim_end().ends_with("the end▏"), "{line}");
        let wide = press(state(40, 14), &("a".to_owned() + &"字".repeat(30) + "end"));
        let line = &screen(&wide)[13];
        assert!(line.trim_end().ends_with("end▏"), "{line}");
        let fixed = press(state(160, 14), "aWash thexx");
        let fixed = fixed.step(Event::Key(Key::Backspace)).0;
        let fixed = fixed.step(Event::Key(Key::Backspace)).0;
        let line = &screen(&press(fixed, " windows"))[13];
        assert!(line.starts_with(" talk: Wash the windows▏"), "{line}");
        let help = screen(&press(state(160, 40), "?")).join("\n");
        assert!(help.contains(" a "), "{help}");
        assert!(
            help.contains("add a talk: a line, Enter; Esc drops it"),
            "{help}"
        );
    }

    /// A done out hides its chore at once, whatever the worker is doing:
    /// its row, its count in the title, and the heading of a group it was
    /// alone in. An error answer brings all three back.
    #[test]
    fn a_done_out_hides_its_row_its_count_and_a_lone_group_s_heading() {
        let mut chores = data();
        chores.chores = ListLine::numbered(
            ListKind::Chores,
            vec![
                ListRow::Group(b"deploy".to_vec()),
                ListRow::Item(b"c12 Rotate the key".to_vec()),
                ListRow::Group(b"home".to_vec()),
                ListRow::Item(b"c13 Water the plants".to_vec()),
            ],
        );
        let shown = press(state_of(chores, 160, 30), "3");
        let drawn = screen(&shown).join("\n");
        assert!(
            drawn.contains("Chores (2)") && drawn.contains("deploy"),
            "{drawn}"
        );
        let (out, commands) = press(shown, "d").step(Event::Key(Key::Char('y')));
        let done = Action::Done(ChoreId::new(12).unwrap());
        assert_eq!(commands, [Command::Run(done.clone(), Reach::Clone)]);
        let drawn = screen(&out).join("\n");
        assert!(drawn.contains("Chores (1)"), "{drawn}");
        assert!(drawn.contains("c13 Water the plants"), "{drawn}");
        assert!(!drawn.contains("c12 Rotate"), "{drawn}");
        assert!(!drawn.contains("deploy"), "{drawn}");
        let (back, _) = out.step(Event::Ran(done, Err("done c12: refused".to_owned())));
        let drawn = screen(&back).join("\n");
        assert!(
            drawn.contains("Chores (2)") && drawn.contains("deploy"),
            "{drawn}"
        );
        assert!(drawn.contains("c12 Rotate the key"), "{drawn}");
        assert!(drawn.contains("done c12: refused"), "{drawn}");
    }

    /// `J` and `K` are gone with the order of chores and backlog items:
    /// pressed before a key that used to end their run (`j`, `r`), they
    /// send nothing, and the screen, its colours too, is what the key alone
    /// gives. The key after, not the press alone: a run's move went out
    /// with the next key.
    #[test]
    fn j_and_k_upper_case_do_nothing() {
        for panel in ["3", "4"] {
            for (upper, key) in [('J', 'j'), ('K', 'j'), ('J', 'r'), ('K', 'r')] {
                let start = press(mouse_state(100, 18), panel);
                let step = |state: State, key: char| state.step(Event::Key(Key::Char(key)));
                let (pressed, none) = step(start.clone(), upper);
                assert_eq!(none, Vec::<Command>::new());
                let (after, commands) = step(pressed, key);
                let (want, want_commands) = step(start, key);
                assert_eq!(commands, want_commands, "{upper}{key}");
                assert!(
                    commands
                        .iter()
                        .all(|command| *command == Command::Run(Action::Sync, Reach::Remote)),
                    "{commands:?}"
                );
                assert_eq!(cells(&after), cells(&want), "{upper}{key} in {panel}");
            }
        }
    }

    /// Both lists by group, then by id as a number, on the screen as in
    /// `ls`: `c9` before `c10` although their old order keys say the other
    /// way round.
    #[test]
    fn the_panels_list_by_group_then_by_id() {
        let mut project = crate::project::Project::empty(ProjectName::parse("shop").unwrap());
        for (kind, p) in [(ListKind::Chores, 'c'), (ListKind::Backlog, 'b')] {
            for (number, text) in [
                (
                    10,
                    format!("id: {p}10\ngroup: Home\norder: 1000\n\n# ten\n"),
                ),
                (9, format!("id: {p}9\ngroup: Home\norder: 2000\n\n# nine\n")),
                (2, format!("id: {p}2\ngroup: Away\n\n# two\n")),
            ] {
                project
                    .list_mut(kind)
                    .insert(number, crate::item::Item::parse(text.as_bytes()));
            }
        }
        let data = Data::of(&project);
        // Tall enough for an unfocused panel's fifth of the column to hold
        // the five rows.
        let (state, _) = State::new(data, 60, 40, Stamp::from_unix(NOW).unwrap());
        let lines = screen(&state);
        let panel = |title: &str| -> Vec<String> {
            let top = lines.iter().position(|line| line.contains(title)).unwrap();
            lines[top + 1..]
                .iter()
                .take_while(|line| !line.starts_with('╰'))
                .map(|line| line.split('│').nth(1).unwrap().trim_end().to_owned())
                .collect()
        };
        for (title, p) in [("Chores", 'c'), ("Backlog", 'b')] {
            assert_eq!(
                panel(title),
                [
                    " ## Away".to_owned(),
                    format!("▶{p}2 two"),
                    " ## Home".to_owned(),
                    format!(" {p}9 nine"),
                    format!(" {p}10 ten"),
                ],
                "{title}"
            );
        }
    }

    /// A project from files: briefs at their paths, chores and backlog
    /// items by number.
    fn from_files(
        briefs: &[(&str, &str)],
        chores: &[(u32, &str)],
        backlog: &[(u32, &str)],
    ) -> Data {
        use crate::project::{BoardPath, BriefFile, Project};
        let name = ProjectName::parse("shop").unwrap();
        let mut project = Project::empty(name.clone());
        project.briefs = briefs
            .iter()
            .map(
                |(path, text)| match BoardPath::parse(&format!("shop/{path}")) {
                    Some(BoardPath::Brief { name, place, .. }) => BriefFile {
                        name,
                        place,
                        brief: crate::brief::Brief::parse(text.as_bytes()),
                    },
                    _ => panic!("{path} is no brief path"),
                },
            )
            .collect();
        for (kind, items) in [(ListKind::Chores, chores), (ListKind::Backlog, backlog)] {
            for (number, text) in items {
                project
                    .list_mut(kind)
                    .insert(*number, crate::item::Item::parse(text.as_bytes()));
            }
        }
        Data::of(&project)
    }

    /// Queued briefs in queue order (one marked first, then by `queued:`
    /// time, the reverse of their numbers here), and what a brief or an
    /// item waits on, dim at the end of its row; gone once the wait is over.
    #[test]
    fn the_queue_shows_in_its_order_and_a_wait_dim() {
        let briefs = [
            (
                "briefs/1-one.md",
                "status: queued\nlight: true\nqueued: 2026-11-26T10:00:03Z\nafter: c9\n",
            ),
            (
                "briefs/2-two.md",
                "status: queued\nqueued: 2026-11-26T10:00:02Z\n",
            ),
            (
                "briefs/3-three.md",
                "status: queued\nlight: true\nqueued: 2026-11-26T10:00:01Z\n",
            ),
            (
                "briefs/4-four.md",
                "status: queued\nqueued: 2026-11-26T10:00:04Z\nfirst: 1\n",
            ),
        ];
        let chores = [
            (9, "id: c9\ngroup: g\n\n# deploy\n"),
            (10, "id: c10\ngroup: g\nafter: c9\n\n# clean\n"),
        ];
        let backlog = [(3, "id: b3\ngroup: g\nafter: 2\n\n# later\n")];
        let data = from_files(&briefs, &chores, &backlog);
        let (state, _) = State::new(data, 100, 40, Stamp::from_unix(NOW).unwrap());
        let lines = screen(&state);
        let rows: Vec<String> = ['2', '3', '4']
            .into_iter()
            .flat_map(|key| rows_of(&lines, key))
            .collect();
        let rows: Vec<&str> = rows.iter().map(String::as_str).collect();
        assert_eq!(
            rows[..4],
            [
                "▶4 queued    four",
                " 3 queued    three  (light)",
                " 2 queued    two",
                " 1 queued    one  (light)  after c9",
            ]
        );
        assert!(rows.contains(&" c10 clean  after c9"), "{rows:?}");
        assert!(rows.contains(&"▶b3 later  after 2"), "{rows:?}");
        let buffer = cells(&state);
        for (row, plain) in [
            // A light brief's mark is dim too, alone and before a wait.
            ("three  (light)", "three"),
            ("one  (light)  after c9", "one"),
            ("clean  after c9", "clean"),
            ("later  after 2", "later"),
        ] {
            let (x, y) = find(&buffer, row);
            let at = x + u16::try_from(plain.len()).unwrap();
            assert!(
                !buffer[(at - 1, y)].modifier.contains(Modifier::DIM),
                "{row}"
            );
            assert!(
                buffer[(at + 1, y)].modifier.contains(Modifier::DIM),
                "{row}"
            );
        }
        // c9 done: nothing shows.
        let data = from_files(&briefs, &chores[1..], &backlog);
        let (state, _) = State::new(data, 100, 40, Stamp::from_unix(NOW).unwrap());
        let lines = screen(&state).join("\n");
        assert!(lines.contains(" 1 queued    one  (light) "), "{lines}");
        assert!(!lines.contains("after c9"), "{lines}");
    }

    /// `F` on a queued brief sends one `queue --first`; on another brief it
    /// says why it does not, and on a list item it does nothing.
    #[test]
    fn f_puts_a_queued_brief_first_and_nothing_else() {
        let data = from_files(
            &[
                ("briefs/1-draft.md", "status: draft\n"),
                ("briefs/2-started.md", "status: started\n"),
                (
                    "briefs/3-queued.md",
                    "status: queued\nqueued: 2026-11-26T10:00:00Z\n",
                ),
            ],
            &[(1, "id: c1\ngroup: g\n\n# chore\n")],
            &[(1, "id: b1\ngroup: g\n\n# item\n")],
        );
        let (state, _) = State::new(data, 100, 20, Stamp::from_unix(NOW).unwrap());
        let state = press(state, "2");
        let press_f = |keys: &str| {
            let state = press(state.clone(), keys);
            state.step(Event::Key(Key::Char('F')))
        };
        // Started first, then queued, then the draft.
        let (_, commands) = press_f("j");
        assert_eq!(
            commands,
            [Command::Run(Action::First(BriefId::new(3)), Reach::Remote)]
        );
        for (keys, note) in [
            ("", Some("F puts a queued brief first; 2 is started")),
            ("jj", Some("F puts a queued brief first; 1 is draft")),
            ("3", None),
            ("4", None),
        ] {
            let (after, commands) = press_f(keys);
            assert_eq!(commands, Vec::<Command>::new(), "{keys:?}");
            let said: Vec<&str> = after.messages().iter().map(|m| m.text.as_str()).collect();
            assert_eq!(said, note.into_iter().collect::<Vec<_>>(), "{keys:?}");
        }
    }

    /// The Parked tab: second of three, the parked brief on it only; `Q`
    /// and `y` on it send one `queue <id>`, `Q` then another key none, `Q`
    /// anywhere else none, and `F` on a parked row none.
    #[test]
    fn q_releases_a_parked_brief_once_asked() {
        let data = from_files(
            &[
                (
                    "briefs/1-open.md",
                    "status: queued\nqueued: 2026-11-26T10:00:00Z\n",
                ),
                ("briefs/parked/2-wait.md", "status: parked\n"),
                ("briefs/done/3-old.md", "status: filed\n"),
            ],
            &[(1, "id: c1\ngroup: g\n\n# chore\n")],
            &[(1, "id: b1\ngroup: g\n\n# item\n")],
        );
        let (state, _) = State::new(data, 100, 20, Stamp::from_unix(NOW).unwrap());
        let state = press(state, "2");
        let lines = screen(&state);
        assert!(
            lines[2].starts_with("╭─[2]─Briefs (1) - Parked (1) - Filed"),
            "{}",
            lines[2]
        );
        let tab =
            |keys: &str| -> Vec<String> { rows_of(&screen(&press(state.clone(), keys)), '2') };
        assert_eq!(tab(""), ["▶1 queued    open"]);
        assert_eq!(tab("]"), ["▶2 parked    wait"]);
        assert_eq!(tab("]]"), ["▶3 filed     old"]);
        let step = |state: State, key: char| state.step(Event::Key(Key::Char(key)));
        let asked = press(state.clone(), "]Q");
        assert_eq!(
            asked.question().map(Question::prompt).as_deref(),
            Some("queue 2 parked wait? y/n")
        );
        let (_, commands) = step(asked.clone(), 'y');
        assert_eq!(
            commands,
            [Command::Run(Action::Queue(BriefId::new(2)), Reach::Remote)]
        );
        for other in ['n', 'Q', 'j'] {
            let (_, commands) = step(asked.clone(), other);
            assert_eq!(commands, Vec::<Command>::new(), "{other}");
        }
        for keys in ["", "]]", "3", "4"] {
            let (after, commands) = step(press(state.clone(), keys), 'Q');
            assert_eq!(commands, Vec::<Command>::new(), "{keys:?}");
            assert!(after.question().is_none(), "{keys:?}");
        }
        let (_, commands) = step(press(state, "]"), 'F');
        assert_eq!(commands, Vec::<Command>::new());
    }

    /// The Filed tab lists latest first, by number from the highest,
    /// whatever order the files come in; the cursor starts on the newest.
    #[test]
    fn the_filed_tab_lists_the_latest_first() {
        let data = from_files(
            &[
                ("briefs/1-open.md", "status: draft\n"),
                ("briefs/done/12-mid.md", "status: filed\n"),
                ("briefs/done/3-old.md", "status: filed\n"),
                ("briefs/done/40-new.md", "status: filed\n"),
                ("briefs/done/9-older.md", "status: filed\n"),
            ],
            &[],
            &[],
        );
        let (state, _) = State::new(data, 100, 20, Stamp::from_unix(NOW).unwrap());
        let state = press(state, "2");
        let rows = rows_of(&screen(&press(state, "]]")), '2');
        let numbers: Vec<&str> = rows
            .iter()
            .map(|row| {
                row.trim_start_matches(['▶', ' '])
                    .split(' ')
                    .next()
                    .unwrap()
            })
            .collect();
        assert_eq!(numbers, ["40", "12", "9", "3"], "{rows:?}");
        assert!(rows[0].starts_with("▶40 "), "{rows:?}");
    }

    /// The board of the count tests: briefs 1 and 2 open, 3 filed and
    /// unpushed (so in the Briefs tab), 4 to 6 filed, 7 and 8 parked, three
    /// of them `red`; five chores in two groups; ten backlog items in three
    /// groups, three of them about an apple. `chores` leaves the last ones
    /// out.
    fn counted(chores: usize) -> Data {
        let briefs: Vec<(String, &str)> = vec![
            (
                "briefs/1-red-one.md".into(),
                "status: queued\nqueued: 2026-11-26T10:00:00Z\n",
            ),
            ("briefs/2-red-two.md".into(), "status: draft\n"),
            ("briefs/done/3-blue.md".into(), "status: filed\n"),
            ("briefs/done/4-four.md".into(), "status: filed\n"),
            ("briefs/done/5-five.md".into(), "status: filed\n"),
            ("briefs/done/6-six.md".into(), "status: filed\n"),
            ("briefs/parked/7-red-wait.md".into(), "status: parked\n"),
            ("briefs/parked/8-blue-wait.md".into(), "status: parked\n"),
        ];
        let briefs: Vec<(&str, &str)> = briefs.iter().map(|(p, t)| (p.as_str(), *t)).collect();
        let chores: Vec<(u32, String)> = (1..=5)
            .take(chores)
            .map(|n| (n, format!("id: c{n}\ngroup: g{}\n\n# chore {n}\n", n % 2)))
            .collect();
        let backlog: Vec<(u32, String)> = (1..=10)
            .map(|n| {
                let title = if n <= 3 {
                    format!("apple {n}")
                } else {
                    format!("item {n}")
                };
                (n, format!("id: b{n}\ngroup: g{}\n\n# {title}\n", n % 3))
            })
            .collect();
        let chores: Vec<(u32, &str)> = chores.iter().map(|(n, t)| (*n, t.as_str())).collect();
        let backlog: Vec<(u32, &str)> = backlog.iter().map(|(n, t)| (*n, t.as_str())).collect();
        let mut data = from_files(&briefs, &chores, &backlog);
        data.label(&BTreeSet::from([BriefId::new(3)]));
        data
    }

    /// The titles of the four panels, as drawn: what follows `─[n]─` up
    /// to the border's run of `─`.
    fn titles(state: &State) -> [String; 4] {
        let lines = screen(state);
        ['1', '2', '3', '4'].map(|key| {
            let mark = format!("╭─[{key}]─");
            let line = lines.iter().find(|line| line.contains(&mark)).unwrap();
            let after = &line[line.find(&mark).unwrap() + mark.len()..];
            let title = after.split("──").next().unwrap().trim_end_matches('╮');
            // Without the filter text that follows.
            title.split("  /").next().unwrap().to_owned()
        })
    }

    #[test]
    fn a_panel_title_counts_the_items_of_each_tab_but_filed() {
        let (state, _) = State::new(counted(5), 120, 40, Stamp::from_unix(NOW).unwrap());
        assert_eq!(
            titles(&state),
            [
                "Talks (0) - Filed",
                "Briefs (3) - Parked (2) - Filed",
                "Chores (5)",
                "Backlog (10)"
            ]
        );
        // A reload that takes a chore away.
        let (state, _) = state.step(Event::Loaded(Box::new(counted(4))));
        assert_eq!(titles(&state)[2], "Chores (4)");
        let empty = Data::empty(ProjectName::parse("shop").unwrap());
        let (state, _) = State::new(empty, 120, 40, Stamp::from_unix(NOW).unwrap());
        assert_eq!(
            titles(&state),
            [
                "Talks (0) - Filed",
                "Briefs (0) - Parked (0) - Filed",
                "Chores (0)",
                "Backlog (0)"
            ]
        );
    }

    /// Under a filter: matches of all, for each counted tab of the panel,
    /// shown or not; an empty filter text is no filter.
    #[test]
    fn a_filter_counts_its_matches_of_all() {
        let (state, _) = State::new(counted(5), 200, 40, Stamp::from_unix(NOW).unwrap());
        let typed = |keys: &str| {
            keys.chars().fold(state.clone(), |state, key| {
                state.step(Event::Key(Key::Char(key))).0
            })
        };
        let enter = |state: State| state.step(Event::Key(Key::Enter)).0;
        let esc = |state: State| state.step(Event::Key(Key::Esc)).0;
        let filtered = enter(typed("4/apple"));
        assert_eq!(
            titles(&filtered),
            [
                "Talks (0) - Filed",
                "Briefs (3) - Parked (2) - Filed",
                "Chores (5)",
                "Backlog (3/10)"
            ]
        );
        // Briefs: `red` matches two of the three open and one of the two
        // parked, on the Briefs tab and on the Parked tab alike.
        let briefs = enter(typed("2/red"));
        assert_eq!(titles(&briefs)[1], "Briefs (2/3) - Parked (1/2) - Filed");
        let on_parked = briefs.clone().step(Event::Key(Key::Char(']'))).0;
        assert_eq!(titles(&on_parked)[1], "Briefs (2/3) - Parked (1/2) - Filed");
        assert_eq!(titles(&esc(briefs))[1], "Briefs (3) - Parked (2) - Filed");
        // `/` alone, and a filter backspaced to empty: no filter.
        assert_eq!(titles(&typed("4/"))[3], "Backlog (10)");
        let emptied = typed("4/a").step(Event::Key(Key::Backspace)).0;
        assert_eq!(titles(&emptied)[3], "Backlog (10)");
    }

    #[test]
    fn a_count_has_the_style_of_its_tab() {
        let (state, _) = State::new(counted(5), 120, 40, Stamp::from_unix(NOW).unwrap());
        let state = press(state, "2");
        let parked = cells(&press(state, "]"));
        assert_eq!(
            styles(&parked, "Parked (2)"),
            all("Parked (2)", (Color::Green, true))
        );
        assert_eq!(
            styles(&parked, "Briefs (3)"),
            all("Briefs (3)", (Color::Reset, false))
        );
    }

    /// The state drawn, to read the cells' styles.
    fn cells(state: &State) -> ratatui::buffer::Buffer {
        let size = state.areas().status;
        let mut terminal = Terminal::new(TestBackend::new(size.width, size.y + 1)).unwrap();
        terminal.draw(|frame| draw(frame, state)).unwrap();
        terminal.backend().buffer().clone()
    }

    /// Where `text` starts on the screen: the first line that has it.
    fn find(buffer: &ratatui::buffer::Buffer, text: &str) -> (u16, u16) {
        let area = buffer.area;
        (0..area.height)
            .find_map(|y| {
                let line: Vec<&str> = (0..area.width).map(|x| buffer[(x, y)].symbol()).collect();
                (0..line.len()).find_map(|x| {
                    line[x..]
                        .concat()
                        .starts_with(text)
                        .then(|| (u16::try_from(x).unwrap(), y))
                })
            })
            .unwrap_or_else(|| panic!("{text} is not on the screen"))
    }

    /// The fg and whether bold of each cell of `text` where it starts.
    fn styles(buffer: &ratatui::buffer::Buffer, text: &str) -> Vec<(Color, bool)> {
        let (x, y) = find(buffer, text);
        (x..x + u16::try_from(text.chars().count()).unwrap())
            .map(|x| {
                let cell = &buffer[(x, y)];
                (cell.fg, cell.modifier.contains(Modifier::BOLD))
            })
            .collect()
    }

    fn all(text: &str, style: (Color, bool)) -> Vec<(Color, bool)> {
        vec![style; text.chars().count()]
    }

    #[test]
    fn a_panel_title_names_its_key_in_brackets_then_its_tabs() {
        let lines = screen(&state(100, 14));
        assert!(
            lines[0].starts_with("╭─[1]─Talks (0) - Filed─────"),
            "{}",
            lines[0]
        );
        assert!(
            lines[2].starts_with("╭─[2]─Briefs (2) - Parked (0) - Filed─────"),
            "{}",
            lines[2]
        );
        assert!(
            lines[7].starts_with("╭─[3]─Chores (1)─────"),
            "{}",
            lines[7]
        );
        assert!(
            lines[10].starts_with("╭─[4]─Backlog (1)─────"),
            "{}",
            lines[10]
        );
        // Briefs has the focus: its key and its tab shown are green, the
        // other tab plain; the other panels' names are bold, not green.
        let focused = cells(&state(100, 14));
        assert_eq!(
            styles(&focused, "─[2]─"),
            all("─[2]─", (Color::Green, false))
        );
        assert_eq!(
            styles(&focused, "Briefs (2) - "),
            [
                vec![(Color::Green, true); 10],
                all(" - ", (Color::Reset, false)),
            ]
            .concat()
        );
        assert_eq!(
            styles(&focused, "Filed"),
            all("Filed", (Color::Reset, false))
        );
        assert_eq!(
            styles(&focused, "─[3]─"),
            all("─[3]─", (Color::Reset, false))
        );
        assert_eq!(
            styles(&focused, "Chores (1)"),
            all("Chores (1)", (Color::Reset, true))
        );
        // The Filed tab shown, and Chores focused.
        let filed = cells(&press(state(100, 14), "]]3"));
        assert_eq!(
            styles(&filed, "Briefs (2) - Parked (0) - Filed"),
            [
                all("Briefs (2) - Parked (0) - ", (Color::Reset, false)),
                all("Filed", (Color::Reset, true)),
            ]
            .concat()
        );
        assert_eq!(
            styles(&filed, "─[3]─Chores (1)"),
            [
                all("─[3]─", (Color::Green, false)),
                all("Chores (1)", (Color::Green, true)),
            ]
            .concat()
        );
    }

    #[test]
    fn ids_are_cyan_in_every_panel_and_a_heading_has_none() {
        let buffer = cells(&state(100, 14));
        for id in ["▶128 ", " 127 ", "▶c12 ", "▶b41 "] {
            let (x, y) = find(&buffer, id);
            let id_cells = (x + 1..x + 4).map(|x| buffer[(x, y)].fg);
            assert!(id_cells.into_iter().all(|fg| fg == Color::Cyan), "{id}");
            // The cell after the id is not.
            assert_eq!(buffer[(x + 4, y)].fg, Color::Reset, "{id}");
        }
        // The focused panel takes the spare height, so its heading shows;
        // and the preview's title has the id too.
        let buffer = cells(&press(state(100, 14), "3"));
        assert_eq!(
            styles(&buffer, "## deploy"),
            all("## deploy", (Color::Reset, true))
        );
        let (x, y) = find(&buffer, "╭─[0]─c12");
        assert_eq!(buffer[(x + 6, y)].fg, Color::Cyan);
    }

    /// The preview is `[0]` as the panels are `[1]` to `[4]`: green with
    /// the keys, plain without, and there with nothing to preview.
    #[test]
    fn the_preview_is_titled_0_like_a_panel() {
        let right = |state: &State| {
            let line = screen(state).remove(0);
            line.chars().skip(45).collect::<String>()
        };
        let plain = state(100, 14);
        assert_eq!(
            right(&plain),
            "╭─[0]─128 some-slug───────────────────────────────────╮"
        );
        assert_eq!(
            styles(&cells(&plain), "─[0]─"),
            all("─[0]─", (Color::Reset, false))
        );
        let inside = press(state(100, 14), "0");
        assert_eq!(right(&inside), right(&plain));
        assert_eq!(
            styles(&cells(&inside), "─[0]─"),
            all("─[0]─", (Color::Green, false))
        );
        // A filter that matches nothing: an empty panel, no content.
        let empty = press(state(100, 14), "/zz");
        assert_eq!(
            right(&empty),
            "╭─[0]─────────────────────────────────────────────────╮"
        );
    }

    /// The set of briefs with unpushed commits puts a filed one in the
    /// Briefs tab, after reported and before queued, and back in Filed
    /// once pushed; the cursor stays on its item while rows move.
    #[test]
    fn an_unpushed_brief_is_in_the_briefs_tab_until_pushed() {
        let mut briefs = data();
        briefs
            .open
            .push(brief(131, Status::Queued, "next-up", None, "# Next\n"));
        let (state, _) = state(100, 18).step(Event::Loaded(Box::new(briefs)));
        let state = press(state, "jj");
        let rows = |state: &State| -> Vec<String> {
            screen(state)[3..7]
                .iter()
                .map(|line| {
                    line.chars()
                        .skip(1)
                        .take(30)
                        .collect::<String>()
                        .trim_end()
                        .to_owned()
                })
                .collect()
        };
        let (pushing, _) = state.step(Event::Unpushed(Ok([BriefId::new(100)].into())));
        assert_eq!(
            rows(&pushing),
            [
                " 128 started   some-slug",
                " 127 reported  other-slug",
                " 100 unpushed  old",
                "▶131 queued    next-up",
            ]
        );
        let filed = screen(&press(pushing.clone(), "]]"));
        assert!(
            !filed.iter().any(|line| line.contains("100 ")),
            "{filed:#?}"
        );
        let (pushed, _) = pushing.step(Event::Unpushed(Ok(BTreeSet::new())));
        assert_eq!(
            rows(&pushed)[..3],
            [
                " 128 started   some-slug",
                " 127 reported  other-slug",
                "▶131 queued    next-up"
            ]
        );
        let filed = screen(&press(pushed, "]]"));
        assert!(filed[3].contains("100 filed     old"), "{filed:#?}");
    }

    #[test]
    fn a_status_is_coloured_by_what_it_asks_of_the_user() {
        let mut briefs = data();
        briefs.open.push(brief(
            129,
            Status::Blocked,
            "stuck",
            Some(NOW - 60),
            "# Stuck\n",
        ));
        briefs
            .open
            .push(brief(130, Status::Draft, "idea", None, "# Idea\n"));
        let (state, _) = state(100, 18).step(Event::Loaded(Box::new(briefs)));
        // Brief 100 is filed, with a commit still to push.
        let (state, _) = state.step(Event::Unpushed(Ok([BriefId::new(100)].into())));
        let buffer = cells(&state);
        let fg = |text: &str| {
            let (x, y) = find(&buffer, text);
            buffer[(x, y)].fg
        };
        assert_eq!(fg("blocked "), Color::Red);
        // On its row: the preview says `status: started` too, plain.
        let (x, y) = find(&buffer, "128 started ");
        assert_eq!(buffer[(x + 4, y)].fg, Color::Green);
        // Reported waits for the planner, not the owner; the push is his.
        assert_eq!(fg("reported "), Color::Reset);
        assert_eq!(fg("unpushed "), Color::Yellow);
        let (x, y) = find(&buffer, "draft ");
        assert!(buffer[(x, y)].modifier.contains(Modifier::DIM));
        // The age is dim, the slug plain.
        let (x, y) = find(&buffer, "42m");
        assert!(buffer[(x, y)].modifier.contains(Modifier::DIM));
        // On the panel row: the preview's title has the slug too, above it.
        assert_eq!(fg("some-slug "), Color::Reset);
        // A filed brief's status stays plain; once pushed, 100 is one.
        let (state, _) = state.step(Event::Unpushed(Ok(BTreeSet::new())));
        let filed = cells(&press(state, "]]"));
        let (x, y) = find(&filed, "filed ");
        assert_eq!(filed[(x, y)].fg, Color::Reset);
    }

    /// A list item's preview is its file, as `show` prints it: every line,
    /// in order, header first; its `# ` title a heading as a brief's is, a
    /// header line plain.
    #[test]
    fn an_item_s_preview_is_its_file() {
        const C3: &str = "id: c3\ngroup: Deploy\ncheck: the page loads\nowner: me\nfrom: 126\n\
                          created: 2026-11-26T10:00:00Z\n\n# Rotate the key\n\nsteps:\n\n\
                          ## first\n- a list\n";
        let mut project = crate::project::Project::empty(ProjectName::parse("shop").unwrap());
        for (number, text) in [(3, C3), (4, "id: c4\ngroup: Deploy\n\n# plain")] {
            project
                .list_mut(ListKind::Chores)
                .insert(number, crate::item::Item::parse(text.as_bytes()));
        }
        let data = Data {
            chores: Data::of(&project).chores,
            ..data()
        };
        let (state, _) = State::new(data, 100, 30, Stamp::from_unix(NOW).unwrap());
        let text = |state: &State| -> Vec<String> {
            let preview = state.preview_content().unwrap();
            preview.text.lines.iter().map(ToString::to_string).collect()
        };
        let state = press(state, "3");
        assert_eq!(text(&state), C3.lines().collect::<Vec<_>>());
        let preview = state.preview_content().unwrap();
        let style = |at: usize| preview.text.lines[at].style;
        assert_eq!(preview.text.lines[0].to_string(), "id: c3");
        assert_eq!(style(7), layout::heading_style());
        assert_eq!(style(0), Style::default());
        // The file without a final line break: nothing added.
        assert_eq!(
            text(&press(state, "j")),
            ["id: c4", "group: Deploy", "", "# plain"]
        );
    }

    #[test]
    fn ages_read_in_their_largest_unit() {
        assert_eq!(age(0), "<1m");
        assert_eq!(age(59), "<1m");
        assert_eq!(age(60), "1m");
        assert_eq!(age(3_599), "59m");
        assert_eq!(age(3_600), "1h");
        assert_eq!(age(86_399), "23h");
        assert_eq!(age(86_400), "1d");
    }

    /// The mouse tests' board: two open briefs, chores in two groups, a
    /// backlog long enough to scroll.
    fn mouse_data() -> Data {
        let mut data = data();
        data.chores = ListLine::numbered(
            ListKind::Chores,
            vec![
                ListRow::Group(b"deploy".to_vec()),
                ListRow::Item(b"c12 Rotate the key. Check: the old one fails".to_vec()),
                ListRow::Item(b"c13 Renew the cert. Check: it expires later".to_vec()),
                ListRow::Group(b"home".to_vec()),
                ListRow::Item(b"c14 Water the plants. Check: wet soil".to_vec()),
            ],
        );
        data.backlog = ListLine::numbered(
            ListKind::Backlog,
            std::iter::once(ListRow::Group(b"Default".to_vec()))
                .chain((1..=12).map(|n| ListRow::Item(format!("b{n} item {n}").into_bytes())))
                .collect(),
        );
        data
    }

    /// Focused on Briefs, as [`state`].
    fn mouse_state(width: u16, height: u16) -> State {
        let (state, _) = State::new(mouse_data(), width, height, Stamp::from_unix(NOW).unwrap());
        let state = state.step(Event::Loaded(Box::new(mouse_data()))).0;
        state.step(Event::Key(Key::Char('2'))).0
    }

    fn click(state: State, column: u16, row: u16) -> (State, Vec<Command>) {
        state.step(Event::Mouse(Mouse::Click { column, row }))
    }

    fn clicked(state: State, column: u16, row: u16) -> State {
        let (state, commands) = click(state, column, row);
        assert_eq!(commands, Vec::<Command>::new());
        state
    }

    /// The focused pane, and the line of the item under its cursor, as
    /// the state holds them.
    fn on(state: &State) -> (Panel, bool, Option<String>) {
        let source = state.source();
        let row = state
            .cursor_row(source)
            .map(|at| state.rows(source)[at].text.clone());
        (state.focus(), state.in_preview(), row)
    }

    fn on_row(panel: Panel, text: &str) -> (Panel, bool, Option<String>) {
        (panel, false, Some(text.to_owned()))
    }

    // At 100 x 18: the left column is 45 wide, the status line is row 17,
    // the empty Talks pane rows 0-1, and an unfocused panel is 3 high (a
    // fifth of 17). Briefs focused: Briefs rows 2-10, Chores 11-13, Backlog
    // 14-16. Backlog focused: Briefs 2-4, Chores 5-7, Backlog 8-16, its
    // items on rows 9-15. Chores focused: Chores 5-13, its rows deploy,
    // c12, c13, home, c14 on 6-10.

    #[test]
    fn a_click_focuses_the_pane_under_it() {
        let state = mouse_state(100, 18);
        assert_eq!(on(&state), on_row(Panel::Briefs, "128 started   some-slug"));
        // Chores' title, on its top border.
        let state = clicked(state, 10, 11);
        assert_eq!(
            on(&state),
            on_row(
                Panel::Chores,
                "c12 Rotate the key. Check: the old one fails"
            )
        );
        // Backlog's left border, now rows 12-14 again.
        let state = clicked(state, 0, 15);
        assert_eq!(on(&state).0, Panel::Backlog);
        // Briefs, from the preview's left: column 44 is Briefs' right border.
        let state = clicked(state, 44, 3);
        assert_eq!(on(&state).0, Panel::Briefs);
        // The preview, with an item under the cursor: as `0`.
        let state = clicked(state, 70, 7);
        assert_eq!(
            on(&state),
            (
                Panel::Briefs,
                true,
                Some("128 started   some-slug".to_owned())
            )
        );
        // A list pane from the preview leaves it.
        let state = clicked(state, 3, 4);
        assert!(!on(&state).1);
    }

    #[test]
    fn a_click_on_a_row_selects_its_item_and_no_other() {
        let state = press(mouse_state(100, 18), "4");
        assert_eq!(on(&state), on_row(Panel::Backlog, "b1 item 1"));
        // Row 11 is the fourth item row, under the heading on row 7: b4.
        let state = clicked(state, 5, 13);
        assert_eq!(on(&state), on_row(Panel::Backlog, "b4 item 4"));
        // Scrolled to the end: b6 to b12 on rows 7-13.
        let state = press(state, "G");
        assert_eq!(state.offset(state.source()), 6);
        let state = clicked(state, 5, 9);
        assert_eq!(on(&state), on_row(Panel::Backlog, "b6 item 6"));
        let state = clicked(state, 5, 15);
        assert_eq!(on(&state), on_row(Panel::Backlog, "b12 item 12"));
        // From another pane: the row clicked in Chores (rows 3-5 now, its
        // one item row 4 shows c12, scrolled to its cursor) is selected
        // there.
        let state = clicked(state, 5, 6);
        assert_eq!(
            on(&state),
            on_row(
                Panel::Chores,
                "c12 Rotate the key. Check: the old one fails"
            )
        );
        // Chores focused: c14 is on row 8.
        let state = clicked(state, 5, 10);
        assert_eq!(
            on(&state),
            on_row(Panel::Chores, "c14 Water the plants. Check: wet soil")
        );
    }

    #[test]
    fn a_click_on_a_heading_or_below_the_rows_only_focuses() {
        let state = press(mouse_state(100, 18), "3j");
        assert_eq!(
            on(&state),
            on_row(Panel::Chores, "c13 Renew the cert. Check: it expires later")
        );
        // `home` on row 9, `deploy` on row 6, nothing on row 11.
        for row in [9, 6, 11] {
            let state = clicked(state.clone(), 5, row);
            assert_eq!(
                on(&state),
                on_row(Panel::Chores, "c13 Renew the cert. Check: it expires later")
            );
        }
        // From Briefs: a heading focuses Chores, the cursor stays.
        let state = clicked(press(state, "2"), 5, 11);
        assert_eq!(on(&state).0, Panel::Chores);
        let state = clicked(state, 5, 9);
        assert_eq!(
            on(&state),
            on_row(Panel::Chores, "c13 Renew the cert. Check: it expires later")
        );
    }

    #[test]
    fn the_status_line_and_off_the_screen_change_nothing() {
        let state = press(mouse_state(100, 18), "4j");
        for (column, row) in [(5, 17), (80, 17), (100, 5), (5, 18), (u16::MAX, u16::MAX)] {
            let after = clicked(state.clone(), column, row);
            assert_eq!(on(&after), on(&state), "{column},{row}");
            assert_eq!(screen(&after), screen(&state), "{column},{row}");
        }
    }

    #[test]
    fn the_preview_takes_a_click_only_with_an_item() {
        // A filter that hides every brief: no item, no preview.
        let state = press(mouse_state(100, 18), "/zzz");
        let state = state.step(Event::Key(Key::Enter)).0;
        assert_eq!(state.cursor_row(state.source()), None);
        let state = clicked(state, 70, 7);
        assert_eq!(on(&state), (Panel::Briefs, false, None));
    }

    #[test]
    fn the_hit_follows_the_layout_at_another_size() {
        // At 80 x 26: left 36 wide, status row 25, the empty Talks pane rows
        // 0-1, unfocused panels 5 high (a fifth of 25). Briefs focused:
        // Briefs 2-14, Chores 15-19, Backlog 20-24. Chores shows deploy, c12,
        // c13 on rows 16-18.
        let state = mouse_state(80, 26);
        let state = clicked(state, 5, 18);
        assert_eq!(
            on(&state),
            on_row(Panel::Chores, "c13 Renew the cert. Check: it expires later")
        );
        // Chores focused: Briefs 2-5, Chores 6-19, Backlog 20-24; its rows
        // on 7-11, c14 on row 11; backlog's heading, b1 and b2 on rows 21-23.
        let state = clicked(state, 5, 11);
        assert_eq!(
            on(&state),
            on_row(Panel::Chores, "c14 Water the plants. Check: wet soil")
        );
        let state = clicked(state, 5, 23);
        assert_eq!(on(&state), on_row(Panel::Backlog, "b2 item 2"));
        // Backlog focused: Briefs 2-5, Chores 6-10, Backlog 11-24; the
        // heading on 12, b1 on 13.
        let state = clicked(state, 35, 15);
        assert_eq!(on(&state), on_row(Panel::Backlog, "b2 item 2"));
        let state = clicked(state, 1, 13);
        assert_eq!(on(&state), on_row(Panel::Backlog, "b1 item 1"));
        // Column 36 is the preview's border.
        let state = clicked(state, 36, 14);
        assert_eq!(
            on(&state),
            (Panel::Backlog, true, Some("b1 item 1".to_owned()))
        );
    }

    #[test]
    fn the_mouse_does_nothing_where_a_key_is_waited_for() {
        let waits = [
            // The filter being typed.
            press(mouse_state(100, 18), "4/item"),
            // A question.
            press(mouse_state(100, 18), "4x"),
            // Help.
            press(mouse_state(100, 18), "4?"),
        ];
        for state in waits {
            for mouse in [
                Mouse::Click { column: 5, row: 2 },
                Mouse::WheelDown,
                Mouse::WheelUp,
            ] {
                let (after, commands) = state.clone().step(Event::Mouse(mouse));
                assert_eq!(commands, Vec::<Command>::new());
                assert_eq!(screen(&after), screen(&state), "{mouse:?}");
                assert_eq!(
                    (
                        after.typing(),
                        after.question().cloned(),
                        after.help(),
                        on(&after)
                    ),
                    (
                        state.typing(),
                        state.question().cloned(),
                        state.help(),
                        on(&state)
                    )
                );
            }
        }
        // A quit waiting for a write, and for the sync the drop owes.
        let (state, _) = press(mouse_state(100, 18), "4x").step(Event::Key(Key::Char('y')));
        let (state, commands) = state.step(Event::Key(Key::Char('q')));
        assert_eq!(commands, [Command::Run(Action::Sync, Reach::Remote)]);
        assert!(state.quitting());
        for mouse in [Mouse::Click { column: 5, row: 2 }, Mouse::WheelDown] {
            let (after, commands) = state.clone().step(Event::Mouse(mouse));
            assert_eq!(commands, Vec::<Command>::new());
            assert_eq!(on(&after), on(&state));
        }
    }

    #[test]
    fn a_click_clears_a_pending_g() {
        // `g`, a click, `g`: no `gg`.
        let state = press(mouse_state(100, 18), "4Gg");
        let state = clicked(state, 5, 17);
        let state = press(state, "g");
        assert_eq!(on(&state), on_row(Panel::Backlog, "b12 item 12"));
    }

    /// The columns of a Briefs tab's label on the screen's top row, read
    /// off the drawing: `name`, and its count in parentheses when one
    /// follows; cut where the panel's border starts.
    fn label(state: &State, name: &str) -> std::ops::Range<u16> {
        // The Briefs title's row, below the empty Talks pane's two.
        let line: Vec<char> = screen(state)[2].chars().collect();
        let name: Vec<char> = name.chars().collect();
        let start = (0..line.len())
            .find(|at| line[*at..].starts_with(&name))
            .unwrap_or_else(|| panic!("{name:?} in {:?}", screen(state)[2]));
        let mut end = start + name.len();
        if line[end..].starts_with(&[' ', '(']) {
            end += line[end..].iter().position(|c| *c == ')').unwrap() + 1;
        }
        let cut = line[start..end].iter().position(|c| *c == '─' || *c == '╮');
        let end = cut.map_or(end, |cut| start + cut);
        u16::try_from(start).unwrap()..u16::try_from(end).unwrap()
    }

    /// What the view's tests can see of a state: for a click and the keys
    /// it stands for.
    fn seen(state: &State) -> (Source, (Panel, bool, Option<String>), usize, Vec<String>) {
        (
            state.source_of(Panel::Briefs),
            on(state),
            state.offset(state.source()),
            screen(state),
        )
    }

    #[test]
    fn a_click_on_a_briefs_tab_shows_it_as_its_keys_do() {
        // From each pane, the preview included, and from another tab for
        // `Briefs`: first, a middle and last column of the label.
        for start in ["", "3", "4", "0"] {
            for (name, from, keys) in [
                ("Parked", "", "2]"),
                ("Filed", "", "2]]"),
                ("Briefs", "]]", "2[["),
            ] {
                let state = press(press(mouse_state(100, 18), from), start);
                let columns = label(&state, name);
                let middle = columns.start + (columns.end - columns.start) / 2;
                for column in [columns.start, middle, columns.end - 1] {
                    let click = clicked(state.clone(), column, 2);
                    let keys = press(state.clone(), keys);
                    assert_eq!(seen(&click), seen(&keys), "{start:?} {name} {column}");
                    assert_eq!(click.focus(), Panel::Briefs);
                }
            }
        }
    }

    #[test]
    fn a_click_beside_a_label_only_focuses() {
        let state = press(press(mouse_state(100, 18), "]"), "3");
        let title: Vec<char> = screen(&state)[2].chars().collect();
        let labels = [
            label(&state, "Briefs"),
            label(&state, "Parked"),
            label(&state, "Filed"),
        ];
        // Every column of the top row of Briefs that is no label but the
        // one shown: the corners, `[1]`, the separators, the border after.
        let right = u16::try_from(title.iter().position(|c| *c == '╮').unwrap()).unwrap();
        for column in 0..=right {
            if labels[0].contains(&column) || labels[2].contains(&column) {
                continue;
            }
            let after = clicked(state.clone(), column, 2);
            assert_eq!(
                after.source_of(Panel::Briefs),
                Source::ParkedBriefs,
                "column {column}"
            );
            assert_eq!(after.focus(), Panel::Briefs, "column {column}");
        }
        // Just beside each label: the off-by-one columns.
        for columns in &labels {
            for column in [columns.start - 1, columns.end] {
                assert_eq!(
                    clicked(state.clone(), column, 2).source_of(Panel::Briefs),
                    Source::ParkedBriefs
                );
            }
        }
        // The titles of Chores and Backlog have no tabs: a click focuses.
        let state = press(mouse_state(100, 18), "]");
        for (row, panel) in [(11, Panel::Chores), (14, Panel::Backlog)] {
            for column in 0..45 {
                let after = clicked(state.clone(), column, row);
                assert_eq!(
                    (after.source_of(Panel::Briefs), after.focus()),
                    (Source::ParkedBriefs, panel)
                );
            }
        }
    }

    #[test]
    fn under_a_filter_the_labels_are_as_drawn_and_its_text_is_none() {
        let state = press(mouse_state(200, 18), "2/some");
        let state = state.step(Event::Key(Key::Enter)).0;
        let line = screen(&state)[2].clone();
        assert!(
            line.contains("Briefs (1/2) - Parked (0/0) - Filed  /some"),
            "{line}"
        );
        for (name, tab) in [
            ("Parked", Source::ParkedBriefs),
            ("Filed", Source::FiledBriefs),
        ] {
            let columns = label(&state, name);
            for column in columns {
                assert_eq!(
                    clicked(state.clone(), column, 2).source_of(Panel::Briefs),
                    tab
                );
            }
        }
        let filed = label(&state, "Filed");
        for column in filed.end..filed.end + 7 {
            assert_eq!(
                clicked(state.clone(), column, 2).source_of(Panel::Briefs),
                Source::OpenBriefs,
                "{column}"
            );
        }
        let on_filed = press(state.clone(), "]]");
        for column in label(&on_filed, "Briefs") {
            assert_eq!(
                clicked(on_filed.clone(), column, 2).source_of(Panel::Briefs),
                Source::OpenBriefs
            );
        }
    }

    #[test]
    fn a_cut_label_is_clickable_on_what_is_drawn_of_it() {
        // At 80 columns the title is cut inside `Filed`.
        let state = mouse_state(80, 24);
        let cut = label(&state, "Fil");
        assert!(
            !screen(&state)[2].contains("Filed"),
            "{}",
            screen(&state)[2]
        );
        for column in cut.clone() {
            assert_eq!(
                clicked(state.clone(), column, 2).source_of(Panel::Briefs),
                Source::FiledBriefs
            );
        }
        assert_eq!(
            clicked(state.clone(), cut.end, 2).source_of(Panel::Briefs),
            Source::OpenBriefs
        );
        // A width that cuts inside `Parked (0)`: that label clicks, and no
        // click reaches Filed.
        let (state, width) = (40..80)
            .map(|width| (mouse_state(width, 24), width))
            .find(|(state, _)| {
                let line = &screen(state)[2];
                line.contains("- Pa") && !line.contains("Parked (0)")
            })
            .expect("a width that cuts inside Parked");
        let cut = label(&state, "Pa");
        for column in cut.clone() {
            assert_eq!(
                clicked(state.clone(), column, 2).source_of(Panel::Briefs),
                Source::ParkedBriefs
            );
        }
        for column in cut.end..width {
            assert_eq!(
                clicked(state.clone(), column, 2).source_of(Panel::Briefs),
                Source::OpenBriefs,
                "{column}"
            );
        }
    }

    #[test]
    fn a_tab_click_does_nothing_where_a_key_is_waited_for() {
        let parked = |state: &State| label(state, "Parked").start;
        let waits = [
            press(mouse_state(100, 18), "4/item"),
            press(mouse_state(100, 18), "4x"),
            press(mouse_state(100, 18), "4?"),
        ];
        for state in waits {
            let column = label(&press(mouse_state(100, 18), "4"), "Parked").start;
            let (after, commands) = click(state.clone(), column, 2);
            assert_eq!(commands, Vec::<Command>::new());
            assert_eq!(
                (after.source_of(Panel::Briefs), screen(&after)),
                (Source::OpenBriefs, screen(&state))
            );
        }
        let (state, _) = press(mouse_state(100, 18), "4x").step(Event::Key(Key::Char('y')));
        let (state, _) = state.step(Event::Key(Key::Char('q')));
        assert!(state.quitting());
        let column = parked(&press(mouse_state(100, 18), "4"));
        let (after, commands) = click(state, column, 2);
        assert_eq!(
            (after.source_of(Panel::Briefs), commands),
            (Source::OpenBriefs, Vec::new())
        );
    }

    #[test]
    fn a_tab_click_clears_a_pending_g() {
        // On Filed, the Briefs tab's cursor on its second row; `g`, a click
        // on `Briefs (n)`, `g`: no `gg`.
        let state = press(mouse_state(100, 18), "j]]");
        let state = press(state, "g");
        let state = clicked(state.clone(), label(&state, "Briefs").start, 2);
        let state = press(state, "g");
        assert_eq!(state.source_of(Panel::Briefs), Source::OpenBriefs);
        assert_eq!(
            on(&state),
            on_row(Panel::Briefs, "127 reported  other-slug")
        );
    }

    #[test]
    fn the_wheel_moves_as_j_and_k() {
        let state = press(mouse_state(100, 18), "4");
        let wheel = |state: State, mouse| {
            let (state, commands) = state.step(Event::Mouse(mouse));
            assert_eq!(commands, Vec::<Command>::new());
            state
        };
        let state = wheel(state, Mouse::WheelDown);
        assert_eq!(on(&state), on_row(Panel::Backlog, "b2 item 2"));
        let state = wheel(wheel(state, Mouse::WheelDown), Mouse::WheelUp);
        assert_eq!(on(&state), on_row(Panel::Backlog, "b2 item 2"));
        assert_eq!(
            on(&wheel(state.clone(), Mouse::WheelDown)),
            on(&press(state, "j"))
        );
    }

    /// A talk on two files, open and filed (lint reports it): `e` on the
    /// filed one opens that file, not its namesake in `talks/`.
    #[test]
    fn e_on_a_talk_opens_its_own_file_not_its_namesake() {
        let data = with_talks(vec![
            talk(3, TalkStatus::Discussing, "Open", None),
            talk(3, TalkStatus::Filed, "Filed", None),
        ]);
        let open = press(state_of(data, 100, 24), "1");
        let filed = press(open.clone(), "]");
        for (state, path) in [(open, "shop/talks/t3.md"), (filed, "shop/talks/done/t3.md")] {
            let (_, commands) = state.step(Event::Key(Key::Char('e')));
            assert!(
                matches!(&commands[..], [Command::Edit { path: at, .. }] if at.to_string() == path),
                "{commands:?}"
            );
        }
    }
}
