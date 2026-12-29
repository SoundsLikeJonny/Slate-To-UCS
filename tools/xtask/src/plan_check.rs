//! `cargo xtask plan-check`: validate the structure of `docs/TASKS.md`.
//!
//! The plan is the work queue every agent reads, so a broken row is a broken instruction.
//! The check is structural only: it never judges whether a task is a good idea.

use std::collections::BTreeSet;
use std::path::Path;

use crate::repo_root;

/// The number of task rows the plan must contain.
const TASK_COUNT: usize = 101;

/// Run the plan structure check.
///
/// # Errors
///
/// Returns a message listing every structural defect in the plan.
pub fn run(_args: &[String]) -> Result<(), String> {
    check_plan(&repo_root())
}

/// Check `docs/TASKS.md` under `root` and the role files it names.
///
/// # Errors
///
/// Returns a message listing every defect: a wrong task count, a duplicate or
/// out-of-sequence ID, a dependency that is missing or not earlier, a role with no
/// file in `.agents/agents/`, an empty acceptance cell or a status that is not a
/// checkbox.
pub fn check_plan(root: &Path) -> Result<(), String> {
    let plan = root.join("docs").join("TASKS.md");
    let text = std::fs::read_to_string(&plan).map_err(|e| format!("{}: {e}", plan.display()))?;
    let rows = parse_rows(&text);
    let problems = validate(&rows, &root.join(".agents").join("agents"));
    if problems.is_empty() {
        println!(
            "plan lists {} tasks with unique IDs, earlier dependencies, known roles and acceptance",
            rows.len()
        );
        Ok(())
    } else {
        Err(problems.join("\n"))
    }
}

/// One task row from the plan table.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Row {
    id: String,
    deps: Vec<String>,
    roles: Vec<String>,
    acceptance: String,
    status: String,
}

/// Every task row in the document, in file order.
fn parse_rows(text: &str) -> Vec<Row> {
    text.lines().filter_map(parse_row).collect()
}

/// One row, or `None` when the line is not a task row.
///
/// A task row has six cells. The owner-decision table also starts a row with a task ID,
/// but it has three cells, so the cell count rejects it.
fn parse_row(line: &str) -> Option<Row> {
    if !line.trim_start().starts_with('|') {
        return None;
    }
    let cells: Vec<&str> = line.split('|').map(str::trim).collect();
    if cells.len() < 7 {
        return None;
    }
    let id = *cells.get(1)?;
    if !is_task_id(id) {
        return None;
    }
    Some(Row {
        id: id.to_string(),
        deps: split_list(cells.get(3).copied().unwrap_or("")),
        roles: split_list(cells.get(4).copied().unwrap_or("")),
        acceptance: cells.get(5).copied().unwrap_or("").to_string(),
        status: cells.get(6).copied().unwrap_or("").to_string(),
    })
}

/// A comma-separated cell, with the empty-dependency placeholder dropped.
fn split_list(cell: &str) -> Vec<String> {
    cell.split(',')
        .map(str::trim)
        .filter(|item| !item.is_empty() && *item != "—" && *item != "-")
        .map(str::to_string)
        .collect()
}

/// Whether `value` is exactly `T` followed by three digits.
fn is_task_id(value: &str) -> bool {
    value.len() == 4 && value.starts_with('T') && value[1..].bytes().all(|b| b.is_ascii_digit())
}

/// The numeric part of a task ID, or `None` when it is not a task ID.
fn task_number(value: &str) -> Option<u32> {
    if is_task_id(value) {
        value[1..].parse().ok()
    } else {
        None
    }
}

