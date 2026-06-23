//! End-to-end tests that drive the compiled `fbundle` binary over real
//! temp-dir fixtures. These complement the per-module unit tests by exercising
//! argument parsing, the file-vs-stream decision, exit codes, and determinism
//! through the actual process boundary.

use std::fs;
use std::path::Path;
use std::process::Command;

use assert_cmd::prelude::*;
use predicates::prelude::*;
use tempfile::tempdir;

/// Build a fresh `Command` for the binary under test.
fn fbundle() -> Command {
    Command::cargo_bin("fbundle").expect("binary `fbundle` should build")
}

/// Create `dir/rel` (with parents) containing `body`.
fn write(dir: &Path, rel: &str, body: &[u8]) {
    let path = dir.join(rel);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(path, body).unwrap();
}

/// A small, representative source tree.
fn make_project(dir: &Path) {
    write(
        dir,
        "src/main.rs",
        b"fn main() {\n    println!(\"hi\");\n}\n",
    );
    write(
        dir,
        "src/lib.rs",
        b"pub fn add(a: i32, b: i32) -> i32 { a + b }\n",
    );
    write(dir, "README.md", b"# Demo\n\nHello.\n");
    write(dir, ".gitignore", b"ignored/\n*.log\n");
    write(dir, "ignored/secret.rs", b"// should be ignored\n");
    write(dir, "debug.log", b"noise\n");
}

#[test]
fn writes_markdown_file_by_default_and_prints_summary() {
    let dir = tempdir().unwrap();
    make_project(dir.path());

    fbundle()
        .current_dir(dir.path())
        .args(["-g", "**/*.rs", "-o", "bundle.md"])
        .assert()
        .success()
        .stdout(predicate::str::contains("bundled 2 files"));

    let body = fs::read_to_string(dir.path().join("bundle.md")).unwrap();
    assert!(body.starts_with("# Bundle:"));
    assert!(body.contains("## Manifest"));
    assert!(body.contains("src/main.rs"));
    assert!(body.contains("src/lib.rs"));
    assert!(body.contains("```rust"));
    // .gitignore'd file must not appear.
    assert!(!body.contains("secret.rs"));
}

#[test]
fn gitignore_respected_by_default() {
    let dir = tempdir().unwrap();
    make_project(dir.path());

    fbundle()
        .current_dir(dir.path())
        .args(["-o", "bundle.md"])
        .assert()
        .success();

    let body = fs::read_to_string(dir.path().join("bundle.md")).unwrap();
    assert!(!body.contains("secret.rs"));
    assert!(!body.contains("debug.log"));
}

#[test]
fn no_ignore_and_hidden_include_everything() {
    let dir = tempdir().unwrap();
    make_project(dir.path());

    fbundle()
        .current_dir(dir.path())
        .args(["-o", "bundle.md", "--no-ignore", "--hidden"])
        .assert()
        .success();

    let body = fs::read_to_string(dir.path().join("bundle.md")).unwrap();
    assert!(body.contains("secret.rs"));
    assert!(body.contains("debug.log"));
    assert!(body.contains(".gitignore"));
}

#[test]
fn deterministic_two_runs_byte_identical() {
    let dir = tempdir().unwrap();
    make_project(dir.path());

    // Stream both runs so neither leaves a file behind that the other would
    // pick up; this isolates the determinism guarantee itself.
    let first = fbundle()
        .current_dir(dir.path())
        .args(["-g", "**/*", "--stdout"])
        .assert()
        .success();
    let second = fbundle()
        .current_dir(dir.path())
        .args(["-g", "**/*", "--stdout"])
        .assert()
        .success();

    let a = &first.get_output().stdout;
    let b = &second.get_output().stdout;
    assert_eq!(a, b, "two bundles of the same tree must be byte-identical");
}

#[test]
fn self_reference_excluded_when_rerun_in_place() {
    let dir = tempdir().unwrap();
    make_project(dir.path());

    // First run produces the bundle inside the tree.
    fbundle()
        .current_dir(dir.path())
        .args(["-g", "**/*", "-o", "file_bundle.md"])
        .assert()
        .success();

    // Second run with the same destination: the prior bundle must be excluded.
    fbundle()
        .current_dir(dir.path())
        .args(["-g", "**/*", "-o", "file_bundle.md"])
        .assert()
        .success();

    let body = fs::read_to_string(dir.path().join("file_bundle.md")).unwrap();
    // The manifest should not list the bundle file itself.
    assert!(
        !body.contains("### file_bundle.md"),
        "the bundle must never include itself"
    );
}

#[test]
fn stream_to_stdout_keeps_summary_off_the_pipe() {
    let dir = tempdir().unwrap();
    make_project(dir.path());

    // --stdout streams the body to stdout; the summary goes to stderr.
    fbundle()
        .current_dir(dir.path())
        .args(["-g", "**/*.rs", "--stdout"])
        .assert()
        .success()
        .stdout(predicate::str::contains("# Bundle:"))
        .stdout(predicate::str::contains("fn main()"))
        // Summary must NOT pollute stdout.
        .stdout(predicate::str::contains("bundled").not())
        .stderr(predicate::str::contains("bundled"));
}

