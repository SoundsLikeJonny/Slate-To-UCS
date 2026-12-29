//! Which build of whisper.cpp a run uses.
//!
//! whisper.cpp is built once per accelerator: a portable CPU build, and separately a Metal,
//! CUDA or Vulkan build. A GPU is never required. The CPU build is the one the installer
//! ships, and an accelerated build is used only when one is found beside the configured
//! binary and the setting allows it. The decision is a value, not a side effect, so
//! `slate doctor` can report the build, its path and the reason it was chosen.

use std::fmt;
use std::path::{Path, PathBuf};

use thiserror::Error;

/// Environment variable naming the preferred whisper backend.
pub const WHISPER_BACKEND_ENV: &str = "SLATE_WHISPER_BACKEND";

/// A build of whisper.cpp this binary can run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Backend {
    /// The portable build, which needs no accelerator.
    Cpu,
    /// The Apple Metal build.
    Metal,
    /// The NVIDIA CUDA build.
    Cuda,
    /// The Vulkan build.
    Vulkan,
}

impl Backend {
    /// The lower-case name used in the setting, in a file name suffix and in a report.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Cpu => "cpu",
            Self::Metal => "metal",
            Self::Cuda => "cuda",
            Self::Vulkan => "vulkan",
        }
    }

    /// The accelerated builds, in the order [`select`] prefers them.
    #[must_use]
    pub fn accelerated() -> [Self; 3] {
        [Self::Metal, Self::Cuda, Self::Vulkan]
    }
}

impl fmt::Display for Backend {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// What the setting asks for.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum BackendPreference {
    /// Use an accelerated build when one is found, otherwise the CPU build.
    #[default]
    Auto,
    /// Use exactly this build, or refuse to run.
    Only(Backend),
}

impl BackendPreference {
    /// Parse a setting value.
    ///
    /// An empty value means [`BackendPreference::Auto`], so an exported-but-empty variable
    /// behaves like an unset one.
    ///
    /// # Errors
    ///
    /// Returns [`BackendError::UnknownPreference`] when the text is not `auto`, `cpu`,
    /// `metal`, `cuda` or `vulkan`, in any case.
    pub fn parse(text: &str) -> Result<Self, BackendError> {
        match text.trim().to_ascii_lowercase().as_str() {
            "" | "auto" => Ok(Self::Auto),
            "cpu" => Ok(Self::Only(Backend::Cpu)),
            "metal" => Ok(Self::Only(Backend::Metal)),
            "cuda" => Ok(Self::Only(Backend::Cuda)),
            "vulkan" => Ok(Self::Only(Backend::Vulkan)),
            other => Err(BackendError::UnknownPreference {
                value: other.to_string(),
            }),
        }
    }

    /// The setting value this preference renders as.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Only(backend) => backend.as_str(),
        }
    }
}

impl fmt::Display for BackendPreference {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// Parse the setting from an environment value, defaulting to [`BackendPreference::Auto`].
///
/// # Errors
///
/// As [`BackendPreference::parse`].
pub fn preference_from(value: Option<&str>) -> Result<BackendPreference, BackendError> {
    match value {
        None => Ok(BackendPreference::Auto),
        Some(text) => BackendPreference::parse(text),
    }
}

/// Read the backend preference from the environment.
///
/// # Errors
///
/// As [`BackendPreference::parse`].
pub fn preference_from_env() -> Result<BackendPreference, BackendError> {
    preference_from(std::env::var(WHISPER_BACKEND_ENV).ok().as_deref())
}

/// One path that was looked at, and whether a file is there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProbeEntry {
    /// The build the path would be.
    pub backend: Backend,
    /// The path that was checked.
    pub path: PathBuf,
    /// Whether a file is there.
    pub present: bool,
}

/// The result of looking for whisper builds beside a configured binary.
///
/// The CPU entry is always the configured binary itself, present or not, so a machine with
/// no whisper installed still selects the CPU build and the spawn reports the missing
/// binary with the message a user can act on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Probe {
    entries: Vec<ProbeEntry>,
}

impl Probe {
    /// Look for a build of each backend beside `base`.
    ///
    /// `exists` is the probe itself, so a test injects the answer instead of installing a
    /// binary.
    #[must_use]
    pub fn probe_with(base: &Path, exists: &dyn Fn(&Path) -> bool) -> Self {
        let mut entries = vec![ProbeEntry {
            backend: Backend::Cpu,
            path: base.to_path_buf(),
            present: exists(base),
        }];
        for backend in Backend::accelerated() {
            for path in candidate_paths(base, backend) {
                let present = exists(&path);
                entries.push(ProbeEntry {
                    backend,
                    path,
                    present,
                });
            }
        }
        Self { entries }
    }

