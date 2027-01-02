import http.server
import json
import os
import re
import shlex
import shutil
import ssl
import subprocess
import tempfile
import threading
import time
import tomllib
import unittest
from pathlib import Path

ANSI_RESET = "\033[0m"
ANSI_BOLD = "\033[1m"
ANSI_DIM = "\033[2m"
ANSI_GREEN = "\033[32m"
ANSI_YELLOW = "\033[33m"
ANSI_RED = "\033[31m"
PR_SYNC_TTL_SECONDS = 300

CONTENTS_DIR = Path(__file__).resolve().parents[3]
REAL_GIT = shutil.which("git") or "git"


def contents_cmd():
    override = os.environ.get("HERDR_ATTACHMENTS_CMD")
    if override:
        return shlex.split(override)
    for rel in ("target/release/herdr-attachments", "target/debug/herdr-attachments"):
        candidate = CONTENTS_DIR / rel
        if candidate.is_file() and os.access(candidate, os.X_OK):
            return [str(candidate)]
    found = shutil.which("herdr-attachments")
    if found:
        return [found]
    raise RuntimeError("HERDR_ATTACHMENTS_CMD is not set and no herdr-attachments binary was found")


def status_note(goal: str) -> str:
    return f"Goal: {goal}\nDone: nothing yet\nResult: none yet\nNext: nothing\nWaiting on: nothing"


