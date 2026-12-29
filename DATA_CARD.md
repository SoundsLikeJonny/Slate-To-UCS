# Data card — slate classifier

Status: draft, 2026-12-26. Covers the classifier this product consumes from `ttucs`, the data
behind it at the level `ttucs` publishes, and the held-out set its accuracy is quoted on. The
speech-to-text artefacts this product ships are documented separately in
[MODEL_CARD.md](MODEL_CARD.md).

## Scope

The classifier is not ours and is not reimplemented here. It lives in
[`ttucs`](https://github.com/SoundsLikeJonny/ttucs) and is reached only through `ttucs serve`.
This repository pins the release it consumes and reports what that release publishes; it does not
restate upstream numbers as its own measurements.

| item | value | source |
|---|---|---|
| engine | `ttucs` `0.3.0` | pinned in [tools/gen_golden.py](tools/gen_golden.py); `/health` example in [docs/PLAN.md](docs/PLAN.md) §5.2 |
| classifier | `bow` `0.2.0`, the `ttucs-model-bow` package | [resources/ttucs/README.md](resources/ttucs/README.md); [docs/PLAN.md](docs/PLAN.md) §5.2 |
| taxonomy | UCS `8.2.1`, 753 CatIDs of which 738 are used | [AGENTS.md](AGENTS.md) §3 |
| runtime | Python, PyTorch, inside the PyInstaller sidecar | [docs/PLAN.md](docs/PLAN.md) §3 |

`bow` is a bag-of-words model over the parsed description. It is PyTorch and stays Python; a Rust
port is not in v1 ([docs/PLAN.md](docs/PLAN.md) §3).

## What the classifier sees

Only the parsed description is classified. Slate fields such as location, gear and take are shown
in the UI and returned by the engine, but they never enter the classifier
([AGENTS.md](AGENTS.md) §2 rule 5). Audio never reaches the engine at all: `ttucs` is text in,
metadata out.

The output is a CatID, a confidence, a `decision` of `confident`, `category_fallback` or
`unknown`, ranked alternatives, a UCS filename and keywords. The three decision states are driven
by `unknown_threshold` and `category_threshold`, and the UI shows all three distinctly rather than
treating an unsure prediction as an error.

## Training data provenance

The training corpus is not in this repository and this card does not restate its composition.
`ttucs` is the source of record for what the weights were trained on, and its own data card or
release notes are the place to read it.

What can be stated from this repository:

- No third-party sound-library metadata is used anywhere in this project, including fixtures and
  evaluation ([AGENTS.md](AGENTS.md) §2 rule 2). Fixtures are synthetic or owner-recorded audio.
- Two description sets are published by `ttucs` and mirrored here as conformance sources:
  `dev_descriptions.jsonl` (332 rows) for tuning, and `realistic_slates.jsonl` (80 rows) as the
  held-out test set ([AGENTS.md](AGENTS.md) §2 rule 6).
- Nothing in this repository tunes a threshold, a default, a UI string or a demo number against
  the held-out set.

## Held-out evaluation set

`realistic_slates.jsonl` is the honest held-out set: 80 realistic slate descriptions, written the
way a recordist speaks rather than the way a test generator writes. It is the only set the
published accuracy is quoted on.

The same 80 rows, plus the 332 dev rows, form the 412-row golden corpus in
[fixtures/golden/predictions.jsonl](fixtures/golden/predictions.jsonl), generated from the pinned
`ttucs` `0.3.0` by [tools/gen_golden.py](tools/gen_golden.py). That corpus is an equality fixture
for the Rust port of the taxonomy and filename builder. It is not accuracy evidence and no number
in this card is derived from it.

## Published accuracy

| metric | value | n |
|---|---|---|
| top-1 CatID accuracy | 0.713 | 80 held-out realistic slates |
| top-5 CatID accuracy | 0.925 | 80 held-out realistic slates |

These are `ttucs`'s published figures, cited in [AGENTS.md](AGENTS.md) §1 and
[docs/PLAN.md](docs/PLAN.md) §1.2. They are quoted, not re-measured here. The practical reading is
that roughly one slate in four gets the wrong CatID at rank 1, which is why the review UI is
worst-first, why top-5 is always visible and why one-key override exists.

No word error rate, no per-category breakdown and no calibration-set size is published for this
release, so none is stated here.

## Licences

| component | licence | source |
|---|---|---|
| this repository | MIT, Copyright (c) 2026 Jon Evans | [LICENSE](LICENSE) |
| `ttucs` code | MIT | [AGENTS.md](AGENTS.md) §1 |
| `ttucs-model-bow` weights | MIT | [AGENTS.md](AGENTS.md) §1 |
| UCS taxonomy | public list, UCS `8.2.1` | [AGENTS.md](AGENTS.md) §1, §3 |

Everything published is redistributable: MIT code, MIT weights, the public UCS list, and the
REAPER SDK fetched at build time and never committed. The `ttucs` licence text is not vendored
here; read it in the `ttucs` repository at the pinned release.

## What is not published

Stated plainly rather than estimated:

- the size and composition of the training corpus;
- how the training descriptions were collected, annotated or deduplicated;
- per-category precision and recall;
- the size of the calibration set behind `unknown_threshold` and `category_threshold`;
- any accuracy figure on audio, as opposed to on description text.

## References

- Upstream engine and its published figures: [ttucs](https://github.com/SoundsLikeJonny/ttucs)
- Pinned release: [tools/gen_golden.py](tools/gen_golden.py)
- Conformance corpus: [fixtures/golden/predictions.jsonl](fixtures/golden/predictions.jsonl)
- Evaluation hygiene: [AGENTS.md](AGENTS.md) §2 rule 6
- Speech-to-text artefacts: [MODEL_CARD.md](MODEL_CARD.md)
