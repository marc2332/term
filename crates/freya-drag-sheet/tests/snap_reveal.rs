use std::time::Duration;

use freya::prelude::*;
use freya_drag_sheet::SnapReveal;
use freya_testing::prelude::*;

#[test]
fn touch_drag_tracks_the_grip_and_settles_at_both_ends() {
    let (mut runner, _) = TestingRunner::new(
        || {
            use_init_theme(dark_theme);
            let scroll = use_scroll_controller(ScrollConfig::default);
            SnapReveal {
                header_scroll: Some(scroll),
                open: use_state(|| false),
                label: "Tabs",
                header: ScrollView::new()
                    .scroll_controller(scroll)
                    .drag_scrolling(false)
                    .width(Size::px(240.))
                    .height(Size::fill())
                    .direction(Direction::Horizontal)
                    .show_scrollbar(false)
                    .child(
                        rect()
                            .width(Size::px(800.))
                            .height(Size::fill())
                            .child("Panels"),
                    )
                    .into_element(),
                header_height: 65.,
                front: rect().child("Terminal").into_element(),
                behind: rect().expanded().child("List row").into_element(),
            }
        },
        (320., 500.).into(),
        |_| (),
        1.,
    );
    runner.sync_and_update();
    let grip_y = |runner: &TestingRunner| {
        runner
            .find(|node, element| {
                (element.accessibility().builder.label() == Some("Tabs"))
                    .then(|| node.layout().area.center().y)
            })
            .unwrap()
    };
    let settle = |runner: &mut TestingRunner| runner.poll_n(Duration::from_millis(16), 16);
    let closed = grip_y(&runner);

    runner.click_cursor((310., closed as f64));
    settle(&mut runner);
    let tapped_open = grip_y(&runner);
    assert!(tapped_open > closed);
    runner.click_cursor((310., tapped_open as f64));
    settle(&mut runner);
    assert_eq!(grip_y(&runner), closed);
    runner.press_touch((160., closed as f64));
    runner.move_touch((160., closed as f64 + 120.));
    assert!(grip_y(&runner) > closed);
    runner.send_event(PlatformEvent::Touch {
        name: TouchEventName::TouchCancel,
        location: (160., 440.).into(),
        finger_id: 0,
        phase: TouchPhase::Cancelled,
        force: None,
    });
    settle(&mut runner);
    assert_eq!(grip_y(&runner), closed);

    for (distance, opens) in [(18., false), (310., true)] {
        runner.press_touch((160., closed as f64));
        runner.move_touch((160., (closed + distance) as f64));
        runner.sync_and_update();
        assert!(grip_y(&runner) > closed);
        runner.release_touch((160., (closed + distance) as f64));
        settle(&mut runner);
        if opens {
            assert_eq!(grip_y(&runner), tapped_open);
        } else {
            assert_eq!(grip_y(&runner), closed);
        }
    }
    let open = grip_y(&runner) as f64;
    runner.press_touch((160., open));
    runner.move_touch((160., open - 300.));
    runner.release_touch((160., open - 300.));
    settle(&mut runner);
    assert_eq!(grip_y(&runner), closed);
    runner.press_touch((200., closed as f64));
    runner.move_touch((100., closed as f64 + 3.));
    runner.release_touch((100., closed as f64 + 3.));
    settle(&mut runner);
    assert_eq!(grip_y(&runner), closed);
}
