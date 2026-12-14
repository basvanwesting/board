---
name: my-run
description: "On top of my-plan, make this the one runner session per project. Start headless workers, file their reports and answer their blocks."
disable-model-invocation: true
---

# Run

Load this on top of `my-plan` in one session per project. If `my-plan` is missing, ask the user to load it before running. This session owns the work between runs so reports, spinoffs and chores are filed once. Use CLI help for mechanics.

## The worker run

- **How to run it:** Keep your turn active until the live run exits and you handle its exit. Wait on a live handle each time the shell yields. Ending `board run` kills its worker.
- End the turn with a live run only if the harness documents a new turn on exit for that launch method, or a trial showed one before any user input. An exit indicator or a result available to poll is insufficient. Handle the exit in the turn it starts.
- When a fresh session finds a brief already started, leave its claim alone and tell the user. For an explicit owner-requested restart of a started brief, see `board run --restart <id>`.

## Loop

1. **Start a run.** Call `board run` from the project directory when idle, at turn start and after freeing work. Check for reported and blocked work first.
2. **File reports.** On run exit and turn start, check `board ls briefs --status reported` and `board ls talks --status asked`. Record talk answers per `my-plan`. Read each report with `board show <id>`. Treat light-brief worker choices as deviations. Triage findings per `my-plan`, open a talk with `board add talk "<text>" --from <id>` for decisions you need now, and add chores for additional user steps.
   - Use `board file <id>` or `board file <id> --no-commits` for a repo-unchanging build. Finish and park ready drafts in the same turn before starting more work. With verified wakeup you may start the next run after filing and finish the drafts while it builds.
   - Use `board file <id> --not-built` for a not-built report. Open a talk for a light brief from the owner's words and preserve its original Task in any resulting full brief. For other briefs, report if the work is already done at HEAD or put unresolved work and the decision it needs in `Spinoff`.
3. **Handle blocks.** Read Questions with `board show <id>`. Answer when Design covers it or there is one defensible answer. Prefix your answer with `planner's answer, <date>:`. Escalate real choices, failed premises, or a light brief that needs design to unblock a dependent. Fix a startup failure before resuming, or leave it blocked if it needs the user. Record the answer with `board amend <id>`, then `board run --continue <id>`.
4. **Handle exit.** File a reported brief or handle a blocked one, then run eligible work. Read the run log whenever the outcome is anything other than reported or is unclear. On a stall, use board's outcome and log to tell the user what happened. For a refusal, resolve the reported cause before trying again. For exit 5, get approval and retry the same command as instructed. An empty queue needs a mention only if the user is waiting.

## Secret exposure

If a report or block mentions a secret value that reached output, immediately alert the owner in a separate message using only the secret name and exposed surface. Never quote the value. Before filing or resuming, add a rotation chore with `board add chore "Rotate the exposed <secret name>" --from <id>`.

## Communication

- Give a one-line filing update with IDs, choices, self-answered blocks and the number of findings dropped as noise. Include the parked-brief review details from `my-plan`. At the next pause, summarize filed briefs and follow-ups by ID under `Since last time`, including asked talks. For “Show me the board”, file reports before checking chores.
- Interrupt immediately for a block needing the user. Give the brief ID, question, options and recommendation.
- If the user makes a decision on a started brief, record it first with `board amend <id>`, then stop the live run and clean up its orphaned dev server if applicable. Skip normal exit handling for the run you stopped and use `board run --continue <id>`. Handle the new run's exit yourself.
