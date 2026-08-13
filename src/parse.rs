//! Parser for the Markdown bundle format produced by `render::render_md`.
//!
//! The body is the source of truth for file contents: each `### {path}`
//! section either opens a code fence (a restorable text file) or does not (an
//! entry omitted at pack time — binary, oversize, or unreadable). The manifest
//! and the `(lines X-Y)` annotations are used only for cross-checking, never
//! for extraction, so a hand- or LLM-edited bundle still unpacks faithfully.

use std::fmt;

/// A parsed Markdown bundle.
#[derive(Debug)]
pub struct ParsedBundle {
    /// The root name from the `# Bundle: {root}` title.
    pub root: String,
    /// Manifest entries, as written (used for cross-checking only).
    pub manifest: Vec<ManifestEntry>,
    /// Body sections, in order. The source of truth for contents.
    pub entries: Vec<Entry>,
}

/// One line of the `## Manifest` listing.
#[derive(Debug)]
pub struct ManifestEntry {
    pub path: String,
    pub range: Option<(usize, usize)>,
    /// The `[binary, ...]` style note for entries omitted at pack time.
    pub note: Option<String>,
}

/// The kind of a body section.
#[derive(Debug)]
pub enum EntryKind {
    /// A restorable text file; carries its contents.
    Text(String),
    /// An entry omitted at pack time; carries the body marker text if present.
    Omitted(Option<String>),
}

/// One body section.
#[derive(Debug)]
pub struct Entry {
    pub path: String,
    pub kind: EntryKind,
    /// The range declared in the section header, if any.
    pub declared_range: Option<(usize, usize)>,
    /// The actual 1-based line span of the content in the parsed document.
    pub computed_range: Option<(usize, usize)>,
}

/// Why a document could not be parsed as a Markdown bundle.
#[derive(Debug)]
pub enum ParseError {
    /// The document lacks the `# Bundle:` title, the `## Manifest` section, or
    /// the head/body separator — e.g. it is a `raw` bundle or arbitrary text.
    NotMarkdownBundle,
    /// A text section's opening fence is never closed.
    TruncatedSection { path: String },
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ParseError::NotMarkdownBundle => write!(
                f,
                "input is not an fbundle Markdown bundle (missing '# Bundle:' header, \
                 manifest, or separator); the raw format cannot be unpacked"
            ),
            ParseError::TruncatedSection { path } => {
                write!(
                    f,
                    "section '{path}' opens a code fence that is never closed"
                )
            }
        }
    }
}

impl std::error::Error for ParseError {}

/// Parse a Markdown bundle into its manifest and body entries.
pub fn parse_bundle(input: &str) -> Result<ParsedBundle, ParseError> {
    if !input.starts_with("# Bundle:") {
        return Err(ParseError::NotMarkdownBundle);
    }
    let lines: Vec<&str> = input.split('\n').collect();

    let root = lines[0]
        .trim_end_matches('\r')
        .strip_prefix("# Bundle:")
        .map(str::trim)
        .unwrap_or(".")
        .to_string();

    // Locate the manifest and read its entries (up to the first blank line).
    let mi = lines
        .iter()
        .position(|l| l.trim_end_matches('\r') == "## Manifest")
        .ok_or(ParseError::NotMarkdownBundle)?;
    let mut manifest = Vec::new();
    let mut i = mi + 1;
    while i < lines.len() && !lines[i].trim_end_matches('\r').is_empty() {
        manifest.push(parse_manifest_line(lines[i].trim_end_matches('\r')));
        i += 1;
    }

    // The head ends with a `---` separator right after the blank line.
    if lines.get(i + 1).map(|l| l.trim_end_matches('\r')) != Some("---") {
        return Err(ParseError::NotMarkdownBundle);
    }
    let body_start = i + 2;

    // Scan the body: `### {path}` sections, each either fenced (text) or not
    // (omitted at pack time).
    let mut entries = Vec::new();
    let mut i = body_start;
    while i < lines.len() {
        let line = lines[i].trim_end_matches('\r');
        if !line.starts_with("### ") {
            i += 1;
            continue;
        }
        let (path, declared_range) = split_range_annotation(&line[4..]);
        let path = path.to_string();

        match lines
            .get(i + 1)
            .and_then(|l| fence_opener(l.trim_end_matches('\r')))
        {
            Some(n) => {
                // Text section: content runs until the closing fence.
                let content_start = i + 2;
                let mut j = content_start;
                while j < lines.len() && !is_fence_close(lines[j].trim_end_matches('\r'), n) {
                    j += 1;
                }
                if j == lines.len() {
                    return Err(ParseError::TruncatedSection { path });
                }
                // Join with '\n' so the bytes (incl. any '\r') round-trip
                // exactly; the renderer guarantees content ends before the
                // closing fence on its own line, so re-add one trailing '\n'.
                let mut content = lines[content_start..j].join("\n");
                content.push('\n');
                entries.push(Entry {
                    path,
                    kind: EntryKind::Text(content),
                    declared_range,
                    computed_range: Some((content_start + 1, j)),
                });
                i = j + 1;
            }
            None => {
                // Omitted section: optional `> marker` line, no fence.
                let note = lines
                    .get(i + 1)
                    .and_then(|l| l.trim_end_matches('\r').strip_prefix("> "))
                    .map(str::to_string);
                let consumed = if note.is_some() { 2 } else { 1 };
                entries.push(Entry {
                    path,
                    kind: EntryKind::Omitted(note),
                    declared_range,
                    computed_range: None,
                });
                i += consumed;
            }
        }
    }

    Ok(ParsedBundle {
        root,
        manifest,
        entries,
    })
}

