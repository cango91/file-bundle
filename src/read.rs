use std::path::PathBuf;

use rayon::prelude::*;

/// The classification + content of a single candidate file after reading.
#[derive(Debug)]
pub enum Content {
    /// A valid UTF-8 text file; carries its decoded contents.
    Text(String),
    /// A non-UTF-8 (binary) file; carries its size in bytes.
    Binary(u64),
    /// A file larger than `--max-file-size`; carries its size in bytes.
    Oversize(u64),
    /// A file that could not be read; carries the error message.
    Unreadable(String),
}

/// One rendered candidate: its path paired with the read outcome.
#[derive(Debug)]
pub struct Rendered {
    pub path: PathBuf,
    pub content: Content,
}

/// Read and classify all candidates in parallel, then restore deterministic
/// path-sorted order.
///
/// Files are stat'd first so an oversize file is never fully read into memory.
pub fn read_all(candidates: Vec<PathBuf>, max_file_size: u64) -> Vec<Rendered> {
    let mut rendered: Vec<Rendered> = candidates
        .into_par_iter()
        .map(|path| {
            let content = classify(&path, max_file_size);
            Rendered { path, content }
        })
        .collect();

    // Parallel collection does not guarantee order; re-sort for determinism.
    rendered.sort_by(|a, b| a.path.cmp(&b.path));
    rendered
}

fn classify(path: &std::path::Path, max_file_size: u64) -> Content {
    let size = match std::fs::metadata(path) {
        Ok(m) => m.len(),
        Err(e) => return Content::Unreadable(e.to_string()),
    };

    if size > max_file_size {
        return Content::Oversize(size);
    }

    let bytes = match std::fs::read(path) {
        Ok(b) => b,
        Err(e) => return Content::Unreadable(e.to_string()),
    };

    match String::from_utf8(bytes) {
        Ok(s) => Content::Text(s),
        Err(_) => Content::Binary(size),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use tempfile::tempdir;

    fn write_file(dir: &std::path::Path, name: &str, bytes: &[u8]) -> PathBuf {
        let path = dir.join(name);
        let mut f = std::fs::File::create(&path).unwrap();
        f.write_all(bytes).unwrap();
        path
    }

    #[test]
    fn classify_text_file() {
        let dir = tempdir().unwrap();
        let p = write_file(dir.path(), "a.txt", b"hello world\n");
        match classify(&p, 1_000_000) {
            Content::Text(s) => assert_eq!(s, "hello world\n"),
            other => panic!("expected Text, got {other:?}"),
        }
    }

    #[test]
    fn classify_binary_file() {
        let dir = tempdir().unwrap();
        // Invalid UTF-8 bytes.
        let p = write_file(dir.path(), "b.bin", &[0xff, 0xfe, 0x00, 0x01]);
        match classify(&p, 1_000_000) {
            Content::Binary(size) => assert_eq!(size, 4),
            other => panic!("expected Binary, got {other:?}"),
        }
    }

    #[test]
    fn classify_oversize_file_is_not_read() {
        let dir = tempdir().unwrap();
        let p = write_file(dir.path(), "big.txt", b"0123456789");
        // Cap below the file's size.
        match classify(&p, 4) {
            Content::Oversize(size) => assert_eq!(size, 10),
            other => panic!("expected Oversize, got {other:?}"),
        }
    }

    #[test]
    fn classify_unreadable_missing_file() {
        let dir = tempdir().unwrap();
        let p = dir.path().join("does_not_exist.txt");
        match classify(&p, 1_000_000) {
            Content::Unreadable(_) => {}
            other => panic!("expected Unreadable, got {other:?}"),
        }
    }

    #[test]
    fn read_all_preserves_sorted_order() {
        let dir = tempdir().unwrap();
        let c = write_file(dir.path(), "c.txt", b"c");
        let a = write_file(dir.path(), "a.txt", b"a");
        let b = write_file(dir.path(), "b.txt", b"b");
        // Feed in unsorted order.
        let rendered = read_all(vec![c, a, b], 1_000_000);
        let names: Vec<_> = rendered
            .iter()
            .map(|r| r.path.file_name().unwrap().to_string_lossy().to_string())
            .collect();
        assert_eq!(names, vec!["a.txt", "b.txt", "c.txt"]);
    }
}
