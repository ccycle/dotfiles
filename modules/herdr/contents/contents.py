import argparse
import base64
import fcntl
import hashlib
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import time
from contextlib import contextmanager
from datetime import datetime, timezone
from pathlib import Path
from urllib.parse import urlsplit, urlunsplit

SCHEMA_VERSION = 1
PR_SYNC_TTL_SECONDS = 300
ALLOWED_KINDS = ("pr", "issue", "report", "preview", "note", "doc", "ref")
ALLOWED_SCHEMES = {"http", "https", "herdr", "obsidian", "file"}
ANSI_RESET = "\033[0m"
ANSI_BOLD = "\033[1m"
ANSI_DIM = "\033[2m"
ANSI_CYAN = "\033[36m"
ANSI_GREEN = "\033[32m"
ANSI_YELLOW = "\033[33m"
ANSI_MAGENTA = "\033[35m"
ANSI_BLUE = "\033[34m"
ANSI_RED = "\033[31m"
SIDEBAR_STATE_ICONS = {"blocked": "●", "working": "●", "done": "●", "idle": "○"}
GIT_HEAD_BRANCH_PREFIX = "ref: refs/heads/"
GIT_REFTABLE_HEAD_PLACEHOLDER = ".invalid"


def state_root():
    override = os.environ.get("HERDR_CONTENTS_STATE_DIR")
    if override:
        return Path(override)
    xdg = os.environ.get("XDG_STATE_HOME") or str(Path.home() / ".local" / "state")
    return Path(xdg) / "herdr-contents"


def entries_dir():
    return state_root() / "entries"


def notes_dir():
    return state_root() / "notes"


def locks_dir():
    return state_root() / "locks"


def herdr_bin():
    return os.environ.get("HERDR_BIN_PATH") or "herdr"


def curl_bin():
    if os.access("/usr/bin/curl", os.X_OK):
        return "/usr/bin/curl"
    return shutil.which("curl") or "curl"


def now_iso():
    return datetime.now(timezone.utc).astimezone().isoformat(timespec="seconds")


def sanitize_slug(value, max_len=64):
    cleaned = re.sub(r"[^A-Za-z0-9._-]+", "-", value.strip()).strip("-.")
    return (cleaned or "unnamed")[:max_len]


def run_cmd(cmd, cwd=None, timeout=5):
    try:
        return subprocess.run(
            cmd,
            cwd=cwd,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
            timeout=timeout,
            check=False,
        )
    except (OSError, subprocess.TimeoutExpired):
        return None


def herdr_json(args, timeout=4):
    proc = run_cmd([herdr_bin(), *args], timeout=timeout)
    if not proc or proc.returncode != 0 or not proc.stdout.strip():
        return None
    try:
        return json.loads(proc.stdout)
    except json.JSONDecodeError:
        return None


def list_live_workspaces():
    data = herdr_json(["workspace", "list"])
    if not data:
        return []
    return data.get("result", {}).get("workspaces", [])


def get_workspace(workspace_id):
    data = herdr_json(["workspace", "get", workspace_id])
    if not data:
        return None
    return data.get("result", {}).get("workspace") or data.get("result")


def list_live_agents():
    data = herdr_json(["agent", "list"])
    if not data:
        return []
    return data.get("result", {}).get("agents", [])


def git_info(cwd):
    proc_common = run_cmd(
        ["git", "-C", str(cwd), "rev-parse", "--path-format=absolute", "--git-common-dir"]
    )
    if not proc_common or proc_common.returncode != 0:
        return None
    common_dir = os.path.realpath(proc_common.stdout.strip())
    proc_top = run_cmd(["git", "-C", str(cwd), "rev-parse", "--show-toplevel"])
    checkout_path = (
        os.path.realpath(proc_top.stdout.strip())
        if proc_top and proc_top.returncode == 0
        else os.path.realpath(str(cwd))
    )
    proc_branch = run_cmd(["git", "-C", str(cwd), "branch", "--show-current"])
    branch = proc_branch.stdout.strip() if proc_branch and proc_branch.returncode == 0 else ""
    repo_name = Path(common_dir).parent.name
    return {
        "repo_key": common_dir,
        "repo_name": repo_name,
        "branch": branch,
        "checkout_path": checkout_path,
    }


def fast_git_branch(checkout_path):
    dot_git = Path(checkout_path) / ".git"
    try:
        if dot_git.is_file():
            gitdir = dot_git.read_text(encoding="utf-8").strip().removeprefix("gitdir:").strip()
            head_file = dot_git.parent / gitdir / "HEAD"
        else:
            head_file = dot_git / "HEAD"
        head = head_file.read_text(encoding="utf-8").strip()
    except OSError:
        head = ""
    branch = head.removeprefix(GIT_HEAD_BRANCH_PREFIX)
    if head.startswith(GIT_HEAD_BRANCH_PREFIX) and branch != GIT_REFTABLE_HEAD_PLACEHOLDER:
        return branch
    if re.fullmatch(r"[0-9a-f]{40}(?:[0-9a-f]{24})?", head):
        return ""
    proc = run_cmd(["git", "-C", str(checkout_path), "branch", "--show-current"])
    return proc.stdout.strip() if proc and proc.returncode == 0 else ""


def index_workspaces(workspaces):
    by_checkout, by_repo_branch, by_label = {}, {}, {}
    for ws in workspaces:
        wt = ws.get("worktree") or {}
        cp = wt.get("checkout_path")
        rk = wt.get("repo_key")
        if cp:
            by_checkout.setdefault(os.path.realpath(cp), ws)
            branch = fast_git_branch(cp) if rk else ""
            if branch:
                by_repo_branch.setdefault((os.path.realpath(rk), branch), ws)
        elif ws.get("label"):
            by_label.setdefault(ws["label"], ws)
    return {"checkout": by_checkout, "repo_branch": by_repo_branch, "label": by_label}


def make_git_entry_key(repo_key, branch, checkout_path):
    repo_hash = hashlib.sha256(os.path.realpath(repo_key).encode("utf-8")).hexdigest()[:12]
    if branch:
        return f"{repo_hash}__{sanitize_slug(branch, 80)}"
    path_hash = hashlib.sha256(os.path.realpath(checkout_path).encode("utf-8")).hexdigest()[:8]
    return f"{repo_hash}__detached-{path_hash}"


def make_ws_entry_key(label):
    return f"ws__{sanitize_slug(label, 80)}"


def resolve_target(workspace_arg=None, cwd_arg=None):
    workspaces = list_live_workspaces()

    def match_ws_for_checkout(checkout_path):
        real_target = os.path.realpath(checkout_path)
        for ws in workspaces:
            wt = ws.get("worktree") or {}
            cp = wt.get("checkout_path")
            if cp and os.path.realpath(cp) == real_target:
                return ws
        return None

    if workspace_arg:
        matched = next(
            (
                ws
                for ws in workspaces
                if ws.get("workspace_id") == workspace_arg or ws.get("label") == workspace_arg
            ),
            None,
        )
        if not matched:
            matched = get_workspace(workspace_arg)
        if not matched:
            raise ValueError(f"workspace not found: {workspace_arg}")
        return context_from_workspace(matched)

    if cwd_arg:
        info = git_info(cwd_arg)
        ws = match_ws_for_checkout(info["checkout_path"] if info else cwd_arg)
        if info:
            return {
                "entry_key": make_git_entry_key(
                    info["repo_key"], info["branch"], info["checkout_path"]
                ),
                "is_git": True,
                "repo_key": info["repo_key"],
                "repo_name": info["repo_name"],
                "branch": info["branch"],
                "checkout_path": info["checkout_path"],
                "workspace_id": ws.get("workspace_id") if ws else None,
                "workspace_label": ws.get("label") if ws else Path(info["checkout_path"]).name,
            }
        label = ws.get("label") if ws else Path(os.path.realpath(cwd_arg)).name
        return {
            "entry_key": make_ws_entry_key(label),
            "is_git": False,
            "repo_key": None,
            "repo_name": None,
            "branch": None,
            "checkout_path": os.path.realpath(cwd_arg),
            "workspace_id": ws.get("workspace_id") if ws else None,
            "workspace_label": label,
        }

    env_ws_id = os.environ.get("HERDR_WORKSPACE_ID")
    if env_ws_id:
        ws = next((w for w in workspaces if w.get("workspace_id") == env_ws_id), None)
        if not ws:
            ws = get_workspace(env_ws_id)
        if ws:
            return context_from_workspace(ws)

    return resolve_target(cwd_arg=os.getcwd())


