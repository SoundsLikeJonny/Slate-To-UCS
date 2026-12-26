//! `cargo xtask fetch-whisper` and `cargo xtask fetch-model`: fetch the pinned ASR artefacts.
//!
//! The whisper.cpp binary and the GGML models are release assets, not source. They are
//! downloaded once, checked against the SHA-256 pinned in `models/manifest.toml`, and only
//! then moved into the gitignored `models/` directory. `TTUCS_OFFLINE=1` refuses the fetch
//! before any network call, so an offline machine never reaches out.

use std::path::{Path, PathBuf};

use serde::Deserialize;

use crate::fetch_reaper_sdk::{download_with_timeout, sha256_hex};
use crate::repo_root;

/// Where the pins live, relative to this repository.
pub const MANIFEST: &str = "models/manifest.toml";

/// Where fetched artefacts are written, relative to this repository.
pub const MODELS_DIR: &str = "models";

/// The environment variable that forbids every network call.
pub const OFFLINE_ENV: &str = "TTUCS_OFFLINE";

/// The manifest format this task understands.
pub const SCHEMA_VERSION: u32 = 1;

/// How long one download may take, in seconds; a model is 488 MB on a slow link.
pub const DOWNLOAD_TIMEOUT_SECONDS: u32 = 1800;

/// One pinned artefact in `models/manifest.toml`.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Pin {
    /// The plain file name written under `models/`.
    pub name: String,
    /// The upstream release or revision the pin was taken from.
    pub version: String,
    /// The URL the bytes come from.
    pub url: String,
    /// The lower-case hex SHA-256 the bytes must have.
    pub sha256: String,
    /// The operating system a binary is built for; absent for a model.
    #[serde(default)]
    pub os: Option<String>,
    /// The architecture a binary is built for; absent for a model.
    #[serde(default)]
    pub arch: Option<String>,
}

/// The whole manifest.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    /// The manifest format version.
    pub schema_version: u32,
    /// The whisper.cpp release archives.
    #[serde(default)]
    pub whisper_binary: Vec<Pin>,
    /// The whisper GGML models.
    #[serde(default)]
    pub whisper_model: Vec<Pin>,
    /// The Silero VAD ONNX model.
    #[serde(default)]
    pub silero_model: Vec<Pin>,
}

/// The host a binary pin is selected for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Platform {
    /// The operating system, as `std::env::consts::OS` spells it.
    pub os: &'static str,
    /// The architecture, as `std::env::consts::ARCH` spells it.
    pub arch: &'static str,
}

impl Platform {
    /// The platform this binary was built for.
    #[must_use]
    pub fn host() -> Self {
        Self {
            os: std::env::consts::OS,
            arch: std::env::consts::ARCH,
        }
    }
}

/// Run `fetch-whisper`.
///
/// # Errors
///
/// Returns a message when the manifest is unreadable, the host has no pin, offline mode is
/// on, a download fails, or a hash does not match.
pub fn run_whisper(_args: &[String]) -> Result<(), String> {
    fetch_whisper_in(&repo_root(), is_offline(), Platform::host(), &|url| {
        download(url)
    })
}

/// Run `fetch-model`.
///
/// # Errors
///
/// Returns a message when the manifest is unreadable, offline mode is on, a download fails,
/// or a hash does not match.
pub fn run_model(_args: &[String]) -> Result<(), String> {
    fetch_model_in(&repo_root(), is_offline(), &|url| download(url))
}

/// Fetch the whisper.cpp binary pinned for `platform`.
///
/// # Errors
///
/// Returns a message when the manifest is unreadable, no pin matches `platform`, offline
/// mode is on, a download fails, or a hash does not match.
pub fn fetch_whisper_in(
    root: &Path,
    offline: bool,
    platform: Platform,
    downloader: &dyn Fn(&str) -> Result<Vec<u8>, String>,
) -> Result<(), String> {
    let manifest = load_manifest(root)?;
    let pin = select_binary(&manifest, platform).ok_or_else(|| {
        format!(
            "{MANIFEST}: no whisper.cpp binary is pinned for {} {}; add one before fetching",
            platform.os, platform.arch
        )
    })?;
    fetch_pins_in(root, std::slice::from_ref(pin), offline, downloader)
}

