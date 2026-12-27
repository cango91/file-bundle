# fbundle

[![Rust CI](https://github.com/cango91/file-bundle/actions/workflows/rust.yml/badge.svg)](https://github.com/cango91/file-bundle/actions/workflows/rust.yml)
[![codecov](https://codecov.io/gh/cango91/file-bundle/branch/main/graph/badge.svg)](https://codecov.io/gh/cango91/file-bundle)
[![License: MITNC-1.1](https://img.shields.io/badge/License-MITNC--1.1-red.svg)](https://github.com/the-shop/mitnc/blob/v1.1/LICENSE)
![Rust 2024](https://img.shields.io/badge/rust-2024_edition-orange.svg)

**fbundle** bundles a codebase into a single, deterministic, portable snapshot —
designed for pasting or piping into LLM / agentic workflows.

Point it at a project and it walks the tree (respecting `.gitignore` and skipping
hidden files by default), reads matching files, and concatenates them into one
output: a Markdown document with a manifest and fenced code blocks by default, or
a stream to stdout when piped. Output is **sorted by path and fully
deterministic**, so two bundles of the same tree are byte-identical and diffable.

> This is the v0.3 ground-up rewrite of the original `filebundle`. See
> [Migrating from v0.2.x](#migrating-from-v02x) if you used the old CLI.

## Features

- **Deterministic output** — paths are sorted; two runs of the same tree produce
  byte-identical bundles, ideal for diffing snapshots over time.
- **LLM-friendly Markdown format** (default) — a file manifest plus per-file
  fenced code blocks with language hints, a rough token estimate, and an
  absolute `(lines X-Y)` range per file so the bundle is easily
  searchable/extractable for LLMs.
- **Pipe-aware** — automatically streams to stdout when piped or redirected; the
  summary goes to stderr so it never pollutes the pipe.
- **Respects `.gitignore`/`.ignore` and skips hidden files by default** — you get
  source, not `.git/`, `target/`, `node_modules/`, or build artifacts. Override
  with `--no-ignore` / `--hidden`.
- **No self-reference** — the bundle can never include itself. The tree is walked
  before any output file exists, and a previous run's bundle in the tree is
  excluded by file identity (not by path spelling).
- **Safe file writes** — file output is written atomically (temp file + rename).
- **Robust file handling** — binary files are detected and skipped with a marker;
  a configurable `--max-file-size` cap skips (without reading) oversized files.
- **Glob include/exclude** — multiple `-g` patterns, with `!`-prefixed exclusions.
- **Unpacking** — `fbundle unpack` restores a Markdown bundle back into a
  directory tree: paths are validated (no absolute paths or `..` escapes),
  existing files are never overwritten without `--force`, writes are atomic,
  and `--dry-run` prints the full plan without touching disk. Ideal for
  applying LLM-edited bundles back to a real tree.
- **Legacy `raw` format** retained for scripting, with a customizable separator.

## Installation

Prebuilt binaries for Linux (x86_64), macOS (Apple Silicon), and Windows
(x86_64) are attached to every
[GitHub Release](https://github.com/cango91/file-bundle/releases) since v0.4.1.

To build from source, you need Rust and Cargo (the project uses the 2024
edition; Rust 1.85+). Get them from [rustup.rs](https://rustup.rs/).

```bash
git clone https://github.com/cango91/file-bundle.git
cd file-bundle
cargo build --release
```

The compiled binary is at `target/release/fbundle`.

## Usage

```
fbundle [PACK OPTIONS]                 (same as `fbundle pack`)
fbundle pack [PACK OPTIONS]
fbundle unpack <BUNDLE> [UNPACK OPTIONS]
```

With no arguments, `fbundle` snapshots the current directory (honoring
`.gitignore`) into `./file_bundle.md`. Since v0.4, `fbundle` has two
subcommands — `pack` (the default; a bare `fbundle [OPTIONS]` behaves exactly
like `fbundle pack [OPTIONS]`, so v0.3 command lines keep working) and
`unpack` (restore a Markdown bundle into a directory tree).

### Examples

```bash
# Snapshot a Rust project (target/, .git/, etc. ignored automatically)
fbundle -g '**/*.rs'

# Snapshot the whole tree, honoring .gitignore (same as `fbundle -g '**/*'`)
fbundle

# Pipe a snapshot straight into another tool (streams to stdout)
fbundle -g 'src/**/*.ts' | pbcopy

# Several languages, with an explicit extra exclusion
fbundle -g '**/*.{js,ts}' -g '!**/*.min.js'

# Write to a named file in the legacy separator format
fbundle -g '**/*.py' -o dump.txt --format raw -f '----'

# Include everything, even ignored and hidden files
fbundle -g '**/*' --no-ignore --hidden

# Preview restoring a bundle, writing nothing
fbundle unpack file_bundle.md --dry-run

# Restore a bundle into a directory tree
fbundle unpack file_bundle.md -d /tmp/restored

# Round-trip a tree through a pipe
fbundle -s proj | fbundle unpack - -d /tmp/copy
```

### Options (pack)

| Flag | Description |
| --- | --- |
| `-g, --src-globs <PATTERN>` | Glob(s) selecting files to include; prefix `!` to exclude. Repeatable. Empty = everything. |
| `-s, --src-dir <DIR>` | Directory to search (default: `.`). |
| `-o, --out <PATH>` | Write to this exact path; forces file output even when piped. |
| `--stdout` | Stream to stdout (automatic when piped). Conflicts with `-o`. |
| `-n, --name <NAME>` | Base name for the output file (default: `file_bundle`). Used only when `-o` is absent. |
| `-e, --ext <EXT>` | Output file extension (default: from format — `md` or `txt`). Used only when `-o` is absent. |
| `--out-dir <DIR>` | Directory for the output file (default: `.`). |
| `--format <FMT>` | `md` (default) or `raw`. |
| `-f, --sep <SEP>` | Separator between files in `raw` format (default: `----`). `\n` is interpreted as a newline. Ignored for `md`. |
| `--no-ignore` | Include files normally hidden by `.gitignore`/`.ignore`. |
| `--hidden` | Include dotfiles and other hidden files. |
| `--max-file-size <SIZE>` | Skip files larger than this (e.g. `512K`, `2M`; default `1M`). |
| `--no-markers` | Suppress binary/oversize markers in the output body. |
| `--no-line-numbers` | Suppress the `(lines X-Y)` range indicator the `md` format adds to the manifest and each section header by default. The range gives the absolute, 1-based line span of a file's contents in the bundle, making the single file easily searchable/extractable for LLMs. Ignored for `raw`. |
| `-v, --verbose` | Print each file as it is processed (to stderr). |

### Output destination rules

1. `--stdout` given → stream to stdout.
2. `-o PATH` given → write to `PATH`.
3. Neither, and stdout is a terminal → write `<out-dir>/<name>.<ext>`.
4. Neither, and stdout is piped/redirected → stream to stdout.

## Unpacking a bundle

`fbundle unpack` is the inverse of packing: it parses a **Markdown** bundle
(the default format) and restores every text file in it, recreating the
directory structure under `--out-dir`. This is what makes a bundle a two-way
artifact: edit it (by hand, or have an LLM edit it), dry-run to validate, then
apply it back to a real tree.

```
fbundle unpack <BUNDLE> [OPTIONS]
```

`<BUNDLE>` is a bundle file, or `-` to read from stdin (e.g.
`fbundle -s proj | fbundle unpack - -d out`).

### Options (unpack)

| Flag | Description |
| --- | --- |
| `-d, --out-dir <DIR>` | Directory to restore files into (default: `.`). |
| `--dry-run` | Parse, validate, and print the write plan without writing anything. |
| `--force` | Overwrite files that already exist. Without it, unpack aborts before writing anything if any target exists. |
| `-v, --verbose` | Print each file as it is written (to stderr). |

### Safety and validation

- **Path validation** — every path in the bundle must be relative and stay
  inside `--out-dir`; absolute paths, `..`/`\`/`:` components, and duplicates
  are rejected before anything is written. Treat bundles as untrusted input.
- **No silent overwrites** — existing files abort the run unless `--force` is
  given; each file is still written atomically (temp file + rename).
- **Cross-checks** — the manifest and the `(lines X-Y)` annotations are
  re-verified against the actual content. Mismatches (e.g. an LLM-edited
  bundle whose line ranges no longer add up) produce **warnings**, not
  errors: extraction always follows the fenced content, which is the source
  of truth.
- **Dry run** — `--dry-run` runs the full parse/validate/plan pipeline and
  prints every file that would be created or overwritten, plus entries that
  cannot be restored. It exits non-zero on malformed or unsafe bundles.

### Round-trip fidelity

- Only the Markdown format can be unpacked; `raw` bundles are refused with a
  clear message.
- Entries omitted at pack time (binary, oversize, unreadable) are not
  restorable and are reported as such.
- A source file *without* a trailing newline round-trips *with* one — on the
  page, "no trailing newline" is indistinguishable from one trailing newline
  before the closing fence.

### Exit codes

| Code | Meaning |
| --- | --- |
| 0 | Success. |
| 1 | Nothing to do: pack matched no files, or the bundle has no restorable entries. |
| 3 | I/O failure: walk/read/write errors, or unpack refused to overwrite existing files without `--force`. |
| 4 | Unpack validation failure: malformed bundle (not Markdown format, truncated fence), unsafe paths, or duplicate paths. |

## How it works

1. **Walk** — `src_dir` is traversed with the [`ignore`](https://crates.io/crates/ignore)
   crate, honoring ignore rules and hidden-file policy, applying your `-g`
   overrides. Candidate paths are collected and sorted *before* any output file
   exists. A prior bundle in the tree is dropped by `same-file` identity.
2. **Read & classify** — files are read in parallel with
   [`rayon`](https://crates.io/crates/rayon), each classified as text, binary,
   oversize, or unreadable (oversize files are stat'd, never fully read), then
   re-sorted by path for determinism.
3. **Render** — the body is built in `md` or `raw` form, with a manifest and
   summary stats (file count, total size, estimated tokens). In `md` mode a
   two-pass scheme annotates the manifest and each section header with the
   absolute, 1-based `(lines X-Y)` range of that file's contents in the bundle,
   so the single file is easily searchable/extractable for LLMs (suppress with
   `--no-line-numbers`). Because the annotation is always inline, it never adds
   a line, so the ranges stay exact and the output stays deterministic.
4. **Emit** — written atomically to a file, or streamed to stdout; the summary
   goes to stdout in file mode and stderr in stream mode.

> The token count is a rough estimate (~chars/4), not an exact tokenization for
> any specific model.

**Unpacking** reverses the Markdown pipeline: parse the head and manifest,
scan the body for `### {path}` sections, and extract each fenced block
byte-exactly (the dynamic fence length from v0.3.1 makes the closing fence
unambiguous). A pure planning phase validates paths, duplicates, and overwrite
conflicts — this is also what `--dry-run` runs — before any file is written.

## Migrating from v0.2.x

v0.3.0 is a rewrite and **not a drop-in CLI replacement**. Notable changes:

- **Default format is now Markdown** (`md`). Use `--format raw` for the old
  `<sep> <path>` concatenation.
- **`-f`/separator is now optional** (defaults to `----`) and only applies to
  `raw`. The legacy `\n` → newline unescaping is preserved.
- **Renamed flags:** `--bundle-name` → `--name`, `--dst-ext` → `--ext`,
  `--out-dir` is unchanged but `-o` is now `--out` (an explicit output *path*),
  and `--src-globs` stays `-g`.
- **Ignore rules and hidden files are now respected by default.** The old tool
  bundled everything; use `--no-ignore --hidden` to restore that behavior.
- **Self-reference is fixed**, binary/oversize files are now skipped with
  markers, and piping is a first-class mode.

## Testing

The suite has **93 tests**: 69 unit tests (in-module) and 24 end-to-end CLI tests
that drive the compiled binary over temp-dir fixtures.

```bash
cargo test
```

Coverage is measured in CI with
[`cargo-llvm-cov`](https://github.com/taiki-e/cargo-llvm-cov) and uploaded to
Codecov (see the badge above). To run it locally:

```bash
cargo install cargo-llvm-cov
cargo llvm-cov --open   # HTML report
```

What's covered:

- **Unit:** separator/`\n` handling, path-relativization, byte-size parsing, the
  CLI definition and conflicts (including the subcommand structure), file
  classification (text/binary/oversize/unreadable), walk behavior (globs, ignore
  rules, hidden files, prior-bundle exclusion, deterministic ordering),
  Markdown/raw rendering and markers, stats/token estimation, target resolution,
  atomic writes, bundle parsing (render→parse round-trips, nested fences, edited
  bundles, truncation), and unpack planning (path safety, duplicates, overwrite
  policy).
- **Integration:** default Markdown output, `.gitignore`/hidden behavior,
  determinism (byte-identical reruns), self-reference safety, stdout streaming
  (summary kept off the pipe), the `raw` format and separator unescaping, exit
  codes (no-match → exit 1), binary/oversize handling, pack/unpack round-trips,
  dry-run purity, overwrite refusal and `--force`, unsafe-path rejection,
  stdin unpacking, and `fbundle` ≡ `fbundle pack` equivalence.

## Performance

The legacy v0.2.1 walked and wrote files simultaneously in parallel; v0.3.0
deliberately trades a little raw throughput for **determinism and safety**
(sorting, a stat-then-read pass, classification, and atomic writes). A rough,
reproducible comparison ships in [`scripts/bench.sh`](scripts/bench.sh):

```bash
scripts/bench.sh --files 1500 --runs 5
```

On a synthetic corpus of ~1,500 small Rust files (~6 MB), a representative run:

| Version | Avg wall time |
| --- | --- |
| legacy v0.2.1 (`raw`, unsorted) | ~0.09 s |
| current v0.3.0 (`md`, sorted, classified) | ~0.13 s |

So v0.3.0 is roughly 1.5× slower on this workload — the cost of deterministic,
diffable, self-reference-free snapshots. For interactive snapshotting of real
codebases this difference is negligible. (The script builds the legacy binary
from a `git worktree` checkout and uses `hyperfine` automatically if installed,
otherwise a simple timing loop. Numbers vary by machine.)

## Contributing

Contributions are welcome! Please open an issue or a pull request. CI runs
`cargo fmt --check`, `cargo clippy -- -D warnings`, and the full test suite; the
release build is blocked unless all of those pass.

## Changelog

### v0.4.1

- **Automated releases.** New GitHub Actions pipeline
  ([`.github/workflows/release.yml`](.github/workflows/release.yml)): pushing a
  `v*` tag runs the full quality gate (`cargo fmt --check`,
  `cargo clippy -- -D warnings`, `cargo test`) and, only if it passes, builds
  release binaries for Linux (x86_64), macOS (Apple Silicon), and Windows
  (x86_64) and publishes them as assets on a GitHub Release for that tag.
  No code changes.

### v0.4.0

- **Added `fbundle unpack`, the inverse of packing.** Unpack parses a
  Markdown bundle and restores its files into a directory tree, recreating
  the structure under `-d/--out-dir`. The CLI is now organized into
  subcommands — `pack` and `unpack` — with `pack` as the default: a bare
  `fbundle [OPTIONS]` behaves exactly like `fbundle pack [OPTIONS]`, so v0.3
  command lines keep working unchanged. Unpack highlights:
  - **Safe by default** — bundle paths are validated (no absolute paths, no
    `..` escapes, no duplicates), existing files abort the run unless
    `--force` is given, and every file is written atomically.
  - **`--dry-run`** — runs the full parse/validate/plan pipeline and prints
    every file that would be created or overwritten, without touching disk.
    Designed for checking hand- or LLM-edited bundles before applying them.
  - **Cross-checking** — the manifest and `(lines X-Y)` annotations are
    re-verified against actual content; mismatches warn but never block,
    since the fenced content is the source of truth.
  - **Stdin input** — `fbundle unpack -` reads from stdin, closing the loop
    with pack's streaming: `fbundle -s proj | fbundle unpack - -d copy`.
  - Omitted entries (binary/oversize) are reported as not restorable; the
    `raw` format is refused with a clear message. Round-trip caveat: a file
    without a trailing newline round-trips with one (documented in
    [Unpacking a bundle](#unpacking-a-bundle)).
  - New exit code **4** for unpack validation failures (malformed bundle,
    unsafe paths, duplicates); see [Exit codes](#exit-codes).

### v0.3.2

- **Added per-file line-range indicators (on by default for `md`).** Since the
  renderer already works in passes, it now annotates the manifest and each
  section header with the absolute, 1-based `(lines X-Y)` span of that file's
  contents inside the bundle — e.g. `### src/main.rs  (lines 12-15)`. This makes
  the single bundled file easily searchable and extractable for LLM/agentic
  workflows. The range is computed via a two-pass scheme (build the body
  range-free, count the head's line count, then inject absolute ranges) and is
  exact because the annotation is always inline and never adds a line. Suppress
  with `--no-line-numbers`. The `raw` format is unaffected.

### v0.3.1

- **Fixed nested code-fence corruption (the big one).** The Markdown renderer
  used to wrap every file in a fixed triple-backtick fence, so any bundled file
  containing its own fenced block (Markdown, READMEs, docs — or fbundle's own
  output) closed the outer fence early and broke the rest of the document. The
  renderer now computes a **dynamic fence length** per file: it scans for the
  longest run of leading backticks and opens/closes with at least one more
  (always ≥3), per CommonMark. Bundles of source trees full of Markdown now
  render and parse correctly.
- **Clarified `--max-file-size` units.** Suffixes are decimal (`K`=1000,
  `M`=1000000); use `Ki`/`Mi` for binary units (e.g. `1Mi` = 1048576 bytes).
  The help text now spells this out so `--max-file-size 1M` is unambiguous.
- **Minor internals:** `language_for` now matches extensions case-insensitively
  without allocating a lowercased copy per file, and the `total_bytes` stat is
  documented as "bytes of included decoded text," not on-disk size.

### v0.3.0

- Ground-up rewrite of the original `filebundle`. See
  [Migrating from v0.2.x](#migrating-from-v02x).

## License

This project is licensed under the [MIT + No Capture License (MITNC-1.1)](https://github.com/the-shop/mitnc) — see the [LICENSE](LICENSE) file
for details.

