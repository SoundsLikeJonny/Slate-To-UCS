//! Rewriting the metadata chunks of a WAVE file without touching its audio.
//!
//! A rewrite rebuilds the container from its chunk table: every chunk keeps its position
//! and its payload bytes, and only `bext` and `iXML` are replaced. The result is written to
//! a temporary file in the same directory, flushed, then renamed over the original, so a
//! crash leaves either the old file or the new one and never a half-written take.

use std::borrow::Cow;
use std::io::Write;
use std::path::{Path, PathBuf};

use slate_audio::{chunk_list, BwfMetadata};

use crate::TaggerError;

/// The metadata a rewrite applies.
///
/// A `None` field leaves the existing chunk exactly as it was, which is what keeps a
/// rewrite that only touches the slate safe on a file whose iXML carries elements this
/// crate does not model.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MetadataUpdate {
    /// The `bext` body to write, replacing an existing chunk or adding one.
    pub bext: Option<BwfMetadata>,
    /// The `iXML` text to write, replacing an existing chunk or adding one.
    pub ixml: Option<String>,
}

/// What a rewrite did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RewriteOutcome {
    /// The file that was rewritten.
    pub path: PathBuf,
    /// The size of the file after the rewrite.
    pub bytes: u64,
    /// How many existing chunks were replaced.
    pub replaced: usize,
    /// How many chunks were added.
    pub added: usize,
}

/// Rewrite the `bext` and `iXML` chunks of a WAVE file in place.
///
/// Every other chunk keeps its payload byte for byte and its position in the file, so the
/// audio payload is identical before and after. A `bext` field whose value did not change
/// keeps its original bytes, padding included, so a rewrite that only moves the slate leaves
/// the time reference, the origination date and time, the originator, the originator
/// reference, the UMID, the loudness values and the coding history exactly as the recorder
/// wrote them. The new container is written to a temporary file beside the original, flushed
/// to disk, then renamed over it.
///
/// # Errors
///
/// Returns [`TaggerError::Io`] when the file cannot be read or the temporary file cannot be
/// written, [`TaggerError::Wave`] when the chunk table cannot be walked, and
/// [`TaggerError::UnsupportedContainer`] for an RF64 file or a container whose chunk table
/// would not fit a 32-bit RIFF size.
pub fn rewrite(path: &Path, update: &MetadataUpdate) -> Result<RewriteOutcome, TaggerError> {
    let bytes = std::fs::read(path).map_err(|e| TaggerError::io(path, e))?;
    let (rewritten, replaced, added) = rewrite_bytes(path, &bytes, update)?;
    write_atomic(path, &rewritten)?;
    Ok(RewriteOutcome {
        path: path.to_path_buf(),
        bytes: rewritten.len() as u64,
        replaced,
        added,
    })
}

