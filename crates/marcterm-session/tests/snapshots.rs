#![cfg(unix)]

use std::os::unix::fs::PermissionsExt;
use std::sync::Arc;
use std::time::{Duration, Instant};

use marcterm_session::{CreateSession, Session, SharedTerminalEvent, TerminalEvent, TerminalSize};
use rio_vt::{
    ansi::CursorShape,
    crosswords::{
        Crosswords, CrosswordsSize, Mode,
        formatter::FormatOptions,
        pos::{Column, Line},
    },
    event::{VoidListener, WindowId},
    performer::handler::Processor,
};

struct RunningSession {
    session: Arc<Session>,
    _directory: tempfile::TempDir,
}

impl RunningSession {
    fn new(output: &str) -> Self {
        let directory = tempfile::tempdir().unwrap();
        let shell = directory.path().join("shell");
        std::fs::write(
            &shell,
            format!("#!/bin/sh\nstty -echo\n{output}\nread command\nexit 7\n"),
        )
        .unwrap();
        std::fs::set_permissions(&shell, std::fs::Permissions::from_mode(0o700)).unwrap();
        let session = Session::create(CreateSession {
            shell: Some(shell.to_string_lossy().into_owned()),
            cwd: Some(directory.path().into()),
            rows: 24,
            columns: 80,
        })
        .unwrap();
        Self {
            session,
            _directory: directory,
        }
    }

