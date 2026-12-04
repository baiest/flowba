//! A session's step list, as Claude publishes it with its different tools.

mod common;

use flowba::application::normalize::normalize;
use flowba::application::plan::{Plan, StepStatus, is_plan_tool};
use flowba::application::timeline::Timeline;
use flowba::domain::{Event, EventId};
use serde_json::{Value, json};

const T0: i64 = 1_764_758_400_000;

fn statuses(plan: &Plan) -> Vec<(&str, StepStatus)> {
    plan.steps
        .iter()
        .map(|s| (s.text.as_str(), s.status))
        .collect()
}

#[test]
fn todo_write_replaces_the_whole_list() {
    let mut plan = Plan::default();
    let input = json!({"todos": [
        {"content": "Leer código", "status": "completed", "activeForm": "Leyendo"},
        {"content": "Escribir test", "status": "in_progress", "activeForm": "Escribiendo"},
        {"content": "Abrir PR", "status": "pending", "activeForm": "Abriendo"},
    ]});
    assert!(plan.apply("TodoWrite", &input, None));
    assert_eq!(
        statuses(&plan),
        [
            ("Leer código", StepStatus::Done),
            ("Escribir test", StepStatus::Active),
            ("Abrir PR", StepStatus::Pending),
        ]
    );
    assert_eq!(plan.done(), 1);
    assert!(
        !plan.apply("TodoWrite", &input, None),
        "same list: no change"
    );
}

#[test]
fn task_tools_add_and_update_steps_by_id() {
    let mut plan = Plan::default();
    let created = |id: &str| json!({"task": {"id": id, "subject": "x"}});
    plan.apply(
        "TaskCreate",
        &json!({"subject": "Uno"}),
        Some(&created("1")),
    );
    plan.apply(
        "TaskCreate",
        &json!({"subject": "Dos"}),
        Some(&created("2")),
    );
    plan.apply(
        "TaskCreate",
        &json!({"subject": "Tres"}),
        Some(&created("3")),
    );
    plan.apply(
        "TaskUpdate",
        &json!({"taskId": "1", "status": "completed"}),
        None,
    );
    plan.apply(
        "TaskUpdate",
        &json!({"taskId": 2, "status": "in_progress", "subject": "Dos bis"}),
        None,
    );
    plan.apply(
        "TaskUpdate",
        &json!({"taskId": "3", "status": "deleted"}),
        None,
    );
    assert_eq!(
        statuses(&plan),
        [("Uno", StepStatus::Done), ("Dos bis", StepStatus::Active)]
    );
    assert!(
        !plan.apply(
            "TaskUpdate",
            &json!({"taskId": "9", "status": "completed"}),
            None
        ),
        "unknown id: nothing changes"
    );
}

#[test]
fn update_plan_items_advance_done_and_start() {
    let tool = "mcp__ccd_turn__update_plan";
    assert!(is_plan_tool(tool));
    assert!(!is_plan_tool("Bash"));
    let mut plan = Plan::default();
    plan.apply(
        tool,
        &json!({"items": [
            {"content": "A", "status": "in_progress"},
            {"content": "B", "status": "pending"},
            {"content": "C", "status": "pending"},
            {"content": "D", "status": "pending"},
        ], "scope": "first_task"}),
        None,
    );
    plan.apply(tool, &json!({"advance": true}), None);
    assert_eq!(
        statuses(&plan)[..2],
        [("A", StepStatus::Done), ("B", StepStatus::Active)]
    );
    plan.apply(tool, &json!({"done": [2, 3], "start": 4}), None);
    assert_eq!(
        statuses(&plan),
        [
            ("A", StepStatus::Done),
            ("B", StepStatus::Done),
            ("C", StepStatus::Done),
            ("D", StepStatus::Active),
        ]
    );
}

fn apply(timeline: &mut Timeline, id: i64, raw: &str) {
    timeline.apply(&Event {
        id: EventId(id),
        data: normalize(raw, T0 + id * 1_000).unwrap(),
    });
}

fn todo(content: &str, status: &str) -> Value {
    json!({"content": content, "status": status, "activeForm": content})
}