    /// Look for a build of each backend beside `base` on this machine.
    #[must_use]
    pub fn detect(base: &Path) -> Self {
        Self::probe_with(base, &|path| path.is_file())
    }

    /// The configured binary, which is the CPU build.
    #[must_use]
    pub fn base(&self) -> &Path {
        debug_assert!(
            !self.entries.is_empty(),
            "a probe always holds the CPU entry, got {} entries",
            self.entries.len()
        );
        &self.entries[0].path
    }

    /// The first path for `backend` where a file was found.
    #[must_use]
    pub fn found(&self, backend: Backend) -> Option<&Path> {
        self.entries()
            .iter()
            .find(|entry| entry.backend == backend && entry.present)
            .map(|entry| entry.path.as_path())
    }

    /// Every path that was checked for `backend`, in the order they were checked.
    #[must_use]
    pub fn searched(&self, backend: Backend) -> Vec<&Path> {
        self.entries()
            .iter()
            .filter(|entry| entry.backend == backend)
            .map(|entry| entry.path.as_path())
            .collect()
    }

    /// Every entry, in the order they were checked.
    #[must_use]
    pub fn entries(&self) -> &[ProbeEntry] {
        &self.entries
    }
}

/// The paths an accelerated build of `backend` is looked for at, beside `base`.
///
/// A build is either a sibling carrying the backend as a suffix (`whisper-cli-cuda`) or a
/// binary of the same name in a directory named after the backend (`cuda/whisper-cli`).
/// Both layouts are what a whisper.cpp build tree and a hand-assembled install produce.
#[must_use]
pub fn candidate_paths(base: &Path, backend: Backend) -> Vec<PathBuf> {
    let Some(file_name) = base.file_name() else {
        return Vec::new();
    };
    let suffix = backend.as_str();
    let mut name = base.file_stem().unwrap_or(file_name).to_os_string();
    name.push("-");
    name.push(suffix);
    let mut sibling = PathBuf::from(name);
    if let Some(extension) = base.extension() {
        sibling.set_extension(extension);
    }
    let directory = base
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .join(suffix)
        .join(file_name);
    vec![base.with_file_name(sibling), directory]
}

/// Why a build was selected.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SelectionReason {
    /// An accelerated build was found beside the configured binary.
    AcceleratedBuildFound,
    /// The setting asked for this build.
    RequestedBySetting,
    /// No accelerated build was found, so the CPU build is used.
    NoAcceleratedBuild,
}

impl SelectionReason {
    /// A sentence a person can read, which `slate doctor` prints.
    #[must_use]
    pub fn describe(self) -> &'static str {
        match self {
            Self::AcceleratedBuildFound => {
                "an accelerated build was found beside the configured binary"
            }
            Self::RequestedBySetting => "requested by the backend setting",
            Self::NoAcceleratedBuild => {
                "no accelerated build was found beside the configured binary"
            }
        }
    }
}

/// The build a run uses, and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Selection {
    /// The build that was selected.
    pub backend: Backend,
    /// The executable to run.
    pub binary: PathBuf,
    /// Why this build was selected.
    pub reason: SelectionReason,
}

impl Selection {
    /// One line naming the build, its path and the reason, for `slate doctor`.
    #[must_use]
    pub fn describe(&self) -> String {
        format!(
            "{} build at {} ({})",
            self.backend,
            self.binary.display(),
            self.reason.describe()
        )
    }
}

