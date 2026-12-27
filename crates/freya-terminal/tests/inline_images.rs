use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use freya::prelude::*;
use freya_terminal::prelude::*;
use freya_testing::{TestingRunner, find};
use image::RgbImage;

const SIXEL: &[u8] = b"\x1bPq#1;2;100;0;0#1!12~\x1b\\";
const GREEN_PNG: &str =
    "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVR4nGNg+M8AAAICAQB7CYF4AAAAAElFTkSuQmCC";

type Replies = Rc<RefCell<Vec<u8>>>;

struct TestBackend {
    output: Rc<RefCell<Option<TerminalOutput>>>,
    replies: Replies,
}

impl TerminalBackend for TestBackend {
    fn start(&mut self, output: TerminalOutput) -> Result<(), TerminalError> {
        self.output.replace(Some(output));
        Ok(())
    }

    fn write(&mut self, data: &[u8]) -> Result<(), TerminalError> {
        self.replies.borrow_mut().extend_from_slice(data);
        Ok(())
    }

    fn resize(&mut self, _rows: u16, _columns: u16) {}
}

struct ImageTest {
    runner: TestingRunner,
    handle: TerminalHandle,
    output: TerminalOutput,
    replies: Replies,
    cell_size: Rc<Cell<(f32, f32)>>,
}

impl ImageTest {
    fn new(scrollback: usize) -> Self {
        Self::with_width(scrollback, 80.)
    }

    fn with_width(scrollback: usize, width: f32) -> Self {
        let cell_size = Rc::new(Cell::new((0., 0.)));
        let measured = cell_size.clone();
        let app = move || {
            let handle = use_consume::<TerminalHandle>();
            let measured = measured.clone();
            let on_measured = move |size| measured.set(size);
            let on_wheel = {
                let handle = handle.clone();
                move |event: Event<WheelEventData>| handle.wheel(event.delta_y, 0., 0.)
            };

            rect().width(Size::px(width)).height(Size::px(96.)).child(
                Terminal::new(handle)
                    .on_measured(on_measured)
                    .on_wheel(on_wheel),
            )
        };

        let output = Rc::new(RefCell::new(None));
        let replies = Replies::default();
        let (runner, handle) = TestingRunner::new(
            app,
            (width + 40., 96.).into(),
            |runner| {
                runner.provide_root_context(|| {
                    TerminalHandle::new(
                        TerminalId(1),
                        TestBackend {
                            output: output.clone(),
                            replies: replies.clone(),
                        },
                        Some(scrollback),
                    )
                    .unwrap()
                })
            },
            1.,
        );
        let mut test = Self {
            runner,
            handle,
            output: output.take().unwrap(),
            replies,
            cell_size,
        };
        test.send(&[b"\x1b[?25l"]);
        test
    }

    fn send(&mut self, chunks: &[&[u8]]) {
        for chunk in chunks {
            self.output.write(*chunk).unwrap();
            self.runner.sync_and_update();
        }
    }

    fn pixels(&mut self) -> RgbImage {
        image::load_from_memory(self.runner.render().as_bytes())
            .unwrap()
            .to_rgb8()
    }
}

#[test]
fn sixel_pixels_follow_scrollback_and_expire_with_it() {
    let mut test = ImageTest::new(2);
    test.send(&[SIXEL]);
    assert_eq!(test.pixels().get_pixel(2, 2).0, [255, 0, 0]);

    let rows = test.handle.term().screen_lines();
    test.send(&[b"\r\n".repeat(rows).as_slice()]);
    assert_eq!(test.pixels().get_pixel(2, 2).0, [10, 10, 10]);

    test.runner.scroll_at((2., 2.), (0., 1.));
    assert_eq!(test.pixels().get_pixel(2, 2).0, [255, 0, 0]);

    test.runner.scroll_at((2., 2.), (0., -1.));
    test.send(&[b"\r\n\r\n"]);
    test.runner.scroll_at((2., 2.), (0., 2.));
    assert!(!test.pixels().pixels().any(|pixel| pixel.0 == [255, 0, 0]));
}

#[test]
fn iterm_image_stays_inside_panel_and_clears_on_erase() {
    let mut test = ImageTest::new(2);
    let image = format!(
        "\x1b]1337;File=inline=1;width=80px;height=20px;preserveAspectRatio=0:{GREEN_PNG}\x07"
    );
    test.send(&[b"\x1b[1;5H", image.as_bytes()]);

    let area = test
        .runner
        .query(&find::element_type::<Terminal>())
        .get()
        .layout()
        .visible_area();
    let pixels = test.pixels();
    assert_eq!(pixels.get_pixel(50, 2).0, [0, 255, 0]);
    assert_eq!(pixels.get_pixel(area.max_x() as u32 - 2, 2).0, [10, 10, 10]);
    assert_eq!(
        pixels.get_pixel(area.max_x() as u32 + 2, 2).0,
        [255, 255, 255]
    );

    test.send(&[b"\x1b[H\x1b[J"]);
    assert!(!test.pixels().pixels().any(|pixel| pixel.0 == [0, 255, 0]));
}

#[test]
fn full_grid_kitty_frame_reaches_the_last_clickable_column() {
    let mut test = ImageTest::with_width(2, 480.);
    let (cell_width, cell_height) = test.cell_size.get();
    let (columns, rows) = {
        let term = test.handle.term();
        (term.columns(), term.screen_lines())
    };
    let width = columns * cell_width.round() as usize;
    let height = rows * cell_height.round() as usize;
    let data = "AP8A".repeat(width * height);
    let frame = format!("\x1b_Ga=T,f=24,s={width},v={height},C=1,i=1;{data}\x1b\\");
    test.send(&[frame.as_bytes()]);
    let last_pixel = (columns as f32 * cell_width).floor() as u32 - 1;
    assert_eq!(test.pixels().get_pixel(last_pixel, 2).0, [0, 255, 0]);
}

#[test]
fn direct_kitty_chunks_render_and_delete() {
    let mut test = ImageTest::new(2);
    test.send(&[
        b"\x1b",
        b"_Ga=T,i=1,f=24,s=2,v=1,m=1,C=1;AP8A\x1b\\",
        b"\x1b_Gm=0;AP8A\x1b",
        b"\\",
    ]);
    let pixels = test.pixels();
    assert_eq!(pixels.get_pixel(1, 0).0, [0, 255, 0]);
    assert!(
        test.replies
            .borrow()
            .windows(3)
            .any(|bytes| bytes == b";OK")
    );

    test.send(&[b"\x1b_Ga=d,d=I,i=1\x1b\\"]);
    assert_eq!(test.pixels().get_pixel(1, 0).0, [10, 10, 10]);
}

#[test]
fn kitty_external_transfer_is_ignored_without_losing_following_output() {
    let mut test = ImageTest::new(2);
    test.send(&[
        b"\x1b_Ga=q,i=42,t=",
        b"s,f=24,s=1,v=1;bm90LWFuLWltYWdl\x1b\\",
    ]);
    assert!(test.replies.borrow().is_empty());

    test.send(&[SIXEL]);
    assert_eq!(test.pixels().get_pixel(2, 2).0, [255, 0, 0]);
}
