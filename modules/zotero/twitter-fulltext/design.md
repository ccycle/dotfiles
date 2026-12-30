# Zotero Twitter Full-Text Design

## Purpose

Twitter posts saved to Zotero from the iOS app or the web library arrive as items with a title cut near 280 characters and no children, so long posts, Twitter articles, and the rest of a self-thread cannot be found by their full text. This job adds the full text, together with every post of the author's own thread around the saved post, as a child note, server-side, so nothing changes in how the user saves posts.

## Non-Goals

- Archiving images, video, or the page layout of a post.
- Keeping a note in step with later edits or deletion of the post: a post gets one note, written once (and rewritten once by the thread backfill). Replies the author adds to the thread after the note was written are not captured.
- Replies by other people in the conversation.
- Posts saved without an `x.com` or `twitter.com` status URL.

## Why This Structure

- The text goes into a child note, not an HTML snapshot attachment. Every Zotero client, the iOS app included, searches note text; attachment full text is indexed only by the desktop app, and attachment files count against the storage quota.
- A tag on the note marks the job's own work. Whether an item is done is one tag query per run, so reruns and the backfill stay idempotent.
- The post and its thread come from one fxtwitter call, `/2/thread/<id>`, so adding threads did not add requests and the per-request delay still bounds the rate. Only posts by the saved post's author are kept; in every probed response the thread held nothing else, so the filter is a guard, not a feature.
- A second tag, `twitter-fulltext-thread`, marks a note that needs no thread pass: one written from the thread endpoint, or one recovered from the Internet Archive, which has no thread to add. Notes written before threads carry only the first tag, so the backfill is the same tag query as the rest of the job, survives being cut off mid-run, and needs no parsing of note HTML. A version marker inside the note text was rejected: it would need every note's body read and parsed to decide what is left, and the user can edit it away. A backfilled note is updated in place (same note key, guarded by its version) so an item never ends up with two notes; when the thread is only the post itself, only the tag is added and the text is left as it was.
- The backfill needs each item's URL, which only the item listing carries, so it runs inside the daily pass from library version 0. With about 5500 old notes at one request a second it takes about an hour and a half; if it fails part way, the notes already written keep their tag and the next run, again from version 0 because the state did not advance, continues with the rest. A post fxtwitter calls deleted or private during the backfill keeps its existing note and is not looked up in the Internet Archive, since its note already holds the text; it costs one request in each daily pass until fxtwitter serves it again.
- The job polls the Web API with `since=<library version>` on a launchd schedule instead of listening on the streaming API. Nothing has to stay resident, a missed run just catches up on the next one, and the first run with no saved version is the backfill.
- The saved library version advances only when a run has no failures, so a failed item is retried on every run until it succeeds or is marked done.
- Zotero reads are retried a few times on transient errors, so that one bad answer does not raise the alert, while an outage that outlasts the retries still does. Writes are not retried, because a lost answer does not say whether the note was created. `Zotero-Write-Token` was rejected: the server stores a token only once a request has succeeded, so it does not clearly cover a retry that overtakes a slow first attempt. A failed write therefore raises the alert, and the next run lists the existing notes before writing again.
- Failures are exit codes. A non-zero exit of a launchd job this repo defines already raises the `LaunchdJobFailed` alert, so the job adds no metric of its own; the log names the item and the reason.
- The userID comes from the API key itself, so the key is the only per-user input.

## Rejected Alternatives

- **The Zotero local API (port 23119)**: it is read-only.
- **`cdn.syndication.twimg.com`**: it returned no text for these posts.
- **A SingleFile snapshot workflow on the phone**: manual per post, and the iOS app cannot save snapshots (zotero-ios issue #597).

## Constraints

- The text comes from fxtwitter (`api.fxtwitter.com`), an unauthenticated third-party service that scrapes Twitter. It can disappear, be rate-limited, or change its JSON shape without notice. Any of these makes every new Twitter item fail: the job exits non-zero, the alert fires, the items stay without notes, and they are filled in once fxtwitter works again. fxtwitter answering that a post is deleted or private (HTTP 404 with a JSON body whose `thread` is null; a private post also carries a `tombstone` status with reason `private`) is not a failure, so a post that is really gone does not keep the alert firing. That answer is not trustworthy either: during the first backfill fxtwitter answered 404 or 401 for posts it served normally minutes later. So such a post is skipped without a note and retried by the first run of each day, which polls from library version 0; items that already have a note cost no request in that pass. Only that explicit answer is exempt; any other error, including a 404 without that body (an unknown route answers `{"code":404,"message":"Not found"}`), still fails the run.
- The `/2/thread` endpoint has no official documentation; its shape (`status`, `thread`, `author`, `code`) and field names are taken from the responses recorded in [fixtures](fixtures).
- A post fxtwitter calls deleted is looked up in the Internet Archive's Wayback Machine, and a capture of its page or of an API answer for it becomes the note, with a line naming the capture. Because fxtwitter's deleted answer is sometimes false, a post that still exists can get its note from an older capture; that is accepted, since a post's text rarely changes. A post fxtwitter calls private is not looked up: it still exists, and its author chose to hide it. Only captures under `twitter.com` are queried, because every capture found in a sample of deleted posts was under that host.
- The Archive answers 503 to lookups two seconds apart and has outages, so lookups are spaced, and an Archive error leaves the item without a note for the next daily pass instead of failing the run: an Archive outage must not hold back the library version or keep the alert firing. A deleted post without a capture is looked up again in every daily pass.
- Whether fxtwitter returns the complete text of every long post was only spot-checked against posts whose stored title was shorter.
- The Web API key needs write access to the user's library and lives in sops, separate from the agents' Bitwarden Secrets Manager projects.
