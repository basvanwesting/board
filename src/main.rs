use std::io::{self, IsTerminal, Read, Write};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::process::ExitCode;

use board::board::{BuildReview, ReviewStage, Reviewing};
use board::roster::{OneOff, Pick, Roster, Tier};
use board::run::{Asked, Setting};
use board::talk::TalkStatus;
use board::{
    Board, Body, BriefId, BriefRow, CheckChange, ChoreId, CommitCheck, DEFAULT_GROUP, EmptyText,
    Env, Error, Exit, ItemId, Line, ListId, ListKind, ListRow, NewBacklog, NewChore, Next,
    Planning, Queueing, Shown, Slug, Snapshot, TalkFrom, TalkId, TalkRow, Text,
};
use clap::{ArgGroup, Args, Parser, Subcommand, ValueEnum};

/// A file-based board for a planner/worker pair of coding agents and their
/// user. Without a command: the board, as a TUI on a terminal.
#[derive(Parser)]
#[command(name = "board", disable_help_subcommand = true)]
struct Cli {
    /// The board of this project, not of the repository the command runs in
    /// (also: BOARD)
    #[arg(long, global = true, value_name = "NAME")]
    board: Option<String>,
    /// Commit on the board-data clone only, no fetch and no push: for a
    /// sweep of many writes, published by one `board sync` after. Not for
    /// `add`, `new brief`, `next` and `sync`, which need the remote, nor for
    /// a brief's commands (`queue`, `park`, `block`, `report`, and `amend`,
    /// `file`, `after` and `drop` of a brief), whose status another session
    /// reads
    #[arg(long, global = true)]
    local: bool,
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// List the open talks, the open briefs, the chores and the backlog, or
    /// one of the four
    Ls {
        kind: Option<Kind>,
        /// The briefs shown with this word: a status, or `unpushed` (filed,
        /// with commits not yet pushed); `filed` lists the other filed ones.
        /// With `talks`: discussing, asked or filed
        #[arg(long, value_name = "STATUS")]
        status: Option<String>,
    },
    /// Print a brief's, a chore's, a backlog item's or a talk's file, as
    /// stored
    Show {
        /// Like 128, c12, b41 or t7
        id: ItemId,
    },
    /// Check the board's files: `ok`, or a line per finding
    Lint,
    /// Write a new draft brief: its header and the sections to fill, or
    /// with --body the body on stdin; prints its path
    New {
        #[command(subcommand)]
        item: NewItem,
    },
    /// Hand a draft brief to the worker, or put a queued brief first
    #[command(group(ArgGroup::new("which").required(true).args(["id", "parked"])))]
    Queue {
        /// Like 128: a draft or a parked brief, or a queued one with --first
        id: Option<BriefId>,
        /// Every parked brief of the project, in one commit; no id and no
        /// other flag
        #[arg(long, conflicts_with_all = ["id", "after", "first", "tier", "planner", "plan_reviewer"])]
        parked: bool,
        /// What it waits on: `next` skips it until that brief is reported or
        /// filed, or that chore or backlog item is gone
        #[arg(long, value_name = "ID")]
        after: Option<ItemId>,
        /// First in the queue, before every brief queued; also on a brief
        /// queued already, alone. The latest --first wins
        #[arg(long)]
        first: bool,
        /// The tier of agent `board run` starts it on: fast, standard or
        /// deep. Without it fast for a light brief, else standard
        #[arg(long, value_name = "TIER")]
        tier: Option<Tier>,
        #[command(flatten)]
        planning: PlanningArgs,
    },
    /// Park a written draft in briefs/parked/ until the owner's word queues
    /// it (`queue <id>`, or `queue --parked` for all)
    Park {
        /// Like 128
        id: BriefId,
        /// What it waits on, as for `queue`
        #[arg(long, value_name = "ID")]
        after: Option<ItemId>,
        /// The tier of agent it asks for, as for `queue`
        #[arg(long, value_name = "TIER")]
        tier: Option<Tier>,
        #[command(flatten)]
        planning: PlanningArgs,
    },
    /// Claim the first queued brief that waits on nothing; prints its path,
    /// or `queue empty` (with what the queued briefs wait on, if any).
    /// Refused while a brief is started or blocked: one run at a time
    Next,
    /// Claim as `next` does and start the brief's worker on the first
    /// installed agent of the roster of the tier it asks for, or above; wait
    /// for the run to end. A run that ends with the brief still started is
    /// continued once, then restarted once, in this call. Then print
    /// `<id> reported`, `<id> blocked` or `<id> started: the run ended
    /// without a report (exit <n>); tried <runs>`, and the file the last
    /// run's output went to. The run ends with this command
    Run {
        /// Continue the run of this started brief (its `builder:` and `run:`)
        /// with LINE, in place of a claim; a brief whose run cannot be
        /// continued gets a new run, as with --restart
        #[arg(long = "continue", value_name = "ID")]
        resume: Option<BriefId>,
        /// Start a new run of this started brief after its previous run ended
        #[arg(long, value_name = "ID", conflicts_with = "resume")]
        restart: Option<BriefId>,
        /// With --continue: the line the run is continued with, else board's
        /// own (read the brief, continue or block); use `--` before it when it
        /// starts with a dash or matches a board option, such as `--help`
        #[arg(requires = "resume", allow_hyphen_values = true)]
        line: Option<String>,
    },
    /// Stop on a started brief with a question, put under ## Questions
    Block {
        /// Like 128
        id: BriefId,
        /// No `## ` line outside a code fence; use `###`
        question: Text,
    },
    /// Append stdin under a brief's ## Amendments (a blocked brief resumes),
    /// to a talk as the owner's words (an asked talk resumes), or to a
    /// chore's or backlog item's body after a blank line: Markdown, stored
    /// as given. With --replace, stdin in place of a body
    Amend {
        /// Like 128, c12, b41 or t7
        id: ItemId,
        /// Make stdin the item's body in place of the one it has; empty
        /// stdin removes it. For a draft or a parked brief, all of its file
        /// under the header. Not for a talk or a queued or later brief: its
        /// turns or amendments are a record of what was decided when
        #[arg(long)]
        replace: bool,
    },
    /// Make stdin the started brief's ## Report
    Report {
        /// Like 128
        id: BriefId,
        /// Extra build reviewers, appended to recorded names in comma-separated order
        #[arg(long, value_name = "NAMES", value_delimiter = ',')]
        build_reviewer: Option<Vec<Line>>,
        /// Refuse if a draft, queued or parked brief waits on this brief
        #[arg(long)]
        not_built: bool,
    },
    /// Check a reported brief's commits and move it to briefs/done/.
    /// Or file a talk with its outcome and move it to talks/done/, naming
    /// the briefs that waited on it
    File {
        /// Like 128 or t7
        id: ItemId,
        /// A talk's outcome, its last entry: the briefs it yielded, the
        /// backlog item it was set aside as, or that it was dropped. Required
        /// for a talk, refused for a brief
        outcome: Option<Text>,
        /// The brief changed nothing in the repository: no commit with its
        /// `Brief: <id>` trailer is asked for
        #[arg(long, conflicts_with = "not_built")]
        no_commits: bool,
        /// File as not built when a premise failed, without checking commits
        #[arg(long)]
        not_built: bool,
    },
    /// Append stdin to a talk as the planner's question; the talk waits on
    /// the owner then (asked)
    Ask {
        /// Like t7
        id: TalkId,
    },
    /// Add a chore, a backlog item or a talk; prints its new id
    Add {
        #[command(subcommand)]
        item: AddItem,
    },
    /// Delete chores that are done; names the briefs that waited on them
    Done {
        /// Like c12
        #[arg(required = true)]
        ids: Vec<ChoreId>,
    },
    /// Delete backlog items that are dropped or exhausted into briefs, and
    /// draft or parked briefs that are not to be built. Refused while a
    /// draft, queued or parked brief waits on one
    Drop {
        /// Like b41 or 128
        #[arg(required = true)]
        ids: Vec<ItemId>,
    },
    /// Change a chore's, backlog item's or open talk's title, a chore's
    /// check, or both. Its id, group, reference, body and other keys stay
    // The group alone would print `<TEXT|--check <CHECK>> <ID>`, as if
    // the text came first.
    #[command(
        group(ArgGroup::new("change").required(true).multiple(true).args(["text", "check"])),
        override_usage = "board retitle <ID> [TEXT] [--check <CHECK>]"
    )]
    Retitle {
        /// Like c12, b41 or t7
        id: ItemId,
        /// The new title
        text: Option<Line>,
        /// A chore's new check, how to see that it is done; "" removes it
        #[arg(long)]
        check: Option<String>,
    },
    /// Put chores and backlog items into a group, in one commit: a new
    /// name makes a new group, and one no item names is gone
    Group {
        /// Like c12 or b41
        #[arg(required = true)]
        ids: Vec<ListId>,
        /// The group's name
        #[arg(long, value_name = "NAME")]
        to: Line,
    },
    /// Make a chore, a backlog item or a draft, parked or queued brief wait
    /// on another item of the board, or on nothing
    #[command(group(ArgGroup::new("wait").required(true).args(["target", "none"])))]
    After {
        /// Like 128, c12 or b41
        id: ItemId,
        /// What it waits on, like 128, c12 or b41
        target: Option<ItemId>,
        /// Wait on nothing: the `after:` line goes
        #[arg(long)]
        none: bool,
    },
    /// Bring the board-data clone and the remote to the same commit
    Sync,
    /// Print the roster of agents, agents.md at the board-data clone's root,
    /// a line per agent as stored, `(not installed)` after one whose harness
    /// is not on the PATH. Needs no project
    Agents,
    /// Ask one agent of the roster a one-off, in this directory:
    /// stdin is the prompt, stdout the answer alone; on stderr who answered,
    /// and who was passed over or failed. Writes nothing on the board and
    /// needs no project
    #[command(group(ArgGroup::new("which").required(true).args(["name", "tier"])))]
    Agent {
        /// The agent's name in the roster: that one answers or the command
        /// fails
        name: Option<String>,
        /// Agents with the agent role, lowest fitting tier first, shuffled
        /// by supplier then by entry: fast, standard or deep
        #[arg(long, conflicts_with = "name")]
        tier: Option<Tier>,
        /// With --tier: agents of this supplier last, after every other
        /// (an adversarial review by another supplier)
        #[arg(long, requires = "tier", value_name = "SUPPLIER")]
        not_supplier: Option<String>,
    },
    /// Ask for a review of a pending diff or draft report at the builder's
    /// tier or above, or with --brief a fresh read of the draft brief.
    /// Other suppliers go first. A follow-up in the same stage (and,
    /// for a build, the same worker run) continues the reviewer's session
    /// when it can, and selects afresh when it cannot
    #[command(group(ArgGroup::new("draft_source").multiple(true).args(["note", "source"])))]
    Review {
        /// The brief's number, like 128
        id: BriefId,
        /// Read a builder's or planner's note from stdin
        #[arg(long)]
        note: bool,
        /// Print the review prompt with any diff inline, without starting a reviewer
        #[arg(long)]
        prompt: bool,
        /// Ask another reviewer: the stage's session is not continued, and
        /// the reviewer that answered before comes after the others
        #[arg(long, conflicts_with = "prompt")]
        fresh: bool,
        /// Review the stored draft brief with a deep reader, using --source or --note
        #[arg(long, requires = "draft_source")]
        brief: bool,
        /// With --brief: include this Source record and its from: chain (repeatable)
        #[arg(long, requires = "brief", value_name = "ID")]
        source: Vec<ItemId>,
        /// Review a draft report read from stdin, with any pending diff
        #[arg(long, conflicts_with_all = ["brief", "note"])]
        report: bool,
        /// With --brief: place this supplier last, overriding the planner's supplier
        #[arg(long, requires = "brief", value_name = "SUPPLIER")]
        not_supplier: Option<String>,
    },
    /// Convert the project's chores.md and backlog.md, the storage before item files, to a file per item, and bring the item files up to date (a `group:` line on each, no `order:`), in one write; while a list file is there every other command is refused on the project
    Migrate,
    /// Rewrite the briefs of every project of the clone, in every status
    /// directory, to the header names `builder:`, `build-reviewer:` and
    /// `tier:` (from `agent:`, `reviewer:` and `worker:`) and the header's
    /// one order, in one commit;
    /// once, after installing the board that reads the new names. Refused,
    /// nothing written, while a brief has both an old name and its new one.
    /// Needs no project
    MigrateBriefs,
}

