import { spawnSync } from "node:child_process";

function denyReason(name, args, cwd) {
  const run = spawnSync("agent-pre-tool-use", ["pi"], {
    input: JSON.stringify({ toolCall: { name, args }, cwd }),
    encoding: "utf8",
    timeout: 10_000,
  });
  if (run.error || run.status !== 0) {
    return `Could not check this tool call against the herdr guards (${run.error ?? `exit ${run.status}: ${run.stderr.trim()}`}).`;
  }
  return run.stdout.trim() ? JSON.parse(run.stdout).reason : undefined;
}

export default function herdrGuards(pi) {
  pi.on("tool_call", (event, ctx) => {
    const reason = denyReason(event.toolName, event.input, ctx.cwd);
    if (reason) return { block: true, reason };
  });
}
