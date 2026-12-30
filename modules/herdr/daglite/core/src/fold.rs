use std::collections::BTreeMap;

use chrono::NaiveDate;
use serde::Serialize;

use crate::event::*;

#[derive(Debug, Serialize)]
pub struct CriterionState {
    pub id: String,
    pub text: String,
    pub check: Option<String>,
    pub human: bool,
    pub verdict: Option<Verdict>,
}

#[derive(Debug, Serialize)]
pub struct Issue {
    pub title: String,
    pub description: Option<String>,
    pub requested_by: Requester,
    pub completion_criteria: Vec<CriterionState>,
    pub parent: Option<String>,
    pub blocked_by: Vec<String>,
    pub assignee: Option<AgentRef>,
    pub worktree_path: Option<String>,
    pub priority: Priority,
    pub due_date: Option<String>,
    pub links: Links,
    pub started: bool,
    pub closed: bool,
    pub pr_state: Option<PrState>,
    pub worktree_present: Option<bool>,
    pub panes: BTreeMap<String, AgentStatus>,
    pub sessions: Vec<AgentRef>,
    pub acked: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum IssueState {
    Todo,
    InProgress,
    WaitingHuman,
    Review,
    Done,
    Stale,
}

#[derive(Debug, Serialize)]
pub struct Attempt {
    pub issue: String,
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
    pub issue: String,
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
    pub issue: String,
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
    pub issues: BTreeMap<String, Issue>,
    pub attempts: BTreeMap<String, Attempt>,
    pub hypotheses: BTreeMap<String, Hypothesis>,
    pub verifications: BTreeMap<String, Verification>,
    pub asks: BTreeMap<String, Ask>,
    pub coordinator_notified: Vec<String>,
}

pub fn word(value: impl Serialize) -> String {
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

fn criterion_issue(id: &str) -> &str {
    id.split_once('#').map_or(id, |(issue, _)| issue)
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

    fn issue(&self, id: &str) -> Result<&Issue, String> {
        self.issues.get(id).ok_or(format!("unknown issue {id}"))
    }

    fn issue_mut(&mut self, id: &str) -> Result<&mut Issue, String> {
        self.issues.get_mut(id).ok_or(format!("unknown issue {id}"))
    }

    fn reaches(&self, from: &str, to: &str, next: fn(&Issue) -> Vec<&str>) -> bool {
        let mut seen = vec![];
        let mut queue = vec![from];
        while let Some(id) = queue.pop() {
            if id == to {
                return true;
            }
            if seen.contains(&id) {
                continue;
            }
            seen.push(id);
            queue.extend(self.issues.get(id).map_or(vec![], next));
        }
        false
    }

    fn edit(&mut self, id: &str, fields: &IssueFields) -> Result<(), String> {
        if let Some(parent) = &fields.parent {
            self.issue(parent)?;
            if self.reaches(parent, id, |i| i.parent.as_deref().into_iter().collect()) {
                return Err(format!("parent {parent} would make {id} its own ancestor"));
            }
        }
        for blocker in fields.blocked_by.iter().flatten() {
            self.issue(blocker)?;
            if self.reaches(blocker, id, |i| {
                i.blocked_by.iter().map(String::as_str).collect()
            }) {
                return Err(format!("{blocker} blocking {id} would form a cycle"));
            }
        }
        let inherited = fields
            .parent
            .as_ref()
            .and_then(|p| self.issues[p].worktree_path.clone());
        let issue = self.issue_mut(id)?;
        let set = |old: &mut Option<String>, new: &Option<String>| {
            if new.is_some() {
                old.clone_from(new);
            }
        };
        if let Some(title) = &fields.title {
            issue.title.clone_from(title);
        }
        set(&mut issue.description, &fields.description);
        set(&mut issue.parent, &fields.parent);
        set(&mut issue.worktree_path, &fields.worktree_path);
        if issue.worktree_path.is_none() {
            issue.worktree_path = inherited;
        }
        set(&mut issue.due_date, &fields.due_date);
        if let Some(blocked_by) = &fields.blocked_by {
            issue.blocked_by.clone_from(blocked_by);
        }
        if let Some(assignee) = &fields.assignee {
            issue.assignee = Some(assignee.clone());
        }
        if let Some(priority) = fields.priority {
            issue.priority = priority;
        }
        let (old, new) = (&mut issue.links, &fields.links);
        set(&mut old.repo, &new.repo);
        set(&mut old.branch, &new.branch);
        set(&mut old.pr, &new.pr);
        set(&mut old.workspace, &new.workspace);
        Ok(())
    }

    pub fn apply(&mut self, event: &Event) -> Result<(), String> {
        match &event.body {
            Body::IssueCreated {
                requested_by,
                completion_criteria,
                fields,
            } => {
                let title = fields.title.clone().ok_or("an issue needs a title")?;
                if fields.parent.is_none() && completion_criteria.is_empty() {
                    return Err(
                        "an issue without a parent needs at least one completion criterion".into(),
                    );
                }
                let completion_criteria = completion_criteria
                    .iter()
                    .enumerate()
                    .map(|(n, c)| CriterionState {
                        id: format!("{}#{}", event.id, n + 1),
                        text: c.text.clone(),
                        check: c.check.clone(),
                        human: c.human,
                        verdict: None,
                    })
                    .collect();
                let issue = Issue {
                    title,
                    description: None,
                    requested_by: requested_by.clone(),
                    completion_criteria,
                    parent: None,
                    blocked_by: vec![],
                    assignee: None,
                    worktree_path: None,
                    priority: Priority::default(),
                    due_date: None,
                    links: Links::default(),
                    started: false,
                    closed: false,
                    pr_state: None,
                    worktree_present: None,
                    panes: BTreeMap::new(),
                    sessions: vec![],
                    acked: false,
                };
                self.issues.insert(event.id.clone(), issue);
                let edited = self.edit(&event.id, fields);
                if edited.is_err() {
                    self.issues.remove(&event.id);
                }
                edited?;
            }
            Body::IssueEdited { issue, fields } => self.edit(issue, fields)?,
            Body::IssueStarted { issue } => {
                let issue = self.issue_mut(issue)?;
                issue.started = true;
                issue.closed = false;
            }
            Body::IssueClosed { issue } => self.issue_mut(issue)?.closed = true,
            Body::HypothesisStated { attempt, statement } => {
                let issue = self
                    .attempts
                    .get(attempt)
                    .ok_or(format!("unknown attempt {attempt}"))?
                    .issue
                    .clone();
                let hypothesis = Hypothesis {
                    issue,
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
                        self.issue_mut(criterion_issue(id))?
                            .completion_criteria
                            .iter_mut()
                            .find(|c| c.id == *id)
                            .ok_or(format!("unknown criterion {id}"))?
                            .verdict = Some(*verdict);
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
            Body::AskOpened { issue, ask } => {
                self.issue(issue)?;
                if ask.trim().is_empty() {
                    return Err("an ask must not be empty".into());
                }
                let ask = Ask {
                    issue: issue.clone(),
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
            Body::Acked { issue } => self.issue_mut(issue)?.acked = true,
            Body::AgentStatusObserved {
                issue,
                pane,
                agent,
                status,
            } => {
                self.issue_mut(issue)?.panes.insert(pane.clone(), *status);
                self.track_attempt(event, issue, pane, agent.as_deref(), *status);
            }
            Body::PrObserved { issue, state } => self.issue_mut(issue)?.pr_state = Some(*state),
            Body::WorktreeObserved { issue, present } => {
                self.issue_mut(issue)?.worktree_present = Some(*present)
            }
            Body::Nudged { attempt } => {
                self.attempts
                    .get_mut(attempt)
                    .ok_or(format!("unknown attempt {attempt}"))?
                    .nudged = true
            }
            Body::SessionAttached { issue, agent } => {
                let target = self.issue_mut(issue)?;
                if !target.sessions.contains(agent) {
                    target.sessions.push(agent.clone());
                }
            }
            Body::IssueApproved { issue, note } => {
                let target = self.issue_mut(issue)?;
                let has_explicit_human = target.completion_criteria.iter().any(|c| c.human);
                for c in &mut target.completion_criteria {
                    let is_manual = if has_explicit_human {
                        c.human
                    } else {
                        c.check.is_none()
                    };
                    if is_manual && c.verdict != Some(Verdict::Verified) {
                        c.verdict = Some(Verdict::Verified);
                    }
                }
                let answer = note.clone().unwrap_or_else(|| "approved".into());
                for ask in self.asks.values_mut() {
                    if ask.issue == *issue && ask.answer.is_none() {
                        ask.answer = Some(answer.clone());
                    }
                }
            }
            Body::CoordinatorNotified { event_id } => {
                if !self.coordinator_notified.contains(event_id) {
                    self.coordinator_notified.push(event_id.clone());
                }
            }
        }
        Ok(())
    }

    fn track_attempt(
        &mut self,
        event: &Event,
        issue: &str,
        pane: &str,
        agent: Option<&str>,
        status: AgentStatus,
    ) {
        let open = self
            .attempts
            .values_mut()
            .find(|a| a.issue == issue && a.pane == pane && a.ended.is_none());
        let busy = matches!(status, AgentStatus::Working | AgentStatus::Blocked);
        match open {
            Some(attempt) if !busy => {
                attempt.ended = Some(event.ts.clone());
                attempt.outcome = Some(format!("{status:?}").to_lowercase());
            }
            None if busy => {
                let sent_back = self.issues[issue]
                    .completion_criteria
                    .iter()
                    .any(|c| c.verdict == Some(Verdict::NotVerified));
                let cause = if !self.attempts.values().any(|a| a.issue == issue) {
                    Cause::New
                } else if sent_back {
                    Cause::SentBack
                } else {
                    Cause::Followup
                };
                let attempt = Attempt {
                    issue: issue.into(),
                    agent: agent.map(Into::into),
                    pane: pane.into(),
                    cause,
                    started: event.ts.clone(),
                    ended: None,
                    outcome: None,
                    nudged: false,
                };
                self.attempts.insert(event.id.clone(), attempt);
                if let Some(issue) = self.issues.get_mut(issue) {
                    issue.acked = false;
                }
            }
            _ => {}
        }
    }

    pub fn is_news(&self, body: &Body) -> bool {
        let known = |issue: &str| self.issues.get(issue);
        match body {
            Body::AgentStatusObserved {
                issue,
                pane,
                status,
                ..
            } => known(issue).is_none_or(|i| i.panes.get(pane) != Some(status)),
            Body::PrObserved { issue, state } => {
                known(issue).is_none_or(|i| i.pr_state != Some(*state))
            }
            Body::WorktreeObserved { issue, present } => {
                known(issue).is_none_or(|i| i.worktree_present != Some(*present))
            }
            Body::IssueStarted { issue } => known(issue).is_none_or(|i| !i.started || i.closed),
            Body::IssueClosed { issue } => known(issue).is_none_or(|i| !i.closed),
            Body::Acked { issue } => known(issue).is_none_or(|i| !i.acked),
            Body::Nudged { attempt } => self.attempts.get(attempt).is_none_or(|a| !a.nudged),
            Body::SessionAttached { issue, agent } => {
                known(issue).is_none_or(|i| !i.sessions.contains(agent))
            }
            Body::CoordinatorNotified { event_id } => {
                !self.coordinator_notified.contains(event_id)
            }
            _ => true,
        }
    }

    pub fn nudge(&self, issue: &str, pane: &str) -> Option<(&str, Vec<&CriterionState>)> {
        let found = self.issues.get(issue)?;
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
            .find(|(_, a)| a.issue == issue && a.pane == pane)?;
        let unverified: Vec<_> = found
            .completion_criteria
            .iter()
            .filter(|c| !c.human && c.verdict.is_none())
            .collect();
        (last.ended.is_some() && !unverified.is_empty()).then_some((attempt.as_str(), unverified))
    }

    pub fn issue_for(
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
        self.issues
            .iter()
            .rev()
            .find(|(_, issue)| linked(&issue.links))
            .map(|(id, _)| id.as_str())
    }

    fn root(&self, id: &str) -> &Issue {
        let issue = &self.issues[id];
        issue.parent.as_deref().map_or(issue, |p| self.root(p))
    }

    pub fn issue_state(&self, id: &str) -> IssueState {
        let issue = &self.issues[id];
        let pane = |s: AgentStatus| issue.panes.values().any(|p| *p == s);
        let criteria = |v: Verdict| {
            issue
                .completion_criteria
                .iter()
                .map(move |c| c.verdict == Some(v))
        };
        let pr_landed = match (&issue.links.pr, issue.pr_state) {
            (None, None) => true,
            (_, state) => state == Some(PrState::Merged),
        };
        let open_ask = self
            .asks
            .values()
            .any(|a| a.issue == id && a.answer.is_none());
        let pending_human_gate = !pane(AgentStatus::Working)
            && issue
                .completion_criteria
                .iter()
                .any(|c| c.human && c.verdict != Some(Verdict::Verified))
            && issue
                .completion_criteria
                .iter()
                .filter(|c| !c.human)
                .all(|c| c.verdict == Some(Verdict::Verified));
        let root = self.root(id);
        let gone = root.worktree_present == Some(false)
            && root.panes.values().all(|p| *p == AgentStatus::Unknown);
        let blocked = issue
            .blocked_by
            .iter()
            .any(|b| self.issue_state(b) != IssueState::Done);
        if issue.closed
            || (issue.parent.is_none() && criteria(Verdict::Verified).all(|v| v) && pr_landed)
        {
            IssueState::Done
        } else if pane(AgentStatus::Blocked)
            || open_ask
            || pending_human_gate
            || criteria(Verdict::Inconclusive).any(|v| v)
        {
            IssueState::WaitingHuman
        } else if issue.pr_state == Some(PrState::Open) {
            IssueState::Review
        } else if gone {
            IssueState::Stale
        } else if pane(AgentStatus::Working) || issue.started {
            IssueState::InProgress
        } else if issue.parent.is_some() || issue.assignee.is_none() || blocked {
            IssueState::Todo
        } else {
            IssueState::InProgress
        }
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

    fn children(&self, issue_id: &str) -> Vec<&str> {
        self.issues
            .iter()
            .filter(|(_, c)| c.parent.as_deref() == Some(issue_id))
            .map(|(id, _)| id.as_str())
            .collect()
    }

    pub fn is_unblocked(&self, id: &str) -> bool {
        self.issues.get(id).is_some_and(|issue| {
            issue
                .blocked_by
                .iter()
                .all(|b| self.issue_state(b) == IssueState::Done)
        })
    }

    pub fn ready_issues(&self) -> Vec<&str> {
        let mut ready: Vec<(&str, Priority)> = self
            .issues
            .iter()
            .filter(|(id, issue)| {
                self.issue_state(id) == IssueState::Todo
                    && !issue.started
                    && !issue.closed
                    && self.is_unblocked(id)
            })
            .map(|(id, issue)| (id.as_str(), issue.priority))
            .collect();
        ready.sort_by_key(|(_, p)| *p as u8);
        ready.into_iter().map(|(id, _)| id).collect()
    }

    pub fn progress(&self, issue_id: &str) -> Option<(usize, usize)> {
        let children = self.children(issue_id);
        let done = children
            .iter()
            .filter(|c| self.issue_state(c) == IssueState::Done)
            .count();
        (!children.is_empty()).then_some((done, children.len()))
    }

    pub fn nodes(&self, today: NaiveDate) -> Vec<Node> {
        let mut nodes = vec![];
        for (id, _) in self.issues.iter().filter(|(_, i)| i.parent.is_none()) {
            self.issue_nodes(id, 0, today, &mut nodes);
        }
        nodes
    }

    fn issue_nodes(&self, issue_id: &str, depth: usize, today: NaiveDate, nodes: &mut Vec<Node>) {
        let issue = &self.issues[issue_id];
        let state = self.issue_state(issue_id);
        let children = self.children(issue_id);
        let mut label = issue.title.clone();
        if let Some((done, total)) = self.progress(issue_id) {
            label.push_str(&format!("  progress:{done}/{total}"));
        }
        let overdue = state != IssueState::Done
            && issue
                .due_date
                .as_deref()
                .and_then(|d| NaiveDate::parse_from_str(d, "%Y-%m-%d").ok())
                .is_some_and(|due| due < today);
        let mut attrs = vec![
            "type:issue".into(),
            format!("state:{}", word(state)),
            format!("pr:{}", issue.pr_state.map_or("none".into(), word)),
            format!("priority:{}", word(issue.priority)),
        ];
        attrs.extend(overdue.then(|| "overdue".into()));
        attrs.extend(issue.acked.then(|| "acked".into()));
        let mut line = node(issue_id, issue.parent.as_deref(), depth, label, attrs);
        line.refs = issue
            .blocked_by
            .iter()
            .map(|b| self.issues[b].title.clone())
            .collect();
        nodes.push(line);
        let depth = depth + 1;
        for (id, ask) in self.asks.iter().filter(|(_, a)| a.issue == issue_id) {
            let state = if ask.answer.is_some() {
                "closed"
            } else {
                "open"
            };
            let label = match &ask.answer {
                Some(answer) => format!("{} -> {answer}", ask.ask),
                None => ask.ask.clone(),
            };
            let attrs = vec!["type:ask".into(), state.into()];
            nodes.push(node(id, Some(issue_id), depth, label, attrs));
        }
        for criterion in &issue.completion_criteria {
            let verdict = criterion.verdict.map_or("none".into(), word);
            let mut attrs = vec!["type:criterion".into(), format!("verdict:{verdict}")];
            if criterion.human {
                attrs.push("gate:human".into());
            }
            let label = criterion.text.clone();
            nodes.push(node(&criterion.id, Some(issue_id), depth, label, attrs));
            nodes.extend(self.verification_nodes(&criterion.id, depth + 1));
        }
        for (id, attempt) in self.attempts.iter().filter(|(_, a)| a.issue == issue_id) {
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
            nodes.push(node(id, Some(issue_id), depth, label, attrs));
            for (hid, h) in self.hypotheses.iter().filter(|(_, h)| h.attempt == *id) {
                let attrs = vec![
                    "type:hypothesis".into(),
                    format!("hypothesis:{}", word(h.status)),
                ];
                nodes.push(node(hid, Some(id), depth + 1, h.statement.clone(), attrs));
                nodes.extend(self.verification_nodes(hid, depth + 2));
            }
        }
        for child in children {
            self.issue_nodes(child, depth, today, nodes);
        }
    }
}

#[cfg(test)]
#[path = "fold_tests.rs"]
mod tests;
