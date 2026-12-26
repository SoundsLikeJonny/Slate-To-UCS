## Task

Task ID: `T0xx`

A pull request that still reads `T0xx`, or that names no task at all, is incomplete. Every change
maps to a row in [docs/TASKS.md](../docs/TASKS.md), and that row's `Deps` must already be `[x]`.

- [ ] The task ID above is a real row in `docs/TASKS.md`.
- [ ] Every task in that row's `Deps` is checked `[x]`.
- [ ] One task, one branch, one pull request.

## What changed

Describe the change, and say which files carry it.

## Evidence

Paste the acceptance command from the task row and its exact output. A summary is not evidence, and
"tests pass" is not evidence for a user-facing path.

```
$ <acceptance command>
<paste the exact output here>
```

- [ ] The command above is the acceptance command from the task row.
- [ ] The output above is pasted verbatim, not summarised.
- [ ] Anything I did not run is listed under Unchecked items.

## Unchecked items

List every part of the acceptance that was not run, and why. Write `None` only when everything ran.

- <what was not run> — <why, and what would be needed to run it>

## Changelog impact

- [ ] This pull request adds `changelog.d/<pr>-<slug>.md` with a `type` in its front matter.
- [ ] This pull request carries the `skip-changelog` label, and the reviewer agrees it is exempt.

Format and the exemption rule: [changelog.d/README.md](../changelog.d/README.md).

## Contract impact

- [ ] No change to the wire contract.
- [ ] `packages/contract/openapi.yaml` changed, and `info.version` was bumped with it.
- [ ] `schema_version` changed. This is **Breaking:**, it bumps the product major, and the
      changelog fragment says so.

## AGENTS.md §2 checklist

- [ ] Branch is `feat/…`, `fix/…`, `docs/…` or `chore/…`; nothing was pushed to `main` and no
      history was force-pushed.
- [ ] Files were staged explicitly; no `git add -A` and no `git add .`.
- [ ] No `models/`, `target/`, `node_modules/`, `dist/`, `build/`, weights, REAPER SDK or
      `.abacus.donotdelete` in the diff.
- [ ] No third-party sound-library metadata anywhere in the diff, the commits or this description.
- [ ] No secrets, tokens, signing keys or personal details in the diff, the logs or this
      description.
- [ ] `TTUCS_OFFLINE=1` still means zero network access from the engine and the sidecar.
- [ ] Only the parsed description reaches the classifier.
- [ ] No threshold, default or demo number was tuned on the held-out realistic set.
- [ ] New behaviour ships with the test that would have caught the bug.
- [ ] Comments explain why, never what; no commented-out code, banner art or attribution.
- [ ] `just check` and `just test` pass locally, or the failure is listed under Unchecked items.
