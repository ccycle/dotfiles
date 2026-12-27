import { spawnSync } from "node:child_process";
import { homedir } from "node:os";
import { join } from "node:path";

const adapter = join(homedir(), ".claude", "hooks", "agent-pre-tool-use.py");

function denyReason(name, args, cwd) {
  const run = spawnSync("python3", [adapter, "opencode"], {
    input: JSON.stringify({ toolCall: { name, args }, cwd }),
    encoding: "utf8",
    timeout: 10_000,
  });
  if (run.error || run.status !== 0) {
    return `Could not check this tool call against the herdr guards (${run.error ?? `exit ${run.status}: ${run.stderr.trim()}`}).`;
  }
  return run.stdout.trim() ? JSON.parse(run.stdout).reason : undefined;
}

export default {
  id: "herdr.guards",
  async setup(context) {
    await context.tool.hook("execute.before", (event) => {
      const reason = denyReason(event.tool, event.input, context.location.directory);
      if (reason) throw new Error(reason);
    });
  },
};
