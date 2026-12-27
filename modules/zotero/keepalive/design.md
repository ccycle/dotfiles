# Zotero Keepalive Design

`zot --local` reads the running Zotero desktop app, and its local mode searches the full note text where the Zotero Web API matches only a note's first line.
Installing the cask does not start the app, so a launchd agent keeps it open.
`open -W` blocks until the app quits, so `KeepAlive` relaunches it only after a real exit.