/// Fetch every whisper model the manifest pins.
///
/// # Errors
///
/// Returns a message when the manifest is unreadable or pins no model, offline mode is on, a
/// download fails, or a hash does not match.
pub fn fetch_model_in(
    root: &Path,
    offline: bool,
    downloader: &dyn Fn(&str) -> Result<Vec<u8>, String>,
) -> Result<(), String> {
    let manifest = load_manifest(root)?;
    if manifest.whisper_model.is_empty() {
        return Err(format!("{MANIFEST}: no whisper model is pinned"));
    }
    fetch_pins_in(root, &manifest.whisper_model, offline, downloader)
}

/// Fetch every pin into `root/models`, verifying each hash before it is moved into place.
///
/// A file already present with the pinned hash is left alone, so a second run downloads
/// nothing. The downloader is a parameter so the tests can prove the hash gate, the offline
/// refusal and the write without a network call.
///
/// # Errors
///
/// Returns a message when offline mode is on, a download fails, a hash does not match, or a
/// write fails.
pub fn fetch_pins_in(
    root: &Path,
    pins: &[Pin],
    offline: bool,
    downloader: &dyn Fn(&str) -> Result<Vec<u8>, String>,
) -> Result<(), String> {
    if offline {
        return Err(format!(
            "{OFFLINE_ENV} is set, so nothing is downloaded; unset it to fetch the pinned artefacts"
        ));
    }

    let dir = root.join(MODELS_DIR);
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;

    for pin in pins {
        let path = destination(&dir, &pin.name)?;
        if is_present(&path, &pin.sha256) {
            println!("{}: already present, sha256 {}", pin.name, pin.sha256);
            continue;
        }
        let bytes = downloader(&pin.url)?;
        verify_and_place(&dir, pin, &bytes)?;
    }
    Ok(())
}

