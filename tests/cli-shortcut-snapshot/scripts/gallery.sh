#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
SUITE_DIR="$(cd "$SCRIPT_DIR/.." && pwd)"
REPO_ROOT="$(cd "$SUITE_DIR/../.." && pwd)"
GALLERY_DIR="${GALLERY_DIR:-/var/lib/static-reports/gallery}"

fail() {
  echo "FAIL: $*" >&2
  exit 1
}

html_escape() {
  sed 's/&/\&amp;/g; s/</\&lt;/g; s/>/\&gt;/g; s/"/\&quot;/g'
}

about_field() {
  sed -n "s/^$2: //p" "$1" | head -n 1 | html_escape
}

stage="$(mktemp -d)"
frames="$(mktemp -d)"
trap 'rm -rf "$stage" "$frames"' EXIT

cards=""
for tape in "$SUITE_DIR"/tapes/*.tape; do
  name="$(basename "$tape" .tape)"
  about="$SUITE_DIR/tapes/$name.about"
  [ -f "$about" ] || fail "no about file for $name (expected ${about#"$REPO_ROOT/"})"
  title="$(about_field "$about" title)"
  description="$(about_field "$about" description)"
  transcript="$(about_field "$about" transcript)"
  [ -n "$title" ] && [ -n "$description" ] ||
    fail "${about#"$REPO_ROOT/"} needs non-empty 'title:' and 'description:' lines"
  case "$transcript" in
  yes | no) ;;
  *) fail "${about#"$REPO_ROOT/"} needs a 'transcript: yes' or 'transcript: no' line" ;;
  esac

  "$SCRIPT_DIR/run.sh" --check --video "$stage/$name.mp4" --frame "$frames/$name.txt" "$tape"

  details=""
  if [ "$transcript" = yes ]; then
    details="<details><summary>画面のテキスト</summary><pre>$(html_escape <"$frames/$name.txt")</pre></details>"
  fi
  cards+="<article><video src=\"$name.mp4\" autoplay muted loop playsinline controls></video><h2>$title</h2><p>$description</p>$details</article>"$'\n'
done

revision="$(git -C "$REPO_ROOT" rev-parse --abbrev-ref HEAD) @ $(git -C "$REPO_ROOT" rev-parse --short HEAD) · $(date '+%Y-%m-%d %H:%M')"
CARDS="$cards" REVISION="$revision" perl -0pe 's/\@CARDS\@/$ENV{CARDS}/; s/\@REVISION\@/$ENV{REVISION}/' \
  "$SCRIPT_DIR/gallery.html" >"$stage/index.html"

mkdir -p "$GALLERY_DIR"
find "$GALLERY_DIR" -mindepth 1 -delete
cp "$stage"/* "$GALLERY_DIR"/
echo "[cli-shortcut-snapshot] published: https://reports.$(scutil --get LocalHostName 2>/dev/null || hostname -s).internal/gallery/" >&2
