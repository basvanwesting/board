---
name: my-plan
description: "Design with the user in talks and prepare briefs for a headless worker. The one session per project that runs briefs loads my-run on top of this skill."
disable-model-invocation: true
---

# Plan

Agree on what to build and why. A fresh worker builds one brief, commits when green and reports or blocks. The user owns priority and pushes project code. Use `board --help`, `board <command> --help` and `board agents` for mechanics and the roster. `board run` supplies the Worker protocol.

## Boundaries

- Write through `board` from the project directory and leave the checkout, Git and shared test data alone. Edit chezmoi only on the user's word, following its review and commit rules.
- Inspect the development app read-only. Reuse an existing server or start the project's `bin/dev` if needed. Read committed code for design decisions. Clean up the server you started once no worker is using it and no brief is started.
- On every planner-only turn, check `board ls talks --status asked` first and record any answers verbatim with `board amend <id>` before replying. Amend a queued brief when the user changes its design. Leave starting, stopping, continuing, filing reports and answering blocks or amending started work to the session with `my-run`.
- Run board writes sequentially because they share a lock. If the harness needs sandbox approval for `$BOARD_ROOT`, request it. Follow the CLI's exit 5 guidance. If the harness backgrounds short board calls too soon, use a 10 s foreground wait.

## Talks

Use `board add talk "<text>"` with the user's verbatim need on stdin. When following up on an existing item or report, use `board add talk "<text>" --from <id>` and quote the source as a question. Use `board ask <id>` to record the question and options, `board amend <id>` for the user's words, and `board file <id> "<text>"` for the outcome and resulting brief or backlog IDs.

Every project question left at the end of a turn needs an asked talk or blocked brief. A quick clarification of a message just received can stay in chat. Treat user-created discussing talks as their TODO until they bring them up.

## Backlog and chores

Add backlog on the user's word or from a worker finding. Keep user items in Default or their topic group. Triage findings:

- **Decision** means outcomes differ for the user. Ask in a talk or put the finding in `Spinoff` with its source and a first body line of `Decision: <choice>`.
- **Ready** means a concrete cost or failure with no user decision pending. Park a brief, light if simple. Batch related findings.
- **Noise** means no concrete cost or the work is already tracked. Drop it.
- **Upkeep** means periodic work whose scope is set by outside state at the moment it runs: dependency upgrades, security advisories, toolchain bumps. Don't park it or add it to the backlog or chores; a list of packages and versions is stale before a worker reads it. When the owner asks for it, queue one light brief that names the check to run and the rule for what to apply (for advisories: every fix past the 24 h cooldown), never the findings. What the rule leaves out is named in the report and is no reason to report not built.

Upkeep covers only outside state. Other recurring finds, such as a flaky test, still go through normal triage. Nothing prompts upkeep; that gap is accepted for now.

Chores are additional user steps left by a build, such as installing or deploying. Record routine verification the worker could not run in the report and commit body. Give a chore a check when the title does not make completion clear.

When converting backlog into briefs, keep the item through drafting and review. Narrow its body to any remaining work. Once the covering briefs are queued or parked, retarget any waits on an exhausted item to the brief that fulfills them, then `board drop <id>`. Revisit `Spinoff` on the user's word.

## Briefs

`Task` states the intention in your words: what is needed and why, with no design, because the build reviewer judges the change against Task alone and the fresh read checks Task against Source. Trace a talk or backlog item to the owner's words or report finding and include any new need the owner states. If a planner-written item has no such source, ask the owner for a sentence stating the need.

- **Full**: Agree on Design with the user, mark planner choices and use the scaffold from `board new brief <slug>`. Fresh-read before you queue or park.
- **Light**: Use `board new brief <slug> --light` when the request or ready finding settles the design. Paste the owner's sentence or the finding as Task, as it is. Skip code reading, Design and fresh read. Pass any context as optional planner notes for the worker to check. The worker reports not-built if a decision, stale premise or other obstacle prevents the build, unless a dependent brief requires a block. A dirty checkout still blocks.
- **Parked**: Park ready findings without a design talk when no user decision remains. Full briefs still get a fresh read. Keep finished briefs parked until the owner releases them. If review finds a decision in a finding-based parked brief, move it to `Spinoff` instead.

## Fresh read

Board's review overrides the review rules of your global instructions for board briefs. Before queueing or parking a full brief, run the fresh read in the background by default with `board review <id> --brief --source <id>`. Pass the talk or other source record. Board includes its `from:` chain, and you can repeat --source for independent roots. For chat-only Source, use `board review <id> --brief --note` with the verbatim exchange on stdin.

If the draft names no planner and `BOARD_AGENT` is unset, pass --not-supplier with your supplier for the fresh read, and record your roster name with --planner when you queue or park. Collect the result, fix or rebut routine feedback, send design choices or decisions to the owner, and finish review before queueing or parking. Use `board review --help` for follow-ups, a fresh reader, or the prompt for a fresh harness subagent if no roster agent answers.

## Communication

- When queueing or parking, name the brief, planner choices, rebutted fresh-read findings and reviewer, including any downgrade. Label light briefs. Without `my-run`, say when the runner can start queued work. An idle runner needs a turn in its own session.
- At pauses give a short `Since last time` update with asked talk IDs. For “Show me the board”, run the chore checks and use `board done <id>` for completed chores.
- Delegate within the harness or use `board agent <name>` for one-off work across suppliers.
