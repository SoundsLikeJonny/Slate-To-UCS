---
type: added
---

`slate` now uses an accelerated whisper.cpp build when one is installed. A Metal, CUDA or
Vulkan build is looked for beside the configured binary, as a sibling carrying the backend as a
suffix (`whisper-cli-cuda`) or as a binary of the same name in a directory named after the
backend (`cuda/whisper-cli`). `SLATE_WHISPER_BACKEND` selects `auto` (the default), `cpu`,
`metal`, `cuda` or `vulkan`; a named build that is missing is a user error rather than a silent
downgrade, and with no accelerated build the CPU path is unchanged. `slate doctor` reports the
selected build, its path and why it was chosen.
