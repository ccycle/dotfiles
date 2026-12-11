#!/usr/bin/env bash
set -uo pipefail

script="$(cd "$(dirname "$0")" && pwd)/wait-for-ci.sh"
stub_dir="$(mktemp -d)"
trap 'rm -rf "$stub_dir"' EXIT
sha="$(git rev-parse HEAD)"
failures=0

fixture() {
  local runs="" id=1 status workflow commit
  for run in "$@"; do
    status="${run%% *}" workflow="${run#* }" commit="$sha"
    case "$workflow" in other:*) commit=0000000000000000000000000000000000000000 workflow="${workflow#other:}" ;; esac
    runs="$runs${runs:+,}{\"id\":$id,\"commit_sha\":\"$commit\",\"status\":\"$status\",\"created\":\"2026-11-30T15:16:49+09:00\",\"workflow_id\":\"$workflow\",\"html_url\":\"https://f/runs/$id\"}"
    id=$((id + 1))
  done
  printf '{"workflow_runs":[%s]}\n' "$runs" >"$stub_dir/runs.json"
  cat >"$stub_dir/curl-ok" <<EOF
#!/bin/sh
case "\$*" in
*/jobs) run=\${2##*/runs/} run=\${run%/jobs}; printf '[{"id":%s,"name":"job of run %s"}]\\n' \$((run + 100)) "\$run" ;;
*) cat "$stub_dir/runs.json" ;;
esac
EOF
  cp "$stub_dir/curl-ok" "$stub_dir/curl"
  chmod +x "$stub_dir/curl-ok" "$stub_dir/curl"
}

check() {
  local name="$1" expected="$2" expected_line="$3" timeout="$4"
  GIT_CONFIG_COUNT=1 GIT_CONFIG_KEY_0=remote.origin.url GIT_CONFIG_VALUE_0=https://f/o/r \
    PATH="$stub_dir:$PATH" "$script" origin "$sha" "$timeout" 0 >"$stub_dir/out" 2>&1
  local actual=$?
  if [ "$actual" = "$expected" ] && grep -qF -- "$expected_line" "$stub_dir/out"; then
    echo "ok   $name"
  else
    echo "FAIL $name: expected exit $expected with line [$expected_line], got $actual"
    cat "$stub_dir/out"
    failures=$((failures + 1))
  fi
}

fixture "success verify.yaml" "skipped lint.yaml" "success md-links.yaml"
check "passes when every run succeeded or was skipped" 0 "CI passed" 0

fixture "success verify.yaml" "failure lint.yaml"
check "fails when a run failed and prints the failed run" 1 "failure	lint.yaml" 0
check "prints the log URL of each job of a judged run, by job id" 1 "log: https://f/api/v1/repos/o/r/actions/jobs/102/logs (run 2, job job of run 2)" 0

fixture "success md-links.yaml" "cancelled verify.yaml"
check "a cancelled run with no failed run is its own verdict, not a failure" 6 "CI cancelled (no run failed)" 0

fixture "cancelled verify.yaml" "failure lint.yaml"
check "a failed run still fails when another run was cancelled" 1 "CI failed" 0

fixture "success verify.yaml" "running verify.yaml"
check "judges the newest run of a workflow, not an older finished one" 4 "still not finished" 0

fixture "success md-links.yaml" "waiting verify.yaml"
check "waits for a run that has no task yet" 4 "waiting	verify.yaml" 0

fixture "success verify.yaml" "failure other:lint.yaml"
check "ignores runs of other commits the server returned" 0 "CI passed" 0

fixture
check "fails hard when the commit has no run" 3 "no CI run" 0

fixture "success verify.yaml" "failure other:lint.yaml"
GIT_CONFIG_COUNT=1 GIT_CONFIG_KEY_0=remote.origin.url GIT_CONFIG_VALUE_0=https://f/o/r \
  PATH="$stub_dir:$PATH" "$script" origin "$sha" 0 0 >"$stub_dir/stdout" 2>"$stub_dir/stderr"
if grep -qF "evidence: first poll: server returned 2 runs, 1 of them for $sha" "$stub_dir/stderr" &&
  grep -qF "evidence: last poll: server returned 2 runs, 1 of them for $sha" "$stub_dir/stderr" &&
  grep -qF "evidence: judged run https://f/runs/1 created 2026-11-30T15:16:49+09:00" "$stub_dir/stderr" &&
  ! grep -q "evidence\|created" "$stub_dir/stdout"; then
  echo "ok   reports run counts and created times on stderr only"
else
  echo "FAIL reports run counts and created times on stderr only"
  echo "--- stdout"
  cat "$stub_dir/stdout"
  echo "--- stderr"
  cat "$stub_dir/stderr"
  failures=$((failures + 1))
fi

flaky_curl() {
  printf '#!/bin/sh\nn=$(cat "%s/n" 2>/dev/null || echo 0)\necho $((n + 1)) >"%s/n"\n[ "$n" -lt "%s" ] && exit 7\nexec "%s" "$@"\n' "$stub_dir" "$stub_dir" "$1" "$stub_dir/curl-ok" >"$stub_dir/curl"
  printf '#!/bin/sh\n' >"$stub_dir/sleep"
  chmod +x "$stub_dir/curl" "$stub_dir/sleep"
}

fixture "success verify.yaml"
rm -f "$stub_dir/n"
flaky_curl 2
check "retries failed polls within the timeout and then succeeds" 0 "CI passed" 100

rm -f "$stub_dir/n"
flaky_curl 99
check "reports an API outage when polls keep failing until the timeout" 5 "API unreachable" 0

fixture "success verify.yaml"
cat >"$stub_dir/curl" <<EOF
#!/bin/sh
case "\$*" in */jobs) echo '{"workflow_runs":[]}'; exit 0 ;; esac
exec "$stub_dir/curl-ok" "\$@"
EOF
check "keeps the verdict when a jobs response is not a job list" 0 "warning: could not list the jobs of run 1" 0

check "rejects a non-numeric timeout" 2 "Usage:" soon

exit "$failures"
