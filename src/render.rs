use std::path::Path;

use bytesize::ByteSize;

use crate::cli::Format;
use crate::read::{Content, Rendered};

/// Aggregate counts and size estimates for the summary line.
#[derive(Debug, Default, Clone, Copy)]
pub struct Stats {
    /// Number of text files included in the bundle.
    pub files: usize,
    /// Number of files omitted (binary, oversize, or unreadable).
    pub omitted: usize,
    /// Total bytes of included text content.
    pub total_bytes: u64,
    /// Rough token estimate (~chars / 4).
    pub est_tokens: u64,
}

impl Stats {
    pub fn human_size(&self) -> String {
        ByteSize::b(self.total_bytes).to_string()
    }
}

/// Compute summary statistics over the rendered candidate set.
pub fn compute_stats(rendered: &[Rendered]) -> Stats {
    let mut stats = Stats::default();
    let mut total_chars: u64 = 0;
    for r in rendered {
        match &r.content {
            Content::Text(s) => {
                stats.files += 1;
                stats.total_bytes += s.len() as u64;
                total_chars += s.chars().count() as u64;
            }
            Content::Binary(_) | Content::Oversize(_) | Content::Unreadable(_) => {
                stats.omitted += 1;
            }
        }
    }
    stats.est_tokens = total_chars / 4;
    stats
}

/// Render the full bundle body in the requested format.
pub fn render(
    rendered: &[Rendered],
    stats: &Stats,
    root: &Path,
    format: Format,
    sep: &str,
    no_markers: bool,
) -> String {
    match format {
        Format::Markdown => render_md(rendered, stats, root, no_markers),
        Format::Raw => render_raw(rendered, root, sep, no_markers),
    }
}

/// Path of `path` relative to `root`, with forward slashes, for display.
fn rel_display(path: &Path, root: &Path) -> String {
    let rel = path.strip_prefix(root).unwrap_or(path);
    let s = rel.to_string_lossy().replace('\\', "/");
    if s.is_empty() {
        path.to_string_lossy().replace('\\', "/")
    } else {
        s
    }
}

fn omit_note(content: &Content) -> Option<String> {
    match content {
        Content::Binary(size) => Some(format!("binary, {}", ByteSize::b(*size))),
        Content::Oversize(size) => Some(format!("over size cap, {}", ByteSize::b(*size))),
        Content::Unreadable(err) => Some(format!("unreadable: {err}")),
        Content::Text(_) => None,
    }
}

/// Inline body marker for a non-text file (both formats share the wording).
fn inline_marker(content: &Content) -> Option<String> {
    match content {
        Content::Binary(size) => Some(format!(
            "[binary file, {}, contents omitted]",
            ByteSize::b(*size)
        )),
        Content::Oversize(size) => Some(format!(
            "[file exceeds size cap, {}, contents omitted]",
            ByteSize::b(*size)
        )),
        Content::Unreadable(err) => Some(format!("[unreadable: {err}]")),
        Content::Text(_) => None,
    }
}

fn render_md(rendered: &[Rendered], stats: &Stats, root: &Path, no_markers: bool) -> String {
    let mut out = String::new();

    // Header
    out.push_str(&format!("# Bundle: {}\n", rel_root(root)));
    out.push_str(&format!(
        "{} files · {} · ~{} tokens (estimated)\n\n",
        stats.files,
        stats.human_size(),
        stats.est_tokens
    ));

    // Manifest
    out.push_str("## Manifest\n");
    for r in rendered {
        let rel = rel_display(&r.path, root);
        match omit_note(&r.content) {
            Some(note) => out.push_str(&format!("{rel}  [{note}]\n")),
            None => out.push_str(&format!("{rel}\n")),
        }
    }
    out.push_str("\n---\n");

    // Sections
    for r in rendered {
        let rel = rel_display(&r.path, root);
        out.push_str(&format!("\n### {rel}\n"));
        match &r.content {
            Content::Text(contents) => {
                let lang = language_for(&r.path);
                out.push_str(&format!("```{lang}\n"));
                out.push_str(contents);
                if !contents.ends_with('\n') {
                    out.push('\n');
                }
                out.push_str("```\n");
            }
            other => {
                if !no_markers && let Some(marker) = inline_marker(other) {
                    out.push_str(&format!("> {marker}\n"));
                }
            }
        }
    }

    out
}

fn render_raw(rendered: &[Rendered], root: &Path, sep: &str, no_markers: bool) -> String {
    let mut out = String::new();
    for r in rendered {
        let rel = rel_display(&r.path, root);
        out.push_str(&format!("{sep} {rel}\n"));
        match &r.content {
            Content::Text(contents) => {
                out.push_str(contents);
                if !contents.ends_with('\n') {
                    out.push('\n');
                }
            }
            other => {
                if !no_markers && let Some(marker) = inline_marker(other) {
                    out.push_str(&format!("{marker}\n"));
                }
            }
        }
    }
    out
}

/// Display form of the bundle root for the md header.
fn rel_root(root: &Path) -> String {
    let s = root.to_string_lossy();
    if s == "." || s.is_empty() {
        ".".to_string()
    } else {
        s.to_string()
    }
}