def context_from_workspace(ws):
    wt = ws.get("worktree") or {}
    checkout_path = wt.get("checkout_path")
    if checkout_path:
        repo_key = wt.get("repo_key")
        if repo_key and os.path.isdir(checkout_path):
            real_repo_key = os.path.realpath(repo_key)
            real_checkout = os.path.realpath(checkout_path)
            branch = fast_git_branch(real_checkout)
            return {
                "entry_key": make_git_entry_key(real_repo_key, branch, real_checkout),
                "is_git": True,
                "repo_key": real_repo_key,
                "repo_name": wt.get("repo_name") or Path(real_repo_key).parent.name,
                "branch": branch,
                "checkout_path": real_checkout,
                "workspace_id": ws.get("workspace_id"),
                "workspace_label": ws.get("label"),
            }
        info = git_info(checkout_path)
        if info:
            return {
                "entry_key": make_git_entry_key(
                    info["repo_key"], info["branch"], info["checkout_path"]
                ),
                "is_git": True,
                "repo_key": info["repo_key"],
                "repo_name": info["repo_name"],
                "branch": info["branch"],
                "checkout_path": info["checkout_path"],
                "workspace_id": ws.get("workspace_id"),
                "workspace_label": ws.get("label"),
            }
    label = ws.get("label") or ws.get("workspace_id") or "workspace"
    return {
        "entry_key": make_ws_entry_key(label),
        "is_git": False,
        "repo_key": wt.get("repo_key"),
        "repo_name": wt.get("repo_name"),
        "branch": None,
        "checkout_path": checkout_path,
        "workspace_id": ws.get("workspace_id"),
        "workspace_label": label,
    }


def normalize_url(raw_url, base_dir=None):
    raw = raw_url.strip()
    if not raw or any(ch in raw for ch in ("\n", "\r", "\t")):
        raise ValueError(f"invalid URL: {raw_url!r}")
    if "://" not in raw:
        candidate = os.path.expanduser(raw)
        if not os.path.isabs(candidate) and base_dir:
            candidate = os.path.join(base_dir, candidate)
        if os.path.exists(candidate):
            raw = Path(os.path.realpath(candidate)).as_uri()
        else:
            raise ValueError(f"unsupported URL or missing file path: {raw_url}")
    if any(ch.isspace() for ch in raw):
        raise ValueError(f"URL must not contain whitespace: {raw_url!r}")

    parts = urlsplit(raw)
    scheme = parts.scheme.lower()
    if scheme not in ALLOWED_SCHEMES:
        raise ValueError(f"unsupported URL scheme '{scheme}': {raw_url}")

    netloc = parts.netloc.lower()
    path = parts.path.rstrip("/")
    query = parts.query
    ref = None
    inferred_kind = "ref"

    pr_match = re.match(
        r"^/([^/]+/[^/]+)/pulls?/([0-9]+)(?:/(?:files|commits|checks|timeline))?$",
        path,
    )
    issue_match = re.match(r"^/([^/]+/[^/]+)/issues/([0-9]+)(?:/.*)?$", path)

    if pr_match:
        seg = "/pulls/" if "/pulls/" in path else "/pull/"
        path = f"/{pr_match.group(1)}{seg}{pr_match.group(2)}"
        query = ""
        ref = f"PR#{pr_match.group(2)}"
        inferred_kind = "pr"
    elif issue_match:
        path = f"/{issue_match.group(1)}/issues/{issue_match.group(2)}"
        query = ""
        ref = f"Issue#{issue_match.group(2)}"
        inferred_kind = "issue"
    elif scheme == "obsidian":
        inferred_kind = "note"
    elif netloc.startswith("reports.") or "/agent-reports/" in path:
        inferred_kind = "report"
    elif scheme == "https" and netloc.endswith(".internal") and netloc.count(".") >= 3:
        inferred_kind = "preview"
    elif scheme == "file":
        inferred_kind = "note" if path.lower().endswith(".md") else "doc"

    if scheme in ("http", "https"):
        norm_url = f"{netloc}{path}" + (f"?{query}" if query else "")
    else:
        norm_url = urlunsplit((scheme, netloc, path, query, ""))

    return {
        "url": raw,
        "norm_url": norm_url,
        "kind": inferred_kind,
        "ref": ref,
    }


def entry_path(entry_key):
    return entries_dir() / f"{entry_key}.json"


def note_path(entry_key):
    return notes_dir() / f"{entry_key}.md"


@contextmanager
def locked_entry(entry_key):
    locks_dir().mkdir(parents=True, exist_ok=True)
    lock_file = locks_dir() / f"{entry_key}.lock"
    with lock_file.open("a+", encoding="utf-8") as fh:
        fcntl.flock(fh.fileno(), fcntl.LOCK_EX)
        try:
            yield
        finally:
            fcntl.flock(fh.fileno(), fcntl.LOCK_UN)


def default_entry(ctx):
    return {
        "schema_version": SCHEMA_VERSION,
        "entry_key": ctx["entry_key"],
        "repo_key": ctx.get("repo_key"),
        "repo_name": ctx.get("repo_name"),
        "branch": ctx.get("branch"),
        "checkout_path": ctx.get("checkout_path"),
        "workspace_label": ctx.get("workspace_label"),
        "summary": "",
        "links": [],
        "note_file": None,
        "last_pr_sync_at": None,
        "updated_at": now_iso(),
    }


def load_entry(entry_key, ctx=None):
    path = entry_path(entry_key)
    if path.exists():
        try:
            data = json.loads(path.read_text(encoding="utf-8"))
        except json.JSONDecodeError:
            data = default_entry(ctx) if ctx else None
    else:
        data = default_entry(ctx) if ctx else None
    if data and ctx:
        for field in ("repo_key", "repo_name", "branch", "checkout_path", "workspace_label"):
            if ctx.get(field):
                data[field] = ctx[field]
        data["entry_key"] = entry_key
    return data


def save_entry(entry):
    entries_dir().mkdir(parents=True, exist_ok=True)
    entry["updated_at"] = now_iso()
    target = entry_path(entry["entry_key"])
    fd, tmp_name = tempfile.mkstemp(dir=str(entries_dir()), prefix=".tmp-", suffix=".json")
    try:
        with os.fdopen(fd, "w", encoding="utf-8") as fh:
            json.dump(entry, fh, ensure_ascii=False, indent=2)
            fh.write("\n")
        os.replace(tmp_name, target)
    except Exception:
        if os.path.exists(tmp_name):
            os.unlink(tmp_name)
        raise


def compute_badge(entry):
    links = entry.get("links") or []
    if links:
        primary = primary_pr_link(entry) or next(
            (item for item in links if item.get("kind") == "issue" and item.get("ref")),
            None,
        ) or next((item for item in links if item.get("ref")), None)
        if primary:
            ref = primary["ref"]
            return f"{ref} +{len(links) - 1}" if len(links) > 1 else ref
        return "1 link" if len(links) == 1 else f"{len(links)} links"
    nf = entry.get("note_file")
    note_exists = bool(nf and Path(nf).exists() and Path(nf).stat().st_size > 0)
    if entry.get("summary") or note_exists:
        return "note"
    return None


