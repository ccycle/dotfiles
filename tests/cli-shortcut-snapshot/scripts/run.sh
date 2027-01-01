#!/usr/bin/env bash
# CLI shortcut snapshot suite, driven through a throwaway herdr.
#
# Modes:
#   run.sh [--check] [tape]      Run tape, assert structural markers from .assertions file
#                                and compare the normalized last frame with the .golden file
#   run.sh --update-golden [tape]
#                                Same, but write the .golden file instead of comparing
#
# See ../design.md for the full rationale.
set -euo pipefail
unset "${!HERDR_@}"

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
SUITE_DIR="$(cd "$SCRIPT_DIR/.." && pwd)"
REPO_ROOT="$(cd "$SUITE_DIR/../.." && pwd)"

UPDATE_GOLDEN=no
while [ $# -gt 0 ]; do
  case "$1" in
  --check) shift ;;
  --update-golden)
    UPDATE_GOLDEN=yes
    shift
    ;;
  *) break ;;
  esac
done

TAPE="${1:-$SUITE_DIR/tapes/herdr-reviewr-toggle.tape}"
if [ ! -f "$TAPE" ]; then
  echo "Tape not found: $TAPE" >&2
  echo "Usage: $0 [--check | --update-golden] [path/to/*.tape]" >&2
  exit 1
fi
TAPE_NAME="$(basename "$TAPE" .tape)"
TAPE_DIR="$(cd "$(dirname "$TAPE")" && pwd)"
ASSERTIONS_FILE="$TAPE_DIR/${TAPE_NAME}.assertions"
GOLDEN_FILE="$TAPE_DIR/${TAPE_NAME}.golden"

BRANCH="$(git -C "$REPO_ROOT" rev-parse --abbrev-ref HEAD)"
BRANCH_SLUG="$(tr '/' '-' <<<"$BRANCH")"
if [ "$(basename "$REPO_ROOT")" != "$BRANCH" ]; then
  echo "--check compares goldens with herdr's workspace label, the checkout's directory name," >&2
  echo "so the checkout must be named after its branch (herdr worktree layout, as CI checks out):" >&2
  echo "  directory $(basename "$REPO_ROOT"), branch $BRANCH" >&2
  exit 1
fi

WORK_DIR="$(mktemp -d)"
OUTER_DIR="$(mktemp -d /tmp/cs.XXXXXX)"
export SESSION_NAME="cli-shortcut-snapshot-$$"
export TAPE_TMP="$OUTER_DIR/tape"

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

cleanup() {
  herdr session stop "$SESSION_NAME" >/dev/null 2>&1 || true
  stop_leftover_servers
  herdr session delete "$SESSION_NAME" >/dev/null 2>&1 || true
  rm -rf "$WORK_DIR" "$OUTER_DIR"
}
trap cleanup EXIT

set -m
(
  while kill -0 $$ 2>/dev/null; do sleep 1; done
  stop_leftover_servers
) >/dev/null 2>&1 &
set +m

cd "$REPO_ROOT"

WORKTREE_CONFIG="$WORK_DIR/herdr-config.toml"
"$REPO_ROOT/.agents/skills/cli-shortcut-snapshot/scripts/rewrite-config.sh" >"$WORKTREE_CONFIG"

FRAME="$WORK_DIR/last-frame.txt"
env HERDR_CONFIG_PATH="$WORKTREE_CONFIG" PROMPT_COMMAND="set +m" \
  nix develop "$REPO_ROOT#cli-shortcut-snapshot" -c \
  timeout --foreground --kill-after=10 300 bash "$SCRIPT_DIR/drive.sh" "$TAPE_DIR/${TAPE_NAME}.tape" "$FRAME" "$OUTER_DIR"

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
    failed=$((failed + 1))
  fi
done <"$ASSERTIONS_FILE"

if [ "$failed" -ne 0 ]; then
  echo "" >&2
  echo "Last frame was:" >&2
  cat "$FRAME" >&2
  golden_state="not compared"
  [ "$UPDATE_GOLDEN" = no ] || golden_state="not written"
  echo "FAIL: ${TAPE_NAME} — ${failed} assertion(s) not found (listed above); golden ${golden_state}" >&2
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
  s/new ● menu/new menu/;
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
