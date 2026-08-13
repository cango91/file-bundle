use std::io::Read;
use std::path::Path;
use std::process::ExitCode;

use bytesize::ByteSize;

mod cli;
mod output;
mod parse;
mod read;
mod render;
mod unpack;
mod walk;

use cli::{Cli, Commands, PackArgs, UnpackArgs};
use output::Target;
use read::Content;

/// Default separator for the legacy `raw` format when `-f` is not given.
const DEFAULT_RAW_SEP: &str = "----";

/// Exit code when the bundle is malformed, unsafe, or fails validation.
/// (0 = success, 1 = nothing to do, 3 = I/O error — see `run`.)
const EXIT_INVALID_BUNDLE: u8 = 4;

fn main() -> ExitCode {
    let Cli { command, pack } = Cli::parse_args();
    match command {
        // Bare `fbundle [OPTIONS]` packs, exactly like `fbundle pack`.
        None => run_pack(pack),
        Some(Commands::Pack(p)) => run_pack(p),
        Some(Commands::Unpack(u)) => run_unpack(u),
    }
}

fn run_pack(args: PackArgs) -> ExitCode {
    // 1. Resolve where output goes (explicit flag always wins over tty sniff).
    let ext = args.resolved_ext();
    let target = output::resolve_target(
        args.stdout,
        args.output.as_deref(),
        &args.out_dir,
        &args.name,
        &ext,
    );

    // 2. Resolve walk policy (ignore ON by default).
    let respect_ignore = !args.no_ignore;
    let show_hidden = args.hidden;

    // The pre-existing destination (last run's bundle) is excluded from the walk.
    let dest_path = match &target {
        Target::File(p) => Some(p.clone()),
        Target::Stream => None,
    };

    // 3. Walk + collect candidate paths BEFORE any output file is created, so a
    //    fresh temp file can never appear in the candidate set.
    let candidates = match walk::collect_candidates(
        &args.src_dir,
        &args.src_globs,
        respect_ignore,
        show_hidden,
        dest_path.as_deref(),
    ) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("error:   could not walk {}: {}", args.src_dir.display(), e);
            return ExitCode::from(3);
        }
    };

    if candidates.is_empty() {
        eprintln!("warning: no files matched the given patterns; nothing written");
        return ExitCode::from(1);
    }

    // 4. Read in parallel, classify each file, keep results keyed by path.
    let rendered = read::read_all(candidates, args.max_file_size.as_u64());

    // verbose progress + per-file warnings -> stderr (both modes).
    if args.verbose {
        for r in &rendered {
            let rel = rel_for_msg(&r.path, &args.src_dir);
            match &r.content {
                Content::Text(s) => {
                    eprintln!("  {rel}  ({})", ByteSize::b(s.len() as u64));
                }
                Content::Binary(_) => eprintln!("  skip {rel}  (binary)"),
                Content::Oversize(_) => eprintln!("  skip {rel}  (over size cap)"),
                Content::Unreadable(err) => eprintln!("  skip {rel}  ({err})"),
            }
        }
    }
    emit_warnings(&rendered, &args.src_dir, args.max_file_size);

    // 5. Compute summary stats.
    let stats = render::compute_stats(&rendered);

    // 6. Render the body.
    let sep = resolve_separator(args.sep.as_deref());
    let body = render::render(
        &rendered,
        &stats,
        &args.src_dir,
        args.format,
        &sep,
        args.no_markers,
        !args.no_line_numbers,
    );

    // 7. Emit (atomic for files, direct for streams).
    match &target {
        Target::File(path) => {
            if let Err(e) = output::write_atomic(path, &body) {
                eprintln!(
                    "error:   could not write output to {}: {}",
                    path.display(),
                    e
                );
                return ExitCode::from(3);
            }
            // Summary -> stdout in file mode.
            println!(
                "bundled {} files into {} · {} · ~{} tokens (estimated)",
                stats.files,
                path.display(),
                stats.human_size(),
                stats.est_tokens
            );
            if stats.omitted > 0 {
                println!("{} files omitted (binary or over size cap)", stats.omitted);
            }
        }
        Target::Stream => {
            if let Err(e) = output::write_stream(&body) {
                eprintln!("error:   could not write output to <stdout>: {e}");
                return ExitCode::from(3);
            }
            // Summary -> stderr in stream mode (never pollute the pipe).
            eprintln!(
                "bundled {} files · {} · ~{} tokens (estimated)",
                stats.files,
                stats.human_size(),
                stats.est_tokens
            );
            if stats.omitted > 0 {
                eprintln!("{} files omitted (binary or over size cap)", stats.omitted);
            }
        }
    }

    ExitCode::SUCCESS
}

