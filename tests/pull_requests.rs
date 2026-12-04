//! A session's pull requests: found from the links it printed, read from
//! `gh`'s JSON.

mod common;

use flowba::application::normalize::normalize;
use flowba::application::pull_requests::{
    Checks, MAX_PER_SESSION, PrState, Review, parse_pull_request, pr_urls, tidy,
};
use flowba::application::timeline::Timeline;
use flowba::domain::{Event, EventId, SessionId};
use serde_json::json;

#[test]
fn links_are_found_once_and_without_what_follows_the_number() {
    let text = "Opened https://github.com/baiest/flowba/pull/28\n\
        see https://github.com/baiest/flowba/pull/28/files and \
        (https://github.com/o-1/r.x/pull/7#discussion_r1), \
        not https://github.com/baiest/flowba/issues/3 nor https://github.com/x/pull/9 \
        nor https://github.com/a/b/pull/ nor http://github.com/a/b/pull/1";
    assert_eq!(
        pr_urls(text),
        [
            "https://github.com/baiest/flowba/pull/28",
            "https://github.com/o-1/r.x/pull/7",
        ]
    );
}

#[test]
fn gh_json_becomes_a_pull_request() {
    let v = json!({
        "number": 28, "title": "Cards agree", "url": "https://github.com/baiest/flowba/pull/28",
        "state": "OPEN", "isDraft": false, "mergeable": "CONFLICTING",
        "reviewDecision": "CHANGES_REQUESTED", "baseRefName": "develop",
        "statusCheckRollup": [
            {"__typename": "CheckRun", "status": "COMPLETED", "conclusion": "SUCCESS"},
            {"__typename": "CheckRun", "status": "COMPLETED", "conclusion": "SKIPPED"},
            {"__typename": "CheckRun", "status": "COMPLETED", "conclusion": "CANCELLED"},
            {"__typename": "CheckRun", "status": "IN_PROGRESS", "conclusion": ""},
            {"__typename": "StatusContext", "state": "PENDING"},
            {"__typename": "StatusContext", "state": "SUCCESS"}
        ]
    });
    let pr = parse_pull_request(&v).unwrap();
    assert_eq!(pr.number, 28);
    assert_eq!(pr.state, PrState::Open);
    assert!(pr.conflicts);
    assert_eq!(pr.review, Review::ChangesRequested);
    assert_eq!(pr.base, "develop");
    assert_eq!(
        pr.checks,
        Checks {
            passed: 3,
            failed: 1,
            pending: 2
        }
    );

    let draft = json!({"number": 1, "state": "OPEN", "isDraft": true});
    assert_eq!(parse_pull_request(&draft).unwrap().state, PrState::Draft);
    let merged = json!({"number": 2, "state": "MERGED", "isDraft": true});
    assert_eq!(parse_pull_request(&merged).unwrap().state, PrState::Merged);
    assert!(parse_pull_request(&json!({"title": "no number"})).is_none());
}

#[test]
fn newest_first_each_once_and_a_few() {
    let pr = |n: u64| {
        parse_pull_request(&json!({"number": n, "url": format!("u{n}"), "state": "OPEN"})).unwrap()
    };
    let list = tidy(vec![pr(3), pr(9), pr(3), pr(1), pr(7), pr(5), pr(8), pr(2)]);
    let numbers: Vec<u64> = list.iter().map(|p| p.number).collect();
    assert_eq!(numbers.len(), MAX_PER_SESSION);
    assert_eq!(numbers, [9, 8, 7, 5, 3]);
}

#[test]
fn the_timeline_keeps_the_links_each_session_printed() {
    let mut timeline = Timeline::default();
    let raw = common::post_bash(
        "s",
        "t1",
        "gh pr create --fill",
        "https://github.com/baiest/flowba/pull/29\n",
    );
    timeline.apply(&Event {
        id: EventId(1),
        data: normalize(&raw, 1_000).unwrap(),
    });
    let raw = common::stop_with_message("s", "Abrí https://github.com/baiest/flowba/pull/30");
    timeline.apply(&Event {
        id: EventId(2),
        data: normalize(&raw, 2_000).unwrap(),
    });
    let s = SessionId::new("s").unwrap();
    assert_eq!(
        timeline.pr_links(&s),
        [
            "https://github.com/baiest/flowba/pull/29",
            "https://github.com/baiest/flowba/pull/30",
        ]
    );
    assert!(
        timeline
            .pr_links(&SessionId::new("other").unwrap())
            .is_empty()
    );
    timeline.forget(&s);
    assert!(timeline.pr_links(&s).is_empty());
}