/// Rebuild the container around the updated chunks, reporting how many were replaced and
/// how many were added.
fn rewrite_bytes(
    path: &Path,
    bytes: &[u8],
    update: &MetadataUpdate,
) -> Result<(Vec<u8>, usize, usize), TaggerError> {
    if bytes.starts_with(b"RF64") {
        return Err(TaggerError::UnsupportedContainer {
            path: path.to_path_buf(),
            reason: "RF64 files are not rewritten; the 64-bit sizes would be lost".to_string(),
        });
    }
    let chunks = chunk_list(bytes).map_err(|source| TaggerError::Wave {
        path: path.to_path_buf(),
        source,
    })?;

    let bext_body = update.bext.as_ref().map(BwfMetadata::to_bytes);
    let mut out: Vec<([u8; 4], Cow<'_, [u8]>)> = Vec::with_capacity(chunks.len() + 2);
    let mut replaced = 0;
    let mut has_bext = false;
    let mut has_ixml = false;

    for chunk in &chunks {
        let payload = chunk.payload(bytes);
        match &chunk.id {
            b"bext" => {
                has_bext = true;
                match &update.bext {
                    Some(bext) => {
                        out.push((*b"bext", Cow::Owned(bext.to_bytes_over(payload))));
                        replaced += 1;
                    }
                    None => out.push((*b"bext", Cow::Borrowed(payload))),
                }
            }
            b"iXML" => {
                has_ixml = true;
                match &update.ixml {
                    Some(text) => {
                        out.push((*b"iXML", Cow::Borrowed(text.as_bytes())));
                        replaced += 1;
                    }
                    None => out.push((*b"iXML", Cow::Borrowed(payload))),
                }
            }
            id => out.push((*id, Cow::Borrowed(payload))),
        }
    }

    let mut added = 0;
    let mut insert_at = out
        .iter()
        .rposition(|(id, _)| id == b"fmt ")
        .map_or(0, |at| at + 1);
    if let Some(body) = &bext_body {
        if !has_bext {
            out.insert(insert_at, (*b"bext", Cow::Owned(body.clone())));
            added += 1;
        }
    }
    if let Some(at) = out.iter().rposition(|(id, _)| id == b"bext") {
        insert_at = at + 1;
    }
    if let Some(text) = &update.ixml {
        if !has_ixml {
            out.insert(insert_at, (*b"iXML", Cow::Borrowed(text.as_bytes())));
            added += 1;
        }
    }

    let mut body = Vec::from(*b"WAVE");
    for (id, payload) in &out {
        let payload = payload.as_ref();
        let size = riff_size(payload.len()).ok_or_else(|| TaggerError::UnsupportedContainer {
            path: path.to_path_buf(),
            reason: format!(
                "a {} byte chunk does not fit a RIFF size field",
                payload.len()
            ),
        })?;
        body.extend_from_slice(id);
        body.extend_from_slice(&size.to_le_bytes());
        body.extend_from_slice(payload);
        if payload.len() % 2 == 1 {
            body.push(0);
        }
    }
    let size = riff_size(body.len()).ok_or_else(|| TaggerError::UnsupportedContainer {
        path: path.to_path_buf(),
        reason: format!(
            "a {} byte container does not fit a RIFF size field",
            body.len()
        ),
    })?;

    let mut file = Vec::with_capacity(body.len() + 8);
    file.extend_from_slice(b"RIFF");
    file.extend_from_slice(&size.to_le_bytes());
    file.extend_from_slice(&body);
    Ok((file, replaced, added))
}

/// The 32-bit size a RIFF field can hold, or `None` when the value does not fit.
fn riff_size(len: usize) -> Option<u32> {
    u32::try_from(len).ok()
}

/// Write `bytes` to a temporary file beside `path`, flush it, then rename it over `path`.
///
/// The temporary file is removed on any failure, so a refused rewrite leaves no residue
/// next to the take.
fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), TaggerError> {
    let temp = temp_path(path);
    let written = (|| {
        let mut file = std::fs::File::create(&temp).map_err(|e| TaggerError::io(&temp, e))?;
        file.write_all(bytes)
            .map_err(|e| TaggerError::io(&temp, e))?;
        file.sync_all().map_err(|e| TaggerError::io(&temp, e))?;
        drop(file);
        std::fs::rename(&temp, path).map_err(|e| TaggerError::io(path, e))
    })();
    if written.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    written
}