/// Every structural defect in `rows`, one message per defect.
fn validate(rows: &[Row], roles_dir: &Path) -> Vec<String> {
    let mut problems: Vec<String> = Vec::new();

    if rows.len() != TASK_COUNT {
        problems.push(format!(
            "the plan has {} task rows, expected {TASK_COUNT}",
            rows.len()
        ));
    }

    let mut seen: BTreeSet<&str> = BTreeSet::new();
    for row in rows {
        if !seen.insert(row.id.as_str()) {
            problems.push(format!("duplicate task ID {}", row.id));
        }
    }

    for (index, row) in rows.iter().enumerate() {
        let expected = format!("T{:03}", index + 1);
        if row.id != expected {
            problems.push(format!(
                "task row {} has ID {}, expected {expected}",
                index + 1,
                row.id
            ));
        }
    }

    let known: BTreeSet<&str> = rows.iter().map(|row| row.id.as_str()).collect();
    for row in rows {
        let own = task_number(&row.id);
        for dep in &row.deps {
            match task_number(dep) {
                None => problems.push(format!(
                    "{} depends on {dep}, which is not a task ID",
                    row.id
                )),
                Some(_) if !known.contains(dep.as_str()) => {
                    problems.push(format!("{} depends on {dep}, which does not exist", row.id))
                }
                Some(number) => {
                    if own.is_some_and(|own| number >= own) {
                        problems.push(format!("{} depends on {dep}, which is not earlier", row.id));
                    }
                }
            }
        }
    }

    for row in rows {
        if row.roles.is_empty() {
            problems.push(format!("{} has no role", row.id));
        }
        for role in &row.roles {
            if !roles_dir.join(format!("{role}.md")).is_file() {
                problems.push(format!(
                    "{} names role `{role}`, which has no file in .agents/agents",
                    row.id
                ));
            }
        }
    }

    for row in rows {
        if row.acceptance.is_empty() {
            problems.push(format!("{} has no acceptance cell", row.id));
        }
        if row.status != "[ ]" && row.status != "[x]" {
            problems.push(format!(
                "{} has status `{}`, expected `[ ]` or `[x]`",
                row.id, row.status
            ));
        }
    }

    problems
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROLES: [&str; 6] = [
        "implementer",
        "planner",
        "refactorer",
        "reviewer",
        "rule-auditor",
        "security-reviewer",
    ];

    fn plan_row(id: &str, deps: &str, role: &str, acceptance: &str, status: &str) -> String {
        format!("| {id} | task | {deps} | {role} | {acceptance} | {status} |")
    }

    fn valid_rows() -> Vec<String> {
        (1..=TASK_COUNT)
            .map(|n| plan_row(&format!("T{n:03}"), "—", "implementer", "a command", "[ ]"))
            .collect()
    }

    fn fixture(rows: &[String]) -> tempfile::TempDir {
        let dir = tempfile::tempdir().expect("temp dir");
        let docs = dir.path().join("docs");
        let agents = dir.path().join(".agents").join("agents");
        std::fs::create_dir_all(&docs).expect("mkdir");
        std::fs::create_dir_all(&agents).expect("mkdir");
        for role in ROLES {
            std::fs::write(agents.join(format!("{role}.md")), "# role\n").expect("write");
        }
        let mut text = String::from(
            "# plan\n\n| ID | Task | Deps | Role | Acceptance / verification | Status |\n\
             |---|---|---|---|---|---|\n",
        );
        for row in rows {
            text.push_str(row);
            text.push('\n');
        }
        std::fs::write(docs.join("TASKS.md"), text).expect("write");
        dir
    }

    #[test]
    fn parses_task_rows_and_ignores_other_tables() {
        let text = "\
| ID | Task | Deps | Role | Acceptance / verification | Status |
|---|---|---|---|---|---|
| T001 | a | — | implementer | ok | [ ] |
| T004, T037, T079 | possible PR | | | | |
| Foundations | T001–T006 | plan-check | | | |
";

        let rows = parse_rows(text);

        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].id, "T001");
    }

    #[test]
    fn splits_dependencies_and_roles() {
        let row =
            parse_row("| T013 | a | T007, T008, T012 | implementer | ok | [x] |").expect("row");

        assert_eq!(row.deps, vec!["T007", "T008", "T012"]);
        assert_eq!(row.roles, vec!["implementer"]);
        assert_eq!(row.status, "[x]");
    }

    #[test]
    fn an_empty_dependency_cell_has_no_dependencies() {
        let row = parse_row("| T001 | a | — | implementer | ok | [ ] |").expect("row");

        assert!(row.deps.is_empty());
    }

    #[test]
    fn a_row_with_a_missing_status_cell_keeps_an_empty_status() {
        let row = parse_row("| T001 | a | — | implementer | ok |").expect("row");

        assert_eq!(row.acceptance, "ok");
        assert!(row.status.is_empty());
    }

    #[test]
    fn a_line_that_is_not_a_table_row_is_ignored() {
        assert!(parse_row("T001 is not a row").is_none());
        assert!(parse_row("| ID | Task |").is_none());
        assert!(parse_row("| T01 | a | — | implementer | ok | [ ] |").is_none());
        assert!(parse_row("| T070 | owner confirms the licence |").is_none());
        assert!(parse_row("| T001 | a | — | implementer |").is_none());
    }

    #[test]
    fn the_repository_plan_passes() {
        assert!(check_plan(&repo_root()).is_ok());
    }

    #[test]
    fn a_complete_fixture_passes() {
        let dir = fixture(&valid_rows());

        assert!(check_plan(dir.path()).is_ok());
    }

    #[test]
    fn a_missing_plan_file_is_an_error() {
        let dir = tempfile::tempdir().expect("temp dir");

        let err = check_plan(dir.path()).expect_err("no plan");

        assert!(err.contains("TASKS.md"), "got {err}");
    }

    #[test]
    fn a_wrong_task_count_is_reported() {
        let mut rows = valid_rows();
        rows.pop();
        let dir = fixture(&rows);

        let err = check_plan(dir.path()).expect_err("99 rows");

        assert!(err.contains("100 task rows, expected 101"), "got {err}");
    }

    #[test]
    fn a_duplicate_id_is_reported() {
        let mut rows = valid_rows();
        rows[1] = plan_row("T001", "—", "implementer", "a command", "[ ]");
        let dir = fixture(&rows);

        let err = check_plan(dir.path()).expect_err("duplicate");

        assert!(err.contains("duplicate task ID T001"), "got {err}");
    }

    #[test]
    fn a_gap_in_the_ids_is_reported() {
        let mut rows = valid_rows();
        rows[1] = plan_row("T042", "—", "implementer", "a command", "[ ]");
        let dir = fixture(&rows);

        let err = check_plan(dir.path()).expect_err("gap");

        assert!(
            err.contains("task row 2 has ID T042, expected T002"),
            "got {err}"
        );
    }

    #[test]
    fn a_forward_dependency_is_reported() {
        let mut rows = valid_rows();
        rows[0] = plan_row("T001", "T002", "implementer", "a command", "[ ]");
        let dir = fixture(&rows);

        let err = check_plan(dir.path()).expect_err("forward");

        assert!(
            err.contains("T001 depends on T002, which is not earlier"),
            "got {err}"
        );
    }

    #[test]
    fn a_self_dependency_is_reported() {
        let mut rows = valid_rows();
        rows[4] = plan_row("T005", "T005", "implementer", "a command", "[ ]");
        let dir = fixture(&rows);

        let err = check_plan(dir.path()).expect_err("self");

        assert!(
            err.contains("T005 depends on T005, which is not earlier"),
            "got {err}"
        );
    }

    #[test]
    fn a_missing_dependency_is_reported() {
        let mut rows = valid_rows();
        rows[9] = plan_row("T010", "T999", "implementer", "a command", "[ ]");
        let dir = fixture(&rows);

        let err = check_plan(dir.path()).expect_err("missing dep");

        assert!(
            err.contains("T010 depends on T999, which does not exist"),
            "got {err}"
        );
    }

    #[test]
    fn a_dependency_that_is_not_a_task_id_is_reported() {
        let mut rows = valid_rows();
        rows[9] = plan_row("T010", "T01", "implementer", "a command", "[ ]");
        let dir = fixture(&rows);

        let err = check_plan(dir.path()).expect_err("bad dep");

        assert!(
            err.contains("T010 depends on T01, which is not a task ID"),
            "got {err}"
        );
    }

    #[test]
    fn an_unknown_role_is_reported() {
        let mut rows = valid_rows();
        rows[0] = plan_row("T001", "—", "architect", "a command", "[ ]");
        let dir = fixture(&rows);

        let err = check_plan(dir.path()).expect_err("unknown role");

        assert!(err.contains("T001 names role `architect`"), "got {err}");
        assert!(err.contains(".agents/agents"), "got {err}");
    }

    #[test]
    fn a_missing_role_cell_is_reported() {
        let mut rows = valid_rows();
        rows[0] = plan_row("T001", "—", "", "a command", "[ ]");
        let dir = fixture(&rows);

        let err = check_plan(dir.path()).expect_err("no role");

        assert!(err.contains("T001 has no role"), "got {err}");
    }

    #[test]
    fn a_missing_acceptance_cell_is_reported() {
        let mut rows = valid_rows();
        rows[0] = plan_row("T001", "—", "implementer", "", "[ ]");
        let dir = fixture(&rows);

        let err = check_plan(dir.path()).expect_err("no acceptance");

        assert!(err.contains("T001 has no acceptance cell"), "got {err}");
    }

    #[test]
    fn a_status_that_is_not_a_checkbox_is_reported() {
        let mut rows = valid_rows();
        rows[0] = plan_row("T001", "—", "implementer", "a command", "done");
        let dir = fixture(&rows);

        let err = check_plan(dir.path()).expect_err("bad status");

        assert!(err.contains("T001 has status `done`"), "got {err}");
    }

    #[test]
    fn a_checked_status_is_accepted() {
        let mut rows = valid_rows();
        rows[0] = plan_row("T001", "—", "implementer", "a command", "[x]");
        let dir = fixture(&rows);

        assert!(check_plan(dir.path()).is_ok());
    }

    #[test]
    fn every_problem_is_reported_not_just_the_first() {
        let mut rows = valid_rows();
        rows[0] = plan_row("T001", "T002", "architect", "", "done");
        let dir = fixture(&rows);

        let err = check_plan(dir.path()).expect_err("several");

        assert!(err.contains("not earlier"), "got {err}");
        assert!(err.contains("names role `architect`"), "got {err}");
        assert!(err.contains("has no acceptance cell"), "got {err}");
        assert!(err.contains("has status `done`"), "got {err}");
    }
}
