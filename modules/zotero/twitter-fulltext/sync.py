import datetime
import gzip
import html
import http.client
import json
import os
import re
import sys
import time
import urllib.error
import urllib.request
from html.parser import HTMLParser

ZOTERO = "https://api.zotero.org"
FXTWITTER = "https://api.fxtwitter.com"
WAYBACK = "https://web.archive.org"
USER_AGENT = {"User-Agent": "zotero-twitter-fulltext"}
TAG = "twitter-fulltext"
THREAD_TAG = "twitter-fulltext-thread"
STATUS_URL = re.compile(r"^https?://(?:www\.|mobile\.)?(?:x|twitter)\.com/([^/?#]+)/status/(\d+)")
FX_DELAY_SECONDS = 1.0
WAYBACK_DELAY_SECONDS = 5.0
WAYBACK_MAX_CAPTURES = 3
WAYBACK_MIMETYPES = {"text/html", "application/json"}
ZOTERO_WRITE_BATCH = 50
ZOTERO_ATTEMPTS = 4
ZOTERO_RETRY_SECONDS = 2.0
LIST_TAGS = {"unordered-list-item": "ul", "ordered-list-item": "ol"}
BLOCK_TAGS = {"header-one": "h2", "header-two": "h3", "header-three": "h4", "blockquote": "blockquote", "code-block": "pre"}


def request(method, url, headers, body=None):
    req = urllib.request.Request(url, data=body, method=method, headers=headers)
    with urllib.request.urlopen(req, timeout=30) as r:
        return r.headers, r.read()


def zotero_request(method, url, headers, body):
    for attempt in range(1, ZOTERO_ATTEMPTS + 1):
        try:
            h, raw = request(method, url, headers, body)
            time.sleep(float(h.get("Backoff", 0)))
            return h, raw
        except (OSError, http.client.HTTPException) as e:
            answered = isinstance(e, urllib.error.HTTPError)
            permanent = answered and e.code != 429 and e.code < 500
            if method != "GET" or permanent or attempt == ZOTERO_ATTEMPTS:
                raise
            asked = answered and (e.headers.get("Retry-After") or e.headers.get("Backoff"))
            delay = float(asked) if asked else ZOTERO_RETRY_SECONDS * 2 ** (attempt - 1)
            print(f"Zotero: {type(e).__name__}: {e}; retrying in {delay:g}s", file=sys.stderr)
            time.sleep(delay)


def zotero(key, method, path, body=None):
    headers = {"Zotero-API-Key": key, "Zotero-API-Version": "3"}
    data = None
    if body is not None:
        headers["Content-Type"] = "application/json"
        data = json.dumps(body).encode()
    h, raw = zotero_request(method, ZOTERO + path, headers, data)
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


class Unavailable(Exception):
    def __init__(self, code):
        super().__init__(f"fxtwitter answered {code}")
        self.code = code


def fetch_thread(status_id):
    try:
        _, raw = request("GET", f"{FXTWITTER}/2/thread/{status_id}", USER_AGENT)
    except urllib.error.HTTPError as e:
        try:
            body = json.loads(e.read())
        except ValueError:
            raise e from None
        if e.code == 404 and isinstance(body, dict) and "thread" in body and body["thread"] is None:
            tombstone = body.get("status") or {}
            raise Unavailable(401 if tombstone.get("reason") == "private" else 404) from None
        raise
    data = json.loads(raw)
    if data.get("code") != 200 or not data.get("status") or not isinstance(data.get("thread"), list):
        raise RuntimeError(f"fxtwitter answered {data.get('code')} {data.get('message')}")
    status = data["status"]
    own = [p for p in data["thread"] if (p.get("author") or {}).get("screen_name") == status["author"]["screen_name"]]
    return status, own or [status]


class OpenGraph(HTMLParser):
    def __init__(self):
        super().__init__()
        self.og = {}

    def handle_starttag(self, tag, attrs):
        a = dict(attrs)
        if tag == "meta" and (a.get("property") or "").startswith("og:"):
            self.og[a["property"]] = a.get("content") or ""


