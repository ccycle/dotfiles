#!/usr/bin/env bash
set -euo pipefail

here="$(cd "$(dirname "$0")" && pwd -P)"
shim="$here/herdr-guards.js"
node="$(nix build --inputs-from "$here" nixpkgs#nodejs --no-link --print-out-paths 2>/dev/null)/bin/node"
[ -x "$node" ] || {
  echo "FAIL could not build nixpkgs#nodejs to load the plugin" >&2
  exit 1
}
work=$(cd "$(mktemp -d /tmp/opencode-herdr-guards-test.XXXXXX)" && pwd -P)
trap 'rm -rf "$work"' EXIT

hooks_bin=$("$here/../claude/hooks/build-bins.sh")
mkdir -p "$work/bin" "$work/home" "$work/missing-adapter"
printf '#!/bin/sh\nexit 127\n' >"$work/missing-adapter/agent-pre-tool-use"
chmod +x "$work/missing-adapter/agent-pre-tool-use"
cat >"$work/bin/herdr" <<'STUB'
#!/bin/sh
[ "$1 $2" = "workspace get" ] || exit 2
case "$3" in
wTOP) printf '{"result":{"workspace":{"workspace_id":"wTOP","label":"top"}}}' ;;
wWORK) printf '{"result":{"workspace":{"workspace_id":"wWORK","label":"some-task"}}}' ;;
*) exit 1 ;;
esac
STUB
chmod +x "$work/bin/herdr"

cat >"$work/drive.mjs" <<'DRIVER'
const [shim, tool, args, directory] = process.argv.slice(2);
const { default: plugin } = await import(shim);
let before;
await plugin.setup({
  location: { directory },
  tool: { hook: async (name, callback) => { if (name === "execute.before") before = callback; } },
});
try {
  await before({ tool, sessionID: "s", id: "c", input: JSON.parse(args) });
  console.log("none");
} catch (error) {
  console.log(error instanceof Error && error.message ? "deny" : `invalid ${error}`);
}
DRIVER

git init -q "$work/main"
git -C "$work/main" -c user.name=t -c user.email=t@t -c commit.gpgsign=false commit -q --allow-empty -m init
git -C "$work/main" worktree add -q "$work/linked" -b linked
m="$work/main"
o="$work/linked"
r=/Users/x/repo

failures=0
expect() {
  local want=$1 workspace=$2 cwd=$3 tool=$4 input=$5 adapters=${6:-$hooks_bin} got
  got=$(env HOME="$work/home" PATH="$work/bin:$adapters:$PATH" HERDR_ENV=1 HERDR_WORKSPACE_ID="$workspace" \
    "$node" "$work/drive.mjs" "$shim" "$tool" "$input" "$cwd" 2>&1) || got="crashed: $got"
  if [ "$got" = "$want" ]; then
    printf 'ok   %-4s %-8s %s %s\n' "$got" "$workspace" "$tool" "$input"
  else
    printf 'FAIL want %s, got %s in %s: %s %s\n' "$want" "$got" "$workspace" "$tool" "$input"
    failures=$((failures + 1))
  fi
}

expect deny wTOP "$r" write '{"path":"/Users/x/repo/a.txt","content":"one"}'
expect deny wTOP "$r" edit '{"path":"relative/a.txt","oldString":"a","newString":"b"}'
expect deny wTOP "$r" patch '{"patchText":"*** Begin Patch\n*** Update File: a.txt\n*** End Patch"}'
expect deny wTOP "$r" shell '{"command":"echo hi > b.txt","workdir":"/Users/x/repo"}'
expect deny wTOP "$r" shell '{"command":"git commit -m x"}'
expect none wTOP "$r" write '{"path":"/tmp/prompt.md","content":"x"}'
expect none wTOP "$r" shell '{"command":"git status && ls -la | head"}'
expect none wTOP "$r" shell '{"command":"echo hi > /tmp/prompt.md"}'
expect none wTOP "$r" shell '{"command":"echo hi > b.txt","workdir":"/tmp"}'
expect none wTOP "$r" read '{"path":"/Users/x/repo/a.txt"}'
expect none wWORK "$r" write '{"path":"/Users/x/repo/a.txt","content":"one"}'
expect none wWORK "$r" shell '{"command":"echo hi > b.txt"}'

expect deny wWORK "$m" write '{"path":"new/a.txt","content":"x"}'
expect deny wWORK "$m" edit '{"path":"a.txt","oldString":"a","newString":"b"}'
expect deny wWORK "$m" patch '{"patchText":"*** Begin Patch\n*** Add File: a.txt\n*** End Patch"}'
expect none wWORK "$m" write "{\"path\":\"$o/a.txt\",\"content\":\"x\"}"
expect none wWORK "$m" read '{"path":"a.txt"}'

expect deny wUNKNOWN "$r" write '{"path":"/Users/x/repo/a.txt","content":"one"}'
expect deny wTOP "$r" shell '{"description":"no command"}'
expect deny wTOP "$r" write '{"path":"/Users/x/repo/a.txt"}' "$work/missing-adapter"

git -C "$o" remote add origin https://forge.example/o/r.git
cat >"$work/bin/curl" <<'STUB'
#!/bin/sh
echo '[{"head":{"label":"linked"},"html_url":"https://forge.example/o/r/pulls/1"}]'
STUB
chmod +x "$work/bin/curl"
expect deny wWORK "$o" shell '{"command":"fj pr create T"}'
expect none wWORK "$o" shell '{"command":"fj pr view 1"}'

[ "$failures" -eq 0 ] || {
  echo "$failures failure(s)"
  exit 1
}
echo "all passed"
