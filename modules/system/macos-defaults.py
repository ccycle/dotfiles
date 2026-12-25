#!/usr/bin/env python3
import argparse
import fnmatch
import json
import os
import plistlib
import re
import shlex
import socket
import subprocess
import sys
from pathlib import Path

MODULE_DIR = Path(__file__).resolve().parent
REPO_ROOT = MODULE_DIR.parent.parent
EXCLUDE_FILE = MODULE_DIR / "macos-defaults-exclude.tsv"
REASONS = {"state", "derived", "default", "setup", "declined", "manual", "out-of-scope"}
SYSTEM_PREFS = Path("/Library/Preferences")
PMSET_KEYS = {"computer": "sleep", "display": "displaysleep", "harddisk": "disksleep"}


def run(cmd, check=True):
    return subprocess.run(cmd, capture_output=True, check=check)


def read_domain(domain):
    if domain.startswith("-currentHost "):
        cmd = ["defaults", "-currentHost", "export", domain.split(" ", 1)[1], "-"]
    else:
        cmd = ["defaults", "export", domain, "-"]
    r = run(cmd, check=False)
    if r.returncode != 0:
        return {}
    try:
        return plistlib.loads(r.stdout)
    except plistlib.InvalidFileException:
        return {}


def user_domains():
    out = run(["defaults", "domains"]).stdout.decode().strip()
    host = run(["defaults", "-currentHost", "domains"]).stdout.decode().strip()
    return (
        ["NSGlobalDomain"]
        + out.split(", ")
        + ["-currentHost " + d for d in host.split(", ") if d]
    )


def system_domains():
    return sorted(
        str(p.with_suffix(""))
        for p in SYSTEM_PREFS.glob("*.plist")
        if os.access(p, os.R_OK)
    )


def pmset_ac():
    text = run(["pmset", "-g", "custom"]).stdout.decode()
    section = text.split("AC Power:", 1)[-1].split("Power:", 1)[0]
    return {
        m.group(1): int(m.group(2))
        for m in re.finditer(r"^\s*(\S+)\s+(-?\d+)\s*$", section, re.M)
    }


def firewall_state():
    text = run(["/usr/libexec/ApplicationFirewall/socketfilterfw", "--getglobalstate"]).stdout.decode()
    return {"globalstate": "enabled" in text and "disabled" not in text}


def snapshot(include_system=True):
    snap = {d: read_domain(d) for d in user_domains()}
    if include_system:
        snap.update({d: read_domain(d) for d in system_domains()})
        snap["pmset:AC"] = pmset_ac()
        snap["socketfilterfw"] = firewall_state()
    return snap


def load_exclusions():
    rules = []
    for n, line in enumerate(EXCLUDE_FILE.read_text().splitlines(), 1):
        if not line.strip():
            continue
        parts = line.split("\t")
        if len(parts) not in (3, 4) or parts[0] not in REASONS:
            sys.exit(
                f"{EXCLUDE_FILE}:{n}: expected '<reason>\\t<domain-regex>\\t<key-regex>[\\t<pinned-json>]'"
                f" with reason in {sorted(REASONS)}, got {line!r}"
            )
        pinned = json.loads(parts[3]) if len(parts) == 4 else None
        if parts[0] == "default" and pinned is None:
            sys.exit(f"{EXCLUDE_FILE}:{n}: a 'default' rule must pin the default value")
        rules.append((parts[0], re.compile(parts[1]), re.compile(parts[2]), len(parts) == 4, pinned, n))
    return rules


def exclusion_for(rules, domain, key, value):
    for reason, dre, kre, has_pin, pinned, n in rules:
        if dre.fullmatch(domain) and kre.fullmatch(key) and (not has_pin or same(value, pinned)):
            return f"{reason}:{n}"
    return None


def canonical_domain(domain):
    if domain in ("-g", "NSGlobalDomain", ".GlobalPreferences"):
        return "NSGlobalDomain"
    if domain.startswith("~"):
        return os.path.expanduser(domain)
    if domain.startswith(str(Path.home() / "Library/Preferences") + "/"):
        return Path(domain).name
    return domain


def nix_eval(profile, attr, raw=True):
    cmd = ["nix", "eval", f"{REPO_ROOT}#darwinConfigurations.{profile}.config.{attr}"]
    cmd += ["--raw"] if raw else ["--json"]
    r = run(cmd, check=False)
    if r.returncode != 0:
        sys.exit(f"{' '.join(cmd)} failed:\n{r.stderr.decode()}")
    return r.stdout.decode()


def declared_defaults(profile):
    text = nix_eval(profile, "system.activationScripts.userDefaults.text")
    text += "\n" + nix_eval(profile, "system.activationScripts.defaults.text")
    tokens = shlex.split(text, comments=True)
    decl = {}
    for i in range(len(tokens) - 4):
        if tokens[i] == "defaults" and tokens[i + 1] == "write":
            domain, key, plist = tokens[i + 2 : i + 5]
            decl[(canonical_domain(domain), key)] = plistlib.loads(plist.encode())
    return decl


