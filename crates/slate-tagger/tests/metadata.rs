//! Round-trips a metadata rewrite over a synthetic BWF take.
//!
//! The file is built here rather than committed as a blob, so the test controls every byte:
//! a `fmt ` chunk, a full `bext`, an iXML chunk with an element this crate does not model, a
//! `LIST/INFO`, a `cue `, a `smpl` and two chunks nothing reads. The rewrite must leave the
//! audio payload and both unknown chunks byte for byte as they were, and the new `bext` and
//! iXML fields must read back exactly.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};
use slate_audio::{chunk_list, parse, BwfMetadata, Chunk};
use slate_tagger::{rewrite, MetadataUpdate};

/// A RIFF container around the given chunks, padding odd lengths.
fn riff(chunks: &[([u8; 4], Vec<u8>)]) -> Vec<u8> {
    let mut body = Vec::from(*b"WAVE");
    for (id, payload) in chunks {
        body.extend_from_slice(id);
        body.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        body.extend_from_slice(payload);
        if payload.len() % 2 == 1 {
            body.push(0);
        }
    }
    let mut out = Vec::from(*b"RIFF");
    out.extend_from_slice(&(body.len() as u32).to_le_bytes());
    out.extend_from_slice(&body);
    out
}

/// A `fmt ` chunk for 16-bit mono PCM at 8 kHz.
fn fmt() -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&1_u16.to_le_bytes());
    out.extend_from_slice(&1_u16.to_le_bytes());
    out.extend_from_slice(&8_000_u32.to_le_bytes());
    out.extend_from_slice(&16_000_u32.to_le_bytes());
    out.extend_from_slice(&2_u16.to_le_bytes());
    out.extend_from_slice(&16_u16.to_le_bytes());
    out
}

/// The `bext` the recorder wrote, with every field this crate models filled in.
fn recorded_bext() -> BwfMetadata {
    BwfMetadata {
        description: "INT kitchen, door slam".to_string(),
        originator: "Slate".to_string(),
        originator_reference: "ROLL01".to_string(),
        origination_date: "2026-12-01".to_string(),
        origination_time: "10:00:00".to_string(),
        time_reference: 8_000,
        version: 2,
        umid: [3; 64],
        loudness_value: -2_100,
        loudness_range: 500,
        max_true_peak_level: -90,
        max_momentary_loudness: -1_700,
        max_short_term_loudness: -1_850,
        coding_history: "A=PCM,F=8000,W=16,M=mono\r\n".to_string(),
    }
}

/// The iXML the recorder wrote, including an element this crate does not model.
const RECORDED_IXML: &str = "<BWFXML><PROJECT>Night Shift</PROJECT><SCENE>12A</SCENE>\
                             <TAKE>3</TAKE><NOTE>door only</NOTE><CIRCLED>TRUE</CIRCLED>\
                             <CUSTOM_TAG>keep me</CUSTOM_TAG></BWFXML>";

/// A `LIST/INFO` chunk with one title entry.
fn list_info() -> Vec<u8> {
    let mut out = Vec::from(*b"INFO");
    out.extend_from_slice(b"INAM");
    out.extend_from_slice(&8_u32.to_le_bytes());
    out.extend_from_slice(b"Take 3\0\0");
    out
}

/// A `cue ` chunk with one point at sample 8000.
fn cue() -> Vec<u8> {
    let mut out = 1_u32.to_le_bytes().to_vec();
    out.extend_from_slice(&1_u32.to_le_bytes());
    out.extend_from_slice(&0_u32.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&0_u32.to_le_bytes());
    out.extend_from_slice(&0_u32.to_le_bytes());
    out.extend_from_slice(&8_000_u32.to_le_bytes());
    out
}

