#!/usr/bin/env python3
import argparse, json, pathlib, statistics, time, urllib.request, uuid

REPO = pathlib.Path(__file__).resolve().parents[4]
CONTEXT_FILES = ["modules/llm-server/options.nix", "modules/llm-server/darwin.nix", "modules/llm-server/drv.nix",
                 "modules/llm-server/design.md", "modules/opencode/home.nix", "modules/pi/home.nix"]
TOOLS = [{"type": "function", "function": {"name": n, "description": d, "parameters": {
    "type": "object", "properties": {"path": {"type": "string"}}, "required": ["path"]}}}
    for n, d in [("read_file", "Read a file"), ("list_dir", "List a directory"), ("grep", "Search files")]]
FIRST_QUESTION = "Summarize how llm-server provisions the models listed in its catalog, in at most 5 bullets."
FOLLOW_UP = "Follow-up: which file pins the Ollama version, and what other value must change with it? Two sentences."
REASONING_EFFORT = "none"


def system_prompt():
    files = "\n\n".join(f"### {f}\n```\n{(REPO / f).read_text()}\n```" for f in CONTEXT_FILES)
    return (f"session-nonce: {uuid.uuid4()}\nYou are a coding agent working in a Nix dotfiles repository. "
            f"Use tools when needed. Answer concisely in English.\n\n{files}")


def chat(base, model, messages, max_tokens, tools=TOOLS):
    body = {"model": model, "messages": messages, "stream": True, "temperature": 0, "seed": 0,
            "max_tokens": max_tokens, "reasoning_effort": REASONING_EFFORT, "stream_options": {"include_usage": True},
            "chat_template_kwargs": {"enable_thinking": False}}
    if tools:
        body.update(tools=tools, tool_choice="none")
    req = urllib.request.Request(base + "/chat/completions", json.dumps(body).encode(),
                                 {"Content-Type": "application/json"})
    start = time.perf_counter(); first = None; text = ""; reasoning = ""; usage = None; event = None; finish = None
    with urllib.request.urlopen(req, timeout=900) as resp:
        for line in resp:
            line = line.strip()
            if not line.startswith(b"data:") or line == b"data: [DONE]":
                continue
            event = json.loads(line[5:])
            usage = event.get("usage") or usage
            for choice in event.get("choices", []):
                delta = choice.get("delta", {})
                finish = choice.get("finish_reason") or finish
                thought = delta.get("reasoning") or delta.get("reasoning_content") or ""
                if first is None and (delta.get("content") or thought or delta.get("tool_calls")):
                    first = time.perf_counter()
                text += delta.get("content") or ""
                reasoning += thought
    end = time.perf_counter()
    if first is None:
        raise RuntimeError(f"stream produced no tokens; last event: {event}")
    ttft = first - start
    return text, {"ttft_s": ttft, "prompt_tokens": usage["prompt_tokens"],
                  "completion_tokens": usage["completion_tokens"], "reasoning_chars": len(reasoning), "finish_reason": finish,
                  "prefill_tok_s": usage["prompt_tokens"] / ttft,
                  "decode_tok_s": (usage["completion_tokens"] - 1) / (end - first)}


def main():
    ap = argparse.ArgumentParser(description="Two-turn coding-agent benchmark: a ~9k-token first turn, then a "
                                 "short follow-up on the same prefix to show prompt-cache reuse.")
    ap.add_argument("--base", default="http://127.0.0.1:11434/v1")
    ap.add_argument("--model", required=True)
    ap.add_argument("--runs", type=int, default=4, help="the first run includes model load and is excluded")
    ap.add_argument("--max-tokens", type=int, default=256)
    args = ap.parse_args()
    rows = []
    for _ in range(args.runs):
        messages = [{"role": "system", "content": system_prompt()}, {"role": "user", "content": FIRST_QUESTION}]
        answer, turn1 = chat(args.base, args.model, messages, args.max_tokens)
        messages += [{"role": "assistant", "content": answer}, {"role": "user", "content": FOLLOW_UP}]
        _, turn2 = chat(args.base, args.model, messages, args.max_tokens)
        rows.append({"turn1": turn1, "turn2": turn2})
        print(json.dumps(rows[-1]), flush=True)
    warm = rows[1:] or rows
    print(json.dumps({"model": args.model, "median_excluding_first_run": {
        f"{turn}_{key}": round(statistics.median(r[turn][key] for r in warm), 2)
        for turn in ("turn1", "turn2") for key in ("ttft_s", "prompt_tokens", "prefill_tok_s", "decode_tok_s")}}))


if __name__ == "__main__":
    main()
