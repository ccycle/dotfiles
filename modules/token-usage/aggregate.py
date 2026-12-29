#!/usr/bin/env python3
import argparse
import json
import re
import sqlite3
import subprocess
import time
from datetime import datetime
from pathlib import Path

RETENTION_DAYS = 30
TOKEN_TYPES = ("input", "output", "cache_write", "cache_read")
AGY_EFFORT_SUFFIX = re.compile(r"-(low|medium|high|xhigh)$")
OPENCODE_RATE_LIMIT = re.compile(r"rate[ _]limit", re.IGNORECASE)
OPENCODE_RATE_LIMIT_COOLDOWN_SECONDS = 3600


def zero_tokens():
    return dict.fromkeys(TOKEN_TYPES, 0)


def read_jsonl(path):
    with path.open() as f:
        for line in f:
            try:
                yield json.loads(line)
            except json.JSONDecodeError:
                continue


def recent_files(pattern_root, pattern, cutoff_ts):
    root = Path(pattern_root)
    if not root.is_dir():
        return
    for path in root.glob(pattern):
        try:
            if path.stat().st_mtime >= cutoff_ts:
                yield path
        except OSError:
            continue


def opencode_usage(db_path, cutoff_ts):
    if not Path(db_path).exists():
        return
    conn = sqlite3.connect(f"file:{db_path}?mode=ro", uri=True)
    try:
        migrated = conn.execute("SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'session_v2'").fetchone()
        table = "session_v2" if migrated else "session"
        rows = conn.execute(
            "SELECT id, model, tokens_input, tokens_output, "
            "tokens_cache_read, tokens_cache_write "
            f"FROM {table} WHERE model IS NOT NULL AND time_updated >= ?",
            (int(cutoff_ts * 1000),),
        ).fetchall()
    finally:
        conn.close()
    for session_id, model_json, ti, to, tcr, tcw in rows:
        try:
            model = json.loads(model_json)
        except (json.JSONDecodeError, TypeError):
            continue
        tokens = {"input": ti or 0, "output": to or 0, "cache_read": tcr or 0, "cache_write": tcw or 0}
        yield session_id, model.get("id", "unknown"), tokens


def opencode_rate_limits(db_path, now):
    if not Path(db_path).exists():
        return
    conn = sqlite3.connect(f"file:{db_path}?mode=ro", uri=True)
    try:
        if not conn.execute("SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'session_message'").fetchone():
            return
        rows = conn.execute(
            "SELECT json_extract(data, '$.model.providerID'), json_extract(data, '$.model.id'), "
            "json_extract(data, '$.error.message'), time_created FROM session_message "
            "WHERE type = 'assistant' AND json_extract(data, '$.error.type') = 'provider.error' AND time_created >= ?",
            (int((now - OPENCODE_RATE_LIMIT_COOLDOWN_SECONDS) * 1000),),
        ).fetchall()
    finally:
        conn.close()
    latest = {}
    for provider, model, message, created_ms in rows:
        if provider and model and OPENCODE_RATE_LIMIT.search(message or ""):
            key = f"{provider}/{model}"
            latest[key] = max(latest.get(key, 0), created_ms / 1000)
    for group, limited_at in latest.items():
        yield group, limited_at + OPENCODE_RATE_LIMIT_COOLDOWN_SECONDS


def pi_usage(sessions_dir, cutoff_ts):
    for path in recent_files(sessions_dir, "*/*.jsonl", cutoff_ts):
        session_id = path.stem
        totals = {}
        for entry in read_jsonl(path):
            if entry.get("type") == "session":
                session_id = entry.get("id", session_id)
            msg = entry.get("message")
            if not isinstance(msg, dict) or not msg.get("usage") or not msg.get("model"):
                continue
            u = msg["usage"]
            t = totals.setdefault(msg["model"], zero_tokens())
            t["input"] += u.get("input", 0)
            t["output"] += u.get("output", 0)
            t["cache_read"] += u.get("cacheRead", 0)
            t["cache_write"] += u.get("cacheWrite", 0)
        for model, t in totals.items():
            yield session_id, model, t


def agy_usage(brain_dir, cutoff_ts):
    for path in recent_files(brain_dir, "*/.system_generated/logs/transcript.jsonl", cutoff_ts):
        totals = {}
        for entry in read_jsonl(path):
            if not isinstance(entry, dict) or not entry.get("model") or "input_tokens" not in entry:
                continue
            t = totals.setdefault(AGY_EFFORT_SUFFIX.sub("", entry["model"]), zero_tokens())
            t["input"] += entry.get("input_tokens") or 0
            t["output"] += entry.get("output_tokens") or 0
            t["cache_read"] += entry.get("cache_read_tokens") or 0
        for model, tokens in totals.items():
            yield path.parents[2].name, model, tokens


