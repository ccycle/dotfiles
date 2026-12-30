#!/usr/bin/env bash
set -euo pipefail

here="$(cd "$(dirname "$0")" && pwd)"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT

exec python3 -I - "$here" "$work" <<'EOF'
import gzip, io, json, os, sys, urllib.error

here, work = sys.argv[1:]
sys.path.insert(0, here)
import sync

sync.FX_DELAY_SECONDS = 0
sync.WAYBACK_DELAY_SECONDS = 0
sync.ZOTERO_WRITE_BATCH = 1
fixture = lambda name: open(os.path.join(here, "fixtures", name), "rb").read()
LIB = "https://api.zotero.org/users/12345"
FX = "https://api.fxtwitter.com/2/thread/"
FAILING_POST = FX + "2135389902690787621"
DELETED_POST = FX + "2123235703677174007"
DELETED_AFTER_NOTE = FX + "1111111111111111111"
ARCHIVED_POSTS = {"wint7": "1443881410834558982", "ken5scal": "1794896303153094693", "voluntas": "1633672429490020352"}
PRIVATE_POSTS = {FX + "1798272112165302745", FX + "2100419470397153346"}
THREADS = {
    FX + "2051081853738828257": "fxtwitter-thread-article.json",
    FX + "2077677183783551034": "fxtwitter-thread-multi.json",
    FX + "2081141378051125586": "fxtwitter-thread-mid.json",
    FX + "20": "fxtwitter-thread-single.json",
}
CDX = "https://web.archive.org/cdx/search/cdx?url=twitter.com/"


def fake_api(fx_down, archive_down=False):
    posts, fetched, calls, sinces, archive = [], [], [], [], []

    def request(method, url, headers, body=None):
        assert headers.get("Zotero-API-Key", "test-key") == "test-key", headers
        if method == "POST":
            assert url == f"{LIB}/items", url
            posts.extend(json.loads(body))
            calls.append("POST")
            return {}, json.dumps({"successful": {}, "failed": {}}).encode()
        if url == "https://api.zotero.org/keys/current":
            return {}, b'{"userID": 12345}'
        if url.startswith(f"{LIB}/items/top?since="):
            sinces.append(url.split("since=")[1].split("&")[0])
            items = json.loads(fixture("zotero-items-top.json"))
            return {"Last-Modified-Version": "4500", "Total-Results": str(len(items))}, json.dumps(items).encode()
        if url.startswith(f"{LIB}/items?itemType=note&tag=twitter-fulltext"):
            notes = fixture("zotero-notes-tagged.json")
            return {"Last-Modified-Version": "4500", "Total-Results": str(len(json.loads(notes)))}, notes
        if url.startswith("https://api.fxtwitter.com/"):
            fetched.append(url)
            calls.append("fx")
            if url == FAILING_POST and fx_down:
                raise urllib.error.HTTPError(url, 404, "Not Found", {}, io.BytesIO(b"<html>route gone</html>"))
            if url in PRIVATE_POSTS:
                raise urllib.error.HTTPError(url, 404, "Not Found", {}, io.BytesIO(fixture("fxtwitter-thread-private.json")))
            if url in (DELETED_POST, DELETED_AFTER_NOTE) or url[len(FX):] in ARCHIVED_POSTS.values():
                raise urllib.error.HTTPError(url, 404, "Not Found", {}, io.BytesIO(fixture("fxtwitter-thread-not-found.json")))
            if url == FX + "2051081853738828257" and fx_down:
                malformed = json.loads(fixture("fxtwitter-thread-article.json"))
                del malformed["status"]["author"]
                return {}, json.dumps(malformed).encode()
            return {}, fixture(THREADS.get(url, "fxtwitter-thread-note-tweet.json"))
        if url.startswith("https://web.archive.org/"):
            archive.append(url)
            if archive_down:
                raise urllib.error.HTTPError(url, 503, "Service Unavailable", {}, io.BytesIO(b"<html>Temporarily Offline</html>"))
            if url.startswith(CDX):
                user = url[len(CDX):].split("/")[0]
                if user == "tom_jerry1088":
                    return {}, b'[["timestamp","original","mimetype"],["20250101000000","https://twitter.com/tom_jerry1088/status/2123235703677174007","text/html"]]'
                return {}, fixture(f"wayback-cdx-{user}.json") if user in ARCHIVED_POSTS else b"[]"
            if url == "https://web.archive.org/web/20250101000000id_/https://twitter.com/tom_jerry1088/status/2123235703677174007":
                return {}, fixture("wayback-wint7.html")
            if url == "https://web.archive.org/web/20211001101218id_/https://twitter.com/wint7/status/1443881410834558982":
                return {}, fixture("wayback-wint7.html")
            if url == "https://web.archive.org/web/20240527010000id_/https://twitter.com/ken5scal/status/1794896303153094693":
                return {}, fixture("wayback-ken5scal.json")
            if url == "https://web.archive.org/web/20230326043824id_/https://twitter.com/voluntas/status/1633672429490020352":
                return {}, gzip.compress(fixture("wayback-voluntas.html"))
        raise AssertionError(f"unexpected request {method} {url}")

    sync.request = request
    return posts, fetched, calls, sinces, archive


