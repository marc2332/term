#![cfg(unix)]

use std::sync::Arc;
use std::time::{Duration, Instant};

use marcterm_session::{CreateSession, ForegroundProcess, Session};

struct ObservedTerminal(Arc<Session>);

impl ObservedTerminal {
    fn wait_for_process(&self, matches: impl Fn(&ForegroundProcess) -> bool) -> ForegroundProcess {
        let started = Instant::now();
        loop {
            if let Some(process) = self.0.foreground_process().unwrap()
                && matches(&process)
            {
                return process;
            }
            assert!(
                started.elapsed() < Duration::from_secs(5),
                "Foreground process did not change"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

impl Drop for ObservedTerminal {
    fn drop(&mut self) {
        let _ = self.0.terminate();
    }
}

#[test]
fn foreground_process_tracks_typed_commands_and_return_to_shell() {
    let directory = tempfile::tempdir().unwrap();
    let repository = directory.path().join("repository");
    std::fs::create_dir(&repository).unwrap();
    let executable = directory.path().join("gitui");
    std::fs::copy("/bin/cat", &executable).unwrap();
    let terminal = ObservedTerminal(
        Session::create_command(
            CreateSession {
                shell: Some("/bin/sh".into()),
                cwd: Some(repository.clone()),
                rows: 24,
                columns: 80,
            },
            None,
            vec![(
                "PATH".into(),
                format!("{}:/usr/bin:/bin", directory.path().display()),
            )],
        )
        .unwrap(),
    );
    let shell = terminal.wait_for_process(|_| true);
    let controller = terminal.0.take_control().unwrap();
    assert!(controller.write(b"gitui\n").unwrap());
    let application = terminal.wait_for_process(|process| process.name == "gitui");
    assert_ne!(application.pid, shell.pid);
    assert_eq!(application.cwd, repository.canonicalize().unwrap());
    assert_eq!(
        application.executable,
        Some(executable.canonicalize().unwrap())
    );

    assert!(controller.write(b"\x03").unwrap());
    let returned = terminal.wait_for_process(|process| process.pid == shell.pid);
    assert_eq!(returned.cwd, application.cwd);
}