PR_STATES = ("draft", "open", "merged", "closed")
TERMINAL_PR_STATES = ("merged", "closed")


def pr_state_from_gh(item):
    state = (item.get("state") or "").lower()
    if state == "open" and item.get("isDraft"):
        return "draft"
    return state


def pr_state_from_forgejo(item):
    if item.get("merged"):
        return "merged"
    if item.get("state") == "open" and item.get("draft"):
        return "draft"
    return (item.get("state") or "").lower()


def primary_pr_link(entry):
    return next((item for item in entry.get("links") or [] if item.get("kind") == "pr" and item.get("ref")), None)


def push_metadata(entry, workspace_id=None):
    ws_id = workspace_id
    if not ws_id:
        ws = match_workspace_for_entry(entry, index_workspaces(list_live_workspaces()))
        ws_id = ws.get("workspace_id") if ws else None
    if not ws_id:
        return
    badge = compute_badge(entry)
    state = (primary_pr_link(entry) or {}).get("pr_state")
    badge_token = f"pr_{state}" if state in PR_STATES else "links_ref"
    cmd = [herdr_bin(), "workspace", "report-metadata", ws_id, "--source", "herdr-contents"]
    for token in ("links_ref", *(f"pr_{s}" for s in PR_STATES)):
        if badge and token == badge_token:
            cmd.extend(["--token", f"{token}={badge}"])
        else:
            cmd.extend(["--clear-token", token])
    run_cmd(cmd, timeout=2)


def match_workspace_for_entry(entry, index):
    checkout = entry.get("checkout_path")
    ws = index["checkout"].get(os.path.realpath(checkout)) if checkout else None
    if ws:
        return ws
    repo_key = entry.get("repo_key")
    branch = entry.get("branch")
    if repo_key and branch:
        return index["repo_branch"].get((os.path.realpath(repo_key), branch))
    if not repo_key and entry.get("workspace_label"):
        return index["label"].get(entry["workspace_label"])
    return None


def validate_kind(kind):
    if kind not in ALLOWED_KINDS:
        raise ValueError(f"invalid kind '{kind}'; expected one of {', '.join(ALLOWED_KINDS)}")
    return kind


def upsert_link(entry, parsed, kind=None, title=None, added_by=None):
    final_kind = validate_kind(kind or parsed["kind"])
    links = entry.setdefault("links", [])
    existing = next((x for x in links if x.get("norm_url") == parsed["norm_url"]), None)
    now = now_iso()
    if existing:
        if len(parsed["url"]) <= len(existing.get("url", "")) or "#" not in parsed["url"]:
            existing["url"] = parsed["url"]
        if kind:
            existing["kind"] = final_kind
        if parsed["ref"]:
            existing["ref"] = parsed["ref"]
        if title:
            existing["title"] = title
        return existing, False
    item = {
        "url": parsed["url"],
        "norm_url": parsed["norm_url"],
        "ref": parsed["ref"],
        "kind": final_kind,
        "title": title or "",
        "added_by": added_by or "agent",
        "added_at": now,
    }
    links.append(item)
    return item, True


def link_matcher(target, base_dir=None):
    target = target.strip()
    norm_target = None
    if "://" in target:
        try:
            norm_target = normalize_url(target, base_dir=base_dir)["norm_url"]
        except ValueError:
            norm_target = None
    return lambda item: item.get("url") == target or (norm_target is not None and item.get("norm_url") == norm_target)


def remove_link_from_entry(entry, target, base_dir=None):
    matches = link_matcher(target, base_dir)
    links = entry.get("links") or []
    entry["links"] = [item for item in links if not matches(item)]
    return len(links) - len(entry["links"])


def edit_link(entry, old_url, parsed=None, kind=None, title=None, base_dir=None):
    if kind is not None:
        validate_kind(kind)
    links = entry.get("links") or []
    matches = link_matcher(old_url, base_dir)
    item = next((x for x in links if matches(x)), None)
    if item is None:
        raise ValueError(f"link not found: {old_url}")
    target = item
    if parsed:
        target = next((x for x in links if x is not item and x.get("norm_url") == parsed["norm_url"]), item)
        target.update(url=parsed["url"], norm_url=parsed["norm_url"], ref=parsed["ref"])
    if kind is not None:
        target["kind"] = kind
    if title is not None:
        target["title"] = title
    if target is not item:
        links.remove(item)
    return target


def discover_pr_for_branch(checkout_path, branch):
    if not checkout_path or not branch or branch in ("main", "master"):
        return None
    proc = run_cmd(["git", "-C", checkout_path, "remote", "get-url", "origin"], timeout=2)
    if not proc or proc.returncode != 0:
        return None
    remote_url = proc.stdout.strip()

    gh_match = re.search(r"github\.com[:/]([^/]+)/([^/.]+?)(?:\.git)?$", remote_url)
    if gh_match and shutil.which("gh"):
        repo = f"{gh_match.group(1)}/{gh_match.group(2)}"
        res = run_cmd(
            [
                "gh",
                "pr",
                "list",
                "--repo",
                repo,
                "--head",
                branch,
                "--state",
                "all",
                "--json",
                "number,title,url,state,isDraft",
                "--limit",
                "3",
            ],
            cwd=checkout_path,
            timeout=4,
        )
        if res and res.returncode == 0 and res.stdout.strip():
            try:
                items = json.loads(res.stdout)
                if items:
                    pr = items[0]
                    return {
                        "url": pr["url"],
                        "title": pr.get("title") or "",
                        "state": pr_state_from_gh(pr),
                    }
            except json.JSONDecodeError:
                return None
        return None

    fj_match = re.match(r"^(https://[^/]+)/([^/]+)/([^/]+?)(?:\.git)?$", remote_url)
    if fj_match:
        host, owner, repo = fj_match.groups()
        curl = curl_bin()
        for state in ("open", "closed"):
            api_url = f"{host}/api/v1/repos/{owner}/{repo}/pulls?state={state}&limit=50"
            res = run_cmd([curl, "-fsS", "--max-time", "3", api_url], timeout=4)
            if not res or res.returncode != 0 or not res.stdout.strip():
                continue
            try:
                items = json.loads(res.stdout)
            except json.JSONDecodeError:
                continue
            for item in items:
                head = item.get("head") or {}
                if head.get("ref") == branch:
                    return {
                        "url": item.get("html_url") or f"{host}/{owner}/{repo}/pulls/{item.get('number')}",
                        "title": item.get("title") or "",
                        "state": pr_state_from_forgejo(item),
                    }
    return None


def lookup_pr_state(url):
    gh_match = re.match(r"^https://github\.com/[^/]+/[^/]+/pull/\d+", url)
    if gh_match and shutil.which("gh"):
        res = run_cmd(["gh", "pr", "view", gh_match.group(0), "--json", "state,isDraft"], timeout=4)
        if res and res.returncode == 0:
            try:
                return pr_state_from_gh(json.loads(res.stdout)) or None
            except json.JSONDecodeError:
                return None
        return None
    fj_match = re.match(r"^(https://[^/]+)/([^/]+)/([^/]+)/pulls/(\d+)", url)
    if fj_match:
        host, owner, repo, number = fj_match.groups()
        res = run_cmd([curl_bin(), "-fsS", "--max-time", "3", f"{host}/api/v1/repos/{owner}/{repo}/pulls/{number}"], timeout=4)
        if res and res.returncode == 0:
            try:
                return pr_state_from_forgejo(json.loads(res.stdout)) or None
            except json.JSONDecodeError:
                return None
    return None


