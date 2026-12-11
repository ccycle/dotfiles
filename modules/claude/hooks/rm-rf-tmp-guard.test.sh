#!/usr/bin/env bash
set -euo pipefail

hook="$(dirname "$0")/rm-rf-tmp-guard.py"
work=$(mktemp -d /tmp/rm-guard-test.XXXXXX)
trap 'rm -rf "$work"' EXIT
mkdir -p "$work/a/b"
ln -s "$HOME" "$work/escape"
ln -s "$work/a" "$work/inside"

wt="$work/home/.herdr/worktrees/repo/branch"
mkdir -p "$wt/build/out" "$wt/build/.github" "$work/home/.herdr/worktrees/repo/other" "$work/main/.git"
touch "$wt/.git" "$work/home/.herdr/worktrees/repo/other/.git"
ln -s "$work/main" "$wt/escape"
ln -s "$wt/build" "$wt/inside"

decision() {
  jq -nc --arg c "$1" --arg d "${cwd:-$work}" '{tool_name:"Bash",tool_input:{command:$c},cwd:$d}' |
    HOME="$work/home" python3 "$hook" | jq -rs '.[0].hookSpecificOutput.permissionDecision // "none"'
}

failures=0
expect() {
  local want=$1 cmd=$2 got
  got=$(decision "$cmd")
  if [ "$got" = "$want" ]; then
    printf 'ok   %-5s %q\n' "$got" "$cmd"
  else
    printf 'FAIL want %s, got %s: %q\n' "$want" "$got" "$cmd"
    failures=$((failures + 1))
  fi
}

expect allow "rm /tmp/x"
expect allow "rm -f /tmp/x"
expect allow "rm -r /tmp/x"
expect allow "rm -rf /tmp/x"
expect allow "rm -r -f /tmp/x"
expect allow "rm --recursive --force /tmp/x"
expect allow "rm -rf -- /tmp/x"
expect allow "rm -rf /private/tmp/claude-501/session/scratchpad/x"
expect allow "rm -f /tmp/x /private/tmp/y $work/a"
expect allow "rm -rf '$work/a/b' \"$work/with space\""
expect allow "rm -rf $work/a/"
expect allow "rm -rf $work/a/*"
expect allow "rm -f $work/a/*.log"
expect allow "rm -rf $work/inside/b"
expect allow "rm $work/escape"
expect allow "rm -rf $work/escape"

for root in /tmp /tmp/ /tmp// /tmp/. /private/tmp /private/tmp/ '/tmp/*' '/tmp/?*' '/private/tmp/*' /var/folders /private/var/folders; do
  expect none "rm $root"
  expect ask "rm -rf $root"
done
expect ask "rm -rf /tmp/../Users/x"
expect ask "rm -rf /tmp/a/../../etc"
expect ask "rm -rf $work/../.."
expect none "rm /tmp/a/../../etc/hosts"
expect ask "rm -rf /tmp/a ~/b"
expect none "rm /tmp/a /etc/hosts"
expect none "rm /etc/hosts /tmp/a"
expect ask "rm -rf /tmp/x /Users/x"
for lookalike in /tmpfoo /tmpfoo/x /private/tmpfoo/x ./tmp/x tmp/x ./x x '~/tmp/x'; do
  expect none "rm $lookalike"
  expect ask "rm -rf $lookalike"
done
expect ask "rm -rf foo"
expect ask "rm -rf ~/foo"
expect ask "rm -Rf /etc"
expect ask 'rm /tmp/a && rm -rf ~'
expect ask "rm -rf /tmp/a && rm -rf ~"
expect none "rm -rf /tmp/a; ls"
expect none "rm /tmp/a; ls"
expect none "rm /tmp/a & ls"
expect none "rm /tmp/a | ls"
expect ask "cd / && rm -rf usr"
# shellcheck disable=SC2016
for substituted in '$(cat list)' '/tmp/$(cat list)' '`cat list`' '/tmp/`cat list`' '$HOME' '/tmp/$X' '"/tmp/$X"' '"/tmp/${X}/y"' '<(ls)' '/tmp/{a,../../etc}' '/tmp/[a]x' '/tmp/a\ b' '/tmp/a >/etc/hosts'; do
  expect none "rm $substituted"
  expect ask "rm -rf $substituted"
done
expect none $'rm /tmp/a\n/etc/hosts'
expect ask $'rm -rf /tmp/a\nrm -rf /etc'
expect ask $'rm -rf /tmp/a\r/etc'
expect none $'rm /tmp/a\n'
expect none "rm $work/escape/x"
expect ask "rm -rf $work/escape/x"
expect ask "rm -rf $work/escape/"
expect ask "rm -rf $work/escape/*"
expect ask "rm -rf $work/*/x"
expect ask "rm -rf $work/*/"
expect ask "rm -rf $work/a/**"
expect ask "rm -rf /tmp/***/x"
expect none "sudo rm /tmp/a"
expect ask "sudo rm -rf /tmp/a"
expect none "/bin/rm /tmp/a"
expect none "FOO=1 rm /tmp/a"
expect ask "rm -rf /tmp/a -- -b"
expect none "rm /tmp/a -rf"
expect ask "rm -rf --no-preserve-root /tmp/a"
for zsh_expansion in '~-' '~+' '~1' '=ls' '-- ~-'; do
  expect ask "rm -rf $zsh_expansion"
