use std::collections::BTreeMap;

use serde::Serialize;

use crate::event::*;

#[derive(Debug, Serialize)]
pub struct CriterionState {
    pub id: String,
    pub text: String,
    pub check: Option<String>,
    pub verdict: Option<Verdict>,
}

#[derive(Debug, Serialize)]
pub struct Task {
    pub title: String,
    pub deps: Vec<String>,
    pub done_when: Vec<CriterionState>,
    pub links: Links,
    pub complete: bool,
    pub pr_state: Option<PrState>,
    pub worktree_present: Option<bool>,
    pub panes: BTreeMap<String, AgentStatus>,
    pub acked: bool,
}

#[derive(Debug, Serialize)]
pub struct Attempt {
    pub task: String,
    pub agent: Option<String>,
    pub pane: String,
    pub cause: Cause,
    pub started: String,
    pub ended: Option<String>,
    pub outcome: Option<String>,
    pub nudged: bool,
}

#[derive(Debug, Serialize)]
pub struct Hypothesis {
    pub task: String,
    pub attempt: String,
    pub statement: String,
    pub status: HypothesisStatus,
}

#[derive(Debug, Serialize)]
pub struct Verification {
    pub target: Target,
    pub method: String,
    pub evidence: String,
    pub tier: Tier,
    pub verdict: Verdict,
    pub reason: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct Ask {
    pub task: String,
    pub ask: String,
    pub answer: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct Node {
    pub id: String,
    pub parent: Option<String>,
    pub depth: usize,
    pub label: String,
    pub refs: Vec<String>,
    pub attrs: Vec<String>,
}

#[derive(Debug, Default, Serialize)]
pub struct State {
    pub tasks: BTreeMap<String, Task>,
    pub attempts: BTreeMap<String, Attempt>,
    pub hypotheses: BTreeMap<String, Hypothesis>,
    pub verifications: BTreeMap<String, Verification>,
    pub asks: BTreeMap<String, Ask>,
}

fn word(value: impl Serialize) -> String {
    match serde_json::to_value(value) {
        Ok(serde_json::Value::String(word)) => word.to_lowercase().replace(' ', "_"),
        other => unreachable!("not a word enum: {other:?}"),
    }
}

fn node(id: &str, parent: Option<&str>, depth: usize, label: String, attrs: Vec<String>) -> Node {
    Node {
        id: id.into(),
        parent: parent.map(Into::into),
        depth,
        label,
        refs: vec![],
        attrs,
    }
}

fn status_word(panes: &BTreeMap<String, AgentStatus>) -> &'static str {
    let any = |wanted: &[AgentStatus]| panes.values().any(|s| wanted.contains(s));
    if any(&[AgentStatus::Blocked]) {
        "blocked"
    } else if any(&[AgentStatus::Working]) {
        "working"
    } else if any(&[AgentStatus::Idle, AgentStatus::Done]) {
        "resting"
    } else {
        "unknown"
    }
}

fn criterion_task(id: &str) -> &str {
    id.split_once('#').map_or(id, |(task, _)| task)
}

impl State {
    pub fn fold(events: &[Event]) -> Result<State, String> {
        let mut state = State::default();
        for event in events {
            state
                .apply(event)
                .map_err(|e| format!("event {}: {e}", event.id))?;
        }
        Ok(state)
    }

    fn task(&self, id: &str) -> Result<&Task, String> {
        self.tasks.get(id).ok_or(format!("unknown task {id}"))
    }

    fn task_mut(&mut self, id: &str) -> Result<&mut Task, String> {
        self.tasks.get_mut(id).ok_or(format!("unknown task {id}"))
    }