    fn snapshot(
        &self,
    ) -> (
        TerminalEvent,
        tokio::sync::broadcast::Receiver<Arc<SharedTerminalEvent>>,
    ) {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let (events, receiver) = self.session.subscribe(0).unwrap();
            let event = events.into_iter().next().unwrap();
            if Self::restore(&event)
                .format(FormatOptions::plain())
                .contains("ready")
            {
                return (event, receiver);
            }
            assert!(Instant::now() < deadline, "Snapshot output timed out");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn restore(event: &TerminalEvent) -> Crosswords<VoidListener> {
        let TerminalEvent::Snapshot {
            rows,
            columns,
            data,
            ..
        } = event
        else {
            panic!("Expected snapshot, got {event:?}");
        };
        let mut terminal = Crosswords::new(
            CrosswordsSize::new(usize::from(*columns), usize::from(*rows)),
            CursorShape::Block,
            VoidListener,
            WindowId::from(0),
            0,
            1000,
        );
        Processor::default().advance(&mut terminal, data);
        terminal
    }
}

impl Drop for RunningSession {
    fn drop(&mut self) {
        let _ = self.session.terminate();
    }
}

#[test]
fn fresh_snapshots_do_not_create_blank_history() {
    let session = RunningSession::new("printf 'ready> '");
    let (snapshot, _) = session.snapshot();
    let mut terminal = RunningSession::restore(&snapshot);
    assert_eq!(terminal.history_size(), 0);
    assert!(terminal.format(FormatOptions::plain()).contains("ready>"));

    let mut processor = Processor::default();
    for _ in 0..30 {
        processor.advance(&mut terminal, b"live output\r\n");
    }
    assert!(terminal.history_size() > 0);
}

#[test]
fn snapshots_restore_cursor_and_paste_mode_before_live_events() {
    let session = RunningSession::new(r"printf '\033[2J\033[Hready 界\033[?2004h\033[5;9H'");
    let (snapshot, mut receiver) = session.snapshot();
    let terminal = RunningSession::restore(&snapshot);
    assert_eq!(
        terminal.format(FormatOptions::plain()).trim_end(),
        "ready 界"
    );
    assert_eq!(terminal.grid.cursor.pos.row, Line(4));
    assert_eq!(terminal.grid.cursor.pos.col, Column(8));
    assert!(terminal.mode().contains(Mode::BRACKETED_PASTE));
    let next_sequence = snapshot.sequence() + 1;
    let (replay, _) = session.session.subscribe(next_sequence).unwrap();
    assert!(replay.is_empty());
    session.session.resize(TerminalSize::new(32, 96)).unwrap();
    let shared = receiver.try_recv().unwrap();
    let event = shared.event();
    assert!(matches!(
        event,
        TerminalEvent::Resized {
            rows: 32,
            columns: 96,
            ..
        }
    ));
    assert_eq!(event.sequence(), next_sequence);
    let (events, _) = session.session.subscribe(0).unwrap();
    assert!(matches!(
        events[0],
        TerminalEvent::Snapshot {
            rows: 32,
            columns: 96,
            ..
        }
    ));
    assert!(session.session.subscribe(u64::MAX).is_err());
}

#[test]
fn snapshots_restore_terminal_titles_on_every_attachment() {
    for (output, title) in [
        (r"printf '\033]0;π - project\007ready'", "π - project"),
        (
            r"printf '\033]2;OC | Fix; sidebar\033\\ready'",
            "OC | Fix; sidebar",
        ),
        (
            r"printf '\033]2;Claude Code\007\033]2;π - project\007ready'",
            "π - project",
        ),
        (r"printf '\033]2;Claude Code\007\033]2;\007ready'", ""),
        (r"printf '\033]2;Claude Code\007\033cready'", ""),
        (r"printf 'ready'", ""),
    ] {
        let session = RunningSession::new(output);
        for _ in 0..2 {
            let (snapshot, _) = session.snapshot();
            let mut terminal = RunningSession::restore(&snapshot);
            assert_eq!(terminal.title, title);

            Processor::default().advance(&mut terminal, b"\x1b]2;stale title\x07");
            let TerminalEvent::Snapshot { data, .. } = snapshot else {
                panic!("Expected snapshot");
            };
            Processor::default().advance(&mut terminal, &data);
            assert_eq!(terminal.title, title);
        }
    }
}

#[test]
fn expired_history_falls_back_to_a_snapshot_and_retains_exit_status() {
    let session = RunningSession::new(&format!(
        "printf '\\033]2;π - project\\007'\ncount=0\nwhile [ $count -lt 140 ]; do printf '%s' '{}'; count=$((count + 1)); done\nprintf '\\033[2J\\033[Hready'",
        "x".repeat(8192)
    ));
    let (snapshot, _) = session.snapshot();
    assert_eq!(
        RunningSession::restore(&snapshot)
            .format(FormatOptions::plain())
            .trim_end(),
        "ready"
    );
    assert_eq!(RunningSession::restore(&snapshot).title, "π - project");
    assert!(session.session.info().unwrap().first_sequence > 1);
    let (events, _) = session.session.subscribe(1).unwrap();
    assert!(matches!(events[0], TerminalEvent::Snapshot { .. }));
    assert_eq!(events[0].sequence(), snapshot.sequence());
    assert_eq!(RunningSession::restore(&events[0]).title, "π - project");
    session.session.write(b"done\n").unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let (events, _) = session.session.subscribe(0).unwrap();
        if let [snapshot, TerminalEvent::Exit { sequence, code }] = events.as_slice() {
            assert_eq!(*code, 7);
            assert_eq!(snapshot.sequence() + 1, *sequence);
            assert_eq!(*sequence + 1, session.session.info().unwrap().next_sequence);
            assert_eq!(
                RunningSession::restore(snapshot)
                    .format(FormatOptions::plain())
                    .trim_end(),
                "ready"
            );
            break;
        }
        assert!(Instant::now() < deadline, "Exit timed out");
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn snapshots_restore_application_input_modes() {
    let session = RunningSession::new(
        r"printf '\033[Hready\033[?1h\033=\033[?1000h\033[?1006h\033[?7l\033[4h\033[>4;2m\033[=3u'",
    );
    let (snapshot, _) = session.snapshot();
    let terminal = RunningSession::restore(&snapshot);
    assert!(terminal.mode().contains(
        Mode::APP_CURSOR
            | Mode::APP_KEYPAD
            | Mode::MOUSE_REPORT_CLICK
            | Mode::SGR_MOUSE
            | Mode::INSERT
    ));
    assert!(
        !terminal
            .mode()
            .intersects(Mode::LINE_WRAP | Mode::MOUSE_MOTION | Mode::MOUSE_DRAG | Mode::UTF8_MOUSE)
    );
    assert_eq!(terminal.modify_other_keys(), Some(2));
    assert_eq!(terminal.keyboard_mode().bits(), 3);
}

#[test]
fn snapshots_include_pending_synchronized_output() {
    let session = RunningSession::new(r"printf '\033[?2026h\033[Hready'");
    let (snapshot, _) = session.snapshot();
    assert_eq!(
        RunningSession::restore(&snapshot)
            .format(FormatOptions::plain())
            .trim_end(),
        "ready"
    );
}

#[test]
fn snapshots_restore_the_visible_alternate_screen() {
    let session = RunningSession::new(r"printf '\033[Hnormal\033[?1049h\033[2J\033[Hready'");
    let (snapshot, _) = session.snapshot();
    let terminal = RunningSession::restore(&snapshot);
    assert!(terminal.mode().contains(Mode::ALT_SCREEN));
    assert_eq!(terminal.format(FormatOptions::plain()).trim_end(), "ready");
}