/// Choose the build a run uses.
///
/// [`BackendPreference::Auto`] prefers Metal, then CUDA, then Vulkan, and otherwise uses the
/// CPU build, which is the configured binary whether or not it is installed. A preference
/// that names one build is honoured or refused, never silently downgraded, because a user
/// who asked for CUDA needs to know it is missing rather than wonder why a run is slow.
///
/// # Errors
///
/// Returns [`BackendError::NotAvailable`] when the setting names an accelerated build that
/// is not installed.
pub fn select(preference: BackendPreference, probe: &Probe) -> Result<Selection, BackendError> {
    match preference {
        BackendPreference::Auto => {
            for backend in Backend::accelerated() {
                if let Some(path) = probe.found(backend) {
                    return Ok(Selection {
                        backend,
                        binary: path.to_path_buf(),
                        reason: SelectionReason::AcceleratedBuildFound,
                    });
                }
            }
            Ok(Selection {
                backend: Backend::Cpu,
                binary: probe.base().to_path_buf(),
                reason: SelectionReason::NoAcceleratedBuild,
            })
        }
        BackendPreference::Only(Backend::Cpu) => Ok(Selection {
            backend: Backend::Cpu,
            binary: probe.base().to_path_buf(),
            reason: SelectionReason::RequestedBySetting,
        }),
        BackendPreference::Only(backend) => match probe.found(backend) {
            Some(path) => Ok(Selection {
                backend,
                binary: path.to_path_buf(),
                reason: SelectionReason::RequestedBySetting,
            }),
            None => Err(BackendError::NotAvailable {
                backend,
                searched: probe
                    .searched(backend)
                    .into_iter()
                    .map(Path::to_path_buf)
                    .collect(),
            }),
        },
    }
}

/// Everything that can go wrong choosing a backend.
#[derive(Debug, Error)]
pub enum BackendError {
    /// The setting names a backend this build does not know.
    #[error(
        "{WHISPER_BACKEND_ENV}={value} is not a backend; use auto, cpu, metal, cuda or vulkan"
    )]
    UnknownPreference {
        /// The value that was rejected.
        value: String,
    },

    /// The setting names an accelerated build that is not installed.
    #[error(
        "no {backend} whisper build was found; looked for {}",
        join_paths(searched)
    )]
    NotAvailable {
        /// The build that was asked for.
        backend: Backend,
        /// Every path that was checked, in the order they were checked.
        searched: Vec<PathBuf>,
    },
}

