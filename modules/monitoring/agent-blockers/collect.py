#!/usr/bin/env python3
import argparse
import json
import re
import subprocess
import time
from collections import Counter
from datetime import datetime
from pathlib import Path

WINDOW_SECONDS = 86400
COMMAND_NAME = re.compile(r"^[A-Za-z0-9._+-]{1,40}$")
ENV_ASSIGNMENT = re.compile(r"^[A-Za-z_][A-Za-z0-9_]*=")
ANTIGRAVITY_PERMISSION_FAILURE = re.compile(r'permission check failed for (\S+) "(.*)": (.*)', re.S)


def epoch(iso):
    return datetime.fromisoformat(iso.replace("Z", "+00:00")).timestamp()


def command_name(command_line):
    for token in (command_line or "").split():
        if ENV_ASSIGNMENT.match(token):
            continue
        name = token.rsplit("/", 1)[-1]
        return name if COMMAND_NAME.match(name) else "other"
    return ""


def recent_files(paths, cutoff):
    for path in paths:
        try:
            if path.stat().st_mtime >= cutoff:
                yield path
        except OSError:
            continue


def json_lines(path, needles):
    with path.open(errors="replace") as f:
        for line in f:
            if any(n in line for n in needles):
                try:
                    yield json.loads(line)
                except json.JSONDecodeError:
                    continue


def claude_code_events(projects_dir, cutoff, calls, blocks):
    for transcript in recent_files(Path(projects_dir).rglob("*.jsonl"), cutoff):
        uses = {}
        decisions = []
        for entry in json_lines(transcript, ('"tool_use"', '"permissionDecision"')):
            message = entry.get("message")
            content = message.get("content") if isinstance(message, dict) else None
            if not isinstance(content, list):
                continue
            if entry.get("type") == "assistant":
                for part in content:
                    if isinstance(part, dict) and part.get("type") == "tool_use":
                        uses[part.get("id")] = (part.get("name", ""), (part.get("input") or {}).get("command"))
            elif isinstance(entry.get("permissionDecision"), dict) and entry.get("timestamp"):
                if epoch(entry["timestamp"]) >= cutoff and content and isinstance(content[0], dict):
                    decisions.append((entry["permissionDecision"], content[0].get("tool_use_id")))
        for decision, tool_use_id in decisions:
            calls["claude-code"] += 1
            tool, command = uses.get(tool_use_id, ("unknown", None))
            if decision.get("decision") == "reject":
                outcome = "deny"
            elif not str(decision.get("source", "")).startswith("user"):
                continue
            elif tool == "AskUserQuestion":
                outcome = "question"
            else:
                outcome = "ask"
            reason = decision.get("reasonCode") or decision.get("reasonType") or "none"
            blocks[("claude-code", outcome, reason, tool, command_name(command))] += 1


def antigravity_events(brain_dir, cutoff, calls, blocks):
    transcripts = Path(brain_dir).glob("*/.system_generated/logs/transcript_full.jsonl")
    for transcript in recent_files(transcripts, cutoff):
        steps = []
        with transcript.open(errors="replace") as f:
            for line in f:
                try:
                    steps.append(json.loads(line))
                except json.JSONDecodeError:
                    steps.append({})
        call_at = {}
        for index, step in enumerate(steps):
            if step.get("type") != "PLANNER_RESPONSE":
                continue
            for offset, call in enumerate(step.get("tool_calls") or []):
                call_at[index + 1 + offset] = call
                if step.get("created_at") and epoch(step["created_at"]) >= cutoff:
                    calls["antigravity"] += 1
        for index, step in enumerate(steps):
            if step.get("type") != "GENERIC" or step.get("status") != "ERROR":
                continue
            if not step.get("created_at") or epoch(step["created_at"]) < cutoff:
                continue
            text = step.get("content") or ""
            if "tool call denied by pre-tool hook" in text:
                call = call_at.get(index) or {}
                tool = call.get("name", "unknown")
                command = (call.get("args") or {}).get("CommandLine")
                reason = "hook"
            else:
                match = ANTIGRAVITY_PERMISSION_FAILURE.search(text)
                if not match:
                    continue
                tool, what, why = match.groups()
                command = what if tool == "run_command" else None
                reason = "timeout" if "timed out" in why else "denied"
            blocks[("antigravity", "deny", reason, tool, command_name(command))] += 1


def herdr_agents(herdr):
    result = subprocess.run([herdr, "agent", "list"], capture_output=True, text=True, timeout=20)
    if result.returncode != 0:
        return None
    agents = json.loads(result.stdout)["result"]["agents"]
    return Counter((a.get("agent", "unknown"), a.get("agent_status", "unknown")) for a in agents)


def label(value):
    return str(value).replace("\\", "\\\\").replace('"', '\\"').replace("\n", " ")


def render(agents, calls, blocks):
    lines = [
        "# HELP herdr_up Whether herdr answered `herdr agent list` on this run.",
        "# TYPE herdr_up gauge",
        f"herdr_up {0 if agents is None else 1}",
        "# HELP herdr_agents Agent panes herdr currently tracks, by agent kind and status.",
        "# TYPE herdr_agents gauge",
    ]
    for (agent, status), n in sorted((agents or {}).items()):
        lines.append(f'herdr_agents{{agent="{label(agent)}",status="{label(status)}"}} {n}')
    lines += [
        "# HELP agent_tool_calls_24h Tool calls agents made in the last 24h.",
        "# TYPE agent_tool_calls_24h gauge",
    ]
    for harness, n in sorted(calls.items()):
        lines.append(f'agent_tool_calls_24h{{harness="{harness}"}} {n}')
    lines += [
        "# HELP agent_permission_blocks_24h Tool calls in the last 24h that waited on a human (outcome=ask) or were denied (outcome=deny).",
        "# TYPE agent_permission_blocks_24h gauge",
    ]
    for (harness, outcome, reason, tool, command), n in sorted(blocks.items()):
        lines.append(
            f'agent_permission_blocks_24h{{harness="{harness}",outcome="{outcome}",reason="{label(reason)}",'
            f'tool="{label(tool)}",command="{label(command)}"}} {n}'
        )
    return "\n".join(lines) + "\n"


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--herdr", required=True)
    ap.add_argument("--claude-projects-dir", required=True)
    ap.add_argument("--antigravity-brain-dir", required=True)
    ap.add_argument("--out", required=True)
    args = ap.parse_args()

    cutoff = time.time() - WINDOW_SECONDS
    calls, blocks = Counter(), Counter()
    claude_code_events(args.claude_projects_dir, cutoff, calls, blocks)
    antigravity_events(args.antigravity_brain_dir, cutoff, calls, blocks)
    text = render(herdr_agents(args.herdr), calls, blocks)
    tmp = Path(args.out + ".tmp")
    tmp.write_text(text)
    tmp.rename(args.out)


if __name__ == "__main__":
    main()
