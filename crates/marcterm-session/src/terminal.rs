use std::fmt::Write;

use rio_vt::{
    ansi::CursorShape,
    crosswords::{Crosswords, CrosswordsSize, Mode, formatter::write_sgr},
    event::{VoidListener, WindowId},
    performer::handler::Processor,
};

pub(crate) struct TerminalState {
    terminal: Crosswords<VoidListener>,
    processor: Processor,
}

impl TerminalState {
    pub(crate) fn new(rows: u16, columns: u16) -> Self {
        Self {
            terminal: Crosswords::new(
                CrosswordsSize::new(usize::from(columns), usize::from(rows)),
                CursorShape::Block,
                VoidListener,
                WindowId::from(0),
                0,
                0,
            ),
            processor: Processor::default(),
        }
    }

    pub(crate) fn process(&mut self, data: &[u8]) {
        self.processor.advance(&mut self.terminal, data);
    }

    pub(crate) fn resize(&mut self, rows: u16, columns: u16) {
        self.processor.stop_sync(&mut self.terminal);
        self.terminal
            .resize(CrosswordsSize::new(usize::from(columns), usize::from(rows)));
    }

    pub(crate) fn snapshot(&mut self) -> Vec<u8> {
        self.processor.stop_sync(&mut self.terminal);
        let mode = self.terminal.mode();
        let mut data = b"\x1bc".to_vec();
        if mode.contains(Mode::ALT_SCREEN) {
            data.extend_from_slice(b"\x1b[?1049h");
        }
        data.extend(self.terminal.contents_formatted());
        // Remove saved lines created by the snapshot's screen clear.
        data.extend_from_slice(b"\x1b[3J");

        let mut state = String::new();
        write_sgr(&mut state, &self.terminal.grid.template_style());
        for (flag, number) in [
            (Mode::SHOW_CURSOR, 25),
            (Mode::APP_CURSOR, 1),
            (Mode::LINE_WRAP, 7),
            (Mode::ORIGIN, 6),
            (Mode::MOUSE_REPORT_X10, 9),
            (Mode::MOUSE_REPORT_CLICK, 1000),
            (Mode::MOUSE_DRAG, 1002),
            (Mode::MOUSE_MOTION, 1003),
            (Mode::FOCUS_IN_OUT, 1004),
            (Mode::UTF8_MOUSE, 1005),
            (Mode::SGR_MOUSE, 1006),
            (Mode::ALTERNATE_SCROLL, 1007),
            (Mode::BRACKETED_PASTE, 2004),
            (Mode::GRAPHEME_CLUSTER, 2027),
        ] {
            let action = if mode.contains(flag) {
                'h'
            } else if (Mode::default() | Mode::GRAPHEME_CLUSTER).contains(flag) {
                'l'
            } else {
                continue;
            };
            let _ = write!(state, "\x1b[?{number}{action}");
        }
        for (flag, number) in [(Mode::INSERT, 4), (Mode::LINE_FEED_NEW_LINE, 20)] {
            let action = if mode.contains(flag) { 'h' } else { 'l' };
            let _ = write!(state, "\x1b[{number}{action}");
        }
        state.push_str(if mode.contains(Mode::APP_KEYPAD) {
            "\x1b="
        } else {
            "\x1b>"
        });
        let _ = write!(
            state,
            "\x1b[>4;{}m\x1b[={}u",
            self.terminal.modify_other_keys().unwrap_or(0),
            self.terminal.keyboard_mode().bits(),
        );
        let shape = match self.terminal.cursor_shape {
            CursorShape::Block | CursorShape::Hidden => 2,
            CursorShape::Underline => 4,
            CursorShape::Beam => 6,
        } - u8::from(self.terminal.blinking_cursor);
        let _ = write!(state, "\x1b[{shape} q");
        state.push_str("\x1b]2;");
        state.extend(
            self.terminal
                .title
                .chars()
                .filter(|character| !character.is_control()),
        );
        state.push_str("\x1b\\");

        data.extend_from_slice(state.as_bytes());
        data
    }
}
