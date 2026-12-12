# board

A file-based board for coding agents and their user: planner sessions that design work with the user and write it down as briefs, a worker one of them starts as one headless run per brief, which builds that brief, commits and exits, and the user who watches it all from a terminal pane. One small binary: a CLI for the agents, a TUI for the user.

It exists because the alternative, agents sending each other reports as chat messages, loses things: a report lands in the middle of a design conversation and dies with its transcript, the open items live in files only one agent reads, and each machine ends up with a board of its own. Here the files are the record, kept in one git repository that every machine shares.

[SPEC.md](SPEC.md) is the full spec, with the reason behind each decision. This file says what the tool does and how to use it.

## The model

Three parties:

- **Planner**: an agent session that designs with the user and writes briefs. It writes nothing but the board. There may be several per project; one of them also runs the briefs (The planner skill, below).
- **Worker**: an agent run in the same project, started by `board run` in the planner session that runs the briefs, for one claimed brief, that implements it, commits, reports and exits.
- **User**: approves designs, does what only a human can, and keeps the board open in a pane of their own.

Four kinds of item, one board per project:

- **Talks** (`t7`): a feature under discussion between the user and the planner, before it is a brief: the user's words and the planner's questions with their answers, each an entry the tool heads with its time and who spoke. A talk waits on you while it is `asked`, so a question is not lost in the planner's transcript. The planner also opens one with its question about a brief's report or a backlog item, for the same reason: a question only in the conversation gets lost. It never becomes a brief: it ends filed in `talks/done/`, with what became of it (the briefs it yielded, the backlog item it was set aside as, or that it was dropped).
- **Briefs** (`126`): one markdown file per piece of work: the planner's design, then the worker's questions and report. Numbered per project. Written by the planner, moved along by both; it ends filed.
- **Chores** (`c12`): an additional action the user must take after a brief (a deploy or an edit on production). Seeing that the built feature works where it runs is not a chore. A file of its own with a title, a group, and when the title does not show how to see it is done, a check: a chore expires unannounced, and the check is how to see it did. It ends deleted, by the user or the planner.
- **Backlog** (`b41`): an unrefined item for later, a file of its own with a title and a group. Added on the user's word or from a worker's out-of-scope findings. The planner uses `board drop <id>` when all briefs covering the item are queued or parked and any waits on it are retargeted, or when the item is dropped; `board drop <id>` refuses while a draft, queued or parked brief waits on it. A partially covered item stays open with its remaining scope.

An item is listed as one line, its ID first (`b41 Dark mode  (from 126)`), so it copies and greps cleanly; a chore's, backlog item's or talk's file is named by the ID (`backlog/b41.md`, `talks/t7.md`). Header lines hold what the board needs (`id`, `group`, a chore's `check`, `from`, `created`), then the `# ` title and, when there is one, the body: Markdown, kept as written, so a query or a list reads and copies whole. A body is written from stdin with `board add backlog "<text>" --body`, added to with `board amend <id>` and rewritten with `board amend <id> --replace`, or edited by hand; `board show <id>`, the TUI's preview and `yy` show the whole file, header included, as they do a brief's. Items have no order: both lists show by group, then by ID, which is the order they were made in. An item added without a group (`board add backlog "<text>"`) goes to `Default`, and `board group c1 b4 --to "<name>"` moves items, chores and backlog items alike, into a group in one commit; the groups are the planner's to keep few and balanced. Git history is the archive of everything deleted.

## The life of a brief

```text
draft → queued → started ⇄ blocked → reported → filed
draft → parked → queued
```

| Status | Meaning | Who moves it there | Command |
|---|---|---|---|
| `draft` | The planner is writing it; the header and the sections to fill are in place. `board drop <id>` deletes a draft or a parked brief that is not to be built. | planner | `board new brief <slug>` |
| `parked` | Finished, waiting in `briefs/parked/` for your word; `board next` never takes it. | planner | `board park <id>` |
| `queued` | Approved and complete, waiting for the worker. Refused while a required section is empty. | planner | `board queue <id>` |
| `started` | The worker claimed it: the first of the queue that waits on nothing, while no other brief is started or blocked. Also where a blocked brief goes back to. | worker (or `board run` for it), then planner | `board next`, `board run`, `board amend <id>` |
| `blocked` | The worker stopped on a question, written into the brief. | worker | `board block <id> "<question>"` |
| `reported` | Done: the worker's report is the last section. | worker | `board report <id>` |
| `filed` | Checked and closed; the file moves to `briefs/done/`. | planner | `board file <id>` |

