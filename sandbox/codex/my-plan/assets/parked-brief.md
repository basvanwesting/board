# <title>

## Task
<per prompt or finding, an attribution line (for an answer, one that quotes the question it answers), then its words verbatim: the user's words that state the need, or a worker's finding as the board records it; nothing of yours>

## Design
<approved decisions (the user's answers that only choose among your options among them, marked as theirs with the date), every other choice marked as the planner's choice, and the rejected alternatives the commit body should name>

## Premises
<what must still hold at HEAD; entry points, files>

## Out of scope
<what not to touch>

## Verification
<focused specs, lint>

## Not doable by the worker
<PROD checks and the like; these go in the report and the commit body>

## Worker protocol
- Start: `board run` claimed this brief. Block if `git status` is dirty. If a premise fails at HEAD or during the build, undo uncommitted changes and `board report <id>` saying not built, which premise failed and any commit already made. Then stop.
- Implement under the commit loop of your global instructions. Non-trivial Design decisions get a decision comment in the code.
- Fresh-eyes review: always run `board review <id>` from the repo. Give stdin the Task verbatim and the global review instructions, with `git diff HEAD` as the diff source. Use `git add -N` for new files. Keep Design and diff text out of stdin. Each later round or commit-message check is a new call with the Task and the findings and resolutions or draft message. If no agent answers, use a fresh subagent with the same input. Report why it fell back, including failed or skipped candidates from stderr if your supplier answered. Name the reviewer in the report and commit body from the `answered by` line when available.
- Wait for your own subagents before you report: some harnesses end them when the run exits (a codex run does), and a report written before their findings is written without them.
- Commit when green without asking. Each commit carries `Brief: <id>`. Fix a pre-existing failure in a separate reviewed commit only if its test fails at the brief's base, the cause is known, and the small fix touches neither Design nor Out of scope. Report that fix and how you proved it predates the brief.
- If a real owner choice, broken design, unexplained pre-existing failure or larger out-of-scope fix prevents completion, block with the question.
- A check that needs the dev server (visual checks through Playwright with the machine's installed Chrome or Chromium, Tidewave's runtime tools, probes) is not skipped because none runs: check its port, otherwise start `bin/dev` in the background and stop it before you stop (your global instructions): a server left running outlives you.
- Out-of-scope findings: don't fix them, list them in the report. The one exception is a failure the commit line above lets you fix.
- Done: `board report <id>` with the report on stdin: the checks run (command and result), what you could not do, deviations from the Design, fixes outside the Design, out-of-scope findings. Then stop: this brief is your whole run, and the planner reads the board when you exit.
- Blocked: `board block <id> "<question>"` (no `## ` line outside a code fence in the question, use `###`: it would split the brief's section, and `board` refuses it). Then stop: the planner continues you with the answer.
