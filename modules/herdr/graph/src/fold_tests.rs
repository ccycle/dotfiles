use super::*;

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

    fn attrs(&self, id: &str) -> Vec<String> {
        let nodes = self.state().nodes();
        nodes.into_iter().find(|n| n.id == id).unwrap().attrs
    }

    fn human(&self) -> Vec<String> {
        let human = crate::query::parse("@human").unwrap();
        let nodes = self.state().nodes();
        nodes
            .into_iter()
            .filter(|n| human.matches(&n.attrs))
            .map(|n| n.id)
            .collect()
    }

    fn task(criteria: usize, links: Links) -> (Log, String) {
        let mut log = Log { events: vec![] };
        let done_when = (0..criteria)
            .map(|n| Criterion {
                text: format!("c{n}"),
                check: None,
            })
            .collect();
        let task = log.add(
            By::Human,
            Body::TaskCreated {
                title: "t".into(),
                deps: vec![],
                done_when,
                links,
            },
        );
        (log, task)
    }

    fn status(&mut self, task: &str, status: AgentStatus) {
        let (task, pane) = (task.into(), "p1".into());
        self.add(
            By::Ingest,
            Body::AgentStatusObserved {
                task,
                pane,
                agent: None,
                status,
            },
        );
    }

    fn verify(&mut self, task: &str, n: usize, verdict: Verdict) {
        self.add(
            By::Agent,
            Body::VerificationRecorded {
                target: Target::Criterion(format!("{task}#{n}")),
                method: "cargo test".into(),
                evidence: "log.txt".into(),
                tier: Tier::Verified,
                verdict,
                reason: (verdict == Verdict::Inconclusive).then(|| "needs sudo".into()),
            },
        );
    }

    fn pr(&mut self, task: &str, state: PrState) {
        let task = task.into();
        self.add(By::Ingest, Body::PrObserved { task, state });
    }

    fn worktree(&mut self, task: &str, present: bool) {
        let task = task.into();
        self.add(By::Ingest, Body::WorktreeObserved { task, present });
    }
}

#[test]
fn attempts_and_verdicts_are_appended_not_overwritten() {
    let (mut log, task) = Log::task(1, Links::default());
    log.status(&task, AgentStatus::Working);
    log.status(&task, AgentStatus::Blocked);
    log.status(&task, AgentStatus::Idle);
    log.status(&task, AgentStatus::Working);
    log.verify(&task, 1, Verdict::NotVerified);
    log.verify(&task, 1, Verdict::Verified);
    let state = log.state();
    assert_eq!(state.attempts.len(), 2);
    assert_eq!(state.verifications.len(), 2);
    assert_eq!(
        state.tasks[&task].done_when[0].verdict,
        Some(Verdict::Verified)
    );
}

#[test]
fn complete_only_when_every_criterion_is_verified() {
    let (mut log, task) = Log::task(2, Links::default());
    log.verify(&task, 1, Verdict::Verified);
    assert!(!log.state().tasks[&task].complete);
    log.verify(&task, 2, Verdict::Verified);
    assert!(log.state().tasks[&task].complete);
    log.verify(&task, 1, Verdict::NotVerified);
    assert!(!log.state().tasks[&task].complete);
}

#[test]
fn answer_is_a_blocked_task() {
    let (mut log, task) = Log::task(1, Links::default());
    log.status(&task, AgentStatus::Blocked);
    assert!(log.attrs(&task).contains(&"status:blocked".into()));
    assert_eq!(log.human(), [task.as_str()]);
    log.status(&task, AgentStatus::Working);
    assert_eq!(log.human(), Vec::<String>::new());
}

#[test]
fn decide_is_a_resting_task_with_unverified_criteria() {
    for stop in [AgentStatus::Idle, AgentStatus::Done] {
        let (mut log, task) = Log::task(1, Links::default());
        assert_eq!(log.human(), Vec::<String>::new());
        log.status(&task, AgentStatus::Working);
        log.status(&task, stop);
        assert!(log.attrs(&task).contains(&"status:resting".into()));
        assert_eq!(log.human(), [task.as_str()]);
        log.verify(&task, 1, Verdict::Verified);
        assert!(log.attrs(&task).contains(&"criteria:verified".into()));
        assert_eq!(log.human(), Vec::<String>::new());
    }
}

#[test]
fn an_ack_hides_decide_until_the_next_attempt_starts() {
    let (mut log, task) = Log::task(1, Links::default());
    log.status(&task, AgentStatus::Idle);
    log.add(By::Human, Body::Acked { task: task.clone() });
    assert!(log.attrs(&task).contains(&"acked".into()));
    log.status(&task, AgentStatus::Done);
    assert_eq!(log.human(), Vec::<String>::new());
    log.status(&task, AgentStatus::Working);
    assert!(!log.attrs(&task).contains(&"acked".into()));
    log.status(&task, AgentStatus::Idle);
    assert_eq!(log.human(), [task.as_str()]);
}