fn run_unpack(args: UnpackArgs) -> ExitCode {
    // 1. Read the bundle text: a file, or stdin for '-'.
    let input = if args.bundle.as_os_str() == "-" {
        let mut buf = String::new();
        if let Err(e) = std::io::stdin().read_to_string(&mut buf) {
            eprintln!("error:   could not read bundle from <stdin>: {e}");
            return ExitCode::from(3);
        }
        buf
    } else {
        match std::fs::read_to_string(&args.bundle) {
            Ok(s) => s,
            Err(e) => {
                eprintln!(
                    "error:   could not read bundle {}: {e}",
                    args.bundle.display()
                );
                return ExitCode::from(3);
            }
        }
    };

    // 2. Parse the Markdown structure (the body is the source of truth).
    let parsed = match parse::parse_bundle(&input) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("error:   {e}");
            return ExitCode::from(EXIT_INVALID_BUNDLE);
        }
    };

    // 3. Cross-check the manifest and declared line ranges. Warnings only —
    //    a hand- or LLM-edited bundle is a legitimate input.
    if args.verbose {
        eprintln!("  bundle root: {}", parsed.root);
    }
    for w in parse::validate(&parsed) {
        eprintln!("warning: {w}");
    }

    // 4. Plan: path safety, duplicates, overwrite policy. In dry-run mode we
    //    plan as if forced so existing files are *reported*, not fatal.
    let (plans, omitted) = match unpack::plan(&parsed, &args.out_dir, args.force || args.dry_run) {
        Ok(v) => v,
        Err(e) => {
            let code = match &e {
                unpack::UnpackError::NothingToExtract { .. } => 1,
                unpack::UnpackError::ExistingFiles(_) => 3,
                _ => EXIT_INVALID_BUNDLE,
            };
            eprintln!("error:   {e}");
            return ExitCode::from(code);
        }
    };

    // 5a. Dry run: print the plan, write nothing.
    if args.dry_run {
        println!(
            "unpack plan for {} (dry run; nothing written):",
            args.bundle.display()
        );
        for p in &plans {
            let action = if p.overwrite {
                "overwrite"
            } else {
                "create   "
            };
            println!("  {action}  {}  ({})", p.rel, ByteSize::b(p.bytes()));
        }
        println!(
            "{} files would be restored into {}",
            plans.len(),
            args.out_dir.display()
        );
        let conflicts = plans.iter().filter(|p| p.overwrite).count();
        if conflicts > 0 && !args.force {
            println!(
                "{conflicts} of them already exist and would be overwritten (requires --force)"
            );
        }
        if !omitted.is_empty() {
            println!(
                "{} entries omitted in the bundle are not restorable:",
                omitted.len()
            );
            for o in &omitted {
                println!("  {o}");
            }
        }
        return ExitCode::SUCCESS;
    }

    // 5b. Write the tree.
    if args.verbose {
        for p in &plans {
            eprintln!("  {}  ({})", p.rel, ByteSize::b(p.bytes()));
        }
    }
    if let Err(e) = unpack::execute(&plans) {
        eprintln!(
            "error:   could not write into {}: {e}",
            args.out_dir.display()
        );
        return ExitCode::from(3);
    }
    println!(
        "unpacked {} files into {}",
        plans.len(),
        args.out_dir.display()
    );
    if !omitted.is_empty() {
        println!(
            "{} entries omitted in the bundle are not restorable",
            omitted.len()
        );
    }
    ExitCode::SUCCESS
}

/// Per-file warnings to stderr (independent of --verbose).
fn emit_warnings(rendered: &[read::Rendered], src_dir: &Path, cap: ByteSize) {
    for r in rendered {
        let rel = rel_for_msg(&r.path, src_dir);
        match &r.content {
            Content::Binary(size) => {
                eprintln!(
                    "warning: {rel}: binary file, skipped ({})",
                    ByteSize::b(*size)
                );
            }
            Content::Oversize(size) => {
                eprintln!(
                    "warning: {rel}: exceeds --max-file-size ({} > {}), skipped",
                    ByteSize::b(*size),
                    cap
                );
            }
            Content::Unreadable(err) => {
                eprintln!("warning: {rel}: could not read ({err}); skipped");
            }
            Content::Text(_) => {}
        }
    }
}

/// Relative path for messages, with forward slashes.
fn rel_for_msg(path: &Path, root: &Path) -> String {
    let rel = path.strip_prefix(root).unwrap_or(path);
    let s = rel.to_string_lossy().replace('\\', "/");
    if s.is_empty() {
        path.to_string_lossy().replace('\\', "/")
    } else {
        s
    }
}

/// Resolve the raw-format separator from the optional `-f` value.
///
/// When absent, falls back to [`DEFAULT_RAW_SEP`]. When present, an escaped
/// `\n` is interpreted as a real newline, restoring the legacy v0.2.1 behavior
/// (e.g. `-f '\n----'`). Only the `raw` format consumes this; `md` ignores it.
fn resolve_separator(sep: Option<&str>) -> String {
    match sep {
        Some(s) => s.replace("\\n", "\n"),
        None => DEFAULT_RAW_SEP.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn separator_defaults_when_absent() {
        assert_eq!(resolve_separator(None), DEFAULT_RAW_SEP);
    }

    #[test]
    fn separator_passes_plain_string_through() {
        assert_eq!(resolve_separator(Some("====")), "====");
    }

    #[test]
    fn separator_unescapes_newline_legacy_behavior() {
        // Legacy v0.2.1 turned a literal backslash-n into a real newline.
        assert_eq!(resolve_separator(Some("\\n----")), "\n----");
        assert_eq!(resolve_separator(Some("--\\n--")), "--\n--");
    }

    #[test]
    fn separator_unescapes_multiple_newlines() {
        assert_eq!(resolve_separator(Some("\\n\\n")), "\n\n");
    }

    #[test]
    fn rel_for_msg_strips_root_and_uses_forward_slashes() {
        let root = Path::new("/tmp/project");
        let path = Path::new("/tmp/project/src/main.rs");
        assert_eq!(rel_for_msg(path, root), "src/main.rs");
    }

    #[test]
    fn rel_for_msg_falls_back_to_full_path_when_not_under_root() {
        let root = Path::new("/tmp/project");
        let path = Path::new("/other/file.rs");
        assert_eq!(rel_for_msg(path, root), "/other/file.rs");
    }
}
