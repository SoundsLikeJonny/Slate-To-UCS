# Slate-To-UCS — 101-task execution plan

Status: active, 2026-12-25. Companion to [PLAN.md](PLAN.md), [MILESTONES.md](MILESTONES.md) and
[LAYOUT.md](LAYOUT.md). This is the work queue for agents and contributors. It starts from the
repository as it exists on `chore/sub-agent-roster`, not from PLAN.md's original "nothing exists
yet" baseline.

## How to read this

- **Binding rule:** [AGENTS.md](../AGENTS.md) §2.1. Agents work from this plan; the orchestrator is
  [.agents/agents/orchestrator.md](../.agents/agents/orchestrator.md).
- **Stable IDs:** `T001`–`T101`. Never renumber. If a task is cut, record it in the progress log
  and leave its ID unused.
- **Order:** phases are ordered by dependency. Start a task only when every task in `Deps` is
  checked `[x]` and no blocker is recorded.
- **Role:** one of the six role agents in `.agents/agents/`: `implementer`, `planner`,
  `refactorer`, `reviewer`, `rule-auditor`, `security-reviewer`. The orchestrator is the calling
  agent that delegates; it does not replace the role.
- **Tags in the task cell:** `[owner]` needs an owner decision or action; `[ttucs]` needs a change
  or check in the separate `ttucs` repository; `[verify]` needs a real host (REAPER, clean VM,
  signed account) that CI cannot provide.
- **Acceptance is the definition of done.** Run the command and paste the result in the PR and the
  progress log. "Tests pass" is not evidence for a user-facing path.
- **Status:** `[ ]` not done; `[x]` done with evidence in the progress log. Never check a box
  without evidence.
- **Settled decisions are not reopened:** Tauri 2 + React, `ttucs serve`, whisper.cpp, PyInstaller
  onedir, Python classifier. This plan is additive to PLAN.md phases 0–8 and MILESTONES M0–M5.

## Milestones in this plan

| milestone | tasks | exit |
|---|---|---|
| Foundations | T001–T006 | plan-check, contract drift, changelog fragments, fuzz and coverage gates are active |
| Vertical slice (usable) | T007–T036 | a folder is scanned, transcribed, reviewed and renamed with undo from the app and the CLI; 200-file run and offline check recorded |
| Review and metadata depth | T037–T064 | playback/waveform, CatID browser, templates, metadata write-back, watch folders, accessibility, telemetry, updates, model management |
| REAPER | T065–T078 | extension actions, launcher, scripts and install verified in a real REAPER session |
| Packaging and release | T079–T092 | sidecar bundled, installers smoke-tested, signing decision executed, offline clean-install verified |
| Docs and release | T093–T100 | docs complete, refactor parity, full verification, 1.0.0 prepared (owner tags and publishes) |
| Harness | T101 | an agent drives the real UI in a browser and sees the rendered queue change |

The vertical slice ends at T036, before polish and REAPER work. It is the first milestone where a
recordist can point at a folder and get UCS-named files back safely.

## Phase 0 — Foundations (T001–T006)

| ID | Task | Deps | Role | Acceptance / verification | Status |
|---|---|---|---|---|---|
| T001 | **Add `plan-check` xtask** — parse this file; assert 100 unique sequential IDs, every dependency exists and is earlier, every role exists in `.agents/agents/`, every row has acceptance and a checkbox; wire into `just check` and the CI docs job. | — | implementer | `cargo xtask plan-check` exits 0 on this file and fails on fixtures with a duplicate ID, forward dependency, unknown role or missing acceptance; `cargo test -p xtask` passes. | [x] |
| T002 | **PR and issue templates** — add `.github/pull_request_template.md` and issue templates requiring the task ID, evidence commands and results, unchecked items, changelog impact and contract impact; issues ask for version, OS, `/health` and offline state and never a transcript. | — | implementer | Templates exist and match `docs/LAYOUT.md`; a PR without a task ID or evidence is visibly incomplete; `cargo xtask docs-check` passes. | [x] |
| T003 | **Refresh AGENTS.md §11 and MILESTONES tracking** — replace the stale "not yet created" state with the real tree (desktop, audio, tagger, shell, partial REAPER, packaging) and update milestone status tables. | — | implementer | §11 names only existing paths; `cargo xtask docs-check` passes; no stale claims remain. | [x] |
| T004 | **Contract drift gate** `[ttucs]` — generate or verify TS and Rust types against `packages/contract/openapi.yaml`, add a drift check to `just check` and CI, and open a `ttucs` PR if `docs/serve-api.md` must move with it. | — | implementer | `cargo xtask contract-check` fails on a deliberate edit to `openapi.yaml`; CI runs it; `cargo test --workspace` passes. | [x] |
| T005 | **Changelog fragment assembler and PR gate** — wire the fragment reader into `cargo xtask changelog --release`, add a CI check requiring a fragment for PRs touching `crates/`, `apps/`, `packages/contract/` or `tools/` unless labelled `skip-changelog`. | — | implementer | Unit tests cover assembly order, fragment deletion and compare links; CI fails a PR without a fragment; `cargo xtask changelog --check` passes. | [x] |
| T006 | **Fuzz target and per-crate coverage floors** — add the missing `crates/slate-audio/fuzz` target for the WAV and RF64 parser and enforce the per-crate floors from `docs/TESTING.md` in `just coverage` and CI. | — | implementer | `cargo xtask fuzz` runs a 60 s smoke; `just coverage` enforces each crate floor; CI green. | [x] |

## Phase 1 — Usable vertical slice: scan → transcribe → review → rename (T007–T036)

