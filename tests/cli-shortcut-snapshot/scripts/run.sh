#!/usr/bin/env bash
# VHS-based CLI shortcut snapshot suite.
#
# Modes:
#   run.sh [tape]          Record .webm for human review (default)
#   run.sh --check [tape]  Run tape, assert structural markers from .assertions file
#                          and compare the normalized last frame with the .golden file
#   run.sh --update-golden [tape]
#                          Same as --check, but write the .golden file instead of comparing
#   run.sh --check --video <path> [--frame <path>] [tape]
#                          Same, and keep the recording (format by extension) and the last text frame
#
# See ../design.md for the full rationale.
set -euo pipefail
unset "${!HERDR_@}"

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
SUITE_DIR="$(cd "$SCRIPT_DIR/.." && pwd)"
REPO_ROOT="$(cd "$SUITE_DIR/../.." && pwd)"

MODE="record"
UPDATE_GOLDEN=no
VIDEO_OUT=""
FRAME_OUT=""
while [ $# -gt 0 ]; do
  case "$1" in
  --check)
    MODE="check"
    shift
    ;;
  --update-golden)
    MODE="check"
    UPDATE_GOLDEN=yes
    shift
    ;;
  --video | --frame)
    [ $# -ge 2 ] || {
      echo "$1 requires a path" >&2
      exit 1
    }
    out="$(cd "$(dirname "$2")" && pwd)/$(basename "$2")"
    if [ "$1" = "--video" ]; then VIDEO_OUT="$out"; else FRAME_OUT="$out"; fi
    shift 2
    ;;
  *) break ;;
  esac
done
if [ -n "$VIDEO_OUT$FRAME_OUT" ] && [ "$MODE" != "check" ]; then
  echo "--video and --frame require --check" >&2
  exit 1
fi

TAPE="${1:-$SUITE_DIR/tapes/herdr-reviewr-toggle.tape}"
if [ ! -f "$TAPE" ]; then
  echo "Tape not found: $TAPE" >&2
  echo "Usage: $0 [--check [--video <path>] [--frame <path>]] [path/to/*.tape]" >&2
  exit 1
fi
TAPE_NAME="$(basename "$TAPE" .tape)"
TAPE_DIR="$(cd "$(dirname "$TAPE")" && pwd)"
ASSERTIONS_FILE="$TAPE_DIR/${TAPE_NAME}.assertions"
GOLDEN_FILE="$TAPE_DIR/${TAPE_NAME}.golden"

BRANCH="$(git -C "$REPO_ROOT" rev-parse --abbrev-ref HEAD)"
BRANCH_SLUG="$(tr '/' '-' <<<"$BRANCH")"
if [ "$MODE" = "check" ] && [ "$(basename "$REPO_ROOT")" != "$BRANCH" ]; then
  echo "--check compares goldens with herdr's workspace label, the checkout's directory name," >&2
  echo "so the checkout must be named after its branch (herdr worktree layout, as CI checks out):" >&2
  echo "  directory $(basename "$REPO_ROOT"), branch $BRANCH" >&2
  exit 1
fi
SERVICE_NAME="cli-shortcut-snapshot/${TAPE_NAME}"
REPORTS_BASE_DIR="/var/lib/static-reports"
REPORTS_DIR="$REPORTS_BASE_DIR/${BRANCH_SLUG}/${SERVICE_NAME}"
REPORTS_RETENTION_DAYS=14

WORK_DIR="$(mktemp -d)"
OUT_WEBM="$WORK_DIR/${TAPE_NAME}.webm"
OUT_TXT="$WORK_DIR/${TAPE_NAME}.txt"
VHS_TMPDIR_FILE="$WORK_DIR/vhs-tmpdir"
export SESSION_NAME="cli-shortcut-snapshot-$$"

stop_leftover_servers() {
  local pid
  for pid in $(ps axeww -o pid=,command= | awk -v marker="SESSION_NAME=$SESSION_NAME" \
    '$2 ~ /(^|\/)herdr$/ && $3 == "server" { for (i = 4; i <= NF; i++) if ($i == marker) { print $1; break } }'); do
    kill "$pid" 2>/dev/null || true
    for _ in $(seq 1 50); do
      kill -0 "$pid" 2>/dev/null || continue 2
      sleep 0.1
    done
    echo "[cli-shortcut-snapshot] herdr server $pid ignored SIGTERM; killing it" >&2
    kill -KILL "$pid" 2>/dev/null || true
  done
}

stop_leftover_chrome() {
  local vhs_tmpdir pid
  vhs_tmpdir="$(cat "$VHS_TMPDIR_FILE" 2>/dev/null)" && [ -n "$vhs_tmpdir" ] || return 0
  for pid in $(ps axww -o pid=,command= | awk -v dir="--user-data-dir=$vhs_tmpdir/" \
    '{ for (i = 2; i <= NF; i++) if (index($i, dir) == 1) { print $1; break } }'); do
    kill -KILL -- "-$pid" 2>/dev/null || kill -KILL "$pid" 2>/dev/null || true
  done
}

