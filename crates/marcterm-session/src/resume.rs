use std::io;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use osc7577::{Outcome, Report};

use crate::{ResumeProcess, Session};

#[derive(Clone)]
pub struct ResumeReport {
    pid: u32,
    started: u64,
    time: u64,
    pub command: Option<(Vec<String>, PathBuf)>,
}

pub struct ResumeSnapshot {
    pub process: ResumeProcess,
    pub report: Option<ResumeReport>,
}

impl Session {
    pub fn resume_changes(&self) -> tokio::sync::watch::Receiver<()> {
        self.resume_changed.subscribe()
    }

    pub fn resume_snapshot(&self) -> Option<ResumeSnapshot> {
        let report = self.resume_report.lock().ok()?.clone();
        if let Some(report) = report
            && let Ok(process) = self.resume_process(Some(report.pid))
            && report.owns(&process)
        {
            return Some(ResumeSnapshot {
                process,
                report: Some(report),
            });
        }
        let process = self.resume_process(None).ok()?;
        Some(ResumeSnapshot {
            process,
            report: None,
        })
    }
}

impl ResumeReport {
    fn owns(&self, process: &ResumeProcess) -> bool {
        self.pid == process.pid && self.started == process.started
    }
}

const LIMIT: usize = 8192;

#[derive(Clone, Copy)]
enum Framing {
    Ground,
    Escape,
    Prefix(usize),
    Osc,
    String { bell: bool },
    End { osc: bool },
}

pub(crate) struct ResumeReader {
    token: String,
    framing: Framing,
    sequence: Vec<u8>,
    discarded: bool,
}

impl ResumeReader {
    pub(crate) fn new() -> io::Result<Self> {
        Ok(Self {
            token: osc7577::generate_token()?,
            framing: Framing::Ground,
            sequence: Vec::new(),
            discarded: false,
        })
    }

    pub(crate) fn token(&self) -> &str {
        &self.token
    }

    pub(crate) fn advance(&mut self, session: &Session, bytes: &[u8]) -> Vec<u8> {
        const PREFIX: &[u8] = b"7577;";
        let mut output = Vec::with_capacity(bytes.len());
        for &byte in bytes {
            if let Framing::Prefix(index) = self.framing {
                if byte == PREFIX[index] {
                    self.framing = if index + 1 == PREFIX.len() {
                        self.sequence.clear();
                        self.discarded = false;
                        Framing::Osc
                    } else {
                        Framing::Prefix(index + 1)
                    };
                    continue;
                }
                output.extend_from_slice(b"\x1b]");
                output.extend_from_slice(&PREFIX[..index]);
                self.framing = Framing::String { bell: true };
            }
            self.framing = match (self.framing, byte) {
                (Framing::Osc, 0x07) | (Framing::End { osc: true }, b'\\') => {
                    if !self.discarded {
                        self.apply(session, &self.sequence);
                    }
                    Framing::Ground
                }
                (Framing::Osc, 0x18 | 0x1a) => Framing::Ground,
                (Framing::Osc, 0x1b) => Framing::End { osc: true },
                (Framing::Osc, _) => {
                    if self.sequence.len() == LIMIT || !byte.is_ascii_graphic() {
                        self.discarded = true;
                    }
                    if !self.discarded {
                        self.sequence.push(byte);
                    }
                    Framing::Osc
                }
                (Framing::String { .. }, 0x1b) => Framing::End { osc: false },
                (Framing::End { .. }, b']') | (Framing::Escape, b']') => Framing::Prefix(0),
                (Framing::Escape | Framing::End { .. }, b'P' | b'X' | b'^' | b'_') => {
                    output.extend_from_slice(&[0x1b, byte]);
                    Framing::String {
                        bell: matches!(byte, b'_'),
                    }
                }
                (Framing::Escape | Framing::End { .. }, _) => {
                    output.push(0x1b);
                    if byte == 0x1b {
                        Framing::Escape
                    } else {
                        output.push(byte);
                        Framing::Ground
                    }
                }
                (_, 0x1b) => Framing::Escape,
                (framing, _) => {
                    output.push(byte);
                    match (framing, byte) {
                        (Framing::String { .. }, 0x18 | 0x1a)
                        | (Framing::String { bell: true }, 0x07) => Framing::Ground,
                        _ => framing,
                    }
                }
            };
        }
        output
    }

    fn apply(&self, session: &Session, body: &[u8]) {
        let Ok(now) = SystemTime::now().duration_since(UNIX_EPOCH) else {
            return;
        };
        let mut current = match session.resume_report.lock() {
            Ok(current) => current,
            Err(_) => return,
        };
        let outcome = osc7577::parse_and_verify(body, self.token(), now.as_secs(), |pid| {
            current
                .as_ref()
                .filter(|record| record.pid == pid)
                .map(|record| record.time)
        });
        let pid = match &outcome {
            Outcome::Accept(report) => report.pid(),
            Outcome::Reject {
                owner_pid: Some(pid),
            } => *pid,
            _ => return,
        };
        let process = match session.resume_process(Some(pid)) {
            Ok(process) => process,
            Err(reason) => {
                tracing::info!(terminal = %session.id, pid, reason, "Resume report rejected by PTY ownership check");
                return;
            }
        };
        let (time, command) = match outcome {
            Outcome::Accept(Report::Set {
                time, argv, cwd, ..
            }) => (
                time,
                Some((argv, cwd.map(PathBuf::from).unwrap_or(process.cwd))),
            ),
            Outcome::Accept(Report::Clear { time, .. }) => (time, None),
            Outcome::Reject { .. } => (
                current
                    .as_ref()
                    .filter(|record| record.owns(&process))
                    .map_or(0, |record| record.time),
                None,
            ),
            Outcome::Ignore => return,
        };
        if command.is_none() {
            tracing::info!(terminal = %session.id, pid, "Resume report withdrawn or invalid");
        }
        *current = Some(ResumeReport {
            pid,
            started: process.started,
            time,
            command,
        });
        session.resume_changed.send_replace(());
    }
}