    pub fn apply(&mut self, event: &Event) -> Result<(), String> {
        match &event.body {
            Body::TaskCreated {
                title,
                deps,
                done_when,
                links,
            } => {
                if done_when.is_empty() {
                    return Err("a task needs at least one completion criterion".into());
                }
                for dep in deps {
                    self.task(dep)?;
                }
                let done_when = done_when
                    .iter()
                    .enumerate()
                    .map(|(n, c)| CriterionState {
                        id: format!("{}#{}", event.id, n + 1),
                        text: c.text.clone(),
                        check: c.check.clone(),
                        verdict: None,
                    })
                    .collect();
                let task = Task {
                    title: title.clone(),
                    deps: deps.clone(),
                    done_when,
                    links: links.clone(),
                    complete: false,
                    pr_state: None,
                    worktree_present: None,
                    panes: BTreeMap::new(),
                    acked: false,
                };
                self.tasks.insert(event.id.clone(), task);
            }
            Body::TaskLinked { task, links } => {
                let old = &mut self.task_mut(task)?.links;
                old.repo = links.repo.clone().or(old.repo.take());
                old.branch = links.branch.clone().or(old.branch.take());
                old.pr = links.pr.clone().or(old.pr.take());
                old.workspace = links.workspace.clone().or(old.workspace.take());
            }
            Body::HypothesisStated { attempt, statement } => {
                let task = self
                    .attempts
                    .get(attempt)
                    .ok_or(format!("unknown attempt {attempt}"))?
                    .task
                    .clone();
                let hypothesis = Hypothesis {
                    task: task.clone(),
                    attempt: attempt.clone(),
                    statement: statement.clone(),
                    status: HypothesisStatus::Open,
                };
                self.hypotheses.insert(event.id.clone(), hypothesis);
            }
            Body::HypothesisUpdated { hypothesis, status } => {
                let found = self
                    .hypotheses
                    .get_mut(hypothesis)
                    .ok_or(format!("unknown hypothesis {hypothesis}"))?;
                found.status = *status;
            }
            Body::VerificationRecorded {
                target,
                method,
                evidence,
                tier,
                verdict,
                reason,
            } => {
                if evidence.is_empty() || evidence.contains(char::is_whitespace) {
                    return Err(
                        "evidence must be a pointer (commit, PR, file:line, path), not prose"
                            .into(),
                    );
                }
                if (*verdict == Verdict::Inconclusive) != reason.is_some() {
                    return Err("a reason is required for INCONCLUSIVE and only for it".into());
                }
                match target {
                    Target::Hypothesis(id) => {
                        self.hypotheses
                            .get(id)
                            .ok_or(format!("unknown hypothesis {id}"))?;
                    }
                    Target::Criterion(id) => {
                        let task = self.task_mut(criterion_task(id))?;
                        task.done_when
                            .iter_mut()
                            .find(|c| c.id == *id)
                            .ok_or(format!("unknown criterion {id}"))?
                            .verdict = Some(*verdict);
                        task.complete = task
                            .done_when
                            .iter()
                            .all(|c| c.verdict == Some(Verdict::Verified));
                    }
                }
                let verification = Verification {
                    target: target.clone(),
                    method: method.clone(),
                    evidence: evidence.clone(),
                    tier: *tier,
                    verdict: *verdict,
                    reason: reason.clone(),
                };
                self.verifications.insert(event.id.clone(), verification);
            }
            Body::AskOpened { task, ask } => {
                self.task(task)?;
                if ask.trim().is_empty() {
                    return Err("an ask must not be empty".into());
                }
                let ask = Ask {
                    task: task.clone(),
                    ask: ask.clone(),
                    answer: None,
                };
                self.asks.insert(event.id.clone(), ask);
            }
            Body::AskAnswered { ask, answer } => {
                let found = self
                    .asks
                    .get_mut(ask)
                    .filter(|a| a.answer.is_none())
                    .ok_or(format!("no open ask {ask}"))?;
                found.answer = Some(answer.clone());
            }
            Body::Acked { task } => self.task_mut(task)?.acked = true,
            Body::AgentStatusObserved {
                task,
                pane,
                agent,
                status,
            } => {
                self.task_mut(task)?.panes.insert(pane.clone(), *status);
                self.track_attempt(event, task, pane, agent.as_deref(), *status);
            }
            Body::PrObserved { task, state } => self.task_mut(task)?.pr_state = Some(*state),
            Body::WorktreeObserved { task, present } => {
                self.task_mut(task)?.worktree_present = Some(*present)
            }
            Body::Nudged { attempt } => {
                self.attempts
                    .get_mut(attempt)
                    .ok_or(format!("unknown attempt {attempt}"))?
                    .nudged = true
            }
        }
        Ok(())
    }

