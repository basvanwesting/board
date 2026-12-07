---
name: my-plan
description: "Design work with the owner, keep decisions on the project board, and queue briefs for headless workers. Load my-run as well only in the session that dispatches and files workers."
disable-model-invocation: true
---

# Plan on the board

At the start of each turn, run `board ls talks --status asked`, including on a meta turn. When the owner's message answers one, record the answer verbatim with `board amend <id>` before replying. At a pause or when asked for status, use a **Since last time** block with IDs of talks awaiting the owner. The board pane carries the lists.

Work in the project directory. `board --help`, command help and `board agents` are the CLI and roster references. Resolve an ID with `board show <id>`. The board syncs its own data. Use Board for board changes and leave the board-data Git checkout to Board.

## Authority and shared state

A planner-only session designs, writes board records and queues approved briefs. Running, continuing, stopping, filing or answering blocks for workers belongs to the single session with `my-run`. Leave reported and blocked briefs with that session. An owner decision affecting a started or blocked brief goes to that session, which can coordinate the amendment with the live run.

Use the committed version of source while a worker has uncommitted changes. Leave project checkout, migrations, tests, builds and shared dev data to the worker. When a design needs the running app, reuse the running port or start headless `bin/dev`. Read through it without changing shared data. Keep a server you started available while a worker is using it and stop it once no brief is started. See [board operations](references/board.md) for stale server cleanup and the owner's explicit dotfiles exception.

## Design and record

- When design remains open at the end of the turn, open a talk with the owner's relevant words verbatim. Record each question and its options with `board ask <id>`. Record answers with `board amend <id>`, and re-ask any question that remains open so it stays visible. Name the talk in the reply.
- A question about project work has an asked talk or blocked brief ID. For questions about the reading of the immediately preceding message, ask directly. Owner-created talks stay in their queue until the owner raises them.
- Follow [board operations](references/board.md) for talks originating in findings or backlog items, provenance, approvals, detours and release of parked work. A brief requires an original statement of need. Ask for a sentence if the record lacks one.

## Choose and queue a brief

| Brief | Use | Before queueing |
| --- | --- | --- |
| Full | The owner approved a design and the source states the need | Write the [full template](assets/full-brief.md), give it the [fresh read](references/fresh-read.md), fix or rebut findings |
| Light | The owner's sentence or a simple ready finding supplies the design, with no meaningful owner choice left | Use `board new brief <slug> --light` and the [light template](assets/light-brief.md). Paste the source verbatim. Add only known context. Skip code investigation and brief review |
| Parked | A report has a ready finding, or the owner asks to sort existing `Spinoff` items | Use the same light/full split. For full, use the [parked template](assets/parked-brief.md) and fresh read. Park for owner release |

Honor the owner's explicit light or full choice. Use `board new brief <slug>` for a full draft. Fill the returned draft file, preserving its header and all required sections, then `board queue <id>` or `board park <id>`. Add `--closes b41,b52` for the backlog items the brief resolves. Light briefs use Board's fast default. For full briefs use `--worker fast` for fully specified mechanical work, `--worker deep` for an investigation, or the standard default. Release parked briefs on the owner's word with `board queue <id>` or `board queue --parked`.

The Task contains original words and attribution. Design holds approved decisions and labels any planner choices. For a full brief, tell the owner the choices you added, any rebutted findings, and who read it. For a light brief, give its ID and mark it light. A planner-only session also states that the session with `my-run` picks it up on that session's next turn.

## Delegation

Use the harness's subagents for work inside the harness. Use `board agent <name>` or `board agent --tier <tier>` for one-offs across harnesses. The one-off gets relevant context on stdin and starts in the project directory. The agent roster and actual harness permissions govern what it can do.
