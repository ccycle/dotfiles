import io
import json
import os
import shlex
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

ORIGINAL_LOOKUP_PR_STATE = contents.lookup_pr_state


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

        gitconfig = self.root / "gitconfig"
        gitconfig.write_text("", encoding="utf-8")

        self.env_patch = mock.patch.dict(
            os.environ,
            {
                "HERDR_CONTENTS_STATE_DIR": str(self.state_dir),
                "HERDR_BIN_PATH": str(stub),
                "HERDR_WORKSPACE_ID": "",
                "GIT_CONFIG_GLOBAL": str(gitconfig),
                "GIT_CONFIG_SYSTEM": "/dev/null",
            },
        )
        self.env_patch.start()
        lookup_patch = mock.patch.object(contents, "lookup_pr_state", return_value=None)
        lookup_patch.start()
        self.addCleanup(lookup_patch.stop)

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

    def test_linear_issue_url_inference_dedupe_and_badge(self):
        base = "https://linear.app/acme/issue/ABC-123"
        entry = {"links": []}
        for url in (f"{base}/fix-the-thing", base, f"{base}?comment=1", "https://linear.app/acme/issue/abc-123/renamed#c"):
            parsed = contents.normalize_url(url)
            self.assertEqual((parsed["kind"], parsed["ref"]), ("issue", "ABC-123"))
            self.assertEqual(parsed["norm_url"], "linear.app/acme/issue/ABC-123")
            contents.upsert_link(entry, parsed)
        self.assertEqual(len(entry["links"]), 1)
        self.assertEqual(contents.compute_badge(entry), "ABC-123")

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


    def write_workspaces(self, workspaces):
        self.workspaces_file.write_text(json.dumps({"result": {"workspaces": workspaces}}), encoding="utf-8")

    def write_entry(self, entry):
        entries = self.state_dir / "entries"
        entries.mkdir(parents=True, exist_ok=True)
        (entries / f"{entry['entry_key']}.json").write_text(json.dumps(entry), encoding="utf-8")

    def make_repo_with_worktree(self):
        repo = self.root / "repo"
        init_git_repo(repo, "main")
        wt = self.root / "wt-feat"
        subprocess.run(["git", "-C", str(repo), "worktree", "add", "-b", "feat", str(wt)], check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        return repo, wt

    def herdr_calls(self, prefix):
        if not self.herdr_log.exists():
            return 0
        return sum(1 for line in self.herdr_log.read_text(encoding="utf-8").splitlines() if line.startswith(prefix))

    def run_picker_action(self, action, fields, answers, state_file=None, query=""):
        out = io.StringIO()
        with mock.patch.object(contents.sys, "stdin", io.StringIO()), mock.patch("builtins.input", side_effect=answers) as inp, redirect_stdout(out):
            contents.perform_picker_action(action, fields, state_file, query=query)
        return out.getvalue(), inp

    def test_fast_git_branch_reads_head_without_git_subprocess(self):
        repo, wt = self.make_repo_with_worktree()
        self.assertTrue((wt / ".git").is_file())
        with mock.patch.object(contents, "run_cmd", side_effect=AssertionError("git subprocess used")):
            self.assertEqual(contents.fast_git_branch(str(repo)), "main")
            self.assertEqual(contents.fast_git_branch(str(wt)), "feat")
        subprocess.run(["git", "-C", str(wt), "checkout", "--detach"], check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        with mock.patch.object(contents, "run_cmd", side_effect=AssertionError("git subprocess used")):
            self.assertEqual(contents.fast_git_branch(str(wt)), "")

        no_git = self.root / "plain"
        no_git.mkdir()
        fallback = subprocess.CompletedProcess([], 0, stdout="from-git\n")
        with mock.patch.object(contents, "run_cmd", return_value=fallback) as run:
            self.assertEqual(contents.fast_git_branch(str(no_git)), "from-git")
        self.assertEqual(run.call_args.args[0][-2:], ["branch", "--show-current"])

    def test_all_mode_indexes_workspaces_once_and_matches_by_repo_branch(self):
        repo, wt = self.make_repo_with_worktree()
        repo_key = os.path.realpath(str(repo / ".git"))
        self.write_workspaces(
            [
                {"workspace_id": "w1", "label": "feat", "agent_status": "blocked", "worktree": {"checkout_path": str(wt), "repo_key": str(repo / ".git")}},
                {"workspace_id": "w2", "label": "main", "agent_status": "idle", "worktree": {"checkout_path": str(repo), "repo_key": str(repo / ".git")}},
                {"workspace_id": "w3", "label": "scratch", "agent_status": "working"},
            ]
        )
        for i in range(20):
            self.write_entry({"entry_key": f"gone-{i}", "repo_key": repo_key, "branch": f"gone-{i}", "checkout_path": f"/nonexistent/gone-{i}", "links": [{"url": f"https://github.com/o/r/issues/{i}", "ref": f"Issue#{i}", "kind": "issue"}]})
        self.write_entry({"entry_key": "moved-feat", "repo_key": repo_key, "branch": "feat", "checkout_path": "/nonexistent/old-feat", "links": [{"url": "https://github.com/o/r/pull/1", "ref": "PR#1", "kind": "pr"}]})
        self.write_entry({"entry_key": "main", "repo_key": repo_key, "branch": "main", "checkout_path": str(repo), "summary": "main summary", "links": []})
        self.write_entry({"entry_key": "ws__scratch", "workspace_label": "scratch", "summary": "scratch summary", "links": []})

        real_fast = contents.fast_git_branch
        with mock.patch.object(contents, "git_info", side_effect=AssertionError("git_info used")), mock.patch.object(contents, "fast_git_branch", side_effect=real_fast) as fast:
            lines = contents.render_picker_lines({"mode": "all", "archived": True, "current_key": "main"})
        self.assertEqual(fast.call_count, 2)
        self.assertEqual(self.herdr_calls("workspace list"), 1)

        by_key = {line.split("\t")[0]: line.split("\t") for line in lines}
        self.assertEqual(by_key["moved-feat"][3], "w1")
        self.assertEqual(by_key["moved-feat"][5], "open")
        self.assertEqual(by_key["main"][3], "w2")
        self.assertEqual(by_key["ws__scratch"][3], "w3")
        self.assertEqual(by_key["gone-0"][5], "removed")

        R, B = contents.ANSI_RESET, contents.ANSI_BOLD
        self.assertIn(f"{contents.ANSI_RED}●{R} {B}feat{R}", by_key["moved-feat"][6])
        self.assertIn(f"{contents.ANSI_GREEN}○{R} {B}main{R}", by_key["main"][6])
        self.assertIn(f"{contents.ANSI_YELLOW}●{R} {B}scratch{R}", by_key["ws__scratch"][6])
        self.assertIn(f"{contents.ANSI_DIM}·{R} {B}gone-0{R}", by_key["gone-0"][6])
        self.assertFalse(any("[blocked]" in line or "[idle]" in line for line in lines))

        preview = io.StringIO()
        with redirect_stdout(preview):
            contents.main(["preview", "moved-feat"])
        self.assertIn(f"{contents.ANSI_RED}●{R} {B}feat{R}  {contents.ANSI_RED}[blocked]{R}", preview.getvalue())

    def test_picker_toggle_writes_lines_and_header_files(self):
        self.write_entry({"entry_key": "ws__scratch", "workspace_label": "scratch", "summary": "hello", "links": []})
        state_file = self.root / "state.json"
        lines_file = self.root / "lines.txt"
        header_file = self.root / "header.txt"
        state_file.write_text(json.dumps({"mode": "current", "current_key": "ws__scratch"}), encoding="utf-8")
        contents.main(["picker-toggle", "--state-file", str(state_file), "--lines-file", str(lines_file), "--header-file", str(header_file), "mode"])
        state = json.loads(state_file.read_text(encoding="utf-8"))
        self.assertEqual(state["mode"], "all")
        self.assertEqual(lines_file.read_text(encoding="utf-8"), "".join(f"{l}\n" for l in contents.render_picker_lines(state)))
        self.assertIn("ALL WORKSPACES", header_file.read_text(encoding="utf-8"))
        self.assertIn("ctrl-a/l/d: add/edit/delete link", header_file.read_text(encoding="utf-8"))

    def test_edit_link_and_remove_link_from_entry(self):
        pr = contents.normalize_url("https://github.com/o/r/pull/1")
        issue = contents.normalize_url("https://github.com/o/r/issues/2")
        entry = {"links": []}
        contents.upsert_link(entry, pr, title="PR one")
        contents.upsert_link(entry, issue, title="Issue two")

        with self.assertRaises(ValueError):
            contents.edit_link(entry, pr["url"], kind="bogus", title="x")
        self.assertEqual(entry["links"][0]["title"], "PR one")
        with self.assertRaises(ValueError):
            contents.edit_link(entry, "https://github.com/o/r/pull/404")

        moved = contents.edit_link(entry, pr["url"], contents.normalize_url("https://github.com/o/r/pull/3"), kind="pr", title="PR three")
        self.assertIs(moved, entry["links"][0])
        self.assertEqual((moved["url"], moved["norm_url"], moved["ref"], moved["title"]), ("https://github.com/o/r/pull/3", "github.com/o/r/pull/3", "PR#3", "PR three"))
        self.assertEqual(len(entry["links"]), 2)

        merged = contents.edit_link(entry, "https://github.com/o/r/pull/3", contents.normalize_url("https://github.com/o/r/issues/2#top"), kind="issue", title="Merged")
        self.assertEqual(entry["links"], [merged])
        self.assertEqual((merged["norm_url"], merged["ref"], merged["title"]), ("github.com/o/r/issues/2", "Issue#2", "Merged"))

        self.assertEqual(contents.remove_link_from_entry(entry, "https://github.com/o/r/pull/999"), 0)
        self.assertEqual(contents.remove_link_from_entry(entry, "https://github.com/o/r/issues/2/files"), 1)
        self.assertEqual(entry["links"], [])

    def test_pr_state_normalization(self):
        self.assertEqual(
            [contents.pr_state_from_gh(i) for i in (
                {"state": "OPEN", "isDraft": True},
                {"state": "OPEN", "isDraft": False},
                {"state": "MERGED", "isDraft": False},
                {"state": "CLOSED", "isDraft": False},
            )],
            ["draft", "open", "merged", "closed"],
        )
        self.assertEqual(
            [contents.pr_state_from_forgejo(i) for i in (
                {"state": "open", "draft": True, "merged": False},
                {"state": "open", "draft": False, "merged": False},
                {"state": "closed", "draft": False, "merged": True},
                {"state": "closed", "draft": False, "merged": False},
            )],
            ["draft", "open", "merged", "closed"],
        )

    def test_sync_reports_pr_state_token(self):
        repo = self.root / "repo"
        init_git_repo(repo, "feat")
        self.write_workspaces([
            {"workspace_id": "w5", "label": "feat", "worktree": {"checkout_path": str(repo), "repo_key": str(repo / ".git")}},
        ])
        ctx = contents.resolve_target(None, str(repo))
        url = "https://github.com/o/r/pull/9"
        with mock.patch.object(contents, "lookup_pr_state", return_value="draft"), redirect_stdout(io.StringIO()):
            contents.main(["add", "--cwd", str(repo), url, "--title", "Feat"])
        self.assertTrue(self.herdr_log.read_text(encoding="utf-8").rstrip().endswith(
            "--clear-token links_ref --token pr_draft=PR#9 --clear-token pr_open --clear-token pr_merged --clear-token pr_closed"))
        with mock.patch.object(contents, "lookup_pr_state", return_value="merged") as lookup:
            entry, _ = contents.sync_entry(ctx, force=True)
        self.assertEqual(lookup.call_count, 1)
        self.assertEqual(entry["links"][0]["pr_state"], "merged")
        self.assertTrue(self.herdr_log.read_text(encoding="utf-8").rstrip().endswith(
            "--clear-token links_ref --clear-token pr_draft --clear-token pr_open --token pr_merged=PR#9 --clear-token pr_closed"))

        del entry["links"][0]["pr_state"]
        contents.push_metadata(entry, "w5")
        self.assertTrue(self.herdr_log.read_text(encoding="utf-8").rstrip().endswith(
            "--token links_ref=PR#9 --clear-token pr_draft --clear-token pr_open --clear-token pr_merged --clear-token pr_closed"))

    def test_add_pr_sets_state_and_sync_keeps_added_by(self):
        repo = self.root / "repo"
        init_git_repo(repo, "feat")
        url = "https://github.com/o/r/pull/9"
        args = mock.Mock(workspace=None, cwd=str(repo), url=url, kind="pr", title="t", added_by="forgejo-create-pr", json=True)
        with mock.patch.object(contents, "lookup_pr_state", return_value="open"), redirect_stdout(io.StringIO()):
            contents.cmd_add(args)
        ctx = contents.resolve_target(None, str(repo))
        with mock.patch.object(contents, "lookup_pr_state", return_value="open") as lookup:
            entry, changed = contents.sync_entry(ctx, force=True)
        self.assertFalse(changed)
        lookup.assert_called_once_with(url)
        link = entry["links"][0]
        self.assertEqual((link["pr_state"], link["added_by"]), ("open", "forgejo-create-pr"))

    def test_sync_all_refreshes_merged_forgejo_pr_whose_head_ref_changed(self):
        repo, wt = self.make_repo_with_worktree()
        subprocess.run(["git", "-C", str(repo), "remote", "add", "origin", "https://forgejo.example.internal/owner/repo.git"], check=True)
        self.write_workspaces([
            {"workspace_id": "w1", "label": "main", "focused": True, "worktree": {"checkout_path": str(repo), "repo_key": str(repo / ".git"), "repo_name": "repo"}},
            {"workspace_id": "w2", "label": "feat", "focused": False, "worktree": {"checkout_path": str(wt), "repo_key": str(repo / ".git"), "repo_name": "repo"}},
        ])
        pr_url = "https://forgejo.example.internal/owner/repo/pulls/42"
        with mock.patch.object(contents, "lookup_pr_state", return_value="open"), redirect_stdout(io.StringIO()):
            contents.main(["add", "--cwd", str(wt), pr_url, "--title", "Merged PR"])

        real_run_cmd = contents.run_cmd
        curl_urls = []

        def fake_run_cmd(cmd, cwd=None, timeout=5):
            if cmd[0] == contents.curl_bin():
                url = cmd[-1]
                curl_urls.append(url)
                if "/pulls?" in url:
                    raise AssertionError(f"unexpected PR list request: {url}")
                if url == "https://forgejo.example.internal/api/v1/repos/owner/repo/pulls/42":
                    return subprocess.CompletedProcess(cmd, 0, stdout=json.dumps({
                        "number": 42,
                        "state": "closed",
                        "merged": True,
                        "draft": False,
                        "head": {"ref": "refs/pull/42/head"},
                    }))
            return real_run_cmd(cmd, cwd=cwd, timeout=timeout)

        out = io.StringIO()
        with mock.patch.object(contents, "lookup_pr_state", side_effect=ORIGINAL_LOOKUP_PR_STATE), mock.patch.object(contents, "run_cmd", side_effect=fake_run_cmd), redirect_stdout(out):
            contents.main(["sync", "--all", "--force", "--json"])
        self.assertEqual(json.loads(out.getvalue()), {"checked": 2, "updated": 1})
        self.assertEqual(curl_urls, ["https://forgejo.example.internal/api/v1/repos/owner/repo/pulls/42"])

        ctx_wt = contents.resolve_target(cwd_arg=str(wt))
        entry = contents.load_entry(ctx_wt["entry_key"])
        self.assertEqual(entry["links"][0]["pr_state"], "merged")
        self.assertIn("workspace report-metadata w2 --source herdr-contents --clear-token links_ref --clear-token pr_draft --clear-token pr_open --token pr_merged=PR#42 --clear-token pr_closed", self.herdr_log.read_text(encoding="utf-8"))

    def test_terminal_pr_states_trigger_zero_requests(self):
        repo = self.root / "repo"
        init_git_repo(repo, "main")
        wt_merged = self.root / "wt-merged"
        wt_closed = self.root / "wt-closed"
        subprocess.run(["git", "-C", str(repo), "worktree", "add", "-b", "feat-m", str(wt_merged)], check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        subprocess.run(["git", "-C", str(repo), "worktree", "add", "-b", "feat-c", str(wt_closed)], check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        self.write_workspaces([
            {"workspace_id": "w1", "label": "feat-m", "worktree": {"checkout_path": str(wt_merged), "repo_key": str(repo / ".git")}},
            {"workspace_id": "w2", "label": "feat-c", "worktree": {"checkout_path": str(wt_closed), "repo_key": str(repo / ".git")}},
        ])
        with mock.patch.object(contents, "lookup_pr_state", side_effect=["merged", "closed"]):
            contents.main(["add", "--cwd", str(wt_merged), "https://github.com/o/r/pull/10"])
            contents.main(["add", "--cwd", str(wt_closed), "https://github.com/o/r/pull/11"])

        with mock.patch.object(contents, "lookup_pr_state") as lookup, redirect_stdout(io.StringIO()):
            contents.sync_entry(contents.resolve_target(cwd_arg=str(wt_merged)), force=False)
            contents.sync_entry(contents.resolve_target(cwd_arg=str(wt_merged)), force=True)
            contents.sync_entry(contents.resolve_target(cwd_arg=str(wt_closed)), force=True)
            contents.main(["sync", "--all", "--force"])
        self.assertEqual(lookup.call_count, 0)

    def test_non_terminal_pr_queried_once_per_ttl(self):
        repo, wt = self.make_repo_with_worktree()
        ctx = contents.resolve_target(cwd_arg=str(wt))
        with mock.patch.object(contents, "lookup_pr_state", return_value=None):
            contents.main(["add", "--cwd", str(wt), "https://github.com/o/r/pull/12"])

        with mock.patch.object(contents.time, "time", return_value=1000), mock.patch.object(contents, "lookup_pr_state", return_value="draft") as lookup:
            entry, changed = contents.sync_entry(ctx, force=False)
        self.assertTrue(changed)
        self.assertEqual(entry["links"][0]["pr_state"], "draft")
        self.assertEqual(lookup.call_count, 1)

        with mock.patch.object(contents.time, "time", return_value=1000 + contents.PR_SYNC_TTL_SECONDS - 1), mock.patch.object(contents, "lookup_pr_state", return_value="open") as lookup:
            entry, changed = contents.sync_entry(ctx, force=False)
        self.assertFalse(changed)
        self.assertEqual(entry["links"][0]["pr_state"], "draft")
        self.assertEqual(lookup.call_count, 0)

        with mock.patch.object(contents.time, "time", return_value=1000 + contents.PR_SYNC_TTL_SECONDS), mock.patch.object(contents, "lookup_pr_state", return_value="open") as lookup:
            entry, changed = contents.sync_entry(ctx, force=False)
        self.assertTrue(changed)
        self.assertEqual(entry["links"][0]["pr_state"], "open")
        self.assertEqual(lookup.call_count, 1)

        with mock.patch.object(contents.time, "time", return_value=1000 + contents.PR_SYNC_TTL_SECONDS + 10), mock.patch.object(contents, "lookup_pr_state", return_value="open") as lookup:
            _, changed = contents.sync_entry(ctx, force=False)
        self.assertFalse(changed)
        self.assertEqual(lookup.call_count, 0)

    def test_sync_without_pr_links_skips_requests_and_persistence(self):
        repo, wt = self.make_repo_with_worktree()
        self.write_workspaces([
            {"workspace_id": "w2", "label": "feat", "worktree": {"checkout_path": str(wt), "repo_key": str(repo / ".git")}},
        ])
        ctx = contents.resolve_target(cwd_arg=str(wt))
        with mock.patch.object(contents, "lookup_pr_state") as lookup, mock.patch.object(contents, "run_cmd") as run_cmd:
            _, changed = contents.sync_entry(ctx, force=True)
        self.assertFalse(changed)
        self.assertEqual(lookup.call_count, 0)
        self.assertEqual(run_cmd.call_count, 0)
        self.assertFalse(contents.entry_path(ctx["entry_key"]).exists())
        self.assertEqual(contents.load_all_entries(), [])

    def test_failed_pr_lookup_keeps_stored_state(self):
        repo, wt = self.make_repo_with_worktree()
        url = "https://forgejo.example.internal/owner/repo/pulls/77"
        with mock.patch.object(contents, "lookup_pr_state", return_value="open"):
            contents.main(["add", "--cwd", str(wt), url])
        ctx = contents.resolve_target(cwd_arg=str(wt))
        real_run_cmd = contents.run_cmd

        def failing_curl(cmd, cwd=None, timeout=5):
            if cmd[0] == contents.curl_bin():
                return subprocess.CompletedProcess(cmd, 22, stdout="", stderr="error")
            return real_run_cmd(cmd, cwd=cwd, timeout=timeout)

        with mock.patch.object(contents, "lookup_pr_state", side_effect=ORIGINAL_LOOKUP_PR_STATE), mock.patch.object(contents, "run_cmd", side_effect=failing_curl):
            entry, changed = contents.sync_entry(ctx, force=True)
        self.assertFalse(changed)
        self.assertEqual(entry["links"][0]["pr_state"], "open")

    def test_picker_all_mode_refreshes_non_focused_workspace(self):
        repo, wt = self.make_repo_with_worktree()
        self.write_workspaces([
            {"workspace_id": "w1", "label": "main", "focused": True, "worktree": {"checkout_path": str(repo), "repo_key": str(repo / ".git"), "repo_name": "repo"}},
            {"workspace_id": "w2", "label": "feat", "focused": False, "worktree": {"checkout_path": str(wt), "repo_key": str(repo / ".git"), "repo_name": "repo"}},
        ])
        pr_url = "https://forgejo.example.internal/owner/repo/pulls/88"
        with mock.patch.object(contents.time, "time", return_value=1000), mock.patch.object(contents, "lookup_pr_state", return_value="open"):
            contents.main(["add", "--cwd", str(wt), pr_url])

        real_subproc_run = subprocess.run

        def fake_subproc_run(cmd, *args, **kwargs):
            if cmd[:1] == ["fzf"]:
                return subprocess.CompletedProcess(cmd, 1, stdout="")
            return real_subproc_run(cmd, *args, **kwargs)

        with mock.patch.object(contents.time, "time", return_value=1000 + contents.PR_SYNC_TTL_SECONDS), mock.patch.object(contents, "lookup_pr_state", return_value="merged") as lookup, mock.patch.object(contents.subprocess, "run", side_effect=fake_subproc_run):
            contents.main(["picker", "--mode", "all"])
        lookup.assert_called_once_with(pr_url)
        ctx_wt = contents.resolve_target(cwd_arg=str(wt))
        self.assertEqual(contents.load_entry(ctx_wt["entry_key"])["links"][0]["pr_state"], "merged")

    def test_sidebar_config_colors_each_pr_state_token(self):
        import tomllib
        config = Path(os.environ["PYTHONPATH"]).parent / "config.toml"
        rows = tomllib.loads(config.read_text(encoding="utf-8"))["ui"]["sidebar"]["spaces"]["rows"]
        styled = {cell["token"]: cell["fg"] for row in rows for cell in row if isinstance(cell, dict)}
        self.assertEqual(
            styled,
            {"$pr_draft": "#8b949e", "$pr_open": "#3fb950", "$pr_merged": "#a371f7", "$pr_closed": "#f85149"},
        )
        self.assertEqual({f"$pr_{s}" for s in contents.PR_STATES}, set(styled))

    def test_edit_cli_keeps_unspecified_fields(self):
        repo = self.root / "repo"
        init_git_repo(repo, "feat")
        contents.main(["add", "--cwd", str(repo), "https://github.com/o/r/pull/7", "--title", "Old"])
        contents.main(["edit", "--cwd", str(repo), "https://github.com/o/r/pull/7/files", "--title", "New"])
        buf = io.StringIO()
        with redirect_stdout(buf):
            contents.main(["show", "--cwd", str(repo), "--json"])
        links = json.loads(buf.getvalue())["links"]
        self.assertEqual([(l["url"], l["kind"], l["title"]) for l in links], [("https://github.com/o/r/pull/7", "pr", "New")])

    def test_picker_link_actions(self):
        ctx = {"entry_key": "ws__scratch", "workspace_label": "scratch", "workspace_id": "w9", "checkout_path": None}
        state_file = self.root / "state.json"
        state_file.write_text(json.dumps({"mode": "current", "current_key": "ws__scratch", "current_ws": "w9", "current_ctx": ctx}), encoding="utf-8")

        def links():
            entry = contents.load_entry("ws__scratch")
            return [(l["url"], l["kind"], l["title"]) for l in entry["links"]] if entry else []

        self.run_picker_action("add-link", [], [""], state_file)
        self.assertEqual(links(), [])
        self.run_picker_action("add-link", [], KeyboardInterrupt(), state_file)
        self.assertEqual(links(), [])

        out, inp = self.run_picker_action("add-link", ["", "empty", "", "", "", ""], ["not a url", "https://github.com/o/r/pull/5", "My PR", ""], state_file)
        self.assertIn("unsupported URL", out)
        self.assertEqual(links(), [("https://github.com/o/r/pull/5", "pr", "My PR")])
        self.assertIn("Kind (pr/issue/report/preview/note/doc/ref) [pr]: ", [c.args[0] for c in inp.call_args_list])
        self.assertIn("workspace report-metadata w9 --source herdr-contents --token links_ref=PR#5", self.herdr_log.read_text(encoding="utf-8"))

        _, inp = self.run_picker_action("add-link", [], ["", "", ""], state_file, query="https://example.com/doc")
        self.assertEqual(inp.call_args_list[0].args[0], "URL (empty to cancel) [https://example.com/doc]: ")
        self.assertEqual(links()[-1], ("https://example.com/doc", "ref", ""))

        out, _ = self.run_picker_action("edit-link", ["ws__scratch", "note", "", "w9", "", "open"], [""], state_file)
        self.assertIn("Select a link row first.", out)

        link_row = ["ws__scratch", "link", "https://github.com/o/r/pull/5", "w9", "", "open"]
        _, inp = self.run_picker_action("edit-link", link_row, ["https://github.com/o/r/issues/9", "Renamed", "issue"], state_file)
        self.assertEqual(inp.call_args_list[1].args[0], "Title [My PR]: ")
        self.assertEqual(links()[0], ("https://github.com/o/r/issues/9", "issue", "Renamed"))

        issue_row = ["ws__scratch", "link", "https://github.com/o/r/issues/9", "w9", "", "open"]
        out, _ = self.run_picker_action("delete-link", issue_row, ["n"], state_file)
        self.assertIn("Cancelled.", out)
        self.assertEqual(len(links()), 2)
        self.run_picker_action("delete-link", issue_row, ["y"], state_file)
        self.assertEqual(links(), [("https://example.com/doc", "ref", "")])

        pr_url = "https://github.com/o/r/pull/6"
        with mock.patch.object(contents.time, "time", return_value=1000), mock.patch.object(contents, "lookup_pr_state", return_value="open") as lookup:
            self.run_picker_action("add-link", ["", "empty", "", "", "", ""], [pr_url, "", ""], state_file)
        lookup.assert_called_once_with(pr_url)
        entry = contents.load_entry("ws__scratch")
        self.assertEqual(entry["links"][-1]["pr_state"], "open")
        self.assertEqual(entry["last_pr_sync_at"], 1000)
        self.assertIn("--clear-token links_ref --clear-token pr_draft --token pr_open=PR#6", self.herdr_log.read_text(encoding="utf-8").splitlines()[-1])

        repo = self.root / "repo"
        init_git_repo(repo, "feat")
        with mock.patch.object(contents.subprocess, "run", return_value=subprocess.CompletedProcess([], 1, stdout="")) as run:
            contents.main(["picker", "--cwd", str(repo)])
        fzf_cmd = next(c.args[0] for c in run.call_args_list if c.args and c.args[0][:1] == ["fzf"])
        binds = {arg.split(":", 1)[0]: arg for arg in fzf_cmd if arg.startswith("--bind=")}
        self.assertIn("--query={q} add-link {1} {2}", binds["--bind=ctrl-a"])
        self.assertIn("edit-link {1} {2}", binds["--bind=ctrl-l"])
        self.assertIn("delete-link {1} {2}", binds["--bind=ctrl-d"])
        self.assertIn("edit-note {1} {2}", binds["--bind=ctrl-e"])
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
        contents.main(["add", "--cwd", str(wt), pr_a, "--title", "First"])
        contents.main(["add", "--cwd", str(wt), pr_b, "--title", "Second"])
        contents.main(["add", "--cwd", str(wt), doc_c, "--title", "Third"])
        ctx = contents.resolve_target(cwd_arg=str(wt))
        key = ctx["entry_key"]

        def link_urls():
            return [l["url"] for l in contents.load_entry(key)["links"]]

        self.herdr_log.write_text("", encoding="utf-8")
        contents.perform_picker_action("move-up", [key, "link", pr_a, "w1", str(wt), "open"])
        self.assertEqual(link_urls(), [pr_a, pr_b, doc_c])
        self.assertEqual(self.herdr_calls("workspace report-metadata"), 0)

        contents.perform_picker_action("move-down", [key, "link", doc_c, "w1", str(wt), "open"])
        self.assertEqual(link_urls(), [pr_a, pr_b, doc_c])
        self.assertEqual(self.herdr_calls("workspace report-metadata"), 0)

        contents.perform_picker_action("move-up", [key, "note", "", "w1", str(wt), "open"])
        self.assertEqual(link_urls(), [pr_a, pr_b, doc_c])

        contents.perform_picker_action("move-up", [key, "link", pr_b, "w1", str(wt), "open"])
        self.assertEqual(link_urls(), [pr_b, pr_a, doc_c])
        self.assertIn("workspace report-metadata w1 --source herdr-contents --token links_ref=PR#2 +2", self.herdr_log.read_text(encoding="utf-8"))

        contents.perform_picker_action("move-down", [key, "link", pr_b, "w1", str(wt), "open"])
        self.assertEqual(link_urls(), [pr_a, pr_b, doc_c])
        self.assertIn("workspace report-metadata w1 --source herdr-contents --token links_ref=PR#1 +2", self.herdr_log.read_text(encoding="utf-8"))

        lines = contents.render_picker_lines({"mode": "current", "archived": False, "current_key": key, "current_ws": "w1"})
        self.assertEqual([line.split("\t")[2] for line in lines], [pr_a, pr_b, doc_c])

        with mock.patch.object(contents.subprocess, "run", return_value=subprocess.CompletedProcess([], 1, stdout="")) as run:
            contents.main(["picker", "--cwd", str(wt)])
        fzf_cmd = next(c.args[0] for c in run.call_args_list if c.args and c.args[0][:1] == ["fzf"])
        self.assertIn("--id-nth=1,2,3", fzf_cmd)
        binds = {arg.split(":", 1)[0]: arg for arg in fzf_cmd if arg.startswith("--bind=")}
        for k, act in (("shift-up", "move-up"), ("shift-down", "move-down")):
            self.assertIn(f"track-current+execute-silent(", binds[f"--bind={k}"])
            self.assertIn(f"{act} {{1}} {{2}} {{3}} {{4}} {{5}} {{6}}", binds[f"--bind={k}"])
            self.assertIn("+reload-sync(", binds[f"--bind={k}"])


    def sync_with_tokens(self, repo, tokens):
        self.write_workspaces([
            {"workspace_id": "w7", "label": "repo", "tokens": tokens, "worktree": {"checkout_path": str(repo), "repo_key": str(repo / ".git")}},
        ])
        self.herdr_log.write_text("", encoding="utf-8")
        with redirect_stdout(io.StringIO()):
            contents.main(["sync", "--all", "--force"])
        return [line for line in self.herdr_log.read_text(encoding="utf-8").splitlines() if "report-metadata" in line]

    def test_sync_clears_badge_of_links_removed_from_state_file(self):
        repo = self.root / "repo"
        init_git_repo(repo, "feat")
        with redirect_stdout(io.StringIO()):
            contents.main(["add", "--cwd", str(repo), "https://github.com/o/r/pull/1025"])
        entry_file = next(contents.entries_dir().glob("*.json"))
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
        with mock.patch.object(contents, "lookup_pr_state", return_value="merged"), redirect_stdout(io.StringIO()):
            contents.main(["add", "--cwd", str(repo), "https://github.com/o/r/pull/1027"])
        self.assertEqual(self.sync_with_tokens(repo, {"pr_merged": "PR#1027"}), [])
        subprocess.run(["git", "-C", str(repo), "switch", "-c", "master"], check=True, stderr=subprocess.DEVNULL)

        pushed = self.sync_with_tokens(repo, {"pr_merged": "PR#1027"})
        self.assertEqual(len(pushed), 1)
        self.assertIn("--clear-token pr_merged", pushed[0])

    def test_sync_notify_shows_herdr_notification(self):
        repo, wt = self.make_repo_with_worktree()
        self.write_workspaces([
            {"workspace_id": "w1", "label": "feat", "focused": True, "worktree": {"checkout_path": str(wt), "repo_key": str(repo / ".git"), "repo_name": "repo"}},
        ])
        out = io.StringIO()
        with mock.patch.object(contents, "sync_all_workspaces", return_value=(3, 1)), redirect_stdout(out):
            contents.main(["sync", "--all", "--force", "--notify"])
        self.assertEqual(out.getvalue().strip(), "synced 3 workspace(s), updated 1")
        self.assertIn(
            "notification show Synced workspace contents --body synced 3 workspace(s), updated 1",
            self.herdr_log.read_text(encoding="utf-8"),
        )

    def test_picker_subcommands_run_this_script_not_the_installed_binary(self):
        installed = self.bin_dir / "herdr-contents"
        installed.write_text("#!/bin/sh\n", encoding="utf-8")
        installed.chmod(0o755)
        real_run = subprocess.run
        fzf_cmd = []

        def fake_run(cmd, *args, **kwargs):
            if cmd[0] != "fzf":
                return real_run(cmd, *args, **kwargs)
            fzf_cmd.extend(cmd)
            return subprocess.CompletedProcess(cmd, 1, stdout="")

        args = mock.Mock(mode="current", workspace=None, cwd=str(self.root))
        with mock.patch.object(contents, "sync_entry"), mock.patch.object(contents.subprocess, "run", side_effect=fake_run):
            contents.cmd_picker(args)

        joined = " ".join(fzf_cmd)
        self_bin = shlex.join([sys.executable, "-I", os.path.abspath(contents.__file__)])
        for sub in ("picker-action", "picker-lines", "picker-toggle", "preview", "sync"):
            self.assertIn(f"{self_bin} {sub} ", joined)
        self.assertNotIn(str(installed), joined)


if __name__ == "__main__":
    unittest.main()
