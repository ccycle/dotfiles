import datetime
import html
import json
import os
import re
import sys
import time
import urllib.error
import urllib.request

ZOTERO = "https://api.zotero.org"
FXTWITTER = "https://api.fxtwitter.com"
TAG = "twitter-fulltext"
STATUS_URL = re.compile(r"^https?://(?:www\.|mobile\.)?(?:x|twitter)\.com/([^/?#]+)/status/(\d+)")
FX_DELAY_SECONDS = 1.0
FX_UNAVAILABLE = {(404, "NOT_FOUND"), (401, "PRIVATE_TWEET")}
ZOTERO_WRITE_BATCH = 50
LIST_TAGS = {"unordered-list-item": "ul", "ordered-list-item": "ol"}
BLOCK_TAGS = {"header-one": "h2", "header-two": "h3", "header-three": "h4", "blockquote": "blockquote", "code-block": "pre"}


def request(method, url, headers, body=None):
    req = urllib.request.Request(url, data=body, method=method, headers=headers)
    with urllib.request.urlopen(req, timeout=30) as r:
        return r.headers, r.read()


def zotero(key, method, path, body=None):
    headers = {"Zotero-API-Key": key, "Zotero-API-Version": "3"}
    data = None
    if body is not None:
        headers["Content-Type"] = "application/json"
        data = json.dumps(body).encode()
    h, raw = request(method, ZOTERO + path, headers, data)
    return h, json.loads(raw)


def zotero_all(key, path):
    sep = "&" if "?" in path else "?"
    start, out, version = 0, [], None
    while True:
        h, page = zotero(key, "GET", f"{path}{sep}limit=100&start={start}")
        version = version or h.get("Last-Modified-Version")
        out += page
        start += len(page)
        if not page or start >= int(h.get("Total-Results", "0")):
            return version, out


def fetch_post(user, status_id):
    try:
        _, raw = request("GET", f"{FXTWITTER}/{user}/status/{status_id}", {"User-Agent": "zotero-twitter-fulltext"})
    except urllib.error.HTTPError as e:
        try:
            message = json.loads(e.read()).get("message")
        except ValueError:
            raise e from None
        if (e.code, message) in FX_UNAVAILABLE:
            return None
        raise
    data = json.loads(raw)
    if data.get("code") != 200 or "tweet" not in data:
        raise RuntimeError(f"fxtwitter answered {data.get('code')} {data.get('message')}")
    return data["tweet"]


def esc(s):
    return html.escape(s, quote=True)


def paragraphs(text):
    return "".join(f"<p>{esc(line)}</p>" for line in text.split("\n") if line.strip())


def article_html(article):
    out, open_list = [f"<h1>{esc(article['title'])}</h1>"], None
    for b in article["content"]["blocks"]:
        if b["type"] == "atomic" or not b["text"].strip():
            continue
        list_tag = LIST_TAGS.get(b["type"])
        if open_list and open_list != list_tag:
            out.append(f"</{open_list}>")
            open_list = None
        if list_tag:
            if not open_list:
                out.append(f"<{list_tag}>")
                open_list = list_tag
            out.append(f"<li>{esc(b['text'])}</li>")
        else:
            tag = BLOCK_TAGS.get(b["type"], "p")
            out.append(f"<{tag}>{esc(b['text'])}</{tag}>")
    if open_list:
        out.append(f"</{open_list}>")
    return "".join(out)


def post_body(post):
    return paragraphs(post["text"]) + (article_html(post["article"]) if post.get("article") else "")


def note_html(url, post):
    a = post["author"]
    out = f'<p><a href="{esc(url)}">{esc(a["name"])} (@{esc(a["screen_name"])})</a> · {esc(post["created_at"])}</p>'
    out += post_body(post)
    q = post.get("quote")
    if q:
        out += f'<blockquote><p><a href="{esc(q["url"])}">{esc(q["author"]["name"])} (@{esc(q["author"]["screen_name"])})</a></p>{post_body(q)}</blockquote>'
    return out


def run(key, state_file):
    _, me = zotero(key, "GET", "/keys/current")
    lib = f"/users/{me['userID']}"
    saved = open(state_file).read().split() if os.path.exists(state_file) else []
    today = datetime.date.today().isoformat()
    full_pass_done = saved[1:2] == [today]
    since = saved[0] if saved and full_pass_done else "0"
    version, items = zotero_all(key, f"{lib}/items/top?since={since}")
    _, tagged = zotero_all(key, f"{lib}/items?itemType=note&tag={TAG}")
    done = {n["data"].get("parentItem") for n in tagged}
    failures, written, pending = 0, 0, []

    def flush():
        nonlocal failures, written
        _, res = zotero(key, "POST", f"{lib}/items", pending)
        for idx, err in res.get("failed", {}).items():
            print(f"{pending[int(idx)]['parentItem']}: Zotero rejected the note: {err}", file=sys.stderr)
            failures += 1
        written += len(pending) - len(res.get("failed", {}))
        pending.clear()

    for item in items:
        url = item["data"].get("url", "")
        m = STATUS_URL.match(url)
        if not m or item["key"] in done:
            continue
        try:
            post = fetch_post(*m.groups())
            note = note_html(url, post) if post else None
        except Exception as e:
            print(f"{item['key']} {url}: {type(e).__name__}: {e}", file=sys.stderr)
            failures += 1
            continue
        if note is None:
            print(f"{item['key']} {url}: deleted or private on Twitter; skipped without a note", file=sys.stderr)
            continue
        pending.append({"itemType": "note", "parentItem": item["key"], "note": note, "tags": [{"tag": TAG}]})
        if len(pending) >= ZOTERO_WRITE_BATCH:
            flush()
        time.sleep(FX_DELAY_SECONDS)
    if pending:
        flush()
    print(f"since={since} items={len(items)} notes_written={written} failures={failures} library_version={version}")
    if failures:
        return 1
    os.makedirs(os.path.dirname(state_file), exist_ok=True)
    with open(state_file + ".tmp", "w") as f:
        f.write(f"{version}\n{today}\n")
    os.replace(state_file + ".tmp", state_file)
    return 0


if __name__ == "__main__":
    if len(sys.argv) != 3:
        sys.exit(f"usage: {sys.argv[0]} <zotero-api-key-file> <state-file>")
    key_file, state = sys.argv[1:]
    sys.exit(run(open(key_file).read().strip(), state))
