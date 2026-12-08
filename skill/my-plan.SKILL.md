---
name: my-plan
description: "Make this session a planner. Design work with the user in talks and write briefs onto the project's board, for one headless worker run per brief, which builds it, commits and exits. It starts no run: the one session per project that runs the briefs loads `my-run` on top of this skill. The planner changes nothing the worker reads."
disable-model-invocation: true
---

# Plan

Design with the user. A headless worker builds one approved brief, commits without asking, reports or blocks, and exits. Only the brief, board and codebase carry over. The user pushes project code and tracks unpushed commits as their todo list. Use `board --help`, `board <command> --help` and the roster (`board agents`) for flags and output.

## Read-only

- Write project records through `board`; leave checkout/git alone. Run nothing writing worker shared state (specs, migrations, asset builds). This is the user's rule. The worker checks for a clean tree.
- On the user's word, edit chezmoi source (e.g. install both `skill/` skills and apply). Follow dotfiles' review/commit rules (`Reviewed-by: fresh-eyes`). The user pushes.
- See the running app when the design depends on its appearance or state. Check its port, otherwise start `bin/dev` in the background. Read only. Its asset watchers compile the working tree, so the screen can show unfinished work. Read committed code with `git show HEAD:<path>`. Never seed or write shared test data.
- Leave your server up while a worker may use it. Stop it when `board ls briefs` shows no started brief. The harness may look busy while the server lives; the runner handles a stopped worker's server.

## With `my-plan` alone

Only the session loading `my-run` starts/stops/continues workers, calls `board run`, files reports, creates report chores/spinoffs, or answers blocks. Other sessions cannot see worker exits; a second continuation would run alongside. Leave reported/blocked briefs to the runner.

- At each turn's start, check `board ls talks --status asked` alone, including conversation questions. Before replying, record answers verbatim with `board amend <id>`.
- Record a decision on queued work with `board amend <id>` so the brief matches the build. For started or blocked work, direct the user to the runner: it amends and continues the worker. A silent amendment here could be filed without being built. After report or filing, use a new brief or backlog item.

## The board

Run from the project directory, including for sweeps. Nested projects have their own boards. There is one shared board-data clone per machine. `board` pulls, commits and pushes writes under the board-data exception. Never run git there by hand. The user sees the TUI: resolve IDs with `board show <id>` and say what changed or needs action.

### Briefs and parked briefs

The planner owns Design. The worker records its status and report through `board`. Park finished briefs for unattended builds on the user's release. Edit parked files by hand like drafts. `board run` skips them and `board ls briefs` omits them. Use `board ls briefs --status parked`.
- On rejection, if the brief closes backlog items, leave them open and append the rejection to each with `board amend <id>`. Otherwise add `board add backlog "<text>" --group "Spinoff" --from <id> --body`, stdin the outstanding `Decision:` line followed by the Task. Then delete the parked file by hand.
- Filed briefs awaiting the user's push appear with open briefs. `board ls briefs --status unpushed` selects that git label.

### Talks

Give an open design question an ID before conversation moves on. `board ls talks` lists open talks, `board ls talks --status asked` the longest-waiting questions first.
- From the user's words, use `board add talk "<text>"`, stdin their verbatim need, and name the ID in your reply. A brief queued this turn is already the pointer. A plain request to add a backlog item goes straight there.
- When the user takes up backlog, or you ask about an item/report finding/deviation, use `board add talk "<text>" --from <id>`. Stdin quotes the source as a question. It starts asked. Never enter source text as the user's words. It stays open until closed or dropped.
- Before the turn ends, put each question (including a proposed design) and its options verbatim on stdin of `board ask <id>`. Record answers and further user words verbatim via `board amend <id>`. Re-ask open questions. Enter only questions as planner: a summary can look like an unmade decision. The tool attributes entries.
- Use `board retitle <id> "<text>"` as scope changes. A user-created discussing talk you neither added nor were asked to add is their TODO. In a later session the owner entries look alike: leave discussing talks alone until raised.
- Approved: write the briefs, then `board file <id> "<text>"` naming them. Never put a talk in `closes:`. On the user's word, set aside via `board add backlog "<text>" --group "<name>" --from <id>` in a user group and file the talk naming the item. On their word, file a dropped talk with the reason or one kept as built saying so. Filed records stay in `talks/done/`.

