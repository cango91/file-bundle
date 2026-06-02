use std::path::{Path, PathBuf};

use ignore::WalkBuilder;
use ignore::overrides::OverrideBuilder;

/// Build the candidate file list for a bundle run.
///
/// Walks `src_dir` honoring `.gitignore`/`.ignore` (unless `respect_ignore` is
/// false) and skipping hidden files (unless `show_hidden` is true). User globs
/// in `-g` form (with optional `!` exclusions) are applied as overrides.
///
/// Crucially, this is called *before* any output temp file is created, so the
/// fresh bundle can never appear in the candidate set. The one residual case —
/// a *previous* run's bundle already sitting in the tree — is excluded by the
/// `exclude` argument (the resolved destination path), compared with `same-file`
/// semantics when it already exists on disk.
///
/// Returns candidate paths sorted by path for deterministic output.
pub fn collect_candidates(
    src_dir: &Path,
    globs: &[String],
    respect_ignore: bool,
    show_hidden: bool,
    exclude: Option<&Path>,
) -> Result<Vec<PathBuf>, ignore::Error> {
    let mut builder = WalkBuilder::new(src_dir);
    builder
        .hidden(!show_hidden)
        .git_ignore(respect_ignore)
        .git_global(respect_ignore)
        .git_exclude(respect_ignore)
        .ignore(respect_ignore)
        .parents(respect_ignore)
        // Honor .gitignore even when the tree is not a git repository, so a
        // bare directory snapshot still respects its ignore rules.
        .require_git(false);

    // Apply user-provided include/exclude globs as overrides. An empty glob set
    // means "include everything" (fbundle == fbundle -g '**/*').
    if !globs.is_empty() {
        let mut ob = OverrideBuilder::new(src_dir);
        for g in globs {
            ob.add(g)?;
        }
        builder.overrides(ob.build()?);
    }

    // Resolve the pre-existing destination once, so we can compare by identity
    // rather than by (possibly differing) path spelling.
    let exclude_handle = exclude.and_then(|p| same_file::Handle::from_path(p).ok());

    let mut files = Vec::new();
    for result in builder.build() {
        let entry = match result {
            Ok(e) => e,
            Err(_) => continue,
        };

        // Only collect regular files.
        match entry.file_type() {
            Some(ft) if ft.is_file() => {}
            _ => continue,
        }

        let path = entry.into_path();

        // Drop last run's bundle if it's still in the tree.
        if let Some(handle) = &exclude_handle
            && let Ok(h) = same_file::Handle::from_path(&path)
            && &h == handle
        {
            continue;
        }

        files.push(path);
    }

    files.sort();
    Ok(files)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::io::Write;
    use tempfile::tempdir;

    fn touch(dir: &Path, rel: &str, body: &[u8]) -> PathBuf {
        let path = dir.join(rel);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        let mut f = fs::File::create(&path).unwrap();
        f.write_all(body).unwrap();
        path
    }

    /// Collect the candidate file names relative to `root`, forward-slashed.
    fn rel_names(files: &[PathBuf], root: &Path) -> Vec<String> {
        files
            .iter()
            .map(|p| {
                p.strip_prefix(root)
                    .unwrap_or(p)
                    .to_string_lossy()
                    .replace('\\', "/")
            })
            .collect()
    }

    #[test]
    fn collects_everything_with_no_globs() {
        let dir = tempdir().unwrap();
        touch(dir.path(), "a.rs", b"a");
        touch(dir.path(), "b.txt", b"b");
        let files = collect_candidates(dir.path(), &[], true, false, None).unwrap();
        let names = rel_names(&files, dir.path());
        assert_eq!(names, vec!["a.rs", "b.txt"]);
    }

    #[test]
    fn include_glob_filters_by_extension() {
        let dir = tempdir().unwrap();
        touch(dir.path(), "a.rs", b"a");
        touch(dir.path(), "b.txt", b"b");
        touch(dir.path(), "src/c.rs", b"c");
        let globs = vec!["**/*.rs".to_string()];
        let files = collect_candidates(dir.path(), &globs, true, false, None).unwrap();
        let names = rel_names(&files, dir.path());
        assert_eq!(names, vec!["a.rs", "src/c.rs"]);
    }

    #[test]
    fn exclude_glob_drops_matches() {
        let dir = tempdir().unwrap();
        touch(dir.path(), "a.js", b"a");
        touch(dir.path(), "a.min.js", b"min");
        let globs = vec!["**/*.js".to_string(), "!**/*.min.js".to_string()];
        let files = collect_candidates(dir.path(), &globs, true, false, None).unwrap();
        let names = rel_names(&files, dir.path());
        assert_eq!(names, vec!["a.js"]);
    }

    #[test]
    fn gitignore_respected_by_default_and_overridable() {
        let dir = tempdir().unwrap();
        touch(dir.path(), ".gitignore", b"ignored.txt\n");
        touch(dir.path(), "kept.txt", b"keep");
        touch(dir.path(), "ignored.txt", b"nope");

        // Default: ignore rules honored (require_git=false makes this work
        // even without a real .git directory).
        let respected = collect_candidates(dir.path(), &[], true, false, None).unwrap();
        let names = rel_names(&respected, dir.path());
        assert!(names.contains(&"kept.txt".to_string()));
        assert!(!names.contains(&"ignored.txt".to_string()));

        // With respect_ignore=false, the ignored file reappears.
        let all = collect_candidates(dir.path(), &[], false, false, None).unwrap();
        let all_names = rel_names(&all, dir.path());
        assert!(all_names.contains(&"ignored.txt".to_string()));
    }

    #[test]
    fn hidden_files_skipped_unless_requested() {
        let dir = tempdir().unwrap();
        touch(dir.path(), "visible.txt", b"v");
        touch(dir.path(), ".secret", b"s");

        let without_hidden = collect_candidates(dir.path(), &[], true, false, None).unwrap();
        let names = rel_names(&without_hidden, dir.path());
        assert!(names.contains(&"visible.txt".to_string()));
        assert!(!names.contains(&".secret".to_string()));

        let with_hidden = collect_candidates(dir.path(), &[], true, true, None).unwrap();
        let names = rel_names(&with_hidden, dir.path());
        assert!(names.contains(&".secret".to_string()));
    }

    #[test]
    fn prior_bundle_excluded_by_identity() {
        let dir = tempdir().unwrap();
        touch(dir.path(), "a.txt", b"a");
        let bundle = touch(dir.path(), "file_bundle.md", b"old bundle");

        let files =
            collect_candidates(dir.path(), &[], true, false, Some(bundle.as_path())).unwrap();
        let names = rel_names(&files, dir.path());
        assert!(names.contains(&"a.txt".to_string()));
        assert!(
            !names.contains(&"file_bundle.md".to_string()),
            "prior bundle must be excluded from the candidate set"
        );
    }

    #[test]
    fn output_is_sorted_deterministically() {
        let dir = tempdir().unwrap();
        touch(dir.path(), "z.txt", b"z");
        touch(dir.path(), "m.txt", b"m");
        touch(dir.path(), "a.txt", b"a");
        let files = collect_candidates(dir.path(), &[], true, false, None).unwrap();
        let names = rel_names(&files, dir.path());
        assert_eq!(names, vec!["a.txt", "m.txt", "z.txt"]);
    }
}