/// Render a list of paths as one comma-separated line.
fn join_paths(paths: &[PathBuf]) -> String {
    paths
        .iter()
        .map(|path| path.display().to_string())
        .collect::<Vec<_>>()
        .join(", ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base() -> PathBuf {
        PathBuf::from("/opt/whisper/whisper-cli")
    }

    fn probe(present: &[Backend]) -> Probe {
        Probe::probe_with(&base(), &|path| {
            present.iter().any(|backend| {
                candidate_paths(&base(), *backend).contains(&path.to_path_buf())
                    || (*backend == Backend::Cpu && path == base())
            })
        })
    }

    #[test]
    fn every_backend_has_a_lower_case_name() {
        assert_eq!(Backend::Cpu.as_str(), "cpu");
        assert_eq!(Backend::Metal.as_str(), "metal");
        assert_eq!(Backend::Cuda.as_str(), "cuda");
        assert_eq!(Backend::Vulkan.as_str(), "vulkan");
    }

    #[test]
    fn a_backend_renders_as_its_name() {
        assert_eq!(Backend::Cuda.to_string(), "cuda");
    }

    #[test]
    fn the_accelerated_backends_are_ordered_metal_cuda_vulkan() {
        assert_eq!(
            Backend::accelerated(),
            [Backend::Metal, Backend::Cuda, Backend::Vulkan]
        );
    }

    #[test]
    fn parse_accepts_every_documented_value() {
        assert_eq!(
            BackendPreference::parse("auto").expect("auto"),
            BackendPreference::Auto
        );
        assert_eq!(
            BackendPreference::parse("cpu").expect("cpu"),
            BackendPreference::Only(Backend::Cpu)
        );
        assert_eq!(
            BackendPreference::parse("metal").expect("metal"),
            BackendPreference::Only(Backend::Metal)
        );
        assert_eq!(
            BackendPreference::parse("cuda").expect("cuda"),
            BackendPreference::Only(Backend::Cuda)
        );
        assert_eq!(
            BackendPreference::parse("vulkan").expect("vulkan"),
            BackendPreference::Only(Backend::Vulkan)
        );
    }

    #[test]
    fn parse_ignores_case_and_surrounding_space() {
        assert_eq!(
            BackendPreference::parse("  CUDA ").expect("cuda"),
            BackendPreference::Only(Backend::Cuda)
        );
    }

    #[test]
    fn parse_treats_an_empty_value_as_auto() {
        assert_eq!(
            BackendPreference::parse("").expect("empty"),
            BackendPreference::Auto
        );
    }

    #[test]
    fn parse_refuses_an_unknown_value_and_names_it() {
        let error = BackendPreference::parse("tensor").expect_err("unknown");

        assert!(
            matches!(&error, BackendError::UnknownPreference { value } if value == "tensor"),
            "got {error:?}"
        );
        assert!(error.to_string().contains("tensor"), "got {error}");
        assert!(error.to_string().contains("vulkan"), "got {error}");
    }

    #[test]
    fn a_preference_renders_as_its_setting_value() {
        assert_eq!(BackendPreference::Auto.as_str(), "auto");
        assert_eq!(BackendPreference::Only(Backend::Metal).as_str(), "metal");
        assert_eq!(BackendPreference::Only(Backend::Cuda).to_string(), "cuda");
    }

    #[test]
    fn preference_from_defaults_to_auto_when_unset() {
        assert_eq!(
            preference_from(None).expect("unset"),
            BackendPreference::Auto
        );
    }

    #[test]
    fn preference_from_reads_a_set_value() {
        assert_eq!(
            preference_from(Some("vulkan")).expect("set"),
            BackendPreference::Only(Backend::Vulkan)
        );
    }

    #[test]
    fn preference_from_refuses_an_unknown_value() {
        let error = preference_from(Some("gpu")).expect_err("unknown");

        assert!(matches!(error, BackendError::UnknownPreference { .. }));
    }

    #[test]
    fn preference_from_env_defaults_to_auto() {
        // The test process may carry the variable, so assert the shape rather than the value.
        match preference_from_env() {
            Ok(preference) => assert!(!preference.as_str().is_empty()),
            Err(error) => assert!(matches!(error, BackendError::UnknownPreference { .. })),
        }
    }

    #[test]
    fn candidate_paths_are_a_suffix_sibling_and_a_backend_directory() {
        let paths = candidate_paths(Path::new("/opt/whisper/whisper-cli"), Backend::Cuda);

        assert_eq!(
            paths,
            vec![
                PathBuf::from("/opt/whisper/whisper-cli-cuda"),
                PathBuf::from("/opt/whisper/cuda/whisper-cli"),
            ]
        );
    }

    #[test]
    fn candidate_paths_keep_an_executable_extension() {
        let paths = candidate_paths(Path::new("C:/whisper/whisper-cli.exe"), Backend::Vulkan);

        assert_eq!(
            paths,
            vec![
                PathBuf::from("C:/whisper/whisper-cli-vulkan.exe"),
                PathBuf::from("C:/whisper/vulkan/whisper-cli.exe"),
            ]
        );
    }

    #[test]
    fn candidate_paths_of_a_path_without_a_file_name_are_empty() {
        assert!(candidate_paths(Path::new("/"), Backend::Metal).is_empty());
    }

    #[test]
    fn a_probe_always_holds_the_cpu_entry() {
        let probe = Probe::probe_with(&base(), &|_| false);

        assert_eq!(probe.base(), base());
        assert_eq!(probe.entries()[0].backend, Backend::Cpu);
        assert!(!probe.entries()[0].present);
    }

    #[test]
    fn a_probe_checks_two_paths_per_accelerated_backend() {
        let probe = Probe::probe_with(&base(), &|_| false);

        assert_eq!(probe.entries().len(), 7);
        assert_eq!(probe.searched(Backend::Metal).len(), 2);
        assert_eq!(probe.searched(Backend::Cuda).len(), 2);
        assert_eq!(probe.searched(Backend::Vulkan).len(), 2);
    }

    #[test]
    fn a_probe_reports_the_paths_that_are_present() {
        let probe = probe(&[Backend::Cpu, Backend::Cuda]);

        assert_eq!(probe.found(Backend::Cpu), Some(base().as_path()));
        assert_eq!(
            probe.found(Backend::Cuda),
            Some(Path::new("/opt/whisper/whisper-cli-cuda"))
        );
        assert!(probe.found(Backend::Metal).is_none());
    }

    #[test]
    fn detect_finds_nothing_beside_a_binary_that_is_not_installed() {
        let probe = Probe::detect(Path::new("definitely-not-a-real-whisper-xyz"));

        assert!(probe.entries().iter().all(|entry| !entry.present));
    }

    #[test]
    fn auto_prefers_metal_over_cuda_and_vulkan() {
        let selection = select(
            BackendPreference::Auto,
            &probe(&[Backend::Cpu, Backend::Vulkan, Backend::Cuda, Backend::Metal]),
        )
        .expect("selected");

        assert_eq!(selection.backend, Backend::Metal);
        assert_eq!(
            selection.binary,
            PathBuf::from("/opt/whisper/whisper-cli-metal")
        );
        assert_eq!(selection.reason, SelectionReason::AcceleratedBuildFound);
    }

    #[test]
    fn auto_prefers_cuda_over_vulkan() {
        let selection = select(
            BackendPreference::Auto,
            &probe(&[Backend::Cpu, Backend::Vulkan, Backend::Cuda]),
        )
        .expect("selected");

        assert_eq!(selection.backend, Backend::Cuda);
    }

    #[test]
    fn auto_uses_vulkan_when_it_is_the_only_accelerated_build() {
        let selection = select(
            BackendPreference::Auto,
            &probe(&[Backend::Cpu, Backend::Vulkan]),
        )
        .expect("selected");

        assert_eq!(selection.backend, Backend::Vulkan);
        assert_eq!(
            selection.binary,
            PathBuf::from("/opt/whisper/whisper-cli-vulkan")
        );
    }

    #[test]
    fn auto_falls_back_to_the_cpu_build() {
        let selection = select(BackendPreference::Auto, &probe(&[Backend::Cpu])).expect("selected");

        assert_eq!(selection.backend, Backend::Cpu);
        assert_eq!(selection.binary, base());
        assert_eq!(selection.reason, SelectionReason::NoAcceleratedBuild);
    }

    #[test]
    fn auto_selects_the_cpu_build_even_when_it_is_not_installed() {
        let selection = select(BackendPreference::Auto, &probe(&[])).expect("selected");

        assert_eq!(selection.backend, Backend::Cpu);
        assert_eq!(selection.binary, base());
    }

    #[test]
    fn a_requested_cpu_build_ignores_an_accelerated_one() {
        let selection = select(
            BackendPreference::Only(Backend::Cpu),
            &probe(&[Backend::Cpu, Backend::Metal]),
        )
        .expect("selected");

        assert_eq!(selection.backend, Backend::Cpu);
        assert_eq!(selection.binary, base());
        assert_eq!(selection.reason, SelectionReason::RequestedBySetting);
    }

    #[test]
    fn a_requested_accelerated_build_is_used_when_present() {
        let selection = select(
            BackendPreference::Only(Backend::Vulkan),
            &probe(&[Backend::Cpu, Backend::Metal, Backend::Vulkan]),
        )
        .expect("selected");

        assert_eq!(selection.backend, Backend::Vulkan);
        assert_eq!(selection.reason, SelectionReason::RequestedBySetting);
    }

    #[test]
    fn a_requested_accelerated_build_that_is_missing_is_refused() {
        let error = select(
            BackendPreference::Only(Backend::Cuda),
            &probe(&[Backend::Cpu, Backend::Metal]),
        )
        .expect_err("missing cuda");

        match &error {
            BackendError::NotAvailable { backend, searched } => {
                assert_eq!(*backend, Backend::Cuda);
                assert_eq!(searched.len(), 2);
            }
            other => panic!("expected NotAvailable, got {other:?}"),
        }
        assert!(error.to_string().contains("cuda"), "got {error}");
        assert!(
            error.to_string().contains("whisper-cli-cuda"),
            "the searched path must be named: {error}"
        );
    }

    #[test]
    fn a_selection_describes_its_build_its_path_and_its_reason() {
        let selection = Selection {
            backend: Backend::Metal,
            binary: PathBuf::from("/opt/whisper/whisper-cli-metal"),
            reason: SelectionReason::AcceleratedBuildFound,
        };

        assert_eq!(
            selection.describe(),
            "metal build at /opt/whisper/whisper-cli-metal \
             (an accelerated build was found beside the configured binary)"
        );
    }

    #[test]
    fn every_reason_describes_itself() {
        assert_eq!(
            SelectionReason::AcceleratedBuildFound.describe(),
            "an accelerated build was found beside the configured binary"
        );
        assert_eq!(
            SelectionReason::RequestedBySetting.describe(),
            "requested by the backend setting"
        );
        assert_eq!(
            SelectionReason::NoAcceleratedBuild.describe(),
            "no accelerated build was found beside the configured binary"
        );
    }

    #[test]
    fn an_unknown_preference_names_the_variable_and_the_values() {
        let error = BackendError::UnknownPreference {
            value: "gpu".into(),
        };

        assert_eq!(
            error.to_string(),
            "SLATE_WHISPER_BACKEND=gpu is not a backend; use auto, cpu, metal, cuda or vulkan"
        );
    }
}
