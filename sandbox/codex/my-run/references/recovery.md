# Worker blocks, amendments and stalls

## Blocked

Read Questions with `board show <id>`. Answer when the approved design covers it or there is one defensible answer. Prefix your amendment with `planner's answer, <date>:` and disclose it on filing. Ask the owner when a choice affects what ships, a premise fails, the approved design turns out wrong, or the cause cannot be established. For “board run: could not start,” address the startup cause before amending. If the same startup failure recurs after recovery or needs the owner, keep it blocked and report once.

A light brief may block because another brief waits on it. If the light brief turned out to need a design, present that design with the block and get the owner's approval before adding it. The one-defensible-answer path does not authorize an unapproved design.

Record the answer with `board amend <id>`, which moves the brief back to started. Use `###` or deeper headings in amendments, since Board rejects `## ` headings outside code fences. Read the header again. With a recorded run that started, use `board run --continue <id> "The answer is in brief <id> under Amendments: continue it by its Worker protocol."` For a startup failure or a missing run ID, use `board run --restart <id>`.

## Owner amendment during a run

Amend the started brief first. Then stop its owning `board run` and continue that same run with `board run --continue <id> "Brief <id> has a new amendment: read it and continue by its Worker protocol."` The usual exit handler does not also process this intentional stop. If the brief reported first, use a new brief or backlog item. Check the dev port after stopping the worker and clean up any worker-started orphan when no brief is started. Keep an owner's server running.

## Run ended with the brief still started

1. Read the header. If it has `run:`, try `board run --continue <id> "Brief <id> is still started: continue it by its Worker protocol, or block with your question."` once.
2. If it remains started, or lacked a run ID, use `board run --restart <id>` once after the earlier process ends. Restart prefers another supplier, then another agent of the same supplier, then the prior agent, at the same tier or above.
3. If it still remains started, tell the owner once and stop recovery. The restart's exit does not reset the retry count.
