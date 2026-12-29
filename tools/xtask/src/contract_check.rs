//! `cargo xtask contract-check`: verify the generated contract clients against the spec.
//!
//! Three assertions run in order: the spec digest matches the pin, every schema property has a
//! field in the Rust wire types, and the generator reproduces the committed TypeScript byte for
//! byte. The first two need no Node, so `--no-gen` holds the gate on a host without `pnpm`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde_yaml_ng::Value;

use crate::hash::sha256_hex;
use crate::repo_root;

/// The OpenAPI document, relative to the repository root.
pub const SPEC: &str = "packages/contract/openapi.yaml";

/// The digest pin, relative to the repository root.
pub const PIN: &str = "packages/contract/gen/contract.sha256";

/// The generated TypeScript client, relative to the repository root.
pub const GEN_TS: &str = "packages/contract/gen/ts";

/// The Rust wire types, relative to the repository root.
pub const RUST_TYPES: &str = "crates/slate-engine/src/types.rs";

/// Schemas the client builds itself, so they have no Rust struct to match.
pub const REQUEST_SCHEMAS: &[&str] = &["PredictRequest", "ParseRequest"];

/// Run the contract check against the repository.
///
/// # Errors
///
/// Returns a message when an option is unknown or an assertion has drifted.
pub fn run(args: &[String]) -> Result<(), String> {
    let mut with_generator = true;
    for arg in args {
        match arg.as_str() {
            "--no-gen" => with_generator = false,
            other => return Err(format!("unknown contract-check option: {other}")),
        }
    }
    let root = repo_root();
    let generator = generator_from_env();
    if with_generator {
        check_in(&root, &generator)
    } else {
        check_in_with(&root, &generator, false)
    }
}

/// Regenerate the pin and the committed client from the spec.
///
/// # Errors
///
/// Returns a message when an option is unknown, the generator fails or a write fails.
pub fn run_gen(args: &[String]) -> Result<(), String> {
    if let Some(other) = args.first() {
        return Err(format!("unknown contract-gen option: {other}"));
    }
    regenerate_in(&repo_root(), &generator_from_env())
}

/// Verify the spec digest, the generated client and the Rust types under `root`.
///
/// # Errors
///
/// Returns a message naming the first assertion that failed.
pub fn check_in(root: &Path, generator: &str) -> Result<(), String> {
    check_in_with(root, generator, true)
}

/// Verify the digest and the Rust types, then the generated client when `with_generator` is set.
///
/// # Errors
///
/// Returns a message naming the first assertion that failed.
fn check_in_with(root: &Path, generator: &str, with_generator: bool) -> Result<(), String> {
    let spec_path = root.join(SPEC);
    if !spec_path.is_file() {
        return Err(format!("{} is missing", spec_path.display()));
    }
    let digest = digest_of(&spec_path)?;
    let pin = read_pin(&root.join(PIN))?;
    if digest != pin {
        return Err(format!(
            "{SPEC} has digest {digest} but {PIN} pins {pin}; run cargo xtask contract-gen"
        ));
    }

    let spec = read_spec(&spec_path)?;
    let schemas = check_rust_parity(root, &spec)?;
    if !with_generator {
        println!("contract ok: {SPEC} {digest}, {schemas} schema(s) match {RUST_TYPES}");
        return Ok(());
    }

    let out = tempfile::tempdir().map_err(|e| format!("temp dir: {e}"))?;
    run_generator(root, generator, out.path())?;
    let compared = compare_generated(root, out.path())?;

    println!("contract ok: {SPEC} {digest}, {compared} generated file(s) match");
    Ok(())
}

/// Regenerate the pin and the committed client under `root`.
///
/// # Errors
///
/// Returns a message when the generator fails or a write fails.
pub fn regenerate_in(root: &Path, generator: &str) -> Result<(), String> {
    let spec = root.join(SPEC);
    if !spec.is_file() {
        return Err(format!("{} is missing", spec.display()));
    }

    let out = tempfile::tempdir().map_err(|e| format!("temp dir: {e}"))?;
    run_generator(root, generator, out.path())?;
    if files_under(out.path())?.is_empty() {
        return Err(format!("{generator} produced no files"));
    }
    let target = root.join(GEN_TS);
    if target.exists() {
        std::fs::remove_dir_all(&target).map_err(|e| format!("{}: {e}", target.display()))?;
    }
    let copied = copy_tree(out.path(), &target)?;
    let digest = digest_of(&spec)?;
    write_pin(&root.join(PIN), &digest)?;

    println!("contract generated: {SPEC} {digest}, {copied} file(s) written to {GEN_TS}");
    Ok(())
}

