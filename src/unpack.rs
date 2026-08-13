//! Turn a parsed Markdown bundle back into a directory tree.
//!
//! Split into a pure planning phase (path safety, duplicate detection,
//! overwrite policy — no side effects) and an execution phase (atomic writes),
//! so `--dry-run` can validate and report the exact same plan that a real run
//! would execute.

use std::collections::HashSet;
use std::fmt;
use std::io;
use std::path::{Path, PathBuf};

use crate::output::write_atomic;
use crate::parse::{EntryKind, ParsedBundle};

/// One file to be written, with its destination and contents.
#[derive(Debug)]
pub struct WritePlan {
    /// Bundle-relative path (forward slashes), for display.
    pub rel: String,
    pub dest: PathBuf,
    pub content: String,
    /// Whether `dest` already exists on disk.
    pub overwrite: bool,
}

impl WritePlan {
    pub fn bytes(&self) -> u64 {
        self.content.len() as u64
    }
}

/// Why a bundle cannot be unpacked as requested.
#[derive(Debug)]
pub enum UnpackError {
    /// Paths that are absolute, contain `..`/`\`/`:` or NUL, or would escape
    /// the output directory. A bundle is potentially untrusted input.
    UnsafePaths(Vec<String>),
    /// The same path appears more than once in the bundle.
    DuplicatePaths(Vec<String>),
    /// Target files already exist and `--force` was not given.
    ExistingFiles(Vec<String>),
    /// The bundle parsed but has no restorable text entries.
    NothingToExtract { omitted: usize },
}

impl fmt::Display for UnpackError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            UnpackError::UnsafePaths(paths) => write!(
                f,
                "refusing to unpack: {} unsafe path(s) (absolute, '..', or escaping \
                 the output directory):\n  {}",
                paths.len(),
                paths.join("\n  ")
            ),
            UnpackError::DuplicatePaths(paths) => write!(
                f,
                "bundle contains {} duplicate path(s):\n  {}",
                paths.len(),
                paths.join("\n  ")
            ),
            UnpackError::ExistingFiles(paths) => write!(
                f,
                "{} file(s) already exist in the output directory (use --force to \
                 overwrite); nothing was written:\n  {}",
                paths.len(),
                paths.join("\n  ")
            ),
            UnpackError::NothingToExtract { omitted } => write!(
                f,
                "the bundle contains no restorable files ({omitted} entries were \
                 omitted when it was packed)"
            ),
        }
    }
}

impl std::error::Error for UnpackError {}

/// Build the write plan for a parsed bundle.
///
/// Returns the plans plus a display string for each entry that was omitted at
/// pack time (binary/oversize/unreadable) and therefore cannot be restored.
/// Validates, in order: path safety, duplicates, nothing-to-extract, and
/// existing files (unless `force`).
pub fn plan(
    bundle: &ParsedBundle,
    out_dir: &Path,
    force: bool,
) -> Result<(Vec<WritePlan>, Vec<String>), UnpackError> {
    let mut plans = Vec::new();
    let mut omitted = Vec::new();
    let mut seen = HashSet::new();
    let mut unsafe_paths = Vec::new();
    let mut dupes = Vec::new();

    for e in &bundle.entries {
        let content = match &e.kind {
            EntryKind::Text(c) => c,
            EntryKind::Omitted(note) => {
                // Prefer the body marker; fall back to the manifest note so an
                // omitted reason is reported even for --no-markers bundles.
                let reason = note.clone().or_else(|| {
                    bundle
                        .manifest
                        .iter()
                        .find(|m| m.path == e.path)
                        .and_then(|m| m.note.clone())
                });
                match reason {
                    Some(n) => omitted.push(format!("{} ({n})", e.path)),
                    None => omitted.push(e.path.clone()),
                }
                continue;
            }
        };

        if !is_safe_rel_path(&e.path) {
            unsafe_paths.push(e.path.clone());
            continue;
        }
        if !seen.insert(e.path.clone()) {
            dupes.push(e.path.clone());
            continue;
        }

        let dest = out_dir.join(&e.path);
        plans.push(WritePlan {
            rel: e.path.clone(),
            overwrite: dest.exists(),
            dest,
            content: content.clone(),
        });
    }

    if !unsafe_paths.is_empty() {
        return Err(UnpackError::UnsafePaths(unsafe_paths));
    }
    if !dupes.is_empty() {
        return Err(UnpackError::DuplicatePaths(dupes));
    }
    if plans.is_empty() {
        return Err(UnpackError::NothingToExtract {
            omitted: omitted.len(),
        });
    }
    if !force {
        let existing: Vec<String> = plans
            .iter()
            .filter(|p| p.overwrite)
            .map(|p| p.rel.clone())
            .collect();
        if !existing.is_empty() {
            return Err(UnpackError::ExistingFiles(existing));
        }
    }

    Ok((plans, omitted))
}

/// Execute a plan: create parent directories and write each file atomically.
pub fn execute(plans: &[WritePlan]) -> io::Result<()> {
    for p in plans {
        if let Some(parent) = p.dest.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent)?;
        }
        write_atomic(&p.dest, &p.content)?;
    }
    Ok(())
}

