use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::path::Path;

use herdr_pr_state::{ForgeConfig, find_pr_by_branch, herdr_bin, lookup_pr_state, run_cmd};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::config;
use daglite_core::model::{
    Actor, ExternalLinks, Issue, IssuePatch, IssueStatus, PullRequestStatus, Requester,
    RunnerStatus, Session, Snapshot,
};
use daglite_core::store::Store;

#[derive(Deserialize)]
pub(crate) struct Workspace {
    pub(crate) workspace_id: String,
    worktree: Option<Checkout>,
}

#[derive(Deserialize)]
struct Checkout {
    repo_key: String,
    repo_root: String,
    checkout_path: String,
}

#[derive(Deserialize)]
struct Worktree {
    path: String,
    branch: Option<String>,
}

#[derive(Deserialize)]
struct Agent {
    pane_id: String,
    workspace_id: String,
    agent: Option<String>,
    agent_status: RunnerStatus,
    model: Option<String>,
    agent_session: Option<HerdrSession>,
}

#[derive(Deserialize)]
struct HerdrSession {
    value: String,
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum HerdrEvent {
    PaneAgentStatusChanged {
        pane_id: String,
        workspace_id: String,
        agent_status: RunnerStatus,
    },
    PaneClosed {
        pane_id: String,
    },
    PaneExited {
        pane_id: String,
    },
    WorkspaceClosed {
        workspace_id: String,
    },
    WorkspaceFocused {
        workspace_id: String,
    },
    WorktreeCreated {
        workspace: Workspace,
        worktree: Worktree,
    },
    WorktreeOpened {
        workspace: Workspace,
        worktree: Worktree,
    },
    WorktreeRemoved {
        workspace: Workspace,
        worktree: Worktree,
    },
}

fn herdr_result<T: DeserializeOwned>(args: &[&str], timeout_secs: u64) -> Result<T, String> {
    let command = format!("herdr {}", args.join(" "));
    let output =
        run_cmd(&herdr_bin(), args, None, timeout_secs).ok_or(format!("{command}: did not run"))?;
    if !output.success() {
        return Err(format!("{command}: {}{}", output.stdout, output.stderr));
    }
    let mut reply: Value =
        serde_json::from_str(&output.stdout).map_err(|e| format!("{command}: {e}"))?;
    serde_json::from_value(reply["result"].take()).map_err(|e| format!("{command}: {e}"))
}

fn herdr<T: DeserializeOwned>(args: &[&str], field: &str) -> Result<T, String> {
    let mut result: Value = herdr_result(args, 5)?;
    serde_json::from_value(result[field].take())
        .map_err(|e| format!("herdr {}: {e}", args.join(" ")))
}

#[derive(Default)]
pub(crate) struct WorktreesByRoot(BTreeMap<String, Vec<Worktree>>);

impl WorktreesByRoot {
    fn of(&mut self, root: &str) -> Result<&[Worktree], String> {
        if !self.0.contains_key(root) {
            let listed = herdr(&["worktree", "list", "--cwd", root], "worktrees")?;
            self.0.insert(root.into(), listed);
        }
        Ok(&self.0[root])
    }
}

pub(crate) fn workspaces() -> Result<Vec<Workspace>, String> {
    herdr(&["workspace", "list"], "workspaces")
}

#[derive(Debug, Default)]
pub(crate) struct OpenFor {
    pub(crate) workspace: Option<String>,
    pub(crate) agent: Option<String>,
}

pub(crate) fn open_for(snapshot: &Snapshot, issue: &str) -> Result<OpenFor, String> {
    let mut listed = WorktreesByRoot::default();
    let mut owned = Vec::new();
    for workspace in workspaces()? {
        if owner(snapshot, &workspace, &mut listed)?.as_deref() == Some(issue) {
            owned.push(workspace.workspace_id);
        }
    }
    if owned.is_empty() {
        return Ok(OpenFor::default());
    }
    let agents: Vec<Agent> = herdr(&["agent", "list"], "agents")?;
    let agent = agents.into_iter().find(|a| owned.contains(&a.workspace_id));
    Ok(OpenFor {
        workspace: owned.into_iter().next(),
        agent: agent.map(|a| a.pane_id),
    })
}

#[derive(Deserialize)]
struct PaneInfo {
    pane_id: String,
}

#[derive(Deserialize)]
struct OpenedWorktree {
    already_open: bool,
    workspace: Workspace,
    root_pane: PaneInfo,
}

#[derive(Deserialize)]
struct StartedAgent {
    agent: Agent,
}

pub(crate) fn resume_claude(
    repository: Option<&str>,
    worktree: &str,
    session_id: &str,
) -> Result<String, String> {
    let repository = repository.ok_or(format!("worktree {worktree} has no recorded repository"))?;
    let opened: OpenedWorktree = herdr_result(
        &[
            "worktree",
            "open",
            "--cwd",
            repo_root(repository, None),
            "--path",
            worktree,
            "--no-focus",
        ],
        10,
    )?;
    let pane = match opened.already_open {
        false => opened.root_pane.pane_id,
        true => {
            let workspace = &opened.workspace.workspace_id;
            let args = [
                "tab",
                "create",
                "--workspace",
                workspace,
                "--cwd",
                worktree,
                "--no-focus",
            ];
            herdr::<PaneInfo>(&args, "root_pane")?.pane_id
        }
    };
    let name = Path::new(worktree)
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or(format!("worktree path {worktree} has no directory name"))?;
    let args = [
        "agent", "start", name, "--kind", "claude", "--pane", &pane, "--", "--resume", session_id,
    ];
    let started: StartedAgent = herdr_result(&args, 40)?;
    Ok(started.agent.pane_id)
}

pub(crate) fn owner(
    snapshot: &Snapshot,
    workspace: &Workspace,
    listed: &mut WorktreesByRoot,
) -> Result<Option<String>, String> {
    let id = Some(workspace.workspace_id.as_str());
    let Some(checkout) = &workspace.worktree else {
        return Ok(snapshot.issue_for(None, None, id).map(Into::into));
    };
    let branch = listed
        .of(&checkout.repo_root)?
        .iter()
        .find(|w| w.path == checkout.checkout_path)
        .and_then(|w| w.branch.clone());
    Ok(snapshot
        .issue_for(Some(&checkout.repo_key), branch.as_deref(), id)
        .map(Into::into))
}

fn mark_runners_gone(store: &mut Store, which: impl Fn(&str, &str) -> bool) -> Result<(), String> {
    let lost: Vec<(String, String)> = store
        .snapshot()?
        .issues
        .iter()
        .flat_map(|(id, issue)| issue.runners.keys().map(move |slot| (id, slot)))
        .filter(|(id, slot)| which(id, slot))
        .map(|(id, slot)| (id.clone(), slot.clone()))
        .collect();
    for (issue, slot) in lost {
        store.observe_runner(&issue, &slot, RunnerStatus::Unknown)?;
    }
    Ok(())
}

fn worktree_event(
    store: &mut Store,
    workspace: Workspace,
    worktree: Worktree,
    present: bool,
) -> Result<(), String> {
    let snap = store.snapshot()?;
    let repo = workspace.worktree.as_ref().map(|c| c.repo_key.as_str());
    let id = Some(workspace.workspace_id.as_str());
    let Some(issue) = snap.issue_for(repo, worktree.branch.as_deref(), id) else {
        return Ok(());
    };
    let issue = issue.to_string();
    let mut linked = Ok(());
    if !present {
        mark_runners_gone(store, |owner, _| owner == issue)?;
        linked = link_removed(
            store,
            &issue,
            &snap.issues[&issue],
            workspace.worktree.as_ref(),
        );
    }
    store.observe_worktree(&issue, present)?;
    linked
}

fn link_removed(
    store: &mut Store,
    id: &str,
    issue: &Issue,
    checkout: Option<&Checkout>,
) -> Result<(), String> {
    let links = &issue.links;
    let (None, Some(repo), Some(branch)) = (&links.pull_request, &links.repository, &links.branch)
    else {
        return Ok(());
    };
    let forges = config::load()?.forges;
    let root = repo_root(repo, checkout);
    if let Some(url) = link_pull_request(store, id, root, branch, &forges)? {
        observe_pull_request(store, id, &url, Some(Path::new(root)), &forges)?;
    }
    Ok(())
}

fn repo_root<'a>(repo: &'a str, checkout: Option<&'a Checkout>) -> &'a str {
    match checkout {
        Some(checkout) => checkout.repo_root.as_str(),
        None => repo.strip_suffix("/.git").unwrap_or(repo),
    }
}

fn link_pull_request(
    store: &mut Store,
    id: &str,
    root: &str,
    branch: &str,
    forges: &BTreeMap<String, ForgeConfig>,
) -> Result<Option<String>, String> {
    let found = find_pr_by_branch(Path::new(root), branch, forges)?;
    if let Some(url) = &found {
        let patch = IssuePatch {
            links: ExternalLinks {
                pull_request: Some(url.clone()),
                ..ExternalLinks::default()
            },
            ..IssuePatch::default()
        };
        store.edit_issue(Actor::Observer, id, patch)?;
    }
    Ok(found)
}

fn observe_pull_request(
    store: &mut Store,
    id: &str,
    url: &str,
    dir: Option<&Path>,
    forges: &BTreeMap<String, ForgeConfig>,
) -> Result<(), String> {
    let (found, _) =
        lookup_pr_state(url, dir, forges).ok_or(format!("cannot read the status of {url}"))?;
    let status = match found {
        herdr_pr_state::PrState::Draft | herdr_pr_state::PrState::Open => PullRequestStatus::Open,
        herdr_pr_state::PrState::Merged => PullRequestStatus::Merged,
        herdr_pr_state::PrState::Closed => PullRequestStatus::Closed,
    };
    store.observe_pull_request(id, status).map(drop)
}

fn remind_unverified(store: &mut Store, issue: &str, slot: &str) -> Result<(), String> {
    let snap = store.snapshot()?;
    let Some((dispatch_key, pending)) = snap.unverified_agent_checks(issue, slot) else {
        return Ok(());
    };
    let commands: Vec<String> = pending
        .iter()
        .map(|c| {
            format!(
                "{id} {desc:?}: daglite check pass {id} [--note '<evidence>'] | daglite check fail {id} [--note '<reason>']",
                id = c.id,
                desc = c.description
            )
        })
        .collect();
    if !store.record_plugin_dispatch("reminder", &dispatch_key)? {
        return Ok(());
    }
    let text = format!(
        "daglite: you stopped with acceptance checks that have no recorded outcome. Record each one now. {}. If a check cannot be judged: daglite check inconclusive <id> --note '<why>'. If you stopped to wait for the human, record the question with daglite question ask --issue {issue} '<question>' and stop.",
        commands.join("; ")
    );
    prompt_agent(slot, &text)
}

fn prompt_agent(target: &str, text: &str) -> Result<(), String> {
    let output = run_cmd(&herdr_bin(), &["agent", "prompt", target, text], None, 5)
        .ok_or(format!("herdr agent prompt {target}: did not run"))?;
    if output.success() {
        return Ok(());
    }
    let message = [&output.stderr, &output.stdout].into_iter().find_map(|stream| {
        let reply: Value = serde_json::from_str(stream).ok()?;
        reply["error"]["message"].as_str().map(String::from)
    });
    Err(match message {
        Some(message) => message,
        None => format!(
            "herdr agent prompt {target}: {}{}",
            output.stdout, output.stderr
        ),
    })
}

pub fn comment(store: &mut Store, issue: &str, text: &str) -> Result<(), String> {
    let snap = store.snapshot()?;
    let item = snap
        .issues
        .get(issue)
        .ok_or(format!("unknown issue {issue}"))?;
    let pane = snap
        .agent_pane(issue)
        .ok_or(format!("issue {issue} has no agent pane"))?;
    let artifacts = match item.links.artifact.is_empty() {
        true => String::new(),
        false => format!(" (artifacts: {})", item.links.artifact.join(", ")),
    };
    let line = format!(
        "daglite: the human commented on issue {issue} ({title:?}){artifacts}: {text:?}. Fix the artifact, republish it to the same link, and stop.",
        title = item.title
    );
    prompt_agent(pane, &line)?;
    store.comment_issue(Actor::Human, issue, text).map(drop)
}

pub fn requester() -> Result<Requester, String> {
    let Some(pane) = env::var("HERDR_PANE_ID").ok().filter(|p| !p.is_empty()) else {
        return Ok(Requester::Human);
    };
    let agents: Vec<Agent> = herdr(&["agent", "list"], "agents")?;
    Ok(match agents.into_iter().find(|a| a.pane_id == pane) {
        Some(Agent {
            agent: Some(harness),
            model,
            agent_session,
            ..
        }) => Requester::Agent(Session {
            harness,
            model,
            session_id: agent_session.map(|s| s.value),
        }),
        _ => Requester::Human,
    })
}

pub fn hook(store: &mut Store) -> Result<(), String> {
    let raw = env::var("HERDR_PLUGIN_EVENT_JSON")
        .map_err(|_| "HERDR_PLUGIN_EVENT_JSON is not set; run this as a herdr plugin hook")?;
    let payload: Value = serde_json::from_str(&raw).map_err(|e| format!("event payload: {e}"))?;
    let event: HerdrEvent = serde_json::from_value(payload["data"].clone())
        .map_err(|e| format!("event payload {raw}: {e}"))?;
    match event {
        HerdrEvent::PaneAgentStatusChanged {
            pane_id,
            workspace_id,
            agent_status,
        } => {
            let Some(workspace) = workspaces()?
                .into_iter()
                .find(|w| w.workspace_id == workspace_id)
            else {
                return Ok(());
            };
            let Some(issue) = owner(
                &store.snapshot()?,
                &workspace,
                &mut WorktreesByRoot::default(),
            )?
            else {
                return Ok(());
            };
            store.observe_runner(&issue, &pane_id, agent_status)?;
            let reminded = remind_unverified(store, &issue, &pane_id);
            let after = store.snapshot()?;
            let status = after.status_of(&issue);
            if status.is_needs_human() || status == IssueStatus::Completed {
                let _ = notify_coordinator(store, &issue, &format!("status:{}", status.name()));
            }
            if status == IssueStatus::Completed
                && config::load()
                    .ok()
                    .and_then(|c| c.cleanup)
                    .is_some_and(|c| c.enabled)
            {
                let _ = cleanup_worktree(store, &issue);
            }
            reminded
        }
        HerdrEvent::PaneClosed { pane_id } | HerdrEvent::PaneExited { pane_id } => {
            mark_runners_gone(store, |_, slot| slot == pane_id)
        }
        HerdrEvent::WorkspaceClosed { workspace_id } => {
            let prefix = format!("{workspace_id}:");
            mark_runners_gone(store, |_, slot| slot.starts_with(&prefix))
        }
        HerdrEvent::WorkspaceFocused { workspace_id } => reconcile(store, Some(&workspace_id)),
        HerdrEvent::WorktreeCreated {
            workspace,
            worktree,
        }
        | HerdrEvent::WorktreeOpened {
            workspace,
            worktree,
        } => worktree_event(store, workspace, worktree, true),
        HerdrEvent::WorktreeRemoved {
            workspace,
            worktree,
        } => worktree_event(store, workspace, worktree, false),
    }
}

pub fn reconcile(store: &mut Store, only_workspace: Option<&str>) -> Result<(), String> {
    let forges = config::load()?.forges;
    let before = store.snapshot()?;
    if before.issues.is_empty() {
        return Ok(());
    }
    let mut owners = BTreeMap::new();
    let mut failures = Vec::new();
    let mut listed = WorktreesByRoot::default();
    for workspace in workspaces()? {
        if only_workspace.is_some_and(|id| id != workspace.workspace_id) {
            continue;
        }
        match owner(&before, &workspace, &mut listed) {
            Ok(Some(issue)) => {
                owners.insert(workspace.workspace_id, (issue, workspace.worktree));
            }
            Ok(None) => {}
            Err(e) => failures.push(format!("workspace {}: {e}", workspace.workspace_id)),
        }
    }
    let selected: BTreeSet<String> = match only_workspace {
        Some(_) => owners.values().map(|(issue, _)| issue.clone()).collect(),
        None => before
            .issues
            .iter()
            .filter(|(id, issue)| {
                let links = &issue.links;
                let current = before.issue_for(
                    links.repository.as_deref(),
                    links.branch.as_deref(),
                    links.workspace.as_deref(),
                );
                current == Some(id.as_str())
            })
            .map(|(id, _)| id.clone())
            .collect(),
    };
    if selected.is_empty() {
        return joined(failures);
    }
    let agents: Vec<Agent> = herdr(&["agent", "list"], "agents")?;
    failures.extend(selected.iter().filter_map(|issue| {
        let workspaces: BTreeMap<&str, Option<&Checkout>> = owners
            .iter()
            .filter(|(_, (owner, _))| owner == issue)
            .map(|(id, (_, checkout))| (id.as_str(), checkout.as_ref()))
            .collect();
        reconcile_issue(
            store,
            &before,
            issue,
            &workspaces,
            &agents,
            &forges,
            &mut listed,
        )
        .err()
        .map(|e| format!("issue {issue}: {e}"))
    }));
    joined(failures)
}

fn joined(failures: Vec<String>) -> Result<(), String> {
    if failures.is_empty() {
        Ok(())
    } else {
        Err(failures.join("; "))
    }
}

fn reconcile_issue(
    store: &mut Store,
    before: &Snapshot,
    id: &str,
    workspaces: &BTreeMap<&str, Option<&Checkout>>,
    agents: &[Agent],
    forges: &BTreeMap<String, ForgeConfig>,
    listed: &mut WorktreesByRoot,
) -> Result<(), String> {
    let issue = &before.issues[id];
    let live: Vec<&Agent> = agents
        .iter()
        .filter(|a| workspaces.contains_key(a.workspace_id.as_str()))
        .collect();
    for agent in &live {
        store.observe_runner(id, &agent.pane_id, agent.agent_status)?;
    }
    mark_runners_gone(store, |owner, slot| {
        owner == id && !agents.iter().any(|a| a.pane_id == slot)
    })?;
    let checkout = workspaces.values().flatten().next();
    let mut pr = Ok(issue.links.pull_request.clone());
    if let (Some(repo), Some(branch)) = (&issue.links.repository, &issue.links.branch) {
        let root = repo_root(repo, checkout.copied());
        let present = listed
            .of(root)?
            .iter()
            .any(|w| w.branch.as_ref() == Some(branch));
        if present && issue.links.pull_request.is_none() {
            pr = link_pull_request(store, id, root, branch, forges);
        }
        store.observe_worktree(id, present)?;
    }
    let landed = matches!(
        issue.pull_request_status,
        Some(PullRequestStatus::Merged | PullRequestStatus::Closed)
    );
    if let Some(url) = pr?.as_deref().filter(|_| !landed) {
        let dir = checkout.map(|c| Path::new(&c.checkout_path));
        observe_pull_request(store, id, url, dir, forges)?;
    }
    Ok(())
}

pub fn notify_coordinator(store: &mut Store, issue: &str, reason: &str) -> Result<(), String> {
    let Some(coord) = config::load()?.coordinator else {
        return Ok(());
    };
    let Some(last) = store.latest_event()? else {
        return Ok(());
    };
    let snap = store.snapshot()?;
    let Some(item) = snap.issues.get(issue) else {
        return Ok(());
    };
    if !store.record_plugin_dispatch("coordinator", &last.id)? {
        return Ok(());
    }
    let status = snap.status_of(issue);
    let ready = snap.ready_issues();
    let ready_hint = if ready.is_empty() {
        String::new()
    } else {
        format!("; ready=[{}]", ready.join(","))
    };
    let text = format!(
        "daglite: issue {issue} ({title:?}) -> {} ({reason}){ready_hint}. Inspect with `daglite ready` or `daglite query '@human'`.",
        status.name(),
        title = item.title
    );
    prompt_agent(&coord.target, &text)
}

pub fn cleanup_worktree(store: &mut Store, issue: &str) -> Result<bool, String> {
    let snap = store.snapshot()?;
    let item = snap
        .issues
        .get(issue)
        .ok_or(format!("unknown issue {issue}"))?;
    let status = snap.status_of(issue);
    if status != IssueStatus::Completed {
        return Err(format!(
            "refusing to cleanup worktree for {issue}: issue status is {}, not completed",
            status.name()
        ));
    }
    let Some(path) = item.worktree_path.as_deref() else {
        return Ok(false);
    };
    if !Path::new(path).exists() {
        store.observe_worktree(issue, false)?;
        return Ok(false);
    }
    let git_status = run_cmd("git", &["-C", path, "status", "--porcelain"], None, 5)
        .ok_or(format!("git status failed in {path}"))?;
    if !git_status.success() {
        return Err(format!(
            "git status failed in {path}: {}",
            git_status.stderr
        ));
    }
    if !git_status.stdout.trim().is_empty() {
        return Err(format!(
            "refusing to cleanup worktree {path}: uncommitted changes exist"
        ));
    }
    if item.pull_request_status != Some(PullRequestStatus::Merged) {
        let Some(branch) = item.links.branch.as_deref() else {
            return Err(format!(
                "refusing to cleanup worktree {path}: no linked branch or merged pull request"
            ));
        };
        let remote_ref = format!("refs/remotes/origin/{branch}");
        let unpushed = run_cmd(
            "git",
            &[
                "-C",
                path,
                "rev-list",
                "--count",
                &format!("{remote_ref}..HEAD"),
            ],
            None,
            5,
        )
        .ok_or(format!("git rev-list failed in {path}"))?;
        if !unpushed.success() || unpushed.stdout.trim() != "0" {
            return Err(format!(
                "refusing to cleanup worktree {path}: commits are not pushed to origin/{branch}"
            ));
        }
    }
    let removed = run_cmd(&herdr_bin(), &["worktree", "remove", path], None, 10)
        .ok_or(format!("herdr worktree remove {path}: did not run"))?;
    if !removed.success() {
        return Err(format!(
            "herdr worktree remove {path}: {}{}",
            removed.stdout, removed.stderr
        ));
    }
    store.observe_worktree(issue, false)?;
    Ok(true)
}
