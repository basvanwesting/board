# Antigravity (`agy`) Consolidation Notes

Draft rewrites of global `AGENTS.md`, `my-plan.SKILL.md`, and `my-run.SKILL.md`, optimized for clarity, scannability, zero lost invariants, and staying under harness/tool truncation ceilings.

## Size Comparison (bytes)

| File | Original | Draft (`sandbox/agy/`) | Reduction | Why it matters |
|---|---:|---:|---:|---|
| Global `AGENTS.md` | 27,804 B | 17,881 B | -36% | Antigravity truncates `<user_rules>` at ~23,740 B (dropping the last 3 rules!). Leaves ~5.8 KB headroom for macOS and future `/my-learn` rules. |
| `my-plan.SKILL.md` | 54,070 B | 22,129 B | -59% | Slash-command injection truncates at ~25 KB; `read_file` caps at 46 KB. Loads in one piece with zero truncation. |
| `my-run.SKILL.md` | 15,034 B | 8,329 B | -45% | Cleaner scan path for the 4-step runner loop. |

## Key Design Decisions

### 1. Global `AGENTS.md`
- **Kept single-source symlink architecture & chezmoi mapping:** `CLAUDE.md`, `codex`, and `gemini` all symlink to `~/.agents/AGENTS.md`. Tightened `Claude Code Harness` to 2 lines instead of breaking the symlink with a second template. When consolidating into `~/.local/share/chezmoi/`, map base prose back into `dot_agents/AGENTS.md.tmpl` (preserving `{{ if eq .role "server" }}`, `{{ if eq .chezmoi.os "darwin" }}`, and the `.agent-rules/*.md` loop) and map trimmed rules back into `.agent-rules/*.md`.
- **Commit loop clarity (from Codex review `t29`):** placed branch check beside `Commit when green` and expressed commit authorization as an explicit 1–4 precedence list.
- **Public-repo hygiene (from `t29`):** neutralized real account/project/host identifiers in `sandbox/agy/AGENTS.md` (restore real account/names only inside `~/.local/share/chezmoi/`, never commit `sandbox/` to `board`).
- **Deduplicated against `/my-learn`:** `my-learn/SKILL.md` already owns the rule frontmatter schema, `.agent-rules/` vs `.agent-rules-probation/`, and probation/restore/retire lifecycle. Removed those repeats from `Commit Loop` and `Knowledge Lives in the Codebase`.
- **Preserved all 8 rules + every principle, tell, and example failure** (bringing back the 3 rules Antigravity was silently truncating).
- **Recommended enforcement:** add a byte-ceiling check to `fleet-check` after measuring rendered `~/.agents/AGENTS.md` across both server and macOS roles so a future `/my-learn` addition cannot silently push rules past the cap again.

### 2. `my-plan.SKILL.md`
- **Eliminated 3x duplication of Prompt / Finding / Source / Task:** consolidated into one canonical section with a 4-row `from:` provenance table, referenced by Talks, Fresh read, and Brief template.
- **Eliminated manual template splicing:** the light brief's `Worker protocol` is now self-contained rather than instructing the planner to copy lines X–Y from the full template and patch the `Done` bullet. *(Longer-term: consider scaffolding the boilerplate `Worker protocol` in `board new brief`, which would cut another ~4 KB from `my-plan`.)*
- **Broke up wall-of-text paragraphs:** split `Read-only`, `Talks`, `Backlog`, `Fresh read`, and `Loop` into short scannable bullets.
- **Moved `my-run`-only cleanup detail out of `Read-only`:** amendment-stop `bin/dev` cleanup now sits in `my-run` where amendment stops actually happen.
- **Trimmed historical narratives & one-off migrations:** removed the pre-2026-12-01 `Discussing` migration recipe, multi-sentence benchmark narratives, and ended trivial-skip history (those belong in `SPEC.md`, not the active prompt).
- **Kept literal start-of-turn check (from `t29`):** `board ls talks --status asked` remains required at the start of every turn until the owner explicitly approves relaxing meta-only turns (`t24`).
- **Incorporated Codex `t29` behavior fixes:** dedicated provenance row carrying an owner-authored not-built light brief's original `Task` verbatim, explicit either/or wording on rejected parked briefs (`closes:` vs no `closes:`), and restored `touching neither Design nor Out of scope` in the light template's pre-existing fix rule.
- **Preserved all `src/main.rs` (`mod docs`) test contracts:** exact headings (`## Fresh read`), two `markdown` templates both containing `board review <id>` and `Wait for your own subagents before you report`, `board add talk "<text>" --from <id>`, zero `ONLY_RUN` or harness command leaks.

### 3. `my-run.SKILL.md`
- Restructured the 4-step `Loop` (`Start`, `File`, `Blocked`, `Run end`) into nested scannable bullets instead of 1,500–2,500-char single paragraphs.
- Incorporated Codex `t29` fixes: explicit owner-approval guard when a blocked dependent light brief uncovers a design (never via one-defensible-answer), and light-brief `Task` carryover note on not-built filing.
- Preserved all `src/main.rs` test contracts (`ONLY_RUN` strings, `Start it: \`board run\``, `board run --continue`, both `board run --restart <id>` recovery branch prefixes, `board add talk "<text>" --from <id>`, zero harness commands).

## Pre-ship Verification Checklist (from `t29`)

Before claiming consolidation done:
1. Run a live `agy` session with the installed global `AGENTS.md` and `/my-plan` + `/my-run` and verify the final rule (`Validate at the Boundary, Trust Inside`) and final template line arrive untruncated.
2. Measure rendered `~/.agents/AGENTS.md` across both server (`role == "server"`) and workstation (`os == "darwin"`) roles before picking the `fleet-check` byte ceiling.
3. Run `cargo test` (specifically `mod docs` in `src/main.rs`) against the updated `skill/my-plan.SKILL.md` and `skill/my-run.SKILL.md`.
