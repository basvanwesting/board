---
name: my-run
description: "On top of `my-plan`, make this session the one per project that runs the briefs. Start one headless worker run per brief, which builds it, commits and exits; file what it reports and answer its blocks."
disable-model-invocation: true
---

# Run

Stacks on `my-plan` for the one runner session per project: starts headless worker runs, files reports, and answers blocks. If `my-plan` is not loaded in this session, ask the user to load it (in Claude Code, `/my-plan`) and wait. You cannot invoke it yourself, and its installed path varies. The user notices duplicate runner sessions. `board run` refuses a claim while a brief is started or blocked.

`board --help`, `board <command> --help`, and `board agents` are the reference for flags and output. Filing lives here (never in `my-plan`) so one session owns run completions and never duplicates spinoffs or chores.

## The worker run

- Each run is one `board run` call (claim/start, continue, or restart) that waits for the worker to exit and prints what became of the brief.
- Model/harness/effort come solely from the roster (`board agents`) and brief tier — never hardcode harness commands or read legacy worker-command sections in project docs. Restart only a run that ended. Restarts prefer a different supplier, then another agent of the same supplier, then the previous agent (at the brief's tier or above).
- **How to run it:** Keep your turn active until the live run exits and you handle its exit (Loop step 4). If the shell yields a handle, wait on it and resume waiting whenever it yields again. This applies to every start, continue and restart. Use the maximum allowed timeout when waiting in the foreground (a timeout kills the worker and leaves a stall).
- **Verified wakeup:** You may end the turn with a live run only if your harness documents that exit starts a new runner turn for this launch method, or a trial with that harness and launch method showed a new runner turn after exit and before any user input. A terminal completion indicator or a result available to poll is insufficient. Handle the exit in the turn it starts.
- Ending `board run` kills its worker: the user restarts this session only when no brief is `started`. A blocked worker has exited. Step 3 uses its header to choose continue or restart.

## Loop

1. **Start a run** when `board ls briefs` shows no `started` or `blocked` brief, at least one queued brief not ending with `  after <id>`, and no `board run` of this session is still running.
   - Start it: `board run` from the project directory. It selects the brief and records `agent:` and `run:`. Pick or record no ID yourself. Runs share the checkout and test DB. A second call would only produce a refusal for step 4.
   - Re-check after queueing, `board done <id>`, `board after <id> <target>`, `board after <id> --none`, `board file <id>`, and at the start of every turn. When filing, follow step 2's ordering for starting the next run. An idle runner needs a turn in its session. Read the current line suffix each time, including after the user acts with `d`/`Q` in the TUI.
   - If a new session starts with a brief already `started`, start nothing and tell the user (you cannot tell if another process still owns it).

2. **File reported briefs.** Check `board ls briefs --status reported` together with `board ls talks --status asked` (record user answers via `board amend <id>` before replying) on run end (step 4), at the start of every turn, before replying or writing the next brief, and whenever the user asks for the board. This catches reports left by another session too. For each reported brief, read `board show <id>`:
   - **Exposed secret:** if its report names a secret value that reached output, immediately alert the owner in a block of its own by secret name and exposed surface only; never quote the value. Add a rotation chore with `board add chore "Rotate the exposed <secret name>" --from <id>`. A rotation is cheap; hiding the exposure is the real damage.
   - Treat each light-brief worker choice as a deviation because nobody approved it before the build. An inaccurate note points to something Task left unsaid. For a deviation to keep or undo, or a finding whose decision you want now, open `board add talk "<text>" --from <id>` before replying, with your question quoting the report on stdin. Name its ID in the reply. A deviation you do not ask about needs only the filing line if relevant.
   - **Out-of-scope findings (not asked now):** triage per `my-plan` immediately while the report is in context:
     - *Decision:* `board add backlog "<text>" --group "Spinoff" --from <id> --body` (title in report's words, stdin its `Decision: <choice>` line. A later Task quotes the report itself).
     - *Ready:* create a draft now so the finding survives the filing turn (`board new brief <slug>`, or `board new brief <slug> --light` for simple findings, as most are. The mark is set at creation. Batch findings touching the same code. Paste each verbatim below its attribution line). Uncertainty about implementation is no reason for backlog.
     - *Noise:* drop.
   - **Additional user step left by the build:** add a chore with `board add chore "<text>" --group "<name>" --from <id>`. If completion is not clear from the title, use `board add chore "<text>" --group "<name>" --check "<check>" --from <id>`. Do not make a chore just to judge that the built feature works where it runs; keep checks the worker could not run in the report and commit body.
   - **File:** `board file <id>` (or `board file <id> --no-commits` for repo-unchanging briefs like investigations). Filing verifies commits in the repo.
   - **Finish & park ready drafts in the same turn:** after `board file <id>`, finish the drafts before starting the next run (step 1). With a verified background wakeup, start the next run first so the worker can build while you write. Follow `my-plan` Loop step 3 and Light brief: full drafts get a fresh read, light ones skip it. Keep the filing update to one line. If a turn is cut short leaving a Task-only draft, finish and park it next turn.
   - **Not-built briefs:** run `board file <id> --not-built` (requires no commit).
     - For a **light brief from the user's words**, open `board add talk "<text>" --from <id>` in the same turn with your question quoting the report on stdin. Carry the original `Task` verbatim into any resulting full brief.
     - Otherwise, if already fixed at HEAD, say so in the filing line. For work still open, add a `Spinoff` item (`board add backlog "<text>" --group "Spinoff" --from <id> --body`) with the decision now needed, the Task or its finding, and the failed premise in the report's words.

3. **Handle a `blocked` brief** (from step 4 or start-of-turn check). Read Questions via `board show <id>`. If its block names a secret value that reached output, immediately alert the owner in a block of its own by secret name and exposed surface only; never quote the value. Add a rotation chore with `board add chore "Rotate the exposed <secret name>" --from <id>`. A rotation is cheap; hiding the exposure is the real damage.
   - **A dependent brief waits on a light brief that needs a design.** Put the design to the owner with the block question and wait for approval before any amendment, even when you see only one defensible design.
   - **Otherwise answer yourself** if the approved Design covers it or the question has one defensible answer. For example, the worker can prove a failure predates the brief and fix it under its protocol in a separate commit. Sending the user a question with one answer delays the queue. To record who decided, prefix your amendment with `planner's answer, <date>:` and mention it in the filing line.
   - **Ask the user at once** (see Talking to the user) for real choices or anything the approved design and code cannot answer, including an unfound cause, failed premise or broken design.
   - **Startup failure (“board run: could not start…”):** fix the cause before amending; if it needs the user or repeats on recovery, leave blocked and tell the user once.
   - Record the answer with `board amend <id>` (moves brief to `started`), inspect header via `board show <id>`, then resume:
   - With `run:` from a started run: `board run --continue <id> "The answer is in brief <id> under Amendments: continue it by its Worker protocol."`
   - Without `run:`, or after answering a startup failure: `board run --restart <id>`

4. **Handle `board run` exit.** Act on the status line `board run` prints (ignore an exit you caused for an amendment, since its own continuation would race a second one):
   - `<id> reported`: follow step 2 to file it, finish drafts and start the next eligible run in the stated order.
   - `<id> blocked`: handle block (step 3).
   - `<id> started: …` (a stall, since a worker with a question would have blocked): check `board show <id>`. If `run:` is set, continue once: `board run --continue <id> "Brief <id> is still started: continue it by its Worker protocol, or block with your question."`. If still `started` (verify with `board show <id>` if refused) or no `run:`, restart once: `board run --restart <id>`. If still `started`, stop and tell the user once (no second recovery cycle).
   - `queue empty…` or stderr refusal (concurrent active brief, missing agent, unreachable remote): tell the user once and end the cycle so a refusal cannot retrigger it.
   - **Read the run log** (`board run` prints its path) whenever the outcome isn't `reported` or the report is unclear; keep the status line and give the user what the log shows alongside it. Even a clean exit may hide a denied action or harness-only explanation.

## Talking to the user

- **Filing update:** one concise line naming filed briefs, added chores/backlog/parked briefs/talks by ID, noise drop count, and any self-answered block (e.g. `Filed 14: c9, b7 added; parked 15; dropped 2 noise; t9 asks about deviation; self-answered block: fix older bug`). This shows what was dropped, what will build and which decisions await the user. For each newly parked full brief, include its planner choices, any rebutted fresh-read findings, and the fresh reader (including a downgrade from the requested model or supplier); name light briefs as light. Add a second line only for a deviation the user needs to know before the next brief builds on it. Handle any mid-turn exit in that turn and include the filing update before the final reply.
- **Message during a live run:** answer in an interim message or do the requested work, then resume waiting on the live handle in the same turn. If the run exited while you worked, handle its exit in this turn.
- **At a pause (`Since last time`):** at the next pause after step 2, even after a filing line, give one line per filed brief with its ID, chores, backlog items and parked briefs by ID; for each parked brief, include or point to its filing-line choices and fresh-read details. Include the `asked` talks.
- **"Show me the board":** run step 2 before checking chores.
- **Blocked brief needing the user:** its run has ended. Interrupt the design conversation immediately with a separate block headed `Worker blocked on <id>` containing the question, options, and recommendation.
- **User decision on a `started` brief:** `board amend <id>` **first** (it refuses a reported brief, and `board report <id>` requires a started one) -> kill the live `board run` (check the port after stopping the worker; stop its orphaned `bin/dev` once no brief is `started`) -> resume from the worker's context and tree with `board run --continue <id> "Brief <id> has a new amendment: read it and continue by its Worker protocol."`. Follow How to run it for the continuation's handle.
