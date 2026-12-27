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

    fn open(&self) -> Vec<RequestKind> {
        self.state()
            .open_requests()
            .iter()
            .map(|r| r.kind)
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
        self.add(By::Ingest, Body::AgentStatusObserved { task, pane, status });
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

    fn attempt(&mut self, task: &str) -> String {
        self.add(
            By::Ingest,
            Body::AttemptStarted {
                task: task.into(),
                agent: "claude".into(),
                pane: "p1".into(),
                session: "s".into(),
                cause: Cause::New,
            },
        )
    }

    fn ask(&mut self, task: &str, kind: RequestKind, ask: &str) -> String {
        self.add(
            By::Agent,
            Body::RequestOpened {
                task: task.into(),
                request_kind: kind,
                ask: ask.into(),
                close_when: "answered".into(),
            },
        )
    }
}

#[test]
fn attempts_and_verdicts_are_appended_not_overwritten() {
    let (mut log, task) = Log::task(1, Links::default());
    let first = log.attempt(&task);
    log.add(
        By::Ingest,
        Body::AttemptEnded {
            attempt: first,
            outcome: "failed".into(),
        },
    );
    log.attempt(&task);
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
fn answer_opens_on_blocked_shows_the_agent_question_and_closes_on_leaving() {
    let (mut log, task) = Log::task(1, Links::default());
    log.status(&task, AgentStatus::Blocked);
    assert_eq!(log.state().open_requests()[0].ask, "pane p1");
    log.ask(&task, RequestKind::Answer, "which port?");
    let open = log.state().open_requests();
    assert_eq!((open.len(), open[0].ask.as_str()), (1, "which port?"));
    log.status(&task, AgentStatus::Working);
    assert_eq!(log.open(), []);
}

#[test]
fn decide_opens_on_stop_and_closes_on_new_attempt_or_completion() {
    for stop in [AgentStatus::Idle, AgentStatus::Done] {
        let (mut log, task) = Log::task(1, Links::default());
        log.status(&task, AgentStatus::Working);
        log.status(&task, stop);
        assert_eq!(log.open(), [RequestKind::Decide]);
        log.attempt(&task);
        assert_eq!(log.open(), []);
        log.status(&task, AgentStatus::Working);
        log.status(&task, stop);
        log.verify(&task, 1, Verdict::Verified);
        assert_eq!(log.open(), []);
    }
}

#[test]
fn decide_stays_closed_when_dismissed_and_stays_shut_behind_other_requests() {
    let (mut log, task) = Log::task(1, Links::default());
    log.status(&task, AgentStatus::Idle);
    let request = log.state().open_requests()[0].id.clone();
    log.add(
        By::Human,
        Body::RequestResolved {
            request,
            resolution: "dropped".into(),
        },
    );
    log.status(&task, AgentStatus::Done);
    assert_eq!(log.open(), []);

    log.ask(&task, RequestKind::Review, "look");
    log.status(&task, AgentStatus::Working);
    log.status(&task, AgentStatus::Idle);
    assert_eq!(log.open(), [RequestKind::Review]);
}

#[test]
fn manual_opens_on_inconclusive_and_closes_on_a_conclusive_verdict() {
    for conclusive in [Verdict::Verified, Verdict::NotVerified] {
        let (mut log, task) = Log::task(2, Links::default());
        log.verify(&task, 1, Verdict::Inconclusive);
        log.verify(&task, 1, Verdict::Inconclusive);
        assert_eq!(log.open(), [RequestKind::Manual]);
        log.verify(&task, 2, conclusive);
        assert_eq!(log.open(), [RequestKind::Manual]);
        log.verify(&task, 1, conclusive);
        assert_eq!(log.open(), []);
    }
}

#[test]
fn cleanup_waits_for_completion_merge_and_worktree_and_closes_on_removal() {
    let links = Links {
        pr: Some("https://example/pr/1".into()),
        ..Links::default()
    };
    let (mut log, task) = Log::task(1, links);
    let present = |log: &mut Log, present| {
        let task = task.clone();
        log.add(By::Ingest, Body::WorktreeObserved { task, present });
    };
    present(&mut log, true);
    log.verify(&task, 1, Verdict::Verified);
    assert_eq!(log.open(), []);
    let state = PrState::Merged;
    log.add(
        By::Ingest,
        Body::PrObserved {
            task: task.clone(),
            state,
        },
    );
    assert_eq!(log.open(), [RequestKind::Cleanup]);
    present(&mut log, false);
    assert_eq!(log.open(), []);
}

#[test]
fn cleanup_needs_no_pr_when_none_is_linked() {
    let (mut log, task) = Log::task(1, Links::default());
    log.verify(&task, 1, Verdict::Verified);
    assert_eq!(log.open(), []);
    log.add(
        By::Ingest,
        Body::WorktreeObserved {
            task,
            present: true,
        },
    );
    assert_eq!(log.open(), [RequestKind::Cleanup]);
}

#[test]
fn open_requests_are_listed_by_priority() {
    let (mut log, task) = Log::task(1, Links::default());
    log.ask(&task, RequestKind::Cleanup, "c");
    log.ask(&task, RequestKind::Review, "r");
    log.verify(&task, 1, Verdict::Inconclusive);
    log.ask(&task, RequestKind::Decide, "d");
    log.status(&task, AgentStatus::Blocked);
    use RequestKind::*;
    assert_eq!(log.open(), [Answer, Decide, Manual, Review, Cleanup]);
}
