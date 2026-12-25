import sys
import tomllib

path = sys.argv[1]
with open(path, "rb") as f:
    config = tomllib.load(f)

ui = config.get("ui", {})
errors = []

for entry in config.get("keys", {}).get("command", []):
    if not entry.get("description"):
        errors.append(
            f"[[keys.command]] {entry.get('key')!r} has no description: prefix+? shows it as "
            "'custom command' and the prefix+space palette lists its raw command text. Add description = \"...\"."
        )

if ui.get("prompt_new_tab_name") is not False:
    errors.append(
        "ui.prompt_new_tab_name must be false: the herdr.auto-title plugin treats a name typed at that "
        "prompt as manual and never renames the tab."
    )

if not ui.get("toast", {}).get("delivery"):
    errors.append(
        "ui.toast.delivery must be set: with herdr's default, `herdr notification show` reports success "
        "and draws nothing, so prompt-top.sh's delivery-failure toast would never appear."
    )

for error in errors:
    print(f"❌ {path}: {error}", file=sys.stderr)
sys.exit(1 if errors else 0)