done
expect none "rm"
expect none "rm -f"
expect none "rm '/tmp/a"
expect none "ls -la"

if [ "$(uname)" = Darwin ]; then
  expect allow "rm -rf /var/folders/aa/bb/T/tmp.x"
  expect allow "rm -rf $(getconf DARWIN_USER_TEMP_DIR)x"
  expect ask "rm -rf /var/folders/aa/bb/T"
  expect ask "rm -rf /var/folders/aa/bb/T/*"
  expect ask "rm -rf /var/folders/aa/bb/C/x"
fi

cwd=$wt
expect allow "rm -rf build"
expect allow "rm -rf build/out result"
expect allow "rm -rf build/"
expect allow "rm -rf build/*"
expect allow "rm -rf inside/out"
expect allow "rm -rf build/.github"
expect allow "rm -rf build /tmp/x"
expect ask "rm -rf *"
expect ask "rm -rf ./build"
expect ask "rm -rf ../other/x"
expect ask "rm -rf escape/x"
expect ask "rm -rf escape/"
expect ask "rm -rf .git"
expect ask "rm -rf build/.git/x"
expect ask "rm -rf build ~/x"
expect ask "rm -rf build && rm -rf ~"
expect ask "cd .. && rm -rf other"
expect ask "rm -rf -build"
cwd="$wt/build"
expect allow "rm -rf out"
cwd="$work/home/.herdr/worktrees/repo"
expect ask "rm -rf branch"
expect ask "rm -rf branch/build"
cwd="$work/main"
expect ask "rm -rf build"
cwd="$work/home/.herdr/worktrees/repo/nogit"
mkdir -p "$cwd/x"
expect ask "rm -rf x"
unset cwd

