# opencode Design

## Herdr Guards Plugin

[herdr-guards.js](herdr-guards.js) is a global plugin that hands every `execute.before` tool call to the shared herdr guard adapter (see [herdr](../herdr/design.md#top-workspace)) and throws on a deny. A throw from that hook fails the tool call before it runs. It sits beside herdr's own plugin as a separate file because `herdr integration install opencode` overwrites only its own files and leaves siblings alone (measured against herdr 0.9.5). opencode's plugin scan follows symlinks, so the store link loads.

It fails closed: when the adapter is missing, exits non-zero, times out or prints something unparsable, the plugin throws.

Limitations:

- `patch` names its files inside the patch text, so the adapter treats every patch as writing into the session directory. In the guarded places a patch is refused even when it only touches a temporary directory.
- MCP tools and tools added by other plugins pass unchecked.

Rejected: filtering tool names in the plugin before spawning the adapter. It would be a second copy of the adapter's tool table, and a tool missing from one copy would bypass the guard silently.

The guard reads the pane's `HERDR_*` variables from the process it runs in. opencode 2.x runs tools in one background server shared by every client, which carries the environment of whichever client started it, so the [opencode wrapper](../nodejs/node-tools/opencode.sh) gives each TUI, `run` and `mini` invocation a private server with `--standalone`. A session driven through the shared server (the desktop or web app, `opencode serve`, or the unwrapped binary) is not covered.

The wrapper also turns the TUI's `--model` into `OPENCODE_CONFIG_CONTENT`, because 2.x dropped the flag from the root command while `herdr agent start` can pass arguments but no environment.

## Memory

The memory files reach the model through opencode's own `instructions` list. Rejected: `@zhafron/opencode-memory-md`, whose latest release (1.2.0) is a 1.x plugin that 2.x refuses to load; adapting it would mean installing its embedding stack into node-tools. Its `memory` tool (daily logs, search) is gone until a 2.x release exists; the daily logs already written stay in `~/.config/opencode/memory/daily/`.