#[test]
fn raw_format_uses_custom_separator() {
    let dir = tempdir().unwrap();
    make_project(dir.path());

    fbundle()
        .current_dir(dir.path())
        .args([
            "-g",
            "**/*.rs",
            "--format",
            "raw",
            "-f",
            "====",
            "-o",
            "bundle.txt",
        ])
        .assert()
        .success();

    let body = fs::read_to_string(dir.path().join("bundle.txt")).unwrap();
    assert!(body.contains("==== src/main.rs"));
    assert!(body.contains("==== src/lib.rs"));
    // No markdown scaffolding in raw mode.
    assert!(!body.contains("## Manifest"));
}

#[test]
fn raw_separator_unescapes_newline() {
    let dir = tempdir().unwrap();
    write(dir.path(), "a.txt", b"alpha\n");

    fbundle()
        .current_dir(dir.path())
        .args([
            "-g",
            "**/*.txt",
            "--format",
            "raw",
            "-f",
            "\\n----",
            "-o",
            "bundle.txt",
        ])
        .assert()
        .success();

    let body = fs::read_to_string(dir.path().join("bundle.txt")).unwrap();
    // The literal "\n" must have become a real newline before the separator.
    assert!(body.starts_with("\n---- a.txt\n"));
}

#[test]
fn no_matches_exits_with_code_one() {
    let dir = tempdir().unwrap();
    make_project(dir.path());

    fbundle()
        .current_dir(dir.path())
        .args(["-g", "**/*.nonexistent", "-o", "bundle.md"])
        .assert()
        .code(1)
        .stderr(predicate::str::contains("no files matched"));

    assert!(!dir.path().join("bundle.md").exists());
}

#[test]
fn oversize_file_is_skipped_with_marker() {
    let dir = tempdir().unwrap();
    write(dir.path(), "small.txt", b"tiny\n");
    // 2 KiB file, capped at 1K.
    write(dir.path(), "big.txt", &vec![b'x'; 2048]);

    fbundle()
        .current_dir(dir.path())
        .args(["-g", "**/*.txt", "--max-file-size", "1K", "-o", "bundle.md"])
        .assert()
        .success()
        .stdout(predicate::str::contains("1 files omitted"));

    let body = fs::read_to_string(dir.path().join("bundle.md")).unwrap();
    assert!(body.contains("small.txt"));
    assert!(body.contains("over size cap"));
}

#[test]
fn binary_file_is_detected_and_omitted() {
    let dir = tempdir().unwrap();
    write(dir.path(), "text.txt", b"readable\n");
    write(dir.path(), "blob.bin", &[0xff, 0xfe, 0x00, 0x01, 0x02]);

    fbundle()
        .current_dir(dir.path())
        .args(["-g", "**/*", "-o", "bundle.md"])
        .assert()
        .success()
        .stderr(predicate::str::contains("binary file, skipped"));

    let body = fs::read_to_string(dir.path().join("bundle.md")).unwrap();
    assert!(body.contains("[binary"));
}

#[test]
fn markdown_line_ranges_present_by_default() {
    let dir = tempdir().unwrap();
    make_project(dir.path());

    fbundle()
        .current_dir(dir.path())
        .args(["-g", "**/*.rs", "-o", "bundle.md"])
        .assert()
        .success();

    let body = fs::read_to_string(dir.path().join("bundle.md")).unwrap();
    // The default Markdown output annotates the manifest and section headers
    // with an absolute "(lines X-Y)" range for each text file.
    assert!(body.contains("src/main.rs  (lines "));
    assert!(body.contains("### src/main.rs  (lines "));
    assert!(body.contains("src/lib.rs  (lines "));
    assert!(body.contains("### src/lib.rs  (lines "));
}

#[test]
fn no_line_numbers_suppresses_ranges() {
    let dir = tempdir().unwrap();
    make_project(dir.path());

    fbundle()
        .current_dir(dir.path())
        .args(["-g", "**/*.rs", "--no-line-numbers", "-o", "bundle.md"])
        .assert()
        .success();

    let body = fs::read_to_string(dir.path().join("bundle.md")).unwrap();
    assert!(!body.contains("(lines "));
    // Plain headers are restored.
    assert!(body.contains("src/main.rs\n"));
    assert!(body.contains("### src/main.rs\n"));
}

#[test]
fn help_and_version_succeed() {
    fbundle()
        .arg("--help")
        .assert()
        .success()
        .stdout(predicate::str::contains("Bundle a codebase"));

    fbundle()
        .arg("--version")
        .assert()
        .success()
        .stdout(predicate::str::contains("fbundle"));
}