#[derive(Args)]
struct PlanningArgs {
    /// Roster name of the planner (defaults to BOARD_AGENT for a missing planner)
    #[arg(long, value_name = "NAME")]
    planner: Option<Line>,
    /// Extra draft reviewers, appended to recorded names in comma-separated order
    #[arg(long, value_name = "NAMES", value_delimiter = ',')]
    plan_reviewer: Option<Vec<Line>>,
}

impl PlanningArgs {
    fn with_default<'a>(&'a self, default_planner: Option<&'a Line>) -> Planning<'a> {
        Planning {
            planner: self.planner.as_ref(),
            default_planner,
            plan_reviewer: self.plan_reviewer.as_deref(),
        }
    }
}

#[derive(Subcommand)]
enum NewItem {
    /// A brief, numbered after every brief the project ever had
    Brief {
        /// Like fix-login: a-z and 0-9, words joined by dashes
        slug: Slug,
        /// A light brief: no design of the planner's and no fresh read;
        /// `light: true` in its header, `(light)` on its row, and the fixed
        /// lines of a light brief in its sections
        #[arg(long)]
        light: bool,
        /// Read the body from stdin, from the `# ` title line on, in place
        /// of the sections to fill: Markdown, stored as given
        #[arg(long)]
        body: bool,
    },
}

#[derive(Subcommand)]
enum AddItem {
    /// An action of the user's, in a group, with how to see that it is done
    /// when its title does not show it
    Chore {
        text: Line,
        /// The group it is listed under; a new name makes a new group
        #[arg(long, default_value = DEFAULT_GROUP)]
        group: Line,
        /// How to see that it is done, when the title does not show it
        #[arg(long)]
        check: Option<Line>,
        /// What it waits on, like 128, c12 or b41: shown, never enforced
        #[arg(long, value_name = "ID")]
        after: Option<ItemId>,
        /// The item it came from, like 128
        #[arg(long, value_name = "ID")]
        from: Option<ItemId>,
        /// Read the chore's body from stdin: Markdown, stored as given
        #[arg(long)]
        body: bool,
    },
    /// A feature under discussion: stdin is the owner's words, its first
    /// entry; the title follows the talk (`retitle`)
    Talk {
        text: Line,
        /// The brief or backlog item it asks about, like 128 or b41: stdin
        /// is then the planner's question, quoting what it asks about, and
        /// the talk starts asked
        #[arg(long, value_name = "ID")]
        from: Option<TalkFrom>,
    },
    /// An item for later, in a group
    Backlog {
        text: Line,
        /// The group it is listed under; a new name makes a new group
        #[arg(long, default_value = DEFAULT_GROUP)]
        group: Line,
        /// What it waits on, like 128, c12 or b41: shown, never enforced
        #[arg(long, value_name = "ID")]
        after: Option<ItemId>,
        /// The item it came from, like 128
        #[arg(long, value_name = "ID")]
        from: Option<ItemId>,
        /// Read the item's body from stdin: Markdown, stored as given
        #[arg(long)]
        body: bool,
    },
}

#[derive(Clone, Copy, ValueEnum)]
enum Kind {
    Talks,
    Briefs,
    Chores,
    Backlog,
}

/// What `ls` lists. `--status` goes with briefs and talks only, each with
/// its own words, and after this type nothing can ask for the chores of a
/// status.
enum Selection {
    /// The four blocks, each under its head.
    Board,
    Talks(Option<TalkStatus>),
    Briefs(Option<Shown>),
    List(ListKind),
}

impl Selection {
    /// `--status` is read here and not by clap: `filed` is a word of both
    /// kinds, and which one it is depends on the kind beside it.
    fn new(kind: Option<Kind>, status: Option<String>) -> Result<Selection, Error> {
        let wrong = |why: String| Error::Usage(format!("--status: {why}"));
        match (kind, status) {
            (None, None) => Ok(Selection::Board),
            (None | Some(Kind::Briefs), status) => status
                .map(|word| word.parse::<Shown>().map_err(|why| wrong(why.to_string())))
                .transpose()
                .map(Selection::Briefs),
            (Some(Kind::Talks), status) => status
                .map(|word| {
                    word.parse::<TalkStatus>()
                        .map_err(|why| wrong(why.to_string()))
                })
                .transpose()
                .map(Selection::Talks),
            (Some(Kind::Chores), None) => Ok(Selection::List(ListKind::Chores)),
            (Some(Kind::Backlog), None) => Ok(Selection::List(ListKind::Backlog)),
            (Some(Kind::Chores | Kind::Backlog), Some(_)) => Err(Error::Usage(
                "--status is for briefs and talks; chores and backlog items have no status"
                    .to_owned(),
            )),
        }
    }
}

fn main() -> ExitCode {
    let cli = match Cli::try_parse() {
        Ok(cli) => cli,
        Err(error) => return usage(&error),
    };
    let (out, exit) = match run(cli) {
        Ok(result) => result,
        Err(error) => {
            complain(&error.to_string());
            return error.exit().into();
        }
    };
    // One checked write, never `println!`: that one panics when the reader
    // has gone (`board ls | head -1`). A reader that stopped reading has
    // what it wanted, so a closed pipe is a quiet success.
    let mut stdout = io::stdout().lock();
    match stdout.write_all(&out).and_then(|()| stdout.flush()) {
        Ok(()) => exit.into(),
        Err(error) if error.kind() == io::ErrorKind::BrokenPipe => Exit::Ok.into(),
        Err(error) => {
            complain(&format!("cannot write the output: {error}"));
            Exit::Failure.into()
        }
    }
}

/// One line on stderr. That it arrives is not checked: there is nowhere left
/// to say that it did not.
fn complain(message: &str) {
    let _ = writeln!(io::stderr().lock(), "board: {message}");
}

/// What clap makes of a command line it does not run: the help, or an error.
fn usage(error: &clap::Error) -> ExitCode {
    if !error.use_stderr() {
        // `--help`, on stdout; clap ignores a closed pipe itself.
        let _ = error.print();
        return Exit::Ok.into();
    }
    // clap's own text (what is wrong, the usage line), under the prefix
    // every other message of the tool has.
    let text = error.render().to_string();
    let text = text.strip_prefix("error: ").unwrap_or(&text);
    complain(text.trim_end());
    Exit::Usage.into()
}

