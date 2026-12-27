use std::{cell::RefCell, rc::Rc, time::Duration};

use freya::prelude::*;
use freya_terminal::prelude::*;
use freya_testing::{TestingRunner, find};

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

#[test]
fn dragging_scrollbar_moves_terminal_history_after_output_and_wheel_input() {
    fn app() -> impl IntoElement {
        let handle = use_consume::<TerminalHandle>();
        let on_wheel = {
            let handle = handle.clone();
            move |event: Event<WheelEventData>| handle.wheel(event.delta_y, 0., 0.)
        };
        let on_mouse_down = {
            let handle = handle.clone();
            move |_: Event<MouseEventData>| handle.start_selection(0., 0., SelectionType::Simple)
        };

        rect().width(Size::px(260.)).height(Size::px(180.)).child(
            Terminal::new(handle)
                .on_wheel(on_wheel)
                .on_mouse_down(on_mouse_down),
        )
    }

    let output = Rc::new(RefCell::new(None));
    let (mut runner, handle) = TestingRunner::new(
        app,
        (300., 200.).into(),
        |runner| {
            runner.provide_root_context(|| {
                TerminalHandle::new(TerminalId(1), TestBackend(output.clone()), None).unwrap()
            })
        },
        1.,
    );
    let output = output.take().unwrap();
    let scrollbar = find::role_and_name(AccessibilityRole::ScrollBar, "Terminal scrollback");
    assert_eq!(runner.query(&scrollbar).count(), 0);

    output.write(b"terminal history\r\n".repeat(100)).unwrap();
    runner.wait_until(Duration::from_secs(1), |runner| {
        runner.query(&scrollbar).count() == 1
    });
    let history = handle.term().history_size();
    assert!(history > 50);

    let area = runner
        .query(&find::element_type::<Terminal>())
        .get()
        .layout()
        .visible_area();
    let right = f64::from(area.max_x()) - 8.;
    let top = f64::from(area.min_y());
    let bottom = f64::from(area.max_y());
    let bottom_thumb = (right, bottom - 8.);
    runner.press_at(bottom_thumb);
    runner.move_cursor_to((right, top));
    assert_eq!(handle.term().display_offset(), history);
    assert!(handle.term().selection.is_none());
    runner.release_at((right, bottom + 10.));
    runner.move_cursor_to((right, bottom));
    assert_eq!(handle.term().display_offset(), history);

    runner.scroll_at((right, top + 8.), (0., -10.));
    assert_eq!(handle.term().display_offset(), history - 10);
    runner.handle_events_immediately();
    runner.sync_and_update();
    let moved_thumb = (right, top + 23.);
    runner.press_at(moved_thumb);
    runner.move_cursor_to((right, bottom));
    runner.release_at((right, bottom));
    assert_eq!(handle.term().display_offset(), 0);

    output.write(b"\x1b[?1049h".as_slice()).unwrap();
    runner.wait_until(Duration::from_secs(1), |runner| {
        runner.query(&scrollbar).count() == 0
    });

    output.write(b"\x1b[?1049l".as_slice()).unwrap();
    runner.wait_until(Duration::from_secs(1), |runner| {
        runner.query(&scrollbar).count() == 1
    });
}
