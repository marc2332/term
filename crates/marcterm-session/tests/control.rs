use std::sync::{Arc, Barrier};

use marcterm_session::{CreateSession, Session, TerminalEvent, TerminalSize};

struct RunningSession(Arc<Session>);
impl Drop for RunningSession {
    fn drop(&mut self) {
        let _ = self.0.terminate();
    }
}

#[test]
fn duplicate_resizes_do_not_consume_replay_history() {
    let directory = tempfile::tempdir().unwrap();
    let session = RunningSession(
        Session::create(CreateSession {
            shell: None,
            cwd: Some(directory.path().into()),
            rows: 24,
            columns: 80,
        })
        .unwrap(),
    );
    let from = session.0.info().unwrap().next_sequence;
    for _ in 0..5000 {
        session.0.resize(TerminalSize::new(24, 80)).unwrap();
    }
    let (replay, _) = session.0.subscribe(from).unwrap();
    assert_eq!(
        replay
            .iter()
            .filter(|event| matches!(event, TerminalEvent::Resized { .. }))
            .count(),
        0
    );
    session.0.resize(TerminalSize::new(32, 96)).unwrap();
    let (replay, _) = session.0.subscribe(from).unwrap();
    assert_eq!(
        replay
            .iter()
            .filter(|event| matches!(event, TerminalEvent::Resized { .. }))
            .count(),
        1
    );
}

#[test]
fn concurrent_attachments_atomically_claim_one_controller() {
    let directory = tempfile::tempdir().unwrap();
    let session = RunningSession(
        Session::create(CreateSession {
            shell: None,
            cwd: Some(directory.path().into()),
            rows: 24,
            columns: 80,
        })
        .unwrap(),
    );
    let barrier = Barrier::new(8);
    let leases = std::thread::scope(|scope| {
        let attempts: Vec<_> = (0..8)
            .map(|_| {
                let session = &session.0;
                let barrier = &barrier;
                scope.spawn(move || {
                    barrier.wait();
                    session.control_if_available().unwrap()
                })
            })
            .collect();
        attempts
            .into_iter()
            .filter_map(|attempt| attempt.join().unwrap())
            .collect::<Vec<_>>()
    });
    assert_eq!(leases.len(), 1);
    assert!(leases[0].is_active());
    assert!(session.0.control_if_available().unwrap().is_none());
    drop(leases);
    let reclaimed = session.0.control_if_available().unwrap().unwrap();
    assert!(reclaimed.is_active());
}

#[test]
fn transferring_control_revokes_old_operations_and_preserves_the_new_lease() {
    let directory = tempfile::tempdir().unwrap();
    let session = RunningSession(
        Session::create(CreateSession {
            shell: None,
            cwd: Some(directory.path().into()),
            rows: 24,
            columns: 80,
        })
        .unwrap(),
    );
    let mut changes = session.0.control_changes();
    let original = session.0.control().unwrap();
    assert!(changes.has_changed().unwrap());
    changes.borrow_and_update();
    let replacement = session.0.take_control().unwrap();
    assert!(!original.is_active());
    assert!(replacement.is_active());
    assert!(changes.has_changed().unwrap());
    changes.borrow_and_update();
    assert!(!original.resize(TerminalSize::new(60, 140)).unwrap());
    assert!(!original.write(b"echo rejected\r").unwrap());
    assert_eq!(
        (
            session.0.info().unwrap().rows,
            session.0.info().unwrap().columns
        ),
        (24, 80)
    );
    drop(original);
    assert!(!changes.has_changed().unwrap());
    assert!(session.0.info().unwrap().controller_attached);
    assert!(replacement.resize(TerminalSize::new(32, 96)).unwrap());
    assert_eq!(
        (
            session.0.info().unwrap().rows,
            session.0.info().unwrap().columns
        ),
        (32, 96)
    );
    assert!(session.0.control().is_err());
    drop(replacement);
    assert!(!session.0.info().unwrap().controller_attached);
    assert!(changes.has_changed().unwrap());
    let next = session.0.control().unwrap();
    assert!(next.is_active());
}