#[test]
fn the_timeline_keeps_each_sessions_plan_and_drops_it_after_a_new_request() {
    let mut timeline = Timeline::default();
    let todos = |a: &str, b: &str| json!({"todos": [todo("Uno", a), todo("Dos", b)]});
    apply(
        &mut timeline,
        1,
        &common::post_tool(
            "s",
            "t1",
            "TodoWrite",
            todos("completed", "in_progress"),
            json!({}),
        ),
    );
    let plan = timeline.plan(&common_sid("s")).expect("plan kept");
    assert_eq!(plan.done(), 1);
    assert!(timeline.plan(&common_sid("other")).is_none());

    // A new request while steps remain keeps them.
    apply(&mut timeline, 2, &common::prompt("s", "sigue"));
    assert!(timeline.plan(&common_sid("s")).is_some());

    // Once every step is done, the next request starts clean.
    apply(
        &mut timeline,
        3,
        &common::post_tool(
            "s",
            "t2",
            "TodoWrite",
            todos("completed", "completed"),
            json!({}),
        ),
    );
    apply(&mut timeline, 4, &common::prompt("s", "otra cosa"));
    assert!(timeline.plan(&common_sid("s")).is_none());
}

fn common_sid(s: &str) -> flowba::domain::SessionId {
    flowba::domain::SessionId::new(s).unwrap()
}

#[test]
fn a_call_both_the_hook_and_the_stream_report_counts_once() {
    // A session Flowba runs reports its plan tools in its own output and,
    // with the hook installed, through the hook too.
    let mut timeline = Timeline::default();
    let s = common_sid("s");
    let input = json!({"subject": "Uno"});
    let response = json!({"task": {"id": "1", "subject": "Uno"}});
    assert!(timeline.apply_plan_call(&s, Some("t1"), "TaskCreate", &input, Some(&response)));
    apply(
        &mut timeline,
        1,
        &common::post_tool("s", "t1", "TaskCreate", input.clone(), response.clone()),
    );
    assert_eq!(timeline.plan(&s).expect("plan").steps.len(), 1);

    // The other way round: the hook first, then the stream.
    let done = json!({"taskId": "1", "status": "completed"});
    apply(
        &mut timeline,
        2,
        &common::post_tool(
            "s",
            "t2",
            "TaskUpdate",
            done.clone(),
            json!({"success": true}),
        ),
    );
    assert!(!timeline.apply_plan_call(&s, Some("t2"), "TaskUpdate", &done, None));
    assert_eq!(timeline.plan(&s).unwrap().done(), 1);

    // Flowba sending the next request clears the finished plan.
    assert!(timeline.new_request(&s));
    assert!(timeline.plan(&s).is_none());
    assert!(!timeline.new_request(&s), "nothing left to clear");
}

#[test]
fn a_claude_desktop_plan_closes_its_step_when_the_turn_ends() {
    let tool = "mcp__ccd_turn__update_plan";
    let mut plan = Plan::default();
    plan.apply(
        tool,
        &json!({"items": [
            {"content": "A", "status": "completed"},
            {"content": "B", "status": "in_progress"},
            {"content": "C", "status": "pending"},
        ]}),
        None,
    );
    assert!(plan.turn_ended());
    assert_eq!(
        statuses(&plan),
        [
            ("A", StepStatus::Done),
            ("B", StepStatus::Done),
            ("C", StepStatus::Pending),
        ]
    );

    // TodoWrite says when a step is done; the end of a turn changes nothing.
    let mut todo_plan = Plan::default();
    todo_plan.apply(
        "TodoWrite",
        &json!({"todos": [todo("Uno", "in_progress")]}),
        None,
    );
    assert!(!todo_plan.turn_ended());
    assert_eq!(statuses(&todo_plan), [("Uno", StepStatus::Active)]);
}

#[test]
fn the_end_of_a_turn_reaches_the_timelines_plan() {
    let mut timeline = Timeline::default();
    let items = json!({"items": [
        {"content": "A", "status": "completed"},
        {"content": "B", "status": "in_progress"},
    ]});
    apply(
        &mut timeline,
        1,
        &common::post_tool("s", "t1", "mcp__ccd_turn__update_plan", items, json!({})),
    );
    apply(&mut timeline, 2, &common::stop("s"));
    let plan = timeline.plan(&common_sid("s")).expect("plan kept");
    assert_eq!(plan.done(), 2, "the step under way is checked off");
}