def sync_entry(ctx, force=False):
    key = ctx["entry_key"]
    now_ts = int(time.time())
    with locked_entry(key):
        entry = load_entry(key, ctx)
        pr_links = [item for item in (entry.get("links") or []) if item.get("kind") == "pr"]
        refreshable = [
            item for item in pr_links if item.get("pr_state") not in TERMINAL_PR_STATES
        ]
        if pr_links and not refreshable:
            return entry, False
        last_sync = entry.get("last_pr_sync_at") or 0
        if not force and (now_ts - int(last_sync)) < PR_SYNC_TTL_SECONDS:
            return entry, False
        entry["last_pr_sync_at"] = now_ts
        changed = False
        if refreshable:
            for item in refreshable:
                state = lookup_pr_state(item["url"])
                if state in PR_STATES and state != item.get("pr_state"):
                    item["pr_state"] = state
                    changed = True
        else:
            pr = discover_pr_for_branch(entry.get("checkout_path"), entry.get("branch"))
            if pr:
                parsed = normalize_url(pr["url"], base_dir=entry.get("checkout_path"))
                link, _ = upsert_link(entry, parsed, kind="pr", title=pr.get("title"), added_by="auto-sync")
                link["pr_state"] = pr["state"]
                changed = True
        save_entry(entry)
    if changed:
        push_metadata(entry, ctx.get("workspace_id"))
    return entry, changed


def sync_all_workspaces(force=False):
    workspaces = list_live_workspaces()
    updated = 0
    checked = 0
    for ws in workspaces:
        has_wt = bool((ws.get("worktree") or {}).get("checkout_path"))
        ctx = context_from_workspace(ws)
        if not has_wt and not entry_path(ctx["entry_key"]).exists():
            continue
        checked += 1
        _, changed = sync_entry(ctx, force=force)
        if changed:
            updated += 1
    return checked, updated


def enrich_entry(entry, index):
    ws = match_workspace_for_entry(entry, index)
    checkout = entry.get("checkout_path")
    if ws:
        live_status = "open"
        agent_status = ws.get("agent_status") or "idle"
        workspace_id = ws.get("workspace_id")
        workspace_label = ws.get("label") or entry.get("workspace_label")
    elif checkout and os.path.isdir(checkout):
        live_status = "closed_worktree"
        agent_status = "closed"
        workspace_id = None
        workspace_label = entry.get("workspace_label") or entry.get("branch")
    elif not entry.get("repo_key"):
        live_status = "closed_workspace"
        agent_status = "closed"
        workspace_id = None
        workspace_label = entry.get("workspace_label") or entry.get("entry_key")
    else:
        live_status = "removed"
        agent_status = "removed"
        workspace_id = None
        workspace_label = entry.get("workspace_label") or entry.get("branch")
    enriched = dict(entry)
    enriched["live_status"] = live_status
    enriched["agent_status"] = agent_status
    enriched["workspace_id"] = workspace_id
    enriched["workspace_label"] = workspace_label
    return enriched


def load_all_entries(include_archived=False, workspaces=None):
    if not entries_dir().exists():
        return []
    index = index_workspaces(list_live_workspaces() if workspaces is None else workspaces)
    items = []
    for path in sorted(entries_dir().glob("*.json")):
        try:
            raw = json.loads(path.read_text(encoding="utf-8"))
        except (OSError, json.JSONDecodeError):
            continue
        if not (raw.get("links") or raw.get("summary") or note_text_for(raw).strip()):
            continue
        enriched = enrich_entry(raw, index)
        if not include_archived and enriched["live_status"] == "removed":
            continue
        items.append(enriched)
    order = {"open": 0, "closed_worktree": 1, "closed_workspace": 2, "removed": 3}
    items.sort(key=lambda e: e.get("updated_at") or "", reverse=True)
    items.sort(key=lambda e: order.get(e["live_status"], 9))
    return items


def note_text_for(entry):
    nf = entry.get("note_file")
    if not nf:
        p = note_path(entry["entry_key"])
        if not p.exists():
            return ""
        nf = str(p)
    p = Path(nf)
    if not p.exists():
        return ""
    try:
        return p.read_text(encoding="utf-8")
    except OSError:
        return ""


def entry_matches_query(entry, query):
    q = query.strip()
    if not q:
        return True
    q_lower = q.lower()
    norm_q = None
    if "://" in q:
        try:
            norm_q = normalize_url(q)["norm_url"].lower()
        except ValueError:
            norm_q = None

    haystacks = [
        entry.get("workspace_label") or "",
        entry.get("branch") or "",
        entry.get("repo_name") or "",
        entry.get("summary") or "",
        note_text_for(entry),
    ]
    for link in entry.get("links") or []:
        url = link.get("url") or ""
        haystacks.extend(
            [
                url,
                link.get("norm_url") or "",
                link.get("ref") or "",
                link.get("title") or "",
                link.get("kind") or "",
                linked_md_body(url),
            ]
        )
        if norm_q and (link.get("norm_url") or "").lower() == norm_q:
            return True
    return any(q_lower in h.lower() for h in haystacks)


def cmd_set_summary(args):
    ctx = resolve_target(args.workspace, args.cwd)
    summary = " ".join(args.text).strip()
    if not summary:
        raise ValueError("summary text must not be empty")
    with locked_entry(ctx["entry_key"]):
        entry = load_entry(ctx["entry_key"], ctx)
        entry["summary"] = summary
        save_entry(entry)
    push_metadata(entry, ctx.get("workspace_id"))
    print(json.dumps(entry, ensure_ascii=False) if args.json else f"{ctx['entry_key']}: summary updated")


def cmd_add(args):
    ctx = resolve_target(args.workspace, args.cwd)
    parsed = normalize_url(args.url, base_dir=ctx.get("checkout_path"))
    with locked_entry(ctx["entry_key"]):
        entry = load_entry(ctx["entry_key"], ctx)
        item, created = upsert_link(
            entry,
            parsed,
            kind=args.kind,
            title=args.title,
            added_by=args.added_by or "agent",
        )
        if item["kind"] == "pr":
            state = lookup_pr_state(item["url"])
            if state in PR_STATES:
                item["pr_state"] = state
                entry["last_pr_sync_at"] = int(time.time())
        save_entry(entry)
    push_metadata(entry, ctx.get("workspace_id"))
    if args.json:
        print(json.dumps({"created": created, "link": item, "entry_key": ctx["entry_key"]}, ensure_ascii=False))
    else:
        verb = "added" if created else "updated"
        label = item.get("ref") or item.get("kind")
        print(f"{ctx['entry_key']}: {verb} [{label}] {item['url']}")


def cmd_remove(args):
    ctx = resolve_target(args.workspace, args.cwd)
    with locked_entry(ctx["entry_key"]):
        entry = load_entry(ctx["entry_key"], ctx)
        removed = remove_link_from_entry(entry, args.url, base_dir=ctx.get("checkout_path"))
        if removed:
            save_entry(entry)
    push_metadata(entry, ctx.get("workspace_id"))
    if args.json:
        print(json.dumps({"removed": removed, "entry_key": ctx["entry_key"]}))
    else:
        print(f"{ctx['entry_key']}: removed {removed} link(s)")


def cmd_edit(args):
    ctx = resolve_target(args.workspace, args.cwd)
    base_dir = ctx.get("checkout_path")
    parsed = normalize_url(args.url, base_dir=base_dir) if args.url else None
    with locked_entry(ctx["entry_key"]):
        entry = load_entry(ctx["entry_key"], ctx)
        item = edit_link(entry, args.old_url, parsed, kind=args.kind, title=args.title, base_dir=base_dir)
        save_entry(entry)
    push_metadata(entry, ctx.get("workspace_id"))
    if args.json:
        print(json.dumps({"link": item, "entry_key": ctx["entry_key"]}, ensure_ascii=False))
    else:
        print(f"{ctx['entry_key']}: edited [{item.get('ref') or item.get('kind')}] {item['url']}")