/// The command's stdout and exit code.
fn run(cli: Cli) -> Result<(Vec<u8>, Exit), Error> {
    // What is wrong with the command line comes before what is wrong with
    // the machine, and before stdin is read.
    refuse_local(&cli)?;
    let local = cli.local;
    let command = match cli.command {
        // The plain board when piped: what an agent or a script reads.
        None if io::stdout().is_terminal() => Run::Tui,
        None => Run::Ls(Selection::Board),
        Some(Command::Ls { kind, status }) => Run::Ls(Selection::new(kind, status)?),
        Some(Command::Show { id }) => Run::Show(id),
        Some(Command::Lint) => Run::Lint,
        Some(Command::New {
            item: NewItem::Brief { slug, light, body },
        }) => Run::NewBrief(
            slug,
            light,
            body.then(|| stdin_text("new brief --body")).transpose()?,
        ),
        Some(Command::Queue { id: None, .. }) => Run::QueueParked,
        Some(Command::Queue {
            id: Some(id),
            after,
            first,
            tier,
            planning,
            ..
        }) => Run::Queue(id, after, first, tier, planning),
        Some(Command::Park {
            id,
            after,
            tier,
            planning,
        }) => Run::Park(id, after, tier, planning),
        Some(Command::Next) => Run::Next,
        Some(Command::Run {
            resume,
            restart,
            line,
        }) => Run::Worker(match (resume, restart, line) {
            (None, None, _) => Asked::Next,
            (None, Some(id), _) => Asked::Restart(id),
            (Some(id), _, None) => Asked::Continue { id, line: None },
            (Some(id), _, Some(line)) if !line.trim().is_empty() => Asked::Continue {
                id,
                line: Some(line),
            },
            (Some(id), _, Some(_)) => {
                return Err(Error::Usage(format!(
                    "run --continue {id}: the line is empty; it is what the run is continued with"
                )));
            }
        }),
        Some(Command::Block { id, question }) => Run::Block(id, question),
        Some(Command::Amend { id, replace }) => amend(id, replace)?,
        Some(Command::Ask { id }) => Run::Ask(id, stdin_text(&format!("ask {id}"))?),
        Some(Command::Report {
            id,
            build_reviewer,
            not_built,
        }) => Run::Report(
            id,
            stdin_text(&format!("report {id}"))?,
            build_reviewer,
            not_built,
        ),
        Some(Command::File {
            id,
            outcome,
            no_commits,
            not_built,
        }) => file(id, outcome, no_commits, not_built)?,
        Some(Command::Add {
            item:
                AddItem::Chore {
                    text,
                    group,
                    check,
                    after,
                    from,
                    body,
                },
        }) => Run::AddChore(NewChore {
            text,
            group,
            check,
            after,
            from,
            body: stdin_body(body, "add chore")?,
        }),
        Some(Command::Add {
            item: AddItem::Talk { text, from },
        }) => Run::AddTalk(text, stdin_text("add talk")?, from),
        Some(Command::Add {
            item:
                AddItem::Backlog {
                    text,
                    group,
                    after,
                    from,
                    body,
                },
        }) => Run::AddBacklog(NewBacklog {
            text,
            group,
            after,
            from,
            body: stdin_body(body, "add backlog")?,
        }),
        Some(Command::Done { ids }) => Run::Done(ids),
        Some(Command::Drop { ids }) => Run::Drop(drop_ids(ids)?),
        Some(Command::Group { ids, to }) => Run::Group(ids, to),
        Some(Command::After { id, target, none }) => {
            Run::After(id, if none { None } else { target })
        }
        Some(Command::Retitle { id, text, check }) => retitle(id, text, check)?,
        Some(Command::Sync) => Run::Sync,
        Some(Command::Migrate) => Run::Migrate,
        Some(Command::MigrateBriefs) => Run::MigrateBriefs,
        Some(Command::Agents) => Run::Agents,
        Some(Command::Agent {
            name,
            tier,
            not_supplier,
        }) => {
            let pick = match (name, tier) {
                (Some(name), _) => Pick::Name(name),
                (None, Some(tier)) => Pick::Tier { tier, not_supplier },
                (None, None) => unreachable!("clap requires one of the two"),
            };
            Run::Agent(pick, stdin_prompt("agent")?)
        }
        Some(Command::Review {
            id,
            note,
            prompt,
            fresh,
            brief,
            source,
            report,
            not_supplier,
        }) => {
            let stage = if brief {
                Reviewed::Brief {
                    sources: source,
                    note: note
                        .then(|| stdin_prompt("review --brief --note"))
                        .transpose()?,
                    not_supplier,
                }
            } else if report {
                Reviewed::Report(stdin_prompt("review --report")?)
            } else {
                Reviewed::Diff(note.then(|| stdin_prompt("review --note")).transpose()?)
            };
            Run::Review {
                id,
                stage,
                fresh,
                preview: prompt,
            }
        }
    };
    // A note is written as it comes, before the command goes on: `waiting
    // for lock` has to show while the command waits.
    let notes = Box::new(|note: board::Note| complain(&note.to_string()));
    let line = |text: String| Ok((format!("{text}\n").into_bytes(), Exit::Ok));
    let env = Env::from_process(cli.board)?;
    // The roster is no project's (`roster.rs`), so these two ask for none:
    // they run anywhere, the clone's root included, and `--board` names
    // nothing they read.
    let root = env.cwd.join(&env.root);
    let path = std::env::var_os("PATH");
    let state = env.state.clone();
    let default_planner = std::env::var_os("BOARD_AGENT");
    match command {
        Run::Agents => {
            let roster = Roster::load(&root)?;
            let mut out = String::new();
            for agent in roster.agents() {
                out.push_str(&agent.line);
                if !agent.installed(path.as_deref()) {
                    out.push_str("  (not installed)");
                }
                out.push('\n');
            }
            return Ok((out.into_bytes(), Exit::Ok));
        }
        Run::Agent(pick, prompt) => {
            let roster = Roster::load(&root)?;
            let answer = roster.ask(
                OneOff::Agent,
                &pick,
                &prompt,
                &env.cwd,
                path.as_deref(),
                &|note| complain(&note),
            )?;
            return line(answer);
        }
        _ => {}
    }
    if matches!(command, Run::MigrateBriefs) {
        return line(Board::migrate_briefs(&env, &*notes)?);
    }
    // The one command the board-data clone itself takes (`Board::sync_in_clone`).
    if matches!(command, Run::Sync) && Board::sync_in_clone(&env, &*notes)? {
        return line("synced".to_owned());
    }
    let board = Board::open(env, notes)?;
    let board = if local { board.local() } else { board };
    match command {
        Run::Tui => {
            board::tui::run(board)?;
            Ok((Vec::new(), Exit::Ok))
        }
        Run::Ls(selection) => Ok((ls(&board.snapshot()?, &selection), Exit::Ok)),
        Run::Show(id) => Ok((board.show(id)?, Exit::Ok)),
        Run::Review {
            id,
            stage,
            fresh,
            preview,
        } => {
            let stage = match &stage {
                Reviewed::Diff(note) => ReviewStage::Build(BuildReview::Diff(note.as_deref())),
                Reviewed::Report(report) => ReviewStage::Build(BuildReview::Report(report)),
                Reviewed::Brief {
                    sources,
                    note,
                    not_supplier,
                } => ReviewStage::Brief {
                    sources,
                    note: note.as_deref(),
                    not_supplier: not_supplier.as_deref(),
                    default_planner: default_planner.as_deref(),
                },
            };
            let result = board.review(
                id,
                &Reviewing {
                    stage,
                    fresh,
                    preview,
                    path: path.as_deref(),
                    notes: &|note| complain(&note),
                },
            )?;
            if preview {
                Ok((result.into_bytes(), Exit::Ok))
            } else {
                line(result)
            }
        }
        Run::NewBrief(slug, light, body) => Ok((
            path_line(&board.new_brief(&slug, light, body.as_ref())?),
            Exit::Ok,
        )),
        Run::Queue(id, after, first, tier, planning) => line(board.queue(
            id,
            Queueing {
                after,
                first,
                tier,
                planning:
                    planning.with_default(Env::planner_name(default_planner.as_deref())?.as_ref()),
            },
        )?),
        Run::QueueParked => line(board.queue_parked()?),
        Run::Park(id, after, tier, planning) => line(board.park(
            id,
            after,
            tier,
            planning.with_default(Env::planner_name(default_planner.as_deref())?.as_ref()),
        )?),
        Run::Worker(asked) => {
            let setting = Setting {
                path: path.as_deref(),
                state: &state,
                notes: &|note| complain(&note),
            };
            let (said, exit) = board::run::run(&board, &setting, asked)?;
            Ok((format!("{said}\n").into_bytes(), exit))
        }
        Run::Next => match board.next()? {
            Next::Claimed(path) => Ok((path_line(&path), Exit::Ok)),
            Next::Nothing(said) => line(said),
        },
        Run::Block(id, question) => {
            board.block(id, &question)?;
            line(format!("blocked {id}"))
        }
        Run::Amend(id, text) => line(board.amend(id, &text)?),
        Run::ReplaceBrief(id, text) => line(board.replace_brief(id, &text)?),
        Run::AmendItem(id, body, replace) => line(board.amend_item(id, &body, replace)?),
        Run::Report(id, text, build_reviewer, not_built) => {
            board.report(id, &text, build_reviewer.as_deref(), not_built)?;
            line(format!("reported {id}"))
        }
        Run::File(id, check) => line(board.file(id, check)?.to_string()),
        Run::FileTalk(id, outcome) => line(board.file_talk(id, &outcome)?),
        Run::AddTalk(title, words, from) => line(board.add_talk(&title, &words, from)?.to_string()),
        Run::Ask(id, question) => line(board.ask(id, &question)?),
        Run::AmendTalk(id, text) => line(board.amend_talk(id, &text)?),
        Run::RetitleTalk(id, title) => line(board.retitle_talk(id, &title)?),
        Run::AddChore(new) => line(board.add_chore(&new)?.to_string()),
        Run::AddBacklog(new) => line(board.add_backlog(&new)?.to_string()),
        Run::Done(ids) => line(board.done(&ids)?),
        Run::Drop(ids) => line(board.drop_items(&ids)?),
        Run::Group(ids, to) => line(board.group(&ids, &to)?),
        Run::After(id, target) => line(board.after(id, target)?),
        Run::Retitle(id, text, check) => line(board.retitle(id, text.as_ref(), check.as_ref())?),
        Run::Sync => {
            board.sync()?;
            line("synced".to_owned())
        }
        Run::Migrate => line(board.migrate()?),
        Run::Agents | Run::Agent(..) | Run::MigrateBriefs => {
            unreachable!("run above, before the board is opened")
        }
        Run::Lint => {
            let findings = board.lint()?;
            if findings.is_empty() {
                Ok((b"ok\n".to_vec(), Exit::Ok))
            } else {
                let lines: String = findings
                    .iter()
                    .map(|finding| format!("{finding}\n"))
                    .collect();
                Ok((lines.into_bytes(), Exit::Refused))
            }
        }
    }
}