    fn track_attempt(
        &mut self,
        event: &Event,
        task: &str,
        pane: &str,
        agent: Option<&str>,
        status: AgentStatus,
    ) {
        let open = self
            .attempts
            .values_mut()
            .find(|a| a.task == task && a.pane == pane && a.ended.is_none());
        let busy = matches!(status, AgentStatus::Working | AgentStatus::Blocked);
        match open {
            Some(attempt) if !busy => {
                attempt.ended = Some(event.ts.clone());
                attempt.outcome = Some(format!("{status:?}").to_lowercase());
            }
            None if busy => {
                let sent_back = self.tasks[task]
                    .done_when
                    .iter()
                    .any(|c| c.verdict == Some(Verdict::NotVerified));
                let cause = if !self.attempts.values().any(|a| a.task == task) {
                    Cause::New
                } else if sent_back {
                    Cause::SentBack
                } else {
                    Cause::Followup
                };
                let attempt = Attempt {
                    task: task.into(),
                    agent: agent.map(Into::into),
                    pane: pane.into(),
                    cause,
                    started: event.ts.clone(),
                    ended: None,
                    outcome: None,
                    nudged: false,
                };
                self.attempts.insert(event.id.clone(), attempt);
                if let Some(task) = self.tasks.get_mut(task) {
                    task.acked = false;
                }
            }
            _ => {}
        }
    }

    pub fn is_news(&self, body: &Body) -> bool {
        let known = |task: &str| self.tasks.get(task);
        match body {
            Body::AgentStatusObserved {
                task, pane, status, ..
            } => known(task).is_none_or(|t| t.panes.get(pane) != Some(status)),
            Body::PrObserved { task, state } => {
                known(task).is_none_or(|t| t.pr_state != Some(*state))
            }
            Body::WorktreeObserved { task, present } => {
                known(task).is_none_or(|t| t.worktree_present != Some(*present))
            }
            Body::Acked { task } => known(task).is_none_or(|t| !t.acked),
            Body::Nudged { attempt } => self.attempts.get(attempt).is_none_or(|a| !a.nudged),
            _ => true,
        }
    }

    pub fn nudge(&self, task: &str, pane: &str) -> Option<(&str, Vec<&CriterionState>)> {
        let found = self.tasks.get(task)?;
        if !matches!(
            found.panes.get(pane),
            Some(AgentStatus::Idle | AgentStatus::Done)
        ) {
            return None;
        }
        let (attempt, last) = self
            .attempts
            .iter()
            .rev()
            .find(|(_, a)| a.task == task && a.pane == pane)?;
        let unverified: Vec<_> = found
            .done_when
            .iter()
            .filter(|c| c.verdict.is_none())
            .collect();
        (last.ended.is_some() && !unverified.is_empty()).then_some((attempt.as_str(), unverified))
    }

    pub fn task_for(
        &self,
        repo: Option<&str>,
        branch: Option<&str>,
        workspace: Option<&str>,
    ) -> Option<&str> {
        let linked = |links: &Links| match &links.branch {
            Some(linked) => {
                branch == Some(linked) && links.repo.as_deref().is_none_or(|r| repo == Some(r))
            }
            None => links.workspace.is_some() && links.workspace.as_deref() == workspace,
        };
        self.tasks
            .iter()
            .rev()
            .find(|(_, task)| linked(&task.links))
            .map(|(id, _)| id.as_str())
    }