/// Lower-case hex SHA-256 of the file at `path`.
///
/// # Errors
///
/// Returns a message when the file cannot be read.
pub fn digest_of(path: &Path) -> Result<String, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(sha256_hex(&bytes))
}

/// Read and validate the digest pin at `path`.
///
/// # Errors
///
/// Returns a message when the file is missing or is not a lower-case hex SHA-256.
pub fn read_pin(path: &Path) -> Result<String, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let pin = text.trim();
    let is_hex = pin.len() == 64 && pin.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
    if !is_hex {
        return Err(format!(
            "{} is not a lower-case hex SHA-256: {pin:?}",
            path.display()
        ));
    }
    Ok(pin.to_string())
}

/// Write `digest` to the pin at `path`, creating the parent directory.
///
/// # Errors
///
/// Returns a message when the directory or the file cannot be written.
pub fn write_pin(path: &Path, digest: &str) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    }
    std::fs::write(path, format!("{digest}\n")).map_err(|e| format!("{}: {e}", path.display()))
}

/// Compare a freshly generated tree against the committed one.
///
/// # Errors
///
/// Returns a message naming the first missing, differing or extra file.
pub fn compare_generated(root: &Path, generated: &Path) -> Result<usize, String> {
    let produced = files_under(generated)?;
    if produced.is_empty() {
        return Err(format!("{} produced no files", generated.display()));
    }
    let committed = files_under(&root.join(GEN_TS))?;

    for (relative, path) in &produced {
        let Some(existing) = committed.get(relative) else {
            return Err(format!(
                "{GEN_TS}/{relative} is missing; run cargo xtask contract-gen"
            ));
        };
        let want = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let got = std::fs::read(existing).map_err(|e| format!("{}: {e}", existing.display()))?;
        if want != got {
            return Err(format!(
                "{GEN_TS}/{relative} differs from the spec; run cargo xtask contract-gen"
            ));
        }
    }
    for relative in committed.keys() {
        if !produced.contains_key(relative) {
            return Err(format!(
                "{GEN_TS}/{relative} is not produced by the generator; delete it or regenerate"
            ));
        }
    }
    Ok(produced.len())
}

/// Assert every spec schema property appears as a field of the Rust struct of the same name.
///
/// The comparison is one-way by design: a spec property with no Rust field fails, and a Rust field
/// the spec does not declare is not reported. The spec is the source of truth for the wire shape,
/// so a field it omits is not part of the contract.
///
/// # Errors
///
/// Returns a message listing the schemas and fields the Rust types are missing.
pub fn check_rust_parity(root: &Path, spec: &Value) -> Result<usize, String> {
    let schemas = schema_properties(spec)?;

    for name in REQUEST_SCHEMAS {
        if !schemas.contains_key(*name) {
            return Err(format!(
                "{SPEC} no longer declares {name}; update REQUEST_SCHEMAS"
            ));
        }
    }

    let types_path = root.join(RUST_TYPES);
    let types = std::fs::read_to_string(&types_path)
        .map_err(|e| format!("{}: {e}", types_path.display()))?;
    let mut missing = Vec::new();
    let mut checked = 0;
    for (schema, properties) in &schemas {
        if REQUEST_SCHEMAS.contains(&schema.as_str()) {
            continue;
        }
        checked += 1;
        let Some(fields) = struct_fields(&types, schema) else {
            missing.push(format!("{schema} (no pub struct {schema})"));
            continue;
        };
        for property in properties {
            if !fields.iter().any(|field| field == property) {
                missing.push(format!("{schema}.{property}"));
            }
        }
    }
    if !missing.is_empty() {
        return Err(format!(
            "{RUST_TYPES} is missing {} field(s) the spec declares: {}",
            missing.len(),
            missing.join(", ")
        ));
    }
    Ok(checked)
}