def cmd_note(args):
    ctx = resolve_target(args.workspace, args.cwd)
    np = note_path(ctx["entry_key"])
    notes_dir().mkdir(parents=True, exist_ok=True)
    if args.edit:
        if not np.exists():
            np.write_text(f"# {ctx.get('workspace_label') or ctx['entry_key']}\n\n", encoding="utf-8")
        editor = os.environ.get("EDITOR") or "vi"
        subprocess.run([editor, str(np)], check=False)
    else:
        text = " ".join(args.text).strip()
        if not text:
            raise ValueError("note text required unless --edit is set")
        if args.append and np.exists():
            existing = np.read_text(encoding="utf-8").rstrip()
            np.write_text((existing + "\n\n" if existing else "") + text + "\n", encoding="utf-8")
        else:
            np.write_text(text + "\n", encoding="utf-8")
    with locked_entry(ctx["entry_key"]):
        entry = load_entry(ctx["entry_key"], ctx)
        entry["note_file"] = str(np)
        save_entry(entry)
    push_metadata(entry, ctx.get("workspace_id"))
    print(str(np))


def notify_sync(message):
    run_cmd([herdr_bin(), "notification", "show", "Synced workspace contents", "--body", message], timeout=2)


def cmd_sync(args):
    sync_all = args.all
    state = {}
    if not sync_all and args.state_file:
        state = json.loads(Path(args.state_file).read_text(encoding="utf-8"))
        sync_all = state.get("mode") == "all"
    if sync_all:
        checked, updated = sync_all_workspaces(force=args.force)
        message = f"synced {checked} workspace(s), updated {updated}"
        if args.notify:
            notify_sync(message)
        if args.json:
            print(json.dumps({"checked": checked, "updated": updated}))
        else:
            print(message)
        return
    if args.state_file:
        ws_id = state.get("current_ws")
        ctx = resolve_target(workspace_arg=ws_id) if ws_id else resolve_target()
    else:
        ctx = resolve_target(args.workspace, args.cwd)
    entry, changed = sync_entry(ctx, force=args.force)
    message = f"{ctx['entry_key']}: sync {'updated' if changed else 'unchanged'}"
    if args.notify:
        notify_sync(message)
    if args.json:
        print(json.dumps({"changed": changed, "entry": entry}, ensure_ascii=False))
    else:
        print(message)


def format_entry_human(entry):
    lines = []
    label = entry.get("workspace_label") or entry.get("entry_key")
    status = entry.get("agent_status") or entry.get("live_status") or "unknown"
    header = f"[{label}] ({status})"
    if entry.get("branch"):
        header += f"  branch: {entry['branch']}"
    lines.append(header)
    if entry.get("summary"):
        lines.append(f"  summary: {entry['summary']}")
    for link in entry.get("links") or []:
        tag = link.get("ref") or link.get("kind") or "ref"
        title = f" — {link['title']}" if link.get("title") else ""
        lines.append(f"  [{tag}] {link['url']}{title}")
    note = note_text_for(entry).strip()
    if note:
        lines.append("  note:")
        for nl in note.splitlines()[:10]:
            lines.append(f"    {nl}")
    return "\n".join(lines)


def cmd_show(args):
    ctx = resolve_target(args.workspace, args.cwd)
    entry = enrich_entry(load_entry(ctx["entry_key"], ctx), index_workspaces(list_live_workspaces()))
    if args.json:
        print(json.dumps(entry, ensure_ascii=False, indent=2))
    else:
        print(format_entry_human(entry))


def cmd_find(args):
    query = " ".join(args.query).strip()
    entries = load_all_entries(include_archived=args.archived)
    matches = [e for e in entries if entry_matches_query(e, query)]
    if args.json:
        print(json.dumps(matches, ensure_ascii=False, indent=2))
        return
    if not matches:
        print("No matching workspaces found.")
        return
    for idx, entry in enumerate(matches):
        if idx > 0:
            print()
        print(format_entry_human(entry))


def status_color(agent_status):
    if agent_status == "blocked":
        return ANSI_RED
    if agent_status == "working":
        return ANSI_YELLOW
    if agent_status in ("idle", "done"):
        return ANSI_GREEN
    return ANSI_DIM


def state_icon(agent_status):
    return f"{status_color(agent_status)}{SIDEBAR_STATE_ICONS.get(agent_status, '·')}{ANSI_RESET}"


def kind_color(kind):
    if kind == "pr":
        return ANSI_MAGENTA
    if kind == "issue":
        return ANSI_CYAN
    if kind == "report":
        return ANSI_BLUE
    if kind == "preview":
        return ANSI_GREEN
    return ANSI_YELLOW


def flatten_text(text, max_len=4000):
    collapsed = " ".join(text.split())
    return collapsed[:max_len]


def format_note_display(note_body):
    lines = [ln.strip() for ln in note_body.splitlines() if ln.strip()]
    if not lines:
        return ""
    first_line = lines[0].lstrip("# ").strip() or lines[0]
    rest = flatten_text(" ".join(lines[1:]))
    if rest:
        return f"{ANSI_YELLOW}[note]{ANSI_RESET} {first_line}  {ANSI_DIM}{rest}{ANSI_RESET}"
    return f"{ANSI_YELLOW}[note]{ANSI_RESET} {first_line}"


def linked_md_body(url, max_bytes=4096):
    if not url.startswith("file://"):
        return ""
    path = url[len("file://"):]
    if not path.lower().endswith(".md") or not os.path.isfile(path):
        return ""
    try:
        with open(path, "r", encoding="utf-8", errors="ignore") as fh:
            return flatten_text(fh.read(max_bytes))
    except OSError:
        return ""


def render_picker_lines(state):
    mode = state.get("mode", "current")
    archived = bool(state.get("archived", False))
    current_key = state.get("current_key")
    workspaces = list_live_workspaces()

    if mode == "current":
        raw = load_entry(current_key)
        if not raw and state.get("current_ctx"):
            raw = default_entry(state["current_ctx"])
        entries = [enrich_entry(raw, index_workspaces(workspaces))] if raw else []
    else:
        entries = load_all_entries(include_archived=archived, workspaces=workspaces)

    lines = []
    for entry in entries:
        key = entry["entry_key"]
        ws_id = entry.get("workspace_id") or ""
        checkout = entry.get("checkout_path") or ""
        live_status = entry.get("live_status") or "unknown"
        agent_status = entry.get("agent_status") or live_status
        ws_label = entry.get("workspace_label") or entry.get("branch") or key
        links = entry.get("links") or []
        note_body = note_text_for(entry).strip()

        if mode == "current":
            for link in links:
                tag = link.get("ref") or link.get("kind") or "ref"
                col = kind_color(link.get("kind"))
                title = link.get("title") or ""
                url = link.get("url") or ""
                md_snippet = linked_md_body(url)
                extra = f"  {ANSI_DIM}{md_snippet}{ANSI_RESET}" if md_snippet else ""
                if title:
                    display = f"{col}[{tag}]{ANSI_RESET} {title}  {ANSI_DIM}{url}{ANSI_RESET}{extra}"
                else:
                    display = f"{col}[{tag}]{ANSI_RESET} {url}{extra}"
                lines.append("\t".join([key, "link", url, ws_id, checkout, live_status, display]))
            if note_body:
                display = format_note_display(note_body)
                lines.append("\t".join([key, "note", "", ws_id, checkout, live_status, display]))
            elif not links:
                summary = entry.get("summary") or "(no links yet — ctrl-a: add link, ctrl-e: add note, ctrl-r: sync PR)"
                display = f"{ANSI_DIM}{summary}{ANSI_RESET}"
                lines.append("\t".join([key, "note", "", ws_id, checkout, live_status, display]))
        else:
            ws_badge = f"{state_icon(agent_status)} {ANSI_BOLD}{ws_label}{ANSI_RESET}"
            for link in links:
                tag = link.get("ref") or link.get("kind") or "ref"
                kc = kind_color(link.get("kind"))
                title = link.get("title") or entry.get("summary") or ""
                url = link.get("url") or ""
                md_snippet = linked_md_body(url)
                extra = f"  {ANSI_DIM}{md_snippet}{ANSI_RESET}" if md_snippet else ""
                detail = f"{title} {ANSI_DIM}{url}{ANSI_RESET}{extra}" if title else f"{url}{extra}"
                display = f"{ws_badge}  {kc}[{tag}]{ANSI_RESET} {detail}"
                lines.append("\t".join([key, "link", url, ws_id, checkout, live_status, display]))
            if note_body:
                note_display = format_note_display(note_body)
                display = f"{ws_badge}  {note_display}"
                lines.append("\t".join([key, "note", "", ws_id, checkout, live_status, display]))
            elif not links:
                summary = entry.get("summary") or "(note)"
                display = f"{ws_badge}  {ANSI_DIM}{summary}{ANSI_RESET}"
                lines.append("\t".join([key, "workspace", "", ws_id, checkout, live_status, display]))

    if not lines and mode == "all":
        lines.append("\t".join(["", "empty", "", "", "", "", f"{ANSI_DIM}(no recorded workspace contents){ANSI_RESET}"]))
    return lines


