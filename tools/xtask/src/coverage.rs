//! `cargo xtask coverage`: enforce the per-crate line floors from `docs/TESTING.md`.
//!
//! Each crate is measured on its own so a regression names the crate that caused it
//! instead of only moving a workspace total. `cargo llvm-cov` reports line, function and
//! region coverage and has no branch metric, so the branch floors in the testing
//! standard are not enforced here.

use std::path::Path;
use std::process::Command;

use crate::repo_root;

/// One crate's line floor, as the coverage table in `docs/TESTING.md` states it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Floor {
    /// The Cargo package name, passed to `cargo llvm-cov -p`.
    pub package: &'static str,
    /// The line floor in percent.
    pub lines: f64,
}

/// The per-crate line floors from `docs/TESTING.md`.
pub const FLOORS: &[Floor] = &[
    Floor {
        package: "slate-ucs",
        lines: 90.0,
    },
    Floor {
        package: "slate-tagger",
        lines: 90.0,
    },
    Floor {
        package: "slate-audio",
        lines: 85.0,
    },
    Floor {
        package: "slate-engine",
        lines: 85.0,
    },
    Floor {
        package: "xtask",
        lines: 70.0,
    },
];

/// The workspace total line floor from `docs/TESTING.md`.
pub const WORKSPACE_LINES: f64 = 85.0;

/// Run the coverage gate.
///
/// # Errors
///
/// Returns a message naming every crate below its floor, or the reason a measurement
/// could not be taken.
pub fn run(_args: &[String]) -> Result<(), String> {
    let root = repo_root();
    let out_dir = root.join("target").join("coverage");
    std::fs::create_dir_all(&out_dir).map_err(|e| format!("{}: {e}", out_dir.display()))?;

    let mut failures = Vec::new();
    for floor in FLOORS {
        let measured = measure(&root, &out_dir, &["-p", floor.package], floor.package)?;
        let (line, ok) = verdict(floor.package, measured, floor.lines);
        println!("{line}");
        if !ok {
            failures.push(line);
        }
    }

    let measured = measure(&root, &out_dir, &["--workspace"], "workspace")?;
    let (line, ok) = verdict("workspace", measured, WORKSPACE_LINES);
    println!("{line}");
    if !ok {
        failures.push(line);
    }

    println!(
        "branch floors are not measured: cargo llvm-cov has no branch metric; reports in {}",
        out_dir.display()
    );

    if failures.is_empty() {
        Ok(())
    } else {
        Err(format!("coverage below floor:\n{}", failures.join("\n")))
    }
}

/// Format one crate's result and say whether it met its floor.
#[must_use]
pub fn verdict(package: &str, measured: f64, floor: f64) -> (String, bool) {
    let ok = measured >= floor;
    let state = if ok { "ok" } else { "BELOW FLOOR" };
    (
        format!("{package:<14} {measured:6.2}% lines, floor {floor:5.2}%: {state}"),
        ok,
    )
}

/// Read the line percentage out of a `cargo llvm-cov --json --summary-only` report.
///
/// # Errors
///
/// Returns a message when the report is not JSON or carries no line total.
pub fn parse_percent(json: &str) -> Result<f64, String> {
    let value: serde_json::Value =
        serde_json::from_str(json).map_err(|e| format!("coverage report is not JSON: {e}"))?;
    value["data"][0]["totals"]["lines"]["percent"]
        .as_f64()
        .ok_or_else(|| "coverage report has no data[0].totals.lines.percent".to_string())
}

fn measure(root: &Path, out_dir: &Path, selectors: &[&str], label: &str) -> Result<f64, String> {
    let report = out_dir.join(format!("{label}.json"));
    let output = Command::new("cargo")
        .arg("llvm-cov")
        .args(selectors)
        .args(["--json", "--summary-only", "--output-path"])
        .arg(&report)
        .current_dir(root)
        .output()
        .map_err(|e| format!("cargo llvm-cov is not installed or not on PATH: {e}"))?;
    if !output.status.success() {
        return Err(format!(
            "cargo llvm-cov {} failed:\n{}",
            selectors.join(" "),
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    let text =
        std::fs::read_to_string(&report).map_err(|e| format!("{}: {e}", report.display()))?;
    parse_percent(&text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn floors_match_the_testing_standard() {
        let expected = [
            ("slate-ucs", 90.0),
            ("slate-tagger", 90.0),
            ("slate-audio", 85.0),
            ("slate-engine", 85.0),
            ("xtask", 70.0),
        ];

        let actual: Vec<(&str, f64)> = FLOORS.iter().map(|f| (f.package, f.lines)).collect();

        assert_eq!(
            actual, expected,
            "docs/TESTING.md is the source of the floors"
        );
        assert_eq!(WORKSPACE_LINES, 85.0);
    }

    #[test]
    fn parses_the_line_percent_from_a_summary() {
        let json = r#"{"data":[{"totals":{"lines":{"count":10,"covered":9,"percent":91.5}}}]}"#;

        let percent = parse_percent(json).unwrap();

        assert!((percent - 91.5).abs() < f64::EPSILON, "got {percent}");
    }

    #[test]
    fn rejects_a_report_without_a_line_total() {
        let json = r#"{"data":[{"totals":{}}]}"#;

        let err = parse_percent(json).unwrap_err();

        assert!(err.contains("totals.lines.percent"), "got {err}");
    }

    #[test]
    fn rejects_a_report_that_is_not_json() {
        let err = parse_percent("not json").unwrap_err();

        assert!(err.starts_with("coverage report is not JSON"), "got {err}");
    }

    #[test]
    fn reports_a_crate_below_its_floor() {
        let (line, ok) = verdict("slate-audio", 84.99, 85.0);

        assert!(!ok, "84.99% must not satisfy an 85% floor");
        assert!(line.contains("BELOW FLOOR"), "got {line}");
        assert!(line.contains("84.99"), "got {line}");
    }

    #[test]
    fn reports_a_crate_at_its_floor_as_met() {
        let (line, ok) = verdict("slate-ucs", 90.0, 90.0);

        assert!(ok, "a crate exactly on its floor passes");
        assert!(line.ends_with("ok"), "got {line}");
    }
}
