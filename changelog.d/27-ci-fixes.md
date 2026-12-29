---
type: fixed
---

Fix two `slate-shell` tests that failed on macOS: they wrote a non-UTF-8 filename to disk, which
APFS and HFS+ reject, so `std::fs::write` panicked before the serialiser ran. They now build the
path from bytes in memory and serialise it directly.

Move `field-offset` from 0.3.6 to 0.3.8 in the Tauri shell's lockfile. 0.3.6 was yanked on
2026-12-27, so `cargo deny check` failed the desktop shell job on every branch.