failures = 0


def check(name, cond):
    global failures
    print(("ok   " if cond else "FAIL ") + name)
    failures += 0 if cond else 1


state = os.path.join(work, "state", "version")

posts, fetched, calls, sinces, archive = fake_api(fx_down=True)
rc = sync.run("test-key", state)
by_parent = {n["parentItem"]: n for n in posts}
check("fxtwitter failure exits non-zero", rc == 1)
check("fxtwitter failure leaves the item untouched", "CVRG5NFJ" not in by_parent)
check("failed run does not advance the library version", not os.path.exists(state))
check("new Twitter item gets a note tagged as done with its thread", "TR333HK2" in by_parent and by_parent["TR333HK2"]["tags"] == [{"tag": "twitter-fulltext"}, {"tag": "twitter-fulltext-thread"}] and "key" not in by_parent["TR333HK2"])
note = by_parent.get("TR333HK2", {}).get("note", "")
check("note carries the full post text beyond the stored title", "最大でも以下の5つしか与えない" in note and len(note) > 600)
check("note carries author, date and post URL", "(@cu30rry_)" in note and "Dec 22" in note and 'href="https://x.com/cu30rry_/status/2135322203365220688"' in note)
check("note carries the quoted post", "<blockquote>" in note and "ClaudeDevs" in note)
check("malformed post fails only its own item", "9N97JXK4" not in by_parent)
check("notes are written while fetching, not only at the end", "POST" in calls and calls.index("POST") < len(calls) - 1 - calls[::-1].index("fx"))
check("item whose note already has the thread is skipped", "QR8Z3ZZC" not in by_parent and not any(u.endswith("/2135821781680509089") for u in fetched))
check("only the thread endpoint is called, once per item", all(u.startswith(FX) for u in fetched) and len(fetched) == len(set(fetched)))
mz = by_parent.get("MZTHRD01", {})
check("backfill updates the existing note in place", mz.get("key") == "NOTEMZTH" and mz.get("version") == 4400 and mz.get("tags") == [{"tag": "twitter-fulltext"}, {"tag": "twitter-fulltext-thread"}])
thread_ids = [p["id"] for p in json.loads(fixture("fxtwitter-thread-multi.json"))["thread"]]
links = [mz.get("note", "").find(f'<hr/><p><a href="https://x.com/mizchi/status/{i}"') for i in thread_ids]
check("backfilled note carries every thread post in order, each with its link", min(links) > 0 and links == sorted(links))
mid = by_parent.get("HKMID001", {}).get("note", "")
check("mid-thread save includes the earlier and later posts", 0 < mid.find('<hr/><p><a href="https://x.com/himkt/status/2080638814746517828') < mid.find('<hr/><p><a href="https://x.com/himkt/status/2081141378051125586') < mid.find('<hr/><p><a href="https://x.com/himkt/status/2081149343994904743'))
jack = by_parent.get("JACK0020", {})
check("single-post backfill only adds the marker tag", jack.get("key") == "NOTEJACK" and jack.get("note") == "<p>jack note from before threads</p>" and {"tag": "twitter-fulltext-thread"} in jack.get("tags", []))
check("backfill of a post deleted since its note keeps the note and skips the archive", DELETED_AFTER_NOTE in fetched and "OLDGONE1" not in by_parent and not any("gone_user" in u for u in archive))
check("v2 private tombstone gets no note and no archive lookup", "PRIV0001" not in by_parent and not any("2100419470397153346" in u for u in archive))
check("non-Twitter item is ignored", "5HA9VBMH" not in by_parent)
check("deleted post whose capture shows another post gets no note", "EQNAP9GD" not in by_parent and any("tom_jerry1088" in u for u in archive))
wint7 = by_parent.get("RXHPFNQ7", {}).get("note", "")
check("deleted post is recovered from an archived page", "確かにIOを値として扱えると関数型プログラミングっぽい #func_party</p>" in wint7 and "(@wint7)" in wint7 and "captured 2021-10-01" in wint7 and by_parent["RXHPFNQ7"]["tags"] == [{"tag": "twitter-fulltext"}, {"tag": "twitter-fulltext-thread"}])
ken = by_parent.get("NIFKA9JA", {}).get("note", "")
check("deleted post is recovered from an archived API answer", "Postmanが５月にクラウドオンリーに移行した" in ken and "(@ken5scal)" in ken and "2024-05-27T01:00:00.000Z" in ken)
check("gzip-encoded archived page is decoded", "ラーメン代稼ぎ" in by_parent.get("AW5IXMTF", {}).get("note", ""))
check("private post is not looked up in the Internet Archive", "G2JAN33C" not in by_parent and not any("sadnessOjisan" in u for u in archive))

