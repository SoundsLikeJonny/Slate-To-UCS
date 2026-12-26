---
type: changed
---

`cargo xtask changelog --release X.Y.Z` now assembles the `changelog.d` fragments with the
`[Unreleased]` entries under the new dated heading, in the AGENTS.md §8 group order with empty
groups omitted and `breaking` fragments rendered under **Changed** with a **Breaking:** prefix,
then deletes the consumed fragments and refreshes the compare links. `cargo xtask changelog
--gate` fails a change that touches `crates/`, `apps/`, `packages/contract/` or `tools/` without
adding a fragment, unless the pull request carries the `skip-changelog` label, and CI runs it on
every pull request.
