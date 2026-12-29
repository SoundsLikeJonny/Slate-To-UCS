//! `slate scan` end to end, with a fake whisper binary and a stub engine.
//!
//! The real whisper model and the real `ttucs serve` are never installed for a test, so the
//! binary is run against a shell script that writes a fixed transcript and a loopback server
//! that answers `/health` and `/predict` on a port the operating system picks. The stub
//! writes its own `serve.json` into a temporary `TTUCS_HOME`, which is how the launcher
//! finds it, so no test touches a fixed port or the developer's real endpoint file.

#![allow(clippy::unwrap_used, clippy::expect_used)]

#[cfg(unix)]
use std::io::{Read, Write};
#[cfg(unix)]
use std::net::TcpListener;
#[cfg(unix)]
use std::path::{Path, PathBuf};
#[cfg(unix)]
use std::process::{Command, Output, Stdio};
#[cfg(unix)]
use std::thread::JoinHandle;

#[cfg(unix)]
use slate_audio::{encode_pcm16, AudioBuffer};

/// The transcript the fake whisper writes, whatever the audio contains.
#[cfg(unix)]
const TRANSCRIPT: &str = "door creak";

/// Write a 16 kHz mono WAV of silence.
#[cfg(unix)]
fn write_wav(path: &Path, frames: usize) {
    let buffer = AudioBuffer::new(16_000, 1, vec![0.0; frames]).expect("buffer");
    std::fs::write(path, encode_pcm16(&buffer)).expect("wav");
}

/// Write an executable shell script that stands in for whisper.
///
/// The bytes are written by a child `sh`, not by this process: a write descriptor held here
/// would be inherited by any fork another test thread makes, and `execve` then fails with
/// `ETXTBSY` on the script it is about to run.
#[cfg(unix)]
fn fake_whisper(directory: &Path, body: &str) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;

    let path = directory.join("fake-whisper.sh");
    let mut child = Command::new("sh")
        .args(["-c", "cat > \"$1\"", "sh"])
        .arg(&path)
        .stdin(Stdio::piped())
        .spawn()
        .expect("spawn sh");
    child
        .stdin
        .as_mut()
        .expect("stdin")
        .write_all(format!("#!/bin/sh\n{body}\n").as_bytes())
        .expect("write script");
    assert!(child.wait().expect("wait").success(), "sh could not write");
    let mut permissions = std::fs::metadata(&path).expect("stat").permissions();
    permissions.set_mode(0o755);
    std::fs::set_permissions(&path, permissions).expect("chmod");
    path
}

/// The shell fragment that finds the `-of` base whisper was told to write to.
#[cfg(unix)]
const OUTPUT_BASE: &str = "base=''\n\
     prev=''\n\
     for argument in \"$@\"; do\n\
       if [ \"$prev\" = '-of' ]; then base=\"$argument\"; fi\n\
       prev=\"$argument\"\n\
     done\n";

/// A whisper that writes [`TRANSCRIPT`] where it was told to.
#[cfg(unix)]
fn working_whisper(directory: &Path) -> PathBuf {
    let write = format!(
        "printf '%s' '{{\"transcription\":[{{\"offsets\":{{\"from\":0,\"to\":900}},\
         \"text\":\" {TRANSCRIPT}\"}}]}}' > \"$base.json\""
    );
    fake_whisper(directory, &format!("{OUTPUT_BASE}{write}"))
}

/// A whisper that fails, so a resumed run that re-transcribes anything exits three.
#[cfg(unix)]
fn broken_whisper(directory: &Path) -> PathBuf {
    fake_whisper(directory, "exit 3")
}

/// The `/health` document the stub answers with.
#[cfg(unix)]
fn health_json() -> String {
    serde_json::json!({
        "schema_version": 1,
        "status": "ok",
        "warm": true,
        "ttucs_version": "0.3.0",
        "ucs_version": "8.2.1",
        "model": {"name": "bow", "version": "0.2.0"},
        "offline": true,
        "unknown_threshold": 0.4,
        "category_threshold": 0.4,
    })
    .to_string()
}

