# Size limits of a decision log

This file is part of the skill [`change-decision-log`](SKILL.md). Read it when
`tools/check_decision_log.py` warns about a limit, and before a PR raises a limit.
`tools/check_decision_log.py` gives each limit. Its docstring states them.

- Put long evidence in a tracked file in `evidence/` of the log folder, and link to it.
- A PR that raises a limit of `tools/check_decision_log.py`, in the tool or in `[check_decision_log]`
  of `kit.toml`, must add an entry.
- When the read path or an index is at 90% of its limit or more, first absorb each accepted entry
  whose rules the absorb documents state. Then write each rule that no absorb document states in the
  absorb document where it belongs, and absorb its entry.
- The size limit of an `open-work.md`, `OPEN_WORK_LIMIT`, is a hard limit. It stays as it is. Keep
  the wording of each item: only a major consolidation of entries rewords items to make them
  shorter. When an `open-work.md` reaches its limit again and again, add rules that absorb items or
  move items out.

## Move items out of `open-work.md`

When an `open-work.md` is at 90% of its limit or more, move items out by kind.

1. Work of a later phase moves to the list of work not built in the normative document that owns
   it. The item becomes a one-line pointer to that list.
2. A fact that is not verified on another system moves to the list of facts not verified in the
   normative document that owns it.
3. Work that another repository owns becomes a request to that owner. Delete the item when the
   owner has the request.
4. A low review finding moves to the list of weak points in the normative document that owns the
   code.
5. A question for the user stays until the user answers it.

The normative documents of this repository are these: [`specs/phase1-bridge.md`](../../../specs/phase1-bridge.md) and [`specs/phase2-csi.md`](../../../specs/phase2-csi.md). Each of them holds its own
lists. When a normative document has no such list, add it.
