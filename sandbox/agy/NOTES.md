# Antigravity (`agy`) Consolidation Notes

Draft rewrites of global `AGENTS.md`, `my-plan.SKILL.md`, and `my-run.SKILL.md`, optimized for clarity, scannability, zero lost invariants, and staying under harness/tool truncation ceilings.

## Size Comparison (bytes)

| File | Original | Draft (`sandbox/agy/`) | Reduction | Why it matters |
|---|---:|---:|---:|---|
| Global `AGENTS.md` | 27,804 B | 17,397 B | -37% | Antigravity truncates `<user_rules>` at ~23,740 B (dropping the last 3 rules!). Leaves ~6.3 KB headroom for macOS and future `/my-learn` rules. |
| `my-plan.SKILL.md` | 54,070 B | 21,808 B | -60% | Slash-command injection truncates at ~25 KB; `read_file` caps at 46 KB. Loads in one piece with zero truncation. |
| `my-run.SKILL.md` | 15,034 B | 7,981 B | -47% | Cleaner scan path for the 4-step runner loop. |

## Key Design Decisions

### 1. Global `AGENTS.md`
- **Kept single-source symlink architecture:** `CLAUDE.md`, `codex`, and `gemini` all symlink to `~/.agents/AGENTS.md`. Tightened `Claude Code Harness` to 2 lines instead of breaking the symlink with a second template.
- **Deduplicated against `/my-learn`:** `my-learn/SKILL.md` already owns the rule frontmatter schema, `.agent-rules/` vs `.agent-rules-probation/`, and probation/restore/retire lifecycle. Removed those repeats from `Commit Loop` and `Knowledge Lives in the Codebase`.
- **Preserved all 8 rules + every principle, tell, and example failure** (bringing back the 3 rules Antigravity was silently truncating).
- **Recommended enforcement:** add `wc -c ~/.agents/AGENTS.md <= 23000` to `fleet-check` so a future `/my-learn` addition cannot silently push rules past the cap again.

### 2. `my-plan.SKILL.md`
- **Eliminated 3x duplication of Prompt / Finding / Source / Task:** consolidated into one canonical section with a 4-row `from:` provenance table, referenced by Talks, Fresh read, and Brief template.
- **Eliminated manual template splicing:** the light brief's `Worker protocol` is now self-contained rather than instructing the planner to copy lines X–Y from the full template and patch the `Done` bullet. *(Longer-term: consider scaffolding the boilerplate `Worker protocol` in `board new brief`, which would cut another ~4 KB from `my-plan`.)*
- **Broke up wall-of-text paragraphs:** split `Read-only`, `Talks`, `Backlog`, `Fresh read`, and `Loop` into short scannable bullets.
- **Moved `my-run`-only cleanup detail out of `Read-only`:** amendment-stop `bin/dev` cleanup now sits in `my-run` where amendment stops actually happen.
- **Trimmed historical narratives & one-off migrations:** removed the pre-2026-12-01 `Discussing` migration recipe, multi-sentence benchmark narratives, and ended trivial-skip history (those belong in `SPEC.md`, not the active prompt).
- **Clarified start-of-turn check:** scoped `board ls talks --status asked` to turns where the user could be answering an open talk (or after pauses/topic shifts), rather than redundant calls on meta-questions seconds apart.
- **Preserved all `src/main.rs` (`mod docs`) test contracts:** exact headings (`## Fresh read`), two `markdown` templates both containing `board review <id>` and `Wait for your own subagents before you report`, `board add talk "<text>" --from <id>`, zero `ONLY_RUN` or harness command leaks.

### 3. `my-run.SKILL.md`
- Restructured the 4-step `Loop` (`Start`, `File`, `Blocked`, `Run end`) into nested scannable bullets instead of 1,500–2,500-char single paragraphs.
- Preserved all `src/main.rs` test contracts (`ONLY_RUN` strings, `Start it: \`board run\``, `board run --continue`, both `board run --restart <id>` recovery branch prefixes, `board add talk "<text>" --from <id>`, zero harness commands).