LINK_KEYS_HELP = "ctrl-a/l/d: add/edit/delete link | ctrl-e: note"


def render_picker_header(state):
    mode = state.get("mode", "current")
    archived = bool(state.get("archived", False))
    current_key = state.get("current_key")
    if mode == "current":
        entry = load_entry(current_key) or state.get("current_ctx") or {}
        label = entry.get("workspace_label") or current_key
        summary = entry.get("summary") or "(no summary)"
        return (
            f"CURRENT: {label} | {summary}\n"
            "Enter: open | Tab: all | ctrl-y: copy | ctrl-r: sync PR\n"
            f"{LINK_KEYS_HELP}"
        )
    arch_flag = "ON" if archived else "OFF"
    return (
        f"ALL WORKSPACES | ctrl-h: archived {arch_flag}\n"
        "Enter: focus | Tab: current | ctrl-o: open | ctrl-y: copy\n"
        f"{LINK_KEYS_HELP}"
    )


def cmd_picker_lines(args):
    state = json.loads(Path(args.state_file).read_text(encoding="utf-8"))
    for line in render_picker_lines(state):
        print(line)


def cmd_picker_header(args):
    state = json.loads(Path(args.state_file).read_text(encoding="utf-8"))
    print(render_picker_header(state))


def cmd_picker_toggle(args):
    sf = Path(args.state_file)
    state = json.loads(sf.read_text(encoding="utf-8"))
    if args.field == "mode":
        state["mode"] = "all" if state.get("mode", "current") == "current" else "current"
    elif args.field == "archived":
        state["archived"] = not bool(state.get("archived", False))
    sf.write_text(json.dumps(state), encoding="utf-8")
    if args.lines_file:
        Path(args.lines_file).write_text("".join(f"{line}\n" for line in render_picker_lines(state)), encoding="utf-8")
    if args.header_file:
        Path(args.header_file).write_text(render_picker_header(state) + "\n", encoding="utf-8")


def cmd_preview(args):
    entry_key = args.entry_key
    selected_url = args.selected_url or ""
    if not entry_key:
        print("No workspace entry selected.")
        return
    entry = load_entry(entry_key)
    if not entry:
        print(f"No recorded links or notes for {entry_key} yet.")
        print("Press ctrl-a to add a link, ctrl-e to add a note, or ctrl-r to sync PR from git origin.")
        return
    enriched = enrich_entry(entry, index_workspaces(list_live_workspaces()))

    label = enriched.get("workspace_label") or entry_key
    status = enriched.get("agent_status") or enriched.get("live_status")
    print(f"{state_icon(status)} {ANSI_BOLD}{label}{ANSI_RESET}  {status_color(status)}[{status}]{ANSI_RESET}")
    if enriched.get("repo_name") or enriched.get("branch"):
        print(f"{ANSI_DIM}{enriched.get('repo_name') or ''} :: {enriched.get('branch') or ''}{ANSI_RESET}")
    if enriched.get("summary"):
        print(f"\n{ANSI_BOLD}Summary:{ANSI_RESET} {enriched['summary']}")

    links = enriched.get("links") or []
    print(f"\n{ANSI_BOLD}Links ({len(links)}):{ANSI_RESET}")
    if not links:
        print(f"  {ANSI_DIM}(none){ANSI_RESET}")
    for link in links:
        marker = "▶ " if selected_url and link.get("url") == selected_url else "  "
        tag = link.get("ref") or link.get("kind") or "ref"
        kc = kind_color(link.get("kind"))
        title = f" — {link['title']}" if link.get("title") else ""
        print(f"{marker}{kc}[{tag}]{ANSI_RESET}{title}")
        print(f"    {link['url']}")

    note = note_text_for(enriched).strip()
    if note:
        print(f"\n{ANSI_BOLD}Note:{ANSI_RESET}")
        for line in note.splitlines()[:25]:
            print(f"  {line}")

    ws_id = enriched.get("workspace_id")
    checkout = enriched.get("checkout_path")
    if ws_id:
        agents = list_live_agents()
        agent = next(
            (
                a
                for a in agents
                if a.get("workspace_id") == ws_id
                or (checkout and a.get("cwd") and os.path.realpath(a["cwd"]) == os.path.realpath(checkout))
            ),
            None,
        )
        if agent:
            pane_id = agent.get("pane_id")
            out = run_cmd(
                [herdr_bin(), "agent", "read", pane_id, "--source", "recent-unwrapped", "--lines", "15"],
                timeout=3,
            )
            if out and out.returncode == 0 and out.stdout.strip():
                print(f"\n{ANSI_BOLD}Agent tail ({pane_id}):{ANSI_RESET}")
                for line in out.stdout.strip().splitlines()[-12:]:
                    print(f"  {ANSI_DIM}{line}{ANSI_RESET}")
    elif checkout and os.path.isdir(checkout):
        log = run_cmd(["git", "-C", checkout, "log", "-n", "3", "--oneline"], timeout=2)
        if log and log.returncode == 0 and log.stdout.strip():
            print(f"\n{ANSI_BOLD}Recent commits:{ANSI_RESET}")
            for line in log.stdout.strip().splitlines():
                print(f"  {ANSI_DIM}{line}{ANSI_RESET}")


def osc52_copy(text):
    b64 = base64.b64encode(text.encode("utf-8")).decode("ascii")
    seq = f"\033]52;c;{b64}\a"
    try:
        with open("/dev/tty", "w", encoding="utf-8") as tty:
            tty.write(seq)
            tty.flush()
    except OSError:
        sys.stdout.write(seq)
        sys.stdout.flush()


def copy_url(url):
    if not url:
        return
    osc52_copy(url)
    if not os.environ.get("SSH_CONNECTION") and shutil.which("pbcopy"):
        subprocess.run(["pbcopy"], input=url, text=True, check=False)
    run_cmd([herdr_bin(), "notification", "show", "Copied link", "--body", url], timeout=2)


