#![cfg(unix)]

use std::time::{Duration, Instant};

use marcterm_session::{CreateSession, Session, TerminalEvent};

#[test]
fn argv_is_not_interpreted_as_shell_text() {
    let literal = "$(printf unexpected-shell-expansion)";
    let session = Session::create_command(
        CreateSession {
            shell: None,
            cwd: None,
            rows: 24,
            columns: 80,
        },
        Some(vec!["/usr/bin/printf".into(), "%s".into(), literal.into()]),
        Vec::new(),
    )
    .unwrap();
    let started = Instant::now();
    while session.is_running() {
        assert!(started.elapsed() < Duration::from_secs(5));
        std::thread::sleep(Duration::from_millis(5));
    }
    let (events, _) = session.subscribe(0).unwrap();
    let output: Vec<_> = events
        .into_iter()
        .flat_map(|event| match event {
            TerminalEvent::Output { data, .. } | TerminalEvent::Snapshot { data, .. } => data,
            _ => Vec::new(),
        })
        .collect();
    assert!(String::from_utf8_lossy(&output).contains(literal));
    assert_eq!(session.info().unwrap().exit_code, Some(0));
}

#[test]
fn empty_and_nul_commands_fail_before_launch() {
    for argv in [
        Vec::new(),
        vec![String::new()],
        vec!["/bin/sh".into(), "bad\0argument".into()],
    ] {
        assert!(
            Session::create_command(
                CreateSession {
                    shell: None,
                    cwd: None,
                    rows: 24,
                    columns: 80
                },
                Some(argv),
                Vec::new()
            )
            .is_err()
        );
    }
}
