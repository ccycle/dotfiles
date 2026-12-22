import collections
import os
import re
import subprocess
import sys

root = sys.argv[1]
files = subprocess.run(
    ["git", "-C", root, "ls-files", "--cached", "--others", "--exclude-standard", "*.nix"],
    check=True,
    capture_output=True,
    text=True,
).stdout.split()

sites = collections.defaultdict(list)
for rel in files:
    path = os.path.join(root, rel)
    if not os.path.isfile(path):
        continue
    with open(path) as f:
        for lineno, line in enumerate(f, 1):
            for ref in re.findall(r"(?<![\w./-])(\.{1,2}/[\w./-]*drv\.nix)", line):
                target = os.path.normpath(os.path.join(os.path.dirname(rel), ref))
                sites[target].append(f"{rel}:{lineno}")

duplicated = {t: s for t, s in sites.items() if len(s) > 1}
for target, refs in sorted(duplicated.items()):
    print(f"{target} is built from {len(refs)} places: {', '.join(refs)}")
if duplicated:
    print(
        "❌ Each drv.nix must have one call site. Build it once in flake.nix's `packages` "
        "and consume it as inputs.self.packages.${system}.<name>.",
        file=sys.stderr,
    )
    sys.exit(1)
