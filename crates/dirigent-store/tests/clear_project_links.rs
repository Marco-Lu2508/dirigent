//! Acceptance test for clearing project links in one statement (CV-15 follow-up): only sessions of the project lose
//! their link, the sessions themselves stay, and other projects are untouched.
#![allow(clippy::expect_used, clippy::unwrap_used)]

use dirigent_store::Store;
use dirigent_store::projects::NewProject;
use dirigent_types::{AgentId, ProjectId, SessionId, SessionInfo, SessionState};

fn session(id: &str, project: Option<&str>) -> SessionInfo {
    SessionInfo {
        id: SessionId::new(id),
        agent_id: AgentId::new("test-agent"),
        title: format!("Session {id}"),
        cwd: "/tmp/work".to_owned(),
        state: SessionState::Idle,
        created_at_ms: 1_000,
        updated_at_ms: 1_000,
        project_id: project.map(ProjectId::new),
        archived_at_ms: None,
        forked_from: None,
        activity: None,
        agent_session_id: None,
        profile: None,
    }
}

fn project(store: &Store, path: &str) -> String {
    let new = NewProject {
        path: path.to_owned(),
        name: format!("name of {path}"),
        color: None,
        default_agent: None,
        sort_order: 0,
    };
    store.add_project(&new, 10).expect("add project").id.as_str().to_owned()
}

#[test]
fn clear_project_links_unlinks_only_that_project() {
    let dir = tempfile::tempdir().expect("temp dir");
    let store = Store::open(&dir.path().join("dirigent.db")).expect("open store");
    // Sessions reference projects through a foreign key, so both projects must exist first.
    let pa = project(&store, "/work/a");
    let pb = project(&store, "/work/b");
    store.insert_session(&session("a1", Some(&pa))).expect("insert");
    store.insert_session(&session("a2", Some(&pa))).expect("insert");
    store.insert_session(&session("b1", Some(&pb))).expect("insert");
    store.insert_session(&session("n1", None)).expect("insert");

    let changed = store.clear_project_links(&ProjectId::new(&pa)).expect("clear");
    assert_eq!(changed, 2);

    let all = store.list_sessions().expect("list");
    let link = |id: &str| all.iter().find(|s| s.id.as_str() == id).expect("session kept").project_id.clone();
    assert_eq!(link("a1"), None);
    assert_eq!(link("a2"), None);
    assert_eq!(link("b1"), Some(ProjectId::new(&pb)));
    assert_eq!(link("n1"), None);

    assert_eq!(store.clear_project_links(&ProjectId::new(&pa)).expect("clear again"), 0);
}
