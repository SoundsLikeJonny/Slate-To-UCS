# The bundled `ttucs` sidecar

This directory is the mount point for the PyInstaller `onedir` tree that ships with the app.
It is empty in the repository on purpose: the tree is 250–400 MB, it is built by the packaging
step, and committing it would put a binary blob in git that no reviewer can read.

`tauri.conf.json` lists this path under `bundle.resources`, and Tauri refuses to build when the
path is missing, so this README keeps the directory present.

## What the packaging step puts here

| platform | executable | notes |
|---|---|---|
| Windows | `ttucs.exe` | plus `_internal/` and the model weights |
| macOS | `ttucs` | same tree, copied into `Contents/Resources/resources/ttucs` |
| Linux | `ttucs` | same tree |

`slate-shell` resolves the executable as `<resource dir>/resources/ttucs/ttucs[.exe]` and reports
`is_installed() == false` when it is absent, so a development build shows a clear "engine not
installed" state instead of failing at spawn time.

## Building the tree

A venv with `ttucs`, `ttucs-model-bow` and `pyinstaller` builds the tree from this repo:

```
cd apps/desktop/sidecar
pyinstaller slate-sidecar.spec --distpath ../../resources --workpath build --noconfirm
```

Until `ttucs` publishes a wheel containing the `serve` subcommand, install `ttucs` from a
checkout of its repository and `ttucs-model-bow==0.2.0` from PyPI. The output lands here as
`ttucs/` (gitignored), which is the layout `slate-shell::Sidecar` and `tauri.conf.json` expect.
The whisper fetch scripts (`fetch-whisper.ps1`, `fetch-model.ps1`) are separate and their pinned
SHA-256 values must come from real releases rather than being invented; see `docs/MILESTONES.md` §6.
