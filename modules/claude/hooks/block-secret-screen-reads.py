#!/usr/bin/env python3
import json
import os
import shlex
import sys

from shell_text import without_data_heredocs

SOPS_COMMANDS = {"sops", "sops-with-rbw"}
SOPS_ARGS_THAT_NEVER_SHOW_PLAINTEXT = {
    "set", "unset", "updatekeys", "filestatus", "encrypt", "-e", "--encrypt",
    "rotate", "-r", "--rotate", "--version", "-v", "--help", "-h", "help",
}
COMMAND_PREFIXES = {"env", "exec", "command", "sudo", "nice", "nohup", "time"}
SEPARATORS = {"|", "||", "&&", ";", "&", "(", ")", ";;", "|&"}
ROTATE = ".agents/skills/credentials-manager/scripts/secret-rotate.sh"
BWS_AGENT = "~/.claude/skills/bws/scripts/bws-agent"
SHELLS = {"bash", "sh", "zsh"}


def split(text):
    lexer = shlex.shlex(text, posix=True, punctuation_chars=True)
    lexer.whitespace_split = True
    return list(lexer)


def tokens_by_command_line(text):
    pending = ""
    for line in text.splitlines():
        pending = f"{pending}\n{line}" if pending else line
        try:
            yield split(pending)
        except ValueError:
            continue
        pending = ""
    for line in pending.splitlines():
        yield line.split()


def typed_scripts(segment):
    i = command_word(segment)
    if i is None:
        return []
    args = segment[i + 1:]
    flag = "-c" if os.path.basename(segment[i]) in SHELLS else "send-text"
    return args[args.index(flag) + 1:] if flag in args else []


def segments(text):
    for tokens in tokens_by_command_line(text):
        segment = []
        for token in tokens + [";"]:
            if token not in SEPARATORS:
                segment.append(token)
                continue
            yield segment
            for script in typed_scripts(segment):
                yield from segments(script)
            segment = []


def command_word(segment):
    for i, token in enumerate(segment):
        if token in COMMAND_PREFIXES or ("=" in token and not token.startswith("=")):
            continue
        return i
    return None


def shows_plaintext(segment):
    i = command_word(segment)
    if i is None or os.path.basename(segment[i]) not in SOPS_COMMANDS:
        return False
    return not SOPS_ARGS_THAT_NEVER_SHOW_PLAINTEXT.intersection(segment[i + 1:])


def calls_bare_bws_secret(segment):
    i = command_word(segment)
    return i is not None and os.path.basename(segment[i]) == "bws" and "secret" in segment[i + 1:]


def block(reason):
    print(reason, file=sys.stderr)
    sys.exit(2)


def main():
    payload = json.load(sys.stdin)
    if payload.get("tool_name") != "Bash":
        return
    command = payload.get("tool_input", {}).get("command", "")
    found = list(segments(without_data_heredocs(command)))

    for segment in found:
        if shows_plaintext(segment):
            block(
                f"Blocked: `{shlex.join(segment)}` decrypts secrets to a screen or to output the agent can read. "
                f"To replace one key, run `{ROTATE} --key <name> --from-bws <project-id> <bws-key> <file>`, "
                f"or pre-type `{ROTATE} --key <name> --from-prompt <file>` for the user. "
                "To list key names, run `yq 'keys' <file>` on the encrypted file. "
                "Whole-file `sops edit` is for the user's own terminal only."
            )

        if calls_bare_bws_secret(segment):
            block(
                f"Blocked: `{shlex.join(segment)}` calls `bws secret` directly, without the machine-account token. "
                f"Use `{BWS_AGENT}`: `project list` shows project IDs, `keys <project-id>` lists key names, "
                "`run <project-id> -- '<command>'` runs a command with the secrets as $KEY. "
                f"To copy one secret into a sops file, run `{ROTATE} --key <name> --from-bws <project-id> <bws-key> <file>`."
            )


main()