/// Map a file extension to a Markdown code-fence language hint.
fn language_for(path: &Path) -> &'static str {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    match ext.as_str() {
        "rs" => "rust",
        "py" => "python",
        "js" | "mjs" | "cjs" => "javascript",
        "ts" => "typescript",
        "tsx" => "tsx",
        "jsx" => "jsx",
        "go" => "go",
        "c" | "h" => "c",
        "cpp" | "cc" | "cxx" | "hpp" | "hh" => "cpp",
        "java" => "java",
        "kt" | "kts" => "kotlin",
        "swift" => "swift",
        "rb" => "ruby",
        "php" => "php",
        "cs" => "csharp",
        "sh" | "bash" | "zsh" => "bash",
        "html" | "htm" => "html",
        "css" => "css",
        "scss" | "sass" => "scss",
        "json" => "json",
        "yaml" | "yml" => "yaml",
        "toml" => "toml",
        "xml" => "xml",
        "md" | "markdown" => "markdown",
        "sql" => "sql",
        "lua" => "lua",
        "r" => "r",
        "scala" => "scala",
        "dart" => "dart",
        "ex" | "exs" => "elixir",
        "erl" => "erlang",
        "hs" => "haskell",
        "clj" | "cljs" => "clojure",
        "pl" | "pm" => "perl",
        _ => "",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn text(path: &str, body: &str) -> Rendered {
        Rendered {
            path: PathBuf::from(path),
            content: Content::Text(body.to_string()),
        }
    }

    #[test]
    fn stats_counts_text_and_omitted() {
        let rendered = vec![
            text("root/a.rs", "fn main() {}\n"),
            Rendered {
                path: PathBuf::from("root/b.bin"),
                content: Content::Binary(1024),
            },
            Rendered {
                path: PathBuf::from("root/c.big"),
                content: Content::Oversize(9_000_000),
            },
            Rendered {
                path: PathBuf::from("root/d.txt"),
                content: Content::Unreadable("permission denied".into()),
            },
        ];
        let stats = compute_stats(&rendered);
        assert_eq!(stats.files, 1);
        assert_eq!(stats.omitted, 3);
        assert_eq!(stats.total_bytes, "fn main() {}\n".len() as u64);
    }

    #[test]
    fn token_estimate_is_chars_over_four() {
        // 8 ASCII chars -> 8/4 = 2 tokens.
        let rendered = vec![text("a.txt", "abcdefgh")];
        let stats = compute_stats(&rendered);
        assert_eq!(stats.est_tokens, 2);
    }

    #[test]
    fn language_for_maps_known_extensions() {
        assert_eq!(language_for(Path::new("a.rs")), "rust");
        assert_eq!(language_for(Path::new("a.PY")), "python");
        assert_eq!(language_for(Path::new("a.tsx")), "tsx");
        assert_eq!(language_for(Path::new("a.unknownext")), "");
        assert_eq!(language_for(Path::new("noext")), "");
    }

    #[test]
    fn rel_display_strips_root_forward_slashes() {
        let root = Path::new("proj");
        assert_eq!(rel_display(Path::new("proj/src/x.rs"), root), "src/x.rs");
    }

    #[test]
    fn markdown_has_header_manifest_and_fenced_sections() {
        let root = Path::new("proj");
        let rendered = vec![text("proj/src/main.rs", "fn main() {}\n")];
        let stats = compute_stats(&rendered);
        let out = render(&rendered, &stats, root, Format::Markdown, "----", false);

        assert!(out.starts_with("# Bundle: proj\n"));
        assert!(out.contains("## Manifest\n"));
        assert!(out.contains("src/main.rs\n"));
        assert!(out.contains("### src/main.rs\n"));
        assert!(out.contains("```rust\n"));
        assert!(out.contains("fn main() {}\n"));
        assert!(out.contains("```\n"));
    }

    #[test]
    fn markdown_appends_trailing_newline_to_fence_when_missing() {
        let root = Path::new("proj");
        // No trailing newline in the source content.
        let rendered = vec![text("proj/a.txt", "no newline")];
        let stats = compute_stats(&rendered);
        let out = render(&rendered, &stats, root, Format::Markdown, "----", false);
        assert!(out.contains("no newline\n```\n"));
    }

    #[test]
    fn raw_uses_separator_and_relative_path() {
        let root = Path::new("proj");
        let rendered = vec![text("proj/a.txt", "hello\n")];
        let stats = compute_stats(&rendered);
        let out = render(&rendered, &stats, root, Format::Raw, "====", false);
        assert_eq!(out, "==== a.txt\nhello\n");
    }

    #[test]
    fn markdown_marker_emitted_for_binary_unless_suppressed() {
        let root = Path::new("proj");
        let rendered = vec![Rendered {
            path: PathBuf::from("proj/img.png"),
            content: Content::Binary(2048),
        }];
        let stats = compute_stats(&rendered);

        let with = render(&rendered, &stats, root, Format::Markdown, "----", false);
        assert!(with.contains("> [binary file"));
        assert!(with.contains("[binary,")); // manifest note

        let without = render(&rendered, &stats, root, Format::Markdown, "----", true);
        assert!(!without.contains("> [binary file"));
        // Manifest note is independent of the no_markers body suppression.
        assert!(without.contains("[binary,"));
    }

    #[test]
    fn raw_marker_suppressed_with_no_markers() {
        let root = Path::new("proj");
        let rendered = vec![Rendered {
            path: PathBuf::from("proj/big.log"),
            content: Content::Oversize(5_000_000),
        }];
        let stats = compute_stats(&rendered);

        let with = render(&rendered, &stats, root, Format::Raw, "----", false);
        assert!(with.contains("[file exceeds size cap"));

        let without = render(&rendered, &stats, root, Format::Raw, "----", true);
        assert!(!without.contains("[file exceeds size cap"));
        // Header line with the path is still present.
        assert!(without.contains("---- big.log\n"));
    }
}