/// The `pub` field names of `pub struct <name>` in `types`, when the struct is declared.
fn struct_fields(types: &str, name: &str) -> Option<Vec<String>> {
    let needle = format!("pub struct {name}");
    let mut search = 0;
    let open = loop {
        let start = types[search..].find(&needle)? + search;
        let after = types[start + needle.len()..].chars().next();
        if !after.is_some_and(|c| c.is_alphanumeric() || c == '_') {
            break types[start..].find('{')? + start;
        }
        search = start + needle.len();
    };
    let mut depth = 0_usize;
    let mut close = None;
    for (offset, ch) in types[open..].char_indices() {
        match ch {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    close = Some(open + offset);
                    break;
                }
            }
            _ => {}
        }
    }
    let body = &types[open + 1..close?];
    let fields = body
        .lines()
        .filter_map(|line| line.trim().strip_prefix("pub "))
        .filter_map(|rest| rest.split_once(':'))
        .map(|(field, _)| field.trim().to_string())
        .collect();
    Some(fields)
}

/// Parse the OpenAPI document at `path`.
///
/// # Errors
///
/// Returns a message when the file cannot be read or is not valid YAML.
fn read_spec(path: &Path) -> Result<Value, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    serde_yaml_ng::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))
}

/// Every schema's top-level property names, with `allOf` members merged.
///
/// A nested inline object is checked for shape but contributes no name of its own, because the
/// Rust field that holds it is named after the property, not after its contents.
fn schema_properties(spec: &Value) -> Result<BTreeMap<String, Vec<String>>, String> {
    let schemas = spec
        .get("components")
        .and_then(|components| components.get("schemas"))
        .and_then(Value::as_mapping)
        .ok_or_else(|| format!("{SPEC} has no components.schemas mapping"))?;

    let mut out = BTreeMap::new();
    for (name, schema) in schemas {
        let name = name
            .as_str()
            .ok_or_else(|| format!("{SPEC} has a schema name that is not a string"))?;
        let properties = collect_properties(schema, name)?;
        out.insert(name.to_string(), properties);
    }
    Ok(out)
}

/// The property names of `schema`, merged across `allOf`, with every nested object checked.
fn collect_properties(schema: &Value, path: &str) -> Result<Vec<String>, String> {
    let mut properties: Vec<String> = Vec::new();
    let mut declared = false;

    if let Some(mapping) = schema.get("properties").and_then(Value::as_mapping) {
        if !mapping.is_empty() {
            declared = true;
            for (key, value) in mapping {
                let property = key.as_str().ok_or_else(|| {
                    format!("{SPEC} has a property name that is not a string in {path}")
                })?;
                properties.push(property.to_string());
                check_nested(value, &format!("{path}.{property}"))?;
            }
        }
    }

    if let Some(members) = schema.get("allOf").and_then(Value::as_sequence) {
        declared = true;
        for (index, member) in members.iter().enumerate() {
            properties.extend(collect_properties(
                member,
                &format!("{path}.allOf[{index}]"),
            )?);
        }
    }

    if !declared {
        return Err(format!(
            "{SPEC} declares {path} with neither properties nor allOf"
        ));
    }
    properties.sort();
    properties.dedup();
    Ok(properties)
}

/// Check a property value's own object shape, when it declares one.
fn check_nested(value: &Value, path: &str) -> Result<(), String> {
    if declares_object(value) {
        collect_properties(value, path)?;
    }
    if let Some(items) = value.get("items") {
        check_nested(items, &format!("{path}[]"))?;
    }
    Ok(())
}

/// Whether a property value declares an object shape of its own.
fn declares_object(value: &Value) -> bool {
    if value.get("properties").is_some() || value.get("allOf").is_some() {
        return true;
    }
    match value.get("type") {
        Some(Value::String(kind)) => kind == "object",
        Some(Value::Sequence(kinds)) => kinds.iter().any(|kind| kind.as_str() == Some("object")),
        _ => false,
    }
}

fn run_generator(root: &Path, generator: &str, out_dir: &Path) -> Result<(), String> {
    let status = std::process::Command::new(generator)
        .arg("--dir")
        .arg("packages/contract")
        .arg("exec")
        .arg("openapi-typescript")
        .arg(root.join(SPEC))
        .arg("-o")
        .arg(out_dir.join("index.d.ts"))
        .current_dir(root)
        .status()
        .map_err(|e| format!("{generator} is not installed or not on PATH: {e}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!(
            "contract generation failed with {}",
            status
                .code()
                .map_or_else(|| "a signal".to_string(), |c| format!("exit code {c}"))
        ))
    }
}

