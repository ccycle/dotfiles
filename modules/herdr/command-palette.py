#!/usr/bin/env python3
import os
import shutil
import subprocess
import sys
import textwrap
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


BOLD = "\x1b[1m"
RESET = "\x1b[0m"
COLUMN_GAP = 2
FZF_CHROME_WIDTH = 3
STACKED_INDENT = "    "


def format_rows(entries, columns):
    if not entries:
        return []
    key_width = max(len(entry["key"]) for entry in entries)
    desc_width = max(len(entry["description"]) for entry in entries)
    stacked = key_width + COLUMN_GAP + desc_width > columns - FZF_CHROME_WIDTH
    rows = []
    for index, entry in enumerate(entries):
        key = f"{BOLD}{entry['key']}{RESET}"
        if stacked:
            description = textwrap.fill(
                entry["description"],
                width=columns - FZF_CHROME_WIDTH,
                initial_indent=STACKED_INDENT,
                subsequent_indent=STACKED_INDENT,
            )
            body = f"{key}\n{description}"
        else:
            padding = " " * (key_width + COLUMN_GAP - len(entry["key"]))
            body = f"{key}{padding}{entry['description']}"
        rows.append(f"{index}\t{body}")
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


def pick_entry(entries):
    rows = format_rows(entries, shutil.get_terminal_size().columns)
    if not rows:
        raise RuntimeError("no custom commands configured in keys.command")
    fzf_args = [
        "fzf",
        "--read0",
        "--ansi",
        "--wrap",
        "--height=100%",
        "--layout=reverse",
        "--wrap-sign=    ",
        "--border=none",
        "--header=commands",
        "--header-first",
        "--prompt=/ ",
        "--ghost=filter by command or shortcut",
        "--info=hidden",
        "--pointer=",
        "--footer=enter run · esc close",
        "--delimiter=\t",
        "--with-nth=2..",
        "--nth=2..",
    ]
    result = subprocess.run(
        fzf_args,
        input="\0".join(rows),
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
    if len(argv) != 1:
        print("usage: command-palette.py", file=sys.stderr)
        return 2
    entry = pick_entry(entries)
    if entry is None:
        return 0
    return execute_entry(entry)


if __name__ == "__main__":
    try:
        sys.exit(main(sys.argv))
    except Exception as exc:
        print(f"command-palette: {exc}", file=sys.stderr)
        sys.exit(1)