A brief's header keeps one order, whichever command writes it: marks (`id`, `status`, `light`, `base`, `after`, `first`, `tier`), the stamps in lifecycle order (`created`, `parked`, `queued`, `started`, `blocked`, `reported`, `filed`), the people (`planner`, `plan-reviewer`, `builder`, `tried`, `build-reviewer`), then `run`; a line board does not know follows them. After installing the board with these names, `board migrate-briefs` rewrites the briefs of every project once, from the old names (`agent:`, `reviewer:`, `worker:`) into that order, in one commit; it refuses, naming the brief, while a brief has both an old name and its new one.

`reported` waits for the planner's read, not for you: the planner session that started the worker run files a reported brief as soon as that run exits (or at the start of its next turn), turning the report's leftovers into chores, parked briefs (what is ready to build) and backlog items (what needs your decision). What waits for you is the push: a filed brief whose commits are not pushed yet (a commit with its trailer in the project repository's `@{upstream}..HEAD`) is listed with the open ones as `unpushed`, in yellow in the TUI, until you push. It is a label from git, not a status: nothing stores it, and `board ls briefs --status unpushed` lists those briefs.

`board new brief <slug> --light` makes a light brief: one the planner writes with your words alone, without a design of its own and without the fresh read, for a change simple enough that the worker does the impact analysis itself. Its header says `light: true` and its line `(light)` after the slug (`128 queued fix-typo  (light)`), so you see which briefs skipped the planner's checks; its sections start with the lines every light brief has the same. Nothing else differs: the worker reviews, commits and reports as for any brief.

`board queue <id> --after <id>` makes it wait: `board next` skips it until that brief is reported or filed, that talk is filed, or that chore or backlog item is gone, and says what the queue waits on when nothing else is left (`queue empty, 1 waiting on c9`). `board report <id> --not-built` refuses while a draft, queued or parked brief waits on the brief, naming each waiting brief and `board block <id> "<question>"` so the worker blocks instead of releasing dependents onto unbuilt work; `board drop <id>` likewise refuses (all or none, and in the TUI's `x` too) while a draft, queued or parked brief waits on a backlog item, naming each waiting brief and asking for `board after <id> <target>` or `board after <id> --none` first. `board next` claims nothing while a brief is started or blocked: it is refused, naming that brief, as a checkout takes one worker run at a time; unflagged `board run` follows the same claim rules. `board park <id>` parks a finished brief in `briefs/parked/` instead of queueing it, for briefs the planner wrote from a report that wait for your word; `board queue <id>` releases one, `board queue --parked` all, and `Q` in the TUI one, asked first. `board file <id> --not-built` files a brief that built nothing because a premise failed and prints `filed <id> (not built)`. `board queue <id> --first` puts a queued brief before the others (the latest one put first wins). Chores and backlog items can wait too (`board add chore "<text>" --after <id>`, or later `board after <id> <id>`, `board after <id> --none`), shown at the end of their line (`c3 Clean  after c9`) and never enforced. `board file <id>` checks the repository it runs in, also when the board is named (`board file <id> --board shop`), for commits carrying the trailer `Brief: <id>` on a line of their own (a rebase keeps it, where it would change every SHA), refuses a brief with none (`board file <id> --no-commits` for one that changed no code, such as an investigation), and moves the brief to `briefs/done/`. `board amend <id>` adds to a queued, started or blocked brief without changing who has it; only on a blocked one does it resume the work.

## The life of a talk

```text
discussing ⇄ asked → filed
discussing → filed
```

| Status | Meaning | Who moves it there | Command |
|---|---|---|---|
| `discussing` | Just added with your words, or answered: the planner is on it. A talk you add yourself (the TUI's `a`, or `board add talk "<text>"` in a shell) is your TODO: the planner leaves it alone until you raise it. | you, through the planner or by yourself | `board add talk "<text>"`, `board amend <id>` |
| `asked` | The planner asked you a question and waits for your answer; `asked:` says since when. Also a talk opened by the planner's question about a brief or a backlog item, asked from the start. | planner | `board ask <id>`, `board add talk "<text>" --from <id>` |
| `filed` | Concluded; the file moves to `talks/done/`, a closed record. | planner | `board file <id> "<text>"` |

`board add talk "<text>"` reads your words from stdin and prints the new ID; `board add talk "<text>" --from <id>`, with a brief's or a backlog item's ID, reads the planner's question about it instead, and the talk starts `asked`, its line ending with `  (from 128)` as a backlog item's does; `board ask <id>` and `board amend <id>` read the question and the answer from stdin, so a question carries its options over several lines. `board ls talks` lists the open talks, the asked ones first, the longest waiting first; `board ls talks --status filed` the filed ones, the highest ID first, as filed briefs go by number. A talk set aside for later is a backlog item made from it (`board add backlog "<text>" --from <id>`), and then filed as set aside. A brief can wait on a talk (`board queue <id> --after <id>`) until the talk is filed; a talk waits on nothing.

## Install and setup

```sh
cargo install --path .
```

The boards live in a second git repository, `board-data`: private, with a remote every machine reaches over https, cloned once per machine at `$BOARD_ROOT` (default `~/Work/board-data`). The clone must be a full one, not shallow (`git clone --depth`): IDs are counted from its history. It must be on branch `main`, with its remote named `origin` and at least one commit; the tool creates everything inside it.

Upgrading from a version that kept chores and backlog in `chores.md` and `backlog.md`, or from one that gave backlog items no group: on the machine in use, rebuild and run `board migrate` once in each project's checkout (or `board migrate --board <name>`); keep every other machine closed until it is rebuilt. It converts the lists and gives every item without a group `group: Default`. Until a project is migrated, every other command refuses it and says so, and so it does again if a machine still on the old version writes a list there: `board migrate` folds it in.

A command finds its project's board from the directory it runs in: the path of the git checkout below `~/Work`, with `/` turned into `-` (`~/Work/shop` is `shop`, `~/Work/tools/shop` is `tools-shop`). Elsewhere, name the board yourself: `board ls --board shop`, or `BOARD=shop` in the environment. A project has no setup of its own: its first write creates its directory on the board.

```text
board-data/
  agents.md
  shop/
    talks/t1.md
    talks/done/
    briefs/1-fix-login.md
    briefs/done/
    chores/c1.md
    backlog/b1.md
```

## Usage

The planner runs `board add talk "<text>"` with your words, `board add talk "<text>" --from <id>` with its question about a brief's report or a backlog item, `board ask <id>`, `board amend <id>` and `board file <id> "<text>"` on a talk, `board new brief <slug>` (the sections to fill, or with `board new brief <slug> --body` the whole draft on stdin; `board amend <id> --replace` rewrites a draft or a parked brief the same way), `board queue <id>`, `board amend <id>`, `board file <id>`, `board add chore "<text>" --group <group> --check "<check>" --from <id>` (the check only when the title does not say how to see it is done), `board add backlog "<text>" --group <group> --from <id>`, `board retitle <id> "<text>"` (an item's title, keeping its ID and group), `board group <id> --to "<name>"` and `board done <id>` (`done` and `file` of a talk name the briefs that waited on it: `done c1; no longer waiting: 128 queued`), and reads with `board ls`, `board ls talks --status asked`, `board ls briefs --status reported` and `board show <id>`. The planner that runs the briefs starts each worker with `board run`; the worker runs `board block <id> "<question>"` and `board report <id>`. `board --help` is the reference, and each command has its own (`board queue --help`).

Queueing or parking a draft requires the planner's roster name. An existing `planner:` takes precedence over `BOARD_AGENT`, and an explicit planner flag takes precedence over both. Full drafts also need a fresh read. Board records reviewers locally for the draft's `plan-reviewer:` and the build's `build-reviewer:`. Use `board queue <id> --plan-reviewer <names>`, `board park <id> --plan-reviewer <names>`, or `board report <id> --build-reviewer <names>` to append reviewers from another machine or a harness fallback such as `subagent`. Separate names with commas. For a not-built light or parked brief, use `board report <id> --not-built` and block if Board refuses because another brief waits on it.

A session in `~/Work/shop`, from a backlog item to a filed brief:

```sh
$ board add backlog "Login fails on a long password"
b1
$ board new brief fix-login
~/Work/board-data/shop/briefs/1-fix-login.md
# the planner writes planner: codex-std in the header and fills the sections
$ board review 1 --brief --source b1
$ board queue 1
queued 1
$ board drop b1
dropped b1
# `board run` claims the brief and starts the worker on it; the claim alone, by hand:
$ board next
~/Work/board-data/shop/briefs/1-fix-login.md
$ board block 1 "Which hash does the login use?"
blocked 1
$ echo "bcrypt, as everywhere else" | board amend 1
amended 1, resumed
# the worker commits with the trailer "Brief: 1"
$ echo "All green; deploy not done." | board report 1 --build-reviewer claude-std
reported 1
$ board add chore "Deploy the login fix" --group deploy --from 1
c1
$ board file 1
filed 1 (1 commit)
$ board done c1
done c1
```

The user runs `board` without a command for the TUI (piped, it prints the board as `board ls` does, the talks first). On the left four panels, the focus on the first when it opens: Talks (tabs Talks, the open ones with the asked first and how long each has waited, and Filed), Briefs (tabs Briefs, the open ones and the unpushed, Parked and Filed), Chores and Backlog by group, each titled with its jump key (`[1]`) and how many items each tab holds (`Chores (5)`, `Backlog (3/10)` under a filter; Filed has no count); on the right a preview of the item under the cursor, `[0]`; at the bottom the project, the sync state and the brief in flight. The keys to start with:

- `j`/`k` move, `1` to `4` or Tab focus a panel, `[`/`]` step through its tabs, `0` or Enter scrolls the preview, `/` filters the panel.
- A click focuses a pane and selects the row clicked, or shows the tab whose label it is on; the wheel moves as `j`/`k`. The TUI captures the mouse for that, so selecting text with the mouse takes the terminal's bypass (Shift-drag in most); `y`, `Y` and `yy` copy.
- `d` marks a chore done, `x` drops a backlog item (each asks once; the row goes at once, before the write has run, and comes back with the error if it fails, and one sync follows the last of a bunch), `F` puts a queued brief first, `Q` releases a parked one (asks once), `e` opens the item in `$EDITOR`.
- `a` adds a talk: a one-line prompt on the bottom line, its line the talk's title and your first words; Enter adds it, Esc drops it.
- `r` syncs, `?` shows every key, `q` quits. Esc only ever backs out.

The TUI edits no item's text itself, and types one line for a new talk: every action is the CLI command of the same name, so an agent can do whatever the user does.

## Sync

The tool is the only thing that runs git in the board-data clone, and it pushes: the board is shared data, not code waiting for review. Every write takes a lock, commits any hand edits, fetches and merges, applies the change, commits and pushes (but with the local flag, below, and the TUI's `d` and `x`, which stay on the clone until the one sync the TUI runs about ten seconds after the last of them, or at `q`); reads never touch the network. Editing an item's or a brief's file in an editor is fine: the next write commits it. `board sync` brings the clone and the remote together without a change of its own; `board lint` checks the files (an item's or talk's ID or keys, a brief's number, status or `tier:`, a talk's status, a misnamed file, a line of the roster) and is also run after every write of a project. `board sync` is also a write that runs in the board-data clone itself without naming a board: it syncs every project's hand edits there, without lint; the other is the one-off `board migrate-briefs`. An item, a brief, a talk or the roster changed on two machines keeps the remote's version, and the other is saved beside it as `<file>.local` for you to merge; an item deleted on one machine is deleted, whatever the other did to it. A write that hands out an ID needs the remote, and so do `board next`, `board run` and `board migrate-briefs`: it tries up to eight pushes and is refused when none gets through. Every other write is local first (owner, 2026-11-27): two pushes at most, and when both fail it still succeeds, its commit kept on the clone (`not pushed yet`) to go out with the next write that pushes, or with `board sync`. A local-first write with the local flag (`board retitle <id> "<text>" --local`) makes no fetch and no push at all, and its commit waits on the clone in the same way: an agent changing many items runs `board sync`, then a flagged command per item (`board amend <id> --replace --local`), then `board sync`, one push for them all. The flag is refused on the six commands that need the remote (`add chore`, `add backlog`, `add talk`, `new brief`, `next`, `run`), on `board sync` and `board migrate-briefs`, on a brief's commands (`queue`, `park`, `block`, `report`, `run --continue`, and `amend`, `file`, `after` and `drop` of a brief), whose status another session reads, on what writes nothing (`ls`, `show`, `lint`, `agents`, `agent`), and on the TUI, which decides per key.

## Agents

A full brief has two stages. A planner writes the brief and a fresh reader checks it, then a worker builds it and a reviewer checks the build. A light brief starts at the work stage. Each check tries other suppliers first, then the writer's supplier if nobody else answers. If the roster yields no answer, the caller uses a fresh subagent in its own harness. The planner and worker record who answered in the brief's header.

Board's review replaces the review rules of the user's global instructions for board work: those describe a single session with its own subagent. Each brief's fresh read and each worker run's build review starts with a fresh selection. A follow-up in that stage, such as round two or a commit message check, continues the session of the reviewer that answered before, for its warm context. That is a preference: the caller can ask for another reviewer at any time, and a session that cannot be continued gives way to a fresh selection. A commit carries one `Reviewed-by: <name>` trailer per distinct reviewer of that commit, and the report names every reviewer of the build in review order.

Board coordinates the claim, agent selection, review prompt and diff. The harness supplies the judgment and enforces its own permissions. The owner sets which roles each roster entry may take, and Board checks whether the harness can start in the calling shell.

Board uses one write permission set for workers and build reviewers and one read set for readers and draft reviewers. The write set enables each harness's automatic review and Board never passes a danger flag. See [Principles](SPEC.md#principles) in `SPEC.md`.

### Roles

- **Planner** uses `my-plan` in an interactive session to talk with the owner and write briefs to the board. Any harness can plan. Queueing or parking a draft requires a planner name from the roster, with any role. The session that also loads `my-run` manages worker runs. Neither interactive skill requires a roster role.
- **Worker** (`work`) is the unattended shell runner started by `board run`. It edits, tests and commits in the checkout, calls a reviewer, and reports or blocks on the board.
- **Reviewer** (`review`) judges the supplied diff or draft report against the Task and amendments. It can consult other files, including run logs and board files, before reporting findings.
- **Reader** (`agent`) answers a one-off prompt and can consult files outside the checkout. Planners use readers for fresh reads and exploration.

| Backend | Planner | Worker | Reviewer | Reader |
|---|---|---|---|---|
| Claude Code | Yes, interactive | Yes, Auto mode | Yes, worker permissions | Yes, Auto mode with a read-only instruction |
| Codex | Yes, start with automatic approval review for board access | Yes, workspace sandbox with automatic approval review, network access and writable roots (board-data, checkout Git dirs, harness state, cache, tool state and owner roots) | Yes, same automatic approval review and writable roots as worker | Yes, read-only sandbox |
| Antigravity | Yes, bypass the terminal sandbox for each board call, with `WaitMsBeforeAsync` at 10 s so the ~5 s board push stays foreground | Yes, headless Auto with filesystem-wide file rules and command review | Yes, worker file and command permissions | Yes, read-only by instruction. A denied read can end the turn. |

This reflects board experience from 2026-12-09 through 2026-12-12, including the read and build-review trials in brief 140 on Claude Code 2.1.340, Codex 0.175.0 and Antigravity 1.5.27. The table describes the example below. Board uses the roles in your roster to decide eligibility.

One-offs can read files wherever the launching user can read them. The owner’s reason is to “trust inside and review afterwards (by another agent)”. Brief 123 verified reads in a clone, a linked worktree and directories outside both with Claude Code 2.1.340, Codex 0.175.0 and Antigravity 1.5.27.

For `board agent <name>` and draft reads, Board prepends the same read-only instruction on every harness. Claude uses Auto mode with Bash, file reads and subagents, adds `/` for file tools, and disables user and project settings and MCP servers. Codex also launches in its read-only sandbox. Antigravity receives a recursive `read_file(/)` session rule. Its headless Auto mode can still approve workspace edits.

For unattended workers, Board passes no `danger` flag to any harness. Where a worker's permissions come from differs per harness across three sources — Board's flags on the call, the user's own harness settings, and the harness's automatic review:

- **Claude Code**: Board passes the worker the model, optional effort, prompt and session flags, plus --permission-mode auto, --output-format stream-json and --verbose. The worker reads the user's own harness settings and Claude's Auto mode supplies automatic review.
- **Codex**: Board passes --approve-for-me and workspace-write sandbox flags on start and resume, with network access and writable roots for the board-data clone and its `.git`, existing harness state directories, `<state>/board`, the checkout's Git directories (including a linked worktree's common directory), `$XDG_CACHE_HOME` (else `~/.cache`), narrow toolchain state and cache directories (`$XDG_STATE_HOME/mise/tracked-configs` else `~/.local/state/mise/tracked-configs`, `$CARGO_HOME/registry/index` else `~/.cargo/registry/index`), and any `sandbox_workspace_write.writable_roots` configured in `$CODEX_HOME/config.toml` (else `~/.codex/config.toml`, excluding `/` and ancestors of `$HOME`). Codex's automatic approval review handles escalations outside those roots.
- **Antigravity**: Antigravity selects Auto after login. Board adds its board-data clone to the workspace and grants `command(board)`, `read_file(/)` and `write_file(/)` on each turn. The prompt directs Antigravity to request terminal sandbox bypass on the first attempt for each command that writes Git metadata, runs board or invokes the project toolchain. Auto command review stays enabled.

In briefs 112 and 113 on Antigravity 1.5.27, three workers stopped at their first read when the sandbox hid the board clone. With the clone added, three workers each obtained a cross-supplier review, committed and reported after retrying the board write. A deny rule used in those trials blocked a direct push. [Worker trials](SPEC.md#commands)

### The roster

`agents.md` at the root of the board-data clone serves all projects. Each entry has seven whitespace-separated fields in this order.

```text
# name       harness  model              effort  tier      supplier   roles
claude-fast  claude   haiku              -       fast      anthropic  work,review,agent
codex-std    codex    gpt-6-luna         low     standard  openai     work,review,agent
agy-deep     agy      gemini-4-hydrogen  high    deep      google     work,review,agent
```

The tiers, in ascending order, are `fast`, `standard` and `deep`. An effort of `-` uses the harness's default. The supplier names the model provider independently of its harness. The last field is a comma-separated list of one or more distinct roles. Blank lines and lines starting with `#` are skipped. `board agents` prints the roster, with `(not installed)` after entries whose harness is absent from the `PATH`. Edit the roster by hand and the next board write commits it.

When upgrading from a six-word roster, pause roster-dependent commands during the cutover. Install the updated binary on every machine, add roles to every entry in the shared `agents.md`, and sync the roster to each clone with `board sync` before resuming. Each binary accepts only its own roster format.

### Selection

Use the roster to admit backends with the permissions each role needs. Install the Board binary with the Auto worker flags on every runner before adding `work` to an Antigravity entry in a shared roster. Older binaries still launch it with permission prompts skipped. For a one-off that needs particular tools, name an entry whose harness provides them. Automatic selection uses role, tier, supplier and launchability. The worker waits during build review. The reviewer may run tests, lint or a build to resolve a doubt. It leaves tracked files alone, commits nothing and stops any process it starts.

When choosing by tier, Board starts at the requested tier and works upward. At each tier it shuffles suppliers, then shuffles the entries within each supplier and tries them together. When a supplier goes last, Board tries other suppliers at every fitting tier before considering that supplier.

- `board agent <name>` asks that entry regardless of its roles. `board agent --tier <tier>` tries entries with the reader role. Use `board agent --tier <tier> --not-supplier <supplier>` to put one supplier last. These commands read the prompt on stdin, run in the calling directory, keep no session and need no project.
- `board review <id>` tries entries with the reviewer role at the builder's current roster tier or above, with the builder's supplier last. It uses the builder named in the brief's `builder:` header. If the brief has no `builder:`, choose a reviewer with `board agent <name>`. `board review <id> --report` uses the same selection.
- `board review <id> --brief --source <id>` gives a full brief its fresh read. Readers come from the `deep` tier with the reader role. The supplier of the draft's `planner:` or, if absent, of `BOARD_AGENT` goes last. Use `board review <id> --brief --source <id> --not-supplier <supplier>` to supply or override it with a supplier from the roster.
- A follow-up in the same worker run or another read of the same draft first asks the reviewer that answered before, in its session, and says on stderr that it continued the session. When everything but the note is unchanged since that reviewer's last turn, Board sends the note alone with a line saying the rest is unchanged; otherwise it sends the whole current input again. If that session fails, or the reviewer is no longer eligible, Board notes it and selects as on a first call. `board review <id> --fresh` and `board review <id> --brief --source <id> --fresh` ask for another reviewer: Board starts a new session and tries the previous reviewer after the other eligible ones, with the writer's supplier still last. It answers again when no other supplier's reviewer does. A session belongs to one project, brief, stage, directory and, for a build, the run in the brief's `run:`. A build review of a brief without `run:` keeps no session. The record is a file under `$XDG_STATE_HOME/board/reviews/` (default `~/.local/state`).
- `board run` tries entries with the worker role from the brief's requested tier upward and starts the first that passes the launch check. All suppliers are eligible, including the planner's. `board run --restart <id>` prefers workers not yet tried on the brief, another supplier first, then the previous supplier's other workers; then the tried ones, least recently tried first, so the worker that just ran comes last. Each preference uses the same tier and shuffle rules.

One-off and review commands print `answered by <name>` on its own stderr line, followed by a note when a last-placed supplier answers. Board keeps draft and build reviewer names in separate local lists beside the session records. Those lists include answers without a session and carry through worker restarts.

```sh
$ git diff | board agent --tier deep --not-supplier anthropic
<the answer>
```

For one-off reads and reviews, stdout carries the answer and stderr names the agent that answered, whether its supplier was the fallback, and entries passed over or failed. Antigravity and Claude can return a partial answer with a note naming the denied calls; a turn with denials and no text is no answer, and the next entry is tried. A Claude result that says it is an error is no answer whatever its exit status. An answer exits 0. A missing or malformed roster, unknown name, or no eligible entry exits 1. If eligible entries exist and none answers, the command exits 4, subject to the launch check below. If every attempt fails, the caller handles the subagent fallback.

Before launching a candidate for a one-off read, review or worker run, Board checks for an executable harness on the `PATH` and probes its state directory by creating and removing a file. If the directory is absent, it probes the nearest existing parent. Each harness is checked once per selection, and an unwritable directory is named on stderr once, with every entry of that harness it passes over. When a Claude one-off or review launch fails to sign in, Board passes over Claude's later entries in that selection with one note; any other failure leaves them eligible. If no harness can start and at least one fails the state check, the command exits 5. Rerun the same command outside the sandbox before falling back. Exit 5 means this shell may not write what the command needs: the same exit, with the path and the same advice, comes from a board write whose lock in the board-data clone, or whose git write there, the file system refuses (read-only or permission denied) where the clone's root, Git directory or object store refuses a new file. A refused read keeps exit 4. A refused start or restart publishes no worker assignment. If no worker fits and none fails the state check, run or restart exits 1 with the requested tier.

### What a reviewer is given

Run reviews from the project's checkout.

- `board review <id>` supplies the project's name, brief ID and title, with `board show <id>` for the whole brief. The packet includes the Task, later Amendments, any Out of scope and Not doable by the worker text, and the pending diff against `HEAD` covering staged, unstaged and unignored untracked changes. Use `board review <id> --note` to add findings and resolutions or a draft commit message on stdin.
- `board review <id> --report` checks an investigation's draft report against the Task, Amendments and cited evidence. Pass the report on stdin. Board includes a pending diff when present. For a follow-up, send the revised report with findings and resolutions below it.
- `board review <id> --brief --source <id>` supplies the rubric, stored draft and Source records, following their `from:` chains. Repeat --source for additional records. Use `board review <id> --brief --note` for chat Source, an intended worker tier or findings and resolutions. A draft read requires at least one of --source and --note.

Add --prompt to print any review packet without launching a reviewer, as in `board review <id> --prompt`. Any diff appears inline. For a draft read, the read-only instruction is added at launch. Board reads stdin only with --note or --report.

Large live reviews write the patch to a private directory under `$XDG_STATE_HOME/board/reviews/<project>/` (default `~/.local/state/board/reviews/<project>/`). A reviewer must return the token on the last line. Board removes the patch and its directory when the review ends.

### The worker run

In the project's checkout, `board run` claims the next brief as `board next` does. Set the tier with `board queue <id> --tier deep` or `board park <id> --tier deep`. By default a light brief asks for `fast` and any other brief asks for `standard`. The header gets `builder:` with the claim and `run:` when the harness's run id is known. Board prints the run id on stderr when available and waits for the run to end. The outcome and the path to its output appear on stdout.

```sh
$ board run
1 reported  ~/.local/state/board/runs/shop/1-20261207T105635Z.out
$ board run --continue 1
1 reported  ~/.local/state/board/runs/shop/1-20261207T112010Z.out
```

The start time is in each filename; a numeric suffix distinguishes runs started in the same second.

`board run` supplies the current Worker protocol on start and restart using the brief's header. A Codex worker's prompt tells it to request approval and retry a refused command through automatic approval review. A sentence about a harness's limit goes only to that harness's workers: Claude's 10-minute command cap to Claude, the wait for subagents and background commands to Codex. Project tooling stays with the project; every worker is told to stop what it starts. Older briefs with an embedded protocol still queue and park.

A run that ends with the brief still `started` is a stall, and the same call recovers it: it continues the run once with Board's own line, then starts a new run once as `board run --restart <id>` does. A run that cannot be continued (no `run:`, its agent gone from the roster, its harness not on the `PATH`) or that ended with an Antigravity denied action goes straight to the restart. A call of `board run --continue <id>` adds no second continue, and one of `board run --restart <id>` no second restart. Each step is a `note:` on stderr with the ended run's exit and output file and the new run's output file.

`<id> reported` and `<id> blocked` exit 0; `<id> started: the run ended without a report (exit <n>); tried <runs>` exits 1, naming every run of the call, as in `tried start, continue, restart`. When an Antigravity worker ends with `denied_actions` in its result line, or a Claude worker with `permission_denials`, a `started` status line adds `denied: …` after the exit status with each denied action and its path or command when shown in the output, while a `reported` or `blocked` run prints the same text as a `note:` on stderr with its status line and exit code unchanged. `board run --continue <id>` continues the run of a started brief on the same agent and model even if that entry has lost its work role, with Board's own line: read the brief, continue it by the Worker protocol, or block. `board run --continue <id> "<line>"` sends that line instead. A brief whose run cannot be continued gets a new run instead, with the worker prompt and not the given line, and a note saying why; an unwritable state directory of its agent stays the exit 5 refusal, and leaves the brief untouched. Use the double-dash separator before a line that starts with a dash or matches a board option, as in `board run --continue <id> -- "--help"`. Ending `board run` ends its run. `board next` claims a brief without starting a worker.

Use `board run --restart <id>` to start a fresh run of a `started` brief after its previous run has ended or after claiming it by hand. If a candidate passes the launch check, Board replaces the prior assignment before launch, adds the previous agent to the header's `tried:` line and directs the worker to inspect the previous run's work. For a blocked brief, answer with `board amend <id>` first, then `board run --continue <id>`: a start or restart that failed leaves no `run:`, so that call starts a new run; a continue that failed keeps the session's `run:` and is continued.

## The planner skill

The planner's instructions that go with the tool are two skills, for any of the harnesses: they name `board` commands and no harness's own command line. [`skill/my-plan.SKILL.md`](skill/my-plan.SKILL.md) prepares: talks, designs, briefs, how to talk to the user, and full and light brief templates; every planner session loads it. [`skill/my-run.SKILL.md`](skill/my-run.SKILL.md) runs the briefs: it starts, continues and restarts worker runs with `board run`, files their reports and answers their blocks; one session per project loads it on top of `my-plan`, so a second session for talks never starts a run. Each skill ships as one file, with a matching Codex invocation policy file ([`skill/my-plan.agents.openai.yaml`](skill/my-plan.agents.openai.yaml) and [`skill/my-run.agents.openai.yaml`](skill/my-run.agents.openai.yaml)) that sets `allow_implicit_invocation: false` beside Claude Code's `disable-model-invocation: true` front matter; Antigravity has no such switch. A test limits each skill to 24,000 bytes so future edits stay below the observed truncation point. Update `board` on every machine that runs workers before installing the updated `my-plan` skill. Install each as `SKILL.md` in its named skill directory, with its `openai.yaml` at `agents/openai.yaml` beside it. In the shared chezmoi setup, copy them to `dot_agents/skills/my-plan/` and `dot_agents/skills/my-run/`, then apply. A test parses every `board` command in the skills, the worker launch prompts and this README.

### Global instructions

The authorizations stay in the user's global instructions; this README records what the tool needs from them. They must authorize the tool's push of its own board-data repository and let a worker carrying out an approved brief commit when green without asking. The Worker protocol needs nothing else from them: it stands alone, and the worker prompt says that it wins where they disagree.

## Development

Green is:

```sh
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
```

`cargo test` is the fast set: the tests that take over 5 s, the property runs of the sync trace and the TUI trace, are ignored there. The full suite is `cargo test -- --include-ignored`, run before a push.

MIT licensed.
