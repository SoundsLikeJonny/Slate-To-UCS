//! Recursive discovery of audio files under a folder.
//!
//! The review queue is built from this walk, so the order has to be stable across runs and
//! platforms: files come back sorted by path, never in the order the filesystem happens to
//! return them. A directory that cannot be listed is reported and the walk continues,
//! because one unreadable folder in a 200-file session must not lose the other 199.

use std::collections::{HashSet, VecDeque};
use std::ffi::OsStr;
use std::fs::{self, DirEntry, Metadata};
use std::io::Read;
use std::path::{Path, PathBuf};

use crate::error::AudioError;

/// How deep the walk descends below the root before it stops.
///
/// The root is level zero, so the default reaches thirty-two nested folders. The cap exists
/// so a symlinked or generated tree cannot turn a folder scan into an unbounded walk.
pub const DEFAULT_MAX_DEPTH: usize = 32;

/// The extensions the walk accepts, lower case and without the dot.
///
/// The extension only nominates a file; [`has_audio_magic`] decides. Both checks run because
/// a recorder writes the extension and a rename or a copy can leave it wrong.
pub const AUDIO_EXTENSIONS: &[&str] = &[
    "aac", "aif", "aiff", "bwf", "caf", "flac", "m4a", "mp3", "oga", "ogg", "rf64", "wav",
];

/// Bytes read from the head of a candidate file for the magic check.
const MAGIC_LEN: usize = 12;

/// How a scan walks a folder.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScanOptions {
    max_depth: usize,
    follow_symlinks: bool,
}

impl Default for ScanOptions {
    fn default() -> Self {
        Self {
            max_depth: DEFAULT_MAX_DEPTH,
            follow_symlinks: false,
        }
    }
}

impl ScanOptions {
    /// The default options: [`DEFAULT_MAX_DEPTH`] and symlinks not followed.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Set the deepest directory level the walk descends into.
    ///
    /// The root is level zero, so `with_max_depth(0)` returns the files directly in the root
    /// and reports every subdirectory as [`SkipReason::DepthLimit`].
    #[must_use]
    pub fn with_max_depth(mut self, max_depth: usize) -> Self {
        self.max_depth = max_depth;
        self
    }

    /// Follow symbolic links, detecting a loop by canonical path.
    ///
    /// Following is off by default: a recordist's library commonly links one drive into
    /// another, and a walk that follows links by default would rescan the same takes.
    #[must_use]
    pub fn with_follow_symlinks(mut self, follow_symlinks: bool) -> Self {
        self.follow_symlinks = follow_symlinks;
        self
    }

    /// The depth cap.
    #[must_use]
    pub fn max_depth(&self) -> usize {
        self.max_depth
    }

    /// Whether symbolic links are followed.
    #[must_use]
    pub fn follows_symlinks(&self) -> bool {
        self.follow_symlinks
    }
}

/// Why a path the walk saw is not in [`ScanReport::files`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SkipReason {
    /// A hidden or system file or directory.
    Hidden,
    /// A symbolic link, when symlinks are not followed, or a link whose target is gone.
    Symlink,
    /// A directory already visited through another path, so following it would loop.
    SymlinkLoop,
    /// A directory below the depth cap.
    DepthLimit,
    /// An extension that is not in [`AUDIO_EXTENSIONS`].
    Extension,
    /// An audio extension whose first bytes are not a known audio container.
    MagicBytes,
    /// A file that could not be opened for the magic check.
    Unreadable,
    /// A path that is neither a file nor a directory, such as a socket or a FIFO.
    NotAFile,
}

impl SkipReason {
    /// A stable, lower-snake-case identifier for the CLI and the UI.
    #[must_use]
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Hidden => "hidden",
            Self::Symlink => "symlink",
            Self::SymlinkLoop => "symlink_loop",
            Self::DepthLimit => "depth_limit",
            Self::Extension => "extension",
            Self::MagicBytes => "magic_bytes",
            Self::Unreadable => "unreadable",
            Self::NotAFile => "not_a_file",
        }
    }
}

/// A path the walk skipped and the reason it skipped it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkippedEntry {
    /// The path that was skipped.
    pub path: PathBuf,
    /// Why it was skipped.
    pub reason: SkipReason,
}

