use super::*;

fn today() -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, 12, 30).unwrap()
}

struct Log {
    events: Vec<Event>,
}

impl Log {
    fn add(&mut self, by: By, body: Body) -> String {
        let id = format!("e{:03}", self.events.len());
        self.events.push(Event {
            id: id.clone(),
            ts: id.clone(),
            by,
            body,
        });
        self.state();
        id
    }

    fn state(&self) -> State {
        State::fold(&self.events).unwrap()
    }

    fn node(&self, id: &str) -> Node {
        let nodes = self.state().nodes(today());
        nodes.into_iter().find(|n| n.id == id).unwrap()
    }

    fn attrs(&self, id: &str) -> Vec<String> {
        self.node(id).attrs
    }

    fn state_of(&self, id: &str) -> String {
        let attrs = self.attrs(id);
        attrs.into_iter().find(|a| a.starts_with("state:")).unwrap()
    }

    fn human(&self) -> Vec<String> {
        let human = crate::query::parse("@human").unwrap();
        let nodes = self.state().nodes(today());
        nodes
            .into_iter()
            .filter(|n| human.matches(&n.attrs))
            .map(|n| n.id)
            .collect()
    }

    fn issue(criteria: usize, links: Links) -> (Log, String) {
        let mut log = Log { events: vec![] };
        let issue = log.create(
            criteria,
            IssueFields {
                title: Some("t".into()),
                links,
                ..IssueFields::default()
            },
        );
        (log, issue)
    }

    fn create(&mut self, criteria: usize, fields: IssueFields) -> String {
        let completion_criteria = (0..criteria)
            .map(|n| Criterion {
                text: format!("c{n}"),
                check: None,
                        human: false,
            })
            .collect();
        self.add(
            By::Human,
            Body::IssueCreated {
                requested_by: Requester::Human,
                completion_criteria,
                fields,
            },
        )
    }

    fn sub(&mut self, parent: &str, title: &str) -> String {
        let fields = IssueFields {
            title: Some(title.into()),
            parent: Some(parent.into()),
            ..IssueFields::default()
        };
        self.create(0, fields)
    }

    fn edit(&mut self, issue: &str, fields: IssueFields) {
        let issue = issue.into();
        self.add(By::Human, Body::IssueEdited { issue, fields });
    }

    fn assign(&mut self, issue: &str) {
        let assignee = AgentRef {
            harness: "claude".into(),
            model: None,
            session: None,
        };
        let fields = IssueFields {
            assignee: Some(assignee),
            ..IssueFields::default()
        };
        self.edit(issue, fields);
    }

    fn status(&mut self, issue: &str, status: AgentStatus) {
        let (issue, pane) = (issue.into(), "p1".into());
        self.add(
            By::Ingest,
            Body::AgentStatusObserved {
                issue,
                pane,
                agent: None,
                status,
            },
        );
    }

    fn verify(&mut self, issue: &str, n: usize, verdict: Verdict) {
        self.add(
            By::Agent,
            Body::VerificationRecorded {
                target: Target::Criterion(format!("{issue}#{n}")),
                method: "cargo test".into(),
                evidence: "log.txt".into(),
                tier: Tier::Verified,
                verdict,
                reason: (verdict == Verdict::Inconclusive).then(|| "needs sudo".into()),
            },
        );
    }

    fn pr(&mut self, issue: &str, state: PrState) {
        let issue = issue.into();
        self.add(By::Ingest, Body::PrObserved { issue, state });
    }

    fn worktree(&mut self, issue: &str, present: bool) {
        let issue = issue.into();
        self.add(By::Ingest, Body::WorktreeObserved { issue, present });
    }
}

#[test]
fn attempts_and_verdicts_are_appended_not_overwritten() {
    let (mut log, issue) = Log::issue(1, Links::default());
    log.status(&issue, AgentStatus::Working);
    log.status(&issue, AgentStatus::Blocked);
    log.status(&issue, AgentStatus::Idle);
    log.status(&issue, AgentStatus::Working);
    log.verify(&issue, 1, Verdict::NotVerified);
    log.verify(&issue, 1, Verdict::Verified);
    let state = log.state();
    assert_eq!(state.attempts.len(), 2);
    assert_eq!(state.verifications.len(), 2);
    assert_eq!(
        state.issues[&issue].completion_criteria[0].verdict,
        Some(Verdict::Verified)
    );
}

