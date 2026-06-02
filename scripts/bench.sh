#!/usr/bin/env bash
#
# bench.sh — a light, reproducible performance comparison between the current
# fbundle (v0.3.0+) and the legacy v0.2.1 release.
#
# It builds both binaries from source (the legacy one via a detached
# `git worktree` checkout of the tagged/known-good commit), generates a
# synthetic corpus, and times each binary over several runs with the shell's
# built-in time. No external benchmarking tool (e.g. hyperfine) is required;
# if `hyperfine` is present it is used automatically for nicer statistics.
#
# Usage:
#   scripts/bench.sh [--files N] [--runs R] [--legacy-ref GIT_REF]
#
# Defaults: --files 2000  --runs 5  --legacy-ref 700c4ab  (the v0.2.1 commit)
#
# Notes:
#   * The two versions are NOT byte-compatible (different formats/flags), so
#     this measures throughput on the same corpus, not identical output.
#   * Legacy v0.2.1 does not honor .gitignore and has no size cap, so for a
#     fair walk we point both at a clean corpus with explicit globs.

set -euo pipefail

FILES=2000
RUNS=5
LEGACY_REF="700c4ab" # "Update readme for v0.2.1"

while [[ $# -gt 0 ]]; do
  case "$1" in
    --files) FILES="$2"; shift 2 ;;
    --runs) RUNS="$2"; shift 2 ;;
    --legacy-ref) LEGACY_REF="$2"; shift 2 ;;
    -h|--help) sed -n '2,30p' "$0"; exit 0 ;;
    *) echo "unknown arg: $1" >&2; exit 2 ;;
  esac
done

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$REPO_ROOT"

WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"; git worktree prune >/dev/null 2>&1 || true' EXIT

LEGACY_WT="$WORK/legacy-src"
CORPUS="$WORK/corpus"
OUTDIR="$WORK/out"
mkdir -p "$CORPUS" "$OUTDIR"

echo "==> Building current fbundle (release)"
cargo build --release --quiet
CURRENT_BIN="$REPO_ROOT/target/release/fbundle"

echo "==> Checking out legacy ($LEGACY_REF) into a worktree"
git worktree add --quiet --detach "$LEGACY_WT" "$LEGACY_REF"
echo "==> Building legacy fbundle (release)"
( cd "$LEGACY_WT" && cargo build --release --quiet )
LEGACY_BIN="$LEGACY_WT/target/release/fbundle"

echo "==> Generating synthetic corpus: $FILES files"
# A mix of small source-like files across nested directories.
for i in $(seq 1 "$FILES"); do
  d="$CORPUS/pkg$((i % 50))/mod$((i % 10))"
  mkdir -p "$d"
  {
    echo "// file $i"
    for j in $(seq 1 40); do
      echo "pub fn f${i}_${j}(x: i32) -> i32 { x * ${j} + ${i} }"
    done
  } > "$d/file_$i.rs"
done
CORPUS_BYTES=$(du -sh "$CORPUS" | cut -f1)
echo "    corpus size: $CORPUS_BYTES"

# --- timing helpers ---------------------------------------------------------

# Average wall-clock seconds of $RUNS executions of "$@".
time_avg() {
  local total=0 start end
  for _ in $(seq 1 "$RUNS"); do
    start=$(python3 -c 'import time; print(time.time())')
    "$@" >/dev/null 2>&1
    end=$(python3 -c 'import time; print(time.time())')
    total=$(python3 -c "print($total + ($end - $start))")
  done
  python3 -c "print(f'{$total / $RUNS:.3f}')"
}

CURRENT_CMD=("$CURRENT_BIN" -s "$CORPUS" -g '**/*.rs' --no-ignore -o "$OUTDIR/current.md")
LEGACY_CMD=("$LEGACY_BIN" -s "$CORPUS" -f '----' -g '**/*.rs' -o "$OUTDIR/legacy.txt")

echo
echo "==> Benchmarking ($RUNS runs each)"

if command -v hyperfine >/dev/null 2>&1; then
  hyperfine --warmup 1 --runs "$RUNS" \
    -n "current" "${CURRENT_CMD[*]}" \
    -n "legacy"  "${LEGACY_CMD[*]}"
else
  echo "    (hyperfine not found; using shell timing)"
  cur=$(time_avg "${CURRENT_CMD[@]}")
  leg=$(time_avg "${LEGACY_CMD[@]}")

  echo
  printf '%-12s %-12s %s\n' "version" "avg (s)" "command"
  printf '%-12s %-12s %s\n' "-------" "-------" "-------"
  printf '%-12s %-12s %s\n' "current" "$cur" "fbundle -g '**/*.rs' --no-ignore"
  printf '%-12s %-12s %s\n' "legacy"  "$leg" "fbundle -f '----' -g '**/*.rs'"
  echo
  python3 -c "
cur, leg = $cur, $leg
if cur > 0:
    ratio = leg / cur
    faster = 'current' if cur < leg else 'legacy'
    print(f'{faster} is {max(ratio, 1/ratio):.2f}x faster on this corpus')
"
fi

echo
echo "Done. (corpus: $FILES files, $CORPUS_BYTES; runs: $RUNS)"
