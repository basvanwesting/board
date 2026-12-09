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
- **Backlog** (`b41`): an unrefined item for later, a file of its own with a title and a group. Added on the user's word or from a worker's out-of-scope findings. The planner uses `board drop <id>` when all briefs covering the item are queued or parked and any waits on it are retargeted, or when the item is dropped. A partially covered item stays open with its remaining scope.

An item is listed as one line, its ID first (`b41 Dark mode  (from 126)`), so it copies and greps cleanly; a chore's, backlog item's or talk's file is named by the ID (`backlog/b41.md`, `talks/t7.md`). Header lines hold what the board needs (`id`, `group`, a chore's `check`, `from`, `created`), then the `# ` title and, when there is one, the body: Markdown, kept as written, so a query or a list reads and copies whole. A body is written from stdin with `board add backlog "<text>" --body`, added to with `board amend <id>` and rewritten with `board amend <id> --replace`, or edited by hand; `board show <id>`, the TUI's preview and `yy` show the whole file, header included, as they do a brief's. Items have no order: both lists show by group, then by ID, which is the order they were made in. An item added without a group (`board add backlog "<text>"`) goes to `Default`, and `board group c1 b4 --to "<name>"` moves items, chores and backlog items alike, into a group in one commit; the groups are the planner's to keep few and balanced. Git history is the archive of everything deleted.

## The life of a brief

```text
draft → queued → started ⇄ blocked → reported → filed
draft → parked → queued
```

| Status | Meaning | Who moves it there | Command |
|---|---|---|---|
| `draft` | The planner is writing it; the header is in place. | planner | `board new brief <slug>` |
| `parked` | Finished, waiting in `briefs/parked/` for your word; `board next` never takes it. | planner | `board park <id>` |
| `queued` | Approved and complete, waiting for the worker. Refused while a required section is empty. | planner | `board queue <id>` |
| `started` | The worker claimed it: the first of the queue that waits on nothing, while no other brief is started or blocked. Also where a blocked brief goes back to. | worker (or `board run` for it), then planner | `board next`, `board run`, `board amend <id>` |
| `blocked` | The worker stopped on a question, written into the brief. | worker | `board block <id> "<question>"` |
| `reported` | Done: the worker's report is the last section. | worker | `board report <id>` |
| `filed` | Checked and closed; the file moves to `briefs/done/`. | planner | `board file <id>` |

`reported` waits for the planner's read, not for you: the planner session that started the worker run files a reported brief as soon as that run exits (or at the start of its next turn), turning the report's leftovers into chores, parked briefs (what is ready to build) and backlog items (what needs your decision). What waits for you is the push: a filed brief whose commits are not pushed yet (a commit with its trailer in the project repository's `@{upstream}..HEAD`) is listed with the open ones as `unpushed`, in yellow in the TUI, until you push. It is a label from git, not a status: nothing stores it, and `board ls briefs --status unpushed` lists those briefs.

`board new brief <slug> --light` makes a light brief: one the planner writes with your words alone, without a design of its own and without the fresh read, for a change simple enough that the worker does the impact analysis itself. Its header says `light: true` and its line `(light)` after the slug (`128 queued fix-typo  (light)`), so you see which briefs skipped the planner's checks. Nothing else differs: the worker reviews, commits and reports as for any brief.

`board queue <id> --after <id>` makes it wait: `board next` skips it until that brief is reported or filed, or that chore or backlog item is gone, and says what the queue waits on when nothing else is left (`queue empty, 1 waiting on c9`). `board next` claims nothing while a brief is started or blocked: it is refused, naming that brief, as a checkout takes one worker run at a time; unflagged `board run` follows the same claim rules. `board park <id>` parks a finished brief in `briefs/parked/` instead of queueing it, for briefs the planner wrote from a report that wait for your word; `board queue <id>` releases one, `board queue --parked` all, and `Q` in the TUI one, asked first. `board file <id> --not-built` files a brief that built nothing because a premise failed and prints `filed <id> (not built)`. `board queue <id> --first` puts a queued brief before the others (the latest one put first wins). Chores and backlog items can wait too (`board add chore "<text>" --after <id>`, or later `board after <id> <id>`, `board after <id> --none`), shown at the end of their line (`c3 Clean  after c9`) and never enforced. `board file <id>` checks the repository it runs in, also when the board is named (`board file <id> --board shop`), for commits carrying the trailer `Brief: <id>` on a line of their own (a rebase keeps it, where it would change every SHA), refuses a brief with none (`board file <id> --no-commits` for one that changed no code, such as an investigation), and moves the brief to `briefs/done/`. `board amend <id>` adds to a queued, started or blocked brief without changing who has it; only on a blocked one does it resume the work.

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

The planner runs `board add talk "<text>"` with your words, `board add talk "<text>" --from <id>` with its question about a brief's report or a backlog item, `board ask <id>`, `board amend <id>` and `board file <id> "<text>"` on a talk, `board new brief <slug>`, `board queue <id>`, `board amend <id>`, `board file <id>`, `board add chore "<text>" --group <group> --check "<check>" --from <id>` (the check only when the title does not say how to see it is done), `board add backlog "<text>" --group <group> --from <id>`, `board retitle <id> "<text>"` (an item's title, keeping its ID and group), `board group <id> --to "<name>"` and `board done <id>`, and reads with `board ls`, `board ls talks --status asked`, `board ls briefs --status reported` and `board show <id>`. The planner that runs the briefs starts each worker with `board run`; the worker runs `board block <id> "<question>"` and `board report <id>`. `board --help` is the reference, and each command has its own (`board queue --help`).

