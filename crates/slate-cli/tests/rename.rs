//! `slate rename` end to end, on a temporary folder.
//!
//! The command consumes the plan `slate scan` writes, so the plan here is the same document
//! with the same `state_version` and rows, written by hand. No engine and no whisper binary
//! is involved: rename never reads audio, so a file with the right name is enough. Every run
//! gets its own `TTUCS_HOME` and `TTUCS_OFFLINE=1`, so nothing can reach the network.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

/// One row of a scan plan, as `slate scan --json` writes it.
fn row(path: &Path, filename: &str) -> serde_json::Value {
    serde_json::json!({
        "path": path.display().to_string(),
        "modified_ms": 1_700_000_000_000u64,
        "size": 4,
        "transcript": "door creak",
        "cat_id": "DOORCreak",
        "decision": "confident",
        "confidence": 0.71,
        "filename": filename,
        "keywords": ["Door", "Creak"],
        "error": null,
    })
}

/// Write a plan document and return its path.
fn write_plan(directory: &Path, rows: Vec<serde_json::Value>) -> PathBuf {
    let path = directory.join("plan.json");
    let document = serde_json::json!({
        "state_version": 2,
        "directory": directory.display().to_string(),
        "rows": rows,
    });
    std::fs::write(
        &path,
        serde_json::to_string_pretty(&document).expect("json"),
    )
    .expect("plan");
    path
}

/// A folder with two takes and a plan that renames both.
fn fixture() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().expect("temp dir");
    std::fs::write(dir.path().join("take-01.wav"), b"one").expect("write");
    std::fs::write(dir.path().join("take-02.wav"), b"two").expect("write");
    let plan = write_plan(
        dir.path(),
        vec![
            row(
                &dir.path().join("take-01.wav"),
                "DOORCreak_Door Creak_NONE_NONE.wav",
            ),
            row(
                &dir.path().join("take-02.wav"),
                "DOORCreak_Door Creak Slow_NONE_NONE.wav",
            ),
        ],
    );
    (dir, plan)
}

/// Run the built `slate` binary against a temporary home.
fn slate(args: &[&str]) -> Output {
    let home = tempfile::tempdir().expect("home");
    Command::new(env!("CARGO_BIN_EXE_slate"))
        .args(args)
        .env("TTUCS_HOME", home.path())
        .env("TTUCS_OFFLINE", "1")
        .env("SLATE_TTUCS_BIN", "definitely-not-a-real-binary-xyz")
        .output()
        .expect("run slate")
}

/// The journal a run wrote, if any.
fn journal(directory: &Path) -> Option<PathBuf> {
    std::fs::read_dir(directory)
        .expect("read dir")
        .flatten()
        .map(|entry| entry.path())
        .find(|path| {
            path.file_name()
                .is_some_and(|name| name.to_string_lossy().starts_with("slate-undo-"))
        })
}

#[test]
fn a_dry_run_prints_the_plan_and_moves_nothing() {
    let (dir, plan) = fixture();

    let output = slate(&[
        "rename",
        dir.path().to_str().expect("path"),
        "--plan",
        plan.to_str().expect("path"),
    ]);

    assert_eq!(
        output.status.code(),
        Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let text = String::from_utf8_lossy(&output.stdout);
    assert!(
        text.contains("take-01.wav -> DOORCreak_Door Creak_NONE_NONE.wav"),
        "stdout: {text}"
    );
    assert!(
        text.contains("dry run: 2 would be renamed"),
        "stdout: {text}"
    );
    assert!(dir.path().join("take-01.wav").is_file());
    assert!(dir.path().join("take-02.wav").is_file());
    assert!(!dir
        .path()
        .join("DOORCreak_Door Creak_NONE_NONE.wav")
        .exists());
    assert!(journal(dir.path()).is_none(), "a dry run writes no journal");
}

#[test]
fn apply_renames_and_writes_a_journal() {
    let (dir, plan) = fixture();

    let output = slate(&[
        "rename",
        dir.path().to_str().expect("path"),
        "--plan",
        plan.to_str().expect("path"),
        "--apply",
    ]);

    assert_eq!(
        output.status.code(),
        Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(dir
        .path()
        .join("DOORCreak_Door Creak_NONE_NONE.wav")
        .is_file());
    assert!(dir
        .path()
        .join("DOORCreak_Door Creak Slow_NONE_NONE.wav")
        .is_file());
    assert!(!dir.path().join("take-01.wav").exists());
    let journal = journal(dir.path()).expect("journal");
    let document: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&journal).expect("read")).expect("json");
    assert_eq!(document["version"], 1);
    assert_eq!(document["entries"].as_array().expect("entries").len(), 2);
    assert_eq!(document["entries"][0]["from"], "take-01.wav");
    assert_eq!(
        document["entries"][0]["to"],
        "DOORCreak_Door Creak_NONE_NONE.wav"
    );
}

