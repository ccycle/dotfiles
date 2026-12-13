#!/usr/bin/env bash
set -uo pipefail

script="$(cd "$(dirname "$0")" && pwd)/check-tracing-capture.sh"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
failures=0

git init -q "$work/repo"
cd "$work/repo" || exit 1
mkdir -p modules/svc/src
src=modules/svc/src/main.rs

check() {
  local name="$1" expected="$2"
  "$script" >"$work/out" 2>&1
  local actual=$?
  if [ "$actual" = "$expected" ]; then
    echo "ok   $name"
  else
    echo "FAIL $name: expected exit $expected, got $actual"
    cat "$work/out"
    failures=$((failures + 1))
  fi
}

cat >"$src" <<'RS'
fn main() {
    tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .init();
}
RS
check "global stderr subscriber in main passes" 0

cat >>"$src" <<'RS'
#[cfg(test)]
mod tests {
    #[test]
    fn logs() {
        let subscriber = tracing_subscriber::fmt().with_writer(Capture::default()).finish();
        let _guard = tracing::subscriber::set_default(subscriber);
    }
}
RS
check "thread-local capture subscriber in a test fails" 1
grep -q "$src:11:" "$work/out" || {
  echo "FAIL error does not name the file and line"
  failures=$((failures + 1))
}
grep -q 'Inject the log sink' "$work/out" || {
  echo "FAIL error does not name the fix"
  failures=$((failures + 1))
}

[ "$failures" -eq 0 ]
