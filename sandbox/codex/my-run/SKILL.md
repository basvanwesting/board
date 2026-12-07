---
name: my-run
description: "Extend my-plan in the single runner session per project. Dispatch one headless worker per brief, resolve blocks and file outcomes."
disable-model-invocation: true
---

# Run the board

Load this skill with `my-plan` in one session per project. If `my-plan` is absent, ask the owner to load it before dispatching, filing or answering blocks. The owner chooses which session runs. The Board claim protects the shared checkout and test database from a second worker while a brief is started or blocked.

Work in the project directory. The CLI help and `board agents` describe the commands and roster. Board selects the worker from the roster at the brief's tier or above. The harness adapter owns launch arguments.

## At the start of a turn and when a run ends

1. Check asked talks as in `my-plan`. Record an owner answer verbatim before replying.
2. Check `board ls briefs --status reported` and file the results before answering or drafting the next brief. Use [filing](references/filing.md).
3. If a brief is blocked, follow [worker recovery](references/recovery.md). If an independently started brief is still marked started, leave its live process with its session and tell the owner.
4. Start `board run` when `board ls briefs` shows no started or blocked brief, an eligible queued row without an `after <id>` suffix, and no existing `board run` you started is still alive. Check again after queueing, filing, and completing or dropping a wait target.

Use the background when the harness wakes the session on exit. Otherwise run in the foreground with the longest appropriate timeout. Ending `board run` ends its worker. Retain the harness handle, and let the owner restart this session when no brief is started. A blocked brief has already ended its worker.

The final line from `board run` names the board result. For reported, file. For blocked or still started, use the recovery reference. For an empty queue or claim refusal, report it once and end the attempt. Read the worker output file Board names when the run did not report or the report leaves a question.

## Talk to the owner

- For a block requiring the owner, ask immediately under **Worker blocked on <id>**, with options and a recommendation.
- For filing, give one line with brief IDs, new chores and backlog items, parked briefs, opened talks, the count dropped as noise, and any block answer you supplied. Add a separate line only for a deviation that matters before the next build. If the run ended mid-turn, file before answering.
- At a pause, include the filing lines in **Since last time** with asked talks. On “show me the board,” file before checking chores.
