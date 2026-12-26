---
type: fixed
---

Fix the three failures the first CI run reported on the plan branch.

- `slate-audio` scanned directories in `read_dir` order through a LIFO stack, so which of two
  paths was reported as the symlink loop depended on the filesystem. The walk now sorts each
  directory's entries by name and visits them through a FIFO queue, so a scan is deterministic on
  every platform. `following_a_link_to_a_visited_directory_does_not_duplicate_files` failed on
  Linux CI and passed locally for exactly this reason.
- `slate-cli` did not compile its tests on Windows: `missing_whisper` was gated `#[cfg(unix)]`
  while two callers were not, and the integration test helper called `Permissions::set_mode`. The
  helper is now platform-independent and the POSIX-only integration helpers and their tests are
  gated `#[cfg(unix)]`.
- `serde` 1.0.229 and `serde_json` 1.0.154 carried RUSTSEC-2026-0649, RUSTSEC-2026-0650 and
  RUSTSEC-2026-0659, and the `serde` crates were yanked. Updated to `serde` 1.0.230 and
  `serde_json` 1.0.157; `cargo deny check advisories` now reports `advisories ok`.
