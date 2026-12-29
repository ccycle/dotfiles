use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::path::Path;

use herdr_pr_state::{ForgeConfig, find_pr_by_branch, herdr_bin, lookup_pr_state, run_cmd};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::config;
use crate::event::{AgentStatus, Body, By, Links, PrState};
use crate::fold::{State, Task};
use crate::store::Store;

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

fn worktrees(directory: &str) -> Result<Vec<Worktree>, String> {
    herdr(&["worktree", "list", "--cwd", directory], "worktrees")
}

pub(crate) fn workspaces() -> Result<Vec<Workspace>, String> {
    herdr(&["workspace", "list"], "workspaces")
}

pub(crate) fn owner(state: &State, workspace: &Workspace) -> Result<Option<String>, String> {
    let id = Some(workspace.workspace_id.as_str());
    let Some(checkout) = &workspace.worktree else {
        return Ok(state.task_for(None, None, id).map(Into::into));
    };
    let branch = worktrees(&checkout.checkout_path)?
        .into_iter()
        .find(|w| w.path == checkout.checkout_path)
        .and_then(|w| w.branch);
    Ok(state
        .task_for(Some(&checkout.repo_key), branch.as_deref(), id)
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
        .tasks
        .iter()
        .flat_map(|(id, task)| task.panes.keys().map(move |pane| (id, pane)))
        .filter(|(id, pane)| which(id, pane))
        .map(|(id, pane)| (id.clone(), pane.clone()))
        .collect();
    for (task, pane) in lost {
        let status = AgentStatus::Unknown;
        let body = Body::AgentStatusObserved {
            task,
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
    let Some(task) = state.task_for(repo, worktree.branch.as_deref(), id) else {
        return Ok(());
    };
    let task = task.to_string();
    let mut linked = Ok(());
    if !present {
        gone(store, |owner, _| owner == task)?;
        linked = link_removed(
            store,
            &task,
            &state.tasks[&task],
            workspace.worktree.as_ref(),
        );
    }
    observe(store, Body::WorktreeObserved { task, present })?;
    linked
}

fn link_removed(
    store: &mut Store,
    id: &str,
    task: &Task,
    checkout: Option<&Checkout>,
) -> Result<(), String> {
    let links = &task.links;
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
        let task = id.into();
        observe(store, Body::TaskLinked { task, links })?;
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
    let task = id.into();
    observe(store, Body::PrObserved { task, state })
}

fn nudge(store: &mut Store, task: &str, pane: &str) -> Result<(), String> {
    let state = state(store)?;
    let Some((attempt, unverified)) = state.nudge(task, pane) else {
        return Ok(());
    };
    let commands: Vec<String> = unverified
        .iter()
        .map(|c| {
            format!(
                "{id} {text:?}: herdr-graphs verify --criterion {id} --method '<command you ran>' --evidence <commit|PR|file:line|path> --tier <verified|reported|heuristic|asserted> --verdict <verified|not-verified>",
                id = c.id,
                text = c.text
            )
        })
        .collect();
    let text = format!(
        "herdr-graphs: you stopped with completion criteria that have no recorded verdict. Record each one now. {}. A criterion you cannot judge: --verdict inconclusive --reason '<why>'. If you stopped to wait for the user, record the question with herdr-graphs ask open --task {task} '<question>' and stop.",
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
            let Some(task) = owner(&state(store)?, &workspace)? else {
                return Ok(());
            };
            let body = Body::AgentStatusObserved {
                task: task.clone(),
                pane: pane_id.clone(),
                agent,
                status: agent_status,
            };
            observe(store, body)?;
            nudge(store, &task, &pane_id)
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
    if before.tasks.is_empty() {
        return Ok(());
    }
    let mut owners = BTreeMap::new();
    let mut failures = Vec::new();
    for workspace in workspaces()? {
        if only_workspace.is_some_and(|id| id != workspace.workspace_id) {
            continue;
        }
        match owner(&before, &workspace) {
            Ok(Some(task)) => {
                owners.insert(workspace.workspace_id, (task, workspace.worktree));
            }
            Ok(None) => {}
            Err(e) => failures.push(format!("workspace {}: {e}", workspace.workspace_id)),
        }
    }
    let selected: BTreeSet<String> = match only_workspace {
        Some(_) => owners.values().map(|(task, _)| task.clone()).collect(),
        None => before
            .tasks
            .iter()
            .filter(|(id, t)| {
                let links = &t.links;
                let current = before.task_for(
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
    failures.extend(selected.iter().filter_map(|task| {
        let workspaces: BTreeMap<&str, Option<&Checkout>> = owners
            .iter()
            .filter(|(_, (owner, _))| owner == task)
            .map(|(id, (_, checkout))| (id.as_str(), checkout.as_ref()))
            .collect();
        reconcile_task(store, &before, task, &workspaces, &agents, &forges)
            .err()
            .map(|e| format!("task {task}: {e}"))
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

fn reconcile_task(
    store: &mut Store,
    before: &State,
    id: &str,
    workspaces: &BTreeMap<&str, Option<&Checkout>>,
    agents: &[Agent],
    forges: &BTreeMap<String, ForgeConfig>,
) -> Result<(), String> {
    let task = &before.tasks[id];
    let live: Vec<&Agent> = agents
        .iter()
        .filter(|a| workspaces.contains_key(a.workspace_id.as_str()))
        .collect();
    for agent in &live {
        let body = Body::AgentStatusObserved {
            task: id.into(),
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
    let mut pr = Ok(task.links.pr.clone());
    if let (Some(repo), Some(branch)) = (&task.links.repo, &task.links.branch) {
        let root = repo_root(repo, checkout.copied());
        let present = worktrees(root)?
            .iter()
            .any(|w| w.branch.as_ref() == Some(branch));
        if present && task.links.pr.is_none() {
            pr = link_pr(store, id, root, branch, forges);
        }
        let task = id.into();
        observe(store, Body::WorktreeObserved { task, present })?;
    }
    let landed = matches!(task.pr_state, Some(PrState::Merged | PrState::Closed));
    if let Some(url) = pr?.as_deref().filter(|_| !landed) {
        let dir = checkout.map(|c| Path::new(&c.checkout_path));
        observe_pr(store, id, url, dir, forges)?;
    }
    Ok(())
}