expect none 'S=/private/tmp/x; rm -rf $S/a; ls'
expect none 'S=/private/tmp/x; rm -rf "$S/a" && bash $S/t.sh'
expect none 'S=/private/tmp/x && rm -rf ${S}/a && rm -rf $S/b'
expect none "rm -rf /tmp/a 2>/dev/null; ls"
expect none "cd /tmp && rm -rf /tmp/x"
expect none $'git commit -F - <<\'EOF\'\nrm -rf ~\nEOF'
expect ask $'bash <<EOF\nrm -rf ~\nEOF'
expect ask 'S=/private/tmp/x; rm -rf $T/a'
expect ask 'S=/etc; rm -rf $S/a'
expect ask 'S=/tmp; rm -rf $S'
expect ask 'S=/private/tmp/x; S=/etc; rm -rf $S/a'
expect ask 'T=$(mktemp -d); rm -rf $T'
expect ask 'S=$HOME/x; rm -rf $S'
expect ask "rm -rf /tmp/a >/etc/hosts; ls"
expect ask "ls /tmp/x | xargs rm -rf"
expect ask "find /tmp/x -exec rm -rf {} +; ls"
expect ask "git rm -r --cached x; ls"
expect none 'echo "rm -rf ~"; ls'
expect none "grep -nE 'rm -rf|x' file"
expect none "grep -rn 'rm -rf' . | head -5"
expect none "rg 'rm -r' modules; ls"
expect none "printf '%s\n' 'rm -rf ~'"
expect none "git commit -m 'stop rm -rf prompts'"
expect ask "rm -rf /some/dir"
expect ask "sh -c 'rm -rf /some/dir'"
expect ask "bash -c 'rm -rf ~'; ls"
expect ask "echo 'rm -rf ~' | sh"
expect ask "echo 'rm -rf ~' | sudo bash"
expect ask "echo 'rm -rf ~' | ssh host"
expect ask 'echo "$(rm -rf ~)"'
expect ask 'echo "`rm -rf ~`"'
expect ask "grep x <(rm -rf ~)"
expect ask "grep 'rm -rf' f; rm -rf ~"
expect ask "grep -l 'rm -rf' f | xargs rm -rf"
expect ask "git -c core.pager='rm -rf ~' log"
expect ask "sed -n '/x/e rm -rf ~' f"
expect none $'git commit -m \'a\nrm -rf ~\''
expect none $'git commit -q -m "fix: ignore rm -r quoted\n\nbody"'
expect none 'fj -H h pr create --repo r "title" --body "skip rm -r text"'
expect none 'herdr-contents add "u" --kind pr --title "Stop the rm-rf guard prompting on rm -r quoted as data" --added-by forgejo-create-pr'
expect none 'fj pr create --title=t --body="skip rm -r text"; ls'
expect none $'fj pr create --body "a\nrm -rf ~\nb"\nls'
expect ask $'echo \'a\nb\'\nrm -rf ~'
expect ask $'fj pr create --body "x"\nrm -rf ~'
expect ask $'echo x # note\nsh -c \'rm -rf ~\''
expect ask $'echo x # note\nrm -rf ~'
expect none 'rm -rf /tmp/x # cleanup'
expect none 'ls # rm -rf ~'
# shellcheck disable=SC2016
expect ask 'git commit -m "$(rm -rf ~)"'
# shellcheck disable=SC2016
expect ask 'fj pr create --body "`rm -rf ~`"'
expect ask "fj pr create --body 'rm -rf ~' | sh"
expect ask "sh -c 'rm -rf ~' --title 'rm -rf ~'"
expect ask "parallel -m 'rm -rf {}' ::: a"
expect ask "fj pr create --body 'x' 'rm -rf ~'"
expect ask "rm -rf /tmp/a; sudo rm -rf /tmp/b"
expect none "docker run --rm --entrypoint sh image -c true"
expect none "docker run --rm -v /tmp:/h image; ls"
expect ask "/bin/rm -rf ~; ls"
expect none "perl -pi -e 's/rm  -rf x/rm -rf x/' f.sh"
expect none "perl -pi -e 's/run_command \"rm  -rf \\\\\"x\\\\\"\": .../run_command \"rm  -rf x\": .../' f.sh"
expect none "sed -i '' -e 's|rm -rf ~|true|g; s/a/b/' f.sh"
expect none 'sed "s/rm -rf \$HOME/x/" f.sh'
expect none "jq -r '.[] | select(.c | test(\"rm -rf\"))' f.json"
expect none "grep -rn 'rm -rf' . | head; ls"
expect none 'rg -n "rm -rf" modules'
expect none "perl -pi -e 's/rm -rf x/y/' f && rm -rf /tmp/x"
expect ask "perl -pi -e 's/rm -rf x/y/' f && rm -rf ~"
expect ask "perl -pe 's/^/rm -rf ~/e' f"
expect ask "perl -pe 's/^/@{[system(\"rm -rf ~\")]}/' f"
expect ask "perl -e 'system(\"rm -rf ~\")'"
expect ask "sed 's/^/rm -rf ~/e' f"
expect ask "sed 's/^/rm -rf ~/' f | sh"
expect ask "{ sed 's/^/rm -rf ~/' f; } | sh"
expect ask "jq -r '\"rm -rf ~\"' | bash"
expect ask "eval \"\$(jq -nr '\"rm -rf ~\"')\""
expect ask "\$(sed 's/^/rm -rf ~/' f)"
expect ask "eval > jq 'rm -rf ~'"
expect ask 'sed "s/^/rm -rf $(pwd)/" f'
expect ask "sudo sed 's/x/rm -rf ~/' f"
expect ask "xargs sed 's/x/rm -rf ~/'"
expect ask "bash -c 'rm -rf /x'"
expect ask 'sh -c "rm -rf /x"'
expect ask "eval 'rm -rf /x'"
expect ask "xargs rm -rf"
expect ask "find / -exec rm -rf {} +"
expect ask "find . -execdir rm -rf {} +"
expect ask "ssh host 'rm -rf /x'"
expect ask "env rm -rf /x"
expect ask "nohup rm -rf /x"
expect ask "timeout 5 rm -rf /x"
expect ask "nix shell nixpkgs#hello -c rm -rf /x"
expect ask "ls a#b; rm -rf ~"
expect ask "ls '#' ; rm -rf ~"
expect ask "grep '#x' f; rm -rf ~"
expect ask "printf '%s\n' 'rm -rf ~' | sh"
expect ask "echo 'rm -rf ~' | at now"
expect ask "fj pr create --body 'rm -rf ~' && bash -c true"
expect ask "herdr-contents add u --title 'rm -rf ~'; ssh host true"
expect ask "perl -pi -e 's/x/rm -rf ~/e' f"
expect ask "git commit -m 'rm -rf ~' | sh"
expect ask $'ls # it\'s\nrm -rf ~'
expect none $'git commit -m \'a\' # rm -rf ~\nls'
expect ask "perl -pi -e 's/a/b/' f; bash -c 'rm -rf ~'"
expect ask "perl -pi -e 's/a/b/' 'rm -rf ~"

cwd=$wt
expect none "rm -rf build; ls"
expect ask "cd /tmp && rm -rf build"
expect ask "cd .. && rm -rf build; ls"
expect ask "rm -rf build; cd ..; rm -rf other"
unset cwd

[ "$failures" -eq 0 ] || {
  echo "$failures failure(s)"
  exit 1
}
echo "all passed"
