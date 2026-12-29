//! `cargo xtask changelog`: check, assemble or gate the changelog.
//!
//! `--check` fails when `[Unreleased]` is missing, which is the gate CI runs.
//! `--release X.Y.Z` assembles the `changelog.d` fragments and the `[Unreleased]` entries
//! under a dated heading, deletes the consumed fragments and refreshes the compare links.
//! `--gate` fails a pull request that changes gated paths without adding a fragment.

use std::path::{Path, PathBuf};

use crate::repo_root;

/// The heading every changelog must carry.
pub const UNRELEASED: &str = "## [Unreleased]";

/// The directory holding one fragment per pull request.
pub const FRAGMENTS: &str = "changelog.d";

/// The fragment file that documents the format and is never consumed.
pub const FRAGMENTS_README: &str = "README.md";

/// Path prefixes whose change requires a fragment.
pub const GATED_PREFIXES: [&str; 4] = ["crates/", "apps/", "packages/contract/", "tools/"];

/// The label that exempts a pull request from the fragment gate.
pub const SKIP_LABEL: &str = "skip-changelog";

/// The group headings in the order AGENTS.md §8 fixes.
pub const GROUPS: [&str; 6] = [
    "Added",
    "Changed",
    "Deprecated",
    "Removed",
    "Fixed",
    "Security",
];

/// Run the changelog task.
///
/// # Errors
///
/// Returns a message when the file is missing, `[Unreleased]` is absent, or the
/// release version is malformed.
pub fn run(args: &[String]) -> Result<(), String> {
    let root = repo_root();
    let path = root.join("CHANGELOG.md");
    match args.first().map(String::as_str) {
        Some("--check") | None => check(&path),
        Some("--release") => {
            let Some(version) = args.get(1) else {
                return Err("usage: cargo xtask changelog --release <X.Y.Z>".to_string());
            };
            if !crate::bump::is_semver(version) {
                return Err(format!("{version} is not a SemVer version"));
            }
            release(&path, &root.join(FRAGMENTS), version, &today())
        }
        Some("--gate") => gate_args(&args[1..]),
        Some(other) => Err(format!("unknown changelog option: {other}")),
    }
}

/// Parse the `--gate` flags and run the fragment gate.
///
/// # Errors
///
/// Returns a message when a flag is unknown, `--changed-files` is absent, or the gate
/// rejects the change.
fn gate_args(args: &[String]) -> Result<(), String> {
    let mut changed: Option<PathBuf> = None;
    let mut labels: Option<PathBuf> = None;
    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "--changed-files" => {
                let Some(value) = args.get(index + 1) else {
                    return Err("--changed-files needs a path".to_string());
                };
                changed = Some(PathBuf::from(value));
                index += 2;
            }
            "--labels" => {
                let Some(value) = args.get(index + 1) else {
                    return Err("--labels needs a path".to_string());
                };
                labels = Some(PathBuf::from(value));
                index += 2;
            }
            other => return Err(format!("unknown changelog option: {other}")),
        }
    }
    let Some(changed) = changed else {
        return Err(
            "usage: cargo xtask changelog --gate --changed-files <path> [--labels <path>]"
                .to_string(),
        );
    };
    gate(&changed, labels.as_deref())
}

/// Fail when the changelog has no `[Unreleased]` section.
///
/// # Errors
///
/// Returns a message when the file cannot be read or the heading is missing.
pub fn check(path: &Path) -> Result<(), String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    if text.contains(UNRELEASED) {
        println!("changelog has an [Unreleased] section");
        Ok(())
    } else {
        Err(format!("{}: no {UNRELEASED} section", path.display()))
    }
}

/// Move `[Unreleased]` entries and the fragments under `## [version] - date`.
///
/// # Errors
///
/// Returns a message when the file cannot be read or written, the heading is missing, a
/// fragment is malformed, or a consumed fragment cannot be deleted.
pub fn release(path: &Path, fragments_dir: &Path, version: &str, date: &str) -> Result<(), String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let fragments = read_fragments(fragments_dir)?;
    let updated = release_text_with_fragments(&text, &fragments, version, date)?;
    std::fs::write(path, updated).map_err(|e| format!("{}: {e}", path.display()))?;
    let removed = delete_fragments(fragments_dir)?;
    println!(
        "released {version} in {} and consumed {removed} fragment(s)",
        path.display()
    );
    Ok(())
}

