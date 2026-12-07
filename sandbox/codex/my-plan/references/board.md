# Board operations

## Talks and provenance

- Open a design talk with `board add talk "<title>"`, taking the owner's words on stdin. When the owner asks for a backlog item directly, add the item where requested. When a change is approved and briefed in one turn, its brief is the pointer.
- Open a question from a report or backlog item with `board add talk "<title>" --from <id>`. Put your question on stdin and quote the wording it asks about. It starts asked. Subsequent talk entries are the planner's questions or the owner's verbatim answers. Use `board retitle` to follow a change of topic name.
- Set aside a design only on the owner's word. Add a backlog item outside `Spinoff` with `--from <talk id>`. File the talk with the new ID. To drop a design, file its talk with the reason. To keep a built deviation, file the talk with the disposition.
- Once a talk's approved brief or briefs are written, `board file <id> "<text>"` with their IDs. The talk stays as provenance. Only backlog IDs go in a brief's `closes:`.

| Source | Task text | Record for the fresh reader |
| --- | --- | --- |
| Direct request or owner-authored talk | Verbatim owner entries stating the need | Relevant conversation or whole talk |
| Report or block | Verbatim report finding, deviation, or Questions entry | Original brief and the relevant conversation if any |
| Talk from a brief or `Spinoff` | Verbatim worker wording from the originating brief | Whole talk and original brief, with intervening filed talks if any |
| Talk after an owner-authored light brief was reported not built | Carry the light brief's existing Task into the full brief. Add verbatim new owner requirements if the talk supplies them | Whole talk and original light brief including its report |
| Backlog item set aside from a talk | Verbatim need from the filed owner's talk, tracing through its source if needed | Open talk and each filed talk or report along the chain |
| Owner item without source | Ask for the sentence stating the need and quote it | The talk recording that sentence |

Attribute each quote by owner and date or by report and ID. Include the talk ID where relevant. An owner answer that supplies a new need is quoted under an attribution that gives its question. A choice among options belongs in Design, credited and dated. A question paraphrasing a finding has no authority to replace the original.

## Items, waits and maintenance

Use `board ls briefs --status parked` to see briefs awaiting release and `board ls briefs --status unpushed` to see filed work whose project commits still need the owner's push.

- Keep the owner's backlog and report findings distinct. Use `Spinoff` for a real choice whose outcomes differ for the owner, with a `Decision: <choice>` line. Park a concrete failure or cost when its response is ready or has one defensible answer. Mark any planner choice in Design. An unknown cause with concrete impact is ready for an investigation, with a fix if small. Uncertainty alone supplies no owner decision. Leave findings with no concrete failure or cost, or duplicating existing board work, in the report. Leave existing groups with names starting with `Spinoff` as the owner arranged them.
- Sort the `Default` inbox at a pause. Favor a few balanced groups named by what the owner needs to act on. Batch regrouping with `board group <id> … --to "<name>"`. Leave `Spinoff` and its variants as specified above. For an old `Discussing` group, replay entries in order into a talk with original author/date lines and drop the item once replayed.
- Use `board retitle` and `board amend` to preserve IDs. Items with bodies take Markdown on stdin. A chore's short check says how to know it is done, or points to a longer check in the body. On “show me the board,” run chore checks and mark completed chores with `board done <id>`. With `my-run`, file reports first.
- Use `board queue <id> --after <target>` for enforceable dependencies and `--first` for owner-directed priority. Item-to-item waits using `board after` are informational. Use titles or groups for event-based waits.
- For a large sweep of existing items, `board sync`, use `board retitle`, `board amend --replace`, `board after` or `board group` with `--local` as applicable, then `board sync`. ID allocation, runs, sync itself and brief commands require ordinary commands. A handful of edits can use normal writes.
- Clean up existing `Spinoff` findings only on the owner's word. Park ready work with `board park <id> --closes <backlog IDs>`, drop and name noise, and supply a missing `Decision:` on items that remain. Group findings that change the same code. A parked brief describes premises even when queued work touches the same area.
- A rejected parked brief without backlog items in `closes:` returns as a `Spinoff` with a decision and the brief as source. Remove its parked file. If the brief already closes backlog items, leave those items in place and append the rejection instead. Board handles sync and Git operations for the Markdown workflow.

## Shared development server and dotfiles

The planner can start the dev server to inspect the design. Keep a planner-started server running while a brief is started, and stop it when no active brief needs it. A worker stops the server it started on normal exit. If a runner stops a worker for an amendment, check the port and clean up its orphan after no brief is started. Respect a server started by the owner.

The owner may explicitly assign dotfiles work to the planner. Edit the chezmoi source, apply it, and follow the dotfiles verification, review and commit rules. The owner pushes unless an existing explicit exception applies.
