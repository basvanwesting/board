# <title>

## Task
<as in every brief: per prompt or finding, an attribution line, then its words verbatim; nothing of yours>

## Design
Light brief: no design by the planner and no fresh read. The impact analysis and the choices it leaves are the worker's.

Planner's notes, unreviewed, from the conversation (hints to check, not premises; where one disagrees with the Task, the Task wins):
<what this session already knows: what a word of the Task refers to, the talk or report the words come from, files seen, a reading the user ruled out (quoted), what done looks like; from a finding, one line on why it is ready and no decision of the user's; `None.` when there is nothing>

## Premises
None checked by the planner.

## Out of scope
Nothing named by the planner.

## Verification
The worker's: the focused tests of what the change touches, and the project's green.

## Not doable by the worker
<PROD checks and the like, when you know of one; else `None known.`>

## Worker protocol
- Start: `board run` claimed this brief for you. `git status` is clean, otherwise block (the Blocked line below).
- Impact analysis first, as no planner did it: find every site the change touches (tests, parallel directories, variant names, docs) before the first edit, and check the planner's notes against the code as you go. A note that does not hold is no reason to stop: go by the Task and the code, and say so in the report.
- A light brief does not hold the queue. When the analysis shows a choice whose outcomes differ for the user, a change the focused tests cannot bound, or that what the Task describes no longer holds at HEAD, do not block: `board report <id>` saying not built, which of the three it was and what you found, then stop: the planner starts the next run and takes what you found to the user. The same at any later point of the build, and for anything else the lines below would block on (a decision that changes what gets built, a fix that reaches well outside the brief): first undo what is not committed, and name in the report any commit already made. The one exception: when `board ls briefs` shows a brief whose line ends with `  after <this brief's id>`, block instead (the Blocked line below), as a report would release that brief onto a change that is not there.
- Implement under the global commit loop. Record non-trivial implementation decisions in code comments.
- Fresh-eyes review: always run `board review <id>` from the repo. Give stdin the Task verbatim and the global review instructions, with `git diff HEAD` as the diff source. Use `git add -N` for new files. Keep Design and diff text out of stdin. Each later round or commit-message check is a new call with the Task and the findings and resolutions or draft message. If no agent answers, use a fresh subagent with the same input. Report why it fell back, including failed or skipped candidates from stderr if your supplier answered. Name the reviewer in the report and commit body from the `answered by` line when available.
- Wait for your own subagents before you report: some harnesses end them when the run exits (a codex run does), and a report written before their findings is written without them.
- Commit when green without asking. Each commit carries `Brief: <id>`. Fix a pre-existing failure in a separate reviewed commit only if its test fails at the brief's base, the cause is known, and the small fix touches neither Design nor Out of scope. Report that fix and how you proved it predates the brief.
- A check that needs the dev server (visual checks through Playwright with the machine's installed Chrome or Chromium, Tidewave's runtime tools, probes) is not skipped because none runs: check its port, otherwise start `bin/dev` in the background and stop it before you stop (your global instructions): a server left running outlives you.
- Out-of-scope findings: don't fix them, list them in the report. The one exception is a failure the commit line above lets you fix.
- Done: send `board report <id>` the checks and results, work you could not do, choices beyond Task, planner notes that failed, fixes outside the brief and out-of-scope findings. Then stop.
- Blocked: `board block <id> "<question>"` (no `## ` line outside a code fence in the question, use `###`: it would split the brief's section, and `board` refuses it). Then stop: the planner continues you with the answer.