/// `--local` where it does not fit, as a usage error: a write that needs
/// the remote, the one that publishes, a brief's hand-off, and what writes
/// nothing.
///
/// Decided from the command line alone, so it comes before stdin is read
/// and before the environment, and `mod docs` asks the same of every
/// invocation the README and the skill name. The four refereed commands
/// are a second list beside their `Board::refereed` calls; the write loop
/// holds the two together (a refereed command run with the flag still
/// allocates nothing: `sync::Offline::Asked`). The TUI is refused with the
/// plain board: it decides per action (its `d` and `x` stay on the clone
/// and the sync after them follows by itself; `F` and `Q` go out), and a
/// flag would make `F` and `Q` local too. A brief's commands are refused,
/// `amend`, `file` and `after` by the kind in the ID, and `drop` when a
/// brief is among its IDs: the planner and the worker, on another machine
/// too, act on a brief's status, and one left on the clone shows them the
/// old one (a
/// `reported` never seen, the brief still `started`). A note on exit was
/// passed over for that reason: the other session still sees the old
/// status. So the flag stays a sweep's flag, for chores, backlog items
/// and talks. An exhaustive match, so a new command is sorted here when it
/// is added.
fn refuse_local(cli: &Cli) -> Result<(), Error> {
    if !cli.local {
        return Ok(());
    }
    let needs_remote = |what: &str| {
        Err(Error::Usage(format!(
            "{what} --local: {what} needs the remote (it is pushed or refused), \
             so run it without --local"
        )))
    };
    let hands_off = |what: &str| {
        Err(Error::Usage(format!(
            "{what} --local: another session reads a brief's status, on another machine too, \
             so run it without --local"
        )))
    };
    let writes_nothing = |what: &str| {
        Err(Error::Usage(format!(
            "{what} --local: --local is for a command that writes, and {what} writes nothing"
        )))
    };
    match &cli.command {
        None => Err(Error::Usage(
            "board --local: --local is for a write command, not the board itself \
             (the TUI, or the plain board when piped)"
                .to_owned(),
        )),
        Some(Command::Ls { .. }) => writes_nothing("ls"),
        Some(Command::Show { .. }) => writes_nothing("show"),
        Some(Command::Lint) => writes_nothing("lint"),
        Some(Command::Agents) => writes_nothing("agents"),
        Some(Command::Agent { .. }) => writes_nothing("agent"),
        Some(Command::Review { .. }) => writes_nothing("review"),
        Some(Command::New {
            item: NewItem::Brief { .. },
        }) => needs_remote("new brief"),
        Some(Command::Add {
            item: AddItem::Chore { .. },
        }) => needs_remote("add chore"),
        Some(Command::Add {
            item: AddItem::Backlog { .. },
        }) => needs_remote("add backlog"),
        Some(Command::Add {
            item: AddItem::Talk { .. },
        }) => needs_remote("add talk"),
        Some(Command::Next) => needs_remote("next"),
        Some(Command::Run { resume: None, .. }) => needs_remote("run"),
        Some(Command::Run { .. }) => hands_off("run --continue"),
        Some(Command::MigrateBriefs) => Err(Error::Usage(
            "migrate-briefs --local: it needs the remote; run it without --local".to_owned(),
        )),
        Some(Command::Sync) => Err(Error::Usage(
            "sync --local: sync is the command that publishes what --local left on the clone; \
             run it without --local"
                .to_owned(),
        )),
        Some(Command::Queue { .. }) => hands_off("queue"),
        Some(Command::Park { .. }) => hands_off("park"),
        Some(Command::Block { .. }) => hands_off("block"),
        Some(Command::Report { .. }) => hands_off("report"),
        Some(Command::Amend {
            id: ItemId::Brief(_),
            ..
        }) => hands_off("amend"),
        Some(Command::File {
            id: ItemId::Brief(_),
            ..
        }) => hands_off("file"),
        Some(Command::After {
            id: ItemId::Brief(_),
            ..
        }) => hands_off("after"),
        Some(Command::Drop { ids }) if ids.iter().any(|id| matches!(id, ItemId::Brief(_))) => {
            hands_off("drop")
        }
        Some(
            Command::Amend { .. }
            | Command::Ask { .. }
            | Command::File { .. }
            | Command::Done { .. }
            | Command::Drop { .. }
            | Command::Retitle { .. }
            | Command::Group { .. }
            | Command::After { .. }
            | Command::Migrate,
        ) => Ok(()),
    }
}

/// A command line that says what to do.
/// The stage `board review` was asked for, with what stdin gave it.
enum Reviewed {
    Diff(Option<String>),
    Report(String),
    Brief {
        sources: Vec<ItemId>,
        note: Option<String>,
        not_supplier: Option<String>,
    },
}

enum Run {
    Tui,
    Ls(Selection),
    Show(ItemId),
    Lint,
    NewBrief(Slug, bool, Option<Text>),
    Queue(BriefId, Option<ItemId>, bool, Option<Tier>, PlanningArgs),
    QueueParked,
    Park(BriefId, Option<ItemId>, Option<Tier>, PlanningArgs),
    Next,
    Worker(Asked),
    Block(BriefId, Text),
    Amend(BriefId, Text),
    ReplaceBrief(BriefId, Text),
    AmendItem(ListId, Body, bool),
    AmendTalk(TalkId, Text),
    Ask(TalkId, Text),
    Report(BriefId, Text, Option<Vec<Line>>, bool),
    File(BriefId, CommitCheck),
    FileTalk(TalkId, Text),
    AddChore(NewChore),
    AddTalk(Line, Text, Option<TalkFrom>),
    AddBacklog(NewBacklog),
    Done(Vec<ChoreId>),
    Drop(Vec<ItemId>),
    Group(Vec<ListId>, Line),
    After(ItemId, Option<ItemId>),
    Retitle(ListId, Option<Line>, Option<CheckChange>),
    RetitleTalk(TalkId, Line),
    Sync,
    Migrate,
    MigrateBriefs,
    Agents,
    Agent(Pick, String),
    Review {
        id: BriefId,
        stage: Reviewed,
        fresh: bool,
        preview: bool,
    },
}

/// `retitle`: what the command line alone rules out is a usage error, before
/// the board is read.
fn retitle(id: ItemId, text: Option<Line>, check: Option<String>) -> Result<Run, Error> {
    let what = format!("retitle {id}");
    let check = check
        .map(|check| {
            if check.trim().is_empty() {
                Ok(CheckChange::Remove)
            } else {
                Line::new(&check)
                    .map(CheckChange::Set)
                    .map_err(|why| Error::Usage(format!("{what}: --check: {why}")))
            }
        })
        .transpose()?;
    match id {
        ItemId::Brief(_) => Err(Error::Usage(format!(
            "{what}: a brief's title is in its file and its slug in the file name; \
             retitle is for a chore or a backlog item"
        ))),
        ItemId::Backlog(_) if check.is_some() => {
            Err(Error::Usage(format!("{what}: a backlog item has no check")))
        }
        ItemId::Talk(_) if check.is_some() => {
            Err(Error::Usage(format!("{what}: a talk has no check")))
        }
        ItemId::Chore(chore) => Ok(Run::Retitle(ListId::Chore(chore), text, check)),
        ItemId::Backlog(backlog) => Ok(Run::Retitle(ListId::Backlog(backlog), text, check)),
        ItemId::Talk(talk) => text
            .map(|text| Run::RetitleTalk(talk, text))
            .ok_or_else(|| Error::Usage(format!("{what}: the new title is missing"))),
    }
}

