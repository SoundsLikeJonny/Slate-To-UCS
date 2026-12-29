//! `slate doctor`: report what is installed and what is reachable.
//!
//! This is what the install smoke test runs on a clean machine, so every line is
//! either a fact or a clear "not found" — never a silent omission.

use slate_engine::{Endpoint, Engine};

use crate::backend::{self, BackendError, BackendPreference, Probe};
use crate::whisper::WhisperConfig;
use crate::EXIT_ENGINE;

/// Run `slate doctor` and return the process exit code.
pub fn run() -> u8 {
    let mut healthy = true;

    println!("slate {}", env!("CARGO_PKG_VERSION"));

    match Endpoint::read() {
        Ok(Some(endpoint)) => {
            println!(
                "endpoint      {} (pid {})",
                endpoint.base_url(),
                endpoint.pid
            );
            match Engine::connect() {
                Ok(Some(engine)) => match engine.health() {
                    Ok(health) => {
                        println!("engine        ok, warm={}", health.warm);
                        println!("ttucs         {}", health.ttucs_version);
                        println!("ucs           {}", health.ucs_version);
                        println!(
                            "model         {} {} (source {}, manifest_verified {})",
                            health.model.name,
                            health.model.version,
                            health.model.source,
                            health.model.manifest_verified
                        );
                        println!("offline       {}", health.offline);
                        println!("device        {}", health.device);
                    }
                    Err(error) => {
                        println!("engine        unhealthy: {error}");
                        healthy = false;
                    }
                },
                Ok(None) => {
                    println!("engine        endpoint file present but unreachable");
                    healthy = false;
                }
                Err(error) => {
                    println!("engine        {error}");
                    healthy = false;
                }
            }
        }
        Ok(None) => {
            println!("endpoint      not running");
            println!("engine        start it with `ttucs serve`");
            healthy = false;
        }
        Err(error) => {
            println!("endpoint      {error}");
            healthy = false;
        }
    }

    match whisper_status() {
        Ok((whisper, backend)) => {
            println!("whisper       {whisper}");
            println!("backend       {backend}");
        }
        Err(error) => {
            println!("whisper       {error}");
            healthy = false;
        }
    }

    println!("reaper        {}", reaper_status());

    if healthy {
        0
    } else {
        EXIT_ENGINE
    }
}

/// The two doctor lines for whisper: the selected build and the setting behind it.
///
/// # Errors
///
/// Returns [`BackendError`] when the backend setting is not a backend name, or names an
/// accelerated build that is not installed.
fn whisper_status() -> Result<(String, String), BackendError> {
    let preference = backend::preference_from_env()?;
    let probe = Probe::detect(&WhisperConfig::from_env().binary);
    whisper_lines(preference, &probe)
}

/// The two doctor lines for whisper, from a preference and a probe.
///
/// # Errors
///
/// As [`whisper_status`].
fn whisper_lines(
    preference: BackendPreference,
    probe: &Probe,
) -> Result<(String, String), BackendError> {
    let selection = backend::select(preference, probe)?;
    Ok((
        selection.describe(),
        format!("{} ({})", preference.as_str(), backend::WHISPER_BACKEND_ENV),
    ))
}

/// Describe the REAPER integration state without touching the filesystem beyond a
/// directory check.
fn reaper_status() -> String {
    let Some(resources) = reaper_resource_dir() else {
        return "resource directory not found".to_string();
    };
    let plugins = resources.join("UserPlugins");
    if plugins.is_dir() {
        format!("resources at {}", resources.display())
    } else {
        format!(
            "resources at {}, no UserPlugins directory",
            resources.display()
        )
    }
}

/// The REAPER resource directory for the current user, if it exists.
fn reaper_resource_dir() -> Option<std::path::PathBuf> {
    let candidate = if cfg!(windows) {
        std::env::var_os("APPDATA").map(|base| std::path::PathBuf::from(base).join("REAPER"))
    } else if cfg!(target_os = "macos") {
        std::env::var_os("HOME")
            .map(|home| std::path::PathBuf::from(home).join("Library/Application Support/REAPER"))
    } else {
        std::env::var_os("HOME").map(|home| std::path::PathBuf::from(home).join(".config/REAPER"))
    };
    candidate.filter(|path| path.is_dir())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::Backend;
    use crate::EXIT_USER;
    use std::path::Path;

    fn probe(present: &[&str]) -> Probe {
        Probe::probe_with(Path::new("/opt/whisper/whisper-cli"), &|path| {
            present
                .iter()
                .any(|name| path == Path::new("/opt/whisper").join(name))
        })
    }

    #[test]
    fn reaper_status_is_never_empty() {
        assert!(!reaper_status().is_empty());
    }

    #[test]
    fn exit_codes_are_the_documented_values() {
        assert_eq!(EXIT_ENGINE, 2);
        assert_eq!(EXIT_USER, 1);
    }

    #[test]
    fn the_whisper_lines_name_the_cpu_build_and_the_setting() {
        let (whisper, backend) =
            whisper_lines(BackendPreference::Auto, &probe(&["whisper-cli"])).expect("lines");

        assert_eq!(
            whisper,
            "cpu build at /opt/whisper/whisper-cli \
             (no accelerated build was found beside the configured binary)"
        );
        assert_eq!(backend, "auto (SLATE_WHISPER_BACKEND)");
    }

    #[test]
    fn the_whisper_lines_name_an_accelerated_build_when_one_is_found() {
        let (whisper, backend) = whisper_lines(
            BackendPreference::Auto,
            &probe(&["whisper-cli", "whisper-cli-metal"]),
        )
        .expect("lines");

        assert_eq!(
            whisper,
            format!(
                "metal build at {} \
                 (an accelerated build was found beside the configured binary)",
                Path::new("/opt/whisper")
                    .join("whisper-cli-metal")
                    .display()
            )
        );
        assert_eq!(backend, "auto (SLATE_WHISPER_BACKEND)");
    }

    #[test]
    fn the_whisper_lines_report_a_requested_build_that_is_missing() {
        let error = whisper_lines(
            BackendPreference::Only(Backend::Cuda),
            &probe(&["whisper-cli"]),
        )
        .expect_err("missing cuda");

        assert!(matches!(error, BackendError::NotAvailable { .. }));
    }

    #[test]
    fn whisper_status_returns_two_lines_or_a_refusal() {
        // The test process may carry the setting, so a refusal is asserted as a refusal.
        match whisper_status() {
            Ok((whisper, backend)) => {
                assert!(whisper.contains("build at"), "got {whisper}");
                assert!(backend.contains("SLATE_WHISPER_BACKEND"), "got {backend}");
            }
            Err(error) => assert!(matches!(error, BackendError::NotAvailable { .. })),
        }
    }
}