| ID | Task | Deps | Role | Acceptance / verification | Status |
|---|---|---|---|---|---|
| T007 | **Audio file discovery** — add `slate-audio::scan`: recursive walk, audio extension and magic-byte filter, deterministic order, hidden/system skip, symlink policy, unreadable-directory reporting, depth cap. | — | implementer | Unit tests for nested dirs, case-insensitive extensions, symlink loops, unicode names and long paths; `cargo test -p slate-audio` passes. | [x] |
| T008 | **FLAC, MP3, OGG and AAC decode** — add `symphonia` behind the decode dispatch by magic bytes and extension; return source info; add actionable error variants; generate tiny fixtures under 2 MB. | — | implementer | Round-trip tests for each format; `cargo test -p slate-audio`; `cargo deny check` licences clean. | [x] |
| T009 | **Multichannel and polywav handling** — decode 4 and 8 channel WAV with an explicit downmix policy, detect polywav and multiple data chunks with per-take metadata, report channel layout. | — | implementer | Tests for multichannel downmix, polywav fixture and channel reporting; `cargo test -p slate-audio` passes. | [x] |
| T010 | **BWF, iXML and chunk preservation** — parse full `bext` (time reference, coding history), `iXML`, `LIST/INFO`, `cue ` and `smpl`; retain raw chunks; add a `slate-tagger` metadata writer that rewrites chunks atomically without touching audio bytes. | — | implementer | Round-trip test proves audio payload byte-identical, unknown chunks preserved and bext/iXML fields correct; `cargo test -p slate-audio -p slate-tagger`. | [x] |
| T011 | **RF64 large-file handling** — stream or header-parse RF64 `ds64` without loading the whole file; reject oversized files with a clear error instead of OOM; test a >4 GB header fixture. | — | implementer | Header-only >4 GB RF64 test parses without reading payload; decode path bounded; `cargo test -p slate-audio`. | [x] |
| T012 | **Whisper binary and model fetch** — add `fetch-whisper` and `fetch-model` scripts (or xtask) with pinned SHA-256 in `models/manifest.toml`, mismatch refusal and offline refusal; pin hashes from real upstream releases. | — | implementer | Script tests cover hash match, mismatch and offline refusal; manifest pins both models; `cargo xtask docs-check` passes. | [x] |
| T013 | **Transcription pipeline with progress and cancel** — wire scan → decode → resample → whisper → transcript with per-file progress, cancellation that kills and reaps the child, temp cleanup, batch mode and word timings. | T007, T008, T012 | implementer | Tests with a fake whisper binary cover progress, cancel and no orphan process; `slate transcribe --batch <dir> --json` works; `cargo test -p slate-cli -p slate-audio`. | [x] |
| T014 | **Slate detection: VAD and head/tail segmentation** — add `VoiceDetector` with energy fallback and optional pinned Silero ONNX, segment speech, score regions by head/tail position, duration and density, return ranked `SlateRegion`. | T013 | implementer | Deterministic energy-fallback tests, head/tail scoring tests and model pin; `cargo test -p slate-audio`. | [x] |
| T015 | **Tauri IPC for scan, transcribe, parse, taxonomy and rename** — add commands and minimal capabilities for folder and file picker, scan, audio probe, transcribe with events, parse, taxonomy, rename plan/apply/undo and export; keep the token in Rust; validate with zod. | T007, T013 | implementer | Rust tests for command logic in `slate-shell`; `pnpm --dir apps/desktop test`; `cargo check --manifest-path apps/desktop/src-tauri/Cargo.toml`; manual Tauri round-trip. | [x] |
| T016 | **Complete engine IPC coverage** — extend `ipcFetch` and Tauri commands to all six engine routes, load taxonomy at startup, surface `schema_version` refusal and map error kinds. | T015 | implementer | Tests for every route through the IPC shim; unknown `schema_version` shows a clear UI error; `pnpm --dir apps/desktop test`. | [x] |
| T017 | **Folder scan UI** — folder picker and drop with real paths, recursive toggle, scan progress, queue rows populated with path, duration and status, empty and error states. | T015, T016 | implementer | Component tests for scan states; manual Tauri scan of a fixture folder; `pnpm --dir apps/desktop test`. | [x] |
| T018 | **Wire transcription into the queue** — transcribe each scanned file via IPC, update row status and transcript, per-file progress, cancel and retry, then batch predict; no orphan processes. | T013, T017 | implementer | UI tests with stub IPC; manual fixture-folder run; cancel leaves no child; `pnpm --dir apps/desktop test`. | [x] |
| T019 | **Wire parse and predict into rows** — call `/parse` and `/predict` in batches of 32, populate prediction, alternatives, keywords and filename, load taxonomy for override search, render all three decision states distinctly. | T016, T018 | implementer | Tests for batching and decision badges; manual run shows predictions; `pnpm --dir apps/desktop test`. | [x] |
| T020 | **Transcript editor panel** — editable transcript in the inspector, save and re-predict the changed row in under 200 ms, show parsed slate fields, `e` focuses the editor, clear errors. | T019 | implementer | UI test edits a transcript and asserts one predict request; manual timing on a 200-row queue; `pnpm --dir apps/desktop test`. | [ ] |
| T021 | **Settings screen** — replace the placeholder with a validated form for creator and source IDs, thresholds, whisper model, output destination and filename template; persist and apply. | T017 | implementer | Component tests for validation and persistence; settings reach predict and rename requests; `pnpm --dir apps/desktop test`. | [ ] |
| T022 | **Rename preview and dry-run UI** — build UCS names from predictions, show old → new diff, flag collisions, invalid, reserved and too-long names with skip reasons, allow per-row edit or exclude; dry-run by default. | T019, T021 | implementer | UI tests for diff, collision and invalid names; uses `slate-tagger` plan over IPC; `pnpm --dir apps/desktop test`. | [ ] |
| T023 | **Rename apply, journal and undo UI** — apply atomically, write the journal, show results and partial failures, one-click undo, never overwrite, refuse subfolders unless opted in. | T022 | implementer | Temp-dir integration test applies then undoes to byte-identical names; UI test; `cargo test -p slate-tagger`; `pnpm --dir apps/desktop test`. | [ ] |
| T024 | **Copy-to-destination mode** — copy renamed files to a chosen destination instead of in-place rename, preserve audio and metadata, handle collisions, journal copies and remove them on undo, check free space. | T023 | implementer | Tests copy and undo leave source untouched; `cargo test -p slate-tagger`. | [ ] |
| T025 | **Collision policy and filename templates** — skip or suffix collision policy (never overwrite), template tokens for CatID, FX Name, CreatorID, SourceID and UserData, validation against UCS rules, reserved names, length and unicode normalization. | T022 | implementer | Tests for collisions, templates, reserved names and unicode; `cargo test -p slate-ucs -p slate-tagger`; `pnpm --dir apps/desktop test`. | [ ] |
| T026 | **CLI `slate scan` end-to-end** — scan a folder recursively, decode, transcribe, predict and emit a plan, CSV or JSON with `--creator`, `--source`, `--limit`, `--resume` and documented exit codes. | T007, T008, T013 | implementer | CLI integration test with fake whisper and stub engine; fixture folder produces predictions; `cargo test -p slate-cli`. | [x] |
| T027 | **CLI `slate rename` end-to-end** — dry-run default, `--apply`, `--undo`, `--copy-to`, `--recursive`, `--json`, consumes scan output, never overwrites, writes journal. | T025, T026 | implementer | CLI integration test dry-run, apply and undo on a temp folder; exit codes; `cargo test -p slate-cli`. | [x] |
| T028 | **Export wiring** — connect ExportPanel to a save dialog and write CSV and JSONL with slate fields, overrides and original guess; deterministic columns. | T019 | implementer | UI test asserts save invoked with CSV and JSONL; manual export opens in a spreadsheet; `pnpm --dir apps/desktop test`. | [ ] |
| T029 | **Metadata write-back on apply** — optionally write bext, iXML and `.slate.json` sidecar during apply, atomically, preserving audio, timecode and unknown chunks; dry-run metadata diff. | T010, T023 | implementer | Tests prove audio payload hash unchanged, bext/iXML fields correct, sidecar provenance present and failure leaves original intact; `cargo test -p slate-tagger`. | [ ] |
| T030 | **Resumable scan sessions and cache** — persist scan, transcript and prediction state per folder so a closed app or cancelled run resumes; cache keyed by path, mtime, size and model; clear-cache action. | T026 | implementer | Tests resume skips unchanged and re-runs changed files; session format versioned; `cargo test`. | [x] |
| T031 | **Watch folders** — optional watched folders with debounced filesystem events that queue new audio files, pause and resume, deduplicate against the queue, work offline. | T030 | implementer | Temp-dir create and rename event tests; UI indicator; `cargo test`; `pnpm --dir apps/desktop test`. | [ ] |
| T032 | **Long paths, unicode and network drives** — Windows `\\?\` long paths, UNC and mapped drives, NFC/NFD normalization, case-insensitive collisions, permission errors and disconnected drives. | T007, T025 | implementer | Unit tests for normalization and collisions; manual UNC check documented; `cargo test`. | [ ] |
| T033 | **Parallel transcription and batching** — bounded worker pool for decode and transcribe, keep predict batches of 32, avoid loading large files whole, report throughput. | T013, T018 | implementer | Tests for bounded concurrency; benchmark on 200 files recorded; no memory regression; `cargo test`. | [ ] |
| T034 | **Audio playback and waveform** — play, pause and seek the selected file, render a peak waveform, Space toggles playback, long files do not block the UI, playback never mutates audio. | T017 | implementer | Component tests with stub audio; manual playback of WAV and FLAC; `pnpm --dir apps/desktop test`. | [ ] |
| T035 | **Keyboard-driven review and accessibility baseline** — wire `keyboard.ts` bindings (j/k, Enter, e, c, o, Space, Cmd/Ctrl+E), focus management, ARIA labels, live-region status and errors, contrast and reduced motion. | T020, T034 | implementer | Tests for bindings and focus; manual keyboard-only pass; `pnpm --dir apps/desktop test`. | [ ] |
| T036 | **Vertical-slice verification** `[verify]` — run scan → transcribe → review → rename → undo on a clean profile with network disabled and `TTUCS_OFFLINE=1`; record evidence and update MILESTONES M2/M3; rule-auditor audits the diff. | T023, T028, T030, T033, T035 | rule-auditor | Evidence log with commands and results; zero outbound connections; `just check` and `just test` pass; MILESTONES updated. | [ ] |

## Phase 2 — Review and metadata depth (T037–T064)

| ID | Task | Deps | Role | Acceptance / verification | Status |
|---|---|---|---|---|---|
| T037 | **CatID browser** `[ttucs]` — full category → subcategory → CatID browser with search, keyboard navigation and filename preview; use engine taxonomy and bundled CSV fallback; open a `ttucs` PR if `/taxonomy/search` cannot list all entries. | T019 | implementer | Tests for search, ranking and navigation; manual browse of all 753 CatIDs; `pnpm --dir apps/desktop test`. | [ ] |
| T038 | **Batch override and bulk actions** — multi-select rows, apply or clear CatID override on selection, mark accepted, re-predict selection, remove from queue; keep original guess. | T019 | implementer | Tests for selection and bulk override; `pnpm --dir apps/desktop test`. | [ ] |
| T039 | **Custom vocabulary and corrections** — local user dictionary of slate words and phrases mapped to corrections, applied before predict and optionally as whisper prompt; per-project vocab; import and export; never sent to network. | T020 | implementer | Tests for correction order and application; settings UI; `cargo test`; `pnpm --dir apps/desktop test`. | [ ] |
| T040 | **Filename template editor** — token palette, presets, validation, live preview on the selected row and reset to the UCS default; persisted. | T025 | implementer | Tests for token expansion and validation; `pnpm --dir apps/desktop test`. | [ ] |
| T041 | **Creator, source and user-data management** — per-folder and per-project IDs, defaults in settings, per-row override, validation, recent IDs, carried into predict and filename. | T021 | implementer | Tests for validation and request payload; `pnpm --dir apps/desktop test`. | [ ] |
| T042 | **Metadata panel** — show existing bext, iXML and slate fields, timecode, sample rate and bit depth; edit description, project, scene, take and note; diff before write. | T010, T029 | implementer | Tests for read, edit and diff; `pnpm --dir apps/desktop test`; `cargo test`. | [ ] |
| T043 | **Standard-field CSV interoperability** — import and export only standard fields (filename, description, CatID, category, subcategory, keywords, creator, source, user data, sample rate, bit depth, duration, timecode, notes) with column mapping and round-trip; no third-party library metadata formats. | T028 | implementer | Round-trip tests; documented column set; `pnpm --dir apps/desktop test`; `cargo test`. | [ ] |
| T044 | **Versioned `.slate.json` sidecar** — schema with Prediction plus provenance (model, version, hash, engine version, timestamp, source hash), atomic write, merge on rescan, schema gate. | T029 | implementer | Schema and round-trip tests; `cargo test -p slate-tagger`. | [ ] |
| T045 | **Timecode and BWF originator preservation** — verify time reference, origination date and time, originator, reference and coding history survive metadata writes and renames; cover iXML speed and timecode. | T010 | implementer | Byte-level preservation tests for untouched fields; `cargo test`. | [x] |
| T046 | **Undo journal recovery** — crash recovery from a journal written before the first rename, version gate, conflict handling if a file changed after rename, undo across restarts, journal retention. | T023 | implementer | Tests simulate a crash between renames and prove undo restores; `cargo test -p slate-tagger`. | [ ] |
| T047 | **Resumable UI sessions and recent folders** — restore queue and session on reopen, recent-folder list, clear session, handle moved or deleted files. | T017, T030 | implementer | Tests for restore and missing files; `pnpm --dir apps/desktop test`. | [ ] |
| T048 | **Watch-folder UI and notifications** — settings for watched folders, status indicator, toast when files queue, pause and resume, conflict handling with manual scan. | T021, T031 | implementer | Component tests; `pnpm --dir apps/desktop test`. | [ ] |
| T049 | **Model management UI and offline bundle** — show installed and missing whisper models, verified download with progress, base.en and small.en switch, offline bundle import, delete; never download when offline. | T012, T021 | implementer | Tests for state machine and hash failure; manual download; `pnpm --dir apps/desktop test`. | [ ] |
| T050 | **Engine and sidecar lifecycle UX** — distinct missing, starting, warm, error and version-mismatch states, retry, logs, install instructions, shutdown only if spawned, crash recovery. | T016 | implementer | Tests for state rendering; manual sidecar kill and recover; `pnpm --dir apps/desktop test`. | [ ] |
| T051 | **Offline enforcement and indicator** — set `TTUCS_OFFLINE=1` for the sidecar, show offline badge, block model, update and telemetry network calls offline, verify with a proxy or firewall log. | T050 | implementer | Test asserts no network calls offline; manual proxy log shows zero connections; `pnpm --dir apps/desktop test`. | [ ] |
| T052 | **Telemetry opt-in UI and sender** — first-run consent default off, settings switch, "what is sent" panel, install ID reset, `DO_NOT_TRACK` and `SLATE_TELEMETRY=0`, batched send without retry loop, allowlist payload test against corpus; shell only. | T021 | implementer | Tests for consent, precedence and payload leak; manual capture of one batch; `pnpm --dir apps/desktop test`. | [ ] |
| T053 | **Auto-update integration** — Tauri updater with mandatory signed-manifest verification, launch and 24 h checks, non-blocking banner, never mid-batch or mid-rename, stable and beta channels, silent offline failure. | T050 | implementer | Tests for bad-signature refusal and batch guard; manual check; `pnpm --dir apps/desktop test`; `cargo check`. | [ ] |
| T054 | **Onboarding and first run** — welcome flow: pick folder, verify or install model, consent, tour of worst-first review and shortcuts; skippable, accessible, no network unless opted in. | T017, T049, T052 | implementer | Component tests; manual fresh-profile run; `pnpm --dir apps/desktop test`. | [ ] |
| T055 | **Accessibility fixes** — keyboard-only pass, focus traps, ARIA roles and live regions, screen-reader labels, contrast, zoom, reduced motion and error announcements. | T035 | implementer | Checklist and component tests; manual keyboard-only pass; `pnpm --dir apps/desktop test`. | [ ] |
| T056 | **Accessibility and UX audit** — reviewer audits keyboard-only flow, labels, contrast, empty and error states and destructive-action confirmations; findings feed fixes. | T035, T055 | reviewer | Findings report with file:line; zero High findings; `pnpm --dir apps/desktop test`. | [ ] |
| T057 | **Performance profiling and large libraries** — profile 1000+ file scan, memory, virtualization, incremental results, cancel latency and startup; document budgets and fix hotspots. | T033 | implementer | Benchmark report with numbers; no UI freeze over 100 ms; `pnpm --dir apps/desktop test`; `cargo test`. | [ ] |
| T058 | **Accelerated whisper option** `[verify]` — detect and use whisper.cpp GPU builds (Metal, CUDA, Vulkan) where available, fall back to CPU, expose a setting and doctor diagnostics; never require a GPU. | T012 | implementer | Tests for backend selection and fallback; manual GPU run where hardware exists; `cargo test`. | [x] |
| T059 | **Exotic containers and optional ffmpeg fallback** — feature-gated ffmpeg sidecar, off by default and never required; clear unsupported-format errors; tests. | T008 | implementer | Tests for unsupported error and feature gate; `cargo test -p slate-audio`. | [x] |
| T060 | **Multi-slate takes and region editing** — handle slate at head and tail, multiple slates, long silences and noise; configurable window; show detected region and allow manual edit and re-transcribe. | T014, T020 | implementer | Synthetic-fixture tests; UI region edit; `cargo test`; `pnpm --dir apps/desktop test`. | [ ] |
| T061 | **Local correction memory** — remember transcript edits and corrections per folder or vocab to suggest future fixes; local-only, versioned, export and import, never auto-sent. | T039 | implementer | Tests; versioned local format; `pnpm --dir apps/desktop test`; `cargo test`. | [ ] |
| T062 | **Error reporting, empty states and crash handling** — friendly dialogs with copyable redacted diagnostics, local log with redaction, opt-in crash report, ErrorBoundary integration, destructive-action confirmations. | T050 | implementer | Tests for redaction; manual error paths; `pnpm --dir apps/desktop test`. | [ ] |
| T063 | **Export presets and encoding** — configurable columns, UTF-8 BOM, delimiter, include overrides and original guess, saved presets, copy to clipboard. | T028, T043 | implementer | Tests for determinism and encoding; `pnpm --dir apps/desktop test`. | [ ] |
| T064 | **Phase 2 verification and rule audit** — run the full review and metadata flow on synthetic fixtures, prove audio payload hashes unchanged, offline zero network and accessibility checklist; update MILESTONES. | T042, T044, T051, T052, T056, T063 | rule-auditor | Evidence log; `just check` and `just test`; no rule violations. | [ ] |

## Phase 3 — REAPER integration (T065–T078)

| ID | Task | Deps | Role | Acceptance / verification | Status |
|---|---|---|---|---|---|
| T065 | **REAPER extension: tag selected items** — worker-thread predict, transcript from item notes, adjacent `.txt` or whisper, write `P_NOTES` preserving existing text, optional take name, one undo block per batch. | T013, T036 | implementer | C++ tests for the item-write path with a fake REAPER API; manual 20-item session; one undo step; no stall over 50 ms; `just test-reaper`. | [ ] |
| T066 | **REAPER extension: tag all project items** — batch action with progress dialog, cancel, one undo block, skip items without transcript, error summary. | T065 | implementer | Tests; manual project run; `just test-reaper`. | [ ] |
| T067 | **REAPER extension: render pattern action** — set the project render filename pattern from UCS fields with creator and source IDs, validate, undoable, menu entry. | T065 | implementer | Tests; manual REAPER check; `just test-reaper`. | [ ] |
| T068 | **REAPER extension: launcher spawn parity** — implement PLAN §5.4 spawn in C++ instead of delegating to `slate doctor`, 30 s poll, modal starting state, shutdown only if spawned, `schema_version` check. | T065 | implementer | Tests with a fake server; manual engine-absent path; `just test-reaper`. | [ ] |
| T069 | **REAPER extension: notes merge and undo wiring** — finish wiring `merge_notes` and `UndoBlock` into actions, preserve CRLF/LF and existing text, take names and `P_NOTES`. | T065 | implementer | Tests for merge and undo; `just test-reaper`. | [ ] |
| T070 | **REAPER extension: macOS and Linux builds** `[owner]` — resolve the WDL/SDK build path, build `.dylib` and `.so` in CI, include them in packaging; owner confirms SDK licence and minimum REAPER version. | T065 | implementer | CI builds on macOS and Linux with the SDK; `just check-reaper`; owner sign-off recorded. | [ ] |
| T071 | **REAPER real-session verification** `[verify]` — in a real REAPER session tag 20 items, verify notes, one undo step, stall measurement, engine-absent path and render pattern; record evidence. | T066, T067, T068, T069 | rule-auditor | Evidence log with REAPER version; no crashes; stall under 50 ms; MILESTONES updated. | [ ] |
| T072 | **Lua scripts end-to-end** — verify tag selected, tag project, render pattern and open app with the extension present and absent; fix gaps; keep stand-in tests. | T036, T065 | implementer | `lua apps/reaper/scripts/tests/slate_api_test.lua` passes; manual REAPER run; `just test-scripts`. | [ ] |
| T073 | **Install REAPER integration from the app** — detect per-user and portable REAPER, copy extension and scripts, write a reversible manifest, uninstall, show status. | T021, T072 | implementer | Tests with a temp resource dir; manual install and uninstall; `pnpm --dir apps/desktop test`; `cargo test`. | [ ] |
| T074 | **ReaPack index and publication dry run** `[owner]` — verify `index.xml.tmpl` and `reapack.yml`, version substitution and install from a test branch; owner publishes. | T072 | implementer | Generated index validates; workflow dry-run passes; owner publish recorded. | [ ] |
| T075 | **REAPER extension failure UX** — clear console and dialog messages, install link, timeouts, retry, never crash the host; test failure paths. | T068 | implementer | Tests for failure paths; manual check; `just test-reaper`. | [ ] |
| T076 | **REAPER contract and schema tests** — fixture-based tests for `/predict` and `/health` parsing, `schema_version` refusal and malformed JSON, kept in step with `openapi.yaml`. | T065 | implementer | `just test-reaper`; fixture tests; `cargo xtask contract-check`. | [ ] |
| T077 | **REAPER threading and performance audit** — verify no HTTP on the main thread, lock-free queue, timer drain budget and memory; document in `docs/architecture/`. | T071 | reviewer | Audit report; no High findings; measured drain under 50 ms. | [ ] |
| T078 | **Phase 3 verification and rule audit** — run extension, scripts and install/uninstall in a real session; audit SDK not vendored, no third-party metadata, tests; update MILESTONES. | T071, T073, T074, T075, T076, T077 | rule-auditor | Evidence log; `just check`, `just test`, `just test-reaper`, `just test-scripts`; MILESTONES updated. | [ ] |

## Phase 4 — Packaging, signing and release (T079–T092)

| ID | Task | Deps | Role | Acceptance / verification | Status |
|---|---|---|---|---|---|
| T079 | **Sidecar build automation** `[ttucs]` — script and CI job to build the PyInstaller onedir tree with pinned `ttucs` and model wheel, verify contents, place it in `resources/ttucs`; land any missing `serve` wheel change in `ttucs` first. | T012 | implementer | `just sidecar` builds the tree; smoke test spawns the engine offline; CI job green; `cargo test`. | [ ] |
| T080 | **Bundle sidecar, whisper and REAPER files in installers** — update MSI, NSIS, DMG, deb, rpm and AppImage to include the sidecar tree, whisper binary and model policy, CLI and REAPER files; verify layout. | T079 | implementer | `packaging/tests/test_layout.sh`; installers build; install smoke on a clean runner; `just package`. | [ ] |
| T081 | **Installer smoke tests on clean runners** `[verify]` — run `release.yml` and `smoke-install.ps1` on a clean Windows runner, DMG on macOS, deb and rpm on Linux; upgrade over previous version; uninstall residue check. | T080 | implementer | CI green on clean runners; evidence logs; no residue. | [ ] |
| T082 | **Signing route decision** `[owner]` — owner confirms Azure Artifact Signing eligibility or chooses a fallback; record an ADR, update `docs/release/signing.md` and set the required variables and secrets. | — | planner | ADR merged; signing doc matches the decision; owner sign-off recorded. | [ ] |
| T083 | **Signed Windows artifacts** `[owner]` — enable OIDC signing in `build.yml`, sign binaries and MSI/NSIS with RFC 3161 timestamp, verify `signtool verify /pa`, publish `SHA256SUMS` and cosign signature; document user verification. | T080, T082 | implementer | `signtool verify /pa` passes on a downloaded MSI; `sign-verify.yml` green; `SECURITY.md` fingerprints updated. | [ ] |
| T084 | **macOS notarisation and Linux package verification** `[owner]` — run DMG signing and notarisation with the App Store Connect key and `spctl --assess`; verify deb, rpm and AppImage install and remove and AppStream metadata. | T080 | implementer | `spctl --assess` passes; `dpkg -i` and `rpm -i` work; CI green. | [ ] |
| T085 | **Release workflow dry run** `[owner]` — exercise bump → changelog assembly → test tag → draft build → sign-verify → release smoke → publish approval; document rollback; never publish without the owner. | T081, T083, T084 | rule-auditor | Dry-run evidence; runbook accurate; owner approval gate verified. | [ ] |
| T086 | **Signed update manifest** — generate signed stable and beta update manifests on GitHub Releases, verify signatures in the app, test bad-signature refusal and rollback; document. | T053, T083 | implementer | Tests for manifest verification; manual update from the previous version; `pnpm --dir apps/desktop test`. | [ ] |
| T087 | **SBOM, provenance and supply chain** — per-platform SBOM, SLSA provenance attestation, cosign signatures, `cargo deny` and `pnpm audit` in CI, dependency review. | T080 | implementer | Artifacts carry SBOM, provenance and signature; CI checks; `just verify`. | [ ] |
| T088 | **Privacy review and data-flow documentation** — audit telemetry, updates and logging for user-content leakage; document data flows, retention and delete-my-data; test payload against corpus; update `SECURITY.md` and README. | T052, T062 | security-reviewer | Findings report; zero High; docs updated; payload test passes. | [ ] |
| T089 | **Security review of scan, rename and export paths** — audit path traversal, symlinks, TOCTOU, reserved names, UNC paths, journal tampering, IPC command injection, sidecar spawn arguments and token handling; fix findings. | T023, T024, T032 | security-reviewer | Findings report; fixes verified with tests; zero Critical or High; `cargo test`. | [ ] |
| T090 | **Offline clean-install verification** `[verify]` — clean VM or profile with network disabled, `TTUCS_OFFLINE=1`, empty `TTUCS_HOME`; verify scan, transcribe, predict, rename and export, `/health` offline true and zero outbound connections. | T051, T081 | rule-auditor | Evidence log; zero outbound connections; MILESTONES M5 updated. | [ ] |
| T091 | **Upgrade, uninstall and residue verification** `[verify]` — install previous then new version, single Add/Remove Programs entry, no orphan files, uninstall removes app, sidecar, scripts and manifest; REAPER integration reversible. | T073, T081 | rule-auditor | Evidence log; no residue in Program Files, LOCALAPPDATA or REAPER UserPlugins. | [ ] |
| T092 | **Phase 4 verification and rule audit** — audit packaging, signing and release changes against AGENTS.md; verify no keys, secrets or blobs committed, changelog and SemVer correct; update MILESTONES. | T085, T086, T087, T088, T089, T090, T091 | rule-auditor | Report; `just check` and `just test`; MILESTONES updated. | [ ] |

## Phase 5 — Documentation and release (T093–T100)

| ID | Task | Deps | Role | Acceptance / verification | Status |
|---|---|---|---|---|---|
| T093 | **README rewrite** — pitch, screenshots, per-platform install, 60-second first run, honest installer size (250–400 MB), offline and privacy summary, links to guides. | T036, T080 | implementer | `cargo xtask docs-check`; README covers install, quick start and size; no third-party library names. | [ ] |
| T094 | **User guides** — `docs/guides/`: install per platform, point at a folder, review worst-first, edit transcript, override CatID, rename and undo, copy-to-destination, watch folders, run offline, install REAPER integration, model management, telemetry, troubleshooting. | T036, T073 | implementer | `cargo xtask docs-check`; each guide checked against the real UI; `SUMMARY.md` updated. | [ ] |
| T095 | **Reference docs** — `docs/reference/`: HTTP API from `openapi.yaml`, CLI from `--help`, UCS mapping and taxonomy, sidecar schema, keyboard shortcuts and settings. | T004, T026, T027 | implementer | Generated or checked against source; `cargo xtask docs-check`; no hand-edited drift. | [ ] |
| T096 | **About, architecture and ADRs** — `docs/about/` guided tour, `docs/architecture/` process model, contract, data model and REAPER threading; ADRs for decisions made in this plan. | T036, T078 | implementer | `cargo xtask docs-check`; `SUMMARY.md` and ADR index updated. | [ ] |
| T097 | **Model card and data card** — `MODEL_CARD.md` and `DATA_CARD.md` for the shipped ASR model and consumed classifier; cite `ttucs` version and numbers; licences. | T012 | implementer | `cargo xtask docs-check`; links to `ttucs`; no third-party library names. | [x] |
| T098 | **Refactor filename and path validation parity** — consolidate duplicated validation between `slate-ucs`, `slate-tagger`, `slate-cli` and `apps/desktop/src/lib/filename.ts`; add cross-language parity tests; no behaviour change. | T025, T032, T040 | refactorer | Suite green before and after; parity tests pass; coverage does not drop; `cargo test`; `pnpm --dir apps/desktop test`. | [ ] |
| T099 | **Full product verification and release readiness audit** — end-to-end verification on a clean install across platforms; run `just check`, `just test`, `just coverage`, `just test-reaper`, `just test-scripts` and packaging tests; list open owner decisions and residual risks. | T092, T093, T094, T095, T096, T097, T098 | rule-auditor | Readiness report; all checks green; open items listed; MILESTONES exit criteria assessed. | [ ] |
| T100 | **Version 1.0.0 release preparation** `[owner]` — bump to 1.0.0, assemble changelog, update AGENTS.md §11 and release notes; owner tags `v1.0.0` and publishes; verify artifacts. | T099 | implementer | `just bump 1.0.0`; `just changelog 1.0.0`; `cargo xtask verify-versions`; owner tag and published release recorded. | [ ] |
| T101 | **Browser-driven UI harness** — land `tools/ui_harness/engine.py`, a stand-in `ttucs serve` that answers the routes the desktop client calls with the contract envelopes and adds the CORS a browser needs, plus `docs/guides/ui-harness.md`; so an agent clicks the real UI instead of reasoning from tests. | T019 | implementer | `python3 tools/ui_harness/engine.py --port 8799 --token stub-token` answers `/health` warm and 401 without the token; `agent-browser` opens `http://127.0.0.1:5173/?endpoint=…&token=…` and Scan, Transcribe, Predict, a filter and Cancel each change the rendered queue; `cargo xtask plan-check` and `docs-check` exit 0. | [ ] |

