#!/usr/bin/env python3
import argparse, importlib.util, json, os, pathlib, shlex, signal, statistics, subprocess, sys, threading, time
import urllib.request, uuid
from concurrent.futures import ThreadPoolExecutor

HERE = pathlib.Path(__file__).resolve().parent
_spec = importlib.util.spec_from_file_location("agent_bench", HERE / "agent-bench.py")
ab = importlib.util.module_from_spec(_spec); _spec.loader.exec_module(ab)

PADDING_SOURCES = sorted(p for p in (ab.REPO / "modules").rglob("*") if p.suffix in (".nix", ".md") and p.is_file())
DECODE_PROMPT = "List 60 distinct nix-darwin option paths, one per line, each with a one-line description."
ANTHROPIC_TOOLS = [{"name": t["function"]["name"], "description": t["function"]["description"],
                    "input_schema": t["function"]["parameters"]} for t in ab.TOOLS]
TOOL_PROMPT = "Call the read_file tool on flake.nix. Do not answer in text."


def padded_system(chars):
    body = ""
    for p in PADDING_SOURCES:
        if len(body) >= chars:
            break
        body += f"### {p.relative_to(ab.REPO)}\n{p.read_text(errors='replace')}\n\n"
    return f"session-nonce: {uuid.uuid4()}\nYou are a coding agent. Answer concisely.\n\n{body[:chars]}"


def two_turn(v1):
    messages = [{"role": "system", "content": ab.system_prompt()}, {"role": "user", "content": ab.FIRST_QUESTION}]
    answer, t1 = ab.chat(v1, MODEL, messages, 256)
    return messages + [{"role": "assistant", "content": answer}, {"role": "user", "content": ab.FOLLOW_UP}], t1


def cold(v1, chars):
    _, r = ab.chat(v1, MODEL, [{"role": "system", "content": padded_system(chars)},
                               {"role": "user", "content": "Name one file above. One line."}], 16)
    return r


def interleaved(v1):
    a, _ = two_turn(v1)
    b, _ = two_turn(v1)
    return {"a_turn2_ttft_s": ab.chat(v1, MODEL, a, 64)[1]["ttft_s"],
            "b_turn2_ttft_s": ab.chat(v1, MODEL, b, 64)[1]["ttft_s"]}


def decode(v1, clients):
    def one(_):
        msgs = [{"role": "user", "content": f"nonce {uuid.uuid4()}\n{DECODE_PROMPT}"}]
        try:
            return ab.chat(v1, MODEL, msgs, 256, tools=None)[1]
        except RuntimeError:
            return None
    start = time.perf_counter()
    with ThreadPoolExecutor(clients) as pool:
        rs = list(pool.map(one, range(clients)))
    wall = time.perf_counter() - start
    ok = [r for r in rs if r]
    return {"rejected_requests": clients - len(ok),
            "per_stream_decode_tok_s": statistics.mean(r["decode_tok_s"] for r in ok) if ok else 0,
            "aggregate_tok_s": sum(r["completion_tokens"] for r in ok) / wall}


def sse(req):
    with urllib.request.urlopen(req, timeout=900) as resp:
        for line in resp:
            if line.startswith(b"data:") and line.strip() != b"data: [DONE]":
                yield json.loads(line[5:])


def post(url, body, headers=None):
    return urllib.request.Request(url, json.dumps(body).encode(), {"Content-Type": "application/json", **(headers or {})})


def openai_tool_call(base):
    body = {"model": MODEL, "stream": True, "max_tokens": 512, "temperature": 0, "tools": ab.TOOLS,
            "chat_template_kwargs": {"enable_thinking": False}, "reasoning_effort": ab.REASONING_EFFORT,
            "messages": [{"role": "user", "content": TOOL_PROMPT}]}
    name, args = "", ""
    for ev in sse(post(base + "/v1/chat/completions", body)):
        for ch in ev.get("choices", []):
            for tc in ch.get("delta", {}).get("tool_calls") or []:
                name += tc.get("function", {}).get("name") or ""
                args += tc.get("function", {}).get("arguments") or ""
    return {"ok": name == "read_file" and "path" in json.loads(args or "{}"), "name": name, "arguments": args}


