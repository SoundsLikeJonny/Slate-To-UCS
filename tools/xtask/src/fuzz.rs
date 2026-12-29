//! `cargo xtask fuzz`: the libFuzzer smoke on the WAV and RF64 parser.
//!
//! `docs/TESTING.md` sets the budget: 60 s per parser target, a hang over one second and
//! an allocation over 64 MiB are failures. libFuzzer enforces both through `-timeout` and
//! `-malloc_limit_mb`, so the smoke fails the same way a real find would.

use std::path::Path;
use std::process::Command;

use crate::repo_root;

/// The default smoke duration in seconds, as `docs/TESTING.md` states it.
pub const DEFAULT_SECONDS: u64 = 60;

/// The per-input wall-clock budget in seconds; a hang is a failure.
pub const TIMEOUT_SECONDS: u64 = 1;

/// The single-allocation budget in MiB; an allocation over this is a failure.
pub const MALLOC_LIMIT_MB: u64 = 64;

/// The fuzz targets, one per parser entry point.
pub const TARGETS: &[&str] = &["parse_wav"];

/// Run the fuzz smoke.
///
/// # Errors
///
/// Returns a message when an argument is not understood, the fuzz crate is missing, or a
/// target reports a crash, a hang or an oversized allocation.
pub fn run(args: &[String]) -> Result<(), String> {
    let seconds = parse_seconds(args)?;
    let dir = repo_root().join("crates").join("slate-audio").join("fuzz");
    if !dir.join("Cargo.toml").is_file() {
        return Err(format!("{}: no fuzz crate", dir.display()));
    }

    for target in TARGETS {
        run_target(&dir, target, seconds)?;
    }
    Ok(())
}

/// Read `--seconds N`, defaulting to [`DEFAULT_SECONDS`].
///
/// # Errors
///
/// Returns a message for an unknown flag or a value that is not a whole number of seconds.
pub fn parse_seconds(args: &[String]) -> Result<u64, String> {
    let mut seconds = DEFAULT_SECONDS;
    let mut rest = args.iter();
    while let Some(arg) = rest.next() {
        match arg.as_str() {
            "--seconds" => {
                let value = rest
                    .next()
                    .ok_or_else(|| "--seconds needs a value".to_string())?;
                seconds = value
                    .parse::<u64>()
                    .map_err(|e| format!("--seconds {value}: {e}"))?;
            }
            other => return Err(format!("unknown argument: {other}")),
        }
    }
    Ok(seconds)
}

fn run_target(dir: &Path, target: &str, seconds: u64) -> Result<(), String> {
    let max_total_time = format!("-max_total_time={seconds}");
    let timeout = format!("-timeout={TIMEOUT_SECONDS}");
    let malloc_limit = format!("-malloc_limit_mb={MALLOC_LIMIT_MB}");
    let output = Command::new("cargo")
        .args(["+nightly", "fuzz", "run", target, "--"])
        .args([&max_total_time, &timeout, &malloc_limit])
        .current_dir(dir)
        .output()
        .map_err(|e| format!("cargo fuzz is not installed or not on PATH: {e}"))?;
    if output.status.success() {
        println!("{target}: {seconds} s smoke clean");
        Ok(())
    } else {
        Err(format!(
            "{target} failed; cargo-fuzz needs a nightly toolchain \
             (`rustup toolchain install nightly`) and `cargo install cargo-fuzz`:\n{}",
            String::from_utf8_lossy(&output.stderr)
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_to_the_sixty_second_smoke() {
        let seconds = parse_seconds(&[]).unwrap();

        assert_eq!(seconds, DEFAULT_SECONDS);
        assert_eq!(
            DEFAULT_SECONDS, 60,
            "docs/TESTING.md fixes the smoke at 60 s"
        );
    }

    #[test]
    fn accepts_an_explicit_duration() {
        let args = ["--seconds".to_string(), "5".to_string()];

        let seconds = parse_seconds(&args).unwrap();

        assert_eq!(seconds, 5);
    }

    #[test]
    fn rejects_a_duration_that_is_not_a_number() {
        let args = ["--seconds".to_string(), "soon".to_string()];

        let err = parse_seconds(&args).unwrap_err();

        assert!(err.starts_with("--seconds soon"), "got {err}");
    }

    #[test]
    fn rejects_a_missing_duration() {
        let args = ["--seconds".to_string()];

        let err = parse_seconds(&args).unwrap_err();

        assert_eq!(err, "--seconds needs a value");
    }

    #[test]
    fn rejects_an_unknown_argument() {
        let args = ["--forever".to_string()];

        let err = parse_seconds(&args).unwrap_err();

        assert_eq!(err, "unknown argument: --forever");
    }

    #[test]
    fn budgets_match_the_testing_standard() {
        assert_eq!(TIMEOUT_SECONDS, 1, "a hang over one second is a failure");
        assert_eq!(
            MALLOC_LIMIT_MB, 64,
            "an allocation over 64 MiB is a failure"
        );
        assert_eq!(TARGETS, ["parse_wav"]);
    }
}
