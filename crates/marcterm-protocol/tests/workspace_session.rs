use std::time::{Duration, UNIX_EPOCH};

use marcterm_protocol::WorkspaceSessionInfo;
use serde_json::json;

#[test]
fn older_session_metadata_has_no_known_age_or_projects() {
    let session: WorkspaceSessionInfo = serde_json::from_value(json!({
        "id": "s1", "name": "Work"
    }))
    .unwrap();
    assert_eq!(session.age_at(UNIX_EPOCH), None);
    assert!(session.projects.is_empty());
}

#[test]
fn session_timestamp_is_unix_seconds_and_future_sessions_have_zero_age() {
    let metadata = json!({ "id": "s1", "name": "Work", "saved_at": 100, "projects": ["repo"] });
    let session: WorkspaceSessionInfo = serde_json::from_value(metadata.clone()).unwrap();
    assert_eq!(serde_json::to_value(&session).unwrap(), metadata);
    assert_eq!(
        session.age_at(UNIX_EPOCH + Duration::from_secs(150)),
        Some(Duration::from_secs(50))
    );
    assert_eq!(session.age_at(UNIX_EPOCH), Some(Duration::ZERO));
}