/// Write `bytes` to a temporary path, check the pinned hash, then move it into place.
///
/// The temporary file is removed on a mismatch or a failed rename, so a refused artefact
/// never reaches its final name and never lingers as a partial download.
///
/// # Errors
///
/// Returns a message when the name is not a plain file name, a write fails, the hash does not
/// match, or the rename fails.
pub fn verify_and_place(dir: &Path, pin: &Pin, bytes: &[u8]) -> Result<PathBuf, String> {
    let path = destination(dir, &pin.name)?;
    let temp = dir.join(format!("{}.part", pin.name));
    std::fs::write(&temp, bytes).map_err(|e| format!("{}: {e}", temp.display()))?;

    let actual = sha256_hex(bytes);
    if actual != pin.sha256 {
        let _ = std::fs::remove_file(&temp);
        return Err(format!(
            "{}: sha256 {actual} does not match the pinned {}; the upstream file changed, \
             so review it before updating {MANIFEST}",
            pin.name, pin.sha256
        ));
    }

    if path.is_file() {
        std::fs::remove_file(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    }
    if let Err(error) = std::fs::rename(&temp, &path) {
        let _ = std::fs::remove_file(&temp);
        return Err(format!("{}: {error}", path.display()));
    }
    println!("{}: {} bytes, sha256 {actual}", pin.name, bytes.len());
    Ok(path)
}

/// The path a pin is written to, refusing a name that would escape `models/`.
///
/// # Errors
///
/// Returns a message when `name` is empty, a dot entry, or contains a separator or a colon.
pub fn destination(dir: &Path, name: &str) -> Result<PathBuf, String> {
    if !is_plain_name(name) {
        return Err(format!("{name}: a pinned name must be a plain file name"));
    }
    Ok(dir.join(name))
}

/// Whether `name` is a plain file name with no directory component.
#[must_use]
pub fn is_plain_name(name: &str) -> bool {
    !name.is_empty()
        && name != "."
        && name != ".."
        && !name.contains(['/', '\\', ':'])
        && !name.contains('\0')
}

/// Whether `text` is a lower-case hex SHA-256.
#[must_use]
pub fn is_sha256_hex(text: &str) -> bool {
    text.len() == 64
        && text
            .chars()
            .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
}

/// Whether `TTUCS_OFFLINE` forbids the network.
///
/// Any value other than an empty string or `0` counts as offline, so a typo fails closed
/// rather than quietly downloading.
#[must_use]
pub fn offline_from(value: Option<&str>) -> bool {
    match value {
        None => false,
        Some(text) => {
            let text = text.trim();
            !text.is_empty() && text != "0"
        }
    }
}

/// Whether the environment forbids the network.
#[must_use]
pub fn is_offline() -> bool {
    offline_from(std::env::var(OFFLINE_ENV).ok().as_deref())
}

/// The binary pin for `platform`, if the manifest has one.
#[must_use]
pub fn select_binary(manifest: &Manifest, platform: Platform) -> Option<&Pin> {
    manifest.whisper_binary.iter().find(|pin| {
        pin.os.as_deref() == Some(platform.os) && pin.arch.as_deref() == Some(platform.arch)
    })
}

/// Read and validate `root/models/manifest.toml`.
///
/// # Errors
///
/// Returns a message when the file is unreadable or does not parse.
pub fn load_manifest(root: &Path) -> Result<Manifest, String> {
    let path = root.join(MANIFEST);
    let text = std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    parse_manifest(&text)
}

/// Parse and validate a manifest.
///
/// # Errors
///
/// Returns a message when the TOML does not parse, the schema version is not supported, or a
/// pin has a malformed hash, a non-plain name, or an empty URL or version.
pub fn parse_manifest(text: &str) -> Result<Manifest, String> {
    let manifest: Manifest = toml::from_str(text).map_err(|e| format!("{MANIFEST}: {e}"))?;
    if manifest.schema_version != SCHEMA_VERSION {
        return Err(format!(
            "{MANIFEST}: schema_version {} is not the supported {SCHEMA_VERSION}",
            manifest.schema_version
        ));
    }
    for pin in manifest
        .whisper_binary
        .iter()
        .chain(&manifest.whisper_model)
        .chain(&manifest.silero_model)
    {
        validate_pin(pin)?;
    }
    Ok(manifest)
}

/// Check one pin before anything is downloaded for it.
///
/// # Errors
///
/// Returns a message when the hash is not lower-case hex SHA-256, the name is not plain, or
/// the URL or version is empty.
pub fn validate_pin(pin: &Pin) -> Result<(), String> {
    if !is_sha256_hex(&pin.sha256) {
        return Err(format!(
            "{}: sha256 must be 64 lower-case hex characters, got {:?}",
            pin.name, pin.sha256
        ));
    }
    if !is_plain_name(&pin.name) {
        return Err(format!(
            "{}: a pinned name must be a plain file name",
            pin.name
        ));
    }
    if pin.url.is_empty() {
        return Err(format!("{}: url is empty", pin.name));
    }
    if pin.version.is_empty() {
        return Err(format!("{}: version is empty", pin.name));
    }
    Ok(())
}

/// Whether `path` already holds the pinned bytes.
fn is_present(path: &Path, expected: &str) -> bool {
    std::fs::read(path).is_ok_and(|bytes| sha256_hex(&bytes) == expected)
}

/// Download a URL into memory, allowing for a large artefact.
fn download(url: &str) -> Result<Vec<u8>, String> {
    download_with_timeout(url, DOWNLOAD_TIMEOUT_SECONDS)
}

#[cfg(test)]
mod tests {
    use super::*;

    const COMMITTED: &str = include_str!("../../../models/manifest.toml");

    fn pin(name: &str, body: &[u8]) -> Pin {
        Pin {
            name: name.to_string(),
            version: "test".to_string(),
            url: format!("https://example.invalid/{name}"),
            sha256: sha256_hex(body),
            os: None,
            arch: None,
        }
    }

    fn manifest_text() -> String {
        format!(
            "schema_version = 1\n\
             [[whisper_binary]]\n\
             name = \"whisper-bin-x64.zip\"\n\
             version = \"b1\"\n\
             os = \"windows\"\n\
             arch = \"x86_64\"\n\
             url = \"https://example.invalid/whisper-bin-x64.zip\"\n\
             sha256 = \"{}\"\n\
             [[whisper_model]]\n\
             name = \"ggml-base.en.bin\"\n\
             version = \"r1\"\n\
             url = \"https://example.invalid/ggml-base.en.bin\"\n\
             sha256 = \"{}\"\n",
            sha256_hex(b"binary"),
            sha256_hex(b"model")
        )
    }

    fn write_manifest(root: &Path, text: &str) {
        let path = root.join(MANIFEST);
        std::fs::create_dir_all(path.parent().expect("parent")).expect("dirs");
        std::fs::write(path, text).expect("write");
    }

    #[test]
    fn a_matching_hash_is_moved_into_place() {
        let dir = tempfile::tempdir().expect("temp dir");
        let body = b"model".to_vec();
        let pin = pin("ggml-base.en.bin", &body);
        let downloader = |_url: &str| Ok(body.clone());

        fetch_pins_in(dir.path(), std::slice::from_ref(&pin), false, &downloader).expect("fetched");

        let written =
            std::fs::read(dir.path().join(MODELS_DIR).join("ggml-base.en.bin")).expect("read back");
        assert_eq!(written, body);
        assert!(
            !dir.path()
                .join(MODELS_DIR)
                .join("ggml-base.en.bin.part")
                .exists(),
            "the temporary file must be gone"
        );
    }

    #[test]
    fn a_mismatched_hash_is_refused_and_the_download_deleted() {
        let dir = tempfile::tempdir().expect("temp dir");
        let pin = pin("ggml-base.en.bin", b"original");
        let downloader = |_url: &str| Ok(b"tampered".to_vec());

        let error = fetch_pins_in(dir.path(), std::slice::from_ref(&pin), false, &downloader)
            .expect_err("hash mismatch");

        assert!(error.contains("does not match the pinned"), "got {error}");
        assert!(
            error.contains(&sha256_hex(b"tampered")),
            "the actual digest must be named: {error}"
        );
        assert!(
            error.contains(&pin.sha256),
            "the expected digest must be named: {error}"
        );
        assert!(!dir
            .path()
            .join(MODELS_DIR)
            .join("ggml-base.en.bin")
            .exists());
        assert!(
            !dir.path()
                .join(MODELS_DIR)
                .join("ggml-base.en.bin.part")
                .exists(),
            "a refused download must not be left behind"
        );
    }

    #[test]
    fn offline_refuses_before_any_download() {
        let dir = tempfile::tempdir().expect("temp dir");
        let pin = pin("ggml-base.en.bin", b"model");
        let calls = std::cell::Cell::new(0_u32);
        let downloader = |_url: &str| {
            calls.set(calls.get() + 1);
            Ok(Vec::new())
        };

        let error = fetch_pins_in(dir.path(), std::slice::from_ref(&pin), true, &downloader)
            .expect_err("offline");

        assert!(error.contains(OFFLINE_ENV), "got {error}");
        assert_eq!(calls.get(), 0, "offline must not attempt a download");
        assert!(
            !dir.path().join(MODELS_DIR).exists(),
            "offline must not touch the filesystem"
        );
    }

    #[test]
    fn offline_from_treats_one_as_offline() {
        assert!(offline_from(Some("1")));
        assert!(offline_from(Some(" 1 ")));
        assert!(offline_from(Some("true")));
    }

    #[test]
    fn offline_from_treats_zero_and_absent_as_online() {
        assert!(!offline_from(None));
        assert!(!offline_from(Some("0")));
        assert!(!offline_from(Some("")));
    }

    #[test]
    fn a_download_failure_is_reported() {
        let dir = tempfile::tempdir().expect("temp dir");
        let pin = pin("ggml-base.en.bin", b"model");
        let downloader = |url: &str| Err(format!("{url}: offline"));

        let error = fetch_pins_in(dir.path(), std::slice::from_ref(&pin), false, &downloader)
            .expect_err("download failed");

        assert!(error.contains("offline"), "got {error}");
    }

    #[test]
    fn an_already_present_file_is_not_downloaded_again() {
        let dir = tempfile::tempdir().expect("temp dir");
        let body = b"model".to_vec();
        let pin = pin("ggml-base.en.bin", &body);
        let models = dir.path().join(MODELS_DIR);
        std::fs::create_dir_all(&models).expect("dirs");
        std::fs::write(models.join("ggml-base.en.bin"), &body).expect("write");
        let calls = std::cell::Cell::new(0_u32);
        let downloader = |_url: &str| {
            calls.set(calls.get() + 1);
            Ok(Vec::new())
        };

        fetch_pins_in(dir.path(), std::slice::from_ref(&pin), false, &downloader).expect("present");

        assert_eq!(calls.get(), 0, "a verified file must not be fetched again");
    }

    #[test]
    fn an_existing_file_with_the_wrong_bytes_is_replaced() {
        let dir = tempfile::tempdir().expect("temp dir");
        let body = b"model".to_vec();
        let pin = pin("ggml-base.en.bin", &body);
        let models = dir.path().join(MODELS_DIR);
        std::fs::create_dir_all(&models).expect("dirs");
        std::fs::write(models.join("ggml-base.en.bin"), b"stale").expect("write");
        let downloader = |_url: &str| Ok(body.clone());

        fetch_pins_in(dir.path(), std::slice::from_ref(&pin), false, &downloader)
            .expect("replaced");

        let written = std::fs::read(models.join("ggml-base.en.bin")).expect("read back");
        assert_eq!(written, body);
    }

    #[test]
    fn a_rename_failure_removes_the_temporary_file() {
        let dir = tempfile::tempdir().expect("temp dir");
        let body = b"model".to_vec();
        let pin = pin("ggml-base.en.bin", &body);
        std::fs::create_dir_all(dir.path().join("ggml-base.en.bin")).expect("blocking dir");

        let error = verify_and_place(dir.path(), &pin, &body).expect_err("rename blocked");

        assert!(error.contains("ggml-base.en.bin"), "got {error}");
        assert!(
            !dir.path().join("ggml-base.en.bin.part").exists(),
            "a failed rename must not leave the temporary file"
        );
    }

    #[test]
    fn destination_refuses_a_name_that_escapes_models() {
        let dir = Path::new("models");

        for name in ["", ".", "..", "../evil.bin", "a/b", "a\\b", "C:evil.bin"] {
            let error = destination(dir, name).expect_err("refused");

            assert!(error.contains("plain file name"), "{name}: got {error}");
        }
    }

    #[test]
    fn destination_accepts_a_plain_name() {
        let path = destination(Path::new("models"), "ggml-base.en.bin").expect("plain");

        assert_eq!(path, Path::new("models").join("ggml-base.en.bin"));
    }

    #[test]
    fn is_sha256_hex_accepts_lower_case_hex() {
        assert!(is_sha256_hex(&sha256_hex(b"abc")));
    }

    #[test]
    fn is_sha256_hex_rejects_upper_case_and_a_short_digest() {
        assert!(!is_sha256_hex(
            "BA7816BF8F01CFEA414140DE5DAE2223B00361A396177A9CB410FF61F20015AD"
        ));
        assert!(!is_sha256_hex("abc"));
        assert!(!is_sha256_hex(""));
    }

    #[test]
    fn parse_manifest_reads_the_committed_pins() {
        let manifest = parse_manifest(COMMITTED).expect("committed manifest parses");

        assert_eq!(manifest.schema_version, SCHEMA_VERSION);
        let binaries: Vec<&str> = manifest
            .whisper_binary
            .iter()
            .map(|pin| pin.name.as_str())
            .collect();
        assert_eq!(
            binaries,
            vec!["whisper-bin-x64.zip", "whisper-bin-ubuntu-x64.tar.gz"]
        );
        let models: Vec<&str> = manifest
            .whisper_model
            .iter()
            .map(|pin| pin.name.as_str())
            .collect();
        assert_eq!(models, vec!["ggml-base.en.bin", "ggml-small.en.bin"]);
    }

    #[test]
    fn the_committed_pins_are_well_formed() {
        let manifest = parse_manifest(COMMITTED).expect("committed manifest parses");

        for pin in manifest
            .whisper_binary
            .iter()
            .chain(&manifest.whisper_model)
            .chain(&manifest.silero_model)
        {
            assert!(is_sha256_hex(&pin.sha256), "{}: bad hash", pin.name);
            assert!(pin.url.starts_with("https://"), "{}: not https", pin.name);
            assert!(!pin.version.is_empty(), "{}: no version", pin.name);
        }
    }

    #[test]
    fn parse_manifest_refuses_an_unknown_schema_version() {
        let text = manifest_text().replace("schema_version = 1", "schema_version = 2");

        let error = parse_manifest(&text).expect_err("schema version");

        assert!(error.contains("schema_version 2"), "got {error}");
    }

    #[test]
    fn parse_manifest_refuses_an_unknown_field() {
        let text = format!("{}\nsurprise = 1\n", manifest_text());

        let error = parse_manifest(&text).expect_err("unknown field");

        assert!(error.contains("surprise"), "got {error}");
    }

    #[test]
    fn parse_manifest_refuses_a_malformed_hash() {
        let text = manifest_text().replace(&sha256_hex(b"model"), "not-a-hash");

        let error = parse_manifest(&text).expect_err("malformed hash");

        assert!(error.contains("64 lower-case hex"), "got {error}");
    }

    #[test]
    fn parse_manifest_refuses_a_name_with_a_separator() {
        let text = manifest_text().replace("name = \"ggml-base.en.bin\"", "name = \"../x.bin\"");

        let error = parse_manifest(&text).expect_err("separator");

        assert!(error.contains("plain file name"), "got {error}");
    }

    #[test]
    fn parse_manifest_refuses_an_empty_url() {
        let text = manifest_text().replace(
            "url = \"https://example.invalid/ggml-base.en.bin\"",
            "url = \"\"",
        );

        let error = parse_manifest(&text).expect_err("empty url");

        assert!(error.contains("url is empty"), "got {error}");
    }

    #[test]
    fn parse_manifest_refuses_an_empty_version() {
        let text = manifest_text().replace("version = \"r1\"", "version = \"\"");

        let error = parse_manifest(&text).expect_err("empty version");

        assert!(error.contains("version is empty"), "got {error}");
    }

    #[test]
    fn load_manifest_reports_a_missing_file() {
        let dir = tempfile::tempdir().expect("temp dir");

        let error = load_manifest(dir.path()).expect_err("missing manifest");

        assert!(error.contains("manifest.toml"), "got {error}");
    }

    #[test]
    fn select_binary_picks_the_pinned_platform() {
        let manifest = parse_manifest(&manifest_text()).expect("parses");
        let platform = Platform {
            os: "windows",
            arch: "x86_64",
        };

        let pin = select_binary(&manifest, platform).expect("pinned");

        assert_eq!(pin.name, "whisper-bin-x64.zip");
    }

    #[test]
    fn select_binary_returns_none_for_an_unpinned_platform() {
        let manifest = parse_manifest(&manifest_text()).expect("parses");
        let platform = Platform {
            os: "macos",
            arch: "aarch64",
        };

        assert!(select_binary(&manifest, platform).is_none());
    }

    #[test]
    fn fetch_whisper_in_writes_the_pinned_binary() {
        let dir = tempfile::tempdir().expect("temp dir");
        write_manifest(dir.path(), &manifest_text());
        let downloader = |_url: &str| Ok(b"binary".to_vec());
        let platform = Platform {
            os: "windows",
            arch: "x86_64",
        };

        fetch_whisper_in(dir.path(), false, platform, &downloader).expect("fetched");

        let written = std::fs::read(dir.path().join(MODELS_DIR).join("whisper-bin-x64.zip"))
            .expect("read back");
        assert_eq!(written, b"binary");
    }

    #[test]
    fn fetch_whisper_in_refuses_an_unpinned_platform() {
        let dir = tempfile::tempdir().expect("temp dir");
        write_manifest(dir.path(), &manifest_text());
        let downloader = |_url: &str| Ok(Vec::new());
        let platform = Platform {
            os: "macos",
            arch: "aarch64",
        };

        let error = fetch_whisper_in(dir.path(), false, platform, &downloader)
            .expect_err("unpinned platform");

        assert!(error.contains("macos aarch64"), "got {error}");
    }

    #[test]
    fn fetch_whisper_in_refuses_when_offline() {
        let dir = tempfile::tempdir().expect("temp dir");
        write_manifest(dir.path(), &manifest_text());
        let calls = std::cell::Cell::new(0_u32);
        let downloader = |_url: &str| {
            calls.set(calls.get() + 1);
            Ok(Vec::new())
        };
        let platform = Platform {
            os: "windows",
            arch: "x86_64",
        };

        let error = fetch_whisper_in(dir.path(), true, platform, &downloader).expect_err("offline");

        assert!(error.contains(OFFLINE_ENV), "got {error}");
        assert_eq!(calls.get(), 0);
    }

    #[test]
    fn fetch_model_in_writes_every_pinned_model() {
        let dir = tempfile::tempdir().expect("temp dir");
        write_manifest(dir.path(), &manifest_text());
        let downloader = |_url: &str| Ok(b"model".to_vec());

        fetch_model_in(dir.path(), false, &downloader).expect("fetched");

        let written =
            std::fs::read(dir.path().join(MODELS_DIR).join("ggml-base.en.bin")).expect("read back");
        assert_eq!(written, b"model");
    }

    #[test]
    fn fetch_model_in_refuses_a_manifest_without_models() {
        let dir = tempfile::tempdir().expect("temp dir");
        write_manifest(dir.path(), "schema_version = 1\n");
        let downloader = |_url: &str| Ok(Vec::new());

        let error = fetch_model_in(dir.path(), false, &downloader).expect_err("no models");

        assert!(error.contains("no whisper model is pinned"), "got {error}");
    }
}