/// `file` of a brief, with how its commits are checked, or of a talk, with
/// its outcome: what the command line alone rules out is a usage error,
/// before the board is read.
///
/// One verb for both, not a talk's own (`conclude`): the owner asked for
/// talks filed "exactly like briefs".
fn file(
    id: ItemId,
    outcome: Option<Text>,
    no_commits: bool,
    not_built: bool,
) -> Result<Run, Error> {
    let what = format!("file {id}");
    match id {
        ItemId::Brief(number) => match outcome {
            Some(_) => Err(Error::Usage(format!(
                "{what}: a brief takes no text; its report says what became of it"
            ))),
            None => Ok(Run::File(
                number,
                match (no_commits, not_built) {
                    (true, _) => CommitCheck::Skip,
                    (false, true) => CommitCheck::NotBuilt,
                    (false, false) => CommitCheck::Trailer,
                },
            )),
        },
        ItemId::Talk(_) if no_commits || not_built => Err(Error::Usage(format!(
            "{what}: --no-commits and --not-built are for a brief; a talk has no commits"
        ))),
        ItemId::Talk(talk) => outcome
            .map(|outcome| Run::FileTalk(talk, outcome))
            .ok_or_else(|| {
                Error::Usage(format!(
                    "{what}: say what became of it, as `board file {id} \"became 40, 41\"`"
                ))
            }),
        ItemId::Chore(_) | ItemId::Backlog(_) => Err(Error::Usage(format!(
            "{what}: file is for a brief or a talk; `done` a chore, `drop` a backlog item"
        ))),
    }
}

/// The IDs of `drop`: a backlog item or a brief; a chore is `done` and a
/// talk filed, which the command line alone says, before the board is
/// read.
fn drop_ids(ids: Vec<ItemId>) -> Result<Vec<ItemId>, Error> {
    if let Some(id) = ids
        .iter()
        .find(|id| matches!(id, ItemId::Chore(_) | ItemId::Talk(_)))
    {
        return Err(Error::Usage(format!(
            "drop {id}: drop is for a backlog item or a draft or parked brief; \
             `done` a chore, `file` a talk"
        )));
    }
    Ok(ids)
}

/// `amend` of a brief, or of a chore's or backlog item's body.
fn amend(id: ItemId, replace: bool) -> Result<Run, Error> {
    let what = format!("amend {id}");
    let item = match id {
        // Whether the brief is still the planner's is the board's to say.
        ItemId::Brief(number) if replace => {
            return Ok(Run::ReplaceBrief(
                number,
                stdin_text(&format!("{what} --replace"))?,
            ));
        }
        ItemId::Brief(number) => return Ok(Run::Amend(number, stdin_text(&what)?)),
        ItemId::Talk(_) if replace => {
            return Err(Error::Usage(format!(
                "{what}: --replace is for a chore's or backlog item's body or a draft or parked \
                 brief; a talk's turns are a record of what was said when"
            )));
        }
        ItemId::Talk(talk) => return Ok(Run::AmendTalk(talk, stdin_text(&what)?)),
        ItemId::Chore(chore) => ListId::Chore(chore),
        ItemId::Backlog(backlog) => ListId::Backlog(backlog),
    };
    let body = Body::new(&stdin_bytes()?);
    // An empty replace removes the body; an empty append says nothing.
    if body.is_empty() && !replace {
        return Err(no_text(&what));
    }
    Ok(Run::AmendItem(item, body, replace))
}

/// The body of `add … --body`, which must say something; without the flag
/// nothing reads stdin. A flag and not "stdin when there is some": an
/// agent's stdin may be a pipe that never closes, and on a terminal the
/// command would wait for the user.
fn stdin_body(wanted: bool, what: &str) -> Result<Body, Error> {
    if !wanted {
        return Ok(Body::new(b""));
    }
    let body = Body::new(&stdin_bytes()?);
    if body.is_empty() {
        return Err(no_text(what));
    }
    Ok(body)
}

/// The text of `amend` and `report`, read whole from stdin before anything
/// else happens: it is part of the command line, and a write may run its
/// command more than once.
fn stdin_text(what: &str) -> Result<Text, Error> {
    Text::new(&stdin_bytes()?).map_err(|EmptyText| no_text(what))
}

fn stdin_prompt(what: &str) -> Result<String, Error> {
    let prompt = String::from_utf8(stdin_bytes()?)
        .map_err(|_| Error::Usage(format!("{what}: the prompt on stdin is not UTF-8")))?;
    if prompt.trim().is_empty() {
        return Err(no_text(what));
    }
    Ok(prompt)
}

fn stdin_bytes() -> Result<Vec<u8>, Error> {
    let mut bytes = Vec::new();
    io::stdin()
        .lock()
        .read_to_end(&mut bytes)
        .map_err(|source| Error::Io {
            action: "read",
            path: "stdin".into(),
            source,
        })?;
    Ok(bytes)
}

fn no_text(what: &str) -> Error {
    Error::Usage(format!(
        "{what}: no text on stdin, which is where it is read from"
    ))
}

fn ls(snapshot: &Snapshot, selection: &Selection) -> Vec<u8> {
    match selection {
        // The talks first: the owner's main loop (owner, 2026-12-01: "my
        // main work loop is discussing items").
        Selection::Board => [
            b"# talks\n".to_vec(),
            talk_lines(snapshot.talks(None)),
            b"\n# briefs\n".to_vec(),
            brief_lines(snapshot.briefs(None)),
            b"\n# chores\n".to_vec(),
            list_lines(snapshot.list(ListKind::Chores)),
            b"\n# backlog\n".to_vec(),
            list_lines(snapshot.list(ListKind::Backlog)),
        ]
        .concat(),
        Selection::Talks(status) => talk_lines(snapshot.talks(*status)),
        Selection::Briefs(status) => brief_lines(snapshot.briefs(*status)),
        Selection::List(kind) => list_lines(snapshot.list(*kind)),
    }
}

fn brief_lines<'a>(rows: impl Iterator<Item = &'a BriefRow>) -> Vec<u8> {
    rows.map(|row| row.ls_line() + "\n")
        .collect::<String>()
        .into_bytes()
}

fn talk_lines<'a>(rows: impl Iterator<Item = &'a TalkRow>) -> Vec<u8> {
    rows.flat_map(|row| [row.ls_line(), b"\n".to_vec()].concat())
        .collect()
}

/// A path as a line of its bytes: the clone may sit below a directory whose
/// name is not UTF-8.
fn path_line(path: &Path) -> Vec<u8> {
    [path.as_os_str().as_bytes(), b"\n"].concat()
}

/// Bytes, not text: an item's line is shown as its file has it, UTF-8 or
/// not.
fn list_lines(rows: &[ListRow]) -> Vec<u8> {
    let mut lines = Vec::new();
    for row in rows {
        match row {
            ListRow::Group(name) => {
                lines.extend_from_slice(b"## ");
                lines.extend_from_slice(name);
            }
            ListRow::Item(text) => lines.extend_from_slice(text),
        }
        lines.push(b'\n');
    }
    lines
}

/// Where `refuse_local` draws its line, from the command line as `main`
/// parses it. Through the binary, `tests/local.rs` shows a refusal changes
/// nothing; here every line is tried, without a board.
#[cfg(test)]
mod local {
    use clap::Parser;

    use super::{Cli, refuse_local};

    fn refused(line: &str) -> Option<String> {
        let argv = std::iter::once("board").chain(line.split(' '));
        let cli = Cli::try_parse_from(argv).unwrap_or_else(|error| panic!("{line}: {error}"));
        refuse_local(&cli).err().map(|error| error.to_string())
    }

    #[test]
    fn a_brief_s_commands_refuse_the_flag() {
        for (line, what) in [
            ("queue 128 --local", "queue"),
            ("queue 128 --tier deep --after c9 --local", "queue"),
            ("queue 128 --first --local", "queue"),
            ("queue --parked --local", "queue"),
            ("park 128 --local", "park"),
            ("block 128 Which? --local", "block"),
            ("report 128 --local", "report"),
            ("report 128 --not-built --local", "report"),
            ("file 128 --local", "file"),
            ("file 128 --no-commits --local", "file"),
            ("amend 128 --local", "amend"),
            ("after 128 c9 --local", "after"),
            ("after 128 --none --local", "after"),
        ] {
            let error = refused(line).unwrap_or_else(|| panic!("{line} was taken"));
            assert_eq!(
                error,
                format!(
                    "{what} --local: another session reads a brief's status, on another \
                     machine too, so run it without --local"
                ),
                "{line}"
            );
        }
    }

    #[test]
    fn the_sweep_s_commands_still_take_it() {
        for line in [
            "amend c12 --local",
            "amend b41 --replace --local",
            "amend t7 --local",
            "file t7 dropped --local",
            "ask t7 --local",
            "retitle c12 New --local",
            "retitle t7 New --local",
            "group c12 b41 --to deploy --local",
            "after c12 b41 --local",
            "after b41 128 --local",
            "after c12 --none --local",
            "done c12 --local",
            "drop b41 --local",
            "migrate --local",
        ] {
            assert_eq!(refused(line), None, "{line}");
        }
    }
}

/// SPEC.md: every command the planner skills name must exist as they name it,
/// and so must every command the README names. Each `board` invocation in
/// their code is parsed by the definition above, nothing is run: a renamed
/// command or flag breaks this test, not the first agent that follows the
/// skill or the first reader who follows the README. The README's status
/// table is checked against the status type the same way.
#[cfg(test)]
mod docs {
    use board::brief::BriefKind;
    use board::harness::Harness;
    use board::roster::Roster;
    use board::run::worker_prompt;
    use board::talk::TalkStatus;
    use board::{Brief, BriefId, Stamp, Status};

