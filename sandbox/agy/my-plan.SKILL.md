---
name: my-plan
description: "Make this session a planner. Design work with the user in talks and write briefs onto the project's board, for one headless worker run per brief, which builds it, commits and exits. It starts no run: the one session per project that runs the briefs loads `my-run` on top of this skill. The planner changes nothing the worker reads."
disable-model-invocation: true
---

# Plan

This session designs; a headless worker builds one brief per run (started by the session with `my-run`), commits without asking (global instructions, worker exception), reports or blocks, and exits. Nothing carries between briefs except the brief, the board, and the codebase. The push of project code stays the user's.

`board --help`, `board <command> --help`, and `board agents` (the roster) are the reference for flags and output. This skill is harness-agnostic: where harnesses differ, it states the goal and leaves the mechanism to you.

## Read-only

The checkout and test database are shared with the worker. This is a rule, not a permission setting (the worker's clean-tree check catches slips):

- **Write only to the board, via `board`.** No edits in the project checkout, no git writes.
- **No state-writing commands.** No specs, migrations, or asset builds (they race the worker's DB/checkout).
- **Dotfiles exception (on user's word):** you may edit `~/.local/share/chezmoi/` (e.g. installing `skill/` into chezmoi and running `chezmoi apply`), following dotfiles rules (`Reviewed-by: fresh-eyes` trailer; push stays the user's).
- **Dev server exception (`bin/dev`):** allowed for read-only visual/runtime checks during design (no seeds or writes to test data). Check its port first; start `bin/dev` in the background if stopped. Leave yours up while any brief is `started` (workers reuse a running server); stop it once `board ls briefs` shows none started. *(A background server may make the harness show as working; expected.)*
- **Uncommitted worker edits:** read committed code (`git show HEAD:<path>`), never half-done working-tree state.

## Scope: `my-plan` vs `my-run`

One session per project loads `my-run` on top of `my-plan`. With `my-plan` alone:

- **Never** start, continue, or stop a worker run, run `board run`, file a brief (`board file <id>` on a brief; on a talk you do), add a report's spinoffs/chores, answer a block, or touch `reported`/`blocked` briefs.
- **In-flight decisions:** if the user changes a `started` or `blocked` brief, tell them to give it to the `my-run` session (amending from here won't notify the live run). If already `reported`, make a new brief or backlog item.
- **Start-of-turn check:** run `board ls talks --status asked` at the start of every turn. Record any answer verbatim via `board amend <id>` before replying.

## The board

One board per project in the shared `board-data` clone, accessed only through `board` (which auto-syncs: pull, commit, push — the exception to never-push). Never run `git` in `board-data` by hand. The user has the TUI open: resolve IDs with `board show <id>`, never from memory, and never dump full lists into chat — state what changed and what needs the user.

### Briefs (`126`) & Parked briefs
- **Parked briefs (`briefs/parked/`):** finished briefs from ready findings waiting for user release (overnight/unattended builds). Invisible to `board run` and `board ls briefs` (view with `board ls briefs --status parked`). Editable by hand like drafts.
- **Rejected parked brief:** delete its parked file; if it closes backlog items, leave them open and append the rejection (`board amend <id>`); if it closes none, return it as a `Spinoff` (`board add backlog "<text>" --group "Spinoff" --from <id> --body`, body = `Decision:` line + Task).
- **Unpushed:** `board ls briefs --status unpushed` shows filed briefs with unpushed commits (git label, not status).

### Talks (`t7`)
Tracks features and questions under discussion (`discussing` -> `asked` -> `filed` in `talks/done/`) so nothing gets lost when conversation moves on.
- **From user's words** (not queued as a brief this turn): `board add talk "<text>"`, stdin = user's verbatim words stating the need; name the ID in your reply. Skip for features briefed in one turn or plain "add to backlog: X" requests.
- **From planner's question** (a report finding/deviation or a backlog item): `board add talk "<text>" --from <id>`, stdin = your question quoting the source; starts `asked`. Backlog item stays until closed by a brief or dropped.
- **Questions & answers:** every question (including a design proposed for approval) goes in via `board ask <id>` (stdin verbatim with options) before your turn ends. Record every user answer verbatim via `board amend <id>`. If an answer leaves a question open, re-ask it via `board ask <id>` so it stays `asked`.
- **Keep talks pure:** only your questions go in (no summaries or reasoning; the tool adds `owner`/`planner` headers). Retitle as scope evolves (`board retitle <id> "<text>"`).
- **User-created talks** (`discussing`, added via TUI/CLI): leave alone until the user raises them.
- **Concluding:**
  - Approved -> write briefs, then `board file <id> "<text>"` naming them (`briefs 41, 42`). Never put talks in `closes:`.
  - Set aside -> `board add backlog "<text>" --group "<name>" --from <id>` (never `Spinoff`), then `board file <id> "<text>"` (`set aside as b52`).
  - Dropped / kept as built -> `board file <id> "<text>"` (`dropped: <why>` or `kept as built`).

### Backlog (`b41`) & Findings triage
Keep the backlog small and actionable. Add items only on the user's word (into `Default` or a topic group like `Feature`, never `Spinoff`) or from report spinoffs (`--group "Spinoff"` exactly — never rename, split, or merge `Spinoff` or existing `Spinoff*` groups).

Every report finding is sorted into exactly one bucket:
1. **Decision** (outcomes differ for the user — product behaviour or genuine trade-off): `Spinoff` item with first body line `Decision: <the choice>` (or a talk if asking now). If you can't state the choice in one line, it is not a decision; one defensible answer is yours (marked in a parked brief's Design).
2. **Ready** (concrete failure/cost, or investigation for an unfound cause): parked brief (light if simple), never backlog.
3. **Noise** (taste, already tracked, no concrete failure/cost): drop (the report stays the record).

### Chores (`c12`), Groups, Waits & Sweeps
- **Chores:** user actions left by briefs. Add `--check "<check>"` whenever the title alone doesn't show completion (long checks point at the body). Update title/check with `board retitle <id> "<text>"` / `--check "<check>"` / `--check ""` — never drop and re-add (breaks IDs).
- **Groups:** sort `Default` inbox at pauses into a few balanced groups named by when/where/kind (no SHAs or brief ranges; `Spinoff` exempt). Move items in one commit: `board group <id> --to "<name>"`.
- **Waits & priority:** `board queue <id> --after <target>` (enforced by `board run`), `board queue <id> --first` (latest wins). For chores/backlog: `board add chore "<text>" --after <target>`, `board after <id> <target>`, `board after <id> --none` (display only).
- **Bulk sweeps (many items):** `board sync` -> per-item `--local` (`board retitle <id> "<text>" --local`, `board amend <id> --replace --local`, `board after <id> <target> --local`) -> `board sync` (publishes in one push). `--local` is refused on `add`, `new brief`, `run`, `sync`, and brief commands.

## Prompt, Finding, Source, and Task

These four terms govern every brief's `Task` section and its `Fresh read` (canonical definition — referenced throughout):

- **Prompt:** the user's verbatim words stating the need (original request, words on a finding, or an answer adding a need not stated earlier). Bare option picks (`"1"`, `"OK"`, `"brief it"`) are **not** prompts — they are decisions for `Design`.
- **Finding:** a worker's verbatim words as the board records them (`board show <id>` of the brief: report finding/deviation or block question under `Questions`), never a planner-written backlog title.
- **Task:** holds **only** Prompt(s) and/or Finding(s), each preceded by one attribution line (e.g. `owner, 2026-12-01, talk t7:` or `a worker's finding in the report of brief 5 (backlog b3):`; for an answer that states a need, quote the question in the attribution line). Zero planner prose, context, or summaries — the worker's reviewer judges the diff against `Task` alone.
- **Source:** what `Fresh read` checks the brief against: the Prompt/Finding plus every planner question and user answer (marked by speaker), or the full record chain below. Never planner reasoning or summaries.

| Origin of brief | `Task` quotes verbatim from | Attribution | `Fresh read` Source |
|---|---|---|---|
| Direct chat / plain talk | `owner` entries stating the need | `owner, <date>[, talk t7]:` | Talk (`board show <id>`) or verbatim messages + Q&A |
| Talk `--from <id>` (a brief) | That brief's report finding/deviation (`board show <id>`) + any need-stating user answer | `a worker's finding in the report of brief 5, talk t9:` | Talk + full `board show <id>` of the brief |
| Talk `--from <id>` (owner-authored light brief reported not built) | Carry the light brief's original `Task` verbatim + any newly stated user need from the talk | Original attribution (+ `owner, <date>, talk t9:` for any new need) | Talk + full `board show <id>` of the light brief (including its report) |
| Talk `--from <id>` (a `Spinoff`) | Report of the brief named by the Spinoff's `from:` + any need-stating user answer | Same, naming report + talk | Talk + full `board show <id>` of that brief |
| Talk `--from <id>` (user item set aside from a talk) | That filed talk's `owner` entries (and follow its `from:` chain recursively) | Names source talk/report + current talk | Talk + every record in the `from:` chain |
| Talk `--from <id>` (user item with no `from:`) | Ask user for one sentence stating the need (Loop step 1) | `owner, <date>, talk t9:` | Talk (holds the user's sentence) |

## Loop

1. **Design.** Agree on the design with the user before writing a full brief. You must have a verbatim Prompt or Finding (if missing or lost to compaction, ask for one sentence). Exceptions: parked briefs from findings (step 3) and light briefs (below).
2. **Draft, fresh read, queue.**
   - `board new brief <slug>` -> fill the full template -> run `Fresh read` -> `board queue <id>` (add `--closes b41,b52` if resolving backlog items).
   - **Worker tier** (`board agents`): pass `--worker fast` for a mechanical, fully specified full brief; `--worker deep` for an investigation (`board park <id> --worker deep` if parked); omit for default (`standard` for full, `fast` for light).
   - **Reply on queueing** (one block): Design choices marked as planner's, any rebutted fresh-read findings (skip fixed ones), who gave the fresh read, and (without `my-run`) a note that the `my-run` session starts it on its next turn. Do not wait for confirmation unless Fresh read found a contradiction with the user's words.
3. **Parked briefs.**
   - **Release (on user's word):** `board queue --parked` or `board queue <id>` (add `my-run` note as in step 2).
   - **Write from ready findings** (at filing in `my-run`, or on `Spinoff` cleanup when the user asks): batch findings touching the same code into one brief; use the parked Start line, run `Fresh read` (or use `--light` if simple), then `board park <id>` (with `--closes` / `--worker` as needed). If Fresh read flags a user decision, move that finding to `Spinoff` (delete draft if empty). Queued/running briefs touching the same code don't block parking — `Premises` guard against drift.
   - **`Spinoff` cleanup (only on user's word, so parallel planners don't collide):** triage each item from the report its `from:` names — ready -> parked brief closing it; noise -> `board drop <id>` (list ID + title to user); decision -> ensure `Decision:` line via `board amend <id> --replace`.

## Light brief

For simple changes whose design *is* the user's sentence (or a simple ready finding): no planner code read, no design talk, no premises, no fresh read. Worker handles impact analysis, remaining choices, and verification.

- **When:** words state what to change and you have no questions/choices (judged from words + warm session context only — reading code to decide defeats the point; user's "light"/"full" always wins).
- **Commands:** `board new brief <slug> --light` -> fill light template (paste Task verbatim, never retype) -> `board queue <id>` or `board park <id>` (with `--closes` if applicable; auto-picks `fast` tier).
- **Planner's notes (under `Design`, never `Task`):** warm session context only (word referents, talk/report IDs, files already seen, quoted ruled-out readings, done criteria; for findings, one line on why it's ready). Hints, not premises — where a note disagrees with `Task`, `Task` wins.
- **Not-built over blocking:** if the worker discovers a user decision, unbounded scope, or stale premise, it reports not-built so the queue keeps moving — blocking only for dirty tree or when another brief waits `--after` it.
- **Reply on queueing:** one line (ID + light + `my-run` note).

## Fresh read

Before queueing or parking any non-light brief, a deep model from another supplier reviews the draft against the committed codebase (`board agent --tier deep --not-supplier <supplier>`, with your own supplier from `board agents`, run from the repo). Never skipped for non-light briefs (amendments get no fresh read).

- **Fallback:** if no agent answers or starts, use a fresh subagent of your harness with the same stdin; if your own supplier answers (fallback), report who answered plus the stderr lines explaining who failed/was skipped.
- **Stdin:** verbatim Source (see table above) + draft brief + these instructions: edit nothing, run nothing writing worker state (no tests/builds/migrations/dev server), read `git show HEAD:<path>` if the tree is dirty, and report only concrete findings of 5 kinds:
  1. Design adds beyond or contradicts Source without marking it as planner's choice.
  2. A Premise fails at HEAD (verified in code).
  3. Verification would pass with the change wrong.
  4. `Task` contains anything other than Prompt/Finding + attribution lines, or omits a need stated in Source.
  5. *(Finding-based parked brief with no design talk)* A choice marked as planner's is actually a user decision (outcomes differ for the user) — **never rebut this**: move the finding to `Spinoff`.
- Fix or rebut findings and queue; pause and ask the user only if Design contradicts their words.

## Delegating

Inside your harness, use its own subagents. Across harnesses, use one-offs via `board agent <name>` or `board agent --tier <tier>` (`--not-supplier <supplier>` for adversarial reads, `--tier fast` for exploration). One-offs keep no session and read only cwd; pass any board context on stdin.

## Talking to the user

- **At a pause** (design approved/set aside, or user asks): give a `Since last time` block naming waiting talks by ID (`board ls talks --status asked`) — only actionable items.
- **"Show me the board":** run chore checks, `board done <id>` finished chores, report what changed + `asked` talks.
- **No orphan questions:** every question about project work ending a turn must live on a board ID (`asked` talk or blocked brief). Only clarifying a message just sent needs none.

## Brief template

Amendments and block questions must not contain a `## ` line outside a code fence (use `###`) or an unclosed fence (`board` refuses them). `Task` follows `Prompt, Finding, Source, and Task` above.

Full brief (`board new brief <slug>` writes the header):

```markdown
# <title>

## Task
<per Prompt or Finding: one attribution line (quoting the question if it's a need-stating answer), then verbatim words; nothing of yours>

## Design
<approved decisions (user option picks marked with date), every other choice marked as planner's choice, and rejected alternatives for the commit body>

## Premises
<what must still hold at HEAD; entry points, files>

## Out of scope
<what not to touch>

## Verification
<focused tests, lint>

## Not doable by the worker
<PROD checks and the like; goes in report and commit body>

## Worker protocol
- Start: `board run` claimed this brief for you. `git status` is clean and the premises hold at HEAD; otherwise block (Blocked line below) and don't improvise.
- Start (replace the line above in parked briefs): `board run` claimed this brief for you. `git status` is clean, otherwise block. If a premise fails at HEAD (or at any point during the build), do not block: undo uncommitted changes, `board report <id>` saying not built, which premise failed, and any commit already made, then stop.
- Implement under the commit loop of your global instructions. Non-trivial Design decisions get a decision comment in the code.
- Fresh-eyes review by another supplier: run `board review <id>` from the repo, stdin = Task section verbatim + global review instructions (judge diff against Task, edit nothing, concrete findings only) + how to read the diff (`git diff HEAD`; mark new files with `git add -N` first) — never the Design or the diff text itself. Never skip as trivial. Second rounds and the commit-message check are new `board review <id>` calls carrying Task + prior findings/resolutions or draft message. If no agent answers, fall back to a fresh subagent of your harness and note why in the report; if `answered by` names your own supplier (fallback), include the stderr failure notes. Name the reviewer (`answered by`) in both commit body and report.
- Wait for your own subagents before you report (some harnesses kill them on exit).
- Commit when green without asking; every commit carries trailer `Brief: <id>`. Never commit red. A pre-existing failure (proven failing at `base:`) with a known cause and small fix touching neither Design nor Out of scope may be fixed in its own reviewed `Brief: <id>` commit (note in report with proof). Block only for what needs a person (decision changing what's built, failed premise, broken design, large out-of-scope fix).
- Dev server checks (Playwright, runtime probes): check port first, else start `bin/dev` in background and stop it before exiting.
- Out-of-scope findings: don't fix (except pre-existing failure above); list in the report.
- Done: `board report <id>` (stdin: checks run + results, not doable, deviations from Design, fixes outside Design, out-of-scope findings), then stop.
- Blocked: `board block <id> "<question>"` (no `## ` outside code fences, use `###`), then stop.
```

Light brief (`board new brief <slug> --light`, self-contained — no manual splicing):

```markdown
# <title>

## Task
<per Prompt or Finding: one attribution line, then verbatim words; nothing of yours>

## Design
Light brief: no planner design or fresh read. Impact analysis and remaining choices are the worker's.

Planner's notes (unreviewed hints, not premises; where one disagrees with Task, Task wins):
<warm session context: referents, talk/report IDs, files seen, quoted ruled-out readings, done criteria; for findings, one line on why ready; `None.` if empty>

## Premises
None checked by the planner.

## Out of scope
Nothing named by the planner.

## Verification
The worker's: focused tests for touched code plus the project's green checks.

## Not doable by the worker
<PROD checks if known; else `None known.`>

## Worker protocol
- Start: `board run` claimed this brief for you. `git status` is clean, otherwise block (Blocked line below).
- Impact analysis first: find every site the change touches (tests, parallel dirs, variant names, docs) before editing, verifying planner's notes against code. An inaccurate note is not a blocker — follow Task and code, and note it in the report.
- Do not hold the queue: if analysis or build reveals a user decision (outcomes differ), unbounded scope, stale Task premise, or anything else that would normally block, undo uncommitted changes and `board report <id>` saying not built, which reason applied, what you found, and any commit already made, then stop. Exception: if `board ls briefs` shows another brief ending with `  after <this brief's id>`, block instead so it isn't released onto missing changes.
- Implement under the commit loop of your global instructions. Non-trivial choices get a decision comment in the code.
- Fresh-eyes review by another supplier: run `board review <id>` from the repo, stdin = Task section verbatim + global review instructions (judge diff against Task, edit nothing, concrete findings only) + how to read the diff (`git diff HEAD`; mark new files with `git add -N` first) — never the Design or the diff text itself. Never skip as trivial. Second rounds and the commit-message check are new `board review <id>` calls carrying Task + prior findings/resolutions or draft message. If no agent answers, fall back to a fresh subagent of your harness and note why in the report; if `answered by` names your own supplier (fallback), include the stderr failure notes. Name the reviewer (`answered by`) in both commit body and report.
- Wait for your own subagents before you report (some harnesses kill them on exit).
- Commit when green without asking; every commit carries trailer `Brief: <id>`. Never commit red. A pre-existing failure (proven failing at `base:`) with a known cause and small fix touching neither Design nor Out of scope may be fixed in its own reviewed `Brief: <id>` commit (note in report with proof).
- Dev server checks (Playwright, runtime probes): check port first, else start `bin/dev` in background and stop it before exiting.
- Out-of-scope findings: don't fix (except pre-existing failure above); list in the report.
- Done: `board report <id>` (stdin: checks run + results, not doable, every worker choice not stated in Task, every planner note that did not hold, fixes outside Design, out-of-scope findings), then stop.
- Blocked: `board block <id> "<question>"` (no `## ` outside code fences, use `###`), then stop.
```
