#!/usr/bin/env python3
import os
import signal
import subprocess
import sys

TIMEOUT_S = 300


def running(leader):
    rows = subprocess.run(
        ["ps", "-A", "-o", "pid=,ppid=,pgid=,stat=,time=,command="],
        capture_output=True, text=True, errors="replace", check=True,
    ).stdout.splitlines()
    procs = [(row.split(None, 3), row) for row in rows]
    found = {int(f[0]) for f, _ in procs if int(f[2]) == leader} | {leader}
    while True:
        more = {int(f[0]) for f, _ in procs if int(f[1]) in found} - found
        if not more:
            break
        found |= more
    return [(int(f[0]), row) for f, row in procs if int(f[0]) in found]


def kill(pids):
    for pid in pids:
        try:
            os.kill(pid, signal.SIGKILL)
        except ProcessLookupError:
            pass


def main(test):
    for sig in (signal.SIGTERM, signal.SIGHUP):
        signal.signal(sig, lambda signum, _: sys.exit(128 + signum))
    child = subprocess.Popen(
        ["bash", test], stdout=subprocess.PIPE, stderr=subprocess.STDOUT, start_new_session=True,
    )
    try:
        out, _ = child.communicate(timeout=TIMEOUT_S)
    except subprocess.TimeoutExpired:
        procs = running(child.pid)
        kill(pid for pid, _ in procs)
        try:
            out, _ = child.communicate(timeout=5)
        except subprocess.TimeoutExpired as held:
            out = held.output or b""
        sys.stdout.buffer.write(out)
        print(f"\n{test}: timed out after {TIMEOUT_S} s; still running (pid ppid pgid stat time command):")
        print("\n".join(row for _, row in procs))
        return 124
    except BaseException:
        kill(pid for pid, _ in running(child.pid))
        raise
    sys.stdout.buffer.write(out)
    return child.returncode if child.returncode >= 0 else 128 - child.returncode


if __name__ == "__main__":
    sys.exit(main(sys.argv[1]))