def init_git_repo(root: Path, branch: str = "main"):
    env = {**os.environ, "GIT_CONFIG_GLOBAL": "/dev/null", "GIT_CONFIG_SYSTEM": "/dev/null"}
    subprocess.run([REAL_GIT, "init", "-b", branch, str(root)], check=True, env=env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    subprocess.run([REAL_GIT, "-C", str(root), "config", "user.email", "test@example.com"], check=True, env=env)
    subprocess.run([REAL_GIT, "-C", str(root), "config", "user.name", "Test"], check=True, env=env)
    (root / "README.md").write_text("hi\n", encoding="utf-8")
    subprocess.run([REAL_GIT, "-C", str(root), "add", "README.md"], check=True, env=env)
    subprocess.run([REAL_GIT, "-C", str(root), "commit", "-m", "init"], check=True, env=env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)


class ForgejoFixtureServer:
    def __init__(self, tmp_dir: Path, host: str = "forgejo.example.internal"):
        self.host = host
        self.routes = {}
        self.requests = []
        self.status_code = 200
        self.body = b"{}"
        key_path = tmp_dir / "forgejo-key.pem"
        cert_path = tmp_dir / "forgejo-cert.pem"
        subprocess.run(
            [
                "openssl",
                "req",
                "-x509",
                "-newkey",
                "rsa:2048",
                "-keyout",
                str(key_path),
                "-out",
                str(cert_path),
                "-days",
                "1",
                "-nodes",
                "-subj",
                f"/CN={host}",
            ],
            check=True,
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
        )
        owner = self

        class Handler(http.server.BaseHTTPRequestHandler):
            def do_GET(self):
                owner.requests.append(self.path)
                if self.path in owner.routes:
                    code, payload = owner.routes[self.path]
                else:
                    code, payload = owner.status_code, owner.body
                self.send_response(code)
                self.send_header("Content-Type", "application/json")
                self.end_headers()
                self.wfile.write(payload)

            def log_message(self, *args):
                pass

        self.server = http.server.HTTPServer(("127.0.0.1", 0), Handler)
        ctx = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
        ctx.load_cert_chain(str(cert_path), str(key_path))
        self.server.socket = ctx.wrap_socket(self.server.socket, server_side=True)
        self.port = self.server.server_address[1]
        self.thread = threading.Thread(target=self.server.serve_forever, daemon=True)
        self.thread.start()

    def set_json(self, path: str, obj: dict, status: int = 200):
        self.routes[path] = (status, json.dumps(obj).encode("utf-8"))

    def set_status(self, path: str, status: int, body: bytes = b"error"):
        self.routes[path] = (status, body)

    def write_curlrc(self, home_dir: Path):
        (home_dir / ".curlrc").write_text(
            f"insecure\nconnect-to = {self.host}:443:127.0.0.1:{self.port}\n",
            encoding="utf-8",
        )

    def close(self):
        self.server.shutdown()
        self.server.server_close()


class AttachmentsCLITests(unittest.TestCase):
    def setUp(self):
        self.cmd = contents_cmd()
        self.tmp = tempfile.TemporaryDirectory()
        self.root = Path(self.tmp.name)
        self.home_dir = self.root / "home"
        self.home_dir.mkdir(parents=True, exist_ok=True)
        self.state_dir = self.root / "state"
        self.bin_dir = self.root / "bin"
        self.bin_dir.mkdir(parents=True, exist_ok=True)
        self.herdr_log = self.root / "herdr.log"
        self.gh_log = self.root / "gh.log"
        self.gh_response_file = self.root / "gh-response.json"
        self.gh_exit_file = self.root / "gh-exit.txt"
        self.fzf_argv_file = self.root / "fzf-argv.json"
        self.fzf_stdin_file = self.root / "fzf-stdin.txt"
        self.workspaces_file = self.root / "workspaces.json"
        self.workspaces_file.write_text('{"result":{"workspaces":[]}}', encoding="utf-8")
        self.agents_file = self.root / "agents.json"
        self.agents_file.write_text('{"result":{"agents":[]}}', encoding="utf-8")
        self.gh_exit_file.write_text("1", encoding="utf-8")
        self.gh_response_file.write_text("", encoding="utf-8")

        herdr_stub = self.bin_dir / "herdr"
        herdr_stub.write_text(
            f"""#!/usr/bin/env bash
printf '%s\\n' "$*" >> "{self.herdr_log}"
case "$1 $2" in
  "workspace list") cat "{self.workspaces_file}" ;;
  "workspace get")
    jq -c --arg id "$3" '.result.workspaces[] | select(.workspace_id == $id) | {{result: .}}' "{self.workspaces_file}" 2>/dev/null || echo '{{}}'
    ;;
  "agent list") cat "{self.agents_file}" ;;
  "agent get") jq -c --arg id "$3" '.result.agents[] | select(.pane_id == $id) | {{result: {{agent: .}}}}' "{self.agents_file}" ;;
  "agent prompt") printf '%s' "$4" > "{self.root}/prompt.txt"; exit "$(cat "{self.root}/prompt-exit.txt" 2>/dev/null || echo 0)" ;;
  "agent read") echo "agent answer" ;;
  *) echo '{{}}' ;;
esac
""",
            encoding="utf-8",
        )
        herdr_stub.chmod(0o755)

        gh_stub = self.bin_dir / "gh"
        gh_stub.write_text(
            f"""#!/usr/bin/env bash
printf '%s\\n' "$*" >> "{self.gh_log}"
rc="$(cat "{self.gh_exit_file}")"
if [ "$rc" = "0" ]; then
  cat "{self.gh_response_file}"
fi
exit "$rc"
""",
            encoding="utf-8",
        )
        gh_stub.chmod(0o755)

        self.gitconfig = self.root / "gitconfig"
        self.gitconfig.write_text("", encoding="utf-8")
        (self.home_dir / ".curlrc").write_text("proxy = http://127.0.0.1:1\n", encoding="utf-8")
        self.config_dir = self.home_dir / ".config" / "herdr" / "plugins" / "config" / "herdr-attachments"
        self.config_dir.mkdir(parents=True, exist_ok=True)
        self.config_file = self.config_dir / "config.toml"
        self.write_config()

        self.base_env = {
            **os.environ,
            "HOME": str(self.home_dir),
            "PATH": f"{self.bin_dir}:{os.environ.get('PATH', '')}",
            "HERDR_ATTACHMENTS_STATE_DIR": str(self.state_dir),
            "HERDR_PLUGIN_CONFIG_DIR": str(self.config_dir),
            "HERDR_BIN_PATH": str(herdr_stub),
            "HERDR_WORKSPACE_ID": "",
            "GIT_CONFIG_GLOBAL": str(self.gitconfig),
            "GIT_CONFIG_SYSTEM": "/dev/null",
        }

    def tearDown(self):
        self.tmp.cleanup()

    def write_config(
        self,
        *,
        on_focus=True,
        ttl_seconds=PR_SYNC_TTL_SECONDS,
        show_progress=True,
        default_mode="current",
    ):
        self.config_file.write_text(
            f"""[sync]
on_focus = {"true" if on_focus else "false"}
ttl_seconds = {ttl_seconds}
show_progress = {"true" if show_progress else "false"}

[picker]
default_mode = "{default_mode}"

[forges."forgejo.example.internal"]
cli = "fj"

[forges."forgejo.mac-mini-m4-pro.internal"]
cli = "fj"

[forges."github.com"]
cli = "gh"
""",
            encoding="utf-8",
        )

    def run_cli(self, args, *, env_extra=None, stdin_text=None, check=True):
        env = {**self.base_env, **(env_extra or {})}
        proc = subprocess.run(
            [*self.cmd, *args],
            env=env,
            input=stdin_text,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
            check=False,
        )
        if check and proc.returncode != 0:
            self.fail(f"CLI failed (rc={proc.returncode}): {args}\nstdout:\n{proc.stdout}\nstderr:\n{proc.stderr}")
        return proc

    def install_fzf_stub(self, stdout_text="", exit_code=1):
        fzf_stub = self.bin_dir / "fzf"
        fzf_stub.write_text(
            f"""#!/usr/bin/env python3
import json, sys
with open({str(self.fzf_argv_file)!r}, "w", encoding="utf-8") as fh:
    json.dump(["fzf", *sys.argv[1:]], fh)
with open({str(self.fzf_stdin_file)!r}, "w", encoding="utf-8") as fh:
    fh.write(sys.stdin.read())
sys.stdout.write({stdout_text!r})
sys.exit({exit_code})
""",
            encoding="utf-8",
        )
        fzf_stub.chmod(0o755)

    def install_git_spy(self):
        git_log = self.root / "git.log"
        git_stub = self.bin_dir / "git"
        git_stub.write_text(
            f"""#!/usr/bin/env bash
printf '%s\\n' "$*" >> "{git_log}"
exec "{REAL_GIT}" "$@"
""",
            encoding="utf-8",
        )
        git_stub.chmod(0o755)
        return git_log

    def set_gh_response(self, payload):
        if payload is None:
            self.gh_exit_file.write_text("1", encoding="utf-8")
            self.gh_response_file.write_text("", encoding="utf-8")
        else:
            self.gh_exit_file.write_text("0", encoding="utf-8")
            self.gh_response_file.write_text(json.dumps(payload), encoding="utf-8")

    def gh_calls(self):
        if not self.gh_log.exists():
            return []
        return [line for line in self.gh_log.read_text(encoding="utf-8").splitlines() if line]

    def write_workspaces(self, workspaces):
        self.workspaces_file.write_text(json.dumps({"result": {"workspaces": workspaces}}), encoding="utf-8")

    def entries_dir(self):
        return self.state_dir / "entries"

    def load_entry(self, entry_key):
        path = self.entries_dir() / f"{entry_key}.json"
        if not path.exists():
            return None
        return json.loads(path.read_text(encoding="utf-8"))

    def write_entry(self, entry):
        self.entries_dir().mkdir(parents=True, exist_ok=True)
        (self.entries_dir() / f"{entry['entry_key']}.json").write_text(json.dumps(entry), encoding="utf-8")

    def make_repo_with_worktree(self):
        repo = self.root / "repo"
        init_git_repo(repo, "main")
        wt = self.root / "wt-feat"
        env = {**os.environ, "GIT_CONFIG_GLOBAL": "/dev/null", "GIT_CONFIG_SYSTEM": "/dev/null"}
        subprocess.run([REAL_GIT, "-C", str(repo), "worktree", "add", "-b", "feat", str(wt)], check=True, env=env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        return repo, wt

    def herdr_calls(self, prefix):
        if not self.herdr_log.exists():
            return 0
        return sum(1 for line in self.herdr_log.read_text(encoding="utf-8").splitlines() if line.startswith(prefix))

    def test_normalize_url(self):
        repo = self.root / "repo"
        init_git_repo(repo, "main")

        def add_one(url):
            out = self.run_cli(["add", "--cwd", str(repo), url, "--json"]).stdout
            return json.loads(out)["link"]

        pr = add_one("https://forgejo.mac-mini-m4-pro.internal/ccycle/dotfiles/pulls/184/files#diff-1")
        self.assertEqual(pr["kind"], "pr")
        self.assertEqual(pr["ref"], "PR#184")
        self.assertEqual(pr["norm_url"], "forgejo.mac-mini-m4-pro.internal/ccycle/dotfiles/pulls/184")

        gh_pr = add_one("https://github.com/org/repo/pull/42/commits?w=1")
        self.assertEqual(gh_pr["kind"], "pr")
        self.assertEqual(gh_pr["ref"], "PR#42")
        self.assertEqual(gh_pr["norm_url"], "github.com/org/repo/pull/42")

        issue = add_one("https://github.com/org/repo/issues/99#issuecomment-12")
        self.assertEqual(issue["kind"], "issue")
        self.assertEqual(issue["ref"], "Issue#99")
        self.assertEqual(issue["norm_url"], "github.com/org/repo/issues/99")

        rep = add_one("https://reports.mac-mini-m4-pro.internal/agent-reports/dotfiles/a.html")
        self.assertEqual(rep["kind"], "report")

        prev = add_one("https://slug.grafana.mac-mini-m4-pro.internal")
        self.assertEqual(prev["kind"], "preview")

        obs = add_one("obsidian://open?vault=zettelkasten&file=test")
        self.assertEqual(obs["kind"], "note")

        md = add_one("file:///tmp/design.md")
        self.assertEqual(md["kind"], "note")

        bad_scheme = self.run_cli(["add", "--cwd", str(repo), "javascript:alert(1)"], check=False)
        self.assertNotEqual(bad_scheme.returncode, 0)
        bad_nl = self.run_cli(["add", "--cwd", str(repo), "https://example.com\nfoo"], check=False)
        self.assertNotEqual(bad_nl.returncode, 0)

    def test_linear_issue_url_inference_dedupe_and_badge(self):
        repo = self.root / "repo"
        init_git_repo(repo, "feat")
        self.write_workspaces([
            {"workspace_id": "w1", "label": "feat", "worktree": {"checkout_path": str(repo), "repo_key": str(repo / ".git")}},
        ])
        base = "https://linear.app/acme/issue/ABC-123"
        for url in (f"{base}/fix-the-thing", base, f"{base}?comment=1", "https://linear.app/acme/issue/abc-123/renamed#c"):
            link = json.loads(self.run_cli(["add", "--cwd", str(repo), url, "--json"]).stdout)["link"]
            self.assertEqual((link["kind"], link["ref"]), ("issue", "ABC-123"))
            self.assertEqual(link["norm_url"], "linear.app/acme/issue/ABC-123")
        shown = json.loads(self.run_cli(["show", "--cwd", str(repo), "--json"]).stdout)
        self.assertEqual(len(shown["links"]), 1)
        self.assertIn("workspace report-metadata w1 --source herdr-attachments --token links_ref=ABC-123", self.herdr_log.read_text(encoding="utf-8"))

    def test_two_repos_same_branch_distinct_keys_and_cwd_override(self):
        repo_a = self.root / "repo-a"
        repo_b = self.root / "repo-b"
        init_git_repo(repo_a, "feat-x")
        init_git_repo(repo_b, "feat-x")
        self.write_workspaces([{"workspace_id": "wTOP", "label": "top", "agent_status": "idle"}])

        ctx_a = json.loads(self.run_cli(["show", "--cwd", str(repo_a), "--json"], env_extra={"HERDR_WORKSPACE_ID": "wTOP"}).stdout)
        ctx_b = json.loads(self.run_cli(["show", "--cwd", str(repo_b), "--json"], env_extra={"HERDR_WORKSPACE_ID": "wTOP"}).stdout)
        ctx_top = json.loads(self.run_cli(["show", "--json"], env_extra={"HERDR_WORKSPACE_ID": "wTOP"}).stdout)

        self.assertNotEqual(ctx_a["entry_key"], ctx_b["entry_key"])
        self.assertEqual(ctx_top["entry_key"], "ws__top")

    def setup_reply(self, agent_status="idle", second_open=False):
        repo = self.root / "dotfiles"
        init_git_repo(repo, "main")
        git_env = {**os.environ, "GIT_CONFIG_GLOBAL": "/dev/null", "GIT_CONFIG_SYSTEM": "/dev/null"}
        workspaces = []
        for i, branch in enumerate(["feat-a", "feat-b"]):
            wt = self.root / branch
            subprocess.run([REAL_GIT, "-C", str(repo), "worktree", "add", "-b", branch, str(wt)], check=True, env=git_env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
            if i == 0 or second_open:
                workspaces.append({"workspace_id": f"w{i}", "label": branch, "agent_status": agent_status,
                                   "worktree": {"checkout_path": str(wt), "repo_key": str(repo / ".git"), "repo_name": "dotfiles"}})
            self.run_cli(["add", "--cwd", str(wt), "https://forgejo.example.internal/o/r/pulls/630"])
        self.write_workspaces(workspaces)
        agents = [{"pane_id": "w0:p1", "workspace_id": "w0", "cwd": str(self.root / "feat-a"), "agent_status": agent_status},
                  {"pane_id": "w0:p2", "workspace_id": "w0", "cwd": str(self.root), "agent_status": "working"}]
        self.agents_file.write_text(json.dumps({"result": {"agents": agents}}), encoding="utf-8")

    def test_reply_sends_stdin_to_the_agent_of_the_workspace_owning_a_pr_subpath(self):
        self.setup_reply()
        proc = self.run_cli(["reply", "https://forgejo.example.internal/o/r/pulls/630/files#diff-1", "--wait", "1"], stdin_text="please rebase\n")
        self.assertEqual((self.root / "prompt.txt").read_text(encoding="utf-8"), "please rebase")
        self.assertIn("Sent to w0:p1 in feat-a (branch feat-a, open)", proc.stdout)
        self.assertIn("agent answer", proc.stdout)
        self.assertEqual(self.herdr_calls("agent wait w0:p1"), 1)

    def test_reply_without_match_or_with_several_open_matches_lists_candidates(self):
        self.setup_reply()
        none = self.run_cli(["reply", "https://forgejo.example.internal/o/r/pulls/63"], stdin_text="x", check=False)
        self.assertNotEqual(none.returncode, 0)
        self.assertIn("no workspace has this link", none.stderr)
        self.agents_file.write_text('{"result":{"agents":[]}}', encoding="utf-8")
        self.write_workspaces([])
        closed = self.run_cli(["reply", "https://forgejo.example.internal/o/r/pulls/630"], stdin_text="x", check=False)
        self.assertNotEqual(closed.returncode, 0)
        self.assertIn("no open workspace", closed.stderr)
        self.assertIn("feat-a (branch feat-a, closed_worktree)", closed.stderr)

        self.assertFalse((self.root / "prompt.txt").exists())

    def test_reply_with_several_open_matches_lists_candidates(self):
        self.setup_reply(second_open=True)
        many = self.run_cli(["reply", "https://forgejo.example.internal/o/r/pulls/630"], stdin_text="x", check=False)
        self.assertNotEqual(many.returncode, 0)
        self.assertIn("2 open workspaces", many.stderr)
        self.assertIn("feat-a (branch feat-a, open)", many.stderr)
        self.assertIn("feat-b (branch feat-b, open)", many.stderr)

    def test_reply_refuses_busy_agent_empty_message_and_unaccepted_prompt(self):
        self.setup_reply(agent_status="blocked")
        busy = self.run_cli(["reply", "https://forgejo.example.internal/o/r/pulls/630"], stdin_text="x", check=False)
        self.assertNotEqual(busy.returncode, 0)
        self.assertIn("is blocked; try again when it is idle", busy.stderr)
        self.assertEqual(self.herdr_calls("agent prompt"), 0)

        self.agents_file.write_text(self.agents_file.read_text(encoding="utf-8").replace('"blocked"', '"done"'), encoding="utf-8")
        empty = self.run_cli(["reply", "https://forgejo.example.internal/o/r/pulls/630"], stdin_text="  \n", check=False)
        self.assertIn("message on stdin is empty", empty.stderr)

        (self.root / "prompt-exit.txt").write_text("1", encoding="utf-8")
        stalled = self.run_cli(["reply", "https://forgejo.example.internal/o/r/pulls/630"], stdin_text="x", check=False)
        self.assertNotEqual(stalled.returncode, 0)
        self.assertIn("did not start on the message", stalled.stderr)

    def test_add_dedup_find_and_lifecycle(self):
        repo = self.root / "dotfiles"
        init_git_repo(repo, "main")
        wt_open = self.root / "wt-open"
        wt_closed = self.root / "wt-closed"
        wt_removed = self.root / "wt-removed"
        git_env = {**os.environ, "GIT_CONFIG_GLOBAL": "/dev/null", "GIT_CONFIG_SYSTEM": "/dev/null"}
        subprocess.run([REAL_GIT, "-C", str(repo), "worktree", "add", "-b", "fix-ci", str(wt_open)], check=True, env=git_env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        subprocess.run([REAL_GIT, "-C", str(repo), "worktree", "add", "-b", "old-feat", str(wt_closed)], check=True, env=git_env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        subprocess.run([REAL_GIT, "-C", str(repo), "worktree", "add", "-b", "gone-feat", str(wt_removed)], check=True, env=git_env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)

        self.write_workspaces([
            {
                "workspace_id": "w1",
                "label": "fix-ci",
                "agent_status": "working",
                "focused": True,
                "worktree": {
                    "checkout_path": str(wt_open),
                    "repo_key": str(repo / ".git"),
                    "repo_name": "dotfiles",
                },
            }
        ])

        self.run_cli(["set-summary", "--cwd", str(wt_open), "Repair CI check"])
        self.run_cli(["add", "--cwd", str(wt_open), "https://forgejo.mac-mini-m4-pro.internal/ccycle/dotfiles/pulls/200", "--title", "Fix CI"])
        self.run_cli(["add", "--cwd", str(wt_open), "https://forgejo.mac-mini-m4-pro.internal/ccycle/dotfiles/pulls/200/files#diff-2"])
        self.run_cli(["add", "--cwd", str(wt_open), "https://reports.mac-mini-m4-pro.internal/agent-reports/dotfiles/r.html", "--title", "Report"])

        self.run_cli(["add", "--cwd", str(wt_closed), "https://github.com/org/repo/issues/55", "--title", "Closed WT issue"])
        self.run_cli(["add", "--cwd", str(wt_removed), "https://github.com/org/repo/issues/77", "--title", "Removed WT issue"])
        subprocess.run([REAL_GIT, "-C", str(repo), "worktree", "remove", "--force", str(wt_removed)], check=True, env=git_env)

        shown = json.loads(self.run_cli(["show", "--cwd", str(wt_open), "--json"]).stdout)
        self.assertEqual(len(shown["links"]), 2)
        self.assertEqual(shown["summary"], "Repair CI check")
        self.assertIn("workspace report-metadata w1 --source herdr-attachments --token links_ref=PR#200 +1", self.herdr_log.read_text(encoding="utf-8"))

        found = json.loads(self.run_cli(["find", "--json", "https://forgejo.mac-mini-m4-pro.internal/ccycle/dotfiles/pulls/200/commits"]).stdout)
        self.assertEqual(len(found), 1)
        self.assertEqual(found[0]["workspace_id"], "w1")
        self.assertEqual(found[0]["live_status"], "open")

        self.assertEqual(json.loads(self.run_cli(["find", "--json", "issues/77"]).stdout), [])

        arch_found = json.loads(self.run_cli(["find", "--archived", "--json", "issues/77"]).stdout)
        self.assertEqual(len(arch_found), 1)
        self.assertEqual(arch_found[0]["live_status"], "removed")

        all_state_file = self.root / "all-state.json"
        all_state_file.write_text(json.dumps({"mode": "all", "archived": False, "current_key": shown["entry_key"], "current_ws": "w1"}), encoding="utf-8")
        lines = self.run_cli(["picker-lines", "--state-file", str(all_state_file)]).stdout.splitlines()
        self.assertTrue(any("PR#200" in l for l in lines))
        self.assertTrue(any("Issue#55" in l for l in lines))
        self.assertFalse(any("Issue#77" in l for l in lines))

        self.run_cli(["picker-action", "--state-file", str(all_state_file), "default", shown["entry_key"], "link", "", "w1", str(wt_open), "open"])
        self.assertIn("workspace focus w1", self.herdr_log.read_text(encoding="utf-8"))

        self.run_cli(["picker-action", "--state-file", str(all_state_file), "default", "x", "link", "", "", os.path.realpath(str(wt_closed)), "closed_worktree"])
        self.assertIn(f"worktree open --path {os.path.realpath(str(wt_closed))} --focus", self.herdr_log.read_text(encoding="utf-8"))

        note_file = Path(self.run_cli(["note", "--cwd", str(wt_open), status_note("Investigation note body")]).stdout.strip())
        self.run_cli(["note", "--cwd", str(wt_open), "--append", "Second line needle_token"])
        note_content = note_file.read_text(encoding="utf-8")
        self.assertIn("Investigation note body", note_content)
        self.assertIn("Second line needle_token", note_content)

        cur_state_file = self.root / "cur-state.json"
        cur_state_file.write_text(json.dumps({"mode": "current", "archived": False, "current_key": shown["entry_key"], "current_ws": "w1"}), encoding="utf-8")
        current_lines = self.run_cli(["picker-lines", "--state-file", str(cur_state_file)]).stdout.splitlines()
        all_lines = self.run_cli(["picker-lines", "--state-file", str(all_state_file)]).stdout.splitlines()
        self.assertTrue(any("needle_token" in l for l in current_lines))
        self.assertTrue(any("needle_token" in l for l in all_lines))

        fzf = shutil.which("fzf")
        if fzf:
            for lines_ in (current_lines, all_lines):
                proc = subprocess.run(
                    [fzf, "--ansi", "--no-hscroll", "--filter=needle_token", "--delimiter=\t", "--with-nth=7.."],
                    input="\n".join(lines_) + "\n",
                    stdout=subprocess.PIPE,
                    text=True,
                    check=False,
                )
                self.assertEqual(proc.returncode, 0)
                self.assertIn("needle_token", proc.stdout)

        self.install_fzf_stub()
        self.run_cli(["picker", "--cwd", str(wt_open)])
        fzf_cmd = json.loads(self.fzf_argv_file.read_text(encoding="utf-8"))
        self.assertIn("--no-hscroll", fzf_cmd)
        self.assertIn("--with-nth=7..", fzf_cmd)

        self.run_cli(["remove", "--cwd", str(wt_open), "https://reports.mac-mini-m4-pro.internal/agent-reports/dotfiles/r.html"])
        shown2 = json.loads(self.run_cli(["show", "--cwd", str(wt_open), "--json"]).stdout)
        self.assertEqual(len(shown2["links"]), 1)
        self.assertIn("workspace report-metadata w1 --source herdr-attachments --token links_ref=PR#200 --clear-token pr_attention", self.herdr_log.read_text(encoding="utf-8"))

    def test_fast_git_branch_reads_head_without_git_subprocess(self):
        repo, wt = self.make_repo_with_worktree()
        wt_det = self.root / "wt-det"
        git_env = {**os.environ, "GIT_CONFIG_GLOBAL": "/dev/null", "GIT_CONFIG_SYSTEM": "/dev/null"}
        subprocess.run([REAL_GIT, "-C", str(repo), "worktree", "add", "--detach", str(wt_det)], check=True, env=git_env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        repo_key = os.path.realpath(str(repo / ".git"))
        self.write_workspaces([
            {"workspace_id": "w1", "label": "main", "worktree": {"checkout_path": str(repo), "repo_key": str(repo / ".git")}},
            {"workspace_id": "w2", "label": "feat", "worktree": {"checkout_path": str(wt), "repo_key": str(repo / ".git")}},
            {"workspace_id": "w3", "label": "det", "worktree": {"checkout_path": str(wt_det), "repo_key": str(repo / ".git")}},
        ])
        self.write_entry({"entry_key": "m", "repo_key": repo_key, "branch": "main", "checkout_path": "/nonexistent/m", "links": [{"url": "https://github.com/o/r/pull/1", "ref": "PR#1", "kind": "pr"}]})
        self.write_entry({"entry_key": "f", "repo_key": repo_key, "branch": "feat", "checkout_path": "/nonexistent/f", "links": [{"url": "https://github.com/o/r/pull/2", "ref": "PR#2", "kind": "pr"}]})
        state_file = self.root / "state.json"
        state_file.write_text(json.dumps({"mode": "all", "archived": True, "current_key": "m"}), encoding="utf-8")

        git_log = self.install_git_spy()
        lines = self.run_cli(["picker-lines", "--state-file", str(state_file)]).stdout.splitlines()
        self.assertFalse(git_log.exists(), f"unexpected git calls: {git_log.read_text() if git_log.exists() else ''}")
        by_key = {line.split("\t")[0]: line.split("\t") for line in lines}
        self.assertEqual(by_key["m"][3], "w1")
        self.assertEqual(by_key["f"][3], "w2")

        reftable_dir = self.root / "reftable-sim"
        (reftable_dir / ".git").mkdir(parents=True)
        (reftable_dir / ".git" / "HEAD").write_text("ref: refs/heads/.invalid\n", encoding="utf-8")
        self.write_workspaces([
            {"workspace_id": "w4", "label": "rt", "worktree": {"checkout_path": str(reftable_dir), "repo_key": str(reftable_dir / ".git")}},
        ])
        self.run_cli(["picker-lines", "--state-file", str(state_file)])
        self.assertTrue(git_log.exists())
        self.assertIn("branch --show-current", git_log.read_text(encoding="utf-8"))

    def test_all_mode_indexes_workspaces_once_and_matches_by_repo_branch(self):
        repo, wt = self.make_repo_with_worktree()
        repo_key = os.path.realpath(str(repo / ".git"))
        self.write_workspaces([
            {"workspace_id": "w1", "label": "feat", "agent_status": "blocked", "worktree": {"checkout_path": str(wt), "repo_key": str(repo / ".git")}},
            {"workspace_id": "w2", "label": "main", "agent_status": "idle", "worktree": {"checkout_path": str(repo), "repo_key": str(repo / ".git")}},
            {"workspace_id": "w3", "label": "scratch", "agent_status": "working"},
        ])
        for i in range(20):
            self.write_entry({"entry_key": f"gone-{i}", "repo_key": repo_key, "branch": f"gone-{i}", "checkout_path": f"/nonexistent/gone-{i}", "links": [{"url": f"https://github.com/o/r/issues/{i}", "ref": f"Issue#{i}", "kind": "issue"}]})
        self.write_entry({"entry_key": "moved-feat", "repo_key": repo_key, "branch": "feat", "checkout_path": "/nonexistent/old-feat", "links": [{"url": "https://github.com/o/r/pull/1", "ref": "PR#1", "kind": "pr"}]})
        self.write_entry({"entry_key": "main", "repo_key": repo_key, "branch": "main", "checkout_path": str(repo), "summary": "main summary", "links": []})
        self.write_entry({"entry_key": "ws__scratch", "workspace_label": "scratch", "summary": "scratch summary", "links": []})

        state_file = self.root / "state.json"
        state_file.write_text(json.dumps({"mode": "all", "archived": True, "current_key": "main"}), encoding="utf-8")
        git_log = self.install_git_spy()
        lines = self.run_cli(["picker-lines", "--state-file", str(state_file)]).stdout.splitlines()
        self.assertFalse(git_log.exists())
        self.assertEqual(self.herdr_calls("workspace list"), 1)

        by_key = {line.split("\t")[0]: line.split("\t") for line in lines}
        self.assertEqual(by_key["moved-feat"][3], "w1")
        self.assertEqual(by_key["moved-feat"][5], "open")
        self.assertEqual(by_key["main"][3], "w2")
        self.assertEqual(by_key["ws__scratch"][3], "w3")
        self.assertEqual(by_key["gone-0"][5], "removed")

        R, B = ANSI_RESET, ANSI_BOLD
        self.assertIn(f"{ANSI_RED}●{R} {B}feat{R}", by_key["moved-feat"][6])
        self.assertIn(f"{ANSI_GREEN}○{R} {B}main{R}", by_key["main"][6])
        self.assertIn(f"{ANSI_YELLOW}●{R} {B}scratch{R}", by_key["ws__scratch"][6])
        self.assertIn(f"{ANSI_DIM}·{R} {B}gone-0{R}", by_key["gone-0"][6])
        self.assertFalse(any("[blocked]" in line or "[idle]" in line for line in lines))

        preview = self.run_cli(["preview", "moved-feat"]).stdout
        self.assertIn(f"{ANSI_RED}●{R} {B}feat{R}  {ANSI_RED}[blocked]{R}", preview)

    def test_picker_toggle_writes_lines_and_header_files(self):
        self.write_entry({"entry_key": "ws__scratch", "workspace_label": "scratch", "summary": "hello", "links": []})
        state_file = self.root / "state.json"
        lines_file = self.root / "lines.txt"
        header_file = self.root / "header.txt"
        state_file.write_text(json.dumps({"mode": "current", "current_key": "ws__scratch"}), encoding="utf-8")
        self.run_cli(["picker-toggle", "--state-file", str(state_file), "--lines-file", str(lines_file), "--header-file", str(header_file), "mode"])
        state = json.loads(state_file.read_text(encoding="utf-8"))
        self.assertEqual(state["mode"], "all")
        expected_lines = self.run_cli(["picker-lines", "--state-file", str(state_file)]).stdout
        self.assertEqual(lines_file.read_text(encoding="utf-8"), expected_lines)
        self.assertIn("ALL WORKSPACES", header_file.read_text(encoding="utf-8"))
        self.assertIn("ctrl-a/l/d: add/edit/delete link", header_file.read_text(encoding="utf-8"))

    def test_edit_link_and_remove_link_from_entry(self):
        repo = self.root / "repo"
        init_git_repo(repo, "feat")
        self.run_cli(["add", "--cwd", str(repo), "https://github.com/o/r/pull/1", "--title", "PR one"])
        self.run_cli(["add", "--cwd", str(repo), "https://github.com/o/r/issues/2", "--title", "Issue two"])

        bad_kind = self.run_cli(["edit", "--cwd", str(repo), "https://github.com/o/r/pull/1", "--kind", "bogus", "--title", "x"], check=False)
        self.assertNotEqual(bad_kind.returncode, 0)
        shown = json.loads(self.run_cli(["show", "--cwd", str(repo), "--json"]).stdout)
        self.assertEqual(shown["links"][0]["title"], "PR one")

        missing = self.run_cli(["edit", "--cwd", str(repo), "https://github.com/o/r/pull/404"], check=False)
        self.assertNotEqual(missing.returncode, 0)

        edited = json.loads(self.run_cli(["edit", "--cwd", str(repo), "https://github.com/o/r/pull/1", "--url", "https://github.com/o/r/pull/3", "--kind", "pr", "--title", "PR three", "--json"]).stdout)["link"]
        self.assertEqual((edited["url"], edited["norm_url"], edited["ref"], edited["title"]), ("https://github.com/o/r/pull/3", "github.com/o/r/pull/3", "PR#3", "PR three"))
        self.assertEqual(len(json.loads(self.run_cli(["show", "--cwd", str(repo), "--json"]).stdout)["links"]), 2)

        merged = json.loads(self.run_cli(["edit", "--cwd", str(repo), "https://github.com/o/r/pull/3", "--url", "https://github.com/o/r/issues/2#top", "--kind", "issue", "--title", "Merged", "--json"]).stdout)["link"]
        self.assertEqual((merged["norm_url"], merged["ref"], merged["title"]), ("github.com/o/r/issues/2", "Issue#2", "Merged"))
        self.assertEqual(len(json.loads(self.run_cli(["show", "--cwd", str(repo), "--json"]).stdout)["links"]), 1)

        rem0 = json.loads(self.run_cli(["remove", "--cwd", str(repo), "https://github.com/o/r/pull/999", "--json"]).stdout)
        self.assertEqual(rem0["removed"], 0)
        rem1 = json.loads(self.run_cli(["remove", "--cwd", str(repo), "https://github.com/o/r/issues/2/files", "--json"]).stdout)
        self.assertEqual(rem1["removed"], 1)
        self.assertEqual(json.loads(self.run_cli(["show", "--cwd", str(repo), "--json"]).stdout)["links"], [])

    def test_pr_state_normalization(self):
        repo = self.root / "repo"
        init_git_repo(repo, "feat")
        gh_cases = [
            ({"state": "OPEN", "isDraft": True}, "draft"),
            ({"state": "OPEN", "isDraft": False}, "open"),
            ({"state": "MERGED", "isDraft": False}, "merged"),
            ({"state": "CLOSED", "isDraft": False}, "closed"),
        ]
        for idx, (payload, expected) in enumerate(gh_cases, 1):
            self.set_gh_response(payload)
            link = json.loads(self.run_cli(["add", "--cwd", str(repo), f"https://github.com/o/r/pull/{idx}", "--json"]).stdout)["link"]
            self.assertEqual(link["pr_state"], expected)

        srv = ForgejoFixtureServer(self.root)
        self.addCleanup(srv.close)
        srv.write_curlrc(self.home_dir)
        fj_cases = [
            ({"state": "open", "draft": True, "merged": False}, "draft"),
            ({"state": "open", "draft": False, "merged": False}, "open"),
            ({"state": "closed", "draft": False, "merged": True}, "merged"),
            ({"state": "closed", "draft": False, "merged": False}, "closed"),
        ]
        for idx, (payload, expected) in enumerate(fj_cases, 10):
            srv.set_json(f"/api/v1/repos/o/r/pulls/{idx}", payload)
            link = json.loads(self.run_cli(["add", "--cwd", str(repo), f"https://{srv.host}/o/r/pulls/{idx}", "--json"]).stdout)["link"]
            self.assertEqual(link["pr_state"], expected)

    def test_sync_reports_pr_state_token(self):
        repo = self.root / "repo"
        init_git_repo(repo, "feat")
        self.write_workspaces([
            {"workspace_id": "w5", "label": "feat", "worktree": {"checkout_path": str(repo), "repo_key": str(repo / ".git")}},
        ])
        url = "https://github.com/o/r/pull/9"
        self.set_gh_response({"state": "OPEN", "isDraft": True})
        self.run_cli(["add", "--cwd", str(repo), url, "--title", "Feat"])
        def last_badge_report():
            return [l for l in self.herdr_log.read_text(encoding="utf-8").splitlines() if "--source herdr-attachments " in l][-1]

        self.assertTrue(
            last_badge_report().endswith(
                "--clear-token links_ref --clear-token pr_attention --clear-token pr_comments --token pr_waiting=PR#9 --clear-token pr_ready --clear-token pr_merged --clear-token pr_inactive"
            )
        )

        self.gh_log.write_text("", encoding="utf-8")
        self.set_gh_response({"state": "MERGED", "isDraft": False})
        synced = json.loads(self.run_cli(["sync", "--force", "--cwd", str(repo), "--json"]).stdout)
        self.assertEqual(len(self.gh_calls()), 1)
        self.assertEqual(synced["entry"]["links"][0]["pr_state"], "merged")
        self.assertTrue(
            last_badge_report().endswith(
                "--clear-token links_ref --clear-token pr_attention --clear-token pr_comments --clear-token pr_waiting --clear-token pr_ready --token pr_merged=PR#9 --clear-token pr_inactive"
            )
        )

        entry_key = synced["entry"]["entry_key"]
        entry = self.load_entry(entry_key)
        del entry["links"][0]["pr_state"]
        self.write_entry(entry)
        self.set_gh_response(None)
        self.write_workspaces([
            {"workspace_id": "w5", "label": "feat", "tokens": {"pr_merged": "PR#9"}, "worktree": {"checkout_path": str(repo), "repo_key": str(repo / ".git")}},
        ])
        self.run_cli(["sync", "--force", "--cwd", str(repo)])
        self.assertTrue(
            last_badge_report().endswith(
                "--token links_ref=PR#9 --clear-token pr_attention --clear-token pr_comments --clear-token pr_waiting --clear-token pr_ready --clear-token pr_merged --clear-token pr_inactive"
            )
        )

    def test_gh_lookup_uses_direnv_env_of_workspace_dir(self):
        account_log = self.root / "gh-account.log"
        gh_stub = self.bin_dir / "gh"
        gh_stub.write_text(
            f"""#!/usr/bin/env bash
printf '%s %s\\n' "${{GH_TOKEN:-none}}" "$PWD" >> "{account_log}"
echo '{{"state":"OPEN","isDraft":false}}'
""",
            encoding="utf-8",
        )
        direnv_stub = self.bin_dir / "direnv"
        direnv_stub.write_text(
            """#!/usr/bin/env bash
[ "$1 $2" = "export json" ] || exit 2
if [ -f .envrc ]; then echo '{"GH_TOKEN":"dir-account","DIRENV_DIR":"-'"$PWD"'"}'; fi
""",
            encoding="utf-8",
        )
        direnv_stub.chmod(0o755)
        plain = self.root / "plain"
        init_git_repo(plain, "feat")
        envrc = self.root / "envrc"
        init_git_repo(envrc, "feat")
        (envrc / ".envrc").write_text("export GH_TOKEN=dir-account\n", encoding="utf-8")
        env = {"GH_TOKEN": "default-account"}
        for repo in (plain, envrc):
            self.run_cli(["add", "--cwd", str(repo), "https://github.com/o/r/pull/9"], env_extra=env)
        accounts = [line.split(" ", 1) for line in account_log.read_text(encoding="utf-8").splitlines()]
        self.assertEqual(
            [(acct, os.path.realpath(cwd)) for acct, cwd in accounts],
            [("default-account", os.path.realpath(plain)), ("dir-account", os.path.realpath(envrc))],
        )

    def test_add_pr_sets_state_and_sync_keeps_added_by(self):
        repo = self.root / "repo"
        init_git_repo(repo, "feat")
        url = "https://github.com/o/r/pull/9"
        self.set_gh_response({"state": "OPEN", "isDraft": False})
        self.run_cli(["add", "--cwd", str(repo), url, "--kind", "pr", "--title", "t", "--added-by", "forgejo-create-pr", "--json"])
        self.gh_log.write_text("", encoding="utf-8")
        synced = json.loads(self.run_cli(["sync", "--force", "--cwd", str(repo), "--json"]).stdout)
        self.assertFalse(synced["changed"])
        self.assertEqual(len(self.gh_calls()), 1)
        self.assertIn(url, self.gh_calls()[0])
        link = synced["entry"]["links"][0]
        self.assertEqual((link["pr_state"], link["added_by"]), ("open", "forgejo-create-pr"))

    def test_sync_all_refreshes_merged_forgejo_pr_whose_head_ref_changed(self):
        repo, wt = self.make_repo_with_worktree()
        git_env = {**os.environ, "GIT_CONFIG_GLOBAL": "/dev/null", "GIT_CONFIG_SYSTEM": "/dev/null"}
        subprocess.run([REAL_GIT, "-C", str(repo), "remote", "add", "origin", "https://forgejo.example.internal/owner/repo.git"], check=True, env=git_env)
        self.write_workspaces([
            {"workspace_id": "w1", "label": "main", "focused": True, "worktree": {"checkout_path": str(repo), "repo_key": str(repo / ".git"), "repo_name": "repo"}},
            {"workspace_id": "w2", "label": "feat", "focused": False, "worktree": {"checkout_path": str(wt), "repo_key": str(repo / ".git"), "repo_name": "repo"}},
        ])
        srv = ForgejoFixtureServer(self.root)
        self.addCleanup(srv.close)
        srv.write_curlrc(self.home_dir)
        srv.set_json("/api/v1/repos/owner/repo/pulls/42", {"number": 42, "state": "open", "merged": False, "draft": False})

        pr_url = f"https://{srv.host}/owner/repo/pulls/42"
        self.run_cli(["add", "--cwd", str(wt), pr_url, "--title", "Merged PR"])

        srv.requests.clear()
        srv.set_json(
            "/api/v1/repos/owner/repo/pulls/42",
            {"number": 42, "state": "closed", "merged": True, "draft": False, "head": {"ref": "refs/pull/42/head"}},
        )
        out = json.loads(self.run_cli(["sync", "--all", "--force", "--json"]).stdout)
        self.assertEqual(out, {"checked": 2, "updated": 1})
        self.assertEqual(srv.requests, ["/api/v1/repos/owner/repo/pulls/42"])

        shown = json.loads(self.run_cli(["show", "--cwd", str(wt), "--json"]).stdout)
        self.assertEqual(shown["links"][0]["pr_state"], "merged")
        self.assertIn(
            "workspace report-metadata w2 --source herdr-attachments --clear-token links_ref --clear-token pr_attention --clear-token pr_comments --clear-token pr_waiting --clear-token pr_ready --token pr_merged=PR#42 --clear-token pr_inactive",
            self.herdr_log.read_text(encoding="utf-8"),
        )

    def test_terminal_pr_states_trigger_zero_requests(self):
        repo = self.root / "repo"
        init_git_repo(repo, "main")
        wt_merged = self.root / "wt-merged"
        wt_closed = self.root / "wt-closed"
        git_env = {**os.environ, "GIT_CONFIG_GLOBAL": "/dev/null", "GIT_CONFIG_SYSTEM": "/dev/null"}
        subprocess.run([REAL_GIT, "-C", str(repo), "worktree", "add", "-b", "feat-m", str(wt_merged)], check=True, env=git_env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        subprocess.run([REAL_GIT, "-C", str(repo), "worktree", "add", "-b", "feat-c", str(wt_closed)], check=True, env=git_env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        self.write_workspaces([
            {"workspace_id": "w1", "label": "feat-m", "worktree": {"checkout_path": str(wt_merged), "repo_key": str(repo / ".git")}},
            {"workspace_id": "w2", "label": "feat-c", "worktree": {"checkout_path": str(wt_closed), "repo_key": str(repo / ".git")}},
        ])
        self.set_gh_response({"state": "MERGED", "isDraft": False})
        self.run_cli(["add", "--cwd", str(wt_merged), "https://github.com/o/r/pull/10"])
        self.set_gh_response({"state": "CLOSED", "isDraft": False})
        self.run_cli(["add", "--cwd", str(wt_closed), "https://github.com/o/r/pull/11"])

        self.gh_log.write_text("", encoding="utf-8")
        self.run_cli(["sync", "--cwd", str(wt_merged)])
        self.run_cli(["sync", "--force", "--cwd", str(wt_merged)])
        self.run_cli(["sync", "--force", "--cwd", str(wt_closed)])
        self.run_cli(["sync", "--all", "--force"])
        self.assertEqual(self.gh_calls(), [])

    def test_non_terminal_pr_queried_once_per_ttl(self):
        repo, wt = self.make_repo_with_worktree()
        self.set_gh_response(None)
        added = json.loads(self.run_cli(["add", "--cwd", str(wt), "https://github.com/o/r/pull/12", "--json"]).stdout)
        entry_key = added["entry_key"]

        self.gh_log.write_text("", encoding="utf-8")
        self.set_gh_response({"state": "OPEN", "isDraft": True})
        res1 = json.loads(self.run_cli(["sync", "--cwd", str(wt), "--json"]).stdout)
        self.assertTrue(res1["changed"])
        self.assertEqual(res1["entry"]["links"][0]["pr_state"], "draft")
        self.assertEqual(len(self.gh_calls()), 1)

        self.gh_log.write_text("", encoding="utf-8")
        self.set_gh_response({"state": "OPEN", "isDraft": False})
        res2 = json.loads(self.run_cli(["sync", "--cwd", str(wt), "--json"]).stdout)
        self.assertFalse(res2["changed"])
        self.assertEqual(res2["entry"]["links"][0]["pr_state"], "draft")
        self.assertEqual(len(self.gh_calls()), 0)

        entry = self.load_entry(entry_key)
        entry["last_pr_sync_at"] = int(time.time()) - PR_SYNC_TTL_SECONDS
        self.write_entry(entry)
        res3 = json.loads(self.run_cli(["sync", "--cwd", str(wt), "--json"]).stdout)
        self.assertTrue(res3["changed"])
        self.assertEqual(res3["entry"]["links"][0]["pr_state"], "open")
        self.assertEqual(len(self.gh_calls()), 1)

        self.gh_log.write_text("", encoding="utf-8")
        res4 = json.loads(self.run_cli(["sync", "--cwd", str(wt), "--json"]).stdout)
        self.assertFalse(res4["changed"])
        self.assertEqual(len(self.gh_calls()), 0)

    def test_sync_without_pr_links_skips_requests_and_persistence(self):
        repo, wt = self.make_repo_with_worktree()
        self.write_workspaces([
            {"workspace_id": "w2", "label": "feat", "worktree": {"checkout_path": str(wt), "repo_key": str(repo / ".git")}},
        ])
        res = json.loads(self.run_cli(["sync", "--force", "--cwd", str(wt), "--json"]).stdout)
        self.assertFalse(res["changed"])
        self.assertEqual(self.gh_calls(), [])
        self.assertEqual(self.herdr_calls("workspace report-metadata"), 0)
        self.assertIsNone(self.load_entry(res["entry"]["entry_key"]))
        self.assertEqual(json.loads(self.run_cli(["find", "--json"]).stdout), [])

    def test_failed_pr_lookup_keeps_stored_state(self):
        repo, wt = self.make_repo_with_worktree()
        srv = ForgejoFixtureServer(self.root)
        self.addCleanup(srv.close)
        srv.write_curlrc(self.home_dir)
        srv.set_json("/api/v1/repos/owner/repo/pulls/77", {"state": "open", "draft": False, "merged": False})
        url = f"https://{srv.host}/owner/repo/pulls/77"
        self.run_cli(["add", "--cwd", str(wt), url])

        srv.set_status("/api/v1/repos/owner/repo/pulls/77", 500)
        res = json.loads(self.run_cli(["sync", "--force", "--cwd", str(wt), "--json"]).stdout)
        self.assertFalse(res["changed"])
        self.assertEqual(res["entry"]["links"][0]["pr_state"], "open")

    def test_picker_all_mode_refreshes_non_focused_workspace(self):
        repo, wt = self.make_repo_with_worktree()
        self.write_workspaces([
            {"workspace_id": "w1", "label": "main", "focused": True, "worktree": {"checkout_path": str(repo), "repo_key": str(repo / ".git"), "repo_name": "repo"}},
            {"workspace_id": "w2", "label": "feat", "focused": False, "worktree": {"checkout_path": str(wt), "repo_key": str(repo / ".git"), "repo_name": "repo"}},
        ])
        srv = ForgejoFixtureServer(self.root)
        self.addCleanup(srv.close)
        srv.write_curlrc(self.home_dir)
        srv.set_json("/api/v1/repos/owner/repo/pulls/88", {"state": "open", "draft": False, "merged": False})
        pr_url = f"https://{srv.host}/owner/repo/pulls/88"
        added = json.loads(self.run_cli(["add", "--cwd", str(wt), pr_url, "--json"]).stdout)
        entry = self.load_entry(added["entry_key"])
        entry["last_pr_sync_at"] = int(time.time()) - PR_SYNC_TTL_SECONDS
        self.write_entry(entry)

        srv.requests.clear()
        srv.set_json("/api/v1/repos/owner/repo/pulls/88", {"state": "closed", "draft": False, "merged": True})
        self.install_fzf_stub()
        self.run_cli(["picker", "--mode", "all"])
        self.assertEqual(srv.requests, ["/api/v1/repos/owner/repo/pulls/88"])
        shown = json.loads(self.run_cli(["show", "--cwd", str(wt), "--json"]).stdout)
        self.assertEqual(shown["links"][0]["pr_state"], "merged")

    def test_sidebar_config_colors_each_pr_state_token(self):
        config = CONTENTS_DIR.parent / "config.toml"
        rows = tomllib.loads(config.read_text(encoding="utf-8"))["ui"]["sidebar"]["spaces"]["rows"]
        styled = {cell["token"]: cell["fg"] for row in rows for cell in row if isinstance(cell, dict)}
        owned = {t: fg for t, fg in styled.items() if t == "$attachments_sync" or t.startswith("$pr_")}
        model_rs = (CONTENTS_DIR / "src" / "model.rs").read_text(encoding="utf-8")
        tones = {f"${t}": fg for t, fg in re.findall(r'\("(pr_\w+)", "(#[0-9a-f]{6})"\)', model_rs)}
        self.assertEqual(len(tones), 6)
        self.assertEqual(owned, {"$attachments_sync": "#e3b341", **tones})

    def test_edit_cli_keeps_unspecified_fields(self):
        repo = self.root / "repo"
        init_git_repo(repo, "feat")
        self.run_cli(["add", "--cwd", str(repo), "https://github.com/o/r/pull/7", "--title", "Old"])
        self.run_cli(["edit", "--cwd", str(repo), "https://github.com/o/r/pull/7/files", "--title", "New"])
        links = json.loads(self.run_cli(["show", "--cwd", str(repo), "--json"]).stdout)["links"]
        self.assertEqual([(l["url"], l["kind"], l["title"]) for l in links], [("https://github.com/o/r/pull/7", "pr", "New")])

    def test_picker_link_actions(self):
        ctx = {
            "entry_key": "ws__scratch",
            "is_git": False,
            "repo_key": None,
            "repo_name": None,
            "branch": None,
            "checkout_path": None,
            "workspace_id": "w9",
            "workspace_label": "scratch",
            "tokens": {},
        }
        state_file = self.root / "state.json"
        state_file.write_text(json.dumps({"mode": "current", "current_key": "ws__scratch", "current_ws": "w9", "current_ctx": ctx}), encoding="utf-8")

        def links():
            entry = self.load_entry("ws__scratch")
            return [(l["url"], l["kind"], l["title"]) for l in entry["links"]] if entry else []

        def act(action, fields, answers, query=""):
            argv = ["picker-action", "--state-file", str(state_file)]
            if query:
                argv.append(f"--query={query}")
            argv.append(action)
            argv.extend(fields)
            stdin_text = "".join(f"{a}\n" for a in answers) if answers is not None else ""
            return self.run_cli(argv, stdin_text=stdin_text).stdout

        act("add-link", [], [""])
        self.assertEqual(links(), [])
        act("add-link", [], None)
        self.assertEqual(links(), [])

        out = act("add-link", ["", "empty", "", "", "", ""], ["not a url", "https://github.com/o/r/pull/5", "My PR", ""])
        self.assertIn("unsupported URL", out)
        self.assertIn("Kind (pr/issue/report/preview/note/doc/ref) [pr]: ", out)
        self.assertEqual(links(), [("https://github.com/o/r/pull/5", "pr", "My PR")])
        self.assertIn("workspace report-metadata w9 --source herdr-attachments --token links_ref=PR#5", self.herdr_log.read_text(encoding="utf-8"))

        out = act("add-link", [], ["", "", ""], query="https://example.com/doc")
        self.assertIn("URL (empty to cancel) [https://example.com/doc]: ", out)
        self.assertEqual(links()[-1], ("https://example.com/doc", "ref", ""))

        out = act("edit-link", ["ws__scratch", "note", "", "w9", "", "open"], [""])
        self.assertIn("Select a link row first.", out)

        link_row = ["ws__scratch", "link", "https://github.com/o/r/pull/5", "w9", "", "open"]
        out = act("edit-link", link_row, ["https://github.com/o/r/issues/9", "Renamed", "issue"])
        self.assertIn("Title [My PR]: ", out)
        self.assertEqual(links()[0], ("https://github.com/o/r/issues/9", "issue", "Renamed"))

        issue_row = ["ws__scratch", "link", "https://github.com/o/r/issues/9", "w9", "", "open"]
        out = act("delete-link", issue_row, ["n"])
        self.assertIn("Cancelled.", out)
        self.assertEqual(len(links()), 2)
        act("delete-link", issue_row, ["y"])
        self.assertEqual(links(), [("https://example.com/doc", "ref", "")])

        pr_url = "https://github.com/o/r/pull/6"
        self.gh_log.write_text("", encoding="utf-8")
        self.set_gh_response({"state": "OPEN", "isDraft": False})
        act("add-link", ["", "empty", "", "", "", ""], [pr_url, "", ""])
        self.assertEqual(len(self.gh_calls()), 1)
        self.assertIn(pr_url, self.gh_calls()[0])
        entry = self.load_entry("ws__scratch")
        self.assertEqual(entry["links"][-1]["pr_state"], "open")
        self.assertIsNotNone(entry["last_pr_sync_at"])
        self.assertIn("--clear-token links_ref --clear-token pr_attention --clear-token pr_comments --clear-token pr_waiting --clear-token pr_ready --clear-token pr_merged --token pr_inactive=PR#6", self.herdr_log.read_text(encoding="utf-8").splitlines()[-1])

        repo = self.root / "repo"
        init_git_repo(repo, "feat")
        self.install_fzf_stub()
        self.run_cli(["picker", "--cwd", str(repo)])
        fzf_cmd = json.loads(self.fzf_argv_file.read_text(encoding="utf-8"))
        binds = {arg.split(":", 1)[0]: arg for arg in fzf_cmd if arg.startswith("--bind=")}
        self.assertIn("--query={q} add-link {1} {2}", binds["--bind=ctrl-a"])
        self.assertIn("--selected-file {+f} edit-link {1} {2}", binds["--bind=ctrl-l"])
        self.assertIn("--selected-file {+f} delete-link {1} {2}", binds["--bind=ctrl-d"])
        self.assertIn("edit-note {1} {2}", binds["--bind=ctrl-e"])
        self.assertEqual(binds["--bind=btab"], "--bind=btab:toggle+down")
        for flag in ("--multi", "--highlight-line", "--wrap-sign=", "--preview-wrap-sign=", "--marker=✓"):
            self.assertIn(flag, fzf_cmd)
        for key in ("ctrl-a", "ctrl-l", "ctrl-d", "ctrl-e"):
            self.assertIn("+reload(", binds[f"--bind={key}"])
        for key in ("tab", "ctrl-h"):
            self.assertEqual(binds[f"--bind={key}"].count(" picker-toggle "), 1)
            self.assertNotIn("picker-lines", binds[f"--bind={key}"])
            self.assertNotIn("picker-header", binds[f"--bind={key}"])
            self.assertIn("+reload(cat ", binds[f"--bind={key}"])
            self.assertIn("+transform-header(cat ", binds[f"--bind={key}"])

    def test_move_link_in_entry_and_picker_reorder(self):
        repo, wt = self.make_repo_with_worktree()
        self.write_workspaces([
            {"workspace_id": "w1", "label": "feat", "agent_status": "working", "worktree": {"checkout_path": str(wt), "repo_key": str(repo / ".git")}},
        ])
        pr_a = "https://github.com/o/r/pull/1"
        pr_b = "https://github.com/o/r/pull/2"
        doc_c = "https://example.com/doc"
        self.run_cli(["add", "--cwd", str(wt), pr_a, "--title", "First"])
        self.run_cli(["add", "--cwd", str(wt), pr_b, "--title", "Second"])
        self.run_cli(["add", "--cwd", str(wt), doc_c, "--title", "Third"])
        key = json.loads(self.run_cli(["show", "--cwd", str(wt), "--json"]).stdout)["entry_key"]

        def link_urls():
            return [l["url"] for l in self.load_entry(key)["links"]]

        self.herdr_log.write_text("", encoding="utf-8")
        self.run_cli(["picker-action", "move-up", key, "link", pr_a, "w1", str(wt), "open"])
        self.assertEqual(link_urls(), [pr_a, pr_b, doc_c])
        self.assertEqual(self.herdr_calls("workspace report-metadata"), 0)

        self.run_cli(["picker-action", "move-down", key, "link", doc_c, "w1", str(wt), "open"])
        self.assertEqual(link_urls(), [pr_a, pr_b, doc_c])
        self.assertEqual(self.herdr_calls("workspace report-metadata"), 0)

        self.run_cli(["picker-action", "move-up", key, "note", "", "w1", str(wt), "open"])
        self.assertEqual(link_urls(), [pr_a, pr_b, doc_c])

        self.run_cli(["picker-action", "move-up", key, "link", pr_b, "w1", str(wt), "open"])
        self.assertEqual(link_urls(), [pr_b, pr_a, doc_c])
        self.assertIn("workspace report-metadata w1 --source herdr-attachments --token links_ref=PR#2 +2", self.herdr_log.read_text(encoding="utf-8"))

        self.run_cli(["picker-action", "move-down", key, "link", pr_b, "w1", str(wt), "open"])
        self.assertEqual(link_urls(), [pr_a, pr_b, doc_c])
        self.assertIn("workspace report-metadata w1 --source herdr-attachments --token links_ref=PR#1 +2", self.herdr_log.read_text(encoding="utf-8"))

        cur_state = self.root / "cur-state.json"
        cur_state.write_text(json.dumps({"mode": "current", "archived": False, "current_key": key, "current_ws": "w1"}), encoding="utf-8")
        lines = self.run_cli(["picker-lines", "--state-file", str(cur_state)]).stdout.splitlines()
        self.assertEqual([line.split("\t")[2] for line in lines], [pr_a, pr_b, doc_c])

        self.install_fzf_stub()
        self.run_cli(["picker", "--cwd", str(wt)])
        fzf_cmd = json.loads(self.fzf_argv_file.read_text(encoding="utf-8"))
        self.assertIn("--id-nth=1,2,3", fzf_cmd)
        binds = {arg.split(":", 1)[0]: arg for arg in fzf_cmd if arg.startswith("--bind=")}
        for k, act in (("shift-up", "move-up"), ("shift-down", "move-down"), ("shift-left", "move-up"), ("shift-right", "move-down")):
            self.assertIn("track-current+execute-silent(", binds[f"--bind={k}"])
            self.assertIn(f"{act} {{1}} {{2}} {{3}} {{4}} {{5}} {{6}}", binds[f"--bind={k}"])
            self.assertIn("+reload-sync(", binds[f"--bind={k}"])

    def sync_with_tokens(self, repo, tokens):
        self.write_workspaces([
            {"workspace_id": "w7", "label": "repo", "tokens": tokens, "worktree": {"checkout_path": str(repo), "repo_key": str(repo / ".git")}},
        ])
        self.herdr_log.write_text("", encoding="utf-8")
        self.run_cli(["sync", "--all", "--force"])
        return [line for line in self.herdr_log.read_text(encoding="utf-8").splitlines() if "report-metadata" in line]

    def test_sync_clears_badge_of_links_removed_from_state_file(self):
        repo = self.root / "repo"
        init_git_repo(repo, "feat")
        self.run_cli(["add", "--cwd", str(repo), "https://github.com/o/r/pull/1025"])
        entry_file = next(self.entries_dir().glob("*.json"))
        entry = json.loads(entry_file.read_text(encoding="utf-8"))
        entry["links"] = []
        entry_file.write_text(json.dumps(entry), encoding="utf-8")

        pushed = self.sync_with_tokens(repo, {"links_ref": "PR#1025 +10", "topic": "t"})
        self.assertEqual(len(pushed), 1)
        self.assertIn("--clear-token links_ref", pushed[0])
        self.assertEqual(self.sync_with_tokens(repo, {"topic": "t"}), [])

    def test_sync_replaces_badge_left_by_previous_branch(self):
        repo = self.root / "repo"
        init_git_repo(repo, "feat")
        self.set_gh_response({"state": "MERGED", "isDraft": False})
        self.run_cli(["add", "--cwd", str(repo), "https://github.com/o/r/pull/1027"])
        self.assertEqual(self.sync_with_tokens(repo, {"pr_merged": "PR#1027"}), [])
        git_env = {**os.environ, "GIT_CONFIG_GLOBAL": "/dev/null", "GIT_CONFIG_SYSTEM": "/dev/null"}
        subprocess.run([REAL_GIT, "-C", str(repo), "switch", "-c", "master"], check=True, env=git_env, stderr=subprocess.DEVNULL)

        pushed = self.sync_with_tokens(repo, {"pr_merged": "PR#1027"})
        self.assertEqual(len(pushed), 1)
        self.assertIn("--clear-token pr_merged", pushed[0])

    def test_sync_notify_shows_herdr_notification(self):
        repo, wt = self.make_repo_with_worktree()
        self.write_workspaces([
            {"workspace_id": "w1", "label": "feat", "focused": True, "worktree": {"checkout_path": str(wt), "repo_key": str(repo / ".git"), "repo_name": "repo"}},
        ])
        out = self.run_cli(["sync", "--all", "--force", "--notify"]).stdout.strip()
        self.assertEqual(out, "synced 1 workspace(s), updated 0")
        self.assertIn(
            "notification show Synced workspace contents --body synced 1 workspace(s), updated 0",
            self.herdr_log.read_text(encoding="utf-8"),
        )

    def test_picker_subcommands_run_this_binary_not_the_installed_binary(self):
        installed = self.bin_dir / "herdr-attachments"
        installed.write_text("#!/bin/sh\n", encoding="utf-8")
        installed.chmod(0o755)
        self.install_fzf_stub()
        self.run_cli(["picker", "--cwd", str(self.root)])
        fzf_cmd = json.loads(self.fzf_argv_file.read_text(encoding="utf-8"))
        joined = " ".join(fzf_cmd)
        self_bin = shlex.quote(os.path.realpath(self.cmd[0]))
        for sub in ("picker-action", "picker-lines", "picker-toggle", "preview", "sync"):
            self.assertIn(f"{self_bin} {sub} ", joined)
        self.assertNotIn(str(installed), joined)

    def test_note_rejects_wrong_shape_without_writing(self):
        repo = self.root / "repo"
        init_git_repo(repo, "feat")
        self.write_workspaces([
            {"workspace_id": "w1", "label": "feat", "tokens": {}, "worktree": {"checkout_path": str(repo), "repo_key": str(repo / ".git")}},
        ])
        proc = self.run_cli(["note", "--cwd", str(repo), "Now: x\nNext: y\nWaiting on: nothing"], check=False)
        self.assertNotEqual(proc.returncode, 0)
        self.assertIn("line 1 must start with `Goal: `", proc.stderr)
        self.assertIn("Waiting on: <person, event", proc.stderr)
        self.assertEqual(list(self.state_dir.rglob("*.md")), [])
        self.assertNotIn("Now: x", self.run_cli(["show", "--cwd", str(repo)]).stdout)

        self.run_cli(["note", "--cwd", str(repo), "--append", "2026-12-26: dispatched"])
        self.assertIn("Waiting on: <person", self.run_cli(["note", "--template"]).stdout)

    def test_relocated_note_file_falls_back_to_state_notes_dir(self):
        repo = self.root / "repo"
        init_git_repo(repo, "feat")
        self.write_workspaces([
            {"workspace_id": "w1", "label": "feat", "tokens": {}, "worktree": {"checkout_path": str(repo), "repo_key": str(repo / ".git")}},
        ])
        note_path = Path(self.run_cli(["note", "--cwd", str(repo), status_note("Relocated note secret_marker")]).stdout.strip())
        entry_key = note_path.stem
        entry = self.load_entry(entry_key)
        entry["note_file"] = f"/nonexistent/old-state/notes/{entry_key}.md"
        self.write_entry(entry)

        shown = self.run_cli(["show", "--cwd", str(repo)]).stdout
        self.assertIn("Relocated note secret_marker", shown)
        found = json.loads(self.run_cli(["find", "--json", "secret_marker"]).stdout)
        self.assertEqual(len(found), 1)

        self.herdr_log.write_text("", encoding="utf-8")
        self.run_cli(["sync", "--all", "--force"])
        self.assertIn("--token links_ref=note", self.herdr_log.read_text(encoding="utf-8"))

    def test_corrupt_entry_json_refuses_write_without_overwriting(self):
        repo = self.root / "repo"
        init_git_repo(repo, "feat")
        shown = json.loads(self.run_cli(["show", "--cwd", str(repo), "--json"]).stdout)
        entry_file = self.entries_dir() / f"{shown['entry_key']}.json"
        self.entries_dir().mkdir(parents=True, exist_ok=True)
        entry_file.write_text("{broken json", encoding="utf-8")

        res = self.run_cli(["add", "--cwd", str(repo), "https://example.com/a"], check=False)
        self.assertNotEqual(res.returncode, 0)
        self.assertIn("corrupt entry JSON", res.stderr)
        self.assertEqual(entry_file.read_text(encoding="utf-8"), "{broken json")

    def test_linked_markdown_with_spaces_and_unicode_is_indexed(self):
        repo = self.root / "repo"
        init_git_repo(repo, "feat")
        note_dir = repo / "my notes"
        note_dir.mkdir()
        md_file = note_dir / "設計メモ.md"
        md_file.write_text("# Architecture\nunique_unicode_needle\n", encoding="utf-8")

        added = json.loads(self.run_cli(["add", "--cwd", str(repo), "my notes/設計メモ.md", "--json"]).stdout)
        self.assertEqual(added["link"]["kind"], "note")
        found = json.loads(self.run_cli(["find", "--json", "unique_unicode_needle"]).stdout)
        self.assertEqual(len(found), 1)

    def test_edit_pr_url_clears_stale_terminal_pr_state(self):
        repo = self.root / "repo"
        init_git_repo(repo, "feat")
        self.set_gh_response({"state": "MERGED", "isDraft": False})
        self.run_cli(["add", "--cwd", str(repo), "https://github.com/o/r/pull/1"])

        self.set_gh_response({"state": "OPEN", "isDraft": False})
        edited = json.loads(
            self.run_cli(["edit", "--cwd", str(repo), "https://github.com/o/r/pull/1", "--url", "https://github.com/o/r/pull/2", "--json"]).stdout
        )
        self.assertEqual(edited["link"]["pr_state"], "open")

    def test_show_lists_workspaces_once(self):
        repo = self.root / "repo"
        init_git_repo(repo, "feat")
        self.herdr_log.write_text("", encoding="utf-8")
        subprocess.run(
            [*self.cmd, "show", "--json"],
            cwd=str(repo),
            env=self.base_env,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
            check=True,
        )
        self.assertEqual(self.herdr_calls("workspace list"), 1)

    def test_missing_config_or_missing_key_fails_at_startup(self):
        missing = self.run_cli(
            ["find", "--json"],
            env_extra={"HERDR_PLUGIN_CONFIG_DIR": str(self.root / "no-such-dir")},
            check=False,
        )
        self.assertEqual(missing.returncode, 2)
        self.assertIn("missing or unreadable config file", missing.stderr)

        self.config_file.write_text("[sync]\non_focus = true\n", encoding="utf-8")
        incomplete = self.run_cli(["find", "--json"], check=False)
        self.assertEqual(incomplete.returncode, 2)
        self.assertIn("invalid config", incomplete.stderr)

    def test_focus_event_syncs_with_ttl_and_progress_token(self):
        repo, wt = self.make_repo_with_worktree()
        self.write_workspaces([
            {"workspace_id": "w2", "label": "feat", "tokens": {"pr_waiting": "PR#15"}, "worktree": {"checkout_path": str(wt), "repo_key": str(repo / ".git")}},
        ])
        self.set_gh_response({"state": "OPEN", "isDraft": True})
        added = json.loads(self.run_cli(["add", "--cwd", str(wt), "https://github.com/o/r/pull/15", "--json"]).stdout)
        entry_key = added["entry_key"]

        event_env = {"HERDR_PLUGIN_EVENT_JSON": json.dumps({"data": {"workspace_id": "w2"}})}
        self.gh_log.write_text("", encoding="utf-8")
        self.herdr_log.write_text("", encoding="utf-8")
        self.set_gh_response({"state": "OPEN", "isDraft": False})
        self.run_cli(["plugin-event", "workspace-focused"], env_extra=event_env)
        self.assertEqual(self.gh_calls(), [])

        entry = self.load_entry(entry_key)
        entry["last_pr_sync_at"] = int(time.time()) - PR_SYNC_TTL_SECONDS
        self.write_entry(entry)
        self.herdr_log.write_text("", encoding="utf-8")
        self.run_cli(["plugin-event", "workspace-focused"], env_extra=event_env)
        self.assertEqual(len(self.gh_calls()), 1)
        log_lines = self.herdr_log.read_text(encoding="utf-8").splitlines()
        set_idx = next(i for i, l in enumerate(log_lines) if "--source herdr-attachments-sync --token attachments_sync=↻ --ttl-ms 30000" in l)
        badge_idx = next(i for i, l in enumerate(log_lines) if "--source herdr-attachments " in l and "--token pr_inactive=PR#15" in l)
        clear_idx = next(i for i, l in enumerate(log_lines) if "--source herdr-attachments-sync --clear-token attachments_sync" in l)
        self.assertLess(set_idx, badge_idx)
        self.assertLess(badge_idx, clear_idx)

        self.write_config(on_focus=False)
        entry = self.load_entry(entry_key)
        entry["last_pr_sync_at"] = int(time.time()) - PR_SYNC_TTL_SECONDS
        self.write_entry(entry)
        self.gh_log.write_text("", encoding="utf-8")
        self.run_cli(["plugin-event", "workspace-focused"], env_extra=event_env)
        self.assertEqual(self.gh_calls(), [])

        self.write_config(on_focus=True, show_progress=False)
        self.herdr_log.write_text("", encoding="utf-8")
        self.run_cli(["plugin-event", "workspace-focused"], env_extra=event_env)
        self.assertEqual(len(self.gh_calls()), 1)
        self.assertNotIn("attachments_sync", self.herdr_log.read_text(encoding="utf-8"))

    def test_picker_default_mode_and_plugin_open_picker(self):
        repo = self.root / "repo"
        init_git_repo(repo, "feat")
        self.write_config(default_mode="all")
        self.install_fzf_stub()
        self.run_cli(["picker", "--cwd", str(repo)])
        fzf_cmd = json.loads(self.fzf_argv_file.read_text(encoding="utf-8"))
        self.assertTrue(any(arg.startswith("--header=ALL WORKSPACES") for arg in fzf_cmd))

        self.herdr_log.write_text("", encoding="utf-8")
        self.run_cli(["plugin-open-picker", "current"], env_extra={"HERDR_PLUGIN_ID": "herdr-attachments", "HERDR_WORKSPACE_ID": "w1"})
        herdr_log = self.herdr_log.read_text(encoding="utf-8")
        self.assertIn("plugin pane open --plugin herdr-attachments --entrypoint picker-current --focus", herdr_log)
        self.assertNotIn("--workspace", herdr_log)


if __name__ == "__main__":
    unittest.main()
