import io
import json
import os
import shutil
import subprocess
import sys
import tempfile
import unittest
from contextlib import redirect_stdout
from pathlib import Path
from unittest import mock

sys.path.insert(0, os.environ["PYTHONPATH"])

import contents


def init_git_repo(root: Path, branch: str = "main"):
    subprocess.run(["git", "init", "-b", branch, str(root)], check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    subprocess.run(["git", "-C", str(root), "config", "user.email", "test@example.com"], check=True)
    subprocess.run(["git", "-C", str(root), "config", "user.name", "Test"], check=True)
    (root / "README.md").write_text("hi\n", encoding="utf-8")
    subprocess.run(["git", "-C", str(root), "add", "README.md"], check=True)
    subprocess.run(["git", "-C", str(root), "commit", "-m", "init"], check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)


class ContentsTests(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.root = Path(self.tmp.name)
        self.state_dir = self.root / "state"
        self.bin_dir = self.root / "bin"
        self.bin_dir.mkdir(parents=True, exist_ok=True)
        self.herdr_log = self.root / "herdr.log"
        self.workspaces_file = self.root / "workspaces.json"
        self.workspaces_file.write_text('{"result":{"workspaces":[]}}', encoding="utf-8")

        stub = self.bin_dir / "herdr"
        stub.write_text(
            f"""#!/usr/bin/env bash
printf '%s\\n' "$*" >> "{self.herdr_log}"
case "$1 $2" in
  "workspace list") cat "{self.workspaces_file}" ;;
  "workspace get")
    jq -c --arg id "$3" '.result.workspaces[] | select(.workspace_id == $id) | {{result: .}}' "{self.workspaces_file}" 2>/dev/null || echo '{{}}'
    ;;
  "agent list") echo '{{"result":{{"agents":[]}}}}' ;;
  *) echo '{{}}' ;;
esac
""",
            encoding="utf-8",
        )
        stub.chmod(0o755)

        self.env_patch = mock.patch.dict(
            os.environ,
            {
                "HERDR_CONTENTS_STATE_DIR": str(self.state_dir),
                "HERDR_BIN_PATH": str(stub),
                "HERDR_WORKSPACE_ID": "",
            },
        )
        self.env_patch.start()

    def tearDown(self):
        self.env_patch.stop()
        self.tmp.cleanup()

    def test_normalize_url(self):
        pr = contents.normalize_url("https://forgejo.mac-mini-m4-pro.internal/ccycle/dotfiles/pulls/184/files#diff-1")
        self.assertEqual(pr["kind"], "pr")
        self.assertEqual(pr["ref"], "PR#184")
        self.assertEqual(pr["norm_url"], "forgejo.mac-mini-m4-pro.internal/ccycle/dotfiles/pulls/184")

        gh_pr = contents.normalize_url("https://github.com/org/repo/pull/42/commits?w=1")
        self.assertEqual(gh_pr["kind"], "pr")
        self.assertEqual(gh_pr["ref"], "PR#42")
        self.assertEqual(gh_pr["norm_url"], "github.com/org/repo/pull/42")

        issue = contents.normalize_url("https://github.com/org/repo/issues/99#issuecomment-12")
        self.assertEqual(issue["kind"], "issue")
        self.assertEqual(issue["ref"], "Issue#99")
        self.assertEqual(issue["norm_url"], "github.com/org/repo/issues/99")

        rep = contents.normalize_url("https://reports.mac-mini-m4-pro.internal/agent-reports/dotfiles/a.html")
        self.assertEqual(rep["kind"], "report")

        prev = contents.normalize_url("https://slug.grafana.mac-mini-m4-pro.internal")
        self.assertEqual(prev["kind"], "preview")

        obs = contents.normalize_url("obsidian://open?vault=zettelkasten&file=test")
        self.assertEqual(obs["kind"], "note")

        md = contents.normalize_url("file:///tmp/design.md")
        self.assertEqual(md["kind"], "note")

        with self.assertRaises(ValueError):
            contents.normalize_url("javascript:alert(1)")
        with self.assertRaises(ValueError):
            contents.normalize_url("https://example.com\nfoo")

    def test_two_repos_same_branch_distinct_keys_and_cwd_override(self):
        repo_a = self.root / "repo-a"
        repo_b = self.root / "repo-b"
        init_git_repo(repo_a, "feat-x")
        init_git_repo(repo_b, "feat-x")

        with mock.patch.dict(os.environ, {"HERDR_WORKSPACE_ID": "wTOP"}):
            self.workspaces_file.write_text(
                json.dumps({"result": {"workspaces": [{"workspace_id": "wTOP", "label": "top", "agent_status": "idle"}]}}),
                encoding="utf-8",
            )
            ctx_a = contents.resolve_target(cwd_arg=str(repo_a))
            ctx_b = contents.resolve_target(cwd_arg=str(repo_b))
            ctx_top = contents.resolve_target()

        self.assertNotEqual(ctx_a["entry_key"], ctx_b["entry_key"])
        self.assertEqual(ctx_top["entry_key"], "ws__top")

    def test_add_dedup_find_and_lifecycle(self):
        repo = self.root / "dotfiles"
        init_git_repo(repo, "main")
        wt_open = self.root / "wt-open"
        wt_closed = self.root / "wt-closed"
        wt_removed = self.root / "wt-removed"
        subprocess.run(["git", "-C", str(repo), "worktree", "add", "-b", "fix-ci", str(wt_open)], check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        subprocess.run(["git", "-C", str(repo), "worktree", "add", "-b", "old-feat", str(wt_closed)], check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        subprocess.run(["git", "-C", str(repo), "worktree", "add", "-b", "gone-feat", str(wt_removed)], check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)

        self.workspaces_file.write_text(
            json.dumps(
                {
                    "result": {
                        "workspaces": [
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
                        ]
                    }
                }
            ),
            encoding="utf-8",
        )

        contents.main(["set-summary", "--cwd", str(wt_open), "Repair CI check"])
        contents.main(["add", "--cwd", str(wt_open), "https://forgejo.mac-mini-m4-pro.internal/ccycle/dotfiles/pulls/200", "--title", "Fix CI"])
        contents.main(["add", "--cwd", str(wt_open), "https://forgejo.mac-mini-m4-pro.internal/ccycle/dotfiles/pulls/200/files#diff-2"])
        contents.main(["add", "--cwd", str(wt_open), "https://reports.mac-mini-m4-pro.internal/agent-reports/dotfiles/r.html", "--title", "Report"])

        contents.main(["add", "--cwd", str(wt_closed), "https://github.com/org/repo/issues/55", "--title", "Closed WT issue"])
        contents.main(["add", "--cwd", str(wt_removed), "https://github.com/org/repo/issues/77", "--title", "Removed WT issue"])
        subprocess.run(["git", "-C", str(repo), "worktree", "remove", "--force", str(wt_removed)], check=True)

        buf = io.StringIO()
        with redirect_stdout(buf):
            contents.main(["show", "--cwd", str(wt_open), "--json"])
        shown = json.loads(buf.getvalue())
        self.assertEqual(len(shown["links"]), 2)
        self.assertEqual(shown["summary"], "Repair CI check")
        self.assertEqual(contents.compute_badge(shown), "PR#200 +1")
        self.assertIn("workspace report-metadata w1 --source herdr-contents --token links_ref=PR#200 +1", self.herdr_log.read_text(encoding="utf-8"))

        find_buf = io.StringIO()
        with redirect_stdout(find_buf):
            contents.main(["find", "--json", "https://forgejo.mac-mini-m4-pro.internal/ccycle/dotfiles/pulls/200/commits"])
        found = json.loads(find_buf.getvalue())
        self.assertEqual(len(found), 1)
        self.assertEqual(found[0]["workspace_id"], "w1")
        self.assertEqual(found[0]["live_status"], "open")

        all_buf = io.StringIO()
        with redirect_stdout(all_buf):
            contents.main(["find", "--json", "issues/77"])
        self.assertEqual(json.loads(all_buf.getvalue()), [])

        arch_buf = io.StringIO()
        with redirect_stdout(arch_buf):
            contents.main(["find", "--archived", "--json", "issues/77"])
        arch_found = json.loads(arch_buf.getvalue())
        self.assertEqual(len(arch_found), 1)
        self.assertEqual(arch_found[0]["live_status"], "removed")

        state = {
            "mode": "all",
            "archived": False,
            "current_key": shown["entry_key"],
            "current_ws": "w1",
        }
        lines = contents.render_picker_lines(state)
        self.assertTrue(any("PR#200" in l for l in lines))
        self.assertTrue(any("Issue#55" in l for l in lines))
        self.assertFalse(any("Issue#77" in l for l in lines))

        all_state_file = self.root / "all-state.json"
        all_state_file.write_text(json.dumps({"mode": "all"}), encoding="utf-8")

        contents.perform_picker_action("default", [shown["entry_key"], "link", "", "w1", str(wt_open), "open"], str(all_state_file))
        self.assertIn("workspace focus w1", self.herdr_log.read_text(encoding="utf-8"))

        contents.perform_picker_action("default", ["x", "link", "", "", os.path.realpath(str(wt_closed)), "closed_worktree"], str(all_state_file))
        self.assertIn(f"worktree open --path {os.path.realpath(str(wt_closed))} --focus", self.herdr_log.read_text(encoding="utf-8"))

        contents.main(["note", "--cwd", str(wt_open), "Investigation note body"])
        contents.main(["note", "--cwd", str(wt_open), "--append", "Second line needle_token"])
        note_content = contents.note_text_for(shown)
        self.assertIn("Investigation note body", note_content)
        self.assertIn("Second line needle_token", note_content)

        current_lines = contents.render_picker_lines(
            {"mode": "current", "archived": False, "current_key": shown["entry_key"], "current_ws": "w1"}
        )
        all_lines = contents.render_picker_lines(
            {"mode": "all", "archived": False, "current_key": shown["entry_key"], "current_ws": "w1"}
        )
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

        with mock.patch.object(contents.subprocess, "run", return_value=subprocess.CompletedProcess([], 1, stdout="")) as run:
            contents.main(["picker", "--cwd", str(wt_open)])
        fzf_cmd = next(c.args[0] for c in run.call_args_list if c.args and c.args[0][:1] == ["fzf"])
        self.assertIn("--no-hscroll", fzf_cmd)
        self.assertIn("--with-nth=7..", fzf_cmd)

        contents.main(["remove", "--cwd", str(wt_open), "https://reports.mac-mini-m4-pro.internal/agent-reports/dotfiles/r.html"])
        buf2 = io.StringIO()
        with redirect_stdout(buf2):
            contents.main(["show", "--cwd", str(wt_open), "--json"])
        shown2 = json.loads(buf2.getvalue())
        self.assertEqual(len(shown2["links"]), 1)
        self.assertEqual(contents.compute_badge(shown2), "PR#200")


if __name__ == "__main__":
    unittest.main()