/// Cross-check the manifest against the body and the declared `(lines X-Y)`
/// annotations against the actual content spans. Returns human-readable
/// warnings; everything here is non-fatal because an edited bundle is a
/// legitimate input — extraction always follows the body.
pub fn validate(bundle: &ParsedBundle) -> Vec<String> {
    let mut warnings = Vec::new();

    for m in &bundle.manifest {
        if !bundle.entries.iter().any(|e| e.path == m.path) {
            warnings.push(format!(
                "{}: listed in the manifest but has no body section",
                m.path
            ));
        }
    }

    for e in &bundle.entries {
        let manifest = bundle.manifest.iter().find(|m| m.path == e.path);
        if manifest.is_none() {
            warnings.push(format!("{}: body section has no manifest entry", e.path));
        }
        // One warning per file even if both annotations (manifest and section
        // header) went stale — they describe the same span.
        if let Some(computed) = e.computed_range {
            let declared = e.declared_range.or(manifest.and_then(|m| m.range));
            if let Some(d) = declared
                && d != computed
            {
                warnings.push(range_warning(&e.path, d, computed));
            }
        }
    }

    warnings
}

fn range_warning(path: &str, declared: (usize, usize), computed: (usize, usize)) -> String {
    format!(
        "{path}: declared (lines {}-{}) does not match the actual content span \
         (lines {}-{}); extracting actual content (the bundle may have been edited)",
        declared.0, declared.1, computed.0, computed.1
    )
}

/// Split a trailing `  (lines X-Y)` annotation off a manifest line or section
/// header. If the tail is not a well-formed range, the whole string is the path.
fn split_range_annotation(s: &str) -> (&str, Option<(usize, usize)>) {
    if let Some(idx) = s.rfind("  (lines ")
        && let Some(range) = parse_range(&s[idx + 2..])
    {
        return (&s[..idx], Some(range));
    }
    (s, None)
}

/// Parse `(lines X-Y)` into `(X, Y)`.
fn parse_range(s: &str) -> Option<(usize, usize)> {
    let inner = s.strip_prefix("(lines ")?.strip_suffix(')')?;
    let (a, b) = inner.split_once('-')?;
    Some((a.parse().ok()?, b.parse().ok()?))
}

/// Parse one manifest line: `path  (lines X-Y)`, `path  [note]`, or `path`.
fn parse_manifest_line(line: &str) -> ManifestEntry {
    let (path, range) = split_range_annotation(line);
    if range.is_some() {
        return ManifestEntry {
            path: path.to_string(),
            range,
            note: None,
        };
    }
    if let Some(idx) = line.rfind("  [")
        && line.ends_with(']')
    {
        return ManifestEntry {
            path: line[..idx].to_string(),
            range: None,
            note: Some(line[idx + 3..line.len() - 1].to_string()),
        };
    }
    ManifestEntry {
        path: line.to_string(),
        range: None,
        note: None,
    }
}