    fn verification_nodes(&self, target: &str, depth: usize) -> Vec<Node> {
        let target_of = |v: &Verification| match &v.target {
            Target::Hypothesis(t) | Target::Criterion(t) => t == target,
        };
        self.verifications
            .iter()
            .filter(|(_, v)| target_of(v))
            .map(|(id, v)| {
                let verdict = serde_json::to_value(v.verdict).expect("a verdict serializes");
                let label = format!(
                    "{} via {}: {}",
                    verdict.as_str().unwrap_or_default(),
                    v.method,
                    v.evidence
                );
                let attrs = vec![
                    "type:verification".into(),
                    format!("recorded:{}", word(v.verdict)),
                    format!("tier:{}", word(v.tier)),
                ];
                node(id, Some(target), depth, label, attrs)
            })
            .collect()
    }

    pub fn nodes(&self) -> Vec<Node> {
        let mut nodes = vec![];
        for (task_id, task) in &self.tasks {
            let mut attrs = vec![
                "type:task".into(),
                format!("status:{}", status_word(&task.panes)),
                format!(
                    "criteria:{}",
                    if task.complete {
                        "verified"
                    } else {
                        "unverified"
                    }
                ),
                format!("pr:{}", task.pr_state.map_or("none".into(), word)),
            ];
            if let Some(present) = task.worktree_present {
                attrs.push(format!(
                    "worktree:{}",
                    if present { "present" } else { "absent" }
                ));
            }
            attrs.extend(task.complete.then(|| "complete".into()));
            attrs.extend(task.acked.then(|| "acked".into()));
            nodes.push(node(task_id, None, 0, task.title.clone(), attrs));
            for (id, ask) in self.asks.iter().filter(|(_, a)| a.task == *task_id) {
                let state = if ask.answer.is_some() {
                    "closed"
                } else {
                    "open"
                };
                let label = match &ask.answer {
                    Some(answer) => format!("{} -> {answer}", ask.ask),
                    None => ask.ask.clone(),
                };
                nodes.push(node(
                    id,
                    Some(task_id),
                    1,
                    label,
                    vec!["type:ask".into(), state.into()],
                ));
            }
            for criterion in &task.done_when {
                let verdict = criterion.verdict.map_or("none".into(), word);
                let attrs = vec!["type:criterion".into(), format!("verdict:{verdict}")];
                nodes.push(node(
                    &criterion.id,
                    Some(task_id),
                    1,
                    criterion.text.clone(),
                    attrs,
                ));
                nodes.extend(self.verification_nodes(&criterion.id, 2));
            }
            for (id, attempt) in self.attempts.iter().filter(|(_, a)| a.task == *task_id) {
                let label = format!(
                    "{} attempt by {} in {} from {}{}",
                    word(attempt.cause),
                    attempt.agent.as_deref().unwrap_or("an agent"),
                    attempt.pane,
                    attempt.started,
                    attempt
                        .outcome
                        .as_ref()
                        .map_or(String::new(), |o| format!(", ended {o}")),
                );
                let state = if attempt.ended.is_some() {
                    "ended"
                } else {
                    "running"
                };
                let attrs = vec![
                    "type:attempt".into(),
                    format!("cause:{}", word(attempt.cause)),
                    state.into(),
                ];
                nodes.push(node(id, Some(task_id), 1, label, attrs));
                for (hid, h) in self.hypotheses.iter().filter(|(_, h)| h.attempt == *id) {
                    let attrs = vec![
                        "type:hypothesis".into(),
                        format!("hypothesis:{}", word(h.status)),
                    ];
                    nodes.push(node(hid, Some(id), 2, h.statement.clone(), attrs));
                    nodes.extend(self.verification_nodes(hid, 3));
                }
            }
        }
        for node in nodes.iter_mut().filter(|n| n.depth == 0) {
            node.refs = self.tasks[&node.id]
                .deps
                .iter()
                .map(|d| self.tasks[d].title.clone())
                .collect();
        }
        nodes
    }
}

#[cfg(test)]
#[path = "fold_tests.rs"]
mod tests;