/// The `/predict` envelope the stub answers with, one prediction per text.
#[cfg(unix)]
fn predict_json(body: &str) -> String {
    let request: serde_json::Value = serde_json::from_str(body).expect("predict body");
    let texts = request["texts"].as_array().expect("texts");
    let predictions: Vec<serde_json::Value> = texts
        .iter()
        .map(|text| {
            serde_json::json!({
                "text": text,
                "description": text,
                "cat_id": "DOORCreak",
                "category": "DOORS",
                "subcategory": "CREAK",
                "cat_short": "Creak",
                "category_full": "DOORS-CREAK",
                "confidence": 0.71,
                "category_confidence": 0.88,
                "decision": "confident",
                "fx_name": "Door Creak",
                "keywords": ["Door", "Creak"],
                "filename": "DOORCreak_Door Creak_NONE_NONE",
            })
        })
        .collect();
    serde_json::json!({"schema_version": 1, "predictions": predictions}).to_string()
}

/// Read one request: the request line and the body.
#[cfg(unix)]
fn read_request(stream: &mut std::net::TcpStream) -> (String, String) {
    let mut raw: Vec<u8> = Vec::new();
    let mut buffer = [0u8; 4096];
    loop {
        let read = stream.read(&mut buffer).unwrap_or(0);
        if read == 0 {
            return (String::new(), String::new());
        }
        raw.extend_from_slice(&buffer[..read]);
        let Some(split) = raw.windows(4).position(|window| window == b"\r\n\r\n") else {
            continue;
        };
        let head = String::from_utf8_lossy(&raw[..split]).to_string();
        let length = head
            .lines()
            .filter_map(|line| line.split_once(':'))
            .find(|(name, _)| name.eq_ignore_ascii_case("content-length"))
            .and_then(|(_, value)| value.trim().parse::<usize>().ok())
            .unwrap_or(0);
        while raw.len() < split + 4 + length {
            let read = stream.read(&mut buffer).unwrap_or(0);
            if read == 0 {
                break;
            }
            raw.extend_from_slice(&buffer[..read]);
        }
        let body = String::from_utf8_lossy(&raw[split + 4..]).to_string();
        let line = head.lines().next().unwrap_or_default().to_string();
        return (line, body);
    }
}

/// Start a stub engine that answers `requests` connections, and write its endpoint file.
#[cfg(unix)]
fn start_stub(home: &Path, requests: usize) -> JoinHandle<()> {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().expect("addr").port();
    let endpoint = serde_json::json!({
        "schema_version": 1,
        "host": "127.0.0.1",
        "port": port,
        "token": "test-token",
        "pid": std::process::id(),
        "started": "2026-01-01T00:00:00Z",
        "ttucs_version": "0.3.0",
    });
    std::fs::write(home.join("serve.json"), endpoint.to_string()).expect("endpoint file");

    std::thread::spawn(move || {
        for _ in 0..requests {
            let Ok((mut stream, _)) = listener.accept() else {
                return;
            };
            let (line, body) = read_request(&mut stream);
            let response = if line.starts_with("GET /health") {
                health_json()
            } else if line.starts_with("POST /predict") {
                predict_json(&body)
            } else {
                "{}".to_string()
            };
            let head = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                response.len()
            );
            let _ = stream.write_all(head.as_bytes());
            let _ = stream.write_all(response.as_bytes());
        }
    })
}

/// Run the built `slate` binary against a temporary home and a named whisper.
#[cfg(unix)]
fn slate(args: &[&str], home: &Path, whisper: &Path) -> Output {
    Command::new(env!("CARGO_BIN_EXE_slate"))
        .args(args)
        .env("TTUCS_HOME", home)
        .env("SLATE_WHISPER_BIN", whisper)
        .env("SLATE_WHISPER_MODEL", "models/ggml-base.en.bin")
        .env("TTUCS_OFFLINE", "1")
        .env("SLATE_TTUCS_BIN", "definitely-not-a-real-binary-xyz")
        .output()
        .expect("run slate")
}

/// A folder with two takes and a working whisper.
#[cfg(unix)]
fn fixture(directory: &Path) -> PathBuf {
    write_wav(&directory.join("take-01.wav"), 1_600);
    write_wav(&directory.join("take-02.wav"), 3_200);
    working_whisper(directory)
}