/// The front-matter `type` of a fragment.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FragmentType {
    /// A new feature.
    Added,
    /// A change to existing behaviour.
    Changed,
    /// A deprecation.
    Deprecated,
    /// A removal.
    Removed,
    /// A bug fix.
    Fixed,
    /// A security fix.
    Security,
    /// A breaking change, rendered under **Changed**.
    Breaking,
}

impl FragmentType {
    /// Parse a front-matter `type` value.
    ///
    /// # Errors
    ///
    /// Returns a message naming the value when it is not one of the seven types.
    pub fn parse(value: &str) -> Result<Self, String> {
        match value {
            "added" => Ok(Self::Added),
            "changed" => Ok(Self::Changed),
            "deprecated" => Ok(Self::Deprecated),
            "removed" => Ok(Self::Removed),
            "fixed" => Ok(Self::Fixed),
            "security" => Ok(Self::Security),
            "breaking" => Ok(Self::Breaking),
            other => Err(format!("unknown fragment type: {other}")),
        }
    }

    /// The group heading the fragment is rendered under.
    #[must_use]
    pub fn group(self) -> &'static str {
        match self {
            Self::Added => "Added",
            Self::Changed | Self::Breaking => "Changed",
            Self::Deprecated => "Deprecated",
            Self::Removed => "Removed",
            Self::Fixed => "Fixed",
            Self::Security => "Security",
        }
    }

    /// Whether the entry carries the **Breaking:** prefix.
    #[must_use]
    pub fn is_breaking(self) -> bool {
        self == Self::Breaking
    }
}

/// One `changelog.d` fragment: its type and its body.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fragment {
    /// The front-matter type.
    pub kind: FragmentType,
    /// The entry text, without front matter and without a leading list marker.
    pub body: String,
}

/// Point `[Unreleased]` at the new tag and add a compare link for it.
fn refresh_links(text: &str, version: &str) -> String {
    let mut out = String::with_capacity(text.len() + 128);
    let mut added = false;
    for line in text.lines() {
        if line.starts_with("[Unreleased]: ") {
            out.push_str(&format!(
                "[Unreleased]: https://github.com/SoundsLikeJonny/Slate-To-UCS/compare/v{version}...HEAD\n"
            ));
            out.push_str(&format!(
                "[{version}]: https://github.com/SoundsLikeJonny/Slate-To-UCS/releases/tag/v{version}\n"
            ));
            added = true;
        } else {
            out.push_str(line);
            out.push('\n');
        }
    }
    if !added {
        out.push_str(&format!(
            "\n[Unreleased]: https://github.com/SoundsLikeJonny/Slate-To-UCS/compare/v{version}...HEAD\n"
        ));
        out.push_str(&format!(
            "[{version}]: https://github.com/SoundsLikeJonny/Slate-To-UCS/releases/tag/v{version}\n"
        ));
    }
    out
}

/// Parse a fragment's front matter and body.
///
/// # Errors
///
/// Returns a message when the front matter is missing, unterminated or carries no `type:`,
/// when the type is unknown, or when the body is empty.
pub fn parse_fragment(text: &str) -> Result<Fragment, String> {
    let rest = text
        .strip_prefix("---\n")
        .ok_or_else(|| "fragment has no front matter".to_string())?;
    let end = rest
        .find("\n---")
        .ok_or_else(|| "fragment front matter is unterminated".to_string())?;
    let front = &rest[..end];
    let body = rest[end + 4..].trim();
    let mut kind = None;
    for line in front.lines() {
        if let Some(value) = line.strip_prefix("type:") {
            kind = Some(FragmentType::parse(value.trim())?);
        }
    }
    let Some(kind) = kind else {
        return Err("fragment front matter has no type".to_string());
    };
    if body.is_empty() {
        return Err("fragment body is empty".to_string());
    }
    Ok(Fragment {
        kind,
        body: body.to_string(),
    })
}

/// Read every fragment in `dir`, sorted by path so assembly is deterministic.
///
/// # Errors
///
/// Returns a message when the directory cannot be read or a fragment is malformed.
pub fn read_fragments(dir: &Path) -> Result<Vec<Fragment>, String> {
    let mut paths = fragment_paths(dir)?;
    paths.sort();
    paths
        .iter()
        .map(|path| {
            let text =
                std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
            parse_fragment(&text).map_err(|e| format!("{}: {e}", path.display()))
        })
        .collect()
}