def agy_quota(agy):
    out = subprocess.run(
        [agy, "usage", "--json"], capture_output=True, text=True, check=True, timeout=120
    ).stdout
    for group in json.loads(out)["command"]["data"]["groups"]:
        for bucket in group["buckets"]:
            group_id, window = bucket["id"].rsplit("-", 1)
            reset = bucket.get("reset_time")
            yield group_id, window, bucket["remaining_fraction"], (
                datetime.fromisoformat(reset).timestamp() if reset else None
            )


def write_atomic(path, text):
    tmp = path + ".tmp"
    Path(tmp).write_text(text)
    Path(tmp).rename(path)


def prom_escape(s):
    return s.replace("\\", "\\\\").replace('"', '\\"')


class Metrics:
    def __init__(self):
        self.tokens = [
            "# HELP token_usage_tokens_total Token count of a session per model and token type.",
            "# TYPE token_usage_tokens_total gauge",
        ]

    def add(self, agent, session, model, tokens):
        labels = f'agent="{agent}",session="{prom_escape(session)}",model="{prom_escape(model)}"'
        for k in TOKEN_TYPES:
            self.tokens.append(f'token_usage_tokens_total{{{labels},type="{k}"}} {tokens[k]}')

    def add_subscriptions(self, subscriptions):
        self.tokens += [
            "# HELP agent_subscription_usd_per_month Fixed monthly subscription fee paid for an agent, in USD (configured, not measured).",
            "# TYPE agent_subscription_usd_per_month gauge",
            *(f'agent_subscription_usd_per_month{{agent="{agent}"}} {usd:g}' for agent, usd in subscriptions),
        ]

    def text(self):
        return "\n".join(self.tokens) + "\n"


def subscription_arg(text):
    agent, sep, usd = text.partition("=")
    if not sep or not re.fullmatch(r"[a-z][a-z0-9-]*", agent):
        raise argparse.ArgumentTypeError(f"expected AGENT=USD, got {text!r}")
    try:
        value = float(usd)
    except ValueError:
        raise argparse.ArgumentTypeError(f"USD is not a number in {text!r}") from None
    if value < 0:
        raise argparse.ArgumentTypeError(f"USD must not be negative in {text!r}")
    return agent, value


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--opencode-db", required=True)
    ap.add_argument("--pi-sessions-dir", required=True)
    ap.add_argument("--agy-brain-dir", required=True)
    ap.add_argument("--out", required=True)
    ap.add_argument("--agy", required=True)
    ap.add_argument("--quota-header", required=True)
    ap.add_argument("--agy-quota-out", required=True)
    ap.add_argument("--opencode-quota-out", required=True)
    ap.add_argument("--subscription", action="append", required=True, type=subscription_arg, metavar="AGENT=USD")
    args = ap.parse_args()

    cutoff_ts = time.time() - RETENTION_DAYS * 86400
    m = Metrics()

    for session_id, model_id, tokens in opencode_usage(args.opencode_db, cutoff_ts):
        m.add("opencode", session_id, model_id, tokens)

    for session_id, model, tokens in pi_usage(args.pi_sessions_dir, cutoff_ts):
        m.add("pi", session_id, model, tokens)

    for session_id, model, tokens in agy_usage(args.agy_brain_dir, cutoff_ts):
        m.add("agy", session_id, model, tokens)

    m.add_subscriptions(args.subscription)
    write_atomic(args.out, m.text())

    quota_header = Path(args.quota_header).read_text().rstrip("\n")
    opencode_lines = [quota_header]
    for group, reset in opencode_rate_limits(args.opencode_db, time.time()):
        labels = f'agent="opencode",group="{prom_escape(group)}",window="rate-limit"'
        opencode_lines.append(f"agent_quota_remaining_ratio{{{labels}}} 0")
        opencode_lines.append(f"agent_quota_resets_at_seconds{{{labels}}} {reset:.0f}")
    write_atomic(args.opencode_quota_out, "\n".join(opencode_lines) + "\n")

    quota_lines = [quota_header]
    for group, window, remaining, reset in agy_quota(args.agy):
        labels = f'agent="agy",group="{prom_escape(group)}",window="{prom_escape(window)}"'
        quota_lines.append(f"agent_quota_remaining_ratio{{{labels}}} {remaining}")
        if reset is not None:
            quota_lines.append(f"agent_quota_resets_at_seconds{{{labels}}} {reset:.0f}")
    write_atomic(args.agy_quota_out, "\n".join(quota_lines) + "\n")


if __name__ == "__main__":
    main()
