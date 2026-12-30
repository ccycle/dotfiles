use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::path::Path;

use herdr_pr_state::{ForgeConfig, find_pr_by_branch, herdr_bin, lookup_pr_state, run_cmd};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::config;
use daglite_core::event::{
    AgentRef, AgentStatus, Body, By, IssueFields, Links, PrState, Requester,
};
use daglite_core::fold::{Issue, IssueState, State, word};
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
    agent_status: AgentStatus,
    model: Option<String>,
    agent_session: Option<Session>,
}

#[derive(Deserialize)]
struct Session {
    value: String,
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum HerdrEvent {
    PaneAgentStatusChanged {
        pane_id: String,
        workspace_id: String,
        agent_status: AgentStatus,
        agent: Option<String>,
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

fn herdr<T: DeserializeOwned>(args: &[&str], field: &str) -> Result<T, String> {
    let command = format!("herdr {}", args.join(" "));
    let output = run_cmd(&herdr_bin(), args, None, 5).ok_or(format!("{command}: did not run"))?;
    if !output.success() {
        return Err(format!("{command}: {}{}", output.stdout, output.stderr));
    }
    let mut reply: Value =
        serde_json::from_str(&output.stdout).map_err(|e| format!("{command}: {e}"))?;
    serde_json::from_value(reply["result"][field].take()).map_err(|e| format!("{command}: {e}"))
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

pub(crate) fn owner(
    state: &State,
    workspace: &Workspace,
    listed: &mut WorktreesByRoot,
) -> Result<Option<String>, String> {
    let id = Some(workspace.workspace_id.as_str());
    let Some(checkout) = &workspace.worktree else {
        return Ok(state.issue_for(None, None, id).map(Into::into));
    };
    let branch = listed
        .of(&checkout.repo_root)?
        .iter()
        .find(|w| w.path == checkout.checkout_path)
        .and_then(|w| w.branch.clone());
    Ok(state
        .issue_for(Some(&checkout.repo_key), branch.as_deref(), id)
        .map(Into::into))
}

fn state(store: &Store) -> Result<State, String> {
    State::fold(&store.events()?)
}

fn observe(store: &mut Store, body: Body) -> Result<(), String> {
    store.append(By::Ingest, body).map(drop)
}

fn gone(store: &mut Store, which: impl Fn(&str, &str) -> bool) -> Result<(), String> {
    let lost: Vec<(String, String)> = state(store)?
        .issues
        .iter()
        .flat_map(|(id, issue)| issue.panes.keys().map(move |pane| (id, pane)))
        .filter(|(id, pane)| which(id, pane))
        .map(|(id, pane)| (id.clone(), pane.clone()))
        .collect();
    for (issue, pane) in lost {
        let status = AgentStatus::Unknown;
        let body = Body::AgentStatusObserved {
            issue,
            pane,
            agent: None,
            status,
        };
        observe(store, body)?;
    }
    Ok(())
}

fn worktree_event(
    store: &mut Store,
    workspace: Workspace,
    worktree: Worktree,
    present: bool,
) -> Result<(), String> {
    let state = state(store)?;
    let repo = workspace.worktree.as_ref().map(|c| c.repo_key.as_str());
    let id = Some(workspace.workspace_id.as_str());
    let Some(issue) = state.issue_for(repo, worktree.branch.as_deref(), id) else {
        return Ok(());
    };
    let issue = issue.to_string();
    let mut linked = Ok(());
    if !present {
        gone(store, |owner, _| owner == issue)?;
        linked = link_removed(
            store,
            &issue,
            &state.issues[&issue],
            workspace.worktree.as_ref(),
        );
    }
    observe(store, Body::WorktreeObserved { issue, present })?;
    linked
}

fn link_removed(
    store: &mut Store,
    id: &str,
    issue: &Issue,
    checkout: Option<&Checkout>,
) -> Result<(), String> {
    let links = &issue.links;
    let (None, Some(repo), Some(branch)) = (&links.pr, &links.repo, &links.branch) else {
        return Ok(());
    };
    let forges = config::load()?.forges;
    let root = repo_root(repo, checkout);
    if let Some(url) = link_pr(store, id, root, branch, &forges)? {
        observe_pr(store, id, &url, Some(Path::new(root)), &forges)?;
    }
    Ok(())
}

fn repo_root<'a>(repo: &'a str, checkout: Option<&'a Checkout>) -> &'a str {
    match checkout {
        Some(checkout) => checkout.repo_root.as_str(),
        None => repo.strip_suffix("/.git").unwrap_or(repo),
    }
}

fn link_pr(
    store: &mut Store,
    id: &str,
    root: &str,
    branch: &str,
    forges: &BTreeMap<String, ForgeConfig>,
) -> Result<Option<String>, String> {
    let found = find_pr_by_branch(Path::new(root), branch, forges)?;
    if let Some(url) = &found {
        let links = Links {
            pr: Some(url.clone()),
            ..Links::default()
        };
        let issue = id.into();
        let fields = IssueFields {
            links,
            ..IssueFields::default()
        };
        observe(store, Body::IssueEdited { issue, fields })?;
    }
    Ok(found)
}

fn observe_pr(
    store: &mut Store,
    id: &str,
    url: &str,
    dir: Option<&Path>,
    forges: &BTreeMap<String, ForgeConfig>,
) -> Result<(), String> {
    let (found, _) =
        lookup_pr_state(url, dir, forges).ok_or(format!("cannot read the state of {url}"))?;
    let state = match found {
        herdr_pr_state::PrState::Draft | herdr_pr_state::PrState::Open => PrState::Open,
        herdr_pr_state::PrState::Merged => PrState::Merged,
        herdr_pr_state::PrState::Closed => PrState::Closed,
    };
    let issue = id.into();
    observe(store, Body::PrObserved { issue, state })
}

fn nudge(store: &mut Store, issue: &str, pane: &str) -> Result<(), String> {
    let state = state(store)?;
    let Some((attempt, unverified)) = state.nudge(issue, pane) else {
        return Ok(());
    };
    let commands: Vec<String> = unverified
        .iter()
        .map(|c| {
            format!(
                "{id} {text:?}: daglite verify --criterion {id} --method '<command you ran>' --evidence <commit|PR|file:line|path> --tier <verified|reported|heuristic|asserted> --verdict <verified|not-verified>",
                id = c.id,
                text = c.text
            )
        })
        .collect();
    let text = format!(
        "daglite: you stopped with completion criteria that have no recorded verdict. Record each one now. {}. A criterion you cannot judge: --verdict inconclusive --reason '<why>'. If you stopped to wait for the user, record the question with daglite ask open --issue {issue} '<question>' and stop.",
        commands.join("; ")
    );
    let body = Body::Nudged {
        attempt: attempt.into(),
    };
    if store.append(By::Ingest, body)?.is_none() {
        return Ok(());
    }
    let args = ["agent", "prompt", pane, &text];
    match run_cmd(&herdr_bin(), &args, None, 5) {
        Some(output) if output.success() => Ok(()),
        Some(output) => Err(format!(
            "herdr agent prompt {pane}: {}{}",
            output.stdout, output.stderr
        )),
        None => Err(format!("herdr agent prompt {pane}: did not run")),
    }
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
        }) => Requester::Agent(AgentRef {
            harness,
            model,
            session: agent_session.map(|s| s.value),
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
            agent,
        } => {
            let Some(workspace) = workspaces()?
                .into_iter()
                .find(|w| w.workspace_id == workspace_id)
            else {
                return Ok(());
            };
            let Some(issue) = owner(&state(store)?, &workspace, &mut WorktreesByRoot::default())?
            else {
                return Ok(());
            };
            let body = Body::AgentStatusObserved {
                issue: issue.clone(),
                pane: pane_id.clone(),
                agent,
                status: agent_status,
            };
            observe(store, body)?;
            let nudged = nudge(store, &issue, &pane_id);
            let after = state(store)?;
            let st = after.issue_state(&issue);
            if matches!(st, IssueState::WaitingHuman | IssueState::Done) {
                let _ =
                    notify_coordinator(store, &issue, &format!("state:{:?}", st).to_lowercase());
            }
            if st == IssueState::Done
                && config::load()
                    .ok()
                    .and_then(|c| c.cleanup)
                    .is_some_and(|c| c.enabled)
            {
                let _ = cleanup_worktree(store, &issue);
            }
            nudged
        }
        HerdrEvent::PaneClosed { pane_id } | HerdrEvent::PaneExited { pane_id } => {
            gone(store, |_, pane| pane == pane_id)
        }
        HerdrEvent::WorkspaceClosed { workspace_id } => {
            let prefix = format!("{workspace_id}:");
            gone(store, |_, pane| pane.starts_with(&prefix))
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
    let before = state(store)?;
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
            .filter(|(id, t)| {
                let links = &t.links;
                let current = before.issue_for(
                    links.repo.as_deref(),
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
    before: &State,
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
        let body = Body::AgentStatusObserved {
            issue: id.into(),
            pane: agent.pane_id.clone(),
            agent: agent.agent.clone(),
            status: agent.agent_status,
        };
        observe(store, body)?;
    }
    gone(store, |owner, pane| {
        owner == id && !agents.iter().any(|a| a.pane_id == pane)
    })?;
    let checkout = workspaces.values().flatten().next();
    let mut pr = Ok(issue.links.pr.clone());
    if let (Some(repo), Some(branch)) = (&issue.links.repo, &issue.links.branch) {
        let root = repo_root(repo, checkout.copied());
        let present = listed
            .of(root)?
            .iter()
            .any(|w| w.branch.as_ref() == Some(branch));
        if present && issue.links.pr.is_none() {
            pr = link_pr(store, id, root, branch, forges);
        }
        let issue = id.into();
        observe(store, Body::WorktreeObserved { issue, present })?;
    }
    let landed = matches!(issue.pr_state, Some(PrState::Merged | PrState::Closed));
    if let Some(url) = pr?.as_deref().filter(|_| !landed) {
        let dir = checkout.map(|c| Path::new(&c.checkout_path));
        observe_pr(store, id, url, dir, forges)?;
    }
    Ok(())
}

pub fn notify_coordinator(store: &mut Store, issue: &str, reason: &str) -> Result<(), String> {
    let Some(coord) = config::load()?.coordinator else {
        return Ok(());
    };
    let events = store.events()?;
    let Some(last) = events
        .iter()
        .rev()
        .find(|e| !matches!(e.body, Body::CoordinatorNotified { .. }))
    else {
        return Ok(());
    };
    let event_id = last.id.clone();
    let current = State::fold(&events)?;
    let Some(item) = current.issues.get(issue) else {
        return Ok(());
    };
    if store
        .append(By::Ingest, Body::CoordinatorNotified { event_id })?
        .is_none()
    {
        return Ok(());
    }
    let st = word(current.issue_state(issue));
    let ready = current.ready_issues();
    let ready_hint = if ready.is_empty() {
        String::new()
    } else {
        format!("; ready=[{}]", ready.join(","))
    };
    let text = format!(
        "daglite: issue {issue} ({title:?}) -> {st} ({reason}){ready_hint}. Inspect with `daglite ready` or `daglite query '@human'`.",
        title = item.title
    );
    let args = ["agent", "prompt", coord.target.as_str(), &text];
    match run_cmd(&herdr_bin(), &args, None, 5) {
        Some(output) if output.success() => Ok(()),
        Some(output) => Err(format!(
            "herdr agent prompt {}: {}{}",
            coord.target, output.stdout, output.stderr
        )),
        None => Err(format!("herdr agent prompt {}: did not run", coord.target)),
    }
}

pub fn cleanup_worktree(store: &mut Store, issue: &str) -> Result<bool, String> {
    let current = state(store)?;
    let item = current
        .issues
        .get(issue)
        .ok_or(format!("unknown issue {issue}"))?;
    if current.issue_state(issue) != IssueState::Done {
        return Err(format!(
            "refusing to cleanup worktree for {issue}: issue state is {}, not done",
            word(current.issue_state(issue))
        ));
    }
    let Some(path) = item.worktree_path.as_deref() else {
        return Ok(false);
    };
    if !Path::new(path).exists() {
        observe(
            store,
            Body::WorktreeObserved {
                issue: issue.into(),
                present: false,
            },
        )?;
        return Ok(false);
    }
    // Safety guard 1: worktree must have no uncommitted changes.
    let status = run_cmd("git", &["-C", path, "status", "--porcelain"], None, 5)
        .ok_or(format!("git status failed in {path}"))?;
    if !status.success() {
        return Err(format!("git status failed in {path}: {}", status.stderr));
    }
    if !status.stdout.trim().is_empty() {
        return Err(format!(
            "refusing to cleanup worktree {path}: uncommitted changes exist"
        ));
    }
    // Safety guard 2: PR must be merged, or current HEAD must be pushed to origin/<branch>.
    if item.pr_state != Some(PrState::Merged) {
        let Some(branch) = item.links.branch.as_deref() else {
            return Err(format!(
                "refusing to cleanup worktree {path}: no linked branch or merged PR"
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
    observe(
        store,
        Body::WorktreeObserved {
            issue: issue.into(),
            present: false,
        },
    )?;
    Ok(true)
}