    use clap::Parser;

    use super::{Cli, refuse_local};

    /// The planner skill, in two files: `my-plan` prepares, every planner
    /// session loads it; `my-run` runs the briefs, one session per project
    /// loads it on top. Each is checked on its own, as a session may hold
    /// the first alone.
    const PLAN: &str = include_str!("../skill/my-plan.SKILL.md");
    const RUN: &str = include_str!("../skill/my-run.SKILL.md");
    const PLAN_OPENAI: &str = include_str!("../skill/my-plan.agents.openai.yaml");
    const RUN_OPENAI: &str = include_str!("../skill/my-run.agents.openai.yaml");
    const README: &str = include_str!("../README.md");

    #[test]
    fn skills_disable_implicit_invocation() {
        for (name, skill, openai) in [("my-plan", PLAN, PLAN_OPENAI), ("my-run", RUN, RUN_OPENAI)] {
            assert!(
                skill.contains("disable-model-invocation: true"),
                "{name} skill must disable model invocation"
            );
            assert!(
                openai.contains("allow_implicit_invocation: false"),
                "{name} openai.yaml must disable implicit invocation"
            );
        }
    }

    #[test]
    fn the_readme_roster_example_parses() {
        let (_, agents) = README.split_once("## Agents\n").unwrap();
        let (_, example) = agents.split_once("```text\n").unwrap();
        let (example, _) = example.split_once("\n```").unwrap();
        let roster = Roster::parse(example);
        assert!(!roster.agents().is_empty());
        assert_eq!(roster.problems(), []);
    }

    #[test]
    fn each_skill_is_at_most_24000_bytes() {
        // A slash command silently lost the tail of a worker template around
        // 25 KB. Count all source bytes, including the frontmatter.
        for (name, skill) in [("my-plan", PLAN), ("my-run", RUN)] {
            assert!(
                skill.len() <= 24_000,
                "{name} is {} bytes, over the 24,000-byte skill budget",
                skill.len()
            );
        }
    }

    /// The code in a markdown text: inline spans, and the lines of a fenced
    /// block. A `markdown` fence (the brief template) is prose again.
    fn code(text: &str) -> Vec<&str> {
        let mut code = Vec::new();
        // Some(is markdown) inside a fence.
        let mut fence = None;
        for line in text.lines() {
            if let Some(info) = line.trim_start().strip_prefix("```") {
                fence = match fence {
                    None => Some(matches!(info.trim(), "markdown" | "md")),
                    Some(_) => None,
                };
                continue;
            }
            match fence {
                Some(false) => code.push(line.trim()),
                None | Some(true) => code.extend(line.split('`').skip(1).step_by(2)),
            }
        }
        code
    }

    /// A piece of code that runs `board`: all of it, after a `$ ` prompt, the
    /// end of a pipe (`echo … | board report 1`), or a quoted part (a prompt
    /// line's `"board show 66" prints it`).
    fn invocations(text: &str) -> Vec<String> {
        let runs_board = |code: &str| code == "board" || code.starts_with("board ");
        let mut found = Vec::new();
        for code in code(text) {
            let whole = code.strip_prefix("$ ").unwrap_or(code);
            found.extend(
                whole
                    .split(" | ")
                    .filter(|part| runs_board(part))
                    .map(str::to_owned),
            );
            found.extend(
                code.split('"')
                    .skip(1)
                    .step_by(2)
                    .filter(|quoted| runs_board(quoted))
                    .map(str::to_owned),
            );
        }
        found
    }

    /// The words a shell would pass: split at blanks, double quotes removed.
    fn words(invocation: &str) -> Vec<String> {
        let mut words = Vec::new();
        let mut word: Option<String> = None;
        let mut quoted = false;
        for c in invocation.chars() {
            match c {
                '"' => {
                    quoted = !quoted;
                    word.get_or_insert_with(String::new);
                }
                c if c.is_whitespace() && !quoted => words.extend(word.take()),
                c => word.get_or_insert_with(String::new).push(c),
            }
        }
        words.extend(word);
        words
    }

    /// What a word of the skill may stand for. A placeholder is any value
    /// valid in its slot, so `<id>` tries every kind of id: `board done
    /// <id>` takes a chore, `board file <id>` a brief.
    fn samples(word: &str) -> Vec<&str> {
        match word {
            "<id>" => vec!["128", "c12", "b41", "t7"],
            "<target>" => vec!["c9", "126", "b40"],
            "<slug>" => vec!["fix-login"],
            "<question>" | "…" => vec!["Which table holds the orders?"],
            "<text>" => vec!["Rotate the key"],
            "<group>" => vec!["deploy"],
            "<check>" => vec!["the key's date in the dashboard"],
            "<name>" => vec!["shop"],
            "<names>" => vec!["agy-std,claude-std"],
            "<tier>" => vec!["fast", "standard", "deep"],
            "<supplier>" => vec!["openai"],
            "<line>" => vec!["The answer is in brief 128 under Amendments."],
            "<command>" => vec!["run", "agent"],
            placeholder if placeholder.starts_with('<') && placeholder.ends_with('>') => {
                panic!("no sample value for {placeholder}: add one here")
            }
            literal => vec![literal],
        }
    }

    /// clap's error for an invocation no choice of sample values parses.
    fn parse(invocation: &str) -> Result<(), String> {
        let words = words(invocation);
        let mut argvs: Vec<Vec<&str>> = vec![Vec::new()];
        for word in &words {
            let samples = samples(word);
            argvs = argvs
                .iter()
                .flat_map(|argv| {
                    samples
                        .iter()
                        .map(|sample| [argv.as_slice(), &[*sample]].concat())
                })
                .collect();
        }
        let mut error = String::new();
        for argv in argvs {
            // As `main` takes a command line: parsed, then `--local`
            // where it does not fit refused.
            match Cli::try_parse_from(argv) {
                Ok(cli) => match refuse_local(&cli) {
                    Ok(()) => return Ok(()),
                    Err(refused) => error = refused.to_string(),
                },
                // `--help` and the like: not an error, main prints it.
                Err(help) if !help.use_stderr() => return Ok(()),
                Err(wrong) => error = wrong.render().to_string(),
            }
        }
        Err(error)
    }

    /// Code that starts with a flag: no invocation carries it, so `parse`
    /// never sees it. The skill writes each flag inside its `board` command.
    fn bare_flags(text: &str) -> Vec<&str> {
        code(text)
            .into_iter()
            .filter(|code| code.starts_with("--"))
            .collect()
    }

    /// What the check refuses, with why: invocations that do not parse, and
    /// flags it cannot check.
    fn failing(text: &str) -> Vec<(String, String)> {
        invocations(text)
            .into_iter()
            .filter_map(|invocation| parse(&invocation).err().map(|error| (invocation, error)))
            .chain(bare_flags(text).into_iter().map(|flag| {
                let why = "unchecked: write it inside its `board` command".to_owned();
                (flag.to_owned(), why)
            }))
            .collect()
    }

    /// The code `failing` refuses, without the reasons.
    fn failing_code(text: &str) -> Vec<String> {
        failing(text).into_iter().map(|(code, _)| code).collect()
    }

    #[test]
    fn every_board_command_the_skills_name_parses() {
        // Brief 99 counted 91 my-plan invocations after moving the protocol;
        // brief 129 took my-run to 42, as its recovery ladder moved into
        // `board run`. A floor catches a broken Markdown reader. If a rewrite takes a skill below it, compare the
        // commands that disappeared before setting a new floor.
        for (name, skill, floor) in [("my-plan", PLAN, 89), ("my-run", RUN, 42)] {
            let found = invocations(skill);
            assert!(
                found.len() >= floor,
                "{name}: found only {}: {found:#?}",
                found.len()
            );
            let wrong: Vec<String> = failing(skill)
                .into_iter()
                .map(|(code, why)| format!("{code}\n{why}"))
                .collect();
            assert!(wrong.is_empty(), "{name}: {}", wrong.join("\n"));
        }
    }

    /// Both skills carry YAML frontmatter consumed by different harnesses.
    /// Quoting the description scalar makes punctuation such as `: ` valid
    /// YAML without depending on one harness's permissive parser.
    #[test]
    fn skill_frontmatter_descriptions_quote_yaml_colons() {
        for (name, skill) in [("my-plan", PLAN), ("my-run", RUN)] {
            let frontmatter = skill
                .strip_prefix("---\n")
                .and_then(|text| text.split_once("\n---\n").map(|(header, _)| header))
                .unwrap_or_else(|| panic!("{name} has no YAML frontmatter"));
            let description = frontmatter
                .lines()
                .find_map(|line| line.strip_prefix("description:"))
                .unwrap_or_else(|| panic!("{name} has no description"))
                .trim();
            assert!(
                description.starts_with('"') && description.ends_with('"'),
                "{name} description must be a quoted YAML scalar: {description}"
            );
            let contents = &description[1..description.len() - 1];
            assert!(
                !contents.contains(['"', '\\']),
                "{name} description must not contain unescaped YAML quotes or backslashes: {description}"
            );
        }
    }