fn copy_tree(from: &Path, to: &Path) -> Result<usize, String> {
    let files = files_under(from)?;
    if files.is_empty() {
        return Err(format!("{} produced no files", from.display()));
    }
    for (relative, path) in &files {
        let destination = to.join(relative);
        if let Some(parent) = destination.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
        }
        std::fs::copy(path, &destination).map_err(|e| format!("{}: {e}", destination.display()))?;
    }
    Ok(files.len())
}

fn files_under(dir: &Path) -> Result<BTreeMap<String, PathBuf>, String> {
    let mut out = BTreeMap::new();
    collect(dir, dir, &mut out)?;
    Ok(out)
}

fn collect(root: &Path, dir: &Path, out: &mut BTreeMap<String, PathBuf>) -> Result<(), String> {
    let entries = std::fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    for entry in entries {
        let path = entry.map_err(|e| format!("{}: {e}", dir.display()))?.path();
        if path.is_dir() {
            collect(root, &path, out)?;
        } else {
            let relative = path
                .strip_prefix(root)
                .map_err(|e| format!("{}: {e}", path.display()))?;
            out.insert(relative.to_string_lossy().replace('\\', "/"), path);
        }
    }
    Ok(())
}

fn generator_from_env() -> String {
    let raw = std::env::var("SLATE_CONTRACT_GEN").unwrap_or_else(|_| "pnpm".to_string());
    resolve_generator(&raw, cfg!(windows))
}

