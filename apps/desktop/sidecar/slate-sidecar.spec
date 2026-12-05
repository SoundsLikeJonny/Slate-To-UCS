# -*- mode: python ; coding: utf-8 -*-
"""PyInstaller onedir spec for the bundled `ttucs serve` sidecar.

Build (from this directory, with a venv holding ttucs, ttucs-model-bow and
PyInstaller):

    pyinstaller slate-sidecar.spec --distpath <repo>/resources --noconfirm

The output is a `ttucs/` tree whose root holds `ttucs.exe`, which is the layout
`slate-shell::Sidecar` resolves and `tauri.conf.json` bundles.
"""

from PyInstaller.utils.hooks import collect_data_files

datas = collect_data_files("ttucs_model_bow")
# `ttucs.taxonomy` loads the UCS tables via importlib.resources from the
# `ttucs.resources` package directory, which analysis does not see as data.
datas += collect_data_files("ttucs")
hiddenimports = ["ttucs.cli", "ttucs.serve"]

a = Analysis(
    ["sidecar_main.py"],
    datas=datas,
    hiddenimports=hiddenimports,
)

pyz = PYZ(a.pure, a.zipped_data)

exe = EXE(
    pyz,
    a.scripts,
    [],
    exclude_binaries=True,
    name="ttucs",
    console=True,
)

coll = COLLECT(
    exe,
    a.binaries,
    a.datas,
    name="ttucs",
)
