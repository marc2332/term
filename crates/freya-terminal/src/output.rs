use rio_vt::performer::{
    handler::{Handler, Processor},
    parser::{Parser, Perform},
};

const MAX_APC_BYTES: usize = 24 * 1024 * 1024;

#[derive(Default)]
pub(crate) struct OutputProcessor {
    parser: Parser,
    processor: Processor,
    apc: Apc,
}

impl OutputProcessor {
    pub(crate) fn advance(&mut self, terminal: &mut impl Handler, mut input: &[u8]) {
        while !input.is_empty() {
            let in_apc = self.apc.active;
            // Split where Rio can enter or leave APC so the body reaches the VT handler only after validation.
            let boundary = if in_apc {
                input
                    .iter()
                    .position(|byte| matches!(byte, 0x07 | 0x18 | 0x1a | 0x1b))
            } else {
                input.iter().position(|byte| *byte == b'_')
            };
            let (bytes, remaining) =
                input.split_at(boundary.map_or(input.len(), |index| index + 1));
            input = remaining;

            self.parser.advance(&mut self.apc, bytes);
            if !in_apc {
                self.processor.advance(terminal, bytes);
            } else if !self.apc.active {
                if self.apc.is_allowed() {
                    self.processor.advance(terminal, &self.apc.body);
                }
                if let Some(terminator) = bytes.last() {
                    self.processor
                        .advance(terminal, std::slice::from_ref(terminator));
                }
                self.apc.body = Vec::new();
            }
        }
    }
}

#[derive(Default)]
struct Apc {
    body: Vec<u8>,
    active: bool,
    oversized: bool,
}

impl Apc {
    fn is_allowed(&self) -> bool {
        if self.oversized {
            return false;
        }
        let Some(command) = self.body.strip_prefix(b"G") else {
            return true;
        };
        let control = command
            .split(|byte| *byte == b';')
            .next()
            .unwrap_or_default();
        !control.split(|byte| *byte == b',').any(|field| {
            field
                .strip_prefix(b"t=")
                .is_some_and(|medium| medium != b"d")
        })
    }
}

impl Perform for Apc {
    fn apc_start(&mut self) {
        self.active = true;
        self.oversized = false;
    }

    fn apc_put(&mut self, byte: u8) {
        if !matches!(byte, 0x18 | 0x1a) {
            self.apc_put_slice(&[byte]);
        }
    }

    fn apc_put_slice(&mut self, bytes: &[u8]) {
        if !self.oversized {
            if bytes.len() <= MAX_APC_BYTES - self.body.len() {
                self.body.extend_from_slice(bytes);
            } else {
                self.oversized = true;
                self.body = Vec::new();
            }
        }
    }

    fn apc_end(&mut self) {
        self.active = false;
    }
}
