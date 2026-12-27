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
    #[serde(skip)]
    cleanup_due: bool,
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

#[derive(Debug, Clone, Serialize)]
pub struct Resolution {
    pub by: By,
    pub ts: String,
    pub resolution: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct Request {
    pub id: String,
    pub task: String,
    pub kind: RequestKind,
    pub ask: String,
    pub close_when: String,
    pub pane: Option<String>,
    pub criterion: Option<String>,
    pub automatic: bool,
    pub opened: String,
    pub resolved: Option<Resolution>,
}

#[derive(Debug, Default, Serialize)]
pub struct State {
    pub tasks: BTreeMap<String, Task>,
    pub attempts: BTreeMap<String, Attempt>,
    pub hypotheses: BTreeMap<String, Hypothesis>,
    pub verifications: BTreeMap<String, Verification>,
    pub requests: Vec<Request>,
}

fn resting(status: Option<AgentStatus>) -> bool {
    matches!(status, Some(AgentStatus::Idle | AgentStatus::Done))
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
        let touched = match &event.body {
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
                    cleanup_due: false,
                };
                self.tasks.insert(event.id.clone(), task);
                event.id.clone()
            }
            Body::TaskLinked { task, links } => {
                let old = &mut self.task_mut(task)?.links;
                old.repo = links.repo.clone().or(old.repo.take());
                old.branch = links.branch.clone().or(old.branch.take());
                old.pr = links.pr.clone().or(old.pr.take());
                old.workspace = links.workspace.clone().or(old.workspace.take());
                task.clone()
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
                task
            }
            Body::HypothesisUpdated { hypothesis, status } => {
                let found = self
                    .hypotheses
                    .get_mut(hypothesis)
                    .ok_or(format!("unknown hypothesis {hypothesis}"))?;
                found.status = *status;
                found.task.clone()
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
                let task = match target {
                    Target::Hypothesis(id) => self
                        .hypotheses
                        .get(id)
                        .ok_or(format!("unknown hypothesis {id}"))?
                        .task
                        .clone(),
                    Target::Criterion(id) => {
                        let task = criterion_task(id).to_string();
                        self.task_mut(&task)?
                            .done_when
                            .iter_mut()
                            .find(|c| c.id == *id)
                            .ok_or(format!("unknown criterion {id}"))?
                            .verdict = Some(*verdict);
                        self.verify_criterion(event, &task, id, reason.as_deref());
                        task
                    }
                };
                let verification = Verification {
                    target: target.clone(),
                    method: method.clone(),
                    evidence: evidence.clone(),
                    tier: *tier,
                    verdict: *verdict,
                    reason: reason.clone(),
                };
                self.verifications.insert(event.id.clone(), verification);
                task
            }
            Body::RequestOpened {
                task,
                request_kind,
                ask,
                close_when,
            } => {
                self.task(task)?;
                if close_when.trim().is_empty() {
                    return Err("close_when must not be empty".into());
                }
                let mut request = self.request(event, task, *request_kind, ask, close_when);
                request.automatic = false;
                self.requests.push(request);
                task.clone()
            }
            Body::RequestResolved {
                request,
                resolution,
            } => {
                let found = self
                    .requests
                    .iter()
                    .find(|r| r.id == *request && r.resolved.is_none())
                    .ok_or(format!("no open request {request}"))?;
                let (task, kind) = (found.task.clone(), found.kind);
                self.close(event, resolution, |r| {
                    r.id == *request
                        || (kind == RequestKind::Answer && r.kind == kind && r.task == task)
                });
                task
            }
            Body::AgentStatusObserved {
                task,
                pane,
                agent,
                status,
            } => {
                self.observe_status(event, task, pane, *status)?;
                self.track_attempt(event, task, pane, agent.as_deref(), *status);
                task.clone()
            }
            Body::PrObserved { task, state } => {
                self.task_mut(task)?.pr_state = Some(*state);
                task.clone()
            }
            Body::WorktreeObserved { task, present } => {
                self.task_mut(task)?.worktree_present = Some(*present);
                task.clone()
            }
        };
        self.settle(event, &touched)
    }

    fn observe_status(
        &mut self,
        event: &Event,
        task: &str,
        pane: &str,
        status: AgentStatus,
    ) -> Result<(), String> {
        let previous = self.task_mut(task)?.panes.insert(pane.into(), status);
        let blocked = Some(AgentStatus::Blocked);
        if Some(status) == blocked && previous != blocked {
            let mut request = self.request(
                event,
                task,
                RequestKind::Answer,
                &format!("pane {pane}"),
                "the agent leaves blocked",
            );
            request.pane = Some(pane.into());
            self.requests.push(request);
        }
        if previous == blocked && Some(status) != blocked {
            let none_blocked = !self.task(task)?.panes.values().any(|s| Some(*s) == blocked);
            self.close(event, "the agent left blocked", |r| {
                r.kind == RequestKind::Answer
                    && r.task == task
                    && (r.pane.as_deref() == Some(pane) || (!r.automatic && none_blocked))
            });
        }
        let unfinished = !self.task(task)?.complete;
        let quiet = !self
            .requests
            .iter()
            .any(|r| r.task == task && r.resolved.is_none());
        if resting(Some(status)) && !resting(previous) && unfinished && quiet {
            let request = self.request(
                event,
                task,
                RequestKind::Decide,
                &format!("agent in pane {pane} stopped with unverified criteria"),
                "a new attempt starts or every criterion is VERIFIED",
            );
            self.requests.push(request);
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
                };
                self.attempts.insert(event.id.clone(), attempt);
                self.close(event, "a new attempt started", |r| {
                    r.automatic && r.kind == RequestKind::Decide && r.task == task
                });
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
            _ => true,
        }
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

    fn verify_criterion(&mut self, event: &Event, task: &str, id: &str, reason: Option<&str>) {
        let same = |r: &Request| r.automatic && r.criterion.as_deref() == Some(id);
        let Some(reason) = reason else {
            self.close(event, "the criterion was verified either way", same);
            return;
        };
        if self
            .requests
            .iter()
            .any(|r| same(r) && r.resolved.is_none())
        {
            return;
        }
        let mut request = self.request(
            event,
            task,
            RequestKind::Manual,
            reason,
            "the criterion gets VERIFIED or NOT VERIFIED",
        );
        request.criterion = Some(id.into());
        self.requests.push(request);
    }

    fn settle(&mut self, event: &Event, id: &str) -> Result<(), String> {
        let task = self.task_mut(id)?;
        task.complete = task
            .done_when
            .iter()
            .all(|c| c.verdict == Some(Verdict::Verified));
        let complete = task.complete;
        let landed = task.links.pr.is_none() || task.pr_state == Some(PrState::Merged);
        let due = complete && landed && task.worktree_present == Some(true);
        let was_due = std::mem::replace(&mut task.cleanup_due, due);
        let ours = |r: &Request, kind| r.automatic && r.task == id && r.kind == kind;
        if complete {
            self.close(event, "every criterion is VERIFIED", |r| {
                ours(r, RequestKind::Decide)
            });
        }
        if due && !was_due {
            let request = self.request(
                event,
                id,
                RequestKind::Cleanup,
                "remove the finished worktree",
                "the worktree is removed",
            );
            self.requests.push(request);
        } else if was_due && !due {
            self.close(event, "nothing left to clean up", |r| {
                ours(r, RequestKind::Cleanup)
            });
        }
        Ok(())
    }

    fn request(
        &self,
        event: &Event,
        task: &str,
        kind: RequestKind,
        ask: &str,
        close_when: &str,
    ) -> Request {
        Request {
            id: event.id.clone(),
            task: task.into(),
            kind,
            ask: ask.into(),
            close_when: close_when.into(),
            pane: None,
            criterion: None,
            automatic: true,
            opened: event.ts.clone(),
            resolved: None,
        }
    }

    fn close(&mut self, event: &Event, why: &str, which: impl Fn(&Request) -> bool) {
        for request in &mut self.requests {
            if request.resolved.is_none() && which(request) {
                request.resolved = Some(Resolution {
                    by: event.by,
                    ts: event.ts.clone(),
                    resolution: why.into(),
                });
            }
        }
    }

    pub fn open_requests(&self) -> Vec<Request> {
        let open = || self.requests.iter().filter(|r| r.resolved.is_none());
        let waiting = |task: &str| {
            open().any(|r| r.automatic && r.kind == RequestKind::Answer && r.task == task)
        };
        let mut listed: Vec<Request> = open()
            .filter(|r| r.automatic || r.kind != RequestKind::Answer || !waiting(&r.task))
            .cloned()
            .collect();
        for request in &mut listed {
            if request.automatic && request.kind == RequestKind::Answer {
                let written = open().rfind(|r| {
                    !r.automatic && r.kind == RequestKind::Answer && r.task == request.task
                });
                if let Some(written) = written {
                    request.ask = written.ask.clone();
                }
            }
        }
        listed.sort_by_key(|r| r.kind as u8);
        listed
    }
}

#[cfg(test)]
#[path = "fold_tests.rs"]
mod tests;