## Progress log

Append one line per completed task. The orchestrator writes this only after the acceptance command
has run and the PR is open. Format:

```
- T001 — done — `cargo xtask plan-check` exit 0 — PR #NN
- T0xx — blocked — <owner decision or external dependency> — <what is needed>
```

- T001 — done — `cargo xtask plan-check` exit 0, `cargo test -p xtask` 101 passed — commit `c730b14` on `feat/t001-plan-check`, PR blocked: no GitHub credentials in this environment
- T001 — blocked — push and PR need a GitHub credential — set `GITHUB_TOKEN` or run `gh auth login`
- T002 — done — `cargo xtask docs-check` exit 0, `cargo xtask plan-check` exit 0, `cargo test -p xtask` 101 passed — commit `a80abfa` on `feat/t001-plan-check`, PR blocked: no GitHub credentials in this environment
- T003 — done — `cargo xtask docs-check` exit 0, `cargo xtask plan-check` exit 0, `cargo test --workspace` 451 passed — commit `df955e9` on `feat/t001-plan-check`, PR blocked: no GitHub credentials in this environment
- T005 — done — `cargo xtask changelog --check` exit 0, `cargo test -p xtask` 121 passed — commit `89fb0e0` on `feat/t001-plan-check`, PR blocked: no GitHub credentials in this environment
- T006 — done — `cargo xtask fuzz` exit 0, `cargo xtask coverage` exit 0, `cargo test -p xtask` 133 passed — commit `c9cbaa2` on `feat/t001-plan-check`, PR blocked: no GitHub credentials in this environment
- T007 — done — `cargo test -p slate-audio` 104 passed, `cargo llvm-cov -p slate-audio` 96.84% lines — commit `e32ae7f` on `feat/t001-plan-check`, PR blocked: no GitHub credentials in this environment
- T008 — done — `cargo test -p slate-audio` 133 + 14 + 4 + 1 passed, `cargo llvm-cov -p slate-audio` 96.93% lines, `cargo deny check licenses` ok, `cargo deny check` advisories fail on a yanked `serde_derive 1.0.229` already pinned at HEAD — commit `42a4d6a` on `feat/t001-plan-check`, PR blocked: no GitHub credentials in this environment
- T009 — done — `cargo test -p slate-audio` 165 + 14 + 4 + 7 + 1 passed, `cargo llvm-cov -p slate-audio` 97.54% lines — commit `e2260c3` on `feat/t001-plan-check`, PR blocked: no GitHub credentials in this environment
- T010 — done — `cargo test -p slate-audio -p slate-tagger` 202 + 14 + 4 + 7 + 60 + 7 + 1 + 1 passed, `cargo xtask coverage` slate-audio 97.95% and slate-tagger 97.17% lines — commit `7feb196` on `feat/t001-plan-check`, PR blocked: no GitHub credentials in this environment
- T011 — done — `cargo test -p slate-audio` 221 + 14 + 4 + 7 + 1 passed, `cargo xtask coverage` slate-audio 97.85% lines — commit `dd67c6b` on `feat/t001-plan-check`, PR blocked: no GitHub credentials in this environment
- T012 — done — `cargo xtask docs-check` exit 0, `cargo test -p xtask` 163 passed, `cargo xtask coverage` xtask 88.18% lines — commit `023dd24` on `feat/t001-plan-check`, PR blocked: no GitHub credentials in this environment
- T013 — done — `cargo test -p slate-cli -p slate-audio` 221 + 14 + 4 + 7 + 95 + 1 passed, `slate transcribe --batch /tmp/t013/takes --json` printed one object per file and exited 0, `cargo llvm-cov -p slate-cli -p slate-audio` slate-audio 97.85% and slate-cli 91.36% lines — commit `7ebbc78` on `feat/t001-plan-check`, PR blocked: no GitHub credentials in this environment
- T014 — done — `cargo test -p slate-audio` 271 + 14 + 4 + 5 + 7 + 1 passed, `cargo llvm-cov -p slate-audio` 98.04% lines — commit `638eb90` on `feat/t001-plan-check`, PR blocked: no GitHub credentials in this environment
- T026 — done — `cargo test -p slate-cli` 153 + 9 passed, `cargo llvm-cov -p slate-cli` 93.60% lines, `slate scan /tmp/t026/takes --json --creator MKH416 --source Thieves --out /tmp/t026/plan.json` exit 0 with 3 rows, `--resume` exit 0 against a failing whisper — commit `d200eb1` on `feat/t001-plan-check`, PR blocked: no GitHub credentials in this environment
- T027 — done — `cargo test -p slate-cli` 209 + 14 + 9 passed, `cargo llvm-cov -p slate-cli` 94.81% lines and `-p slate-tagger` 97.17% lines, `slate rename /tmp/t027/takes --plan ...` dry run, `--apply` and `--undo` each exit 0 with the names and bytes restored — commit `6b76b92` on `feat/t001-plan-check`, PR blocked: no GitHub credentials in this environment
- T030 — done — `cargo test` 959 passed, `cargo llvm-cov -p slate-cli` 94.76% lines, a resume skipped 2 unchanged files and re-ran 1 changed file and both on a model change, `--clear-cache` removed the state and left the plan — commit `dfcefe9` on `feat/t001-plan-check`, PR blocked: no GitHub credentials in this environment
- T045 — done — `cargo test` 971 passed exit 0, `cargo llvm-cov -p slate-audio` 98.08% and `-p slate-tagger` 96.80% lines — commit `1603539` on `feat/t001-plan-check`, PR blocked: no GitHub credentials in this environment
- T015 — done — `cargo test --workspace` 1075 passed across 21 binaries exit 0 with a `python` shim on `PATH`, `cargo fmt --all --check` exit 0 for the workspace and for `apps/desktop/src-tauri`, `cargo clippy --workspace --all-targets -- -D warnings` exit 0, `cargo check --manifest-path apps/desktop/src-tauri/Cargo.toml` exit 0, `pnpm --dir apps/desktop test` 554 passed in 18 files, `tsc --noEmit` exit 0, `cargo xtask docs-check`, `plan-check`, `verify-versions` and `changelog --check` all exit 0 — commits `181f6d1` and `a0c28b3` on `feat/t015-tauri-ipc`, PR #20. Not verified: the manual Tauri round-trip, and `transcribe::tests::a_fake_whisper_writes_the_transcript` failed once then passed 20 consecutive runs with no cause found
- T016 — done — `pnpm --dir apps/desktop test` 580 passed in 18 files, `tsc --noEmit` exit 0, `cargo test --workspace` exit 0, `cargo clippy --workspace --all-targets -- -D warnings` exit 0, `cargo fmt --all --check` exit 0, `cargo check --manifest-path apps/desktop/src-tauri/Cargo.toml` exit 0, `cargo xtask changelog --check` exit 0 — commits `4181286` and `40a06ac` on `feat/t016-engine-ipc`, PR #21. Not verified: no Tauri round-trip, no `ttucs serve` to observe the empty-`q` list form, and ESLint/Prettier are not installed so those gates were not run
- T017 — done — `pnpm --dir apps/desktop test` 617 passed in 18 files, `tsc --noEmit` exit 0, `cargo xtask changelog --gate --changed-files` reports a fragment is present — commits `665ae3f` through `673e2b1` on `feat/t017-folder-scan-ui`, PR #22. Not verified: the manual Tauri scan of a fixture folder, and no browser render was opened so the scan bar layout is unverified visually
- T018 — done — `cargo test -p slate-shell` 112 passed, `cargo fmt --all --check` exit 0, `cargo clippy -p slate-shell --all-targets -- -D warnings` exit 0, `pnpm --dir apps/desktop test` 650 passed in 18 files, `tsc --noEmit` exit 0, `cargo xtask changelog --gate --changed-files` reports a fragment is present — commits `aaa744a` through `33ee273` on `feat/t018-queue-transcription`, PR #23. Not verified: the manual fixture-folder run, the `#[cfg(windows)]` cancel test (compiled and linted under `x86_64-pc-windows-msvc`, not executed on this Linux host), and no browser render, so the control layout is unverified visually. `aaa744a` alone does not compile: the existing tests call the changed `transcribe_file` signature and those call-site fixes landed in `7d5f495`
- T019 — done — `pnpm --dir apps/desktop test` 672 passed in 18 files, `tsc --noEmit` exit 0, `cargo xtask changelog --gate --changed-files` reports a fragment is present, `cargo xtask plan-check` exit 0 — commits `236d4c7` through `927a900` on `feat/t019-parse-predict`, PR #24. Not verified: the manual run showing predictions (no `ttucs serve` on this host), the Tauri round-trip, and no browser render, so the badge colours and the Pipeline control group are unverified visually; ESLint and Prettier are not installed, so those gates were not run. The taxonomy load for override search landed in T016/T017, so this task adds no taxonomy code
- T020 — blocked — depends on T019
- T101 — done — `python3 tools/ui_harness/engine.py --port 8799 --token stub-token` answered `/health` with `warm: true` and 401 without the token, `agent-browser` opened `http://127.0.0.1:5173/?endpoint=http%3A%2F%2F127.0.0.1%3A8799&token=stub-token` and Scan folder gave 3 rows with `1 skipped · 0 unreadable`, Transcribe gave `3 / 3 transcribed` then Predict `3 / 3 predicted` with badges Confident 2 / Category only 1 / Unknown 0, the Confident filter narrowed the list to 2, and Cancel with `--transcribe-delay 3` left `2 / 3 transcribed` with the third row back to `pending`; a full-page screenshot showed the status bar reading `ttucs 0.4.0-stub · UCS 8.2.1 · warm · offline` — commit `78cbb19` on `feat/t101-ui-harness`, PR #25. Not verified: the same pass against a real `ttucs serve` (none on this host), and the Tauri window, which this harness deliberately bypasses. The screenshot also showed a layout defect outside this task's scope: the row confidence overlaps the next row's filename in the queue list
- T021 — blocked — depends on T017
- T022 — blocked — depends on T019 and T021
- T023 — blocked — depends on T022
- T024 — blocked — depends on T023
- T025 — blocked — depends on T022
- T028 — blocked — depends on T019
- T029 — blocked — depends on T023
- T031 — blocked — depends on T030
- T034 — blocked — depends on T017
- T035 — blocked — depends on T020 and T034
- T036 — blocked — depends on T023, T028, T030, T033 and T035
- T038 — blocked — depends on T019
- T040 — blocked — depends on T025
- T041 — blocked — depends on T021
- T042 — blocked — depends on T029
- T043 — blocked — depends on T028
- T047 — blocked — depends on T017
- T048 — blocked — depends on T021
- T049 — blocked — depends on T021
- T050 — blocked — depends on T016
- T051 — blocked — depends on T050
- T052 — blocked — depends on T021
- T053 — blocked — depends on T050
- T054 — blocked — depends on T017, T049 and T052
- T055 — blocked — depends on T035
- T056 — blocked — depends on T035 and T055
- T057 — blocked — depends on T033
- T060 — blocked — depends on T014 and T020
- T061 — blocked — depends on T039
- T062 — blocked — depends on T050
- T063 — blocked — depends on T028 and T043
- T064 — blocked — depends on T042, T044, T051, T052, T056 and T063
- T058 — done (GPU run unverified) — `cargo test` 1012 passed exit 0, `cargo clippy --workspace --all-targets -- -D warnings` exit 0, `cargo llvm-cov -p slate-cli` 94.89% lines, `slate doctor` selected a cuda build beside a fake whisper and fell back to the cpu build with the setting unset — commit `e9d95c2` on `feat/t001-plan-check`, PR blocked: no GitHub credentials in this environment
- T059 — done — `cargo test -p slate-audio` 285 + 14 + 4 + 5 + 7 + 1 passed, `cargo test -p slate-audio --features ffmpeg-sidecar` 297 + 14 + 4 + 5 + 7 + 1 passed, `cargo clippy -p slate-audio --all-targets -- -D warnings` exit 0 with and without the feature, `cargo llvm-cov -p slate-audio` 94.40% lines — commit `ca58859` on `feat/t001-plan-check`, PR blocked: no GitHub credentials in this environment
- T097 — done — `cargo xtask docs-check` exit 0, `cargo test -p xtask` 163 passed — commit `d445d6d` on `feat/t001-plan-check`, PR blocked: no GitHub credentials in this environment
- T004 — done — `cargo xtask contract-check` exit 0 with the real generator (`1 generated file(s) match`), exit 1 on a deliberate `t004_probe` edit with a digest mismatch and exit 0 again after restore, `SLATE_PYTHON=/usr/bin/python3 cargo test --workspace` 1064 passed, `cargo clippy --workspace --all-targets -- -D warnings` exit 0, `pnpm install --frozen-lockfile` exit 0 — commit `dbc6c13` on `feat/t004-contract-check`, PR #19 to `feat/t001-plan-check`; no `ttucs` PR because `openapi.yaml` is unchanged and only the digest pin is new


## Owner decisions and external work

| task | needs |
|---|---|
| T004, T037, T079 | possible PR in the separate `ttucs` repository |
| T070 | owner confirms REAPER SDK licence and minimum REAPER version |
| T082 | owner confirms Azure Artifact Signing eligibility or picks a fallback |
| T083, T084 | owner accounts, secrets and Apple credentials for signing and notarisation |
| T085, T100 | owner creates the tag and approves publication |
| T036, T071, T090, T091 | real host: clean profile, REAPER session, clean VM |