def anthropic_tool_call(base):
    body = {"model": MODEL, "stream": True, "max_tokens": 1024, "temperature": 0, "tools": ANTHROPIC_TOOLS,
            "messages": [{"role": "user", "content": TOOL_PROMPT}]}
    name, args = "", ""
    req = post(base + "/v1/messages", body, {"x-api-key": "local", "anthropic-version": "2023-06-01"})
    for ev in sse(req):
        if ev.get("type") == "content_block_start" and ev["content_block"].get("type") == "tool_use":
            name = ev["content_block"]["name"]
        if ev.get("type") == "content_block_delta" and ev["delta"].get("type") == "input_json_delta":
            args += ev["delta"]["partial_json"]
    return {"ok": name == "read_file" and "path" in json.loads(args or "{}"), "name": name, "arguments": args}


def guarded(fn, *a):
    try:
        return fn(*a)
    except Exception as e:
        return {"ok": False, "error": f"{type(e).__name__}: {e}"}


def tree_pids(root):
    out = subprocess.run(["ps", "-A", "-o", "pid=,ppid="], capture_output=True, text=True).stdout.split()
    children = {}
    for pid, ppid in zip(out[::2], out[1::2]):
        children.setdefault(int(ppid), []).append(int(pid))
    pids, todo = [], [root]
    while todo:
        p = todo.pop(); pids.append(p); todo += children.get(p, [])
    return pids


class MemorySampler(threading.Thread):
    def __init__(self, pid):
        super().__init__(daemon=True); self.pid = pid; self.stop = threading.Event()
        self.peak_rss_gb = 0.0; self.peak_footprint_gb = 0.0; self.min_free_pct = 100
        self.pressure = set(); self.production_busy = []

    def run(self):
        while not self.stop.wait(1):
            pids = [str(p) for p in tree_pids(self.pid)]
            rss = subprocess.run(["ps", "-o", "rss=", "-p", ",".join(pids)], capture_output=True, text=True).stdout
            self.peak_rss_gb = max(self.peak_rss_gb, sum(int(x) for x in rss.split()) / 2**20)
            top = subprocess.run(["top", "-l", "1", "-stats", "mem", *sum((["-pid", p] for p in pids), [])],
                                 capture_output=True, text=True).stdout.split("MEM")[-1].split()
            self.peak_footprint_gb = max(self.peak_footprint_gb, sum(map(to_gb, top)))
            mp = subprocess.run(["memory_pressure"], capture_output=True, text=True).stdout
            self.min_free_pct = min(self.min_free_pct, int(mp.rsplit(":", 1)[1].strip().rstrip("%")))
            self.pressure.add(subprocess.run(["sysctl", "-n", "kern.memorystatus_vm_pressure_level"],
                                             capture_output=True, text=True).stdout.strip())
            self.production_busy = self.production_busy or production_models()


def to_gb(s):
    s = s.rstrip("+-")
    return float(s[:-1]) * {"B": 2**-30, "K": 2**-20, "M": 2**-10, "G": 1}[s[-1]] if s[-1] in "BKMG" else 0.0


def production_models():
    try:
        with urllib.request.urlopen("http://127.0.0.1:11434/api/ps", timeout=5) as r:
            return [m["name"] for m in json.load(r)["models"]]
    except OSError as e:
        return [f"unreachable: {e}"]


def wait_ready(base, proc, timeout):
    deadline = time.time() + timeout
    while time.time() < deadline:
        if proc and proc.poll() is not None:
            sys.exit(f"server exited with {proc.returncode} before becoming ready")
        try:
            urllib.request.urlopen(base + "/v1/models", timeout=5).read(); return
        except OSError:
            time.sleep(2)
    sys.exit(f"server not ready after {timeout}s")