def open_url(url):
    if not url:
        return
    if not os.environ.get("SSH_CONNECTION") and sys.platform == "darwin":
        if url.startswith("file://"):
            path = url[len("file://"):]
            subprocess.run(["open", path], check=False)
        else:
            subprocess.run(["open", url], check=False)
        return
    copy_url(url)


def load_picker_state(state_file):
    if state_file and Path(state_file).exists():
        return json.loads(Path(state_file).read_text(encoding="utf-8"))
    return {}


def picker_ctx(entry_key, state):
    ctx = state.get("current_ctx") or {}
    return ctx if ctx.get("entry_key") == entry_key else None


def prompt_line(label, default=""):
    if default and sys.stdin.isatty():
        try:
            import readline
        except ImportError:
            readline = None
        if readline:
            readline.set_startup_hook(lambda: readline.insert_text(default))
            try:
                return input(f"{label}: ").strip()
            finally:
                readline.set_startup_hook(None)
    suffix = f" [{default}]" if default else ""
    return input(f"{label}{suffix}: ").strip() or default


def prompt_url(default, base_dir):
    while True:
        raw = prompt_line("URL (empty to cancel)", default)
        if not raw:
            return None
        try:
            return normalize_url(raw, base_dir=base_dir)
        except ValueError as exc:
            print(f"  {exc}")
            default = raw


def prompt_kind(default):
    while True:
        kind = prompt_line(f"Kind ({'/'.join(ALLOWED_KINDS)})", default) or default
        if kind in ALLOWED_KINDS:
            return kind
        print(f"  invalid kind '{kind}'")


def pause(message):
    print(message)
    input("Press Enter to continue...")


def picker_add_link(entry_key, ws_id, state, query):
    if not entry_key:
        entry_key = state.get("current_key") or ""
        ws_id = state.get("current_ws") or ""
    ctx = picker_ctx(entry_key, state)
    entry = load_entry(entry_key, ctx) if entry_key else None
    if not entry:
        pause("No workspace entry to add a link to.")
        return
    print(f"Add link to {entry.get('workspace_label') or entry_key}")
    parsed = prompt_url(query.strip() if "://" in query else "", entry.get("checkout_path"))
    if not parsed:
        print("Cancelled.")
        return
    title = prompt_line("Title (optional)")
    kind = prompt_kind(parsed["kind"])
    with locked_entry(entry_key):
        entry = load_entry(entry_key, ctx)
        upsert_link(entry, parsed, kind=kind, title=title, added_by="user")
        save_entry(entry)
    push_metadata(entry, ws_id or None)


def selected_link(entry_key, action_type, url):
    entry = load_entry(entry_key) if entry_key and action_type == "link" and url else None
    item = next((x for x in (entry or {}).get("links") or [] if x.get("url") == url), None)
    if not item:
        pause("Select a link row first.")
    return entry, item


def picker_edit_link(entry_key, action_type, url, ws_id):
    entry, item = selected_link(entry_key, action_type, url)
    if not item:
        return
    print(f"Edit link in {entry.get('workspace_label') or entry_key}")
    parsed = prompt_url(item["url"], entry.get("checkout_path"))
    if not parsed:
        print("Cancelled.")
        return
    title = prompt_line("Title", item.get("title") or "")
    kind = prompt_kind(item.get("kind") or parsed["kind"])
    with locked_entry(entry_key):
        entry = load_entry(entry_key)
        edit_link(entry, url, parsed, kind=kind, title=title)
        save_entry(entry)
    push_metadata(entry, ws_id or None)


def picker_delete_link(entry_key, action_type, url, ws_id):
    entry, item = selected_link(entry_key, action_type, url)
    if not item:
        return
    tag = item.get("ref") or item.get("kind") or "ref"
    title = f" {item['title']}" if item.get("title") else ""
    print(f"Delete link from {entry.get('workspace_label') or entry_key}:\n  [{tag}]{title}\n  {url}")
    if prompt_line("Delete this link? [y/N]").lower() not in ("y", "yes"):
        print("Cancelled.")
        return
    with locked_entry(entry_key):
        entry = load_entry(entry_key)
        if remove_link_from_entry(entry, url):
            save_entry(entry)
    push_metadata(entry, ws_id or None)


def run_interactive(fn, *args):
    try:
        fn(*args)
    except (KeyboardInterrupt, EOFError):
        print("\nCancelled.")
    except ValueError as exc:
        try:
            pause(f"herdr-contents: {exc}")
        except (KeyboardInterrupt, EOFError):
            pass


def perform_picker_action(action, fields, state_file=None, query=""):
    entry_key, action_type, url, ws_id, checkout, live_status = (fields + ["", "", "", "", "", ""])[:6]
    if action == "add-link":
        run_interactive(picker_add_link, entry_key, ws_id, load_picker_state(state_file), query)
        return
    if action == "edit-link":
        run_interactive(picker_edit_link, entry_key, action_type, url, ws_id)
        return
    if action == "delete-link":
        run_interactive(picker_delete_link, entry_key, action_type, url, ws_id)
        return

    if action == "edit-note":
        if not entry_key:
            return
        np = note_path(entry_key)
        notes_dir().mkdir(parents=True, exist_ok=True)
        if not np.exists():
            entry = load_entry(entry_key) or {}
            title = entry.get("workspace_label") or entry_key
            np.write_text(f"# {title}\n\n", encoding="utf-8")
        editor = os.environ.get("EDITOR") or "vi"
        subprocess.run([editor, str(np)], check=False)
        with locked_entry(entry_key):
            entry = load_entry(entry_key, picker_ctx(entry_key, load_picker_state(state_file)))
            if entry:
                entry["note_file"] = str(np)
                save_entry(entry)
                push_metadata(entry, ws_id or None)
        return

    if action == "copy-url":
        copy_url(url)
        return

    if action == "open-url":
        open_url(url)
        return

    if action == "default":
        mode = load_picker_state(state_file).get("mode", "current")
        if mode == "current":
            if action_type == "link" and url:
                open_url(url)
            elif entry_key:
                perform_picker_action("edit-note", fields, state_file)
            return
        if live_status == "open" and ws_id:
            subprocess.run([herdr_bin(), "workspace", "focus", ws_id], check=False)
        elif live_status == "closed_worktree" and checkout and os.path.isdir(checkout):
            subprocess.run([herdr_bin(), "worktree", "open", "--path", checkout, "--focus"], check=False)
        elif url:
            open_url(url)


def cmd_picker_action(args):
    perform_picker_action(
        args.action,
        [args.entry_key, args.action_type, args.url, args.ws_id, args.checkout, args.live_status],
        state_file=args.state_file,
        query=args.query,
    )


def resolve_picker_context(workspace_arg, cwd_arg):
    if workspace_arg or cwd_arg or os.environ.get("HERDR_WORKSPACE_ID"):
        return resolve_target(workspace_arg, cwd_arg)
    focused = next((w for w in list_live_workspaces() if w.get("focused")), None)
    if focused:
        return context_from_workspace(focused)
    return resolve_target(None, None)


