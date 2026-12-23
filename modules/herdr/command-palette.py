#!/usr/bin/env python3
import json
import os
import re
import shutil
import socket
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


def herdr_bin():
    return os.environ.get("HERDR_BIN_PATH", "").strip() or "herdr"


def call(method, **params):
    with socket.socket(socket.AF_UNIX) as sock:
        sock.connect(os.environ["HERDR_SOCKET_PATH"])
        with sock.makefile("rw") as stream:
            stream.write(json.dumps({"id": method, "method": method, "params": params}) + "\n")
            stream.flush()
            response = json.loads(stream.readline())
    if "error" in response:
        raise RuntimeError(f"{method}: {response['error']['message']}")
    return response["result"]


def workspace_id():
    return os.environ["HERDR_ACTIVE_WORKSPACE_ID"]


def tab_id():
    return os.environ["HERDR_ACTIVE_TAB_ID"]


def pane_id():
    return os.environ["HERDR_ACTIVE_PANE_ID"]


def with_text(prompt, action):
    text = input(f"{prompt}: ").strip()
    if text:
        action(text)


def confirmed(question, action):
    if input(f"{question} [y/N] ").strip().lower() == "y":
        action()


def neighbour(ids, current, step):
    return ids[(ids.index(current) + step) % len(ids)]


def focus_tab(step):
    ids = [tab["tab_id"] for tab in call("tab.list", workspace_id=workspace_id())["tabs"]]
    call("tab.focus", tab_id=neighbour(ids, tab_id(), step))


def cycle_pane(step):
    ids = [pane["pane_id"] for pane in call("pane.list")["panes"] if pane["tab_id"] == tab_id()]
    call("pane.focus", pane_id=neighbour(ids, pane_id(), step))


def focus_pane(direction):
    call("pane.focus_direction", pane_id=pane_id(), direction=direction)


def split_pane(direction):
    call("pane.split", target_pane_id=pane_id(), direction=direction, focus=True)


CATEGORIES = ("global", "workspaces / tabs", "panes", "custom")

BUILTIN_ACTIONS = {
    "reload_config": ("global", "reload config", lambda: call("server.reload_config")),
    "new_workspace": (
        "workspaces / tabs",
        "new workspace",
        lambda: call("workspace.create", source_workspace_id=workspace_id(), focus=True),
    ),
    "new_worktree": (
        "workspaces / tabs",
        "new worktree",
        lambda: with_text(
            "new branch name",
            lambda text: call("worktree.create", workspace_id=workspace_id(), branch=text, focus=True),
        ),
    ),
    "remove_worktree": (
        "workspaces / tabs",
        "remove worktree",
        lambda: confirmed(
            "remove this worktree checkout?", lambda: call("worktree.remove", workspace_id=workspace_id())
        ),
    ),
    "rename_workspace": (
        "workspaces / tabs",
        "rename workspace",
        lambda: with_text(
            "new workspace name", lambda text: call("workspace.rename", workspace_id=workspace_id(), label=text)
        ),
    ),
    "close_workspace": (
        "workspaces / tabs",
        "close workspace",
        lambda: confirmed("close this workspace?", lambda: call("workspace.close", workspace_id=workspace_id())),
    ),
    "new_tab": ("workspaces / tabs", "new tab", lambda: call("tab.create", workspace_id=workspace_id(), focus=True)),
    "rename_tab": (
        "workspaces / tabs",
        "rename tab",
        lambda: with_text("new tab name", lambda text: call("tab.rename", tab_id=tab_id(), label=text)),
    ),
    "previous_tab": ("workspaces / tabs", "previous tab", lambda: focus_tab(-1)),
    "next_tab": ("workspaces / tabs", "next tab", lambda: focus_tab(1)),
    "close_tab": ("workspaces / tabs", "close tab", lambda: confirmed("close this tab?", lambda: call("tab.close", tab_id=tab_id()))),
    "split_vertical": ("panes", "split pane vertically", lambda: split_pane("right")),
    "split_horizontal": ("panes", "split pane horizontally", lambda: split_pane("down")),
    "close_pane": ("panes", "close pane", lambda: confirmed("close this pane?", lambda: call("pane.close", pane_id=pane_id()))),
    "rename_pane": (
        "panes",
        "rename pane",
        lambda: with_text("new pane name", lambda text: call("pane.rename", pane_id=pane_id(), label=text)),
    ),
    "edit_scrollback": ("panes", "edit scrollback", lambda: call("pane.edit_scrollback", pane_id=pane_id())),
    "clear_pane": ("panes", "clear pane", lambda: call("pane.clear", pane_id=pane_id())),
    "zoom": ("panes", "zoom pane", lambda: call("pane.zoom", pane_id=pane_id())),
    "focus_pane_left": ("panes", "focus pane left", lambda: focus_pane("left")),
    "focus_pane_down": ("panes", "focus pane down", lambda: focus_pane("down")),
    "focus_pane_up": ("panes", "focus pane up", lambda: focus_pane("up")),
    "focus_pane_right": ("panes", "focus pane right", lambda: focus_pane("right")),
    "cycle_pane_next": ("panes", "next pane", lambda: cycle_pane(1)),
    "cycle_pane_previous": ("panes", "previous pane", lambda: cycle_pane(-1)),
}