    #[test]
    fn a_misnamed_command_in_the_skills_fails_the_check() {
        for (name, skill, from, to, wrong) in [
            (
                "my-run",
                RUN,
                "`board ls briefs --status reported`",
                "`board list briefs --status reported`",
                "board list briefs --status reported",
            ),
            (
                "my-run",
                RUN,
                "`board run --restart <id>`",
                "`board run --restar <id>`",
                "board run --restar <id>",
            ),
            (
                "my-plan",
                PLAN,
                "`board queue <id> --tier fast`",
                "`board queue <id> --workr fast`",
                "board queue <id> --workr fast",
            ),
            (
                "my-plan",
                PLAN,
                "`board queue <id> --tier fast`",
                "`board queue <id>` (`--tier fast`)",
                "--tier fast",
            ),
            (
                "my-plan",
                PLAN,
                "`board done <id>`",
                "`board done <id> <slug>`",
                "board done <id> <slug>",
            ),
            // Parsed, and refused as `main` refuses it: `--local` on a
            // command that needs the remote, and on the one that publishes.
            (
                "my-plan",
                PLAN,
                "`board retitle <id> \"<text>\" --local`",
                "`board add backlog \"<text>\" --local`",
                "board add backlog \"<text>\" --local",
            ),
            (
                "my-plan",
                PLAN,
                "`board amend <id> --replace --local`",
                "`board sync --local`",
                "board sync --local",
            ),
        ] {
            let text = skill.replacen(from, to, 1);
            assert!(text != skill, "{name} no longer has {from}");
            assert_eq!(failing_code(&text), [wrong], "{name}");
        }
        for skill in [PLAN, RUN] {
            let text = format!("{skill}\n```sh\n$ board sycn\n```\n");
            assert_eq!(failing_code(&text), ["board sycn"]);
            // A quoted part of a span, as a prompt line would hold it.
            let text = format!("{skill}\n`Run \"board sycn\" now.`\n");
            assert_eq!(failing_code(&text), ["board sycn"]);
        }
    }

    /// The check above parses what a text names and asks for no command
    /// to be named. The form a planner needs to put a report's question on
    /// the board is asked for here, in every text: `my-plan` names it for a
    /// question about a report or a backlog item, `my-run` where it files.
    const TALK_FROM: &str = "board add talk \"<text>\" --from <id>";

    fn names_talk_from(text: &str) -> bool {
        invocations(text).iter().any(|code| code == TALK_FROM)
    }

    #[test]
    fn the_skills_and_the_readme_name_a_talk_from_a_report() {
        for (name, skill) in [("my-plan", PLAN), ("my-run", RUN)] {
            assert!(names_talk_from(skill), "{name} names no `{TALK_FROM}`");
            let without = skill.replace(&format!("`{TALK_FROM}`"), "`board add talk \"<text>\"`");
            assert!(without != skill);
            assert!(!names_talk_from(&without), "{name}");
        }
        assert!(names_talk_from(README), "the README names no `{TALK_FROM}`");
    }

    /// Marks of what a session acts on to run, file or continue: a
    /// session with `my-plan` alone does none of it (SPEC.md, the split of
    /// the planner skill), so `my-plan` names none of these. They are the
    /// strings a session would act on, not every way to say it: prose
    /// such as "continue the run" is left to review. `board run` alone is
    /// no mark: `my-plan` names it as the source of the Worker protocol.
    const ONLY_RUN: [&str; 5] = [
        "--status reported",
        "--no-commits",
        "board file <id> --not-built",
        "board run --continue",
        "board run --restart",
    ];

    #[test]
    fn my_plan_names_nothing_only_my_run_does() {
        for mark in ONLY_RUN {
            // Each still marks what `my-run` does, or its absence from
            // `my-plan` would prove nothing.
            assert!(RUN.contains(mark), "my-run no longer has {mark}");
            assert!(
                !PLAN.contains(mark),
                "my-plan has {mark}, which only my-run does"
            );
        }
    }

    /// A harness's own command line: the skills read on any harness, and
    /// the roster (`board run`, `board agent`) is what picks one.
    const HARNESS_COMMANDS: [&str; 3] = ["claude -p", "codex exec", "agy "];

    #[test]
    fn the_skills_name_no_harness_command() {
        for (name, skill) in [("my-plan", PLAN), ("my-run", RUN)] {
            for command in HARNESS_COMMANDS {
                assert!(!skill.contains(command), "{name} names `{command}`");
            }
        }
    }