def captured_post(mimetype, body, user, status_id):
    if mimetype == "application/json":
        doc = json.loads(body)
        data = doc.get("data") or {}
        if data.get("id") != status_id or "text" not in data:
            return None
        author = next((u for u in doc.get("includes", {}).get("users", []) if u.get("id") == data.get("author_id")), {})
        return {"text": data["text"], "created_at": data.get("created_at", ""), "author": {"name": author.get("name", user), "screen_name": author.get("username", user)}}
    page = OpenGraph()
    page.feed(body)
    text = page.og.get("og:description", "").strip("\u201c\u201d")
    if not text or not page.og.get("og:url", "").endswith(f"/status/{status_id}"):
        return None
    return {"text": text, "created_at": "", "author": {"name": page.og.get("og:title", "").removesuffix(" on Twitter") or user, "screen_name": user}}


def wayback(path):
    time.sleep(WAYBACK_DELAY_SECONDS)
    return request("GET", WAYBACK + path, USER_AGENT)[1]


def archived_note(url, user, status_id):
    raw = wayback(f"/cdx/search/cdx?url=twitter.com/{user}/status/{status_id}&output=json&fl=timestamp,original,mimetype")
    captures = [row for row in json.loads(raw)[1:] if row[2] in WAYBACK_MIMETYPES]
    for timestamp, original, mimetype in captures[:WAYBACK_MAX_CAPTURES]:
        body = wayback(f"/web/{timestamp}id_/{original}")
        if body[:2] == b"\x1f\x8b":
            body = gzip.decompress(body)
        post = captured_post(mimetype, body.decode("utf-8"), user, status_id)
        if post:
            captured = f"{timestamp[:4]}-{timestamp[4:6]}-{timestamp[6:8]}"
            source = f"{WAYBACK}/web/{timestamp}/{original}"
            return note_html(url, post, [post]) + f'<p>Recovered from the Internet Archive, captured {captured}: <a href="{esc(source)}">{esc(source)}</a></p>'
    return None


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


def post_with_quote(post):
    out = post_body(post)
    q = post.get("quote")
    if q and q.get("type") == "tombstone":
        out += f'<blockquote><p><a href="{esc(q["url"])}">{esc(q.get("message") or q.get("reason") or "unavailable")}</a></p></blockquote>'
    elif q:
        out += f'<blockquote><p><a href="{esc(q["url"])}">{esc(q["author"]["name"])} (@{esc(q["author"]["screen_name"])})</a></p>{post_body(q)}</blockquote>'
    return out


def note_html(url, status, thread):
    a = status["author"]
    date = f" · {esc(status['created_at'])}" if status["created_at"] else ""
    out = f'<p><a href="{esc(url)}">{esc(a["name"])} (@{esc(a["screen_name"])})</a>{date}</p>'
    if len(thread) == 1:
        return out + post_with_quote(status)
    for p in thread:
        out += f'<hr/><p><a href="{esc(p["url"])}">{esc(p["created_at"])}</a></p>{post_with_quote(p)}'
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
    notes = {n["data"].get("parentItem"): n for n in tagged}
    failures, written, archived, archive_errors, pending = 0, 0, 0, 0, []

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
        old = notes.get(item["key"])
        if not m or (old and THREAD_TAG in {t["tag"] for t in old["data"]["tags"]}):
            continue
        time.sleep(FX_DELAY_SECONDS)
        thread = None
        try:
            status, thread = fetch_thread(m.group(2))
            note = note_html(url, status, thread)
        except Unavailable as gone:
            note = None
            if gone.code == 404 and not old:
                try:
                    note = archived_note(url, *m.groups())
                except Exception as e:
                    print(f"{item['key']} {url}: Internet Archive: {type(e).__name__}: {e}", file=sys.stderr)
                    archive_errors += 1
            if note is None:
                print(f"{item['key']} {url}: {gone}; skipped", file=sys.stderr)
                continue
            archived += 1
        except Exception as e:
            print(f"{item['key']} {url}: {type(e).__name__}: {e}", file=sys.stderr)
            failures += 1
            continue
        new = {"itemType": "note", "parentItem": item["key"], "note": note, "tags": [{"tag": TAG}, {"tag": THREAD_TAG}]}
        if old:
            new |= {"key": old["key"], "version": old["version"]}
            if len(thread) == 1:
                new["note"] = old["data"]["note"]
        pending.append(new)
        if len(pending) >= ZOTERO_WRITE_BATCH:
            flush()
    if pending:
        flush()
    print(f"since={since} items={len(items)} notes_written={written} from_archive={archived} archive_errors={archive_errors} failures={failures} library_version={version}")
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
