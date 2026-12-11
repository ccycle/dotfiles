# Reflect Design

## Constraints

### Antigravity CLI transcript format

[scripts/human-decisions.sh](scripts/human-decisions.sh) parses an undocumented format that Antigravity CLI (`agy`) writes under `~/.gemini/antigravity-cli/brain/`.
Each fact below was measured on 56 local conversations on 2026-12-11. Re-run its command when a parser change depends on it, because an `agy` update can change any of them.

**The conversation ID names the transcript directory.**
`agy` exports `ANTIGRAVITY_CONVERSATION_ID` to the commands it runs, and its value is the directory name under `brain/`. That is why the script needs no path argument inside Antigravity.

```bash
ls ~/.gemini/antigravity-cli/brain >before.txt
agy -p 'Run exactly this shell command and print its output verbatim: printenv ANTIGRAVITY_CONVERSATION_ID'
ls ~/.gemini/antigravity-cli/brain | comm -13 before.txt -
```

The printed ID equalled the one directory the run added.

**The parser reads `transcript_full.jsonl`, not `transcript.jsonl`.**
Both files hold the same steps and are written live during the session, but `transcript.jsonl` cuts long values (it marks them in `truncated_fields`) and stores each tool argument as a JSON-encoded string. A long denied command then no longer decodes and was listed as raw escaped text. `transcript_full.jsonl` keeps whole, native JSON arguments.

```bash
cd ~/.gemini/antigravity-cli/brain
cat */.system_generated/logs/transcript.jsonl | jq -c 'select(.truncated_fields) | .truncated_fields' | sort | uniq -c
for f in transcript transcript_full; do cat */.system_generated/logs/$f.jsonl | jq -r '.tool_calls[]?.args[] | type' | sort | uniq -c; done
```

`transcript.jsonl` had over 900 steps with truncated fields and only `string` argument values; `transcript_full.jsonl` had strings, numbers, booleans, arrays and objects.

**Transcripts record no permission approvals.**
No step key holds a permission decision, so an approved prompt leaves no trace and the script can list only rejections. A rejection is a `GENERIC` step with status `ERROR` whose content holds either `permission check failed for <tool> "<target>": ...` (the user denied the prompt, or it timed out) or `tool call denied by pre-tool hook: <message>`.

```bash
cd ~/.gemini/antigravity-cli/brain
cat */.system_generated/logs/transcript_full.jsonl | jq -rn '[inputs | keys[]] | unique | join(" ")'
cat */.system_generated/logs/transcript_full.jsonl | jq -r 'select(.type == "GENERIC" and .status == "ERROR") | .content | capture("execution: (?<m>.{0,40})").m' | sort | uniq -c
```

The keys were `cache_read_tokens content created_at error input_tokens model output_tokens source status step_index thinking tool_calls type`. Of 16 error steps, 9 were hook denials, 3 failed permission checks, and 4 were ordinary tool errors.

**A hook denial does not name its tool, so the parser locates the call by position.**
The hook's message replaces the tool name and target. The Nth step after a `PLANNER_RESPONSE` with N `tool_calls` is the result of its Nth call, so the denied call is found by offset from the planner step.

```bash
cd ~/.gemini/antigravity-cli/brain
cat */.system_generated/logs/transcript_full.jsonl | jq -r '.content // "" | capture("(?<m>tool call denied by pre-tool hook: .{0,30})").m' | sort | uniq -c
for t in */.system_generated/logs/transcript_full.jsonl; do jq -sr 'to_entries as $e | $e[] | select(.value.type == "PLANNER_RESPONSE" and (.value.tool_calls // [] | length) > 1) | (.value.tool_calls | length) as $n | [$e[.key + 1:.key + 1 + $n][].value.type] | join(",")' "$t"; done | sort | uniq -c
```

The hook messages named no tool. Of over 670 planner steps with several calls, all but 4 were followed by one `GENERIC` step per call; those 4 ended with a `PLANNER_RESPONSE` in the last slot, which the parser never reads as an error.