    /// The text of a section of a skill: from its `## ` heading to the next.
    fn section<'a>(skill: &'a str, heading: &str) -> &'a str {
        skill
            .split("\n## ")
            .find(|section| section.starts_with(heading))
            .unwrap_or_else(|| panic!("no section {heading}"))
    }

    /// The review by another supplier, as the worker calls it, and the
    /// fresh read, as the planner does.
    const REVIEW: &str = "board review 128";
    const MANUAL_REVIEW: &str = "board agent --tier <tier> --not-supplier <supplier>";
    const FRESH_READ: &str = "board review <id> --brief --source <id>";
    const ANOTHER_READER: &str = "board review <id> --brief --source <id> --fresh";
    /// The fresh read before a follow-up could continue it: a one-off,
    /// which keeps no session.
    const ONE_OFF_READ: &str = "board agent --tier deep --not-supplier <supplier>";
    /// A codex run aborts its subagents and background commands at its
    /// exit (brief 63); agy waits for both (brief 64), claude -p for a
    /// background subagent (brief 132).
    const WAIT: &str = "Wait for your own subagents and background commands before you report";
    /// How `my-run` starts a run.
    const START: &str = "Start it: `board run`";

    fn names(text: &str, invocation: &str) -> bool {
        invocations(text).iter().any(|code| code == invocation)
    }

    /// What `my-plan` and `my-run` rest on, each where it is acted on: a
    /// rewrite that drops one goes red here, as the parse check asks for no
    /// command to be named.
    fn missing_parts(plan: &str, run: &str) -> Vec<&'static str> {
        let mut missing = Vec::new();
        let fresh_read = section(plan, "Fresh read");
        if !names(fresh_read, FRESH_READ) || names(fresh_read, ONE_OFF_READ) {
            missing.push("Fresh read");
        }
        if !names(fresh_read, ANOTHER_READER) {
            missing.push("Fresh read: another reader");
        }
        // Board's process governs the review of board work (talk t47).
        for part in [
            "overrides the review rules of your global instructions",
            "continues that reader's session when it can",
        ] {
            if !fresh_read.contains(part) {
                missing.push(part);
            }
        }
        // In `my-run`'s Loop, where a run is started and continued: the
        // start, said as such (step 1 names `board run` in passing too), and
        // the continue after an amendment, with board's own line (brief 129).
        let run_loop = section(run, "Loop");
        if !run_loop.contains(START) {
            missing.push("my-run: board run");
        }
        if !names(run_loop, "board run --continue <id>") {
            missing.push("my-run: board run --continue");
        }
        missing
    }

    #[test]
    fn the_skills_name_the_commands_they_rest_on() {
        assert_eq!(missing_parts(PLAN, RUN), Vec::<&str>::new());
    }

    /// The sections a draft starts with are board's (`new brief`, brief
    /// 131): `my-plan` holds no template of its own, and neither the
    /// scaffold of a full brief nor that of a light one has the Worker
    /// protocol, which `board run` supplies at launch.
    #[test]
    fn my_plan_leaves_the_worker_protocol_to_the_launcher() {
        assert!(!PLAN.contains("```markdown"), "my-plan holds a template");
        for light in [false, true] {
            let created = Stamp::from_unix(0).unwrap();
            let draft = Brief::new(BriefId::new(1), "base", created, light, None);
            let text = String::from_utf8(draft.to_bytes()).unwrap();
            assert!(text.contains("\n## Task\n"), "{text}");
            assert!(!text.contains("## Worker protocol"), "{text}");
        }
        assert!(!PLAN.contains("parked Start line"));
        assert!(!PLAN.contains("replace its Start line"));
    }

    #[test]
    fn worker_prompts_name_valid_commands_and_keep_the_review() {
        for kind in [BriefKind::Full, BriefKind::ParkedFull, BriefKind::Light] {
            for restart in [false, true] {
                for harness in Harness::ALL {
                    let prompt = worker_prompt(BriefId::new(128), kind, restart, harness);
                    assert_eq!(
                        prompt.contains("If the sandbox refuses a command"),
                        harness == Harness::Codex
                    );
                    assert_eq!(
                        prompt.contains("BypassSandbox: true"),
                        harness == Harness::Agy
                    );
                    let wrong = failing(&prompt);
                    assert!(
                        wrong.is_empty(),
                        "{kind:?} {restart} {harness:?}: {wrong:?}"
                    );
                    assert!(names(&prompt, REVIEW), "{prompt}");
                    assert!(names(&prompt, "board review 128 --note"), "{prompt}");
                    assert!(names(&prompt, "board review 128 --report"), "{prompt}");
                    assert!(
                        names(&prompt, "board review 128 --report --prompt"),
                        "{prompt}"
                    );
                    assert!(
                        names(&prompt, "board review 128 --report --fresh"),
                        "{prompt}"
                    );
                    assert!(names(&prompt, "board review 128 --prompt"), "{prompt}");
                    assert!(
                        names(&prompt, "board review 128 --prompt --note"),
                        "{prompt}"
                    );
                    assert!(!names(&prompt, MANUAL_REVIEW), "{prompt}");
                    assert_eq!(prompt.contains(WAIT), harness == Harness::Codex, "{prompt}");
                    assert!(
                        prompt.contains(
                            "A key can be rotated; an unreported leak is the real damage."
                        ),
                        "{prompt}"
                    );
                    assert!(
                        prompt.contains("Report the secret by name and where it appeared,"),
                        "{prompt}"
                    );
                    assert!(
                        prompt.contains("stop any action that would expose it further"),
                        "{prompt}"
                    );
                    assert!(
                        prompt.contains("do not repeat or copy the value elsewhere"),
                        "{prompt}"
                    );
                    assert!(names(&prompt, "board review 128 --fresh"), "{prompt}");
                    assert!(
                        names(&prompt, "board review 128 --fresh --note"),
                        "{prompt}"
                    );
                    // The protocol stands alone and wins a conflict (talk
                    // t53); board's review governs a board brief (talks
                    // t47, t48): the preferred session and attribution.
                    assert!(!prompt.contains("commit loop"), "{prompt}");
                    for part in [
                        "Where this prompt and your global instructions disagree, \
                         this prompt wins.",
                        "a follow-up continues the reviewer's session when it can",
                        "Whenever you want another reviewer, for any reason,",
                        "one `Reviewed-by: <name>` trailer per distinct reviewer of that commit, \
                         its message check included",
                        "For the trailer use the name following `answered by`",
                        "Board includes recorded reviewers.",
                    ] {
                        assert!(prompt.contains(part), "no {part:?} in {prompt}");
                    }
                    assert!(
                        !prompt.contains("Take names after stderr's `answered by`"),
                        "{prompt}"
                    );
                    // A deep review outlasts claude's 10-minute command cap
                    // (brief 115), which kills it with no output; no other
                    // harness has shown a cap (brief 132).
                    for part in [
                        "A deep review can run past 10 minutes",
                        "wait on a background review, or on short waits",
                    ] {
                        assert_eq!(
                            prompt.contains(part),
                            harness == Harness::Claude,
                            "{part:?} in {prompt}"
                        );
                    }
                    // The prompt carries no harness's limit but the worker's
                    // own, and no project's tooling: that is each project's
                    // (brief 132).
                    for other in ["some harnesses", "a harness that"] {
                        assert!(!prompt.contains(other), "{other:?} in {prompt}");
                    }
                    for tooling in ["bin/dev", "Playwright", "Chrome", "Tidewave"] {
                        assert!(!prompt.contains(tooling), "{tooling:?} in {prompt}");
                    }
                    assert!(
                        prompt.contains("Stop what you start (a server, a watcher)"),
                        "{prompt}"
                    );
                    assert!(names(&prompt, "board report 128"), "{prompt}");
                    assert!(
                        names(&prompt, "board report 128 --build-reviewer subagent"),
                        "{prompt}"
                    );
                    assert_eq!(
                        names(&prompt, "board report 128 --not-built"),
                        kind != BriefKind::Full,
                        "{prompt}"
                    );
                    assert!(!prompt.contains("--build-reviewer <name>"), "{prompt}");
                    assert!(!prompt.contains("board ls briefs"), "{prompt}");
                    for command in HARNESS_COMMANDS {
                        assert!(!prompt.contains(command), "{prompt}");
                    }
                }
            }
        }
    }

    #[test]
    fn the_cli_check_reads_both_parts_of_the_worker_prompt() {
        let prompt = worker_prompt(BriefId::new(128), BriefKind::Full, false, Harness::Claude);
        for (command, typo) in [
            ("board show 128", "board shwo 128"),
            (REVIEW, "board reivew 128"),
        ] {
            assert_eq!(failing_code(&prompt.replacen(command, typo, 1)), [typo]);
        }
    }

    #[test]
    fn my_run_keeps_the_turn_until_it_handles_exit() {
        // A shell can expose the exit without starting a turn to handle it (talk t40).
        let how = section(RUN, "The worker run")
            .lines()
            .find_map(|line| line.strip_prefix("- **How to run it:** "))
            .expect("missing run instructions");
        assert!(
            how.contains("Keep your turn active until the live run exits and you handle its exit"),
            "{how}"
        );
    }

    /// `board run` recovers a stall and picks continue or restart after an
    /// amendment (brief 129): the skill writes out no continuation line
    /// and no recovery ladder of its own.
    #[test]
    fn my_run_leaves_the_recovery_to_board_run() {
        let continues: Vec<String> = invocations(RUN)
            .into_iter()
            .filter(|code| code.starts_with("board run --continue"))
            .collect();
        assert!(!continues.is_empty());
        assert!(
            continues
                .iter()
                .all(|code| code == "board run --continue <id>"),
            "{continues:?}"
        );
        let run_loop = section(RUN, "Loop");
        assert!(!names(run_loop, "board run --restart <id>"), "{run_loop}");
        assert!(!names(run_loop, "board ls briefs"), "{run_loop}");
    }

    #[test]
    fn my_run_alerts_and_files_rotation_for_exposed_secrets() {
        assert!(RUN.contains("if its report names a secret value that reached output"));
        assert!(RUN.contains("If its block names a secret value that reached output"));
        assert!(RUN.contains("immediately alert the owner in a block of its own"));
        assert!(RUN.contains("never quote the value"));
        assert!(names(
            RUN,
            "board add chore \"Rotate the exposed <secret name>\" --from <id>"
        ));
    }

    #[test]
    fn every_board_command_the_readme_names_parses() {
        let found = invocations(README);
        // A floor, not a count: the reading found 91 code spans that run
        // `board` on 2026-12-01 (at c12cf73), two of them at the end of a
        // pipe. Not the exact count, as a removed command is no defect.
        // Fewer found means the reading lost spans, or the README lost many
        // commands: then read it and set the floor again, a little below.
        assert!(found.len() >= 85, "found only {}: {found:#?}", found.len());
        let wrong: Vec<String> = failing(README)
            .into_iter()
            .map(|(code, why)| format!("{code}\n{why}"))
            .collect();
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    #[test]
    fn a_misnamed_command_in_the_readme_fails_the_check() {
        for (from, to, wrong) in [
            (
                "`board next`, `board run`, `board amend <id>`",
                "`board nxt`, `board run`, `board amend <id>`",
                "board nxt",
            ),
            (
                "| board amend 1",
                "| board amend 1 --resume",
                "board amend 1 --resume",
            ),
            ("$ board drop b1", "$ board drp b1", "board drp b1"),
            (
                "`board review <id> --brief --source <id> --fresh`",
                "`board review <id> --brief --fresh`",
                "board review <id> --brief --fresh",
            ),
        ] {
            let text = README.replacen(from, to, 1);
            assert!(text != README, "the README no longer has {from}");
            assert_eq!(failing_code(&text), [wrong]);
        }
    }

    /// The statuses the README's table has a row for: the first cell, in
    /// backticks, of each row in the section on a brief's life, or on a
    /// talk's.
    fn statuses_in_table<'a>(text: &'a str, life: &str) -> Vec<&'a str> {
        let section = text
            .split("\n## ")
            .find(|section| section.starts_with(life))
            .unwrap_or_else(|| panic!("the README has a section {life}"));
        let mut statuses: Vec<&str> = section
            .lines()
            .filter_map(|line| line.strip_prefix('|')?.split('|').next())
            .filter_map(|cell| cell.trim().strip_prefix('`')?.strip_suffix('`'))
            .collect();
        statuses.sort_unstable();
        statuses
    }

    /// `Status::ALL` is the type's own list, kept complete by a match in
    /// `brief.rs`; the README lists no second one to compare with.
    fn known_statuses() -> Vec<&'static str> {
        let mut known = Status::ALL.map(Status::as_str).to_vec();
        known.sort_unstable();
        known
    }

    const BRIEF: &str = "The life of a brief";
    const TALK: &str = "The life of a talk";

    /// As [`known_statuses`], of a talk.
    fn known_talk_statuses() -> Vec<&'static str> {
        let mut known = TalkStatus::ALL.map(TalkStatus::as_str).to_vec();
        known.sort_unstable();
        known
    }

    #[test]
    fn the_readme_has_a_row_for_every_status_and_no_other() {
        assert_eq!(statuses_in_table(README, BRIEF), known_statuses());
        assert_eq!(statuses_in_table(README, TALK), known_talk_statuses());
    }

    #[test]
    fn a_status_missing_from_the_readme_fails_the_check() {
        let row = README
            .lines()
            .find(|line| line.starts_with("| `blocked` |"))
            .expect("the README has a row for blocked");
        let text = README.replacen(&format!("{row}\n"), "", 1);
        assert_ne!(statuses_in_table(&text, BRIEF), known_statuses());
        let text = README.replacen("| `filed` |", "| `closed` |", 1);
        assert_ne!(statuses_in_table(&text, BRIEF), known_statuses());
        // The talk's table, the second `filed` row of the file.
        let text = README.replacen("| `asked` |", "| `waiting` |", 1);
        assert_ne!(statuses_in_table(&text, TALK), known_talk_statuses());
        let at = README.rfind("| `filed` |").unwrap();
        let text = format!("{}| `done` |{}", &README[..at], &README[at + 11..]);
        assert_ne!(statuses_in_table(&text, TALK), known_talk_statuses());
        assert_eq!(statuses_in_table(&text, BRIEF), known_statuses());
    }
}
