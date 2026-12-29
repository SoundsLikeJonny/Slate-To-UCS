---
type: added
---

Add `tools/ui_harness/engine.py`, a stand-in `ttucs serve` that answers the routes the desktop
client calls with the contract envelopes and adds the CORS a browser needs, and
`docs/guides/ui-harness.md`, so an agent can drive the real UI in a browser tab and see the
rendered queue change instead of reasoning about it from tests. The plan grows to 101 tasks with
T101 covering the harness.
