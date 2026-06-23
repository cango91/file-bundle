use std::path::PathBuf;

use bytesize::ByteSize;
use clap::{Parser, ValueEnum};

const LONG_ABOUT: &str = "
fbundle — Bundle a codebase into one deterministic, portable snapshot.

Recursively collects files matching your glob patterns and concatenates them
into a single output: a file by default, or a stream to stdout when piped.
Output is sorted by path and fully deterministic, so two bundles of the same
tree are byte-identical and diffable.

By default, fbundle respects .gitignore and .ignore rules and skips hidden
files — so pointing it at a project gives you the source, not .git, build
artifacts, or dependencies. Use --no-ignore and --hidden to override.

USAGE:
    fbundle [OPTIONS] ...

EXAMPLES:
    Snapshot a Rust project (ignores target/, .git/, etc. automatically):
        fbundle -g '**/*.rs'

    Snapshot the whole tree, honoring .gitignore:
        fbundle
    (same as)
        fbundle -g '**/*'

    Pipe a snapshot straight into another tool:
        fbundle -g 'src/**/*.ts' | pbcopy

    Several languages, with an explicit extra exclusion:
        fbundle -g '**/*.{js,ts}' -g '!**/*.min.js'

    Write to a named file in the legacy separator format:
        fbundle -g '**/*.py' -o dump.txt --format raw -f '----'

    Include everything, even ignored and hidden files:
        fbundle -g '**/*' --no-ignore --hidden

NOTES:
    The token count in the summary is a rough estimate (~chars/4), not an
    exact tokenization for any specific model.
";

const HELP_G: &str = "Glob pattern(s) selecting files to include. Prefix with '!' to exclude.
May be given multiple times. Patterns are matched relative to --src-dir.";

const HELP_S: &str = "Directory to search. Defaults to the current directory.";

const HELP_O: &str = "Write the bundle to this exact path. Overrides the default name/dir and
forces file output even when stdout is piped.";

const HELP_STDOUT: &str = "Stream the bundle to stdout instead of writing a file. This is the
default automatically when stdout is piped or redirected.";

const HELP_N: &str = "Base name for the output file (default: \"file_bundle\").
(used only when -o is absent)";

const HELP_E: &str = "Extension for the output file. Defaults to the format (.md or .txt)
(used only when -o is absent)";

const HELP_OUTDIR: &str = "Directory for the output file (default: current directory).";

const HELP_FORMAT: &str = "Output format. 'md' (default) emits fenced code blocks with a file
manifest, ideal for reading or pasting into an LLM. 'raw' emits the
legacy \"<sep> <path>\\n<contents>\" form for scripting.";

const HELP_F: &str = "Separator between files in 'raw' format. Ignored when --format md.";

const HELP_NO_IGNORE: &str = "Include files normally hidden by .gitignore and .ignore rules.";

const HELP_HIDDEN: &str = "Include dotfiles and other hidden files.";

const HELP_MAX_FILE_SIZE: &str = "Skip any file larger than this and leave a marker in its place.
Accepts suffixes like \"512K\", \"2M\" (default: \"1M\"). Suffixes are decimal
(K=1000, M=1000000); use Ki/Mi for binary units (e.g. \"1Mi\" = 1048576 bytes).";

const HELP_NO_MARKERS: &str = "Suppress markers (binary or size exceeded) in the output.";

const HELP_NO_LINE_NUMBERS: &str = "Suppress the \"(lines X-Y)\" range indicator that the Markdown\nformat adds to the manifest and each section header by default. The range gives\nthe absolute, 1-based line span of the file's contents in the bundle, making the\nsingle file easily searchable/extractable for LLMs. Ignored for the raw format.";

const HELP_V: &str = "Print each file as it is processed (to stderr).";

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum Format {
    #[value(name = "raw")]
    Raw,
    #[value(name = "md")]
    Markdown,
}

impl Format {
    /// Default file extension associated with this output format.
    pub fn default_ext(&self) -> &'static str {
        match self {
            Format::Markdown => "md",
            Format::Raw => "txt",
        }
    }
}

