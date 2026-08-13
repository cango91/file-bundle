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

/// Pack the given directory with default options and return the bundle text.
fn pack_to_string(dir: &Path) -> String {
    fbundle()
        .current_dir(dir)
        .args(["-o", "bundle.md"])
        .assert()
        .success();
    fs::read_to_string(dir.join("bundle.md")).unwrap()
}

/// Collect the relative file paths of a restored tree, forward-slashed.
fn tree_paths(root: &Path) -> Vec<String> {
    let mut out = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for entry in fs::read_dir(&dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                stack.push(path);
            } else {
                out.push(
                    path.strip_prefix(root)
                        .unwrap()
                        .to_string_lossy()
                        .replace('\\', "/"),
                );
            }
        }
    }
    out.sort();
    out
}

#[test]
fn unpack_roundtrip_restores_tree() {
    let src = tempdir().unwrap();
    make_project(src.path());
    let bundle = src.path().join("bundle.md");
    pack_to_string(src.path());

    let dest = tempdir().unwrap();
    fbundle()
        .args([
            "unpack",
            bundle.to_str().unwrap(),
            "-d",
            dest.path().to_str().unwrap(),
        ])
        .assert()
        .success()
        .stdout(predicate::str::contains("unpacked 3 files"));

    // Hidden .gitignore and ignored files never made it into the bundle.
    assert_eq!(
        tree_paths(dest.path()),
        vec!["README.md", "src/lib.rs", "src/main.rs"]
    );
    assert_eq!(
        fs::read_to_string(dest.path().join("src/main.rs")).unwrap(),
        "fn main() {\n    println!(\"hi\");\n}\n"
    );
    assert_eq!(
        fs::read_to_string(dest.path().join("README.md")).unwrap(),
        "# Demo\n\nHello.\n"
    );
}

#[test]
fn unpack_dry_run_writes_nothing() {
    let src = tempdir().unwrap();
    make_project(src.path());
    let bundle = src.path().join("bundle.md");
    pack_to_string(src.path());

    let tmp = tempdir().unwrap();
    let dest = tmp.path().join("out");
    fbundle()
        .args([
            "unpack",
            bundle.to_str().unwrap(),
            "-d",
            dest.to_str().unwrap(),
            "--dry-run",
        ])
        .assert()
        .success()
        .stdout(predicate::str::contains("dry run"))
        .stdout(predicate::str::contains("src/main.rs"));

    assert!(!dest.exists(), "dry run must not create anything");
}

#[test]
fn unpack_refuses_overwrite_without_force() {
    let src = tempdir().unwrap();
    make_project(src.path());
    let bundle = src.path().join("bundle.md");
    pack_to_string(src.path());

    let dest = tempdir().unwrap();
    let dest_arg = dest.path().to_str().unwrap().to_string();
    let bundle_arg = bundle.to_str().unwrap().to_string();

    fbundle()
        .args(["unpack", bundle_arg.as_str(), "-d", dest_arg.as_str()])
        .assert()
        .success();

    // Second run without --force: refused, nothing modified.
    fs::write(dest.path().join("README.md"), "touched\n").unwrap();
    fbundle()
        .args(["unpack", bundle_arg.as_str(), "-d", dest_arg.as_str()])
        .assert()
        .code(3)
        .stderr(predicate::str::contains("already exist"));
    assert_eq!(
        fs::read_to_string(dest.path().join("README.md")).unwrap(),
        "touched\n",
        "a refused unpack must not modify existing files"
    );

    // With --force it restores the original contents.
    fbundle()
        .args([
            "unpack",
            bundle_arg.as_str(),
            "-d",
            dest_arg.as_str(),
            "--force",
        ])
        .assert()
        .success();
    assert_eq!(
        fs::read_to_string(dest.path().join("README.md")).unwrap(),
        "# Demo\n\nHello.\n"
    );
}

#[test]
fn unpack_rejects_unsafe_paths() {
    let dir = tempdir().unwrap();
    write(
        dir.path(),
        "evil.md",
        b"# Bundle: .\n1 files \xc2\xb7 4 B \xc2\xb7 ~1 tokens (estimated)\n\n## Manifest\n../evil.rs  (lines 8-8)\n\n---\n\n### ../evil.rs  (lines 8-8)\n```rust\nevil\n```\n",
    );

    let dest = dir.path().join("out");
    fbundle()
        .args([
            "unpack",
            dir.path().join("evil.md").to_str().unwrap(),
            "-d",
            dest.to_str().unwrap(),
        ])
        .assert()
        .code(4)
        .stderr(predicate::str::contains("unsafe path"));

    assert!(!dest.exists());
    assert!(
        !dir.path().join("evil.rs").exists(),
        "must not escape the output dir"
    );
}