/// Delete every consumed fragment in `dir`, keeping the README.
///
/// # Errors
///
/// Returns a message when the directory cannot be read or a fragment cannot be removed.
pub fn delete_fragments(dir: &Path) -> Result<usize, String> {
    let paths = fragment_paths(dir)?;
    for path in &paths {
        std::fs::remove_file(path).map_err(|e| format!("{}: {e}", path.display()))?;
    }
    Ok(paths.len())
}

/// Every fragment file in `dir`, excluding the README.
///
/// # Errors
///
/// Returns a message when the directory cannot be read.
fn fragment_paths(dir: &Path) -> Result<Vec<PathBuf>, String> {
    let entries = std::fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let mut paths = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|e| format!("{}: {e}", dir.display()))?;
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().to_string();
        if path.extension().is_some_and(|e| e == "md") && name != FRAGMENTS_README {
            paths.push(path);
        }
    }
    Ok(paths)
}

/// Today's date in `YYYY-MM-DD`, from the system clock.
fn today() -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let days = now / 86_400;
    let (year, month, day) = civil_from_days(i64::try_from(days).unwrap_or(0));
    format!("{year:04}-{month:02}-{day:02}")
}

/// Assemble `[Unreleased]` and the fragments under `## [version] - date`.
///
/// # Errors
///
/// Returns a message when the `[Unreleased]` heading is missing.
pub fn release_text_with_fragments(
    text: &str,
    fragments: &[Fragment],
    version: &str,
    date: &str,
) -> Result<String, String> {
    let Some(start) = text.find(UNRELEASED) else {
        return Err(format!("no {UNRELEASED} section"));
    };
    let body_start = start + UNRELEASED.len();
    let rest = &text[body_start..];
    let body_end = rest.find("\n## [").unwrap_or(rest.len());

    let mut groups = parse_groups(rest[..body_end].trim_end());
    for fragment in fragments {
        push_group(&mut groups, fragment.kind.group(), fragment_entry(fragment));
    }

    let mut out = String::with_capacity(text.len() + 256);
    out.push_str(&text[..start]);
    out.push_str(UNRELEASED);
    out.push_str("\n\n");
    out.push_str(&format!("## [{version}] - {date}\n\n"));
    out.push_str(&render_groups(&groups));
    out.push_str("\n\n");
    out.push_str(rest[body_end..].trim_start_matches('\n'));

    Ok(refresh_links(&out, version))
}

/// Split a section body into its `### ` groups, merging repeated headings.
fn parse_groups(body: &str) -> Vec<(String, Vec<String>)> {
    let mut groups: Vec<(String, Vec<String>)> = Vec::new();
    let mut current: Option<usize> = None;
    for line in body.lines() {
        if let Some(title) = line.strip_prefix("### ") {
            let title = title.trim().to_string();
            push_group(&mut groups, &title, Vec::new());
            current = groups.iter().position(|(name, _)| *name == title);
        } else if let Some(index) = current {
            groups[index].1.push(line.to_string());
        }
    }
    groups
}

/// Append `lines` to the group named `title`, creating it when absent.
fn push_group(groups: &mut Vec<(String, Vec<String>)>, title: &str, lines: Vec<String>) {
    let mut lines = lines;
    while lines.first().is_some_and(|line| line.trim().is_empty()) {
        lines.remove(0);
    }
    if let Some(existing) = groups.iter_mut().find(|(name, _)| name == title) {
        while existing.1.last().is_some_and(|line| line.trim().is_empty()) {
            existing.1.pop();
        }
        existing.1.extend(lines);
    } else {
        groups.push((title.to_string(), lines));
    }
}

/// Render groups in the AGENTS.md §8 order, then any unrecognised group.
fn render_groups(groups: &[(String, Vec<String>)]) -> String {
    let mut ordered: Vec<&(String, Vec<String>)> = Vec::new();
    for name in GROUPS {
        if let Some(group) = groups.iter().find(|(title, _)| title == name) {
            ordered.push(group);
        }
    }
    for group in groups {
        if !GROUPS.contains(&group.0.as_str()) {
            ordered.push(group);
        }
    }

    let mut out = String::new();
    for (title, lines) in ordered {
        let body = lines.join("\n");
        let body = body.trim();
        if body.is_empty() {
            continue;
        }
        if !out.is_empty() {
            out.push('\n');
        }
        out.push_str(&format!("### {title}\n{body}\n"));
    }
    out.trim_end().to_string()
}

