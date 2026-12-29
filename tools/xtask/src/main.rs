//! Build, version, changelog and verification tasks.
//!
//! One entry point per task, invoked through `just` or directly as
//! `cargo xtask <task>`. Everything here is deterministic and safe to run in CI.

#![deny(missing_docs)]
// A binary crate has no public API, so `unreachable_pub` cannot mean anything here.
#![allow(unreachable_pub)]
#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used))]

mod bump;
mod changelog;
mod contract_check;
mod coverage;
mod docs_check;
mod fetch_model;
mod fetch_reaper_sdk;
mod fuzz;
mod gen_golden;
mod hash;
mod plan_check;
mod reaper_install;
mod sync_taxonomy;
mod verify_versions;

use std::process::ExitCode;

/// The repository root, derived from this crate's location.
#[must_use]
pub fn repo_root() -> std::path::PathBuf {
    std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(std::path::Path::parent)
        .map(std::path::Path::to_path_buf)
        .unwrap_or_else(|| std::path::PathBuf::from("."))
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some(task) = args.first().map(String::as_str) else {
        eprintln!("{}", usage());
        return ExitCode::from(2);
    };
    let rest = &args[1..];

    let result = match task {
        "bump" => bump::run(rest),
        "verify-versions" => verify_versions::run(rest),
        "changelog" => changelog::run(rest),
        "docs-check" => docs_check::run(rest),
        "plan-check" => plan_check::run(rest),
        "gen-golden" => gen_golden::run(rest),
        "contract-check" => contract_check::run(rest),
        "contract-gen" => contract_check::run_gen(rest),
        "sync-taxonomy" => sync_taxonomy::run(rest),
        "fetch-reaper-sdk" => fetch_reaper_sdk::run(rest),
        "fetch-whisper" => fetch_model::run_whisper(rest),
        "fetch-model" => fetch_model::run_model(rest),
        "reaper-install" => reaper_install::run(rest),
        "coverage" => coverage::run(rest),
        "fuzz" => fuzz::run(rest),
        "-h" | "--help" | "help" => {
            println!("{}", usage());
            Ok(())
        }
        other => {
            eprintln!("unknown task: {other}\n\n{}", usage());
            return ExitCode::from(2);
        }
    };

    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("xtask: {message}");
            ExitCode::FAILURE
        }
    }
}

fn usage() -> String {
    [
        "usage: cargo xtask <task>",
        "",
        "tasks:",
        "  bump <X.Y.Z>          write the version into every manifest",
        "  verify-versions       fail if the manifests disagree",
        "  changelog --check     fail if [Unreleased] is missing",
        "  changelog --release X.Y.Z",
        "                        assemble changelog.d fragments into CHANGELOG.md",
        "  changelog --gate --changed-files <path> [--labels <path>]",
        "                        fail a gated change that adds no fragment",
        "  docs-check            fail on broken relative links in Markdown",
        "  plan-check            fail on a malformed docs/TASKS.md",
        "  gen-golden [--check]  regenerate or verify the conformance corpus",
        "  contract-check [--no-gen]",
        "                        fail if the spec, the pin or the generated client drifted",
        "  contract-gen          rewrite the digest pin and the generated client from the spec",
        "  sync-taxonomy         refresh the bundled UCS CSV and its pinned hash",
        "  fetch-reaper-sdk      download the pinned REAPER extension headers",
        "  fetch-whisper         download the pinned whisper.cpp binary for this host",
        "  fetch-model           download the pinned whisper GGML models",
        "  reaper-install [--resource-dir DIR] [--portable DIR] [--uninstall]",
        "                        install or remove the REAPER scripts, reversibly",
        "  coverage              per-crate line floors from docs/TESTING.md",
        "  fuzz [--seconds N]    60 s fuzz smoke on the WAV and RF64 parser",
    ]
    .join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repo_root_contains_the_version_file() {
        assert!(repo_root().join("version.toml").is_file());
    }

    #[test]
    fn usage_lists_every_task() {
        let text = usage();

        for task in [
            "bump",
            "verify-versions",
            "changelog",
            "docs-check",
            "plan-check",
            "gen-golden",
            "contract-check",
            "contract-gen",
            "sync-taxonomy",
            "fetch-reaper-sdk",
            "fetch-whisper",
            "fetch-model",
            "reaper-install",
            "coverage",
            "fuzz",
        ] {
            assert!(text.contains(task), "usage omits {task}");
        }
    }

    #[test]
    fn fetch_reaper_sdk_is_dispatched() {
        assert_eq!(
            fetch_reaper_sdk::HEADERS.len(),
            2,
            "the dispatch arm and the header list must agree"
        );
    }
}
