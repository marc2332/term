use std::time::Duration;

use freya::prelude::*;
use freya_gestures::LongPress;
use freya_testing::prelude::*;

#[derive(Clone, Copy)]
struct Counters {
    holds: State<usize>,
    taps: State<usize>,
    visible: State<bool>,
}

impl Counters {
    fn get() -> Self {
        consume_context()
    }
}

fn app() -> impl IntoElement {
    let mut counters = use_hook(Counters::get);
    rect().expanded().maybe(*counters.visible.read(), |el| {
        let on_press = move |_| *counters.taps.write() += 1;

        let on_long_press = move |_| *counters.holds.write() += 1;

        el.child(
            LongPress::new(on_long_press)
                .duration(Duration::from_millis(30))
                .movement_tolerance(8.)
                .width(Size::px(200.))
                .height(Size::px(100.))
                .child(rect().expanded().on_press(on_press)),
        )
    })
}

fn launch() -> (TestingRunner, Counters) {
    let (mut runner, counters) = TestingRunner::new(
        app,
        (300., 200.).into(),
        |runner| {
            runner.provide_root_context(|| Counters {
                holds: State::create(0),
                taps: State::create(0),
                visible: State::create(true),
            })
        },
        1.,
    );
    runner.sync_and_update();
    (runner, counters)
}

#[test]
fn long_press_only_activates_and_suppresses_release_on_android() {
    for is_touch in [true, false] {
        let (mut runner, counters) = launch();
        if is_touch {
            runner.press_touch_at((50., 50.));
        } else {
            runner.press_at((50., 50.));
        }
        runner.poll_n(Duration::from_millis(10), 8);
        let long_press = cfg!(target_os = "android");
        assert_eq!(*counters.holds.peek(), usize::from(long_press));

        if is_touch {
            runner.release_touch_at((50., 50.));
        } else {
            runner.release_at((50., 50.));
        }
        runner.poll_n(Duration::from_millis(10), 5);
        assert_eq!(*counters.holds.peek(), usize::from(long_press));
        assert_eq!(*counters.taps.peek(), usize::from(!long_press));
    }
}

#[test]
fn early_release_preserves_normal_taps_and_cancels_long_press() {
    let (mut runner, counters) = launch();
    runner.press_touch_at((50., 50.));
    runner.release_touch_at((50., 50.));
    runner.poll_n(Duration::from_millis(10), 5);
    assert_eq!(*counters.holds.peek(), 0);
    assert_eq!(*counters.taps.peek(), 1);
}

#[test]
fn movement_cancellation_and_unmount_prevent_activation() {
    let (mut runner, mut counters) = launch();
    runner.press_touch_at((50., 50.));
    runner.move_touch_to((80., 50.));
    runner.poll_n(Duration::from_millis(10), 5);
    assert_eq!(*counters.holds.peek(), 0);
    runner.release_touch_at((80., 50.));
    runner.press_touch_at((50., 50.));
    runner.send_event(PlatformEvent::Touch {
        name: TouchEventName::TouchCancel,
        location: (50., 50.).into(),
        finger_id: 0,
        phase: TouchPhase::Cancelled,
        force: None,
    });
    runner.poll_n(Duration::from_millis(10), 5);
    assert_eq!(*counters.holds.peek(), 0);
    runner.press_touch_at((50., 50.));
    runner.run_in(|| counters.visible.set(false));
    runner.poll_n(Duration::from_millis(10), 5);
    assert_eq!(*counters.holds.peek(), 0);
}