/// Render a fragment body as a list entry, indenting continuation lines.
fn fragment_entry(fragment: &Fragment) -> Vec<String> {
    let mut lines = fragment.body.lines();
    let Some(first) = lines.next() else {
        return Vec::new();
    };
    let prefix = if fragment.kind.is_breaking() {
        "- **Breaking:** "
    } else {
        "- "
    };
    let mut out = vec![format!("{prefix}{first}")];
    for line in lines {
        if line.trim().is_empty() {
            out.push(String::new());
        } else {
            out.push(format!("  {line}"));
        }
    }
    out
}

/// Convert days since the Unix epoch to a civil date.
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (
        if m <= 2 { y + 1 } else { y },
        u32::try_from(m).unwrap_or(1),
        u32::try_from(d).unwrap_or(1),
    )
}

/// Fail a change that touches a gated path without adding a fragment.
///
/// # Errors
///
/// Returns a message when a list cannot be read, or when a gated path changed and no
/// fragment was added and the `skip-changelog` label is absent.
pub fn gate(changed_files: &Path, labels: Option<&Path>) -> Result<(), String> {
    let changed = read_changed_files(changed_files)?;
    let labels = match labels {
        Some(path) => read_labels(path)?,
        None => Vec::new(),
    };
    let gated: Vec<&String> = changed
        .iter()
        .filter(|path| GATED_PREFIXES.iter().any(|prefix| path.starts_with(prefix)))
        .collect();
    if gated.is_empty() {
        println!("no gated path changed, so no fragment is required");
        return Ok(());
    }
    if labels.iter().any(|label| label == SKIP_LABEL) {
        println!("{SKIP_LABEL} label present, so no fragment is required");
        return Ok(());
    }
    if changed.iter().any(|path| is_fragment(path)) {
        println!("a changelog fragment is present");
        return Ok(());
    }
    Err(format!(
        "{} gated path(s) changed but {FRAGMENTS}/ holds no new fragment; add \
         {FRAGMENTS}/<pr>-<slug>.md or label the pull request {SKIP_LABEL}",
        gated.len()
    ))
}

/// Whether a repository-relative path is a fragment rather than the README.
fn is_fragment(path: &str) -> bool {
    let Some(name) = path.strip_prefix(&format!("{FRAGMENTS}/")) else {
        return false;
    };
    name.ends_with(".md") && !name.contains('/') && name != FRAGMENTS_README
}

/// Read a newline-separated changed-file list, normalising separators.
///
/// # Errors
///
/// Returns a message when the file cannot be read.
fn read_changed_files(path: &Path) -> Result<Vec<String>, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(text
        .lines()
        .map(|line| line.trim().replace('\\', "/"))
        .filter(|line| !line.is_empty())
        .collect())
}

