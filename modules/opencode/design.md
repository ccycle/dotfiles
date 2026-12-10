# opencode Design

## Herdr Guards Plugin

[herdr-guards.js](herdr-guards.js) is a global plugin that hands every `tool.execute.before` call to the shared herdr guard adapter (see [herdr](../herdr/design.md#top-workspace)) and throws on a deny. A throw from that hook fails the tool call before it runs (measured 2026-12-11 against opencode 1.19.5: `write` and `bash` failed with the thrown message and created nothing). It sits beside herdr's own plugin as a separate file because `herdr integration install opencode` overwrites only its own files and leaves siblings alone (measured against herdr 0.9.5). opencode's plugin scan follows symlinks, so the store link loads.

It fails closed: when the adapter is missing, exits non-zero, times out or prints something unparsable, the plugin throws.

Limitations:

- `apply_patch` names its files inside the patch text, so the adapter treats every patch as writing into the session directory. In the guarded places a patch is refused even when it only touches a temporary directory.
- MCP tools and tools added by other plugins pass unchecked.

Rejected: filtering tool names in the plugin before spawning the adapter. It would be a second copy of the adapter's tool table, and a tool missing from one copy would bypass the guard silently.