#[test]
fn unpack_rejects_non_bundle_input() {
    let dir = tempdir().unwrap();
    write(dir.path(), "notes.txt", b"just some text\n");

    fbundle()
        .args(["unpack", dir.path().join("notes.txt").to_str().unwrap()])
        .assert()
        .code(4)
        .stderr(predicate::str::contains("not an fbundle Markdown bundle"));

    // The raw format is refused with a clear message too.
    write(dir.path(), "a.txt", b"alpha\n");
    fbundle()
        .current_dir(dir.path())
        .args(["-g", "*.txt", "--format", "raw", "-o", "raw.txt"])
        .assert()
        .success();
    fbundle()
        .args(["unpack", dir.path().join("raw.txt").to_str().unwrap()])
        .assert()
        .code(4)
        .stderr(predicate::str::contains("raw format cannot be unpacked"));
}

#[test]
fn unpack_from_stdin() {
    let src = tempdir().unwrap();
    make_project(src.path());

    let packed = fbundle()
        .current_dir(src.path())
        .args(["-g", "**/*.rs", "--stdout"])
        .assert()
        .success();
    let bundle = packed.get_output().stdout.clone();

    let dest = tempdir().unwrap();
    // `write_stdin` lives on assert_cmd::Command, not std::process::Command.
    let mut cmd = assert_cmd::Command::cargo_bin("fbundle").expect("binary `fbundle` should build");
    cmd.args(["unpack", "-", "-d", dest.path().to_str().unwrap()])
        .write_stdin(bundle)
        .assert()
        .success()
        .stdout(predicate::str::contains("unpacked 2 files"));

    assert!(dest.path().join("src/main.rs").exists());
}

#[test]
fn unpack_warns_on_edited_bundle_but_extracts_actual_content() {
    // An LLM-edited bundle: an extra line inside a file's content invalidates
    // the declared line ranges. Unpack must warn but still extract faithfully.
    let src = tempdir().unwrap();
    make_project(src.path());
    let bundle =
        pack_to_string(src.path()).replacen("a + b }\n", "a + b }\n// added by an editor\n", 1);
    let edited = src.path().join("edited.md");
    fs::write(&edited, bundle).unwrap();

    let dest = tempdir().unwrap();
    fbundle()
        .args([
            "unpack",
            edited.to_str().unwrap(),
            "-d",
            dest.path().to_str().unwrap(),
        ])
        .assert()
        .success()
        .stderr(predicate::str::contains("warning"));

    assert_eq!(
        fs::read_to_string(dest.path().join("src/lib.rs")).unwrap(),
        "pub fn add(a: i32, b: i32) -> i32 { a + b }\n// added by an editor\n"
    );
}

#[test]
fn unpack_pins_trailing_newline_caveat() {
    // Documented fidelity caveat: a file without a trailing newline is
    // indistinguishable from one with it on the page, so it round-trips
    // *with* a trailing newline.
    let src = tempdir().unwrap();
    write(src.path(), "noeol.txt", b"no trailing newline");
    let bundle = src.path().join("bundle.md");
    pack_to_string(src.path());

    let dest = tempdir().unwrap();
    fbundle()
        .args([
            "unpack",
            bundle.to_str().unwrap(),
            "-d",
            dest.path().to_str().unwrap(),
        ])
        .assert()
        .success();

    assert_eq!(
        fs::read_to_string(dest.path().join("noeol.txt")).unwrap(),
        "no trailing newline\n"
    );
}

#[test]
fn pack_subcommand_matches_default_invocation() {
    let dir = tempdir().unwrap();
    make_project(dir.path());

    let bare = fbundle()
        .current_dir(dir.path())
        .args(["-g", "**/*.rs", "--stdout"])
        .assert()
        .success();
    let explicit = fbundle()
        .current_dir(dir.path())
        .args(["pack", "-g", "**/*.rs", "--stdout"])
        .assert()
        .success();

    assert_eq!(
        bare.get_output().stdout,
        explicit.get_output().stdout,
        "`fbundle` and `fbundle pack` must produce byte-identical output"
    );
}

#[test]
fn unpack_rejects_pack_only_flags() {
    fbundle()
        .args(["unpack", "b.md", "--no-ignore"])
        .assert()
        .failure();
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