#[test]
fn manual_is_an_inconclusive_criterion() {
    for conclusive in [Verdict::Verified, Verdict::NotVerified] {
        let (mut log, task) = Log::task(2, Links::default());
        let criterion = format!("{task}#1");
        log.verify(&task, 1, Verdict::Inconclusive);
        assert_eq!(log.attrs(&criterion)[1], "verdict:inconclusive");
        assert_eq!(log.attrs(&format!("{task}#2"))[1], "verdict:none");
        assert_eq!(log.human(), [criterion.as_str()]);
        log.verify(&task, 1, conclusive);
        assert_eq!(log.human(), Vec::<String>::new());
    }
}

#[test]
fn cleanup_is_a_complete_merged_task_whose_worktree_remains() {
    let (mut log, task) = Log::task(1, Links::default());
    log.worktree(&task, true);
    log.verify(&task, 1, Verdict::Verified);
    assert_eq!(log.human(), Vec::<String>::new());
    log.pr(&task, PrState::Merged);
    assert!(log.attrs(&task).contains(&"complete".into()));
    assert_eq!(log.human(), [task.as_str()]);
    log.worktree(&task, false);
    assert!(log.attrs(&task).contains(&"worktree:absent".into()));
    assert_eq!(log.human(), Vec::<String>::new());
}

#[test]
fn an_ask_is_open_until_answered() {
    let (mut log, task) = Log::task(1, Links::default());
    let ask = log.add(
        By::Agent,
        Body::AskOpened {
            task: task.clone(),
            ask: "which port?".into(),
        },
    );
    assert_eq!(log.attrs(&ask), ["type:ask", "open"]);
    assert_eq!(log.human(), [ask.as_str()]);
    let answered = || Body::AskAnswered {
        ask: ask.clone(),
        answer: "8080".into(),
    };
    log.add(By::Human, answered());
    assert_eq!(log.attrs(&ask), ["type:ask", "closed"]);
    assert_eq!(log.human(), Vec::<String>::new());
    let mut events = log.events.clone();
    events.push(Event {
        id: "again".into(),
        ts: "again".into(),
        by: By::Human,
        body: answered(),
    });
    assert!(State::fold(&events).is_err());
}

#[test]
fn nodes_form_the_task_dag_with_titles_and_dep_refs() {
    let (mut log, task) = Log::task(1, Links::default());
    let later = log.add(
        By::Human,
        Body::TaskCreated {
            title: "later".into(),
            deps: vec![task.clone()],
            done_when: vec![Criterion {
                text: "c".into(),
                check: None,
            }],
            links: Links::default(),
        },
    );
    log.status(&task, AgentStatus::Working);
    let attempt = log.state().attempts.into_keys().next().unwrap();
    let hypothesis = log.add(
        By::Agent,
        Body::HypothesisStated {
            attempt: attempt.clone(),
            statement: "h".into(),
        },
    );
    let nodes = log.state().nodes();
    let shape: Vec<_> = nodes
        .iter()
        .map(|n| (n.id.as_str(), n.parent.as_deref(), n.depth))
        .collect();
    let criterion = format!("{task}#1");
    let later_criterion = format!("{later}#1");
    assert_eq!(
        shape,
        [
            (task.as_str(), None, 0),
            (criterion.as_str(), Some(task.as_str()), 1),
            (attempt.as_str(), Some(task.as_str()), 1),
            (hypothesis.as_str(), Some(attempt.as_str()), 2),
            (later.as_str(), None, 0),
            (later_criterion.as_str(), Some(later.as_str()), 1),
        ]
    );
    assert_eq!(
        (nodes[0].label.as_str(), nodes[4].refs.as_slice()),
        ("t", &["t".to_string()][..])
    );
}

#[test]
fn attempts_are_derived_from_status_with_their_cause_and_outcome() {
    let (mut log, task) = Log::task(1, Links::default());
    log.status(&task, AgentStatus::Working);
    log.status(&task, AgentStatus::Blocked);
    log.status(&task, AgentStatus::Done);
    log.verify(&task, 1, Verdict::NotVerified);
    log.status(&task, AgentStatus::Working);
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
    let (log, task) = Log::task(1, links("feat", "w1"));
    let state = log.state();
    let found = |repo, branch, ws| state.task_for(Some(repo), Some(branch), Some(ws));
    assert_eq!(found("/r/.git", "feat", "w9"), Some(task.as_str()));
    assert_eq!(found("/r/.git", "other", "w1"), None);
    assert_eq!(found("/other/.git", "feat", "w1"), None);
}