posts, fetched, calls, sinces, archive = fake_api(fx_down=False, archive_down=True)
rc = sync.run("test-key", state)
check("rerun after recovery exits 0 although a post stays deleted", rc == 0 and "EQNAP9GD" not in {n["parentItem"] for n in posts})
check("an Internet Archive outage leaves deleted posts without a note and does not fail the run", rc == 0 and archive and "RXHPFNQ7" not in {n["parentItem"] for n in posts})
article = next((n["note"] for n in posts if n["parentItem"] == "9N97JXK4"), "")
check("Twitter article body is rendered", "<h1>機能追加と機能削除の非対称性</h1>" in article and "<ul><li>" in article)
check("rerun writes the state file", os.path.exists(state) and open(state).read().split()[0] == "4500")

posts, fetched, calls, sinces, archive = fake_api(fx_down=False)
sync.run("test-key", state)
check("a later run the same day is incremental", sinces == ["4500"])

open(state, "w").write("4500\n2000-01-01\n")
posts, fetched, calls, sinces, archive = fake_api(fx_down=False)
sync.run("test-key", state)
check("the first run of a day retries every item without a note", sinces == ["0"] and DELETED_POST in fetched)

tombstone = json.loads(fixture("fxtwitter-post-tombstone-quote.json"))
try:
    quoted = sync.post_with_quote(tombstone)
except Exception as e:
    quoted = f"{type(e).__name__}: {e}"
check("post quoting a private or deleted post keeps a link to the quote", '<blockquote><p><a href="https://x.com/i/status/2125268239433482665">' in quoted and "private" in quoted)

sync.request = lambda method, url, headers, body=None: ({}, fixture("fxtwitter-thread-tombstone.json"))
try:
    status, thread = sync.fetch_thread("2041139541202047468")
    kept = [p["id"] for p in thread]
except Exception as e:
    kept = f"{type(e).__name__}: {e}"
check("deleted post inside a thread is left out of the note", kept == ["2041139541202047468"])

slept = []
sync.time.sleep = slept.append


def zotero_answers(method, *answers):
    queue, calls = list(answers), []
    slept.clear()

    def request(*args):
        calls.append(args)
        answer = queue.pop(0) if len(queue) > 1 else queue[0]
        if isinstance(answer, Exception):
            raise answer
        return answer

    sync.request = request
    try:
        result = sync.zotero("test-key", method, "/items", None if method == "GET" else [])[1]
    except Exception as e:
        result = type(e)
    return result, len(calls)


def status(code, headers={}):
    return urllib.error.HTTPError("https://api.zotero.org/items", code, "error", headers, None)


ok = ({}, b"[1]")
check("a 502 followed by success returns the answer", zotero_answers("GET", status(502), ok) == ([1], 2))
check("a persistent 502 raises after a bounded number of attempts", zotero_answers("GET", status(502)) == (urllib.error.HTTPError, 4) and slept == [2, 4, 8])
check("timeouts and connection errors are retried", zotero_answers("GET", TimeoutError(), urllib.error.URLError("refused"), ok) == ([1], 3))
check("429 waits as long as Retry-After asks", zotero_answers("GET", status(429, {"Retry-After": "7"}), ok) == ([1], 2) and 7 in slept)
check("Backoff on a successful answer is honored", zotero_answers("GET", ({"Backoff": "9"}, b"[1]")) == ([1], 1) and slept == [9])
check("a 4xx other than 429 is not retried", zotero_answers("GET", status(403), ok) == (urllib.error.HTTPError, 1))
check("a write is never retried", zotero_answers("POST", status(502), ok) == (urllib.error.HTTPError, 1))

sys.exit(failures)
EOF
