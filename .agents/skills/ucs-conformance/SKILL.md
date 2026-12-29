---
name: ucs-conformance
description: Regenerate and interpret fixtures/golden/predictions.jsonl, and diagnose a conformance failure between the Rust port and the pinned ttucs. Use when a conformance test fails, when ttucs is bumped, or when a filename, CatID, keyword or decision changes.
---

# UCS conformance

`fixtures/golden/predictions.jsonl` is the only place agreement between this repo and the
pinned `ttucs` is established. `crates/slate-ucs` must match it on `cat_id`, `filename`,
`keywords` and `decision`.

## What the corpus is

412 rows: 332 from `examples/dev_descriptions.jsonl` and 80 from
`examples/realistic_slates.jsonl`. Each row carries both the raw description and the
`parsed_description` the reference pipeline extracted, because the slate parser is not
ported yet.

The realistic rows are the **held-out evaluation set**. They appear here only as an
equality fixture. Nothing in this repo tunes a threshold, a default or a UI string
against them.

## Regenerate

The corpus is an oracle for a *released* reference, not for whatever checkout happens to
be importable. An editable `ttucs` tracks `main` and is normally ahead of the tag, so the
script refuses it unless `--allow-editable` is passed for a local experiment.

```bash
python -m venv .venv-golden
.venv-golden/bin/pip install "ttucs==0.3.0"
.venv-golden/bin/python tools/gen_golden.py
```

Check without writing, which is what CI does:

```bash
cargo xtask gen-golden --check
```

`just gen-golden` runs `cargo xtask gen-golden`. `just sync-taxonomy` refreshes the
taxonomy from the same pinned release.

## Diagnosing a failure

1. Read the diff, not just the count. `--check` regenerates into a temporary file and
   compares, so the mismatch names the row.
2. Decide which side moved. If `ttucs` was bumped, the corpus is stale and regeneration is
   correct. If `ttucs` did not move, the Rust port regressed and the port is wrong.
3. Check the four compared fields separately. A `filename` difference with an equal
   `cat_id` is the filename builder; an equal `filename` with a different `decision` is the
   threshold logic in `unknown_threshold` and `category_threshold`.
4. Confirm the row count is still 412 and the split is still 332/80.

## Rules

- Never loosen a conformance assertion to make a failure go away. The assertion is the
  contract.
- Never regenerate the corpus to match a local editable `ttucs`. That records a moving
  target as the oracle.
- Never tune anything against the realistic rows. Tune on `examples/dev_descriptions.jsonl`.
- A regenerated corpus is a user-visible change: it needs a `changelog.d/` fragment.
