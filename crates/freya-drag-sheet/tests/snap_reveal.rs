use std::time::Duration;

use freya::prelude::*;
use freya_drag_sheet::SnapReveal;
use freya_testing::prelude::*;

fn launch() -> TestingRunner {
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
                    .horizontal()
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
    runner
}

fn grip_y(runner: &TestingRunner) -> f64 {
    runner
        .find(|node, element| {
            (element.accessibility().builder.label() == Some("Tabs"))
                .then(|| f64::from(node.layout().area.center().y))
        })
        .unwrap()
}

fn send_touch(runner: &mut TestingRunner, location: (f64, f64), finger_id: u64, phase: TouchPhase) {
    let name = match phase {
        TouchPhase::Started => TouchEventName::TouchStart,
        TouchPhase::Moved => TouchEventName::TouchMove,
        TouchPhase::Ended => TouchEventName::TouchEnd,
        TouchPhase::Cancelled => TouchEventName::TouchCancel,
    };
    runner.send_event(PlatformEvent::Touch {
        name,
        location: location.into(),
        finger_id,
        phase,
        force: None,
    });
    runner.sync_and_update();
}

fn settle(runner: &mut TestingRunner) {
    runner.poll_n(Duration::from_millis(16), 16);
}

#[test]
fn keyboard_activation_toggles_the_sheet() {
    let mut runner = launch();
    let closed = grip_y(&runner);

    runner.click_cursor((310., closed));
    settle(&mut runner);
    assert!(grip_y(&runner) > closed);

    runner.press_key(Key::Named(NamedKey::Enter));
    settle(&mut runner);
    assert_eq!(grip_y(&runner), closed);
}

#[test]
fn touch_drag_tracks_the_grip_and_settles_at_both_ends() {
    let mut runner = launch();
    let closed = grip_y(&runner);

    runner.click_cursor((310., closed));
    settle(&mut runner);
    let tapped_open = grip_y(&runner);
    assert!(tapped_open > closed);
    runner.click_cursor((310., tapped_open));
    settle(&mut runner);
    assert_eq!(grip_y(&runner), closed);
    runner.press_touch((160., closed));
    runner.move_touch((160., closed + 120.));
    assert!(grip_y(&runner) > closed);
    send_touch(&mut runner, (160., 440.), 0, TouchPhase::Cancelled);
    settle(&mut runner);
    assert_eq!(grip_y(&runner), closed);

    for (distance, opens) in [(18., false), (310., true)] {
        runner.press_touch((160., closed));
        runner.move_touch((160., closed + distance));
        runner.sync_and_update();
        assert!(grip_y(&runner) > closed);
        runner.release_touch((160., closed + distance));
        settle(&mut runner);
        if opens {
            assert_eq!(grip_y(&runner), tapped_open);
        } else {
            assert_eq!(grip_y(&runner), closed);
        }
    }
    let open = grip_y(&runner);
    runner.press_touch((160., open));
    runner.move_touch((160., open - 300.));
    runner.release_touch((160., open - 300.));
    settle(&mut runner);
    assert_eq!(grip_y(&runner), closed);
}

#[test]
fn horizontal_touch_drag_scrolls_the_header_without_revealing_or_tapping() {
    let mut runner = launch();
    let closed = grip_y(&runner);
    let panels_x = |runner: &TestingRunner| {
        runner
            .find(|node, element| {
                Label::try_downcast(element)
                    .is_some_and(|label| label.text == "Panels")
                    .then(|| node.layout().area.min_x())
            })
            .unwrap()
    };
    let initial_x = panels_x(&runner);

    runner.press_touch((200., closed));
    runner.move_touch((100., closed + 3.));
    runner.move_touch((100., closed + 120.));
    assert_eq!(grip_y(&runner), closed, "drag must stay horizontal");
    runner.release_touch((100., closed + 3.));
    settle(&mut runner);
    assert!(
        panels_x(&runner) < initial_x,
        "header content did not scroll"
    );
    assert_eq!(grip_y(&runner), closed, "release must not toggle the sheet");
}

#[test]
fn a_second_finger_cannot_replace_move_release_or_cancel_the_first_drag() {
    let mut runner = launch();
    let closed = grip_y(&runner);

    runner.press_touch((160., closed));
    send_touch(&mut runner, (100., closed), 1, TouchPhase::Started);
    send_touch(&mut runner, (100., closed + 120.), 1, TouchPhase::Moved);
    assert_eq!(grip_y(&runner), closed);
    runner.move_touch((160., closed + 120.));
    let dragged = grip_y(&runner);
    assert_eq!(dragged, closed + 120.);

    send_touch(&mut runner, (100., dragged), 1, TouchPhase::Cancelled);
    assert_eq!(grip_y(&runner), dragged);
    send_touch(&mut runner, (100., 440.), 1, TouchPhase::Ended);
    runner.move_touch((160., closed + 220.));
    assert_eq!(grip_y(&runner), closed + 220.);
    runner.release_touch((160., closed + 310.));
    settle(&mut runner);
    assert_eq!(grip_y(&runner), 500. - closed);
}
