#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")"

python3 - <<'EOF'
import importlib.util, plistlib

spec = importlib.util.spec_from_file_location("md", "macos-defaults.py")
md = importlib.util.module_from_spec(spec)
spec.loader.exec_module(md)

rules = md.load_exclusions()
assert rules, "exclusion list loaded no rules"

plist = '<?xml version="1.0" encoding="UTF-8"?>\n<plist version="1.0">\n<true/>\n</plist>'
text = (
    "# Set defaults\necho >&2 \"user defaults...\"\n"
    f"launchctl asuser \"$(id -u -- me)\" sudo --user=me -- defaults write -g 'it'\"'\"'s key' '{plist}'\n"
    f"defaults write /Library/Preferences/com.apple.SoftwareUpdate AutomaticDownload '{plist}'\n"
)
md.nix_eval = lambda profile, attr, raw=True: text if attr.endswith("userDefaults.text") else ""
decl = md.declared_defaults("any")
assert decl == {("NSGlobalDomain", "it's key"): True, ("/Library/Preferences/com.apple.SoftwareUpdate", "AutomaticDownload"): True}, decl

pinned = [r for r in rules if r[0] == "default" and r[1].pattern == r"com\.apple\.dock" and r[2].pattern == r"wvous\-br\-corner"]
assert pinned, "expected a pinned default rule for the dock bottom-right hot corner"
assert md.exclusion_for(pinned, "com.apple.dock", "wvous-br-corner", 14)
assert md.exclusion_for(pinned, "com.apple.dock", "wvous-br-corner", 5) is None, "a changed value must resurface as a candidate"

assert md.exclusion_for(rules, "com.apple.SoftwareUpdate", "AutomaticallyInstallMacOSUpdates", True) is None, "Update must not match the date rule"
assert md.exclusion_for(rules, "pro.example.App", "AnySetting", True).startswith("out-of-scope:")
assert md.same(True, 1) and not md.same([1], [2])
print("ok")
EOF