#[cfg(unix)]
#[test]
fn a_fixture_folder_produces_predictions() {
    let dir = tempfile::tempdir().expect("temp dir");
    let home = tempfile::tempdir().expect("home");
    let whisper = fixture(dir.path());
    let stub = start_stub(home.path(), 2);

    let output = slate(
        &[
            "scan",
            dir.path().to_str().expect("path"),
            "--json",
            "--creator",
            "MKH416",
            "--source",
            "Thieves",
        ],
        home.path(),
        &whisper,
    );
    stub.join().expect("stub");

    assert_eq!(
        output.status.code(),
        Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let document: serde_json::Value =
        serde_json::from_slice(&output.stdout).expect("json on stdout");
    let rows = document["rows"].as_array().expect("rows");
    assert_eq!(rows.len(), 2);
    assert_eq!(document["state_version"], 2);
    assert_eq!(rows[0]["cat_id"], "DOORCreak");
    assert_eq!(rows[0]["decision"], "confident");
    assert_eq!(rows[0]["transcript"], TRANSCRIPT);
    assert_eq!(
        rows[0]["filename"],
        "DOORCreak_Door Creak_MKH416_Thieves.wav"
    );
    assert!(rows[0]["path"]
        .as_str()
        .expect("path")
        .ends_with("take-01.wav"));
}

#[cfg(unix)]
#[test]
fn the_csv_has_a_header_and_a_row_per_file() {
    let dir = tempfile::tempdir().expect("temp dir");
    let home = tempfile::tempdir().expect("home");
    let whisper = fixture(dir.path());
    let stub = start_stub(home.path(), 2);

    let output = slate(
        &["scan", dir.path().to_str().expect("path"), "--csv"],
        home.path(),
        &whisper,
    );
    stub.join().expect("stub");

    assert_eq!(output.status.code(), Some(0));
    let text = String::from_utf8_lossy(&output.stdout);
    let mut lines = text.lines();
    assert_eq!(
        lines.next(),
        Some("path,modified_ms,size,transcript,cat_id,decision,confidence,filename,keywords,error")
    );
    assert_eq!(lines.count(), 2);
    assert!(text.contains("DOORCreak_Door Creak_NONE_NONE.wav"));
}

#[cfg(unix)]
#[test]
fn the_plan_is_written_to_the_output_file_and_resumed() {
    let dir = tempfile::tempdir().expect("temp dir");
    let home = tempfile::tempdir().expect("home");
    let whisper = fixture(dir.path());
    let plan = dir.path().join("plan.json");
    let stub = start_stub(home.path(), 3);

    let first = slate(
        &[
            "scan",
            dir.path().to_str().expect("path"),
            "--json",
            "--out",
            plan.to_str().expect("path"),
        ],
        home.path(),
        &whisper,
    );
    assert_eq!(
        first.status.code(),
        Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&first.stderr)
    );
    assert!(plan.is_file(), "the plan must be written");

    let broken = broken_whisper(dir.path());
    let second = slate(
        &[
            "scan",
            dir.path().to_str().expect("path"),
            "--json",
            "--resume",
            "--out",
            plan.to_str().expect("path"),
        ],
        home.path(),
        &broken,
    );
    stub.join().expect("stub");

    assert_eq!(
        second.status.code(),
        Some(0),
        "a resumed run must not transcribe anything again, stderr: {}",
        String::from_utf8_lossy(&second.stderr)
    );
    let document: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&plan).expect("plan")).expect("json");
    assert_eq!(document["rows"].as_array().expect("rows").len(), 2);
    let state = std::fs::read_to_string(dir.path().join("plan.state.json")).expect("state");
    assert!(state.contains("\"state_version\": 2"), "got {state}");
    assert!(
        state.contains("\"model\": \"models/ggml-base.en.bin\""),
        "the state must record the model it was produced with, got {state}"
    );
}

#[cfg(unix)]
#[test]
fn a_failed_file_exits_three_and_keeps_the_other_rows() {
    let dir = tempfile::tempdir().expect("temp dir");
    let home = tempfile::tempdir().expect("home");
    let whisper = fixture(dir.path());
    std::fs::write(
        dir.path().join("broken.wav"),
        b"RIFF\xff\xff\xff\xffWAVEfmt ",
    )
    .expect("junk file");
    let stub = start_stub(home.path(), 2);

    let output = slate(
        &["scan", dir.path().to_str().expect("path"), "--json"],
        home.path(),
        &whisper,
    );
    stub.join().expect("stub");

    assert_eq!(output.status.code(), Some(3));
    let document: serde_json::Value =
        serde_json::from_slice(&output.stdout).expect("json on stdout");
    let rows = document["rows"].as_array().expect("rows");
    assert_eq!(rows.len(), 3);
    assert_eq!(
        rows.iter().filter(|row| row["error"].is_string()).count(),
        1,
        "one row must carry the failure"
    );
}