/// A directory the walk could not list.
///
/// The message is the operating system's, kept verbatim so the UI can show why a folder was
/// left out instead of silently returning fewer files than the recordist expects.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnreadableDirectory {
    /// The directory that could not be listed.
    pub path: PathBuf,
    /// The operating system's message.
    pub message: String,
}

/// What a scan found, what it skipped and what it could not read.
///
/// Every list is sorted by path, so two scans of an unchanged folder produce the same report
/// regardless of the order the filesystem returned entries in.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ScanReport {
    files: Vec<PathBuf>,
    skipped: Vec<SkippedEntry>,
    unreadable: Vec<UnreadableDirectory>,
}

impl ScanReport {
    /// The audio files, sorted by path.
    #[must_use]
    pub fn files(&self) -> &[PathBuf] {
        &self.files
    }

    /// The paths that were skipped, sorted by path.
    #[must_use]
    pub fn skipped(&self) -> &[SkippedEntry] {
        &self.skipped
    }

    /// The directories that could not be listed, sorted by path.
    #[must_use]
    pub fn unreadable(&self) -> &[UnreadableDirectory] {
        &self.unreadable
    }

    /// The number of audio files found.
    #[must_use]
    pub fn len(&self) -> usize {
        self.files.len()
    }

    /// Whether the walk found no audio files.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.files.is_empty()
    }
}

/// Walk `root` and return the audio files below it.
///
/// The walk is iterative and bounded by [`ScanOptions::max_depth`]. A directory that cannot
/// be listed, a file that cannot be opened and a symlink loop are recorded in the report
/// rather than returned as an error, so one bad folder does not abort a session.
///
/// # Errors
///
/// Returns [`AudioError::NotADirectory`] when `root` is missing or is not a directory, and
/// [`AudioError::Io`] when the root cannot be canonicalised while symlinks are followed.
pub fn scan(root: impl AsRef<Path>, options: &ScanOptions) -> Result<ScanReport, AudioError> {
    let root = root.as_ref();
    if !root.is_dir() {
        return Err(AudioError::NotADirectory {
            path: root.display().to_string(),
        });
    }

    let mut walker = Walker::new(options);
    if options.follow_symlinks {
        let canonical = fs::canonicalize(root).map_err(|source| AudioError::Io {
            path: root.display().to_string(),
            source,
        })?;
        walker.visited.insert(canonical);
    }

    Ok(walker.run(root))
}

/// Whether a file header names a container this project treats as audio.
///
/// Twelve bytes is enough for every signature checked here. The walk uses this so a text
/// file renamed to `.wav` is rejected before it reaches the decoder.
#[must_use]
pub fn has_audio_magic(header: &[u8]) -> bool {
    if header.len() >= MAGIC_LEN {
        let form = &header[8..MAGIC_LEN];
        match &header[..4] {
            b"RIFF" | b"RF64" => return matches!(form, b"WAVE"),
            b"FORM" => return matches!(form, b"AIFF" | b"AIFC"),
            _ => {}
        }
    }
    if header.len() >= 8 && &header[4..8] == b"ftyp" {
        return true;
    }
    if header.starts_with(b"fLaC") || header.starts_with(b"OggS") || header.starts_with(b"caff") {
        return true;
    }
    if header.starts_with(b"ID3") {
        return true;
    }
    // MPEG audio and ADTS AAC both open with an eleven-bit frame sync.
    header.len() >= 2 && header[0] == 0xFF && header[1] & 0xE0 == 0xE0
}

/// Whether an extension, without its dot, names an audio container.
fn is_audio_extension(extension: &str) -> bool {
    AUDIO_EXTENSIONS
        .iter()
        .any(|known| extension.eq_ignore_ascii_case(known))
}

/// Whether a directory entry is hidden or carries the system attribute.
#[cfg(windows)]
fn is_hidden_or_system(name: &OsStr, metadata: &Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;

    const FILE_ATTRIBUTE_HIDDEN: u32 = 0x0002;
    const FILE_ATTRIBUTE_SYSTEM: u32 = 0x0004;

    // A leading dot is a convention every platform honours, but Windows does not set the hidden
    // attribute for it, so the name is checked as well as the attributes.
    name.to_string_lossy().starts_with('.')
        || metadata.file_attributes() & (FILE_ATTRIBUTE_HIDDEN | FILE_ATTRIBUTE_SYSTEM) != 0
}