/// Parse a human-readable byte size (e.g. "512K", "2M") for clap.
fn parse_bytesize(s: &str) -> Result<ByteSize, String> {
    s.parse::<ByteSize>()
}

#[derive(Debug, Parser)]
#[command(
    author = "Can Göloğlu",
    version,
    about = "Bundle a codebase into one deterministic, portable snapshot.",
    long_about = LONG_ABOUT
)]
pub struct Cli {
    #[arg(short = 'g', long, help = HELP_G)]
    pub src_globs: Vec<String>,

    #[arg(short = 's', long, default_value = ".", help = HELP_S)]
    pub src_dir: PathBuf,

    #[arg(short = 'o', long = "out", help = HELP_O)]
    pub output: Option<PathBuf>,

    #[arg(long, conflicts_with = "output", help = HELP_STDOUT)]
    pub stdout: bool,

    #[arg(short = 'n', long, default_value = "file_bundle", help = HELP_N)]
    pub name: String,

    #[arg(short = 'e', long, help = HELP_E)]
    pub ext: Option<String>,

    #[arg(long, default_value = ".", help = HELP_OUTDIR)]
    pub out_dir: PathBuf,

    #[arg(long, default_value = "md", help = HELP_FORMAT)]
    pub format: Format,

    #[arg(short = 'f', long, help = HELP_F)]
    pub sep: Option<String>,

    #[arg(long, default_value_t = false, help = HELP_NO_IGNORE)]
    pub no_ignore: bool,

    #[arg(long, default_value_t = false, help = HELP_HIDDEN)]
    pub hidden: bool,

    #[arg(long, default_value = "1M", value_parser = parse_bytesize, help = HELP_MAX_FILE_SIZE)]
    pub max_file_size: ByteSize,

    #[arg(long, default_value_t = false, help = HELP_NO_MARKERS)]
    pub no_markers: bool,

    #[arg(long, default_value_t = false, help = HELP_NO_LINE_NUMBERS)]
    pub no_line_numbers: bool,

    #[arg(short = 'v', long, default_value_t = false, help = HELP_V)]
    pub verbose: bool,
}

impl Cli {
    pub fn parse_args() -> Self {
        <Cli as Parser>::parse()
    }

    /// The output file extension to use when -o is absent.
    pub fn resolved_ext(&self) -> String {
        self.ext
            .clone()
            .unwrap_or_else(|| self.format.default_ext().to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::CommandFactory;

    #[test]
    fn format_default_extensions() {
        assert_eq!(Format::Markdown.default_ext(), "md");
        assert_eq!(Format::Raw.default_ext(), "txt");
    }

    #[test]
    fn parse_bytesize_accepts_suffixes() {
        assert_eq!(parse_bytesize("1M").unwrap().as_u64(), 1_000_000);
        assert_eq!(parse_bytesize("512K").unwrap().as_u64(), 512_000);
        assert!(parse_bytesize("not-a-size").is_err());
    }

    #[test]
    fn resolved_ext_uses_explicit_then_format_default() {
        let mut cli = Cli::parse_from(["fbundle"]);
        // Default format is md.
        assert_eq!(cli.resolved_ext(), "md");

        cli.format = Format::Raw;
        assert_eq!(cli.resolved_ext(), "txt");

        cli.ext = Some("dump".to_string());
        assert_eq!(cli.resolved_ext(), "dump");
    }

    #[test]
    fn parses_multiple_globs_and_flags() {
        let cli = Cli::parse_from([
            "fbundle",
            "-g",
            "**/*.rs",
            "-g",
            "!**/target/**",
            "--no-ignore",
            "--hidden",
        ]);
        assert_eq!(cli.src_globs, vec!["**/*.rs", "!**/target/**"]);
        assert!(cli.no_ignore);
        assert!(cli.hidden);
    }

    #[test]
    fn stdout_and_output_conflict() {
        let res = Cli::try_parse_from(["fbundle", "--stdout", "-o", "out.md"]);
        assert!(res.is_err(), "--stdout and -o must conflict");
    }

    #[test]
    fn cli_definition_is_valid() {
        // Catches clap configuration errors (duplicate args, bad defaults, etc.).
        Cli::command().debug_assert();
    }
}