#[test]
fn a_root_issue_goes_from_todo_through_review_to_done() {
    let (mut log, issue) = Log::issue(2, Links::default());
    assert_eq!(log.state_of(&issue), "state:todo");
    log.assign(&issue);
    assert_eq!(log.state_of(&issue), "state:in_progress");
    log.status(&issue, AgentStatus::Working);
    assert_eq!(log.state_of(&issue), "state:in_progress");
    log.pr(&issue, PrState::Open);
    assert_eq!(log.state_of(&issue), "state:review");
    log.verify(&issue, 1, Verdict::Verified);
    log.verify(&issue, 2, Verdict::Verified);
    assert_eq!(log.state_of(&issue), "state:review");
    log.pr(&issue, PrState::Merged);
    assert_eq!(log.state_of(&issue), "state:done");
    log.verify(&issue, 1, Verdict::NotVerified);
    assert_eq!(log.state_of(&issue), "state:in_progress");
}

#[test]
fn an_issue_without_a_pr_is_done_once_every_criterion_is_verified() {
    let (mut log, issue) = Log::issue(2, Links::default());
    log.verify(&issue, 1, Verdict::Verified);
    assert_eq!(log.state_of(&issue), "state:todo");
    log.verify(&issue, 2, Verdict::Verified);
    assert_eq!(log.state_of(&issue), "state:done");
}

#[test]
fn an_unfinished_blocker_keeps_an_assigned_issue_todo() {
    let (mut log, blocker) = Log::issue(1, Links::default());
    let issue = log.create(
        1,
        IssueFields {
            title: Some("later".into()),
            blocked_by: Some(vec![blocker.clone()]),
            ..IssueFields::default()
        },
    );
    log.assign(&issue);
    assert_eq!(log.state_of(&issue), "state:todo");
    log.verify(&blocker, 1, Verdict::Verified);
    assert_eq!(log.state_of(&issue), "state:in_progress");
}

#[test]
fn a_blocked_agent_an_open_ask_or_an_inconclusive_verdict_waits_on_the_human() {
    let (mut log, issue) = Log::issue(1, Links::default());
    log.assign(&issue);
    log.status(&issue, AgentStatus::Blocked);
    assert_eq!(log.state_of(&issue), "state:waiting_human");
    assert_eq!(log.human(), [issue.as_str()]);
    log.status(&issue, AgentStatus::Working);
    assert_eq!(log.human(), Vec::<String>::new());

    let ask = log.add(
        By::Agent,
        Body::AskOpened {
            issue: issue.clone(),
            ask: "which port?".into(),
        },
    );
    assert_eq!(log.attrs(&ask), ["type:ask", "open"]);
    assert_eq!(log.human(), [issue.as_str()]);
    log.add(
        By::Human,
        Body::AskAnswered {
            ask: ask.clone(),
            answer: "8080".into(),
        },
    );
    assert_eq!(log.attrs(&ask), ["type:ask", "closed"]);
    assert_eq!(log.human(), Vec::<String>::new());

    log.verify(&issue, 1, Verdict::Inconclusive);
    assert_eq!(log.attrs(&format!("{issue}#1"))[1], "verdict:inconclusive");
    assert_eq!(log.human(), [issue.as_str()]);
    log.verify(&issue, 1, Verdict::NotVerified);
    assert_eq!(log.human(), Vec::<String>::new());
}

#[test]
fn an_ack_hides_a_waiting_issue_until_the_next_attempt_starts() {
    let (mut log, issue) = Log::issue(1, Links::default());
    log.status(&issue, AgentStatus::Blocked);
    log.add(
        By::Human,
        Body::Acked {
            issue: issue.clone(),
        },
    );
    assert!(log.attrs(&issue).contains(&"acked".into()));
    assert_eq!(log.human(), Vec::<String>::new());
    log.status(&issue, AgentStatus::Idle);
    log.status(&issue, AgentStatus::Blocked);
    assert!(!log.attrs(&issue).contains(&"acked".into()));
    assert_eq!(log.human(), [issue.as_str()]);
}