Queueing or parking a draft, including a light brief, requires the planner's name from `board agents`. Pass it with `board queue <id> --planner <name> --plan-reviewer <names>` or `board park <id> --planner <name> --plan-reviewer <names>`. An existing `planner:` takes precedence over `BOARD_AGENT`, which fills an absent key. An explicit planner flag takes precedence over both. A light brief skips the plan review. The worker uses `board report <id> --reviewer <names>`. Reviewer labels can include `subagent` for fallback reviews. Separate multiple reviewers with commas.

A session in `~/Work/shop`, from a backlog item to a filed brief:

```sh
$ board add backlog "Login fails on a long password"
b1
$ board new brief fix-login
~/Work/board-data/shop/briefs/1-fix-login.md
# the planner writes the brief's sections into that file
$ board queue 1 --planner codex-std --plan-reviewer agy-deep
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
$ echo "All green; deploy not done." | board report 1 --reviewer claude-std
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

The tool is the only thing that runs git in the board-data clone, and it pushes: the board is shared data, not code waiting for review. Every write takes a lock, commits any hand edits, fetches and merges, applies the change, commits and pushes (but with the local flag, below, and the TUI's `d` and `x`, which stay on the clone until the one sync the TUI runs about ten seconds after the last of them, or at `q`); reads never touch the network. Editing an item's or a brief's file in an editor is fine: the next write commits it. `board sync` brings the clone and the remote together without a change of its own; `board lint` checks the files (an item's or talk's ID or keys, a brief's number, status or `worker:`, a talk's status, a misnamed file, a line of the roster) and is also run after every write of a project. `board sync` is also the one write that runs in the board-data clone itself without naming a board: it syncs every project's hand edits there, without lint. An item, a brief, a talk or the roster changed on two machines keeps the remote's version, and the other is saved beside it as `<file>.local` for you to merge; an item deleted on one machine is deleted, whatever the other did to it. A write that hands out an ID needs the remote, and so do `board next` and `board run`: it tries up to eight pushes and is refused when none gets through. Every other write is local first (owner, 2026-11-27): two pushes at most, and when both fail it still succeeds, its commit kept on the clone (`not pushed yet`) to go out with the next write that pushes, or with `board sync`. A local-first write with the local flag (`board retitle <id> "<text>" --local`) makes no fetch and no push at all, and its commit waits on the clone in the same way: an agent changing many items runs `board sync`, then a flagged command per item (`board amend <id> --replace --local`), then `board sync`, one push for them all. The flag is refused on the six commands that need the remote (`add chore`, `add backlog`, `add talk`, `new brief`, `next`, `run`), on `board sync`, on a brief's commands (`queue`, `park`, `block`, `report`, `run --continue`, and `amend`, `file` and `after` of a brief), whose status another session reads, on what writes nothing (`ls`, `show`, `lint`, `agents`, `agent`), and on the TUI, which decides per key.

## Agents

A planner hands a review, a fresh read or an exploration to another model with `board agent <name>`: stdin is the prompt, stdout the answer alone, from a run of another harness (Claude Code `claude`, Codex `codex`, Antigravity `agy`) in the directory it is called from. Whether it can write depends on the harness; agy gets a read-only instruction before the prompt as a net against parallel writes. See SPEC.md, Commands. Who answers comes from the roster, `agents.md` at the root of the board-data clone, one file for every project, one agent per line:

```text
# name       harness  model              effort  tier      supplier   roles
claude-fast  claude   haiku              -       fast      anthropic  work,review,agent
codex-std    codex    gpt-6-luna         low     standard  openai     work,review,agent
agy-deep     agy      gemini-4-hydrogen  high    deep      google     review,agent
```

The tiers are `fast`, `standard` and `deep`. An effort of `-` uses the harness's default. Every line needs a comma-separated list of one or more distinct roles. Use `work` to start or restart briefs, `review` to review builds, and `agent` for one-offs picked by tier. Any roster entry can plan. `board agents` prints the roster, with `(not installed)` after an agent whose harness is absent from the `PATH`. `board agent <name>` asks that entry regardless of its roles. `board agent --tier <tier>` tries entries with the agent role from the lowest fitting tier upward. At each tier it shuffles suppliers, then tries each supplier's entries together in shuffled order. `board agent --tier <tier> --not-supplier <supplier>` tries every other supplier before falling back to that supplier:

```sh
$ git diff | board agent --tier deep --not-supplier anthropic
<the answer>
```

On stderr it says who answered (`board: answered by agy-deep`) and who was passed over or failed before. An answer exits 0. If eligible entries exist and none answer, the command exits 4 except for the state-directory refusal below. A missing or malformed roster, an unknown name, or a tier with no eligible entry exits 1. Both commands need no project: they run anywhere, the board-data clone included. The roster is a board file: edit it by hand and the next write commits it.

`board agent <name>`, `board agent --tier <tier>`, `board review <id>` and `board run` pass over harnesses missing from the `PATH` or whose state directory cannot be written in the current shell. If the state directory is absent, the check uses its nearest existing parent. If no candidate can start and at least one state directory failed the check, the command exits 5. Rerun the same command outside the sandbox. Codex workers should request automatic approval for the retry.

When upgrading from a six-word roster, pause roster-dependent commands during the cutover. Install the updated binary on every machine, add roles to every entry in the shared `agents.md`, and sync the roster to each clone with `board sync` before resuming. Each binary accepts only its own roster format.

From the project's checkout, use `board review <id>` to review a brief built by `board run`. It reads the brief's `agent:` and uses that entry in the current roster to try entries with the review role at the builder's tier or above. It uses the same tier and shuffle rules as a one-off and tries the builder's supplier last. For the other stage, the planner uses a deep one-off for the fresh read, with the planner's supplier last. Board supplies the Task, any later Amendments, and the pending diff against `HEAD`, including untracked files Git does not ignore. Reviewers work read-only inside the checkout. In a linked worktree, the supplied diff may be in the checkout's Git directory outside the worktree. The supplied diff replaces the Claude and Agy checks that depended on the reviewer fetching it. Use `board review <id> --note` to pipe in findings and resolutions or a draft commit message. Use `board review <id> --prompt` for the same input with the diff inline, without starting a reviewer. Redirect the preview output to capture it in full if your tool truncates it. Large reviews use a temporary file in the checkout's Git directory and require the reviewer to return the token at its end. Stdout carries the answer and stderr names the reviewer, including when the builder's own supplier answered as a fallback. Review uses the same exit codes as a one-off. For a brief without `agent:`, pick a reviewer with `board agent <name>`.

In the brief 102 trial, headless Agy 1.5.25 denied a file read of `.git/HEAD`. Agy one-offs now pass the session rule `read_file(.git/HEAD)`, which let the reviewer read the branch. A file write to HEAD and a shell write under `.git` still failed. Under Codex 0.174.0, Agy’s shell tool failed before Git started because it tried to write `~/.gemini/antigravity-cli/bin/agentapi` in the read-only home directory. A writable `TMPDIR` and a separate `ANTIGRAVITY_AGENTAPI_EXE` override each produced the same error, so board checks the state directory before starting Agy. If all installed reviewers have unwritable state directories, review exits 5 before launching a harness.

Harness permissions differ between one-offs and workers. A one-off Codex runs in its read-only sandbox; Claude has no edit tools, user or project settings, or MCP server, and allows only four Git reads while denying commands that request output files; Agy lets headless startup select the mode and puts a read-only instruction before the prompt. That instruction reduces unintended parallel writes. Auto can approve workspace edits. Workers run unattended: Codex uses automatic approval review in its workspace sandbox, with network access. Its start and restart prompts tell it to request approval and retry a refused command. Claude uses Auto mode. The owner is disabling Agy for new worker runs in the shared roster pending chore c63. Its harness skips permission prompts on start and continue with a session-only deny for commands beginning `git push`. Agy 1.5.25 entered Auto after login when left to select its mode. Explicitly selecting Auto checks eligibility too early. Two of three Auto trial workers reported to the bare board remote. Auto denied the third worker's unsandboxed `board report <id>` even with the saved `command(board)` allow rule. Auto also denied the unsandboxed report retry in a separate empty-allow control. The worker keeps skipping prompts so it can finish reports. Revisit this after a new Agy release. Earlier allow rules needed retries and did not review intent. The deny rule matched a direct push on continuation with permission skipping and in a separate Auto trial. Earlier trials with permission skipping found that shell-wrapped pushes bypassed the deny. A separate Auto probe wrote a file outside the checkout and board-data clone. See SPEC.md, Commands for the full settings and trial results.

The worker runs on the roster too. `board run`, in the project's checkout, claims the next brief as `board next` does and picks a random supplier and then a random worker of that supplier that can start at the lowest fitting tier. `board queue <id> --worker deep` (or `board park <id> --worker deep`) sets the tier, and without it a light brief asks for `fast` and any other for `standard`. The brief's header gets `agent:` with the claim and `run:` with the harness's run id as soon as it is known; `board run` waits for the run to end and prints what became of the brief, with the file its output went to:

```sh
$ board run
1 reported  ~/.local/state/board/runs/shop/1-20261207T105635Z.out
$ board run --continue 1 "The answer is in brief 1 under Amendments: continue it by its Worker protocol."
1 reported  ~/.local/state/board/runs/shop/1-20261207T112010Z.out
```

The start time is in each filename; a numeric suffix distinguishes runs started in the same second.

`board run` supplies the current Worker protocol on start and restart using the brief's header. Older briefs with an embedded protocol still queue and park.

`<id> reported` and `<id> blocked` exit 0; `<id> started: the run ended without a report (exit <n>)` exits 1. `board run --continue <id> "<line>"` continues the run of a started brief on the same agent and model even if that entry has lost its work role. A failed launch check leaves the brief untouched. Use the double-dash separator before a line that starts with a dash or matches a board option, as in `board run --continue <id> -- "--help"`. Ending `board run` ends its run. `board next` claims a brief without starting a worker.

Use `board run --restart <id>` to start a fresh run of a `started` brief after its previous run has ended or after claiming it by hand. It prefers a worker that can start from another supplier, then another worker of the same supplier, then the previous worker if still eligible. Within each preference it uses the usual tier and shuffle rules. If a candidate passes the launch check, it replaces the prior assignment before launch and directs the worker to inspect the previous run's work. For a blocked brief, answer with `board amend <id>` first.

## The planner skill

The planner's instructions that go with the tool are two skills, for any of the harnesses: they name `board` commands and no harness's own command line. [`skill/my-plan.SKILL.md`](skill/my-plan.SKILL.md) prepares: talks, designs, briefs, how to talk to the user, and full and light brief templates; every planner session loads it. [`skill/my-run.SKILL.md`](skill/my-run.SKILL.md) runs the briefs: it starts, continues and restarts worker runs with `board run`, files their reports and answers their blocks; one session per project loads it on top of `my-plan`, so a second session for talks never starts a run. Each skill ships as one file. A test limits each to 24,000 bytes so future edits stay below the observed truncation point. Update `board` on every machine that runs workers before installing the updated `my-plan` skill. Install each as `SKILL.md` in its named skill directory. In the shared chezmoi setup, copy them to `dot_agents/skills/my-plan/` and `dot_agents/skills/my-run/`, then apply. A test parses every `board` command in the skills, the worker launch prompts and this README.

### Global instructions

The authorizations stay in the user's global instructions; this README records what the tool needs from them. They must authorize the tool's push of its own board-data repository and let a worker carrying out an approved brief commit when green without asking. They also need a commit loop with fresh-eyes review for the Worker protocol to use.

## Development

Green is:

```sh
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
```

`cargo test` is the fast set: the tests that take over 5 s, the property runs of the sync trace and the TUI trace, are ignored there. The full suite is `cargo test -- --include-ignored`, run before a push.

MIT licensed.
