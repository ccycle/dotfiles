# Zotero Twitter Full-Text Design

## Purpose

Twitter posts saved to Zotero from the iOS app or the web library arrive as items with a title cut near 280 characters and no children, so long posts and Twitter articles cannot be found by their full text. This job adds the full text as a child note, server-side, so nothing changes in how the user saves posts.

## Non-Goals

- Archiving images, video, or the page layout of a post.
- Keeping a note in step with later edits or deletion of the post: a post gets one note, once.
- Posts saved without an `x.com` or `twitter.com` status URL.

## Why This Structure

- The text goes into a child note, not an HTML snapshot attachment. Every Zotero client, the iOS app included, searches note text; attachment full text is indexed only by the desktop app, and attachment files count against the storage quota.
- A tag on the note marks the job's own work. Whether an item is done is one tag query per run, so reruns and the backfill stay idempotent.
- The job polls the Web API with `since=<library version>` on a launchd schedule instead of listening on the streaming API. Nothing has to stay resident, a missed run just catches up on the next one, and the first run with no saved version is the backfill.
- The saved library version advances only when a run has no failures, so a failed item is retried on every run until it succeeds or is marked done.
- Failures are exit codes. A non-zero exit of a launchd job this repo defines already raises the `LaunchdJobFailed` alert, so the job adds no metric of its own; the log names the item and the reason.
- The userID comes from the API key itself, so the key is the only per-user input.

## Rejected Alternatives

- **The Zotero local API (port 23119)**: it is read-only.
- **`cdn.syndication.twimg.com`**: it returned no text for these posts.
- **A SingleFile snapshot workflow on the phone**: manual per post, and the iOS app cannot save snapshots (zotero-ios issue #597).

## Constraints

- The text comes from fxtwitter (`api.fxtwitter.com`), an unauthenticated third-party service that scrapes Twitter. It can disappear, be rate-limited, or change its JSON shape without notice. Any of these makes every new Twitter item fail: the job exits non-zero, the alert fires, the items stay without notes, and they are filled in once fxtwitter works again. fxtwitter answering that a post is deleted or private is not a failure, so a post that is really gone does not keep the alert firing. That answer is not trustworthy either: during the first backfill fxtwitter answered 404 or 401 for posts it served normally minutes later. So such a post is skipped without a note and retried by the first run of each day, which polls from library version 0; items that already have a note cost no request in that pass. Only that explicit answer is exempt; any other error, including a bare 404, still fails the run.
- A post fxtwitter calls deleted is looked up in the Internet Archive's Wayback Machine, and a capture of its page or of an API answer for it becomes the note, with a line naming the capture. Because fxtwitter's deleted answer is sometimes false, a post that still exists can get its note from an older capture; that is accepted, since a post's text rarely changes. A post fxtwitter calls private is not looked up: it still exists, and its author chose to hide it. Only captures under `twitter.com` are queried, because every capture found in a sample of deleted posts was under that host.
- The Archive answers 503 to lookups two seconds apart and has outages, so lookups are spaced, and an Archive error leaves the item without a note for the next daily pass instead of failing the run: an Archive outage must not hold back the library version or keep the alert firing. A deleted post without a capture is looked up again in every daily pass.
- Whether fxtwitter returns the complete text of every long post was only spot-checked against posts whose stored title was shorter.
- The Web API key needs write access to the user's library and lives in sops: a launchd job cannot use the bws-agent path because that needs an unlocked rbw.
