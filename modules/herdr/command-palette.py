#!/usr/bin/env python3
import os
import shlex
import subprocess
import sys
import tomllib
from pathlib import Path


def resolve_config_path():
    env_path = os.environ.get("HERDR_CONFIG_PATH", "").strip()
    if env_path:
        return Path(env_path)
    return Path.home() / ".config/herdr/config.toml"


def format_key_label(raw_key):
    if isinstance(raw_key, list):
        return " / ".join(str(item).strip() for item in raw_key if str(item).strip())
    return str(raw_key).strip()


def sanitize_cell(text):
    return " ".join(text.replace("\t", " ").splitlines()).strip()


def load_entries(config_path):
    if not config_path.is_file():
        raise RuntimeError(f"herdr config not found: {config_path}")
    data = tomllib.loads(config_path.read_text(encoding="utf-8"))
    raw_commands = data.get("keys", {}).get("command", [])
    entries = []
    for item in raw_commands:
        command = str(item.get("command", ""))
        if not command.strip() or "command-palette.py" in command:
            continue
        action_type = str(item.get("type", "shell")).strip() or "shell"
        key_label = sanitize_cell(format_key_label(item.get("key", "")))
        description = sanitize_cell(str(item.get("description") or ""))
        if not description:
            description = sanitize_cell(command)
        entries.append(
            {
                "key": key_label,
                "type": action_type,
                "description": description,
                "command": command,
            }
        )
    return entries


def format_rows(entries):
    if not entries:
        return []
    key_width = max(len(entry["key"]) for entry in entries)
    type_width = max(len(entry["type"]) for entry in entries)
    rows = []
    for index, entry in enumerate(entries):
        key_col = f"{entry['key']:<{key_width}}"
        type_col = f"[{entry['type']:<{type_width}}]"
        rows.append(f"{index}\t{key_col}\t{type_col}\t{entry['description']}")
    return rows


def execute_entry(entry):
    action_type = entry["type"]
    command = entry["command"]
    if action_type == "shell":
        subprocess.Popen(
            ["/bin/sh", "-c", command],
            start_new_session=True,
            stdin=subprocess.DEVNULL,
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
        )
        return 0
    if action_type == "plugin_action":
        herdr_bin = os.environ.get("HERDR_BIN_PATH", "").strip() or "herdr"
        subprocess.run([herdr_bin, "plugin", "action", "invoke", command], check=True)
        return 0
    if action_type in ("popup", "pane"):
        os.execv("/bin/sh", ["/bin/sh", "-c", command])
    raise RuntimeError(f"unsupported command type: {action_type}")


def pick_entry(entries, script_path):
    rows = format_rows(entries)
    if not rows:
        raise RuntimeError("no custom commands configured in keys.command")
    fzf_args = [
        "fzf",
        "--height=100%",
        "--layout=reverse",
        "--border",
        "--prompt=command> ",
        "--delimiter=\t",
        "--with-nth=2..",
        "--nth=2..",
        f"--preview={shlex.quote(script_path)} --preview {{1}}",
        "--preview-window=down:4:wrap",
    ]
    result = subprocess.run(
        fzf_args,
        input="\n".join(rows) + "\n",
        text=True,
        stdout=subprocess.PIPE,
    )
    if result.returncode in (1, 130):
        return None
    if result.returncode != 0:
        raise RuntimeError(f"fzf exited with status {result.returncode}")
    selected = result.stdout.strip()
    if not selected:
        return None
    index = int(selected.split("\t", 1)[0])
    return entries[index]


def main(argv):
    config_path = resolve_config_path()
    entries = load_entries(config_path)
    if len(argv) == 3 and argv[1] == "--preview":
        index = int(argv[2])
        entry = entries[index]
        print(f"type: {entry['type']} | key: {entry['key']}")
        print(entry["command"].strip())
        return 0
    if len(argv) != 1:
        print("usage: command-palette.py [--preview INDEX]", file=sys.stderr)
        return 2
    entry = pick_entry(entries, os.path.abspath(argv[0]))
    if entry is None:
        return 0
    return execute_entry(entry)


if __name__ == "__main__":
    try:
        sys.exit(main(sys.argv))
    except Exception as exc:
        print(f"command-palette: {exc}", file=sys.stderr)
        sys.exit(1)
