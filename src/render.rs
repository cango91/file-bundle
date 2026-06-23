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
                // NB: this is the byte length of the decoded UTF-8 text we
                // include, not the file's on-disk size. They match for plain
                // UTF-8 files; the distinction only matters conceptually.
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
///
/// When `line_numbers` is true (the default, unless `--no-line-numbers` is
/// given), the Markdown format annotates the manifest and each section header
/// with the absolute, 1-based line range of that file's contents in the bundle
/// — e.g. `### src/main.rs  (lines 12-15)` — so the single bundled file is
/// easily searchable/extractable for LLMs. `raw` format is unaffected.
pub fn render(
    rendered: &[Rendered],
    stats: &Stats,
    root: &Path,
    format: Format,
    sep: &str,
    no_markers: bool,
    line_numbers: bool,
) -> String {
    match format {
        Format::Markdown => render_md(rendered, stats, root, no_markers, line_numbers),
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

fn render_md(
    rendered: &[Rendered],
    stats: &Stats,
    root: &Path,
    no_markers: bool,
    line_numbers: bool,
) -> String {
    // Two-pass scheme for the absolute `(lines X-Y)` range indicator:
    //
    // The line range of a file's *contents* (inside its fence) depends on the
    // line count of the head (header + manifest), which in turn depends only on
    // the number of rendered entries — never on whether range text is shown,
    // because the range is always appended inline to a single existing line
    // (manifest entry and section header). It therefore never adds a newline.
    //
    // Pass 1 builds the body *without* ranges, recording the relative
    // (body-0-based) content line range for each file. We then count the head's
    // newlines via the same builder used with ranges, and (if requested) rebuild
    // head+body with `absolute = head_lines + relative`. Because injected text
    // adds no newlines, the relative ranges stay valid in pass 2.

    // `ranges[i]` = Some((start, end)) for a text file's content lines, 0-based
    // into the body; None for omitted files.
    let (body, ranges) = build_body_md(rendered, root, no_markers, None);

    if !line_numbers {
        // No annotation: head is range-free and unchanged.
        let head = build_head_md(rendered, stats, root, &[]);
        return format!("{head}{body}");
    }

    // Count head newlines using the *with-ranges* head builder so the absolute
    // offsets line up with the final rendered head.
    let head = build_head_md(rendered, stats, root, &ranges);
    let head_lines = count_newlines(&head);

    // Shift relative (0-based) ranges to absolute (1-based) line numbers in the
    // full document. A relative span [s, e] becomes lines [head_lines + s + 1,
    // head_lines + e + 1].
    let abs_ranges: Vec<Option<(usize, usize)>> = ranges
        .iter()
        .map(|r| r.map(|(s, e)| (head_lines + s + 1, head_lines + e + 1)))
        .collect();

    let head = build_head_md(rendered, stats, root, &abs_ranges);
    let (body, _) = build_body_md(rendered, root, no_markers, Some(&abs_ranges));
    format!("{head}{body}")
}

/// Build the Markdown head: the `# Bundle` title, summary line, and the
/// `## Manifest` listing, followed by a `\n---\n` separator. Each manifest line
/// optionally gets an inline `  (lines X-Y)` annotation from `ranges[i]`.
fn build_head_md(
    rendered: &[Rendered],
    stats: &Stats,
    root: &Path,
    ranges: &[Option<(usize, usize)>],
) -> String {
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
    for (i, r) in rendered.iter().enumerate() {
        let rel = rel_display(&r.path, root);
        match omit_note(&r.content) {
            Some(note) => out.push_str(&format!("{rel}  [{note}]\n")),
            None => match ranges.get(i).and_then(|x| *x) {
                Some((start, end)) => out.push_str(&format!("{rel}  (lines {start}-{end})\n")),
                None => out.push_str(&format!("{rel}\n")),
            },
        }
    }
    out.push_str("\n---\n");

    out
}

/// Build the Markdown body: one `### {path}` section per file. When
/// `ranges` is `Some`, section headers get an inline `  (lines X-Y)` annotation
/// drawn from `ranges[i]`.
///
/// Returns the body string and a `Vec<Option<(usize, usize)>>` giving the
/// *0-based, into-the-returned-body* content line range for each file
/// (`None` for omitted files), regardless of whether ranges were rendered.
fn build_body_md(
    rendered: &[Rendered],
    root: &Path,
    no_markers: bool,
    ranges: Option<&[Option<(usize, usize)>]>,
) -> (String, Vec<Option<(usize, usize)>>) {
    let mut out = String::new();
    let mut rel_ranges = Vec::with_capacity(rendered.len());

    for (i, r) in rendered.iter().enumerate() {
        let rel = rel_display(&r.path, root);

        // Track the 0-based body line at which this file's content begins. The
        // section header and the opening fence line precede the content.
        match &r.content {
            Content::Text(contents) => {
                let header_line = format!("\n### {rel}");
                let with_range = match ranges.and_then(|x| x.get(i)).and_then(|x| *x) {
                    Some((start, end)) => format!("{header_line}  (lines {start}-{end})\n"),
                    None => format!("{header_line}\n"),
                };
                out.push_str(&with_range);

                let lang = language_for(&r.path);
                let fence = fence_for(contents);
                out.push_str(&format!("{fence}{lang}\n"));

                // Content begins on the current (0-based) body line.
                let content_start = count_newlines(&out);
                out.push_str(contents);
                if !contents.ends_with('\n') {
                    out.push('\n');
                }
                let content_end = count_newlines(&out).saturating_sub(1);

                out.push_str(&format!("{fence}\n"));
                rel_ranges.push(Some((content_start, content_end)));
            }

            other => {
                let header_line = format!("\n### {rel}\n");
                out.push_str(&header_line);
                if !no_markers && let Some(marker) = inline_marker(other) {
                    out.push_str(&format!("> {marker}\n"));
                }
                rel_ranges.push(None);
            }
        }
    }

    (out, rel_ranges)
}

/// Count the number of `\n` bytes in `s`.
fn count_newlines(s: &str) -> usize {
    s.bytes().filter(|&b| b == b'\n').count()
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

/// Choose a Markdown fence long enough to wrap `contents` without an inner
/// fenced block prematurely closing it.
///
/// CommonMark requires the closing fence to be at least as long as the opener,
/// and a fenced block can't contain a backtick run as long as its own fence.
/// We scan for the longest run of leading backticks on any line and open/close
/// with one more than that (never fewer than 3).
fn fence_for(contents: &str) -> String {
    let longest_run = contents
        .lines()
        .filter(|l| l.trim_start().starts_with("```"))
        .map(|l| l.trim_start().chars().take_while(|&c| c == '`').count())
        .max()
        .unwrap_or(0);
    "`".repeat(longest_run.max(2) + 1) // >=3, and always longer than any inner run
}

/// Map a file extension to a Markdown code-fence language hint.
fn language_for(path: &Path) -> &'static str {
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
    // Match case-insensitively against canonical (lowercase) extensions
    // without allocating a lowercased copy per file.
    let matches = |arm: &str| ext.eq_ignore_ascii_case(arm);
    match ext {
        _ if matches("rs") => "rust",
        _ if matches("py") => "python",
        _ if matches("js") || matches("mjs") || matches("cjs") => "javascript",
        _ if matches("ts") => "typescript",
        _ if matches("tsx") => "tsx",
        _ if matches("jsx") => "jsx",
        _ if matches("go") => "go",
        _ if matches("c") || matches("h") => "c",
        _ if matches("cpp")
            || matches("cc")
            || matches("cxx")
            || matches("hpp")
            || matches("hh") =>
        {
            "cpp"
        }
        _ if matches("java") => "java",
        _ if matches("kt") || matches("kts") => "kotlin",
        _ if matches("swift") => "swift",
        _ if matches("rb") => "ruby",
        _ if matches("php") => "php",
        _ if matches("cs") => "csharp",
        _ if matches("sh") || matches("bash") || matches("zsh") => "bash",
        _ if matches("html") || matches("htm") => "html",
        _ if matches("css") => "css",
        _ if matches("scss") || matches("sass") => "scss",
        _ if matches("json") => "json",
        _ if matches("yaml") || matches("yml") => "yaml",
        _ if matches("toml") => "toml",
        _ if matches("xml") => "xml",
        _ if matches("md") || matches("markdown") => "markdown",
        _ if matches("sql") => "sql",
        _ if matches("lua") => "lua",
        _ if matches("r") => "r",
        _ if matches("scala") => "scala",
        _ if matches("dart") => "dart",
        _ if matches("ex") || matches("exs") => "elixir",
        _ if matches("erl") => "erlang",
        _ if matches("hs") => "haskell",
        _ if matches("clj") || matches("cljs") => "clojure",
        _ if matches("pl") || matches("pm") => "perl",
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
        let out = render(
            &rendered,
            &stats,
            root,
            Format::Markdown,
            "----",
            false,
            true,
        );

        assert!(out.starts_with("# Bundle: proj\n"));
        assert!(out.contains("## Manifest\n"));
        assert!(out.contains("src/main.rs"));
        assert!(out.contains("### src/main.rs"));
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
        let out = render(
            &rendered,
            &stats,
            root,
            Format::Markdown,
            "----",
            false,
            true,
        );
        assert!(out.contains("no newline\n```\n"));
    }

    #[test]
    fn fence_for_plain_content_uses_three_backticks() {
        assert_eq!(fence_for("fn main() {}\n"), "```");
        assert_eq!(fence_for(""), "```");
    }

    #[test]
    fn fence_for_grows_past_inner_fences() {
        // Content with a 3-backtick block needs a 4-backtick wrapper.
        let inner = "intro\n```rust\nlet x = 1;\n```\noutro\n";
        assert_eq!(fence_for(inner), "````");

        // A 4-backtick run inside needs 5 backticks.
        let deeper = "````\nnested\n````\n";
        assert_eq!(fence_for(deeper), "`````");
    }

    #[test]
    fn fence_for_ignores_inline_backticks() {
        // Backticks not starting a line (after trim) don't extend the fence.
        assert_eq!(fence_for("use the `cmd` macro\n"), "```");
    }

    #[test]
    fn markdown_wraps_file_with_inner_fence_without_breaking() {
        let root = Path::new("proj");
        // A markdown file that itself contains a fenced code block.
        let body = "# Doc\n\n```rust\nfn x() {}\n```\n";
        let rendered = vec![text("proj/README.md", body)];
        let stats = compute_stats(&rendered);
        let out = render(
            &rendered,
            &stats,
            root,
            Format::Markdown,
            "----",
            false,
            true,
        );

        // The outer fence must be longer than the inner 3-backtick run.
        assert!(out.contains("````markdown\n"));
        // And the closing fence matches the opener length.
        assert!(out.contains("```\n````\n"));
    }

    #[test]
    fn raw_uses_separator_and_relative_path() {
        let root = Path::new("proj");
        let rendered = vec![text("proj/a.txt", "hello\n")];
        let stats = compute_stats(&rendered);
        let out = render(&rendered, &stats, root, Format::Raw, "====", false, false);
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

        let with = render(
            &rendered,
            &stats,
            root,
            Format::Markdown,
            "----",
            false,
            true,
        );
        assert!(with.contains("> [binary file"));
        assert!(with.contains("[binary,")); // manifest note

        let without = render(
            &rendered,
            &stats,
            root,
            Format::Markdown,
            "----",
            true,
            true,
        );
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

        let with = render(&rendered, &stats, root, Format::Raw, "----", false, false);
        assert!(with.contains("[file exceeds size cap"));

        let without = render(&rendered, &stats, root, Format::Raw, "----", true, false);
        assert!(!without.contains("[file exceeds size cap"));
        // Header line with the path is still present.
        assert!(without.contains("---- big.log\n"));
    }

    #[test]
    fn markdown_line_numbers_default_on_annotates_manifest_and_section() {
        let root = Path::new("proj");
        let rendered = vec![text("proj/a.txt", "hello\n")];
        let stats = compute_stats(&rendered);
        let out = render(
            &rendered,
            &stats,
            root,
            Format::Markdown,
            "----",
            false,
            true,
        );

        // Both the manifest entry and the section header carry a "(lines X-Y)".
        assert!(out.contains("a.txt  (lines "));
        assert!(out.contains("### a.txt  (lines "));
    }

    #[test]
    fn markdown_line_numbers_are_accurate_single_file() {
        let root = Path::new("proj");
        let rendered = vec![text("proj/a.txt", "hello\n")];
        let stats = compute_stats(&rendered);
        let out = render(
            &rendered,
            &stats,
            root,
            Format::Markdown,
            "----",
            false,
            true,
        );

        // Split on '\n': element 0 == line 1, so 1-based == index + 1.
        let lines: Vec<&str> = out.split('\n').collect();
        let content_line_1based = lines.iter().position(|l| *l == "hello").unwrap() + 1;

        let manifest = lines
            .iter()
            .find(|l| l.starts_with("a.txt  (lines"))
            .expect("manifest range line");
        assert!(
            manifest.contains(&format!("(lines {c}-{c})", c = content_line_1based)),
            "manifest range mismatch: {manifest}"
        );

        let section = lines
            .iter()
            .find(|l| l.starts_with("### a.txt  (lines"))
            .expect("section range line");
        assert!(
            section.contains(&format!("(lines {c}-{c})", c = content_line_1based)),
            "section range mismatch: {section}"
        );
    }

    #[test]
    fn markdown_line_numbers_are_accurate_multi_file() {
        let root = Path::new("proj");
        let rendered = vec![
            text("proj/a.txt", "hello\n"),
            text("proj/b.txt", "world\nfoo\n"),
        ];
        let stats = compute_stats(&rendered);
        let out = render(
            &rendered,
            &stats,
            root,
            Format::Markdown,
            "----",
            false,
            true,
        );

        let lines: Vec<&str> = out.split('\n').collect();
        let a_line = lines.iter().position(|l| *l == "hello").unwrap() + 1;
        let b_start = lines.iter().position(|l| *l == "world").unwrap() + 1;
        let b_end = lines.iter().position(|l| *l == "foo").unwrap() + 1;

        assert!(out.contains(&format!("a.txt  (lines {a_line}-{a_line})")));
        assert!(out.contains(&format!("### a.txt  (lines {a_line}-{a_line})")));
        assert!(out.contains(&format!("b.txt  (lines {b_start}-{b_end})")));
        assert!(out.contains(&format!("### b.txt  (lines {b_start}-{b_end})")));
    }

    #[test]
    fn markdown_no_line_numbers_suppresses_ranges() {
        let root = Path::new("proj");
        let rendered = vec![text("proj/a.txt", "hello\n")];
        let stats = compute_stats(&rendered);
        let out = render(
            &rendered,
            &stats,
            root,
            Format::Markdown,
            "----",
            false,
            false,
        );

        assert!(!out.contains("(lines"));
        // Plain manifest/section headers are restored.
        assert!(out.contains("a.txt\n"));
        assert!(out.contains("### a.txt\n"));
    }

    #[test]
    fn markdown_line_numbers_omitted_files_get_no_range() {
        let root = Path::new("proj");
        let rendered = vec![
            text("proj/a.txt", "hello\n"),
            Rendered {
                path: PathBuf::from("proj/b.bin"),
                content: Content::Binary(2048),
            },
        ];
        let stats = compute_stats(&rendered);
        let out = render(
            &rendered,
            &stats,
            root,
            Format::Markdown,
            "----",
            false,
            true,
        );

        // Text file is annotated.
        assert!(out.contains("a.txt  (lines "));
        assert!(out.contains("### a.txt  (lines "));
        // Binary file keeps its omit note and gets no range.
        assert!(out.contains("b.bin  [binary,"));
        assert!(!out.contains("b.bin  (lines"));
        assert!(out.contains("### b.bin\n"));
    }
}