#[cfg(unix)]
#[test]
fn a_missing_directory_exits_one() {
    let dir = tempfile::tempdir().expect("temp dir");
    let home = tempfile::tempdir().expect("home");
    let whisper = working_whisper(dir.path());

    let output = slate(
        &["scan", dir.path().join("absent").to_str().expect("path")],
        home.path(),
        &whisper,
    );

    assert_eq!(output.status.code(), Some(1));
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("not a directory"),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[cfg(unix)]
#[test]
fn a_missing_engine_exits_two() {
    let dir = tempfile::tempdir().expect("temp dir");
    let home = tempfile::tempdir().expect("home");
    let whisper = fixture(dir.path());

    let output = slate(
        &["scan", dir.path().to_str().expect("path")],
        home.path(),
        &whisper,
    );

    assert_eq!(
        output.status.code(),
        Some(2),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[cfg(unix)]
#[test]
fn json_and_csv_together_exit_one() {
    let dir = tempfile::tempdir().expect("temp dir");
    let home = tempfile::tempdir().expect("home");
    let whisper = working_whisper(dir.path());

    let output = slate(
        &[
            "scan",
            dir.path().to_str().expect("path"),
            "--json",
            "--csv",
        ],
        home.path(),
        &whisper,
    );

    assert_eq!(output.status.code(), Some(1));
}

#[cfg(unix)]
#[test]
fn resume_without_an_output_exits_one() {
    let dir = tempfile::tempdir().expect("temp dir");
    let home = tempfile::tempdir().expect("home");
    let whisper = working_whisper(dir.path());

    let output = slate(
        &["scan", dir.path().to_str().expect("path"), "--resume"],
        home.path(),
        &whisper,
    );

    assert_eq!(output.status.code(), Some(1));
}

#[cfg(unix)]
#[test]
fn clear_cache_removes_the_state_file_and_exits_zero() {
    let dir = tempfile::tempdir().expect("temp dir");
    let home = tempfile::tempdir().expect("home");
    let whisper = fixture(dir.path());
    let plan = dir.path().join("plan.json");
    let stub = start_stub(home.path(), 2);

    let first = slate(
        &[
            "scan",
            dir.path().to_str().expect("path"),
            "--json",
            "--out",
            plan.to_str().expect("path"),
        ],
        home.path(),
        &whisper,
    );
    stub.join().expect("stub");
    assert_eq!(
        first.status.code(),
        Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&first.stderr)
    );
    let state = dir.path().join("plan.state.json");
    assert!(state.is_file(), "the state must be written");

    let cleared = slate(
        &[
            "scan",
            dir.path().to_str().expect("path"),
            "--clear-cache",
            "--out",
            plan.to_str().expect("path"),
        ],
        home.path(),
        &whisper,
    );

    assert_eq!(
        cleared.status.code(),
        Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&cleared.stderr)
    );
    assert!(!state.exists(), "the state file must be gone");
    assert!(plan.is_file(), "the plan itself must be left alone");
}

#[cfg(unix)]
#[test]
fn clear_cache_without_an_output_exits_one() {
    let dir = tempfile::tempdir().expect("temp dir");
    let home = tempfile::tempdir().expect("home");
    let whisper = working_whisper(dir.path());

    let output = slate(
        &["scan", dir.path().to_str().expect("path"), "--clear-cache"],
        home.path(),
        &whisper,
    );

    assert_eq!(output.status.code(), Some(1));
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("--clear-cache needs --out"),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[cfg(unix)]
#[test]
fn clear_cache_with_resume_exits_one() {
    let dir = tempfile::tempdir().expect("temp dir");
    let home = tempfile::tempdir().expect("home");
    let whisper = working_whisper(dir.path());
    let plan = dir.path().join("plan.json");

    let output = slate(
        &[
            "scan",
            dir.path().to_str().expect("path"),
            "--clear-cache",
            "--resume",
            "--out",
            plan.to_str().expect("path"),
        ],
        home.path(),
        &whisper,
    );

    assert_eq!(output.status.code(), Some(1));
}

#[cfg(unix)]
#[test]
fn the_help_documents_every_exit_code() {
    let dir = tempfile::tempdir().expect("temp dir");
    let home = tempfile::tempdir().expect("home");
    let whisper = working_whisper(dir.path());

    let output = slate(&["scan", "--help"], home.path(), &whisper);

    assert_eq!(output.status.code(), Some(0));
    let text = String::from_utf8_lossy(&output.stdout);
    for expected in [
        "Exit codes",
        "| 0 | every file was predicted |",
        "| 1 | user error",
        "| 2 | the engine is unavailable",
        "| 3 | the run finished with at least one file failed |",
    ] {
        assert!(text.contains(expected), "help is missing {expected:?}");
    }
}
