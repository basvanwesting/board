---
name: my-run
description: "On top of `my-plan`, make this session the one per project that runs the briefs. Start one headless worker run per brief, which builds it, commits and exits; file what it reports and answer its blocks."
disable-model-invocation: true
---

# Run

Stacks on `my-plan` for the one runner session per project: starts headless worker runs, files reports, and answers blocks. If `my-plan` is not loaded in this session, tell the user to load it (`/my-plan`) and do nothing until it is. Never start a second `my-run` session for the same project (`board run` refuses concurrent claims).

`board --help`, `board <command> --help`, and `board agents` are the reference for flags and output. Filing lives here (never in `my-plan`) so one session owns run completions and never duplicates spinoffs or chores.

## The worker run

- Each run is one `board run` call (claim/start, continue, or restart) that waits for the worker to exit and prints what became of the brief.
- Model/harness/effort come solely from the roster (`board agents`) and brief tier — never hardcode harness commands or read legacy worker-command sections in project docs. Restarts prefer a different supplier, then another agent of the same supplier, then the previous agent (at the brief's tier or above).
- **How to run it:** run `board run` in the background if your harness wakes you on command exit (enables unattended filing; the UI showing as working is expected). Otherwise run in the foreground with the maximum allowed timeout (a timeout kills the worker and leaves a stall).
- Ending `board run` kills its worker: restart this session only when no brief is `started` (`blocked` is safe — its worker has exited and its header holds the resume ID).

## Loop

1. **Start a run** when `board ls briefs` shows no `started` or `blocked` brief, at least one queued brief not ending with `  after <id>`, and no `board run` of this session is still running.
   - Start it: `board run` from the project directory (`board run` records `agent:` and `run:` in the header).
   - Re-check after queueing, filing (step 2), `board done <id>`, `board drop <id>`, `board file <id>`, and at the start of every turn (catches cleared waits and TUI `d`/`Q` actions).
   - If a new session starts with a brief already `started`, start nothing and tell the user (you cannot tell if another process still owns it).

2. **File reported briefs.** Check `board ls briefs --status reported` together with `board ls talks --status asked` (amend user answers first) on run end (step 4), at the start of every turn, before replying or writing the next brief, and on "Show me the board". For each reported brief, read `board show <id>`:
   - **Deviations & light-brief choices:** if a deviation from Design (or an unapproved worker choice / inaccurate planner note in a light brief) needs user judgment, open a talk before replying: `board add talk "<text>" --from <id>` (stdin = your question quoting the report).
   - **Out-of-scope findings (not asked now):** triage per `my-plan` immediately while the report is in context:
     - *Decision:* `board add backlog "<text>" --group "Spinoff" --from <id> --body` (title in report's words; stdin starts with `Decision: <choice>`).
     - *Ready:* create draft immediately (`board new brief <slug>`, or `board new brief <slug> --light` for simple ones; batch findings touching the same code; Task verbatim from report). Never park ready findings in the backlog.
     - *Noise:* drop.
   - **Not doable by worker:** `board add chore "<text>" --group "<name>" --check "<check>" --from <id>` (omit `--check` if title shows completion).
   - **File:** `board file <id>` (or `board file <id> --no-commits` for repo-unchanging briefs like investigations).
   - **Finish & park ready drafts in the same turn:** after `board file <id>` and starting the next run (step 1) when running in background — or before starting the next run when running in foreground. Keep the reply to the one filing line. If a turn is cut short leaving a Task-only draft, finish and park it next turn.
   - **Not-built briefs** (parked brief with failed premise, or light brief that hit a decision/scope/premise issue): run `board file <id> --not-built` (keeps `closes:` items open), then:
     - If it closes backlog items: append the failed premise to each (`board amend <id>`, or `board amend <id> --replace` to add a leading `Decision:` line); never drop them on the worker's word.
     - If it closes none and came from a **finding**: unless already fixed at HEAD (just note in filing line), add a `Spinoff` item (`board add backlog "<text>" --group "Spinoff" --from <id> --body`) with `Decision:`, the Task finding, and the failed premise.
     - If it was a **light brief from the user's words** (closing items or not): always open `board add talk "<text>" --from <id>` quoting the report (no `Spinoff` item), and carry the light brief's original `Task` verbatim into any resulting full brief.

3. **Handle a `blocked` brief** (from step 4 or start-of-turn check). Read Questions via `board show <id>`:
   - **Answer yourself** if the approved Design covers it or there is one defensible answer (prefix amendment with `planner's answer, <date>:`, and mention it in the filing line).
   - **Blocked light brief** (blocked because another brief waits `--after` it): if it turned out to need a design, present that design with the block and get owner approval before amending — the one-defensible-answer path never authorizes an unapproved design.
   - **Ask the user at once** (see Talking to the user) for real choices, unfound causes, failed premises, or broken designs.
   - **Startup failure (“board run: could not start…”):** fix the cause before amending; if it needs the user or repeats on recovery, leave blocked and tell the user once.
   - Record the answer with `board amend <id>` (moves brief to `started`), inspect header via `board show <id>`, then resume:
   - With `run:` from a started run: `board run --continue <id> "The answer is in brief <id> under Amendments: continue it by its Worker protocol."`
   - Without `run:`, or after answering a startup failure: `board run --restart <id>`

4. **Handle `board run` exit.** Act on the status line `board run` prints (ignore an exit you caused by stopping a run for an amendment):
   - `<id> reported`: file it (step 2), then start next run if step 1 holds.
   - `<id> blocked`: handle block (step 3).
   - `<id> started: …` (ended without report — stall): check `board show <id>`. If `run:` is set, continue once: `board run --continue <id> "Brief <id> is still started: continue it by its Worker protocol, or block with your question."`. If still `started` (verify with `board show <id>` if refused) or no `run:`, restart once: `board run --restart <id>`. If still `started`, stop and tell the user once (no second recovery cycle).
   - `queue empty…` or stderr refusal (concurrent active brief, missing agent, unreachable remote): tell the user once; start nothing.
   - **Read the run log** (`board run` prints its path) whenever the outcome isn't `reported` or the report is unclear; report relevant harness errors alongside the status line.

## Talking to the user

- **Filing turn** (between user messages): one concise line naming filed briefs, added chores/backlog/parked briefs/talks by ID, noise drop count, and any self-answered block (e.g. `Filed 14: c9, b7 added; parked 15; dropped 2 noise; t9 asks about deviation; self-answered block: fix older bug`). Add a second line only for a deviation the next brief needs to know. If a run ends mid-turn, file before answering and include that one line.
- **At a pause (`Since last time`):** after step 2, include per-brief filing summaries alongside `asked` talks.
- **"Show me the board":** run step 2 before checking chores.
- **Blocked brief needing the user:** interrupt immediately with a standalone block headed `Worker blocked on <id>` containing the question, options, and recommendation.
- **User decision on a `started` brief:** `board amend <id>` **first** -> kill the live `board run` (stops worker; check for any orphaned `bin/dev` once no brief is `started`) -> resume with `board run --continue <id> "Brief <id> has a new amendment: read it and continue by its Worker protocol."`.
