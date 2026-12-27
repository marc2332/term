use std::{cell::RefCell, rc::Rc, time::Duration};

use freya::prelude::*;
use freya_terminal::prelude::*;
use freya_testing::TestingRunner;
use rio_vt::crosswords::SYNC_UPDATE_TIMEOUT;

struct TestBackend(Rc<RefCell<Option<TerminalOutput>>>);

impl TerminalBackend for TestBackend {
    fn start(&mut self, output: TerminalOutput) -> Result<(), TerminalError> {
        self.0.replace(Some(output));
        Ok(())
    }

    fn write(&mut self, _: &[u8]) -> Result<(), TerminalError> {
        Ok(())
    }

    fn resize(&mut self, _: u16, _: u16) {}
}

fn launch_terminal() -> (TestingRunner, TerminalHandle, TerminalOutput, State<f32>) {
    fn app() -> impl IntoElement {
        let width = use_consume::<State<f32>>();
        rect()
            .width(Size::px(*width.read()))
            .height(Size::px(160.))
            .child(Terminal::new(use_consume::<TerminalHandle>()))
    }

    let output = Rc::new(RefCell::new(None));
    let (runner, (handle, width)) = TestingRunner::new(
        app,
        (420., 200.).into(),
        |runner| {
            let handle = runner.provide_root_context(|| {
                TerminalHandle::new(TerminalId(1), TestBackend(output.clone()), None).unwrap()
            });
            let width = runner.provide_root_context(|| State::create(320.));
            (handle, width)
        },
        1.,
    );
    (runner, handle, output.take().unwrap(), width)
}

#[test]
fn resize_during_synchronized_output_keeps_the_last_frame_until_release() {
    let (mut runner, handle, output, mut width) = launch_terminal();
    output.write(b"previous".as_slice()).unwrap();
    runner.wait_until(Duration::from_secs(1), |_| {
        handle.term().cursor().pos.col.0 == 8
    });
    let previous = runner.render();
    let columns = handle.term().columns();
    width.set(380.);
    runner.sync_and_update();
    let wider = runner.render();
    width.set(320.);
    runner.sync_and_update();
    assert_eq!(runner.render().as_bytes(), previous.as_bytes());

    output.write(b"\x1b[?202".as_slice()).unwrap();
    output
        .write(b"6h\x1b[2J\x1b[H\x1b[3Jhistory".as_slice())
        .unwrap();
    runner.wait_until(Duration::from_secs(1), |_| {
        handle.term().synchronized_output()
    });
    let deadline = handle.term().sync_update_deadline();
    assert_eq!(handle.term().cursor().pos.col.0, 7);
    assert_eq!(runner.render().as_bytes(), previous.as_bytes());

    width.set(380.);
    runner.sync_and_update();
    assert!(handle.term().columns() > columns);
    assert_eq!(handle.term().sync_update_deadline(), deadline);
    assert_eq!(runner.render().as_bytes(), wider.as_bytes());

    output
        .write(b"\x1b[2J\x1b[Hdone\x1b[?2026l".as_slice())
        .unwrap();
    runner.wait_until(Duration::from_secs(1), |_| {
        !handle.term().synchronized_output()
    });
    assert_eq!(handle.term().cursor().pos.col.0, 4);
    assert_ne!(runner.render().as_bytes(), wider.as_bytes());
}

#[test]
fn missing_end_marker_releases_the_frame_without_more_input() {
    let (mut runner, handle, output, _) = launch_terminal();
    let previous = runner.render();
    output.write(b"\x1b[?2026hready".as_slice()).unwrap();
    runner.wait_until(Duration::from_secs(1), |_| {
        handle.term().synchronized_output()
    });
    assert_eq!(runner.render().as_bytes(), previous.as_bytes());

    runner.wait_until(SYNC_UPDATE_TIMEOUT + Duration::from_secs(1), |_| {
        !handle.term().synchronized_output()
    });
    assert_ne!(runner.render().as_bytes(), previous.as_bytes());
}
