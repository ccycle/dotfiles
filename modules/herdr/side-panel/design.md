# herdr side panel

## Problem

While reviewing a PR, preview, or report in Chrome, the user wants to talk to the agent of the herdr workspace that page belongs to without hunting for its terminal window.

## Design

A Manifest V3 extension shows a side panel whose only content is an iframe of a loopback [ttyd](https://github.com/tsl0922/ttyd).
The panel passes the active tab's URL as ttyd's `?arg=`, and ttyd runs [herdr-side.sh](herdr-side.sh) with it as `argv[1]`.
herdr-side looks the URL up in herdr-attachments, and attaches to that workspace's agent with `herdr agent attach`, which runs as a second client and does not move the main client's focus.
When the URL is not attached to a live workspace, or that workspace has no agent, it falls back to a chooser over every agent, so the panel is still useful on any page.

The workspace link collection kept by herdr-attachments is the only mapping from page to workspace; this module adds no mapping of its own.

## Decisions and trade-offs

- **Loopback ttyd instead of Native Messaging.** ttyd gives a full terminal (colors, fzf, the agent's TUI) for no extension code beyond an iframe.
  The cost is an open loopback port: any local process, or a page that guesses the port, can load it.
  `--check-origin` stops other origins from opening the websocket, so a foreign page can frame the terminal but cannot drive it.
  If an open port becomes unacceptable, the upgrade path is Native Messaging, where Chrome starts the host itself and no port exists.
- **The panel reloads on every URL change of the active tab**, including moving between sub-pages of the same PR.
  This drops the attach session and anything typed but not sent; it keeps the panel stateless instead of asking herdr which workspace a URL maps to before deciding to reload.
- **Attach by pane id, not agent name**: an agent can have a null name (seen for one started with `herdr pane run`).
- **The extension is copied, not linked**, into a fixed directory under `~/.local/share` at activation, so the "Load unpacked" path is a stable directory of plain files with the port written into `config.js`.

## Rejected alternatives

- **Framing the web app itself in a side panel**: GitHub and Grafana send `x-frame-options: deny`, and Forgejo sends `SAMEORIGIN`.
- **Window management** (AeroSpace, a dedicated Chrome window per workspace): too much moving machinery for the problem.

## Manual step

Unpacked extensions cannot be installed declaratively.
Once per Chrome profile: open `chrome://extensions`, turn on Developer mode, choose "Load unpacked", and pick `~/.local/share/herdr-side-panel/extension`.
After a rebuild that changes the extension's files, press the reload button on its card.

## Known unknowns

- Japanese input through an IME in the panel's terminal is untested.