/// If `line` opens a code fence, return the length of its backtick run (>= 3).
fn fence_opener(line: &str) -> Option<usize> {
    let n = line.chars().take_while(|&c| c == '`').count();
    (n >= 3).then_some(n)
}

/// Whether `line` closes a fence opened with `n` backticks: a run of at least
/// `n` backticks and nothing else (mirrors the renderer's `fence_for`).
fn is_fence_close(line: &str, n: usize) -> bool {
    line.len() >= n && line.chars().all(|c| c == '`')
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli::Format;
    use crate::read::{Content, Rendered};
    use crate::render::{compute_stats, render};
    use std::path::{Path, PathBuf};

    fn text(path: &str, body: &str) -> Rendered {
        Rendered {
            path: PathBuf::from(path),
            content: Content::Text(body.to_string()),
        }
    }

    fn bundle_of(rendered: &[Rendered], line_numbers: bool) -> String {
        let stats = compute_stats(rendered);
        render(
            rendered,
            &stats,
            Path::new("proj"),
            Format::Markdown,
            "----",
            false,
            line_numbers,
        )
    }

    /// The core invariant: anything the Markdown renderer emits must parse
    /// back to the same paths and contents, warning-free.
    fn assert_roundtrip(rendered: &[Rendered], line_numbers: bool) {
        let bundle = bundle_of(rendered, line_numbers);
        let parsed = parse_bundle(&bundle).expect("renderer output must parse");
        assert_eq!(parsed.root, "proj");

        let warnings = validate(&parsed);
        assert!(warnings.is_empty(), "unexpected warnings: {warnings:?}");

        let want: Vec<&Rendered> = rendered.iter().collect();
        assert_eq!(parsed.entries.len(), want.len());
        for (entry, src) in parsed.entries.iter().zip(want) {
            let rel = src
                .path
                .strip_prefix("proj")
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/");
            assert_eq!(entry.path, rel);
            match (&entry.kind, &src.content) {
                (EntryKind::Text(a), Content::Text(b)) => assert_eq!(a, b),
                (EntryKind::Omitted(_), Content::Binary(_))
                | (EntryKind::Omitted(_), Content::Oversize(_))
                | (EntryKind::Omitted(_), Content::Unreadable(_)) => {}
                (got, want) => panic!(
                    "kind mismatch for {}: got {got:?}, want {want:?}",
                    entry.path
                ),
            }
        }
    }

    #[test]
    fn roundtrip_plain_files() {
        let rendered = vec![
            text("proj/a.txt", "hello\n"),
            text("proj/src/main.rs", "fn main() {}\n"),
        ];
        assert_roundtrip(&rendered, true);
        assert_roundtrip(&rendered, false);
    }

    #[test]
    fn roundtrip_nested_fences() {
        // A Markdown file with its own fenced blocks gets a longer outer fence;
        // the parser must key off the opener length, not a fixed ``` run.
        let md = "# Doc\n\n```rust\nfn x() {}\n```\n\n````\ndeep\n````\n";
        let rendered = vec![text("proj/README.md", md)];
        assert_roundtrip(&rendered, true);
        assert_roundtrip(&rendered, false);
    }

    #[test]
    fn roundtrip_omitted_entries() {
        let rendered = vec![
            text("proj/a.txt", "hello\n"),
            Rendered {
                path: PathBuf::from("proj/img.png"),
                content: Content::Binary(2048),
            },
            Rendered {
                path: PathBuf::from("proj/big.log"),
                content: Content::Oversize(5_000_000),
            },
        ];
        assert_roundtrip(&rendered, true);

        // The manifest notes survive for reporting.
        let bundle = bundle_of(&rendered, true);
        let parsed = parse_bundle(&bundle).unwrap();
        let notes: Vec<&str> = parsed
            .manifest
            .iter()
            .filter_map(|m| m.note.as_deref())
            .collect();
        assert_eq!(notes.len(), 2);
        assert!(notes[0].starts_with("binary,"));
        assert!(notes[1].starts_with("over size cap,"));
    }

    #[test]
    fn roundtrip_content_without_trailing_newline_gains_one() {
        // Documented fidelity caveat: the renderer terminates content before
        // the closing fence, so "no newline" and "one newline" are the same
        // on the page.
        let rendered = vec![text("proj/a.txt", "no newline")];
        let parsed = parse_bundle(&bundle_of(&rendered, true)).unwrap();
        match &parsed.entries[0].kind {
            EntryKind::Text(c) => assert_eq!(c, "no newline\n"),
            other => panic!("expected text, got {other:?}"),
        }
    }

    #[test]
    fn content_looking_like_sections_stays_inside_fences() {
        let body = "### not a section\n## Manifest\n---\n";
        let rendered = vec![text("proj/tricky.md", body)];
        assert_roundtrip(&rendered, true);
        let parsed = parse_bundle(&bundle_of(&rendered, true)).unwrap();
        assert_eq!(parsed.entries.len(), 1);
    }

    #[test]
    fn computed_ranges_match_declared_annotations() {
        let rendered = vec![
            text("proj/a.txt", "one\n"),
            text("proj/b.txt", "two\nthree\n"),
        ];
        let bundle = bundle_of(&rendered, true);
        let parsed = parse_bundle(&bundle).unwrap();
        let lines: Vec<&str> = bundle.split('\n').collect();
        for e in &parsed.entries {
            let (s, e_) = e.computed_range.unwrap();
            assert_eq!(Some((s, e_)), e.declared_range);
            // The declared span really brackets the content.
            assert!(lines[s - 1].starts_with("one") || lines[s - 1].starts_with("two"));
        }
    }

    #[test]
    fn edited_bundle_warns_but_extracts_actual_content() {
        // Simulate an LLM-edited bundle: an extra line inserted into a file's
        // content invalidates every subsequent declared range.
        let rendered = vec![text("proj/a.txt", "hello\n")];
        let bundle = bundle_of(&rendered, true).replacen("hello\n", "hello\nworld\n", 1);
        let parsed = parse_bundle(&bundle).unwrap();
        let warnings = validate(&parsed);
        assert_eq!(warnings.len(), 1);
        assert!(warnings[0].contains("does not match the actual content span"));
        match &parsed.entries[0].kind {
            EntryKind::Text(c) => assert_eq!(c, "hello\nworld\n"),
            other => panic!("expected text, got {other:?}"),
        }
    }

    #[test]
    fn rejects_non_bundle_input() {
        assert!(matches!(
            parse_bundle("just some text\n"),
            Err(ParseError::NotMarkdownBundle)
        ));
        // A raw-format bundle has no Markdown scaffolding.
        let rendered = vec![text("proj/a.txt", "hello\n")];
        let stats = compute_stats(&rendered);
        let raw = render(
            &rendered,
            &stats,
            Path::new("proj"),
            Format::Raw,
            "----",
            false,
            false,
        );
        assert!(matches!(
            parse_bundle(&raw),
            Err(ParseError::NotMarkdownBundle)
        ));
    }

    #[test]
    fn rejects_truncated_section() {
        let bundle = "# Bundle: .\n1 files · 1 B · ~0 tokens (estimated)\n\n## Manifest\na.txt  (lines 8-8)\n\n---\n\n### a.txt  (lines 8-8)\n```\nnever closed\n";
        assert!(matches!(
            parse_bundle(bundle),
            Err(ParseError::TruncatedSection { .. })
        ));
    }

    #[test]
    fn split_range_annotation_parses_tail_only() {
        assert_eq!(
            split_range_annotation("src/main.rs  (lines 12-15)"),
            ("src/main.rs", Some((12, 15)))
        );
        // Not a well-formed range tail -> whole string is the path.
        assert_eq!(
            split_range_annotation("weird  (lines x-y)"),
            ("weird  (lines x-y)", None)
        );
        assert_eq!(split_range_annotation("plain"), ("plain", None));
    }
}