def cmd_picker(args):
    ctx = resolve_picker_context(args.workspace, args.cwd)
    try:
        if args.mode == "all":
            sync_all_workspaces(force=False)
        if args.mode != "all" or not ctx.get("workspace_id"):
            sync_entry(ctx, force=False)
    except Exception:
        pass
    self_bin = shutil.which("herdr-contents") or f"{sys.executable} -I {os.path.abspath(__file__)}"
    work_dir = Path(tempfile.mkdtemp(prefix="herdr-contents-picker-"))
    state_file = work_dir / "state.json"
    lines_file = work_dir / "lines.txt"
    header_file = work_dir / "header.txt"
    state = {
        "mode": args.mode,
        "archived": False,
        "current_key": ctx["entry_key"],
        "current_ws": ctx.get("workspace_id") or "",
        "current_ctx": ctx,
    }
    state_file.write_text(json.dumps(state), encoding="utf-8")
    toggle = f"{self_bin} picker-toggle --state-file {state_file} --lines-file {lines_file} --header-file {header_file}"
    reload_lines = f"reload({self_bin} picker-lines --state-file {state_file})"
    fields = "{1} {2} {3} {4} {5} {6}"

    def action_bind(key, action, extra=""):
        return f"--bind={key}:execute({self_bin} picker-action --state-file {state_file}{extra} {action} {fields})+{reload_lines}"

    try:
        lines = render_picker_lines(state)
        header = render_picker_header(state)
        fzf_cmd = [
            "fzf",
            "--ansi",
            "--no-hscroll",
            "--height=100%",
            "--layout=reverse",
            "--border=none",
            "--delimiter=\t",
            "--with-nth=7..",
            f"--header={header}",
            f"--preview={self_bin} preview {{1}} {{3}}",
            "--preview-window=right:55%:wrap",
            "--expect=ctrl-o,ctrl-y",
            f"--bind=tab:execute-silent({toggle} mode)+reload(cat {lines_file})+transform-header(cat {header_file})",
            f"--bind=ctrl-h:execute-silent({toggle} archived)+reload(cat {lines_file})+transform-header(cat {header_file})",
            f"--bind=ctrl-r:execute-silent({self_bin} sync --force --state-file {state_file})+{reload_lines}",
            action_bind("ctrl-e", "edit-note"),
            action_bind("ctrl-a", "add-link", " --query={q}"),
            action_bind("ctrl-l", "edit-link"),
            action_bind("ctrl-d", "delete-link"),
        ]
        proc = subprocess.run(
            fzf_cmd,
            input="\n".join(lines) + ("\n" if lines else ""),
            stdout=subprocess.PIPE,
            text=True,
            check=False,
        )
        if proc.returncode != 0 or not proc.stdout.strip():
            return
        out_lines = proc.stdout.splitlines()
        pressed_key = out_lines[0] if out_lines else ""
        selected_line = out_lines[1] if len(out_lines) > 1 else ""
        if not selected_line:
            return
        selected = selected_line.split("\t")
        if pressed_key == "ctrl-o":
            perform_picker_action("open-url", selected, state_file)
        elif pressed_key == "ctrl-y":
            perform_picker_action("copy-url", selected, state_file)
        else:
            perform_picker_action("default", selected, state_file)
    finally:
        shutil.rmtree(work_dir, ignore_errors=True)


def build_parser():
    parser = argparse.ArgumentParser(prog="herdr-contents")
    sub = parser.add_subparsers(dest="command", required=True)

    def add_target_flags(p):
        p.add_argument("--workspace", help="Target Herdr workspace ID or label")
        p.add_argument("--cwd", help="Target directory / git worktree path")

    p_sum = sub.add_parser("set-summary", help="Set a one-line summary for the workspace")
    add_target_flags(p_sum)
    p_sum.add_argument("--json", action="store_true")
    p_sum.add_argument("text", nargs="+")
    p_sum.set_defaults(func=cmd_set_summary)

    p_add = sub.add_parser("add", help="Add or update a link on the workspace")
    add_target_flags(p_add)
    p_add.add_argument("url")
    p_add.add_argument("--kind", choices=ALLOWED_KINDS)
    p_add.add_argument("--title", default="")
    p_add.add_argument("--added-by", default="agent")
    p_add.add_argument("--json", action="store_true")
    p_add.set_defaults(func=cmd_add)

    p_rm = sub.add_parser("remove", help="Remove a link from the workspace")
    add_target_flags(p_rm)
    p_rm.add_argument("url")
    p_rm.add_argument("--json", action="store_true")
    p_rm.set_defaults(func=cmd_remove)

    p_edit = sub.add_parser("edit", help="Edit a link's URL, title, or kind on the workspace")
    add_target_flags(p_edit)
    p_edit.add_argument("old_url")
    p_edit.add_argument("--url")
    p_edit.add_argument("--title")
    p_edit.add_argument("--kind", choices=ALLOWED_KINDS)
    p_edit.add_argument("--json", action="store_true")
    p_edit.set_defaults(func=cmd_edit)

    p_note = sub.add_parser("note", help="Write, append, or edit the workspace note")
    add_target_flags(p_note)
    p_note.add_argument("--append", action="store_true")
    p_note.add_argument("--edit", action="store_true")
    p_note.add_argument("text", nargs="*")
    p_note.set_defaults(func=cmd_note)

    p_sync = sub.add_parser("sync", help="Sync PR link from git origin branch")
    add_target_flags(p_sync)
    p_sync.add_argument("--all", action="store_true", help="Sync all open worktree workspaces")
    p_sync.add_argument("--force", action="store_true")
    p_sync.add_argument("--notify", action="store_true", help="Show a herdr notification with the sync result")
    p_sync.add_argument("--json", action="store_true")
    p_sync.add_argument("--state-file")
    p_sync.set_defaults(func=cmd_sync)

    p_show = sub.add_parser("show", help="Show the current workspace links and note")
    add_target_flags(p_show)
    p_show.add_argument("--json", action="store_true")
    p_show.set_defaults(func=cmd_show)

    p_find = sub.add_parser("find", help="Search across all workspaces by URL, PR/issue, or text")
    p_find.add_argument("query", nargs="*")
    p_find.add_argument("--archived", action="store_true")
    p_find.add_argument("--json", action="store_true")
    p_find.set_defaults(func=cmd_find)

    p_pick = sub.add_parser("picker", help="Open interactive fzf picker")
    add_target_flags(p_pick)
    p_pick.add_argument("--mode", choices=("current", "all"), default="current")
    p_pick.set_defaults(func=cmd_picker)

    p_pl = sub.add_parser("picker-lines", help=argparse.SUPPRESS)
    p_pl.add_argument("--state-file", required=True)
    p_pl.set_defaults(func=cmd_picker_lines)

    p_ph = sub.add_parser("picker-header", help=argparse.SUPPRESS)
    p_ph.add_argument("--state-file", required=True)
    p_ph.set_defaults(func=cmd_picker_header)

    p_pt = sub.add_parser("picker-toggle", help=argparse.SUPPRESS)
    p_pt.add_argument("--state-file", required=True)
    p_pt.add_argument("field", choices=("mode", "archived"))
    p_pt.add_argument("--lines-file")
    p_pt.add_argument("--header-file")
    p_pt.set_defaults(func=cmd_picker_toggle)

    p_prev = sub.add_parser("preview", help=argparse.SUPPRESS)
    p_prev.add_argument("entry_key", nargs="?", default="")
    p_prev.add_argument("selected_url", nargs="?", default="")
    p_prev.set_defaults(func=cmd_preview)

    p_pa = sub.add_parser("picker-action", help=argparse.SUPPRESS)
    p_pa.add_argument("action")
    p_pa.add_argument("entry_key", nargs="?", default="")
    p_pa.add_argument("action_type", nargs="?", default="")
    p_pa.add_argument("url", nargs="?", default="")
    p_pa.add_argument("ws_id", nargs="?", default="")
    p_pa.add_argument("checkout", nargs="?", default="")
    p_pa.add_argument("live_status", nargs="?", default="")
    p_pa.add_argument("--state-file")
    p_pa.add_argument("--query", default="")
    p_pa.set_defaults(func=cmd_picker_action)

    return parser


def main(argv=None):
    parser = build_parser()
    args = parser.parse_args(argv)
    try:
        args.func(args)
    except ValueError as exc:
        print(f"herdr-contents: {exc}", file=sys.stderr)
        sys.exit(2)


if __name__ == "__main__":
    main()
