# Filing a worker report

Read the report with `board show <id>`. File only from the session owning `my-run` so findings and chores are recorded once.

## Built or completed

1. Read each deviation and out-of-scope finding. Consider light-brief worker choices as deviations. A failed planner hint is evidence of what the Task did not capture.
2. If asking the owner now, open a talk with `board add talk "<title>" --from <id>` and the question quoting the original report wording. If the choice can wait, create a `Spinoff` from the brief with a concrete `Decision:` line. For ready findings, start drafts now, quoting the report verbatim in Task. Group findings that change the same code. Leave noise in the report.
3. Add chores for owner work that remains, with a check when completion is unclear. Run `board file <id>` to verify commits and close resolved backlog items. Use `board file <id> --no-commits` for a completed investigation or other brief with no repository change.
4. Finish and park the ready drafts in this turn, following `my-plan`. A light finding gets a light draft at creation. If the harness supports a background run, start the next eligible worker after filing and finish the drafts alongside it. If the run blocks the turn, park drafts first. Resume any unfinished drafts at the next turn.

## Reported as not built

File with `board file <id> --not-built`. Keep the backlog items named in `closes:` open and append the failed premise to each. Add a missing `Decision:` where needed. A light brief from the owner's words always gets a talk from the report's question and no new spinoff. Carry that light brief's original Task into any resulting full brief. Otherwise, when there are no existing backlog items, add a `Spinoff` with the original Task finding and failed premise under a `Decision:` line. If the finding ceased to hold at HEAD and there is nothing to close, record that on filing and leave the board clear of duplicate work.
