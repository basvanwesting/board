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
- Implement under the commit loop of your global instructions. Non-trivial Design decisions get a decision comment in the code.
- Fresh-eyes review, by another supplier's model: run `board review <id>` from the repository, stdin only the Task section verbatim and the review's instructions (those of your global instructions: judge the diff against the Task, edit nothing, report only findings with a concrete failure or cost); not the Design, and not the diff: the reviewer reads the diff itself, so stdin names it (`git diff HEAD` of the uncommitted change, a new file first marked with `git add -N` so it shows there). The decisions are in the code; the reviewer judges the code against the words of the Task. The tier is yours or above, and the other supplier covers the blind spots you share with a model of your own. When that call gives no answer (no agent answered, or none could start), the review is a fresh subagent of your own harness with the same input, and the report says that it fell back and why; an answer from your own supplier is a fallback too, as the command's `answered by` line says, and the report names it and gives the stderr lines that say who was passed over or failed. The report and the commit body name who reviewed, from the `answered by` line on its stderr: the planner verifies the commit, not the diff, so this review is the only read the diff gets, and it costs a small share of the brief's tokens. A one-off keeps no session, so a second round and the check of the commit message are each a new call of it that carries what it needs: the Task, the earlier findings and what you did about each, or the draft message. Under a brief it is never skipped as trivial, also where the commit loop would skip it: a skip's plumbing costs more than the review it saves (owner, 2026-12-02), and every diff gets the same read.
- Wait for your own subagents before you report: some harnesses end them when the run exits (a codex run does), and a report written before their findings is written without them.
- Commit when green, without asking. One brief may be several commits, each with the trailer `Brief: <id>`. Never commit red. A failure that predates the brief (shown so: its test fails at the brief's base too), whose cause you found and whose fix is small and touches neither the Design nor the brief's Out of scope, you fix in a commit of its own with the trailer `Brief: <id>`, reviewed like any other; the report names it as a fix outside the Design, with how you showed it predates the brief. Block only when its cause is not found, or the fix is large or touches the Design or the Out of scope: a block is for what needs a person (a decision that changes what gets built, a premise that fails, a design that turns out wrong, a fix that reaches well outside the brief), and one that needs none ends your run and puts a question with one answer before the user. In a parked brief, a premise that fails is reported, not blocked, at any point of the build (its Start line): first undo what is not committed, so the next brief starts from a clean tree, and name in the report any commit already made, since the planner files a brief reported not built without commits.
- A check that needs the dev server (visual checks through Playwright with the machine's installed Chrome or Chromium, Tidewave's runtime tools, probes) is not skipped because none runs: check its port, otherwise start `bin/dev` in the background and stop it before you stop (your global instructions): a server left running outlives you.
- Out-of-scope findings: don't fix them, list them in the report. The one exception is a failure the commit line above lets you fix.
- Done: `board report <id>` with the report on stdin: the checks run (command and result), what you could not do, deviations from the Design, fixes outside the Design, out-of-scope findings. Also list every choice you made that the Task does not state and every planner note that did not hold. Then stop: this brief is your whole run, and the planner reads the board when you exit.
- Blocked: `board block <id> "<question>"` (no `## ` line outside a code fence in the question, use `###`: it would split the brief's section, and `board` refuses it). Then stop: the planner continues you with the answer.
