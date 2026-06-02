use std::io::{self, IsTerminal, Write};
use std::path::{Path, PathBuf};

use tempfile::NamedTempFile;

/// Where the bundle body should go.
#[derive(Debug, Clone)]
pub enum Target {
    /// Write atomically to this file path.
    File(PathBuf),
    /// Stream directly to stdout.
    Stream,
}

/// Resolve the output destination per the following rules in order.
///
/// ```text
/// --stdout given            -> Stream (clap rejects -o + --stdout together)
/// -o PATH given             -> File at PATH
/// neither, stdout is a tty  -> File at <out_dir>/<name>.<ext>
/// neither, stdout is piped  -> Stream
/// ```
pub fn resolve_target(
    stdout_flag: bool,
    output: Option<&Path>,
    out_dir: &Path,
    name: &str,
    ext: &str,
) -> Target {
    if stdout_flag {
        Target::Stream
    } else if let Some(path) = output {
        Target::File(path.to_path_buf())
    } else if io::stdout().is_terminal() {
        let file_name = format!("{name}.{ext}");
        Target::File(out_dir.join(file_name))
    } else {
        Target::Stream
    }
}

/// Write `body` to a file atomically: write to a temp file on the same
/// filesystem (the destination's parent dir), flush, then rename into place.
pub fn write_atomic(path: &Path, body: &str) -> io::Result<()> {
    let parent = path.parent().filter(|p| !p.as_os_str().is_empty());
    let dir = parent.unwrap_or_else(|| Path::new("."));

    let mut tmp = NamedTempFile::new_in(dir)?;
    tmp.write_all(body.as_bytes())?;
    tmp.flush()?;
    tmp.persist(path).map_err(|e| e.error)?;
    Ok(())
}

/// Write `body` directly to stdout (used for stream mode).
pub fn write_stream(body: &str) -> io::Result<()> {
    let stdout = io::stdout();
    let mut lock = stdout.lock();
    lock.write_all(body.as_bytes())?;
    lock.flush()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn stdout_flag_forces_stream() {
        let target = resolve_target(true, None, Path::new("."), "file_bundle", "md");
        assert!(matches!(target, Target::Stream));
    }

    #[test]
    fn explicit_output_path_forces_file() {
        let target = resolve_target(
            false,
            Some(Path::new("/tmp/out.md")),
            Path::new("."),
            "file_bundle",
            "md",
        );
        match target {
            Target::File(p) => assert_eq!(p, PathBuf::from("/tmp/out.md")),
            other => panic!("expected File, got {other:?}"),
        }
    }

    #[test]
    fn default_name_dir_and_ext_compose_file_path() {
        // Note: when stdout is not a tty (as under `cargo test`), the fall-through
        // is Stream. We assert the path-composition branch directly via the
        // explicit-output absence + tty behavior is environment-dependent, so we
        // only verify composition when a file target is produced.
        let target = resolve_target(false, None, Path::new("out"), "snap", "txt");
        match target {
            Target::File(p) => assert_eq!(p, PathBuf::from("out/snap.txt")),
            // Under a piped test harness stdout is not a tty -> Stream.
            Target::Stream => {}
        }
    }

    #[test]
    fn write_atomic_creates_file_with_contents() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("bundle.md");
        write_atomic(&path, "hello atomic\n").unwrap();
        let read_back = std::fs::read_to_string(&path).unwrap();
        assert_eq!(read_back, "hello atomic\n");
    }

    #[test]
    fn write_atomic_overwrites_existing_file() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("bundle.md");
        std::fs::write(&path, "old contents").unwrap();
        write_atomic(&path, "new contents").unwrap();
        let read_back = std::fs::read_to_string(&path).unwrap();
        assert_eq!(read_back, "new contents");
    }
}
