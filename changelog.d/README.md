# Changelog fragments

One file per pull request, consumed at release by `cargo xtask changelog --release X.Y.Z`.

## Format

Name the file `<pr>-<slug>.md`, for example `42-rf64-ds64.md`. Start it with front matter:

```markdown
---
type: added
---

`slate-audio` now reads RF64 files with a `ds64` chunk, so field recordings above 4 GB open
instead of failing with `UnsupportedFormat`.
```

`type` is one of `added`, `changed`, `deprecated`, `removed`, `fixed`, `security`, `breaking`.
A `breaking` fragment is rendered under **Changed** with a **Breaking:** prefix.

## When a fragment is required

Any pull request touching `crates/`, `apps/`, `packages/contract/` or `tools/`. A pull request
carrying the `skip-changelog` label is exempt, and the reviewer decides whether that is honest.

## How the gate runs

CI runs `cargo xtask changelog --gate --changed-files <list> --labels <json>` on every pull
request. The list holds the pull request's changed files, one per line, and the labels are a JSON
array of names. To run it locally, write both files and pass the same flags; it reads nothing else
and touches no network.

## At release

`cargo xtask changelog --release X.Y.Z` merges the fragments with the `[Unreleased]` entries under
the new dated heading, in the group order `AGENTS.md` §8 fixes, deletes the consumed fragments and
refreshes the compare links. `README.md` is never consumed.