def stop_server(proc):
    pids = tree_pids(proc.pid)
    for p in pids:
        try: os.kill(p, signal.SIGTERM)
        except ProcessLookupError: pass
    try: proc.wait(60)
    except subprocess.TimeoutExpired: pass
    for p in pids:
        try: os.kill(p, signal.SIGKILL)
        except ProcessLookupError: pass


def med(rows, key):
    return round(statistics.median(r[key] for r in rows), 2)


def suite(base, runs, pid):
    v1 = base + "/v1"
    sampler = MemorySampler(pid); sampler.start()

    def check():
        if sampler.production_busy:
            raise SystemExit(f"aborted: production Ollama loaded {sampler.production_busy} during the run")
    res = {"production_models_before": production_models(),
           "tool_call_openai": guarded(openai_tool_call, base),
           "tool_call_anthropic": guarded(anthropic_tool_call, base)}
    check()
    pairs = []
    for _ in range(runs + 1):
        msgs, t1 = two_turn(v1)
        pairs.append((t1, ab.chat(v1, MODEL, msgs, 256)[1]))
    t1s, t2s = [p[0] for p in pairs[1:]], [p[1] for p in pairs[1:]]
    if min(t["prompt_tokens"] for t in t1s) < 3000:
        raise SystemExit(f"agent prompt reached the model as {[t['prompt_tokens'] for t in t1s]} tokens; "
                         "the server dropped the system prompt (check its chat-template warnings)")
    check()
    chars_per_token = len(ab.system_prompt()) / statistics.median(t["prompt_tokens"] for t in t1s)
    res["agent_turn1"] = {k: med(t1s, k) for k in ("prompt_tokens", "ttft_s", "prefill_tok_s", "decode_tok_s",
                                                   "reasoning_chars")}
    res["agent_turns_ending_in_tool_call"] = sum(t["finish_reason"] == "tool_calls" for p in pairs for t in p)
    res["agent_turn2"] = {k: med(t2s, k) for k in ("prompt_tokens", "ttft_s", "decode_tok_s")}
    for target in (8192, 32768):
        chars = int(target * chars_per_token)
        chars = int(chars * target / cold(v1, chars)["prompt_tokens"])
        rows = [cold(v1, chars) for _ in range(runs)]
        check()
        res[f"cold_{target // 1024}k"] = {k: med(rows, k) for k in ("prompt_tokens", "ttft_s", "prefill_tok_s")}
    check()
    rows = [interleaved(v1) for _ in range(runs)]
    res["interleaved"] = {k: med(rows, k) for k in rows[0]}
    for clients in (1, 2):
        check()
        rows = [decode(v1, clients) for _ in range(runs)]
        res[f"decode_{clients}_client"] = {k: med(rows, k) for k in rows[0]}
    sampler.stop.set(); sampler.join()
    res["memory"] = {"peak_rss_gb": round(sampler.peak_rss_gb, 1),
                     "peak_footprint_gb": round(sampler.peak_footprint_gb, 1),
                     "min_system_free_pct": sampler.min_free_pct, "vm_pressure_levels": sorted(sampler.pressure)}
    res["production_models_after"] = production_models()
    return res


