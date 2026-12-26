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
FAILING_POST = "https://api.fxtwitter.com/rS_alonewolf/status/2135389902690787621"
DELETED_POST = "https://api.fxtwitter.com/tom_jerry1088/status/2123235703677174007"
ARCHIVED_POSTS = {"wint7": "1443881410834558982", "ken5scal": "1794896303153094693", "voluntas": "1633672429490020352"}
PRIVATE_POST = "https://api.fxtwitter.com/sadnessOjisan/status/1798272112165302745"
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
            return {"Last-Modified-Version": "4500", "Total-Results": "1"}, fixture("zotero-notes-tagged.json")
        if url.startswith("https://api.fxtwitter.com/"):
            fetched.append(url)
            calls.append("fx")
            if url == FAILING_POST and fx_down:
                raise urllib.error.HTTPError(url, 404, "Not Found", {}, io.BytesIO(b"<html>route gone</html>"))
            if url == PRIVATE_POST:
                raise urllib.error.HTTPError(url, 401, "Unauthorized", {}, io.BytesIO(b'{"code":401,"message":"PRIVATE_TWEET","tweet":null}'))
            if url == DELETED_POST or any(f"/{u}/status/{i}" in url for u, i in ARCHIVED_POSTS.items()):
                raise urllib.error.HTTPError(url, 404, "Not Found", {}, io.BytesIO(fixture("fxtwitter-not-found.json")))
            if url.endswith("/ryuzee/status/2051081853738828257"):
                if fx_down:
                    malformed = json.loads(fixture("fxtwitter-article.json"))
                    del malformed["tweet"]["author"]
                    return {}, json.dumps(malformed).encode()
                return {}, fixture("fxtwitter-article.json")
            return {}, fixture("fxtwitter-note-tweet.json")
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
check("new Twitter item gets a tagged note", "TR333HK2" in by_parent and by_parent["TR333HK2"]["tags"] == [{"tag": "twitter-fulltext"}])
note = by_parent.get("TR333HK2", {}).get("note", "")
check("note carries the full post text beyond the stored title", "最大でも以下の5つしか与えない" in note and len(note) > 600)
check("note carries author, date and post URL", "(@cu30rry_)" in note and "Dec 22" in note and 'href="https://x.com/cu30rry_/status/2135322203365220688"' in note)
check("note carries the quoted post", "<blockquote>" in note and "ClaudeDevs" in note)
check("malformed post fails only its own item", "9N97JXK4" not in by_parent)
check("notes are written while fetching, not only at the end", "POST" in calls and calls.index("POST") < len(calls) - 1 - calls[::-1].index("fx"))
check("item with an existing tagged note is skipped", "QR8Z3ZZC" not in by_parent and not any("bcherny" in u for u in fetched))
check("non-Twitter item is ignored", "5HA9VBMH" not in by_parent)
check("deleted post whose capture shows another post gets no note", "EQNAP9GD" not in by_parent and any("tom_jerry1088" in u for u in archive))
wint7 = by_parent.get("RXHPFNQ7", {}).get("note", "")
check("deleted post is recovered from an archived page", "確かにIOを値として扱えると関数型プログラミングっぽい #func_party</p>" in wint7 and "(@wint7)" in wint7 and "captured 2021-10-01" in wint7 and by_parent["RXHPFNQ7"]["tags"] == [{"tag": "twitter-fulltext"}])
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
check("the first run of a day retries every item without a note", sinces == ["0"] and any("tom_jerry1088" in u for u in fetched))

sys.exit(failures)
EOF
