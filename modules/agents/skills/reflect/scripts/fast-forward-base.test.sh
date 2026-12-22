#!/usr/bin/env bash
set -uo pipefail

here="$(cd "$(dirname "$0")" && pwd -P)"
tmp="$(mktemp -d)"
tmp="$(cd "$tmp" && pwd -P)"
trap 'rm -rf "$tmp"' EXIT
failures=0

check() {
  local name="$1"
  shift
  if "$@"; then echo "ok   $name"; else
    echo "FAIL $name"
    failures=$((failures + 1))
  fi
}

export GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_NOSYSTEM=1 HOME="$tmp/home"
export GIT_AUTHOR_NAME=test GIT_AUTHOR_EMAIL=test@example.invalid
export GIT_COMMITTER_NAME=test GIT_COMMITTER_EMAIL=test@example.invalid
mkdir -p "$HOME"

setup() {
  rm -rf "$tmp/origin.git" "$tmp/main" "$tmp/feature"
  git init -q --bare -b main "$tmp/origin.git"
  git init -q -b main "$tmp/main"
  git -C "$tmp/main" remote add origin "$tmp/origin.git"
  printf 'a\n' >"$tmp/main/a" && printf 'b\n' >"$tmp/main/b"
  mkdir -p "$tmp/main/modules/pi" && printf '{}\n' >"$tmp/main/modules/pi/settings.json"
  git -C "$tmp/main" add a b modules && git -C "$tmp/main" commit -q -m init
  git -C "$tmp/main" push -q origin main
  git -C "$tmp/main" worktree add -q -b feature "$tmp/feature"
  printf 'a2\n' >"$tmp/feature/a"
  printf '{"autoMode":{}}\n' >"$tmp/feature/modules/pi/settings.json"
  git -C "$tmp/feature" commit -q -am "change a"
  git -C "$tmp/feature" push -q origin feature:main
}

run_ff() { (cd "$tmp/feature" && "$here/fast-forward-base.sh" origin main) >"$tmp/out" 2>&1; }
ff_fails() { ! run_ff; }
main_at_origin() { [ "$(git -C "$tmp/main" rev-parse HEAD)" = "$(git -C "$tmp/main" rev-parse origin/main)" ]; }
main_behind() { ! main_at_origin; }
file_is() { [ "$(cat "$1")" = "$2" ]; }
out_has() { grep -q "$1" "$tmp/out"; }

setup
check "clean: exits 0" run_ff
check "clean: main checkout HEAD equals origin/main" main_at_origin

setup
printf 'b-local\n' >"$tmp/main/b"
check "unrelated local change: exits 0" run_ff
check "unrelated local change: fast-forwarded" main_at_origin
check "unrelated local change: kept" file_is "$tmp/main/b" b-local

setup
printf 'a-local\n' >"$tmp/main/a"
check "conflicting local change: exits non-zero" ff_fails
check "conflicting local change: main left behind" main_behind
check "conflicting local change: change kept" file_is "$tmp/main/a" a-local
check "conflicting local change: clear error" out_has "left untouched"

setup
printf '{"model":"sonnet"}\n' >"$tmp/main/modules/pi/settings.json"
check "settings rewrite: exits non-zero" ff_fails
check "settings rewrite: names the dirty file" out_has "modules/pi/settings.json"
check "settings rewrite: names the writer" out_has "written in place by pi"

setup
git -C "$tmp/main" commit -q --allow-empty -m "local only"
before=$(git -C "$tmp/main" rev-parse HEAD)
check "diverged: exits non-zero" ff_fails
check "diverged: HEAD unchanged" test "$(git -C "$tmp/main" rev-parse HEAD)" = "$before"
check "diverged: clear error" out_has "left untouched"

real_git=$(command -v git)
mkdir -p "$tmp/stub"
cat >"$tmp/stub/git" <<'STUB'
#!/usr/bin/env bash
if [ "$1" = fetch ]; then
  echo fetch >>"$FETCH_LOG"
  if [ "$(wc -l <"$FETCH_LOG")" -le "$FETCH_FAILS" ]; then
    echo "error: cannot lock ref 'refs/remotes/origin/main'" >&2
    exit 1
  fi
fi
exec "$REAL_GIT" "$@"
STUB
chmod +x "$tmp/stub/git"
run_ff_fetch_fails() {
  : >"$tmp/fetch.log"
  (cd "$tmp/feature" && PATH="$tmp/stub:$PATH" REAL_GIT="$real_git" FETCH_LOG="$tmp/fetch.log" FETCH_FAILS="$1" "$here/fast-forward-base.sh" origin main) >"$tmp/out" 2>&1
}
ff_fetch_fails() { ! run_ff_fetch_fails "$1"; }
fetch_calls() { [ "$(wc -l <"$tmp/fetch.log" | tr -d " ")" -eq "$1" ]; }

setup
check "fetch fails once: exits 0" run_ff_fetch_fails 1
check "fetch fails once: retried then fast-forwarded" main_at_origin
check "fetch fails twice: exits 0" run_ff_fetch_fails 2
setup
check "fetch always fails: exits non-zero" ff_fetch_fails 99
check "fetch always fails: clear error" out_has "git fetch origin main failed"
check "fetch always fails: three attempts" fetch_calls 3

setup
git -C "$tmp/main" remote rename origin forgejo
run_forgejo() { (cd "$tmp/feature" && "$here/fast-forward-base.sh" forgejo main) >"$tmp/out" 2>&1; }
main_at_forgejo() { [ "$(git -C "$tmp/main" rev-parse HEAD)" = "$(git -C "$tmp/main" rev-parse forgejo/main)" ]; }
check "remote other than origin: exits 0" run_forgejo
check "remote other than origin: fast-forwarded to that remote's base" main_at_forgejo
check "missing remote argument: usage error" eval '! (cd "$tmp/feature" && "$here/fast-forward-base.sh" main) >"$tmp/out" 2>&1'

[ "$failures" -eq 0 ] || {
  echo "$failures check(s) failed"
  exit 1
}
echo "all checks passed"
