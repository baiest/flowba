use flowba::domain::{
    AttentionKind, EventKind, Origin, SessionId, SessionStatus, project_name_from_cwd,
};

#[test]
fn session_id_rejects_blank_values() {
    assert!(SessionId::new("").is_err());
    assert!(SessionId::new("   ").is_err());
    assert_eq!(SessionId::new("abc-123").unwrap().as_str(), "abc-123");
}

#[test]
fn project_name_is_last_path_component() {
    assert_eq!(project_name_from_cwd(r"C:\dev\loyall\api"), "api");
    assert_eq!(project_name_from_cwd(r"C:\dev\loyall\api\"), "api");
    assert_eq!(project_name_from_cwd("/home/dev/flowba/"), "flowba");
    assert_eq!(project_name_from_cwd("C:\\"), "C:");
    assert_eq!(project_name_from_cwd(""), "(sin proyecto)");
}

#[test]
fn status_transitions_follow_event_kinds() {
    use EventKind::*;
    use SessionStatus::*;
    let cases = [
        (SessionStarted, Some(Active)),
        (PromptSubmitted, Some(Active)),
        (ToolStarted, Some(Active)),
        (ToolFinished, Some(Active)),
        (ToolFailed, Some(Error)),
        (PermissionRequested, Some(Waiting)),
        (TurnStopped, Some(Waiting)),
        (SessionEnded, Some(Done)),
        (Notification, None),
        (Other("Custom".into()), None),
    ];
    for (kind, expected) in cases {
        assert_eq!(SessionStatus::after(&kind), expected, "{kind:?}");
    }
}

#[test]
fn event_kind_round_trips_through_storage_text() {
    let kinds = [
        EventKind::SessionStarted,
        EventKind::SessionEnded,
        EventKind::PromptSubmitted,
        EventKind::ToolStarted,
        EventKind::ToolFinished,
        EventKind::ToolFailed,
        EventKind::PermissionRequested,
        EventKind::Notification,
        EventKind::TurnStopped,
        EventKind::Other("PreCompact".into()),
    ];
    for kind in kinds {
        assert_eq!(EventKind::parse(kind.as_str()), kind);
    }
}

#[test]
fn enums_round_trip_through_storage_text() {
    for o in [Origin::Observed, Origin::Declared] {
        assert_eq!(Origin::parse(o.as_str()), Some(o));
    }
    for s in [
        SessionStatus::Active,
        SessionStatus::Waiting,
        SessionStatus::Error,
        SessionStatus::Done,
    ] {
        assert_eq!(SessionStatus::parse(s.as_str()), Some(s));
    }
    for k in [
        AttentionKind::Permission,
        AttentionKind::Input,
        AttentionKind::Blocked,
    ] {
        assert_eq!(AttentionKind::parse(k.as_str()), Some(k));
    }
    assert_eq!(Origin::parse("nope"), None);
}