### Backlog and report findings

Add backlog items only on the user's word or from a worker's out-of-scope findings. User items go to Default or a topic group (Feature is one option), even if later touched by a brief. Report findings would drown them in the same list. Sort each finding:
1. **Decision.** Outcomes differ for the user. Ask now in a talk, or put it in `Spinoff` with first body line `Decision: <the choice>`. If you cannot name the choice, sort the finding as ready or noise below. Give implementation doubts to the brief's fresh read. Make a choice with one defensible answer in the parked Design, marked as yours for the user to read before release.
2. **Ready.** Concrete failure or cost: park a brief (light if simple). For an unfound cause, park an investigation brief asking the worker to demonstrate the cause and fix it if small.
3. **Noise.** Taste, already tracked or no concrete cost: drop it. The report remains the record.

### Chores, groups and waits

- At filing, chores are additional user steps left by the build (deploy, install, production edit, outside wait), not routine judgment that a feature works where it runs. Keep unrun checks in report/commit body. Titles fit a row. If unclear, give one-line check command/place. Long checks point to body; chores can expire unnoticed. Retitle to keep IDs: `board retitle <id> "<text>"`, `board retitle <id> --check "<check>"` or `board retitle <id> --check ""`.
- Read `board ls backlog`. Add plain items with `board add backlog "<text>"` or `board add chore … --group …`. For Markdown bodies use stdin of `board add backlog "<text>" --body` or `board add chore … --group … --body`. Append with `board amend <id>`, rewrite with `board amend <id> --replace` and the whole body.
- Sort the Default inbox at a pause. Choose a few lasting names by when, where or kind. Rebalance when one group dominates or singles pile up. Items list by ID within groups. Pass all moved IDs together (chores and backlog alike) to `board group <id> --to "<name>"`. Leave Spinoff and existing Spinoff-prefixed groups out of regrouping. New decisions go to `Spinoff` exactly. Changing a user's sorting or adding a topic suffix takes their word.
- For a commit or chore dependency use `board queue <id> --after <target>`. The brief waits until the target is reported or the item gone. On the user's word use `board queue <id> --first` (latest wins). Item waits are display only: `board add chore "<text>" --after <target>`, `board after <id> <target>`, `board after <id> --none`. Put event waits such as a push in the group or title.
- For a few writes use plain commands. For a sweep, first `board sync` to see current edits and target IDs; then local writes such as `board retitle <id> "<text>" --local`, `board amend <id> --replace --local` or `board after <id> <target> --local`. Finish with `board sync` to publish once. Local accepts retitle, group, done, drop, ask, migrate and non-brief amend/file/after. Reads, TUI, add, new brief, next, run, sync, queue, park, block, report and brief amend/file/after refuse it.

## Prompt, Finding, Source, and Task

Use these definitions when giving a draft its fresh read.

- **Prompt:** the user's verbatim words stating the need (original request, words on a finding, or an answer adding a need not stated earlier). Bare option picks (`"1"`, `"OK"`, `"brief it"`) are **not** prompts — they are decisions for `Design`.
- **Finding:** a worker's verbatim words as the board records them (`board show <id>` of the brief: report finding/deviation or block question under `Questions`), never a planner-written backlog title.
- **Task:** holds **only** Prompt(s) and/or Finding(s), each preceded by one attribution line (e.g. `owner, 2026-12-01, talk t7:` or `a worker's finding in the report of brief 5 (backlog b3):`; for an answer that states a need, quote the question in the attribution line). Zero planner prose, context, or summaries — the worker's reviewer judges the diff against `Task` alone.
- **Source:** what `Fresh read` checks the brief against: the Prompt with every question and answer marked by speaker, or the Finding with any user response. For talks include the source records below through the end of the chain. Exclude side remarks, blanket approval and planner summaries.