/// Resolve the generator program for this host.
///
/// `pnpm` is a shell script on Windows, and `Command` cannot spawn it without the `.cmd`
/// extension, so the name is rewritten there.
fn resolve_generator(raw: &str, windows: bool) -> String {
    if windows && raw == "pnpm" {
        "pnpm.cmd".to_string()
    } else {
        raw.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::{Path, PathBuf};

    const SPEC_BODY: &str = "openapi: 3.1.0\n\
components:\n\
\x20 schemas:\n\
\x20   Thing:\n\
\x20     type: object\n\
\x20     properties:\n\
\x20       cat_id:\n\
\x20         type: string\n\
\x20   PredictRequest:\n\
\x20     type: object\n\
\x20     properties:\n\
\x20       texts:\n\
\x20         type: string\n\
\x20   ParseRequest:\n\
\x20     type: object\n\
\x20     properties:\n\
\x20       texts:\n\
\x20         type: string\n";

    const TYPES_BODY: &str = "pub struct Thing {\n    pub cat_id: String,\n}\n";

    const GENERATED_BODY: &str = "export type Thing = { cat_id: string };\n";

    fn root_with_spec(dir: &Path, body: &str) -> PathBuf {
        let root = dir.join("repo");
        std::fs::create_dir_all(root.join("packages/contract")).expect("contract dir");
        std::fs::create_dir_all(root.join("crates/slate-engine/src")).expect("engine dir");
        std::fs::write(root.join(SPEC), body).expect("spec");
        std::fs::write(root.join(RUST_TYPES), TYPES_BODY).expect("types");
        root
    }

    fn write_generated(root: &Path, body: &str) {
        let dir = root.join(GEN_TS);
        std::fs::create_dir_all(&dir).expect("gen dir");
        std::fs::write(dir.join("index.d.ts"), body).expect("generated");
    }

    #[cfg(unix)]
    fn stub_generator(dir: &Path, body: &str) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;

        let path = dir.join("gen.sh");
        std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).expect("stub");
        let mut permissions = std::fs::metadata(&path).expect("metadata").permissions();
        permissions.set_mode(0o755);
        std::fs::set_permissions(&path, permissions).expect("chmod");
        path
    }

    #[cfg(unix)]
    fn writing_stub(dir: &Path, body: &str) -> PathBuf {
        stub_generator(
            dir,
            &format!("out=\"\"\nfor a in \"$@\"; do out=\"$a\"; done\nprintf '{body}' > \"$out\""),
        )
    }

    #[test]
    fn digest_of_is_stable_and_hex() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("spec.yaml");
        std::fs::write(&path, "abc").expect("write");

        let first = digest_of(&path).expect("digest");
        let second = digest_of(&path).expect("digest");

        assert_eq!(first, second);
        assert_eq!(
            first,
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn a_missing_spec_is_reported() {
        let dir = tempfile::tempdir().expect("temp dir");
        let root = dir.path().join("repo");
        std::fs::create_dir_all(&root).expect("dirs");

        let err = check_in(&root, "pnpm").expect_err("missing spec");

        assert!(err.contains("openapi.yaml"), "got {err}");
    }

    #[test]
    fn a_missing_pin_file_is_reported() {
        let dir = tempfile::tempdir().expect("temp dir");
        let root = root_with_spec(dir.path(), SPEC_BODY);

        let err = check_in(&root, "pnpm").expect_err("missing pin");

        assert!(err.contains("contract.sha256"), "got {err}");
    }

    #[test]
    fn a_malformed_pin_file_is_reported() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("contract.sha256");
        std::fs::write(&path, "not-a-digest\n").expect("write");

        let err = read_pin(&path).expect_err("malformed pin");

        assert!(err.contains("hex"), "got {err}");
    }

    #[test]
    fn an_edited_spec_fails_the_digest_check() {
        let dir = tempfile::tempdir().expect("temp dir");
        let root = root_with_spec(dir.path(), SPEC_BODY);
        write_pin(&root.join(PIN), &"0".repeat(64)).expect("pin");

        let err = check_in(&root, "pnpm").expect_err("stale pin");

        assert!(err.contains("run cargo xtask contract-gen"), "got {err}");
    }

    #[test]
    fn writing_the_pin_records_the_current_digest() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("gen/contract.sha256");
        let digest = "a".repeat(64);

        write_pin(&path, &digest).expect("write");

        assert_eq!(read_pin(&path).expect("read"), digest);
    }

    #[test]
    fn a_missing_generated_directory_is_reported() {
        let dir = tempfile::tempdir().expect("temp dir");
        let root = root_with_spec(dir.path(), SPEC_BODY);
        let generated = dir.path().join("out");
        std::fs::create_dir_all(&generated).expect("out");
        std::fs::write(generated.join("index.d.ts"), GENERATED_BODY).expect("generated");

        let err = compare_generated(&root, &generated).expect_err("missing directory");

        assert!(err.contains(GEN_TS), "got {err}");
    }

    #[test]
    fn a_missing_generated_file_is_reported() {
        let dir = tempfile::tempdir().expect("temp dir");
        let root = root_with_spec(dir.path(), SPEC_BODY);
        std::fs::create_dir_all(root.join(GEN_TS)).expect("gen dir");
        let generated = dir.path().join("out");
        std::fs::create_dir_all(&generated).expect("out");
        std::fs::write(generated.join("index.d.ts"), GENERATED_BODY).expect("generated");

        let err = compare_generated(&root, &generated).expect_err("missing file");

        assert!(err.contains("index.d.ts"), "got {err}");
        assert!(err.contains("is missing"), "got {err}");
    }

    #[test]
    fn a_differing_generated_file_is_reported() {
        let dir = tempfile::tempdir().expect("temp dir");
        let root = root_with_spec(dir.path(), SPEC_BODY);
        write_generated(&root, "export type Thing = {};\n");
        let generated = dir.path().join("out");
        std::fs::create_dir_all(&generated).expect("out");
        std::fs::write(generated.join("index.d.ts"), GENERATED_BODY).expect("generated");

        let err = compare_generated(&root, &generated).expect_err("differing file");

        assert!(err.contains("differs"), "got {err}");
    }

    #[test]
    fn an_extra_generated_file_is_reported() {
        let dir = tempfile::tempdir().expect("temp dir");
        let root = root_with_spec(dir.path(), SPEC_BODY);
        write_generated(&root, GENERATED_BODY);
        std::fs::write(root.join(GEN_TS).join("stale.d.ts"), "export {};\n").expect("stale");
        let generated = dir.path().join("out");
        std::fs::create_dir_all(&generated).expect("out");
        std::fs::write(generated.join("index.d.ts"), GENERATED_BODY).expect("generated");

        let err = compare_generated(&root, &generated).expect_err("extra file");

        assert!(err.contains("stale.d.ts"), "got {err}");
        assert!(err.contains("not produced"), "got {err}");
    }

    #[test]
    fn a_spec_field_absent_from_the_rust_types_is_reported() {
        let dir = tempfile::tempdir().expect("temp dir");
        let spec = "openapi: 3.1.0\n\
components:\n\
\x20 schemas:\n\
\x20   Thing:\n\
\x20     type: object\n\
\x20     properties:\n\
\x20       cat_id:\n\
\x20         type: string\n\
\x20       missing_field:\n\
\x20         type: string\n\
\x20   PredictRequest:\n\
\x20     type: object\n\
\x20     properties:\n\
\x20       texts:\n\
\x20         type: string\n\
\x20   ParseRequest:\n\
\x20     type: object\n\
\x20     properties:\n\
\x20       texts:\n\
\x20         type: string\n";
        let root = root_with_spec(dir.path(), spec);

        let err = check_rust_parity(&root, &spec_value(spec)).expect_err("missing field");

        assert!(err.contains("Thing.missing_field"), "got {err}");
    }

    #[test]
    fn a_request_schema_the_spec_no_longer_declares_is_reported() {
        let dir = tempfile::tempdir().expect("temp dir");
        let spec = "openapi: 3.1.0\n\
components:\n\
\x20 schemas:\n\
\x20   Thing:\n\
\x20     type: object\n\
\x20     properties:\n\
\x20       cat_id:\n\
\x20         type: string\n";
        let root = root_with_spec(dir.path(), spec);

        let err =
            check_rust_parity(&root, &spec_value(spec)).expect_err("stale request schema list");

        assert!(err.contains("REQUEST_SCHEMAS"), "got {err}");
    }

    #[test]
    fn a_missing_generator_is_reported() {
        let dir = tempfile::tempdir().expect("temp dir");
        let root = root_with_spec(dir.path(), SPEC_BODY);
        let digest = digest_of(&root.join(SPEC)).expect("digest");
        write_pin(&root.join(PIN), &digest).expect("pin");

        let err = check_in(&root, "slate-no-such-generator").expect_err("missing generator");

        assert!(err.contains("not installed or not on PATH"), "got {err}");
    }

    #[test]
    fn a_generator_that_exits_non_zero_reports_its_exit_code() {
        let dir = tempfile::tempdir().expect("temp dir");
        let root = root_with_spec(dir.path(), SPEC_BODY);
        let digest = digest_of(&root.join(SPEC)).expect("digest");
        write_pin(&root.join(PIN), &digest).expect("pin");

        // `cargo` rejects `--dir`, so it exits non-zero on every host that can run this test.
        let err = check_in(&root, env!("CARGO")).expect_err("non-zero exit");

        assert!(err.contains("exit code"), "got {err}");
    }

    #[cfg(unix)]
    #[test]
    fn a_matching_digest_and_identical_output_pass() {
        let dir = tempfile::tempdir().expect("temp dir");
        let root = root_with_spec(dir.path(), SPEC_BODY);
        let digest = digest_of(&root.join(SPEC)).expect("digest");
        write_pin(&root.join(PIN), &digest).expect("pin");
        write_generated(&root, GENERATED_BODY);
        let generator = writing_stub(dir.path(), GENERATED_BODY);

        check_in(&root, generator.to_str().expect("utf-8")).expect("clean tree");
    }

    #[cfg(unix)]
    #[test]
    fn writing_copies_the_generated_file_into_gen() {
        let dir = tempfile::tempdir().expect("temp dir");
        let root = root_with_spec(dir.path(), SPEC_BODY);
        let generator = writing_stub(dir.path(), GENERATED_BODY);

        regenerate_in(&root, generator.to_str().expect("utf-8")).expect("regenerated");

        let copied = std::fs::read_to_string(root.join(GEN_TS).join("index.d.ts")).expect("copied");
        assert_eq!(copied, GENERATED_BODY);
        let digest = digest_of(&root.join(SPEC)).expect("digest");
        assert_eq!(read_pin(&root.join(PIN)).expect("pin"), digest);
    }

    #[test]
    fn the_generator_resolves_pnpm_cmd_on_windows() {
        assert_eq!(resolve_generator("pnpm", true), "pnpm.cmd");
        assert_eq!(resolve_generator("pnpm", false), "pnpm");
        assert_eq!(resolve_generator("gen.sh", true), "gen.sh");
    }

    #[test]
    fn the_generator_defaults_to_pnpm() {
        let resolved = with_generator_env("pnpm", generator_from_env);

        assert_eq!(resolved, resolve_generator("pnpm", cfg!(windows)));
    }

    #[test]
    fn the_generator_takes_the_environment_override() {
        let resolved = with_generator_env("gen.sh", generator_from_env);

        assert_eq!(resolved, "gen.sh");
    }

    static ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    fn with_generator_env<T>(value: &str, body: impl FnOnce() -> T) -> T {
        let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        std::env::set_var("SLATE_CONTRACT_GEN", value);
        let out = body();
        std::env::remove_var("SLATE_CONTRACT_GEN");
        out
    }

    fn spec_value(body: &str) -> Value {
        serde_yaml_ng::from_str(body).expect("spec")
    }

    #[test]
    fn run_without_the_generator_passes_on_this_repository() {
        with_generator_env("pnpm", || run(&["--no-gen".to_string()]))
            .expect("digest and parity hold");
    }

    #[test]
    fn run_rejects_an_unknown_option() {
        let err = run(&["--nope".to_string()]).expect_err("unknown option");

        assert!(err.contains("--nope"), "got {err}");
    }

    #[test]
    fn run_reports_a_generator_that_is_not_installed() {
        let err =
            with_generator_env("slate-no-such-generator", || run(&[])).expect_err("no generator");

        assert!(err.contains("not installed or not on PATH"), "got {err}");
    }

    #[test]
    fn run_gen_reports_a_generator_that_is_not_installed() {
        let err = with_generator_env("slate-no-such-generator", || run_gen(&[]))
            .expect_err("no generator");

        assert!(err.contains("not installed or not on PATH"), "got {err}");
    }

    #[test]
    fn run_gen_rejects_an_unknown_option() {
        let err = run_gen(&["--bogus".to_string()]).expect_err("unknown option");

        assert!(err.contains("--bogus"), "got {err}");
    }

    #[cfg(unix)]
    #[test]
    fn a_generator_that_writes_nothing_leaves_the_committed_tree_intact() {
        let dir = tempfile::tempdir().expect("temp dir");
        let root = root_with_spec(dir.path(), SPEC_BODY);
        write_generated(&root, GENERATED_BODY);
        let generator = stub_generator(dir.path(), "exit 0");

        let err = regenerate_in(&root, generator.to_str().expect("utf-8")).expect_err("no output");

        assert!(err.contains("produced no files"), "got {err}");
        let kept = std::fs::read_to_string(root.join(GEN_TS).join("index.d.ts")).expect("kept");
        assert_eq!(kept, GENERATED_BODY);
    }

    #[test]
    fn a_missing_file_has_no_digest() {
        let dir = tempfile::tempdir().expect("temp dir");

        let err = digest_of(&dir.path().join("absent.yaml")).expect_err("missing file");

        assert!(err.contains("absent.yaml"), "got {err}");
    }

    #[test]
    fn a_pin_of_the_wrong_length_is_rejected() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("contract.sha256");
        std::fs::write(&path, format!("{}\n", "a".repeat(63))).expect("write");

        let err = read_pin(&path).expect_err("short pin");

        assert!(err.contains("hex"), "got {err}");
    }

    #[test]
    fn an_uppercase_pin_is_rejected() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("contract.sha256");
        std::fs::write(&path, format!("{}\n", "A".repeat(64))).expect("write");

        let err = read_pin(&path).expect_err("uppercase pin");

        assert!(err.contains("hex"), "got {err}");
    }

    #[test]
    fn an_empty_generated_tree_is_reported() {
        let dir = tempfile::tempdir().expect("temp dir");
        let root = root_with_spec(dir.path(), SPEC_BODY);
        let generated = dir.path().join("out");
        std::fs::create_dir_all(&generated).expect("out");

        let err = compare_generated(&root, &generated).expect_err("empty tree");

        assert!(err.contains("produced no files"), "got {err}");
    }

    #[test]
    fn copying_an_empty_tree_is_reported() {
        let dir = tempfile::tempdir().expect("temp dir");
        let from = dir.path().join("from");
        std::fs::create_dir_all(&from).expect("from");

        let err = copy_tree(&from, &dir.path().join("to")).expect_err("empty source");

        assert!(err.contains("produced no files"), "got {err}");
    }

    #[test]
    fn a_spec_without_a_schemas_mapping_is_reported() {
        let spec = spec_value("openapi: 3.1.0\n");

        let err = schema_properties(&spec).expect_err("no schemas");

        assert!(err.contains("components.schemas"), "got {err}");
    }

    #[test]
    fn a_schema_name_that_is_not_a_string_is_reported() {
        let spec = spec_value(
            r#"components:
  schemas:
    1:
      type: object
      properties:
        a:
          type: string
"#,
        );

        let err = schema_properties(&spec).expect_err("numeric name");

        assert!(err.contains("not a string"), "got {err}");
    }

    #[test]
    fn a_property_name_that_is_not_a_string_is_reported() {
        let spec = spec_value(
            r#"components:
  schemas:
    Thing:
      type: object
      properties:
        1:
          type: string
"#,
        );

        let err = schema_properties(&spec).expect_err("numeric property");

        assert!(err.contains("not a string"), "got {err}");
    }

    #[test]
    fn all_of_members_are_merged() {
        let spec = spec_value(
            r#"components:
  schemas:
    Thing:
      allOf:
        - type: object
          properties:
            cat_id:
              type: string
        - type: object
          properties:
            take:
              type: string
"#,
        );

        let schemas = schema_properties(&spec).expect("schemas");

        assert_eq!(
            schemas["Thing"],
            vec!["cat_id".to_string(), "take".to_string()]
        );
    }

    #[test]
    fn a_schema_with_neither_properties_nor_all_of_is_reported() {
        let spec = spec_value("components:\n  schemas:\n    Thing:\n      type: string\n");

        let err = schema_properties(&spec).expect_err("no properties");

        assert!(err.contains("neither properties nor allOf"), "got {err}");
    }

    #[test]
    fn an_empty_properties_mapping_is_treated_as_undeclared() {
        let spec = spec_value(
            r#"components:
  schemas:
    Thing:
      type: object
      properties: {}
"#,
        );

        let err = schema_properties(&spec).expect_err("empty properties");

        assert!(err.contains("neither properties nor allOf"), "got {err}");
    }

    #[test]
    fn a_nested_object_with_neither_properties_nor_all_of_is_reported() {
        let spec = spec_value(
            r#"components:
  schemas:
    Thing:
      type: object
      properties:
        slate:
          type: object
"#,
        );

        let err = schema_properties(&spec).expect_err("empty nested object");

        assert!(err.contains("Thing.slate"), "got {err}");
    }

    #[test]
    fn a_nested_object_with_properties_passes() {
        let spec = spec_value(
            r#"components:
  schemas:
    Thing:
      type: object
      properties:
        slate:
          type: object
          properties:
            take:
              type: string
"#,
        );

        let schemas = schema_properties(&spec).expect("schemas");

        assert_eq!(schemas["Thing"], vec!["slate".to_string()]);
    }

    #[test]
    fn a_field_of_another_struct_does_not_satisfy_the_schema() {
        let dir = tempfile::tempdir().expect("temp dir");
        let spec = spec_value(
            r#"components:
  schemas:
    Thing:
      type: object
      properties:
        cat_id:
          type: string
    Other:
      type: object
      properties:
        cat_id:
          type: string
    PredictRequest:
      type: object
      properties:
        texts:
          type: string
    ParseRequest:
      type: object
      properties:
        texts:
          type: string
"#,
        );
        let root = dir.path().join("repo");
        std::fs::create_dir_all(root.join("crates/slate-engine/src")).expect("engine dir");
        std::fs::write(root.join(RUST_TYPES), TYPES_BODY).expect("types");

        let err = check_rust_parity(&root, &spec).expect_err("Other has no struct");

        assert!(err.contains("Other (no pub struct Other)"), "got {err}");
        assert!(!err.contains("Other.cat_id"), "got {err}");
    }

    #[test]
    fn a_struct_whose_name_only_starts_with_the_schema_does_not_match() {
        let types = "pub struct ThingElse {\n    pub cat_id: String,\n}\n";

        assert!(struct_fields(types, "Thing").is_none());
    }

    #[test]
    fn struct_fields_reads_only_its_own_body() {
        let types = r#"pub struct Thing {
    pub cat_id: String,
}

pub struct Other {
    pub take: String,
}
"#;

        let fields = struct_fields(types, "Thing").expect("struct");

        assert_eq!(fields, vec!["cat_id".to_string()]);
    }

    #[test]
    fn the_repository_contract_digest_matches() {
        let root = crate::repo_root();

        let digest = digest_of(&root.join(SPEC)).expect("digest");
        let pin = read_pin(&root.join(PIN)).expect("pin");

        assert_eq!(digest, pin);
    }
}