def load_default_keys():
    result = subprocess.run([herdr_bin(), "--default-config"], check=True, capture_output=True, text=True)
    return dict(re.findall(r'^# (\w+) = "([^"]*)"', result.stdout, re.MULTILINE))


def load_builtin_entries(configured_keys):
    keys = load_default_keys() | configured_keys
    return [
        {
            "key": sanitize_cell(format_key_label(keys[action])),
            "type": "builtin",
            "description": description,
            "command": action,
            "category": category,
        }
        for action, (category, description, _) in BUILTIN_ACTIONS.items()
    ]


def load_entries(config_path):
    if not config_path.is_file():
        raise RuntimeError(f"herdr config not found: {config_path}")
    data = tomllib.loads(config_path.read_text(encoding="utf-8"))
    keys = data.get("keys", {})
    raw_commands = keys.get("command", [])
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
                "category": "custom",
            }
        )
    return load_builtin_entries(keys) + entries


BOLD = "\x1b[1m"
DIM = "\x1b[2m"
RESET = "\x1b[0m"
COLUMN_GAP = 2
FZF_CHROME_WIDTH = 3
STACKED_INDENT = "    "
HEADER_ID = "header"


def format_rows(entries, columns):
    if not entries:
        return []
    key_width = max(len(entry["key"]) for entry in entries)
    desc_width = max(len(entry["description"]) for entry in entries)
    stacked = key_width + COLUMN_GAP + desc_width > columns - FZF_CHROME_WIDTH
    rows = []
    for category in CATEGORIES:
        members = [(index, entry) for index, entry in enumerate(entries) if entry["category"] == category]
        if not members:
            continue
        spacer = "\n" if rows else ""
        rows.append(f"{HEADER_ID}\t{spacer}\t{DIM}{category}{RESET}")
        for index, entry in members:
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
    if action_type == "builtin":
        BUILTIN_ACTIONS[command][2]()
        return 0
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
        subprocess.run([herdr_bin(), "plugin", "action", "invoke", command], check=True)
        return 0
    if action_type in ("popup", "pane"):
        os.execv("/bin/sh", ["/bin/sh", "-c", command])
    raise RuntimeError(f"unsupported command type: {action_type}")


def pick_entry(entries):
    rows = format_rows(entries, shutil.get_terminal_size().columns)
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
        "--nth=1",
        "--tabstop=1",
        "--bind=load:pos(2)",
        f"--bind=enter:transform:case {{1}} in {HEADER_ID}) echo ignore;; *) echo accept;; esac",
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
    row_id = selected.split("\t", 1)[0]
    if row_id == HEADER_ID:
        return None
    return entries[int(row_id)]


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
    except (EOFError, KeyboardInterrupt):
        sys.exit(0)
    except Exception as exc:
        print(f"command-palette: {exc}", file=sys.stderr)
        if sys.stdin.isatty():
            input("press enter to close")
        sys.exit(1)
