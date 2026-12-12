#!/usr/bin/env bash
set -uo pipefail

src="$(cd "$(dirname "$0")" && pwd)"
failures=0

check() {
  if eval "$2"; then
    echo "ok   $1"
  else
    echo "FAIL $1"
    failures=$((failures + 1))
  fi
}

root="$(mktemp -d)"
trap 'rm -rf "$root"' EXIT
suite="$root/tests/cli-shortcut-snapshot"
mkdir -p "$suite/scripts" "$suite/tapes"
cp "$src/gallery.sh" "$src/gallery.html" "$suite/scripts/"
cat >"$suite/scripts/run.sh" <<'STUB'
#!/usr/bin/env bash
while [ $# -gt 1 ]; do
  case "$1" in
  --video) video="$2"; shift ;;
  --frame) frame="$2"; shift ;;
  esac
  shift
done
case "$1" in *fails.tape) exit 1 ;; esac
echo video >"$video"
printf 'screen <of> %s\n' "$(basename "$1" .tape)" >"$frame"
STUB
chmod +x "$suite/scripts/run.sh" "$suite/scripts/gallery.sh"
git -C "$root" init -q
git -C "$root" -c user.name=test -c user.email=test@invalid commit --allow-empty -qm init

export GALLERY_DIR="$root/out"
gallery() { "$suite/scripts/gallery.sh" >/dev/null 2>&1; }
snapshot() { (cd "$GALLERY_DIR" && find . -type f -exec cksum {} + | sort); }
tape() {
  : >"$suite/tapes/$1.tape"
  printf 'title: %s\ndescription: %s\ntranscript: %s\n' "$2" "$3" "${4:-no}" >"$suite/tapes/$1.about"
}

tape one 'A & <b>' 'first demo' yes
tape two 'Second' 'second demo'
mkdir -p "$GALLERY_DIR"
echo old >"$GALLERY_DIR/stale.mp4"
gallery
rc=$?
check "all tapes pass: publish succeeds" '[ "$rc" -eq 0 ]'
check "an mp4 is published per tape and the page plays it" '[ -f "$GALLERY_DIR/one.mp4" ] && [ -f "$GALLERY_DIR/two.mp4" ] && grep -q "src=\"one.mp4\"" "$GALLERY_DIR/index.html"'
check "one card per tape" '[ "$(grep -o "<article>" "$GALLERY_DIR/index.html" | wc -l)" -eq 2 ]'
check "title is HTML-escaped" 'grep -q "A &amp; &lt;b&gt;" "$GALLERY_DIR/index.html"'
check "no template placeholder is left" '! grep -q "@CARDS@\|@REVISION@" "$GALLERY_DIR/index.html"'
check "revision line names the commit" 'grep -q "$(git -C "$root" rev-parse --short HEAD)" "$GALLERY_DIR/index.html"'
check "a transcript tape shows its escaped screen text" 'grep -q "<details>.*screen &lt;of&gt; one" "$GALLERY_DIR/index.html"'
check "a no-transcript tape has no details block" '[ "$(grep -o "<details>" "$GALLERY_DIR/index.html" | wc -l)" -eq 1 ]'
check "frame files are not published" '[ -z "$(find "$GALLERY_DIR" -name "*.txt")" ]'
check "files from an earlier publish are removed" '[ ! -e "$GALLERY_DIR/stale.mp4" ]'

before="$(snapshot)"

tape fails 'Broken' 'its check fails'
gallery
rc=$?
check "a failing tape fails the publish" '[ "$rc" -ne 0 ]'
check "a failing tape leaves the gallery untouched" '[ "$(snapshot)" = "$before" ]'
rm "$suite/tapes/fails.tape" "$suite/tapes/fails.about"

tape badtranscript 'Bad' 'transcript is neither yes nor no' maybe
gallery
rc=$?
check "an invalid transcript value is refused" '[ "$rc" -ne 0 ] && [ "$(snapshot)" = "$before" ]'
rm "$suite/tapes/badtranscript.tape" "$suite/tapes/badtranscript.about"

: >"$suite/tapes/noabout.tape"
gallery
rc=$?
check "a tape without an about file is refused" '[ "$rc" -ne 0 ] && [ "$(snapshot)" = "$before" ]'
rm "$suite/tapes/noabout.tape"

tape blank 'Blank' ''
gallery
rc=$?
check "an empty description is refused" '[ "$rc" -ne 0 ] && [ "$(snapshot)" = "$before" ]'

[ "$failures" -eq 0 ] || {
  echo "$failures failure(s)"
  exit 1
}
echo "all passed"