cleanup() {
  herdr session stop "$SESSION_NAME" >/dev/null 2>&1 || true
  stop_leftover_servers
  stop_leftover_chrome
  herdr session delete "$SESSION_NAME" >/dev/null 2>&1 || true
  if [ "$MODE" = "record" ] && [ -f "$OUT_WEBM" ] && mkdir -p "$REPORTS_DIR" 2>/dev/null; then
    rm -rf "${REPORTS_DIR:?}"/*
    cp "$OUT_WEBM" "$REPORTS_DIR/demo.webm"
    cp "$SCRIPT_DIR/player.html" "$REPORTS_DIR/index.html"
    echo "[cli-shortcut-snapshot] video: $REPORTS_DIR/demo.webm" >&2
    echo "[cli-shortcut-snapshot] published: https://reports.$(scutil --get LocalHostName 2>/dev/null || hostname -s).internal/${BRANCH_SLUG}/${SERVICE_NAME}/" >&2
  fi
  if [ -d "$REPORTS_BASE_DIR" ]; then
    find "$REPORTS_BASE_DIR" -mindepth 3 -maxdepth 3 -type d -mtime "+${REPORTS_RETENTION_DAYS}" -exec rm -rf {} + 2>/dev/null || true
    find "$REPORTS_BASE_DIR" -mindepth 1 -type d -empty -exec rmdir {} + 2>/dev/null || true
  fi
  rm -rf "$WORK_DIR"
}
trap cleanup EXIT

set -m
(
  while kill -0 $$ 2>/dev/null; do sleep 1; done
  stop_leftover_servers
  stop_leftover_chrome
) >/dev/null 2>&1 &
set +m

cd "$REPO_ROOT"

EFFECTIVE_TAPE="$TAPE"
VHS_ARGS=()
case "$MODE" in
record)
  VHS_ARGS+=(-o "$OUT_WEBM")
  ;;
check)
  EFFECTIVE_TAPE="$WORK_DIR/${TAPE_NAME}-with-txt.tape"
  {
    echo "Output \"$OUT_TXT\""
    cat "$TAPE"
  } >"$EFFECTIVE_TAPE"
  [ -z "$VIDEO_OUT" ] || VHS_ARGS+=(-o "$VIDEO_OUT")
  ;;
esac

WORKTREE_CONFIG="$WORK_DIR/herdr-config.toml"
"$REPO_ROOT/.agents/skills/cli-shortcut-snapshot/scripts/rewrite-config.sh" >"$WORKTREE_CONFIG"

env HERDR_CONFIG_PATH="$WORKTREE_CONFIG" PROMPT_COMMAND="set +m" \
  nix develop "$REPO_ROOT#cli-shortcut-snapshot" -c \
  bash -c 'echo "$TMPDIR" >"$1" && shift && exec "$@"' record-vhs-tmpdir "$VHS_TMPDIR_FILE" \
  timeout --foreground --kill-after=10 300 vhs "$EFFECTIVE_TAPE" ${VHS_ARGS[@]+"${VHS_ARGS[@]}"}

if [ "$MODE" = "record" ]; then
  exit 0
fi

FRAME="$WORK_DIR/last-frame.txt"
"$SCRIPT_DIR/extract-last-frame.sh" "$OUT_TXT" >"$FRAME"
[ -z "$FRAME_OUT" ] || cp "$FRAME" "$FRAME_OUT"

if [ ! -f "$ASSERTIONS_FILE" ]; then
  echo "FAIL: no assertions file for ${TAPE_NAME}" >&2
  echo "  expected: ${ASSERTIONS_FILE#"$REPO_ROOT/"}" >&2
  exit 1
fi

failed=0
while IFS= read -r pattern; do
  [[ $pattern =~ ^[[:space:]]*# ]] && continue
  [[ -z ${pattern// /} ]] && continue
  if ! grep -qE -- "$pattern" "$FRAME"; then
    echo "FAIL: pattern not found: $pattern" >&2
    failed=1
  fi
done <"$ASSERTIONS_FILE"

if [ "$failed" -ne 0 ]; then
  echo "" >&2
  echo "Last frame was:" >&2
  cat "$FRAME" >&2
  exit 1
fi

NORMALIZED="$WORK_DIR/normalized-frame.txt"
BRANCH="$BRANCH" perl -CSD -Mutf8 -ne '
  BEGIN {
    my $b = $ENV{BRANCH};
    my @names = ($b, map { substr($b, 0, $_) . "…" } reverse 2 .. length($b) - 1);
    $branch_re = join "|", map { quotemeta } @names;
  }
  s/$branch_re/<branch>/g;
  s{(?:/private)?(?:/tmp|/var/folders)/\S+}{<tmp>}g;
  s/\btmp\.\w+/<tmp>/g;
  s/[⟳⠋⠙⠹⠸⠼⠴⠦⠧⠇⠏] ?//g;
  s/ ?[↑↓]\d+//g;
  s{ +\d+/\d+ *$}{} if $. == 1;
  s/\b[0-9a-f]{7,40}\b/<sha>/g;
  s/\b\d+(?:\.\d+)?(?:ms|s)\b/<duration>/g;
  s/\bv\d+(?:\.\d+)+\b/<version>/g;
  s/^-bash-[\d.]+[\$#]/<prompt>/;
  s/ +/ /g;
  s/ +$//;
  print;
' "$FRAME" >"$NORMALIZED"

if [ "$UPDATE_GOLDEN" = yes ]; then
  cp "$NORMALIZED" "$GOLDEN_FILE"
  echo "UPDATED: ${GOLDEN_FILE#"$REPO_ROOT/"}" >&2
  exit 0
fi
if [ ! -f "$GOLDEN_FILE" ]; then
  echo "FAIL: no golden file for ${TAPE_NAME}; create it with --update-golden" >&2
  echo "  expected: ${GOLDEN_FILE#"$REPO_ROOT/"}" >&2
  exit 1
fi
if ! diff -u --label "golden ${GOLDEN_FILE#"$REPO_ROOT/"}" --label "last frame (normalized)" "$GOLDEN_FILE" "$NORMALIZED" >&2; then
  echo "FAIL: ${TAPE_NAME} — last frame differs from its golden (accept the new frame with --update-golden)" >&2
  exit 1
fi
echo "PASS: ${TAPE_NAME} — assertions and golden matched." >&2