#[test]
fn an_unfinished_issue_whose_worktree_and_agent_are_gone_is_stale() {
    let (mut log, issue) = Log::issue(1, Links::default());
    log.assign(&issue);
    log.worktree(&issue, true);
    log.status(&issue, AgentStatus::Idle);
    let sub = log.sub(&issue, "step");
    log.add(By::Agent, Body::IssueStarted { issue: sub.clone() });
    log.worktree(&issue, false);
    assert_eq!(log.state_of(&issue), "state:in_progress");
    log.status(&issue, AgentStatus::Unknown);
    assert_eq!(log.state_of(&issue), "state:stale");
    assert_eq!(log.state_of(&sub), "state:stale");
    log.verify(&issue, 1, Verdict::Verified);
    assert_eq!(log.state_of(&issue), "state:done");
}

#[test]
fn a_sub_issue_is_todo_until_started_and_done_once_closed() {
    let (mut log, issue) = Log::issue(1, Links::default());
    let first = log.sub(&issue, "first");
    let second = log.sub(&issue, "second");
    assert_eq!(log.state_of(&first), "state:todo");
    assert!(log.node(&issue).label.ends_with("progress:0/2"));
    log.add(
        By::Agent,
        Body::IssueStarted {
            issue: first.clone(),
        },
    );
    assert_eq!(log.state_of(&first), "state:in_progress");
    log.add(
        By::Agent,
        Body::IssueClosed {
            issue: first.clone(),
        },
    );
    assert_eq!(log.state_of(&first), "state:done");
    assert_eq!(log.state_of(&second), "state:todo");
    assert_eq!(log.node(&issue).label, "t  progress:1/2");
}

#[test]
fn a_sub_issue_inherits_the_worktree_path_of_its_parent() {
    let (mut log, issue) = Log::issue(1, Links::default());
    log.edit(
        &issue,
        IssueFields {
            worktree_path: Some("/w/feat".into()),
            ..IssueFields::default()
        },
    );
    let inherited = log.sub(&issue, "step");
    let own = log.create(
        0,
        IssueFields {
            title: Some("own".into()),
            parent: Some(issue.clone()),
            worktree_path: Some("/w/other".into()),
            ..IssueFields::default()
        },
    );
    let state = log.state();
    assert_eq!(
        state.issues[&inherited].worktree_path.as_deref(),
        Some("/w/feat")
    );
    assert_eq!(
        state.issues[&own].worktree_path.as_deref(),
        Some("/w/other")
    );
}

#[test]
fn an_issue_cannot_become_its_own_ancestor_or_blocker() {
    let (mut log, issue) = Log::issue(1, Links::default());
    let sub = log.sub(&issue, "step");
    let mut events = log.events.clone();
    let edit = |issue: &str, fields| Event {
        id: "x".into(),
        ts: "x".into(),
        by: By::Human,
        body: Body::IssueEdited {
            issue: issue.into(),
            fields,
        },
    };
    events.push(edit(
        &issue,
        IssueFields {
            parent: Some(sub.clone()),
            ..IssueFields::default()
        },
    ));
    assert!(State::fold(&events).is_err());
    log.edit(
        &sub,
        IssueFields {
            blocked_by: Some(vec![issue.clone()]),
            ..IssueFields::default()
        },
    );
    let mut events = log.events.clone();
    events.push(edit(
        &issue,
        IssueFields {
            blocked_by: Some(vec![sub.clone()]),
            ..IssueFields::default()
        },
    ));
    assert!(State::fold(&events).is_err());
}

