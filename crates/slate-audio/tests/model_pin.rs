//! The Silero ONNX pin in `models/manifest.toml` is present and well formed.
//!
//! The model itself is never committed, so the pin is the only thing a reviewer can check
//! without a download. This test reads the committed manifest as text rather than through a
//! TOML parser, because `slate-audio` does not depend on one and the pin is four lines.

const MANIFEST: &str = include_str!("../../../models/manifest.toml");

/// The lines of one `[[table]]` block, trimmed, without the header.
fn table(name: &str) -> Vec<&'static str> {
    let header = format!("[[{name}]]");
    let mut block = Vec::new();
    let mut inside = false;
    for line in MANIFEST.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("[[") {
            if inside {
                break;
            }
            inside = trimmed == header;
            continue;
        }
        if inside {
            if trimmed.is_empty() {
                break;
            }
            block.push(trimmed);
        }
    }
    block
}

/// The quoted value of `key` in a block.
fn field<'a>(block: &[&'a str], key: &str) -> Option<&'a str> {
    block.iter().find_map(|line| {
        let (name, value) = line.split_once('=')?;
        if name.trim() != key {
            return None;
        }
        Some(value.trim().trim_matches('"'))
    })
}

fn silero() -> Vec<&'static str> {
    let block = table("silero_model");
    assert!(
        !block.is_empty(),
        "models/manifest.toml pins no silero_model"
    );
    block
}

#[test]
fn the_manifest_pins_the_silero_onnx_model() {
    let block = silero();

    assert_eq!(field(&block, "name"), Some("silero_vad.onnx"));
}

#[test]
fn the_silero_pin_carries_a_lower_case_sha256() {
    let block = silero();
    let Some(sha256) = field(&block, "sha256") else {
        panic!("the silero pin has no sha256");
    };

    assert_eq!(sha256.len(), 64, "got {sha256:?}");
    assert!(
        sha256
            .chars()
            .all(|c| c.is_ascii_digit() || ('a'..='f').contains(&c)),
        "got {sha256:?}"
    );
}

#[test]
fn the_silero_pin_fetches_over_https_from_the_upstream_release() {
    let block = silero();
    let Some(url) = field(&block, "url") else {
        panic!("the silero pin has no url");
    };

    assert!(url.starts_with("https://"), "got {url:?}");
    assert!(url.ends_with("silero_vad.onnx"), "got {url:?}");
}

#[test]
fn the_silero_pin_names_the_upstream_version() {
    let block = silero();

    assert_eq!(field(&block, "version"), Some("v5.1.2"));
}

#[test]
fn the_manifest_pins_exactly_one_silero_model() {
    let headers = MANIFEST
        .lines()
        .filter(|line| line.trim() == "[[silero_model]]")
        .count();

    assert_eq!(headers, 1);
}