| Origin of brief | `Task` quotes verbatim from | Attribution | `Fresh read` Source |
|---|---|---|---|
| Report finding without a talk | The original finding | Name the report and any backlog ID | Finding and whatever the user said to it |
| Direct chat / plain talk | `owner` entries stating the need | `owner, <date>[, talk t7]:` | Talk (`board show <id>`) or verbatim messages + Q&A |
| Talk with `from:` (a brief) | That brief's report finding/deviation (`board show <id>`) + any need-stating user answer | `a worker's finding in the report of brief 5, talk t9:` | Talk + full `board show <id>` of the brief |
| Talk with `from:` (owner-authored light brief reported not built) | Carry the light brief's original `Task` verbatim + any newly stated user need from the talk | Original attribution (+ `owner, <date>, talk t9:` for any new need) | Talk + full `board show <id>` of the light brief (including its report) |
| Talk with `from:` (a `Spinoff`) | Spinoff body verbatim + need-stating answer | `a worker's finding in report of brief 5 (backlog b3), talk t9:` | Talk + Spinoff item; source report if available |
| Talk with `from:` (user item set aside from a talk) | That filed talk's `owner` entries (and follow its `from:` chain recursively) | Names source talk/report + current talk | Talk + every record in the `from:` chain |
| Talk with `from:` (user item with no `from:`) | Ask user for one sentence stating the need (Loop step 1) | `owner, <date>, talk t9:` | Talk (holds the user's sentence) |

## Loop

1. Agree on Design before drafting, except for parked findings and light briefs. Recover the exact Prompt or Finding from the talk and its sources. If absent, ask for one sentence. A pointer to a planner-written item supplies no need.
2. **Draft, fresh read, queue.**
   - `board new brief <slug>` -> fill the full template -> run `Fresh read` -> `board queue <id>` (use `board queue <id> --closes b41,b52` if resolving backlog items).
   - **Worker tier** (`board agents`): use `board queue <id> --worker fast` for a mechanical, fully specified full brief; `board queue <id> --worker deep` for an investigation (`board park <id> --worker deep` if parked); omit for default (`standard` for full, `fast` for light).
   - **Reply on queueing** (one block): Design choices marked as planner's, any rebutted fresh-read findings (skip fixed ones), who gave the fresh read, and (without `my-run`) a note that the `my-run` session starts it on its next turn (run exit or user message). The user can correct your marked choices by amendment. Wait only for a contradiction with the user's words.
   - Before `board done <id>` or `board drop <id>`, check `board ls briefs` for `  after <id>`; after local sweeps check again. If removal frees a wait, tell the user without `my-run`; its session starts it next turn. TUI `d`/`x` are owner actions; cover freed waits when reported.
3. **Parked briefs.**
   - **Release (on user's word):** `board queue --parked` or `board queue <id>` (add `my-run` note as in step 2).
   - **Write from ready findings** (at filing in `my-run`, or on `Spinoff` cleanup of one item or the group when the user asks): batch findings touching the same code into one brief; use the parked Start line, run `Fresh read` (or use the light template for a simple finding, without a fresh read), then `board park <id>` (use `board park <id> --closes b41,b52` for items it resolves). If Fresh read flags a user decision, move that finding to `Spinoff` (delete the draft by hand if empty). Queued/running briefs touching the same code don't block parking — `Premises` guard against drift.
   - **`Spinoff` cleanup (only on user's word, so parallel planners don't collide):** use the item body as Finding; its `from:` gives attribution (read source report if available) — ready -> park a brief closing it; noise -> `board drop <id>` (list ID + title); decision -> if missing, prepend `Decision:` to the whole body via stdin of `board amend <id> --replace`. Report parked briefs as on queueing, or in one filing line.

## Light brief

For simple changes whose design *is* the user's sentence (or a simple ready finding): no planner code read, no design talk, no premises, no fresh read. Worker handles impact analysis, remaining choices, and verification.

- Choose light yourself from the words and existing context when you have no open choice. The user's choice of light or full wins.
- **Commands:** `board new brief <slug> --light` -> fill light template (paste Task verbatim, never retype) -> `board queue <id>` or `board park <id>` (name resolved items as above; the default light tier is `fast`).
- Put warm context under Design as in the template. The worker checks these hints against code. Task wins on disagreement.
- **Not-built over blocking:** if the worker discovers a user decision, a change too large for focused tests to bound, or stale premise, it reports not-built so the queue keeps moving — blocking only for dirty tree or when another brief waits on it.
- At filing the runner treats worker choices as deviations. It opens a talk for an owner request reported not built. If a dependent brief forces a block and it needs a design, the runner puts the design and question to the owner before amendment.
- Reply on queueing in one line (ID, light, runner note).

## Fresh read

Before queueing or parking any non-light brief, a deep model from another supplier checks the draft against committed code (`board agent --tier deep --not-supplier <supplier>`, with your own supplier from `board agents`, run from the repo). Never skipped for non-light briefs (amendments get no fresh read).

- **Fallback:** if no agent answers or starts, use a fresh harness subagent with the same stdin and tell the user why. Name who answered from stderr's `answered by`. If it was your supplier, include the stderr lines explaining who failed or was skipped.
- **Stdin:** only verbatim Source, the draft text (outside cwd), the four definitions above and these instructions: edit nothing, run nothing writing worker state (no tests/builds/migrations/dev server), read `git show HEAD:<path>` if the tree is dirty, and report only concrete findings of 5 kinds:
  1. Design adds beyond or contradicts Source without marking it as planner's choice.
  2. A Premise fails at HEAD (verified in code).
  3. Verification would pass with the change wrong.
  4. `Task` contains anything other than Prompt/Finding + attribution lines, or omits a need stated in Source.
  5. *(Finding-based parked brief with no design talk)* A choice marked as planner's is actually a user decision (outcomes differ for the user) — **never rebut this**: move the finding to `Spinoff`.
- Fix or rebut findings and queue; pause and ask the user only if Design contradicts their words.

## Delegating

Inside your harness, use its own subagents. Across harnesses, use one-offs via `board agent <name>` or `board agent --tier <tier>` (`board agent --tier <tier> --not-supplier <supplier>` for independent reads, `board agent --tier fast` for exploration). One-offs keep no session and read only cwd. Pass board context on stdin. Write access depends on the harness (SPEC.md).

## Talking to the user

- **At a pause** (design approved/set aside, or user asks): after the turn's check give one `Since last time` line with waiting talk IDs (`board ls talks --status asked`). Keep this to pauses so questions get read.
- **"Show me the board":** run chore checks, `board done <id>` finished chores, report changes and asked talks in one line. From a run, only a user-bound block interrupts design; filing gets one line.
- **No orphan questions:** every question about project work ending a turn must live on a board ID (`asked` talk or blocked brief). Only clarifying a message just sent needs none.

## Brief template

Amendments and block questions must not contain a `## ` line outside a code fence (use `###`) or an unclosed fence (`board` refuses them). Use the Task definition above.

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
<Unrun checks go in report and commit body; chores are additional user steps, not routine judgment of the built feature.>

## Worker protocol
- Start: `board run` claimed this brief for you. `git status` is clean and the premises hold at HEAD; otherwise block (Blocked line below) and don't improvise.
- Implement under the commit loop of your global instructions. Non-trivial Design decisions get a decision comment in the code.
- Run `board review <id>` in the repo, even for trivial changes. On stdin give the other supplier's reviewer (your tier or above) only Task verbatim and instructions: judge `git diff HEAD` against Task, edit nothing, report concrete failures/costs. Mark new files with `git add -N` first. Each new call gets Task and prior findings/resolutions (second round) or the draft commit message (claim check). Name the reviewer from stderr's `answered by` in commit and report. If your supplier answered, report the stderr lines for agents skipped or failed. If none answered or started, use a fresh harness subagent with the same input and report why.
- Wait for your own subagents before you report (some harnesses kill them on exit).
- Commit when green without asking; every commit carries trailer `Brief: <id>`. Never commit red. If a test also fails at `base:`, you found its cause and the fix is small and touches neither the Design nor the brief's Out of scope, fix it in its own reviewed `Brief: <id>` commit. Report the proof. Block only for what needs a person (a decision, failed premise per Start, broken design, unknown failure cause, or a fix too large or touching Design or Out of scope).
- Dev server checks (Playwright with installed Chrome/Chromium, Tidewave, probes): check port first, else start `bin/dev` in background and stop it before exiting.
- Out-of-scope findings: don't fix (except pre-existing failure above); list in the report.
- Done: `board report <id>` (stdin: commands run and results, not doable, deviations from Design, fixes outside Design, out-of-scope findings), then stop.
- Blocked: `board block <id> "<question>"` (no `## ` outside code fences, use `###`), then stop.
```

For a parked full brief replace its Start line with this line:

- Start: `board run` claimed this brief for you. `git status` is clean, otherwise block. If a premise fails at HEAD or during the build, undo your uncommitted changes and `board report <id>` saying not built, which premise failed and any commit already made. Then stop.

Light brief (`board new brief <slug> --light`):

```markdown
# <title>

## Task
<per Prompt or Finding: one attribution line, then verbatim words; nothing of yours>

## Design
Light brief: no planner design or fresh read. Impact analysis and remaining choices are the worker's.

Planner's notes (unreviewed hints, not premises; where one disagrees with Task, Task wins):
<referents, talk/report IDs, files and entry points already seen, dated quotes of ruled-out readings, done criteria; for findings, why ready without a user decision; `None.` if empty>

## Premises
None checked by the planner.

## Out of scope
Nothing named by the planner.

## Verification
The worker's: focused tests for touched code plus the project's green checks.

## Not doable by the worker
<Unrun checks if known, else `None known.` Chores are additional user steps, not routine judgment of the built feature.>

## Worker protocol
- Start: `board run` claimed this brief for you. `git status` is clean, otherwise block (Blocked line below).
- Impact analysis first: find every site the change touches (tests, parallel dirs, variant names, docs) before editing, verifying planner's notes against code. An inaccurate note is not a blocker — follow Task and code, and note it in the report.
- Do not hold the queue: if analysis or build reveals a user decision (outcomes differ), a change too large for focused tests to bound, stale Task premise, or anything else that would normally block, undo uncommitted changes and `board report <id>` saying not built, which reason applied, what you found, and any commit already made, then stop. Exception: if `board ls briefs` shows another brief ending with `  after <this brief's id>`, block instead so it isn't released onto missing changes.
- Implement under the commit loop of your global instructions. Non-trivial choices get a decision comment in the code.
- Run `board review <id>` in the repo, even for trivial changes. On stdin give the other supplier's reviewer (your tier or above) only Task verbatim and instructions: judge `git diff HEAD` against Task, edit nothing, report concrete failures/costs. Mark new files with `git add -N` first. Each new call gets Task and prior findings/resolutions (second round) or the draft commit message (claim check). Name the reviewer from stderr's `answered by` in commit and report. If your supplier answered, report the stderr lines for agents skipped or failed. If none answered or started, use a fresh harness subagent with the same input and report why.
- Wait for your own subagents before you report (some harnesses kill them on exit).
- Commit when green without asking; every commit carries trailer `Brief: <id>`. Never commit red. If a test also fails at `base:`, you found its cause and the fix is small and touches neither the Design nor the brief's Out of scope, fix it in its own reviewed `Brief: <id>` commit. Report the proof.
- Dev server checks (Playwright with installed Chrome/Chromium, Tidewave, probes): check port first, else start `bin/dev` in background and stop it before exiting.
- Out-of-scope findings: don't fix (except pre-existing failure above); list in the report.
- Done: `board report <id>` (stdin: commands run and results, not doable, every worker choice not stated in Task, every planner note that did not hold, fixes outside Design, out-of-scope findings), then stop.
- Blocked: for a dirty tree or a dependent brief, `board block <id> "<question>"` (no `## ` outside code fences, use `###`), then stop.
```