/// Read a JSON array of pull-request label names.
///
/// # Errors
///
/// Returns a message when the file cannot be read or is not an array of strings.
fn read_labels(path: &Path) -> Result<Vec<String>, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let value: serde_json::Value =
        serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))?;
    let Some(items) = value.as_array() else {
        return Err(format!("{}: labels must be a JSON array", path.display()));
    };
    items
        .iter()
        .map(|item| {
            item.as_str()
                .map(str::to_string)
                .ok_or_else(|| format!("{}: every label must be a string", path.display()))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "# Changelog\n\n## [Unreleased]\n\n### Added\n- a thing\n\n## [0.1.0] - 2026-01-01\n\n### Added\n- old thing\n\n[Unreleased]: https://example/compare/v0.1.0...HEAD\n[0.1.0]: https://example/tag/v0.1.0\n";

    #[test]
    fn check_accepts_a_changelog_with_unreleased() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("CHANGELOG.md");
        std::fs::write(&path, SAMPLE).expect("write");

        assert!(check(&path).is_ok());
    }

    #[test]
    fn check_rejects_a_changelog_without_unreleased() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("CHANGELOG.md");
        std::fs::write(&path, "# Changelog\n").expect("write");

        assert!(check(&path).is_err());
    }

    #[test]
    fn release_moves_entries_under_a_dated_heading() {
        let updated =
            release_text_with_fragments(SAMPLE, &[], "0.2.0", "2026-11-14").expect("released");

        assert!(updated.contains("## [0.2.0] - 2026-11-14"), "got {updated}");
        assert!(updated.contains("- a thing"));
        assert!(updated.contains("## [0.1.0] - 2026-01-01"));
    }

    #[test]
    fn release_leaves_an_empty_unreleased_section() {
        let updated =
            release_text_with_fragments(SAMPLE, &[], "0.2.0", "2026-11-14").expect("released");

        let unreleased_at = updated.find(UNRELEASED).expect("heading");
        let next = updated[unreleased_at + UNRELEASED.len()..]
            .find("## [")
            .expect("next heading");
        let between =
            &updated[unreleased_at + UNRELEASED.len()..unreleased_at + UNRELEASED.len() + next];

        assert!(between.trim().is_empty(), "unreleased body was {between:?}");
    }

    #[test]
    fn release_refreshes_the_compare_links() {
        let updated =
            release_text_with_fragments(SAMPLE, &[], "0.2.0", "2026-11-14").expect("released");

        assert!(updated.contains("compare/v0.2.0...HEAD"), "got {updated}");
        assert!(updated.contains(
            "[0.2.0]: https://github.com/SoundsLikeJonny/Slate-To-UCS/releases/tag/v0.2.0"
        ));
    }

    #[test]
    fn civil_dates_are_correct_at_known_points() {
        assert_eq!(civil_from_days(0), (1970, 1, 1));
        assert_eq!(civil_from_days(19_000), (2022, 1, 8));
    }

    #[test]
    fn today_looks_like_a_date() {
        let date = today();

        assert_eq!(date.len(), 10);
        assert_eq!(date.chars().filter(|c| *c == '-').count(), 2);
    }

    const FRAGMENT_ADDED: &str = "---\ntype: added\n---\n\nA new thing.\n";
    const FRAGMENT_FIXED: &str = "---\ntype: fixed\n---\n\nA fixed thing.\n";
    const FRAGMENT_BREAKING: &str = "---\ntype: breaking\n---\n\nThe contract changed.\n";

    fn fragment(text: &str) -> Fragment {
        parse_fragment(text).expect("fragment")
    }

    fn gate_fixture(files: &[&str], labels: Option<&str>) -> Result<(), String> {
        let dir = tempfile::tempdir().expect("temp dir");
        let changed = dir.path().join("changed.txt");
        std::fs::write(&changed, files.join("\n")).expect("write");
        let labels_path = labels.map(|text| {
            let path = dir.path().join("labels.json");
            std::fs::write(&path, text).expect("write");
            path
        });
        gate(&changed, labels_path.as_deref())
    }

    #[test]
    fn fragments_assemble_in_the_group_order() {
        let fragments = [
            fragment(FRAGMENT_FIXED),
            fragment(FRAGMENT_BREAKING),
            fragment(FRAGMENT_ADDED),
        ];

        let updated =
            release_text_with_fragments(SAMPLE, &fragments, "0.2.0", "2026-11-14").expect("ok");

        let added = updated.find("### Added").expect("added");
        let changed = updated.find("### Changed").expect("changed");
        let fixed = updated.find("### Fixed").expect("fixed");
        assert!(added < changed && changed < fixed, "got {updated}");
        assert!(updated.contains("- a thing"), "got {updated}");
        assert!(updated.contains("- A new thing."), "got {updated}");
        assert!(
            updated.contains("- **Breaking:** The contract changed."),
            "got {updated}"
        );
        assert!(updated.contains("- A fixed thing."), "got {updated}");
    }

    #[test]
    fn merged_groups_have_no_blank_line_between_entries() {
        let sample = "# Changelog\n\n## [Unreleased]\n\n### Added\n- first\n\n### Added\n- second\n\n[Unreleased]: https://example/compare/v0.1.0...HEAD\n";

        let updated = release_text_with_fragments(sample, &[], "0.2.0", "d").expect("ok");

        assert!(
            updated.contains("### Added\n- first\n- second"),
            "got {updated}"
        );
    }

    #[test]
    fn empty_groups_are_omitted() {
        let updated =
            release_text_with_fragments(SAMPLE, &[fragment(FRAGMENT_ADDED)], "0.2.0", "d")
                .expect("ok");

        assert!(!updated.contains("### Security"), "got {updated}");
        assert!(!updated.contains("### Removed"), "got {updated}");
    }

    #[test]
    fn fragments_are_read_in_file_name_order() {
        let dir = tempfile::tempdir().expect("temp dir");
        std::fs::write(dir.path().join("b-second.md"), FRAGMENT_FIXED).expect("write");
        std::fs::write(dir.path().join("a-first.md"), FRAGMENT_ADDED).expect("write");
        std::fs::write(dir.path().join(FRAGMENTS_README), "# Fragments\n").expect("write");

        let fragments = read_fragments(dir.path()).expect("read");

        assert_eq!(fragments.len(), 2);
        assert_eq!(fragments[0].kind, FragmentType::Added);
        assert_eq!(fragments[1].kind, FragmentType::Fixed);
    }

    #[test]
    fn release_deletes_the_consumed_fragments_and_keeps_the_readme() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("CHANGELOG.md");
        std::fs::write(&path, SAMPLE).expect("write");
        let fragments = dir.path().join(FRAGMENTS);
        std::fs::create_dir(&fragments).expect("mkdir");
        std::fs::write(fragments.join("1-added.md"), FRAGMENT_ADDED).expect("write");
        std::fs::write(fragments.join(FRAGMENTS_README), "# Fragments\n").expect("write");

        release(&path, &fragments, "0.2.0", "2026-11-14").expect("released");

        assert!(!fragments.join("1-added.md").exists());
        assert!(fragments.join(FRAGMENTS_README).exists());
        let text = std::fs::read_to_string(&path).expect("read");
        assert!(text.contains("- A new thing."), "got {text}");
    }

    #[test]
    fn release_refreshes_the_compare_links_with_fragments() {
        let updated =
            release_text_with_fragments(SAMPLE, &[fragment(FRAGMENT_ADDED)], "0.2.0", "d")
                .expect("ok");

        assert!(updated.contains("compare/v0.2.0...HEAD"), "got {updated}");
        assert!(
            updated.contains("[0.2.0]: https://github.com/SoundsLikeJonny/Slate-To-UCS/releases"),
            "got {updated}"
        );
    }

    #[test]
    fn release_with_fragments_without_unreleased_is_an_error() {
        assert!(release_text_with_fragments("# Changelog\n", &[], "0.2.0", "d").is_err());
    }

    #[test]
    fn a_fragment_without_front_matter_is_an_error() {
        assert!(parse_fragment("no front matter\n").is_err());
    }

    #[test]
    fn a_fragment_with_an_unterminated_front_matter_is_an_error() {
        assert!(parse_fragment("---\ntype: added\n").is_err());
    }

    #[test]
    fn a_fragment_with_an_unknown_type_is_an_error() {
        assert!(parse_fragment("---\ntype: nope\n---\n\nbody\n").is_err());
    }

    #[test]
    fn a_fragment_without_a_type_is_an_error() {
        assert!(parse_fragment("---\ntitle: x\n---\n\nbody\n").is_err());
    }

    #[test]
    fn a_fragment_with_an_empty_body_is_an_error() {
        assert!(parse_fragment("---\ntype: added\n---\n\n").is_err());
    }

    #[test]
    fn the_gate_passes_when_no_gated_path_changed() {
        assert!(gate_fixture(&["docs/PLAN.md"], None).is_ok());
    }

    #[test]
    fn the_gate_fails_a_gated_change_without_a_fragment() {
        assert!(gate_fixture(&["crates/slate-ucs/src/lib.rs"], None).is_err());
    }

    #[test]
    fn the_gate_passes_a_gated_change_with_a_fragment() {
        assert!(gate_fixture(
            &["crates/slate-ucs/src/lib.rs", "changelog.d/42-thing.md"],
            None
        )
        .is_ok());
    }

    #[test]
    fn the_gate_ignores_the_fragment_readme() {
        assert!(gate_fixture(&["tools/xtask/src/main.rs", "changelog.d/README.md"], None).is_err());
    }

    #[test]
    fn the_gate_honours_the_skip_label() {
        assert!(gate_fixture(
            &["apps/desktop/src/app/Queue.tsx"],
            Some("[\"skip-changelog\"]")
        )
        .is_ok());
    }

    #[test]
    fn the_gate_rejects_a_label_file_that_is_not_an_array() {
        assert!(gate_fixture(&["tools/xtask/src/main.rs"], Some("{}")).is_err());
    }

    #[test]
    fn the_gate_accepts_windows_separators() {
        assert!(gate_fixture(
            &["crates\\slate-ucs\\src\\lib.rs", "changelog.d\\42-thing.md"],
            None
        )
        .is_ok());
    }

    #[test]
    fn gate_args_requires_changed_files() {
        assert!(gate_args(&[]).is_err());
        assert!(gate_args(&["--labels".to_string(), "l.json".to_string()]).is_err());
        assert!(gate_args(&["--nope".to_string()]).is_err());
        assert!(gate_args(&["--changed-files".to_string()]).is_err());
    }

    #[test]
    fn an_unknown_option_is_an_error() {
        assert!(run(&["--nope".to_string()]).is_err());
    }

    #[test]
    fn the_repository_changelog_passes_the_check() {
        assert!(check(&repo_root().join("CHANGELOG.md")).is_ok());
    }
}
