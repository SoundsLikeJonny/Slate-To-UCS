---
type: added
---

The settings screen replaces its placeholder with a validated form. It covers the creator and
source IDs, both thresholds, the Whisper and classifier models, the port override, the telemetry
switch, the output destination and the filename template.

Each control validates on its own. An invalid value shows an alert beside the control and is not
saved. A valid value is saved at once and reaches the predict request and the filename build.
Corrupt stored settings fall back to the defaults and show the reason, in the panel and in the
status bar.

A filename template must be `{catId}_{fxName}_{creator}_{source}`. The `{userData}` token is
rejected until T025 defines how a fifth field is told apart from an effect name that contains an
underscore.