/// A `smpl` chunk with one forward loop over the whole take.
fn smpl() -> Vec<u8> {
    let mut out = Vec::new();
    for value in [0_u32, 0, 125_000, 60, 0, 0, 0, 1, 0] {
        out.extend_from_slice(&value.to_le_bytes());
    }
    for value in [1_u32, 0, 0, 7_999, 0, 0] {
        out.extend_from_slice(&value.to_le_bytes());
    }
    out
}

/// The audio payload: 8000 frames of a deterministic ramp.
fn audio() -> Vec<u8> {
    (0..8_000_i16)
        .flat_map(|frame| (frame % 200).to_le_bytes())
        .collect()
}

/// The take as the recorder wrote it.
fn recorded_file() -> Vec<u8> {
    riff(&[
        (*b"fmt ", fmt()),
        (*b"bext", recorded_bext().to_bytes()),
        (*b"iXML", RECORDED_IXML.as_bytes().to_vec()),
        (*b"LIST", list_info()),
        (*b"cue ", cue()),
        (*b"smpl", smpl()),
        (*b"junk", vec![1, 2, 3]),
        (*b"PAD ", vec![0xAA; 16]),
        (*b"data", audio()),
    ])
}

fn write(dir: &Path, name: &str, bytes: &[u8]) -> PathBuf {
    let path = dir.join(name);
    std::fs::write(&path, bytes).expect("written");
    path
}

/// The SHA-256 of a chunk's payload, which is how the test proves the audio did not move.
fn payload_hash(bytes: &[u8], chunks: &[Chunk], id: &[u8; 4]) -> String {
    let chunk = chunks
        .iter()
        .find(|chunk| &chunk.id == id)
        .expect("chunk present");
    let mut hasher = Sha256::new();
    hasher.update(chunk.payload(bytes));
    format!("{:x}", hasher.finalize())
}

fn ids(chunks: &[Chunk]) -> Vec<[u8; 4]> {
    chunks.iter().map(|chunk| chunk.id).collect()
}

#[test]
fn a_rewrite_keeps_the_audio_payload_byte_identical() {
    let dir = tempfile::tempdir().expect("temp dir");
    let original = recorded_file();
    let path = write(dir.path(), "take.wav", &original);
    let before = payload_hash(&original, &chunk_list(&original).expect("listed"), b"data");

    rewrite(
        &path,
        &MetadataUpdate {
            bext: Some(BwfMetadata {
                description: "INT kitchen, door slam, second pass".to_string(),
                ..recorded_bext()
            }),
            ixml: None,
        },
    )
    .expect("rewritten");

    let rewritten = std::fs::read(&path).expect("read");
    let after = payload_hash(
        &rewritten,
        &chunk_list(&rewritten).expect("listed"),
        b"data",
    );
    assert_eq!(after, before);
    assert_eq!(rewritten.len(), original.len());
}

#[test]
fn a_rewrite_keeps_every_chunk_in_its_original_order() {
    let dir = tempfile::tempdir().expect("temp dir");
    let original = recorded_file();
    let path = write(dir.path(), "take.wav", &original);
    let before = ids(&chunk_list(&original).expect("listed"));

    rewrite(
        &path,
        &MetadataUpdate {
            bext: Some(recorded_bext()),
            ixml: Some(RECORDED_IXML.to_string()),
        },
    )
    .expect("rewritten");

    let rewritten = std::fs::read(&path).expect("read");
    assert_eq!(ids(&chunk_list(&rewritten).expect("listed")), before);
}

#[test]
fn a_rewrite_keeps_unknown_chunks_byte_identical() {
    let dir = tempfile::tempdir().expect("temp dir");
    let original = recorded_file();
    let path = write(dir.path(), "take.wav", &original);
    let before = chunk_list(&original).expect("listed");

    rewrite(
        &path,
        &MetadataUpdate {
            bext: Some(recorded_bext()),
            ixml: Some(RECORDED_IXML.to_string()),
        },
    )
    .expect("rewritten");

    let rewritten = std::fs::read(&path).expect("read");
    let after = chunk_list(&rewritten).expect("listed");
    for id in [b"junk", b"PAD "] {
        assert_eq!(
            payload_hash(&rewritten, &after, id),
            payload_hash(&original, &before, id),
            "chunk {id:?} changed"
        );
    }
}