#[test]
fn a_root_issue_needs_a_criterion_and_a_sub_issue_does_not() {
    let mut log = Log { events: vec![] };
    let fields = IssueFields {
        title: Some("t".into()),
        ..IssueFields::default()
    };
    log.events.push(Event {
        id: "x".into(),
        ts: "x".into(),
        by: By::Human,
        body: Body::IssueCreated {
            requested_by: Requester::Human,
            completion_criteria: vec![],
            fields,
        },
    });
    assert!(State::fold(&log.events).is_err());
}

#[test]
fn an_unfinished_issue_past_its_due_date_is_overdue() {
    for (due, overdue) in [("2026-12-29", true), ("2026-12-30", false)] {
        let (mut log, issue) = Log::issue(1, Links::default());
        log.edit(
            &issue,
            IssueFields {
                due_date: Some(due.into()),
                priority: Some(Priority::P0),
                ..IssueFields::default()
            },
        );
        let attrs = log.attrs(&issue);
        assert!(attrs.contains(&"priority:p0".into()));
        assert_eq!(attrs.contains(&"overdue".into()), overdue, "{due}");
        log.verify(&issue, 1, Verdict::Verified);
        assert!(!log.attrs(&issue).contains(&"overdue".into()));
    }
}

#[test]
fn nodes_form_the_issue_tree_with_titles_and_blocker_refs() {
    let (mut log, issue) = Log::issue(1, Links::default());
    let later = log.create(
        1,
        IssueFields {
            title: Some("later".into()),
            blocked_by: Some(vec![issue.clone()]),
            ..IssueFields::default()
        },
    );
    let sub = log.sub(&issue, "step");
    log.status(&issue, AgentStatus::Working);
    let attempt = log.state().attempts.into_keys().next().unwrap();
    let hypothesis = log.add(
        By::Agent,
        Body::HypothesisStated {
            attempt: attempt.clone(),
            statement: "h".into(),
        },
    );
    let nodes = log.state().nodes(today());
    let shape: Vec<_> = nodes
        .iter()
        .map(|n| (n.id.as_str(), n.parent.as_deref(), n.depth))
        .collect();
    let criterion = format!("{issue}#1");
    let later_criterion = format!("{later}#1");
    assert_eq!(
        shape,
        [
            (issue.as_str(), None, 0),
            (criterion.as_str(), Some(issue.as_str()), 1),
            (attempt.as_str(), Some(issue.as_str()), 1),
            (hypothesis.as_str(), Some(attempt.as_str()), 2),
            (sub.as_str(), Some(issue.as_str()), 1),
            (later.as_str(), None, 0),
            (later_criterion.as_str(), Some(later.as_str()), 1),
        ]
    );
    assert_eq!(nodes[5].refs, ["t"]);
}

#[test]
fn attempts_are_derived_from_status_with_their_cause_and_outcome() {
    let (mut log, issue) = Log::issue(1, Links::default());
    log.status(&issue, AgentStatus::Working);
    log.status(&issue, AgentStatus::Blocked);
    log.status(&issue, AgentStatus::Done);
    log.verify(&issue, 1, Verdict::NotVerified);
    log.status(&issue, AgentStatus::Working);
    let attempts: Vec<_> = log.state().attempts.into_values().collect();
    assert_eq!(attempts.len(), 2);
    assert_eq!(attempts[0].cause, Cause::New);
    assert_eq!(attempts[0].outcome.as_deref(), Some("done"));
    assert_eq!(attempts[1].cause, Cause::SentBack);
    assert_eq!(attempts[1].ended, None);
}

#[test]
fn a_branch_link_is_matched_before_a_reusable_workspace_id() {
    let links = |branch: &str, workspace: &str| Links {
        repo: Some("/r/.git".into()),
        branch: Some(branch.into()),
        workspace: Some(workspace.into()),
        pr: None,
    };
    let (log, issue) = Log::issue(1, links("feat", "w1"));
    let state = log.state();
    let found = |repo, branch, ws| state.issue_for(Some(repo), Some(branch), Some(ws));
    assert_eq!(found("/r/.git", "feat", "w9"), Some(issue.as_str()));
    assert_eq!(found("/r/.git", "other", "w1"), None);
    assert_eq!(found("/other/.git", "feat", "w1"), None);
}