/// Whether a directory entry is hidden or carries the system attribute.
#[cfg(not(windows))]
fn is_hidden_or_system(name: &OsStr, _metadata: &Metadata) -> bool {
    name.to_string_lossy().starts_with('.')
}

/// Read the head of a file and apply [`has_audio_magic`].
fn has_audio_magic_at(path: &Path) -> std::io::Result<bool> {
    let mut header = [0_u8; MAGIC_LEN];
    let mut file = fs::File::open(path)?;
    let mut filled = 0;
    while filled < MAGIC_LEN {
        match file.read(&mut header[filled..])? {
            0 => break,
            read => filled += read,
        }
    }
    Ok(has_audio_magic(&header[..filled]))
}

/// The walk's mutable state, kept in one place so the recursion-free loop stays readable.
struct Walker<'a> {
    options: &'a ScanOptions,
    visited: HashSet<PathBuf>,
    queue: VecDeque<(PathBuf, usize)>,
    report: ScanReport,
}

impl<'a> Walker<'a> {
    fn new(options: &'a ScanOptions) -> Self {
        Self {
            options,
            visited: HashSet::new(),
            queue: VecDeque::new(),
            report: ScanReport::default(),
        }
    }

    fn run(mut self, root: &Path) -> ScanReport {
        self.queue.push_back((root.to_path_buf(), 0));
        while let Some((directory, depth)) = self.queue.pop_front() {
            self.walk(&directory, depth);
        }
        self.report.files.sort();
        self.report
            .skipped
            .sort_by(|left, right| left.path.cmp(&right.path));
        self.report
            .unreadable
            .sort_by(|left, right| left.path.cmp(&right.path));
        self.report
    }

    fn walk(&mut self, directory: &Path, depth: usize) {
        let entries = match fs::read_dir(directory) {
            Ok(entries) => entries,
            Err(error) => {
                self.report.unreadable.push(UnreadableDirectory {
                    path: directory.to_path_buf(),
                    message: error.to_string(),
                });
                return;
            }
        };
        let mut collected: Vec<DirEntry> = Vec::new();
        for entry in entries {
            match entry {
                Ok(entry) => collected.push(entry),
                Err(error) => self.report.unreadable.push(UnreadableDirectory {
                    path: directory.to_path_buf(),
                    message: error.to_string(),
                }),
            }
        }
        collected.sort_by_key(|left| left.file_name());
        for entry in collected {
            self.classify(entry, depth);
        }
    }

    fn classify(&mut self, entry: DirEntry, depth: usize) {
        let path = entry.path();
        let file_type = match entry.file_type() {
            Ok(file_type) => file_type,
            Err(error) => {
                self.report.unreadable.push(UnreadableDirectory {
                    path,
                    message: error.to_string(),
                });
                return;
            }
        };
        let metadata = if file_type.is_symlink() {
            if !self.options.follow_symlinks {
                self.skip(path, SkipReason::Symlink);
                return;
            }
            // `DirEntry::metadata` describes the link itself, so a followed link needs the
            // target's metadata; a link whose target is gone has none.
            match fs::metadata(&path) {
                Ok(metadata) => metadata,
                Err(_) => {
                    self.skip(path, SkipReason::Symlink);
                    return;
                }
            }
        } else {
            match entry.metadata() {
                Ok(metadata) => metadata,
                Err(error) => {
                    self.report.unreadable.push(UnreadableDirectory {
                        path,
                        message: error.to_string(),
                    });
                    return;
                }
            }
        };

        if is_hidden_or_system(&entry.file_name(), &metadata) {
            self.skip(path, SkipReason::Hidden);
            return;
        }
        if metadata.is_dir() {
            self.descend(path, depth);
            return;
        }
        if !metadata.is_file() {
            self.skip(path, SkipReason::NotAFile);
            return;
        }
        self.accept_file(path);
    }

    fn descend(&mut self, path: PathBuf, depth: usize) {
        if depth + 1 > self.options.max_depth {
            self.skip(path, SkipReason::DepthLimit);
            return;
        }
        if self.options.follow_symlinks {
            match fs::canonicalize(&path) {
                Ok(canonical) => {
                    if !self.visited.insert(canonical) {
                        self.skip(path, SkipReason::SymlinkLoop);
                        return;
                    }
                }
                Err(error) => {
                    self.report.unreadable.push(UnreadableDirectory {
                        path,
                        message: error.to_string(),
                    });
                    return;
                }
            }
        }
        self.queue.push_back((path, depth + 1));
    }