#[test]
fn a_rewrite_reads_back_the_bext_fields_it_wrote() {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = write(dir.path(), "take.wav", &recorded_file());
    let updated = BwfMetadata {
        description: "EXT alley, bin lid".to_string(),
        originator: "Sound Devices".to_string(),
        originator_reference: "MIXPRE10_0001".to_string(),
        origination_date: "2026-12-02".to_string(),
        origination_time: "14:02:07".to_string(),
        time_reference: 86_400 * 8_000,
        version: 2,
        umid: [9; 64],
        loudness_value: -2_300,
        loudness_range: 640,
        max_true_peak_level: -120,
        max_momentary_loudness: -1_800,
        max_short_term_loudness: -1_950,
        coding_history: "A=PCM,F=48000,W=24,M=stereo\r\n".to_string(),
    };

    let outcome = rewrite(
        &path,
        &MetadataUpdate {
            bext: Some(updated.clone()),
            ixml: None,
        },
    )
    .expect("rewritten");

    let file = parse(&std::fs::read(&path).expect("read")).expect("decoded");
    assert_eq!(outcome.replaced, 1);
    assert_eq!(outcome.added, 0);
    assert_eq!(file.bwf.expect("bext"), updated);
}

#[test]
fn a_rewrite_reads_back_the_ixml_fields_it_wrote_and_keeps_the_rest() {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = write(dir.path(), "take.wav", &recorded_file());
    let original = parse(&recorded_file()).expect("decoded");
    let ixml = original.ixml.expect("ixml");

    let outcome = rewrite(
        &path,
        &MetadataUpdate {
            bext: None,
            ixml: Some(ixml.with_element("SCENE", "14B")),
        },
    )
    .expect("rewritten");

    let file = parse(&std::fs::read(&path).expect("read")).expect("decoded");
    let read = file.ixml.expect("ixml");
    assert_eq!(outcome.replaced, 1);
    assert_eq!(read.scene.as_deref(), Some("14B"));
    assert_eq!(read.project.as_deref(), Some("Night Shift"));
    assert_eq!(read.take.as_deref(), Some("3"));
    assert_eq!(read.circled, Some(true));
    assert!(read.raw.contains("<CUSTOM_TAG>keep me</CUSTOM_TAG>"));
}

#[test]
fn a_rewrite_keeps_the_list_cue_and_smpl_chunks_readable() {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = write(dir.path(), "take.wav", &recorded_file());

    rewrite(
        &path,
        &MetadataUpdate {
            bext: Some(recorded_bext()),
            ixml: None,
        },
    )
    .expect("rewritten");

    let file = parse(&std::fs::read(&path).expect("read")).expect("decoded");
    assert_eq!(file.info.len(), 1);
    assert_eq!(file.info[0].text, "Take 3");
    assert_eq!(file.cues.len(), 1);
    assert_eq!(file.cues[0].sample_offset, 8_000);
    let smpl = file.smpl.expect("smpl");
    assert_eq!(smpl.loops.len(), 1);
    assert_eq!(smpl.loops[0].end, 7_999);
    assert_eq!(file.audio.frames(), 8_000);
}

#[test]
fn a_rewrite_leaves_the_directory_with_only_the_take() {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = write(dir.path(), "take.wav", &recorded_file());

    rewrite(
        &path,
        &MetadataUpdate {
            bext: Some(recorded_bext()),
            ixml: None,
        },
    )
    .expect("rewritten");

    let mut names: Vec<String> = std::fs::read_dir(dir.path())
        .expect("read dir")
        .flatten()
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    assert_eq!(names, vec!["take.wav".to_string()]);
}
