---
type: added
---

`cargo xtask plan-check` validates `docs/TASKS.md`: 100 unique sequential task IDs, every
dependency present and earlier, every role backed by a file in `.agents/agents/`, and every row
carrying an acceptance cell and a `[ ]` or `[x]` checkbox. It runs in `just check` and in the CI
docs job.