    fn accept_file(&mut self, path: PathBuf) {
        let extension = path.extension().and_then(OsStr::to_str).unwrap_or_default();
        if !is_audio_extension(extension) {
            self.skip(path, SkipReason::Extension);
            return;
        }
        match has_audio_magic_at(&path) {
            Ok(true) => self.report.files.push(path),
            Ok(false) => self.skip(path, SkipReason::MagicBytes),
            Err(_) => self.skip(path, SkipReason::Unreadable),
        }
    }

    fn skip(&mut self, path: PathBuf, reason: SkipReason) {
        self.report.skipped.push(SkippedEntry { path, reason });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wav_header() -> Vec<u8> {
        let mut bytes = Vec::from(*b"RIFF");
        bytes.extend_from_slice(&0_u32.to_le_bytes());
        bytes.extend_from_slice(b"WAVE");
        bytes.extend_from_slice(b"fmt ");
        bytes
    }

    fn write_audio(path: &Path) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("create parent");
        }
        fs::write(path, wav_header()).expect("write audio");
    }

    fn write_text(path: &Path, contents: &str) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("create parent");
        }
        fs::write(path, contents).expect("write text");
    }

    fn reasons(report: &ScanReport) -> Vec<SkipReason> {
        report.skipped().iter().map(|entry| entry.reason).collect()
    }

    #[test]
    fn finds_audio_in_nested_directories() {
        let dir = tempfile::tempdir().expect("temp dir");
        write_audio(&dir.path().join("top.wav"));
        write_audio(&dir.path().join("rolls/roll_01/take_03.wav"));

        let report = scan(dir.path(), &ScanOptions::new()).expect("scan");

        assert_eq!(
            report.files(),
            [
                dir.path().join("rolls/roll_01/take_03.wav"),
                dir.path().join("top.wav")
            ]
            .as_slice()
        );
        assert!(report.skipped().is_empty());
        assert!(report.unreadable().is_empty());
    }

    #[test]
    fn files_come_back_sorted_whatever_the_creation_order() {
        let dir = tempfile::tempdir().expect("temp dir");
        for name in ["c.wav", "a.wav", "b.wav"] {
            write_audio(&dir.path().join(name));
        }

        let report = scan(dir.path(), &ScanOptions::new()).expect("scan");

        assert!(
            report.files().windows(2).all(|pair| pair[0] < pair[1]),
            "files must be sorted, got {:?}",
            report.files()
        );
    }

    #[test]
    fn extension_match_is_case_insensitive() {
        let dir = tempfile::tempdir().expect("temp dir");
        write_audio(&dir.path().join("TAKE.WAV"));
        write_audio(&dir.path().join("take-two.Wav"));
        write_audio(&dir.path().join("take-three.wav"));

        let report = scan(dir.path(), &ScanOptions::new()).expect("scan");

        assert_eq!(report.len(), 3);
        assert!(report.skipped().is_empty());
    }

    #[test]
    fn rejects_a_renamed_non_audio_file() {
        let dir = tempfile::tempdir().expect("temp dir");
        write_text(&dir.path().join("notes.wav"), "this is not audio");

        let report = scan(dir.path(), &ScanOptions::new()).expect("scan");

        assert!(report.is_empty());
        assert_eq!(reasons(&report), [SkipReason::MagicBytes]);
    }

    #[test]
    fn skips_an_unknown_extension() {
        let dir = tempfile::tempdir().expect("temp dir");
        write_text(&dir.path().join("notes.txt"), "not audio");

        let report = scan(dir.path(), &ScanOptions::new()).expect("scan");

        assert!(report.is_empty());
        assert_eq!(reasons(&report), [SkipReason::Extension]);
    }

    #[test]
    fn skips_a_file_with_no_extension() {
        let dir = tempfile::tempdir().expect("temp dir");
        write_audio(&dir.path().join("take"));

        let report = scan(dir.path(), &ScanOptions::new()).expect("scan");

        assert!(report.is_empty());
        assert_eq!(reasons(&report), [SkipReason::Extension]);
    }

    #[test]
    fn a_leading_dot_is_hidden_on_every_platform() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join(".hidden.wav");
        write_audio(&path);
        let metadata = std::fs::metadata(&path).expect("stat");

        assert!(
            is_hidden_or_system(OsStr::new(".hidden.wav"), &metadata),
            "a dot-prefixed name must be hidden on every platform"
        );
        assert!(
            !is_hidden_or_system(OsStr::new("visible.wav"), &metadata),
            "a plain name with no hidden attribute must not be hidden"
        );
    }

    #[test]
    fn skips_hidden_files_and_directories() {
        let dir = tempfile::tempdir().expect("temp dir");
        write_audio(&dir.path().join(".hidden.wav"));
        write_audio(&dir.path().join(".cache/take.wav"));

        let report = scan(dir.path(), &ScanOptions::new()).expect("scan");

        assert!(report.is_empty());
        assert_eq!(
            reasons(&report),
            [SkipReason::Hidden, SkipReason::Hidden],
            "both the hidden file and the hidden directory must be skipped"
        );
    }

    #[test]
    fn does_not_descend_past_the_depth_cap() {
        let dir = tempfile::tempdir().expect("temp dir");
        write_audio(&dir.path().join("a/b/take.wav"));
        let options = ScanOptions::new().with_max_depth(1);

        let report = scan(dir.path(), &options).expect("scan");

        assert!(report.is_empty());
        assert_eq!(reasons(&report), [SkipReason::DepthLimit]);
        assert_eq!(report.skipped()[0].path, dir.path().join("a/b"));
    }

    #[test]
    fn max_depth_zero_returns_only_the_root_files() {
        let dir = tempfile::tempdir().expect("temp dir");
        write_audio(&dir.path().join("take.wav"));
        write_audio(&dir.path().join("sub/other.wav"));
        let options = ScanOptions::new().with_max_depth(0);

        let report = scan(dir.path(), &options).expect("scan");

        assert_eq!(report.files(), [dir.path().join("take.wav")].as_slice());
        assert_eq!(reasons(&report), [SkipReason::DepthLimit]);
    }

    #[test]
    fn unicode_names_are_found() {
        let dir = tempfile::tempdir().expect("temp dir");
        let name = "slate_日本語_é_🎙.wav";
        write_audio(&dir.path().join(name));

        let report = scan(dir.path(), &ScanOptions::new()).expect("scan");

        assert_eq!(report.files(), [dir.path().join(name)].as_slice());
    }

    #[test]
    fn long_paths_are_found() {
        let dir = tempfile::tempdir().expect("temp dir");
        let segment = "a".repeat(60);
        let nested = dir
            .path()
            .join(&segment)
            .join(&segment)
            .join(&segment)
            .join(&segment)
            .join("take.wav");
        write_audio(&nested);
        assert!(
            nested.as_os_str().len() > 260,
            "the fixture must exceed the legacy path limit, got {}",
            nested.as_os_str().len()
        );

        let report = scan(dir.path(), &ScanOptions::new()).expect("scan");

        assert_eq!(report.files(), [nested].as_slice());
    }

    #[test]
    fn rejects_a_root_that_is_not_a_directory() {
        let dir = tempfile::tempdir().expect("temp dir");
        let file = dir.path().join("take.wav");
        write_audio(&file);

        let error = scan(&file, &ScanOptions::new()).expect_err("a file is not a root");

        assert!(
            matches!(&error, AudioError::NotADirectory { path } if path.ends_with("take.wav")),
            "got {error:?}"
        );
    }

    #[test]
    fn rejects_a_missing_root() {
        let dir = tempfile::tempdir().expect("temp dir");
        let missing = dir.path().join("absent");

        let error = scan(&missing, &ScanOptions::new()).expect_err("a missing root");

        assert!(
            matches!(error, AudioError::NotADirectory { .. }),
            "got {error:?}"
        );
    }

    #[test]
    fn accepts_any_path_like_root() {
        let dir = tempfile::tempdir().expect("temp dir");
        write_audio(&dir.path().join("take.wav"));
        let owned = dir.path().to_path_buf();

        let report = scan(owned, &ScanOptions::new()).expect("scan");

        assert_eq!(report.len(), 1);
    }

    #[test]
    fn report_len_and_is_empty_agree() {
        let dir = tempfile::tempdir().expect("temp dir");
        write_audio(&dir.path().join("take.wav"));

        let report = scan(dir.path(), &ScanOptions::new()).expect("scan");

        assert_eq!(report.len(), 1);
        assert!(!report.is_empty());
    }

    #[test]
    fn options_default_to_the_depth_cap_and_no_symlink_following() {
        let options = ScanOptions::default();

        assert_eq!(options.max_depth(), DEFAULT_MAX_DEPTH);
        assert!(!options.follows_symlinks());
        assert_eq!(ScanOptions::new(), options);
    }

    #[test]
    fn options_builders_replace_both_fields() {
        let options = ScanOptions::new()
            .with_max_depth(4)
            .with_follow_symlinks(true);

        assert_eq!(options.max_depth(), 4);
        assert!(options.follows_symlinks());
    }

    #[test]
    fn every_skip_reason_has_a_stable_identifier() {
        let cases = [
            (SkipReason::Hidden, "hidden"),
            (SkipReason::Symlink, "symlink"),
            (SkipReason::SymlinkLoop, "symlink_loop"),
            (SkipReason::DepthLimit, "depth_limit"),
            (SkipReason::Extension, "extension"),
            (SkipReason::MagicBytes, "magic_bytes"),
            (SkipReason::Unreadable, "unreadable"),
            (SkipReason::NotAFile, "not_a_file"),
        ];

        for (reason, expected) in cases {
            assert_eq!(reason.kind(), expected, "for {reason:?}");
        }
    }

    #[test]
    fn has_audio_magic_accepts_every_known_container() {
        let headers: [&[u8]; 9] = [
            b"RIFF\x00\x00\x00\x00WAVE",
            b"RF64\x00\x00\x00\x00WAVE",
            b"FORM\x00\x00\x00\x00AIFF",
            b"FORM\x00\x00\x00\x00AIFC",
            b"\x00\x00\x00\x20ftypM4A ",
            b"fLaC\x00\x00\x00\x22",
            b"OggS\x00\x02\x00\x00",
            b"caff\x00\x01\x00\x00",
            b"ID3\x04\x00\x00\x00\x00\x00\x00",
        ];

        for header in headers {
            assert!(has_audio_magic(header), "rejected {header:?}");
        }
        assert!(has_audio_magic(&[0xFF, 0xFB, 0x90, 0x00]));
        assert!(has_audio_magic(&[0xFF, 0xF1, 0x50, 0x80]));
    }

    #[test]
    fn has_audio_magic_rejects_short_and_foreign_headers() {
        assert!(!has_audio_magic(&[]));
        assert!(!has_audio_magic(b"RIF"));
        assert!(!has_audio_magic(b"RIFF\x00\x00\x00\x00AVI "));
        assert!(!has_audio_magic(b"FORM\x00\x00\x00\x00ILBM"));
        assert!(!has_audio_magic(b"this is not audio"));
        assert!(!has_audio_magic(&[0xFF]));
        assert!(!has_audio_magic(&[0x00, 0x00]));
    }

    #[cfg(unix)]
    #[test]
    fn symlinks_are_skipped_by_default() {
        use std::os::unix::fs::symlink;

        let dir = tempfile::tempdir().expect("temp dir");
        let real = dir.path().join("take.wav");
        write_audio(&real);
        symlink(&real, dir.path().join("link.wav")).expect("file symlink");
        symlink(dir.path().join("rolls"), dir.path().join("rolls_link")).expect("dir symlink");

        let report = scan(dir.path(), &ScanOptions::new()).expect("scan");

        assert_eq!(report.files(), [real].as_slice());
        assert_eq!(reasons(&report), [SkipReason::Symlink, SkipReason::Symlink]);
    }

    #[cfg(unix)]
    #[test]
    fn following_symlinks_finds_a_linked_directory() {
        use std::os::unix::fs::symlink;

        let outside = tempfile::tempdir().expect("outside dir");
        write_audio(&outside.path().join("take.wav"));
        let dir = tempfile::tempdir().expect("temp dir");
        symlink(outside.path(), dir.path().join("rolls_link")).expect("dir symlink");
        let options = ScanOptions::new().with_follow_symlinks(true);

        let report = scan(dir.path(), &options).expect("scan");

        assert_eq!(
            report.files(),
            [dir.path().join("rolls_link/take.wav")].as_slice()
        );
        assert!(report.skipped().is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn following_a_link_to_a_visited_directory_does_not_duplicate_files() {
        use std::os::unix::fs::symlink;

        let dir = tempfile::tempdir().expect("temp dir");
        let rolls = dir.path().join("rolls");
        write_audio(&rolls.join("take.wav"));
        symlink(&rolls, dir.path().join("rolls_link")).expect("dir symlink");
        let options = ScanOptions::new().with_follow_symlinks(true);

        let report = scan(dir.path(), &options).expect("scan");

        assert_eq!(report.files(), [rolls.join("take.wav")].as_slice());
        assert_eq!(reasons(&report), [SkipReason::SymlinkLoop]);
        assert_eq!(report.skipped()[0].path, dir.path().join("rolls_link"));
    }

    #[cfg(unix)]
    #[test]
    fn following_symlinks_terminates_on_a_loop() {
        use std::os::unix::fs::symlink;

        let dir = tempfile::tempdir().expect("temp dir");
        let rolls = dir.path().join("rolls");
        write_audio(&rolls.join("take.wav"));
        symlink(&rolls, rolls.join("loop")).expect("loop symlink");
        let options = ScanOptions::new().with_follow_symlinks(true);

        let report = scan(dir.path(), &options).expect("scan");

        assert_eq!(report.files(), [rolls.join("take.wav")].as_slice());
        assert_eq!(reasons(&report), [SkipReason::SymlinkLoop]);
        assert_eq!(report.skipped()[0].path, rolls.join("loop"));
    }

    #[cfg(unix)]
    #[test]
    fn following_symlinks_reports_a_broken_link() {
        use std::os::unix::fs::symlink;

        let dir = tempfile::tempdir().expect("temp dir");
        let link = dir.path().join("gone.wav");
        symlink(dir.path().join("absent.wav"), &link).expect("broken symlink");
        let options = ScanOptions::new().with_follow_symlinks(true);

        let report = scan(dir.path(), &options).expect("scan");

        assert!(report.is_empty());
        assert_eq!(reasons(&report), [SkipReason::Symlink]);
        assert_eq!(report.skipped()[0].path, link);
    }

    #[cfg(unix)]
    #[test]
    fn skips_a_socket() {
        use std::os::unix::net::UnixListener;

        let dir = tempfile::tempdir().expect("temp dir");
        let socket = dir.path().join("engine.sock");
        let listener = UnixListener::bind(&socket).expect("bind socket");

        let report = scan(dir.path(), &ScanOptions::new()).expect("scan");

        assert!(report.is_empty());
        assert_eq!(reasons(&report), [SkipReason::NotAFile]);
        drop(listener);
    }

    #[cfg(unix)]
    #[test]
    fn reports_an_unreadable_directory_and_keeps_walking() {
        use std::os::unix::fs::PermissionsExt;

        struct Restore(PathBuf);

        impl Drop for Restore {
            fn drop(&mut self) {
                let _ = fs::set_permissions(&self.0, fs::Permissions::from_mode(0o755));
            }
        }

        let dir = tempfile::tempdir().expect("temp dir");
        let locked = dir.path().join("locked");
        fs::create_dir(&locked).expect("create locked");
        write_audio(&dir.path().join("take.wav"));
        let _restore = Restore(locked.clone());
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).expect("chmod");

        let report = scan(dir.path(), &ScanOptions::new()).expect("scan");

        assert_eq!(report.files(), [dir.path().join("take.wav")].as_slice());
        assert_eq!(report.unreadable().len(), 1);
        assert_eq!(report.unreadable()[0].path, locked);
        assert!(
            !report.unreadable()[0].message.is_empty(),
            "the report must carry the operating system's message"
        );
    }

    #[cfg(unix)]
    #[test]
    fn skips_a_file_it_cannot_open() {
        use std::os::unix::fs::PermissionsExt;

        struct Restore(PathBuf);

        impl Drop for Restore {
            fn drop(&mut self) {
                let _ = fs::set_permissions(&self.0, fs::Permissions::from_mode(0o644));
            }
        }

        let dir = tempfile::tempdir().expect("temp dir");
        let locked = dir.path().join("locked.wav");
        write_audio(&locked);
        let _restore = Restore(locked.clone());
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).expect("chmod");

        let report = scan(dir.path(), &ScanOptions::new()).expect("scan");

        assert!(report.is_empty());
        assert_eq!(reasons(&report), [SkipReason::Unreadable]);
        assert_eq!(report.skipped()[0].path, locked);
    }
}