/// The temporary path a rewrite writes through, hidden and beside the original so the
/// rename stays inside one directory and therefore atomic.
fn temp_path(path: &Path) -> PathBuf {
    let name = path
        .file_name()
        .map_or_else(|| "slate".to_string(), |n| n.to_string_lossy().into_owned());
    path.with_file_name(format!(".{name}.slate-tmp"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use slate_audio::{chunk_list, parse};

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

    /// A `fmt ` chunk for 16-bit mono PCM.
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

    fn bext(description: &str) -> BwfMetadata {
        BwfMetadata {
            description: description.to_string(),
            originator: "Slate".to_string(),
            originator_reference: "ROLL01".to_string(),
            origination_date: "2026-12-01".to_string(),
            origination_time: "10:00:00".to_string(),
            time_reference: 8_000,
            version: 1,
            coding_history: "A=PCM,F=8000,W=16,M=mono\r\n".to_string(),
            ..BwfMetadata::default()
        }
    }

    /// A `bext` body with every field this crate models filled in.
    fn full_bext(description: &str) -> BwfMetadata {
        BwfMetadata {
            description: description.to_string(),
            originator: "Sound Devices".to_string(),
            originator_reference: "MIXPRE10_0001".to_string(),
            origination_date: "2026-12-01".to_string(),
            origination_time: "14:02:07".to_string(),
            time_reference: 86_400 * 48_000,
            version: 2,
            umid: [7; 64],
            loudness_value: -2_300,
            loudness_range: 640,
            max_true_peak_level: -120,
            max_momentary_loudness: -1_800,
            max_short_term_loudness: -1_950,
            coding_history: "A=PCM,F=48000,W=24,M=stereo\r\n".to_string(),
        }
    }

    /// A `bext` body as a recorder writes it: space-padded text and a NUL-padded coding
    /// history.
    fn padded_bext(description: &str) -> Vec<u8> {
        let mut body = full_bext(description).to_bytes();
        body[256..288].fill(b' ');
        body[256..256 + 13].copy_from_slice(b"Sound Devices");
        body.extend_from_slice(&[0_u8; 6]);
        body
    }

    /// The raw payload of the first chunk with `id` in a file.
    fn chunk_payload(file: &[u8], id: &[u8; 4]) -> Vec<u8> {
        let chunks = chunk_list(file).expect("chunks");
        let chunk = chunks
            .iter()
            .find(|chunk| &chunk.id == id)
            .expect("chunk present");
        chunk.payload(file).to_vec()
    }

    /// Rewrite one iXML element of a file and return the chunk text that resulted.
    fn rewrite_ixml_element(ixml: &str, tag: &str, value: &str) -> String {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = write(
            dir.path(),
            "take.wav",
            &riff(&[
                (*b"fmt ", fmt()),
                (*b"iXML", ixml.as_bytes().to_vec()),
                (*b"data", vec![0, 0]),
            ]),
        );
        let existing = parse(&std::fs::read(&path).expect("read"))
            .expect("decoded")
            .ixml
            .expect("ixml");

        rewrite(
            &path,
            &MetadataUpdate {
                bext: None,
                ixml: Some(existing.with_element(tag, value)),
            },
        )
        .expect("rewritten");

        parse(&std::fs::read(&path).expect("read"))
            .expect("decoded")
            .ixml
            .expect("ixml")
            .raw
    }

    fn write(dir: &Path, name: &str, bytes: &[u8]) -> PathBuf {
        let path = dir.join(name);
        std::fs::write(&path, bytes).expect("written");
        path
    }

    #[test]
    fn a_rewrite_replaces_an_existing_bext_and_keeps_the_audio() {
        let dir = tempfile::tempdir().expect("temp dir");
        let original = riff(&[
            (*b"fmt ", fmt()),
            (*b"bext", bext("old slate").to_bytes()),
            (*b"data", vec![1, 2, 3, 4]),
        ]);
        let path = write(dir.path(), "take.wav", &original);

        let outcome = rewrite(
            &path,
            &MetadataUpdate {
                bext: Some(bext("new slate")),
                ixml: None,
            },
        )
        .expect("rewritten");

        assert_eq!(outcome.replaced, 1);
        assert_eq!(outcome.added, 0);
        let file = parse(&std::fs::read(&path).expect("read")).expect("decoded");
        assert_eq!(file.bwf.expect("bext").description, "new slate");
        assert_eq!(file.audio.samples().len(), 2);
    }

    #[test]
    fn a_rewrite_adds_a_missing_bext_after_the_format_chunk() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = write(
            dir.path(),
            "take.wav",
            &riff(&[(*b"fmt ", fmt()), (*b"data", vec![0, 0])]),
        );

        let outcome = rewrite(
            &path,
            &MetadataUpdate {
                bext: Some(bext("added")),
                ixml: None,
            },
        )
        .expect("rewritten");

        assert_eq!(outcome.added, 1);
        let file = parse(&std::fs::read(&path).expect("read")).expect("decoded");
        let ids: Vec<[u8; 4]> = file.chunks.iter().map(|chunk| chunk.id).collect();
        assert_eq!(ids, vec![*b"fmt ", *b"bext", *b"data"]);
    }

    #[test]
    fn a_rewrite_adds_a_missing_ixml_after_the_bext() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = write(
            dir.path(),
            "take.wav",
            &riff(&[
                (*b"fmt ", fmt()),
                (*b"bext", bext("slate").to_bytes()),
                (*b"data", vec![0, 0]),
            ]),
        );

        rewrite(
            &path,
            &MetadataUpdate {
                bext: None,
                ixml: Some("<BWFXML><SCENE>12A</SCENE></BWFXML>".to_string()),
            },
        )
        .expect("rewritten");

        let file = parse(&std::fs::read(&path).expect("read")).expect("decoded");
        let ids: Vec<[u8; 4]> = file.chunks.iter().map(|chunk| chunk.id).collect();
        assert_eq!(ids, vec![*b"fmt ", *b"bext", *b"iXML", *b"data"]);
        assert_eq!(file.ixml.expect("ixml").scene.as_deref(), Some("12A"));
    }

    #[test]
    fn a_rewrite_with_no_update_keeps_every_chunk() {
        let dir = tempfile::tempdir().expect("temp dir");
        let original = riff(&[
            (*b"fmt ", fmt()),
            (*b"bext", bext("slate").to_bytes()),
            (*b"data", vec![0, 0]),
        ]);
        let path = write(dir.path(), "take.wav", &original);

        let outcome = rewrite(&path, &MetadataUpdate::default()).expect("rewritten");

        assert_eq!(outcome.replaced, 0);
        assert_eq!(outcome.added, 0);
        assert_eq!(std::fs::read(&path).expect("read"), original);
    }

    #[test]
    fn a_rewrite_leaves_no_temporary_file() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = write(
            dir.path(),
            "take.wav",
            &riff(&[(*b"fmt ", fmt()), (*b"data", vec![0, 0])]),
        );

        rewrite(
            &path,
            &MetadataUpdate {
                bext: Some(bext("slate")),
                ixml: None,
            },
        )
        .expect("rewritten");

        let names: Vec<String> = std::fs::read_dir(dir.path())
            .expect("read dir")
            .flatten()
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, vec!["take.wav".to_string()]);
    }

    #[test]
    fn a_rewrite_refuses_an_rf64_file() {
        let dir = tempfile::tempdir().expect("temp dir");
        let mut bytes = Vec::from(*b"RF64");
        bytes.extend_from_slice(&u32::MAX.to_le_bytes());
        bytes.extend_from_slice(b"WAVE");
        let path = write(dir.path(), "large.wav", &bytes);

        let err = rewrite(&path, &MetadataUpdate::default()).expect_err("rf64");

        assert_eq!(err.kind(), "unsupported_container");
        assert_eq!(std::fs::read(&path).expect("read"), bytes);
    }

    #[test]
    fn a_rewrite_refuses_a_foreign_container() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = write(dir.path(), "take.wav", b"OggS\0\0\0\0");

        let err = rewrite(&path, &MetadataUpdate::default()).expect_err("not riff");

        assert_eq!(err.kind(), "wave");
    }

    #[test]
    fn a_rewrite_names_a_missing_file() {
        let dir = tempfile::tempdir().expect("temp dir");

        let err = rewrite(&dir.path().join("absent.wav"), &MetadataUpdate::default())
            .expect_err("missing");

        assert_eq!(err.kind(), "io");
    }

    #[test]
    fn a_rewrite_reports_the_new_size() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = write(
            dir.path(),
            "take.wav",
            &riff(&[(*b"fmt ", fmt()), (*b"data", vec![0, 0])]),
        );

        let outcome = rewrite(
            &path,
            &MetadataUpdate {
                bext: Some(bext("slate")),
                ixml: None,
            },
        )
        .expect("rewritten");

        assert_eq!(
            outcome.bytes,
            std::fs::metadata(&path).expect("metadata").len()
        );
        assert_eq!(outcome.path, path);
    }

    #[test]
    fn a_rewrite_keeps_an_unknown_chunk_in_its_original_position() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = write(
            dir.path(),
            "take.wav",
            &riff(&[
                (*b"fmt ", fmt()),
                (*b"junk", vec![9, 8, 7]),
                (*b"data", vec![0, 0]),
            ]),
        );

        rewrite(
            &path,
            &MetadataUpdate {
                bext: Some(bext("slate")),
                ixml: None,
            },
        )
        .expect("rewritten");

        let file = parse(&std::fs::read(&path).expect("read")).expect("decoded");
        let ids: Vec<[u8; 4]> = file.chunks.iter().map(|chunk| chunk.id).collect();
        assert_eq!(ids, vec![*b"fmt ", *b"bext", *b"junk", *b"data"]);
    }

    #[test]
    fn a_riff_size_that_does_not_fit_is_refused() {
        assert_eq!(riff_size(0), Some(0));
        assert_eq!(riff_size(u32::MAX as usize), Some(u32::MAX));
        assert_eq!(riff_size(u32::MAX as usize + 1), None);
    }

    #[test]
    fn a_temporary_path_is_hidden_and_beside_the_original() {
        let temp = temp_path(Path::new("/slates/take.wav"));

        assert_eq!(temp, PathBuf::from("/slates/.take.wav.slate-tmp"));
    }

    #[test]
    fn a_temporary_path_for_a_path_without_a_file_name_is_still_beside_it() {
        let temp = temp_path(Path::new("/"));

        assert_eq!(temp, PathBuf::from("/.slate.slate-tmp"));
    }

    #[test]
    fn a_rewrite_keeps_every_untouched_bext_field_byte_for_byte() {
        let dir = tempfile::tempdir().expect("temp dir");
        let original = padded_bext("old slate");
        let path = write(
            dir.path(),
            "take.wav",
            &riff(&[
                (*b"fmt ", fmt()),
                (*b"bext", original.clone()),
                (*b"data", vec![0, 0]),
            ]),
        );

        rewrite(
            &path,
            &MetadataUpdate {
                bext: Some(full_bext("new slate")),
                ixml: None,
            },
        )
        .expect("rewritten");

        let file = std::fs::read(&path).expect("read");
        let written = chunk_payload(&file, b"bext");
        assert_eq!(&written[256..288], &original[256..288], "originator");
        assert_eq!(
            &written[288..320],
            &original[288..320],
            "originator reference"
        );
        assert_eq!(&written[320..330], &original[320..330], "origination date");
        assert_eq!(&written[330..338], &original[330..338], "origination time");
        assert_eq!(&written[338..346], &original[338..346], "time reference");
        assert_eq!(&written[346..348], &original[346..348], "version");
        assert_eq!(&written[348..412], &original[348..412], "umid");
        assert_eq!(&written[412..422], &original[412..422], "loudness");
        assert_eq!(&written[602..], &original[602..], "coding history");
        assert_eq!(written.len(), original.len());
    }

    #[test]
    fn a_rewrite_writes_the_changed_bext_description() {
        let dir = tempfile::tempdir().expect("temp dir");
        let original = padded_bext("old slate");
        let path = write(
            dir.path(),
            "take.wav",
            &riff(&[
                (*b"fmt ", fmt()),
                (*b"bext", original.clone()),
                (*b"data", vec![0, 0]),
            ]),
        );

        rewrite(
            &path,
            &MetadataUpdate {
                bext: Some(full_bext("new slate")),
                ixml: None,
            },
        )
        .expect("rewritten");

        let file = std::fs::read(&path).expect("read");
        let written = chunk_payload(&file, b"bext");
        assert_ne!(&written[0..256], &original[0..256]);
        assert_eq!(
            parse(&file)
                .expect("decoded")
                .bwf
                .expect("bext")
                .description,
            "new slate"
        );
    }

    #[test]
    fn a_rewrite_keeps_the_bext_time_reference_and_originator_values() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = write(
            dir.path(),
            "take.wav",
            &riff(&[
                (*b"fmt ", fmt()),
                (*b"bext", padded_bext("old slate")),
                (*b"data", vec![0, 0]),
            ]),
        );

        rewrite(
            &path,
            &MetadataUpdate {
                bext: Some(full_bext("new slate")),
                ixml: None,
            },
        )
        .expect("rewritten");

        let bwf = parse(&std::fs::read(&path).expect("read"))
            .expect("decoded")
            .bwf
            .expect("bext");
        assert_eq!(bwf.time_reference, 86_400 * 48_000);
        assert_eq!(bwf.origination_date, "2026-12-01");
        assert_eq!(bwf.origination_time, "14:02:07");
        assert_eq!(bwf.originator, "Sound Devices");
        assert_eq!(bwf.originator_reference, "MIXPRE10_0001");
        assert_eq!(bwf.umid, [7; 64]);
        assert_eq!(bwf.loudness_value, -2_300);
        assert_eq!(bwf.coding_history, "A=PCM,F=48000,W=24,M=stereo\r\n");
    }

    #[test]
    fn a_rewrite_keeps_the_ixml_speed_and_timecode_elements() {
        let ixml = "<BWFXML><PROJECT>Night Shift</PROJECT><SCENE>12A</SCENE>\
                    <TAKE>3</TAKE><NOTE>door only</NOTE>\
                    <SPEED><MASTER_SPEED>48000/48000</MASTER_SPEED>\
                    <CURRENT_SPEED>48000/48000</CURRENT_SPEED>\
                    <TIMECODE_RATE>25/1</TIMECODE_RATE>\
                    <TIMECODE_FLAG>NDF</TIMECODE_FLAG></SPEED>\
                    <BWF_ORIGINATION_DATE>2026-12-01</BWF_ORIGINATION_DATE>\
                    <BWF_ORIGINATION_TIME>14:02:07</BWF_ORIGINATION_TIME></BWFXML>";

        let written = rewrite_ixml_element(ixml, "SCENE", "14B");

        assert!(written.contains(
            "<SPEED><MASTER_SPEED>48000/48000</MASTER_SPEED>\
             <CURRENT_SPEED>48000/48000</CURRENT_SPEED>\
             <TIMECODE_RATE>25/1</TIMECODE_RATE>\
             <TIMECODE_FLAG>NDF</TIMECODE_FLAG></SPEED>"
        ));
        assert!(written.contains("<SCENE>14B</SCENE>"));
        assert!(!written.contains("<SCENE>12A</SCENE>"));
    }

    #[test]
    fn a_rewrite_keeps_the_ixml_bwf_origination_elements() {
        let ixml = "<BWFXML><SCENE>12A</SCENE><NOTE>door only</NOTE>\
                    <BWF_ORIGINATION_DATE>2026-12-01</BWF_ORIGINATION_DATE>\
                    <BWF_ORIGINATION_TIME>14:02:07</BWF_ORIGINATION_TIME></BWFXML>";

        let written = rewrite_ixml_element(ixml, "NOTE", "gate only");

        assert!(written.contains("<BWF_ORIGINATION_DATE>2026-12-01</BWF_ORIGINATION_DATE>"));
        assert!(written.contains("<BWF_ORIGINATION_TIME>14:02:07</BWF_ORIGINATION_TIME>"));
        assert!(written.contains("<NOTE>gate only</NOTE>"));
        assert!(written.contains("<SCENE>12A</SCENE>"));
    }
}