def declared_power(profile):
    sleep = json.loads(nix_eval(profile, "power.sleep", raw=False))
    return {
        ("pmset:AC", PMSET_KEYS[k]): 0 if v == "never" else v
        for k, v in sleep.items()
        if k in PMSET_KEYS and v is not None
    }


def declared_custom_power(profile):
    enabled = json.loads(nix_eval(profile, "custom.power.startUpOnPowerConnect.enable", raw=False))
    return {("pmset:AC", "autorestartatconnect"): 1} if enabled else {}


def declared(profile):
    return {**declared_defaults(profile), **declared_power(profile), **declared_custom_power(profile)}


def fmt(value, limit=160):
    s = json.dumps(value, default=str, ensure_ascii=False, sort_keys=True)
    return s if len(s) <= limit else s[: limit - 1] + "…"


def same(a, b):
    return json.dumps(a, default=str, sort_keys=True) == json.dumps(b, default=str, sort_keys=True) or (
        isinstance(a, (bool, int, float)) and isinstance(b, (bool, int, float)) and a == b
    )


def cmd_inventory(args):
    rules = load_exclusions()
    decl = declared(args.profile)
    rows = []
    for domain, keys in snapshot().items():
        for key, value in keys.items():
            if (canonical_domain(domain), key) in decl:
                status = "managed"
            else:
                label = exclusion_for(rules, domain, key, value)
                status = f"excluded[{label}]" if label else "candidate"
            if args.all or status == "candidate":
                rows.append((status, domain, key, fmt(value)))
    for row in sorted(rows, key=lambda r: (r[0] != "managed", r[0] != "candidate", r[1], r[2])):
        print("\t".join(row))


def cmd_drift(args):
    live = {}
    mismatches = 0
    for (domain, key), want in sorted(declared(args.profile).items()):
        if domain not in live:
            live[domain] = pmset_ac() if domain == "pmset:AC" else read_domain(domain)
        have = live[domain].get(key, "<unset>")
        if not same(have, want):
            mismatches += 1
            print(f"DRIFT\t{domain}\t{key}\tdeclared={fmt(want)}\tlive={fmt(have)}")
    print(f"{mismatches} drifted key(s) for profile {args.profile}", file=sys.stderr)
    return 1 if mismatches and args.strict else 0


def nix_value(v, indent):
    pad = "  " * indent
    if isinstance(v, bool):
        return "true" if v else "false"
    if isinstance(v, (int, float)):
        return repr(v)
    if isinstance(v, str):
        return json.dumps(v)
    if isinstance(v, list):
        return "[\n" + "".join(f"{pad}  {nix_value(x, indent + 1)}\n" for x in v) + f"{pad}]"
    if isinstance(v, dict):
        return "{\n" + "".join(f"{pad}  {json.dumps(k)} = {nix_value(x, indent + 1)};\n" for k, x in v.items()) + f"{pad}}}"
    return json.dumps(str(v)) + f" /* unsupported plist type {type(v).__name__} */"


def cmd_capture(args):
    noise = [r for r in load_exclusions() if r[0] in ("state", "derived")]
    before = snapshot()
    input("Snapshot taken. Change the setting in the GUI, then press Enter... ")
    after = snapshot()
    removed = []
    for domain in sorted(set(before) | set(after)):
        b, a = before.get(domain, {}), after.get(domain, {})
        changed = {
            k: a[k]
            for k in a
            if (k not in b or not same(a[k], b[k])) and not exclusion_for(noise, domain, k, a[k])
        }
        removed += [f"{domain} {k}" for k in b if k not in a]
        if not changed:
            continue
        if domain.startswith(("pmset:", "socketfilterfw")):
            print(f"# {domain}: {fmt(changed)} -> use power.* / networking.applicationFirewall")
            continue
        scope = "CustomSystemPreferences" if domain.startswith("/") else "CustomUserPreferences"
        print(f"system.defaults.{scope}.{json.dumps(canonical_domain(domain))} = {nix_value(changed, 0)};")
    for r in removed:
        print(f"# removed: {r}")


def main():
    p = argparse.ArgumentParser(description="Inventory, capture, and drift-check macOS defaults against nix-darwin.")
    p.add_argument("--profile", default=socket.gethostname().split(".")[0])
    sub = p.add_subparsers(dest="cmd", required=True)
    inv = sub.add_parser("inventory", help="print candidate setting keys (with --all: managed and excluded too)")
    inv.add_argument("--all", action="store_true")
    inv.set_defaults(func=cmd_inventory)
    drift = sub.add_parser("drift", help="print declared keys whose live value differs")
    drift.add_argument("--strict", action="store_true", help="exit 1 when any key drifted")
    drift.set_defaults(func=cmd_drift)
    sub.add_parser("capture", help="diff defaults around a GUI change and print a Nix snippet").set_defaults(func=cmd_capture)
    args = p.parse_args()
    sys.exit(args.func(args) or 0)


if __name__ == "__main__":
    main()
