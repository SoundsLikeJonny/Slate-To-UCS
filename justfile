# Task entry points. One recipe per task, each a thin wrapper over `cargo xtask`
# or a package manager, so there is exactly one way to do each thing.
#
# Run `just` with no arguments to list the recipes.

set shell := ["bash", "-uc"]
# Windows terminals do not all have Git Bash on PATH, and `just` refuses to run a recipe
# when the shell it was told to use is missing. PowerShell is present on every Windows
# host, so the recipes run there instead of failing before the first command.
set windows-shell := ["powershell.exe", "-NoProfile", "-NonInteractive", "-Command"]

default:
    @just --list

# ---------------------------------------------------------------- dev

# The desktop app in dev: vite with hot reload, then the Tauri window.
# Needs the sidecar tree in resources/ttucs — see resources/ttucs/README.md.
dev:
    pnpm --dir apps/desktop exec tauri dev

# ---------------------------------------------------------------- setup

setup:
    cargo fetch
    cargo xtask verify-versions

# ---------------------------------------------------------------- checks

check: check-fmt check-clippy check-docs check-plan check-versions check-changelog \
       check-contract check-shell check-ui

check-fmt:
    cargo fmt --all --check

check-clippy:
    cargo clippy --workspace --all-targets -- -D warnings

check-ui:
    pnpm --dir apps/desktop typecheck

check-docs:
    cargo xtask docs-check

check-plan:
    cargo xtask plan-check

check-versions:
    cargo xtask verify-versions

check-changelog:
    cargo xtask changelog --check

# The spec digest and the Rust wire types must agree. Needs no Node.
check-contract:
    cargo xtask contract-check --no-gen

# The generator must reproduce the committed client byte for byte. Needs pnpm.
check-contract-gen:
    cargo xtask contract-check

# The Tauri crate is outside the workspace (ADR-0007), so it needs its own check.
check-shell:
    cargo check --manifest-path apps/desktop/src-tauri/Cargo.toml

# The extension needs the SDK headers and cmake, so it is a separate recipe rather than
# part of `check`: a contributor without either can still run everything else.
check-reaper:
    cargo xtask fetch-reaper-sdk
    cmake -S apps/reaper/extension -B apps/reaper/extension/build
    cmake --build apps/reaper/extension/build --config Release
    ctest --test-dir apps/reaper/extension/build --output-on-failure -C Release

# The pure-logic tests need no SDK, so this runs anywhere cmake does.
test-reaper:
    cargo xtask fetch-reaper-sdk
    cmake -S apps/reaper/extension -B apps/reaper/extension/build -DSLATE_BUILD_EXTENSION=OFF
    cmake --build apps/reaper/extension/build --config Release
    ctest --test-dir apps/reaper/extension/build --output-on-failure -C Release

# Both installers. Needs WIX_BIN and MAKENSIS; see packaging/README.md.
package:
    cargo build --release -p slate-cli
    pwsh packaging/windows/build-msi.ps1
    pwsh packaging/windows/build-nsis.ps1

# The Lua scripts are tested without REAPER, so this needs only a Lua 5.4 interpreter.
test-scripts:
    lua apps/reaper/scripts/tests/slate_api_test.lua

# Install or remove the scripts in REAPER's resource directory, reversibly.
reaper-install:
    cargo xtask reaper-install

reaper-uninstall:
    cargo xtask reaper-install --uninstall

# ---------------------------------------------------------------- tests

test:
    cargo test --workspace
    pnpm --dir apps/desktop test

test-unit:
    cargo test --workspace --lib

test-ui:
    pnpm --dir apps/desktop test

coverage:
    cargo xtask coverage

fuzz:
    cargo xtask fuzz

# ---------------------------------------------------------------- build

build:
    cargo build --workspace --release

# ---------------------------------------------------------------- release

bump version:
    cargo xtask bump {{version}}

changelog version:
    cargo xtask changelog --release {{version}}

verify-versions:
    cargo xtask verify-versions

# ---------------------------------------------------------------- data

gen-golden:
    cargo xtask gen-golden

sync-taxonomy:
    cargo xtask sync-taxonomy

# ---------------------------------------------------------------- models

# Both refuse when TTUCS_OFFLINE is set and refuse a hash that does not match the pin.
fetch-whisper:
    cargo xtask fetch-whisper

fetch-model:
    cargo xtask fetch-model