def report(path):
    rows = [json.loads(l) for l in pathlib.Path(path).read_text().splitlines() if l.strip()]
    cols = [("Config", lambda r: r["label"]),
            ("Cold 8K TTFT s (tok/s)", lambda r: f'{r["cold_8k"]["ttft_s"]} ({r["cold_8k"]["prefill_tok_s"]:.0f})'),
            ("Cold 32K TTFT s (tok/s)", lambda r: f'{r["cold_32k"]["ttft_s"]} ({r["cold_32k"]["prefill_tok_s"]:.0f})'),
            ("Agent turn 1 TTFT s / decode", lambda r: f'{r["agent_turn1"]["ttft_s"]} / {r["agent_turn1"]["decode_tok_s"]}'),
            ("Warm turn 2 TTFT s", lambda r: r["agent_turn2"]["ttft_s"]),
            ("Interleaved turn 2 TTFT s (A / B)",
             lambda r: f'{r["interleaved"]["a_turn2_ttft_s"]} / {r["interleaved"]["b_turn2_ttft_s"]}'),
            ("Decode 1 client tok/s", lambda r: r["decode_1_client"]["aggregate_tok_s"]),
            ("Decode 2 clients aggregate (per stream)",
             lambda r: f'{r["decode_2_client"]["aggregate_tok_s"]} ({r["decode_2_client"]["per_stream_decode_tok_s"]})'),
            ("2-client rejected", lambda r: r["decode_2_client"]["rejected_requests"]),
            ("Agent turns ending in tool call", lambda r: r["agent_turns_ending_in_tool_call"]),
            ("Peak RSS / footprint GB", lambda r: f'{r["memory"]["peak_rss_gb"]} / {r["memory"]["peak_footprint_gb"]}'),
            ("Min free %", lambda r: r["memory"]["min_system_free_pct"]),
            ("Tool call OpenAI / Anthropic", lambda r: f'{"ok" if r["tool_call_openai"].get("ok") else "FAIL"} / '
                                                       f'{"ok" if r["tool_call_anthropic"].get("ok") else "FAIL"}')]
    print("| " + " | ".join(c for c, _ in cols) + " |")
    print("|" + "---|" * len(cols))
    for r in rows:
        print("| " + " | ".join(str(f(r)) for _, f in cols) + " |")


def main():
    global MODEL
    ap = argparse.ArgumentParser(description="Engine comparison suite on top of agent-bench.py: tool-call smoke "
                                 "tests (OpenAI + Anthropic), two-turn agent, cold 8K/32K prefill, interleaved "
                                 "2-client, 1- vs 2-client decode, and peak memory of the server process tree.")
    ap.add_argument("--base", help="server root URL, e.g. http://127.0.0.1:18434")
    ap.add_argument("--model")
    ap.add_argument("--label")
    ap.add_argument("--runs", type=int, default=3)
    ap.add_argument("--reasoning-effort", help="value that turns thinking off: Ollama takes none, the Qwen4 "
                    "chat template in MLX engines takes off")
    ap.add_argument("--serve", help="command that starts the server; it is stopped (whole tree) when done")
    ap.add_argument("--env", action="append", default=[], help="KEY=VALUE for --serve")
    ap.add_argument("--server-log")
    ap.add_argument("--ready-timeout", type=int, default=900)
    ap.add_argument("--out", required=True, help="JSONL file the result line is appended to")
    ap.add_argument("--report", action="store_true", help="print the markdown table for --out and exit")
    args = ap.parse_args()
    if args.report:
        return report(args.out)
    if not (args.base and args.model and args.label and args.serve and args.server_log and args.reasoning_effort):
        ap.error("--base, --model, --label, --serve, --server-log and --reasoning-effort are required to run")
    if production_models():
        sys.exit(f"production Ollama has models loaded: {production_models()}; wait until it is idle")
    MODEL = args.model
    ab.REASONING_EFFORT = args.reasoning_effort
    env = {**os.environ, **dict(kv.split("=", 1) for kv in args.env)}
    with open(args.server_log, "w") as log:
        proc = subprocess.Popen(shlex.split(args.serve), env=env, stdout=log, stderr=subprocess.STDOUT,
                                start_new_session=True)
    try:
        wait_ready(args.base, proc, args.ready_timeout)
        res = {"label": args.label, "model": args.model, "serve": args.serve, "env": args.env,
               "date": time.strftime("%Y-%m-%dT%H:%M:%S%z"), **suite(args.base, args.runs, proc.pid)}
    finally:
        stop_server(proc)
    with open(args.out, "a") as f:
        f.write(json.dumps(res) + "\n")
    print(json.dumps(res, indent=1))


if __name__ == "__main__":
    main()
