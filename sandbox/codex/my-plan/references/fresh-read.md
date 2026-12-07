# Fresh read of a full brief

Give the draft to a deep agent of another supplier before queueing or parking. Use `board agent --tier deep --not-supplier <supplier>` in the project, with your supplier from `board agents`. If no agent answers, use a fresh subagent in your harness. An answer from your own supplier is a fallback too. Tell the owner who answered, why it fell back and, where applicable, the stderr lines that explain failures or skips.

Pass on stdin only the draft, its source and the review instructions below. The source is wider than Task. For a direct design conversation, pass the owner's words plus each relevant question and answer with author labels. For a finding, pass the finding and any owner response. For a talk with `from:`, pass the talk and each original record needed to trace its Task, as detailed in [board operations](board.md). Skip approval to write the brief, side remarks and planner reasoning.

Ask the reader to inspect committed code, use `git show HEAD:<path>` if the checkout is dirty, and avoid edits, tests, builds, migrations and dev-server startup. Ask for concrete findings only:

1. A Design addition that lacks a planner-choice label, or a contradiction with the source.
2. A Premise that fails at HEAD.
3. A Verification that would pass with incorrect behavior.
4. Text under Task other than original need, finding and attribution, or a source requirement missing from Task.
5. In a no-design-talk parked brief, a choice that belongs to the owner because the outcomes differ for them.

Fix or rebut findings before queueing. Ask the owner if the Design contradicts their words. A parked finding that needs their decision leaves the brief and becomes a `Spinoff`. Remove the draft file if nothing remains. No fresh read is needed for a light brief or an amendment recording an approved or otherwise authorized decision.
