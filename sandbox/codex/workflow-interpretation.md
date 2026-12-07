# Codex workflow interpretation for consolidation

This is a handoff for a later agent. Read it alongside the source instructions before proposing edits. The installed copies of both skills matched the Board repo copies byte for byte when checked. The global `~/.codex/AGENTS.md` points to `~/.agents/AGENTS.md`. The maintained setup belongs in the chezmoi source.

The replacement drafts are [AGENTS.md](AGENTS.md), [my-plan](my-plan/SKILL.md) and [my-run](my-run/SKILL.md). The global draft is a complete readable document. When consolidating into chezmoi, map its base text and rendered rule sections back to `dot_agents/AGENTS.md.tmpl` and the individual `.agent-rules/` sources. Preserve all machine branches and the rule rendering loop. The skills now use relative assets and references. When consolidating, update packaging and any Board checks tied to the old single-file skill layout so those files travel with the entrypoints.

Agy's review is in `t28`. The draft's relative files work within this checkout. Installed skill-path discovery and complete loading have yet to be verified across Claude Code, Codex and Antigravity. Use the compact single-file layout as a compatibility fallback if an invoked skill cannot reliably locate its assets. Validate end-to-end installation and run the existing skill checks against the chosen layout before adopting it.

## What the three layers own

| Layer | Responsibility |
| --- | --- |
| Global `AGENTS.md` | Engineering judgment, verification and commit loop, authority boundaries, secrets and machine conventions |
| `my-plan` | Work out the design with the owner, keep decisions on the board, and queue a brief with enough context for an independent worker |
| `my-run` | In one session per project, dispatch workers, recover runs, resolve blocks and file outcomes |
| Board CLI and harness adapter | State transitions, claims, waits, agent selection and each harness's actual launch arguments |

A standalone planner writes project board records through `board`. It can read committed code and use the explicit development-server exception. It avoids checkout edits, builds, tests and writes to shared dev data. The runner is the planner session that also loaded `my-run`. The worker gets one brief in a fresh context and owns implementation, checks, review, commit and report. The owner decides product trade-offs and pushes project code. Board's own board-data sync is an explicit exception to the push rule.

## A brief from conversation to commit

1. Record open design work as a talk. Put questions and options on the board before asking. Preserve the owner's answers verbatim. Keep IDs in the conversation so work can resume after the topic changes.
2. Keep the approved design separate from the need. A full brief's Task quotes the owner's words that state the need or the recorded worker finding, with attribution. A bare answer choosing an option goes in Design. Follow `from:` to the original record and give the fresh reader the source chain needed to check the quote. Mark planner choices explicitly. Run the independent fresh read before queueing.
3. Use a light brief when the owner's sentence is the design. Paste it verbatim, add only context already known, and leave impact analysis, verification and implementation choices to the worker. Its default tier is fast. It skips the brief's fresh read and still gets the worker's fresh-eyes review. Ready report findings can become parked briefs. Owner decisions go to a talk or a `Spinoff` with a concrete decision, and noise stays in the report.
4. The runner checks the board, starts one eligible worker, and uses the board result to continue, recover, or file it. File reports and route findings and chores once. A brief reported as not built keeps its backlog items open. A user-authored light brief that was not built comes back as a talk. Use the bounded continuation and restart sequence for a stall. A second session leaves active work with the runner that owns it.
5. The worker checks the tree and premises, implements, runs the project checks, and gives a fresh reviewer the Task and a pointer to the diff. The reviewer checks the commit message after the findings. Green commits carry the brief ID. The worker reports checks, deviations, leftovers and unperformed work. A parked premise failure or an underspecified light brief usually reports not built. A dirty tree, or a dependent brief that would be released onto missing work, can still require a block.

## Security intent and Codex

The global policy calls for autonomy in routine repo work and enforceable boundaries for actions whose effects are hard to undo. The owner retains project pushes, production access is mediated, and secrets are consumed through the designated service-account tooling. A brief can authorize the worker to commit sensitive changes under the worker exception. That approval does not grant extra tool access or authorize external actions. For ordinary sessions, the migration and stored-data exception takes precedence over the sensitive-commit question as written. Make both exceptions explicit near the commit instruction, along with checking the current branch before committing.

| Codex process | What is configured or proposed |
| --- | --- |
| Interactive planner | Separate launch decision. This session could read board-data but needed approval for writes through the sandbox boundary. Talk `t26` holds the options. |
| Worker via `board run` | `src/harness.rs` already passes `codex exec --approve-for-me` on start and resume and enables network access in workspace-write. A proposed rollout to workers would duplicate what the adapter already does. |
| One-off via `board agent` or `board review` | The Codex adapter runs an ephemeral, read-only `codex exec` without `--approve-for-me`. Fresh reads and diff reviews need code access and a response. |

These are source observations. This session did not run a worker or test an automatic approval. The planner's launch flag does not configure the child processes Board starts. Codex Auto-review handles eligible approval requests while ordinary permitted actions proceed directly. Claude Code Auto classifies most actions, so the modes serve a similar purpose with different review scope.

Codex's published reviewer policy treats `AGENTS.md` as evidence of authorization. The specific Board sync exception helps more than a general preference for fewer prompts. An escalation should name the board item, the intended write and the expected sync. Auto-review still evaluates the proposed action. A narrow local `.rules` allowlist can authorize selected Board command prefixes outside the sandbox without prompts, if the launcher honors that rule layer. The user-level rules directory affects other local sessions too. Adding all of board-data as a writable directory grants broader file access and leaves network permissions to configure separately. Keep the alternatives in `t26` and harness-specific invocation details in the adapter or launcher.

## Consolidation priorities

- **Keep the entry rules short and visible.** Put actor, permitted writes, start-of-turn check and the next legal transition at the top of each skill. The planner checks asked talks. The runner also checks reports and the queue. Clarify whether the planner check applies to meta-only turns. This session ran it on those turns.
- **Define provenance once.** Use a short lookup table for direct owner words, report findings, spinoffs and backlog items originating in a filed talk. Specify what goes into Task and what goes to the fresh reader in the same place. Keep the worker's reviewer blind to Design.
- **Make templates complete.** Give the light and full brief templates a clear shared protocol or complete ready-to-use forms. Today's light template requires copying a range of bullets and changing the Done line. Any implementation that scaffolds the templates should preserve the ownership of brief policy and the review input boundary.
- **Keep operational branches with their actor.** Put interrupted-run and filing recovery in `my-run`. Keep the planner's development-server exception in `my-plan`. Make clear which session owns a process and when a development server must stay up for an active worker.
- **Preserve guarantees while trimming prose.** Keep branch and commit precedence, fresh review isolation, the secrets and push boundaries, and the distinctions among blocked, not built and filed. Move benchmark history and obsolete migrations out of the default reading path where they still have value. Verify exact CLI commands against `board --help` and the repo checks. Keep the skills harness-agnostic.
- **Measure the actual load.** The installed global file was 27,804 bytes, `my-plan` 54,070 bytes and `my-run` 15,034 bytes. The three total 96,908 bytes before project instructions. This Codex invocation of `my-plan` reached the closing fence. Talk `t24` records truncation in another invocation, so one successful load establishes no portable cutoff. See `t27` for the separate global-file truncation discussion.

References for permission behavior are the [Codex Auto-review guide](https://learn.chatgpt.com/docs/sandboxing/auto-review), [reviewer policy](https://github.com/openai/codex/blob/main/codex-rs/prompts/templates/guardian/policy_template.md), and [command rules guide](https://learn.chatgpt.com/docs/agent-configuration/rules).