/// A path is safe to restore under the output directory iff it is relative,
/// uses forward slashes only, and has no empty/`.`/`..` components. `\` is
/// rejected outright (Windows separator tricks) and `:` as well (Windows
/// drive-relative paths like `C:foo`).
fn is_safe_rel_path(p: &str) -> bool {
    if p.is_empty()
        || p.starts_with('/')
        || p.contains('\\')
        || p.contains(':')
        || p.contains('\0')
    {
        return false;
    }
    !p.split('/').any(|c| c.is_empty() || c == "." || c == "..")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse::{Entry, ManifestEntry};
    use tempfile::tempdir;

    fn text_entry(path: &str, body: &str) -> Entry {
        Entry {
            path: path.to_string(),
            kind: EntryKind::Text(body.to_string()),
            declared_range: None,
            computed_range: None,
        }
    }

    fn omitted_entry(path: &str) -> Entry {
        Entry {
            path: path.to_string(),
            kind: EntryKind::Omitted(Some("binary, 2.0 kB".to_string())),
            declared_range: None,
            computed_range: None,
        }
    }

    fn bundle_with(entries: Vec<Entry>) -> ParsedBundle {
        ParsedBundle {
            root: ".".to_string(),
            manifest: Vec::<ManifestEntry>::new(),
            entries,
        }
    }

    #[test]
    fn safe_paths_accepted_and_unsafe_rejected() {
        assert!(is_safe_rel_path("a.txt"));
        assert!(is_safe_rel_path("src/deep/main.rs"));
        assert!(is_safe_rel_path(".gitignore"));

        assert!(!is_safe_rel_path(""));
        assert!(!is_safe_rel_path("/abs/path"));
        assert!(!is_safe_rel_path("../escape.rs"));
        assert!(!is_safe_rel_path("a/../../b"));
        assert!(!is_safe_rel_path("./x"));
        assert!(!is_safe_rel_path("a//b"));
        assert!(!is_safe_rel_path("win\\style\\path"));
        assert!(!is_safe_rel_path("C:drive-relative"));
    }

    #[test]
    fn plan_builds_destinations_and_reports_omitted() {
        let b = bundle_with(vec![
            text_entry("src/a.rs", "fn a() {}\n"),
            omitted_entry("img.png"),
        ]);
        let (plans, omitted) = plan(&b, Path::new("out"), true).unwrap();
        assert_eq!(plans.len(), 1);
        assert_eq!(plans[0].dest, PathBuf::from("out/src/a.rs"));
        assert_eq!(plans[0].rel, "src/a.rs");
        assert_eq!(omitted.len(), 1);
        assert!(omitted[0].contains("img.png"));
        assert!(omitted[0].contains("binary"));
    }

    #[test]
    fn plan_rejects_traversal() {
        let b = bundle_with(vec![
            text_entry("ok.rs", "ok\n"),
            text_entry("../evil.rs", "evil\n"),
        ]);
        match plan(&b, Path::new("out"), true) {
            Err(UnpackError::UnsafePaths(paths)) => {
                assert_eq!(paths, vec!["../evil.rs".to_string()])
            }
            other => panic!("expected UnsafePaths, got {other:?}"),
        }
    }

    #[test]
    fn plan_rejects_duplicates() {
        let b = bundle_with(vec![
            text_entry("a.rs", "one\n"),
            text_entry("a.rs", "two\n"),
        ]);
        assert!(matches!(
            plan(&b, Path::new("out"), true),
            Err(UnpackError::DuplicatePaths(_))
        ));
    }

    #[test]
    fn plan_reports_nothing_to_extract() {
        let b = bundle_with(vec![omitted_entry("img.png")]);
        match plan(&b, Path::new("out"), true) {
            Err(UnpackError::NothingToExtract { omitted }) => assert_eq!(omitted, 1),
            other => panic!("expected NothingToExtract, got {other:?}"),
        }
    }

    #[test]
    fn plan_blocks_existing_files_unless_forced() {
        let dir = tempdir().unwrap();
        std::fs::write(dir.path().join("a.txt"), "old").unwrap();

        let b = bundle_with(vec![text_entry("a.txt", "new\n")]);
        match plan(&b, dir.path(), false) {
            Err(UnpackError::ExistingFiles(files)) => {
                assert_eq!(files, vec!["a.txt".to_string()])
            }
            other => panic!("expected ExistingFiles, got {other:?}"),
        }

        let (plans, _) = plan(&b, dir.path(), true).unwrap();
        assert!(plans[0].overwrite);
    }

    #[test]
    fn execute_writes_nested_files_and_overwrites() {
        let dir = tempdir().unwrap();
        let b = bundle_with(vec![
            text_entry("src/deep/a.rs", "fn a() {}\n"),
            text_entry("README.md", "# Hi\n"),
        ]);
        let (plans, _) = plan(&b, dir.path(), true).unwrap();
        execute(&plans).unwrap();

        assert_eq!(
            std::fs::read_to_string(dir.path().join("src/deep/a.rs")).unwrap(),
            "fn a() {}\n"
        );
        assert_eq!(
            std::fs::read_to_string(dir.path().join("README.md")).unwrap(),
            "# Hi\n"
        );

        // Overwrite works too.
        let b2 = bundle_with(vec![text_entry("README.md", "# Changed\n")]);
        let (plans2, _) = plan(&b2, dir.path(), true).unwrap();
        execute(&plans2).unwrap();
        assert_eq!(
            std::fs::read_to_string(dir.path().join("README.md")).unwrap(),
            "# Changed\n"
        );
    }
}