#[test]
fn undo_restores_the_original_names() {
    let (dir, plan) = fixture();
    let applied = slate(&[
        "rename",
        dir.path().to_str().expect("path"),
        "--plan",
        plan.to_str().expect("path"),
        "--apply",
    ]);
    assert_eq!(applied.status.code(), Some(0));
    let journal = journal(dir.path()).expect("journal");

    let output = slate(&[
        "rename",
        dir.path().to_str().expect("path"),
        "--undo",
        journal.to_str().expect("path"),
    ]);

    assert_eq!(
        output.status.code(),
        Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(String::from_utf8_lossy(&output.stdout).contains("restored 2 files"));
    assert_eq!(
        std::fs::read(dir.path().join("take-01.wav")).expect("read"),
        b"one"
    );
    assert_eq!(
        std::fs::read(dir.path().join("take-02.wav")).expect("read"),
        b"two"
    );
    assert!(!dir
        .path()
        .join("DOORCreak_Door Creak_NONE_NONE.wav")
        .exists());
}

#[test]
fn a_blocked_row_exits_three_and_leaves_the_file() {
    let dir = tempfile::tempdir().expect("temp dir");
    std::fs::write(dir.path().join("take-01.wav"), b"one").expect("write");
    std::fs::write(dir.path().join("taken.wav"), b"keep").expect("write");
    let plan = write_plan(
        dir.path(),
        vec![row(&dir.path().join("take-01.wav"), "taken.wav")],
    );

    let output = slate(&[
        "rename",
        dir.path().to_str().expect("path"),
        "--plan",
        plan.to_str().expect("path"),
        "--apply",
    ]);

    assert_eq!(output.status.code(), Some(3));
    assert_eq!(
        std::fs::read(dir.path().join("taken.wav")).expect("read"),
        b"keep"
    );
    assert!(dir.path().join("take-01.wav").is_file());
}

#[test]
fn a_missing_plan_exits_one() {
    let dir = tempfile::tempdir().expect("temp dir");

    let output = slate(&[
        "rename",
        dir.path().to_str().expect("path"),
        "--plan",
        dir.path().join("absent.json").to_str().expect("path"),
    ]);

    assert_eq!(output.status.code(), Some(1));
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("no such plan file"),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn a_missing_directory_exits_one() {
    let (dir, plan) = fixture();

    let output = slate(&[
        "rename",
        dir.path().join("absent").to_str().expect("path"),
        "--plan",
        plan.to_str().expect("path"),
    ]);

    assert_eq!(output.status.code(), Some(1));
}

#[test]
fn undo_with_a_plan_exits_one() {
    let (dir, plan) = fixture();

    let output = slate(&[
        "rename",
        dir.path().to_str().expect("path"),
        "--plan",
        plan.to_str().expect("path"),
        "--undo",
        plan.to_str().expect("path"),
    ]);

    assert_eq!(output.status.code(), Some(1));
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("--undo takes no --plan"),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn a_missing_journal_exits_one() {
    let dir = tempfile::tempdir().expect("temp dir");

    let output = slate(&[
        "rename",
        dir.path().to_str().expect("path"),
        "--undo",
        dir.path().join("absent.json").to_str().expect("path"),
    ]);

    assert_eq!(output.status.code(), Some(1));
}

#[test]
fn copy_to_leaves_the_originals() {
    let (dir, plan) = fixture();
    let out = tempfile::tempdir().expect("out");

    let output = slate(&[
        "rename",
        dir.path().to_str().expect("path"),
        "--plan",
        plan.to_str().expect("path"),
        "--apply",
        "--copy-to",
        out.path().to_str().expect("path"),
    ]);

    assert_eq!(
        output.status.code(),
        Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(dir.path().join("take-01.wav").is_file());
    assert!(out
        .path()
        .join("DOORCreak_Door Creak_NONE_NONE.wav")
        .is_file());
    assert_eq!(
        std::fs::read(out.path().join("DOORCreak_Door Creak_NONE_NONE.wav")).expect("read"),
        b"one"
    );
    assert!(journal(dir.path()).is_none(), "a copy writes no journal");
}

#[test]
fn recursive_includes_a_subfolder() {
    let dir = tempfile::tempdir().expect("temp dir");
    std::fs::create_dir(dir.path().join("sub")).expect("mkdir");
    std::fs::write(dir.path().join("sub").join("take-01.wav"), b"one").expect("write");
    let plan = write_plan(
        dir.path(),
        vec![row(
            &dir.path().join("sub").join("take-01.wav"),
            "DOORCreak_Door Creak_NONE_NONE.wav",
        )],
    );
    let base = [
        "rename",
        dir.path().to_str().expect("path"),
        "--plan",
        plan.to_str().expect("path"),
        "--apply",
    ];

    let without = slate(&base);

    assert_eq!(without.status.code(), Some(3));
    assert!(dir.path().join("sub").join("take-01.wav").is_file());

    let mut with = base.to_vec();
    with.push("--recursive");
    let output = slate(&with);

    assert_eq!(
        output.status.code(),
        Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(dir
        .path()
        .join("sub")
        .join("DOORCreak_Door Creak_NONE_NONE.wav")
        .is_file());
}

#[test]
fn the_json_document_carries_every_row() {
    let (dir, plan) = fixture();

    let output = slate(&[
        "rename",
        dir.path().to_str().expect("path"),
        "--plan",
        plan.to_str().expect("path"),
        "--json",
    ]);

    assert_eq!(output.status.code(), Some(0));
    let document: serde_json::Value =
        serde_json::from_slice(&output.stdout).expect("json on stdout");
    assert_eq!(document["apply"], false);
    assert_eq!(document["actionable"], 2);
    assert_eq!(document["blocked"], 0);
    let rows = document["rows"].as_array().expect("rows");
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0]["skip"], serde_json::Value::Null);
    assert_eq!(
        rows[0]["to"],
        dir.path()
            .join("DOORCreak_Door Creak_NONE_NONE.wav")
            .display()
            .to_string()
    );
}

#[test]
fn the_json_apply_carries_the_journal() {
    let (dir, plan) = fixture();

    let output = slate(&[
        "rename",
        dir.path().to_str().expect("path"),
        "--plan",
        plan.to_str().expect("path"),
        "--apply",
        "--json",
    ]);

    assert_eq!(output.status.code(), Some(0));
    let document: serde_json::Value =
        serde_json::from_slice(&output.stdout).expect("json on stdout");
    assert_eq!(document["apply"], true);
    assert_eq!(document["renamed"], 2);
    assert_eq!(document["journals"].as_array().expect("journals").len(), 1);
}

#[test]
fn a_plan_from_a_future_version_exits_one() {
    let dir = tempfile::tempdir().expect("temp dir");
    let plan = dir.path().join("plan.json");
    std::fs::write(&plan, br#"{"state_version":3,"rows":[]}"#).expect("write");

    let output = slate(&[
        "rename",
        dir.path().to_str().expect("path"),
        "--plan",
        plan.to_str().expect("path"),
    ]);

    assert_eq!(output.status.code(), Some(1));
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("state_version 3"),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn the_help_documents_every_exit_code() {
    let output = slate(&["rename", "--help"]);

    assert_eq!(output.status.code(), Some(0));
    let text = String::from_utf8_lossy(&output.stdout);
    for expected in [
        "Exit codes",
        "| 0 | every row was renamed, copied, or would be |",
        "| 1 | user error",
        "| 2 | never returned by this command",
        "| 3 | at least one row was skipped, blocked or failed |",
    ] {
        assert!(text.contains(expected), "help is missing {expected:?}");
    }
}
