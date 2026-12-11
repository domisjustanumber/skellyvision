# S9ZS — Repository setup with the agents and ADR kit: normative spec, skipped certify units, doc checks with uv

**Status:** accepted, 2026-12-11 (user, kit setup answers). Rule 2 has no absorb document in this repository: the table `[sync]` of `kit.toml` holds the skip list.

## Decision

1. [`specs/phase1-bridge.md`](../../specs/phase1-bridge.md) is the normative document of this
   repository. A change to it needs a decision entry. A Phase 1 entry whose rules the spec states is
   absorbed into the spec.
2. The repository skips the certify units of the kit: the other-systems rule and the certify tree
   rule. `skip` in the table `[sync]` of `kit.toml` lists them.
3. `pyproject.toml` holds only the Python dev group for the doc checks, so that the `uv run` commands
   of the kit stay the same in a Rust repository.
4. The repository has no module except `research/`.
5. SkellyCam uses the same decision-log rules. Cite a SkellyCam entry with the repository name and
   `ADR-<ID>`.
6. The repository can become public. PRs target `main`. Code, docs and CI go in separate PRs. The
   agent does not push without the approval of the user.

## Reason

- The spec was reviewed with the user in two rounds, and the receiver side plans against it. One
  binding text stops the spec and the entries from going apart.
- The bridge runs in no certify run, so the certify rules have nothing to check.
- The kit tools need Python 3.13 and pytest. A dev group with `uv` keeps the kit blocks unchanged.
